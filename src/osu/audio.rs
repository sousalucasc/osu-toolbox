//! Changes the speed of a beatmap's song.

use std::fs::File;
use std::io::{self, Write};
use std::num::{NonZeroU32, NonZeroU8};
use std::path::Path;
use std::sync::mpsc;
use std::thread;

use super::stretch::{SignalsmithStretcher, Stretcher};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoderBuilder};

/// About 160 kbps.
const QUALITY: f32 = 0.5;
/// Samples encoded at a time, for each channel.
const BLOCK: usize = 4096;
/// Stretched blocks waiting for the encoder, so the stretcher never runs far
/// ahead of it.
const QUEUED_BLOCKS: usize = 16;

struct Song {
    /// One sample of each channel at a time.
    samples: Vec<f32>,
    sample_rate: u32,
    channels: usize,
}

/// Writes the song to `output` as Ogg Vorbis, `rate` times faster and with its
/// frequencies multiplied by `pitch`.
pub fn change_speed(
    song: &Path,
    output: impl Write + Send,
    rate: f64,
    pitch: f64,
) -> io::Result<()> {
    change_speed_with(&SignalsmithStretcher, song, output, rate, pitch)
}

/// Like [`change_speed`], with the given stretcher. The new song is encoded
/// while it is still being stretched.
fn change_speed_with(
    stretcher: &dyn Stretcher,
    song: &Path,
    output: impl Write + Send,
    rate: f64,
    pitch: f64,
) -> io::Result<()> {
    let song = decode(song)?;
    let (blocks, encoder_blocks) = mpsc::sync_channel::<Vec<f32>>(QUEUED_BLOCKS);
    thread::scope(|scope| {
        let encoding =
            scope.spawn(|| encode_blocks(song.sample_rate, song.channels, output, encoder_blocks));
        let stretched = stretcher.stretch(
            &song.samples,
            song.channels,
            song.sample_rate,
            rate,
            pitch,
            &mut |block| {
                blocks
                    .send(block.to_vec())
                    .map_err(|_| failed("the encoder stopped"))
            },
        );
        drop(blocks);
        let encoded = encoding.join().map_err(|_| failed("the encoder crashed"))?;
        // The encoder's own error is the real one when it stops early.
        encoded?;
        stretched
    })
}

fn failed(error: impl ToString) -> io::Error {
    io::Error::other(error.to_string())
}

fn decode(path: &Path) -> io::Result<Song> {
    let stream = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    // MP3s start with a bit of silence that osu! skips. Keeping it would
    // leave the new song late.
    let options = FormatOptions {
        enable_gapless: true,
        ..Default::default()
    };
    let mut format = symphonia::default::get_probe()
        .format(&Hint::new(), stream, &options, &MetadataOptions::default())
        .map_err(failed)?
        .format;
    let track = format
        .default_track()
        .ok_or_else(|| failed("the song has no sound"))?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(failed)?;

    let mut song = Song {
        samples: Vec::new(),
        sample_rate: 0,
        channels: 0,
    };
    loop {
        let packet = match format.next_packet() {
            Ok(packet) if packet.track_id() == track_id => packet,
            Ok(_) => continue,
            Err(Error::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(failed(e)),
        };
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(Error::DecodeError(_)) => {
                // A damaged part becomes silence, so the rest stays in time.
                let silence = packet.dur() as usize * song.channels;
                song.samples.resize(song.samples.len() + silence, 0.0);
                continue;
            }
            Err(e) => return Err(failed(e)),
        };
        let spec = *decoded.spec();
        let (sample_rate, channels) = (spec.rate, spec.channels.count());
        if song.channels == 0 {
            (song.sample_rate, song.channels) = (sample_rate, channels);
        } else if (song.sample_rate, song.channels) != (sample_rate, channels) {
            return Err(failed("the song changes format halfway"));
        }
        let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        samples.copy_interleaved_ref(decoded);
        song.samples.extend_from_slice(samples.samples());
    }
    if song.samples.is_empty() {
        return Err(failed("the song has no sound"));
    }
    Ok(song)
}

/// Encodes every block that arrives, until the sender is gone.
fn encode_blocks(
    sample_rate: u32,
    channels: usize,
    output: impl Write,
    blocks: mpsc::Receiver<Vec<f32>>,
) -> io::Result<()> {
    let sample_rate = NonZeroU32::new(sample_rate).ok_or_else(|| failed("no sample rate"))?;
    let channel_count = NonZeroU8::new(channels as u8).ok_or_else(|| failed("no channels"))?;
    let mut builder = VorbisEncoderBuilder::new_with_serial(sample_rate, channel_count, output, 1);
    builder.bitrate_management_strategy(VorbisBitrateManagementStrategy::QualityVbr {
        target_quality: QUALITY,
    });
    let mut encoder = builder.build().map_err(failed)?;
    for block in blocks {
        for part in block.chunks(BLOCK * channels) {
            encoder
                .encode_audio_block(split_channels(part, channels))
                .map_err(failed)?;
        }
    }
    encoder.finish().map_err(failed)?;
    Ok(())
}

/// One list of samples for each channel.
fn split_channels(samples: &[f32], channels: usize) -> Vec<Vec<f32>> {
    (0..channels)
        .map(|channel| {
            samples
                .iter()
                .skip(channel)
                .step_by(channels)
                .copied()
                .collect()
        })
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const RATE: usize = 44_100;
    /// How late or early a click may start, in milliseconds.
    const MAX_OFF_MS: f64 = 2.0;

    /// Four seconds with a click at every whole second but the first.
    pub fn clicks() -> Vec<u8> {
        let song = Song {
            samples: (0..4 * RATE)
                .flat_map(|i| {
                    let click = i >= RATE && i % RATE < RATE / 50;
                    let wave = (i as f32 * 0.14).sin() * 0.5;
                    [if click { wave } else { 0.0 }; 2]
                })
                .collect(),
            sample_rate: RATE as u32,
            channels: 2,
        };
        let mut file = Vec::new();
        let (blocks, queued) = mpsc::sync_channel(1);
        blocks.send(song.samples).unwrap();
        drop(blocks);
        encode_blocks(song.sample_rate, song.channels, &mut file, queued).unwrap();
        file
    }

    /// When each click starts, in milliseconds.
    pub fn starts(path: &Path) -> Vec<f64> {
        let song = decode(path).unwrap();
        let mut starts: Vec<f64> = Vec::new();
        for (i, frame) in song.samples.chunks(song.channels).enumerate() {
            let ms = i as f64 * 1000.0 / f64::from(song.sample_rate);
            if frame[0].abs() > 0.2 && starts.last().is_none_or(|last| ms - last > 200.0) {
                starts.push(ms);
            }
        }
        starts
    }

    /// The middle of each click, in milliseconds. Stretching smears the edges
    /// of a click a little, but not where its middle is.
    fn centers(path: &Path) -> Vec<f64> {
        let song = decode(path).unwrap();
        let ms_per_frame = 1000.0 / f64::from(song.sample_rate);
        starts(path)
            .into_iter()
            .map(|start| {
                let first = ((start - 15.0).max(0.0) / ms_per_frame) as usize;
                let last = ((start + 60.0) / ms_per_frame) as usize;
                let (mut weighted, mut energy) = (0.0, 0.0);
                for (i, frame) in song.samples.chunks(song.channels).enumerate() {
                    if (first..last).contains(&i) {
                        weighted += i as f64 * f64::from(frame[0]).powi(2);
                        energy += f64::from(frame[0]).powi(2);
                    }
                }
                weighted / energy * ms_per_frame
            })
            .collect()
    }

    #[test]
    fn the_new_song_is_in_time() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-audio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (song, out) = (dir.join("song.ogg"), dir.join("out.ogg"));
        std::fs::write(&song, clicks()).unwrap();
        assert_eq!(starts(&song).len(), 3);
        let song_frames = decode(&song).unwrap().samples.len() / 2;
        let same_pitch = [0.6, 0.75, 1.2, 1.25, 1.3, 1.4, 2.0].map(|rate| (rate, 1.0));
        for (rate, pitch) in same_pitch.into_iter().chain([(0.75, 0.75), (1.25, 1.25)]) {
            change_speed(&song, File::create(&out).unwrap(), rate, pitch).unwrap();
            assert_eq!(starts(&out).len(), 3, "{rate}x pitch {pitch}");
            let centers = centers(&out);
            for (center, second) in centers.iter().zip(1..) {
                // A click lasts 20 ms.
                let expected = (f64::from(second) * 1000.0 + 10.0) / rate;
                assert!(
                    (center - expected).abs() < MAX_OFF_MS,
                    "{rate}x pitch {pitch}: {centers:?}"
                );
            }
            let frames = decode(&out).unwrap().samples.len() / 2;
            let expected = (song_frames as f64 / rate).round() as usize;
            assert!(
                frames.abs_diff(expected) <= BLOCK,
                "{rate}x pitch {pitch}: {frames} frames instead of {expected}"
            );
        }
        std::fs::write(&song, "not a song").unwrap();
        assert!(change_speed(&song, io::sink(), 1.5, 1.0).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
