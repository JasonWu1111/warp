use super::*;

#[test]
fn formats_resume_commands_for_all_four_agents() {
    assert_eq!(
        RecoverableAgent::Claude.resume_command(Some("abc-123")),
        "claude --resume abc-123"
    );
    assert_eq!(
        RecoverableAgent::Claude.resume_command(None),
        "claude --continue"
    );
    assert_eq!(
        RecoverableAgent::Antigravity.resume_command(Some("conv-9")),
        "agy --resume conv-9"
    );
    assert_eq!(
        RecoverableAgent::Antigravity.resume_command(None),
        "agy --continue"
    );
    assert_eq!(
        RecoverableAgent::Codex.resume_command(Some("01a2-thread")),
        "codex resume 01a2-thread"
    );
    assert_eq!(
        RecoverableAgent::Codex.resume_command(None),
        "codex resume --last"
    );
    assert_eq!(
        RecoverableAgent::Trae.resume_command(Some("01a2-trae")),
        "traecli resume 01a2-trae"
    );
    assert_eq!(
        RecoverableAgent::Trae.resume_command(None),
        "traecli resume --last"
    );
}

#[test]
fn extracts_session_id_from_launch_commands() {
    assert_eq!(
        RecoverableAgent::Claude
            .extract_session_id_from_command("claude --resume 61fafb9a-41f4-410f-975e-737579db88f7")
            .as_deref(),
        Some("61fafb9a-41f4-410f-975e-737579db88f7")
    );
    assert_eq!(
        RecoverableAgent::Antigravity
            .extract_session_id_from_command("agy -r 0a1d62d9-ffdc-4754-a5d7-dae37e059a6e")
            .as_deref(),
        Some("0a1d62d9-ffdc-4754-a5d7-dae37e059a6e")
    );
    assert_eq!(
        RecoverableAgent::Codex
            .extract_session_id_from_command("codex resume 01a21fe2-40f2-78f0-9798-ee63ca5a2c6b")
            .as_deref(),
        Some("01a21fe2-40f2-78f0-9798-ee63ca5a2c6b")
    );
    assert_eq!(
        RecoverableAgent::Codex.extract_session_id_from_command("codex resume --last"),
        None
    );
    assert_eq!(
        RecoverableAgent::Trae
            .extract_session_id_from_command("traecli resume 01a22cd4-dfd2-76b0-b448-55fe04b89875")
            .as_deref(),
        Some("01a22cd4-dfd2-76b0-b448-55fe04b89875")
    );
}

#[test]
fn recovery_block_is_completed_and_contains_resume_command() {
    let session = InterruptedAgentSession {
        pane_uuid_hex: "deadbeef".to_owned(),
        owner_warp_pid: 1234,
        agent: RecoverableAgent::Claude,
        session_id: Some("sess-42".to_owned()),
        resume_command: "claude --resume sess-42".to_owned(),
        cwd: Some("/tmp/repo".to_owned()),
        summary: Some("Fix token usage".to_owned()),
        started_at_secs: 1_796_119_200,
        updated_at_secs: 1_796_119_260,
    };

    let SerializedBlockListItem::Command { block } = build_recovery_serialized_block(&session);
    assert_eq!(block.stylized_command, b"claude --resume sess-42");
    assert!(block.start_ts.is_some());
    assert!(block.completed_ts.is_some());
    assert!(block.did_execute);
    assert_eq!(block.pwd.as_deref(), Some("/tmp/repo"));
    let output = String::from_utf8(block.stylized_output).unwrap();
    assert!(output.contains("Claude Code"));
    assert!(output.contains("sess-42"));
}
