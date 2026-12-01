use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone};

use super::cache::{TokenUsageCache, prune_old_entries};
use super::providers::{agy, claude, codex_family};
use super::types::{
    ModelUsageEntry, ProviderUsageBreakdown, RangeUsageSummary, TokenCounters, TokenUsageProvider,
    TokenUsageSnapshot,
};

/// Mtime safety slack to cover files written near local midnight on the window boundary.
const MTIME_SLACK_SECS: i64 = 36 * 60 * 60;

#[derive(Debug, Clone)]
pub struct ScanRoots {
    pub claude_projects_dir: Option<PathBuf>,
    pub agy_data_roots: Vec<PathBuf>,
    pub codex_sessions_dir: Option<PathBuf>,
    pub trae_sessions_dir: Option<PathBuf>,
}

impl ScanRoots {
    pub fn discover() -> Self {
        Self {
            claude_projects_dir: claude::default_projects_dir(),
            agy_data_roots: agy::default_data_roots(),
            codex_sessions_dir: codex_family::default_codex_sessions_dir(),
            trae_sessions_dir: codex_family::default_trae_sessions_dir(),
        }
    }
}

/// Scans all four CLI agent log roots incrementally into `cache`, prunes expired entries,
/// and returns `(snapshot, cache_dirty)`.
pub fn scan_with_roots(
    cache: &mut TokenUsageCache,
    roots: &ScanRoots,
    now: DateTime<Local>,
) -> (TokenUsageSnapshot, bool) {
    let today = now.date_naive();
    let min_mtime_secs = compute_min_mtime_secs(today);
    let mut dirty = false;

    if let Some(dir) = &roots.claude_projects_dir {
        dirty |= claude::scan_claude_dir(dir, min_mtime_secs, &mut cache.files);
    }
    if !roots.agy_data_roots.is_empty() {
        dirty |= agy::scan_agy_roots(&roots.agy_data_roots, min_mtime_secs, &mut cache.files);
    }
    if let Some(dir) = &roots.codex_sessions_dir {
        dirty |= codex_family::scan_sessions_dir(
            TokenUsageProvider::Codex,
            dir,
            min_mtime_secs,
            &mut cache.files,
        );
    }
    if let Some(dir) = &roots.trae_sessions_dir {
        dirty |= codex_family::scan_sessions_dir(
            TokenUsageProvider::TraeCli,
            dir,
            min_mtime_secs,
            &mut cache.files,
        );
    }

    dirty |= prune_old_entries(cache, today);

    let snapshot = aggregate_snapshot(cache, today, Some(now));
    (snapshot, dirty)
}

fn compute_min_mtime_secs(today: NaiveDate) -> i64 {
    let month_start = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
    let seven_days_ago = today - Duration::days(6);
    let earliest = month_start.min(seven_days_ago);
    let earliest_midnight = earliest
        .and_hms_opt(0, 0, 0)
        .and_then(|dt| Local.from_local_datetime(&dt).earliest())
        .map(|dt| dt.timestamp())
        .unwrap_or(0);
    earliest_midnight.saturating_sub(MTIME_SLACK_SECS)
}

pub fn aggregate_snapshot(
    cache: &TokenUsageCache,
    today: NaiveDate,
    last_updated: Option<DateTime<Local>>,
) -> TokenUsageSnapshot {
    let today_str = today.format("%Y-%m-%d").to_string();
    let seven_days_start = (today - Duration::days(6)).format("%Y-%m-%d").to_string();
    let month_start = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
        .unwrap_or(today)
        .format("%Y-%m-%d")
        .to_string();

    let mut today_acc = RangeAccumulator::default();
    let mut last_7d_acc = RangeAccumulator::default();
    let mut month_acc = RangeAccumulator::default();

    for entry in cache.files.values() {
        for bucket in entry.daily_buckets.iter().chain(entry.tail_buckets.iter()) {
            if bucket.counters.is_empty() || bucket.date > today_str {
                continue;
            }
            if bucket.date == today_str {
                today_acc.add(entry.provider, &bucket.model, bucket.counters);
            }
            if bucket.date >= seven_days_start {
                last_7d_acc.add(entry.provider, &bucket.model, bucket.counters);
            }
            if bucket.date >= month_start {
                month_acc.add(entry.provider, &bucket.model, bucket.counters);
            }
        }
    }

    TokenUsageSnapshot {
        today: today_acc.finish(),
        last_7_days: last_7d_acc.finish(),
        this_month: month_acc.finish(),
        last_updated,
        has_loaded: true,
        is_scanning: false,
        scan_error: None,
    }
}

#[derive(Default)]
struct RangeAccumulator {
    totals: TokenCounters,
    by_provider: BTreeMap<TokenUsageProvider, (TokenCounters, BTreeMap<String, TokenCounters>)>,
}

impl RangeAccumulator {
    fn add(&mut self, provider: TokenUsageProvider, model: &str, counters: TokenCounters) {
        self.totals.add_assign(counters);
        let (provider_total, models) = self
            .by_provider
            .entry(provider)
            .or_insert_with(|| (TokenCounters::default(), BTreeMap::new()));
        provider_total.add_assign(counters);
        models
            .entry(model.to_owned())
            .or_default()
            .add_assign(counters);
    }

    fn finish(mut self) -> RangeUsageSummary {
        let mut providers = Vec::with_capacity(TokenUsageProvider::ALL.len());
        for provider in TokenUsageProvider::ALL {
            let (totals, model_map) = self
                .by_provider
                .remove(&provider)
                .unwrap_or_else(|| (TokenCounters::default(), BTreeMap::new()));
            let mut models: Vec<ModelUsageEntry> = model_map
                .into_iter()
                .map(|(model, counters)| ModelUsageEntry { model, counters })
                .collect();
            models.sort_by(|a, b| {
                b.counters
                    .total()
                    .cmp(&a.counters.total())
                    .then_with(|| a.model.cmp(&b.model))
            });
            providers.push(ProviderUsageBreakdown {
                provider,
                totals,
                models,
            });
        }

        providers.sort_by(|a, b| {
            b.totals
                .total()
                .cmp(&a.totals.total())
                .then_with(|| a.provider.cmp(&b.provider))
        });

        RangeUsageSummary {
            totals: self.totals,
            providers,
        }
    }
}

#[cfg(test)]
#[path = "scanner_tests.rs"]
mod tests;
