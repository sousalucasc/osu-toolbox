//! Hit circles, their numbers and approach circles, and the follow points
//! between them.

use crate::preview::assets::Circle;
use crate::preview::map::{Object, ObjectKind};
use crate::preview::motion::{between, ease_out, mix, progress, Point};
use crate::preview::play::Outcome;
use crate::preview::raster::{Color, Draw};

use super::Scene;

/// Numbers are drawn at this size of their image, on a circle's scale.
const NUMBER_SCALE: f32 = 0.8;
/// Follow points: the first is this far from the object it leaves, then one
/// every `FOLLOW_POINT_SPACING`, none closer than that to the next object.
const FOLLOW_POINT_START: f32 = 48.0;
const FOLLOW_POINT_SPACING: f32 = 32.0;
/// Each point shows up this long before the cursor should pass it, and takes
/// as long again to go.
const FOLLOW_POINT_AHEAD: f64 = 800.0;
const FOLLOW_POINT_FADE: f32 = 400.0;

/// What became of a circle: how large and how visible it still is.
struct Fate {
    scale: f32,
    fade: f32,
    number_scale: f32,
    number_fade: f32,
}

impl Fate {
    const UNTOUCHED: Self = Self {
        scale: 1.0,
        fade: 1.0,
        number_scale: 1.0,
        number_fade: 1.0,
    };
}

/// One circle as it is drawn: a hit circle, a slider's head, tail or turn.
pub(super) struct CircleDraw<'c> {
    pub circle: &'c Circle,
    pub at: Point,
    pub color: Color,
    /// The combo number on it, if any.
    pub number: Option<usize>,
    pub alpha: f32,
    pub outcome: Option<Outcome>,
}

impl Scene<'_> {
    /// Every object, the later ones first so that they go below.
    pub(super) fn objects(&self, draws: &mut Vec<Draw>) {
        for ix in self.in_view().rev() {
            let object = &self.map.objects[ix];
            match &object.kind {
                ObjectKind::Circle => self.hit_circle(ix, object, draws),
                ObjectKind::Slider(slider) => self.slider(ix, object, slider, draws),
                // Spinners are drawn here, in their place among the objects.
                ObjectKind::Spinner(_) => {}
            }
        }
    }

    /// How much an object has faded in.
    pub(super) fn fade_in(&self, object: &Object) -> f32 {
        let appear = self.since(object.start - self.map.rules.preempt);
        progress(appear, self.map.rules.fade_in as f32)
    }

    fn hit_circle(&self, ix: usize, object: &Object, draws: &mut Vec<Draw>) {
        let alpha = self.fade_in(object);
        if alpha <= 0.0 {
            return;
        }
        self.circle(
            CircleDraw {
                circle: &self.assets.hit_circle,
                at: object.pos,
                color: self.combo_color(ix),
                number: Some(object.number),
                alpha,
                outcome: self.play.states[ix].outcome,
            },
            draws,
        );
    }

    /// A hit circle bursts; a missed one just goes away.
    fn fate(&self, outcome: Option<Outcome>) -> Fate {
        let since = outcome.map_or(-1.0, |o| self.since(o.time));
        if since < 0.0 {
            return Fate::UNTOUCHED;
        }
        if !outcome.is_some_and(Outcome::is_hit) {
            let fade = 1.0 - progress(since, 100.0);
            return Fate {
                fade,
                number_fade: fade,
                ..Fate::UNTOUCHED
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

    pub(super) fn circle(&self, circle: CircleDraw, draws: &mut Vec<Draw>) {
        let fate = self.fate(circle.outcome);
        let fade = circle.alpha * fate.fade;
        if fade <= 0.0 {
            return;
        }
        let base = self.sprite(&circle.circle.base, circle.at, fate.scale, fade);
        draws.push(Draw::Sprite(base.tint(circle.color)));
        let overlay = |draws: &mut Vec<Draw>| {
            if let Some(overlay) = &circle.circle.overlay {
                let sprite = self.sprite(overlay, circle.at, fate.scale, fade);
                draws.push(Draw::Sprite(sprite));
            }
        };
        let number = |draws: &mut Vec<Draw>| {
            if let Some(number) = circle.number {
                let alpha = circle.alpha * fate.number_fade;
                self.number(number, circle.at, fate.number_scale, alpha, draws);
            }
        };
        if self.assets.overlay_above_number {
            number(draws);
            overlay(draws);
        } else {
            overlay(draws);
            number(draws);
        }
    }

    /// A combo number of any length, its digits centred on `at` and moved
    /// onto each other by `HitCircleOverlap` (lazer's `LegacySpriteText`).
    fn number(&self, number: usize, at: Point, scale: f32, alpha: f32, draws: &mut Vec<Draw>) {
        if alpha <= 0.0 {
            return;
        }
        let numbers = &self.assets.numbers;
        let overlap = self.assets.number_overlap;
        let width_of = |digit: usize| numbers[digit].as_ref().map_or(0.0, |d| d.width());
        let count = decimal_digits(number).count() as f32;
        let widths: f32 = decimal_digits(number).map(width_of).sum();
        // In the images' own pixels.
        let total = widths - overlap * (count - 1.0);
        // From pixels of the digits' images to osu! pixels.
        let to_osu = NUMBER_SCALE * scale * self.map.rules.radius / 64.0;
        let mut x = -total / 2.0;
        for digit in decimal_digits(number) {
            let width = width_of(digit);
            if let Some(image) = &numbers[digit] {
                let centre = (at.0 + (x + width / 2.0) * to_osu, at.1);
                draws.push(Draw::Sprite(self.sprite(
                    image,
                    centre,
                    NUMBER_SCALE * scale,
                    alpha,
                )));
            }
            x += width - overlap;
        }
    }

    /// Above every object, the earliest on top.
    pub(super) fn approach_circles(&self, draws: &mut Vec<Draw>) {
        let preempt = self.map.rules.preempt as f32;
        let fade_in = self.map.rules.fade_in as f32;
        for ix in self.in_view().rev() {
            let object = &self.map.objects[ix];
            let state = &self.play.states[ix];
            if object.is_spinner() || state.outcome.is_some() || state.head.is_some() {
                continue;
            }
            let appear = self.since(object.start) + preempt;
            if appear <= 0.0 {
                continue;
            }
            let alpha = 0.9 * progress(appear, (fade_in * 2.0).min(preempt));
            let late = 1.0 - progress(self.since(object.start), 50.0);
            let scale = mix(4.0, 1.0, progress(appear, preempt));
            let ring = self.sprite(
                &self.assets.approach_circle,
                object.pos,
                scale,
                alpha * late,
            );
            draws.push(Draw::Sprite(ring.tint(self.combo_color(ix))));
        }
    }

    /// The dotted lines from each object to the next one in its combo.
    pub(super) fn follow_points(&self, draws: &mut Vec<Draw>) {
        if self.assets.follow_point.is_empty() {
            return;
        }
        let objects = &self.map.objects;
        // A line lasts from before its first object ends to after the next
        // one starts.
        let first = self
            .map
            .first_ending_after(self.now - f64::from(FOLLOW_POINT_FADE))
            .saturating_sub(1);
        let last = objects.partition_point(|o| o.start <= self.now + FOLLOW_POINT_AHEAD);
        for ix in first..last.min(objects.len().saturating_sub(1)) {
            let (from, to) = (&objects[ix], &objects[ix + 1]);
            let same_combo = from.combo == to.combo && to.number > 1;
            if same_combo && !from.is_spinner() && !to.is_spinner() {
                self.follow_line(from, to, draws);
            }
        }
    }

    fn follow_line(&self, from: &Object, to: &Object, draws: &mut Vec<Draw>) {
        let (start, end) = (from.end_pos, to.pos);
        let (dx, dy) = (end.0 - start.0, end.1 - start.1);
        let distance = dx.hypot(dy);
        let rotation = dy.atan2(dx);
        let duration = to.start - from.end;
        let mut place = FOLLOW_POINT_START;
        while place < distance - FOLLOW_POINT_SPACING {
            let part = place / distance;
            place += FOLLOW_POINT_SPACING;
            let passes = from.end + f64::from(part) * duration;
            let since = self.since(passes - FOLLOW_POINT_AHEAD);
            let gone = progress(self.since(passes), FOLLOW_POINT_FADE);
            if since <= 0.0 || gone >= 1.0 {
                continue;
            }
            let arrive = ease_out(progress(since, FOLLOW_POINT_FADE));
            let at = between(start, end, part - 0.1 * (1.0 - arrive));
            let frame = self.assets.frame(&self.assets.follow_point, since);
            let alpha = progress(since, FOLLOW_POINT_FADE) * (1.0 - gone);
            let point = self.sprite(frame, at, mix(1.5, 1.0, arrive), alpha);
            draws.push(Draw::Sprite(point.rotated(rotation)));
        }
    }
}

/// The digits of `number`, the first one first.
fn decimal_digits(number: usize) -> impl Iterator<Item = usize> {
    let mut place = 1;
    while number / place >= 10 {
        place *= 10;
    }
    let places = std::iter::successors(Some(place), |place| (*place >= 10).then(|| place / 10));
    places.map(move |place| number / place % 10)
}
