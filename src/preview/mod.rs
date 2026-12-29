//! A moment of gameplay drawn with a skin, following osu! stable's rules for
//! timing, size, color and movement.
//!
//! It is drawn here instead of with GPUI elements because skins need things
//! those can't do: rotated, tinted and additive images, and slider bodies.

pub mod assets;
pub mod clock;
pub mod game;
mod motion;
pub mod raster;
pub mod scene;
pub mod song;
pub mod sounds;
