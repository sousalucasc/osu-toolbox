//! Reads and writes osu! stable's `collection.db`.
//!
//! Format: i32 version, i32 collection count and, for each one, its name,
//! i32 beatmap count and the MD5 of each beatmap.

use std::collections::HashSet;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::reader::Reader;

/// Any version works for osu!; this one is only used when there is no file.
const NEW_FILE_VERSION: i32 = 20150203;
const BACKUPS_KEPT: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub name: String,
    pub beatmap_md5s: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Database {
    version: i32,
    pub collections: Vec<Collection>,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            version: NEW_FILE_VERSION,
            collections: Vec::new(),
        }
    }
}

impl Database {
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        // No content means the player has not created any collection yet.
        if bytes.is_empty() {
            return Ok(Self::default());
        }
        let mut reader = Reader::new(bytes);
        let version = reader.i32()?;
        let count = reader.count()?;

        // Don't reserve memory from `count`: it can be huge in a corrupted file.
        let mut collections = Vec::new();
        for _ in 0..count {
            let name = reader.string()?;
            let maps = reader.count()?;
            let beatmap_md5s = (0..maps)
                .map(|_| reader.string())
                .collect::<io::Result<_>>()?;
            collections.push(Collection { name, beatmap_md5s });
        }
        Ok(Self {
            version,
            collections,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(self.version.to_le_bytes());
        out.extend((self.collections.len() as i32).to_le_bytes());
        for collection in &self.collections {
            write_string(&mut out, &collection.name);
            out.extend((collection.beatmap_md5s.len() as i32).to_le_bytes());
            for md5 in &collection.beatmap_md5s {
                write_string(&mut out, md5);
            }
        }
        out
    }
}

fn write_string(out: &mut Vec<u8>, text: &str) {
    out.push(0x0b);
    let mut len = text.len();
    while len >= 0x80 {
        out.push((len & 0x7f) as u8 | 0x80);
        len >>= 7;
    }
    out.push(len as u8);
    out.extend_from_slice(text.as_bytes());
}

/// The content of the file, or nothing if it does not exist yet.
pub fn read_bytes(path: &Path) -> io::Result<Vec<u8>> {
    match std::fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        result => result,
    }
}

#[derive(Debug)]
pub enum SaveError {
    /// Something else, such as osu!, changed the file since it was read.
    ChangedOnDisk,
    Io(io::Error),
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Replaces the file with `new`, keeping a copy of the old one in `backups`.
/// The file is swapped in one step, so a crash can't leave it half written.
pub fn save(path: &Path, expected: &[u8], new: &[u8], backups: &Path) -> Result<(), SaveError> {
    if read_bytes(path)? != expected {
        return Err(SaveError::ChangedOnDisk);
    }
    if !expected.is_empty() {
        back_up(expected, backups)?;
    }
    let temporary = path.with_extension("db.osu-toolbox");
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(new)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)?;
    Ok(())
}

fn back_up(content: &[u8], dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    std::fs::write(dir.join(format!("collection-{millis}.db")), content)?;

    let mut backups: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("collection-") && name.ends_with(".db")
        })
        .collect();
    backups.sort();
    for old in backups.iter().rev().skip(BACKUPS_KEPT) {
        // An old backup that stays behind does no harm.
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

/// Ways to combine collections into a new one. Order is kept and repeats are
/// dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combine {
    /// In any of them.
    Merge,
    /// In all of them.
    Common,
    /// In exactly one of them.
    Unique,
}

pub fn combine(how: Combine, sources: &[&Collection]) -> Vec<String> {
    let sets: Vec<HashSet<&String>> = sources
        .iter()
        .map(|c| c.beatmap_md5s.iter().collect())
        .collect();
    let mut seen = HashSet::new();
    sources
        .iter()
        .flat_map(|c| &c.beatmap_md5s)
        .filter(|md5| seen.insert(*md5))
        .filter(|md5| {
            let found = sets.iter().filter(|set| set.contains(md5)).count();
            match how {
                Combine::Merge => true,
                Combine::Common => found == sets.len(),
                Combine::Unique => found == 1,
            }
        })
        .cloned()
        .collect()
}

/// Takes these beatmaps out of each of the collections.
pub fn remove_beatmaps<'a>(
    collections: impl IntoIterator<Item = &'a mut Collection>,
    md5s: &HashSet<String>,
) {
    for collection in collections {
        collection.beatmap_md5s.retain(|md5| !md5s.contains(md5));
    }
}

/// Adds the beatmaps of the collections at `sources` to the one at `target`,
/// which keeps its own first, and removes them. `sources` can't hold `target`.
/// Returns where the target ends up.
pub fn merge_into(collections: &mut Vec<Collection>, sources: &[usize], target: usize) -> usize {
    let mut merged = vec![&collections[target]];
    merged.extend(sources.iter().map(|ix| &collections[*ix]));
    collections[target].beatmap_md5s = combine(Combine::Merge, &merged);

    let mut ix = 0;
    collections.retain(|_| {
        let keep = !sources.contains(&ix);
        ix += 1;
        keep
    });
    target - sources.iter().filter(|source| **source < target).count()
}

/// `name`, or `name (2)` and so on if it is taken.
pub fn free_name(name: &str, collections: &[Collection]) -> String {
    let taken = |name: &str| collections.iter().any(|c| c.name == name);
    if !taken(name) {
        return name.to_owned();
    }
    (2..)
        .map(|n| format!("{name} ({n})"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collection(name: &str, md5s: &[&str]) -> Collection {
        Collection {
            name: name.into(),
            beatmap_md5s: md5s.iter().map(|s| (*s).into()).collect(),
        }
    }

    fn sample() -> Database {
        Database {
            version: 20240101,
            collections: vec![
                // Over 127 bytes, so the length takes two bytes, and not ASCII.
                collection(&"◕ᴗ◕✿ ".repeat(20), &["aaaa", "bbbb"]),
                collection("", &[]),
            ],
        }
    }

    #[test]
    fn merging_into_one_keeps_its_order_and_removes_the_others() {
        let mut collections = vec![
            collection("A", &["aa", "bb"]),
            collection("B", &["bb", "cc"]),
            collection("C", &["dd", "aa"]),
            collection("D", &["ee"]),
        ];
        let target = merge_into(&mut collections, &[0, 2], 1);
        assert_eq!(target, 0);
        let expected = [
            collection("B", &["bb", "cc", "aa", "dd"]),
            collection("D", &["ee"]),
        ];
        assert_eq!(collections, expected);
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        assert_eq!(Database::parse(&sample().encode()).unwrap(), sample());
    }

    #[test]
    #[ignore = "needs osu! installed"]
    fn the_real_file_is_rewritten_byte_for_byte() {
        let dir = crate::osu::install::find().expect("osu! installed");
        let bytes = read_bytes(&dir.join("collection.db")).unwrap();
        assert!(!bytes.is_empty());
        assert!(Database::parse(&bytes).unwrap().encode() == bytes);
    }

    #[test]
    fn rejects_file_truncated_at_any_point() {
        let data = sample().encode();
        for len in 1..data.len() {
            assert!(
                Database::parse(&data[..len]).is_err(),
                "accepted {len} bytes"
            );
        }
    }

    #[test]
    fn save_backs_up_and_refuses_outside_changes() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-db-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, backups) = (dir.join("collection.db"), dir.join("backups"));

        // No file yet: nothing to back up.
        save(&path, b"", b"one", &backups).unwrap();
        assert!(!backups.exists());
        save(&path, b"one", b"two", &backups).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let copies: Vec<_> = std::fs::read_dir(&backups).unwrap().collect();
        assert_eq!(copies.len(), 1);
        assert_eq!(
            std::fs::read(copies[0].as_ref().unwrap().path()).unwrap(),
            b"one"
        );

        std::fs::write(&path, b"changed by osu!").unwrap();
        let error = save(&path, b"two", b"three", &backups).unwrap_err();
        assert!(matches!(error, SaveError::ChangedOnDisk));
        assert_eq!(std::fs::read(&path).unwrap(), b"changed by osu!");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn combines_collections() {
        let (a, b, c) = (
            collection("a", &["1", "2", "2", "3"]),
            collection("b", &["3", "2", "4"]),
            collection("c", &["2", "5"]),
        );
        let all = [&a, &b, &c];
        assert_eq!(combine(Combine::Merge, &all), ["1", "2", "3", "4", "5"]);
        assert_eq!(combine(Combine::Common, &all), ["2"]);
        assert_eq!(combine(Combine::Unique, &all), ["1", "4", "5"]);
    }

    #[test]
    fn free_names_never_repeat() {
        let taken = [collection("a", &[]), collection("a (2)", &[])];
        assert_eq!(free_name("a", &taken), "a (3)");
        assert_eq!(free_name("b", &taken), "b");
    }
}
