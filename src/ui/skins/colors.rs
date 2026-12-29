//! The Colors group of the mix: its rows, and the pickers of their swatches.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{back_button, SkinsView, SAME_AS_BASE};
use crate::osu::skin::color::{Color, ColorChoices, Colors, Rgb, DEFAULT_COMBO, MAX_COMBO};
use crate::osu::skin::color_space::format_hex;
use crate::osu::skin::Skin;
use crate::ui::color_picker::{ColorPicker, PickerEvent};
use crate::ui::{clipped, count, hsla_of, icon};

/// One square that opens a color picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Swatch {
    /// The combo color of this place, counted from 0.
    Combo(usize),
    Single(Color),
}

impl Swatch {
    fn all() -> impl Iterator<Item = Swatch> {
        let combo = (0..MAX_COMBO).map(Swatch::Combo);
        combo.chain(Color::ALL.map(Swatch::Single))
    }

    fn index(self) -> usize {
        match self {
            Swatch::Combo(place) => place,
            Swatch::Single(color) => MAX_COMBO + color as usize,
        }
    }

    /// The color it has in the result, or in osu! if the result sets none.
    fn value_in(self, colors: &Colors) -> Option<Rgb> {
        match self {
            Swatch::Combo(place) => colors.combo_shown().get(place).copied(),
            Swatch::Single(color) => colors.get(color).or(color.default_value()),
        }
    }

    fn label(self) -> String {
        match self {
            Swatch::Combo(place) => format!("Combo color {}", place + 1),
            Swatch::Single(color) => single_label(color).to_owned(),
        }
    }

    fn selector(self) -> String {
        match self {
            Swatch::Combo(place) => format!("swatch-Combo{}", place + 1),
            Swatch::Single(color) => format!("swatch-{}", color.key()),
        }
    }
}

fn single_label(color: Color) -> &'static str {
    match color {
        Color::SliderBorder => "Slider border",
        Color::SliderTrack => "Slider track",
        Color::SliderBall => "Slider ball",
        Color::SpinnerBackground => "Spinner background",
        Color::SongSelectActiveText => "Song select active text",
        Color::SongSelectInactiveText => "Song select inactive text",
        Color::MenuGlow => "Menu glow",
        Color::InputOverlayText => "Input overlay text",
        Color::StarBreakAdditive => "Star break additive",
    }
}

/// The colors a skin has, each once: the combo ones first.
fn colors_in_use(colors: &Colors) -> Vec<Rgb> {
    let combo = colors.combo_shown().iter().copied();
    let singles = Color::ALL.iter().filter_map(|&color| colors.get(color));
    let mut in_use = Vec::new();
    for rgb in combo.chain(singles) {
        if !in_use.contains(&rgb) {
            in_use.push(rgb);
        }
    }
    in_use
}

/// The picker the swatches share, and which of them has it open.
pub(super) struct Swatches {
    pub picker: Entity<ColorPicker>,
    open_swatch: Option<Swatch>,
    focus_handles: Vec<FocusHandle>,
    _subscription: Subscription,
}

impl Swatches {
    pub fn new(window: &mut Window, cx: &mut Context<SkinsView>) -> Self {
        let picker = cx.new(|cx| ColorPicker::new(window, cx));
        let picked = |this: &mut SkinsView,
                      _: Entity<ColorPicker>,
                      event: &PickerEvent,
                      cx: &mut Context<SkinsView>| {
            let PickerEvent::Changed(rgb) = event;
            if let Some(swatch) = this.swatches.open_swatch {
                this.set_color(swatch, *rgb, cx);
            }
        };
        let subscription = cx.subscribe(&picker, picked);
        Self {
            picker,
            open_swatch: None,
            focus_handles: Swatch::all()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            _subscription: subscription,
        }
    }

    pub fn focus_of(&self, swatch: Swatch) -> &FocusHandle {
        &self.focus_handles[swatch.index()]
    }
}

/// The square of a swatch, which opens the picker.
#[derive(IntoElement)]
struct SwatchSquare {
    index: usize,
    color: Option<Rgb>,
    label: SharedString,
    focus: FocusHandle,
    selected: bool,
}

impl Selectable for SwatchSquare {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl RenderOnce for SwatchSquare {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let ring = theme.ring;
        let hex = self.color.map(|rgb| SharedString::from(format_hex(rgb)));
        div()
            .id(("swatch-square", self.index))
            .size_6()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.input)
            .track_focus(&self.focus)
            .role(Role::Button)
            .aria_label(self.label)
            .cursor_pointer()
            .focus_visible(move |style| style.border_2().border_color(ring))
            .when_some(self.color, |el, rgb| el.bg(hsla_of(rgb)))
            .when_some(hex, |el, hex| {
                el.tooltip(move |window, cx| Tooltip::new(hex.clone()).build(window, cx))
            })
    }
}

/// The picker under the name of its swatch, with buttons to put the color
/// back to the base's (when it was changed) and to close it.
fn picker_with_header(
    swatch: Swatch,
    is_changed: bool,
    view: Entity<SkinsView>,
    picker: Entity<ColorPicker>,
) -> Div {
    let reset_view = view.clone();
    let reset = is_changed.then(|| {
        back_button("picker-reset")
            .debug_selector(|| "picker-reset".into())
            .xsmall()
            .on_click(move |_, _, cx| {
                reset_view.update(cx, |this, cx| this.reset_swatch(swatch, cx))
            })
    });
    let close = Button::new("picker-close")
        .debug_selector(|| "picker-close".into())
        .ghost()
        .xsmall()
        .icon(icon("x"))
        .accessibility_label("Close the color picker")
        .on_click(move |_, _, cx| view.update(cx, |this, cx| this.close_any_picker(cx)));
    let header = h_flex()
        .justify_between()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(swatch.label()),
        )
        .child(h_flex().gap_1().children(reset).child(close));
    v_flex()
        .debug_selector(|| "picker-popover".into())
        .gap_2()
        .child(header)
        .child(picker)
}

/// Small squares of a skin's colors, for the list of skins.
pub(super) fn skin_swatches(colors: &Colors) -> Div {
    let border = colors.get(Color::SliderBorder);
    let shown = colors.combo_shown().iter().copied().chain(border);
    h_flex()
        .gap_1()
        .min_w_0()
        .overflow_hidden()
        .children(shown.map(|rgb| {
            div()
                .size_4()
                .flex_shrink_0()
                .rounded(px(4.))
                .bg(hsla_of(rgb))
        }))
}

impl SkinsView {
    pub(super) fn colors_value(&self) -> String {
        let changed = self.mix.count_changed_colors();
        match &self.colors_from {
            _ if changed == 0 => SAME_AS_BASE.to_owned(),
            Some(skin) => format!("From {}", skin.name),
            None => count(changed, "color changed", "colors changed"),
        }
    }

    pub(super) fn open_picker(
        &mut self,
        swatch: Swatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let colors = self.mix.colors();
        let color = swatch.value_in(colors);
        let from_skin = ("From this skin".into(), colors_in_use(colors));
        self.swatches.open_swatch = Some(swatch);
        self.swatches.picker.update(cx, |picker, cx| {
            picker.show(color, Some(from_skin), window, cx)
        });
        cx.notify();
    }

    /// Keeps the open picker on its swatch's color when something else
    /// changes it, such as a reload of the skins.
    pub(super) fn sync_open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let colors = self.mix.colors();
        let color = self
            .swatches
            .open_swatch
            .and_then(|swatch| swatch.value_in(colors));
        if let Some(color) = color {
            self.swatches
                .picker
                .update(cx, |picker, cx| picker.sync(color, window, cx));
        }
    }

    /// Only if this swatch is still the open one: a press on another swatch
    /// closes this one after that one opened.
    fn close_picker(&mut self, swatch: Swatch, cx: &mut Context<Self>) {
        if self.swatches.open_swatch == Some(swatch) {
            self.close_any_picker(cx);
        }
    }

    pub(super) fn close_any_picker(&mut self, cx: &mut Context<Self>) {
        self.swatches.open_swatch = None;
        cx.notify();
    }

    pub(super) fn copy_colors(&mut self, skin: Arc<Skin>) {
        let is_base = self.mix.base().is_some_and(|base| base.dir == skin.dir);
        if is_base {
            self.clear_chosen_colors();
        } else {
            let colors = ColorChoices::all_from(&skin.colors);
            self.mix.edit_colors(|chosen| *chosen = colors);
            self.colors_from = Some(skin);
        }
    }

    pub(super) fn clear_chosen_colors(&mut self) {
        self.mix
            .edit_colors(|chosen| *chosen = ColorChoices::default());
        self.colors_from = None;
    }

    fn colors_edited(&mut self, cx: &mut Context<Self>) {
        self.colors_from = None;
        self.status = None;
        cx.notify();
    }

    fn set_color(&mut self, swatch: Swatch, rgb: Rgb, cx: &mut Context<Self>) {
        match swatch {
            Swatch::Combo(place) => {
                let mut combo = self.mix.colors().combo_shown().to_vec();
                if let Some(color) = combo.get_mut(place) {
                    *color = rgb;
                    self.set_combo(combo, cx);
                }
            }
            Swatch::Single(color) => {
                let is_of_mix = self.mix.colors_before_choices().get(color) == Some(rgb);
                self.mix.edit_colors(|chosen| {
                    if is_of_mix {
                        chosen.use_from_mix(color);
                    } else {
                        chosen.set(color, Some(rgb));
                    }
                });
                self.colors_edited(cx);
            }
        }
    }

    fn set_combo(&mut self, combo: Vec<Rgb>, cx: &mut Context<Self>) {
        let is_of_mix = self.mix.colors_before_choices().combo_shown() == combo;
        self.mix
            .edit_colors(|chosen| chosen.combo = (!is_of_mix).then_some(combo));
        self.colors_edited(cx);
    }

    /// The new one is a color of osu!'s own, to tell it from the last.
    fn add_combo_color(&mut self, cx: &mut Context<Self>) {
        let mut combo = self.mix.colors().combo_shown().to_vec();
        if combo.len() < MAX_COMBO {
            combo.push(DEFAULT_COMBO[combo.len() % DEFAULT_COMBO.len()]);
            self.set_combo(combo, cx);
        }
    }

    fn remove_combo_color(&mut self, place: usize, cx: &mut Context<Self>) {
        let mut combo = self.mix.colors().combo_shown().to_vec();
        if combo.len() > 1 && place < combo.len() {
            combo.remove(place);
            self.set_combo(combo, cx);
        }
    }

    /// Whether this swatch shows another color than the base would give it.
    fn is_swatch_changed(&self, swatch: Swatch) -> bool {
        let mix = self.mix.colors_before_choices();
        match swatch {
            Swatch::Single(color) => self.mix.color_choices().is_changed(color, mix),
            Swatch::Combo(place) => {
                let base = mix.combo_shown().get(place);
                let shown = self.mix.colors().combo_shown().get(place);
                base != shown
            }
        }
    }

    /// Puts one swatch back to the base's color. A combo color the base
    /// doesn't have stays as it is: removing it is the right-click's job.
    fn reset_swatch(&mut self, swatch: Swatch, cx: &mut Context<Self>) {
        match swatch {
            Swatch::Single(color) => {
                self.mix.edit_colors(|chosen| chosen.use_from_mix(color));
                self.colors_edited(cx);
            }
            Swatch::Combo(place) => {
                let base = self
                    .mix
                    .colors_before_choices()
                    .combo_shown()
                    .get(place)
                    .copied();
                if let Some(base) = base {
                    self.set_color(swatch, base, cx);
                }
            }
        }
    }

    pub(super) fn render_all_colors_back(&self, cx: &mut Context<Self>) -> Option<Button> {
        let button = || {
            back_button("undo").on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.clear_chosen_colors();
                this.colors_edited(cx);
            }))
        };
        (self.mix.count_changed_colors() > 0).then(button)
    }

    /// The rows under Colors.
    pub(super) fn render_colors(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mix = self.mix.colors_before_choices();
        let result = self.mix.colors();
        let mut rows = vec![self.render_combo_row(mix, result, cx)];
        rows.extend(Color::ALL.map(|color| self.render_color_row(color, mix, result, cx)));
        rows
    }

    fn render_combo_row(
        &self,
        mix: &Colors,
        result: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let changed = self.mix.color_choices().is_combo_changed(mix);
        let is_default = result.combo.is_empty();
        let back = changed.then(|| {
            back_button("back-combo")
                .debug_selector(|| "back-Combo".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.mix.edit_colors(|chosen| chosen.combo = None);
                    this.colors_edited(cx);
                }))
        });
        let shown = result.combo_shown().len();
        let swatches: Vec<_> = (0..shown)
            .map(|place| self.render_combo_swatch(place, is_default, cx))
            .collect();
        let add = (shown < MAX_COMBO).then(|| {
            Button::new("add-combo")
                .debug_selector(|| "add-combo".into())
                .ghost()
                .small()
                .icon(icon("plus"))
                .accessibility_label("Add a combo color")
                .tooltip("Add a combo color")
                .on_click(cx.listener(|this, _, _, cx| this.add_combo_color(cx)))
        });
        v_flex()
            .flex_shrink_0()
            .pl(px(40.))
            .pr_3()
            .pb_1()
            .child(row_header("Combo colors", changed, is_default, cx).children(back))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .children(swatches)
                    .children(add),
            )
            .into_any_element()
    }

    fn render_combo_swatch(
        &self,
        place: usize,
        is_default: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let swatch = Swatch::Combo(place);
        self.render_swatch(swatch, is_default, cx)
            .id(("combo", place))
            // Right-click, or Delete on the focused swatch.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| this.remove_combo_color(place, cx)),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let removes = matches!(event.keystroke.key.as_str(), "delete" | "backspace");
                // While open, these keys edit the hex field.
                if removes && this.swatches.open_swatch.is_none() {
                    cx.stop_propagation();
                    this.remove_combo_color(place, cx);
                }
            }))
    }

    fn render_swatch(&self, swatch: Swatch, is_default: bool, cx: &mut Context<Self>) -> Div {
        let view = cx.entity();
        let close_view = view.clone();
        let picker = self.swatches.picker.clone();
        let is_changed = self.is_swatch_changed(swatch);
        let square = SwatchSquare {
            index: swatch.index(),
            color: swatch.value_in(self.mix.colors()),
            label: swatch.label().into(),
            focus: self.swatches.focus_of(swatch).clone(),
            selected: false,
        };
        let popover = Popover::new(("swatch", swatch.index()))
            .open(self.swatches.open_swatch == Some(swatch))
            .on_open_change(move |open, window, cx| {
                view.update(cx, |this, cx| {
                    if *open {
                        this.open_picker(swatch, window, cx);
                    } else {
                        this.close_picker(swatch, cx);
                    }
                });
            })
            .trigger(square)
            .p_4()
            .content(move |_, _, _| {
                picker_with_header(swatch, is_changed, close_view.clone(), picker.clone())
            });
        div()
            .debug_selector(move || swatch.selector())
            .flex_shrink_0()
            // Or a black one would not be seen.
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .when(is_default, |el| el.opacity(0.5))
            .child(popover)
    }

    fn render_color_row(
        &self,
        color: Color,
        mix: &Colors,
        result: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let changed = self.mix.color_choices().is_changed(color, mix);
        let is_default = result.get(color).is_none();
        // Its way back to base is in its picker, next to the close button.
        row_header(single_label(color), changed, is_default, cx)
            .flex_shrink_0()
            .pl(px(40.))
            .pr_3()
            .child(self.render_swatch(Swatch::Single(color), is_default, cx))
            .into_any_element()
    }
}

/// The name of a color, saying under it when it is left to osu!.
fn row_header(label: &'static str, changed: bool, is_default: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let name = v_flex()
        .flex_1()
        .min_w_0()
        .child(clipped(label, label).when(changed, |el| el.text_color(theme.primary)))
        .when(is_default, |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("osu! default"),
            )
        });
    let height = if is_default { px(42.) } else { px(36.) };
    h_flex().h(height).gap_2().child(name)
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use super::{colors_in_use, Colors};

    #[test]
    fn the_colors_of_a_skin_are_listed_once_with_the_combo_ones_first() {
        let ini = "[Colours]\nCombo1: 1,1,1\nCombo2: 2,2,2\n\
                   SliderBorder: 3,3,3\nSliderBall: 1,1,1\n";
        let in_use = colors_in_use(&Colors::read(ini));
        assert_eq!(in_use, [[1, 1, 1], [2, 2, 2], [3, 3, 3]]);
    }
}
