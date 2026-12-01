use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::types::{TokenCounters, TokenDisplayMode, TokenUsageProvider};

pub const CACHE_VERSION: u32 = 1;
pub const RETENTION_DAYS: i64 = 92;
pub const GUARD_LENGTH: usize = 64;
const CACHE_FILENAME: &str = "token_usage_cache.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedDailyBucket {
    pub date: String,
    pub model: String,
    pub counters: TokenCounters,
}

/// Resume position for append-only JSONL files.
///
/// Scanning only resumes from `resume_offset` when the `guard_len` bytes immediately preceding it
/// still hash to `guard_hash`, protecting against rewritten or truncated files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonlResumePosition {
    pub resume_offset: u64,
    pub guard_len: usize,
    pub guard_hash: u64,
    #[serde(default)]
    pub state: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedFileEntry {
    pub provider: TokenUsageProvider,
    pub fingerprint: String,
    #[serde(default)]
    pub last_seen_date: Option<String>,
    #[serde(default)]
    pub daily_buckets: Vec<CachedDailyBucket>,
    /// Tentative usage parsed from an unterminated trailing JSONL line; reread on the next scan.
    #[serde(default)]
    pub tail_buckets: Vec<CachedDailyBucket>,
    #[serde(default)]
    pub position: Option<JsonlResumePosition>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenUsageCache {
    pub version: u32,
    #[serde(default)]
    pub display_mode: TokenDisplayMode,
    #[serde(default)]
    pub files: BTreeMap<String, CachedFileEntry>,
}

impl Default for TokenUsageCache {
    fn default() -> Self {
        Self {
            version: CACHE_VERSION,
            display_mode: TokenDisplayMode::Total,
            files: BTreeMap::new(),
        }
    }
}

pub struct IncrementalJsonlSummary {
    pub resumed: bool,
    pub new_offset: u64,
    pub guard_len: usize,
    pub guard_hash: u64,
}

pub fn cache_file_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(dirs::home_dir)?;
    Some(home.join(".warp-oss").join(CACHE_FILENAME))
}

pub fn load_cache(path: &Path) -> TokenUsageCache {
    let Ok(raw) = fs::read_to_string(path) else {
        return TokenUsageCache::default();
    };
    match serde_json::from_str::<TokenUsageCache>(&raw) {
        Ok(cache) if cache.version == CACHE_VERSION => cache,
        _ => TokenUsageCache::default(),
    }
}

pub fn save_cache_atomically(path: &Path, cache: &TokenUsageCache) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create cache dir {}", parent.display()))?;
    }
    let payload = serde_json::to_vec(cache).context("Failed to serialize token usage cache")?;
    let tmp_path = path.with_extension(format!("json.tmp.{}", std::process::id()));
    fs::write(&tmp_path, payload)
        .with_context(|| format!("Failed to write temp cache {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("Failed to replace cache {}", path.display()))?;
    Ok(())
}

/// Drops cached buckets older than `RETENTION_DAYS` while retaining recent entries even after a
/// provider cleans up its old transcript files on disk (e.g. Claude Code's 30-day retention).
pub fn prune_old_entries(cache: &mut TokenUsageCache, today: NaiveDate) -> bool {
    let cutoff = today - Duration::days(RETENTION_DAYS);
    let cutoff_str = cutoff.format("%Y-%m-%d").to_string();
    let mut changed = false;

    cache.files.retain(|_, entry| {
        let orig_daily = entry.daily_buckets.len();
        let orig_tail = entry.tail_buckets.len();
        entry.daily_buckets.retain(|b| b.date >= cutoff_str);
        entry.tail_buckets.retain(|b| b.date >= cutoff_str);
        if entry.daily_buckets.len() != orig_daily || entry.tail_buckets.len() != orig_tail {
            changed = true;
        }
        let has_recent_data = !entry.daily_buckets.is_empty() || !entry.tail_buckets.is_empty();
        let has_recent_date = entry
            .last_seen_date
            .as_deref()
            .is_some_and(|d| d >= cutoff_str.as_str());
        if !has_recent_data && !has_recent_date {
            changed = true;
            false
        } else {
            true
        }
    });

    changed
}

pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn system_time_nanos(time: SystemTime) -> u128 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

pub fn file_fingerprint(meta: &fs::Metadata) -> String {
    let mtime = meta.modified().map(system_time_nanos).unwrap_or(0);
    format!("{}:{mtime}", meta.len())
}

pub fn file_mtime_secs(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Streams JSONL lines from `path`, resuming from `previous` when the preceding 64-byte guard hash
/// matches. Calls `on_line(line, is_unterminated_tail)` for each non-empty line.
pub fn read_jsonl_incremental(
    path: &Path,
    previous: Option<&JsonlResumePosition>,
    mut on_line: impl FnMut(&str, bool),
) -> Result<IncrementalJsonlSummary> {
    let mut file = File::open(path)
        .with_context(|| format!("Failed to open JSONL file {}", path.display()))?;
    let file_len = file
        .metadata()
        .with_context(|| format!("Failed to stat JSONL file {}", path.display()))?
        .len();

    let resumed = match previous {
        Some(pos) if pos.resume_offset > 0 && pos.resume_offset <= file_len => {
            verify_guard(&mut file, pos.resume_offset, pos.guard_len, pos.guard_hash)?
        }
        _ => false,
    };

    let start_offset = if resumed {
        previous.map_or(0, |p| p.resume_offset)
    } else {
        0
    };
    file.seek(SeekFrom::Start(start_offset))?;

    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut committed_offset = start_offset;
    let mut buf = Vec::with_capacity(4096);

    loop {
        buf.clear();
        let bytes_read = reader.read_until(b'\n', &mut buf)?;
        if bytes_read == 0 {
            break;
        }
        let terminated = buf.ends_with(b"\n");
        if terminated {
            committed_offset += bytes_read as u64;
        }
        let line = String::from_utf8_lossy(&buf);
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if !trimmed.is_empty() {
            on_line(trimmed, !terminated);
        }
        if !terminated {
            break;
        }
    }

    let mut file = reader.into_inner();
    let (guard_len, guard_hash) = compute_guard(&mut file, committed_offset)?;

    Ok(IncrementalJsonlSummary {
        resumed,
        new_offset: committed_offset,
        guard_len,
        guard_hash,
    })
}

fn verify_guard(
    file: &mut File,
    resume_offset: u64,
    guard_len: usize,
    expected_hash: u64,
) -> Result<bool> {
    if guard_len == 0 || (guard_len as u64) > resume_offset {
        return Ok(false);
    }
    let start = resume_offset - guard_len as u64;
    file.seek(SeekFrom::Start(start))?;
    let mut buf = vec![0u8; guard_len];
    file.read_exact(&mut buf)?;
    Ok(fnv1a_64(&buf) == expected_hash)
}

fn compute_guard(file: &mut File, offset: u64) -> Result<(usize, u64)> {
    if offset == 0 {
        return Ok((0, 0));
    }
    let len = (offset as usize).min(GUARD_LENGTH);
    let start = offset - len as u64;
    file.seek(SeekFrom::Start(start))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf)?;
    Ok((len, fnv1a_64(&buf)))
}

/// Converts a `(date, model) -> TokenCounters` map into sorted cache buckets.
pub fn buckets_from_map(map: &BTreeMap<(String, String), TokenCounters>) -> Vec<CachedDailyBucket> {
    map.iter()
        .filter(|(_, counters)| !counters.is_empty())
        .map(|((date, model), counters)| CachedDailyBucket {
            date: date.clone(),
            model: model.clone(),
            counters: *counters,
        })
        .collect()
}

pub fn map_from_buckets(
    buckets: &[CachedDailyBucket],
) -> BTreeMap<(String, String), TokenCounters> {
    let mut map = BTreeMap::new();
    for bucket in buckets {
        map.entry((bucket.date.clone(), bucket.model.clone()))
            .or_insert_with(TokenCounters::default)
            .add_assign(bucket.counters);
    }
    map
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
