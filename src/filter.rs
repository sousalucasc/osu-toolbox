//! Beatmap search in the style of osu! itself: free text mixed with
//! conditions, such as `camellia stars>6 ar>=9 bpm<200`.

use crate::osu::osu_db::Beatmap;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Field {
    Stars,
    Ar,
    Od,
    Cs,
    Hp,
    Bpm,
    Length,
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    words: Vec<String>,
    conditions: Vec<(Field, Op, f32)>,
}

impl Filter {
    pub fn parse(query: &str) -> Self {
        let mut filter = Self::default();
        for token in query.to_lowercase().split_whitespace() {
            match condition(token) {
                Some(condition) => filter.conditions.push(condition),
                None => filter.words.push(token.to_owned()),
            }
        }
        filter
    }

    pub fn matches(&self, map: &Beatmap) -> bool {
        self.words.iter().all(|word| map.search.contains(word))
            && self.conditions.iter().all(|&(field, op, wanted)| {
                let value = match field {
                    Field::Stars => map.stars,
                    Field::Ar => map.ar,
                    Field::Od => map.od,
                    Field::Cs => map.cs,
                    Field::Hp => map.hp,
                    Field::Bpm => map.bpm.round(),
                    Field::Length => map.length_secs as f32,
                };
                match op {
                    Op::Less => value < wanted,
                    Op::LessEqual => value <= wanted + 0.001,
                    Op::Greater => value > wanted,
                    Op::GreaterEqual => value >= wanted - 0.001,
                    Op::Equal => (value - wanted).abs() < 0.05,
                }
            })
    }
}

fn condition(token: &str) -> Option<(Field, Op, f32)> {
    let start = token.find(['<', '>', '='])?;
    let (key, rest) = token.split_at(start);
    let field = match key {
        "stars" | "star" | "sr" => Field::Stars,
        "ar" => Field::Ar,
        "od" => Field::Od,
        "cs" => Field::Cs,
        "hp" => Field::Hp,
        "bpm" => Field::Bpm,
        "length" | "len" => Field::Length,
        _ => return None,
    };
    let (op, value) = if let Some(v) = rest.strip_prefix("<=") {
        (Op::LessEqual, v)
    } else if let Some(v) = rest.strip_prefix(">=") {
        (Op::GreaterEqual, v)
    } else if let Some(v) = rest.strip_prefix('<') {
        (Op::Less, v)
    } else if let Some(v) = rest.strip_prefix('>') {
        (Op::Greater, v)
    } else {
        (Op::Equal, rest.trim_start_matches('='))
    };
    Some((field, op, value.replace(',', ".").parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> Beatmap {
        Beatmap {
            search: "camellia ghost [extra]".into(),
            stars: 6.4,
            ar: 9.3,
            bpm: 219.6,
            length_secs: 130,
            ..Default::default()
        }
    }

    #[test]
    fn combines_text_and_conditions() {
        let hit = |q: &str| Filter::parse(q).matches(&map());
        assert!(hit(""));
        assert!(hit("GHOST stars>6 ar>=9.3 bpm=220 length<140"));
        assert!(hit("stars>6,3"));
        assert!(!hit("ghost stars>7"));
        assert!(!hit("other"));
        // A half-typed condition counts as text.
        assert!(!hit("stars>"));
    }
}
