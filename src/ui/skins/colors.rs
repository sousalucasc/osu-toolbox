//! The color studio, shown instead of the strip: combo colors big, the other
//! colors two to a row, and the chosen one's picker.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{back_button, SkinsView};
use crate::osu::skin::color::{Color, ColorChoices, Colors, Rgb, DEFAULT_COMBO, MAX_COMBO};
use crate::osu::skin::color_space::format_hex;
use crate::osu::skin::Skin;
use crate::ui::color_picker::{ColorPicker, PickerEvent};
use crate::ui::{clipped, count, hsla_of, icon, panel};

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

/// The picker the swatches share, and which swatch it shows.
pub(super) struct Swatches {
    pub picker: Entity<ColorPicker>,
    pub chosen: Swatch,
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
            this.set_color(this.swatches.chosen, *rgb, cx);
        };
        let subscription = cx.subscribe(&picker, picked);
        Self {
            picker,
            chosen: Swatch::Combo(0),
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

/// The big square of a combo color.
const COMBO_SWATCH_SIZE: f32 = 48.0;
/// The square of a single color in the list.
const SINGLE_SWATCH_SIZE: f32 = 16.0;

impl SkinsView {
    pub(super) fn colors_value(&self) -> String {
        let changed = self.mix.count_changed_colors();
        if changed == 0 {
            return self.base_value();
        }
        match &self.colors_from {
            Some(skin) => format!("From {}", skin.name),
            None => count(changed, "color changed", "colors changed"),
        }
    }

    /// Shows this swatch in the picker.
    pub(super) fn choose_swatch(
        &mut self,
        swatch: Swatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let colors = self.mix.colors();
        let color = swatch.value_in(colors);
        let from_skin = ("From this skin".into(), colors_in_use(colors));
        self.swatches.chosen = swatch;
        self.swatches.picker.update(cx, |picker, cx| {
            picker.show(color, Some(from_skin), window, cx)
        });
        cx.notify();
    }

    /// Keeps the picker on its swatch's color when something else changes
    /// it, such as a reload of the skins.
    pub(super) fn sync_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A copy or a new base can leave fewer combo colors than the place
        // that was chosen: the last one takes its place.
        if let Swatch::Combo(place) = self.swatches.chosen {
            let combo_len = self.mix.colors().combo_shown().len();
            if place >= combo_len && combo_len > 0 {
                self.choose_swatch(Swatch::Combo(combo_len - 1), window, cx);
                return;
            }
        }
        let color = self.swatches.chosen.value_in(self.mix.colors());
        if let Some(color) = color {
            self.swatches
                .picker
                .update(cx, |picker, cx| picker.sync(color, window, cx));
        }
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
        self.mix_changed(cx);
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
        // The base's own combo is no choice at all.
        let is_of_mix = self.mix.colors_before_choices().combo_shown() == combo;
        let choice = if is_of_mix { None } else { Some(combo) };
        self.mix.edit_colors(|chosen| chosen.combo = choice);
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

    /// A chosen combo color that goes leaves the one before it chosen.
    fn remove_combo_color(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut combo = self.mix.colors().combo_shown().to_vec();
        if combo.len() <= 1 || place >= combo.len() {
            return;
        }
        combo.remove(place);
        let left = combo.len();
        self.set_combo(combo, cx);
        if let Swatch::Combo(chosen) = self.swatches.chosen {
            if chosen >= place {
                let still_there = chosen.saturating_sub(1).min(left - 1);
                self.choose_swatch(Swatch::Combo(still_there), window, cx);
            }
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
            back_button("back-to-base").on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.clear_chosen_colors();
                this.colors_edited(cx);
            }))
        };
        (self.mix.count_changed_colors() > 0).then(button)
    }

    /// The swatches beside the picker of the chosen one.
    pub(super) fn render_color_studio(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let lists = v_flex()
            .flex_1()
            .min_w(px(260.))
            .max_w(px(340.))
            .gap_2()
            .child(self.render_combo_colors(cx))
            .child(self.render_single_colors(cx))
            .child(self.render_copy_colors(cx));
        panel(cx)
            .id("color-studio")
            .size_full()
            .overflow_y_scroll()
            .flex_row()
            .flex_wrap()
            .content_start()
            .p_3()
            .gap_x_6()
            .gap_y_4()
            .child(lists)
            .child(self.render_chosen_picker(cx))
    }

    fn render_combo_colors(&self, cx: &mut Context<Self>) -> Div {
        let mix = self.mix.colors_before_choices();
        let result = self.mix.colors();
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
                .icon(icon("plus"))
                .accessibility_label("Add a combo color")
                .tooltip("Add a combo color")
                .on_click(cx.listener(|this, _, _, cx| this.add_combo_color(cx)))
        });
        let theme = cx.theme();
        let title = h_flex()
            .h(px(24.))
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(changed, |el| el.text_color(theme.primary))
                    .child("Combo colors"),
            )
            .when(is_default, |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("osu! default"),
                )
            })
            .children(back);
        v_flex().gap_2().child(title).child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .children(swatches)
                .children(add),
        )
    }

    fn render_combo_swatch(
        &self,
        place: usize,
        is_default: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let swatch = Swatch::Combo(place);
        self.render_swatch(swatch, COMBO_SWATCH_SIZE, cx)
            .when(is_default, |el| el.opacity(0.5))
            // Right-click, or Delete on the focused swatch.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| this.remove_combo_color(place, window, cx)),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "delete" | "backspace") {
                    cx.stop_propagation();
                    this.remove_combo_color(place, window, cx);
                }
            }))
    }

    /// A square that shows its swatch in the picker when pressed.
    fn render_swatch(&self, swatch: Swatch, size: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let ring = theme.ring;
        let chosen = self.swatches.chosen == swatch;
        let color = swatch.value_in(self.mix.colors());
        let hex = color.map(|rgb| SharedString::from(format_hex(rgb)));
        div()
            .id(("swatch", swatch.index()))
            .debug_selector(move || swatch.selector())
            .flex_shrink_0()
            .size(px(size))
            .rounded(theme.radius)
            .border_2()
            // Or a black one would not be seen.
            .border_color(if chosen {
                theme.foreground
            } else {
                theme.border
            })
            .when(chosen, |el| el.shadow(vec![ring_shadow(theme.primary)]))
            .track_focus(self.swatches.focus_of(swatch))
            .role(Role::Button)
            .aria_label(swatch.label())
            .aria_selected(chosen)
            .cursor_pointer()
            .focus_visible(move |style| style.border_color(ring))
            .when_some(color, |el, rgb| el.bg(hsla_of(rgb)))
            .when_some(hex, |el, hex| {
                el.tooltip(move |window, cx| Tooltip::new(hex.clone()).build(window, cx))
            })
            .on_click(
                cx.listener(move |this, _, window, cx| this.choose_swatch(swatch, window, cx)),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.choose_swatch(swatch, window, cx);
                }
            }))
    }

    /// Every color that isn't a combo color, two to a row.
    fn render_single_colors(&self, cx: &mut Context<Self>) -> Div {
        let rows: Vec<_> = Color::ALL
            .iter()
            .map(|&color| self.render_single_color(color, cx))
            .collect();
        div()
            .grid()
            .grid_cols(2)
            .mt_2()
            .gap_x_1()
            .gap_y(px(2.))
            .children(rows)
    }

    fn render_single_color(&self, color: Color, cx: &mut Context<Self>) -> Stateful<Div> {
        let swatch = Swatch::Single(color);
        let changed = self
            .mix
            .color_choices()
            .is_changed(color, self.mix.colors_before_choices());
        let is_default = self.mix.colors().get(color).is_none();
        let chosen = self.swatches.chosen == swatch;
        let label = single_label(color);
        let square = self
            .render_swatch(swatch, SINGLE_SWATCH_SIZE, cx)
            .border_1()
            .rounded(px(4.))
            .shadow(Vec::new())
            .when(is_default, |el| el.opacity(0.5));
        let theme = cx.theme();
        h_flex()
            .id(("single-color", color as usize))
            .debug_selector(move || format!("color-{}", color.key()))
            .h(px(28.))
            .min_w_0()
            .px_1()
            .gap_2()
            .rounded(theme.radius)
            .cursor_pointer()
            .when(chosen, |el| el.bg(theme.list_active))
            .when(!chosen, |el| el.hover(|s| s.bg(theme.list_hover)))
            .child(square)
            .child(
                clipped(label, label)
                    .flex_1()
                    .text_xs()
                    .when(changed, |el| el.text_color(theme.primary)),
            )
            .on_click(
                cx.listener(move |this, _, window, cx| this.choose_swatch(swatch, window, cx)),
            )
    }

    fn render_copy_colors(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        div().child(
            Button::new("copy-colors")
                .debug_selector(|| "copy-colors".into())
                .outline()
                .small()
                .label("Copy all colors from…")
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, cx| {
                    let skins = view.read(cx).store.read(cx).library.skins.clone();
                    let menu = menu.scrollable(true).max_h(px(360.));
                    skins.into_iter().fold(menu, |menu, skin| {
                        let view = view.clone();
                        let name = skin.name.clone();
                        menu.item(PopupMenuItem::new(name).on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| this.pick(skin.clone(), cx))
                        }))
                    })
                }),
        )
    }

    /// The picker under the name of its swatch, with a way back to the
    /// base's color when it was changed.
    fn render_chosen_picker(&self, cx: &mut Context<Self>) -> Div {
        let swatch = self.swatches.chosen;
        let reset = self.is_swatch_changed(swatch).then(|| {
            back_button("picker-reset")
                .debug_selector(|| "picker-reset".into())
                .xsmall()
                .on_click(cx.listener(move |this, _, _, cx| this.reset_swatch(swatch, cx)))
        });
        let header = h_flex()
            .h(px(24.))
            .justify_between()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(swatch.label()),
            )
            .children(reset);
        v_flex()
            .debug_selector(|| "picker-panel".into())
            .flex_shrink_0()
            .gap_2()
            .child(header)
            .child(self.swatches.picker.clone())
    }
}

/// The ring around the chosen swatch, outside its border.
fn ring_shadow(color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }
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
