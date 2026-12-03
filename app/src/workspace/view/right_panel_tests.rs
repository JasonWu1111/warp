use super::*;

#[test]
fn display_mode_defaults_to_overlay_and_toggles() {
    let mode = RightDrawerDisplayMode::default();
    assert_eq!(mode, RightDrawerDisplayMode::Overlay);
    assert_eq!(mode.toggled(), RightDrawerDisplayMode::Docked);
    assert_eq!(mode.toggled().toggled(), RightDrawerDisplayMode::Overlay);
}

#[test]
fn right_panel_mode_defaults_to_code_review() {
    assert_eq!(RightPanelMode::default(), RightPanelMode::CodeReview);
}

#[test]
fn is_http_or_https_url_filters_schemes() {
    assert!(is_http_or_https_url("https://github.com/warpdotdev/warp"));
    assert!(is_http_or_https_url("http://localhost:3000/dashboard"));
    assert!(!is_http_or_https_url("mailto:test@example.com"));
    assert!(!is_http_or_https_url("file:///tmp/test.txt"));
    assert!(!is_http_or_https_url("warp://settings"));
    assert!(!is_http_or_https_url("not a url"));
}

#[test]
#[cfg(feature = "local_fs")]
fn local_html_file_path_from_url_matches_only_local_html_files() {
    assert_eq!(
        local_html_file_path_from_url("file:///tmp/report.html"),
        Some(PathBuf::from("/tmp/report.html"))
    );
    assert_eq!(
        local_html_file_path_from_url("file:///tmp/page.HTM"),
        Some(PathBuf::from("/tmp/page.HTM"))
    );
    assert_eq!(
        local_html_file_path_from_url("file:///tmp/my%20report.html?tab=1#summary"),
        Some(PathBuf::from("/tmp/my report.html"))
    );
    assert_eq!(
        local_html_file_path_from_url("https://example.com/index.html"),
        None
    );
    assert_eq!(local_html_file_path_from_url("file:///tmp/readme.md"), None);
    assert_eq!(local_html_file_path_from_url("not a url"), None);
}

#[test]
#[cfg(feature = "local_fs")]
fn local_media_file_path_from_url_matches_only_local_media_files() {
    assert_eq!(
        local_media_file_path_from_url("file:///tmp/screenshot.png"),
        Some(PathBuf::from("/tmp/screenshot.png"))
    );
    assert_eq!(
        local_media_file_path_from_url("file:///tmp/my%20logo.SVG"),
        Some(PathBuf::from("/tmp/my logo.SVG"))
    );
    assert_eq!(
        local_media_file_path_from_url("file:///tmp/screen%20recording.mp4"),
        Some(PathBuf::from("/tmp/screen recording.mp4"))
    );
    assert_eq!(
        local_media_file_path_from_url("file:///tmp/demo.MOV"),
        Some(PathBuf::from("/tmp/demo.MOV"))
    );
    assert_eq!(
        local_media_file_path_from_url("https://example.com/photo.png"),
        None
    );
    assert_eq!(
        local_media_file_path_from_url("https://example.com/demo.mp4"),
        None
    );
    assert_eq!(
        local_media_file_path_from_url("file:///tmp/report.html"),
        None
    );
    assert_eq!(local_media_file_path_from_url("not a url"), None);
}

#[test]
#[cfg(feature = "local_fs")]
fn file_url_for_local_path_round_trips_special_characters() {
    let path = PathBuf::from("/tmp/dir with spaces/报告.html");
    let url = file_url_for_local_path(&path).expect("absolute local path should convert to URL");
    assert!(url.starts_with("file:///tmp/dir%20with%20spaces/"));
    assert_eq!(local_html_file_path_from_url(&url), Some(path));
}

#[test]
fn disambiguate_repo_names_prefixes_parent_only_on_collisions() {
    let repo_a = LocalOrRemotePath::Local(PathBuf::from("/ws/services/api"));
    let repo_b = LocalOrRemotePath::Local(PathBuf::from("/ws/legacy/api"));
    let repo_c = LocalOrRemotePath::Local(PathBuf::from("/ws/frontend"));
    let repos = vec![repo_a.clone(), repo_b.clone(), repo_c.clone()];
    let base_names = HashMap::from([
        (repo_a.clone(), "api".to_string()),
        (repo_b.clone(), "api".to_string()),
        (repo_c.clone(), "frontend".to_string()),
    ]);

    let result = disambiguate_repo_names(&repos, &base_names);
    assert_eq!(
        result.get(&repo_a).map(String::as_str),
        Some("services/api")
    );
    assert_eq!(result.get(&repo_b).map(String::as_str), Some("legacy/api"));
    assert_eq!(result.get(&repo_c).map(String::as_str), Some("frontend"));
}

#[test]
fn format_repo_dropdown_label_includes_line_or_file_stats() {
    assert_eq!(format_repo_dropdown_label("repo-a", None), "repo-a");
    assert_eq!(
        format_repo_dropdown_label(
            "repo-a",
            Some(&GitLineChanges {
                files_changed: 3,
                lines_added: 12,
                lines_removed: 4,
            })
        ),
        "repo-a (+12 -4)"
    );
    assert_eq!(
        format_repo_dropdown_label(
            "repo-b",
            Some(&GitLineChanges {
                files_changed: 1,
                lines_added: 0,
                lines_removed: 0,
            })
        ),
        "repo-b (1 file)"
    );
    assert_eq!(
        format_repo_dropdown_label(
            "repo-c",
            Some(&GitLineChanges {
                files_changed: 2,
                lines_added: 0,
                lines_removed: 0,
            })
        ),
        "repo-c (2 files)"
    );
}

#[test]
fn sort_repos_dirty_first_orders_by_change_size_and_preserves_ties() {
    let clean_first = LocalOrRemotePath::Local(PathBuf::from("/ws/clean-1"));
    let small_dirty = LocalOrRemotePath::Local(PathBuf::from("/ws/dirty-small"));
    let clean_second = LocalOrRemotePath::Local(PathBuf::from("/ws/clean-2"));
    let large_dirty = LocalOrRemotePath::Local(PathBuf::from("/ws/dirty-large"));
    let tie_dirty = LocalOrRemotePath::Local(PathBuf::from("/ws/dirty-tie"));

    let mut repos = vec![
        clean_first.clone(),
        small_dirty.clone(),
        clean_second.clone(),
        large_dirty.clone(),
        tie_dirty.clone(),
    ];
    let stats = HashMap::from([
        (
            small_dirty.clone(),
            GitLineChanges {
                files_changed: 1,
                lines_added: 3,
                lines_removed: 1,
            },
        ),
        (
            large_dirty.clone(),
            GitLineChanges {
                files_changed: 4,
                lines_added: 20,
                lines_removed: 10,
            },
        ),
        (
            tie_dirty.clone(),
            GitLineChanges {
                files_changed: 1,
                lines_added: 2,
                lines_removed: 2,
            },
        ),
    ]);

    sort_repos_dirty_first(&mut repos, &stats);
    assert_eq!(
        repos,
        vec![
            large_dirty,
            small_dirty,
            tie_dirty,
            clean_first,
            clean_second
        ]
    );
}

#[test]
fn format_multi_repo_diff_tooltip_lists_disambiguated_breakdown() {
    let repo_a = LocalOrRemotePath::Local(PathBuf::from("/ws/services/api"));
    let repo_b = LocalOrRemotePath::Local(PathBuf::from("/ws/legacy/api"));
    let repo_c = LocalOrRemotePath::Local(PathBuf::from("/ws/docs"));
    let entries = vec![
        RepoDiffEntry {
            repo_path: repo_a.clone(),
            changes: GitLineChanges {
                files_changed: 2,
                lines_added: 637,
                lines_removed: 0,
            },
        },
        RepoDiffEntry {
            repo_path: repo_b.clone(),
            changes: GitLineChanges {
                files_changed: 1,
                lines_added: 3,
                lines_removed: 1,
            },
        },
        RepoDiffEntry {
            repo_path: repo_c.clone(),
            changes: GitLineChanges {
                files_changed: 1,
                lines_added: 0,
                lines_removed: 0,
            },
        },
    ];
    let base_names = HashMap::from([
        (repo_a, "api".to_string()),
        (repo_b, "api".to_string()),
        (repo_c, "docs".to_string()),
    ]);

    let tooltip = format_multi_repo_diff_tooltip_with_names(&entries, &base_names, Some("⌘⇧G"));
    assert_eq!(
        tooltip,
        "Code review (3 repos · ⌘⇧G)\nservices/api: +637 -0\nlegacy/api: +3 -1\ndocs: 1 file"
    );
}

#[test]
#[cfg(feature = "local_fs")]
fn is_shell_command_running_distinguishes_idle_from_active_commands() {
    // Idle prompt or empty pre-bootstrap block should not trigger confirmation.
    assert!(!is_shell_command_running(false, false, false, ""));
    assert!(!is_shell_command_running(false, false, false, "ls -la"));
    assert!(!is_shell_command_running(false, false, true, "   "));

    // Active command, long-running command, or alt-screen TUI must trigger confirmation.
    assert!(is_shell_command_running(false, false, true, "sleep 30"));
    assert!(is_shell_command_running(false, true, false, ""));
    assert!(is_shell_command_running(true, false, false, ""));
}

#[test]
#[cfg(feature = "local_fs")]
fn format_shell_close_confirmation_message_handles_named_and_unnamed_commands() {
    assert_eq!(
        format_shell_close_confirmation_message(Some("pnpm dev")),
        "\"pnpm dev\" is currently running in this shell. Closing it will terminate the running process."
    );
    assert_eq!(
        format_shell_close_confirmation_message(Some("   ")),
        "A command is currently running in this shell. Closing it will terminate the running process."
    );
    assert_eq!(
        format_shell_close_confirmation_message(None),
        "A command is currently running in this shell. Closing it will terminate the running process."
    );
}
