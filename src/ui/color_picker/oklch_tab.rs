//! The OKLCH tab: the triangle of lightness and chroma at the hue, then L, C
//! and H, which can also ask for colors a skin can't store.

use gpui_kit::component::{v_flex, ActiveTheme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::channel::Channel;
use super::number_field::Field;
use super::ColorPicker;

impl ColorPicker {
    pub(super) fn render_oklch(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let triangle = self.render_triangle(window, cx);
        let muted = cx.theme().muted_foreground;
        let warning = cx.theme().warning;
        // Always as tall, so that showing it moves nothing.
        let closest =
            div()
                .h_4()
                .text_xs()
                .text_color(warning)
                .when(self.color.is_closest_only(), |el| {
                    el.debug_selector(|| "closest-color".into())
                        .child("Saved as the closest color")
                });
        v_flex()
            .gap_2()
            .child(triangle)
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("Striped: can't be saved in a skin"),
            )
            .children(Channel::OKLCH.map(|channel| self.render_bar_row(channel, cx)))
            .child(closest)
            .child(self.render_text_field(Field::Oklch))
    }
}
