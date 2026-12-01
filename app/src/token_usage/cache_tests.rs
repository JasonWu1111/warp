use std::fs::OpenOptions;
use std::io::Write;

use chrono::NaiveDate;
use tempfile::tempdir;

use super::*;

#[test]
fn incremental_jsonl_resumes_on_append_and_restarts_on_rewrite() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path, "{\"line\":1}\n{\"line\":2}\n").unwrap();

    let mut seen = Vec::new();
    let first = read_jsonl_incremental(&path, None, |line, tail| {
        seen.push((line.to_owned(), tail));
    })
    .unwrap();
    assert!(!first.resumed);
    assert_eq!(seen.len(), 2);
    assert!(!seen[0].1 && !seen[1].1);

    let pos = JsonlResumePosition {
        resume_offset: first.new_offset,
        guard_len: first.guard_len,
        guard_hash: first.guard_hash,
        state: Value::Null,
    };

    // Append a terminated line and an unterminated tail line.
    let mut f = OpenOptions::new().append(true).open(&path).unwrap();
    write!(f, "{{\"line\":3}}\n{{\"line\":4}}").unwrap();

    let mut second_seen = Vec::new();
    let second = read_jsonl_incremental(&path, Some(&pos), |line, tail| {
        second_seen.push((line.to_owned(), tail));
    })
    .unwrap();
    assert!(second.resumed);
    assert_eq!(
        second_seen,
        vec![
            ("{\"line\":3}".to_owned(), false),
            ("{\"line\":4}".to_owned(), true),
        ]
    );

    // Rewrite the file from scratch with different content of >= length: guard hash must fail.
    let pos2 = JsonlResumePosition {
        resume_offset: second.new_offset,
        guard_len: second.guard_len,
        guard_hash: second.guard_hash,
        state: Value::Null,
    };
    fs::write(
        &path,
        "{\"rewritten\":10}\n{\"rewritten\":20}\n{\"rewritten\":30}\n",
    )
    .unwrap();

    let mut third_seen = Vec::new();
    let third = read_jsonl_incremental(&path, Some(&pos2), |line, tail| {
        third_seen.push((line.to_owned(), tail));
    })
    .unwrap();
    assert!(!third.resumed);
    assert_eq!(third_seen.len(), 3);
}

#[test]
fn prune_old_entries_keeps_within_retention_window() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let mut cache = TokenUsageCache::default();
    cache.files.insert(
        "/old.jsonl".to_owned(),
        CachedFileEntry {
            provider: TokenUsageProvider::ClaudeCode,
            fingerprint: "1:1".to_owned(),
            last_seen_date: Some("2026-07-01".to_owned()),
            daily_buckets: vec![CachedDailyBucket {
                date: "2026-07-01".to_owned(),
                model: "claude".to_owned(),
                counters: TokenCounters {
                    input_uncached: 10,
                    ..Default::default()
                },
            }],
            tail_buckets: Vec::new(),
            position: None,
        },
    );
    cache.files.insert(
        "/recent.jsonl".to_owned(),
        CachedFileEntry {
            provider: TokenUsageProvider::ClaudeCode,
            fingerprint: "2:2".to_owned(),
            last_seen_date: Some("2026-11-28".to_owned()),
            daily_buckets: vec![CachedDailyBucket {
                date: "2026-11-28".to_owned(),
                model: "claude".to_owned(),
                counters: TokenCounters {
                    input_uncached: 20,
                    ..Default::default()
                },
            }],
            tail_buckets: Vec::new(),
            position: None,
        },
    );

    assert!(prune_old_entries(&mut cache, today));
    assert!(!cache.files.contains_key("/old.jsonl"));
    assert!(cache.files.contains_key("/recent.jsonl"));
}
