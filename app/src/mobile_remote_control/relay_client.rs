use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::mobile_remote_control::bridge::{
    RemoteCliAgentInfo, RemoteInputPayload, RemotePaneInfo, TerminalInputMode,
};
use crate::mobile_remote_control::server::RemoteControlBackend;

const ACTIVE_SYNC_INTERVAL: Duration = Duration::from_millis(700);
const IDLE_SYNC_INTERVAL: Duration = Duration::from_secs(5);
const FAST_FOLLOWUP_DELAY: Duration = Duration::from_millis(150);
const ERROR_BACKOFF_DELAY: Duration = Duration::from_secs(2);
const HTTP_TIMEOUT: Duration = Duration::from_secs(12);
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
    preferred_pane_id: Option<&'a str>,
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
}

#[derive(Debug)]
struct SyncTracker {
    has_active_viewer: bool,
    last_panes_hash: Option<u64>,
    last_snapshot_hash: Option<u64>,
    last_snapshot_pane_id: String,
    snapshot_version: u64,
}

impl SyncTracker {
    fn new() -> Self {
        Self {
            // Start active for the initial sync so the first phone open has an immediate frame.
            has_active_viewer: true,
            last_panes_hash: None,
            last_snapshot_hash: None,
            last_snapshot_pane_id: String::new(),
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

    fn next_snapshot_version(&self, snapshot_unchanged: bool) -> u64 {
        if snapshot_unchanged {
            self.snapshot_version
        } else {
            self.snapshot_version.wrapping_add(1)
        }
    }

    fn on_sync_success(
        &mut self,
        panes_hash: u64,
        snapshot_hash: Option<u64>,
        snapshot_pane_id: &str,
        snapshot_unchanged: bool,
        next_has_active_viewer: bool,
    ) -> Duration {
        self.last_panes_hash = Some(panes_hash);
        if !snapshot_unchanged && let Some(hash) = snapshot_hash {
            self.last_snapshot_hash = Some(hash);
            self.last_snapshot_pane_id = snapshot_pane_id.to_owned();
            self.snapshot_version = self.snapshot_version.wrapping_add(1);
        }

        let woke_up = !self.has_active_viewer && next_has_active_viewer;
        self.has_active_viewer = next_has_active_viewer;
        if woke_up {
            self.last_snapshot_hash = None;
            return FAST_FOLLOWUP_DELAY;
        }

        if self.has_active_viewer {
            ACTIVE_SYNC_INTERVAL
        } else {
            IDLE_SYNC_INTERVAL
        }
    }

    fn invalidate_snapshot(&mut self) {
        self.last_snapshot_hash = None;
    }

    fn on_sync_error(&mut self) {
        self.last_panes_hash = None;
        self.last_snapshot_hash = None;
    }
}

pub fn spawn_cloud_relay_loop(
    config: CloudRelayConfig,
    read_only: Arc<AtomicBool>,
    backend: Arc<dyn RemoteControlBackend>,
    mut shutdown_rx: oneshot::Receiver<()>,
    on_event: impl Fn(RelayClientEvent) + Send + Sync + 'static,
) {
    tokio::spawn(async move {
        let client = match reqwest::Client::builder().timeout(HTTP_TIMEOUT).build() {
            Ok(client) => client,
            Err(err) => {
                on_event(RelayClientEvent::SyncError(format!(
                    "Failed to create HTTP client: {err}"
                )));
                return;
            }
        };

        let host_name = resolve_host_name();
        let sync_url = config.sync_endpoint_url();
        let auth_header = format!("Bearer {}", config.api_key.trim());
        let mut desired_pane_id = String::new();
        let mut pending_preferred_pane_id: Option<String> = None;
        let mut pending_acks: Vec<i64> = Vec::new();
        let mut tracker = SyncTracker::new();
        let mut last_reported_viewer: Option<bool> = None;

        loop {
            let panes = backend.list_panes().await.unwrap_or_default();
            let (panes_hash, panes_unchanged) = tracker.evaluate_panes(&panes);
            let target_pane_id = select_target_pane_id(&desired_pane_id, &panes);

            let fetched_snapshot = if !tracker.should_fetch_snapshot() || target_pane_id.is_empty()
            {
                None
            } else {
                match backend.snapshot_only(target_pane_id.clone()).await {
                    Ok(snap) => Some((snap.pane.pane_id, snap.ansi)),
                    Err(_) => Some((String::new(), String::new())),
                }
            };

            let (snapshot_hash, snapshot_unchanged) = tracker.evaluate_snapshot(
                fetched_snapshot
                    .as_ref()
                    .map(|(pane_id, ansi)| (pane_id.as_str(), ansi.as_str())),
            );
            let (snapshot_pane_id, snapshot_ansi) = if snapshot_unchanged {
                ("", "")
            } else if let Some((pane_id, ansi)) = fetched_snapshot.as_ref() {
                (pane_id.as_str(), ansi.as_str())
            } else {
                ("", "")
            };

            let outbound_panes = if panes_unchanged {
                Vec::new()
            } else {
                panes.iter().map(RelaySyncPane::from).collect()
            };
            let snapshot_version = tracker.next_snapshot_version(snapshot_unchanged);
            let is_read_only = read_only.load(Ordering::Relaxed);
            let preferred_pane_id_batch = pending_preferred_pane_id.take();
            let ack_batch = std::mem::take(&mut pending_acks);
            let payload = RelaySyncPayload {
                host_name: &host_name,
                read_only: is_read_only,
                panes: outbound_panes,
                snapshot_pane_id,
                snapshot_ansi,
                snapshot_version,
                panes_unchanged,
                snapshot_unchanged,
                preferred_pane_id: preferred_pane_id_batch.as_deref(),
                ack_command_ids: ack_batch.clone(),
            };

            let mut next_delay = match client
                .post(&sync_url)
                .header(reqwest::header::AUTHORIZATION, &auth_header)
                .json(&payload)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    let sync_resp =
                        resp.json::<RelaySyncResponseDto>()
                            .await
                            .unwrap_or(RelaySyncResponseDto {
                                desired_pane_id: String::new(),
                                commands: Vec::new(),
                                has_active_viewer: tracker.has_active_viewer,
                            });

                    let mut delay = tracker.on_sync_success(
                        panes_hash,
                        snapshot_hash,
                        snapshot_pane_id,
                        snapshot_unchanged,
                        sync_resp.has_active_viewer,
                    );

                    if last_reported_viewer != Some(sync_resp.has_active_viewer) {
                        last_reported_viewer = Some(sync_resp.has_active_viewer);
                        on_event(RelayClientEvent::Status {
                            has_active_viewer: sync_resp.has_active_viewer,
                        });
                    }

                    if !sync_resp.desired_pane_id.is_empty()
                        && sync_resp.desired_pane_id != desired_pane_id
                    {
                        desired_pane_id = sync_resp.desired_pane_id;
                        tracker.invalidate_snapshot();
                        delay = FAST_FOLLOWUP_DELAY;
                    }
                    if !sync_resp.commands.is_empty() {
                        for cmd in sync_resp.commands {
                            if !read_only.load(Ordering::Relaxed)
                                && let Some(action) = parse_command_action(&cmd)
                            {
                                match action {
                                    RelayCommandAction::Input(input_payload) => {
                                        let _ =
                                            backend.send_input(cmd.pane_id, input_payload).await;
                                    }
                                    RelayCommandAction::NewTab => {
                                        let reference =
                                            (!cmd.pane_id.is_empty()).then_some(cmd.pane_id);
                                        if let Ok(new_pane) =
                                            backend.create_new_tab(reference).await
                                        {
                                            desired_pane_id = new_pane.pane_id.clone();
                                            pending_preferred_pane_id = Some(new_pane.pane_id);
                                        }
                                    }
                                }
                            }
                            pending_acks.push(cmd.id);
                        }
                        tracker.invalidate_snapshot();
                        delay = FAST_FOLLOWUP_DELAY;
                    }
                    delay
                }
                Ok(resp) => {
                    if pending_preferred_pane_id.is_none() {
                        pending_preferred_pane_id = preferred_pane_id_batch;
                    }
                    pending_acks.extend(ack_batch);
                    tracker.on_sync_error();
                    last_reported_viewer = None;
                    let status = resp.status();
                    on_event(RelayClientEvent::SyncError(format!(
                        "Relay sync rejected with HTTP {status}"
                    )));
                    ERROR_BACKOFF_DELAY
                }
                Err(err) => {
                    if pending_preferred_pane_id.is_none() {
                        pending_preferred_pane_id = preferred_pane_id_batch;
                    }
                    pending_acks.extend(ack_batch);
                    tracker.on_sync_error();
                    last_reported_viewer = None;
                    on_event(RelayClientEvent::SyncError(format!(
                        "Relay connection error: {err}"
                    )));
                    ERROR_BACKOFF_DELAY
                }
            };

            if !pending_acks.is_empty() && next_delay > FAST_FOLLOWUP_DELAY {
                next_delay = FAST_FOLLOWUP_DELAY;
            }

            tokio::select! {
                _ = &mut shutdown_rx => break,
                _ = tokio::time::sleep(next_delay) => {}
            }
        }
    });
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
