//! Which beatmap osu! stable has open in song select, read from its memory.
//!
//! The reading itself lives in the `osu-memory` crate. This is the only file
//! that names it, so another way of reading can replace it without touching
//! the rest of the app.

use std::io;
use std::path::Path;
use std::time::Duration;

use osu_memory::{ProcessMemory, Screen, SongSelect};

pub use osu_memory::Picked;

use super::install;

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
    /// Could not open it, or its memory does not look like a known osu!.
    NotFound,
}

/// What the watcher needs from the game's memory.
pub trait GameMemory {
    /// Connects to the process. Slow, so once per launch of osu!.
    fn attach(&mut self, pid: u32) -> Attach;
    /// What osu! shows now. None when it has to be attached again.
    fn screen(&mut self) -> Option<Screen>;
}

/// The real osu!, read through the `osu-memory` crate.
#[derive(Default)]
pub struct OsuMemory {
    song_select: Option<SongSelect<ProcessMemory>>,
}

impl GameMemory for OsuMemory {
    fn attach(&mut self, pid: u32) -> Attach {
        self.song_select = None;
        let memory = match ProcessMemory::open(pid) {
            Ok(memory) => memory,
            Err(error) => return attach_after_open_error(&error),
        };
        self.song_select = SongSelect::find(memory);
        if self.song_select.is_some() {
            Attach::Ready
        } else {
            Attach::NotFound
        }
    }

    fn screen(&mut self) -> Option<Screen> {
        self.song_select.as_mut()?.screen()
    }
}

fn attach_after_open_error(error: &io::Error) -> Attach {
    if error.kind() == io::ErrorKind::PermissionDenied {
        Attach::Blocked
    } else {
        Attach::NotFound
    }
}

/// Searches in a row that found nothing, before it slows down.
const MISSES_PER_STEP: u32 = 5;

/// Follows osu! as it opens, closes and changes beatmaps.
pub struct Watcher {
    memory: Box<dyn GameMemory + Send>,
    attached: bool,
    /// Searches in a row that found nothing.
    misses: u32,
}

impl Watcher {
    pub fn new() -> Self {
        Self::with_memory(OsuMemory::default())
    }

    /// For tests, with a game that is not really there.
    pub fn with_memory(memory: impl GameMemory + Send + 'static) -> Self {
        Self {
            memory: Box::new(memory),
            attached: false,
            misses: 0,
        }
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
            Attach::NotFound => {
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
                if picked.is_some() {
                    self.misses = 0;
                }
                Live::SongSelect(picked)
            }
        }
    }

    /// How long to wait before the next look.
    pub fn delay(&self) -> Duration {
        if self.attached {
            return Duration::from_millis(200);
        }
        // Each search reads a lot, so it slows down if it never works.
        Duration::from_secs(2 << (self.misses / MISSES_PER_STEP).min(2))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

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
        let (game, attaches) = FakeGame::new(Attach::NotFound, vec![]);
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
    fn poll_reports_closed_without_a_process() {
        let (game, attaches) = FakeGame::new(Attach::Ready, vec![]);
        let mut watcher = Watcher::with_memory(game);
        assert_eq!(watcher.poll_process(None), Live::Closed);
        assert_eq!(attaches.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn searches_slow_down_but_never_stop() {
        let (game, _) = FakeGame::new(Attach::NotFound, vec![]);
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
        assert_eq!(attach_after_open_error(&denied), Attach::Blocked);
        assert_eq!(attach_after_open_error(&gone), Attach::NotFound);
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
