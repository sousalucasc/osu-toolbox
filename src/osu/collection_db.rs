//! Reader for osu! stable's `collection.db`. It never writes.
//!
//! Format: i32 version, i32 collection count and, for each one, its name,
//! i32 beatmap count and the MD5 of each beatmap.

use std::io::{self, ErrorKind};
use std::path::Path;

use super::reader::Reader;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub name: String,
    pub beatmap_md5s: Vec<String>,
}

/// Reads the collections. No file means the player has not created any yet.
pub fn read(path: &Path) -> io::Result<Vec<Collection>> {
    match std::fs::read(path) {
        Ok(bytes) => parse(&bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn parse(bytes: &[u8]) -> io::Result<Vec<Collection>> {
    let mut reader = Reader::new(bytes);
    let _version = reader.i32()?;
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
    Ok(collections)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn osu_string(s: &str) -> Vec<u8> {
        let mut out = vec![0x0b];
        let mut len = s.len();
        while len >= 0x80 {
            out.push((len as u8 & 0x7f) | 0x80);
            len >>= 7;
        }
        out.push(len as u8);
        out.extend_from_slice(s.as_bytes());
        out
    }

    fn sample(name: &str) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend(20240101i32.to_le_bytes());
        data.extend(2i32.to_le_bytes());
        data.extend(osu_string(name));
        data.extend(2i32.to_le_bytes());
        data.extend(osu_string("aaaa"));
        data.extend(osu_string("bbbb"));
        data.push(0x00);
        data.extend(0i32.to_le_bytes());
        data
    }

    #[test]
    fn parses_collections() {
        // Over 127 bytes, so the length takes two bytes, and not ASCII.
        let name = "◕ᴗ◕✿ ".repeat(20);
        let collections = parse(&sample(&name)).unwrap();
        assert_eq!(collections.len(), 2);
        assert_eq!(collections[0].name, name);
        assert_eq!(collections[0].beatmap_md5s, ["aaaa", "bbbb"]);
        assert_eq!(collections[1].name, "");
        assert!(collections[1].beatmap_md5s.is_empty());
    }

    #[test]
    fn rejects_file_truncated_at_any_point() {
        let data = sample("Farm");
        for len in 0..data.len() {
            assert!(parse(&data[..len]).is_err(), "accepted {len} bytes");
        }
    }

    #[test]
    fn missing_file_means_no_collections() {
        assert!(read(Path::new("does-not-exist.db")).unwrap().is_empty());
    }
}
