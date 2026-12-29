//! What is drawn over the playfield: health bar, score and combo, hit
//! lighting, combo bursts, key overlay, countdown and breaks.
//!
//! Sizes and places are in the wiki's Skinning/Interface page, at 1024x768.

use std::sync::Arc;

use rayon::prelude::*;

use super::shapes::{arrow, disc, glow, glyph, rounded};
use super::{chosen_images, frames, image, to_float_color, Image, Sources};
use crate::osu::skin::color::{Color as SkinColor, Colors};
use crate::osu::skin::element::Font;
use crate::osu::skin::Skin;
use crate::preview::raster::{Color, Texture};

/// The characters of a font, in the order of [`FontImages`], and the end of
/// their file names.
const CHARACTERS: [(char, &str); 14] = [
    ('0', "0"),
    ('1', "1"),
    ('2', "2"),
    ('3', "3"),
    ('4', "4"),
    ('5', "5"),
    ('6', "6"),
    ('7', "7"),
    ('8', "8"),
    ('9', "9"),
    (',', "comma"),
    ('.', "dot"),
    ('%', "percent"),
    ('x', "x"),
];

/// The images of the score or combo font.
#[derive(Clone)]
pub struct FontImages {
    /// 0 to 9.
    pub digits: [Option<Image>; 10],
    pub comma: Option<Image>,
    pub dot: Option<Image>,
    pub percent: Option<Image>,
    pub x: Option<Image>,
    /// `ScoreOverlap` or `ComboOverlap`, in pixels at 1024x768.
    pub overlap: f32,
    /// Digits take the width of the 5, so the score does not wobble.
    pub fixed_width: bool,
}

impl FontImages {
    fn load(sources: &Sources, font: Font) -> Self {
        let skin = sources.skin_of_font(font);
        let prefix = skin.fonts().prefix(font);
        // osu! looks the prefix up in its own skin too, so a made-up prefix
        // shows nothing (skins use it to hide the combo). Only the usual one
        // gets plain strokes in place of osu!'s own digits.
        let osu_has_it = prefix == "score";
        let mut images: Vec<Option<Image>> = CHARACTERS
            .par_iter()
            .map(|(character, name)| {
                let own = image(skin, &format!("{prefix}-{name}"));
                own.or_else(|| if osu_has_it { glyph(*character) } else { None })
            })
            .collect();
        let overlap_key = match font {
            Font::Combo => "ComboOverlap",
            _ => "ScoreOverlap",
        };
        let mut take = |ix: usize| images[ix].take();
        Self {
            digits: std::array::from_fn(&mut take),
            comma: take(10),
            dot: take(11),
            percent: take(12),
            x: take(13),
            overlap: skin
                .setting(overlap_key)
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0.0),
            // lazer's LegacyScoreCounter and LegacyAccuracyCounter, not its
            // combo counter.
            fixed_width: font == Font::Score,
        }
    }

    fn glyph(&self, character: char) -> Option<&Image> {
        match character {
            '0'..='9' => self.digits[character as usize - '0' as usize].as_ref(),
            ',' => self.comma.as_ref(),
            '.' => self.dot.as_ref(),
            '%' => self.percent.as_ref(),
            'x' => self.x.as_ref(),
            _ => None,
        }
    }

    /// The width every digit takes in a fixed width font.
    fn fixed_digit_width(&self) -> Option<f32> {
        let five = self.digits[5].as_ref()?;
        self.fixed_width.then(|| five.width())
    }
}

/// Each image of the text and the x of its left edge, in pixels at 1024x768
/// from the left of the text. Characters the font lacks are left out.
#[cfg(test)]
pub fn digits<'a>(font: &'a FontImages, text: &str) -> Vec<(&'a Arc<Texture>, f32)> {
    let mut placed = Vec::with_capacity(text.len());
    place_text(font, text, |glyph, x| placed.push((glyph, x)));
    placed
}

/// Calls `place` with each image of the text and the x of its left edge,
/// in pixels at 1024x768 from the left of the text, and returns the text's
/// width. Characters the font lacks are left out.
///
/// As lazer's LegacySpriteText: each character after the first moves left by
/// the overlap, and a fixed width digit is centered in the width of the 5
/// (osu-framework's TextBuilderGlyph). Punctuation keeps its own width.
pub fn place_text<'a>(
    font: &'a FontImages,
    text: &str,
    mut place: impl FnMut(&'a Arc<Texture>, f32),
) -> f32 {
    let fixed = font.fixed_digit_width();
    let mut x = 0.0;
    let mut first = true;
    for character in text.chars() {
        let Some(glyph) = font.glyph(character) else {
            continue;
        };
        if !first {
            x -= font.overlap;
        }
        first = false;
        let advance = match fixed {
            Some(width) if character.is_ascii_digit() => width,
            _ => glyph.width(),
        };
        place(glyph, x + (advance - glyph.width()) / 2.0);
        x += advance;
    }
    x
}

/// The tallest digit, to place text by its height.
pub fn text_height(font: &FontImages) -> f32 {
    font.digits
        .iter()
        .flatten()
        .map(|digit| digit.height())
        .fold(0.0, f32::max)
}

#[derive(Clone)]
pub struct HealthBar {
    pub background: Image,
    /// Frames of the fill, clipped by the HP.
    pub fill: Vec<Image>,
    /// Drawn where the fill ends, by HP: above 0.5, above 0.2, below.
    pub ki: Image,
    pub ki_danger: Image,
    pub ki_danger2: Image,
    /// Takes the place of the three ki.
    pub marker: Option<Image>,
}

impl HealthBar {
    /// A skin with a marker has the newer bar: the fill sits at (12, 12)
    /// instead of (5, 16) and turns red when low (lazer's LegacyHealthDisplay).
    pub fn new_style(&self) -> bool {
        self.marker.is_some()
    }
}

#[derive(Clone)]
pub struct Countdown {
    pub ready: Option<Image>,
    pub count3: Option<Image>,
    pub count2: Option<Image>,
    pub count1: Option<Image>,
    pub go: Option<Image>,
}

#[derive(Clone)]
pub struct Hud {
    pub health: HealthBar,
    pub score_font: FontImages,
    pub combo_font: FontImages,
    /// Under each hit, tinted with its combo color.
    pub lighting: Image,
    /// One of them slides in at combo milestones. Empty: none.
    pub combo_bursts: Vec<Image>,
    /// `ComboBurstRandom`: picked at random instead of in turn.
    pub combo_bursts_random: bool,
    /// `CustomComboBurstSounds`: the combos that play the burst's sound.
    // For the bursts' sounds, which the preview does not play yet.
    #[allow(dead_code)]
    pub combo_burst_sounds: Vec<u32>,
    pub key_overlay_background: Option<Image>,
    pub key_overlay_key: Image,
    /// `InputOverlayText`: the color of the counts on the keys.
    pub key_overlay_text: Color,
    /// The words of the countdown. `None` leaves one out: osu!'s own are
    /// words, which no plain shape stands in for.
    pub countdown: Countdown,
    /// After a break, by HP. `None` leaves it out, as for the countdown.
    pub section_pass: Option<Image>,
    pub section_fail: Option<Image>,
    /// Frames of the skip button. Empty: none.
    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    pub skip: Vec<Image>,
    /// Blinks before a break ends.
    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    pub warning_arrow: Image,
    /// Over the dimmed playfield when paused or failed. `None`: just dimmed.
    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    pub pause_overlay: Option<Image>,
    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    pub fail_background: Option<Image>,
}

impl Hud {
    pub(super) fn load(sources: &Sources) -> Self {
        let ((score_font, combo_font), health) = rayon::join(
            || {
                rayon::join(
                    || FontImages::load(sources, Font::Score),
                    || FontImages::load(sources, Font::Combo),
                )
            },
            || health_bar(sources),
        );
        let [lighting, key_background, key] = chosen_images(
            sources,
            ["lighting", "inputoverlay-background", "inputoverlay-key"],
        );
        let [ready, count3, count2, count1, go] =
            chosen_images(sources, ["ready", "count3", "count2", "count1", "go"]);
        let [pass, fail, pause, failed] = chosen_images(
            sources,
            [
                "section-pass",
                "section-fail",
                "pause-overlay",
                "fail-background",
            ],
        );
        let [break_arrow, warning_arrow] =
            chosen_images(sources, ["arrow-warning", "play-warningarrow"]);
        let animated = |name: &str| frames(sources.skin_of_element(name), name, "-");
        let base = &sources.base;
        Self {
            health,
            score_font,
            combo_font,
            lighting: lighting.unwrap_or_else(|| glow(64.0)),
            // osu!'s own bursts are drawings, which no plain shape stands in for.
            combo_bursts: animated("comboburst"),
            combo_bursts_random: super::flag(base, "ComboBurstRandom", false),
            combo_burst_sounds: combo_burst_sounds(base),
            key_overlay_background: key_background,
            key_overlay_key: key.unwrap_or_else(|| rounded(43.0, 46.0, 8.0, 1.0)),
            // Set by `apply_colors`.
            key_overlay_text: [0.0; 3],
            countdown: Countdown {
                ready,
                count3,
                count2,
                count1,
                go,
            },
            section_pass: pass,
            section_fail: fail,
            skip: animated("play-skip"),
            // A skinned arrow-warning takes its place at the end of breaks.
            warning_arrow: break_arrow.or(warning_arrow).unwrap_or_else(arrow),
            pause_overlay: pause,
            fail_background: failed,
        }
    }

    pub(super) fn apply_colors(&mut self, colors: &Colors) {
        let text = colors.get(SkinColor::InputOverlayText).unwrap_or([0, 0, 0]);
        self.key_overlay_text = to_float_color(text);
    }
}

/// `CustomComboBurstSounds`, such as `50,75,150`.
fn combo_burst_sounds(skin: &Skin) -> Vec<u32> {
    let Some(list) = skin.setting("CustomComboBurstSounds") else {
        return Vec::new();
    };
    list.split(',')
        .filter_map(|n| n.trim().parse().ok())
        .collect()
}

fn health_bar(sources: &Sources) -> HealthBar {
    let fill_skin = sources.skin_of_element("scorebar-colour");
    let (fill, singles) = rayon::join(
        || frames(fill_skin, "scorebar-colour", "-"),
        || {
            chosen_images(
                sources,
                [
                    "scorebar-bg",
                    "scorebar-ki",
                    "scorebar-kidanger",
                    "scorebar-kidanger2",
                    "scorebar-marker",
                ],
            )
        },
    );
    let [background, ki, ki_danger, ki_danger2, marker] = singles;
    // Plain bars and dots in place of osu!'s own, so the HP still shows.
    let ki_dot = || disc(10.0, 0.0, 1.0);
    HealthBar {
        background: background.unwrap_or_else(|| rounded(600.0, 28.0, 14.0, 0.4)),
        fill: super::some_frames(fill, || rounded(580.0, 12.0, 6.0, 1.0)),
        ki: ki.unwrap_or_else(ki_dot),
        ki_danger: ki_danger.unwrap_or_else(ki_dot),
        ki_danger2: ki_danger2.unwrap_or_else(ki_dot),
        marker,
    }
}
