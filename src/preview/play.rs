//! The rules of osu! on a real map: what can be hit, when, and how each hit
//! counts. Played either by the bot (`autoplay`) or by a person, both
//! through the same rules.
//!
//! Every change to the game is an [`Event`] with its time. The game state
//! is only ever changed by applying events, so a recording of the bot's
//! events rebuilds any moment without playing up to it (`seek`).
//!
//! Time moves on a fixed 2 ms grid, plus the exact moments the bot presses
//! and lets go, so the same play comes out whatever the frame rate.

pub mod replay;
pub mod score;

use std::f32::consts::TAU;
use std::ops::Range;
use std::sync::Arc;

use crate::osu::beatmap::{Point, SliderEventKind};

use super::assets::Judgement;
use super::autoplay::{judgement_for_offset, slider_judgement, Plan};
use super::map::{ObjectKind, PlayMap, Slider, Spinner, SPINNER_CENTRE};
use super::motion::{ease_out, progress};
pub use replay::Replay;
pub use score::Score;

pub const PLAYFIELD: Point = (512.0, 384.0);

/// The grid time moves on.
const STEP: f64 = 2.0;
/// The longest a frame can move time: after being hidden or stuck, play
/// goes on from where it was.
pub const LONGEST_FRAME: f64 = 100.0;
/// A press this early already counts, as a miss.
const TOO_EARLY: f64 = 400.0;
/// How far the cursor can be from the ball while it follows it, in radii.
const FOLLOW_REACH: f32 = 2.4;
/// Stable counts spinning up to 477 turns a minute (lazer's
/// `OsuLegacyScoreSimulator`), in radians per ms.
const FASTEST_SPIN: f64 = 477.0 * std::f64::consts::TAU / 60_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Bot,
    Person,
}

/// The outcome of something and when it was decided.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    /// As shown: a combo's last hit can be a geki or katu.
    pub judgement: Judgement,
    pub time: f64,
}

impl Outcome {
    pub fn is_hit(self) -> bool {
        self.judgement != Judgement::Miss
    }
}

/// Whether a slider's ball is being followed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Follow {
    #[default]
    Never,
    Since(f64),
    LostAt(f64),
}

/// How one object is going.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectState {
    /// The object's judgement, once it is over.
    pub outcome: Option<Outcome>,
    /// A slider's head.
    pub head: Option<Outcome>,
    pub follow: Follow,
    /// A slider's ticks, repeats and end (the legacy last tick), in order:
    /// whether each was followed.
    pub parts: Vec<Option<bool>>,
    /// A spinner's turns so far.
    pub spin: f32,
}

impl ObjectState {
    fn reset(&mut self) {
        self.outcome = None;
        self.head = None;
        self.follow = Follow::Never;
        self.parts.fill(None);
        self.spin = 0.0;
    }
}

/// Everything that changes the game, with its time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// A whole object is over. `combo_end` is the geki or katu shown
    /// instead, at the end of a combo that went well.
    Judged {
        object: usize,
        judgement: Judgement,
        time: f64,
        combo_end: Option<Judgement>,
    },
    SliderHead {
        object: usize,
        time: f64,
        judgement: Judgement,
    },
    /// `part` indexes [`ObjectState::parts`].
    SliderTick {
        object: usize,
        part: usize,
        time: f64,
        hit: bool,
    },
    SliderRepeat {
        object: usize,
        part: usize,
        time: f64,
        hit: bool,
    },
    /// The end of a slider, checked 36 ms before it (stable's legacy last
    /// tick). Its sound plays at the end, with `SliderTail`.
    SliderEnd {
        object: usize,
        part: usize,
        time: f64,
        hit: bool,
    },
    /// A slider is over, right before its `Judged`: its last edge sounds
    /// if `hit`, that is if its end was followed.
    SliderTail {
        object: usize,
        time: f64,
        hit: bool,
    },
    FollowStart {
        object: usize,
        time: f64,
    },
    FollowLost {
        object: usize,
        time: f64,
    },
    /// The spinner turned: `rotations` is its total so far.
    SpinnerTurn {
        object: usize,
        time: f64,
        rotations: f32,
    },
    /// A full spin that scores.
    SpinnerSpin {
        object: usize,
        time: f64,
        rotations: f32,
    },
    /// A spin past what the spinner needs.
    SpinnerBonus {
        object: usize,
        time: f64,
    },
    /// `combo` is the combo it broke.
    ComboBreak {
        time: f64,
        combo: u32,
    },
}

impl Event {
    pub fn time(&self) -> f64 {
        match *self {
            Event::Judged { time, .. }
            | Event::SliderHead { time, .. }
            | Event::SliderTick { time, .. }
            | Event::SliderRepeat { time, .. }
            | Event::SliderEnd { time, .. }
            | Event::SliderTail { time, .. }
            | Event::FollowStart { time, .. }
            | Event::FollowLost { time, .. }
            | Event::SpinnerTurn { time, .. }
            | Event::SpinnerSpin { time, .. }
            | Event::SpinnerBonus { time, .. }
            | Event::ComboBreak { time, .. } => time,
        }
    }
}

/// An event and the grid step it happened in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Stamped {
    pub at: f64,
    pub event: Event,
}

/// The 300, 100 or 50 a geki or katu stands for.
pub fn counted(judgement: Judgement) -> Judgement {
    match judgement {
        Judgement::Geki | Judgement::Katu300 => Judgement::Hit300,
        Judgement::Katu100 => Judgement::Hit100,
        other => other,
    }
}

/// A size that grows or shrinks since some moment.
#[derive(Debug, Clone, Copy)]
struct Expansion {
    from: f32,
    to: f32,
    since: f64,
}

/// The spinner being spun: where the cursor pointed round its centre, and
/// when.
#[derive(Debug, Clone, Copy)]
struct LastSpin {
    object: usize,
    time: f64,
    angle: f32,
}

pub struct Play {
    pub map: Arc<PlayMap>,
    who: Who,
    bot: Option<Arc<Plan>>,
    /// Runs only while the preview is on screen.
    pub now: f64,
    pub cursor: Point,
    pub score: Score,
    /// One per object of the map.
    pub states: Vec<ObjectState>,
    events: Vec<Stamped>,
    /// The rules have looked at everything up to here, a point of the grid.
    checked: f64,
    holding: bool,
    expansion: Expansion,
    /// Every object before this one is over.
    first_open: usize,
    last_spin: Option<LastSpin>,
}

impl Play {
    /// A person plays, or the bot with a plan made for the map.
    #[cfg(test)]
    pub fn new(map: Arc<PlayMap>, who: Who) -> Self {
        match who {
            Who::Bot => {
                let plan = Arc::new(Plan::new(&map, &Default::default()));
                Self::with_plan(map, plan)
            }
            Who::Person => Self::blank(map, Who::Person, None),
        }
    }

    /// The bot plays `plan`.
    pub fn with_plan(map: Arc<PlayMap>, plan: Arc<Plan>) -> Self {
        Self::blank(map, Who::Bot, Some(plan))
    }

    fn blank(map: Arc<PlayMap>, who: Who, bot: Option<Arc<Plan>>) -> Self {
        let states = map
            .objects
            .iter()
            .map(|object| ObjectState {
                parts: match &object.kind {
                    ObjectKind::Slider(slider) => vec![None; part_count(slider)],
                    _ => Vec::new(),
                },
                ..ObjectState::default()
            })
            .collect();
        let start = map.start;
        let cursor = bot
            .as_ref()
            .map_or(SPINNER_CENTRE, |plan| plan.cursor_at(start));
        Self {
            who,
            bot,
            now: start,
            cursor,
            score: Score::new(start),
            states,
            events: Vec::new(),
            checked: grid_at_or_before(start),
            holding: false,
            expansion: Expansion {
                from: 1.0,
                to: 1.0,
                since: start,
            },
            first_open: 0,
            last_spin: None,
            map,
        }
    }

    pub fn who(&self) -> Who {
        self.who
    }

    /// The bot's plan, if the bot plays.
    pub fn plan(&self) -> Option<&Arc<Plan>> {
        self.bot.as_ref()
    }

    /// The objects to draw now.
    pub fn objects_in_view(&self) -> Range<usize> {
        self.map.visible(self.now)
    }

    /// The events since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.drain(..).map(|stamped| stamped.event).collect()
    }

    pub(crate) fn take_stamped_events(&mut self) -> Vec<Stamped> {
        std::mem::take(&mut self.events)
    }

    /// Lets time pass. `see` is called at every step, to follow the cursor.
    pub fn advance(&mut self, elapsed: f64, mut see: impl FnMut(&Self)) {
        let until = self.now + elapsed.clamp(0.0, LONGEST_FRAME);
        loop {
            let next = grid_after(self.checked);
            if next > until {
                break;
            }
            self.step_to(next);
            see(self);
        }
        self.now = until;
        if let Some(plan) = &self.bot {
            self.cursor = plan.cursor_at(until);
        }
    }

    /// A person takes over from here, with the button up: what the bot did
    /// so far stays.
    pub fn hand_to_person(&mut self) {
        self.release_at(self.now);
        self.who = Who::Person;
        self.bot = None;
    }

    /// Moves the cursor of a person.
    pub fn aim(&mut self, (x, y): Point) {
        if self.who == Who::Person {
            self.cursor = (x.clamp(0.0, PLAYFIELD.0), y.clamp(0.0, PLAYFIELD.1));
        }
    }

    /// A person presses a button.
    pub fn press(&mut self) {
        if self.who == Who::Person {
            self.press_at(self.now);
        }
    }

    pub fn release(&mut self) {
        if self.who == Who::Person {
            self.release_at(self.now);
        }
    }

    /// The cursor grows when a button is pressed.
    pub fn cursor_size(&self) -> f32 {
        let Expansion { from, to, since } = self.expansion;
        from + (to - from) * ease_out(progress((self.now - since) as f32, 100.0))
    }

    /// Rebuilds the game at `t` from the bot's recorded play, as if it had
    /// been played up to there.
    pub fn seek(&mut self, t: f64, replay: &Replay) {
        let grid = grid_at_or_before(t);
        let plan = Arc::clone(replay.plan());
        self.who = Who::Bot;
        self.score = Score::new(self.map.start);
        for state in &mut self.states {
            state.reset();
        }
        self.events.clear();
        for event in replay.events_until(grid) {
            self.apply(event);
        }
        self.score.drain_to(grid, &self.map);
        self.checked = grid.max(grid_at_or_before(self.map.start));
        self.first_open = 0;
        self.skip_closed();
        self.holding = plan.is_pressed(grid);
        let size = if self.holding { 1.3 } else { 1.0 };
        self.expansion = Expansion {
            from: size,
            to: size,
            since: t,
        };
        self.last_spin = self.spinner_open_at(grid).map(|object| LastSpin {
            object,
            time: grid,
            angle: angle_round_spinner(plan.cursor_at(grid)),
        });
        self.now = t;
        self.cursor = plan.cursor_at(t);
        self.bot = Some(plan);
    }

    /// The spinner still being played at `t`, if any.
    fn spinner_open_at(&self, t: f64) -> Option<usize> {
        let objects = &self.map.objects;
        (self.first_open..objects.len())
            .take_while(|ix| objects[*ix].start <= t)
            .find(|ix| objects[*ix].is_spinner() && self.states[*ix].outcome.is_none())
    }

    /// One step of the grid: the bot's presses in it at their own times,
    /// then the step's end.
    fn step_to(&mut self, grid: f64) {
        if let Some(plan) = self.bot.clone() {
            for change in plan.changes_between(self.checked, grid) {
                let time = change.time;
                self.now = time;
                self.look_at(time);
                if change.down {
                    self.press_at(time);
                } else if !plan.is_pressed(time) {
                    // Only once both keys are up.
                    self.release_at(time);
                }
            }
        }
        self.now = grid;
        self.look_at(grid);
        self.score.drain_to(grid, &self.map);
        self.checked = grid;
    }

    /// What happens by itself up to `t`.
    fn look_at(&mut self, t: f64) {
        if let Some(plan) = &self.bot {
            self.cursor = plan.cursor_at(t);
        }
        let map = Arc::clone(&self.map);
        let mut ix = self.first_open;
        while ix < map.objects.len() && map.objects[ix].start <= t {
            if self.states[ix].outcome.is_none() {
                match &map.objects[ix].kind {
                    ObjectKind::Circle => self.check_circle(ix, t),
                    ObjectKind::Slider(slider) => self.check_slider(ix, slider, t),
                    ObjectKind::Spinner(spinner) => self.check_spinner(ix, spinner, t),
                }
            }
            ix += 1;
        }
        self.skip_closed();
    }

    fn skip_closed(&mut self) {
        while self
            .states
            .get(self.first_open)
            .is_some_and(|state| state.outcome.is_some())
        {
            self.first_open += 1;
        }
    }

    fn check_circle(&mut self, ix: usize, t: f64) {
        let deadline = self.map.objects[ix].start + self.map.rules.window_50;
        if t > deadline {
            self.judge(ix, Judgement::Miss, deadline);
        }
    }

    fn check_slider(&mut self, ix: usize, slider: &Slider, t: f64) {
        let start = self.map.objects[ix].start;
        let end = self.map.objects[ix].end;
        let deadline = start + self.map.rules.window_50;
        if self.states[ix].head.is_none() && t > deadline {
            self.emit(Event::SliderHead {
                object: ix,
                time: deadline,
                judgement: Judgement::Miss,
            });
            self.break_combo(deadline);
        }
        self.check_slider_parts(ix, slider, t);
        // A slider shorter than its hit window stays open until its head
        // is hit or missed.
        let head_open = self.states[ix].head.is_none();
        if t < end || head_open {
            self.update_follow(ix, slider, t);
            return;
        }
        let end_hit =
            end_part(slider).is_some_and(|part| self.states[ix].parts[part] == Some(true));
        self.emit(Event::SliderTail {
            object: ix,
            time: end,
            hit: end_hit,
        });
        let state = &self.states[ix];
        let head = usize::from(state.head.is_some_and(Outcome::is_hit));
        let parts = state.parts.iter().filter(|p| **p == Some(true)).count();
        let judgement = slider_judgement(head + parts, 1 + state.parts.len());
        self.judge(ix, judgement, end);
    }

    /// The ticks, repeats and end due by `t`, judged by the follow so far.
    fn check_slider_parts(&mut self, ix: usize, slider: &Slider, t: f64) {
        let Some(first_left) = self.states[ix].parts.iter().position(Option::is_none) else {
            return;
        };
        let following = matches!(self.states[ix].follow, Follow::Since(_));
        for (part, event) in slider.events[1..].iter().enumerate().skip(first_left) {
            if event.kind == SliderEventKind::Tail || event.time > t {
                break;
            }
            let (object, time, hit) = (ix, event.time, following);
            let event = match event.kind {
                SliderEventKind::Tick => Event::SliderTick {
                    object,
                    part,
                    time,
                    hit,
                },
                SliderEventKind::Repeat => Event::SliderRepeat {
                    object,
                    part,
                    time,
                    hit,
                },
                _ => Event::SliderEnd {
                    object,
                    part,
                    time,
                    hit,
                },
            };
            let breaks_combo = !hit && !matches!(event, Event::SliderEnd { .. });
            self.emit(event);
            // Missing the end costs the 300 but not the combo.
            if breaks_combo {
                self.break_combo(time);
            }
        }
    }

    fn update_follow(&mut self, ix: usize, slider: &Slider, t: f64) {
        let start = self.map.objects[ix].start;
        let following = matches!(self.states[ix].follow, Follow::Since(_));
        let reach = if following {
            self.map.rules.radius * FOLLOW_REACH
        } else {
            self.map.rules.radius
        };
        let on_ball = self.holding && distance(self.cursor, slider.ball_at(start, t)) <= reach;
        if on_ball && !following {
            self.emit(Event::FollowStart {
                object: ix,
                time: t,
            });
        } else if !on_ball && following {
            self.emit(Event::FollowLost {
                object: ix,
                time: t,
            });
        }
    }

    fn check_spinner(&mut self, ix: usize, spinner: &Spinner, t: f64) {
        let until = t.min(self.map.objects[ix].end);
        let angle = angle_round_spinner(self.cursor);
        let last = self.last_spin.filter(|last| last.object == ix);
        // A mouse reports less often than the grid steps, so while the
        // button is held the turn allowed grows from when the cursor last
        // moved round, not from the last step.
        let moved_round = last.is_none_or(|last| last.angle != angle);
        if moved_round || !self.holding {
            if let Some(last) = last.filter(|_| self.holding) {
                self.turn_spinner(ix, spinner, last, angle, until);
            }
            self.last_spin = Some(LastSpin {
                object: ix,
                time: until,
                angle,
            });
        }
        self.judge_spinner_if_over(ix, spinner, t);
    }

    /// Turns the spinner as far as the cursor went round since `last`, at
    /// most as fast as stable counts.
    fn turn_spinner(&mut self, ix: usize, spinner: &Spinner, last: LastSpin, angle: f32, t: f64) {
        let turned = angle_between(last.angle, angle).abs();
        let most = (FASTEST_SPIN * (t - last.time).max(0.0)) as f32;
        let turned = turned.min(most);
        if turned > 0.0 {
            self.add_turn(ix, spinner, turned / TAU, t);
        }
    }

    fn judge_spinner_if_over(&mut self, ix: usize, spinner: &Spinner, t: f64) {
        let end = self.map.objects[ix].end;
        if t >= end {
            let judgement = spinner_judgement(self.states[ix].spin, spinner);
            self.judge(ix, judgement, end);
        }
    }

    /// Adds `turns` to a spinner, with the spins and bonuses they complete
    /// (`OsuLegacyScoreSimulator`: a spin every full turn from the second
    /// half turn, bonuses past the requirement).
    fn add_turn(&mut self, ix: usize, spinner: &Spinner, turns: f32, time: f64) {
        let before = self.states[ix].spin;
        let rotations = before + turns;
        self.emit(Event::SpinnerTurn {
            object: ix,
            time,
            rotations,
        });
        let bonus_after = spinner.bonus_after();
        let halves_before = (before * 2.0) as u32;
        let halves_now = (rotations * 2.0) as u32;
        for half in halves_before + 1..=halves_now {
            if half > bonus_after && (half - bonus_after) % 2 == 0 {
                self.emit(Event::SpinnerBonus { object: ix, time });
            } else if half % 2 == 0 {
                self.emit(Event::SpinnerSpin {
                    object: ix,
                    time,
                    rotations: half as f32 / 2.0,
                });
            }
        }
    }

    fn press_at(&mut self, t: f64) {
        self.holding = true;
        self.expansion = Expansion {
            from: self.cursor_size(),
            to: 1.3,
            since: t,
        };
        // Only the first object left can be hit (notelock).
        let Some(ix) = self.first_hittable() else {
            return;
        };
        let object = &self.map.objects[ix];
        if t <= object.start - TOO_EARLY
            || distance(self.cursor, object.pos) > self.map.rules.radius
        {
            return;
        }
        let judgement = judgement_for_offset((t - object.start).abs(), &self.map.rules);
        if matches!(object.kind, ObjectKind::Slider(_)) {
            self.emit(Event::SliderHead {
                object: ix,
                time: t,
                judgement,
            });
            if judgement == Judgement::Miss {
                self.break_combo(t);
            }
        } else {
            self.judge(ix, judgement, t);
        }
    }

    fn release_at(&mut self, t: f64) {
        if self.holding {
            self.expansion = Expansion {
                from: self.cursor_size(),
                to: 1.0,
                since: t,
            };
        }
        self.holding = false;
    }

    /// The first circle or slider head not hit yet.
    fn first_hittable(&self) -> Option<usize> {
        let objects = &self.map.objects;
        (self.first_open..objects.len()).find(|ix| {
            let state = &self.states[*ix];
            match objects[*ix].kind {
                ObjectKind::Circle => state.outcome.is_none(),
                ObjectKind::Slider(_) => state.outcome.is_none() && state.head.is_none(),
                ObjectKind::Spinner(_) => false,
            }
        })
    }

    /// Judges a whole object, with a geki or katu at the end of a combo
    /// that went well.
    fn judge(&mut self, ix: usize, judgement: Judgement, time: f64) {
        let combo_end = if self.map.objects[ix].last_in_combo {
            self.combo_end(ix, judgement)
        } else {
            None
        };
        self.emit(Event::Judged {
            object: ix,
            judgement,
            time,
            combo_end,
        });
        if judgement == Judgement::Miss {
            self.break_combo(time);
        }
    }

    /// Geki if the whole combo was 300s, katu if it had 100s but nothing
    /// worse.
    fn combo_end(&self, ix: usize, judgement: Judgement) -> Option<Judgement> {
        let combo = self.map.objects[ix].combo;
        let earlier = (0..ix)
            .rev()
            .take_while(|k| self.map.objects[*k].combo == combo)
            .filter_map(|k| self.states[k].outcome)
            .map(|outcome| counted(outcome.judgement));
        let mut is_all_300 = true;
        let mut is_all_good = true;
        for each in earlier.chain([judgement]) {
            is_all_300 &= each == Judgement::Hit300;
            is_all_good &= matches!(each, Judgement::Hit300 | Judgement::Hit100);
        }
        if is_all_300 {
            Some(Judgement::Geki)
        } else if !is_all_good {
            None
        } else if judgement == Judgement::Hit100 {
            Some(Judgement::Katu100)
        } else {
            Some(Judgement::Katu300)
        }
    }

    fn break_combo(&mut self, time: f64) {
        let combo = self.score.combo;
        if combo > 0 {
            self.emit(Event::ComboBreak { time, combo });
        }
    }

    /// Applies an event now and keeps it for `take_events`.
    fn emit(&mut self, event: Event) {
        self.apply(event);
        self.events.push(Stamped {
            at: grid_after(self.checked),
            event,
        });
    }

    /// The only place the game's state changes.
    fn apply(&mut self, event: Event) {
        self.score.apply(&event, &self.map);
        match event {
            Event::Judged {
                object,
                judgement,
                time,
                combo_end,
            } => {
                let judgement = combo_end.unwrap_or(judgement);
                self.states[object].outcome = Some(Outcome { judgement, time });
            }
            Event::SliderHead {
                object,
                time,
                judgement,
            } => self.states[object].head = Some(Outcome { judgement, time }),
            Event::SliderTick {
                object, part, hit, ..
            }
            | Event::SliderRepeat {
                object, part, hit, ..
            }
            | Event::SliderEnd {
                object, part, hit, ..
            } => self.states[object].parts[part] = Some(hit),
            Event::FollowStart { object, time } => self.states[object].follow = Follow::Since(time),
            Event::FollowLost { object, time } => self.states[object].follow = Follow::LostAt(time),
            Event::SpinnerTurn {
                object, rotations, ..
            } => self.states[object].spin = rotations,
            Event::SliderTail { .. }
            | Event::SpinnerSpin { .. }
            | Event::SpinnerBonus { .. }
            | Event::ComboBreak { .. } => {}
        }
    }
}

/// Where a slider's end (the legacy last tick) is among its parts. Not
/// always the last: a tick can come after it.
fn end_part(slider: &Slider) -> Option<usize> {
    slider.events[1..]
        .iter()
        .position(|event| event.kind == SliderEventKind::LegacyLastTick)
}

/// A slider's ticks, repeats and end: its events but the head and tail.
fn part_count(slider: &Slider) -> usize {
    slider.events.len().saturating_sub(2)
}

/// Stable-like: all the half turns needed is a 300, then by how close it
/// came (lazer's `DrawableSpinner`).
fn spinner_judgement(turns: f32, spinner: &Spinner) -> Judgement {
    let needed = spinner.half_spins_required;
    if needed == 0 {
        return Judgement::Hit300;
    }
    let done = (turns * 2.0) as u32;
    let share = f64::from(done) / f64::from(needed);
    if share >= 1.0 {
        Judgement::Hit300
    } else if share > 0.9 {
        Judgement::Hit100
    } else if share > 0.75 {
        Judgement::Hit50
    } else {
        Judgement::Miss
    }
}

fn grid_at_or_before(t: f64) -> f64 {
    (t / STEP).floor() * STEP
}

fn grid_after(t: f64) -> f64 {
    ((t / STEP).floor() + 1.0) * STEP
}

fn angle_round_spinner(point: Point) -> f32 {
    (point.1 - SPINNER_CENTRE.1).atan2(point.0 - SPINNER_CENTRE.0)
}

/// The signed turn from `from` to `to`, the short way round.
fn angle_between(from: f32, to: f32) -> f32 {
    let turn = (to - from).rem_euclid(TAU);
    if turn > std::f32::consts::PI {
        turn - TAU
    } else {
        turn
    }
}

fn distance(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

#[cfg(test)]
mod tests;
