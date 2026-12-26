//! Which beatmap osu! stable has open in song select, read from its memory.
//!
//! It only reads: nothing is written to the game or loaded into it. Where
//! things are comes from Piotrekol's ProcessMemoryDataFinder and from tosu.

use std::io;
use std::ops::Range;
use std::path::{Component, Path};
use std::time::Duration;

use super::install;

/// What osu! is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Live {
    Closed,
    /// Windows did not let the app read it.
    Blocked,
    /// Open, but still starting or a version that is not understood.
    Searching,
    /// On a screen other than song select.
    Elsewhere,
    SongSelect(Option<Picked>),
}

/// The beatmap highlighted in song select.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    pub md5: String,
    pub folder: String,
    pub file: String,
}

/// Editor, solo, multiplayer room and multiplayer song select.
const SONG_SELECTS: [u32; 4] = [4, 5, 12, 13];
const LAST_SCREEN: u32 = 30;

/// Code that uses the current beatmap. Its address is 12 bytes before.
const BEATMAP_CODE: [u8; 6] = [0xF8, 0x01, 0x74, 0x04, 0x83, 0x65];
/// Code that compares the current screen. Its address is 4 bytes before.
const SCREEN_CODE: [u8; 6] = [0x48, 0x83, 0xF8, 0x04, 0x73, 0x1E];

// Inside a beatmap.
const MD5: u64 = 0x6C;
const FOLDER: u64 = 0x78;
const FILE: u64 = 0x90;

const CHUNK: u64 = 1 << 20;
const LONGEST_TEXT: u32 = 512;

/// Looks in a row without a beatmap before searching for it again.
const MOST_BLANKS: u32 = 20;
/// Between the two reads that have to agree.
const SETTLE: Duration = Duration::from_millis(40);

trait Memory {
    /// Fills the whole buffer, or returns false.
    fn read(&self, address: u64, buffer: &mut [u8]) -> bool;
    /// Where there is code, in the 4 GB that osu! can use.
    fn code(&self) -> Vec<Range<u64>>;

    fn u32(&self, address: u64) -> Option<u32> {
        let mut bytes = [0; 4];
        self.read(address, &mut bytes)
            .then(|| u32::from_le_bytes(bytes))
    }

    /// The .NET text that the pointer at `address` leads to.
    fn text(&self, address: u64) -> Option<String> {
        let text = u64::from(self.u32(address)?);
        let length = self.u32(text + 4)?;
        if text == 0 || length == 0 || length > LONGEST_TEXT {
            return None;
        }
        let mut bytes = vec![0; length as usize * 2];
        if !self.read(text + 8, &mut bytes) {
            return None;
        }
        let units: Vec<u16> = bytes
            .as_chunks()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect();
        String::from_utf16(&units).ok()
    }
}

/// Addresses that stay the same while osu! is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Addresses {
    beatmap: u64,
    screen: u64,
}

fn locate(memory: &impl Memory) -> Option<Addresses> {
    let (mut beatmap, mut screen) = (None, None);
    let mut buffer = Vec::new();
    for region in memory.code() {
        for start in region.clone().step_by(CHUNK as usize) {
            // Chunks overlap, so nothing is lost between two of them.
            let end = (start + CHUNK + BEATMAP_CODE.len() as u64 - 1).min(region.end);
            buffer.resize((end - start) as usize, 0);
            if !memory.read(start, &mut buffer) {
                continue;
            }
            for (ix, code) in buffer.windows(BEATMAP_CODE.len()).enumerate() {
                let address = start + ix as u64;
                // The address written in the code, if it leads somewhere.
                let target = |before: u64| {
                    let target = u64::from(memory.u32(address.checked_sub(before)?)?);
                    Some((target, memory.u32(target)?))
                };
                if beatmap.is_none() && code == BEATMAP_CODE {
                    beatmap = target(12).map(|(target, _)| target);
                } else if screen.is_none() && code == SCREEN_CODE {
                    screen = target(4)
                        .filter(|(_, value)| *value <= LAST_SCREEN)
                        .map(|(target, _)| target);
                }
            }
            if let (Some(beatmap), Some(screen)) = (beatmap, screen) {
                return Some(Addresses { beatmap, screen });
            }
        }
    }
    None
}

/// None when osu! can no longer be read, most likely because it closed.
fn look(memory: &impl Memory, addresses: Addresses) -> Option<Live> {
    let screen = memory.u32(addresses.screen)?;
    Some(if SONG_SELECTS.contains(&screen) {
        Live::SongSelect(picked(memory, addresses.beatmap))
    } else {
        Live::Elsewhere
    })
}

fn picked(memory: &impl Memory, address: u64) -> Option<Picked> {
    let map = memory.u32(address).filter(|map| *map != 0)?;
    let field = |offset| memory.text(u64::from(map) + offset);
    let picked = Picked {
        md5: field(MD5)?,
        folder: field(FOLDER)?.trim().to_owned(),
        file: field(FILE)?,
    };
    // osu! keeps running meanwhile: if it moved on, this may be a mix of two.
    let same = memory.u32(address) == Some(map);
    (same && picked.is_valid()).then_some(picked)
}

impl Picked {
    /// Whether it can only lead to a beatmap inside the Songs folder.
    fn is_valid(&self) -> bool {
        let inside = |path: &str| {
            let mut parts = Path::new(path).components();
            !path.is_empty() && parts.all(|part| matches!(part, Component::Normal(_)))
        };
        inside(&self.folder)
            && inside(&self.file)
            && !self.file.contains(['/', '\\', ':'])
            && self.file.to_lowercase().ends_with(".osu")
            && self.md5.len() == 32
            && self.md5.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

/// Follows osu! as it opens, closes and changes beatmaps.
#[derive(Default)]
pub struct Watcher {
    attached: Option<(Process, Addresses)>,
    /// Searches in a row that found nothing.
    misses: u32,
    /// Looks at song select in a row that found no beatmap.
    blanks: u32,
    /// The last beatmap seen, to notice when it changes.
    last: Option<Picked>,
}

impl Watcher {
    /// Takes a moment while it looks for osu!, so not for the UI thread.
    pub fn poll(&mut self, osu_dir: &Path) -> Live {
        if let Some((process, addresses)) = self.attached.take() {
            if let Some(live) = self.check(&process, addresses, || std::thread::sleep(SETTLE)) {
                self.attached = Some((process, addresses));
                return live;
            }
        }
        let Some(id) = install::process(osu_dir) else {
            self.misses = 0;
            return Live::Closed;
        };
        let Ok(process) = Process::open(id) else {
            return Live::Blocked;
        };
        let Some(addresses) = locate(&process) else {
            self.misses += 1;
            return Live::Searching;
        };
        // The next look, right after this one, is the first to count.
        self.attached = Some((process, addresses));
        Live::Searching
    }

    /// Looks at an osu! already found. None if it has to be found again.
    fn check(
        &mut self,
        memory: &impl Memory,
        addresses: Addresses,
        pause: impl FnOnce(),
    ) -> Option<Live> {
        let live = look(memory, addresses)?;
        let Live::SongSelect(picked) = live else {
            self.blanks = 0;
            return Some(live);
        };
        // A new beatmap has to be there twice, because osu! may be moving
        // things around during a read.
        let picked = picked.filter(|picked| {
            self.last.as_ref() == Some(picked) || {
                pause();
                look(memory, addresses) == Some(Live::SongSelect(Some(picked.clone())))
            }
        });
        if picked.is_some() {
            (self.blanks, self.misses) = (0, 0);
            self.last.clone_from(&picked);
        } else {
            self.blanks += 1;
            if self.blanks >= MOST_BLANKS {
                // Maybe what was found is not the current beatmap at all.
                self.blanks = 0;
                self.misses += 1;
                return None;
            }
        }
        Some(Live::SongSelect(picked))
    }

    /// How long to wait before the next look.
    pub fn delay(&self) -> Duration {
        match &self.attached {
            Some(_) => Duration::from_millis(200),
            // Each search reads a lot, so it slows down if it never works.
            None => Duration::from_secs(2 << (self.misses / 5).min(2)),
        }
    }
}

/// A program open only for reading.
struct Process(std::os::windows::io::OwnedHandle);

impl Process {
    fn open(id: u32) -> io::Result<Self> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
        };
        // SAFETY: takes no pointers, and the handle is new and only ours.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, id);
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(OwnedHandle::from_raw_handle(handle)))
        }
    }

    fn handle(&self) -> windows_sys::Win32::Foundation::HANDLE {
        use std::os::windows::io::AsRawHandle;
        self.0.as_raw_handle()
    }
}

impl Memory for Process {
    fn read(&self, address: u64, buffer: &mut [u8]) -> bool {
        use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
        let mut read = 0;
        // SAFETY: Windows checks the address, and writes at most the length
        // of the buffer into it.
        let ok = unsafe {
            ReadProcessMemory(
                self.handle(),
                address as *const _,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut read,
            )
        };
        ok != 0 && read == buffer.len()
    }

    fn code(&self) -> Vec<Range<u64>> {
        use windows_sys::Win32::System::Memory::{
            VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE_READ,
            PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD,
        };
        const READABLE_CODE: u32 =
            PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
        let mut regions = Vec::new();
        let mut address = 0u64;
        while address < 1 << 32 {
            let mut info = MEMORY_BASIC_INFORMATION::default();
            let size = std::mem::size_of_val(&info);
            // SAFETY: `info` is valid and its size is right.
            let written =
                unsafe { VirtualQueryEx(self.handle(), address as *const _, &mut info, size) };
            if written == 0 || info.RegionSize == 0 {
                break;
            }
            let end = info.BaseAddress as u64 + info.RegionSize as u64;
            if info.State == MEM_COMMIT
                && info.Protect & READABLE_CODE != 0
                && info.Protect & PAGE_GUARD == 0
            {
                regions.push(address..end);
            }
            address = end;
        }
        regions
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A piece of memory that starts at `BASE`.
    struct Fake(RefCell<Vec<u8>>);

    const BASE: u64 = 0x10_0000;
    const SCREEN: u64 = BASE + 0x100;
    const BEATMAP: u64 = BASE + 0x104;
    const MAP: u64 = BASE + 0x200;
    /// Right where two chunks meet.
    const CODE: u64 = BASE + CHUNK - 3;
    const HASH: &str = "da8aae79c8f3306b5d65ec951874a7fb";

    impl Fake {
        fn new() -> Self {
            let fake = Self(RefCell::new(vec![0; 2 * CHUNK as usize]));
            fake.put(CODE, &BEATMAP_CODE);
            fake.put_u32(CODE - 12, BEATMAP as u32);
            fake.put(CODE + 0x1000, &SCREEN_CODE);
            fake.put_u32(CODE + 0x1000 - 4, SCREEN as u32);
            fake.put_u32(SCREEN, 5);
            fake.put_u32(BEATMAP, MAP as u32);
            fake.put_text(MAP + MD5, 0x1000, HASH);
            fake.put_text(MAP + FOLDER, 0x2000, "1 Artist - Título ");
            fake.put_text(MAP + FILE, 0x3000, "Artist - Título (me) [夜].osu");
            fake
        }

        fn put(&self, address: u64, bytes: &[u8]) {
            let at = (address - BASE) as usize;
            self.0.borrow_mut()[at..at + bytes.len()].copy_from_slice(bytes);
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

        fn look(&self) -> Option<Live> {
            look(self, locate(self)?)
        }
    }

    impl Memory for Fake {
        fn read(&self, address: u64, buffer: &mut [u8]) -> bool {
            let memory = self.0.borrow();
            let bytes = address
                .checked_sub(BASE)
                .and_then(|at| memory.get(at as usize..at as usize + buffer.len()));
            bytes.map(|bytes| buffer.copy_from_slice(bytes)).is_some()
        }

        fn code(&self) -> Vec<Range<u64>> {
            std::iter::once(BASE..BASE + self.0.borrow().len() as u64).collect()
        }
    }

    #[test]
    fn finds_the_beatmap_in_song_select() {
        let expected = Picked {
            md5: HASH.into(),
            folder: "1 Artist - Título".into(),
            file: "Artist - Título (me) [夜].osu".into(),
        };
        assert_eq!(Fake::new().look(), Some(Live::SongSelect(Some(expected))));
    }

    #[test]
    fn looks_only_in_song_select() {
        let fake = Fake::new();
        for (screen, selecting) in [
            (0, false),
            (2, false),
            (7, false),
            (4, true),
            (12, true),
            (13, true),
        ] {
            fake.put_u32(SCREEN, screen);
            let live = fake.look().unwrap();
            assert_eq!(live != Live::Elsewhere, selecting, "screen {screen}");
        }
    }

    #[test]
    fn code_that_leads_nowhere_is_skipped() {
        let fake = Fake::new();
        fake.put(BASE + 0x8000, &BEATMAP_CODE);
        fake.put_u32(BASE + 0x8000 - 12, 7);
        fake.put(BASE + 0x9000, &SCREEN_CODE);
        fake.put_u32(BASE + 0x9000 - 4, MAP as u32 + MD5 as u32);
        let addresses = locate(&fake).unwrap();
        assert_eq!((addresses.beatmap, addresses.screen), (BEATMAP, SCREEN));

        fake.put(CODE, &[0; 6]);
        assert_eq!(locate(&fake), None);
    }

    #[test]
    fn strange_data_is_never_a_beatmap() {
        let nothing = Some(Live::SongSelect(None));
        let fake = Fake::new();
        fake.put_u32(BEATMAP, 0);
        assert_eq!(fake.look(), nothing);

        let fake = Fake::new();
        fake.put_u32(BASE + 0x3000 + 4, u32::MAX);
        assert_eq!(fake.look(), nothing);

        for (field, text) in [
            (FOLDER, ".."),
            (FOLDER, r"C:\Windows"),
            (FOLDER, r"\\server\share"),
            (FOLDER, " "),
            (FILE, r"..\other.osu"),
            (FILE, "song.mp3"),
            (MD5, "not a hash"),
        ] {
            let fake = Fake::new();
            fake.put_text(MAP + field, 0x4000, text);
            assert_eq!(fake.look(), nothing, "accepted {text:?}");
        }
    }

    #[test]
    fn a_new_beatmap_has_to_be_there_twice() {
        let fake = Fake::new();
        let addresses = locate(&fake).unwrap();
        let mut watcher = Watcher::default();
        // osu! moves on between the two reads.
        let next = HASH.replace('d', "e");
        let live = watcher.check(&fake, addresses, || fake.put_text(MAP + MD5, 0x1000, &next));
        assert_eq!(live, Some(Live::SongSelect(None)));
        let live = watcher.check(&fake, addresses, || {});
        assert!(matches!(live, Some(Live::SongSelect(Some(p))) if p.md5 == next));
        // Once known, there is no need to wait again.
        let live = watcher.check(&fake, addresses, || panic!("waited"));
        assert!(matches!(live, Some(Live::SongSelect(Some(_)))));
    }

    #[test]
    fn searches_again_if_there_is_never_a_beatmap() {
        let fake = Fake::new();
        let addresses = locate(&fake).unwrap();
        fake.put_u32(BEATMAP, 0);
        let mut watcher = Watcher::default();
        for _ in 1..MOST_BLANKS {
            let live = watcher.check(&fake, addresses, || {});
            assert_eq!(live, Some(Live::SongSelect(None)));
        }
        assert_eq!(watcher.check(&fake, addresses, || {}), None);
        assert_eq!(watcher.misses, 1);
    }

    /// Follows a 32-bit program, like osu!, from open to closed.
    #[test]
    fn notices_a_program_without_a_beatmap() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-live-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(r"C:\Windows\SysWOW64\PING.EXE", dir.join("osu!.exe")).unwrap();
        let mut watcher = Watcher::default();
        let before = watcher.poll(&dir);
        let mut child = std::process::Command::new(dir.join("osu!.exe"))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let has_code = !Process::open(child.id()).unwrap().code().is_empty();
        let open = watcher.poll(&dir);
        child.kill().unwrap();
        child.wait().unwrap();
        let after = watcher.poll(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            (before, open, after),
            (Live::Closed, Live::Searching, Live::Closed)
        );
        assert!(has_code);
    }

    #[test]
    fn searches_slow_down_but_never_stop() {
        let mut watcher = Watcher::default();
        assert_eq!(watcher.delay(), Duration::from_secs(2));
        watcher.misses = 1000;
        assert_eq!(watcher.delay(), Duration::from_secs(8));
    }

    #[test]
    fn reads_another_program() {
        let process = Process::open(std::process::id()).unwrap();
        let secret = 0xDEAD_BEEFu32;
        let address = std::ptr::from_ref(&secret) as u64;
        assert_eq!(process.u32(address), Some(secret));
        assert_eq!(process.u32(0), None);
    }

    #[test]
    #[ignore = "needs osu! open in song select"]
    fn reads_the_real_osu() {
        let dir = install::find().expect("osu! installed");
        let mut watcher = Watcher::default();
        let started = std::time::Instant::now();
        assert_eq!(watcher.poll(&dir), Live::Searching);
        println!("connected in {:?}", started.elapsed());
        let started = std::time::Instant::now();
        let live = watcher.poll(&dir);
        println!("{live:?} in {:?}", started.elapsed());
        let Live::SongSelect(Some(picked)) = live else {
            panic!("no beatmap");
        };
        let path = install::songs_dir(&dir).join(picked.folder);
        assert!(path.join(picked.file).is_file());
    }
}
