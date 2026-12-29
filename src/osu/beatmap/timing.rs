//! Timing points: the beat, the slider speed, the hitsound set and kiai at
//! any time.

use super::SampleSet;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingPoint {
    pub time: f64,
    /// For an uninherited point, ms per beat. For an inherited one, the
    /// slider speed as `-100 / speed`, and possibly NaN, which means "no
    /// ticks".
    pub beat_length: f64,
    pub meter: u32,
    pub sample_set: SampleSet,
    pub sample_index: u32,
    /// 0..=100.
    pub volume: u8,
    /// Red lines set the beat. Green ones (inherited) only change the rest.
    pub uninherited: bool,
    pub kiai: bool,
}

/// What a point sets besides the beat.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Effect {
    time: f64,
    velocity: f64,
    ticks: bool,
    sample_set: SampleSet,
    sample_index: u32,
    volume: u8,
    kiai: bool,
}

/// Before the first point, osu! uses these (`DifficultyControlPoint`,
/// `SampleControlPoint` and `EffectControlPoint` defaults).
const NO_EFFECT: Effect = Effect {
    time: f64::NEG_INFINITY,
    velocity: 1.0,
    ticks: true,
    sample_set: SampleSet::Normal,
    sample_index: 0,
    volume: 100,
    kiai: false,
};

/// `TimingControlPoint.DEFAULT_BEAT_LENGTH`, for a map without red lines.
const DEFAULT_BEAT_LENGTH: f64 = 1000.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timing {
    /// Sorted by time, red lines before green ones at the same time.
    pub points: Vec<TimingPoint>,
    /// One per time that has a red line: (time, beat length).
    beats: Vec<(f64, f64)>,
    /// One per time that has any point: the point that wins there.
    effects: Vec<Effect>,
}

impl Timing {
    pub fn new(mut points: Vec<TimingPoint>) -> Self {
        // A stable sort keeps the file's order among points at the same time.
        points.sort_by(|a, b| {
            a.time
                .total_cmp(&b.time)
                .then(b.uninherited.cmp(&a.uninherited))
        });
        let mut beats = Vec::new();
        let mut effects = Vec::new();
        for group in points.chunk_by(|a, b| a.time == b.time) {
            if let Some(red) = group.iter().find(|p| p.uninherited) {
                beats.push((red.time, red.beat_length));
            }
            effects.push(effect_of(winner_of(group)));
        }
        Self {
            points,
            beats,
            effects,
        }
    }

    /// Milliseconds per beat at `t`. Before the first red line, its beat
    /// (`ControlPointInfo.TimingPointAt`).
    pub fn beat_length_at(&self, t: f64) -> f64 {
        let Some(first) = self.beats.first() else {
            return DEFAULT_BEAT_LENGTH;
        };
        let count = self.beats.partition_point(|(time, _)| *time <= t);
        if count == 0 {
            first.1
        } else {
            self.beats[count - 1].1
        }
    }

    /// How many times faster than normal sliders go at `t`.
    pub fn velocity_at(&self, t: f64) -> f64 {
        self.effect_at(t).velocity
    }

    /// Whether sliders starting at `t` have ticks. An inherited point with a
    /// NaN speed turns them off.
    pub fn generates_ticks_at(&self, t: f64) -> bool {
        self.effect_at(t).ticks
    }

    /// The sample set, custom index and volume at `t`. osu! looks a hit's
    /// samples up 5 ms after its time, so a timing point placed a little late
    /// still counts (`LegacyBeatmapDecoder.CONTROL_POINT_LENIENCY`).
    pub fn sample_at(&self, t: f64) -> (SampleSet, u32, u8) {
        let effect = self.effect_at(t);
        (effect.sample_set, effect.sample_index, effect.volume)
    }

    pub fn is_kiai(&self, t: f64) -> bool {
        self.effect_at(t).kiai
    }

    /// The stretches of kiai, from where it turns on to where it turns off.
    /// Kiai that never turns off ends at infinity.
    pub fn kiai_sections(&self) -> Vec<(f64, f64)> {
        let mut sections = Vec::new();
        let mut started: Option<f64> = None;
        for effect in &self.effects {
            match (started, effect.kiai) {
                (None, true) => started = Some(effect.time),
                (Some(start), false) => {
                    sections.push((start, effect.time));
                    started = None;
                }
                _ => {}
            }
        }
        if let Some(start) = started {
            sections.push((start, f64::INFINITY));
        }
        sections
    }

    fn effect_at(&self, t: f64) -> Effect {
        let count = self.effects.partition_point(|e| e.time <= t);
        if count == 0 {
            NO_EFFECT
        } else {
            self.effects[count - 1]
        }
    }
}

/// Which of the points at one time sets the speed, samples and kiai: the
/// last green line, or else the first red line. lazer puts red lines first
/// and lets the last of each kind win, but adds them in front of the others
/// (`LegacyBeatmapDecoder.addControlPoint` and `flushPendingPoints`).
fn winner_of(group: &[TimingPoint]) -> &TimingPoint {
    match group.iter().rev().find(|p| !p.uninherited) {
        Some(green) => green,
        None => &group[0],
    }
}

fn effect_of(point: &TimingPoint) -> Effect {
    Effect {
        time: point.time,
        velocity: speed_of(point.beat_length),
        ticks: !point.beat_length.is_nan(),
        sample_set: point.sample_set,
        sample_index: point.sample_index,
        volume: point.volume,
        kiai: point.kiai,
    }
}

/// The slider speed a beat length means: `-100 / speed` for green lines.
/// lazer keeps it within 0.1..=10 (`DifficultyControlPoint`); NaN and red
/// lines are normal speed.
fn speed_of(beat_length: f64) -> f64 {
    if beat_length < 0.0 {
        (100.0 / -beat_length).clamp(0.1, 10.0)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use crate::osu::beatmap::{SampleSet, Timing, TimingPoint};

    fn point(time: f64, beat_length: f64, uninherited: bool, kiai: bool) -> TimingPoint {
        TimingPoint {
            time,
            beat_length,
            meter: 4,
            sample_set: SampleSet::Normal,
            sample_index: 0,
            volume: 100,
            uninherited,
            kiai,
        }
    }

    #[test]
    fn kiai_sections_join_neighbours() {
        let timing = Timing::new(vec![
            point(0.0, 500.0, true, false),
            point(1000.0, -100.0, false, true),
            point(2000.0, -50.0, false, true),
            point(3000.0, -100.0, false, false),
            point(5000.0, -100.0, false, true),
            point(6000.0, 500.0, true, false),
            point(8000.0, -100.0, false, true),
        ]);
        assert_eq!(
            timing.kiai_sections(),
            vec![(1000.0, 3000.0), (5000.0, 6000.0), (8000.0, f64::INFINITY)]
        );
    }

    #[test]
    fn kiai_is_on_between_its_points() {
        let timing = Timing::new(vec![
            point(0.0, 500.0, true, false),
            point(1000.0, -100.0, false, true),
            point(3000.0, -100.0, false, false),
        ]);
        let states: Vec<bool> = [999.0, 1000.0, 2999.0, 3000.0]
            .iter()
            .map(|&t| timing.is_kiai(t))
            .collect();
        assert_eq!(states, vec![false, true, true, false]);
    }

    #[test]
    fn the_first_red_line_at_a_time_sets_the_beat() {
        // Two red lines at the same time: lazer keeps the first one.
        let timing = Timing::new(vec![
            point(0.0, 300.0, true, false),
            point(0.0, 600.0, true, false),
        ]);
        assert_eq!(timing.beat_length_at(100.0), 300.0);
    }

    #[test]
    fn before_the_first_red_line_its_beat_applies() {
        let timing = Timing::new(vec![point(1000.0, 400.0, true, false)]);
        assert_eq!(timing.beat_length_at(0.0), 400.0);
    }
}
