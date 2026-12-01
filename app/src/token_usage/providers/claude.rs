use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use walkdir::WalkDir;

use crate::token_usage::cache::{
    CachedFileEntry, JsonlResumePosition, buckets_from_map, file_fingerprint, file_mtime_secs,
    map_from_buckets, read_jsonl_incremental,
};
use crate::token_usage::types::{
    TokenCounters, TokenUsageProvider, local_date_from_timestamp_ms, parse_rfc3339_ms,
};

const CLAUDE_SYNTHETIC_MODEL: &str = "<synthetic>";
const MAX_TRACKED_KEYS_PER_FILE: usize = 50_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ClaudeSeenEntry {
    date: String,
    model: String,
    counters: TokenCounters,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ClaudeFileCursor {
    seen: HashMap<String, ClaudeSeenEntry>,
}

struct ParsedClaudeRecord {
    dedupe_key: Option<String>,
    date: String,
    model: String,
    counters: TokenCounters,
}

pub fn default_projects_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("projects"));
        }
    }
    dirs::home_dir().map(|h| h.join(".claude").join("projects"))
}

pub fn scan_claude_dir(
    projects_dir: &Path,
    min_mtime_secs: i64,
    cache_files: &mut BTreeMap<String, CachedFileEntry>,
) -> bool {
    if !projects_dir.is_dir() {
        return false;
    }

    let mut dirty = false;
    for entry in WalkDir::new(projects_dir)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        let Ok(meta) = fs::metadata(path) else {
            continue;
        };
        if file_mtime_secs(&meta) < min_mtime_secs {
            continue;
        }

        let key = path.to_string_lossy().into_owned();
        let fingerprint = file_fingerprint(&meta);
        if cache_files
            .get(&key)
            .is_some_and(|cached| cached.fingerprint == fingerprint)
        {
            continue;
        }

        let previous = cache_files.get(&key);
        if let Ok(updated) = scan_claude_file(path, fingerprint, previous) {
            cache_files.insert(key, updated);
            dirty = true;
        }
    }
    dirty
}

pub fn scan_claude_file(
    path: &Path,
    fingerprint: String,
    previous: Option<&CachedFileEntry>,
) -> Result<CachedFileEntry> {
    let prev_pos = previous.and_then(|entry| entry.position.as_ref());
    let mut committed_lines = Vec::new();
    let mut tail_line = None;

    let summary = read_jsonl_incremental(path, prev_pos, |line, is_tail| {
        if !line.contains("\"usage\"") || !line.contains("\"assistant\"") {
            return;
        }
        if is_tail {
            tail_line = Some(line.to_owned());
        } else {
            committed_lines.push(line.to_owned());
        }
    })?;

    let mut buckets = if summary.resumed {
        previous
            .map(|p| map_from_buckets(&p.daily_buckets))
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };

    let mut cursor = if summary.resumed {
        prev_pos
            .and_then(|p| serde_json::from_value::<ClaudeFileCursor>(p.state.clone()).ok())
            .unwrap_or_default()
    } else {
        ClaudeFileCursor::default()
    };

    for line in &committed_lines {
        for record in parse_claude_line(line) {
            apply_record(&mut buckets, &mut cursor, record);
        }
    }

    let mut tail_map = BTreeMap::new();
    if let Some(tail) = &tail_line {
        let mut tail_cursor = cursor.clone();
        for record in parse_claude_line(tail) {
            apply_record(&mut tail_map, &mut tail_cursor, record);
        }
    }

    let daily_buckets = buckets_from_map(&buckets);
    let tail_buckets = buckets_from_map(&tail_map);
    let last_seen_date = daily_buckets
        .iter()
        .chain(tail_buckets.iter())
        .map(|b| b.date.as_str())
        .max()
        .map(str::to_owned);

    Ok(CachedFileEntry {
        provider: TokenUsageProvider::ClaudeCode,
        fingerprint,
        last_seen_date,
        daily_buckets,
        tail_buckets,
        position: Some(JsonlResumePosition {
            resume_offset: summary.new_offset,
            guard_len: summary.guard_len,
            guard_hash: summary.guard_hash,
            state: serde_json::to_value(cursor).unwrap_or(Value::Null),
        }),
    })
}

fn apply_record(
    buckets: &mut BTreeMap<(String, String), TokenCounters>,
    cursor: &mut ClaudeFileCursor,
    record: ParsedClaudeRecord,
) {
    if record.counters.is_empty() {
        return;
    }

    if let Some(key) = record.dedupe_key {
        if let Some(existing) = cursor.seen.get_mut(&key) {
            let updated = existing.counters.max_per_channel(record.counters);
            let delta = updated.saturating_sub(existing.counters);
            if !delta.is_empty() {
                buckets
                    .entry((existing.date.clone(), existing.model.clone()))
                    .or_default()
                    .add_assign(delta);
                existing.counters = updated;
            }
            return;
        }

        buckets
            .entry((record.date.clone(), record.model.clone()))
            .or_default()
            .add_assign(record.counters);

        if cursor.seen.len() < MAX_TRACKED_KEYS_PER_FILE {
            cursor.seen.insert(
                key,
                ClaudeSeenEntry {
                    date: record.date,
                    model: record.model,
                    counters: record.counters,
                },
            );
        }
    } else {
        buckets
            .entry((record.date, record.model))
            .or_default()
            .add_assign(record.counters);
    }
}

fn parse_claude_line(line: &str) -> Vec<ParsedClaudeRecord> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    let Some(obj) = value.as_object() else {
        return Vec::new();
    };
    if obj.get("type").and_then(Value::as_str) != Some("assistant") {
        return Vec::new();
    }
    if obj.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true)
        || obj.get("isSynthetic").and_then(Value::as_bool) == Some(true)
    {
        return Vec::new();
    }
    let Some(message) = obj.get("message").and_then(Value::as_object) else {
        return Vec::new();
    };
    let Some(usage) = message.get("usage").and_then(Value::as_object) else {
        return Vec::new();
    };
    let Some(ts_ms) = obj
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(parse_rfc3339_ms)
    else {
        return Vec::new();
    };
    let Some(local_date) = local_date_from_timestamp_ms(ts_ms) else {
        return Vec::new();
    };
    let date = local_date.format("%Y-%m-%d").to_string();

    let model = message
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if model.is_empty() || model == CLAUDE_SYNTHETIC_MODEL {
        return Vec::new();
    }

    let session_id = obj
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let msg_id = message.get("id").and_then(Value::as_str);
    let req_id = obj.get("requestId").and_then(Value::as_str);
    let base_key = match (msg_id, req_id) {
        (None, None) => None,
        _ => Some(format!(
            "{session_id}:{}:{}",
            msg_id.unwrap_or_default(),
            req_id.unwrap_or_default()
        )),
    };

    let mut records = vec![ParsedClaudeRecord {
        dedupe_key: base_key.clone(),
        date: date.clone(),
        model: model.to_owned(),
        counters: extract_claude_counters(usage),
    }];

    // Advisor iterations run on a separate model and are excluded from top-level usage.
    if let Some(iterations) = usage.get("iterations").and_then(Value::as_array) {
        for (idx, iteration) in iterations.iter().enumerate() {
            let Some(iter_obj) = iteration.as_object() else {
                continue;
            };
            if iter_obj.get("type").and_then(Value::as_str) != Some("advisor_message") {
                continue;
            }
            let advisor_model = iter_obj
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if advisor_model.is_empty() || advisor_model == CLAUDE_SYNTHETIC_MODEL {
                continue;
            }
            records.push(ParsedClaudeRecord {
                dedupe_key: base_key.as_ref().map(|k| format!("{k}:advisor:{idx}")),
                date: date.clone(),
                model: advisor_model.to_owned(),
                counters: extract_claude_counters(iter_obj),
            });
        }
    }

    records
}

fn extract_claude_counters(usage: &serde_json::Map<String, Value>) -> TokenCounters {
    let input_uncached = u64_field(usage, "input_tokens");
    let cache_read = u64_field(usage, "cache_read_input_tokens");
    let cache_write = u64_field(usage, "cache_creation_input_tokens");
    let cache_write_1h = usage
        .get("cache_creation")
        .and_then(Value::as_object)
        .map_or(0, |cc| u64_field(cc, "ephemeral_1h_input_tokens"))
        .min(cache_write);
    let output = u64_field(usage, "output_tokens");
    let reasoning = usage
        .get("output_tokens_details")
        .and_then(Value::as_object)
        .map_or(0, |details| u64_field(details, "thinking_tokens"))
        .min(output);

    TokenCounters {
        input_uncached,
        cache_read,
        cache_write,
        cache_write_1h,
        output,
        reasoning,
    }
}

fn u64_field(map: &serde_json::Map<String, Value>, key: &str) -> u64 {
    map.get(key).and_then(Value::as_u64).unwrap_or(0)
}

#[cfg(test)]
#[path = "claude_tests.rs"]
mod tests;
