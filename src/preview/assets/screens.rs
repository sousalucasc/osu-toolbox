//! The song select and ranking screens, for the mocks of them.
//!
//! Sizes and places are in the wiki's Skinning/Interface page, at 1024x768.
//! Most of these are words or the osu! logo, which no plain shape stands in
//! for: `None` leaves them out.

use super::shapes::{disc, rounded};
use super::{chosen_images, frames, image, to_float_color, Image, Sources};
use crate::osu::skin::color::{Color as SkinColor, Colors};
use crate::preview::raster::Color;

/// A button of the song select's bottom bar.
#[derive(Clone)]
pub struct Button {
    pub normal: Option<Image>,
    /// Under the mouse.
    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    pub hovered: Option<Image>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    XH,
    X,
    SH,
    S,
    A,
    B,
    C,
    D,
}

impl Grade {
    pub const ALL: [Grade; 8] = [
        Grade::XH,
        Grade::X,
        Grade::SH,
        Grade::S,
        Grade::A,
        Grade::B,
        Grade::C,
        Grade::D,
    ];

    fn file_name(self) -> &'static str {
        match self {
            Grade::XH => "ranking-xh",
            Grade::X => "ranking-x",
            Grade::SH => "ranking-sh",
            Grade::S => "ranking-s",
            Grade::A => "ranking-a",
            Grade::B => "ranking-b",
            Grade::C => "ranking-c",
            Grade::D => "ranking-d",
        }
    }
}

#[derive(Clone)]
pub struct SongSelect {
    /// Frames of the back button. Empty: osu! draws its own, not an image.
    pub back: Vec<Image>,
    /// The mode's big icon, flashing to the beat.
    pub mode_osu: Option<Image>,
    pub mode: Button,
    pub mods: Button,
    pub random: Button,
    pub options: Button,
    /// The panel of each beatmap and score.
    pub panel: Image,
    /// The difficulty stars.
    pub star: Image,
    /// The small stars that fly by, also in breaks and kiai.
    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    pub star2: Option<Image>,
    /// `SongSelectActiveText` and `SongSelectInactiveText`.
    pub active_text: Color,
    pub inactive_text: Color,
    /// `StarBreakAdditive`: added to star2 in breaks.
    pub star_break_additive: Color,
}

#[derive(Clone)]
pub struct Ranking {
    pub panel: Option<Image>,
    pub graph: Option<Image>,
    pub title: Option<Image>,
    pub max_combo: Option<Image>,
    pub accuracy: Option<Image>,
    pub perfect: Option<Image>,
    /// In the order of [`Grade::ALL`].
    grades: [Option<Image>; 8],
    /// The small ones, shown in play and in song select.
    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    small_grades: [Option<Image>; 8],
}

impl Ranking {
    pub fn grade(&self, grade: Grade) -> Option<&Image> {
        self.grades[grade as usize].as_ref()
    }

    // Loaded for screens the preview does not show yet.
    #[allow(dead_code)]
    pub fn small_grade(&self, grade: Grade) -> Option<&Image> {
        self.small_grades[grade as usize].as_ref()
    }
}

#[derive(Clone)]
pub struct Screens {
    pub song_select: SongSelect,
    pub ranking: Ranking,
}

impl Screens {
    pub(super) fn load(sources: &Sources) -> Self {
        let (song_select, ranking) = rayon::join(|| song_select(sources), || ranking(sources));
        Self {
            song_select,
            ranking,
        }
    }

    pub(super) fn apply_colors(&mut self, colors: &Colors) {
        let color =
            |color: SkinColor, osu: [u8; 3]| to_float_color(colors.get(color).unwrap_or(osu));
        let screen = &mut self.song_select;
        screen.active_text = color(SkinColor::SongSelectActiveText, [0, 0, 0]);
        screen.inactive_text = color(SkinColor::SongSelectInactiveText, [255, 255, 255]);
        screen.star_break_additive = color(SkinColor::StarBreakAdditive, [255, 182, 193]);
    }
}

fn song_select(sources: &Sources) -> SongSelect {
    let (back, singles) = rayon::join(
        || frames(sources.skin_of_element("menu-back"), "menu-back", "-"),
        || {
            chosen_images(
                sources,
                [
                    "mode-osu",
                    "selection-mode",
                    "selection-mode-over",
                    "selection-mods",
                    "selection-mods-over",
                    "selection-random",
                    "selection-random-over",
                    "selection-options",
                    "selection-options-over",
                    "menu-button-background",
                    "star",
                    "star2",
                ],
            )
        },
    );
    let [mode_osu, mode, mode_over, mods, mods_over, random, random_over, options, options_over, panel, star, star2] =
        singles;
    let button = |normal, hovered| Button { normal, hovered };
    SongSelect {
        back,
        mode_osu,
        mode: button(mode, mode_over),
        mods: button(mods, mods_over),
        random: button(random, random_over),
        options: button(options, options_over),
        panel: panel.unwrap_or_else(|| rounded(690.0, 85.0, 10.0, 0.9)),
        star: star.unwrap_or_else(|| disc(16.0, 0.0, 1.0)),
        star2,
        // Set by `apply_colors`.
        active_text: [0.0; 3],
        inactive_text: [0.0; 3],
        star_break_additive: [0.0; 3],
    }
}

fn ranking(sources: &Sources) -> Ranking {
    let small_names = Grade::ALL.map(|grade| format!("{}-small", grade.file_name()));
    let ((grades, small_grades), (singles, firsts)) = rayon::join(
        || {
            rayon::join(
                || chosen_images(sources, Grade::ALL.map(Grade::file_name)),
                || chosen_images(sources, small_names.each_ref().map(String::as_str)),
            )
        },
        || {
            let singles = ["ranking-panel", "ranking-graph", "ranking-title"];
            let firsts = ["ranking-maxcombo", "ranking-accuracy", "ranking-perfect"];
            (
                chosen_images(sources, singles),
                firsts.map(|name| first_frame(sources, name)),
            )
        },
    );
    let [panel, graph, title] = singles;
    let [max_combo, accuracy, perfect] = firsts;
    Ranking {
        panel,
        graph,
        title,
        max_combo,
        accuracy,
        perfect,
        grades,
        small_grades,
    }
}

/// These may be animated, but osu! only shows the first frame.
fn first_frame(sources: &Sources, name: &str) -> Option<Image> {
    let skin = sources.skin_of_element(name);
    image(skin, &format!("{name}-0")).or_else(|| image(skin, name))
}
