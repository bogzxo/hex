//! Whether the file on screen was looked at for mistakes, for everything that says so: the list of problems, its tab and the
//! status bar.

use super::HexApp;
use crate::tools::{Checked, ProblemsPanel};
use std::path::PathBuf;
use std::time::Duration;

/// What was shown last.
#[derive(Debug, Default)]
pub(super) struct CheckedState {
    file: Option<PathBuf>,
    now: Checked,
    /// When only time decides how it goes on.
    asks_again: Option<Duration>,
}

impl HexApp {
    /// What is known about the mistakes in the file on screen, as of this frame.
    pub(in crate::app) fn checked(&self) -> &Checked {
        &self.tools_state.checked.now
    }

    /// After how long to look again, for a window that rests.
    pub(in crate::app) fn checked_asks_again(&self) -> Option<Duration> {
        self.tools_state.checked.asks_again
    }

    /// Looks once a frame, and tells the list when it is something else.
    pub(in crate::app) fn sync_checked(&mut self) {
        let tab = self.editor.active_tab().filter(|tab| !tab.is_diff() && !tab.is_placeholder());
        let file = tab.and_then(|tab| tab.path());
        let (now, asks_again) = file.map_or((Checked::NoFile, None), |file| self.tools.checked(file));
        let state = &self.tools_state.checked;
        let is_same = state.now == now && state.file.as_deref() == file;
        let file = if is_same { None } else { file.map(PathBuf::from) };
        self.tools_state.checked.asks_again = asks_again;
        if is_same {
            return;
        }
        self.tools_state.checked.file.clone_from(&file);
        self.tools_state.checked.now = now.clone();
        self.push_checked();
    }

    /// Gives the list what is known, also after it was made anew.
    pub(in crate::app) fn push_checked(&mut self) {
        let CheckedState { file, now, .. } = &self.tools_state.checked;
        let (file, now) = (file.clone(), now.clone());
        let panel = self.problems_panel;
        self.with_bottom_ui(|ui| {
            if let Some(panel) = panel.and_then(|id| ui.get_mut::<ProblemsPanel>(id)) {
                panel.show_checked(file, now);
            }
        });
        self.ui.request_redraw();
    }
}
