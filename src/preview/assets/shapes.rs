//! Plain shapes for elements a skin leaves to osu!'s own skin, whose images
//! can't be redistributed. They are white, so the scene tints them.

use std::sync::Arc;

use image::{Rgba, RgbaImage};

use super::Image;
use crate::preview::raster::Texture;

/// A plain disc or ring.
pub(super) fn disc(outer: f32, inner: f32, alpha: f32) -> Image {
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
pub(super) fn arrow() -> Image {
    let image = RgbaImage::from_fn(256, 256, |x, y| {
        let (x, y) = (x as f32 - 104.0, (y as f32 - 127.5).abs());
        let inside = (x + y - 52.0).abs() < 13.0 && x > -8.0;
        Rgba([255, 255, 255, if inside { 255 } else { 0 }])
    });
    Arc::new(Texture::new(image, 2.0))
}

/// A rectangle with round corners, sizes in pixels at 1024x768.
pub(super) fn rounded(width: f32, height: f32, radius: f32, alpha: f32) -> Image {
    let (columns, rows) = ((width * 2.0).ceil() as u32, (height * 2.0).ceil() as u32);
    let image = RgbaImage::from_fn(columns, rows, |x, y| {
        let (x, y) = ((x as f32 + 0.5) / 2.0, (y as f32 + 0.5) / 2.0);
        // How far the point is outside the rectangle shrunk by the radius.
        let dx = (radius - x).max(x - (width - radius)).max(0.0);
        let dy = (radius - y).max(y - (height - radius)).max(0.0);
        let inside = (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
        Rgba([255, 255, 255, (inside * alpha * 255.0) as u8])
    });
    Arc::new(Texture::new(image, 2.0))
}

/// A soft glow, brightest in the middle, for hit lighting.
pub(super) fn glow(radius: f32) -> Image {
    let size = (radius * 2.0).ceil() as u32;
    let center = size as f32 / 2.0;
    let image = RgbaImage::from_fn(size, size, |x, y| {
        let d = (x as f32 + 0.5 - center).hypot(y as f32 + 0.5 - center) / radius;
        let fade = (1.0 - d).max(0.0);
        Rgba([255, 255, 255, (fade * fade * 255.0) as u8])
    });
    Arc::new(Texture::new(image, 1.0))
}

type Point = (f32, f32);

/// How thick the strokes of [`glyph`] are.
const STROKE: f32 = 3.5;

/// A character of the score font drawn with plain strokes, for the ones that
/// osu! would take from its own skin.
pub(super) fn glyph(character: char) -> Option<Image> {
    // Ends of the seven segments of a digit 20 wide and 30 tall.
    let (left, right, top, middle, bottom) = (4.0, 16.0, 3.6, 15.0, 26.4);
    let a = ((left, top), (right, top));
    let b = ((right, top), (right, middle));
    let c = ((right, middle), (right, bottom));
    let d = ((left, bottom), (right, bottom));
    let e = ((left, middle), (left, bottom));
    let f = ((left, top), (left, middle));
    let g = ((left, middle), (right, middle));
    let digit = |segments: &[(Point, Point)]| strokes(20.0, 30.0, segments);
    let image = match character {
        '0' => digit(&[a, b, c, d, e, f]),
        '1' => digit(&[b, c]),
        '2' => digit(&[a, b, g, e, d]),
        '3' => digit(&[a, b, g, c, d]),
        '4' => digit(&[f, g, b, c]),
        '5' => digit(&[a, f, g, c, d]),
        '6' => digit(&[a, f, g, e, d, c]),
        '7' => digit(&[a, b, c]),
        '8' => digit(&[a, b, c, d, e, f, g]),
        '9' => digit(&[a, b, c, d, f, g]),
        '.' => strokes(8.0, 30.0, &[((4.0, bottom), (4.0, bottom))]),
        ',' => strokes(8.0, 30.0, &[((4.5, bottom), (3.0, 29.0))]),
        '%' => strokes(
            20.0,
            30.0,
            &[
                ((right, top), (left, bottom)),
                ((left + 1.0, top + 3.0), (left + 1.0, top + 3.0)),
                ((right - 1.0, bottom - 3.0), (right - 1.0, bottom - 3.0)),
            ],
        ),
        'x' => strokes(
            16.0,
            30.0,
            &[((3.0, 13.0), (13.0, 25.0)), ((13.0, 13.0), (3.0, 25.0))],
        ),
        _ => return None,
    };
    Some(image)
}

/// Lines with round ends on an image of this size, in pixels at 1024x768.
fn strokes(width: f32, height: f32, lines: &[(Point, Point)]) -> Image {
    let (columns, rows) = ((width * 2.0).ceil() as u32, (height * 2.0).ceil() as u32);
    let image = RgbaImage::from_fn(columns, rows, |x, y| {
        let point = ((x as f32 + 0.5) / 2.0, (y as f32 + 0.5) / 2.0);
        let nearest = lines
            .iter()
            .map(|(from, to)| distance_to_line(point, *from, *to))
            .fold(f32::INFINITY, f32::min);
        // The image has two pixels for each one at 1024x768.
        let inside = ((STROKE / 2.0 - nearest) * 2.0 + 0.5).clamp(0.0, 1.0);
        Rgba([255, 255, 255, (inside * 255.0) as u8])
    });
    Arc::new(Texture::new(image, 2.0))
}

fn distance_to_line(point: Point, from: Point, to: Point) -> f32 {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length_squared = dx * dx + dy * dy;
    let along = if length_squared == 0.0 {
        0.0
    } else {
        let projected = (point.0 - from.0) * dx + (point.1 - from.1) * dy;
        (projected / length_squared).clamp(0.0, 1.0)
    };
    let nearest = (from.0 + along * dx, from.1 + along * dy);
    (point.0 - nearest.0).hypot(point.1 - nearest.1)
}
