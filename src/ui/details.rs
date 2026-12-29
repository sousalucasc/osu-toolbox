//! What is known about the selected beatmap, or a summary of several.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::art::{Art, Size};
use super::clipped::Clipped;
use super::motion::{self, Tween};
use super::{clipped, count, duration, icon, is_short_window, number, star_pill, SHORT_ART_HEIGHT};
use crate::osu::osu_db::Beatmap;

const STATS: [&str; 4] = ["Circle size", "Approach rate", "Accuracy", "HP drain"];

/// A picture that fades into the next one.
pub struct Cover {
    size: Size,
    path: Option<PathBuf>,
    shown: Option<(PathBuf, Arc<RenderImage>)>,
    previous: Option<Arc<RenderImage>>,
    fade: Tween,
    corners: Pixels,
}

impl Cover {
    pub fn new(size: Size) -> Self {
        Self {
            size,
            path: None,
            shown: None,
            previous: None,
            fade: Tween::at(1.0),
            // Covers sit at the top of a panel.
            corners: match size {
                Size::Cover => px(10.),
                _ => px(0.),
            },
        }
    }

    /// Shows the picture of a beatmap, given its `.osu` file.
    pub fn set(&mut self, path: Option<PathBuf>) {
        self.path = path;
    }

    pub fn render(&mut self, art: &Entity<Art>, window: &Window, cx: &mut App) -> Div {
        // The old picture stays until the new one is ready.
        if let Some(path) = &self.path {
            let is_new = self.shown.as_ref().is_none_or(|(shown, _)| shown != path);
            if is_new {
                let image = art.update(cx, |art, cx| art.get(path, self.size, cx));
                if let Some(image) = image {
                    self.previous = self.shown.take().map(|(_, image)| image);
                    self.shown = Some((path.clone(), image));
                    self.fade = Tween::between(0.0, 1.0, motion::SMOOTH);
                }
            }
        }
        let fade = self.fade.animate(window);
        if !self.fade.is_moving() {
            self.previous = None;
        }
        let corners = self.corners;
        let layer = |image: Arc<RenderImage>, opacity: f32| {
            img(image)
                .absolute()
                .inset_0()
                .size_full()
                .rounded_t(corners)
                .object_fit(ObjectFit::Cover)
                .opacity(opacity)
        };
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .children(self.previous.clone().map(|image| layer(image, 1.0)))
            .children(self.shown.clone().map(|(_, image)| layer(image, fade)))
    }
}

pub struct Details {
    cover: Cover,
    maps: Vec<Beatmap>,
    /// The hashes of the selected beatmaps that are not installed.
    unknown: Vec<String>,
    total: usize,
    stats: [Tween; 4],
}

impl Details {
    pub fn new() -> Self {
        Self {
            cover: Cover::new(Size::Cover),
            maps: Vec::new(),
            unknown: Vec::new(),
            total: 0,
            stats: [Tween::at(0.0); 4],
        }
    }

    /// `path` is the `.osu` file of the first beatmap.
    pub fn set(&mut self, maps: Vec<Beatmap>, unknown: Vec<String>, path: Option<PathBuf>) {
        if let Some(map) = maps.first() {
            for (stat, value) in self.stats.iter_mut().zip([map.cs, map.ar, map.od, map.hp]) {
                stat.go(value, motion::SMOOTH);
            }
            self.cover.set(path);
        }
        self.total = maps.len() + unknown.len();
        self.maps = maps;
        self.unknown = unknown;
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// The beatmap, when it is the only one selected and it is installed.
    pub fn single(&self) -> Option<&Beatmap> {
        match &self.maps[..] {
            [map] if self.total == 1 => Some(map),
            _ => None,
        }
    }

    /// The hash, when the only one selected is not installed.
    pub fn single_unknown(&self) -> Option<&str> {
        match &self.unknown[..] {
            [md5] if self.total == 1 => Some(md5),
            _ => None,
        }
    }

    /// Whether something is selected and none of it is installed.
    pub fn only_unknown(&self) -> bool {
        self.maps.is_empty() && !self.unknown.is_empty()
    }

    pub fn render(&mut self, art: &Entity<Art>, window: &Window, cx: &mut App) -> Div {
        if self.only_unknown() {
            return self.render_unknown(cx);
        }
        let picture = self.render_header_picture(art, window, cx);
        v_flex()
            .flex_shrink_0()
            .child(picture)
            .child(self.render_stats(window, cx))
    }

    /// The cover, with the name of what is selected on it.
    fn render_header_picture(&mut self, art: &Entity<Art>, window: &Window, cx: &mut App) -> Div {
        let cover = self.cover.render(art, window, cx);
        let theme = cx.theme();
        let Some(map) = self.maps.first() else {
            return div();
        };
        let (title, subtitle, note) = if self.total == 1 {
            (
                map.title.clone(),
                map.artist.clone(),
                format!("{} · mapped by {}", map.difficulty, map.creator),
            )
        } else {
            let seconds: u32 = self.maps.iter().map(|m| m.length_secs).sum();
            (
                count(self.total, "beatmap", "beatmaps"),
                "selected".to_owned(),
                match (seconds / 3600, seconds % 3600 / 60) {
                    (0, minutes) => format!("{minutes} min in total"),
                    (hours, minutes) => format!("{hours} h {minutes} min in total"),
                },
            )
        };
        let short = is_short_window(window);
        let dimmed = |line: Clipped| line.text_xs().text_color(white().opacity(0.75));
        // A short header only has room for one line under the title.
        let lines = if short {
            vec![dimmed(clipped(
                "details-note",
                format!("{subtitle} · {note}"),
            ))]
        } else {
            vec![
                clipped("details-subtitle", subtitle),
                dimmed(clipped("details-note", note)),
            ]
        };
        div()
            .debug_selector(|| "details-picture".into())
            .relative()
            .h(px(if short { SHORT_ART_HEIGHT } else { 168. }))
            .flex_shrink_0()
            .overflow_hidden()
            .rounded_t(px(10.))
            .bg(theme.secondary)
            .child(cover)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_t(px(10.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(black().opacity(0.15), 0.),
                        linear_color_stop(black().opacity(0.88), 1.),
                    )),
            )
            .child(
                v_flex()
                    .absolute()
                    .left_4()
                    .right_4()
                    .map(|el| if short { el.bottom_2() } else { el.bottom_3() })
                    .text_color(white())
                    .child(
                        clipped("details-title", title)
                            .text_lg()
                            .font_weight(FontWeight::BOLD),
                    )
                    .children(lines),
            )
    }

    /// Stars, tempo and length, and the difficulty settings of a single one.
    fn render_stats(&mut self, window: &Window, cx: &App) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let Some(map) = self.maps.first() else {
            return div();
        };
        let stars = |pick: fn(f32, f32) -> f32| {
            let all = self.maps.iter().map(|m| m.stars);
            all.reduce(pick).unwrap_or(0.0)
        };
        let (low, high) = (stars(f32::min), stars(f32::max));
        let facts = h_flex()
            .gap_4()
            .child(h_flex().gap_1().child(star_pill(low)).when(
                self.total > 1 && high > low,
                |el| {
                    el.child(div().text_color(muted).child("to"))
                        .child(star_pill(high))
                },
            ))
            .when(self.total == 1, |el| {
                el.child(format!("{:.0} BPM", map.bpm))
                    .child(duration(map.length_secs))
            });

        let accent = theme.primary;
        let track = theme.secondary;
        let bars = (self.total == 1).then(|| {
            v_flex()
                .gap_2()
                .children(STATS.iter().zip(self.stats).map(|(label, stat)| {
                    let value = stat.animate(window);
                    h_flex()
                        .debug_selector(move || format!("stat-{label}"))
                        .gap_3()
                        .child(
                            div()
                                .w(px(88.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(muted)
                                .child(*label),
                        )
                        .child(
                            div().flex_1().h(px(6.)).rounded_full().bg(track).child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(accent)
                                    .w(relative((value / 10.0).clamp(0.0, 1.0))),
                            ),
                        )
                        .child(
                            div()
                                .w(px(26.))
                                .flex_shrink_0()
                                .text_right()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(number(value)),
                        )
                }))
        });

        v_flex().p_4().gap_4().child(facts).children(bars)
    }

    /// What there is to say about beatmaps that are not installed.
    fn render_unknown(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let title = match self.total {
            1 => "Unknown beatmap".to_owned(),
            n => count(n, "unknown beatmap", "unknown beatmaps"),
        };
        let picture = v_flex()
            .h(px(168.))
            .flex_shrink_0()
            .rounded_t(px(10.))
            .bg(theme.secondary)
            .items_center()
            .justify_center()
            .child(icon("file-question-mark").size_8().text_color(muted));
        let hash = self.single_unknown().map(|md5| {
            let md5 = SharedString::from(md5.to_owned());
            h_flex()
                .debug_selector(|| "unknown-hash".into())
                .gap_2()
                .child(
                    clipped("unknown-hash", md5.clone())
                        .flex_1()
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .text_color(muted),
                )
                .child(
                    Clipboard::new("copy-hash")
                        .value(md5)
                        .tooltip("Copy hash")
                        .accessibility_label("Copy hash"),
                )
        });
        let text = v_flex()
            .p_4()
            .gap_1()
            .child(
                clipped("details-title", title)
                    .text_lg()
                    .font_weight(FontWeight::BOLD),
            )
            .child(div().text_color(muted).child("Not in your osu! folder"))
            .children(hash);
        v_flex().flex_shrink_0().child(picture).child(text)
    }
}
