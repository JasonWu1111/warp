use std::cell::RefCell;
use std::rc::Rc;

use pathfinder_color::ColorU;
use pathfinder_geometry::vector::vec2f;

use super::*;
use crate::elements::{
    Align, ConstrainedBox, Hoverable, MouseStateHandle, ParentElement, Rect, Stack,
};
use crate::platform::WindowStyle;
use crate::{
    App, AppContext, Entity, EntityIdSet, Event, Presenter, TypedActionView, ViewContext,
    WindowInvalidation,
};

struct DrawerResizeTestView {
    resizable_state: ResizableStateHandle,
    body_mouse_state: MouseStateHandle,
    body_clicks: usize,
}

impl Default for DrawerResizeTestView {
    fn default() -> Self {
        Self {
            resizable_state: resizable_state_handle(200.),
            body_mouse_state: MouseStateHandle::default(),
            body_clicks: 0,
        }
    }
}

impl DrawerResizeTestView {
    fn on_body_click(&mut self, _: &(), _: &mut ViewContext<Self>) -> bool {
        self.body_clicks += 1;
        true
    }
}

impl Entity for DrawerResizeTestView {
    type Event = ();
}

impl crate::core::View for DrawerResizeTestView {
    fn ui_name() -> &'static str {
        "drawer_resize_test_view"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        let body = Hoverable::new(self.body_mouse_state.clone(), |_| {
            ConstrainedBox::new(Rect::new().with_background_color(ColorU::black()).finish())
                .with_height(400.)
                .finish()
        })
        .on_click(|ctx, _, _| {
            ctx.dispatch_action("drawer_resize_test:body_click", ());
        })
        .with_cursor(Cursor::IBeam)
        .finish();

        // Wrap body in a Stack so its child paints on a higher layer than Resizable's parent layer,
        // matching an editor/scrollable nested inside the drawer.
        let inner = Stack::new().with_child(body).finish();

        let drawer = Resizable::new(self.resizable_state.clone(), inner)
            .with_dragbar_side(DragBarSide::Left)
            .with_dragbar_width(12.)
            .with_dragbar_offset(6.)
            .with_dragbar_hover_color(Fill::Solid(ColorU::new(0, 122, 255, 255)))
            .with_bounds_callback(Box::new(|window_size| (100., window_size.x() * 0.8)))
            .on_resize(|ctx, _| {
                ctx.notify();
            })
            .finish();

        Align::new(drawer).right().finish()
    }
}

impl TypedActionView for DrawerResizeTestView {
    type Action = ();
}

#[test]
fn test_drawer_left_dragbar_straddles_border_beats_child_and_preserves_grab_offset() {
    App::test((), |mut app| async move {
        let app = &mut app;
        app.update(|ctx| {
            ctx.add_action(
                "drawer_resize_test:body_click",
                DrawerResizeTestView::on_body_click,
            );
        });
        let (window_id, view) = app.add_window(WindowStyle::NotStealFocus, |_| {
            DrawerResizeTestView::default()
        });

        let presenter = Rc::new(RefCell::new(Presenter::new(window_id)));
        let root_view_id = app.root_view_id(window_id).unwrap();

        let rebuild = |ctx: &mut AppContext| {
            let mut updated = EntityIdSet::default();
            updated.insert(root_view_id);
            presenter.borrow_mut().invalidate(
                WindowInvalidation {
                    updated,
                    ..Default::default()
                },
                ctx,
            );
            presenter
                .borrow_mut()
                .build_scene(vec2f(500., 400.), 1., None, ctx);
        };

        // Drawer is right-aligned at x=300..500; dragbar spans x=294..306 across full height.
        app.update(|ctx| {
            rebuild(ctx);

            // Hovering inside the drawer's left dragbar strip over the body sets ResizeLeftRight,
            // overriding the inner Hoverable's IBeam cursor.
            ctx.simulate_window_event(
                Event::MouseMoved {
                    position: vec2f(303., 200.),
                    cmd: false,
                    shift: false,
                    is_synthetic: false,
                },
                window_id,
                presenter.clone(),
            );
            assert_eq!(ctx.get_cursor_shape(), Cursor::ResizeLeftRight);

            // Hovering just outside the left border (within the 6px outward offset) also hits it.
            ctx.simulate_window_event(
                Event::MouseMoved {
                    position: vec2f(296., 200.),
                    cmd: false,
                    shift: false,
                    is_synthetic: false,
                },
                window_id,
                presenter.clone(),
            );
            assert_eq!(ctx.get_cursor_shape(), Cursor::ResizeLeftRight);

            // Pressing down and dragging left from x=296 should resize smoothly without jumping
            // and without leaking the click into the inner body.
            ctx.simulate_window_event(
                Event::LeftMouseDown {
                    position: vec2f(296., 200.),
                    modifiers: Default::default(),
                    click_count: 1,
                    is_first_mouse: false,
                },
                window_id,
                presenter.clone(),
            );
            ctx.simulate_window_event(
                Event::LeftMouseDragged {
                    position: vec2f(286., 200.),
                    modifiers: Default::default(),
                },
                window_id,
                presenter.clone(),
            );
            ctx.simulate_window_event(
                Event::LeftMouseDragged {
                    position: vec2f(276., 200.),
                    modifiers: Default::default(),
                },
                window_id,
                presenter.clone(),
            );
            ctx.simulate_window_event(
                Event::LeftMouseUp {
                    position: vec2f(276., 200.),
                    modifiers: Default::default(),
                },
                window_id,
                presenter.clone(),
            );
        });

        view.read(app, |view, _| {
            assert_eq!(view.body_clicks, 0);
            assert_eq!(view.resizable_state.lock().unwrap().size(), 220.);
        });

        // After releasing and moving well inside the body, cursor switches to the body's IBeam.
        app.update(|ctx| {
            rebuild(ctx);
            ctx.simulate_window_event(
                Event::MouseMoved {
                    position: vec2f(360., 200.),
                    cmd: false,
                    shift: false,
                    is_synthetic: false,
                },
                window_id,
                presenter.clone(),
            );
            assert_eq!(ctx.get_cursor_shape(), Cursor::IBeam);
        });
    });
}
