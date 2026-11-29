# Changelog

All notable personal customizations and releases of **WarpX** (on branch `my-warp-lite`) are documented in this file.

## [0.1.0] - 2026-11-29

### Added
- **Local-only WarpX customization & branding**: Renamed the OSS app bundle display name to `WarpX` (`WarpX.app` / `WarpX.dmg`) with a custom app icon while keeping `dev.warp.WarpOss` data isolation and SemVer patch-bump versioning (`0.1.0` → `0.1.1` → …).
- **Multi-repo workspace Git Diff & Code Review**:
  - Automatically discovers nested child Git repositories up to 2 levels deep inside non-Git workspace folders (supporting `.git` directories and worktree/submodule `.git` files while skipping system, hidden, symlink, and build directories).
  - Aggregates `+X -Y` diff stats across all active repositories in the top-right Code Review button, displaying a `{N} repos` indicator and multi-line per-repo breakdown tooltip when multiple repositories have changes.
  - Adds a dirty-repo quick-switch pill bar in the right panel with disambiguated nested repository names, inline stats, dirty-first sorting, and parent-workspace terminal routing for review comments.
- **Embedded macOS drawer WebView**: Opens terminal `http://` / `https://` links inside a native `WKWebView` right drawer (with popup/OAuth window support, Back/Forward/Reload/Copy/Open External controls, and Settings + Command Palette toggle).
- **Left-panel Find files & unified overlay right drawer**: Adds quick file search to the left tools panel and a unified right drawer supporting Overlay/Docked display modes for Code Review, File Viewer, and Web Browser.
- **TRAE CLI agent support**: Detects `traecli` / `trae-cli` sessions with the TRAE brand icon in tabs and status UI.
- **Faster local build & slimmed macOS bundle**: Added `release-fast` Cargo profile, `./script/build-oss-local`, `lite_assets` feature, symbol stripping, and DockTilePlugin skipping for OSS bundles.

### Changed & Improved
- **Local-only offline mode**: Disabled official cloud, telemetry, auto-updater, and built-in AI background services, and hid unused cloud/account/sharing/AI UI entries across Settings, View menu, and Command Palette.
- **Faster zsh startup**: Cached local zsh bootstrap script to eliminate redundant bootstrap forks.

### Fixed
- **Settings cleanup in local-only mode**: Removed residual cloud/AI settings options, kept third-party CLI agent settings visible, and fixed Settings navigation/search filtering.
- **Tab icon alignment**: Unified neutral tab icon circle size and position with CLI agent icons.
- **macOS View menu guards**: Prevented disabled local-only menu actions from appearing or firing.
