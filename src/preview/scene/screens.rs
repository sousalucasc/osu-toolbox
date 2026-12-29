//! Mocks of the song select and results screens, made of the skin's images
//! only: osu!'s own words and the map's texts are left out.
//!
//! The results screen is placed as lazer's copy of stable's (`LegacySkin`'s
//! Results layout, `LegacyRankingPanel`), which matches the wiki's
//! Skinning/Interface page; song select by the wiki where it says, by eye
//! elsewhere.

use std::fmt::Write;
use std::sync::Arc;

use crate::preview::assets::screens::Grade;
use crate::preview::assets::Judgement;
use crate::preview::motion::{mix, Point};
use crate::preview::play::Score;
use crate::preview::raster::{Color, Draw, Texture};

use super::hud::TextBuffer;
use super::stage::{Origin, SCREEN, STABLE_SCALE};
use super::Scene;

/// Song select's bottom bar: each button's left edge, in screen units, after
/// the back button (by eye: stable's own numbers are not public).
const MODE_BUTTON_X: f32 = 140.0 * STABLE_SCALE;
const MODS_BUTTON_X: f32 = MODE_BUTTON_X + 92.0;
const RANDOM_BUTTON_X: f32 = MODS_BUTTON_X + 77.0;
const OPTIONS_BUTTON_X: f32 = RANDOM_BUTTON_X + 77.0;
/// The column of panels: how many, how far apart, where their left edge is,
/// and how far the selected one comes out.
const PANELS: usize = 7;
const PANEL_SPACING: f32 = 92.0;
const PANEL_LEFT: f32 = 430.0;
const SELECTED_OUT: f32 = 50.0;
/// Panels that are not selected (by eye, stable's pink).
const PANEL_TINT: Color = [0.92, 0.29, 0.6];
/// The stars of the selected map: how many, their size and spacing.
const STARS: usize = 5;
const STAR_SCALE: f32 = 0.6;
const STAR_SPACING: f32 = 34.0;
/// The mode's icon flashes to the beat, between these.
const MODE_ICON_ALPHA: (f32, f32) = (0.35, 0.1);

/// Places of the results screen, in stable's 640x480.
const RESULTS_SCORE: Point = (220.0, 94.0);
const RESULTS_LEFT_ICONS: f32 = 40.0;
const RESULTS_RIGHT_ICONS: f32 = 240.0;
const RESULTS_ROWS: [f32; 3] = [160.0, 220.0, 280.0];
const RESULTS_LAST_ROW: f32 = 320.0;
/// A count goes this far right of its icon, and this far up (versions 2+
/// and 1).
const RESULTS_COUNT_OFFSET: (f32, f32, f32) = (40.0, -16.0, -25.0);
/// Judgement icons show at half their size, their counts larger than the
/// font's own.
const RESULTS_ICON_SCALE: f32 = 0.5;
const RESULTS_COUNT_SCALE: f32 = 1.12;

/// The grade a play gets in osu!, without Hidden (wiki, Gameplay/Grade).
pub(super) fn grade(score: &Score) -> Grade {
    let [great, _, meh, miss] = score.counts.map(f64::from);
    let total: f64 = score.counts.iter().map(|n| f64::from(*n)).sum();
    if total == 0.0 || great == total {
        return Grade::X;
    }
    let great_share = great / total;
    let no_miss = miss == 0.0;
    if great_share > 0.9 && meh / total <= 0.01 && no_miss {
        Grade::S
    } else if (great_share > 0.8 && no_miss) || great_share > 0.9 {
        Grade::A
    } else if (great_share > 0.7 && no_miss) || great_share > 0.8 {
        Grade::B
    } else if great_share > 0.6 {
        Grade::C
    } else {
        Grade::D
    }
}

/// From stable's 640x480 to screen units.
fn stable((x, y): Point) -> Point {
    (x * STABLE_SCALE, y * STABLE_SCALE)
}

impl Scene<'_> {
    /// The map's panel selected among others, with the bottom bar's
    /// buttons, over the map's background.
    pub(super) fn song_select(&self, background: Option<&Arc<Texture>>, draws: &mut Vec<Draw>) {
        self.background(background, 1.0, draws);
        let screen = &self.assets.screens.song_select;
        let stage = self.stage;
        if let Some(icon) = &screen.mode_osu {
            let beat = self.map.timing.beat_length_at(self.now).max(1.0);
            let phase = (self.now.rem_euclid(beat) / beat) as f32;
            let alpha = mix(MODE_ICON_ALPHA.0, MODE_ICON_ALPHA.1, phase);
            let centre = (SCREEN.0 / 2.0, SCREEN.1 / 2.0);
            let sprite = stage.sprite(icon, centre, Origin::Centre, 1.0, alpha);
            draws.push(Draw::Sprite(crate::preview::raster::Sprite {
                additive: true,
                ..sprite
            }));
        }
        let selected = PANELS / 2;
        for panel in 0..PANELS {
            let centre_y = SCREEN.1 / 2.0 + (panel as f32 - selected as f32) * PANEL_SPACING;
            let is_selected = panel == selected;
            let left = if is_selected {
                PANEL_LEFT - SELECTED_OUT
            } else {
                PANEL_LEFT
            };
            let tint = if is_selected { [1.0; 3] } else { PANEL_TINT };
            let at = (left, centre_y + screen.panel.height() / 2.0);
            let sprite = stage.sprite(&screen.panel, at, Origin::BottomLeft, 1.0, 1.0);
            draws.push(Draw::Sprite(sprite.tint(tint)));
            if is_selected {
                for star in 0..STARS {
                    let at = (left + 125.0 + star as f32 * STAR_SPACING, centre_y + 22.0);
                    let sprite = stage.sprite(&screen.star, at, Origin::Centre, STAR_SCALE, 1.0);
                    draws.push(Draw::Sprite(sprite));
                }
            }
        }
        let buttons = [
            (&screen.mode.normal, MODE_BUTTON_X),
            (&screen.mods.normal, MODS_BUTTON_X),
            (&screen.random.normal, RANDOM_BUTTON_X),
            (&screen.options.normal, OPTIONS_BUTTON_X),
        ];
        for (image, x) in buttons {
            if let Some(image) = image {
                let sprite = stage.sprite(image, (x, SCREEN.1), Origin::BottomLeft, 1.0, 1.0);
                draws.push(Draw::Sprite(sprite));
            }
        }
        if !screen.back.is_empty() {
            let frame = self.assets.frame(&screen.back, self.now as f32);
            let sprite = stage.sprite(frame, (0.0, SCREEN.1), Origin::BottomLeft, 1.0, 1.0);
            draws.push(Draw::Sprite(sprite));
        }
    }

    /// The ranking panel with the play's counts, its grade, max combo and
    /// accuracy.
    pub(super) fn results(&self, background: Option<&Arc<Texture>>, draws: &mut Vec<Draw>) {
        self.background(background, super::BACKGROUND_BRIGHTNESS, draws);
        let ranking = &self.assets.screens.ranking;
        let score = &self.play.score;
        let new_layout = self.assets.version > 1.0;
        let stage = self.stage;
        let font = &self.assets.hud.score_font;
        let place =
            |image: &Option<Arc<Texture>>, at: Point, origin: Origin, draws: &mut Vec<Draw>| {
                if let Some(image) = image {
                    draws.push(Draw::Sprite(stage.sprite(
                        image,
                        stable(at),
                        origin,
                        1.0,
                        1.0,
                    )));
                }
            };

        let panel_top = if new_layout { 64.0 } else { 46.0 };
        place(&ranking.panel, (0.0, panel_top), Origin::TopLeft, draws);
        let mut text = TextBuffer::new();
        let _ = write!(text, "{:08}", score.score);
        let scale = if new_layout { 1.3 } else { 1.05 };
        self.text(
            font,
            text.as_str(),
            (stable(RESULTS_SCORE), Origin::Centre),
            scale,
            1.0,
            draws,
        );

        let (gekis, katus) = self.combo_end_counts();
        let [great, ok, meh, miss] = score.counts;
        let icons = [
            (Judgement::Hit300, RESULTS_LEFT_ICONS, 0, great),
            (Judgement::Hit100, RESULTS_LEFT_ICONS, 1, ok),
            (Judgement::Hit50, RESULTS_LEFT_ICONS, 2, meh),
            (Judgement::Geki, RESULTS_RIGHT_ICONS, 0, gekis),
            (Judgement::Katu100, RESULTS_RIGHT_ICONS, 1, katus),
            (Judgement::Miss, RESULTS_RIGHT_ICONS, 2, miss),
        ];
        let count_up = if new_layout {
            RESULTS_COUNT_OFFSET.1
        } else {
            RESULTS_COUNT_OFFSET.2
        };
        for (judgement, x, row, count) in icons {
            let at = (x, RESULTS_ROWS[row]);
            if let Some(icon) = self.assets.judgement(judgement).first() {
                let sprite =
                    stage.sprite(icon, stable(at), Origin::Centre, RESULTS_ICON_SCALE, 1.0);
                draws.push(Draw::Sprite(sprite));
            }
            let mut text = TextBuffer::new();
            let _ = write!(text, "{count}x");
            let text_at = stable((at.0 + RESULTS_COUNT_OFFSET.0, at.1 + count_up));
            self.text(
                font,
                text.as_str(),
                (text_at, Origin::TopLeft),
                RESULTS_COUNT_SCALE,
                1.0,
                draws,
            );
        }

        let labels_y = RESULTS_LAST_ROW - if new_layout { 20.0 } else { 8.0 };
        place(
            &ranking.max_combo,
            (RESULTS_LEFT_ICONS - 35.0, labels_y),
            Origin::TopLeft,
            draws,
        );
        place(
            &ranking.accuracy,
            (RESULTS_RIGHT_ICONS - 58.0, labels_y),
            Origin::TopLeft,
            draws,
        );
        let numbers_y = RESULTS_LAST_ROW + 10.0;
        let mut text = TextBuffer::new();
        let _ = write!(text, "{}x", score.max_combo);
        let at = stable((80.0 - 65.0, numbers_y));
        self.text(
            font,
            text.as_str(),
            (at, Origin::TopLeft),
            RESULTS_COUNT_SCALE,
            1.0,
            draws,
        );
        let mut text = TextBuffer::new();
        let percent = (f64::from(score.accuracy()) * 10_000.0).floor() / 100.0;
        let _ = write!(text, "{percent:.2}%");
        let at = stable((280.0 - 86.0, numbers_y));
        self.text(
            font,
            text.as_str(),
            (at, Origin::TopLeft),
            RESULTS_COUNT_SCALE,
            1.0,
            draws,
        );

        let graph_y = if new_layout { 380.0 } else { 360.0 };
        place(&ranking.graph, (160.0, graph_y), Origin::TopLeft, draws);
        let full_combo = miss == 0 && score.max_combo > 0 && score.combo == score.max_combo;
        if full_combo {
            let x = if new_layout { 260.0 } else { 200.0 };
            place(&ranking.perfect, (x, 430.0), Origin::Centre, draws);
        }
        let grade_y = if new_layout { 200.0 } else { 170.0 };
        if let Some(image) = ranking.grade(grade(score)) {
            let sprite = stage.sprite(
                image,
                stable((640.0 - 120.0, grade_y)),
                Origin::Centre,
                1.0,
                1.0,
            );
            draws.push(Draw::Sprite(sprite));
        }
        place(&ranking.title, (640.0 - 20.0, 0.0), Origin::TopRight, draws);
    }

    /// How many combos ended in a geki, and in a katu.
    fn combo_end_counts(&self) -> (u32, u32) {
        let mut counts = (0, 0);
        for outcome in self.play.states.iter().filter_map(|state| state.outcome) {
            match outcome.judgement {
                Judgement::Geki => counts.0 += 1,
                Judgement::Katu300 | Judgement::Katu100 => counts.1 += 1,
                _ => {}
            }
        }
        counts
    }
}
