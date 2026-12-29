//! The colors a skin.ini can set, and the ones chosen for the mix.

use super::ini;

pub type Rgb = [u8; 3];

/// osu! takes no more combo colors than this.
pub const MAX_COMBO: usize = 8;

/// The combo colors of a skin that sets none.
pub const DEFAULT_COMBO: [Rgb; 4] = [[255, 192, 0], [0, 202, 0], [18, 124, 255], [242, 24, 57]];

/// A color of the skin.ini other than the combo ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    SliderBorder,
    SliderTrack,
    SliderBall,
    SpinnerBackground,
    SongSelectActiveText,
    SongSelectInactiveText,
    MenuGlow,
    InputOverlayText,
    StarBreakAdditive,
}

impl Color {
    pub const ALL: [Color; 9] = [
        Color::SliderBorder,
        Color::SliderTrack,
        Color::SliderBall,
        Color::SpinnerBackground,
        Color::SongSelectActiveText,
        Color::SongSelectInactiveText,
        Color::MenuGlow,
        Color::InputOverlayText,
        Color::StarBreakAdditive,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Color::SliderBorder => "SliderBorder",
            Color::SliderTrack => "SliderTrackOverride",
            Color::SliderBall => "SliderBall",
            Color::SpinnerBackground => "SpinnerBackground",
            Color::SongSelectActiveText => "SongSelectActiveText",
            Color::SongSelectInactiveText => "SongSelectInactiveText",
            Color::MenuGlow => "MenuGlow",
            Color::InputOverlayText => "InputOverlayText",
            Color::StarBreakAdditive => "StarBreakAdditive",
        }
    }

    fn of_key(key: &str) -> Option<Color> {
        let mut colors = Color::ALL.into_iter();
        colors.find(|color| color.key().eq_ignore_ascii_case(key))
    }

    /// What osu! uses without one. The track and the ball follow the combo.
    pub fn default_value(self) -> Option<Rgb> {
        match self {
            Color::SliderTrack | Color::SliderBall => None,
            Color::SliderBorder | Color::SongSelectInactiveText => Some([255, 255, 255]),
            Color::SpinnerBackground => Some([100, 100, 100]),
            Color::SongSelectActiveText | Color::InputOverlayText => Some([0, 0, 0]),
            Color::MenuGlow => Some([0, 78, 155]),
            Color::StarBreakAdditive => Some([255, 182, 193]),
        }
    }
}

/// `255,192,0`, with or without spaces. An alpha after it is ignored.
pub fn parse_rgb(text: &str) -> Option<Rgb> {
    let mut parts = text.split(',').map(|part| part.trim().parse::<u8>().ok());
    let mut next = || parts.next().flatten();
    Some([next()?, next()?, next()?])
}

fn to_ini_value(rgb: Rgb) -> String {
    let [red, green, blue] = rgb;
    format!("{red},{green},{blue}")
}

fn combo_key(number: usize) -> String {
    format!("Combo{number}")
}

/// The place of a `ComboN` key, counted from 0.
fn combo_place(key: &str) -> Option<usize> {
    let (word, number) = key.split_at_checked(5)?;
    if !word.eq_ignore_ascii_case("combo") || number.len() != 1 {
        return None;
    }
    let number: usize = number.parse().ok()?;
    (1..=MAX_COMBO).contains(&number).then(|| number - 1)
}

/// Whether the key belongs to the [Colours] section.
pub fn is_color_key(key: &str) -> bool {
    combo_place(key).is_some() || Color::of_key(key).is_some()
}

/// The colors a skin.ini sets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Colors {
    /// Empty leaves them to osu!.
    pub combo: Vec<Rgb>,
    singles: [Option<Rgb>; Color::ALL.len()],
}

impl Colors {
    /// Goes through the ini once, as every skin is read when listing them.
    pub fn read(ini: &str) -> Self {
        let mut combo = [None; MAX_COMBO];
        let mut singles = [None; Color::ALL.len()];
        for (key, value) in ini::settings(ini) {
            if let Some(place) = combo_place(key) {
                combo[place].get_or_insert(value);
            } else if let Some(color) = Color::of_key(key) {
                singles[color as usize].get_or_insert(value);
            }
        }
        Self {
            combo: combo.into_iter().flatten().filter_map(parse_rgb).collect(),
            singles: singles.map(|value| value.and_then(parse_rgb)),
        }
    }

    pub fn get(&self, color: Color) -> Option<Rgb> {
        self.singles[color as usize]
    }

    /// The combo colors osu! plays with.
    pub fn combo_shown(&self) -> &[Rgb] {
        if self.combo.is_empty() {
            &DEFAULT_COMBO
        } else {
            &self.combo
        }
    }
}

/// What was chosen for one color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorChoice {
    /// What the mix already has.
    #[default]
    FromMix,
    OsuDefault,
    Value(Rgb),
}

impl ColorChoice {
    /// The color of another skin, which may leave it to osu!.
    fn of(value: Option<Rgb>) -> Self {
        value.map_or(ColorChoice::OsuDefault, ColorChoice::Value)
    }

    fn applied_to(self, mix: Option<Rgb>) -> Option<Rgb> {
        match self {
            ColorChoice::FromMix => mix,
            ColorChoice::OsuDefault => None,
            ColorChoice::Value(rgb) => Some(rgb),
        }
    }
}

/// The colors chosen over the ones the mix already has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColorChoices {
    /// `None` keeps them. An empty list leaves them to osu!.
    pub combo: Option<Vec<Rgb>>,
    pub(super) singles: [ColorChoice; Color::ALL.len()],
}

impl ColorChoices {
    /// Every color of another skin, including the ones it leaves to osu!.
    pub fn all_from(colors: &Colors) -> Self {
        Self {
            combo: Some(colors.combo.clone()),
            singles: colors.singles.map(ColorChoice::of),
        }
    }

    pub fn set(&mut self, color: Color, value: Option<Rgb>) {
        self.singles[color as usize] = ColorChoice::of(value);
    }

    pub fn use_from_mix(&mut self, color: Color) {
        self.singles[color as usize] = ColorChoice::FromMix;
    }

    /// The colors of the result, over those of the mix.
    pub fn applied_to(&self, mix: &Colors) -> Colors {
        Colors {
            combo: self.combo.clone().unwrap_or_else(|| mix.combo.clone()),
            singles: Color::ALL.map(|color| {
                let chosen = self.singles[color as usize];
                chosen.applied_to(mix.get(color))
            }),
        }
    }

    pub fn is_changed(&self, color: Color, mix: &Colors) -> bool {
        self.applied_to(mix).get(color) != mix.get(color)
    }

    pub fn is_combo_changed(&self, mix: &Colors) -> bool {
        self.combo.as_ref().is_some_and(|combo| *combo != mix.combo)
    }

    /// How many colors differ from the mix, the combo ones counting as one.
    pub fn count_changed(&self, mix: &Colors) -> usize {
        let singles = Color::ALL.iter().filter(|c| self.is_changed(**c, mix));
        singles.count() + usize::from(self.is_combo_changed(mix))
    }

    /// The skin.ini with the chosen colors in it.
    pub fn apply(&self, mut ini: String) -> String {
        if let Some(combo) = &self.combo {
            // Each key goes right under the header, so the last is set first.
            for number in (1..=MAX_COMBO).rev() {
                let value = combo.get(number - 1).map(|rgb| to_ini_value(*rgb));
                ini = ini::set(&ini, &combo_key(number), value.as_deref());
            }
        }
        for color in Color::ALL {
            let value = match self.singles[color as usize] {
                ColorChoice::FromMix => continue,
                ColorChoice::OsuDefault => None,
                ColorChoice::Value(rgb) => Some(to_ini_value(rgb)),
            };
            ini = ini::set(&ini, color.key(), value.as_deref());
        }
        ini
    }
}

#[cfg(test)]
mod tests {
    use super::super::ini;
    use super::*;

    #[test]
    fn reads_colors_with_or_without_spaces_and_alpha() {
        assert_eq!(parse_rgb("255,192,0"), Some([255, 192, 0]));
        assert_eq!(parse_rgb("255, 0, 255, 128"), Some([255, 0, 255]));
        assert_eq!(parse_rgb("255,0"), None);
        assert_eq!(parse_rgb("300,0,0"), None);
        assert_eq!(parse_rgb("red"), None);
    }

    #[test]
    fn reads_what_an_ini_sets_and_skips_the_rest() {
        let ini = "[Colours]\nCombo1: 1,1,1\nCombo3: 3, 3, 3, 3\nMenuGlow: 9,9,9\nSliderBall: x\n";
        let colors = Colors::read(ini);
        assert_eq!(colors.combo, [[1, 1, 1], [3, 3, 3]]);
        assert_eq!(colors.get(Color::MenuGlow), Some([9, 9, 9]));
        assert_eq!(colors.get(Color::SliderBall), None);
    }

    #[test]
    fn without_its_own_a_color_is_the_one_of_osu() {
        let none = Colors::default();
        assert_eq!(
            none.combo_shown(),
            [[255, 192, 0], [0, 202, 0], [18, 124, 255], [242, 24, 57]]
        );
        let defaults = Color::ALL.map(|color| (color.key(), color.default_value()));
        assert_eq!(
            defaults,
            [
                ("SliderBorder", Some([255, 255, 255])),
                ("SliderTrackOverride", None),
                ("SliderBall", None),
                ("SpinnerBackground", Some([100, 100, 100])),
                ("SongSelectActiveText", Some([0, 0, 0])),
                ("SongSelectInactiveText", Some([255, 255, 255])),
                ("MenuGlow", Some([0, 78, 155])),
                ("InputOverlayText", Some([0, 0, 0])),
                ("StarBreakAdditive", Some([255, 182, 193])),
            ]
        );
    }

    #[test]
    fn every_color_key_goes_to_the_colours_section() {
        let ini = "[General]\nName: a\n[Colours]\n[Fonts]\nScorePrefix: s\n";
        let mut keys: Vec<String> = Color::ALL.map(|c| c.key().to_owned()).to_vec();
        keys.extend((1..=8).map(|n| format!("Combo{n}")));
        for key in keys {
            let new = ini::set(ini, &key, Some("1,2,3"));
            let expected = format!("[Colours]\r\n{key}: 1,2,3\r\n[Fonts]");
            assert!(new.contains(&expected), "{key}: {new:?}");
        }
    }

    #[test]
    fn nothing_chosen_leaves_the_ini_untouched() {
        let ini = "[Colours]\nCombo1 : 1, 1, 1\n";
        assert_eq!(ColorChoices::default().apply(ini.to_owned()), ini);
    }

    #[test]
    fn choices_are_written_as_r_g_b() {
        let mut choices = ColorChoices::default();
        choices.set(Color::MenuGlow, Some([1, 2, 3]));
        choices.combo = Some(vec![[4, 5, 6], [7, 8, 9]]);
        let ini = choices.apply("[General]\n".to_owned());
        assert!(ini.contains("Combo1: 4,5,6\r\nCombo2: 7,8,9"), "{ini:?}");
        assert_eq!(ini::get(&ini, "MenuGlow"), Some("1,2,3"));
    }

    #[test]
    fn fewer_combo_colors_remove_the_extra_ones_outside_mania() {
        let ini = "[Colours]\nCombo1: 1,1,1\nCombo2: 2,2,2\nCombo3: 3,3,3\nCombo8: 8,8,8\n\
                   [Mania]\nCombo2: 5,5,5\n";
        let choices = ColorChoices {
            combo: Some(vec![[9, 9, 9]]),
            ..Default::default()
        };
        let new = choices.apply(ini.to_owned());
        assert_eq!(Colors::read(&new).combo, [[9, 9, 9]]);
        assert!(new.contains("[Mania]\r\nCombo2: 5,5,5"), "{new:?}");
    }

    #[test]
    fn a_color_left_to_osu_is_removed() {
        let mut choices = ColorChoices::default();
        choices.set(Color::SliderBall, None);
        let new = choices.apply("[Colours]\nSliderBall: 1,1,1\n".to_owned());
        assert_eq!(ini::get(&new, "SliderBall"), None);
    }

    #[test]
    fn copying_all_colors_takes_the_missing_ones_too() {
        let donor = Colors::read("[Colours]\nCombo1: 1,1,1\nSliderBorder: 2,2,2\n");
        let choices = ColorChoices::all_from(&donor);
        let base = "[Colours]\nCombo1: 7,7,7\nCombo2: 7,7,7\nMenuGlow: 7,7,7\n";
        assert_eq!(Colors::read(&choices.apply(base.to_owned())), donor);
    }

    #[test]
    fn counts_only_what_differs_from_the_base() {
        let base = Colors::read("[Colours]\nMenuGlow: 1,1,1\n");
        let mut choices = ColorChoices::default();
        assert_eq!(choices.count_changed(&base), 0);
        choices.set(Color::MenuGlow, Some([1, 1, 1]));
        choices.combo = Some(Vec::new());
        assert_eq!(choices.count_changed(&base), 0);
        choices.set(Color::MenuGlow, Some([2, 2, 2]));
        choices.combo = Some(vec![[1, 1, 1]]);
        assert_eq!(choices.count_changed(&base), 2);
    }
}
