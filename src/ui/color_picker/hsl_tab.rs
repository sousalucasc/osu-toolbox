//! The HSL tab: the square and its hue bar to pick from, then H, S and L, and
//! the color as RGB and hex.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::bar::render_channel_letter;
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
            .child(self.render_rgb_and_hex(cx))
    }

    fn render_rgb_and_hex(&self, cx: &mut Context<Self>) -> Div {
        let rgb = Channel::RGB.map(|channel| {
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(render_channel_letter(channel, cx))
                .child(self.render_number(channel, cx).flex_1().min_w_0())
        });
        v_flex()
            .gap_1()
            .child(h_flex().gap_2().children(rgb))
            .child(self.render_text_field(Field::Hex))
    }
}
