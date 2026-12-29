//! A bar: the colors it gives along it, and a thumb on the current one.

use gpui_kit::component::{h_flex, ActiveTheme};
use gpui_kit::*;

use super::channel::{Channel, BAR_STOPS};
use super::controls::{thumb, Control};
use super::ColorPicker;
use crate::osu::skin::color::Rgb;
use crate::osu::skin::color_space::{self, FULL_TURN};
use crate::ui::hsla_of;

const HEIGHT: f32 = 14.0;
const TRACK_HEIGHT: f32 = 10.0;
/// How wide the number next to a bar is.
const NUMBER_WIDTH: f32 = 64.0;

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
fn hues() -> [Rgb; BAR_STOPS] {
    std::array::from_fn(|stop| {
        let hue = FULL_TURN * stop as f32 / (BAR_STOPS - 1) as f32;
        color_space::pure_hue(hue)
    })
}

fn bar_face(colors: &[Rgb], at: f32, color: Rgb) -> Div {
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
        let at = h / FULL_TURN;
        let face = bar_face(&hues, at, color_space::pure_hue(h)).w(px(super::WIDTH));
        self.make_pickable(Control::HueStrip, face, cx)
    }

    /// A bar with its letter and its number, as both tabs have them.
    pub(super) fn render_bar_row(&self, channel: Channel, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_2()
            .child(render_channel_letter(channel, cx))
            .child(div().flex_1().child(self.render_bar(channel, cx)))
            .child(
                self.render_number(channel, cx)
                    .w(px(NUMBER_WIDTH))
                    .flex_shrink_0(),
            )
    }

    pub(super) fn render_bar(&self, channel: Channel, cx: &mut Context<Self>) -> Stateful<Div> {
        let at = channel.value_in(&self.color) / channel.max_value();
        let face = bar_face(&self.bar_stops[channel as usize], at, self.color.rgb());
        self.make_pickable(Control::Bar(channel), face, cx)
    }
}

pub(super) fn render_channel_letter(channel: Channel, cx: &App) -> Div {
    div()
        .w_3()
        .flex_shrink_0()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(channel.letter())
}
