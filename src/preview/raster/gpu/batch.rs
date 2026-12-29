//! Turns what to draw into the numbers the shaders read, and the calls that
//! draw them in order.

use std::ops::Range;
use std::sync::Arc;

use super::super::body::Area;
use super::super::{Body, DepthColors, DepthMap, Draw, Placement, Sprite, Texture};

/// Every instance takes as much room as a sprite's, to share one buffer.
pub const INSTANCE_FLOATS: usize = 16;
/// Shapes and slider bodies in one picture, each with its row of colors.
pub const MAX_SHAPES: u32 = 32;

pub enum Call<'a> {
    /// Sprites of one image, drawn together.
    Sprites {
        image: &'a Arc<Texture>,
        instances: Range<u32>,
    },
    Shape {
        map: &'a Arc<DepthMap>,
        colors: &'a DepthColors,
        /// Which row of the color table is this shape's.
        row: u32,
        instance: u32,
    },
    /// Drawn like a shape, from a texture its capsules are drawn into first.
    Body {
        body: &'a Body,
        /// The texture's place in the picture.
        area: Area,
        row: u32,
        instance: u32,
        /// One instance per segment of the part shown.
        capsules: Range<u32>,
    },
}

#[derive(Default)]
pub struct Batch<'a> {
    pub floats: Vec<f32>,
    pub calls: Vec<Call<'a>>,
    shapes: u32,
}

impl<'a> Batch<'a> {
    pub fn new(draws: &'a [Draw]) -> Self {
        let mut batch = Self {
            floats: Vec::with_capacity(draws.len() * INSTANCE_FLOATS),
            ..Self::default()
        };
        for draw in draws {
            match draw {
                Draw::Sprite(sprite) => batch.add_sprite(sprite),
                Draw::Shape(map, colors) => batch.add_shape(map, colors),
                Draw::Body(body) => batch.add_body(body),
            }
        }
        batch
    }

    fn next_instance(&self) -> u32 {
        (self.floats.len() / INSTANCE_FLOATS) as u32
    }

    fn add_sprite(&mut self, sprite: &'a Sprite) {
        let Some(placement) = sprite.placement() else {
            return;
        };
        let instance = self.next_instance();
        self.floats.extend(sprite_instance(sprite, &placement));
        match self.calls.last_mut() {
            Some(Call::Sprites { image, instances }) if Arc::ptr_eq(image, &sprite.texture) => {
                instances.end += 1;
            }
            _ => self.calls.push(Call::Sprites {
                image: &sprite.texture,
                instances: instance..instance + 1,
            }),
        }
    }

    fn add_shape(&mut self, map: &'a Arc<DepthMap>, colors: &'a DepthColors) {
        if self.shapes == MAX_SHAPES {
            return;
        }
        let area = Area {
            left: map.left,
            top: map.top,
            width: map.width,
            height: map.height(),
        };
        let instance = self.add_shape_instance(area);
        self.calls.push(Call::Shape {
            map,
            colors,
            row: self.shapes,
            instance,
        });
        self.shapes += 1;
    }

    fn add_body(&mut self, body: &'a Body) {
        if self.shapes == MAX_SHAPES {
            return;
        }
        // The whole body's box, so its texture keeps its size as it snakes.
        let Some(area) = body.whole_area() else {
            return;
        };
        let instance = self.add_shape_instance(area);
        let first = self.next_instance();
        let corner = (area.left as f32, area.top as f32);
        for pair in body.shown_pixels().windows(2) {
            let mut values = [0.0; INSTANCE_FLOATS];
            values[..7].copy_from_slice(&[
                pair[0].0 - corner.0,
                pair[0].1 - corner.1,
                pair[1].0 - corner.0,
                pair[1].1 - corner.1,
                body.radius,
                area.width as f32,
                area.height as f32,
            ]);
            self.floats.extend(values);
        }
        self.calls.push(Call::Body {
            body,
            area,
            row: self.shapes,
            instance,
            capsules: first..self.next_instance(),
        });
        self.shapes += 1;
    }

    /// In the order `shape_vertex` reads them.
    fn add_shape_instance(&mut self, area: Area) -> u32 {
        let instance = self.next_instance();
        let mut values = [0.0; INSTANCE_FLOATS];
        values[..5].copy_from_slice(&[
            area.left as f32,
            area.top as f32,
            area.width as f32,
            area.height as f32,
            self.shapes as f32,
        ]);
        self.floats.extend(values);
        instance
    }
}

/// In the order `sprite_vertex` reads them.
fn sprite_instance(sprite: &Sprite, placement: &Placement) -> [f32; INSTANCE_FLOATS] {
    let &Placement {
        level,
        image,
        step,
        origin,
        flip,
        alpha,
    } = placement;
    let (sin, cos) = sprite.rotation.sin_cos();
    // No alpha in what is below is what makes a sprite additive.
    let cover = if sprite.additive { 0.0 } else { alpha };
    let [r, g, b] = sprite.tint.map(|c| c * alpha);
    [
        sprite.at.0,
        sprite.at.1,
        step,
        flip,
        cos,
        sin,
        origin.0,
        origin.1,
        image.width as f32,
        image.height as f32,
        level as f32,
        cover,
        r,
        g,
        b,
        0.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn texture() -> Arc<Texture> {
        let white = RgbaImage::from_pixel(8, 8, Rgba([255; 4]));
        Arc::new(Texture::new(white, 1.0))
    }

    fn sprite(texture: &Arc<Texture>, alpha: f32) -> Draw {
        Draw::Sprite(Sprite::new(texture, (0.0, 0.0), 1.0, alpha))
    }

    #[test]
    fn neighbors_of_one_image_share_a_call_and_order_is_kept() {
        let (a, b) = (texture(), texture());
        let draws = [
            sprite(&a, 1.0),
            sprite(&a, 0.0),
            sprite(&a, 1.0),
            sprite(&b, 1.0),
            sprite(&a, 1.0),
        ];
        let batch = Batch::new(&draws);
        let ranges: Vec<_> = batch
            .calls
            .iter()
            .map(|call| match call {
                Call::Sprites { instances, .. } => instances.clone(),
                _ => unreachable!(),
            })
            .collect();
        // The one that doesn't show is left out.
        assert_eq!(ranges, [0..2, 2..3, 3..4]);
        assert_eq!(batch.floats.len(), 4 * INSTANCE_FLOATS);
    }

    #[test]
    fn batch_gives_each_body_its_own_colour_row() {
        use crate::preview::raster::{BodyPath, DEPTH_STEPS};
        let path = Arc::new(BodyPath::new(vec![
            (0.0, 0.0),
            (100.0, 0.0),
            (100.0, 100.0),
        ]));
        let body = |to: f32| {
            Draw::Body(Body {
                path: path.clone(),
                from: 0.0,
                to,
                radius: 10.0,
                zoom: 2.0,
                offset: (50.0, 50.0),
                colors: Box::new([[1.0; 4]; DEPTH_STEPS]),
            })
        };
        let map = Arc::new(DepthMap {
            left: 0,
            top: 0,
            width: 2,
            depth: vec![0; 4],
        });
        let colors = Box::new([[1.0; 4]; DEPTH_STEPS]);
        let draws = [body(1.0), Draw::Shape(map, colors), body(0.25)];
        let batch = Batch::new(&draws);
        let rows: Vec<_> = batch
            .calls
            .iter()
            .map(|call| match call {
                Call::Body { row, .. } | Call::Shape { row, .. } => *row,
                Call::Sprites { .. } => unreachable!(),
            })
            .collect();
        assert_eq!(rows, [0, 1, 2]);
        let Call::Body { area, capsules, .. } = &batch.calls[0] else {
            panic!("a body first");
        };
        // Both segments, in a box of the whole body at twice the size.
        assert_eq!(capsules.len(), 2);
        assert_eq!((area.left, area.top), (39, 39));
        let Call::Body {
            area: half,
            capsules,
            ..
        } = &batch.calls[2]
        else {
            panic!("a body last");
        };
        // Only the first segment shows, in a box as big as the whole one.
        assert_eq!(capsules.len(), 1);
        assert_eq!(half, area);
    }
}
