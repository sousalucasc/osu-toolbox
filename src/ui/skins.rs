//! Skins: start from a base skin, swap parts in from other skins while the
//! stage shows them, and save the mix as a new skin or into the base.
//!
//! The parts rail is on the left, the stage in the middle with the options
//! strip under it, and the save bar at the bottom.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{v_flex, Sizable};
use gpui_kit::*;

mod colors;
mod rail;
mod save_bar;
mod stage;
mod strip;
mod tile;

use colors::Swatches;
use stage::StageFit;
use strip::Strip;

use super::skin_preview::SkinPreview;
use super::split::{self, SidePanel};
use super::{icon, is_short_window};
use crate::osu::install;
use crate::osu::skin::element::Group;
use crate::osu::skin::mix::create_skin;
use crate::osu::skin::{Mix, Skin, Target};
use crate::preview::assets::{Options, Sources};
use crate::preview::sounds::effect_volume;
use crate::store::{Store, StoreEvent};

/// Where the save button puts the chosen parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// A new skin made from the base.
    NewSkin,
    /// The base itself, which is changed.
    ChangeSkin,
}

/// What is being chosen: a row of the parts rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Base,
    /// A group or an element.
    Part(Target),
    /// All the colors at once.
    Colors,
}

impl Slot {
    fn label(self) -> &'static str {
        match self {
            Slot::Base => "Base skin",
            Slot::Part(Target::Group(group)) => group_label(group),
            Slot::Part(Target::Element(id)) => id.element().label,
            Slot::Colors => "Colors",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Slot::Base => "layers",
            Slot::Part(Target::Group(group)) => group_icon(group),
            Slot::Part(Target::Element(id)) => group_icon(id.element().group),
            Slot::Colors => "palette",
        }
    }

    /// The group this row is about, so the stage can show it. The base skin
    /// and the colors are about no one group.
    fn group(self) -> Option<Group> {
        match self {
            Slot::Part(Target::Group(group)) => Some(group),
            Slot::Part(Target::Element(id)) => Some(id.element().group),
            Slot::Base | Slot::Colors => None,
        }
    }

    fn is_element(self) -> bool {
        matches!(self, Slot::Part(Target::Element(_)))
    }

    /// Whether it chooses the sounds, or one of them.
    fn is_sound(self) -> bool {
        match self {
            Slot::Part(Target::Group(group)) => group == Group::Sounds,
            Slot::Part(Target::Element(id)) => id.element().group == Group::Sounds,
            Slot::Base | Slot::Colors => false,
        }
    }
}

fn group_label(group: Group) -> &'static str {
    match group {
        Group::Cursor => "Cursor",
        Group::HitCircles => "Hit circles",
        Group::SliderEnds => "Slider ends",
        Group::Sliders => "Sliders",
        Group::Spinner => "Spinner",
        Group::Judgements => "Judgements (300, 100)",
        Group::Score => "Score",
        Group::Health => "Health",
        Group::Countdown => "Countdown and pass/fail",
        Group::InputOverlay => "Input overlay",
        Group::Menus => "Menus and song select",
        Group::Ranking => "Ranking screen",
        Group::Sounds => "Sounds",
    }
}

fn group_icon(group: Group) -> &'static str {
    match group {
        Group::Cursor => "mouse-pointer-2",
        Group::HitCircles => "circle-dot",
        Group::SliderEnds => "circle-arrow-left",
        Group::Sliders => "spline",
        Group::Spinner => "loader-circle",
        Group::Judgements => "sparkles",
        Group::Score => "hash",
        Group::Health => "heart-pulse",
        Group::Countdown => "timer",
        Group::InputOverlay => "keyboard",
        Group::Menus => "menu",
        Group::Ranking => "trophy",
        Group::Sounds => "volume-2",
    }
}

/// The rail and, beside it, the stage over the strip.
const SPLIT: split::RowSpec = split::RowSpec {
    id: "skins",
    left: Some((SidePanel::SkinParts, "Parts")),
    main: split::MainPart {
        name: "Skins",
        min_width: 360.0,
    },
    right: None,
};

/// Narrower windows get the rail as a dropdown above the stage.
const COMPACT_WIDTH: f32 = 760.0;
/// Between the areas of the screen.
const AREA_GAP: f32 = 8.0;
const STRIP_HEIGHT: f32 = 140.0;
const SHORT_STRIP_HEIGHT: f32 = 120.0;
/// The colors need more than a strip: the picker and its padding, whole.
const COLOR_STUDIO_MAX_HEIGHT: f32 = 488.0;
const COLOR_STUDIO_MIN_HEIGHT: f32 = 150.0;
/// How long the pointer rests on a tile before the stage tries it on, so
/// sweeping across the strip does not load every skin on the way.
const HOVER_DELAY: Duration = Duration::from_millis(120);

/// A tile's skin tried on in the stage, without being chosen.
struct Hover {
    skin: Arc<Skin>,
    /// The mix with the skin in the selected slot, built once.
    mix: Mix,
}

pub struct SkinsView {
    store: Entity<Store>,
    name: Entity<InputState>,
    preview: Entity<SkinPreview>,
    osu_options: Option<Options>,
    /// How loud osu! plays effects.
    volume: f32,
    mode: Mode,
    /// The skin the player uses in osu!, as of the last load.
    in_use: Option<Arc<Skin>>,
    mix: Mix,
    slot: Slot,
    /// Groups that show their elements.
    open_groups: HashSet<Group>,
    group_focus: [FocusHandle; Group::ALL.len()],
    /// The skin all the colors were copied from, until one is changed.
    colors_from: Option<Arc<Skin>>,
    swatches: Swatches,
    /// A new skin is being created. Saving into one is the store's to say.
    creating: bool,
    status: Option<Result<String, String>>,
    search: Entity<InputState>,
    /// Where in the library the skins the search finds are.
    shown_skins: Vec<usize>,
    strip: Strip,
    /// The tile's skin the stage shows instead of the chosen one.
    hover: Option<Hover>,
    /// The tile the pointer rests on, until its delay is over.
    hover_wait: Option<(PathBuf, Task<()>)>,
    stage: StageFit,
    _subscriptions: Vec<Subscription>,
}

impl SkinsView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("New skin name"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search skins"));
        let subscriptions = vec![
            cx.subscribe(&store, |this: &mut Self, _, event, cx| match event {
                StoreEvent::Loaded => this.follow_reload(cx),
                StoreEvent::SkinSaved(result) => this.show_saved(result, cx),
                StoreEvent::CollectionsChanged | StoreEvent::Train(_) => {}
            }),
            cx.subscribe(&name, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.status = None;
                    cx.notify();
                }
            }),
            cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.refresh_shown_skins(cx);
                    this.strip.bring_into_sight(0, this.shown_skins.len());
                    this.stop_hover(cx);
                }
            }),
        ];
        let preview = cx.new(|cx| SkinPreview::new(cx).with_store(store.clone()));
        let mut view = Self {
            store,
            name,
            preview,
            volume: 1.0,
            osu_options: None,
            mode: Mode::NewSkin,
            in_use: None,
            mix: Mix::default(),
            slot: Slot::Base,
            colors_from: None,
            swatches: Swatches::new(window, cx),
            open_groups: HashSet::new(),
            group_focus: Group::ALL.map(|_| cx.focus_handle().tab_stop(true)),
            creating: false,
            status: None,
            search,
            shown_skins: Vec::new(),
            strip: Strip::new(cx),
            hover: None,
            hover_wait: None,
            stage: StageFit::default(),
            _subscriptions: subscriptions,
        };
        view.refresh_shown_skins(cx);
        view
    }

    /// After a reload, switches to the new versions of the skins and forgets the
    /// ones that were deleted.
    fn follow_reload(&mut self, cx: &mut Context<Self>) {
        let skins = &self.store.read(cx).library.skins;
        let find = |old: &Arc<Skin>| skins.iter().find(|s| s.dir == old.dir).cloned();
        let had_base = self.mix.base().is_some();
        self.mix = self.mix.with_skins_from(skins);
        self.colors_from = self.colors_from.as_ref().and_then(find);
        if had_base && self.mix.base().is_none() && self.mode == Mode::ChangeSkin {
            // Saving into the skin in use instead would change the wrong one.
            self.mode = Mode::NewSkin;
            self.status = Some(Err(
                "The base skin was deleted, so the mix will be saved as a new skin.".to_owned(),
            ));
        }
        if let Some(dir) = self.store.read(cx).library.osu_dir.clone() {
            self.osu_options = Some(Options::read(&dir));
            self.volume = effect_volume(&dir);
        }
        self.in_use = self.read_skin_in_use(cx);
        if let (None, Some(in_use)) = (self.mix.base(), &self.in_use) {
            self.mix.set_base(in_use.clone());
        }
        self.refresh_shown_skins(cx);
        self.strip.keep_in_bounds(self.shown_skins.len());
        self.scroll_to_choice(cx);
        self.stop_hover(cx);
    }

    /// Brings the tile of the skin chosen for the selected part into view.
    fn scroll_to_choice(&self, cx: &App) {
        if let Some(place) = self.chosen_place(cx) {
            self.strip.bring_into_sight(place, self.shown_skins.len());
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

    /// The mix as the stage shows it: with the hovered tile's skin tried on.
    fn preview_mix(&self) -> &Mix {
        match &self.hover {
            Some(hover) => &hover.mix,
            None => &self.mix,
        }
    }

    /// The mix with this skin in the selected slot.
    fn mix_with(&self, skin: &Arc<Skin>) -> Mix {
        let mut mix = self.mix.clone();
        match self.slot {
            Slot::Base => mix.set_base(skin.clone()),
            Slot::Part(target) => mix.choose(target, skin.clone()),
            Slot::Colors => {}
        }
        mix
    }

    /// Shows the skin in the stage without choosing it.
    fn try_on(&mut self, skin: Arc<Skin>, cx: &mut Context<Self>) {
        self.hover_wait = None;
        if self.slot.is_sound() {
            self.preview.update(cx, |preview, _| preview.try_sound());
        }
        let mix = self.mix_with(&skin);
        self.hover = Some(Hover { skin, mix });
        cx.notify();
    }

    /// Back to showing what is chosen.
    fn stop_hover(&mut self, cx: &mut Context<Self>) {
        self.hover_wait = None;
        self.hover = None;
        cx.notify();
    }

    /// After any change to the mix: the old status no longer applies, and the
    /// skin tried on goes over the new mix.
    fn mix_changed(&mut self, cx: &mut Context<Self>) {
        self.status = None;
        if let Some(hover) = self.hover.take() {
            let mix = self.mix_with(&hover.skin);
            self.hover = Some(Hover { mix, ..hover });
        }
        cx.notify();
    }

    /// Keeps the preview playing what is chosen, or hovered.
    fn update_preview(&self, cx: &mut Context<Self>) {
        let mix = self.preview_mix();
        let (Some(sources), Some(options)) = (Sources::of(mix), self.osu_options) else {
            return;
        };
        self.preview.update(cx, |preview, cx| {
            preview.show(sources, mix.colors(), options, self.volume, cx);
        });
    }

    /// Another section is about to open.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.stop_hover(cx);
        self.preview.update(cx, |preview, cx| preview.leave(cx));
    }

    /// Makes a row of the rail the part being chosen.
    fn select(&mut self, slot: Slot, window: &mut Window, cx: &mut Context<Self>) {
        self.slot = slot;
        self.stage.forget_sounds();
        self.preview
            .update(cx, |preview, cx| preview.focus(slot.group(), cx));
        if slot == Slot::Colors {
            self.choose_swatch(self.swatches.chosen, window, cx);
        }
        self.scroll_to_choice(cx);
        self.stop_hover(cx);
    }

    /// The skin each part of the mix comes from.
    fn source(&self, slot: Slot) -> Option<&Arc<Skin>> {
        match slot {
            Slot::Base => self.mix.base(),
            Slot::Part(target) => self.mix.source(target),
            Slot::Colors if self.mix.count_changed_colors() == 0 => self.mix.base(),
            Slot::Colors => self.colors_from.as_ref(),
        }
    }

    fn back_to_base(&mut self, target: Target, cx: &mut Context<Self>) {
        self.mix.back_to_base(target);
        self.mix_changed(cx);
    }

    fn pick(&mut self, skin: Arc<Skin>, cx: &mut Context<Self>) {
        if self.slot.is_sound() && !self.sounds_already_tried(&skin) {
            self.preview.update(cx, |preview, _| preview.try_sound());
        }
        match self.slot {
            Slot::Base => self.mix.set_base(skin),
            Slot::Part(target) => self.mix.choose(target, skin),
            Slot::Colors => self.copy_colors(skin),
        }
        self.mix_changed(cx);
    }

    /// Whether the stage already played this skin's sounds: they are chosen,
    /// or were tried on, and the stage loads nothing new for them.
    fn sounds_already_tried(&self, skin: &Arc<Skin>) -> bool {
        let is_chosen = self.source(self.slot).is_some_and(|s| s.dir == skin.dir);
        let is_tried_on = self.hover.as_ref().is_some_and(|h| h.skin.dir == skin.dir);
        is_chosen || is_tried_on
    }

    fn set_group_open(&mut self, group: Group, open: bool, cx: &mut Context<Self>) {
        if open {
            self.open_groups.insert(group);
        } else {
            self.open_groups.remove(&group);
            // The chosen row is about to go.
            if let Slot::Part(Target::Element(id)) = self.slot {
                if id.element().group == group {
                    self.slot = Slot::Part(Target::Group(group));
                }
            }
        }
        cx.notify();
    }

    /// A skin is being created, saved or put back.
    fn is_busy(&self, cx: &App) -> bool {
        self.creating || self.store.read(cx).is_writing_skin()
    }

    fn can_save(&self, cx: &App) -> bool {
        !self.is_busy(cx) && self.mix.changed_parts() > 0
    }

    fn save_into_base(&mut self, cx: &mut Context<Self>) {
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

    fn create_new_skin(&mut self, cx: &mut Context<Self>) {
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

    fn start_over(&mut self, cx: &mut Context<Self>) {
        self.mix = Mix::new(self.in_use.clone());
        self.colors_from = None;
        self.slot = Slot::Base;
        self.status = None;
        self.stop_hover(cx);
    }

    /// The stage over the options of the selected part.
    fn render_center(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let short = is_short_window(window);
        let below_stage = if self.slot == Slot::Colors {
            div()
                .min_h(px(COLOR_STUDIO_MIN_HEIGHT))
                .max_h(px(COLOR_STUDIO_MAX_HEIGHT))
                .h(relative(color_studio_share(short)))
                .child(self.render_color_studio(cx))
        } else {
            div()
                .h(px(strip_height(short)))
                .child(self.render_strip(cx))
        };
        v_flex()
            .size_full()
            .gap(px(AREA_GAP))
            .child(div().flex_1().min_h_0().child(self.render_stage(cx)))
            .child(
                below_stage
                    .flex_shrink_0()
                    .debug_selector(|| "options".into()),
            )
    }
}

fn strip_height(short: bool) -> f32 {
    if short {
        SHORT_STRIP_HEIGHT
    } else {
        STRIP_HEIGHT
    }
}

/// How much of the center the color studio takes.
fn color_studio_share(short: bool) -> f32 {
    if short {
        0.55
    } else {
        0.6
    }
}

/// The button that puts a part back to the base's.
fn back_button(id: impl Into<gpui_kit::ElementId>) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(icon("rotate-ccw"))
        .accessibility_label("Back to base")
        .tooltip("Back to base")
}

impl Render for SkinsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.slot == Slot::Colors {
            self.sync_picker(window, cx);
        }
        self.update_preview(cx);
        let is_compact = f32::from(window.viewport_size().width) < COMPACT_WIDTH;
        let center = self.render_center(window, cx);
        let body = if is_compact {
            v_flex()
                .size_full()
                .gap(px(AREA_GAP))
                .child(self.render_part_select(cx))
                .child(div().flex_1().min_h_0().child(center))
                .into_any_element()
        } else {
            let rail = self.render_rail(cx);
            split::row(&SPLIT)
                .left(rail)
                .main(center)
                .into_any_element()
        };
        v_flex()
            .size_full()
            .gap(px(AREA_GAP))
            .child(div().flex_1().min_h_0().child(body))
            .child(self.render_save_bar(window, cx))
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
    use super::{Mode, SkinsView, Slot, HOVER_DELAY};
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

    fn set_base(view: &Entity<SkinsView>, skin: usize, cx: &mut VisualTestContext) {
        view.update(cx, |view, cx| {
            view.mix
                .set_base(view.store.read(cx).library.skins[skin].clone());
            cx.notify();
        });
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn arrows_pick_skins_in_the_focused_strip(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-arrows");
        let (view, cx) = skins(&osu, &["a", "b", "c"], cx);
        let strip_focused = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| view.read(cx).strip.focus.is_focused(window))
        };
        for _ in 0..40 {
            if !strip_focused(cx) {
                cx.simulate_keystrokes("tab");
            }
        }
        assert!(strip_focused(cx));

        let steps = [
            ("right", "a"),
            ("right", "b"),
            ("down", "c"),
            ("right", "c"),
            ("left", "b"),
            ("up", "a"),
            ("left", "a"),
        ];
        for (key, name) in steps {
            cx.simulate_keystrokes(key);
            let base = view.read_with(cx, |view, _| view.mix.base().cloned());
            assert_eq!(base.unwrap().name, name, "{key}");
        }
    }

    #[gpui_kit::test]
    fn the_rail_becomes_a_dropdown_in_a_narrow_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-narrow");
        let (_, cx) = skins(&osu, &["a"], cx);
        cx.simulate_resize(size(px(700.), px(620.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("part-select").is_some());
        assert!(cx.debug_bounds("slot-Cursor").is_none());

        cx.simulate_resize(size(px(1080.), px(620.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("part-select").is_none());
        assert!(cx.debug_bounds("slot-Cursor").is_some());
    }

    #[gpui_kit::test]
    fn the_preview_fits_the_stage_of_a_short_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-short");
        let (view, cx) = skins(&osu, &["a"], cx);
        set_base(&view, 0, cx);
        cx.simulate_resize(size(px(900.), px(480.)));
        cx.run_until_parked();
        let preview = cx.debug_bounds("skin-picture").unwrap();
        let options = cx.debug_bounds("options").unwrap();
        // All of it in sight, above the strip, in the shape of the game.
        assert!(preview.bottom() <= options.top(), "{preview:?} {options:?}");
        assert!(preview.right() <= px(900.), "{preview:?}");
        let shape = preview.size.width / preview.size.height;
        assert!((shape - 4.0 / 3.0).abs() < 0.01, "{preview:?}");
    }

    #[gpui_kit::test]
    fn the_save_bar_stays_in_every_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-sizes");
        let (view, cx) = skins(&osu, &["a"], cx);
        set_base(&view, 0, cx);
        for mode in [Mode::NewSkin, Mode::ChangeSkin] {
            view.update(cx, |view, cx| view.set_mode(mode, cx));
            for width in [1080., 900., 760., 640.] {
                // What a window 480 tall leaves under the top bar.
                cx.simulate_resize(size(px(width), px(412.)));
                cx.run_until_parked();
                for part in ["skin-picture", "options", "save", "save-bar"] {
                    let bounds = cx.debug_bounds(part).unwrap();
                    assert!(bounds.right() <= px(width), "{part} {bounds:?} in {width}");
                    assert!(bounds.left() >= px(0.), "{part} {bounds:?}");
                    assert!(bounds.bottom() <= px(412.), "{part} {bounds:?} in {width}");
                }
            }
        }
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
        cx.simulate_resize(size(px(1080.), px(900.)));
        set_base(&view, 0, cx);
        (view, cx)
    }

    fn click(part: &'static str, cx: &mut VisualTestContext) {
        let place = cx.debug_bounds(part).expect(part).center();
        cx.simulate_click(place, Default::default());
        cx.run_until_parked();
    }

    fn take_cursor_from(view: &Entity<SkinsView>, skin: usize, cx: &mut VisualTestContext) {
        pick_for(view, Target::Group(Group::Cursor), skin, cx);
    }

    fn cursor_of(osu: &FakeOsu, skin: &str) -> String {
        std::fs::read_to_string(osu.0.join("Skins").join(skin).join("cursor.png")).unwrap()
    }

    fn set_mode(view: &Entity<SkinsView>, mode: Mode, cx: &mut VisualTestContext) {
        view.update(cx, |view, cx| view.set_mode(mode, cx));
        cx.run_until_parked();
    }

    fn name_new_skin(view: &Entity<SkinsView>, name: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            let input = view.read(cx).name.clone();
            input.update(cx, |input, cx| input.set_value(name, window, cx));
            view.update(cx, |_, cx| cx.notify());
        });
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn choosing_a_tile_swaps_the_part(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-tile");
        let (view, cx) = two_cursors(&osu, cx);
        click("slot-Cursor", cx);

        click("tile-1", cx);

        let source = view.read_with(cx, |view, _| {
            view.mix
                .source(Target::Group(Group::Cursor))
                .unwrap()
                .name
                .clone()
        });
        assert_eq!(source, "b");
        assert_eq!(value(&view, Target::Group(Group::Cursor), cx), "b");
    }

    #[gpui_kit::test]
    fn hovering_a_tile_previews_it_without_choosing(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-hover");
        let (view, cx) = two_cursors(&osu, cx);
        click("slot-Cursor", cx);

        rest_on("tile-1", cx);

        view.read_with(cx, |view, _| {
            let cursor = Target::Group(Group::Cursor);
            assert_eq!(view.preview_mix().source(cursor).unwrap().name, "b");
            assert!(!view.mix.differs(cursor), "only tried on");
        });
        cx.simulate_mouse_move(point(px(1.), px(1.)), None, Default::default());
        cx.run_until_parked();
        view.read_with(cx, |view, _| assert!(view.hover.is_none()));
    }

    /// Puts the pointer on a part and waits out the hover delay.
    fn rest_on(part: &'static str, cx: &mut VisualTestContext) {
        let place = cx.debug_bounds(part).expect(part).center();
        cx.simulate_mouse_move(place, None, Default::default());
        cx.executor().advance_clock(HOVER_DELAY);
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn sweeping_across_tiles_tries_none_on(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-sweep");
        let (view, cx) = two_cursors(&osu, cx);
        click("slot-Cursor", cx);

        let tile = cx.debug_bounds("tile-1").unwrap().center();
        cx.simulate_mouse_move(tile, None, Default::default());
        cx.run_until_parked();

        view.read_with(cx, |view, _| assert!(view.hover.is_none()));
    }

    #[gpui_kit::test]
    fn a_search_puts_back_the_skin_tried_on(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-hover-search");
        let (view, cx) = two_cursors(&osu, cx);
        click("slot-Cursor", cx);
        rest_on("tile-1", cx);

        click("strip-search", cx);
        cx.simulate_input("a");
        cx.run_until_parked();

        view.read_with(cx, |view, _| assert!(view.hover.is_none()));
    }

    #[gpui_kit::test]
    fn a_deleted_base_is_saved_as_a_new_skin(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-base-gone");
        let (view, cx) = two_cursors(&osu, cx);
        set_mode(&view, Mode::ChangeSkin, cx);
        std::fs::remove_dir_all(osu.0.join("Skins/a")).unwrap();

        view.update(cx, |view, cx| {
            view.store
                .update(cx, |store, cx| store.reload_same_folder(cx))
        });
        cx.run_until_parked();

        view.read_with(cx, |view, _| {
            assert_eq!(view.mode, Mode::NewSkin);
            assert!(view.status.as_ref().is_some_and(Result::is_err));
        });
    }

    #[gpui_kit::test]
    fn the_split_buttons_two_targets_save_to_the_right_place(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-targets");
        let (view, cx) = two_cursors(&osu, cx);
        take_cursor_from(&view, 1, cx);
        name_new_skin(&view, "c", cx);

        click("save", cx);

        assert_eq!(cursor_of(&osu, "c"), "b");
        assert_eq!(cursor_of(&osu, "a"), "a");

        set_mode(&view, Mode::ChangeSkin, cx);
        assert!(cx.debug_bounds("new-skin-name").is_none());
        take_cursor_from(&view, 1, cx);
        click("save", cx);

        assert_eq!(cursor_of(&osu, "a"), "b");
    }

    #[gpui_kit::test]
    fn random_gives_every_group_a_skin(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-random");
        let (view, cx) = two_cursors(&osu, cx);
        pick_for(&view, target("cursor"), 1, cx);

        click("random", cx);

        view.read_with(cx, |view, _| {
            // A single element chosen before gives way to its group's skin.
            assert_eq!(view.mix.elements_from_elsewhere(Group::Cursor), 0);
            for group in Group::ALL {
                assert!(view.mix.source(Target::Group(group)).is_some(), "{group:?}");
            }
        });
    }

    #[gpui_kit::test]
    fn a_search_with_no_match_says_so(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-search");
        let (_, cx) = two_cursors(&osu, cx);
        click("strip-search", cx);
        cx.simulate_input("zzz");
        cx.run_until_parked();

        assert!(cx.debug_bounds("no-match").is_some());
        assert!(cx.debug_bounds("tile-0").is_none());
    }

    #[gpui_kit::test]
    fn the_strip_draws_only_the_tiles_in_sight(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-many");
        many_skins(&osu);
        let (_, cx) = two_cursors(&osu, cx);

        assert!(cx.debug_bounds("tile-0").is_some());
        assert!(cx.debug_bounds("tile-50").is_none());
    }

    #[gpui_kit::test]
    fn changes_are_saved_into_the_skin_and_offered_to_be_undone(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-save");
        let (view, cx) = two_cursors(&osu, cx);
        set_mode(&view, Mode::ChangeSkin, cx);
        take_cursor_from(&view, 1, cx);

        click("save", cx);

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
        set_mode(&view, Mode::ChangeSkin, cx);
        take_cursor_from(&view, 1, cx);
        click("save", cx);
        take_cursor_from(&view, 1, cx);
        std::fs::remove_file(osu.0.join("Skins/b/cursor.png")).unwrap();

        click("save", cx);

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
        view.update(cx, |view, cx| view.follow_reload(cx));
        std::fs::remove_file(config).unwrap();

        // Drawing must not go to the disk for it.
        view.read_with(cx, |view, _| assert!(view.is_base_in_use()));
    }

    #[gpui_kit::test]
    fn there_is_nothing_to_save_until_something_differs(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-same");
        let (view, cx) = two_cursors(&osu, cx);
        set_mode(&view, Mode::ChangeSkin, cx);
        click("save", cx);

        // The cursor of another skin, which is then the one being changed.
        take_cursor_from(&view, 1, cx);
        view.update(cx, |view, cx| {
            view.slot = Slot::Base;
            let skin = view.store.read(cx).library.skins[1].clone();
            view.pick(skin, cx);
        });
        cx.run_until_parked();
        click("save", cx);

        assert!(!osu.0.join("data/skin-backups").exists());
        view.read_with(cx, |view, cx| {
            assert!(view.store.read(cx).notice.is_none());
        });
    }

    fn target(name: &str) -> Target {
        Target::Element(ElementId::of_image_name(name).unwrap())
    }

    /// Picks the skin of this place in the list for the slot.
    fn pick_for(view: &Entity<SkinsView>, slot: Target, skin: usize, cx: &mut VisualTestContext) {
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
    fn rows_say_where_each_part_comes_from(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-rows");
        let (view, cx) = two_cursors(&osu, cx);
        let cursor = Target::Group(Group::Cursor);
        assert_eq!(value(&view, cursor, cx), "a (base)");
        pick_for(&view, cursor, 1, cx);
        assert_eq!(value(&view, cursor, cx), "b");
    }

    #[gpui_kit::test]
    fn a_group_opens_into_elements_that_can_be_chosen_alone(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-element");
        let (view, cx) = two_cursors(&osu, cx);
        assert!(cx.debug_bounds("element-Cursor-Cursor trail").is_none());

        click("open-Cursor", cx);
        click("element-Cursor-Cursor", cx);
        click("tile-1", cx);

        view.read_with(cx, |view, _| {
            assert_eq!(view.slot, Slot::Part(target("cursor")));
        });
        assert_eq!(value(&view, target("cursor"), cx), "b");
        assert_eq!(value(&view, target("cursortrail"), cx), "a (base)");
        let group = Target::Group(Group::Cursor);
        assert_eq!(value(&view, group, cx), "1 element changed");

        set_mode(&view, Mode::ChangeSkin, cx);
        click("save", cx);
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
    fn element_rows_are_36_tall_and_stay_in_the_rail(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-element-size");
        let (view, cx) = two_cursors(&osu, cx);
        take_cursor_from(&view, 1, cx);
        click("open-Cursor", cx);

        let group = cx.debug_bounds("slot-Cursor").unwrap();
        let element = cx.debug_bounds("element-Cursor-Cursor trail").unwrap();
        assert_eq!(group.size.height, px(48.));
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
        pick_for(&view, group, 1, cx);
        assert_eq!(value(&view, target("cursor"), cx), "b");

        pick_for(&view, target("cursor"), 0, cx);

        assert_eq!(value(&view, target("cursor"), cx), "a (base)");
        assert_eq!(value(&view, target("cursortrail"), cx), "b");
        assert_eq!(value(&view, group, cx), "b, 1 element changed");

        view.update(cx, |view, cx| view.back_to_base(group, cx));
        assert_eq!(value(&view, group, cx), "a (base)");
        view.read_with(cx, |view, _| assert!(!view.mix.has_swaps()));
    }

    #[gpui_kit::test]
    fn choosing_the_group_keeps_the_element_chosen_in_it(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-element-wins");
        let (view, cx) = two_cursors(&osu, cx);
        pick_for(&view, target("cursor"), 1, cx);
        pick_for(&view, Target::Group(Group::Cursor), 0, cx);
        assert_eq!(value(&view, target("cursor"), cx), "b");

        view.update(cx, |view, cx| view.back_to_base(target("cursor"), cx));
        assert_eq!(value(&view, target("cursor"), cx), "a (base)");
        view.read_with(cx, |view, _| assert!(!view.mix.has_swaps()));
    }

    const RED: &str = "[Colours]\nCombo1: 255,0,0\nCombo2: 254,0,0\nMenuGlow: 253,0,0\n";
    const BLUE: &str = "[Colours]\nCombo1: 0,0,255\nSliderBorder: 0,0,254\n";

    /// Skins "a" and "b" with colors of their own, and Colors selected.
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
        // Tall enough for the whole studio: a click outside the strip misses.
        cx.simulate_resize(size(px(1080.), px(1600.)));
        cx.run_until_parked();
        click("slot-Colors", cx);
        (view, cx)
    }

    fn mix_colors(view: &Entity<SkinsView>, cx: &mut VisualTestContext) -> Colors {
        view.read_with(cx, |view, _| view.mix.colors().clone())
    }

    fn ini_of(osu: &FakeOsu, skin: &str) -> Colors {
        let path = osu.0.join("Skins").join(skin).join("skin.ini");
        Colors::read(&std::fs::read_to_string(path).unwrap())
    }

    fn open(view: &Entity<SkinsView>, swatch: Swatch, cx: &mut VisualTestContext) {
        cx.update(|window, cx| view.update(cx, |view, cx| view.choose_swatch(swatch, window, cx)));
        cx.run_until_parked();
    }

    /// Picks a color in the picker of this swatch.
    fn choose(view: &Entity<SkinsView>, swatch: Swatch, color: u32, cx: &mut VisualTestContext) {
        let [_, red, green, blue] = color.to_be_bytes();
        open(view, swatch, cx);
        cx.update(|window, cx| {
            let picker = view.read(cx).swatches.picker.clone();
            picker.update(cx, |picker, cx| {
                picker.pick_rgb([red, green, blue], window, cx)
            });
        });
        cx.run_until_parked();
    }

    fn glow(view: &Entity<SkinsView>, cx: &mut VisualTestContext) -> Option<Rgb> {
        mix_colors(view, cx).get(Color::MenuGlow)
    }

    /// Replaces what a field of the picker says.
    fn retype(field: &'static str, text: &str, cx: &mut VisualTestContext) {
        click(field, cx);
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input(text);
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn copying_a_skins_colors_takes_all_of_them(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-copy-colors");
        let (view, cx) = two_colored(&osu, cx);
        view.update(cx, |view, cx| {
            let skin = view.store.read(cx).library.skins[1].clone();
            view.pick(skin, cx);
        });
        cx.run_until_parked();

        assert_eq!(mix_colors(&view, cx), Colors::read(BLUE));
        view.read_with(cx, |view, _| {
            assert_eq!(view.row_value(Slot::Colors), "From b")
        });
        set_mode(&view, Mode::ChangeSkin, cx);
        click("save", cx);
        assert_eq!(ini_of(&osu, "a"), Colors::read(BLUE));
        assert_eq!(mix_colors(&view, cx), Colors::read(BLUE));
        view.read_with(cx, |view, _| {
            assert_eq!(view.row_value(Slot::Colors), "a (base)")
        });
    }

    #[gpui_kit::test]
    fn a_color_is_chosen_in_its_picker_and_goes_back_to_base(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-one-color");
        let (view, cx) = two_colored(&osu, cx);
        let glow = Swatch::Single(Color::MenuGlow);

        choose(&view, glow, 0x010203, cx);

        assert_eq!(mix_colors(&view, cx).get(Color::MenuGlow), Some([1, 2, 3]));
        click("picker-reset", cx);
        assert_eq!(mix_colors(&view, cx), Colors::read(RED));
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
        click("picker-reset", cx);

        assert_eq!(mix_colors(&view, cx), Colors::read(RED));
    }

    #[gpui_kit::test]
    fn combo_colors_are_added_and_removed_between_one_and_eight(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-combo");
        let (view, cx) = two_colored(&osu, cx);
        let count = |view: &Entity<SkinsView>, cx: &mut VisualTestContext| {
            mix_colors(view, cx).combo_shown().len()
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
        assert_eq!(mix_colors(&view, cx), Colors::read(RED));
    }

    #[gpui_kit::test]
    fn a_copy_with_fewer_combo_colors_chooses_the_last_one(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-combo-clamp");
        let (view, cx) = two_colored(&osu, cx);
        open(&view, Swatch::Combo(1), cx);

        // "b" has one combo color, "a" two.
        view.update(cx, |view, cx| {
            let b = view.store.read(cx).library.skins[1].clone();
            view.pick(b, cx);
        });
        cx.run_until_parked();

        view.read_with(cx, |view, _| {
            assert_eq!(view.swatches.chosen, Swatch::Combo(0))
        });
    }

    #[gpui_kit::test]
    fn removing_the_chosen_combo_color_chooses_the_one_before(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-combo-chosen");
        let (view, cx) = two_colored(&osu, cx);
        click("swatch-Combo2", cx);

        let place = cx.debug_bounds("swatch-Combo2").unwrap().center();
        cx.simulate_mouse_down(place, MouseButton::Right, Default::default());
        cx.run_until_parked();

        view.read_with(cx, |view, _| {
            assert_eq!(view.swatches.chosen, Swatch::Combo(0))
        });
    }

    #[gpui_kit::test]
    fn the_preview_and_a_new_skin_get_the_chosen_colors(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-preview-colors");
        let (view, cx) = two_colored(&osu, cx);
        view.update(cx, |view, cx| {
            view.osu_options = Some(Options {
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
        name_new_skin(&view, "c", cx);
        click("save", cx);
        assert_eq!(ini_of(&osu, "c").combo, [[0, 0, 255], [254, 0, 0]]);
        assert_eq!(ini_of(&osu, "a"), Colors::read(RED));
    }

    #[gpui_kit::test]
    fn choosing_a_swatch_changes_nothing_until_a_color_is_typed(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker");
        let (view, cx) = two_colored(&osu, cx);

        // Left to the combo color, so it has nothing of its own to show.
        click("swatch-SliderBall", cx);

        assert!(cx.debug_bounds("color-picker").is_some());
        assert_eq!(mix_colors(&view, cx).get(Color::SliderBall), None);
        retype("field-Hex", "#010203", cx);
        let ball = mix_colors(&view, cx).get(Color::SliderBall);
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
    fn enter_chooses_the_focused_swatch(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-keys");
        let (view, cx) = two_colored(&osu, cx);
        cx.update(|window, cx| {
            let focus = view.read(cx).swatches.focus_of(Swatch::Combo(1)).clone();
            focus.focus(window, cx);
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        view.read_with(cx, |view, _| {
            assert_eq!(view.swatches.chosen, Swatch::Combo(1))
        });
    }

    #[gpui_kit::test]
    fn pressing_another_swatch_moves_the_picker_to_it(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-move");
        let (view, cx) = two_colored(&osu, cx);
        click("swatch-MenuGlow", cx);

        click("swatch-SliderBorder", cx);
        retype("field-Hex", "#010203", cx);

        let colors = mix_colors(&view, cx);
        assert_eq!(colors.get(Color::SliderBorder), Some([1, 2, 3]));
        assert_eq!(colors.get(Color::MenuGlow), Some([253, 0, 0]));
    }

    #[gpui_kit::test]
    fn both_tabs_fit_beside_the_swatches_in_the_smallest_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-fit");
        let (_, cx) = two_colored(&osu, cx);
        cx.simulate_resize(size(px(760.), px(620.)));
        cx.run_until_parked();

        for tab in ["tab-hsl", "tab-oklch"] {
            click(tab, cx);
            let picker = cx.debug_bounds("color-picker").unwrap();
            let studio = cx.debug_bounds("options").unwrap();
            assert!(
                picker.right() <= studio.right(),
                "{tab} {picker:?} {studio:?}"
            );
            assert_eq!(picker.size.width, px(248.));
        }
    }

    #[gpui_kit::test]
    fn switching_tabs_moves_nothing(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-still");
        let (_, cx) = two_colored(&osu, cx);
        click("swatch-SliderBorder", cx);
        let hsl = cx.debug_bounds("color-picker").unwrap();

        click("tab-oklch", cx);

        assert_eq!(cx.debug_bounds("color-picker").unwrap(), hsl);
    }

    #[gpui_kit::test]
    fn the_picker_follows_a_change_made_outside_it(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-follows");
        let (view, cx) = two_colored(&osu, cx);
        choose(&view, Swatch::Single(Color::MenuGlow), 0x010203, cx);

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

        assert_eq!(mix_colors(&view, cx).combo, [[254, 0, 0]]);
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
    fn times_the_picker(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-picker-time");
        let (_, cx) = two_colored(&osu, cx);
        let median = |mut times: Vec<std::time::Duration>| {
            times.sort();
            times[times.len() / 2]
        };

        let started = std::time::Instant::now();
        click("swatch-MenuGlow", cx);
        println!("choosing a swatch: {:?}", started.elapsed());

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
            view.update(cx, |view, cx| view.follow_reload(cx));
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
        name_new_skin(&view, "c", cx);

        click("save", cx);

        assert_eq!(cursor_of(&osu, "c"), "b");
        assert_eq!(cursor_of(&osu, "a"), "a");
        assert!(!osu.0.join("data/skin-backups").exists());
    }
}
