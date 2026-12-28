//! An extension that somebody writes in Hex: the folder it belongs into, and F5, which starts it in this Hex.

use std::path::{Path, PathBuf};

use super::super::HexApp;
use super::super::shell::{NoticeAction, NoticeSeverity};
use super::trust::{on_one_line, shown};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::extensions::{ExtensionManifest, ExtensionSource, PROJECT_FILE, read_manifest};

pub(super) const OPEN_FOLDER: &str = "extensions.open_folder";

impl HexApp {
    pub(in crate::app) fn extensions_own_commands() -> Vec<CommandDescriptor> {
        vec![CommandDescriptor {
            id: OPEN_FOLDER,
            label: "Extensions: Open Extensions Folder",
            category: "Extensions",
            shortcut: "",
            action: AppAction::RunCommand(OPEN_FOLDER.to_owned()),
        }]
    }

    pub(in crate::app) fn extensions_own_run_command(&mut self, id: &str) -> bool {
        if id != OPEN_FOLDER {
            return false;
        }
        match self.extensions_own_root().map(|root| std::fs::create_dir_all(&root).map(|()| root)) {
            Some(Ok(root)) => self.workspace_reveal_in_system(&[root]),
            Some(Err(why)) => self.set_status(format!("The folder of the extensions can't be made, {why}"), true),
            None => self.set_status("This Hex keeps no files, so it has no folder for extensions.", true),
        }
        true
    }

    /// Where the extensions of the user are. The folder is perhaps not there yet.
    pub(in crate::app) fn extensions_own_root(&self) -> Option<PathBuf> {
        let data_dir = super::super::session::rust_hex_data_dir();
        #[cfg(test)]
        let data_dir = self.test_data_dir.clone().or(data_dir);
        data_dir.map(|root| root.join("extensions"))
    }

    /// Opens the scripts of an extension in tabs, its manifest in front, so that somebody can read them before they trust it.
    pub(super) fn extensions_open_files_of(&mut self, folder: &Path) {
        const MOST: usize = 12;
        let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
        let is_script = |file: &PathBuf| file.is_file() && file.extension().is_some_and(|end| end == "hor");
        let mut files: Vec<_> = files.filter(is_script).collect();
        // The one that is opened last is in front.
        files.sort_by_key(|file| (file.file_name().is_some_and(|name| name == PROJECT_FILE), file.clone()));
        if files.is_empty() {
            self.set_status(format!("No script is in {}", shown(&folder.to_string_lossy())), true);
            return;
        }
        let first = files.len().saturating_sub(MOST);
        self.close_extensions_manager();
        self.queue.extend(files.drain(first..).map(AppAction::OpenFile));
    }

    /// F5 and Ctrl+F5 in the project of an extension start it in this Hex, with its files as they are now. `false` if the
    /// folder that is open is something else.
    pub(in crate::app) fn extensions_start_open_one(&mut self) -> bool {
        let Some(root) = self.primary_root() else { return false };
        if extension_in(&root).is_none() {
            return false;
        }
        self.save_all_now();
        // Somebody may just have written this into it.
        let Some(manifest) = extension_in(&root) else { return false };
        let own_root = self.extensions_own_root();
        if !own_root.as_deref().is_some_and(|own| root.parent().is_some_and(|parent| is_same(parent, own))) {
            let place = own_root.map(|own| format!(", {}", shown(&own.to_string_lossy()))).unwrap_or_default();
            self.shell_notify(
                NoticeSeverity::Info,
                format!("Hex starts an extension from the folder of the extensions{place}. Move this one there and open it again."),
                vec![NoticeAction::new("Open Extensions Folder", AppAction::RunCommand(OPEN_FOLDER.to_owned()))],
            );
            return true;
        }
        // F5 runs the code of a folder that is trusted, here as everywhere, so nothing is asked about each change. Whether Hex
        // starts it by itself from now on is another question, which the list of extensions asks.
        if !self.tools.is_workspace_trusted() {
            let folders = self.tools.workspace_roots().to_vec();
            self.tools_ask_for_trust("The extension", folders, |app| {
                app.extensions_start_open_one();
            });
            return true;
        }
        self.discover_extensions(None, own_root.as_deref());
        let name = on_one_line(&manifest.name);
        let known = self.extensions.list().iter().find(|entry| is_same(&entry.manifest.folder, &root)).map(|entry| entry.manifest.id.clone());
        let Some(id) = known else {
            self.set_status(format!("There is another extension called {}, so this folder needs another name.", manifest.id), true);
            return true;
        };
        self.sync_extensions_snapshot();
        let started = self.extensions.look_at(&id).and_then(|look| self.extensions.start_for_now(look));
        self.drain_extension_effects();
        match started {
            Ok(()) => self.set_status(format!("{name} runs until you close Hex. Its commands are in the palette."), false),
            Err(why) => self.set_status(why.to_string(), true),
        }
        self.preferences_sync_extension_keys();
        self.extensions_state.manager_dirty = true;
        true
    }
}

/// What the project in `folder` says of itself, if it is an extension.
fn extension_in(folder: &Path) -> Option<ExtensionManifest> {
    let text = std::fs::read_to_string(folder.join(PROJECT_FILE)).ok()?;
    read_manifest(folder, ExtensionSource::User, &text).ok()?
}

fn is_same(one: &Path, other: &Path) -> bool {
    one == other || dunce::canonicalize(one).ok().zip(dunce::canonicalize(other).ok()).is_some_and(|(one, other)| one == other)
}
