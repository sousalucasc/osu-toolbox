//! Notes placed on the same spot shortly after each other are drawn a little
//! apart, so each one can be seen. Ported from lazer's
//! `OsuBeatmapProcessor.cs` (`applyStacking` and `applyStackingOld`).

use super::Point;

/// Objects closer than this count as the same spot
/// (`OsuBeatmapProcessor.STACK_DISTANCE`).
const STACK_DISTANCE: f32 = 3.0;

/// What stacking needs to know about one object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stackable {
    pub pos: Point,
    pub time: f64,
    pub end_time: f64,
    /// Where the slider ends, after all its slides.
    pub end_pos: Point,
    /// Where the slider's path ends, whatever the number of slides. Old maps
    /// stack on this (`applyStackingOld`).
    pub path_end: Point,
    pub is_spinner: bool,
    pub is_slider: bool,
    /// How many levels up and left it moves. Below 0 is down and right, for
    /// notes after a slider's end. The caller moves it by
    /// `-radius / 10 * stack` on both axes.
    pub stack: i32,
}

/// Sets `stack` on every object, sorted by time. `preempt` is how early
/// objects appear, from the approach rate. Maps from v6 on stack the way
/// stable does today; older ones the old way.
pub fn stack(objects: &mut [Stackable], stack_leniency: f32, preempt: f64, version: u32) {
    for object in objects.iter_mut() {
        object.stack = 0;
    }
    // Objects this close in time can stack (`calculateStackThreshold`,
    // which cuts the preempt to whole ms and multiplies in f32).
    let threshold = f64::from(preempt.trunc() as f32 * stack_leniency);
    if version >= 6 {
        stack_new(objects, threshold);
    } else {
        stack_old(objects, threshold);
    }
}

/// `applyStacking` over the whole map. lazer can also restack a part of
/// it, for the editor; with the whole map, that first pass does nothing.
fn stack_new(objects: &mut [Stackable], threshold: f64) {
    // Backwards, so a stack is built from its last object down.
    for i in (1..objects.len()).rev() {
        if objects[i].stack != 0 || objects[i].is_spinner {
            continue;
        }
        if objects[i].is_slider {
            stack_under_slider(objects, i, threshold);
        } else {
            stack_under_circle(objects, i, threshold);
        }
    }
}

/// Stacks the objects before circle `i` that are on its spot. Circles
/// after a slider's end go down and right instead, under that slider.
fn stack_under_circle(objects: &mut [Stackable], i: usize, threshold: f64) {
    let mut top = i;
    for n in (0..i).rev() {
        let below = objects[n];
        if below.is_spinner {
            continue;
        }
        // Stable compares whole ms here (`HitObjectManager.cs`).
        if objects[top].time.trunc() - below.end_time.trunc() > threshold {
            break;
        }
        if below.is_slider && distance(below.end_pos, objects[top].pos) < STACK_DISTANCE {
            let offset = objects[top].stack - below.stack + 1;
            for object in &mut objects[n + 1..=i] {
                if distance(below.end_pos, object.pos) < STACK_DISTANCE {
                    object.stack -= offset;
                }
            }
            // The slider itself is stacked when the outer loop reaches it.
            break;
        }
        if distance(below.pos, objects[top].pos) < STACK_DISTANCE {
            objects[n].stack = objects[top].stack + 1;
            top = n;
        }
    }
}

/// From the first slider of a stack, everything before goes up and left.
fn stack_under_slider(objects: &mut [Stackable], i: usize, threshold: f64) {
    let mut top = i;
    for n in (0..i).rev() {
        let below = objects[n];
        if below.is_spinner {
            continue;
        }
        if objects[top].time - below.time > threshold {
            break;
        }
        if distance(below.end_pos, objects[top].pos) < STACK_DISTANCE {
            objects[n].stack = objects[top].stack + 1;
            top = n;
        }
    }
}

/// `applyStackingOld`, for maps before v6: each object counts the ones
/// stacked on it later, and notes on a slider's path end go down and right.
fn stack_old(objects: &mut [Stackable], threshold: f64) {
    for i in 0..objects.len() {
        let current = objects[i];
        if current.stack != 0 && !current.is_slider {
            continue;
        }
        let mut chain_end = current.end_time;
        let mut slider_stack = 0;
        // Where later notes stack down and right: the path's end.
        let end_pos = if current.is_slider {
            current.path_end
        } else {
            current.pos
        };
        for j in i + 1..objects.len() {
            let later = objects[j];
            // Stable uses the later object's start here, not its end.
            if later.time - threshold > chain_end {
                break;
            }
            if distance(later.pos, current.pos) < STACK_DISTANCE {
                objects[i].stack += 1;
                chain_end = later.time;
            } else if distance(later.pos, end_pos) < STACK_DISTANCE {
                slider_stack += 1;
                objects[j].stack -= slider_stack;
                chain_end = later.time;
            }
        }
    }
}

fn distance(a: Point, b: Point) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

#[cfg(test)]
mod tests {
    use crate::osu::beatmap::{stack, Point, Stackable};

    /// Approach rate 9.
    const PREEMPT: f64 = 600.0;

    fn circle(pos: Point, time: f64) -> Stackable {
        Stackable {
            pos,
            time,
            end_time: time,
            end_pos: pos,
            path_end: pos,
            is_spinner: false,
            is_slider: false,
            stack: 0,
        }
    }

    fn slider(pos: Point, time: f64, end: Point, end_time: f64) -> Stackable {
        Stackable {
            end_time,
            end_pos: end,
            path_end: end,
            is_slider: true,
            ..circle(pos, time)
        }
    }

    fn stacks(mut objects: Vec<Stackable>, version: u32) -> Vec<i32> {
        stack(&mut objects, 0.7, PREEMPT, version);
        objects.iter().map(|o| o.stack).collect()
    }

    #[test]
    fn notes_on_the_same_spot_stack_up_left() {
        let objects = vec![
            circle((100.0, 100.0), 0.0),
            circle((100.0, 100.0), 100.0),
            circle((100.0, 100.0), 200.0),
        ];
        assert_eq!(stacks(objects, 14), vec![2, 1, 0]);
    }

    #[test]
    fn notes_too_far_apart_in_time_dont_stack() {
        // The window is 600 * 0.7 = 420 ms.
        let objects = vec![circle((100.0, 100.0), 0.0), circle((100.0, 100.0), 421.0)];
        assert_eq!(stacks(objects, 14), vec![0, 0]);
    }

    #[test]
    fn old_maps_stack_the_old_way() {
        // Each circle is 2 px from the next, so the first and last are 4 px
        // apart. The new way chains them; the old one only stacks a circle
        // with the ones near it.
        let objects = vec![
            circle((100.0, 100.0), 0.0),
            circle((102.0, 100.0), 100.0),
            circle((104.0, 100.0), 200.0),
        ];
        assert_eq!(stacks(objects.clone(), 14), vec![2, 1, 0]);
        assert_eq!(stacks(objects, 5), vec![1, 1, 0]);
    }

    #[test]
    fn circles_on_a_slider_end_stack_down_right() {
        let objects = vec![
            slider((100.0, 100.0), 0.0, (200.0, 100.0), 300.0),
            circle((200.0, 100.0), 400.0),
            circle((200.0, 100.0), 500.0),
        ];
        assert_eq!(stacks(objects.clone(), 14), vec![0, -1, -2]);
        assert_eq!(stacks(objects, 5), vec![0, -1, -2]);
    }

    #[test]
    fn spinners_never_stack() {
        let mut spinner = circle((256.0, 192.0), 100.0);
        spinner.is_spinner = true;
        spinner.end_time = 200.0;
        let objects = vec![
            circle((256.0, 192.0), 0.0),
            spinner,
            circle((256.0, 192.0), 300.0),
        ];
        assert_eq!(stacks(objects, 14), vec![1, 0, 0]);
    }
}
