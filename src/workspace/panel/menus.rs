//! The menus of the Explorer: of a row, of the whole tree, and of the button with the plus.

use std::path::{Path, PathBuf};

use horizon_ui::menus::MenuEntries;

use super::{Explorer, ExplorerFolderRequest};
use crate::menus::row::{Row, does, entries_of, line, opens};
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

/// The Explorer says its keys itself, since they only mean this while it has the keyboard.
fn entries(rows: Vec<Row<MenuCommand>>) -> Entries {
    entries_of(rows, &|_| None)
}

fn asks(label: &str, request: ExplorerFolderRequest) -> Row<MenuCommand> {
    does(label, MenuCommand::Request(request))
}

/// Where else a file or a folder can be looked at. `folder` is the one that a terminal starts in.
fn show_in(paths: Vec<PathBuf>, folder: PathBuf) -> Row<MenuCommand> {
    let system = if cfg!(target_os = "macos") { "Finder" } else { "File Explorer" };
    opens(
        "Show In",
        vec![
            asks(system, ExplorerFolderRequest::Reveal(paths)),
            asks("Terminal", ExplorerFolderRequest::OpenInTerminal(folder)),
        ],
    )
}

fn copy_path(path: &Path) -> Row<MenuCommand> {
    opens(
        "Copy Path",
        vec![
            does("Absolute Path", MenuCommand::CopyPath(path.to_owned())),
            does("Relative Path", MenuCommand::CopyRelativePath(path.to_owned())),
        ],
    )
}

impl Explorer {
    /// What compares the file of a row, or the two files that are selected.
    fn compare_row(&self, row: &TreeRow, path: &Path, selected: &[PathBuf]) -> Option<Row<MenuCommand>> {
        let compare = |label: String, first: &Path, second: &Path| {
            asks(&label, ExplorerFolderRequest::Compare { first: first.to_owned(), second: second.to_owned() })
        };
        if !row.kind.is_file() || selected.len() > 2 {
            return None;
        }
        if let [first, second] = selected {
            let are_files = first.is_file() && second.is_file();
            return are_files.then(|| compare("Compare Selected".to_owned(), first, second));
        }
        let kept = self.compares.as_deref().filter(|first| *first != path && first.is_file());
        let with = kept.map(|first| {
            let name = first.file_name().unwrap_or_default().to_string_lossy();
            compare(format!("With {name}"), first, path)
        });
        let keep = does("Select for Compare", MenuCommand::SelectForCompare(path.to_owned()));
        Some(opens("Compare", with.into_iter().chain([keep]).collect()))
    }

    /// The colors a file can be marked with.
    fn tags_row(&self, path: &Path) -> Row<MenuCommand> {
        let marked = self.workspace.tags_of(path);
        let tag = |tag: FinderTags| {
            let color = tag.color();
            does(tag.display_name(), MenuCommand::ToggleTag(path.to_owned(), tag))
                .dot([0, 1, 2].map(|part| (color[part] * 255.0).round() as u8))
                .checked(marked.contains(tag))
        };
        let clear = does("Clear Tags", MenuCommand::ClearTags(path.to_owned())).off_unless(!marked.is_empty(), "no tags");
        opens("Tags", FinderTags::ALL.into_iter().map(tag).chain([line(), clear]).collect())
    }

    fn undo_row(&self) -> Row<MenuCommand> {
        let last = self.workspace.undo_stack().last().map_or("Last Action", |undo| undo.label());
        does(format!("Undo {last}"), MenuCommand::Undo).keys("Ctrl+Z").only_if(self.workspace.can_undo())
    }

    fn paste_row(&self, folder: PathBuf) -> Row<MenuCommand> {
        does("Paste", MenuCommand::Paste(folder)).keys("Ctrl+V").off_unless(self.workspace.can_paste(), "nothing copied or cut")
    }

    fn find_row(&self, folder: PathBuf) -> Row<MenuCommand> {
        asks("Find in Folder...", ExplorerFolderRequest::FindInFolder { scope: self.workspace.scope_of(&folder), folder })
    }

    /// What can be done with a row, and with those that are selected together with it.
    pub(super) fn row_entries(&self, row: &TreeRow) -> Entries {
        let Some(path) = row.path.clone() else { return entries(vec![self.undo_row()]) };
        let selected = self.workspace.selected_paths();
        let is_one_of_them = self.workspace.selected().contains(&row.key) && !selected.is_empty();
        let targets = if is_one_of_them { selected } else { vec![path.clone()] };
        let is_folder = row.kind.is_folder() && path.is_dir();
        let folder = if is_folder { path.clone() } else { path.parent().unwrap_or(&path).to_owned() };
        let opens_here = row.kind.is_file() || row.kind == NodeKind::ProjectReference;
        // A folder that is open can be closed from here, and is moved or deleted from outside.
        let movable = |entry: Row<MenuCommand>| entry.only_if(!row.is_root);
        let is_of_workspace = row.is_root && row.kind == NodeKind::WorkspaceRoot;

        let mut rows = vec![
            does("Open", MenuCommand::Open(path.clone())).keys("Enter").only_if(opens_here),
            does("Open to the Side", MenuCommand::OpenBeside(path.clone())).keys("Ctrl+Enter").only_if(opens_here),
            line(),
            does("New File...", MenuCommand::NewFile(folder.clone())),
            does("New Folder...", MenuCommand::NewFolder(folder.clone())),
            line(),
            movable(does("Cut", MenuCommand::Cut(targets.clone())).keys("Ctrl+X")),
            movable(does("Copy", MenuCommand::Copy(targets.clone())).keys("Ctrl+C")),
            self.paste_row(folder.clone()),
            movable(asks("Move To...", ExplorerFolderRequest::MoveTo(targets.clone()))),
            movable(does("Duplicate", MenuCommand::Duplicate(path.clone()))),
            movable(does("Rename...", MenuCommand::Rename(path.clone())).keys("F2")),
            movable(does("Delete...", MenuCommand::RequestTrash(path.clone())).keys("Del").risky()),
            line(),
            self.undo_row(),
            line(),
        ];
        rows.extend(self.compare_row(row, &path, &targets));
        rows.extend([
            self.find_row(folder.clone()),
            copy_path(&path),
            show_in(targets, folder),
            self.tags_row(&path),
            line(),
            does("Remove Folder from Workspace", MenuCommand::RemoveRoot(path.clone())).only_if(is_of_workspace),
            self.workspace_row().only_if(is_of_workspace),
            line(),
            // Last, where Windows and Visual Studio have it.
            does("Properties", MenuCommand::Properties(path)).keys("Alt+Enter"),
        ]);
        entries(rows)
    }

    /// What can be done with the folders that are open together.
    fn workspace_row(&self) -> Row<MenuCommand> {
        let with_folders = |row: Row<MenuCommand>| row.off_unless(!self.workspace.is_empty(), "no folder is open");
        opens(
            "Workspace",
            vec![
                asks("Add Folder...", ExplorerFolderRequest::AddFolderDialog),
                asks("Open...", ExplorerFolderRequest::OpenWorkspaceDialog),
                line(),
                with_folders(asks("Save", ExplorerFolderRequest::SaveWorkspace { save_as: false })),
                with_folders(asks("Save As...", ExplorerFolderRequest::SaveWorkspace { save_as: true })),
                with_folders(asks("Close", ExplorerFolderRequest::CloseWorkspace)),
            ],
        )
    }

    /// What the button with the plus offers.
    pub(super) fn add_entries(&self) -> Entries {
        let Some(folder) = self.target_folder() else { return Entries::new() };
        entries(vec![
            does("New File...", MenuCommand::NewFile(folder.clone())),
            does("New Folder...", MenuCommand::NewFolder(folder)),
            line(),
            asks("Add Folder to Workspace...", ExplorerFolderRequest::AddFolderDialog),
        ])
    }

    /// The menu of the whole tree, from the head and from the room below the rows.
    pub(super) fn tree_entries(&self) -> Entries {
        let Some(folder) = self.target_folder() else {
            return entries(vec![does("Open Folder...", MenuCommand::OpenFolderDialog), line(), self.workspace_row(), line(), self.undo_row()]);
        };
        let is_solution = self.workspace.view_mode() == ExplorerViewMode::Solution;
        let mut rows = vec![
            does("New File...", MenuCommand::NewFile(folder.clone())),
            does("New Folder...", MenuCommand::NewFolder(folder.clone())),
            self.paste_row(folder),
            line(),
            self.undo_row(),
            line(),
            does("Refresh", MenuCommand::Refresh).keys("F5"),
            does("Collapse All", MenuCommand::CollapseAll),
            does("Show Hidden Files", MenuCommand::ShowHidden).checked(self.workspace.show_hidden()),
            does("Solution View", MenuCommand::ToggleView).checked(is_solution).only_if(self.workspace.solution_tree().is_some()),
            line(),
        ];
        // What the row of the only folder would offer, as it has none.
        if let [only] = self.workspace.folders() {
            rows.extend([self.find_row(only.clone()), copy_path(only), show_in(vec![only.clone()], only.clone())]);
        }
        rows.extend([line(), self.workspace_row(), line()]);
        if let [only] = self.workspace.folders() {
            rows.push(does("Properties", MenuCommand::Properties(only.clone())).keys("Alt+Enter"));
        }
        entries(rows)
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
            let (menu, _) = entries(panel.compare_row(&row, &path, selected).into_iter().collect()).into_parts();
            let inside = menu.items.iter().flat_map(|item| item.submenu.iter().flat_map(|menu| &menu.items));
            menu.items.iter().chain(inside).map(|item| item.label.clone()).collect::<Vec<_>>()
        };
        assert_eq!(offered(&panel, "a.txt", &[]), ["Compare", "Select for Compare"]);
        assert!(offered(&panel, "deep", &[]).is_empty());
        let (first, second) = (folder.join("a.txt"), folder.join("b.txt"));
        assert_eq!(offered(&panel, "a.txt", &[first.clone(), second.clone()]), ["Compare Selected"]);
        assert!(offered(&panel, "a.txt", &[first.clone(), folder.join("deep")]).is_empty());
        panel.compares = row(&panel, "a.txt").path;
        assert_eq!(offered(&panel, "a.txt", &[]), ["Compare", "Select for Compare"]);
        assert_eq!(offered(&panel, "b.txt", &[]), ["Compare", "With a.txt", "Select for Compare"]);
        // A file that is gone isn't offered.
        fs::remove_file(&first).expect("a file");
        assert_eq!(offered(&panel, "b.txt", &[]), ["Compare", "Select for Compare"]);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn no_menu_of_the_tree_is_longer_than_eighteen_rows() {
        let folder = std::env::temp_dir().join(format!("hex-tree-menus-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("deep")).expect("a folder");
        fs::write(folder.join("a.txt"), "a").expect("a file");
        let mut panel = Explorer::default();
        assert!(panel.add_folder(&folder));
        let rows = panel.workspace.visible_rows().to_vec();
        let menus = rows.iter().map(|row| panel.row_entries(row)).chain([panel.tree_entries(), panel.add_entries()]);
        for menu in menus {
            let (menu, _) = menu.into_parts();
            let names: Vec<_> = menu.items.iter().filter(|item| !item.is_separator).map(|item| item.label.as_str()).collect();
            assert!(!names.is_empty() && names.len() <= 18, "{names:?}");
            assert!(menu.items.iter().all(|item| item.icon.is_empty()), "{names:?}");
            // Deleting is the only thing that is red, and it has other rows on both sides of its line.
            let risky: Vec<_> = menu.items.iter().filter(|item| item.is_destructive).map(|item| item.label.as_str()).collect();
            assert!(risky.is_empty() || risky == ["Delete..."], "{risky:?}");
        }
        let _ = fs::remove_dir_all(&folder);
    }
}
