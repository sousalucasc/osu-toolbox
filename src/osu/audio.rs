//! Changes the speed of a beatmap's song.

use std::fs::File;
use std::io::{self, Write};
use std::num::{NonZeroU32, NonZeroU8};
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use timestretch::{Parameters, PitchRatio, RatioConstraint, SessionConfig, TempoRate};
use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoderBuilder};

/// About 160 kbps.
const QUALITY: f32 = 0.5;
/// Samples encoded at a time, for each channel.
const BLOCK: usize = 4096;

struct Song {
    /// One sample of each channel at a time.
    samples: Vec<f32>,
    sample_rate: u32,
    channels: usize,
}

/// Writes the song to `output` as Ogg Vorbis, `rate` times faster and with its
/// frequencies multiplied by `pitch`.
pub fn change_speed(song: &Path, output: impl Write, rate: f64, pitch: f64) -> io::Result<()> {
    let mut song = decode(song)?;
    let config = SessionConfig {
        source_sample_rate: song.sample_rate,
        output_sample_rate: song.sample_rate,
        channels: song.channels,
        parameters: Parameters {
            tempo: TempoRate::new(rate).map_err(failed)?,
            pitch: PitchRatio::new(pitch).map_err(failed)?,
            // The song must not drift away from the beatmap.
            constraint: RatioConstraint::PreserveDuration,
        },
        ..Default::default()
    };
    song.samples = timestretch::render(&song.samples, config)
        .map_err(failed)?
        .samples;
    encode(&song, output)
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

fn encode(song: &Song, output: impl Write) -> io::Result<()> {
    let sample_rate = NonZeroU32::new(song.sample_rate).ok_or_else(|| failed("no sample rate"))?;
    let channels = NonZeroU8::new(song.channels as u8).ok_or_else(|| failed("no channels"))?;
    let mut builder = VorbisEncoderBuilder::new_with_serial(sample_rate, channels, output, 1);
    builder.bitrate_management_strategy(VorbisBitrateManagementStrategy::QualityVbr {
        target_quality: QUALITY,
    });
    let mut encoder = builder.build().map_err(failed)?;
    for block in song.samples.chunks(BLOCK * song.channels) {
        let planar: Vec<Vec<f32>> = (0..song.channels)
            .map(|c| {
                block
                    .iter()
                    .skip(c)
                    .step_by(song.channels)
                    .copied()
                    .collect()
            })
            .collect();
        encoder.encode_audio_block(&planar).map_err(failed)?;
    }
    encoder.finish().map_err(failed)?;
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const RATE: usize = 44_100;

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
        encode(&song, &mut file).unwrap();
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

    #[test]
    fn the_new_song_is_in_time() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-audio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (song, out) = (dir.join("song.ogg"), dir.join("out.ogg"));
        std::fs::write(&song, clicks()).unwrap();
        assert_eq!(starts(&song).len(), 3);
        for (rate, pitch) in [
            (0.75, 1.0),
            (0.8, 1.2),
            (1.25, 1.0),
            (1.25, 1.25),
            (2.0, 2.0),
        ] {
            change_speed(&song, File::create(&out).unwrap(), rate, pitch).unwrap();
            let starts = starts(&out);
            assert_eq!(starts.len(), 3, "{rate}x: {starts:?}");
            for (start, second) in starts.iter().zip(1..) {
                let expected = f64::from(second) * 1000.0 / rate;
                assert!((start - expected).abs() < 5.0, "{rate}x: {starts:?}");
            }
        }
        std::fs::write(&song, "not a song").unwrap();
        assert!(change_speed(&song, io::sink(), 1.5, 1.0).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
