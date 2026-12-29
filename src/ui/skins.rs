//! Skins: choose a base, swap parts for those of other skins, and either
//! create the mix as a new skin or save it into the base.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::skin_preview::SkinPreview;
use super::split::{self, SidePanel};
use super::{clipped, count, empty, icon, panel, panel_header, tab_stop};
use crate::osu::install;
use crate::osu::skin::change::save_changes;
use crate::osu::skin::element::Group;
use crate::osu::skin::{self, Skin, Target};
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

/// What is being chosen: the base (`None`), a group or an element.
type Slot = Option<Target>;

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
        None if mode == Mode::ChangeSkin => ("Skin to change", "layers"),
        None => ("Base skin", "layers"),
        Some(Target::Group(group)) => group_label(group),
        Some(Target::Element(id)) => (id.element().label, group_label(id.element().group).1),
    }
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
    base: Option<Arc<Skin>>,
    swaps: Vec<(Target, Arc<Skin>)>,
    slot: Slot,
    /// A skin is being created or saved.
    writing: bool,
    list_focus: FocusHandle,
    status: Option<Result<String, String>>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl SkinsView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("New skin name"));
        let subscriptions = vec![
            cx.subscribe(&store, |this: &mut Self, _, event, cx| {
                if let StoreEvent::Loaded = event {
                    this.keep_existing(cx);
                }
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
            base: None,
            swaps: Vec::new(),
            slot: None,
            writing: false,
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
        self.base = self.base.as_ref().and_then(find);
        self.swaps = self
            .swaps
            .iter()
            .filter_map(|(part, old)| Some((*part, find(old)?)))
            .collect();
        if let Some(dir) = self.store.read(cx).library.osu_dir.clone() {
            self.options = Some(Options::read(&dir));
            self.volume = effect_volume(&dir);
        }
        if self.base.is_none() {
            self.base = self.current_skin(cx);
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

    /// The skin the player uses in osu!.
    fn current_skin(&self, cx: &App) -> Option<Arc<Skin>> {
        let library = &self.store.read(cx).library;
        let name = install::option(library.osu_dir.as_ref()?, "Skin")?;
        library.skins.iter().find(|s| s.name == name).cloned()
    }

    fn is_current(&self, cx: &App) -> bool {
        let dir = |skin: Option<&Arc<Skin>>| skin.map(|s| s.dir.clone());
        dir(self.base.as_ref()) == dir(self.current_skin(cx).as_ref())
    }

    /// Keeps the preview playing what is chosen.
    fn update_preview(&self, cx: &mut Context<Self>) {
        if let (Some(base), Some(options)) = (&self.base, self.options) {
            let sources = Sources::new(base, |part| self.swap(part).cloned());
            self.preview.update(cx, |preview, cx| {
                preview.show(sources, options, self.volume, cx)
            });
        }
    }

    /// Another section is about to open.
    pub fn leave(&self, cx: &mut Context<Self>) {
        self.preview.update(cx, |preview, cx| preview.leave(cx));
    }

    fn swap(&self, part: Target) -> Option<&Arc<Skin>> {
        self.swaps
            .iter()
            .find(|(p, _)| *p == part)
            .map(|(_, skin)| skin)
    }

    /// The skin each part of the result comes from.
    fn source(&self, slot: Slot) -> Option<&Arc<Skin>> {
        slot.and_then(|part| self.swap(part)).or(self.base.as_ref())
    }

    fn pick(&mut self, skin: Arc<Skin>, cx: &mut Context<Self>) {
        if self.slot == Some(Target::Group(Group::Sounds)) {
            self.preview.update(cx, |preview, _| preview.try_sound());
        }
        self.status = None;
        match self.slot {
            None => self.base = Some(skin),
            Some(part) => {
                self.swaps.retain(|(p, _)| *p != part);
                // Choosing the base itself is the same as not swapping.
                if self.base.as_ref().is_none_or(|base| base.dir != skin.dir) {
                    self.swaps.push((part, skin));
                }
            }
        }
        cx.notify();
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

    /// The swaps that make the result differ from the base.
    fn changes(&self) -> impl Iterator<Item = &(Target, Arc<Skin>)> {
        let base = self.base.as_ref().map(|base| &base.dir);
        let swaps = self.swaps.iter();
        swaps.filter(move |(_, skin)| Some(&skin.dir) != base)
    }

    fn can_save(&self, cx: &App) -> bool {
        !self.writing && !self.store.read(cx).is_restoring_skin() && self.changes().next().is_some()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let (Some(dir), Some(skin)) = (library.osu_dir.clone(), self.base.clone()) else {
            return;
        };
        if !self.can_save(cx) {
            return;
        }
        let swaps: Vec<_> = self.changes().cloned().collect();
        let backups = library.data_dir.join("skin-backups");
        let name = skin.name.clone();
        self.store
            .update(cx, |store, cx| store.withdraw_skin_undo(cx));
        self.writing = true;
        self.status = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let swaps: Vec<_> = swaps.iter().map(|(part, skin)| (*part, &**skin)).collect();
                    let backup = save_changes(&skin, &swaps, &backups)?;
                    Ok::<_, std::io::Error>((backup, install::is_running(&dir)))
                })
                .await;
            this.update(cx, |this, cx| {
                this.writing = false;
                match result {
                    Ok((backup, osu_is_open)) => {
                        this.swaps.clear();
                        let mut done = format!("Saved changes to {name}.");
                        // osu! only says which skin is in use when it closes,
                        // so this is said whenever it is open.
                        if osu_is_open {
                            done.push_str(
                                " osu! shows the change after you pick the skin again or restart it.",
                            );
                        }
                        this.store
                            .update(cx, |store, cx| store.skin_changed(done, backup, cx));
                    }
                    Err(e) => {
                        this.status = Some(Err(format!("Could not save the changes: {e}")));
                        this.store.update(cx, |store, cx| store.reload_same_folder(cx));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let (Some(dir), Some(base)) = (library.osu_dir.clone(), self.base.clone()) else {
            return;
        };
        let name = self.name.read(cx).value().trim().to_owned();
        let swaps = self.swaps.clone();
        self.writing = true;
        self.status = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let label = name.clone();
            let result = cx
                .background_spawn(async move {
                    let swaps: Vec<_> = swaps.iter().map(|(part, skin)| (*part, &**skin)).collect();
                    skin::mix(&dir, &name, &base, &swaps)
                })
                .await;
            this.update(cx, |this, cx| {
                this.writing = false;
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

    fn render_slot(&self, slot: Slot, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, icon_name) = slot_label(slot, self.mode);
        let active = self.slot == slot;
        let swapped = slot.and_then(|part| self.swap(part));
        let value = match (slot, swapped, &self.base) {
            (_, Some(skin), _) => skin.name.clone(),
            (None, _, Some(base)) => base.name.clone(),
            (None, _, None) => "Choose from the list".to_owned(),
            (Some(_), None, _) => "Same as base".to_owned(),
        };
        let theme = cx.theme();
        tab_stop(div().id(label), cx)
            .debug_selector(move || format!("slot-{label}"))
            .role(Role::Button)
            .aria_label(format!("{label}: {value}"))
            .aria_selected(active)
            .flex()
            .items_center()
            .h(px(52.))
            .px_3()
            .gap_3()
            .rounded(theme.radius)
            .cursor_pointer()
            .when(active, |el| el.bg(theme.list_active))
            .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
            .child(
                icon(icon_name)
                    .size_4()
                    .flex_shrink_0()
                    .text_color(if active {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    }),
            )
            .child(
                v_flex().flex_1().min_w_0().child(label).child(
                    clipped((label, 1usize), value)
                        .text_xs()
                        .text_color(if swapped.is_some() {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        }),
                ),
            )
            .children(slot.filter(|_| swapped.is_some()).map(|part| {
                Button::new("undo")
                    .ghost()
                    .small()
                    .icon(icon("rotate-ccw"))
                    .accessibility_label("Back to base")
                    .tooltip("Back to base")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.swaps.retain(|(p, _)| *p != part);
                        this.status = None;
                        cx.notify();
                    }))
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.slot = slot;
                this.scroll_to_choice(cx);
                split::show(&SPLIT, split::Part::Main, cx);
                cx.notify();
            }))
    }

    fn render_skin(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.store.read(cx).library.skins[ix].clone();
        let active = self.source(self.slot).is_some_and(|s| s.dir == skin.dir);
        let slot = self.slot;
        let theme = cx.theme();
        let detail = slot.map(|part| match skin.count(part) {
            0 => "Uses the osu! default".to_owned(),
            n => count(n, "file", "files"),
        });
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
            .map(|el| match self.base {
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
                        self.source(Some(Target::Group(Group::Score)))
                            .into_iter()
                            .flat_map(|s| (0..=9).filter_map(|digit| s.score_number(digit)))
                            .map(|path| picture(path, 26.)),
                    ),
            )
    }

    /// What the button under the preview will do.
    fn effect_hint(&self) -> Option<String> {
        let base = self.base.as_ref()?;
        Some(match self.mode {
            Mode::NewSkin => "Makes a new skin. Your skins aren't changed.".to_owned(),
            Mode::ChangeSkin => format!(
                "Changes are saved into {}. A backup is kept first, and Undo puts it back.",
                base.name
            ),
        })
    }

    /// What is still missing, or what has been chosen so far.
    fn next_step_hint(&self, has_name: bool) -> Option<String> {
        match (self.mode, &self.base) {
            (Mode::NewSkin, None) => Some("First, choose the base skin from the list.".to_owned()),
            (Mode::ChangeSkin, None) => {
                Some("First, choose the skin to change from the list.".to_owned())
            }
            (Mode::NewSkin, Some(_)) if !has_name => Some("Give the new skin a name.".to_owned()),
            (Mode::NewSkin, Some(_)) => Some(match self.swaps.len() {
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
                    .loading(self.writing)
                    .disabled(self.writing || self.base.is_none() || !has_name)
                    .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
            )
    }

    fn render_change_controls(&self, cx: &mut Context<Self>) -> Div {
        h_flex().justify_end().child(
            Button::new("save")
                .debug_selector(|| "save-changes".into())
                .primary()
                .label("Save changes")
                .loading(self.writing)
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
        None => vec![
            first(&["hitcircleoverlay", "hitcircle"]),
            skin.circle_number(1),
            first(&["cursor"]),
        ],
        Some(Target::Group(group)) => return group_thumbnails(skin, group),
        Some(Target::Element(id)) => vec![skin.picture(id)],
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

impl Render for SkinsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_preview(cx);
        let total = self.store.read(cx).library.skins.len();
        let slots: Vec<_> = [None]
            .into_iter()
            .chain(Group::ALL.map(|group| Some(Target::Group(group))))
            .map(|slot| self.render_slot(slot, cx).into_any_element())
            .collect();
        let result = self.render_result(cx).into_any_element();
        let mode_switch = self.render_mode_switch(cx).into_any_element();
        let reset = Button::new("reset")
            .outline()
            .label("Start over")
            .disabled(self.swaps.is_empty() && self.is_current(cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.base = this.current_skin(cx);
                this.swaps.clear();
                this.slot = None;
                this.status = None;
                cx.notify();
            }));
        let list = if total == 0 {
            empty(
                "palette",
                "No skins found",
                "The osu! Skins folder is empty.",
                cx,
            )
            .into_any_element()
        } else {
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
        };
        let mix = panel(cx)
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
            );
        let choices = panel(cx)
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
            );
        split::row(&SPLIT).left(mix).main(choices).right(result)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use gpui_kit::base::Root;
    use gpui_kit::{
        div, px, size, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled,
        TestAppContext, VisualTestContext, Window,
    };

    use super::{Mode, SkinsView};
    use crate::osu::skin::element::Group;
    use crate::osu::skin::Target;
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
        for _ in 0..20 {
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
            let base = view.read_with(cx, |view, _| view.base.clone());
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
            view.slot = Some(Target::Group(Group::HitCircles));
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
            view.base = Some(view.store.read(cx).library.skins[0].clone());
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
            view.base = Some(view.store.read(cx).library.skins[0].clone());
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
            view.base = Some(view.store.read(cx).library.skins[0].clone());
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
            view.slot = Some(Target::Group(Group::Cursor));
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
            assert!(view.swaps.is_empty());
            let notice = view.store.read(cx).notice.clone().unwrap();
            assert_eq!(notice.text, "Saved changes to a.");
            assert!(notice.undo.is_some());
        });
        assert!(osu.0.join("data/skin-backups/a").is_dir());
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
            view.slot = None;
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
