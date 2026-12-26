//! Beatmap background images, loaded in the background and kept small.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::*;
use image::imageops::{self, FilterType};
use image::{DynamicImage, Frame, RgbaImage};

use crate::osu::beatmap_file;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    /// A strip for a list row.
    Row,
    /// The picture in the details.
    Cover,
    /// Tiny and blurred, stretched behind the whole window.
    Backdrop,
}

impl Size {
    fn pixels(self) -> (u32, u32) {
        match self {
            Size::Row => (240, 88),
            Size::Cover => (900, 420),
            Size::Backdrop => (120, 76),
        }
    }

    fn render(self, picture: &DynamicImage) -> RgbaImage {
        let (width, height) = self.pixels();
        let mut small = picture
            .resize_to_fill(width, height, FilterType::Triangle)
            .into_rgba8();
        if self == Size::Backdrop {
            small = imageops::blur(&small, 5.0);
        }
        // GPUI draws BGRA.
        for pixel in small.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        small
    }
}

type Key = (PathBuf, Size);

/// Rows that can be waiting. Fast scrolling asks for far more than is seen,
/// so older requests are forgotten.
const MAX_WAITING: usize = 24;
const MAX_LOADING: usize = 4;
const MAX_KEPT: usize = 400;

#[derive(Default)]
pub struct Art {
    /// `None` for beatmaps without a picture.
    ready: HashMap<Key, Option<Arc<RenderImage>>>,
    /// Oldest first, to know what to drop.
    order: VecDeque<Key>,
    waiting: Vec<Key>,
    loading: HashSet<Key>,
}

impl Art {
    /// The picture of a beatmap, given its `.osu` file. If it is not here
    /// yet, it is loaded and whoever observes this gets notified.
    pub fn get(
        &mut self,
        map: &Path,
        size: Size,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let key = (map.to_owned(), size);
        if let Some(image) = self.ready.get(&key) {
            return image.clone();
        }
        if !self.loading.contains(&key) {
            self.waiting.retain(|k| *k != key);
            self.waiting.push(key);
            if self.waiting.len() > MAX_WAITING {
                self.waiting.remove(0);
            }
            self.load_next(cx);
        }
        None
    }

    fn load_next(&mut self, cx: &mut Context<Self>) {
        while self.loading.len() < MAX_LOADING {
            // The newest request is the one on screen.
            let Some(key) = self.waiting.pop() else {
                return;
            };
            self.loading.insert(key.clone());
            cx.spawn(async move |this, cx| {
                let (path, size) = key.clone();
                let image = cx.background_spawn(async move { load(&path, size) }).await;
                this.update(cx, |this, cx| {
                    this.loading.remove(&key);
                    this.keep(key, image, cx);
                    this.load_next(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    fn keep(&mut self, key: Key, image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        self.ready.insert(key.clone(), image);
        self.order.push_back(key);
        while self.order.len() > MAX_KEPT {
            let oldest = self.order.pop_front();
            let image = oldest.and_then(|key| self.ready.remove(&key)).flatten();
            if let Some(image) = image {
                // Also frees it from the graphics card.
                cx.drop_image(image, None);
            }
        }
    }
}

fn load(map: &Path, size: Size) -> Option<Arc<RenderImage>> {
    // The background is named near the top, before the long list of objects.
    let mut start = Vec::new();
    let file = std::fs::File::open(map).ok()?;
    file.take(64 * 1024).read_to_end(&mut start).ok()?;
    let start = String::from_utf8_lossy(&start);
    let picture = map.with_file_name(beatmap_file::background(&start)?);

    let picture = image::ImageReader::open(picture)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let frame = Frame::new(size.render(&picture));
    Some(Arc::new(RenderImage::new(vec![frame])))
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use super::{DynamicImage, RgbaImage, Size};

    #[test]
    fn makes_small_bgra_pictures() {
        let red = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            1920,
            1080,
            image::Rgba([255, 0, 0, 255]),
        ));
        for size in [Size::Row, Size::Cover, Size::Backdrop] {
            let small = size.render(&red);
            assert_eq!(small.dimensions(), size.pixels());
            assert_eq!(small.get_pixel(3, 3).0, [0, 0, 255, 255]);
        }
    }
}
