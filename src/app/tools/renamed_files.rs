//! A file or folder gets another name in the file tree, or another place, and the language servers say what that changes in
//! other files, such as the imports that name it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use horizon_tooling::{Answer, WorkspaceEdit};

use crate::app::HexApp;
use crate::app::workspace::moved_path;
use crate::editor::TabId;
use crate::tools::lsp::LspCompleted;
use crate::workspace::paths_same;

/// What a server was asked about.
#[derive(Debug, Clone)]
pub(in crate::app) struct RenamedFiles {
    /// The old and the new path of each, and whether it is a folder.
    files: Vec<(PathBuf, PathBuf, bool)>,
    /// The versions of the texts that were open, which are the ones the server answers about.
    texts: HashMap<TabId, u64>,
}

impl HexApp {
    /// Asks the servers what the new names change. Nobody waits for that, the files have their names already.
    pub(in crate::app) fn tools_ask_about_renamed(&mut self, files: &[(PathBuf, PathBuf, bool)]) {
        // A server that renames files itself has the rest in the same edit.
        if files.is_empty() || self.tools_state.intelligence.is_changing_files {
            return;
        }
        // Also with what was typed in this frame.
        self.documents_follow_typing();
        let asked = self.tools.lsp.files_renamed(files);
        if asked.is_empty() {
            return;
        }
        let texts = self.with_editor(|editor| {
            let versions = editor.tabs().iter().map(|tab| (tab.id(), tab.document().version()));
            versions.collect::<HashMap<_, _>>()
        });
        self.mount_active_editor();
        for id in asked {
            let renamed = RenamedFiles { files: files.to_vec(), texts: texts.clone() };
            self.tools_state.intelligence.renamed_files.insert(id, renamed);
        }
    }

    /// Changes the other files as the server says, unless somebody wrote in one of them since it was asked.
    pub(in crate::app) fn tools_follow_renamed(&mut self, done: LspCompleted) {
        let asked = self.tools_state.intelligence.renamed_files.remove(&done.id);
        let (Some(asked), Answer::Rename(Some(mut edit))) = (asked, done.answer) else {
            return;
        };
        follow(&mut edit, &asked.files);
        if edit.is_empty() {
            return;
        }
        self.documents_follow_typing();
        let was_written_in = self.with_editor(|editor| {
            editor.tabs().iter().any(|tab| {
                let known = asked.texts.get(&tab.id());
                known.is_some_and(|version| *version != tab.document().version())
                    && tab.path().is_some_and(|path| edit.edits.keys().any(|edited| paths_same(Path::new(edited), path)))
            })
        });
        self.mount_active_editor();
        if was_written_in {
            let why = "The other files still have the old name in them, because one of them was changed in the meantime.";
            self.set_status(why, true);
            return;
        }
        let encoding = self.tools.lsp.position_encoding_of_server(&done.server_key);
        match self.tools_apply_workspace_edit(&edit, encoding) {
            Ok(edited) => self.tools_say_edited(format!("Updated {} for the rename", edited.extent()), edited),
            Err(refusal) => self.set_status(format!("The other files still have the old name in them: {refusal}"), true),
        }
    }
}

/// Puts the edits of a file that has another name now where it is. A server may still call it by the old one.
pub(in crate::app) fn follow(edit: &mut WorkspaceEdit, files: &[(PathBuf, PathBuf, bool)]) {
    let place = |path: &str| {
        let moved = files.iter().find_map(|(from, to, _)| moved_path(Path::new(path), from, to));
        moved.map_or_else(|| path.to_owned(), |path| path.to_string_lossy().into_owned())
    };
    for (path, edits) in std::mem::take(&mut edit.edits) {
        edit.edits.entry(place(&path)).or_default().extend(edits);
    }
    // Under its new name the server counts the versions of a file from the start.
    edit.versions.retain(|path, _| place(path) == *path);
    // The files are where they belong already, so there are only texts to change.
    edit.operations.clear();
    edit.order.clear();
}
