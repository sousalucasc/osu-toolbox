//! When a slider's head, ticks, repeats and tail come, ported from lazer's
//! `SliderEventGenerator.cs`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderEventKind {
    Head,
    Tick,
    Repeat,
    /// Stable judges the end of a slider a little before it: 36 ms, or half
    /// the slider if that's shorter.
    LegacyLastTick,
    Tail,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliderEvent {
    pub kind: SliderEventKind,
    pub time: f64,
    /// Where along the path it is, 0..=1.
    pub progress: f64,
    /// Which slide it is on, from 0.
    pub span: u32,
}

/// A slider's end is judged this much before it, when it's long enough
/// (`SliderEventGenerator.TAIL_LENIENCY`).
const TAIL_LENIENCY: f64 = -36.0;
/// Ticks closer than this many ms of travel to the end of a slide are
/// dropped (`SliderEventGenerator`'s `minDistanceFromEnd`).
const TICK_END_GAP_MS: f64 = 10.0;
/// Paths longer than this get no more ticks: only hand-edited maps reach it
/// (`SliderEventGenerator`'s `max_length`).
const MAX_TICKED_LENGTH: f64 = 100_000.0;
/// osu! pixels a slider travels per beat at multiplier 1
/// (`OsuHitObject.BASE_SCORING_DISTANCE`).
const BASE_DISTANCE: f64 = 100.0;

/// How long one slide takes: `length / (slider_multiplier * 100 *
/// velocity) * beat_length` (`Slider.ApplyDefaultsToSelf`).
pub fn span_duration(length: f64, slider_multiplier: f64, velocity: f64, beat_length: f64) -> f64 {
    length / (slider_multiplier * BASE_DISTANCE * velocity) * beat_length
}

/// The distance between two ticks. Maps before v8 don't let the slider
/// speed space them out (`OsuBeatmapConverter`'s `TickDistanceMultiplier`).
/// Use `f64::INFINITY` for a slider without ticks.
pub fn tick_distance(slider_multiplier: f64, velocity: f64, tick_rate: f64, version: u32) -> f64 {
    let per_beat = slider_multiplier * BASE_DISTANCE * velocity;
    let spacing = if version < 8 { 1.0 / velocity } else { 1.0 };
    per_beat / tick_rate * spacing
}

/// Every event of a slider, in time order. `length` is the path's length.
pub fn slider_events(
    start: f64,
    span_duration: f64,
    spans: u32,
    length: f64,
    tick_distance: f64,
) -> Vec<SliderEvent> {
    let spans = spans.max(1);
    // In px per ms.
    let speed = if span_duration > 0.0 {
        length / span_duration
    } else {
        0.0
    };
    let ticked_length = length.min(MAX_TICKED_LENGTH);
    let tick_distance = tick_distance.clamp(0.0, ticked_length);
    let ticks = Ticks {
        length: ticked_length,
        spacing: tick_distance,
        end_gap: speed * TICK_END_GAP_MS,
    };
    let mut events = vec![SliderEvent {
        kind: SliderEventKind::Head,
        time: start,
        progress: 0.0,
        span: 0,
    }];
    for span in 0..spans {
        let span_start = start + f64::from(span) * span_duration;
        if tick_distance != 0.0 {
            ticks.add_to(&mut events, span, span_start, span_duration);
        }
        if span < spans - 1 {
            events.push(SliderEvent {
                kind: SliderEventKind::Repeat,
                time: span_start + span_duration,
                progress: f64::from((span + 1) % 2),
                span,
            });
        }
    }
    events.push(legacy_last_tick(start, span_duration, spans));
    events.push(SliderEvent {
        kind: SliderEventKind::Tail,
        time: start + f64::from(spans) * span_duration,
        progress: f64::from(spans % 2),
        span: spans - 1,
    });
    events
}

/// Where ticks go on every slide.
struct Ticks {
    length: f64,
    spacing: f64,
    end_gap: f64,
}

impl Ticks {
    /// The ticks of one slide, in time order. They are measured from the
    /// start of the path, so the way back has them on the same spots.
    fn add_to(
        &self,
        events: &mut Vec<SliderEvent>,
        span: u32,
        span_start: f64,
        span_duration: f64,
    ) {
        let reversed = span % 2 == 1;
        let first = events.len();
        let mut distance = self.spacing;
        while distance <= self.length {
            if distance >= self.length - self.end_gap {
                break;
            }
            let progress = distance / self.length;
            let time_progress = if reversed { 1.0 - progress } else { progress };
            events.push(SliderEvent {
                kind: SliderEventKind::Tick,
                time: span_start + time_progress * span_duration,
                progress,
                span,
            });
            distance += self.spacing;
        }
        if reversed {
            events[first..].reverse();
        }
    }
}

/// Stable's hack from 2007, kept for judging: the end counts 36 ms early,
/// or at the middle of a slider shorter than 72 ms.
fn legacy_last_tick(start: f64, span_duration: f64, spans: u32) -> SliderEvent {
    let total = f64::from(spans) * span_duration;
    let final_span = spans - 1;
    let final_span_start = start + f64::from(final_span) * span_duration;
    // Written like lazer's, so the floats come out the same as stable's.
    let time = (start + total / 2.0).max(final_span_start + span_duration + TAIL_LENIENCY);
    let mut progress = if span_duration > 0.0 {
        (time - final_span_start) / span_duration
    } else {
        0.0
    };
    if spans % 2 == 0 {
        progress = 1.0 - progress;
    }
    SliderEvent {
        kind: SliderEventKind::LegacyLastTick,
        time,
        progress,
        span: final_span,
    }
}

#[cfg(test)]
mod tests {
    use crate::osu::beatmap::{
        slider_events, span_duration, tick_distance, SliderEvent, SliderEventKind,
    };
    use SliderEventKind::*;

    fn kinds_and_times(events: &[SliderEvent]) -> Vec<(SliderEventKind, f64)> {
        events.iter().map(|e| (e.kind, e.time)).collect()
    }

    #[test]
    fn a_slide_takes_its_length_over_the_speed() {
        // 100 px at 1.4 * 100 * 2 px per beat of 500 ms.
        let duration = span_duration(100.0, 1.4, 2.0, 500.0);
        assert!((duration - 178.571_428).abs() < 1e-3, "{duration}");
    }

    #[test]
    fn old_maps_space_ticks_without_the_slider_speed() {
        assert_eq!(
            (
                tick_distance(1.4, 2.0, 1.0, 7),
                tick_distance(1.4, 2.0, 1.0, 8)
            ),
            (140.0, 280.0)
        );
    }

    #[test]
    fn ticks_and_repeats_fall_where_lazer_puts_them() {
        // 100 px slides of one 500 ms beat, two of them, two ticks a beat.
        let span = span_duration(100.0, 1.0, 1.0, 500.0);
        let ticks = tick_distance(1.0, 1.0, 2.0, 14);
        let events = slider_events(1000.0, span, 2, 100.0, ticks);
        assert_eq!(
            kinds_and_times(&events),
            vec![
                (Head, 1000.0),
                (Tick, 1250.0),
                (Repeat, 1500.0),
                (Tick, 1750.0),
                (LegacyLastTick, 1964.0),
                (Tail, 2000.0),
            ]
        );
    }

    #[test]
    fn events_know_where_they_are_on_the_path() {
        let events = slider_events(1000.0, 500.0, 2, 100.0, 50.0);
        let places: Vec<(f64, u32)> = events.iter().map(|e| (e.progress, e.span)).collect();
        // The legacy last tick is 36 ms before the end of the way back:
        // 1 - 464 / 500 along the path.
        let last_tick = 1.0 - 464.0 / 500.0;
        assert_eq!(places.len(), 6);
        assert_eq!(&places[..4], &[(0.0, 0), (0.5, 0), (1.0, 0), (0.5, 1)]);
        assert!((places[4].0 - last_tick).abs() < 1e-9 && places[4].1 == 1);
        assert_eq!(places[5], (0.0, 1));
    }

    #[test]
    fn a_tick_too_close_to_the_end_is_dropped() {
        // At 0.2 px/ms, ticks within 10 ms (2 px) of the end are dropped. A
        // tick at 100 px is exactly 2 px from the end of a 102 px slide.
        let count_ticks = |length: f64| {
            let span = length / 0.2;
            slider_events(0.0, span, 1, length, 50.0)
                .iter()
                .filter(|e| e.kind == Tick)
                .count()
        };
        assert_eq!((count_ticks(102.0), count_ticks(102.5)), (1, 2));
    }

    #[test]
    fn legacy_last_tick_is_36ms_before_the_end() {
        let last_tick = |span: f64| {
            let events = slider_events(1000.0, span, 1, 100.0, f64::INFINITY);
            events
                .iter()
                .find(|e| e.kind == LegacyLastTick)
                .unwrap()
                .time
        };
        // Unless the slider is shorter than 72 ms: then at its middle.
        assert_eq!((last_tick(500.0), last_tick(60.0)), (1464.0, 1030.0));
    }

    #[test]
    fn a_slider_without_ticks_has_none() {
        let events = slider_events(0.0, 500.0, 1, 100.0, f64::INFINITY);
        assert_eq!(
            events.iter().map(|e| e.kind).collect::<Vec<_>>(),
            vec![Head, LegacyLastTick, Tail]
        );
    }

    #[test]
    fn a_slider_of_no_length_has_no_ticks_and_no_hang() {
        let events = slider_events(0.0, 0.0, 3, 0.0, 50.0);
        assert!(events.iter().all(|e| e.kind != Tick));
    }
}
