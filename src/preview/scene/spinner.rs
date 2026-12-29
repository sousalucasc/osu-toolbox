//! Spinners, old and new style, with their texts and counters.
//!
//! Places and timings are lazer's copy of stable (`LegacySpinner`,
//! `LegacyOldStyleSpinner`, `LegacyNewStyleSpinner`): stable draws spinners
//! on the screen, not the playfield, so the numbers are in screen units.

use std::f32::consts::TAU;

use crate::preview::assets::spinner::{NewSpinner, OldSpinner, SpinnerStyle};
use crate::preview::map::{Object, Spinner};
use crate::preview::motion::{ease_out, mix, progress, Point};
use crate::preview::raster::{Crop, Draw, Sprite};

use super::hud::TextBuffer;
use super::stage::{Origin, STABLE_SCALE};
use super::{random, Scene};

/// Stable's spinner numbers count from 16 above its playfield, which is
/// 45 - 16 from the top of its 640x480 screen (`SPINNER_TOP_OFFSET`).
const TOP: f32 = 29.0 * STABLE_SCALE;
/// The middle of the spinner: 397 of 768, as the wiki says.
const CENTRE: Point = (512.0, TOP + 219.0 * STABLE_SCALE);
/// The texts, by the y of their centre.
const CLEAR_Y: f32 = TOP + 115.0 * STABLE_SCALE;
const SPIN_Y: f32 = TOP + 335.0 * STABLE_SCALE;
const BONUS_Y: f32 = TOP + 299.0 * STABLE_SCALE;
/// The RPM box's top left and the counter's top right; both start this much
/// lower and move up as the spinner fades in.
const RPM_BOX: Point = (512.0 - 87.0 * STABLE_SCALE, 445.0 * STABLE_SCALE);
const RPM_TEXT: Point = (512.0 + 80.0 * STABLE_SCALE, 448.0 * STABLE_SCALE);
const RPM_HIDDEN_BELOW: f32 = 50.0 * STABLE_SCALE;
/// The approach circle shrinks from this size to `APPROACH_END`.
const APPROACH_START: f32 = 1.86;
const APPROACH_END: f32 = 0.1;
/// The metre's full height, of its 1024x692 image, in 10 bars.
const METRE_HEIGHT: f32 = 692.0;
const METRE_BARS: f32 = 10.0;
/// The new style's glow (`LegacyNewStyleSpinner.glowColour`).
const GLOW: [f32; 3] = [3.0 / 255.0, 151.0 / 255.0, 1.0];
/// How long a spinner takes to go once it is over (`DrawableSpinner`).
const FADE_OUT: f32 = 160.0;

/// How far a spinner has come at this moment.
struct Spun {
    /// Its whole turns, as a fraction: 2.5 is two and a half.
    turns: f32,
    /// 0 to 1: how much of what it needs is done.
    progress: f32,
    /// Since it started, in ms; below zero before.
    since_start: f32,
    duration: f32,
}

impl Spun {
    /// When the spinner had turned `turns`, as ms since it started,
    /// supposing it turned at an even speed (the bot does).
    fn since_start_at(&self, turns: f32) -> f32 {
        if self.turns <= 0.0 {
            return f32::INFINITY;
        }
        turns / self.turns * self.since_start.clamp(0.0, self.duration)
    }

    /// Turns a minute, on average since the start.
    fn per_minute(&self) -> f32 {
        let minutes = self.since_start.clamp(0.0, self.duration) / 60_000.0;
        if minutes <= 0.0 {
            0.0
        } else {
            self.turns / minutes
        }
    }
}

impl Scene<'_> {
    /// Black over the background while a spinner shows, if the skin asks for
    /// it (`SpinnerFadePlayfield`).
    pub(super) fn spinner_fade(&self, draws: &mut Vec<Draw>) {
        if !self.assets.spinner.fades_playfield {
            return;
        }
        for ix in self.in_view() {
            let object = &self.map.objects[ix];
            if object.is_spinner() {
                let alpha = self.spinner_alpha(object);
                if alpha > 0.0 {
                    draws.push(Draw::Sprite(self.cover([0.0; 3], alpha)));
                }
            }
        }
    }

    /// Fades in before the start as a circle does, and goes once over.
    fn spinner_alpha(&self, object: &Object) -> f32 {
        let fade_in = self.fade_in(object);
        let gone = progress(self.since(object.end), FADE_OUT);
        fade_in * (1.0 - gone)
    }

    pub(super) fn spinner(
        &self,
        ix: usize,
        object: &Object,
        spinner: &Spinner,
        draws: &mut Vec<Draw>,
    ) {
        let alpha = self.spinner_alpha(object);
        if alpha <= 0.0 {
            return;
        }
        let spun = self.spun(ix, object, spinner);
        let rotation = spun.turns * TAU;
        match &self.assets.spinner.style {
            SpinnerStyle::Old(old) => self.old_spinner(ix, old, &spun, rotation, alpha, draws),
            SpinnerStyle::New(new) => self.new_spinner(new, object, &spun, rotation, alpha, draws),
        }
        self.spinner_approach(&spun, alpha, draws);
        self.spinner_texts(spinner, &spun, alpha, draws);
    }

    fn spun(&self, ix: usize, object: &Object, spinner: &Spinner) -> Spun {
        let turns = self.play.states[ix].spin;
        let needed = spinner.half_spins_required;
        let progress = if needed == 0 {
            1.0
        } else {
            ((turns * 2.0).floor() / needed as f32).min(1.0)
        };
        Spun {
            turns,
            progress,
            since_start: self.since(object.start),
            duration: (object.end - object.start) as f32,
        }
    }

    fn old_spinner(
        &self,
        ix: usize,
        old: &OldSpinner,
        spun: &Spun,
        rotation: f32,
        alpha: f32,
        draws: &mut Vec<Draw>,
    ) {
        let stage = self.stage;
        if let Some(background) = &old.background {
            let sprite = stage.sprite(background, CENTRE, Origin::Centre, 1.0, alpha);
            draws.push(Draw::Sprite(
                sprite.tint(self.assets.spinner.background_color),
            ));
        }
        let circle = stage.sprite(&old.circle, CENTRE, Origin::Centre, 1.0, alpha);
        draws.push(Draw::Sprite(circle.rotated(rotation)));
        if let Some(metre) = &old.metre {
            let shown = self.metre_bars(ix, spun.progress) / METRE_BARS * METRE_HEIGHT;
            let cut = (METRE_HEIGHT - shown) / metre.height();
            if shown > 0.0 {
                let sprite = stage.sprite(metre, (0.0, TOP), Origin::TopLeft, 1.0, alpha);
                draws.push(Draw::Sprite(Sprite {
                    crop: Crop {
                        keep_width: 1.0,
                        cut_top: cut,
                    },
                    ..sprite
                }));
            }
        }
    }

    /// How many of the metre's 10 bars light up. Unless the skin says
    /// `SpinnerNoBlink`, the next bar blinks on now and then, more often
    /// the closer it is (`LegacyOldStyleSpinner.getMetreHeight`).
    fn metre_bars(&self, ix: usize, progress: f32) -> f32 {
        let blinks = !self.assets.spinner.metre_never_blinks;
        let mut percent = progress * 100.0;
        if blinks {
            percent = percent.min(99.0);
        }
        let mut bars = (percent as u32 / 10) as f32;
        let frame = (self.now / f64::from(super::SIXTIETH)) as u32;
        let chance = (percent as u32 % 10) as f32 / 10.0;
        if blinks && random(frame, ix as u32) < chance {
            bars += 1.0;
        }
        bars
    }

    fn new_spinner(
        &self,
        new: &NewSpinner,
        object: &Object,
        spun: &Spun,
        rotation: f32,
        alpha: f32,
        draws: &mut Vec<Draw>,
    ) {
        let stage = self.stage;
        // Grows as it fills up.
        let scale = 0.8 + ease_out(spun.progress) * 0.2;
        let layer = |texture, turn: f32, alpha: f32| {
            stage
                .sprite(texture, CENTRE, Origin::Centre, scale, alpha)
                .rotated(turn)
        };
        if let Some(glow) = &new.glow {
            let gone = progress(self.since(object.end), 300.0);
            let sprite = layer(glow, 0.0, alpha * spun.progress * (1.0 - gone));
            draws.push(Draw::Sprite(Sprite {
                additive: true,
                ..sprite.tint(GLOW)
            }));
        }
        // The top turns half as fast as the middle, the bottom a third of
        // that.
        let top = rotation * 0.5;
        draws.push(Draw::Sprite(layer(&new.bottom, top / 3.0, alpha)));
        draws.push(Draw::Sprite(layer(&new.top, top, alpha)));
        draws.push(Draw::Sprite(layer(&new.middle2, rotation, alpha)));
        // Turns red over the spinner's time.
        let red = progress(spun.since_start, spun.duration);
        let middle = layer(&new.middle, 0.0, alpha).tint([1.0, 1.0 - red, 1.0 - red]);
        draws.push(Draw::Sprite(middle));
    }

    /// Shrinks over the spinner's time.
    fn spinner_approach(&self, spun: &Spun, alpha: f32, draws: &mut Vec<Draw>) {
        let shrunk = progress(spun.since_start, spun.duration);
        if shrunk >= 1.0 {
            return;
        }
        let scale = mix(APPROACH_START, APPROACH_END, shrunk);
        let texture = &self.assets.spinner.approach_circle;
        let sprite = self
            .stage
            .sprite(texture, CENTRE, Origin::Centre, scale, alpha);
        draws.push(Draw::Sprite(sprite));
    }

    fn spinner_texts(&self, spinner: &Spinner, spun: &Spun, alpha: f32, draws: &mut Vec<Draw>) {
        let assets = &self.assets.spinner;
        let fade_in = self.map.rules.fade_in as f32;
        let stage = self.stage;
        // "Spin!" comes in during the second half of the fade in, and goes
        // after the first full turn, or before the end.
        if let Some(spin) = &assets.spin {
            let shown = progress(spun.since_start + fade_in / 2.0, fade_in / 2.0);
            let first_turn = spun.since_start_at(1.0);
            let after_turn = 1.0 - progress(spun.since_start - first_turn, 300.0);
            let near_end = spun.duration.min(400.0);
            let before_end =
                1.0 - progress(spun.since_start - (spun.duration - near_end), near_end);
            let spin_alpha = shown * after_turn.min(before_end);
            if spin_alpha > 0.0 {
                let at = (CENTRE.0, SPIN_Y);
                draws.push(Draw::Sprite(stage.sprite(
                    spin,
                    at,
                    Origin::Centre,
                    1.0,
                    spin_alpha,
                )));
            }
        }
        self.spinner_clear(spinner, spun, draws);
        self.spinner_bonus(spinner, spun, draws);
        // The RPM box and its number rise into place as the spinner fades in.
        let rise = ease_out(progress(spun.since_start + fade_in, fade_in));
        let lower = RPM_HIDDEN_BELOW * (1.0 - rise);
        if let Some(rpm) = &assets.rpm {
            let at = (RPM_BOX.0, RPM_BOX.1 + lower);
            draws.push(Draw::Sprite(stage.sprite(
                rpm,
                at,
                Origin::TopLeft,
                1.0,
                alpha,
            )));
        }
        let mut text = TextBuffer::new();
        text.number(spun.per_minute() as u64);
        let at = (RPM_TEXT.0, RPM_TEXT.1 + lower);
        let font = &self.assets.hud.score_font;
        self.text(
            font,
            text.as_str(),
            (at, Origin::TopRight),
            0.9,
            alpha,
            draws,
        );
    }

    /// "Clear!" once enough is spun: it comes in large, shrinks past its
    /// size and settles, then goes at the end.
    fn spinner_clear(&self, spinner: &Spinner, spun: &Spun, draws: &mut Vec<Draw>) {
        let Some(clear) = &self.assets.spinner.clear else {
            return;
        };
        if spun.progress < 1.0 {
            return;
        }
        let needed = spinner.half_spins_required as f32 / 2.0;
        let done_at = spun.since_start_at(needed).min(spun.duration - 400.0);
        let since = spun.since_start - done_at;
        if since < 0.0 {
            return;
        }
        let scale = if since < 240.0 {
            mix(2.0, 0.8, ease_out(since / 240.0))
        } else {
            mix(0.8, 1.0, progress(since - 240.0, 160.0))
        };
        let shown = ease_out(progress(since, 400.0));
        let gone = progress(spun.since_start - (spun.duration - 50.0), 50.0);
        let at = (CENTRE.0, CLEAR_Y);
        let sprite = self
            .stage
            .sprite(clear, at, Origin::Centre, scale, shown * (1.0 - gone));
        draws.push(Draw::Sprite(sprite));
    }

    /// The bonus so far, popping at each bonus turn and fading.
    fn spinner_bonus(&self, spinner: &Spinner, spun: &Spun, draws: &mut Vec<Draw>) {
        let halves = (spun.turns * 2.0).floor() as u32;
        let after = spinner.bonus_after();
        if halves <= after {
            return;
        }
        let bonuses = (halves - after) / 2;
        if bonuses == 0 {
            return;
        }
        let last_bonus_turns = (after + 2 * bonuses) as f32 / 2.0;
        let since = spun.since_start - spun.since_start_at(last_bonus_turns);
        let faded = ease_out(progress(since, 800.0));
        if faded >= 1.0 || since < 0.0 {
            return;
        }
        let mut text = TextBuffer::new();
        text.number(u64::from(bonuses) * 1000);
        let scale = mix(2.0, 1.28, faded);
        let font = &self.assets.hud.score_font;
        let at = (CENTRE.0, BONUS_Y);
        self.text(
            font,
            text.as_str(),
            (at, Origin::Centre),
            scale,
            1.0 - faded,
            draws,
        );
    }
}
