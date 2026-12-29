//! The color picker of a swatch: an HSL and an OKLCH tab, and under both the
//! colors the skin already has.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

mod bar;
mod channel;
mod controls;
mod gamut_picture;
mod hsl_tab;
mod number_field;
mod oklch_tab;
mod picker_color;
#[cfg(test)]
mod tests;

use channel::{Channel, BAR_STOPS};
use controls::Control;
use number_field::Field;
pub use picker_color::PickerColor;

use super::hsla_of;
use crate::osu::skin::color::Rgb;

/// The width of everything inside the popover.
const WIDTH: f32 = 248.0;
/// The taller tab's, so that the popover doesn't move between them.
const TAB_BODY_HEIGHT: f32 = 346.0;
/// What a picker shows for a swatch that has no color of its own.
const NO_COLOR: Rgb = [255, 255, 255];

pub enum PickerEvent {
    /// A color was picked, as a skin stores it.
    Changed(Rgb),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Hsl,
    Oklch,
}

/// A label and the colors under it.
pub type Suggestions = (SharedString, Vec<Rgb>);

/// The tabs and their controls, to put in a popover or a panel.
pub struct ColorPicker {
    color: PickerColor,
    /// The last color told about. None until a swatch without one gets one.
    last_emitted: Option<Rgb>,
    /// A named row of colors to pick with one click, under the tabs.
    suggestions: Option<Suggestions>,
    tab: Tab,
    inputs: [Entity<InputState>; Field::COUNT],
    focus: [FocusHandle; Control::COUNT],
    /// Where each control was painted last, to read the pointer against.
    bounds: [Rc<Cell<Bounds<Pixels>>>; Control::COUNT],
    /// The colors of each bar, kept up to date for the tab showing.
    bar_stops: [[Rgb; BAR_STOPS]; Channel::ALL.len()],
    /// The triangle's picture and the hue it was made for.
    picture: Option<(f32, Arc<RenderImage>)>,
    /// Where a drag over a number began, and the number then.
    number_drag_start: Option<(Pixels, f32)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PickerEvent> for ColorPicker {}

impl ColorPicker {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = Field::all().map(|_| cx.new(|cx| InputState::new(window, cx)));
        let mut subscriptions = Vec::new();
        for (field, input) in Field::all().into_iter().zip(&inputs) {
            let typed = move |this: &mut Self,
                              input: &Entity<InputState>,
                              event: &InputEvent,
                              window: &mut Window,
                              cx: &mut Context<Self>| {
                let text = input.read(cx).value();
                this.field_event(field, event, &text, window, cx);
            };
            subscriptions.push(cx.subscribe_in(input, window, typed));
        }
        Self {
            color: PickerColor::new(NO_COLOR),
            last_emitted: None,
            suggestions: None,
            tab: Tab::Hsl,
            inputs,
            focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            bounds: std::array::from_fn(|_| Rc::default()),
            bar_stops: [[NO_COLOR; BAR_STOPS]; Channel::ALL.len()],
            picture: None,
            number_drag_start: None,
            _subscriptions: subscriptions,
        }
    }

    #[cfg(test)]
    pub fn color(&self) -> PickerColor {
        self.color
    }

    /// Starts over with another color, keeping the tab.
    pub fn show(
        &mut self,
        color: Option<Rgb>,
        suggestions: Option<Suggestions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suggestions = suggestions;
        self.color = PickerColor::new(color.unwrap_or(NO_COLOR));
        self.last_emitted = color;
        self.refresh(None, window, cx);
    }

    #[cfg(test)]
    pub fn hex_text(&self, cx: &App) -> String {
        self.inputs[Field::Hex.index()].read(cx).value().to_string()
    }

    /// Follows a change made elsewhere, without telling about it. The same
    /// color is left alone, as it may say more than its bytes do: the hue of
    /// a grey, or an OKLCH outside sRGB.
    pub fn sync(&mut self, rgb: Rgb, window: &mut Window, cx: &mut Context<Self>) {
        if self.color.rgb() == rgb {
            return;
        }
        self.color.set_rgb(rgb);
        self.last_emitted = Some(rgb);
        self.refresh(None, window, cx);
    }

    pub fn pick_rgb(&mut self, rgb: Rgb, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(None, window, cx, |color| color.set_rgb(rgb));
    }

    /// Every change of the color goes through here. The field being typed in,
    /// if any, keeps its text.
    fn edit(
        &mut self,
        field_being_typed: Option<Field>,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut PickerColor),
    ) {
        change(&mut self.color);
        self.refresh(field_being_typed, window, cx);
        let rgb = self.color.rgb();
        if self.last_emitted != Some(rgb) {
            self.last_emitted = Some(rgb);
            cx.emit(PickerEvent::Changed(rgb));
        }
    }

    /// Brings the fields and the bars up to date with the color.
    fn refresh(
        &mut self,
        field_being_typed: Option<Field>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = match self.tab {
            Tab::Hsl => Channel::HSL,
            Tab::Oklch => Channel::OKLCH,
        };
        for channel in shown {
            self.bar_stops[channel as usize] = channel.stops(&self.color);
        }
        for field in Field::all() {
            if Some(field) != field_being_typed {
                self.write_field(field, window, cx);
            }
        }
        cx.notify();
    }

    fn set_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        self.refresh(None, window, cx);
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let option = |id: &'static str, label: &'static str, tab: Tab| {
            Button::new(id)
                .debug_selector(move || id.into())
                .flex_1()
                .small()
                .label(label)
                .selected(self.tab == tab)
                .on_click(cx.listener(move |this, _, window, cx| this.set_tab(tab, window, cx)))
        };
        ButtonGroup::new("picker-tabs")
            .w_full()
            .outline()
            .child(option("tab-hsl", "HSL", Tab::Hsl))
            .child(option("tab-oklch", "OKLCH", Tab::Oklch))
    }

    fn render_suggestions(&self, (label, colors): &Suggestions, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (border, ring, radius) = (theme.border, theme.ring, theme.radius);
        let label_color = theme.muted_foreground;
        let swatches = colors.iter().enumerate().map(|(place, &rgb)| {
            let name = crate::osu::skin::color_space::format_hex(rgb);
            div()
                .id(("suggestion", place))
                .debug_selector(move || format!("suggestion-{place}"))
                .size_5()
                .rounded(radius)
                .bg(hsla_of(rgb))
                .border_1()
                .border_color(border)
                .tab_index(0)
                .role(Role::Button)
                .aria_label(SharedString::from(name))
                .cursor_pointer()
                .focus_visible(move |style| style.border_color(ring))
                .when(self.color.rgb() == rgb, |el| {
                    el.border_2().border_color(ring)
                })
                .on_click(cx.listener(move |this, _, window, cx| this.pick_rgb(rgb, window, cx)))
        });
        v_flex()
            .gap_1()
            .child(div().text_xs().text_color(label_color).child(label.clone()))
            .child(h_flex().flex_wrap().gap_1().children(swatches))
    }
}

impl Render for ColorPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.tab {
            Tab::Hsl => self.render_hsl(cx).into_any_element(),
            Tab::Oklch => self.render_oklch(window, cx).into_any_element(),
        };
        v_flex()
            .debug_selector(|| "color-picker".into())
            .w(px(WIDTH))
            .gap_2()
            .child(self.render_tabs(cx))
            .child(div().h(px(TAB_BODY_HEIGHT)).child(body))
            .children(
                self.suggestions
                    .as_ref()
                    .map(|suggestions| self.render_suggestions(suggestions, cx)),
            )
    }
}
