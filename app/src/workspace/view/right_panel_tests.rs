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
