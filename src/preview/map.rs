//! A parsed map turned into what the preview plays: absolute times, stacked
//! positions, combo numbers, slider paths and events, and the rules its
//! difficulty sets.
//!
//! The numbers come from the osu! wiki (Approach rate, Overall difficulty,
//! Circle size) and from lazer, which follows stable.

pub mod health;

use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::osu::beatmap::{
    self, slider_events, span_duration, stack, tick_distance, Beatmap, Break, Countdown,
    Difficulty, HitObject, Kind, Point, SampleSet, SliderEvent, SliderPath, Sounds, Stackable,
    Timing,
};

use super::raster::BodyPath;
use health::Health;

/// osu! looks a hit's samples up this long after its time, so a timing point
/// placed a little late still counts (`LegacyBeatmapDecoder`'s
/// `CONTROL_POINT_LENIENCY`).
const SAMPLE_LENIENCY: f64 = 5.0;
/// Objects stay on screen this long after their end, for their fade out
/// and judgement.
const LINGER: f64 = 800.0;
/// Where spinners are, in the middle of the playfield.
pub const SPINNER_CENTRE: Point = (256.0, 192.0);

/// What the difficulty settings mean in milliseconds and pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    /// How long before its time an object appears.
    pub preempt: f64,
    /// How long it takes to fade in.
    pub fade_in: f64,
    pub radius: f32,
    /// How far from the time a hit can be for each judgement.
    pub window_300: f64,
    pub window_100: f64,
    pub window_50: f64,
    pub hp: f32,
    pub od: f32,
    pub cs: f32,
    /// ScoreV1's difficulty multiplier, an old star rating.
    pub score_multiplier: f64,
}

impl Rules {
    pub fn new(difficulty: &Difficulty) -> Self {
        let ar = f64::from(difficulty.ar);
        let od = f64::from(difficulty.od);
        // osu! wiki, Approach rate: 1800 ms at AR 0, 1200 at 5, 450 at 10.
        let preempt = difficulty_range(ar, 1800.0, 1200.0, 450.0);
        Self {
            preempt,
            fade_in: 400.0 * (preempt / 450.0).min(1.0),
            radius: 54.4 - 4.48 * difficulty.cs,
            window_300: 80.0 - 6.0 * od,
            window_100: 140.0 - 8.0 * od,
            window_50: 200.0 - 10.0 * od,
            hp: difficulty.hp,
            od: difficulty.od,
            cs: difficulty.cs,
            score_multiplier: 1.0,
        }
    }
}

/// A difficulty setting (0..=10) mapped onto `min` at 0, `mid` at 5 and
/// `max` at 10, in two straight pieces (`IBeatmapDifficultyInfo.DifficultyRange`).
pub fn difficulty_range(difficulty: f64, min: f64, mid: f64, max: f64) -> f64 {
    let towards_ten = (difficulty - 5.0) / 5.0;
    if difficulty > 5.0 {
        mid + (max - mid) * towards_ten
    } else if difficulty < 5.0 {
        mid + (mid - min) * towards_ten
    } else {
        mid
    }
}

/// ScoreV1's difficulty multiplier (`LegacyRulesetExtensions
/// .CalculateDifficultyPeppyStars`, which copies stable's float casts).
fn score_multiplier(difficulty: &Difficulty, objects: &[HitObject], breaks: &[Break]) -> f64 {
    let (Some(first), Some(last)) = (objects.first(), objects.last()) else {
        return 0.0;
    };
    let break_length: i64 = breaks
        .iter()
        .map(|b| b.end.round() as i64 - b.start.round() as i64)
        .sum();
    let drain_seconds =
        (last.time.round() as i64 - first.time.round() as i64 - break_length) / 1000;
    let density = if drain_seconds == 0 {
        16.0
    } else {
        ((objects.len() as f64 / drain_seconds as f64 * 8.0) as f32).clamp(0.0, 16.0)
    };
    let sum = f64::from(difficulty.hp)
        + f64::from(difficulty.od)
        + f64::from(difficulty.cs)
        + f64::from(density);
    (sum / 38.0 * 5.0).round()
}

/// The sounds of a hit, with every "auto" filled in the way stable does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedSamples {
    /// The set of the normal sound.
    pub set: SampleSet,
    /// The set of the whistle, finish and clap.
    pub addition: SampleSet,
    /// The custom sample number: 0 is the skin's own, 1 the default file
    /// names in the map's folder, 2 and up `normal-hitnormal2.wav` and so on.
    pub index: u32,
    /// 0..=1.
    pub volume: f32,
    pub sounds: Sounds,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slider {
    pub path: Arc<SliderPath>,
    /// How many times the ball travels the path: 1 without repeats.
    pub spans: u32,
    pub span_duration: f64,
    /// The head, ticks, repeats and tail, in time order.
    pub events: Vec<SliderEvent>,
    /// One per edge: the head, each repeat, then the tail.
    pub edge_samples: Vec<ResolvedSamples>,
    /// What stacking moved it by. The path is where the file puts it.
    pub stack_offset: Point,
    /// The path as the body is drawn, stacked: built once, with the map.
    pub body: Arc<BodyPath>,
}

impl Slider {
    /// How far along the path the ball is at `t`, 0..=1, for a slider that
    /// starts at `start`.
    pub fn progress_at(&self, start: f64, t: f64) -> f64 {
        self.ball(start).progress_at(t)
    }

    /// Where the ball is at `t`, stacked.
    pub fn ball_at(&self, start: f64, t: f64) -> Point {
        self.ball(start).at(t)
    }

    /// The ball's movement, on its own: cheap to keep.
    pub fn ball(&self, start: f64) -> Ball {
        Ball {
            path: Arc::clone(&self.path),
            offset: self.stack_offset,
            start,
            span_duration: self.span_duration,
            spans: self.spans,
        }
    }
}

/// Where a slider's ball is over time.
#[derive(Debug, Clone, PartialEq)]
pub struct Ball {
    path: Arc<SliderPath>,
    offset: Point,
    start: f64,
    span_duration: f64,
    spans: u32,
}

impl Ball {
    /// How far along the path the ball is at `t`, 0..=1.
    pub fn progress_at(&self, t: f64) -> f64 {
        if self.span_duration <= 0.0 {
            return 0.0;
        }
        let spans = self.spans.max(1);
        let total = f64::from(spans) * self.span_duration;
        let elapsed = (t - self.start).clamp(0.0, total);
        let span = ((elapsed / self.span_duration) as u32).min(spans - 1);
        let within = (elapsed - f64::from(span) * self.span_duration) / self.span_duration;
        if span % 2 == 0 {
            within
        } else {
            1.0 - within
        }
    }

    /// Where the ball is at `t`, stacked.
    pub fn at(&self, t: f64) -> Point {
        let (x, y) = self.path.position_at(self.progress_at(t));
        (x + self.offset.0, y + self.offset.1)
    }
}

/// How much a spinner has to be spun, counted in half turns as stable
/// does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spinner {
    /// Half turns for a 300 (stable's `rotationRequirement`).
    pub half_spins_required: u32,
}

impl Spinner {
    /// Half turns per second needed, from OD: 3 at 0, 5 at 5, 7.5 at 10
    /// (osu! wiki, Overall difficulty; lazer's `Spinner.CLEAR_RPM_RANGE` is
    /// the same in full turns per minute).
    fn new(duration: f64, od: f32) -> Self {
        let per_second = difficulty_range(f64::from(od), 3.0, 5.0, 7.5);
        Self {
            half_spins_required: (duration / 1000.0 * per_second).max(0.0) as u32,
        }
    }

    /// After this many half turns, each full turn is a bonus
    /// (`OsuLegacyScoreSimulator`: one and a half more turns).
    pub fn bonus_after(&self) -> u32 {
        self.half_spins_required + 3
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ObjectKind {
    Circle,
    Slider(Slider),
    Spinner(Spinner),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub start: f64,
    pub end: f64,
    /// Stacked.
    pub pos: Point,
    /// Where it ends, stacked: a slider's last ball position.
    pub end_pos: Point,
    /// Which combo it is in, counting skipped colours, from 0. The skin's
    /// colour is `combo % colours`.
    pub combo: usize,
    /// Its number in the combo, from 1.
    pub number: usize,
    pub last_in_combo: bool,
    pub samples: ResolvedSamples,
    pub kind: ObjectKind,
}

impl Object {
    pub fn is_spinner(&self) -> bool {
        matches!(self.kind, ObjectKind::Spinner(_))
    }

    /// Where the cursor has to be at `t`: the ball on a slider, the object
    /// itself otherwise.
    #[cfg(test)]
    pub fn target_at(&self, t: f64) -> Point {
        match &self.kind {
            ObjectKind::Slider(slider) => slider.ball_at(self.start, t),
            _ => self.pos,
        }
    }
}

/// When the countdown counts: 3 at `first_beat`, then 2, 1 and "go" a beat
/// apart, "go" on the first object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CountdownPlan {
    pub first_beat: f64,
    pub beat: f64,
}

impl CountdownPlan {
    /// "Ready?" shows in the beat before the count.
    pub fn ready_at(&self) -> f64 {
        self.first_beat - self.beat
    }
}

/// Why a map can't be played in the preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotPlayable {
    /// Taiko, catch or mania.
    Mode(u8),
    /// No hit objects.
    Empty,
}

impl fmt::Display for NotPlayable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mode(mode) => write!(f, "the map is for mode {mode}, not osu!"),
            Self::Empty => write!(f, "the map has no hit objects"),
        }
    }
}

impl std::error::Error for NotPlayable {}

#[derive(Debug, Clone)]
// Breaks, kiai, the countdown and the audio are for the HUD and the sound,
// which come next.
#[cfg_attr(not(test), allow(dead_code))]
pub struct PlayMap {
    /// "Artist – Title [Version]".
    pub label: String,
    pub rules: Rules,
    /// Sorted by start.
    pub objects: Vec<Object>,
    pub breaks: Vec<Break>,
    /// Kiai stretches, ending by `end` at the latest.
    pub kiai: Vec<(f64, f64)>,
    pub countdown: Option<CountdownPlan>,
    pub audio: Option<PathBuf>,
    pub background: Option<PathBuf>,
    /// When play starts: early enough for the lead-in, the countdown and the
    /// first object to fade in.
    pub start: f64,
    /// When the last object is over.
    pub end: f64,
    /// Different for every map and the same on every load, for the
    /// autoplay's mistakes.
    pub seed: u64,
    pub timing: Timing,
    pub health: Health,
    /// `latest_end[i]` is the latest end among objects `0..=i`, so the
    /// visible ones can be found by binary search.
    latest_end: Vec<f64>,
}

impl PlayMap {
    /// `folder` is the map's folder, for the audio and background.
    pub fn from_beatmap(map: &Beatmap, folder: &Path) -> Result<Self, NotPlayable> {
        if map.general.mode != 0 {
            return Err(NotPlayable::Mode(map.general.mode));
        }
        if map.objects.is_empty() {
            return Err(NotPlayable::Empty);
        }
        let mut rules = Rules::new(&map.difficulty);
        rules.score_multiplier = score_multiplier(&map.difficulty, &map.objects, &map.breaks);
        let objects = build_objects(map, &rules);
        let latest_end = objects
            .iter()
            .scan(f64::NEG_INFINITY, |latest, object| {
                *latest = latest.max(object.end);
                Some(*latest)
            })
            .collect::<Vec<_>>();
        let first = objects[0].start;
        let end = latest_end.last().copied().unwrap_or(first);
        let countdown = countdown_plan(map, first);
        let mut start = (-map.general.audio_lead_in).min(first - rules.preempt);
        if let Some(countdown) = countdown {
            start = start.min(countdown.ready_at());
        }
        let kiai = map
            .timing
            .kiai_sections()
            .into_iter()
            .filter(|(from, _)| *from < end)
            .map(|(from, to)| (from, to.min(end)))
            .collect();
        let health = Health::new(&objects, &map.breaks, rules.hp);
        Ok(Self {
            label: label_of(map),
            rules,
            breaks: map.breaks.clone(),
            kiai,
            countdown,
            audio: file_in(folder, &map.general.audio_file),
            background: map
                .background
                .as_deref()
                .and_then(|name| file_in(folder, name)),
            start,
            end,
            seed: seed_of(map),
            timing: map.timing.clone(),
            health,
            latest_end,
            objects,
        })
    }

    /// The built-in map, for when there is no other: three circles, a
    /// slider that comes back, a spinner and a countdown.
    pub fn demo() -> Self {
        let map = beatmap::parse(include_str!("demo.osu")).expect("the demo map is a valid map");
        Self::from_beatmap(&map, Path::new("")).expect("the demo map is playable")
    }

    /// The objects on screen at `t`: those whose
    /// `[start - preempt, end + 800 ms]` holds `t`, plus at most a few that
    /// are already gone but end after an earlier long one.
    pub fn visible(&self, t: f64) -> Range<usize> {
        let preempt = self.rules.preempt;
        let shown = self.objects.partition_point(|o| o.start - preempt <= t);
        let gone = self.latest_end.partition_point(|end| end + LINGER < t);
        gone.min(shown)..shown
    }

    /// The first object that ends at or after `t`, or after an earlier one
    /// that does: everything before it is over by `t`.
    pub fn first_ending_after(&self, t: f64) -> usize {
        self.latest_end.partition_point(|end| *end < t)
    }

    /// The timing point's sample set, custom index and volume (0..=100)
    /// for a sound at `t`, looked up the way hits look theirs up.
    pub fn sample_point_at(&self, t: f64) -> (SampleSet, u32, u8) {
        self.timing.sample_at(t + SAMPLE_LENIENCY)
    }

    /// Whether `t` is inside a break.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_break(&self, t: f64) -> bool {
        self.breaks.iter().any(|b| b.start <= t && t < b.end)
    }
}

fn label_of(map: &Beatmap) -> String {
    let meta = &map.metadata;
    format!("{} – {} [{}]", meta.artist, meta.title, meta.version)
}

fn file_in(folder: &Path, name: &str) -> Option<PathBuf> {
    if name.trim().is_empty() {
        None
    } else {
        Some(folder.join(name))
    }
}

/// FNV-1a over what makes the map itself: its names and its objects.
fn seed_of(map: &Beatmap) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(PRIME);
        }
    };
    add(label_of(map).as_bytes());
    for object in &map.objects {
        add(&object.time.to_le_bytes());
        add(&object.pos.0.to_le_bytes());
        add(&object.pos.1.to_le_bytes());
    }
    hash
}

/// The countdown, if the map asks for one and there is room for it before
/// the first object.
fn countdown_plan(map: &Beatmap, first: f64) -> Option<CountdownPlan> {
    let speed = match map.general.countdown {
        Countdown::None => return None,
        Countdown::Normal => 1.0,
        Countdown::Half => 2.0,
        Countdown::Double => 0.5,
    };
    let beat = map.timing.beat_length_at(first) * speed;
    let first_beat = first - 3.0 * beat;
    (first_beat >= -map.general.audio_lead_in).then_some(CountdownPlan { first_beat, beat })
}

/// A slider's path and timing, before stacking.
struct SliderParts {
    path: Arc<SliderPath>,
    spans: u32,
    span_duration: f64,
    events: Vec<SliderEvent>,
}

fn slider_parts(map: &Beatmap, object: &HitObject) -> Option<SliderParts> {
    let Kind::Slider {
        curve,
        points,
        repeats,
        length,
        ..
    } = &object.kind
    else {
        return None;
    };
    let path = SliderPath::new(*curve, points, *length);
    let difficulty = &map.difficulty;
    let velocity = map.timing.velocity_at(object.time);
    let spans = (*repeats).max(1);
    let span_duration = span_duration(
        path.length(),
        difficulty.slider_multiplier,
        velocity,
        map.timing.beat_length_at(object.time),
    );
    let ticks = if map.timing.generates_ticks_at(object.time) {
        tick_distance(
            difficulty.slider_multiplier,
            velocity,
            difficulty.slider_tick_rate,
            map.version,
        )
    } else {
        f64::INFINITY
    };
    let mut events = slider_events(object.time, span_duration, spans, path.length(), ticks);
    // The legacy last tick can come before the last ticks of a slide.
    events.sort_by(|a, b| a.time.total_cmp(&b.time));
    Some(SliderParts {
        path: Arc::new(path),
        spans,
        span_duration,
        events,
    })
}

fn build_objects(map: &Beatmap, rules: &Rules) -> Vec<Object> {
    let sliders: Vec<Option<SliderParts>> =
        map.objects.iter().map(|o| slider_parts(map, o)).collect();
    let stacks = stack_levels(map, &sliders, rules.preempt);
    let combos = combo_places(&map.objects);
    let mut objects = Vec::with_capacity(map.objects.len());
    for (ix, (object, slider)) in map.objects.iter().zip(sliders).enumerate() {
        let shift = -rules.radius / 10.0 * stacks[ix] as f32;
        let offset = (shift, shift);
        let pos = (object.pos.0 + offset.0, object.pos.1 + offset.1);
        let samples = object_samples(&map.timing, object, object.time);
        let (end, end_pos, kind) = match (&object.kind, slider) {
            (Kind::Slider { .. }, Some(parts)) => {
                let slider = Slider {
                    edge_samples: edge_samples(&map.timing, object, &parts),
                    spans: parts.spans,
                    span_duration: parts.span_duration,
                    events: parts.events,
                    stack_offset: offset,
                    body: Arc::new(body_path(&parts.path, offset)),
                    path: parts.path,
                };
                let end = object.time + f64::from(slider.spans) * slider.span_duration;
                let end_pos = slider.ball_at(object.time, end);
                (end, end_pos, ObjectKind::Slider(slider))
            }
            (Kind::Spinner { end }, _) => {
                let spinner = Spinner::new(end - object.time, rules.od);
                (*end, pos, ObjectKind::Spinner(spinner))
            }
            _ => (object.time, pos, ObjectKind::Circle),
        };
        let (combo, number, last_in_combo) = combos[ix];
        objects.push(Object {
            start: object.time,
            end,
            pos,
            end_pos,
            combo,
            number,
            last_in_combo,
            samples,
            kind,
        });
    }
    objects
}

fn body_path(path: &SliderPath, (dx, dy): Point) -> BodyPath {
    let stacked = path.points().iter().map(|(x, y)| (x + dx, y + dy));
    BodyPath::new(stacked.collect())
}

/// Each object's stack level, as stable stacks them.
fn stack_levels(map: &Beatmap, sliders: &[Option<SliderParts>], preempt: f64) -> Vec<i32> {
    let mut stackables: Vec<Stackable> = map
        .objects
        .iter()
        .zip(sliders)
        .map(|(object, slider)| stackable(object, slider.as_ref()))
        .collect();
    stack(
        &mut stackables,
        map.general.stack_leniency,
        preempt,
        map.version,
    );
    stackables.iter().map(|s| s.stack).collect()
}

fn stackable(object: &HitObject, slider: Option<&SliderParts>) -> Stackable {
    let mut stackable = Stackable {
        pos: object.pos,
        time: object.time,
        end_time: object.time,
        end_pos: object.pos,
        path_end: object.pos,
        is_spinner: false,
        is_slider: false,
        stack: 0,
    };
    match (&object.kind, slider) {
        (Kind::Spinner { end }, _) => {
            stackable.is_spinner = true;
            stackable.end_time = *end;
        }
        (Kind::Slider { .. }, Some(parts)) => {
            stackable.is_slider = true;
            stackable.end_time = object.time + f64::from(parts.spans) * parts.span_duration;
            stackable.path_end = parts.path.position_at(1.0);
            stackable.end_pos = if parts.spans % 2 == 0 {
                object.pos
            } else {
                stackable.path_end
            };
        }
        _ => {}
    }
    stackable
}

/// (combo, number in it, whether it's the combo's last) for each object.
fn combo_places(objects: &[HitObject]) -> Vec<(usize, usize, bool)> {
    let mut places = Vec::with_capacity(objects.len());
    let mut combo: Option<usize> = None;
    let mut number = 0;
    for object in objects {
        if object.new_combo || combo.is_none() {
            let skip = usize::from(object.combo_skip);
            combo = Some(combo.map_or(skip, |c| c + 1 + skip));
            number = 0;
        }
        number += 1;
        places.push((combo.unwrap_or(0), number, false));
    }
    for ix in 0..places.len() {
        let next_starts_combo = places.get(ix + 1).is_none_or(|next| next.1 == 1);
        places[ix].2 = next_starts_combo;
    }
    places
}

/// The object's own samples at `time`, with "auto" taken from the timing
/// point.
fn object_samples(timing: &Timing, object: &HitObject, time: f64) -> ResolvedSamples {
    let samples = &object.samples;
    resolve(
        timing,
        time,
        (samples.normal, samples.addition),
        object.sounds,
        (samples.index, samples.volume),
    )
}

/// The head's, each repeat's and the tail's samples. An edge that doesn't
/// name a set takes the object's, then the timing point's.
fn edge_samples(timing: &Timing, object: &HitObject, parts: &SliderParts) -> Vec<ResolvedSamples> {
    let Kind::Slider {
        edge_sounds,
        edge_samples,
        ..
    } = &object.kind
    else {
        return Vec::new();
    };
    let samples = &object.samples;
    (0..=parts.spans)
        .map(|edge| {
            let time = object.time + f64::from(edge) * parts.span_duration;
            let (normal, addition) = edge_samples.get(edge as usize).copied().unwrap_or_default();
            let sounds = edge_sounds
                .get(edge as usize)
                .copied()
                .unwrap_or(object.sounds);
            resolve(
                timing,
                time,
                (normal.or(samples.normal), addition.or(samples.addition)),
                sounds,
                (samples.index, samples.volume),
            )
        })
        .collect()
}

/// Fills in "auto": the normal set from the timing point, the addition set
/// from the normal one, index and volume 0 from the timing point.
fn resolve(
    timing: &Timing,
    time: f64,
    (normal, addition): (Option<SampleSet>, Option<SampleSet>),
    sounds: Sounds,
    (index, volume): (u32, u8),
) -> ResolvedSamples {
    let (point_set, point_index, point_volume) = timing.sample_at(time + SAMPLE_LENIENCY);
    let set = normal.unwrap_or(point_set);
    let index = if index == 0 { point_index } else { index };
    let volume = if volume == 0 { point_volume } else { volume };
    ResolvedSamples {
        set,
        addition: addition.unwrap_or(set),
        index,
        volume: f32::from(volume) / 100.0,
        sounds,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Write;

    use super::*;

    pub fn parse_fixture(text: &str) -> PlayMap {
        let map = beatmap::parse(text).unwrap();
        PlayMap::from_beatmap(&map, Path::new("/maps/x")).unwrap()
    }

    fn all_kinds() -> PlayMap {
        parse_fixture(include_str!("../osu/beatmap/fixtures/all_kinds.osu"))
    }

    /// The demo map's slider, as a line of points.
    pub fn demo_slider_points() -> Vec<Point> {
        let demo = PlayMap::demo();
        let ObjectKind::Slider(slider) = &demo.objects[3].kind else {
            panic!("the demo's fourth object is its slider");
        };
        slider.path.points().to_vec()
    }

    /// `count` circles 300 ms apart, wandering over the playfield.
    pub fn many_circles(count: usize) -> String {
        let mut text = String::from(
            "osu file format v14\n\n[General]\nAudioFilename: a.mp3\nCountdown: 0\n\n\
             [Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\n\
             SliderMultiplier:1.8\nSliderTickRate:2\n\n[TimingPoints]\n0,300,4,2,0,70,1,0\n\n\
             [HitObjects]\n",
        );
        for n in 0..count {
            let x = 40 + (n * 37) % 430;
            let y = 40 + (n * 53) % 300;
            let combo = if n % 6 == 0 { 5 } else { 1 };
            writeln!(text, "{x},{y},{},{combo},0,0:0:0:0:", 1000 + n * 300).unwrap();
        }
        text
    }

    #[test]
    fn rules_follow_the_difficulty() {
        let rules = all_kinds().rules;
        assert_eq!(rules.preempt, 600.0);
        assert_eq!(rules.fade_in, 400.0);
        assert_eq!(
            (rules.window_300, rules.window_100, rules.window_50),
            (32.0, 76.0, 120.0)
        );
        assert!((rules.radius - 36.48).abs() < 1e-4);
        let slow = Rules::new(&Difficulty {
            ar: 3.0,
            ..beatmap::parse(include_str!("demo.osu")).unwrap().difficulty
        });
        assert_eq!(slow.preempt, 1440.0);
    }

    #[test]
    fn score_multiplier_is_stables_old_star_rating() {
        // HP 6, OD 8, CS 4; 5 objects over 12 s with a 2 s break: 10 s of
        // drain, so the density is 5 / 10 * 8 = 4. (6 + 8 + 4 + 4) / 38 * 5
        // = 2.89, rounded to 3.
        assert_eq!(all_kinds().rules.score_multiplier, 3.0);
    }

    #[test]
    fn combo_numbers_and_colours_follow_new_combos_and_skips() {
        let map = all_kinds();
        let places: Vec<_> = map
            .objects
            .iter()
            .map(|o| (o.combo, o.number, o.last_in_combo))
            .collect();
        // The slider skips one colour; the spinner starts a combo and the
        // circle after it another; the one after the break too.
        assert_eq!(
            places,
            [
                (0, 1, true),
                (2, 1, true),
                (3, 1, true),
                (4, 1, true),
                (5, 1, true),
            ]
        );
        let demo = PlayMap::demo();
        let numbers: Vec<_> = demo.objects.iter().map(|o| (o.combo, o.number)).collect();
        // The slider after the break starts a new combo, as it does in osu!.
        assert_eq!(numbers, [(0, 1), (0, 2), (0, 3), (1, 1), (2, 1)]);
        assert!(demo.objects[2].last_in_combo && !demo.objects[1].last_in_combo);
    }

    #[test]
    fn samples_come_from_the_object_then_the_timing_point() {
        let map = all_kinds();
        // `1:2:3:40:`: normal, soft, index 3, volume 40.
        let circle = map.objects[0].samples;
        assert_eq!(
            (circle.set, circle.addition, circle.index, circle.volume),
            (SampleSet::Normal, SampleSet::Soft, 3, 0.4)
        );
        // `0:0:0:0:` at 7000: the timing point at 5000 (soft, index 0, 50).
        let late = map.objects[3].samples;
        assert_eq!(
            (late.set, late.addition, late.index, late.volume),
            (SampleSet::Soft, SampleSet::Soft, 0, 0.5)
        );
        assert!(late.sounds.clap);
        // The slider's edges: `1:2|0:0|2:0` over the object's `3:0`.
        let ObjectKind::Slider(slider) = &map.objects[1].kind else {
            panic!("not a slider");
        };
        let sets: Vec<_> = slider
            .edge_samples
            .iter()
            .map(|s| (s.set, s.addition))
            .collect();
        assert_eq!(
            sets,
            [
                (SampleSet::Normal, SampleSet::Soft),
                (SampleSet::Drum, SampleSet::Drum),
                (SampleSet::Soft, SampleSet::Soft),
            ]
        );
        assert!(slider.edge_samples[0].sounds.whistle);
        assert!(slider.edge_samples[2].sounds.clap);
    }

    #[test]
    fn a_taiko_map_is_not_playable() {
        let map = beatmap::parse(include_str!("../osu/beatmap/fixtures/taiko.osu")).unwrap();
        assert_eq!(
            PlayMap::from_beatmap(&map, Path::new("")).unwrap_err(),
            NotPlayable::Mode(1)
        );
    }

    #[test]
    fn the_demo_map_loads() {
        let demo = PlayMap::demo();
        assert_eq!(demo.label, "osu-toolbox – Skin preview [Demo]");
        assert_eq!(demo.objects.len(), 5);
        assert!(demo.audio.is_none() && demo.background.is_none());
        assert!(demo.objects[4].is_spinner());
        let countdown = demo.countdown.unwrap();
        assert_eq!((countdown.first_beat, countdown.beat), (1400.0, 500.0));
        assert_eq!(demo.start, 0.0_f64.min(2900.0 - 600.0).min(1400.0));
        assert_eq!(demo.end, 10700.0);
        assert_eq!(demo.breaks.len(), 1);
        // 142.8 px at 210 px per 500 ms beat: 340 ms a slide.
        let ObjectKind::Slider(slider) = &demo.objects[3].kind else {
            panic!("not a slider");
        };
        assert!((slider.span_duration - 340.0).abs() < 1e-9);
        assert_eq!(demo.objects[3].end, 7900.0 + 680.0);
    }

    #[test]
    fn the_demo_shows_ready_the_countdown_and_a_section_pass() {
        let demo = PlayMap::demo();
        let countdown = demo.countdown.unwrap();
        assert!(demo.start <= countdown.ready_at());
        let long_break = demo.breaks.iter().any(|b| b.end - b.start >= 3000.0);
        assert!(long_break, "{:?}", demo.breaks);
        // In order: the 3 circles, the break, the slider, the spinner.
        let gap = &demo.breaks[0];
        assert!(demo.objects[2].end < gap.start && gap.end < demo.objects[3].start);
    }

    #[test]
    fn play_starts_early_enough_for_ready() {
        // The count fits in the lead-in, but "Ready?" comes a beat before.
        let text = include_str!("../osu/beatmap/fixtures/all_kinds.osu");
        let map = parse_fixture(&text.replace("Countdown: 2", "Countdown: 1"));
        let countdown = map.countdown.unwrap();

        assert_eq!(countdown.ready_at(), -1000.0);
        assert_eq!(map.start, -1000.0);
    }

    #[test]
    fn the_audio_and_background_are_in_the_maps_folder() {
        let map = all_kinds();
        assert_eq!(map.audio, Some(PathBuf::from("/maps/x/audio.mp3")));
        assert_eq!(map.background, Some(PathBuf::from("/maps/x/bg.jpg")));
    }

    #[test]
    fn the_ball_goes_out_and_back() {
        let demo = PlayMap::demo();
        let slider = &demo.objects[3];
        let ObjectKind::Slider(parts) = &slider.kind else {
            panic!("not a slider");
        };
        assert_eq!(parts.progress_at(slider.start, 7900.0 + 170.0), 0.5);
        assert_eq!(parts.progress_at(slider.start, 7900.0 + 340.0 + 85.0), 0.75);
        assert_eq!(slider.target_at(slider.end), slider.pos);
        assert_eq!(slider.end_pos, slider.pos);
    }

    #[test]
    fn notes_on_the_same_spot_are_stacked_up_left() {
        let text = "osu file format v14\n\n[General]\nStackLeniency: 0.7\n\n[Difficulty]\n\
                    CircleSize:4\nApproachRate:9\n\n[TimingPoints]\n0,300,4,2,0,70,1,0\n\n\
                    [HitObjects]\n100,100,1000,1,0\n100,100,1100,1,0\n";
        let map = parse_fixture(text);
        let shift = -36.48 / 10.0;
        let (x, y) = map.objects[0].pos;
        assert!((x - (100.0 + shift)).abs() < 1e-3 && (y - (100.0 + shift)).abs() < 1e-3);
        assert_eq!(map.objects[1].pos, (100.0, 100.0));
    }

    #[test]
    fn breaks_and_timing_are_kept() {
        let map = all_kinds();
        assert!(map.is_break(11_000.0) && !map.is_break(9_000.0));
        assert_eq!(map.timing.beat_length_at(5000.0), 400.0);
    }

    #[test]
    fn kiai_ends_with_the_map() {
        let text = "osu file format v14\n\n[TimingPoints]\n0,300,4,2,0,70,1,1\n\n\
                    [HitObjects]\n100,100,1000,1,0\n";
        assert_eq!(parse_fixture(text).kiai, [(0.0, 1000.0)]);
    }

    #[test]
    fn visible_objects_are_only_those_on_screen() {
        let map = parse_fixture(&many_circles(2000));
        let middle = 1000.0 + 1000.0 * 300.0;
        let visible = map.visible(middle);
        assert!(visible.len() <= 10, "{visible:?}");
        for ix in visible.clone() {
            let object = &map.objects[ix];
            assert!(object.start - 600.0 <= middle && middle <= object.end + LINGER);
        }
        assert_eq!(map.visible(0.0), 0..0);
        assert_eq!(map.visible(f64::MAX), 2000..2000);
    }
}
