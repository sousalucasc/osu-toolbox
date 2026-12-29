//! The one game clock: follows the song while it plays, and the wall clock
//! otherwise.

use std::time::Instant;

/// Where the time comes from, so tests can move it by hand.
pub type Wall = Box<dyn Fn() -> Instant + Send>;

/// Off by more than this, the clock jumps to the song: it was seeked, or
/// the song stalled.
const SNAP_MS: f64 = 40.0;
/// The share of the gap to the song closed in a frame of 60 fps.
const PULL: f64 = 0.1;
const FRAME_MS: f64 = 1000.0 / 60.0;

pub struct Clock {
    wall: Wall,
    /// The game time at `wall_then`.
    time: f64,
    wall_then: Instant,
    paused: bool,
}

impl Clock {
    pub fn new() -> Self {
        Self::with_wall(Box::new(Instant::now))
    }

    pub fn with_wall(wall: Wall) -> Self {
        let wall_then = wall();
        Self {
            wall,
            time: 0.0,
            wall_then,
            paused: false,
        }
    }

    /// The game time, in ms from the start of the song.
    pub fn now(&mut self) -> f64 {
        let wall_now = (self.wall)();
        if !self.paused {
            let elapsed = wall_now.duration_since(self.wall_then);
            self.time += elapsed.as_secs_f64() * 1000.0;
        }
        self.wall_then = wall_now;
        self.time
    }

    pub fn seek(&mut self, t: f64) {
        self.now();
        self.time = t;
    }

    pub fn pause(&mut self) {
        self.now();
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.now();
        self.paused = false;
    }

    #[cfg(test)]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Call once a frame with where the song is, `None` without a song.
    ///
    /// The song's position moves in steps and jitters, so the clock runs on
    /// the wall and is only pulled toward it: never back in time for a small
    /// gap, but straight to the song when the gap is big.
    pub fn follow(&mut self, song_position: Option<f64>) {
        let before = self.time;
        let time = self.now();
        let Some(song) = song_position else {
            return;
        };
        if self.paused {
            return;
        }
        let gap = song - time;
        if gap.abs() > SNAP_MS {
            self.time = song;
            return;
        }
        // By how long since the last call, so that calling it often (as
        // every mouse move does) pulls no harder than once a frame.
        let frames = (time - before) / FRAME_MS;
        let pull = 1.0 - (1.0 - PULL).powf(frames.max(0.0));
        // Ahead of the song, this slows the clock down at most to a stop.
        self.time = (time + gap * pull).max(before);
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// A wall clock that only moves when told to.
    #[derive(Clone)]
    struct FakeWall(Arc<Mutex<Instant>>);

    impl FakeWall {
        fn new() -> Self {
            Self(Arc::new(Mutex::new(Instant::now())))
        }

        fn advance(&self, ms: u64) {
            *self.0.lock().unwrap() += Duration::from_millis(ms);
        }

        fn clock(&self) -> Clock {
            let wall = self.clone();
            Clock::with_wall(Box::new(move || *wall.0.lock().unwrap()))
        }
    }

    #[test]
    fn a_map_without_audio_plays_on_the_wall_clock() {
        let wall = FakeWall::new();
        let mut clock = wall.clock();
        clock.seek(1000.0);
        wall.advance(250);
        clock.follow(None);
        assert_eq!(clock.now(), 1250.0);
    }

    #[test]
    fn clock_does_not_go_back_on_jitter() {
        let wall = FakeWall::new();
        let mut clock = wall.clock();
        clock.follow(Some(1000.0));
        let mut last = clock.now();
        // The song reports in steps, sometimes a little behind the wall.
        // Frames 1 ms apart, so pulling back by a tenth of the gap would
        // undo more than a frame's worth of time.
        for song in [995.0, 1010.0, 972.0, 1012.0, 975.0] {
            wall.advance(1);
            clock.follow(Some(song));
            let now = clock.now();
            assert!(now >= last, "went back from {last} to {now}");
            last = now;
        }
    }

    #[test]
    fn clock_is_pulled_toward_the_song() {
        let wall = FakeWall::new();
        let mut clock = wall.clock();
        clock.follow(Some(1000.0));
        // The song runs 20 ms ahead of where the clock started: too little
        // to snap, so the clock catches up over a few frames.
        let mut song = 1020.0;
        for _ in 0..100 {
            wall.advance(10);
            song += 10.0;
            clock.follow(Some(song));
        }
        assert!((clock.now() - song).abs() < 1.0);
    }

    /// Each mouse move and key press of a person playing brings the game up
    /// to date, many times a frame: the song must not pull harder for it,
    /// or the clock stops and starts with the song's steps.
    #[test]
    fn following_the_song_often_pulls_no_harder() {
        let (once_wall, often_wall) = (FakeWall::new(), FakeWall::new());
        let (mut once, mut often) = (once_wall.clock(), often_wall.clock());
        once.follow(Some(1000.0));
        often.follow(Some(1000.0));
        // The song is 20 ms behind for the whole frame.
        once_wall.advance(16);
        once.follow(Some(996.0));
        for ms in 1..=16 {
            often_wall.advance(1);
            often.follow(Some(980.0 + f64::from(ms)));
        }
        assert!(
            (once.now() - often.now()).abs() < 1.0,
            "{} vs {}",
            once.now(),
            often.now()
        );
    }

    #[test]
    fn clock_snaps_when_far_off() {
        let wall = FakeWall::new();
        let mut clock = wall.clock();
        clock.follow(Some(1000.0));
        wall.advance(10);
        clock.follow(Some(5000.0));
        assert_eq!(clock.now(), 5000.0);
        clock.follow(Some(2000.0));
        assert_eq!(clock.now(), 2000.0);
    }

    #[test]
    fn clock_stops_while_paused() {
        let wall = FakeWall::new();
        let mut clock = wall.clock();
        clock.seek(500.0);
        clock.pause();
        wall.advance(100);
        assert_eq!(clock.now(), 500.0);
        assert!(clock.is_paused());
        clock.resume();
        wall.advance(100);
        assert_eq!(clock.now(), 600.0);
    }
}
