//! Reads the text of a `.osu` file into a [`Beatmap`].

use std::fmt;

use super::{
    Beatmap, Break, Countdown, CurveKind, Difficulty, General, HitObject, HitSample, Kind,
    Metadata, Point, SampleSet, Sounds, Timing, TimingPoint,
};

/// A line osu! can't read, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Counted from 1.
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

/// Reads a whole `.osu` file. Unlike osu!, which skips a line it can't read,
/// any such line fails the whole file, so a broken map is never half played.
pub fn parse(text: &str) -> Result<Beatmap, ParseError> {
    let mut reader = Reader::new(version_of(text));
    for (index, line) in text.lines().enumerate() {
        reader.read_line(line).map_err(|message| ParseError {
            line: index + 1,
            message,
        })?;
    }
    Ok(reader.finish())
}

/// The newest file format; also what osu! assumes without a header
/// (`LegacyDecoder.LATEST_VERSION`).
const LATEST_VERSION: u32 = 14;
/// Files from lazer keep fractions in positions; older ones are cut to whole
/// pixels (`LegacyBeatmapEncoder.FIRST_LAZER_VERSION`).
const FIRST_LAZER_VERSION: u32 = 128;
/// Files before v5 play this many ms late
/// (`LegacyBeatmapDecoder.EARLY_VERSION_TIMING_OFFSET`).
const EARLY_VERSION_OFFSET: f64 = 24.0;
/// The largest coordinate osu! accepts (`Parsing.MAX_COORDINATE_VALUE`).
const MAX_COORDINATE: f64 = 131072.0;
/// The largest other number (`Parsing.MAX_PARSE_VALUE`).
const MAX_NUMBER: f64 = i32::MAX as f64;
/// Where a spinner always is: the middle of the playfield.
const SPINNER_POS: Point = (256.0, 192.0);
/// A slider can't repeat more than this (`ConvertHitObjectParser`).
const MAX_SLIDES: i32 = 9000;
/// Videos, which are never the background (`SupportedExtensions`).
const VIDEO_EXTENSIONS: [&str; 7] = [".mp4", ".mov", ".avi", ".flv", ".mpg", ".wmv", ".m4v"];

/// The number in `osu file format v14`, from the first line with text.
fn version_of(text: &str) -> u32 {
    let first = text
        .lines()
        .map(|line| line.trim_start_matches('\u{feff}').trim())
        .find(|line| !line.is_empty());
    let Some(header) = first.and_then(|line| line.strip_prefix("osu file format v")) else {
        return LATEST_VERSION;
    };
    header.parse().unwrap_or(LATEST_VERSION)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    /// The header, before any section.
    Start,
    General,
    Metadata,
    Difficulty,
    Events,
    TimingPoints,
    HitObjects,
    /// Editor, Colours and anything else the preview doesn't need.
    Ignored,
}

impl Section {
    fn named(name: &str) -> Self {
        match name {
            "General" => Self::General,
            "Metadata" => Self::Metadata,
            "Difficulty" => Self::Difficulty,
            "Events" => Self::Events,
            "TimingPoints" => Self::TimingPoints,
            "HitObjects" => Self::HitObjects,
            _ => Self::Ignored,
        }
    }
}

/// Everything read so far.
struct Reader {
    version: u32,
    /// Added to every time.
    offset: f64,
    section: Section,
    general: General,
    /// What timing points use when they leave it out.
    default_volume: u8,
    metadata: Metadata,
    difficulty: Difficulty,
    approach_rate: Option<f32>,
    background: Option<String>,
    breaks: Vec<Break>,
    points: Vec<TimingPoint>,
    objects: Vec<HitObject>,
}

impl Reader {
    fn new(version: u32) -> Self {
        let offset = if version < 5 {
            EARLY_VERSION_OFFSET
        } else {
            0.0
        };
        Self {
            version,
            offset,
            section: Section::Start,
            general: General {
                audio_file: String::new(),
                audio_lead_in: 0.0,
                preview_time: -1.0,
                // osu! wiki, file format: `Countdown` defaults to 1. (lazer
                // starts at none, but stable's default is what maps expect.)
                countdown: Countdown::Normal,
                sample_set: SampleSet::Normal,
                stack_leniency: 0.7,
                mode: 0,
            },
            default_volume: 100,
            metadata: Metadata::default(),
            // `BeatmapDifficulty` defaults.
            difficulty: Difficulty {
                hp: 5.0,
                cs: 5.0,
                od: 5.0,
                ar: 5.0,
                slider_multiplier: 1.4,
                slider_tick_rate: 1.0,
            },
            approach_rate: None,
            background: None,
            breaks: Vec::new(),
            points: Vec::new(),
            objects: Vec::new(),
        }
    }

    fn read_line(&mut self, line: &str) -> Result<(), String> {
        let line = line.trim_start_matches('\u{feff}');
        if line.trim().is_empty() || line.trim_start().starts_with("//") {
            return Ok(());
        }
        // Titles may hold `//`, so comments only end lines elsewhere.
        let line = if self.section == Section::Metadata {
            line
        } else {
            without_comment(line)
        };
        let line = line.trim_end();
        if line.starts_with('[') && line.ends_with(']') {
            self.section = Section::named(&line[1..line.len() - 1]);
            return Ok(());
        }
        match self.section {
            Section::General => self.read_general(line),
            Section::Metadata => {
                self.read_metadata(line);
                Ok(())
            }
            Section::Difficulty => self.read_difficulty(line),
            Section::Events => self.read_event(line),
            Section::TimingPoints => self.read_timing_point(line),
            Section::HitObjects => self.read_hit_object(line),
            Section::Start | Section::Ignored => Ok(()),
        }
    }

    fn read_general(&mut self, line: &str) -> Result<(), String> {
        let (key, value) = key_and_value(line);
        let general = &mut self.general;
        match key {
            "AudioFilename" => general.audio_file = standard_path(value),
            "AudioLeadIn" => general.audio_lead_in = f64::from(parse_int(value)?),
            "PreviewTime" => {
                let time = parse_int(value)?;
                general.preview_time = if time == -1 {
                    -1.0
                } else {
                    f64::from(time) + self.offset
                };
            }
            "Countdown" => general.countdown = countdown_named(value)?,
            "SampleSet" => general.sample_set = timing_sample_set(sample_bank_named(value)?),
            "SampleVolume" => self.default_volume = volume(parse_int(value)?),
            "StackLeniency" => general.stack_leniency = parse_f32(value, MAX_NUMBER)?,
            "Mode" => {
                let mode = parse_int(value)?;
                general.mode = u8::try_from(mode).map_err(|_| format!("unknown mode {mode}"))?;
            }
            _ => {}
        }
        Ok(())
    }

    fn read_metadata(&mut self, line: &str) {
        let (key, value) = key_and_value(line);
        let metadata = &mut self.metadata;
        match key {
            "Title" => metadata.title = value.to_string(),
            "Artist" => metadata.artist = value.to_string(),
            "Creator" => metadata.creator = value.to_string(),
            "Version" => metadata.version = value.to_string(),
            _ => {}
        }
    }

    fn read_difficulty(&mut self, line: &str) -> Result<(), String> {
        let (key, value) = key_and_value(line);
        let difficulty = &mut self.difficulty;
        match key {
            "HPDrainRate" => difficulty.hp = parse_f32(value, MAX_NUMBER)?,
            "CircleSize" => difficulty.cs = parse_f32(value, MAX_NUMBER)?,
            "OverallDifficulty" => difficulty.od = parse_f32(value, MAX_NUMBER)?,
            "ApproachRate" => self.approach_rate = Some(parse_f32(value, MAX_NUMBER)?),
            "SliderMultiplier" => difficulty.slider_multiplier = parse_f64(value, MAX_NUMBER)?,
            "SliderTickRate" => difficulty.slider_tick_rate = parse_f64(value, MAX_NUMBER)?,
            _ => {}
        }
        Ok(())
    }

    fn read_event(&mut self, line: &str) -> Result<(), String> {
        let fields: Vec<&str> = line.split(',').collect();
        match fields[0] {
            "0" | "Background" => {
                if let Some(file) = fields.get(2) {
                    self.background = Some(clean_file_name(file));
                }
            }
            "1" | "Video" => {
                // Some old maps mark their background as a video.
                if let Some(file) = fields.get(2) {
                    let file = clean_file_name(file);
                    if !is_video(&file) {
                        self.background = Some(file);
                    }
                }
            }
            "2" | "Break" => {
                let (Some(start), Some(end)) = (fields.get(1), fields.get(2)) else {
                    return Err("a break needs a start and an end".to_string());
                };
                let start = parse_f64(start, MAX_NUMBER)? + self.offset;
                let end = parse_f64(end, MAX_NUMBER)? + self.offset;
                self.breaks.push(Break {
                    start,
                    end: end.max(start),
                });
            }
            "4" | "Sprite" => {
                // Some old maps have no background, only a storyboard
                // sprite, and osu! shows the first one instead.
                if self.background.is_none() {
                    if let Some(file) = fields.get(3) {
                        self.background = Some(clean_file_name(file));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn read_timing_point(&mut self, line: &str) -> Result<(), String> {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if fields.len() < 2 {
            return Err("a timing point needs a time and a beat length".to_string());
        }
        let time = parse_f64(fields[0], MAX_NUMBER)? + self.offset;
        // NaN is allowed: some maps use it to turn slider ticks off.
        let mut beat_length = parse_f64_or_nan(fields[1], MAX_NUMBER)?;
        let mut point = TimingPoint {
            time,
            beat_length,
            meter: 4,
            sample_set: self.general.sample_set,
            sample_index: 0,
            volume: self.default_volume,
            uninherited: true,
            kiai: false,
        };
        if let Some(meter) = fields.get(2) {
            if !meter.starts_with('0') {
                point.meter = parse_count(meter)?;
            }
        }
        if let Some(set) = fields.get(3) {
            point.sample_set = timing_sample_set(parse_int(set)?);
        }
        if let Some(index) = fields.get(4) {
            point.sample_index = parse_count(index)?;
        }
        if let Some(value) = fields.get(5) {
            point.volume = volume(parse_int(value)?);
        }
        if let Some(uninherited) = fields.get(6) {
            point.uninherited = uninherited.starts_with('1');
        }
        if let Some(effects) = fields.get(7) {
            point.kiai = parse_int(effects)? & 1 != 0;
        }
        if point.uninherited {
            if beat_length.is_nan() {
                return Err("a red line's beat length can't be NaN".to_string());
            }
            // `TimingControlPoint.BeatLengthBindable` keeps it in 6..=60000.
            beat_length = beat_length.clamp(6.0, 60000.0);
            point.beat_length = beat_length;
        }
        self.points.push(point);
        Ok(())
    }

    fn read_hit_object(&mut self, line: &str) -> Result<(), String> {
        let after_spinner = matches!(
            self.objects.last(),
            Some(HitObject {
                kind: Kind::Spinner { .. },
                ..
            })
        );
        let first = self.objects.is_empty();
        if let Some(mut object) = self.hit_object(line)? {
            if !matches!(object.kind, Kind::Spinner { .. }) && (first || after_spinner) {
                object.new_combo = true;
            }
            self.objects.push(object);
        }
        Ok(())
    }

    /// One line of [HitObjects], as `ConvertHitObjectParser.Parse` reads it.
    /// Mania's hold notes give `None`.
    fn hit_object(&self, line: &str) -> Result<Option<HitObject>, String> {
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() < 5 {
            return Err("a hit object needs at least 5 fields".to_string());
        }
        let x = parse_f64(fields[0], MAX_COORDINATE)?.clamp(0.0, 512.0) as f32;
        let y = parse_f64(fields[1], MAX_COORDINATE)?.clamp(0.0, 512.0) as f32;
        let time = parse_f64(fields[2], MAX_NUMBER)? + self.offset;
        let kind_bits = parse_int(fields[3])?;
        let file_new_combo = kind_bits & 4 != 0;
        let combo_skip = if file_new_combo {
            ((kind_bits >> 4) & 0b111) as u8
        } else {
            0
        };
        let sounds = sounds_of(parse_int(fields[4])?);
        let mut object = HitObject {
            pos: self.position(x, y),
            time,
            new_combo: file_new_combo,
            combo_skip,
            sounds,
            samples: HitSample::default(),
            kind: Kind::Circle,
        };
        if kind_bits & 1 != 0 {
            if let Some(samples) = fields.get(5) {
                read_samples(samples, &mut object.samples, false)?;
            }
        } else if kind_bits & 2 != 0 {
            if let Some(samples) = fields.get(10) {
                // lazer reads only the sets here (`banksOnly`).
                read_samples(samples, &mut object.samples, true)?;
            }
            object.kind = self.slider(&fields, object.pos, sounds, object.samples)?;
        } else if kind_bits & 8 != 0 {
            let end = fields.get(5).ok_or("a spinner needs an end time")?;
            let end = parse_f64(end, MAX_NUMBER)? + self.offset;
            if let Some(samples) = fields.get(6) {
                read_samples(samples, &mut object.samples, false)?;
            }
            object.pos = SPINNER_POS;
            object.combo_skip = 0;
            object.kind = Kind::Spinner { end: end.max(time) };
        } else if kind_bits & 128 != 0 {
            return Ok(None);
        } else {
            return Err(format!("unknown hit object type {kind_bits}"));
        }
        Ok(Some(object))
    }

    fn slider(
        &self,
        fields: &[&str],
        pos: Point,
        sounds: Sounds,
        samples: HitSample,
    ) -> Result<Kind, String> {
        let (Some(curve_text), Some(slides)) = (fields.get(5), fields.get(6)) else {
            return Err("a slider needs its points and repeats".to_string());
        };
        let slides = parse_int(slides)?;
        if slides > MAX_SLIDES {
            return Err(format!("{slides} repeats is too many"));
        }
        // osu! counts the first slide as a repeat, so 0 is 1 as well.
        let repeats = slides.max(1) as u32;
        let mut length = 0.0;
        if let Some(text) = fields.get(7) {
            length = parse_f64(text, MAX_COORDINATE)?.max(0.0);
        }
        let (curve, points) = self.curve(curve_text, pos)?;
        let edges = repeats as usize + 1;
        let mut edge_sounds = vec![sounds; edges];
        if let Some(text) = fields.get(8).filter(|text| !text.is_empty()) {
            for (edge, value) in edge_sounds.iter_mut().zip(text.split('|')) {
                // Like `int.TryParse`: anything else is no sound.
                *edge = sounds_of(value.parse().unwrap_or(0));
            }
        }
        let mut edge_samples = vec![samples; edges];
        if let Some(text) = fields.get(9).filter(|text| !text.is_empty()) {
            for (edge, value) in edge_samples.iter_mut().zip(text.split('|')) {
                read_samples(value, edge, true)?;
            }
        }
        Ok(Kind::Slider {
            curve,
            points,
            repeats,
            length,
            edge_sounds,
            edge_samples: edge_samples
                .iter()
                .map(|sample| (sample.normal, sample.addition))
                .collect(),
        })
    }

    /// `B|250:100|300:150`: the kind, then the points after the object's
    /// own, which comes first in the result.
    fn curve(&self, text: &str, pos: Point) -> Result<(CurveKind, Vec<Point>), String> {
        let mut kind = None;
        let mut points = vec![pos];
        for part in text.split('|') {
            if part.starts_with(|c: char| c.is_alphabetic()) {
                // Stable files have one kind, at the start. lazer's own files
                // may change kinds midway, which isn't supported here.
                kind.get_or_insert(curve_kind_named(part));
                continue;
            }
            let Some((x, y)) = part.split_once(':') else {
                return Err(format!("{part:?} is not a slider point"));
            };
            let x = parse_f64(x, MAX_COORDINATE)? as f32;
            let y = parse_f64(y, MAX_COORDINATE)? as f32;
            points.push(self.position(x, y));
        }
        let kind = kind.ok_or("a slider needs a curve kind")?;
        Ok((kind, points))
    }

    /// Stable's files keep whole pixels: lazer cuts the fraction off.
    fn position(&self, x: f32, y: f32) -> Point {
        if self.version >= FIRST_LAZER_VERSION {
            (x, y)
        } else {
            (x.trunc(), y.trunc())
        }
    }

    fn finish(mut self) -> Beatmap {
        let mut difficulty = self.difficulty;
        difficulty.ar = self.approach_rate.unwrap_or(difficulty.od);
        let difficulty = limited(difficulty, self.general.mode);
        // Hand-edited files can be out of order. The sort is stable, so
        // objects at the same time keep the file's order.
        self.objects.sort_by(|a, b| a.time.total_cmp(&b.time));
        start_combos_after_spinners(&mut self.objects);
        start_combos_after_breaks(&mut self.objects, &self.breaks);
        Beatmap {
            version: self.version,
            general: self.general,
            metadata: self.metadata,
            difficulty,
            background: self.background,
            breaks: self.breaks,
            timing: Timing::new(self.points),
            objects: self.objects,
        }
    }
}

/// The ranges lazer allows (`LegacyBeatmapDecoder.applyDifficultyRestrictions`).
fn limited(difficulty: Difficulty, mode: u8) -> Difficulty {
    let mania = mode == 3;
    let cs = if mania {
        difficulty.cs.clamp(1.0, 18.0)
    } else {
        difficulty.cs.clamp(0.0, 10.0)
    };
    Difficulty {
        hp: difficulty.hp.clamp(0.0, 10.0),
        cs,
        od: difficulty.od.clamp(0.0, 10.0),
        ar: difficulty.ar.clamp(0.0, 10.0),
        slider_multiplier: difficulty.slider_multiplier.clamp(0.4, 3.6),
        slider_tick_rate: difficulty.slider_tick_rate.clamp(0.5, 8.0),
    }
}

/// The first object and the first one after a spinner start a combo, unless
/// they are spinners themselves (`OsuBeatmapProcessor.PreProcess`).
fn start_combos_after_spinners(objects: &mut [HitObject]) {
    let mut previous_was_spinner = true;
    for object in objects {
        let is_spinner = matches!(object.kind, Kind::Spinner { .. });
        if !is_spinner && previous_was_spinner {
            object.new_combo = true;
        }
        previous_was_spinner = is_spinner;
    }
}

/// The first object after a break starts a combo
/// (`LegacyBeatmapDecoder.postProcessBreaks`).
fn start_combos_after_breaks(objects: &mut [HitObject], breaks: &[Break]) {
    let mut next_break = 0;
    for object in objects {
        let mut after_break = false;
        while next_break < breaks.len() && breaks[next_break].end < object.time {
            after_break = true;
            next_break += 1;
        }
        if after_break {
            object.new_combo = true;
        }
    }
}

/// `normal:addition:index:volume:file`, or just `normal:addition` when
/// `sets_only`. Missing parts keep what `samples` had.
/// (`ConvertHitObjectParser.readCustomSampleBanks`)
fn read_samples(text: &str, samples: &mut HitSample, sets_only: bool) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let mut parts = text.split(':');
    let normal = hit_sample_set(parse_int(parts.next().unwrap_or("0"))?);
    let addition = hit_sample_set(parse_int(parts.next().unwrap_or("0"))?);
    samples.normal = normal;
    samples.addition = addition;
    if sets_only {
        return Ok(());
    }
    if let Some(index) = parts.next() {
        samples.index = parse_int(index)?.max(0) as u32;
    }
    if let Some(value) = parts.next() {
        samples.volume = volume(parse_int(value)?);
    }
    Ok(())
}

/// A set inside a hit object: 0 is "auto", and numbers osu! doesn't know are
/// normal.
fn hit_sample_set(bank: i32) -> Option<SampleSet> {
    match bank {
        0 => None,
        2 => Some(SampleSet::Soft),
        3 => Some(SampleSet::Drum),
        _ => Some(SampleSet::Normal),
    }
}

/// A set on a timing point or in [General], where "none" means normal.
fn timing_sample_set(bank: i32) -> SampleSet {
    hit_sample_set(bank).unwrap_or(SampleSet::Normal)
}

/// [General]'s `SampleSet` is a name, though a number works too.
fn sample_bank_named(value: &str) -> Result<i32, String> {
    match value {
        "None" => Ok(0),
        "Normal" => Ok(1),
        "Soft" => Ok(2),
        "Drum" => Ok(3),
        _ => parse_int(value),
    }
}

fn countdown_named(value: &str) -> Result<Countdown, String> {
    match value {
        "0" | "None" => Ok(Countdown::None),
        "1" | "Normal" => Ok(Countdown::Normal),
        "2" | "HalfSpeed" => Ok(Countdown::Half),
        "3" | "DoubleSpeed" => Ok(Countdown::Double),
        _ => Err(format!("unknown countdown {value:?}")),
    }
}

/// `ConvertHitObjectParser.convertPathType`: an unknown letter is catmull.
fn curve_kind_named(name: &str) -> CurveKind {
    match name.chars().next() {
        Some('B') => CurveKind::Bezier,
        Some('L') => CurveKind::Linear,
        Some('P') => CurveKind::PerfectCircle,
        _ => CurveKind::Catmull,
    }
}

fn sounds_of(bits: i32) -> Sounds {
    Sounds {
        whistle: bits & 2 != 0,
        finish: bits & 4 != 0,
        clap: bits & 8 != 0,
    }
}

fn volume(value: i32) -> u8 {
    value.clamp(0, 100) as u8
}

fn key_and_value(line: &str) -> (&str, &str) {
    match line.split_once(':') {
        Some((key, value)) => (key.trim(), value.trim()),
        None => (line.trim(), ""),
    }
}

fn without_comment(line: &str) -> &str {
    match line.find("//") {
        Some(index) if index > 0 => &line[..index],
        _ => line,
    }
}

/// Paths in maps may use `\`, osu! reads them with `/`.
fn standard_path(path: &str) -> String {
    path.replace('\\', "/")
}

/// `"bg.jpg"` to `bg.jpg` (`LegacyDecoder.CleanFilename`).
fn clean_file_name(name: &str) -> String {
    standard_path(name.replace("\\\\", "\\").trim_matches('"'))
}

fn is_video(file: &str) -> bool {
    let lower = file.to_lowercase();
    VIDEO_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

fn parse_int(text: &str) -> Result<i32, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("{text:?} is not a whole number"))
}

/// A whole number that can't be negative.
fn parse_count(text: &str) -> Result<u32, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("{text:?} is not a count"))
}

fn parse_f64(text: &str, limit: f64) -> Result<f64, String> {
    let value = parse_f64_or_nan(text, limit)?;
    if value.is_nan() {
        return Err(format!("{text:?} is not a number"));
    }
    Ok(value)
}

/// Like `Parsing.ParseDouble`: numbers past `limit` are refused.
fn parse_f64_or_nan(text: &str, limit: f64) -> Result<f64, String> {
    let value: f64 = text
        .trim()
        .parse()
        .map_err(|_| format!("{text:?} is not a number"))?;
    if value.abs() > limit {
        return Err(format!("{text:?} is too big"));
    }
    Ok(value)
}

fn parse_f32(text: &str, limit: f64) -> Result<f32, String> {
    Ok(parse_f64(text, limit)? as f32)
}

#[cfg(test)]
mod tests {
    use crate::osu::beatmap::{
        parse, Beatmap, Break, Countdown, CurveKind, Difficulty, HitSample, Kind, ParseError,
        SampleSet, Sounds,
    };

    const ALL_KINDS: &str = include_str!("fixtures/all_kinds.osu");
    const INHERITED: &str = include_str!("fixtures/inherited.osu");
    const BROKEN: &str = include_str!("fixtures/broken.osu");
    const TAIKO: &str = include_str!("fixtures/taiko.osu");

    fn all_kinds() -> Beatmap {
        parse(ALL_KINDS).unwrap()
    }

    const NO_SOUNDS: Sounds = Sounds {
        whistle: false,
        finish: false,
        clap: false,
    };

    #[test]
    fn parses_the_general_section() {
        let general = all_kinds().general;
        assert_eq!(general.audio_file, "audio.mp3");
        assert_eq!(general.audio_lead_in, 500.0);
        assert_eq!(general.preview_time, 12000.0);
        assert_eq!(general.countdown, Countdown::Half);
        assert_eq!(general.sample_set, SampleSet::Soft);
        assert_eq!(general.stack_leniency, 0.5);
        assert_eq!(general.mode, 0);
    }

    #[test]
    fn parses_the_metadata_without_cutting_comments() {
        let map = all_kinds();
        assert_eq!(map.version, 14);
        assert_eq!(map.metadata.title, "Test Song");
        assert_eq!(map.metadata.artist, "Some Artist");
        assert_eq!(map.metadata.creator, "Nyash");
        // `//` only starts a comment outside [Metadata].
        assert_eq!(map.metadata.version, "Insane // not a comment");
    }

    #[test]
    fn parses_the_difficulty() {
        assert_eq!(
            all_kinds().difficulty,
            Difficulty {
                hp: 6.0,
                cs: 4.0,
                od: 8.0,
                ar: 9.0,
                slider_multiplier: 1.8,
                slider_tick_rate: 2.0,
            }
        );
    }

    #[test]
    fn parses_the_background_and_breaks() {
        let map = all_kinds();
        assert_eq!(map.background.as_deref(), Some("bg.jpg"));
        assert_eq!(
            map.breaks,
            vec![Break {
                start: 10000.0,
                end: 12000.0
            }]
        );
    }

    #[test]
    fn parses_every_timing_point() {
        let points = all_kinds().timing.points;
        let summary: Vec<_> = points
            .iter()
            .map(|p| {
                (
                    p.time,
                    p.beat_length,
                    p.meter,
                    p.sample_set,
                    p.sample_index,
                    p.volume,
                    p.uninherited,
                    p.kiai,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (1000.0, 500.0, 4, SampleSet::Soft, 1, 60, true, false),
                (2000.0, -50.0, 4, SampleSet::Drum, 0, 80, false, true),
                (4000.0, -200.0, 4, SampleSet::Normal, 0, 0, false, false),
                (5000.0, 400.0, 3, SampleSet::Soft, 0, 50, true, false),
            ]
        );
    }

    #[test]
    fn parses_a_circle() {
        let circle = &all_kinds().objects[0];
        assert_eq!(circle.pos, (100.0, 100.0));
        assert_eq!(circle.time, 1000.0);
        assert_eq!(circle.kind, Kind::Circle);
        // The first object always starts a combo.
        assert!(circle.new_combo);
        assert_eq!(circle.combo_skip, 0);
        assert_eq!(circle.sounds, NO_SOUNDS);
        assert_eq!(
            circle.samples,
            HitSample {
                normal: Some(SampleSet::Normal),
                addition: Some(SampleSet::Soft),
                index: 3,
                volume: 40,
            }
        );
    }

    #[test]
    fn parses_a_slider() {
        let slider = &all_kinds().objects[1];
        assert_eq!(slider.pos, (200.0, 150.0));
        assert_eq!(slider.time, 1500.0);
        // Type 22 is a slider, a new combo and one colour skipped.
        assert!(slider.new_combo);
        assert_eq!(slider.combo_skip, 1);
        let whistle = Sounds {
            whistle: true,
            ..NO_SOUNDS
        };
        assert_eq!(slider.sounds, whistle);
        // A slider's own samples only give the sets (lazer reads them with
        // `banksOnly`).
        assert_eq!(
            slider.samples,
            HitSample {
                normal: Some(SampleSet::Drum),
                addition: None,
                index: 0,
                volume: 0,
            }
        );
        assert_eq!(
            slider.kind,
            Kind::Slider {
                curve: CurveKind::Bezier,
                points: vec![(200.0, 150.0), (250.0, 100.0), (300.0, 150.0)],
                repeats: 2,
                length: 140.0,
                edge_sounds: vec![
                    whistle,
                    NO_SOUNDS,
                    Sounds {
                        clap: true,
                        ..NO_SOUNDS
                    },
                ],
                edge_samples: vec![
                    (Some(SampleSet::Normal), Some(SampleSet::Soft)),
                    (None, None),
                    (Some(SampleSet::Soft), None),
                ],
            }
        );
    }

    #[test]
    fn parses_a_spinner_in_the_middle() {
        let spinner = &all_kinds().objects[2];
        assert_eq!(spinner.pos, (256.0, 192.0));
        assert_eq!(spinner.time, 3000.0);
        assert_eq!(spinner.kind, Kind::Spinner { end: 6000.0 });
        assert!(spinner.new_combo);
        assert_eq!(
            spinner.sounds,
            Sounds {
                finish: true,
                ..NO_SOUNDS
            }
        );
    }

    #[test]
    fn a_spinner_and_a_break_start_new_combos() {
        let objects = all_kinds().objects;
        // Neither circle has the new combo bit in the file.
        assert_eq!((objects[3].time, objects[3].new_combo), (7000.0, true));
        assert_eq!((objects[4].time, objects[4].new_combo), (13000.0, true));
    }

    #[test]
    fn inherited_points_change_velocity_not_beat_length() {
        let timing = parse(INHERITED).unwrap().timing;
        let at = |t: f64| (timing.beat_length_at(t), timing.velocity_at(t));
        assert_eq!(at(500.0), (500.0, 1.0));
        // A red line and a green line at 1000: the beat from the red, the
        // speed from the green.
        assert_eq!(at(1000.0), (400.0, 2.0));
        assert_eq!(at(3500.0), (400.0, 0.4));
    }

    #[test]
    fn slider_speed_stays_between_a_tenth_and_ten() {
        let timing = parse(INHERITED).unwrap().timing;
        assert_eq!(
            (timing.velocity_at(4500.0), timing.velocity_at(5500.0)),
            (10.0, 0.1)
        );
    }

    #[test]
    fn a_nan_speed_means_normal_speed_without_ticks() {
        let timing = parse(INHERITED).unwrap().timing;
        assert_eq!(timing.velocity_at(6500.0), 1.0);
        assert!(!timing.generates_ticks_at(6500.0));
        assert!(timing.generates_ticks_at(5500.0));
    }

    #[test]
    fn a_short_timing_line_takes_the_general_defaults() {
        let timing = parse(INHERITED).unwrap().timing;
        // `0,500` has only a time and a beat. The set and volume come from
        // [General], and the green line at 1000 wins over the red one.
        assert_eq!(timing.sample_at(500.0), (SampleSet::Drum, 0, 70));
        assert_eq!(timing.sample_at(1000.0), (SampleSet::Soft, 0, 40));
    }

    #[test]
    fn a_broken_file_fails_with_its_line() {
        let error: ParseError = parse(BROKEN).unwrap_err();
        assert_eq!(error.line, 11);
        assert!(error.to_string().starts_with("line 11:"), "{error}");
    }

    #[test]
    fn missing_ar_takes_od() {
        let map = parse(BROKEN.split("256,192,500").next().unwrap()).unwrap();
        assert_eq!(map.difficulty.ar, 8.0);
    }

    #[test]
    fn a_taiko_map_is_read_with_its_mode() {
        let map = parse(TAIKO).unwrap();
        assert_eq!((map.general.mode, map.objects.len()), (1, 3));
    }

    #[test]
    fn files_before_v5_are_24ms_late() {
        let text =
            "osu file format v4\n\n[TimingPoints]\n0,500\n\n[HitObjects]\n256,192,1000,1,0\n";
        let map = parse(text).unwrap();
        assert_eq!(
            (map.timing.points[0].time, map.objects[0].time),
            (24.0, 1024.0)
        );
    }

    #[test]
    fn old_files_cut_positions_to_whole_pixels() {
        let text = "osu file format v14\n\n[HitObjects]\n100.7,50.2,1000,1,0\n600,-5,2000,1,0\n";
        let map = parse(text).unwrap();
        // And they stay on the playfield's 0..=512.
        assert_eq!(
            (map.objects[0].pos, map.objects[1].pos),
            ((100.0, 50.0), (512.0, 0.0))
        );
    }

    #[test]
    fn objects_out_of_order_are_sorted() {
        let text = "osu file format v14\n\n[HitObjects]\n1,1,2000,1,0\n2,2,1000,1,0\n";
        let times: Vec<f64> = parse(text)
            .unwrap()
            .objects
            .iter()
            .map(|o| o.time)
            .collect();
        assert_eq!(times, vec![1000.0, 2000.0]);
    }

    #[test]
    fn a_file_without_settings_takes_osus_defaults() {
        let map = parse("osu file format v14\n").unwrap();
        // The countdown is on unless a map turns it off (osu! wiki, file
        // format: `Countdown` defaults to 1).
        assert_eq!(map.general.countdown, Countdown::Normal);
        assert_eq!(map.general.stack_leniency, 0.7);
        assert_eq!(
            (map.difficulty.cs, map.difficulty.slider_multiplier),
            (5.0, 1.4)
        );
    }
}
