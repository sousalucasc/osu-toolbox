//! Finds the files of beatmaps that the player can do without, and deletes
//! them. The songs and the difficulties themselves are never among them.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use super::beatmap_file;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Video,
    Storyboard,
    Hitsound,
    Skin,
    Background,
    /// What osu! doesn't use, such as Thumbs.db.
    Other,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Video,
        Kind::Hitsound,
        Kind::Storyboard,
        Kind::Skin,
        Kind::Other,
        Kind::Background,
    ];

    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub path: PathBuf,
    pub bytes: u64,
}

/// The files found in the folder of a beatmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetFiles {
    pub folder: PathBuf,
    pub files: Vec<Found>,
}

const VIDEOS: [&str; 11] = [
    "avi", "wmv", "flv", "mp4", "mpg", "mpeg", "mov", "mkv", "m4v", "webm", "3gp",
];
const IMAGES: [&str; 5] = ["png", "jpg", "jpeg", "bmp", "gif"];
const SOUNDS: [&str; 6] = ["wav", "ogg", "mp3", "aac", "flac", "m4a"];
const TEXTS: [&str; 3] = ["osu", "osb", "txt"];

/// Every beatmap folder with something to clean, in no particular order.
pub fn scan(songs_dir: &Path) -> io::Result<Vec<SetFiles>> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(songs_dir)? {
        let entry = entry?;
        // Links lead somewhere else, so they are left alone.
        if entry.file_type()?.is_dir() {
            folders.push(entry.path());
        }
    }
    let sets = folders
        .par_iter()
        .flat_map_iter(|folder| scan_folder(folder));
    Ok(sets.filter(|set| !set.files.is_empty()).collect())
}

/// The beatmap in the folder, and the ones in folders inside it. What can't
/// be read is skipped.
fn scan_folder(folder: &Path) -> Vec<SetFiles> {
    let mut sets = Vec::new();
    let mut files = Vec::new();
    if gather(folder, folder, &mut files, &mut sets).is_ok() && has_difficulties(&files) {
        if let Ok(files) = classify(&files) {
            sets.push(SetFiles {
                folder: folder.to_owned(),
                files,
            });
        }
    }
    sets
}

struct File {
    path: PathBuf,
    /// Inside the beatmap, as in [`normal`].
    name: String,
    bytes: u64,
}

impl File {
    fn is(&self, extension: &str) -> bool {
        !self.name.contains('/') && extension_of(&self.name) == extension
    }
}

fn has_difficulties(files: &[File]) -> bool {
    files.iter().any(|file| file.is("osu"))
}

/// Lists everything in `dir`. A folder inside with difficulties of its own is
/// another beatmap.
fn gather(
    beatmap: &Path,
    dir: &Path,
    files: &mut Vec<File>,
    sets: &mut Vec<SetFiles>,
) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if holds_difficulties(&path)? {
                sets.extend(scan_folder(&path));
            } else {
                gather(beatmap, &path, files, sets)?;
            }
        } else if kind.is_file() {
            let name = path.strip_prefix(beatmap).unwrap_or(&path);
            files.push(File {
                name: normal(&name.to_string_lossy()),
                bytes: entry.metadata()?.len(),
                path,
            });
        }
    }
    Ok(())
}

fn holds_difficulties(dir: &Path) -> io::Result<bool> {
    for entry in std::fs::read_dir(dir)? {
        if is_difficulty(&entry?.path()) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_difficulty(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("osu"))
}

/// A file name as osu! compares them: any case and either slash.
fn normal(name: &str) -> String {
    let name = name.trim().replace('\\', "/").to_lowercase();
    name.trim_start_matches("./").to_owned()
}

fn extension_of(name: &str) -> &str {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.rsplit_once('.').map_or("", |(_, extension)| extension)
}

fn classify(files: &[File]) -> io::Result<Vec<Found>> {
    let mut used = References::default();
    for file in files {
        // Without one of them there is no telling what the song is.
        if file.is("osu") {
            used.read_difficulty(&read(&file.path)?);
        } else if file.is("osb") {
            used.read_events(&read(&file.path)?);
        }
    }
    let found = files.iter().filter_map(|file| {
        Some(Found {
            kind: used.kind(&file.name)?,
            path: file.path.clone(),
            bytes: file.bytes,
        })
    });
    Ok(found.collect())
}

fn read(path: &Path) -> io::Result<String> {
    Ok(String::from_utf8_lossy(&std::fs::read(path)?).into_owned())
}

/// The files that the difficulties and the storyboard of a beatmap name.
#[derive(Default)]
struct References {
    /// Songs, and sounds that belong to certain objects. In some beatmaps
    /// those sounds are the song.
    kept: HashSet<String>,
    backgrounds: HashSet<String>,
    storyboard: HashSet<String>,
    /// What comes before and after the number of each picture.
    animations: Vec<(String, String)>,
    /// The storyboard plays sounds, so its file has to stay.
    has_samples: bool,
}

impl References {
    fn read_difficulty(&mut self, source: &str) {
        self.kept.extend(beatmap_file::audio(source).map(normal));
        self.read_events(source);
        let objects = source
            .lines()
            .skip_while(|line| line.trim_end() != "[HitObjects]")
            .skip(1);
        for line in objects {
            // `x,y,time,type,sound,0:0:0:0:file.wav`
            let file = line.trim_end().rsplit(':').next().unwrap_or_default();
            if SOUNDS.contains(&extension_of(&normal(file))) {
                self.kept.insert(normal(file));
            }
        }
    }

    fn read_events(&mut self, source: &str) {
        let variables = variables(source);
        let events = source
            .lines()
            .skip_while(|line| line.trim_end() != "[Events]")
            .skip(1)
            .take_while(|line| !line.starts_with('['));
        for line in events {
            // Commands start with a space or an underscore.
            if line.starts_with([' ', '_', '/']) {
                continue;
            }
            if line.contains('$') {
                let mut line = line.to_owned();
                for (name, value) in &variables {
                    line = line.replace(name.as_str(), value);
                }
                self.read_event(&line);
            } else {
                self.read_event(line);
            }
        }
    }

    fn read_event(&mut self, line: &str) {
        let Some((event, _)) = line.split_once(',') else {
            return;
        };
        let file = |place: usize| {
            let name = match line.split('"').nth(1) {
                Some(quoted) => Some(quoted),
                None => line.split(',').nth(place),
            };
            name.map(normal).filter(|name| !name.is_empty())
        };
        match event.trim() {
            "0" | "Background" => self.backgrounds.extend(file(2)),
            "4" | "Sprite" => {
                if let Some(name) = file(3) {
                    self.storyboard.extend(with_extensions(name));
                }
            }
            "6" | "Animation" => {
                for name in file(3).into_iter().flat_map(with_extensions) {
                    if let Some((stem, extension)) = name.rsplit_once('.') {
                        self.animations.push((stem.into(), extension.into()));
                    }
                }
            }
            "5" | "Sample" => {
                self.has_samples = true;
                self.kept.extend(file(3));
            }
            _ => {}
        }
    }

    /// What a file is, or `None` if it has to stay.
    fn kind(&self, name: &str) -> Option<Kind> {
        let extension = extension_of(name);
        if self.kept.contains(name) || extension == "osu" {
            None
        } else if self.backgrounds.contains(name) {
            Some(Kind::Background)
        } else if VIDEOS.contains(&extension) {
            Some(Kind::Video)
        } else if extension == "osb" {
            (!self.has_samples).then_some(Kind::Storyboard)
        } else if self.storyboard.contains(name) || self.is_in_animation(name) {
            Some(Kind::Storyboard)
        } else if is_hitsound(name) {
            Some(Kind::Hitsound)
        } else if is_skin_element(name) {
            Some(Kind::Skin)
        } else {
            let known = [&VIDEOS[..], &IMAGES, &SOUNDS, &TEXTS];
            let is_known = known.iter().any(|list| list.contains(&extension));
            (!is_known).then_some(Kind::Other)
        }
    }

    fn is_in_animation(&self, name: &str) -> bool {
        self.animations.iter().any(|(stem, extension)| {
            name.strip_prefix(stem.as_str())
                .and_then(|rest| rest.strip_suffix(extension.as_str()))
                .and_then(|rest| rest.strip_suffix('.'))
                .is_some_and(|number| {
                    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
                })
        })
    }
}

/// `$name=value` lines, which storyboards use to be shorter. The longest
/// names come first, so that `$a` doesn't replace a part of `$ab`.
fn variables(source: &str) -> Vec<(String, String)> {
    let mut variables: Vec<(String, String)> = source
        .lines()
        .skip_while(|line| line.trim_end() != "[Variables]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter(|line| line.starts_with('$'))
        .filter_map(|line| line.trim_end().split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    variables.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    variables
}

/// osu! finds a picture even if the storyboard leaves out its extension.
fn with_extensions(name: String) -> Vec<String> {
    if IMAGES.contains(&extension_of(&name)) {
        return vec![name];
    }
    IMAGES.iter().map(|e| format!("{name}.{e}")).collect()
}

/// `soft-hitclap3.wav`: a sound that replaces one of the skin's.
fn is_hitsound(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let stem = stem.strip_prefix("taiko-").unwrap_or(stem);
    let sound = ["normal-", "soft-", "drum-"]
        .iter()
        .find_map(|set| stem.strip_prefix(set));
    SOUNDS.contains(&extension)
        && sound.is_some_and(|sound| {
            matches!(
                sound.trim_end_matches(|c: char| c.is_ascii_digit()),
                "hitnormal"
                    | "hitwhistle"
                    | "hitfinish"
                    | "hitclap"
                    | "slidertick"
                    | "sliderslide"
                    | "sliderwhistle"
            )
        })
}

/// Elements of a skin whose names start like this.
const SKIN_PREFIXES: [&str; 25] = [
    "button-",
    "comboburst-",
    "default-",
    "fruit-",
    "inputoverlay-",
    "mania-",
    "menu-",
    "mode-",
    "nightcore-",
    "pause-",
    "pippidon",
    "play-",
    "ranking-",
    "score-",
    "scorebar-",
    "scoreentry-",
    "section-",
    "select-",
    "selection-",
    "sliderb-",
    "spinner-",
    "taiko-",
    "taikobigcircle",
    "taikohitcircle",
    "options-",
];

/// Elements of a skin with exactly these names, besides the number of a frame.
const SKIN_NAMES: [&str; 56] = [
    "applause",
    "approachcircle",
    "combobreak",
    "comboburst",
    "count",
    "count1",
    "count1s",
    "count2",
    "count2s",
    "count3",
    "count3s",
    "cursor",
    "cursor-smoke",
    "cursormiddle",
    "cursortrail",
    "fail-background",
    "failsound",
    "followpoint",
    "go",
    "gos",
    "hit0",
    "hit50",
    "hit100",
    "hit100k",
    "hit300",
    "hit300g",
    "hit300k",
    "hitcircle",
    "hitcircleoverlay",
    "hitcircleselect",
    "lighting",
    "lightingl",
    "lightingn",
    "masking-border",
    "particle50",
    "particle100",
    "particle300",
    "ready",
    "readys",
    "reversearrow",
    "sectionfail",
    "sectionpass",
    "sliderb",
    "sliderendcircle",
    "sliderendcircleoverlay",
    "sliderfollowcircle",
    "sliderpoint10",
    "sliderpoint30",
    "sliderscorepoint",
    "sliderstartcircle",
    "sliderstartcircleoverlay",
    "spinnerbonus",
    "spinnerspin",
    "star",
    "star2",
    "target",
];

/// Whether osu! would use it instead of the player's skin.
fn is_skin_element(name: &str) -> bool {
    if name == "skin.ini" {
        return true;
    }
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    if name.contains('/') || !(IMAGES.contains(&extension) || SOUNDS.contains(&extension)) {
        return false;
    }
    let stem = stem.strip_suffix("@2x").unwrap_or(stem);
    let without_digits = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    let without_frame = without_digits.strip_suffix('-').unwrap_or(stem);
    SKIN_PREFIXES.iter().any(|prefix| stem.starts_with(prefix))
        || SKIN_NAMES.contains(&stem)
        || SKIN_NAMES.contains(&without_frame)
        // The frames of the slider ball have no dash.
        || without_digits == "sliderb"
}

/// How a deletion went.
#[derive(Debug, Default)]
pub struct Deleted {
    pub files: usize,
    pub bytes: u64,
    pub failed: Vec<(PathBuf, io::Error)>,
}

/// Deletes the files for good, and the folders inside beatmaps that end up
/// empty. Only touches what is inside a beatmap of `songs_dir`.
pub fn delete_files(songs_dir: &Path, files: &[(PathBuf, u64)]) -> Deleted {
    let results: Vec<_> = files
        .par_iter()
        .map(|(path, bytes)| {
            let result = match is_inside_beatmap(songs_dir, path) {
                true => std::fs::remove_file(path),
                false => Err(io::Error::other("it is not in a beatmap")),
            };
            (path, *bytes, result)
        })
        .collect();
    let mut deleted = Deleted::default();
    let mut parents = HashSet::new();
    for (path, bytes, result) in results {
        match result {
            Ok(()) => {
                deleted.files += 1;
                deleted.bytes += bytes;
                parents.extend(path.parent().map(Path::to_owned));
            }
            // Someone else was faster.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => deleted.failed.push((path.clone(), error)),
        }
    }
    for parent in parents {
        remove_empty_folders(songs_dir, &parent);
    }
    deleted
}

/// `remove_dir` fails on a folder with something in it, which ends the loop.
fn remove_empty_folders(songs_dir: &Path, folder: &Path) {
    let mut folder = folder;
    while is_inside_beatmap(songs_dir, folder) && std::fs::remove_dir(folder).is_ok() {
        let Some(parent) = folder.parent() else {
            return;
        };
        folder = parent;
    }
}

fn is_inside_beatmap(songs_dir: &Path, path: &Path) -> bool {
    depth_inside(songs_dir, path).is_some_and(|depth| depth >= 2)
}

/// How many folders below `songs_dir` the path is. `None` if it is not there,
/// or tries to get out with `..`.
fn depth_inside(songs_dir: &Path, path: &Path) -> Option<usize> {
    use std::path::Component;
    let inside = path.strip_prefix(songs_dir).ok()?;
    let mut parts = inside.components();
    let is_plain = parts.all(|part| matches!(part, Component::Normal(_)));
    is_plain.then(|| inside.components().count())
}

/// What deleting some difficulties takes away.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Folders where no other difficulty is left.
    pub folders: Vec<(PathBuf, u64)>,
    /// Difficulties whose folder stays, because it has others.
    pub files: Vec<(PathBuf, u64)>,
}

impl Plan {
    pub fn bytes(&self) -> u64 {
        let all = self.folders.iter().chain(&self.files);
        all.map(|(_, bytes)| bytes).sum()
    }
}

/// Finds out what has to go for the difficulties, given their `.osu` files.
/// It reads the folders and changes nothing.
pub fn plan(songs_dir: &Path, difficulties: &[PathBuf]) -> Plan {
    let mut by_folder: HashMap<&Path, Vec<&PathBuf>> = HashMap::new();
    for path in difficulties {
        if let (Some(folder), true) = (path.parent(), is_inside_beatmap(songs_dir, path)) {
            by_folder.entry(folder).or_default().push(path);
        }
    }
    let plans: Vec<Plan> = by_folder
        .into_par_iter()
        .map(|(folder, chosen)| plan_folder(folder, &chosen))
        .collect();
    let mut whole = Plan::default();
    for plan in plans {
        whole.folders.extend(plan.folders);
        whole.files.extend(plan.files);
    }
    whole.folders.sort();
    whole.files.sort();
    whole
}

fn plan_folder(folder: &Path, chosen: &[&PathBuf]) -> Plan {
    let mut plan = Plan::default();
    if let Ok((bytes, difficulties)) = contents(folder) {
        let is_chosen = |path: &PathBuf| chosen.iter().any(|c| same_file(c, path));
        if !difficulties.is_empty() && difficulties.iter().all(is_chosen) {
            plan.folders.push((folder.to_owned(), bytes));
            return plan;
        }
    }
    for path in chosen {
        if let Ok(data) = std::fs::metadata(path) {
            plan.files.push(((*path).clone(), data.len()));
        }
    }
    plan
}

/// Names on Windows don't care about case.
fn same_file(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// The size of a folder and every difficulty in it, however deep. It fails on
/// a link, because what is behind it is not part of the beatmap.
fn contents(folder: &Path) -> io::Result<(u64, Vec<PathBuf>)> {
    if std::fs::symlink_metadata(folder)?.is_symlink() {
        return Err(io::Error::other("it is a link"));
    }
    let (mut bytes, mut difficulties) = (0, Vec::new());
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file() {
            bytes += entry.metadata()?.len();
            if is_difficulty(&path) {
                difficulties.push(path);
            }
        } else {
            let (inner_bytes, inner) = contents(&path)?;
            bytes += inner_bytes;
            difficulties.extend(inner);
        }
    }
    Ok((bytes, difficulties))
}

/// Deletes difficulties for good, and the whole beatmap when none is left.
pub fn delete_difficulties(songs_dir: &Path, difficulties: &[PathBuf]) -> Deleted {
    // Planned again, as something may have changed since the player saw it.
    let plan = plan(songs_dir, difficulties);
    let mut deleted = delete_files(songs_dir, &plan.files);
    let results: Vec<_> = plan
        .folders
        .into_par_iter()
        .map(|(folder, bytes)| {
            let result = match depth_inside(songs_dir, &folder) {
                Some(1..) => std::fs::remove_dir_all(&folder),
                _ => Err(io::Error::other("it is not a beatmap")),
            };
            (folder, bytes, result)
        })
        .collect();
    for (folder, bytes, result) in results {
        match result {
            Ok(()) => {
                deleted.files += 1;
                deleted.bytes += bytes;
            }
            Err(error) => deleted.failed.push((folder, error)),
        }
    }
    deleted
}

/// The deleted difficulties that `osu!.db` still lists, because osu! only
/// updates it the next time it is open.
pub mod gone {
    use std::collections::HashSet;
    use std::io;
    use std::path::{Path, PathBuf};

    /// Adds to the ones in `file`.
    pub fn add(file: &Path, difficulties: &[PathBuf]) -> io::Result<()> {
        let mut all = load(file);
        all.extend(difficulties.iter().filter(|path| !path.exists()).cloned());
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let json = serde_json::to_string(&all).map_err(io::Error::other)?;
        std::fs::write(file, json)
    }

    /// The ones that are still gone. One that is back was downloaded again.
    pub fn load(file: &Path) -> HashSet<PathBuf> {
        let saved: HashSet<PathBuf> = std::fs::read_to_string(file)
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        saved.into_iter().filter(|path| !path.exists()).collect()
    }

    /// Forgets the ones that osu! no longer lists either.
    pub fn keep_only(file: &Path, listed: &HashSet<PathBuf>) {
        let all = load(file);
        if !all.is_empty() && !all.iter().all(|path| listed.contains(path)) {
            let left: HashSet<_> = all.intersection(listed).collect();
            if let Ok(json) = serde_json::to_string(&left) {
                let _ = std::fs::write(file, json);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "osu file format v14\r\n\r\n[General]\r\nAudioFilename: Song.mp3\r\nMode: 0\r\n\r\n[Events]\r\n//Background and Video events\r\nVideo,120,\"clip.avi\"\r\n0,0,\"BG.jpg\",0,0\r\nSprite,Background,Centre,\"BG.jpg\",320,240\r\n F,0,0,1,1\r\nSprite,Foreground,Centre,\"sb\\star, two.png\",320,240\r\nSample,100,0,\"sb/voice.wav\",80\r\n\r\n[HitObjects]\r\n256,192,1000,1,0,0:0:0:0:\r\n256,192,2000,1,0,0:0:0:70:applause.wav\r\n";
    const STORYBOARD: &str = "[Variables]\r\n$p=sb/part\r\n$pic=sb/\r\n[Events]\r\nAnimation,Foreground,Centre,\"$picframe.png\",320,240,3,50\r\nSprite,Foreground,Centre,\"$p\",320,240\r\n";

    fn write(folder: &Path, name: &str, bytes: usize) -> PathBuf {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![0; bytes]).unwrap();
        path
    }

    fn map(folder: &Path, name: &str, source: &str) -> PathBuf {
        let path = write(folder, name, 0);
        std::fs::write(&path, source).unwrap();
        path
    }

    fn names(root: &Path, set: &SetFiles, kind: Kind) -> Vec<String> {
        let mut names: Vec<_> = set
            .files
            .iter()
            .filter(|file| file.kind == kind)
            .map(|file| normal(&file.path.strip_prefix(root).unwrap().to_string_lossy()))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn tells_the_files_of_a_beatmap_apart() {
        let songs = tempfile::tempdir().unwrap();
        let folder = songs.path().join("1 A - B");
        map(&folder, "a.osu", MAP);
        map(&folder, "a.osb", STORYBOARD);
        for name in [
            "song.mp3",
            "bg.jpg",
            "clip.avi",
            "unused.mp4",
            "sb/star, two.png",
            "sb/voice.wav",
            "sb/frame0.png",
            "sb/frame12.png",
            "sb/frames.png",
            "sb/part.png",
            "soft-hitclap3.wav",
            "taiko-drum-hitnormal.ogg",
            "soft-spoken.wav",
            "applause.wav",
            "hit300g-4.png",
            "sliderb3@2x.png",
            "starlight.png",
            "country.png",
            "skin.ini",
            "Thumbs.db",
            "notes.txt",
            "old song.mp3",
        ] {
            write(&folder, name, 10);
        }
        let sets = scan(songs.path()).unwrap();
        let [set] = &sets[..] else { panic!("{sets:?}") };
        let names = |kind| names(&folder, set, kind);
        assert_eq!(names(Kind::Video), ["clip.avi", "unused.mp4"]);
        assert_eq!(names(Kind::Background), ["bg.jpg"]);
        // The storyboard file stays, because sounds may be all there is.
        assert_eq!(
            names(Kind::Storyboard),
            [
                "sb/frame0.png",
                "sb/frame12.png",
                "sb/part.png",
                "sb/star, two.png"
            ]
        );
        assert_eq!(
            names(Kind::Hitsound),
            ["soft-hitclap3.wav", "taiko-drum-hitnormal.ogg"]
        );
        // An object plays applause.wav, so it is not from a skin.
        assert_eq!(
            names(Kind::Skin),
            ["hit300g-4.png", "skin.ini", "sliderb3@2x.png"]
        );
        assert_eq!(names(Kind::Other), ["thumbs.db"]);
    }

    #[test]
    fn a_storyboard_without_sounds_goes_with_its_pictures() {
        let songs = tempfile::tempdir().unwrap();
        let folder = songs.path().join("1 A - B");
        map(&folder, "a.osu", "[General]\r\nAudioFilename: a.mp3\r\n");
        map(&folder, "a.osb", STORYBOARD);
        let sets = scan(songs.path()).unwrap();
        assert_eq!(names(&folder, &sets[0], Kind::Storyboard), ["a.osb"]);
    }

    #[test]
    fn beatmaps_inside_folders_are_on_their_own() {
        let songs = tempfile::tempdir().unwrap();
        let pack = songs.path().join("pack");
        for name in ["one", "two"] {
            map(&pack.join(name), "a.osu", MAP);
            write(&pack.join(name), "bg.jpg", 10);
        }
        // Without a difficulty, nobody knows what this is.
        write(songs.path(), "not a beatmap/video.mp4", 10);
        let mut folders: Vec<_> = scan(songs.path())
            .unwrap()
            .into_iter()
            .map(|set| set.folder)
            .collect();
        folders.sort();
        assert_eq!(folders, [pack.join("one"), pack.join("two")]);
    }

    #[test]
    fn deletes_only_inside_beatmaps() {
        let root = tempfile::tempdir().unwrap();
        let songs = root.path().join("Songs");
        let folder = songs.join("1 A - B");
        let outside = write(root.path(), "osu!.db", 5);
        let loose = write(&songs, "waiting.osz", 5);
        let song = write(&folder, "song.mp3", 5);
        let picture = write(&folder, "sb/deep/one.png", 7);
        let sneaky = folder.join("../../osu!.db");
        let files = [&outside, &loose, &picture, &sneaky].map(|path| (path.clone(), 7));

        let deleted = delete_files(&songs, &files);

        assert_eq!((deleted.files, deleted.bytes), (1, 7));
        assert_eq!(deleted.failed.len(), 3);
        assert!(outside.exists() && loose.exists() && song.exists());
        // The folders it left empty are gone, but not the beatmap.
        assert!(!folder.join("sb").exists() && folder.exists());
    }

    #[test]
    fn a_beatmap_goes_whole_only_when_no_difficulty_is_left() {
        let root = tempfile::tempdir().unwrap();
        let songs = root.path().join("Songs");
        let (mixed, single) = (songs.join("1 mixed"), songs.join("2 single"));
        let taiko = map(&mixed, "taiko.osu", MAP);
        let standard = map(&mixed, "standard.osu", MAP);
        map(&single, "Only.osu", MAP);
        write(&mixed, "song.mp3", 100);
        write(&single, "song.mp3", 100);
        // osu! may have written the name in another case.
        let chosen = [taiko.clone(), single.join("only.OSU")];

        let planned = plan(&songs, &chosen);
        let size = MAP.len() as u64;
        assert_eq!(planned.files, [(taiko.clone(), size)]);
        assert_eq!(planned.folders, [(single.clone(), size + 100)]);
        assert_eq!(planned.bytes(), 2 * size + 100);

        let deleted = delete_difficulties(&songs, &chosen);
        assert!(deleted.failed.is_empty(), "{deleted:?}");
        assert_eq!(deleted.bytes, planned.bytes());
        assert!(!taiko.exists() && !single.exists());
        assert!(standard.exists() && mixed.join("song.mp3").exists());
    }

    #[test]
    fn a_broken_database_never_deletes_the_songs_folder() {
        let root = tempfile::tempdir().unwrap();
        let songs = root.path().join("Songs");
        let other = map(&songs.join("1 A"), "a.osu", MAP);
        let loose = map(&songs, "loose.osu", MAP);
        let outside = map(root.path(), "outside.osu", MAP);
        // An empty folder name, a way out, and an absolute path.
        let chosen = [
            songs.join("").join("loose.osu"),
            songs.join("..").join("outside.osu"),
            outside.clone(),
        ];
        assert_eq!(plan(&songs, &chosen), Plan::default());
        assert_eq!(delete_difficulties(&songs, &chosen).files, 0);
        assert!(other.exists() && loose.exists() && outside.exists());
    }

    #[test]
    fn a_difficulty_in_a_folder_inside_keeps_the_beatmap() {
        let songs = tempfile::tempdir().unwrap();
        let folder = songs.path().join("1 A");
        let chosen = map(&folder, "a.osu", MAP);
        let inner = map(&folder.join("extra"), "b.osu", MAP);
        delete_difficulties(songs.path(), std::slice::from_ref(&chosen));
        assert!(!chosen.exists() && inner.exists());
    }

    #[test]
    fn remembers_what_osu_still_lists() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("data/deleted-maps.json");
        let there = write(dir.path(), "there.osu", 1);
        let (a, b) = (dir.path().join("a.osu"), dir.path().join("b.osu"));
        gone::add(&record, &[a.clone(), there]).unwrap();
        gone::add(&record, std::slice::from_ref(&b)).unwrap();
        assert_eq!(gone::load(&record), HashSet::from([a.clone(), b.clone()]));
        // osu! forgot one, and the other was downloaded again.
        gone::keep_only(&record, &HashSet::from([a.clone()]));
        assert_eq!(gone::load(&record), HashSet::from([a.clone()]));
        write(dir.path(), "a.osu", 1);
        assert!(gone::load(&record).is_empty());
    }

    #[test]
    #[ignore = "needs osu! installed"]
    fn scans_the_real_songs() {
        let dir = crate::osu::install::find().expect("osu! installed");
        let started = std::time::Instant::now();
        let sets = scan(&crate::osu::install::songs_dir(&dir)).unwrap();
        println!("{} beatmaps in {:?}", sets.len(), started.elapsed());
        for kind in Kind::ALL {
            let files = sets.iter().flat_map(|s| &s.files);
            let sizes: Vec<u64> = files.filter(|f| f.kind == kind).map(|f| f.bytes).collect();
            let megabytes = sizes.iter().sum::<u64>() >> 20;
            println!("{kind:?}: {} files, {megabytes} MB", sizes.len());
        }
        assert!(!sets.is_empty());
    }
}
