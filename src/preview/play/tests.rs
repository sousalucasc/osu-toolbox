use std::sync::Arc;

use super::*;
use crate::preview::autoplay::tests::{long_map, HUMAN};
use crate::preview::map::tests::parse_fixture;

const CIRCLES: [(Point, f64); 3] = [
    ((95.0, 181.0), 2900.0),
    ((218.0, 80.0), 3400.0),
    ((224.0, 292.0), 3900.0),
];
const SLIDER: usize = 3;
const SPINNER: usize = 4;

fn demo() -> Arc<PlayMap> {
    Arc::new(PlayMap::demo())
}

/// Goes to `t` in frames of about 16 ms.
fn go(play: &mut Play, t: f64) {
    while play.now < t {
        let left = t - play.now;
        play.advance(left.min(16.7), |_| {});
    }
}

fn judgement(play: &Play, ix: usize) -> Option<Judgement> {
    play.states[ix].outcome.map(|o| o.judgement)
}

fn slider_start(play: &Play) -> (Point, f64) {
    let slider = &play.map.objects[SLIDER];
    (slider.pos, slider.start)
}

#[test]
fn a_person_is_judged_by_time_and_aim() {
    let mut play = Play::new(demo(), Who::Person);
    let [(a, first), (b, second), (c, third)] = CIRCLES;
    // Off target, nothing happens.
    go(&mut play, first);
    play.aim((a.0 + 40.0, a.1));
    play.press();
    play.release();
    assert_eq!(judgement(&play, 0), None);
    // The second circle can't be hit before the first one is over.
    play.aim(b);
    play.press();
    play.release();
    assert_eq!(judgement(&play, 1), None);
    play.aim((a.0 + 30.0, a.1));
    go(&mut play, first + 100.0);
    play.press();
    play.release();
    go(&mut play, second - 60.0);
    play.aim(b);
    play.press();
    play.release();
    // Too early is a miss.
    go(&mut play, third - 200.0);
    play.aim(c);
    play.press();
    play.release();
    assert_eq!(
        [0, 1, 2].map(|ix| judgement(&play, ix)),
        [
            Some(Judgement::Hit50),
            Some(Judgement::Hit100),
            Some(Judgement::Miss)
        ]
    );
}

#[test]
fn leaving_a_slider_costs_what_was_not_followed() {
    let mut play = Play::new(demo(), Who::Person);
    let (head, start) = slider_start(&play);
    go(&mut play, start);
    play.aim(head);
    play.press();
    // Following up to past the first tick, 250 ms in.
    while play.now < start + 254.0 {
        let next = play.now + 4.0;
        go(&mut play, next);
        let ball = play.map.objects[SLIDER].target_at(next);
        play.aim(ball);
    }
    assert!(matches!(play.states[SLIDER].follow, Follow::Since(_)));
    play.aim((0.0, 0.0));
    let end = play.map.objects[SLIDER].end;
    go(&mut play, end + 10.0);
    let state = &play.states[SLIDER];
    assert!(matches!(state.follow, Follow::LostAt(_)));
    assert_eq!(
        state.parts,
        [Some(true), Some(false), Some(false), Some(false)]
    );
    // The head and a tick of five parts.
    assert_eq!(judgement(&play, SLIDER), Some(Judgement::Hit50));
}

#[test]
fn a_perfect_combo_ends_with_a_geki() {
    let mut play = Play::new(demo(), Who::Person);
    for (at, time) in CIRCLES {
        go(&mut play, time);
        play.aim(at);
        play.press();
        play.release();
    }
    let (head, start) = slider_start(&play);
    go(&mut play, start);
    play.aim(head);
    play.press();
    let end = play.map.objects[SLIDER].end;
    while play.now < end + 10.0 {
        let next = play.now + 4.0;
        go(&mut play, next);
        let ball = play.map.objects[SLIDER].target_at(next);
        play.aim(ball);
    }
    assert_eq!(judgement(&play, SLIDER), Some(Judgement::Geki));
    // The circles, the head, then two ticks, the repeat and the end.
    assert_eq!(play.score.combo, 3 + 1 + 4);
}

#[test]
fn being_hidden_does_not_skip_time() {
    let mut play = Play::new(demo(), Who::Bot);
    assert_eq!(play.who(), Who::Bot);
    assert!(play.plan().is_some());
    let start = play.now;
    play.advance(1_000_000.0, |_| {});
    assert_eq!(play.now, start + 100.0);
    assert!(play.objects_in_view().is_empty());
}

#[test]
fn a_spinner_counts_rotations() {
    let mut play = Play::new(demo(), Who::Person);
    let spinner = &play.map.objects[SPINNER];
    let (start, end) = (spinner.start, spinner.end);
    go(&mut play, start);
    play.press();
    // Four turns a second for 1.5 s.
    let mut t = start;
    while t < end + 10.0 {
        let angle = ((t - start) / 1000.0 * 4.0 * std::f64::consts::TAU) as f32;
        play.aim((256.0 + 60.0 * angle.cos(), 192.0 + 60.0 * angle.sin()));
        t += 2.0;
        go(&mut play, t);
    }
    let turns = play.states[SPINNER].spin;
    assert!((turns - 6.0).abs() < 0.05, "{turns}");
    let ObjectKind::Spinner(rules) = play.map.objects[SPINNER].kind else {
        unreachable!()
    };
    // OD 8: 6.5 half turns a second, so 9 for 1.5 s.
    assert_eq!(rules.half_spins_required, 9);
    assert_eq!(
        judgement(&play, SPINNER).map(counted),
        Some(Judgement::Hit300)
    );
    // A spin for every full turn; bonuses only after 12 half turns.
    let spins = play
        .take_events()
        .into_iter()
        .filter(|e| matches!(e, Event::SpinnerSpin { .. }))
        .count();
    assert_eq!(spins, turns as usize);
}

#[test]
fn spinning_faster_than_stable_allows_does_not_count() {
    let mut play = Play::new(demo(), Who::Person);
    let spinner = &play.map.objects[SPINNER];
    let (start, end) = (spinner.start, spinner.end);
    go(&mut play, start);
    play.press();
    let mut t = start;
    let mut angle = 0.0f32;
    while t < end {
        // Half a turn every 2 ms.
        angle += 3.0;
        play.aim((256.0 + 60.0 * angle.cos(), 192.0 + 60.0 * angle.sin()));
        t += 2.0;
        go(&mut play, t);
    }
    let most = 477.0 / 60.0 * 1.5;
    assert!(play.states[SPINNER].spin <= most + 0.01);
}

#[test]
fn health_drains_and_fills_as_the_bot_plays() {
    let mut play = Play::new(demo(), Who::Bot);
    go(&mut play, CIRCLES[0].1 - 1.0);
    assert_eq!(play.score.hp, 1.0);
    go(&mut play, CIRCLES[2].1 - 10.0);
    let low = play.score.hp;
    assert!(low < 1.0);
    go(&mut play, CIRCLES[2].1 + 10.0);
    assert!(play.score.hp > low || play.states[2].outcome.is_some_and(|o| !o.is_hit()));
}

/// The bot plays `map` to `t` in frames of `frame` ms.
fn played_to(map: &Arc<PlayMap>, plan: &Arc<Plan>, t: f64, frame: f64) -> Play {
    let mut play = Play::with_plan(Arc::clone(map), Arc::clone(plan));
    while play.now < t {
        let left = t - play.now;
        play.advance(left.min(frame), |_| {});
    }
    play
}

fn assert_same_moment(played: &Play, sought: &Play, t: f64) {
    for (ix, (a, b)) in played.states.iter().zip(&sought.states).enumerate() {
        assert_eq!(a, b, "object {ix} at {t}");
    }
    let (a, b) = (&played.score, &sought.score);
    assert_eq!(
        (a.score, a.combo, a.max_combo, a.counts),
        (b.score, b.combo, b.max_combo, b.counts),
        "at {t}"
    );
    assert!((a.hp - b.hp).abs() < 1e-9, "hp {} vs {} at {t}", a.hp, b.hp);
    assert_eq!(played.cursor, sought.cursor);
    assert_eq!(played.holding, sought.holding, "holding at {t}");
}

#[test]
fn seeking_equals_playing() {
    let maps = [
        Arc::new(PlayMap::demo()),
        Arc::new(parse_fixture(include_str!(
            "../../osu/beatmap/fixtures/all_kinds.osu"
        ))),
    ];
    for map in maps {
        let plan = Arc::new(Plan::new(&map, &HUMAN));
        let replay = Replay::record(&map, Arc::clone(&plan));
        let mut sought = Play::with_plan(Arc::clone(&map), Arc::clone(&plan));
        let slider = map
            .objects
            .iter()
            .find(|o| matches!(o.kind, ObjectKind::Slider(_)));
        let spinner = map.objects.iter().find(|o| o.is_spinner());
        let mut times = vec![map.start, 0.0, map.end, map.end + 500.0];
        times.extend(slider.map(|o| (o.start + o.end) / 2.0 + 0.7));
        times.extend(spinner.map(|o| (o.start + o.end) / 2.0 + 1.3));
        for t in times {
            // Frames of different sizes play the same.
            for frame in [16.7, 7.3] {
                let played = played_to(&map, &plan, t, frame);
                sought.seek(t, &replay);
                assert_same_moment(&played, &sought, t);
            }
        }
    }
}

#[test]
fn seeking_backwards_works() {
    let map = demo();
    let plan = Arc::new(Plan::new(&map, &HUMAN));
    let replay = Replay::record(&map, Arc::clone(&plan));
    let mut play = Play::with_plan(Arc::clone(&map), Arc::clone(&plan));
    play.seek(10000.0, &replay);
    play.seek(3100.0, &replay);
    assert_same_moment(&played_to(&map, &plan, 3100.0, 16.7), &play, 3100.0);
    play.seek(0.0, &replay);
    assert_eq!(play.score.score, 0);
    assert!(play.states.iter().all(|s| s.outcome.is_none()));
}

#[test]
fn playing_on_after_a_seek_is_the_same_as_playing_through() {
    let map = demo();
    let plan = Arc::new(Plan::new(&map, &HUMAN));
    let replay = Replay::record(&map, Arc::clone(&plan));
    let mut play = Play::with_plan(Arc::clone(&map), Arc::clone(&plan));
    play.seek(8000.3, &replay);
    while play.now < 10000.0 {
        play.advance(16.7_f64.min(10000.0 - play.now), |_| {});
    }
    assert_same_moment(&played_to(&map, &plan, 10000.0, 16.7), &play, 10000.0);
}

#[test]
fn a_recorded_bot_play_gets_the_planned_judgements() {
    for map in [long_map(), PlayMap::demo()] {
        let map = Arc::new(map);
        let plan = Arc::new(Plan::new(&map, &HUMAN));
        let replay = Replay::record(&map, Arc::clone(&plan));
        let mut play = Play::with_plan(Arc::clone(&map), Arc::clone(&plan));
        play.seek(map.end + 100.0, &replay);
        for (ix, state) in play.states.iter().enumerate() {
            let got = state.outcome.map(|o| counted(o.judgement));
            assert_eq!(
                got,
                Some(plan.expected[ix]),
                "object {ix}: {:?}",
                plan.intents[ix]
            );
        }
    }
}

#[test]
fn the_bot_breaks_its_combo_only_on_misses_and_dropped_ticks() {
    let map = Arc::new(long_map());
    let plan = Arc::new(Plan::new(&map, &HUMAN));
    let replay = Replay::record(&map, Arc::clone(&plan));
    let breaks = replay
        .events()
        .iter()
        .filter(|e| matches!(e, Event::ComboBreak { .. }))
        .count();
    let misses = plan
        .expected
        .iter()
        .filter(|j| **j == Judgement::Miss)
        .count();
    let let_go = plan
        .intents
        .iter()
        .filter(|i| matches!(i, crate::preview::autoplay::Intent::LetGo(_)))
        .count();
    assert!(
        breaks >= misses && breaks <= misses + let_go,
        "{breaks} {misses} {let_go}"
    );
}

#[test]
#[ignore = "a measurement: GAMEPLAY_MAP=<a dense .osu> cargo test --release \
            load_seek_and_frame_speed -- --ignored --nocapture"]
fn load_seek_and_frame_speed() {
    use std::time::Instant;

    let Ok(path) = std::env::var("GAMEPLAY_MAP") else {
        println!("set GAMEPLAY_MAP to a .osu file");
        return;
    };
    let text = std::fs::read_to_string(&path).unwrap();
    let started = Instant::now();
    let beatmap = crate::osu::beatmap::parse(&text).unwrap();
    let parsed = started.elapsed();
    let map = Arc::new(PlayMap::from_beatmap(&beatmap, std::path::Path::new("")).unwrap());
    let mapped = started.elapsed();
    let plan = Arc::new(Plan::new(&map, &HUMAN));
    let planned = started.elapsed();
    let replay = Replay::record(&map, Arc::clone(&plan));
    let recorded = started.elapsed();
    println!(
        "{} objects, {} events: parse {parsed:?}, PlayMap {:?}, Plan {:?}, Replay {:?}, total {recorded:?}",
        map.objects.len(),
        replay.events().len(),
        mapped - parsed,
        planned - mapped,
        recorded - planned,
    );

    let mut play = Play::with_plan(Arc::clone(&map), Arc::clone(&plan));
    play.seek(map.end + 100.0, &replay);
    let unplanned = (0..map.objects.len())
        .filter(|ix| {
            play.states[*ix].outcome.map(|o| counted(o.judgement)) != Some(plan.expected[*ix])
        })
        .count();
    println!(
        "counts {:?}, accuracy {:.4}, max combo {}, hp {:.3}, {unplanned} not as planned",
        play.score.counts,
        play.score.accuracy(),
        play.score.max_combo,
        play.score.hp
    );

    let middle = (map.start + map.end) / 2.0;
    let runs = 50;
    let started = Instant::now();
    for run in 0..runs {
        play.seek(middle + f64::from(run), &replay);
    }
    println!("seek to the middle: {:?}", started.elapsed() / runs);

    let frames = 2000;
    let started = Instant::now();
    for _ in 0..frames {
        play.advance(16.0, |_| {});
        play.take_events();
    }
    println!("advance 16 ms: {:?}", started.elapsed() / frames);
}

#[test]
fn a_person_takes_over_where_the_bot_is() {
    let mut play = Play::new(demo(), Who::Bot);
    let [(_, first), _, (c, third)] = CIRCLES;
    go(&mut play, first + 200.0);
    let bots_first = judgement(&play, 0);

    play.hand_to_person();
    play.aim(c);
    go(&mut play, third);
    play.press();

    assert_eq!(play.who(), Who::Person);
    assert!(bots_first.is_some(), "the bot's hit stays");
    assert_eq!(judgement(&play, 1), Some(Judgement::Miss), "nobody hit it");
    assert_eq!(judgement(&play, 2), Some(Judgement::Hit300));
}

#[test]
fn a_person_can_spin_with_a_125hz_mouse() {
    let mut play = Play::new(demo(), Who::Person);
    let spinner = &play.map.objects[SPINNER];
    let (start, end) = (spinner.start, spinner.end);
    go(&mut play, start);
    play.press();
    // Four turns a second, the mouse reporting every 8 ms.
    let mut t = start;
    while t < end + 10.0 {
        let angle = ((t - start) / 1000.0 * 4.0 * std::f64::consts::TAU) as f32;
        play.aim((256.0 + 60.0 * angle.cos(), 192.0 + 60.0 * angle.sin()));
        t += 8.0;
        go(&mut play, t);
    }
    let turns = play.states[SPINNER].spin;
    assert!((turns - 6.0).abs() < 0.1, "{turns}");
}

#[test]
fn a_zero_length_slider_can_be_hit() {
    let map = Arc::new(parse_fixture(
        "osu file format v14\n\n[General]\nAudioFilename: a.mp3\n\n[Difficulty]\n\
         HPDrainRate:5\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\n\
         SliderMultiplier:1.8\nSliderTickRate:2\n\n[TimingPoints]\n0,400,4,2,0,70,1,0\n\n\
         [HitObjects]\n100,100,1000,1,0,0:0:0:0:\n200,200,2000,2,0,L|200:200,1,0\n",
    ));
    assert_eq!(map.objects[1].start, map.objects[1].end, "no length");
    let mut play = Play::new(Arc::clone(&map), Who::Person);
    go(&mut play, 2000.0);
    play.aim(map.objects[1].pos);
    play.press();
    go(&mut play, 2100.0);
    assert!(play.states[1].head.is_some_and(Outcome::is_hit));
    assert_ne!(judgement(&play, 1), Some(Judgement::Miss));
}

#[test]
fn simultaneous_notes_are_both_hit() {
    let map = Arc::new(parse_fixture(
        "osu file format v14\n\n[General]\nAudioFilename: a.mp3\n\n[Difficulty]\n\
         HPDrainRate:5\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\n\
         SliderMultiplier:1.8\nSliderTickRate:2\n\n[TimingPoints]\n0,400,4,2,0,70,1,0\n\n\
         [HitObjects]\n100,100,1000,1,0,0:0:0:0:\n150,300,2000,1,0,0:0:0:0:\n\
         350,300,2000,1,0,0:0:0:0:\n200,200,3000,1,0,0:0:0:0:\n",
    ));
    let mut play = Play::new(Arc::clone(&map), Who::Bot);
    go(&mut play, 3500.0);
    for ix in 1..=2 {
        assert_eq!(
            judgement(&play, ix).map(counted),
            Some(Judgement::Hit300),
            "note {ix}"
        );
    }
}
