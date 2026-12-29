//! Which beatmap osu! stable has open in song select, read from its memory.
//!
//! The reading itself lives in the `osu-memory` crate. This is the only file
//! that names it, so another way of reading can replace it without touching
//! the rest of the app.

use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use osu_memory::{MemSource, ProcessMemory, SongSelect};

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

/// The ids of the running osu! processes, the biggest in memory first.
pub fn osu_processes() -> Vec<u32> {
    osu_memory::osu_processes()
}

/// The real osu!, read through the `osu-memory` crate.
pub struct OsuMemory<M: MemSource = ProcessMemory> {
    open: Box<dyn Fn(u32) -> io::Result<M> + Send>,
    song_select: Option<SongSelect<M>>,
}

impl OsuMemory {
    pub fn new() -> Self {
        Self::opening_with(ProcessMemory::open)
    }
}

impl<M: MemSource> OsuMemory<M> {
    /// Reads the memory that `open` gives for a process id.
    pub fn opening_with(open: impl Fn(u32) -> io::Result<M> + Send + 'static) -> Self {
        Self {
            open: Box::new(open),
            song_select: None,
        }
    }
}

impl<M: MemSource> GameMemory for OsuMemory<M> {
    fn attach(&mut self, pid: u32) -> Attach {
        self.song_select = None;
        let memory = match (self.open)(pid) {
            Ok(memory) => memory,
            Err(error) => return attach_after_error(&error),
        };
        match SongSelect::find(memory) {
            Ok(song_select) => {
                self.song_select = Some(song_select);
                Attach::Ready
            }
            Err(error) => attach_after_error(&error),
        }
    }

    fn screen(&mut self) -> Option<Screen> {
        let screen = self.song_select.as_mut()?.screen()?;
        Some(Screen::from(screen))
    }
}

impl From<osu_memory::Screen> for Screen {
    fn from(screen: osu_memory::Screen) -> Self {
        match screen {
            osu_memory::Screen::Elsewhere => Screen::Elsewhere,
            osu_memory::Screen::SongSelect(picked) => Screen::SongSelect(picked.map(Picked::from)),
        }
    }
}

impl From<osu_memory::Picked> for Picked {
    fn from(picked: osu_memory::Picked) -> Self {
        Self {
            md5: picked.md5,
            folder: picked.folder,
            file: picked.file,
        }
    }
}

fn attach_after_error(error: &io::Error) -> Attach {
    if error.kind() == io::ErrorKind::PermissionDenied {
        Attach::Blocked
    } else {
        Attach::Unavailable
    }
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

    use osu_memory::fake::{song_select_osu, FakeMemory};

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

    #[test]
    fn only_a_denied_open_is_blocked() {
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        let gone = io::Error::from(io::ErrorKind::NotFound);
        assert_eq!(attach_after_error(&denied), Attach::Blocked);
        assert_eq!(attach_after_error(&gone), Attach::Unavailable);
    }

    const HASH: &str = "da8aae79c8f3306b5d65ec951874a7fb";

    #[test]
    fn the_crates_screen_is_mapped_to_the_apps_own() {
        let mut game = OsuMemory::opening_with(|_pid| {
            Ok(song_select_osu(
                HASH,
                "1 Artist - Title",
                "Artist - Title [Hard].osu",
            ))
        });
        assert_eq!(game.attach(1), Attach::Ready);
        let expected = Picked {
            md5: HASH.into(),
            folder: "1 Artist - Title".into(),
            file: "Artist - Title [Hard].osu".into(),
        };
        assert_eq!(game.screen(), Some(Screen::SongSelect(Some(expected))));
    }

    /// An osu! whose memory the system refuses to read.
    struct Denied(FakeMemory);

    impl MemSource for Denied {
        fn read(&self, _addr: u64, _buf: &mut [u8]) -> io::Result<()> {
            Err(io::ErrorKind::PermissionDenied.into())
        }

        fn regions(&self) -> io::Result<Vec<osu_memory::Region>> {
            self.0.regions()
        }
    }

    #[test]
    fn memory_the_system_refuses_to_read_is_blocked() {
        let mut game =
            OsuMemory::opening_with(|_pid| Ok(Denied(song_select_osu(HASH, "folder", "map.osu"))));
        assert_eq!(game.attach(1), Attach::Blocked);
        assert_eq!(game.screen(), None);
    }

    #[test]
    fn memory_without_osus_code_is_unavailable() {
        let mut game = OsuMemory::opening_with(|_pid| Ok(FakeMemory::default()));
        assert_eq!(game.attach(1), Attach::Unavailable);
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
