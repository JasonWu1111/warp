use chrono::Utc;
use tempfile::tempdir;

use super::*;
use crate::cli_agent_recovery::types::RecoverableAgent;

fn sample_session(pane_uuid: &str, owner_pid: u32, session_id: &str) -> InterruptedAgentSession {
    let now = Utc::now().timestamp();
    InterruptedAgentSession {
        pane_uuid_hex: pane_uuid.to_owned(),
        owner_warp_pid: owner_pid,
        agent: RecoverableAgent::Claude,
        session_id: Some(session_id.to_owned()),
        resume_command: format!("claude --resume {session_id}"),
        cwd: Some("/tmp/proj".to_owned()),
        summary: None,
        started_at_secs: now - 30,
        updated_at_secs: now,
    }
}

#[test]
fn store_preserves_other_live_instance_and_recovers_dead_instance() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("interrupted_agent_sessions.json");

    // Process 100 writes a live session, then dies.
    let mut p100 = BTreeMap::new();
    p100.insert(
        "pane-dead".to_owned(),
        sample_session("pane-dead", 100, "s-dead"),
    );
    sync_process_sessions(&path, 100, &p100, &[], |_| true).unwrap();

    // Process 200 (still alive, e.g. WarpX Dev) writes its own live session.
    let mut p200 = BTreeMap::new();
    p200.insert(
        "pane-other".to_owned(),
        sample_session("pane-other", 200, "s-other"),
    );
    sync_process_sessions(&path, 200, &p200, &[], |pid| pid == 200).unwrap();

    // New process 300 starts up: only pid 100 is dead -> only pane-dead should be recovered.
    let recovered = load_interrupted_sessions(&path, 300, |pid| pid == 200 || pid == 300);
    assert_eq!(recovered.len(), 1);
    assert!(recovered.contains_key("pane-dead"));
    assert!(!recovered.contains_key("pane-other"));

    // Consuming pane-dead removes it without disturbing pane-other.
    remove_consumed_session(&path, "pane-dead").unwrap();
    let remaining = load_interrupted_sessions(&path, 300, |_| false);
    assert!(remaining.contains_key("pane-other"));
    assert!(!remaining.contains_key("pane-dead"));
}
