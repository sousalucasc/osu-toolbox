//! Creates new difficulties from an `.osu` file.

use std::io;
use std::path::{Path, PathBuf};

use md5::{Digest, Md5};

use super::audio::change_speed;
use super::osu_db::Beatmap;
use super::reader::invalid;
use super::remix::{Change, Lines, Mirror};

/// Added to the tags of created beatmaps, to find them all in osu!'s search.
pub const TAG: &str = "osu-toolbox";

/// The tag of osu-trainer and cosu-trainer. Created beatmaps get it too, so
/// one search finds the ones from any of them.
const TRAINER_TAG: &str = "osutrainer";

/// Whether the tags say this app created the beatmap.
pub fn has_tag(tags: &str) -> bool {
    // Looking for the text first is much faster, and this runs for every
    // beatmap of the database.
    tags.contains(TAG) && tags.split_whitespace().any(|tag| tag == TAG)
}

/// `tags` with the ones of created beatmaps, each only once.
fn with_our_tags(tags: &str) -> String {
    let mut all: Vec<&str> = tags.split_whitespace().collect();
    for tag in [TAG, TRAINER_TAG] {
        if !all.contains(&tag) {
            all.push(tag);
        }
    }
    all.join(" ")
}

/// How much faster DT is.
pub const DT: f32 = 1.5;
/// The highest AR and OD without mods.
const NOMOD_LIMIT: f32 = 10.0;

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

    /// What makes the beatmap feel the same when it is `rate` times faster.
    pub fn at_rate(self, rate: f32, mode: u8) -> Self {
        let new = self.scaled(rate, mode);
        // Without a change, the exact values stay.
        if new == self {
            self
        } else {
            new.limited(mode).rounded()
        }
    }

    fn scaled(self, rate: f32, mode: u8) -> Self {
        let mut new = self;
        if has_ar(mode) {
            new.ar = ar_at_rate(self.ar, rate);
        }
        if od_has_rate(mode) {
            new.od = od_at_rate(self.od, rate, mode);
        }
        new
    }

    /// AR and OD go up to 11, which is what DT can reach.
    pub fn limited(self, mode: u8) -> Self {
        let limit = |with_dt| if with_dt { 11.0 } else { NOMOD_LIMIT };
        Self {
            ar: self.ar.clamp(0.0, limit(has_ar(mode))),
            od: self.od.clamp(0.0, limit(od_has_rate(mode))),
            ..self
        }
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

/// Only osu! and catch have an approach rate.
fn has_ar(mode: u8) -> bool {
    matches!(mode, 0 | 2)
}

/// In catch the OD does nothing, and in mania the time to hit a note is the
/// same at any speed.
fn od_has_rate(mode: u8) -> bool {
    matches!(mode, 0 | 1)
}

/// How the AR feels when everything is `rate` times faster. DT is 1.5.
pub fn ar_at_rate(ar: f32, rate: f32) -> f32 {
    let ms = if ar > 5.0 {
        1200.0 - 150.0 * (ar - 5.0)
    } else {
        1200.0 + 120.0 * (5.0 - ar)
    } / rate;
    if ms < 1200.0 {
        5.0 + (1200.0 - ms) / 150.0
    } else {
        5.0 - (ms - 1200.0) / 120.0
    }
}

/// The equivalent OD, from the time allowed for a 300 in each mode.
pub fn od_at_rate(od: f32, rate: f32, mode: u8) -> f32 {
    let (widest, step) = match mode {
        1 => (50.0, 3.0),
        _ => (80.0, 6.0),
    };
    (widest - (widest - step * od) / rate) / step
}

/// Everything that can be different in the new difficulty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Changes {
    pub difficulty: Difficulty,
    pub rate: f32,
    /// Whether the pitch of the song follows the rate.
    pub pitch: bool,
    pub mirror: Mirror,
    /// Mode of the beatmap.
    pub mode: u8,
}

impl Changes {
    /// No changes at all.
    pub fn none(original: Difficulty, mode: u8) -> Self {
        Self {
            difficulty: original,
            rate: 1.0,
            pitch: false,
            mirror: Mirror::Off,
            mode,
        }
    }

    pub fn has_rate(&self) -> bool {
        (self.rate - 1.0).abs() > 0.001
    }

    /// Whether it has to be played with DT, the only way to go past 10. The
    /// beatmap is made slower, so that DT brings it to the chosen values.
    pub fn needs_dt(&self) -> bool {
        self.difficulty.ar.max(self.difficulty.od) > NOMOD_LIMIT + 0.001
    }

    /// The speed of the created file, before DT.
    pub fn file_rate(&self) -> f64 {
        // From hundredths, because 1.2 is not exact in an `f32`.
        let rate = f64::from((self.rate * 100.0).round()) / 100.0;
        if self.needs_dt() {
            rate / f64::from(DT)
        } else {
            rate
        }
    }

    pub fn moves_time(&self) -> bool {
        (self.file_rate() - 1.0).abs() > 0.001
    }

    /// DT keeps the pitch, so only the chosen speed counts.
    fn pitch_ratio(&self) -> f64 {
        if self.pitch {
            f64::from(self.rate)
        } else {
            1.0
        }
    }

    fn needs_song(&self) -> bool {
        self.moves_time() || (self.pitch && self.has_rate())
    }

    /// The difficulty of the created file, before DT.
    fn file_difficulty(&self) -> Difficulty {
        if !self.needs_dt() {
            return self.difficulty;
        }
        let new = self
            .difficulty
            .scaled(1.0 / DT, self.mode)
            .limited(self.mode);
        // More precise than the sliders, or DT would miss the chosen values.
        let round = |v: f32| (v * 100.0).round() / 100.0;
        Difficulty {
            ar: round(new.ar),
            od: round(new.od),
            ..new
        }
    }

    /// Only what changed from `original`, e.g. `1.2x AR9.5 mirror V`.
    pub fn describe(&self, original: &Difficulty) -> String {
        let mut changes = Vec::new();
        if self.has_rate() {
            let pitch = if self.pitch { " pitch" } else { "" };
            changes.push(format!("{}x{pitch}", self.rate));
        }
        changes.push(self.difficulty.describe_changes(original));
        changes.push(self.mirror.suffix().to_owned());
        changes.retain(|change| !change.is_empty());
        changes.join(" ")
    }

    /// Name of the song at the new speed. The same speed always gives the
    /// same name, so the difficulties share it.
    fn song(&self, original: &str) -> String {
        let name = original.rsplit(['/', '\\']).next().unwrap_or(original);
        let pitch = if self.pitch && self.has_rate() {
            " pitch"
        } else {
            ""
        };
        let dt = if self.needs_dt() { " for DT" } else { "" };
        format!("{name} ({}x{pitch}{dt}).ogg", self.rate)
    }
}

/// Rewrites the beatmap text with the changes and the new name. Everything
/// else, line endings included, stays the same.
pub fn retune(source: &str, changes: &Changes, version: &str) -> String {
    let difficulty = changes.file_difficulty();
    let lines = Lines::new(source, changes);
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
                let tags = with_our_tags(line.strip_prefix("Tags:").unwrap_or(""));
                out.push_str(&format!("Tags:{tags}{newline}"));
            }
            ("[General]", "AudioFilename") if changes.needs_song() => {
                let song = changes.song(audio(source).unwrap_or(""));
                out.push_str(&format!("AudioFilename: {song}{newline}"));
            }
            _ => match lines.change(section, line) {
                Change::Keep => out.push_str(raw),
                Change::Drop => {}
                Change::To(line) => out.push_str(&format!("{line}{newline}")),
            },
        }
    }
    if !tagged {
        let tags = with_our_tags("");
        out = out.replacen("[Metadata]", &format!("[Metadata]{newline}Tags:{tags}"), 1);
    }
    out
}

/// What `create` made.
#[derive(Debug)]
pub struct Made {
    /// The new difficulty.
    pub map: PathBuf,
    /// File name of the song at the new speed, even when another difficulty
    /// had already made it. `None` when the speed is the same.
    pub song: Option<String>,
}

/// Creates the difficulty in the folder `into`, and the song too when the speed
/// is different. Never makes what is already next to the original.
pub fn create(original: &Path, into: &Path, changes: &Changes, version: &str) -> io::Result<Made> {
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
    let name = format!("{base} [{}].osu", safe_file_name(version));
    // Found out now, because the song takes a while.
    if original.with_file_name(&name).exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let new_song = if changes.needs_song() {
        create_song(original, into, &source, changes)?
    } else {
        None
    };
    let path = into.join(name);
    let written = write_new(&path, retune(&source, changes, version).as_bytes());
    if let (Err(_), Some(song)) = (&written, new_song) {
        // Nothing uses it.
        let _ = std::fs::remove_file(song);
    }
    written?;
    let song = audio(&source)
        .filter(|_| changes.needs_song())
        .map(|name| changes.song(name));
    Ok(Made { map: path, song })
}

/// Creates the song at the new speed, unless another difficulty already has.
fn create_song(
    original: &Path,
    into: &Path,
    source: &str,
    changes: &Changes,
) -> io::Result<Option<PathBuf>> {
    let name = audio(source).ok_or_else(|| invalid("the beatmap has no song"))?;
    let new_name = changes.song(name);
    if original.with_file_name(&new_name).exists() {
        return Ok(None);
    }
    let path = into.join(new_name);
    // Only gets its name when it is whole.
    let unfinished = path.with_extension("part");
    let made = std::fs::File::create(&unfinished)
        .and_then(|file| {
            let song = original.with_file_name(name);
            let mut file = io::BufWriter::new(file);
            change_speed(&song, &mut file, changes.file_rate(), changes.pitch_ratio())?;
            io::Write::flush(&mut file)
        })
        .and_then(|()| std::fs::rename(&unfinished, &path));
    if let Err(error) = made {
        let _ = std::fs::remove_file(&unfinished);
        let message = format!("the song could not be changed: {error}");
        return Err(io::Error::new(error.kind(), message));
    }
    Ok(Some(path))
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

/// Name of the song.
pub fn audio(source: &str) -> Option<&str> {
    source
        .lines()
        .take_while(|line| !line.starts_with("[HitObjects]"))
        .find_map(|line| line.strip_prefix("AudioFilename"))
        .and_then(|rest| rest.trim_start().strip_prefix(':'))
        .map(str::trim)
        .filter(|name| !name.is_empty())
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
        made_here: has_tag(&field("Tags")),
        ..Default::default()
    })
}

/// Star rating without mods or with DT, calculated from scratch.
pub fn stars(source: &str, dt: bool) -> Option<f32> {
    let map = rosu_pp::Beatmap::from_bytes(source.as_bytes()).ok()?;
    // Joke beatmaps can hang the calculation.
    map.check_suspicion().ok()?;
    let mods = if dt { 64 } else { 0 };
    let difficulty = rosu_pp::Difficulty::new().mods(mods);
    Some(difficulty.calculate(&map).stars() as f32)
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

    fn changed() -> Changes {
        Changes::none(NEW, 0)
    }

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
        assert!(!map.made_here);
        let made = retune(MAP, &changed(), "Insane (AR9.5)");
        assert!(
            describe(made.as_bytes(), "45 Song", "made.osu")
                .unwrap()
                .made_here
        );
    }

    #[test]
    fn created_beatmaps_get_each_search_tag_once() {
        assert_eq!(with_our_tags(""), "osu-toolbox osutrainer");
        assert_eq!(with_our_tags("fast"), "fast osu-toolbox osutrainer");
        assert_eq!(
            with_our_tags("osutrainer fast"),
            "osutrainer fast osu-toolbox"
        );
        assert_eq!(
            with_our_tags("osu-toolbox osutrainer"),
            "osu-toolbox osutrainer"
        );

        let untagged = MAP.replace("Tags:stream fast\r\n", "");
        let out = retune(&untagged, &changed(), "Insane (AR9.5)");
        assert!(out.contains("Tags:osu-toolbox osutrainer\r\n"));
    }

    #[test]
    fn retune_changes_only_difficulty_and_identity() {
        let out = retune(MAP, &changed(), "Insane (AR9.5 OD9)");
        for line in [
            "Version:Insane (AR9.5 OD9)\r\n",
            "BeatmapID:0\r\n",
            "BeatmapSetID:45\r\n",
            "Tags:stream fast osu-toolbox osutrainer\r\n",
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

        let path = create(&original, &dir, &changed(), "Insane: AR9.5?")
            .unwrap()
            .map;
        assert_eq!(path.file_name().unwrap(), "A - B (C) [Insane AR9.5].osu");
        let again = create(&original, &dir, &changed(), "Insane: AR9.5?").unwrap_err();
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
        assert!((ar_at_rate(9.0, 1.5) - 10.33).abs() < 0.01);
        assert!((ar_at_rate(10.0, 1.5) - 11.0).abs() < 0.01);
        assert!((od_at_rate(8.0, 1.5, 0) - 9.78).abs() < 0.01);
    }

    #[test]
    fn difficulty_follows_the_rate() {
        let at = |rate, mode| NEW.at_rate(rate, mode);
        // 525 ms becomes 437.5 ms, and 26 ms becomes 21.7 ms.
        assert_eq!((at(1.2, 0).ar, at(1.2, 0).od), (10.1, 9.7));
        assert_eq!((at(0.8, 0).ar, at(0.8, 0).od), (8.6, 7.9));
        assert_eq!((at(1.2, 0).cs, at(1.2, 0).hp), (NEW.cs, NEW.hp));
        // Taiko and mania have no approach rate, and catch has no use for OD.
        assert_eq!((at(1.2, 1).ar, at(1.2, 3).ar), (NEW.ar, NEW.ar));
        assert_eq!((at(1.2, 2).od, at(1.2, 3).od), (NEW.od, NEW.od));
        assert_eq!(at(2.0, 0).ar, 11.0);
        let odd = Difficulty { ar: 9.27, ..NEW };
        assert_eq!(odd.at_rate(1.0, 0), odd);
    }

    #[test]
    fn past_10_it_is_made_for_dt() {
        let high = Difficulty {
            ar: 10.3,
            od: 10.5,
            ..NEW
        };
        let changes = Changes {
            difficulty: high,
            rate: 1.2,
            ..changed()
        };
        assert_eq!(changes.describe(&NEW), "1.2x AR10.3 OD10.5");
        // With the pitch it is another difficulty, so it needs another name.
        let pitched = Changes {
            pitch: true,
            ..changes
        };
        assert_eq!(pitched.describe(&NEW), "1.2x pitch AR10.3 OD10.5");
        assert!((changes.file_rate() - 0.8).abs() < 1e-6);
        // DT turns the file into what was chosen.
        let file = changes.file_difficulty();
        assert!((ar_at_rate(file.ar, DT) - 10.3).abs() < 0.02, "{file:?}");
        assert!((od_at_rate(file.od, DT, 0) - 10.5).abs() < 0.02, "{file:?}");
        let new = retune(MAP, &changes, "x");
        assert!(new.contains("\r\n256,192,1250,1,0\r\n"), "{new}");

        // At 1.5x, DT alone gives the speed and the song stays the same.
        let same = Changes {
            rate: 1.5,
            ..changes
        };
        assert!(!same.moves_time() && !same.needs_song());
        assert!(Changes {
            pitch: true,
            ..same
        }
        .needs_song());

        let limit = changed();
        assert!(!limit.needs_dt());
        assert_eq!(
            high.limited(3),
            Difficulty {
                ar: 10.0,
                od: 10.0,
                ..NEW
            }
        );
    }

    #[test]
    fn a_new_speed_brings_its_own_song() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-rate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let original = dir.join("A - B (C) [Insane].osu");
        let map = MAP.replacen(
            "[Metadata]",
            "[General]\r\nAudioFilename: a.ogg\r\n\r\n[Metadata]",
            1,
        );
        std::fs::write(&original, &map).unwrap();
        let changes = Changes {
            rate: 1.25,
            mirror: Mirror::Both,
            ..changed()
        };
        let original_difficulty = Difficulty { ar: 9.0, ..NEW };
        let version = changes.describe(&original_difficulty);
        assert_eq!(version, "1.25x AR9.5 mirror HV");
        let files = || std::fs::read_dir(&dir).unwrap().count();

        // Without the song nothing is left behind.
        let error = create(&original, &dir, &changes, &version).unwrap_err();
        assert!(error.to_string().contains("song"), "{error}");
        assert_eq!(files(), 1);

        std::fs::write(dir.join("a.ogg"), crate::osu::audio::tests::clicks()).unwrap();
        let made = create(&original, &dir, &changes, &version).unwrap();
        assert_eq!(made.song.as_deref(), Some("a.ogg (1.25x).ogg"));
        let path = made.map;
        let new = std::fs::read_to_string(path).unwrap();
        assert!(new.contains("AudioFilename: a.ogg (1.25x).ogg\r\n"));
        assert!(new.contains("\r\n256,192,800,1,0\r\n"), "{new}");
        let starts = crate::osu::audio::tests::starts(&dir.join("a.ogg (1.25x).ogg"));
        assert!((starts[0] - 800.0).abs() < 5.0, "{starts:?}");
        assert_eq!(files(), 4);

        // Another difficulty at the same speed uses the same song.
        create(&original, &dir, &changes, "Other").unwrap();
        assert_eq!(files(), 5);
        let again = create(&original, &dir, &changes, "Other").unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_background_after_video() {
        assert_eq!(background(MAP), Some("bg image.jpg"));
    }
}
