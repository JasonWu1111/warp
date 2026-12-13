use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use pathfinder_color::ColorU;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::color::blend::Blend;
use warp_core::ui::color::coloru_with_opacity;
use warp_core::ui::theme::color::internal_colors;
use warpui::clipboard::ClipboardContent;
use warpui::elements::new_scrollable::{NewScrollable, ScrollableAppearance, SingleAxisConfig};
use warpui::elements::{
    AnchorPair, Border, ChildView, ClippedScrollStateHandle, ConstrainedBox, Container,
    CornerRadius, CrossAxisAlignment, DEFAULT_UI_LINE_HEIGHT_RATIO, Element, Empty,
    Fill as ElementFill, Flex, Hoverable, MainAxisAlignment, MainAxisSize, MouseStateHandle,
    OffsetPositioning, OffsetType, ParentElement, PositionedElementOffsetBounds, PositioningAxis,
    Radius, SavePosition, ScrollbarWidth, Shrinkable, Stack, Text, XAxisAnchor, YAxisAnchor,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::{ClipConfig, ClipDirection, ClipStyle};
use warpui::{
    AppContext, Entity, EntityId, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle,
};

use super::types::{PinnedItem, PinnedItemKind};
use super::{PinnedItemsModel, PinnedItemsModelEvent};
use crate::ui_components::icons::Icon;
use crate::view_components::action_button::{ActionButton, ButtonSize, NakedTheme};
use crate::view_components::{DismissibleToast, ToastFlavor};
use crate::workspace::ToastStack;

const BAR_HEIGHT: f32 = 46.;
const ACCENT_RAIL_WIDTH: f32 = 3.;
const CHIP_HEIGHT: f32 = 32.;
const CHIP_RADIUS: f32 = 8.;
const CHIP_MAX_LABEL_WIDTH: f32 = 340.;
const CHIP_ROW_GAP: f32 = 8.;
const EXPANDED_LIST_MAX_HEIGHT: f32 = 320.;
const HOVER_CARD_MAX_WIDTH: f32 = 520.;
const HOVER_CARD_MAX_CHARS: usize = 1200;
const SCROLLBAR_WIDTH: f32 = 5.;
const SCROLLBAR_GUTTER: f32 = 6.;
const MINI_BUTTON_SIZE: f32 = 22.;
const MINI_ICON_SIZE: f32 = 13.;

#[derive(Clone, Debug)]
pub enum PinnedItemsBarEvent {
    OpenUrl(String),
    OpenFilePath {
        path: String,
        line: Option<usize>,
        column: Option<usize>,
    },
}

#[derive(Clone, Debug)]
pub enum PinnedItemsBarAction {
    ToggleExpanded,
    ActivateItem(String),
    CopyItem(String),
    ToggleItemDetail(String),
    ExpandItemInList(String),
    RemoveItem(String),
    ClearAll,
    SetHoveredItem(Option<String>),
}

#[derive(Default)]
struct ItemMouseStates {
    container: MouseStateHandle,
    body: MouseStateHandle,
    copy: MouseStateHandle,
    expand: MouseStateHandle,
    delete: MouseStateHandle,
}

fn chip_position_id(view_id: EntityId, item_id: &str) -> String {
    format!("pinned_items_bar:{view_id:?}:chip:{item_id}")
}

/// Top strip rendered above terminal output displaying items pinned for this terminal pane.
pub struct PinnedItemsBarView {
    view_id: EntityId,
    pane_key: String,
    is_expanded: bool,
    expanded_item_ids: HashSet<String>,
    hovered_item_id: Option<String>,
    horizontal_scroll_state: ClippedScrollStateHandle,
    vertical_scroll_state: ClippedScrollStateHandle,
    badge_mouse_state: MouseStateHandle,
    item_mouse_states: RefCell<HashMap<String, ItemMouseStates>>,
    expand_button: ViewHandle<ActionButton>,
    collapse_button: ViewHandle<ActionButton>,
    clear_all_button: ViewHandle<ActionButton>,
}

impl Entity for PinnedItemsBarView {
    type Event = PinnedItemsBarEvent;
}

impl PinnedItemsBarView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        if ctx.has_singleton_model::<PinnedItemsModel>() {
            let model_handle = PinnedItemsModel::handle(ctx);
            ctx.subscribe_to_model(&model_handle, |me, _, event, ctx| {
                let PinnedItemsModelEvent::Changed { pane_key } = event;
                if *pane_key == me.pane_key {
                    me.prune_stale_state(ctx);
                    ctx.notify();
                }
            });
        }

        let expand_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Expand", NakedTheme)
                .with_icon(Icon::ChevronDown)
                .with_tooltip("Expand pinned items")
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(PinnedItemsBarAction::ToggleExpanded);
                })
        });
        let collapse_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Collapse", NakedTheme)
                .with_icon(Icon::ChevronUp)
                .with_tooltip("Collapse pinned items")
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(PinnedItemsBarAction::ToggleExpanded);
                })
        });
        let clear_all_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Clear", NakedTheme)
                .with_icon(Icon::Trash)
                .with_tooltip("Clear all pinned items")
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(PinnedItemsBarAction::ClearAll);
                })
        });

        let view_id = ctx.view_id();
        Self {
            view_id,
            pane_key: format!("view-{view_id:?}"),
            is_expanded: false,
            expanded_item_ids: HashSet::new(),
            hovered_item_id: None,
            horizontal_scroll_state: ClippedScrollStateHandle::default(),
            vertical_scroll_state: ClippedScrollStateHandle::default(),
            badge_mouse_state: MouseStateHandle::default(),
            item_mouse_states: RefCell::new(HashMap::new()),
            expand_button,
            collapse_button,
            clear_all_button,
        }
    }

    pub fn pane_key(&self) -> &str {
        &self.pane_key
    }

    pub fn set_pane_key(&mut self, pane_key: String, ctx: &mut ViewContext<Self>) {
        if self.pane_key == pane_key {
            return;
        }
        self.pane_key = pane_key;
        self.hovered_item_id = None;
        self.expanded_item_ids.clear();
        self.item_mouse_states.borrow_mut().clear();
        ctx.notify();
    }

    pub fn has_items(&self, app: &AppContext) -> bool {
        !self.items(app).is_empty()
    }

    fn items<'a>(&self, app: &'a AppContext) -> &'a [PinnedItem] {
        if !app.has_singleton_model::<PinnedItemsModel>() {
            return &[];
        }
        PinnedItemsModel::as_ref(app).items_for(&self.pane_key)
    }

    fn prune_stale_state(&mut self, ctx: &AppContext) {
        let valid_ids: HashSet<String> =
            self.items(ctx).iter().map(|item| item.id.clone()).collect();
        self.expanded_item_ids.retain(|id| valid_ids.contains(id));
        if self
            .hovered_item_id
            .as_ref()
            .is_some_and(|id| !valid_ids.contains(id))
        {
            self.hovered_item_id = None;
        }
        self.item_mouse_states
            .borrow_mut()
            .retain(|id, _| valid_ids.contains(id));
        if valid_ids.is_empty() {
            self.is_expanded = false;
        }
    }

    fn copy_item_to_clipboard(&self, item: &PinnedItem, ctx: &mut ViewContext<Self>) {
        ctx.clipboard()
            .write(ClipboardContent::plain_text(item.kind.copy_text()));
        let message = match &item.kind {
            PinnedItemKind::Text { .. } => "Copied pinned text",
            PinnedItemKind::Url { .. } => "Copied pinned link",
            PinnedItemKind::FilePath { .. } => "Copied pinned file path",
        };
        show_info_toast(message.to_string(), ctx);
    }

    fn activate_item(&self, item: &PinnedItem, ctx: &mut ViewContext<Self>) {
        match &item.kind {
            PinnedItemKind::Url { url, .. } => {
                ctx.emit(PinnedItemsBarEvent::OpenUrl(url.clone()));
            }
            PinnedItemKind::FilePath { path, line, column } => {
                ctx.emit(PinnedItemsBarEvent::OpenFilePath {
                    path: path.clone(),
                    line: *line,
                    column: *column,
                });
            }
            PinnedItemKind::Text { .. } => {
                self.copy_item_to_clipboard(item, ctx);
            }
        }
    }

    fn render_header_strip(
        &self,
        items: &[PinnedItem],
        view_id: EntityId,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let accent: ColorU = theme.accent().into();
        let fg: ColorU = theme.foreground().into();
        let on_accent_fg: ColorU = theme.font_color(theme.accent()).into();
        let subtle_fg = coloru_with_opacity(fg, 72);
        let badge_border = internal_colors::accent_overlay_3(theme);
        let ui_font = appearance.ui_font_family();
        let font_size = appearance.monospace_font_size().clamp(12., 14.);

        let count_text = items.len().to_string();
        let badge_inner = Hoverable::new(self.badge_mouse_state.clone(), move |hover_state| {
            let pin_icon =
                ConstrainedBox::new(Icon::PinFilled.to_warpui_icon(accent.into()).finish())
                    .with_width(14.)
                    .with_height(14.)
                    .finish();
            let title = Text::new("Pinned", ui_font, font_size)
                .with_color(fg)
                .with_style(Properties::default().weight(Weight::Medium))
                .soft_wrap(false)
                .finish();
            let count_pill = Container::new(
                Text::new(count_text.clone(), ui_font, (font_size - 1.).max(11.))
                    .with_color(on_accent_fg)
                    .with_style(Properties::default().weight(Weight::Medium))
                    .soft_wrap(false)
                    .finish(),
            )
            .with_padding_left(6.)
            .with_padding_right(6.)
            .with_padding_top(1.)
            .with_padding_bottom(1.)
            .with_background_color(accent)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.)))
            .finish();
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.)
                .with_child(pin_icon)
                .with_child(title)
                .with_child(count_pill)
                .finish();
            let bg = if hover_state.is_hovered() || hover_state.is_clicked() {
                coloru_with_opacity(accent, 28)
            } else {
                coloru_with_opacity(accent, 18)
            };
            ConstrainedBox::new(
                Container::new(row)
                    .with_padding_left(9.)
                    .with_padding_right(7.)
                    .with_padding_top(4.)
                    .with_padding_bottom(4.)
                    .with_background_color(bg)
                    .with_border(Border::all(1.).with_border_fill(badge_border))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CHIP_RADIUS)))
                    .finish(),
            )
            .with_min_height(CHIP_HEIGHT)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(PinnedItemsBarAction::ToggleExpanded);
        })
        .finish();

        let middle: Box<dyn Element> = if self.is_expanded {
            let label = if items.len() == 1 {
                "1 pinned item".to_string()
            } else {
                format!("{} pinned items", items.len())
            };
            Container::new(
                Text::new(label, ui_font, font_size)
                    .with_color(subtle_fg)
                    .soft_wrap(false)
                    .finish(),
            )
            .with_padding_left(4.)
            .finish()
        } else {
            let mut chip_row = Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(CHIP_ROW_GAP);

            {
                let mut mouse_states = self.item_mouse_states.borrow_mut();
                for item in items {
                    let states = mouse_states.entry(item.id.clone()).or_default();
                    chip_row.add_child(render_compact_chip(item, view_id, states, appearance));
                }
            }

            NewScrollable::horizontal(
                SingleAxisConfig::Clipped {
                    handle: self.horizontal_scroll_state.clone(),
                    child: Container::new(chip_row.finish())
                        .with_padding_bottom(SCROLLBAR_GUTTER)
                        .with_padding_top(SCROLLBAR_GUTTER)
                        .finish(),
                },
                theme.nonactive_ui_detail().into(),
                theme.active_ui_detail().into(),
                ElementFill::None,
            )
            .with_horizontal_scrollbar(ScrollableAppearance::new(
                ScrollbarWidth::Custom(SCROLLBAR_WIDTH),
                true,
            ))
            .with_remap_cross_axis_wheel_to_main_axis(true)
            .with_propagate_mousewheel_if_not_handled(true)
            .finish()
        };

        let toggle_button = if self.is_expanded {
            ChildView::new(&self.collapse_button).finish()
        } else {
            ChildView::new(&self.expand_button).finish()
        };

        let trailing = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(2.)
            .with_child(toggle_button)
            .with_child(ChildView::new(&self.clear_all_button).finish())
            .finish();

        let header_row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.)
            .with_child(badge_inner)
            .with_child(Shrinkable::new(1., middle).finish())
            .with_child(trailing)
            .finish();

        ConstrainedBox::new(
            Container::new(header_row)
                .with_padding_left(12.)
                .with_padding_right(10.)
                .with_padding_top(3.)
                .with_padding_bottom(3.)
                .finish(),
        )
        .with_min_height(BAR_HEIGHT)
        .finish()
    }

    fn render_expanded_list(&self, items: &[PinnedItem], app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();

        let mut list = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.);

        {
            let mut mouse_states = self.item_mouse_states.borrow_mut();
            for item in items {
                let states = mouse_states.entry(item.id.clone()).or_default();
                let is_item_expanded = self.expanded_item_ids.contains(&item.id);
                list.add_child(render_expanded_row(
                    item,
                    is_item_expanded,
                    states,
                    appearance,
                ));
            }
        }

        let scrollable = NewScrollable::vertical(
            SingleAxisConfig::Clipped {
                handle: self.vertical_scroll_state.clone(),
                child: Container::new(list.finish())
                    .with_padding_left(10.)
                    .with_padding_right(10.)
                    .with_padding_top(4.)
                    .with_padding_bottom(8.)
                    .finish(),
            },
            theme.nonactive_ui_detail().into(),
            theme.active_ui_detail().into(),
            ElementFill::None,
        )
        .with_vertical_scrollbar(ScrollableAppearance::new(
            ScrollbarWidth::Custom(SCROLLBAR_WIDTH),
            true,
        ))
        .with_propagate_mousewheel_if_not_handled(true)
        .finish();

        ConstrainedBox::new(scrollable)
            .with_max_height(EXPANDED_LIST_MAX_HEIGHT)
            .finish()
    }
}

impl TypedActionView for PinnedItemsBarView {
    type Action = PinnedItemsBarAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            PinnedItemsBarAction::ToggleExpanded => {
                self.is_expanded = !self.is_expanded;
                if self.is_expanded {
                    self.hovered_item_id = None;
                }
                ctx.notify();
            }
            PinnedItemsBarAction::ActivateItem(item_id) => {
                let item = self.items(ctx).iter().find(|i| i.id == *item_id).cloned();
                if let Some(item) = item {
                    self.activate_item(&item, ctx);
                }
            }
            PinnedItemsBarAction::CopyItem(item_id) => {
                let item = self.items(ctx).iter().find(|i| i.id == *item_id).cloned();
                if let Some(item) = item {
                    self.copy_item_to_clipboard(&item, ctx);
                }
            }
            PinnedItemsBarAction::ToggleItemDetail(item_id) => {
                if !self.expanded_item_ids.remove(item_id) {
                    self.expanded_item_ids.insert(item_id.clone());
                }
                ctx.notify();
            }
            PinnedItemsBarAction::ExpandItemInList(item_id) => {
                self.is_expanded = true;
                self.hovered_item_id = None;
                self.expanded_item_ids.insert(item_id.clone());
                ctx.notify();
            }
            PinnedItemsBarAction::RemoveItem(item_id) => {
                if ctx.has_singleton_model::<PinnedItemsModel>() {
                    let pane_key = self.pane_key.clone();
                    PinnedItemsModel::handle(ctx).update(ctx, |model, ctx| {
                        model.remove_item(&pane_key, item_id, ctx);
                    });
                }
            }
            PinnedItemsBarAction::ClearAll => {
                if ctx.has_singleton_model::<PinnedItemsModel>() {
                    let pane_key = self.pane_key.clone();
                    let removed = PinnedItemsModel::handle(ctx)
                        .update(ctx, |model, ctx| model.clear_pane(&pane_key, ctx));
                    if removed > 0 {
                        let message = if removed == 1 {
                            "Cleared 1 pinned item".to_string()
                        } else {
                            format!("Cleared {removed} pinned items")
                        };
                        show_info_toast(message, ctx);
                    }
                }
            }
            PinnedItemsBarAction::SetHoveredItem(item_id) => {
                if self.hovered_item_id != *item_id {
                    self.hovered_item_id = item_id.clone();
                    ctx.notify();
                }
            }
        }
    }
}

impl View for PinnedItemsBarView {
    fn ui_name() -> &'static str {
        "PinnedItemsBarView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let items = self.items(app);
        if items.is_empty() {
            return Empty::new().finish();
        }

        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let view_id = self.view_id;

        let mut column = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_header_strip(items, view_id, app));

        if self.is_expanded {
            column.add_child(self.render_expanded_list(items, app));
        }

        let dock_bg = theme.surface_2().blend(&theme.accent().with_opacity(10));
        let accent_rail = ConstrainedBox::new(
            Container::new(Empty::new().finish())
                .with_background(theme.accent())
                .finish(),
        )
        .with_width(ACCENT_RAIL_WIDTH)
        .finish();

        let bar_with_rail = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(accent_rail)
            .with_child(Shrinkable::new(1., column.finish()).finish())
            .finish();

        let bar = Container::new(bar_with_rail)
            .with_background(dock_bg)
            .with_border(
                Border::bottom(1.5).with_border_fill(internal_colors::accent_overlay_3(theme)),
            )
            .finish();

        // Render the hover preview card only in compact chip mode and only when the pointer is
        // still genuinely over the hovered chip (defending against missed hover-out callbacks).
        let hover_overlay = if self.is_expanded {
            None
        } else {
            self.hovered_item_id.as_ref().and_then(|hovered_id| {
                let mouse_states = self.item_mouse_states.borrow();
                let still_over = mouse_states
                    .get(hovered_id)
                    .and_then(|states| {
                        states
                            .container
                            .lock()
                            .ok()
                            .map(|s| s.is_mouse_over_element())
                    })
                    .unwrap_or(false);
                drop(mouse_states);
                if !still_over {
                    return None;
                }
                let item = items.iter().find(|i| i.id == *hovered_id)?;
                Some((
                    chip_position_id(view_id, hovered_id),
                    render_hover_preview_card(item, appearance),
                ))
            })
        };

        if let Some((position_id, card)) = hover_overlay {
            let mut stack = Stack::new();
            stack.add_child(bar);
            stack.add_positioned_overlay_child(
                card,
                OffsetPositioning::from_axes(
                    PositioningAxis::relative_to_stack_child(
                        &position_id,
                        PositionedElementOffsetBounds::WindowByPosition,
                        OffsetType::Pixel(0.),
                        AnchorPair::new(XAxisAnchor::Left, XAxisAnchor::Left),
                    )
                    .with_conditional_anchor(),
                    PositioningAxis::relative_to_stack_child(
                        &position_id,
                        PositionedElementOffsetBounds::WindowByPosition,
                        OffsetType::Pixel(6.),
                        AnchorPair::new(YAxisAnchor::Bottom, YAxisAnchor::Top),
                    )
                    .with_conditional_anchor(),
                ),
            );
            stack.finish()
        } else {
            bar
        }
    }
}

fn item_icon(kind: &PinnedItemKind) -> Icon {
    match kind {
        PinnedItemKind::Text { .. } => Icon::TextBlock,
        PinnedItemKind::Url { .. } => Icon::Link,
        PinnedItemKind::FilePath { .. } => Icon::File,
    }
}

fn render_mini_icon_button(
    icon: Icon,
    icon_color: ColorU,
    hover_bg: ColorU,
    mouse_state: MouseStateHandle,
    action: PinnedItemsBarAction,
) -> Box<dyn Element> {
    Hoverable::new(mouse_state, move |hover_state| {
        let glyph = ConstrainedBox::new(icon.to_warpui_icon(icon_color.into()).finish())
            .with_width(MINI_ICON_SIZE)
            .with_height(MINI_ICON_SIZE)
            .finish();
        let pad = (MINI_BUTTON_SIZE - MINI_ICON_SIZE) / 2.;
        let mut container = Container::new(glyph)
            .with_horizontal_padding(pad)
            .with_vertical_padding(pad)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
        if hover_state.is_hovered() || hover_state.is_clicked() {
            container = container.with_background_color(hover_bg);
        }
        container.finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(action.clone());
    })
    .finish()
}

fn render_compact_chip(
    item: &PinnedItem,
    view_id: EntityId,
    states: &ItemMouseStates,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let fg: ColorU = theme.foreground().into();
    let accent: ColorU = theme.accent().into();
    let is_link = item.kind.is_link();
    let icon_color = if is_link {
        accent
    } else {
        coloru_with_opacity(fg, 85)
    };
    let label_color = if is_link { accent } else { fg };
    let subtle_icon_color = coloru_with_opacity(fg, 72);
    let hover_btn_bg = coloru_with_opacity(fg, 16);
    let chip_border = if is_link {
        internal_colors::accent_overlay_3(theme)
    } else {
        internal_colors::fg_overlay_3(theme)
    };
    let chip_hover_border = if is_link {
        theme.accent()
    } else {
        internal_colors::fg_overlay_5(theme)
    };
    let chip_bg = theme.surface_1();
    let chip_hover_bg = theme.surface_1().blend(&theme.accent().with_opacity(12));
    let ui_font = appearance.ui_font_family();
    let font_size = appearance.monospace_font_size().clamp(12., 14.);

    let icon = item_icon(&item.kind);
    let label_str = item.kind.display_label();
    let multiline_badge = match &item.kind {
        PinnedItemKind::Text { .. } if item.kind.text_line_count() > 1 => {
            Some(format!("{} lines", item.kind.text_line_count()))
        }
        _ => None,
    };

    let item_id_activate = item.id.clone();
    let body = Hoverable::new(states.body.clone(), move |_| {
        let icon_el = ConstrainedBox::new(icon.to_warpui_icon(icon_color.into()).finish())
            .with_width(14.)
            .with_height(14.)
            .finish();
        let label_el = ConstrainedBox::new(
            Text::new(label_str.clone(), ui_font, font_size)
                .with_color(label_color)
                .soft_wrap(false)
                .with_clip(ClipConfig {
                    direction: ClipDirection::End,
                    style: ClipStyle::Ellipsis,
                })
                .finish(),
        )
        .with_max_width(CHIP_MAX_LABEL_WIDTH)
        .finish();

        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.)
            .with_child(icon_el)
            .with_child(label_el);

        if let Some(badge) = &multiline_badge {
            let badge_el = Container::new(
                Text::new(badge.clone(), ui_font, (font_size - 1.5).max(10.5))
                    .with_color(subtle_icon_color)
                    .soft_wrap(false)
                    .finish(),
            )
            .with_padding_left(5.)
            .with_padding_right(5.)
            .with_padding_top(1.5)
            .with_padding_bottom(1.5)
            .with_background_color(coloru_with_opacity(accent, 14))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .finish();
            row.add_child(badge_el);
        }

        Container::new(row.finish())
            .with_padding_left(9.)
            .with_padding_right(4.)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(PinnedItemsBarAction::ActivateItem(item_id_activate.clone()));
    })
    .finish();

    let expand_btn = item.kind.is_multiline_or_long().then(|| {
        render_mini_icon_button(
            Icon::ChevronDown,
            subtle_icon_color,
            hover_btn_bg,
            states.expand.clone(),
            PinnedItemsBarAction::ExpandItemInList(item.id.clone()),
        )
    });
    let copy_btn = render_mini_icon_button(
        Icon::Copy,
        subtle_icon_color,
        hover_btn_bg,
        states.copy.clone(),
        PinnedItemsBarAction::CopyItem(item.id.clone()),
    );
    let delete_btn = render_mini_icon_button(
        Icon::X,
        subtle_icon_color,
        hover_btn_bg,
        states.delete.clone(),
        PinnedItemsBarAction::RemoveItem(item.id.clone()),
    );

    let item_id_hover = item.id.clone();
    let position_id = chip_position_id(view_id, &item.id);
    let chip = Hoverable::new(states.container.clone(), move |hover_state| {
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(3.)
            .with_child(body);
        if let Some(expand_btn) = expand_btn {
            row.add_child(expand_btn);
        }
        row.add_child(copy_btn);
        row.add_child(delete_btn);
        let is_hovered = hover_state.is_hovered();
        let bg = if is_hovered { chip_hover_bg } else { chip_bg };
        let border = if is_hovered {
            chip_hover_border
        } else {
            chip_border
        };
        ConstrainedBox::new(
            Container::new(row.finish())
                .with_padding_right(5.)
                .with_background(bg)
                .with_border(Border::all(1.).with_border_fill(border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CHIP_RADIUS)))
                .finish(),
        )
        .with_min_height(CHIP_HEIGHT)
        .finish()
    })
    .with_defer_events_to_children()
    .on_hover(move |is_hovered, ctx, _, _| {
        let hovered = if is_hovered {
            Some(item_id_hover.clone())
        } else {
            None
        };
        ctx.dispatch_typed_action(PinnedItemsBarAction::SetHoveredItem(hovered));
    })
    .finish();

    SavePosition::new(chip, &position_id).finish()
}

fn render_expanded_row(
    item: &PinnedItem,
    is_item_expanded: bool,
    states: &ItemMouseStates,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let fg: ColorU = theme.foreground().into();
    let accent: ColorU = theme.accent().into();
    let subtle_fg = coloru_with_opacity(fg, 65);
    let icon_color = if item.kind.is_link() {
        accent
    } else {
        subtle_fg
    };
    let hover_btn_bg = coloru_with_opacity(fg, 14);
    let row_bg = theme.surface_1();
    let row_hover_bg = theme.surface_1().blend(&theme.accent().with_opacity(10));
    let outline = if item.kind.is_link() {
        internal_colors::accent_overlay_3(theme)
    } else {
        internal_colors::fg_overlay_3(theme)
    };
    let ui_font = appearance.ui_font_family();
    let mono_font = appearance.monospace_font_family();
    let font_size = appearance.monospace_font_size().clamp(12., 14.);

    let icon = item_icon(&item.kind);
    let is_expandable = item.kind.is_multiline_or_long();
    let display_text = if is_item_expanded {
        item.kind.preview_body()
    } else {
        item.kind.display_label()
    };
    let use_mono = !is_item_expanded && item.kind.is_link()
        || matches!(item.kind, PinnedItemKind::Text { .. }) && is_item_expanded;

    let item_id_activate = item.id.clone();
    let is_link = item.kind.is_link();
    let secondary_url = match &item.kind {
        PinnedItemKind::Url {
            url,
            label: Some(_),
        } if !is_item_expanded => Some(url.clone()),
        _ => None,
    };
    let body = Hoverable::new(states.body.clone(), move |_| {
        let icon_el = ConstrainedBox::new(icon.to_warpui_icon(icon_color.into()).finish())
            .with_width(13.)
            .with_height(13.)
            .finish();

        let text_el = if is_item_expanded {
            Text::new(
                display_text.clone(),
                if use_mono { mono_font } else { ui_font },
                font_size,
            )
            .with_color(fg)
            .with_line_height_ratio(DEFAULT_UI_LINE_HEIGHT_RATIO)
            .soft_wrap(true)
            .finish()
        } else {
            Text::new(
                display_text.clone(),
                if use_mono { mono_font } else { ui_font },
                font_size,
            )
            .with_color(if is_link { accent } else { fg })
            .soft_wrap(false)
            .with_clip(ClipConfig {
                direction: ClipDirection::End,
                style: ClipStyle::Ellipsis,
            })
            .finish()
        };

        let mut text_col = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(2.)
            .with_child(text_el);

        if let Some(url) = secondary_url {
            text_col.add_child(
                Text::new(url, mono_font, (font_size - 1.5).max(10.))
                    .with_color(subtle_fg)
                    .soft_wrap(false)
                    .with_clip(ClipConfig {
                        direction: ClipDirection::End,
                        style: ClipStyle::Ellipsis,
                    })
                    .finish(),
            );
        }

        let align = if is_item_expanded {
            CrossAxisAlignment::Start
        } else {
            CrossAxisAlignment::Center
        };

        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(align)
            .with_spacing(6.)
            .with_child(icon_el)
            .with_child(Shrinkable::new(1., text_col.finish()).finish())
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action(PinnedItemsBarAction::ActivateItem(item_id_activate.clone()));
    })
    .finish();

    let mut controls = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.);

    if is_expandable {
        let toggle_icon = if is_item_expanded {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        };
        controls.add_child(render_mini_icon_button(
            toggle_icon,
            subtle_fg,
            hover_btn_bg,
            states.expand.clone(),
            PinnedItemsBarAction::ToggleItemDetail(item.id.clone()),
        ));
    }

    controls.add_child(render_mini_icon_button(
        Icon::Copy,
        subtle_fg,
        hover_btn_bg,
        states.copy.clone(),
        PinnedItemsBarAction::CopyItem(item.id.clone()),
    ));
    controls.add_child(render_mini_icon_button(
        Icon::X,
        subtle_fg,
        hover_btn_bg,
        states.delete.clone(),
        PinnedItemsBarAction::RemoveItem(item.id.clone()),
    ));

    Hoverable::new(states.container.clone(), move |hover_state| {
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(8.)
            .with_child(Shrinkable::new(1., body).finish())
            .with_child(controls.finish())
            .finish();
        let bg = if hover_state.is_hovered() {
            row_hover_bg
        } else {
            row_bg
        };
        Container::new(row)
            .with_padding_left(10.)
            .with_padding_right(8.)
            .with_padding_top(8.)
            .with_padding_bottom(8.)
            .with_background(bg)
            .with_border(Border::all(1.).with_border_fill(outline))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CHIP_RADIUS)))
            .finish()
    })
    .with_defer_events_to_children()
    .finish()
}

fn render_hover_preview_card(item: &PinnedItem, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    let fg: ColorU = theme.foreground().into();
    let accent: ColorU = theme.accent().into();
    let subtle_fg = coloru_with_opacity(fg, 65);
    let ui_font = appearance.ui_font_family();
    let mono_font = appearance.monospace_font_family();
    let font_size = appearance.monospace_font_size().clamp(12., 14.);

    let badge = Container::new(
        Text::new(item.kind.kind_badge(), ui_font, (font_size - 1.).max(10.))
            .with_color(if item.kind.is_link() { accent } else { fg })
            .with_style(Properties::default().weight(Weight::Medium))
            .soft_wrap(false)
            .finish(),
    )
    .with_padding_left(5.)
    .with_padding_right(5.)
    .with_padding_top(1.)
    .with_padding_bottom(1.)
    .with_background_color(coloru_with_opacity(
        if item.kind.is_link() { accent } else { fg },
        14,
    ))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
    .finish();

    let action_hint = if item.kind.is_link() {
        "Click to open"
    } else {
        "Click to copy"
    };
    let header = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.)
        .with_child(badge)
        .with_child(
            Text::new(action_hint, ui_font, (font_size - 1.).max(10.))
                .with_color(subtle_fg)
                .soft_wrap(false)
                .finish(),
        )
        .finish();

    let preview_raw = item.kind.preview_body();
    let preview_text = truncate_preview(&preview_raw, HOVER_CARD_MAX_CHARS);
    let body_el = Text::new(preview_text, mono_font, font_size)
        .with_color(fg)
        .with_line_height_ratio(DEFAULT_UI_LINE_HEIGHT_RATIO)
        .soft_wrap(true)
        .finish();

    let column = Flex::column()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.)
        .with_child(header)
        .with_child(body_el)
        .finish();

    let card = Container::new(column)
        .with_padding_left(12.)
        .with_padding_right(12.)
        .with_padding_top(10.)
        .with_padding_bottom(10.)
        .with_background(theme.surface_2())
        .with_border(Border::all(1.5).with_border_fill(internal_colors::accent_overlay_3(theme)))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.)))
        .finish();

    ConstrainedBox::new(card)
        .with_max_width(HOVER_CARD_MAX_WIDTH)
        .finish()
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

fn show_info_toast(message: String, ctx: &mut ViewContext<PinnedItemsBarView>) {
    if ctx.has_singleton_model::<ToastStack>() {
        let window_id = ctx.window_id();
        ToastStack::handle(ctx).update(ctx, |toast_stack, ctx| {
            let toast = DismissibleToast::new(message, ToastFlavor::Default);
            toast_stack.add_ephemeral_toast(toast, window_id, ctx);
        });
    }
}
