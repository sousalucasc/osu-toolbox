//! The curves that osu!'s animations follow.

use std::f32::consts::TAU;

pub type Point = (f32, f32);

/// How much of `duration` has passed, from 0 to 1.
pub fn progress(elapsed: f32, duration: f32) -> f32 {
    (elapsed / duration).clamp(0.0, 1.0)
}

pub fn ease_out(t: f32) -> f32 {
    t * (2.0 - t)
}

pub fn ease_in(t: f32) -> f32 {
    t * t
}

/// Goes past the end and swings back a little.
pub fn elastic_out_half(t: f32) -> f32 {
    const SPEED: f32 = TAU / 0.3;
    const SHIFT: f32 = 0.3 / 4.0;
    let offset = 2f32.powi(-10) * ((0.5 - SHIFT) * SPEED).sin();
    2f32.powf(-10.0 * t) * ((0.5 * t - SHIFT) * SPEED).sin() + 1.0 - offset * t
}

pub fn mix(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

pub fn between(from: Point, to: Point, t: f32) -> Point {
    (mix(from.0, to.0, t), mix(from.1, to.1, t))
}
