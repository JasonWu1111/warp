use std::collections::{BTreeMap, BTreeSet};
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

/// Forked Codex/TRAE rollouts copy ancestor history in a rapid burst (typically <40ms gaps);
/// real child turns happen after an API round-trip.
const FORK_COPY_MAX_GAP_MS: i64 = 1_000;
const MAX_TRACKED_RESPONSE_IDS: usize = 50_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct RawCodexUsage {
    input_tokens: u64,
    cached_input_tokens: u64,
    cache_write_input_tokens: u64,
    output_tokens: u64,
    reasoning_output_tokens: u64,
}

impl RawCodexUsage {
    fn from_json(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let input_tokens = obj.get("input_tokens").and_then(Value::as_u64)?;
        let output_tokens = obj.get("output_tokens").and_then(Value::as_u64)?;
        let cached_input_tokens = obj
            .get("cached_input_tokens")
            .or_else(|| obj.get("cache_read_input_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cache_write_input_tokens = obj
            .get("cache_creation_input_tokens")
            .or_else(|| obj.get("cache_write_input_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let reasoning_output_tokens = obj
            .get("reasoning_output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);

        Some(Self {
            input_tokens,
            cached_input_tokens,
            cache_write_input_tokens,
            output_tokens,
            reasoning_output_tokens,
        })
    }

    fn is_monotonic_over(self, previous: Self) -> bool {
        self.input_tokens >= previous.input_tokens
            && self.cached_input_tokens >= previous.cached_input_tokens
            && self.cache_write_input_tokens >= previous.cache_write_input_tokens
            && self.output_tokens >= previous.output_tokens
            && self.reasoning_output_tokens >= previous.reasoning_output_tokens
    }

    fn saturating_sub(self, previous: Self) -> Self {
        Self {
            input_tokens: self.input_tokens.saturating_sub(previous.input_tokens),
            cached_input_tokens: self
                .cached_input_tokens
                .saturating_sub(previous.cached_input_tokens),
            cache_write_input_tokens: self
                .cache_write_input_tokens
                .saturating_sub(previous.cache_write_input_tokens),
            output_tokens: self.output_tokens.saturating_sub(previous.output_tokens),
            reasoning_output_tokens: self
                .reasoning_output_tokens
                .saturating_sub(previous.reasoning_output_tokens),
        }
    }

    fn magnitude(self) -> u64 {
        self.input_tokens
            .saturating_add(self.cached_input_tokens)
            .saturating_add(self.cache_write_input_tokens)
            .saturating_add(self.output_tokens)
            .saturating_add(self.reasoning_output_tokens)
    }

    fn to_counters(self) -> TokenCounters {
        let cached = self.cached_input_tokens.min(self.input_tokens);
        let cache_write = self
            .cache_write_input_tokens
            .min(self.input_tokens.saturating_sub(cached));
        let input_uncached = self
            .input_tokens
            .saturating_sub(cached.saturating_add(cache_write));
        let reasoning = self.reasoning_output_tokens.min(self.output_tokens);

        TokenCounters {
            input_uncached,
            cache_read: cached,
            cache_write,
            cache_write_1h: 0,
            output: self.output_tokens,
            reasoning,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CodexFamilyCursor {
    current_model: String,
    saw_session_meta: bool,
    suppressing_fork_copies: bool,
    fork_copy_anchor_ms: i64,
    /// Once `token_usage_record` appears in a rollout, `event_msg/token_count` is ignored so the
    /// same request is never double-counted.
    saw_token_usage_record: bool,
    seen_response_ids: BTreeSet<String>,
    last_cumulative: Option<RawCodexUsage>,
}

pub fn default_codex_sessions_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("CODEX_HOME") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("sessions"));
        }
    }
    dirs::home_dir().map(|h| h.join(".codex").join("sessions"))
}

pub fn default_trae_sessions_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".trae").join("cli").join("sessions"))
}

pub fn scan_sessions_dir(
    provider: TokenUsageProvider,
    sessions_dir: &Path,
    min_mtime_secs: i64,
    cache_files: &mut BTreeMap<String, CachedFileEntry>,
) -> bool {
    if !sessions_dir.is_dir() {
        return false;
    }

    let mut dirty = false;
    for entry in WalkDir::new(sessions_dir)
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
        if let Ok(updated) = scan_rollout_file(provider, path, fingerprint, previous) {
            cache_files.insert(key, updated);
            dirty = true;
        }
    }
    dirty
}

pub fn scan_rollout_file(
    provider: TokenUsageProvider,
    path: &Path,
    fingerprint: String,
    previous: Option<&CachedFileEntry>,
) -> Result<CachedFileEntry> {
    let prev_pos = previous.and_then(|entry| entry.position.as_ref());
    let mut committed_lines = Vec::new();
    let mut tail_line = None;

    let summary = read_jsonl_incremental(path, prev_pos, |line, is_tail| {
        if !is_relevant_rollout_line(line) {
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
            .and_then(|p| serde_json::from_value::<CodexFamilyCursor>(p.state.clone()).ok())
            .unwrap_or_default()
    } else {
        CodexFamilyCursor::default()
    };

    for line in &committed_lines {
        process_rollout_line(line, &mut cursor, &mut buckets);
    }

    let mut tail_map = BTreeMap::new();
    if let Some(tail) = &tail_line {
        let mut tail_cursor = cursor.clone();
        process_rollout_line(tail, &mut tail_cursor, &mut tail_map);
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
        provider,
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

fn is_relevant_rollout_line(line: &str) -> bool {
    line.contains("\"token_usage_record\"")
        || line.contains("\"token_count\"")
        || line.contains("\"turn_context\"")
        || line.contains("\"session_meta\"")
}

fn is_forked_session_meta(payload: &serde_json::Map<String, Value>) -> bool {
    if payload
        .get("forked_from_id")
        .and_then(Value::as_str)
        .is_some()
    {
        return true;
    }
    payload
        .get("source")
        .and_then(Value::as_object)
        .and_then(|s| s.get("subagent"))
        .and_then(Value::as_object)
        .and_then(|s| s.get("thread_spawn"))
        .and_then(Value::as_object)
        .and_then(|s| s.get("parent_thread_id"))
        .and_then(Value::as_str)
        .is_some()
}

fn is_fork_copy(cursor: &mut CodexFamilyCursor, timestamp_ms: i64) -> bool {
    if !cursor.suppressing_fork_copies {
        return false;
    }
    if timestamp_ms.saturating_sub(cursor.fork_copy_anchor_ms) < FORK_COPY_MAX_GAP_MS {
        cursor.fork_copy_anchor_ms = timestamp_ms;
        true
    } else {
        cursor.suppressing_fork_copies = false;
        false
    }
}

fn looks_like_stale_regression(
    current: RawCodexUsage,
    previous: RawCodexUsage,
    last: RawCodexUsage,
) -> bool {
    let prev_mag = previous.magnitude();
    let curr_mag = current.magnitude();
    let last_mag = last.magnitude();
    if prev_mag == 0 || curr_mag == 0 || last_mag == 0 {
        return false;
    }
    curr_mag.saturating_mul(100) >= prev_mag.saturating_mul(98)
        || curr_mag.saturating_add(last_mag.saturating_mul(2)) >= prev_mag
}

fn process_rollout_line(
    line: &str,
    cursor: &mut CodexFamilyCursor,
    buckets: &mut BTreeMap<(String, String), TokenCounters>,
) {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let Some(obj) = value.as_object() else {
        return;
    };
    let Some(record_type) = obj.get("type").and_then(Value::as_str) else {
        return;
    };
    let Some(payload) = obj.get("payload").and_then(Value::as_object) else {
        return;
    };

    match record_type {
        "session_meta" => {
            if cursor.saw_session_meta {
                return;
            }
            cursor.saw_session_meta = true;
            if is_forked_session_meta(payload)
                && let Some(ts_ms) = obj
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(parse_rfc3339_ms)
            {
                cursor.suppressing_fork_copies = true;
                cursor.fork_copy_anchor_ms = ts_ms;
            }
        }
        "turn_context" => {
            if let Some(model) = payload.get("model").and_then(Value::as_str)
                && !model.is_empty()
            {
                cursor.current_model = model.to_owned();
            }
        }
        "token_usage_record" => {
            cursor.saw_token_usage_record = true;
            let Some(ts_ms) = obj
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(parse_rfc3339_ms)
            else {
                return;
            };
            if is_fork_copy(cursor, ts_ms) {
                return;
            }
            if let Some(response_id) = payload.get("response_id").and_then(Value::as_str)
                && !response_id.is_empty()
            {
                if cursor.seen_response_ids.contains(response_id) {
                    return;
                }
                if cursor.seen_response_ids.len() < MAX_TRACKED_RESPONSE_IDS {
                    cursor.seen_response_ids.insert(response_id.to_owned());
                }
            }
            let model = payload
                .get("model_identity")
                .and_then(Value::as_object)
                .and_then(|id| id.get("model"))
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty())
                .map(|m| {
                    cursor.current_model = m.to_owned();
                    m.to_owned()
                })
                .unwrap_or_else(|| fallback_model(&cursor.current_model));

            let Some(usage) = payload.get("usage").and_then(RawCodexUsage::from_json) else {
                return;
            };
            let counters = usage.to_counters();
            if counters.is_empty() {
                return;
            }
            let Some(date) = local_date_from_timestamp_ms(ts_ms) else {
                return;
            };
            buckets
                .entry((date.format("%Y-%m-%d").to_string(), model))
                .or_default()
                .add_assign(counters);
        }
        "event_msg" => {
            if cursor.saw_token_usage_record {
                return;
            }
            if payload.get("type").and_then(Value::as_str) != Some("token_count") {
                return;
            }
            let Some(info) = payload.get("info").and_then(Value::as_object) else {
                return;
            };
            let Some(ts_ms) = obj
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(parse_rfc3339_ms)
            else {
                return;
            };

            let total = info
                .get("total_token_usage")
                .and_then(RawCodexUsage::from_json);
            let last = info
                .get("last_token_usage")
                .and_then(RawCodexUsage::from_json);

            if is_fork_copy(cursor, ts_ms) {
                if let Some(total) = total {
                    cursor.last_cumulative = Some(total);
                }
                return;
            }

            let delta = resolve_checkpoint_delta(total, last, &mut cursor.last_cumulative);
            let Some(delta) = delta else {
                return;
            };
            let counters = delta.to_counters();
            if counters.is_empty() {
                return;
            }
            let Some(date) = local_date_from_timestamp_ms(ts_ms) else {
                return;
            };
            let model = extract_token_count_model(payload)
                .unwrap_or_else(|| fallback_model(&cursor.current_model));

            buckets
                .entry((date.format("%Y-%m-%d").to_string(), model))
                .or_default()
                .add_assign(counters);
        }
        _ => {}
    }
}

fn resolve_checkpoint_delta(
    total: Option<RawCodexUsage>,
    last: Option<RawCodexUsage>,
    previous: &mut Option<RawCodexUsage>,
) -> Option<RawCodexUsage> {
    match (total, last, *previous) {
        (Some(curr), Some(last), Some(prev)) => {
            if curr == prev {
                return None;
            }
            if curr.is_monotonic_over(prev) {
                *previous = Some(curr);
                Some(curr.saturating_sub(prev))
            } else if looks_like_stale_regression(curr, prev, last) {
                None
            } else {
                // Compaction or session rebase reset the running totals; bill the turn delta.
                *previous = Some(curr);
                Some(last)
            }
        }
        (Some(curr), Some(last), None) => {
            *previous = Some(curr);
            Some(last)
        }
        (Some(curr), None, Some(prev)) => {
            if curr == prev {
                return None;
            }
            if curr.is_monotonic_over(prev) {
                *previous = Some(curr);
                Some(curr.saturating_sub(prev))
            } else {
                *previous = Some(curr);
                None
            }
        }
        (Some(curr), None, None) => {
            *previous = Some(curr);
            Some(curr)
        }
        (None, Some(last), _) => Some(last),
        (None, None, _) => None,
    }
}

fn extract_token_count_model(payload: &serde_json::Map<String, Value>) -> Option<String> {
    payload
        .get("context")
        .and_then(Value::as_object)
        .and_then(|c| c.get("model"))
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
}

fn fallback_model(current_model: &str) -> String {
    if current_model.is_empty() {
        "unknown".to_owned()
    } else {
        current_model.to_owned()
    }
}

#[cfg(test)]
#[path = "codex_family_tests.rs"]
mod tests;
