//! The images and options of a skin that the preview needs, resolved the way
//! osu! stable does.

use std::path::Path;
use std::sync::Arc;

use rayon::prelude::*;

use super::raster::{Color, Texture, WHITE};
use crate::osu::install;
use crate::osu::skin::color::{Color as SkinColor, Colors, Rgb};
use crate::osu::skin::element::{self, ElementId, Font};
use crate::osu::skin::{Mix, Skin, Target};

pub mod hud;
pub mod screens;
mod shapes;
pub mod spinner;

use hud::Hud;
use screens::Screens;
use spinner::Spinner;

use shapes::{arrow, disc};

type Image = Arc<Texture>;

/// The skin each element of a mix is taken from.
#[derive(Clone)]
pub struct Sources {
    pub base: Arc<Skin>,
    /// The skin of each element, by its place in the table.
    elements: Vec<Arc<Skin>>,
}

impl PartialEq for Sources {
    fn eq(&self, other: &Self) -> bool {
        // A reload makes new skins, which may have changed on disk.
        fn all(sources: &Sources) -> impl Iterator<Item = *const Skin> + '_ {
            let skins = std::iter::once(&sources.base);
            skins.chain(&sources.elements).map(Arc::as_ptr)
        }
        all(self).eq(all(other))
    }
}

impl Sources {
    /// Nothing to show until the mix has a base.
    pub fn of(mix: &Mix) -> Option<Self> {
        let base = mix.base()?;
        let skin_of = |id| mix.source(Target::Element(id)).unwrap_or(base).clone();
        Some(Self {
            base: base.clone(),
            elements: ElementId::all().map(skin_of).collect(),
        })
    }

    /// The base skin alone, as it was before anything was mixed in.
    pub fn base_only(&self) -> Self {
        Self {
            base: self.base.clone(),
            elements: vec![self.base.clone(); self.elements.len()],
        }
    }

    /// The skin that gives the element of this file name, such as `sliderb`.
    pub fn skin_of_element(&self, name: &str) -> &Arc<Skin> {
        ElementId::of_image_name(name).map_or(&self.base, |id| &self.elements[id.index()])
    }

    pub fn skin_of_font(&self, font: Font) -> &Arc<Skin> {
        &self.elements[ElementId::of_font(font).index()]
    }

    /// The skins of the hitsounds and of the combo break.
    pub fn sound_skins(&self) -> (&Arc<Skin>, &Arc<Skin>) {
        let of = |file: &str| {
            let mut owners = element::elements_of_file(file, self.base.fonts());
            owners
                .next()
                .map_or(&self.base, |id| &self.elements[id.index()])
        };
        (of("normal-hitnormal.wav"), of("combobreak.wav"))
    }
}

/// How the player set up osu! itself.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub cursor_size: f32,
    pub snaking_sliders: bool,
    /// "Use combo color as tint for slider ball".
    pub tint_slider_ball: bool,
}

impl Options {
    pub fn read(osu_dir: &Path) -> Self {
        let get = |key: &str| install::option(osu_dir, key);
        let on = |key: &str, default: bool| get(key).map_or(default, |v| v == "1");
        Self {
            cursor_size: get("CursorSize")
                .and_then(|v| v.parse().ok())
                .filter(|size: &f32| (0.1..=4.0).contains(size))
                .unwrap_or(1.0),
            snaking_sliders: on("SnakingSliders", true),
            tint_slider_ball: on("ComboColourSliderBall", true),
        }
    }
}

/// The circle under the number, and what goes over it.
#[derive(Clone)]
pub struct Circle {
    pub base: Image,
    pub overlay: Option<Image>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Judgement {
    Miss,
    Hit50,
    Hit100,
    Hit300,
    /// The last hit of a combo with 100s but nothing worse.
    Katu100,
    Katu300,
    /// The last hit of a combo of only 300s.
    Geki,
}

#[derive(Clone)]
pub struct Assets {
    pub options: Options,
    /// From skin.ini. 1.0 and older draw a few things differently.
    pub version: f32,
    pub combo_colors: Vec<Color>,
    /// Frames per second of most animations. `None` makes them last a second.
    pub frame_rate: Option<f32>,

    pub cursor: Image,
    pub cursor_middle: Option<Image>,
    pub cursor_trail: Option<Image>,
    pub cursor_rotates: bool,
    pub cursor_expands: bool,
    pub cursor_centered: bool,
    pub trail_rotates: bool,

    pub hit_circle: Circle,
    pub slider_head: Circle,
    pub slider_end: Circle,
    pub approach_circle: Image,
    /// The digits 0 to 9 of the combo numbers.
    pub numbers: [Option<Image>; 10],
    /// `HitCircleOverlap`: how far each digit moves left onto the one
    /// before, in the digits' own pixels. -2 leaves a gap of 2.
    pub number_overlap: f32,
    pub overlay_above_number: bool,
    pub follow_point: Vec<Image>,

    pub slider_ball: Vec<Image>,
    pub ball_flips: bool,
    /// `None` takes the combo color.
    pub ball_tint: Option<Color>,
    pub follow_circle: Vec<Image>,
    pub reverse_arrow: Image,
    pub slider_tick: Option<Image>,
    pub slider_border: Color,
    /// `None` takes the combo color.
    pub slider_track: Option<Color>,

    judgements: [Vec<Image>; 7],
    pub particle_300: Option<Image>,

    // The scene draws these once it shows spinners and the screens.
    #[cfg_attr(not(test), allow(dead_code))]
    pub spinner: Spinner,
    pub hud: Hud,
    #[cfg_attr(not(test), allow(dead_code))]
    pub screens: Screens,
}

impl Assets {
    pub fn load(sources: &Sources, colors: &Colors, options: Options) -> Self {
        let base = &sources.base;
        let skin_for = |name: &str| sources.skin_of_element(name);
        // The parts with the most images load beside the rest.
        let ((judgements, follow_point), (spinner, (hud, screens))) = rayon::join(
            || {
                let follow_point = || frames(skin_for("followpoint"), "followpoint", "-");
                rayon::join(|| judgement_frames(sources), follow_point)
            },
            || {
                let others = || rayon::join(|| Hud::load(sources), || Screens::load(sources));
                rayon::join(|| Spinner::load(sources), others)
            },
        );
        let chosen_image = |name: &str| image(skin_for(name), name);

        let hit_circle = hit_circle(sources);
        // With its own image, a slider circle no longer uses hitcircleoverlay.
        let slider_circle = |name: &str| match chosen_image(name) {
            Some(base) => Circle {
                base,
                overlay: chosen_image(&format!("{name}overlay")),
            },
            None => hit_circle.clone(),
        };
        let ball = skin_for("sliderb");
        let tinted_by_combo = flag(ball, "AllowSliderBallTint", false) && options.tint_slider_ball;

        let mut assets = Self {
            options,
            version: version(base),
            frame_rate: base
                .setting("AnimationFramerate")
                .and_then(|v| v.trim().parse().ok())
                .filter(|rate| *rate > 0.0),

            cursor: chosen_image("cursor").unwrap_or_else(|| disc(14.0, 0.0, 1.0)),
            cursor_middle: chosen_image("cursormiddle"),
            cursor_trail: chosen_image("cursortrail"),
            cursor_rotates: flag(skin_for("cursor"), "CursorRotate", true),
            cursor_expands: flag(skin_for("cursor"), "CursorExpand", true),
            cursor_centered: flag(skin_for("cursor"), "CursorCentre", true),
            trail_rotates: flag(skin_for("cursortrail"), "CursorTrailRotate", true),

            slider_head: slider_circle("sliderstartcircle"),
            slider_end: slider_circle("sliderendcircle"),
            hit_circle,
            approach_circle: chosen_image("approachcircle")
                .unwrap_or_else(|| disc(62.0, 58.0, 1.0)),
            numbers: circle_numbers(sources),
            number_overlap: sources
                .skin_of_font(Font::Circle)
                .setting("HitCircleOverlap")
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(-2.0),
            overlay_above_number: ["HitCircleOverlayAboveNumber", "HitCircleOverlayAboveNumer"]
                .iter()
                .find_map(|key| skin_for("hitcircleoverlay").setting(key))
                .is_none_or(|v| v.trim() != "0"),
            follow_point,

            slider_ball: some_frames(frames(ball, "sliderb", ""), || disc(56.0, 48.0, 1.0)),
            ball_flips: flag(ball, "SliderBallFlip", true),
            follow_circle: some_frames(
                frames(skin_for("sliderfollowcircle"), "sliderfollowcircle", "-"),
                || disc(120.0, 114.0, 0.8),
            ),
            reverse_arrow: chosen_image("reversearrow").unwrap_or_else(arrow),
            slider_tick: chosen_image("sliderscorepoint"),

            judgements,
            particle_300: chosen_image("particle300"),
            spinner,
            hud,
            screens,

            // Set just below, apart from the ball's, which is only there to say
            // that it takes a color of the skin.
            combo_colors: Vec::new(),
            ball_tint: (!tinted_by_combo).then_some(WHITE),
            slider_border: WHITE,
            slider_track: None,
        };
        assets.apply_colors(colors);
        assets
    }

    /// Takes the colors of the mix, without reading any image again.
    pub fn apply_colors(&mut self, colors: &Colors) {
        let to_float = |color| colors.get(color).map(to_float_color);
        let combo = colors.combo_shown().iter().copied();
        self.combo_colors = combo.map(to_float_color).collect();
        self.slider_border = to_float(SkinColor::SliderBorder).unwrap_or(WHITE);
        self.slider_track = to_float(SkinColor::SliderTrack);
        // `None` is a ball tinted with the combo color, whatever the skin says.
        if self.ball_tint.is_some() {
            self.ball_tint = Some(to_float(SkinColor::SliderBall).unwrap_or(WHITE));
        }
        self.spinner.apply_colors(colors);
        self.hud.apply_colors(colors);
        self.screens.apply_colors(colors);
    }

    pub fn judgement(&self, judgement: Judgement) -> &[Image] {
        &self.judgements[judgement as usize]
    }

    /// The frame to show of an animation that repeats.
    pub fn frame<'a>(&self, frames: &'a [Image], elapsed: f32) -> &'a Image {
        let rate = self.frame_rate.unwrap_or(frames.len() as f32);
        &frames[(elapsed * rate / 1000.0) as usize % frames.len()]
    }

    /// Color of the combo number `combo`, counted from 0.
    pub fn combo_color(&self, combo: usize) -> Color {
        // The first combo of a beatmap uses the second color.
        self.combo_colors[(combo + 1) % self.combo_colors.len()]
    }
}

fn image(skin: &Skin, name: &str) -> Option<Image> {
    Texture::load(&skin.image(name)?).map(Arc::new)
}

/// Several images at once, each from the skin it was chosen from.
fn chosen_images<const N: usize>(sources: &Sources, names: [&str; N]) -> [Option<Image>; N] {
    let loaded: Vec<Option<Image>> = names
        .par_iter()
        .map(|name| image(sources.skin_of_element(name), name))
        .collect();
    let mut loaded = loaded.into_iter();
    std::array::from_fn(|_| loaded.next().flatten())
}

/// The frames of an animation (`name-0`, `name-1`…), or the still image.
fn frames(skin: &Skin, name: &str, separator: &str) -> Vec<Image> {
    let paths: Vec<_> = (0..)
        .map_while(|n| skin.image(&format!("{name}{separator}{n}")))
        .collect();
    if paths.is_empty() {
        return image(skin, name).into_iter().collect();
    }
    paths
        .par_iter()
        .filter_map(|path| Texture::load(path).map(Arc::new))
        .collect()
}

fn some_frames(frames: Vec<Image>, default: impl FnOnce() -> Image) -> Vec<Image> {
    if frames.is_empty() {
        vec![default()]
    } else {
        frames
    }
}

fn version(skin: &Skin) -> f32 {
    if !skin.has_ini() {
        // No skin.ini at all counts as the newest version.
        return 2.7;
    }
    match skin.setting("Version").map(str::trim) {
        None => 1.0,
        Some(v) if v.eq_ignore_ascii_case("latest") => 2.7,
        Some(v) => v.parse().unwrap_or(1.0),
    }
}

fn to_float_color(rgb: Rgb) -> Color {
    rgb.map(|channel| f32::from(channel) / 255.0)
}

/// An option of the skin.ini that is on unless it is "0".
fn flag(skin: &Skin, key: &str, default: bool) -> bool {
    skin.setting(key).map_or(default, |v| v.trim() != "0")
}

fn hit_circle(sources: &Sources) -> Circle {
    let circle = sources.skin_of_element("hitcircle");
    let overlay = sources.skin_of_element("hitcircleoverlay");
    Circle {
        base: image(circle, "hitcircle").unwrap_or_else(|| disc(59.0, 0.0, 0.8)),
        overlay: image(overlay, "hitcircleoverlay").or_else(|| {
            // Only if the circle is osu!'s own too.
            let has_own_circle = circle.image("hitcircle").is_some();
            (!has_own_circle).then(|| disc(59.0, 53.0, 1.0))
        }),
    }
}

fn circle_numbers(sources: &Sources) -> [Option<Image>; 10] {
    let skin = sources.skin_of_font(Font::Circle);
    let loaded: Vec<Option<Image>> = (0..10u8)
        .into_par_iter()
        .map(|digit| Texture::load(&skin.circle_number(digit)?).map(Arc::new))
        .collect();
    let mut loaded = loaded.into_iter();
    std::array::from_fn(|_| loaded.next().flatten())
}

/// The frames of each judgement, in the order of [`Judgement`].
fn judgement_frames(sources: &Sources) -> [Vec<Image>; 7] {
    let names = [
        "hit0", "hit50", "hit100", "hit300", "hit100k", "hit300k", "hit300g",
    ];
    let mut hits = names.map(|name| frames(sources.skin_of_element(name), name, "-"));
    // A skin without the special ones shows the plain ones.
    for (special, plain) in [(4, 2), (5, 3), (6, 3)] {
        if hits[special].is_empty() {
            hits[special] = hits[plain].clone();
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osu::skin::element::Group;
    use hud::digits;
    use image::RgbaImage;
    use screens::Grade;
    use spinner::SpinnerStyle;

    /// A skin whose ball color says which one it is.
    fn skin(root: &Path, name: &str, red: u8) -> Arc<Skin> {
        let folder = root.join("Skins").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let ini = format!("[Colours]\nSliderBall: {red},0,0\nSliderBorder: {red},0,0\n");
        std::fs::write(folder.join("skin.ini"), ini).unwrap();
        let skins = crate::osu::skin::list(root).unwrap();
        Arc::new(skins.into_iter().find(|s| s.name == name).unwrap())
    }

    #[test]
    fn the_preview_takes_each_element_from_where_it_was_chosen() {
        let root = tempfile::tempdir().unwrap();
        let (base, a, b) = (
            skin(root.path(), "base", 0),
            skin(root.path(), "a", 51),
            skin(root.path(), "b", 102),
        );
        let ball = Target::Element(ElementId::of_image_name("sliderb").unwrap());
        let mut mix = Mix::new(Some(base.clone()));
        mix.choose(Target::Group(Group::Sliders), a);
        mix.choose(ball, b);
        let sources = Sources::of(&mix).unwrap();

        assert_eq!(sources.skin_of_element("sliderb").name, "b");
        assert_eq!(sources.skin_of_element("sliderfollowcircle").name, "a");
        assert_eq!(sources.skin_of_element("cursor").name, "base");
        let options = Options {
            cursor_size: 1.0,
            snaking_sliders: true,
            tint_slider_ball: false,
        };
        let assets = Assets::load(&sources, mix.colors(), options);
        assert_eq!(assets.ball_tint, Some([0.4, 0.0, 0.0]), "the ball's");
        assert_eq!(assets.slider_border, [0.2, 0.0, 0.0], "the group's");
    }

    #[test]
    fn before_the_mix_every_element_is_the_base_skins() {
        let root = tempfile::tempdir().unwrap();
        let (base, a) = (skin(root.path(), "base", 0), skin(root.path(), "a", 51));
        let mut mix = Mix::new(Some(base));
        mix.choose(Target::Group(Group::Sliders), a);

        let before = Sources::of(&mix).unwrap().base_only();

        assert_eq!(before.skin_of_element("sliderb").name, "base");
        assert_eq!(before.skin_of_font(Font::Score).name, "base");
    }

    #[test]
    fn the_preview_is_painted_with_the_colors_of_the_mix() {
        let root = tempfile::tempdir().unwrap();
        let base = skin(root.path(), "base", 0);
        let options = Options {
            cursor_size: 1.0,
            snaking_sliders: true,
            tint_slider_ball: true,
        };
        let mix = Mix::new(Some(base.clone()));
        let sources = Sources::of(&mix).unwrap();
        let mut assets = Assets::load(&sources, mix.colors(), options);

        assets.apply_colors(&Colors::read(
            "[Colours]\nCombo1: 51,0,0\nCombo2: 102,0,0\nSliderBorder: 0,51,0\n\
             SliderTrackOverride: 0,0,51\nSliderBall: 255,0,255\n",
        ));

        assert_eq!(assets.combo_colors, [[0.2, 0.0, 0.0], [0.4, 0.0, 0.0]]);
        assert_eq!(assets.slider_border, [0.0, 0.2, 0.0]);
        assert_eq!(assets.slider_track, Some([0.0, 0.0, 0.2]));
        assert_eq!(assets.ball_tint, Some([1.0, 0.0, 1.0]));

        assets.apply_colors(&Colors::default());

        assert_eq!(assets.combo_colors.len(), 4);
        assert_eq!(assets.slider_border, WHITE);
        assert_eq!(assets.slider_track, None);
        assert_eq!(assets.ball_tint, Some(WHITE));
    }

    /// A skin of blank images of these widths, by file name.
    fn skin_of_images(root: &Path, name: &str, ini: &str, images: &[(&str, u32)]) -> Arc<Skin> {
        let folder = root.join("Skins").join(name);
        for (file, width) in images {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            RgbaImage::new(*width, 4).save(&path).unwrap();
        }
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("skin.ini"), ini).unwrap();
        let skins = crate::osu::skin::list(root).unwrap();
        Arc::new(skins.into_iter().find(|s| s.name == name).unwrap())
    }

    fn load_alone(skin: Arc<Skin>) -> Assets {
        let mix = Mix::new(Some(skin));
        let options = Options {
            cursor_size: 1.0,
            snaking_sliders: true,
            tint_slider_ball: true,
        };
        Assets::load(&Sources::of(&mix).unwrap(), mix.colors(), options)
    }

    fn is_new_style(assets: &Assets) -> bool {
        matches!(assets.spinner.style, SpinnerStyle::New(_))
    }

    #[test]
    fn old_skins_get_the_old_spinner() {
        let root = tempfile::tempdir().unwrap();
        let top = [("spinner-top.png", 8)];
        let version_1 = skin_of_images(root.path(), "v1", "[General]\nName: v1\n", &top);
        let with_background = skin_of_images(
            root.path(),
            "background",
            "[General]\nVersion: 2.5\n",
            &[("spinner-top.png", 8), ("spinner-background.png", 8)],
        );

        assert!(!is_new_style(&load_alone(version_1)));
        assert!(!is_new_style(&load_alone(with_background)));
    }

    #[test]
    fn skins_with_spinner_top_get_the_new_spinner() {
        let root = tempfile::tempdir().unwrap();
        let ini = "[General]\nVersion: 2.5\n";
        let skin = skin_of_images(root.path(), "new", ini, &[("spinner-top.png", 8)]);
        let without_top = skin_of_images(root.path(), "none", ini, &[]);

        let assets = load_alone(skin);
        let SpinnerStyle::New(spinner) = &assets.spinner.style else {
            panic!("the old style");
        };
        assert_eq!(spinner.top.width(), 8.0, "the skin's own");
        assert!(!is_new_style(&load_alone(without_top)));
    }

    #[test]
    fn score_digits_respect_overlap_and_prefix() {
        let root = tempfile::tempdir().unwrap();
        let ini = "[Fonts]\nScorePrefix: nums\\s\nScoreOverlap: 2\n\
                   ComboPrefix: c\nComboOverlap: -3\n";
        let files = [
            ("nums/s-1.png", 10),
            ("nums/s-5.png", 14),
            ("nums/s-dot.png", 4),
            ("score-1.png", 30),
            ("c-1.png", 10),
        ];
        let assets = load_alone(skin_of_images(root.path(), "a", ini, &files));
        let lefts = |placed: Vec<(&Arc<Texture>, f32)>| {
            placed
                .into_iter()
                .map(|(image, x)| (image.width(), x))
                .collect::<Vec<_>>()
        };

        // The score's digits are as wide as its 5, punctuation is not.
        let score = digits(&assets.hud.score_font, "15.7");
        assert_eq!(lefts(score), [(10.0, 2.0), (14.0, 12.0), (4.0, 24.0)]);
        let combo = digits(&assets.hud.combo_font, "11x");
        assert_eq!(lefts(combo), [(10.0, 0.0), (10.0, 13.0)], "a gap, no x");
    }

    #[test]
    fn hit300g_falls_back_to_hit300() {
        let root = tempfile::tempdir().unwrap();
        let skin = skin_of_images(
            root.path(),
            "a",
            "",
            &[("hit300.png", 6), ("hit100k.png", 3)],
        );
        let assets = load_alone(skin);

        let first = |judgement| assets.judgement(judgement)[0].clone();
        assert!(Arc::ptr_eq(
            &first(Judgement::Geki),
            &first(Judgement::Hit300)
        ));
        assert!(Arc::ptr_eq(
            &first(Judgement::Katu300),
            &first(Judgement::Hit300)
        ));
        assert_eq!(first(Judgement::Katu100).width(), 3.0, "its own");
    }

    #[test]
    fn a_part_comes_from_the_skin_it_was_chosen_from() {
        let root = tempfile::tempdir().unwrap();
        let base = skin_of_images(
            root.path(),
            "base",
            "",
            &[
                ("scorebar-bg.png", 7),
                ("score-1.png", 5),
                ("ranking-a.png", 11),
            ],
        );
        let chosen = skin_of_images(
            root.path(),
            "chosen",
            "",
            &[
                ("score-1.png", 9),
                ("scorebar-bg.png", 1),
                ("ranking-a.png", 1),
            ],
        );
        let mut mix = Mix::new(Some(base));
        mix.choose(Target::Element(ElementId::of_font(Font::Score)), chosen);
        let options = Options {
            cursor_size: 1.0,
            snaking_sliders: true,
            tint_slider_ball: true,
        };
        let assets = Assets::load(&Sources::of(&mix).unwrap(), mix.colors(), options);

        let one = assets.hud.score_font.digits[1].as_ref().unwrap();
        assert_eq!(one.width(), 9.0, "the chosen skin's font");
        assert_eq!(assets.hud.health.background.width(), 7.0, "the base's bar");
        let grade = assets.screens.ranking.grade(Grade::A).unwrap();
        assert_eq!(grade.width(), 11.0, "the base's grade");
    }

    #[test]
    fn missing_hud_elements_have_their_fallbacks() {
        let root = tempfile::tempdir().unwrap();
        let ini = "[Fonts]\nComboPrefix: hide\n";
        let assets = load_alone(skin_of_images(root.path(), "bare", ini, &[]));
        let hud = &assets.hud;

        // Plain shapes where osu! would use its own images.
        assert!(hud.score_font.digits.iter().all(Option::is_some));
        assert!(hud.score_font.percent.is_some() && hud.score_font.dot.is_some());
        assert!(!hud.health.fill.is_empty());
        assert!(!hud.health.new_style(), "no marker");
        // A made-up prefix hides the combo, in osu! too.
        assert!(hud.combo_font.digits.iter().all(Option::is_none));
        assert!(digits(&hud.combo_font, "12x").is_empty());
        // Words and drawings are left out.
        assert!(hud.countdown.ready.is_none() && hud.section_pass.is_none());
        assert!(hud.combo_bursts.is_empty() && hud.skip.is_empty());
        assert_eq!(hud.key_overlay_text, [0.0, 0.0, 0.0], "osu!'s black");
    }
}

#[cfg(test)]
mod measure {
    use super::*;

    #[test]
    #[ignore = "measurement: needs PREVIEW_SKIN to name a skin folder"]
    fn times_loading_a_real_skin() {
        let dir = std::path::PathBuf::from(std::env::var("PREVIEW_SKIN").expect("PREVIEW_SKIN"));
        let osu_dir = dir.parent().and_then(Path::parent).unwrap();
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let skins = crate::osu::skin::list(osu_dir).unwrap();
        let skin = Arc::new(skins.into_iter().find(|s| s.name == name).unwrap());
        let mix = Mix::new(Some(skin));
        let sources = Sources::of(&mix).unwrap();
        let options = Options {
            cursor_size: 1.0,
            snaking_sliders: true,
            tint_slider_ball: true,
        };
        let resident_kb = || {
            let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
            let pages = statm.split(' ').nth(1).and_then(|n| n.parse::<u64>().ok());
            pages.unwrap_or(0) * 4
        };
        let before = resident_kb();
        // The first load also warms the disk cache.
        let first = Assets::load(&sources, mix.colors(), options);
        let resident = resident_kb().saturating_sub(before);
        drop(first);
        let mut times = Vec::new();
        for _ in 0..7 {
            let started = std::time::Instant::now();
            drop(Assets::load(&sources, mix.colors(), options));
            times.push(started.elapsed());
        }
        times.sort();
        println!(
            "Assets::load: median {:?}, min {:?}; the first one made {resident} KB more resident",
            times[3], times[0],
        );
    }
}
