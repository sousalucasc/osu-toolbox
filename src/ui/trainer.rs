//! Trainer: adjusts a beatmap's AR, OD, CS and HP and creates a new difficulty.

use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::collections::map_name;
use super::{count, duration, empty, header, icon, number, star_pill};
use crate::filter::Filter;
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
    background: Option<PathBuf>,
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
    search: Entity<InputState>,
    rows: Vec<usize>,
    scroll: UniformListScrollHandle,
    chosen: Option<Chosen>,
    target: Difficulty,
    sliders: [Entity<SliderState>; 4],
    status: Option<Status>,
    /// Replacing the task cancels the previous calculation.
    stars_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl TrainerView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Choose a beatmap: name, stars>6"));
        let sliders =
            Setting::ALL.map(|_| cx.new(|_| SliderState::new().min(0.0).max(10.0).step(0.1)));

        let mut subscriptions = vec![
            cx.subscribe_in(&store, window, |this, _, event, window, cx| match event {
                StoreEvent::Loaded => this.refresh(cx),
                StoreEvent::CollectionsChanged => {}
                StoreEvent::Train(map) => this.choose((**map).clone(), window, cx),
            }),
            cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.refresh(cx);
                }
            }),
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
            search,
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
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

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let filter = Filter::parse(&self.search.read(cx).value());
        self.rows = (0..library.maps.len())
            .filter(|ix| filter.matches(&library.maps[*ix]))
            .collect();
        self.rows
            .sort_by(|a, b| library.maps[*b].stars.total_cmp(&library.maps[*a].stars));
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn choose(&mut self, map: Beatmap, window: &mut Window, cx: &mut Context<Self>) {
        let original = Difficulty {
            ar: map.ar,
            od: map.od,
            cs: map.cs,
            hp: map.hp,
        };
        let path = self.store.read(cx).library.map_path(&map);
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
                    let background = beatmap_file::background(&source)
                        .map(|name| path.with_file_name(name))
                        .filter(|p| p.is_file());
                    std::io::Result::Ok((
                        MapFile {
                            path,
                            source,
                            background,
                        },
                        stars,
                    ))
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

    fn render_row(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let library = self.store.read(cx).library.clone();
        let map = library.maps[self.rows[row]].clone();
        let active = self.chosen.as_ref().is_some_and(|c| c.map.md5 == map.md5);
        let theme = cx.theme();
        div()
            .w_full()
            .px_2()
            .pb(px(2.))
            .child(
                h_flex()
                    .id(row)
                    .h(px(48.))
                    .px_3()
                    .gap_3()
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .when(active, |el| el.bg(theme.list_active))
                    .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
                    .child(star_pill(map.stars))
                    .child(map_name(&map, cx))
                    .on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.choose(map.clone(), window, cx)
                        }),
                    ),
            )
            .into_any_element()
    }

    fn render_banner(&self, chosen: &Chosen, cx: &App) -> impl IntoElement {
        let map = &chosen.map;
        let background = chosen.file.as_ref().and_then(|f| f.background.clone());
        div()
            .relative()
            .h(px(150.))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(cx.theme().secondary)
            .children(background.map(|path| {
                img(path)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
            }))
            // Darkens the image so the text stays readable.
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(black().opacity(0.25), 0.),
                linear_color_stop(black().opacity(0.85), 1.),
            )))
            .child(
                v_flex()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .px_5()
                    .pb_4()
                    .text_color(white())
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(map.title.clone()),
                    )
                    .child(div().truncate().child(format!(
                        "{} · {} · {}",
                        map.artist, map.difficulty, map.creator
                    ))),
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

    fn render_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(chosen) = &self.chosen else {
            return empty(
                "gauge",
                "Choose a beatmap",
                "Click a beatmap in the list to change its AR, OD, CS and HP. The app creates a new \
                 difficulty next to the original.",
                cx,
            )
            .into_any_element();
        };
        let presets = self.render_presets(chosen.original, cx).into_any_element();
        let footer = self.render_footer(chosen, cx).into_any_element();
        v_flex()
            .size_full()
            .child(self.render_banner(chosen, cx))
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.render_editor(cx);
        let search = Input::new(&self.search)
            .w(px(340.))
            .prefix(
                icon("search")
                    .size_4()
                    .text_color(cx.theme().muted_foreground),
            )
            .cleanable(true);
        v_flex()
            .size_full()
            .child(header(
                "Trainer",
                count(
                    self.rows.len(),
                    "beatmap to choose from",
                    "beatmaps to choose from",
                ),
                search.into_any_element(),
                cx,
            ))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(
                        div()
                            .relative()
                            .w(px(320.))
                            .flex_shrink_0()
                            .h_full()
                            .pt_2()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(
                                uniform_list(
                                    "training-maps",
                                    self.rows.len(),
                                    cx.processor(|this, range: Range<usize>, _, cx| {
                                        range.map(|row| this.render_row(row, cx)).collect()
                                    }),
                                )
                                .track_scroll(&self.scroll)
                                .size_full(),
                            )
                            .vertical_scrollbar(&self.scroll),
                    )
                    .child(div().flex_1().min_w_0().h_full().child(editor)),
            )
    }
}
