use std::mem;
use std::sync::{Arc, Mutex, MutexGuard};

use pathfinder_color::ColorU;
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warp_errors::report_error;

use super::{Fill, Point, ZIndex};
use crate::ClipBounds;
use crate::event::DispatchedEvent;
use crate::platform::Cursor;
use crate::{AfterLayoutContext, AppContext, Element, EventContext, PaintContext, SizeConstraint};

const DRAGBAR_WIDTH: f32 = 5.0;
const HOVER_INDICATOR_THICKNESS: f32 = 2.0;

/// A UI element with internal resizing ability.
///
/// This element takes a ResizableStateHandle to receive a starting size and
/// manage dimensions as the element is resized.
///
/// Supports both horizontal and vertical resizing via the ResizeDirection.
pub struct Resizable {
    child: Box<dyn Element>,
    dragbar: Dragbar,
    state_handle: ResizableStateHandle,
    size: Option<Vector2F>,
    bounds_callback: Option<BoundsCallback>,
    resize_handler: Option<Handler>,
    start_resize_handler: Option<Handler>,
    end_resize_handler: Option<Handler>,
    direction: ResizeDirection,
    dragbar_width: f32,
    dragbar_offset: f32,
    dragbar_hover_color: Option<Fill>,
}

type Handler = Box<dyn FnMut(&mut EventContext, &AppContext)>;
pub type BoundsCallback = Box<dyn FnMut(Vector2F) -> (f32, f32)>;

/// Similar to MouseStateHandle, the view that incorporates the owner can instantiate,
/// read, and set the state.
pub type ResizableStateHandle = Arc<Mutex<ResizableState>>;
pub fn resizable_state_handle(size: f32) -> ResizableStateHandle {
    Arc::new(Mutex::new(ResizableState::new(size)))
}

pub struct ResizableState {
    size: f32,
    bounds: Option<(f32, f32)>,
    mode: ResizableMode,
    hovered: bool,
}

#[derive(Default)]
pub enum ResizableMode {
    Dragging {
        last_position: Vector2F,
    },
    #[default]
    Stationary,
}

impl ResizableState {
    pub fn new(size: f32) -> Self {
        Self {
            size,
            bounds: None,
            mode: Default::default(),
            hovered: false,
        }
    }
    pub fn size(&self) -> f32 {
        self.size
    }

    pub fn clamp_size(&mut self) {
        if let Some((min, max)) = self.bounds {
            self.size = self.size.clamp(min, max);
        }
    }

    fn check_for_resize(&mut self, position: Vector2F, dragbar_side: DragBarSide) -> bool {
        if let ResizableMode::Dragging { last_position } = self.mode {
            self.resize(last_position, position, dragbar_side)
        } else {
            false
        }
    }

    fn is_resizing(&self) -> bool {
        matches!(self.mode, ResizableMode::Dragging { .. })
    }

    fn resize(
        &mut self,
        old_position: Vector2F,
        new_position: Vector2F,
        dragbar_side: DragBarSide,
    ) -> bool {
        let delta = match dragbar_side {
            DragBarSide::Right => new_position.x() - old_position.x(),
            DragBarSide::Left => old_position.x() - new_position.x(),
            DragBarSide::Bottom => new_position.y() - old_position.y(),
            DragBarSide::Top => old_position.y() - new_position.y(),
        };

        let old_size = self.size;
        let resized = delta.abs() >= f32::EPSILON;
        if resized {
            self.size += delta;
            self.clamp_size();
        }
        let size = self.size;

        // Advance the drag anchor by the clamped delta so the initial grab offset within a
        // wide dragbar is preserved without a jump on the second drag event.
        let applied_delta = size - old_size;
        let last_position = match dragbar_side {
            DragBarSide::Right => old_position + vec2f(applied_delta, 0.),
            DragBarSide::Left => old_position - vec2f(applied_delta, 0.),
            DragBarSide::Bottom => old_position + vec2f(0., applied_delta),
            DragBarSide::Top => old_position - vec2f(0., applied_delta),
        };

        self.mode = ResizableMode::Dragging { last_position };

        resized
    }

    pub fn begin_resizing(&mut self, position: Vector2F) {
        self.mode = ResizableMode::Dragging {
            last_position: position,
        };
    }

    pub fn end_resizing(&mut self) {
        self.mode = ResizableMode::Stationary;
    }

    pub fn set_size(&mut self, new_size: f32) {
        self.size = new_size;
    }
}

struct Dragbar {
    bounds: Option<RectF>,
    origin: Option<Point>,
    size: Option<Vector2F>,
    z_index: Option<ZIndex>,
    color: Fill,
    side: DragBarSide,
}

#[derive(Copy, Clone, Default)]
pub enum DragBarSide {
    Left,
    #[default]
    Right,
    Top,
    Bottom,
}

#[derive(Copy, Clone, Default)]
pub enum ResizeDirection {
    #[default]
    Horizontal,
    Vertical,
}

impl Dragbar {
    pub fn new() -> Self {
        let color = Fill::Solid(ColorU::transparent_black());
        Self {
            bounds: None,
            origin: None,
            size: None,
            z_index: None,
            color,
            side: Default::default(),
        }
    }
}

impl Resizable {
    pub fn new(state_handle: ResizableStateHandle, child: Box<dyn Element>) -> Self {
        Self {
            child,
            state_handle,
            size: None,
            bounds_callback: None,
            resize_handler: None,
            start_resize_handler: None,
            end_resize_handler: None,
            dragbar: Dragbar::new(),
            direction: ResizeDirection::Horizontal,
            dragbar_width: DRAGBAR_WIDTH,
            dragbar_offset: 0.0,
            dragbar_hover_color: None,
        }
    }

    /// Adds a callback which will be called on a resize.
    /// Generally, this should trigger a re-render in the parent.
    pub fn on_resize<F>(mut self, callback: F) -> Self
    where
        F: FnMut(&mut EventContext, &AppContext) + 'static,
    {
        self.resize_handler = Some(Box::new(callback));
        self
    }

    pub fn on_start_resizing<F>(mut self, callback: F) -> Self
    where
        F: FnMut(&mut EventContext, &AppContext) + 'static,
    {
        self.start_resize_handler = Some(Box::new(callback));
        self
    }

    pub fn on_end_resizing<F>(mut self, callback: F) -> Self
    where
        F: FnMut(&mut EventContext, &AppContext) + 'static,
    {
        self.end_resize_handler = Some(Box::new(callback));
        self
    }

    /// Sets a function that computes the (min, max) bounds on the width/height
    /// of the resizable. The bounds are updated at paint time.
    pub fn with_bounds_callback(mut self, callback: BoundsCallback) -> Self {
        self.bounds_callback = Some(callback);
        self
    }

    pub fn with_dragbar_color(mut self, color: Fill) -> Self {
        self.dragbar.color = color;
        self
    }

    pub fn with_dragbar_width(mut self, width: f32) -> Self {
        self.dragbar_width = width.max(1.0);
        self
    }

    pub fn with_dragbar_hover_color(mut self, color: Fill) -> Self {
        self.dragbar_hover_color = Some(color);
        self
    }

    pub fn with_dragbar_side(mut self, side: DragBarSide) -> Self {
        self.dragbar.side = side;
        // Automatically set direction based on side
        self.direction = match side {
            DragBarSide::Left | DragBarSide::Right => ResizeDirection::Horizontal,
            DragBarSide::Top | DragBarSide::Bottom => ResizeDirection::Vertical,
        };
        self
    }

    /// Sets an offset for the dragbar position.
    /// Positive values move the dragbar outwards (away from the center of the element).
    /// Negative values move the dragbar inwards (towards the center of the element).
    pub fn with_dragbar_offset(mut self, offset: f32) -> Self {
        self.dragbar_offset = offset;
        self
    }

    fn resize_cursor(&self) -> Cursor {
        match self.direction {
            ResizeDirection::Horizontal => Cursor::ResizeLeftRight,
            ResizeDirection::Vertical => Cursor::ResizeUpDown,
        }
    }

    fn edge_indicator_rect(&self, origin: Vector2F, child_size: Vector2F) -> RectF {
        let half = HOVER_INDICATOR_THICKNESS / 2.;
        match self.dragbar.side {
            DragBarSide::Left => RectF::new(
                origin - vec2f(half, 0.),
                vec2f(HOVER_INDICATOR_THICKNESS, child_size.y()),
            ),
            DragBarSide::Right => RectF::new(
                origin + vec2f(child_size.x() - half, 0.),
                vec2f(HOVER_INDICATOR_THICKNESS, child_size.y()),
            ),
            DragBarSide::Top => RectF::new(
                origin - vec2f(0., half),
                vec2f(child_size.x(), HOVER_INDICATOR_THICKNESS),
            ),
            DragBarSide::Bottom => RectF::new(
                origin + vec2f(0., child_size.y() - half),
                vec2f(child_size.x(), HOVER_INDICATOR_THICKNESS),
            ),
        }
    }

    fn state(&mut self) -> MutexGuard<'_, ResizableState> {
        self.state_handle
            .lock()
            .expect("Resizable state should be accessible")
    }

    /// Determine if the mouse is hovering over the dragbar
    ///
    /// If there is another element above this one at the cursor position, then we treat that as
    /// outside the element for purposes of MouseState
    fn is_mouse_hovering_dragbar(&self, ctx: &EventContext, position: Vector2F) -> bool {
        let Some(dragbar_origin) = self.dragbar.origin else {
            log::warn!("self.origin was None in `Hoverable::is_mouse_in`");
            return false;
        };
        let Some(dragbar_size) = self.dragbar.size else {
            log::warn!("self.size() was None in `Hoverable::is_mouse_in`");
            return false;
        };
        let Some(z_index) = self.dragbar.z_index else {
            log::warn!("self.child_max_z_index was None in `Hoverable::is_mouse_in`");
            return false;
        };

        let is_hovering = ctx
            .visible_rect(dragbar_origin, dragbar_size)
            .is_some_and(|bound| bound.contains_point(position));

        let point = Point::from_vec2f(position, z_index);
        let is_covered = ctx.is_covered(point);

        is_hovering && !is_covered
    }
}

impl Element for Resizable {
    fn layout(
        &mut self,
        constraint: crate::SizeConstraint,
        ctx: &mut crate::LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        // Use the window size to set bounds on the width/height
        if let Some(bounds_callback) = self.bounds_callback.as_mut() {
            let mut new_bounds = bounds_callback(ctx.window_size);
            if new_bounds.0 > new_bounds.1 {
                report_error!(
                    "Resizable: min bound is greater than max bound",
                    extra: {
                        "min" => ?new_bounds.0,
                        "max" => ?new_bounds.1
                    }
                );
                new_bounds = (new_bounds.0, new_bounds.0);
            }
            self.state().bounds = Some(new_bounds);

            // With new bounds, we should also clamp the current width/height.
            self.state().clamp_size();
        }

        let size = self.state().size;

        // We set the child constraints to never be greater than the current width/height constraint.
        let child_constraint = match self.direction {
            ResizeDirection::Horizontal => SizeConstraint {
                min: (constraint.min)
                    .max(Vector2F::zero())
                    .min(Vector2F::new(size, f32::MAX)),
                max: (constraint.max)
                    .max(Vector2F::zero())
                    .min(Vector2F::new(size, f32::MAX)),
            },
            ResizeDirection::Vertical => SizeConstraint {
                min: (constraint.min)
                    .max(Vector2F::zero())
                    .min(Vector2F::new(f32::MAX, size)),
                max: (constraint.max)
                    .max(Vector2F::zero())
                    .min(Vector2F::new(f32::MAX, size)),
            },
        };
        let child_size = self.child.layout(child_constraint, ctx, app);

        let size = child_size;
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app)
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.child.paint(origin, ctx, app);

        // Draw the dragbar in its own top layer so its hit region and resize cursor stay above
        // inner scrollables/editors while still yielding to overlays painted after this element.
        let child_size = self.child.size().unwrap();
        let (dragbar_origin, dragbar_size) = match self.dragbar.side {
            DragBarSide::Left => (
                origin - vec2f(self.dragbar_offset, 0.),
                vec2f(self.dragbar_width, child_size.y()),
            ),
            DragBarSide::Right => (
                origin
                    + vec2f(
                        child_size.x() - self.dragbar_width + self.dragbar_offset,
                        0.,
                    ),
                vec2f(self.dragbar_width, child_size.y()),
            ),
            DragBarSide::Top => (
                origin - vec2f(0., self.dragbar_offset),
                vec2f(child_size.x(), self.dragbar_width),
            ),
            DragBarSide::Bottom => (
                origin
                    + vec2f(
                        0.,
                        child_size.y() - self.dragbar_width + self.dragbar_offset,
                    ),
                vec2f(child_size.x(), self.dragbar_width),
            ),
        };

        ctx.scene.start_layer(ClipBounds::ActiveLayer);
        let dragbar_z_index = ctx.scene.z_index();
        ctx.scene
            .draw_rect_with_hit_recording(RectF::new(dragbar_origin, dragbar_size))
            .with_background(self.dragbar.color);
        if let Some(hover_color) = self.dragbar_hover_color {
            let is_active = {
                let state = self.state();
                state.hovered || state.is_resizing()
            };
            if is_active {
                let indicator_rect = self.edge_indicator_rect(origin, child_size);
                ctx.scene
                    .draw_rect_without_hit_recording(indicator_rect)
                    .with_background(hover_color);
            }
        }
        ctx.scene.stop_layer();

        self.dragbar.bounds = Some(RectF::new(dragbar_origin, dragbar_size));
        self.dragbar.origin = Some(Point::from_vec2f(dragbar_origin, dragbar_z_index));
        self.dragbar.size = Some(dragbar_size);
        self.dragbar.z_index = Some(dragbar_z_index);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        match event.raw_event() {
            crate::Event::LeftMouseDown { position, .. } => {
                if self.is_mouse_hovering_dragbar(ctx, *position) {
                    self.state().begin_resizing(*position);
                    if let Some(z_index) = self.dragbar.z_index {
                        ctx.set_cursor(self.resize_cursor(), z_index);
                    }
                    dispatch_callback(self.start_resize_handler.as_mut(), ctx, app);
                    dispatch_callback(self.resize_handler.as_mut(), ctx, app);
                    return true;
                }
            }

            crate::Event::LeftMouseUp { position, .. } => {
                if self.state().is_resizing() {
                    let hovering_dragbar = self.is_mouse_hovering_dragbar(ctx, *position);
                    {
                        let mut state = self.state();
                        state.end_resizing();
                        state.hovered = hovering_dragbar;
                    }
                    if hovering_dragbar {
                        if let Some(z_index) = self.dragbar.z_index {
                            ctx.set_cursor(self.resize_cursor(), z_index);
                        }
                    } else {
                        ctx.reset_cursor();
                    }
                    dispatch_callback(self.end_resize_handler.as_mut(), ctx, app);
                    if self.dragbar_hover_color.is_some() {
                        ctx.notify();
                    }
                    return true;
                }
            }

            crate::Event::LeftMouseDragged { position, .. } => {
                if self.state().is_resizing() {
                    if let Some(z_index) = self.dragbar.z_index {
                        ctx.set_cursor(self.resize_cursor(), z_index);
                    }
                    let dragbar_side = self.dragbar.side;
                    if self.state().check_for_resize(*position, dragbar_side) {
                        dispatch_callback(self.resize_handler.as_mut(), ctx, app);
                    }
                    return true;
                }
            }

            crate::Event::MouseMoved { position, .. } => {
                let hovering_dragbar = self.is_mouse_hovering_dragbar(ctx, *position);
                let (was_already_hovering, is_resizing) = {
                    let mut state = self.state();
                    let was = mem::replace(&mut state.hovered, hovering_dragbar);
                    (was, state.is_resizing())
                };

                if was_already_hovering != hovering_dragbar && self.dragbar_hover_color.is_some() {
                    ctx.notify();
                }

                if !hovering_dragbar && was_already_hovering && !is_resizing {
                    ctx.reset_cursor();
                }

                let child_handled = self.child.dispatch_event(event, ctx, app);

                if (hovering_dragbar || is_resizing)
                    && let Some(z_index) = self.dragbar.z_index
                {
                    ctx.set_cursor(self.resize_cursor(), z_index);
                }

                return child_handled || hovering_dragbar || is_resizing;
            }
            _ => {}
        }

        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }
}

fn dispatch_callback(callback: Option<&mut Handler>, ctx: &mut EventContext, app: &AppContext) {
    if let Some(callback) = callback {
        callback(ctx, app);
    }
}

#[cfg(test)]
#[path = "resizable_tests.rs"]
mod tests;
