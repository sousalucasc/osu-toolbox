//! The rules of the preview: what is there to hit, and how each hit counts.
//!
//! Three circles and a slider that comes back repeat forever. They are played
//! either by a bot or by the player, and both go through the same rules.
//!
//! Distances are in osu! pixels (the playfield is 512x384) and times in
//! milliseconds. The numbers are osu! stable's own.

use std::collections::VecDeque;

use super::assets::Judgement;
use super::motion::{between, ease_out, progress, Point};

pub const PLAYFIELD: Point = (512.0, 384.0);

/// Approach rate 9.
pub const PREEMPT: f32 = 600.0;
/// Circle size 4.
pub const RADIUS: f32 = 36.48;
/// Overall difficulty 8: how far from the time a hit can be.
const WINDOW_300: f32 = 32.0;
const WINDOW_100: f32 = 76.0;
pub const WINDOW_50: f32 = 120.0;
/// A click this early already counts, as a miss.
const TOO_EARLY: f32 = 400.0;
/// How far the cursor can be from the ball while it follows it.
const FOLLOW_RADIUS: f32 = RADIUS * 2.4;

pub const CIRCLES: [(Point, f32); 3] = [
    ((95.0, 181.0), 900.0),
    ((218.0, 80.0), 1400.0),
    ((224.0, 292.0), 1900.0),
];
pub const SLIDER: f32 = 2400.0;
pub const SPAN: f32 = 340.0;
pub const SLIDER_END: f32 = SLIDER + SPAN * 2.0;
/// Then everything starts again.
pub const ROUND: f32 = SLIDER_END + 620.0;

/// The moments that count on a slider besides its start: a tick, the turn,
/// another tick and the end, which is forgiving with an early release.
pub const MARKS: [f32; 4] = [
    SLIDER + SPAN * 0.5,
    SLIDER + SPAN,
    SLIDER + SPAN * 1.5,
    SLIDER_END - 36.0,
];

/// The bot stops here on its way to the first circle, and misses it.
const BOT_MISS: Point = (152.0, 200.0);
/// And hits the second one this late, for a 100.
const BOT_LATE: f32 = 55.0;

/// Longest step between two looks at the cursor.
const STEP: f64 = 2.0;

/// The curve of the slider, as points at equal distances.
pub struct Curve(pub Vec<Point>);

impl Curve {
    pub fn new() -> Self {
        let bezier = |t: f32| {
            let points = [
                (347.0, 222.0),
                (385.0, 203.0),
                (425.0, 177.0),
                (435.0, 117.0),
            ];
            let u = 1.0 - t;
            let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            points
                .iter()
                .zip(weights)
                .fold((0.0, 0.0), |sum, (p, w)| (sum.0 + p.0 * w, sum.1 + p.1 * w))
        };
        let fine: Vec<Point> = (0..=1000).map(|n| bezier(n as f32 / 1000.0)).collect();
        let mut lengths = vec![0.0];
        for pair in fine.windows(2) {
            lengths.push(lengths[lengths.len() - 1] + distance(pair[0], pair[1]));
        }
        let total = lengths[lengths.len() - 1];
        let points = (0..=96)
            .map(|n| {
                let wanted = total * n as f32 / 96.0;
                let ix = lengths.partition_point(|l| *l < wanted).min(1000);
                fine[ix]
            })
            .collect();
        Self(points)
    }

    pub fn at(&self, t: f32) -> Point {
        let last = self.0.len() - 1;
        let place = t.clamp(0.0, 1.0) * last as f32;
        let ix = (place as usize).min(last - 1);
        between(self.0[ix], self.0[ix + 1], place - ix as f32)
    }

    /// Direction from the start to the end, in radians.
    pub fn angle(&self, t: f32) -> f32 {
        let (a, b) = (self.at(t - 0.02), self.at(t + 0.02));
        (b.1 - a.1).atan2(b.0 - a.0)
    }

    pub fn length(&self) -> f32 {
        self.0.windows(2).map(|p| distance(p[0], p[1])).sum()
    }

    /// Where the ball is at a time of the round.
    pub fn ball(&self, t: f32) -> Point {
        self.at(ball_place(t))
    }
}

/// How far along the curve the ball is, from 0 to 1.
pub fn ball_place(t: f32) -> f32 {
    let spans = ((t - SLIDER) / SPAN).clamp(0.0, 2.0);
    if spans <= 1.0 {
        spans
    } else {
        2.0 - spans
    }
}

fn distance(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The outcome of something and when it was decided, in the round's time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    pub judgement: Judgement,
    pub time: f32,
}

impl Outcome {
    pub fn is_hit(self) -> bool {
        self.judgement != Judgement::Miss
    }
}

/// Whether the ball is being followed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Follow {
    #[default]
    Never,
    Since(f32),
    LostAt(f32),
}

/// How a round is going.
#[derive(Debug, Clone, Default)]
pub struct Round {
    pub number: usize,
    pub circles: [Option<Outcome>; 3],
    pub head: Option<Outcome>,
    pub follow: Follow,
    /// Whether the ball was followed at each of [`MARKS`].
    pub marks: [Option<bool>; 4],
    pub slider: Option<Outcome>,
}

impl Round {
    fn new(number: usize) -> Self {
        Self {
            number,
            ..Self::default()
        }
    }

    /// When the round starts, on the game's clock.
    pub fn start(&self) -> f64 {
        self.number as f64 * f64::from(ROUND)
    }

    /// The object that has to be hit now: only the first one left can be.
    fn next(&self, curve: &Curve) -> Option<(usize, Point, f32)> {
        let circle = self.circles.iter().position(Option::is_none);
        match circle {
            Some(ix) => Some((ix, CIRCLES[ix].0, CIRCLES[ix].1)),
            None => self.head.is_none().then(|| (3, curve.at(0.0), SLIDER)),
        }
    }

    fn judge(&mut self, object: usize, judgement: Judgement, time: f32) {
        let outcome = Some(Outcome { judgement, time });
        match object {
            3 => self.head = outcome,
            circle => self.circles[circle] = outcome,
        }
    }

    /// The slider counts by how much of it was followed.
    fn finish_slider(&mut self) {
        let head = usize::from(self.head.is_some_and(Outcome::is_hit));
        let followed = head + self.marks.iter().filter(|m| **m == Some(true)).count();
        let judgement = match followed {
            5 => Judgement::Hit300,
            3 | 4 => Judgement::Hit100,
            1 | 2 => Judgement::Hit50,
            _ => Judgement::Miss,
        };
        // The end of a combo has its own images if all of it went well.
        let circles = self.circles.iter().flatten().map(|o| o.judgement);
        let all: Vec<_> = circles.chain([judgement]).collect();
        let is_good = |j: &Judgement| matches!(j, Judgement::Hit300 | Judgement::Hit100);
        let judgement = if all.iter().all(|j| *j == Judgement::Hit300) {
            Judgement::Geki
        } else if all.iter().all(is_good) {
            match judgement {
                Judgement::Hit100 => Judgement::Katu100,
                _ => Judgement::Katu300,
            }
        } else {
            judgement
        };
        self.slider = Some(Outcome {
            judgement,
            time: SLIDER_END,
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Hit,
    Tick,
    SlideStart,
    SlideStop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Bot,
    Person,
}

/// A size that grows or shrinks since some moment.
#[derive(Debug, Clone, Copy)]
struct Expansion {
    from: f32,
    to: f32,
    since: f64,
}

pub struct Game {
    pub curve: Curve,
    who: Who,
    /// Runs only while the preview is on screen.
    pub now: f64,
    /// The round before this one, this one and the next.
    pub rounds: VecDeque<Round>,
    pub cursor: Point,
    holding: bool,
    expansion: Expansion,
    sounds: Vec<Sound>,
}

impl Game {
    pub fn new(who: Who) -> Self {
        let curve = Curve::new();
        Self {
            who,
            now: 0.0,
            rounds: VecDeque::from([Round::new(0), Round::new(1)]),
            cursor: curve.at(0.0),
            curve,
            holding: false,
            expansion: Expansion {
                from: 1.0,
                to: 1.0,
                since: 0.0,
            },
            sounds: Vec::new(),
        }
    }

    pub fn who(&self) -> Who {
        self.who
    }

    /// The sounds since the last call.
    pub fn take_sounds(&mut self) -> Vec<Sound> {
        std::mem::take(&mut self.sounds)
    }

    /// Lets time pass. `see` is called at every step, to follow the cursor.
    pub fn advance(&mut self, elapsed: f64, mut see: impl FnMut(&Self)) {
        // After being hidden or stuck, it goes on from where it was.
        let until = self.now + elapsed.clamp(0.0, 100.0);
        while self.now < until {
            self.now = (self.now + STEP).min(until);
            if self.who == Who::Bot {
                self.play_as_bot();
            }
            self.check();
            see(self);
        }
    }

    /// Moves the cursor of a person.
    pub fn aim(&mut self, (x, y): Point) {
        if self.who == Who::Person {
            self.cursor = (x.clamp(0.0, PLAYFIELD.0), y.clamp(0.0, PLAYFIELD.1));
        }
    }

    pub fn press(&mut self) {
        self.holding = true;
        self.expansion = Expansion {
            from: 1.0,
            to: 1.3,
            since: self.now,
        };
        let now = self.now;
        for round in &mut self.rounds {
            let t = (now - round.start()) as f32;
            let Some((object, at, time)) = round.next(&self.curve) else {
                continue;
            };
            // Later objects can't be hit before this one.
            if t > time - TOO_EARLY && distance(self.cursor, at) <= RADIUS {
                let judgement = match (t - time).abs() {
                    off if off <= WINDOW_300 => Judgement::Hit300,
                    off if off <= WINDOW_100 => Judgement::Hit100,
                    off if off <= WINDOW_50 => Judgement::Hit50,
                    _ => Judgement::Miss,
                };
                round.judge(object, judgement, t);
                if judgement != Judgement::Miss {
                    self.sounds.push(Sound::Hit);
                }
            }
            break;
        }
    }

    pub fn release(&mut self) {
        if self.holding {
            self.expansion = Expansion {
                from: self.cursor_size(),
                to: 1.0,
                since: self.now,
            };
        }
        self.holding = false;
    }

    /// The cursor grows when a button is pressed.
    pub fn cursor_size(&self) -> f32 {
        let Expansion { from, to, since } = self.expansion;
        from + (to - from) * ease_out(progress((self.now - since) as f32, 100.0))
    }

    /// What happens by itself as time passes.
    fn check(&mut self) {
        let current = (self.now / f64::from(ROUND)) as usize;
        while self.rounds.back().is_none_or(|r| r.number <= current) {
            let next = self.rounds.back().map_or(current, |r| r.number + 1);
            self.rounds.push_back(Round::new(next));
        }
        while self.rounds.front().is_some_and(|r| r.number + 1 < current) {
            self.rounds.pop_front();
        }

        let (now, cursor, holding) = (self.now, self.cursor, self.holding);
        for round in &mut self.rounds {
            let t = (now - round.start()) as f32;
            while let Some((object, _, time)) = round.next(&self.curve) {
                if t <= time + WINDOW_50 {
                    break;
                }
                round.judge(object, Judgement::Miss, time + WINDOW_50);
            }
            if t < SLIDER || round.slider.is_some() {
                continue;
            }

            let is_following = matches!(round.follow, Follow::Since(_));
            let reach = if is_following { FOLLOW_RADIUS } else { RADIUS };
            let on_ball = holding && distance(cursor, self.curve.ball(t)) <= reach;
            if t < SLIDER_END && on_ball != is_following {
                round.follow = if on_ball {
                    self.sounds.push(Sound::SlideStart);
                    Follow::Since(t)
                } else {
                    self.sounds.push(Sound::SlideStop);
                    Follow::LostAt(t)
                };
            }
            let is_following = matches!(round.follow, Follow::Since(_));
            for (ix, mark) in round.marks.iter_mut().enumerate() {
                if mark.is_none() && t >= MARKS[ix] {
                    *mark = Some(is_following);
                    match ix {
                        0 | 2 if is_following => self.sounds.push(Sound::Tick),
                        1 if is_following => self.sounds.push(Sound::Hit),
                        _ => {}
                    }
                }
            }
            if t >= SLIDER_END {
                if is_following {
                    self.sounds.push(Sound::SlideStop);
                }
                if round.marks[3] == Some(true) {
                    self.sounds.push(Sound::Hit);
                }
                round.finish_slider();
            }
        }
    }

    fn play_as_bot(&mut self) {
        let round = (self.now / f64::from(ROUND)) as usize;
        let t = (self.now - round as f64 * f64::from(ROUND)) as f32;
        self.cursor = bot_cursor(&self.curve, t);
        let tap = |time: f32| (time, time + 70.0);
        let presses = [
            tap(CIRCLES[0].1),
            tap(CIRCLES[1].1 + BOT_LATE),
            tap(CIRCLES[2].1),
            (SLIDER, SLIDER_END + 20.0),
        ];
        let hold = presses.iter().any(|(from, to)| t >= *from && t < *to);
        if hold && !self.holding {
            self.press();
        } else if !hold && self.holding {
            self.release();
        }
    }
}

fn bot_cursor(curve: &Curve, t: f32) -> Point {
    let [(_, first), (second_at, second), (third_at, third)] = CIRCLES;
    let start = curve.at(0.0);
    let travel = |from: Point, to: Point, leave: f32, arrive: f32| {
        between(from, to, ease_out(progress(t - leave, arrive - leave)))
    };
    if t < first {
        travel(start, BOT_MISS, first - PREEMPT, first)
    } else if t < second + BOT_LATE {
        travel(BOT_MISS, second_at, first, second)
    } else if t < third {
        travel(second_at, third_at, second + BOT_LATE, third)
    } else if t < SLIDER {
        travel(third_at, start, third, SLIDER)
    } else {
        curve.ball(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judgements(round: &Round) -> Vec<Option<Judgement>> {
        let circles = round.circles.iter().chain([&round.head, &round.slider]);
        circles.map(|o| o.map(|o| o.judgement)).collect()
    }

    /// Goes to a time of the first round.
    fn go(game: &mut Game, t: f32) {
        while game.now < f64::from(t) {
            let left = f64::from(t) - game.now;
            game.advance(left.min(50.0), |_| {});
        }
    }

    #[test]
    fn the_bot_misses_gets_a_100_a_300_and_follows_the_slider() {
        let mut game = Game::new(Who::Bot);
        for round in 0..3 {
            go(&mut game, ROUND * round as f32 + SLIDER_END + 50.0);
            let played = game.rounds.iter().find(|r| r.number == round).unwrap();
            assert_eq!(
                judgements(played),
                [
                    Some(Judgement::Miss),
                    Some(Judgement::Hit100),
                    Some(Judgement::Hit300),
                    Some(Judgement::Hit300),
                    // Not a geki or katu: there was a miss.
                    Some(Judgement::Hit300),
                ]
            );
            assert_eq!(played.marks, [Some(true); 4]);
            use Sound::{Hit, SlideStart, SlideStop, Tick};
            assert_eq!(
                game.take_sounds(),
                [Hit, Hit, Hit, SlideStart, Tick, Hit, Tick, SlideStop, Hit]
            );
        }
        // And the cursor never jumps.
        let mut last = game.cursor;
        for _ in 0..8000 {
            game.advance(1.0, |_| {});
            assert!(distance(last, game.cursor) < 4.0);
            last = game.cursor;
        }
    }

    #[test]
    fn a_person_is_judged_by_time_and_aim() {
        let mut game = Game::new(Who::Person);
        let [(a, first), (b, second), (c, third)] = CIRCLES;
        // Off target, nothing happens.
        go(&mut game, first);
        game.aim((a.0 + 40.0, a.1));
        game.press();
        game.release();
        assert_eq!(game.rounds[0].circles[0], None);
        // The second circle can't be hit before the first one is over.
        game.aim(b);
        game.press();
        game.release();
        assert_eq!(game.rounds[0].circles[1], None);
        game.aim((a.0 + 30.0, a.1));
        go(&mut game, first + 100.0);
        game.press();
        game.release();
        go(&mut game, second - 60.0);
        game.aim(b);
        game.press();
        game.release();
        // Too early is a miss.
        go(&mut game, third - 200.0);
        game.aim(c);
        game.press();
        game.release();
        assert_eq!(
            judgements(&game.rounds[0])[..3],
            [
                Some(Judgement::Hit50),
                Some(Judgement::Hit100),
                Some(Judgement::Miss)
            ]
        );
    }

    #[test]
    fn leaving_a_slider_costs_what_was_not_followed() {
        let mut game = Game::new(Who::Person);
        go(&mut game, SLIDER);
        let start = game.curve.at(0.0);
        game.aim(start);
        game.press();
        go(&mut game, SLIDER + SPAN * 0.5 + 4.0);
        // The follow circle is wider than the ball.
        assert!(matches!(game.rounds[0].follow, Follow::Since(_)));
        game.aim((0.0, 0.0));
        go(&mut game, SLIDER_END + 10.0);
        let round = &game.rounds[0];
        assert!(matches!(round.follow, Follow::LostAt(_)));
        assert_eq!(
            round.marks,
            [Some(true), Some(false), Some(false), Some(false)]
        );
        assert_eq!(round.slider.unwrap().judgement, Judgement::Hit50);
    }

    #[test]
    fn a_perfect_combo_ends_with_a_geki() {
        let mut game = Game::new(Who::Person);
        for (at, time) in CIRCLES {
            go(&mut game, time);
            game.aim(at);
            game.press();
            game.release();
        }
        go(&mut game, SLIDER);
        game.aim(game.curve.at(0.0));
        game.press();
        for step in 1..=70 {
            go(&mut game, SLIDER + step as f32 * 10.0);
            game.aim(game.curve.ball(SLIDER + step as f32 * 10.0));
        }
        let slider = game.rounds[0].slider.unwrap();
        assert_eq!(slider.judgement, Judgement::Geki);
    }

    #[test]
    fn being_hidden_does_not_skip_time() {
        let mut game = Game::new(Who::Bot);
        game.advance(1_000_000.0, |_| {});
        assert_eq!(game.now, 100.0);
    }
}
