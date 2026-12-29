//! Which map the preview plays: the one osu! has selected, else the last one
//! the Trainer saw, else the built-in demo.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::osu::live::{Live, Picked, Watcher};
use crate::preview::loaded::LoadedMap;

/// How long to wait for osu! to say what it has selected.
const LONGEST_WAIT: Duration = Duration::from_millis(600);
/// Between two looks at osu!'s memory.
const BETWEEN_LOOKS: Duration = Duration::from_millis(50);

/// Asks osu! which map its song select shows.
pub trait OsuReader: Send {
    /// `None` if osu! is closed, elsewhere, or doesn't answer in time.
    fn picked(&mut self, osu_dir: &Path) -> Option<Picked>;
}

/// The real osu!, read from its memory.
pub struct LiveOsu {
    /// Kept between reads, so that only the first one has to attach.
    watcher: Watcher,
}

impl LiveOsu {
    pub fn new() -> Self {
        Self {
            watcher: Watcher::new(),
        }
    }
}

impl OsuReader for LiveOsu {
    /// Takes up to [`LONGEST_WAIT`], so not for the UI thread.
    fn picked(&mut self, osu_dir: &Path) -> Option<Picked> {
        let started = Instant::now();
        loop {
            match self.watcher.poll(osu_dir) {
                Live::SongSelect(Some(picked)) => return Some(picked),
                Live::Closed | Live::Blocked | Live::Elsewhere => return None,
                // Attaching, or the song select is still settling.
                Live::Searching | Live::SongSelect(None) => {}
            }
            if started.elapsed() >= LONGEST_WAIT {
                return None;
            }
            thread::sleep(BETWEEN_LOOKS);
        }
    }
}

/// Where the map that plays comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Selected in osu! right now.
    Live(PathBuf),
    /// The last map the Trainer saw.
    Trainer(PathBuf),
    Demo,
}

/// The chosen map, loaded and ready to play.
pub struct Chosen {
    pub choice: Choice,
    pub loaded: LoadedMap,
}

/// Loads the first map that works of osu!'s, the Trainer's and the demo.
/// A map that can't be read, or isn't for osu!standard, is passed over.
/// Reads osu!'s memory and the files, so not for the UI thread.
pub fn choose_map(
    reader: &mut dyn OsuReader,
    osu_dir: Option<&Path>,
    songs_dir: &Path,
    last_seen: Option<Picked>,
) -> Chosen {
    let path_of = |picked: Picked| songs_dir.join(picked.folder).join(picked.file);
    let live = osu_dir
        .and_then(|dir| reader.picked(dir))
        .map(|picked| Choice::Live(path_of(picked)));
    let trainer = last_seen.map(|picked| Choice::Trainer(path_of(picked)));
    for choice in [live, trainer].into_iter().flatten() {
        let Some(path) = choice.path() else {
            continue;
        };
        match LoadedMap::load(path) {
            Ok(loaded) => return Chosen { choice, loaded },
            Err(error) => eprintln!("Not playing {} in the preview: {error}", path.display()),
        }
    }
    Chosen {
        choice: Choice::Demo,
        loaded: LoadedMap::demo(),
    }
}

impl Choice {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Live(path) | Self::Trainer(path) => Some(path),
            Self::Demo => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STANDARD: &str = include_str!("../../osu/beatmap/fixtures/all_kinds.osu");

    /// osu! as the test wants it: closed, or showing a map.
    struct FakeReader(Option<Picked>);

    impl OsuReader for FakeReader {
        fn picked(&mut self, _: &Path) -> Option<Picked> {
            self.0.clone()
        }
    }

    /// A songs folder with maps in it, removed at the end of the test.
    struct Songs(tempfile::TempDir);

    impl Songs {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn add(&self, folder: &str, text: &str) -> Picked {
            std::fs::create_dir_all(self.0.path().join(folder)).unwrap();
            std::fs::write(self.0.path().join(folder).join("map.osu"), text).unwrap();
            Picked {
                md5: folder.into(),
                folder: folder.into(),
                file: "map.osu".into(),
            }
        }

        fn path_of(&self, picked: &Picked) -> PathBuf {
            self.0.path().join(&picked.folder).join(&picked.file)
        }

        fn dir(&self) -> &Path {
            self.0.path()
        }
    }

    fn osu_dir() -> Option<&'static Path> {
        Some(Path::new("/osu"))
    }

    #[test]
    fn the_map_selected_in_osu_plays() {
        let songs = Songs::new();
        let live = songs.add("live", STANDARD);
        let trainer = songs.add("trainer", STANDARD);
        let mut osu = FakeReader(Some(live.clone()));

        let chosen = choose_map(&mut osu, osu_dir(), songs.dir(), Some(trainer));

        assert_eq!(chosen.choice, Choice::Live(songs.path_of(&live)));
    }

    #[test]
    fn osu_closed_falls_back_to_the_trainers_map() {
        let songs = Songs::new();
        let trainer = songs.add("trainer", STANDARD);

        let chosen = choose_map(
            &mut FakeReader(None),
            osu_dir(),
            songs.dir(),
            Some(trainer.clone()),
        );

        assert_eq!(chosen.choice, Choice::Trainer(songs.path_of(&trainer)));
        assert_eq!(chosen.loaded.map.objects.len(), 5);
    }

    #[test]
    fn no_trainer_map_falls_back_to_the_demo() {
        let songs = Songs::new();

        let chosen = choose_map(&mut FakeReader(None), osu_dir(), songs.dir(), None);

        assert_eq!(chosen.choice, Choice::Demo);
        assert!(chosen.loaded.map.label.contains("[Demo]"));
    }

    #[test]
    fn a_mania_map_falls_back() {
        let songs = Songs::new();
        let mania = songs.add("mania", &STANDARD.replace("Mode: 0", "Mode: 3"));
        let trainer = songs.add("trainer", STANDARD);

        let chosen = choose_map(
            &mut FakeReader(Some(mania)),
            osu_dir(),
            songs.dir(),
            Some(trainer.clone()),
        );

        assert_eq!(chosen.choice, Choice::Trainer(songs.path_of(&trainer)));
    }

    #[test]
    fn an_unreadable_live_map_falls_back() {
        let songs = Songs::new();
        let gone = Picked {
            md5: "gone".into(),
            folder: "deleted".into(),
            file: "map.osu".into(),
        };

        let chosen = choose_map(&mut FakeReader(Some(gone)), osu_dir(), songs.dir(), None);

        assert_eq!(chosen.choice, Choice::Demo);
    }

    #[test]
    fn without_an_osu_folder_osu_is_not_asked() {
        struct Panics;
        impl OsuReader for Panics {
            fn picked(&mut self, _: &Path) -> Option<Picked> {
                panic!("asked osu! without its folder")
            }
        }
        let songs = Songs::new();

        let chosen = choose_map(&mut Panics, None, songs.dir(), None);

        assert_eq!(chosen.choice, Choice::Demo);
    }
}
