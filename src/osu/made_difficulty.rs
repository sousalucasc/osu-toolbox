//! Recognizes the difficulties this app made, by their name.

use super::beatmap_file::{Changes, Difficulty};
use super::remix::Mirror;

/// How a difficulty was made from another one.
#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    /// Name of the difficulty it was made from.
    pub original: String,
    pub rate: f32,
    pub pitch: bool,
    pub ar: Option<f32>,
    pub od: Option<f32>,
    pub cs: Option<f32>,
    pub hp: Option<f32>,
    pub mirror: Mirror,
}

impl Recipe {
    /// The changes that make the difficulty again from `original`.
    pub fn changes(&self, original: Difficulty, mode: u8) -> Changes {
        let difficulty = Difficulty {
            ar: self.ar.unwrap_or(original.ar),
            od: self.od.unwrap_or(original.od),
            cs: self.cs.unwrap_or(original.cs),
            hp: self.hp.unwrap_or(original.hp),
        };
        Changes {
            difficulty: difficulty.limited(mode),
            rate: self.rate,
            pitch: self.pitch,
            mirror: self.mirror,
            mode,
        }
    }

    /// Takes in one word of the changes. `None` if the app never writes it.
    fn read<'a>(&mut self, word: &str, rest: &mut impl Iterator<Item = &'a str>) -> Option<()> {
        if let Some(rate) = word.strip_suffix('x') {
            self.rate = number_within(rate, 0.5, 2.0)?;
        } else if word == "pitch" && self.rate != 1.0 {
            self.pitch = true;
        } else if word == "mirror" {
            let suffix = format!("mirror {}", rest.next()?);
            self.mirror = Mirror::ALL.into_iter().find(|m| m.suffix() == suffix)?;
        } else {
            let (name, value) = word.split_at_checked(2)?;
            let setting = match name {
                "AR" => &mut self.ar,
                "OD" => &mut self.od,
                "CS" => &mut self.cs,
                "HP" => &mut self.hp,
                _ => return None,
            };
            *setting = Some(number_within(value, 0.0, 11.0)?);
        }
        Some(())
    }
}

/// Undoes `Changes::describe`. `None` if the name was not made that way.
pub fn recipe(difficulty: &str) -> Option<Recipe> {
    let (original, changes) = difficulty.strip_suffix(')')?.rsplit_once(" (")?;
    let mut recipe = Recipe {
        original: original.to_owned(),
        rate: 1.0,
        pitch: false,
        ar: None,
        od: None,
        cs: None,
        hp: None,
        mirror: Mirror::Off,
    };
    let mut words = changes.split(' ');
    while let Some(word) = words.next() {
        recipe.read(word, &mut words)?;
    }
    Some(recipe)
}

fn number_within(text: &str, min: f32, max: f32) -> Option<f32> {
    let number = text.parse().ok()?;
    (min..=max).contains(&number).then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: Difficulty = Difficulty {
        ar: 9.0,
        od: 8.0,
        cs: 4.0,
        hp: 5.0,
    };

    fn assert_undoes(changes: Changes) {
        let name = format!("Hard ({})", changes.describe(&ORIGINAL));
        let recipe = recipe(&name).unwrap_or_else(|| panic!("{name} is not understood"));
        assert_eq!(recipe.original, "Hard", "{name}");
        assert_eq!(recipe.changes(ORIGINAL, changes.mode), changes, "{name}");
    }

    #[test]
    fn undoes_every_name_the_app_makes() {
        let none = Changes::none(ORIGINAL, 0);
        let with = |difficulty| Changes { difficulty, ..none };
        assert_undoes(Changes { rate: 0.9, ..none });
        assert_undoes(Changes {
            rate: 1.25,
            pitch: true,
            ..none
        });
        assert_undoes(with(Difficulty {
            ar: 9.7,
            ..ORIGINAL
        }));
        assert_undoes(with(Difficulty {
            od: 9.6,
            ..ORIGINAL
        }));
        assert_undoes(with(Difficulty {
            cs: 2.0,
            ..ORIGINAL
        }));
        assert_undoes(with(Difficulty {
            hp: 0.0,
            ..ORIGINAL
        }));
        for mirror in [Mirror::Vertical, Mirror::Horizontal, Mirror::Both] {
            assert_undoes(Changes { mirror, ..none });
        }
        // Past 10, which the file only reaches with DT.
        assert_undoes(with(Difficulty {
            ar: 10.6,
            ..ORIGINAL
        }));
        assert_undoes(Changes {
            difficulty: Difficulty {
                ar: 10.6,
                od: 9.6,
                cs: 4.2,
                hp: 6.0,
            },
            rate: 0.85,
            pitch: true,
            mirror: Mirror::Both,
            mode: 0,
        });
    }

    #[test]
    fn keeps_the_parentheses_of_the_original_name() {
        let recipe = recipe("Hard (old) (0.9x)").unwrap();
        assert_eq!((recipe.original.as_str(), recipe.rate), ("Hard (old)", 0.9));
    }

    #[test]
    fn other_names_are_not_recipes() {
        for name in [
            "Hard",
            "Hard (old)",
            "Hard ()",
            "Hard (0.9x remix)",
            "Hard (pitch)",
            "Hard (mirror)",
            "Hard (mirror X)",
            "Hard (ARnan)",
            "Hard (0x)",
            "Hard (0.9x) extra",
            "(0.9x)",
        ] {
            assert_eq!(recipe(name), None, "{name}");
        }
    }
}
