//! The groups of the mix and the single elements inside them, as one table.

/// A group of files in the mix. The colors have no files, so they are not one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Cursor,
    HitCircles,
    SliderEnds,
    Sliders,
    Spinner,
    Judgements,
    Score,
    Health,
    Countdown,
    InputOverlay,
    Menus,
    Ranking,
    Sounds,
}

impl Group {
    pub const ALL: [Group; 13] = [
        Group::Cursor,
        Group::HitCircles,
        Group::SliderEnds,
        Group::Sliders,
        Group::Spinner,
        Group::Judgements,
        Group::Score,
        Group::Health,
        Group::Countdown,
        Group::InputOverlay,
        Group::Menus,
        Group::Ranking,
        Group::Sounds,
    ];

    /// The elements inside the group, in the order they are listed.
    pub fn elements(self) -> impl Iterator<Item = ElementId> {
        ElementId::all().filter(move |id| id.element().group == self)
    }

    /// Options of the skin.ini that are about the group as a whole. Those of a
    /// single element are in the table.
    pub fn ini_keys(self) -> &'static [&'static str] {
        match self {
            Group::Sliders => &["SliderStyle", "SliderBorder", "SliderTrackOverride"],
            _ => &[],
        }
    }
}

/// One of the fonts, whose file names the skin.ini chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Circle,
    Score,
    Combo,
}

impl Font {
    /// The skin.ini option that chooses its file names.
    pub const fn prefix_key(self) -> &'static str {
        match self {
            Font::Circle => "HitCirclePrefix",
            Font::Score => "ScorePrefix",
            Font::Combo => "ComboPrefix",
        }
    }
}

/// What the files of each font of a skin start with.
#[derive(Debug, Clone, Copy)]
pub struct Fonts<'a> {
    pub circle: &'a str,
    pub score: &'a str,
    pub combo: &'a str,
}

impl<'a> Fonts<'a> {
    pub fn prefix(&self, font: Font) -> &'a str {
        match font {
            Font::Circle => self.circle,
            Font::Score => self.score,
            Font::Combo => self.combo,
        }
    }
}

/// Which file names belong to an element. Every name may end in `@2x`.
#[derive(Debug, Clone, Copy)]
enum Stems {
    /// Images of these names, and their frames `name-0`, `name-1`…
    Named(&'static [&'static str]),
    /// The same, with frames that have no dash: `name0`.
    Numbered(&'static str),
    /// Images whose names start with one of these.
    Images(&'static [&'static str]),
    /// The `prefix-…` images of a font.
    Font(Font),
    /// Sounds whose names start with one of these.
    Sounds(&'static [&'static str]),
}

impl Stems {
    fn claims_image(&self, stem: &str) -> bool {
        match *self {
            Stems::Named(names) => names.iter().any(|name| {
                stem.strip_prefix(name).is_some_and(|rest| {
                    rest.is_empty() || rest.strip_prefix('-').is_some_and(is_number)
                })
            }),
            Stems::Numbered(name) => stem
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || is_number(rest)),
            Stems::Images(starts) => starts.iter().any(|start| stem.starts_with(start)),
            // Fonts depend on the skin.ini, so they are matched apart.
            Stems::Font(_) | Stems::Sounds(_) => false,
        }
    }

    fn claims_sound(&self, stem: &str) -> bool {
        match *self {
            Stems::Sounds(starts) => starts.iter().any(|start| stem.starts_with(start)),
            _ => false,
        }
    }
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// One thing of a skin that can be chosen on its own.
#[derive(Debug)]
pub struct Element {
    pub group: Group,
    pub label: &'static str,
    stems: Stems,
    /// The skin.ini options that go with it; without them it looks different.
    pub ini_keys: &'static [&'static str],
}

impl Element {
    const fn with_keys(mut self, ini_keys: &'static [&'static str]) -> Self {
        self.ini_keys = ini_keys;
        self
    }

    pub fn font(&self) -> Option<Font> {
        match self.stems {
            Stems::Font(font) => Some(font),
            _ => None,
        }
    }
}

const fn element(group: Group, label: &'static str, stems: Stems) -> Element {
    Element {
        group,
        label,
        stems,
        ini_keys: &[],
    }
}

const fn named(group: Group, label: &'static str, names: &'static [&'static str]) -> Element {
    element(group, label, Stems::Named(names))
}

const fn images(group: Group, label: &'static str, starts: &'static [&'static str]) -> Element {
    element(group, label, Stems::Images(starts))
}

const fn font(group: Group, label: &'static str, font: Font) -> Element {
    element(group, label, Stems::Font(font))
}

const fn sounds(label: &'static str, starts: &'static [&'static str]) -> Element {
    element(Group::Sounds, label, Stems::Sounds(starts))
}

use Group::{
    Countdown, Cursor, Health, HitCircles, InputOverlay, Judgements, Menus, Ranking, Score,
    SliderEnds, Sliders, Spinner,
};

/// Grouped as [`Group::ALL`]. A file goes to the first element that claims it,
/// so the catch-all of a group comes after the names it must not take.
const ELEMENTS: &[Element] = &[
    named(Cursor, "Cursor", &["cursor", "cursor-ripple"]).with_keys(&[
        "CursorCentre",
        "CursorExpand",
        "CursorRotate",
    ]),
    named(Cursor, "Cursor middle", &["cursormiddle"]),
    named(Cursor, "Cursor trail", &["cursortrail"]).with_keys(&["CursorTrailRotate"]),
    named(Cursor, "Cursor smoke", &["cursor-smoke"]),
    named(HitCircles, "Hit circle", &["hitcircle"]),
    named(HitCircles, "Hit circle overlay", &["hitcircleoverlay"]).with_keys(&[
        "HitCircleOverlayAboveNumber",
        // osu! also accepts this misspelling, common in old skins.
        "HitCircleOverlayAboveNumer",
    ]),
    named(HitCircles, "Approach circle", &["approachcircle"]),
    named(HitCircles, "Follow points", &["followpoint"]),
    font(HitCircles, "Numbers", Font::Circle)
        .with_keys(&[Font::Circle.prefix_key(), "HitCircleOverlap"]),
    named(SliderEnds, "Start circle", &["sliderstartcircle"]),
    named(
        SliderEnds,
        "Start circle overlay",
        &["sliderstartcircleoverlay"],
    ),
    named(SliderEnds, "End circle", &["sliderendcircle"]),
    named(
        SliderEnds,
        "End circle overlay",
        &["sliderendcircleoverlay"],
    ),
    named(SliderEnds, "Reverse arrow", &["reversearrow"]),
    element(Sliders, "Slider ball", Stems::Numbered("sliderb")).with_keys(&[
        "AllowSliderBallTint",
        "SliderBallFlip",
        "SliderBallFrames",
        "SliderBall",
    ]),
    named(Sliders, "Ball back", &["sliderb-nd"]),
    named(Sliders, "Ball shine", &["sliderb-spec"]),
    named(Sliders, "Follow circle", &["sliderfollowcircle"]),
    named(
        Sliders,
        "Slider ticks and points",
        &["sliderscorepoint", "sliderpoint10", "sliderpoint30"],
    ),
    named(Spinner, "Approach circle", &["spinner-approachcircle"]),
    named(Spinner, "Background", &["spinner-background"]),
    named(Spinner, "Bottom", &["spinner-bottom"]),
    named(Spinner, "Circle", &["spinner-circle"]),
    named(Spinner, "Clear", &["spinner-clear"]),
    named(Spinner, "Glow", &["spinner-glow"]),
    named(Spinner, "Metre", &["spinner-metre"]),
    named(Spinner, "Middle", &["spinner-middle", "spinner-middle2"]),
    named(Spinner, "osu! text", &["spinner-osu"]),
    named(Spinner, "RPM", &["spinner-rpm"]),
    named(Spinner, "Spin", &["spinner-spin"]),
    named(Spinner, "Top", &["spinner-top"]),
    named(Spinner, "Warning", &["spinner-warning"]),
    images(Spinner, "Other spinner images", &["spinner-"]),
    named(Judgements, "Miss", &["hit0"]),
    named(Judgements, "50", &["hit50"]),
    named(Judgements, "100", &["hit100"]),
    named(Judgements, "100 (katu)", &["hit100k"]),
    named(Judgements, "300", &["hit300"]),
    named(Judgements, "300 (geki)", &["hit300g"]),
    named(Judgements, "300 (katu)", &["hit300k"]),
    named(Judgements, "50 particles", &["particle50"]),
    named(Judgements, "100 particles", &["particle100"]),
    named(Judgements, "300 particles", &["particle300"]),
    named(
        Judgements,
        "Lighting",
        &["lighting", "lightingn", "lightingl"],
    ),
    font(Score, "Score font", Font::Score).with_keys(&[Font::Score.prefix_key(), "ScoreOverlap"]),
    font(Score, "Combo font", Font::Combo).with_keys(&[Font::Combo.prefix_key(), "ComboOverlap"]),
    named(
        Score,
        "Grades in play",
        &[
            "ranking-xh-small",
            "ranking-x-small",
            "ranking-sh-small",
            "ranking-s-small",
            "ranking-a-small",
            "ranking-b-small",
            "ranking-c-small",
            "ranking-d-small",
        ],
    ),
    named(Health, "Background", &["scorebar-bg"]),
    named(Health, "Fill", &["scorebar-colour"]),
    named(Health, "Ki", &["scorebar-ki"]),
    named(Health, "Ki, low", &["scorebar-kidanger"]),
    named(Health, "Ki, very low", &["scorebar-kidanger2"]),
    named(Health, "Marker", &["scorebar-marker"]),
    named(Countdown, "Ready", &["ready"]),
    named(Countdown, "Count 1", &["count1"]),
    named(Countdown, "Count 2", &["count2"]),
    named(Countdown, "Count 3", &["count3"]),
    named(Countdown, "Go", &["go"]),
    named(Countdown, "Section pass", &["section-pass"]),
    named(Countdown, "Section fail", &["section-fail"]),
    named(InputOverlay, "Background", &["inputoverlay-background"]),
    named(InputOverlay, "Keys", &["inputoverlay-key"]).with_keys(&["InputOverlayText"]),
    images(InputOverlay, "Other overlay images", &["inputoverlay-"]),
    named(Menus, "Menu background", &["menu-background"]),
    named(Menus, "Back button", &["menu-back"]),
    named(Menus, "Menu button", &["menu-button-background"]),
    named(Menus, "Snow", &["menu-snow"]),
    images(Menus, "Other menu images", &["menu-"]),
    images(Menus, "Buttons", &["button-"]),
    images(Menus, "Mod icons", &["selection-mod-"]),
    images(Menus, "Song select buttons", &["selection-"]),
    images(Menus, "Mode icons", &["mode-"]),
    images(Menus, "Options images", &["options-"]),
    named(Menus, "Welcome text", &["welcome_text"]),
    named(Menus, "Skip button", &["play-skip"]),
    images(Menus, "Pause screen", &["pause-"]),
    named(Menus, "Fail background", &["fail-background"]),
    named(Menus, "Star", &["star"]),
    named(Menus, "Star 2", &["star2"]),
    named(Ranking, "Panel", &["ranking-panel"]),
    named(
        Ranking,
        "Big grades",
        &[
            "ranking-xh",
            "ranking-x",
            "ranking-sh",
            "ranking-s",
            "ranking-a",
            "ranking-b",
            "ranking-c",
            "ranking-d",
        ],
    ),
    named(Ranking, "Title", &["ranking-title"]),
    named(Ranking, "Graph", &["ranking-graph"]),
    named(Ranking, "Accuracy", &["ranking-accuracy"]),
    named(Ranking, "Max combo", &["ranking-maxcombo"]),
    named(Ranking, "Perfect", &["ranking-perfect"]),
    named(Ranking, "Winner", &["ranking-winner"]),
    images(Ranking, "Other ranking images", &["ranking-"]),
    sounds("Hitsounds", &["normal-", "soft-", "drum-"]).with_keys(&["LayeredHitSounds"]),
    sounds("Combo break", &["combobreak"]),
    sounds(
        "Menu sounds",
        &[
            "menu",
            "click-",
            "select-",
            "back-button-",
            "check-",
            "key-",
        ],
    ),
    sounds("Other sounds", &[""]).with_keys(&["SpinnerFrequencyModulate"]),
];

/// An element, by its place in the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ElementId(usize);

impl ElementId {
    pub fn all() -> impl Iterator<Item = ElementId> {
        (0..ELEMENTS.len()).map(ElementId)
    }

    pub fn of_font(font: Font) -> ElementId {
        font_place(font)
    }

    /// The image element that claims a file of this name, such as `sliderb`.
    pub fn of_image_name(stem: &str) -> Option<ElementId> {
        ElementId::all().find(|id| id.element().stems.claims_image(stem))
    }

    pub fn element(self) -> &'static Element {
        &ELEMENTS[self.0]
    }

    /// Where the element is in the table, to index what is kept for each.
    pub fn index(self) -> usize {
        self.0
    }
}

/// How many elements there are.
pub fn count() -> usize {
    ELEMENTS.len()
}

/// The elements a file belongs to. A file of none always comes from the base
/// skin. Only fonts with the same prefix share a file.
///
/// It runs for every file of every skin, so it does not allocate a list.
pub fn elements_of_file(file: &str, fonts: Fonts) -> impl Iterator<Item = ElementId> {
    let lower = file.to_lowercase();
    let (stem, extension) = lower.rsplit_once('.').unwrap_or((&lower, ""));
    let stem = stem.strip_suffix("@2x").unwrap_or(stem);
    // osu! only plays sounds at the top of the folder.
    let is_sound = matches!(extension, "wav" | "ogg" | "mp3") && !lower.contains('/');
    let is_image = is_image_file(&lower);

    let by_font = FONT_PLACES.map(|(font, id)| {
        let is_of_it = is_image && is_of_font(stem, fonts.prefix(font));
        is_of_it.then_some(id)
    });
    let by_name = if by_font.iter().any(Option::is_some) {
        None
    } else if is_sound {
        first_element(|stems| stems.claims_sound(stem))
    } else if is_image {
        first_element(|stems| stems.claims_image(stem))
    } else {
        None
    };
    by_font.into_iter().chain([by_name]).flatten()
}

/// Whether the name is of a picture, as opposed to a sound or the skin.ini.
pub fn is_image_file(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        ["png", "jpg", "jpeg"]
            .iter()
            .any(|image| extension.eq_ignore_ascii_case(image))
    })
}

fn first_element(claims: impl Fn(&Stems) -> bool) -> Option<ElementId> {
    ELEMENTS
        .iter()
        .position(|e| claims(&e.stems))
        .map(ElementId)
}

/// Where each font is in the table.
const FONT_PLACES: [(Font, ElementId); 3] = [
    (Font::Circle, font_place(Font::Circle)),
    (Font::Score, font_place(Font::Score)),
    (Font::Combo, font_place(Font::Combo)),
];

const fn font_place(wanted: Font) -> ElementId {
    let mut place = 0;
    loop {
        if let Stems::Font(font) = ELEMENTS[place].stems {
            if font as u8 == wanted as u8 {
                return ElementId(place);
            }
        }
        place += 1;
    }
}

fn is_of_font(stem: &str, prefix: &str) -> bool {
    let (stem, prefix) = (stem.as_bytes(), prefix.as_bytes());
    stem.get(prefix.len()) == Some(&b'-') && stem[..prefix.len()].eq_ignore_ascii_case(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Fonts<'static> {
        Fonts {
            circle: "default",
            score: "score",
            combo: "combo",
        }
    }

    /// The labels of every element that owns the file.
    fn owners_of(file: &str, fonts: Fonts) -> Vec<&'static str> {
        elements_of_file(file, fonts)
            .map(|id| id.element().label)
            .collect()
    }

    fn assert_owned(cases: &[(&str, &str)]) {
        for (file, label) in cases {
            assert_eq!(owners_of(file, fonts()), [*label], "{file}");
        }
    }

    fn assert_unclaimed(files: &[&str]) {
        for file in files {
            assert!(owners_of(file, fonts()).is_empty(), "{file}");
        }
    }

    #[test]
    fn a_name_covers_its_frames_and_high_resolution_but_no_other_names() {
        assert_owned(&[
            ("hit300.png", "300"),
            ("Hit300@2x.PNG", "300"),
            ("hit300-0.png", "300"),
            ("hit300-12@2x.png", "300"),
            ("hit300g.png", "300 (geki)"),
            ("hit300k-0.png", "300 (katu)"),
            ("hit100k.png", "100 (katu)"),
            ("cursor.png", "Cursor"),
            ("cursortrail@2x.png", "Cursor trail"),
            ("cursormiddle.png", "Cursor middle"),
            ("cursor-smoke.png", "Cursor smoke"),
            ("hitcircle.png", "Hit circle"),
            ("hitcircleoverlay-0.png", "Hit circle overlay"),
        ]);
        assert_unclaimed(&["hit300x.png", "cursors.png", "hitcircleselect.png"]);
    }

    #[test]
    fn slider_ball_frames_are_numbered_without_a_dash() {
        assert_owned(&[
            ("sliderb.png", "Slider ball"),
            ("sliderb0.png", "Slider ball"),
            ("sliderb10@2x.png", "Slider ball"),
            ("sliderb-nd.png", "Ball back"),
            ("sliderb-spec@2x.png", "Ball shine"),
            ("sliderfollowcircle-0.png", "Follow circle"),
            ("sliderstartcircle.png", "Start circle"),
            ("sliderstartcircleoverlay.png", "Start circle overlay"),
            ("sliderendcircleoverlay.png", "End circle overlay"),
            ("reversearrow.png", "Reverse arrow"),
            ("sliderpoint30.png", "Slider ticks and points"),
        ]);
    }

    #[test]
    fn the_fonts_are_told_apart_from_names_that_start_alike() {
        assert_owned(&[
            ("score-0.png", "Score font"),
            ("score-percent@2x.png", "Score font"),
            ("combo-x.png", "Combo font"),
            ("default-1.png", "Numbers"),
            ("scorebar-bg.png", "Background"),
            ("scorebar-colour-3.png", "Fill"),
            ("scorebar-kidanger2.png", "Ki, very low"),
        ]);
        assert_unclaimed(&["scoreentry-0.png", "default.png"]);
    }

    #[test]
    fn a_font_can_be_in_folders_and_shared() {
        let fonts = Fonts {
            circle: "Fonts/num",
            score: "nums",
            combo: "nums",
        };
        assert_eq!(owners_of("fonts/Num-1.png", fonts), ["Numbers"]);
        assert_eq!(owners_of("nums-1.png", fonts), ["Score font", "Combo font"]);
    }

    #[test]
    fn ranking_grades_shown_in_play_are_not_the_ranking_screen() {
        for grade in ["x", "xh", "s", "sh", "a", "b", "c", "d"] {
            assert_owned(&[
                (&format!("ranking-{grade}-small@2x.png"), "Grades in play"),
                (&format!("ranking-{grade}.png"), "Big grades"),
            ]);
        }
        assert_owned(&[
            ("ranking-panel.png", "Panel"),
            ("ranking-anything.png", "Other ranking images"),
        ]);
    }

    #[test]
    fn prefixes_go_to_the_more_exact_name_first() {
        assert_owned(&[
            ("spinner-circle.png", "Circle"),
            ("spinner-new-thing.png", "Other spinner images"),
            ("inputoverlay-key.png", "Keys"),
            ("menu-back-0@2x.png", "Back button"),
            ("menu-background.jpg", "Menu background"),
            ("menu-button-background.png", "Menu button"),
            ("selection-mod-hidden.png", "Mod icons"),
            ("selection-mode.png", "Song select buttons"),
            ("mode-osu-small.png", "Mode icons"),
            ("star.png", "Star"),
            ("star2@2x.png", "Star 2"),
            ("fail-background.png", "Fail background"),
            ("go.png", "Go"),
            ("count1.png", "Count 1"),
            ("section-pass.png", "Section pass"),
            ("lightingN.png", "Lighting"),
        ]);
        assert_unclaimed(&["gosh.png", "skin.ini", "readme.png", "starfield.png"]);
    }

    #[test]
    fn every_sound_is_claimed_by_a_sound_element() {
        assert_owned(&[
            ("normal-hitnormal.wav", "Hitsounds"),
            ("Soft-SliderTick.ogg", "Hitsounds"),
            ("drum-hitclap.mp3", "Hitsounds"),
            ("combobreak.ogg", "Combo break"),
            ("menuhit.wav", "Menu sounds"),
            ("click-short.wav", "Menu sounds"),
            ("applause.mp3", "Other sounds"),
            ("count1s.wav", "Other sounds"),
            ("spinnerspin.ogg", "Other sounds"),
            ("cursor.wav", "Other sounds"),
        ]);
    }

    #[test]
    fn every_element_is_listed_under_its_group_once() {
        let listed: Vec<ElementId> = Group::ALL.iter().flat_map(|g| g.elements()).collect();
        assert_eq!(listed, ElementId::all().collect::<Vec<_>>());
    }

    #[test]
    fn a_sound_in_a_folder_is_not_one_osu_plays() {
        assert_unclaimed(&["old/normal-hitnormal.wav", "extras/applause.mp3"]);
    }

    #[test]
    fn an_element_is_found_by_the_name_the_preview_asks_for() {
        assert_eq!(
            ElementId::of_image_name("sliderb").unwrap().element().label,
            "Slider ball"
        );
        assert_eq!(
            ElementId::of_image_name("hit300g").unwrap().element().label,
            "300 (geki)"
        );
    }

    #[test]
    fn a_group_moves_its_own_ini_keys_as_well_as_those_of_its_elements() {
        let keys = |name| ElementId::of_image_name(name).unwrap().element().ini_keys;
        assert!(keys("cursor").contains(&"CursorRotate"));
        assert!(keys("cursortrail").contains(&"CursorTrailRotate"));
        assert!(keys("sliderb").contains(&"SliderBall"));
        assert!(Group::Sliders.ini_keys().contains(&"SliderBorder"));
        let sound_keys: Vec<_> = Group::Sounds
            .elements()
            .flat_map(|id| id.element().ini_keys)
            .collect();
        assert_eq!(
            sound_keys,
            [&"LayeredHitSounds", &"SpinnerFrequencyModulate"]
        );
    }
}
