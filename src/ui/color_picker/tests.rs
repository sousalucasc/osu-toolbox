// Not `super::*`: it would replace #[test] with GPUI's own.
use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::Root;
use gpui_kit::{
    div, point, px, size, AppContext, Context, Entity, IntoElement, MouseButton, ParentElement,
    Pixels, Point, Render, Styled, Subscription, TestAppContext, VisualTestContext, Window,
};

use super::channel::Channel;
use super::controls::Control;
use super::{ColorPicker, PickerColor, PickerEvent};
use crate::osu::skin::color::Rgb;
use crate::osu::skin::color_space::{gamut_map, max_chroma, to_bytes, Oklch};

/// Pickers side by side, and what each one told about.
struct Harness {
    pickers: Vec<Entity<ColorPicker>>,
    changed: Vec<Rc<RefCell<Vec<Rgb>>>>,
    _subscriptions: Vec<Subscription>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pickers = self.pickers.iter().cloned();
        div()
            .flex()
            .gap_8()
            .p_4()
            .children(pickers.map(|picker| div().child(picker)))
    }
}

struct Pickers<'a> {
    harness: Entity<Harness>,
    cx: &'a mut VisualTestContext,
}

impl<'a> Pickers<'a> {
    /// Each one showing its color.
    fn new(colors: &[Rgb], cx: &'a mut TestAppContext) -> Self {
        cx.update(gpui_kit::init);
        let colors = colors.to_vec();
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let harness = cx.new(|cx| {
                let mut pickers = Vec::new();
                let mut changed = Vec::new();
                let mut subscriptions = Vec::new();
                for color in colors {
                    let picker = cx.new(|cx| ColorPicker::new(window, cx));
                    picker.update(cx, |picker, cx| picker.show(Some(color), None, window, cx));
                    let heard: Rc<RefCell<Vec<Rgb>>> = Rc::default();
                    let record = heard.clone();
                    subscriptions.push(cx.subscribe(&picker, move |_, _, event, _| {
                        let PickerEvent::Changed(rgb) = event;
                        record.borrow_mut().push(*rgb);
                    }));
                    pickers.push(picker);
                    changed.push(heard);
                }
                Harness {
                    pickers,
                    changed,
                    _subscriptions: subscriptions,
                }
            });
            shown = Some(harness.clone());
            Root::new(harness, window, cx)
        });
        cx.update(|window, _| window.activate_window());
        cx.simulate_resize(size(px(700.), px(700.)));
        cx.run_until_parked();
        Self {
            harness: shown.unwrap(),
            cx,
        }
    }

    fn picker(&self, index: usize) -> Entity<ColorPicker> {
        self.harness
            .read_with(self.cx, |harness, _| harness.pickers[index].clone())
    }

    fn color(&self, index: usize) -> PickerColor {
        self.picker(index)
            .read_with(self.cx, |picker, _| picker.color())
    }

    /// The last color the picker told about.
    fn told(&self, index: usize) -> Option<Rgb> {
        self.harness.read_with(self.cx, |harness, _| {
            harness.changed[index].borrow().last().copied()
        })
    }

    fn click(&mut self, part: &'static str) {
        let at = self.cx.debug_bounds(part).unwrap().center();
        self.cx.simulate_click(at, Default::default());
        self.cx.run_until_parked();
    }

    /// Replaces what a field says.
    fn retype(&mut self, field: &'static str, text: &str) {
        self.click(field);
        self.cx.simulate_keystrokes("ctrl-a");
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(from, MouseButton::Left, Default::default());
        // The first move starts the drag, the second is the one it hears.
        for _ in 0..2 {
            self.cx
                .simulate_mouse_move(to, Some(MouseButton::Left), Default::default());
        }
        self.cx
            .simulate_mouse_up(to, MouseButton::Left, Default::default());
        self.cx.run_until_parked();
    }

    fn sync(&mut self, index: usize, rgb: Rgb) {
        let picker = self.picker(index);
        self.cx.update(|window, cx| {
            picker.update(cx, |picker, cx| picker.sync(rgb, window, cx));
        });
        self.cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn a_hex_color_applies_once_it_is_whole(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[9, 9, 9]], cx);

    pickers.retype("field-Hex", "#01020");
    assert_eq!(pickers.told(0), None);

    pickers.keys("3");
    assert_eq!(pickers.told(0), Some([1, 2, 3]));
}

#[gpui_kit::test]
fn the_triangle_handle_stops_at_the_edge_of_the_stripes(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[253, 0, 0]], cx);
    pickers.click("tab-oklch");
    let triangle = pickers.cx.debug_bounds("picker-triangle").unwrap();
    let halfway = triangle.center().y;

    pickers.drag(
        point(triangle.left() + px(5.), halfway),
        point(triangle.right() + px(40.), halfway),
    );

    let color = pickers.color(0);
    let oklch = color.oklch();
    assert!((oklch.l - 0.5).abs() < 0.01, "{oklch:?}");
    assert_eq!(oklch.c, max_chroma(oklch.l, oklch.h));
    assert!(!color.is_closest_only());
    assert_eq!(pickers.told(0), Some(color.rgb()));
}

#[gpui_kit::test]
fn chroma_typed_past_srgb_tells_the_closest_color(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[253, 0, 0]], cx);
    pickers.click("tab-oklch");

    pickers.retype("field-OkChroma", "0.4");

    let color = pickers.color(0);
    assert_eq!(color.oklch().c, 0.4);
    assert!(pickers.cx.debug_bounds("closest-color").is_some());
    assert_eq!(pickers.told(0), Some(to_bytes(gamut_map(color.oklch()))));
}

#[gpui_kit::test]
fn arrows_nudge_a_number_and_shift_takes_ten(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[100, 100, 100]], cx);

    pickers.click("field-Red");
    pickers.keys("up");
    assert_eq!(pickers.told(0), Some([101, 100, 100]));
    pickers.keys("shift-up");
    assert_eq!(pickers.told(0), Some([111, 100, 100]));
    pickers.keys("down");
    assert_eq!(pickers.told(0), Some([110, 100, 100]));
}

#[gpui_kit::test]
fn dragging_on_a_number_changes_it(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[100, 100, 100]], cx);
    let from = pickers.cx.debug_bounds("field-Green").unwrap().center();

    pickers.drag(from, point(from.x + px(40.), from.y));

    assert_eq!(pickers.told(0), Some([100, 110, 100]));
}

#[gpui_kit::test]
fn arrows_move_the_focused_square_and_bars(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[200, 100, 100]], cx);
    pickers.click("picker-square");
    let before = pickers.color(0).hsv();

    pickers.keys("shift-left up");

    let after = pickers.color(0).hsv();
    assert!((after.s - (before.s - 0.1)).abs() < 0.001, "{after:?}");
    assert!((after.v - (before.v + 0.01)).abs() < 0.001, "{after:?}");

    pickers.click("bar-Hue");
    let hue = pickers.color(0).hsl().h;
    pickers.keys("right");
    assert!((pickers.color(0).hsl().h - (hue + 1.0)).abs() < 0.001);
}

#[gpui_kit::test]
fn showing_another_color_keeps_the_tab(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[9, 9, 9]], cx);
    pickers.click("tab-oklch");

    let picker = pickers.picker(0);
    pickers.cx.update(|window, cx| {
        picker.update(cx, |picker, cx| {
            picker.show(Some([1, 2, 3]), None, window, cx)
        });
    });
    pickers.cx.run_until_parked();

    assert!(pickers.cx.debug_bounds("picker-triangle").is_some());
    assert!(pickers.cx.debug_bounds("picker-square").is_none());
}

/// Where the first picker painted a control, as both have the same names.
fn painted(pickers: &Pickers, control: Control) -> gpui_kit::Bounds<Pixels> {
    pickers
        .picker(0)
        .read_with(pickers.cx, |picker, _| picker.bounds[control.index()].get())
}

#[gpui_kit::test]
fn dragging_in_one_picker_leaves_the_other_alone(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[200, 100, 100], [100, 200, 100]], cx);

    for control in [Control::Square, Control::Bar(Channel::Lightness)] {
        let area = painted(&pickers, control);
        let to = point(area.left() + px(20.), area.center().y);
        pickers.drag(area.center(), to);
    }

    assert!(pickers.told(0).is_some());
    assert_eq!(pickers.told(1), None);
    assert_eq!(pickers.color(1).rgb(), [100, 200, 100]);
}

#[gpui_kit::test]
fn dragging_a_number_leaves_the_other_picker_alone(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[100, 100, 100], [50, 50, 50]], cx);
    // The first was pressed on a number before, and remembers it.
    let first = pickers.picker(0);
    pickers.cx.update(|_, cx| {
        first.update(cx, |picker, _| {
            picker.number_drag_start = Some((px(0.), 50.0));
        });
    });
    // The name is the second's, as it was painted last.
    let from = pickers.cx.debug_bounds("field-Green").unwrap().center();

    pickers.drag(from, point(from.x + px(40.), from.y));

    assert_eq!(pickers.told(0), None);
    assert_eq!(pickers.told(1), Some([50, 60, 50]));
}

#[gpui_kit::test]
fn syncing_the_same_color_keeps_what_the_color_alone_cannot_say(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[253, 0, 0]], cx);
    pickers.click("tab-oklch");
    pickers.retype("field-OkChroma", "0.4");
    let asked: Oklch = pickers.color(0).oklch();
    let stored = pickers.color(0).rgb();

    pickers.sync(0, stored);

    assert_eq!(pickers.color(0).oklch(), asked);
}

#[gpui_kit::test]
fn syncing_another_color_shows_it_without_telling(cx: &mut TestAppContext) {
    let mut pickers = Pickers::new(&[[9, 9, 9]], cx);

    pickers.sync(0, [1, 2, 3]);

    assert_eq!(pickers.color(0).rgb(), [1, 2, 3]);
    assert_eq!(pickers.told(0), None);
}
