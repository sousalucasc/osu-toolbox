//! Where things go in the picture: the whole osu! screen, at 4:3, with the
//! playfield inside it where stable puts it.
//!
//! Skin images are made for a screen of 1024x768 "screen units", in which an
//! image is as large as its own pixels (@2x ones half of theirs). Stable's
//! own code places things on a screen of 640x480: those numbers are turned
//! into screen units with `STABLE_SCALE`, as lazer does.

use std::sync::Arc;

use crate::preview::motion::Point;
use crate::preview::play::PLAYFIELD;
use crate::preview::raster::{Sprite, Texture};

/// The screen skin images are made for.
pub const SCREEN: Point = (1024.0, 768.0);
/// From stable's 640x480 to screen units (lazer's
/// `LegacySkin.STABLE_MAGIC_SCALE_FACTOR`).
pub const STABLE_SCALE: f32 = 1.6;
/// Where stable puts the playfield's top left corner on its 640x480 screen:
/// centred, and 8 lower (lazer's `OsuPlayfieldAdjustmentContainer`, whose
/// playfield is 512 of 640 wide; the wiki's spinner, centred at 397 of 768).
const PLAYFIELD_CORNER: Point = (
    (640.0 - PLAYFIELD.0) / 2.0,
    (480.0 - PLAYFIELD.1) / 2.0 + 8.0,
);

/// Which point of an image is put at its place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Origin {
    Centre,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Origin {
    /// As shares of the image's width and height, from its top left.
    fn share(self) -> Point {
        match self {
            Origin::Centre => (0.5, 0.5),
            Origin::TopLeft => (0.0, 0.0),
            Origin::TopRight => (1.0, 0.0),
            Origin::BottomLeft => (0.0, 1.0),
            Origin::BottomRight => (1.0, 1.0),
        }
    }
}

/// What depends only on the size of the picture.
pub struct Stage {
    pub width: usize,
    pub height: usize,
    /// Pixels per osu! pixel.
    pub(super) zoom: f32,
    /// Pixels per screen unit.
    unit: f32,
    /// Where the screen's top left corner is in the picture.
    corner: Point,
}

impl Stage {
    pub fn new(width: usize, height: usize) -> Self {
        let unit = (width as f32 / SCREEN.0).min(height as f32 / SCREEN.1);
        let corner = (
            (width as f32 - SCREEN.0 * unit) / 2.0,
            (height as f32 - SCREEN.1 * unit) / 2.0,
        );
        Self {
            width,
            height,
            zoom: unit * STABLE_SCALE,
            unit,
            corner,
        }
    }

    /// Where a point of the playfield is in the picture.
    pub(super) fn place(&self, (x, y): Point) -> Point {
        self.screen((
            (PLAYFIELD_CORNER.0 + x) * STABLE_SCALE,
            (PLAYFIELD_CORNER.1 + y) * STABLE_SCALE,
        ))
    }

    /// The opposite: which point of the playfield a pixel is.
    pub fn point(&self, (x, y): Point) -> Point {
        (
            (x - self.corner.0) / self.zoom - PLAYFIELD_CORNER.0,
            (y - self.corner.1) / self.zoom - PLAYFIELD_CORNER.1,
        )
    }

    /// Where a point of the screen, in screen units, is in the picture.
    pub(super) fn screen(&self, (x, y): Point) -> Point {
        (self.corner.0 + x * self.unit, self.corner.1 + y * self.unit)
    }

    /// Pixels per screen unit.
    pub(super) fn unit(&self) -> f32 {
        self.unit
    }

    /// An image placed on the screen: its `origin` at `at`, in screen units,
    /// `scale` times its own size.
    pub(super) fn sprite(
        &self,
        texture: &Arc<Texture>,
        at: Point,
        origin: Origin,
        scale: f32,
        alpha: f32,
    ) -> Sprite {
        let (share_x, share_y) = origin.share();
        let centre = (
            at.0 + (0.5 - share_x) * texture.width() * scale,
            at.1 + (0.5 - share_y) * texture.height() * scale,
        );
        Sprite::new(texture, self.screen(centre), scale * self.unit, alpha)
    }
}
