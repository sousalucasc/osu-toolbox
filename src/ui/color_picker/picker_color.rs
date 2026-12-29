//! The color being picked, in every way the picker shows it.

use crate::osu::skin::color::Rgb;
use crate::osu::skin::color_space::{self, Hsl, Hsv, Oklch, UnitRgb};

/// Under this there is no saturation or light to speak of.
const NO_AMOUNT: f32 = 0.0001;
/// Greys come out of the OKLab matrices with a trace of chroma.
const NO_CHROMA: f32 = 0.001;

/// Each way of naming the color is kept, so that going between them doesn't
/// drift, and so that a hue survives the greys, which have none.
#[derive(Debug, Clone, Copy)]
pub struct PickerColor {
    rgb: Rgb,
    hsv: Hsv,
    hsl: Hsl,
    oklch: Oklch,
}

impl PickerColor {
    pub fn new(rgb: Rgb) -> Self {
        let mut color = Self {
            rgb,
            hsv: Hsv::default(),
            hsl: Hsl::default(),
            oklch: Oklch::default(),
        };
        color.set_rgb(rgb);
        color
    }

    /// The color as a skin stores it.
    pub fn rgb(&self) -> Rgb {
        self.rgb
    }

    pub fn hsv(&self) -> Hsv {
        self.hsv
    }

    pub fn hsl(&self) -> Hsl {
        self.hsl
    }

    pub fn oklch(&self) -> Oklch {
        self.oklch
    }

    /// Whether the stored color is only the closest one to what was asked.
    pub fn is_closest_only(&self) -> bool {
        !color_space::is_in_srgb(self.oklch)
    }

    pub fn set_rgb(&mut self, rgb: Rgb) {
        self.rgb = rgb;
        let floats = color_space::to_floats(rgb);
        self.sync_hsv_from(floats);
        self.sync_hsl_from(floats);
        self.sync_oklch_from(floats);
    }

    pub fn set_hsv(&mut self, hsv: Hsv) {
        let floats = color_space::hsv_to_rgb(hsv);
        self.rgb = color_space::to_bytes(floats);
        self.hsv = hsv;
        self.sync_hsl_from(floats);
        // So a grey keeps the hue just picked.
        self.hsl.h = hsv.h;
        self.sync_oklch_from(floats);
    }

    pub fn set_hsl(&mut self, hsl: Hsl) {
        let floats = color_space::hsl_to_rgb(hsl);
        self.rgb = color_space::to_bytes(floats);
        self.hsl = hsl;
        self.sync_hsv_from(floats);
        // So a grey keeps the hue just picked.
        self.hsv.h = hsl.h;
        self.sync_oklch_from(floats);
    }

    /// May be outside sRGB, unlike what gets stored.
    pub fn set_oklch(&mut self, oklch: Oklch) {
        let floats = color_space::gamut_map(oklch);
        self.rgb = color_space::to_bytes(floats);
        self.oklch = oklch;
        self.sync_hsv_from(floats);
        self.sync_hsl_from(floats);
    }

    /// Keeps what the new color doesn't say: the hue of a grey, and the
    /// saturation of black.
    fn sync_hsv_from(&mut self, rgb: UnitRgb) {
        let mut hsv = color_space::rgb_to_hsv(rgb);
        if hsv.s < NO_AMOUNT {
            hsv.h = self.hsv.h;
        }
        if hsv.v < NO_AMOUNT {
            hsv.s = self.hsv.s;
        }
        self.hsv = hsv;
    }

    /// Like [`Self::sync_hsv_from`], where white has no saturation either.
    fn sync_hsl_from(&mut self, rgb: UnitRgb) {
        let mut hsl = color_space::rgb_to_hsl(rgb);
        if hsl.s < NO_AMOUNT {
            hsl.h = self.hsl.h;
        }
        if hsl.l < NO_AMOUNT || hsl.l > 1.0 - NO_AMOUNT {
            hsl.s = self.hsl.s;
            hsl.h = self.hsl.h;
        }
        self.hsl = hsl;
    }

    fn sync_oklch_from(&mut self, rgb: UnitRgb) {
        let mut oklch = color_space::rgb_to_oklch(rgb);
        if oklch.c < NO_CHROMA {
            oklch.h = self.oklch.h;
        }
        self.oklch = oklch;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blue_at_hue_200() -> PickerColor {
        let mut color = PickerColor::new([0, 0, 0]);
        color.set_hsv(Hsv {
            h: 200.0,
            s: 0.8,
            v: 0.9,
        });
        color
    }

    #[test]
    fn hue_is_kept_without_saturation() {
        let mut color = blue_at_hue_200();
        color.set_hsv(Hsv {
            s: 0.0,
            ..color.hsv()
        });
        assert_eq!(color.hsv().h, 200.0);
        assert_eq!(color.hsl().h, 200.0);
        color.set_rgb([90, 90, 90]);
        assert_eq!(color.hsv().h, 200.0);
    }

    #[test]
    fn saturation_is_kept_through_black() {
        let mut color = blue_at_hue_200();
        let before = color.hsl().s;
        color.set_hsv(Hsv {
            v: 0.0,
            ..color.hsv()
        });
        assert_eq!(color.rgb(), [0, 0, 0]);
        assert_eq!(color.hsv().s, 0.8);
        assert_eq!(color.hsl().s, before);
        color.set_rgb([0, 0, 0]);
        assert_eq!(color.hsv().s, 0.8);
    }

    #[test]
    fn saturation_is_kept_through_the_ends_of_lightness() {
        let mut color = blue_at_hue_200();
        color.set_hsl(Hsl {
            s: 0.6,
            ..color.hsl()
        });
        color.set_hsl(Hsl {
            l: 1.0,
            ..color.hsl()
        });
        assert_eq!(color.rgb(), [255, 255, 255]);
        assert_eq!(color.hsl().s, 0.6);
        assert_eq!(color.hsl().h, 200.0);
    }

    #[test]
    fn oklch_hue_is_kept_without_chroma() {
        let mut color = blue_at_hue_200();
        let hue = color.oklch().h;
        color.set_rgb([120, 120, 120]);
        assert_eq!(color.oklch().h, hue);
        color.set_oklch(Oklch {
            c: 0.0,
            ..color.oklch()
        });
        assert_eq!(color.oklch().h, hue);
        assert_eq!(color.hsv().h, 200.0);
    }

    #[test]
    fn oklch_outside_srgb_stays_as_asked_and_stores_the_closest() {
        let mut color = blue_at_hue_200();
        let wanted = Oklch {
            l: 0.7,
            c: 0.4,
            h: 150.0,
        };
        color.set_oklch(wanted);
        assert_eq!(color.oklch(), wanted);
        assert!(color.is_closest_only());
        let closest = color_space::to_bytes(color_space::gamut_map(wanted));
        assert_eq!(color.rgb(), closest);
    }

    #[test]
    fn a_stored_color_is_not_only_the_closest() {
        for rgb in [[255, 0, 0], [0, 0, 255], [255, 255, 255], [0, 0, 0]] {
            assert!(!PickerColor::new(rgb).is_closest_only(), "{rgb:?}");
        }
    }
}
