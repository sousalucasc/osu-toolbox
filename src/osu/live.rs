//! Which beatmap osu! stable has open in song select, read from its memory.
//!
//! The reading itself lives in the `nyosu-memory` crate. This is the only file
//! that names it, so another way of reading can replace it without touching
//! the rest of the app.

use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use nyosu_memory::{Beatmap, Error, LiveMemory, Osu, ProcessMemory};

use super::install;

/// The beatmap highlighted in osu!'s song select.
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

/// What osu! is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Live {
    Closed,
    /// The system did not let the app read it.
    Blocked,
    /// Open, but still starting or a version that is not understood.
    Searching,
    /// On a screen other than song select.
    Elsewhere,
    SongSelect(Option<Picked>),
}

/// How connecting to an osu! process went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attach {
    Ready,
    /// The system did not let the app read the process.
    Blocked,
    /// The process could not be opened, or its memory does not look like a
    /// known osu!. It may work later, for example once osu! has finished
    /// starting.
    Unavailable,
}

/// What the watcher needs from the game's memory.
pub trait GameMemory {
    /// Connects to the process. Slow, so once per launch of osu!.
    fn attach(&mut self, pid: u32) -> Attach;
    /// What osu! shows now. None when it has to be attached again.
    fn screen(&mut self) -> Option<Screen>;
}

/// The signatures that have to be found before song select can be followed.
/// The crate also looks for "config", which only its offsets need.
const NEEDED_SIGNATURES: [&str; 2] = ["beatmap", "screen"];
/// Looks at song select in a row without a usable beatmap before attaching
/// again: what was found may not be the right place.
const MAX_LOOKS_WITHOUT_BEATMAP: u32 = 20;

/// The real osu!, read through the `nyosu-memory` crate.
pub struct OsuMemory<M: ProcessMemory = LiveMemory> {
    open: Box<dyn Fn(u32) -> io::Result<M> + Send>,
    osu: Option<Osu<M>>,
    /// How many looks at song select in a row gave no usable beatmap. Failed
    /// reads are left out, because the crate counts those itself.
    looks_without_beatmap: u32,
}

impl OsuMemory {
    pub fn new() -> Self {
        Self::opening_with(LiveMemory::open)
    }
}

impl<M: ProcessMemory> OsuMemory<M> {
    /// Reads the memory that `open` gives for a process id.
    pub fn opening_with(open: impl Fn(u32) -> io::Result<M> + Send + 'static) -> Self {
        Self {
            open: Box::new(open),
            osu: None,
            looks_without_beatmap: 0,
        }
    }

    fn open_and_search(&self, pid: u32) -> Result<Osu<M>, Error> {
        let memory = (self.open)(pid)?;
        Osu::attach(memory)
    }

    /// Song select with what the crate read. None when there was no usable
    /// beatmap for too long.
    fn song_select_with(&mut self, beatmap: Option<Beatmap>) -> Option<Screen> {
        let picked = beatmap.and_then(picked_if_usable);
        if picked.is_some() {
            self.looks_without_beatmap = 0;
            return Some(Screen::SongSelect(picked));
        }
        self.looks_without_beatmap += 1;
        if self.looks_without_beatmap >= MAX_LOOKS_WITHOUT_BEATMAP {
            return None;
        }
        Some(Screen::SongSelect(None))
    }
}

impl<M: ProcessMemory> GameMemory for OsuMemory<M> {
    fn attach(&mut self, pid: u32) -> Attach {
        self.osu = None;
        self.looks_without_beatmap = 0;
        let osu = match self.open_and_search(pid) {
            Ok(osu) => osu,
            Err(Error::AccessDenied) => return Attach::Blocked,
            Err(_) => return Attach::Unavailable,
        };
        if is_missing_a_needed_signature(&osu) {
            return Attach::Unavailable;
        }
        self.osu = Some(osu);
        Attach::Ready
    }

    fn screen(&mut self) -> Option<Screen> {
        let osu = self.osu.as_mut()?;
        let screen = osu.screen().ok()?;
        if !screen.is_song_select() {
            self.looks_without_beatmap = 0;
            return Some(Screen::Elsewhere);
        }
        match osu.beatmap() {
            Ok(beatmap) => self.song_select_with(beatmap),
            Err(Error::NotRunning | Error::AccessDenied) => None,
            // The crate counts these itself, and searches again if they go on.
            Err(_) => Some(Screen::SongSelect(None)),
        }
    }
}

/// osu! creates its code as it needs it, so right after it opens some of it
/// is not there to be found yet.
fn is_missing_a_needed_signature<M: ProcessMemory>(osu: &Osu<M>) -> bool {
    osu.missing_signatures()
        .iter()
        .any(|missing| NEEDED_SIGNATURES.contains(missing))
}

/// The beatmap, if its hash is a real one and its paths can only lead to a
/// `.osu` file inside the Songs folder. The app opens these paths, and the
/// crate gives back whatever osu!'s memory says.
fn picked_if_usable(beatmap: Beatmap) -> Option<Picked> {
    let picked = Picked {
        md5: beatmap.md5,
        folder: beatmap.folder.trim().to_owned(),
        file: beatmap.file,
    };
    let is_usable = stays_inside(&picked.folder)
        && stays_inside(&picked.file)
        && is_osu_file_name(&picked.file)
        && is_md5(&picked.md5);
    is_usable.then_some(picked)
}

/// Checks Windows paths, whatever the system this runs on: `C:\x` and `..\x`
/// must not pass as plain names on Linux. An empty path is never inside.
fn stays_inside(path: &str) -> bool {
    let has_drive = path.contains(':');
    let only_plain_names = path
        .split(['/', '\\'])
        .all(|name| !name.is_empty() && name != "." && name != "..");
    !has_drive && only_plain_names
}

fn is_osu_file_name(file: &str) -> bool {
    !file.contains(['/', '\\']) && file.to_lowercase().ends_with(".osu")
}

fn is_md5(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Searches in a row that found nothing, before it slows down.
const MISSES_PER_STEP: u32 = 5;
/// Each search reads a lot, so the wait grows with the steps, up to the last.
const SEARCH_DELAYS: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];
/// How often to look at the screen once attached.
const ATTACHED_POLL: Duration = Duration::from_millis(200);

/// The last beatmap any watcher saw in song select.
static LAST_SEEN: Mutex<Option<Picked>> = Mutex::new(None);

/// The last beatmap a watcher saw in song select, even once osu! has moved on
/// or closed. `None` until one was seen since the app started.
pub fn last_seen() -> Option<Picked> {
    LAST_SEEN.lock().ok()?.clone()
}

/// Follows osu! as it opens, closes and changes beatmaps.
pub struct Watcher {
    memory: Box<dyn GameMemory + Send>,
    attached: bool,
    /// Searches in a row that found nothing.
    misses: u32,
    /// Where the last beatmap seen goes.
    seen: &'static Mutex<Option<Picked>>,
}

impl Watcher {
    pub fn new() -> Self {
        Self::with_memory(OsuMemory::new())
    }

    /// For tests, with a game that is not really there.
    pub fn with_memory(memory: impl GameMemory + Send + 'static) -> Self {
        Self {
            memory: Box::new(memory),
            attached: false,
            misses: 0,
            seen: &LAST_SEEN,
        }
    }

    /// For tests, which can't share [`last_seen`] as they run side by side.
    #[cfg(test)]
    fn remembering_in(mut self, seen: &'static Mutex<Option<Picked>>) -> Self {
        self.seen = seen;
        self
    }

    /// Takes a moment while it looks for osu!, so not for the UI thread.
    pub fn poll(&mut self, osu_dir: &Path) -> Live {
        self.poll_process(install::process(osu_dir))
    }

    fn poll_process(&mut self, pid: Option<u32>) -> Live {
        if self.attached {
            if let Some(screen) = self.memory.screen() {
                return self.live_from(screen);
            }
            self.attached = false;
        }
        let Some(pid) = pid else {
            self.misses = 0;
            return Live::Closed;
        };
        match self.memory.attach(pid) {
            Attach::Blocked => Live::Blocked,
            Attach::Unavailable => {
                self.misses += 1;
                Live::Searching
            }
            Attach::Ready => {
                // The next look, right after this one, is the first to count.
                self.attached = true;
                Live::Searching
            }
        }
    }

    fn live_from(&mut self, screen: Screen) -> Live {
        match screen {
            Screen::Elsewhere => Live::Elsewhere,
            Screen::SongSelect(picked) => {
                if let Some(picked) = &picked {
                    self.misses = 0;
                    if let Ok(mut seen) = self.seen.lock() {
                        *seen = Some(picked.clone());
                    }
                }
                Live::SongSelect(picked)
            }
        }
    }

    /// How long to wait before the next look.
    pub fn delay(&self) -> Duration {
        if self.attached {
            return ATTACHED_POLL;
        }
        let step = (self.misses / MISSES_PER_STEP) as usize;
        let last_step = SEARCH_DELAYS.len() - 1;
        SEARCH_DELAYS[step.min(last_step)]
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    use nyosu_memory::{FakeMemory, Region};

    use super::*;

    /// A game that attaches as told and shows the screens in `screens`, then
    /// nothing.
    struct FakeGame {
        attach: Attach,
        screens: Vec<Screen>,
        attaches: Arc<AtomicU32>,
    }

    impl FakeGame {
        fn new(attach: Attach, screens: Vec<Screen>) -> (Self, Arc<AtomicU32>) {
            let attaches = Arc::new(AtomicU32::new(0));
            let game = Self {
                attach,
                screens,
                attaches: attaches.clone(),
            };
            (game, attaches)
        }
    }

    impl GameMemory for FakeGame {
        fn attach(&mut self, _pid: u32) -> Attach {
            self.attaches.fetch_add(1, Ordering::SeqCst);
            self.attach
        }

        fn screen(&mut self) -> Option<Screen> {
            if self.screens.is_empty() {
                None
            } else {
                Some(self.screens.remove(0))
            }
        }
    }

    #[test]
    fn poll_reports_blocked_when_attach_is_denied() {
        let (game, _) = FakeGame::new(Attach::Blocked, vec![]);
        let mut watcher = Watcher::with_memory(game);
        assert_eq!(watcher.poll_process(Some(1)), Live::Blocked);
    }

    #[test]
    fn poll_keeps_searching_when_patterns_are_missing() {
        let (game, attaches) = FakeGame::new(Attach::Unavailable, vec![]);
        let mut watcher = Watcher::with_memory(game);
        assert_eq!(watcher.poll_process(Some(1)), Live::Searching);
        assert_eq!(watcher.poll_process(Some(1)), Live::Searching);
        assert_eq!(attaches.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn poll_follows_the_screen_once_attached() {
        let screens = vec![Screen::Elsewhere, Screen::SongSelect(None)];
        let (game, _) = FakeGame::new(Attach::Ready, screens);
        let mut watcher = Watcher::with_memory(game);
        assert_eq!(watcher.poll_process(Some(1)), Live::Searching);
        assert_eq!(watcher.poll_process(Some(1)), Live::Elsewhere);
        assert_eq!(watcher.poll_process(Some(1)), Live::SongSelect(None));
    }

    #[test]
    fn poll_rescans_after_screen_returns_none() {
        let (game, attaches) = FakeGame::new(Attach::Ready, vec![Screen::Elsewhere]);
        let mut watcher = Watcher::with_memory(game);
        assert_eq!(watcher.poll_process(Some(1)), Live::Searching);
        assert_eq!(watcher.poll_process(Some(1)), Live::Elsewhere);
        assert_eq!(attaches.load(Ordering::SeqCst), 1);
        // The screens ran out: the game gave None, so it attaches again.
        assert_eq!(watcher.poll_process(Some(1)), Live::Searching);
        assert_eq!(attaches.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_map_seen_in_song_select_is_remembered() {
        static SEEN: Mutex<Option<Picked>> = Mutex::new(None);
        let picked = Picked {
            md5: "seen".into(),
            folder: "Folder".into(),
            file: "map.osu".into(),
        };
        let screens = vec![
            Screen::SongSelect(Some(picked.clone())),
            Screen::Elsewhere,
            Screen::SongSelect(None),
        ];
        let (game, _) = FakeGame::new(Attach::Ready, screens);
        let mut watcher = Watcher::with_memory(game).remembering_in(&SEEN);
        for _ in 0..4 {
            watcher.poll_process(Some(1));
        }
        // Leaving song select keeps the last map it showed.
        assert_eq!(*SEEN.lock().unwrap(), Some(picked));
    }

    #[test]
    fn poll_reports_closed_without_a_process() {
        let (game, attaches) = FakeGame::new(Attach::Ready, vec![]);
        let mut watcher = Watcher::with_memory(game);
        assert_eq!(watcher.poll_process(None), Live::Closed);
        assert_eq!(attaches.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn searches_slow_down_but_never_stop() {
        let (game, _) = FakeGame::new(Attach::Unavailable, vec![]);
        let mut watcher = Watcher::with_memory(game);
        assert_eq!(watcher.delay(), Duration::from_secs(2));
        for _ in 0..1000 {
            watcher.poll_process(Some(1));
        }
        assert_eq!(watcher.delay(), Duration::from_secs(8));
        // Once osu! closes, it goes back to looking often.
        watcher.poll_process(None);
        assert_eq!(watcher.delay(), Duration::from_secs(2));
    }

    const HASH: &str = "da8aae79c8f3306b5d65ec951874a7fb";
    const FOLDER: &str = "1 Artist - Título ";
    const FILE: &str = "Artist - Título (me) [夜].osu";

    // Where the fake osu! keeps things.
    const BEATMAP_CODE_AT: u64 = 0x1_0000;
    const SCREEN_CODE_AT: u64 = 0x2_0000;
    const SCREEN_NUMBER: u64 = 0x3_0000;
    const BEATMAP_POINTER: u64 = 0x3_0010;
    const MAP: u64 = 0x4_0000;
    const MAP_MD5: u64 = MAP + 0x6C;
    const MAP_FOLDER: u64 = MAP + 0x78;
    const MAP_FILE: u64 = MAP + 0x90;
    const SOLO_SONG_SELECT: u32 = 5;

    /// A fake osu! that stays editable while an `OsuMemory` reads it.
    #[derive(Clone)]
    struct FakeOsu(Arc<Mutex<FakeMemory>>);

    impl FakeOsu {
        fn empty() -> Self {
            Self(Arc::new(Mutex::new(FakeMemory::new())))
        }

        /// In solo song select, with a beatmap highlighted.
        fn in_song_select() -> Self {
            let osu = Self::empty();
            osu.put_beatmap_code();
            osu.put_screen_code();
            osu
        }

        fn put_beatmap_code(&self) {
            self.put_u32(BEATMAP_CODE_AT - 12, BEATMAP_POINTER as u32);
            self.put(BEATMAP_CODE_AT, &[0xF8, 0x01, 0x74, 0x04, 0x83, 0x65]);
            self.put_u32(BEATMAP_POINTER, MAP as u32);
            self.put_text(MAP_MD5, 0x5_0000, HASH);
            self.put_text(MAP_FOLDER, 0x5_1000, FOLDER);
            self.put_text(MAP_FILE, 0x5_2000, FILE);
        }

        fn put_screen_code(&self) {
            self.put_u32(SCREEN_CODE_AT - 4, SCREEN_NUMBER as u32);
            self.put(SCREEN_CODE_AT, &[0x48, 0x83, 0xF8, 0x04, 0x73, 0x1E]);
            self.put_u32(SCREEN_NUMBER, SOLO_SONG_SELECT);
        }

        fn put(&self, address: u64, bytes: &[u8]) {
            self.0.lock().unwrap().put(address, bytes);
        }

        fn put_u32(&self, address: u64, value: u32) {
            self.put(address, &value.to_le_bytes());
        }

        /// A .NET string at `text_at`, pointed to from `pointer`.
        fn put_text(&self, pointer: u64, text_at: u64, text: &str) {
            let letters: Vec<u16> = text.encode_utf16().collect();
            let bytes: Vec<u8> = letters.iter().flat_map(|l| l.to_le_bytes()).collect();
            self.put_u32(pointer, text_at as u32);
            self.put_u32(text_at + 4, letters.len() as u32);
            self.put(text_at + 8, &bytes);
        }

        fn close(&self) {
            self.0.lock().unwrap().set_alive(false);
        }

        fn reader(&self) -> OsuMemory<FakeOsu> {
            let osu = self.clone();
            OsuMemory::opening_with(move |_pid| Ok(osu.clone()))
        }

        fn attached_reader(&self) -> OsuMemory<FakeOsu> {
            let mut reader = self.reader();
            assert_eq!(reader.attach(1), Attach::Ready);
            reader
        }
    }

    impl ProcessMemory for FakeOsu {
        fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
            self.0.lock().unwrap().read(address, buffer)
        }

        fn regions(&self) -> io::Result<Vec<Region>> {
            self.0.lock().unwrap().regions()
        }

        fn is_alive(&self) -> bool {
            self.0.lock().unwrap().is_alive()
        }
    }

    #[test]
    fn the_highlighted_beatmap_is_read_in_song_select() {
        let expected = Picked {
            md5: HASH.into(),
            folder: "1 Artist - Título".into(), // without the space at the end
            file: FILE.into(),
        };
        let mut reader = FakeOsu::in_song_select().attached_reader();
        assert_eq!(reader.screen(), Some(Screen::SongSelect(Some(expected))));
    }

    #[test]
    fn only_screens_with_a_beatmap_to_pick_count_as_song_select() {
        let osu = FakeOsu::in_song_select();
        let mut reader = osu.attached_reader();
        for (number, is_song_select) in [
            (0, false),
            (2, false),
            (7, false),
            (4, true),
            (12, true),
            (13, true),
        ] {
            osu.put_u32(SCREEN_NUMBER, number);
            let screen = reader.screen().unwrap();
            assert_eq!(
                screen != Screen::Elsewhere,
                is_song_select,
                "screen {number}"
            );
        }
    }

    #[test]
    fn an_osu_the_system_refuses_to_open_is_blocked() {
        let mut reader = OsuMemory::<FakeOsu>::opening_with(|_pid| {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        });
        assert_eq!(reader.attach(1), Attach::Blocked);
        assert_eq!(reader.screen(), None);
    }

    #[test]
    fn an_osu_that_is_gone_is_unavailable() {
        let mut reader = OsuMemory::<FakeOsu>::opening_with(|_pid| {
            Err(io::Error::from(io::ErrorKind::NotFound))
        });
        assert_eq!(reader.attach(1), Attach::Unavailable);
    }

    #[test]
    fn an_osu_still_loading_is_unavailable_until_its_code_is_there() {
        let osu = FakeOsu::empty();
        let mut reader = osu.reader();
        assert_eq!(reader.attach(1), Attach::Unavailable);
        osu.put_screen_code();
        osu.put_beatmap_code();
        assert_eq!(reader.attach(1), Attach::Ready);
    }

    #[test]
    fn an_osu_without_its_beatmap_code_is_unavailable() {
        let osu = FakeOsu::empty();
        osu.put_screen_code();
        assert_eq!(osu.reader().attach(1), Attach::Unavailable);
    }

    #[test]
    fn an_osu_without_its_screen_code_is_unavailable() {
        let osu = FakeOsu::empty();
        osu.put_beatmap_code();
        assert_eq!(osu.reader().attach(1), Attach::Unavailable);
    }

    #[test]
    fn a_closed_osu_has_to_be_attached_again() {
        let osu = FakeOsu::in_song_select();
        let mut reader = osu.attached_reader();
        osu.close();
        assert_eq!(reader.screen(), None);
    }

    #[test]
    fn it_attaches_again_if_there_is_never_a_beatmap() {
        let osu = FakeOsu::in_song_select();
        osu.put_u32(MAP_MD5, 0);
        let mut reader = osu.attached_reader();
        for _ in 1..MAX_LOOKS_WITHOUT_BEATMAP {
            assert_eq!(reader.screen(), Some(Screen::SongSelect(None)));
        }
        assert_eq!(reader.screen(), None);
    }

    #[test]
    fn a_beatmap_that_cannot_be_read_is_waited_for() {
        let osu = FakeOsu::in_song_select();
        let mut reader = osu.attached_reader();
        osu.put_u32(BEATMAP_POINTER, 0);
        for _ in 0..=MAX_LOOKS_WITHOUT_BEATMAP {
            assert_eq!(reader.screen(), Some(Screen::SongSelect(None)));
        }
        osu.put_u32(BEATMAP_POINTER, MAP as u32);
        assert!(matches!(reader.screen(), Some(Screen::SongSelect(Some(_)))));
    }

    #[test]
    fn leaving_song_select_forgets_the_looks_without_a_beatmap() {
        let osu = FakeOsu::in_song_select();
        osu.put_u32(MAP_MD5, 0);
        let mut reader = osu.attached_reader();
        for _ in 1..MAX_LOOKS_WITHOUT_BEATMAP {
            reader.screen();
        }
        osu.put_u32(SCREEN_NUMBER, 0);
        assert_eq!(reader.screen(), Some(Screen::Elsewhere));
        osu.put_u32(SCREEN_NUMBER, SOLO_SONG_SELECT);
        assert_eq!(reader.screen(), Some(Screen::SongSelect(None)));
    }

    #[test]
    fn a_beatmap_with_strange_paths_or_hash_is_refused() {
        let strange = [
            ("a folder that climbs out", HASH, "..", FILE),
            ("a drive path", HASH, r"C:\Windows", FILE),
            ("a network path", HASH, r"\\server\share", FILE),
            ("a blank folder", HASH, " ", FILE),
            ("an empty folder", HASH, "", FILE),
            ("a file that climbs out", HASH, FOLDER, r"..\other.osu"),
            ("a file in another folder", HASH, FOLDER, r"other\map.osu"),
            ("a file that is no beatmap", HASH, FOLDER, "song.mp3"),
            ("an empty file", HASH, FOLDER, ""),
            ("a hash that is no hash", "not a hash", FOLDER, FILE),
            ("an empty hash", "", FOLDER, FILE),
        ];
        for (what, md5, folder, file) in strange {
            let beatmap = Beatmap {
                md5: md5.into(),
                folder: folder.into(),
                file: file.into(),
            };
            assert_eq!(picked_if_usable(beatmap), None, "accepted {what}");
        }
    }

    #[test]
    #[ignore = "needs osu! open in song select"]
    fn reads_the_real_osu() {
        let dir = install::find().expect("osu! installed");
        let mut watcher = Watcher::new();
        assert_eq!(watcher.poll(&dir), Live::Searching);
        let live = watcher.poll(&dir);
        let Live::SongSelect(Some(picked)) = live else {
            panic!("no beatmap: {live:?}");
        };
        let path = install::songs_dir(&dir).join(picked.folder);
        assert!(path.join(picked.file).is_file());
    }
}
