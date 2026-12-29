use std::fmt::Write;
use std::path::Path;

use image::RgbaImage;

use super::slider::slider_colors;
use super::*;
use crate::osu::skin::{self, Mix};
use crate::preview::assets::spinner::SpinnerStyle;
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

pub(crate) fn blank_assets() -> Assets {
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
    draw_screen(loaded, assets, t, Screen::Gameplay, false)
}

fn draw_screen(
    loaded: &LoadedMap,
    assets: &Assets,
    t: f64,
    screen: Screen,
    keys: bool,
) -> Vec<Draw> {
    let play = play_at(loaded, t);
    let trail = Trail::new(play.cursor);
    let moment = Moment {
        play: &play,
        trail: &trail,
        background: None,
        screen,
        opacity: 1.0,
        key_overlay: keys,
    };
    draw(&moment, assets, &Stage::new(640, 480))
}

/// The first time on the 50 ms grid the bot's combo is `combo`.
fn when_combo_is(loaded: &LoadedMap, combo: u32) -> f64 {
    let mut t = loaded.map.start;
    while play_at(loaded, t).score.combo != combo {
        t += 50.0;
        assert!(t < loaded.map.end, "the combo never reaches {combo}");
    }
    t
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
    // A perfect play's combo of four digits included.
    assert!(*most.unwrap() < 45, "{counts:?}");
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

#[test]
fn a_spinner_uses_the_old_style_for_old_skins() {
    let map = loaded(include_str!("../demo.osu"));
    let images = [("spinner-top.png", 8), ("spinner-circle.png", 20)];
    let old = assets_of("[General]\nVersion: 1.0\n", &images);
    let new = assets_of("[General]\nVersion: 2.5\n", &images);
    let spinning = 9500.0;

    let SpinnerStyle::Old(old_spinner) = &old.spinner.style else {
        panic!("a version 1.0 skin has the old spinner");
    };
    let SpinnerStyle::New(new_spinner) = &new.spinner.style else {
        panic!("a newer skin with spinner-top has the new one");
    };
    let old_draws = draw_at(&map, &old, spinning);
    let new_draws = draw_at(&map, &new, spinning);
    assert_eq!(sprites_of(&old_draws, &old_spinner.circle).len(), 1);
    assert_eq!(sprites_of(&new_draws, &new_spinner.top).len(), 1);
    assert!(sprites_of(&new_draws, &old_spinner.circle).is_empty());
}

#[test]
fn the_spinner_turns_with_the_play() {
    let map = loaded(include_str!("../demo.osu"));
    let assets = assets_of("[General]\nVersion: 1.0\n", &[("spinner-circle.png", 20)]);
    let SpinnerStyle::Old(spinner) = &assets.spinner.style else {
        panic!("the old spinner");
    };
    let ix = map.map.objects.iter().position(|o| o.is_spinner()).unwrap();

    let mut rotations = Vec::new();
    for t in [9500.0, 10000.0] {
        let turns = play_at(&map, t).states[ix].spin;
        let draws = draw_at(&map, &assets, t);
        let circle = sprites_of(&draws, &spinner.circle)[0];
        assert!((circle.rotation - turns * std::f32::consts::TAU).abs() < 1e-3);
        rotations.push(circle.rotation);
    }
    assert!(rotations[1] > rotations[0] + 1.0, "{rotations:?}");
}

#[test]
fn the_health_bar_shows_the_hp() {
    let map = loaded(&many_circles(30));
    let assets = blank_assets();
    let fill = assets.hud.health.fill[0].clone();
    // Health drains between the circles.
    let t = (map.map.objects[20].start + map.map.objects[21].start) / 2.0;

    let hp = play_at(&map, t).score.hp;
    let draws = draw_at(&map, &assets, t);
    let bars = sprites_of(&draws, &fill);

    assert_eq!(bars.len(), 1);
    assert!(hp < 1.0 && hp > 0.0, "{hp}");
    assert!((f64::from(bars[0].crop.keep_width) - hp).abs() < 1e-6);
}

#[test]
fn the_score_uses_the_skins_font() {
    let map = loaded(&many_circles(30));
    let digits: Vec<(String, u32)> = (0..10).map(|d| (format!("score-{d}.png"), 20)).collect();
    let files: Vec<(&str, u32)> = digits.iter().map(|(f, w)| (f.as_str(), *w)).collect();
    let assets = assets_of("", &files);
    let font = &assets.hud.score_font;
    let t = map.map.objects[20].start;

    let draws = draw_at(&map, &assets, t);
    let shown: usize = font
        .digits
        .iter()
        .flatten()
        .map(|digit| sprites_of(&draws, digit).len())
        .sum();

    // 8 digits of score, then the accuracy's 4 at least.
    assert!(shown >= 12, "{shown}");
    let zero = sprites_of(&draws, font.digits[0].as_ref().unwrap());
    assert!(
        zero.iter().any(|s| s.at.0 > 400.0 && s.at.1 < 30.0),
        "top right"
    );
}

#[test]
fn combo_bursts_at_milestones() {
    assert_eq!(
        [29, 30, 60, 100, 120, 150, 200].map(super::hud::burst_number),
        [None, Some(0), Some(1), Some(2), None, Some(3), Some(4)]
    );
    let map = loaded(&many_circles(80));
    let assets = assets_of("", &[("comboburst.png", 30)]);
    let burst = &assets.hud.combo_bursts[0];

    let at_30 = when_combo_is(&map, 30);
    let at_45 = when_combo_is(&map, 45);

    assert_eq!(
        sprites_of(&draw_at(&map, &assets, at_30 + 100.0), burst).len(),
        1
    );
    assert!(sprites_of(&draw_at(&map, &assets, at_45), burst).is_empty());
}

#[test]
fn the_countdown_shows_on_its_beats() {
    let map = loaded(include_str!("../demo.osu"));
    let names = ["count3.png", "count2.png", "count1.png", "go.png"];
    let files: Vec<(&str, u32)> = names.iter().map(|n| (*n, 10)).collect();
    let assets = assets_of("", &files);
    let words = &assets.hud.countdown;
    let plan = map.map.countdown.unwrap();
    let shown = |t: f64| -> [usize; 4] {
        let draws = draw_at(&map, &assets, t);
        [&words.count3, &words.count2, &words.count1, &words.go]
            .map(|word| sprites_of(&draws, word.as_ref().unwrap()).len())
    };

    assert_eq!(shown(plan.first_beat + 50.0), [1, 0, 0, 0]);
    assert_eq!(shown(plan.first_beat + plan.beat + 50.0), [0, 1, 0, 0]);
    assert_eq!(
        shown(plan.first_beat + 3.0 * plan.beat + 50.0),
        [0, 0, 0, 1]
    );
}

#[test]
fn section_pass_shows_in_a_break_with_enough_health() {
    let map = loaded(include_str!("../../osu/beatmap/fixtures/all_kinds.osu"));
    let assets = assets_of("", &[("section-pass.png", 10), ("section-fail.png", 10)]);
    let pass = assets.hud.section_pass.as_ref().unwrap();
    let fail = assets.hud.section_fail.as_ref().unwrap();
    let pause = map.map.breaks[0];
    let middle = (pause.start + pause.end) / 2.0;

    assert!(play_at(&map, middle).score.hp >= 0.5);
    let draws = draw_at(&map, &assets, middle + 50.0);
    assert_eq!(sprites_of(&draws, pass).len(), 1);
    assert!(sprites_of(&draws, fail).is_empty());
    let early = draw_at(&map, &assets, pause.start + 100.0);
    assert!(sprites_of(&early, pass).is_empty(), "only from the middle");
}

#[test]
fn results_grade_follows_accuracy() {
    use crate::preview::assets::screens::Grade;
    use crate::preview::play::Score;
    let with = |counts: [u32; 4]| {
        let mut score = Score::new(0.0);
        score.counts = counts;
        super::screens::grade(&score)
    };

    assert_eq!(with([100, 0, 0, 0]), Grade::X);
    assert_eq!(with([95, 5, 0, 0]), Grade::S);
    assert_eq!(with([95, 4, 0, 1]), Grade::A, "a miss takes the S");
    assert_eq!(with([85, 15, 0, 0]), Grade::A);
    assert_eq!(with([75, 25, 0, 0]), Grade::B);
    assert_eq!(with([65, 30, 0, 5]), Grade::C);
    assert_eq!(with([50, 50, 0, 0]), Grade::D);

    let map = loaded(&many_circles(12));
    let names = ["x", "s", "a", "b", "c", "d"].map(|grade| format!("ranking-{grade}.png"));
    let files: Vec<(&str, u32)> = names.iter().map(|name| (name.as_str(), 10)).collect();
    let assets = assets_of("", &files);
    let end = map.map.end + 100.0;
    let grade = super::screens::grade(&play_at(&map, end).score);
    let draws = draw_screen(&map, &assets, end, Screen::Results, false);
    let image = assets.screens.ranking.grade(grade);
    assert!(image.is_some_and(|image| sprites_of(&draws, image).len() == 1));
}

#[test]
fn the_key_overlay_only_shows_when_asked() {
    let map = loaded(&many_circles(12));
    let assets = blank_assets();
    let key = &assets.hud.key_overlay_key;
    let t = map.map.objects[5].start;

    let hidden = draw_screen(&map, &assets, t, Screen::Gameplay, false);
    let shown = draw_screen(&map, &assets, t, Screen::Gameplay, true);

    assert!(sprites_of(&hidden, key).is_empty());
    assert_eq!(sprites_of(&shown, key).len(), 4);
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
    let plan = Arc::new(crate::preview::autoplay::Plan::new(
        &map,
        &Default::default(),
    ));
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

/// A plain image: a filled disc, or a box when `round` is false.
fn plain_image(width: u32, height: u32, color: [u8; 3], round: bool) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let (dx, dy) = (
            x as f32 + 0.5 - width as f32 / 2.0,
            y as f32 + 0.5 - height as f32 / 2.0,
        );
        let inside = !round || dx.hypot(dy) < width.min(height) as f32 / 2.0;
        let [r, g, b] = color;
        image::Rgba([r, g, b, if inside { 255 } else { 0 }])
    })
}

/// Ten bars, one above the other, like a spinner's metre.
fn metre_image() -> RgbaImage {
    RgbaImage::from_fn(1024, 692, |_, y| {
        let bar = y * 10 / 692;
        let gap = y % (692 / 10) < 6;
        let shade = 120 + (9 - bar) as u8 * 13;
        image::Rgba([shade, 255 - shade, 80, if gap { 0 } else { 200 }])
    })
}

/// A copy of the skin in `from` with plain shapes for what most skins leave
/// to osu! or hide (the countdown, section pass, combo bursts, the health
/// bar and the spinner's texts), and a spinner of the old or new style.
fn rig_skin(from: &Path, osu: &Path, old_spinner: bool) -> Arc<skin::Skin> {
    let name = if old_spinner { "rig-old" } else { "rig-new" };
    let folder = osu.join("Skins").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("spinner-background") || name.starts_with("spinner-metre") {
            continue;
        }
        std::fs::copy(entry.path(), folder.join(&name)).unwrap();
    }
    let images = [
        (
            "spinner-bottom.png",
            plain_image(420, 420, [60, 60, 90], true),
        ),
        (
            "spinner-glow.png",
            plain_image(460, 460, [255, 255, 255], true),
        ),
        (
            "spinner-middle2.png",
            plain_image(40, 40, [255, 255, 255], true),
        ),
        (
            "spinner-middle.png",
            plain_image(90, 90, [255, 255, 255], true),
        ),
        ("count3.png", plain_image(200, 200, [255, 80, 80], false)),
        ("count2.png", plain_image(160, 160, [80, 255, 80], false)),
        ("count1.png", plain_image(120, 120, [80, 80, 255], false)),
        ("go.png", plain_image(300, 120, [255, 255, 80], false)),
        ("ready.png", plain_image(400, 100, [255, 255, 255], false)),
        (
            "section-pass.png",
            plain_image(260, 260, [80, 255, 120], true),
        ),
        (
            "section-fail.png",
            plain_image(260, 260, [255, 60, 60], true),
        ),
        (
            "comboburst-0.png",
            plain_image(300, 500, [255, 160, 40], false),
        ),
        (
            "comboburst-1.png",
            plain_image(300, 500, [40, 160, 255], false),
        ),
        ("scorebar-bg.png", plain_image(620, 40, [40, 40, 60], false)),
        (
            "scorebar-colour.png",
            plain_image(590, 14, [90, 200, 255], false),
        ),
        (
            "scorebar-ki.png",
            plain_image(30, 30, [255, 255, 255], true),
        ),
        (
            "scorebar-kidanger.png",
            plain_image(30, 30, [255, 200, 0], true),
        ),
        (
            "scorebar-kidanger2.png",
            plain_image(30, 30, [255, 0, 0], true),
        ),
        (
            "spinner-approachcircle.png",
            plain_image(384, 384, [255, 255, 255], true),
        ),
        ("spinner-rpm.png", plain_image(280, 56, [60, 60, 60], false)),
        (
            "spinner-spin.png",
            plain_image(200, 60, [255, 120, 200], false),
        ),
        (
            "spinner-clear.png",
            plain_image(260, 80, [120, 255, 200], false),
        ),
    ];
    for (name, image) in images {
        // The skin's own @2x copy would be taken first.
        let _ = std::fs::remove_file(folder.join(name.replace(".png", "@2x.png")));
        image.save(folder.join(name)).unwrap();
    }
    for file in ["scorebar-colour-0.png", "spinner-top.png"] {
        let _ = std::fs::remove_file(folder.join(file));
    }
    if old_spinner {
        plain_image(1024, 702, [255, 255, 255], false)
            .save(folder.join("spinner-background.png"))
            .unwrap();
        metre_image()
            .save(folder.join("spinner-metre.png"))
            .unwrap();
    } else {
        plain_image(380, 380, [200, 200, 220], true)
            .save(folder.join("spinner-top.png"))
            .unwrap();
    }
    let skins = skin::list(osu).unwrap();
    Arc::new(skins.into_iter().find(|s| s.name == name).unwrap())
}

fn assets_of_skin(skin: Arc<skin::Skin>) -> Assets {
    let mix = Mix::new(Some(skin));
    Assets::load(&Sources::of(&mix).unwrap(), mix.colors(), OPTIONS)
}

/// Pictures of the spinner, the HUD, the countdown, a break, song select
/// and results, to look at: `PREVIEW_SKIN=<skin folder>
/// PREVIEW_OUT=<folder> [GAMEPLAY_MAP=<.osu>] cargo test draws_the_hud --
/// --ignored`.
#[test]
#[ignore = "needs PREVIEW_SKIN and PREVIEW_OUT"]
fn draws_the_hud() {
    let skin_dir =
        std::path::PathBuf::from(std::env::var_os("PREVIEW_SKIN").expect("PREVIEW_SKIN"));
    let out = std::path::PathBuf::from(std::env::var_os("PREVIEW_OUT").expect("PREVIEW_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    let osu = skin_dir.parent().and_then(Path::parent).unwrap();
    let name = skin_dir.file_name().unwrap().to_string_lossy().into_owned();
    let real = skin::list(osu)
        .unwrap()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap();
    let old = assets_of_skin(Arc::new(real));
    let rig_root = tempfile::tempdir().unwrap();
    let rig_old = assets_of_skin(rig_skin(&skin_dir, rig_root.path(), true));
    let new = assets_of_skin(rig_skin(&skin_dir, rig_root.path(), false));

    let demo = loaded(include_str!("../demo.osu"));
    let fixture = loaded(include_str!("../../osu/beatmap/fixtures/all_kinds.osu"));
    let dense =
        std::env::var_os("GAMEPLAY_MAP").map(|path| LoadedMap::load(Path::new(&path)).unwrap());
    let stage = Stage::new(1024, 768);
    let shoot =
        |file: &str, map: &LoadedMap, assets: &Assets, t: f64, screen: Screen, keys: bool| {
            let play = play_at(map, t);
            let trail = Trail::new(play.cursor);
            let moment = Moment {
                play: &play,
                trail: &trail,
                background: map.background.as_ref(),
                screen,
                opacity: 1.0,
                key_overlay: keys,
            };
            let draws = draw(&moment, assets, &stage);
            let mut image =
                crate::preview::raster::render(stage.width, stage.height, [0.05; 3], &draws);
            for p in image.pixels_mut() {
                p.0.swap(0, 2);
            }
            image.save(out.join(file)).unwrap();
        };
    shoot(
        "spinner-old.png",
        &demo,
        &rig_old,
        10100.0,
        Screen::Gameplay,
        false,
    );
    shoot(
        "spinner-old-end.png",
        &demo,
        &rig_old,
        10650.0,
        Screen::Gameplay,
        false,
    );
    shoot(
        "spinner-new.png",
        &demo,
        &new,
        10100.0,
        Screen::Gameplay,
        false,
    );
    shoot(
        "spinner-new-end.png",
        &demo,
        &new,
        10650.0,
        Screen::Gameplay,
        false,
    );
    shoot(
        "countdown-3.png",
        &demo,
        &new,
        1500.0,
        Screen::Gameplay,
        false,
    );
    shoot(
        "countdown-go.png",
        &demo,
        &new,
        2950.0,
        Screen::Gameplay,
        false,
    );
    shoot(
        "break-pass.png",
        &fixture,
        &new,
        11050.0,
        Screen::Gameplay,
        false,
    );
    shoot(
        "song-select.png",
        &demo,
        &old,
        3000.0,
        Screen::SongSelect,
        false,
    );
    let map = dense.as_ref().unwrap_or(&demo);
    let middle = (map.map.start + map.map.end) / 2.0;
    shoot(
        "hud-dashlaps.png",
        map,
        &old,
        middle,
        Screen::Gameplay,
        true,
    );
    shoot("hud-old.png", map, &rig_old, middle, Screen::Gameplay, true);
    shoot("hud-new.png", map, &new, middle, Screen::Gameplay, true);
    shoot(
        "results.png",
        map,
        &old,
        map.map.end + 100.0,
        Screen::Results,
        false,
    );
    // The first time the combo reaches 100, a moment later.
    let mut t = map.map.start;
    while t < map.map.end && play_at(map, t).score.combo < 100 {
        t += 50.0;
    }
    shoot(
        "combo-burst.png",
        map,
        &new,
        t + 300.0,
        Screen::Gameplay,
        true,
    );
}
