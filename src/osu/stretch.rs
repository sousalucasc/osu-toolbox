//! Changes the speed and the pitch of raw audio.

use std::io;

use ssstretch::Stretch;

/// Frames handed to the stretcher at a time, before it changes the speed.
const CHUNK: usize = 8192;
/// The same sound every time, so a song always comes out identical.
const SEED: i64 = 0;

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

/// The phase vocoder of Signalsmith Stretch.
pub struct SignalsmithStretcher;

impl Stretcher for SignalsmithStretcher {
    fn stretch(
        &self,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
        rate: f64,
        pitch: f64,
        sink: Sink,
    ) -> io::Result<()> {
        let frames = samples.len() / channels;
        let new_frames = (frames as f64 / rate).round() as usize;
        let mut stretch = Stretch::with_seed(SEED);
        // The cheaper preset is a third faster than the default one and
        // sounds nearly the same.
        stretch.preset_cheaper(channels as i32, sample_rate as f32);
        stretch.set_transpose_factor(pitch as f32, None);
        let delay_in = stretch.input_latency() as usize;
        let delay_out = stretch.output_latency() as usize;
        if frames < delay_in || new_frames < 2 * delay_out {
            return Err(io::Error::other(
                "the song is too short to change its speed",
            ));
        }

        // The stretcher answers late. It starts as if the song began
        // `delay_in` frames in, and `Output` drops its late start.
        let preroll = planar(samples, channels, 0..delay_in, frames);
        stretch.seek_vec(&preroll, delay_in as i32, frames as f64 / new_frames as f64);
        let mut output = Output::new(sink, channels, delay_out);
        let mut new_block = vec![Vec::new(); channels];
        let mut done = 0;
        while done < frames {
            let end = (done + CHUNK).min(frames);
            let block = planar(samples, channels, delay_in + done..delay_in + end, frames);
            let new_start = done * new_frames / frames;
            let new_end = end * new_frames / frames;
            stretch.process_vec(
                &block,
                (end - done) as i32,
                &mut new_block,
                (new_end - new_start) as i32,
            );
            output.write(&interleaved(&new_block))?;
            done = end;
        }
        stretch.flush_vec(&mut new_block, delay_out as i32);
        output.write(&interleaved(&new_block))
    }
}

/// The frames in `range` of `samples`, one list for each channel. Frames past
/// the end of the song are silent.
fn planar(
    samples: &[f32],
    channels: usize,
    range: std::ops::Range<usize>,
    frames: usize,
) -> Vec<Vec<f32>> {
    (0..channels)
        .map(|channel| {
            range
                .clone()
                .map(|frame| match frame < frames {
                    true => samples[frame * channels + channel],
                    false => 0.0,
                })
                .collect()
        })
        .collect()
}

fn interleaved(planar: &[Vec<f32>]) -> Vec<f32> {
    let frames = planar[0].len();
    let mut samples = Vec::with_capacity(frames * planar.len());
    for frame in 0..frames {
        samples.extend(planar.iter().map(|channel| channel[frame]));
    }
    samples
}

/// Passes the new audio on without the stretcher's late start.
struct Output<'a> {
    sink: Sink<'a>,
    /// How many samples of the late start are still to be dropped.
    to_drop: usize,
}

impl<'a> Output<'a> {
    /// `delay` is how many frames late the stretcher answers.
    fn new(sink: Sink<'a>, channels: usize, delay: usize) -> Self {
        Output {
            sink,
            to_drop: delay * channels,
        }
    }

    fn write(&mut self, block: &[f32]) -> io::Result<()> {
        let dropped = self.to_drop.min(block.len());
        self.to_drop -= dropped;
        match &block[dropped..] {
            [] => Ok(()),
            rest => (self.sink)(rest),
        }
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
        SignalsmithStretcher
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

    #[test]
    fn a_song_too_short_to_stretch_is_refused() {
        let mut sink = |_: &[f32]| Ok(());
        let result = SignalsmithStretcher.stretch(&[0.0; 200], 2, RATE, 1.25, 1.0, &mut sink);
        assert!(result.is_err());
    }
}
