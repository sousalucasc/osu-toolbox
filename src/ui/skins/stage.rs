//! The stage: the preview, as big as its place lets it be.
//!
//! The preview sizes its picture from its width, so the stage gives it the
//! width at which the picture, and what must show under it, fit the height.

use gpui_kit::component::{h_flex, v_flex, ActiveTheme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::SkinsView;
use crate::ui::{panel, watch_size};

/// The play button under the picture, and the gap above it.
pub(super) const PREVIEW_CONTROLS_HEIGHT: f32 = 36.0;
/// What the stage keeps clear around the preview.
const STAGE_PADDING: f32 = 8.0;
/// The shape of the game.
const PICTURE_SHAPE: f32 = 4.0 / 3.0;

/// What the stage learned of itself on the last frame.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct StageFit {
    /// The room inside the stage's padding.
    pub room: Size<f32>,
    /// How tall the preview was, all of it, with the sounds under it.
    pub preview_height: f32,
}

impl StageFit {
    /// What the preview shows under its picture: the controls, or the
    /// hitsounds too when they are being chosen.
    fn height_under_picture(&self, with_sounds: bool, width: f32) -> f32 {
        let measured = self.preview_height - width / PICTURE_SHAPE;
        if with_sounds && measured > PREVIEW_CONTROLS_HEIGHT {
            measured
        } else {
            PREVIEW_CONTROLS_HEIGHT
        }
    }

    /// The widest the preview can be with all it shows in the room.
    pub fn preview_width(&self, with_sounds: bool, last_width: f32) -> f32 {
        let under = self.height_under_picture(with_sounds, last_width);
        let for_height = (self.room.height - under).max(0.0) * PICTURE_SHAPE;
        self.room.width.min(for_height).max(0.0)
    }
}

impl SkinsView {
    pub(super) fn render_stage(&self, cx: &mut Context<Self>) -> Div {
        let stage = panel(cx).relative().size_full().p(px(STAGE_PADDING));
        if self.mix.base().is_none() {
            let hint = div()
                .text_color(cx.theme().muted_foreground)
                .child("Choose a base skin to see it in action");
            return stage.child(h_flex().size_full().justify_center().child(hint));
        }
        let with_sounds = self.slot.is_sound();
        let width = self.stage.preview_width(with_sounds, self.preview_width);
        let room = div().absolute().inset(px(STAGE_PADDING)).child(watch_size(
            cx.entity(),
            |this: &Self| this.stage.room,
            |seen| seen,
            |this, room, cx| {
                this.stage.room = room;
                cx.notify();
            },
        ));
        let preview = div()
            .debug_selector(|| "stage-preview".into())
            .relative()
            .flex_shrink_0()
            .w(px(width))
            // The hitsounds only show while they are being chosen.
            .when(!with_sounds, |el| {
                el.h(px(width / PICTURE_SHAPE + PREVIEW_CONTROLS_HEIGHT))
                    .overflow_hidden()
            })
            .child(self.preview.clone())
            .when(with_sounds, |el| {
                el.child(watch_size(
                    cx.entity(),
                    |this: &Self| (this.stage.preview_height, this.preview_width),
                    |seen| (seen.height, seen.width),
                    |this, (height, width), cx| {
                        this.stage.preview_height = height;
                        this.preview_width = width;
                        cx.notify();
                    },
                ))
            });
        stage.child(room).child(
            v_flex()
                .debug_selector(|| "stage".into())
                .size_full()
                .items_center()
                .justify_center()
                .child(preview),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::{StageFit, PREVIEW_CONTROLS_HEIGHT};

    #[test]
    fn a_wide_stage_fits_the_picture_and_controls_to_its_height() {
        let fit = StageFit {
            room: size(1000.0, 336.0),
            preview_height: 0.0,
        };
        let width = fit.preview_width(false, 0.0);
        assert_eq!(width, (336.0 - PREVIEW_CONTROLS_HEIGHT) * 4.0 / 3.0);
    }

    #[test]
    fn a_narrow_stage_gives_the_picture_its_width() {
        let fit = StageFit {
            room: size(300.0, 900.0),
            preview_height: 0.0,
        };
        assert_eq!(fit.preview_width(false, 0.0), 300.0);
    }

    #[test]
    fn the_hitsounds_make_the_picture_smaller() {
        // Last frame: 400 wide, so 300 of picture and 200 under it.
        let fit = StageFit {
            room: size(1000.0, 600.0),
            preview_height: 500.0,
        };
        let with_sounds = fit.preview_width(true, 400.0);
        assert!(
            (with_sounds - 400.0 * 4.0 / 3.0).abs() < 0.01,
            "{with_sounds}"
        );
        assert_eq!(
            fit.preview_width(false, 400.0),
            (600.0 - PREVIEW_CONTROLS_HEIGHT) * 4.0 / 3.0
        );
    }
}
