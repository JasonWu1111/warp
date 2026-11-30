pub mod auth;
pub mod bridge;
pub mod modal;
pub mod relay_client;
pub mod server;
pub mod web_ui;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tokio::net::TcpListener;
use tokio::sync::oneshot;
use warpui::{Entity, ModelContext, SingletonEntity};

use self::auth::RemoteAuthStore;
use self::relay_client::{
    RelayClientEvent, load_cloud_relay_config, relay_config_path, spawn_cloud_relay_loop,
};
use self::server::{RemoteServerState, WarpUiRemoteBackend, build_router};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MobileRemoteControlEvent {
    StateChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteControlMode {
    CloudRelay,
    LocalOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteControlPhase {
    Stopped,
    Connecting,
    Running,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteControlToolbarStatus {
    Stopped,
    Standby,
    Live,
}

#[derive(Debug, Clone)]
pub struct RemoteControlViewState {
    pub phase: RemoteControlPhase,
    pub mode: Option<RemoteControlMode>,
    pub relay_configured: bool,
    pub relay_url: Option<String>,
    pub relay_key_preview: Option<String>,
    pub relay_config_path_display: String,
    pub local_url: Option<String>,
    pub pair_url: Option<String>,
    pub access_code: Option<String>,
    pub read_only: bool,
    pub prevent_sleep_enabled: bool,
    pub has_active_viewer: bool,
    pub active_streams: usize,
    pub authenticated_sessions: usize,
    pub notice: Option<String>,
}

pub struct MobileRemoteControlModel {
    phase: RemoteControlPhase,
    mode: Option<RemoteControlMode>,
    local_port: Option<u16>,
    active_relay_url: Option<String>,
    has_active_viewer: bool,
    notice: Option<String>,
    read_only: Arc<AtomicBool>,
    prevent_sleep_enabled: bool,
    sleep_guard: Option<prevent_sleep::Guard>,
    active_clients: Arc<AtomicUsize>,
    auth: Arc<RemoteAuthStore>,
    runtime: Option<tokio::runtime::Runtime>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl Entity for MobileRemoteControlModel {
    type Event = MobileRemoteControlEvent;
}

impl SingletonEntity for MobileRemoteControlModel {}

impl MobileRemoteControlModel {
    pub fn new(_ctx: &mut ModelContext<Self>) -> Self {
        Self {
            phase: RemoteControlPhase::Stopped,
            mode: None,
            local_port: None,
            active_relay_url: None,
            has_active_viewer: false,
            notice: None,
            read_only: Arc::new(AtomicBool::new(false)),
            prevent_sleep_enabled: false,
            sleep_guard: None,
            active_clients: Arc::new(AtomicUsize::new(0)),
            auth: Arc::new(RemoteAuthStore::new()),
            runtime: None,
            shutdown_tx: None,
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self.phase,
            RemoteControlPhase::Connecting | RemoteControlPhase::Running
        )
    }

    pub fn toolbar_status(&self) -> RemoteControlToolbarStatus {
        if !self.is_active() {
            return RemoteControlToolbarStatus::Stopped;
        }
        match self.mode {
            Some(RemoteControlMode::CloudRelay) => {
                if self.phase == RemoteControlPhase::Running && self.has_active_viewer {
                    RemoteControlToolbarStatus::Live
                } else {
                    RemoteControlToolbarStatus::Standby
                }
            }
            Some(RemoteControlMode::LocalOnly) => {
                if self.active_clients.load(Ordering::Relaxed) > 0 {
                    RemoteControlToolbarStatus::Live
                } else {
                    RemoteControlToolbarStatus::Standby
                }
            }
            None => RemoteControlToolbarStatus::Stopped,
        }
    }

    pub fn view_state(&self) -> RemoteControlViewState {
        let configured = load_cloud_relay_config();
        let relay_url = self
            .active_relay_url
            .clone()
            .or_else(|| configured.as_ref().map(|cfg| cfg.normalized_base_url()));
        let relay_key_preview = configured.as_ref().map(|cfg| cfg.key_preview());
        let relay_config_path_display = relay_config_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "~/.warp-oss/mobile_remote_relay.json".to_owned());

        let local_url = self
            .local_port
            .map(|port| format!("http://127.0.0.1:{port}"));

        let pair_url = match (&self.mode, self.is_active()) {
            (Some(RemoteControlMode::CloudRelay), true) => relay_url.clone(),
            (Some(RemoteControlMode::LocalOnly), true) => local_url
                .as_ref()
                .map(|base| format!("{base}/pair?token={}", self.auth.current_pair_token())),
            _ => None,
        };
        let access_code = match (&self.mode, self.is_active()) {
            (Some(RemoteControlMode::LocalOnly), true) => Some(self.auth.current_access_code()),
            _ => None,
        };

        RemoteControlViewState {
            phase: self.phase.clone(),
            mode: self.mode.clone(),
            relay_configured: configured.is_some(),
            relay_url,
            relay_key_preview,
            relay_config_path_display,
            local_url,
            pair_url,
            access_code,
            read_only: self.read_only.load(Ordering::Relaxed),
            prevent_sleep_enabled: self.prevent_sleep_enabled,
            has_active_viewer: self.has_active_viewer,
            active_streams: self.active_clients.load(Ordering::Relaxed),
            authenticated_sessions: self.auth.active_session_count(),
            notice: self.notice.clone(),
        }
    }

    pub fn notify_state_changed(&mut self, ctx: &mut ModelContext<Self>) {
        ctx.emit(MobileRemoteControlEvent::StateChanged);
    }

    pub fn start_cloud_relay(&mut self, ctx: &mut ModelContext<Self>) {
        self.stop_internal();

        let Some(config) = load_cloud_relay_config() else {
            self.phase = RemoteControlPhase::Error;
            self.notice =
                Some("Relay config not found at ~/.warp-oss/mobile_remote_relay.json".to_owned());
            ctx.emit(MobileRemoteControlEvent::StateChanged);
            return;
        };

        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                self.phase = RemoteControlPhase::Error;
                self.notice = Some(format!("Failed to initialize async runtime: {err}"));
                ctx.emit(MobileRemoteControlEvent::StateChanged);
                return;
            }
        };

        let spawner = ctx.spawner();
        let backend = Arc::new(WarpUiRemoteBackend::new(spawner.clone()));
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let normalized_url = config.normalized_base_url();

        let event_spawner = spawner.clone();
        let _guard = runtime.enter();
        spawn_cloud_relay_loop(
            config,
            self.read_only.clone(),
            backend,
            shutdown_rx,
            move |event| {
                let spawner = event_spawner.clone();
                tokio::spawn(async move {
                    let _ = spawner
                        .spawn(move |model, ctx| {
                            model.handle_relay_event(event, ctx);
                        })
                        .await;
                });
            },
        );
        drop(_guard);

        self.active_relay_url = Some(normalized_url);
        self.mode = Some(RemoteControlMode::CloudRelay);
        self.phase = RemoteControlPhase::Connecting;
        self.shutdown_tx = Some(shutdown_tx);
        self.runtime = Some(runtime);
        self.notice = None;
        self.update_sleep_guard();

        ctx.emit(MobileRemoteControlEvent::StateChanged);
    }

    pub fn start_local_only(&mut self, ctx: &mut ModelContext<Self>) {
        self.stop_internal();

        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                self.phase = RemoteControlPhase::Error;
                self.notice = Some(format!("Failed to initialize async runtime: {err}"));
                ctx.emit(MobileRemoteControlEvent::StateChanged);
                return;
            }
        };

        let listener =
            match runtime.block_on(TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))) {
                Ok(listener) => listener,
                Err(err) => {
                    self.phase = RemoteControlPhase::Error;
                    self.notice = Some(format!("Failed to bind local server port: {err}"));
                    ctx.emit(MobileRemoteControlEvent::StateChanged);
                    return;
                }
            };

        let local_port = match listener.local_addr() {
            Ok(addr) => addr.port(),
            Err(err) => {
                self.phase = RemoteControlPhase::Error;
                self.notice = Some(format!("Failed to inspect local server port: {err}"));
                ctx.emit(MobileRemoteControlEvent::StateChanged);
                return;
            }
        };

        self.auth.revoke_all();
        self.active_clients.store(0, Ordering::Relaxed);

        let spawner = ctx.spawner();
        let backend = Arc::new(WarpUiRemoteBackend::new(spawner));
        let server_state = RemoteServerState {
            auth: self.auth.clone(),
            read_only: self.read_only.clone(),
            active_clients: self.active_clients.clone(),
            backend,
        };
        let router = build_router(server_state);
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        runtime.spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            });
            if let Err(err) = server.await {
                log::warn!("Mobile remote control local server stopped with error: {err}");
            }
        });

        self.local_port = Some(local_port);
        self.mode = Some(RemoteControlMode::LocalOnly);
        self.phase = RemoteControlPhase::Running;
        self.shutdown_tx = Some(shutdown_tx);
        self.runtime = Some(runtime);
        self.notice = None;
        self.update_sleep_guard();

        ctx.emit(MobileRemoteControlEvent::StateChanged);
    }

    fn handle_relay_event(&mut self, event: RelayClientEvent, ctx: &mut ModelContext<Self>) {
        if !self.is_active() {
            return;
        }
        match event {
            RelayClientEvent::Status { has_active_viewer } => {
                self.phase = RemoteControlPhase::Running;
                self.has_active_viewer = has_active_viewer;
                self.notice = None;
            }
            RelayClientEvent::SyncError(message) => {
                self.has_active_viewer = false;
                self.notice = Some(message);
            }
        }
        ctx.emit(MobileRemoteControlEvent::StateChanged);
    }

    pub fn stop(&mut self, ctx: &mut ModelContext<Self>) {
        self.stop_internal();
        ctx.emit(MobileRemoteControlEvent::StateChanged);
    }

    fn stop_internal(&mut self) {
        self.auth.revoke_all();
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
        self.sleep_guard = None;
        self.active_clients.store(0, Ordering::Relaxed);
        self.local_port = None;
        self.active_relay_url = None;
        self.has_active_viewer = false;
        self.mode = None;
        self.notice = None;
        self.phase = RemoteControlPhase::Stopped;
    }

    pub fn rotate_pair_link(&mut self, ctx: &mut ModelContext<Self>) {
        self.auth.rotate_pairing_credentials();
        ctx.emit(MobileRemoteControlEvent::StateChanged);
    }

    pub fn revoke_all_sessions(&mut self, ctx: &mut ModelContext<Self>) {
        self.auth.revoke_all();
        ctx.emit(MobileRemoteControlEvent::StateChanged);
    }

    pub fn toggle_read_only(&mut self, ctx: &mut ModelContext<Self>) {
        let prev = self.read_only.load(Ordering::Relaxed);
        self.read_only.store(!prev, Ordering::Relaxed);
        ctx.emit(MobileRemoteControlEvent::StateChanged);
    }

    pub fn toggle_prevent_sleep(&mut self, ctx: &mut ModelContext<Self>) {
        self.prevent_sleep_enabled = !self.prevent_sleep_enabled;
        self.update_sleep_guard();
        ctx.emit(MobileRemoteControlEvent::StateChanged);
    }

    fn update_sleep_guard(&mut self) {
        if self.prevent_sleep_enabled && self.is_active() {
            if self.sleep_guard.is_none() {
                self.sleep_guard =
                    Some(prevent_sleep::prevent_sleep("WarpX Mobile Remote Control"));
            }
        } else {
            self.sleep_guard = None;
        }
    }
}

impl Drop for MobileRemoteControlModel {
    fn drop(&mut self) {
        self.stop_internal();
    }
}
