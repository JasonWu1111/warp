use std::collections::HashSet;

use super::{FeatureFlag, RELEASE_FLAGS, apply_local_only_feature_policy};

#[test]
fn local_only_policy_disables_cloud_ai_and_updater_flags_and_keeps_local_terminal_flags() {
    let mut flags: HashSet<FeatureFlag> = RELEASE_FLAGS.iter().copied().collect();
    flags.extend([
        FeatureFlag::AgentMode,
        FeatureFlag::McpServer,
        FeatureFlag::FileBasedMcp,
        FeatureFlag::FullSourceCodeEmbedding,
        FeatureFlag::ViewingSharedSessions,
        FeatureFlag::CreatingSharedSessions,
        FeatureFlag::ForceLogin,
        FeatureFlag::AgentOnboarding,
        FeatureFlag::OzLaunchModal,
        FeatureFlag::AvatarInTabBar,
        FeatureFlag::AgentManagementView,
        FeatureFlag::AgentViewConversationListView,
        FeatureFlag::Ligatures,
        FeatureFlag::SettingsFile,
        FeatureFlag::KittyKeyboardProtocol,
        FeatureFlag::OscHyperlinks,
        FeatureFlag::HOANotifications,
        FeatureFlag::CLIAgentRichInput,
    ]);

    apply_local_only_feature_policy(&mut flags);

    assert!(flags.contains(&FeatureFlag::SkipFirebaseAnonymousUser));
    assert!(flags.contains(&FeatureFlag::Ligatures));
    assert!(flags.contains(&FeatureFlag::SettingsFile));
    assert!(flags.contains(&FeatureFlag::KittyKeyboardProtocol));
    assert!(flags.contains(&FeatureFlag::OscHyperlinks));
    assert!(flags.contains(&FeatureFlag::HOANotifications));
    assert!(flags.contains(&FeatureFlag::CLIAgentRichInput));

    for disabled in [
        FeatureFlag::Autoupdate,
        FeatureFlag::Changelog,
        FeatureFlag::CrashReporting,
        FeatureFlag::AgentMode,
        FeatureFlag::McpServer,
        FeatureFlag::FileBasedMcp,
        FeatureFlag::FullSourceCodeEmbedding,
        FeatureFlag::ViewingSharedSessions,
        FeatureFlag::CreatingSharedSessions,
        FeatureFlag::ForceLogin,
        FeatureFlag::AgentOnboarding,
        FeatureFlag::OzLaunchModal,
        FeatureFlag::AvatarInTabBar,
        FeatureFlag::AgentManagementView,
        FeatureFlag::AgentViewConversationListView,
    ] {
        assert!(
            !flags.contains(&disabled),
            "expected {disabled:?} to be disabled in local-only mode"
        );
    }
}
