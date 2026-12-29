//! Turns what to draw into the numbers the shaders read, and the calls that
//! draw them in order.

use std::ops::Range;
use std::sync::Arc;

use super::super::{DepthMap, Draw, Placement, Sprite, Texture};

/// Every instance takes as much room as a sprite's, to share one buffer.
pub const INSTANCE_FLOATS: usize = 16;
/// Slider bodies on screen at once, one a round.
pub const MAX_SHAPES: u32 = 8;

pub type Colors = [[f32; 4]; 256];

pub enum Call<'a> {
    /// Sprites of one image, drawn together.
    Sprites {
        image: &'a Arc<Texture>,
        instances: Range<u32>,
    },
    Shape {
        map: &'a Arc<DepthMap>,
        colors: &'a Colors,
        /// Which row of the color table is this shape's.
        row: u32,
        instance: u32,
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

    fn add_shape(&mut self, map: &'a Arc<DepthMap>, colors: &'a Colors) {
        if self.shapes == MAX_SHAPES {
            return;
        }
        let instance = self.next_instance();
        let mut values = [0.0; INSTANCE_FLOATS];
        values[..5].copy_from_slice(&[
            map.left as f32,
            map.top as f32,
            map.width as f32,
            map.height() as f32,
            self.shapes as f32,
        ]);
        self.floats.extend(values);
        self.calls.push(Call::Shape {
            map,
            colors,
            row: self.shapes,
            instance,
        });
        self.shapes += 1;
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
                Call::Shape { .. } => unreachable!(),
            })
            .collect();
        // The one that doesn't show is left out.
        assert_eq!(ranges, [0..2, 2..3, 3..4]);
        assert_eq!(batch.floats.len(), 4 * INSTANCE_FLOATS);
    }
}
