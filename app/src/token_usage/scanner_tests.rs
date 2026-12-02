use chrono::NaiveDate;

use super::*;
use crate::token_usage::cache::{CachedDailyBucket, CachedFileEntry, TokenUsageCache};
use crate::token_usage::types::{TokenCounters, TokenUsageProvider};

#[test]
fn aggregate_snapshot_splits_today_7d_and_30d() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
    let mut cache = TokenUsageCache::default();
    cache.files.insert(
        "/claude.jsonl".to_owned(),
        CachedFileEntry {
            provider: TokenUsageProvider::ClaudeCode,
            fingerprint: "1".to_owned(),
            last_seen_date: Some("2026-12-03".to_owned()),
            daily_buckets: vec![
                CachedDailyBucket {
                    date: "2026-12-03".to_owned(),
                    model: "claude-opus-5-5".to_owned(),
                    counters: TokenCounters {
                        input_uncached: 100,
                        output: 50,
                        ..Default::default()
                    },
                },
                CachedDailyBucket {
                    date: "2026-11-29".to_owned(),
                    model: "claude-opus-5-5".to_owned(),
                    counters: TokenCounters {
                        input_uncached: 200,
                        output: 100,
                        ..Default::default()
                    },
                },
                // Within 30D (Nov 10) but outside 7D.
                CachedDailyBucket {
                    date: "2026-11-10".to_owned(),
                    model: "claude-sonnet-4-6".to_owned(),
                    counters: TokenCounters {
                        input_uncached: 400,
                        output: 200,
                        ..Default::default()
                    },
                },
                // Outside 30D (Nov 1 -> 32 days before Dec 3).
                CachedDailyBucket {
                    date: "2026-11-01".to_owned(),
                    model: "claude-sonnet-4-6".to_owned(),
                    counters: TokenCounters {
                        input_uncached: 800,
                        output: 400,
                        ..Default::default()
                    },
                },
            ],
            tail_buckets: Vec::new(),
            position: None,
        },
    );

    let snapshot = aggregate_snapshot(&cache, today, None);
    assert_eq!(snapshot.today.totals.total(), 150);
    assert_eq!(snapshot.last_7_days.totals.total(), 450);
    assert_eq!(snapshot.last_30_days.totals.total(), 1050);
    assert_eq!(snapshot.today.providers.len(), 4);
    assert_eq!(
        snapshot.today.providers[0].provider,
        TokenUsageProvider::ClaudeCode
    );
}
