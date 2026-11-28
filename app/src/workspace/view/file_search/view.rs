use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_channel::Sender;
use pathfinder_geometry::vector::vec2f;
use warp_core::r#async::debounce;
use warp_core::ui::Icon;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::Fill as ThemeFill;
use warp_core::ui::theme::color::internal_colors;
use warp_editor::editor::NavigationKey;
use warp_util::local_or_remote_path::LocalOrRemotePath;
use warp_util::path::LineAndColumnArg;
use warpui::r#async::SpawnedFutureHandle;
use warpui::elements::{
    Border, ChildAnchor, ChildView, Clipped, ConstrainedBox, Container, CornerRadius,
    CrossAxisAlignment, DispatchEventResult, Empty, EventHandler, Fill, Flex, FormattedTextElement,
    Hoverable, MainAxisAlignment, MainAxisSize, MouseStateHandle, OffsetPositioning, Padding,
    ParentAnchor, ParentElement, ParentOffsetBounds, Radius, ScrollStateHandle, Scrollable,
    ScrollableElement, ScrollbarWidth, Shrinkable, Stack, Text, UniformList, UniformListState,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::FixedBinding;
use warpui::platform::Cursor;
use warpui::text_layout::TextAlignment;
use warpui::ui_components::components::{UiComponent as _, UiComponentStyles};
use warpui::ui_components::text::Span;
use warpui::{
    AppContext, Element, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle,
    WeakViewHandle,
};

use crate::code::icon_from_file_path;
use crate::code::opened_files::OpenedFilesModel;
use crate::coding_panel_enablement_state::CodingPanelEnablementState;
use crate::editor::{
    EditorOptions, EditorView, Event as EditorEvent, InteractionState,
    PropagateAndNoOpNavigationKeys, PropagateHorizontalNavigationKeys, TextOptions,
};
use crate::search::ItemHighlightState as SearchHighlightState;
use crate::ui_components::blended_colors;
use crate::ui_components::icons::Icon as UiIcon;
use crate::ui_components::item_highlight::{ImageOrIcon, ItemHighlightState};
use crate::ui_components::render_file_search_row::{FileSearchRowOptions, render_file_search_row};
use crate::view_components::action_button::{ActionButton, ButtonSize, NakedTheme};
use crate::workspace::view::file_search::model::{
    IndexedFile, MAX_DISPLAY_RESULTS, MAX_INDEXED_FILES, MatchedFile, dedup_local_roots,
    filter_and_rank_files,
};

const BORDER_RADIUS: f32 = 6.;
const BORDER_WIDTH: f32 = 1.;
const QUERY_DEBOUNCE_PERIOD: Duration = Duration::from_millis(40);

#[derive(Debug, Clone)]
pub enum FileSearchAction {
    SelectAndOpen(usize),
    ResultsUp,
    ResultsDown,
    ResultsEnter,
    FocusQueryEditor,
    Refresh,
    ClearQuery,
}

#[cfg_attr(not(feature = "local_fs"), allow(dead_code))]
pub enum Event {
    OpenFile {
        location: LocalOrRemotePath,
        line_col: Option<LineAndColumnArg>,
    },
}

struct ResultRow {
    matched: MatchedFile,
    mouse_state: MouseStateHandle,
}

pub struct FileSearchView {
    query_editor: ViewHandle<EditorView>,
    query_change_tx: Sender<()>,
    refresh_button: ViewHandle<ActionButton>,
    clear_button: ViewHandle<ActionButton>,
    search_roots: Vec<PathBuf>,
    indexed_files: Arc<Vec<IndexedFile>>,
    is_indexing: bool,
    index_truncated: bool,
    index_generation: u64,
    index_task: Option<SpawnedFutureHandle>,
    results: Vec<ResultRow>,
    selected_index: Option<usize>,
    scroll_state: ScrollStateHandle,
    uniform_list_state: UniformListState,
    handle: WeakViewHandle<FileSearchView>,
    enablement: CodingPanelEnablementState,
}

impl Entity for FileSearchView {
    type Event = Event;
}

impl FileSearchView {
    pub fn init(app: &mut AppContext) {
        use warpui::keymap::macros::*;

        app.register_fixed_bindings([
            FixedBinding::new(
                "up",
                FileSearchAction::ResultsUp,
                id!(FileSearchView::ui_name()),
            ),
            FixedBinding::new(
                "down",
                FileSearchAction::ResultsDown,
                id!(FileSearchView::ui_name()),
            ),
            FixedBinding::new(
                "enter",
                FileSearchAction::ResultsEnter,
                id!(FileSearchView::ui_name()),
            ),
        ]);
    }

    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let query_editor = ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let options = EditorOptions {
                text: TextOptions::ui_text(Some(14.), appearance),
                select_all_on_focus: true,
                clear_selections_on_blur: true,
                propagate_and_no_op_vertical_navigation_keys:
                    PropagateAndNoOpNavigationKeys::Always,
                propagate_horizontal_navigation_keys: PropagateHorizontalNavigationKeys::Always,
                convert_newline_to_space: true,
                single_line: true,
                autogrow: false,
                soft_wrap: false,
                ..Default::default()
            };

            let mut editor = EditorView::new(options, ctx);
            editor.set_placeholder_text("Find files by name", ctx);
            editor
        });

        let (query_change_tx, query_change_rx) = async_channel::unbounded();
        ctx.spawn_stream_local(
            debounce(QUERY_DEBOUNCE_PERIOD, query_change_rx),
            Self::handle_debounced_query_change,
            |_, _| {},
        );

        let refresh_button = ctx.add_typed_action_view(|_ctx| {
            ActionButton::new_with_boxed_theme(String::new(), Arc::new(NakedTheme))
                .with_icon(UiIcon::Refresh)
                .with_tooltip("Refresh file list")
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(FileSearchAction::Refresh);
                })
        });

        let clear_button = ctx.add_typed_action_view(|_ctx| {
            ActionButton::new_with_boxed_theme(String::new(), Arc::new(NakedTheme))
                .with_icon(UiIcon::X)
                .with_tooltip("Clear search")
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(FileSearchAction::ClearQuery);
                })
        });

        ctx.subscribe_to_view(&query_editor, |me, _handle, event, ctx| {
            me.handle_query_editor_event(event, ctx);
        });

        let handle = ctx.handle();

        Self {
            query_editor,
            query_change_tx,
            refresh_button,
            clear_button,
            search_roots: Vec::new(),
            indexed_files: Arc::new(Vec::new()),
            is_indexing: false,
            index_truncated: false,
            index_generation: 0,
            index_task: None,
            results: Vec::new(),
            selected_index: None,
            scroll_state: ScrollStateHandle::default(),
            uniform_list_state: UniformListState::new(),
            handle,
            enablement: CodingPanelEnablementState::Enabled,
        }
    }

    pub fn on_left_panel_focused(&mut self, ctx: &mut ViewContext<Self>) {
        self.focus_query_editor(ctx);
        if self.indexed_files.is_empty() && !self.is_indexing && !self.search_roots.is_empty() {
            self.start_indexing(ctx);
        }
    }

    pub fn focus_query_editor(&mut self, ctx: &mut ViewContext<Self>) {
        self.query_editor.update(ctx, |editor, ctx| {
            editor.set_interaction_state(InteractionState::Editable, ctx);
        });
        ctx.focus(&self.query_editor);
        ctx.notify();
    }

    pub fn set_root_directories(
        &mut self,
        roots: Vec<LocalOrRemotePath>,
        ctx: &mut ViewContext<Self>,
    ) {
        let local_roots: Vec<PathBuf> = roots
            .iter()
            .filter_map(|root| root.to_local_path().map(Path::to_path_buf))
            .collect();
        let deduped = dedup_local_roots(&local_roots);
        if deduped == self.search_roots {
            return;
        }
        self.search_roots = deduped;
        self.start_indexing(ctx);
    }

    pub(crate) fn set_enablement_state(
        &mut self,
        enablement: CodingPanelEnablementState,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.enablement == enablement {
            return;
        }
        self.enablement = enablement;
        ctx.notify();
    }

    fn start_indexing(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(task) = self.index_task.take() {
            task.abort();
        }

        self.index_generation = self.index_generation.wrapping_add(1);
        let generation = self.index_generation;

        if self.search_roots.is_empty() {
            self.indexed_files = Arc::new(Vec::new());
            self.is_indexing = false;
            self.index_truncated = false;
            self.results.clear();
            self.selected_index = None;
            self.uniform_list_state = UniformListState::new();
            ctx.notify();
            return;
        }

        self.is_indexing = true;
        self.index_truncated = false;
        ctx.notify();

        #[cfg(not(target_family = "wasm"))]
        {
            let roots = self.search_roots.clone();
            let multi_root = roots.len() > 1;
            let handle = ctx.spawn(
                blocking::unblock(move || {
                    let (collected, truncated) =
                        warp_ripgrep::search::collect_local_files(&roots, MAX_INDEXED_FILES);
                    let indexed: Vec<IndexedFile> = collected
                        .into_iter()
                        .map(|file| IndexedFile::new(file.root, file.relative_path, multi_root))
                        .collect();
                    (Arc::new(indexed), truncated)
                }),
                move |me, (indexed, truncated), ctx| {
                    if me.index_generation != generation {
                        return;
                    }
                    me.index_task = None;
                    me.is_indexing = false;
                    me.index_truncated = truncated;
                    me.indexed_files = indexed;
                    me.recompute_results(ctx);
                },
            );
            self.index_task = Some(handle);
        }

        #[cfg(target_family = "wasm")]
        {
            self.is_indexing = false;
            ctx.notify();
        }
    }

    fn opened_files_set(&self, app: &AppContext) -> HashSet<PathBuf> {
        let opened_model = OpenedFilesModel::as_ref(app);
        let mut opened = HashSet::new();
        for root in &self.search_roots {
            let key = LocalOrRemotePath::Local(root.clone());
            if let Some(in_repo) = opened_model.opened_files_for_repo(&key) {
                for (rel_path, _) in in_repo.iter() {
                    opened.insert(root.join(rel_path));
                }
            }
        }
        opened
    }

    fn recompute_results(&mut self, ctx: &mut ViewContext<Self>) {
        let query = self.query_editor.as_ref(ctx).buffer_text(ctx);
        let opened_files = self.opened_files_set(ctx);
        let matched = filter_and_rank_files(
            &self.indexed_files,
            &query,
            &opened_files,
            MAX_DISPLAY_RESULTS,
        );
        self.results = matched
            .into_iter()
            .map(|matched| ResultRow {
                matched,
                mouse_state: MouseStateHandle::default(),
            })
            .collect();
        self.selected_index = (!self.results.is_empty()).then_some(0);
        self.uniform_list_state = UniformListState::new();
        ctx.notify();
    }

    fn handle_debounced_query_change(&mut self, _event: (), ctx: &mut ViewContext<Self>) {
        self.recompute_results(ctx);
    }

    fn handle_query_editor_event(&mut self, event: &EditorEvent, ctx: &mut ViewContext<Self>) {
        match event {
            EditorEvent::Navigate(NavigationKey::Down) => {
                self.move_selection(1, ctx);
            }
            EditorEvent::Navigate(NavigationKey::Up) => {
                self.move_selection(-1, ctx);
            }
            EditorEvent::Enter => {
                self.open_selected(ctx);
            }
            EditorEvent::Edited(_)
            | EditorEvent::BufferReplaced
            | EditorEvent::BufferReinitialized => {
                let _ = self.query_change_tx.try_send(());
            }
            _ => {}
        }
    }

    fn move_selection(&mut self, delta: isize, ctx: &mut ViewContext<Self>) {
        let len = self.results.len();
        if len == 0 {
            self.selected_index = None;
            return;
        }
        let next = match self.selected_index {
            Some(current) => {
                if delta < 0 {
                    current.saturating_sub(delta.unsigned_abs())
                } else {
                    (current + delta as usize).min(len - 1)
                }
            }
            None => 0,
        };
        self.selected_index = Some(next);
        self.uniform_list_state.scroll_to(next);
        ctx.notify();
    }

    fn open_at_index(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let Some(row) = self.results.get(index) else {
            return;
        };
        self.selected_index = Some(index);
        ctx.emit(Event::OpenFile {
            location: LocalOrRemotePath::Local(row.matched.full_path.clone()),
            line_col: row.matched.line_and_column_arg,
        });
        ctx.notify();
    }

    fn open_selected(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(index) = self
            .selected_index
            .or_else(|| (!self.results.is_empty()).then_some(0))
        else {
            return;
        };
        self.open_at_index(index, ctx);
    }

    fn render_row_at_index(&self, index: usize, app: &AppContext) -> Box<dyn Element> {
        let Some(row) = self.results.get(index) else {
            return Empty::new().finish();
        };

        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let is_selected = self.selected_index == Some(index);
        let mouse_state = row.mouse_state.clone();
        let display_path = PathBuf::from(&row.matched.display_path);
        let match_result = row.matched.match_result.clone();
        let full_path_display = row.matched.full_path.to_string_lossy().into_owned();

        Hoverable::new(mouse_state, move |mouse_state| {
            let list_highlight_state = ItemHighlightState::new(is_selected, mouse_state);
            let search_highlight_state = SearchHighlightState::new(is_selected, mouse_state);

            let icon_size = 16.0;
            let file_icon_kind = icon_from_file_path(&full_path_display, appearance)
                .map(ImageOrIcon::Image)
                .unwrap_or(ImageOrIcon::Icon(Icon::File));
            let icon_color = list_highlight_state.text_and_icon_color(appearance);
            let file_icon = match file_icon_kind {
                ImageOrIcon::Icon(icon) => {
                    icon.to_warpui_icon(ThemeFill::from(icon_color)).finish()
                }
                ImageOrIcon::Image(image) => image,
            };
            let file_icon_element = Container::new(
                ConstrainedBox::new(file_icon)
                    .with_width(icon_size)
                    .with_height(icon_size)
                    .finish(),
            )
            .with_padding_right(8.)
            .finish();

            let text_fill = match list_highlight_state {
                ItemHighlightState::None => {
                    ThemeFill::Solid(blended_colors::text_sub(theme, theme.background()))
                }
                ItemHighlightState::Hovered => {
                    ThemeFill::Solid(blended_colors::text_main(theme, theme.background()))
                }
                ItemHighlightState::Selected => ThemeFill::Solid(theme.foreground().into()),
            };

            let match_opt = (!match_result.matched_indices.is_empty()).then_some(&match_result);
            let text_row = render_file_search_row(
                &display_path,
                FileSearchRowOptions {
                    match_result: match_opt,
                    item_font_size: Some(14.),
                    path_font_size: Some(12.),
                    highlight_state: search_highlight_state,
                    item_text_fill_override: Some(text_fill),
                    max_combined_length: None,
                    ..Default::default()
                },
                app,
            );

            let content = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(file_icon_element)
                .with_child(Shrinkable::new(1.0, text_row).finish())
                .finish();

            let mut padded =
                Container::new(content).with_padding(Padding::uniform(5.).with_left(6.));

            if let Some(background_fill) = list_highlight_state.background_color(appearance) {
                let corner_radius = list_highlight_state
                    .corner_radius()
                    .unwrap_or_else(|| CornerRadius::with_all(Radius::Pixels(4.)));
                padded = padded
                    .with_background(background_fill)
                    .with_corner_radius(corner_radius);
            }

            let base_row = padded.finish();

            if mouse_state.is_hovered() {
                let tooltip = appearance
                    .ui_builder()
                    .tool_tip(full_path_display.clone())
                    .build()
                    .finish();

                let mut stack = Stack::new().with_child(base_row);
                stack.add_positioned_overlay_child(
                    tooltip,
                    OffsetPositioning::offset_from_parent(
                        vec2f(0., 4.),
                        ParentOffsetBounds::WindowByPosition,
                        ParentAnchor::BottomMiddle,
                        ChildAnchor::TopLeft,
                    ),
                );
                stack.finish()
            } else {
                base_row
            }
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(FileSearchAction::SelectAndOpen(index));
        })
        .finish()
    }

    fn render_results(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        if self.results.is_empty() {
            return None;
        }

        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let handle = self.handle.clone();
        let item_count = self.results.len();

        let build_items = move |range: Range<usize>, app: &AppContext| {
            {
                let view_handle = handle
                    .upgrade(app)
                    .expect("FileSearchView handle should be upgradeable");
                let view = view_handle.as_ref(app);
                (range.start..range.end).map(|idx| view.render_row_at_index(idx, app))
            }
            .collect::<Vec<_>>()
            .into_iter()
        };

        let list = UniformList::new(self.uniform_list_state.clone(), item_count, build_items);

        let scrollable = Scrollable::vertical(
            self.scroll_state.clone(),
            list.finish_scrollable(),
            ScrollbarWidth::Auto,
            theme.nonactive_ui_detail().into(),
            theme.active_ui_detail().into(),
            Fill::None,
        )
        .with_overlayed_scrollbar()
        .finish();

        Some(scrollable)
    }

    fn render_zero_state(
        &self,
        icon: Icon,
        title: impl Into<Cow<'static, str>>,
        body: impl Into<Cow<'static, str>>,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();

        let main_column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Container::new(
                    ConstrainedBox::new(
                        icon.to_warpui_icon(ThemeFill::Solid(internal_colors::neutral_6(theme)))
                            .finish(),
                    )
                    .with_width(24.)
                    .with_height(24.)
                    .finish(),
                )
                .with_margin_bottom(12.)
                .finish(),
            )
            .with_child(
                Text::new(
                    title,
                    appearance.ui_font_family(),
                    appearance.ui_font_size() + 2.,
                )
                .with_style(Properties::default().weight(Weight::Semibold))
                .with_color(theme.sub_text_color(theme.background()).into())
                .finish(),
            )
            .with_child(
                ConstrainedBox::new(
                    Shrinkable::new(
                        1.,
                        FormattedTextElement::from_str(
                            body,
                            appearance.ui_font_family(),
                            appearance.ui_font_size() + 2.,
                        )
                        .with_alignment(TextAlignment::Center)
                        .with_color(theme.disabled_text_color(theme.background()).into())
                        .finish(),
                    )
                    .finish(),
                )
                .with_max_width(425.)
                .finish(),
            )
            .finish();

        Container::new(
            Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_main_axis_alignment(MainAxisAlignment::Center)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Shrinkable::new(1., main_column).finish())
                .finish(),
        )
        .with_horizontal_margin(16.)
        .finish()
    }
}

impl TypedActionView for FileSearchView {
    type Action = FileSearchAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            FileSearchAction::SelectAndOpen(index) => {
                self.open_at_index(*index, ctx);
            }
            FileSearchAction::ResultsUp => {
                self.move_selection(-1, ctx);
            }
            FileSearchAction::ResultsDown => {
                self.move_selection(1, ctx);
            }
            FileSearchAction::ResultsEnter => {
                self.open_selected(ctx);
            }
            FileSearchAction::FocusQueryEditor => {
                self.focus_query_editor(ctx);
            }
            FileSearchAction::Refresh => {
                self.start_indexing(ctx);
            }
            FileSearchAction::ClearQuery => {
                self.query_editor.update(ctx, |editor, ctx| {
                    editor.set_buffer_text("", ctx);
                });
                self.recompute_results(ctx);
                self.focus_query_editor(ctx);
            }
        }
    }
}

impl View for FileSearchView {
    fn ui_name() -> &'static str {
        "FileSearchView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        match self.enablement {
            CodingPanelEnablementState::PendingRemoteSession => {
                return self.render_zero_state(
                    Icon::Loading,
                    "Connecting…",
                    "Find files will be available once the session is ready.",
                    app,
                );
            }
            CodingPanelEnablementState::RemoteSession { .. } => {
                return self.render_zero_state(
                    Icon::AlertTriangle,
                    "Find files unavailable",
                    "Find files currently requires a local workspace directory.",
                    app,
                );
            }
            CodingPanelEnablementState::UnsupportedSession => {
                return self.render_zero_state(
                    Icon::AlertTriangle,
                    "Find files unavailable",
                    "Find files doesn't currently work in Git Bash or WSL.",
                    app,
                );
            }
            CodingPanelEnablementState::Disabled => {
                return self.render_zero_state(
                    Icon::AlertTriangle,
                    "Find files unavailable",
                    "Find files requires access to your local workspace. Open a new session or navigate to an active session to view.",
                    app,
                );
            }
            CodingPanelEnablementState::Enabled => {}
        }

        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();

        let title_label = Text::new_inline("Find files", appearance.ui_font_family(), 14.)
            .with_color(blended_colors::text_sub(theme, theme.background()))
            .finish();

        let is_query_empty = self.query_editor.as_ref(app).is_empty(app);
        let mut editor_row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Shrinkable::new(
                    1.0,
                    Clipped::new(ChildView::new(&self.query_editor).finish()).finish(),
                )
                .finish(),
            );
        if !is_query_empty {
            editor_row
                .add_child(Container::new(ChildView::new(&self.clear_button).finish()).finish());
        }
        editor_row
            .add_child(Container::new(ChildView::new(&self.refresh_button).finish()).finish());

        let query_row_container = Container::new(editor_row.finish())
            .with_padding(Padding::uniform(6.))
            .with_border(Border::all(BORDER_WIDTH).with_border_fill(theme.surface_3()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(BORDER_RADIUS)))
            .with_margin_top(4.)
            .with_margin_bottom(4.)
            .finish();

        let query_row = EventHandler::new(query_row_container)
            .on_left_mouse_down(|ctx, _, _| {
                ctx.dispatch_typed_action(FileSearchAction::FocusQueryEditor);
                DispatchEventResult::StopPropagation
            })
            .finish();

        let total_indexed = self.indexed_files.len();
        let shown_count = self.results.len();
        let status_message = if self.is_indexing {
            "Indexing files…".to_string()
        } else if self.search_roots.is_empty() {
            "No active directory".to_string()
        } else if total_indexed == 0 {
            "No files found in workspace".to_string()
        } else if !is_query_empty && shown_count == 0 {
            "No matching files".to_string()
        } else if self.index_truncated {
            format!("Showing {shown_count} of {total_indexed}+ files")
        } else if is_query_empty {
            format!("{total_indexed} files")
        } else {
            format!("{shown_count} of {total_indexed} files")
        };

        let status_text = Span::new(
            status_message,
            UiComponentStyles {
                font_family_id: Some(appearance.ui_font_family()),
                font_size: Some(12.),
                font_color: Some(blended_colors::text_disabled(theme, theme.background())),
                ..Default::default()
            },
        )
        .with_soft_wrap()
        .build()
        .finish();

        let header_column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(title_label)
            .with_child(query_row)
            .with_child(status_text)
            .finish();

        let header_section = Container::new(header_column)
            .with_padding(Padding::uniform(12.).with_top(4.).with_bottom(8.))
            .finish();

        let mut body = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(header_section);

        if let Some(results) = self.render_results(app) {
            let results_section = Container::new(results)
                .with_horizontal_padding(12.)
                .finish();
            body = body.with_child(Shrinkable::new(1.0, results_section).finish());
        } else if !self.is_indexing && self.search_roots.is_empty() {
            body = body.with_child(
                Shrinkable::new(
                    1.0,
                    self.render_zero_state(
                        Icon::FileSearch,
                        "Find files",
                        "Quickly jump to files by name across your current directories.",
                        app,
                    ),
                )
                .finish(),
            );
        }

        EventHandler::new(body.finish())
            .on_left_mouse_down(|ctx, _, _| {
                ctx.dispatch_typed_action(FileSearchAction::FocusQueryEditor);
                DispatchEventResult::StopPropagation
            })
            .finish()
    }
}
