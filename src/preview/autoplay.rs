//! The bot: a whole play of a map planned ahead, with a few human mistakes.
//!
//! It mostly hits 300s, with about 7% 100s, 2% 50s and 1% misses, spread out
//! and the same on every run, since they come from the map's seed. The
//! cursor moves like a hand (see `mover`), and where it is and whether its
//! button is down are pure functions of time, so seeking costs nothing.

mod mover;

use std::ops::RangeInclusive;

use crate::osu::beatmap::{Point, SliderEventKind};

use super::assets::Judgement;
use super::map::{Object, ObjectKind, PlayMap, Rules};
use mover::{CursorPath, Waypoint, WaypointKind};

/// Chances of each mistake on a note where one is allowed. A little above
/// the mix wanted, since the spacing rules turn some of them down.
const MISS_CHANCE: f64 = 0.0125;
const FIFTY_CHANCE: f64 = 0.022;
const HUNDRED_CHANCE: f64 = 0.077;
/// Misses are at least this many notes…
const NOTES_BETWEEN_MISSES: usize = 20;
/// …and this many ms apart.
const TIME_BETWEEN_MISSES: f64 = 5000.0;
/// A mistake keeps this far from the presses around it.
const ROOM_FOR_MISTAKES: f64 = 10.0;
/// Presses off by this much less than a window's edge, to stay inside it.
const WINDOW_MARGIN: f64 = 4.0;
/// How long a tap holds the button.
const TAP: f64 = 70.0;
/// A slider is held this much past its end.
const HOLD_PAST_SLIDER: f64 = 20.0;
/// A missed note: the cursor stops this many radii short of it.
const STOP_SHORT: f32 = 1.6;

/// What the bot means to do on one object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Intent {
    /// On time; a slider followed to the end.
    Perfect,
    /// A press this many ms off (late above 0), for a 100 or a 50.
    Off(f64),
    /// A slider let go of at this time, before its end.
    LetGo(f64),
    /// No press, and the cursor stops short.
    Miss,
}

#[derive(Debug, Clone)]
// The tests read what the bot meant and what it should get.
#[cfg_attr(not(test), allow(dead_code))]
pub struct Plan {
    /// One per object.
    pub intents: Vec<Intent>,
    /// What each object should be judged, as the rules judge those intents
    /// (no geki or katu).
    pub expected: Vec<Judgement>,
    /// When the button goes down and up, in order, never overlapping.
    presses: Vec<(f64, f64)>,
    cursor: CursorPath,
}

impl Plan {
    pub fn new(map: &PlayMap) -> Self {
        let intents = choose_intents(map);
        let expected = map
            .objects
            .iter()
            .zip(&intents)
            .map(|(object, intent)| expected_judgement(object, *intent, &map.rules))
            .collect();
        let presses = presses_for(map, &intents);
        let waypoints = waypoints_for(map, &intents);
        let cursor = CursorPath::new(&waypoints, map.rules.preempt);
        Self {
            intents,
            expected,
            presses,
            cursor,
        }
    }

    /// Where the cursor is at `t`.
    pub fn cursor_at(&self, t: f64) -> Point {
        self.cursor.at(t)
    }

    /// Whether the button is down at `t`: from a press's start, up to but
    /// not at its end.
    pub fn is_pressed(&self, t: f64) -> bool {
        let count = self.presses.partition_point(|(down, _)| *down <= t);
        count > 0 && t < self.presses[count - 1].1
    }

    /// The presses that started by `t`, the last one last, each from when
    /// the button goes down to when it goes up.
    pub fn presses_until(&self, t: f64) -> &[(f64, f64)] {
        let count = self.presses.partition_point(|(down, _)| *down <= t);
        &self.presses[..count]
    }

    /// The first time after `t` the button goes down (`true`) or up.
    pub fn next_change_after(&self, t: f64) -> Option<(f64, bool)> {
        let count = self.presses.partition_point(|(down, _)| *down <= t);
        if count > 0 && self.presses[count - 1].1 > t {
            return Some((self.presses[count - 1].1, false));
        }
        self.presses.get(count).map(|(down, _)| (*down, true))
    }
}

/// splitmix64: small, fast and the same everywhere.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// 0..1.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn within(&mut self, range: RangeInclusive<f64>) -> f64 {
        range.start() + (range.end() - range.start()) * self.unit()
    }

    fn sign(&mut self) -> f64 {
        if self.next() & 1 == 0 {
            -1.0
        } else {
            1.0
        }
    }
}

/// The mistake drawn for one note, before checking it's allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Draw {
    Great,
    Hundred,
    Fifty,
    Miss,
}

fn draw(random: &mut Random) -> Draw {
    let roll = random.unit();
    if roll < MISS_CHANCE {
        Draw::Miss
    } else if roll < MISS_CHANCE + FIFTY_CHANCE {
        Draw::Fifty
    } else if roll < MISS_CHANCE + FIFTY_CHANCE + HUNDRED_CHANCE {
        Draw::Hundred
    } else {
        Draw::Great
    }
}

/// Where the last miss was, to keep the next one away.
struct LastMiss {
    note: usize,
    time: f64,
}

fn choose_intents(map: &PlayMap) -> Vec<Intent> {
    let mut random = Random(map.seed);
    let mut intents = vec![Intent::Perfect; map.objects.len()];
    let mut last_miss: Option<LastMiss> = None;
    let mut last_was_great = true;
    let mut note = 0;
    for (ix, object) in map.objects.iter().enumerate() {
        if object.is_spinner() {
            continue;
        }
        note += 1;
        let drawn = draw(&mut random);
        let room = Room::around(map, ix);
        let miss_is_far = last_miss.as_ref().is_none_or(|m| {
            note - m.note >= NOTES_BETWEEN_MISSES && object.start - m.time >= TIME_BETWEEN_MISSES
        });
        let can_miss = miss_is_far && room.after > map.rules.window_50 + ROOM_FOR_MISTAKES;
        let intent = match drawn {
            _ if !last_was_great => Intent::Perfect,
            Draw::Miss if can_miss => Intent::Miss,
            Draw::Hundred | Draw::Fifty => mistake(object, &map.rules, drawn, room, &mut random),
            _ => Intent::Perfect,
        };
        if intent == Intent::Miss {
            last_miss = Some(LastMiss {
                note,
                time: object.start,
            });
        }
        last_was_great = intent == Intent::Perfect;
        intents[ix] = intent;
    }
    intents
}

/// Time around a note before the bot's press for the note before is over,
/// and after it before the press for the next one. A mistake has to fit in
/// it, or it would lock the next note (notelock) or cut the last one short.
#[derive(Debug, Clone, Copy)]
struct Room {
    before: f64,
    after: f64,
}

impl Room {
    fn around(map: &PlayMap, ix: usize) -> Self {
        let object = &map.objects[ix];
        let before = match ix.checked_sub(1) {
            Some(previous) => object.start - (map.objects[previous].end + HOLD_PAST_SLIDER),
            None => f64::INFINITY,
        };
        let after = map
            .objects
            .get(ix + 1)
            .map_or(f64::INFINITY, |next| next.start - object.start);
        Self { before, after }
    }
}

/// A 100 or a 50: a press that far off on a circle, letting go early on a
/// slider.
fn mistake(object: &Object, rules: &Rules, drawn: Draw, room: Room, random: &mut Random) -> Intent {
    match &object.kind {
        ObjectKind::Slider(slider) => {
            let parts = &slider.events;
            // A 100 misses only the end; a 50 keeps only the head.
            let kept = if drawn == Draw::Hundred {
                parts.len().saturating_sub(2)
            } else {
                1
            };
            let last_kept = parts[kept.saturating_sub(1)].time;
            let first_dropped = parts[kept.min(parts.len() - 1)].time;
            Intent::LetGo((last_kept + first_dropped) / 2.0)
        }
        _ => {
            let window = if drawn == Draw::Hundred {
                rules.window_300 + WINDOW_MARGIN..=rules.window_100 - WINDOW_MARGIN
            } else {
                rules.window_100 + WINDOW_MARGIN..=rules.window_50 - WINDOW_MARGIN
            };
            let off = random.within(window);
            let can_be_late = off + ROOM_FOR_MISTAKES < room.after;
            let can_be_early = off + ROOM_FOR_MISTAKES < room.before;
            let sign = random.sign();
            match (can_be_early, can_be_late) {
                (true, true) => Intent::Off(sign * off),
                (false, true) => Intent::Off(off),
                (true, false) => Intent::Off(-off),
                (false, false) => Intent::Perfect,
            }
        }
    }
}

/// What the rules give an object played this way: the stable slider rule
/// is all parts for a 300, half for a 100 and any for a 50.
fn expected_judgement(object: &Object, intent: Intent, rules: &Rules) -> Judgement {
    match (intent, &object.kind) {
        (Intent::Miss, _) => Judgement::Miss,
        (Intent::Perfect, _) => Judgement::Hit300,
        (Intent::Off(off), _) => judgement_for_offset(off.abs(), rules),
        (Intent::LetGo(at), ObjectKind::Slider(slider)) => {
            let parts: Vec<_> = slider
                .events
                .iter()
                .filter(|e| e.kind != SliderEventKind::Tail)
                .collect();
            let followed = parts.iter().filter(|e| e.time < at).count();
            slider_judgement(followed, parts.len())
        }
        (Intent::LetGo(_), _) => Judgement::Hit300,
    }
}

/// How a hit this far from its time is judged.
pub fn judgement_for_offset(off: f64, rules: &Rules) -> Judgement {
    if off <= rules.window_300 {
        Judgement::Hit300
    } else if off <= rules.window_100 {
        Judgement::Hit100
    } else if off <= rules.window_50 {
        Judgement::Hit50
    } else {
        Judgement::Miss
    }
}

/// Stable's slider judgement from how many of its parts (the head, ticks,
/// repeats and end) were hit.
pub fn slider_judgement(hit: usize, total: usize) -> Judgement {
    if hit == total {
        Judgement::Hit300
    } else if hit * 2 >= total {
        Judgement::Hit100
    } else if hit > 0 {
        Judgement::Hit50
    } else {
        Judgement::Miss
    }
}

/// When the bot presses for each object.
fn press_time(object: &Object, intent: Intent) -> f64 {
    match intent {
        Intent::Off(off) => object.start + off,
        _ => object.start,
    }
}

fn presses_for(map: &PlayMap, intents: &[Intent]) -> Vec<(f64, f64)> {
    let mut presses: Vec<(f64, f64)> = Vec::with_capacity(map.objects.len());
    for (object, intent) in map.objects.iter().zip(intents) {
        if *intent == Intent::Miss {
            continue;
        }
        let down = press_time(object, *intent);
        let up = match (&object.kind, intent) {
            (ObjectKind::Slider(_), Intent::LetGo(at)) => *at,
            (ObjectKind::Slider(_), _) => object.end + HOLD_PAST_SLIDER,
            (ObjectKind::Spinner(_), _) => object.end,
            (ObjectKind::Circle, _) => down + TAP,
        };
        presses.push((down, up));
    }
    presses.sort_by(|a, b| a.0.total_cmp(&b.0));
    // One button: let go before the next press, and drop presses on the
    // same instant (two notes at once).
    presses.dedup_by(|later, earlier| later.0 <= earlier.0);
    for ix in 1..presses.len() {
        let next_down = presses[ix].0;
        let previous = &mut presses[ix - 1];
        if previous.1 >= next_down {
            previous.1 = (previous.0 + next_down) / 2.0;
        }
    }
    presses
}

/// Where the cursor has to be, and when.
fn waypoints_for(map: &PlayMap, intents: &[Intent]) -> Vec<Waypoint> {
    let mut waypoints: Vec<Waypoint> = Vec::with_capacity(map.objects.len());
    for (object, intent) in map.objects.iter().zip(intents) {
        let came_from = waypoints.last().map_or(object.pos, |w| match &w.kind {
            WaypointKind::Spot(at) => *at,
            _ => object.pos,
        });
        let kind = match (&object.kind, intent) {
            (_, Intent::Miss) => {
                WaypointKind::Spot(short_of(object.pos, came_from, map.rules.radius))
            }
            (ObjectKind::Slider(slider), _) => WaypointKind::Slider(slider.ball(object.start)),
            (ObjectKind::Spinner(_), _) => WaypointKind::Spinner,
            (ObjectKind::Circle, _) => WaypointKind::Spot(object.pos),
        };
        let arrive = press_time(object, *intent);
        let leave = match &object.kind {
            ObjectKind::Circle => arrive,
            _ => object.end,
        };
        waypoints.push(Waypoint {
            arrive,
            leave: leave.max(arrive),
            kind,
        });
    }
    waypoints
}

/// A spot just outside the note, on the side the cursor comes from.
fn short_of(target: Point, came_from: Point, radius: f32) -> Point {
    let (dx, dy) = (came_from.0 - target.0, came_from.1 - target.1);
    let length = dx.hypot(dy);
    let (ux, uy) = if length > 1.0 {
        (dx / length, dy / length)
    } else {
        (-1.0, 0.0)
    };
    let away = radius * STOP_SHORT;
    (target.0 + ux * away, target.1 + uy * away)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Write;

    use super::*;
    use crate::preview::map::tests::{many_circles, parse_fixture};

    fn all_kinds() -> PlayMap {
        parse_fixture(include_str!("../osu/beatmap/fixtures/all_kinds.osu"))
    }

    /// 1000 notes, a slider every fourth, 400 ms apart.
    pub fn long_map() -> PlayMap {
        let mut text = String::from(
            "osu file format v14\n\n[General]\nAudioFilename: a.mp3\n\n[Difficulty]\n\
             HPDrainRate:5\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\n\
             SliderMultiplier:1.8\nSliderTickRate:2\n\n[TimingPoints]\n0,400,4,2,0,70,1,0\n\n\
             [HitObjects]\n",
        );
        for n in 0..1000 {
            let x = 60 + (n * 37) % 390;
            let y = 60 + (n * 53) % 260;
            let time = 1000 + n * 400;
            if n % 4 == 3 {
                writeln!(text, "{x},{y},{time},2,0,L|{}:{},1,60", x + 60, y).unwrap();
            } else {
                writeln!(text, "{x},{y},{time},1,0,0:0:0:0:").unwrap();
            }
        }
        parse_fixture(&text)
    }

    #[test]
    fn mistakes_are_the_same_every_run() {
        let map = long_map();
        assert_eq!(Plan::new(&map).intents, Plan::new(&map).intents);
        let mut other = long_map();
        other.seed ^= 1;
        assert_ne!(Plan::new(&map).intents, Plan::new(&other).intents);
    }

    #[test]
    fn the_mix_is_about_90_7_2_1() {
        let plan = Plan::new(&long_map());
        let share = |judgement: Judgement| {
            let count = plan.expected.iter().filter(|j| **j == judgement).count();
            count as f64 / plan.expected.len() as f64
        };
        let (great, hundred, fifty, miss) = (
            share(Judgement::Hit300),
            share(Judgement::Hit100),
            share(Judgement::Hit50),
            share(Judgement::Miss),
        );
        let mix = format!("{great} {hundred} {fifty} {miss}");
        assert!((0.87..=0.93).contains(&great), "{mix}");
        assert!((0.04..=0.10).contains(&hundred), "{mix}");
        assert!((0.005..=0.04).contains(&fifty), "{mix}");
        assert!((0.005..=0.02).contains(&miss), "{mix}");
    }

    #[test]
    fn misses_are_never_close() {
        let map = long_map();
        let plan = Plan::new(&map);
        let misses: Vec<usize> = (0..map.objects.len())
            .filter(|ix| plan.intents[*ix] == Intent::Miss)
            .collect();
        assert!(misses.len() >= 3);
        for pair in misses.windows(2) {
            assert!(pair[1] - pair[0] >= NOTES_BETWEEN_MISSES);
            let gap = map.objects[pair[1]].start - map.objects[pair[0]].start;
            assert!(gap >= TIME_BETWEEN_MISSES);
        }
        for pair in plan.expected.windows(2) {
            let both_off = pair.iter().all(|j| *j != Judgement::Hit300);
            assert!(!both_off, "two mistakes in a row");
        }
    }

    #[test]
    fn the_cursor_never_jumps() {
        for map in [all_kinds(), PlayMap::demo(), long_map()] {
            let plan = Plan::new(&map);
            let mut last = plan.cursor_at(map.start);
            let mut t = map.start;
            while t < map.end + 1000.0 {
                t += 1.0;
                let here = plan.cursor_at(t);
                let step = (here.0 - last.0).hypot(here.1 - last.1);
                assert!(step < 6.0, "{} jumps {step} px at {t}", map.label);
                last = here;
            }
        }
    }

    #[test]
    fn the_cursor_is_on_each_object_at_its_time() {
        for map in [all_kinds(), PlayMap::demo(), long_map()] {
            let plan = Plan::new(&map);
            for (object, intent) in map.objects.iter().zip(&plan.intents) {
                if *intent != Intent::Perfect || object.is_spinner() {
                    continue;
                }
                let at = plan.cursor_at(object.start);
                let off = (at.0 - object.pos.0).hypot(at.1 - object.pos.1);
                assert!(off < map.rules.radius / 3.0, "{off} px at {}", object.start);
            }
        }
    }

    #[test]
    fn the_button_goes_down_and_up() {
        let map = PlayMap::demo();
        let plan = Plan::new(&map);
        let first = map.objects[0].start;
        assert!(!plan.is_pressed(first - 1.0));
        assert!(plan.is_pressed(first) == (plan.intents[0] != Intent::Miss));
        assert_eq!(plan.next_change_after(first - 1.0).map(|c| c.1), Some(true));
        // Held through the spinner.
        let spinner = &map.objects[4];
        assert!(plan.is_pressed((spinner.start + spinner.end) / 2.0));
    }

    #[test]
    fn mistakes_fit_between_dense_notes() {
        // 100 ms apart: no room for a miss, and every press off by less than
        // the gap.
        let mut map = parse_fixture(&many_circles(400));
        for (n, object) in map.objects.iter_mut().enumerate() {
            object.start = 1000.0 + n as f64 * 100.0;
            object.end = object.start;
        }
        let plan = Plan::new(&map);
        assert!(!plan.intents.contains(&Intent::Miss));
        let offs: Vec<f64> = plan
            .intents
            .iter()
            .filter_map(|i| match i {
                Intent::Off(off) => Some(*off),
                _ => None,
            })
            .collect();
        assert!(!offs.is_empty());
        assert!(offs.iter().all(|off| off.abs() < 90.0), "{offs:?}");
    }
}
