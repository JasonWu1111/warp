# Changelog

All notable personal customizations and releases of **WarpX** (on branch `my-warp-lite`) are documented in this file.

## [0.1.8] - 2026-12-24

### Added
- **Instant new shell tabs**:
  - Keeps one spare zsh session started in the background and attaches it when a new tab opens, so the prompt appears without waiting for shell startup files. Controlled by `general.prewarm_shell` (on by default), available in Settings and the Command Palette.
- **Mermaid diagrams in the right drawer Markdown preview**:
  - Renders `mermaid` code blocks as diagrams with a bundled copy of Mermaid `11.17.2` that works offline, follows the light / dark theme, and toggles between fitted and full size on click. Blocks that cannot be rendered keep showing their source.
- **Manual refresh in the File Explorer**:
  - Added a `Refresh file tree` button to the Project Explorer header that re-scans local directories and keeps expanded folders open.

### Improved
- **Smoother UI while repositories are indexed**:
  - Builds the file tree of large repositories on a background thread, so indexing many repositories at startup does not stall tabs and previews.
- **File tree sync with changes on disk**:
  - Picks up files created during indexing, inside nested repositories, or after macOS drops watcher events.
- **Right drawer previews**:
  - Shows the themed panel background instead of a white page while a preview loads.

## [0.1.7] - 2026-12-13

### Added
- **Terminal & Agent TUI pinned items bar**:
  - Added right-click context menu Pin actions (`Pin selection`, `Pin link`, `Pin file path`) at the top of the menu across BlockList, RichContent, and AltScreen (including CLI Agent TUIs), plus a default `⌘D` (`terminal:pin_selection_or_link`) keyboard shortcut (remapping macOS Split Pane Right to `⌘R` and Split Pane Left to `⌘L`).
  - Added a prominent per-pane pinned dock above terminal output with a `3px` accent rail, `Pinned [N]` badge, horizontally scrollable chips, hover preview cards, multi-line expand/collapse list view, one-click link open / text copy with toast feedback, per-item delete, clear all, and JSON persistence (`~/.warp-oss/pinned_items.json`) with automatic restoration across restarts.

## [0.1.6] - 2026-12-07

### Added
- **Horizontal scrolling in left File Explorer**:
  - Extended `UniformList` with horizontal scroll offset, shift-wheel / trackpad horizontal scrolling, horizontal scrollbar support, and intrinsic content width tracking so long filenames and deeply nested directories in the File Explorer can be scrolled horizontally without repeatedly resizing the sidebar.

### Improved
- **Full-height right drawer edge resize handle**:
  - Rendered `Resizable` dragbars on a dedicated top layer with higher event and cursor priority over inner editor/WebView content, fixed anchor-offset preservation for wide straddling handles, and widened the right drawer's left resize handle to `12px` (`6px` straddling each side) with an accent hover indicator.

## [0.1.5] - 2026-12-03

### Added
- **Local image & video preview in right drawer**:
  - Routes local images (`.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.svg`, `.avif`, `.bmp`, `.ico`) and videos (`.mp4`, `.m4v`, `.mov`, `.webm`) to the embedded WebView right drawer by default across terminal paths, `file://` URLs, File Tree, Find Files, Markdown links, AI blocks, and system URIs (`FileTarget::MediaViewer`).
  - Streams local media through `warpx-local://` with HTTP `Range` (`206 Partial Content`) support in `WarpLocalSchemeHandler` for smooth video playback and scrubbing without loading full video files into memory.
  - Provides theme-synced interactive controls: image zoom/pan (`Fit` / `1:1` / double-click / pinch), checkerboard/dark/light backdrop toggle, resolution & file size HUD, `.svg` `Rendered | Raw` source toggle, video playback speed/loop/mute controls, cache-busting reload, and external app open (`Preview.app` / QuickTime).

### Improved
- **Low-latency Mobile Remote Control Cloud Relay sync**:
  - Replaced fixed `700ms` active polling in the WarpX relay client with an event-driven PTY subscriber that stays zero-lock / zero-upload while idle and coalesces live terminal output at `30ms` (interactive burst after commands or pane switches) / `120ms` (~8 FPS streaming).
  - Added a dedicated `15s` downlink long-poll channel (`/openapi/relay/poll`, with automatic fallback to legacy `/sync` and command ID deduplication) for near-instant remote command execution and standby wakeup.
  - Added UTF-16-aligned incremental tail snapshot patches (`snapshotPatch`) with automatic full-snapshot recovery on version mismatch (`needFullSnapshot`) and decoupled pane metadata checks (`2.5s` active / `5s` standby).

## [0.1.4] - 2026-12-02

### Added
- **Local CLI Agent Token Usage tracking in toolbar**:
  - Scans local session transcripts across Claude Code, Antigravity (`agy`), Codex, and TRAE CLI on a background thread with mtime-indexed caching (`~/.warp-oss/token_usage_cache.json`).
  - Displays a compact toolbar chip (`Today` / rolling `30D`) and an anchored popover with per-agent breakdowns, `All Tokens` vs `Non-Cached` toggle, manual refresh, and a Settings / Command Palette visibility toggle (`general.show_token_usage_in_toolbar`).
- **Interrupted CLI Agent session recovery across restarts**:
  - Tracks active Claude Code, Antigravity (`agy`), Codex, and TRAE CLI sessions per terminal pane UUID in `~/.warp-oss/interrupted_agent_sessions.json` with zero startup overhead (2.5s delayed background resolution + macOS native `libproc` inspection) and multi-instance PID liveness isolation.
  - Flushes the latest non-empty window/tab snapshot and resolves any remaining session IDs before shutdown (`on_will_terminate`), then restores interrupted tabs with both a synthetic completed resume Block (copyable & natively re-runnable) and a pre-filled command input editor (`claude --resume <id>`, `agy --resume <id>`, `codex resume <id>`, `traecli resume <id>`).

## [0.1.3] - 2026-12-01

### Added
- **Agent Browser Mirror in right drawer**: Automatically mirrors the agent-driven Chrome tab inside the right drawer via the DevTools screencast service (`script/chrome-mirror/`) when a CLI agent finishes a Claude in Chrome tool call, gated by `general.mirror_agent_browser_in_drawer`.
- **Remote tab creation in Mobile Remote Control**: Allows creating new terminal tabs directly from the mobile remote control web UI.
- **WarpX About logo & full app-name branding**: Adds custom dark/light WarpX SVG logos in `Settings → About` and updates macOS application menus (`About WarpX`, `Hide WarpX`, `Set WarpX as Default Terminal`, `Quit WarpX`), window titles, quit confirmation dialog, and Settings copy to `WarpX`.

### Fixed
- **macOS `WKWebView` keyboard edit shortcuts**: Dispatches `Cmd+C`/`V`/`X`/`A`/`Z`/`Shift+Z` directly in `WarpWebView::performKeyEquivalent:` before macOS menu shortcut dispatch so copy/paste works reliably in drawer WebViews.
- **Right drawer notification & toast alignment**: Anchors agent notification cards to the left of the open right drawer, recenters global toasts over the visible terminal width, and suppresses native `WKWebView` when top-right popovers open.
- **Search bar flicker during streaming agent output**: Keeps `AsyncFindStatus::Scanning` scoped to initial/refined scans, skips spurious `RanFind` updates on non-matching live output, and fixes `GridHandler` dirty-row span tracking so matching live output still updates immediately.

## [0.1.2] - 2026-11-30

### Added
- **Mobile Remote Control with adaptive cloud relay**:
  - Adds a top-right toolbar button, App menu item (`Mobile Remote Control...`), and Command Palette action (`ShowMobileRemoteControlModal`) to monitor and interact with local terminal sessions from a mobile browser.
  - Supports outbound HTTPS sync against a user-configured cloud relay (`~/.warp-oss/mobile_remote_relay.json` or `WARPX_REMOTE_RELAY_URL` / `WARPX_REMOTE_RELAY_API_KEY`) alongside a `127.0.0.1` Local Only fallback, pairing URL + access code authentication, read-only mode toggle, and optional `Keep Awake` (defaulting to `Off`).
  - Uses always-on low-power adaptive polling (`700ms` active viewer / `5s` idle standby skipping ANSI snapshot capture) with hash deduplication and toolbar status indicators distinguishing `Live` vs `Standby`.

### Fixed
- **macOS `WKWebView` Edit shortcuts in right drawer**:
  - Delegates macOS `Edit` menu shortcuts (`Cmd+C`, `Cmd+V`, `Cmd+X`, `Cmd+A`, `Cmd+Z`, `Cmd+Shift+Z`) directly to the native responder chain when a drawer `WKWebView` (Web Browser, HTML/Markdown preview, or popup window) has focus, while suppressing colliding background terminal menu shortcuts and restoring Warp's custom menu handlers when focus returns.
  - Fixes `firstResponder` restoration to `WarpHostView` when an embedded `WKWebView` is torn down while its internal content view holds focus.

## [0.1.1] - 2026-11-29

### Added
- **Local HTML & Markdown WebView preview in right drawer**:
  - Opens local `.html` / `.htm` files inside the native macOS `WKWebView` drawer with a `Rendered | Raw` mode toggle, Back/Forward/Reload navigation, copy URL, and open-in-external-browser controls.
  - Renders local `.md` / `.markdown` files in native `WKWebView` with GFM + raw HTML passthrough (`<div align="center">`, tables, badges, local images/GIFs via `warpx-local://`, `<details>/<summary>`, code copy buttons, relative Markdown link navigation with Back/Forward history, file hot-reload, and live WarpX theme sync).
- **Custom uploaded background image in Settings → Appearance → Themes**:
  - Pick any `.png`, `.jpg`, `.jpeg`, `.webp`, or `.gif` image and overlay it on top of any active theme while preserving the theme's color palette.
  - Persistently copies the selected image into `~/.warp-oss/themes/` with cache-busting naming, provides a live 0–100% opacity slider, thumbnail preview, and one-click Clear with automatic managed-file cleanup.
- **Click-to-copy working directory & Git branch in bottom toolbar**:
  - Clicking the working directory or Git branch chip in the CLI Agent bottom toolbar directly copies the full expanded absolute path or clean branch name (stripping ahead/behind status suffixes) with hover highlight, tooltip, and toast confirmation.
- **Quick interactive Shell in right drawer for CLI Agent sessions**:
  - Adds a `Shell` toolbar button (`⌘⇧J` / `Ctrl+Shift+J`) to the CLI Agent bottom toolbar left side that spawns an interactive shell in the active workspace's current working directory inside the right drawer.
  - Clicking `Shell` again or closing the drawer terminates the shell immediately when idle, or prompts with a `Close shell?` confirmation dialog when a command or interactive TUI is currently running.
- **Isolated `WarpX Dev.app` local dev bundle**:
  - `./script/build-oss-local` dev builds produce `WarpX Dev.app` (`dev.warp.WarpOssDev`) with a dedicated Dev icon so local testing runs side-by-side without interfering with `/Applications/WarpX.app`.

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
