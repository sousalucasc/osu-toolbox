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
const PREVIEW_CONTROLS_HEIGHT: f32 = 36.0;
/// What the stage keeps clear around the preview.
const STAGE_PADDING: f32 = 8.0;
/// The shape of the game.
const PICTURE_SHAPE: f32 = 4.0 / 3.0;

/// What the stage learned of itself on the last frames.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct StageFit {
    /// The room inside the stage's padding.
    pub room: Size<f32>,
    /// The tallest the hitsounds under the picture were while they show.
    /// It only grows, so a grid that rewraps at the new width cannot make
    /// the preview bounce between two sizes.
    sounds_height: f32,
    /// How big the preview was last painted while the hitsounds show.
    pub painted_sounds: Size<f32>,
}

impl StageFit {
    /// What the preview shows under its picture: the controls, or the
    /// hitsounds too when they are being chosen.
    fn height_under_picture(&self, with_sounds: bool) -> f32 {
        if with_sounds {
            self.sounds_height.max(PREVIEW_CONTROLS_HEIGHT)
        } else {
            PREVIEW_CONTROLS_HEIGHT
        }
    }

    /// The widest the preview can be with all it shows in the room.
    pub fn widest_preview(&self, with_sounds: bool) -> f32 {
        let under = self.height_under_picture(with_sounds);
        let for_height = (self.room.height - under).max(0.0) * PICTURE_SHAPE;
        self.room.width.min(for_height).max(0.0)
    }

    /// Takes in how big the whole preview was painted with the hitsounds.
    fn learn_sounds(&mut self, painted: Size<f32>) -> bool {
        let under = painted.height - painted.width / PICTURE_SHAPE;
        if under > self.sounds_height + 0.5 {
            self.sounds_height = under;
            return true;
        }
        false
    }

    /// The hitsounds are hidden: they are measured afresh next time.
    pub fn forget_sounds(&mut self) {
        self.sounds_height = 0.0;
        self.painted_sounds = Size::default();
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
        let width = self.stage.widest_preview(with_sounds);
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
            // The hitsounds only show while they are being chosen. Until the
            // preview can be told what to show, they are clipped away.
            .when(!with_sounds, |el| {
                el.h(px(width / PICTURE_SHAPE + PREVIEW_CONTROLS_HEIGHT))
                    .overflow_hidden()
            })
            .child(self.preview.clone())
            .when(with_sounds, |el| {
                el.child(watch_size(
                    cx.entity(),
                    |this: &Self| this.stage.painted_sounds,
                    |seen| seen,
                    |this, painted, cx| {
                        this.stage.painted_sounds = painted;
                        if this.stage.learn_sounds(painted) {
                            cx.notify();
                        }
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

    fn room(width: f32, height: f32) -> StageFit {
        StageFit {
            room: size(width, height),
            ..StageFit::default()
        }
    }

    #[test]
    fn a_wide_stage_fits_the_picture_and_controls_to_its_height() {
        let width = room(1000.0, 336.0).widest_preview(false);
        assert_eq!(width, (336.0 - PREVIEW_CONTROLS_HEIGHT) * 4.0 / 3.0);
    }

    #[test]
    fn a_narrow_stage_gives_the_picture_its_width() {
        assert_eq!(room(300.0, 900.0).widest_preview(false), 300.0);
    }

    #[test]
    fn the_hitsounds_make_the_picture_smaller() {
        let mut fit = room(1000.0, 600.0);
        // 400 wide: 300 of picture and 200 under it.
        fit.learn_sounds(size(400.0, 500.0));
        let with_sounds = fit.widest_preview(true);
        assert!(
            (with_sounds - 400.0 * 4.0 / 3.0).abs() < 0.01,
            "{with_sounds}"
        );
        assert_eq!(
            fit.widest_preview(false),
            (600.0 - PREVIEW_CONTROLS_HEIGHT) * 4.0 / 3.0
        );
    }

    #[test]
    fn hitsounds_that_rewrap_shorter_keep_the_preview_still() {
        let mut fit = room(1000.0, 600.0);
        fit.learn_sounds(size(400.0, 500.0));
        let first = fit.widest_preview(true);
        // Wider, the grid takes fewer rows: 100 under the picture.
        assert!(!fit.learn_sounds(size(600.0, 550.0)));
        assert_eq!(fit.widest_preview(true), first);
    }
}
