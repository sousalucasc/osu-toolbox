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
mod timing;

pub use curve::CurveKind;
pub use parse::{parse, ParseError};
pub use path::SliderPath;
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
