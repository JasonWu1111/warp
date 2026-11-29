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
