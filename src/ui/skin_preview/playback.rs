//! The map as the preview plays it: the game, the one clock it runs on, the
//! song, and the sounds the game makes, ready for the speakers.

use std::sync::Arc;

use crate::preview::assets::Assets;
use crate::preview::clock::Clock;
use crate::preview::hitsounds::{cues_of, Cue};
use crate::preview::loaded::LoadedMap;
use crate::preview::map::PlayMap;
use crate::preview::play::{Play, Who, LONGEST_FRAME};
use crate::preview::scene::Trail;
use crate::preview::song::Song;
use crate::preview::sounds::Speakers;

/// The map plays again from the start this long after its end.
const PAUSE_BEFORE_REPLAY: f64 = 1000.0;
/// What the arrow keys skip on the timeline.
pub const SKIP: f64 = 5000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SongState {
    Stopped,
    Playing,
    Paused,
}

pub struct Playback {
    pub loaded: Arc<LoadedMap>,
    pub play: Play,
    pub trail: Trail,
    clock: Clock,
    song: Option<Song>,
    song_state: SongState,
    /// The game jumped, so the song has to start again from the game's time.
    song_is_behind: bool,
    /// Paused from the timeline.
    paused: bool,
    /// Held still while the preview is off screen or the window in the
    /// background.
    held: bool,
}

impl Playback {
    /// The bot plays `loaded` from its start. `song` is its audio, if it has
    /// one this app can play.
    pub fn new(loaded: Arc<LoadedMap>, song: Option<Song>) -> Self {
        Self::with_clock(loaded, song, Clock::new())
    }

    fn with_clock(loaded: Arc<LoadedMap>, song: Option<Song>, mut clock: Clock) -> Self {
        let play = Play::with_plan(Arc::clone(&loaded.map), Arc::clone(&loaded.plan));
        clock.seek(play.now);
        Self {
            trail: Trail::new(play.cursor),
            play,
            loaded,
            clock,
            song,
            song_state: SongState::Stopped,
            song_is_behind: false,
            paused: false,
            held: false,
        }
    }

    pub fn map(&self) -> &PlayMap {
        &self.loaded.map
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Brings the game to the clock's time. Returns the sounds it made.
    /// `assets` moves the cursor's trail; `layered` is the sound bank's.
    pub fn catch_up(&mut self, assets: Option<&Assets>, layered: bool) -> Vec<Cue> {
        let song_position = self.song_position();
        self.clock.follow(song_position);
        let elapsed = self.clock.now() - self.play.now;
        let trail = &mut self.trail;
        self.play.advance(elapsed, |play| {
            if let Some(assets) = assets {
                trail.follow(play, assets);
            }
        });
        // Without a song to keep up with, the game goes on from where it
        // was after a stall, instead of hurrying to make up for it.
        let behind = self.clock.now() - self.play.now;
        if song_position.is_none() && behind > LONGEST_FRAME {
            self.clock.seek(self.play.now);
        }
        let mut cues = self.take_cues(layered);
        if self.play.now >= self.map().end + PAUSE_BEFORE_REPLAY {
            cues.extend(self.play_again_from_the_start());
        }
        cues
    }

    /// The sounds of what happened since the last call, such as a press of
    /// the person playing.
    pub fn take_cues(&mut self, layered: bool) -> Vec<Cue> {
        let events = self.play.take_events();
        let map = &self.loaded.map;
        events
            .iter()
            .flat_map(|event| cues_of(event, map, layered))
            .collect()
    }

    /// The map again, by the person too if they were playing.
    fn play_again_from_the_start(&mut self) -> Vec<Cue> {
        let was_person = self.play.who() == Who::Person;
        let cues = self.seek(self.map().start);
        if was_person {
            self.play.hand_to_person();
        }
        cues
    }

    /// Jumps to `t`, as the bot would have played up to there: the person
    /// playing gives control back. Returns the sounds to stop.
    pub fn seek(&mut self, t: f64) -> Vec<Cue> {
        let t = t.clamp(self.map().start, self.map().end);
        self.play.seek(t, &self.loaded.replay);
        self.trail = Trail::new(self.play.cursor);
        self.clock.seek(t);
        self.song_is_behind = true;
        // A loop left on would go on over whatever is at `t`.
        vec![Cue::StopSlide, Cue::StopSpin]
    }

    /// The bot takes the map back from the person where they are, as it
    /// would have played it up to there. The song goes on.
    pub fn hand_to_bot(&mut self) -> Vec<Cue> {
        let now = self.play.now;
        self.play.seek(now, &self.loaded.replay);
        self.trail = Trail::new(self.play.cursor);
        vec![Cue::StopSlide, Cue::StopSpin]
    }

    #[cfg(test)]
    pub fn is_held(&self) -> bool {
        self.held
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.update_clock();
    }

    /// Stops time while the preview can't be seen.
    pub fn set_held(&mut self, held: bool) {
        self.held = held;
        self.update_clock();
    }

    fn is_running(&self) -> bool {
        !self.paused && !self.held
    }

    fn update_clock(&mut self) {
        if self.is_running() {
            self.clock.resume();
        } else {
            self.clock.pause();
        }
    }

    /// Makes the song play, pause or stop as the game does: it plays only
    /// with the sound on and the game running. `speakers` are needed only to
    /// start it.
    pub fn sync_song(&mut self, sound_on: bool, speakers: Option<&Speakers>, volume: f32) {
        let running = self.is_running();
        let Some(song) = &mut self.song else {
            return;
        };
        if !sound_on {
            if self.song_state != SongState::Stopped {
                song.stop();
                self.song_state = SongState::Stopped;
            }
            return;
        }
        if !running {
            if self.song_state == SongState::Playing {
                song.pause();
                self.song_state = SongState::Paused;
            }
            return;
        }
        let must_start = self.song_state == SongState::Stopped || self.song_is_behind;
        if must_start {
            if let Some(speakers) = speakers {
                song.play_from(self.play.now, speakers, volume);
                self.song_state = SongState::Playing;
                self.song_is_behind = false;
            }
        } else if self.song_state == SongState::Paused {
            song.resume();
            self.song_state = SongState::Playing;
        }
    }

    /// Whether [`Playback::sync_song`] would want speakers to start the song.
    pub fn has_song(&self) -> bool {
        self.song.is_some()
    }

    /// Where the song is, while it is what drives the clock.
    fn song_position(&self) -> Option<f64> {
        if self.song_state != SongState::Playing {
            return None;
        }
        self.song.as_ref()?.position()
    }
}

/// When the next spinner comes into view after `now`, or the first one once
/// the last has gone by. `None` for a map without spinners.
pub fn next_spinner(map: &PlayMap, now: f64) -> Option<f64> {
    let spinners = map.objects.iter().filter(|o| o.is_spinner());
    let shows_at = |start: f64| start - SPINNER_LEAD;
    let starts: Vec<f64> = spinners.map(|o| shows_at(o.start)).collect();
    // A little past `now`, so that asking again moves on to the next one.
    let next = starts.iter().find(|start| **start > now + 1.0);
    next.or(starts.first()).copied()
}

/// Whether the map shows "Ready?", the countdown and a section pass or
/// fail, which needs a break of 2 s or more.
pub fn shows_countdown_and_pass(map: &PlayMap) -> bool {
    let long_break = map
        .breaks
        .iter()
        .any(|b| b.end - b.start >= SHORTEST_PASS_BREAK);
    map.countdown.is_some() && long_break
}

/// osu! shows a section's pass or fail only in breaks this long.
const SHORTEST_PASS_BREAK: f64 = 2000.0;

/// Seeks to this long before a spinner, to see it come in.
const SPINNER_LEAD: f64 = 500.0;

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::preview::map::tests::parse_fixture;

    const ALL_KINDS: &str = include_str!("../../osu/beatmap/fixtures/all_kinds.osu");

    pub fn loaded(text: &str) -> Arc<LoadedMap> {
        Arc::new(LoadedMap::from_map(parse_fixture(text)))
    }

    /// A playback whose clock moves only when `wall` is moved.
    fn playback(text: &str) -> (Playback, Arc<Mutex<Instant>>) {
        let wall = Arc::new(Mutex::new(Instant::now()));
        let read = Arc::clone(&wall);
        let clock = Clock::with_wall(Box::new(move || *read.lock().unwrap()));
        (Playback::with_clock(loaded(text), None, clock), wall)
    }

    /// Plays in frames of 10 ms until `t`; the sounds it made on the way.
    fn play_until(playback: &mut Playback, wall: &Mutex<Instant>, t: f64) -> Vec<Cue> {
        let mut cues = Vec::new();
        while playback.play.now < t {
            *wall.lock().unwrap() += Duration::from_millis(10);
            cues.extend(playback.catch_up(None, false));
        }
        cues
    }

    #[test]
    fn the_game_runs_on_the_clock() {
        let (mut playback, wall) = playback(ALL_KINDS);
        let start = playback.play.now;

        *wall.lock().unwrap() += Duration::from_millis(50);
        playback.catch_up(None, false);

        assert!((playback.play.now - (start + 50.0)).abs() < 1e-6);
    }

    #[test]
    fn the_game_does_not_fast_forward_after_a_stall() {
        let (mut playback, wall) = playback(ALL_KINDS);
        // Made long before it is first shown.
        *wall.lock().unwrap() += Duration::from_millis(5000);
        playback.catch_up(None, false);
        let after_stall = playback.play.now;

        *wall.lock().unwrap() += Duration::from_millis(10);
        playback.catch_up(None, false);

        assert!((playback.play.now - (after_stall + 10.0)).abs() < 1e-6);
    }

    #[test]
    fn paused_the_game_stays_still() {
        let (mut playback, wall) = playback(ALL_KINDS);
        playback.set_paused(true);
        let before = playback.play.now;

        *wall.lock().unwrap() += Duration::from_millis(50);
        playback.catch_up(None, false);

        assert_eq!(playback.play.now, before);
    }

    #[test]
    fn seeking_by_the_timeline_rebuilds_the_moment() {
        let (mut seeked, _) = playback(ALL_KINDS);
        let (mut played, wall) = playback(ALL_KINDS);
        play_until(&mut played, &wall, 2500.0);
        let now = played.play.now;

        seeked.seek(now);

        assert_eq!(seeked.play.now, now);
        assert_eq!(seeked.play.score.combo, played.play.score.combo);
        let judged = |p: &Playback| p.play.states.iter().map(|s| s.outcome).collect::<Vec<_>>();
        assert_eq!(judged(&seeked), judged(&played));
    }

    #[test]
    fn seeking_hands_control_back_to_the_bot() {
        let (mut playback, _) = playback(ALL_KINDS);
        playback.play.hand_to_person();

        playback.seek(2000.0);

        assert_eq!(playback.play.who(), Who::Bot);
    }

    #[test]
    fn seeking_stays_inside_the_map() {
        let (mut playback, _) = playback(ALL_KINDS);

        playback.seek(-1e9);
        assert_eq!(playback.play.now, playback.map().start);
        playback.seek(1e9);
        assert_eq!(playback.play.now, playback.map().end);
    }

    #[test]
    fn seeking_stops_the_slide_sound() {
        let (mut playback, wall) = playback(ALL_KINDS);
        // The slider goes from 1500 on.
        let cues = play_until(&mut playback, &wall, 1600.0);
        let slides = |cues: &[Cue]| cues.iter().any(|c| matches!(c, Cue::StartSlide { .. }));
        assert!(slides(&cues), "{cues:?}");

        let cues = playback.seek(500.0);

        assert!(cues.contains(&Cue::StopSlide) && cues.contains(&Cue::StopSpin));
    }

    #[test]
    fn hitsounds_play_as_the_clock_passes_them() {
        let (mut playback, wall) = playback(ALL_KINDS);

        let cues = play_until(&mut playback, &wall, 1100.0);

        // The circle at 1000.
        assert!(
            cues.iter().any(|c| matches!(c, Cue::Play { .. })),
            "{cues:?}"
        );
    }

    #[test]
    fn the_map_plays_again_after_its_end() {
        let (mut playback, wall) = playback(ALL_KINDS);
        playback.seek(playback.map().end);

        // A little longer than the pause after the end.
        for _ in 0..110 {
            *wall.lock().unwrap() += Duration::from_millis(10);
            playback.catch_up(None, false);
        }

        assert!(playback.play.now < playback.map().start + 200.0);
    }

    #[test]
    fn focus_on_spinner_seeks_to_the_next_spinner() {
        let two_spinners = ALL_KINDS.replace(
            "400,50,13000,1,0,0:0:0:0:",
            "256,192,13000,12,0,15000,0:0:0:0:",
        );
        let map = parse_fixture(&two_spinners);

        assert_eq!(next_spinner(&map, 0.0), Some(3000.0 - SPINNER_LEAD));
        assert_eq!(next_spinner(&map, 2500.0), Some(13000.0 - SPINNER_LEAD));
        // Past the last, it goes round to the first.
        assert_eq!(next_spinner(&map, 12500.0), Some(3000.0 - SPINNER_LEAD));
    }

    #[test]
    #[ignore = "measures: GAMEPLAY_MAP=<.osu> cargo test --release seek_time -- --ignored"]
    fn seek_time_on_a_real_map() {
        let Some(path) = std::env::var_os("GAMEPLAY_MAP") else {
            return;
        };
        let started = Instant::now();
        let loaded = Arc::new(LoadedMap::load(std::path::Path::new(&path)).unwrap());
        println!("load {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
        let mut playback = Playback::new(loaded, None);
        let (start, end) = (playback.map().start, playback.map().end);
        let seeks = 50;
        let mut slowest: f64 = 0.0;
        let started = Instant::now();
        for n in 0..seeks {
            let begun = Instant::now();
            playback.seek(start + (end - start) * f64::from(n) / f64::from(seeks));
            slowest = slowest.max(begun.elapsed().as_secs_f64() * 1000.0);
        }
        let each = started.elapsed().as_secs_f64() * 1000.0 / f64::from(seeks);
        println!("seek {each:.2} ms each, {slowest:.2} ms at worst");
    }

    #[test]
    fn a_countdown_and_a_long_break_show_both() {
        let demo = crate::preview::map::PlayMap::demo();
        let no_countdown = parse_fixture(&ALL_KINDS.replace("Countdown: 2", "Countdown: 0"));

        assert!(shows_countdown_and_pass(&demo));
        assert!(!shows_countdown_and_pass(&no_countdown));
    }

    #[test]
    fn handing_back_to_the_bot_keeps_the_time() {
        let (mut playback, wall) = playback(ALL_KINDS);
        play_until(&mut playback, &wall, 1200.0);
        playback.play.hand_to_person();
        let now = playback.play.now;

        let cues = playback.hand_to_bot();

        assert_eq!((playback.play.now, playback.play.who()), (now, Who::Bot));
        assert!(cues.contains(&Cue::StopSlide));
    }

    #[test]
    fn a_map_without_spinners_has_no_next_spinner() {
        let map = parse_fixture(&ALL_KINDS.replace(
            "256,192,3000,12,4,6000,0:0:0:0:",
            "256,192,3000,1,4,0:0:0:0:",
        ));

        assert_eq!(next_spinner(&map, 0.0), None);
    }
}
