//! The sounds of holding a button that deletes something, in the style of
//! osu!lazer: quick ticks that get higher and louder, then a dry double snap. They
//! are made here, note by note, not taken from the game.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rodio::buffer::SamplesBuffer;
use rodio::{ChannelCount, SampleRate, Source};

const RATE: u32 = 48_000;
/// From one tick to the next, in seconds.
const TICK_EVERY: f32 = 0.04;
/// How long a tick can be heard, in seconds.
const TICK_LENGTH: f32 = 0.06;
/// The first tick is this loud, and the last one is at full loudness.
const QUIETEST: f32 = 0.25;
const TICK_LOUDNESS: f32 = 0.38;
/// How long the snaps at the end can be heard, in seconds.
const SNAPS_LENGTH: f32 = 0.22;
/// How high each snap is, in Hz, when it starts and how loud it is.
const SNAPS: [(f32, f32, f32); 2] = [(1_500.0, 0.0, 0.7), (2_200.0, 0.05, 1.0)];

/// Keeps the ticks coming. Dropping it stops them.
pub struct Hold(Arc<AtomicBool>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Ticks that reach their highest after `time`, and what keeps them coming.
pub fn ticks(time: Duration) -> (Hold, Ticks) {
    let released = Arc::new(AtomicBool::new(false));
    let ticks = Ticks {
        released: released.clone(),
        seconds: time.as_secs_f32(),
        frame: 0,
        tick: None,
    };
    (Hold(released), ticks)
}

pub struct Ticks {
    released: Arc<AtomicBool>,
    seconds: f32,
    frame: u32,
    /// Where the current tick started, and how far the hold was then.
    tick: Option<(u32, f32)>,
}

impl Iterator for Ticks {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let at = self.frame as f32 / RATE as f32;
        let every = (TICK_EVERY * RATE as f32) as u32;
        let more = at < self.seconds && !self.released.load(Ordering::Relaxed);
        if more && self.frame.is_multiple_of(every) {
            self.tick = Some((self.frame, at / self.seconds));
        }
        let (start, done) = self.tick?;
        let since = (self.frame - start) as f32 / RATE as f32;
        if !more && since > TICK_LENGTH {
            return None;
        }
        self.frame += 1;
        let loud = QUIETEST + (1.0 - QUIETEST) * done;
        // Up to twice as high, as if a recording was played faster.
        Some(tick(since * (1.0 + done)) * loud * TICK_LOUDNESS)
    }
}

/// A short, dry knock, `t` seconds after it starts.
fn tick(t: f32) -> f32 {
    let body = (TAU * (620.0 * t + 6.0 * (1.0 - (-t * 220.0).exp()) / TAU)).sin();
    let edge = (TAU * 2_350.0 * t).sin() * (-t * 420.0).exp();
    let come_in = (t / 0.0006).min(1.0);
    (body * (-t * 130.0).exp() + 0.35 * edge) * come_in
}

impl Source for Ticks {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::MIN
    }

    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).unwrap_or(SampleRate::MIN)
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// The two snaps at the end, when there is no way back.
pub fn done() -> SamplesBuffer {
    SamplesBuffer::new(
        ChannelCount::MIN,
        SampleRate::new(RATE).unwrap_or(SampleRate::MIN),
        snaps(),
    )
}

/// Dry and high, over a short hiss, with nothing low in them.
fn snaps() -> Vec<f32> {
    // Always the same noise, so it always sounds the same.
    let (mut noise, mut before) = (0x2f6e_2b1d_u32, 0.0);
    let frames = (SNAPS_LENGTH * RATE as f32) as u32;
    let sample = |frame: u32| {
        let t = frame as f32 / RATE as f32;
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        let white = noise as f32 / u32::MAX as f32 * 2.0 - 1.0;
        // The difference from one sample to the next keeps only what is high.
        let hiss = (white - before) * (-t * 110.0).exp() * (t / 0.0005).min(1.0);
        before = white;
        let snaps: f32 = SNAPS
            .iter()
            .map(|(hertz, start, loud)| snap(*hertz, t - start) * loud)
            .sum();
        let end = ((SNAPS_LENGTH - t) / 0.05).min(1.0);
        (0.42 * snaps + 0.1 * hiss) * end
    };
    (0..frames).map(sample).collect()
}

fn snap(hertz: f32, t: f32) -> f32 {
    if t < 0.0 {
        return 0.0;
    }
    let body = (TAU * hertz * t).sin() * (-t * 90.0).exp();
    let edge = (TAU * hertz * 2.6 * t).sin() * (-t * 160.0).exp();
    (body + 0.35 * edge) * (t / 0.0008).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How often the wave goes from below to above zero in a second.
    fn heard_pitch(samples: &[f32]) -> f32 {
        let crossings = samples.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0);
        crossings.count() as f32 * RATE as f32 / samples.len() as f32
    }

    fn loudest(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |most, s| s.abs().max(most))
    }

    #[test]
    fn ticks_get_higher_and_louder_until_let_go() {
        let (hold, mut ticks) = ticks(Duration::from_secs(1));
        let samples: Vec<f32> = ticks.by_ref().take(RATE as usize * 9 / 10).collect();
        let every = (TICK_EVERY * RATE as f32) as usize;
        let each: Vec<&[f32]> = samples.chunks_exact(every).collect();
        assert!(each
            .windows(2)
            .all(|pair| loudest(pair[1]) > loudest(pair[0])));
        let (first, last) = (heard_pitch(each[0]), heard_pitch(each[each.len() - 1]));
        assert!(last > first * 1.6, "{first} Hz, then {last} Hz");

        // The tick that was playing ends, and no other starts.
        drop(hold);
        assert!(ticks.count() <= (TICK_LENGTH * RATE as f32) as usize + 1);
    }

    #[test]
    fn ticks_stop_by_themselves_at_the_end() {
        let (_hold, ticks) = ticks(Duration::from_millis(400));
        let longest = (0.4 + TICK_LENGTH) * RATE as f32;
        assert!(ticks.count() <= longest as usize + 1);
    }

    #[test]
    fn nothing_is_too_loud_or_cut_short() {
        let (_hold, ticks) = ticks(Duration::from_millis(400));
        assert!(loudest(&ticks.collect::<Vec<_>>()) < 0.6);
        let snaps = snaps();
        assert!((0.25..0.6).contains(&loudest(&snaps)));
        assert!(snaps[0].abs() < 0.01 && snaps[snaps.len() - 1].abs() < 0.01);
    }

    #[test]
    fn the_end_has_no_bass() {
        // What is left after a filter that only lets low sounds through.
        let mut low = [0.0; 3];
        let step = 1.0 - (-TAU * 200.0 / RATE as f32).exp();
        let bass = snaps().into_iter().map(|sample| {
            let mut input = sample;
            for stage in &mut low {
                *stage += (input - *stage) * step;
                input = *stage;
            }
            input
        });
        assert!(loudest(&bass.collect::<Vec<_>>()) < 0.02);
    }
}
