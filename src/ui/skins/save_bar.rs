//! The save bar, always at the bottom: the name of a new skin, Random, Start
//! over, and one split button that saves as a new skin or into the base.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants, DropdownButton};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{Mode, SkinsView};
use crate::osu::skin::color::ColorChoices;
use crate::osu::skin::element::Group;
use crate::osu::skin::{Mix, Skin, Target};
use crate::ui::{clipped, count, icon, is_short_window, panel};

const NEW_SKIN_LABEL: &str = "Save as new skin";

/// Takes every group from a skin `pick` chooses, out of `skins.len()`, and
/// forgets the single elements chosen before.
pub(super) fn randomize(mix: &mut Mix, skins: &[Arc<Skin>], mut pick: impl FnMut(usize) -> usize) {
    if skins.is_empty() {
        return;
    }
    mix.clear_swaps();
    for group in Group::ALL {
        let skin = &skins[pick(skins.len()) % skins.len()];
        mix.choose(Target::Group(group), skin.clone());
    }
}

/// A number under `n`, different on every call.
fn random_below(n: usize) -> usize {
    // Every RandomState has keys of its own, so this is enough for dice.
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_usize(n);
    hasher.finish() as usize % n.max(1)
}

impl SkinsView {
    pub(super) fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.status = None;
        cx.notify();
    }

    fn randomize_parts(&mut self, cx: &mut Context<Self>) {
        let skins = self.store.read(cx).library.skins.clone();
        randomize(&mut self.mix, &skins, random_below);
        self.mix_changed(cx);
    }

    fn change_base_label(&self) -> String {
        match self.mix.base() {
            Some(base) => format!("Change {}", base.name),
            None => "Change the base skin".to_owned(),
        }
    }

    /// The split button's main half does what its menu chose.
    fn save_as_chosen(&mut self, cx: &mut Context<Self>) {
        match self.mode {
            Mode::NewSkin => self.create_new_skin(cx),
            Mode::ChangeSkin => self.save_into_base(cx),
        }
    }

    fn can_save_as_chosen(&self, has_name: bool, cx: &App) -> bool {
        match self.mode {
            Mode::NewSkin => !self.is_busy(cx) && self.mix.base().is_some() && has_name,
            Mode::ChangeSkin => self.can_save(cx),
        }
    }

    /// What the button will do.
    fn effect_hint(&self) -> Option<String> {
        let base = self.mix.base()?;
        Some(match self.mode {
            Mode::NewSkin => "Makes a new skin. Your skins aren't changed.".to_owned(),
            Mode::ChangeSkin => format!(
                "Changes are saved into {}. A backup is made first. You can undo.",
                base.name
            ),
        })
    }

    /// What is still missing, or what has been chosen so far.
    fn next_step_hint(&self, has_name: bool) -> Option<String> {
        if self.mix.base().is_none() {
            return Some("First, choose the base skin.".to_owned());
        }
        match self.mode {
            Mode::NewSkin if !has_name => Some("Give the new skin a name.".to_owned()),
            Mode::NewSkin => Some(match self.mix.changed_parts() {
                0 => "With no swaps, the new skin will be a copy of the base.".to_owned(),
                n => format!("Base with {}.", count(n, "part swapped", "parts swapped")),
            }),
            Mode::ChangeSkin => None,
        }
    }

    fn render_hints(&self, has_name: bool, short: bool, cx: &App) -> Div {
        let theme = cx.theme();
        // Beside the buttons while they leave it 240, else on a line of its
        // own; always on its own line in a short window.
        let basis = if short { relative(1.) } else { px(240.).into() };
        let hints = v_flex()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(basis)
            .min_w_0()
            .text_xs()
            .text_color(theme.muted_foreground);
        if let Some(status) = &self.status {
            let (name, color, text) = match status {
                Ok(text) => ("check", theme.primary, text),
                Err(text) => ("triangle-alert", theme.danger, text),
            };
            return hints.child(
                h_flex()
                    .gap_2()
                    .text_color(theme.foreground)
                    .child(icon(name).size_4().flex_shrink_0().text_color(color))
                    .child(clipped("save-status", text.clone()).flex_1()),
            );
        }
        let mut lines: Vec<_> = [self.next_step_hint(has_name), self.effect_hint()]
            .into_iter()
            .flatten()
            .collect();
        // A short window keeps one line.
        if short {
            lines.truncate(1);
        }
        hints.children(
            lines
                .into_iter()
                .enumerate()
                .map(|(ix, line)| clipped(("hint", ix), line)),
        )
    }

    fn render_reset_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("reset")
            .debug_selector(|| "reset".into())
            .ghost()
            .label("Start over")
            .disabled(self.nothing_to_start_over())
            .on_click(cx.listener(|this, _, _, cx| this.start_over(cx)))
    }

    /// Nothing is swapped, no color chosen, and the base is the skin in use.
    fn nothing_to_start_over(&self) -> bool {
        let has_no_choices =
            !self.mix.has_swaps() && *self.mix.color_choices() == ColorChoices::default();
        has_no_choices && self.is_base_in_use()
    }

    fn render_save_button(&self, has_name: bool, cx: &mut Context<Self>) -> DropdownButton {
        let label = match self.mode {
            Mode::NewSkin => NEW_SKIN_LABEL.to_owned(),
            Mode::ChangeSkin => self.change_base_label(),
        };
        let busy = self.is_busy(cx);
        let main = Button::new("save")
            .debug_selector(|| "save".into())
            .primary()
            .max_w(px(280.))
            .child(clipped("save-label", label))
            .loading(busy)
            .disabled(!self.can_save_as_chosen(has_name, cx))
            .on_click(cx.listener(|this, _, _, cx| this.save_as_chosen(cx)));
        let view = cx.entity();
        let (mode, change_label) = (self.mode, self.change_base_label());
        DropdownButton::new("save-split")
            .primary()
            .button(main)
            .menu_accessibility_label("Ways to save")
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                let new_skin = mode_item(&view, NEW_SKIN_LABEL.to_owned(), Mode::NewSkin, mode);
                let change = mode_item(&view, change_label.clone(), Mode::ChangeSkin, mode);
                menu.item(new_skin).item(change)
            })
    }

    pub(super) fn render_save_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let has_name = !self.name.read(cx).value().trim().is_empty();
        let short = is_short_window(window);
        let name = (self.mode == Mode::NewSkin).then(|| {
            div()
                .debug_selector(|| "new-skin-name".into())
                .w(px(260.))
                .flex_shrink(1.)
                .min_w(px(120.))
                .child(Input::new(&self.name))
        });
        let random = Button::new("random")
            .debug_selector(|| "random".into())
            .outline()
            .icon(icon("shuffle"))
            .accessibility_label("Random")
            .tooltip("Random: each part from any skin")
            .on_click(cx.listener(|this, _, _, cx| this.randomize_parts(cx)));
        let actions = h_flex()
            .flex_shrink(1.)
            .min_w_0()
            .justify_end()
            .gap_2()
            .children(name)
            .child(random)
            .child(self.render_reset_button(cx))
            .child(self.render_save_button(has_name, cx));
        panel(cx)
            .debug_selector(|| "save-bar".into())
            .flex_row()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .justify_end()
            .map(|el| {
                if short {
                    el.px_2().py(px(6.)).gap_1()
                } else {
                    el.px_3().py_2().gap_x_6().gap_y_2()
                }
            })
            .child(self.render_hints(has_name, short, cx))
            .child(actions)
    }
}

/// A way to save in the split button's menu, checked when it is the one set.
fn mode_item(view: &Entity<SkinsView>, label: String, mode: Mode, set: Mode) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::new(label)
        .checked(mode == set)
        .on_click(move |_, _, cx| view.update(cx, |this, cx| this.set_mode(mode, cx)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::randomize;
    use crate::osu::skin::element::Group;
    use crate::osu::skin::{self, Mix, Target};

    #[test]
    fn random_fills_every_part() {
        let root = tempfile::tempdir().unwrap();
        for name in ["a", "b", "c"] {
            let folder = root.path().join("Skins").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("cursor.png"), []).unwrap();
        }
        let skins: Vec<_> = skin::list(root.path())
            .unwrap()
            .into_iter()
            .map(Arc::new)
            .collect();
        let mut mix = Mix::new(Some(skins[0].clone()));

        randomize(&mut mix, &skins, |n| n - 1);

        for group in Group::ALL {
            let source = mix.source(Target::Group(group)).unwrap();
            assert_eq!(source.name, "c", "{group:?}");
        }
    }
}
