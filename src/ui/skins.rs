//! Skins: choose a base, swap parts for those of other skins, and either
//! create the mix as a new skin or save it into the base.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

mod colors;

use colors::Swatches;

use super::skin_preview::SkinPreview;
use super::split::{self, SidePanel};
use super::{clipped, count, empty, icon, panel, panel_header, tab_stop};
use crate::osu::install;
use crate::osu::skin::color::{ColorChoices, Colors};
use crate::osu::skin::element::{ElementId, Font, Group};
use crate::osu::skin::mix::create_skin;
use crate::osu::skin::{Mix, Skin, Target};
use crate::preview::assets::{Options, Sources};
use crate::preview::sounds::effect_volume;
use crate::store::{Store, StoreEvent};

/// What the chosen parts end up in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// A new skin made from the base.
    NewSkin,
    /// The base itself, which is changed.
    ChangeSkin,
}

/// What is being chosen in the list of skins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Base,
    /// A group or an element.
    Part(Target),
    /// All the colors at once.
    Colors,
}

const SAME_AS_BASE: &str = "Same as base";

fn group_label(group: Group) -> (&'static str, &'static str) {
    match group {
        Group::Cursor => ("Cursor", "mouse-pointer-2"),
        Group::HitCircles => ("Hit circles", "circle-dot"),
        Group::SliderEnds => ("Slider ends", "circle-arrow-left"),
        Group::Sliders => ("Sliders", "spline"),
        Group::Spinner => ("Spinner", "loader-circle"),
        Group::Judgements => ("Judgements (300, 100)", "sparkles"),
        Group::Score => ("Score", "hash"),
        Group::Health => ("Health", "heart-pulse"),
        Group::Countdown => ("Countdown and pass/fail", "timer"),
        Group::InputOverlay => ("Input overlay", "keyboard"),
        Group::Menus => ("Menus and song select", "menu"),
        Group::Ranking => ("Ranking screen", "trophy"),
        Group::Sounds => ("Sounds", "volume-2"),
    }
}

fn slot_label(slot: Slot, mode: Mode) -> (&'static str, &'static str) {
    match slot {
        Slot::Base if mode == Mode::ChangeSkin => ("Skin to change", "layers"),
        Slot::Base => ("Base skin", "layers"),
        Slot::Part(Target::Group(group)) => group_label(group),
        Slot::Part(Target::Element(id)) => (id.element().label, group_label(id.element().group).1),
        Slot::Colors => ("Colors", "palette"),
    }
}

fn is_sound(target: Target) -> bool {
    let group = match target {
        Target::Group(group) => group,
        Target::Element(id) => id.element().group,
    };
    group == Group::Sounds
}

/// The row that holds the screen.
const SPLIT: split::RowSpec = split::RowSpec {
    id: "skins",
    left: Some((SidePanel::SkinMix, "Mix")),
    main: split::MainPart {
        name: "Skins",
        min_width: 360.0,
    },
    right: Some((SidePanel::SkinResult, "Result")),
};

pub struct SkinsView {
    store: Entity<Store>,
    name: Entity<InputState>,
    preview: Entity<SkinPreview>,
    options: Option<Options>,
    /// How loud osu! plays effects.
    volume: f32,
    mode: Mode,
    /// The skin the player uses in osu!, as of the last load.
    in_use: Option<Arc<Skin>>,
    mix: Mix,
    slot: Slot,
    /// Groups that show their elements.
    open: HashSet<Group>,
    group_focus: [FocusHandle; Group::ALL.len()],
    /// The skin all the colors were copied from, until one is changed.
    colors_from: Option<Arc<Skin>>,
    swatches: Swatches,
    colors_open: bool,
    colors_focus: FocusHandle,
    /// A new skin is being created. Saving into one is the store's to say.
    creating: bool,
    list_focus: FocusHandle,
    status: Option<Result<String, String>>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl SkinsView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("New skin name"));
        let subscriptions = vec![
            cx.subscribe(&store, |this: &mut Self, _, event, cx| match event {
                StoreEvent::Loaded => this.keep_existing(cx),
                StoreEvent::SkinSaved(result) => this.show_saved(result, cx),
                StoreEvent::CollectionsChanged | StoreEvent::Train(_) => {}
            }),
            cx.subscribe(&name, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.status = None;
                    cx.notify();
                }
            }),
        ];
        Self {
            store,
            name,
            preview: cx.new(SkinPreview::new),
            volume: 1.0,
            options: None,
            mode: Mode::NewSkin,
            in_use: None,
            mix: Mix::default(),
            slot: Slot::Base,
            colors_from: None,
            swatches: Swatches::new(window, cx),
            colors_open: false,
            colors_focus: cx.focus_handle().tab_stop(true),
            open: HashSet::new(),
            group_focus: Group::ALL.map(|_| cx.focus_handle().tab_stop(true)),
            creating: false,
            list_focus: cx.focus_handle().tab_stop(true),
            status: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// After a reload, switches to the new versions of the skins and forgets the
    /// ones that were deleted.
    fn keep_existing(&mut self, cx: &mut Context<Self>) {
        let skins = &self.store.read(cx).library.skins;
        let find = |old: &Arc<Skin>| skins.iter().find(|s| s.dir == old.dir).cloned();
        self.mix = self.mix.with_skins_from(skins);
        self.colors_from = self.colors_from.as_ref().and_then(find);
        if let Some(dir) = self.store.read(cx).library.osu_dir.clone() {
            self.options = Some(Options::read(&dir));
            self.volume = effect_volume(&dir);
        }
        self.in_use = self.read_skin_in_use(cx);
        if let (None, Some(in_use)) = (self.mix.base(), &self.in_use) {
            self.mix.set_base(in_use.clone());
        }
        self.scroll_to_choice(cx);
        cx.notify();
    }

    /// Brings the skin chosen for the open part into view.
    fn scroll_to_choice(&self, cx: &App) {
        let Some(chosen) = self.source(self.slot) else {
            return;
        };
        let skins = &self.store.read(cx).library.skins;
        if let Some(ix) = skins.iter().position(|s| s.dir == chosen.dir) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }

    /// Reads the osu! settings from disk, so not to be called while drawing.
    fn read_skin_in_use(&self, cx: &App) -> Option<Arc<Skin>> {
        let library = &self.store.read(cx).library;
        let name = install::option(library.osu_dir.as_ref()?, "Skin")?;
        library.skins.iter().find(|s| s.name == name).cloned()
    }

    fn is_base_in_use(&self) -> bool {
        fn dir(skin: Option<&Arc<Skin>>) -> Option<&PathBuf> {
            skin.map(|s| &s.dir)
        }
        dir(self.mix.base()) == dir(self.in_use.as_ref())
    }

    /// Keeps the preview playing what is chosen.
    fn update_preview(&self, cx: &mut Context<Self>) {
        let (Some(sources), Some(options)) = (Sources::of(&self.mix), self.options) else {
            return;
        };
        self.preview.update(cx, |preview, cx| {
            preview.show(sources, self.mix.colors(), options, self.volume, cx);
        });
    }

    /// Another section is about to open.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.close_any_picker(cx);
        self.preview.update(cx, |preview, cx| preview.leave(cx));
    }

    /// The skin each part of the result comes from.
    fn source(&self, slot: Slot) -> Option<&Arc<Skin>> {
        match slot {
            Slot::Base => self.mix.base(),
            Slot::Part(target) => self.mix.source(target),
            Slot::Colors if *self.mix.color_choices() == ColorChoices::default() => self.mix.base(),
            Slot::Colors => self.colors_from.as_ref(),
        }
    }

    /// Whether the row of the slot has something that is not the base's.
    fn differs_from_base(&self, slot: Slot) -> bool {
        match slot {
            Slot::Base => false,
            Slot::Part(target) => self.mix.differs(target),
            Slot::Colors => self.mix.count_changed_colors() > 0,
        }
    }

    /// What the row of the slot says it has.
    fn row_value(&self, slot: Slot) -> String {
        match slot {
            Slot::Base => match self.mix.base() {
                Some(base) => base.name.clone(),
                None => "Choose from the list".to_owned(),
            },
            Slot::Part(target) => self.part_value(target),
            Slot::Colors => self.colors_value(),
        }
    }

    fn part_value(&self, target: Target) -> String {
        let own = self.mix.other_than_base(target).map(|skin| &*skin.name);
        let apart = match target {
            Target::Group(group) => self.mix.elements_from_elsewhere(group),
            Target::Element(_) => 0,
        };
        if apart == 0 {
            return own.unwrap_or(SAME_AS_BASE).to_owned();
        }
        let apart = count(apart, "element changed", "elements changed");
        match own {
            Some(name) => format!("{name}, {apart}"),
            None => apart,
        }
    }

    fn back_to_base(&mut self, target: Target, cx: &mut Context<Self>) {
        self.mix.back_to_base(target);
        self.status = None;
        cx.notify();
    }

    fn pick(&mut self, skin: Arc<Skin>, cx: &mut Context<Self>) {
        if matches!(self.slot, Slot::Part(target) if is_sound(target)) {
            self.preview.update(cx, |preview, _| preview.try_sound());
        }
        self.status = None;
        match self.slot {
            Slot::Base => self.mix.set_base(skin),
            Slot::Part(target) => self.mix.choose(target, skin),
            Slot::Colors => self.copy_colors(skin),
        }
        cx.notify();
    }

    /// Whether the rows under a group, or under Colors, are showing.
    fn is_open(&self, slot: Slot) -> bool {
        match slot {
            Slot::Part(Target::Group(group)) => self.open.contains(&group),
            Slot::Colors => self.colors_open,
            _ => false,
        }
    }

    fn set_open(&mut self, slot: Slot, open: bool, cx: &mut Context<Self>) {
        match slot {
            Slot::Part(Target::Group(group)) => self.set_group_open(group, open),
            Slot::Colors => self.colors_open = open,
            _ => return,
        }
        cx.notify();
    }

    fn set_group_open(&mut self, group: Group, open: bool) {
        if open {
            self.open.insert(group);
            return;
        }
        self.open.remove(&group);
        // The chosen row is about to go.
        if let Slot::Part(Target::Element(id)) = self.slot {
            if id.element().group == group {
                self.slot = Slot::Part(Target::Group(group));
            }
        }
    }

    /// Up and Down pick the skin above or below for the open part.
    fn list_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let step = match event.keystroke.key.as_str() {
            "up" => -1,
            "down" => 1,
            _ => return,
        };
        cx.stop_propagation();
        self.step_skin(step, cx);
    }

    /// Picks the skin `step` rows away, stopping at both ends. With none picked
    /// yet, it starts at the first.
    fn step_skin(&mut self, step: isize, cx: &mut Context<Self>) {
        let skins = &self.store.read(cx).library.skins;
        let picked = self
            .source(self.slot)
            .and_then(|picked| skins.iter().position(|s| s.dir == picked.dir));
        let last = skins.len().saturating_sub(1);
        let ix = picked.map_or(0, |ix| ix.saturating_add_signed(step).min(last));
        let Some(skin) = skins.get(ix).cloned() else {
            return;
        };
        self.pick(skin, cx);
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
    }

    /// A skin is being created, saved or put back.
    fn is_busy(&self, cx: &App) -> bool {
        self.creating || self.store.read(cx).is_writing_skin()
    }

    fn can_save(&self, cx: &App) -> bool {
        !self.is_busy(cx) && self.mix.changed_parts() > 0
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        self.status = None;
        let mix = self.mix.clone();
        self.store.update(cx, |store, cx| store.save_skin(mix, cx));
        cx.notify();
    }

    fn show_saved(&mut self, result: &Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                self.mix.clear_swaps();
                self.clear_chosen_colors();
                self.status = None;
            }
            Err(reason) => self.status = Some(Err(reason.clone())),
        }
        cx.notify();
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let Some(dir) = library.osu_dir.clone() else {
            return;
        };
        if self.mix.base().is_none() || self.is_busy(cx) {
            return;
        }
        let name = self.name.read(cx).value().trim().to_owned();
        let mix = self.mix.clone();
        self.creating = true;
        self.status = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let label = name.clone();
            let result = cx
                .background_spawn(async move { create_skin(&dir, &name, &mix) })
                .await;
            this.update(cx, |this, cx| {
                this.creating = false;
                this.status = Some(match result {
                    Ok(_) => {
                        this.store
                            .update(cx, |store, cx| store.reload_same_folder(cx));
                        Ok(format!(
                            "Created \"{label}\". Select it in the osu! options."
                        ))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        Err("A skin with that name already exists. Choose another name.".to_owned())
                    }
                    Err(e) => Err(format!("Could not create the skin: {e}")),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_mode_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let option = |id: &'static str, label: &'static str, mode: Mode| {
            Button::new(id)
                .debug_selector(move || id.into())
                .flex_1()
                .small()
                .label(label)
                .selected(self.mode == mode)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.mode = mode;
                    this.status = None;
                    cx.notify();
                }))
        };
        div().flex_shrink_0().px_3().pb_2().child(
            ButtonGroup::new("skin-mode")
                .w_full()
                .outline()
                .child(option("mode-new", "New skin", Mode::NewSkin))
                .child(option("mode-change", "Change a skin", Mode::ChangeSkin)),
        )
    }

    /// The base, every group and, under an open one, its elements. The colors
    /// come last.
    fn render_slots(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.render_slot(Slot::Base, cx).into_any_element()];
        for group in Group::ALL {
            let slot = Slot::Part(Target::Group(group));
            rows.push(self.render_slot(slot, cx).into_any_element());
            if self.is_open(slot) {
                let elements = group.elements();
                rows.extend(elements.map(|id| self.render_element(id, cx).into_any_element()));
            }
        }
        rows.push(self.render_slot(Slot::Colors, cx).into_any_element());
        if self.is_open(Slot::Colors) {
            rows.extend(self.render_colors(cx));
        }
        rows
    }

    /// What a row of the base or a group and one of an element share.
    fn row(&self, row: Stateful<Div>, slot: Slot, cx: &mut Context<Self>) -> Stateful<Div> {
        let (label, _) = slot_label(slot, self.mode);
        let active = self.slot == slot;
        let value = self.row_value(slot);
        let theme = cx.theme();
        tab_stop(row, cx)
            .role(Role::Button)
            .aria_label(format!("{label}: {value}"))
            .aria_selected(active)
            .flex()
            .flex_shrink_0()
            .items_center()
            .px_3()
            .gap_3()
            .rounded(theme.radius)
            .cursor_pointer()
            .when(active, |el| el.bg(theme.list_active))
            .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.slot = slot;
                this.scroll_to_choice(cx);
                split::show(&SPLIT, split::Part::Main, cx);
                cx.notify();
            }))
    }

    fn render_back_to_base(&self, target: Target, cx: &mut Context<Self>) -> Option<Button> {
        let button = || {
            back_button("undo").on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.back_to_base(target, cx);
            }))
        };
        self.mix.differs(target).then(button)
    }

    fn render_chevron(&self, slot: Slot, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.is_open(slot);
        let (label, _) = slot_label(slot, self.mode);
        let (icon_name, action) = if open {
            ("chevron-down", "Hide elements")
        } else {
            ("chevron-right", "Show elements")
        };
        Button::new("open")
            .debug_selector(move || format!("open-{label}"))
            .ghost()
            .small()
            // Right and Left on the row do the same, without 14 more stops.
            .tab_stop(false)
            .icon(icon(icon_name))
            .accessibility_label(format!("{action} of {label}"))
            .tooltip(action)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.set_open(slot, !open, cx);
            }))
    }

    /// The focus of a row that opens.
    fn opening_focus(&self, slot: Slot) -> Option<&FocusHandle> {
        match slot {
            Slot::Part(Target::Group(group)) => Some(&self.group_focus[group as usize]),
            Slot::Colors => Some(&self.colors_focus),
            _ => None,
        }
    }

    fn render_slot(&self, slot: Slot, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, icon_name) = slot_label(slot, self.mode);
        let value = self.row_value(slot);
        let value_color = value_color(self.differs_from_base(slot), cx);
        let theme = cx.theme();
        let icon_color = if self.slot == slot {
            theme.primary
        } else {
            theme.muted_foreground
        };
        let mut row = div()
            .id(label)
            .debug_selector(move || format!("slot-{label}"));
        let mut chevron = None;
        if let Some(focus) = self.opening_focus(slot) {
            row = row.track_focus(focus).on_key_down(cx.listener(
                move |this, event: &KeyDownEvent, _, cx| {
                    match event.keystroke.key.as_str() {
                        "right" => this.set_open(slot, true, cx),
                        "left" => this.set_open(slot, false, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                },
            ));
            chevron = Some(self.render_chevron(slot, cx));
        }
        let back_to_base = match slot {
            Slot::Base => None,
            Slot::Part(target) => self.render_back_to_base(target, cx),
            Slot::Colors => self.render_all_colors_back(cx),
        };
        self.row(row, slot, cx)
            .h(px(52.))
            .child(
                icon(icon_name)
                    .size_4()
                    .flex_shrink_0()
                    .text_color(icon_color),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(clipped((label, 0usize), label))
                    .child(
                        clipped((label, 1usize), value)
                            .text_xs()
                            .text_color(value_color),
                    ),
            )
            .children(back_to_base)
            .children(chevron)
    }

    fn render_element(&self, id: ElementId, cx: &mut Context<Self>) -> impl IntoElement {
        let slot = Slot::Part(Target::Element(id));
        let label = id.element().label;
        let group = group_label(id.element().group).0;
        let value = self.row_value(slot);
        let value_color = value_color(self.differs_from_base(slot), cx);
        let back_to_base = self.render_back_to_base(Target::Element(id), cx);
        let row = div()
            .id(("element", id.index()))
            .debug_selector(move || format!("element-{group}-{label}"));
        self.row(row, slot, cx)
            .h(px(36.))
            // Under the label of the group.
            .pl(px(40.))
            .child(
                clipped(("element-label", id.index()), label)
                    .flex_1()
                    // The name of a skin gives way before that of the element.
                    .min_w(px(88.)),
            )
            .child(
                clipped(("element-value", id.index()), value)
                    .min_w_0()
                    .max_w(relative(0.45))
                    .text_xs()
                    .text_color(value_color),
            )
            .children(back_to_base)
    }

    fn render_skin(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.store.read(cx).library.skins[ix].clone();
        let active = self.source(self.slot).is_some_and(|s| s.dir == skin.dir);
        let slot = self.slot;
        let theme = cx.theme();
        let detail = skin_detail(&skin, slot);
        div()
            .w_full()
            .px_2()
            .pb(px(2.))
            .child(
                h_flex()
                    .id(ix)
                    .role(Role::ListBoxOption)
                    .aria_label(match &detail {
                        Some(detail) => format!("{}, {detail}", skin.name),
                        None => skin.name.clone(),
                    })
                    .aria_selected(active)
                    // What a screen reader follows as the arrows move.
                    .when(active, |el| el.aria_active_descendant())
                    .h(px(64.))
                    .px_3()
                    .gap_4()
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .when(active, |el| el.bg(theme.list_active))
                    .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
                    .child(
                        v_flex()
                            .debug_selector(move || format!("skin-name-{ix}"))
                            .flex_1()
                            // The thumbnails give way before the name does.
                            .min_w(px(120.))
                            .child(clipped(("skin", ix), skin.name.clone()))
                            .children(detail.map(|detail| {
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(detail)
                            })),
                    )
                    .child(thumbnails(&skin, slot))
                    .child(div().w_4().when(active, |el| {
                        el.child(icon("check").size_4().text_color(theme.primary))
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(skin.clone(), cx))),
            )
            .into_any_element()
    }

    /// The skin in action, and the numbers of the score.
    fn render_preview(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .gap_3()
            .map(|el| match self.mix.base() {
                Some(_) => el.child(div().flex_shrink_0().child(self.preview.clone())),
                None => el.child(
                    h_flex()
                        .h(px(300.))
                        .justify_center()
                        .text_color(theme.muted_foreground)
                        .child(match self.mode {
                            Mode::NewSkin => "Choose a base skin to see it in action",
                            Mode::ChangeSkin => "Choose a skin to see it in action",
                        }),
                ),
            })
            .child(
                h_flex()
                    .h(px(28.))
                    .justify_center()
                    .overflow_hidden()
                    .children(
                        self.mix
                            .source(Target::Element(ElementId::of_font(Font::Score)))
                            .into_iter()
                            .flat_map(|s| (0..=9).filter_map(|digit| s.score_number(digit)))
                            .map(|path| picture(path, 26.)),
                    ),
            )
    }

    /// What the button under the preview will do.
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
        match (self.mode, self.mix.base()) {
            (Mode::NewSkin, None) => Some("First, choose the base skin from the list.".to_owned()),
            (Mode::ChangeSkin, None) => {
                Some("First, choose the skin to change from the list.".to_owned())
            }
            (Mode::NewSkin, Some(_)) if !has_name => Some("Give the new skin a name.".to_owned()),
            (Mode::NewSkin, Some(_)) => Some(match self.mix.changed_parts() {
                0 => "With no swaps, the new skin will be a copy of the base.".to_owned(),
                n => format!("Base with {}.", count(n, "part swapped", "parts swapped")),
            }),
            (Mode::ChangeSkin, Some(_)) => None,
        }
    }

    fn render_new_skin_controls(&self, has_name: bool, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_2()
            .child(
                div()
                    .debug_selector(|| "new-skin-name".into())
                    .flex_1()
                    .child(Input::new(&self.name)),
            )
            .child(
                Button::new("create")
                    .debug_selector(|| "create-skin".into())
                    .primary()
                    .label("Create skin")
                    .loading(self.creating)
                    .disabled(self.is_busy(cx) || self.mix.base().is_none() || !has_name)
                    .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
            )
    }

    fn render_change_controls(&self, cx: &mut Context<Self>) -> Div {
        h_flex().justify_end().child(
            Button::new("save")
                .debug_selector(|| "save-changes".into())
                .primary()
                .label("Save changes")
                .loading(self.store.read(cx).is_writing_skin())
                .disabled(!self.can_save(cx))
                .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
        )
    }

    fn render_result(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_name = !self.name.read(cx).value().trim().is_empty();
        let hints = match self.status {
            Some(_) => Vec::new(),
            None => [self.next_step_hint(has_name), self.effect_hint()]
                .into_iter()
                .flatten()
                .collect(),
        };
        let controls = match self.mode {
            Mode::NewSkin => self.render_new_skin_controls(has_name, cx),
            Mode::ChangeSkin => self.render_change_controls(cx),
        };
        let preview = self.render_preview(cx).into_any_element();
        let theme = cx.theme();
        panel(cx)
            .id("result")
            .overflow_y_scroll()
            .size_full()
            .p_4()
            .gap_4()
            .child(preview)
            .child(controls)
            .children(hints.into_iter().map(|hint| {
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(hint)
            }))
            .children(self.status.as_ref().map(|status| {
                let (name, color, text) = match status {
                    Ok(text) => ("check", theme.primary, text),
                    Err(text) => ("triangle-alert", theme.danger, text),
                };
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(icon(name).size_4().flex_shrink_0().text_color(color))
                    .child(div().flex_1().min_w_0().child(text.clone()))
            }))
    }
}

fn back_button(id: impl Into<gpui_kit::ElementId>) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(icon("rotate-ccw"))
        .accessibility_label("Back to base")
        .tooltip("Back to base")
}

/// What the list says a skin has of the part being chosen.
fn skin_detail(skin: &Skin, slot: Slot) -> Option<String> {
    const USES_DEFAULT: &str = "Uses the osu! default";
    match slot {
        Slot::Base => None,
        Slot::Part(part) => Some(match skin.count(part) {
            0 => USES_DEFAULT.to_owned(),
            n => count(n, "file", "files"),
        }),
        Slot::Colors if skin.colors == Colors::default() => Some(USES_DEFAULT.to_owned()),
        Slot::Colors => Some("Own colors".to_owned()),
    }
}

/// Stands out what is not the base's.
fn value_color(differs: bool, cx: &App) -> Hsla {
    if differs {
        cx.theme().primary
    } else {
        cx.theme().muted_foreground
    }
}

fn picture(path: PathBuf, size: f32) -> Img {
    img(path)
        .size(px(size))
        .flex_shrink_0()
        .object_fit(ObjectFit::Contain)
}

/// Samples of the part being chosen. Without room, the last ones are cut off.
fn thumbnails(skin: &Skin, slot: Slot) -> Div {
    let first = |names: &[&str]| names.iter().find_map(|name| skin.image(name));
    let pictures: Vec<Option<PathBuf>> = match slot {
        Slot::Colors => return colors::skin_swatches(&skin.colors),
        Slot::Base => vec![
            first(&["hitcircleoverlay", "hitcircle"]),
            skin.circle_number(1),
            first(&["cursor"]),
        ],
        Slot::Part(Target::Group(group)) => return group_thumbnails(skin, group),
        Slot::Part(Target::Element(id)) => vec![skin.picture(id)],
    };
    picture_row(pictures)
}

fn group_thumbnails(skin: &Skin, group: Group) -> Div {
    let first = |names: &[&str]| names.iter().find_map(|name| skin.image(name));
    let each = |names: &[&str]| names.iter().map(|name| first(&[name])).collect();
    let pictures: Vec<Option<PathBuf>> = match group {
        Group::Cursor => each(&["cursortrail", "cursor"]),
        Group::HitCircles => vec![
            first(&["approachcircle"]),
            first(&["hitcircle"]),
            first(&["hitcircleoverlay"]),
            skin.circle_number(1),
        ],
        Group::SliderEnds => each(&["sliderstartcircle", "sliderendcircle", "reversearrow"]),
        Group::Sliders => vec![
            first(&["sliderb0", "sliderb"]),
            first(&["sliderfollowcircle"]),
        ],
        Group::Spinner => each(&["spinner-circle", "spinner-approachcircle", "spinner-clear"]),
        Group::Judgements => vec![
            first(&["hit300", "hit300-0"]),
            first(&["hit100", "hit100-0"]),
            first(&["hit50", "hit50-0"]),
            first(&["hit0", "hit0-0"]),
        ],
        Group::Score => (0..5).map(|digit| skin.score_number(digit)).collect(),
        Group::Health => vec![first(&["scorebar-colour", "scorebar-colour-0"])],
        Group::Countdown => each(&["count3", "count2", "count1", "go"]),
        Group::InputOverlay => each(&["inputoverlay-key"]),
        Group::Menus => each(&["menu-back", "selection-mode", "star"]),
        Group::Ranking => each(&["ranking-x", "ranking-s", "ranking-a"]),
        Group::Sounds => Vec::new(),
    };
    picture_row(pictures)
}

fn picture_row(pictures: Vec<Option<PathBuf>>) -> Div {
    h_flex().gap_2().min_w_0().overflow_hidden().children(
        pictures
            .into_iter()
            .flatten()
            .map(|path| picture(path, 38.)),
    )
}

impl SkinsView {
    fn render_reset_button(&self, cx: &mut Context<Self>) -> Button {
        let has_no_choices =
            !self.mix.has_swaps() && *self.mix.color_choices() == ColorChoices::default();
        Button::new("reset")
            .debug_selector(|| "reset".into())
            .outline()
            .label("Start over")
            .disabled(has_no_choices && self.is_base_in_use())
            .on_click(cx.listener(|this, _, _, cx| this.start_over(cx)))
    }

    fn start_over(&mut self, cx: &mut Context<Self>) {
        self.mix = Mix::new(self.in_use.clone());
        self.colors_from = None;
        self.slot = Slot::Base;
        self.status = None;
        cx.notify();
    }

    fn render_mix_panel(&self, cx: &mut Context<Self>) -> Div {
        let slots = self.render_slots(cx);
        let mode_switch = self.render_mode_switch(cx).into_any_element();
        let reset = self.render_reset_button(cx);
        panel(cx)
            .size_full()
            .child(panel_header("Mix", "", cx).child(reset.small()))
            .child(mode_switch)
            .child(
                v_flex()
                    .id("slots")
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .pb_2()
                    .gap(px(2.))
                    .overflow_y_scroll()
                    .children(slots),
            )
    }

    fn render_skin_list(&self, total: usize, cx: &mut Context<Self>) -> AnyElement {
        if total == 0 {
            return empty(
                "palette",
                "No skins found",
                "The osu! Skins folder is empty.",
                cx,
            )
            .into_any_element();
        }
        uniform_list(
            "skins",
            total,
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.map(|ix| this.render_skin(ix, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
        .into_any_element()
    }

    fn render_choices_panel(&self, cx: &mut Context<Self>) -> Div {
        let total = self.store.read(cx).library.skins.len();
        let list = self.render_skin_list(total, cx);
        panel(cx)
            .size_full()
            .child(panel_header(
                format!("Choose: {}", slot_label(self.slot, self.mode).0),
                count(total, "skin", "skins"),
                cx,
            ))
            .child(
                tab_stop(div().id("skins-list"), cx)
                    .track_focus(&self.list_focus)
                    .role(Role::ListBox)
                    .aria_label("Skins")
                    .on_key_down(cx.listener(Self::list_key_down))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&self.scroll),
            )
    }
}

impl Render for SkinsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_open_picker(window, cx);
        self.update_preview(cx);
        let mix = self.render_mix_panel(cx);
        let choices = self.render_choices_panel(cx);
        let result = self.render_result(cx).into_any_element();
        split::row(&SPLIT).left(mix).main(choices).right(result)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use gpui_kit::base::Root;
    use gpui_kit::{
        div, point, px, size, AppContext, Context, Entity, IntoElement, MouseButton, ParentElement,
        Render, Styled, TestAppContext, VisualTestContext, Window,
    };

    use super::colors::Swatch;
    use super::{Mode, SkinsView, Slot};
    use crate::osu::skin::color::{Color, Colors, Rgb};
    use crate::osu::skin::element::{ElementId, Group};
    use crate::osu::skin::Target;
    use crate::preview::assets::Options;
    use crate::store::tests::FakeOsu;
    use crate::ui::split;

    /// The view, padded like a screen in the app.
    struct Screen(Entity<SkinsView>);

    impl Render for Screen {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .px(px(split::SCREEN_PADDING))
                .child(self.0.clone())
        }
    }

    /// The screen at the smallest window, with a skin of each name.
    fn skins<'a>(
        osu: &FakeOsu,
        names: &[&str],
        cx: &'a mut TestAppContext,
    ) -> (Entity<SkinsView>, &'a mut VisualTestContext) {
        for name in names {
            let folder = osu.0.join("Skins").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            for file in [
                "approachcircle",
                "hitcircle",
                "hitcircleoverlay",
                "default-1",
            ] {
                std::fs::write(folder.join(format!("{file}.png")), []).unwrap();
            }
        }
        cx.update(gpui_kit::init);
        let store = cx.new(|_| osu.store());
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| SkinsView::new(store, window, cx));
            shown = Some(view.clone());
            let screen = cx.new(|_| Screen(view));
            Root::new(screen, window, cx)
        });
        cx.update(|window, _| window.activate_window());
        cx.simulate_resize(size(px(1080.), px(620.)));
        cx.run_until_parked();
        (shown.unwrap(), cx)
    }

    #[gpui_kit::test]
    fn arrows_pick_skins_in_the_focused_list(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-arrows");
        let (view, cx) = skins(&osu, &["a", "b", "c"], cx);
        let list_focused = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| view.read(cx).list_focus.is_focused(window))
        };
        for _ in 0..40 {
            if !list_focused(cx) {
                cx.simulate_keystrokes("tab");
            }
        }
        assert!(list_focused(cx));

        let steps = [
            ("down", "a"),
            ("down", "b"),
            ("down", "c"),
            ("down", "c"),
            ("up", "b"),
            ("up", "a"),
            ("up", "a"),
        ];
        for (key, name) in steps {
            cx.simulate_keystrokes(key);
            let base = view.read_with(cx, |view, _| view.mix.base().cloned());
            assert_eq!(base.unwrap().name, name, "{key}");
        }
    }

    #[gpui_kit::test]
    fn a_long_name_keeps_its_room_in_the_smallest_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-name-room");
        let long = "A skin with a name far too long for the little room it gets";
        let (view, cx) = skins(&osu, &[long], cx);
        // The part with the most thumbnails.
        view.update(cx, |view, cx| {
            view.slot = Slot::Part(Target::Group(Group::HitCircles));
            cx.notify();
        });
        cx.run_until_parked();

        let list = cx.debug_bounds("split-main").unwrap().size.width;
        assert_eq!(list, px(360.));
        let name = cx.debug_bounds("skin-name-0").unwrap().size.width;
        assert!(name >= px(120.), "{name:?}");
    }

    #[gpui_kit::test]
    fn the_preview_shrinks_with_a_short_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-short");
        let (view, cx) = skins(&osu, &["a"], cx);
        view.update(cx, |view, cx| {
            view.mix
                .set_base(view.store.read(cx).library.skins[0].clone());
            cx.notify();
        });
        cx.simulate_resize(size(px(900.), px(480.)));
        cx.update(|_, cx| split::show(&super::SPLIT, split::Part::Right, cx));
        cx.run_until_parked();
        let preview = cx.debug_bounds("skin-picture").unwrap();
        // All of it in sight, in the shape of the game.
        assert!(preview.bottom() <= px(480.), "{preview:?}");
        assert!(preview.right() <= px(900.), "{preview:?}");
        let shape = preview.size.width / preview.size.height;
        assert!((shape - 4.0 / 3.0).abs() < 0.01, "{preview:?}");
    }

    #[gpui_kit::test]
    fn the_result_stays_inside_every_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-sizes");
        let (view, cx) = skins(&osu, &["a"], cx);
        view.update(cx, |view, cx| {
            view.mix
                .set_base(view.store.read(cx).library.skins[0].clone());
            cx.notify();
        });
        let buttons = [
            (Mode::NewSkin, "create-skin"),
            (Mode::ChangeSkin, "save-changes"),
        ];
        for (mode, button) in buttons {
            view.update(cx, |view, cx| {
                view.mode = mode;
                cx.notify();
            });
            for width in [1080., 900., 760., 640.] {
                // What a window 480 tall leaves under the top bar.
                cx.simulate_resize(size(px(width), px(412.)));
                cx.update(|_, cx| split::show(&super::SPLIT, split::Part::Right, cx));
                cx.run_until_parked();
                for part in ["skin-picture", button] {
                    let bounds = cx.debug_bounds(part).unwrap();
                    assert!(bounds.right() <= px(width), "{part} {bounds:?} in {width}");
                    assert!(bounds.left() >= px(0.), "{part} {bounds:?}");
                }
            }
        }
    }

    #[gpui_kit::test]
    fn choosing_a_part_to_mix_shows_the_skins(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-jump");
        let (_, cx) = skins(&osu, &["a"], cx);
        cx.simulate_resize(size(px(760.), px(412.)));
        cx.update(|_, cx| split::show(&super::SPLIT, split::Part::Right, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("skin-name-0").is_none());
        let slot = cx.debug_bounds("slot-Cursor").unwrap().center();
        cx.simulate_click(slot, Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("skin-name-0").is_some());
    }

    /// Skins "a" and "b" with cursors that say whose they are.
    fn two_cursors<'a>(
        osu: &FakeOsu,
        cx: &'a mut TestAppContext,
    ) -> (Entity<SkinsView>, &'a mut VisualTestContext) {
        for name in ["a", "b"] {
            let folder = osu.0.join("Skins").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("cursor.png"), name).unwrap();
        }
        let (view, cx) = skins(osu, &["a", "b"], cx);
        // In the background, or the preview would draw for ever and the test
        // would never settle.
        cx.deactivate_window();
        // Tall enough for the whole result panel.
        cx.simulate_resize(size(px(1080.), px(900.)));
        view.update(cx, |view, cx| {
            view.mix
                .set_base(view.store.read(cx).library.skins[0].clone());
            cx.notify();
        });
        cx.run_until_parked();
        (view, cx)
    }

    fn click(part: &'static str, cx: &mut VisualTestContext) {
        let place = cx.debug_bounds(part).expect(part).center();
        cx.simulate_click(place, Default::default());
        cx.run_until_parked();
    }

    fn take_cursor_from(view: &Entity<SkinsView>, skin: usize, cx: &mut VisualTestContext) {
        view.update(cx, |view, cx| {
            view.slot = Slot::Part(Target::Group(Group::Cursor));
            let skin = view.store.read(cx).library.skins[skin].clone();
            view.pick(skin, cx);
        });
        cx.run_until_parked();
    }

    fn cursor_of(osu: &FakeOsu, skin: &str) -> String {
        std::fs::read_to_string(osu.0.join("Skins").join(skin).join("cursor.png")).unwrap()
    }

    #[gpui_kit::test]
    fn changes_are_saved_into_the_skin_and_offered_to_be_undone(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-save");
        let (view, cx) = two_cursors(&osu, cx);
        click("mode-change", cx);
        assert!(cx.debug_bounds("new-skin-name").is_none());
        take_cursor_from(&view, 1, cx);

        click("save-changes", cx);

        assert_eq!(cursor_of(&osu, "a"), "b");
        view.read_with(cx, |view, cx| {
            assert!(!view.mix.has_swaps());
            let notice = view.store.read(cx).notice.clone().unwrap();
            assert_eq!(notice.text, "Saved changes to a.");
            assert!(notice.undo.is_some());
        });
        assert!(osu.0.join("data/skin-backups/a").is_dir());
    }

    #[gpui_kit::test]
    fn a_save_that_fails_keeps_the_undo_of_the_one_before(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-failed-save");
        let (view, cx) = two_cursors(&osu, cx);
        click("mode-change", cx);
        take_cursor_from(&view, 1, cx);
        click("save-changes", cx);
        take_cursor_from(&view, 1, cx);
        std::fs::remove_file(osu.0.join("Skins/b/cursor.png")).unwrap();

        click("save-changes", cx);

        view.read_with(cx, |view, cx| {
            assert!(view.status.as_ref().is_some_and(Result::is_err));
            assert!(view.store.read(cx).notice.as_ref().unwrap().undo.is_some());
        });
    }

    #[gpui_kit::test]
    fn the_skin_in_use_is_read_when_the_skins_load(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-in-use");
        let (view, cx) = two_cursors(&osu, cx);
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "player".to_owned());
        let config = osu.0.join(format!("osu!.{user}.cfg"));
        std::fs::write(&config, "Skin = a\n").unwrap();
        view.update(cx, |view, cx| view.keep_existing(cx));
        std::fs::remove_file(config).unwrap();

        // Drawing must not go to the disk for it.
        view.read_with(cx, |view, _| assert!(view.is_base_in_use()));
    }

    #[gpui_kit::test]
    fn there_is_nothing_to_save_until_something_differs(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-same");
        let (view, cx) = two_cursors(&osu, cx);
        click("mode-change", cx);
        click("save-changes", cx);

        // The cursor of another skin, which is then the one being changed.
        take_cursor_from(&view, 1, cx);
        view.update(cx, |view, cx| {
            view.slot = Slot::Base;
            let skin = view.store.read(cx).library.skins[1].clone();
            view.pick(skin, cx);
        });
        cx.run_until_parked();
        click("save-changes", cx);

        assert!(!osu.0.join("data/skin-backups").exists());
        view.read_with(cx, |view, cx| {
            assert!(view.store.read(cx).notice.is_none());
        });
    }

    fn target(name: &str) -> Target {
        Target::Element(ElementId::of_image_name(name).unwrap())
    }

    /// Picks the skin of this place in the list for the slot.
    fn take(view: &Entity<SkinsView>, slot: Target, skin: usize, cx: &mut VisualTestContext) {
        view.update(cx, |view, cx| {
            view.slot = Slot::Part(slot);
            let skin = view.store.read(cx).library.skins[skin].clone();
            view.pick(skin, cx);
        });
        cx.run_until_parked();
    }

    fn value(view: &Entity<SkinsView>, slot: Target, cx: &mut VisualTestContext) -> String {
        view.read_with(cx, |view, _| view.row_value(Slot::Part(slot)))
    }

    #[gpui_kit::test]
    fn a_group_opens_into_elements_that_can_be_chosen_alone(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-element");
        let (view, cx) = two_cursors(&osu, cx);
        assert!(cx.debug_bounds("element-Cursor-Cursor trail").is_none());

        click("open-Cursor", cx);
        click("element-Cursor-Cursor", cx);
        click("skin-name-1", cx);

        view.read_with(cx, |view, _| {
            assert_eq!(view.slot, Slot::Part(target("cursor")));
        });
        assert_eq!(value(&view, target("cursor"), cx), "b");
        assert_eq!(value(&view, target("cursortrail"), cx), "Same as base");
        let group = Target::Group(Group::Cursor);
        assert_eq!(value(&view, group, cx), "1 element changed");

        click("mode-change", cx);
        click("save-changes", cx);
        assert_eq!(cursor_of(&osu, "a"), "b");
    }

    #[gpui_kit::test]
    fn right_and_left_open_and_close_the_focused_group(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-open-keys");
        let (view, cx) = two_cursors(&osu, cx);
        click("slot-Cursor", cx);
        let row_is_focused = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| view.read(cx).group_focus[0].is_focused(window))
        };
        for _ in 0..20 {
            if !row_is_focused(cx) {
                cx.simulate_keystrokes("tab");
            }
        }
        assert!(row_is_focused(cx));

        cx.simulate_keystrokes("right");
        cx.run_until_parked();
        assert!(cx.debug_bounds("element-Cursor-Cursor trail").is_some());
        cx.simulate_keystrokes("left");
        cx.run_until_parked();
        assert!(cx.debug_bounds("element-Cursor-Cursor trail").is_none());
    }

    #[gpui_kit::test]
    fn element_rows_are_36_tall_and_stay_in_the_panel(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-element-size");
        let (view, cx) = two_cursors(&osu, cx);
        take_cursor_from(&view, 1, cx);
        click("open-Cursor", cx);

        let group = cx.debug_bounds("slot-Cursor").unwrap();
        let element = cx.debug_bounds("element-Cursor-Cursor trail").unwrap();
        assert_eq!(group.size.height, px(52.));
        assert_eq!(element.size.height, px(36.));
        assert!(element.right() <= group.right(), "{element:?} {group:?}");
    }

    #[gpui_kit::test]
    fn closing_a_group_moves_the_choice_back_to_it(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-close");
        let (view, cx) = two_cursors(&osu, cx);
        click("open-Cursor", cx);
        click("element-Cursor-Cursor", cx);
        click("open-Cursor", cx);
        view.read_with(cx, |view, _| {
            assert_eq!(view.slot, Slot::Part(Target::Group(Group::Cursor)));
        });
    }

    #[gpui_kit::test]
    fn an_element_goes_back_to_base_while_its_group_stays_swapped(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-element-back");
        let (view, cx) = two_cursors(&osu, cx);
        let group = Target::Group(Group::Cursor);
        take(&view, group, 1, cx);
        assert_eq!(value(&view, target("cursor"), cx), "b");

        take(&view, target("cursor"), 0, cx);

        assert_eq!(value(&view, target("cursor"), cx), "Same as base");
        assert_eq!(value(&view, target("cursortrail"), cx), "b");
        assert_eq!(value(&view, group, cx), "b, 1 element changed");

        view.update(cx, |view, cx| view.back_to_base(group, cx));
        assert_eq!(value(&view, group, cx), "Same as base");
        view.read_with(cx, |view, _| assert!(!view.mix.has_swaps()));
    }

    #[gpui_kit::test]
    fn choosing_the_group_keeps_the_element_chosen_in_it(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-element-wins");
        let (view, cx) = two_cursors(&osu, cx);
        take(&view, target("cursor"), 1, cx);
        take(&view, Target::Group(Group::Cursor), 0, cx);
        assert_eq!(value(&view, target("cursor"), cx), "b");

        view.update(cx, |view, cx| view.back_to_base(target("cursor"), cx));
        assert_eq!(value(&view, target("cursor"), cx), "Same as base");
        view.read_with(cx, |view, _| assert!(!view.mix.has_swaps()));
    }

    const RED: &str = "[Colours]\nCombo1: 255,0,0\nCombo2: 254,0,0\nMenuGlow: 253,0,0\n";
    const BLUE: &str = "[Colours]\nCombo1: 0,0,255\nSliderBorder: 0,0,254\n";

    /// Skins "a" and "b" with colors of their own, and the Colors group open.
    fn two_colored<'a>(
        osu: &FakeOsu,
        cx: &'a mut TestAppContext,
    ) -> (Entity<SkinsView>, &'a mut VisualTestContext) {
        for (name, ini) in [("a", RED), ("b", BLUE)] {
            let folder = osu.0.join("Skins").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("skin.ini"), ini).unwrap();
        }
        let (view, cx) = two_cursors(osu, cx);
        // Tall enough for every color row: a click outside the list misses.
        cx.simulate_resize(size(px(1080.), px(1600.)));
        cx.run_until_parked();
        click("open-Colors", cx);
        (view, cx)
    }

    fn result_colors(view: &Entity<SkinsView>, cx: &mut VisualTestContext) -> Colors {
        view.read_with(cx, |view, _| view.mix.colors().clone())
    }

    fn ini_of(osu: &FakeOsu, skin: &str) -> Colors {
        let path = osu.0.join("Skins").join(skin).join("skin.ini");
        Colors::read(&std::fs::read_to_string(path).unwrap())
    }

    /// Picks a color in the picker of this swatch, then closes it.
    fn choose(view: &Entity<SkinsView>, swatch: Swatch, color: u32, cx: &mut VisualTestContext) {
        let [_, red, green, blue] = color.to_be_bytes();
        cx.update(|window, cx| {
            view.update(cx, |view, cx| view.open_picker(swatch, window, cx));
            let picker = view.read(cx).swatches.picker.clone();
            picker.update(cx, |picker, cx| {
                picker.pick_rgb([red, green, blue], window, cx)
            });
        });
        // The pick is told about after the update, so close in another.
        cx.run_until_parked();
        view.update(cx, |view, cx| view.close_any_picker(cx));
        cx.run_until_parked();
    }

    fn glow(view: &Entity<SkinsView>, cx: &mut VisualTestContext) -> Option<Rgb> {
        result_colors(view, cx).get(Color::MenuGlow)
    }

    /// Replaces what a field of the open picker says.
    fn retype(field: &'static str, text: &str, cx: &mut VisualTestContext) {
        click(field, cx);
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input(text);
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn choosing_a_skin_on_the_colors_group_copies_all_its_colors(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-copy-colors");
        let (view, cx) = two_colored(&osu, cx);
        click("slot-Colors", cx);
        click("skin-name-1", cx);

        assert_eq!(result_colors(&view, cx), Colors::read(BLUE));
        view.read_with(cx, |view, _| {
            assert_eq!(view.row_value(Slot::Colors), "From b")
        });
        click("mode-change", cx);
        click("save-changes", cx);
        assert_eq!(ini_of(&osu, "a"), Colors::read(BLUE));
        assert_eq!(result_colors(&view, cx), Colors::read(BLUE));
        view.read_with(cx, |view, _| {
            assert_eq!(view.row_value(Slot::Colors), "Same as base")
        });
    }

    #[gpui_kit::test]
    fn a_color_is_chosen_in_its_picker_and_goes_back_to_base(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-one-color");
        let (view, cx) = two_colored(&osu, cx);
        let glow = Swatch::Single(Color::MenuGlow);

        choose(&view, glow, 0x010203, cx);

        assert_eq!(
            result_colors(&view, cx).get(Color::MenuGlow),
            Some([1, 2, 3])
        );
        assert!(
            cx.debug_bounds("back-MenuGlow").is_none(),
            "reset is in the picker"
        );
        open(&view, glow, cx);
        click("picker-reset", cx);
        assert_eq!(result_colors(&view, cx), Colors::read(RED));
        assert!(cx.debug_bounds("picker-reset").is_none());
    }

    #[gpui_kit::test]
    fn one_combo_color_goes_back_to_base_from_its_picker(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-one-combo");
        let (view, cx) = two_colored(&osu, cx);
        let first = Swatch::Combo(0);
        open(&view, first, cx);
        assert!(
            cx.debug_bounds("picker-reset").is_none(),
            "nothing to reset yet"
        );

        choose(&view, first, 0x010203, cx);
        open(&view, first, cx);
        click("picker-reset", cx);

        assert_eq!(result_colors(&view, cx), Colors::read(RED));
    }

    fn open(view: &Entity<SkinsView>, swatch: Swatch, cx: &mut VisualTestContext) {
        cx.update(|window, cx| view.update(cx, |view, cx| view.open_picker(swatch, window, cx)));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn combo_colors_are_added_and_removed_between_one_and_eight(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-combo");
        let (view, cx) = two_colored(&osu, cx);
        let count = |view: &Entity<SkinsView>, cx: &mut VisualTestContext| {
            result_colors(view, cx).combo_shown().len()
        };
        for expected in [3, 4, 5, 6, 7, 8] {
            click("add-combo", cx);
            assert_eq!(count(&view, cx), expected);
        }
        assert!(cx.debug_bounds("add-combo").is_none(), "eight is the most");

        for expected in [7, 6, 5, 4, 3, 2, 1, 1] {
            let place = cx.debug_bounds("swatch-Combo1").unwrap().center();
            cx.simulate_mouse_down(place, MouseButton::Right, Default::default());
            cx.run_until_parked();
            assert_eq!(count(&view, cx), expected);
        }
        click("back-Combo", cx);
        assert_eq!(result_colors(&view, cx), Colors::read(RED));
    }

    #[gpui_kit::test]
    fn the_preview_and_a_new_skin_get_the_chosen_colors(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-preview-colors");
        let (view, cx) = two_colored(&osu, cx);
        view.update(cx, |view, cx| {
            view.options = Some(Options {
                cursor_size: 1.0,
                snaking_sliders: true,
                tint_slider_ball: true,
            });
            cx.notify();
        });
        cx.run_until_parked();

        choose(&view, Swatch::Combo(0), 0x0000ff, cx);

        view.read_with(cx, |view, cx| {
            let assets = view.preview.read(cx).assets().unwrap();
            assert_eq!(assets.combo_colors[0], [0.0, 0.0, 1.0]);
        });
        cx.update(|window, cx| {
            let name = view.read(cx).name.clone();
            name.update(cx, |name, cx| name.set_value("c", window, cx));
            view.update(cx, |_, cx| cx.notify());
        });
        cx.run_until_parked();
        click("create-skin", cx);
        assert_eq!(ini_of(&osu, "c").combo, [[0, 0, 255], [254, 0, 0]]);
        assert_eq!(ini_of(&osu, "a"), Colors::read(RED));
    }

    #[gpui_kit::test]
    fn opening_a_picker_changes_nothing_until_a_color_is_typed(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker");
        let (view, cx) = two_colored(&osu, cx);

        // Left to the combo color, so it has nothing of its own to show.
        click("swatch-SliderBall", cx);

        assert!(cx.debug_bounds("color-picker").is_some());
        assert_eq!(result_colors(&view, cx).get(Color::SliderBall), None);
        retype("field-Hex", "#010203", cx);
        let ball = result_colors(&view, cx).get(Color::SliderBall);
        assert_eq!(ball, Some([1, 2, 3]));
    }

    #[gpui_kit::test]
    fn a_color_of_the_skin_is_picked_with_one_click(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-own-colors");
        let (view, cx) = two_colored(&osu, cx);
        click("swatch-MenuGlow", cx);

        click("suggestion-0", cx);

        assert_eq!(glow(&view, cx), Some([255, 0, 0]));
    }

    #[gpui_kit::test]
    fn a_picker_opens_and_closes_from_the_keyboard(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-keys");
        let (view, cx) = two_colored(&osu, cx);
        cx.update(|window, cx| {
            let focus = view.read(cx).swatches.focus_of(Swatch::Combo(0)).clone();
            focus.focus(window, cx);
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(cx.debug_bounds("color-picker").is_some());
        // Not the combo color's to take while its picker is open.
        cx.simulate_keystrokes("delete");
        assert_eq!(result_colors(&view, cx), Colors::read(RED));

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("color-picker").is_none());
    }

    #[gpui_kit::test]
    fn pressing_another_swatch_moves_the_picker_to_it(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-move");
        let (view, cx) = two_colored(&osu, cx);
        click("swatch-MenuGlow", cx);

        click("swatch-SliderBorder", cx);
        retype("field-Hex", "#010203", cx);

        let colors = result_colors(&view, cx);
        assert_eq!(colors.get(Color::SliderBorder), Some([1, 2, 3]));
        assert_eq!(colors.get(Color::MenuGlow), Some([253, 0, 0]));
    }

    #[gpui_kit::test]
    fn both_tabs_fit_the_smallest_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-fit");
        let (_, cx) = two_colored(&osu, cx);
        click("swatch-SliderBorder", cx);
        cx.simulate_resize(size(px(1080.), px(620.)));
        cx.run_until_parked();

        for tab in ["tab-hsl", "tab-oklch"] {
            click(tab, cx);
            let picker = cx.debug_bounds("picker-popover").unwrap();
            println!("{tab}: {picker:?}");
            assert!(picker.top() >= px(0.), "{tab} {picker:?}");
            assert!(picker.bottom() <= px(620.), "{tab} {picker:?}");
            assert_eq!(picker.size.width, px(248.));
        }
    }

    #[gpui_kit::test]
    fn switching_tabs_moves_nothing(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-still");
        let (_, cx) = two_colored(&osu, cx);
        click("swatch-SliderBorder", cx);
        cx.simulate_resize(size(px(1080.), px(620.)));
        cx.run_until_parked();
        let hsl = cx.debug_bounds("color-picker").unwrap();

        click("tab-oklch", cx);

        assert_eq!(cx.debug_bounds("color-picker").unwrap(), hsl);
    }

    #[gpui_kit::test]
    fn the_close_button_closes_the_picker(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-close");
        let (_, cx) = two_colored(&osu, cx);
        click("swatch-MenuGlow", cx);

        click("picker-close", cx);

        assert!(cx.debug_bounds("color-picker").is_none());
    }

    #[gpui_kit::test]
    fn an_open_picker_follows_a_change_made_outside_it(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-follows");
        let (view, cx) = two_colored(&osu, cx);
        choose(&view, Swatch::Single(Color::MenuGlow), 0x010203, cx);
        click("swatch-MenuGlow", cx);

        view.update(cx, |view, cx| {
            view.clear_chosen_colors();
            cx.notify();
        });
        cx.run_until_parked();

        let hex = view.read_with(cx, |view, cx| view.swatches.picker.read(cx).hex_text(cx));
        assert_eq!(hex, "#fd0000");
    }

    #[gpui_kit::test]
    fn delete_removes_the_focused_combo_color(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-combo-key");
        let (view, cx) = two_colored(&osu, cx);
        cx.update(|window, cx| {
            let focus = view.read(cx).swatches.focus_of(Swatch::Combo(0)).clone();
            focus.focus(window, cx);
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("delete");
        cx.run_until_parked();

        assert_eq!(result_colors(&view, cx).combo, [[254, 0, 0]]);
    }

    #[gpui_kit::test]
    fn start_over_forgets_the_colors(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-colors-reset");
        let (view, cx) = two_colored(&osu, cx);
        choose(&view, Swatch::Single(Color::SliderBall), 0x010203, cx);
        click("reset", cx);
        view.read_with(cx, |view, _| {
            assert_eq!(*view.mix.color_choices(), Default::default())
        });
    }

    #[gpui_kit::test]
    #[ignore = "measurement"]
    fn times_the_mix_panel(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-frame-time");
        let (_, cx) = two_colored(&osu, cx);
        let frame = |cx: &mut VisualTestContext| {
            let mut times: Vec<_> = (0..200)
                .map(|_| {
                    let started = std::time::Instant::now();
                    cx.update(|window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    });
                    started.elapsed()
                })
                .collect();
            times.sort();
            times[100]
        };
        println!("colors open: median frame {:?}", frame(cx));
        click("open-Colors", cx);
        println!("colors closed: median frame {:?}", frame(cx));
    }

    #[gpui_kit::test]
    #[ignore = "measurement"]
    fn times_an_open_picker(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-open-time");
        let (_, cx) = two_colored(&osu, cx);
        let redraw = |cx: &mut VisualTestContext| {
            let mut times: Vec<_> = (0..200)
                .map(|_| {
                    let started = std::time::Instant::now();
                    cx.update(|window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    });
                    started.elapsed()
                })
                .collect();
            times.sort();
            times[100]
        };
        println!("closed: redraw {:?}", redraw(cx));
        let started = std::time::Instant::now();
        click("swatch-MenuGlow", cx);
        println!("first open: {:?}", started.elapsed());
        println!("open: redraw {:?}", redraw(cx));
    }

    #[gpui_kit::test]
    #[ignore = "measurement"]
    fn times_the_picker(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-time");
        let (_, cx) = two_colored(&osu, cx);
        let median = |mut times: Vec<std::time::Duration>| {
            times.sort();
            times[times.len() / 2]
        };

        let started = std::time::Instant::now();
        click("swatch-MenuGlow", cx);
        println!("first open: {:?}", started.elapsed());

        for (control, tab) in [
            ("picker-square", "tab-hsl"),
            ("picker-hue", "tab-hsl"),
            ("picker-triangle", "tab-oklch"),
            ("bar-OkHue", "tab-oklch"),
        ] {
            click(tab, cx);
            let area = cx.debug_bounds(control).unwrap();
            cx.simulate_mouse_down(area.center(), MouseButton::Left, Default::default());
            let times = (0..200)
                .map(|step| {
                    let across = 0.1 + 0.8 * (step % 50) as f32 / 50.0;
                    let to = point(area.left() + area.size.width * across, area.center().y);
                    let started = std::time::Instant::now();
                    cx.simulate_mouse_move(to, Some(MouseButton::Left), Default::default());
                    cx.run_until_parked();
                    started.elapsed()
                })
                .collect();
            println!("dragging {control}: median frame {:?}", median(times));
            cx.simulate_mouse_up(area.center(), MouseButton::Left, Default::default());
        }
    }

    /// Holds the view once it is made, so that making it can be timed.
    struct Holder(Option<Entity<SkinsView>>);

    impl Render for Holder {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().children(self.0.clone())
        }
    }

    /// Sixty skins with real pictures of every part a list or tile shows.
    fn many_skins(osu: &FakeOsu) {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 80, 120, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let files = [
            "cursor",
            "cursortrail",
            "approachcircle",
            "hitcircle",
            "hitcircleoverlay",
            "default-1",
            "score-1",
            "score-2",
            "score-3",
            "score-4",
            "spinner-circle",
            "hit300",
        ];
        for n in 0..60 {
            let folder = osu.0.join("Skins").join(format!("skin {n:02}"));
            std::fs::create_dir_all(&folder).unwrap();
            for file in files {
                std::fs::write(folder.join(format!("{file}.png")), &png).unwrap();
            }
        }
    }

    #[gpui_kit::test]
    #[ignore = "measurement"]
    fn times_the_skins_tab(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-tab-time");
        many_skins(&osu);
        cx.update(gpui_kit::init);
        let store = cx.new(|_| osu.store());
        let mut holder = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Holder(None));
            holder = Some(view.clone());
            Root::new(view, window, cx)
        });
        let holder = holder.unwrap();
        cx.simulate_resize(size(px(1280.), px(800.)));
        // Or the preview would draw for ever.
        cx.deactivate_window();
        cx.run_until_parked();

        let started = std::time::Instant::now();
        let view = cx.update(|window, cx| {
            let view = cx.new(|cx| SkinsView::new(store.clone(), window, cx));
            holder.update(cx, |holder, _| holder.0 = Some(view.clone()));
            view.update(cx, |view, cx| view.keep_existing(cx));
            window.refresh();
            window.draw(cx).clear(cx);
            view
        });
        println!("first open: {:?}", started.elapsed());

        let median_draw = |cx: &mut VisualTestContext| {
            let mut times: Vec<_> = (0..200)
                .map(|_| {
                    let started = std::time::Instant::now();
                    cx.update(|window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    });
                    started.elapsed()
                })
                .collect();
            times.sort();
            times[100]
        };
        view.update(cx, |view, cx| {
            view.mix
                .set_base(view.store.read(cx).library.skins[0].clone());
            cx.notify();
        });
        cx.run_until_parked();
        println!("draw, base skin: {:?}", median_draw(cx));
        view.update(cx, |view, cx| {
            view.slot = Slot::Part(Target::Group(Group::HitCircles));
            cx.notify();
        });
        cx.run_until_parked();
        println!("draw, hit circles: {:?}", median_draw(cx));
    }

    #[gpui_kit::test]
    fn a_new_skin_leaves_the_others_as_they_are(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-new");
        let (view, cx) = two_cursors(&osu, cx);
        take_cursor_from(&view, 1, cx);
        cx.update(|window, cx| {
            let name = view.read(cx).name.clone();
            name.update(cx, |name, cx| name.set_value("c", window, cx));
            view.update(cx, |_, cx| cx.notify());
        });
        cx.run_until_parked();

        click("create-skin", cx);

        assert_eq!(cursor_of(&osu, "c"), "b");
        assert_eq!(cursor_of(&osu, "a"), "a");
        assert!(!osu.0.join("data/skin-backups").exists());
    }
}
