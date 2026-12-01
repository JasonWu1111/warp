use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures::Stream;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::mpsc;
use warpui::ModelSpawner;

use crate::mobile_remote_control::auth::{
    CodeLoginError, RemoteAuthStore, build_clear_session_cookie, build_session_cookie,
    extract_session_cookie,
};
use crate::mobile_remote_control::bridge::{
    self, BridgeError, PtyReadReceiver, RemoteInputPayload, RemotePaneInfo, RemoteTerminalSnapshot,
    SnapshotSubscription,
};
use crate::mobile_remote_control::{MobileRemoteControlModel, web_ui};

pub const CSRF_HEADER_NAME: &str = "x-warpx-remote";
const STREAM_POLL_INTERVAL: Duration = Duration::from_secs(2);
const SSE_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(15);

pub type BoxFuture<'a, T> = Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

pub trait RemoteControlBackend: Send + Sync + 'static {
    fn list_panes(&self) -> BoxFuture<'_, Result<Vec<RemotePaneInfo>, BridgeError>>;

    fn snapshot_and_subscribe(
        &self,
        pane_id: String,
    ) -> BoxFuture<'_, Result<SnapshotSubscription, BridgeError>>;

    fn snapshot_only(
        &self,
        pane_id: String,
    ) -> BoxFuture<'_, Result<RemoteTerminalSnapshot, BridgeError>>;

    fn send_input(
        &self,
        pane_id: String,
        payload: RemoteInputPayload,
    ) -> BoxFuture<'_, Result<(), BridgeError>>;

    fn create_new_tab(
        &self,
        reference_pane_id: Option<String>,
    ) -> BoxFuture<'_, Result<RemotePaneInfo, BridgeError>>;

    fn notify_client_count_changed(&self);
}

pub struct WarpUiRemoteBackend {
    spawner: ModelSpawner<MobileRemoteControlModel>,
}

impl WarpUiRemoteBackend {
    pub fn new(spawner: ModelSpawner<MobileRemoteControlModel>) -> Self {
        Self { spawner }
    }
}

impl RemoteControlBackend for WarpUiRemoteBackend {
    fn list_panes(&self) -> BoxFuture<'_, Result<Vec<RemotePaneInfo>, BridgeError>> {
        let spawner = self.spawner.clone();
        Box::pin(async move {
            spawner
                .spawn(|_, ctx| bridge::list_panes(ctx))
                .await
                .map_err(|_| BridgeError::PaneNotFound)
        })
    }

    fn snapshot_and_subscribe(
        &self,
        pane_id: String,
    ) -> BoxFuture<'_, Result<SnapshotSubscription, BridgeError>> {
        let spawner = self.spawner.clone();
        Box::pin(async move {
            spawner
                .spawn(move |_, ctx| bridge::snapshot_and_subscribe(&pane_id, ctx))
                .await
                .map_err(|_| BridgeError::PaneNotFound)?
        })
    }

    fn snapshot_only(
        &self,
        pane_id: String,
    ) -> BoxFuture<'_, Result<RemoteTerminalSnapshot, BridgeError>> {
        let spawner = self.spawner.clone();
        Box::pin(async move {
            spawner
                .spawn(move |_, ctx| bridge::snapshot_only(&pane_id, ctx))
                .await
                .map_err(|_| BridgeError::PaneNotFound)?
        })
    }

    fn send_input(
        &self,
        pane_id: String,
        payload: RemoteInputPayload,
    ) -> BoxFuture<'_, Result<(), BridgeError>> {
        let spawner = self.spawner.clone();
        Box::pin(async move {
            spawner
                .spawn(move |_, ctx| bridge::send_input(&pane_id, payload, ctx))
                .await
                .map_err(|_| BridgeError::PaneNotFound)?
        })
    }

    fn create_new_tab(
        &self,
        reference_pane_id: Option<String>,
    ) -> BoxFuture<'_, Result<RemotePaneInfo, BridgeError>> {
        let spawner = self.spawner.clone();
        Box::pin(async move {
            spawner
                .spawn(move |_, ctx| bridge::create_new_tab(reference_pane_id.as_deref(), ctx))
                .await
                .map_err(|_| BridgeError::NoWorkspace)?
        })
    }

    fn notify_client_count_changed(&self) {
        let spawner = self.spawner.clone();
        tokio::spawn(async move {
            let _ = spawner
                .spawn(|model, ctx| {
                    model.notify_state_changed(ctx);
                })
                .await;
        });
    }
}

#[derive(Clone)]
pub struct RemoteServerState {
    pub auth: Arc<RemoteAuthStore>,
    pub read_only: Arc<AtomicBool>,
    pub active_clients: Arc<AtomicUsize>,
    pub backend: Arc<dyn RemoteControlBackend>,
}

pub fn build_router(state: RemoteServerState) -> Router {
    Router::new()
        .route("/", get(handle_index))
        .route("/login", get(handle_login_page))
        .route("/pair", get(handle_pair))
        .route("/manifest.webmanifest", get(handle_manifest))
        .route("/icon.svg", get(handle_icon))
        .route("/api/login", post(handle_api_login))
        .route("/api/logout", post(handle_api_logout))
        .route("/api/panes", get(handle_list_panes))
        .route("/api/tabs", post(handle_create_tab))
        .route("/api/panes/{pane_id}/snapshot", get(handle_pane_snapshot))
        .route("/api/panes/{pane_id}/stream", get(handle_pane_stream))
        .route("/api/panes/{pane_id}/input", post(handle_pane_input))
        .with_state(state)
}

#[derive(Deserialize)]
struct PairQuery {
    token: String,
}

#[derive(Deserialize)]
struct LoginRequest {
    code: String,
}

#[derive(Deserialize, Default)]
struct CreateTabRequest {
    #[serde(default)]
    reference_pane_id: Option<String>,
}

#[derive(Serialize)]
struct PanesResponse {
    read_only: bool,
    panes: Vec<RemotePaneInfo>,
}

async fn handle_index(State(state): State<RemoteServerState>, headers: HeaderMap) -> Response {
    if !is_authenticated(&state, &headers) {
        return Redirect::to("/login").into_response();
    }
    Html(web_ui::APP_HTML).into_response()
}

async fn handle_login_page(State(state): State<RemoteServerState>, headers: HeaderMap) -> Response {
    if is_authenticated(&state, &headers) {
        return Redirect::to("/").into_response();
    }
    Html(web_ui::LOGIN_HTML).into_response()
}

async fn handle_pair(
    State(state): State<RemoteServerState>,
    headers: HeaderMap,
    Query(query): Query<PairQuery>,
) -> Response {
    let Some(session_id) = state.auth.consume_pair_token(&query.token) else {
        return (StatusCode::UNAUTHORIZED, Html(web_ui::PAIR_EXPIRED_HTML)).into_response();
    };
    state.backend.notify_client_count_changed();
    let cookie = build_session_cookie(&session_id, is_https_request(&headers));
    let mut response = Redirect::to("/").into_response();
    if let Ok(header_val) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(SET_COOKIE, header_val);
    }
    response
}

async fn handle_api_login(
    State(state): State<RemoteServerState>,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> Response {
    if !has_csrf_header(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "missing_csrf_header" })),
        )
            .into_response();
    }
    match state.auth.login_with_access_code(&req.code) {
        Ok(session_id) => {
            state.backend.notify_client_count_changed();
            let cookie = build_session_cookie(&session_id, is_https_request(&headers));
            let mut response = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
            if let Ok(header_val) = HeaderValue::from_str(&cookie) {
                response.headers_mut().insert(SET_COOKIE, header_val);
            }
            response
        }
        Err(CodeLoginError::InvalidCode) => (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid_code", "message": "Invalid access code" })),
        )
            .into_response(),
        Err(CodeLoginError::RateLimited) => (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": "rate_limited",
                "message": "Too many failed attempts. Try again in 1 minute."
            })),
        )
            .into_response(),
    }
}

async fn handle_api_logout(State(state): State<RemoteServerState>, headers: HeaderMap) -> Response {
    if !has_csrf_header(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "missing_csrf_header" })),
        )
            .into_response();
    }
    if let Some(session_id) = extract_session_cookie(cookie_header_str(&headers)) {
        state.auth.logout_session(&session_id);
        state.backend.notify_client_count_changed();
    }
    let cookie = build_clear_session_cookie(is_https_request(&headers));
    let mut response = (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
    if let Ok(header_val) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(SET_COOKIE, header_val);
    }
    response
}

async fn handle_manifest() -> Response {
    (
        [("content-type", "application/manifest+json; charset=utf-8")],
        web_ui::MANIFEST_JSON,
    )
        .into_response()
}

async fn handle_icon() -> Response {
    (
        [("content-type", "image/svg+xml; charset=utf-8")],
        web_ui::ICON_SVG,
    )
        .into_response()
}

async fn handle_list_panes(State(state): State<RemoteServerState>, headers: HeaderMap) -> Response {
    if !is_authenticated(&state, &headers) {
        return unauthorized_json();
    }
    match state.backend.list_panes().await {
        Ok(panes) => Json(PanesResponse {
            read_only: state.read_only.load(Ordering::Relaxed),
            panes,
        })
        .into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "bridge_unavailable" })),
        )
            .into_response(),
    }
}

async fn handle_create_tab(
    State(state): State<RemoteServerState>,
    headers: HeaderMap,
    body: Option<Json<CreateTabRequest>>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return unauthorized_json();
    }
    if !has_csrf_header(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "missing_csrf_header" })),
        )
            .into_response();
    }
    if state.read_only.load(Ordering::Relaxed) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "read_only",
                "message": "WarpX remote control is currently in read-only mode."
            })),
        )
            .into_response();
    }
    let reference_pane_id = body.and_then(|Json(req)| req.reference_pane_id);
    match state.backend.create_new_tab(reference_pane_id).await {
        Ok(pane) => Json(json!({ "ok": true, "pane": pane })).into_response(),
        Err(BridgeError::NoWorkspace | BridgeError::PaneNotFound) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "workspace_unavailable" })),
        )
            .into_response(),
    }
}

async fn handle_pane_snapshot(
    State(state): State<RemoteServerState>,
    headers: HeaderMap,
    Path(pane_id): Path<String>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return unauthorized_json();
    }
    match state.backend.snapshot_only(pane_id).await {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(BridgeError::PaneNotFound) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "pane_not_found" })),
        )
            .into_response(),
        Err(BridgeError::NoWorkspace) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "workspace_unavailable" })),
        )
            .into_response(),
    }
}

async fn handle_pane_input(
    State(state): State<RemoteServerState>,
    headers: HeaderMap,
    Path(pane_id): Path<String>,
    Json(payload): Json<RemoteInputPayload>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return unauthorized_json();
    }
    if !has_csrf_header(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "missing_csrf_header" })),
        )
            .into_response();
    }
    if state.read_only.load(Ordering::Relaxed) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "read_only",
                "message": "WarpX remote control is currently in read-only mode."
            })),
        )
            .into_response();
    }
    match state.backend.send_input(pane_id, payload).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(BridgeError::PaneNotFound) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "pane_not_found" })),
        )
            .into_response(),
        Err(BridgeError::NoWorkspace) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "workspace_unavailable" })),
        )
            .into_response(),
    }
}

async fn handle_pane_stream(
    State(state): State<RemoteServerState>,
    headers: HeaderMap,
    Path(pane_id): Path<String>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return unauthorized_json();
    }
    let (initial_snapshot, pty_rx) =
        match state.backend.snapshot_and_subscribe(pane_id.clone()).await {
            Ok(result) => result,
            Err(BridgeError::PaneNotFound) => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": "pane_not_found" })),
                )
                    .into_response();
            }
            Err(BridgeError::NoWorkspace) => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({ "error": "workspace_unavailable" })),
                )
                    .into_response();
            }
        };

    let (tx, rx) = mpsc::channel::<Result<Event, Infallible>>(128);
    let mut revocation_rx = state.auth.subscribe_revocations();
    let initial_epoch = *revocation_rx.borrow();
    let active_clients = state.active_clients.clone();
    let backend = state.backend.clone();
    let read_only = state.read_only.clone();

    active_clients.fetch_add(1, Ordering::Relaxed);
    backend.notify_client_count_changed();

    tokio::spawn(async move {
        struct ClientGuard {
            active_clients: Arc<AtomicUsize>,
            backend: Arc<dyn RemoteControlBackend>,
        }
        impl Drop for ClientGuard {
            fn drop(&mut self) {
                self.active_clients.fetch_sub(1, Ordering::Relaxed);
                self.backend.notify_client_count_changed();
            }
        }
        let _guard = ClientGuard {
            active_clients,
            backend: backend.clone(),
        };

        if let Ok(data) = serde_json::to_string(&initial_snapshot)
            && tx
                .send(Ok(Event::default().event("snapshot").data(data)))
                .await
                .is_err()
        {
            return;
        }

        let mut pty_rx = pty_rx;
        let mut meta_interval = tokio::time::interval(STREAM_POLL_INTERVAL);
        meta_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // First tick fires immediately; skip it because we just sent the snapshot.
        meta_interval.tick().await;

        loop {
            tokio::select! {
                _ = revocation_rx.changed() => {
                    if *revocation_rx.borrow() != initial_epoch {
                        let _ = tx.send(Ok(Event::default().event("revoked").data("{}"))).await;
                        break;
                    }
                }
                _ = meta_interval.tick() => {
                    let meta_payload = json!({
                        "read_only": read_only.load(Ordering::Relaxed),
                    });
                    if tx
                        .send(Ok(Event::default().event("meta").data(meta_payload.to_string())))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                recv = recv_pty_chunk(&mut pty_rx) => {
                    match recv {
                        PtyStreamItem::Bytes(bytes) => {
                            let payload = json!({ "b64": BASE64.encode(bytes.as_slice()) });
                            if tx
                                .send(Ok(Event::default().event("pty").data(payload.to_string())))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        PtyStreamItem::Lagged => {
                            if let Ok(snapshot) = backend.snapshot_only(pane_id.clone()).await
                                && let Ok(data) = serde_json::to_string(&snapshot)
                                && tx
                                    .send(Ok(Event::default().event("snapshot").data(data)))
                                    .await
                                    .is_err()
                            {
                                break;
                            }
                        }
                        PtyStreamItem::Closed => {
                            let _ = tx.send(Ok(Event::default().event("closed").data("{}"))).await;
                            break;
                        }
                    }
                }
            }
        }
    });

    let stream = ReceiverStream(rx);
    let mut response = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(SSE_KEEP_ALIVE_INTERVAL)
                .text("ping"),
        )
        .into_response();
    // Disable reverse-proxy response buffering (important for Cloudflare Tunnel / Nginx SSE).
    response
        .headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    response.headers_mut().insert(
        "cache-control",
        HeaderValue::from_static("no-cache, no-transform"),
    );
    response
}

enum PtyStreamItem {
    Bytes(Arc<Vec<u8>>),
    Lagged,
    Closed,
}

async fn recv_pty_chunk(rx: &mut Option<PtyReadReceiver>) -> PtyStreamItem {
    match rx {
        Some(receiver) => match receiver.recv().await {
            Ok(bytes) => PtyStreamItem::Bytes(bytes),
            Err(async_broadcast::RecvError::Overflowed(_)) => PtyStreamItem::Lagged,
            Err(async_broadcast::RecvError::Closed) => PtyStreamItem::Closed,
        },
        None => std::future::pending().await,
    }
}

struct ReceiverStream<T>(mpsc::Receiver<T>);

impl<T> Stream for ReceiverStream<T> {
    type Item = T;

    fn poll_next(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

fn is_authenticated(state: &RemoteServerState, headers: &HeaderMap) -> bool {
    let Some(session_id) = extract_session_cookie(cookie_header_str(headers)) else {
        return false;
    };
    state.auth.validate_session(&session_id)
}

fn cookie_header_str(headers: &HeaderMap) -> Option<&str> {
    headers.get(COOKIE).and_then(|val| val.to_str().ok())
}

fn has_csrf_header(headers: &HeaderMap) -> bool {
    headers
        .get(CSRF_HEADER_NAME)
        .and_then(|val| val.to_str().ok())
        == Some("1")
}

fn is_https_request(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|val| val.to_str().ok())
        .is_some_and(|proto| proto.eq_ignore_ascii_case("https"))
}

fn unauthorized_json() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "unauthorized" })),
    )
        .into_response()
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
