//! What is picked by pointing: the square, the triangle and the bars, all of
//! them a place from 0 to 1 across and down.

use std::sync::Arc;

use gpui_kit::component::ActiveTheme;
use gpui_kit::*;

use super::channel::Channel;
use super::gamut_picture::{self, PICTURE_MAX_CHROMA};
use super::{ColorPicker, PickerColor, WIDTH};
use crate::osu::skin::color_space::{self, Hsv, Oklch, FULL_TURN};
use crate::ui::{hsla_of, tab_stop, NoPreview, RING_WIDTH};

const PLANE_HEIGHT: f32 = 160.0;
const THUMB: f32 = 14.0;
/// What an arrow key adds in the square, and to the triangle's lightness.
const SHADE_STEP: f32 = 0.01;
/// Shift takes this many steps at once.
const SHIFT_STEPS: f32 = 10.0;

/// How many steps one arrow press or drag step is worth.
pub(super) fn step_multiplier(modifiers: &Modifiers) -> f32 {
    if modifiers.shift {
        SHIFT_STEPS
    } else {
        1.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    Square,
    Triangle,
    HueStrip,
    Bar(Channel),
}

impl Control {
    pub const COUNT: usize = 3 + Channel::ALL.len();

    pub(super) fn index(self) -> usize {
        match self {
            Control::Square => 0,
            Control::Triangle => 1,
            Control::HueStrip => 2,
            Control::Bar(channel) => 3 + channel as usize,
        }
    }

    fn selector(self) -> String {
        match self {
            Control::Square => "picker-square".into(),
            Control::Triangle => "picker-triangle".into(),
            Control::HueStrip => "picker-hue".into(),
            Control::Bar(channel) => format!("bar-{channel:?}"),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Control::Square => "Saturation and brightness",
            Control::Triangle => "Lightness and chroma",
            Control::HueStrip => "Hue",
            Control::Bar(channel) => channel.name(),
        }
    }
}

/// Names its picker, or a drag in one would edit every other one on screen.
#[derive(Clone, Copy, PartialEq, Eq)]
struct DraggedControl {
    picker: EntityId,
    control: Control,
}

/// A ring of white with the color inside, centered on a place from 0 to 1.
pub(super) fn thumb(x: f32, y: f32, color: Hsla) -> Div {
    div()
        .absolute()
        .left(relative(x.clamp(0.0, 1.0)))
        .top(relative(y.clamp(0.0, 1.0)))
        .ml(px(-THUMB / 2.0))
        .mt(px(-THUMB / 2.0))
        .size(px(THUMB))
        .rounded_full()
        .border_2()
        .border_color(white())
        .bg(color)
        // Or the ring would be lost on a light color.
        .shadow_sm()
}

impl ColorPicker {
    /// Makes `face` something to press, drag over and move with the arrows.
    pub(super) fn make_pickable(
        &self,
        control: Control,
        face: Div,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let index = control.index();
        let dragged = DraggedControl {
            picker: cx.entity_id(),
            control,
        };
        let painted = self.bounds[index].clone();
        let measure = canvas(move |bounds, _, _| painted.set(bounds), |_, _, _, _| {})
            .absolute()
            .inset_0();
        tab_stop(div().id(control.selector()), cx)
            // The ring sits outside, so the face keeps the full width.
            .mx(-RING_WIDTH)
            .rounded(cx.theme().radius)
            .track_focus(&self.focus[index])
            .debug_selector(move || control.selector())
            .aria_label(control.name())
            .cursor_crosshair()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.pick_at(control, event.position, window, cx)
                }),
            )
            .on_drag(dragged, |_, _, _, cx| cx.new(|_| NoPreview))
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<DraggedControl>, window, cx| {
                    if *event.drag(cx) == dragged {
                        this.pick_at(control, event.event.position, window, cx)
                    }
                },
            ))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.on_arrow_key(control, event, window, cx)
            }))
            .child(face.child(measure))
    }

    fn on_arrow_key(
        &mut self,
        control: Control,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (right, up) = match event.keystroke.key.as_str() {
            "left" => (-1.0, 0.0),
            "right" => (1.0, 0.0),
            "up" => (0.0, 1.0),
            "down" => (0.0, -1.0),
            _ => return,
        };
        cx.stop_propagation();
        let times = step_multiplier(&event.keystroke.modifiers);
        self.edit(None, window, cx, |color| {
            nudge(control, color, right * times, up * times)
        });
    }

    fn pick_at(
        &mut self,
        control: Control,
        pointer: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.bounds[control.index()].get();
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            return;
        }
        let across = ((pointer.x - bounds.left()) / bounds.size.width).clamp(0.0, 1.0);
        let down = ((pointer.y - bounds.top()) / bounds.size.height).clamp(0.0, 1.0);
        self.edit(None, window, cx, |color| pick(control, color, across, down));
    }

    /// Saturation from left to right, brightness from bottom to top: white to
    /// the hue across, and black over it downwards.
    pub(super) fn render_square(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let Hsv { h, s, v } = self.color.hsv();
        let hue = hsla_of(color_space::pure_hue(h));
        let radius = cx.theme().radius;
        let shade = |angle: f32, from: Hsla, to: Hsla| {
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .bg(linear_gradient(
                    angle,
                    linear_color_stop(from, 0.),
                    linear_color_stop(to, 1.),
                ))
        };
        let face = div()
            .relative()
            .w(px(WIDTH))
            .h(px(PLANE_HEIGHT))
            .child(shade(90., white(), hue))
            .child(shade(180., transparent_black(), black()))
            .child(thumb(s, 1.0 - v, hsla_of(self.color.rgb())));
        self.make_pickable(Control::Square, face, cx)
    }

    pub(super) fn render_triangle(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let picture = self.picture_for_current_hue(window, cx);
        let Oklch { l, c, .. } = self.color.oklch();
        let face = div()
            .relative()
            .w(px(WIDTH))
            .h(px(PLANE_HEIGHT))
            .child(img(picture).size_full().object_fit(ObjectFit::Fill))
            .child(thumb(
                c / PICTURE_MAX_CHROMA,
                1.0 - l,
                hsla_of(self.color.rgb()),
            ));
        self.make_pickable(Control::Triangle, face, cx)
    }

    /// Made again only when the hue changes.
    fn picture_for_current_hue(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Arc<RenderImage> {
        let hue = self.color.oklch().h;
        if let Some((made_for, picture)) = &self.picture {
            if *made_for == hue {
                return picture.clone();
            }
        }
        let picture = Arc::new(gamut_picture::picture(hue));
        if let Some((_, old)) = self.picture.replace((hue, picture.clone())) {
            cx.drop_image(old, Some(window));
        }
        picture
    }
}

fn pick(control: Control, color: &mut PickerColor, across: f32, down: f32) {
    match control {
        Control::Square => color.set_hsv(Hsv {
            s: across,
            v: 1.0 - down,
            ..color.hsv()
        }),
        Control::Triangle => {
            set_lightness_chroma_within_srgb(color, 1.0 - down, across * PICTURE_MAX_CHROMA)
        }
        Control::HueStrip => color.set_hsv(Hsv {
            h: across * FULL_TURN,
            ..color.hsv()
        }),
        Control::Bar(channel) => channel.set(color, across * channel.max_value()),
    }
}

/// Moves by a number of arrow presses.
fn nudge(control: Control, color: &mut PickerColor, right: f32, up: f32) {
    match control {
        Control::Square => {
            let hsv = color.hsv();
            color.set_hsv(Hsv {
                s: (hsv.s + right * SHADE_STEP).clamp(0.0, 1.0),
                v: (hsv.v + up * SHADE_STEP).clamp(0.0, 1.0),
                ..hsv
            });
        }
        Control::Triangle => {
            let oklch = color.oklch();
            let l = (oklch.l + up * SHADE_STEP).clamp(0.0, 1.0);
            let c = oklch.c + right * Channel::OkChroma.step();
            set_lightness_chroma_within_srgb(color, l, c);
        }
        Control::HueStrip => {
            let hsv = color.hsv();
            let h = (hsv.h + right + up).clamp(0.0, FULL_TURN);
            color.set_hsv(Hsv { h, ..hsv });
        }
        Control::Bar(channel) => {
            let value = channel.value_in(color) + (right + up) * channel.step();
            channel.set(color, value);
        }
    }
}

/// The triangle only reaches what sRGB shows: past it, the chroma stops at
/// the edge and the lightness stays.
fn set_lightness_chroma_within_srgb(color: &mut PickerColor, l: f32, c: f32) {
    let h = color.oklch().h;
    let c = c.clamp(0.0, color_space::max_chroma(l, h));
    color.set_oklch(Oklch { l, c, h });
}
