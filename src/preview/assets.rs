//! The images and options of a skin that the preview needs, resolved the way
//! osu! stable does.

use std::path::Path;
use std::sync::Arc;

use image::{Rgba, RgbaImage};
use rayon::prelude::*;

use super::raster::{Color, Texture, WHITE};
use crate::osu::install;
use crate::osu::skin::color::{Color as SkinColor, Colors, Rgb};
use crate::osu::skin::element::{self, ElementId, Font, Group};
use crate::osu::skin::{Skin, Target};

type Image = Arc<Texture>;

/// Where each element of the mix comes from.
#[derive(Clone)]
pub struct Sources {
    pub base: Arc<Skin>,
    /// The skin of each element, by its place in the table.
    elements: Vec<Arc<Skin>>,
    /// Where the options of the slider track come from.
    slider_group: Arc<Skin>,
}

impl PartialEq for Sources {
    fn eq(&self, other: &Self) -> bool {
        // A reload makes new skins, which may have changed on disk.
        fn all(sources: &Sources) -> impl Iterator<Item = *const Skin> + '_ {
            let skins = [&sources.base, &sources.slider_group].into_iter();
            skins.chain(&sources.elements).map(Arc::as_ptr)
        }
        all(self).eq(all(other))
    }
}

impl Sources {
    /// The base for everything, except what `swap` gives for a group or for an
    /// element, which wins over its group.
    pub fn new(base: &Arc<Skin>, swap: impl Fn(Target) -> Option<Arc<Skin>>) -> Self {
        let group = |group| swap(Target::Group(group)).unwrap_or_else(|| base.clone());
        let element =
            |id: ElementId| swap(Target::Element(id)).unwrap_or_else(|| group(id.element().group));
        Self {
            base: base.clone(),
            elements: ElementId::all().map(element).collect(),
            slider_group: group(Group::Sliders),
        }
    }

    /// The skin that gives the element of this file name, such as `sliderb`.
    pub fn element(&self, name: &str) -> &Arc<Skin> {
        ElementId::named(name).map_or(&self.base, |id| &self.elements[id.index()])
    }

    /// The skin that gives this font.
    pub fn font(&self, font: Font) -> &Arc<Skin> {
        &self.elements[ElementId::of_font(font).index()]
    }

    /// The skins of the hitsounds and of the combo break.
    pub fn sounds(&self) -> (&Arc<Skin>, &Arc<Skin>) {
        let of = |file: &str| {
            let mut owners = element::owners(file, self.base.fonts());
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
    /// 1 to 4.
    pub numbers: [Option<Image>; 4],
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
}

impl Assets {
    pub fn load(sources: &Sources, options: Options) -> Self {
        let base = &sources.base;
        let from = |name: &str| sources.element(name);
        let own = |name: &str| image(from(name), name);
        let flag = |skin: &Skin, key: &str, default: bool| {
            skin.setting(key).map_or(default, |v| v.trim() != "0")
        };

        let hit_circle = Circle {
            base: own("hitcircle").unwrap_or_else(|| disc(59.0, 0.0, 0.8)),
            overlay: own("hitcircleoverlay").or_else(|| {
                // Only if the circle is osu!'s own too.
                from("hitcircle")
                    .image("hitcircle")
                    .is_none()
                    .then(|| disc(59.0, 53.0, 1.0))
            }),
        };
        // With its own image, a slider circle no longer uses hitcircleoverlay.
        let slider_circle = |name: &str| match own(name) {
            Some(base) => Circle {
                base,
                overlay: own(&format!("{name}overlay")),
            },
            None => hit_circle.clone(),
        };
        let ball = from("sliderb");
        let own_ball_color = ball.colors.get(SkinColor::SliderBall).map(shade);
        let ball_tint = if flag(ball, "AllowSliderBallTint", false) && options.tint_slider_ball {
            None
        } else {
            Some(own_ball_color.unwrap_or(WHITE))
        };
        let names = [
            "hit0", "hit50", "hit100", "hit300", "hit100k", "hit300k", "hit300g",
        ];
        let mut hits = names.map(|name| frames(from(name), name, "-"));
        for (special, plain) in [(4, 2), (5, 3), (6, 3)] {
            if hits[special].is_empty() {
                hits[special] = hits[plain].clone();
            }
        }

        Self {
            options,
            version: version(base),
            combo_colors: combo_colors(&base.colors),
            frame_rate: base
                .setting("AnimationFramerate")
                .and_then(|v| v.trim().parse().ok())
                .filter(|rate| *rate > 0.0),

            cursor: own("cursor").unwrap_or_else(|| disc(14.0, 0.0, 1.0)),
            cursor_middle: own("cursormiddle"),
            cursor_trail: own("cursortrail"),
            cursor_rotates: flag(from("cursor"), "CursorRotate", true),
            cursor_expands: flag(from("cursor"), "CursorExpand", true),
            cursor_centered: flag(from("cursor"), "CursorCentre", true),
            trail_rotates: flag(from("cursortrail"), "CursorTrailRotate", true),

            slider_head: slider_circle("sliderstartcircle"),
            slider_end: slider_circle("sliderendcircle"),
            hit_circle,
            approach_circle: own("approachcircle").unwrap_or_else(|| disc(62.0, 58.0, 1.0)),
            numbers: [1, 2, 3, 4].map(|digit| {
                let path = sources.font(Font::Circle).circle_number(digit)?;
                Texture::load(&path).map(Arc::new)
            }),
            overlay_above_number: ["HitCircleOverlayAboveNumber", "HitCircleOverlayAboveNumer"]
                .iter()
                .find_map(|key| from("hitcircleoverlay").setting(key))
                .is_none_or(|v| v.trim() != "0"),
            follow_point: frames(from("followpoint"), "followpoint", "-"),

            slider_ball: some_frames(frames(ball, "sliderb", ""), || disc(56.0, 48.0, 1.0)),
            ball_flips: flag(ball, "SliderBallFlip", true),
            ball_tint,
            follow_circle: some_frames(
                frames(from("sliderfollowcircle"), "sliderfollowcircle", "-"),
                || disc(120.0, 114.0, 0.8),
            ),
            reverse_arrow: own("reversearrow").unwrap_or_else(arrow),
            slider_tick: own("sliderscorepoint"),
            slider_border: border(&sources.slider_group.colors),
            slider_track: track(&sources.slider_group.colors),

            judgements: hits,
            particle_300: own("particle300"),
        }
    }

    /// Takes the colors of the mix, without reading any image again.
    pub fn paint(&mut self, colors: &Colors) {
        self.combo_colors = combo_colors(colors);
        self.slider_border = border(colors);
        self.slider_track = track(colors);
        // `None` is a ball tinted with the combo color, whatever the skin says.
        if self.ball_tint.is_some() {
            let own = colors.get(SkinColor::SliderBall).map(shade);
            self.ball_tint = Some(own.unwrap_or(WHITE));
        }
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

fn shade(rgb: Rgb) -> Color {
    rgb.map(|channel| f32::from(channel) / 255.0)
}

fn combo_colors(colors: &Colors) -> Vec<Color> {
    colors.combo_shown().iter().copied().map(shade).collect()
}

fn border(colors: &Colors) -> Color {
    colors.get(SkinColor::SliderBorder).map_or(WHITE, shade)
}

fn track(colors: &Colors) -> Option<Color> {
    colors.get(SkinColor::SliderTrack).map(shade)
}

/// A plain disc or ring, for elements the skin leaves to osu!'s own skin,
/// which can't be redistributed.
fn disc(outer: f32, inner: f32, alpha: f32) -> Image {
    let size = (outer * 2.0 + 4.0).ceil() as u32 * 2;
    let center = size as f32 / 2.0 - 0.5;
    let image = RgbaImage::from_fn(size, size, |x, y| {
        let d = (x as f32 - center).hypot(y as f32 - center) / 2.0;
        let edge = (outer - d + 0.5).clamp(0.0, 1.0);
        let hole = if inner > 0.0 {
            (d - inner + 0.5).clamp(0.0, 1.0)
        } else {
            1.0
        };
        Rgba([255, 255, 255, (edge * hole * alpha * 255.0) as u8])
    });
    Arc::new(Texture::new(image, 2.0))
}

/// A plain arrow pointing right.
fn arrow() -> Image {
    let image = RgbaImage::from_fn(256, 256, |x, y| {
        let (x, y) = (x as f32 - 104.0, (y as f32 - 127.5).abs());
        let inside = (x + y - 52.0).abs() < 13.0 && x > -8.0;
        Rgba([255, 255, 255, if inside { 255 } else { 0 }])
    });
    Arc::new(Texture::new(image, 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let ball = Target::Element(ElementId::named("sliderb").unwrap());
        let sources = Sources::new(&base, |target| match target {
            Target::Group(Group::Sliders) => Some(a.clone()),
            _ if target == ball => Some(b.clone()),
            _ => None,
        });

        assert_eq!(sources.element("sliderb").name, "b");
        assert_eq!(sources.element("sliderfollowcircle").name, "a");
        assert_eq!(sources.element("cursor").name, "base");
        let options = Options {
            cursor_size: 1.0,
            snaking_sliders: true,
            tint_slider_ball: false,
        };
        let assets = Assets::load(&sources, options);
        assert_eq!(assets.ball_tint, Some([0.4, 0.0, 0.0]), "the ball's");
        assert_eq!(assets.slider_border, [0.2, 0.0, 0.0], "the group's");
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
        let mut assets = Assets::load(&Sources::new(&base, |_| None), options);

        assets.paint(&Colors::read(
            "[Colours]\nCombo1: 51,0,0\nCombo2: 102,0,0\nSliderBorder: 0,51,0\n\
             SliderTrackOverride: 0,0,51\nSliderBall: 255,0,255\n",
        ));

        assert_eq!(assets.combo_colors, [[0.2, 0.0, 0.0], [0.4, 0.0, 0.0]]);
        assert_eq!(assets.slider_border, [0.0, 0.2, 0.0]);
        assert_eq!(assets.slider_track, Some([0.0, 0.0, 0.2]));
        assert_eq!(assets.ball_tint, Some([1.0, 0.0, 1.0]));

        assets.paint(&Colors::default());

        assert_eq!(assets.combo_colors.len(), 4);
        assert_eq!(assets.slider_border, WHITE);
        assert_eq!(assets.slider_track, None);
        assert_eq!(assets.ball_tint, Some(WHITE));
    }
}
