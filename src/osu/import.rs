//! Adds new difficulties to osu! while it is open, without having to press F5.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::beatmap_file::{self, Changes};
use super::install;
use super::made_songs;
use super::reader::invalid;
use crate::platform;

/// How long osu! has to add it. It can be slow with a big beatmap.
const LONGEST_WAIT: Duration = Duration::from_secs(30);
/// By then osu! no longer needs what was left behind.
const OLD: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Created {
    /// Written next to the original, where osu! still has to look for it.
    Written,
    /// osu! added it.
    Added,
    /// osu! received it, but has not added it so far.
    Sent,
}

/// Creates the difficulty. If osu! is open it goes in as an `.osz`, the same
/// as a downloaded beatmap. Otherwise it is written next to the original. A new
/// song is recorded in `record`, so it can be cleaned up later.
pub fn create(
    osu_dir: Option<&Path>,
    songs_dir: &Path,
    original: &Path,
    changes: &Changes,
    version: &str,
    record: &Path,
) -> io::Result<Created> {
    let folder = original
        .parent()
        .ok_or_else(|| invalid("the beatmap has no folder"))?;
    // osu! would extract folders inside other folders somewhere else.
    let open = osu_dir
        .filter(|_| folder.parent() == Some(songs_dir))
        .and_then(|dir| Some((dir, install::process(dir)?)));
    let Some((osu_dir, pid)) = open else {
        let made = beatmap_file::create(original, folder, changes, version)?;
        record_song(record, folder, made.song);
        return Ok(Created::Written);
    };

    let work = work_dir(&std::env::temp_dir().join("osu-toolbox-import"))?;
    let sent = send(pid, osu_dir, folder, original, &work, changes, version);
    // If osu! has not added it yet, it may still need the file.
    if !matches!(sent, Ok((Created::Sent, _))) {
        let _ = std::fs::remove_dir_all(&work);
    }
    let (created, song) = sent?;
    record_song(record, folder, song);
    Ok(created)
}

/// Remembers the song for the clean up. The difficulty is already made, so a
/// record that can't be saved only means the song is not cleaned up later.
fn record_song(record: &Path, folder: &Path, song: Option<String>) {
    if let Some(song) = song {
        let _ = made_songs::record(record, &folder.join(song));
    }
}

fn send(
    pid: u32,
    osu_dir: &Path,
    folder: &Path,
    original: &Path,
    work: &Path,
    changes: &Changes,
    version: &str,
) -> io::Result<(Created, Option<String>)> {
    let new = work.join("new");
    std::fs::create_dir(&new)?;
    let made = beatmap_file::create(original, &new, changes, version)?;
    let osz = pack(folder, &new, work)?;
    platform::send_to_osu(pid, osu_dir, &osz)?;
    let added = folder.join(made.map.file_name().unwrap_or_default());
    let created = if wait(&osz, &added, LONGEST_WAIT) {
        Created::Added
    } else {
        Created::Sent
    };
    Ok((created, made.song))
}

/// A new folder for each difficulty, because osu! may still be reading the
/// one from before.
fn work_dir(root: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    for entry in std::fs::read_dir(root)?.flatten() {
        let modified = entry.metadata().and_then(|data| data.modified());
        let age = modified.ok().and_then(|time| time.elapsed().ok());
        if age.is_some_and(|age| age > OLD) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let work = root.join(format!("{}-{}", std::process::id(), now.as_nanos()));
    std::fs::create_dir(&work)?;
    Ok(work)
}

/// Whether osu! finished: it takes the `.osz` away, and the new beatmap is the
/// last thing inside.
fn wait(osz: &Path, added: &Path, longest: Duration) -> bool {
    let started = Instant::now();
    loop {
        if !osz.exists() && added.exists() {
            return true;
        }
        if started.elapsed() >= longest {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Makes an `.osz` with everything in the beatmap's folder and in `new`. It
/// has to be everything, or osu! could lose the rest.
fn pack(folder: &Path, new: &Path, into: &Path) -> io::Result<PathBuf> {
    let mut name = folder
        .file_name()
        .ok_or_else(|| invalid("the folder has no name"))?
        .to_owned();
    name.push(".osz");
    let path = into.join(name);
    let mut zip = ZipWriter::new(io::BufWriter::new(File::create(&path)?));
    add_folder(&mut zip, folder, "")?;
    add_folder(&mut zip, new, "")?;
    let file = zip.finish().map_err(io::Error::other)?;
    file.into_inner().map_err(|e| e.into_error())?;
    Ok(path)
}

fn add_folder(
    zip: &mut ZipWriter<impl io::Write + io::Seek>,
    folder: &Path,
    prefix: &str,
) -> io::Result<()> {
    // Songs, images and videos are already compressed.
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut entries = std::fs::read_dir(folder)?.collect::<io::Result<Vec<_>>>()?;
    // Beatmaps go last, so when one is there its song is too.
    entries.sort_by_key(|entry| entry.path().extension().is_some_and(|e| e == "osu"));
    for entry in entries {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| invalid("a file has an invalid name"))?;
        let name = format!("{prefix}{name}");
        if entry.file_type()?.is_dir() {
            add_folder(zip, &entry.path(), &format!("{name}/"))?;
        } else {
            let mut file = File::open(entry.path())?;
            let options = options.large_file(file.metadata()?.len() >= u64::from(u32::MAX));
            zip.start_file(name, options).map_err(io::Error::other)?;
            io::copy(&mut file, zip)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_the_whole_folder_and_the_new_files() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-pack-{}", std::process::id()));
        let (folder, new) = (dir.join("1 A - B. (C)"), dir.join("new"));
        std::fs::create_dir_all(folder.join("sb")).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(folder.join("a.osu"), "old").unwrap();
        std::fs::write(folder.join("sb").join("ボ.png"), "image").unwrap();
        std::fs::write(new.join("b.osu"), "new").unwrap();
        std::fs::write(new.join("c.ogg"), "song").unwrap();

        let osz = pack(&folder, &new, &dir).unwrap();
        assert_eq!(osz.file_name().unwrap(), "1 A - B. (C).osz");
        let mut zip = zip::ZipArchive::new(File::open(osz).unwrap()).unwrap();
        for (name, content) in [
            ("a.osu", "old"),
            ("sb/ボ.png", "image"),
            ("b.osu", "new"),
            ("c.ogg", "song"),
        ] {
            let file = zip.by_name(name).unwrap();
            assert_eq!(io::read_to_string(file).unwrap(), content);
        }
        assert_eq!(zip.len(), 4);
        assert_eq!(zip.by_index(3).unwrap().name().unwrap(), "b.osu");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "needs osu! open in song select, and adds a test beatmap to it"]
    fn adds_to_the_real_osu() {
        const MAP: &str = "osu file format v14\r\n\r\n[General]\r\nAudioFilename: a.ogg\r\n\r\n[Metadata]\r\nTitle:osu-toolbox test\r\nArtist:Test\r\nCreator:Test\r\nVersion:Normal\r\nBeatmapID:0\r\nBeatmapSetID:-1\r\n\r\n[Difficulty]\r\nHPDrainRate:5\r\nCircleSize:4\r\nOverallDifficulty:8\r\nApproachRate:9\r\nSliderMultiplier:1.8\r\nSliderTickRate:1\r\n\r\n[TimingPoints]\r\n0,500,4,2,1,60,1,0\r\n\r\n[HitObjects]\r\n256,192,1000,1,0\r\n100,100,2000,1,0\r\n";
        let osu = install::find().expect("osu! installed");
        let songs = install::songs_dir(&osu);
        let folder = songs.join("osu-toolbox test");
        // Fails if it exists, so that nothing of the player is touched.
        std::fs::create_dir(&folder).unwrap();
        std::fs::create_dir(folder.join("sb")).unwrap();
        let original = folder.join("Test - osu-toolbox test (Test) [Normal].osu");
        std::fs::write(&original, MAP).unwrap();
        std::fs::write(folder.join("a.ogg"), crate::osu::audio::tests::clicks()).unwrap();
        std::fs::write(folder.join("sb").join("extra.txt"), "extra").unwrap();

        let difficulty = beatmap_file::Difficulty {
            ar: 9.0,
            od: 8.0,
            cs: 4.0,
            hp: 5.0,
        };
        let mut changes = Changes::none(difficulty, 0);
        // One right after the other, and the second has its own song.
        for (rate, version) in [(1.2, "Normal 1.2x"), (1.3, "Normal 1.3x")] {
            changes.rate = rate;
            let started = Instant::now();
            let record = std::env::temp_dir().join("osu-toolbox-test-made-songs.json");
            let created = create(Some(&osu), &songs, &original, &changes, version, &record);
            println!("{version}: {created:?} in {:?}", started.elapsed());
            assert_eq!(created.unwrap(), Created::Added);
        }
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(std::fs::read_to_string(&original).unwrap(), MAP);
        for name in [
            "a.ogg",
            "sb/extra.txt",
            "a.ogg (1.2x).ogg",
            "a.ogg (1.3x).ogg",
            "Test - osu-toolbox test (Test) [Normal 1.2x].osu",
            "Test - osu-toolbox test (Test) [Normal 1.3x].osu",
        ] {
            assert!(folder.join(name).exists(), "{name} is missing");
        }
    }

    #[test]
    fn a_song_written_next_to_the_beatmap_is_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let songs = dir.path().join("Songs");
        let folder = songs.join("1 A - B");
        std::fs::create_dir_all(&folder).unwrap();
        let original = folder.join("A - B (C) [Normal].osu");
        let map = "osu file format v14\r\n\r\n[General]\r\nAudioFilename: a.ogg\r\n\r\n[Metadata]\r\nTitle:B\r\n\r\n[Difficulty]\r\nHPDrainRate:5\r\nCircleSize:4\r\nOverallDifficulty:8\r\nApproachRate:9\r\nSliderMultiplier:1.8\r\n\r\n[HitObjects]\r\n256,192,1000,1,0\r\n";
        std::fs::write(&original, map).unwrap();
        std::fs::write(folder.join("a.ogg"), crate::osu::audio::tests::clicks()).unwrap();
        let record = dir.path().join("data/made-songs.json");
        let difficulty = beatmap_file::Difficulty {
            ar: 9.0,
            od: 8.0,
            cs: 4.0,
            hp: 5.0,
        };
        let mut changes = Changes::none(difficulty, 0);
        changes.rate = 1.2;

        let created = create(None, &songs, &original, &changes, "Normal 1.2x", &record);

        assert_eq!(created.unwrap(), Created::Written);
        let recorded = made_songs::MadeSongs::load_from(&record).songs;
        assert_eq!(recorded, [folder.join("a.ogg (1.2x).ogg")]);
        assert!(recorded[0].exists());
    }

    #[test]
    fn each_difficulty_has_its_own_folder() {
        let root = std::env::temp_dir().join(format!("osu-toolbox-work-{}", std::process::id()));
        let first = work_dir(&root).unwrap();
        std::fs::write(first.join("a.osz"), "being read").unwrap();
        let second = work_dir(&root).unwrap();
        assert_ne!(first, second);
        assert!(first.join("a.osz").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn waits_until_osu_adds_it() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-wait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (osz, map) = (dir.join("a.osz"), dir.join("a.osu"));
        std::fs::write(&osz, "").unwrap();
        std::fs::write(&map, "").unwrap();
        // osu! is not done while the .osz is there.
        assert!(!wait(&osz, &map, Duration::ZERO));
        std::fs::remove_file(&osz).unwrap();
        assert!(wait(&osz, &map, Duration::ZERO));
        std::fs::remove_file(&map).unwrap();
        assert!(!wait(&osz, &map, Duration::ZERO));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
