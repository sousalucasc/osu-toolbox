//! Draws the preview on the GPU, one picture for each frame of the screen and
//! without redrawing the rest of the window.

use gpui_kit::{Bounds, Context, Pixels, WeakEntity, Window};

use super::{SkinPreview, BACKGROUND};
use crate::preview::raster::gpu::Painter;
use crate::preview::scene;

#[derive(Default)]
pub struct Gpu {
    /// `None` leaves the drawing to the CPU painter.
    painter: Option<Painter>,
    /// A next frame is already asked for.
    looping: bool,
}

impl SkinPreview {
    /// Keeps the GPU drawing while this is on screen. `false` if it can't.
    pub(super) fn show_on_gpu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.gpu.painter.as_ref().is_none_or(Painter::is_lost) {
            self.gpu.painter = Painter::new();
        }
        if self.gpu.painter.is_none() {
            return false;
        }
        // GPUI drops this once a frame goes by without the preview in it.
        let on_screen = window.use_keyed_state("skin-preview-on-screen", cx, |_, _| ());
        if self.assets.is_some() && !self.gpu.looping {
            self.gpu.looping = true;
            ask_for_frame(cx.weak_entity(), on_screen.downgrade(), window);
        }
        true
    }

    /// Puts the GPU's picture on screen.
    pub(super) fn paint_gpu(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gpu.painter.is_none() {
            return;
        }
        // Without a render at every frame, a new size is only seen here.
        self.fit_stage(cx);
        let stage_size = self.stage.as_ref().map(|s| (s.width, s.height));
        let painter_size = self.gpu.painter.as_ref().and_then(Painter::size);
        if stage_size != painter_size && window.is_window_active() {
            self.draw_on_gpu(window);
        }
        if let Some(painter) = &self.gpu.painter {
            painter.paint(window, bounds);
        }
    }

    fn draw_on_gpu(&mut self, window: &mut Window) {
        self.catch_up();
        let (Some(painter), Some(assets), Some(stage)) =
            (&mut self.gpu.painter, &self.assets, &self.stage)
        else {
            return;
        };
        let draws = scene::draw(&self.game, &self.trail, assets, stage);
        painter.render(window, (stage.width, stage.height), BACKGROUND, &draws);
    }
}

fn ask_for_frame(view: WeakEntity<SkinPreview>, on_screen: WeakEntity<()>, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        view.update(cx, |preview, cx| {
            let lost = preview.gpu.painter.as_ref().is_none_or(Painter::is_lost);
            if on_screen.upgrade().is_some() && window.is_window_active() && !lost {
                preview.draw_on_gpu(window);
                ask_for_frame(cx.weak_entity(), on_screen, window);
            } else {
                preview.gpu.looping = false;
                preview.hold_still();
                // Starts again if the preview is still, or again, on screen.
                cx.notify();
            }
        })
        .ok();
    });
}
