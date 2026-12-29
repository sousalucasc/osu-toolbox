//! With `OSU_TOOLBOX_PREVIEW_STATS=1`, prints every 5 seconds how many
//! pictures a second the preview drew and how long the CPU took for each.
//! Used to measure the preview; costs nothing when it is off.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

static ON: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("OSU_TOOLBOX_PREVIEW_STATS").is_some_and(|v| v == "1"));

const EVERY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct FrameStats {
    since: Option<Instant>,
    frames: u32,
    busy: Duration,
    slowest: Duration,
}

impl FrameStats {
    /// Counts one picture that took `took` of CPU time to make.
    pub fn count(&mut self, took: Duration) {
        if !*ON {
            return;
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        self.frames += 1;
        self.busy += took;
        self.slowest = self.slowest.max(took);
        let elapsed = since.elapsed();
        if elapsed >= EVERY {
            let frames = f64::from(self.frames);
            let fps = frames / elapsed.as_secs_f64();
            let average = self.busy.as_secs_f64() * 1000.0 / frames;
            let slowest = self.slowest.as_secs_f64() * 1000.0;
            eprintln!("STATS fps={fps:.1} draw_ms={average:.2} worst_ms={slowest:.2}");
            *self = Self::default();
        }
    }
}

/// Prints how long something took, such as loading a map or a seek, when
/// measuring.
pub fn report(what: &str, took: Duration) {
    if *ON {
        eprintln!("STATS {what}_ms={:.2}", took.as_secs_f64() * 1000.0);
    }
}

/// Prints a line about what is being measured, such as which map plays.
pub fn note(text: &str) {
    if *ON {
        eprintln!("STATS {text}");
    }
}
