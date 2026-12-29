//! Lists the installed skins and what each one has.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use color::Colors;
use element::{ElementId, Font, Fonts, Group};

pub mod change;
pub mod color;
pub mod color_space;
pub mod element;
mod ini;
pub mod mix;

pub use mix::Mix;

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
            let chosen = ini::get(&ini, key).map(|v| v.replace('\\', "/").to_lowercase());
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
            circle_prefix: prefix(Font::Circle.prefix_key(), "default"),
            score_prefix: prefix(Font::Score.prefix_key(), "score"),
            combo_prefix: prefix(Font::Combo.prefix_key(), "score"),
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
            for id in element::elements_of_file(file, self.fonts()) {
                element_counts[id.index()] += 1;
                let group = id.element().group;
                // Elements that share a file are all in one group, mostly.
                if counted.replace(group) != Some(group) {
                    group_counts[group as usize] += 1;
                }
                if element::is_image_file(file) {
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
        if let Some(font) = id.element().font() {
            let prefix = self.fonts().prefix(font);
            if let Some(one) = self.image(&format!("{prefix}-1")) {
                return Some(one);
            }
        }
        let ix = self.pictures[id.index()]?;
        Some(self.dir.join(&self.files[ix]))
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
        ini::get(&self.ini, key)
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

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn make(root: &Path, name: &str, ini: &str, files: &[&str]) -> Skin {
        let dir = root.join("Skins").join(name);
        for file in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, name).unwrap();
        }
        std::fs::write(dir.join("skin.ini"), ini).unwrap();
        Skin::load(dir).unwrap()
    }

    pub fn element(name: &str) -> Target {
        Target::Element(ElementId::of_image_name(name).unwrap())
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

    pub fn element_of_font(font: Font) -> Target {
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
