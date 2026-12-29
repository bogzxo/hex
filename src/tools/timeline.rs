//! The time-travel model of a HIDL (or any step-back capable) debug session: where the session is in
//! time, which ticks the adapter kept, where history forked or code was swapped in, and the geometry
//! of the scrubber that shows it.
//!
//! The adapter says all of it (`hidl/timeline`, see `horizon_tooling::DebugTimeline`); nothing here is
//! estimated. [`TimelineView`] is what [`super::debug::DebugManager`] keeps from the last answer and what
//! the widgets read: the tick marks of the scrubber, its markers (a reload is a code swap at a boundary,
//! a divergence is where the run stopped matching its recording), and the tick under the pointer.

use horizon_tooling::{DebugTimeline, TimelineMarker};

/// How a marker is drawn and what it is called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerKind {
    /// Code was swapped in at this boundary (fix-and-resume, hot reload).
    Reload,
    /// The run stopped matching its recording here (an effect the recording lacks, a state digest
    /// that differs).
    Diverged,
    /// A kind this client does not know, kept so it still shows.
    Other,
}

impl MarkerKind {
    pub fn of(marker: &TimelineMarker) -> Self {
        if marker.is_reload() {
            Self::Reload
        } else if marker.is_divergence() {
            Self::Diverged
        } else {
            Self::Other
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Reload => "reload",
            Self::Diverged => "diverged",
            Self::Other => "marker",
        }
    }
}

/// One marker placed on the scrubber.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedMarker {
    pub tick: u64,
    pub step: u64,
    pub kind: MarkerKind,
    pub detail: String,
    /// Where it sits along the scrubber, 0 at the oldest retained tick and 1 at the newest.
    pub fraction: f32,
}

impl PlacedMarker {
    /// A line for a tooltip or the list.
    pub fn describe(&self) -> String {
        if self.detail.is_empty() {
            format!(
                "tick {}, step {}: {}",
                self.tick,
                self.step,
                self.kind.label()
            )
        } else {
            format!(
                "tick {}, step {}: {} ({})",
                self.tick,
                self.step,
                self.kind.label(),
                self.detail
            )
        }
    }
}

/// What the scrubber and the timeline list read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TimelineView {
    /// The adapter's last answer. `None` until one came (or the adapter has no timeline).
    pub timeline: Option<DebugTimeline>,
    /// The retained ticks, oldest first, from the page the adapter sent.
    pub ticks: Vec<u64>,
    pub markers: Vec<PlacedMarker>,
    /// The tick the session is at now.
    pub current: u64,
    /// The tick being scrubbed to (a drag is under way), `None` when it is not.
    pub scrubbing: Option<u64>,
    /// The step within the tick.
    pub step: u64,
    /// The first and last retained tick.
    pub oldest: u64,
    pub newest: u64,
    /// Whether `stepBack` and `reverseContinue` work now, and if not, why.
    pub reverse_available: bool,
    pub reverse_across_ticks: bool,
    pub reverse_reason: Option<String>,
}

impl TimelineView {
    /// Builds the view of an answer. `fallback_tick` is used before any answer came.
    pub fn from_timeline(timeline: &DebugTimeline) -> Self {
        let ticks: Vec<u64> = timeline.ticks.iter().map(|t| t.tick).collect();
        let oldest = timeline
            .oldest_tick()
            .or_else(|| ticks.first().copied())
            .unwrap_or(timeline.tick);
        let newest = timeline
            .newest_tick()
            .or_else(|| ticks.last().copied())
            .unwrap_or(timeline.tick)
            .max(timeline.tick)
            .max(oldest);
        let span = (newest.saturating_sub(oldest)).max(1) as f32;
        let markers = timeline
            .markers
            .iter()
            .map(|m| PlacedMarker {
                tick: m.tick,
                step: m.step,
                kind: MarkerKind::of(m),
                detail: m.detail.clone(),
                fraction: ((m.tick.saturating_sub(oldest)) as f32 / span).clamp(0.0, 1.0),
            })
            .collect();
        Self {
            ticks,
            markers,
            current: timeline.tick,
            scrubbing: None,
            step: timeline.step,
            oldest,
            newest,
            reverse_available: timeline.reverse.available,
            reverse_across_ticks: timeline.reverse.across_ticks,
            reverse_reason: timeline.reverse.reason.clone(),
            timeline: Some(timeline.clone()),
        }
    }

    /// Whether the session is rewound into earlier history (older tick than newest retained).
    pub fn is_rewound(&self) -> bool {
        self.newest > self.oldest && self.current < self.newest
    }

    /// Concise badge label for the scrubber / toolbar (`Tick N / M` or `Step N`).
    pub fn badge_label(&self) -> String {
        if self.newest <= self.oldest && self.step > 0 {
            format!("Step {}", self.step)
        } else if self.newest > self.oldest {
            format!("Tick {} of {}", self.current, self.newest)
        } else {
            format!("Tick {}", self.current)
        }
    }

    /// Whether there is anything to scrub: the adapter keeps a ring of snapshots with more than the
    /// current tick in it.
    pub fn is_scrubbable(&self) -> bool {
        self.timeline.as_ref().is_some_and(|t| t.enabled) && self.newest > self.oldest
    }

    /// The fraction of the scrubber the tick is at.
    pub fn fraction_of(&self, tick: u64) -> f32 {
        let span = self.newest.saturating_sub(self.oldest).max(1) as f32;
        (tick.saturating_sub(self.oldest) as f32 / span).clamp(0.0, 1.0)
    }

    /// The retained tick nearest the fraction (a pointer's place along the scrubber). `jump` goes to
    /// the nearest retained tick at or before what is asked, so a tick that is not retained is
    /// snapped to the one that is.
    pub fn tick_at_fraction(&self, fraction: f32) -> u64 {
        let wanted = self.oldest
            + (fraction.clamp(0.0, 1.0) * self.newest.saturating_sub(self.oldest) as f32).round()
                as u64;
        match self.ticks.iter().rev().find(|t| **t <= wanted) {
            Some(tick) => *tick,
            None => self.ticks.first().copied().unwrap_or(wanted),
        }
    }

    /// The marker on or nearest `tick`, within `radius` ticks.
    pub fn marker_near(&self, tick: u64, radius: u64) -> Option<&PlacedMarker> {
        self.markers
            .iter()
            .filter(|m| m.tick.abs_diff(tick) <= radius)
            .min_by_key(|m| m.tick.abs_diff(tick))
    }

    /// The reloads, newest last.
    pub fn reloads(&self) -> impl Iterator<Item = &PlacedMarker> {
        self.markers.iter().filter(|m| m.kind == MarkerKind::Reload)
    }

    /// The divergences, newest last.
    pub fn divergences(&self) -> impl Iterator<Item = &PlacedMarker> {
        self.markers
            .iter()
            .filter(|m| m.kind == MarkerKind::Diverged)
    }

    /// A line for the status bar and the console.
    pub fn summary(&self) -> String {
        match &self.timeline {
            Some(timeline) => timeline.summary(),
            None => "no timeline".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_tooling::{TimelineReverse, TimelineRing, TimelineTick};

    fn sample() -> DebugTimeline {
        DebugTimeline {
            enabled: true,
            tick: 8,
            step: 3,
            reverse: TimelineReverse {
                available: true,
                across_ticks: true,
                reason: None,
            },
            ring: Some(TimelineRing {
                entries: 3,
                oldest: Some(0),
                newest: Some(10),
                ..TimelineRing::default()
            }),
            markers: vec![TimelineMarker {
                tick: 5,
                step: 2,
                sequence: 1,
                kind: "reload".into(),
                detail: "fix".into(),
            }],
            ticks: vec![
                TimelineTick {
                    tick: 0,
                    effects: 0,
                },
                TimelineTick {
                    tick: 5,
                    effects: 4,
                },
                TimelineTick {
                    tick: 10,
                    effects: 9,
                },
            ],
            ..DebugTimeline::default()
        }
    }

    #[test]
    fn the_scrubber_snaps_to_a_retained_tick() {
        let view = TimelineView::from_timeline(&sample());
        assert!(view.is_scrubbable());
        assert_eq!(view.tick_at_fraction(0.0), 0);
        assert_eq!(view.tick_at_fraction(0.7), 5);
        assert_eq!(view.tick_at_fraction(1.0), 10);
        assert_eq!(view.markers[0].kind, MarkerKind::Reload);
        assert!((view.markers[0].fraction - 0.5).abs() < 0.001);
    }
}
