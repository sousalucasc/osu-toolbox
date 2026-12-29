//! The picture behind the OKLCH triangle: lightness from bottom to top and
//! chroma from left to right, at one hue. What sRGB can't show is striped.

use std::sync::LazyLock;

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};

use crate::osu::skin::color::Rgb;
use crate::osu::skin::color_space;

pub(super) const PICTURE_WIDTH: u32 = 256;
pub(super) const PICTURE_HEIGHT: u32 = 160;
/// The chroma at the right end, a bit past the widest of sRGB.
pub(super) const PICTURE_MAX_CHROMA: f32 = 0.33;

/// The two greys of the stripes, and how wide each is.
const STRIPES: [Rgb; 2] = [[38, 38, 42], [58, 58, 64]];
const STRIPE_WIDTH: u32 = 6;

/// The stored byte of each linear value, as `powf` for every pixel is too slow.
const GAMMA_STEPS: usize = 4096;
static GAMMA: LazyLock<[u8; GAMMA_STEPS + 1]> = LazyLock::new(|| {
    std::array::from_fn(|step| {
        let linear = step as f32 / GAMMA_STEPS as f32;
        (color_space::encode_gamma(linear) * 255.0).round() as u8
    })
});

fn stored_byte(linear: f32) -> u8 {
    GAMMA[(linear.clamp(0.0, 1.0) * GAMMA_STEPS as f32 + 0.5) as usize]
}

/// Blue, green, red and alpha, as GPUI takes them.
fn pixels(hue: f32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((PICTURE_WIDTH * PICTURE_HEIGHT * 4) as usize);
    // Once for the whole picture, as every pixel has the same hue.
    let (sin, cos) = hue.to_radians().sin_cos();
    for y in 0..PICTURE_HEIGHT {
        let l = 1.0 - (y as f32 + 0.5) / PICTURE_HEIGHT as f32;
        for x in 0..PICTURE_WIDTH {
            let c = (x as f32 + 0.5) / PICTURE_WIDTH as f32 * PICTURE_MAX_CHROMA;
            let linear = color_space::oklab_to_linear([l, c * cos, c * sin]);
            let [red, green, blue] = if color_space::is_linear_in_srgb(linear) {
                linear.map(stored_byte)
            } else {
                STRIPES[((x + y) / STRIPE_WIDTH % 2) as usize]
            };
            pixels.extend_from_slice(&[blue, green, red, 255]);
        }
    }
    pixels
}

pub(super) fn picture(hue: f32) -> RenderImage {
    let buffer =
        RgbaImage::from_raw(PICTURE_WIDTH, PICTURE_HEIGHT, pixels(hue)).unwrap_or_default();
    RenderImage::new(vec![Frame::new(buffer)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osu::skin::color_space::Oklch;

    fn at(pixels: &[u8], x: u32, y: u32) -> Rgb {
        let start = ((y * PICTURE_WIDTH + x) * 4) as usize;
        let [blue, green, red, alpha] = pixels[start..start + 4].try_into().unwrap();
        assert_eq!(alpha, 255);
        [red, green, blue]
    }

    #[test]
    fn what_srgb_shows_is_painted_and_the_rest_is_striped() {
        let pixels = pixels(29.0);
        let (x, y) = (60, 70);
        let color = Oklch {
            l: 1.0 - (y as f32 + 0.5) / PICTURE_HEIGHT as f32,
            c: (x as f32 + 0.5) / PICTURE_WIDTH as f32 * PICTURE_MAX_CHROMA,
            h: 29.0,
        };
        let expected = color_space::to_bytes(color_space::gamut_map(color));
        let found = at(&pixels, x, y);
        for (found, expected) in found.into_iter().zip(expected) {
            assert!(found.abs_diff(expected) <= 1, "{found} {expected}");
        }
        let outside: std::collections::HashSet<Rgb> = (0..24)
            .map(|step| at(&pixels, PICTURE_WIDTH - 1 - step, 5))
            .collect();
        assert_eq!(outside, STRIPES.into_iter().collect());
    }

    #[test]
    #[ignore = "measurement"]
    fn times_the_triangle() {
        let mut times: Vec<_> = (0..200)
            .map(|step| {
                let started = std::time::Instant::now();
                std::hint::black_box(picture(step as f32 * 1.8));
                started.elapsed()
            })
            .collect();
        times.sort();
        println!("triangle: median {:?}, worst {:?}", times[100], times[199]);
    }
}
