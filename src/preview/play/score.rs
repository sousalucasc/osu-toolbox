//! Score, combo, accuracy and health, changed only by events, so playing and
//! replaying a recording add up the same.
//!
//! ScoreV1 as stable counts it (osu! wiki, "ScoreV1 (osu!)", and lazer's
//! `OsuLegacyScoreSimulator.cs`, which copies stable's integer maths).

use crate::preview::assets::Judgement;
use crate::preview::map::health::HpChange;
use crate::preview::map::{ObjectKind, PlayMap};

use super::Event;

/// Points of a slider's head, repeats and end…
const SLIDER_EDGE_POINTS: u64 = 30;
/// …and of its ticks.
const SLIDER_TICK_POINTS: u64 = 10;
/// Each full spin of a spinner…
const SPIN_POINTS: u64 = 100;
/// …and each one past what it needs, instead.
const BONUS_SPIN_POINTS: u64 = 1100;

#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    pub score: u64,
    pub combo: u32,
    pub max_combo: u32,
    /// 300s, 100s, 50s and misses.
    pub counts: [u32; 4],
    /// 0..=1.
    pub hp: f64,
    /// Health has drained up to here.
    drained_until: f64,
}

impl Score {
    /// Full health, nothing scored, at `start`.
    pub fn new(start: f64) -> Self {
        Self {
            score: 0,
            combo: 0,
            max_combo: 0,
            counts: [0; 4],
            hp: 1.0,
            drained_until: start,
        }
    }

    /// 0..=1, 1 before anything is judged. For the HUD, which comes next.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn accuracy(&self) -> f32 {
        let [great, ok, meh, miss] = self.counts.map(u64::from);
        let total = great + ok + meh + miss;
        if total == 0 {
            return 1.0;
        }
        (300 * great + 100 * ok + 50 * meh) as f32 / (300 * total) as f32
    }

    /// Lets health drain up to `to` (never backwards).
    pub fn drain_to(&mut self, to: f64, map: &PlayMap) {
        if to <= self.drained_until {
            return;
        }
        let lost = map.health.drain_between(self.drained_until, to);
        self.hp = (self.hp - lost).clamp(0.0, 1.0);
        self.drained_until = to;
    }

    /// Counts what `event` changes, after draining up to its time.
    pub fn apply(&mut self, event: &Event, map: &PlayMap) {
        self.drain_to(event.time(), map);
        match *event {
            Event::Judged {
                object, judgement, ..
            } => self.judge(judgement, &map.objects[object].kind, map),
            Event::SliderHead { judgement, .. } => self.part(
                judgement != Judgement::Miss,
                SLIDER_EDGE_POINTS,
                HpChange::SliderEdge,
                map,
            ),
            Event::SliderTick { hit, .. } => {
                self.part(hit, SLIDER_TICK_POINTS, HpChange::SliderTick, map)
            }
            Event::SliderRepeat { hit, .. } | Event::SliderEnd { hit, .. } => {
                self.part(hit, SLIDER_EDGE_POINTS, HpChange::SliderEdge, map)
            }
            Event::SpinnerSpin { .. } => {
                self.score += SPIN_POINTS;
                self.heal(HpChange::SpinnerSpin, map);
            }
            Event::SpinnerBonus { .. } => {
                self.score += BONUS_SPIN_POINTS;
                self.heal(HpChange::SpinnerBonus, map);
            }
            Event::ComboBreak { .. } => self.combo = 0,
            Event::SliderTail { .. }
            | Event::FollowStart { .. }
            | Event::FollowLost { .. }
            | Event::SpinnerTurn { .. } => {}
        }
    }

    /// A whole object's judgement: its value times the combo so far. A
    /// circle or spinner then adds to the combo; a slider's parts already
    /// did.
    fn judge(&mut self, judgement: Judgement, kind: &ObjectKind, map: &PlayMap) {
        let (value, slot, change) = match judgement {
            Judgement::Hit300 | Judgement::Katu300 | Judgement::Geki => (300, 0, HpChange::Hit300),
            Judgement::Hit100 | Judgement::Katu100 => (100, 1, HpChange::Hit100),
            Judgement::Hit50 => (50, 2, HpChange::Hit50),
            Judgement::Miss => (0, 3, HpChange::Miss),
        };
        self.counts[slot] += 1;
        self.heal(change, map);
        if value == 0 {
            return;
        }
        let combo_factor = f64::from(self.combo.saturating_sub(1));
        // `scoreIncrease / 25` is integer division in stable.
        let bonus = combo_factor * (value / 25) as f64 * map.rules.score_multiplier;
        self.score += value + bonus as u64;
        if !matches!(kind, ObjectKind::Slider(_)) {
            self.add_combo();
        }
    }

    /// A slider's head, tick, repeat or end.
    fn part(&mut self, hit: bool, points: u64, change: HpChange, map: &PlayMap) {
        if hit {
            self.score += points;
            self.add_combo();
            self.heal(change, map);
        } else {
            self.heal(HpChange::SliderPartMissed, map);
        }
    }

    fn add_combo(&mut self) {
        self.combo += 1;
        self.max_combo = self.max_combo.max(self.combo);
    }

    fn heal(&mut self, change: HpChange, map: &PlayMap) {
        self.hp = (self.hp + map.health.change(change)).clamp(0.0, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(object: usize, judgement: Judgement) -> Event {
        Event::Judged {
            object,
            judgement,
            time: 3000.0,
            combo_end: None,
        }
    }

    #[test]
    fn score_v1_matches_hand_computed_values() {
        let mut map = PlayMap::demo();
        map.rules.score_multiplier = 4.0;
        let mut score = Score::new(map.start);
        // The combo factor is the combo before the hit, less one: 0 for the
        // first two hits, 1 for the third.
        score.apply(&judged(0, Judgement::Hit300), &map);
        assert_eq!(score.score, 300);
        score.apply(&judged(1, Judgement::Hit300), &map);
        assert_eq!(score.score, 600);
        score.apply(&judged(2, Judgement::Hit100), &map);
        // 100 + 1 * 4 * 4.
        assert_eq!(score.score, 600 + 116);
        assert_eq!((score.combo, score.max_combo), (3, 3));
        score.apply(
            &Event::ComboBreak {
                time: 3000.0,
                combo: 3,
            },
            &map,
        );
        assert_eq!((score.combo, score.max_combo), (0, 3));
        score.apply(
            &Event::SliderTick {
                object: 3,
                part: 0,
                time: 3000.0,
                hit: true,
            },
            &map,
        );
        assert_eq!(score.score, 716 + 10);
        assert_eq!(score.counts, [2, 1, 0, 0]);
        assert!((score.accuracy() - 700.0 / 900.0).abs() < 1e-6);
    }

    #[test]
    fn a_slider_scores_its_parts_then_its_judgement_on_the_combo_they_made() {
        let mut map = PlayMap::demo();
        map.rules.score_multiplier = 2.0;
        let mut score = Score::new(map.start);
        let head = Event::SliderHead {
            object: 3,
            time: 3000.0,
            judgement: Judgement::Hit300,
        };
        let end = Event::SliderEnd {
            object: 3,
            part: 3,
            time: 3000.0,
            hit: true,
        };
        score.apply(&head, &map);
        score.apply(&end, &map);
        score.apply(&judged(3, Judgement::Hit300), &map);
        // 30 + 30, then 300 + (2 - 1) * 12 * 2; the slider adds no combo.
        assert_eq!(score.score, 60 + 324);
        assert_eq!(score.combo, 2);
    }

    #[test]
    fn health_drains_outside_breaks_and_fills_on_hits() {
        let map = PlayMap::demo();
        let mut score = Score::new(map.start);
        let rate = map.health.drain_rate;
        score.drain_to(3900.0, &map);
        // Draining starts at the first object.
        assert!((score.hp - (1.0 - rate * 1000.0)).abs() < 1e-9);
        let before = score.hp;
        score.apply(&judged(2, Judgement::Hit300), &map);
        assert!(score.hp > before);
        let before = score.hp;
        score.apply(&judged(2, Judgement::Miss), &map);
        assert!(score.hp < before - 0.1);

        let with_break = crate::preview::map::tests::parse_fixture(include_str!(
            "../../osu/beatmap/fixtures/all_kinds.osu"
        ));
        let mut score = Score::new(with_break.start);
        score.drain_to(7000.0, &with_break);
        let before_break = score.hp;
        score.drain_to(13000.0, &with_break);
        assert_eq!(score.hp, before_break);
    }
}
