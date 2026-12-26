//! The tab for looking at files. A click in the file tree, on a search result or on a change in Source Control opens
//! there, and the next one takes its place, so that looking through a folder leaves one tab and not thirty. Its title is
//! in italics. It becomes an ordinary tab when somebody writes in it, double-clicks it or the file, drags or pins it, or
//! chooses Keep Editor.

use std::path::PathBuf;

use super::HexApp;
use crate::editor::{EditorTab, TabId};

impl HexApp {
    pub(super) fn preview_file(&mut self, path: PathBuf, at: Option<(usize, usize)>) {
        let (line, column) = at.unzip();
        let known = self.open_tabs();
        self.open_file_at(path, line, column);
        if self.look_at_new_tab(&known) {
            self.after_tab_change();
        }
    }

    pub(super) fn open_tabs(&self) -> Vec<TabId> {
        self.editor.tabs().iter().map(EditorTab::id).collect()
    }

    /// Makes the tab in front the one for looking at files if it isn't among the `known` ones. A file that was open
    /// before keeps the tab it has. `true` when the row of tabs is another one now.
    pub(super) fn look_at_new_tab(&mut self, known: &[TabId]) -> bool {
        let shown = self.editor.active_tab().map(EditorTab::id);
        let Some(new) = shown.filter(|id| !known.contains(id) && self.settings.borrow().preview_tabs) else {
            return false;
        };
        if let Some(earlier) = self.with_editor(|ed| ed.begin_preview(new)) {
            let index = self.editor.tab_by_id(earlier).map(|(index, _)| index);
            let closing = self.tab_identity(index);
            self.with_editor(|ed| ed.replace_preview(earlier, new));
            self.notify_tab_closed(closing);
        }
        true
    }

    /// Opens a file to work in it, so the keyboard goes there from the file tree too. After a click for looking it stays
    /// in the tree, where F2 and Delete mean the file.
    pub(super) fn open_file_to_stay(&mut self, path: PathBuf, at: Option<(usize, usize)>) {
        let (line, column) = at.unzip();
        self.open_file_at(path.clone(), line, column);
        let shown = self.editor.active_tab().filter(|tab| tab.is_of(&path)).map(EditorTab::id);
        if shown.is_some() {
            self.take_keyboard_from_panels();
        }
        self.keep_tab(shown);
    }

    /// Opens a file beside the one in use, in the other half of the editor or in a new one. The keyboard goes there.
    pub(super) fn open_file_beside(&mut self, path: PathBuf, at: Option<(usize, usize)>) {
        let is_in_use = self.editor.active_tab().is_some_and(|tab| tab.is_of(&path));
        if is_in_use && self.editor.is_twin() {
            // Both halves have it, each with a place of its own.
            self.documents_go_to_other_pane();
        } else {
            self.editor.aim_beside(&path);
        }
        self.open_file_to_stay(path, at);
        self.editor.forget_aim();
    }

    pub(super) fn keep_tab(&mut self, id: Option<TabId>) {
        if id.is_some_and(|id| self.editor.keep_tab(id)) {
            self.tabs_dirty = true;
            self.session_state.controller.mark_dirty();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use horizon::GameEngine;
    use horizon_core::Vec2;
    use horizon_ui::commands::parse_chord;

    use super::super::HexApp;
    use super::super::args::LaunchOptions;
    use super::super::shortcut_tests::{app, press, with_a_file};
    use super::super::tab_tests::names;
    use super::super::typing_tests::Window;
    use crate::bridge::AppAction;
    use crate::dock::{DockWorkbenchHost, SIDEBAR_ID};
    use crate::editor::{DiffKind, TabSummary};
    use crate::workspace::ExplorerPanel;

    /// `main.rs` is open, and `one.rs`, `two.rs` and `three.rs` are beside it in the folder.
    fn with_more_files(name: &str) -> (Window, PathBuf) {
        let (mut window, folder) = with_a_file(name);
        for file in ["one.rs", "two.rs", "three.rs"] {
            fs::write(folder.join("project").join(file), "fn a() {}\n").expect("a file");
        }
        window.frame();
        (window, folder.join("project"))
    }

    fn look_at(window: &mut Window, file: PathBuf) {
        app(window).dispatch(AppAction::PreviewFile { path: file, at: None });
        window.frame();
        window.frame();
    }

    /// The tab whose title is in italics.
    fn in_italics(window: &mut Window) -> Option<String> {
        let host = app(window).workbench_host.expect("the row of tabs");
        let row = app(window).ui.get_mut::<DockWorkbenchHost>(host).expect("the row of tabs");
        let tabs = row.center_tabs_mut().expect("the row").strip.tabs();
        let mut slanted = tabs.iter().filter(|tab| tab.slanted).map(|tab| tab.label.clone());
        let found = slanted.next();
        assert_eq!(slanted.next(), None, "only one tab is for looking");
        found
    }

    #[test]
    fn looking_through_files_leaves_one_tab_until_one_is_written_in() {
        let (mut window, project) = with_more_files("look");
        look_at(&mut window, project.join("one.rs"));
        assert_eq!(names(&mut window), ["main.rs", "one.rs"]);
        assert_eq!(in_italics(&mut window).as_deref(), Some("one.rs"));
        look_at(&mut window, project.join("two.rs"));
        assert_eq!(names(&mut window), ["main.rs", "two.rs"]);
        assert!(app(&mut window).editor.closed_history().is_empty(), "nobody closed one.rs");

        // What was written in stays, also when it is as it was again.
        window.types("x");
        window.frame();
        assert_eq!(in_italics(&mut window), None);
        app(&mut window).dispatch(AppAction::Undo);
        window.frame();
        look_at(&mut window, project.join("three.rs"));
        assert_eq!(names(&mut window), ["main.rs", "two.rs", "three.rs"]);

        // A file that is open keeps its tab, and the one for looking stays where it is.
        look_at(&mut window, project.join("main.rs"));
        assert_eq!(names(&mut window), ["main.rs", "two.rs", "three.rs"]);
        assert_eq!(in_italics(&mut window).as_deref(), Some("three.rs"));

        // The next one comes in its place, not at the end.
        app(&mut window).dispatch(AppAction::OpenFile(project.join("one.rs")));
        window.frame();
        fs::write(project.join("four.rs"), "").expect("a file");
        look_at(&mut window, project.join("four.rs"));
        assert_eq!(names(&mut window), ["main.rs", "two.rs", "four.rs", "one.rs"]);
        let _ = fs::remove_dir_all(project.parent().expect("the folder of the test"));
    }

    #[test]
    fn a_tab_for_looking_can_be_kept_and_is_known_after_a_restart() {
        let (mut window, project) = with_more_files("look-keep");
        let ways: [(&str, fn(&mut Window, &Path)); 4] = [
            ("the command", |window, _| {
                app(window).dispatch(AppAction::RunCommand("documents.keep_open".to_owned()));
            }),
            ("opening it", |window, file| app(window).dispatch(AppAction::OpenFile(file.to_owned()))),
            ("dragging it", |window, _| app(window).dispatch(AppAction::MoveTab(1, 0))),
            ("a double click on it", |window, _| {
                let at = place_of_tab(window, 1);
                window.click(at.x, at.y);
                window.click(at.x, at.y);
            }),
        ];
        for (way, keep) in ways {
            look_at(&mut window, project.join("one.rs"));
            assert_eq!(in_italics(&mut window).as_deref(), Some("one.rs"), "{way}");
            keep(&mut window, &project.join("one.rs"));
            window.frame();
            window.frame();
            assert_eq!(in_italics(&mut window), None, "{way}");
            look_at(&mut window, project.join("two.rs"));
            assert_eq!(names(&mut window).len(), 3, "{way}");
            // Back to main.rs alone.
            let hex = app(&mut window);
            hex.with_editor(|editor| {
                let is_main = |tab: &TabSummary| tab.name == "main.rs";
                while let Some(other) = editor.tab_summaries().iter().position(|tab| !is_main(tab)) {
                    editor.close_tab_force(other);
                }
            });
            hex.tabs_dirty = true;
            window.frame();
        }

        look_at(&mut window, project.join("one.rs"));
        app(&mut window).session_shutdown();
        drop(window);
        let mut again = HexApp::new(LaunchOptions::default());
        again.test_data_dir = Some(project.with_file_name("data"));
        let mut window = Window(GameEngine::new(Default::default()));
        window.0.set_scene(again);
        for _ in 0..4 {
            window.frame();
        }
        assert_eq!(in_italics(&mut window).as_deref(), Some("one.rs"));
        look_at(&mut window, project.join("two.rs"));
        assert_eq!(names(&mut window), ["main.rs", "two.rs"]);

        // Without the setting each file has its tab.
        app(&mut window).settings.borrow_mut().preview_tabs = false;
        look_at(&mut window, project.join("three.rs"));
        look_at(&mut window, project.join("one.rs"));
        assert_eq!(names(&mut window), ["main.rs", "two.rs", "three.rs", "one.rs"]);
        let _ = fs::remove_dir_all(project.parent().expect("the folder of the test"));
    }

    /// Where a tab of the row is.
    fn place_of_tab(window: &mut Window, index: usize) -> Vec2 {
        let hex = app(window);
        let font = hex.ui.font.clone();
        let host = hex.workbench_host.expect("the row of tabs");
        let host = hex.ui.get_mut::<DockWorkbenchHost>(host).expect("the row of tabs");
        let (row, _) = host.center_rects();
        let tabs = host.center_tabs_mut().expect("the row");
        let along = (0..row.width as i32).map(|x| Vec2::new(row.x + x as f32, row.center().y));
        // A bit into the tab, before its icon and its title.
        along.into_iter().find(|at| tabs.strip.tab_at(&font, row, *at) == Some(index)).expect("the tab") + Vec2::X * 8.0
    }

    #[test]
    fn looking_through_changes_leaves_one_tab_too() {
        let (mut window, project) = with_more_files("look-changes");
        let compare = |window: &mut Window, name: &str| {
            let file = project.join(name);
            let hex = app(window);
            let known = hex.open_tabs();
            hex.with_editor(|editor| {
                editor.open_diff(&file, DiffKind::Changes, format!("{name} (Working Tree)"), "", "fn a() {}\n", None);
            });
            assert!(hex.look_at_new_tab(&known), "{name}");
            hex.after_tab_change();
            window.frame();
        };
        compare(&mut window, "one.rs");
        compare(&mut window, "two.rs");
        assert_eq!(names(&mut window), ["main.rs", "two.rs (Working Tree)"]);
        assert_eq!(in_italics(&mut window).as_deref(), Some("two.rs (Working Tree)"));
        // What is written on its right side is the file's, so it stays.
        app(&mut window).documents_with_shown_diff(|diff| diff.right_editor_mut().insert_text("// ")).expect("the comparison");
        app(&mut window).tabs_dirty = true;
        window.frame();
        assert_eq!(in_italics(&mut window), None);
        compare(&mut window, "three.rs");
        // The star is right, since nothing saved what was written there.
        assert_eq!(names(&mut window), ["main.rs", "two.rs (Working Tree) *", "three.rs (Working Tree)"]);
        let _ = fs::remove_dir_all(project.parent().expect("the folder of the test"));
    }

    #[test]
    fn a_click_in_the_tree_looks_and_a_double_click_opens() {
        let (mut window, project) = with_more_files("look-tree");
        let hex = app(&mut window);
        let panel = hex.explorer_panel.expect("the tree");
        hex.with_sidebar_ui(|ui| ui.get_mut::<ExplorerPanel>(panel).map(ExplorerPanel::check_changes_now));
        window.frame();
        window.frame();
        let click = |window: &mut Window, file: &str| {
            let file = project.join(file);
            let at = app(window).with_sidebar_ui(|ui| {
                let bounds = ui.bounds(panel).expect("the tree is on show");
                ui.get::<ExplorerPanel>(panel)?.place_of(bounds, &file)
            });
            let at = at.flatten().expect("the row of the file");
            window.click(at.x, at.y);
            window.frame();
        };
        click(&mut window, "one.rs");
        click(&mut window, "two.rs");
        assert_eq!(names(&mut window), ["main.rs", "two.rs"]);
        assert_eq!(in_italics(&mut window).as_deref(), Some("two.rs"));
        assert_eq!(app(&mut window).keyboard_pane().as_deref(), Some(SIDEBAR_ID), "F2 and Delete mean the file");
        click(&mut window, "two.rs");
        assert_eq!(in_italics(&mut window), None);
        assert_eq!(app(&mut window).keyboard_pane(), None, "somebody wants to write in it");
        click(&mut window, "one.rs");
        assert_eq!(names(&mut window), ["main.rs", "two.rs", "one.rs"]);

        // With Ctrl, Enter leaves what is on show and opens the file beside it.
        app(&mut window).select_tab(0);
        app(&mut window).dispatch(AppAction::ShowSidebarView(crate::bridge::SidebarView::Explorer));
        window.frame();
        press(&mut window, parse_chord("Ctrl+Enter").expect("a shortcut").first);
        window.frame();
        let editor = &app(&mut window).editor;
        let shown = [0, 1].map(|group| editor.tab_by_id(editor.shown_in_group(group)?).map(|(_, tab)| tab.name().to_owned()));
        let in_front = editor.active_tab().map(|tab| tab.name().to_owned());
        assert!(editor.is_split() && shown[0] != shown[1], "{shown:?}");
        assert_eq!((shown[0].as_deref(), &shown[1]), (Some("main.rs"), &in_front));
        let _ = fs::remove_dir_all(project.parent().expect("the folder of the test"));
    }
}
