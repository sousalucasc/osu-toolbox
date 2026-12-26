//! Finds osu! beatmap links and ids in any text.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MapLink {
    /// The whole set, with every difficulty.
    Set(i32),
    /// One difficulty, from old links that don't name the set.
    Map(i32),
}

impl MapLink {
    pub fn url(self) -> String {
        match self {
            Self::Set(id) => format!("https://osu.ppy.sh/beatmapsets/{id}"),
            Self::Map(id) => format!("https://osu.ppy.sh/beatmaps/{id}"),
        }
    }
}

/// Finds the beatmaps in the text, in order and without repeats. A number on
/// its own counts as a set id.
pub fn parse(text: &str) -> Vec<MapLink> {
    let mut found = Vec::new();
    for token in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        if let Some(link) = parse_token(token) {
            if !found.contains(&link) {
                found.push(link);
            }
        }
    }
    found
}

fn parse_token(token: &str) -> Option<MapLink> {
    if let Some(id) = whole_id(token) {
        return Some(MapLink::Set(id));
    }
    if !token.contains("ppy.sh/") {
        return None;
    }
    let id_after = |marker: &str| {
        let rest = token.split_once(marker)?.1;
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        whole_id(&rest[..digits])
    };
    id_after("/beatmapsets/")
        .or_else(|| id_after("/s/"))
        .map(MapLink::Set)
        .or_else(|| {
            id_after("/beatmaps/")
                .or_else(|| id_after("/b/"))
                .map(MapLink::Map)
        })
}

fn whole_id(text: &str) -> Option<i32> {
    text.parse().ok().filter(|id| *id > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_kind_of_link() {
        let text = "look https://osu.ppy.sh/beatmapsets/39804#osu/129891, \
                    osu.ppy.sh/b/75 and https://old.ppy.sh/s/1?x=2\n\
                    https://osu.ppy.sh/beatmaps/53 1001825 39804 \
                    https://osu.ppy.sh/users/2 https://example.com/s/9";
        assert_eq!(
            parse(text),
            [
                MapLink::Set(39804),
                MapLink::Map(75),
                MapLink::Set(1),
                MapLink::Map(53),
                MapLink::Set(1001825),
            ]
        );
    }
}
