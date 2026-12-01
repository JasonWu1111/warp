use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::{BoxFuture, CSRF_HEADER_NAME, RemoteControlBackend, RemoteServerState, build_router};
use crate::mobile_remote_control::auth::RemoteAuthStore;
use crate::mobile_remote_control::bridge::{
    BridgeError, RemoteInputPayload, RemotePaneInfo, RemoteTerminalSnapshot, SnapshotSubscription,
    TerminalInputMode,
};

struct MockBackend {
    panes: Mutex<Vec<RemotePaneInfo>>,
    received_inputs: Mutex<Vec<(String, String)>>,
    created_tab_refs: Mutex<Vec<Option<String>>>,
    pty_tx: async_broadcast::Sender<Arc<Vec<u8>>>,
    pty_rx: async_broadcast::InactiveReceiver<Arc<Vec<u8>>>,
}

impl MockBackend {
    fn new() -> Self {
        let (pty_tx, pty_rx) = async_broadcast::broadcast(32);
        Self {
            panes: Mutex::new(vec![RemotePaneInfo {
                pane_id: "pane-1".to_owned(),
                window_index: 0,
                tab_index: 0,
                pane_index: 0,
                title: "zsh".to_owned(),
                cwd: Some("~/Projects/warp".to_owned()),
                git_branch: Some("my-warp-lite".to_owned()),
                is_active: true,
                cols: 120,
                rows: 40,
                is_alt_screen: false,
                mode: TerminalInputMode::ShellPrompt,
                cli_agent: None,
            }]),
            received_inputs: Mutex::new(Vec::new()),
            created_tab_refs: Mutex::new(Vec::new()),
            pty_tx,
            pty_rx: pty_rx.deactivate(),
        }
    }
}

impl RemoteControlBackend for MockBackend {
    fn list_panes(&self) -> BoxFuture<'_, Result<Vec<RemotePaneInfo>, BridgeError>> {
        let panes = self.panes.lock().unwrap().clone();
        Box::pin(async move { Ok(panes) })
    }

    fn snapshot_and_subscribe(
        &self,
        pane_id: String,
    ) -> BoxFuture<'_, Result<SnapshotSubscription, BridgeError>> {
        let pane = self
            .panes
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.pane_id == pane_id)
            .cloned();
        let rx = self.pty_rx.clone().activate();
        Box::pin(async move {
            let pane = pane.ok_or(BridgeError::PaneNotFound)?;
            Ok((
                RemoteTerminalSnapshot {
                    pane,
                    ansi: "hello world\r\n".to_owned(),
                },
                Some(rx),
            ))
        })
    }

    fn snapshot_only(
        &self,
        pane_id: String,
    ) -> BoxFuture<'_, Result<RemoteTerminalSnapshot, BridgeError>> {
        let pane = self
            .panes
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.pane_id == pane_id)
            .cloned();
        Box::pin(async move {
            let pane = pane.ok_or(BridgeError::PaneNotFound)?;
            Ok(RemoteTerminalSnapshot {
                pane,
                ansi: "hello world\r\n".to_owned(),
            })
        })
    }

    fn send_input(
        &self,
        pane_id: String,
        payload: RemoteInputPayload,
    ) -> BoxFuture<'_, Result<(), BridgeError>> {
        let text = match payload {
            RemoteInputPayload::Raw { data } => format!("raw:{data}"),
            RemoteInputPayload::Command { text } => format!("cmd:{text}"),
        };
        let exists = self
            .panes
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.pane_id == pane_id);
        if exists {
            self.received_inputs.lock().unwrap().push((pane_id, text));
        }
        Box::pin(async move {
            if exists {
                Ok(())
            } else {
                Err(BridgeError::PaneNotFound)
            }
        })
    }

    fn create_new_tab(
        &self,
        reference_pane_id: Option<String>,
    ) -> BoxFuture<'_, Result<RemotePaneInfo, BridgeError>> {
        self.created_tab_refs
            .lock()
            .unwrap()
            .push(reference_pane_id);
        let mut panes = self.panes.lock().unwrap();
        let next_idx = panes.len();
        let pane = RemotePaneInfo {
            pane_id: format!("pane-{}", next_idx + 1),
            window_index: 0,
            tab_index: next_idx,
            pane_index: 0,
            title: "zsh".to_owned(),
            cwd: Some("~/Projects/warp".to_owned()),
            git_branch: None,
            is_active: true,
            cols: 120,
            rows: 40,
            is_alt_screen: false,
            mode: TerminalInputMode::ShellPrompt,
            cli_agent: None,
        };
        panes.push(pane.clone());
        Box::pin(async move { Ok(pane) })
    }

    fn notify_client_count_changed(&self) {}
}

async fn spawn_test_server(read_only: bool) -> (u16, RemoteServerState, Arc<MockBackend>) {
    let backend = Arc::new(MockBackend::new());
    let state = RemoteServerState {
        auth: Arc::new(RemoteAuthStore::new()),
        read_only: Arc::new(AtomicBool::new(read_only)),
        active_clients: Arc::new(AtomicUsize::new(0)),
        backend: backend.clone(),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = build_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (port, state, backend)
}

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut req =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).await.unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    (status, head.to_owned(), resp_body.to_owned())
}

#[tokio::test]
async fn unauthenticated_requests_are_rejected_and_pair_cookie_grants_access() {
    let (port, state, backend) = spawn_test_server(false).await;
    let pair_token = state.auth.current_pair_token();

    let (status, _, _) = send_http(port, "GET", "/api/panes", &[], "").await;
    assert_eq!(status, 401);

    let (status, headers, _) =
        send_http(port, "GET", &format!("/pair?token={pair_token}"), &[], "").await;
    assert_eq!(status, 303);
    let set_cookie_line = headers
        .lines()
        .find(|line| line.to_ascii_lowercase().starts_with("set-cookie:"))
        .expect("pair response should set session cookie");
    let cookie_pair = set_cookie_line
        .split_once(':')
        .unwrap()
        .1
        .trim()
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    let (status, _, body) =
        send_http(port, "GET", "/api/panes", &[("Cookie", &cookie_pair)], "").await;
    assert_eq!(status, 200);
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["panes"][0]["pane_id"], "pane-1");

    // Missing CSRF header must be rejected.
    let (status, _, _) = send_http(
        port,
        "POST",
        "/api/panes/pane-1/input",
        &[
            ("Cookie", &cookie_pair),
            ("Content-Type", "application/json"),
        ],
        r#"{"kind":"command","text":"ls"}"#,
    )
    .await;
    assert_eq!(status, 403);

    // Valid CSRF header succeeds and reaches backend.
    let (status, _, _) = send_http(
        port,
        "POST",
        "/api/panes/pane-1/input",
        &[
            ("Cookie", &cookie_pair),
            (CSRF_HEADER_NAME, "1"),
            ("Content-Type", "application/json"),
        ],
        r#"{"kind":"command","text":"ls -la"}"#,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        backend.received_inputs.lock().unwrap().as_slice(),
        &[("pane-1".to_owned(), "cmd:ls -la".to_owned())]
    );
}

#[tokio::test]
async fn read_only_mode_blocks_input_and_tab_creation_requests() {
    let (port, state, _) = spawn_test_server(true).await;
    let session = state
        .auth
        .consume_pair_token(&state.auth.current_pair_token())
        .unwrap();
    let cookie = format!("warpx_rc_session={session}");

    let (status, _, _) = send_http(
        port,
        "POST",
        "/api/panes/pane-1/input",
        &[
            ("Cookie", &cookie),
            (CSRF_HEADER_NAME, "1"),
            ("Content-Type", "application/json"),
        ],
        r#"{"kind":"raw","data":"\u0003"}"#,
    )
    .await;
    assert_eq!(status, 403);

    let (status, _, _) = send_http(
        port,
        "POST",
        "/api/tabs",
        &[
            ("Cookie", &cookie),
            (CSRF_HEADER_NAME, "1"),
            ("Content-Type", "application/json"),
        ],
        r#"{"reference_pane_id":"pane-1"}"#,
    )
    .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn create_tab_endpoint_enforces_csrf_and_returns_new_pane() {
    let (port, state, backend) = spawn_test_server(false).await;
    let session = state
        .auth
        .consume_pair_token(&state.auth.current_pair_token())
        .unwrap();
    let cookie = format!("warpx_rc_session={session}");

    let (status, _, _) = send_http(
        port,
        "POST",
        "/api/tabs",
        &[("Cookie", &cookie), ("Content-Type", "application/json")],
        r#"{"reference_pane_id":"pane-1"}"#,
    )
    .await;
    assert_eq!(status, 403);

    let (status, _, body) = send_http(
        port,
        "POST",
        "/api/tabs",
        &[
            ("Cookie", &cookie),
            (CSRF_HEADER_NAME, "1"),
            ("Content-Type", "application/json"),
        ],
        r#"{"reference_pane_id":"pane-1"}"#,
    )
    .await;
    assert_eq!(status, 200);
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["pane"]["pane_id"], "pane-2");
    assert_eq!(
        backend.created_tab_refs.lock().unwrap().as_slice(),
        &[Some("pane-1".to_owned())]
    );
}

#[tokio::test]
async fn sse_stream_emits_snapshot_live_pty_and_closes_on_revocation() {
    let (port, state, backend) = spawn_test_server(false).await;
    let session = state
        .auth
        .consume_pair_token(&state.auth.current_pair_token())
        .unwrap();
    let cookie = format!("warpx_rc_session={session}");

    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let req = format!(
        "GET /api/panes/pane-1/stream HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: {cookie}\r\nAccept: text/event-stream\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.unwrap();

    let mut acc = String::new();
    async fn read_until(target: &str, acc: &mut String, stream: &mut TcpStream) {
        let mut buf = [0u8; 4096];
        tokio::time::timeout(Duration::from_secs(3), async {
            while !acc.contains(target) {
                let n = stream.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                acc.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        })
        .await
        .unwrap();
    }

    read_until("event: snapshot", &mut acc, &mut stream).await;
    assert!(acc.contains("hello world"));

    backend
        .pty_tx
        .broadcast(Arc::new(b"live-chunk".to_vec()))
        .await
        .unwrap();
    read_until("event: pty", &mut acc, &mut stream).await;
    assert!(acc.contains("bGl2ZS1jaHVuaw=="));

    state.auth.revoke_all();
    read_until("event: revoked", &mut acc, &mut stream).await;
}
