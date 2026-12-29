//! Where GPUI takes no picture drawn by the app, the CPU painter does it all.

use gpui_kit::{Bounds, Context, Pixels, Window};

use super::SkinPreview;

#[derive(Default)]
pub struct Gpu;

impl SkinPreview {
    pub(super) fn keep_drawing_on_gpu(&mut self, _: &mut Window, _: &mut Context<Self>) -> bool {
        false
    }

    pub(super) fn paint_gpu(&mut self, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) {}
}
