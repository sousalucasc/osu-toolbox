//! What is known about the selected beatmap, or a summary of several.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex, ActiveTheme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::art::{Art, Size};
use super::motion::{self, Tween};
use super::{count, duration, number, star_pill};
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
    total: usize,
    stats: [Tween; 4],
}

impl Details {
    pub fn new() -> Self {
        Self {
            cover: Cover::new(Size::Cover),
            maps: Vec::new(),
            total: 0,
            stats: [Tween::at(0.0); 4],
        }
    }

    /// `path` is the `.osu` file of the first beatmap.
    pub fn set(&mut self, maps: Vec<Beatmap>, path: Option<PathBuf>) {
        if let Some(map) = maps.first() {
            for (stat, value) in self.stats.iter_mut().zip([map.cs, map.ar, map.od, map.hp]) {
                stat.go(value, motion::SMOOTH);
            }
            self.cover.set(path);
        }
        self.total = maps.len();
        self.maps = maps;
    }

    pub fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }

    pub fn single(&self) -> Option<&Beatmap> {
        match &self.maps[..] {
            [map] => Some(map),
            _ => None,
        }
    }

    pub fn render(&mut self, art: &Entity<Art>, window: &Window, cx: &mut App) -> Div {
        let cover = self.cover.render(art, window, cx);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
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
        let picture = div()
            .relative()
            .h(px(168.))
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
                    .bottom_3()
                    .text_color(white())
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(title),
                    )
                    .child(div().truncate().child(subtitle))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(white().opacity(0.75))
                            .child(note),
                    ),
            );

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

        v_flex()
            .flex_shrink_0()
            .child(picture)
            .child(v_flex().p_4().gap_4().child(facts).children(bars))
    }
}
