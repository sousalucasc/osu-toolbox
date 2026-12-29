//! The map's song, streamed from its file as it plays.

// The gameplay preview uses this from Phase 5 on.
#![cfg_attr(not(test), allow(dead_code))]

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rodio::{Decoder, Player, Source};

use super::sounds::Speakers;

/// A song that can be played from any time, paused and asked where it is.
/// Nothing is decoded ahead: the file is read as it plays.
pub struct Song {
    path: PathBuf,
    player: Option<Player>,
    /// The song's time, in ms, where the player started.
    started_at: f64,
}

impl Song {
    /// `None` if the file is missing or isn't a sound this app can play.
    /// Reads the file's headers, so call it off the UI thread.
    pub fn open(path: &Path) -> Option<Song> {
        open_decoder(path)?;
        Some(Song {
            path: path.to_owned(),
            player: None,
            started_at: 0.0,
        })
    }

    /// Plays from `t` ms, at `volume` from 0 to 1. Before 0 it waits for the
    /// song to start, as the lead-in does.
    // Needs speakers, so no test calls it: `play_on` is what they test.
    #[allow(dead_code)]
    pub fn play_from(&mut self, t: f64, speakers: &Speakers, volume: f32) {
        self.play_on(speakers.new_player(), t, volume);
    }

    /// Plays through `player`; tests pass one that no speakers pull from.
    fn play_on(&mut self, player: Player, t: f64, volume: f32) {
        // The old player stops when dropped.
        self.player = None;
        let Some(mut decoder) = open_decoder(&self.path) else {
            return;
        };
        let wait = ms_to_duration(-t);
        let mut skip = ms_to_duration(t);
        // Seeking reads little of the file; skipping decodes everything up
        // to `t`, so it is only the fallback.
        if decoder.try_seek(skip).is_ok() {
            skip = Duration::ZERO;
        }
        player.set_volume(volume);
        player.append(decoder.skip_duration(skip).delay(wait));
        self.player = Some(player);
        self.started_at = t;
    }

    pub fn pause(&mut self) {
        if let Some(player) = &self.player {
            player.pause();
        }
    }

    pub fn resume(&mut self) {
        if let Some(player) = &self.player {
            player.play();
        }
    }

    pub fn stop(&mut self) {
        self.player = None;
    }

    pub fn is_playing(&self) -> bool {
        self.playing_player()
            .is_some_and(|player| !player.is_paused())
    }

    /// Where the song is, in ms. `None` when it isn't playing or has ended.
    pub fn position(&self) -> Option<f64> {
        let player = self.playing_player()?;
        Some(self.started_at + player.get_pos().as_secs_f64() * 1000.0)
    }

    /// The player, while it still has the song to play.
    fn playing_player(&self) -> Option<&Player> {
        self.player.as_ref().filter(|player| !player.empty())
    }
}

fn open_decoder(path: &Path) -> Option<Decoder<BufReader<File>>> {
    // Unlike `Decoder::new`, this tells it the file's length, which seeking
    // needs.
    Decoder::try_from(File::open(path).ok()?).ok()
}

/// `ms` as a duration, nothing when it is negative.
fn ms_to_duration(ms: f64) -> Duration {
    Duration::from_secs_f64(ms.max(0.0) / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const RATE: u32 = 44100;

    /// A mono, 16-bit WAV of silence.
    fn silent_wav(seconds: u32) -> Vec<u8> {
        let data_len = RATE * seconds * 2;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + data_len).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes()); // PCM
        wav.extend(1u16.to_le_bytes()); // one channel
        wav.extend(RATE.to_le_bytes());
        wav.extend((RATE * 2).to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(data_len.to_le_bytes());
        wav.resize(wav.len() + data_len as usize, 0);
        wav
    }

    fn file_with(bytes: &[u8], name: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::File::create(&path)
            .unwrap()
            .write_all(bytes)
            .unwrap();
        (dir, path)
    }

    /// Pulls `ms` of sound through the player, as the speakers would.
    fn listen(output: &mut impl Iterator<Item = f32>, ms: u32) {
        let samples = RATE * ms / 1000;
        assert_eq!(output.take(samples as usize).count(), samples as usize);
    }

    #[test]
    fn an_undecodable_song_is_none() {
        let (_dir, path) = file_with(&[0x13; 4096], "audio.mp3");
        assert!(Song::open(&path).is_none());
    }

    #[test]
    fn a_missing_song_is_none() {
        assert!(Song::open(Path::new("/nowhere/audio.mp3")).is_none());
    }

    #[test]
    fn a_tiny_wav_song_opens_and_reports_its_position() {
        let (_dir, path) = file_with(&silent_wav(2), "audio.wav");
        let mut song = Song::open(&path).expect("a song");
        let (player, mut output) = Player::new();
        song.play_on(player, 500.0, 1.0);
        listen(&mut output, 500);
        let position = song.position().expect("playing");
        assert!((position - 1000.0).abs() <= 10.0, "at {position}");
    }

    #[test]
    fn a_song_started_before_zero_waits_for_it() {
        let (_dir, path) = file_with(&silent_wav(2), "audio.wav");
        let mut song = Song::open(&path).expect("a song");
        let (player, mut output) = Player::new();
        song.play_on(player, -300.0, 1.0);
        listen(&mut output, 500);
        let position = song.position().expect("playing");
        assert!((position - 200.0).abs() <= 10.0, "at {position}");
    }

    #[test]
    fn a_paused_song_keeps_its_position() {
        let (_dir, path) = file_with(&silent_wav(2), "audio.wav");
        let mut song = Song::open(&path).expect("a song");
        let (player, mut output) = Player::new();
        song.play_on(player, 0.0, 1.0);
        listen(&mut output, 200);
        song.pause();
        let paused_at = song.position().expect("paused");
        listen(&mut output, 300);
        assert!(!song.is_playing());
        assert!((song.position().unwrap() - paused_at).abs() <= 10.0);
    }

    #[test]
    fn a_resumed_song_goes_on_from_where_it_paused() {
        let (_dir, path) = file_with(&silent_wav(2), "audio.wav");
        let mut song = Song::open(&path).expect("a song");
        let (player, mut output) = Player::new();
        song.play_on(player, 0.0, 1.0);
        listen(&mut output, 200);
        song.pause();
        listen(&mut output, 300);
        song.resume();
        listen(&mut output, 200);
        assert!(song.is_playing());
        assert!((song.position().unwrap() - 400.0).abs() <= 10.0);
    }

    #[test]
    fn a_stopped_song_has_no_position() {
        let (_dir, path) = file_with(&silent_wav(2), "audio.wav");
        let mut song = Song::open(&path).expect("a song");
        let (player, mut output) = Player::new();
        song.play_on(player, 0.0, 1.0);
        listen(&mut output, 100);
        song.stop();
        assert_eq!(song.position(), None);
    }

    #[test]
    fn a_finished_song_has_no_position() {
        let (_dir, path) = file_with(&silent_wav(1), "audio.wav");
        let mut song = Song::open(&path).expect("a song");
        let (player, mut output) = Player::new();
        song.play_on(player, 900.0, 1.0);
        listen(&mut output, 200);
        assert_eq!(song.position(), None);
    }

    /// Resident memory of this process, in MB.
    fn resident_mb() -> f64 {
        let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
        let pages: f64 = statm
            .split_whitespace()
            .nth(1)
            .and_then(|p| p.parse().ok())
            .unwrap_or(0.0);
        pages * 4096.0 / 1_000_000.0
    }

    /// Run with `SONG=<path> cargo test --release song_timings -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "needs a song from SONG"]
    fn song_timings() {
        let path = PathBuf::from(std::env::var("SONG").expect("SONG set"));
        let started = std::time::Instant::now();
        let mut song = Song::open(&path).expect("a song");
        println!("open: {:.2} ms", started.elapsed().as_secs_f64() * 1000.0);

        let (player, mut output) = Player::new();
        let started = std::time::Instant::now();
        song.play_on(player, 60_000.0, 1.0);
        println!(
            "seek to 60 s: {:.2} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );

        let before = resident_mb();
        // 30 s of stereo at 48 kHz at most, pulled as fast as it decodes.
        let pulled = output.by_ref().take(48_000 * 2 * 30).count();
        let position = song.position().unwrap_or(f64::NAN);
        println!(
            "played {pulled} samples to {position:.0} ms; RSS {before:.1} -> {:.1} MB",
            resident_mb()
        );
    }

    #[test]
    fn a_song_can_move_to_another_thread() {
        fn is_send<T: Send>() {}
        is_send::<Song>();
    }
}
