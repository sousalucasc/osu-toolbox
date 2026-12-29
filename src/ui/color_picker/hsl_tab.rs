//! The HSL tab: the square and its hue bar to pick from, then H, S and L, and
//! the color as hex and RGB.

use gpui_kit::component::{h_flex, v_flex, ActiveTheme};
use gpui_kit::*;

use super::channel::Channel;
use super::number_field::Field;
use super::ColorPicker;

impl ColorPicker {
    pub(super) fn render_hsl(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_2()
            .child(self.render_square(cx))
            .child(self.render_hue_strip(cx))
            .children(Channel::HSL.map(|channel| self.render_bar_row(channel, cx)))
            .child(self.render_hex_and_rgb(cx))
    }

    /// A bar with its letter and its number, as both tabs have them.
    pub(super) fn render_bar_row(&self, channel: Channel, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_2()
            .child(letter(channel, cx))
            .child(div().flex_1().child(self.render_bar(channel, cx)))
            .child(self.render_number(channel, cx).w(px(64.)).flex_shrink_0())
    }

    fn render_hex_and_rgb(&self, cx: &mut Context<Self>) -> Div {
        let rgb = Channel::RGB.map(|channel| {
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(letter(channel, cx))
                .child(self.render_number(channel, cx).flex_1().min_w_0())
        });
        v_flex()
            .gap_1()
            .child(self.render_text_field(Field::Hex))
            .child(h_flex().gap_2().children(rgb))
    }
}

fn letter(channel: Channel, cx: &App) -> Div {
    div()
        .w_3()
        .flex_shrink_0()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(channel.letter())
}
