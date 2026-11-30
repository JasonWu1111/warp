use warpui::clipboard::ClipboardContent;
use warpui::color::ColorU;
use warpui::elements::{
    Align, Border, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Element,
    Empty, Flex, MainAxisAlignment, MainAxisSize, Padding, ParentElement as _, Radius, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::{
    AppContext, Entity, SingletonEntity as _, TypedActionView, View, ViewContext, ViewHandle,
};

use crate::appearance::Appearance;
use crate::drive::sharing::qr_code::{QUIET_ZONE_MODULES, QrMatrix, qr_matrix_for_url};
use crate::mobile_remote_control::{
    MobileRemoteControlModel, RemoteControlMode, RemoteControlPhase, RemoteControlViewState,
};
use crate::view_components::DismissibleToast;
use crate::view_components::action_button::{
    ActionButton, DangerPrimaryTheme, PrimaryTheme, SecondaryTheme,
};
use crate::workspace::ToastStack;

const QR_CARD_SIZE: f32 = 204.;
const QR_VISUAL_SIZE: f32 = 188.;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MobileRemoteControlModalEvent {
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MobileRemoteControlModalAction {
    StartCloudRelay,
    StartLocalOnly,
    Stop,
    CopyLink,
    RotateQr,
    ToggleReadOnly,
    TogglePreventSleep,
    DisconnectAll,
    Close,
}

pub struct MobileRemoteControlModal {
    start_cloud_relay_button: ViewHandle<ActionButton>,
    start_local_only_button: ViewHandle<ActionButton>,
    copy_link_button: ViewHandle<ActionButton>,
    rotate_qr_button: ViewHandle<ActionButton>,
    toggle_read_only_button: ViewHandle<ActionButton>,
    toggle_prevent_sleep_button: ViewHandle<ActionButton>,
    disconnect_all_button: ViewHandle<ActionButton>,
    stop_button: ViewHandle<ActionButton>,
}

impl MobileRemoteControlModal {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let model = MobileRemoteControlModel::handle(ctx);
        ctx.subscribe_to_model(&model, |me, _, _, ctx| {
            me.sync_button_labels(ctx);
            ctx.notify();
        });

        let start_cloud_relay_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Start Cloud Relay", PrimaryTheme).on_click(|ctx| {
                ctx.dispatch_typed_action(MobileRemoteControlModalAction::StartCloudRelay)
            })
        });
        let start_local_only_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Start Local Only", SecondaryTheme).on_click(|ctx| {
                ctx.dispatch_typed_action(MobileRemoteControlModalAction::StartLocalOnly)
            })
        });
        let copy_link_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Copy Link", PrimaryTheme)
                .on_click(|ctx| ctx.dispatch_typed_action(MobileRemoteControlModalAction::CopyLink))
        });
        let rotate_qr_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("New QR / Code", SecondaryTheme)
                .on_click(|ctx| ctx.dispatch_typed_action(MobileRemoteControlModalAction::RotateQr))
        });
        let toggle_read_only_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Mode: Read & Write", SecondaryTheme).on_click(|ctx| {
                ctx.dispatch_typed_action(MobileRemoteControlModalAction::ToggleReadOnly)
            })
        });
        let toggle_prevent_sleep_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Keep Awake: Off", SecondaryTheme).on_click(|ctx| {
                ctx.dispatch_typed_action(MobileRemoteControlModalAction::TogglePreventSleep)
            })
        });
        let disconnect_all_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Disconnect All", SecondaryTheme).on_click(|ctx| {
                ctx.dispatch_typed_action(MobileRemoteControlModalAction::DisconnectAll)
            })
        });
        let stop_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Stop Remote Control", DangerPrimaryTheme)
                .on_click(|ctx| ctx.dispatch_typed_action(MobileRemoteControlModalAction::Stop))
        });

        let mut modal = Self {
            start_cloud_relay_button,
            start_local_only_button,
            copy_link_button,
            rotate_qr_button,
            toggle_read_only_button,
            toggle_prevent_sleep_button,
            disconnect_all_button,
            stop_button,
        };
        modal.sync_button_labels(ctx);
        modal
    }

    pub fn on_open(&mut self, ctx: &mut ViewContext<Self>) {
        self.sync_button_labels(ctx);
        ctx.notify();
    }

    fn sync_button_labels(&mut self, ctx: &mut ViewContext<Self>) {
        let state = MobileRemoteControlModel::as_ref(ctx).view_state();
        self.start_cloud_relay_button.update(ctx, |btn, ctx| {
            btn.set_disabled(!state.relay_configured, ctx)
        });

        let ro_label = if state.read_only {
            "Mode: Read-Only"
        } else {
            "Mode: Read & Write"
        };
        self.toggle_read_only_button
            .update(ctx, |btn, ctx| btn.set_label(ro_label, ctx));

        let awake_label = if state.prevent_sleep_enabled {
            "Keep Awake: On"
        } else {
            "Keep Awake: Off"
        };
        self.toggle_prevent_sleep_button
            .update(ctx, |btn, ctx| btn.set_label(awake_label, ctx));

        let copy_label = match state.mode {
            Some(RemoteControlMode::CloudRelay) => "Copy Relay Link",
            _ => "Copy Pair Link",
        };
        self.copy_link_button.update(ctx, |btn, ctx| {
            btn.set_label(copy_label, ctx);
            btn.set_disabled(state.pair_url.is_none(), ctx);
        });
    }

    fn show_toast(message: impl Into<String>, ctx: &mut ViewContext<Self>) {
        let window_id = ctx.window_id();
        let message = message.into();
        ToastStack::handle(ctx).update(ctx, |toast_stack, ctx| {
            toast_stack.add_ephemeral_toast(DismissibleToast::default(message), window_id, ctx);
        });
    }

    fn render_qr_matrix(matrix: &QrMatrix) -> Box<dyn Element> {
        let modules_with_quiet_zone = matrix.width().saturating_add(QUIET_ZONE_MODULES * 2);
        let module_size = QR_VISUAL_SIZE / modules_with_quiet_zone as f32;
        let mut column = Flex::column().with_main_axis_size(MainAxisSize::Max);

        for y in 0..modules_with_quiet_zone {
            let mut row = Flex::row().with_main_axis_size(MainAxisSize::Max);
            for x in 0..modules_with_quiet_zone {
                let matrix_x = x.saturating_sub(QUIET_ZONE_MODULES);
                let matrix_y = y.saturating_sub(QUIET_ZONE_MODULES);
                let is_dark = x >= QUIET_ZONE_MODULES
                    && y >= QUIET_ZONE_MODULES
                    && matrix_x < matrix.width()
                    && matrix_y < matrix.width()
                    && matrix.is_dark(matrix_x, matrix_y);
                let color = if is_dark {
                    ColorU::black()
                } else {
                    ColorU::white()
                };
                row.add_child(
                    ConstrainedBox::new(
                        Container::new(Empty::new().finish())
                            .with_background(color)
                            .finish(),
                    )
                    .with_width(module_size)
                    .with_height(module_size)
                    .finish(),
                );
            }
            column.add_child(row.finish());
        }

        ConstrainedBox::new(column.finish())
            .with_width(QR_VISUAL_SIZE)
            .with_height(QR_VISUAL_SIZE)
            .finish()
    }

    fn render_stopped(
        &self,
        state: &RemoteControlViewState,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let text_color: ColorU = theme.main_text_color(theme.background()).into();
        let muted_color: ColorU = theme.sub_text_color(theme.background()).into();
        let ui_font = appearance.ui_font_family();
        let mono_font = appearance.monospace_font_family();

        let mut col = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(12.);

        col.add_child(
            Text::new(
                "View and control all WarpX terminal tabs and CLI agents (Claude Code, Codex, TRAE CLI) from your phone via your personal cloud relay.",
                ui_font,
                13.,
            )
            .with_color(text_color)
            .finish(),
        );

        col.add_child(
            Text::new(
                "Outbound HTTPS sync only — no inbound ports or third-party tunnel binaries required. Access is protected by your relay's authentication.",
                ui_font,
                12.,
            )
            .with_color(muted_color)
            .finish(),
        );

        let config_box = if let Some(url) = &state.relay_url {
            let key_label = state.relay_key_preview.as_deref().unwrap_or("****");
            Container::new(
                Flex::column()
                    .with_main_axis_size(MainAxisSize::Min)
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(4.)
                    .with_child(
                        Text::new(format!("Relay: {url}"), mono_font, 11.5)
                            .with_color(text_color)
                            .finish(),
                    )
                    .with_child(
                        Text::new_inline(format!("API Key: {key_label}"), mono_font, 11.5)
                            .with_color(muted_color)
                            .finish(),
                    )
                    .finish(),
            )
            .with_padding(Padding::uniform(10.))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
            .with_border(Border::all(1.).with_border_fill(theme.outline()))
            .finish()
        } else {
            Container::new(
                Text::new(
                    format!(
                        "No cloud relay configured. Save relay_url and api_key in {}",
                        state.relay_config_path_display
                    ),
                    ui_font,
                    12.,
                )
                .with_color(muted_color)
                .finish(),
            )
            .with_padding(Padding::uniform(10.))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
            .with_border(Border::all(1.).with_border_fill(theme.outline()))
            .finish()
        };
        col.add_child(config_box);

        if let Some(notice) = &state.notice {
            col.add_child(
                Text::new(notice.clone(), ui_font, 12.)
                    .with_color(theme.ui_error_color())
                    .finish(),
            );
        }

        col.add_child(
            Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_main_axis_alignment(MainAxisAlignment::Start)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.)
                .with_child(ChildView::new(&self.start_cloud_relay_button).finish())
                .with_child(ChildView::new(&self.start_local_only_button).finish())
                .finish(),
        );

        col.finish()
    }

    fn render_active(
        &self,
        state: &RemoteControlViewState,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let text_color: ColorU = theme.main_text_color(theme.background()).into();
        let muted_color: ColorU = theme.sub_text_color(theme.background()).into();
        let ui_font = appearance.ui_font_family();
        let mono_font = appearance.monospace_font_family();

        let status_label = match (&state.phase, &state.mode) {
            (RemoteControlPhase::Connecting, Some(RemoteControlMode::CloudRelay)) => {
                "Connecting to Cloud Relay..."
            }
            (RemoteControlPhase::Running, Some(RemoteControlMode::CloudRelay)) => {
                if state.has_active_viewer {
                    "Live (Phone Viewing)"
                } else {
                    "Standby (Idle · Low Power)"
                }
            }
            (RemoteControlPhase::Running, Some(RemoteControlMode::LocalOnly)) => {
                "Live (Local Loopback Only)"
            }
            (RemoteControlPhase::Connecting, _)
            | (RemoteControlPhase::Running, None)
            | (RemoteControlPhase::Stopped, _)
            | (RemoteControlPhase::Error, _) => "Running",
        };

        let mut col = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(10.);

        let mut header_row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Text::new_inline(status_label, ui_font, 13.)
                    .with_style(Properties {
                        weight: Weight::Semibold,
                        ..Default::default()
                    })
                    .with_color(text_color)
                    .finish(),
            );

        if matches!(state.mode, Some(RemoteControlMode::LocalOnly)) {
            header_row = header_row.with_child(
                Text::new_inline(
                    format!(
                        "Streams: {}  ·  Sessions: {}",
                        state.active_streams, state.authenticated_sessions
                    ),
                    ui_font,
                    12.,
                )
                .with_color(muted_color)
                .finish(),
            );
        } else {
            header_row = header_row.with_child(
                Text::new_inline("Cloud Relay (Auth Protected)", ui_font, 12.)
                    .with_color(muted_color)
                    .finish(),
            );
        }
        col.add_child(header_row.finish());

        if let Some(pair_url) = &state.pair_url
            && let Ok(matrix) = qr_matrix_for_url(pair_url)
        {
            let qr_card = Container::new(Align::new(Self::render_qr_matrix(&matrix)).finish())
                .with_background(ColorU::white())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.)))
                .finish();
            col.add_child(
                Align::new(
                    ConstrainedBox::new(qr_card)
                        .with_width(QR_CARD_SIZE)
                        .with_height(QR_CARD_SIZE)
                        .finish(),
                )
                .finish(),
            );
        }

        if matches!(state.mode, Some(RemoteControlMode::CloudRelay))
            && let Some(relay_url) = &state.relay_url
        {
            col.add_child(
                Text::new(
                    format!("Scan or open on your phone:\n{relay_url}"),
                    mono_font,
                    11.5,
                )
                .with_color(text_color)
                .finish(),
            );
        } else if let Some(local_url) = &state.local_url {
            col.add_child(
                Text::new(format!("Local URL: {local_url}"), mono_font, 12.)
                    .with_color(muted_color)
                    .finish(),
            );
        }

        if let Some(code) = &state.access_code {
            let formatted = if code.len() == 6 {
                format!("{} {}", &code[..3], &code[3..])
            } else {
                code.clone()
            };
            col.add_child(
                Text::new_inline(format!("6-digit Access Code: {formatted}"), mono_font, 13.)
                    .with_style(Properties {
                        weight: Weight::Bold,
                        ..Default::default()
                    })
                    .with_color(text_color)
                    .finish(),
            );
        }

        if let Some(notice) = &state.notice {
            col.add_child(
                Text::new(notice.clone(), ui_font, 12.)
                    .with_color(theme.ui_error_color())
                    .finish(),
            );
        }

        let mut link_row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::Start)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.)
            .with_child(ChildView::new(&self.copy_link_button).finish());
        if matches!(state.mode, Some(RemoteControlMode::LocalOnly)) {
            link_row = link_row.with_child(ChildView::new(&self.rotate_qr_button).finish());
        }
        col.add_child(link_row.finish());

        col.add_child(
            Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_main_axis_alignment(MainAxisAlignment::Start)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.)
                .with_child(ChildView::new(&self.toggle_read_only_button).finish())
                .with_child(ChildView::new(&self.toggle_prevent_sleep_button).finish())
                .finish(),
        );

        let mut stop_row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::End)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.);
        if matches!(state.mode, Some(RemoteControlMode::LocalOnly)) {
            stop_row = stop_row.with_child(ChildView::new(&self.disconnect_all_button).finish());
        }
        stop_row = stop_row.with_child(ChildView::new(&self.stop_button).finish());
        col.add_child(stop_row.finish());

        col.finish()
    }
}

impl Entity for MobileRemoteControlModal {
    type Event = MobileRemoteControlModalEvent;
}

impl View for MobileRemoteControlModal {
    fn ui_name() -> &'static str {
        "MobileRemoteControlModal"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let state = MobileRemoteControlModel::as_ref(app).view_state();
        let content = match state.phase {
            RemoteControlPhase::Stopped | RemoteControlPhase::Error => {
                self.render_stopped(&state, appearance)
            }
            RemoteControlPhase::Connecting | RemoteControlPhase::Running => {
                self.render_active(&state, appearance)
            }
        };
        Container::new(content)
            .with_padding(Padding::uniform(4.))
            .finish()
    }
}

impl TypedActionView for MobileRemoteControlModal {
    type Action = MobileRemoteControlModalAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            MobileRemoteControlModalAction::StartCloudRelay => {
                MobileRemoteControlModel::handle(ctx).update(ctx, |model, ctx| {
                    model.start_cloud_relay(ctx);
                });
            }
            MobileRemoteControlModalAction::StartLocalOnly => {
                MobileRemoteControlModel::handle(ctx).update(ctx, |model, ctx| {
                    model.start_local_only(ctx);
                });
            }
            MobileRemoteControlModalAction::Stop => {
                MobileRemoteControlModel::handle(ctx).update(ctx, |model, ctx| {
                    model.stop(ctx);
                });
            }
            MobileRemoteControlModalAction::CopyLink => {
                if let Some(url) = MobileRemoteControlModel::as_ref(ctx).view_state().pair_url {
                    ctx.clipboard().write(ClipboardContent::plain_text(url));
                    Self::show_toast("Copied remote terminal link.", ctx);
                }
            }
            MobileRemoteControlModalAction::RotateQr => {
                MobileRemoteControlModel::handle(ctx).update(ctx, |model, ctx| {
                    model.rotate_pair_link(ctx);
                });
                Self::show_toast("Generated a fresh QR pairing link and access code.", ctx);
            }
            MobileRemoteControlModalAction::ToggleReadOnly => {
                MobileRemoteControlModel::handle(ctx).update(ctx, |model, ctx| {
                    model.toggle_read_only(ctx);
                });
            }
            MobileRemoteControlModalAction::TogglePreventSleep => {
                MobileRemoteControlModel::handle(ctx).update(ctx, |model, ctx| {
                    model.toggle_prevent_sleep(ctx);
                });
            }
            MobileRemoteControlModalAction::DisconnectAll => {
                MobileRemoteControlModel::handle(ctx).update(ctx, |model, ctx| {
                    model.revoke_all_sessions(ctx);
                });
                Self::show_toast("Disconnected all local remote sessions.", ctx);
            }
            MobileRemoteControlModalAction::Close => {
                ctx.emit(MobileRemoteControlModalEvent::Close);
            }
        }
    }
}
