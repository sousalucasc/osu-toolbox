//! Slider curves turned into lines through many points, ported from
//! osu-framework's `PathApproximator.cs` and `CircularArcProperties.cs`.
//! The math is in `f32`, as there, so paths match lazer's.

use std::f64::consts::PI;

use super::Point;

/// The letter that starts a slider's points: `B`, `L`, `P` or `C`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveKind {
    Bezier,
    Linear,
    PerfectCircle,
    Catmull,
}

/// How far a bezier's line may stray from the real curve
/// (`PathApproximator.BEZIER_TOLERANCE`).
const BEZIER_TOLERANCE: f32 = 0.25;
/// Points per catmull piece (`PathApproximator.catmull_detail`).
pub(super) const CATMULL_DETAIL: usize = 50;
/// How far a circle's line may stray from the real arc
/// (`PathApproximator.circular_arc_tolerance`).
const ARC_TOLERANCE: f32 = 0.1;

pub(super) fn linear(control: &[Point]) -> Vec<Point> {
    control.to_vec()
}

/// One bezier through all of `control`, split in halves until each half is
/// flat enough (`BSplineToPiecewiseLinear` with the degree of the whole
/// curve, which is what a `B` slider segment uses).
pub(super) fn bezier(control: &[Point]) -> Vec<Point> {
    if control.len() < 2 {
        return control.to_vec();
    }
    let count = control.len();
    let mut output = Vec::new();
    let mut midpoints = vec![(0.0, 0.0); count];
    let mut left = vec![(0.0, 0.0); count * 2 - 1];
    let mut flat_right = vec![(0.0, 0.0); count];
    let mut spare: Vec<Vec<Point>> = Vec::new();
    // A stack instead of recursion: the left half is always done first.
    let mut to_flatten = vec![control.to_vec()];
    while let Some(mut parent) = to_flatten.pop() {
        if is_flat_enough(&parent) {
            add_flat_bezier(
                &parent,
                &mut output,
                &mut left,
                &mut flat_right,
                &mut midpoints,
            );
            spare.push(parent);
            continue;
        }
        let mut right = spare.pop().unwrap_or_else(|| vec![(0.0, 0.0); count]);
        split_bezier(&parent, &mut left, &mut right, &mut midpoints);
        parent.copy_from_slice(&left[..count]);
        to_flatten.push(right);
        to_flatten.push(parent);
    }
    output.push(control[count - 1]);
    output
}

/// Whether the bend at every control point is small enough
/// (`bezierIsFlatEnough`).
fn is_flat_enough(control: &[Point]) -> bool {
    let limit = BEZIER_TOLERANCE * BEZIER_TOLERANCE * 4.0;
    control.windows(3).all(|three| {
        let bend = (
            three[0].0 - 2.0 * three[1].0 + three[2].0,
            three[0].1 - 2.0 * three[1].1 + three[2].1,
        );
        bend.0 * bend.0 + bend.1 * bend.1 <= limit
    })
}

/// Splits a bezier at its middle into two of the same degree, with de
/// Casteljau's algorithm (`bezierSubdivide`).
fn split_bezier(
    control: &[Point],
    left: &mut [Point],
    right: &mut [Point],
    midpoints: &mut [Point],
) {
    let count = control.len();
    midpoints[..count].copy_from_slice(control);
    for i in 0..count {
        left[i] = midpoints[0];
        right[count - i - 1] = midpoints[count - i - 1];
        for j in 0..count - i - 1 {
            midpoints[j] = middle(midpoints[j], midpoints[j + 1]);
        }
    }
}

/// Adds a flat bezier as as many points as it has control points, all but
/// its last (`bezierApproximate`).
fn add_flat_bezier(
    control: &[Point],
    output: &mut Vec<Point>,
    left: &mut [Point],
    right: &mut [Point],
    midpoints: &mut [Point],
) {
    let count = control.len();
    split_bezier(control, left, right, midpoints);
    // The right half follows the left one, sharing the middle point.
    left[count..count * 2 - 1].copy_from_slice(&right[1..count]);
    output.push(control[0]);
    for i in 1..count - 1 {
        let index = 2 * i;
        let (a, b, c) = (left[index - 1], left[index], left[index + 1]);
        output.push((
            0.25 * (a.0 + 2.0 * b.0 + c.0),
            0.25 * (a.1 + 2.0 * b.1 + c.1),
        ));
    }
}

/// A catmull-rom spline through every control point, as pairs of points:
/// each piece's start and end, `CATMULL_DETAIL` pieces between two control
/// points (`CatmullToPiecewiseLinear`).
pub(super) fn catmull(control: &[Point]) -> Vec<Point> {
    let mut output = Vec::with_capacity(control.len().saturating_sub(1) * CATMULL_DETAIL * 2);
    for i in 0..control.len().saturating_sub(1) {
        let v2 = control[i];
        let v1 = if i > 0 { control[i - 1] } else { v2 };
        let v3 = control[i + 1];
        let v4 = if i + 2 < control.len() {
            control[i + 2]
        } else {
            (v3.0 + v3.0 - v2.0, v3.1 + v3.1 - v2.1)
        };
        for c in 0..CATMULL_DETAIL {
            let detail = CATMULL_DETAIL as f32;
            output.push(catmull_point(v1, v2, v3, v4, c as f32 / detail));
            output.push(catmull_point(v1, v2, v3, v4, (c + 1) as f32 / detail));
        }
    }
    output
}

/// `catmullFindPoint`.
fn catmull_point(v1: Point, v2: Point, v3: Point, v4: Point, t: f32) -> Point {
    let t2 = t * t;
    let t3 = t * t2;
    let axis = |a: f32, b: f32, c: f32, d: f32| {
        0.5 * (2.0 * b
            + (-a + c) * t
            + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
            + (-a + 3.0 * b - 3.0 * c + d) * t3)
    };
    (axis(v1.0, v2.0, v3.0, v4.0), axis(v1.1, v2.1, v3.1, v4.1))
}

/// The circle through three points (`CircularArcProperties`).
#[derive(Debug, Clone, Copy)]
pub(super) struct CircularArc {
    centre: Point,
    radius: f32,
    theta_start: f64,
    theta_range: f64,
    /// 1 or -1.
    direction: f64,
}

impl CircularArc {
    /// `None` when the points are on one line, or nearly.
    pub(super) fn through(a: Point, b: Point, c: Point) -> Option<Self> {
        if is_almost_line(a, b, c) {
            return None;
        }
        // https://en.wikipedia.org/wiki/Circumscribed_circle#Cartesian_coordinates_2
        let d = 2.0 * (a.0 * (b.1 - c.1) + b.0 * (c.1 - a.1) + c.0 * (a.1 - b.1));
        let a_sq = a.0 * a.0 + a.1 * a.1;
        let b_sq = b.0 * b.0 + b.1 * b.1;
        let c_sq = c.0 * c.0 + c.1 * c.1;
        let centre = (
            (a_sq * (b.1 - c.1) + b_sq * (c.1 - a.1) + c_sq * (a.1 - b.1)) / d,
            (a_sq * (c.0 - b.0) + b_sq * (a.0 - c.0) + c_sq * (b.0 - a.0)) / d,
        );
        let to_a = (a.0 - centre.0, a.1 - centre.1);
        let to_c = (c.0 - centre.0, c.1 - centre.1);
        let radius = to_a.0.hypot(to_a.1);
        let theta_start = f64::from(to_a.1).atan2(f64::from(to_a.0));
        let mut theta_end = f64::from(to_c.1).atan2(f64::from(to_c.0));
        while theta_end < theta_start {
            theta_end += 2.0 * PI;
        }
        let mut direction = 1.0;
        let mut theta_range = theta_end - theta_start;
        // Go the way that passes through b: which side of a→c is it on?
        let ortho_a_to_c = (c.1 - a.1, -(c.0 - a.0));
        if ortho_a_to_c.0 * (b.0 - a.0) + ortho_a_to_c.1 * (b.1 - a.1) < 0.0 {
            direction = -direction;
            theta_range = 2.0 * PI - theta_range;
        }
        Some(Self {
            centre,
            radius,
            theta_start,
            theta_range,
            direction,
        })
    }

    /// Enough points that the line strays from the arc by at most the
    /// tolerance: each step's angle is `2 * acos(1 - tolerance / r)`.
    pub(super) fn point_count(&self) -> usize {
        if 2.0 * self.radius <= ARC_TOLERANCE {
            return 2;
        }
        let step = 2.0 * f64::from(1.0 - ARC_TOLERANCE / self.radius).acos();
        ((self.theta_range / step).ceil() as usize).max(2)
    }

    /// `CircularArcToPiecewiseLinear`.
    pub(super) fn points(&self) -> Vec<Point> {
        let count = self.point_count();
        (0..count)
            .map(|i| {
                let fraction = i as f64 / (count - 1) as f64;
                let theta = self.theta_start + self.direction * fraction * self.theta_range;
                (
                    self.centre.0 + theta.cos() as f32 * self.radius,
                    self.centre.1 + theta.sin() as f32 * self.radius,
                )
            })
            .collect()
    }
}

/// Whether three points are on one line, within lazer's float tolerance
/// (`Precision.AlmostEquals`, 1e-3).
pub(super) fn is_almost_line(a: Point, b: Point, c: Point) -> bool {
    let cross = (b.1 - a.1) * (c.0 - a.0) - (b.0 - a.0) * (c.1 - a.1);
    cross.abs() <= 1e-3
}

fn middle(a: Point, b: Point) -> Point {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}
