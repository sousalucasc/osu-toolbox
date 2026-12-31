//! Draws an element on another layer of the window than what is around it.

use gpui_kit::*;

/// Draws `child` on `layer`, in the place and with the clicks it would have
/// anyway. Without a layer it is drawn like anything else.
pub fn on_layer(layer: Option<CompositionSurfaceId>, child: impl IntoElement) -> OnLayer {
    OnLayer {
        layer,
        child: child.into_any_element(),
    }
}

pub struct OnLayer {
    layer: Option<CompositionSurfaceId>,
    child: AnyElement,
}

impl OnLayer {
    fn draw(&mut self, window: &mut Window, draw: impl FnOnce(&mut AnyElement, &mut Window)) {
        let child = &mut self.child;
        let Some(layer) = self.layer else {
            draw(child, window);
            return;
        };
        if let Err(error) = window.with_composition_surface(layer, |window| draw(child, window)) {
            eprintln!("Could not draw over the skin preview: {error}");
        }
    }
}

impl Element for OnLayer {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.draw(window, |child, window| {
            child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.draw(window, |child, window| child.paint(window, cx));
    }
}
