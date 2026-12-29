//! Draws the preview's game the way osu! stable does.
//!
//! Distances are in osu! pixels and times in milliseconds. The numbers in
//! this file are osu! stable's own.

use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::Arc;

use super::assets::{Assets, Circle, Judgement};
use super::game::{
    ball_place, Curve, Follow, Game, Outcome, Round, CIRCLES, MARKS, PLAYFIELD, PREEMPT, RADIUS,
    SLIDER, SLIDER_END, SPAN,
};
use super::motion::{between, ease_in, ease_out, elastic_out_half, mix, progress, Point};
use super::raster::{Color, DepthColors, DepthMap, Draw, Sprite, Texture, DEPTH_STEPS};

const FADE_IN: f32 = 400.0;
/// Images of circles are made for a radius of 64.
const OBJECT_SCALE: f32 = RADIUS / 64.0;
/// Other images are made for a screen 768 units tall, not 480.
const SCREEN_SCALE: f32 = 0.625;

const SIXTIETH: f32 = 1000.0 / 60.0;
const SNAKE_STEPS: usize = 24;

/// What depends only on the size of the picture.
pub struct Stage {
    pub width: usize,
    pub height: usize,
    /// Pixels per osu! pixel.
    zoom: f32,
    /// The slider body as it grows, up to the whole of it.
    bodies: Vec<Arc<DepthMap>>,
}

impl Stage {
    pub fn new(width: usize, height: usize) -> Self {
        let zoom = (width as f32 / PLAYFIELD.0).min(height as f32 / PLAYFIELD.1);
        let mut stage = Self {
            width,
            height,
            zoom,
            bodies: Vec::new(),
        };
        stage.bodies = stage.make_bodies(&Curve::new());
        stage
    }

    /// Where a point of the playfield is in the picture.
    fn place(&self, (x, y): Point) -> Point {
        (
            self.width as f32 / 2.0 + (x - PLAYFIELD.0 / 2.0) * self.zoom,
            self.height as f32 / 2.0 + (y - PLAYFIELD.1 / 2.0) * self.zoom,
        )
    }

    /// The opposite: which point of the playfield a pixel is.
    pub fn point(&self, (x, y): Point) -> Point {
        (
            PLAYFIELD.0 / 2.0 + (x - self.width as f32 / 2.0) / self.zoom,
            PLAYFIELD.1 / 2.0 + (y - self.height as f32 / 2.0) / self.zoom,
        )
    }

    fn make_bodies(&self, curve: &Curve) -> Vec<Arc<DepthMap>> {
        let radius = RADIUS * self.zoom;
        let points: Vec<Point> = curve.0.iter().map(|p| self.place(*p)).collect();
        let edge = |pick: fn(&Point) -> f32, choose: fn(f32, f32) -> f32| {
            points.iter().map(pick).reduce(choose).unwrap_or(0.0)
        };
        let left = (edge(|p| p.0, f32::min) - radius).floor() as i32 - 1;
        let top = (edge(|p| p.1, f32::min) - radius).floor() as i32 - 1;
        let width = (edge(|p| p.0, f32::max) + radius).ceil() as i32 + 1 - left;
        let height = (edge(|p| p.1, f32::max) + radius).ceil() as i32 + 1 - top;
        let (width, height) = (width.max(1) as usize, height.max(1) as usize);

        // Each step only has to look at the piece that was added.
        let mut distance = vec![f32::MAX; width * height];
        let mut bodies = Vec::new();
        let segments = points.len() - 1;
        let mut done = 0;
        for step in 0..=SNAKE_STEPS {
            let until = (segments * step / SNAKE_STEPS).max(1);
            for pair in points[done..=until].windows(2) {
                let reach = |a: f32, b: f32, start: i32, len: usize| {
                    let from = (a.min(b) - radius) as i32 - start - 1;
                    let to = (a.max(b) + radius) as i32 - start + 2;
                    from.max(0) as usize..(to.max(0) as usize).min(len)
                };
                let columns = reach(pair[0].0, pair[1].0, left, width);
                for y in reach(pair[0].1, pair[1].1, top, height) {
                    for x in columns.clone() {
                        let at = (
                            (x as i32 + left) as f32 + 0.5,
                            (y as i32 + top) as f32 + 0.5,
                        );
                        let d = distance_to(at, pair[0], pair[1]);
                        let old = &mut distance[y * width + x];
                        *old = old.min(d);
                    }
                }
            }
            done = until;
            let depth = distance
                .iter()
                .map(|d| match 1.0 - d / radius {
                    depth if depth <= 0.0 => 0,
                    depth => 1 + (depth * 254.0) as u8,
                })
                .collect();
            bodies.push(Arc::new(DepthMap {
                left,
                top,
                width,
                depth,
            }));
        }
        bodies
    }
}

fn distance_to(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = (dx * dx + dy * dy).max(1e-6);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// The colors across a slider, from its edge to its middle.
fn slider_colors(border: Color, track: Color, alpha: f32, radius: f32) -> Box<DepthColors> {
    const SHADOW: f32 = 1.0 - 59.0 / 64.0;
    const BORDER: f32 = 0.1875;
    let color_at = |depth: f32| -> [f32; 4] {
        if depth <= SHADOW {
            return [0.0, 0.0, 0.0, 0.25 * depth.max(0.0) / SHADOW];
        }
        if depth <= BORDER {
            return [border[0], border[1], border[2], 1.0];
        }
        let t = (depth - BORDER) / (1.0 - BORDER);
        let color = track.map(|c| mix(c / 1.1, (c * 1.125 + 0.25).min(1.0), t) * 0.7);
        [color[0], color[1], color[2], 0.7]
    };
    // Smooth over the width of a pixel, so the border is not jagged.
    let pixel = 1.0 / radius;
    let mut colors = Box::new([[0.0; 4]; DEPTH_STEPS]);
    for (ix, out) in colors.iter_mut().enumerate().skip(1) {
        let depth = (ix as f32 - 0.5) / 254.0;
        for n in 0..8 {
            let sample = color_at(depth + pixel * ((n as f32 + 0.5) / 8.0 - 0.5));
            for (out, value) in out.iter_mut().zip(sample) {
                *out += value * alpha / 8.0;
            }
        }
    }
    colors
}

struct TrailPart {
    at: Point,
    time: f64,
    rotation: f32,
}

/// What the cursor leaves behind.
pub struct Trail {
    parts: VecDeque<TrailPart>,
    /// When the next separate piece is due.
    due: f64,
    /// Where the last piece is.
    at: Point,
}

impl Trail {
    pub fn new(at: Point) -> Self {
        Self {
            parts: VecDeque::new(),
            due: 0.0,
            at,
        }
    }

    /// With `cursormiddle`, the trail is long and smooth; without it, short
    /// and made of separate pieces.
    fn life(assets: &Assets) -> f64 {
        if assets.cursor_middle.is_some() {
            500.0
        } else {
            150.0
        }
    }

    /// Follows the cursor. To be called at every step of the game.
    pub fn follow(&mut self, game: &Game, assets: &Assets) {
        let Some(texture) = &assets.cursor_trail else {
            return;
        };
        let now = game.now;
        let from = self.at;
        let moved = (game.cursor.0 - from.0).hypot(game.cursor.1 - from.1);
        let rotation = if assets.trail_rotates {
            cursor_rotation(assets, now)
        } else {
            0.0
        };
        if assets.cursor_middle.is_none() {
            if now >= self.due {
                self.due = now + f64::from(SIXTIETH);
                if moved > 0.0 {
                    self.leave(game.cursor, now, rotation);
                }
            }
        } else {
            let size = assets.options.cursor_size;
            let spacing = texture.width() * SCREEN_SCALE * size / 2.5 / size.max(1.0);
            let spacing = spacing.max(0.5);
            let mut travelled = spacing;
            while travelled <= moved {
                let at = between(from, game.cursor, travelled / moved);
                self.leave(at, now, rotation);
                travelled += spacing;
            }
        }
        let life = Self::life(assets);
        while self.parts.front().is_some_and(|p| now - p.time >= life) {
            self.parts.pop_front();
        }
    }

    fn leave(&mut self, at: Point, time: f64, rotation: f32) {
        self.parts.push_back(TrailPart { at, time, rotation });
        self.at = at;
    }

    fn draw(&self, assets: &Assets, stage: &Stage, now: f64, draws: &mut Vec<Draw>) {
        let Some(texture) = &assets.cursor_trail else {
            return;
        };
        let scale = SCREEN_SCALE * assets.options.cursor_size * stage.zoom;
        for part in &self.parts {
            let alpha = 1.0 - ((now - part.time) / Self::life(assets)) as f32;
            draws.push(Draw::Sprite(Sprite {
                rotation: part.rotation,
                additive: assets.cursor_middle.is_some(),
                top_left: !assets.cursor_centered,
                ..Sprite::new(texture, stage.place(part.at), scale, alpha)
            }));
        }
    }
}

fn cursor_rotation(assets: &Assets, now: f64) -> f32 {
    if assets.cursor_rotates {
        (now % 10_000.0 / 10_000.0) as f32 * TAU
    } else {
        0.0
    }
}

/// Everything on screen at this moment, from back to front.
pub fn draw(game: &Game, trail: &Trail, assets: &Assets, stage: &Stage) -> Vec<Draw> {
    // The end of a round and the start of the next one overlap; later objects
    // go below.
    let views: Vec<View> = game
        .rounds
        .iter()
        .rev()
        .map(|round| View {
            assets,
            stage,
            curve: &game.curve,
            round,
            t: (game.now - round.start()) as f32,
            color: assets.combo_color(round.number),
        })
        .collect();
    let mut draws = Vec::new();
    for layer in [
        View::follow_points,
        View::judgements,
        View::objects,
        View::approach_circles,
    ] {
        for view in &views {
            layer(view, &mut draws);
        }
    }

    trail.draw(assets, stage, game.now, &mut draws);
    let scale = SCREEN_SCALE * assets.options.cursor_size * stage.zoom;
    let at = stage.place(game.cursor);
    let expand = if assets.cursor_expands {
        game.cursor_size()
    } else {
        1.0
    };
    draws.push(Draw::Sprite(Sprite {
        rotation: cursor_rotation(assets, game.now),
        top_left: !assets.cursor_centered,
        ..Sprite::new(&assets.cursor, at, scale * expand, 1.0)
    }));
    if let Some(middle) = &assets.cursor_middle {
        draws.push(Draw::Sprite(Sprite {
            top_left: !assets.cursor_centered,
            ..Sprite::new(middle, at, scale, 1.0)
        }));
    }
    draws
}

/// A round as it looks at one moment.
struct View<'a> {
    assets: &'a Assets,
    stage: &'a Stage,
    curve: &'a Curve,
    round: &'a Round,
    /// Time in the round; the next one is still below zero.
    t: f32,
    color: Color,
}

/// What became of a circle: how large and how visible it still is.
struct Fate {
    scale: f32,
    fade: f32,
    number_scale: f32,
    number_fade: f32,
}

impl View<'_> {
    /// An image that belongs to a hit object.
    fn sprite(&self, texture: &Arc<Texture>, at: Point, scale: f32, alpha: f32) -> Sprite {
        let scale = OBJECT_SCALE * self.stage.zoom * scale;
        Sprite::new(texture, self.stage.place(at), scale, alpha)
    }

    /// A hit circle bursts; a missed one just goes away.
    fn fate(&self, outcome: Option<Outcome>) -> Fate {
        let since = outcome.map_or(-1.0, |o| self.t - o.time);
        if since < 0.0 {
            return Fate {
                scale: 1.0,
                fade: 1.0,
                number_scale: 1.0,
                number_fade: 1.0,
            };
        }
        if !outcome.is_some_and(Outcome::is_hit) {
            let fade = 1.0 - progress(since, 100.0);
            return Fate {
                scale: 1.0,
                fade,
                number_scale: 1.0,
                number_fade: fade,
            };
        }
        let burst = progress(since, 240.0);
        let (scale, fade) = (1.0 + 0.4 * ease_out(burst), 1.0 - burst);
        // Since version 2, the number does not burst; it goes away quickly.
        let (number_scale, number_fade) = if self.assets.version > 1.0 {
            (1.0, 1.0 - progress(since, 60.0))
        } else {
            (scale, fade)
        };
        Fate {
            scale,
            fade,
            number_scale,
            number_fade,
        }
    }

    fn circle(
        &self,
        circle: &Circle,
        number: Option<usize>,
        at: Point,
        alpha: f32,
        outcome: Option<Outcome>,
        draws: &mut Vec<Draw>,
    ) {
        let fate = self.fate(outcome);
        if alpha * fate.fade <= 0.0 {
            return;
        }
        let fade = alpha * fate.fade;
        let base = self.sprite(&circle.base, at, fate.scale, fade);
        draws.push(Draw::Sprite(base.tint(self.color)));
        let overlay = circle
            .overlay
            .as_ref()
            .map(|overlay| Draw::Sprite(self.sprite(overlay, at, fate.scale, fade)));
        let number = number
            .and_then(|n| self.assets.numbers[n].as_ref())
            .map(|n| self.sprite(n, at, 0.8 * fate.number_scale, alpha * fate.number_fade))
            .map(Draw::Sprite);
        if self.assets.overlay_above_number {
            draws.extend(number);
            draws.extend(overlay);
        } else {
            draws.extend(overlay);
            draws.extend(number);
        }
    }

    fn objects(&self, draws: &mut Vec<Draw>) {
        self.slider(draws);
        for (number, (at, time)) in CIRCLES.into_iter().enumerate().rev() {
            let alpha = progress(self.t - (time - PREEMPT), FADE_IN);
            let outcome = self.round.circles[number];
            let circle = &self.assets.hit_circle;
            self.circle(circle, Some(number), at, alpha, outcome, draws);
        }
    }

    fn slider(&self, draws: &mut Vec<Draw>) {
        let (assets, stage, t) = (self.assets, self.stage, self.t);
        let appear = t - (SLIDER - PREEMPT);
        let since_end = t - SLIDER_END;
        if appear <= 0.0 || since_end >= 240.0 {
            return;
        }
        let ending = 1.0 - progress(since_end, 240.0);
        let alpha = progress(appear, FADE_IN) * ending;

        // The body, which grows during the first third of the approach.
        let snaked = if assets.options.snaking_sliders {
            progress(appear, PREEMPT / 3.0)
        } else {
            1.0
        };
        let body = &stage.bodies[(snaked * SNAKE_STEPS as f32) as usize];
        let track = assets.slider_track.unwrap_or(self.color);
        let colors = slider_colors(assets.slider_border, track, alpha, RADIUS * stage.zoom);
        draws.push(Draw::Shape(body.clone(), colors));

        // The end, back at the start, is there once the head is gone.
        if t >= SLIDER {
            let end = self.mark(3, SLIDER_END);
            let circle = &assets.slider_end;
            self.circle(circle, None, self.curve.at(0.0), ending, end, draws);
        }
        self.slider_tick(0, ending, draws);
        self.slider_tick(2, ending, draws);
        self.reverse_arrow(ending, draws);
        let head = &assets.slider_head;
        self.circle(
            head,
            Some(3),
            self.curve.at(0.0),
            alpha,
            self.round.head,
            draws,
        );
        self.slider_ball(ending, draws);
    }

    /// What became of one of the marks of the slider.
    fn mark(&self, ix: usize, time: f32) -> Option<Outcome> {
        let judgement = match self.round.marks[ix]? {
            true => Judgement::Hit300,
            false => Judgement::Miss,
        };
        Some(Outcome { judgement, time })
    }

    fn slider_tick(&self, ix: usize, ending: f32, draws: &mut Vec<Draw>) {
        let Some(texture) = &self.assets.slider_tick else {
            return;
        };
        let time = MARKS[ix];
        let ahead = SPAN / 4.0 + if ix == 0 { PREEMPT * 0.66 } else { 200.0 };
        let appear = self.t - (time - ahead);
        let since = self.t - time;
        if appear <= 0.0 || since >= 150.0 {
            return;
        }
        let gone = progress(since, 150.0);
        let alpha = progress(appear, 150.0) * (1.0 - gone).powi(5) * ending;
        let pop = mix(0.5, 1.0, elastic_out_half(progress(appear, 600.0)));
        let grow = if self.round.marks[ix] == Some(true) {
            1.0 + 0.5 * ease_out(gone)
        } else {
            1.0
        };
        let at = self.curve.at(0.5);
        draws.push(Draw::Sprite(self.sprite(texture, at, pop * grow, alpha)));
    }

    /// The far end of the slider, with the arrow that sends the ball back.
    fn reverse_arrow(&self, ending: f32, draws: &mut Vec<Draw>) {
        let assets = self.assets;
        // It waits for the body to get there.
        let delay = if assets.options.snaking_sliders {
            PREEMPT / 3.0
        } else {
            0.0
        };
        let appear = self.t - (SLIDER - PREEMPT) - delay;
        let since = self.t - MARKS[1];
        // It goes away in the time of a span, at most.
        let leave = SPAN.min(300.0);
        if appear <= 0.0 || since >= leave {
            return;
        }
        let gone = ease_out(progress(since, leave));
        let left = (1.0 - gone) * ending;
        let at = self.curve.at(1.0);
        let alpha = progress(appear, FADE_IN) * left;
        let turn = self.mark(1, MARKS[1]);
        self.circle(&assets.slider_end, None, at, alpha, turn, draws);

        let mut rotation = self.curve.angle(1.0) + TAU / 2.0;
        let scale = if since >= 0.0 {
            match turn {
                Some(turn) if turn.is_hit() => 1.0 + 0.4 * gone,
                _ => 1.0,
            }
        } else {
            let beat = (self.t - (SLIDER - PREEMPT)) % 300.0 / 300.0;
            if assets.version > 1.0 {
                mix(1.3, 1.0, ease_out(beat))
            } else {
                rotation += mix(5.625, -5.625, beat).to_radians();
                mix(1.3, 1.0, beat)
            }
        };
        let alpha = progress(appear, 150.0) * left;
        let arrow = self.sprite(&assets.reverse_arrow, at, scale, alpha);
        draws.push(Draw::Sprite(arrow.rotated(rotation)));
    }

    fn follow_circle(&self, at: Point, ending: f32, draws: &mut Vec<Draw>) {
        let since_end = self.t - SLIDER_END;
        let (scale, alpha) = match self.round.follow {
            Follow::Never => return,
            // It breaks open when the ball is lost.
            Follow::LostAt(time) => {
                let gone = progress(self.t - time, 100.0);
                (mix(1.0, 2.0, gone), 1.0 - gone)
            }
            Follow::Since(_) if since_end >= 0.0 => {
                let leave = progress(since_end, 200.0);
                (mix(1.0, 0.8, ease_out(leave)), 1.0 - ease_in(leave))
            }
            Follow::Since(time) => {
                let since = self.t - time;
                let grow = mix(0.5, 1.0, ease_out(progress(since, 180.0)));
                // It gives a small jump at each tick and turn.
                let passed = |ix: &usize| self.t >= MARKS[*ix] && MARKS[*ix] > time;
                let jump = [2, 1, 0]
                    .iter()
                    .find(|ix| passed(ix))
                    .filter(|_| since >= 180.0)
                    .map_or(1.0, |ix| {
                        mix(1.1, 1.0, progress(self.t - MARKS[*ix], 200.0))
                    });
                (grow * jump, progress(since, 60.0))
            }
        };
        let ring = self
            .assets
            .frame(&self.assets.follow_circle, self.t - SLIDER);
        draws.push(Draw::Sprite(self.sprite(ring, at, scale, alpha * ending)));
    }

    fn slider_ball(&self, ending: f32, draws: &mut Vec<Draw>) {
        let assets = self.assets;
        let since = self.t - SLIDER;
        if since < 0.0 {
            return;
        }
        let at = self.curve.ball(self.t);
        self.follow_circle(at, ending, draws);
        if self.t < SLIDER_END {
            let speed = self.curve.length() / SPAN;
            let delay = (0.15 / speed * SIXTIETH).max(SIXTIETH);
            let frames = &assets.slider_ball;
            let ball = &frames[(since / delay) as usize % frames.len()];
            draws.push(Draw::Sprite(Sprite {
                rotation: self.curve.angle(ball_place(self.t)),
                flip: since > SPAN && assets.ball_flips,
                tint: assets.ball_tint.unwrap_or(self.color),
                ..self.sprite(ball, at, 1.0, 1.0)
            }));
        }
    }

    fn approach_circles(&self, draws: &mut Vec<Draw>) {
        let circles = CIRCLES.into_iter().zip(self.round.circles);
        let head = ((self.curve.at(0.0), SLIDER), self.round.head);
        for ((at, time), outcome) in circles.chain([head]).rev() {
            let appear = self.t - (time - PREEMPT);
            if appear <= 0.0 || outcome.is_some() {
                continue;
            }
            let alpha = 0.9 * progress(appear, (FADE_IN * 2.0).min(PREEMPT));
            let late = 1.0 - progress(self.t - time, 50.0);
            let scale = mix(4.0, 1.0, progress(appear, PREEMPT));
            let ring = self.sprite(&self.assets.approach_circle, at, scale, alpha * late);
            draws.push(Draw::Sprite(ring.tint(self.color)));
        }
    }

    /// The dotted line from one object to the next.
    fn follow_points(&self, draws: &mut Vec<Draw>) {
        let frames = &self.assets.follow_point;
        if frames.is_empty() {
            return;
        }
        let objects: Vec<(Point, f32)> = CIRCLES
            .into_iter()
            .chain([(self.curve.at(0.0), SLIDER)])
            .collect();
        for pair in objects.windows(2) {
            let ((from, start), (to, end)) = (pair[0], pair[1]);
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let distance = dx.hypot(dy);
            let mut place = 48.0;
            while place < distance - 32.0 {
                let part = place / distance;
                place += 32.0;
                let leave = start + part * (end - start);
                let since = self.t - (leave - 800.0);
                let gone = progress(self.t - leave, 400.0);
                if since <= 0.0 || gone >= 1.0 {
                    continue;
                }
                let arrive = ease_out(progress(since, 400.0));
                let at = between(from, to, part - 0.1 * (1.0 - arrive));
                let frame = self.assets.frame(frames, since);
                let alpha = progress(since, 400.0) * (1.0 - gone);
                let point = self.sprite(frame, at, mix(1.5, 1.0, arrive), alpha);
                draws.push(Draw::Sprite(point.rotated(dy.atan2(dx))));
            }
        }
    }

    fn judgements(&self, draws: &mut Vec<Draw>) {
        let circles = CIRCLES
            .into_iter()
            .map(|(at, _)| at)
            .zip(self.round.circles);
        let slider = (self.curve.at(0.0), self.round.slider);
        for (at, outcome) in circles.chain([slider]) {
            if let Some(Outcome { judgement, time }) = outcome {
                self.judgement(judgement, at, self.t - time, draws);
            }
        }
    }

    fn judgement(&self, kind: Judgement, at: Point, since: f32, draws: &mut Vec<Draw>) {
        let frames = self.assets.judgement(kind);
        if !(0.0..1600.0).contains(&since) || frames.is_empty() {
            return;
        }
        let is_300 = matches!(
            kind,
            Judgement::Hit300 | Judgement::Katu300 | Judgement::Geki
        );
        let particle = self.assets.particle_300.as_ref().filter(|_| is_300);
        if let Some(particle) = particle {
            self.particles(particle, at, since, draws);
        }
        let alpha = progress(since, 120.0) * (1.0 - progress(since - 500.0, 600.0));
        let frame = &frames[((since / SIXTIETH) as usize).min(frames.len() - 1)];
        if frames.len() > 1 && particle.is_none() {
            // Animations play as they are.
            draws.push(Draw::Sprite(self.sprite(frame, at, 1.0, alpha)));
            return;
        }
        if kind == Judgement::Miss {
            // It lands, tilts and falls.
            let tilt = mix(-8.6, 8.6, random(self.round.number as u32, 7)).to_radians();
            let fall = progress(since, 1100.0);
            let rotation =
                tilt * progress(since, 120.0) + tilt * ease_in(progress(since - 120.0, 980.0));
            let drop = if self.assets.version > 1.0 {
                mix(-5.0, 75.0, ease_in(fall)) * OBJECT_SCALE
            } else {
                0.0
            };
            let scale = mix(1.6, 1.0, ease_in(progress(since, 100.0)));
            let sprite = self.sprite(frame, (at.0, at.1 + drop), scale, alpha);
            draws.push(Draw::Sprite(sprite.rotated(rotation)));
            return;
        }
        let bounce = if since < 96.0 {
            mix(0.6, 1.1, since / 96.0)
        } else if since < 120.0 {
            1.1
        } else if since < 144.0 {
            mix(1.1, 0.9, (since - 120.0) / 24.0)
        } else {
            mix(0.95, 1.0, progress(since - 144.0, 24.0))
        };
        if particle.is_none() {
            draws.push(Draw::Sprite(self.sprite(frame, at, bounce, alpha)));
            return;
        }
        // With particles, it only grows slowly, after a flash of the other way.
        let scale = mix(0.9, 1.05, progress(since, 1100.0));
        draws.push(Draw::Sprite(self.sprite(frame, at, scale, alpha)));
        let flash = if since < 40.0 {
            0.5 * ease_out((since + 16.0) / 56.0)
        } else {
            0.5 * (1.0 - progress(since - 40.0, 300.0))
        };
        draws.push(Draw::Sprite(Sprite {
            additive: true,
            ..self.sprite(frame, at, bounce, flash)
        }));
    }

    /// 150 specks that fly out of a 300.
    fn particles(&self, texture: &Arc<Texture>, at: Point, since: f32, draws: &mut Vec<Draw>) {
        for n in 0..150 {
            let done = since / mix(1600.0 / 3.0, 1600.0, random(n, 1));
            if done >= 1.0 {
                continue;
            }
            let angle = random(n, 2) * TAU;
            let distance = random(n, 3) * 70.0 * done * OBJECT_SCALE;
            let at = (at.0 + angle.cos() * distance, at.1 + angle.sin() * distance);
            draws.push(Draw::Sprite(Sprite {
                additive: true,
                ..self.sprite(texture, at, 1.0, 1.0 - done)
            }));
        }
    }
}

/// From 0 to 1, always the same for the same numbers.
fn random(n: u32, salt: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297a_2d39);
    (x ^ (x >> 15)) as f32 / u32::MAX as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osu::install;
    use crate::osu::skin;
    use crate::preview::assets::{Options, Sources};
    use crate::preview::game::{Who, ROUND};
    use crate::preview::raster;

    #[test]
    fn slider_colors_go_from_shadow_to_border_to_track() {
        let colors = slider_colors([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0, 64.0);
        let at = |depth: f32| colors[(depth * 254.0) as usize + 1];
        assert!(at(0.04)[3] < 0.2);
        assert_eq!(at(0.13).map(|c| (c * 100.0) as u8), [100, 0, 0, 100]);
        let middle = at(0.99);
        assert!((middle[3] - 0.7).abs() < 0.01);
        assert!(middle[2] > at(0.25)[2], "lighter in the middle");
    }

    #[test]
    fn the_body_grows_along_the_curve() {
        let stage = Stage::new(512, 384);
        let filled = |body: &DepthMap| body.depth.iter().filter(|d| **d > 0).count();
        let sizes: Vec<_> = stage.bodies.iter().map(|b| filled(b)).collect();
        assert_eq!(sizes.len(), SNAKE_STEPS + 1);
        assert!(sizes.windows(2).all(|s| s[0] < s[1]));
    }

    #[test]
    fn pixels_and_points_match() {
        let stage = Stage::new(1000, 500);
        let at = stage.point(stage.place((100.0, 200.0)));
        assert!((at.0 - 100.0).abs() < 0.01 && (at.1 - 200.0).abs() < 0.01);
    }

    /// Draws some skins, to look at: `PREVIEW_OUT=<folder> cargo test
    /// draws_the_real_skins -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs osu! installed"]
    fn draws_the_real_skins() {
        let dir = install::find().expect("osu! installed");
        let options = Options::read(&dir);
        let out = std::env::var_os("PREVIEW_OUT").map(std::path::PathBuf::from);
        let stage = Stage::new(640, 480);
        for (ix, skin) in skin::list(&dir).unwrap().into_iter().enumerate() {
            let mix = skin::Mix::new(Some(Arc::new(skin)));
            let sources = Sources::of(&mix).expect("the mix has a base");
            let assets = Assets::load(&sources, mix.colors(), options);
            let mut game = Game::new(Who::Bot);
            let mut trail = Trail::new(game.cursor);
            let mut slowest = 0.0f64;
            while game.now < f64::from(ROUND) + 300.0 {
                game.advance(20.0, |game| trail.follow(game, &assets));
                let started = std::time::Instant::now();
                let draws = draw(&game, &trail, &assets, &stage);
                let image = raster::render(stage.width, stage.height, [0.05; 3], &draws);
                slowest = slowest.max(started.elapsed().as_secs_f64() * 1000.0);
                let ms = game.now as u32;
                let wanted = [840, 1140, 1500, 1960, 2340, 2500, 2680, 2840, 3140];
                if let Some(out) = out.as_ref().filter(|_| wanted.contains(&ms)) {
                    let mut image = image;
                    for p in image.pixels_mut() {
                        p.0.swap(0, 2);
                    }
                    image
                        .save(out.join(format!("{ix:02}-{ms:04}.png")))
                        .unwrap();
                }
            }
            println!("{ix:02} {:45} worst {slowest:.1} ms", sources.base.name);
        }
    }
}
