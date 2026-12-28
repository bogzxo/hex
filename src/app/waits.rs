//! What waits longer than somebody may leave the window alone, and so asks for a frame at its own time.
//!
//! A window at rest draws no frames, and what is looked at in each of them would wait until somebody moves the mouse. The first two
//! seconds after a key or an answer have frames of their own, see [`crate::answers::comes_back_in`]. What waits longer or as long as
//! a setting says belongs here.

use std::time::Duration;

use super::HexApp;
use crate::search::SearchPanel;

/// How long until what stood for `seconds` reads differently, as minutes and then as hours.
pub(super) const fn ago_turns_in(seconds: u64) -> Duration {
    let step = if seconds < 3600 { 60 } else { 3600 };
    Duration::from_secs(step - seconds % step)
}

impl HexApp {
    /// How long until the first of them wants a frame.
    pub(super) fn waits(&self) -> Option<Duration> {
        let router = self.shell_state.router.turns_in(self.started_at.elapsed().as_secs_f64());
        let waits = [
            self.auto_saves_in(),
            self.guidance_waits(),
            self.vcs_checks_ask_in().filter(|_| self.window_focused),
            self.vcs_gives_up_in(),
            self.by_name_gives_up_in(),
            self.agentic_keeps_in(),
            self.sections_turn_in(),
            self.testing_ago_turns_in(),
            self.start_waits(),
            self.read_sidebar_ui(|ui| ui.get::<SearchPanel>(self.search_panel?)?.begins_in()).flatten(),
            router,
        ];
        // A clock that rounds down would come a moment too early, and then once more.
        waits.into_iter().flatten().min().map(|wait| wait + Duration::from_millis(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_about_the_past_changes_with_the_minute_and_later_with_the_hour() {
        for (seconds, turns) in [(0, 60), (59, 1), (60, 60), (3599, 1), (3600, 3600), (7199, 1)] {
            assert_eq!(ago_turns_in(seconds), Duration::from_secs(turns), "after {seconds} s");
        }
    }
}
