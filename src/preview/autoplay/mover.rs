//! The bot's cursor path. From each object to the next it waits, then glides
//! there, easing in and out; it follows a slider's ball and circles the
//! spinner's centre.
//!
//! The whole path is built once, so the place at any time is a binary search
//! away and seeking costs nothing.

use std::f32::consts::TAU;

use crate::osu::beatmap::Point;
use crate::preview::map::{Ball, SPINNER_CENTRE};
use crate::preview::motion::between;

/// On a long gap the cursor waits, then glides in this long at most.
const LONGEST_GLIDE: f64 = 400.0;
/// The spinner is circled this far from its centre…
const SPIN_RADIUS: f32 = 50.0;
/// …at this speed (400 turns a minute, in radians per ms)…
const SPIN_SPEED: f64 = 400.0 * std::f64::consts::TAU / 60_000.0;
/// …reached after this long.
const SPIN_SPEED_UP: f64 = 250.0;

/// Somewhere the cursor has to be, and how it gets through it.
#[derive(Debug, Clone)]
pub struct Waypoint {
    /// When the cursor gets there.
    pub arrive: f64,
    /// When it leaves: after a slider or a spinner, else `arrive`.
    pub leave: f64,
    pub kind: WaypointKind,
}

#[derive(Debug, Clone)]
pub enum WaypointKind {
    /// A circle, a slider head it misses, or where it stops short.
    Spot(Point),
    Slider(Ball),
    Spinner,
}

/// The spinner circled from an angle, speeding up evenly at first.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spin {
    start: f64,
    end: f64,
    /// Where on the circle it starts, in radians.
    from_angle: f32,
}

impl Spin {
    fn angle_at(&self, t: f64) -> f32 {
        let elapsed = (t.min(self.end) - self.start).max(0.0);
        let speed_up = SPIN_SPEED_UP.min((self.end - self.start) / 2.0).max(1.0);
        let swept = if elapsed < speed_up {
            SPIN_SPEED * elapsed * elapsed / (2.0 * speed_up)
        } else {
            SPIN_SPEED * (elapsed - speed_up / 2.0)
        };
        self.from_angle + swept as f32
    }

    fn at(&self, t: f64) -> Point {
        on_circle(self.angle_at(t))
    }
}

/// One stretch of the path, from its start time to the next one's.
#[derive(Debug, Clone)]
enum Segment {
    Still(Point),
    Glide {
        from: Point,
        to: Point,
        start: f64,
        end: f64,
    },
    Follow(Ball),
    Circle(Spin),
}

impl Segment {
    fn at(&self, t: f64) -> Point {
        match self {
            Segment::Still(point) => *point,
            Segment::Glide {
                from,
                to,
                start,
                end,
            } => {
                let done = ((t - start) / (end - start)).clamp(0.0, 1.0) as f32;
                between(*from, *to, ease_in_out(done))
            }
            Segment::Follow(ball) => ball.at(t),
            Segment::Circle(spin) => spin.at(t),
        }
    }
}

/// The cursor's whole path.
#[derive(Debug, Clone, Default)]
pub struct CursorPath {
    /// Sorted by start time.
    segments: Vec<(f64, Segment)>,
}

impl CursorPath {
    /// Goes through `waypoints`, which are in order, starting from the
    /// middle of the playfield.
    pub fn new(waypoints: &[Waypoint]) -> Self {
        let mut path = Self::default();
        let mut here = SPINNER_CENTRE;
        let mut free_from = f64::NEG_INFINITY;
        for (ix, waypoint) in waypoints.iter().enumerate() {
            let arrival = arrival_point(waypoint, here);
            path.glide(here, arrival, free_from, waypoint.arrive);
            // A next object that starts first cuts the stay short.
            let next_arrive = waypoints.get(ix + 1).map_or(f64::INFINITY, |w| w.arrive);
            let leave = waypoint.leave.min(next_arrive).max(waypoint.arrive);
            let stay = stay_at(waypoint, arrival);
            here = stay.at(leave);
            path.segments.push((waypoint.arrive, stay));
            free_from = leave;
        }
        path
    }

    /// Where the cursor is at `t`.
    pub fn at(&self, t: f64) -> Point {
        let count = self.segments.partition_point(|(start, _)| *start <= t);
        match count.checked_sub(1) {
            Some(last) => self.segments[last].1.at(t),
            None => SPINNER_CENTRE,
        }
    }

    /// From `from` to `to`, arriving at `arrive`: as late as it can start,
    /// but not before `free_from`.
    fn glide(&mut self, from: Point, to: Point, free_from: f64, arrive: f64) {
        let start = free_from.max(arrive - LONGEST_GLIDE);
        if start < arrive {
            let glide = Segment::Glide {
                from,
                to,
                start,
                end: arrive,
            };
            self.segments.push((start, glide));
        }
    }
}

/// Where the cursor first touches the waypoint, coming from `here`.
fn arrival_point(waypoint: &Waypoint, here: Point) -> Point {
    match &waypoint.kind {
        WaypointKind::Spot(at) => *at,
        WaypointKind::Slider(ball) => ball.at(waypoint.arrive),
        WaypointKind::Spinner => on_circle(angle_from_centre(here)),
    }
}

/// What the cursor does while at the waypoint.
fn stay_at(waypoint: &Waypoint, arrival: Point) -> Segment {
    match &waypoint.kind {
        WaypointKind::Spot(at) => Segment::Still(*at),
        WaypointKind::Slider(ball) => Segment::Follow(ball.clone()),
        WaypointKind::Spinner => Segment::Circle(Spin {
            start: waypoint.arrive,
            end: waypoint.leave,
            from_angle: angle_from_centre(arrival),
        }),
    }
}

/// Slow at both ends, fastest halfway: 3t² - 2t³.
fn ease_in_out(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn angle_from_centre(point: Point) -> f32 {
    let (dx, dy) = (point.0 - SPINNER_CENTRE.0, point.1 - SPINNER_CENTRE.1);
    if dx == 0.0 && dy == 0.0 {
        return 0.0;
    }
    dy.atan2(dx).rem_euclid(TAU)
}

fn on_circle(angle: f32) -> Point {
    (
        SPINNER_CENTRE.0 + SPIN_RADIUS * angle.cos(),
        SPINNER_CENTRE.1 + SPIN_RADIUS * angle.sin(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(time: f64, at: Point) -> Waypoint {
        Waypoint {
            arrive: time,
            leave: time,
            kind: WaypointKind::Spot(at),
        }
    }

    fn distance(a: Point, b: Point) -> f32 {
        (a.0 - b.0).hypot(a.1 - b.1)
    }

    #[test]
    fn the_path_goes_through_every_spot_on_time() {
        let spots = [
            spot(1000.0, (100.0, 100.0)),
            spot(1300.0, (300.0, 120.0)),
            spot(1500.0, (200.0, 300.0)),
        ];
        let path = CursorPath::new(&spots);
        for waypoint in &spots {
            let WaypointKind::Spot(at) = waypoint.kind else {
                unreachable!()
            };
            assert!(distance(path.at(waypoint.arrive), at) < 0.01);
        }
    }

    #[test]
    fn a_long_gap_waits_then_glides() {
        let path = CursorPath::new(&[spot(1000.0, (100.0, 100.0)), spot(3000.0, (400.0, 100.0))]);
        assert_eq!(path.at(2000.0), (100.0, 100.0));
        let halfway = path.at(3000.0 - LONGEST_GLIDE / 2.0);
        assert!((halfway.0 - 250.0).abs() < 0.01, "{halfway:?}");
    }

    #[test]
    fn a_spinner_is_circled_faster_and_faster() {
        let spinner = Waypoint {
            arrive: 1000.0,
            leave: 3000.0,
            kind: WaypointKind::Spinner,
        };
        let path = CursorPath::new(&[spot(500.0, (400.0, 192.0)), spinner]);
        let turned = |from: f64, to: f64| {
            let (a, b) = (path.at(from), path.at(to));
            let angle = |p: Point| (p.1 - SPINNER_CENTRE.1).atan2(p.0 - SPINNER_CENTRE.0);
            (angle(b) - angle(a)).rem_euclid(TAU)
        };
        assert!((distance(path.at(1500.0), SPINNER_CENTRE) - SPIN_RADIUS).abs() < 0.01);
        assert!(turned(1000.0, 1010.0) < turned(2000.0, 2010.0));
    }
}
