//! One number of a color, which a bar and a number field show.

use super::picker_color::PickerColor;
use crate::osu::skin::color::Rgb;
use crate::osu::skin::color_space::{Hsl, Oklch, FIELD_MAX_CHROMA, FULL_TURN};

/// How many colors a bar's track is drawn from.
pub(super) const BAR_STOPS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Channel {
    Hue,
    Saturation,
    Lightness,
    Red,
    Green,
    Blue,
    OkLightness,
    OkChroma,
    OkHue,
}

impl Channel {
    pub const ALL: [Channel; 9] = [
        Channel::Hue,
        Channel::Saturation,
        Channel::Lightness,
        Channel::Red,
        Channel::Green,
        Channel::Blue,
        Channel::OkLightness,
        Channel::OkChroma,
        Channel::OkHue,
    ];
    pub const HSL: [Channel; 3] = [Channel::Hue, Channel::Saturation, Channel::Lightness];
    pub const RGB: [Channel; 3] = [Channel::Red, Channel::Green, Channel::Blue];
    pub const OKLCH: [Channel; 3] = [Channel::OkLightness, Channel::OkChroma, Channel::OkHue];

    pub fn name(self) -> &'static str {
        match self {
            Channel::Hue => "Hue",
            Channel::Saturation => "Saturation",
            Channel::Lightness => "Lightness",
            Channel::Red => "Red",
            Channel::Green => "Green",
            Channel::Blue => "Blue",
            Channel::OkLightness => "OKLCH lightness",
            Channel::OkChroma => "OKLCH chroma",
            Channel::OkHue => "OKLCH hue",
        }
    }

    pub fn letter(self) -> &'static str {
        match self {
            Channel::Hue | Channel::OkHue => "H",
            Channel::Saturation => "S",
            Channel::Lightness | Channel::OkLightness => "L",
            Channel::Red => "R",
            Channel::Green => "G",
            Channel::Blue => "B",
            Channel::OkChroma => "C",
        }
    }

    /// The highest value, in the unit the field shows. The lowest is 0.
    pub fn max_value(self) -> f32 {
        match self {
            Channel::Hue | Channel::OkHue => FULL_TURN,
            Channel::Saturation | Channel::Lightness | Channel::OkLightness => 100.0,
            Channel::Red | Channel::Green | Channel::Blue => 255.0,
            Channel::OkChroma => FIELD_MAX_CHROMA,
        }
    }

    /// What an arrow key adds.
    pub fn step(self) -> f32 {
        match self {
            Channel::OkChroma => 0.005,
            _ => 1.0,
        }
    }

    pub fn format(self, value: f32) -> String {
        match self {
            Channel::OkChroma => format!("{value:.3}"),
            _ => format!("{value:.0}"),
        }
    }

    pub fn value_in(self, color: &PickerColor) -> f32 {
        match self {
            Channel::Hue => color.hsl().h,
            Channel::Saturation => color.hsl().s * 100.0,
            Channel::Lightness => color.hsl().l * 100.0,
            Channel::Red => f32::from(color.rgb()[0]),
            Channel::Green => f32::from(color.rgb()[1]),
            Channel::Blue => f32::from(color.rgb()[2]),
            Channel::OkLightness => color.oklch().l * 100.0,
            Channel::OkChroma => color.oklch().c,
            Channel::OkHue => color.oklch().h,
        }
    }

    pub fn set(self, color: &mut PickerColor, value: f32) {
        let value = value.clamp(0.0, self.max_value());
        let hsl = color.hsl();
        let oklch = color.oklch();
        match self {
            Channel::Hue => color.set_hsl(Hsl { h: value, ..hsl }),
            Channel::Saturation => color.set_hsl(Hsl {
                s: value / 100.0,
                ..hsl
            }),
            Channel::Lightness => color.set_hsl(Hsl {
                l: value / 100.0,
                ..hsl
            }),
            Channel::Red => set_byte(color, 0, value),
            Channel::Green => set_byte(color, 1, value),
            Channel::Blue => set_byte(color, 2, value),
            Channel::OkLightness => color.set_oklch(Oklch {
                l: value / 100.0,
                ..oklch
            }),
            Channel::OkChroma => color.set_oklch(Oklch { c: value, ..oklch }),
            Channel::OkHue => color.set_oklch(Oklch { h: value, ..oklch }),
        }
    }

    /// The colors this gives from one end to the other, the rest unchanged.
    pub fn stops(self, color: &PickerColor) -> [Rgb; BAR_STOPS] {
        std::array::from_fn(|stop| {
            let mut at_stop = *color;
            self.set(
                &mut at_stop,
                self.max_value() * stop as f32 / (BAR_STOPS - 1) as f32,
            );
            at_stop.rgb()
        })
    }
}

fn set_byte(color: &mut PickerColor, place: usize, value: f32) {
    let mut rgb = color.rgb();
    rgb[place] = value.round() as u8;
    color.set_rgb(rgb);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_saturation_the_lightness_bar_is_grey() {
        let mut color = PickerColor::new([255, 0, 0]);
        Channel::Saturation.set(&mut color, 0.0);
        let stops = Channel::Lightness.stops(&color);
        assert!(stops.iter().all(|[r, g, b]| r == g && g == b), "{stops:?}");
        assert_eq!(stops[0], [0, 0, 0]);
        assert_eq!(stops[BAR_STOPS - 1], [255, 255, 255]);
    }

    #[test]
    fn every_channel_reads_back_what_was_set() {
        for channel in Channel::ALL {
            let mut color = PickerColor::new([40, 90, 200]);
            let wanted = channel.max_value() / 2.0;
            channel.set(&mut color, wanted);
            let found = channel.value_in(&color);
            assert!((found - wanted).abs() <= 0.51, "{channel:?} {found}");
        }
    }

    #[test]
    fn a_value_past_an_end_stops_there() {
        for channel in Channel::ALL {
            let mut color = PickerColor::new([40, 90, 200]);
            channel.set(&mut color, 1000.0);
            assert_eq!(channel.value_in(&color), channel.max_value(), "{channel:?}");
            channel.set(&mut color, -1000.0);
            assert_eq!(channel.value_in(&color), 0.0, "{channel:?}");
        }
    }

    #[test]
    fn channels_are_listed_in_the_order_of_their_numbers() {
        for (place, channel) in Channel::ALL.into_iter().enumerate() {
            assert_eq!(channel as usize, place, "{channel:?}");
        }
    }
}
