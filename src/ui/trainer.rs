//! Trainer: adjusts a beatmap's AR, OD, CS and HP and creates a new difficulty.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::art::{Art, Size};
use super::details::Cover;
use super::map_list::{MapList, MapListEvent};
use super::{duration, empty, icon, number, panel, star_pill};
use crate::osu::beatmap_file::{self, ar_with_dt, od_with_dt, Difficulty};
use crate::osu::live::{Live, Picked, Watcher};
use crate::osu::osu_db::Beatmap;
use crate::store::{Store, StoreEvent};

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
    map: Beatmap,
    original: Difficulty,
    file: Option<MapFile>,
    original_stars: Option<f32>,
    new_stars: Option<f32>,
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
    target: Difficulty,
    sliders: [Entity<SliderState>; 4],
    status: Option<Status>,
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
            Setting::ALL.map(|_| cx.new(|_| SliderState::new().min(0.0).max(10.0).step(0.1)));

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
                    let is_open = |c: &Chosen| c.map.md5 == map.md5;
                    if !this.chosen.as_ref().is_some_and(is_open) {
                        // What osu! has is older than this choice, even if it
                        // was not seen yet.
                        this.keep_chosen |= this.picked.is_none();
                        this.choose(map.clone(), window, cx);
                    }
                }
            }),
            cx.observe(&art, |_, _, cx| cx.notify()),
        ];
        for (setting, slider) in Setting::ALL.into_iter().zip(&sliders) {
            subscriptions.push(cx.subscribe(slider, move |this: &mut Self, _, event, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                let value = (value.end() * 10.0).round() / 10.0;
                if (setting.of(&this.target) - value).abs() > 0.001 {
                    setting.set(&mut this.target, value);
                    this.status = None;
                    this.update_stars(cx);
                }
            }));
        }

        Self {
            store,
            art,
            list,
            cover: Cover::new(Size::Cover),
            chosen: None,
            target: Difficulty {
                ar: 0.0,
                od: 0.0,
                cs: 0.0,
                hp: 0.0,
            },
            sliders,
            status: None,
            stars_task: None,
            visible: false,
            following: true,
            live: Live::Searching,
            picked: None,
            keep_chosen: false,
            open_task: None,
            _follow: Self::follow(window, cx),
            _subscriptions: subscriptions,
        }
    }

    /// Keeps an eye on osu! for as long as the screen exists.
    fn follow(window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            let mut watcher = Watcher::default();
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
        // Choosing it again would lose the changes made to it. The folder
        // matters because the same beatmap can be in two of them.
        let is_open = |c: &Chosen| {
            (&c.map.md5, &c.map.folder, &c.map.file) == (&map.md5, &map.folder, &map.file)
        };
        if !self.chosen.as_ref().is_some_and(is_open) {
            self.choose(map, window, cx);
        }
        self.list.update(cx, |list, cx| list.reveal(&md5, cx));
    }

    fn choose(&mut self, map: Beatmap, window: &mut Window, cx: &mut Context<Self>) {
        self.open_task = None;
        let original = Difficulty {
            ar: map.ar,
            od: map.od,
            cs: map.cs,
            hp: map.hp,
        };
        let path = self.store.read(cx).library.map_path(&map);
        self.cover.set(Some(path.clone()));
        self.store
            .update(cx, |store, cx| store.look_at(path.clone(), cx));
        self.status = None;
        self.chosen = Some(Chosen {
            map,
            original,
            file: None,
            original_stars: None,
            new_stars: None,
        });
        self.set_target(original, window, cx);

        self.stars_task = Some(cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    let source = std::fs::read_to_string(&path)?;
                    let stars = beatmap_file::stars(&source);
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
                        if this.target != original {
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

    fn set_target(&mut self, target: Difficulty, window: &mut Window, cx: &mut Context<Self>) {
        self.target = target;
        for (setting, slider) in Setting::ALL.into_iter().zip(&self.sliders) {
            slider.update(cx, |slider, cx| {
                slider.set_value(setting.of(&target), window, cx)
            });
        }
        self.status = None;
        self.update_stars(cx);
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
        let target = self.target;
        self.stars_task = Some(cx.spawn(async move |this, cx| {
            // Waits for the slider to rest for a moment before recalculating.
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let stars = cx
                .background_spawn(async move {
                    beatmap_file::stars(&beatmap_file::retune(&source, &target, ""))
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
        let changes = self.target.describe_changes(&chosen.original);
        (!changes.is_empty()).then(|| format!("{} ({changes})", chosen.map.difficulty))
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let Some(chosen) = &self.chosen else { return };
        let (Some(file), Some(version)) = (&chosen.file, self.version(chosen)) else {
            return;
        };
        self.status = Some(
            match beatmap_file::create(&file.path, &self.target, &version) {
                Ok(_) => Status::Created(version),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    Status::Failed("You already created this difficulty.".into())
                }
                Err(e) => Status::Failed(format!("Could not create the difficulty: {e}")),
            },
        );
        cx.notify();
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
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(note),
                ),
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
            .h(px(190.))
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
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(title),
                    )
                    .child(div().truncate().child(note)),
            )
    }

    fn render_setting(&self, ix: usize, chosen: &Chosen, cx: &App) -> impl IntoElement {
        let setting = Setting::ALL[ix];
        let (short, long) = setting.label();
        let (value, original) = (setting.of(&self.target), setting.of(&chosen.original));
        let changed = (value - original).abs() > 0.001;
        let theme = cx.theme();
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
                            .text_color(theme.muted_foreground)
                            .child(long),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .child(Slider::new(&self.sliders[ix]).accessibility_label(long)),
            )
            .child(
                h_flex()
                    .w(px(92.))
                    .flex_shrink_0()
                    .justify_end()
                    .gap_2()
                    .when(changed, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .line_through()
                                .child(number(original)),
                        )
                    })
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(changed, |el| el.text_color(theme.primary))
                            .child(number(value)),
                    ),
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
        h_flex()
            .items_start()
            .gap_8()
            .child(item("Stars", stars))
            .child(item(
                "BPM",
                format!("{:.0}", chosen.map.bpm).into_any_element(),
            ))
            .child(item(
                "Length",
                duration(chosen.map.length_secs).into_any_element(),
            ))
            .when(chosen.map.mode == 0, |el| {
                el.child(item(
                    "Played with DT",
                    format!(
                        "AR {} · OD {} · {:.0} BPM",
                        number(ar_with_dt(self.target.ar)),
                        number(od_with_dt(self.target.od)),
                        chosen.map.bpm * 1.5
                    )
                    .into_any_element(),
                ))
            })
    }

    fn render_presets(&self, original: Difficulty, cx: &mut Context<Self>) -> impl IntoElement {
        let step = |delta: f32| Difficulty {
            ar: ((original.ar + delta) * 10.0).round().clamp(0.0, 100.0) / 10.0,
            ..original
        };
        let presets = [
            ("Original", original),
            ("AR +0.5", step(0.5)),
            ("AR -0.5", step(-0.5)),
            ("Like HR", original.hard_rock()),
            ("Like EZ", original.easy()),
        ];
        h_flex().gap_2().children(presets.map(|(label, preset)| {
            Button::new(label).small().outline().label(label).on_click(
                cx.listener(move |this, _, window, cx| this.set_target(preset, window, cx)),
            )
        }))
    }

    fn render_footer(&self, chosen: &Chosen, cx: &mut Context<Self>) -> impl IntoElement {
        let version = self.version(chosen);
        let ready = version.is_some() && chosen.file.is_some();
        let theme = cx.theme();
        let message =
            match (&self.status, version) {
                (Some(Status::Created(name)), _) => h_flex()
                    .gap_2()
                    .child(
                        icon("check")
                            .size_4()
                            .flex_shrink_0()
                            .text_color(theme.primary),
                    )
                    .child(div().flex_1().min_w_0().child(format!(
                        "Created [{name}]. In osu!, press F5 in song select."
                    ))),
                (Some(Status::Failed(error)), _) => h_flex()
                    .gap_2()
                    .child(
                        icon("triangle-alert")
                            .size_4()
                            .flex_shrink_0()
                            .text_color(theme.danger),
                    )
                    .child(div().flex_1().min_w_0().child(error.clone())),
                (None, Some(name)) => h_flex().text_color(theme.muted_foreground).child(
                    div().flex_1().min_w_0().child(format!(
                        "Will create [{name}]. The original beatmap stays the same."
                    )),
                ),
                (None, None) => h_flex()
                    .text_color(theme.muted_foreground)
                    .child("Change a value to create a new difficulty."),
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
                    .label("Create difficulty")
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
                    "Pick one in osu!'s song select or click one in the list to change its AR, \
                     OD, CS and HP. The app creates a new difficulty next to the original.",
                    cx,
                ))
                .into_any_element();
        };
        let presets = self.render_presets(chosen.original, cx).into_any_element();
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
                                .gap_3()
                                .children((0..4).map(|ix| self.render_setting(ix, chosen, cx))),
                        )
                        .overflow_y_scrollbar(),
                ),
            )
            .child(footer)
            .into_any_element()
    }
}

impl Render for TrainerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.render_editor(window, cx);
        let follow = self.render_follow(cx).into_any_element();
        h_flex()
            .size_full()
            .items_start()
            .gap_2()
            .child(
                div()
                    .w(px(420.))
                    .flex_shrink_0()
                    .h_full()
                    .child(self.list.clone()),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .child(follow)
                    .child(div().flex_1().min_h_0().child(editor)),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::{AppContext, Entity, TestAppContext, VisualTestContext};

    use super::{
        Art, Beatmap, Live, Picked, Setting, Status, Store, StoreEvent, TrainerView, IDLE, READS,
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
            md5: name.into(),
            title: name.into(),
            folder: "folder".into(),
            file: format!("{name}.osu"),
            ar: 9.0,
            ..Default::default()
        });
        let mut store = osu.store();
        let mut library = Library::with_maps(maps.into());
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
            Setting::Ar.set(&mut view.target, 10.0);
        });

        // Playing it and coming back keeps the changes.
        see(&view, Live::Elsewhere, cx);
        see(&view, picked("a"), cx);
        view.update(cx, |view, _| assert_eq!(view.target.ar, 10.0));

        see(&view, picked("b"), cx);
        assert_eq!(title(&view, cx).as_deref(), Some("b"));
        view.update(cx, |view, _| assert_eq!(view.target.ar, 9.0));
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
            assert_eq!(view.target.ar, 9.3);
            assert_eq!(view.list.read(cx).selected(), [0usize; 0]);
        });
    }
}
