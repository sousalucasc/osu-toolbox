//! Lists skins and creates a new one by mixing parts of several.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use super::beatmap_file::safe_file_name;
use super::reader::invalid;

pub mod change;
pub mod element;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Cursor,
    Circles,
    Sliders,
    Judgements,
    Hud,
    Sounds,
}

impl Part {
    #[cfg(test)]
    const ALL: [Part; 6] = [
        Part::Cursor,
        Part::Circles,
        Part::Sliders,
        Part::Judgements,
        Part::Hud,
        Part::Sounds,
    ];

    /// The skin.ini keys that go with the part; without them it looks different.
    fn ini_keys(self) -> &'static [&'static str] {
        match self {
            Part::Cursor => &[
                "CursorCentre",
                "CursorExpand",
                "CursorRotate",
                "CursorTrailRotate",
            ],
            Part::Circles => &[
                "HitCirclePrefix",
                "HitCircleOverlap",
                "HitCircleOverlayAboveNumber",
                // osu! also accepts this misspelling, common in old skins.
                "HitCircleOverlayAboveNumer",
            ],
            Part::Sliders => &[
                "AllowSliderBallTint",
                "SliderBallFlip",
                "SliderBallFrames",
                "SliderStyle",
                "SliderBall",
                "SliderBorder",
                "SliderTrackOverride",
            ],
            Part::Judgements => &[],
            Part::Hud => &[
                "ScorePrefix",
                "ScoreOverlap",
                "ComboPrefix",
                "ComboOverlap",
                "InputOverlayText",
            ],
            Part::Sounds => &["LayeredHitSounds", "SpinnerFrequencyModulate"],
        }
    }
}

#[derive(Debug, Clone)]
pub struct Skin {
    pub name: String,
    pub dir: PathBuf,
    ini: String,
    /// Relative paths, with `/`, as they are on disk.
    files: Vec<String>,
    /// Position of each file by its name in lowercase. The app asks for these
    /// many times a second, so they are worked out only once.
    by_name: HashMap<String, usize>,
    counts: [usize; 6],
    circle_prefix: String,
    score_prefix: String,
    combo_prefix: String,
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
        let ini = files
            .iter()
            .find(|f| f.eq_ignore_ascii_case("skin.ini"))
            .and_then(|f| std::fs::read(dir.join(f)).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        let prefix = |key: &str, default: &str| {
            ini_get(&ini, key).map_or_else(|| default.to_owned(), |v| v.replace('\\', "/"))
        };
        let mut skin = Self {
            name,
            dir,
            by_name: files
                .iter()
                .enumerate()
                .map(|(ix, f)| (f.to_lowercase(), ix))
                .collect(),
            counts: [0; 6],
            circle_prefix: prefix("HitCirclePrefix", "default"),
            score_prefix: prefix("ScorePrefix", "score"),
            combo_prefix: prefix("ComboPrefix", "score"),
            ini,
            files,
        };
        let mut counts = [0; 6];
        for part in skin.files.iter().filter_map(|f| skin.part_of(f)) {
            counts[part as usize] += 1;
        }
        skin.counts = counts;
        Ok(skin)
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

    pub fn has_ini(&self) -> bool {
        !self.ini.trim().is_empty()
    }

    pub fn count(&self, part: Part) -> usize {
        self.counts[part as usize]
    }

    /// The part a file belongs to; `None` always comes from the base skin.
    fn part_of(&self, file: &str) -> Option<Part> {
        let lower = file.to_lowercase();
        let (stem, extension) = lower.rsplit_once('.')?;
        if matches!(extension, "wav" | "ogg" | "mp3") {
            return Some(Part::Sounds);
        }
        let stem = stem.strip_suffix("@2x").unwrap_or(stem);
        let starts = |list: &[&str]| list.iter().any(|p| stem.starts_with(p));
        let font = |prefix: &str| {
            stem.strip_prefix(&prefix.to_lowercase())
                .is_some_and(|rest| rest.starts_with('-'))
        };

        if font(&self.circle_prefix) || starts(&["hitcircle", "approachcircle", "followpoint"]) {
            Some(Part::Circles)
        } else if font(&self.score_prefix)
            || font(&self.combo_prefix)
            || starts(&[
                "scorebar-",
                "inputoverlay-",
                "section-",
                "ready",
                "count1",
                "count2",
                "count3",
            ])
            || stem == "go"
        {
            Some(Part::Hud)
        } else if starts(&["cursor"]) {
            Some(Part::Cursor)
        } else if starts(&["slider", "reversearrow"]) {
            Some(Part::Sliders)
        } else if starts(&["hit0", "hit50", "hit100", "hit300", "particle", "lighting"]) {
            Some(Part::Judgements)
        } else {
            None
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

/// Creates the folder `name` with the `base` skin and the swapped parts. The
/// source skins are not changed, and an existing skin is never overwritten.
pub fn mix(
    osu_dir: &Path,
    name: &str,
    base: &Skin,
    swaps: &[(Part, &Skin)],
) -> io::Result<PathBuf> {
    let folder = safe_file_name(name);
    if folder.is_empty() {
        return Err(invalid("choose a name for the skin"));
    }
    let target = osu_dir.join("Skins").join(&folder);
    std::fs::create_dir(&target)?;

    let result = copy_parts(&target, &folder, base, swaps);
    if result.is_err() {
        // Only the folder created just above, so no half-made skin is left.
        let _ = std::fs::remove_dir_all(&target);
    }
    result.map(|()| target)
}

fn copy_parts(target: &Path, name: &str, base: &Skin, swaps: &[(Part, &Skin)]) -> io::Result<()> {
    // Swapped parts go first: if two names clash, they win.
    for (skin, file) in swapped_files(swaps) {
        copy_new(skin, file, target)?;
    }
    for file in &base.files {
        if !is_replaced(base, file, swaps) && !file.eq_ignore_ascii_case("skin.ini") {
            copy_new(base, file, target)?;
        }
    }

    let mut ini = if base.ini.trim().is_empty() {
        "[General]\r\nVersion: 1.0\r\n".to_owned()
    } else {
        base.ini.clone()
    };
    ini = ini_set(&ini, "Name", Some(name));
    std::fs::write(target.join("skin.ini"), with_swapped_settings(ini, swaps))
}

/// The files that the swaps bring, each with the skin it is in.
fn swapped_files<'a>(
    swaps: &'a [(Part, &'a Skin)],
) -> impl Iterator<Item = (&'a Skin, &'a str)> + 'a {
    swaps.iter().flat_map(|&(part, skin)| {
        let files = skin.files.iter();
        files
            .filter(move |file| skin.part_of(file) == Some(part))
            .map(move |file| (skin, file.as_str()))
    })
}

/// Whether a swap takes the place of this file of `base`.
fn is_replaced(base: &Skin, file: &str, swaps: &[(Part, &Skin)]) -> bool {
    let part = base.part_of(file);
    swaps.iter().any(|(swapped, _)| Some(*swapped) == part)
}

/// The skin.ini with the options that go with each swapped part.
fn with_swapped_settings(mut ini: String, swaps: &[(Part, &Skin)]) -> String {
    for (part, skin) in swaps {
        for key in part.ini_keys() {
            ini = ini_set(&ini, key, ini_get(&skin.ini, key));
        }
    }
    ini
}

fn copy_new(skin: &Skin, file: &str, target: &Path) -> io::Result<()> {
    let to = target.join(file);
    if to.exists() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(skin.dir.join(file), to).map(drop)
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

/// First match for the key outside the [Mania] sections, which repeat.
fn ini_get<'a>(ini: &'a str, key: &str) -> Option<&'a str> {
    let mut mania = false;
    for line in ini.lines() {
        if line.trim().starts_with('[') {
            mania = line.trim().eq_ignore_ascii_case("[mania]");
        } else if !mania {
            if let Some((k, value)) = ini_entry(line) {
                if k.eq_ignore_ascii_case(key) && !value.is_empty() {
                    return Some(value);
                }
            }
        }
    }
    None
}

/// Replaces the key, or removes it if `value` is `None` so the default applies.
fn ini_set(ini: &str, key: &str, value: Option<&str>) -> String {
    let section = match key {
        "SliderBall" | "SliderBorder" | "SliderTrackOverride" => "[Colours]",
        k if k.ends_with("Prefix") || (k.ends_with("Overlap")) => "[Fonts]",
        "InputOverlayText" => "[Colours]",
        _ => "[General]",
    };
    let mut lines: Vec<String> = Vec::new();
    let mut mania = false;
    for line in ini.lines() {
        if line.trim().starts_with('[') {
            mania = line.trim().eq_ignore_ascii_case("[mania]");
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
            .position(|l| l.trim().eq_ignore_ascii_case(section))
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
        assert_eq!(other.count(Part::Circles), 2);

        let swaps = [(Part::Circles, &other), (Part::Cursor, &other)];
        let out = mix(&root, "new: skin", &base, &swaps).unwrap();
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
        let again = mix(&root, "new skin", &base, &[]).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(from("hitcircle.png").as_deref(), Some("other"));
        std::fs::remove_dir_all(&root).unwrap();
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
            let counts = Part::ALL.map(|p| skin.count(p));
            println!(
                "{:45} {counts:?} n:{}",
                skin.name,
                skin.circle_number(1).is_some()
            );
        }
    }
}
