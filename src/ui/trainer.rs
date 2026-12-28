//! Trainer: adjusts a beatmap's difficulty, speed and orientation and creates
//! a new difficulty.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme, Disableable, Selectable, Sizable, WindowExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::art::{Art, Size};
use super::confirm::{self, Request};
use super::details::Cover;
use super::map_list::{MapList, MapListEvent};
use super::split::{self, SidePanel};
use super::{clipped, duration, empty, icon, number, panel, star_pill};
use crate::osu::beatmap_file::{self, ar_at_rate, od_at_rate, Changes, Difficulty, DT};
use crate::osu::import::{self, Created};
use crate::osu::live::{Live, Picked, Watcher};
use crate::osu::made_difficulty;
use crate::osu::made_songs::{self, Leftover, Moved};
use crate::osu::osu_db::Beatmap;
use crate::osu::remix::Mirror;
use crate::store::{Store, StoreEvent};
use crate::trash::SystemTrash;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    Ar,
    Od,
    Cs,
    Hp,
}

impl Setting {
    const ALL: [Setting; 4] = [Setting::Ar, Setting::Od, Setting::Cs, Setting::Hp];

    fn label(self) -> (&'static str, &'static str) {
        match self {
            Setting::Ar => ("AR", "Approach rate"),
            Setting::Od => ("OD", "Accuracy required"),
            Setting::Cs => ("CS", "Circle size"),
            Setting::Hp => ("HP", "Health drain"),
        }
    }

    /// DT takes the AR and OD past 10.
    fn max(self) -> f32 {
        match self {
            Setting::Ar | Setting::Od => 11.0,
            Setting::Cs | Setting::Hp => 10.0,
        }
    }

    fn of(self, d: &Difficulty) -> f32 {
        match self {
            Setting::Ar => d.ar,
            Setting::Od => d.od,
            Setting::Cs => d.cs,
            Setting::Hp => d.hp,
        }
    }

    fn set(self, d: &mut Difficulty, value: f32) {
        match self {
            Setting::Ar => d.ar = value,
            Setting::Od => d.od = value,
            Setting::Cs => d.cs = value,
            Setting::Hp => d.hp = value,
        }
    }
}

/// How often to check whether there is something to follow.
const IDLE: Duration = Duration::from_millis(300);
/// osu! may still be writing a new beatmap, so it is read a few times.
const READS: usize = 5;

/// What is read from the chosen beatmap's file.
struct MapFile {
    path: PathBuf,
    source: String,
}

struct Chosen {
    /// What changes start from: the original of `picked`, if this app made it.
    map: Beatmap,
    picked: Beatmap,
    /// `picked` was made here, from a difficulty that is not there anymore.
    original_gone: bool,
    original: Difficulty,
    file: Option<MapFile>,
    original_stars: Option<f32>,
    new_stars: Option<f32>,
}

impl Chosen {
    /// The folder matters because the same beatmap can be in two of them.
    fn is_picked(&self, map: &Beatmap) -> bool {
        let identity = |m: &Beatmap| (m.md5.clone(), m.folder.clone(), m.file.clone());
        identity(&self.picked) == identity(map)
    }
}

enum Status {
    Created(String),
    Failed(String),
}

pub struct TrainerView {
    store: Entity<Store>,
    art: Entity<Art>,
    pub list: Entity<MapList>,
    cover: Cover,
    chosen: Option<Chosen>,
    changes: Changes,
    sliders: [Entity<SliderState>; 4],
    rate_slider: Entity<SliderState>,
    status: Option<Status>,
    /// A difficulty being created, which takes a while with a new song.
    create_task: Option<Task<()>>,
    /// Replacing the task cancels the previous calculation.
    stars_task: Option<Task<()>>,
    /// Whether this is the open screen. osu! is only read while it is.
    visible: bool,
    /// Whether to open what is picked in osu!'s song select.
    following: bool,
    live: Live,
    /// The last beatmap picked in osu!. Only a different one is opened, so
    /// choosing another one here is not undone.
    picked: Option<Picked>,
    /// A beatmap was sent here, so what osu! has now must not replace it.
    keep_chosen: bool,
    open_task: Option<Task<()>>,
    /// Looking for leftover songs, then moving the chosen ones to the trash.
    cleanup_task: Option<Task<()>>,
    /// Whether it is still looking, which is when the button waits.
    searching: bool,
    _follow: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl TrainerView {
    pub fn new(
        store: Entity<Store>,
        art: Entity<Art>,
        home: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let list = cx.new(|cx| MapList::new(store.clone(), art.clone(), home, true, window, cx));
        let sliders =
            Setting::ALL.map(|s| cx.new(|_| SliderState::new().min(0.0).max(s.max()).step(0.1)));
        let rate_slider = cx.new(|_| SliderState::new().min(0.5).max(2.0).step(0.05));

        let mut subscriptions = vec![
            cx.subscribe_in(&store, window, |this, _, event, window, cx| {
                if let StoreEvent::Train(map) = event {
                    this.keep_chosen = true;
                    this.choose((**map).clone(), window, cx);
                    this.list.update(cx, |list, cx| list.reveal(&map.md5, cx));
                }
            }),
            cx.subscribe_in(&list, window, |this, list, event, window, cx| {
                let selected = list.read(cx).selected();
                let library = this.store.read(cx).library.clone();
                if let (MapListEvent::Selected, [ix]) = (event, &selected[..]) {
                    let map = &library.maps[*ix];
                    let is_open = |c: &Chosen| c.picked.md5 == map.md5;
                    if !this.chosen.as_ref().is_some_and(is_open) {
                        // What osu! has is older than this choice, even if it
                        // was not seen yet.
                        this.keep_chosen |= this.picked.is_none();
                        this.choose(map.clone(), window, cx);
                    }
                }
            }),
            cx.observe(&art, |_, _, cx| cx.notify()),
            cx.subscribe_in(&rate_slider, window, |this, _, event, window, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                this.set_rate((value.end() * 100.0).round() / 100.0, window, cx);
            }),
        ];
        for (setting, slider) in Setting::ALL.into_iter().zip(&sliders) {
            subscriptions.push(cx.subscribe_in(
                slider,
                window,
                move |this, _, event, window, cx| {
                    let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                    let value = (value.end() * 10.0).round() / 10.0;
                    this.set_setting(setting, value, window, cx);
                },
            ));
        }

        Self {
            store,
            art,
            list,
            cover: Cover::new(Size::Cover),
            chosen: None,
            changes: Changes::none(
                Difficulty {
                    ar: 0.0,
                    od: 0.0,
                    cs: 0.0,
                    hp: 0.0,
                },
                0,
            ),
            sliders,
            rate_slider,
            status: None,
            create_task: None,
            stars_task: None,
            visible: false,
            following: true,
            live: Live::Searching,
            picked: None,
            keep_chosen: false,
            open_task: None,
            cleanup_task: None,
            searching: false,
            _follow: Self::follow(window, cx),
            _subscriptions: subscriptions,
        }
    }

    /// Keeps an eye on osu! for as long as the screen exists.
    fn follow(window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            let mut watcher = Watcher::new();
            loop {
                let Ok(osu_dir) = this.update(cx, |this, cx| {
                    let library = &this.store.read(cx).library;
                    library.osu_dir.clone().filter(|_| this.is_following())
                }) else {
                    return;
                };
                let mut delay = IDLE;
                if let Some(osu_dir) = osu_dir {
                    let live;
                    (watcher, live) = cx
                        .background_spawn(async move {
                            let live = watcher.poll(&osu_dir);
                            (watcher, live)
                        })
                        .await;
                    delay = watcher.delay();
                    let seen = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                        this.seen(live, window, cx)
                    };
                    if this.update_in(cx, seen).is_err() {
                        return;
                    }
                }
                cx.background_executor().timer(delay).await;
            }
        })
    }

    fn is_following(&self) -> bool {
        self.visible && self.following
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        self.live = Live::Searching;
        if self.open_task.take().is_some() {
            // It may not have finished opening, so it starts over next time.
            self.picked = None;
        }
    }

    fn set_following(&mut self, following: bool, cx: &mut Context<Self>) {
        self.following = following;
        self.live = Live::Searching;
        // Turning it on opens what osu! has now, even if it was seen before.
        self.picked = None;
        self.keep_chosen = false;
        self.open_task = None;
        cx.notify();
    }

    /// Looks for songs no difficulty uses anymore, and asks what to do with them.
    fn clean_up_songs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = true;
        self.cleanup_task = Some(cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_spawn(async { made_songs::search(&made_songs::record_file()) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.searching = false;
                this.cleanup_task = None;
                this.ask_to_clean_up(found, window, cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn ask_to_clean_up(
        &mut self,
        found: Vec<Leftover>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if found.is_empty() {
            window.open_alert_dialog(cx, |alert, _, _| {
                alert
                    .title("No leftover songs")
                    .description("Every song the toolbox made is still used by a difficulty.")
            });
            return;
        }
        let view = cx.entity();
        let total: u64 = found.iter().map(|song| song.bytes).sum();
        let rows = found
            .iter()
            .map(|song| {
                let name = format!("{} · {}", song.title, song.file_name);
                (name, megabytes(song.bytes))
            })
            .collect();
        let request = Request {
            title: format!("Move {} to the trash?", count_songs(found.len())),
            message: format!(
                "{} no difficulty uses anymore. They go to the trash, so the space is free once \
                 you empty it.",
                count_songs(found.len())
            ),
            rows,
            action: format!("move {} to the trash", megabytes(total)),
            run: Box::new(move |_, cx| {
                view.update(cx, |this, cx| this.move_to_trash(found, cx));
            }),
        };
        confirm::ask(request, window, cx);
    }

    fn move_to_trash(&mut self, chosen: Vec<Leftover>, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let paths = chosen
            .iter()
            .map(|song| song.path.clone())
            .collect::<Vec<_>>();
        self.cleanup_task = Some(cx.spawn(async move |this, cx| {
            let moved = cx
                .background_spawn(async move {
                    made_songs::move_to_trash(&made_songs::record_file(), &paths, &SystemTrash)
                })
                .await;
            let (text, all_moved) = trashed_message(&moved, &chosen);
            store.update(cx, |store, cx| match all_moved {
                true => store.show_info(text, None, cx),
                false => store.show_error(text, None, cx),
            });
            this.update(cx, |this, _| this.cleanup_task = None).ok();
        }));
    }

    fn seen(&mut self, live: Live, window: &mut Window, cx: &mut Context<Self>) {
        // It may have been turned off while osu! was being read.
        if !self.is_following() {
            return;
        }
        if self.live != live {
            self.live = live.clone();
            cx.notify();
        }
        if let Live::SongSelect(Some(picked)) = live {
            let keep = std::mem::take(&mut self.keep_chosen);
            if self.picked.as_ref() != Some(&picked) {
                self.picked = Some(picked.clone());
                if !keep {
                    self.open(picked, window, cx);
                }
            }
        }
    }

    /// Opens what was picked in osu!, which may not be in `osu!.db` yet.
    fn open(&mut self, picked: Picked, window: &mut Window, cx: &mut Context<Self>) {
        self.open_task = None;
        let library = self.store.read(cx).library.clone();
        let path = library.songs_dir.join(&picked.folder).join(&picked.file);
        let known = library.map(&picked.md5).map(|ix| &library.maps[ix]);
        if let Some(map) = known.filter(|map| library.map_path(map) == path) {
            self.show(map.clone(), window, cx);
            return;
        }
        let md5 = picked.md5.clone();
        self.open_task = Some(cx.spawn_in(window, async move |this, cx| {
            let mut map = Err(std::io::ErrorKind::NotFound.into());
            for _ in 0..READS {
                let (path, picked) = (path.clone(), picked.clone());
                let read = async move {
                    let bytes = std::fs::read(path)?;
                    beatmap_file::describe(&bytes, &picked.folder, &picked.file)
                };
                map = cx.background_spawn(read).await;
                if map.as_ref().is_ok_and(|map| map.md5 == md5) {
                    break;
                }
                cx.background_executor().timer(IDLE).await;
            }
            this.update_in(cx, |this, window, cx| {
                this.open_task = None;
                match map {
                    // If it is still not the same, it was edited outside osu!.
                    Ok(map) => this.show(map, window, cx),
                    Err(e) => this.fail_to_open(&e, cx),
                }
            })
            .ok();
        }));
    }

    /// Closes the previous beatmap too, so that it is not changed by mistake.
    fn fail_to_open(&mut self, error: &std::io::Error, cx: &mut Context<Self>) {
        self.stars_task = None;
        self.chosen = None;
        self.status = Some(Status::Failed(format!(
            "The beatmap picked in osu! could not be read: {error}"
        )));
        self.list.update(cx, |list, cx| list.clear_selection(cx));
        cx.notify();
    }

    fn show(&mut self, map: Beatmap, window: &mut Window, cx: &mut Context<Self>) {
        let md5 = map.md5.clone();
        // Choosing it again would lose the changes made to it.
        if !self.chosen.as_ref().is_some_and(|c| c.is_picked(&map)) {
            self.choose(map, window, cx);
        }
        self.list.update(cx, |list, cx| list.reveal(&md5, cx));
    }

    fn choose(&mut self, picked: Beatmap, window: &mut Window, cx: &mut Context<Self>) {
        self.open_task = None;
        let library = self.store.read(cx).library.clone();
        let made = library.original_of(&picked);
        let original_gone = made.is_none()
            && picked.made_here
            && made_difficulty::recipe(&picked.difficulty).is_some();
        let (map, recipe) = match made {
            Some((original, recipe)) => (original.clone(), Some(recipe)),
            None => (picked.clone(), None),
        };
        let original = Difficulty {
            ar: map.ar,
            od: map.od,
            cs: map.cs,
            hp: map.hp,
        }
        // Some files have more than osu! allows.
        .limited(3);
        let unchanged = Changes::none(original, map.mode);
        let start = match &recipe {
            Some(recipe) => recipe.changes(original, map.mode),
            None => unchanged,
        };
        let path = library.map_path(&map);
        self.cover.set(Some(path.clone()));
        self.store
            .update(cx, |store, cx| store.look_at(path.clone(), cx));
        self.status = None;
        self.chosen = Some(Chosen {
            map,
            picked,
            original_gone,
            original,
            file: None,
            original_stars: None,
            new_stars: None,
        });
        self.set_changes(start, window, cx);

        self.stars_task = Some(cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    let source = std::fs::read_to_string(&path)?;
                    let stars = beatmap_file::stars(&source, false);
                    std::io::Result::Ok((MapFile { path, source }, stars))
                })
                .await;
            this.update(cx, |this, cx| {
                match (loaded, &mut this.chosen) {
                    (Ok((file, stars)), Some(chosen)) => {
                        chosen.file = Some(file);
                        chosen.original_stars = stars;
                        chosen.new_stars = stars;
                        // The sliders may have moved while the file was being read.
                        if this.changes != unchanged {
                            this.update_stars(cx);
                        }
                    }
                    (Err(e), _) => {
                        this.status =
                            Some(Status::Failed(format!("Could not read the beatmap: {e}")))
                    }
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn set_setting(
        &mut self,
        setting: Setting,
        value: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut changes = self.changes;
        setting.set(&mut changes.difficulty, value);
        let limited = changes.difficulty.limited(changes.mode);
        if limited != changes.difficulty {
            // Not every mode goes past 10, so the slider goes back.
            changes.difficulty = limited;
            self.set_changes(changes, window, cx);
        } else if (setting.of(&self.changes.difficulty) - value).abs() > 0.001 {
            self.changes = changes;
            self.status = None;
            self.update_stars(cx);
        }
    }

    fn set_changes(&mut self, changes: Changes, window: &mut Window, cx: &mut Context<Self>) {
        self.changes = changes;
        for (setting, slider) in Setting::ALL.into_iter().zip(&self.sliders) {
            slider.update(cx, |slider, cx| {
                slider.set_value(setting.of(&changes.difficulty), window, cx)
            });
        }
        self.rate_slider
            .update(cx, |slider, cx| slider.set_value(changes.rate, window, cx));
        self.status = None;
        self.update_stars(cx);
    }

    /// The AR and OD go along, so that it feels like the same beatmap. The
    /// ones that were changed by hand stay.
    fn set_rate(&mut self, rate: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = &self.chosen else { return };
        let mut changes = self.changes;
        if (changes.rate - rate).abs() < 0.001 {
            return;
        }
        let before = chosen.original.at_rate(changes.rate, chosen.map.mode);
        let after = chosen.original.at_rate(rate, chosen.map.mode);
        for setting in [Setting::Ar, Setting::Od] {
            if (setting.of(&changes.difficulty) - setting.of(&before)).abs() < 0.001 {
                setting.set(&mut changes.difficulty, setting.of(&after));
            }
        }
        changes.rate = rate;
        self.set_changes(changes, window, cx);
    }

    fn update_stars(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(source) = self
            .chosen
            .as_ref()
            .and_then(|c| c.file.as_ref())
            .map(|f| f.source.clone())
        else {
            return;
        };
        let changes = self.changes;
        self.stars_task = Some(cx.spawn(async move |this, cx| {
            // Waits for the slider to rest for a moment before recalculating.
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let stars = cx
                .background_spawn(async move {
                    let source = beatmap_file::retune(&source, &changes, "");
                    beatmap_file::stars(&source, changes.needs_dt())
                })
                .await;
            this.update(cx, |this, cx| {
                if let Some(chosen) = &mut this.chosen {
                    chosen.new_stars = stars;
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn version(&self, chosen: &Chosen) -> Option<String> {
        let changes = self.changes.describe(&chosen.original);
        (!changes.is_empty()).then(|| format!("{} ({changes})", chosen.map.difficulty))
    }

    /// The name of the difficulty to create. `None` when there is nothing to
    /// create: no changes, or the ones of the difficulty that was picked.
    fn new_version(&self, chosen: &Chosen) -> Option<String> {
        self.version(chosen)
            .filter(|name| *name != chosen.picked.difficulty)
    }

    /// What the footer says while there is nothing to report.
    fn footer_note(&self, chosen: &Chosen) -> String {
        if let Some(name) = self.new_version(chosen) {
            return format!("Will create [{name}]. The original beatmap stays the same.");
        }
        let note = if self.version(chosen).is_some() {
            "This is the difficulty you opened. Change a value to create another one."
        } else if chosen.original_gone {
            "The original of this difficulty is gone, so changes start from this one."
        } else {
            "Change a value to create a new difficulty."
        };
        note.to_owned()
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let Some(chosen) = &self.chosen else { return };
        let (Some(file), Some(version)) = (&chosen.file, self.new_version(chosen)) else {
            return;
        };
        if self.create_task.is_some() {
            return;
        }
        let (path, title, changes) = (file.path.clone(), chosen.map.title.clone(), self.changes);
        let library = self.store.read(cx).library.clone();
        self.status = None;
        self.create_task = Some(cx.spawn(async move |this, cx| {
            let original = path.clone();
            let name = version.clone();
            let created = cx
                .background_spawn(async move {
                    let osu_dir = library.osu_dir.as_deref();
                    let record = made_songs::record_file();
                    import::create(
                        osu_dir,
                        &library.songs_dir,
                        &original,
                        &changes,
                        &name,
                        &record,
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                this.create_task = None;
                let file = this.chosen.as_ref().and_then(|c| c.file.as_ref());
                // Another beatmap may be open by now.
                let name = if file.is_some_and(|file| file.path == path) {
                    format!("[{version}]")
                } else {
                    format!("{title} [{version}]")
                };
                this.status = Some(match created {
                    Ok(Created::Added) => Status::Created(format!("Added {name} to osu!.")),
                    Ok(Created::Sent) => {
                        Status::Created(format!("Sent {name} to osu!, which has not added it yet."))
                    }
                    Ok(Created::Written) => Status::Created(format!(
                        "Created {name}. In osu!, press F5 in song select."
                    )),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        Status::Failed(format!("You already created {name}."))
                    }
                    Err(e) => Status::Failed(format!("Could not create {name}: {e}")),
                });
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn render_clean_up(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if self.searching {
            "Searching…"
        } else {
            "Clean up songs"
        };
        Button::new("clean-up-songs")
            .ghost()
            .small()
            .icon(icon("trash"))
            .label(label)
            .loading(self.searching)
            .disabled(self.searching)
            .on_click(cx.listener(|this, _, window, cx| this.clean_up_songs(window, cx)))
    }

    fn render_follow(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let found = self.store.read(cx).library.osu_dir.is_some();
        let note = match &self.live {
            _ if !self.following => "Turn on to open what you pick in osu!'s song select",
            _ if !found => "The osu! folder was not found",
            Live::Closed => "osu! is not open",
            Live::Blocked => "osu! can't be read. Choose a beatmap in the list instead",
            Live::Searching => "Looking for osu!…",
            Live::Elsewhere => "Connected. Waiting for song select",
            Live::SongSelect(None) => "Connected. Waiting for a beatmap",
            Live::SongSelect(Some(_)) => "Connected. Opens what you pick in song select",
        };
        let theme = cx.theme();
        panel(cx).flex_shrink_0().child(
            h_flex()
                .h(px(44.))
                .px_5()
                .gap_4()
                .child(
                    Switch::new("follow")
                        .label("Follow osu!")
                        .checked(self.following)
                        .on_click(
                            cx.listener(|this, on: &bool, _, cx| this.set_following(*on, cx)),
                        ),
                )
                .child(
                    clipped("follow-note", note)
                        .flex_1()
                        .text_xs()
                        .text_color(theme.muted_foreground),
                )
                .child(self.render_clean_up(cx)),
        )
    }

    fn render_banner(&mut self, window: &Window, cx: &mut App) -> impl IntoElement {
        let art = self.art.clone();
        let cover = self.cover.render(&art, window, cx);
        let (title, note) = match &self.chosen {
            Some(Chosen { map, .. }) => (
                map.title.clone(),
                format!("{} · {} · {}", map.artist, map.difficulty, map.creator),
            ),
            None => Default::default(),
        };
        div()
            .relative()
            .h(px(160.))
            .flex_shrink_0()
            .overflow_hidden()
            .rounded_t(px(10.))
            .bg(cx.theme().secondary)
            .child(cover)
            // Darkens the image so the text stays readable.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_t(px(10.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(black().opacity(0.1), 0.),
                        linear_color_stop(black().opacity(0.88), 1.),
                    )),
            )
            .child(
                v_flex()
                    .absolute()
                    .bottom_4()
                    .left_5()
                    .right_5()
                    .text_color(white())
                    .child(
                        clipped("banner-title", title)
                            .text_2xl()
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(clipped("banner-note", note)),
            )
    }

    fn render_setting(&self, ix: usize, chosen: &Chosen, cx: &App) -> impl IntoElement {
        let setting = Setting::ALL[ix];
        let (short, long) = setting.label();
        let (value, original) = (
            setting.of(&self.changes.difficulty),
            setting.of(&chosen.original),
        );
        let slider = Slider::new(&self.sliders[ix]).accessibility_label(long);
        let changed = (value - original).abs() > 0.001;
        let old = changed.then(|| number(original));
        row(short, long, slider, cx).child(new_value(old, number(value), cx))
    }

    fn render_rate(&self, cx: &App) -> impl IntoElement {
        let (short, long) = ("Speed", "Song and beatmap");
        let slider = Slider::new(&self.rate_slider).accessibility_label(short);
        let old = self.changes.has_rate().then(|| "1x".to_owned());
        row(short, long, slider, cx).child(new_value(old, format!("{}x", self.changes.rate), cx))
    }

    fn render_options(&self, chosen: &Chosen, cx: &mut Context<Self>) -> impl IntoElement {
        let mirror = self.changes.mirror;
        let changed = |this: &mut Self, cx: &mut Context<Self>| {
            this.status = None;
            cx.notify();
        };
        h_flex()
            .flex_wrap()
            .gap_x_8()
            .gap_y_3()
            // In the other modes it would change nothing or break the beatmap.
            .when(chosen.map.mode == 0, |el| {
                let choices = Mirror::ALL.map(|choice| {
                    Button::new(choice.label())
                        .label(choice.label())
                        .selected(choice == mirror)
                });
                el.child(
                    h_flex()
                        .gap_4()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("Mirror"))
                        .child(
                            ButtonGroup::new("mirror")
                                .small()
                                .outline()
                                .children(choices)
                                .on_click(cx.listener(move |this, picked: &Vec<usize>, _, cx| {
                                    if let Some(ix) = picked.first() {
                                        this.changes.mirror = Mirror::ALL[*ix];
                                        changed(this, cx);
                                    }
                                })),
                        ),
                )
            })
            .child(
                Switch::new("pitch")
                    .label("Pitch follows the speed")
                    .checked(self.changes.pitch)
                    .disabled(!self.changes.has_rate())
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        this.changes.pitch = *on;
                        changed(this, cx);
                    })),
            )
    }

    fn render_summary(&self, chosen: &Chosen, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let item = |label: &str, value: AnyElement| {
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(label.to_owned()),
                )
                .child(h_flex().h(px(22.)).gap_2().child(value))
        };
        let stars = match (chosen.original_stars, chosen.new_stars) {
            (Some(old), Some(new)) if (old - new).abs() >= 0.005 => h_flex()
                .gap_2()
                .child(star_pill(old))
                .child(
                    icon("arrow-right")
                        .size_3()
                        .text_color(theme.muted_foreground),
                )
                .child(star_pill(new))
                .into_any_element(),
            (_, Some(new)) => star_pill(new).into_any_element(),
            _ => div().child("—").into_any_element(),
        };
        let (map, rate) = (&chosen.map, self.changes.rate);
        let bpm = map.bpm * rate;
        let length = (map.length_secs as f32 / rate).round();
        let changed = |old: String, new: String| {
            if old == new {
                return new.into_any_element();
            }
            h_flex()
                .gap_2()
                .child(div().text_color(theme.muted_foreground).child(old))
                .child(
                    icon("arrow-right")
                        .size_3()
                        .text_color(theme.muted_foreground),
                )
                .child(new)
                .into_any_element()
        };
        h_flex()
            .items_start()
            .flex_wrap()
            .gap_x_8()
            .gap_y_3()
            .child(item("Stars", stars))
            .child(item(
                "BPM",
                changed(format!("{:.0}", map.bpm), format!("{bpm:.0}")),
            ))
            .child(item(
                "Length",
                changed(duration(map.length_secs), duration(length as u32)),
            ))
            .when(map.mode == 0 && !self.changes.needs_dt(), |el| {
                el.child(item(
                    "Played with DT",
                    format!(
                        "AR {} · OD {} · {:.0} BPM",
                        number(ar_at_rate(self.changes.difficulty.ar, DT)),
                        number(od_at_rate(self.changes.difficulty.od, DT, 0)),
                        bpm * DT
                    )
                    .into_any_element(),
                ))
            })
    }

    fn render_presets(&self, chosen: &Chosen, cx: &mut Context<Self>) -> impl IntoElement {
        let original = chosen.original;
        let (rate, mode) = (self.changes.rate, chosen.map.mode);
        let with = |difficulty| Changes {
            difficulty,
            ..self.changes
        };
        let step = |delta: f32| {
            let base = original.at_rate(rate, mode);
            let stepped = Difficulty {
                ar: ((base.ar + delta) * 10.0).round() / 10.0,
                ..base
            };
            with(stepped.limited(mode))
        };
        let presets = [
            ("Original", Changes::none(original, mode)),
            ("AR +0.5", step(0.5)),
            ("AR -0.5", step(-0.5)),
            ("Like HR", with(original.hard_rock().at_rate(rate, mode))),
            ("Like EZ", with(original.easy().at_rate(rate, mode))),
        ];
        h_flex().gap_2().children(presets.map(|(label, preset)| {
            Button::new(label).small().outline().label(label).on_click(
                cx.listener(move |this, _, window, cx| this.set_changes(preset, window, cx)),
            )
        }))
    }

    fn render_footer(&self, chosen: &Chosen, cx: &mut Context<Self>) -> impl IntoElement {
        let creating = self.create_task.is_some();
        let ready = self.new_version(chosen).is_some() && chosen.file.is_some() && !creating;
        let theme = cx.theme();
        let message = match &self.status {
            Some(Status::Created(message)) => h_flex()
                .gap_2()
                .child(
                    icon("check")
                        .size_4()
                        .flex_shrink_0()
                        .text_color(theme.primary),
                )
                .child(div().flex_1().min_w_0().child(message.clone())),
            Some(Status::Failed(error)) => h_flex()
                .gap_2()
                .child(
                    icon("triangle-alert")
                        .size_4()
                        .flex_shrink_0()
                        .text_color(theme.danger),
                )
                .child(div().flex_1().min_w_0().child(error.clone())),
            _ if creating => h_flex()
                .text_color(theme.muted_foreground)
                .child("Creating the difficulty. A new song takes a few seconds…"),
            None => h_flex()
                .text_color(theme.muted_foreground)
                .child(div().flex_1().min_w_0().child(self.footer_note(chosen))),
        };
        h_flex()
            .flex_shrink_0()
            .px_5()
            .py_4()
            .gap_4()
            .border_t_1()
            .border_color(theme.border)
            .child(message.flex_1().min_w_0())
            .child(
                Button::new("create")
                    .primary()
                    .label(if creating {
                        "Creating…"
                    } else {
                        "Create difficulty"
                    })
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
            )
    }

    fn render_editor(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let banner = self.render_banner(window, cx).into_any_element();
        let card = panel(cx).size_full();
        let Some(chosen) = &self.chosen else {
            if let Some(Status::Failed(error)) = &self.status {
                let title = "Could not open this beatmap";
                return card
                    .child(empty("triangle-alert", title, error, cx))
                    .into_any_element();
            }
            return card
                .child(empty(
                    "gauge",
                    "Choose a beatmap",
                    "Pick one in osu!'s song select or click one in the list to change its \
                     speed, AR, OD, CS and HP, or to mirror it. The app creates a new difficulty next to the original.",
                    cx,
                ))
                .into_any_element();
        };
        let presets = self.render_presets(chosen, cx).into_any_element();
        let options = self.render_options(chosen, cx).into_any_element();
        let footer = self.render_footer(chosen, cx).into_any_element();
        card.child(banner)
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id("editor")
                        .size_full()
                        .p_5()
                        .gap_5()
                        .child(self.render_summary(chosen, cx))
                        .child(presets)
                        .child(
                            v_flex()
                                .gap_1()
                                .child(self.render_rate(cx))
                                .children((0..4).map(|ix| self.render_setting(ix, chosen, cx))),
                        )
                        .child(options)
                        .overflow_y_scrollbar(),
                ),
            )
            .child(footer)
            .into_any_element()
    }
}

/// A slider with its name. The value goes at the end.
fn row(short: &'static str, long: &'static str, slider: Slider, cx: &App) -> Div {
    h_flex()
        .h(px(44.))
        .gap_4()
        .child(
            v_flex()
                .w(px(168.))
                .flex_shrink_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(short))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(long),
                ),
        )
        .child(div().flex_1().child(slider))
}

/// `old` is only there when the value changed.
fn new_value(old: Option<String>, value: String, cx: &App) -> Div {
    let theme = cx.theme();
    let changed = old.is_some();
    h_flex()
        .w(px(92.))
        .flex_shrink_0()
        .justify_end()
        .gap_2()
        .children(old.map(|old| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .line_through()
                .child(old)
        }))
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .when(changed, |el| el.text_color(theme.primary))
                .child(value),
        )
}

/// "1 song", "3 songs".
fn count_songs(count: usize) -> String {
    match count {
        1 => "1 song".to_owned(),
        _ => format!("{count} songs"),
    }
}

/// Size in MB with one decimal, such as "0.4 MB".
fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

/// What to tell the player, and whether every song moved.
fn trashed_message(result: &Moved, chosen: &[Leftover]) -> (String, bool) {
    let moved_bytes: u64 = chosen
        .iter()
        .filter(|song| result.moved.contains(&song.path))
        .map(|song| song.bytes)
        .sum();
    if result.failed.is_empty() {
        let text = format!(
            "Moved {} to the trash ({})",
            count_songs(result.moved.len()),
            megabytes(moved_bytes)
        );
        return (text, true);
    }
    let names: Vec<String> = result
        .failed
        .iter()
        .map(|(path, _)| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let text = format!(
        "Moved {}. {} couldn't be moved: {}",
        count_songs(result.moved.len()),
        result.failed.len(),
        names.join(", ")
    );
    (text, false)
}

impl Render for TrainerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.render_editor(window, cx);
        let follow = self.render_follow(cx).into_any_element();
        let workspace = v_flex()
            .size_full()
            .gap_2()
            .child(follow)
            .child(div().flex_1().min_h_0().child(editor));
        split::row("trainer")
            .left(SidePanel::TrainerBeatmaps, self.list.clone())
            .main(520.0, workspace)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::{AppContext, Entity, TestAppContext, VisualTestContext};

    use super::{count_songs, megabytes, trashed_message, Leftover, Moved};
    use super::{
        Art, Beatmap, Changes, Live, Mirror, Picked, Setting, Status, Store, StoreEvent,
        TrainerView, IDLE, READS,
    };
    use crate::store::tests::FakeOsu;
    use crate::store::Library;

    fn picked(name: &str) -> Live {
        Live::SongSelect(Some(Picked {
            md5: name.into(),
            folder: "folder".into(),
            file: format!("{name}.osu"),
        }))
    }

    /// The Trainer open, with the beatmaps "a" and "b" in the database.
    fn trainer<'a>(
        osu: &FakeOsu,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<Store>,
        Entity<TrainerView>,
        &'a mut VisualTestContext,
    ) {
        let maps = ["a", "b"].map(|name| Beatmap {
            title: name.into(),
            ar: 9.0,
            ..map(name)
        });
        trainer_with(maps.into(), osu, cx)
    }

    /// A beatmap whose md5 and file are called `name`.
    fn map(name: &str) -> Beatmap {
        Beatmap {
            md5: name.into(),
            folder: "folder".into(),
            file: format!("{name}.osu"),
            ..Default::default()
        }
    }

    /// The Trainer open, with these beatmaps in the database.
    fn trainer_with<'a>(
        maps: Vec<Beatmap>,
        osu: &FakeOsu,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<Store>,
        Entity<TrainerView>,
        &'a mut VisualTestContext,
    ) {
        let mut store = osu.store();
        let mut library = Library::with_maps(maps);
        library.songs_dir = osu.0.join("Songs");
        store.library = Arc::new(library);
        cx.update(gpui_kit::init);
        let store = cx.new(|_| store);
        let art = cx.new(|_| Art::default());
        let cx = cx.add_empty_window();
        let view = cx.update(|window, cx| {
            let home = cx.focus_handle();
            cx.new(|cx| TrainerView::new(store.clone(), art, home, window, cx))
        });
        view.update(cx, |view, cx| {
            view.set_visible(true);
            view.list.update(cx, |list, cx| list.refresh(cx));
        });
        (store, view, cx)
    }

    fn see(view: &Entity<TrainerView>, live: Live, cx: &mut VisualTestContext) {
        view.update_in(cx, |view, window, cx| view.seen(live, window, cx));
        cx.run_until_parked();
    }

    /// Long enough for every try at reading a file.
    fn wait(cx: &mut VisualTestContext) {
        for _ in 0..=READS {
            cx.executor().advance_clock(IDLE);
            cx.run_until_parked();
        }
    }

    fn title(view: &Entity<TrainerView>, cx: &mut VisualTestContext) -> Option<String> {
        view.update(cx, |view, _| {
            view.chosen.as_ref().map(|c| c.map.title.clone())
        })
    }

    #[gpui_kit::test]
    fn opens_what_is_picked_in_osu(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("follow");
        let (_, view, cx) = trainer(&osu, cx);
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("a"));
        view.update(cx, |view, cx| {
            assert_eq!(view.list.read(cx).selected().len(), 1);
            Setting::Ar.set(&mut view.changes.difficulty, 10.0);
        });

        // Playing it and coming back keeps the changes.
        see(&view, Live::Elsewhere, cx);
        see(&view, picked("a"), cx);
        view.update(cx, |view, _| assert_eq!(view.changes.difficulty.ar, 10.0));

        see(&view, picked("b"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("b"));
        view.update(cx, |view, _| assert_eq!(view.changes.difficulty.ar, 9.0));
    }

    #[gpui_kit::test]
    fn what_was_chosen_here_stays_until_osu_changes(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("follow-keep");
        let (store, view, cx) = trainer(&osu, cx);
        let train = |name: &str, cx: &mut VisualTestContext| {
            store.update(cx, |store, cx| {
                let map = store.library.maps[store.library.map(name).unwrap()].clone();
                cx.emit(StoreEvent::Train(Box::new(map)));
            });
            cx.run_until_parked();
        };
        // Sent from the collections before osu! was ever seen.
        train("b", cx);
        see(&view, picked("a"), cx);
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("b"));

        // osu! had not moved, so its next change counts.
        train("b", cx);
        see(&view, picked("a"), cx);
        see(&view, picked("b"), cx);
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("a"));
    }

    #[gpui_kit::test]
    fn a_click_before_osu_is_found_is_kept(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("follow-click");
        let (_, view, cx) = trainer(&osu, cx);
        let click = |cx: &mut VisualTestContext| {
            view.update(cx, |view, cx| {
                view.list.update(cx, |list, cx| list.reveal("b", cx))
            });
            cx.run_until_parked();
        };
        click(cx);
        see(&view, Live::Closed, cx);
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("b"));

        // From here on only a change in osu! counts, and it always does.
        see(&view, picked("c"), cx);
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("a"));
        click(cx);
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("b"));
        see(&view, picked("c"), cx);
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("a"));
    }

    #[gpui_kit::test]
    fn a_beatmap_that_cannot_be_read_closes_the_previous_one(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("follow-fail");
        let (_, view, cx) = trainer(&osu, cx);
        see(&view, picked("a"), cx);
        see(&view, picked("missing"), cx);
        wait(cx);
        assert_eq!(title(&view, cx), None);
        view.update(cx, |view, _| {
            assert!(matches!(view.status, Some(Status::Failed(_))))
        });

        // Going back before the time is up cancels the reading.
        see(&view, picked("a"), cx);
        see(&view, picked("missing"), cx);
        see(&view, picked("a"), cx);
        wait(cx);
        assert_eq!(title(&view, cx).as_deref(), Some("a"));
    }

    #[gpui_kit::test]
    fn looks_for_osu_only_while_visible(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("follow-loop");
        let (store, view, cx) = trainer(&osu, cx);
        store.update(cx, |store, _| {
            let mut library = (*store.library).clone();
            library.osu_dir = Some(osu.0.clone());
            store.library = Arc::new(library);
        });
        view.update(cx, |view, _| view.set_visible(false));
        wait(cx);
        view.update(cx, |view, _| assert_eq!(view.live, Live::Searching));
        view.update(cx, |view, _| view.set_visible(true));
        wait(cx);
        view.update(cx, |view, _| assert_eq!(view.live, Live::Closed));
    }

    #[gpui_kit::test]
    fn follows_only_when_open_and_turned_on(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("follow-off");
        let (_, view, cx) = trainer(&osu, cx);
        view.update(cx, |view, _| view.set_visible(false));
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx), None);

        view.update(cx, |view, cx| {
            view.set_visible(true);
            view.set_following(false, cx);
        });
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx), None);

        view.update(cx, |view, cx| view.set_following(true, cx));
        see(&view, picked("a"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("a"));
    }

    #[gpui_kit::test]
    fn opens_a_beatmap_that_is_not_in_the_database(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("follow-new");
        let (_, view, cx) = trainer(&osu, cx);
        see(&view, picked("a"), cx);
        let folder = osu.0.join("Songs").join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        let source = "osu file format v14\n\n[Metadata]\nTitle:Fresh\nVersion:Hard\n\n\
                      [Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9.3\n\n\
                      [HitObjects]\n256,192,1000,1,0\n";
        // It shows up while the app is already trying to read it.
        see(&view, picked("new"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("a"));
        std::fs::write(folder.join("new.osu"), source).unwrap();
        wait(cx);
        assert_eq!(title(&view, cx).as_deref(), Some("Fresh"));
        view.update(cx, |view, cx| {
            assert_eq!(view.changes.difficulty.ar, 9.3);
            assert_eq!(view.list.read(cx).selected(), [0usize; 0]);
        });
    }
    #[gpui_kit::test]
    fn ar_and_od_follow_the_speed_until_changed(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("trainer-rate");
        let (_, view, cx) = trainer(&osu, cx);
        see(&view, picked("a"), cx);
        let set_rate = |rate: f32, cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, cx| view.set_rate(rate, window, cx));
            cx.run_until_parked();
            view.update(cx, |view, _| view.changes.difficulty)
        };
        // 600 ms becomes 500 ms.
        assert_eq!(set_rate(1.2, cx).ar, 9.7);
        view.update(cx, |view, _| {
            Setting::Ar.set(&mut view.changes.difficulty, 9.0);
        });
        let faster = set_rate(1.4, cx);
        assert_eq!(faster.ar, 9.0);
        assert!(faster.od > 0.0);
        assert_eq!(set_rate(1.0, cx).od, 0.0);
    }

    #[gpui_kit::test]
    fn goes_past_10_only_where_dt_does(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("trainer-dt");
        let (_, view, cx) = trainer(&osu, cx);
        see(&view, picked("a"), cx);
        for (mode, setting, expected) in [
            (0, Setting::Ar, 10.6),
            (1, Setting::Od, 10.6),
            (3, Setting::Od, 10.0),
        ] {
            view.update_in(cx, |view, window, cx| {
                let original = view.chosen.as_ref().unwrap().original;
                view.set_changes(Changes::none(original, mode), window, cx);
                view.set_setting(setting, 10.6, window, cx);
                assert_eq!(setting.of(&view.changes.difficulty), expected);
                assert_eq!(view.changes.needs_dt(), mode != 3);
            });
        }
    }

    #[gpui_kit::test]
    fn creates_a_mirrored_difficulty(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("trainer-create");
        let folder = osu.0.join("Songs").join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        let source = "osu file format v14\n\n[Metadata]\nTitle:a\nVersion:Hard\n\n\
                      [Difficulty]\nOverallDifficulty:8\n\n[HitObjects]\n100,50,1000,1,0\n";
        std::fs::write(folder.join("a.osu"), source).unwrap();
        let (_, view, cx) = trainer(&osu, cx);
        see(&view, picked("a"), cx);
        for expected in [true, false] {
            view.update(cx, |view, cx| {
                view.changes.mirror = Mirror::Vertical;
                view.create(cx);
            });
            cx.run_until_parked();
            view.update(cx, |view, _| {
                assert!(view.create_task.is_none());
                let created = matches!(view.status, Some(Status::Created(_)));
                assert_eq!(created, expected);
            });
        }
        let new = std::fs::read_to_string(folder.join("a [(mirror V)].osu")).unwrap();
        assert!(new.contains("100,334,1000,1,0"));
    }

    /// `Hard`, and the difficulty the app made from it at 0.9x.
    fn hard_and_made() -> [Beatmap; 2] {
        let hard = Beatmap {
            difficulty: "Hard".into(),
            ar: 10.0,
            od: 10.0,
            ..map("hard")
        };
        let made = Beatmap {
            difficulty: "Hard (0.9x AR9.7 OD9.6)".into(),
            ar: 9.7,
            od: 9.6,
            made_here: true,
            ..map("made")
        };
        [hard, made]
    }

    fn footer(view: &Entity<TrainerView>, cx: &mut VisualTestContext) -> String {
        view.update(cx, |view, _| {
            view.footer_note(view.chosen.as_ref().unwrap())
        })
    }

    #[gpui_kit::test]
    fn a_made_difficulty_opens_as_its_original(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("trainer-made");
        let (_, view, cx) = trainer_with(hard_and_made().into(), &osu, cx);
        see(&view, picked("made"), cx);
        view.update(cx, |view, cx| {
            let chosen = view.chosen.as_ref().unwrap();
            assert_eq!(chosen.map.difficulty, "Hard");
            assert_eq!(chosen.original.ar, 10.0);
            let changes = view.changes;
            assert_eq!(changes.rate, 0.9);
            assert_eq!((changes.difficulty.ar, changes.difficulty.od), (9.7, 9.6));
            assert_eq!(view.list.read(cx).selected_md5s(cx), ["made"]);
            assert_eq!(view.new_version(view.chosen.as_ref().unwrap()), None);
        });
        assert_eq!(
            footer(&view, cx),
            "This is the difficulty you opened. Change a value to create another one."
        );

        // Choosing the same one again keeps the changes.
        view.update_in(cx, |view, window, cx| {
            view.set_rate(0.8, window, cx);
            let [_, made] = hard_and_made();
            view.show(made, window, cx);
            let version = view.new_version(view.chosen.as_ref().unwrap()).unwrap();
            assert!(version.starts_with("Hard (0.8x "), "{version}");
        });
    }

    #[gpui_kit::test]
    fn without_its_original_a_made_difficulty_opens_itself(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("trainer-made-alone");
        let [_, made] = hard_and_made();
        let (_, view, cx) = trainer_with(vec![made], &osu, cx);
        see(&view, picked("made"), cx);
        view.update(cx, |view, _| {
            let chosen = view.chosen.as_ref().unwrap();
            assert_eq!(chosen.map.difficulty, "Hard (0.9x AR9.7 OD9.6)");
            assert_eq!(view.changes, Changes::none(chosen.original, 0));
        });
        assert_eq!(
            footer(&view, cx),
            "The original of this difficulty is gone, so changes start from this one."
        );
    }

    #[gpui_kit::test]
    fn what_was_just_created_opens_as_its_original(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("trainer-made-new");
        let folder = osu.0.join("Songs").join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        let source = "osu file format v14\n\n[Metadata]\nTitle:a\nVersion:Hard\n\n\
                      [Difficulty]\nOverallDifficulty:8\n\n[HitObjects]\n100,50,1000,1,0\n";
        std::fs::write(folder.join("hard.osu"), source).unwrap();
        let hard = Beatmap {
            difficulty: "Hard".into(),
            ar: 8.0,
            od: 8.0,
            cs: 5.0,
            hp: 5.0,
            ..map("hard")
        };
        let (_, view, cx) = trainer_with(vec![hard], &osu, cx);
        see(&view, picked("hard"), cx);
        view.update(cx, |view, cx| {
            view.changes.mirror = Mirror::Vertical;
            view.create(cx);
        });
        cx.run_until_parked();

        let file = "hard [Hard (mirror V)].osu";
        let bytes = std::fs::read(folder.join(file)).unwrap();
        let new = crate::osu::beatmap_file::describe(&bytes, "folder", file).unwrap();
        see(
            &view,
            Live::SongSelect(Some(Picked {
                md5: new.md5,
                folder: "folder".into(),
                file: file.into(),
            })),
            cx,
        );
        wait(cx);
        view.update(cx, |view, _| {
            let chosen = view.chosen.as_ref().unwrap();
            assert_eq!(chosen.map.difficulty, "Hard");
            assert_eq!(view.changes.mirror, Mirror::Vertical);
            assert_eq!(view.new_version(chosen), None);
        });
    }

    fn leftover(name: &str, bytes: u64) -> Leftover {
        Leftover {
            path: name.into(),
            file_name: name.into(),
            title: "t".into(),
            bytes,
        }
    }

    #[test]
    fn tells_what_was_moved_and_its_size() {
        let chosen = [leftover("a", 3 * 1024 * 1024), leftover("b", 1024 * 1024)];
        let all = Moved {
            moved: vec!["a".into(), "b".into()],
            failed: vec![],
        };
        assert_eq!(
            trashed_message(&all, &chosen),
            ("Moved 2 songs to the trash (4.0 MB)".to_owned(), true)
        );
        let partly = Moved {
            moved: vec!["a".into()],
            failed: vec![("b".into(), std::io::Error::other("in use"))],
        };
        assert_eq!(
            trashed_message(&partly, &chosen),
            ("Moved 1 song. 1 couldn't be moved: b".to_owned(), false)
        );
        assert_eq!(count_songs(1), "1 song");
        assert_eq!(megabytes(400 * 1024), "0.4 MB");
    }
}
