//! What Hex still has under way behind its frames, for a program that waits for it instead of for a clock.
use horizon_ui::terminal_tabs::TerminalTabs;

use crate::engine::EngineWorkspaceView;
use crate::search::SearchPanel;

use super::HexApp;
use super::engine_mode::window::{picker_ui, workspace};

impl HexApp {
    /// The first thing that isn't there yet, `None` once a frame shows everything that was asked for. What runs in a
    /// terminal belongs to somebody else, so it doesn't count.
    #[doc(hidden)]
    #[must_use]
    pub fn at_work(&self) -> Option<&'static str> {
        let searches = || self.search_panel.and_then(|id| self.read_sidebar_ui(|ui| ui.get::<SearchPanel>(id).is_some_and(|panel| panel.is_at_work())));
        let server_starts = || self.editor.active_path().is_some_and(|path| self.tools.lsp.is_starting(path) || self.tools.lsp.work_of(path).is_some());
        if picker_ui!(ref self).is_dismissing() || self.nav_picker_open() {
            Some("a list to choose from")
        } else if searches() == Some(true) {
            Some("the search")
        } else if self.nav_is_replacing() {
            Some("Replace All")
        } else if self.engine_waits_for_game() {
            Some("the start of the game")
        } else if workspace!(self).is_some_and(EngineWorkspaceView::is_loading_3d) {
            Some("the 3D scene")
        } else if workspace!(self).is_some_and(EngineWorkspaceView::is_cooking_cells) {
            Some("the proxies of the cells")
        } else if server_starts() {
            Some("the language server")
        } else {
            None
        }
    }

    /// How many commands the shell in front has run, while it waits for the next one. Only a shell that says where its prompt is
    /// is known to.
    #[doc(hidden)]
    #[must_use]
    pub fn terminal_waits(&self) -> Option<usize> {
        let waits = |term: &TerminalTabs| {
            let pane = term.active_pane()?;
            pane.emulator()?.tracker().at_prompt().then(|| pane.blocks().len())
        };
        self.terminal_read(waits).flatten()
    }
}
