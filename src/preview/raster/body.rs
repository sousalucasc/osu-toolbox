//! Slider bodies: a path, the part of it shown, and on the CPU how deep each
//! pixel is in that part.
//!
//! Like lazer's path drawing (osu-framework `Path.DrawNode.cs`): each segment
//! is a capsule whose depth is the distance to the segment, and where
//! capsules overlap the deepest wins.

use std::sync::Arc;

use super::super::motion::Point;
use super::{DepthColors, DepthMap};

/// A path in osu! pixels, with the length walked up to each of its points.
pub struct BodyPath {
    pub points: Vec<Point>,
    pub lengths: Vec<f32>,
}

/// A slider body, or the part of it shown while it snakes.
pub struct Body {
    pub path: Arc<BodyPath>,
    /// The part shown, from 0 (the head) to 1 (the end).
    pub from: f32,
    pub to: f32,
    /// In pixels.
    pub radius: f32,
    /// Pixels per osu! pixel.
    pub zoom: f32,
    /// The pixel where osu! pixel (0, 0) goes.
    pub offset: Point,
    pub colors: Box<DepthColors>,
}

/// A point further than this from the straight run between its neighbours
/// is a corner and kept; closer ones are dropped. In osu! pixels.
const STRAIGHT_ENOUGH: f32 = 0.5;

impl BodyPath {
    pub fn new(points: Vec<Point>) -> Self {
        let points = drop_straight_runs(points);
        let mut lengths = Vec::with_capacity(points.len());
        let mut walked = 0.0;
        for (ix, point) in points.iter().enumerate() {
            if ix > 0 {
                walked += distance(points[ix - 1], *point);
            }
            lengths.push(walked);
        }
        Self { points, lengths }
    }

    pub fn length(&self) -> f32 {
        self.lengths.last().copied().unwrap_or(0.0)
    }

    /// Where the path is after walking `progress` (0 to 1) of its length.
    pub fn point_at(&self, progress: f32) -> Point {
        self.at_length(progress.clamp(0.0, 1.0) * self.length())
    }

    fn at_length(&self, walked: f32) -> Point {
        let Some(&first) = self.points.first() else {
            return (0.0, 0.0);
        };
        // The first point at or past `walked`.
        let ix = self.lengths.partition_point(|l| *l < walked);
        if ix == 0 {
            return first;
        }
        if ix == self.points.len() {
            return self.points[ix - 1];
        }
        let (before, after) = (self.lengths[ix - 1], self.lengths[ix]);
        let t = (walked - before) / (after - before).max(f32::EPSILON);
        let (a, b) = (self.points[ix - 1], self.points[ix]);
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
    }

    /// The points of the part from `from` to `to`, cut where they fall.
    fn part(&self, from: f32, to: f32) -> Vec<Point> {
        if self.points.is_empty() {
            return Vec::new();
        }
        let start = from.clamp(0.0, 1.0) * self.length();
        let end = (to.clamp(0.0, 1.0) * self.length()).max(start);
        let mut part = vec![self.at_length(start)];
        for (point, walked) in self.points.iter().zip(&self.lengths) {
            if *walked > start && *walked < end {
                part.push(*point);
            }
        }
        part.push(self.at_length(end));
        part
    }
}

/// Ramer-Douglas-Peucker: keeps the point furthest from the line between
/// the ends of a run if it is off by more than [`STRAIGHT_ENOUGH`], then
/// does the same on both sides of it.
fn drop_straight_runs(points: Vec<Point>) -> Vec<Point> {
    if points.len() <= 2 {
        return points;
    }
    let last = points.len() - 1;
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[last] = true;
    let mut runs = vec![(0, last)];
    while let Some((start, end)) = runs.pop() {
        let mut furthest = (start, 0.0);
        for ix in start + 1..end {
            let off = distance_to_segment(points[ix], points[start], points[end]);
            if off > furthest.1 {
                furthest = (ix, off);
            }
        }
        if furthest.1 > STRAIGHT_ENOUGH {
            keep[furthest.0] = true;
            runs.push((start, furthest.0));
            runs.push((furthest.0, end));
        }
    }
    points
        .into_iter()
        .zip(keep)
        .filter_map(|(point, kept)| kept.then_some(point))
        .collect()
}

fn distance(a: Point, b: Point) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn distance_to_segment(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = (dx * dx + dy * dy).max(1e-6);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// A box of pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Area {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
}

/// The box that holds circles of `radius` around every point, and one more
/// pixel on each side. `None` with no points.
pub(super) fn area_around(points: &[Point], radius: f32) -> Option<Area> {
    let first = points.first()?;
    let (mut low, mut high) = (*first, *first);
    for point in points {
        low = (low.0.min(point.0), low.1.min(point.1));
        high = (high.0.max(point.0), high.1.max(point.1));
    }
    let left = (low.0 - radius).floor() as i32 - 1;
    let top = (low.1 - radius).floor() as i32 - 1;
    let right = (high.0 + radius).ceil() as i32 + 1;
    let bottom = (high.1 + radius).ceil() as i32 + 1;
    Some(Area {
        left,
        top,
        width: (right - left).max(1) as usize,
        height: (bottom - top).max(1) as usize,
    })
}

impl Body {
    /// The shown part's points, in pixels.
    pub(super) fn shown_pixels(&self) -> Vec<Point> {
        self.pixels_between(self.from, self.to)
    }

    fn pixels_between(&self, from: f32, to: f32) -> Vec<Point> {
        let part = self.path.part(from, to);
        part.into_iter().map(|p| self.pixel(p)).collect()
    }

    /// The box of the whole body, however much of it is shown.
    pub(super) fn whole_area(&self) -> Option<Area> {
        let points: Vec<Point> = self.path.points.iter().map(|p| self.pixel(*p)).collect();
        area_around(&points, self.radius)
    }

    fn pixel(&self, (x, y): Point) -> Point {
        (self.offset.0 + x * self.zoom, self.offset.1 + y * self.zoom)
    }
}

/// How deep each pixel is in the part of the body from `from` to `to`: 255
/// on the path, down to 1 at its radius, 0 outside.
fn build_depth_map(body: &Body, from: f32, to: f32) -> Option<DepthMap> {
    let points = body.pixels_between(from, to);
    let area = area_around(&points, body.radius)?;
    // Squared, to take the root once per pixel instead of once per segment.
    let mut nearest = vec![f32::MAX; area.width * area.height];
    for pair in points.windows(2) {
        add_segment(&mut nearest, area, pair[0], pair[1], body.radius);
    }
    let radius = body.radius.max(f32::EPSILON);
    let depth = nearest
        .into_iter()
        .map(|squared| depth_step(1.0 - squared.sqrt() / radius))
        .collect();
    Some(DepthMap {
        left: area.left,
        top: area.top,
        width: area.width,
        depth,
    })
}

/// Which of the [`super::DEPTH_STEPS`] a depth from 0 (the edge) to 1 (the
/// path) falls in; 0 is outside. The GPU's `capsule_fragment` does the same.
fn depth_step(depth: f32) -> u8 {
    if depth <= 0.0 {
        return 0;
    }
    // A hair more, so that rounding on the path itself still gives 255.
    1 + ((depth * 254.0 + 0.001) as u8).min(254)
}

/// Lowers `nearest` to the squared distance to the segment from `a` to `b`,
/// looking only at the pixels its capsule can reach.
fn add_segment(nearest: &mut [f32], area: Area, a: Point, b: Point, radius: f32) {
    let reach = |low: f32, high: f32, start: i32, len: usize| {
        let from = (low - radius).floor() as i32 - 1 - start;
        let to = (high + radius).ceil() as i32 + 2 - start;
        from.clamp(0, len as i32) as usize..to.clamp(0, len as i32) as usize
    };
    let columns = reach(a.0.min(b.0), a.0.max(b.0), area.left, area.width);
    let rows = reach(a.1.min(b.1), a.1.max(b.1), area.top, area.height);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let per_length = 1.0 / (dx * dx + dy * dy).max(1e-6);
    for y in rows {
        let py = (y as i32 + area.top) as f32 + 0.5 - a.1;
        let line = &mut nearest[y * area.width..(y + 1) * area.width];
        for x in columns.clone() {
            let px = (x as i32 + area.left) as f32 + 0.5 - a.0;
            let t = ((px * dx + py * dy) * per_length).clamp(0.0, 1.0);
            let (ex, ey) = (px - t * dx, py - t * dy);
            let squared = ex * ex + ey * ey;
            if squared < line[x] {
                line[x] = squared;
            }
        }
    }
}

/// Bodies whose maps are kept, about as many as are ever on screen.
const KEPT: usize = 32;

/// Snaking moves on by this much (of the whole body) before a new map is
/// built.
const SNAKE_STEPS: f32 = 64.0;

/// The bodies' depth maps, each built again only when the part shown, its
/// size or its place changed.
pub struct BodyCache {
    /// The one used longest ago first.
    entries: Vec<Built>,
    builds: usize,
}

struct Built {
    /// Kept so that no other path can take its address while it is here.
    path: Arc<BodyPath>,
    shown: Shown,
    map: Arc<DepthMap>,
}

#[derive(Clone, Copy, PartialEq)]
struct Shown {
    from: f32,
    to: f32,
    radius: f32,
    zoom: f32,
    offset: Point,
}

impl Shown {
    fn of(body: &Body) -> Self {
        let step = |progress: f32| (progress.clamp(0.0, 1.0) * SNAKE_STEPS).round() / SNAKE_STEPS;
        Self {
            from: step(body.from),
            to: step(body.to),
            radius: body.radius,
            zoom: body.zoom,
            offset: body.offset,
        }
    }
}

impl BodyCache {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            builds: 0,
        }
    }

    /// `None` for a path with no points.
    pub fn map_of(&mut self, body: &Body) -> Option<Arc<DepthMap>> {
        let shown = Shown::of(body);
        let found = self
            .entries
            .iter()
            .position(|built| Arc::ptr_eq(&built.path, &body.path));
        let mut built = match found {
            Some(ix) => self.entries.remove(ix),
            None => {
                let built = self.build(body, shown)?;
                if self.entries.len() == KEPT {
                    self.entries.remove(0);
                }
                built
            }
        };
        if built.shown != shown {
            built = self.build(body, shown)?;
        }
        let map = built.map.clone();
        self.entries.push(built);
        Some(map)
    }

    fn build(&mut self, body: &Body, shown: Shown) -> Option<Built> {
        let map = build_depth_map(body, shown.from, shown.to)?;
        self.builds += 1;
        Some(Built {
            path: body.path.clone(),
            shown,
            map: Arc::new(map),
        })
    }

    /// Lets go of the bodies of a map that is gone: paths only this holds.
    pub fn forget_unused(&mut self) {
        self.entries
            .retain(|built| Arc::strong_count(&built.path) > 1);
    }

    /// How many maps were built since this was made.
    #[cfg(test)]
    pub fn builds(&self) -> usize {
        self.builds
    }
}

impl Default for BodyCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::raster::{render, Draw, DEPTH_STEPS};

    fn straight(from: Point, to: Point) -> Arc<BodyPath> {
        Arc::new(BodyPath::new(vec![from, to]))
    }

    fn body(path: &Arc<BodyPath>, to: f32) -> Body {
        Body {
            path: path.clone(),
            from: 0.0,
            to,
            radius: 10.0,
            zoom: 1.0,
            offset: (0.5, 0.5),
            colors: Box::new([[1.0; 4]; DEPTH_STEPS]),
        }
    }

    fn depth(map: &DepthMap, (x, y): (i32, i32)) -> u8 {
        let (x, y) = (x - map.left, y - map.top);
        let height = map.depth.len() / map.width;
        if x < 0 || y < 0 || x as usize >= map.width || y as usize >= height {
            return 0;
        }
        map.depth[y as usize * map.width + x as usize]
    }

    #[test]
    fn straight_runs_are_simplified_and_corners_kept() {
        let mut points: Vec<Point> = (0..=100)
            .map(|x| (x as f32, if x % 2 == 0 { 0.3 } else { 0.0 }))
            .collect();
        points.extend((1..=100).map(|y| (100.0, y as f32)));
        let path = BodyPath::new(points);
        assert_eq!(path.points.len(), 3, "{:?}", path.points);
        assert_eq!(path.points[1], (100.0, 0.3));
        assert_eq!(path.lengths.len(), 3);
        assert!((path.length() - 200.0).abs() < 0.5);
    }

    #[test]
    fn walks_the_path_by_its_length() {
        let path = BodyPath::new(vec![(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)]);
        assert_eq!(path.point_at(0.0), (0.0, 0.0));
        assert_eq!(path.point_at(0.25), (50.0, 0.0));
        assert_eq!(path.point_at(0.75), (100.0, 50.0));
        assert_eq!(path.point_at(2.0), (100.0, 100.0));
    }

    #[test]
    fn a_body_covers_its_path_and_nothing_more() {
        let path = straight((20.0, 20.0), (80.0, 20.0));
        let map = BodyCache::new().map_of(&body(&path, 1.0)).unwrap();
        // The middle of pixel (x, 20) is on the line.
        for x in 20..=80 {
            assert_eq!(depth(&map, (x, 20)), 255, "at {x}");
        }
        assert!(depth(&map, (50, 28)) > 0);
        for (x, y) in [(50, 31), (50, 9), (9, 20), (91, 20), (50, 40)] {
            assert_eq!(depth(&map, (x, y)), 0, "at {x}, {y}");
        }
    }

    #[test]
    fn a_snaked_body_stops_at_its_progress() {
        let path = straight((20.0, 20.0), (80.0, 20.0));
        let map = BodyCache::new().map_of(&body(&path, 0.5)).unwrap();
        assert_eq!(depth(&map, (50, 20)), 255);
        // The round end reaches the radius past the half, no further.
        assert!(depth(&map, (58, 20)) > 0);
        assert_eq!(depth(&map, (61, 20)), 0);
        assert_eq!(depth(&map, (75, 20)), 0);
    }

    #[test]
    fn a_body_is_built_once() {
        let path = straight((20.0, 20.0), (80.0, 20.0));
        let mut cache = BodyCache::new();
        let first = cache.map_of(&body(&path, 0.5)).unwrap();
        let second = cache.map_of(&body(&path, 0.5)).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(cache.builds(), 1);
        // Snaking on by less than a 64th is the same picture.
        cache.map_of(&body(&path, 0.505)).unwrap();
        assert_eq!(cache.builds(), 1);
        cache.map_of(&body(&path, 0.6)).unwrap();
        assert_eq!(cache.builds(), 2);
    }

    #[test]
    fn a_path_with_no_points_draws_nothing() {
        let path = Arc::new(BodyPath::new(Vec::new()));
        assert!(BodyCache::new().map_of(&body(&path, 1.0)).is_none());
    }

    #[test]
    fn render_draws_a_body() {
        let path = straight((20.0, 20.0), (80.0, 20.0));
        let mut red = body(&path, 1.0);
        red.colors = Box::new([[1.0, 0.0, 0.0, 1.0]; DEPTH_STEPS]);
        red.colors[0] = [0.0; 4];
        let image = render(100, 40, [0.0; 3], &[Draw::Body(red)]);
        let [b, g, r, _] = image.get_pixel(50, 20).0;
        assert_eq!([r, g, b], [255, 0, 0]);
        let [b, g, r, _] = image.get_pixel(50, 35).0;
        assert_eq!([r, g, b], [0, 0, 0]);
    }

    /// `cargo test --release building_a_1080p_body -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn building_a_1080p_body() {
        use crate::preview::game::{Curve, PLAYFIELD, RADIUS};
        use crate::preview::scene::Stage;
        use std::time::Instant;

        let (width, height) = (1440.0, 1080.0);
        let started = Instant::now();
        // Today's way: every snaking step of the demo slider, 25 maps.
        Stage::new(width as usize, height as usize);
        let before = started.elapsed();

        let zoom = (width / PLAYFIELD.0).min(height / PLAYFIELD.1);
        let offset = (
            width / 2.0 - PLAYFIELD.0 / 2.0 * zoom,
            height / 2.0 - PLAYFIELD.1 / 2.0 * zoom,
        );
        let curve = Curve::new().0;
        let started = Instant::now();
        let path = Arc::new(BodyPath::new(curve.clone()));
        let simplify = started.elapsed();
        let mut slider = Body {
            radius: RADIUS * zoom,
            zoom,
            offset,
            ..body(&path, 1.0)
        };
        let mut cache = BodyCache::new();
        let started = Instant::now();
        let map = cache.map_of(&slider).unwrap();
        let whole = started.elapsed();
        let started = Instant::now();
        for step in 0..=24 {
            slider.to = step as f32 / 24.0;
            cache.map_of(&slider);
        }
        let snaking = started.elapsed();
        let started = Instant::now();
        cache.map_of(&slider);
        let cached = started.elapsed();
        println!(
            "before: {before:?} for 25 maps; after: path {} -> {} points in {simplify:?}, \
             whole body {}x{} in {whole:?}, 25 snaking steps in {snaking:?}, cached {cached:?}",
            curve.len(),
            path.points.len(),
            map.width,
            map.depth.len() / map.width,
        );
    }
}
