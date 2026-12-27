//! Comparing the text on screen with another tab, a file or the clipboard, and two files of the Explorer with each
//! other. Both open side by side in a tab, the one that was named first on the left.

use std::path::{Path, PathBuf};

use glam::vec2;
use horizon::ui::commands::Choice;
use horizon::ui::controls::Tool;
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::look::{Icon, height, space};
use horizon::ui::platform::PlatformDialogs;

use super::dawn_extras::DawnPick;
use super::{AppAction, HexApp};
use crate::editor::{DiffMode, EditorTab, SideBySideDiff, TabId, read_document_file};
use crate::preview::is_picture_path;
use crate::settings::keys_shown;
use crate::theme::{ComparisonOptions, build_comparison_options};

/// A text that is compared, and what it's called.
struct Side {
    path: PathBuf,
    name: String,
    text: String,
}

impl Side {
    fn of(tab: &EditorTab) -> Option<Self> {
        if tab.is_diff() || tab.is_placeholder() {
            return None;
        }
        let name = tab.name().to_owned();
        let path = tab.path().map_or_else(|| PathBuf::from(&name), Path::to_path_buf);
        Some(Self { path, name, text: tab.document().text() })
    }

    /// The name with its folder, for two files that are called the same.
    fn long_name(&self) -> String {
        match self.path.parent().and_then(Path::file_name) {
            Some(folder) => Path::new(folder).join(&self.name).display().to_string(),
            None => self.name.clone(),
        }
    }
}

const SIDE_BY_SIDE: &str = "diff.side_by_side";
const UNIFIED: &str = "diff.unified";
const MEANING: &str = "diff.meaning";
const OPTIONS: &str = "diff.options";

/// What stands at the end of the row of tabs while `diff` is in the window. A narrow row has only room for the arrows and the
/// menu, which then has the rest.
fn compare_tools(diff: &SideBySideDiff, is_narrow: bool, keys: &dyn Fn(&str, &str) -> String) -> Vec<Tool> {
    let step = |id: &str, usual: &str, icon, tip: &str| {
        let tool = Tool::new(id, "").with_icon(Some(icon)).with_tip(format!("{tip} ({})", keys(id, usual)));
        tool.off(diff.hunks().is_empty())
    };
    let options = Tool::new(OPTIONS, "").with_icon(Some(Icon::MORE)).with_tip("How files are compared");
    let mut tools = vec![
        step("diff.prev_change", "Shift+Alt+F5", Icon::ARROW_UP, "Previous change"),
        step("diff.next_change", "Alt+F5", Icon::ARROW_DOWN, "Next change"),
    ];
    if !is_narrow {
        tools.insert(0, Tool::words(diff.summary()));
        let has_meaning = !diff.semantic_changes().is_empty();
        let shown = (diff.showing_meaning(), diff.mode());
        tools.push(Tool::choice(SIDE_BY_SIDE, "Side by Side", shown == (false, DiffMode::SideBySide)));
        tools.push(Tool::choice(UNIFIED, "Unified", shown == (false, DiffMode::Unified)));
        if has_meaning {
            let meaning = Tool::choice(MEANING, "Values", shown.0);
            tools.push(meaning.with_tip("The values that differ, by entity and property"));
        }
    }
    tools.push(options);
    tools
}

impl HexApp {
    /// Keeps the tools at the end of the row of tabs in step with the comparison or the merge in the window.
    pub(super) fn compare_show_tools(&mut self) {
        let is_narrow = self.chrome_compare_is_narrow();
        if self.vcs_merge_visible() {
            let tools = self.vcs_merge_tools(is_narrow);
            self.chrome_show_compare_tools(tools);
            return;
        }
        let tools = {
            let keybindings = self.keybindings.borrow();
            let keys = |id: &str, usual: &str| keys_shown(keybindings.shortcut_of(id).unwrap_or(usual));
            self.documents_look_at_diff(false, |diff| compare_tools(diff, is_narrow, &keys))
        };
        self.chrome_show_compare_tools(tools.unwrap_or_default());
    }

    /// One of the tools of the comparison or the merge was pressed.
    pub(super) fn compare_use_tool(&mut self, id: &str) {
        if self.vcs_use_merge_tool(id) {
            return;
        }
        match id {
            SIDE_BY_SIDE => drop(self.documents_with_shown_diff(|diff| diff.set_mode(DiffMode::SideBySide))),
            UNIFIED => drop(self.documents_with_shown_diff(|diff| diff.set_mode(DiffMode::Unified))),
            MEANING => drop(self.documents_with_shown_diff(|diff| diff.showing_meaning() || diff.toggle_meaning())),
            OPTIONS => self.compare_open_options(),
            command => self.queue.push(AppAction::RunCommand(command.to_owned())),
        }
    }

    fn compare_open_options(&mut self) {
        let is_narrow = self.chrome_compare_is_narrow();
        let options = self.documents_look_at_diff(false, |diff| ComparisonOptions {
            look: diff.look(),
            is_narrow,
            has_file: diff.path().is_file(),
            can_save: diff.is_editable().then(|| diff.is_right_dirty()),
        });
        let Some(options) = options else { return };
        let (model, actions) = build_comparison_options(&options);
        let tools = self.chrome_compare_tools_place();
        self.shell_open_menu_at(vec2(tools.right() - height::BUTTON, tools.bottom() + space::TIGHT), model, actions);
    }

    /// Lists what the file on screen can be compared with: the other open files, and any file of the disk.
    pub(super) fn compare_active_with(&mut self) {
        let (is_text, others) = self.with_editor(|ed| {
            let of_text = |tab: &EditorTab| !tab.is_diff() && !tab.is_placeholder();
            let active = ed.active_tab().filter(|tab| of_text(tab)).map(EditorTab::id);
            let others = ed.tabs().iter().filter(|tab| of_text(tab) && Some(tab.id()) != active);
            let named = |tab: &EditorTab| (tab.id(), tab.name().to_owned(), tab.path().map(Path::to_path_buf));
            (active.is_some(), others.map(named).collect::<Vec<_>>())
        });
        self.mount_active_editor();
        if !is_text {
            self.set_status("There is no text on screen to compare.", true);
            return;
        }
        if others.is_empty() {
            self.compare_with_tab(None);
            return;
        }
        let mut rows: Vec<(Choice, DawnPick)> = Vec::new();
        for (id, name, path) in others {
            let mut choice = Choice::new("tab", name);
            choice.icon = "file".to_owned();
            choice.detail = path.map(|path| path.display().to_string()).unwrap_or_default();
            rows.push((choice, DawnPick::Compare(Some(id))));
        }
        let mut choice = Choice::new("file", "Another File...");
        choice.icon = "folder-opened".to_owned();
        rows.push((choice, DawnPick::Compare(None)));
        self.dawn_pick("Select a file to compare with", rows);
    }

    /// Compares the text on screen with the tab `other`, or with a file that is asked for.
    pub(super) fn compare_with_tab(&mut self, other: Option<TabId>) {
        let sides = self.with_editor(|ed| {
            let other = other.and_then(|id| ed.tab_by_id(id)).and_then(|(_, tab)| Side::of(tab));
            Some((ed.active_tab().and_then(Side::of)?, other))
        });
        self.mount_active_editor();
        let Some((this, other)) = sides else {
            return;
        };
        if let Some(other) = other {
            self.compare_sides(this, other);
            return;
        }
        let start = this.path.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
        let picked = PlatformDialogs::open_file(&FileDialogRequest::open("Compare With", start));
        if let Some(other) = picked.and_then(|path| self.compare_side_of(&PathBuf::from(path))) {
            self.compare_sides(this, other);
        }
    }

    /// Compares two files, with what was typed into them if they are open.
    pub(super) fn compare_files(&mut self, first: &Path, second: &Path) {
        if is_picture_path(first) && is_picture_path(second) {
            self.previews_compare_files(first, second);
            return;
        }
        let Some(first) = self.compare_side_of(first) else {
            return;
        };
        if let Some(second) = self.compare_side_of(second) {
            self.compare_sides(first, second);
        }
    }

    /// Compares `text`, the clipboard's, with the text on screen.
    pub(super) fn compare_with_clipboard(&mut self, text: &str) {
        let this = self.with_editor(|ed| ed.active_tab().and_then(Side::of));
        self.mount_active_editor();
        let Some(this) = this else {
            self.set_status("There is no text on screen to compare.", true);
            return;
        };
        let text = text.replace("\r\n", "\n");
        self.compare_sides(Side { path: this.path.clone(), name: "Clipboard".to_owned(), text }, this);
    }

    /// The text of a file as it is in its tab, or on the disk. Says why when it has none.
    fn compare_side_of(&mut self, path: &Path) -> Option<Side> {
        let open = self.with_editor(|ed| {
            let tabs = ed.tabs().iter().filter(|tab| tab.path() == Some(path));
            tabs.filter_map(Side::of).next()
        });
        self.mount_active_editor();
        if open.is_some() {
            return open;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match read_document_file(path) {
            Ok(file) if file.contains_nul => {
                self.set_status(format!("{name} isn't a text, so it can't be compared."), true);
                None
            }
            Ok(file) => Some(Side { path: path.to_owned(), name, text: file.text.to_string() }),
            Err(err) => {
                self.set_status(format!("{name} can't be compared: {err}"), true);
                None
            }
        }
    }

    fn compare_sides(&mut self, first: Side, second: Side) {
        let names = if first.name == second.name {
            (first.long_name(), second.long_name())
        } else {
            (first.name, second.name)
        };
        if first.text == second.text {
            self.set_status(format!("{} and {} are the same.", names.0, names.1), false);
            return;
        }
        let title = format!("{} ↔ {}", names.0, names.1);
        self.compare_show(&second.path, title, &first.text, &second.text);
    }

    /// Opens two texts side by side, colored as `path` is.
    pub(super) fn compare_show(&mut self, path: &Path, title: String, before: &str, after: &str) {
        self.with_editor(|ed| ed.open_side_by_side_diff(path, title, before, after));
        self.mount_active_editor();
        self.sync_editor_visibility();
        self.focus_editor_slot();
        self.tabs_dirty = true;
        self.layout_dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::AppAction;
    use crate::workspace::ExplorerFolderRequest;

    fn run(window: &mut Window, command: &str) {
        app(window).dispatch(AppAction::RunCommand(command.to_owned()));
        window.frame();
        window.frame();
    }

    /// The name of the tab in front and the two texts it compares.
    fn shown(window: &mut Window) -> (String, String, String) {
        let app = app(window);
        let name = app.with_editor(|ed| ed.active_tab().map(|tab| tab.name().to_owned()));
        app.mount_active_editor();
        let texts = app.documents_with_shown_diff(|diff| {
            (diff.left_editor().document().text(), diff.right_editor().document().text())
        });
        let (left, right) = texts.expect("a comparison");
        (name.expect("a tab"), left, right)
    }

    #[test]
    fn two_files_and_the_clipboard_are_compared() {
        let (mut window, folder) = with_a_file("comparing");
        let project = folder.join("project");
        fs::create_dir_all(project.join("old")).expect("a folder");
        let write = |name: &str, text: &str| {
            fs::write(project.join(name), text).expect("a file");
            project.join(name)
        };
        let (new, old) = (write("a.txt", "one\ntwo\n"), write("old/a.txt", "one\n"));

        // Two of the tree. They are called the same, so their folders are named.
        let request = ExplorerFolderRequest::Compare { first: old.clone(), second: new.clone() };
        app(&mut window).workspace_handle_folder_request(request);
        window.frame();
        let long = |folder: &str| Path::new(folder).join("a.txt").display().to_string();
        let title = format!("{} ↔ {}", long("old"), long("project"));
        assert_eq!(shown(&mut window), (title, "one\n".to_owned(), "one\ntwo\n".to_owned()));

        // What was typed counts, not what is on the disk.
        app(&mut window).open_file_at(new.clone(), None, None);
        window.frame();
        app(&mut window).with_mounted_editor(|code| code.insert_text("zero\n"));
        window.frame();
        run(&mut window, "diff.compare_with");
        let rows = app(&mut window).dawn_picker_rows();
        assert_eq!(rows, ["main.rs", "Another File..."]);
        app(&mut window).dawn_close_picker(true);
        let other = app(&mut window).with_editor(|ed| ed.tabs()[0].id());
        app(&mut window).mount_active_editor();
        app(&mut window).compare_with_tab(Some(other));
        window.frame();
        let (title, left, right) = shown(&mut window);
        assert_eq!((&*title, &*left), ("a.txt ↔ main.rs", "zero\none\ntwo\n"));
        assert!(right.starts_with("fn main"), "{right}");

        // The clipboard comes back from the desktop a frame later.
        app(&mut window).open_file_at(new, None, None);
        window.frame();
        run(&mut window, "diff.compare_clipboard");
        app(&mut window).shell_clipboard_text("zero\r\none\r\n");
        window.frame();
        let (title, left, right) = shown(&mut window);
        assert_eq!((&*title, &*left, &*right), ("Clipboard ↔ a.txt", "zero\none\n", "zero\none\ntwo\n"));

        // Pasting is still pasting afterwards.
        app(&mut window).open_file_at(old, None, None);
        window.frame();
        app(&mut window).shell_clipboard_text("two\n");
        window.frame();
        assert_eq!(window.text(), "two\none\n");
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
