//! The bot's whole play of a map, recorded once when the map loads, so any
//! moment can be rebuilt by applying the events up to it.

use std::sync::Arc;

use crate::preview::autoplay::Plan;
use crate::preview::map::PlayMap;

use super::{Event, Play, LONGEST_FRAME, STEP};

#[derive(Debug, Clone)]
pub struct Replay {
    events: Vec<Event>,
    /// The grid step each event happened in, in order.
    stamps: Vec<f64>,
    plan: Arc<Plan>,
}

impl Replay {
    /// Plays `plan` from the map's start to its end.
    pub fn record(map: &Arc<PlayMap>, plan: Arc<Plan>) -> Self {
        let mut play = Play::with_plan(Arc::clone(map), Arc::clone(&plan));
        let mut events = Vec::new();
        let mut stamps = Vec::new();
        // The last object is judged on the first step past its end.
        while play.now <= map.end + 2.0 * STEP {
            play.advance(LONGEST_FRAME, |_| {});
            for stamped in play.take_stamped_events() {
                stamps.push(stamped.at);
                events.push(stamped.event);
            }
        }
        Self {
            events,
            stamps,
            plan,
        }
    }

    /// Every event of the play, in order.
    #[cfg(test)]
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn plan(&self) -> &Arc<Plan> {
        &self.plan
    }

    /// The events of the grid steps up to `grid`.
    pub(super) fn events_until(&self, grid: f64) -> impl Iterator<Item = Event> + '_ {
        let count = self.stamps.partition_point(|at| *at <= grid);
        self.events[..count].iter().copied()
    }
}
