//! Which sounds the game's events make, picked the way osu! stable picks
//! them.
//!
//! - A hit plays the normal sound in its normal set and each addition
//!   (whistle, finish, clap) in its addition set. Under additions the normal
//!   sound plays only if the skin layers them (skin.ini's
//!   `LayeredHitSounds`, on by default; lazer's `LegacySkinTransformer`).
//! - A slider's head, repeats and tail have their own sounds
//!   (`edge_samples`); the tail sounds at the end, only if the end was
//!   followed (lazer's `DrawableSlider.PlaySamples`).
//! - Ticks play `slidertick` in the set of the timing point at their time.
//! - While a slider is followed, `sliderslide` loops in its normal set, with
//!   `sliderwhistle` in its addition set if it has a whistle (lazer's
//!   `HitObject.CreateSlidingSamples`).
//! - `spinnerspin` loops while a spinner turns, `spinnerbonus` plays for each
//!   bonus spin, and the spinner sounds like a hit at its end.
//! - `combobreak` plays when a combo of 20 or more breaks (osu! wiki,
//!   Skinning/Sounds).
//!
//! Anything missed is silent. Custom sample numbers (the map's own sound
//! files) are not played: the preview plays the skin's.

// The stage plays these from Phase 5 on; until then the tests do.
#![cfg_attr(not(test), allow(dead_code))]

use crate::osu::beatmap::SampleSet;

use super::assets::Judgement;
use super::map::{Object, ObjectKind, PlayMap, ResolvedSamples};
use super::play::Event;
use super::sounds::{Sample, SetSound, SoundBank, Speakers, SpinnerSound};

/// A combo at least this long sounds when it breaks.
const COMBO_BREAK_SOUNDS_FROM: u32 = 20;

/// Something to do with the speakers. Volumes are 0..=1 of the effect
/// volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cue {
    Play {
        sample: Sample,
        volume: f32,
    },
    SpinnerBonus {
        volume: f32,
    },
    /// The slide loop in `set`, with the whistle's in its set if there is
    /// one.
    StartSlide {
        set: SampleSet,
        whistle: Option<SampleSet>,
        volume: f32,
    },
    StopSlide,
    /// Keeps the spin loop going: it only starts if it isn't on.
    StartSpin {
        volume: f32,
    },
    StopSpin,
}

/// The sounds `event` makes. `layered` is [`SoundBank::layered`].
pub fn cues_of(event: &Event, map: &PlayMap, layered: bool) -> Vec<Cue> {
    match *event {
        Event::Judged {
            object, judgement, ..
        } => judged_cues(&map.objects[object], judgement, layered),
        Event::SliderHead {
            object, judgement, ..
        } => {
            if judgement == Judgement::Miss {
                return Vec::new();
            }
            hit_cues(&edge_samples(&map.objects[object], 0), layered)
        }
        Event::SliderRepeat {
            object, part, hit, ..
        } => {
            if !hit {
                return Vec::new();
            }
            let object = &map.objects[object];
            hit_cues(&edge_samples(object, repeat_edge(object, part)), layered)
        }
        Event::SliderTail { object, hit, .. } => {
            if !hit {
                return Vec::new();
            }
            let object = &map.objects[object];
            hit_cues(&edge_samples(object, last_edge(object)), layered)
        }
        Event::SliderTick { time, hit, .. } => {
            if !hit {
                return Vec::new();
            }
            let (set, _, volume) = map.sample_point_at(time);
            vec![Cue::Play {
                sample: Sample::of(set, SetSound::Tick),
                volume: f32::from(volume) / 100.0,
            }]
        }
        Event::FollowStart { object, .. } => {
            let samples = &map.objects[object].samples;
            vec![Cue::StartSlide {
                set: samples.set,
                whistle: samples.sounds.whistle.then_some(samples.addition),
                volume: samples.volume,
            }]
        }
        Event::FollowLost { .. } => vec![Cue::StopSlide],
        Event::SpinnerTurn { object, .. } => vec![Cue::StartSpin {
            volume: map.objects[object].samples.volume,
        }],
        Event::SpinnerBonus { object, .. } => vec![Cue::SpinnerBonus {
            volume: map.objects[object].samples.volume,
        }],
        Event::ComboBreak { combo, .. } => {
            if combo < COMBO_BREAK_SOUNDS_FROM {
                return Vec::new();
            }
            vec![Cue::Play {
                sample: Sample::ComboBreak,
                volume: 1.0,
            }]
        }
        Event::SliderEnd { .. } | Event::SpinnerSpin { .. } => Vec::new(),
    }
}

/// A whole object is over: a circle or spinner sounds if it was hit; a
/// slider's sounds were its edges', and its slide stops.
fn judged_cues(object: &Object, judgement: Judgement, layered: bool) -> Vec<Cue> {
    let is_hit = judgement != Judgement::Miss;
    match object.kind {
        ObjectKind::Slider(_) => vec![Cue::StopSlide],
        ObjectKind::Spinner(_) => {
            let mut cues = vec![Cue::StopSpin];
            if is_hit {
                cues.extend(hit_cues(&object.samples, layered));
            }
            cues
        }
        ObjectKind::Circle => {
            if is_hit {
                hit_cues(&object.samples, layered)
            } else {
                Vec::new()
            }
        }
    }
}

/// The normal sound and the additions of a hit.
fn hit_cues(samples: &ResolvedSamples, layered: bool) -> Vec<Cue> {
    let sounds = samples.sounds;
    let additions = [
        (sounds.whistle, SetSound::Whistle),
        (sounds.finish, SetSound::Finish),
        (sounds.clap, SetSound::Clap),
    ];
    let has_additions = additions.iter().any(|(on, _)| *on);
    let mut cues = Vec::new();
    if layered || !has_additions {
        cues.push(Cue::Play {
            sample: Sample::of(samples.set, SetSound::Normal),
            volume: samples.volume,
        });
    }
    for (on, sound) in additions {
        if on {
            cues.push(Cue::Play {
                sample: Sample::of(samples.addition, sound),
                volume: samples.volume,
            });
        }
    }
    cues
}

/// The samples of a slider's edge: 0 is the head, then each repeat, then
/// the tail. The slider's own when the edge has none.
fn edge_samples(object: &Object, edge: usize) -> ResolvedSamples {
    match &object.kind {
        ObjectKind::Slider(slider) => slider
            .edge_samples
            .get(edge)
            .copied()
            .unwrap_or(object.samples),
        _ => object.samples,
    }
}

/// The edge of the repeat that is `part` of a slider (as in
/// [`Event::SliderRepeat`]): a repeat ends its span, so it is the edge
/// after it.
fn repeat_edge(object: &Object, part: usize) -> usize {
    let ObjectKind::Slider(slider) = &object.kind else {
        return 0;
    };
    // The parts are the slider's events after the head.
    slider
        .events
        .get(part + 1)
        .map_or(0, |event| event.span as usize + 1)
}

fn last_edge(object: &Object) -> usize {
    match &object.kind {
        ObjectKind::Slider(slider) => slider.spans as usize,
        _ => 0,
    }
}

/// Plays `cue` with the skin's sounds. A sound the skin doesn't have stays
/// silent.
// Tests don't open speakers.
#[allow(dead_code)]
pub fn play_cue(cue: Cue, bank: &SoundBank, speakers: &mut Speakers) {
    match cue {
        Cue::Play { sample, volume } => {
            if let Some(sound) = bank.get(sample) {
                speakers.play_at_volume(sound, volume);
            }
        }
        Cue::SpinnerBonus { volume } => {
            if let Some(sound) = bank.spinner(SpinnerSound::Bonus) {
                speakers.play_at_volume(sound, volume);
            }
        }
        Cue::StartSlide {
            set,
            whistle,
            volume,
        } => {
            let slide = bank.get(Sample::of(set, SetSound::Slide));
            let whistle = whistle.and_then(|set| bank.get(Sample::of(set, SetSound::SlideWhistle)));
            let sounds: Vec<_> = slide.into_iter().chain(whistle).collect();
            speakers.start_slide_at_volume(&sounds, volume);
        }
        Cue::StopSlide => speakers.stop_slide(),
        Cue::StartSpin { volume } => {
            if let Some(sound) = bank.spinner(SpinnerSound::Spin) {
                speakers.start_spin(sound, volume);
            }
        }
        Cue::StopSpin => speakers.stop_spin(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::preview::autoplay::Plan;
    use crate::preview::map::tests::parse_fixture;
    use crate::preview::play::Replay;

    /// Timing points: normal at 60% from 0, soft at 40% from 2000, drum at
    /// 80% from 4000. Objects:
    /// 0. a circle with nothing set, at 1000;
    /// 1. a circle with a whistle, drum normal and soft additions at 90%;
    /// 2. a circle with a whistle and a clap, drum additions;
    /// 3. a slider from 3000 to 5000 that comes back once, with a tick in
    ///    each span (3500, 4500), a whistle, and its own edge sounds;
    /// 4. a spinner from 6000 to 8000.
    const MAP: &str =
        "osu file format v14\n\n[General]\nAudioFilename: a.mp3\nSampleSet: Normal\n\n\
        [Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:5\nApproachRate:9\n\
        SliderMultiplier:1\nSliderTickRate:1\n\n\
        [TimingPoints]\n0,500,4,1,0,60,1,0\n2000,-100,4,2,0,40,0,0\n4000,-100,4,3,0,80,0,0\n\n\
        [HitObjects]\n\
        100,100,1000,1,0,0:0:0:0:\n\
        150,100,1500,1,2,3:2:0:90:\n\
        200,100,2500,1,10,0:3:0:0:\n\
        100,200,3000,2,2,L|300:200,2,200,2|0|8,1:2|0:0|2:0,0:0:0:0:\n\
        256,192,6000,12,0,8000,0:0:0:0:\n";

    fn map() -> PlayMap {
        parse_fixture(MAP)
    }

    fn play(set: SampleSet, sound: SetSound, volume: f32) -> Cue {
        Cue::Play {
            sample: Sample::of(set, sound),
            volume,
        }
    }

    fn judged(object: usize, judgement: Judgement) -> Event {
        Event::Judged {
            object,
            judgement,
            time: 0.0,
            combo_end: None,
        }
    }

    /// The `part` of the slider at `time`.
    fn part_at(map: &PlayMap, time: f64) -> usize {
        let ObjectKind::Slider(slider) = &map.objects[3].kind else {
            panic!("object 3 is a slider");
        };
        let at = slider.events.iter().position(|e| e.time == time).unwrap();
        at - 1
    }

    #[test]
    fn hitsounds_follow_object_then_timing_point() {
        let map = map();
        assert_eq!(
            cues_of(&judged(0, Judgement::Hit300), &map, true),
            [play(SampleSet::Normal, SetSound::Normal, 0.6)]
        );
        assert_eq!(
            cues_of(&judged(1, Judgement::Hit100), &map, true),
            [
                play(SampleSet::Drum, SetSound::Normal, 0.9),
                play(SampleSet::Soft, SetSound::Whistle, 0.9),
            ]
        );
    }

    #[test]
    fn additions_use_the_addition_set() {
        assert_eq!(
            cues_of(&judged(2, Judgement::Hit300), &map(), true),
            [
                play(SampleSet::Soft, SetSound::Normal, 0.4),
                play(SampleSet::Drum, SetSound::Whistle, 0.4),
                play(SampleSet::Drum, SetSound::Clap, 0.4),
            ]
        );
    }

    #[test]
    fn normal_is_skipped_under_additions_when_not_layered() {
        let map = map();
        assert_eq!(
            cues_of(&judged(2, Judgement::Hit300), &map, false),
            [
                play(SampleSet::Drum, SetSound::Whistle, 0.4),
                play(SampleSet::Drum, SetSound::Clap, 0.4),
            ]
        );
        // Without additions the normal sound is all there is.
        assert_eq!(
            cues_of(&judged(0, Judgement::Hit300), &map, false),
            [play(SampleSet::Normal, SetSound::Normal, 0.6)]
        );
    }

    #[test]
    fn slider_edges_have_their_own_sounds() {
        let map = map();
        let head = Event::SliderHead {
            object: 3,
            time: 3000.0,
            judgement: Judgement::Hit300,
        };
        assert_eq!(
            cues_of(&head, &map, true),
            [
                play(SampleSet::Normal, SetSound::Normal, 0.4),
                play(SampleSet::Soft, SetSound::Whistle, 0.4),
            ]
        );
        let repeat = Event::SliderRepeat {
            object: 3,
            part: part_at(&map, 4000.0),
            time: 4000.0,
            hit: true,
        };
        assert_eq!(
            cues_of(&repeat, &map, true),
            [play(SampleSet::Drum, SetSound::Normal, 0.8)]
        );
        let tail = Event::SliderTail {
            object: 3,
            time: 5000.0,
            hit: true,
        };
        assert_eq!(
            cues_of(&tail, &map, true),
            [
                play(SampleSet::Soft, SetSound::Normal, 0.8),
                play(SampleSet::Soft, SetSound::Clap, 0.8),
            ]
        );
        // The slide is the slider's own: soft at its start, with its whistle.
        let follow = Event::FollowStart {
            object: 3,
            time: 3000.0,
        };
        assert_eq!(
            cues_of(&follow, &map, true),
            [Cue::StartSlide {
                set: SampleSet::Soft,
                whistle: Some(SampleSet::Soft),
                volume: 0.4,
            }]
        );
        let lost = Event::FollowLost {
            object: 3,
            time: 3200.0,
        };
        assert_eq!(cues_of(&lost, &map, true), [Cue::StopSlide]);
        // Its end sounded with the tail: being judged only stops the slide.
        assert_eq!(
            cues_of(&judged(3, Judgement::Hit300), &map, true),
            [Cue::StopSlide]
        );
    }

    #[test]
    fn ticks_use_the_timing_points_set() {
        let map = map();
        let tick = |time| Event::SliderTick {
            object: 3,
            part: part_at(&map, time),
            time,
            hit: true,
        };
        assert_eq!(
            cues_of(&tick(3500.0), &map, true),
            [play(SampleSet::Soft, SetSound::Tick, 0.4)]
        );
        assert_eq!(
            cues_of(&tick(4500.0), &map, true),
            [play(SampleSet::Drum, SetSound::Tick, 0.8)]
        );
    }

    #[test]
    fn a_missed_part_is_silent() {
        let map = map();
        let missed = [
            judged(0, Judgement::Miss),
            Event::SliderHead {
                object: 3,
                time: 3000.0,
                judgement: Judgement::Miss,
            },
            Event::SliderTick {
                object: 3,
                part: part_at(&map, 3500.0),
                time: 3500.0,
                hit: false,
            },
            Event::SliderRepeat {
                object: 3,
                part: part_at(&map, 4000.0),
                time: 4000.0,
                hit: false,
            },
            Event::SliderTail {
                object: 3,
                time: 5000.0,
                hit: false,
            },
        ];
        for event in missed {
            assert_eq!(cues_of(&event, &map, true), [], "{event:?}");
        }
    }

    #[test]
    fn combo_break_only_after_20() {
        let map = map();
        let break_of = |combo| Event::ComboBreak { time: 0.0, combo };
        assert_eq!(cues_of(&break_of(19), &map, true), []);
        assert_eq!(
            cues_of(&break_of(20), &map, true),
            [Cue::Play {
                sample: Sample::ComboBreak,
                volume: 1.0,
            }]
        );
    }

    #[test]
    fn spinner_spins_and_bonus() {
        let map = map();
        let turn = Event::SpinnerTurn {
            object: 4,
            time: 6100.0,
            rotations: 0.2,
        };
        assert_eq!(cues_of(&turn, &map, true), [Cue::StartSpin { volume: 0.8 }]);
        let spin = Event::SpinnerSpin {
            object: 4,
            time: 6500.0,
            rotations: 1.0,
        };
        assert_eq!(cues_of(&spin, &map, true), []);
        let bonus = Event::SpinnerBonus {
            object: 4,
            time: 7500.0,
        };
        assert_eq!(
            cues_of(&bonus, &map, true),
            [Cue::SpinnerBonus { volume: 0.8 }]
        );
        assert_eq!(
            cues_of(&judged(4, Judgement::Hit300), &map, true),
            [Cue::StopSpin, play(SampleSet::Drum, SetSound::Normal, 0.8)]
        );
        assert_eq!(
            cues_of(&judged(4, Judgement::Miss), &map, true),
            [Cue::StopSpin]
        );
    }

    #[test]
    fn a_slider_tail_comes_right_before_its_judgement() {
        let map = Arc::new(map());
        let replay = Replay::record(&map, Arc::new(Plan::new(&map)));
        let events = replay.events();
        let tails: Vec<_> = events
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e, Event::SliderTail { .. }))
            .collect();
        assert_eq!(tails.len(), 1);
        let (at, _) = tails[0];
        assert!(matches!(events[at + 1], Event::Judged { object: 3, .. }));
    }
}
