//! Plays the sounds of a skin.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use rayon::prelude::*;
use rodio::buffer::SamplesBuffer;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use crate::osu::install;
use crate::osu::skin::Skin;

pub const SETS: [(&str, &str); 3] = [("Normal", "normal"), ("Soft", "soft"), ("Drum", "drum")];
pub const KINDS: [(&str, &str); 6] = [
    ("Hit", "hitnormal"),
    ("Whistle", "hitwhistle"),
    ("Finish", "hitfinish"),
    ("Clap", "hitclap"),
    ("Tick", "slidertick"),
    ("Slide", "sliderslide"),
];

/// The longest sound worth keeping, in seconds. Some skins have whole songs.
const LONGEST: f32 = 8.0;

/// A sound of [`SETS`] and [`KINDS`], or the combo break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sample {
    Set(usize, usize),
    ComboBreak,
}

impl Sample {
    pub const HIT: Sample = Sample::Set(0, 0);
    pub const TICK: Sample = Sample::Set(0, 4);
    pub const SLIDE: Sample = Sample::Set(0, 5);

    fn index(self) -> usize {
        match self {
            Sample::Set(set, kind) => set * KINDS.len() + kind,
            Sample::ComboBreak => SETS.len() * KINDS.len(),
        }
    }
}

pub enum Clip {
    Ready(SamplesBuffer),
    /// An empty file: how skins turn a sound off.
    Silent,
    /// osu! plays its own.
    Missing,
    /// In a format this app can't read, such as the old GSM one.
    Unreadable,
}

/// The sounds of a skin, ready to play.
pub struct SoundBank(Vec<Clip>);

impl SoundBank {
    pub fn load(hitsounds: &Skin, combo_break: &Skin) -> Self {
        let mut names: Vec<String> = Vec::new();
        for (_, set) in SETS {
            names.extend(KINDS.map(|(_, kind)| format!("{set}-{kind}")));
        }
        names.push("combobreak".into());
        let load = |name: &String| {
            let skin = match name.as_str() {
                "combobreak" => combo_break,
                _ => hitsounds,
            };
            skin.sound(name).map_or(Clip::Missing, |path| decode(&path))
        };
        Self(names.par_iter().map(load).collect())
    }

    pub fn clip(&self, sample: Sample) -> &Clip {
        &self.0[sample.index()]
    }

    pub fn get(&self, sample: Sample) -> Option<&SamplesBuffer> {
        match self.clip(sample) {
            Clip::Ready(sound) => Some(sound),
            _ => None,
        }
    }
}

fn decode(path: &Path) -> Clip {
    // An empty .ogg is still a few KB of headers, and fails to open.
    let is_tiny = || {
        let size = std::fs::metadata(path).map_or(0, |m| m.len());
        size < 100 || (size < 5000 && path.extension().is_some_and(|e| e == "ogg"))
    };
    let decoder = File::open(path)
        .ok()
        .and_then(|file| Decoder::new(BufReader::new(file)).ok());
    let Some(decoder) = decoder else {
        return if is_tiny() {
            Clip::Silent
        } else {
            Clip::Unreadable
        };
    };
    let (channels, rate) = (decoder.channels(), decoder.sample_rate());
    let most = LONGEST * rate.get() as f32 * f32::from(channels.get());
    let samples: Vec<f32> = decoder.take(most as usize).collect();
    if samples.is_empty() {
        return Clip::Silent;
    }
    Clip::Ready(SamplesBuffer::new(channels, rate, samples))
}

/// The speakers. Open only while there is something to play.
pub struct Speakers {
    device: MixerDeviceSink,
    volume: f32,
    slide: Option<Player>,
}

impl Speakers {
    /// `volume` goes from 0 to 1. `None` if there is nowhere to play.
    pub fn open(volume: f32) -> Option<Self> {
        let mut device = DeviceSinkBuilder::open_default_sink().ok()?;
        device.log_on_drop(false);
        Some(Self {
            device,
            volume,
            slide: None,
        })
    }

    pub fn play(&self, sound: &SamplesBuffer) {
        self.device.mixer().add(sound.clone().amplify(self.volume));
    }

    /// Plays anything else, on top of what is playing.
    pub fn mix(&self, sound: impl Source + Send + 'static) {
        self.device.mixer().add(sound.amplify(self.volume));
    }

    /// The sound that goes on while a slider is followed.
    pub fn start_slide(&mut self, sound: &SamplesBuffer) {
        let player = Player::connect_new(self.device.mixer());
        player.append(sound.clone().amplify(self.volume).repeat_infinite());
        self.slide = Some(player);
    }

    /// Dropping the player silences it.
    pub fn stop_slide(&mut self) {
        self.slide = None;
    }
}

/// How loud osu! plays effects for this player, from 0 to 1.
pub fn effect_volume(osu_dir: &Path) -> f32 {
    let percent = |key: &str| -> f32 {
        install::option(osu_dir, key)
            .and_then(|v| v.parse().ok())
            .map_or(1.0, |v: f32| (v / 100.0).clamp(0.0, 1.0))
    };
    percent("VolumeUniversal") * percent("VolumeEffect")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sample_has_its_own_place() {
        let mut places: Vec<_> = (0..SETS.len())
            .flat_map(|set| (0..KINDS.len()).map(move |kind| Sample::Set(set, kind).index()))
            .collect();
        places.push(Sample::ComboBreak.index());
        assert_eq!(places, (0..19).collect::<Vec<_>>());
    }

    #[test]
    #[ignore = "needs osu! installed"]
    fn reads_the_sounds_of_the_real_skins() {
        let dir = install::find().expect("osu! installed");
        println!("volume {}", effect_volume(&dir));
        let mut speakers = Speakers::open(0.0).expect("speakers");
        let silence =
            SamplesBuffer::new(1.try_into().unwrap(), 44100.try_into().unwrap(), [0.0; 64]);
        speakers.play(&silence);
        speakers.start_slide(&silence);
        speakers.stop_slide();
        for skin in crate::osu::skin::list(&dir).unwrap() {
            let started = std::time::Instant::now();
            let bank = SoundBank::load(&skin, &skin);
            let count = |wanted: fn(&Clip) -> bool| bank.0.iter().filter(|c| wanted(c)).count();
            println!(
                "{:45} {:4} ms, {} ready, {} silent, {} missing, {} unreadable",
                skin.name,
                started.elapsed().as_millis(),
                count(|c| matches!(c, Clip::Ready(_))),
                count(|c| matches!(c, Clip::Silent)),
                count(|c| matches!(c, Clip::Missing)),
                count(|c| matches!(c, Clip::Unreadable)),
            );
        }
    }
}
