//! A slider and its parts: body, tail, ticks, reverse arrows, head, ball and
//! follow circle.

use std::f32::consts::PI;
use std::sync::Arc;

use crate::osu::beatmap::{SliderEvent, SliderEventKind};
use crate::preview::assets::Judgement;
use crate::preview::map::{Object, Slider};
use crate::preview::motion::{ease_in, ease_out, elastic_out_half, mix, progress, Point};
use crate::preview::play::{Follow, Outcome};
use crate::preview::raster::{Body, Color, DepthColors, Draw, Sprite, DEPTH_STEPS};

use super::objects::CircleDraw;
use super::{Scene, SIXTIETH};

/// A slider fades out over this long after its end.
const FADE_OUT: f32 = 240.0;
/// Reverse arrows beat at this pace, whatever the song's.
const ARROW_BEAT: f32 = 300.0;

impl Scene<'_> {
    pub(super) fn slider(
        &self,
        ix: usize,
        object: &Object,
        slider: &Slider,
        draws: &mut Vec<Draw>,
    ) {
        let since_end = self.since(object.end);
        if self.fade_in(object) <= 0.0 || since_end >= FADE_OUT {
            return;
        }
        let ending = 1.0 - progress(since_end, FADE_OUT);
        let alpha = self.fade_in(object) * ending;
        let color = self.combo_color(ix);

        self.slider_body(object, slider, alpha, color, draws);
        self.slider_tail(ix, object, slider, ending, color, draws);
        self.slider_ticks(ix, object, slider, ending, draws);
        self.reverse_arrows(ix, object, slider, ending, color, draws);
        self.circle(
            CircleDraw {
                circle: &self.assets.slider_head,
                at: object.pos,
                color,
                number: Some(object.number),
                alpha,
                outcome: self.play.states[ix].head,
            },
            draws,
        );
        self.slider_ball(ix, object, slider, ending, color, draws);
    }

    /// How long the body takes to grow to its end: the first third of the
    /// approach, with snaking on.
    fn snaking_time(&self) -> f32 {
        if self.assets.options.snaking_sliders {
            self.map.rules.preempt as f32 / 3.0
        } else {
            0.0
        }
    }

    /// How long since the slider started to appear.
    fn since_appearing(&self, object: &Object) -> f32 {
        self.since(object.start - self.map.rules.preempt)
    }

    fn slider_body(
        &self,
        object: &Object,
        slider: &Slider,
        alpha: f32,
        color: Color,
        draws: &mut Vec<Draw>,
    ) {
        // Stable only snakes in: its one option grows the body from the head
        // (osu! wiki, Client/Options, "Snaking sliders"). Shrinking it behind
        // the ball is lazer's own SnakingOutSliders (SnakingSliderBody.cs).
        let snaking = self.snaking_time();
        let shown = if snaking > 0.0 {
            progress(self.since_appearing(object), snaking)
        } else {
            1.0
        };
        let assets = self.assets;
        let track = assets.slider_track.unwrap_or(color);
        let radius = self.map.rules.radius * self.stage.zoom;
        draws.push(Draw::Body(Body {
            path: Arc::clone(&slider.body),
            from: 0.0,
            to: shown,
            radius,
            zoom: self.stage.zoom,
            offset: self.stage.place((0.0, 0.0)),
            colors: slider_colors(assets.slider_border, track, alpha, radius),
        }));
    }

    /// The circle where the slider ends, there once the body reaches it.
    fn slider_tail(
        &self,
        ix: usize,
        object: &Object,
        slider: &Slider,
        ending: f32,
        color: Color,
        draws: &mut Vec<Draw>,
    ) {
        let ends_far = slider.spans % 2 == 1;
        let wait = if ends_far { self.snaking_time() } else { 0.0 };
        let fade_in = self.map.rules.fade_in as f32;
        let alpha = progress(self.since_appearing(object) - wait, fade_in) * ending;
        // The slider's end is judged by its legacy last tick, the last part.
        let end = self.play.states[ix].parts.last().copied().flatten();
        self.circle(
            CircleDraw {
                circle: &self.assets.slider_end,
                at: object.end_pos,
                color,
                number: None,
                alpha,
                outcome: end.map(|hit| part_outcome(hit, object.end)),
            },
            draws,
        );
    }

    fn slider_ticks(
        &self,
        ix: usize,
        object: &Object,
        slider: &Slider,
        ending: f32,
        draws: &mut Vec<Draw>,
    ) {
        let Some(texture) = &self.assets.slider_tick else {
            return;
        };
        let preempt = self.map.rules.preempt;
        for (part, event) in parts_of(slider) {
            if event.kind != SliderEventKind::Tick {
                continue;
            }
            // lazer's SliderTick: half the way from the slide's start, and
            // more on the first slide.
            let span_start = object.start + f64::from(event.span) * slider.span_duration;
            let lead = if event.span == 0 {
                preempt * 0.66
            } else {
                200.0
            };
            let ahead = (event.time - span_start) / 2.0 + lead;
            let appear = self.since(event.time - ahead);
            let since = self.since(event.time);
            if appear <= 0.0 || since >= 150.0 {
                continue;
            }
            let gone = progress(since, 150.0);
            let alpha = progress(appear, 150.0) * (1.0 - gone).powi(5) * ending;
            let pop = mix(0.5, 1.0, elastic_out_half(progress(appear, 600.0)));
            let followed = self.play.states[ix].parts[part] == Some(true);
            let grow = if followed && since >= 0.0 {
                1.0 + 0.5 * ease_out(gone)
            } else {
                1.0
            };
            let at = on_path(slider, event.progress);
            draws.push(Draw::Sprite(self.sprite(texture, at, pop * grow, alpha)));
        }
    }

    /// An arrow at each turn, over a circle like the tail's.
    fn reverse_arrows(
        &self,
        ix: usize,
        object: &Object,
        slider: &Slider,
        ending: f32,
        color: Color,
        draws: &mut Vec<Draw>,
    ) {
        let repeats = parts_of(slider).filter(|(_, event)| event.kind == SliderEventKind::Repeat);
        for (repeat, (part, event)) in repeats.enumerate() {
            let is_first = repeat == 0;
            // The first waits for the body to get there; each later one
            // shows up under the one before at its end, as that one is hit
            // (lazer's SliderRepeat).
            let appear_at = if is_first {
                object.start - self.map.rules.preempt + f64::from(self.snaking_time())
            } else {
                event.time - 2.0 * slider.span_duration
            };
            let appear = self.since(appear_at);
            let since = self.since(event.time);
            // It goes away in the time of a span, at most.
            let leave = (slider.span_duration as f32).min(300.0);
            if appear <= 0.0 || since >= leave {
                continue;
            }
            let gone = ease_out(progress(since, leave));
            let left = (1.0 - gone) * ending;
            let (circle_in, arrow_in) = if is_first {
                let fade_in = self.map.rules.fade_in as f32;
                (progress(appear, fade_in), progress(appear, 150.0))
            } else {
                (1.0, 1.0)
            };
            let at = on_path(slider, event.progress);
            let turn = self.play.states[ix].parts[part].map(|hit| part_outcome(hit, event.time));
            self.circle(
                CircleDraw {
                    circle: &self.assets.slider_end,
                    at,
                    color,
                    number: None,
                    alpha: circle_in * left,
                    outcome: turn,
                },
                draws,
            );

            // It points back along the path.
            let at_far_end = event.progress > 0.5;
            let mut rotation = if at_far_end {
                slider.path.angle_at(1.0) + PI
            } else {
                slider.path.angle_at(0.0)
            };
            let scale = if since >= 0.0 {
                match turn {
                    Some(turn) if turn.is_hit() => 1.0 + 0.4 * gone,
                    _ => 1.0,
                }
            } else {
                let beat = self.since_appearing(object) % ARROW_BEAT / ARROW_BEAT;
                if self.assets.version > 1.0 {
                    mix(1.3, 1.0, ease_out(beat))
                } else {
                    rotation += mix(5.625, -5.625, beat).to_radians();
                    mix(1.3, 1.0, beat)
                }
            };
            let arrow = self.sprite(&self.assets.reverse_arrow, at, scale, arrow_in * left);
            draws.push(Draw::Sprite(arrow.rotated(rotation)));
        }
    }

    fn slider_ball(
        &self,
        ix: usize,
        object: &Object,
        slider: &Slider,
        ending: f32,
        color: Color,
        draws: &mut Vec<Draw>,
    ) {
        let since = self.since(object.start);
        if since < 0.0 {
            return;
        }
        let at = slider.ball_at(object.start, self.now);
        self.follow_circle(ix, object, slider, at, ending, draws);
        if self.now >= object.end {
            return;
        }
        let assets = self.assets;
        let speed = slider.path.length() as f32 / slider.span_duration.max(1.0) as f32;
        let delay = (0.15 / speed * SIXTIETH).max(SIXTIETH);
        let frames = &assets.slider_ball;
        let ball = &frames[(since / delay) as usize % frames.len()];
        let progress = slider.progress_at(object.start, self.now);
        let span = (f64::from(since) / slider.span_duration.max(1.0)) as u32;
        let going_back = span % 2 == 1;
        draws.push(Draw::Sprite(Sprite {
            rotation: slider.path.angle_at(progress),
            flip: going_back && assets.ball_flips,
            tint: assets.ball_tint.unwrap_or(color),
            ..self.sprite(ball, at, 1.0, 1.0)
        }));
    }

    fn follow_circle(
        &self,
        ix: usize,
        object: &Object,
        slider: &Slider,
        at: Point,
        ending: f32,
        draws: &mut Vec<Draw>,
    ) {
        let since_end = self.since(object.end);
        let (scale, alpha) = match self.play.states[ix].follow {
            Follow::Never => return,
            // It breaks open when the ball is lost.
            Follow::LostAt(time) => {
                let gone = progress(self.since(time), 100.0);
                (mix(1.0, 2.0, gone), 1.0 - gone)
            }
            Follow::Since(_) if since_end >= 0.0 => {
                let leave = progress(since_end, 200.0);
                (mix(1.0, 0.8, ease_out(leave)), 1.0 - ease_in(leave))
            }
            Follow::Since(time) => {
                let since = self.since(time);
                let grow = mix(0.5, 1.0, ease_out(progress(since, 180.0)));
                // It gives a small jump at each tick and turn.
                let jump = match last_tick_or_turn(slider, time, self.now) {
                    Some(passed) if since >= 180.0 => {
                        mix(1.1, 1.0, progress(self.since(passed), 200.0))
                    }
                    _ => 1.0,
                };
                (grow * jump, progress(since, 60.0))
            }
        };
        let ring = self
            .assets
            .frame(&self.assets.follow_circle, self.since(object.start));
        draws.push(Draw::Sprite(self.sprite(ring, at, scale, alpha * ending)));
    }
}

/// The slider's ticks, repeats and end with their index in
/// [`crate::preview::play::ObjectState::parts`].
fn parts_of(slider: &Slider) -> impl Iterator<Item = (usize, &SliderEvent)> {
    let after_head = slider.events.iter().skip(1);
    after_head
        .enumerate()
        .filter(|(_, event)| event.kind != SliderEventKind::Tail)
}

/// When the latest tick or turn after `since` was, up to `now`.
fn last_tick_or_turn(slider: &Slider, since: f64, now: f64) -> Option<f64> {
    slider
        .events
        .iter()
        .rev()
        .filter(|e| matches!(e.kind, SliderEventKind::Tick | SliderEventKind::Repeat))
        .map(|e| e.time)
        .find(|time| *time > since && *time <= now)
}

/// Whether a part was followed, as a circle's outcome.
fn part_outcome(followed: bool, time: f64) -> Outcome {
    let judgement = if followed {
        Judgement::Hit300
    } else {
        Judgement::Miss
    };
    Outcome { judgement, time }
}

/// Where the path is at `progress`, stacked.
fn on_path(slider: &Slider, progress: f64) -> Point {
    let (x, y) = slider.path.position_at(progress);
    (x + slider.stack_offset.0, y + slider.stack_offset.1)
}

/// The colors across a slider, from its edge to its middle, as lazer's
/// `LegacySliderBody.ColourAt`.
pub(super) fn slider_colors(
    border: Color,
    track: Color,
    alpha: f32,
    radius: f32,
) -> Box<DepthColors> {
    const SHADOW: f32 = 1.0 - 59.0 / 64.0;
    const BORDER: f32 = 0.1875;
    let color_at = |depth: f32| -> [f32; 4] {
        if depth <= SHADOW {
            return [0.0, 0.0, 0.0, 0.25 * depth.max(0.0) / SHADOW];
        }
        if depth <= BORDER {
            return [border[0], border[1], border[2], 1.0];
        }
        let t = (depth - BORDER) / (1.0 - BORDER);
        let color = track.map(|c| mix(c / 1.1, (c * 1.125 + 0.25).min(1.0), t) * 0.7);
        [color[0], color[1], color[2], 0.7]
    };
    // Smooth over the width of a pixel, so the border is not jagged.
    let pixel = 1.0 / radius;
    let mut colors = Box::new([[0.0; 4]; DEPTH_STEPS]);
    for (ix, out) in colors.iter_mut().enumerate().skip(1) {
        let depth = (ix as f32 - 0.5) / 254.0;
        for n in 0..8 {
            let sample = color_at(depth + pixel * ((n as f32 + 0.5) / 8.0 - 0.5));
            for (out, value) in out.iter_mut().zip(sample) {
                *out += value * alpha / 8.0;
            }
        }
    }
    colors
}
