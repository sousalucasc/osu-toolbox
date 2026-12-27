//! Changes the speed and the pitch of raw audio.

use std::collections::BTreeMap;
use std::io;
use std::sync::mpsc;

use timestretch::{Parameters, PitchRatio, RatioConstraint, SessionConfig, TempoRate};

/// How long each part of a song is, in seconds. Every part is stretched on
/// its own, on any core that is free.
const PART_SECONDS: usize = 10;
/// How far a cut between two parts may move to find a quiet place, in
/// milliseconds.
const SEARCH_MS: usize = 1000;
/// How long a quiet place is, in milliseconds.
const QUIET_MS: usize = 100;
/// How far apart the places looked at are, in milliseconds.
const QUIET_STEP_MS: usize = 10;
/// Each part is stretched with this much of its neighbours on both sides, in
/// milliseconds, so that the stretcher is warmed up where the cut is.
const MARGIN_MS: usize = 1000;
/// How long one part fades into the next, in milliseconds.
const FADE_MS: usize = 40;

/// Receives the new audio a block at a time, one sample of each channel after
/// the other.
pub type Sink<'a> = &'a mut dyn FnMut(&[f32]) -> io::Result<()>;

/// Something that can change how fast audio plays, and how high it sounds.
pub trait Stretcher {
    /// Hands `sink` the audio of `samples` (one sample of each channel at a
    /// time), `rate` times faster and with its frequencies multiplied by
    /// `pitch`. The sink gets exactly `frames / rate` frames, rounded, so the
    /// song stays on the beatmap.
    fn stretch(
        &self,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
        rate: f64,
        pitch: f64,
        sink: Sink,
    ) -> io::Result<()>;
}

/// Cuts the song at quiet places, stretches the parts at the same time and
/// fades them back into each other.
///
/// The stretching is `timestretch`, which keeps the start of every beat sharp.
/// A smoother stretcher (Signalsmith Stretch) smears beats by tens of
/// milliseconds on real songs, which is far too much for a rhythm game.
pub struct PartsStretcher;

impl Stretcher for PartsStretcher {
    fn stretch(
        &self,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
        rate: f64,
        pitch: f64,
        sink: Sink,
    ) -> io::Result<()> {
        let song = Song {
            samples,
            channels,
            sample_rate,
        };
        let cuts = song.cuts();
        let new_cuts: Vec<usize> = cuts.iter().map(|&cut| moved(cut, rate)).collect();
        let mut joiner = Joiner::new(sink, channels, song.frames_in_ms(FADE_MS));
        rayon::in_place_scope(|scope| {
            let (done, finished) = mpsc::channel();
            for (number, edges) in cuts.windows(2).enumerate() {
                let done = done.clone();
                let (from, to) = (edges[0], edges[1]);
                scope.spawn(move |_| {
                    let _ = done.send((number, song.stretch_part(from, to, rate, pitch)));
                });
            }
            drop(done);
            let mut waiting = BTreeMap::new();
            let mut next = 0;
            for (number, part) in finished {
                waiting.insert(number, part?);
                while let Some(part) = waiting.remove(&next) {
                    let last = next + 2 == new_cuts.len();
                    joiner.add(part, (new_cuts[next], new_cuts[next + 1]), next == 0, last)?;
                    next += 1;
                }
            }
            Ok(())
        })
    }
}

/// Where a frame of the song ends up when it is `rate` times faster.
fn moved(frame: usize, rate: f64) -> usize {
    (frame as f64 / rate).round() as usize
}

#[derive(Clone, Copy)]
struct Song<'a> {
    /// One sample of each channel at a time.
    samples: &'a [f32],
    channels: usize,
    sample_rate: u32,
}

impl Song<'_> {
    fn frames(&self) -> usize {
        self.samples.len() / self.channels
    }

    fn frames_in_ms(&self, ms: usize) -> usize {
        ms * self.sample_rate as usize / 1000
    }

    /// The frames where the parts begin and end, in order.
    fn cuts(&self) -> Vec<usize> {
        let part = PART_SECONDS * self.sample_rate as usize;
        let mut cuts = vec![0];
        let mut place = part;
        while place + part / 2 < self.frames() {
            cuts.push(self.quietest_near(place));
            place += part;
        }
        cuts.push(self.frames());
        cuts
    }

    /// The frame within reach of `place` with the least sound around it.
    fn quietest_near(&self, place: usize) -> usize {
        let quiet = self.frames_in_ms(QUIET_MS);
        let first = place
            .saturating_sub(self.frames_in_ms(SEARCH_MS))
            .max(quiet / 2);
        let last = (place + self.frames_in_ms(SEARCH_MS)).min(self.frames() - quiet / 2);
        let step = self.frames_in_ms(QUIET_STEP_MS);
        (first..=last)
            .step_by(step)
            .min_by(|&a, &b| {
                self.energy_around(a, quiet)
                    .total_cmp(&self.energy_around(b, quiet))
            })
            .unwrap_or(place)
    }

    fn energy_around(&self, frame: usize, length: usize) -> f32 {
        let start = (frame - length / 2) * self.channels;
        let end = (frame + length / 2) * self.channels;
        self.samples[start..end].iter().map(|s| s * s).sum()
    }

    /// The new audio for the frames from `from` to `to`, with some of what
    /// lies around them.
    fn stretch_part(&self, from: usize, to: usize, rate: f64, pitch: f64) -> io::Result<Part> {
        let margin = self.frames_in_ms(MARGIN_MS);
        let start = from.saturating_sub(margin);
        let end = (to + margin).min(self.frames());
        let config = SessionConfig {
            source_sample_rate: self.sample_rate,
            output_sample_rate: self.sample_rate,
            channels: self.channels,
            parameters: Parameters {
                tempo: TempoRate::new(rate).map_err(failed)?,
                pitch: PitchRatio::new(pitch).map_err(failed)?,
                // The song must not drift away from the beatmap.
                constraint: RatioConstraint::PreserveDuration,
            },
            ..Default::default()
        };
        let stretched = timestretch::render(
            &self.samples[start * self.channels..end * self.channels],
            config,
        )
        .map_err(failed)?;
        Ok(Part {
            first_frame: moved(start, rate),
            samples: stretched.samples,
            channels: self.channels,
        })
    }
}

fn failed(error: impl ToString) -> io::Error {
    io::Error::other(error.to_string())
}

/// A stretched piece of the song.
struct Part {
    /// Where its first frame belongs in the new song.
    first_frame: usize,
    samples: Vec<f32>,
    channels: usize,
}

impl Part {
    /// The samples of the new song's frames from `from` to `to`. Frames the
    /// part does not reach are silent.
    fn frames(&self, from: usize, to: usize) -> Vec<f32> {
        let mut samples = Vec::with_capacity((to - from) * self.channels);
        for frame in from..to {
            for channel in 0..self.channels {
                let index = frame
                    .checked_sub(self.first_frame)
                    .map(|inside| inside * self.channels + channel);
                samples.push(
                    index
                        .and_then(|i| self.samples.get(i))
                        .copied()
                        .unwrap_or(0.0),
                );
            }
        }
        samples
    }
}

/// Puts the stretched parts back together, one after the other.
struct Joiner<'a> {
    sink: Sink<'a>,
    channels: usize,
    /// How many frames one part fades into the next.
    fade: usize,
    previous: Option<Part>,
}

impl<'a> Joiner<'a> {
    fn new(sink: Sink<'a>, channels: usize, fade: usize) -> Self {
        Joiner {
            sink,
            channels,
            fade: fade - fade % 2,
            previous: None,
        }
    }

    /// Adds the next part, which belongs between the new song's frames
    /// `cuts.0` and `cuts.1`.
    fn add(&mut self, part: Part, cuts: (usize, usize), first: bool, last: bool) -> io::Result<()> {
        let half_fade = self.fade / 2;
        let from = if first { 0 } else { cuts.0 + half_fade };
        let to = if last { cuts.1 } else { cuts.1 - half_fade };
        if let Some(previous) = self.previous.take() {
            let fade = self.fade_between(&previous, &part, cuts.0 - half_fade);
            (self.sink)(&fade)?;
        }
        (self.sink)(&part.frames(from, to.max(from)))?;
        self.previous = Some(part);
        Ok(())
    }

    /// The frames where `previous` turns into `next`, starting at `from`.
    fn fade_between(&self, previous: &Part, next: &Part, from: usize) -> Vec<f32> {
        let before = previous.frames(from, from + self.fade);
        let after = next.frames(from, from + self.fade);
        let mut mixed = Vec::with_capacity(before.len());
        for (i, (before, after)) in before.iter().zip(&after).enumerate() {
            let weight = ((i / self.channels) as f32 + 0.5) / self.fade as f32;
            mixed.push(before * (1.0 - weight) + after * weight);
        }
        mixed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    /// One second of a steady tone, the same in both channels.
    fn tone() -> Vec<f32> {
        (0..RATE as usize)
            .flat_map(|i| [(i as f32 * 0.14).sin() * 0.5; 2])
            .collect()
    }

    fn stretched(rate: f64, pitch: f64) -> Vec<f32> {
        let mut audio = Vec::new();
        PartsStretcher
            .stretch(&tone(), 2, RATE, rate, pitch, &mut |block| {
                audio.extend_from_slice(block);
                Ok(())
            })
            .unwrap();
        audio
    }

    fn loudness(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn the_new_audio_has_exactly_the_expected_length() {
        for rate in [0.6, 0.75, 1.0, 1.25, 1.3, 1.4, 2.0] {
            let expected = (f64::from(RATE) / rate).round() as usize;
            assert_eq!(stretched(rate, 1.0).len() / 2, expected, "{rate}x");
        }
    }

    #[test]
    fn a_song_that_starts_at_once_keeps_its_start() {
        let tone_loudness = loudness(&tone()[..2000]);
        for rate in [0.75, 1.25] {
            let audio = stretched(rate, 1.0);
            let start = loudness(&audio[..2000]);
            assert!((start - tone_loudness).abs() < 0.1, "{rate}x: {start}");
        }
    }

    /// Noise hits at irregular times over a tone, like the beats of a song.
    /// Gives the audio and the frame of every hit.
    fn beats(seconds: usize) -> (Vec<f32>, Vec<usize>) {
        let mut random = 7_u64;
        let mut next = move || {
            random = random
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (random >> 40) as f32 / 16_777_216.0
        };
        let frames = seconds * RATE as usize;
        let mut mono: Vec<f32> = (0..frames)
            .map(|i| 0.05 * (i as f32 * 0.03).sin() + 0.03 * (i as f32 * 0.04).sin())
            .collect();
        let mut hits = Vec::new();
        let mut at = RATE as usize / 2;
        while at + RATE as usize / 2 < frames {
            hits.push(at);
            let loudness = 0.6 + 0.2 * next();
            for i in 0..RATE as usize / 20 {
                let fading = (-(i as f32) / (RATE as f32 * 0.004)).exp();
                mono[at + i] += loudness * fading * (next() * 2.0 - 1.0);
            }
            at += (RATE as f32 * (0.2 + 0.5 * next())) as usize;
        }
        (mono.iter().flat_map(|&s| [s, s]).collect(), hits)
    }

    /// The same audio played `rate` times faster the plain way, by picking the
    /// samples in between. Every beat is exactly where it should be.
    fn resampled(samples: &[f32], rate: f64) -> Vec<f32> {
        let frames = samples.len() / 2;
        (0..(frames as f64 / rate) as usize)
            .flat_map(|frame| {
                let at = (frame as f64 * rate) as usize;
                [samples[at * 2], samples[at * 2 + 1]]
            })
            .collect()
    }

    /// How loud the sound is, in decibels, in the ten milliseconds before
    /// each hit. A stretcher that smears the start of a beat makes it louder.
    fn loudness_before_hits(samples: &[f32], hits: &[usize], rate: f64) -> Vec<f64> {
        hits.iter()
            .map(|&hit| {
                let hit = (hit as f64 / rate) as usize;
                let before = hit - RATE as usize * 12 / 1000..hit - RATE as usize * 2 / 1000;
                let energy: f64 = before
                    .clone()
                    .map(|i| f64::from(samples[i * 2] - samples[(i - 1) * 2]).powi(2))
                    .sum();
                10.0 * (energy / before.len() as f64 + 1e-12).log10()
            })
            .collect()
    }

    #[test]
    fn the_start_of_a_beat_stays_sharp() {
        let (audio, hits) = beats(40);
        for rate in [0.6, 0.75, 1.2, 1.3, 1.4] {
            let mut stretched = Vec::new();
            let mut sink = |block: &[f32]| {
                stretched.extend_from_slice(block);
                Ok(())
            };
            PartsStretcher
                .stretch(&audio, 2, RATE, rate, 1.0, &mut sink)
                .unwrap();
            let exact = loudness_before_hits(&resampled(&audio, rate), &hits, rate);
            let mut louder: Vec<f64> = loudness_before_hits(&stretched, &hits, rate)
                .iter()
                .zip(&exact)
                .map(|(stretched, exact)| stretched - exact)
                .collect();
            louder.sort_by(f64::total_cmp);
            let median = louder[louder.len() / 2];
            // Slowing down always smears a bit more. Signalsmith Stretch
            // measured 20 to 25 dB there, and 10 to 12 dB when speeding up.
            let allowed = if rate < 1.0 { 15.0 } else { 6.0 };
            assert!(
                median < allowed,
                "{rate}x: {median:.1} dB louder before the beats"
            );
        }
    }

    #[test]
    fn a_song_in_many_parts_has_exactly_the_expected_length() {
        let (audio, _) = beats(35);
        for rate in [0.75, 1.3] {
            let mut frames = 0;
            let mut sink = |block: &[f32]| {
                frames += block.len() / 2;
                Ok(())
            };
            PartsStretcher
                .stretch(&audio, 2, RATE, rate, 1.0, &mut sink)
                .unwrap();
            assert_eq!(
                frames,
                (35.0 * f64::from(RATE) / rate).round() as usize,
                "{rate}x"
            );
        }
    }
}
