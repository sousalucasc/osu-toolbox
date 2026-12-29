//! Lists skins and creates a new one by mixing parts of several.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use super::beatmap_file::safe_file_name;
use super::reader::invalid;
use color::{Color, ColorChoices, Colors};
use element::{ElementId, Font, Fonts, Group};

pub mod change;
pub mod color;
pub mod element;
mod ini;

/// What a swap is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Group(Group),
    /// Wins over a swap of its group.
    Element(ElementId),
}

#[derive(Debug, Clone)]
pub struct Skin {
    pub name: String,
    pub dir: PathBuf,
    ini: String,
    ini_encoding: ini::Encoding,
    /// Relative paths, with `/`, as they are on disk.
    files: Vec<String>,
    /// Position of each file by its name in lowercase. The app asks for these
    /// many times a second, so they are worked out only once.
    by_name: HashMap<String, usize>,
    /// How many files each element and each group has.
    element_counts: Vec<usize>,
    group_counts: [usize; Group::ALL.len()],
    /// A file that shows each element, if it has images.
    pictures: Vec<Option<usize>>,
    circle_prefix: String,
    score_prefix: String,
    combo_prefix: String,
    /// What its skin.ini sets, read once: the screen asks for them every frame.
    pub colors: Colors,
}

impl Skin {
    fn load(dir: PathBuf) -> io::Result<Self> {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut files = Vec::new();
        list_files(&dir, "", &mut files)?;
        files.sort();
        let (ini, ini_encoding) = files
            .iter()
            .find(|f| f.eq_ignore_ascii_case("skin.ini"))
            .and_then(|f| std::fs::read(dir.join(f)).ok())
            .map(|bytes| ini::decode(&bytes))
            .unwrap_or_default();
        let prefix = |key: &str, default: &str| {
            let chosen = ini_get(&ini, key).map(|v| v.replace('\\', "/").to_lowercase());
            chosen.unwrap_or_else(|| default.to_owned())
        };
        let mut skin = Self {
            name,
            dir,
            by_name: files
                .iter()
                .enumerate()
                .map(|(ix, f)| (f.to_lowercase(), ix))
                .collect(),
            element_counts: vec![0; element::count()],
            group_counts: [0; Group::ALL.len()],
            pictures: vec![None; element::count()],
            circle_prefix: prefix("HitCirclePrefix", "default"),
            score_prefix: prefix("ScorePrefix", "score"),
            combo_prefix: prefix("ComboPrefix", "score"),
            colors: Colors::read(&ini),
            ini,
            ini_encoding,
            files,
        };
        skin.count_files();
        Ok(skin)
    }

    /// Counts the files of each element and group, and picks its picture, so
    /// that the list never goes through the files again.
    fn count_files(&mut self) {
        let mut element_counts = vec![0; element::count()];
        let mut group_counts = [0; Group::ALL.len()];
        let mut pictures = vec![None; element::count()];
        for (ix, file) in self.files.iter().enumerate() {
            let mut counted = None;
            for id in element::owners(file, self.fonts()) {
                element_counts[id.index()] += 1;
                let group = id.element().group;
                // Elements that share a file are all in one group, mostly.
                if counted.replace(group) != Some(group) {
                    group_counts[group as usize] += 1;
                }
                if is_image(file) {
                    pictures[id.index()].get_or_insert(ix);
                }
            }
        }
        self.element_counts = element_counts;
        self.group_counts = group_counts;
        self.pictures = pictures;
    }

    pub fn fonts(&self) -> Fonts<'_> {
        Fonts {
            circle: &self.circle_prefix,
            score: &self.score_prefix,
            combo: &self.combo_prefix,
        }
    }

    /// The image that shows an element in the list of skins.
    pub fn picture(&self, id: ElementId) -> Option<PathBuf> {
        // A one says more about a font than whatever file comes first.
        let one = id.element().font().and_then(|font| {
            let prefix = self.fonts().prefix(font);
            self.image(&format!("{prefix}-1"))
        });
        one.or_else(|| Some(self.dir.join(&self.files[self.pictures[id.index()]?])))
    }

    /// The image of an element, in high resolution if there is one.
    pub fn image(&self, element: &str) -> Option<PathBuf> {
        self.find(element, &["@2x.png", ".png"])
    }

    /// The file of a sound, such as `normal-hitnormal`.
    pub fn sound(&self, name: &str) -> Option<PathBuf> {
        self.find(name, &[".wav", ".mp3", ".ogg"])
    }

    fn find(&self, name: &str, endings: &[&str]) -> Option<PathBuf> {
        let name = name.to_lowercase();
        let ix = endings
            .iter()
            .find_map(|ending| self.by_name.get(&format!("{name}{ending}")))?;
        Some(self.dir.join(&self.files[*ix]))
    }

    /// The image of a hit circle number, in the font the skin uses.
    pub fn circle_number(&self, digit: u8) -> Option<PathBuf> {
        self.image(&format!("{}-{digit}", self.circle_prefix))
    }

    pub fn score_number(&self, digit: u8) -> Option<PathBuf> {
        self.image(&format!("{}-{digit}", self.score_prefix))
    }

    /// An option of the skin.ini.
    pub fn setting(&self, key: &str) -> Option<&str> {
        ini_get(&self.ini, key)
    }

    /// What a skin.ini written from this skin starts as.
    fn ini_or_default(&self) -> String {
        if self.by_name.contains_key("skin.ini") {
            self.ini.clone()
        } else {
            ini::DEFAULT.to_owned()
        }
    }

    pub fn has_ini(&self) -> bool {
        !self.ini.trim().is_empty()
    }

    pub fn count(&self, target: Target) -> usize {
        match target {
            Target::Group(group) => self.group_counts[group as usize],
            Target::Element(id) => self.element_counts[id.index()],
        }
    }
}

fn is_image(file: &str) -> bool {
    !["wav", "mp3", "ogg", "ini"].iter().any(|extension| {
        file.rsplit_once('.')
            .is_some_and(|(_, found)| found.eq_ignore_ascii_case(extension))
    })
}

/// The skin each element is taken from, for a base and its swaps.
struct Choices<'a> {
    base: &'a Skin,
    swaps: &'a [(Target, &'a Skin)],
    /// For each element, the skin that replaces what the base has.
    sources: Vec<Option<&'a Skin>>,
    /// Fonts that have to be copied under another prefix.
    renamed: Vec<(Font, String)>,
}

/// A file a swap brings, and where it goes.
struct FileCopy<'a> {
    skin: &'a Skin,
    from: &'a str,
    to: String,
}

impl<'a> Choices<'a> {
    fn new(base: &'a Skin, swaps: &'a [(Target, &'a Skin)]) -> Self {
        let chosen = |target| swaps.iter().find(|(t, _)| *t == target).map(|(_, s)| *s);
        let sources = ElementId::all()
            .map(|id| {
                let group = Target::Group(id.element().group);
                let source = chosen(Target::Element(id)).or_else(|| chosen(group));
                source.filter(|skin| skin.dir != base.dir)
            })
            .collect();
        let mut choices = Self {
            base,
            swaps,
            sources,
            renamed: Vec::new(),
        };
        choices.renamed = choices.clashing_fonts();
        choices
    }

    fn source(&self, id: ElementId) -> Option<&'a Skin> {
        self.sources[id.index()]
    }

    /// Fonts are told apart only by the prefix of their files. A swapped font
    /// whose prefix another font of the result already uses, for other images,
    /// would change that one too.
    fn clashing_fonts(&self) -> Vec<(Font, String)> {
        let fonts = || ElementId::all().filter_map(|id| Some((id, id.element().font()?)));
        let mut taken: Vec<(String, &Path)> = fonts()
            .filter(|(id, _)| self.source(*id).is_none())
            .map(|(_, font)| {
                let prefix = self.base.fonts().prefix(font).to_owned();
                (prefix, self.base.dir.as_path())
            })
            .collect();
        let mut renamed = Vec::new();
        for (id, font) in fonts() {
            let Some(skin) = self.source(id) else {
                continue;
            };
            let prefix = skin.fonts().prefix(font).to_owned();
            let clashes = taken
                .iter()
                .any(|(used, dir)| *used == prefix && *dir != skin.dir);
            if clashes {
                renamed.push((font, own_prefix(font).to_owned()));
            } else {
                taken.push((prefix, skin.dir.as_path()));
            }
        }
        renamed
    }

    fn new_prefix(&self, font: Font) -> Option<&str> {
        let renamed = self.renamed.iter().find(|(f, _)| *f == font);
        renamed.map(|(_, prefix)| prefix.as_str())
    }

    /// The files that the swaps bring.
    fn copies(&self) -> Vec<FileCopy<'a>> {
        let mut donors: Vec<&Skin> = Vec::new();
        for skin in self.sources.iter().flatten() {
            if !donors.iter().any(|donor| donor.dir == skin.dir) {
                donors.push(skin);
            }
        }
        let mut copies = Vec::new();
        for skin in donors {
            for file in &skin.files {
                for id in element::owners(file, skin.fonts()) {
                    if self.source(id).is_some_and(|s| s.dir == skin.dir) {
                        copies.push(FileCopy {
                            skin,
                            from: file,
                            to: self.destination(id, file),
                        });
                    }
                }
            }
        }
        copies
    }

    fn destination(&self, id: ElementId, file: &str) -> String {
        let prefix = id.element().font().and_then(|font| self.new_prefix(font));
        match (prefix, file.rfind('-')) {
            (Some(prefix), Some(dash)) => format!("{prefix}{}", &file[dash..]),
            _ => file.to_owned(),
        }
    }

    /// Whether the swaps take the place of this file of the base.
    fn replaces(&self, file: &str) -> bool {
        let mut owners = element::owners(file, self.base.fonts()).peekable();
        // A shared font file stays while one of its fonts does.
        owners.peek().is_some() && owners.all(|id| self.source(id).is_some())
    }

    /// The skin.ini with the options that go with what was swapped.
    fn settings(&self, mut ini: String) -> String {
        let mut take = |keys: &[&str], skin: &Skin| {
            for key in keys {
                ini = ini_set(&ini, key, ini_get(&skin.ini, key));
            }
        };
        for &(target, skin) in self.swaps {
            if let Target::Group(group) = target {
                if skin.dir != self.base.dir {
                    take(group.ini_keys(), skin);
                }
            }
        }
        for id in ElementId::all() {
            if let Some(skin) = self.source(id) {
                take(id.element().ini_keys, skin);
            }
        }
        for (font, prefix) in &self.renamed {
            let key = match font {
                Font::Circle => "HitCirclePrefix",
                Font::Score => "ScorePrefix",
                Font::Combo => "ComboPrefix",
            };
            ini = ini_set(&ini, key, Some(prefix));
        }
        ini
    }
}

/// The colors of the base with the swaps, before any color is chosen. Some
/// parts bring colors of their own.
pub fn mixed_colors(base: &Skin, swaps: &[(Target, &Skin)]) -> Colors {
    Colors::read(&Choices::new(base, swaps).settings(base.ini.clone()))
}

/// The prefix given to a font that can't keep its own.
fn own_prefix(font: Font) -> &'static str {
    match font {
        Font::Circle => "toolbox-numbers",
        Font::Score => "toolbox-score",
        Font::Combo => "toolbox-combo",
    }
}

/// Starts the name of the folder a change is prepared in, beside the skin.
const STAGING_PREFIX: &str = ".osu-toolbox-";

/// Every installed skin, in alphabetical order.
pub fn list(osu_dir: &Path) -> io::Result<Vec<Skin>> {
    let mut skins = Vec::new();
    for entry in std::fs::read_dir(osu_dir.join("Skins"))? {
        let entry = entry?;
        let name = entry.file_name();
        let left_over = name.to_string_lossy().starts_with(STAGING_PREFIX);
        if entry.file_type()?.is_dir() && !left_over {
            // One unreadable folder must not hide the others.
            if let Ok(skin) = Skin::load(entry.path()) {
                if !skin.files.is_empty() {
                    skins.push(skin);
                }
            }
        }
    }
    skins.sort_by_key(|s| s.name.to_lowercase());
    Ok(skins)
}

fn list_files(dir: &Path, prefix: &str, out: &mut Vec<String>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            list_files(&entry.path(), &format!("{name}/"), out)?;
        } else if kind.is_file() && is_skin_file(&name) {
            out.push(name);
        }
    }
    Ok(())
}

/// Ignores what is not part of the skin, such as leftover .psd and .rar files.
fn is_skin_file(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        ["png", "jpg", "jpeg", "wav", "ogg", "mp3", "ini"]
            .iter()
            .any(|e| extension.eq_ignore_ascii_case(e))
    })
}

/// Creates the folder `name` with the `base` skin, the swaps and the colors. The
/// source skins are not changed, and an existing skin is never overwritten.
pub fn mix(
    osu_dir: &Path,
    name: &str,
    base: &Skin,
    swaps: &[(Target, &Skin)],
    colors: &ColorChoices,
) -> io::Result<PathBuf> {
    let folder = safe_file_name(name);
    if folder.is_empty() {
        return Err(invalid("choose a name for the skin"));
    }
    let target = osu_dir.join("Skins").join(&folder);
    std::fs::create_dir(&target)?;

    let result = copy_parts(&target, &folder, base, swaps, colors);
    if result.is_err() {
        // Only the folder created just above, so no half-made skin is left.
        let _ = std::fs::remove_dir_all(&target);
    }
    result.map(|()| target)
}

fn copy_parts(
    target: &Path,
    name: &str,
    base: &Skin,
    swaps: &[(Target, &Skin)],
    colors: &ColorChoices,
) -> io::Result<()> {
    let choices = Choices::new(base, swaps);
    // What is swapped in goes first: if two names clash, it wins.
    for copy in choices.copies() {
        copy_new(copy.skin, copy.from, &target.join(copy.to))?;
    }
    for file in &base.files {
        if !choices.replaces(file) && !file.eq_ignore_ascii_case("skin.ini") {
            copy_new(base, file, &target.join(file))?;
        }
    }

    let ini = ini_set(&base.ini_or_default(), "Name", Some(name));
    let ini = colors.apply(choices.settings(ini));
    std::fs::write(
        target.join("skin.ini"),
        ini::encode(&ini, base.ini_encoding),
    )
}

fn copy_new(skin: &Skin, file: &str, to: &Path) -> io::Result<()> {
    if to.exists() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(skin.dir.join(file), to).map(drop)
}

/// A line without the spaces around it and the byte order mark of a first line.
fn without_mark(line: &str) -> &str {
    line.trim_start_matches('\u{feff}').trim()
}

fn ini_entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with("//") {
        return None;
    }
    let (key, value) = line.split_once(':')?;
    let value = value.split("//").next().unwrap_or("").trim();
    Some((key.trim(), value))
}

/// The keys with a value outside the [Mania] sections, which repeat.
fn ini_settings(ini: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut mania = false;
    ini.lines().filter_map(move |line| {
        let header = without_mark(line);
        if header.starts_with('[') {
            mania = header.eq_ignore_ascii_case("[mania]");
            return None;
        }
        let entry = ini_entry(line).filter(|(_, value)| !value.is_empty());
        entry.filter(|_| !mania)
    })
}

/// First match for the key outside the [Mania] sections.
fn ini_get<'a>(ini: &'a str, key: &str) -> Option<&'a str> {
    let mut settings = ini_settings(ini);
    settings.find_map(|(k, value)| k.eq_ignore_ascii_case(key).then_some(value))
}

fn is_color_key(key: &str) -> bool {
    key.starts_with("Combo") && key[5..].parse::<u8>().is_ok()
        || Color::ALL.iter().any(|color| color.key() == key)
}

/// Replaces the key, or removes it if `value` is `None` so the default applies.
fn ini_set(ini: &str, key: &str, value: Option<&str>) -> String {
    let section = match key {
        k if is_color_key(k) => "[Colours]",
        k if k.ends_with("Prefix") || (k.ends_with("Overlap")) => "[Fonts]",
        _ => "[General]",
    };
    let mut lines: Vec<String> = Vec::new();
    let mut mania = false;
    for line in ini.lines() {
        if without_mark(line).starts_with('[') {
            mania = without_mark(line).eq_ignore_ascii_case("[mania]");
        }
        let same = ini_entry(line).is_some_and(|(k, _)| k.eq_ignore_ascii_case(key));
        if mania || !same {
            lines.push(line.to_owned());
        }
    }
    if let Some(value) = value {
        let entry = format!("{key}: {value}");
        match lines
            .iter()
            .position(|l| without_mark(l).eq_ignore_ascii_case(section))
        {
            Some(ix) => lines.insert(ix + 1, entry),
            None => {
                // Adding it at the end is fine: each section has its own header.
                lines.push(section.to_owned());
                lines.push(entry);
            }
        }
    }
    lines.join("\r\n") + "\r\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(root: &Path, name: &str, ini: &str, files: &[&str]) -> Skin {
        let dir = root.join("Skins").join(name);
        for file in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, name).unwrap();
        }
        std::fs::write(dir.join("skin.ini"), ini).unwrap();
        Skin::load(dir).unwrap()
    }

    #[test]
    fn a_new_skin_keeps_the_bytes_of_an_ini_that_is_not_utf8() {
        let root = tempfile::tempdir().unwrap();
        let base = make(root.path(), "base", "", &["cursor.png"]);
        std::fs::write(base.dir.join("skin.ini"), b"[General]\nAuthor: Jos\xe9\n").unwrap();
        let base = Skin::load(base.dir).unwrap();

        let out = mix(root.path(), "new", &base, &[], &ColorChoices::default()).unwrap();

        let ini = std::fs::read(out.join("skin.ini")).unwrap();
        let author = b"Author: Jos\xe9\r\n";
        assert!(ini.windows(author.len()).any(|w| w == author), "{ini:?}");
    }

    #[test]
    fn a_skin_without_an_ini_is_mixed_as_the_latest_version() {
        let root = tempfile::tempdir().unwrap();
        let base = make(root.path(), "base", "", &["cursor.png"]);
        std::fs::remove_file(base.dir.join("skin.ini")).unwrap();
        let base = Skin::load(base.dir).unwrap();

        let out = mix(root.path(), "new", &base, &[], &ColorChoices::default()).unwrap();

        let ini = std::fs::read_to_string(out.join("skin.ini")).unwrap();
        assert_eq!(ini_get(&ini, "Version"), Some("latest"));
    }

    #[test]
    fn mixes_parts_without_touching_sources() {
        let root = std::env::temp_dir().join(format!("osu-toolbox-skin-{}", std::process::id()));
        let base = make(
            &root,
            "base",
            "[General]\nName: base\nCursorRotate: 1\n[Fonts]\nHitCirclePrefix: default\n[Mania]\nKeys: 4\n",
            &["cursor.png", "default-1.png", "hitcircle.png", "hit300.png", "menu-back.png", "x.psd"],
        );
        let other = make(
            &root,
            "other",
            "[Fonts]\nHitCirclePrefix: Fonts\\num // font\n",
            &[
                "cursor@2x.png",
                "Fonts/num-1.png",
                "hitcircle.png",
                "normal-hitnormal.wav",
            ],
        );
        assert_eq!(other.count(Target::Group(Group::HitCircles)), 2);

        let swaps = [
            (Target::Group(Group::HitCircles), &other),
            (Target::Group(Group::Cursor), &other),
        ];
        let out = mix(&root, "new: skin", &base, &swaps, &ColorChoices::default()).unwrap();
        let from = |file: &str| std::fs::read_to_string(out.join(file)).ok();
        assert_eq!(out.file_name().unwrap(), "new skin");
        assert_eq!(from("hitcircle.png").as_deref(), Some("other"));
        assert_eq!(from("Fonts/num-1.png").as_deref(), Some("other"));
        assert_eq!(from("cursor@2x.png").as_deref(), Some("other"));
        assert_eq!(from("cursor.png"), None, "the old cursor must not remain");
        assert_eq!(from("default-1.png"), None);
        assert_eq!(from("hit300.png").as_deref(), Some("base"));
        assert_eq!(from("menu-back.png").as_deref(), Some("base"));
        assert_eq!(
            from("normal-hitnormal.wav"),
            None,
            "sounds were not swapped"
        );
        assert_eq!(from("x.psd"), None);

        let ini = from("skin.ini").unwrap();
        assert_eq!(ini_get(&ini, "Name"), Some("new skin"));
        assert_eq!(ini_get(&ini, "HitCirclePrefix"), Some("Fonts\\num"));
        assert_eq!(ini_get(&ini, "CursorRotate"), None);
        assert!(ini.contains("Keys: 4"));

        // Same name again: an error, and the existing skin is still there.
        let again = mix(&root, "new skin", &base, &[], &ColorChoices::default()).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(from("hitcircle.png").as_deref(), Some("other"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn element(name: &str) -> Target {
        Target::Element(ElementId::named(name).unwrap())
    }

    /// Who each file of the folder came from, or `None` if it isn't there.
    fn origin(skin_dir: &Path) -> impl Fn(&str) -> Option<String> + '_ {
        |file| std::fs::read_to_string(skin_dir.join(file)).ok()
    }

    const CURSORS: [&str; 2] = ["cursor.png", "cursortrail.png"];

    #[test]
    fn an_element_choice_wins_over_its_group_in_any_order() {
        let root = tempfile::tempdir().unwrap();
        let base = make(root.path(), "base", "", &CURSORS);
        let a = make(
            root.path(),
            "a",
            "[General]\nCursorTrailRotate: 0\n",
            &CURSORS,
        );
        let b = make(
            root.path(),
            "b",
            "[General]\nCursorTrailRotate: 1\n",
            &CURSORS,
        );
        let group = (Target::Group(Group::Cursor), &a);
        let trail = (element("cursortrail"), &b);

        for (name, swaps) in [("one", [group, trail]), ("two", [trail, group])] {
            let out = mix(root.path(), name, &base, &swaps, &ColorChoices::default()).unwrap();
            let from = origin(&out);
            assert_eq!(from("cursor.png").as_deref(), Some("a"));
            assert_eq!(from("cursortrail.png").as_deref(), Some("b"));
            let ini = from("skin.ini").unwrap();
            assert_eq!(ini_get(&ini, "CursorTrailRotate"), Some("1"));
        }
    }

    #[test]
    fn an_element_can_stay_the_base_one_while_its_group_is_swapped() {
        let root = tempfile::tempdir().unwrap();
        let base = make(
            root.path(),
            "base",
            "[General]\nCursorRotate: 0\n",
            &CURSORS,
        );
        let a = make(
            root.path(),
            "a",
            "[General]\nCursorTrailRotate: 0\n",
            &CURSORS,
        );
        let swaps = [
            (Target::Group(Group::Cursor), &a),
            (element("cursor"), &base),
        ];

        let out = mix(root.path(), "new", &base, &swaps, &ColorChoices::default()).unwrap();

        let from = origin(&out);
        assert_eq!(from("cursor.png").as_deref(), Some("base"));
        assert_eq!(from("cursortrail.png").as_deref(), Some("a"));
        let ini = from("skin.ini").unwrap();
        assert_eq!(ini_get(&ini, "CursorRotate"), Some("0"));
        assert_eq!(ini_get(&ini, "CursorTrailRotate"), Some("0"));
    }

    #[test]
    fn one_element_moves_only_its_files_and_its_ini_keys() {
        let root = tempfile::tempdir().unwrap();
        let base = make(
            root.path(),
            "base",
            "[General]\nSliderBallFlip: 1\n[Colours]\nSliderBorder: 1,1,1\n",
            &["sliderb0.png", "sliderb1.png", "sliderfollowcircle.png"],
        );
        let other = make(
            root.path(),
            "other",
            "[Colours]\nSliderBall: 2,2,2\nSliderBorder: 3,3,3\n",
            &["sliderb.png", "sliderfollowcircle.png"],
        );

        let out = mix(
            root.path(),
            "new",
            &base,
            &[(element("sliderb"), &other)],
            &ColorChoices::default(),
        )
        .unwrap();

        let from = origin(&out);
        assert_eq!(from("sliderb.png").as_deref(), Some("other"));
        assert_eq!(from("sliderb0.png"), None);
        assert_eq!(from("sliderb1.png"), None);
        assert_eq!(from("sliderfollowcircle.png").as_deref(), Some("base"));
        let ini = from("skin.ini").unwrap();
        assert_eq!(ini_get(&ini, "SliderBall"), Some("2,2,2"));
        assert_eq!(ini_get(&ini, "SliderBallFlip"), None);
        assert_eq!(ini_get(&ini, "SliderBorder"), Some("1,1,1"));
    }

    #[test]
    fn one_of_two_fonts_that_share_files_is_copied_under_a_name_of_its_own() {
        let root = tempfile::tempdir().unwrap();
        // Both fonts of both skins are the default "score".
        let base = make(root.path(), "base", "", &["score-0.png"]);
        let other = make(root.path(), "other", "", &["score-0@2x.png"]);

        let swaps = [(element_of_font(Font::Score), &other)];
        let out = mix(root.path(), "new", &base, &swaps, &ColorChoices::default()).unwrap();

        let from = origin(&out);
        assert_eq!(from("toolbox-score-0@2x.png").as_deref(), Some("other"));
        assert_eq!(from("score-0.png").as_deref(), Some("base"), "the combo's");
        assert_eq!(from("score-0@2x.png"), None);
        let ini = from("skin.ini").unwrap();
        assert_eq!(ini_get(&ini, "ScorePrefix"), Some("toolbox-score"));
        assert_eq!(ini_get(&ini, "ComboPrefix"), None);
    }

    #[test]
    fn fonts_that_share_files_stay_shared_when_they_move_together() {
        let root = tempfile::tempdir().unwrap();
        let base = make(root.path(), "base", "", &["score-0.png"]);
        let other = make(root.path(), "other", "", &["score-0.png"]);

        let swaps = [(Target::Group(Group::Score), &other)];
        let out = mix(root.path(), "new", &base, &swaps, &ColorChoices::default()).unwrap();

        let from = origin(&out);
        assert_eq!(from("score-0.png").as_deref(), Some("other"));
        assert_eq!(from("toolbox-score-0.png"), None);
        assert_eq!(ini_get(&from("skin.ini").unwrap(), "ScorePrefix"), None);
    }

    #[test]
    fn a_shared_font_counts_for_both_elements_but_once_for_the_group() {
        let root = tempfile::tempdir().unwrap();
        let skin = make(root.path(), "a", "", &["score-0.png", "score-1.png"]);
        assert_eq!(skin.count(element_of_font(Font::Score)), 2);
        assert_eq!(skin.count(element_of_font(Font::Combo)), 2);
        assert_eq!(skin.count(Target::Group(Group::Score)), 2);
    }

    #[test]
    fn a_picture_of_each_element_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let files = [
            "score-0.png",
            "score-1.png",
            "cursor.png",
            "normal-hitnormal.wav",
        ];
        let skin = make(root.path(), "a", "", &files);
        let picture = |target: Target| match target {
            Target::Element(id) => skin.picture(id),
            Target::Group(_) => None,
        };
        let name = |path: PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            picture(element("cursor")).map(name),
            Some("cursor.png".into())
        );
        let score = picture(element_of_font(Font::Score)).map(name);
        assert_eq!(
            score,
            Some("score-1.png".into()),
            "a digit that shows the style"
        );
        assert_eq!(picture(element("cursortrail")), None);
    }

    fn element_of_font(font: Font) -> Target {
        Target::Element(ElementId::of_font(font))
    }

    #[test]
    #[ignore = "measurement: 100 skins of 400 files"]
    fn times_listing_100_skins() {
        let root = tempfile::tempdir().unwrap();
        let names = [
            "cursor",
            "cursortrail",
            "hitcircle",
            "hitcircleoverlay",
            "approachcircle",
            "hit300",
            "hit100-0",
            "sliderb0",
            "sliderfollowcircle",
            "spinner-circle",
            "scorebar-bg",
            "count1",
            "inputoverlay-key",
            "menu-background",
            "selection-mod-hidden",
            "ranking-a-small",
            "ranking-panel",
            "default-1",
            "score-1",
            "readme",
        ];
        for skin in 0..100 {
            let folder = root.path().join("Skins").join(format!("skin {skin}"));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("skin.ini"), "[General]\nName: x\n").unwrap();
            for copy in 0..10 {
                for name in names {
                    let suffix = if copy == 0 {
                        String::new()
                    } else {
                        format!("-{copy}")
                    };
                    std::fs::write(folder.join(format!("{name}{suffix}.png")), []).unwrap();
                    std::fs::write(folder.join(format!("{name}{suffix}.wav")), []).unwrap();
                }
            }
        }
        let resident_kb = || {
            let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
            statm
                .split(' ')
                .nth(1)
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0)
                * 4
        };
        // Once to warm the disk cache, so both runs measure the same thing.
        drop(list(root.path()).unwrap());
        let before = resident_kb();
        let mut times = Vec::new();
        let mut kept = Vec::new();
        for _ in 0..7 {
            let started = std::time::Instant::now();
            let skins = list(root.path()).unwrap();
            times.push(started.elapsed());
            kept = skins;
        }
        times.sort();
        println!(
            "list 100 skins: median {:?}, {} KB more resident",
            times[3],
            resident_kb().saturating_sub(before)
        );
        assert_eq!(kept.len(), 100);
    }

    #[test]
    #[ignore = "needs osu! installed"]
    fn lists_the_real_skins() {
        let dir = crate::osu::install::find().expect("osu! installed");
        for skin in list(&dir).unwrap() {
            let counts = Group::ALL.map(|g| skin.count(Target::Group(g)));
            println!(
                "{:45} {counts:?} n:{}",
                skin.name,
                skin.circle_number(1).is_some()
            );
        }
    }
}
