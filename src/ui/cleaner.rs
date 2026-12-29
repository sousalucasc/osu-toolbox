//! Cleaner: frees space by deleting the files beatmaps can do without, or
//! whole beatmaps. Everything it deletes is gone for good.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState, NumberInput};
use gpui_kit::component::scroll::{ScrollableElement, Scrollbar, ScrollbarMode};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::art::Art;
use super::confirm::{self, Extra, Question, Request};
use super::map_list::{MapList, MapListEvent, Scope};
use super::split::{self, SidePanel};
use super::{clipped, count, empty, file_size, icon, panel, panel_header, thousands, NoPreview};
use crate::osu::cleaner::{self, Deleted, Kind, SetFiles};
use crate::osu::install;
use crate::store::{Library, Store, StoreEvent};

const MODES: [&str; 4] = ["osu!", "Taiko", "Catch", "Mania"];
/// More names than this would only slow the question down.
const MOST_NAMES: usize = 200;
/// The most that can be asked for in "At least".
const MOST_PLAYS: u32 = 99;
/// How far "At least" is dragged for each play.
const PIXELS_PER_PLAY: f32 = 8.0;
/// The kinds as they are grouped on the screen.
const GROUPS: [(&str, &[Kind]); 3] = [
    ("Your skin takes over", &[Kind::Skin, Kind::Hitsound]),
    ("Extras", &[Kind::Storyboard, Kind::Video, Kind::Other]),
    ("Careful", &[Kind::Background]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    /// Taking files out of beatmaps.
    Clean,
    /// Deleting whole beatmaps.
    Delete,
}

/// "At least" being dragged sideways.
struct DraggedPlays;

/// How a kind of file is shown: icon, name, what it is, and one and several of
/// them.
fn about(kind: Kind) -> (&'static str, &'static str, &'static str, [&'static str; 2]) {
    match kind {
        Kind::Skin => (
            "palette",
            "Beatmap skins",
            "Not your own skin",
            ["beatmap skin file", "beatmap skin files"],
        ),
        Kind::Hitsound => (
            "volume-2",
            "Beatmap hitsounds",
            "Not your skin's sounds",
            ["beatmap hitsound", "beatmap hitsounds"],
        ),
        Kind::Storyboard => (
            "images",
            "Storyboards",
            "Moving pictures and effects",
            ["storyboard file", "storyboard files"],
        ),
        Kind::Video => (
            "film",
            "Videos",
            "Videos behind the playfield",
            ["video", "videos"],
        ),
        Kind::Other => (
            "file-question-mark",
            "Junk files",
            "Files osu! never uses",
            ["junk file", "junk files"],
        ),
        Kind::Background => (
            "image",
            "Backgrounds",
            "Also covers in this app",
            ["background", "backgrounds"],
        ),
    }
}

/// The number typed in "At least", if it is one. More than the most is the most.
fn plays_from(text: &str) -> Option<u32> {
    let plays: u32 = text.trim().parse().ok()?;
    if plays == 0 {
        return None;
    }
    Some(plays.min(MOST_PLAYS))
}

/// Zero and other than digits can't even be typed.
fn can_be_typed(text: &str) -> bool {
    text.is_empty() || plays_from(text).is_some()
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Total {
    files: usize,
    bytes: u64,
}

/// The row that holds the screen.
const SPLIT: split::RowSpec = split::RowSpec {
    id: "cleaner",
    left: Some((SidePanel::CleanerChoices, "Choices")),
    main: split::MainPart {
        name: "Beatmaps",
        min_width: 480.0,
    },
    right: None,
};

pub struct CleanerView {
    store: Entity<Store>,
    pub list: Entity<MapList>,
    tab: Tab,
    visible: bool,
    /// The beatmaps with something to clean. `None` until the first look.
    sets: Option<Arc<Vec<SetFiles>>>,
    /// The name of each of them, in the same order.
    names: Vec<String>,
    problem: Option<String>,
    scanning: Option<Task<()>>,
    /// Finding out what a deletion takes, or deleting.
    working: Option<Task<()>>,
    chosen: [bool; Kind::ALL.len()],
    /// Beatmaps that nothing is taken from.
    kept: HashSet<PathBuf>,
    /// What each kind takes, without the kept beatmaps.
    totals: [Total; Kind::ALL.len()],
    /// Which kinds have files, in the kept beatmaps too.
    found: [bool; Kind::ALL.len()],
    /// Beatmaps with files of the chosen kinds, the biggest first.
    rows: Vec<(usize, u64)>,
    scroll: UniformListScrollHandle,
    kinds_scroll: ScrollHandle,
    filters_scroll: ScrollHandle,
    scope: Scope,
    /// The field of "At least".
    plays: Entity<InputState>,
    /// The last good number in it.
    least_plays: u32,
    /// Where "At least" was pressed, and the number it had then.
    plays_drag: Option<(Pixels, u32)>,
    _subscriptions: Vec<Subscription>,
}

impl CleanerView {
    /// Brings the list of beatmaps into view, in a window that shows one part
    /// at a time.
    pub fn show_list(cx: &mut App) {
        split::show(&SPLIT, split::Part::Main, cx);
    }

    pub fn new(
        store: Entity<Store>,
        art: Entity<Art>,
        home: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let list = cx.new(|cx| MapList::new(store.clone(), art, home, false, window, cx));
        let least_plays = 1;
        let scope = Scope {
            skip_collected: true,
            skip_played: Some(least_plays),
            ..Default::default()
        };
        list.update(cx, |list, cx| list.set_scope(scope, cx));
        let plays = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(least_plays.to_string())
                .min(1.0)
                .max(f64::from(MOST_PLAYS))
                .validate(|text, _| can_be_typed(text))
        });
        let mut chosen = [true; Kind::ALL.len()];
        // This app shows them as covers.
        chosen[Kind::Background.index()] = false;
        Self {
            _subscriptions: vec![
                cx.subscribe(&store, |this: &mut Self, _, event, cx| {
                    if let StoreEvent::Loaded = event {
                        this.sets = None;
                        this.scanning = None;
                        this.look_if_needed(cx);
                    }
                }),
                cx.subscribe(&list, |this: &mut Self, _, event, cx| {
                    if let MapListEvent::Selected = event {
                        this.show_backdrop(cx);
                    }
                    cx.notify();
                }),
                // The button says how many the list shows, after a search too.
                cx.observe(&list, |_, _, cx| cx.notify()),
                cx.subscribe_in(
                    &plays,
                    window,
                    |this, plays, event, window, cx| match event {
                        InputEvent::Change => {
                            let text = plays.read(cx).value();
                            this.set_least_plays(&text, cx);
                        }
                        // What was left in the field may not be what is used.
                        InputEvent::Blur | InputEvent::PressEnter { .. } => {
                            this.show_least_plays(window, cx)
                        }
                        InputEvent::Focus => {}
                    },
                ),
            ],
            store,
            list,
            tab: Tab::Clean,
            visible: false,
            sets: None,
            names: Vec::new(),
            problem: None,
            scanning: None,
            working: None,
            chosen,
            kept: HashSet::new(),
            totals: Default::default(),
            found: Default::default(),
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            kinds_scroll: ScrollHandle::new(),
            filters_scroll: ScrollHandle::new(),
            scope,
            plays,
            least_plays,
            plays_drag: None,
        }
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.look_if_needed(cx);
    }

    pub fn shows_beatmaps(&self) -> bool {
        self.tab == Tab::Delete
    }

    /// Handles a key that nothing else wanted. Returns whether it was used.
    pub fn key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let used = key.key == "delete" && self.shows_beatmaps();
        if used {
            self.ask_about_beatmaps(window, cx);
        }
        used
    }

    fn show_backdrop(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let selected = self.list.read(cx).selected();
        if let Some(ix) = selected.first() {
            let path = library.map_path(&library.maps[*ix]);
            self.store.update(cx, |store, cx| store.look_at(path, cx));
        }
    }

    /// Looks through the beatmaps, unless that was already done.
    fn look_if_needed(&mut self, cx: &mut Context<Self>) {
        let found = self.store.read(cx).library.osu_dir.is_some();
        if !self.visible || !found || self.sets.is_some() || self.scanning.is_some() {
            return;
        }
        let songs = self.store.read(cx).library.songs_dir.clone();
        self.scanning = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { cleaner::scan(&songs) })
                .await;
            this.update(cx, |this, cx| {
                this.scanning = None;
                match result {
                    Ok(sets) => {
                        this.problem = None;
                        this.names = names(&this.store.read(cx).library, &sets);
                        this.sets = Some(Arc::new(sets));
                    }
                    Err(error) => {
                        this.problem = Some(format!("The Songs folder can't be read: {error}"));
                        this.sets = Some(Arc::default());
                    }
                }
                this.count_up();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Updates the totals and the list after something changed.
    fn count_up(&mut self) {
        let sets = self.sets.clone().unwrap_or_default();
        self.totals = Default::default();
        self.found = Default::default();
        self.rows.clear();
        for (ix, set) in sets.iter().enumerate() {
            let kept = self.kept.contains(&set.folder);
            let mut bytes = 0;
            let mut has_chosen = false;
            for file in &set.files {
                self.found[file.kind.index()] = true;
                if !kept {
                    let total = &mut self.totals[file.kind.index()];
                    total.files += 1;
                    total.bytes += file.bytes;
                }
                if self.chosen[file.kind.index()] {
                    bytes += file.bytes;
                    has_chosen = true;
                }
            }
            if has_chosen {
                self.rows.push((ix, bytes));
            }
        }
        self.rows
            .sort_by(|a, b| (b.1, &sets[a.0].folder).cmp(&(a.1, &sets[b.0].folder)));
    }

    fn chosen_total(&self) -> Total {
        let chosen = Kind::ALL.into_iter();
        let chosen: Vec<_> = chosen.filter(|kind| self.chosen[kind.index()]).collect();
        self.total_of(&chosen)
    }

    fn total_of(&self, kinds: &[Kind]) -> Total {
        let totals = kinds.iter().map(|kind| self.totals[kind.index()]);
        totals.fold(Total::default(), |sum, total| Total {
            files: sum.files + total.files,
            bytes: sum.bytes + total.bytes,
        })
    }

    /// Whether any beatmap has files of this kind. Until the first look is over,
    /// one may.
    fn can_choose(&self, kind: Kind) -> bool {
        self.sets.is_none() || self.found[kind.index()]
    }

    /// Why the list has no beatmaps: its title and what to do.
    fn why_no_beatmaps(&self) -> (&'static str, &'static str) {
        // The list is empty, so a kind that has files is one that is not chosen.
        if !Kind::ALL.into_iter().any(|kind| self.can_choose(kind)) {
            ("All clean", "No beatmap has files of the chosen kinds.")
        } else {
            ("Nothing chosen", "Choose what to delete.")
        }
    }

    /// A kind without files stays as it was, for when it has them again.
    fn choose(&mut self, kind: Kind, on: bool, cx: &mut Context<Self>) {
        if !self.can_choose(kind) {
            return;
        }
        self.chosen[kind.index()] = on;
        self.count_up();
        cx.notify();
    }

    fn keep(&mut self, folder: PathBuf, keep: bool, cx: &mut Context<Self>) {
        if keep {
            self.kept.insert(folder);
        } else {
            self.kept.remove(&folder);
        }
        self.count_up();
        cx.notify();
    }

    /// The files of these kinds in the beatmaps that are not kept.
    fn files_of(&self, kinds: &[Kind]) -> Vec<(PathBuf, u64)> {
        let sets = self.sets.clone().unwrap_or_default();
        let sets = sets.iter().filter(|set| !self.kept.contains(&set.folder));
        sets.flat_map(|set| &set.files)
            .filter(|file| kinds.contains(&file.kind))
            .map(|file| (file.path.clone(), file.bytes))
            .collect()
    }

    /// osu! may be using the files, and would not notice they are gone.
    fn is_osu_closed(&mut self, cx: &mut Context<Self>) -> bool {
        let dir = self.store.read(cx).library.osu_dir.clone();
        let Some(dir) = dir else { return false };
        let open = install::is_running(&dir);
        if open {
            self.store.update(cx, |store, cx| {
                store.show_error(
                    "Close osu! first. The toolbox deletes the files itself, and osu! wouldn't \
                     notice they're gone.",
                    None,
                    cx,
                )
            });
        }
        !open
    }

    /// The question about deleting the files of these kinds.
    fn files_question(&self, kinds: &[Kind]) -> Question {
        let rows = kinds
            .iter()
            .map(|kind| {
                let (_, _, _, [one, many]) = about(*kind);
                let total = self.totals[kind.index()];
                (count(total.files, one, many), file_size(total.bytes))
            })
            .collect();
        let total = self.total_of(kinds);
        let how_many = count(total.files, "file", "files");
        Question {
            title: format!("Delete {how_many} forever?"),
            message: format!(
                "{how_many} inside your beatmaps will be deleted from your PC. They don't go to \
                 the Recycle Bin and can't be brought back. Your own skins, songs and \
                 difficulties stay."
            ),
            rows,
            action: format!("delete {}", file_size(total.bytes)),
        }
    }

    /// The tick that backgrounds need. `kinds` is everything chosen.
    fn backgrounds_extra(&self, kinds: &[Kind], is_everything: bool) -> Extra {
        let total = self.totals[Kind::Background.index()];
        let how_many = count(total.files, "background", "backgrounds");
        let verb = match is_everything {
            true => "Delete",
            false => "Also delete",
        };
        Extra {
            label: format!("{verb} {how_many} ({})", file_size(total.bytes)),
            question: self.files_question(kinds),
            is_everything,
        }
    }

    fn ask_about_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kinds: Vec<Kind> = Kind::ALL
            .into_iter()
            .filter(|kind| self.chosen[kind.index()] && self.totals[kind.index()].files > 0)
            .collect();
        if kinds.is_empty() || self.working.is_some() || !self.is_osu_closed(cx) {
            return;
        }
        let (backgrounds, others): (Vec<Kind>, Vec<Kind>) = kinds
            .iter()
            .copied()
            .partition(|kind| *kind == Kind::Background);
        let is_everything = others.is_empty();
        let question = match is_everything {
            true => self.files_question(&kinds),
            false => self.files_question(&others),
        };
        let has_backgrounds = !backgrounds.is_empty();
        let extra = has_backgrounds.then(|| self.backgrounds_extra(&kinds, is_everything));
        let mut files = self.files_of(&others);
        let background_files = self.files_of(&backgrounds);
        let view = cx.entity();
        let request = Request {
            question,
            extra,
            run: Box::new(move |with_backgrounds, _, cx| {
                if with_backgrounds {
                    files.extend(background_files);
                }
                view.update(cx, |this, cx| {
                    let songs = this.store.read(cx).library.songs_dir.clone();
                    let run = move || cleaner::delete_files(&songs, &files);
                    this.delete(run, Vec::new(), cx);
                });
            }),
        };
        confirm::ask(request, window, cx);
    }

    fn ask_about_beatmaps(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let selected = self.list.read(cx).selected();
        if selected.is_empty() || self.working.is_some() || !self.is_osu_closed(cx) {
            return;
        }
        let maps: Vec<_> = selected.iter().map(|ix| &library.maps[*ix]).collect();
        let paths: Vec<PathBuf> = maps.iter().map(|map| library.map_path(map)).collect();
        let mut rows: Vec<_> = maps
            .iter()
            .take(MOST_NAMES)
            .map(|map| {
                let mode = MODES.get(usize::from(map.mode)).copied();
                let name = format!("{} [{}]", map.title, map.difficulty);
                (name, mode.unwrap_or_default().to_owned())
            })
            .collect();
        if maps.len() > MOST_NAMES {
            let more = thousands(maps.len() - MOST_NAMES);
            rows.push((format!("and {more} more"), String::new()));
        }
        let collected = library.collected();
        let in_collections = maps
            .iter()
            .filter(|map| collected.contains(&map.md5))
            .count();

        self.working = Some(cx.spawn_in(window, async move |this, cx| {
            let songs = library.songs_dir.clone();
            let (plan, paths) = cx
                .background_spawn(async move { (cleaner::plan(&songs, &paths), paths) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.working = None;
                cx.notify();
                let how_many = count(paths.len(), "difficulty", "difficulties");
                let mut message = format!(
                    "{how_many} will be deleted from your PC. They don't go to the Recycle Bin \
                     and can't be brought back."
                );
                if !plan.folders.is_empty() {
                    message += &format!(
                        " {} no other difficulty, so the song and everything else goes too.",
                        match plan.folders.len() {
                            1 => "1 beatmap has".to_owned(),
                            n => format!("{} beatmaps have", thousands(n)),
                        }
                    );
                }
                if in_collections > 0 {
                    message += &format!(" {} in your collections.", are(in_collections));
                }
                let view = cx.entity();
                let request = Request {
                    question: Question {
                        title: format!("Delete {how_many} forever?"),
                        message,
                        rows,
                        action: format!("delete {}", file_size(plan.bytes())),
                    },
                    extra: None,
                    run: Box::new(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            let songs = this.store.read(cx).library.songs_dir.clone();
                            let chosen = paths.clone();
                            let run = move || cleaner::delete_difficulties(&songs, &chosen);
                            this.delete(run, paths, cx);
                        });
                    }),
                };
                confirm::ask(request, window, cx);
            })
            .ok();
        }));
        cx.notify();
    }

    /// Deletes in the background, then looks again. `difficulties` are the
    /// ones that osu! will still list for a while.
    fn delete(
        &mut self,
        run: impl FnOnce() -> Deleted + Send + 'static,
        difficulties: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        // osu! may have been opened while the question was on the screen.
        if self.working.is_some() || !self.is_osu_closed(cx) {
            return;
        }
        self.store
            .update(cx, |store, cx| store.show_progress("Deleting…", cx));
        let record = self.store.read(cx).library.deleted_maps_file();
        self.working = Some(cx.spawn(async move |this, cx| {
            let beatmaps = difficulties.len();
            let deleted = cx
                .background_spawn(async move {
                    let deleted = run();
                    if !difficulties.is_empty() {
                        // Without it, they only stay in the list until osu! is open.
                        let _ = cleaner::gone::add(&record, &difficulties);
                    }
                    deleted
                })
                .await;
            this.update(cx, |this, cx| {
                this.working = None;
                let (text, all) = what_happened(&deleted, beatmaps);
                this.store.update(cx, |store, cx| {
                    match all {
                        true => store.show_info(text, None, cx),
                        false => store.show_error(text, None, cx),
                    }
                    if beatmaps > 0 {
                        store.reload(cx);
                    }
                });
                this.sets = None;
                this.look_if_needed(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Uses the number in "At least". Anything else keeps the last one.
    fn set_least_plays(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(plays) = plays_from(text) else {
            return;
        };
        if plays == self.least_plays {
            return;
        }
        self.least_plays = plays;
        if self.scope.skip_played.is_some() {
            let scope = Scope {
                skip_played: Some(plays),
                ..self.scope
            };
            self.set_scope(scope, cx);
        }
    }

    fn show_least_plays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let plays = self.least_plays.to_string();
        self.plays
            .update(cx, |input, cx| input.set_value(plays, window, cx));
    }

    fn drag_least_plays(&mut self, pointer: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, plays)) = self.plays_drag else {
            return;
        };
        let steps = (f32::from(pointer - from) / PIXELS_PER_PLAY) as i32;
        let plays = plays.saturating_add_signed(steps).clamp(1, MOST_PLAYS);
        if plays != self.least_plays {
            self.set_least_plays(&plays.to_string(), cx);
            self.show_least_plays(window, cx);
        }
    }

    fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.scope = scope;
        self.list.update(cx, |list, cx| list.set_scope(scope, cx));
        cx.notify();
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |id: &'static str, label: &'static str, tab: Tab| {
            Button::new(id)
                .flex_1()
                .label(label)
                .selected(self.tab == tab)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    cx.notify();
                }))
        };
        div().flex_shrink_0().p_3().child(
            ButtonGroup::new("cleaner-tabs")
                .w_full()
                .outline()
                .child(tab("tab-clean", "Clean beatmaps", Tab::Clean))
                .child(tab("tab-delete", "Delete beatmaps", Tab::Delete)),
        )
    }

    fn render_kind(&self, kind: Kind, cx: &mut Context<Self>) -> impl IntoElement {
        let (icon_name, label, hint, _) = about(kind);
        let can = self.can_choose(kind);
        let on = can && self.chosen[kind.index()];
        let total = self.totals[kind.index()];
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        h_flex()
            .id(label)
            .px_3()
            .py_2()
            .gap_3()
            .rounded(theme.radius)
            .when(!can, |el| el.opacity(0.5))
            .when(can, |el| el.cursor_pointer())
            .when(on, |el| el.bg(theme.list_active))
            .when(can && !on, |el| el.hover(|s| s.bg(theme.list_hover)))
            .child(
                Checkbox::new((label, 0usize))
                    .accessibility_label(label)
                    .checked(on)
                    .disabled(!can)
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        cx.stop_propagation();
                        this.choose(kind, *on, cx)
                    })),
            )
            .child(
                icon(icon_name)
                    .size_4()
                    .text_color(if on { theme.primary } else { muted }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(label))
                    .child(clipped((label, 1usize), hint).text_xs().text_color(muted)),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .items_end()
                    .child(file_size(total.bytes))
                    .child(div().text_xs().text_color(muted).child(count(
                        total.files,
                        "file",
                        "files",
                    ))),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let on = !this.chosen[kind.index()];
                this.choose(kind, on, cx)
            }))
    }

    fn render_delete(
        &self,
        id: &'static str,
        label: String,
        can: bool,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        Button::new(id)
            .debug_selector(move || id.into())
            .danger()
            .w_full()
            .icon(icon("trash"))
            .label(label)
            .loading(self.working.is_some())
            .disabled(!can || self.working.is_some())
            .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
    }

    fn render_file_choices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let total = self.chosen_total();
        let groups: Vec<_> = GROUPS
            .into_iter()
            .map(|(heading, kinds)| {
                let kinds: Vec<_> = kinds
                    .iter()
                    .map(|kind| self.render_kind(*kind, cx).into_any_element())
                    .collect();
                v_flex()
                    .gap_1()
                    .child(group_heading(heading, cx))
                    .children(kinds)
            })
            .collect();
        let label = match total.files {
            0 => "Nothing to delete".to_owned(),
            _ => format!("Delete {}", file_size(total.bytes)),
        };
        let button = self
            .render_delete(
                "delete-files",
                label,
                total.files > 0,
                Self::ask_about_files,
                cx,
            )
            .into_any_element();
        v_flex()
            .flex_1()
            .min_h_0()
            .child(scrolling(
                v_flex().id("kinds").px_2().gap_4().children(groups),
                &self.kinds_scroll,
            ))
            .child(
                v_flex()
                    .flex_shrink_0()
                    .p_4()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Your own skins, songs and difficulties are never touched."),
                    )
                    .child(button),
            )
    }

    /// One beatmap, with what it would lose.
    fn render_set(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let sets = self.sets.clone().unwrap_or_default();
        let (ix, bytes) = self.rows[row];
        let set = &sets[ix];
        let kept = self.kept.contains(&set.folder);
        let mut counts = [0; Kind::ALL.len()];
        for file in &set.files {
            counts[file.kind.index()] += 1;
        }
        let parts: Vec<String> = Kind::ALL
            .into_iter()
            .filter(|kind| self.chosen[kind.index()] && counts[kind.index()] > 0)
            .map(|kind| {
                let (_, _, _, [one, many]) = about(kind);
                count(counts[kind.index()], one, many)
            })
            .collect();
        let note = match kept {
            true => "Kept as it is".to_owned(),
            false => parts.join(" · "),
        };
        let name = self.names[ix].clone();
        let (folder, shown) = (set.folder.clone(), set.folder.clone());
        let theme = cx.theme();
        let content = h_flex()
            .id(row)
            .h(px(46.))
            .pl_3()
            .pr_2()
            .gap_3()
            .rounded(theme.radius)
            .when(!kept, |el| el.bg(theme.secondary))
            .child(
                Checkbox::new(("clean", row))
                    .accessibility_label(format!("Clean {name}"))
                    .checked(!kept)
                    .on_click(cx.listener(move |this, clean: &bool, _, cx| {
                        this.keep(folder.clone(), !clean, cx)
                    })),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        clipped(("name", row), name)
                            .font_weight(FontWeight::MEDIUM)
                            .when(kept, |el| el.text_color(theme.muted_foreground)),
                    )
                    .child(
                        clipped(("note", row), note)
                            .text_xs()
                            .text_color(theme.muted_foreground),
                    ),
            )
            .child(div().flex_shrink_0().child(file_size(bytes)))
            .child(
                Button::new(("folder", row))
                    .ghost()
                    .small()
                    .icon(icon("folder-open"))
                    .accessibility_label("Show in folder")
                    .tooltip("Show in folder")
                    .on_click(move |_, _, cx| cx.reveal_path(&shown)),
            );
        div()
            .w_full()
            .h(px(50.))
            .px_2()
            .child(content)
            .into_any_element()
    }

    fn render_sets(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let card = panel(cx).size_full();
        if self.store.read(cx).library.osu_dir.is_none() && !self.store.read(cx).loading {
            return card.child(empty(
                "folder-open",
                "The osu! folder was not found",
                "Choose it in the message below.",
                cx,
            ));
        }
        if let Some(problem) = &self.problem {
            return card.child(empty("triangle-alert", "Nothing to show", problem, cx));
        }
        if self.sets.is_none() {
            return card.child(empty(
                "hard-drive",
                "Looking through your beatmaps…",
                "",
                cx,
            ));
        }
        if self.rows.is_empty() {
            let (title, hint) = self.why_no_beatmaps();
            return card.child(empty("sparkles", title, hint, cx));
        }
        let note = format!(
            "{}, the biggest first. Uncheck one to keep it as it is.",
            count(self.rows.len(), "beatmap", "beatmaps")
        );
        card.child(panel_header("What gets deleted", note, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "sets",
                            self.rows.len(),
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                range.map(|row| this.render_set(row, cx)).collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
    }

    fn render_mode(&self, mode: usize, maps: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.scope.modes[mode];
        let label = MODES[mode];
        let theme = cx.theme();
        let toggle = move |this: &mut Self, cx: &mut Context<Self>| {
            let mut scope = this.scope;
            scope.modes[mode] = !scope.modes[mode];
            this.set_scope(scope, cx);
        };
        h_flex()
            .id(label)
            .px_3()
            .py_2()
            .gap_3()
            .rounded(theme.radius)
            .cursor_pointer()
            .when(on, |el| el.bg(theme.list_active))
            .when(!on, |el| el.hover(|s| s.bg(theme.list_hover)))
            .child(
                Checkbox::new((label, 0usize))
                    .accessibility_label(label)
                    .checked(on)
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        cx.stop_propagation();
                        toggle(this, cx)
                    })),
            )
            .child(div().flex_1().child(label))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(thousands(maps)),
            )
            .on_click(cx.listener(move |this, _, _, cx| toggle(this, cx)))
    }

    /// The switches that leave beatmaps out of the list, and "At least".
    fn render_hide(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let knows_scores = self.store.read(cx).library.knows_scores();
        let hides_played = knows_scores && self.scope.skip_played.is_some();
        let collections = Switch::new("skip-collected")
            .label("Beatmaps in collections")
            .checked(self.scope.skip_collected)
            .on_click(cx.listener(|this, on: &bool, _, cx| {
                let scope = Scope {
                    skip_collected: *on,
                    ..this.scope
                };
                this.set_scope(scope, cx);
            }));
        let played = Switch::new("skip-played")
            .label("Beatmaps you play")
            .checked(hides_played)
            .disabled(!knows_scores)
            .on_click(cx.listener(|this, on: &bool, _, cx| {
                let scope = Scope {
                    skip_played: on.then_some(this.least_plays),
                    ..this.scope
                };
                this.set_scope(scope, cx);
            }));
        let least_plays = self.render_least_plays(hides_played, cx).into_any_element();
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_1()
            .child(group_heading("Hide", cx))
            .child(div().px_3().py_1().child(collections))
            .child(div().px_3().py_1().child(played))
            .child(least_plays)
            .when(!knows_scores, |el| {
                el.child(
                    div()
                        .px_3()
                        .text_xs()
                        .text_color(muted)
                        .child("Your scores can't be read, so played beatmaps can't be hidden"),
                )
            })
    }

    /// "At least [1] plays", under the switch it belongs to.
    fn render_least_plays(&self, on: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let words = div()
            .id("at-least")
            .debug_selector(|| "at-least".into())
            .child("At least")
            .when(on, |el| {
                el.cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, _| {
                            // Dragging leaves the keyboard where it is.
                            window.prevent_default();
                            this.plays_drag = Some((event.position.x, this.least_plays));
                        }),
                    )
                    .on_drag(DraggedPlays, |_, _, _, cx| cx.new(|_| NoPreview))
                    .on_drag_move(cx.listener(
                        |this, event: &DragMoveEvent<DraggedPlays>, window, cx| {
                            this.drag_least_plays(event.event.position.x, window, cx)
                        },
                    ))
            });
        let number = NumberInput::new(&self.plays)
            .small()
            .disabled(!on)
            .accessibility_label("Least plays that hide a beatmap");
        h_flex()
            // In line with the name of the switch.
            .pl(px(56.))
            .pr_3()
            .py_1()
            .gap_2()
            .when(!on, |el| el.text_color(cx.theme().muted_foreground))
            .child(words)
            .child(div().w(px(104.)).child(number))
            .child("plays")
    }

    fn render_beatmap_choices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut counts = [0; MODES.len()];
        for map in self.store.read(cx).library.maps.iter() {
            if let Some(count) = counts.get_mut(usize::from(map.mode)) {
                *count += 1;
            }
        }
        let modes: Vec<_> = counts
            .into_iter()
            .enumerate()
            .map(|(mode, maps)| self.render_mode(mode, maps, cx).into_any_element())
            .collect();
        let modes = v_flex()
            .gap_1()
            .child(group_heading("Show only these modes", cx))
            .children(modes);
        let hide = self.render_hide(cx).into_any_element();
        let selected = self.list.read(cx).selected().len();
        let label = match selected {
            0 => "Select beatmaps to delete".to_owned(),
            n => format!("Delete {}", count(n, "difficulty", "difficulties")),
        };
        let button = self
            .render_delete(
                "delete-beatmaps",
                label,
                selected > 0,
                Self::ask_about_beatmaps,
                cx,
            )
            .into_any_element();
        let list = self.list.read(cx);
        let select_all = Button::new("select-all")
            .outline()
            .w_full()
            .label(format!(
                "Select all {} in the list",
                thousands(list.shown())
            ))
            .disabled(!list.can_select_all(cx))
            .on_click(
                cx.listener(|this, _, _, cx| this.list.update(cx, |list, cx| list.select_all(cx))),
            );
        let muted = cx.theme().muted_foreground;
        v_flex()
            .flex_1()
            .min_h_0()
            .child(scrolling(
                v_flex()
                    .id("filters")
                    .px_2()
                    .gap_4()
                    .child(modes)
                    .child(hide),
                &self.filters_scroll,
            ))
            .child(
                v_flex()
                    .flex_shrink_0()
                    .p_4()
                    .gap_3()
                    .child(div().text_xs().text_color(muted).child(
                        "Click, Ctrl+click and Shift+click select. A beatmap with no difficulty \
                         left is deleted with its song.",
                    ))
                    .child(select_all)
                    .child(button),
            )
    }
}

/// The small name over a group of choices.
fn group_heading(label: &'static str, cx: &App) -> Div {
    div()
        .px_3()
        .pb_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

/// Fills the space left and scrolls, with a scrollbar that shows there is more.
fn scrolling(content: Stateful<Div>, scroll: &ScrollHandle) -> Div {
    let content = content.size_full().overflow_y_scroll().track_scroll(scroll);
    let scrollbar = Scrollbar::vertical(scroll).mode(ScrollbarMode::Always);
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .child(content)
        .child(div().absolute().inset_0().child(scrollbar))
}

/// Artist and title of each beatmap, or the name of its folder if osu! doesn't
/// list it. Many folders are only a number.
fn names(library: &Library, sets: &[SetFiles]) -> Vec<String> {
    let key = |folder: &Path| folder.to_string_lossy().replace('\\', "/").to_lowercase();
    let maps = library.maps.iter();
    let known: HashMap<String, _> = maps
        .map(|map| (key(Path::new(map.folder.trim())), map))
        .collect();
    let name = |set: &SetFiles| {
        let inside = set.folder.strip_prefix(&library.songs_dir);
        let map = inside.ok().and_then(|folder| known.get(&key(folder)));
        match map {
            Some(map) => format!("{} - {}", map.artist, map.title),
            None => {
                let folder = set.folder.file_name().unwrap_or_default();
                folder.to_string_lossy().into_owned()
            }
        }
    };
    sets.iter().map(name).collect()
}

fn are(n: usize) -> String {
    match n {
        1 => "1 of them is".to_owned(),
        _ => format!("{} of them are", thousands(n)),
    }
}

/// What to tell the player, and whether everything went.
fn what_happened(deleted: &Deleted, beatmaps: usize) -> (String, bool) {
    let freed = file_size(deleted.bytes);
    if deleted.failed.is_empty() {
        let text = match beatmaps {
            0 => format!(
                "Deleted {}. {freed} freed",
                count(deleted.files, "file", "files")
            ),
            n => format!(
                "Deleted {}. {freed} freed. Press F5 in osu!'s song select to update it",
                count(n, "difficulty", "difficulties")
            ),
        };
        return (text, true);
    }
    let names: Vec<_> = deleted
        .failed
        .iter()
        .take(3)
        .map(|(path, _)| path.file_name().unwrap_or_default().to_string_lossy())
        .collect();
    let rest = match deleted.failed.len() - names.len() {
        0 => String::new(),
        n => format!(" and {} more", thousands(n)),
    };
    let text = format!(
        "{freed} freed, but {} couldn't be deleted: {}{rest}. {}",
        thousands(deleted.failed.len()),
        names.join(", "),
        deleted.failed[0].1
    );
    (text, false)
}

impl Render for CleanerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = self.render_tabs(cx).into_any_element();
        let (choices, content) = match self.tab {
            Tab::Clean => (
                self.render_file_choices(cx).into_any_element(),
                self.render_sets(cx).into_any_element(),
            ),
            Tab::Delete => (
                self.render_beatmap_choices(cx).into_any_element(),
                self.list.clone().into_any_element(),
            ),
        };
        let choices = panel(cx).size_full().child(tabs).child(choices);
        split::row(&SPLIT).left(choices).main(content)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use gpui_kit::{AppContext, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};

    use super::{what_happened, Art, CleanerView, Deleted, Kind, Scope, Store, Tab};
    use crate::osu::osu_db::Beatmap;
    use crate::store::tests::FakeOsu;
    use crate::store::Library;
    use crate::ui::confirm::{Confirm, HOLD_TIME};

    struct Window {
        view: Entity<CleanerView>,
        confirm: Entity<Confirm>,
    }

    impl gpui_kit::Render for Window {
        fn render(
            &mut self,
            _: &mut gpui_kit::Window,
            _: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            use gpui_kit::{ParentElement, Styled};
            let content = gpui_kit::div().size_full().relative();
            content.child(self.view.clone()).child(self.confirm.clone())
        }
    }

    fn write(path: PathBuf, content: &[u8]) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    /// Two beatmaps: one with osu! and taiko, and one with taiko only.
    fn cleaner<'a>(
        osu: &FakeOsu,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<CleanerView>,
        Entity<Confirm>,
        PathBuf,
        &'a mut VisualTestContext,
    ) {
        let songs = osu.0.join("Songs");
        let source = b"[General]\r\nAudioFilename: a.mp3\r\n[Events]\r\n0,0,\"bg.jpg\",0,0\r\n";
        let maps = [("both", "osu", 0), ("both", "taiko", 1), ("one", "only", 1)];
        let maps = maps.map(|(folder, name, mode)| {
            write(songs.join(folder).join(format!("{name}.osu")), source);
            Beatmap {
                md5: name.into(),
                artist: "Artist".into(),
                title: name.into(),
                folder: folder.into(),
                file: format!("{name}.osu"),
                mode,
                ..Default::default()
            }
        });
        for folder in ["both", "one"] {
            for file in ["a.mp3", "bg.jpg", "v.avi", "soft-hitclap.wav"] {
                write(songs.join(folder).join(file), &[0; 1000]);
            }
        }
        let mut library = Library::with_maps(maps.into());
        library.songs_dir = songs.clone();
        library.osu_dir = Some(osu.0.clone());
        library.data_dir = osu.0.join("data");
        let mut store: Store = osu.store();
        store.library = Arc::new(library);
        cx.update(gpui_kit::init);
        let store = cx.new(|_| store);
        let art = cx.new(|_| Art::default());
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let confirm = Confirm::shared(store.clone(), window, cx);
            let home = cx.focus_handle();
            let view = cx.new(|cx| CleanerView::new(store, art, home, window, cx));
            made = Some((view.clone(), confirm.clone()));
            Window { view, confirm }
        });
        let (view, confirm) = made.unwrap();
        view.update(cx, |view, cx| view.set_visible(true, cx));
        cx.run_until_parked();
        (view, confirm, songs, cx)
    }

    fn hold(cx: &mut VisualTestContext) {
        let button = cx.debug_bounds("hold-to-delete").unwrap().center();
        cx.simulate_mouse_down(button, MouseButton::Left, Modifiers::default());
        cx.executor().advance_clock(HOLD_TIME);
        cx.run_until_parked();
    }

    fn files(folder: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let mut names: Vec<_> = entries
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[gpui_kit::test]
    fn deletes_the_chosen_files_after_the_hold(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("cleaner-files");
        let (view, confirm, songs, cx) = cleaner(&osu, cx);
        view.update(cx, |view, cx| {
            assert!(view.names.contains(&"Artist - only".to_owned()));
            assert_eq!(view.totals[Kind::Video.index()].files, 2);
            assert_eq!(view.chosen_total().bytes, 4000, "backgrounds are not in it");
            view.keep(songs.join("one"), true, cx);
            view.choose(Kind::Hitsound, false, cx);
            assert_eq!(view.chosen_total().bytes, 1000);
        });
        view.update_in(cx, |view, window, cx| view.ask_about_files(window, cx));
        cx.run_until_parked();
        assert!(confirm.read_with(cx, |confirm, _| confirm.is_open()));
        assert_eq!(files(&songs.join("both")).len(), 6, "only asked so far");

        hold(cx);

        assert_eq!(
            files(&songs.join("both")),
            [
                "a.mp3",
                "bg.jpg",
                "osu.osu",
                "soft-hitclap.wav",
                "taiko.osu"
            ]
        );
        assert_eq!(files(&songs.join("one")).len(), 5);
        view.update(cx, |view, cx| {
            let notice = view.store.read(cx).notice.clone().unwrap();
            assert_eq!(notice.text, "Deleted 1 file. 0.1 MB freed");
            // It looked again.
            view.keep(songs.join("one"), false, cx);
            assert_eq!(view.totals[Kind::Video.index()].files, 1);
        });
    }

    #[gpui_kit::test]
    fn deletes_beatmaps_by_mode(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("cleaner-maps");
        let (view, _, songs, cx) = cleaner(&osu, cx);
        view.update_in(cx, |view, window, cx| {
            view.tab = Tab::Delete;
            let scope = Scope {
                modes: [false, true, false, false],
                ..view.scope
            };
            view.set_scope(scope, cx);
            view.list.update(cx, |list, cx| list.select_all(cx));
            assert_eq!(view.list.read(cx).selected().len(), 2);
            view.ask_about_beatmaps(window, cx);
        });
        cx.run_until_parked();
        assert!(songs.join("one").exists(), "only asked so far");

        hold(cx);

        // The taiko beatmap is gone whole; the other one lost a difficulty.
        assert!(!songs.join("one").exists());
        assert_eq!(
            files(&songs.join("both")),
            ["a.mp3", "bg.jpg", "osu.osu", "soft-hitclap.wav", "v.avi"]
        );
    }

    #[gpui_kit::test]
    fn a_kind_without_files_cant_be_chosen(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("cleaner-empty-kind");
        let (view, _, songs, cx) = cleaner(&osu, cx);
        view.update(cx, |view, cx| {
            assert!(!view.can_choose(Kind::Storyboard));
            view.choose(Kind::Storyboard, false, cx);
            assert!(view.chosen[Kind::Storyboard.index()], "nothing changed");

            // Only kinds without files are left chosen.
            view.choose(Kind::Video, false, cx);
            view.choose(Kind::Hitsound, false, cx);
            assert_eq!(view.why_no_beatmaps().0, "Nothing chosen");
        });

        write(songs.join("both").join("story.osb"), b"[Events]\r\n");
        view.update(cx, |view, cx| {
            view.sets = None;
            // Still looking.
            assert!(view.can_choose(Kind::Storyboard));
            view.look_if_needed(cx);
        });
        cx.run_until_parked();

        view.update(cx, |view, cx| {
            assert!(view.can_choose(Kind::Storyboard));
            assert_eq!(view.chosen_total().files, 1, "chosen as before");
            view.choose(Kind::Storyboard, false, cx);
            assert_eq!(view.chosen_total().files, 0);
        });
    }

    #[gpui_kit::test]
    fn a_kind_stays_chosen_while_all_its_beatmaps_are_kept(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("cleaner-all-kept");
        let (view, _, _, cx) = cleaner(&osu, cx);
        view.update(cx, |view, _| {
            view.kept = view
                .sets
                .iter()
                .flat_map(|sets| sets.iter())
                .map(|set| set.folder.clone())
                .collect();
            view.count_up();
            assert_eq!(view.chosen_total().files, 0);
            assert!(view.can_choose(Kind::Video));
            assert!(!view.can_choose(Kind::Storyboard));
        });
    }

    #[gpui_kit::test]
    fn backgrounds_need_their_own_tick(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("cleaner-backgrounds");
        let (view, _, songs, cx) = cleaner(&osu, cx);
        view.update(cx, |view, cx| {
            view.choose(Kind::Hitsound, false, cx);
            view.choose(Kind::Background, true, cx);
        });
        let ask = |cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, cx| view.ask_about_files(window, cx));
            cx.run_until_parked();
        };
        let tick = |cx: &mut VisualTestContext| {
            let tick = cx.debug_bounds("confirm-extra").expect("the tick").center();
            cx.simulate_click(tick, Modifiers::default());
            cx.run_until_parked();
        };

        ask(cx);
        hold(cx);
        assert!(!songs.join("one").join("v.avi").exists());
        assert!(songs.join("one").join("bg.jpg").exists());

        // Only the backgrounds are left, so there is nothing without the tick.
        ask(cx);
        hold(cx);
        assert!(songs.join("one").join("bg.jpg").exists());
        let button = cx.debug_bounds("hold-to-delete").unwrap().center();
        cx.simulate_mouse_up(button, MouseButton::Left, Modifiers::default());
        tick(cx);
        hold(cx);
        assert!(!songs.join("one").join("bg.jpg").exists());
        assert!(!songs.join("both").join("bg.jpg").exists());
    }

    #[gpui_kit::test]
    fn the_tick_takes_the_backgrounds_along(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("cleaner-backgrounds-ticked");
        let (view, _, songs, cx) = cleaner(&osu, cx);
        view.update(cx, |view, cx| view.choose(Kind::Background, true, cx));
        view.update_in(cx, |view, window, cx| view.ask_about_files(window, cx));
        cx.run_until_parked();
        let tick = cx.debug_bounds("confirm-extra").expect("the tick").center();
        cx.simulate_click(tick, Modifiers::default());
        cx.run_until_parked();
        hold(cx);
        assert_eq!(
            files(&songs.join("one")),
            ["a.mp3", "only.osu"],
            "the backgrounds went with the rest"
        );
    }

    #[gpui_kit::test]
    fn a_nonsense_number_of_plays_keeps_the_last_one(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("cleaner-plays");
        let (view, _, _, cx) = cleaner(&osu, cx);
        view.update(cx, |view, cx| {
            for text in ["3", "", "0", "abc"] {
                view.set_least_plays(text, cx);
            }
            assert_eq!(view.scope.skip_played, Some(3));
            view.set_least_plays("250", cx);
            assert_eq!(view.scope.skip_played, Some(99));
        });
    }

    #[test]
    fn tells_what_was_deleted() {
        let mut deleted = Deleted {
            files: 3,
            bytes: 2 << 30,
            failed: vec![],
        };
        assert_eq!(
            what_happened(&deleted, 0),
            ("Deleted 3 files. 2.0 GB freed".to_owned(), true)
        );
        deleted.failed = ["a", "b", "c", "d"]
            .map(|name| (name.into(), std::io::Error::other("in use")))
            .into();
        assert_eq!(
            what_happened(&deleted, 0),
            (
                "2.0 GB freed, but 4 couldn't be deleted: a, b, c and 1 more. in use".to_owned(),
                false
            )
        );
    }

    #[gpui_kit::test]
    fn the_delete_buttons_stay_in_every_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("cleaner-sizes");
        let (view, _, _, cx) = cleaner(&osu, cx);
        for (tab, button) in [
            (Tab::Clean, "delete-files"),
            (Tab::Delete, "delete-beatmaps"),
        ] {
            view.update(cx, |view, cx| {
                view.tab = tab;
                cx.notify();
            });
            for width in [1080., 900., 760., 640.] {
                // What a window 480 tall leaves under the top bar.
                cx.simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(412.)));
                cx.run_until_parked();
                let bounds = cx.debug_bounds(button).unwrap();
                assert!(bounds.bottom() <= gpui_kit::px(412.), "{button} {bounds:?}");
                assert!(bounds.right() <= gpui_kit::px(width), "{button} {bounds:?}");
            }
        }
    }
}
