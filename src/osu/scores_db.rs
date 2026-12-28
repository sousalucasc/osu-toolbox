//! Reader for `scores.db`, the local scores. It never writes.

use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::path::Path;

use super::reader::Reader;

/// Scores set with it carry one more number.
const TARGET_PRACTICE: i32 = 1 << 23;

/// How many local scores each difficulty has, by its MD5. No file means no
/// scores, which is normal on a new install.
pub fn read(path: &Path) -> io::Result<HashMap<String, u32>> {
    match std::fs::read(path) {
        Ok(bytes) => parse(&bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(HashMap::new()),
        Err(error) => Err(error),
    }
}

fn parse(bytes: &[u8]) -> io::Result<HashMap<String, u32>> {
    let mut r = Reader::new(bytes);
    r.take(4)?; // version
    let mut counts = HashMap::new();
    for _ in 0..r.count()? {
        let md5 = r.string()?;
        let scores = r.count()?;
        for _ in 0..scores {
            skip_score(&mut r)?;
        }
        // Never more than there are bytes in the file, so it fits.
        counts.insert(md5, u32::try_from(scores).unwrap_or(u32::MAX));
    }
    Ok(counts)
}

fn skip_score(r: &mut Reader) -> io::Result<()> {
    r.take(1 + 4)?; // mode, version
    for _ in ["beatmap", "player", "replay"] {
        r.skip_string()?;
    }
    r.take(6 * 2 + 4 + 2 + 1)?; // hits, score, combo, perfect
    let mods = r.i32()?;
    r.skip_string()?; // life graph
    r.take(8 + 4 + 8)?; // time, always -1, online id
    if mods & TARGET_PRACTICE != 0 {
        r.f64()?; // accuracy
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::collections::HashMap;

    use super::{read, TARGET_PRACTICE};

    fn string(out: &mut Vec<u8>, text: &str) {
        out.extend([0x0b, text.len() as u8]);
        out.extend(text.as_bytes());
    }

    fn score(out: &mut Vec<u8>, md5: &str, mods: i32) {
        out.push(0); // mode
        out.extend(20260101i32.to_le_bytes());
        for text in [md5, "player", "replay"] {
            string(out, text);
        }
        out.extend([0; 6 * 2 + 4 + 2 + 1]); // hits, score, combo, perfect
        out.extend(mods.to_le_bytes());
        out.push(0); // no life graph
        out.extend([0; 8]); // time
        out.extend((-1i32).to_le_bytes());
        out.extend([0; 8]); // online id
        if mods & TARGET_PRACTICE != 0 {
            out.extend(0.98f64.to_le_bytes());
        }
    }

    /// "aa" with two scores, the first with Target Practice, then "bb" with one.
    fn database() -> Vec<u8> {
        let mut out = 20260101i32.to_le_bytes().to_vec();
        out.extend(2i32.to_le_bytes());
        for (md5, mods) in [("aa", vec![TARGET_PRACTICE, 0]), ("bb", vec![0])] {
            string(&mut out, md5);
            out.extend((mods.len() as i32).to_le_bytes());
            for mods in mods {
                score(&mut out, md5, mods);
            }
        }
        out
    }

    fn read_bytes(bytes: &[u8]) -> std::io::Result<HashMap<String, u32>> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scores.db");
        std::fs::write(&path, bytes).unwrap();
        read(&path)
    }

    #[test]
    fn counts_the_scores_of_each_beatmap() {
        let expected = HashMap::from([("aa".to_owned(), 2), ("bb".to_owned(), 1)]);
        assert_eq!(read_bytes(&database()).unwrap(), expected);
    }

    #[test]
    fn no_file_means_no_scores() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(&dir.path().join("scores.db")).unwrap().is_empty());
    }

    #[test]
    fn a_cut_off_file_is_an_error() {
        let bytes = database();
        assert!(read_bytes(&bytes[..bytes.len() - 10]).is_err());
    }
}
