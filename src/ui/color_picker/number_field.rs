//! The fields: numbers to type, nudge with the arrows or drag sideways, and
//! the two that take a whole color.

use gpui_kit::component::input::{Input, InputEvent};
use gpui_kit::component::Sizable;
use gpui_kit::*;

use super::channel::Channel;
use super::controls::step_multiplier;
use super::ColorPicker;
use crate::osu::skin::color_space;
use crate::ui::NoPreview;

/// How far a drag goes for one step.
const PIXELS_PER_STEP: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    Number(Channel),
    Hex,
    Oklch,
}

impl Field {
    pub const COUNT: usize = Channel::ALL.len() + 2;

    /// In the order of [`Field::index`].
    pub fn all() -> [Field; Field::COUNT] {
        std::array::from_fn(|index| {
            if let Some(&channel) = Channel::ALL.get(index) {
                Field::Number(channel)
            } else if index == Channel::ALL.len() {
                Field::Hex
            } else {
                Field::Oklch
            }
        })
    }

    pub(super) fn index(self) -> usize {
        match self {
            Field::Number(channel) => channel as usize,
            Field::Hex => Channel::ALL.len(),
            Field::Oklch => Channel::ALL.len() + 1,
        }
    }

    fn selector(self) -> String {
        match self {
            Field::Number(channel) => format!("field-{channel:?}"),
            Field::Hex => "field-Hex".into(),
            Field::Oklch => "field-Oklch".into(),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Field::Number(channel) => channel.name(),
            Field::Hex => "Hex color",
            Field::Oklch => "OKLCH color",
        }
    }
}

/// Names its picker, or a drag in one would edit every other one on screen.
#[derive(Clone, Copy, PartialEq, Eq)]
struct DraggedNumber {
    picker: EntityId,
    channel: Channel,
}

impl ColorPicker {
    pub(super) fn write_field(&self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let text = match field {
            Field::Number(channel) => channel.format(channel.value_in(&self.color)),
            Field::Hex => color_space::format_hex(self.color.rgb()),
            Field::Oklch => color_space::format_oklch(self.color.oklch()),
        };
        let input = &self.inputs[field.index()];
        if input.read(cx).value() != text {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    /// Applies what is typed as soon as it reads as a value. Leaving the field
    /// puts its text in order.
    pub(super) fn field_event(
        &mut self,
        field: Field,
        event: &InputEvent,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => self.apply_text(field, text, window, cx),
            InputEvent::Blur | InputEvent::PressEnter { .. } => self.write_field(field, window, cx),
            InputEvent::Focus => {}
        }
    }

    fn apply_text(
        &mut self,
        field: Field,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field_being_typed = Some(field);
        match field {
            Field::Number(channel) => {
                let number = text.trim().parse::<f32>().ok();
                if let Some(number) = number.filter(|number| number.is_finite()) {
                    self.edit(field_being_typed, window, cx, |color| {
                        channel.set(color, number)
                    });
                }
            }
            Field::Hex => {
                if let Some(rgb) = color_space::parse_hex(text) {
                    self.edit(field_being_typed, window, cx, |color| color.set_rgb(rgb));
                }
            }
            Field::Oklch => {
                if let Some(oklch) = color_space::parse_oklch(text) {
                    self.edit(field_being_typed, window, cx, |color| {
                        color.set_oklch(oklch)
                    });
                }
            }
        }
    }

    pub(super) fn render_text_field(&self, field: Field) -> Stateful<Div> {
        let input = Input::new(&self.inputs[field.index()])
            .small()
            .aria_label(field.name());
        div()
            .id(field.selector())
            .debug_selector(move || field.selector())
            .child(input)
    }

    pub(super) fn render_number(&self, channel: Channel, cx: &mut Context<Self>) -> Stateful<Div> {
        let dragged = DraggedNumber {
            picker: cx.entity_id(),
            channel,
        };
        self.render_text_field(Field::Number(channel))
            .cursor_col_resize()
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let direction = match event.keystroke.key.as_str() {
                    "up" => 1.0,
                    "down" => -1.0,
                    _ => return,
                };
                cx.stop_propagation();
                let times = step_multiplier(&event.keystroke.modifiers);
                this.edit(None, window, cx, |color| {
                    let value = channel.value_in(color) + direction * times * channel.step();
                    channel.set(color, value);
                });
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    this.number_drag_start =
                        Some((event.position.x, channel.value_in(&this.color)));
                }),
            )
            .on_drag(dragged, |_, _, _, cx| cx.new(|_| NoPreview))
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<DraggedNumber>, window, cx| {
                    if *event.drag(cx) == dragged {
                        this.drag_number(channel, &event.event, window, cx)
                    }
                },
            ))
    }

    fn drag_number(
        &mut self,
        channel: Channel,
        pointer: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((from, start)) = self.number_drag_start else {
            return;
        };
        let times = step_multiplier(&pointer.modifiers);
        let steps = (f32::from(pointer.position.x - from) / PIXELS_PER_STEP).trunc();
        let value = start + steps * times * channel.step();
        self.edit(None, window, cx, |color| channel.set(color, value));
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use super::Field;

    #[test]
    fn fields_are_listed_in_the_order_of_their_numbers() {
        for (place, field) in Field::all().into_iter().enumerate() {
            assert_eq!(field.index(), place, "{field:?}");
        }
    }
}
