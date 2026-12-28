//! Whether the file on screen was looked at for mistakes, for everything that says so: the list of problems, its tab and the
//! status bar.

use super::HexApp;
use crate::tools::{Checked, Look, ProblemsPanel};
use std::path::PathBuf;
use std::time::Duration;

/// What was shown last.
#[derive(Debug, Default)]
pub(super) struct CheckedState {
    file: Option<PathBuf>,
    look: Option<Look>,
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
        let look = file.map(|file| self.tools.look_at(file));
        let state = &self.tools_state.checked;
        if state.look == look && state.file.as_deref() == file {
            return;
        }
        // The names are looked up only when it is something else.
        let name = |server: &str| self.tools_server_name(server);
        let now = look.as_ref().map_or(Checked::NoFile, |look| look.words(name, |server| self.tools_server_program(server)));
        let is_same = state.now == now && state.file.as_deref() == file;
        let file = file.map(PathBuf::from);
        let state = &mut self.tools_state.checked;
        state.asks_again = look.as_ref().and_then(Look::asks_again);
        state.look = look;
        if !is_same {
            state.file = file;
            state.now = now;
            self.push_checked();
        }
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

#[cfg(test)]
mod tests {
    use horizon_core::Color;
    use horizon_ui::panels::StatusBar;
    use horizon_ui::theme::Tone;

    use crate::app::HexApp;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::bridge::AppAction;

    /// What the status bar says of the problems, its color and its tooltip.
    fn said(hex: &HexApp) -> (String, Option<Color>, String) {
        let bar = hex.ui.get::<StatusBar>(hex.status_bar.expect("a status bar")).expect("the status bar");
        let item = &bar.items()[hex.status_slots.diagnostics];
        (item.text.clone(), item.color, item.tooltip.clone())
    }

    /// It said "No problems" in green for a file that nothing had looked at.
    #[test]
    fn the_status_bar_is_only_green_for_a_file_that_was_checked() {
        let (mut window, folder) = with_a_file("checked-words");
        let file = folder.join("project/words.txt");
        std::fs::write(&file, "words\n").expect("a file");
        app(&mut window).open_file_at(file, None, None);
        window.comes_to_rest();
        let hex = app(&mut window);
        let (says, color, tip) = said(hex);
        assert_eq!((says.as_str(), color), ("Not checked", Some(hex.ui.theme.ink_of(Tone::Neutral))));
        assert!(tip.starts_with("There is nothing in Hex that checks files of this kind."), "{tip}");

        for command in ["file.close_tab", "file.close_tab", "file.close_folder"] {
            app(&mut window).dispatch(AppAction::RunCommand(command.to_owned()));
            window.comes_to_rest();
        }
        assert_eq!(said(app(&mut window)).0, "", "without a folder and a file there is nothing to say");
        drop(window);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
