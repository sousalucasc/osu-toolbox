//! Short animations. Everything moves fast at first and settles gently, so
//! the app feels immediate; the longest one takes a quarter of a second.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::{App, Window};

pub const FAST: Duration = Duration::from_millis(140);
pub const SMOOTH: Duration = Duration::from_millis(240);

static REDUCED: AtomicBool = AtomicBool::new(false);

/// Follows the system's setting to show no animations.
pub fn init(cx: &App) {
    REDUCED.store(cx.reduce_motion(), Ordering::Relaxed);
}

/// A number on its way to another one.
#[derive(Debug, Clone, Copy)]
pub struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
    /// Plays even when the system asks for no animations: nothing moves.
    is_fade: bool,
}

/// Whether the system asks for no animations.
pub fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

impl Tween {
    /// Already at `value`.
    pub fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
            duration: Duration::ZERO,
            is_fade: false,
        }
    }

    pub fn between(from: f32, to: f32, duration: Duration) -> Self {
        Self {
            from,
            to,
            start: Instant::now(),
            duration,
            is_fade: false,
        }
    }

    /// From 0 to 1, for something that only fades.
    pub fn fade(duration: Duration) -> Self {
        Self {
            is_fade: true,
            ..Self::between(0.0, 1.0, duration)
        }
    }

    /// Changes course from wherever it is now.
    pub fn go(&mut self, to: f32, duration: Duration) {
        if to != self.to {
            *self = Self {
                is_fade: self.is_fade,
                ..Self::between(self.value(), to, duration)
            };
        }
    }

    pub fn value(&self) -> f32 {
        self.value_after(self.start.elapsed(), reduced())
    }

    fn value_after(&self, elapsed: Duration, reduced: bool) -> f32 {
        if elapsed >= self.duration || self.skips(reduced) {
            return self.to;
        }
        let t = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        self.from + (self.to - self.from) * ease_out(t)
    }

    pub fn is_moving(&self) -> bool {
        !self.skips(reduced()) && self.start.elapsed() < self.duration
    }

    fn skips(&self, reduced: bool) -> bool {
        reduced && !self.is_fade
    }

    /// The value for this frame, asking for another frame if it still moves.
    pub fn animate(&self, window: &Window) -> f32 {
        if self.is_moving() {
            window.request_animation_frame();
        }
        self.value()
    }
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_fast_and_lands_exactly() {
        let tween = Tween::between(10.0, 20.0, Duration::from_millis(100));
        let at = |ms| tween.value_after(Duration::from_millis(ms), false);
        assert_eq!(at(0), 10.0);
        assert!(at(25) > 16.0, "most of the way in the first quarter");
        assert!(at(50) > at(25) && at(50) < 20.0);
        assert_eq!(at(100), 20.0);
        assert_eq!(at(5_000), 20.0);
    }

    #[test]
    fn only_a_fade_plays_with_reduced_motion() {
        let halfway = Duration::from_millis(50);
        let moving = Tween::between(0.0, 1.0, Duration::from_millis(100));
        assert_eq!(moving.value_after(halfway, true), 1.0);
        let fading = Tween::fade(Duration::from_millis(100));
        assert!(fading.value_after(halfway, true) < 1.0);
    }

    #[test]
    fn changes_course_without_a_jump() {
        let mut tween = Tween::between(0.0, 100.0, Duration::from_secs(1000));
        let before = tween.value();
        tween.go(0.0, FAST);
        assert!((tween.value() - before).abs() < 1.0);
    }
}
