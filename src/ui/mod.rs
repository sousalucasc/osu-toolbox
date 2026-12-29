//! Theme and pieces shared by the screens.

pub mod art;
pub mod cleaner;
pub mod clipped;
pub mod collections;
pub(crate) mod color_picker;
pub mod confirm;
pub mod details;
pub mod downloads;
mod hold_sound;
pub mod map_list;
pub mod motion;
mod on_layer;
mod skin_preview;
pub mod skins;
pub mod split;
pub mod trainer;
mod trainer_locks;

pub use clipped::clipped;

use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Icon, Theme, ThemeMode};
use gpui_kit::*;

use crate::osu::skin::color::Rgb;
use crate::osu::skin::color_space;

/// Dresses the whole app in one hue, from 0 to 360. Each tool has its own, so
/// a glance tells which one is open.
pub fn apply_theme(hue: f32, cx: &mut App) {
    let tone = |saturation: f32, lightness: f32| hsla(hue / 360.0, saturation, lightness, 1.0);
    if !cx.theme().is_dark() {
        Theme::change(ThemeMode::Dark, None, cx);
    }
    Theme::update(cx, |theme| {
        let c = &mut theme.colors;
        let accent = tone(1.0, 0.70);
        let accent_hover = tone(1.0, 0.78);
        let on_accent = tone(0.6, 0.10);
        let raised = tone(0.13, 0.17);
        let raised_hover = tone(0.14, 0.22);

        c.background = tone(0.18, 0.06);
        c.foreground = tone(0.25, 0.95);
        // Panels let a little of the backdrop through.
        c.sidebar = tone(0.15, 0.10).opacity(0.90);
        c.sidebar_border = tone(0.12, 0.20);
        c.muted = raised;
        c.muted_foreground = tone(0.12, 0.70);
        c.border = tone(0.12, 0.22);
        c.popover = tone(0.15, 0.13);
        c.popover_foreground = c.foreground;
        c.input = tone(0.12, 0.46);
        c.accent = raised_hover;
        c.accent_foreground = c.foreground;
        c.secondary = raised;
        c.secondary_hover = raised_hover;
        c.secondary_active = raised_hover;
        c.secondary_foreground = c.foreground;
        c.list_hover = raised;
        c.list_active = raised_hover;
        c.selection = accent.opacity(0.35);
        c.primary = accent;
        c.primary_hover = accent_hover;
        c.primary_active = accent;
        c.primary_foreground = on_accent;
        c.button_primary = accent;
        c.button_primary_hover = accent_hover;
        c.button_primary_active = accent;
        c.button_primary_foreground = on_accent;
        c.slider_bar = accent;
        c.slider_thumb = accent;
        c.progress_bar = accent;
        c.ring = accent;
        c.caret = accent;
        c.warning = hsla(38.0 / 360.0, 0.85, 0.65, 1.0);
        c.danger = hsla(0.0, 0.85, 0.66, 1.0);
        c.success = hsla(150.0 / 360.0, 0.6, 0.6, 1.0);
        theme.radius = px(8.);
    });
}

/// One area of a screen.
pub fn panel(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .rounded(px(10.))
        .overflow_hidden()
        .bg(theme.sidebar)
}

/// Shorter windows than this make the art headers small.
const SHORT_WINDOW: f32 = 620.0;
/// How tall an art header is in a short window.
pub const SHORT_ART_HEIGHT: f32 = 72.0;

pub fn is_short_window(window: &Window) -> bool {
    f32::from(window.viewport_size().height) < SHORT_WINDOW
}

/// Covers its parent to learn how wide `view` is painted there.
pub fn watch_width<V: 'static>(
    view: Entity<V>,
    known: impl Fn(&V) -> f32 + 'static,
    learn: impl Fn(&mut V, f32, &mut Context<V>) + 'static,
) -> impl IntoElement {
    watch_size(view, known, |seen| seen.width, learn)
}

/// Covers its parent to learn something of the size `view` is painted at
/// there: what `from_size` takes from it. `learn` runs only when that differs
/// from what `known` says.
pub fn watch_size<V: 'static, T: PartialEq + Copy + 'static>(
    view: Entity<V>,
    known: impl Fn(&V) -> T + 'static,
    from_size: impl Fn(Size<f32>) -> T + 'static,
    learn: impl Fn(&mut V, T, &mut Context<V>) + 'static,
) -> impl IntoElement {
    let learn = std::rc::Rc::new(learn);
    let measure = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let seen = from_size(size(
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ));
        if known(view.read(cx)) == seen {
            return;
        }
        let (view, learn) = (view.clone(), learn.clone());
        // A redraw can't be asked for while drawing.
        window.defer(cx, move |_, cx| {
            view.update(cx, |view, cx| learn(view, seen, cx));
        });
    };
    canvas(measure, |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// A filled parallelogram, leaning like the panels in osu!.
pub fn slant(color: Hsla, lean: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (left, right) = (bounds.left(), bounds.right());
            let (top, bottom) = (bounds.top(), bounds.bottom());
            let lean = px(lean);
            let mut path = PathBuilder::fill();
            path.add_polygon(
                &[
                    point(left + lean, top),
                    point(right, top),
                    point(right - lean, bottom),
                    point(left, bottom),
                ],
                true,
            );
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size_full()
}

/// A color of a skin, as GPUI takes it.
pub fn hsla_of(rgb: Rgb) -> Hsla {
    let [r, g, b] = color_space::to_floats(rgb);
    Rgba { r, g, b, a: 1.0 }.into()
}

/// What follows the pointer in a drag that shows nothing being carried.
pub(crate) struct NoPreview;

impl Render for NoPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// A Lucide icon by name.
pub fn icon(name: &str) -> Icon {
    Icon::empty().path(format!("icons/{name}.svg"))
}

/// How thick the ring around a focused element is.
pub const RING_WIDTH: Pixels = px(2.);

/// Makes an element one that Tab reaches.
pub fn tab_stop(element: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let ring = cx.theme().ring;
    // The border is always there, so the ring moves nothing, and being inside
    // the element it isn't cut off by a list.
    element
        .tab_index(0)
        .border(RING_WIDTH)
        .border_color(transparent_black())
        .focus_visible(move |style| style.border_color(ring))
}

/// Gives the keyboard back to the screen after a click with the pointer. What
/// was pressed from the keyboard keeps the focus.
pub fn focus_home_after_pointer(
    click: &ClickEvent,
    home: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    if !click.is_keyboard() {
        home.focus(window, cx);
    }
}

/// Top of a panel: what it is, a short note and its main action.
pub fn panel_header(
    title: impl Into<SharedString>,
    note: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let title: SharedString = title.into();
    h_flex()
        .flex_shrink_0()
        .h(px(48.))
        .pl_4()
        .pr_2()
        .gap_2()
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.clone()),
        )
        .child(
            clipped(title.clone(), note)
                .flex_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground),
        )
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

/// `4.2 GB`, `512 MB` or `0.4 MB`.
pub fn file_size(bytes: u64) -> String {
    let megabytes = bytes as f64 / f64::from(1 << 20);
    if megabytes >= 1000.0 {
        format!("{:.1} GB", megabytes / 1024.0)
    } else if megabytes >= 10.0 {
        format!("{megabytes:.0} MB")
    } else if bytes > 0 {
        // Never "0.0 MB" for something that is there.
        format!("{:.1} MB", megabytes.max(0.1))
    } else {
        "0 MB".to_owned()
    }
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
        assert_eq!(super::file_size(0), "0 MB");
        assert_eq!(super::file_size(1), "0.1 MB");
        assert_eq!(super::file_size(5 << 20), "5.0 MB");
        assert_eq!(super::file_size(512 << 20), "512 MB");
        assert_eq!(super::file_size(4300 << 20), "4.2 GB");
    }
}
