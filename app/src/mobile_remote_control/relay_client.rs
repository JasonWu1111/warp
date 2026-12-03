use std::collections::VecDeque;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::mobile_remote_control::bridge::{
    PtyReadReceiver, RemoteCliAgentInfo, RemoteInputPayload, RemotePaneInfo, TerminalInputMode,
};
use crate::mobile_remote_control::server::RemoteControlBackend;

const POLL_WAIT_MS: u64 = 15_000;
const POLL_HTTP_TIMEOUT: Duration = Duration::from_secs(25);
const PUSH_HTTP_TIMEOUT: Duration = Duration::from_secs(12);
const URGENT_FLUSH_DELAY: Duration = Duration::from_millis(30);
const STREAM_COALESCE_DELAY: Duration = Duration::from_millis(120);
const INTERACTIVE_BURST_WINDOW: Duration = Duration::from_millis(750);
const ACTIVE_META_POLL_INTERVAL: Duration = Duration::from_millis(2_500);
const IDLE_META_POLL_INTERVAL: Duration = Duration::from_secs(5);
const NO_PTY_SNAPSHOT_FALLBACK_INTERVAL: Duration = Duration::from_millis(500);
const LEGACY_ACTIVE_SYNC_INTERVAL: Duration = Duration::from_millis(300);
const LEGACY_IDLE_SYNC_INTERVAL: Duration = Duration::from_secs(5);
const ERROR_BACKOFF_DELAY: Duration = Duration::from_secs(2);
const MIN_PATCH_PREFIX_UTF16: usize = 64;
const MAX_SEEN_COMMAND_IDS: usize = 256;
const RELAY_CONFIG_FILENAME: &str = "mobile_remote_relay.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudRelayConfig {
    pub relay_url: String,
    pub api_key: String,
}

impl CloudRelayConfig {
    pub fn normalized_base_url(&self) -> String {
        self.relay_url.trim().trim_end_matches('/').to_owned()
    }

    pub fn sync_endpoint_url(&self) -> String {
        format!("{}/openapi/relay/sync", self.normalized_base_url())
    }

    pub fn poll_endpoint_url(&self) -> String {
        format!("{}/openapi/relay/poll", self.normalized_base_url())
    }

    pub fn key_preview(&self) -> String {
        let trimmed = self.api_key.trim();
        let tail: String = trimmed
            .chars()
            .rev()
            .take(4)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        if tail.is_empty() {
            "****".to_owned()
        } else {
            format!("****{tail}")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayClientEvent {
    Status { has_active_viewer: bool },
    SyncError(String),
}

pub fn relay_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join(".warp-oss")
            .join(RELAY_CONFIG_FILENAME),
    )
}

pub fn load_cloud_relay_config() -> Option<CloudRelayConfig> {
    if let (Ok(url), Ok(key)) = (
        std::env::var("WARPX_REMOTE_RELAY_URL"),
        std::env::var("WARPX_REMOTE_RELAY_API_KEY"),
    ) && !url.trim().is_empty()
        && !key.trim().is_empty()
    {
        return Some(CloudRelayConfig {
            relay_url: url.trim().to_owned(),
            api_key: key.trim().to_owned(),
        });
    }

    let path = relay_config_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let parsed: CloudRelayConfig = serde_json::from_str(&raw).ok()?;
    if parsed.relay_url.trim().is_empty() || parsed.api_key.trim().is_empty() {
        return None;
    }
    Some(parsed)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RelaySyncCliAgent<'a> {
    name: &'a str,
    status: &'a str,
    is_blocked: bool,
    message: Option<&'a str>,
}

impl<'a> From<&'a RemoteCliAgentInfo> for RelaySyncCliAgent<'a> {
    fn from(info: &'a RemoteCliAgentInfo) -> Self {
        Self {
            name: &info.name,
            status: &info.status,
            is_blocked: info.is_blocked,
            message: info.message.as_deref(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RelaySyncPane<'a> {
    pane_id: &'a str,
    window_index: usize,
    tab_index: usize,
    pane_index: usize,
    title: &'a str,
    cwd: Option<&'a str>,
    git_branch: Option<&'a str>,
    is_active: bool,
    cols: usize,
    rows: usize,
    is_alt_screen: bool,
    mode: TerminalInputMode,
    cli_agent: Option<RelaySyncCliAgent<'a>>,
}

impl<'a> From<&'a RemotePaneInfo> for RelaySyncPane<'a> {
    fn from(info: &'a RemotePaneInfo) -> Self {
        Self {
            pane_id: &info.pane_id,
            window_index: info.window_index,
            tab_index: info.tab_index,
            pane_index: info.pane_index,
            title: &info.title,
            cwd: info.cwd.as_deref(),
            git_branch: info.git_branch.as_deref(),
            is_active: info.is_active,
            cols: info.cols,
            rows: info.rows,
            is_alt_screen: info.is_alt_screen,
            mode: info.mode,
            cli_agent: info.cli_agent.as_ref().map(RelaySyncCliAgent::from),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct RelaySnapshotPatch<'a> {
    base_version: u64,
    keep_prefix_len: usize,
    tail_ansi: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RelaySyncPayload<'a> {
    host_name: &'a str,
    read_only: bool,
    panes: Vec<RelaySyncPane<'a>>,
    snapshot_pane_id: &'a str,
    snapshot_ansi: &'a str,
    snapshot_version: u64,
    panes_unchanged: bool,
    snapshot_unchanged: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    snapshot_patch: Option<RelaySnapshotPatch<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferred_pane_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ack_command_ids: Vec<i64>,
    #[serde(skip_serializing_if = "is_false")]
    skip_commands: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RelayPollPayload<'a> {
    wait_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    known_desired_pane_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    known_has_active_viewer: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ack_command_ids: Vec<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayPendingCommandDto {
    id: i64,
    pane_id: String,
    kind: String,
    payload: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelaySyncResponseDto {
    #[serde(default)]
    desired_pane_id: String,
    #[serde(default)]
    commands: Vec<RelayPendingCommandDto>,
    #[serde(default)]
    has_active_viewer: bool,
    #[serde(default)]
    snapshot_version: Option<u64>,
    #[serde(default)]
    need_full_snapshot: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayPollResponseDto {
    #[serde(default)]
    desired_pane_id: String,
    #[serde(default)]
    commands: Vec<RelayPendingCommandDto>,
    #[serde(default)]
    has_active_viewer: bool,
}

#[derive(Debug)]
enum DownlinkSignal {
    ViewerChanged { has_active_viewer: bool },
    DesiredPaneChanged { pane_id: String },
    CommandExecuted { preferred_pane_id: Option<String> },
    PollUnavailableFallback,
}

#[derive(Debug)]
struct SyncTracker {
    has_active_viewer: bool,
    last_panes_hash: Option<u64>,
    last_snapshot_hash: Option<u64>,
    last_snapshot_pane_id: String,
    last_snapshot_ansi: String,
    snapshot_version: u64,
}

struct PushedSnapshot<'a> {
    hash: u64,
    pane_id: &'a str,
    ansi: &'a str,
}

impl SyncTracker {
    fn new() -> Self {
        Self {
            // Start active for the initial sync so the first phone open has an immediate frame.
            has_active_viewer: true,
            last_panes_hash: None,
            last_snapshot_hash: None,
            last_snapshot_pane_id: String::new(),
            last_snapshot_ansi: String::new(),
            snapshot_version: 0,
        }
    }

    fn should_fetch_snapshot(&self) -> bool {
        self.has_active_viewer || self.last_snapshot_hash.is_none()
    }

    fn evaluate_panes(&self, panes: &[RemotePaneInfo]) -> (u64, bool) {
        let hash = hash_panes(panes);
        let unchanged = self.last_panes_hash == Some(hash);
        (hash, unchanged)
    }

    fn evaluate_snapshot(&self, fetched: Option<(&str, &str)>) -> (Option<u64>, bool) {
        let Some((pane_id, ansi)) = fetched else {
            return (None, self.last_snapshot_hash.is_some());
        };
        let hash = hash_snapshot(pane_id, ansi);
        let unchanged =
            self.last_snapshot_hash == Some(hash) && self.last_snapshot_pane_id == pane_id;
        (Some(hash), unchanged)
    }

    fn build_snapshot_patch<'a>(
        &self,
        pane_id: &str,
        next_ansi: &'a str,
    ) -> Option<RelaySnapshotPatch<'a>> {
        if self.last_snapshot_hash.is_none() || self.last_snapshot_pane_id != pane_id {
            return None;
        }
        compute_tail_patch(&self.last_snapshot_ansi, next_ansi, self.snapshot_version)
    }

    fn next_snapshot_version(&self, snapshot_unchanged: bool) -> u64 {
        if snapshot_unchanged {
            self.snapshot_version
        } else {
            self.snapshot_version.wrapping_add(1)
        }
    }

    fn on_push_success(
        &mut self,
        panes_hash: u64,
        pushed_snapshot: Option<PushedSnapshot<'_>>,
        server_snapshot_version: Option<u64>,
        need_full_snapshot: bool,
    ) {
        self.last_panes_hash = Some(panes_hash);
        if need_full_snapshot {
            self.invalidate_snapshot();
            if let Some(version) = server_snapshot_version {
                self.snapshot_version = version;
            }
            return;
        }
        if let Some(pushed) = pushed_snapshot {
            self.last_snapshot_hash = Some(pushed.hash);
            self.last_snapshot_pane_id = pushed.pane_id.to_owned();
            self.last_snapshot_ansi = pushed.ansi.to_owned();
            self.snapshot_version =
                server_snapshot_version.unwrap_or_else(|| self.snapshot_version.wrapping_add(1));
        } else if let Some(version) = server_snapshot_version
            && version > self.snapshot_version
        {
            self.snapshot_version = version;
        }
    }

    fn set_active_viewer(&mut self, next_has_active_viewer: bool) -> bool {
        let woke_up = !self.has_active_viewer && next_has_active_viewer;
        self.has_active_viewer = next_has_active_viewer;
        if woke_up {
            self.invalidate_snapshot();
        }
        woke_up
    }

    fn invalidate_snapshot(&mut self) {
        self.last_snapshot_hash = None;
        self.last_snapshot_pane_id.clear();
        self.last_snapshot_ansi.clear();
    }

    fn on_sync_error(&mut self) {
        self.last_panes_hash = None;
        self.invalidate_snapshot();
    }
}

pub fn spawn_cloud_relay_loop(
    config: CloudRelayConfig,
    read_only: Arc<AtomicBool>,
    backend: Arc<dyn RemoteControlBackend>,
    shutdown_rx: oneshot::Receiver<()>,
    on_event: impl Fn(RelayClientEvent) + Send + Sync + 'static,
) {
    tokio::spawn(async move {
        let push_client = match reqwest::Client::builder()
            .timeout(PUSH_HTTP_TIMEOUT)
            .build()
        {
            Ok(client) => client,
            Err(err) => {
                on_event(RelayClientEvent::SyncError(format!(
                    "Failed to create HTTP client: {err}"
                )));
                return;
            }
        };
        let poll_client = match reqwest::Client::builder()
            .timeout(POLL_HTTP_TIMEOUT)
            .build()
        {
            Ok(client) => client,
            Err(err) => {
                on_event(RelayClientEvent::SyncError(format!(
                    "Failed to create HTTP poll client: {err}"
                )));
                return;
            }
        };

        let on_event: Arc<dyn Fn(RelayClientEvent) + Send + Sync> = Arc::new(on_event);
        let auth_header = format!("Bearer {}", config.api_key.trim());
        let (shutdown_tx, shutdown_watch) = watch::channel(false);
        tokio::spawn(async move {
            let _ = shutdown_rx.await;
            let _ = shutdown_tx.send(true);
        });

        let (signal_tx, signal_rx) = mpsc::unbounded_channel::<DownlinkSignal>();

        let downlink_handle = tokio::spawn(run_downlink_poll_loop(
            poll_client,
            config.poll_endpoint_url(),
            auth_header.clone(),
            read_only.clone(),
            backend.clone(),
            shutdown_watch.clone(),
            signal_tx,
            on_event.clone(),
        ));

        run_uplink_push_loop(
            push_client,
            config.sync_endpoint_url(),
            auth_header,
            read_only,
            backend,
            shutdown_watch,
            signal_rx,
            on_event,
        )
        .await;

        downlink_handle.abort();
    });
}

#[allow(clippy::too_many_arguments)]
async fn run_downlink_poll_loop(
    client: reqwest::Client,
    poll_url: String,
    auth_header: String,
    read_only: Arc<AtomicBool>,
    backend: Arc<dyn RemoteControlBackend>,
    mut shutdown_watch: watch::Receiver<bool>,
    signal_tx: mpsc::UnboundedSender<DownlinkSignal>,
    on_event: Arc<dyn Fn(RelayClientEvent) + Send + Sync>,
) {
    let mut known_desired_pane_id: Option<String> = None;
    let mut known_has_active_viewer: Option<bool> = None;
    let mut pending_acks: Vec<i64> = Vec::new();
    let mut seen_command_ids: VecDeque<i64> = VecDeque::with_capacity(MAX_SEEN_COMMAND_IDS);

    loop {
        if *shutdown_watch.borrow() {
            break;
        }

        let ack_batch = std::mem::take(&mut pending_acks);
        let is_initial = known_has_active_viewer.is_none();
        let wait_ms = if is_initial || !ack_batch.is_empty() {
            0
        } else {
            POLL_WAIT_MS
        };
        let payload = RelayPollPayload {
            wait_ms,
            known_desired_pane_id: known_desired_pane_id.as_deref(),
            known_has_active_viewer,
            ack_command_ids: ack_batch.clone(),
        };

        let request_fut = client
            .post(&poll_url)
            .header(reqwest::header::AUTHORIZATION, &auth_header)
            .json(&payload)
            .send();

        let response = tokio::select! {
            _ = shutdown_watch.changed() => break,
            res = request_fut => res,
        };

        match response {
            Ok(resp)
                if resp.status() == reqwest::StatusCode::NOT_FOUND
                    || resp.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED =>
            {
                let _ = signal_tx.send(DownlinkSignal::PollUnavailableFallback);
                break;
            }
            Ok(resp) if resp.status().is_success() => {
                let Ok(poll_resp) = resp.json::<RelayPollResponseDto>().await else {
                    if sleep_or_shutdown(ERROR_BACKOFF_DELAY, &mut shutdown_watch).await {
                        break;
                    }
                    continue;
                };

                if known_has_active_viewer != Some(poll_resp.has_active_viewer) {
                    known_has_active_viewer = Some(poll_resp.has_active_viewer);
                    on_event(RelayClientEvent::Status {
                        has_active_viewer: poll_resp.has_active_viewer,
                    });
                    let _ = signal_tx.send(DownlinkSignal::ViewerChanged {
                        has_active_viewer: poll_resp.has_active_viewer,
                    });
                }

                if !poll_resp.desired_pane_id.is_empty()
                    && known_desired_pane_id.as_deref() != Some(poll_resp.desired_pane_id.as_str())
                {
                    known_desired_pane_id = Some(poll_resp.desired_pane_id.clone());
                    let _ = signal_tx.send(DownlinkSignal::DesiredPaneChanged {
                        pane_id: poll_resp.desired_pane_id,
                    });
                }

                if !poll_resp.commands.is_empty() {
                    let mut preferred_pane_id: Option<String> = None;
                    for cmd in poll_resp.commands {
                        pending_acks.push(cmd.id);
                        if record_command_id(&mut seen_command_ids, cmd.id)
                            && !read_only.load(Ordering::Relaxed)
                            && let Some(action) = parse_command_action(&cmd)
                            && let Some(new_pane_id) =
                                execute_command_action(&backend, cmd.pane_id, action).await
                        {
                            known_desired_pane_id = Some(new_pane_id.clone());
                            preferred_pane_id = Some(new_pane_id);
                        }
                    }
                    let _ = signal_tx.send(DownlinkSignal::CommandExecuted { preferred_pane_id });
                }
            }
            Ok(resp) => {
                pending_acks.extend(ack_batch);
                known_has_active_viewer = None;
                let status = resp.status();
                on_event(RelayClientEvent::SyncError(format!(
                    "Relay poll rejected with HTTP {status}"
                )));
                if sleep_or_shutdown(ERROR_BACKOFF_DELAY, &mut shutdown_watch).await {
                    break;
                }
            }
            Err(err) => {
                pending_acks.extend(ack_batch);
                known_has_active_viewer = None;
                on_event(RelayClientEvent::SyncError(format!(
                    "Relay connection error: {err}"
                )));
                if sleep_or_shutdown(ERROR_BACKOFF_DELAY, &mut shutdown_watch).await {
                    break;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_uplink_push_loop(
    client: reqwest::Client,
    sync_url: String,
    auth_header: String,
    read_only: Arc<AtomicBool>,
    backend: Arc<dyn RemoteControlBackend>,
    mut shutdown_watch: watch::Receiver<bool>,
    mut signal_rx: mpsc::UnboundedReceiver<DownlinkSignal>,
    on_event: Arc<dyn Fn(RelayClientEvent) + Send + Sync>,
) {
    let host_name = resolve_host_name();
    let mut tracker = SyncTracker::new();
    let mut desired_pane_id = String::new();
    let mut pending_preferred_pane_id: Option<String> = None;
    let mut cached_panes: Vec<RemotePaneInfo> = Vec::new();
    let mut subscribed_pane_id = String::new();
    let mut pty_rx: Option<PtyReadReceiver> = None;
    let mut legacy_mode = false;
    let mut downlink_open = true;
    let mut legacy_pending_acks: Vec<i64> = Vec::new();
    let mut last_reported_viewer: Option<bool> = None;

    let mut panes_dirty = true;
    let mut snapshot_dirty = true;
    let mut burst_until: Option<Instant> = Some(Instant::now() + INTERACTIVE_BURST_WINDOW);
    let mut flush_deadline: Option<Instant> = Some(Instant::now());
    let mut next_meta_check = Instant::now() + ACTIVE_META_POLL_INTERVAL;
    let mut next_no_pty_fallback = Instant::now() + NO_PTY_SNAPSHOT_FALLBACK_INTERVAL;

    loop {
        if *shutdown_watch.borrow() {
            break;
        }

        if flush_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            flush_deadline = None;
            let force_meta_refresh = panes_dirty || cached_panes.is_empty();
            if force_meta_refresh {
                cached_panes = backend.list_panes().await.unwrap_or_default();
                panes_dirty = false;
            }
            let (panes_hash, panes_unchanged) = tracker.evaluate_panes(&cached_panes);
            let target_pane_id = select_target_pane_id(&desired_pane_id, &cached_panes);

            let mut pre_fetched_snapshot: Option<(String, String)> = None;
            if tracker.has_active_viewer && !target_pane_id.is_empty() {
                if subscribed_pane_id != target_pane_id || pty_rx.is_none() {
                    match backend.snapshot_and_subscribe(target_pane_id.clone()).await {
                        Ok((snap, rx)) => {
                            subscribed_pane_id = snap.pane.pane_id.clone();
                            pty_rx = rx;
                            pre_fetched_snapshot = Some((snap.pane.pane_id, snap.ansi));
                        }
                        Err(_) => {
                            subscribed_pane_id.clear();
                            pty_rx = None;
                        }
                    }
                }
            } else {
                subscribed_pane_id.clear();
                pty_rx = None;
            }

            let should_capture =
                tracker.should_fetch_snapshot() && snapshot_dirty && !target_pane_id.is_empty();
            let fetched_snapshot = if let Some(snap) = pre_fetched_snapshot {
                Some(snap)
            } else if should_capture {
                match backend.snapshot_only(target_pane_id.clone()).await {
                    Ok(snap) => Some((snap.pane.pane_id, snap.ansi)),
                    Err(_) => {
                        subscribed_pane_id.clear();
                        pty_rx = None;
                        Some((String::new(), String::new()))
                    }
                }
            } else {
                None
            };
            snapshot_dirty = false;

            let (snapshot_hash, snapshot_unchanged) = tracker.evaluate_snapshot(
                fetched_snapshot
                    .as_ref()
                    .map(|(pane_id, ansi)| (pane_id.as_str(), ansi.as_str())),
            );
            let has_pending_control = pending_preferred_pane_id.is_some()
                || !legacy_pending_acks.is_empty()
                || legacy_mode;
            let anything_to_send = !panes_unchanged || !snapshot_unchanged || has_pending_control;

            if anything_to_send {
                let (snapshot_pane_id, full_ansi, snapshot_patch) = if snapshot_unchanged {
                    ("", "", None)
                } else if let Some((pane_id, ansi)) = fetched_snapshot.as_ref() {
                    if let Some(patch) = tracker.build_snapshot_patch(pane_id, ansi) {
                        (pane_id.as_str(), "", Some(patch))
                    } else {
                        (pane_id.as_str(), ansi.as_str(), None)
                    }
                } else {
                    ("", "", None)
                };

                let outbound_panes = if panes_unchanged {
                    Vec::new()
                } else {
                    cached_panes.iter().map(RelaySyncPane::from).collect()
                };
                let snapshot_version = tracker.next_snapshot_version(snapshot_unchanged);
                let is_read_only = read_only.load(Ordering::Relaxed);
                let preferred_pane_id_batch = pending_preferred_pane_id.take();
                let ack_batch = std::mem::take(&mut legacy_pending_acks);

                let payload = RelaySyncPayload {
                    host_name: &host_name,
                    read_only: is_read_only,
                    panes: outbound_panes,
                    snapshot_pane_id,
                    snapshot_ansi: full_ansi,
                    snapshot_version,
                    panes_unchanged,
                    snapshot_unchanged,
                    snapshot_patch,
                    preferred_pane_id: preferred_pane_id_batch.as_deref(),
                    ack_command_ids: ack_batch.clone(),
                    skip_commands: !legacy_mode,
                };

                let push_fut = client
                    .post(&sync_url)
                    .header(reqwest::header::AUTHORIZATION, &auth_header)
                    .json(&payload)
                    .send();

                let push_result = tokio::select! {
                    _ = shutdown_watch.changed() => break,
                    res = push_fut => res,
                };

                match push_result {
                    Ok(resp) if resp.status().is_success() => {
                        let sync_resp = resp.json::<RelaySyncResponseDto>().await.unwrap_or(
                            RelaySyncResponseDto {
                                desired_pane_id: String::new(),
                                commands: Vec::new(),
                                has_active_viewer: tracker.has_active_viewer,
                                snapshot_version: None,
                                need_full_snapshot: false,
                            },
                        );

                        let pushed_snapshot = if !snapshot_unchanged
                            && let Some(hash) = snapshot_hash
                            && let Some((_, ansi)) = fetched_snapshot.as_ref()
                        {
                            Some(PushedSnapshot {
                                hash,
                                pane_id: snapshot_pane_id,
                                ansi: ansi.as_str(),
                            })
                        } else {
                            None
                        };
                        tracker.on_push_success(
                            panes_hash,
                            pushed_snapshot,
                            sync_resp.snapshot_version,
                            sync_resp.need_full_snapshot,
                        );

                        if sync_resp.need_full_snapshot {
                            snapshot_dirty = true;
                            arm_deadline(&mut flush_deadline, Instant::now() + URGENT_FLUSH_DELAY);
                        }

                        if legacy_mode {
                            let woke_up = tracker.set_active_viewer(sync_resp.has_active_viewer);
                            if last_reported_viewer != Some(sync_resp.has_active_viewer) {
                                last_reported_viewer = Some(sync_resp.has_active_viewer);
                                on_event(RelayClientEvent::Status {
                                    has_active_viewer: sync_resp.has_active_viewer,
                                });
                            }
                            let mut pane_switched = false;
                            if !sync_resp.desired_pane_id.is_empty()
                                && sync_resp.desired_pane_id != desired_pane_id
                            {
                                desired_pane_id = sync_resp.desired_pane_id;
                                tracker.invalidate_snapshot();
                                pane_switched = true;
                                arm_deadline(
                                    &mut flush_deadline,
                                    Instant::now() + URGENT_FLUSH_DELAY,
                                );
                            }
                            if !sync_resp.commands.is_empty() {
                                for cmd in sync_resp.commands {
                                    if !read_only.load(Ordering::Relaxed)
                                        && let Some(action) = parse_command_action(&cmd)
                                        && let Some(new_pane_id) =
                                            execute_command_action(&backend, cmd.pane_id, action)
                                                .await
                                    {
                                        desired_pane_id = new_pane_id.clone();
                                        pending_preferred_pane_id = Some(new_pane_id);
                                    }
                                    legacy_pending_acks.push(cmd.id);
                                }
                                tracker.invalidate_snapshot();
                                snapshot_dirty = true;
                                panes_dirty = true;
                                arm_deadline(
                                    &mut flush_deadline,
                                    Instant::now() + URGENT_FLUSH_DELAY,
                                );
                            } else if woke_up || pane_switched {
                                snapshot_dirty = true;
                                arm_deadline(
                                    &mut flush_deadline,
                                    Instant::now() + URGENT_FLUSH_DELAY,
                                );
                            } else {
                                let interval = if tracker.has_active_viewer {
                                    LEGACY_ACTIVE_SYNC_INTERVAL
                                } else {
                                    LEGACY_IDLE_SYNC_INTERVAL
                                };
                                panes_dirty = true;
                                snapshot_dirty = tracker.has_active_viewer;
                                arm_deadline(&mut flush_deadline, Instant::now() + interval);
                            }
                        } else if !sync_resp.desired_pane_id.is_empty()
                            && desired_pane_id.is_empty()
                        {
                            desired_pane_id = sync_resp.desired_pane_id;
                        }
                    }
                    Ok(resp) => {
                        if pending_preferred_pane_id.is_none() {
                            pending_preferred_pane_id = preferred_pane_id_batch;
                        }
                        legacy_pending_acks.extend(ack_batch);
                        tracker.on_sync_error();
                        panes_dirty = true;
                        snapshot_dirty = tracker.has_active_viewer;
                        let status = resp.status();
                        on_event(RelayClientEvent::SyncError(format!(
                            "Relay sync rejected with HTTP {status}"
                        )));
                        arm_deadline(&mut flush_deadline, Instant::now() + ERROR_BACKOFF_DELAY);
                    }
                    Err(err) => {
                        if pending_preferred_pane_id.is_none() {
                            pending_preferred_pane_id = preferred_pane_id_batch;
                        }
                        legacy_pending_acks.extend(ack_batch);
                        tracker.on_sync_error();
                        panes_dirty = true;
                        snapshot_dirty = tracker.has_active_viewer;
                        on_event(RelayClientEvent::SyncError(format!(
                            "Relay connection error: {err}"
                        )));
                        arm_deadline(&mut flush_deadline, Instant::now() + ERROR_BACKOFF_DELAY);
                    }
                }
            }
            continue;
        }

        let use_no_pty_fallback = !legacy_mode && tracker.has_active_viewer && pty_rx.is_none();
        tokio::select! {
            _ = shutdown_watch.changed() => break,
            signal = signal_rx.recv(), if downlink_open => {
                let Some(signal) = signal else {
                    downlink_open = false;
                    continue;
                };
                match signal {
                    DownlinkSignal::ViewerChanged { has_active_viewer } => {
                        let woke_up = tracker.set_active_viewer(has_active_viewer);
                        if !has_active_viewer {
                            pty_rx = None;
                            subscribed_pane_id.clear();
                            snapshot_dirty = false;
                            next_meta_check = Instant::now() + IDLE_META_POLL_INTERVAL;
                        } else if woke_up {
                            panes_dirty = true;
                            snapshot_dirty = true;
                            burst_until = Some(Instant::now() + INTERACTIVE_BURST_WINDOW);
                            next_meta_check = Instant::now() + ACTIVE_META_POLL_INTERVAL;
                            arm_deadline(&mut flush_deadline, Instant::now());
                        }
                    }
                    DownlinkSignal::DesiredPaneChanged { pane_id } => {
                        if desired_pane_id != pane_id {
                            desired_pane_id = pane_id;
                            tracker.invalidate_snapshot();
                            panes_dirty = true;
                            snapshot_dirty = true;
                            burst_until = Some(Instant::now() + INTERACTIVE_BURST_WINDOW);
                            arm_deadline(&mut flush_deadline, Instant::now());
                        }
                    }
                    DownlinkSignal::CommandExecuted { preferred_pane_id } => {
                        if let Some(pane_id) = preferred_pane_id {
                            desired_pane_id = pane_id.clone();
                            pending_preferred_pane_id = Some(pane_id);
                        }
                        panes_dirty = true;
                        snapshot_dirty = true;
                        burst_until = Some(Instant::now() + INTERACTIVE_BURST_WINDOW);
                        arm_deadline(&mut flush_deadline, Instant::now() + URGENT_FLUSH_DELAY);
                    }
                    DownlinkSignal::PollUnavailableFallback => {
                        legacy_mode = true;
                        panes_dirty = true;
                        snapshot_dirty = tracker.has_active_viewer;
                        arm_deadline(&mut flush_deadline, Instant::now());
                    }
                }
            }
            pty_signal = recv_pty_signal(&mut pty_rx), if !legacy_mode && tracker.has_active_viewer && pty_rx.is_some() => {
                match pty_signal {
                    PtySignal::Activity => {
                        snapshot_dirty = true;
                        let delay = if burst_until.is_some_and(|until| Instant::now() < until) {
                            URGENT_FLUSH_DELAY
                        } else {
                            STREAM_COALESCE_DELAY
                        };
                        arm_deadline(&mut flush_deadline, Instant::now() + delay);
                    }
                    PtySignal::Closed => {
                        pty_rx = None;
                        subscribed_pane_id.clear();
                        panes_dirty = true;
                        snapshot_dirty = true;
                        arm_deadline(&mut flush_deadline, Instant::now() + URGENT_FLUSH_DELAY);
                    }
                }
            }
            _ = sleep_until_opt(flush_deadline), if flush_deadline.is_some() => {}
            _ = tokio::time::sleep_until(next_meta_check), if !legacy_mode => {
                let interval = if tracker.has_active_viewer {
                    ACTIVE_META_POLL_INTERVAL
                } else {
                    IDLE_META_POLL_INTERVAL
                };
                next_meta_check = Instant::now() + interval;
                let latest_panes = backend.list_panes().await.unwrap_or_default();
                let (_, unchanged) = tracker.evaluate_panes(&latest_panes);
                cached_panes = latest_panes;
                if !unchanged {
                    if tracker.has_active_viewer {
                        snapshot_dirty = true;
                    }
                    arm_deadline(&mut flush_deadline, Instant::now());
                }
            }
            _ = tokio::time::sleep_until(next_no_pty_fallback), if use_no_pty_fallback => {
                next_no_pty_fallback = Instant::now() + NO_PTY_SNAPSHOT_FALLBACK_INTERVAL;
                snapshot_dirty = true;
                arm_deadline(&mut flush_deadline, Instant::now());
            }
        }
    }
}

enum PtySignal {
    Activity,
    Closed,
}

async fn recv_pty_signal(rx: &mut Option<PtyReadReceiver>) -> PtySignal {
    let Some(receiver) = rx.as_mut() else {
        return std::future::pending().await;
    };
    match receiver.recv().await {
        Ok(_) | Err(async_broadcast::RecvError::Overflowed(_)) => {
            while let Ok(_) | Err(async_broadcast::TryRecvError::Overflowed(_)) =
                receiver.try_recv()
            {}
            PtySignal::Activity
        }
        Err(async_broadcast::RecvError::Closed) => PtySignal::Closed,
    }
}

async fn sleep_until_opt(deadline: Option<Instant>) {
    match deadline {
        Some(target) => tokio::time::sleep_until(target).await,
        None => std::future::pending().await,
    }
}

async fn sleep_or_shutdown(duration: Duration, shutdown_watch: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        _ = shutdown_watch.changed() => true,
        _ = tokio::time::sleep(duration) => false,
    }
}

fn arm_deadline(current: &mut Option<Instant>, candidate: Instant) {
    match current {
        Some(existing) if *existing <= candidate => {}
        _ => *current = Some(candidate),
    }
}

fn record_command_id(seen: &mut VecDeque<i64>, id: i64) -> bool {
    if seen.contains(&id) {
        return false;
    }
    if seen.len() >= MAX_SEEN_COMMAND_IDS {
        seen.pop_front();
    }
    seen.push_back(id);
    true
}

async fn execute_command_action(
    backend: &Arc<dyn RemoteControlBackend>,
    pane_id: String,
    action: RelayCommandAction,
) -> Option<String> {
    match action {
        RelayCommandAction::Input(input_payload) => {
            let _ = backend.send_input(pane_id, input_payload).await;
            None
        }
        RelayCommandAction::NewTab => {
            let reference = (!pane_id.is_empty()).then_some(pane_id);
            backend
                .create_new_tab(reference)
                .await
                .ok()
                .map(|new_pane| new_pane.pane_id)
        }
    }
}

fn compute_tail_patch<'a>(
    prev: &str,
    next: &'a str,
    base_version: u64,
) -> Option<RelaySnapshotPatch<'a>> {
    if base_version == 0 || prev == next {
        return None;
    }
    let mut utf16_prefix = 0usize;
    let mut byte_prefix = 0usize;
    for (prev_ch, next_ch) in prev.chars().zip(next.chars()) {
        if prev_ch != next_ch {
            break;
        }
        utf16_prefix += prev_ch.len_utf16();
        byte_prefix += prev_ch.len_utf8();
    }
    let tail = &next[byte_prefix..];
    if utf16_prefix >= MIN_PATCH_PREFIX_UTF16 && tail.len() * 10 < next.len() * 6 {
        Some(RelaySnapshotPatch {
            base_version,
            keep_prefix_len: utf16_prefix,
            tail_ansi: tail,
        })
    } else {
        None
    }
}

fn hash_panes(panes: &[RemotePaneInfo]) -> u64 {
    let mut hasher = DefaultHasher::new();
    panes.len().hash(&mut hasher);
    for pane in panes {
        pane.pane_id.hash(&mut hasher);
        pane.window_index.hash(&mut hasher);
        pane.tab_index.hash(&mut hasher);
        pane.pane_index.hash(&mut hasher);
        pane.title.hash(&mut hasher);
        pane.cwd.hash(&mut hasher);
        pane.git_branch.hash(&mut hasher);
        pane.is_active.hash(&mut hasher);
        pane.cols.hash(&mut hasher);
        pane.rows.hash(&mut hasher);
        pane.is_alt_screen.hash(&mut hasher);
        std::mem::discriminant(&pane.mode).hash(&mut hasher);
        pane.cli_agent.is_some().hash(&mut hasher);
        if let Some(agent) = &pane.cli_agent {
            agent.name.hash(&mut hasher);
            agent.status.hash(&mut hasher);
            agent.is_blocked.hash(&mut hasher);
            agent.message.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn hash_snapshot(pane_id: &str, ansi: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    pane_id.hash(&mut hasher);
    ansi.hash(&mut hasher);
    hasher.finish()
}

fn select_target_pane_id(desired_pane_id: &str, panes: &[RemotePaneInfo]) -> String {
    if !desired_pane_id.is_empty() && panes.iter().any(|pane| pane.pane_id == desired_pane_id) {
        return desired_pane_id.to_owned();
    }
    if let Some(active) = panes.iter().find(|pane| pane.is_active) {
        return active.pane_id.clone();
    }
    panes
        .first()
        .map(|pane| pane.pane_id.clone())
        .unwrap_or_default()
}

#[derive(Debug)]
enum RelayCommandAction {
    Input(RemoteInputPayload),
    NewTab,
}

fn parse_command_action(cmd: &RelayPendingCommandDto) -> Option<RelayCommandAction> {
    match cmd.kind.as_str() {
        "command" => Some(RelayCommandAction::Input(RemoteInputPayload::Command {
            text: cmd.payload.clone(),
        })),
        "raw" => Some(RelayCommandAction::Input(RemoteInputPayload::Raw {
            data: cmd.payload.clone(),
        })),
        "new_tab" => Some(RelayCommandAction::NewTab),
        _ => None,
    }
}

fn resolve_host_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|val| !val.trim().is_empty())
        .unwrap_or_else(|| "WarpX Mac".to_owned())
}

#[cfg(test)]
#[path = "relay_client_tests.rs"]
mod tests;
