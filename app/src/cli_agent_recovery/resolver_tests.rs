use std::fs;

use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use tempfile::TempDir;

use super::*;

#[test]
fn finds_claude_session_id_by_descendant_pid() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("42100.json"),
        r#"{"pid":42100,"sessionId":"61fafb9a-7487-4361-b03e-2cf2d350ab98","cwd":"/tmp/proj","startedAt":1700000000000}"#,
    )
    .unwrap();

    let found = find_claude_session_id_by_pids(dir.path(), &[42000, 42100]);
    assert_eq!(
        found.as_deref(),
        Some("61fafb9a-7487-4361-b03e-2cf2d350ab98")
    );
}

#[test]
fn finds_latest_alive_claude_session_id_by_cwd() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("100.json"),
        r#"{"pid":100,"sessionId":"old-session","cwd":"/tmp/proj/","startedAt":1000}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("200.json"),
        r#"{"pid":200,"sessionId":"new-alive-session","cwd":"/tmp/proj","startedAt":2000}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("300.json"),
        r#"{"pid":300,"sessionId":"newer-dead-session","cwd":"/tmp/proj","startedAt":3000}"#,
    )
    .unwrap();

    let found = find_claude_session_id_by_cwd(dir.path(), "/tmp/proj", |pid| pid != 300);
    assert_eq!(found.as_deref(), Some("new-alive-session"));
}

#[test]
fn finds_trae_thread_id_by_lock_owner_pid() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path()
            .join("01a22f5d-5152-415d-a31d-8d87a8c50321.owner.json"),
        r#"{"pid":56723,"started_at":1776000000}"#,
    )
    .unwrap();

    let found = find_trae_session_id_by_pids(dir.path(), &[11111, 56723]);
    assert_eq!(
        found.as_deref(),
        Some("01a22f5d-5152-415d-a31d-8d87a8c50321")
    );
    assert_eq!(find_trae_session_id_by_pids(dir.path(), &[99999]), None);
}

#[test]
fn extracts_agy_conversation_id_from_open_paths() {
    assert_eq!(
        extract_agy_session_id_from_path(
            "/Users/me/.gemini/antigravity-cli/presence/0a1d62d9-ffdc-4754-a5d7-dae37e059a6e.lock"
        )
        .as_deref(),
        Some("0a1d62d9-ffdc-4754-a5d7-dae37e059a6e")
    );
    assert_eq!(
        extract_agy_session_id_from_path(
            "/Users/me/.gemini/antigravity-cli/conversations/0a1d62d9-ffdc-4754-a5d7-dae37e059a6e.db"
        )
        .as_deref(),
        Some("0a1d62d9-ffdc-4754-a5d7-dae37e059a6e")
    );
    assert_eq!(
        extract_agy_session_id_from_path("/Users/me/.gemini/antigravity-cli/other/foo.lock"),
        None
    );
}

#[test]
fn extracts_codex_thread_uuid_from_rollout_path() {
    assert_eq!(
        extract_codex_session_id_from_path(
            "/Users/me/.codex/sessions/2026/04/20/rollout-2026-04-20T12-34-56-019d8f4b-1a2b-7c3d-8e4f-5a6b7c8d9e0f.jsonl"
        )
        .as_deref(),
        Some("019d8f4b-1a2b-7c3d-8e4f-5a6b7c8d9e0f")
    );
    assert_eq!(
        extract_codex_session_id_from_path("/Users/me/.codex/sessions/not-a-rollout.jsonl"),
        None
    );
}

#[test]
fn finds_recent_sqlite_thread_id_by_cwd_and_ignores_stale() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("state_5.sqlite");
    let mut conn = SqliteConnection::establish(db_path.to_str().unwrap()).unwrap();
    conn.batch_execute(
        "CREATE TABLE threads (id TEXT PRIMARY KEY, cwd TEXT, updated_at INTEGER);
         INSERT INTO threads VALUES ('019d8f4b-1a2b-7c3d-8e4f-5a6b7c8d9e0f', '/Users/me/warp', 1700000500);
         INSERT INTO threads VALUES ('019d8f4b-0000-7c3d-8e4f-5a6b7c8d9e0f', '/Users/me/warp', 1700000000);",
    )
    .unwrap();

    assert_eq!(
        find_sqlite_thread_id_by_cwd(&db_path, "/Users/me/warp/", 1700000600, 600).as_deref(),
        Some("019d8f4b-1a2b-7c3d-8e4f-5a6b7c8d9e0f")
    );
    assert_eq!(
        find_sqlite_thread_id_by_cwd(&db_path, "/Users/me/warp", 1700005000, 600),
        None
    );
}

#[test]
fn resolve_session_id_prefers_hook_then_command() {
    let req = ResolveSessionRequest {
        agent: RecoverableAgent::Claude,
        hook_session_id: Some("hook-id-1234".to_owned()),
        running_command: Some("claude --resume cmd-id-9999".to_owned()),
        shell_pid: None,
        cwd: None,
    };
    assert_eq!(resolve_session_id(&req).as_deref(), Some("hook-id-1234"));

    let req_cmd_only = ResolveSessionRequest {
        hook_session_id: None,
        ..req
    };
    assert_eq!(
        resolve_session_id(&req_cmd_only).as_deref(),
        Some("cmd-id-9999")
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_open_vnode_paths_finds_open_file_of_current_process() {
    let dir = TempDir::new().unwrap();
    let marker = dir.path().join("warpx-vnode-probe.lock");
    let _file = fs::File::create(&marker).unwrap();
    let canonical = fs::canonicalize(&marker).unwrap();
    let canonical_str = canonical.to_string_lossy();

    let paths = open_vnode_paths(std::process::id());
    assert!(
        paths
            .iter()
            .any(|p| p.as_str() == canonical_str.as_ref() as &str),
        "expected open_vnode_paths to contain {canonical_str}, got {} paths",
        paths.len()
    );
}
