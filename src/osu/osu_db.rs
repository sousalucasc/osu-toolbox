//! Reader for `osu!.db`, the index of every installed beatmap. It never writes.

use std::io;
use std::path::Path;

use super::beatmap_file::has_tag;
use super::reader::{invalid, Reader};

/// Older versions of the file stored some fields differently.
const OLDEST_SUPPORTED: i32 = 20191106;

#[derive(Debug, Clone, Default)]
pub struct Beatmap {
    pub artist: String,
    pub title: String,
    pub creator: String,
    pub difficulty: String,
    pub md5: String,
    pub file: String,
    pub folder: String,
    pub ar: f32,
    pub cs: f32,
    pub hp: f32,
    pub od: f32,
    /// 0 osu!, 1 taiko, 2 catch, 3 mania.
    pub mode: u8,
    /// Star rating without mods, as calculated by osu!.
    pub stars: f32,
    pub bpm: f32,
    pub length_secs: u32,
    pub map_id: i32,
    pub set_id: i32,
    /// Whether osu! says it was played. It misses some that have scores.
    pub marked_played: bool,
    /// Whether this app created it, going by the tags.
    pub made_here: bool,
    /// Everything in lowercase, for the search.
    pub search: String,
}

pub fn read(path: &Path) -> io::Result<Vec<Beatmap>> {
    parse(&std::fs::read(path)?)
}

fn parse(bytes: &[u8]) -> io::Result<Vec<Beatmap>> {
    let mut r = Reader::new(bytes);
    if r.i32()? < OLDEST_SUPPORTED {
        return Err(invalid("the version is too old; open osu! to update it"));
    }
    r.take(4 + 1 + 8)?; // folders, account unlocked, unlock date
    r.string()?; // player
    let count = r.count()?;
    (0..count).map(|_| beatmap(&mut r)).collect()
}

fn beatmap(r: &mut Reader) -> io::Result<Beatmap> {
    let artist = r.string()?;
    let artist_unicode = r.string()?;
    let title = r.string()?;
    let title_unicode = r.string()?;
    let creator = r.string()?;
    let difficulty = r.string()?;
    r.string()?; // audio
    let md5 = r.string()?;
    let file = r.string()?;
    r.take(1 + 2 * 3 + 8)?; // status, object counts, modified
    let (ar, cs, hp, od) = (r.f32()?, r.f32()?, r.f32()?, r.f32()?);
    r.take(8)?; // slider velocity

    let mut stars_by_mode = [0.0; 4];
    for stars in &mut stars_by_mode {
        *stars = nomod_stars(r)?;
    }
    r.take(4)?; // drain time
    let length_ms = r.i32()?;
    r.take(4)?; // preview start
    let bpm = main_bpm(r, f64::from(length_ms))?;

    let map_id = r.i32()?;
    let set_id = r.i32()?;
    r.take(4 + 4 + 2 + 4)?; // thread, grades, local offset, stack leniency
    let mode = r.u8()?;
    r.string()?; // source
    let tags = r.string()?;
    r.take(2)?; // online offset
    r.string()?; // title font
    let marked_unplayed = r.u8()? != 0;
    r.take(8 + 1)?; // last played, osz2
    let folder = r.string()?;
    r.take(8 + 5 + 4 + 1)?; // last checked, visual options, modified, scroll

    let search = [
        &artist,
        &artist_unicode,
        &title,
        &title_unicode,
        &creator,
        &difficulty,
        &tags,
    ]
    .map(|s| s.to_lowercase())
    .join(" ");

    Ok(Beatmap {
        artist,
        title,
        creator,
        difficulty,
        md5,
        file,
        folder,
        ar,
        cs,
        hp,
        od,
        mode,
        stars: stars_by_mode.get(usize::from(mode)).copied().unwrap_or(0.0),
        bpm,
        length_secs: u32::try_from(length_ms).unwrap_or(0) / 1000,
        map_id,
        set_id,
        marked_played: !marked_unplayed,
        made_here: has_tag(&tags),
        search,
    })
}

/// Reads the (mods, stars) pairs of a mode and returns the one without mods.
fn nomod_stars(r: &mut Reader) -> io::Result<f32> {
    let mut nomod = 0.0;
    for _ in 0..r.count()? {
        r.take(1)?; // i32 marker
        let mods = r.i32()?;
        // Stars were f64 (0x0d) until 2025, then became f32 (0x0c).
        let stars = match r.u8()? {
            0x0c => r.f32()?,
            0x0d => r.f64()? as f32,
            _ => return Err(invalid("unknown star rating format")),
        };
        if mods == 0 {
            nomod = stars;
        }
    }
    Ok(nomod)
}

/// The BPM that lasts longest in the beatmap, as osu! shows it.
fn main_bpm(r: &mut Reader, length_ms: f64) -> io::Result<f32> {
    let mut points: Vec<(f64, f64)> = Vec::new(); // (start, ms per beat)
    for _ in 0..r.count()? {
        let beat_ms = r.f64()?;
        let offset = r.f64()?;
        let sets_bpm = r.u8()? != 0;
        if sets_bpm && beat_ms > 0.0 {
            points.push((offset, beat_ms));
        }
    }
    let mut totals: Vec<(f64, f64)> = Vec::new(); // (ms per beat, duration)
    for (ix, &(start, beat_ms)) in points.iter().enumerate() {
        let end = points.get(ix + 1).map_or(length_ms, |next| next.0);
        let duration = (end - start).max(0.0);
        match totals.iter_mut().find(|t| (t.0 - beat_ms).abs() < 0.001) {
            Some(total) => total.1 += duration,
            None => totals.push((beat_ms, duration)),
        }
    }
    let longest = totals
        .iter()
        .copied()
        .reduce(|a, b| if b.1 > a.1 { b } else { a });
    Ok(longest.map_or(0.0, |(beat_ms, _)| (60_000.0 / beat_ms) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(list: &[(f64, f64, u8)]) -> Vec<u8> {
        let mut out = (list.len() as i32).to_le_bytes().to_vec();
        for (beat, offset, sets_bpm) in list {
            out.extend(beat.to_le_bytes());
            out.extend(offset.to_le_bytes());
            out.push(*sets_bpm);
        }
        out
    }

    #[test]
    fn main_bpm_is_the_one_that_lasts_longest() {
        // 200 BPM for 10 s, 100 BPM for 50 s; inherited points don't count.
        let data = points(&[(300.0, 0.0, 1), (-50.0, 5_000.0, 0), (600.0, 10_000.0, 1)]);
        let bpm = main_bpm(&mut Reader::new(&data), 60_000.0).unwrap();
        assert_eq!(bpm.round(), 100.0);
    }

    #[test]
    fn reads_stars_in_both_formats() {
        let mut data = 2i32.to_le_bytes().to_vec();
        data.push(0x08);
        data.extend(64i32.to_le_bytes());
        data.push(0x0d);
        data.extend(7.5f64.to_le_bytes());
        data.push(0x08);
        data.extend(0i32.to_le_bytes());
        data.push(0x0c);
        data.extend(5.25f32.to_le_bytes());
        assert_eq!(nomod_stars(&mut Reader::new(&data)).unwrap(), 5.25);
    }

    fn string(out: &mut Vec<u8>, text: &str) {
        out.extend([0x0b, text.len() as u8]);
        out.extend(text.as_bytes());
    }

    /// An `osu!.db` with one beatmap for each of the `tags`, unplayed and played
    /// in turn.
    fn database(tags: &[&str]) -> Vec<u8> {
        let mut out = OLDEST_SUPPORTED.to_le_bytes().to_vec();
        out.extend([0; 4 + 1 + 8]);
        string(&mut out, "player");
        out.extend((tags.len() as i32).to_le_bytes());
        for (tags, unplayed) in tags.iter().zip([1, 0].into_iter().cycle()) {
            for text in ["a", "a", "t", "t", "c", "Hard", "a.ogg", "md5", "a.osu"] {
                string(&mut out, text);
            }
            // Up to the BPM points: no stars and none of those.
            out.extend([0; 1 + 2 * 3 + 8 + 4 * 4 + 8 + 4 * 4 + 4 + 4 + 4 + 4]);
            out.extend([0; 4 + 4 + 4 + 4 + 2 + 4 + 1]);
            string(&mut out, "source");
            string(&mut out, tags);
            out.extend([0; 2]);
            string(&mut out, "font");
            out.push(unplayed);
            out.extend([0; 8 + 1]);
            string(&mut out, "folder");
            out.extend([0; 8 + 5 + 4 + 1]);
        }
        out
    }

    #[test]
    fn knows_what_this_app_made_by_its_tag() {
        let tags = ["stream osu-toolbox", "osu-toolbox-fan", ""];
        let maps = parse(&database(&tags)).unwrap();
        let made = maps.iter().map(|m| m.made_here).collect::<Vec<_>>();
        assert_eq!(made, [true, false, false]);
    }

    #[test]
    fn knows_what_osu_marked_as_played() {
        let maps = parse(&database(&["", ""])).unwrap();
        let played = maps.iter().map(|m| m.marked_played).collect::<Vec<_>>();
        assert_eq!(played, [false, true]);
    }

    /// Checks the real install: `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs osu! installed"]
    fn reads_the_real_database() {
        let dir = crate::osu::install::find().expect("osu! installed");
        let maps = read(&dir.join("osu!.db")).unwrap();
        assert!(!maps.is_empty());
        let songs = crate::osu::install::songs_dir(&dir);
        let on_disk = maps
            .iter()
            .filter(|m| songs.join(m.folder.trim()).join(&m.file).is_file())
            .count();
        println!("{} beatmaps, {} on disk", maps.len(), on_disk);
        for m in maps.iter().step_by(maps.len() / 8 + 1) {
            println!(
                "{} - {} [{}] {:.2}* AR{} OD{} CS{} HP{} {:.0}bpm {}s mode {} id {}/{}",
                m.artist,
                m.title,
                m.difficulty,
                m.stars,
                m.ar,
                m.od,
                m.cs,
                m.hp,
                m.bpm,
                m.length_secs,
                m.mode,
                m.set_id,
                m.map_id
            );
        }
        assert!(on_disk * 10 >= maps.len() * 9, "paths don't match the disk");
    }
}
