//! Which beatmap osu! stable has open in song select, read from its memory.
//!
//! It only reads: nothing is written to the game or loaded into it. Where
//! things are comes from Piotrekol's ProcessMemoryDataFinder and from tosu.

use std::io;
use std::thread::sleep;
use std::time::Duration;

use crate::signatures::{scan_osu_code, CURRENT_BEATMAP_CODE, MAX_MATCHES};
use crate::{read_ptr, read_string, read_u32, MemSource, Pattern};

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

/// The address of the beatmap pointer is written 12 bytes before the
/// current beatmap code.
const BEATMAP_ADDRESS_BEFORE: u64 = 12;
/// Code that compares the current screen. Its address is 4 bytes before.
pub(crate) const SCREEN_CODE: &str = "48 83 F8 04 73 1E";
const SCREEN_ADDRESS_BEFORE: u64 = 4;

// Inside a beatmap.
pub(crate) const MD5: u64 = 0x6C;
pub(crate) const FOLDER: u64 = 0x78;
pub(crate) const FILE: u64 = 0x90;

/// Looks in a row without a beatmap before asking to search again.
const MAX_BLANKS: u32 = 20;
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
    /// `NotFound` if they are not there, for example while osu! is still
    /// starting. Any other error is the memory itself refusing to be read
    /// (`PermissionDenied` when the system does not allow it).
    pub fn find(memory: M) -> io::Result<Self> {
        let (beatmap, screen) = find_addresses(&memory)?;
        Ok(Self {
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
            if self.blanks >= MAX_BLANKS {
                self.blanks = 0;
                return None;
            }
        }
        Some(Screen::SongSelect(picked))
    }

    /// A new beatmap has to be there twice, because osu! may be moving
    /// things around during a read.
    fn settled_beatmap(&self, pause: impl FnOnce()) -> Option<Picked> {
        let first_read = read_picked(&self.memory, self.beatmap)?;
        if self.last.as_ref() == Some(&first_read) {
            return Some(first_read);
        }
        pause();
        let second_read = read_picked(&self.memory, self.beatmap);
        (second_read.as_ref() == Some(&first_read)).then_some(first_read)
    }
}

fn find_addresses(memory: &impl MemSource) -> io::Result<(u64, u64)> {
    let beatmap_code = Pattern::parse(CURRENT_BEATMAP_CODE)?;
    let screen_code = Pattern::parse(SCREEN_CODE)?;
    let [beatmap_matches, screen_matches] = scan_osu_code(
        memory,
        [(&beatmap_code, MAX_MATCHES), (&screen_code, MAX_MATCHES)],
    )?;

    let beatmap = beatmap_matches?
        .into_iter()
        .find_map(|code| beatmap_pointer_address(memory, code));
    let screen = screen_matches?
        .into_iter()
        .find_map(|code| screen_number_address(memory, code));
    match (beatmap, screen) {
        (Some(beatmap), Some(screen)) => Ok((beatmap, screen)),
        _ => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "song select code not found",
        )),
    }
}

/// Where the code at `code` keeps the beatmap pointer, if that can be read.
fn beatmap_pointer_address(memory: &impl MemSource, code: u64) -> Option<u64> {
    let address = address_written_before(memory, code, BEATMAP_ADDRESS_BEFORE)?;
    if read_u32(memory, address).is_err() {
        return None;
    }
    Some(address)
}

/// Where the code at `code` keeps the screen number, if it holds a number
/// that is a screen.
fn screen_number_address(memory: &impl MemSource, code: u64) -> Option<u64> {
    let address = address_written_before(memory, code, SCREEN_ADDRESS_BEFORE)?;
    let screen = read_u32(memory, address).ok()?;
    if screen > LAST_SCREEN {
        return None;
    }
    Some(address)
}

/// The address written in the code, `before` bytes ahead of where it starts.
fn address_written_before(memory: &impl MemSource, code: u64, before: u64) -> Option<u64> {
    read_ptr(memory, code.checked_sub(before)?).ok()
}

fn read_picked(memory: &impl MemSource, address: u64) -> Option<Picked> {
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
    use crate::fake::{
        song_select_osu, BEATMAP_CODE_AT as CODE, BEATMAP_POINTER as BEATMAP, CODE_START as BASE,
        MAP_OBJECT as MAP, SCREEN_NUMBER as SCREEN,
    };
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

    const HASH: &str = "da8aae79c8f3306b5d65ec951874a7fb";
    const FOLDER_NAME: &str = "1 Artist - Título ";
    const FILE_NAME: &str = "Artist - Título (me) [夜].osu";

    fn code_bytes(code: &str) -> Vec<u8> {
        code.split_whitespace()
            .map(|byte| u8::from_str_radix(byte, 16).unwrap())
            .collect()
    }

    impl Shared {
        fn new() -> Self {
            let osu = song_select_osu(HASH, FOLDER_NAME, FILE_NAME);
            Self(Rc::new(RefCell::new(osu)))
        }

        fn put(&self, address: u64, bytes: &[u8]) {
            self.0.borrow_mut().write(address, bytes);
        }

        fn put_u32(&self, address: u64, value: u32) {
            self.put(address, &value.to_le_bytes());
        }

        /// A .NET string at `BASE + at`, pointed to from `pointer`.
        fn put_text(&self, pointer: u64, at: u64, text: &str) {
            self.0
                .borrow_mut()
                .write_dotnet_string(pointer, BASE + at, text);
        }

        fn song_select(&self) -> SongSelect<Shared> {
            SongSelect::find(self.clone()).expect("addresses found")
        }

        fn screen(&self) -> Option<Screen> {
            self.song_select().screen_after_pause(|| {})
        }
    }

    /// Code regions that can be listed but whose bytes the system refuses.
    struct Denied(FakeMemory);

    impl MemSource for Denied {
        fn read(&self, _addr: u64, _buf: &mut [u8]) -> io::Result<()> {
            Err(io::ErrorKind::PermissionDenied.into())
        }

        fn regions(&self) -> io::Result<Vec<Region>> {
            self.0.regions()
        }
    }

    #[test]
    fn finding_reports_memory_the_system_does_not_allow_reading() {
        let denied = Denied(song_select_osu(HASH, FOLDER_NAME, FILE_NAME));
        let error = SongSelect::find(denied).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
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
        fake.put(BASE + 0x8000, &code_bytes(CURRENT_BEATMAP_CODE));
        fake.put_u32(BASE + 0x8000 - 12, 7);
        fake.put(BASE + 0x9000, &code_bytes(SCREEN_CODE));
        fake.put_u32(BASE + 0x9000 - 4, MAP as u32 + MD5 as u32);
        let select = fake.song_select();
        assert_eq!((select.beatmap, select.screen), (BEATMAP, SCREEN));

        fake.put(CODE, &[0; 6]);
        assert_eq!(
            SongSelect::find(fake.clone())
                .err()
                .map(|error| error.kind()),
            Some(io::ErrorKind::NotFound)
        );
    }

    /// Replaces the text of one beatmap field.
    fn put_field(fake: &Shared, field: u64, text: &str) {
        fake.put_text(MAP + field, 0x4000, text);
    }

    /// Puts something odd in the fake osu!.
    type Spoil = fn(&Shared);

    #[test]
    fn strange_data_is_never_a_beatmap() {
        let nothing = Some(Screen::SongSelect(None));
        let strange: [(&str, Spoil); 12] = [
            ("a null beatmap pointer", |fake| fake.put_u32(BEATMAP, 0)),
            ("an endless file name", |fake| {
                fake.put_u32(BASE + 0x3000 + 4, u32::MAX)
            }),
            ("a folder that climbs out", |fake| {
                put_field(fake, FOLDER, "..")
            }),
            ("a drive path", |fake| {
                put_field(fake, FOLDER, r"C:\Windows")
            }),
            ("a network path", |fake| {
                put_field(fake, FOLDER, r"\\server\share")
            }),
            ("a blank folder", |fake| put_field(fake, FOLDER, " ")),
            ("an empty folder", |fake| put_field(fake, FOLDER, "")),
            ("a file that climbs out", |fake| {
                put_field(fake, FILE, r"..\other.osu")
            }),
            ("a file that is no beatmap", |fake| {
                put_field(fake, FILE, "song.mp3")
            }),
            ("an empty file", |fake| put_field(fake, FILE, "")),
            ("a hash that is no hash", |fake| {
                put_field(fake, MD5, "not a hash")
            }),
            ("an empty hash", |fake| put_field(fake, MD5, "")),
        ];
        for (what, spoil) in strange {
            let fake = Shared::new();
            spoil(&fake);
            assert_eq!(fake.screen(), nothing, "accepted {what}");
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
        for _ in 1..MAX_BLANKS {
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
        for _ in 1..MAX_BLANKS {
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
