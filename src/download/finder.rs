//! Finds which sets have the beatmaps missing from the collections, the way
//! Batch Beatmap Downloader does: by looking them up in its server's index.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::server::{self, BBD_INDEX_URL};

/// The index is large, so it is only downloaded once a day.
const INDEX_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub running: bool,
    /// Whether a search has finished.
    pub done: bool,
    pub error: Option<String>,
    /// The set of each beatmap that is in the index.
    pub sets: HashMap<String, i32>,
    /// The ones that were looked up and are not in the index. A beatmap that
    /// joined a collection after the search is in neither.
    pub not_in_index: HashSet<String>,
}

#[derive(Clone)]
pub struct Finder {
    progress: Arc<Mutex<Progress>>,
    index: PathBuf,
}

impl Finder {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            progress: Arc::default(),
            index: data_dir.join("bbd-index.json"),
        }
    }

    pub fn progress(&self) -> Progress {
        self.edit(|p| p.clone())
    }

    pub fn is_running(&self) -> bool {
        self.edit(|p| p.running)
    }

    fn edit<R>(&self, f: impl FnOnce(&mut Progress) -> R) -> R {
        f(&mut self.progress.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Whether a search would not need the network.
    pub fn has_recent_index(&self) -> bool {
        std::fs::metadata(&self.index)
            .and_then(|m| m.modified())
            .is_ok_and(|time| time.elapsed().is_ok_and(|age| age < INDEX_MAX_AGE))
    }

    /// Looks up the beatmaps in the background.
    pub fn start(&self, md5s: HashSet<String>) {
        if self.edit(|p| std::mem::replace(&mut p.running, true)) {
            return;
        }
        let finder = self.clone();
        std::thread::spawn(move || {
            let result = finder.index().map(|index| pick(&index, &md5s));
            finder.edit(|p| {
                p.running = false;
                p.error = None;
                match result {
                    Ok(sets) => {
                        p.not_in_index = md5s
                            .into_iter()
                            .filter(|md5| !sets.contains_key(md5))
                            .collect();
                        p.sets = sets;
                        p.done = true;
                    }
                    Err(error) => p.error = Some(error),
                }
            });
        });
    }

    fn index(&self) -> Result<Vec<u8>, String> {
        if self.has_recent_index() {
            if let Ok(index) = std::fs::read(&self.index) {
                return Ok(index);
            }
        }
        let mut index = Vec::new();
        let downloaded = server::get(&server::agent(), BBD_INDEX_URL).is_ok_and(|mut r| {
            let body = r.body_mut().as_reader();
            body.take(200 << 20).read_to_end(&mut index).is_ok()
        });
        if !downloaded || !index.starts_with(b"{") || !index.trim_ascii_end().ends_with(b"}") {
            return Err("The BBD server did not answer. Try again in a while.".into());
        }
        if let Some(dir) = self.index.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Without the copy, the next search only takes longer.
        let _ = std::fs::write(&self.index, &index);
        Ok(index)
    }
}

/// The index is `{"<md5>":[<set>,<size>],...}` with hundreds of thousands of
/// entries. Scanning it is much faster than parsing it all.
fn pick(index: &[u8], wanted: &HashSet<String>) -> HashMap<String, i32> {
    // Splitting at the quotes gives the text around each MD5 and the MD5s in
    // turn; the text after one starts with its set.
    let parts: Vec<&[u8]> = index.split(|b| *b == b'"').collect();
    let mut found = HashMap::new();
    for [md5, after] in parts[1..].as_chunks::<2>().0 {
        let Ok(md5) = std::str::from_utf8(md5) else {
            continue;
        };
        if !wanted.contains(md5) {
            continue;
        }
        let digits: String = after
            .iter()
            .map(|b| char::from(*b))
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(set) = digits.parse() {
            found.insert(md5.to_owned(), set);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_only_wanted_beatmaps() {
        let index = br#"{"aa":[12,500],"bb":[34,1], "cc": [56,7]}"#;
        let wanted = ["aa", "cc", "zz"].map(String::from).into();
        assert_eq!(
            pick(index, &wanted),
            HashMap::from([("aa".into(), 12), ("cc".into(), 56)])
        );
        assert!(pick(b"{}", &wanted).is_empty());
    }
}
