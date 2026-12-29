//! The bot's cursor path: a curve from each object to the next that keeps
//! going the way it went, so it looks like a hand and not a snap.
//!
//! The curve is danser-go's momentum mover (`app/dance/movers/momentum.go`,
//! with its default settings from `app/settings/dance.go`): a cubic bezier
//! whose first handle carries on the last movement and whose second one
//! points the way the cursor should leave the target. danser's duration
//! multiplier is left out: it makes big loops on long gaps, which no person
//! does.
//!
//! The whole path is built once, so the place at any time is a binary search
//! away and seeking costs nothing.

use std::f32::consts::{PI, TAU};

use crate::osu::beatmap::Point;
use crate::preview::map::{Ball, SPINNER_CENTRE};

/// The momentum mover's defaults (`InitMomentum`).
const DISTANCE_MULT: f32 = 0.6;
const DISTANCE_MULT_OUT: f32 = 0.45;
const STREAM_MULT: f32 = 0.7;
const RESTRICT_AREA: f32 = 40.0 * PI / 180.0;
const RESTRICT_ANGLE: f32 = 90.0 * PI / 180.0;
/// Squared distances between notes that make a stream: 5 to 100 px.
const STREAM_DISTANCE_SQ: (f32, f32) = (25.0, 10_000.0);
/// Two notes this close are on the same spot (danser compares stacked
/// positions exactly; a hair of slack keeps float noise out).
const SAME_SPOT: f32 = 0.01;

/// On a long gap the cursor waits, then moves in this long at most.
const LONGEST_MOVE: f64 = 450.0;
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

/// A spinner circled from an angle.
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
        // Speeding up evenly, then steady.
        let swept = if elapsed < speed_up {
            SPIN_SPEED * elapsed * elapsed / (2.0 * speed_up)
        } else {
            SPIN_SPEED * (elapsed - speed_up / 2.0)
        };
        self.from_angle + swept as f32
    }

    fn at(&self, t: f64) -> Point {
        on_circle(SPINNER_CENTRE, self.angle_at(t), SPIN_RADIUS)
    }
}

/// One stretch of the path, from its start time to the next one's.
#[derive(Debug, Clone)]
enum Segment {
    Still(Point),
    Curve {
        points: [Point; 4],
        start: f64,
        end: f64,
    },
    Follow(Ball),
    Spin(Spin),
}

impl Segment {
    fn at(&self, t: f64) -> Point {
        match self {
            Segment::Still(point) => *point,
            Segment::Curve { points, start, end } => {
                let along = if end > start {
                    ((t - start) / (end - start)).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                };
                bezier(points, along)
            }
            Segment::Follow(ball) => ball.at(t),
            Segment::Spin(spin) => spin.at(t),
        }
    }
}

/// Where a waypoint is, and the angles its curves meet it at.
#[derive(Debug, Clone, Copy)]
struct Placed {
    arrive: f64,
    leave: f64,
    at: Point,
    leave_at: Point,
    /// Sliders and spinners: the angle pointing back against the way the
    /// cursor goes in (danser's `GetStartAngle`).
    start_angle: Option<f32>,
    /// The way the cursor goes out (`GetEndAngle`).
    end_angle: Option<f32>,
    is_circle: bool,
}

/// The cursor's whole path.
#[derive(Debug, Clone, Default)]
pub struct CursorPath {
    /// Sorted by start time.
    segments: Vec<(f64, Segment)>,
    /// Before anything: the middle of the playfield.
    rest: Point,
}

impl CursorPath {
    /// The path through `waypoints`, in time order. It starts in the
    /// middle of the playfield and sets off for the first one `lead` ms
    /// before it.
    pub fn new(waypoints: &[Waypoint], lead: f64) -> Self {
        let mut path = Self {
            segments: Vec::with_capacity(waypoints.len() * 3),
            rest: SPINNER_CENTRE,
        };
        let placed = place(waypoints);
        let Some(first) = placed.first() else {
            return path;
        };
        let start = Placed {
            arrive: first.arrive - lead,
            leave: first.arrive - lead,
            at: SPINNER_CENTRE,
            leave_at: SPINNER_CENTRE,
            start_angle: None,
            end_angle: None,
            is_circle: true,
        };
        let mut momentum = Momentum::default();
        let mut from = start;
        for (ix, waypoint) in waypoints.iter().enumerate() {
            let to = placed[ix];
            let points = momentum.curve(from, &placed[ix..]);
            path.add_travel(from, to, points);
            path.add_stay(waypoint, to);
            from = to;
        }
        path.segments
            .push((from.leave, Segment::Still(from.leave_at)));
        path
    }

    /// Where the cursor is at `t`.
    pub fn at(&self, t: f64) -> Point {
        let count = self.segments.partition_point(|(start, _)| *start <= t);
        match count {
            0 => self.rest,
            n => self.segments[n - 1].1.at(t),
        }
    }

    /// From `from` to `to`, waiting first if there is time to spare.
    fn add_travel(&mut self, from: Placed, to: Placed, points: [Point; 4]) {
        let depart = from.leave.max(to.arrive - LONGEST_MOVE);
        if depart > from.leave {
            self.segments
                .push((from.leave, Segment::Still(from.leave_at)));
        }
        self.segments.push((
            depart,
            Segment::Curve {
                points,
                start: depart,
                end: to.arrive,
            },
        ));
    }

    /// Through a slider or a spinner.
    fn add_stay(&mut self, waypoint: &Waypoint, placed: Placed) {
        match &waypoint.kind {
            WaypointKind::Spot(_) if placed.leave > placed.arrive => {
                self.segments
                    .push((placed.arrive, Segment::Still(placed.at)));
            }
            WaypointKind::Spot(_) => {}
            WaypointKind::Slider(ball) => {
                self.segments
                    .push((placed.arrive, Segment::Follow(ball.clone())));
            }
            WaypointKind::Spinner => {
                let spin = spin_of(waypoint, placed.at);
                self.segments.push((placed.arrive, Segment::Spin(spin)));
            }
        }
    }
}

fn spin_of(waypoint: &Waypoint, entry: Point) -> Spin {
    Spin {
        start: waypoint.arrive,
        end: waypoint.leave,
        from_angle: angle_from(SPINNER_CENTRE, entry),
    }
}

/// Positions and angles of every waypoint. A spinner is entered from the
/// side the cursor comes from.
fn place(waypoints: &[Waypoint]) -> Vec<Placed> {
    let mut placed: Vec<Placed> = Vec::with_capacity(waypoints.len());
    for waypoint in waypoints {
        let came_from = placed.last().map_or(SPINNER_CENTRE, |p| p.leave_at);
        let mut spot = Placed {
            arrive: waypoint.arrive,
            leave: waypoint.leave,
            at: (0.0, 0.0),
            leave_at: (0.0, 0.0),
            start_angle: None,
            end_angle: None,
            is_circle: false,
        };
        match &waypoint.kind {
            WaypointKind::Spot(at) => {
                spot.at = *at;
                spot.leave_at = *at;
                spot.is_circle = true;
            }
            WaypointKind::Slider(ball) => {
                spot.at = ball.at(waypoint.arrive);
                spot.leave_at = ball.at(waypoint.leave);
                spot.start_angle = Some(angle_rv(spot.at, ball.at(waypoint.arrive + 10.0)));
                spot.end_angle = Some(angle_rv(spot.leave_at, ball.at(waypoint.leave - 10.0)));
            }
            WaypointKind::Spinner => {
                let mut entry_angle = angle_from(SPINNER_CENTRE, came_from);
                if came_from == SPINNER_CENTRE {
                    entry_angle = 0.0;
                }
                let spin = Spin {
                    start: waypoint.arrive,
                    end: waypoint.leave,
                    from_angle: entry_angle,
                };
                spot.at = spin.at(spin.start);
                spot.leave_at = spin.at(spin.end);
                // Going round with the angle growing, the way in is a
                // quarter turn behind, the way out a quarter turn ahead.
                spot.start_angle = Some(entry_angle - PI / 2.0);
                spot.end_angle = Some(spin.angle_at(spin.end) + PI / 2.0);
            }
        }
        placed.push(spot);
    }
    placed
}

/// What the momentum mover remembers between curves.
#[derive(Debug, Default)]
struct Momentum {
    /// The second handle of the last curve.
    last: Option<Point>,
    was_stream: bool,
}

impl Momentum {
    /// The curve from `from` to `ahead[0]`, looking at what comes after
    /// (`MomentumMover.SetObjects`).
    fn curve(&mut self, from: Placed, ahead: &[Placed]) -> [Point; 4] {
        let to = ahead[0];
        let start = from.leave_at;
        let end = to.at;
        let distance = dist(start, end);
        let (mut a2, from_long) = self.leaving_angle(start, ahead);

        let next = ahead.get(1);
        let has_next_circle = next.is_some_and(|n| n.is_circle);
        let (sq1, sq2) = match next {
            Some(next) => (dist_sq(start, end), dist_sq(end, next.at)),
            None => (0.0, 0.0),
        };
        let is_stream_distance =
            |sq: f32| (STREAM_DISTANCE_SQ.0..=STREAM_DISTANCE_SQ.1).contains(&sq);
        let stream = has_next_circle
            && !from_long
            && ((is_stream_distance(sq1) && self.was_stream) || is_stream_distance(sq2));
        self.was_stream = stream;

        let a1 = match (from.end_angle, self.last) {
            (Some(angle), _) => angle,
            (None, Some(last)) => angle_rv(start, last),
            (None, None) => a2 + PI,
        };

        let mut mult = DISTANCE_MULT_OUT;
        let turn = a2 - angle_rv(end, start);
        if stream && normalize(turn) < normalize(TAU - RESTRICT_AREA) {
            // In a stream, leave each note sideways.
            let back = angle_rv(start, end);
            a2 = if normalize(a1 - back) > PI {
                back - PI / 2.0
            } else {
                back + PI / 2.0
            };
            mult = STREAM_MULT;
        } else if !from_long && normalize_signed(turn).abs() < RESTRICT_AREA {
            // About to go straight back: swing out a quarter turn instead.
            let forward = angle_rv(end, start);
            a2 = if normalize(a2 - forward) < RESTRICT_ANGLE {
                forward - RESTRICT_ANGLE
            } else {
                forward + RESTRICT_ANGLE
            };
            mult = DISTANCE_MULT;
        } else if next.is_some() && !from_long {
            // Lean the way out between here and the next note, by how far
            // each is.
            let ratio = if sq1 + sq2 > 0.0 {
                sq1 / (sq1 + sq2)
            } else {
                0.0
            };
            let back = angle_rv(start, end);
            a2 = back + ratio * normalize_signed(a2 - back);
        }

        if dist(start, end) < SAME_SPOT {
            return [start, start, end, end];
        }
        let p1 = offset_by(start, a1, distance * mult);
        let p2 = offset_by(end, a2, distance * mult);
        self.last = Some(p2);
        [start, p1, p2, end]
    }

    /// The angle the second handle points: back against where the cursor
    /// goes after `ahead[0]`. Whether that comes from a slider or spinner.
    fn leaving_angle(&self, start: Point, ahead: &[Placed]) -> (f32, bool) {
        for (ix, spot) in ahead.iter().enumerate() {
            if let Some(angle) = spot.start_angle {
                return (angle, true);
            }
            let Some(after) = ahead.get(ix + 1) else {
                let last = self.last.unwrap_or(start);
                return (angle_rv(last, start), false);
            };
            if dist(spot.at, after.at) >= SAME_SPOT {
                return (angle_rv(spot.at, after.at), false);
            }
        }
        (0.0, false)
    }
}

/// danser's `a.AngleRV(b)`: the direction from `b` to `a`.
fn angle_rv(a: Point, b: Point) -> f32 {
    (a.1 - b.1).atan2(a.0 - b.0)
}

/// The direction from `centre` to `point`.
fn angle_from(centre: Point, point: Point) -> f32 {
    angle_rv(point, centre)
}

/// 0..2π.
fn normalize(angle: f32) -> f32 {
    angle.rem_euclid(TAU)
}

/// -π..π.
fn normalize_signed(angle: f32) -> f32 {
    let angle = normalize(angle);
    if angle > PI {
        angle - TAU
    } else {
        angle
    }
}

fn offset_by(point: Point, angle: f32, length: f32) -> Point {
    (
        point.0 + angle.cos() * length,
        point.1 + angle.sin() * length,
    )
}

fn on_circle(centre: Point, angle: f32, radius: f32) -> Point {
    offset_by(centre, angle, radius)
}

fn dist(a: Point, b: Point) -> f32 {
    dist_sq(a, b).sqrt()
}

fn dist_sq(a: Point, b: Point) -> f32 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

fn bezier(points: &[Point; 4], t: f32) -> Point {
    let u = 1.0 - t;
    let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    let mut sum = (0.0, 0.0);
    for (point, weight) in points.iter().zip(weights) {
        sum.0 += point.0 * weight;
        sum.1 += point.1 * weight;
    }
    sum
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

    #[test]
    fn the_path_goes_through_every_spot_on_time() {
        let waypoints = [
            spot(1000.0, (100.0, 100.0)),
            spot(1300.0, (300.0, 120.0)),
            spot(1500.0, (200.0, 300.0)),
        ];
        let path = CursorPath::new(&waypoints, 600.0);
        assert_eq!(path.at(0.0), SPINNER_CENTRE);
        for waypoint in &waypoints {
            let WaypointKind::Spot(at) = waypoint.kind else {
                unreachable!()
            };
            assert!(dist(path.at(waypoint.arrive), at) < 1e-3);
        }
        assert_eq!(path.at(10_000.0), (200.0, 300.0));
    }

    #[test]
    fn the_handle_carries_the_last_movement_on() {
        // Going right, then to a note up and to the right: the curve leaves
        // the middle note still heading right, not straight up.
        let waypoints = [
            spot(1000.0, (100.0, 200.0)),
            spot(1200.0, (250.0, 200.0)),
            spot(1400.0, (300.0, 50.0)),
        ];
        let path = CursorPath::new(&waypoints, 600.0);
        let just_after = path.at(1205.0);
        assert!(just_after.0 > 250.0, "{just_after:?}");
    }

    #[test]
    fn a_long_gap_waits_then_moves() {
        let waypoints = [spot(1000.0, (100.0, 200.0)), spot(3000.0, (400.0, 200.0))];
        let path = CursorPath::new(&waypoints, 600.0);
        assert_eq!(path.at(2000.0), (100.0, 200.0));
        assert!(path.at(2800.0).0 > 100.0);
    }

    #[test]
    fn a_spinner_is_circled_faster_and_faster() {
        let waypoints = [
            spot(500.0, (100.0, 192.0)),
            Waypoint {
                arrive: 1000.0,
                leave: 3000.0,
                kind: WaypointKind::Spinner,
            },
        ];
        let path = CursorPath::new(&waypoints, 600.0);
        // Entered from the left.
        let entry = path.at(1000.0);
        assert!((entry.0 - (256.0 - SPIN_RADIUS)).abs() < 1e-3, "{entry:?}");
        for t in [1100.0, 2000.0, 2900.0] {
            assert!((dist(path.at(t), SPINNER_CENTRE) - SPIN_RADIUS).abs() < 1e-3);
        }
        let spin = Spin {
            start: 1000.0,
            end: 3000.0,
            from_angle: 0.0,
        };
        let turns = f64::from(spin.angle_at(3000.0)) / std::f64::consts::TAU;
        // 400 turns a minute for 2 s, less a little while speeding up.
        assert!((12.5..13.4).contains(&turns), "{turns}");
    }
}
