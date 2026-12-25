//! The model of the time ribbon: the marks of what happened (key presses, prints, reloads,
//! breakpoints, faults) placed along the recorded history, and the pinned values whose history is
//! drawn as small graphs.
//!
//! Both are bounded. The ribbon keeps at most [`MAX_MARKS`] marks of 16 bytes and the pins at most
//! [`MAX_PINS`] rows of [`SAMPLES`] numbers. Buffers are made on first use and then reused, so
//! reading them never allocates.
//!
//! A *position* is a place in history as the debugger or the game counts it: a tick for a running
//! game, a step for a standalone script.
//!
//! Wiring: declare this module in `tools.rs` with `pub mod ribbon;`.

use std::collections::VecDeque;

/// The most marks the ribbon keeps. The oldest one goes first.
pub const MAX_MARKS: usize = 512;
/// The most values that can be pinned at once.
pub const MAX_PINS: usize = 32;
/// The samples kept for each pinned value.
pub const SAMPLES: usize = 128;

/// What a mark on the ribbon stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    /// A key the player pressed.
    Key,
    /// Something the program printed.
    Print,
    /// Code was swapped in.
    Reload,
    /// The program stopped on a breakpoint.
    Breakpoint,
    /// The program stopped on a fault.
    Crash,
}

impl MarkKind {
    /// The word for the mark, so that its color is never the only thing that says what it is.
    pub fn label(self) -> &'static str {
        match self {
            Self::Key => "key press",
            Self::Print => "print",
            Self::Reload => "reload",
            Self::Breakpoint => "breakpoint",
            Self::Crash => "crash",
        }
    }
}

/// One mark on the ribbon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub position: u64,
    pub kind: MarkKind,
}

/// Where a running game is in its own history. Its debugger knows nothing of that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameTime {
    pub oldest: u64,
    pub tick: u64,
    /// It stands still, paused or on an earlier tick.
    pub is_held: bool,
}

/// The marks of the run that is being looked at, and what a running game was asked for.
#[derive(Debug, Default, Clone)]
pub struct TimeRibbon {
    marks: VecDeque<Mark>,
    revision: u64,
    engine_target: Option<u64>,
    game: Option<GameTime>,
    goes_on: bool,
}

impl TimeRibbon {
    /// Adds a mark. The same kind at the same position is kept once.
    pub fn push(&mut self, kind: MarkKind, position: u64) {
        let mark = Mark { position, kind };
        // Only the newest few can repeat: a stop or a burst of output at one position
        if self.marks.iter().rev().take(8).any(|known| *known == mark) {
            return;
        }
        if self.marks.capacity() == 0 {
            self.marks.reserve_exact(MAX_MARKS);
        }
        if self.marks.len() >= MAX_MARKS {
            self.marks.pop_front();
        }
        self.marks.push_back(mark);
        self.revision += 1;
    }

    pub fn marks(&self) -> impl Iterator<Item = &Mark> {
        self.marks.iter()
    }

    pub fn len(&self) -> usize {
        self.marks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// Bumped on every change, for a widget to copy the marks only when they changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn clear(&mut self) {
        if !self.marks.is_empty() {
            self.marks.clear();
            self.revision += 1;
        }
        self.engine_target = None;
    }

    /// Records that the ribbon was dragged to `tick`, for a running game to follow.
    pub fn aim_engine(&mut self, tick: u64) {
        self.engine_target = Some(tick);
    }

    /// Where the running game is, as its host says every frame.
    pub fn set_game(&mut self, game: Option<GameTime>) {
        self.game = game;
    }

    pub fn game(&self) -> Option<GameTime> {
        self.game
    }

    /// Asks the host to let the held game go on.
    pub fn go_on(&mut self) {
        self.goes_on = true;
    }

    /// Whether the held game was asked to go on since the last call.
    pub fn take_goes_on(&mut self) -> bool {
        std::mem::take(&mut self.goes_on)
    }

    /// The tick a drag of the ribbon asked for since the last call. The host of a running game
    /// sends it on as `rewind_to_tick` (`{"tick": T}` over `horizon-bridge`). Only the newest
    /// request is kept, so a fast drag never queues old ticks.
    pub fn take_engine_target(&mut self) -> Option<u64> {
        self.engine_target.take()
    }
}

/// The history of one pinned value.
#[derive(Debug, Clone)]
pub struct Pin {
    name: String,
    /// The newest value as text, for the row beside the graph.
    text: String,
    /// One sample for each recorded position, `NaN` where the value was not a number.
    samples: Box<[f32; SAMPLES]>,
}

impl Pin {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The pinned values. All of them share one ring of positions, so a place along any graph is the
/// same place in history.
#[derive(Debug, Clone)]
pub struct Pins {
    pins: Vec<Pin>,
    positions: Box<[u64; SAMPLES]>,
    /// Where the oldest sample is in the rings.
    start: usize,
    len: usize,
    revision: u64,
}

impl Default for Pins {
    fn default() -> Self {
        Self {
            pins: Vec::new(),
            positions: Box::new([0; SAMPLES]),
            start: 0,
            len: 0,
            revision: 0,
        }
    }
}

impl Pins {
    /// Pins a value by name. False when it is pinned already or there is no room.
    pub fn pin(&mut self, name: &str) -> bool {
        if name.is_empty() || self.pins.len() >= MAX_PINS || self.contains(name) {
            return false;
        }
        self.pins.push(Pin {
            name: name.to_owned(),
            text: String::new(),
            samples: Box::new([f32::NAN; SAMPLES]),
        });
        self.revision += 1;
        true
    }

    pub fn unpin(&mut self, name: &str) -> bool {
        let before = self.pins.len();
        self.pins.retain(|pin| pin.name != name);
        let removed = before != self.pins.len();
        if removed {
            self.revision += 1;
        }
        removed
    }

    pub fn contains(&self, name: &str) -> bool {
        self.pins.iter().any(|pin| pin.name == name)
    }

    pub fn rows(&self) -> &[Pin] {
        &self.pins
    }

    pub fn is_empty(&self) -> bool {
        self.pins.is_empty()
    }

    /// The samples recorded so far.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Forgets the history and keeps the pins: a new run starts.
    pub fn clear_history(&mut self) {
        self.start = 0;
        self.len = 0;
        for pin in &mut self.pins {
            pin.samples.fill(f32::NAN);
            pin.text.clear();
        }
        self.revision += 1;
    }

    fn slot(&self, index: usize) -> usize {
        (self.start + index) % SAMPLES
    }

    /// The position of the sample at `index`, oldest first.
    pub fn position(&self, index: usize) -> Option<u64> {
        (index < self.len).then(|| self.positions[self.slot(index)])
    }

    /// The number of a pin at `index`, oldest first.
    pub fn sample(&self, pin: &Pin, index: usize) -> Option<f32> {
        (index < self.len)
            .then(|| pin.samples[self.slot(index)])
            .filter(|value| value.is_finite())
    }

    /// The smallest and largest number of a pin's history.
    pub fn range(&self, pin: &Pin) -> Option<(f32, f32)> {
        (0..self.len)
            .filter_map(|index| self.sample(pin, index))
            .fold(None, |range, value| {
                Some(range.map_or((value, value), |(low, high): (f32, f32)| {
                    (low.min(value), high.max(value))
                }))
            })
    }

    /// Records what the pinned values are at `position`. `value_of` answers for one name. History
    /// only grows forward: looking at an earlier position (after a rewind) records nothing, and
    /// the same position again only updates the newest sample.
    pub fn record<'a>(&mut self, position: u64, value_of: impl Fn(&str) -> Option<&'a str>) {
        if self.pins.is_empty() {
            return;
        }
        let newest = self
            .len
            .checked_sub(1)
            .map(|at| self.positions[self.slot(at)]);
        if newest.is_some_and(|newest| position < newest) {
            return;
        }
        if !self.pins.iter().any(|pin| value_of(&pin.name).is_some()) {
            return;
        }
        let at = if newest == Some(position) {
            self.slot(self.len - 1)
        } else if self.len < SAMPLES {
            self.len += 1;
            let at = self.slot(self.len - 1);
            self.positions[at] = position;
            for pin in &mut self.pins {
                pin.samples[at] = f32::NAN;
            }
            self.revision += 1;
            at
        } else {
            let at = self.start;
            self.start = (self.start + 1) % SAMPLES;
            self.positions[at] = position;
            for pin in &mut self.pins {
                pin.samples[at] = f32::NAN;
            }
            self.revision += 1;
            at
        };
        for pin in &mut self.pins {
            let Some(text) = value_of(&pin.name) else {
                continue;
            };
            let number = number_of(text);
            if pin.text != text {
                pin.text.clear();
                pin.text.push_str(text);
                self.revision += 1;
            }
            if pin.samples[at].to_bits() != number.to_bits() {
                pin.samples[at] = number;
                self.revision += 1;
            }
        }
    }
}

/// The number a debugger's value text stands for, `NaN` when it is none.
fn number_of(text: &str) -> f32 {
    match text.trim() {
        "true" => 1.0,
        "false" => 0.0,
        other => other.parse::<f32>().unwrap_or(f32::NAN),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ribbon_keeps_the_newest_marks() {
        let mut ribbon = TimeRibbon::default();
        for position in 0..(MAX_MARKS as u64 + 10) {
            ribbon.push(MarkKind::Print, position);
        }
        ribbon.push(MarkKind::Print, MAX_MARKS as u64 + 9);
        assert_eq!(ribbon.len(), MAX_MARKS);
        assert_eq!(ribbon.marks().next().map(|mark| mark.position), Some(10));
    }

    #[test]
    fn pins_record_forward_only_and_wrap() {
        let mut pins = Pins::default();
        assert!(pins.pin("hp"));
        assert!(!pins.pin("hp"));
        for position in 0..(SAMPLES as u64 + 2) {
            let value = position.to_string();
            pins.record(position, |_| Some(value.as_str()));
        }
        assert_eq!(pins.len(), SAMPLES);
        assert_eq!(pins.position(0), Some(2));
        let revision = pins.revision();
        pins.record(5, |_| Some("99"));
        assert_eq!(pins.revision(), revision);
        let pin = &pins.rows()[0];
        assert_eq!(pins.range(pin), Some((2.0, SAMPLES as f32 + 1.0)));
    }
}
