//! A bar: the colors it gives along it, and a thumb on the current one.

use gpui_kit::*;

use super::channel::{Channel, STOPS};
use super::plane::{thumb, Control};
use super::{hsla_of, ColorPicker};
use crate::osu::skin::color::Rgb;
use crate::osu::skin::color_space::{self, Hsv};

const HEIGHT: f32 = 14.0;
const TRACK_HEIGHT: f32 = 10.0;

/// The colors side by side, each blending into the next.
fn track(colors: &[Rgb]) -> Div {
    let round = px(TRACK_HEIGHT / 2.0);
    let last = colors.len().saturating_sub(2);
    let pieces = colors.windows(2).enumerate().map(move |(place, pair)| {
        let gradient = linear_gradient(
            90.,
            linear_color_stop(hsla_of(pair[0]), 0.),
            linear_color_stop(hsla_of(pair[1]), 1.),
        );
        let piece = div().flex_1().h_full().bg(gradient);
        match place {
            0 => piece.rounded_l(round),
            _ if place == last => piece.rounded_r(round),
            _ => piece,
        }
    });
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(px((HEIGHT - TRACK_HEIGHT) / 2.0))
        .h(px(TRACK_HEIGHT))
        .flex()
        .children(pieces)
}

/// Every hue at its purest.
fn hues() -> [Rgb; STOPS] {
    std::array::from_fn(|stop| {
        let h = 360.0 * stop as f32 / (STOPS - 1) as f32;
        color_space::to_bytes(color_space::hsv_to_rgb(Hsv { h, s: 1.0, v: 1.0 }))
    })
}

fn face(colors: &[Rgb], at: f32, color: Rgb) -> Div {
    div()
        .relative()
        .w_full()
        .h(px(HEIGHT))
        .child(track(colors))
        .child(thumb(at, 0.5, hsla_of(color)))
}

impl ColorPicker {
    /// The bar under the square.
    pub(super) fn render_hue_strip(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let hues = hues();
        let h = self.color.hsv().h;
        let at = h / 360.0;
        let hue = color_space::hsv_to_rgb(Hsv { h, s: 1.0, v: 1.0 });
        let face = face(&hues, at, color_space::to_bytes(hue)).w(px(super::WIDTH));
        self.pick_area(Control::HueStrip, face, cx)
    }

    pub(super) fn render_bar(&self, channel: Channel, cx: &mut Context<Self>) -> Stateful<Div> {
        let at = channel.of(&self.color) / channel.most();
        let face = face(&self.tracks[channel as usize], at, self.color.rgb());
        self.pick_area(Control::Bar(channel), face, cx)
    }
}
