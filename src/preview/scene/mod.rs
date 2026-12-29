//! Draws a moment of a map the way osu! stable does.
//!
//! Distances are in osu! pixels and times in milliseconds. The numbers in
//! these files are osu! stable's own.
//!
//! Each layer is a function of [`Scene`], called back to front by [`draw`].

mod judgements;
mod objects;
mod slider;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::ops::Range;
use std::sync::Arc;

use super::assets::Assets;
use super::map::PlayMap;
use super::motion::{between, Point};
use super::play::{Play, PLAYFIELD};
use super::raster::{Color, Draw, Sprite, Texture};

/// Other images are made for a screen 768 units tall, not 480.
const SCREEN_SCALE: f32 = 0.625;
const SIXTIETH: f32 = 1000.0 / 60.0;
/// How long a judgement stays, its particles included.
const JUDGEMENT_LIFE: f64 = 1600.0;
/// The map's background is shown at a fifth of its brightness: dimmed 80%.
const BACKGROUND_BRIGHTNESS: f32 = 0.2;

/// What depends only on the size of the picture.
pub struct Stage {
    pub width: usize,
    pub height: usize,
    /// Pixels per osu! pixel.
    zoom: f32,
}

impl Stage {
    pub fn new(width: usize, height: usize) -> Self {
        let zoom = (width as f32 / PLAYFIELD.0).min(height as f32 / PLAYFIELD.1);
        Self {
            width,
            height,
            zoom,
        }
    }

    /// Where a point of the playfield is in the picture.
    fn place(&self, (x, y): Point) -> Point {
        (
            self.width as f32 / 2.0 + (x - PLAYFIELD.0 / 2.0) * self.zoom,
            self.height as f32 / 2.0 + (y - PLAYFIELD.1 / 2.0) * self.zoom,
        )
    }

    /// The opposite: which point of the playfield a pixel is.
    pub fn point(&self, (x, y): Point) -> Point {
        (
            PLAYFIELD.0 / 2.0 + (x - self.width as f32 / 2.0) / self.zoom,
            PLAYFIELD.1 / 2.0 + (y - self.height as f32 / 2.0) / self.zoom,
        )
    }
}

/// Which screen of osu! the picture shows.
// The stage controls and the other screens come next.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Gameplay,
    SongSelect,
    Results,
}

/// Everything a picture shows.
#[allow(dead_code)]
pub struct Moment<'a> {
    pub play: &'a Play,
    pub trail: &'a Trail,
    /// The map's background image, if it has one.
    pub background: Option<&'a Arc<Texture>>,
    pub screen: Screen,
    /// Below 1 while the screen fades in over another one.
    pub opacity: f32,
    /// The keys in the corner, shown only while their part is picked.
    pub key_overlay: bool,
}

/// Everything on screen at this moment, from back to front.
pub fn draw(moment: &Moment, assets: &Assets, stage: &Stage) -> Vec<Draw> {
    let scene = Scene::new(moment.play, assets, stage);
    let mut draws = Vec::with_capacity(128);
    scene.background(moment.background, &mut draws);
    scene.follow_points(&mut draws);
    scene.objects(&mut draws);
    scene.approach_circles(&mut draws);
    scene.judgements(&mut draws);
    // The HUD, the countdown and the breaks go here, above the playfield and
    // below the cursor.
    moment
        .trail
        .draw(assets, stage, moment.play.now, &mut draws);
    scene.cursor(&mut draws);
    fade(&mut draws, moment.opacity);
    draws
}

/// Makes everything as see-through as `opacity`, to fade a screen in.
fn fade(draws: &mut [Draw], opacity: f32) {
    if opacity >= 1.0 {
        return;
    }
    for draw in draws {
        match draw {
            Draw::Sprite(sprite) => sprite.alpha *= opacity,
            Draw::Body(body) => {
                for color in body.colors.iter_mut() {
                    *color = color.map(|c| c * opacity);
                }
            }
        }
    }
}

/// A moment of play as the layers see it.
struct Scene<'a> {
    play: &'a Play,
    map: &'a PlayMap,
    assets: &'a Assets,
    stage: &'a Stage,
    now: f64,
    /// Pixels of the picture per pixel of a circle's image, made for a
    /// radius of 64.
    object_scale: f32,
}

impl<'a> Scene<'a> {
    fn new(play: &'a Play, assets: &'a Assets, stage: &'a Stage) -> Self {
        let map = &*play.map;
        Self {
            play,
            map,
            assets,
            stage,
            now: play.now,
            object_scale: map.rules.radius / 64.0 * stage.zoom,
        }
    }

    /// How long ago `time` was; below zero while it is still to come.
    fn since(&self, time: f64) -> f32 {
        (self.now - time) as f32
    }

    /// The objects on screen, earliest first.
    fn in_view(&self) -> Range<usize> {
        self.play.objects_in_view()
    }

    /// An image that belongs to a hit object.
    fn sprite(&self, texture: &Arc<Texture>, at: Point, scale: f32, alpha: f32) -> Sprite {
        Sprite::new(
            texture,
            self.stage.place(at),
            self.object_scale * scale,
            alpha,
        )
    }

    fn combo_color(&self, object: usize) -> Color {
        self.assets.combo_color(self.map.objects[object].combo)
    }

    /// The map's background, covering the stage and dimmed.
    fn background(&self, background: Option<&Arc<Texture>>, draws: &mut Vec<Draw>) {
        let Some(texture) = background else {
            return;
        };
        let (width, height) = (self.stage.width as f32, self.stage.height as f32);
        let cover = (width / texture.width()).max(height / texture.height());
        let middle = (width / 2.0, height / 2.0);
        let sprite = Sprite::new(texture, middle, cover, 1.0);
        draws.push(Draw::Sprite(sprite.tint([BACKGROUND_BRIGHTNESS; 3])));
    }

    fn cursor(&self, draws: &mut Vec<Draw>) {
        let assets = self.assets;
        let scale = SCREEN_SCALE * assets.options.cursor_size * self.stage.zoom;
        let at = self.stage.place(self.play.cursor);
        let expand = if assets.cursor_expands {
            self.play.cursor_size()
        } else {
            1.0
        };
        draws.push(Draw::Sprite(Sprite {
            rotation: cursor_rotation(assets, self.now),
            top_left: !assets.cursor_centered,
            ..Sprite::new(&assets.cursor, at, scale * expand, 1.0)
        }));
        if let Some(middle) = &assets.cursor_middle {
            draws.push(Draw::Sprite(Sprite {
                top_left: !assets.cursor_centered,
                ..Sprite::new(middle, at, scale, 1.0)
            }));
        }
    }
}

struct TrailPart {
    at: Point,
    time: f64,
    rotation: f32,
}

/// What the cursor leaves behind.
pub struct Trail {
    parts: VecDeque<TrailPart>,
    /// When the next separate piece is due.
    due: f64,
    /// Where the last piece is.
    at: Point,
}

impl Trail {
    pub fn new(at: Point) -> Self {
        Self {
            parts: VecDeque::new(),
            due: f64::NEG_INFINITY,
            at,
        }
    }

    /// With `cursormiddle`, the trail is long and smooth; without it, short
    /// and made of separate pieces.
    fn life(assets: &Assets) -> f64 {
        if assets.cursor_middle.is_some() {
            500.0
        } else {
            150.0
        }
    }

    /// Follows the cursor. To be called at every step of the game.
    pub fn follow(&mut self, play: &Play, assets: &Assets) {
        let Some(texture) = &assets.cursor_trail else {
            return;
        };
        let now = play.now;
        let from = self.at;
        let moved = (play.cursor.0 - from.0).hypot(play.cursor.1 - from.1);
        let rotation = if assets.trail_rotates {
            cursor_rotation(assets, now)
        } else {
            0.0
        };
        if assets.cursor_middle.is_none() {
            if now >= self.due {
                self.due = now + f64::from(SIXTIETH);
                if moved > 0.0 {
                    self.leave(play.cursor, now, rotation);
                }
            }
        } else {
            let size = assets.options.cursor_size;
            let spacing = texture.width() * SCREEN_SCALE * size / 2.5 / size.max(1.0);
            let spacing = spacing.max(0.5);
            let mut travelled = spacing;
            while travelled <= moved {
                let at = between(from, play.cursor, travelled / moved);
                self.leave(at, now, rotation);
                travelled += spacing;
            }
        }
        let life = Self::life(assets);
        while self.parts.front().is_some_and(|p| now - p.time >= life) {
            self.parts.pop_front();
        }
    }

    fn leave(&mut self, at: Point, time: f64, rotation: f32) {
        self.parts.push_back(TrailPart { at, time, rotation });
        self.at = at;
    }

    fn draw(&self, assets: &Assets, stage: &Stage, now: f64, draws: &mut Vec<Draw>) {
        let Some(texture) = &assets.cursor_trail else {
            return;
        };
        let scale = SCREEN_SCALE * assets.options.cursor_size * stage.zoom;
        for part in &self.parts {
            let alpha = 1.0 - ((now - part.time) / Self::life(assets)) as f32;
            draws.push(Draw::Sprite(Sprite {
                rotation: part.rotation,
                additive: assets.cursor_middle.is_some(),
                top_left: !assets.cursor_centered,
                ..Sprite::new(texture, stage.place(part.at), scale, alpha)
            }));
        }
    }
}

fn cursor_rotation(assets: &Assets, now: f64) -> f32 {
    if assets.cursor_rotates {
        (now.rem_euclid(10_000.0) / 10_000.0) as f32 * TAU
    } else {
        0.0
    }
}

/// From 0 to 1, always the same for the same numbers.
fn random(n: u32, salt: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297a_2d39);
    (x ^ (x >> 15)) as f32 / u32::MAX as f32
}
