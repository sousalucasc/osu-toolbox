//! The path a slider's ball follows, as lazer computes it
//! (`SliderPath.cs`).

use std::iter;

use super::curve::{self, CircularArc, CATMULL_DETAIL};
use super::{CurveKind, Point};

/// A perfect circle needing this many points is too big to be one: lazer
/// draws it as a bezier instead (`SliderPath.calculateSubPath`).
const MAX_ARC_POINTS: usize = 1000;
/// Thinned catmull paths keep points this far apart (stable's draw-time
/// optimisation, as `SliderPath.calculateSubPath` copies it).
const CATMULL_KEEP_DISTANCE: f32 = 6.0;
/// Two lengths this close are the same (`Precision.DOUBLE_EPSILON`).
const SAME_LENGTH: f64 = 1e-7;

/// A slider's path as a line through many points, with the distance along
/// the path to each of them.
#[derive(Debug, Clone, PartialEq)]
pub struct SliderPath {
    points: Vec<Point>,
    /// `lengths[i]` is the distance from the start to `points[i]`.
    lengths: Vec<f64>,
}

impl SliderPath {
    /// The path through `control` (the slider's position first), trimmed or
    /// extended to `expected_length`. An `expected_length` of 0 or less
    /// keeps the curve's own length.
    pub fn new(kind: CurveKind, control: &[Point], expected_length: f64) -> Self {
        let marked = mark_segments(kind, control);
        let (points, dropped_length) = line_through(&marked);
        let mut path = Self {
            points,
            lengths: Vec::new(),
        };
        path.measure(dropped_length, expected_length);
        path
    }

    /// How long the path is. Use this rather than the file's length: osu!
    /// doesn't always reach it.
    pub fn length(&self) -> f64 {
        self.lengths.last().copied().unwrap_or(0.0)
    }

    /// Where the path is at `progress`, from 0 (the start) to 1 (the end).
    pub fn position_at(&self, progress: f64) -> Point {
        let distance = self.distance_at(progress);
        self.point_at(self.index_at(distance), distance)
    }

    /// The path from `from` to `to` (both 0..=1), with the ends placed
    /// exactly there: for drawing a slider that snakes in or out
    /// (`SliderPath.GetPathToProgress`).
    pub fn points_between(&self, from: f64, to: f64) -> impl Iterator<Item = Point> + '_ {
        let start = self.distance_at(from);
        let end = self.distance_at(to).max(start);
        let first = self.lengths.partition_point(|length| *length < start);
        let last = self
            .lengths
            .partition_point(|length| *length <= end)
            .max(first);
        let inside = &self.points[first.min(self.points.len())..last.min(self.points.len())];
        iter::once(self.point_at(first, start))
            .chain(inside.iter().copied())
            .chain(iter::once(self.point_at(last, end)))
    }

    /// The direction the path goes at `progress`, in radians. 0 for a path
    /// that doesn't go anywhere.
    pub fn angle_at(&self, progress: f64) -> f32 {
        let count = self.points.len();
        if count < 2 {
            return 0.0;
        }
        let here = self
            .index_at(self.distance_at(progress))
            .clamp(1, count - 1);
        // Skip pieces of no length, looking ahead first.
        let ahead = here..count;
        let behind = (1..here).rev();
        for index in ahead.chain(behind) {
            let (from, to) = (self.points[index - 1], self.points[index]);
            if from != to {
                return (to.1 - from.1).atan2(to.0 - from.0);
            }
        }
        0.0
    }

    /// The whole path.
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    fn distance_at(&self, progress: f64) -> f64 {
        progress.clamp(0.0, 1.0) * self.length()
    }

    /// The first point at or past `distance` along the path.
    fn index_at(&self, distance: f64) -> usize {
        self.lengths.partition_point(|length| *length < distance)
    }

    /// The place at `distance`, on the piece that ends at `points[index]`
    /// (`SliderPath.interpolateVertices`).
    fn point_at(&self, index: usize, distance: f64) -> Point {
        let Some(&last) = self.points.last() else {
            return (0.0, 0.0);
        };
        if index == 0 {
            return self.points[0];
        }
        if index >= self.points.len() {
            return last;
        }
        let (from, to) = (self.points[index - 1], self.points[index]);
        let (start, end) = (self.lengths[index - 1], self.lengths[index]);
        if (end - start).abs() <= SAME_LENGTH {
            return from;
        }
        let along = ((distance - start) / (end - start)) as f32;
        (
            from.0 + (to.0 - from.0) * along,
            from.1 + (to.1 - from.1) * along,
        )
    }

    /// Fills `lengths`, then trims the path to `expected_length` or
    /// stretches its last piece to reach it (`SliderPath.calculateLength`).
    /// `dropped_length` is what thinning a catmull path took out, still
    /// counted in its length.
    fn measure(&mut self, dropped_length: f64, expected_length: f64) {
        let mut total = dropped_length;
        self.lengths = Vec::with_capacity(self.points.len());
        self.lengths.push(0.0);
        for pair in self.points.windows(2) {
            total += f64::from(distance(pair[0], pair[1]));
            self.lengths.push(total);
        }
        if self.points.is_empty() || expected_length <= 0.0 || total == expected_length {
            return;
        }
        // Stable doesn't extend a path whose last two points are the same.
        let count = self.points.len();
        if count >= 2 && self.points[count - 1] == self.points[count - 2] && expected_length > total
        {
            return;
        }
        // The last length is about to change.
        self.lengths.pop();
        if total > expected_length {
            while self
                .lengths
                .last()
                .is_some_and(|length| *length >= expected_length)
            {
                self.lengths.pop();
                self.points.pop();
            }
        }
        let end = self.points.len() - 1;
        if end == 0 {
            self.lengths.push(0.0);
            return;
        }
        let reached = self.lengths[end - 1];
        let (from, to) = (self.points[end - 1], self.points[end]);
        let piece = distance(from, to);
        if piece == 0.0 {
            // No direction to go in: keep the path as it is, never NaN.
            self.lengths.push(reached);
            return;
        }
        let stretch = (expected_length - reached) as f32 / piece;
        self.points[end] = (
            from.0 + (to.0 - from.0) * stretch,
            from.1 + (to.1 - from.1) * stretch,
        );
        self.lengths.push(expected_length);
    }
}

/// The control points, each marked with the curve kind of the segment it
/// starts, as stable reads a `.osu` file (`ConvertHitObjectParser.
/// convertPoints`): a point repeated twice in a row (a red anchor) ends one
/// segment and starts the next.
fn mark_segments(kind: CurveKind, control: &[Point]) -> Vec<(Point, Option<CurveKind>)> {
    let kind = stable_kind(kind, control);
    let mut marked: Vec<(Point, Option<CurveKind>)> =
        control.iter().map(|&point| (point, None)).collect();
    let Some(first) = marked.first_mut() else {
        return marked;
    };
    first.1 = Some(kind);
    let mut kept = Vec::with_capacity(control.len());
    let mut start = 0;
    for end in 1..control.len() {
        if control[end] != control[end - 1] {
            continue;
        }
        // Stable's catmull sliders are one segment, though a first point
        // repeating the slider's position is still dropped.
        if kind == CurveKind::Catmull && end > 1 {
            continue;
        }
        // The last point can't start a segment.
        if end == control.len() - 1 {
            continue;
        }
        marked[end - 1].1 = Some(kind);
        kept.extend_from_slice(&marked[start..end]);
        // The repeat itself is left out: the segment before ends on it.
        start = end + 1;
    }
    if start < control.len() {
        kept.extend_from_slice(&marked[start..]);
    }
    kept
}

/// A perfect circle needs exactly three points that aren't on one line.
/// Otherwise stable draws a bezier, or a line through three points on a line.
fn stable_kind(kind: CurveKind, control: &[Point]) -> CurveKind {
    if kind != CurveKind::PerfectCircle {
        return kind;
    }
    if control.len() != 3 {
        return CurveKind::Bezier;
    }
    if curve::is_almost_line(control[0], control[1], control[2]) {
        return CurveKind::Linear;
    }
    kind
}

/// The line through every segment, and the length thinning dropped
/// (`SliderPath.calculatePath`).
fn line_through(marked: &[(Point, Option<CurveKind>)]) -> (Vec<Point>, f64) {
    let mut line: Vec<Point> = Vec::new();
    let mut dropped_length = 0.0;
    let mut start = 0;
    for end in 0..marked.len() {
        let is_last = end == marked.len() - 1;
        if marked[end].1.is_none() && !is_last {
            continue;
        }
        let points: Vec<Point> = marked[start..=end]
            .iter()
            .map(|(point, _)| *point)
            .collect();
        let kind = marked[start].1.unwrap_or(CurveKind::Linear);
        if points.len() == 1 {
            line.push(points[0]);
        } else {
            let segment = segment_line(kind, &points, &mut dropped_length);
            // Segments meet at a shared point: keep it once.
            let skip_first = line.last().is_some() && line.last() == segment.first();
            let skip = usize::from(skip_first);
            line.extend_from_slice(&segment[skip.min(segment.len())..]);
        }
        start = end;
    }
    (line, dropped_length)
}

fn segment_line(kind: CurveKind, points: &[Point], dropped_length: &mut f64) -> Vec<Point> {
    match kind {
        CurveKind::Linear => curve::linear(points),
        CurveKind::PerfectCircle => match circle_line(points) {
            Some(line) => line,
            None => curve::bezier(points),
        },
        CurveKind::Catmull => thinned(&curve::catmull(points), dropped_length),
        CurveKind::Bezier => curve::bezier(points),
    }
}

/// The arc through three points, or `None` when lazer would rather draw a
/// bezier: the points are on a line, or the circle is enormous.
fn circle_line(points: &[Point]) -> Option<Vec<Point>> {
    let [a, b, c] = points else {
        return None;
    };
    let arc = CircularArc::through(*a, *b, *c)?;
    if arc.point_count() >= MAX_ARC_POINTS {
        return None;
    }
    Some(arc.points())
}

/// Stable keeps only catmull points 6 px apart, the last one of each piece
/// between two control points, and the end. This removes the bulbs catmull
/// makes around repeated points. The length that goes missing is added to
/// `dropped_length`, so the path isn't extended to make up for it.
fn thinned(line: &[Point], dropped_length: &mut f64) -> Vec<Point> {
    // Each piece between two control points is this many points.
    let piece = CATMULL_DETAIL * 2;
    let mut kept = Vec::with_capacity(line.len());
    let mut group_start: Option<Point> = None;
    let mut walked = 0.0;
    for (i, &point) in line.iter().enumerate() {
        let Some(start) = group_start else {
            kept.push(point);
            group_start = Some(point);
            continue;
        };
        let straight = distance(start, point);
        walked += f64::from(distance(line[i - 1], point));
        let is_piece_end = (i + 1) % piece == 0;
        let is_last = i == line.len() - 1;
        if straight > CATMULL_KEEP_DISTANCE || is_piece_end || is_last {
            kept.push(point);
            *dropped_length += walked - f64::from(straight);
            group_start = None;
            walked = 0.0;
        }
    }
    kept
}

fn distance(a: Point, b: Point) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use crate::osu::beatmap::{CurveKind, Point, SliderPath};

    fn assert_near(actual: Point, expected: Point, tolerance: f32) {
        let off = (actual.0 - expected.0).hypot(actual.1 - expected.1);
        assert!(
            off <= tolerance,
            "{actual:?} is {off} away from {expected:?}"
        );
    }

    const CORNER: [Point; 3] = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)];

    #[test]
    fn a_linear_slider_is_trimmed_to_its_length() {
        let path = SliderPath::new(CurveKind::Linear, &CORNER, 150.0);
        assert_eq!(path.length(), 150.0);
        assert_near(path.position_at(1.0), (100.0, 50.0), 1e-4);
    }

    #[test]
    fn trimming_can_drop_whole_segments() {
        let path = SliderPath::new(CurveKind::Linear, &CORNER, 50.0);
        assert_eq!(path.points(), &[(0.0, 0.0), (50.0, 0.0)]);
    }

    #[test]
    fn a_short_path_is_extended_along_its_last_segment() {
        let path = SliderPath::new(CurveKind::Linear, &[(0.0, 0.0), (30.0, 40.0)], 100.0);
        assert_eq!(path.length(), 100.0);
        assert_near(path.position_at(1.0), (60.0, 80.0), 1e-4);
    }

    #[test]
    fn a_path_ending_on_a_repeated_point_is_not_extended() {
        // Stable doesn't extend it, so the path stays shorter than the file
        // says (`SliderPath.calculateLength`).
        let control = [(0.0, 0.0), (100.0, 0.0), (100.0, 0.0)];
        let path = SliderPath::new(CurveKind::Linear, &control, 150.0);
        assert_eq!(path.length(), 100.0);
    }

    #[test]
    fn without_a_length_the_curve_keeps_its_own() {
        let path = SliderPath::new(CurveKind::Linear, &[(0.0, 0.0), (30.0, 40.0)], 0.0);
        assert_eq!(path.length(), 50.0);
    }

    #[test]
    fn a_slider_with_only_its_head_stays_there() {
        let path = SliderPath::new(CurveKind::Bezier, &[(10.0, 20.0)], 100.0);
        assert_eq!((path.length(), path.position_at(0.5)), (0.0, (10.0, 20.0)));
    }

    #[test]
    fn a_path_without_points_is_empty() {
        let path = SliderPath::new(CurveKind::Linear, &[], 100.0);
        assert_eq!((path.length(), path.position_at(1.0)), (0.0, (0.0, 0.0)));
    }

    #[test]
    fn a_perfect_circle_passes_through_its_three_points() {
        // Half a circle of radius 50 around (50, 0). The arc is drawn as 25
        // points, a little shorter than the real arc, so the last piece is
        // extended a bit past (100, 0). Expected values from the same math
        // done separately in Python.
        let control = [(0.0, 0.0), (50.0, 50.0), (100.0, 0.0)];
        let half_circle = 50.0 * std::f64::consts::PI;
        let path = SliderPath::new(CurveKind::PerfectCircle, &control, half_circle);
        assert_near(path.position_at(1.0), (100.00733, -0.11188), 0.01);
        assert_near(path.position_at(0.5), (50.05594, 49.99633), 0.01);
    }

    #[test]
    fn collinear_perfect_circle_becomes_a_line() {
        let control = [(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)];
        let path = SliderPath::new(CurveKind::PerfectCircle, &control, 100.0);
        assert_eq!(path.position_at(0.25), (25.0, 0.0));
        assert!(path
            .points()
            .iter()
            .all(|p| p.0.is_finite() && p.1.is_finite()));
    }

    #[test]
    fn a_perfect_circle_with_four_points_is_a_bezier() {
        let control = [(0.0, 0.0), (0.0, 100.0), (100.0, 100.0), (100.0, 0.0)];
        let circle = SliderPath::new(CurveKind::PerfectCircle, &control, 0.0);
        let bezier = SliderPath::new(CurveKind::Bezier, &control, 0.0);
        assert_eq!(circle, bezier);
    }

    #[test]
    fn a_bezier_follows_its_curve() {
        // A cubic bezier's middle is at 1/8, 3/8, 3/8, 1/8 of its points.
        let control = [(0.0, 0.0), (0.0, 100.0), (100.0, 100.0), (100.0, 0.0)];
        let path = SliderPath::new(CurveKind::Bezier, &control, 0.0);
        assert_near(path.position_at(0.5), (50.0, 75.0), 0.25);
        assert_near(path.position_at(1.0), (100.0, 0.0), 1e-4);
    }

    #[test]
    fn red_anchors_split_bezier_segments() {
        // The repeated point makes a sharp corner instead of a rounded one,
        // which would pass through (87.5, 12.5).
        let control = [(0.0, 0.0), (100.0, 0.0), (100.0, 0.0), (100.0, 100.0)];
        let path = SliderPath::new(CurveKind::Bezier, &control, 200.0);
        assert_near(path.position_at(0.5), (100.0, 0.0), 1e-3);
    }

    #[test]
    fn catmull_goes_through_its_points() {
        let path = SliderPath::new(CurveKind::Catmull, &CORNER, 0.0);
        assert!(
            path.points()
                .iter()
                .any(|p| (p.0 - 100.0).abs() < 0.01 && p.1.abs() < 0.01),
            "{:?}",
            path.points()
        );
        assert_near(path.position_at(1.0), (100.0, 100.0), 1e-3);
    }

    #[test]
    fn catmull_keeps_its_full_length_when_thinned() {
        // lazer keeps only points 6 px apart, but counts the length of what
        // it dropped. The full length, from Python: 204.19088.
        let path = SliderPath::new(CurveKind::Catmull, &CORNER, 0.0);
        assert!(
            (path.length() - 204.19088).abs() < 0.01,
            "{}",
            path.length()
        );
        assert!(path.points().len() < 100);
    }

    #[test]
    fn position_at_is_even_along_the_length() {
        let path = SliderPath::new(CurveKind::Linear, &CORNER, 200.0);
        assert_eq!(path.position_at(0.25), (50.0, 0.0));
        assert_eq!(path.position_at(0.75), (100.0, 50.0));
    }

    #[test]
    fn points_between_gives_that_part_of_the_path() {
        let path = SliderPath::new(CurveKind::Linear, &CORNER, 200.0);
        let part: Vec<Point> = path.points_between(0.25, 0.75).collect();
        assert_eq!(part, vec![(50.0, 0.0), (100.0, 0.0), (100.0, 50.0)]);
    }

    #[test]
    fn angle_at_follows_the_turn() {
        let path = SliderPath::new(CurveKind::Linear, &CORNER, 200.0);
        assert_eq!((path.angle_at(0.25), path.angle_at(0.75)), (0.0, FRAC_PI_2));
    }
}
