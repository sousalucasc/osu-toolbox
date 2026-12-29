//! What a tile of the options strip shows: one skin's version of the part.

use std::path::PathBuf;

use gpui_kit::component::{v_flex, ActiveTheme};
use gpui_kit::*;

use crate::osu::skin::element::Group;
use crate::osu::skin::{Skin, Target};
use crate::ui::{clipped, icon};

use super::Slot;

/// The picture of a tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TileArt {
    /// Images drawn over each other, the first at the back.
    Stack(Vec<PathBuf>),
    /// A hit circle and its overlay, with a smaller number on top.
    Circle {
        layers: Vec<PathBuf>,
        number: Option<PathBuf>,
    },
    /// Images side by side, such as the digits of the score.
    Row(Vec<PathBuf>),
    /// A speaker: sounds have no picture.
    Sound,
    /// The skin leaves the part to osu!. Says what the part is.
    Missing(&'static str),
}

/// One skin's version of what the slot chooses.
pub(super) fn tile_art(skin: &Skin, slot: Slot) -> TileArt {
    match slot {
        Slot::Base => circle_art(skin, "Skin"),
        Slot::Part(Target::Group(group)) => group_art(skin, group),
        Slot::Part(Target::Element(id)) => stack(skin.picture(id).into_iter().collect(), "Part"),
        // The colors have a studio of their own, not tiles.
        Slot::Colors => TileArt::Missing("Colors"),
    }
}

fn group_art(skin: &Skin, group: Group) -> TileArt {
    let first = |names: &[&str]| names.iter().find_map(|name| skin.image(name));
    let one = |names: &[&str], what| stack(first(names).into_iter().collect(), what);
    match group {
        Group::Cursor => one(&["cursor"], "Cursor"),
        Group::HitCircles => circle_art(skin, "Circle"),
        Group::SliderEnds => one(&["reversearrow"], "End"),
        Group::Sliders => one(&["sliderb0", "sliderb"], "Ball"),
        Group::Spinner => one(&["spinner-circle", "spinner-background"], "Spinner"),
        Group::Judgements => match first(&["hit300", "hit300-0"]) {
            Some(great) => TileArt::Stack(vec![great]),
            // Some skins hide the 300 on purpose: the 100 shows their style.
            None => one(&["hit100", "hit100-0"], "300"),
        },
        Group::Score => {
            let digits: Vec<_> = (1..=4)
                .filter_map(|digit| skin.score_number(digit))
                .collect();
            match digits.is_empty() {
                true => TileArt::Missing("1234"),
                false => TileArt::Row(digits),
            }
        }
        Group::Health => {
            let bar = [
                first(&["scorebar-bg"]),
                first(&["scorebar-colour", "scorebar-colour-0"]),
            ];
            stack(bar.into_iter().flatten().collect(), "Bar")
        }
        Group::Countdown => one(&["count3"], "3 2 1"),
        Group::InputOverlay => one(&["inputoverlay-key"], "K1"),
        Group::Menus => one(&["menu-back"], "Menu"),
        Group::Ranking => one(&["ranking-s"], "S"),
        Group::Sounds => TileArt::Sound,
    }
}

/// A hit circle as it is played: the circle, its overlay and a 1.
fn circle_art(skin: &Skin, what: &'static str) -> TileArt {
    let layers: Vec<_> = [skin.image("hitcircle"), skin.image("hitcircleoverlay")]
        .into_iter()
        .flatten()
        .collect();
    let number = skin.circle_number(1);
    if layers.is_empty() && number.is_none() {
        return TileArt::Missing(what);
    }
    TileArt::Circle { layers, number }
}

fn stack(layers: Vec<PathBuf>, what: &'static str) -> TileArt {
    match layers.is_empty() {
        true => TileArt::Missing(what),
        false => TileArt::Stack(layers),
    }
}

/// Draws the art to fill its parent. Pictures go through GPUI's image cache,
/// so each file is read and decoded once, not on every frame.
pub(super) fn render_tile_art(art: TileArt, cx: &App) -> AnyElement {
    match art {
        TileArt::Stack(layers) => layered(layers, None).into_any_element(),
        TileArt::Circle { layers, number } => layered(layers, number).into_any_element(),
        TileArt::Row(digits) => div()
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .children(digits.into_iter().map(|digit| {
                img(digit)
                    .h(relative(0.5))
                    .min_w_0()
                    .object_fit(ObjectFit::Contain)
            }))
            .into_any_element(),
        TileArt::Sound => icon("volume-2")
            .size_7()
            .text_color(cx.theme().muted_foreground)
            .into_any_element(),
        TileArt::Missing(what) => missing(what, cx).into_any_element(),
    }
}

fn layered(layers: Vec<PathBuf>, number: Option<PathBuf>) -> Div {
    let picture = |path: PathBuf| {
        img(path)
            .absolute()
            .inset_0()
            .size_full()
            .object_fit(ObjectFit::Contain)
    };
    let number = number.map(|path| {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(img(path).h(relative(0.4)).object_fit(ObjectFit::Contain))
    });
    div()
        .relative()
        .size_full()
        .children(layers.into_iter().map(picture))
        .children(number)
}

/// A dashed box with the part's name, for a part left to osu!.
fn missing(what: &'static str, cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .max_w_full()
        .items_center()
        .px_2()
        .border_1()
        .border_dashed()
        .border_color(theme.input)
        .rounded(theme.radius)
        .child(clipped(what, what))
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("osu! default"),
        )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{tile_art, TileArt};
    use crate::osu::skin::element::Group;
    use crate::osu::skin::{self, Skin, Target};
    use crate::ui::skins::Slot;

    /// The only skin of a made-up osu! folder, with these files.
    fn skin_with(files: &[&str]) -> (tempfile::TempDir, Skin) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Skins").join("a");
        std::fs::create_dir_all(&dir).unwrap();
        for file in files {
            std::fs::write(dir.join(file), []).unwrap();
        }
        let skin = skin::list(root.path()).unwrap().remove(0);
        (root, skin)
    }

    fn names(art: TileArt) -> Vec<String> {
        let name = |path: PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
        match art {
            TileArt::Stack(layers) | TileArt::Row(layers) => layers.into_iter().map(name).collect(),
            TileArt::Circle { layers, number } => {
                layers.into_iter().chain(number).map(name).collect()
            }
            other => panic!("no pictures: {other:?}"),
        }
    }

    fn group(group: Group) -> Slot {
        Slot::Part(Target::Group(group))
    }

    #[test]
    fn the_hit_circle_tile_stacks_circle_overlay_and_number() {
        let (_root, skin) = skin_with(&["default-1.png", "hitcircleoverlay.png", "hitcircle.png"]);
        let art = tile_art(&skin, group(Group::HitCircles));
        assert!(matches!(art, TileArt::Circle { .. }), "{art:?}");
        assert_eq!(
            names(art),
            ["hitcircle.png", "hitcircleoverlay.png", "default-1.png"]
        );
    }

    #[test]
    fn the_score_tile_is_a_row_of_numbers() {
        let files = [
            "score-1.png",
            "score-2.png",
            "score-3.png",
            "score-4.png",
            "score-5.png",
        ];
        let (_root, skin) = skin_with(&files);
        let art = tile_art(&skin, group(Group::Score));
        assert!(matches!(art, TileArt::Row(_)), "{art:?}");
        assert_eq!(names(art), files[..4]);
    }

    #[test]
    fn judgements_fall_back_to_the_100() {
        let (_root, skin) = skin_with(&["hit100.png"]);
        assert_eq!(
            names(tile_art(&skin, group(Group::Judgements))),
            ["hit100.png"]
        );
    }

    #[test]
    fn sounds_show_a_speaker() {
        let (_root, skin) = skin_with(&["normal-hitnormal.wav"]);
        assert_eq!(tile_art(&skin, group(Group::Sounds)), TileArt::Sound);
    }

    #[test]
    fn a_part_the_skin_lacks_is_left_to_osu() {
        let (_root, skin) = skin_with(&["hitcircle.png"]);
        assert_eq!(
            tile_art(&skin, group(Group::Cursor)),
            TileArt::Missing("Cursor")
        );
    }

    #[test]
    fn the_health_tile_is_the_bar_over_its_background() {
        let (_root, skin) = skin_with(&["scorebar-colour.png", "scorebar-bg.png"]);
        let art = tile_art(&skin, group(Group::Health));
        assert_eq!(names(art), ["scorebar-bg.png", "scorebar-colour.png"]);
    }
}
