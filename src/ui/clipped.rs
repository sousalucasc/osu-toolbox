//! One line of text that says the rest in a tooltip when it is cut off.

use std::sync::Arc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// `text` on one line, ending in "…" when there is no room for all of it.
pub fn clipped(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Clipped {
    Clipped {
        id: id.into(),
        text: text.into(),
        style: StyleRefinement::default(),
    }
}

#[derive(IntoElement)]
pub struct Clipped {
    id: ElementId,
    text: SharedString,
    style: StyleRefinement,
}

impl Styled for Clipped {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Clipped {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = one_line(self.text);
        // The text is part of the id: a row that shows another one starts over,
        // without the old tooltip.
        let id = ElementId::NamedChild(Arc::new(self.id), text.clone());
        let cut_off = window.use_keyed_state(id.clone(), cx, |_, _| false);
        let is_cut_off = *cut_off.read(cx);
        let tooltip = text.clone();

        // Around the text, so that the caller's padding is not measured as room.
        let line = div()
            .relative()
            .truncate()
            .child(text.clone())
            .child(watch_width(text, cut_off));
        let mut element = div().id(id).min_w_0();
        element.style().refine(&self.style);
        element.child(line).when(is_cut_off, |element| {
            element.tooltip(move |window, cx| text_tooltip(tooltip.clone(), window, cx))
        })
    }
}

fn one_line(text: SharedString) -> SharedString {
    if text.contains(['\n', '\r']) {
        text.replace(['\n', '\r'], " ").into()
    } else {
        text
    }
}

/// Covers the line to learn how wide it was painted, and keeps `cut_off` true
/// while `text` needs more than that.
fn watch_width(text: SharedString, cut_off: Entity<bool>) -> impl IntoElement {
    let measure = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        // Half a pixel is rounding, not a letter that is missing.
        let is_cut_off = natural_width(&text, window) > bounds.size.width + px(0.5);
        if *cut_off.read(cx) == is_cut_off {
            return;
        }
        // A redraw can't be asked for while drawing.
        window.defer(cx, move |_, cx| {
            cut_off.update(cx, |cut_off, cx| {
                *cut_off = is_cut_off;
                cx.notify();
            });
        });
    };
    canvas(measure, |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// How wide `text` is when nothing cuts it off, in the style around it.
fn natural_width(text: &SharedString, window: &Window) -> Pixels {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let runs = [style.to_run(text.len())];
    window
        .text_system()
        .shape_line(text.clone(), font_size, &runs, None)
        .width
}

fn text_tooltip(text: SharedString, window: &mut Window, cx: &mut App) -> AnyView {
    Tooltip::element(move |_, _| {
        let selector = text.clone();
        div()
            .debug_selector(move || format!("tooltip: {selector}"))
            .child(text.clone())
    })
    .build(window, cx)
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::time::Duration;

    use gpui_kit::base::Root;
    use gpui_kit::{
        div, point, px, AppContext, Context, Entity, IntoElement, Modifiers, ParentElement, Render,
        Styled, TestAppContext, VisualTestContext, Window,
    };

    use super::clipped;

    const LONG: &str = "A collection name far too long for the little room it gets here";
    const LONG_TOO: &str = "Another name that is also much too long to be shown in full";

    /// One text under one id, the way a row of a list shows it.
    struct Row {
        text: &'static str,
        width: f32,
        padding: f32,
    }

    impl Render for Row {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let text = clipped("row", self.text).px(px(self.padding));
            div().size_full().child(div().w(px(self.width)).child(text))
        }
    }

    fn shown<'a>(
        text: &'static str,
        width: f32,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Row>, &'a mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let mut row = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Row {
                text,
                width,
                padding: 0.0,
            });
            row = Some(view.clone());
            Root::new(view, window, cx)
        });
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        (row.unwrap(), cx)
    }

    fn change(row: &Entity<Row>, cx: &mut VisualTestContext, edit: impl FnOnce(&mut Row)) {
        row.update(cx, |row, cx| {
            edit(row);
            cx.notify();
        });
        cx.run_until_parked();
    }

    /// Rests the pointer on the row and tells whether this tooltip comes up.
    fn has_tooltip(text: &str, cx: &mut VisualTestContext) -> bool {
        let none = Modifiers::default();
        // Away first, so that the next move is a new hover.
        cx.simulate_mouse_move(point(px(900.), px(600.)), None, none);
        cx.simulate_mouse_move(point(px(5.), px(5.)), None, none);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let selector = format!("tooltip: {text}").leak();
        cx.debug_bounds(selector).is_some()
    }

    #[gpui_kit::test]
    fn only_cut_off_text_has_a_tooltip(cx: &mut TestAppContext) {
        let (row, cx) = shown(LONG, 60.0, cx);
        assert!(has_tooltip(LONG, cx));
        change(&row, cx, |row| {
            row.text = "Hi";
            row.width = 200.0;
        });
        assert!(!has_tooltip("Hi", cx));
    }

    #[gpui_kit::test]
    fn the_tooltip_follows_a_new_text_and_a_new_width(cx: &mut TestAppContext) {
        let (row, cx) = shown("Hi", 200.0, cx);
        assert!(!has_tooltip("Hi", cx));
        change(&row, cx, |row| row.text = LONG);
        assert!(has_tooltip(LONG, cx));
        change(&row, cx, |row| row.text = LONG_TOO);
        assert!(has_tooltip(LONG_TOO, cx));
        change(&row, cx, |row| row.width = 900.0);
        assert!(!has_tooltip(LONG_TOO, cx));
        change(&row, cx, |row| row.width = 60.0);
        assert!(has_tooltip(LONG_TOO, cx));
    }

    #[gpui_kit::test]
    fn padding_takes_room_from_the_text(cx: &mut TestAppContext) {
        let (row, cx) = shown("Jumps", 200.0, cx);
        change(&row, cx, |row| row.padding = 95.0);
        assert!(has_tooltip("Jumps", cx));
    }

    #[gpui_kit::test]
    fn line_breaks_are_shown_as_spaces(cx: &mut TestAppContext) {
        let (_, cx) = shown("Two\nlines that are too long for this", 60.0, cx);
        assert!(has_tooltip("Two lines that are too long for this", cx));
    }
}
