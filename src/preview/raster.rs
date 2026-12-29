//! Draws images into a picture, in parallel.

use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use image::RgbaImage;
use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};

mod body;
#[cfg(target_os = "linux")]
pub mod gpu;

pub use body::{Body, BodyCache, BodyPath};

pub type Color = [f32; 3];

pub const WHITE: Color = [1.0; 3];

/// One size of a texture, with colors already multiplied by the alpha.
struct Level {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 4]>,
}

impl Level {
    fn half(&self) -> Self {
        let (width, height) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0u32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let px = (x * 2 + dx).min(self.width - 1);
                    let py = (y * 2 + dy).min(self.height - 1);
                    for (sum, value) in sum.iter_mut().zip(self.pixels[py * self.width + px]) {
                        *sum += u32::from(value);
                    }
                }
                pixels.push(sum.map(|s| ((s + 2) / 4) as u8));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }
}

/// An image of a skin. Sizes are in the skin's own units, in which an image
/// marked @2x is half as large as its pixels.
pub struct Texture {
    levels: Vec<Level>,
    density: f32,
}

impl Texture {
    pub fn load(path: &Path) -> Option<Self> {
        let image = image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?;
        let hd = path.file_stem()?.to_string_lossy().ends_with("@2x");
        Some(Self::new(image.into_rgba8(), if hd { 2.0 } else { 1.0 }))
    }

    pub fn new(image: RgbaImage, density: f32) -> Self {
        let first = Level {
            width: image.width() as usize,
            height: image.height() as usize,
            pixels: image
                .pixels()
                .map(|p| {
                    let [r, g, b, a] = p.0;
                    let mul = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
                    [mul(r), mul(g), mul(b), a]
                })
                .collect(),
        };
        let mut levels = vec![first];
        // Smaller copies, so that shrinking does not look jagged.
        while levels.len() < 6 && levels[levels.len() - 1].width > 8 {
            levels.push(levels[levels.len() - 1].half());
        }
        Self { levels, density }
    }

    pub fn width(&self) -> f32 {
        self.levels[0].width as f32 / self.density
    }

    pub fn height(&self) -> f32 {
        self.levels[0].height as f32 / self.density
    }
}

#[derive(Clone)]
pub struct Sprite {
    pub texture: Arc<Texture>,
    /// Center, or the top left corner, in pixels.
    pub at: (f32, f32),
    /// Pixels per unit of the texture.
    pub scale: f32,
    /// Clockwise, in radians.
    pub rotation: f32,
    pub flip: bool,
    pub alpha: f32,
    pub tint: Color,
    pub additive: bool,
    pub top_left: bool,
    pub crop: Crop,
}

/// The part of a sprite's image that shows, as shares of its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    /// How much of the width shows, from the left.
    pub keep_width: f32,
    /// How much of the height is cut off at the top.
    pub cut_top: f32,
}

impl Crop {
    pub const NONE: Self = Self {
        keep_width: 1.0,
        cut_top: 0.0,
    };
}

impl Sprite {
    pub fn new(texture: &Arc<Texture>, at: (f32, f32), scale: f32, alpha: f32) -> Self {
        Self {
            texture: texture.clone(),
            at,
            scale,
            rotation: 0.0,
            flip: false,
            alpha,
            tint: WHITE,
            additive: false,
            top_left: false,
            crop: Crop::NONE,
        }
    }

    pub fn tint(self, tint: Color) -> Self {
        Self { tint, ..self }
    }

    pub fn rotated(self, rotation: f32) -> Self {
        Self { rotation, ..self }
    }

    /// `None` if nothing of the sprite would show.
    fn placement(&self) -> Option<Placement<'_>> {
        let alpha = self.alpha.clamp(0.0, 1.0);
        let mut step = self.scale / self.texture.density;
        if alpha <= 0.0 || step <= 0.0001 {
            return None;
        }
        // The copy that is closest in size without being too small.
        let levels = &self.texture.levels;
        let mut level = 0;
        while step <= 0.5 && level + 1 < levels.len() {
            step *= 2.0;
            level += 1;
        }
        let image = &levels[level];
        let origin = if self.top_left {
            (0.0, 0.0)
        } else {
            (image.width as f32 / 2.0, image.height as f32 / 2.0)
        };
        let (width, height) = (image.width as f32, image.height as f32);
        // Half a texel around the image, where it fades to nothing, except
        // where it is cut.
        let right_edge = if self.crop.keep_width < 1.0 {
            self.crop.keep_width.max(0.0) * width
        } else {
            width + 0.5
        };
        let top_edge = if self.crop.cut_top > 0.0 {
            self.crop.cut_top.min(1.0) * height
        } else {
            -0.5
        };
        Some(Placement {
            level,
            image,
            step,
            origin,
            flip: if self.flip { -1.0 } else { 1.0 },
            alpha,
            right_edge,
            top_edge,
        })
    }
}

/// How a sprite lands on the picture, the same for both painters.
struct Placement<'a> {
    /// Which of the texture's copies `image` is.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    level: usize,
    image: &'a Level,
    /// Pixels of the picture per pixel of the image.
    step: f32,
    /// The pixel of the image that goes at the sprite's `at`.
    origin: (f32, f32),
    /// -1 mirrors the image.
    flip: f32,
    alpha: f32,
    /// Where the shown part of the image ends on the right and starts at
    /// the top, in its texels.
    right_edge: f32,
    top_edge: f32,
}

/// The depths a [`DepthMap`] tells apart, one color for each.
pub const DEPTH_STEPS: usize = 256;

/// The color of each depth, already multiplied by its alpha.
pub type DepthColors = [[f32; 4]; DEPTH_STEPS];

/// A shape given by how deep each pixel is in it, from 0 (outside) to 255.
pub struct DepthMap {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub depth: Vec<u8>,
}

pub enum Draw {
    Sprite(Sprite),
    /// A slider body, colored by how deep each pixel is in it.
    Body(Body),
}

/// Rows drawn by one thread at a time.
const BAND: usize = 24;

/// A picture takes a millisecond, too little to be worth waking every core.
static THREADS: LazyLock<Option<ThreadPool>> = LazyLock::new(|| {
    ThreadPoolBuilder::new()
        .num_threads(3)
        .thread_name(|n| format!("skin preview {n}"))
        .build()
        .ok()
});

/// The depth maps of the bodies drawn lately. Kept for the whole process so
/// that [`render`] stays a plain function its callers need not change.
static BODY_MAPS: LazyLock<Mutex<BodyCache>> = LazyLock::new(|| Mutex::new(BodyCache::new()));

/// The depth map of each body among the draws, in their order.
fn body_maps(draws: &[Draw]) -> Vec<Option<Arc<DepthMap>>> {
    let mut cache = BODY_MAPS.lock().unwrap_or_else(PoisonError::into_inner);
    cache.forget_unused();
    draws
        .iter()
        .map(|draw| match draw {
            Draw::Body(body) => cache.map_of(body),
            _ => None,
        })
        .collect()
}

/// Draws everything in order and returns it ready for GPUI, as BGRA.
pub fn render(width: usize, height: usize, background: Color, draws: &[Draw]) -> RgbaImage {
    let maps = body_maps(draws);
    let mut out = vec![0u8; width * height * 4];
    let mut paint = || {
        out.par_chunks_mut(width * 4 * BAND)
            .enumerate()
            .for_each(|(band, out)| {
                let top = band * BAND;
                let mut pixels = vec![background; out.len() / 4];
                for (draw, body_map) in draws.iter().zip(&maps) {
                    match (draw, body_map) {
                        (Draw::Sprite(sprite), _) => draw_sprite(&mut pixels, width, top, sprite),
                        (Draw::Body(body), Some(map)) => {
                            draw_shape(&mut pixels, width, top, map, &body.colors)
                        }
                        (Draw::Body(_), None) => {}
                    }
                }
                for (out, [r, g, b]) in out.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                    let byte = |c: f32| (c * 255.0 + 0.5) as u8;
                    out.copy_from_slice(&[byte(b), byte(g), byte(r), 255]);
                }
            });
    };
    match &*THREADS {
        Some(threads) => threads.install(paint),
        None => paint(),
    }
    RgbaImage::from_raw(width as u32, height as u32, out).unwrap_or_default()
}

fn draw_sprite(pixels: &mut [Color], width: usize, top: usize, sprite: &Sprite) {
    let Some(Placement {
        image: level,
        step,
        origin,
        flip,
        alpha,
        right_edge,
        top_edge,
        ..
    }) = sprite.placement()
    else {
        return;
    };
    let (w, h) = (level.width as f32, level.height as f32);
    let (sin, cos) = sprite.rotation.sin_cos();

    // The box around the four corners.
    let corners = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(|(x, y)| {
        let (x, y) = ((x - origin.0) * flip * step, (y - origin.1) * step);
        (
            sprite.at.0 + x * cos - y * sin,
            sprite.at.1 + x * sin + y * cos,
        )
    });
    let low = |pick: fn(&(f32, f32)) -> f32| corners.iter().map(pick).fold(f32::MAX, f32::min);
    let high = |pick: fn(&(f32, f32)) -> f32| corners.iter().map(pick).fold(f32::MIN, f32::max);
    let rows = pixels.len() / width;
    let x0 = (low(|c| c.0).floor() - 1.0).max(0.0) as usize;
    let x1 = (high(|c| c.0).ceil() + 1.0).clamp(0.0, width as f32) as usize;
    let y0 = (low(|c| c.1).floor() - 1.0).max(top as f32) as usize;
    let y1 = (high(|c| c.1).ceil() + 1.0).clamp(0.0, (top + rows) as f32) as usize;

    // How far the texture moves for each pixel to the right.
    let (du, dv) = (cos / step * flip, -sin / step);
    let tint = sprite.tint.map(|c| c * alpha / 255.0);
    let cover = if sprite.additive { 0.0 } else { alpha / 255.0 };
    for y in y0..y1 {
        let (dx, dy) = (x0 as f32 + 0.5 - sprite.at.0, y as f32 + 0.5 - sprite.at.1);
        let mut u = (dx * cos + dy * sin) / step * flip + origin.0 - 0.5;
        let mut v = (dy * cos - dx * sin) / step + origin.1 - 0.5;
        let row = (y - top) * width;
        for pixel in &mut pixels[(row + x0).min(row + x1)..row + x1] {
            if u > -1.0 && v > top_edge - 0.5 && u < right_edge - 0.5 && v < h {
                let [r, g, b, a] = sample(level, u, v);
                if a > 0.0 || r + g + b > 0.0 {
                    let keep = 1.0 - a * cover;
                    for ((out, value), tint) in pixel.iter_mut().zip([r, g, b]).zip(tint) {
                        *out = (*out * keep + value * tint).min(1.0);
                    }
                }
            }
            u += du;
            v += dv;
        }
    }
}

/// The color between four pixels; outside the image it is transparent.
#[inline]
fn sample(level: &Level, u: f32, v: f32) -> [f32; 4] {
    let (x, y) = (u.floor(), v.floor());
    let (fx, fy) = (u - x, v - y);
    let (x, y) = (x as isize, y as isize);
    let mut out = [0.0; 4];
    for (dx, dy, weight) in [
        (0, 0, (1.0 - fx) * (1.0 - fy)),
        (1, 0, fx * (1.0 - fy)),
        (0, 1, (1.0 - fx) * fy),
        (1, 1, fx * fy),
    ] {
        let (x, y) = (x + dx, y + dy);
        if x >= 0 && y >= 0 && (x as usize) < level.width && (y as usize) < level.height {
            let pixel = level.pixels[y as usize * level.width + x as usize];
            for (out, value) in out.iter_mut().zip(pixel) {
                *out += f32::from(value) * weight;
            }
        }
    }
    out
}

fn draw_shape(
    pixels: &mut [Color],
    width: usize,
    top: usize,
    map: &DepthMap,
    colors: &DepthColors,
) {
    let rows = pixels.len() / width;
    for (y, line) in map.depth.chunks_exact(map.width).enumerate() {
        let y = y as i32 + map.top - top as i32;
        if y < 0 || y >= rows as i32 {
            continue;
        }
        for (x, depth) in line.iter().enumerate() {
            let x = x as i32 + map.left;
            if *depth == 0 || x < 0 || x >= width as i32 {
                continue;
            }
            let [r, g, b, a] = colors[usize::from(*depth)];
            let pixel = &mut pixels[y as usize * width + x as usize];
            for (out, value) in pixel.iter_mut().zip([r, g, b]) {
                *out = *out * (1.0 - a) + value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn square(color: [u8; 4], size: u32, density: f32) -> Arc<Texture> {
        Arc::new(Texture::new(
            RgbaImage::from_pixel(size, size, Rgba(color)),
            density,
        ))
    }

    fn at(image: &RgbaImage, x: u32, y: u32) -> [u8; 3] {
        let [b, g, r, _] = image.get_pixel(x, y).0;
        [r, g, b]
    }

    #[test]
    fn places_and_sizes_sprites() {
        // 20 pixels at @2x are 10 units; at 2 pixels per unit, 20 pixels.
        let sprite = Sprite::new(&square([255, 0, 0, 255], 20, 2.0), (50.0, 50.0), 2.0, 1.0);
        let image = render(100, 100, [0.0; 3], &[Draw::Sprite(sprite)]);
        assert_eq!(at(&image, 50, 50), [255, 0, 0]);
        assert_eq!(at(&image, 41, 59), [255, 0, 0]);
        assert_eq!(at(&image, 38, 50), [0, 0, 0]);
        assert_eq!(at(&image, 50, 62), [0, 0, 0]);
    }

    #[test]
    fn a_cropped_sprite_shows_only_its_part() {
        let sprite = Sprite {
            crop: Crop {
                keep_width: 0.5,
                cut_top: 0.25,
            },
            ..Sprite::new(&square([255, 0, 0, 255], 40, 1.0), (20.0, 20.0), 1.0, 1.0)
        };
        let image = render(40, 40, [0.0; 3], &[Draw::Sprite(sprite)]);
        assert_eq!(at(&image, 5, 30), [255, 0, 0]);
        assert_eq!(at(&image, 25, 30), [0, 0, 0], "right half cut");
        assert_eq!(at(&image, 5, 5), [0, 0, 0], "top quarter cut");
    }

    #[test]
    fn blends_tints_and_adds() {
        let white = square([255, 255, 255, 255], 20, 1.0);
        let half = Sprite::new(&white, (10.0, 10.0), 1.0, 0.5).tint([1.0, 0.0, 0.0]);
        let add = Sprite {
            additive: true,
            ..half.clone()
        };
        let gray = [0.4; 3];
        let normal = render(20, 20, gray, &[Draw::Sprite(half)]);
        assert_eq!(at(&normal, 10, 10), [179, 51, 51]);
        let added = render(20, 20, gray, &[Draw::Sprite(add)]);
        assert_eq!(at(&added, 10, 10), [230, 102, 102]);
    }

    #[test]
    fn turns_clockwise() {
        // Red on the right half; after a quarter turn it is at the bottom.
        let image = RgbaImage::from_fn(20, 20, |x, _| {
            Rgba(if x >= 10 { [255, 0, 0, 255] } else { [0; 4] })
        });
        let texture = Arc::new(Texture::new(image, 1.0));
        let sprite =
            Sprite::new(&texture, (10.0, 10.0), 1.0, 1.0).rotated(std::f32::consts::FRAC_PI_2);
        let image = render(20, 20, [0.0; 3], &[Draw::Sprite(sprite)]);
        assert_eq!(at(&image, 10, 16), [255, 0, 0]);
        assert_eq!(at(&image, 16, 4), [0, 0, 0]);
    }
}
