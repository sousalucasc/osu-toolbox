//! Plays the sounds of a skin.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use rayon::prelude::*;
use rodio::buffer::SamplesBuffer;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use crate::osu::beatmap::SampleSet;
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
/// Every sound of a set: [`KINDS`], which have buttons, then the ones only
/// gameplay plays.
const SET_SOUNDS: [&str; 7] = [
    KINDS[0].1,
    KINDS[1].1,
    KINDS[2].1,
    KINDS[3].1,
    KINDS[4].1,
    KINDS[5].1,
    "sliderwhistle",
];
/// The sounds of no set, after the sets' ones: the combo break, then the
/// spinner's.
const OTHERS: [&str; 3] = ["combobreak", "spinnerspin", "spinnerbonus"];

/// A sound of a set, in the order of [`SET_SOUNDS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetSound {
    Normal,
    Whistle,
    Finish,
    Clap,
    Tick,
    Slide,
    /// Loops next to the slide on a slider with a whistle.
    SlideWhistle,
}

/// The spinner's sounds, which are of no set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpinnerSound {
    /// Loops while the spinner turns.
    Spin,
    /// Every spin past what the spinner needs.
    Bonus,
}

/// The longest sound worth keeping, in seconds. Some skins have whole songs.
const LONGEST: f32 = 8.0;

/// A sound of [`SETS`] and [`KINDS`] (or the rest of a set's sounds, past
/// them), or the combo break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sample {
    Set(usize, usize),
    ComboBreak,
}

impl Sample {
    pub const HIT: Sample = Sample::Set(0, 0);
    pub const TICK: Sample = Sample::Set(0, 4);
    pub const SLIDE: Sample = Sample::Set(0, 5);

    /// `sound` in a map's sample set.
    pub fn of(set: SampleSet, sound: SetSound) -> Self {
        Sample::Set(set_index(set), sound as usize)
    }

    fn index(self) -> usize {
        match self {
            Sample::Set(set, kind) => set * SET_SOUNDS.len() + kind,
            Sample::ComboBreak => SETS.len() * SET_SOUNDS.len(),
        }
    }
}

impl SpinnerSound {
    fn index(self) -> usize {
        let after_combo_break = Sample::ComboBreak.index() + 1;
        match self {
            SpinnerSound::Spin => after_combo_break,
            SpinnerSound::Bonus => after_combo_break + 1,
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
pub struct SoundBank {
    /// The sets' sounds, then [`OTHERS`].
    clips: Vec<Clip>,
    /// Whether the normal sound plays under a whistle, finish or clap
    /// (skin.ini's `LayeredHitSounds`, on by default).
    // The gameplay preview reads this from Phase 5 on.
    #[cfg_attr(not(test), allow(dead_code))]
    pub layered: bool,
}

impl SoundBank {
    /// The spinner's sounds come from the hitsounds' skin too: the mix has no
    /// part of its own for them.
    pub fn load(hitsounds: &Skin, combo_break: &Skin) -> Self {
        let mut names: Vec<String> = Vec::new();
        for (_, set) in SETS {
            names.extend(SET_SOUNDS.map(|sound| format!("{set}-{sound}")));
        }
        names.extend(OTHERS.map(String::from));
        let load = |name: &String| {
            let skin = match name.as_str() {
                "combobreak" => combo_break,
                _ => hitsounds,
            };
            skin.sound(name).map_or(Clip::Missing, |path| decode(&path))
        };
        Self {
            clips: names.par_iter().map(load).collect(),
            layered: is_layered(hitsounds),
        }
    }

    pub fn clip(&self, sample: Sample) -> &Clip {
        &self.clips[sample.index()]
    }

    // Only `hitsounds::play_cue` plays these, and tests don't open speakers.
    #[allow(dead_code)]
    pub fn spinner(&self, sound: SpinnerSound) -> Option<&SamplesBuffer> {
        ready(&self.clips[sound.index()])
    }

    /// The hitsound of `kind` (an index into [`KINDS`]) in a map's sample set.
    // The gameplay preview uses this from Phase 5 on.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn hit(&self, set: SampleSet, kind: usize) -> Option<&SamplesBuffer> {
        self.get(Sample::Set(set_index(set), kind))
    }

    pub fn get(&self, sample: Sample) -> Option<&SamplesBuffer> {
        ready(self.clip(sample))
    }
}

fn ready(clip: &Clip) -> Option<&SamplesBuffer> {
    match clip {
        Clip::Ready(sound) => Some(sound),
        _ => None,
    }
}

/// skin.ini's `LayeredHitSounds`: only "0" turns it off.
fn is_layered(skin: &Skin) -> bool {
    skin.setting("LayeredHitSounds").map(str::trim) != Some("0")
}

/// Where a sample set sits in [`SETS`].
// The gameplay preview uses this from Phase 5 on.
#[cfg_attr(not(test), allow(dead_code))]
fn set_index(set: SampleSet) -> usize {
    match set {
        SampleSet::Normal => 0,
        SampleSet::Soft => 1,
        SampleSet::Drum => 2,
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
    /// The slide and, on a slider with a whistle, the whistle's slide.
    slide: Vec<Player>,
    /// Only held: dropping it stops the loop. Used from Phase 5 on.
    #[allow(dead_code)]
    spin: Option<Player>,
}

impl Speakers {
    /// `volume` goes from 0 to 1. `None` if there is nowhere to play.
    pub fn open(volume: f32) -> Option<Self> {
        let mut device = DeviceSinkBuilder::open_default_sink().ok()?;
        device.log_on_drop(false);
        Some(Self {
            device,
            volume,
            slide: Vec::new(),
            spin: None,
        })
    }

    pub fn play(&self, sound: &SamplesBuffer) {
        self.play_at_volume(sound, 1.0);
    }

    /// Plays a sound at `volume` (0 to 1) of the effect volume, as a hitsound
    /// at its timing point's volume.
    // The gameplay preview uses this from Phase 5 on. Tests don't open speakers.
    #[allow(dead_code)]
    pub fn play_at_volume(&self, sound: &SamplesBuffer, volume: f32) {
        let loudness = self.volume * volume;
        self.device.mixer().add(sound.clone().amplify(loudness));
    }

    /// Plays anything else, on top of what is playing.
    pub fn mix(&self, sound: impl Source + Send + 'static) {
        self.device.mixer().add(sound.amplify(self.volume));
    }

    /// A player of its own, for something to pause and seek, such as a song.
    /// Its volume is set by the caller: the effect volume doesn't apply.
    // The gameplay preview uses this from Phase 5 on. Tests don't open speakers.
    #[allow(dead_code)]
    pub fn new_player(&self) -> Player {
        Player::connect_new(self.device.mixer())
    }

    /// The sound that goes on while a slider is followed.
    pub fn start_slide(&mut self, sound: &SamplesBuffer) {
        self.start_slide_at_volume(&[sound], 1.0);
    }

    /// Like [`Speakers::start_slide`], with every sound in `sounds` looping
    /// together, at `volume` of the effect volume.
    // The gameplay preview uses this from Phase 5 on. Tests don't open speakers.
    #[allow(dead_code)]
    pub fn start_slide_at_volume(&mut self, sounds: &[&SamplesBuffer], volume: f32) {
        self.slide = sounds
            .iter()
            .map(|sound| self.looping(sound, volume))
            .collect();
    }

    /// Dropping the players silences them.
    pub fn stop_slide(&mut self) {
        self.slide.clear();
    }

    /// The sound that goes on while a spinner spins, next to any slide. Asked
    /// again while it is on, it goes on as it was rather than start over.
    // The gameplay preview uses this from Phase 5 on. Tests don't open speakers.
    #[allow(dead_code)]
    pub fn start_spin(&mut self, sound: &SamplesBuffer, volume: f32) {
        if self.spin.is_none() {
            self.spin = Some(self.looping(sound, volume));
        }
    }

    // The gameplay preview uses this from Phase 5 on. Tests don't open speakers.
    #[allow(dead_code)]
    pub fn stop_spin(&mut self) {
        self.spin = None;
    }

    fn looping(&self, sound: &SamplesBuffer, volume: f32) -> Player {
        let player = Player::connect_new(self.device.mixer());
        let loudness = self.volume * volume;
        player.append(sound.clone().amplify(loudness).repeat_infinite());
        player
    }
}

/// An osu! volume setting from 0 to 1. Full when it isn't set.
fn volume_option(osu_dir: &Path, key: &str) -> f32 {
    install::option(osu_dir, key)
        .and_then(|v| v.parse().ok())
        .map_or(1.0, |v: f32| (v / 100.0).clamp(0.0, 1.0))
}

/// How loud osu! plays effects for this player, from 0 to 1.
pub fn effect_volume(osu_dir: &Path) -> f32 {
    volume_option(osu_dir, "VolumeUniversal") * volume_option(osu_dir, "VolumeEffect")
}

/// How loud osu! plays songs for this player, from 0 to 1.
// The gameplay preview uses this from Phase 5 on.
#[cfg_attr(not(test), allow(dead_code))]
pub fn music_volume(osu_dir: &Path) -> f32 {
    volume_option(osu_dir, "VolumeUniversal") * volume_option(osu_dir, "VolumeMusic")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sample_has_its_own_place() {
        let mut places: Vec<_> = (0..SETS.len())
            .flat_map(|set| (0..SET_SOUNDS.len()).map(move |kind| Sample::Set(set, kind).index()))
            .collect();
        places.push(Sample::ComboBreak.index());
        places.push(SpinnerSound::Spin.index());
        places.push(SpinnerSound::Bonus.index());
        assert_eq!(places, (0..24).collect::<Vec<_>>());
    }

    fn bank_of_distinct_sounds() -> SoundBank {
        let one = 1.try_into().unwrap();
        let rate = 44100.try_into().unwrap();
        let clips = (0..SETS.len() * SET_SOUNDS.len() + OTHERS.len())
            .map(|i| Clip::Ready(SamplesBuffer::new(one, rate, vec![0.0; i + 1])))
            .collect();
        SoundBank {
            clips,
            layered: true,
        }
    }

    #[test]
    fn set_sounds_name_their_files() {
        assert_eq!(SET_SOUNDS[SetSound::Slide as usize], "sliderslide");
        assert_eq!(SET_SOUNDS[SetSound::SlideWhistle as usize], "sliderwhistle");
        assert_eq!(
            Sample::of(SampleSet::Drum, SetSound::Clap),
            Sample::Set(2, 3)
        );
    }

    #[test]
    fn layered_hitsounds_are_on_unless_the_skin_turns_them_off() {
        let dir = tempfile::tempdir().unwrap();
        for (name, ini) in [("On", ""), ("Off", "[General]\nLayeredHitSounds: 0\n")] {
            let skin = dir.path().join("Skins").join(name);
            std::fs::create_dir_all(&skin).unwrap();
            std::fs::write(skin.join("skin.ini"), ini).unwrap();
        }
        let skins = crate::osu::skin::list(dir.path()).unwrap();
        for skin in &skins {
            let bank = SoundBank::load(skin, skin);
            assert_eq!(bank.layered, skin.name == "On", "{}", skin.name);
        }
        assert_eq!(skins.len(), 2);
    }

    #[test]
    fn hitsounds_are_picked_by_set_and_kind() {
        let bank = bank_of_distinct_sounds();
        let picks = [
            (SampleSet::Normal, 0, Sample::HIT),
            (SampleSet::Soft, 3, Sample::Set(1, 3)),
            (SampleSet::Drum, 4, Sample::Set(2, 4)),
        ];
        for (set, kind, sample) in picks {
            let picked = bank.hit(set, kind).expect("a sound");
            let wanted = bank.get(sample).expect("a sound");
            assert!(std::ptr::eq(picked, wanted), "{set:?} {kind}");
        }
    }

    #[test]
    fn music_volume_is_universal_times_music() {
        let dir = tempfile::tempdir().unwrap();
        // Named the way both platforms look for the player's options.
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "tester".into());
        let cfg = "VolumeUniversal = 50\nVolumeEffect = 20\nVolumeMusic = 80\n";
        std::fs::write(dir.path().join(format!("osu!.{user}.cfg")), cfg).unwrap();
        assert!((music_volume(dir.path()) - 0.4).abs() < 1e-6);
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
            let count = |wanted: fn(&Clip) -> bool| bank.clips.iter().filter(|c| wanted(c)).count();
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
