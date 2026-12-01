use std::collections::HashSet;

use pathfinder_color::ColorU;
use pathfinder_geometry::vector::vec2f;
use warp_core::ui::Icon;
use warpui::elements::{
    Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Dismiss,
    DispatchEventResult, DropShadow, Empty, EventHandler, Expanded, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, MouseStateHandle, ParentElement as _, Radius, Shrinkable,
    Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{
    AppContext, Element, Entity, SingletonEntity as _, TypedActionView, View, ViewContext,
};

use crate::appearance::Appearance;
use crate::token_usage::types::{
    ProviderUsageBreakdown, TokenCounters, TokenDisplayMode, TokenUsageProvider, TokenUsageRange,
    format_compact_tokens, format_exact_tokens, format_percent,
};
use crate::token_usage::{TokenUsageEvent, TokenUsageModel};
use crate::ui_components::blended_colors;

const POPOVER_WIDTH: f32 = 384.;
const BAR_HEIGHT: f32 = 6.;
const PROVIDER_BAR_HEIGHT: f32 = 4.;
const SWATCH_SIZE: f32 = 7.;
const MAX_VISIBLE_MODELS_PER_PROVIDER: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenUsagePopoverEvent {
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenUsagePopoverAction {
    SelectRange(TokenUsageRange),
    SelectDisplayMode(TokenDisplayMode),
    ToggleProviderExpanded(TokenUsageProvider),
    Refresh,
    RequestClose,
}

pub struct TokenUsagePopoverView {
    expanded_providers: HashSet<TokenUsageProvider>,
    refresh_mouse_state: MouseStateHandle,
    range_mouse_states: [MouseStateHandle; 3],
    mode_mouse_states: [MouseStateHandle; 2],
    provider_mouse_states: [MouseStateHandle; 4],
}

impl Entity for TokenUsagePopoverView {
    type Event = TokenUsagePopoverEvent;
}

impl TypedActionView for TokenUsagePopoverView {
    type Action = TokenUsagePopoverAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match *action {
            TokenUsagePopoverAction::SelectRange(range) => {
                TokenUsageModel::handle(ctx).update(ctx, |model, ctx| {
                    model.set_selected_range(range, ctx);
                });
            }
            TokenUsagePopoverAction::SelectDisplayMode(mode) => {
                TokenUsageModel::handle(ctx).update(ctx, |model, ctx| {
                    model.set_display_mode(mode, ctx);
                });
            }
            TokenUsagePopoverAction::ToggleProviderExpanded(provider) => {
                if !self.expanded_providers.remove(&provider) {
                    self.expanded_providers.insert(provider);
                }
                ctx.notify();
            }
            TokenUsagePopoverAction::Refresh => {
                TokenUsageModel::handle(ctx).update(ctx, |model, ctx| {
                    model.request_refresh(true, ctx);
                });
            }
            TokenUsagePopoverAction::RequestClose => {
                ctx.emit(TokenUsagePopoverEvent::Close);
            }
        }
    }
}

impl TokenUsagePopoverView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let model = TokenUsageModel::handle(ctx);
        ctx.subscribe_to_model(&model, |_, _, event, ctx| match event {
            TokenUsageEvent::Updated => ctx.notify(),
        });

        Self {
            expanded_providers: HashSet::new(),
            refresh_mouse_state: MouseStateHandle::default(),
            range_mouse_states: std::array::from_fn(|_| MouseStateHandle::default()),
            mode_mouse_states: std::array::from_fn(|_| MouseStateHandle::default()),
            provider_mouse_states: std::array::from_fn(|_| MouseStateHandle::default()),
        }
    }

    pub fn on_open(&mut self, ctx: &mut ViewContext<Self>) {
        TokenUsageModel::handle(ctx).update(ctx, |model, ctx| {
            model.request_refresh(false, ctx);
        });
        ctx.notify();
    }

    fn provider_mouse_state(&self, provider: TokenUsageProvider) -> MouseStateHandle {
        let idx = match provider {
            TokenUsageProvider::ClaudeCode => 0,
            TokenUsageProvider::Antigravity => 1,
            TokenUsageProvider::Codex => 2,
            TokenUsageProvider::TraeCli => 3,
        };
        self.provider_mouse_states[idx].clone()
    }

    fn render_header(
        &self,
        appearance: &Appearance,
        mode: TokenDisplayMode,
        status_label: String,
        is_scanning: bool,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let surface = theme.surface_2();
        let title_color = blended_colors::text_main(theme, surface);
        let sub_color = blended_colors::text_sub(theme, surface);

        let title = Text::new(
            "Token Usage".to_string(),
            appearance.ui_font_family(),
            appearance.ui_font_size() + 2.,
        )
        .with_style(Properties {
            weight: Weight::Semibold,
            ..Default::default()
        })
        .with_color(title_color)
        .with_selectable(false)
        .finish();

        let status = Text::new(
            status_label,
            appearance.ui_font_family(),
            appearance.ui_font_size() - 1.5,
        )
        .with_color(sub_color)
        .with_selectable(false)
        .finish();

        let left = Flex::column()
            .with_spacing(2.)
            .with_child(title)
            .with_child(status)
            .finish();

        let mode_toggle = self.render_mode_toggle(appearance, mode);
        let refresh_btn = self.render_refresh_button(appearance, is_scanning);

        let right = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.)
            .with_child(mode_toggle)
            .with_child(refresh_btn)
            .finish();

        space_between_row()
            .with_child(left)
            .with_child(right)
            .finish()
    }

    fn render_mode_toggle(
        &self,
        appearance: &Appearance,
        active_mode: TokenDisplayMode,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let track_bg = theme.surface_1();
        let active_bg = theme.surface_3();
        let active_fg = blended_colors::text_main(theme, active_bg);
        let inactive_fg = blended_colors::text_sub(theme, track_bg);
        let hover_bg = blended_colors::fg_overlay_1(theme).into_solid();
        let border_color = theme.outline().into_solid();
        let font_family = appearance.ui_font_family();
        let font_size = appearance.ui_font_size() - 1.5;

        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(2.);

        for (idx, mode) in TokenDisplayMode::ALL.into_iter().enumerate() {
            let is_active = mode == active_mode;
            let label = mode.label().to_owned();
            let pill = Hoverable::new(self.mode_mouse_states[idx].clone(), move |state| {
                let bg = if is_active {
                    active_bg.into_solid()
                } else if state.is_hovered() {
                    hover_bg
                } else {
                    track_bg.into_solid()
                };
                let fg = if is_active { active_fg } else { inactive_fg };
                Container::new(
                    Text::new(label, font_family, font_size)
                        .with_color(fg)
                        .with_selectable(false)
                        .finish(),
                )
                .with_background_color(bg)
                .with_padding_left(7.)
                .with_padding_right(7.)
                .with_padding_top(3.)
                .with_padding_bottom(3.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(TokenUsagePopoverAction::SelectDisplayMode(mode));
            })
            .finish();
            row.add_child(pill);
        }

        Container::new(row.finish())
            .with_background(track_bg)
            .with_uniform_padding(2.)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
            .with_border(Border::all(1.).with_border_color(border_color))
            .finish()
    }

    fn render_refresh_button(
        &self,
        appearance: &Appearance,
        is_scanning: bool,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let surface = theme.surface_2();
        let icon_color = if is_scanning {
            blended_colors::text_disabled(theme, surface)
        } else {
            blended_colors::text_sub(theme, surface)
        };
        let hover_bg = blended_colors::fg_overlay_1(theme).into_solid();

        Hoverable::new(self.refresh_mouse_state.clone(), move |state| {
            let bg = if state.is_hovered() && !is_scanning {
                hover_bg
            } else {
                ColorU::transparent_black()
            };
            Container::new(
                ConstrainedBox::new(Icon::Refresh.to_warpui_icon(icon_color.into()).finish())
                    .with_width(13.)
                    .with_height(13.)
                    .finish(),
            )
            .with_background_color(bg)
            .with_uniform_padding(5.)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.)))
            .finish()
        })
        .with_cursor(if is_scanning {
            Cursor::Arrow
        } else {
            Cursor::PointingHand
        })
        .on_click(move |ctx, _, _| {
            if !is_scanning {
                ctx.dispatch_typed_action(TokenUsagePopoverAction::Refresh);
            }
        })
        .finish()
    }

    fn render_range_tabs(
        &self,
        appearance: &Appearance,
        active_range: TokenUsageRange,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let track_bg = theme.surface_1();
        let active_bg = theme.surface_3();
        let active_fg = blended_colors::text_main(theme, active_bg);
        let inactive_fg = blended_colors::text_sub(theme, track_bg);
        let hover_bg = blended_colors::fg_overlay_1(theme).into_solid();
        let border_color = theme.outline().into_solid();
        let font_family = appearance.ui_font_family();
        let font_size = appearance.ui_font_size() - 0.5;

        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(3.);

        for (idx, range) in TokenUsageRange::ALL.into_iter().enumerate() {
            let is_active = range == active_range;
            let label = range.label().to_owned();
            let tab = Hoverable::new(self.range_mouse_states[idx].clone(), move |state| {
                let bg = if is_active {
                    active_bg.into_solid()
                } else if state.is_hovered() {
                    hover_bg
                } else {
                    track_bg.into_solid()
                };
                let fg = if is_active { active_fg } else { inactive_fg };
                let text = Text::new(label, font_family, font_size)
                    .with_style(Properties {
                        weight: if is_active {
                            Weight::Medium
                        } else {
                            Weight::Normal
                        },
                        ..Default::default()
                    })
                    .with_color(fg)
                    .with_selectable(false)
                    .finish();
                Container::new(
                    Flex::row()
                        .with_main_axis_size(MainAxisSize::Max)
                        .with_main_axis_alignment(MainAxisAlignment::Center)
                        .with_child(text)
                        .finish(),
                )
                .with_background_color(bg)
                .with_padding_top(5.)
                .with_padding_bottom(5.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.)))
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(TokenUsagePopoverAction::SelectRange(range));
            })
            .finish();

            row.add_child(Expanded::new(1., tab).finish());
        }

        Container::new(row.finish())
            .with_background(track_bg)
            .with_uniform_padding(3.)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.)))
            .with_border(Border::all(1.).with_border_color(border_color))
            .finish()
    }

    fn render_summary_card(
        &self,
        appearance: &Appearance,
        totals: TokenCounters,
        mode: TokenDisplayMode,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let card_bg = theme.surface_1();
        let main_color = blended_colors::text_main(theme, card_bg);
        let sub_color = blended_colors::text_sub(theme, card_bg);
        let border_color = theme.outline().into_solid();
        let font_family = appearance.ui_font_family();
        let base_size = appearance.ui_font_size();

        let headline_value = totals.display_value(mode);
        let headline_num = Text::new(
            format_compact_tokens(headline_value),
            font_family,
            base_size + 10.,
        )
        .with_style(Properties {
            weight: Weight::Bold,
            ..Default::default()
        })
        .with_color(main_color)
        .with_selectable(false)
        .finish();

        let unit_label = match mode {
            TokenDisplayMode::Total => "total tokens",
            TokenDisplayMode::Effective => "effective tokens",
        };
        let headline_unit = Text::new(
            format!("{unit_label} ({})", format_exact_tokens(headline_value)),
            font_family,
            base_size - 1.5,
        )
        .with_color(sub_color)
        .with_selectable(false)
        .finish();

        let headline_left = Flex::column()
            .with_spacing(2.)
            .with_child(headline_num)
            .with_child(headline_unit)
            .finish();

        let mut top_row = space_between_row().with_child(headline_left);
        if let Some(hit_ratio) = totals.cache_hit_ratio() {
            let badge_bg = theme.surface_3();
            let badge_fg = theme.ansi_fg_green();
            let badge = Container::new(
                Text::new(
                    format!("Cache {}", format_percent(hit_ratio)),
                    font_family,
                    base_size - 1.5,
                )
                .with_style(Properties {
                    weight: Weight::Medium,
                    ..Default::default()
                })
                .with_color(badge_fg)
                .with_selectable(false)
                .finish(),
            )
            .with_background(badge_bg)
            .with_padding_left(8.)
            .with_padding_right(8.)
            .with_padding_top(3.)
            .with_padding_bottom(3.)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.)))
            .finish();
            top_row.add_child(badge);
        }

        let input_color = theme.ansi_fg_blue();
        let output_color = theme.ansi_fg_green();
        let cache_write_color = theme.ansi_fg_yellow();
        let cache_read_color = theme.ansi_fg_magenta();
        let track_color = theme.surface_3().into_solid();

        let denom = totals.total() as f32;
        let segments = if denom > 0. {
            vec![
                (input_color, (totals.input_uncached as f32 / denom) * 100.),
                (output_color, (totals.output as f32 / denom) * 100.),
                (
                    cache_write_color,
                    (totals.cache_write as f32 / denom) * 100.,
                ),
                (cache_read_color, (totals.cache_read as f32 / denom) * 100.),
            ]
        } else {
            Vec::new()
        };
        let bar = render_segmented_bar(&segments, BAR_HEIGHT, track_color);

        let metrics_grid = Flex::column()
            .with_spacing(6.)
            .with_child(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(12.)
                    .with_child(
                        Expanded::new(
                            1.,
                            render_metric_item(
                                "Input",
                                format_compact_tokens(totals.input_uncached),
                                input_color,
                                appearance,
                                card_bg,
                            ),
                        )
                        .finish(),
                    )
                    .with_child(
                        Expanded::new(
                            1.,
                            render_metric_item(
                                "Output",
                                format_compact_tokens(totals.output),
                                output_color,
                                appearance,
                                card_bg,
                            ),
                        )
                        .finish(),
                    )
                    .finish(),
            )
            .with_child(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(12.)
                    .with_child(
                        Expanded::new(
                            1.,
                            render_metric_item(
                                "Cache Read",
                                format_compact_tokens(totals.cache_read),
                                cache_read_color,
                                appearance,
                                card_bg,
                            ),
                        )
                        .finish(),
                    )
                    .with_child(
                        Expanded::new(
                            1.,
                            render_metric_item(
                                "Cache Write",
                                format_compact_tokens(totals.cache_write),
                                cache_write_color,
                                appearance,
                                card_bg,
                            ),
                        )
                        .finish(),
                    )
                    .finish(),
            )
            .finish();

        let body = Flex::column()
            .with_spacing(10.)
            .with_child(top_row.finish())
            .with_child(bar)
            .with_child(metrics_grid)
            .finish();

        Container::new(body)
            .with_background(card_bg)
            .with_uniform_padding(12.)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.)))
            .with_border(Border::all(1.).with_border_color(border_color))
            .finish()
    }

    fn render_provider_row(
        &self,
        breakdown: &ProviderUsageBreakdown,
        grand_total: u64,
        mode: TokenDisplayMode,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let surface = theme.surface_2();
        let track_color = theme.surface_1().into_solid();
        let main_color = blended_colors::text_main(theme, surface);
        let sub_color = blended_colors::text_sub(theme, surface);
        let muted_color = blended_colors::text_disabled(theme, surface);
        let hover_bg = blended_colors::fg_overlay_1(theme).into_solid();
        let font_family = appearance.ui_font_family();
        let font_size = appearance.ui_font_size();

        let provider = breakdown.provider;
        let value = breakdown.totals.display_value(mode);
        let share_pct = if grand_total > 0 {
            ((value as f32 / grand_total as f32) * 100.).clamp(0., 100.)
        } else {
            0.
        };
        let has_models = !breakdown.models.is_empty();
        let is_expanded = has_models && self.expanded_providers.contains(&provider);
        let accent = provider.accent_color();
        let name = provider.display_name().to_owned();
        let value_label = format_compact_tokens(value);
        let share_label = if value > 0 && grand_total > 0 {
            format!("{share_pct:.0}%")
        } else {
            String::new()
        };
        let icon = provider.icon();
        let icon_color = if value > 0 { accent } else { muted_color };
        let name_color = if value > 0 { main_color } else { muted_color };
        let value_color = if value > 0 { main_color } else { muted_color };

        let header_row = Hoverable::new(self.provider_mouse_state(provider), move |state| {
            let bg = if state.is_hovered() && has_models {
                hover_bg
            } else {
                ColorU::transparent_black()
            };

            let mut left = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.);
            if let Some(icon) = icon {
                left.add_child(
                    ConstrainedBox::new(icon.to_warpui_icon(icon_color.into()).finish())
                        .with_width(14.)
                        .with_height(14.)
                        .finish(),
                );
            }
            left.add_child(
                Text::new(name, font_family, font_size)
                    .with_style(Properties {
                        weight: Weight::Medium,
                        ..Default::default()
                    })
                    .with_color(name_color)
                    .with_selectable(false)
                    .finish(),
            );

            let mut right = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.);
            if !share_label.is_empty() {
                right.add_child(
                    Text::new(share_label, font_family, font_size - 1.5)
                        .with_color(sub_color)
                        .with_selectable(false)
                        .finish(),
                );
            }
            right.add_child(
                Text::new(value_label, font_family, font_size)
                    .with_style(Properties {
                        weight: Weight::Semibold,
                        ..Default::default()
                    })
                    .with_color(value_color)
                    .with_selectable(false)
                    .finish(),
            );
            if has_models {
                let chevron = if is_expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                right.add_child(
                    ConstrainedBox::new(chevron.to_warpui_icon(sub_color.into()).finish())
                        .with_width(12.)
                        .with_height(12.)
                        .finish(),
                );
            }

            let content = Flex::column()
                .with_spacing(5.)
                .with_child(
                    space_between_row()
                        .with_child(left.finish())
                        .with_child(right.finish())
                        .finish(),
                )
                .with_child(render_segmented_bar(
                    &[(accent, share_pct)],
                    PROVIDER_BAR_HEIGHT,
                    track_color,
                ))
                .finish();

            Container::new(content)
                .with_background_color(bg)
                .with_padding_left(8.)
                .with_padding_right(8.)
                .with_padding_top(6.)
                .with_padding_bottom(6.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                .finish()
        })
        .with_cursor(if has_models {
            Cursor::PointingHand
        } else {
            Cursor::Arrow
        })
        .on_click(move |ctx, _, _| {
            if has_models {
                ctx.dispatch_typed_action(TokenUsagePopoverAction::ToggleProviderExpanded(
                    provider,
                ));
            }
        })
        .finish();

        if !is_expanded {
            return header_row;
        }

        let mut models_sorted = breakdown.models.clone();
        models_sorted.sort_by(|a, b| {
            b.counters
                .display_value(mode)
                .cmp(&a.counters.display_value(mode))
                .then_with(|| a.model.cmp(&b.model))
        });

        let mut model_col = Flex::column().with_spacing(4.);
        for entry in models_sorted.iter().take(MAX_VISIBLE_MODELS_PER_PROVIDER) {
            let model_val = entry.counters.display_value(mode);
            let detail = match entry.counters.cache_hit_ratio() {
                Some(hit) => format!(
                    "{} · cache {}",
                    format_compact_tokens(model_val),
                    format_percent(hit)
                ),
                None => format_compact_tokens(model_val),
            };
            let row = space_between_row()
                .with_spacing(8.)
                .with_child(
                    Shrinkable::new(
                        1.,
                        Text::new(entry.model.clone(), font_family, font_size - 1.5)
                            .with_color(sub_color)
                            .with_clip(ClipConfig::ellipsis())
                            .with_selectable(false)
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(
                    Text::new(detail, font_family, font_size - 1.5)
                        .with_color(main_color)
                        .with_selectable(false)
                        .finish(),
                )
                .finish();
            model_col.add_child(row);
        }

        if models_sorted.len() > MAX_VISIBLE_MODELS_PER_PROVIDER {
            let extra = models_sorted.len() - MAX_VISIBLE_MODELS_PER_PROVIDER;
            model_col.add_child(
                Text::new(format!("+{extra} more models"), font_family, font_size - 2.)
                    .with_color(muted_color)
                    .with_selectable(false)
                    .finish(),
            );
        }

        Flex::column()
            .with_spacing(4.)
            .with_child(header_row)
            .with_child(
                Container::new(model_col.finish())
                    .with_padding_left(28.)
                    .with_padding_right(10.)
                    .with_padding_bottom(4.)
                    .finish(),
            )
            .finish()
    }
}

impl View for TokenUsagePopoverView {
    fn ui_name() -> &'static str {
        "TokenUsagePopoverView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let surface = theme.surface_2();
        let border_color = theme.outline().into_solid();
        let model = TokenUsageModel::as_ref(app);
        let snapshot = model.snapshot();
        let mode = model.display_mode();
        let range = model.selected_range();
        let summary = snapshot.for_range(range);

        let status_label = if snapshot.is_scanning {
            "Scanning local logs…".to_owned()
        } else if let Some(err) = &snapshot.scan_error {
            format!("Scan error: {err}")
        } else if let Some(updated) = snapshot.last_updated {
            format!("Updated {}", updated.format("%H:%M:%S"))
        } else if snapshot.has_loaded {
            "Cached".to_owned()
        } else {
            "Loading…".to_owned()
        };

        let mut providers_sorted: Vec<_> = summary
            .providers
            .iter()
            .filter(|breakdown| breakdown.totals.display_value(mode) > 0)
            .cloned()
            .collect();
        providers_sorted.sort_by(|a, b| {
            b.totals
                .display_value(mode)
                .cmp(&a.totals.display_value(mode))
                .then_with(|| a.provider.cmp(&b.provider))
        });

        let grand_total = summary.totals.display_value(mode);
        let section_header = Text::new(
            "BY AGENT".to_string(),
            appearance.overline_font_family(),
            appearance.overline_font_size() + 1.,
        )
        .with_color(blended_colors::text_disabled(theme, surface))
        .with_selectable(false)
        .finish();

        let mut providers_col = Flex::column().with_spacing(4.);
        if providers_sorted.is_empty() {
            providers_col.add_child(
                Container::new(
                    Text::new(
                        "No token usage in this period".to_owned(),
                        appearance.ui_font_family(),
                        appearance.ui_font_size() - 1.,
                    )
                    .with_color(blended_colors::text_disabled(theme, surface))
                    .with_selectable(false)
                    .finish(),
                )
                .with_padding_left(4.)
                .with_padding_top(4.)
                .with_padding_bottom(4.)
                .finish(),
            );
        } else {
            for breakdown in &providers_sorted {
                providers_col.add_child(self.render_provider_row(
                    breakdown,
                    grand_total,
                    mode,
                    appearance,
                ));
            }
        }

        let content = Flex::column()
            .with_spacing(12.)
            .with_child(self.render_header(appearance, mode, status_label, snapshot.is_scanning))
            .with_child(self.render_range_tabs(appearance, range))
            .with_child(self.render_summary_card(appearance, summary.totals, mode))
            .with_child(
                Flex::column()
                    .with_spacing(6.)
                    .with_child(section_header)
                    .with_child(providers_col.finish())
                    .finish(),
            )
            .finish();

        let card = ConstrainedBox::new(
            Container::new(content)
                .with_background(surface)
                .with_uniform_padding(14.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
                .with_border(Border::all(1.).with_border_color(border_color))
                .with_drop_shadow(
                    DropShadow::new_with_standard_offset_and_spread(ColorU::new(0, 0, 0, 64))
                        .with_offset(vec2f(0., 6.)),
                )
                .finish(),
        )
        .with_width(POPOVER_WIDTH)
        .finish();

        let popover = EventHandler::new(card)
            .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
            .finish();

        Dismiss::new(popover)
            .prevent_interaction_with_other_elements()
            .on_dismiss(|ctx, _| {
                ctx.dispatch_typed_action(TokenUsagePopoverAction::RequestClose);
            })
            .finish()
    }
}

fn space_between_row() -> Flex {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_main_axis_size(MainAxisSize::Max)
}

fn render_metric_item(
    label: &str,
    value: String,
    swatch_color: ColorU,
    appearance: &Appearance,
    background: warp_core::ui::theme::Fill,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let font_family = appearance.ui_font_family();
    let font_size = appearance.ui_font_size() - 1.;

    let swatch = ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(swatch_color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.)))
            .finish(),
    )
    .with_width(SWATCH_SIZE)
    .with_height(SWATCH_SIZE)
    .finish();

    let left = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.)
        .with_child(swatch)
        .with_child(
            Text::new(label.to_owned(), font_family, font_size)
                .with_color(blended_colors::text_sub(theme, background))
                .with_selectable(false)
                .finish(),
        )
        .finish();

    space_between_row()
        .with_child(left)
        .with_child(
            Text::new(value, font_family, font_size)
                .with_style(Properties {
                    weight: Weight::Medium,
                    ..Default::default()
                })
                .with_color(blended_colors::text_main(theme, background))
                .with_selectable(false)
                .finish(),
        )
        .finish()
}

fn render_segmented_bar(
    segments: &[(ColorU, f32)],
    height: f32,
    track_color: ColorU,
) -> Box<dyn Element> {
    let mut visible: Vec<(ColorU, f32)> = segments
        .iter()
        .copied()
        .filter(|(_, pct)| *pct > 0.)
        .collect();
    let used_pct: f32 = visible.iter().map(|(_, pct)| pct).sum();
    let remainder = (100. - used_pct).max(0.);
    if remainder > 0. || visible.is_empty() {
        visible.push((
            track_color,
            if visible.is_empty() { 100. } else { remainder },
        ));
    }

    let end_radius = Radius::Pixels(height / 2.);
    let last_index = visible.len().saturating_sub(1);
    let mut row = Flex::row();
    for (index, (color, pct)) in visible.iter().enumerate() {
        let mut corner_radius = CornerRadius::default();
        if index == 0 {
            corner_radius.merge(CornerRadius::with_left(end_radius));
        }
        if index == last_index {
            corner_radius.merge(CornerRadius::with_right(end_radius));
        }
        row.add_child(
            Expanded::new(
                *pct,
                Container::new(Empty::new().finish())
                    .with_background_color(*color)
                    .with_corner_radius(corner_radius)
                    .finish(),
            )
            .finish(),
        );
    }

    ConstrainedBox::new(row.finish())
        .with_height(height)
        .finish()
}
