//! What each hit was worth, where it was, and the light it gives off.

use std::f32::consts::TAU;
use std::ops::Range;
use std::sync::Arc;

use crate::preview::assets::Judgement;
use crate::preview::motion::{ease_in, ease_out, mix, progress, Point};
use crate::preview::play::Outcome;
use crate::preview::raster::{Draw, Sprite, Texture};

use super::{random, Scene, JUDGEMENT_LIFE, SIXTIETH};

/// lazer's `DrawableOsuJudgement` lighting: it fades in over 200 ms, stays
/// 200 ms and fades out over 1000 ms, growing from 0.8 to 1.2 in 600 ms.
const LIGHTING_FADE_IN: f32 = 200.0;
const LIGHTING_HOLD: f32 = 200.0;
const LIGHTING_FADE_OUT: f32 = 1000.0;
const LIGHTING_GROW: f32 = 600.0;

impl Scene<'_> {
    /// The objects judged lately: from the first that may still show its
    /// judgement to the last on screen.
    fn judged_lately(&self) -> Range<usize> {
        let first = self.map.first_ending_after(self.now - JUDGEMENT_LIFE);
        first.min(self.in_view().end)..self.in_view().end
    }

    pub(super) fn judgements(&self, draws: &mut Vec<Draw>) {
        let judged = self.judged_lately();
        for ix in judged.clone() {
            let object = &self.map.objects[ix];
            let state = &self.play.states[ix];
            if let Some(head) = state.head.filter(|head| head.is_hit()) {
                self.lighting(ix, object.pos, head, draws);
            }
            if let Some(outcome) = state.outcome.filter(|o| o.is_hit() && !object.is_spinner()) {
                self.lighting(ix, object.end_pos, outcome, draws);
            }
        }
        for ix in judged {
            let object = &self.map.objects[ix];
            if let Some(Outcome { judgement, time }) = self.play.states[ix].outcome {
                // Shown where the object ends (lazer's `StackedEndPosition`).
                self.judgement(ix, judgement, object.end_pos, self.since(time), draws);
            }
        }
    }

    /// `lighting.png`, additive and in the combo's colour, under a hit.
    fn lighting(&self, ix: usize, at: Point, hit: Outcome, draws: &mut Vec<Draw>) {
        let since = self.since(hit.time);
        let lasts = LIGHTING_FADE_IN + LIGHTING_HOLD + LIGHTING_FADE_OUT;
        if !(0.0..lasts).contains(&since) {
            return;
        }
        let alpha = progress(since, LIGHTING_FADE_IN)
            * (1.0 - progress(since - LIGHTING_FADE_IN - LIGHTING_HOLD, LIGHTING_FADE_OUT));
        let scale = mix(0.8, 1.2, ease_out(progress(since, LIGHTING_GROW)));
        let light = self.sprite(&self.assets.hud.lighting, at, scale, alpha);
        draws.push(Draw::Sprite(Sprite {
            additive: true,
            ..light.tint(self.combo_color(ix))
        }));
    }

    fn judgement(&self, ix: usize, kind: Judgement, at: Point, since: f32, draws: &mut Vec<Draw>) {
        let frames = self.assets.judgement(kind);
        if !(0.0..JUDGEMENT_LIFE as f32).contains(&since) || frames.is_empty() {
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
            self.miss(ix, frame, at, since, alpha, draws);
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

    /// A miss lands, tilts and falls.
    fn miss(
        &self,
        ix: usize,
        frame: &Arc<Texture>,
        at: Point,
        since: f32,
        alpha: f32,
        draws: &mut Vec<Draw>,
    ) {
        let tilt = mix(-8.6, 8.6, random(ix as u32, 7)).to_radians();
        let fall = progress(since, 1100.0);
        let rotation =
            tilt * progress(since, 120.0) + tilt * ease_in(progress(since - 120.0, 980.0));
        let radius = self.map.rules.radius / 64.0;
        let drop = if self.assets.version > 1.0 {
            mix(-5.0, 75.0, ease_in(fall)) * radius
        } else {
            0.0
        };
        let scale = mix(1.6, 1.0, ease_in(progress(since, 100.0)));
        let sprite = self.sprite(frame, (at.0, at.1 + drop), scale, alpha);
        draws.push(Draw::Sprite(sprite.rotated(rotation)));
    }

    /// 150 specks that fly out of a 300.
    fn particles(&self, texture: &Arc<Texture>, at: Point, since: f32, draws: &mut Vec<Draw>) {
        let radius = self.map.rules.radius / 64.0;
        for n in 0..150 {
            let done = since / mix(1600.0 / 3.0, 1600.0, random(n, 1));
            if done >= 1.0 {
                continue;
            }
            let angle = random(n, 2) * TAU;
            let distance = random(n, 3) * 70.0 * done * radius;
            let at = (at.0 + angle.cos() * distance, at.1 + angle.sin() * distance);
            draws.push(Draw::Sprite(Sprite {
                additive: true,
                ..self.sprite(texture, at, 1.0, 1.0 - done)
            }));
        }
    }
}
