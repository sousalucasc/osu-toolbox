//! Creates new difficulties from an `.osu` file.

use std::io;
use std::path::{Path, PathBuf};

use md5::{Digest, Md5};

use super::osu_db::Beatmap;
use super::reader::invalid;

/// Added to the tags of created beatmaps, to find them all in osu!'s search.
pub const TAG: &str = "osu-toolbox";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Difficulty {
    pub ar: f32,
    pub od: f32,
    pub cs: f32,
    pub hp: f32,
}

impl Difficulty {
    pub fn hard_rock(self) -> Self {
        Self {
            ar: (self.ar * 1.4).min(10.0),
            od: (self.od * 1.4).min(10.0),
            cs: (self.cs * 1.3).min(10.0),
            hp: (self.hp * 1.4).min(10.0),
        }
        .rounded()
    }

    pub fn easy(self) -> Self {
        Self {
            ar: self.ar / 2.0,
            od: self.od / 2.0,
            cs: self.cs / 2.0,
            hp: self.hp / 2.0,
        }
        .rounded()
    }

    /// One decimal place, the same step as the sliders on screen.
    pub fn rounded(self) -> Self {
        let round = |v: f32| (v * 10.0).round() / 10.0;
        Self {
            ar: round(self.ar),
            od: round(self.od),
            cs: round(self.cs),
            hp: round(self.hp),
        }
    }

    /// Only what changed from `original`, e.g. `AR9.5 OD9`.
    pub fn describe_changes(&self, original: &Self) -> String {
        [
            ("AR", self.ar, original.ar),
            ("OD", self.od, original.od),
            ("CS", self.cs, original.cs),
            ("HP", self.hp, original.hp),
        ]
        .into_iter()
        .filter(|(_, new, old)| (new - old).abs() > 0.001)
        .map(|(name, new, _)| format!("{name}{new}"))
        .collect::<Vec<_>>()
        .join(" ")
    }
}

/// How the AR feels with DT, where everything is 1.5x faster.
pub fn ar_with_dt(ar: f32) -> f32 {
    let ms = if ar > 5.0 {
        1200.0 - 150.0 * (ar - 5.0)
    } else {
        1200.0 + 120.0 * (5.0 - ar)
    } / 1.5;
    if ms < 1200.0 {
        5.0 + (1200.0 - ms) / 150.0
    } else {
        5.0 - (ms - 1200.0) / 120.0
    }
}

/// The equivalent OD with DT, from the 300 hit window (80 - 6 x OD ms).
pub fn od_with_dt(od: f32) -> f32 {
    (80.0 - (80.0 - 6.0 * od) / 1.5) / 6.0
}

/// Rewrites the beatmap text with the new difficulty and name. Everything
/// else, line endings included, stays the same.
pub fn retune(source: &str, difficulty: &Difficulty, version: &str) -> String {
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = String::with_capacity(source.len() + 64);
    let mut section = "";
    let mut tagged = false;

    for raw in source.split_inclusive('\n') {
        let line = raw.trim_end();
        if line.starts_with('[') && line.ends_with(']') {
            section = line;
            out.push_str(raw);
            if section == "[Difficulty]" {
                // Old beatmaps lack some of these keys, so they are all
                // written here and the original ones are dropped below.
                for (key, value) in [
                    ("HPDrainRate", difficulty.hp),
                    ("CircleSize", difficulty.cs),
                    ("OverallDifficulty", difficulty.od),
                    ("ApproachRate", difficulty.ar),
                ] {
                    out.push_str(&format!("{key}:{value}{newline}"));
                }
            }
            continue;
        }
        let key = line.split(':').next().unwrap_or("").trim();
        match (section, key) {
            (
                "[Difficulty]",
                "HPDrainRate" | "CircleSize" | "OverallDifficulty" | "ApproachRate",
            ) => {}
            ("[Metadata]", "Version") => out.push_str(&format!("Version:{version}{newline}")),
            // No id of its own, or osu! mistakes it for the original.
            ("[Metadata]", "BeatmapID") => out.push_str(&format!("BeatmapID:0{newline}")),
            ("[Metadata]", "Tags") => {
                tagged = true;
                let tags = line.strip_prefix("Tags:").unwrap_or("").trim();
                let tags = if tags.split_whitespace().any(|t| t == TAG) {
                    tags.to_owned()
                } else {
                    format!("{tags} {TAG}").trim().to_owned()
                };
                out.push_str(&format!("Tags:{tags}{newline}"));
            }
            _ => out.push_str(raw),
        }
    }
    if !tagged {
        out = out.replacen("[Metadata]", &format!("[Metadata]{newline}Tags:{TAG}"), 1);
    }
    out
}

/// Creates the difficulty next to the original. Never overwrites a file.
pub fn create(original: &Path, difficulty: &Difficulty, version: &str) -> io::Result<PathBuf> {
    let source = std::fs::read_to_string(original)?;
    if !source.contains("[Difficulty]") || !source.contains("[Metadata]") {
        return Err(invalid("the beatmap file is incomplete"));
    }
    let stem = original
        .file_stem()
        .ok_or_else(|| invalid("the beatmap has no file name"))?
        .to_string_lossy();
    // File names look like "Artist - Title (Mapper) [Difficulty].osu".
    let base = stem.rfind(" [").map_or(&*stem, |ix| &stem[..ix]);
    let path = original.with_file_name(format!("{base} [{}].osu", safe_file_name(version)));
    write_new(&path, retune(&source, difficulty, version).as_bytes())?;
    Ok(path)
}

fn write_new(path: &Path, content: &[u8]) -> io::Result<()> {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(content)
}

/// Removes what Windows does not accept in file names.
pub fn safe_file_name(name: &str) -> String {
    name.chars()
        .filter(|c| !r#"<>:"/\|?*"#.contains(*c) && !c.is_control())
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .to_owned()
}

/// Name of the background image, if the beatmap has one.
pub fn background(source: &str) -> Option<&str> {
    source
        .lines()
        .skip_while(|line| line.trim_end() != "[Events]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find(|line| line.starts_with("0,") || line.starts_with("Background,"))
        .and_then(|line| line.split('"').nth(1))
}

/// What `osu!.db` would say about a beatmap that is not in it yet. The stars
/// are left out, because they take longer.
pub fn describe(bytes: &[u8], folder: &str, file: &str) -> io::Result<Beatmap> {
    let map = rosu_pp::Beatmap::from_bytes(bytes)?;
    let source = String::from_utf8_lossy(bytes);
    let field = |name: &str| {
        source
            .lines()
            .skip_while(|line| line.trim_end() != "[Metadata]")
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.trim() == name)
            .map(|(_, value)| value.trim().to_owned())
            .unwrap_or_default()
    };
    let length_ms = map.hit_objects.last().map_or(0.0, |o| o.start_time);
    let hash = Md5::digest(bytes);
    Ok(Beatmap {
        artist: field("Artist"),
        title: field("Title"),
        creator: field("Creator"),
        difficulty: field("Version"),
        md5: hash.iter().map(|b| format!("{b:02x}")).collect(),
        file: file.to_owned(),
        folder: folder.to_owned(),
        ar: map.ar,
        cs: map.cs,
        hp: map.hp,
        od: map.od,
        mode: map.mode as u8,
        bpm: map.bpm() as f32,
        length_secs: (length_ms / 1000.0) as u32,
        map_id: field("BeatmapID").parse().unwrap_or(0),
        set_id: field("BeatmapSetID").parse().unwrap_or(-1),
        ..Default::default()
    })
}

/// Star rating without mods, calculated from scratch.
pub fn stars(source: &str) -> Option<f32> {
    let map = rosu_pp::Beatmap::from_bytes(source.as_bytes()).ok()?;
    // Joke beatmaps can hang the calculation.
    map.check_suspicion().ok()?;
    Some(rosu_pp::Difficulty::new().calculate(&map).stars() as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "osu file format v14\r\n\r\n[Metadata]\r\nTitle:Song: Remix\r\nVersion:Insane\r\nTags:stream fast\r\nBeatmapID:123\r\nBeatmapSetID:45\r\n\r\n[Difficulty]\r\nHPDrainRate:5\r\nCircleSize:4\r\nOverallDifficulty:8\r\nSliderMultiplier:1.8\r\n\r\n[Events]\r\n//Background and Video events\r\nVideo,0,\"v.mp4\"\r\n0,0,\"bg image.jpg\",0,0\r\n\r\n[HitObjects]\r\n256,192,1000,1,0\r\n";

    const NEW: Difficulty = Difficulty {
        ar: 9.5,
        od: 9.0,
        cs: 4.0,
        hp: 5.0,
    };

    #[test]
    fn describes_a_file_like_the_database() {
        let map = describe(MAP.as_bytes(), "45 Song", "song.osu").unwrap();
        assert_eq!(map.title, "Song: Remix");
        assert_eq!(map.difficulty, "Insane");
        assert_eq!((map.map_id, map.set_id), (123, 45));
        // Without an ApproachRate, osu! uses the OD.
        assert_eq!((map.ar, map.od, map.cs, map.hp), (8.0, 8.0, 4.0, 5.0));
        assert_eq!(
            (map.folder.as_str(), map.file.as_str()),
            ("45 Song", "song.osu")
        );
        assert_eq!((map.md5.len(), map.length_secs), (32, 1));
    }

    #[test]
    fn retune_changes_only_difficulty_and_identity() {
        let out = retune(MAP, &NEW, "Insane (AR9.5 OD9)");
        for line in [
            "Version:Insane (AR9.5 OD9)\r\n",
            "BeatmapID:0\r\n",
            "BeatmapSetID:45\r\n",
            "Tags:stream fast osu-toolbox\r\n",
            "Title:Song: Remix\r\n",
            "SliderMultiplier:1.8\r\n",
            "256,192,1000,1,0\r\n",
        ] {
            assert!(out.contains(line), "missing {line:?}");
        }
        // This beatmap had no ApproachRate; each key appears only once.
        assert_eq!(out.matches("ApproachRate:9.5\r\n").count(), 1);
        assert_eq!(out.matches("OverallDifficulty:").count(), 1);
        assert_eq!(out.matches('\n').count(), out.matches("\r\n").count());
    }

    #[test]
    fn create_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-map-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let original = dir.join("A - B (C) [Insane].osu");
        std::fs::write(&original, MAP).unwrap();

        let path = create(&original, &NEW, "Insane: AR9.5?").unwrap();
        assert_eq!(path.file_name().unwrap(), "A - B (C) [Insane AR9.5].osu");
        let again = create(&original, &NEW, "Insane: AR9.5?").unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&original).unwrap(), MAP);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn describes_only_what_changed() {
        let original = Difficulty { ar: 9.0, ..NEW };
        assert_eq!(NEW.describe_changes(&original), "AR9.5");
        assert_eq!(NEW.describe_changes(&NEW), "");
    }

    #[test]
    fn dt_equivalents_match_known_values() {
        assert!((ar_with_dt(9.0) - 10.33).abs() < 0.01);
        assert!((ar_with_dt(10.0) - 11.0).abs() < 0.01);
        assert!((od_with_dt(8.0) - 9.78).abs() < 0.01);
    }

    #[test]
    fn finds_background_after_video() {
        assert_eq!(background(MAP), Some("bg image.jpg"));
    }
}
