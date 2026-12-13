use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use pathfinder_geometry::vector::vec2f;

use super::*;
use crate::elements::new_scrollable::{
    AxisConfiguration, DualAxisConfig, NewScrollableElement, ScrollableAppearance,
};
use crate::elements::{
    ChildAnchor, ConstrainedBox, DispatchEventResult, EventHandler, Fill, NewScrollable,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Rect, ScrollStateHandle,
    ScrollbarWidth, Stack,
};
use crate::platform::WindowStyle;
use crate::{
    App, AppContext, Entity, EntityIdSet, Presenter, TypedActionView, ViewContext,
    WindowInvalidation,
};

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum ElementIdentifier {
    Base,
    Inset,
    Overlay,
}

#[derive(Default)]
struct View {
    // Maps identifier to number of mouse down events
    mouse_downs: HashMap<ElementIdentifier, usize>,
    list_state: UniformListState,
}

pub fn init(app: &mut AppContext) {
    app.add_action("event_handler_test:mouse_down", View::mouse_down);
}

impl View {
    fn mouse_down(&mut self, identifier: &ElementIdentifier, _: &mut ViewContext<Self>) -> bool {
        let entry = self.mouse_downs.entry(*identifier).or_insert(0);
        *entry += 1;
        true
    }
}

impl Entity for View {
    type Event = ();
}

impl crate::core::View for View {
    fn ui_name() -> &'static str {
        "event_handler_test_view"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        UniformList::new(self.list_state.clone(), 1, move |_, _| {
            let mut inner_stack = Stack::new();
            inner_stack.add_child(
                ConstrainedBox::new(Rect::new().finish())
                    .with_height(100.)
                    .with_width(100.)
                    .finish(),
            );
            inner_stack.add_positioned_child(
                EventHandler::new(
                    ConstrainedBox::new(Rect::new().finish())
                        .with_height(25.)
                        .with_width(25.)
                        .finish(),
                )
                .on_left_mouse_down(|evt, _, _| {
                    evt.dispatch_action("event_handler_test:mouse_down", ElementIdentifier::Inset);
                    DispatchEventResult::StopPropagation
                })
                .finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(0., 75.),
                    ParentOffsetBounds::ParentByPosition,
                    ParentAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            );

            let mut stack = Stack::new();
            stack.add_child(
                EventHandler::new(inner_stack.finish())
                    .on_left_mouse_down(|evt, _, _| {
                        evt.dispatch_action(
                            "event_handler_test:mouse_down",
                            ElementIdentifier::Base,
                        );
                        DispatchEventResult::StopPropagation
                    })
                    .finish(),
            );
            stack.add_positioned_child(
                EventHandler::new(
                    ConstrainedBox::new(Rect::new().finish())
                        .with_height(25.)
                        .with_width(25.)
                        .finish(),
                )
                .on_left_mouse_down(|evt, _, _| {
                    evt.dispatch_action(
                        "event_handler_test:mouse_down",
                        ElementIdentifier::Overlay,
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(75., 0.),
                    ParentOffsetBounds::ParentByPosition,
                    ParentAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            );

            [stack.finish()].into_iter()
        })
        .finish()
    }
}

impl TypedActionView for View {
    type Action = ();
}

#[test]
fn test_uniform_layered_click_handling() {
    App::test((), |mut app| async move {
        let app = &mut app;
        app.update(init);
        let (window_id, view) = app.add_window(WindowStyle::NotStealFocus, |_| View::default());

        let mut presenter = Presenter::new(window_id);

        let mut updated = EntityIdSet::default();
        updated.insert(app.root_view_id(window_id).unwrap());
        let invalidation = WindowInvalidation {
            updated,
            ..Default::default()
        };

        app.update(move |ctx| {
            presenter.invalidate(invalidation, ctx);
            let scene = presenter.build_scene(vec2f(100., 100.), 1., None, ctx);
            assert_eq!(scene.z_index(), ZIndex::new(0));
            assert_eq!(scene.layer_count(), 6);
            let presenter = Rc::new(RefCell::new(presenter));

            // Click on the overlay
            ctx.simulate_window_event(
                Event::LeftMouseDown {
                    position: vec2f(90., 10.),
                    modifiers: Default::default(),
                    click_count: 1,
                    is_first_mouse: false,
                },
                window_id,
                presenter.clone(),
            );

            // Click on the inset
            ctx.simulate_window_event(
                Event::LeftMouseDown {
                    position: vec2f(10., 90.),
                    modifiers: Default::default(),
                    click_count: 1,
                    is_first_mouse: false,
                },
                window_id,
                presenter.clone(),
            );

            // Click on the top-left area of the base
            ctx.simulate_window_event(
                Event::LeftMouseDown {
                    position: vec2f(10., 10.),
                    modifiers: Default::default(),
                    click_count: 1,
                    is_first_mouse: false,
                },
                window_id,
                presenter.clone(),
            );

            // Click on the bottom-right area of the base
            ctx.simulate_window_event(
                Event::LeftMouseDown {
                    position: vec2f(90., 90.),
                    modifiers: Default::default(),
                    click_count: 1,
                    is_first_mouse: false,
                },
                window_id,
                presenter,
            );
        });

        view.read(app, |view, _| {
            assert_eq!(
                1,
                *view.mouse_downs.get(&ElementIdentifier::Overlay).unwrap()
            );
            assert_eq!(1, *view.mouse_downs.get(&ElementIdentifier::Inset).unwrap());
            assert_eq!(2, *view.mouse_downs.get(&ElementIdentifier::Base).unwrap());
        });
    });
}

struct HorizontalScrollView {
    list_state: UniformListState,
    horizontal_scroll_state: ScrollStateHandle,
    vertical_scroll_state: ScrollStateHandle,
    viewport_width: f32,
    right_edge_clicks: usize,
}

impl Default for HorizontalScrollView {
    fn default() -> Self {
        Self {
            list_state: UniformListState::default(),
            horizontal_scroll_state: ScrollStateHandle::default(),
            vertical_scroll_state: ScrollStateHandle::default(),
            viewport_width: 100.,
            right_edge_clicks: 0,
        }
    }
}

impl HorizontalScrollView {
    fn on_right_edge_click(&mut self, _: &(), _: &mut ViewContext<Self>) -> bool {
        self.right_edge_clicks += 1;
        true
    }
}

impl Entity for HorizontalScrollView {
    type Event = ();
}

impl crate::core::View for HorizontalScrollView {
    fn ui_name() -> &'static str {
        "horizontal_scroll_uniform_list_test_view"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        let list = UniformList::new(self.list_state.clone(), 4, move |range, _| {
            range
                .map(|idx| {
                    let row_width = if idx == 0 { 300. } else { 80. };
                    let mut row_stack = Stack::new();
                    row_stack.add_child(
                        ConstrainedBox::new(Rect::new().finish())
                            .with_width(row_width)
                            .with_height(25.)
                            .finish(),
                    );
                    if idx == 0 {
                        row_stack.add_positioned_child(
                            EventHandler::new(
                                ConstrainedBox::new(Rect::new().finish())
                                    .with_width(40.)
                                    .with_height(25.)
                                    .finish(),
                            )
                            .on_left_mouse_down(|evt, _, _| {
                                evt.dispatch_action("horizontal_uniform_list:right_edge_click", ());
                                DispatchEventResult::StopPropagation
                            })
                            .finish(),
                            OffsetPositioning::offset_from_parent(
                                vec2f(240., 0.),
                                ParentOffsetBounds::ParentByPosition,
                                ParentAnchor::TopLeft,
                                ChildAnchor::TopLeft,
                            ),
                        );
                    }
                    row_stack.finish()
                })
                .collect::<Vec<_>>()
                .into_iter()
        })
        .with_horizontal_scroll(true);

        let appearance = ScrollableAppearance::new(ScrollbarWidth::Auto, true);
        let scrollable = NewScrollable::horizontal_and_vertical(
            DualAxisConfig::Manual {
                horizontal: AxisConfiguration::Manual(self.horizontal_scroll_state.clone()),
                vertical: AxisConfiguration::Manual(self.vertical_scroll_state.clone()),
                child: NewScrollableElement::finish_scrollable(list),
            },
            Fill::None,
            Fill::None,
            Fill::None,
        )
        .with_horizontal_scrollbar(appearance)
        .with_vertical_scrollbar(appearance)
        .finish();

        ConstrainedBox::new(scrollable)
            .with_width(self.viewport_width)
            .with_height(100.)
            .finish()
    }
}

impl TypedActionView for HorizontalScrollView {
    type Action = ();
}

#[test]
fn test_uniform_list_horizontal_scroll_and_clamping() {
    App::test((), |mut app| async move {
        let app = &mut app;
        app.update(|ctx| {
            ctx.add_action(
                "horizontal_uniform_list:right_edge_click",
                HorizontalScrollView::on_right_edge_click,
            );
        });
        let (window_id, view) = app.add_window(WindowStyle::NotStealFocus, |_| {
            HorizontalScrollView::default()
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
                .build_scene(vec2f(400., 100.), 1., None, ctx);
        };

        app.update(|ctx| {
            rebuild(ctx);

            // Scroll right by 150px (negative delta.x moves content left, revealing right side).
            ctx.simulate_window_event(
                Event::ScrollWheel {
                    position: vec2f(50., 12.),
                    delta: vec2f(-150., 0.),
                    precise: true,
                    modifiers: Default::default(),
                },
                window_id,
                presenter.clone(),
            );
        });

        view.read(app, |view, _| {
            assert_eq!(view.list_state.scroll_left(), Pixels::new(150.));
        });

        app.update(|ctx| {
            rebuild(ctx);

            // Scroll past the right edge: clamps to 300 - 100 = 200px.
            ctx.simulate_window_event(
                Event::ScrollWheel {
                    position: vec2f(50., 12.),
                    delta: vec2f(-500., 0.),
                    precise: true,
                    modifiers: Default::default(),
                },
                window_id,
                presenter.clone(),
            );
        });

        view.read(app, |view, _| {
            assert_eq!(view.list_state.scroll_left(), Pixels::new(200.));
        });

        // After scrolling 200px right, the target positioned at x=240..280 appears at screen x=40..80.
        app.update(|ctx| {
            rebuild(ctx);

            ctx.simulate_window_event(
                Event::LeftMouseDown {
                    position: vec2f(55., 12.),
                    modifiers: Default::default(),
                    click_count: 1,
                    is_first_mouse: false,
                },
                window_id,
                presenter.clone(),
            );
        });

        view.read(app, |view, _| {
            assert_eq!(view.right_edge_clicks, 1);
        });

        // Widening the viewport clamps scroll_left down to the new max scroll.
        view.update(app, |view, _| {
            view.viewport_width = 250.;
        });
        app.update(|ctx| {
            rebuild(ctx);
        });
        view.read(app, |view, _| {
            assert_eq!(view.list_state.scroll_left(), Pixels::new(50.));
        });

        view.update(app, |view, _| {
            view.viewport_width = 320.;
        });
        app.update(|ctx| {
            rebuild(ctx);
        });
        view.read(app, |view, _| {
            assert_eq!(view.list_state.scroll_left(), Pixels::zero());
        });
    });
}
