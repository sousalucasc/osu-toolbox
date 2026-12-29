use std::fmt::Write;
use std::path::Path;

use image::RgbaImage;

use super::slider::slider_colors;
use super::*;
use crate::osu::skin::{self, Mix};
use crate::preview::assets::{Options, Sources};
use crate::preview::loaded::LoadedMap;
use crate::preview::map::tests::{many_circles, parse_fixture};
use crate::preview::map::ObjectKind;

const OPTIONS: Options = Options {
    cursor_size: 1.0,
    snaking_sliders: true,
    tint_slider_ball: true,
};

/// A skin of blank images of these widths, by file name, and its assets.
fn assets_of(ini: &str, images: &[(&str, u32)]) -> Assets {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Skins").join("test");
    std::fs::create_dir_all(&folder).unwrap();
    for (file, width) in images {
        RgbaImage::from_pixel(*width, 4, image::Rgba([255; 4]))
            .save(folder.join(file))
            .unwrap();
    }
    std::fs::write(folder.join("skin.ini"), ini).unwrap();
    let skins = skin::list(root.path()).unwrap();
    let skin = Arc::new(skins.into_iter().find(|s| s.name == "test").unwrap());
    let mix = Mix::new(Some(skin));
    Assets::load(&Sources::of(&mix).unwrap(), mix.colors(), OPTIONS)
}

fn blank_assets() -> Assets {
    assets_of("", &[])
}

fn loaded(text: &str) -> LoadedMap {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("map.osu");
    std::fs::write(&path, text).unwrap();
    LoadedMap::load(&path).unwrap()
}

/// The bot's play of the map at `t`.
fn play_at(loaded: &LoadedMap, t: f64) -> Play {
    let mut play = Play::with_plan(Arc::clone(&loaded.map), Arc::clone(&loaded.plan));
    play.seek(t, &loaded.replay);
    play
}

fn draw_at(loaded: &LoadedMap, assets: &Assets, t: f64) -> Vec<Draw> {
    let play = play_at(loaded, t);
    let trail = Trail::new(play.cursor);
    let moment = Moment {
        play: &play,
        trail: &trail,
        background: None,
        screen: Screen::Gameplay,
        opacity: 1.0,
        key_overlay: false,
    };
    draw(&moment, assets, &Stage::new(640, 480))
}

fn sprites_of<'a>(draws: &'a [Draw], texture: &Arc<Texture>) -> Vec<&'a Sprite> {
    draws
        .iter()
        .filter_map(|draw| match draw {
            Draw::Sprite(sprite) if Arc::ptr_eq(&sprite.texture, texture) => Some(sprite),
            _ => None,
        })
        .collect()
}

const HEADER: &str = "osu file format v14\n\n[General]\nAudioFilename: a.mp3\n\n\
     [Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\n\
     SliderMultiplier:1.8\nSliderTickRate:2\n\n[TimingPoints]\n0,300,4,2,0,70,1,0\n\n";

#[test]
fn slider_colors_go_from_shadow_to_border_to_track() {
    let colors = slider_colors([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0, 64.0);
    let at = |depth: f32| colors[(depth * 254.0) as usize + 1];
    assert!(at(0.04)[3] < 0.2);
    assert_eq!(at(0.13).map(|c| (c * 100.0) as u8), [100, 0, 0, 100]);
    let middle = at(0.99);
    assert!((middle[3] - 0.7).abs() < 0.01);
    assert!(middle[2] > at(0.25)[2], "lighter in the middle");
}

#[test]
fn pixels_and_points_match() {
    let stage = Stage::new(1000, 500);
    let at = stage.point(stage.place((100.0, 200.0)));
    assert!((at.0 - 100.0).abs() < 0.01 && (at.1 - 200.0).abs() < 0.01);
}

#[test]
fn draws_only_visible_objects() {
    let map = loaded(&many_circles(2000));
    let assets = blank_assets();
    let counts: Vec<usize> = [10, 700, 1400, 1990]
        .iter()
        .map(|ix| draw_at(&map, &assets, map.map.objects[*ix].start - 100.0).len())
        .collect();

    let (fewest, most) = (counts.iter().min(), counts.iter().max());
    assert!(most.unwrap() - fewest.unwrap() <= 4, "{counts:?}");
    assert!(*most.unwrap() < 40, "{counts:?}");
}

#[test]
fn combo_colours_come_from_the_skin() {
    let mut text = many_circles(12);
    text.push_str("\n[Colours]\nCombo1 : 0,0,255\nCombo2 : 0,0,255\n");
    let map = loaded(&text);
    let assets = assets_of("[Colours]\nCombo1: 255,0,0\nCombo2: 0,255,0\n", &[]);
    // The seventh circle starts the second combo.
    let draws = draw_at(&map, &assets, map.map.objects[6].start - 400.0);

    let circles = sprites_of(&draws, &assets.hit_circle.base);
    let tints: Vec<Color> = circles.iter().map(|s| s.tint).collect();
    assert!(!tints.is_empty());
    assert!(tints.contains(&[1.0, 0.0, 0.0]) && tints.contains(&[0.0, 1.0, 0.0]));
    assert!(!tints.contains(&[0.0, 0.0, 1.0]), "not the map's");
}

#[test]
fn a_slider_body_is_built_once_per_slider() {
    let map = loaded(include_str!("../../osu/beatmap/fixtures/all_kinds.osu"));
    let assets = blank_assets();
    let (ix, slider) = map
        .map
        .objects
        .iter()
        .enumerate()
        .find_map(|(ix, o)| match &o.kind {
            ObjectKind::Slider(slider) => Some((ix, slider)),
            _ => None,
        })
        .unwrap();
    let start = map.map.objects[ix].start;
    let bodies = |t: f64| -> Vec<Arc<_>> {
        draw_at(&map, &assets, t)
            .into_iter()
            .filter_map(|draw| match draw {
                Draw::Body(body) => Some(body.path),
                _ => None,
            })
            .collect()
    };

    let snaking = bodies(start - 300.0);
    let sliding = bodies(start + 50.0);

    assert_eq!((snaking.len(), sliding.len()), (1, 1));
    assert!(Arc::ptr_eq(&snaking[0], &slider.body));
    assert!(Arc::ptr_eq(&sliding[0], &slider.body));
}

#[test]
fn numbers_above_9_use_two_digits() {
    let mut text = String::from(HEADER);
    text.push_str("[HitObjects]\n");
    for n in 0..12 {
        let kind = if n == 0 { 5 } else { 1 };
        writeln!(text, "256,192,{},{kind},0,0:0:0:0:", 1000 + n * 2000).unwrap();
    }
    let map = loaded(&text);
    let digits: Vec<(String, u32)> = (0..10)
        .map(|d| (format!("default-{d}.png"), 10 + d))
        .collect();
    let files: Vec<(&str, u32)> = digits.iter().map(|(f, w)| (f.as_str(), *w)).collect();
    let assets = assets_of("", &files);
    let digit = |d: usize| assets.numbers[d].clone().unwrap();

    let draws = draw_at(&map, &assets, map.map.objects[11].start - 300.0);

    let ones = sprites_of(&draws, &digit(1));
    let twos = sprites_of(&draws, &digit(2));
    assert_eq!((ones.len(), twos.len()), (1, 1), "12 is a 1 and a 2");
    assert!(ones[0].at.0 < twos[0].at.0, "in order");
    let middle = (ones[0].at.0 + twos[0].at.0) / 2.0;
    assert!((middle - 320.0).abs() < 2.0, "centred: {middle}");
}

#[test]
fn reverse_arrows_show_on_each_repeat() {
    let mut text = String::from(HEADER);
    // Four slides of 200 px at 180 px a beat of 300 ms: 333 ms each.
    text.push_str("[HitObjects]\n100,192,1000,2,0,L|300:192,4,200\n");
    let map = loaded(&text);
    let assets = blank_assets();
    let ObjectKind::Slider(slider) = &map.map.objects[0].kind else {
        panic!("a slider");
    };
    let repeats: Vec<_> = slider
        .events
        .iter()
        .filter(|e| e.kind == crate::osu::beatmap::SliderEventKind::Repeat)
        .collect();
    assert_eq!(repeats.len(), 3);
    let stage = Stage::new(640, 480);

    for repeat in repeats {
        let draws = draw_at(&map, &assets, repeat.time - 20.0);
        let arrows = sprites_of(&draws, &assets.reverse_arrow);
        let x = if repeat.progress > 0.5 { 300.0 } else { 100.0 };
        let wanted = stage.place((x, 192.0));
        let there = arrows.iter().any(|a| (a.at.0 - wanted.0).abs() < 1.0);
        assert!(there, "no arrow at {x} before {}", repeat.time);
    }
}

/// Draws some skins, to look at: `PREVIEW_OUT=<folder> cargo test
/// draws_the_real_skins -- --ignored --nocapture`.
#[test]
#[ignore = "needs osu! installed"]
fn draws_the_real_skins() {
    let dir = crate::osu::install::find().expect("osu! installed");
    let options = Options::read(&dir);
    let out = std::env::var_os("PREVIEW_OUT").map(std::path::PathBuf::from);
    let stage = Stage::new(640, 480);
    let map = parse_fixture(include_str!("../../osu/beatmap/fixtures/all_kinds.osu"));
    let map = Arc::new(map);
    let plan = Arc::new(crate::preview::autoplay::Plan::new(&map));
    for (ix, skin) in skin::list(&dir).unwrap().into_iter().enumerate() {
        let mix = Mix::new(Some(Arc::new(skin)));
        let sources = Sources::of(&mix).expect("the mix has a base");
        let assets = Assets::load(&sources, mix.colors(), options);
        let mut play = Play::with_plan(Arc::clone(&map), Arc::clone(&plan));
        let mut trail = Trail::new(play.cursor);
        let mut slowest = 0.0f64;
        let mut shot = 0;
        while play.now < map.end + 500.0 {
            play.advance(20.0, |play| trail.follow(play, &assets));
            let started = std::time::Instant::now();
            let moment = Moment {
                play: &play,
                trail: &trail,
                background: None,
                screen: Screen::Gameplay,
                opacity: 1.0,
                key_overlay: false,
            };
            let draws = draw(&moment, &assets, &stage);
            let image =
                crate::preview::raster::render(stage.width, stage.height, [0.05; 3], &draws);
            slowest = slowest.max(started.elapsed().as_secs_f64() * 1000.0);
            shot += 1;
            if let Some(out) = out.as_ref().filter(|_| shot % 25 == 0) {
                let mut image = image;
                for p in image.pixels_mut() {
                    p.0.swap(0, 2);
                }
                let ms = play.now as i64;
                image
                    .save(out.join(format!("{ix:02}-{ms:05}.png")))
                    .unwrap();
            }
        }
        println!("{ix:02} {:45} worst {slowest:.1} ms", sources.base.name);
    }
}

/// `GAMEPLAY_MAP=<.osu> cargo test --release times_a_busy_picture --
/// --ignored --nocapture`
#[test]
#[ignore = "a measurement: needs GAMEPLAY_MAP"]
fn times_a_busy_picture() {
    let path = std::env::var_os("GAMEPLAY_MAP").expect("GAMEPLAY_MAP");
    let started = std::time::Instant::now();
    let loaded = LoadedMap::load(Path::new(&path)).unwrap();
    let load = started.elapsed();
    let assets = assets_of("", &[]);
    let stage = Stage::new(1440, 1080);
    let map = &loaded.map;

    // The busiest moment: the most draws, every 50 ms of the map.
    let mut busiest = (0, map.start);
    let mut t = map.start;
    while t < map.end {
        let count = draw_at(&loaded, &assets, t).len();
        if count > busiest.0 {
            busiest = (count, t);
        }
        t += 50.0;
    }
    let play = play_at(&loaded, busiest.1);
    let trail = Trail::new(play.cursor);
    let moment = Moment {
        play: &play,
        trail: &trail,
        background: loaded.background.as_ref(),
        screen: Screen::Gameplay,
        opacity: 1.0,
        key_overlay: false,
    };
    let rounds = 2000;
    let started = std::time::Instant::now();
    for _ in 0..rounds {
        std::hint::black_box(draw(&moment, &assets, &stage));
    }
    let each = started.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds);
    println!(
        "{} objects, loaded in {load:?}; busiest at {:.0} ms with {} draws: {each:.4} ms a picture",
        map.objects.len(),
        busiest.1,
        busiest.0,
    );

    // The rest of a frame's CPU work: playing on by a frame at 60 fps.
    let mut play = Play::with_plan(Arc::clone(map), Arc::clone(&loaded.plan));
    let mut trail = Trail::new(play.cursor);
    let mut frames = 0;
    let started = std::time::Instant::now();
    while play.now < map.end {
        play.advance(1000.0 / 60.0, |play| trail.follow(play, &assets));
        std::hint::black_box(play.take_events());
        frames += 1;
    }
    let each = started.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
    println!("playing on: {each:.4} ms a frame over {frames} frames");
}
