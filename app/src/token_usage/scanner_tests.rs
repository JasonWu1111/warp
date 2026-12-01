use chrono::NaiveDate;

use super::*;
use crate::token_usage::cache::{CachedDailyBucket, CachedFileEntry, TokenUsageCache};
use crate::token_usage::types::{TokenCounters, TokenUsageProvider};

#[test]
fn aggregate_snapshot_splits_today_7d_and_this_month() {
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
                    date: "2026-12-01".to_owned(),
                    model: "claude-opus-5-5".to_owned(),
                    counters: TokenCounters {
                        input_uncached: 200,
                        output: 100,
                        ..Default::default()
                    },
                },
                // In last 7D (Nov 29) but NOT in December!
                CachedDailyBucket {
                    date: "2026-11-29".to_owned(),
                    model: "claude-sonnet-4-6".to_owned(),
                    counters: TokenCounters {
                        input_uncached: 400,
                        output: 200,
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
    assert_eq!(snapshot.this_month.totals.total(), 450);
    assert_eq!(snapshot.last_7_days.totals.total(), 1050);
    assert_eq!(snapshot.today.providers.len(), 4);
    assert_eq!(
        snapshot.today.providers[0].provider,
        TokenUsageProvider::ClaudeCode
    );
}
