//! Which beatmap osu! stable has open in song select, read from its memory.
//!
//! It only reads: nothing is written to the game or loaded into it. Where
//! things are comes from Piotrekol's ProcessMemoryDataFinder and from tosu.

use std::io;
use std::thread::sleep;
use std::time::Duration;

use crate::{read_ptr, read_string, read_u32, scan_patterns_below, MemSource, Pattern};

/// The beatmap highlighted in song select.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    pub md5: String,
    pub folder: String,
    pub file: String,
}

/// What osu! is showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Elsewhere,
    /// Song select, with the beatmap once it has settled.
    SongSelect(Option<Picked>),
}

/// Editor, solo, multiplayer room and multiplayer song select.
const SONG_SELECTS: [u32; 4] = [4, 5, 12, 13];
const LAST_SCREEN: u32 = 30;

/// Code that uses the current beatmap. Its address is 12 bytes before.
const BEATMAP_CODE: &str = "F8 01 74 04 83 65";
const BEATMAP_ADDRESS_BEFORE: u64 = 12;
/// Code that compares the current screen. Its address is 4 bytes before.
const SCREEN_CODE: &str = "48 83 F8 04 73 1E";
const SCREEN_ADDRESS_BEFORE: u64 = 4;
/// How many matches of each code to try: a pattern can match more than once.
const MOST_MATCHES: usize = 24;
/// osu! is a 32-bit program, so all of its code is below 4 GB.
const ADDRESS_LIMIT: u64 = 1 << 32;

// Inside a beatmap.
const MD5: u64 = 0x6C;
const FOLDER: u64 = 0x78;
const FILE: u64 = 0x90;

/// Looks in a row without a beatmap before asking to search again.
const MOST_BLANKS: u32 = 20;
/// Between the two reads that have to agree.
const SETTLE: Duration = Duration::from_millis(40);

/// Follows song select in an osu! process whose addresses were found.
pub struct SongSelect<M: MemSource> {
    memory: M,
    /// Where the pointer to the current beatmap is kept.
    beatmap: u64,
    /// Where the current screen number is kept.
    screen: u64,
    /// Looks at song select in a row that found no beatmap.
    blanks: u32,
    /// The last beatmap seen, to notice when it changes.
    last: Option<Picked>,
}

impl<M: MemSource> SongSelect<M> {
    /// Searches osu!'s code for the addresses. Slow, so once per launch.
    /// None if they are not there, for example while osu! is still starting.
    pub fn find(memory: M) -> Option<Self> {
        let (beatmap, screen) = find_addresses(&memory).ok()?;
        Some(Self {
            memory,
            beatmap,
            screen,
            blanks: 0,
            last: None,
        })
    }

    /// What osu! shows now. None when the addresses no longer make sense
    /// (osu! closed, or what was found was not the right place): find them again.
    pub fn screen(&mut self) -> Option<Screen> {
        self.screen_after_pause(|| sleep(SETTLE))
    }

    fn screen_after_pause(&mut self, pause: impl FnOnce()) -> Option<Screen> {
        let screen = read_u32(&self.memory, self.screen).ok()?;
        if !SONG_SELECTS.contains(&screen) {
            self.blanks = 0;
            return Some(Screen::Elsewhere);
        }
        let picked = self.settled_beatmap(pause);
        if picked.is_some() {
            self.blanks = 0;
            self.last.clone_from(&picked);
        } else {
            self.blanks += 1;
            if self.blanks >= MOST_BLANKS {
                self.blanks = 0;
                return None;
            }
        }
        Some(Screen::SongSelect(picked))
    }

    /// A new beatmap has to be there twice, because osu! may be moving
    /// things around during a read.
    fn settled_beatmap(&self, pause: impl FnOnce()) -> Option<Picked> {
        let picked = picked(&self.memory, self.beatmap)?;
        if self.last.as_ref() == Some(&picked) {
            return Some(picked);
        }
        pause();
        (self::picked(&self.memory, self.beatmap).as_ref() == Some(&picked)).then_some(picked)
    }
}

fn find_addresses(memory: &impl MemSource) -> io::Result<(u64, u64)> {
    let beatmap_code = Pattern::parse(BEATMAP_CODE)?;
    let screen_code = Pattern::parse(SCREEN_CODE)?;
    let searches = [(&beatmap_code, MOST_MATCHES), (&screen_code, MOST_MATCHES)];
    let [beatmap_matches, screen_matches]: [io::Result<Vec<u64>>; 2] =
        scan_patterns_below(memory, &searches, ADDRESS_LIMIT)?
            .try_into()
            .expect("one result per pattern");

    let beatmap = first_valid(beatmap_matches?, |code| {
        let address = address_written_before(memory, code, BEATMAP_ADDRESS_BEFORE)?;
        read_u32(memory, address).ok().map(|_| address)
    });
    let screen = first_valid(screen_matches?, |code| {
        let address = address_written_before(memory, code, SCREEN_ADDRESS_BEFORE)?;
        let screen = read_u32(memory, address).ok()?;
        (screen <= LAST_SCREEN).then_some(address)
    });
    match (beatmap, screen) {
        (Some(beatmap), Some(screen)) => Ok((beatmap, screen)),
        _ => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "song select code not found",
        )),
    }
}

fn first_valid(matches: Vec<u64>, address_of: impl Fn(u64) -> Option<u64>) -> Option<u64> {
    matches.into_iter().find_map(address_of)
}

/// The address written in the code, `before` bytes ahead of where it starts.
fn address_written_before(memory: &impl MemSource, code: u64, before: u64) -> Option<u64> {
    read_ptr(memory, code.checked_sub(before)?).ok()
}

fn picked(memory: &impl MemSource, address: u64) -> Option<Picked> {
    let beatmap = read_ptr(memory, address).ok().filter(|map| *map != 0)?;
    let field = |offset| read_string(memory, beatmap + offset).ok();
    let picked = Picked {
        md5: field(MD5)?,
        folder: field(FOLDER)?.trim().to_owned(),
        file: field(FILE)?,
    };
    // osu! keeps running meanwhile: if it moved on, this may be a mix of two.
    let same = read_ptr(memory, address).ok() == Some(beatmap);
    (same && picked.is_valid()).then_some(picked)
}

impl Picked {
    /// Whether it can only lead to a beatmap inside the Songs folder.
    /// Empty texts are never valid.
    fn is_valid(&self) -> bool {
        // Windows paths, whatever the system this runs on: `C:\x` and `..\x`
        // must not pass as plain names on Linux.
        let inside = |path: &str| {
            !path.contains(':')
                && path
                    .split(['/', '\\'])
                    .all(|part| !part.is_empty() && part != "." && part != "..")
        };
        inside(&self.folder)
            && inside(&self.file)
            && !self.file.contains(['/', '\\'])
            && self.file.to_lowercase().ends_with(".osu")
            && self.md5.len() == 32
            && self.md5.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io;
    use std::rc::Rc;

    use super::*;
    use crate::fake::FakeMemory;
    use crate::Region;

    /// A fake that stays editable while a `SongSelect` owns a handle to it.
    #[derive(Clone)]
    struct Shared(Rc<RefCell<FakeMemory>>);

    impl MemSource for Shared {
        fn read(&self, addr: u64, buf: &mut [u8]) -> io::Result<()> {
            self.0.borrow().read(addr, buf)
        }

        fn regions(&self) -> io::Result<Vec<Region>> {
            self.0.borrow().regions()
        }
    }

    const BASE: u64 = 0x10_0000;
    const SIZE: usize = 0x2_0000;
    const SCREEN: u64 = BASE + 0x100;
    const BEATMAP: u64 = BASE + 0x104;
    const MAP: u64 = BASE + 0x200;
    /// Right where two scan chunks meet.
    const CODE: u64 = BASE + 0x1_0000 - 3;
    const HASH: &str = "da8aae79c8f3306b5d65ec951874a7fb";

    fn code_bytes(code: &str) -> Vec<u8> {
        code.split_whitespace()
            .map(|byte| u8::from_str_radix(byte, 16).unwrap())
            .collect()
    }

    impl Shared {
        fn new() -> Self {
            let fake = Self(Rc::new(RefCell::new(FakeMemory::default())));
            fake.0.borrow_mut().add_region(Region {
                start: BASE,
                end: BASE + SIZE as u64,
                readable: true,
                executable: true,
                name: None,
            });
            fake.put(BASE, &vec![0; SIZE]);
            fake.put(CODE, &code_bytes(BEATMAP_CODE));
            fake.put_u32(CODE - 12, BEATMAP as u32);
            fake.put(CODE + 0x1000, &code_bytes(SCREEN_CODE));
            fake.put_u32(CODE + 0x1000 - 4, SCREEN as u32);
            fake.put_u32(SCREEN, 5);
            fake.put_u32(BEATMAP, MAP as u32);
            fake.put_text(MAP + MD5, 0x1000, HASH);
            fake.put_text(MAP + FOLDER, 0x2000, "1 Artist - Título ");
            fake.put_text(MAP + FILE, 0x3000, "Artist - Título (me) [夜].osu");
            fake
        }

        fn put(&self, address: u64, bytes: &[u8]) {
            self.0.borrow_mut().write(address, bytes);
        }

        fn put_u32(&self, address: u64, value: u32) {
            self.put(address, &value.to_le_bytes());
        }

        fn put_text(&self, pointer: u64, at: u64, text: &str) {
            let units: Vec<u16> = text.encode_utf16().collect();
            self.put_u32(pointer, (BASE + at) as u32);
            self.put_u32(BASE + at + 4, units.len() as u32);
            let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
            self.put(BASE + at + 8, &bytes);
        }

        fn song_select(&self) -> SongSelect<Shared> {
            SongSelect::find(self.clone()).expect("addresses found")
        }

        fn screen(&self) -> Option<Screen> {
            self.song_select().screen_after_pause(|| {})
        }
    }

    #[test]
    fn finds_the_beatmap_in_song_select() {
        let expected = Picked {
            md5: HASH.into(),
            folder: "1 Artist - Título".into(),
            file: "Artist - Título (me) [夜].osu".into(),
        };
        assert_eq!(
            Shared::new().screen(),
            Some(Screen::SongSelect(Some(expected)))
        );
    }

    #[test]
    fn looks_only_in_song_select() {
        let fake = Shared::new();
        for (screen, selecting) in [
            (0, false),
            (2, false),
            (7, false),
            (4, true),
            (12, true),
            (13, true),
        ] {
            fake.put_u32(SCREEN, screen);
            let live = fake.screen().unwrap();
            assert_eq!(live != Screen::Elsewhere, selecting, "screen {screen}");
        }
    }

    #[test]
    fn code_that_leads_nowhere_is_skipped() {
        let fake = Shared::new();
        // Matches that come first in memory but point at nothing useful.
        fake.put(BASE + 0x8000, &code_bytes(BEATMAP_CODE));
        fake.put_u32(BASE + 0x8000 - 12, 7);
        fake.put(BASE + 0x9000, &code_bytes(SCREEN_CODE));
        fake.put_u32(BASE + 0x9000 - 4, MAP as u32 + MD5 as u32);
        let select = fake.song_select();
        assert_eq!((select.beatmap, select.screen), (BEATMAP, SCREEN));

        fake.put(CODE, &[0; 6]);
        assert!(SongSelect::find(fake.clone()).is_none());
    }

    #[test]
    fn strange_data_is_never_a_beatmap() {
        let nothing = Some(Screen::SongSelect(None));
        let fake = Shared::new();
        fake.put_u32(BEATMAP, 0);
        assert_eq!(fake.screen(), nothing);

        let fake = Shared::new();
        fake.put_u32(BASE + 0x3000 + 4, u32::MAX);
        assert_eq!(fake.screen(), nothing);

        for (field, text) in [
            (FOLDER, ".."),
            (FOLDER, r"C:\Windows"),
            (FOLDER, r"\\server\share"),
            (FOLDER, " "),
            (FOLDER, ""),
            (FILE, r"..\other.osu"),
            (FILE, "song.mp3"),
            (FILE, ""),
            (MD5, "not a hash"),
            (MD5, ""),
        ] {
            let fake = Shared::new();
            fake.put_text(MAP + field, 0x4000, text);
            assert_eq!(fake.screen(), nothing, "accepted {text:?}");
        }
    }

    #[test]
    fn a_new_beatmap_has_to_be_there_twice() {
        let fake = Shared::new();
        let mut select = fake.song_select();
        // osu! moves on between the two reads.
        let next = HASH.replace('d', "e");
        let screen = select.screen_after_pause(|| fake.put_text(MAP + MD5, 0x1000, &next));
        assert_eq!(screen, Some(Screen::SongSelect(None)));
        let screen = select.screen_after_pause(|| {});
        assert!(matches!(screen, Some(Screen::SongSelect(Some(p))) if p.md5 == next));
        // Once known, there is no need to wait again.
        let screen = select.screen_after_pause(|| panic!("waited"));
        assert!(matches!(screen, Some(Screen::SongSelect(Some(_)))));
    }

    #[test]
    fn asks_to_search_again_if_there_is_never_a_beatmap() {
        let fake = Shared::new();
        let mut select = fake.song_select();
        fake.put_u32(BEATMAP, 0);
        for _ in 1..MOST_BLANKS {
            assert_eq!(
                select.screen_after_pause(|| {}),
                Some(Screen::SongSelect(None))
            );
        }
        assert_eq!(select.screen_after_pause(|| {}), None);
    }

    #[test]
    fn asks_to_search_again_when_memory_cannot_be_read() {
        let fake = Shared::new();
        let mut select = fake.song_select();
        // An address that was never written stands for a closed process.
        select.screen = 0x7000_0000;
        assert_eq!(select.screen_after_pause(|| {}), None);
    }

    #[test]
    fn leaving_song_select_forgets_the_blanks() {
        let fake = Shared::new();
        let mut select = fake.song_select();
        fake.put_u32(BEATMAP, 0);
        for _ in 1..MOST_BLANKS {
            select.screen_after_pause(|| {});
        }
        fake.put_u32(SCREEN, 0);
        assert_eq!(select.screen_after_pause(|| {}), Some(Screen::Elsewhere));
        fake.put_u32(SCREEN, 5);
        assert_eq!(
            select.screen_after_pause(|| {}),
            Some(Screen::SongSelect(None))
        );
    }
}
