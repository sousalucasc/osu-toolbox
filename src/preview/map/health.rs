//! How health drains and fills on a map, the way stable does it.
//!
//! The amounts are stable's (out of 200 there), as lazer copies them in
//! `OsuLegacyHealthProcessor.cs`. How fast health drains is searched for per
//! map, as `LegacyDrainingHealthProcessor.ComputeDrainRate` does: the fastest
//! drain a perfect play survives with some health to spare.

use crate::osu::beatmap::{Break, SliderEventKind};

use super::{difficulty_range, Object, ObjectKind};

/// What changes health.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HpChange {
    Hit300,
    Hit100,
    Hit50,
    Miss,
    /// A slider's head, repeat or end followed.
    SliderEdge,
    SliderTick,
    /// A slider's head, tick, repeat or end missed.
    SliderPartMissed,
    SpinnerSpin,
    SpinnerBonus,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Health {
    /// Health lost per ms while it drains.
    pub drain_rate: f64,
    /// Scales every gain, raised on maps with little to gain from.
    gain_multiplier: f64,
    miss: f64,
    part_missed: f64,
    /// Health drains from the first object to the end of the last one…
    drain_start: f64,
    drain_end: f64,
    /// …but not from the last object before a break to the first after it.
    no_drain: Vec<(f64, f64)>,
}

impl Health {
    pub fn new(objects: &[Object], breaks: &[Break], hp: f32) -> Self {
        let hp = f64::from(hp);
        let (drain_rate, gain_multiplier) = drain_rate_and_multiplier(objects, breaks, hp);
        Self {
            drain_rate,
            gain_multiplier,
            miss: difficulty_range(hp, -0.03, -0.125, -0.2),
            part_missed: difficulty_range(hp, -0.02, -0.075, -0.14),
            drain_start: objects.first().map_or(0.0, |o| o.start),
            drain_end: objects
                .iter()
                .map(|o| o.end)
                .fold(f64::NEG_INFINITY, f64::max),
            no_drain: no_drain_periods(objects, breaks),
        }
    }

    /// How much health `change` gives (or takes, below 0), out of 1.
    pub fn change(&self, change: HpChange) -> f64 {
        match change {
            HpChange::Miss => self.miss,
            HpChange::SliderPartMissed => self.part_missed,
            gain => self.gain_multiplier * base_gain(gain),
        }
    }

    /// How much health drains from `from` to `to`.
    pub fn drain_between(&self, from: f64, to: f64) -> f64 {
        let from = from.max(self.drain_start);
        let to = to.min(self.drain_end);
        if to <= from {
            return 0.0;
        }
        let paused: f64 = self
            .no_drain
            .iter()
            .map(|(start, end)| (to.min(*end) - from.max(*start)).max(0.0))
            .sum();
        self.drain_rate * (to - from - paused)
    }
}

/// Gains before the map's multiplier.
fn base_gain(change: HpChange) -> f64 {
    match change {
        HpChange::Hit300 => 0.03,
        HpChange::Hit100 => 0.011,
        HpChange::Hit50 => 0.002,
        HpChange::SliderEdge => 0.02,
        HpChange::SliderTick => 0.015,
        HpChange::SpinnerSpin => 0.0085,
        HpChange::SpinnerBonus => 0.01,
        HpChange::Miss | HpChange::SliderPartMissed => 0.0,
    }
}

fn no_drain_periods(objects: &[Object], breaks: &[Break]) -> Vec<(f64, f64)> {
    breaks
        .iter()
        .map(|b| {
            let before = objects
                .iter()
                .map(|o| o.end)
                .filter(|end| *end <= b.start)
                .fold(f64::MIN, f64::max);
            let after = objects
                .iter()
                .map(|o| o.start)
                .find(|start| *start >= b.end)
                .unwrap_or(f64::MAX);
            (before, after)
        })
        .collect()
}

/// The gains of everything inside an object, then of the object itself, on
/// a perfect play.
fn perfect_gains(object: &Object) -> impl Iterator<Item = HpChange> + '_ {
    let parts: Box<dyn Iterator<Item = HpChange>> = match &object.kind {
        ObjectKind::Circle => Box::new(std::iter::empty()),
        ObjectKind::Slider(slider) => Box::new(
            slider
                .events
                .iter()
                .filter(|e| e.kind != SliderEventKind::Tail)
                .map(|e| match e.kind {
                    SliderEventKind::Tick => HpChange::SliderTick,
                    _ => HpChange::SliderEdge,
                }),
        ),
        // The spins before the bonus ones.
        ObjectKind::Spinner(spinner) => Box::new(std::iter::repeat_n(
            HpChange::SpinnerSpin,
            (spinner.bonus_after() / 2) as usize,
        )),
    };
    parts.chain(std::iter::once(HpChange::Hit300))
}

/// `LegacyDrainingHealthProcessor.ComputeDrainRate`: start with a fast drain
/// and slow it down until a perfect play never drops too low, ends high
/// enough and gains enough on average.
fn drain_rate_and_multiplier(objects: &[Object], breaks: &[Break], hp: f64) -> (f64, f64) {
    let lowest_ever = difficulty_range(hp, 0.975, 0.8, 0.3);
    let lowest_end = difficulty_range(hp, 0.99, 0.9, 0.4);
    let recovery_wanted = difficulty_range(hp, 0.04, 0.02, 0.0);
    let Some(first) = objects.first() else {
        return (0.0, 1.0);
    };
    let mut drop = 0.00025;
    let mut multiplier: f64 = 1.0;
    loop {
        let mut health = Simulated::default();
        let mut last_time = first.start;
        let mut next_break = 0;
        let mut failed = false;
        for object in objects {
            while next_break < breaks.len() && breaks[next_break].end <= object.start {
                last_time = object.start;
                next_break += 1;
            }
            health.reduce(drop * (object.start - last_time));
            last_time = object.end;
            if health.now <= lowest_ever {
                failed = true;
                drop *= 0.96;
                break;
            }
            let during = drop * (object.end - object.start);
            let overkill = (during - health.now).max(0.0);
            health.reduce(during);
            let mut gains = perfect_gains(object).peekable();
            while let Some(gain) = gains.next() {
                // The object's own gain comes after the overkill check.
                if gains.peek().is_none() && overkill > 0.0 && health.now - overkill <= lowest_ever
                {
                    failed = true;
                    break;
                }
                health.increase(multiplier * base_gain(gain));
            }
            if failed {
                drop *= 0.96;
                break;
            }
        }
        if !failed && health.now < lowest_end {
            failed = true;
            drop *= 0.94;
            multiplier *= 1.01;
        }
        let recovery = (health.uncapped - 1.0) / objects.len().max(1) as f64;
        if !failed && recovery < recovery_wanted {
            failed = true;
            drop *= 0.96;
            multiplier *= 1.01;
        }
        if !failed && multiplier.is_infinite() {
            return (0.0, 1.0);
        }
        if !failed {
            return (drop, multiplier);
        }
    }
}

/// Health in the drain search: capped at 0..=1, and without the cap above.
struct Simulated {
    now: f64,
    uncapped: f64,
}

impl Default for Simulated {
    fn default() -> Self {
        Self {
            now: 1.0,
            uncapped: 1.0,
        }
    }
}

impl Simulated {
    fn reduce(&mut self, amount: f64) {
        self.now = (self.now - amount).max(0.0);
        self.uncapped = (self.uncapped - amount).max(0.0);
    }

    fn increase(&mut self, amount: f64) {
        self.now = (self.now + amount).clamp(0.0, 1.0);
        self.uncapped += amount;
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{many_circles, parse_fixture};
    use super::super::PlayMap;
    use super::*;

    #[test]
    fn a_dense_map_drains_and_misses_cost_more_with_hp() {
        let map = parse_fixture(&many_circles(200));
        let health = &map.health;
        assert!(health.drain_rate > 0.0 && health.drain_rate <= 0.00025);
        // HP 5: a miss takes 0.125, a 300 gives at least 0.03.
        assert_eq!(health.change(HpChange::Miss), -0.125);
        assert!(health.change(HpChange::Hit300) >= 0.03);
    }

    #[test]
    fn no_drain_from_before_a_break_to_after_it() {
        let map = parse_fixture(include_str!("../../osu/beatmap/fixtures/all_kinds.osu"));
        let health = &map.health;
        // The break is 10000..12000; the objects around it end at 7000 and
        // start at 13000.
        assert_eq!(health.drain_between(7000.0, 13000.0), 0.0);
        let rate = health.drain_rate;
        assert!((health.drain_between(6000.0, 14000.0) - rate * 1000.0).abs() < 1e-12);
        // Nothing before the first object.
        assert_eq!(health.drain_between(0.0, 1000.0), 0.0);
    }

    #[test]
    fn the_demo_survives_a_perfect_play() {
        let demo = PlayMap::demo();
        assert!(demo.health.drain_rate > 0.0);
    }
}
