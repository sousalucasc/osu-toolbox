//! The thin bar across the bottom of the stage: play and pause, the time,
//! where the spinners, breaks and kiai are, and seeking by click, drag or
//! the arrow keys.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::playback::SKIP;
use super::{icon, SkinPreview};
use crate::preview::map::PlayMap;

/// The height of the part that takes clicks; the bar drawn in it is thinner.
const TRACK_HEIGHT: f32 = 20.0;
const RAIL_HEIGHT: f32 = 4.0;
const KNOB: f32 = 10.0;
/// Spinners are ticks taller than the bar, so a short one still shows.
const TICK_HEIGHT: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerKind {
    Spinner,
    Break,
    Kiai,
}

/// Something to see on the bar, as shares of the map's length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marker {
    pub kind: MarkerKind,
    pub from: f32,
    pub to: f32,
}

/// The time as osu! shows it: "1:05", or "1:02:05" past an hour. Before
/// the song starts it is "0:00".
pub fn clock_text(ms: f64) -> String {
    let seconds = (ms.max(0.0) / 1000.0).floor() as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// "1:23 / 3:45": where the map is, of its whole length.
pub fn time_text(now: f64, map: &PlayMap) -> String {
    format!("{} / {}", clock_text(now), clock_text(map.end))
}

/// How far `t` is into the map, from 0 at its start to 1 at its end.
pub fn share_of(t: f64, map: &PlayMap) -> f32 {
    let length = (map.end - map.start).max(1.0);
    ((t - map.start) / length).clamp(0.0, 1.0) as f32
}

/// The time at a share of the map's length.
pub fn time_at(share: f32, map: &PlayMap) -> f64 {
    map.start + f64::from(share.clamp(0.0, 1.0)) * (map.end - map.start)
}

/// The spinners, breaks and kiai of the map, from back to front.
pub fn markers(map: &PlayMap) -> Vec<Marker> {
    let span = |kind, from, to| Marker {
        kind,
        from: share_of(from, map),
        to: share_of(to, map),
    };
    let kiai = map
        .kiai
        .iter()
        .map(|(from, to)| span(MarkerKind::Kiai, *from, *to));
    let breaks = map
        .breaks
        .iter()
        .map(|b| span(MarkerKind::Break, b.start, b.end));
    let spinners = map
        .objects
        .iter()
        .filter(|o| o.is_spinner())
        .map(|o| span(MarkerKind::Spinner, o.start, o.end));
    kiai.chain(breaks).chain(spinners).collect()
}

/// A bar at `marker`'s place, centred in the track.
fn marker_bar(marker: Marker, height: f32) -> Div {
    div()
        .absolute()
        .left(relative(marker.from))
        .w(relative((marker.to - marker.from).max(0.0)))
        .min_w(px(2.0))
        .top(px((TRACK_HEIGHT - height) / 2.0))
        .h(px(height))
}

impl SkinPreview {
    pub(super) fn render_timeline(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let paused = self.playback.is_paused();
        let live = self.is_timeline_live(window);
        // Still, the time would be out of date: only the length shows.
        let time = if live {
            time_text(self.playback.play.now, self.playback.map())
        } else {
            clock_text(self.playback.map().end)
        };
        h_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(
                Button::new("play-pause")
                    .xsmall()
                    .ghost()
                    .icon(icon(if paused { "play" } else { "pause" }))
                    .accessibility_label(if paused { "Play" } else { "Pause" })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(white().opacity(0.85))
                    .child(time),
            )
            .child(self.render_track(window, cx))
    }

    fn render_track(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let map = self.playback.map();
        let played = relative(share_of(self.playback.play.now, map));
        let place = self.timeline_place.clone();
        let focused = self.timeline_focus.is_focused(window);
        let markers = markers(map).into_iter().map(|marker| match marker.kind {
            MarkerKind::Kiai => marker_bar(marker, RAIL_HEIGHT).bg(theme.warning.opacity(0.6)),
            MarkerKind::Break => marker_bar(marker, RAIL_HEIGHT).bg(white().opacity(0.35)),
            MarkerKind::Spinner => marker_bar(marker, TICK_HEIGHT)
                .rounded(px(1.0))
                .bg(theme.primary),
        });
        let rail = || {
            div()
                .absolute()
                .left_0()
                .top(px((TRACK_HEIGHT - RAIL_HEIGHT) / 2.0))
                .h(px(RAIL_HEIGHT))
                .rounded(px(RAIL_HEIGHT / 2.0))
        };
        div()
            .id("timeline-track")
            .debug_selector(|| "timeline-track".into())
            .track_focus(&self.timeline_focus)
            .role(Role::Slider)
            .aria_label(format!("Seek. {}", time_text(self.playback.play.now, map)))
            .relative()
            .flex_1()
            .min_w(px(40.0))
            .h(px(TRACK_HEIGHT))
            .cursor_pointer()
            .rounded(px(3.0))
            // Always there, so that focusing it moves nothing.
            .border_1()
            .border_color(if focused {
                theme.ring
            } else {
                theme.ring.opacity(0.0)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.timeline_focus.focus(window, cx);
                    this.dragging_timeline = true;
                    this.seek_to_x(event.position.x, cx);
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.timeline_key(&event.keystroke.key, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(rail().right_0().bg(white().opacity(0.18)))
            .children(markers)
            .when(self.is_timeline_live(window), |track| {
                track
                    .child(rail().w(played).bg(white().opacity(0.85)))
                    .child(
                        div()
                            .absolute()
                            .left(played)
                            .ml(px(-KNOB / 2.0))
                            .top(px((TRACK_HEIGHT - KNOB) / 2.0))
                            .size(px(KNOB))
                            .rounded_full()
                            .bg(white()),
                    )
            })
            .child(
                canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
    }

    /// Seeks to where `x`, in the window, is on the bar.
    pub(super) fn seek_to_x(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.timeline_place.get();
        let width = f32::from(bounds.size.width);
        if width <= 0.0 {
            return;
        }
        let share = f32::from(x - bounds.origin.x) / width;
        let t = time_at(share, self.playback.map());
        self.seek(t, cx);
    }

    /// Handles a key on the focused bar. `false` if it isn't one of its keys.
    pub(super) fn timeline_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let now = self.playback.play.now;
        match key {
            "left" => self.seek(now - SKIP, cx),
            "right" => self.seek(now + SKIP, cx),
            "space" => self.toggle_pause(cx),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{clock_text, markers, share_of, time_at, MarkerKind, PlayMap};
    use crate::preview::map::tests::parse_fixture;

    fn all_kinds() -> PlayMap {
        parse_fixture(include_str!("../../osu/beatmap/fixtures/all_kinds.osu"))
    }

    #[test]
    fn times_read_like_osus() {
        assert_eq!(clock_text(-1500.0), "0:00");
        assert_eq!(clock_text(65_400.0), "1:05");
        assert_eq!(clock_text(3_725_000.0), "1:02:05");
    }

    #[test]
    fn a_share_and_its_time_go_both_ways() {
        let map = all_kinds();
        let middle = (map.start + map.end) / 2.0;

        assert_eq!(time_at(share_of(middle, &map), &map), middle);
        assert_eq!(time_at(-1.0, &map), map.start);
        assert_eq!(time_at(2.0, &map), map.end);
    }

    #[test]
    fn a_map_of_no_length_does_not_divide_by_zero() {
        let mut map = all_kinds();
        map.end = map.start;

        assert_eq!(share_of(map.start, &map), 0.0);
        assert!(share_of(map.start + 10.0, &map).is_finite());
    }

    #[test]
    fn the_spinner_is_marked_where_it_is() {
        let map = all_kinds();
        let spinners: Vec<_> = markers(&map)
            .into_iter()
            .filter(|m| m.kind == MarkerKind::Spinner)
            .collect();

        assert_eq!(spinners.len(), 1);
        assert_eq!(spinners[0].from, share_of(3000.0, &map));
        assert_eq!(spinners[0].to, share_of(6000.0, &map));
    }

    #[test]
    fn a_map_without_breaks_or_kiai_marks_only_its_spinners() {
        let map = parse_fixture(include_str!("../../osu/beatmap/fixtures/inherited.osu"));

        assert!(markers(&map).iter().all(|m| m.kind == MarkerKind::Spinner));
    }
}
