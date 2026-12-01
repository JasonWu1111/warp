use super::{
    ACTIVE_SYNC_INTERVAL, CloudRelayConfig, FAST_FOLLOWUP_DELAY, IDLE_SYNC_INTERVAL,
    RelayCommandAction, RelayPendingCommandDto, SyncTracker, parse_command_action,
    select_target_pane_id,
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
fn sync_tracker_deduplicates_unchanged_panes_and_snapshots() {
    let mut tracker = SyncTracker::new();
    let panes = vec![sample_pane("p1", true)];

    assert!(tracker.should_fetch_snapshot());
    let (panes_hash, panes_unchanged) = tracker.evaluate_panes(&panes);
    let (snap_hash, snap_unchanged) = tracker.evaluate_snapshot(Some(("p1", "hello")));
    assert!(!panes_unchanged);
    assert!(!snap_unchanged);

    let delay = tracker.on_sync_success(panes_hash, snap_hash, "p1", snap_unchanged, true);
    assert_eq!(delay, ACTIVE_SYNC_INTERVAL);
    assert_eq!(tracker.snapshot_version, 1);

    let (panes_hash_2, panes_unchanged_2) = tracker.evaluate_panes(&panes);
    let (snap_hash_2, snap_unchanged_2) = tracker.evaluate_snapshot(Some(("p1", "hello")));
    assert!(panes_unchanged_2);
    assert!(snap_unchanged_2);
    assert_eq!(tracker.next_snapshot_version(snap_unchanged_2), 1);

    let delay_2 = tracker.on_sync_success(panes_hash_2, snap_hash_2, "p1", snap_unchanged_2, true);
    assert_eq!(delay_2, ACTIVE_SYNC_INTERVAL);
    assert_eq!(tracker.snapshot_version, 1);

    let (snap_hash_3, snap_unchanged_3) = tracker.evaluate_snapshot(Some(("p1", "hello world")));
    assert!(!snap_unchanged_3);
    tracker.on_sync_success(panes_hash_2, snap_hash_3, "p1", snap_unchanged_3, true);
    assert_eq!(tracker.snapshot_version, 2);
}

#[test]
fn sync_tracker_backs_off_when_idle_and_wakes_immediately_on_viewer() {
    let mut tracker = SyncTracker::new();
    let panes = vec![sample_pane("p1", true)];

    let (panes_hash, _) = tracker.evaluate_panes(&panes);
    let (snap_hash, snap_unchanged) = tracker.evaluate_snapshot(Some(("p1", "initial")));
    let idle_delay = tracker.on_sync_success(panes_hash, snap_hash, "p1", snap_unchanged, false);
    assert_eq!(idle_delay, IDLE_SYNC_INTERVAL);
    assert!(!tracker.should_fetch_snapshot());

    let (idle_snap_hash, idle_snap_unchanged) = tracker.evaluate_snapshot(None);
    assert!(idle_snap_hash.is_none());
    assert!(idle_snap_unchanged);

    // Phone opens the page: server reports has_active_viewer = true.
    let wake_delay =
        tracker.on_sync_success(panes_hash, idle_snap_hash, "", idle_snap_unchanged, true);
    assert_eq!(wake_delay, FAST_FOLLOWUP_DELAY);
    assert!(tracker.should_fetch_snapshot());

    // After waking up, the snapshot must be sent fresh even if text matches pre-idle screen.
    let (_, post_wake_unchanged) = tracker.evaluate_snapshot(Some(("p1", "initial")));
    assert!(!post_wake_unchanged);
}
