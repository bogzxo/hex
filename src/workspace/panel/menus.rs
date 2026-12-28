//! The menus of the Explorer: of a row, of the whole tree, and of the button with the plus.

use std::path::{Path, PathBuf};

use horizon_ui::menus::MenuEntries;

use super::{Explorer, ExplorerFolderRequest};
use crate::theme::icon_names;
use crate::workspace::tags::FinderTags;
use crate::workspace::tree::{ExplorerViewMode, NodeKind, TreeRow};

/// What an entry of a menu of the Explorer does.
#[derive(Debug, Clone)]
pub enum MenuCommand {
    Open(PathBuf),
    OpenBeside(PathBuf),
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Cut(Vec<PathBuf>),
    Copy(Vec<PathBuf>),
    Paste(PathBuf),
    Duplicate(PathBuf),
    Rename(PathBuf),
    RequestTrash(PathBuf),
    CopyPath(PathBuf),
    CopyRelativePath(PathBuf),
    /// Keeps a file for "Compare with Selected" of another one.
    SelectForCompare(PathBuf),
    ToggleTag(PathBuf, FinderTags),
    ClearTags(PathBuf),
    RemoveRoot(PathBuf),
    Properties(PathBuf),
    Request(ExplorerFolderRequest),
    Refresh,
    CollapseAll,
    /// Shows what `files.exclude` leaves out, or hides it again.
    ShowHidden,
    ToggleView,
    OpenFolderDialog,
    Undo,
}

pub(super) type Entries = MenuEntries<MenuCommand>;

fn menu_item(entries: &mut Entries, label: &str, shortcut: &str, icon: &str, is_enabled: bool, command: MenuCommand) {
    let item = entries.add(label, command);
    item.shortcut = shortcut.to_owned();
    item.icon = icon.to_owned();
    item.enabled = is_enabled;
}

impl Explorer {
    /// What compares the file of a row, or the two files that are selected.
    fn push_compare_entries(&self, entries: &mut Entries, row: &TreeRow, path: &Path, selected: &[PathBuf]) {
        let compare = |entries: &mut Entries, label: &str, first: &Path, second: &Path| {
            let request = ExplorerFolderRequest::Compare { first: first.to_owned(), second: second.to_owned() };
            menu_item(entries, label, "", "diff", true, MenuCommand::Request(request));
        };
        if !row.kind.is_file() || selected.len() > 2 {
            return;
        }
        if let [first, second] = selected {
            if first.is_file() && second.is_file() {
                compare(entries, "Compare Selected", first, second);
            }
            return;
        }
        menu_item(entries, "Select for Compare", "", "", true, MenuCommand::SelectForCompare(path.to_owned()));
        if let Some(first) = self.compares.as_deref().filter(|first| *first != path && first.is_file()) {
            compare(entries, "Compare with Selected", first, path);
        }
    }

    /// The colors a file can be marked with.
    fn tag_entries(&self, path: &Path) -> Entries {
        let marked = self.workspace.tags_of(path);
        let mut entries = Entries::new();
        for tag in FinderTags::ALL {
            let item = entries.add(tag.display_name(), MenuCommand::ToggleTag(path.to_owned(), tag));
            item.dot = Some([0, 1, 2].map(|part| (tag.color()[part] * 255.0).round() as u8));
            item.checked = marked.contains(tag);
        }
        entries.add_separator();
        menu_item(&mut entries, "Clear Tags", "", "close", !marked.is_empty(), MenuCommand::ClearTags(path.to_owned()));
        entries
    }

    /// What can be done with a row, and with those that are selected together with it.
    pub(super) fn row_entries(&self, row: &TreeRow) -> Entries {
        let selected = self.workspace.selected_paths();
        let target_paths = if self.workspace.selected().contains(&row.key) && !selected.is_empty() {
            selected
        } else {
            row.path.clone().into_iter().collect()
        };

        let mut entries = Entries::new();
        if let Some(path) = row.path.clone() {
            let folder = if row.kind.is_folder() && path.is_dir() {
                path.clone()
            } else {
                path.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| path.clone())
            };
            let movable = !row.is_root && !target_paths.is_empty();

            if row.kind.is_file() || row.kind == NodeKind::ProjectReference {
                menu_item(
                    &mut entries,
                    "Open",
                    "Enter",
                    "go-to-file",
                    true,
                    MenuCommand::Open(path.clone()),
                );
                menu_item(
                    &mut entries,
                    "Open to the Side",
                    "Ctrl+Enter",
                    "split-horizontal",
                    true,
                    MenuCommand::OpenBeside(path.clone()),
                );
            }

            menu_item(
                &mut entries,
                "New File...",
                "",
                "new-file",
                true,
                MenuCommand::NewFile(folder.clone()),
            );
            menu_item(
                &mut entries,
                "New Folder...",
                "",
                "new-folder",
                true,
                MenuCommand::NewFolder(folder.clone()),
            );
            entries.add_separator();

            menu_item(
                &mut entries,
                "Open in Terminal",
                "",
                "terminal",
                true,
                MenuCommand::Request(ExplorerFolderRequest::OpenInTerminal(folder.clone())),
            );
            menu_item(
                &mut entries,
                "Find in Folder...",
                "",
                "search",
                true,
                MenuCommand::Request(ExplorerFolderRequest::FindInFolder {
                    scope: self.workspace.scope_of(&folder),
                    folder: folder.clone(),
                }),
            );
            entries.add_separator();

            self.push_compare_entries(&mut entries, row, &path, &target_paths);
            entries.add_separator();

            menu_item(
                &mut entries,
                "Cut",
                "Ctrl+X",
                "diff-removed",
                movable,
                MenuCommand::Cut(target_paths.clone()),
            );
            menu_item(
                &mut entries,
                "Copy",
                "Ctrl+C",
                "copy",
                movable,
                MenuCommand::Copy(target_paths.clone()),
            );
            menu_item(
                &mut entries,
                "Paste",
                "Ctrl+V",
                "clippy",
                self.workspace.can_paste(),
                MenuCommand::Paste(folder),
            );
            menu_item(
                &mut entries,
                "Move To\u{2026}",
                "",
                "folder-opened",
                movable,
                MenuCommand::Request(ExplorerFolderRequest::MoveTo(target_paths.clone())),
            );
            menu_item(
                &mut entries,
                "Duplicate",
                "",
                "clone",
                !row.is_root,
                MenuCommand::Duplicate(path.clone()),
            );
            entries.add_separator();

            menu_item(
                &mut entries,
                "Rename...",
                "F2",
                "edit",
                !row.is_root,
                MenuCommand::Rename(path.clone()),
            );
            menu_item(
                &mut entries,
                if cfg!(target_os = "macos") {
                    "Reveal in Finder"
                } else {
                    "Reveal in File Explorer"
                },
                "",
                "link-external",
                true,
                MenuCommand::Request(ExplorerFolderRequest::Reveal(if target_paths.is_empty() {
                    vec![path.clone()]
                } else {
                    target_paths.clone()
                })),
            );
            menu_item(
                &mut entries,
                "Delete...",
                "Del",
                "trash",
                !row.is_root,
                MenuCommand::RequestTrash(path.clone()),
            );
            entries.add_separator();

            menu_item(
                &mut entries,
                "Copy Path",
                "",
                "link",
                true,
                MenuCommand::CopyPath(path.clone()),
            );
            menu_item(
                &mut entries,
                "Copy Relative Path",
                "",
                "file-symlink-file",
                true,
                MenuCommand::CopyRelativePath(path.clone()),
            );

            if row.is_root && row.kind == NodeKind::WorkspaceRoot {
                entries.add_separator();
                menu_item(
                    &mut entries,
                    "Remove Folder from Workspace",
                    "",
                    "remove",
                    true,
                    MenuCommand::RemoveRoot(path.clone()),
                );
                self.push_workspace_entries(&mut entries, false);
            }

            entries.add_separator();
            entries.add_menu("Tags", self.tag_entries(&path)).icon = "tag".to_owned();

            // Last, where Windows and Visual Studio have it.
            entries.add_separator();
            menu_item(
                &mut entries,
                "Properties",
                "Alt+Enter",
                "info",
                true,
                MenuCommand::Properties(path),
            );
        }

        if self.workspace.can_undo() {
            entries.add_separator();
            menu_item(
                &mut entries,
                &format!(
                    "Undo {}",
                    self.workspace
                        .undo_stack()
                        .last()
                        .map(|u| u.label())
                        .unwrap_or("Last Action")
                ),
                "Ctrl+Z",
                "discard",
                true,
                MenuCommand::Undo,
            );
        }

        entries
    }

    /// The workspace-file items (C# File menu, "workspace" group), shown on a root row and in the
    /// empty space of the tree: add a folder, open, save, save as, close.
    fn push_workspace_entries(&self, entries: &mut Entries, with_open: bool) {
        let has_folders = !self.workspace.is_empty();
        entries.add_separator();
        menu_item(
            entries,
            "Add Folder to Workspace...",
            "",
            "new-folder",
            true,
            MenuCommand::Request(ExplorerFolderRequest::AddFolderDialog),
        );
        if with_open {
            menu_item(
                entries,
                "Open Workspace...",
                "",
                "folder-library",
                true,
                MenuCommand::Request(ExplorerFolderRequest::OpenWorkspaceDialog),
            );
        }
        menu_item(
            entries,
            "Save Workspace",
            "",
            "save",
            has_folders,
            MenuCommand::Request(ExplorerFolderRequest::SaveWorkspace { save_as: false }),
        );
        menu_item(
            entries,
            "Save Workspace As...",
            "",
            "save-as",
            has_folders,
            MenuCommand::Request(ExplorerFolderRequest::SaveWorkspace { save_as: true }),
        );
        menu_item(
            entries,
            "Close Workspace",
            "",
            "close",
            has_folders,
            MenuCommand::Request(ExplorerFolderRequest::CloseWorkspace),
        );
    }

    /// What the button with the plus offers.
    pub(super) fn add_entries(&self) -> Entries {
        let mut entries = Entries::new();
        let Some(folder) = self.target_folder() else { return entries };
        menu_item(&mut entries, "New File...", "", "new-file", true, MenuCommand::NewFile(folder.clone()));
        menu_item(&mut entries, "New Folder...", "", "new-folder", true, MenuCommand::NewFolder(folder));
        entries.add_separator();
        let add = MenuCommand::Request(ExplorerFolderRequest::AddFolderDialog);
        menu_item(&mut entries, "Add Folder to Workspace...", "", "root-folder", true, add);
        entries
    }

    /// What the row of the only folder would offer, as it has none.
    fn push_only_folder_entries(&self, entries: &mut Entries) {
        let [only] = self.workspace.folders() else { return };
        let reveal = if cfg!(target_os = "macos") { "Reveal in Finder" } else { "Reveal in File Explorer" };
        let find = ExplorerFolderRequest::FindInFolder { scope: self.workspace.scope_of(only), folder: only.clone() };
        entries.add_separator();
        for (label, shortcut, icon, command) in [
            ("Open in Terminal", "", "terminal", MenuCommand::Request(ExplorerFolderRequest::OpenInTerminal(only.clone()))),
            ("Find in Folder...", "", "search", MenuCommand::Request(find)),
            (reveal, "", "link-external", MenuCommand::Request(ExplorerFolderRequest::Reveal(vec![only.clone()]))),
            ("Copy Path", "", "link", MenuCommand::CopyPath(only.clone())),
            ("Properties", "Alt+Enter", "info", MenuCommand::Properties(only.clone())),
        ] {
            menu_item(entries, label, shortcut, icon, true, command);
        }
    }

    /// The menu of the whole tree, from the head and from the room below the rows.
    pub(super) fn tree_entries(&self) -> Entries {
        let mut entries = Entries::new();
        if let Some(folder) = self.target_folder() {
            menu_item(
                &mut entries,
                "New File...",
                "",
                "new-file",
                true,
                MenuCommand::NewFile(folder.clone()),
            );
            menu_item(
                &mut entries,
                "New Folder...",
                "",
                "new-folder",
                true,
                MenuCommand::NewFolder(folder.clone()),
            );
            menu_item(
                &mut entries,
                "Paste",
                "Ctrl+V",
                "clippy",
                self.workspace.can_paste(),
                MenuCommand::Paste(folder),
            );
            entries.add_separator();
            menu_item(
                &mut entries,
                "Refresh",
                "F5",
                icon_names::REFRESH,
                true,
                MenuCommand::Refresh,
            );
            menu_item(
                &mut entries,
                "Collapse All",
                "",
                "collapse-all",
                true,
                MenuCommand::CollapseAll,
            );
            let (label, icon) =
                if self.workspace.show_hidden() { ("Hide Hidden Files", "eye-closed") } else { ("Show Hidden Files", "eye") };
            menu_item(&mut entries, label, "", icon, true, MenuCommand::ShowHidden);
            if self.workspace.solution_tree().is_some() {
                let (label, icon) = match self.workspace.view_mode() {
                    ExplorerViewMode::Solution => ("Show Folders", "files"),
                    ExplorerViewMode::Folders => ("Show Solution", "project"),
                };
                menu_item(&mut entries, label, "", icon, true, MenuCommand::ToggleView);
            }
            self.push_only_folder_entries(&mut entries);
        } else {
            menu_item(
                &mut entries,
                "Open Folder...",
                "",
                icon_names::FOLDER,
                true,
                MenuCommand::OpenFolderDialog,
            );
        }
        self.push_workspace_entries(&mut entries, true);

        if self.workspace.can_undo() {
            entries.add_separator();
            menu_item(
                &mut entries,
                "Undo Last Action",
                "Ctrl+Z",
                "discard",
                true,
                MenuCommand::Undo,
            );
        }

        entries
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn two_files_of_the_tree_can_be_compared() {
        let folder = std::env::temp_dir().join(format!("hex-tree-compare-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("deep")).expect("a folder");
        for name in ["a.txt", "b.txt"] {
            fs::write(folder.join(name), name).expect("a file");
        }
        let mut panel = Explorer::default();
        assert!(panel.add_folder(&folder));
        let row = |panel: &Explorer, name: &str| {
            let is_it = |row: &&TreeRow| row.path.as_deref().and_then(Path::file_name) == Some(name.as_ref());
            panel.workspace.visible_rows().iter().find(is_it).cloned().expect("a row")
        };
        let offered = |panel: &Explorer, name: &str, selected: &[PathBuf]| {
            let row = row(panel, name);
            let path = row.path.clone().expect("a path");
            let mut entries = Entries::new();
            panel.push_compare_entries(&mut entries, &row, &path, selected);
            entries.labels().into_iter().map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(offered(&panel, "a.txt", &[]), ["Select for Compare"]);
        assert!(offered(&panel, "deep", &[]).is_empty());
        let (first, second) = (folder.join("a.txt"), folder.join("b.txt"));
        assert_eq!(offered(&panel, "a.txt", &[first.clone(), second.clone()]), ["Compare Selected"]);
        assert!(offered(&panel, "a.txt", &[first.clone(), folder.join("deep")]).is_empty());
        panel.compares = row(&panel, "a.txt").path;
        assert_eq!(offered(&panel, "a.txt", &[]), ["Select for Compare"]);
        assert_eq!(offered(&panel, "b.txt", &[]), ["Select for Compare", "Compare with Selected"]);
        // A file that is gone isn't offered.
        fs::remove_file(&first).expect("a file");
        assert_eq!(offered(&panel, "b.txt", &[]), ["Select for Compare"]);
        let _ = fs::remove_dir_all(&folder);
    }
}
