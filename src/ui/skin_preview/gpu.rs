//! Draws the preview on the GPU, one picture for each frame of the screen and
//! without redrawing the rest of the window.

use std::error::Error;
use std::time::Instant;

use gpui_kit::component::ActiveTheme;
use gpui_kit::{Bounds, CompositionSurfaceId, Context, Pixels, WeakEntity, Window};

use super::frame_stats::FrameStats;
use super::{SkinPreview, BACKGROUND, PICTURE_BORDER};
use crate::preview::raster::gpu::{Painter, SetUp};

/// Frames the CPU painter draws after the GPU failed, before the GPU is tried
/// again, so that a broken one is not set up anew at every frame.
const FRAMES_BEFORE_RETRY: u32 = 120;

/// Who draws the preview.
#[derive(Default)]
enum Drawer<P> {
    #[default]
    Untried,
    Gpu(P),
    /// The CPU painter, until the GPU is tried again.
    Cpu {
        frames_left: u32,
    },
}

impl<P> Drawer<P> {
    /// The GPU's painter for this frame, set up if needed. `None` leaves the
    /// frame to the CPU painter.
    fn next_frame(
        &mut self,
        is_lost: impl FnOnce(&P) -> bool,
        set_up: impl FnOnce() -> SetUp<P>,
    ) -> Option<&mut P> {
        if self.painter().is_some_and(is_lost) {
            self.fail();
        }
        if let Self::Cpu { frames_left } = self {
            if *frames_left > 0 {
                *frames_left -= 1;
                return None;
            }
        }
        if self.painter().is_none() {
            match set_up() {
                SetUp::Done(painter) => *self = Self::Gpu(painter),
                // The CPU draws this one, and the GPU is asked again.
                SetUp::NotYet => *self = Self::Untried,
                SetUp::Failed => self.fail(),
            }
        }
        self.painter_mut()
    }

    fn painter(&self) -> Option<&P> {
        match self {
            Self::Gpu(painter) => Some(painter),
            _ => None,
        }
    }

    fn painter_mut(&mut self) -> Option<&mut P> {
        match self {
            Self::Gpu(painter) => Some(painter),
            _ => None,
        }
    }

    /// Drops the GPU's painter and leaves the next frames to the CPU's.
    fn fail(&mut self) {
        *self = Self::Cpu {
            frames_left: FRAMES_BEFORE_RETRY,
        };
    }
}

#[derive(Default)]
pub struct Gpu {
    drawer: Drawer<Painter>,
    /// A next frame is already asked for.
    next_frame_requested: bool,
    /// The radius of the picture's corners, in pixels.
    corner: f32,
    stats: FrameStats,
}

impl Gpu {
    /// The layer of the window over the picture, if it has one of its own.
    pub(super) fn above(&self) -> Option<CompositionSurfaceId> {
        self.drawer.painter().and_then(Painter::above)
    }

    /// Takes the picture off the window at once.
    pub(super) fn hide(&self) {
        if let Some(painter) = self.drawer.painter() {
            painter.hide();
        }
    }
}

impl SkinPreview {
    /// Keeps the GPU drawing while this is on screen. `false` if it can't.
    pub(super) fn keep_drawing_on_gpu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let drawer = &mut self.gpu.drawer;
        let set_up = || Painter::new(window);
        if drawer.next_frame(Painter::is_lost, set_up).is_none() {
            return false;
        }
        let corner = f32::from(cx.theme().radius) - PICTURE_BORDER;
        self.gpu.corner = corner.max(0.0) * window.scale_factor();
        // The CPU painter's last pictures, if the GPU failed for a while.
        let pictures = [self.shown.take(), self.previous.take()];
        for picture in pictures.into_iter().flatten() {
            cx.drop_image(picture, Some(window));
        }
        // GPUI drops this once a frame goes by without the preview in it.
        let on_screen = window.use_keyed_state("skin-preview-on-screen", cx, |_, _| ());
        if self.assets.is_some() && !self.gpu.next_frame_requested {
            self.gpu.next_frame_requested = true;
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
        if self.gpu.drawer.painter().is_none() {
            return;
        }
        // Without a render at every frame, a new size is only seen here.
        self.fit_stage(cx);
        let stage_size = self.stage.as_ref().map(|s| (s.width, s.height));
        let painter_size = self.gpu.drawer.painter().and_then(Painter::size);
        if stage_size != painter_size && window.is_window_active() {
            self.draw_on_gpu(window);
        }
        let painter = self.gpu.drawer.painter_mut();
        let shown = painter.map(|p| p.paint(window, bounds));
        if let Some(Err(error)) = shown {
            self.give_up_on_gpu(&*error);
        }
    }

    fn draw_on_gpu(&mut self, window: &mut Window) {
        let started = Instant::now();
        self.catch_up();
        let Some(stage) = self.stage.clone() else {
            return;
        };
        let Some(draws) = self.draws(&stage) else {
            return;
        };
        let Some(painter) = self.gpu.drawer.painter_mut() else {
            return;
        };
        let size = (stage.width, stage.height);
        if let Err(error) = painter.render(window, size, self.gpu.corner, BACKGROUND, &draws) {
            self.give_up_on_gpu(&*error);
        }
        self.gpu.stats.count(started.elapsed());
    }

    /// The CPU painter takes over, from the next time the preview is rendered.
    fn give_up_on_gpu(&mut self, error: &dyn Error) {
        eprintln!("Could not draw the skin preview on the GPU: {error}");
        self.gpu.drawer.fail();
    }
}

fn ask_for_frame(view: WeakEntity<SkinPreview>, on_screen: WeakEntity<()>, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        view.update(cx, |preview, cx| {
            let painter = preview.gpu.drawer.painter();
            let working = painter.is_some_and(|p| !p.is_lost());
            let on_screen_now = on_screen.upgrade().is_some();
            if on_screen_now && window.is_window_active() && working {
                preview.draw_on_gpu(window);
                preview.refresh_timeline(window, cx);
                ask_for_frame(cx.weak_entity(), on_screen, window);
            } else {
                preview.gpu.next_frame_requested = false;
                preview.hold_still();
                if !on_screen_now {
                    if let Some(painter) = preview.gpu.drawer.painter_mut() {
                        painter.leave(window);
                    }
                }
                // Starts again if the preview is still, or again, on screen.
                cx.notify();
            }
        })
        .ok();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_leaves_the_cpu_to_draw_and_the_gpu_is_tried_again() {
        let mut drawer = Drawer::default();
        assert!(drawer.next_frame(|_| false, || SetUp::Done(1)).is_some());
        drawer.fail();
        for _ in 0..FRAMES_BEFORE_RETRY {
            let set_up = || panic!("set up again too soon");
            assert!(drawer.next_frame(|_| false, set_up).is_none());
        }
        assert_eq!(
            drawer.next_frame(|_| false, || SetUp::Done(2)),
            Some(&mut 2)
        );
    }

    #[test]
    fn a_lost_painter_is_dropped() {
        let mut drawer = Drawer::Gpu(1);
        assert!(drawer.next_frame(|_| true, || SetUp::Done(2)).is_none());
        assert!(drawer.painter().is_none());
    }

    #[test]
    fn no_gpu_is_not_asked_for_at_every_frame() {
        let mut drawer = Drawer::<u8>::default();
        assert!(drawer.next_frame(|_| false, || SetUp::Failed).is_none());
        let set_up = || panic!("set up again too soon");
        assert!(drawer.next_frame(|_| false, set_up).is_none());
    }

    #[test]
    fn a_gpu_being_opened_is_asked_for_at_every_frame() {
        let mut drawer = Drawer::default();
        assert!(drawer.next_frame(|_| false, || SetUp::NotYet).is_none());
        assert_eq!(
            drawer.next_frame(|_| false, || SetUp::Done(1)),
            Some(&mut 1)
        );
    }
}
