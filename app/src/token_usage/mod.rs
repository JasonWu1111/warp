pub mod cache;
pub mod popover;
pub mod providers;
pub mod scanner;
pub mod types;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Local;
use instant::Instant;
use warpui::r#async::SpawnedFutureHandle;
use warpui::{Entity, ModelContext, SingletonEntity};

use self::cache::{TokenUsageCache, cache_file_path, load_cache, save_cache_atomically};
#[cfg(not(test))]
use self::scanner::aggregate_snapshot;
use self::scanner::{ScanRoots, scan_with_roots};
use self::types::{TokenDisplayMode, TokenUsageRange, TokenUsageSnapshot};

#[cfg(not(test))]
const STARTUP_SCAN_DELAY: Duration = Duration::from_secs(2);
#[cfg(not(test))]
const PERIODIC_SCAN_INTERVAL: Duration = Duration::from_secs(60);
const REFRESH_DEBOUNCE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenUsageEvent {
    Updated,
}

pub struct TokenUsageModel {
    snapshot: TokenUsageSnapshot,
    display_mode: TokenDisplayMode,
    selected_range: TokenUsageRange,
    cache: Arc<Mutex<TokenUsageCache>>,
    last_scan_started: Option<Instant>,
    scan_in_flight: bool,
    _active_scan: Option<SpawnedFutureHandle>,
    _periodic_timer: Option<SpawnedFutureHandle>,
}

impl Entity for TokenUsageModel {
    type Event = TokenUsageEvent;
}

impl SingletonEntity for TokenUsageModel {}

impl TokenUsageModel {
    pub fn new(ctx: &mut ModelContext<Self>) -> Self {
        #[cfg_attr(test, allow(unused_mut))]
        let mut model = Self {
            snapshot: TokenUsageSnapshot::default(),
            display_mode: TokenDisplayMode::Total,
            selected_range: TokenUsageRange::Today,
            cache: Arc::new(Mutex::new(TokenUsageCache::default())),
            last_scan_started: None,
            scan_in_flight: false,
            _active_scan: None,
            _periodic_timer: None,
        };

        #[cfg(not(test))]
        model.schedule_startup_and_periodic_refresh(ctx);

        #[cfg(test)]
        let _ = ctx;

        model
    }

    pub fn snapshot(&self) -> &TokenUsageSnapshot {
        &self.snapshot
    }

    pub fn display_mode(&self) -> TokenDisplayMode {
        self.display_mode
    }

    pub fn selected_range(&self) -> TokenUsageRange {
        self.selected_range
    }

    pub fn today_display_tokens(&self) -> u64 {
        self.snapshot.today.totals.display_value(self.display_mode)
    }

    pub fn last_30_days_display_tokens(&self) -> u64 {
        self.snapshot
            .last_30_days
            .totals
            .display_value(self.display_mode)
    }

    pub fn set_display_mode(&mut self, mode: TokenDisplayMode, ctx: &mut ModelContext<Self>) {
        if self.display_mode == mode {
            return;
        }
        self.display_mode = mode;
        if let Ok(mut cache) = self.cache.lock() {
            cache.display_mode = mode;
            if let Some(path) = cache_file_path() {
                let snapshot_cache = cache.clone();
                let _ = std::thread::Builder::new()
                    .name("warpx-token-cache-save".into())
                    .spawn(move || {
                        let _ = save_cache_atomically(&path, &snapshot_cache);
                    });
            }
        }
        ctx.emit(TokenUsageEvent::Updated);
    }

    pub fn set_selected_range(&mut self, range: TokenUsageRange, ctx: &mut ModelContext<Self>) {
        if self.selected_range == range {
            return;
        }
        self.selected_range = range;
        ctx.emit(TokenUsageEvent::Updated);
    }

    /// Requests an incremental background scan. When `force` is `false`, requests arriving within
    /// [`REFRESH_DEBOUNCE`] of the last scan start are coalesced.
    pub fn request_refresh(&mut self, force: bool, ctx: &mut ModelContext<Self>) {
        if self.scan_in_flight {
            return;
        }
        if !force
            && self
                .last_scan_started
                .is_some_and(|last| last.elapsed() < REFRESH_DEBOUNCE)
        {
            return;
        }

        self.scan_in_flight = true;
        self.last_scan_started = Some(Instant::now());
        self.snapshot.is_scanning = true;
        self.snapshot.scan_error = None;
        ctx.emit(TokenUsageEvent::Updated);

        let cache_arc = Arc::clone(&self.cache);
        let is_first_load = !self.snapshot.has_loaded;

        self._active_scan = Some(ctx.spawn_abortable(
            async move {
                let (tx, rx) = tokio::sync::oneshot::channel();
                let spawn_result = std::thread::Builder::new()
                    .name("warpx-token-usage-scan".into())
                    .spawn(move || {
                        let result = run_background_scan(&cache_arc, is_first_load);
                        let _ = tx.send(result);
                    });
                match spawn_result {
                    Ok(_) => rx.await.unwrap_or_else(|_| {
                        Err("Token usage background scan cancelled".to_owned())
                    }),
                    Err(err) => Err(format!("Failed to start token usage scan: {err}")),
                }
            },
            |model, result, ctx| {
                model.scan_in_flight = false;
                match result {
                    Ok((snapshot, restored_mode)) => {
                        if let Some(mode) = restored_mode {
                            model.display_mode = mode;
                        }
                        model.snapshot = snapshot;
                    }
                    Err(err) => {
                        model.snapshot.is_scanning = false;
                        model.snapshot.scan_error = Some(err);
                    }
                }
                ctx.emit(TokenUsageEvent::Updated);
            },
            |_, _| {},
        ));
    }

    #[cfg(not(test))]
    fn schedule_startup_and_periodic_refresh(&mut self, ctx: &mut ModelContext<Self>) {
        // Hydrate cached totals right away on startup, then run the first incremental scan shortly
        // after so startup latency stays unaffected.
        if let Some(path) = cache_file_path() {
            let loaded = load_cache(&path);
            self.display_mode = loaded.display_mode;
            if !loaded.files.is_empty() {
                self.snapshot = aggregate_snapshot(&loaded, Local::now().date_naive(), None);
            }
            if let Ok(mut guard) = self.cache.lock() {
                *guard = loaded;
            }
        }

        self.schedule_next_tick(STARTUP_SCAN_DELAY, ctx);
    }

    #[cfg(not(test))]
    fn schedule_next_tick(&mut self, delay: Duration, ctx: &mut ModelContext<Self>) {
        self._periodic_timer = Some(ctx.spawn_abortable(
            async move {
                warpui::r#async::Timer::after(delay).await;
            },
            |model, (), ctx| {
                model.request_refresh(false, ctx);
                model.schedule_next_tick(PERIODIC_SCAN_INTERVAL, ctx);
            },
            |_, _| {},
        ));
    }
}

fn run_background_scan(
    cache_arc: &Arc<Mutex<TokenUsageCache>>,
    is_first_load: bool,
) -> Result<(TokenUsageSnapshot, Option<TokenDisplayMode>), String> {
    let cache_path = cache_file_path();
    let mut working_cache = {
        let guard = cache_arc
            .lock()
            .map_err(|_| "Token usage cache lock poisoned".to_owned())?;
        guard.clone()
    };

    let mut restored_mode = None;
    if is_first_load
        && working_cache.files.is_empty()
        && let Some(path) = &cache_path
    {
        let loaded = load_cache(path);
        restored_mode = Some(loaded.display_mode);
        working_cache = loaded;
    }

    let roots = ScanRoots::discover();
    let now = Local::now();
    let (snapshot, dirty) = scan_with_roots(&mut working_cache, &roots, now);

    if dirty
        && let Some(path) = &cache_path
        && let Err(err) = save_cache_atomically(path, &working_cache)
    {
        log::warn!("Failed to persist token usage cache: {err}");
    }

    if let Ok(mut guard) = cache_arc.lock() {
        let latest_mode = guard.display_mode;
        *guard = working_cache;
        if restored_mode.is_none() {
            guard.display_mode = latest_mode;
        }
    }

    Ok((snapshot, restored_mode))
}
