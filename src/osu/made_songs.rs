//! The songs the toolbox made for new speeds, and which of them no difficulty
//! uses anymore.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::beatmap_file;
use crate::platform;
use crate::trash::Trash;

/// Absolute paths of the songs the toolbox made, in their beatmap folders.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MadeSongs {
    pub songs: Vec<PathBuf>,
}

impl MadeSongs {
    /// The saved record, or an empty one if there is none or it is broken.
    pub fn load_from(file: &Path) -> Self {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, file: &Path) -> io::Result<()> {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        std::fs::write(file, json)
    }

    /// Adds the song, unless it is already there.
    pub fn add(&mut self, song: PathBuf) {
        if !self.songs.contains(&song) {
            self.songs.push(song);
        }
    }
}

/// Where the record is kept.
pub fn record_file() -> PathBuf {
    platform::data_dir().join("made-songs.json")
}

/// Adds the song to the record in `file`.
pub fn record(file: &Path, song: &Path) -> io::Result<()> {
    let mut songs = MadeSongs::load_from(file);
    songs.add(song.to_owned());
    songs.save_to(file)
}

/// A made song that no difficulty uses anymore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub path: PathBuf,
    pub file_name: String,
    /// Title of the beatmap it was in.
    pub title: String,
    pub bytes: u64,
}

/// The recorded songs that still exist and no difficulty uses. Songs that are
/// gone are dropped from `record`.
pub fn leftovers(record: &mut MadeSongs) -> Vec<Leftover> {
    record.songs.retain(|song| song.exists());
    record
        .songs
        .iter()
        .filter(|song| !is_used(song))
        .map(|song| leftover(song))
        .collect()
}

/// Looks for leftovers in the record in `file`, and forgets the gone songs.
pub fn search(file: &Path) -> Vec<Leftover> {
    let mut record = MadeSongs::load_from(file);
    let before = record.songs.len();
    let found = leftovers(&mut record);
    if record.songs.len() != before {
        let _ = record.save_to(file);
    }
    found
}

/// Whether a `.osu` in the song's folder names it as its song. Windows names
/// don't care about case, so neither does this.
fn is_used(song: &Path) -> bool {
    let Some(name) = song.file_name().and_then(|name| name.to_str()) else {
        return true;
    };
    let Some(folder) = song.parent() else {
        return true;
    };
    beatmap_sources(folder).any(|source| {
        beatmap_file::audio(&source).is_some_and(|audio| audio.eq_ignore_ascii_case(name))
    })
}

/// The contents of every `.osu` in the folder.
fn beatmap_sources(folder: &Path) -> impl Iterator<Item = String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("osu"))
        })
        .filter_map(|path| std::fs::read_to_string(path).ok())
}

fn leftover(song: &Path) -> Leftover {
    let folder = song.parent().unwrap_or(song);
    let title = beatmap_sources(folder)
        .find_map(|source| title(&source))
        .or_else(|| Some(folder.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_default();
    Leftover {
        path: song.to_owned(),
        file_name: song
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        title,
        bytes: std::fs::metadata(song).map_or(0, |data| data.len()),
    }
}

/// The `Title:` of a beatmap.
fn title(source: &str) -> Option<String> {
    let title = source
        .lines()
        .find_map(|line| line.strip_prefix("Title:"))?
        .trim();
    Some(title.to_owned()).filter(|title| !title.is_empty())
}

/// What happened when moving songs to the trash.
#[derive(Debug, Default)]
pub struct Moved {
    pub moved: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, io::Error)>,
}

/// Moves the songs to the trash. The ones that moved leave the record in
/// `file`; the others stay, to be tried again.
pub fn move_to_trash(file: &Path, songs: &[PathBuf], trash: &dyn Trash) -> Moved {
    let mut result = Moved::default();
    for song in songs {
        match trash.move_to_trash(song) {
            Ok(()) => result.moved.push(song.clone()),
            Err(error) => result.failed.push((song.clone(), error)),
        }
    }
    let mut record = MadeSongs::load_from(file);
    record.songs.retain(|song| !result.moved.contains(song));
    let _ = record.save_to(file);
    result
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A beatmap folder with a song and a difficulty that names `audio`.
    fn beatmap(root: &Path, audio: &str) -> PathBuf {
        let folder = root.join("1 Artist - Title");
        std::fs::create_dir_all(&folder).unwrap();
        let map = format!(
            "[General]\r\nAudioFilename: {audio}\r\n\r\n[Metadata]\r\nTitle:Real Title\r\n"
        );
        std::fs::write(folder.join("a.osu"), map).unwrap();
        folder
    }

    fn song(folder: &Path, name: &str) -> PathBuf {
        let path = folder.join(name);
        std::fs::write(&path, vec![0u8; 2048]).unwrap();
        path
    }

    #[test]
    fn record_round_trips_without_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("inside/made-songs.json");
        record(&file, Path::new("/a/one.ogg")).unwrap();
        record(&file, Path::new("/a/two.ogg")).unwrap();
        record(&file, Path::new("/a/one.ogg")).unwrap();
        let saved = MadeSongs::load_from(&file);
        assert_eq!(
            saved.songs,
            [PathBuf::from("/a/one.ogg"), PathBuf::from("/a/two.ogg")]
        );
    }

    #[test]
    fn broken_record_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("made-songs.json");
        std::fs::write(&file, "{ not json").unwrap();
        assert_eq!(MadeSongs::load_from(&file), MadeSongs::default());
        assert_eq!(
            MadeSongs::load_from(&dir.path().join("missing.json")),
            MadeSongs::default()
        );
    }

    #[test]
    fn a_song_a_difficulty_names_is_not_a_leftover() {
        let dir = tempfile::tempdir().unwrap();
        let folder = beatmap(dir.path(), "a.ogg (1.2x).ogg");
        let used = song(&folder, "a.ogg (1.2x).ogg");
        let mut record = MadeSongs { songs: vec![used] };
        assert!(leftovers(&mut record).is_empty());
    }

    #[test]
    fn a_song_no_difficulty_names_is_a_leftover_with_the_beatmap_title() {
        let dir = tempfile::tempdir().unwrap();
        let folder = beatmap(dir.path(), "a.ogg");
        let unused = song(&folder, "a.ogg (1.3x).ogg");
        let mut record = MadeSongs {
            songs: vec![unused.clone()],
        };
        let found = leftovers(&mut record);
        assert_eq!(
            found,
            [Leftover {
                path: unused,
                file_name: "a.ogg (1.3x).ogg".into(),
                title: "Real Title".into(),
                bytes: 2048,
            }]
        );
    }

    #[test]
    fn the_title_falls_back_to_the_folder_name() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("2 Folder Name");
        std::fs::create_dir_all(&folder).unwrap();
        let unused = song(&folder, "a.ogg (1.3x).ogg");
        let found = leftovers(&mut MadeSongs {
            songs: vec![unused],
        });
        assert_eq!(found[0].title, "2 Folder Name");
    }

    #[test]
    fn the_name_is_compared_ignoring_case() {
        let dir = tempfile::tempdir().unwrap();
        let folder = beatmap(dir.path(), "  A.OGG (1.2X).ogg ");
        let used = song(&folder, "a.ogg (1.2x).ogg");
        assert!(leftovers(&mut MadeSongs { songs: vec![used] }).is_empty());
    }

    #[test]
    fn a_gone_song_is_dropped_from_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("made-songs.json");
        let gone = dir.path().join("gone.ogg");
        record(&file, &gone).unwrap();
        assert!(search(&file).is_empty());
        assert!(MadeSongs::load_from(&file).songs.is_empty());
    }

    /// Fails for the paths it was told to, and remembers the others.
    struct FakeTrash {
        fails: PathBuf,
        trashed: RefCell<Vec<PathBuf>>,
    }

    impl Trash for FakeTrash {
        fn move_to_trash(&self, path: &Path) -> io::Result<()> {
            if path == self.fails {
                return Err(io::Error::other("in use"));
            }
            self.trashed.borrow_mut().push(path.to_owned());
            Ok(())
        }
    }

    #[test]
    fn only_the_songs_that_moved_leave_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("made-songs.json");
        let songs: Vec<PathBuf> = ["one", "two", "three"]
            .map(|name| dir.path().join(name))
            .into();
        for song in &songs {
            record(&file, song).unwrap();
        }
        let trash = FakeTrash {
            fails: songs[1].clone(),
            trashed: RefCell::default(),
        };

        let result = move_to_trash(&file, &songs, &trash);

        assert_eq!(result.moved, [songs[0].clone(), songs[2].clone()]);
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.failed[0].0, songs[1]);
        assert_eq!(MadeSongs::load_from(&file).songs, [songs[1].clone()]);
    }
}
