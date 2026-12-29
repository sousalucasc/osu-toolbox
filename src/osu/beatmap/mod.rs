//! Reads a whole `.osu` file the way osu! does: its settings, timing points
//! and hit objects, and the shapes and events of its sliders.
//!
//! This is the full reader the gameplay preview needs. The quick one that
//! only describes a file for the library is `beatmap_file`.
//!
//! The rules are ported from osu!lazer, which reads stable's files the way
//! stable does: `LegacyBeatmapDecoder.cs` and `ConvertHitObjectParser.cs`
//! for the file, `SliderPath.cs` and osu-framework's `PathApproximator.cs`
//! for curves, `SliderEventGenerator.cs` for ticks and `OsuBeatmapProcessor.cs`
//! for stacking.
//!
//! Positions are osu! pixels (the playfield is 512x384) and times are
//! milliseconds from the start of the song.

// Nothing outside the tests uses the reader yet: the gameplay preview, built
// next, does.
#![cfg_attr(not(test), allow(dead_code, unused_imports))]

mod curve;
mod parse;
mod path;
mod slider_events;
mod stacking;
mod timing;

pub use curve::CurveKind;
pub use parse::{parse, ParseError};
pub use path::SliderPath;
pub use slider_events::{
    slider_events, span_duration, tick_distance, SliderEvent, SliderEventKind,
};
pub use stacking::{stack, Stackable};
pub use timing::{Timing, TimingPoint};

/// A place on the playfield, in osu! pixels.
pub type Point = (f32, f32);

#[derive(Debug, Clone, PartialEq)]
pub struct Beatmap {
    /// The `osu file format v14` number. Old versions follow older rules.
    pub version: u32,
    pub general: General,
    pub metadata: Metadata,
    pub difficulty: Difficulty,
    /// The background image's file name, relative to the map's folder.
    pub background: Option<String>,
    pub breaks: Vec<Break>,
    pub timing: Timing,
    /// Sorted by time.
    pub objects: Vec<HitObject>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct General {
    /// Relative to the map's folder, with `/` between folders.
    pub audio_file: String,
    /// Silence before the song starts.
    pub audio_lead_in: f64,
    /// -1 when the map doesn't set one.
    pub preview_time: f64,
    pub countdown: Countdown,
    /// The set timing points use when they don't name one.
    pub sample_set: SampleSet,
    pub stack_leniency: f32,
    /// 0 osu!, 1 taiko, 2 catch, 3 mania.
    pub mode: u8,
}

/// The countdown before the first object, and how fast it counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Countdown {
    None,
    Normal,
    Half,
    Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleSet {
    Normal,
    Soft,
    Drum,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub artist: String,
    pub title: String,
    /// The difficulty's name.
    pub version: String,
    pub creator: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Difficulty {
    pub hp: f32,
    pub cs: f32,
    pub od: f32,
    pub ar: f32,
    pub slider_multiplier: f64,
    pub slider_tick_rate: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Break {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HitObject {
    /// Where it is before stacking. A spinner is always in the middle.
    pub pos: Point,
    pub time: f64,
    /// Whether a new combo starts here. osu! also starts one on the first
    /// object, after a spinner and after a break, and that is included.
    pub new_combo: bool,
    /// How many combo colours to skip, only on objects the file marks as a
    /// new combo.
    pub combo_skip: u8,
    pub sounds: Sounds,
    pub samples: HitSample,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Circle,
    Slider {
        curve: CurveKind,
        /// The control points, the object's own position first.
        points: Vec<Point>,
        /// How many times the ball travels the path: 1 without repeats.
        repeats: u32,
        /// How long the path is meant to be. 0 when the file doesn't say,
        /// which keeps the curve's own length.
        length: f64,
        /// One per edge: the head, each repeat, then the tail.
        edge_sounds: Vec<Sounds>,
        /// The normal and addition sets of each edge. `None` is "auto", as in
        /// [`HitSample`].
        edge_samples: Vec<(Option<SampleSet>, Option<SampleSet>)>,
    },
    Spinner {
        end: f64,
    },
}

/// The additions a hit plays besides the normal sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sounds {
    pub whistle: bool,
    pub finish: bool,
    pub clap: bool,
}

/// The samples an object asks for. Zeros and `None` mean "auto": the normal
/// set then comes from the timing point, the addition set is the same as the
/// normal one, and index and volume come from the timing point.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HitSample {
    pub normal: Option<SampleSet>,
    pub addition: Option<SampleSet>,
    pub index: u32,
    /// 0..=100.
    pub volume: u8,
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;
    use std::time::Instant;

    use super::*;

    /// A slider's path and events, from its parsed fields.
    fn slider_parts(map: &Beatmap, object: &HitObject) -> (SliderPath, Vec<SliderEvent>) {
        let Kind::Slider {
            curve,
            points,
            repeats,
            length,
            ..
        } = &object.kind
        else {
            panic!("not a slider");
        };
        let path = SliderPath::new(*curve, points, *length);
        let difficulty = &map.difficulty;
        let velocity = map.timing.velocity_at(object.time);
        let span = span_duration(
            path.length(),
            difficulty.slider_multiplier,
            velocity,
            map.timing.beat_length_at(object.time),
        );
        let ticks = tick_distance(
            difficulty.slider_multiplier,
            velocity,
            difficulty.slider_tick_rate,
            map.version,
        );
        let events = slider_events(object.time, span, *repeats, path.length(), ticks);
        (path, events)
    }

    #[test]
    fn a_parsed_slider_gets_its_path_and_events() {
        let map = parse(include_str!("fixtures/all_kinds.osu")).unwrap();
        let (path, events) = slider_parts(&map, &map.objects[1]);
        // The curve is about 114.8 px, so it is extended to 140. At 1.8 *
        // 100 px per 500 ms beat, a slide takes 140 / 180 * 500 ms.
        assert_eq!(path.length(), 140.0);
        let span = 140.0 / 180.0 * 500.0;
        let tick_out = 1500.0 + 90.0 / 140.0 * span;
        let tick_back = 1500.0 + span + (1.0 - 90.0 / 140.0) * span;
        let expected = [
            (SliderEventKind::Head, 1500.0),
            (SliderEventKind::Tick, tick_out),
            (SliderEventKind::Repeat, 1500.0 + span),
            (SliderEventKind::Tick, tick_back),
            (SliderEventKind::LegacyLastTick, 1500.0 + 2.0 * span - 36.0),
            (SliderEventKind::Tail, 1500.0 + 2.0 * span),
        ];
        assert_eq!(events.len(), expected.len());
        for (event, (kind, time)) in events.iter().zip(expected) {
            assert_eq!(event.kind, kind);
            assert!((event.time - time).abs() < 1e-6, "{event:?} vs {time}");
        }
    }

    /// A dense map: 2000 objects, half of them sliders of every kind, some
    /// long and repeating.
    fn huge_map() -> String {
        let mut text = String::from(
            "osu file format v14\n\n[General]\nAudioFilename: a.mp3\n\n[Difficulty]\n\
             SliderMultiplier:1.8\nSliderTickRate:2\n\n[TimingPoints]\n0,300,4,2,0,70,1,0\n",
        );
        for n in 1..200 {
            let speed = -50 - (n % 7) * 25;
            writeln!(text, "{},{speed},4,2,0,70,0,{}", n * 1500, n % 2).unwrap();
        }
        text.push_str("\n[HitObjects]\n");
        for n in 0..2000 {
            let time = n * 150;
            let x = 40 + (n * 37) % 430;
            let y = 40 + (n * 53) % 300;
            let line = match n % 8 {
                0 | 2 | 4 | 6 => format!("{x},{y},{time},1,0,0:0:0:0:"),
                1 => format!(
                    "{x},{y},{time},2,0,B|{}:{}|{}:{}|{}:{}|{}:{},3,300",
                    x + 60,
                    y - 40,
                    x + 120,
                    y + 30,
                    x + 120,
                    y + 30,
                    x + 200,
                    y - 20
                ),
                3 => format!(
                    "{x},{y},{time},2,0,P|{}:{}|{}:{},1,180",
                    x + 50,
                    y + 60,
                    x + 120,
                    y
                ),
                5 => format!("{x},{y},{time},2,0,L|{}:{},5,90", x + 90, y),
                _ => format!(
                    "{x},{y},{time},2,0,C|{}:{}|{}:{}|{}:{},2,400",
                    x + 40,
                    y + 80,
                    x + 100,
                    y - 20,
                    x + 160,
                    y + 60
                ),
            };
            text.push_str(&line);
            text.push('\n');
        }
        text
    }

    #[test]
    #[ignore = "a measurement: run with --release -- --ignored --nocapture"]
    fn parse_speed() {
        let text = huge_map();
        let runs = 20;
        let started = Instant::now();
        let mut slider_count = 0;
        for _ in 0..runs {
            let map = parse(&text).unwrap();
            slider_count = 0;
            for object in &map.objects {
                if matches!(object.kind, Kind::Slider { .. }) {
                    let (path, events) = slider_parts(&map, object);
                    assert!(path.length() > 0.0 && !events.is_empty());
                    slider_count += 1;
                }
            }
        }
        let each = started.elapsed() / runs;
        println!("parse + {slider_count} slider paths and events of 2000 objects: {each:?}");
    }
}
