use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Binary, Nullable, Text};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::token_usage::cache::{
    CachedDailyBucket, CachedFileEntry, JsonlResumePosition, buckets_from_map, file_fingerprint,
    file_mtime_secs, map_from_buckets, read_jsonl_incremental, system_time_nanos,
};
use crate::token_usage::types::{
    TokenCounters, TokenUsageProvider, local_date_from_timestamp_ms, parse_rfc3339_ms,
};

#[derive(QueryableByName)]
struct TableNameRow {
    #[diesel(sql_type = Text)]
    name: String,
}

#[derive(QueryableByName)]
struct MetadataBlobRow {
    #[diesel(sql_type = BigInt)]
    idx: i64,
    #[diesel(sql_type = Nullable<Binary>)]
    data: Option<Vec<u8>>,
}

#[derive(QueryableByName)]
struct SingleBlobRow {
    #[diesel(sql_type = Nullable<Binary>)]
    data: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
enum ProtoValue<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

type ProtoFields<'a> = BTreeMap<u32, Vec<ProtoValue<'a>>>;

struct ParsedMetadata<'a> {
    model: String,
    model_id: u64,
    timestamp_ms: Option<i64>,
    usages: Vec<ProtoFields<'a>>,
}

struct UsageCandidate {
    timestamp_ms: i64,
    timestamp_quality: u8,
    model: String,
    model_id: u64,
    model_quality: u8,
    counters: TokenCounters,
    keys: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AgyTranscriptCursor {
    seen_steps: BTreeSet<u64>,
    last_model: String,
}

pub fn default_data_roots() -> Vec<PathBuf> {
    let home = dirs::home_dir();
    let raw_roots: Vec<PathBuf> = if let Ok(env_val) = std::env::var("ANTIGRAVITY_DATA_DIR") {
        let configured: Vec<PathBuf> = env_val
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| expand_tilde(s, home.as_deref()))
            .collect();
        if !configured.is_empty() {
            configured
        } else {
            default_home_roots(home.as_deref())
        }
    } else {
        default_home_roots(home.as_deref())
    };

    let mut seen = BTreeSet::new();
    let mut roots = Vec::new();
    for root in raw_roots {
        let canonical = fs::canonicalize(&root).unwrap_or(root);
        if seen.insert(canonical.clone()) {
            roots.push(canonical);
        }
    }
    roots
}

fn default_home_roots(home: Option<&Path>) -> Vec<PathBuf> {
    let Some(home) = home else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for subdir in ["antigravity-cli", "antigravity", "antigravity-ide"] {
        roots.push(home.join(".gemini").join(subdir));
    }
    roots.push(home.join(".config").join("antigravity"));
    roots
}

fn expand_tilde(raw: &str, home: Option<&Path>) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

pub fn scan_agy_roots(
    roots: &[PathBuf],
    min_mtime_secs: i64,
    cache_files: &mut BTreeMap<String, CachedFileEntry>,
) -> bool {
    let mut dirty = false;
    let mut covered_conv_ids = BTreeSet::new();

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let conv_dir = root.join("conversations");
        if conv_dir.is_dir() {
            dirty |= scan_conversations_db_dir(
                &conv_dir,
                min_mtime_secs,
                cache_files,
                &mut covered_conv_ids,
            );
        }

        let brain_dir = root.join("brain");
        if brain_dir.is_dir() {
            dirty |= scan_brain_transcripts_fallback(
                &brain_dir,
                min_mtime_secs,
                cache_files,
                &covered_conv_ids,
            );
        }
    }

    dirty
}

fn scan_conversations_db_dir(
    conv_dir: &Path,
    min_mtime_secs: i64,
    cache_files: &mut BTreeMap<String, CachedFileEntry>,
    covered_conv_ids: &mut BTreeSet<String>,
) -> bool {
    let Ok(entries) = fs::read_dir(conv_dir) else {
        return false;
    };
    let mut dirty = false;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("db") {
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }

        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            covered_conv_ids.insert(stem.to_owned());
        }

        let (fingerprint, effective_mtime_secs) = db_fingerprint_and_mtime(&path, &meta);
        if effective_mtime_secs < min_mtime_secs {
            continue;
        }

        let key = path.to_string_lossy().into_owned();
        if cache_files
            .get(&key)
            .is_some_and(|cached| cached.fingerprint == fingerprint)
        {
            continue;
        }

        let fallback_ts_ms = effective_mtime_secs.saturating_mul(1000);
        if let Ok(Some(daily_buckets)) = read_agy_conversation_db(&path, fallback_ts_ms) {
            let last_seen_date = daily_buckets
                .iter()
                .map(|b| b.date.as_str())
                .max()
                .map(str::to_owned);
            cache_files.insert(
                key,
                CachedFileEntry {
                    provider: TokenUsageProvider::Antigravity,
                    fingerprint,
                    last_seen_date,
                    daily_buckets,
                    tail_buckets: Vec::new(),
                    position: None,
                },
            );
            dirty = true;
        }
    }

    dirty
}

fn db_fingerprint_and_mtime(path: &Path, meta: &fs::Metadata) -> (String, i64) {
    let db_mtime = file_mtime_secs(meta);
    let db_part = format!(
        "{}:{}",
        meta.len(),
        meta.modified().map(system_time_nanos).unwrap_or(0)
    );
    let wal_path = PathBuf::from(format!("{}-wal", path.display()));
    if let Ok(wal_meta) = fs::metadata(&wal_path) {
        let wal_mtime = file_mtime_secs(&wal_meta);
        let wal_part = format!(
            "{}:{}",
            wal_meta.len(),
            wal_meta.modified().map(system_time_nanos).unwrap_or(0)
        );
        (format!("{db_part}/{wal_part}"), db_mtime.max(wal_mtime))
    } else {
        (format!("{db_part}/-"), db_mtime)
    }
}

fn sqlite_readonly_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut escaped = String::with_capacity(raw.len() + 16);
    escaped.push_str("file:");
    for ch in raw.chars() {
        match ch {
            '%' => escaped.push_str("%25"),
            '?' => escaped.push_str("%3F"),
            '#' => escaped.push_str("%23"),
            _ => escaped.push(ch),
        }
    }
    escaped.push_str("?mode=ro");
    escaped
}

pub fn read_agy_conversation_db(
    path: &Path,
    fallback_ts_ms: i64,
) -> Result<Option<Vec<CachedDailyBucket>>> {
    let uri = sqlite_readonly_uri(path);
    let mut conn = SqliteConnection::establish(&uri)
        .with_context(|| format!("Failed to open Antigravity DB {}", path.display()))?;
    let _ = conn.batch_execute("PRAGMA busy_timeout = 100;");

    let tables: BTreeSet<String> =
        diesel::sql_query("SELECT name FROM sqlite_master WHERE type = 'table'")
            .load::<TableNameRow>(&mut conn)
            .unwrap_or_default()
            .into_iter()
            .map(|row| row.name)
            .collect();

    if !tables.contains("gen_metadata") && !tables.contains("steps") {
        return Ok(None);
    }

    let gen_rows: Vec<(i64, Vec<u8>)> = if tables.contains("gen_metadata") {
        diesel::sql_query("SELECT idx, data FROM gen_metadata ORDER BY idx")
            .load::<MetadataBlobRow>(&mut conn)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|r| r.data.map(|d| (r.idx, d)))
            .collect()
    } else {
        Vec::new()
    };

    let step_rows: Vec<(i64, Vec<u8>)> = if tables.contains("steps") {
        diesel::sql_query(
            "SELECT idx, metadata AS data FROM steps WHERE metadata IS NOT NULL ORDER BY idx",
        )
        .load::<MetadataBlobRow>(&mut conn)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| r.data.map(|d| (r.idx, d)))
        .collect()
    } else {
        Vec::new()
    };

    let mut trajectory_ts_ms: Option<i64> = None;
    if tables.contains("trajectory_metadata_blob") {
        let rows = diesel::sql_query("SELECT data FROM trajectory_metadata_blob")
            .load::<SingleBlobRow>(&mut conn)
            .unwrap_or_default();
        for row in rows {
            if let Some(bytes) = row.data
                && let Ok(root) = parse_proto_fields(&bytes)
                && let Some(nested) = nested_fields(&root, 2)
                && let Some(ts) = parse_proto_timestamp(&nested)
            {
                trajectory_ts_ms = Some(ts);
                break;
            }
        }
    }

    let mut parsed_gens = Vec::with_capacity(gen_rows.len());
    for (idx, bytes) in &gen_rows {
        if let Ok(meta) = decode_metadata(bytes, false) {
            parsed_gens.push((*idx, meta));
        }
    }

    let mut parsed_steps = Vec::with_capacity(step_rows.len());
    for (idx, bytes) in &step_rows {
        if let Ok(meta) = decode_metadata(bytes, true) {
            parsed_steps.push((*idx, meta));
        }
    }

    let mut learned_models: HashMap<u64, Option<String>> = HashMap::new();
    for (_, meta) in parsed_gens.iter().chain(parsed_steps.iter()) {
        if meta.model_id > 0 && is_concrete_model(&meta.model) {
            remember_model(&mut learned_models, meta.model_id, &meta.model);
        }
    }

    let gen_by_idx: HashMap<i64, &ParsedMetadata<'_>> =
        parsed_gens.iter().map(|(idx, m)| (*idx, m)).collect();

    let mut candidates = Vec::new();
    for (is_step, entries) in [(true, &parsed_steps), (false, &parsed_gens)] {
        for (idx, meta) in entries {
            for usage in &meta.usages {
                let usage_model_id = varint_at(usage, 1);
                let model_id = if usage_model_id > 0 {
                    usage_model_id
                } else {
                    meta.model_id
                };
                let matching_gen = if is_step {
                    gen_by_idx.get(idx).copied()
                } else {
                    None
                };

                let matches = |m: &ParsedMetadata<'_>| model_id == 0 || m.model_id == model_id;
                let raw_model = if matches(meta) && !meta.model.is_empty() {
                    meta.model.clone()
                } else if let Some(g) = matching_gen
                    && matches(g)
                    && !g.model.is_empty()
                {
                    g.model.clone()
                } else {
                    String::new()
                };

                let uncached = varint_at(usage, 2);
                let raw_output = varint_at(usage, 3);
                let cache_write = varint_at(usage, 4);
                let cache_read = varint_at(usage, 5);
                let reasoning = varint_at(usage, 9);
                let non_reasoning_output = varint_at(usage, 10);
                let output = raw_output.max(reasoning.saturating_add(non_reasoning_output));
                let counters = TokenCounters {
                    input_uncached: uncached,
                    cache_read,
                    cache_write,
                    cache_write_1h: 0,
                    output,
                    reasoning: reasoning.min(output),
                };
                if counters.is_empty() {
                    continue;
                }

                let mut keys = Vec::new();
                for field_num in [11u32, 12, 7] {
                    let id = text_at(usage, field_num);
                    if !id.is_empty() {
                        keys.push(format!("agy:{field_num}:{id}"));
                    }
                }

                let model_quality = if is_concrete_model(&raw_model) {
                    4
                } else if !raw_model.is_empty() {
                    1
                } else {
                    0
                };
                let (timestamp_ms, timestamp_quality) = match (meta.timestamp_ms, trajectory_ts_ms)
                {
                    (Some(ts), _) => (ts, 2),
                    (None, Some(ts)) => (ts, 1),
                    (None, None) => (fallback_ts_ms, 0),
                };

                candidates.push(UsageCandidate {
                    timestamp_ms,
                    timestamp_quality,
                    model: raw_model,
                    model_id,
                    model_quality,
                    counters,
                    keys,
                });
            }
        }
    }

    // Resolve model names before deduplicating across steps and gen_metadata.
    for candidate in &mut candidates {
        if candidate.model_quality < 4 {
            if let Some(Some(learned)) = learned_models.get(&candidate.model_id) {
                candidate.model = learned.clone();
                candidate.model_quality = 3;
            } else if let Some(fallback) = fallback_model_name(candidate.model_id) {
                candidate.model = fallback.to_owned();
                candidate.model_quality = 2;
            } else if candidate.model.is_empty() {
                candidate.model = if candidate.model_id > 0 {
                    format!("antigravity-model-{}", candidate.model_id)
                } else {
                    "antigravity-unknown".to_owned()
                };
            }
        }
    }

    let merged = merge_candidates(candidates);
    let mut buckets: BTreeMap<(String, String), TokenCounters> = BTreeMap::new();
    for item in merged {
        let Some(date) = local_date_from_timestamp_ms(item.timestamp_ms) else {
            continue;
        };
        buckets
            .entry((date.format("%Y-%m-%d").to_string(), item.model))
            .or_default()
            .add_assign(item.counters);
    }

    Ok(Some(buckets_from_map(&buckets)))
}

fn merge_candidates(candidates: Vec<UsageCandidate>) -> Vec<UsageCandidate> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let mut parent: Vec<usize> = (0..candidates.len()).collect();
    let mut groups: Vec<Option<UsageCandidate>> = candidates.into_iter().map(Some).collect();
    let mut key_owner: HashMap<String, usize> = HashMap::new();

    for idx in 0..groups.len() {
        let keys = groups[idx]
            .as_ref()
            .map(|c| c.keys.clone())
            .unwrap_or_default();
        for key in keys {
            if let Some(&existing) = key_owner.get(&key) {
                union_groups(&mut parent, &mut groups, existing, idx);
            } else {
                key_owner.insert(key, idx);
            }
        }
    }

    groups
        .into_iter()
        .enumerate()
        .filter_map(|(i, item)| (find_root(&mut parent, i) == i).then_some(item).flatten())
        .collect()
}

fn find_root(parent: &mut [usize], mut idx: usize) -> usize {
    while parent[idx] != idx {
        parent[idx] = parent[parent[idx]];
        idx = parent[idx];
    }
    idx
}

fn union_groups(
    parent: &mut [usize],
    groups: &mut [Option<UsageCandidate>],
    left: usize,
    right: usize,
) {
    let a = find_root(parent, left);
    let b = find_root(parent, right);
    if a == b {
        return;
    }
    let (target_idx, source_idx) = if a < b { (a, b) } else { (b, a) };
    let Some(source) = groups[source_idx].take() else {
        parent[source_idx] = target_idx;
        return;
    };
    if let Some(target) = groups[target_idx].as_mut() {
        if source.model_quality > target.model_quality {
            target.model = source.model;
            target.model_quality = source.model_quality;
        }
        if source.timestamp_quality > target.timestamp_quality
            || (source.timestamp_quality == target.timestamp_quality
                && source.timestamp_ms < target.timestamp_ms)
        {
            target.timestamp_ms = source.timestamp_ms;
            target.timestamp_quality = source.timestamp_quality;
        }
        target.counters = target.counters.max_per_channel(source.counters);
    }
    parent[source_idx] = target_idx;
}

fn decode_metadata(bytes: &[u8], is_step: bool) -> Result<ParsedMetadata<'_>> {
    let root = parse_proto_fields(bytes)?;
    let data = if is_step {
        root
    } else {
        let Some(inner) = bytes_at(&root, 1) else {
            bail!("missing generation metadata payload");
        };
        parse_proto_fields(inner)?
    };

    let model_fields = if is_step {
        nested_fields(&data, 24).unwrap_or_default()
    } else {
        data.clone()
    };

    let mut usages = Vec::new();
    let usage_field = if is_step { 9 } else { 4 };
    let primary_usage = bytes_at(&data, usage_field).and_then(|b| parse_proto_fields(b).ok());
    let primary_model_id = primary_usage.as_ref().map_or(0, |u| varint_at(u, 1));
    if let Some(usage) = primary_usage {
        usages.push(usage);
    }

    let retry_field = if is_step { 28 } else { 17 };
    if let Some(retries) = data.get(&retry_field) {
        for retry in retries {
            if let ProtoValue::Bytes(retry_bytes) = retry
                && let Ok(retry_msg) = parse_proto_fields(retry_bytes)
                && let Some(retry_usage_bytes) = bytes_at(&retry_msg, 2)
                && let Ok(retry_usage) = parse_proto_fields(retry_usage_bytes)
            {
                usages.push(retry_usage);
            }
        }
    }

    let name_fields = if is_step { [12u32, 8] } else { [19u32, 21] };
    let names: Vec<String> = name_fields
        .into_iter()
        .map(|f| normalize_model_name(&text_at(&model_fields, f)))
        .collect();
    let model = names
        .iter()
        .find(|n| is_concrete_model(n))
        .or_else(|| {
            names
                .iter()
                .find(|n| !n.is_empty() && !n.starts_with("model_") && !n.starts_with("model-"))
        })
        .cloned()
        .unwrap_or_default();

    let model_id_field = if is_step { 1 } else { 3 };
    let meta_model_id = varint_at(&model_fields, model_id_field);
    let model_id = if meta_model_id > 0 {
        meta_model_id
    } else {
        primary_model_id
    };

    let timestamp_ms = if is_step {
        nested_fields(&data, 8)
            .and_then(|f| parse_proto_timestamp(&f))
            .or_else(|| nested_fields(&data, 1).and_then(|f| parse_proto_timestamp(&f)))
    } else {
        nested_fields(&data, 9)
            .and_then(|n| nested_fields(&n, 4))
            .and_then(|f| parse_proto_timestamp(&f))
    };

    Ok(ParsedMetadata {
        model,
        model_id,
        timestamp_ms,
        usages,
    })
}

fn parse_proto_fields(bytes: &[u8]) -> Result<ProtoFields<'_>> {
    let mut offset = 0usize;
    let mut fields: ProtoFields<'_> = BTreeMap::new();

    while offset < bytes.len() {
        let tag = read_varint(bytes, &mut offset)?;
        let field_num = (tag >> 3) as u32;
        let wire_type = tag & 0x7;
        if field_num == 0 {
            bail!("invalid protobuf field number 0");
        }
        match wire_type {
            0 => {
                let value = read_varint(bytes, &mut offset)?;
                fields
                    .entry(field_num)
                    .or_default()
                    .push(ProtoValue::Varint(value));
            }
            1 => {
                if offset + 8 > bytes.len() {
                    bail!("truncated 64-bit protobuf field");
                }
                offset += 8;
            }
            2 => {
                let len = read_varint(bytes, &mut offset)? as usize;
                if offset.checked_add(len).is_none_or(|end| end > bytes.len()) {
                    bail!("truncated length-delimited protobuf field");
                }
                let slice = &bytes[offset..offset + len];
                offset += len;
                fields
                    .entry(field_num)
                    .or_default()
                    .push(ProtoValue::Bytes(slice));
            }
            5 => {
                if offset + 4 > bytes.len() {
                    bail!("truncated 32-bit protobuf field");
                }
                offset += 4;
            }
            _ => bail!("unsupported protobuf wire type {wire_type}"),
        }
    }

    Ok(fields)
}

fn read_varint(bytes: &[u8], offset: &mut usize) -> Result<u64> {
    let mut value = 0u64;
    let mut shift = 0u32;
    for _ in 0..10 {
        let Some(&byte) = bytes.get(*offset) else {
            bail!("unexpected EOF while reading varint");
        };
        *offset += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
    }
    bail!("varint overflow")
}

fn varint_at(fields: &ProtoFields<'_>, key: u32) -> u64 {
    match fields.get(&key).and_then(|v| v.first()) {
        Some(ProtoValue::Varint(n)) => *n,
        _ => 0,
    }
}

fn bytes_at<'a>(fields: &ProtoFields<'a>, key: u32) -> Option<&'a [u8]> {
    match fields.get(&key).and_then(|v| v.first()) {
        Some(ProtoValue::Bytes(b)) => Some(b),
        _ => None,
    }
}

fn nested_fields<'a>(fields: &ProtoFields<'a>, key: u32) -> Option<ProtoFields<'a>> {
    bytes_at(fields, key).and_then(|b| parse_proto_fields(b).ok())
}

fn text_at(fields: &ProtoFields<'_>, key: u32) -> String {
    bytes_at(fields, key)
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

fn parse_proto_timestamp(fields: &ProtoFields<'_>) -> Option<i64> {
    let seconds = varint_at(fields, 1);
    if seconds == 0 {
        return None;
    }
    let nanos = varint_at(fields, 2);
    let ms = (seconds as i64)
        .checked_mul(1000)?
        .checked_add((nanos / 1_000_000) as i64)?;
    Some(ms)
}

fn normalize_model_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let mut normalized = String::with_capacity(lower.len());
    let mut prev_dash = false;
    for ch in lower.chars() {
        if ch.is_ascii_whitespace() || ch == '(' || ch == ')' {
            if !prev_dash && !normalized.is_empty() {
                normalized.push('-');
                prev_dash = true;
            }
        } else {
            normalized.push(ch);
            prev_dash = ch == '-';
        }
    }
    normalized.trim_end_matches('-').to_owned()
}

fn is_concrete_model(model: &str) -> bool {
    model.starts_with("gemini-") || model.starts_with("claude-") || model.starts_with("gpt-")
}

fn remember_model(models: &mut HashMap<u64, Option<String>>, id: u64, name: &str) {
    match models.get(&id) {
        None => {
            models.insert(id, Some(name.to_owned()));
        }
        Some(Some(prev)) if prev == name => {}
        Some(_) => {
            models.insert(id, None);
        }
    }
}

fn fallback_model_name(model_id: u64) -> Option<&'static str> {
    match model_id {
        246 => Some("gemini-2.5-pro"),
        312 => Some("gemini-2.5-flash"),
        313 | 329 => Some("gemini-2.5-flash-thinking"),
        330 => Some("gemini-2.5-flash-lite"),
        281 | 282 => Some("claude-sonnet-4"),
        290 | 291 => Some("claude-opus-4"),
        333 | 334 => Some("claude-sonnet-4-5"),
        340 | 341 => Some("claude-haiku-4-5"),
        342 => Some("gpt-oss-120b-medium"),
        1026 => Some("claude-opus-4-6"),
        1035 => Some("claude-sonnet-4-6"),
        1016 | 1036 | 1037 => Some("gemini-3.1-pro"),
        1018 | 1047 | 1084 => Some("gemini-3-flash-preview"),
        1020 => Some("gemini-3.5-flash-medium"),
        1021 => Some("gemini-3.1-flash-image"),
        1050 => Some("gemini-3.1-flash-lite"),
        1071 => Some("gemini-3.6-flash-high"),
        1072 => Some("gemini-3.6-flash-medium"),
        1073 => Some("gemini-3.6-flash-low"),
        1132 | 1133 => Some("gemini-3.5-flash-high"),
        1187 => Some("gemini-3.5-flash-extra-low"),
        1196 | 1266 => Some("gemini-3.6-flash"),
        1298 => Some("gemini-3.7-flash-high"),
        1299 => Some("gemini-3.7-flash-medium"),
        1300 => Some("gemini-3.7-flash-low"),
        1301 => Some("gemini-3.7-flash-tiered"),
        1318 => Some("gemini-3.8-flash-high"),
        1319 => Some("gemini-3.8-flash-medium"),
        1320 => Some("gemini-3.8-flash-low"),
        1322 => Some("gemini-3.8-flash-tiered"),
        1402 => Some("claude-opus-5-5"),
        1417..=1419 => Some("gemini-4-argon"),
        1427 | 1437 => Some("gemini-4-carbon"),
        1525..=1527 => Some("gemini-4-hydrogen"),
        1532 | 1533 => Some("gemini-4-neon"),
        1537 => Some("gemini-pro-orchestrator-neon"),
        1667 => Some("gemini-pro-orchestrator"),
        1669 => Some("gemini-4-hydrogen-orchestrator"),
        _ => None,
    }
}

fn scan_brain_transcripts_fallback(
    brain_dir: &Path,
    min_mtime_secs: i64,
    cache_files: &mut BTreeMap<String, CachedFileEntry>,
    covered_conv_ids: &BTreeSet<String>,
) -> bool {
    let Ok(entries) = fs::read_dir(brain_dir) else {
        return false;
    };
    let mut dirty = false;

    for entry in entries.flatten() {
        let conv_dir = entry.path();
        if !conv_dir.is_dir() {
            continue;
        }
        let Some(conv_id) = conv_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if covered_conv_ids.contains(conv_id) {
            continue;
        }
        let transcript = conv_dir
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        let Ok(meta) = fs::metadata(&transcript) else {
            continue;
        };
        if !meta.is_file() || file_mtime_secs(&meta) < min_mtime_secs {
            continue;
        }
        let key = transcript.to_string_lossy().into_owned();
        let fingerprint = file_fingerprint(&meta);
        if cache_files
            .get(&key)
            .is_some_and(|cached| cached.fingerprint == fingerprint)
        {
            continue;
        }
        let previous = cache_files.get(&key);
        if let Ok(updated) = scan_agy_transcript_file(&transcript, fingerprint, previous) {
            cache_files.insert(key, updated);
            dirty = true;
        }
    }

    dirty
}

pub fn scan_agy_transcript_file(
    path: &Path,
    fingerprint: String,
    previous: Option<&CachedFileEntry>,
) -> Result<CachedFileEntry> {
    let prev_pos = previous.and_then(|e| e.position.as_ref());
    let mut committed_lines = Vec::new();
    let mut tail_line = None;

    let summary = read_jsonl_incremental(path, prev_pos, |line, is_tail| {
        if !line.contains("\"input_tokens\"") && !line.contains("\"output_tokens\"") {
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
            .and_then(|p| serde_json::from_value::<AgyTranscriptCursor>(p.state.clone()).ok())
            .unwrap_or_default()
    } else {
        AgyTranscriptCursor::default()
    };

    for line in &committed_lines {
        process_agy_transcript_line(line, &mut cursor, &mut buckets);
    }

    let mut tail_map = BTreeMap::new();
    if let Some(tail) = &tail_line {
        let mut tail_cursor = cursor.clone();
        process_agy_transcript_line(tail, &mut tail_cursor, &mut tail_map);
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
        provider: TokenUsageProvider::Antigravity,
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

fn process_agy_transcript_line(
    line: &str,
    cursor: &mut AgyTranscriptCursor,
    buckets: &mut BTreeMap<(String, String), TokenCounters>,
) {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let Some(obj) = value.as_object() else {
        return;
    };
    if let Some(step_index) = obj.get("step_index").and_then(Value::as_u64)
        && !cursor.seen_steps.insert(step_index)
    {
        return;
    }
    let Some(ts_ms) = obj
        .get("created_at")
        .and_then(Value::as_str)
        .and_then(parse_rfc3339_ms)
    else {
        return;
    };
    let Some(date) = local_date_from_timestamp_ms(ts_ms) else {
        return;
    };

    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(|m| {
            cursor.last_model = m.to_owned();
            m.to_owned()
        })
        .unwrap_or_else(|| {
            if !cursor.last_model.is_empty() {
                cursor.last_model.clone()
            } else {
                "antigravity".to_owned()
            }
        });

    // In AGY transcripts, input_tokens excludes cache_read_tokens.
    let counters = TokenCounters {
        input_uncached: obj.get("input_tokens").and_then(Value::as_u64).unwrap_or(0),
        cache_read: obj
            .get("cache_read_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cache_write: 0,
        cache_write_1h: 0,
        output: obj
            .get("output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        reasoning: 0,
    };
    if counters.is_empty() {
        return;
    }

    buckets
        .entry((date.format("%Y-%m-%d").to_string(), model))
        .or_default()
        .add_assign(counters);
}

#[cfg(test)]
#[path = "agy_tests.rs"]
mod tests;
