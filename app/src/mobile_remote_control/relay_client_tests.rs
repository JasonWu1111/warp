use std::collections::VecDeque;

use super::{
    CloudRelayConfig, MAX_SEEN_COMMAND_IDS, PushedSnapshot, RelayCommandAction,
    RelayPendingCommandDto, SyncTracker, compute_tail_patch, parse_command_action,
    record_command_id, select_target_pane_id,
};
use crate::mobile_remote_control::bridge::{RemoteInputPayload, RemotePaneInfo, TerminalInputMode};

fn sample_pane(id: &str, is_active: bool) -> RemotePaneInfo {
    RemotePaneInfo {
        pane_id: id.to_owned(),
        window_index: 0,
        tab_index: 0,
        pane_index: 0,
        title: id.to_owned(),
        cwd: None,
        git_branch: None,
        is_active,
        cols: 120,
        rows: 40,
        is_alt_screen: false,
        mode: TerminalInputMode::ShellPrompt,
        cli_agent: None,
    }
}

fn apply_js_utf16_patch(prev: &str, keep_prefix_utf16: usize, tail: &str) -> String {
    let mut utf16: Vec<u16> = prev.encode_utf16().take(keep_prefix_utf16).collect();
    utf16.extend(tail.encode_utf16());
    String::from_utf16(&utf16).expect("patch must land on valid UTF-16 boundary")
}

#[test]
fn relay_config_normalizes_url_and_masks_key() {
    let cfg = CloudRelayConfig {
        relay_url: "https://relay.example.com/app/demo_app/ ".to_owned(),
        api_key: "secret_token_abcd".to_owned(),
    };
    assert_eq!(
        cfg.sync_endpoint_url(),
        "https://relay.example.com/app/demo_app/openapi/relay/sync"
    );
    assert_eq!(
        cfg.poll_endpoint_url(),
        "https://relay.example.com/app/demo_app/openapi/relay/poll"
    );
    assert_eq!(cfg.key_preview(), "****abcd");
}

#[test]
fn target_pane_selection_prefers_desired_then_active_then_first() {
    let panes = vec![sample_pane("p1", false), sample_pane("p2", true)];
    assert_eq!(select_target_pane_id("p1", &panes), "p1");
    assert_eq!(select_target_pane_id("stale", &panes), "p2");
    assert_eq!(select_target_pane_id("", &panes), "p2");

    let inactive_only = vec![sample_pane("p1", false)];
    assert_eq!(select_target_pane_id("", &inactive_only), "p1");
    assert_eq!(select_target_pane_id("", &[]), "");
}

#[test]
fn command_action_parser_handles_command_raw_new_tab_and_unknown() {
    let cmd = RelayPendingCommandDto {
        id: 1,
        pane_id: "p1".to_owned(),
        kind: "command".to_owned(),
        payload: "git status".to_owned(),
    };
    assert!(matches!(
        parse_command_action(&cmd),
        Some(RelayCommandAction::Input(RemoteInputPayload::Command { text })) if text == "git status"
    ));

    let raw = RelayPendingCommandDto {
        id: 2,
        pane_id: "p1".to_owned(),
        kind: "raw".to_owned(),
        payload: "\u{0003}".to_owned(),
    };
    assert!(matches!(
        parse_command_action(&raw),
        Some(RelayCommandAction::Input(RemoteInputPayload::Raw { data })) if data == "\u{0003}"
    ));

    let new_tab = RelayPendingCommandDto {
        id: 3,
        pane_id: "p1".to_owned(),
        kind: "new_tab".to_owned(),
        payload: String::new(),
    };
    assert!(matches!(
        parse_command_action(&new_tab),
        Some(RelayCommandAction::NewTab)
    ));

    let unknown = RelayPendingCommandDto {
        id: 4,
        pane_id: "p1".to_owned(),
        kind: "other".to_owned(),
        payload: "x".to_owned(),
    };
    assert!(parse_command_action(&unknown).is_none());
}

#[test]
fn tail_patch_uses_exact_utf16_prefix_with_cjk_and_emoji() {
    let prefix = format!("{}中文输出🚀✨结束\r\n", "line_output_".repeat(12));
    let prev = format!("{prefix}old tail");
    let next = format!("{prefix}new tail\r\n");

    let patch = compute_tail_patch(&prev, &next, 7).expect("should produce tail patch");
    assert_eq!(patch.base_version, 7);
    assert_eq!(patch.keep_prefix_len, prefix.encode_utf16().count());
    assert_eq!(patch.tail_ansi, "new tail\r\n");
    assert_eq!(
        apply_js_utf16_patch(&prev, patch.keep_prefix_len, patch.tail_ansi),
        next
    );

    assert!(compute_tail_patch(&prev, &next, 0).is_none());
    assert!(compute_tail_patch(&prev, &prev, 7).is_none());
    assert!(compute_tail_patch(&prev, "completely cleared screen", 7).is_none());
}

#[test]
fn sync_tracker_deduplicates_patches_and_recovers_on_need_full_snapshot() {
    let mut tracker = SyncTracker::new();
    let panes = vec![sample_pane("p1", true)];
    let base_screen = format!("{}initial line\r\n", "terminal_history_".repeat(12));
    let next_screen = format!("{base_screen}appended line\r\n");

    assert!(tracker.should_fetch_snapshot());
    let (panes_hash, panes_unchanged) = tracker.evaluate_panes(&panes);
    let (snap_hash, snap_unchanged) = tracker.evaluate_snapshot(Some(("p1", &base_screen)));
    assert!(!panes_unchanged);
    assert!(!snap_unchanged);
    assert!(tracker.build_snapshot_patch("p1", &base_screen).is_none());

    tracker.on_push_success(
        panes_hash,
        snap_hash.map(|hash| PushedSnapshot {
            hash,
            pane_id: "p1",
            ansi: &base_screen,
        }),
        Some(10),
        false,
    );
    assert_eq!(tracker.snapshot_version, 10);

    let (_, panes_unchanged_2) = tracker.evaluate_panes(&panes);
    let (_, snap_unchanged_2) = tracker.evaluate_snapshot(Some(("p1", &base_screen)));
    assert!(panes_unchanged_2);
    assert!(snap_unchanged_2);

    let (snap_hash_3, snap_unchanged_3) = tracker.evaluate_snapshot(Some(("p1", &next_screen)));
    assert!(!snap_unchanged_3);
    let patch = tracker
        .build_snapshot_patch("p1", &next_screen)
        .expect("should build incremental tail patch");
    assert_eq!(patch.base_version, 10);
    assert_eq!(patch.tail_ansi, "appended line\r\n");

    tracker.on_push_success(
        panes_hash,
        snap_hash_3.map(|hash| PushedSnapshot {
            hash,
            pane_id: "p1",
            ansi: &next_screen,
        }),
        Some(11),
        false,
    );
    assert_eq!(tracker.snapshot_version, 11);

    // Server signals mismatch -> tracker invalidates so next push sends full snapshot.
    tracker.on_push_success(
        panes_hash,
        snap_hash_3.map(|hash| PushedSnapshot {
            hash,
            pane_id: "p1",
            ansi: &next_screen,
        }),
        Some(11),
        true,
    );
    assert!(tracker.build_snapshot_patch("p1", &next_screen).is_none());
    let (_, after_invalidation_unchanged) = tracker.evaluate_snapshot(Some(("p1", &next_screen)));
    assert!(!after_invalidation_unchanged);
}

#[test]
fn sync_tracker_standby_and_wake_forces_fresh_snapshot() {
    let mut tracker = SyncTracker::new();
    let panes = vec![sample_pane("p1", true)];

    let (panes_hash, _) = tracker.evaluate_panes(&panes);
    let (snap_hash, _) = tracker.evaluate_snapshot(Some(("p1", "initial")));
    tracker.on_push_success(
        panes_hash,
        snap_hash.map(|hash| PushedSnapshot {
            hash,
            pane_id: "p1",
            ansi: "initial",
        }),
        Some(1),
        false,
    );

    assert!(!tracker.set_active_viewer(false));
    assert!(!tracker.should_fetch_snapshot());

    let (idle_snap_hash, idle_snap_unchanged) = tracker.evaluate_snapshot(None);
    assert!(idle_snap_hash.is_none());
    assert!(idle_snap_unchanged);

    // Phone opens the page: server reports has_active_viewer = true.
    assert!(tracker.set_active_viewer(true));
    assert!(tracker.should_fetch_snapshot());

    // After waking up, the snapshot must be sent fresh even if text matches pre-idle screen.
    let (_, post_wake_unchanged) = tracker.evaluate_snapshot(Some(("p1", "initial")));
    assert!(!post_wake_unchanged);
}

#[test]
fn command_id_dedup_prevents_reexecution_and_bounds_memory() {
    let mut seen = VecDeque::new();
    assert!(record_command_id(&mut seen, 1));
    assert!(!record_command_id(&mut seen, 1));

    for id in 2..=(MAX_SEEN_COMMAND_IDS as i64 + 10) {
        assert!(record_command_id(&mut seen, id));
    }
    assert_eq!(seen.len(), MAX_SEEN_COMMAND_IDS);
    // Earliest ID was evicted once ring filled.
    assert!(record_command_id(&mut seen, 1));
}
