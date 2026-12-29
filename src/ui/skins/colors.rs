//! The Colors group of the mix: its rows, and the pickers of their swatches.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{back_button, MixColors, SkinsView, SAME_AS_BASE};
use crate::osu::skin::color::{Color, ColorChoices, Colors, Rgb, DEFAULT_COMBO, MAX_COMBO};
use crate::osu::skin::{self, Skin};
use crate::ui::{clipped, count, icon};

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

fn hsla_of([red, green, blue]: Rgb) -> Hsla {
    let channel = |value: u8| f32::from(value) / 255.0;
    Rgba {
        r: channel(red),
        g: channel(green),
        b: channel(blue),
        a: 1.0,
    }
    .into()
}

/// The skin.ini has no transparency, so it is dropped.
fn rgb_of(color: Hsla) -> Rgb {
    let color = Rgba::from(color);
    [color.r, color.g, color.b].map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The pickers of every swatch, made once.
pub(super) struct Swatches {
    states: Vec<Entity<ColorPickerState>>,
    _subscriptions: Vec<Subscription>,
}

impl Swatches {
    pub fn new(window: &mut Window, cx: &mut Context<SkinsView>) -> Self {
        let mut states = Vec::new();
        let mut subscriptions = Vec::new();
        for swatch in Swatch::all() {
            let state = cx.new(|cx| ColorPickerState::new(window, cx));
            let chosen = move |this: &mut SkinsView,
                               _: Entity<ColorPickerState>,
                               event: &ColorPickerEvent,
                               cx: &mut Context<SkinsView>| {
                let ColorPickerEvent::Change(color) = event;
                if let Some(color) = color {
                    this.set_color(swatch, rgb_of(*color), cx);
                }
            };
            subscriptions.push(cx.subscribe(&state, chosen));
            subscriptions.push(cx.observe_in(&state, window, keep_hex_field));
            states.push(state);
        }
        Self {
            states,
            _subscriptions: subscriptions,
        }
    }

    pub fn state(&self, swatch: Swatch) -> &Entity<ColorPickerState> {
        &self.states[swatch.index()]
    }
}

/// The colors at the top of the palette: those of osu!, white and black.
fn featured_colors() -> Vec<Hsla> {
    let plain = [[255, 255, 255], [0, 0, 0]];
    DEFAULT_COMBO
        .into_iter()
        .chain(plain)
        .map(hsla_of)
        .collect()
}

/// The picker only shows its hex field once it has a color to show, which the
/// ones left to the combo color don't.
fn keep_hex_field(
    _: &mut SkinsView,
    state: Entity<ColorPickerState>,
    window: &mut Window,
    cx: &mut Context<SkinsView>,
) {
    let picker = state.read(cx);
    let needs_one = picker.is_open() && picker.preview().is_none();
    let has_leftover = !picker.is_open() && picker.preview() != picker.value();
    if needs_one {
        state.update(cx, |state, cx| state.preview_color(white(), window, cx));
    } else if has_leftover {
        state.update(cx, |state, cx| state.clear_preview(window, cx));
    }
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
    pub(super) fn refresh_mix_colors(&mut self) {
        let Some(base) = self.base.clone() else {
            self.mix_colors = None;
            return;
        };
        let swaps = self.swaps_from(&base);
        if self
            .mix_colors
            .as_ref()
            .is_some_and(|m| m.is_of(&base, &swaps))
        {
            return;
        }
        let colors = {
            let borrowed: Vec<_> = swaps.iter().map(|(part, skin)| (*part, &**skin)).collect();
            skin::mixed_colors(&base, &borrowed)
        };
        self.mix_colors = Some(MixColors {
            base,
            swaps,
            colors,
        });
    }

    /// The colors before any is chosen.
    fn colors_of_mix(&self) -> Colors {
        let mix = self.mix_colors.as_ref();
        mix.map(|m| m.colors.clone()).unwrap_or_default()
    }

    pub(super) fn result_colors(&self) -> Colors {
        self.colors.over(&self.colors_of_mix())
    }

    pub(super) fn changed_parts(&self) -> usize {
        let colors_changed = self.colors.changed(&self.colors_of_mix()) > 0;
        self.changed_groups() + usize::from(colors_changed)
    }

    pub(super) fn colors_value(&self) -> String {
        let changed = self.colors.changed(&self.colors_of_mix());
        match &self.colors_from {
            _ if changed == 0 => SAME_AS_BASE.to_owned(),
            Some(skin) => format!("From {}", skin.name),
            None => count(changed, "color changed", "colors changed"),
        }
    }

    /// Gives each picker the color of its swatch, if it has another.
    pub(super) fn sync_swatches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.result_colors();
        for swatch in Swatch::all() {
            let wanted = swatch.value_in(&result);
            let state = self.swatches.state(swatch);
            let shown = state.read(cx).value();
            let is_shown = shown.map(rgb_of) == wanted && shown.is_none_or(|c| c.a >= 1.0);
            if is_shown {
                continue;
            }
            state.update(cx, |state, cx| match wanted {
                Some(rgb) => state.set_value(hsla_of(rgb), window, cx),
                None => state.clear_value(window, cx),
            });
        }
    }

    pub(super) fn copy_colors(&mut self, skin: Arc<Skin>, cx: &mut Context<Self>) {
        let is_base = self.base.as_ref().is_some_and(|base| base.dir == skin.dir);
        if is_base {
            self.forget_colors();
        } else {
            self.colors = ColorChoices::copy_of(&skin.colors);
            self.colors_from = Some(skin);
        }
        cx.notify();
    }

    pub(super) fn forget_colors(&mut self) {
        self.colors = ColorChoices::default();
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
                let mut combo = self.result_colors().combo_shown().to_vec();
                if let Some(color) = combo.get_mut(place) {
                    *color = rgb;
                    self.set_combo(combo, cx);
                }
            }
            Swatch::Single(color) => {
                if self.colors_of_mix().get(color) == Some(rgb) {
                    self.colors.keep(color);
                } else {
                    self.colors.set(color, Some(rgb));
                }
                self.colors_edited(cx);
            }
        }
    }

    fn set_combo(&mut self, combo: Vec<Rgb>, cx: &mut Context<Self>) {
        let is_of_mix = self.colors_of_mix().combo_shown() == combo;
        self.colors.combo = (!is_of_mix).then_some(combo);
        self.colors_edited(cx);
    }

    /// The new one is a color of osu!'s own, to tell it from the last.
    fn add_combo_color(&mut self, cx: &mut Context<Self>) {
        let mut combo = self.result_colors().combo_shown().to_vec();
        if combo.len() < MAX_COMBO {
            combo.push(DEFAULT_COMBO[combo.len() % DEFAULT_COMBO.len()]);
            self.set_combo(combo, cx);
        }
    }

    fn remove_combo_color(&mut self, place: usize, cx: &mut Context<Self>) {
        let mut combo = self.result_colors().combo_shown().to_vec();
        if combo.len() > 1 && place < combo.len() {
            combo.remove(place);
            self.set_combo(combo, cx);
        }
    }

    pub(super) fn render_all_colors_back(&self, cx: &mut Context<Self>) -> Option<Button> {
        let button = || {
            back_button("undo").on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.forget_colors();
                this.colors_edited(cx);
            }))
        };
        (self.colors.changed(&self.colors_of_mix()) > 0).then(button)
    }

    /// The rows under Colors.
    pub(super) fn render_colors(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mix = self.colors_of_mix();
        let result = self.colors.over(&mix);
        let mut rows = vec![self.render_combo_row(&mix, &result, cx)];
        rows.extend(Color::ALL.map(|color| self.render_color_row(color, &mix, &result, cx)));
        rows
    }

    fn render_combo_row(
        &self,
        mix: &Colors,
        result: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let changed = self.colors.is_combo_changed(mix);
        let is_default = result.combo.is_empty();
        let back = changed.then(|| {
            back_button("back-combo")
                .debug_selector(|| "back-Combo".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.colors.combo = None;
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
        let state = self.swatches.state(swatch).clone();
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
                if removes && !state.read(cx).is_open() {
                    cx.stop_propagation();
                    this.remove_combo_color(place, cx);
                }
            }))
    }

    fn render_swatch(&self, swatch: Swatch, is_default: bool, cx: &App) -> Div {
        let picker = ColorPicker::new(self.swatches.state(swatch))
            .small()
            // The library's own are one too many for their row.
            .featured_colors(featured_colors())
            .accessibility_label(swatch.label());
        div()
            .debug_selector(move || swatch.selector())
            .flex_shrink_0()
            // Or a black one would not be seen.
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .when(is_default, |el| el.opacity(0.5))
            .child(picker)
    }

    fn render_color_row(
        &self,
        color: Color,
        mix: &Colors,
        result: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let changed = self.colors.is_changed(color, mix);
        let is_default = result.get(color).is_none();
        let back = changed.then(|| {
            back_button(("back-color", color as usize))
                .debug_selector(move || format!("back-{}", color.key()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.colors.keep(color);
                    this.colors_edited(cx);
                }))
        });
        row_header(single_label(color), changed, is_default, cx)
            .flex_shrink_0()
            .pl(px(40.))
            .pr_3()
            // Before the swatch, so the swatches stay in one column.
            .children(back)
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
