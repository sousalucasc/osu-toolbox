//! Checks downloaded `.osz` files.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use md5::{Digest, Md5};

/// Longest upload header to look for at the start of a file.
const HEADER_LIMIT: usize = 1024;

/// Copies a download to `path`. BBD's server stores many files with the HTML
/// form header they were uploaded with; it is removed so the result is a
/// clean `.osz`. `progress` gets the bytes copied and says whether to go on.
pub fn save(
    mut from: impl Read,
    path: &Path,
    mut progress: impl FnMut(u64) -> bool,
) -> io::Result<()> {
    let mut file = File::create(path)?;
    let mut start = vec![0; HEADER_LIMIT];
    let mut filled = 0;
    while filled < start.len() {
        match from.read(&mut start[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    start.truncate(filled);

    let boundary = form_boundary(&start).map(<[u8]>::to_vec);
    let content = match &boundary {
        Some(_) => find(&start, b"\r\n\r\n").map_or(0, |at| at + 4),
        None => 0,
    };
    file.write_all(&start[content..])?;

    let mut copied = filled as u64;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        if !progress(copied) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        match from.read(&mut buffer)? {
            0 => break,
            n => {
                file.write_all(&buffer[..n])?;
                copied += n as u64;
            }
        }
    }
    drop(file);
    match boundary {
        Some(boundary) => cut_form_end(path, &boundary),
        None => Ok(()),
    }
}

/// The first line of an upload, such as `------WebKitFormBoundaryX`.
fn form_boundary(start: &[u8]) -> Option<&[u8]> {
    let line = &start[..find(start, b"\r\n")?];
    (line.starts_with(b"--") && find(start, b"\r\nContent-Disposition: form-data").is_some())
        .then_some(line)
}

fn cut_form_end(path: &Path, boundary: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let len = file.metadata()?.len();
    let tail_len = len.min(boundary.len() as u64 + 16);
    file.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail)?;
    let end = [b"\r\n", boundary].concat();
    if let Some(at) = find(&tail, &end) {
        file.set_len(len - tail_len + at as u64)?;
    }
    Ok(())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The MD5 of each beatmap in the archive. Fails if it is damaged or has none.
pub fn beatmap_md5s(path: &Path) -> io::Result<Vec<String>> {
    let mut archive = zip::ZipArchive::new(File::open(path)?).map_err(io::Error::other)?;
    let mut md5s = Vec::new();
    for ix in 0..archive.len() {
        let mut entry = archive.by_index(ix).map_err(io::Error::other)?;
        let is_beatmap = entry
            .name()
            .is_ok_and(|name| name.to_lowercase().ends_with(".osu"));
        if is_beatmap {
            let mut content = Vec::new();
            entry.read_to_end(&mut content)?;
            let hash = Md5::digest(&content);
            md5s.push(hash.iter().map(|b| format!("{b:02x}")).collect());
        }
    }
    if md5s.is_empty() {
        return Err(io::Error::other("the file has no beatmaps"));
    }
    Ok(md5s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn osz() -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for (name, content) in [("a.osu", "hello"), ("audio.mp3", "x"), ("B.OSU", "world")] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn removes_the_upload_form_and_reads_md5s() {
        let clean = osz();
        let wrapped = [
            b"--------------------------606737fd14846d6b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"1.osz\"\r\nContent-Type: application/octet-stream\r\n\r\n",
            &clean[..],
            b"\r\n--------------------------606737fd14846d6b--\r\n",
        ]
        .concat();
        let path = std::env::temp_dir().join(format!("osu-toolbox-{}.osz", std::process::id()));
        for download in [&clean, &wrapped] {
            save(&download[..], &path, |_| true).unwrap();
            assert!(std::fs::read(&path).unwrap() == clean);
            assert_eq!(
                beatmap_md5s(&path).unwrap(),
                [
                    "5d41402abc4b2a76b9719d911017c592",
                    "7d793037a0760186574b0282f2f435e7"
                ]
            );
        }

        // Half a file, or an error page, is never accepted.
        save(&clean[..clean.len() / 2], &path, |_| true).unwrap();
        assert!(beatmap_md5s(&path).is_err());
        save(&b"<!doctype html>"[..], &path, |_| true).unwrap();
        assert!(beatmap_md5s(&path).is_err());

        let cancelled = save(&clean[..], &path, |_| false).unwrap_err();
        assert_eq!(cancelled.kind(), io::ErrorKind::Interrupted);
        std::fs::remove_file(&path).unwrap();
    }
}
