use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::Vector2F;

use super::{
    AfterLayoutContext, AppContext, Element, EventContext, LayoutContext, PaintContext, Point,
    SizeConstraint,
};
use crate::event::DispatchedEvent;

/// Placeholder surface that reports its painted window bounds to [`crate::Scene`] so the
/// platform window can synchronize an embedded native WebView to the exact layout slot.
pub struct NativeWebViewSurface {
    id: u64,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl NativeWebViewSurface {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            size: None,
            origin: None,
        }
    }
}

impl Element for NativeWebViewSurface {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        _: &mut LayoutContext,
        _: &AppContext,
    ) -> Vector2F {
        let max_constraint = constraint.max;
        let x = if max_constraint.x().is_infinite() {
            constraint.min.x()
        } else {
            max_constraint.x()
        };
        let y = if max_constraint.y().is_infinite() {
            constraint.min.y()
        } else {
            max_constraint.y()
        };
        let size = Vector2F::new(x, y);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, _: &mut AfterLayoutContext, _: &AppContext) {}

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, _: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        if let Some(size) = self.size
            && size.x() > 0.0
            && size.y() > 0.0
        {
            ctx.scene
                .set_native_webview_slot(self.id, RectF::new(origin, size));
        }
    }

    fn dispatch_event(
        &mut self,
        _: &DispatchedEvent,
        _: &mut EventContext,
        _: &AppContext,
    ) -> bool {
        false
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

/// Transparent wrapper element that suppresses any native WebView slot painted into the
/// current [`crate::Scene`], keeping embedded native views hidden behind workspace modals.
pub struct SuppressNativeWebView {
    child: Box<dyn Element>,
}

impl SuppressNativeWebView {
    pub fn new(child: Box<dyn Element>) -> Self {
        Self { child }
    }
}

impl Element for SuppressNativeWebView {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.child.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        ctx.scene.suppress_native_webview();
        self.child.paint(origin, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }
}
