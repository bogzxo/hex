//! What a benchmark has to see of the running app: whether a piece of background work is done and
//! how much of it there is. `benches/speed.rs` is the only caller. Nothing here changes what a
//! frame does.

use std::path::PathBuf;

use horizon::ui::editor::CodeEditor;

use super::HexApp;
use crate::bridge::DiagnosticItem;
use crate::search::SearchPanel;
use crate::workspace::ExplorerPanel;

/// How far the work behind the windows has come.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    /// Rows the Explorer lists.
    pub tree_rows: usize,
    /// Files Go to File can find, `None` until the index is there.
    pub indexed_files: Option<usize>,
    /// Rows the open picker lists, `None` while none is open.
    pub picker_rows: Option<usize>,
    pub searching: bool,
    pub search_results: usize,
    pub files_searched: usize,
}

impl HexApp {
    #[doc(hidden)]
    pub fn measure_progress(&mut self) -> Progress {
        let (explorer, search) = (self.explorer_panel, self.search_panel);
        let (indexed_files, picker_rows) = self.nav_measure();
        let mut now = Progress {
            indexed_files,
            picker_rows,
            ..Progress::default()
        };
        self.with_sidebar_ui(|ui| {
            if let Some(panel) = explorer.and_then(|id| ui.get::<ExplorerPanel>(id)) {
                now.tree_rows = panel.workspace().visible_rows().len();
            }
            if let Some(panel) = search.and_then(|id| ui.get::<SearchPanel>(id)) {
                now.searching = panel.wants_tick();
                now.search_results = panel.state().results().len();
                now.files_searched = panel.state().files_scanned();
            }
        });
        now
    }

    /// The editor on screen.
    #[doc(hidden)]
    pub fn measure_editor<R>(&mut self, f: impl FnOnce(&mut CodeEditor) -> R) -> Option<R> {
        self.with_mounted_editor(f)
    }

    /// The file on screen.
    #[doc(hidden)]
    pub fn measure_path(&self) -> Option<PathBuf> {
        self.editor.active_path().map(PathBuf::from)
    }

    /// Puts a text in the search view, as typing it there does.
    #[doc(hidden)]
    pub fn measure_search(&mut self, text: &str) {
        let search = self.search_panel;
        self.with_sidebar_ui(|ui| {
            if let Some(panel) = search.and_then(|id| ui.get_mut::<SearchPanel>(id)) {
                panel.state_mut().set_query(text);
            }
        });
    }

    /// Whether the open picker still shows the rows of the text before.
    #[doc(hidden)]
    pub fn measure_picker_waits(&self) -> bool {
        self.nav_measure_waits()
    }

    /// Reads the files of the workspace for Go to File, the way opening the picker does.
    #[doc(hidden)]
    pub fn measure_index_files(&mut self) {
        let roots = self.nav_roots();
        self.nav_ensure_file_index(&roots);
    }

    /// Problems as a build in the terminal reports them.
    #[doc(hidden)]
    pub fn measure_problems(&mut self, problems: Vec<DiagnosticItem>) {
        self.terminal_problems = problems;
        self.diagnostics_dirty = true;
    }

    /// The folder the settings and the session of this run go to.
    #[doc(hidden)]
    pub fn measure_data_dir() -> Option<PathBuf> {
        super::session::rust_hex_data_dir()
    }
}
