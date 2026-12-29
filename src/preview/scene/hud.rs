//! What is drawn over the playfield: health bar, score, accuracy, combo,
//! key overlay, combo bursts, countdown and the breaks' pass or fail.
//!
//! Places are lazer's copy of stable's HUD (`LegacyHealthDisplay`,
//! `LegacyScoreCounter`, `LegacyAccuracyCounter`, `LegacyDefaultComboCounter`,
//! `LegacyKeyCounterDisplay`) and the wiki's Skinning/Interface page, in
//! screen units.

use std::fmt::{self, Write};
use std::sync::Arc;

use crate::osu::beatmap::Break;
use crate::preview::assets::hud::{place_text, text_height, FontImages, HealthBar};
use crate::preview::map::ObjectKind;
use crate::preview::motion::{ease_in, ease_out, mix, progress, Point};
use crate::preview::raster::{Color, Crop, Draw, Sprite, Texture};

use super::stage::{Origin, SCREEN, STABLE_SCALE};
use super::{random, Scene};

/// Health below this is the danger zone (`LegacyHealthDisplay.epic_cutoff`).
const HEALTH_DANGER: f64 = 0.5;
const HEALTH_CRITICAL: f64 = 0.2;
/// Where the fill starts: with a marker, and without (wiki: (12,12) and
/// (5,16); lazer's numbers are these, from stable's 640x480).
const NEW_FILL: Point = (7.5 * STABLE_SCALE, 7.8 * STABLE_SCALE);
const OLD_FILL: Point = (3.0 * STABLE_SCALE, 10.0 * STABLE_SCALE);
/// The score sits in the top right corner this far from the edge, at this
/// size; the accuracy under it.
const SCORE_MARGIN: f32 = 10.0;
const SCORE_SCALE: f32 = 0.96;
const ACCURACY_MARGIN: Point = (17.0, 9.0);
const ACCURACY_SCALE: f32 = 0.6 * 0.96;
/// The combo sits in the bottom left corner.
const COMBO_MARGIN: f32 = 10.0;
const COMBO_SCALE: f32 = 1.28;
/// A copy of the new combo pops out this large and fades from this alpha;
/// the combo itself only counts up once it is nearly done.
const COMBO_POP: f32 = 1.56;
const COMBO_POP_ALPHA: f32 = 0.6;
const COMBO_POP_TIME: f32 = 300.0;
const COMBO_COUNT_DELAY: f32 = COMBO_POP_TIME - 140.0;
const COMBO_BUMP_TIME: f32 = 100.0;
/// The key overlay: its background's top at 320 of 768, the keys 46 tall
/// with 1.2 between them, in the middle of a column 46 wide at the right.
const KEYS_TOP: f32 = 384.0 - 40.0 * STABLE_SCALE;
const KEYS_FIRST: f32 = 7.35;
const KEY_SIZE: f32 = 46.0;
const KEY_GAP: f32 = 1.2;
/// A pressed key shrinks to this over this long.
const KEY_PRESSED_SCALE: f32 = 0.8;
const KEY_TRANSITION: f32 = 160.0;
/// The top two keys light up yellow, the bottom two pink.
const KEY_TOP_COLOR: Color = [1.0, 222.0 / 255.0, 0.0];
const KEY_BOTTOM_COLOR: Color = [248.0 / 255.0, 0.0, 158.0 / 255.0];
/// How tall the counts on the keys are.
const KEY_COUNT_HEIGHT: f32 = 20.0;
/// A combo burst slides in, stays, then fades out.
const BURST_IN: f32 = 700.0;
const BURST_FADE_FROM: f32 = 1000.0;
const BURST_FADE: f32 = 700.0;
const BURST_LIFE: f32 = BURST_FADE_FROM + BURST_FADE;
/// The combo changes we look back on: as long as a burst lasts.
const COMBO_MEMORY: f64 = BURST_LIFE as f64;
/// Pass or fail shows in the middle of a break at least this long, for
/// this long, blinking at first.
const SECTION_SHORTEST_BREAK: f64 = 2000.0;
const SECTION_TIME: f32 = 1000.0;
const SECTION_BLINKS: f32 = 400.0;
const SECTION_FADE: f32 = 200.0;

/// Text written without allocating, for the numbers of the HUD.
pub(super) struct TextBuffer {
    bytes: [u8; 32],
    len: usize,
}

impl TextBuffer {
    pub fn new() -> Self {
        Self {
            bytes: [0; 32],
            len: 0,
        }
    }

    pub fn number(&mut self, number: u64) {
        let _ = write!(self, "{number}");
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

impl Write for TextBuffer {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.len + text.len();
        if end > self.bytes.len() {
            return Err(fmt::Error);
        }
        self.bytes[self.len..end].copy_from_slice(text.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// The latest times the combo went up, newest first.
pub(super) struct ComboGains {
    times: [f64; 256],
    len: usize,
}

impl ComboGains {
    fn newest(&self) -> &[f64] {
        &self.times[..self.len]
    }

    fn add(&mut self, time: f64) {
        if self.len < self.times.len() {
            self.times[self.len] = time;
            self.len += 1;
        }
    }
}

/// Which milestone combo a burst is: 30, 60, 100, then every 50 (wiki,
/// Gameplay/Combo milestone).
pub(super) fn burst_number(combo: u32) -> Option<u32> {
    match combo {
        30 => Some(0),
        60 => Some(1),
        100.. if combo % 50 == 0 => Some(2 + (combo - 100) / 50),
        _ => None,
    }
}

/// How often `key` was pressed and its last press. The bot taps K1 and K2
/// in turn, K1 first; the mouse buttons are never pressed.
fn key_presses(presses: &[(f64, f64)], key: usize) -> (usize, Option<(f64, f64)>) {
    if key >= 2 {
        return (0, None);
    }
    let count = presses.iter().skip(key).step_by(2).count();
    let last = presses
        .iter()
        .enumerate()
        .rev()
        .find(|(ix, _)| ix % 2 == key)
        .map(|(_, press)| *press);
    (count, last)
}

/// The color of the newer health bar's fill and marker by health: white,
/// darkening towards black under half, then red when critical
/// (`LegacyHealthDisplay.getFillColour`).
fn fill_color(hp: f64) -> Color {
    if hp < HEALTH_CRITICAL {
        let red = ((HEALTH_CRITICAL - hp) / HEALTH_CRITICAL) as f32;
        [red, 0.0, 0.0]
    } else if hp < HEALTH_DANGER {
        let dark = ((HEALTH_DANGER - hp) / HEALTH_DANGER) as f32;
        [1.0 - dark; 3]
    } else {
        [1.0; 3]
    }
}

impl Scene<'_> {
    /// Text of the score or combo font: its `origin` at `at`, in screen
    /// units.
    pub(super) fn text(
        &self,
        font: &FontImages,
        text: &str,
        (at, origin): (Point, Origin),
        scale: f32,
        alpha: f32,
        draws: &mut Vec<Draw>,
    ) {
        self.text_with(font, text, at, origin, scale, |sprite| {
            draws.push(Draw::Sprite(Sprite {
                alpha: sprite.alpha * alpha,
                ..sprite
            }))
        });
    }

    /// Calls `each` with each image of the text, placed.
    fn text_with(
        &self,
        font: &FontImages,
        text: &str,
        at: Point,
        origin: Origin,
        scale: f32,
        mut each: impl FnMut(Sprite),
    ) {
        let width = place_text(font, text, |_, _| {});
        let height = text_height(font);
        let (share_x, share_y) = match origin {
            Origin::Centre => (0.5, 0.5),
            Origin::TopLeft => (0.0, 0.0),
            Origin::TopRight => (1.0, 0.0),
            Origin::BottomLeft => (0.0, 1.0),
            Origin::BottomRight => (1.0, 1.0),
        };
        let left = at.0 - share_x * width * scale;
        let top = at.1 - share_y * height * scale;
        place_text(font, text, |glyph, x| {
            let corner = (left + x * scale, top);
            each(
                self.stage
                    .sprite(glyph, corner, Origin::TopLeft, scale, 1.0),
            );
        });
    }

    /// The health bar, the score, the accuracy and the combo.
    pub(super) fn hud(&self, shown_hp: f64, gains: &ComboGains, draws: &mut Vec<Draw>) {
        self.health_bar(shown_hp, draws);
        self.score(draws);
        self.combo(gains, draws);
    }

    fn health_bar(&self, shown_hp: f64, draws: &mut Vec<Draw>) {
        let bar = &self.assets.hud.health;
        let stage = self.stage;
        draws.push(Draw::Sprite(stage.sprite(
            &bar.background,
            (0.0, 0.0),
            Origin::TopLeft,
            1.0,
            1.0,
        )));
        let fill = self.assets.frame(&bar.fill, self.now as f32);
        let corner = if bar.new_style() { NEW_FILL } else { OLD_FILL };
        let shown = shown_hp.clamp(0.0, 1.0) as f32;
        let mut sprite = Sprite {
            crop: Crop {
                keep_width: shown,
                cut_top: 0.0,
            },
            ..stage.sprite(fill, corner, Origin::TopLeft, 1.0, 1.0)
        };
        if bar.new_style() {
            sprite.tint = fill_color(shown_hp);
        }
        if shown > 0.0 {
            draws.push(Draw::Sprite(sprite));
        }
        let end = (corner.0 + fill.width() * shown, corner.1);
        draws.push(Draw::Sprite(self.health_marker(bar, end, fill, shown_hp)));
    }

    /// Where the fill ends: the marker, or the ki for how much health is
    /// left.
    fn health_marker(&self, bar: &HealthBar, end: Point, fill: &Arc<Texture>, hp: f64) -> Sprite {
        if let Some(marker) = &bar.marker {
            let at = (end.0, end.1 + fill.height() / 2.0);
            let sprite = self.stage.sprite(marker, at, Origin::Centre, 1.0, 1.0);
            return Sprite {
                additive: hp >= HEALTH_DANGER,
                ..sprite.tint(fill_color(hp))
            };
        }
        let ki = if hp < HEALTH_CRITICAL {
            &bar.ki_danger2
        } else if hp < HEALTH_DANGER {
            &bar.ki_danger
        } else {
            &bar.ki
        };
        self.stage.sprite(ki, end, Origin::Centre, 1.0, 1.0)
    }

    /// The score, 8 digits at least, and the accuracy under it.
    fn score(&self, draws: &mut Vec<Draw>) {
        let font = &self.assets.hud.score_font;
        let score = &self.play.score;
        let mut text = TextBuffer::new();
        let _ = write!(text, "{:08}", score.score);
        let right = SCREEN.0 - SCORE_MARGIN;
        self.text(
            font,
            text.as_str(),
            ((right, 0.0), Origin::TopRight),
            SCORE_SCALE,
            1.0,
            draws,
        );

        let mut text = TextBuffer::new();
        // Floored to two decimals, as lazer shows it.
        let percent = (f64::from(score.accuracy()) * 10_000.0).floor() / 100.0;
        let _ = write!(text, "{percent:.2}%");
        let top = text_height(font) * SCORE_SCALE + ACCURACY_MARGIN.1;
        let at = (SCREEN.0 - ACCURACY_MARGIN.0, top);
        self.text(
            font,
            text.as_str(),
            (at, Origin::TopRight),
            ACCURACY_SCALE,
            1.0,
            draws,
        );
    }

    /// The combo in the bottom left corner. When it goes up, a large copy
    /// of the new number pops out and fades, and the number itself catches
    /// up near the end of it with a small bump (`LegacyDefaultComboCounter`).
    fn combo(&self, gains: &ComboGains, draws: &mut Vec<Draw>) {
        let combo = self.play.score.combo;
        if combo == 0 {
            return;
        }
        let font = &self.assets.hud.combo_font;
        let height = text_height(font);
        if height <= 0.0 {
            return;
        }
        let since = gains
            .newest()
            .first()
            .map_or(f32::INFINITY, |time| self.since(*time));
        let shown = if since < COMBO_COUNT_DELAY {
            combo - 1
        } else {
            combo
        };
        let bump_at = since - COMBO_COUNT_DELAY;
        let bump = if bump_at < COMBO_BUMP_TIME / 2.0 {
            mix(1.0, 1.1, ease_in(progress(bump_at, COMBO_BUMP_TIME / 2.0)))
        } else {
            mix(
                1.1,
                1.0,
                ease_out(progress(
                    bump_at - COMBO_BUMP_TIME / 2.0,
                    COMBO_BUMP_TIME / 2.0,
                )),
            )
        };
        // The text grows and shrinks about a point under its middle line.
        let top = SCREEN.1 - COMBO_MARGIN - height * COMBO_SCALE;
        let pivot_y = 0.625 * height + 9.0;
        let scaled_about = |pivot_x: f32, scale: f32| {
            let pivot = (
                COMBO_MARGIN + pivot_x * COMBO_SCALE,
                top + pivot_y * COMBO_SCALE,
            );
            let corner = (
                pivot.0 - pivot_x * COMBO_SCALE * scale,
                pivot.1 - pivot_y * COMBO_SCALE * scale,
            );
            (corner, COMBO_SCALE * scale)
        };
        if since < COMBO_POP_TIME {
            let pop = since / COMBO_POP_TIME;
            let (corner, scale) = scaled_about(3.0, mix(COMBO_POP, 1.0, pop));
            let alpha = COMBO_POP_ALPHA * (1.0 - pop);
            let mut text = TextBuffer::new();
            let _ = write!(text, "{combo}x");
            self.text_with(
                font,
                text.as_str(),
                corner,
                Origin::TopLeft,
                scale,
                |sprite| {
                    draws.push(Draw::Sprite(Sprite {
                        additive: true,
                        alpha,
                        ..sprite
                    }))
                },
            );
        }
        if shown > 0 {
            let (corner, scale) = scaled_about(0.0, bump);
            let mut text = TextBuffer::new();
            let _ = write!(text, "{shown}x");
            self.text(
                font,
                text.as_str(),
                (corner, Origin::TopLeft),
                scale,
                1.0,
                draws,
            );
        }
    }

    /// When the combo went up lately: every hit of a circle or spinner, and
    /// every head, tick, repeat and end of a slider that was followed, as
    /// the score counts them.
    pub(super) fn combo_gains(&self) -> ComboGains {
        let mut gains = ComboGains {
            times: [0.0; 256],
            len: 0,
        };
        let from = self.now - COMBO_MEMORY;
        let objects = &self.map.objects;
        let first = self.map.first_ending_after(from);
        let last =
            objects.partition_point(|object| object.start - self.map.rules.window_50 <= self.now);
        let mut add = |time: f64| {
            if time > from && time <= self.now {
                gains.add(time);
            }
        };
        for ix in first..last {
            let state = &self.play.states[ix];
            match &objects[ix].kind {
                ObjectKind::Circle | ObjectKind::Spinner(_) => {
                    if let Some(outcome) = state.outcome.filter(|o| o.is_hit()) {
                        add(outcome.time);
                    }
                }
                ObjectKind::Slider(slider) => {
                    if let Some(head) = state.head.filter(|o| o.is_hit()) {
                        add(head.time);
                    }
                    for (part, followed) in state.parts.iter().enumerate() {
                        if *followed == Some(true) {
                            add(slider.events[part + 1].time);
                        }
                    }
                }
            }
        }
        gains.times[..gains.len].sort_unstable_by(|a, b| b.total_cmp(a));
        gains
    }

    /// K1, K2, M1 and M2 on the right, each lit while pressed and showing
    /// how often it was.
    pub(super) fn key_overlay(&self, draws: &mut Vec<Draw>) {
        let hud = &self.assets.hud;
        let stage = self.stage;
        if let Some(background) = &hud.key_overlay_background {
            // Turned a quarter clockwise about its top left corner, which
            // goes at the screen's right edge.
            let at = stage.screen((SCREEN.0 + 1.0, KEYS_TOP));
            draws.push(Draw::Sprite(Sprite {
                top_left: true,
                ..Sprite::new(background, at, stage.unit(), 1.0)
                    .rotated(std::f32::consts::FRAC_PI_2)
            }));
        }
        let presses = self
            .play
            .plan()
            .map_or(&[][..], |plan| plan.presses_until(self.now));
        for key in 0..4 {
            let centre = (
                SCREEN.0 - KEY_SIZE / 2.0,
                KEYS_TOP + KEYS_FIRST + KEY_SIZE / 2.0 + key as f32 * (KEY_SIZE + KEY_GAP),
            );
            let (count, last) = key_presses(presses, key);
            self.key(key, centre, count, last, draws);
        }
    }

    fn key(
        &self,
        key: usize,
        centre: Point,
        count: usize,
        press: Option<(f64, f64)>,
        draws: &mut Vec<Draw>,
    ) {
        let hud = &self.assets.hud;
        let (scale, lit) = match press {
            Some((down, up)) if self.now < up => {
                let shrink = ease_out(progress(self.since(down), KEY_TRANSITION));
                (mix(1.0, KEY_PRESSED_SCALE, shrink), true)
            }
            Some((_, up)) => {
                let grow = ease_out(progress(self.since(up), KEY_TRANSITION));
                (mix(KEY_PRESSED_SCALE, 1.0, grow), false)
            }
            None => (1.0, false),
        };
        let color = if !lit {
            [1.0; 3]
        } else if key < 2 {
            KEY_TOP_COLOR
        } else {
            KEY_BOTTOM_COLOR
        };
        let sprite = self
            .stage
            .sprite(&hud.key_overlay_key, centre, Origin::Centre, scale, 1.0);
        draws.push(Draw::Sprite(sprite.tint(color)));
        if count == 0 {
            return;
        }
        let font = &hud.score_font;
        let height = text_height(font);
        if height <= 0.0 {
            return;
        }
        let mut text = TextBuffer::new();
        text.number(count as u64);
        let text_scale = KEY_COUNT_HEIGHT / height * scale;
        self.text_with(
            font,
            text.as_str(),
            centre,
            Origin::Centre,
            text_scale,
            |sprite| draws.push(Draw::Sprite(sprite.tint(hud.key_overlay_text))),
        );
    }

    /// At combo milestones a burst slides in from the bottom corner, from
    /// the left and the right in turn, stays a moment and fades.
    pub(super) fn combo_burst(&self, gains: &ComboGains, draws: &mut Vec<Draw>) {
        let bursts = &self.assets.hud.combo_bursts;
        if bursts.is_empty() {
            return;
        }
        let combo = self.play.score.combo;
        // The newest gain left the combo at `combo`, the one before at one
        // less, and so on.
        let reached = gains
            .newest()
            .iter()
            .zip((1..=combo).rev())
            .find_map(|(time, combo)| burst_number(combo).map(|number| (*time, number)));
        let Some((time, number)) = reached else {
            return;
        };
        let since = self.since(time);
        if !(0.0..BURST_LIFE).contains(&since) {
            return;
        }
        let image = if self.assets.hud.combo_bursts_random {
            let pick = random(number, self.map.seed as u32) * bursts.len() as f32;
            &bursts[(pick as usize).min(bursts.len() - 1)]
        } else {
            &bursts[number as usize % bursts.len()]
        };
        let from_right = number % 2 == 1;
        let hidden = image.width() * (1.0 - ease_out(progress(since, BURST_IN)));
        let alpha = 1.0 - progress(since - BURST_FADE_FROM, BURST_FADE);
        let sprite = if from_right {
            let at = (SCREEN.0 + hidden, SCREEN.1);
            Sprite {
                flip: true,
                ..self
                    .stage
                    .sprite(image, at, Origin::BottomRight, 1.0, alpha)
            }
        } else {
            self.stage
                .sprite(image, (-hidden, SCREEN.1), Origin::BottomLeft, 1.0, alpha)
        };
        draws.push(Draw::Sprite(sprite));
    }

    /// "Ready?" in the beat before the count, then 3, 2, 1 a beat apart and
    /// "Go!" on the first object, each in the middle of the screen, going
    /// during its beat.
    pub(super) fn countdown(&self, draws: &mut Vec<Draw>) {
        let Some(plan) = self.map.countdown else {
            return;
        };
        let words = &self.assets.hud.countdown;
        let beat = plan.beat as f32;
        let steps = [
            &words.ready,
            &words.count3,
            &words.count2,
            &words.count1,
            &words.go,
        ];
        for (step, image) in steps.into_iter().enumerate() {
            let Some(image) = image else {
                continue;
            };
            let since = self.since(plan.first_beat + (step as f64 - 1.0) * plan.beat);
            if !(0.0..beat).contains(&since) {
                continue;
            }
            // Full for most of the beat, then gone by its end.
            let alpha = 1.0 - progress(since - beat * 0.6, beat * 0.4);
            let centre = (SCREEN.0 / 2.0, SCREEN.1 / 2.0);
            draws.push(Draw::Sprite(self.stage.sprite(
                image,
                centre,
                Origin::Centre,
                1.0,
                alpha,
            )));
        }
    }

    /// In the middle of a long enough break, "pass" with half the health or
    /// more, else "fail": it blinks in, stays, and goes.
    pub(super) fn section_pass(&self, draws: &mut Vec<Draw>) {
        let Some(shown) = self.map.breaks.iter().find(|b| self.section_shows(b)) else {
            return;
        };
        let since = self.since((shown.start + shown.end) / 2.0);
        let hud = &self.assets.hud;
        let image = if self.play.score.hp >= HEALTH_DANGER {
            &hud.section_pass
        } else {
            &hud.section_fail
        };
        let Some(image) = image else {
            return;
        };
        let blinked_off = since < SECTION_BLINKS && (since / 100.0) as u32 % 2 == 1;
        if blinked_off {
            return;
        }
        let alpha = 1.0 - progress(since - (SECTION_TIME - SECTION_FADE), SECTION_FADE);
        let centre = (SCREEN.0 / 2.0, SCREEN.1 / 2.0);
        draws.push(Draw::Sprite(self.stage.sprite(
            image,
            centre,
            Origin::Centre,
            1.0,
            alpha,
        )));
    }

    fn section_shows(&self, section: &Break) -> bool {
        if section.end - section.start < SECTION_SHORTEST_BREAK {
            return false;
        }
        let since = self.since((section.start + section.end) / 2.0);
        (0.0..SECTION_TIME).contains(&since)
    }
}
