use std::collections::HashMap;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use dunce::canonicalize;
use itertools::Itertools;
use pathfinder_color::ColorU;
#[cfg(feature = "local_fs")]
use pathfinder_geometry::vector::vec2f;
use warp_core::features::FeatureFlag;
use warp_core::ui::Icon;
#[cfg(feature = "local_fs")]
use warp_core::ui::theme::Fill as ThemeFill;
use warp_errors::report_error;
#[cfg(feature = "local_fs")]
use warp_files::{FileModel, FileModelEvent};
#[cfg(feature = "local_fs")]
use warp_util::file::FileId;
use warp_util::path::LineAndColumnArg;
#[cfg(feature = "local_fs")]
use warp_util::path::user_friendly_path;
use warpui::clipboard::ClipboardContent;
#[cfg(feature = "local_fs")]
use warpui::elements::{Align, OffsetPositioning, ParentAnchor, ParentOffsetBounds, Stack};
use warpui::elements::{
    Border, ChildAnchor, ChildView, Clipped, ConstrainedBox, Container, CornerRadius,
    CrossAxisAlignment, DispatchEventResult, DragBarSide, DropShadow, Element, Empty, EventHandler,
    Flex, Hoverable, MainAxisAlignment, MainAxisSize, MouseStateHandle, NativeWebViewSurface,
    ParentElement, PositionedElementAnchor, Radius, Rect, Resizable, ResizableStateHandle,
    Shrinkable, Text, Wrap, resizable_state_handle,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::EditableBinding;
use warpui::platform::Cursor;
use warpui::ui_components::components::UiComponent;
#[cfg(feature = "local_fs")]
use warpui::ui_components::components::{Coords, UiComponentStyles};
use warpui::{
    AppContext, Entity, EntityId, ModelHandle, SingletonEntity, TypedActionView, View, ViewContext,
    ViewHandle, WeakViewHandle, WindowId,
};

use crate::ai::agent::AgentReviewCommentBatch;
use crate::appearance::{Appearance, AppearanceEvent};
#[cfg(feature = "local_fs")]
use crate::code::SaveOutcome;
use crate::code::buffer_location::LocalOrRemotePath;
#[cfg(feature = "local_fs")]
use crate::code::editor::{add_color, remove_color};
#[cfg(feature = "local_fs")]
use crate::code::editor_management::CodeSource;
#[cfg(feature = "local_fs")]
use crate::code::view::{CodeView, CodeViewEvent};
use crate::code_review::code_review_header::HEADER_BUTTON_PADDING;
#[cfg(feature = "local_fs")]
use crate::code_review::code_review_view::CodeReviewAction;
use crate::code_review::code_review_view::{
    CONTENT_LEFT_MARGIN, CONTENT_RIGHT_MARGIN, CodeReviewCommentDebugState, CodeReviewView,
    CodeReviewViewEvent, ReviewActionTargetProvider, render_file_navigation_button,
};
use crate::code_review::diff_state::DiffStateModel;
use crate::code_review::telemetry_event::CodeReviewContextDestination;
use crate::context_chips::display_chip::GitLineChanges;
use crate::drive::panel::{MAX_SIDEBAR_WIDTH_RATIO, MIN_SIDEBAR_WIDTH};
#[cfg(feature = "local_fs")]
use crate::notebooks::file::{FileNotebookEvent, FileNotebookView, MarkdownDisplayMode};
#[cfg(feature = "local_fs")]
use crate::pane_group::PaneEvent;
use crate::pane_group::pane::view::header::PANE_HEADER_HEIGHT;
use crate::pane_group::pane::view::header::components::HEADER_EDGE_PADDING;
use crate::pane_group::{
    Event as PaneGroupEvent, PaneGroup, RepoDiffEntry, WorkingDirectoriesEvent,
    WorkingDirectoriesModel,
};
#[cfg(feature = "local_fs")]
use crate::search::ItemHighlightState;
#[cfg(feature = "local_fs")]
use crate::search::files::icon::icon_from_file_path;
use crate::settings::{AISettings, AISettingsChangedEvent};
use crate::terminal::CLIAgent;
#[cfg(feature = "local_fs")]
use crate::terminal::TerminalManager;
use crate::terminal::cli_agent_sessions::CLIAgentSessionsModel;
#[cfg(feature = "local_fs")]
use crate::terminal::general_settings::GeneralSettings;
use crate::terminal::input::MenuPositioning;
#[cfg(feature = "local_fs")]
use crate::terminal::model::session::Session;
use crate::terminal::resizable_data::{ModalType, ResizableData};
#[cfg(feature = "local_fs")]
use crate::terminal::view::Event as TerminalEvent;
use crate::terminal::view::TerminalView;
use crate::ui_components::buttons::icon_button_with_color;
#[cfg(feature = "local_fs")]
use crate::ui_components::dialog::{Dialog, dialog_styles};
use crate::ui_components::icons;
use crate::util::bindings::{CustomAction, keybinding_name_to_display_string};
#[cfg(feature = "local_fs")]
use crate::util::openable_file_type::{
    FileTarget, is_file_openable_in_warp, is_html_file, is_jupyter_notebook_file, is_markdown_file,
    is_previewable_media_file, is_video_file,
};
use crate::util::path::{display_name_with_host, display_path_with_host};
use crate::view_components::action_button::{ActionButton, PaneHeaderTheme};
#[cfg(feature = "local_fs")]
use crate::view_components::action_button::{
    ButtonSize, DangerSecondaryTheme, NakedTheme, PrimaryTheme, SecondaryTheme, TooltipAlignment,
};
use crate::view_components::{Dropdown, DropdownItem};
#[cfg(feature = "local_fs")]
use crate::view_components::{MarkdownToggleEvent, MarkdownToggleView};
#[cfg(feature = "local_fs")]
use crate::workspace::ActiveSession;
use crate::workspace::view::TOGGLE_RIGHT_PANEL_BINDING_NAME;
#[cfg(feature = "local_fs")]
use crate::workspace::view::image_webview::{
    allowed_root_for_local_image, image_format_label, render_image_preview_document,
    render_video_preview_document,
};
#[cfg(feature = "local_fs")]
use crate::workspace::view::markdown_webview::{
    MarkdownThemeColors, allowed_root_for_local_markdown, local_markdown_base_url,
    local_path_and_fragment_from_warpx_url, render_markdown_document,
};

/// Describes which agent destination is available for sending review comments.
#[derive(Clone, Debug, PartialEq)]
pub enum ReviewDestination {
    /// No terminal is available to receive comments.
    None,
    /// A Warp agent terminal is available (input box visible, not executing).
    Warp,
    /// A CLI agent (e.g. Claude Code, Gemini) is running in a terminal.
    Cli(CLIAgent),
}

/// Result of attempting to submit review comments to a terminal.
pub enum ReviewSubmissionResult {
    Success {
        comment_count: usize,
        file_count: usize,
        destination: CodeReviewContextDestination,
    },
    Error,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReviewTerminalUnavailableReason {
    NoSelectedRepo,
    SessionPathUnavailable,
    SessionOutsideSelectedRepo,
    AIDisabled,
    TerminalExecuting,
    InputBoxNotVisible,
}

impl ReviewTerminalUnavailableReason {
    fn label(&self) -> &'static str {
        match self {
            Self::NoSelectedRepo => "no repo is selected for code review",
            Self::SessionPathUnavailable => "session cwd is unavailable or not local",
            Self::SessionOutsideSelectedRepo => "session cwd is not inside selected repo",
            Self::AIDisabled => "AI is disabled for Warp review destinations",
            Self::TerminalExecuting => "terminal is currently executing a command",
            Self::InputBoxNotVisible => "terminal input box is not visible",
        }
    }
}

#[derive(Debug)]
struct ReviewTerminalStatus {
    active_session_path: Option<PathBuf>,
    current_repo_path: Option<LocalOrRemotePath>,
    active_cli_agent: Option<String>,
    is_executing: bool,
    is_input_box_visible: bool,
    unavailable_reasons: Vec<ReviewTerminalUnavailableReason>,
}
impl ReviewTerminalStatus {
    fn is_available(&self) -> bool {
        self.unavailable_reasons.is_empty()
    }
}

/// `ReviewActionTargetProvider` backed by the right panel's active pane group,
/// so code review actions resolve their target terminal at action time instead
/// of using a handle captured when the review view was created.
struct RightPanelReviewActionTargetProvider {
    right_panel: WeakViewHandle<RightPanelView>,
}

impl ReviewActionTargetProvider for RightPanelReviewActionTargetProvider {
    fn attach_terminal(
        &self,
        repo_path: &LocalOrRemotePath,
        app: &AppContext,
    ) -> Option<ViewHandle<TerminalView>> {
        let right_panel = self.right_panel.upgrade(app)?;
        right_panel.read(app, |panel, app| {
            let pane_group = panel.active_pane_group.as_ref()?;
            let ai_enabled = AISettings::as_ref(app).is_any_ai_enabled(app);
            panel
                .find_review_terminal(pane_group, repo_path, ai_enabled, app)
                .or_else(|| {
                    // No terminal is available (e.g. all candidates are
                    // executing). Fall back to the focused terminal when it is
                    // inside the repo, so per-action handling for busy
                    // terminals still targets the focused conversation.
                    let focused = pane_group
                        .read(app, |pane_group, app| pane_group.focused_session_view(app))?;
                    let status = RightPanelView::review_terminal_status(
                        &focused,
                        Some(repo_path),
                        ai_enabled,
                        app,
                    );
                    let in_repo = !status.unavailable_reasons.iter().any(|reason| {
                        matches!(
                            reason,
                            ReviewTerminalUnavailableReason::NoSelectedRepo
                                | ReviewTerminalUnavailableReason::SessionPathUnavailable
                                | ReviewTerminalUnavailableReason::SessionOutsideSelectedRepo
                        )
                    });
                    in_repo.then_some(focused)
                })
        })
    }

    fn focused_terminal(&self, app: &AppContext) -> Option<ViewHandle<TerminalView>> {
        let right_panel = self.right_panel.upgrade(app)?;
        right_panel.read(app, |panel, app| {
            let pane_group = panel.active_pane_group.as_ref()?;
            pane_group.read(app, |pane_group, app| {
                pane_group
                    .focused_session_view(app)
                    .or_else(|| pane_group.active_session_view(app))
            })
        })
    }
}

struct CodeReviewState {
    dropdown: ViewHandle<Dropdown<RightPanelAction>>,
    available_repos: Vec<LocalOrRemotePath>,
    /// Persistent mouse state handles for the dirty-repo quick-switch pill bar.
    repo_pill_mouse_states: HashMap<LocalOrRemotePath, MouseStateHandle>,
    /// The repository path of the focused terminal
    focused_repo_path: Option<LocalOrRemotePath>,
    /// The repository path of the repository selected in the dropdown
    selected_repo_path: Option<LocalOrRemotePath>,
    /// Avoid showing the jump-to-repo button if the focused repo has not changed
    did_focused_repo_change: bool,
}

#[cfg(feature = "local_fs")]
struct CodeReviewSessionEnv {
    is_remote: bool,
    is_wsl: bool,
}

fn repo_change_score(changes: Option<&GitLineChanges>) -> u32 {
    changes.map_or(0, |lc| {
        lc.lines_added
            .saturating_add(lc.lines_removed)
            .saturating_add(lc.files_changed)
    })
}

fn sort_repos_dirty_first(
    repos: &mut [LocalOrRemotePath],
    stats: &HashMap<LocalOrRemotePath, GitLineChanges>,
) {
    repos.sort_by(|a, b| {
        let score_a = repo_change_score(stats.get(a));
        let score_b = repo_change_score(stats.get(b));
        score_b.cmp(&score_a)
    });
}

pub(crate) fn disambiguate_repo_names(
    repos: &[LocalOrRemotePath],
    base_names: &HashMap<LocalOrRemotePath, String>,
) -> HashMap<LocalOrRemotePath, String> {
    let mut name_counts: HashMap<&str, usize> = HashMap::new();
    for repo in repos {
        if let Some(name) = base_names.get(repo) {
            *name_counts.entry(name.as_str()).or_insert(0) += 1;
        }
    }

    repos
        .iter()
        .map(|repo| {
            let base = base_names
                .get(repo)
                .cloned()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Unknown".to_string());
            let disambiguated = if name_counts.get(base.as_str()).copied().unwrap_or(0) > 1 {
                let parent_name = match repo {
                    LocalOrRemotePath::Local(path) => path
                        .parent()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned()),
                    LocalOrRemotePath::Remote(remote) => remote
                        .path
                        .parent()
                        .and_then(|p| p.file_name().map(str::to_owned)),
                };
                match parent_name.filter(|p| !p.is_empty()) {
                    Some(parent) => format!("{parent}/{base}"),
                    None => base,
                }
            } else {
                base
            };
            (repo.clone(), disambiguated)
        })
        .collect()
}

fn format_repo_dropdown_label(name: &str, changes: Option<&GitLineChanges>) -> String {
    match changes {
        Some(lc) if lc.lines_added > 0 || lc.lines_removed > 0 => {
            format!("{name} (+{} -{})", lc.lines_added, lc.lines_removed)
        }
        Some(lc) if lc.files_changed == 1 => format!("{name} (1 file)"),
        Some(lc) if lc.files_changed > 1 => format!("{name} ({} files)", lc.files_changed),
        _ => name.to_string(),
    }
}

const MAX_TOOLTIP_DIRTY_REPOS: usize = 8;

/// Formats a multi-line tooltip describing the per-repository breakdown for a multi-repo tab.
pub(crate) fn format_multi_repo_diff_tooltip(
    dirty_repos: &[RepoDiffEntry],
    keybinding: Option<&str>,
    ctx: &AppContext,
) -> String {
    let repo_paths: Vec<LocalOrRemotePath> = dirty_repos
        .iter()
        .map(|entry| entry.repo_path.clone())
        .collect();
    let base_names: HashMap<LocalOrRemotePath, String> = repo_paths
        .iter()
        .map(|repo_path| (repo_path.clone(), display_name_with_host(repo_path, ctx)))
        .collect();
    format_multi_repo_diff_tooltip_with_names(dirty_repos, &base_names, keybinding)
}

fn format_multi_repo_diff_tooltip_with_names(
    dirty_repos: &[RepoDiffEntry],
    base_names: &HashMap<LocalOrRemotePath, String>,
    keybinding: Option<&str>,
) -> String {
    let repo_paths: Vec<LocalOrRemotePath> = dirty_repos
        .iter()
        .map(|entry| entry.repo_path.clone())
        .collect();
    let disambiguated = disambiguate_repo_names(&repo_paths, base_names);

    let header = match keybinding {
        Some(kb) => format!("Code review ({} repos · {kb})", dirty_repos.len()),
        None => format!("Code review ({} repos)", dirty_repos.len()),
    };
    let mut lines = Vec::with_capacity(dirty_repos.len().min(MAX_TOOLTIP_DIRTY_REPOS) + 2);
    lines.push(header);

    for entry in dirty_repos.iter().take(MAX_TOOLTIP_DIRTY_REPOS) {
        let name = disambiguated
            .get(&entry.repo_path)
            .map(String::as_str)
            .unwrap_or("Unknown");
        let stat_text = if entry.changes.lines_added > 0 || entry.changes.lines_removed > 0 {
            format!(
                "+{} -{}",
                entry.changes.lines_added, entry.changes.lines_removed
            )
        } else if entry.changes.files_changed == 1 {
            "1 file".to_string()
        } else {
            format!("{} files", entry.changes.files_changed)
        };
        lines.push(format!("{name}: {stat_text}"));
    }

    if dirty_repos.len() > MAX_TOOLTIP_DIRTY_REPOS {
        let remaining = dirty_repos.len() - MAX_TOOLTIP_DIRTY_REPOS;
        lines.push(format!("...and {remaining} more"));
    }

    lines.join("\n")
}

/// Resolve the repo-switcher dropdown's text color from the current theme.
/// Kept as a free function so the construction site and the
/// `AppearanceEvent::ThemeChanged` subscription compute the exact same color.
fn repo_dropdown_font_color(appearance: &Appearance) -> ColorU {
    appearance
        .theme()
        .sub_text_color(appearance.theme().background())
        .into_solid()
}

impl CodeReviewState {
    pub fn new(ctx: &mut ViewContext<RightPanelView>) -> Self {
        CodeReviewState {
            dropdown: ctx.add_typed_action_view(|ctx| {
                let (font_color, ui_font_size) = {
                    let appearance = Appearance::as_ref(ctx);
                    (
                        repo_dropdown_font_color(appearance),
                        appearance.ui_font_size(),
                    )
                };
                let mut dropdown = Dropdown::new(ctx);
                dropdown.set_menu_position(
                    PositionedElementAnchor::BottomRight,
                    ChildAnchor::TopRight,
                    ctx,
                );
                dropdown.set_main_axis_size(MainAxisSize::Min, ctx);
                dropdown.set_font_color(font_color, ctx);
                dropdown.set_font_size(ui_font_size, ctx);
                dropdown.set_vertical_margin(0., ctx);
                dropdown.set_top_bar_height(warp_core::ui::icons::ICON_DIMENSIONS, ctx);
                dropdown.set_padding(HEADER_BUTTON_PADDING, ctx);

                // The font color above is derived from the active theme and
                // cached inside the dropdown. Without this subscription, the
                // cached value goes stale across light/dark switches and the
                // header label becomes unreadable on the new background
                // (e.g. white-on-white in light mode after starting in dark).
                ctx.subscribe_to_model(&Appearance::handle(ctx), |dropdown, _, event, ctx| {
                    if matches!(event, AppearanceEvent::ThemeChanged) {
                        let font_color = repo_dropdown_font_color(Appearance::as_ref(ctx));
                        dropdown.set_font_color(font_color, ctx);
                    }
                });

                dropdown
            }),
            available_repos: vec![],
            repo_pill_mouse_states: HashMap::new(),
            selected_repo_path: None,
            focused_repo_path: None,
            did_focused_repo_change: false,
        }
    }

    #[cfg(not(feature = "local_fs"))]
    fn set_available_repos(
        &mut self,
        _repos: Vec<LocalOrRemotePath>,
        _working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        _ctx: &mut ViewContext<RightPanelView>,
    ) {
    }

    #[cfg(feature = "local_fs")]
    fn set_available_repos(
        &mut self,
        mut repos: Vec<LocalOrRemotePath>,
        working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        ctx: &mut ViewContext<RightPanelView>,
    ) {
        let should_clear = self
            .selected_repo_path
            .as_ref()
            .map(|p| !repos.contains(p))
            .unwrap_or(false);
        if should_clear {
            self.selected_repo_path = None;
        }
        let stats = Self::collect_repo_stats(&repos, working_directories_model, ctx);
        sort_repos_dirty_first(&mut repos, &stats);
        self.repo_pill_mouse_states
            .retain(|repo, _| repos.contains(repo));
        for repo in &repos {
            self.repo_pill_mouse_states.entry(repo.clone()).or_default();
        }
        self.available_repos = repos;

        self.update_repo_dropdown(working_directories_model, ctx);

        // Auto-select first repo (dirty repos are sorted first) if we have one and no selection yet.
        if self.selected_repo_path.is_none()
            && let Some(first_repo) = self.available_repos.first()
        {
            self.set_selected_repo(first_repo.clone(), working_directories_model, ctx);
        }
    }

    #[cfg(not(feature = "local_fs"))]
    fn refresh_repo_stats(
        &mut self,
        _working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        _allow_switch_from_clean_to_dirty: bool,
        _ctx: &mut ViewContext<RightPanelView>,
    ) {
    }

    #[cfg(feature = "local_fs")]
    fn refresh_repo_stats(
        &mut self,
        working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        allow_switch_from_clean_to_dirty: bool,
        ctx: &mut ViewContext<RightPanelView>,
    ) {
        if self.available_repos.is_empty() {
            return;
        }
        let stats = Self::collect_repo_stats(&self.available_repos, working_directories_model, ctx);
        sort_repos_dirty_first(&mut self.available_repos, &stats);

        if allow_switch_from_clean_to_dirty {
            let current_score = self
                .selected_repo_path
                .as_ref()
                .map_or(0, |selected| repo_change_score(stats.get(selected)));
            if current_score == 0
                && let Some(first_repo) = self.available_repos.first()
                && repo_change_score(stats.get(first_repo)) > 0
            {
                self.selected_repo_path = Some(first_repo.clone());
            }
        }

        self.update_repo_dropdown(working_directories_model, ctx);
    }

    #[cfg(not(feature = "local_fs"))]
    pub fn set_selected_repo(
        &mut self,
        _repo_path: LocalOrRemotePath,
        _working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        _ctx: &mut ViewContext<RightPanelView>,
    ) {
    }

    #[cfg(feature = "local_fs")]
    pub fn set_selected_repo(
        &mut self,
        repo_path: LocalOrRemotePath,
        working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        ctx: &mut ViewContext<RightPanelView>,
    ) {
        self.set_selected_repo_internal(repo_path, true, working_directories_model, ctx);
    }

    pub fn set_focused_repo(
        &mut self,
        repo_path: Option<LocalOrRemotePath>,
        ctx: &mut ViewContext<RightPanelView>,
    ) {
        self.did_focused_repo_change = true;
        self.focused_repo_path = repo_path;
        ctx.notify();
    }

    /// Internal method to set the selected repo with control over whether to update the dropdown.
    /// When `update_dropdown` is false, we skip updating the dropdown (useful when the change
    /// is coming from the dropdown itself to avoid circular updates).
    #[cfg(feature = "local_fs")]
    fn set_selected_repo_internal(
        &mut self,
        repo_path: LocalOrRemotePath,
        update_dropdown: bool,
        working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        ctx: &mut ViewContext<RightPanelView>,
    ) {
        if repo_path.is_remote() && !FeatureFlag::RemoteCodeReview.is_enabled() {
            return;
        }
        if self.selected_repo_path.as_ref() == Some(&repo_path) {
            return;
        }

        self.did_focused_repo_change = false;
        self.selected_repo_path = Some(repo_path.clone());

        // Only update the dropdown if requested (not when selection came from dropdown itself)
        if update_dropdown {
            self.update_repo_dropdown(working_directories_model, ctx);
        }

        ctx.notify();
    }

    #[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
    fn collect_repo_stats(
        repos: &[LocalOrRemotePath],
        working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        ctx: &AppContext,
    ) -> HashMap<LocalOrRemotePath, GitLineChanges> {
        let model = working_directories_model.as_ref(ctx);
        repos
            .iter()
            .filter_map(|repo| {
                model
                    .diff_line_changes_for_repo(repo, ctx)
                    .map(|changes| (repo.clone(), changes))
            })
            .collect()
    }

    #[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
    fn update_repo_dropdown(
        &mut self,
        working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        ctx: &mut ViewContext<RightPanelView>,
    ) {
        // Collect data before borrowing mutably
        let (items, selected_display_name) = {
            let base_names: HashMap<LocalOrRemotePath, String> = self
                .available_repos
                .iter()
                .map(|repo_path| (repo_path.clone(), display_name_with_host(repo_path, ctx)))
                .collect();
            let disambiguated_names = disambiguate_repo_names(&self.available_repos, &base_names);
            let stats =
                Self::collect_repo_stats(&self.available_repos, working_directories_model, ctx);

            let mut formatted_labels: HashMap<LocalOrRemotePath, String> = HashMap::new();
            let items: Vec<DropdownItem<RightPanelAction>> = self
                .available_repos
                .iter()
                .map(|repo_path| {
                    let base_name = disambiguated_names
                        .get(repo_path)
                        .map(String::as_str)
                        .unwrap_or("Unknown");
                    let display_name = format_repo_dropdown_label(base_name, stats.get(repo_path));
                    formatted_labels.insert(repo_path.clone(), display_name.clone());
                    DropdownItem::new(
                        display_name,
                        RightPanelAction::SelectRepo {
                            repo_path: repo_path.clone(),
                            from_dropdown: true,
                        },
                    )
                })
                .collect();

            let selected_display_name = self.selected_repo_path.as_ref().and_then(|selected| {
                formatted_labels.get(selected).cloned().or_else(|| {
                    let name = display_name_with_host(selected, ctx);
                    (!name.is_empty())
                        .then(|| format_repo_dropdown_label(&name, stats.get(selected)))
                })
            });

            (items, selected_display_name)
        };

        // Now update the dropdown
        if !items.is_empty() {
            self.dropdown.update(ctx, |dropdown, ctx| {
                dropdown.set_items(items, ctx);
                if let Some(display_name) = selected_display_name {
                    dropdown.set_selected_by_name(display_name, ctx);
                }
            });
        }
    }
}

/// Which content surface is currently active in [`RightPanelView`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RightPanelMode {
    #[default]
    CodeReview,
    FileViewer,
    WebBrowser,
    Shell,
}

/// Viewer page of the Chrome mirror service (`script/chrome-mirror/chrome-mirror.mjs`). Changing
/// the port here requires changing that script's default port to match.
pub const AGENT_BROWSER_MIRROR_URL: &str = "http://127.0.0.1:9333/";

const AGENT_BROWSER_MIRROR_PROBE_TIMEOUT: Duration = Duration::from_millis(50);

/// Whether the Chrome mirror service is accepting connections. The service listens on loopback,
/// where a connection attempt is accepted or refused immediately, so this does not stall the
/// caller.
pub fn is_agent_browser_mirror_running() -> bool {
    url::Url::parse(AGENT_BROWSER_MIRROR_URL)
        .ok()
        .and_then(|url| url.socket_addrs(|| None).ok())
        .is_some_and(|addrs| {
            addrs.iter().any(|addr| {
                TcpStream::connect_timeout(addr, AGENT_BROWSER_MIRROR_PROBE_TIMEOUT).is_ok()
            })
        })
}

/// Returns true for `http://` and `https://` URLs eligible to open in the embedded browser drawer.
pub fn is_http_or_https_url(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .is_some_and(|parsed| matches!(parsed.scheme(), "http" | "https"))
}

/// Returns the local file path if `url` is a `file://` URL pointing to an HTML file.
#[cfg(feature = "local_fs")]
pub fn local_html_file_path_from_url(url: &str) -> Option<PathBuf> {
    let parsed = url::Url::parse(url).ok()?;
    if parsed.scheme() != "file" {
        return None;
    }
    let path = parsed.to_file_path().ok()?;
    is_html_file(&path).then_some(path)
}

/// Returns the local file path if `url` is a `file://` URL pointing to a previewable image or
/// video file.
#[cfg(feature = "local_fs")]
pub fn local_media_file_path_from_url(url: &str) -> Option<PathBuf> {
    let parsed = url::Url::parse(url).ok()?;
    if parsed.scheme() != "file" {
        return None;
    }
    let path = parsed.to_file_path().ok()?;
    is_previewable_media_file(&path).then_some(path)
}

/// Converts a local filesystem path into a percent-encoded `file://` URL string.
#[cfg(feature = "local_fs")]
pub fn file_url_for_local_path(path: &Path) -> Option<String> {
    let abs_path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        canonicalize(path)
            .or_else(|_| std::env::current_dir().map(|cwd| cwd.join(path)))
            .ok()?
    };
    url::Url::from_file_path(abs_path)
        .ok()
        .map(|u| u.to_string())
}

struct DrawerWebState {
    webview_id: u64,
    initial_url: String,
}

/// Whether [`RightPanelView`] floats over the active tab without resizing the terminal
/// or docks side-by-side inside the workspace layout row.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RightDrawerDisplayMode {
    #[default]
    Overlay,
    Docked,
}

impl RightDrawerDisplayMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::Overlay => Self::Docked,
            Self::Docked => Self::Overlay,
        }
    }
}

#[cfg(feature = "local_fs")]
#[derive(Clone)]
pub enum DrawerFileTargetKind {
    Code {
        source: CodeSource,
        line_col: Option<LineAndColumnArg>,
    },
    Markdown {
        session: Option<Arc<Session>>,
        code_source: Option<CodeSource>,
    },
    MarkdownPreview {
        session: Option<Arc<Session>>,
        code_source: Option<CodeSource>,
        fragment: Option<String>,
    },
    HtmlPreview {
        code_source: CodeSource,
        initial_url: Option<String>,
    },
    ImagePreview {
        code_source: Option<CodeSource>,
    },
}

#[cfg(feature = "local_fs")]
#[derive(Clone)]
pub struct DrawerFileRequest {
    pub location: LocalOrRemotePath,
    pub kind: DrawerFileTargetKind,
}

#[cfg(feature = "local_fs")]
enum DrawerFileContent {
    Code {
        code_view: ViewHandle<CodeView>,
        source: CodeSource,
        line_col: Option<LineAndColumnArg>,
        html_mode_toggle: Option<ViewHandle<MarkdownToggleView>>,
    },
    Markdown {
        notebook_view: ViewHandle<FileNotebookView>,
        session: Option<Arc<Session>>,
        code_source: Option<CodeSource>,
    },
    MarkdownPreview {
        webview_id: u64,
        file_id: Option<FileId>,
        last_markdown: String,
        base_url: String,
        allowed_root: String,
        pending_fragment: Option<String>,
        session: Option<Arc<Session>>,
        code_source: Option<CodeSource>,
        mode_toggle: ViewHandle<MarkdownToggleView>,
    },
    HtmlPreview {
        webview_id: u64,
        file_url: String,
        code_source: CodeSource,
        mode_toggle: ViewHandle<MarkdownToggleView>,
    },
    ImagePreview {
        webview_id: u64,
        file_url: String,
        image_url: String,
        allowed_root: String,
        reload_generation: u64,
        code_source: Option<CodeSource>,
        mode_toggle: Option<ViewHandle<MarkdownToggleView>>,
    },
}

#[cfg(feature = "local_fs")]
#[derive(Clone)]
enum PendingDrawerAction {
    SwitchToFile(DrawerFileRequest),
    CloseDrawer,
    SwitchToCodeReview {
        repo_path: Option<LocalOrRemotePath>,
        diff_state_model: ModelHandle<DiffStateModel>,
    },
    SwitchToWebUrl(String),
    SwitchToShell {
        cwd: Option<PathBuf>,
    },
}

#[cfg(feature = "local_fs")]
enum PendingShellCloseAction {
    CloseDrawer,
    SwitchToCodeReview {
        repo_path: Option<LocalOrRemotePath>,
        diff_state_model: ModelHandle<DiffStateModel>,
    },
    SwitchToFile(DrawerFileRequest),
    SwitchToWebUrl(String),
}

#[cfg(feature = "local_fs")]
pub(crate) fn is_shell_command_running(
    is_alt_screen_active: bool,
    is_active_and_long_running: bool,
    is_executing: bool,
    command_text: &str,
) -> bool {
    is_alt_screen_active
        || is_active_and_long_running
        || (is_executing && !command_text.trim().is_empty())
}

#[cfg(feature = "local_fs")]
pub(crate) fn format_shell_close_confirmation_message(running_command: Option<&str>) -> String {
    match running_command.map(str::trim).filter(|cmd| !cmd.is_empty()) {
        Some(cmd) => format!(
            "\"{cmd}\" is currently running in this shell. Closing it will terminate the running process."
        ),
        None => {
            "A command is currently running in this shell. Closing it will terminate the running process."
                .to_string()
        }
    }
}

#[cfg(feature = "local_fs")]
struct DrawerShellState {
    /// Declared before `terminal_view` so the PTY event loop stops before the view drops.
    _terminal_manager: ModelHandle<Box<dyn TerminalManager>>,
    terminal_view: ViewHandle<TerminalView>,
    initial_cwd: Option<PathBuf>,
    pending_close: Option<PendingShellCloseAction>,
}

#[cfg(feature = "local_fs")]
impl DrawerShellState {
    fn running_command(&self, app: &AppContext) -> Option<String> {
        let model = self.terminal_view.as_ref(app).model.lock();
        let active_block = model.block_list().active_block();
        let command_text = active_block.command_to_string();
        if is_shell_command_running(
            model.is_alt_screen_active(),
            active_block.is_active_and_long_running(),
            active_block.is_executing(),
            &command_text,
        ) {
            Some(command_text.trim().to_owned())
        } else {
            None
        }
    }

    fn display_cwd(&self, app: &AppContext) -> Option<String> {
        let live_cwd = self.terminal_view.as_ref(app).pwd().map(PathBuf::from);
        let path = live_cwd.or_else(|| self.initial_cwd.clone())?;
        let home = dirs::home_dir();
        let path_str = path.to_string_lossy();
        let home_str = home.as_deref().and_then(|p| p.to_str());
        Some(user_friendly_path(&path_str, home_str).to_string())
    }
}

#[cfg(feature = "local_fs")]
struct DrawerFileState {
    location: LocalOrRemotePath,
    content: DrawerFileContent,
    pending_action: Option<PendingDrawerAction>,
}

#[cfg(feature = "local_fs")]
impl DrawerFileState {
    fn has_unsaved_changes(&self, app: &AppContext) -> bool {
        match &self.content {
            DrawerFileContent::Code { code_view, .. } => {
                code_view.as_ref(app).contains_unsaved_changes(app)
            }
            DrawerFileContent::Markdown { .. }
            | DrawerFileContent::MarkdownPreview { .. }
            | DrawerFileContent::HtmlPreview { .. }
            | DrawerFileContent::ImagePreview { .. } => false,
        }
    }

    fn shows_unsaved_indicator(&self, app: &AppContext) -> bool {
        match &self.content {
            DrawerFileContent::Code { code_view, .. } => code_view
                .as_ref(app)
                .active_tab_shows_unsaved_indicator(app),
            DrawerFileContent::Markdown { .. }
            | DrawerFileContent::MarkdownPreview { .. }
            | DrawerFileContent::HtmlPreview { .. }
            | DrawerFileContent::ImagePreview { .. } => false,
        }
    }

    fn to_request(&self) -> DrawerFileRequest {
        let kind = match &self.content {
            DrawerFileContent::Code {
                source, line_col, ..
            } => DrawerFileTargetKind::Code {
                source: source.clone(),
                line_col: *line_col,
            },
            DrawerFileContent::Markdown {
                session,
                code_source,
                ..
            } => DrawerFileTargetKind::Markdown {
                session: session.clone(),
                code_source: code_source.clone(),
            },
            DrawerFileContent::MarkdownPreview {
                session,
                code_source,
                pending_fragment,
                ..
            } => DrawerFileTargetKind::MarkdownPreview {
                session: session.clone(),
                code_source: code_source.clone(),
                fragment: pending_fragment.clone(),
            },
            DrawerFileContent::HtmlPreview {
                file_url,
                code_source,
                ..
            } => DrawerFileTargetKind::HtmlPreview {
                code_source: code_source.clone(),
                initial_url: Some(file_url.clone()),
            },
            DrawerFileContent::ImagePreview { code_source, .. } => {
                DrawerFileTargetKind::ImagePreview {
                    code_source: code_source.clone(),
                }
            }
        };
        DrawerFileRequest {
            location: self.location.clone(),
            kind,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
pub enum RightPanelAction {
    ToggleFileSidebar,
    SelectRepo {
        repo_path: LocalOrRemotePath,
        from_dropdown: bool,
    },
    OpenRepository,
    ToggleMaximize,
    ToggleDisplayMode,
    ClosePanel,
    WebGoBack,
    WebGoForward,
    WebReload,
    WebCopyUrl,
    WebOpenExternal,
    #[cfg(feature = "local_fs")]
    ResolvePendingDrawerSave,
    #[cfg(feature = "local_fs")]
    ResolvePendingDrawerDiscard,
    #[cfg(feature = "local_fs")]
    ResolvePendingDrawerCancel,
    #[cfg(feature = "local_fs")]
    CompletePendingDrawerAction,
    #[cfg(feature = "local_fs")]
    ConfirmPendingShellClose,
    #[cfg(feature = "local_fs")]
    CancelPendingShellClose,
}

#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
pub enum RightPanelEvent {
    ToggleMaximize,
    ToggleDisplayMode,
    ClosePanel,
    ModeChanged(RightPanelMode),
    OpenWebUrl(String),
    #[cfg(feature = "local_fs")]
    OpenFileWithTarget {
        path: PathBuf,
        target: FileTarget,
        line_col: Option<LineAndColumnArg>,
    },
    OpenFileInNewTab {
        path: LocalOrRemotePath,
        line_and_column: Option<LineAndColumnArg>,
    },
    #[cfg(not(target_family = "wasm"))]
    OpenLspLogs {
        log_path: PathBuf,
    },
}

pub struct RightPanelView {
    window_id: WindowId,
    resizable_state_handle: ResizableStateHandle,
    close_button_mouse_state: MouseStateHandle,
    file_navigation_button_mouse_state: MouseStateHandle,
    web_back_button_mouse_state: MouseStateHandle,
    web_forward_button_mouse_state: MouseStateHandle,
    web_reload_button_mouse_state: MouseStateHandle,
    web_copy_url_button_mouse_state: MouseStateHandle,
    web_open_external_button_mouse_state: MouseStateHandle,
    #[cfg(feature = "local_fs")]
    open_repository_button: ViewHandle<ActionButton>,
    pub active_pane_group: Option<ViewHandle<PaneGroup>>,
    #[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
    working_directories_model: ModelHandle<WorkingDirectoriesModel>,
    display_mode: RightDrawerDisplayMode,
    pin_display_mode_button: ViewHandle<ActionButton>,
    maximize_button: ViewHandle<ActionButton>,
    code_review_state: Option<CodeReviewState>,
    #[cfg(feature = "local_fs")]
    code_review_session_env: Option<CodeReviewSessionEnv>,
    #[cfg(feature = "local_fs")]
    drawer_files: HashMap<EntityId, DrawerFileState>,
    #[cfg(feature = "local_fs")]
    drawer_file_back_stack: HashMap<EntityId, Vec<DrawerFileRequest>>,
    #[cfg(feature = "local_fs")]
    drawer_file_forward_stack: HashMap<EntityId, Vec<DrawerFileRequest>>,
    next_webview_id: u64,
    drawer_webs: HashMap<EntityId, DrawerWebState>,
    #[cfg(feature = "local_fs")]
    drawer_shells: HashMap<EntityId, DrawerShellState>,
    #[cfg(feature = "local_fs")]
    pending_save_button: ViewHandle<ActionButton>,
    #[cfg(feature = "local_fs")]
    pending_discard_button: ViewHandle<ActionButton>,
    #[cfg(feature = "local_fs")]
    pending_cancel_button: ViewHandle<ActionButton>,
    #[cfg(feature = "local_fs")]
    shell_close_confirm_button: ViewHandle<ActionButton>,
    #[cfg(feature = "local_fs")]
    shell_close_cancel_button: ViewHandle<ActionButton>,
    is_agent_management_view_open: bool,
    panel_position: super::PanelPosition,
}

impl RightPanelView {
    pub fn init(app: &mut AppContext) {
        use warpui::keymap::macros::*;

        app.register_editable_bindings([EditableBinding::new(
            "workspace:toggle_maximize_code_review_panel",
            "Toggle Maximize Code Review Panel",
            RightPanelAction::ToggleMaximize,
        )
        .with_enabled(|| cfg!(feature = "local_fs"))
        .with_context_predicate(id!("RightPanelView"))
        .with_custom_action(CustomAction::ToggleMaximizePane)]);
    }

    pub fn new(
        working_directories_model: ModelHandle<WorkingDirectoriesModel>,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        let resizable_data_handle = ResizableData::handle(ctx);
        let resizable_state_handle = match resizable_data_handle
            .as_ref(ctx)
            .get_handle(ctx.window_id(), ModalType::RightPanelWidth)
        {
            Some(handle) => handle,
            None => {
                report_error!("Couldn't retrieve Right panel resizable state handle.");
                resizable_state_handle(600.0)
            }
        };

        let code_review_state = if cfg!(feature = "local_fs") {
            Some(CodeReviewState::new(ctx))
        } else {
            None
        };

        ctx.subscribe_to_model(&working_directories_model, move |me, _, event, ctx| {
            me.handle_working_directories_event(event, ctx)
        });

        // Recompute terminal availability when CLI agent sessions start or end.
        ctx.subscribe_to_model(&CLIAgentSessionsModel::handle(ctx), |me, _, _, ctx| {
            me.recompute_terminal_availability(ctx);
        });

        // Recompute terminal availability when AI is toggled on or off, so the
        // send button and tooltip update immediately.
        ctx.subscribe_to_model(&AISettings::handle(ctx), |me, _, event, ctx| {
            if matches!(event, AISettingsChangedEvent::IsAnyAIEnabled { .. }) {
                me.recompute_terminal_availability(ctx);
            }
        });

        let display_mode = RightDrawerDisplayMode::default();
        let pin_display_mode_button =
            ctx.add_typed_action_view(|_| Self::build_display_mode_button(display_mode));

        let maximize_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("", PaneHeaderTheme)
                .with_icon(Icon::Maximize)
                .with_tooltip("Maximize")
                .with_tooltip_keybinding("workspace:toggle_maximize_code_review_panel")
                .with_tooltip_positioning_provider(Arc::new(MenuPositioning::BelowInputBox))
                .on_click(|ctx| ctx.dispatch_typed_action(RightPanelAction::ToggleMaximize))
        });

        #[cfg(feature = "local_fs")]
        let open_repository_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Open repository", NakedTheme)
                .with_size(ButtonSize::Small)
                .with_tooltip("Navigate to a repo and initialize it for coding")
                .with_tooltip_alignment(TooltipAlignment::Center)
                .on_click(|ctx| ctx.dispatch_typed_action(RightPanelAction::OpenRepository))
        });

        #[cfg(feature = "local_fs")]
        let pending_save_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Save", PrimaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(RightPanelAction::ResolvePendingDrawerSave)
                })
        });

        #[cfg(feature = "local_fs")]
        let pending_discard_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Discard", SecondaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(RightPanelAction::ResolvePendingDrawerDiscard)
                })
        });

        #[cfg(feature = "local_fs")]
        let pending_cancel_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Cancel", NakedTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(RightPanelAction::ResolvePendingDrawerCancel)
                })
        });

        #[cfg(feature = "local_fs")]
        let shell_close_confirm_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Close shell", DangerSecondaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(RightPanelAction::ConfirmPendingShellClose)
                })
        });

        #[cfg(feature = "local_fs")]
        let shell_close_cancel_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Cancel", SecondaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(RightPanelAction::CancelPendingShellClose)
                })
        });

        let window_id = ctx.window_id();
        if ctx.supports_embedded_webview(window_id) {
            let (tx, rx) = futures::channel::mpsc::unbounded::<()>();
            ctx.set_webview_state_changed_callback(
                window_id,
                Box::new(move || {
                    let _ = tx.unbounded_send(());
                }),
            );
            let _ = ctx.spawn_stream_local(rx, |_me, (), ctx| ctx.notify(), |_me, _ctx| {});

            #[cfg(feature = "local_fs")]
            {
                let (link_tx, link_rx) = futures::channel::mpsc::unbounded::<(u64, String)>();
                ctx.set_webview_link_clicked_callback(
                    window_id,
                    Box::new(move |webview_id, url| {
                        let _ = link_tx.unbounded_send((webview_id, url));
                    }),
                );
                let _ = ctx.spawn_stream_local(
                    link_rx,
                    |me, (webview_id, url), ctx| {
                        me.handle_webview_link_clicked(webview_id, url, ctx);
                    },
                    |_me, _ctx| {},
                );
            }
        }

        #[cfg(feature = "local_fs")]
        if ctx.has_singleton_model::<FileModel>() {
            ctx.subscribe_to_model(&FileModel::handle(ctx), |me, _, event, ctx| {
                me.handle_file_model_event(event, ctx);
            });
        }

        #[cfg(feature = "local_fs")]
        ctx.subscribe_to_model(&Appearance::handle(ctx), |me, _, event, ctx| {
            if matches!(event, AppearanceEvent::ThemeChanged) {
                me.refresh_markdown_previews_for_theme(ctx);
            }
        });

        Self {
            window_id,
            resizable_state_handle,
            close_button_mouse_state: Default::default(),
            file_navigation_button_mouse_state: Default::default(),
            web_back_button_mouse_state: Default::default(),
            web_forward_button_mouse_state: Default::default(),
            web_reload_button_mouse_state: Default::default(),
            web_copy_url_button_mouse_state: Default::default(),
            web_open_external_button_mouse_state: Default::default(),
            #[cfg(feature = "local_fs")]
            open_repository_button,
            active_pane_group: None,
            working_directories_model,
            display_mode,
            pin_display_mode_button,
            maximize_button,
            code_review_state,
            #[cfg(feature = "local_fs")]
            code_review_session_env: None,
            #[cfg(feature = "local_fs")]
            drawer_files: HashMap::new(),
            #[cfg(feature = "local_fs")]
            drawer_file_back_stack: HashMap::new(),
            #[cfg(feature = "local_fs")]
            drawer_file_forward_stack: HashMap::new(),
            next_webview_id: 1,
            drawer_webs: HashMap::new(),
            #[cfg(feature = "local_fs")]
            drawer_shells: HashMap::new(),
            #[cfg(feature = "local_fs")]
            pending_save_button,
            #[cfg(feature = "local_fs")]
            pending_discard_button,
            #[cfg(feature = "local_fs")]
            pending_cancel_button,
            #[cfg(feature = "local_fs")]
            shell_close_confirm_button,
            #[cfg(feature = "local_fs")]
            shell_close_cancel_button,
            is_agent_management_view_open: false,
            panel_position: super::PanelPosition::Right,
        }
    }

    fn build_display_mode_button(display_mode: RightDrawerDisplayMode) -> ActionButton {
        let (icon, tooltip) = match display_mode {
            RightDrawerDisplayMode::Overlay => (Icon::Pin, "Dock drawer side-by-side"),
            RightDrawerDisplayMode::Docked => (Icon::PinFilled, "Switch drawer to overlay"),
        };
        ActionButton::new("", PaneHeaderTheme)
            .with_icon(icon)
            .with_tooltip(tooltip)
            .with_tooltip_positioning_provider(Arc::new(MenuPositioning::BelowInputBox))
            .on_click(|ctx| ctx.dispatch_typed_action(RightPanelAction::ToggleDisplayMode))
    }

    pub fn display_mode(&self) -> RightDrawerDisplayMode {
        self.display_mode
    }

    pub fn effective_width(&self, window_width: f32) -> f32 {
        let min_width = MIN_SIDEBAR_WIDTH;
        let max_width = (window_width * MAX_SIDEBAR_WIDTH_RATIO).max(min_width);
        let raw_width = self
            .resizable_state_handle
            .lock()
            .map(|state| state.size())
            .unwrap_or(600.0);
        raw_width.clamp(min_width, max_width)
    }

    pub fn toggle_display_mode(&mut self, ctx: &mut ViewContext<Self>) {
        self.display_mode = self.display_mode.toggled();
        let next_mode = self.display_mode;
        self.pin_display_mode_button.update(ctx, |button, ctx| {
            *button = Self::build_display_mode_button(next_mode);
            ctx.notify();
        });
        ctx.emit(RightPanelEvent::ToggleDisplayMode);
        ctx.notify();
    }

    fn active_panel_mode(&self, app: &AppContext) -> RightPanelMode {
        self.active_pane_group
            .as_ref()
            .map(|pg| pg.as_ref(app).right_panel_mode)
            .unwrap_or(RightPanelMode::CodeReview)
    }

    fn active_drawer_web(&self) -> Option<&DrawerWebState> {
        let pane_group_id = self.active_pane_group.as_ref()?.id();
        self.drawer_webs.get(&pane_group_id)
    }

    pub fn open_url_in_drawer(
        &mut self,
        pane_group_id: EntityId,
        url: String,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        #[cfg(feature = "local_fs")]
        if self.active_panel_mode(ctx) == RightPanelMode::FileViewer
            && let Some(state) = self.drawer_files.get_mut(&pane_group_id)
            && state.has_unsaved_changes(ctx)
        {
            state.pending_action = Some(PendingDrawerAction::SwitchToWebUrl(url));
            ctx.notify();
            return false;
        }

        #[cfg(feature = "local_fs")]
        if self.active_panel_mode(ctx) == RightPanelMode::Shell
            && let Some(shell) = self.drawer_shells.get_mut(&pane_group_id)
        {
            if shell.running_command(ctx).is_some() {
                shell.pending_close = Some(PendingShellCloseAction::SwitchToWebUrl(url));
                ctx.notify();
                return false;
            }
            self.destroy_drawer_shell(pane_group_id, ctx);
        }

        self.load_url_in_drawer_now(pane_group_id, url, ctx);
        true
    }

    fn load_url_in_drawer_now(
        &mut self,
        pane_group_id: EntityId,
        url: String,
        ctx: &mut ViewContext<Self>,
    ) {
        let webview_id = if let Some(existing) = self.drawer_webs.get_mut(&pane_group_id) {
            existing.initial_url = url.clone();
            existing.webview_id
        } else {
            let webview_id = self.next_webview_id;
            self.next_webview_id = self.next_webview_id.saturating_add(1);
            self.drawer_webs.insert(
                pane_group_id,
                DrawerWebState {
                    webview_id,
                    initial_url: url.clone(),
                },
            );
            webview_id
        };

        ctx.webview_load_url(self.window_id, webview_id, &url);
        ctx.notify();
    }

    pub fn destroy_drawer_web(&mut self, pane_group_id: EntityId, ctx: &mut ViewContext<Self>) {
        if let Some(removed) = self.drawer_webs.remove(&pane_group_id) {
            ctx.webview_destroy(self.window_id, removed.webview_id);
            ctx.notify();
        }
    }

    fn active_webview_id(&self, app: &AppContext) -> Option<u64> {
        match self.active_panel_mode(app) {
            RightPanelMode::WebBrowser => self.active_drawer_web().map(|web| web.webview_id),
            #[cfg(feature = "local_fs")]
            RightPanelMode::FileViewer => match &self.active_drawer_file()?.content {
                DrawerFileContent::HtmlPreview { webview_id, .. }
                | DrawerFileContent::MarkdownPreview { webview_id, .. }
                | DrawerFileContent::ImagePreview { webview_id, .. } => Some(*webview_id),
                DrawerFileContent::Code { .. } | DrawerFileContent::Markdown { .. } => None,
            },
            #[cfg(not(feature = "local_fs"))]
            RightPanelMode::FileViewer => None,
            RightPanelMode::CodeReview | RightPanelMode::Shell => None,
        }
    }

    fn active_web_url(&self, app: &AppContext) -> Option<String> {
        let (webview_id, fallback_url) = match self.active_panel_mode(app) {
            RightPanelMode::WebBrowser => {
                let web = self.active_drawer_web()?;
                (web.webview_id, &web.initial_url)
            }
            #[cfg(feature = "local_fs")]
            RightPanelMode::FileViewer => match &self.active_drawer_file()?.content {
                DrawerFileContent::HtmlPreview {
                    webview_id,
                    file_url,
                    ..
                } => (*webview_id, file_url),
                DrawerFileContent::ImagePreview { file_url, .. } => {
                    return (!file_url.is_empty()).then(|| file_url.clone());
                }
                DrawerFileContent::Code { .. }
                | DrawerFileContent::Markdown { .. }
                | DrawerFileContent::MarkdownPreview { .. } => {
                    return None;
                }
            },
            #[cfg(not(feature = "local_fs"))]
            RightPanelMode::FileViewer => return None,
            RightPanelMode::CodeReview | RightPanelMode::Shell => return None,
        };
        let live_url = app.webview_state(self.window_id, webview_id).url;
        if live_url.is_empty() {
            Some(fallback_url.clone())
        } else {
            Some(live_url)
        }
    }

    /// Whether the active tab's drawer is in web browser mode and currently on `url`.
    pub fn is_browsing_url(&self, url: &str, app: &AppContext) -> bool {
        self.active_panel_mode(app) == RightPanelMode::WebBrowser
            && self.active_web_url(app).as_deref() == Some(url)
    }

    #[cfg(feature = "local_fs")]
    fn active_drawer_file(&self) -> Option<&DrawerFileState> {
        let pane_group_id = self.active_pane_group.as_ref()?.id();
        self.drawer_files.get(&pane_group_id)
    }

    #[cfg(feature = "local_fs")]
    fn active_drawer_shell(&self) -> Option<&DrawerShellState> {
        let pane_group_id = self.active_pane_group.as_ref()?.id();
        self.drawer_shells.get(&pane_group_id)
    }

    /// Spawns a fresh interactive shell in the right drawer for `pane_group`.
    /// Returns `false` if deferred behind an unsaved-changes confirmation prompt
    /// for an active file drawer.
    #[cfg(feature = "local_fs")]
    pub fn open_shell_in_drawer(
        &mut self,
        pane_group: &ViewHandle<PaneGroup>,
        cwd: Option<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        let pane_group_id = pane_group.id();
        if self.active_panel_mode(ctx) == RightPanelMode::FileViewer
            && let Some(state) = self.drawer_files.get_mut(&pane_group_id)
            && state.has_unsaved_changes(ctx)
        {
            state.pending_action = Some(PendingDrawerAction::SwitchToShell { cwd });
            ctx.notify();
            return false;
        }

        self.spawn_drawer_shell_now(pane_group, cwd, ctx);
        true
    }

    #[cfg(feature = "local_fs")]
    fn spawn_drawer_shell_now(
        &mut self,
        pane_group: &ViewHandle<PaneGroup>,
        cwd: Option<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) {
        let pane_group_id = pane_group.id();
        self.clear_drawer_file(pane_group_id, ctx);
        self.destroy_drawer_web(pane_group_id, ctx);
        self.destroy_drawer_shell(pane_group_id, ctx);

        let drawer_width = self
            .resizable_state_handle
            .lock()
            .map(|state| state.size())
            .unwrap_or(600.)
            .max(MIN_SIDEBAR_WIDTH);
        let window_height = ctx
            .window_bounds(&self.window_id)
            .map(|bounds| bounds.height())
            .unwrap_or(720.)
            .max(240.);
        let initial_size = vec2f(drawer_width, window_height);

        let (terminal_view, terminal_manager) = pane_group.update(ctx, |pg, pg_ctx| {
            pg.create_drawer_shell_session(cwd.clone(), initial_size, pg_ctx)
        });

        let shell_terminal_id = terminal_view.id();
        ctx.subscribe_to_view(&terminal_view, move |me, _, event, ctx| {
            if matches!(event, TerminalEvent::Exited) {
                let matches_current = me
                    .drawer_shells
                    .get(&pane_group_id)
                    .is_some_and(|shell| shell.terminal_view.id() == shell_terminal_id);
                if matches_current {
                    me.destroy_drawer_shell(pane_group_id, ctx);
                    if me
                        .active_pane_group
                        .as_ref()
                        .is_some_and(|pg| pg.id() == pane_group_id)
                        && me.active_panel_mode(ctx) == RightPanelMode::Shell
                    {
                        ctx.emit(RightPanelEvent::ClosePanel);
                    }
                }
            }
        });

        terminal_view.update(ctx, |view, ctx| {
            view.focus_for_drawer(ctx);
        });

        self.drawer_shells.insert(
            pane_group_id,
            DrawerShellState {
                _terminal_manager: terminal_manager,
                terminal_view,
                initial_cwd: cwd,
                pending_close: None,
            },
        );
        ctx.notify();
    }

    #[cfg(feature = "local_fs")]
    pub fn destroy_drawer_shell(&mut self, pane_group_id: EntityId, ctx: &mut ViewContext<Self>) {
        if self.drawer_shells.remove(&pane_group_id).is_some() {
            ctx.notify();
        }
    }

    #[cfg(feature = "local_fs")]
    fn confirm_pending_shell_close(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id()) else {
            return;
        };
        let pending = self
            .drawer_shells
            .get_mut(&pane_group_id)
            .and_then(|state| state.pending_close.take());
        let Some(pending) = pending else {
            return;
        };

        self.destroy_drawer_shell(pane_group_id, ctx);
        match pending {
            PendingShellCloseAction::CloseDrawer => {
                ctx.emit(RightPanelEvent::ClosePanel);
            }
            PendingShellCloseAction::SwitchToCodeReview {
                repo_path,
                diff_state_model,
            } => {
                self.open_code_review(repo_path, diff_state_model, ctx);
                ctx.emit(RightPanelEvent::ModeChanged(RightPanelMode::CodeReview));
            }
            PendingShellCloseAction::SwitchToFile(request) => {
                self.replace_drawer_file_now(pane_group_id, request, ctx);
                ctx.emit(RightPanelEvent::ModeChanged(RightPanelMode::FileViewer));
            }
            PendingShellCloseAction::SwitchToWebUrl(url) => {
                self.load_url_in_drawer_now(pane_group_id, url, ctx);
                ctx.emit(RightPanelEvent::ModeChanged(RightPanelMode::WebBrowser));
            }
        }
    }

    #[cfg(feature = "local_fs")]
    fn cancel_pending_shell_close(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id()) else {
            return;
        };
        if let Some(state) = self.drawer_shells.get_mut(&pane_group_id) {
            state.pending_close = None;
            let terminal_view = state.terminal_view.clone();
            terminal_view.update(ctx, |view, ctx| {
                view.focus_for_drawer(ctx);
            });
            ctx.notify();
        }
    }

    #[cfg(feature = "local_fs")]
    pub fn peek_drawer_file_for_promotion(
        &self,
        pane_group_id: EntityId,
    ) -> Option<DrawerFileRequest> {
        self.drawer_files
            .get(&pane_group_id)
            .map(DrawerFileState::to_request)
    }

    #[cfg(feature = "local_fs")]
    fn cleanup_drawer_file_content(&self, content: DrawerFileContent, ctx: &mut ViewContext<Self>) {
        match content {
            DrawerFileContent::Code { code_view, .. } => {
                code_view.update(ctx, |view, ctx| {
                    view.cleanup_all_tabs(ctx);
                });
            }
            DrawerFileContent::HtmlPreview { webview_id, .. }
            | DrawerFileContent::ImagePreview { webview_id, .. } => {
                ctx.webview_destroy(self.window_id, webview_id);
            }
            DrawerFileContent::MarkdownPreview {
                webview_id,
                file_id,
                ..
            } => {
                if let Some(file_id) = file_id
                    && ctx.has_singleton_model::<FileModel>()
                {
                    let file_model = FileModel::handle(ctx);
                    file_model.update(ctx, |model, ctx| {
                        model.cancel(file_id);
                        model.unsubscribe(file_id, ctx);
                    });
                }
                ctx.webview_destroy(self.window_id, webview_id);
            }
            DrawerFileContent::Markdown { .. } => {}
        }
    }

    #[cfg(feature = "local_fs")]
    pub fn clear_drawer_file(&mut self, pane_group_id: EntityId, ctx: &mut ViewContext<Self>) {
        self.drawer_file_back_stack.remove(&pane_group_id);
        self.drawer_file_forward_stack.remove(&pane_group_id);
        if let Some(removed) = self.drawer_files.remove(&pane_group_id) {
            self.cleanup_drawer_file_content(removed.content, ctx);
            ctx.notify();
        }
    }

    #[cfg(feature = "local_fs")]
    fn load_markdown_into_webview(
        window_id: WindowId,
        webview_id: u64,
        markdown: &str,
        title: &str,
        base_and_root: (&str, &str),
        fragment: Option<&str>,
        app: &AppContext,
    ) {
        let (base_url, allowed_root) = base_and_root;
        let theme = MarkdownThemeColors::from_appearance(Appearance::as_ref(app));
        let html = render_markdown_document(markdown, title, fragment, &theme);
        app.webview_load_html(window_id, webview_id, &html, base_url, allowed_root);
    }

    #[cfg(feature = "local_fs")]
    fn handle_file_model_event(&mut self, event: &FileModelEvent, ctx: &mut ViewContext<Self>) {
        let target_id = event.file_id();
        let window_id = self.window_id;
        for state in self.drawer_files.values_mut() {
            let title = display_name_with_host(&state.location, ctx);
            let DrawerFileContent::MarkdownPreview {
                webview_id,
                file_id: Some(id),
                last_markdown,
                base_url,
                allowed_root,
                pending_fragment,
                ..
            } = &mut state.content
            else {
                continue;
            };
            if *id != target_id {
                continue;
            }
            match event {
                FileModelEvent::FileLoaded { content, .. }
                | FileModelEvent::FileUpdated { content, .. } => {
                    *last_markdown = content.clone();
                    let frag = pending_fragment.take();
                    Self::load_markdown_into_webview(
                        window_id,
                        *webview_id,
                        last_markdown,
                        &title,
                        (base_url, allowed_root),
                        frag.as_deref(),
                        ctx,
                    );
                    ctx.notify();
                }
                FileModelEvent::FailedToLoad { error, .. } => {
                    let fallback = format!("**Could not read `{title}`**\n\n```\n{error}\n```");
                    Self::load_markdown_into_webview(
                        window_id,
                        *webview_id,
                        &fallback,
                        &title,
                        (base_url, allowed_root),
                        None,
                        ctx,
                    );
                    ctx.notify();
                }
                FileModelEvent::FileSaved { .. } | FileModelEvent::FailedToSave { .. } => {}
            }
            break;
        }
    }

    #[cfg(feature = "local_fs")]
    fn load_image_into_webview(
        window_id: WindowId,
        webview_id: u64,
        location: &LocalOrRemotePath,
        image_url: &str,
        allowed_root: &str,
        reload_generation: u64,
        app: &AppContext,
    ) {
        if image_url.is_empty() {
            return;
        }
        let title = display_name_with_host(location, app);
        let (is_video, format_label, file_size_bytes) = location
            .to_local_path()
            .map(|p| {
                let size = std::fs::metadata(p).ok().map(|m| m.len());
                (is_video_file(p), image_format_label(p), size)
            })
            .unwrap_or_else(|| (false, "MEDIA".to_owned(), None));
        let theme = MarkdownThemeColors::from_appearance(Appearance::as_ref(app));
        let html = if is_video {
            render_video_preview_document(
                image_url,
                &title,
                &format_label,
                file_size_bytes,
                reload_generation,
                &theme,
            )
        } else {
            render_image_preview_document(
                image_url,
                &title,
                &format_label,
                file_size_bytes,
                reload_generation,
                &theme,
            )
        };
        app.webview_load_html(window_id, webview_id, &html, image_url, allowed_root);
    }

    #[cfg(feature = "local_fs")]
    fn refresh_markdown_previews_for_theme(&self, ctx: &mut ViewContext<Self>) {
        for state in self.drawer_files.values() {
            match &state.content {
                DrawerFileContent::MarkdownPreview {
                    webview_id,
                    last_markdown,
                    base_url,
                    allowed_root,
                    ..
                } if !last_markdown.is_empty() => {
                    let title = display_name_with_host(&state.location, ctx);
                    Self::load_markdown_into_webview(
                        self.window_id,
                        *webview_id,
                        last_markdown,
                        &title,
                        (base_url, allowed_root),
                        None,
                        ctx,
                    );
                }
                DrawerFileContent::ImagePreview {
                    webview_id,
                    image_url,
                    allowed_root,
                    reload_generation,
                    ..
                } => {
                    Self::load_image_into_webview(
                        self.window_id,
                        *webview_id,
                        &state.location,
                        image_url,
                        allowed_root,
                        *reload_generation,
                        ctx,
                    );
                }
                DrawerFileContent::Code { .. }
                | DrawerFileContent::Markdown { .. }
                | DrawerFileContent::MarkdownPreview { .. }
                | DrawerFileContent::HtmlPreview { .. } => {}
            }
        }
    }

    #[cfg(feature = "local_fs")]
    fn handle_webview_link_clicked(
        &mut self,
        webview_id: u64,
        url: String,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some((pane_group_id, current_request, current_session)) =
            self.drawer_files.iter().find_map(|(&pg_id, state)| {
                if let DrawerFileContent::MarkdownPreview {
                    webview_id: id,
                    session,
                    ..
                } = &state.content
                    && *id == webview_id
                {
                    Some((pg_id, state.to_request(), session.clone()))
                } else {
                    None
                }
            })
        else {
            return;
        };

        if let Some((target_path, fragment)) = local_path_and_fragment_from_warpx_url(&url) {
            if target_path.is_dir() {
                ctx.open_file_path_in_explorer(&target_path);
                return;
            }
            let next_request = if is_markdown_file(&target_path)
                && !is_jupyter_notebook_file(&target_path)
            {
                Some(DrawerFileRequest {
                    location: LocalOrRemotePath::Local(target_path.clone()),
                    kind: DrawerFileTargetKind::MarkdownPreview {
                        session: current_session,
                        code_source: Some(CodeSource::Link {
                            path: target_path,
                            range_start: None,
                            range_end: None,
                        }),
                        fragment,
                    },
                })
            } else if is_html_file(&target_path) {
                Some(DrawerFileRequest {
                    location: LocalOrRemotePath::Local(target_path.clone()),
                    kind: DrawerFileTargetKind::HtmlPreview {
                        code_source: CodeSource::Link {
                            path: target_path,
                            range_start: None,
                            range_end: None,
                        },
                        initial_url: None,
                    },
                })
            } else if is_previewable_media_file(&target_path) {
                let code_source =
                    is_file_openable_in_warp(&target_path).map(|_| CodeSource::Link {
                        path: target_path.clone(),
                        range_start: None,
                        range_end: None,
                    });
                Some(DrawerFileRequest {
                    location: LocalOrRemotePath::Local(target_path),
                    kind: DrawerFileTargetKind::ImagePreview { code_source },
                })
            } else if target_path.is_file() && is_file_openable_in_warp(&target_path).is_some() {
                Some(DrawerFileRequest {
                    location: LocalOrRemotePath::Local(target_path.clone()),
                    kind: DrawerFileTargetKind::Code {
                        source: CodeSource::Link {
                            path: target_path,
                            range_start: None,
                            range_end: None,
                        },
                        line_col: None,
                    },
                })
            } else if target_path.exists() {
                ctx.open_file_path_in_explorer(&target_path);
                None
            } else {
                None
            };

            if let Some(next_request) = next_request {
                self.drawer_file_back_stack
                    .entry(pane_group_id)
                    .or_default()
                    .push(current_request);
                self.drawer_file_forward_stack.remove(&pane_group_id);
                self.open_file_in_drawer(pane_group_id, next_request, ctx);
            }
            return;
        }

        if is_http_or_https_url(&url) {
            if *GeneralSettings::as_ref(ctx).open_links_in_drawer {
                ctx.emit(RightPanelEvent::OpenWebUrl(url));
            } else {
                ctx.open_url(&url);
            }
        }
    }

    #[cfg(feature = "local_fs")]
    fn drawer_has_back_history(&self) -> bool {
        let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id()) else {
            return false;
        };
        self.drawer_file_back_stack
            .get(&pane_group_id)
            .is_some_and(|s| !s.is_empty())
    }

    #[cfg(feature = "local_fs")]
    fn drawer_has_forward_history(&self) -> bool {
        let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id()) else {
            return false;
        };
        self.drawer_file_forward_stack
            .get(&pane_group_id)
            .is_some_and(|s| !s.is_empty())
    }

    #[cfg(feature = "local_fs")]
    pub fn has_unsaved_drawer_changes(&self, pane_group_id: EntityId, app: &AppContext) -> bool {
        self.drawer_files
            .get(&pane_group_id)
            .is_some_and(|state| state.has_unsaved_changes(app))
    }

    #[cfg(feature = "local_fs")]
    fn build_drawer_file_state(
        &mut self,
        pane_group_id: EntityId,
        request: DrawerFileRequest,
        ctx: &mut ViewContext<Self>,
    ) -> DrawerFileState {
        let location = request.location.clone();
        let content = match request.kind {
            DrawerFileTargetKind::Code { source, line_col } => {
                let code_view =
                    ctx.add_typed_action_view(|ctx| CodeView::new(source.clone(), line_col, ctx));
                ctx.subscribe_to_view(&code_view, move |me, _, event, ctx| match event {
                    CodeViewEvent::UnsavedStateChanged
                    | CodeViewEvent::TabChanged { .. }
                    | CodeViewEvent::FileOpened { .. } => {
                        ctx.notify();
                    }
                    CodeViewEvent::Pane(PaneEvent::ReplaceWithFilePane {
                        path,
                        source,
                        scroll_fraction,
                    }) => {
                        let session = ActiveSession::as_ref(ctx).session(ctx.window_id());
                        if path
                            .to_local_path()
                            .is_some_and(|p| is_markdown_file(p) && !is_jupyter_notebook_file(p))
                            && ctx.supports_embedded_webview(me.window_id)
                        {
                            let next_request = DrawerFileRequest {
                                location: path.clone(),
                                kind: DrawerFileTargetKind::MarkdownPreview {
                                    session,
                                    code_source: source.clone(),
                                    fragment: None,
                                },
                            };
                            me.open_file_in_drawer(pane_group_id, next_request, ctx);
                            return;
                        }
                        let next_request = DrawerFileRequest {
                            location: path.clone(),
                            kind: DrawerFileTargetKind::Markdown {
                                session,
                                code_source: source.clone(),
                            },
                        };
                        me.replace_drawer_file_now(pane_group_id, next_request, ctx);
                        if let Some(fraction) = scroll_fraction
                            && let Some(DrawerFileState {
                                content: DrawerFileContent::Markdown { notebook_view, .. },
                                ..
                            }) = me.drawer_files.get(&pane_group_id)
                        {
                            let fraction = fraction.into_inner();
                            notebook_view.update(ctx, |view, _| {
                                view.set_pending_scroll_fraction(Some(fraction));
                            });
                        }
                    }
                    CodeViewEvent::OpenLspLogs { log_path } => {
                        ctx.emit(RightPanelEvent::OpenLspLogs {
                            log_path: log_path.clone(),
                        });
                    }
                    CodeViewEvent::Pane(_) | CodeViewEvent::RunTabConfigSkill { .. } => {}
                });
                let html_mode_toggle = if ctx.supports_embedded_webview(self.window_id)
                    && location
                        .to_local_path()
                        .is_some_and(|p| is_html_file(p) || is_previewable_media_file(p))
                {
                    let is_html = location.to_local_path().is_some_and(is_html_file);
                    let toggle = ctx.add_typed_action_view(|ctx| {
                        MarkdownToggleView::new(MarkdownDisplayMode::Raw, ctx)
                    });
                    let location_for_toggle = location.clone();
                    let source_for_toggle = source.clone();
                    ctx.subscribe_to_view(&toggle, move |me, _, event, ctx| {
                        let MarkdownToggleEvent::ModeSelected(mode) = event;
                        if *mode == MarkdownDisplayMode::Rendered {
                            let kind = if is_html {
                                DrawerFileTargetKind::HtmlPreview {
                                    code_source: source_for_toggle.clone(),
                                    initial_url: None,
                                }
                            } else {
                                DrawerFileTargetKind::ImagePreview {
                                    code_source: Some(source_for_toggle.clone()),
                                }
                            };
                            let next_request = DrawerFileRequest {
                                location: location_for_toggle.clone(),
                                kind,
                            };
                            me.open_file_in_drawer(pane_group_id, next_request, ctx);
                        }
                    });
                    Some(toggle)
                } else {
                    None
                };
                DrawerFileContent::Code {
                    code_view,
                    source,
                    line_col,
                    html_mode_toggle,
                }
            }
            DrawerFileTargetKind::Markdown {
                session,
                code_source,
            } => {
                let notebook_view = ctx.add_typed_action_view(|ctx| {
                    let mut view = FileNotebookView::new(ctx);
                    view.set_code_source(code_source.clone());
                    view.open(location.clone(), session.clone(), ctx);
                    view
                });
                ctx.subscribe_to_view(&notebook_view, move |me, _, event, ctx| match event {
                    FileNotebookEvent::Pane(PaneEvent::ReplaceWithCodePane {
                        path,
                        source,
                        scroll_fraction,
                    }) => {
                        let resolved_source =
                            source.clone().unwrap_or_else(|| CodeSource::FileTree {
                                location: path.clone(),
                            });
                        let next_request = DrawerFileRequest {
                            location: path.clone(),
                            kind: DrawerFileTargetKind::Code {
                                source: resolved_source,
                                line_col: None,
                            },
                        };
                        me.replace_drawer_file_now(pane_group_id, next_request, ctx);
                        if let Some(fraction) = scroll_fraction
                            && let Some(DrawerFileState {
                                content: DrawerFileContent::Code { code_view, .. },
                                ..
                            }) = me.drawer_files.get(&pane_group_id)
                        {
                            let fraction = fraction.into_inner();
                            code_view.update(ctx, |view, ctx| {
                                view.set_pending_scroll_fraction(fraction, ctx);
                            });
                        }
                    }
                    FileNotebookEvent::FileLoaded | FileNotebookEvent::TitleUpdated => {
                        ctx.notify();
                    }
                    FileNotebookEvent::OpenFileWithTarget {
                        path,
                        target,
                        line_col,
                    } => {
                        ctx.emit(RightPanelEvent::OpenFileWithTarget {
                            path: path.clone(),
                            target: target.clone(),
                            line_col: *line_col,
                        });
                    }
                    FileNotebookEvent::Pane(_) | FileNotebookEvent::RunWorkflow { .. } => {}
                });
                DrawerFileContent::Markdown {
                    notebook_view,
                    session,
                    code_source,
                }
            }
            DrawerFileTargetKind::MarkdownPreview {
                session,
                code_source,
                fragment,
            } => {
                let webview_id = self.next_webview_id;
                self.next_webview_id = self.next_webview_id.saturating_add(1);
                let base_url = location
                    .to_local_path()
                    .and_then(local_markdown_base_url)
                    .unwrap_or_default();
                let allowed_root = location
                    .to_local_path()
                    .and_then(allowed_root_for_local_markdown)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let file_id = location.to_local_path().and_then(|local_path| {
                    ctx.has_singleton_model::<FileModel>().then(|| {
                        FileModel::handle(ctx)
                            .update(ctx, |model, ctx| model.open(local_path, true, ctx))
                    })
                });
                let mode_toggle = ctx.add_typed_action_view(|ctx| {
                    MarkdownToggleView::new(MarkdownDisplayMode::Rendered, ctx)
                });
                let location_for_toggle = location.clone();
                let resolved_source = code_source.clone().unwrap_or_else(|| CodeSource::FileTree {
                    location: location.clone(),
                });
                ctx.subscribe_to_view(&mode_toggle, move |me, _, event, ctx| {
                    let MarkdownToggleEvent::ModeSelected(mode) = event;
                    if *mode == MarkdownDisplayMode::Raw {
                        let next_request = DrawerFileRequest {
                            location: location_for_toggle.clone(),
                            kind: DrawerFileTargetKind::Code {
                                source: resolved_source.clone(),
                                line_col: None,
                            },
                        };
                        me.replace_drawer_file_now(pane_group_id, next_request, ctx);
                    }
                });
                DrawerFileContent::MarkdownPreview {
                    webview_id,
                    file_id,
                    last_markdown: String::new(),
                    base_url,
                    allowed_root,
                    pending_fragment: fragment,
                    session,
                    code_source,
                    mode_toggle,
                }
            }
            DrawerFileTargetKind::HtmlPreview {
                code_source,
                initial_url,
            } => {
                let webview_id = self.next_webview_id;
                self.next_webview_id = self.next_webview_id.saturating_add(1);
                let file_url = initial_url
                    .or_else(|| location.to_local_path().and_then(file_url_for_local_path))
                    .unwrap_or_default();
                if !file_url.is_empty() {
                    ctx.webview_load_url(self.window_id, webview_id, &file_url);
                }
                let mode_toggle = ctx.add_typed_action_view(|ctx| {
                    MarkdownToggleView::new(MarkdownDisplayMode::Rendered, ctx)
                });
                let location_for_toggle = location.clone();
                let source_for_toggle = code_source.clone();
                ctx.subscribe_to_view(&mode_toggle, move |me, _, event, ctx| {
                    let MarkdownToggleEvent::ModeSelected(mode) = event;
                    if *mode == MarkdownDisplayMode::Raw {
                        let next_request = DrawerFileRequest {
                            location: location_for_toggle.clone(),
                            kind: DrawerFileTargetKind::Code {
                                source: source_for_toggle.clone(),
                                line_col: None,
                            },
                        };
                        me.replace_drawer_file_now(pane_group_id, next_request, ctx);
                    }
                });
                DrawerFileContent::HtmlPreview {
                    webview_id,
                    file_url,
                    code_source,
                    mode_toggle,
                }
            }
            DrawerFileTargetKind::ImagePreview { code_source } => {
                let webview_id = self.next_webview_id;
                self.next_webview_id = self.next_webview_id.saturating_add(1);
                let file_url = location
                    .to_local_path()
                    .and_then(file_url_for_local_path)
                    .unwrap_or_default();
                let image_url = location
                    .to_local_path()
                    .and_then(local_markdown_base_url)
                    .unwrap_or_default();
                let allowed_root = location
                    .to_local_path()
                    .and_then(allowed_root_for_local_image)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let reload_generation = 0;
                Self::load_image_into_webview(
                    self.window_id,
                    webview_id,
                    &location,
                    &image_url,
                    &allowed_root,
                    reload_generation,
                    ctx,
                );
                let mode_toggle = code_source.as_ref().map(|source| {
                    let toggle = ctx.add_typed_action_view(|ctx| {
                        MarkdownToggleView::new(MarkdownDisplayMode::Rendered, ctx)
                    });
                    let location_for_toggle = location.clone();
                    let source_for_toggle = source.clone();
                    ctx.subscribe_to_view(&toggle, move |me, _, event, ctx| {
                        let MarkdownToggleEvent::ModeSelected(mode) = event;
                        if *mode == MarkdownDisplayMode::Raw {
                            let next_request = DrawerFileRequest {
                                location: location_for_toggle.clone(),
                                kind: DrawerFileTargetKind::Code {
                                    source: source_for_toggle.clone(),
                                    line_col: None,
                                },
                            };
                            me.replace_drawer_file_now(pane_group_id, next_request, ctx);
                        }
                    });
                    toggle
                });
                DrawerFileContent::ImagePreview {
                    webview_id,
                    file_url,
                    image_url,
                    allowed_root,
                    reload_generation,
                    code_source,
                    mode_toggle,
                }
            }
        };

        DrawerFileState {
            location,
            content,
            pending_action: None,
        }
    }

    #[cfg(feature = "local_fs")]
    fn focus_drawer_content(content: &DrawerFileContent, ctx: &mut ViewContext<Self>) {
        match content {
            DrawerFileContent::Code { code_view, .. } => {
                code_view.update(ctx, |view, ctx| view.focus(ctx));
            }
            DrawerFileContent::Markdown { notebook_view, .. } => {
                ctx.focus(notebook_view);
            }
            DrawerFileContent::MarkdownPreview { .. }
            | DrawerFileContent::HtmlPreview { .. }
            | DrawerFileContent::ImagePreview { .. } => {}
        }
    }

    #[cfg(feature = "local_fs")]
    fn replace_drawer_file_now(
        &mut self,
        pane_group_id: EntityId,
        request: DrawerFileRequest,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some(previous) = self.drawer_files.remove(&pane_group_id) {
            self.cleanup_drawer_file_content(previous.content, ctx);
        }

        let new_state = self.build_drawer_file_state(pane_group_id, request, ctx);
        Self::focus_drawer_content(&new_state.content, ctx);
        self.drawer_files.insert(pane_group_id, new_state);
        ctx.notify();
    }

    /// Opens a file inside the single reused right drawer for `pane_group_id`.
    /// When the currently loaded file has unsaved changes, defers the switch and
    /// prompts the user to save or discard instead of overwriting edits.
    #[cfg(feature = "local_fs")]
    pub fn open_file_in_drawer(
        &mut self,
        pane_group_id: EntityId,
        request: DrawerFileRequest,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        if self.active_panel_mode(ctx) == RightPanelMode::Shell
            && let Some(shell) = self.drawer_shells.get_mut(&pane_group_id)
        {
            if shell.running_command(ctx).is_some() {
                shell.pending_close = Some(PendingShellCloseAction::SwitchToFile(request));
                ctx.notify();
                return false;
            }
            self.destroy_drawer_shell(pane_group_id, ctx);
        }

        if let Some(existing) = self.drawer_files.get_mut(&pane_group_id) {
            if existing.location == request.location {
                let same_kind = matches!(
                    (&existing.content, &request.kind),
                    (
                        DrawerFileContent::Code { .. },
                        DrawerFileTargetKind::Code { .. }
                    ) | (
                        DrawerFileContent::Markdown { .. },
                        DrawerFileTargetKind::Markdown { .. }
                    ) | (
                        DrawerFileContent::MarkdownPreview { .. },
                        DrawerFileTargetKind::MarkdownPreview { .. }
                    ) | (
                        DrawerFileContent::HtmlPreview { .. },
                        DrawerFileTargetKind::HtmlPreview { .. }
                    ) | (
                        DrawerFileContent::ImagePreview { .. },
                        DrawerFileTargetKind::ImagePreview { .. }
                    )
                );
                if same_kind {
                    existing.pending_action = None;
                    match (&mut existing.content, &request.kind) {
                        (
                            DrawerFileContent::Code {
                                code_view,
                                line_col: stored_line_col,
                                ..
                            },
                            DrawerFileTargetKind::Code {
                                line_col: Some(lc), ..
                            },
                        ) => {
                            *stored_line_col = Some(*lc);
                            code_view.update(ctx, |view, ctx| view.jump_to_line_col(*lc, ctx));
                        }
                        (
                            DrawerFileContent::MarkdownPreview {
                                webview_id,
                                last_markdown,
                                base_url,
                                allowed_root,
                                ..
                            },
                            DrawerFileTargetKind::MarkdownPreview { fragment, .. },
                        ) => {
                            let title = display_name_with_host(&existing.location, ctx);
                            if let Some(local_path) = existing.location.to_local_path()
                                && let Ok(fresh) = std::fs::read_to_string(local_path)
                            {
                                *last_markdown = fresh;
                            }
                            if !last_markdown.is_empty() {
                                Self::load_markdown_into_webview(
                                    self.window_id,
                                    *webview_id,
                                    last_markdown,
                                    &title,
                                    (base_url, allowed_root),
                                    fragment.as_deref(),
                                    ctx,
                                );
                            }
                        }
                        (
                            DrawerFileContent::HtmlPreview {
                                webview_id,
                                file_url,
                                ..
                            },
                            DrawerFileTargetKind::HtmlPreview { initial_url, .. },
                        ) => {
                            if let Some(next_url) = initial_url
                                && next_url != file_url
                            {
                                *file_url = next_url.clone();
                                ctx.webview_load_url(self.window_id, *webview_id, file_url);
                            } else {
                                ctx.webview_reload(self.window_id, *webview_id);
                            }
                        }
                        (
                            DrawerFileContent::ImagePreview {
                                webview_id,
                                image_url,
                                allowed_root,
                                reload_generation,
                                ..
                            },
                            DrawerFileTargetKind::ImagePreview { .. },
                        ) => {
                            *reload_generation = reload_generation.saturating_add(1);
                            Self::load_image_into_webview(
                                self.window_id,
                                *webview_id,
                                &existing.location,
                                image_url,
                                allowed_root,
                                *reload_generation,
                                ctx,
                            );
                        }
                        _ => {}
                    }
                    let content_ref = &self.drawer_files[&pane_group_id].content;
                    Self::focus_drawer_content(content_ref, ctx);
                    ctx.notify();
                    return true;
                }
            }

            if existing.has_unsaved_changes(ctx) {
                existing.pending_action = Some(PendingDrawerAction::SwitchToFile(request));
                ctx.notify();
                return true;
            }
        }

        self.replace_drawer_file_now(pane_group_id, request, ctx);
        true
    }

    /// Requests closing the right panel, prompting first if a drawer file has unsaved changes
    /// or a drawer shell has a running command.
    pub fn request_close_panel(&mut self, ctx: &mut ViewContext<Self>) {
        #[cfg(feature = "local_fs")]
        match self.active_panel_mode(ctx) {
            RightPanelMode::FileViewer => {
                if let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id())
                    && let Some(state) = self.drawer_files.get_mut(&pane_group_id)
                    && state.has_unsaved_changes(ctx)
                {
                    state.pending_action = Some(PendingDrawerAction::CloseDrawer);
                    ctx.notify();
                    return;
                }
            }
            RightPanelMode::Shell => {
                if let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id())
                    && let Some(shell) = self.drawer_shells.get_mut(&pane_group_id)
                {
                    if shell.running_command(ctx).is_some() {
                        shell.pending_close = Some(PendingShellCloseAction::CloseDrawer);
                        ctx.notify();
                        return;
                    }
                    self.destroy_drawer_shell(pane_group_id, ctx);
                }
            }
            RightPanelMode::CodeReview | RightPanelMode::WebBrowser => {}
        }
        ctx.emit(RightPanelEvent::ClosePanel);
    }

    /// Attempts to switch the drawer to Code Review mode. Returns `false` if deferred
    /// behind an unsaved-changes or running-shell confirmation prompt.
    #[cfg(feature = "local_fs")]
    pub fn request_open_code_review(
        &mut self,
        repo_path: Option<LocalOrRemotePath>,
        diff_state_model: ModelHandle<DiffStateModel>,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        if self.active_panel_mode(ctx) == RightPanelMode::FileViewer
            && let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id())
            && let Some(state) = self.drawer_files.get_mut(&pane_group_id)
            && state.has_unsaved_changes(ctx)
        {
            state.pending_action = Some(PendingDrawerAction::SwitchToCodeReview {
                repo_path,
                diff_state_model,
            });
            ctx.notify();
            return false;
        }

        if self.active_panel_mode(ctx) == RightPanelMode::Shell
            && let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id())
            && let Some(shell) = self.drawer_shells.get_mut(&pane_group_id)
        {
            if shell.running_command(ctx).is_some() {
                shell.pending_close = Some(PendingShellCloseAction::SwitchToCodeReview {
                    repo_path,
                    diff_state_model,
                });
                ctx.notify();
                return false;
            }
            self.destroy_drawer_shell(pane_group_id, ctx);
        }

        self.open_code_review(repo_path, diff_state_model, ctx);
        true
    }

    #[cfg(feature = "local_fs")]
    fn execute_pending_drawer_action(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(pane_group) = self.active_pane_group.clone() else {
            return;
        };
        let pane_group_id = pane_group.id();
        let pending = self
            .drawer_files
            .get_mut(&pane_group_id)
            .and_then(|state| state.pending_action.take());
        let Some(pending) = pending else {
            return;
        };

        match pending {
            PendingDrawerAction::SwitchToFile(request) => {
                self.replace_drawer_file_now(pane_group_id, request, ctx);
            }
            PendingDrawerAction::CloseDrawer => {
                self.clear_drawer_file(pane_group_id, ctx);
                ctx.emit(RightPanelEvent::ClosePanel);
            }
            PendingDrawerAction::SwitchToCodeReview {
                repo_path,
                diff_state_model,
            } => {
                self.clear_drawer_file(pane_group_id, ctx);
                self.open_code_review(repo_path, diff_state_model, ctx);
                ctx.emit(RightPanelEvent::ModeChanged(RightPanelMode::CodeReview));
            }
            PendingDrawerAction::SwitchToWebUrl(url) => {
                self.clear_drawer_file(pane_group_id, ctx);
                self.load_url_in_drawer_now(pane_group_id, url, ctx);
                ctx.emit(RightPanelEvent::ModeChanged(RightPanelMode::WebBrowser));
            }
            PendingDrawerAction::SwitchToShell { cwd } => {
                self.spawn_drawer_shell_now(&pane_group, cwd, ctx);
                ctx.emit(RightPanelEvent::ModeChanged(RightPanelMode::Shell));
            }
        }
    }

    #[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
    pub fn focus_active_content(&self, ctx: &mut ViewContext<Self>) {
        #[cfg(feature = "local_fs")]
        match self.active_panel_mode(ctx) {
            RightPanelMode::FileViewer => {
                if let Some(state) = self.active_drawer_file() {
                    Self::focus_drawer_content(&state.content, ctx);
                }
                return;
            }
            RightPanelMode::Shell => {
                if let Some(shell) = self.active_drawer_shell() {
                    shell.terminal_view.update(ctx, |view, ctx| {
                        view.focus_for_drawer(ctx);
                    });
                }
                return;
            }
            RightPanelMode::CodeReview | RightPanelMode::WebBrowser => {}
        }
        self.focus_active_code_review_view(ctx);
    }

    pub fn set_agent_management_view_open(&mut self, is_open: bool, ctx: &mut ViewContext<Self>) {
        self.is_agent_management_view_open = is_open;
        ctx.notify();
    }

    pub fn set_panel_position(
        &mut self,
        position: super::PanelPosition,
        ctx: &mut ViewContext<Self>,
    ) {
        self.panel_position = position;
        ctx.notify();
    }

    #[cfg(feature = "local_fs")]
    pub fn update_session_env(
        &mut self,
        is_remote: bool,
        is_wsl: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        self.code_review_session_env = Some(CodeReviewSessionEnv { is_remote, is_wsl });
        ctx.notify();
    }

    pub fn selected_repo_path(&self) -> Option<&LocalOrRemotePath> {
        self.code_review_state
            .as_ref()
            .and_then(|s| s.selected_repo_path.as_ref())
    }

    #[cfg(feature = "local_fs")]
    pub fn update_selected_repo(
        &mut self,
        repo_path: LocalOrRemotePath,
        ctx: &mut ViewContext<Self>,
    ) {
        self.handle_action(
            &RightPanelAction::SelectRepo {
                repo_path,
                from_dropdown: false,
            },
            ctx,
        );
    }

    fn handle_working_directories_event(
        &mut self,
        event: &WorkingDirectoriesEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        match event {
            WorkingDirectoriesEvent::RepositoriesChanged {
                pane_group_id,
                repositories,
            } => {
                let Some(active_pane_group) = &self.active_pane_group else {
                    return;
                };
                if active_pane_group.id() != *pane_group_id {
                    return;
                }
                let old_selected = self
                    .code_review_state
                    .as_ref()
                    .and_then(|s| s.selected_repo_path.clone());

                if let Some(state) = self.code_review_state.as_mut() {
                    let working_directories_model = self.working_directories_model.clone();
                    state.set_available_repos(
                        repositories.clone(),
                        &working_directories_model,
                        ctx,
                    );
                }

                let new_selected = self
                    .code_review_state
                    .as_ref()
                    .and_then(|s| s.selected_repo_path.clone());

                // Only close the old view if the selection actually changed.
                if old_selected != new_selected
                    && let Some(old_path) = &old_selected
                {
                    self.close_code_review_view(*pane_group_id, old_path, ctx);
                }

                if let Some(path) = &new_selected {
                    self.ensure_code_review_view_exists(path, ctx);
                }

                self.recompute_terminal_availability(ctx);
                ctx.notify();
            }
            WorkingDirectoriesEvent::FocusedRepoChanged {
                pane_group_id,
                repository_terminal_map: _,
                focused_repo,
            } => {
                let Some(active_pane_group) = &self.active_pane_group else {
                    return;
                };
                if active_pane_group.id() != *pane_group_id {
                    return;
                }

                // When the focused terminal changes repos (via CD or pane focus),
                // update the dropdown to match the focused terminal's repo
                if let Some(state) = self.code_review_state.as_mut() {
                    state.set_focused_repo(focused_repo.clone(), ctx);
                }

                self.recompute_terminal_availability(ctx);
                ctx.notify();
            }
            WorkingDirectoriesEvent::RepoStatsChanged { pane_group_id } => {
                let Some(active_pane_group) = &self.active_pane_group else {
                    return;
                };
                if active_pane_group.id() != *pane_group_id {
                    return;
                }
                let is_panel_open = active_pane_group.as_ref(ctx).right_panel_open;
                let has_manual_selection = self
                    .working_directories_model
                    .as_ref(ctx)
                    .get_selected_review_repo(*pane_group_id)
                    .is_some();
                let working_directories_model = self.working_directories_model.clone();
                if let Some(state) = self.code_review_state.as_mut() {
                    state.refresh_repo_stats(
                        &working_directories_model,
                        !is_panel_open && !has_manual_selection,
                        ctx,
                    );
                }
                ctx.notify();
            }
            WorkingDirectoriesEvent::DirectoriesChanged { .. } => {}
        }
    }

    pub fn set_active_pane_group(
        &mut self,
        pane_group: ViewHandle<PaneGroup>,
        working_directories_model: &ModelHandle<WorkingDirectoriesModel>,
        ctx: &mut ViewContext<Self>,
    ) {
        let pane_group_id = pane_group.id();

        // Subscribe to pane group events so we can recompute terminal
        // availability when terminal state changes (e.g. command
        // starts/finishes).
        ctx.subscribe_to_view(&pane_group, |me, _, event, ctx| {
            if matches!(event, PaneGroupEvent::TerminalViewStateChanged) {
                me.recompute_terminal_availability(ctx);
            }
        });

        self.active_pane_group = Some(pane_group);

        if let Some(state) = &mut self.code_review_state {
            let (active_repositories, saved_selection) =
                working_directories_model.read(ctx, |model, _| {
                    let repos: Vec<LocalOrRemotePath> = model
                        .most_recent_repositories_for_pane_group(pane_group_id)
                        .map(|repos| repos.collect())
                        .unwrap_or_default();
                    let saved = model.get_selected_review_repo(pane_group_id).cloned();
                    (repos, saved)
                });

            // Replace the carried-over selection from a different pane group
            // with whatever was saved for this pane group (if anything). This
            // ensures `set_available_repos` either keeps the saved selection
            // (when it's still in the repo list) or falls back to auto-selecting
            // the first repo, instead of preserving the previous tab's repo.
            state.selected_repo_path = saved_selection;
            state.set_available_repos(active_repositories, working_directories_model, ctx);
        }

        let selected = self
            .code_review_state
            .as_ref()
            .and_then(|s| s.selected_repo_path.clone());

        if let Some(selected) = &selected {
            self.ensure_code_review_view_exists(selected, ctx);
        }

        let is_maximized = self.is_maximized(ctx);
        self.set_maximized(is_maximized, ctx);

        ctx.notify();
    }

    #[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
    /// Will only update repo_path if one is not already set
    pub fn open_code_review(
        &mut self,
        repo_path: Option<LocalOrRemotePath>,
        diff_state_model: ModelHandle<DiffStateModel>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(repo_dropdown_state) = &mut self.code_review_state else {
            return;
        };
        let (Some(repo_path), Some(active_pane_group)) = (&repo_path, &self.active_pane_group)
        else {
            return;
        };
        if repo_path.is_remote() && !FeatureFlag::RemoteCodeReview.is_enabled() {
            return;
        }
        let pane_group_id = active_pane_group.id();

        if repo_dropdown_state.selected_repo_path.is_none() {
            let working_directories_model = self.working_directories_model.clone();
            repo_dropdown_state.set_selected_repo(
                repo_path.clone(),
                &working_directories_model,
                ctx,
            );
        }
        // Check if we already have a cached CodeReviewView
        let working_directories_model = self.working_directories_model.clone();
        let existing_view = working_directories_model
            .as_ref(ctx)
            .get_code_review_view(pane_group_id, repo_path);
        if let Some(view) = existing_view {
            view.update(ctx, |view, ctx| {
                view.on_open(ctx);
            });
            self.recompute_terminal_availability(ctx);
        } else if let Some(view) =
            self.create_code_review_view(repo_path, diff_state_model.clone(), pane_group_id, ctx)
        {
            view.update(ctx, |view, ctx| {
                view.on_open(ctx);
            });
            self.recompute_terminal_availability(ctx);
        };
        ctx.notify();
    }

    /// Closes the CodeReviewView for the given pane group and repo path (if any)
    /// by calling on_close. This stops event subscriptions and background work.
    fn close_code_review_view(
        &self,
        pane_group_id: EntityId,
        repo_path: &LocalOrRemotePath,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some(code_review_view) = self
            .working_directories_model
            .as_ref(ctx)
            .get_code_review_view(pane_group_id, repo_path)
        {
            code_review_view.update(ctx, |view, ctx| {
                view.on_close(ctx);
            });
        }
    }

    /// Closes the currently active CodeReviewView (if any) by calling on_close.
    fn close_active_code_review_view(&self, ctx: &mut ViewContext<Self>) {
        let Some(state) = &self.code_review_state else {
            return;
        };
        let (Some(repo_path), Some(pane_group)) =
            (&state.selected_repo_path, &self.active_pane_group)
        else {
            return;
        };
        self.close_code_review_view(pane_group.id(), repo_path, ctx);
    }

    #[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
    pub fn close_code_review(&mut self, ctx: &mut ViewContext<Self>) {
        self.close_active_code_review_view(ctx);

        // Views are cached in WorkingDirectoriesModel, so we just update the UI state
        if let Some(code_review_state) = &mut self.code_review_state {
            code_review_state.selected_repo_path = None;
        }
        ctx.notify();
    }

    fn render_repo_dropdown(&self) -> Option<Box<dyn Element>> {
        let Some(state) = &self.code_review_state else {
            return None;
        };
        if state.available_repos.len() <= 1 {
            return None;
        }
        Some(
            Container::new(
                ConstrainedBox::new(ChildView::new(&state.dropdown).finish())
                    .with_max_width(300.)
                    .finish(),
            )
            .with_margin_right(4.)
            .finish(),
        )
    }

    fn close_button(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let ui_builder = appearance.ui_builder().clone();
        let tooltip_keybinding =
            keybinding_name_to_display_string(TOGGLE_RIGHT_PANEL_BINDING_NAME, app);

        let tooltip = if let Some(keybinding) = tooltip_keybinding {
            ui_builder
                .tool_tip_with_sublabel("Close panel".to_string(), keybinding)
                .build()
                .finish()
        } else {
            ui_builder
                .tool_tip("Close panel".to_string())
                .build()
                .finish()
        };

        let icon_color = appearance
            .theme()
            .sub_text_color(appearance.theme().background());
        icon_button_with_color(
            appearance,
            icons::Icon::X,
            false,
            self.close_button_mouse_state.clone(),
            icon_color,
        )
        .with_tooltip(move || tooltip)
        .build()
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(RightPanelAction::ClosePanel);
        })
        .with_cursor(Cursor::PointingHand)
        .finish()
    }

    fn render_display_mode_button(&self) -> Box<dyn Element> {
        ConstrainedBox::new(ChildView::new(&self.pin_display_mode_button).finish())
            .with_height(warp_core::ui::icons::ICON_DIMENSIONS)
            .with_width(warp_core::ui::icons::ICON_DIMENSIONS)
            .finish()
    }

    fn render_simple_header(
        &self,
        close_button: Box<dyn Element>,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let left_spacer = Box::new(Shrinkable::new(1.0, Empty::new().finish()));
        let mut right_controls = Vec::new();
        if !self.is_maximized(app) {
            right_controls.push(self.render_display_mode_button());
        }
        right_controls.push(close_button);
        Container::new(
            ConstrainedBox::new(
                Flex::row()
                    .with_child(left_spacer)
                    .with_children(right_controls)
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .finish(),
            )
            .with_height(PANE_HEADER_HEIGHT)
            .finish(),
        )
        .with_padding_left(16.)
        .with_padding_right(HEADER_EDGE_PADDING)
        .finish()
    }

    #[cfg(feature = "local_fs")]
    fn render_unsaved_changes_banner(
        &self,
        state: &DrawerFileState,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        let pending = state.pending_action.as_ref()?;
        let current_name = display_name_with_host(&state.location, app);
        let message = match pending {
            PendingDrawerAction::SwitchToFile(next) => {
                let next_name = display_name_with_host(&next.location, app);
                format!("Unsaved changes in {current_name}. Save before opening {next_name}?")
            }
            PendingDrawerAction::CloseDrawer => {
                format!("Unsaved changes in {current_name}. Save before closing?")
            }
            PendingDrawerAction::SwitchToCodeReview { .. } => {
                format!("Unsaved changes in {current_name}. Save before opening Code Review?")
            }
            PendingDrawerAction::SwitchToWebUrl(_) => {
                format!("Unsaved changes in {current_name}. Save before opening web page?")
            }
            PendingDrawerAction::SwitchToShell { .. } => {
                format!("Unsaved changes in {current_name}. Save before opening shell?")
            }
        };

        let theme = appearance.theme();
        let text_color = theme.foreground();
        let bg_color = theme.surface_2();
        let border_color = theme.outline();

        let actions = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Container::new(ChildView::new(&self.pending_save_button).finish())
                    .with_margin_right(6.)
                    .finish(),
            )
            .with_child(
                Container::new(ChildView::new(&self.pending_discard_button).finish())
                    .with_margin_right(6.)
                    .finish(),
            )
            .with_child(ChildView::new(&self.pending_cancel_button).finish())
            .finish();

        let content = Flex::row()
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Shrinkable::new(
                    1.0,
                    Container::new(
                        Text::new_inline(
                            message,
                            appearance.ui_font_family(),
                            appearance.ui_font_size(),
                        )
                        .with_color(text_color.into())
                        .finish(),
                    )
                    .with_margin_right(10.)
                    .finish(),
                )
                .finish(),
            )
            .with_child(actions)
            .finish();

        Some(
            Container::new(content)
                .with_background(bg_color)
                .with_border(Border::bottom(1.0).with_border_fill(border_color))
                .with_horizontal_padding(CONTENT_LEFT_MARGIN)
                .with_vertical_padding(8.)
                .finish(),
        )
    }

    fn render_webview_nav_buttons(
        &self,
        web_state: &warpui::platform::WebViewState,
        appearance: &Appearance,
    ) -> [Box<dyn Element>; 3] {
        let theme = appearance.theme();
        let sub_text_color = theme.sub_text_color(theme.background());
        let disabled_color =
            warp_core::ui::color::coloru_with_opacity(sub_text_color.into_solid(), 35);
        let ui_builder = appearance.ui_builder();

        let back_tooltip = ui_builder.tool_tip("Back".to_string()).build().finish();
        let back_btn = icon_button_with_color(
            appearance,
            icons::Icon::ArrowLeft,
            false,
            self.web_back_button_mouse_state.clone(),
            if web_state.can_go_back {
                sub_text_color
            } else {
                disabled_color.into()
            },
        )
        .with_tooltip(move || back_tooltip)
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(RightPanelAction::WebGoBack);
        })
        .with_cursor(if web_state.can_go_back {
            Cursor::PointingHand
        } else {
            Cursor::Arrow
        })
        .finish();

        let forward_tooltip = ui_builder.tool_tip("Forward".to_string()).build().finish();
        let forward_btn = icon_button_with_color(
            appearance,
            icons::Icon::ArrowRight,
            false,
            self.web_forward_button_mouse_state.clone(),
            if web_state.can_go_forward {
                sub_text_color
            } else {
                disabled_color.into()
            },
        )
        .with_tooltip(move || forward_tooltip)
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(RightPanelAction::WebGoForward);
        })
        .with_cursor(if web_state.can_go_forward {
            Cursor::PointingHand
        } else {
            Cursor::Arrow
        })
        .finish();

        let reload_tooltip = ui_builder.tool_tip("Reload".to_string()).build().finish();
        let reload_btn = icon_button_with_color(
            appearance,
            icons::Icon::Refresh,
            false,
            self.web_reload_button_mouse_state.clone(),
            sub_text_color,
        )
        .with_tooltip(move || reload_tooltip)
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(RightPanelAction::WebReload);
        })
        .with_cursor(Cursor::PointingHand)
        .finish();

        [back_btn, forward_btn, reload_btn]
    }

    fn render_webview_open_external_button(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let sub_text_color = theme.sub_text_color(theme.background());
        let external_tooltip = appearance
            .ui_builder()
            .tool_tip("Open in external browser".to_string())
            .build()
            .finish();
        icon_button_with_color(
            appearance,
            icons::Icon::LinkExternal,
            false,
            self.web_open_external_button_mouse_state.clone(),
            sub_text_color,
        )
        .with_tooltip(move || external_tooltip)
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(RightPanelAction::WebOpenExternal);
        })
        .with_cursor(Cursor::PointingHand)
        .finish()
    }

    #[cfg(feature = "local_fs")]
    fn render_file_viewer_header(
        &self,
        state: &DrawerFileState,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let bg = theme.background();
        let text_color = theme.foreground();
        let sub_text_color = theme.sub_text_color(bg);
        let accent_color = theme.accent().into_solid();

        let file_name = display_name_with_host(&state.location, app);
        let full_path = display_path_with_host(&state.location, true, app);
        let file_icon = icon_from_file_path(&file_name, appearance, ItemHighlightState::Default);

        let preview_web_state = match &state.content {
            DrawerFileContent::HtmlPreview { webview_id, .. }
            | DrawerFileContent::MarkdownPreview { webview_id, .. }
            | DrawerFileContent::ImagePreview { webview_id, .. } => {
                let mut web_state = app.webview_state(self.window_id, *webview_id);
                web_state.can_go_back = web_state.can_go_back || self.drawer_has_back_history();
                web_state.can_go_forward =
                    web_state.can_go_forward || self.drawer_has_forward_history();
                Some(web_state)
            }
            DrawerFileContent::Code { .. } | DrawerFileContent::Markdown { .. } => None,
        };
        let show_external_browser = matches!(
            state.content,
            DrawerFileContent::HtmlPreview { .. } | DrawerFileContent::ImagePreview { .. }
        );
        let show_history_only_nav = preview_web_state.is_none()
            && (self.drawer_has_back_history() || self.drawer_has_forward_history());

        let mut left_section = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max);

        if let Some(web_state) = &preview_web_state {
            let [back_btn, forward_btn, reload_btn] =
                self.render_webview_nav_buttons(web_state, appearance);
            left_section.add_child(back_btn);
            left_section.add_child(forward_btn);
            left_section.add_child(Container::new(reload_btn).with_margin_right(6.).finish());
        } else if show_history_only_nav {
            let history_state = warpui::platform::WebViewState {
                can_go_back: self.drawer_has_back_history(),
                can_go_forward: self.drawer_has_forward_history(),
                ..Default::default()
            };
            let [back_btn, forward_btn, _] =
                self.render_webview_nav_buttons(&history_state, appearance);
            left_section.add_child(back_btn);
            left_section.add_child(Container::new(forward_btn).with_margin_right(6.).finish());
        }

        left_section.add_child(
            Container::new(
                ConstrainedBox::new(file_icon)
                    .with_width(16.)
                    .with_height(16.)
                    .finish(),
            )
            .with_margin_right(6.)
            .finish(),
        );

        left_section.add_child(
            Container::new(
                Text::new_inline(
                    file_name.clone(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_style(Properties::default().weight(Weight::Semibold))
                .with_color(text_color.into())
                .finish(),
            )
            .with_margin_right(6.)
            .finish(),
        );

        if state.shows_unsaved_indicator(app) {
            left_section.add_child(
                Container::new(
                    ConstrainedBox::new(
                        Rect::new()
                            .with_background_color(accent_color)
                            .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
                            .finish(),
                    )
                    .with_width(7.)
                    .with_height(7.)
                    .finish(),
                )
                .with_margin_right(8.)
                .finish(),
            );
        }

        let secondary_label = if preview_web_state.as_ref().is_some_and(|s| s.is_loading) {
            format!("Loading · {full_path}")
        } else if full_path != file_name {
            full_path
        } else {
            String::new()
        };
        if !secondary_label.is_empty() {
            left_section.add_child(
                Shrinkable::new(
                    1.0,
                    Text::new_inline(
                        secondary_label,
                        appearance.ui_font_family(),
                        appearance.ui_font_size() - 1.,
                    )
                    .with_color(sub_text_color.into())
                    .finish(),
                )
                .finish(),
            );
        }

        let mode_toggle = match &state.content {
            DrawerFileContent::Code {
                code_view,
                html_mode_toggle,
                ..
            } => code_view
                .as_ref(app)
                .markdown_mode_segmented_control()
                .or(html_mode_toggle.as_ref()),
            DrawerFileContent::Markdown { notebook_view, .. } => {
                notebook_view.as_ref(app).markdown_mode_segmented_control()
            }
            DrawerFileContent::MarkdownPreview { mode_toggle, .. }
            | DrawerFileContent::HtmlPreview { mode_toggle, .. } => Some(mode_toggle),
            DrawerFileContent::ImagePreview { mode_toggle, .. } => mode_toggle.as_ref(),
        };

        let mut right_section = Vec::new();
        if let Some(toggle) = mode_toggle {
            right_section.push(
                Container::new(ChildView::new(toggle).finish())
                    .with_margin_right(6.)
                    .finish(),
            );
        }
        if show_external_browser {
            right_section.push(self.render_webview_open_external_button(appearance));
        }
        if !self.is_maximized(app) {
            right_section.push(self.render_display_mode_button());
        }
        right_section.push(self.render_maximize_pane_button());
        right_section.push(self.close_button(appearance, app));

        Container::new(
            ConstrainedBox::new(
                Flex::row()
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Clipped::new(Shrinkable::new(1.0, left_section.finish()).finish()).finish(),
                    )
                    .with_children(right_section)
                    .finish(),
            )
            .with_height(PANE_HEADER_HEIGHT)
            .finish(),
        )
        .with_border(Border::bottom(1.0).with_border_fill(theme.outline()))
        .with_padding_left(CONTENT_LEFT_MARGIN)
        .with_padding_right(CONTENT_RIGHT_MARGIN)
        .finish()
    }

    #[cfg(feature = "local_fs")]
    fn render_file_viewer_content(
        &self,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let Some(state) = self.active_drawer_file() else {
            let close_button = self.close_button(appearance, app);
            return Flex::column()
                .with_child(self.render_simple_header(close_button, app))
                .with_child(Shrinkable::new(1.0, Empty::new().finish()).finish())
                .finish();
        };

        let header = self.render_file_viewer_header(state, appearance, app);
        let body = match &state.content {
            DrawerFileContent::Code { code_view, .. } => ChildView::new(code_view).finish(),
            DrawerFileContent::Markdown { notebook_view, .. } => {
                ChildView::new(notebook_view).finish()
            }
            DrawerFileContent::MarkdownPreview { webview_id, .. }
            | DrawerFileContent::HtmlPreview { webview_id, .. }
            | DrawerFileContent::ImagePreview { webview_id, .. } => {
                NativeWebViewSurface::new(*webview_id).finish()
            }
        };

        let mut column = Flex::column().with_child(header);
        if let Some(banner) = self.render_unsaved_changes_banner(state, appearance, app) {
            column.add_child(banner);
        }
        column.add_child(Shrinkable::new(1.0, body).finish());
        column.finish()
    }

    fn render_web_browser_header(
        &self,
        web: &DrawerWebState,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let bg = theme.background();
        let text_color = theme.foreground();
        let sub_text_color = theme.sub_text_color(bg);
        let ui_builder = appearance.ui_builder();

        let web_state = app.webview_state(self.window_id, web.webview_id);
        let active_url = if web_state.url.is_empty() {
            web.initial_url.clone()
        } else {
            web_state.url.clone()
        };
        let display_title = if !web_state.title.is_empty() {
            web_state.title.clone()
        } else {
            url::Url::parse(&active_url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_else(|| active_url.clone())
        };

        let [back_btn, forward_btn, reload_btn] =
            self.render_webview_nav_buttons(&web_state, appearance);

        let copy_tooltip = ui_builder.tool_tip("Copy URL".to_string()).build().finish();
        let copy_btn = icon_button_with_color(
            appearance,
            icons::Icon::Copy,
            false,
            self.web_copy_url_button_mouse_state.clone(),
            sub_text_color,
        )
        .with_tooltip(move || copy_tooltip)
        .build()
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(RightPanelAction::WebCopyUrl);
        })
        .with_cursor(Cursor::PointingHand)
        .finish();

        let external_btn = self.render_webview_open_external_button(appearance);

        let mut left_section = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max);
        left_section.add_child(back_btn);
        left_section.add_child(forward_btn);
        left_section.add_child(Container::new(reload_btn).with_margin_right(6.).finish());
        left_section.add_child(
            Container::new(
                Text::new_inline(
                    display_title.clone(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_style(Properties::default().weight(Weight::Semibold))
                .with_color(text_color.into())
                .finish(),
            )
            .with_margin_right(8.)
            .finish(),
        );

        let secondary_label = if web_state.is_loading {
            format!("Loading · {active_url}")
        } else if active_url != display_title {
            active_url
        } else {
            String::new()
        };
        if !secondary_label.is_empty() {
            left_section.add_child(
                Shrinkable::new(
                    1.0,
                    Text::new_inline(
                        secondary_label,
                        appearance.ui_font_family(),
                        appearance.ui_font_size() - 1.,
                    )
                    .with_color(sub_text_color.into())
                    .finish(),
                )
                .finish(),
            );
        }

        let mut right_section = Vec::new();
        right_section.push(copy_btn);
        right_section.push(external_btn);
        if !self.is_maximized(app) {
            right_section.push(self.render_display_mode_button());
        }
        right_section.push(self.render_maximize_pane_button());
        right_section.push(self.close_button(appearance, app));

        Container::new(
            ConstrainedBox::new(
                Flex::row()
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Clipped::new(Shrinkable::new(1.0, left_section.finish()).finish()).finish(),
                    )
                    .with_children(right_section)
                    .finish(),
            )
            .with_height(PANE_HEADER_HEIGHT)
            .finish(),
        )
        .with_border(Border::bottom(1.0).with_border_fill(theme.outline()))
        .with_padding_left(CONTENT_LEFT_MARGIN)
        .with_padding_right(CONTENT_RIGHT_MARGIN)
        .finish()
    }

    fn render_web_browser_content(
        &self,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let Some(web) = self.active_drawer_web() else {
            let close_button = self.close_button(appearance, app);
            return Flex::column()
                .with_child(self.render_simple_header(close_button, app))
                .with_child(Shrinkable::new(1.0, Empty::new().finish()).finish())
                .finish();
        };

        let header = self.render_web_browser_header(web, appearance, app);
        Flex::column()
            .with_child(header)
            .with_child(
                Shrinkable::new(1.0, NativeWebViewSurface::new(web.webview_id).finish()).finish(),
            )
            .finish()
    }

    #[cfg(feature = "local_fs")]
    fn render_shell_header(
        &self,
        shell: &DrawerShellState,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let bg = theme.background();
        let text_color = theme.foreground();
        let sub_text_color = theme.sub_text_color(bg);

        let mut left_section = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(
                Container::new(
                    ConstrainedBox::new(Icon::Terminal.to_warpui_icon(sub_text_color).finish())
                        .with_width(14.)
                        .with_height(14.)
                        .finish(),
                )
                .with_margin_right(8.)
                .finish(),
            )
            .with_child(
                Text::new_inline(
                    "Shell".to_string(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(text_color.into())
                .with_style(Properties::default().weight(Weight::Semibold))
                .finish(),
            );

        if let Some(cwd) = shell.display_cwd(app) {
            left_section.add_child(
                Shrinkable::new(
                    1.0,
                    Container::new(
                        Clipped::new(
                            Text::new_inline(
                                cwd,
                                appearance.ui_font_family(),
                                (appearance.ui_font_size() - 1.).max(11.),
                            )
                            .with_color(sub_text_color.into())
                            .finish(),
                        )
                        .finish(),
                    )
                    .with_margin_left(8.)
                    .finish(),
                )
                .finish(),
            );
        }

        let mut right_section = Vec::new();
        if !self.is_maximized(app) {
            right_section.push(self.render_display_mode_button());
        }
        right_section.push(self.render_maximize_pane_button());
        right_section.push(self.close_button(appearance, app));

        Container::new(
            ConstrainedBox::new(
                Flex::row()
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Clipped::new(Shrinkable::new(1.0, left_section.finish()).finish()).finish(),
                    )
                    .with_children(right_section)
                    .finish(),
            )
            .with_height(PANE_HEADER_HEIGHT)
            .finish(),
        )
        .with_border(Border::bottom(1.0).with_border_fill(theme.outline()))
        .with_padding_left(CONTENT_LEFT_MARGIN)
        .with_padding_right(CONTENT_RIGHT_MARGIN)
        .finish()
    }

    #[cfg(feature = "local_fs")]
    fn render_shell_close_confirmation_modal(
        &self,
        shell: &DrawerShellState,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let running_command = shell.running_command(app);
        let message = format_shell_close_confirmation_message(running_command.as_deref());

        let dialog = Dialog::new(
            "Close shell?".into(),
            Some(message),
            UiComponentStyles {
                width: Some(360.),
                padding: Some(Coords::uniform(20.)),
                ..dialog_styles(appearance)
            },
        )
        .with_bottom_row_child(ChildView::new(&self.shell_close_cancel_button).finish())
        .with_bottom_row_child(ChildView::new(&self.shell_close_confirm_button).finish())
        .build()
        .finish();

        let dialog_container = EventHandler::new(dialog)
            .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
            .finish();

        let mut stack = Stack::new();
        stack.add_positioned_child(
            dialog_container,
            OffsetPositioning::offset_from_parent(
                vec2f(0., 0.),
                ParentOffsetBounds::Unbounded,
                ParentAnchor::Center,
                ChildAnchor::Center,
            ),
        );

        let backdrop = Container::new(Align::new(stack.finish()).finish())
            .with_background_color(ThemeFill::blur().into())
            .finish();

        EventHandler::new(backdrop)
            .on_left_mouse_down(|ctx, _, _| {
                ctx.dispatch_typed_action(RightPanelAction::CancelPendingShellClose);
                DispatchEventResult::StopPropagation
            })
            .finish()
    }

    #[cfg(feature = "local_fs")]
    fn render_shell_content(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let Some(shell) = self.active_drawer_shell() else {
            let close_button = self.close_button(appearance, app);
            return Flex::column()
                .with_child(self.render_simple_header(close_button, app))
                .with_child(Shrinkable::new(1.0, Empty::new().finish()).finish())
                .finish();
        };

        let header = self.render_shell_header(shell, appearance, app);
        let body = ChildView::new(&shell.terminal_view).finish();
        let column = Flex::column()
            .with_child(header)
            .with_child(Shrinkable::new(1.0, body).finish())
            .finish();

        if shell.pending_close.is_some() {
            Stack::new()
                .with_child(column)
                .with_child(self.render_shell_close_confirmation_modal(shell, appearance, app))
                .finish()
        } else {
            column
        }
    }

    fn render_panel_content(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);

        match self.active_panel_mode(app) {
            #[cfg(feature = "local_fs")]
            RightPanelMode::FileViewer => return self.render_file_viewer_content(appearance, app),
            #[cfg(not(feature = "local_fs"))]
            RightPanelMode::FileViewer => {}
            RightPanelMode::WebBrowser => return self.render_web_browser_content(appearance, app),
            #[cfg(feature = "local_fs")]
            RightPanelMode::Shell => return self.render_shell_content(appearance, app),
            #[cfg(not(feature = "local_fs"))]
            RightPanelMode::Shell => {}
            RightPanelMode::CodeReview => {}
        }

        let close_button = self.close_button(appearance, app);

        let Some(state) = &self.code_review_state else {
            let simple_header = self.render_simple_header(close_button, app);
            return Flex::column()
                .with_child(simple_header)
                .with_child(
                    Shrinkable::new(1.0, CodeReviewView::render_loading_state(appearance)).finish(),
                )
                .finish();
        };

        let selected_repo_path = state.selected_repo_path.as_ref().filter(|repo_path| {
            if repo_path.is_remote() {
                FeatureFlag::RemoteCodeReview.is_enabled()
            } else {
                state.available_repos.contains(repo_path)
            }
        });

        let Some(selected_repo_path) = selected_repo_path else {
            let simple_header = self.render_simple_header(close_button, app);

            #[cfg(feature = "local_fs")]
            let no_repo_body = {
                let open_repo_button =
                    || Some(ChildView::new(&self.open_repository_button).finish());
                if let Some(env) = &self.code_review_session_env {
                    if env.is_remote {
                        // No "Open repository" CTA when the session is remote — the
                        // button navigates to a local folder, which is not meaningful
                        // in a remote session.
                        CodeReviewView::render_remote_state(appearance, None)
                    } else if env.is_wsl {
                        CodeReviewView::render_wsl_state(appearance, open_repo_button())
                    } else {
                        CodeReviewView::render_not_repo_state(appearance, open_repo_button())
                    }
                } else {
                    CodeReviewView::render_not_repo_state(appearance, open_repo_button())
                }
            };

            #[cfg(not(feature = "local_fs"))]
            let no_repo_body = CodeReviewView::render_not_repo_state(appearance, None);

            return Flex::column()
                .with_child(simple_header)
                .with_child(Shrinkable::new(1.0, no_repo_body).finish())
                .finish();
        };

        let current_code_review_view = self.active_pane_group.as_ref().and_then(|pane_group| {
            let pane_group_id = pane_group.id();
            self.working_directories_model
                .as_ref(app)
                .get_code_review_view(pane_group_id, selected_repo_path)
        });

        if let Some(code_review_view) = current_code_review_view {
            let header = if FeatureFlag::GitOperationsInCodeReview.is_enabled() {
                self.render_header(&code_review_view, appearance, app)
            } else {
                self.render_header_legacy(appearance, app)
            };
            let code_review_content =
                Shrinkable::new(1.0, ChildView::new(&code_review_view).finish()).finish();

            let mut column = Flex::column().with_child(header);
            if let Some(dirty_repos_strip) =
                self.render_dirty_repos_strip(state, selected_repo_path, appearance, app)
            {
                column.add_child(dirty_repos_strip);
            }
            column.add_child(code_review_content);
            column.finish()
        } else {
            let simple_header = self.render_simple_header(close_button, app);
            Flex::column()
                .with_child(simple_header)
                .with_child(
                    Shrinkable::new(1.0, CodeReviewView::render_loading_state(appearance)).finish(),
                )
                .finish()
        }
    }

    #[cfg(not(feature = "local_fs"))]
    fn render_dirty_repos_strip(
        &self,
        _state: &CodeReviewState,
        _selected_repo_path: &LocalOrRemotePath,
        _appearance: &Appearance,
        _app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        None
    }

    #[cfg(feature = "local_fs")]
    fn render_dirty_repos_strip(
        &self,
        state: &CodeReviewState,
        selected_repo_path: &LocalOrRemotePath,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        let pane_group_id = self.active_pane_group.as_ref()?.id();
        let summary = self
            .working_directories_model
            .as_ref(app)
            .aggregated_diff_summary_for_pane_group(pane_group_id, app)?;
        if summary.dirty_repos.len() < 2 {
            return None;
        }

        let theme = appearance.theme();
        let bg = theme.background();
        let selected_bg = theme.surface_2();
        let hover_bg = theme.surface_2();
        let border_color = theme.outline();
        let selected_border_color = theme.accent();
        let active_text_color = theme.main_text_color(selected_bg);
        let inactive_text_color = theme.sub_text_color(bg);
        let font_family = appearance.ui_font_family();
        let font_size = (appearance.ui_font_size() - 1.).max(11.);
        let added_color = add_color(appearance);
        let removed_color = remove_color(appearance);

        let base_names: HashMap<LocalOrRemotePath, String> = state
            .available_repos
            .iter()
            .map(|repo_path| (repo_path.clone(), display_name_with_host(repo_path, app)))
            .collect();
        let disambiguated_names = disambiguate_repo_names(&state.available_repos, &base_names);

        let mut pills: Vec<Box<dyn Element>> = Vec::with_capacity(summary.dirty_repos.len());
        for entry in summary.dirty_repos {
            let Some(mouse_state) = state.repo_pill_mouse_states.get(&entry.repo_path).cloned()
            else {
                continue;
            };
            let is_selected = &entry.repo_path == selected_repo_path;
            let repo_name = disambiguated_names
                .get(&entry.repo_path)
                .cloned()
                .unwrap_or_else(|| display_name_with_host(&entry.repo_path, app));
            let changes = entry.changes;
            let repo_path = entry.repo_path;

            let pill = Hoverable::new(mouse_state, move |hover_state| {
                let is_hovered = hover_state.is_hovered();
                let mut content = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
                content.add_child(
                    Text::new_inline(repo_name.clone(), font_family, font_size)
                        .with_color(if is_selected {
                            active_text_color.into()
                        } else {
                            inactive_text_color.into()
                        })
                        .with_style(Properties::default().weight(if is_selected {
                            Weight::Semibold
                        } else {
                            Weight::Medium
                        }))
                        .finish(),
                );

                if changes.lines_added > 0 || changes.lines_removed > 0 {
                    content.add_child(
                        Container::new(
                            Text::new_inline(
                                format!("+{}", changes.lines_added),
                                font_family,
                                font_size,
                            )
                            .with_color(added_color)
                            .with_style(Properties::default().weight(Weight::Semibold))
                            .finish(),
                        )
                        .with_margin_left(5.)
                        .finish(),
                    );
                    content.add_child(
                        Container::new(
                            Text::new_inline(
                                format!("-{}", changes.lines_removed),
                                font_family,
                                font_size,
                            )
                            .with_color(removed_color)
                            .with_style(Properties::default().weight(Weight::Semibold))
                            .finish(),
                        )
                        .with_margin_left(3.)
                        .finish(),
                    );
                } else if changes.files_changed > 0 {
                    let files_label = if changes.files_changed == 1 {
                        "1 file".to_string()
                    } else {
                        format!("{} files", changes.files_changed)
                    };
                    content.add_child(
                        Container::new(
                            Text::new_inline(files_label, font_family, font_size)
                                .with_color(inactive_text_color.into())
                                .finish(),
                        )
                        .with_margin_left(5.)
                        .finish(),
                    );
                }

                let mut container = Container::new(content.finish())
                    .with_padding_left(7.)
                    .with_padding_right(7.)
                    .with_padding_top(2.5)
                    .with_padding_bottom(2.5)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .with_border(Border::all(1.).with_border_fill(if is_selected {
                        selected_border_color
                    } else {
                        border_color
                    }));
                if is_selected {
                    container = container.with_background(selected_bg);
                } else if is_hovered {
                    container = container.with_background(hover_bg);
                }
                container.finish()
            })
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(RightPanelAction::SelectRepo {
                    repo_path: repo_path.clone(),
                    from_dropdown: false,
                });
            })
            .with_cursor(Cursor::PointingHand)
            .finish();

            pills.push(pill);
        }

        if pills.len() < 2 {
            return None;
        }

        let mut wrap = Wrap::row()
            .with_spacing(6.)
            .with_run_spacing(4.)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        wrap.extend(pills);

        Some(
            Container::new(wrap.finish())
                .with_padding_left(CONTENT_LEFT_MARGIN)
                .with_padding_right(CONTENT_RIGHT_MARGIN)
                .with_padding_top(4.)
                .with_padding_bottom(6.)
                .with_border(Border::bottom(1.0).with_border_fill(border_color))
                .finish(),
        )
    }

    #[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
    fn render_maximize_pane_button(&self) -> Box<dyn Element> {
        ConstrainedBox::new(ChildView::new(&self.maximize_button).finish())
            .with_height(warp_core::ui::icons::ICON_DIMENSIONS)
            .with_width(warp_core::ui::icons::ICON_DIMENSIONS)
            .finish()
    }

    fn render_header(
        &self,
        code_review_view: &ViewHandle<CodeReviewView>,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let sub_text_color = theme.sub_text_color(theme.background());

        let crv = code_review_view.as_ref(app);
        let repo_path = crv.repo_path();
        let branch_name = crv
            .diff_state_model()
            .read(app, |model, ctx| model.get_current_branch_name(ctx));
        let diff_stats = crv.loaded_diff_stats();

        let repo_path_element = repo_path.map(|repo_path| {
            let display_path = display_path_with_host(repo_path, true, app);
            Container::new(
                Text::new_inline(
                    format!("{display_path}:"),
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_style(Properties::default().weight(Weight::Semibold))
                .with_color(sub_text_color.into())
                .finish(),
            )
            .with_margin_right(4.)
            .finish()
        });

        let branch_name_element = branch_name.map(|name| {
            Container::new(
                Text::new_inline(name, appearance.ui_font_family(), appearance.ui_font_size())
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .with_color(sub_text_color.into())
                    .finish(),
            )
            .with_margin_right(8.)
            .finish()
        });

        let stats_element =
            diff_stats.map(|stats| CodeReviewView::render_diff_stats(&stats, appearance));

        let close_button = self.close_button(appearance, app);

        let mut left_section = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max);
        if let Some(repo_path_el) = repo_path_element {
            left_section.add_child(repo_path_el);
        }
        if let Some(branch_el) = branch_name_element {
            left_section.add_child(Shrinkable::new(100.0, branch_el).finish());
        }
        if let Some(stats) = stats_element {
            left_section.add_child(stats);
        }

        let mut right_section = Vec::new();
        if let Some(repo_dropdown) = self.render_repo_dropdown() {
            right_section.push(repo_dropdown);
        }
        if !self.is_maximized(app) {
            right_section.push(self.render_display_mode_button());
        }
        right_section.push(self.render_maximize_pane_button());
        right_section.push(close_button);

        Container::new(
            ConstrainedBox::new(
                Flex::row()
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Clipped::new(Shrinkable::new(1.0, left_section.finish()).finish()).finish(),
                    )
                    .with_children(right_section)
                    .finish(),
            )
            .with_height(PANE_HEADER_HEIGHT)
            .finish(),
        )
        .with_padding_left(CONTENT_LEFT_MARGIN)
        .with_padding_right(CONTENT_RIGHT_MARGIN)
        .finish()
    }

    /// Legacy header layout: "Code review" title + file nav button.
    fn render_header_legacy(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let file_navigation_button = {
            let current_code_review_view = self
                .code_review_state
                .as_ref()
                .and_then(|state| state.selected_repo_path.as_ref())
                .and_then(|repo_path| {
                    self.active_pane_group.as_ref().and_then(|pane_group| {
                        let pane_group_id = pane_group.id();
                        self.working_directories_model
                            .as_ref(app)
                            .get_code_review_view(pane_group_id, repo_path)
                    })
                });

            let has_files = current_code_review_view
                .as_ref()
                .map(|view: &ViewHandle<CodeReviewView>| view.as_ref(app).has_file_states())
                .unwrap_or(false);

            let file_sidebar_expanded = current_code_review_view
                .as_ref()
                .map(|view| view.as_ref(app).file_sidebar_expanded())
                .unwrap_or(false);

            if has_files {
                Some(render_file_navigation_button(
                    appearance,
                    file_sidebar_expanded,
                    self.file_navigation_button_mouse_state.clone(),
                    |ctx| {
                        ctx.dispatch_typed_action(RightPanelAction::ToggleFileSidebar);
                    },
                ))
            } else {
                None
            }
        };

        let theme = appearance.theme();
        let sub_text_color = theme.sub_text_color(theme.background());

        let title = Shrinkable::new(
            1.0,
            Text::new_inline("Code review".to_string(), appearance.ui_font_family(), 12.)
                .with_style(Properties::default().weight(Weight::Bold))
                .with_color(sub_text_color.into())
                .finish(),
        )
        .finish();

        let close_button = self.close_button(appearance, app);

        let mut left_section = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max);
        let has_nav_button = file_navigation_button.is_some();
        if let Some(nav_button) = file_navigation_button {
            left_section.add_child(nav_button);
        }
        left_section.add_child(title);

        let mut right_section = Vec::new();
        if let Some(repo_dropdown) = self.render_repo_dropdown() {
            right_section.push(repo_dropdown);
        }
        if !self.is_maximized(app) {
            right_section.push(self.render_display_mode_button());
        }
        right_section.push(self.render_maximize_pane_button());
        right_section.push(close_button);

        let left_padding = if has_nav_button { 12. } else { 16. };

        Container::new(
            ConstrainedBox::new(
                Flex::row()
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(Box::new(Shrinkable::new(1.0, left_section.finish())))
                    .with_children(right_section)
                    .finish(),
            )
            .with_height(PANE_HEADER_HEIGHT)
            .finish(),
        )
        .with_padding_left(left_padding)
        .with_padding_right(HEADER_EDGE_PADDING)
        .finish()
    }

    pub fn set_maximized(&mut self, is_maximized: bool, ctx: &mut ViewContext<Self>) {
        let (icon, tooltip) = if is_maximized {
            (Icon::Minimize, "Minimize")
        } else {
            (Icon::Maximize, "Maximize")
        };

        self.maximize_button.update(ctx, |button, ctx| {
            let new_button = ActionButton::new("", PaneHeaderTheme)
                .with_icon(icon)
                .with_tooltip(tooltip)
                .with_tooltip_keybinding("workspace:toggle_maximize_code_review_panel")
                .with_tooltip_positioning_provider(Arc::new(MenuPositioning::BelowInputBox))
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(RightPanelAction::ToggleMaximize);
                });

            *button = new_button;
            ctx.notify();
        });

        // Propagate maximize state to the active code review view's file sidebar
        if let Some(code_review_view) = self.get_active_code_review_view(ctx) {
            code_review_view.update(ctx, |view, ctx| {
                view.handle_maximization_toggle(is_maximized, ctx);
            });
        }
    }

    #[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
    pub fn focus_active_code_review_view(&self, ctx: &mut ViewContext<Self>) {
        let Some(state) = &self.code_review_state else {
            return;
        };
        let Some(selected_repo_path) = &state.selected_repo_path else {
            return;
        };
        let Some(active_pane_group) = &self.active_pane_group else {
            return;
        };
        let pane_group_id = active_pane_group.id();
        if let Some(code_review_view) = self
            .working_directories_model
            .as_ref(ctx)
            .get_code_review_view(pane_group_id, selected_repo_path)
        {
            ctx.focus(&code_review_view);
        }
    }

    fn get_active_code_review_view(&self, ctx: &AppContext) -> Option<ViewHandle<CodeReviewView>> {
        let state = self.code_review_state.as_ref()?;
        let selected_repo_path = state.selected_repo_path.as_ref()?;
        let active_pane_group = self.active_pane_group.as_ref()?;
        let pane_group_id = active_pane_group.id();
        self.working_directories_model
            .as_ref(ctx)
            .get_code_review_view(pane_group_id, selected_repo_path)
    }

    fn is_maximized(&self, app: &AppContext) -> bool {
        self.active_pane_group
            .as_ref()
            .map(|pane_group| pane_group.as_ref(app).is_right_panel_maximized)
            .unwrap_or(false)
    }

    fn create_code_review_view(
        &self,
        repo_path: &LocalOrRemotePath,
        diff_state_model: ModelHandle<DiffStateModel>,
        pane_group_id: EntityId,
        ctx: &mut ViewContext<Self>,
    ) -> Option<ViewHandle<CodeReviewView>> {
        // Early check: if pane group has no active repositories, don't create a view.
        // Remote repos require the RemoteCodeReview feature flag; local repos go
        // through the active-repos check.
        let has_active_repos = if repo_path.is_remote() {
            FeatureFlag::RemoteCodeReview.is_enabled()
        } else {
            self.working_directories_model
                .as_ref(ctx)
                .most_recent_repositories_for_pane_group(pane_group_id)
                .is_some_and(|mut repos| repos.any(|r| &r == repo_path))
        };

        if !has_active_repos {
            return None;
        }

        let diff_state_model_clone = diff_state_model.clone();
        let code_review_comment_batch =
            self.working_directories_model
                .update(ctx, |working_directories, ctx| {
                    working_directories.get_or_create_code_review_comments(repo_path, ctx)
                });
        let action_target_provider: Box<dyn ReviewActionTargetProvider> =
            Box::new(RightPanelReviewActionTargetProvider {
                right_panel: ctx.handle(),
            });
        let code_review_view = ctx.add_typed_action_view(|ctx| {
            CodeReviewView::new(
                Some(repo_path.clone()),
                diff_state_model_clone,
                code_review_comment_batch,
                Some(action_target_provider),
                ctx,
            )
        });

        // Store in cache
        self.working_directories_model.update(ctx, |model, _ctx| {
            model.store_code_review_view(
                pane_group_id,
                repo_path.clone(),
                code_review_view.clone(),
            );
        });

        ctx.subscribe_to_model(&diff_state_model, |_me, _, _event, ctx| {
            ctx.notify();
        });

        ctx.subscribe_to_view(&code_review_view, |me, code_review, event, ctx| {
            match event {
                CodeReviewViewEvent::ReviewSubmitted => {
                    if me.is_maximized(ctx) {
                        me.handle_action(&RightPanelAction::ToggleMaximize, ctx);
                    }
                }
                CodeReviewViewEvent::SubmitReviewComments {
                    comments,
                    repo_path,
                } => {
                    Self::route_review_comments(me, &code_review, comments.clone(), repo_path, ctx);
                }
                #[cfg(feature = "local_fs")]
                CodeReviewViewEvent::OpenFileWithTarget {
                    path,
                    target,
                    line_col,
                } => {
                    ctx.emit(RightPanelEvent::OpenFileWithTarget {
                        path: path.clone(),
                        target: target.clone(),
                        line_col: *line_col,
                    });
                }
                CodeReviewViewEvent::OpenFileInNewTab {
                    path,
                    line_and_column,
                } => {
                    ctx.emit(RightPanelEvent::OpenFileInNewTab {
                        path: path.clone(),
                        line_and_column: *line_and_column,
                    });
                }
                #[cfg(not(target_family = "wasm"))]
                CodeReviewViewEvent::OpenLspLogs { log_path } => {
                    ctx.emit(RightPanelEvent::OpenLspLogs {
                        log_path: log_path.clone(),
                    });
                }
                _ => {}
            }
            ctx.notify();
        });

        Some(code_review_view)
    }

    /// Routes review comments to the best available terminal.
    /// Tries the preferred terminal first, then falls back to other terminals
    /// in the same repo working directory.
    fn route_review_comments(
        &mut self,
        code_review_view: &ViewHandle<CodeReviewView>,
        comments: AgentReviewCommentBatch,
        repo_path: &LocalOrRemotePath,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(pane_group) = &self.active_pane_group else {
            code_review_view.update(ctx, |view, ctx| {
                view.handle_review_submission_result(ReviewSubmissionResult::Error, ctx);
            });
            return;
        };

        let ai_enabled = AISettings::as_ref(ctx).is_any_ai_enabled(ctx);
        let chosen = self.find_review_terminal(pane_group, repo_path, ai_enabled, ctx);

        let Some(terminal_view) = chosen else {
            log::warn!("No available terminal found for submitting review comments");
            code_review_view.update(ctx, |view, ctx| {
                view.handle_review_submission_result(ReviewSubmissionResult::Error, ctx);
            });
            return;
        };

        let comment_count = comments.comments.len();
        let file_count = comments
            .comments
            .iter()
            .filter_map(|c| {
                c.target
                    .absolute_file_path()
                    .map(LocalOrRemotePath::display_path)
            })
            .collect::<std::collections::HashSet<_>>()
            .len();

        let active_cli_agent = terminal_view.read(ctx, |t, ctx| t.active_cli_agent(ctx));

        let (result, destination) = if active_cli_agent.is_some() {
            let r = terminal_view.update(ctx, |terminal, ctx| {
                terminal.send_review_to_cli_agent_or_rich_input(&comments, ctx)
            });
            let dest = if terminal_view.read(ctx, |t, ctx| t.is_cli_agent_rich_input_open(ctx)) {
                CodeReviewContextDestination::RichInput
            } else {
                CodeReviewContextDestination::Pty
            };
            (r, dest)
        } else {
            let r = terminal_view.update(ctx, |terminal, ctx| {
                terminal.send_inline_review(comments, ctx)
            });
            (r, CodeReviewContextDestination::AgentReview)
        };

        if let Err(err) = &result {
            report_error!(err);
        }

        let submission_result = if result.is_ok() {
            ReviewSubmissionResult::Success {
                comment_count,
                file_count,
                destination,
            }
        } else {
            ReviewSubmissionResult::Error
        };

        code_review_view.update(ctx, |view, ctx| {
            view.handle_review_submission_result(submission_result, ctx);
        });
    }

    fn format_optional_path(path: Option<&Path>) -> String {
        path.map(|path| path.display().to_string())
            .unwrap_or_else(|| "<none>".to_string())
    }

    fn format_optional_location(path: Option<&LocalOrRemotePath>) -> String {
        path.map(LocalOrRemotePath::display_path)
            .unwrap_or_else(|| "<none>".to_string())
    }

    fn review_terminal_status(
        tv: &ViewHandle<TerminalView>,
        repo_path: Option<&LocalOrRemotePath>,
        ai_enabled: bool,
        ctx: &AppContext,
    ) -> ReviewTerminalStatus {
        tv.read(ctx, |t, ctx| {
            let active_session_path = t.active_session_path_if_local(ctx);
            let current_repo_path = t.current_repo_path().cloned();
            let active_cli_agent = t.active_cli_agent(ctx).map(|agent| format!("{agent:?}"));
            let model = t.model.lock();
            let is_executing = model.block_list().active_block().is_executing();
            let is_input_box_visible = t.is_input_box_visible(&model, ctx);
            let mut unavailable_reasons = Vec::new();

            match repo_path {
                Some(repo_path) => match (repo_path, t.current_repo_path()) {
                    (LocalOrRemotePath::Local(repo_path), _) => {
                        match active_session_path.as_ref() {
                            Some(cwd)
                                if {
                                    let canonical_cwd =
                                        canonicalize(cwd).unwrap_or_else(|_| cwd.clone());
                                    canonical_cwd.starts_with(repo_path)
                                        || (canonical_cwd.parent().is_some()
                                            && repo_path.starts_with(&canonical_cwd))
                                } => {}
                            Some(_) => unavailable_reasons
                                .push(ReviewTerminalUnavailableReason::SessionOutsideSelectedRepo),
                            None => unavailable_reasons
                                .push(ReviewTerminalUnavailableReason::SessionPathUnavailable),
                        }
                    }
                    (repo_path @ LocalOrRemotePath::Remote(_), Some(current_repo_path))
                        if repo_path.strip_repo_prefix(current_repo_path).is_some() => {}
                    (LocalOrRemotePath::Remote(_), Some(_)) => unavailable_reasons
                        .push(ReviewTerminalUnavailableReason::SessionOutsideSelectedRepo),
                    (LocalOrRemotePath::Remote(_), None) => unavailable_reasons
                        .push(ReviewTerminalUnavailableReason::SessionPathUnavailable),
                },
                None => unavailable_reasons.push(ReviewTerminalUnavailableReason::NoSelectedRepo),
            }

            if active_cli_agent.is_none() {
                if !ai_enabled {
                    unavailable_reasons.push(ReviewTerminalUnavailableReason::AIDisabled);
                }
                if is_executing {
                    unavailable_reasons.push(ReviewTerminalUnavailableReason::TerminalExecuting);
                }
                if !is_input_box_visible {
                    unavailable_reasons.push(ReviewTerminalUnavailableReason::InputBoxNotVisible);
                }
            }

            ReviewTerminalStatus {
                active_session_path,
                current_repo_path,
                active_cli_agent,
                is_executing,
                is_input_box_visible,
                unavailable_reasons,
            }
        })
    }

    fn log_code_review_debug_state(debug_state: &CodeReviewCommentDebugState) {
        log::info!(
            "Active code review view: repo_path={}, has_active_comment_model={}, review_destination={:?}, total_comments={}, sendable_comments={}, is_collapsed={}, is_outdated_section_collapsed={:?}, ai_available={}, ai_enabled={}, send_button_tooltip={}",
            Self::format_optional_location(debug_state.repo_path.as_ref()),
            debug_state.has_active_comment_model,
            debug_state.comment_list.review_destination,
            debug_state.comment_list.total_comments,
            debug_state.comment_list.sendable_comments,
            debug_state.comment_list.is_collapsed,
            debug_state.comment_list.is_outdated_section_collapsed,
            debug_state.comment_list.ai_available,
            debug_state.comment_list.ai_enabled,
            debug_state.comment_list.send_button_tooltip_text,
        );
    }

    pub fn log_review_comment_send_status_for_active_tab(&self, ctx: &AppContext) {
        let selected_repo_path = self.selected_repo_path().cloned();
        let ai_enabled = AISettings::as_ref(ctx).is_any_ai_enabled(ctx);
        let code_review_debug_state =
            self.get_active_code_review_view(ctx)
                .map(|code_review_view| {
                    code_review_view.read(ctx, |view, ctx| view.debug_review_comment_state(ctx))
                });

        let Some(pane_group) = &self.active_pane_group else {
            log::info!(
                "Review comment send status for active tab: no active pane group, selected_repo_path={}, ai_enabled={}",
                Self::format_optional_location(selected_repo_path.as_ref()),
                ai_enabled,
            );
            if let Some(debug_state) = &code_review_debug_state {
                Self::log_code_review_debug_state(debug_state);
            }
            return;
        };

        let pane_group_id = pane_group.id();
        let visible_pane_ids = pane_group.read(ctx, |pane_group, _| pane_group.visible_pane_ids());
        let focused_pane_id =
            pane_group.read(ctx, |pane_group, ctx| pane_group.focused_pane_id(ctx));
        let preferred_terminal_id = selected_repo_path.as_ref().and_then(|repo_path| {
            self.working_directories_model
                .as_ref(ctx)
                .get_terminal_id_for_root_path(pane_group_id, repo_path)
        });
        let chosen_terminal_id = selected_repo_path.as_ref().and_then(|repo_path| {
            self.find_review_terminal(pane_group, repo_path, ai_enabled, ctx)
                .map(|terminal_view| terminal_view.id())
        });

        log::info!(
            "Review comment send status for active tab: pane_group_id={pane_group_id}, selected_repo_path={}, ai_enabled={}, focused_pane_id={focused_pane_id}, preferred_terminal_id={preferred_terminal_id:?}, chosen_terminal_id={chosen_terminal_id:?}, visible_pane_count={}",
            Self::format_optional_location(selected_repo_path.as_ref()),
            ai_enabled,
            visible_pane_ids.len(),
        );

        if let Some(debug_state) = &code_review_debug_state {
            Self::log_code_review_debug_state(debug_state);
        } else {
            log::info!(
                "No active code review view is associated with the current tab/repo selection"
            );
        }

        for (index, pane_id) in visible_pane_ids.iter().enumerate() {
            let is_focused = *pane_id == focused_pane_id;
            if !pane_id.is_terminal_pane() {
                log::info!(
                    "Pane #{index}: pane_id={pane_id}, pane_type={}, focused={is_focused}, skipped=not a terminal pane",
                    pane_id.pane_type(),
                );
                continue;
            }

            let terminal_view = pane_group.read(ctx, |pane_group, ctx| {
                pane_group.terminal_view_from_pane_id(*pane_id, ctx)
            });
            let Some(terminal_view) = terminal_view else {
                log::info!(
                    "Pane #{index}: pane_id={pane_id}, pane_type={}, focused={is_focused}, skipped=terminal view missing",
                    pane_id.pane_type(),
                );
                continue;
            };

            let terminal_id = terminal_view.id();
            let terminal_status = Self::review_terminal_status(
                &terminal_view,
                selected_repo_path.as_ref(),
                ai_enabled,
                ctx,
            );
            let unavailable_reasons = if terminal_status.unavailable_reasons.is_empty() {
                "<none>".to_string()
            } else {
                terminal_status
                    .unavailable_reasons
                    .iter()
                    .map(ReviewTerminalUnavailableReason::label)
                    .join("; ")
            };

            log::info!(
                "Pane #{index}: pane_id={pane_id}, pane_type={}, terminal_view_id={terminal_id}, focused={is_focused}, preferred={}, chosen={}, available={}, active_session_path={}, current_repo_path={}, active_cli_agent={}, is_executing={}, is_input_box_visible={}, unavailable_reasons={}",
                pane_id.pane_type(),
                preferred_terminal_id == Some(terminal_id),
                chosen_terminal_id == Some(terminal_id),
                terminal_status.is_available(),
                Self::format_optional_path(terminal_status.active_session_path.as_deref()),
                Self::format_optional_location(terminal_status.current_repo_path.as_ref()),
                terminal_status
                    .active_cli_agent
                    .as_deref()
                    .unwrap_or("<none>"),
                terminal_status.is_executing,
                terminal_status.is_input_box_visible,
                unavailable_reasons,
            );
        }
    }

    /// Returns whether a terminal is in the given repo and available to receive
    /// review comments. A terminal is available if it is not executing a command
    /// and has its input box visible, OR if it has an active CLI agent
    /// (CLI agents are long-running commands that accept review input).
    ///
    /// When `ai_enabled` is `false`, only terminals with an active CLI agent are
    /// considered available (non-CLI Warp terminals require AI to be on).
    fn is_terminal_available_for_review(
        tv: &ViewHandle<TerminalView>,
        repo_path: &LocalOrRemotePath,
        ai_enabled: bool,
        ctx: &AppContext,
    ) -> bool {
        Self::review_terminal_status(tv, Some(repo_path), ai_enabled, ctx).is_available()
    }

    /// Finds the best terminal to send review comments to.
    /// Priority: focused terminal > preferred terminal > other terminals with
    /// matching CWD that are available.
    fn find_available_terminal_for_review(
        terminal_views: &[ViewHandle<TerminalView>],
        focused_terminal: Option<&ViewHandle<TerminalView>>,
        preferred_terminal_id: Option<EntityId>,
        repo_path: &LocalOrRemotePath,
        ai_enabled: bool,
        ctx: &AppContext,
    ) -> Option<ViewHandle<TerminalView>> {
        let is_available = |tv: &ViewHandle<TerminalView>| {
            Self::is_terminal_available_for_review(tv, repo_path, ai_enabled, ctx)
        };

        // Try the focused terminal first.
        if let Some(tv) = focused_terminal
            && is_available(tv)
        {
            return Some(tv.clone());
        }

        // Try the preferred (repo-mapped) terminal next.
        if let Some(preferred_id) = preferred_terminal_id
            && let Some(tv) = terminal_views.iter().find(|tv| tv.id() == preferred_id)
            && is_available(tv)
        {
            return Some(tv.clone());
        }

        // Fallback: any terminal in the repo that is available.
        terminal_views.iter().find(|tv| is_available(tv)).cloned()
    }

    /// Finds the best available terminal for review in the given pane group,
    /// gathering the terminal list, focused terminal, and preferred terminal ID
    /// before delegating to `find_available_terminal_for_review`.
    fn find_review_terminal(
        &self,
        pane_group: &ViewHandle<PaneGroup>,
        repo_path: &LocalOrRemotePath,
        ai_enabled: bool,
        ctx: &AppContext,
    ) -> Option<ViewHandle<TerminalView>> {
        let terminal_views = pane_group.read(ctx, |pg, ctx| pg.visible_terminal_views(ctx));
        let focused_terminal = pane_group.read(ctx, |pg, ctx| pg.focused_session_view(ctx));
        let pane_group_id = pane_group.id();
        let preferred_terminal_id = self
            .working_directories_model
            .as_ref(ctx)
            .get_terminal_id_for_root_path(pane_group_id, repo_path);

        Self::find_available_terminal_for_review(
            &terminal_views,
            focused_terminal.as_ref(),
            preferred_terminal_id,
            repo_path,
            ai_enabled,
            ctx,
        )
    }

    /// Checks whether any terminal in the pane group is available for input in
    /// the correct working directory and pushes the result to the active
    /// CodeReviewView.
    pub fn recompute_terminal_availability(&self, ctx: &mut ViewContext<Self>) {
        let Some(code_review_view) = self.get_active_code_review_view(ctx) else {
            return;
        };

        let repo_path = code_review_view.read(ctx, |view, _| view.repo_path().cloned());
        let Some(repo_path) = repo_path else {
            code_review_view.update(ctx, |view, ctx| {
                view.set_review_destination(ReviewDestination::None, ctx);
            });
            return;
        };

        let Some(pane_group) = &self.active_pane_group else {
            code_review_view.update(ctx, |view, ctx| {
                view.set_review_destination(ReviewDestination::None, ctx);
            });
            return;
        };

        let ai_enabled = AISettings::as_ref(ctx).is_any_ai_enabled(ctx);
        let destination = self
            .find_review_terminal(pane_group, &repo_path, ai_enabled, ctx)
            .map(|tv| {
                tv.read(ctx, |t, ctx| {
                    t.active_cli_agent(ctx)
                        .map(ReviewDestination::Cli)
                        .unwrap_or(ReviewDestination::Warp)
                })
            })
            .unwrap_or(ReviewDestination::None);

        code_review_view.update(ctx, |view, ctx| {
            view.set_review_destination(destination, ctx);
        });
    }

    fn ensure_code_review_view_exists(
        &mut self,
        repo_path: &LocalOrRemotePath,
        ctx: &mut ViewContext<Self>,
    ) {
        if repo_path.is_remote() && !FeatureFlag::RemoteCodeReview.is_enabled() {
            return;
        }
        let Some(pane_group) = &self.active_pane_group else {
            return;
        };
        let pane_group_id = pane_group.id();
        // Only set up subscriptions and diff loading when the panel is visible.
        // When the panel opens later, open_code_review will call on_open.
        let is_panel_open = pane_group.as_ref(ctx).right_panel_open;

        let existing_view = self
            .working_directories_model
            .as_ref(ctx)
            .get_code_review_view(pane_group_id, repo_path);

        if let Some(view) = existing_view {
            if is_panel_open {
                // on_open is idempotent (guards on is_open), so this is safe for
                // already-open views and correctly re-opens cached-but-closed ones.
                view.update(ctx, |view, ctx| {
                    view.on_open(ctx);
                });
            }
        } else {
            // Prefer the pane group's active session so the diff request rides
            // the connection actually showing the review; the manager falls
            // back to any connected session for the host when unavailable.
            let preferred_session = pane_group
                .read(ctx, |pg, ctx| pg.active_session_view(ctx))
                .and_then(|tv| tv.as_ref(ctx).active_block_session_id());
            let diff_state_model = self.working_directories_model.update(ctx, |model, ctx| {
                model.get_or_create_diff_state_model(repo_path.clone(), preferred_session, ctx)
            });

            let Some(diff_state_model) = diff_state_model else {
                return;
            };
            let is_known_repo = self
                .working_directories_model
                .as_ref(ctx)
                .most_recent_repositories_for_pane_group(pane_group_id)
                .is_some_and(|mut repos| repos.any(|r| &r == repo_path));

            // Only create a view when a terminal exists for the repo. The view
            // resolves its target terminal lazily via `ReviewActionTargetProvider`,
            // so this is purely a creation gate.
            let has_review_terminal = if is_known_repo {
                let Some(terminal_view_id) = self
                    .working_directories_model
                    .as_ref(ctx)
                    .get_terminal_id_for_root_path(pane_group_id, repo_path)
                else {
                    return;
                };
                ctx.view_with_id::<TerminalView>(ctx.window_id(), terminal_view_id)
                    .is_some()
            } else {
                // For repos not yet tracked (e.g. remote repos from direct open),
                // fall back to the active session.
                pane_group
                    .read(ctx, |pane_group, ctx| pane_group.active_session_view(ctx))
                    .is_some()
            };

            if has_review_terminal
                && let Some(view) =
                    self.create_code_review_view(repo_path, diff_state_model, pane_group_id, ctx)
                && is_panel_open
            {
                view.update(ctx, |view, ctx| {
                    view.on_open(ctx);
                });
            }
        }
    }
}

impl Entity for RightPanelView {
    type Event = RightPanelEvent;
}

#[cfg(feature = "local_fs")]
impl TypedActionView for RightPanelView {
    type Action = RightPanelAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            RightPanelAction::ToggleFileSidebar => {
                if let Some(state) = &self.code_review_state
                    && let Some(repo_path) = &state.selected_repo_path
                    && let Some(pane_group) = &self.active_pane_group
                {
                    let pane_group_id = pane_group.id();
                    let working_directories_model = self.working_directories_model.clone();
                    if let Some(code_review_view) = working_directories_model
                        .as_ref(ctx)
                        .get_code_review_view(pane_group_id, repo_path)
                    {
                        code_review_view.update(ctx, |view, ctx| {
                            view.handle_action(&CodeReviewAction::ToggleFileSidebar, ctx);
                        });
                    }
                }
            }
            RightPanelAction::SelectRepo {
                repo_path,
                from_dropdown,
            } => {
                // Only close the old view if we're actually switching to a different repo.
                let is_switching = self
                    .code_review_state
                    .as_ref()
                    .and_then(|s| s.selected_repo_path.as_ref())
                    .is_some_and(|old| old != repo_path);
                if is_switching {
                    self.close_active_code_review_view(ctx);
                }
                if let Some(state) = &mut self.code_review_state {
                    // Don't update dropdown when selection comes from dropdown itself
                    let should_update_dropdown = !from_dropdown;
                    let working_directories_model = self.working_directories_model.clone();
                    state.set_selected_repo_internal(
                        repo_path.clone(),
                        should_update_dropdown,
                        &working_directories_model,
                        ctx,
                    );
                    self.ensure_code_review_view_exists(repo_path, ctx);

                    // Persist the user's manual selection so it can be restored when
                    // they leave this pane group's session and come back. We only
                    // persist explicit `SelectRepo` actions (i.e. dropdown picks or
                    // contextual opens) so that the auto-selected default doesn't
                    // overwrite an earlier manual choice for a different pane group.
                    if let Some(pane_group) = &self.active_pane_group {
                        let pane_group_id = pane_group.id();
                        let repo_path = repo_path.clone();
                        self.working_directories_model.update(ctx, |model, _| {
                            model.set_selected_review_repo(pane_group_id, repo_path);
                        });
                    }

                    ctx.notify();
                }
            }
            RightPanelAction::ToggleMaximize => {
                ctx.emit(RightPanelEvent::ToggleMaximize);
                ctx.notify();
            }
            RightPanelAction::ToggleDisplayMode => {
                self.toggle_display_mode(ctx);
            }
            RightPanelAction::ClosePanel => {
                self.request_close_panel(ctx);
            }
            RightPanelAction::WebGoBack => {
                if let Some(webview_id) = self.active_webview_id(ctx)
                    && ctx.webview_state(self.window_id, webview_id).can_go_back
                {
                    ctx.webview_go_back(self.window_id, webview_id);
                } else if self.active_panel_mode(ctx) == RightPanelMode::FileViewer
                    && let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id())
                    && let Some(prev) = self
                        .drawer_file_back_stack
                        .get_mut(&pane_group_id)
                        .and_then(Vec::pop)
                {
                    if let Some(current) = self
                        .drawer_files
                        .get(&pane_group_id)
                        .map(DrawerFileState::to_request)
                    {
                        self.drawer_file_forward_stack
                            .entry(pane_group_id)
                            .or_default()
                            .push(current);
                    }
                    self.open_file_in_drawer(pane_group_id, prev, ctx);
                }
            }
            RightPanelAction::WebGoForward => {
                if let Some(webview_id) = self.active_webview_id(ctx)
                    && ctx.webview_state(self.window_id, webview_id).can_go_forward
                {
                    ctx.webview_go_forward(self.window_id, webview_id);
                } else if self.active_panel_mode(ctx) == RightPanelMode::FileViewer
                    && let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id())
                    && let Some(next) = self
                        .drawer_file_forward_stack
                        .get_mut(&pane_group_id)
                        .and_then(Vec::pop)
                {
                    if let Some(current) = self
                        .drawer_files
                        .get(&pane_group_id)
                        .map(DrawerFileState::to_request)
                    {
                        self.drawer_file_back_stack
                            .entry(pane_group_id)
                            .or_default()
                            .push(current);
                    }
                    self.open_file_in_drawer(pane_group_id, next, ctx);
                }
            }
            RightPanelAction::WebReload => {
                if self.active_panel_mode(ctx) == RightPanelMode::FileViewer
                    && let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id())
                    && let Some(state) = self.drawer_files.get_mut(&pane_group_id)
                {
                    match &mut state.content {
                        DrawerFileContent::MarkdownPreview {
                            webview_id,
                            last_markdown,
                            base_url,
                            allowed_root,
                            ..
                        } => {
                            let title = display_name_with_host(&state.location, ctx);
                            if let Some(local_path) = state.location.to_local_path()
                                && let Ok(fresh) = std::fs::read_to_string(local_path)
                            {
                                *last_markdown = fresh;
                            }
                            Self::load_markdown_into_webview(
                                self.window_id,
                                *webview_id,
                                last_markdown,
                                &title,
                                (base_url, allowed_root),
                                None,
                                ctx,
                            );
                        }
                        DrawerFileContent::ImagePreview {
                            webview_id,
                            image_url,
                            allowed_root,
                            reload_generation,
                            ..
                        } => {
                            *reload_generation = reload_generation.saturating_add(1);
                            Self::load_image_into_webview(
                                self.window_id,
                                *webview_id,
                                &state.location,
                                image_url,
                                allowed_root,
                                *reload_generation,
                                ctx,
                            );
                        }
                        DrawerFileContent::HtmlPreview { webview_id, .. } => {
                            ctx.webview_reload(self.window_id, *webview_id);
                        }
                        DrawerFileContent::Code { .. } | DrawerFileContent::Markdown { .. } => {}
                    }
                } else if let Some(webview_id) = self.active_webview_id(ctx) {
                    ctx.webview_reload(self.window_id, webview_id);
                }
            }
            RightPanelAction::WebCopyUrl => {
                if let Some(url) = self.active_web_url(ctx) {
                    ctx.clipboard().write(ClipboardContent::plain_text(url));
                }
            }
            RightPanelAction::WebOpenExternal => {
                #[cfg(feature = "local_fs")]
                if self.active_panel_mode(ctx) == RightPanelMode::FileViewer
                    && let Some(state) = self.active_drawer_file()
                    && matches!(state.content, DrawerFileContent::ImagePreview { .. })
                    && let Some(local_path) = state.location.to_local_path()
                {
                    ctx.open_file_path(local_path);
                    return;
                }
                if let Some(url) = self.active_web_url(ctx) {
                    ctx.open_url(&url);
                }
            }
            RightPanelAction::ResolvePendingDrawerSave => {
                let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id()) else {
                    return;
                };
                let code_view =
                    self.drawer_files
                        .get(&pane_group_id)
                        .and_then(|state| match &state.content {
                            DrawerFileContent::Code { code_view, .. } => Some(code_view.clone()),
                            DrawerFileContent::Markdown { .. }
                            | DrawerFileContent::MarkdownPreview { .. }
                            | DrawerFileContent::HtmlPreview { .. }
                            | DrawerFileContent::ImagePreview { .. } => None,
                        });
                if let Some(code_view) = code_view {
                    let right_panel_handle = ctx.handle();
                    code_view.update(ctx, |view, ctx| {
                        view.save_active_tab_with_callback(
                            Box::new(move |outcome, _view, ctx| {
                                if outcome == SaveOutcome::Succeeded
                                    && let Some(rp) = right_panel_handle.upgrade(ctx)
                                {
                                    rp.update(ctx, |rp, ctx| {
                                        rp.handle_action(
                                            &RightPanelAction::CompletePendingDrawerAction,
                                            ctx,
                                        );
                                    });
                                }
                            }),
                            ctx,
                        );
                    });
                } else {
                    self.execute_pending_drawer_action(ctx);
                }
            }
            RightPanelAction::ResolvePendingDrawerDiscard => {
                if let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id())
                    && let Some(state) = self.drawer_files.get(&pane_group_id)
                    && let DrawerFileContent::Code { code_view, .. } = &state.content
                {
                    let code_view = code_view.clone();
                    code_view.update(ctx, |view, ctx| {
                        view.discard_active_tab_unsaved_changes(ctx);
                    });
                }
                self.execute_pending_drawer_action(ctx);
            }
            RightPanelAction::ResolvePendingDrawerCancel => {
                if let Some(pane_group_id) = self.active_pane_group.as_ref().map(|pg| pg.id())
                    && let Some(state) = self.drawer_files.get_mut(&pane_group_id)
                {
                    state.pending_action = None;
                    let mode_toggle = match &state.content {
                        DrawerFileContent::Code {
                            code_view,
                            html_mode_toggle,
                            ..
                        } => code_view
                            .as_ref(ctx)
                            .markdown_mode_segmented_control()
                            .cloned()
                            .or_else(|| html_mode_toggle.clone()),
                        DrawerFileContent::Markdown { .. }
                        | DrawerFileContent::MarkdownPreview { .. }
                        | DrawerFileContent::HtmlPreview { .. }
                        | DrawerFileContent::ImagePreview { .. } => None,
                    };
                    if let Some(toggle) = mode_toggle {
                        toggle.update(ctx, |view, ctx| {
                            view.set_selected_mode(MarkdownDisplayMode::Raw, ctx);
                        });
                    }
                    let content_ref = &self.drawer_files[&pane_group_id].content;
                    Self::focus_drawer_content(content_ref, ctx);
                    ctx.notify();
                }
            }
            RightPanelAction::CompletePendingDrawerAction => {
                self.execute_pending_drawer_action(ctx);
            }
            RightPanelAction::ConfirmPendingShellClose => {
                self.confirm_pending_shell_close(ctx);
            }
            RightPanelAction::CancelPendingShellClose => {
                self.cancel_pending_shell_close(ctx);
            }
            RightPanelAction::OpenRepository => {
                if let Some(active_pane_group) = &self.active_pane_group {
                    let terminal_view = active_pane_group.read(ctx, |pane_group, ctx| {
                        pane_group
                            .active_session_id(ctx)
                            .and_then(|id| pane_group.terminal_view_from_pane_id(id, ctx))
                    });

                    if let Some(terminal_view) = terminal_view {
                        terminal_view.update(ctx, |terminal, ctx| {
                            terminal.handle_action(
                                &crate::terminal::view::TerminalAction::PickRepoToOpen,
                                ctx,
                            );
                        });
                    }
                }
            }
        }
    }
}

#[cfg(not(feature = "local_fs"))]
impl TypedActionView for RightPanelView {
    type Action = RightPanelAction;

    fn handle_action(&mut self, _action: &Self::Action, _ctx: &mut ViewContext<Self>) {
        // No actions when local_fs is disabled
    }
}

const DRAWER_DRAGBAR_WIDTH: f32 = 12.0;
const DRAWER_DRAGBAR_OFFSET: f32 = 6.0;

impl View for RightPanelView {
    fn ui_name() -> &'static str {
        "RightPanelView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let panel_content = self.render_panel_content(app);

        if self.is_maximized(app) {
            return Shrinkable::new(1.0, panel_content).finish();
        }

        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let drag_side = match self.panel_position {
            super::PanelPosition::Left => DragBarSide::Right,
            super::PanelPosition::Right => DragBarSide::Left,
        };
        let resizable = Resizable::new(self.resizable_state_handle.clone(), panel_content)
            .with_dragbar_side(drag_side)
            .with_dragbar_width(DRAWER_DRAGBAR_WIDTH)
            .with_dragbar_offset(DRAWER_DRAGBAR_OFFSET)
            .with_dragbar_hover_color(theme.accent().into_solid().into())
            .on_resize(move |ctx, _| {
                ctx.notify();
            })
            .with_bounds_callback(Box::new(|window_size| {
                let min_width = MIN_SIDEBAR_WIDTH;
                let max_width = window_size.x() * MAX_SIDEBAR_WIDTH_RATIO;
                (min_width, max_width.max(min_width))
            }))
            .finish();

        if self.display_mode == RightDrawerDisplayMode::Overlay {
            let styled = Container::new(resizable)
                .with_background(theme.background())
                .with_border(Border::left(1.0).with_border_fill(theme.outline()))
                .with_drop_shadow(DropShadow::default())
                .finish();

            EventHandler::new(styled)
                .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                .on_right_mouse_down(|_, _, _, _| DispatchEventResult::StopPropagation)
                .on_scroll_wheel(|_, _, _, _| DispatchEventResult::StopPropagation)
                .finish()
        } else {
            resizable
        }
    }
}

#[cfg(test)]
#[path = "right_panel_tests.rs"]
mod tests;
