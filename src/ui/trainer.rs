//! Trainer: adjusts a beatmap's AR, OD, CS and HP and creates a new difficulty.

use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::art::{Art, Size};
use super::details::Cover;
use super::map_list::{MapList, MapListEvent};
use super::{duration, empty, icon, number, panel, star_pill};
use crate::osu::beatmap_file::{self, ar_with_dt, od_with_dt, Difficulty};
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
            _subscriptions: subscriptions,
        }
    }

    fn choose(&mut self, map: Beatmap, window: &mut Window, cx: &mut Context<Self>) {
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
                .timer(std::time::Duration::from_millis(80))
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
            return card
                .child(empty(
                    "gauge",
                    "Choose a beatmap",
                    "Click one in the list to change its AR, OD, CS and HP. The app creates a new \
                     difficulty next to the original.",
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
            .child(div().flex_1().min_w_0().h_full().child(editor))
    }
}
