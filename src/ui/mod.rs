//! Theme and pieces shared by the screens.

pub mod collections;
pub mod downloads;
pub mod skins;
pub mod trainer;

use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Icon, Theme, ThemeMode};
use gpui_kit::*;

pub fn apply_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        let c = &mut theme.colors;
        let accent: Hsla = rgb(0x5fd6a8).into();
        let accent_hover: Hsla = rgb(0x7be3bb).into();
        let on_accent: Hsla = rgb(0x08251a).into();
        let border: Hsla = rgb(0x272c36).into();
        let raised: Hsla = rgb(0x1f242d).into();

        c.background = rgb(0x14171c).into();
        c.foreground = rgb(0xe9ecf1).into();
        c.muted = raised;
        c.muted_foreground = rgb(0x98a0ae).into();
        c.border = border;
        c.popover = raised;
        c.popover_foreground = c.foreground;
        c.input = rgb(0x363d4a).into();
        c.sidebar = rgb(0x0e1014).into();
        c.sidebar_border = border;
        c.sidebar_accent = raised;
        c.secondary = raised;
        c.secondary_hover = rgb(0x29303b).into();
        c.list_hover = rgb(0x1a1e25).into();
        c.list_active = raised;
        c.primary = accent;
        c.primary_hover = accent_hover;
        c.primary_active = accent;
        c.primary_foreground = on_accent;
        c.button_primary = accent;
        c.button_primary_hover = accent_hover;
        c.button_primary_active = accent;
        c.button_primary_foreground = on_accent;
        c.slider_bar = accent;
        c.progress_bar = accent;
        c.ring = accent;
        c.caret = accent;
        c.warning = rgb(0xf0b35a).into();
        theme.radius = px(6.);
    });
}

/// A Lucide icon by name.
pub fn icon(name: &str) -> Icon {
    Icon::empty().path(format!("icons/{name}.svg"))
}

/// Top of each section: title, summary and the main control on the right.
pub fn header(
    title: impl Into<SharedString>,
    summary: String,
    action: AnyElement,
    cx: &App,
) -> Div {
    h_flex()
        .flex_shrink_0()
        .h(px(72.))
        .px_5()
        .gap_4()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                        .child(summary),
                ),
        )
        .child(action)
}

/// Message in the middle of an empty area, saying what to do.
pub fn empty(icon_name: &str, title: &str, hint: &str, cx: &App) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .p_8()
        .text_center()
        .child(
            icon(icon_name)
                .size_8()
                .text_color(cx.theme().muted_foreground),
        )
        .child(
            div()
                .mt_2()
                .font_weight(FontWeight::MEDIUM)
                .child(title.to_owned()),
        )
        .child(
            div()
                .max_w(px(380.))
                .text_color(cx.theme().muted_foreground)
                .child(hint.to_owned()),
        )
}

/// Star rating badge, in the color scale players already know.
pub fn star_pill(stars: f32) -> Div {
    let dark = stars < 6.5;
    h_flex()
        .w(px(54.))
        .h(px(20.))
        .flex_shrink_0()
        .justify_center()
        .gap_1()
        .rounded_full()
        .bg(star_color(stars))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if dark { rgb(0x14171c) } else { rgb(0xffe08a) })
        .child(icon("star").size(px(10.)))
        .child(format!("{stars:.2}"))
}

fn star_color(stars: f32) -> Rgba {
    const STOPS: [(f32, u32); 9] = [
        (0.0, 0x7fa8ff),
        (2.0, 0x5cc3ff),
        (2.7, 0x5ce6d8),
        (3.5, 0x86ea6a),
        (4.5, 0xf2e35a),
        (5.5, 0xff8f62),
        (6.5, 0xc8407e),
        (7.8, 0x5a49b8),
        (9.0, 0x23203a),
    ];
    let above = STOPS.iter().position(|(at, _)| *at > stars);
    match above {
        None => rgb(STOPS[STOPS.len() - 1].1),
        Some(0) => rgb(STOPS[0].1),
        Some(ix) => {
            let ((from, a), (to, b)) = (STOPS[ix - 1], STOPS[ix]);
            let (a, b, t) = (rgb(a), rgb(b), (stars - from) / (to - from));
            Rgba {
                r: a.r + (b.r - a.r) * t,
                g: a.g + (b.g - a.g) * t,
                b: a.b + (b.b - a.b) * t,
                a: 1.0,
            }
        }
    }
}

/// `9` or `9.3`, without extra zeros.
pub fn number(value: f32) -> String {
    format!("{}", (value * 10.0).round() / 10.0)
}

pub fn duration(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// `5071` becomes `5,071`.
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (ix, c) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn count(n: usize, singular: &str, plural: &str) -> String {
    format!(
        "{} {}",
        thousands(n),
        if n == 1 { singular } else { plural }
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats_numbers() {
        assert_eq!(super::thousands(999), "999");
        assert_eq!(super::thousands(1_234_567), "1,234,567");
        assert_eq!(super::number(9.0), "9");
        assert_eq!(super::number(9.299_999), "9.3");
        assert_eq!(super::duration(125), "2:05");
    }
}
