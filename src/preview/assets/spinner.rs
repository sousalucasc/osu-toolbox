//! The spinner, in the style the skin is made for.
//!
//! Sizes and places are in the wiki's Skinning/osu! page, at 1024x768.

use super::shapes::disc;
use super::{chosen_images, flag, to_float_color, version, Image, Sources};
use crate::osu::skin::color::{Color as SkinColor, Colors};
use crate::preview::raster::Color;

#[derive(Clone)]
pub enum SpinnerStyle {
    /// A background, a circle that turns and a metre that fills up.
    Old(OldSpinner),
    /// Layers that turn at different speeds around a middle that turns red.
    New(NewSpinner),
}

#[derive(Clone)]
pub struct OldSpinner {
    /// `None`: osu!'s own background, which no plain shape stands in for.
    pub background: Option<Image>,
    pub circle: Image,
    /// `None`: osu!'s own bars, which no plain shape stands in for.
    pub metre: Option<Image>,
}

#[derive(Clone)]
pub struct NewSpinner {
    /// The lowest layer. `None` draws no glow.
    pub glow: Option<Image>,
    pub bottom: Image,
    pub top: Image,
    pub middle2: Image,
    pub middle: Image,
}

#[derive(Clone)]
pub struct Spinner {
    pub style: SpinnerStyle,
    /// Both styles shrink it to show the time left.
    pub approach_circle: Image,
    /// The texts "Clear!", "Spin!" and the RPM box. `None` leaves them out:
    /// they are words, which no plain shape stands in for.
    pub clear: Option<Image>,
    pub spin: Option<Image>,
    pub rpm: Option<Image>,
    /// Shown after the spinner, by version 1.0 skins only.
    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    pub osu: Option<Image>,
    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    pub warning: Option<Image>,
    /// Added to the old style's background. `SpinnerBackground` in [Colours].
    pub background_color: Color,
    /// `SpinnerFadePlayfield`: black bars during spins.
    pub fades_playfield: bool,
    /// `SpinnerNoBlink`: the top bar of the metre stays on.
    pub metre_never_blinks: bool,
}

/// What osu! adds to the background when the skin says nothing.
const OSU_BACKGROUND_COLOR: [u8; 3] = [100, 100, 100];

impl Spinner {
    pub(super) fn load(sources: &Sources) -> Self {
        let [approach_circle, clear, spin, rpm, osu, warning] = chosen_images(
            sources,
            [
                "spinner-approachcircle",
                "spinner-clear",
                "spinner-spin",
                "spinner-rpm",
                "spinner-osu",
                "spinner-warning",
            ],
        );
        let style = if uses_new_style(sources) {
            SpinnerStyle::New(new_spinner(sources))
        } else {
            SpinnerStyle::Old(old_spinner(sources))
        };
        Self {
            style,
            approach_circle: approach_circle.unwrap_or_else(|| disc(190.0, 184.0, 1.0)),
            clear,
            spin,
            rpm,
            osu,
            warning,
            // Set by `apply_colors`.
            background_color: to_float_color(OSU_BACKGROUND_COLOR),
            fades_playfield: flag(&sources.base, "SpinnerFadePlayfield", false),
            metre_never_blinks: flag(
                sources.skin_of_element("spinner-metre"),
                "SpinnerNoBlink",
                false,
            ),
        }
    }

    pub(super) fn apply_colors(&mut self, colors: &Colors) {
        let chosen = colors.get(SkinColor::SpinnerBackground);
        self.background_color = to_float_color(chosen.unwrap_or(OSU_BACKGROUND_COLOR));
    }
}

/// Stable only has the old style for skins of version 1.0, and takes it for
/// any skin with a `spinner-background` (wiki, Skinning/osu! § Spinner (old)).
/// Otherwise lazer's rule: the new style needs a `spinner-top`
/// (`OsuLegacySkinTransformer`, `OsuSkinComponents.SpinnerBody`).
fn uses_new_style(sources: &Sources) -> bool {
    let background = sources.skin_of_element("spinner-background");
    let top = sources.skin_of_element("spinner-top");
    if version(top) < 2.0 || background.image("spinner-background").is_some() {
        return false;
    }
    top.image("spinner-top").is_some()
}

fn old_spinner(sources: &Sources) -> OldSpinner {
    let [background, circle, metre] = chosen_images(
        sources,
        ["spinner-background", "spinner-circle", "spinner-metre"],
    );
    OldSpinner {
        background,
        circle: circle.unwrap_or_else(|| disc(190.0, 170.0, 0.8)),
        metre,
    }
}

fn new_spinner(sources: &Sources) -> NewSpinner {
    let [glow, bottom, top, middle2, middle] = chosen_images(
        sources,
        [
            "spinner-glow",
            "spinner-bottom",
            "spinner-top",
            "spinner-middle2",
            "spinner-middle",
        ],
    );
    // Only spinner-top is sure to be there: the rest are plain shapes.
    NewSpinner {
        glow,
        bottom: bottom.unwrap_or_else(|| disc(100.0, 90.0, 0.6)),
        top: top.unwrap_or_else(|| disc(80.0, 72.0, 1.0)),
        middle2: middle2.unwrap_or_else(|| disc(8.0, 0.0, 1.0)),
        middle: middle.unwrap_or_else(|| disc(30.0, 24.0, 1.0)),
    }
}
