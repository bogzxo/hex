//! A file that an agent or another program writes while it has unsaved text of the person in a tab. Where both changed other lines the
//! tab gets both, and the person's part stays unsaved. Where they changed the same lines the person is asked.

use std::path::Path;

use horizon_tooling::{LspPosition, LspRange, TextEdit};

use super::HexApp;
use crate::agentic::undo::{Before, Held, undo_text};
use crate::editor::TabId;
use crate::vcs::line_diff;

/// What has to be written into `mine` so that it has the change from `base` to `theirs` as well. `None` where both changed the same
/// lines.
fn edits(base: &str, theirs: &str, mine: &str) -> Option<Vec<TextEdit>> {
    // Taking the way from theirs back to the base out of mine is the same as putting their change in.
    let both = undo_text(&Before::Held(Held::from(theirs)), Some(&Held::from(base)), Some(&Held::from(mine)), None).ok()??;
    let both = both.text()?;
    let [old, new] = [mine, both].map(|text| text.split_inclusive('\n').collect::<Vec<_>>());
    let number = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
    let place = |line: usize| match old.last() {
        // The last line has no end that the next one could begin behind.
        Some(last) if line == old.len() && !last.ends_with('\n') => LspPosition::new(number(line - 1), number(last.len())),
        _ => LspPosition::new(number(line), 0),
    };
    let edit = |hunk: line_diff::GitHunk| TextEdit {
        range: LspRange::new(place(hunk.old_start), place(hunk.old_start + hunk.old_count)),
        new_text: new[hunk.new_start..hunk.new_start + hunk.new_count].concat(),
    };
    Some(line_diff::diff(&old, &new).into_iter().map(edit).collect())
}

impl HexApp {
    /// Puts what somebody else wrote into the unsaved text of a tab. `false` where both changed the same lines, and then nothing has
    /// happened.
    pub(super) fn documents_join(&mut self, id: TabId) -> bool {
        let Some(tab) = self.editor.tab_by_id(id).map(|(_, tab)| tab) else { return false };
        let Some((base, theirs)) = tab.both_sides().map(|(base, theirs)| (base.to_owned(), theirs.to_owned())) else { return false };
        let (name, path) = (tab.name().to_owned(), tab.path().map(Path::to_path_buf));
        let Some(edits) = edits(&base, &theirs, &self.with_editor_text(id)) else { return false };
        let is_done = self.with_editor(|editor| editor.tab_by_id_mut(id).is_some_and(|tab| tab.join_external_change(&edits)));
        self.mount_active_editor();
        if !is_done {
            return false;
        }
        if let Some(path) = path {
            let text = self.with_editor_text(id);
            let now = self.now_ms();
            self.tools.on_document_edited(&path, text.split('\n').map(ToOwned::to_owned).collect(), now);
            self.engine_follow_script(&path, &text);
            let who = self.agentic_who_changes(&path).unwrap_or_else(|| "Another program".to_owned());
            self.set_status(format!("{who} changed other lines of {name}. Both changes are merged in the tab and not saved yet."), false);
        }
        true
    }

    fn with_editor_text(&mut self, id: TabId) -> String {
        let text = self.with_editor(|editor| editor.tab_by_id(id).map(|(_, tab)| tab.document().text().to_string())).unwrap_or_default();
        self.mount_active_editor();
        text
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use horizon_text::{TextDocument, TextPosition};
    use horizon_tooling::PositionEncodingKind;
    use horizon_ui::editor_services::apply_lsp_edits;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};

    const BASE: &str = "one\ntwo\nthree\nfour\nfive\n";

    fn both(base: &str, theirs: &str, mine: &str) -> Option<String> {
        let edits = edits(base, theirs, mine)?;
        let mut document = TextDocument::from_text(mine);
        assert!(apply_lsp_edits(&mut document, &edits, PositionEncodingKind::Utf8), "{edits:?}");
        Some(document.text().to_string())
    }

    #[test]
    fn changes_in_other_lines_come_together() {
        let theirs = "zero\none\ntwo\nthree\nfour\nFIVE\n";
        assert_eq!(both(BASE, theirs, "one\ntwo\nTHREE\nfour\nfive\n").as_deref(), Some("zero\none\ntwo\nTHREE\nfour\nFIVE\n"));
        // The last line has no end, and letters that are longer than one byte stand before the change.
        assert_eq!(both("ä\nb\nc\nd", "ä\nb\nc\nd\nnew", "ö\nb\nc\nd").as_deref(), Some("ö\nb\nc\nd\nnew"));
        assert_eq!(both(BASE, "one\ntwo\nthree\n", "ONE\ntwo\nthree\nfour\nfive\n").as_deref(), Some("ONE\ntwo\nthree\n"));
        // Both had the same thought.
        assert_eq!(both(BASE, "ONE\ntwo\nthree\nfour\nfive\n", "ONE\ntwo\nthree\nfour\nFIVE\n").as_deref(), Some("ONE\ntwo\nthree\nfour\nFIVE\n"));
    }

    #[test]
    fn changes_in_the_same_lines_are_for_the_person() {
        assert_eq!(both(BASE, "one\nzwei\nthree\nfour\nfive\n", "one\nTWO\nthree\nfour\nfive\n"), None);
        assert_eq!(both(BASE, "", "one\ntwo\nthree\nfour\nfive\nsix\n"), None);
        assert_eq!(both(BASE, "one\nfive\n", "one\ntwo\nTHREE\nfour\nfive\n"), None);
    }

    /// The Explorer may see the file before the look at the open files does.
    #[test]
    fn both_changes_come_together_when_the_explorer_sees_the_file_first() {
        let (mut window, folder) = with_a_file("joined-explorer");
        // As the Explorer names it, with the separators of the system in all of it.
        let file = folder.join("project").join("lines.rs");
        fs::write(&file, BASE).expect("a file");
        app(&mut window).open_file_at(file.clone(), None, None);
        window.comes_to_rest();
        app(&mut window).with_editor(|editor| editor.active_tab_mut().expect("a tab").document_mut().move_to(TextPosition::new(2, 5), false));
        app(&mut window).mount_active_editor();
        window.types(" mine");
        fs::write(&file, "zero\none\ntwo\nthree\nfour\nFIVE\n").expect("another program");
        assert_eq!(app(&mut window).workspace_handle_disk_change(&file), (true, None));
        assert_eq!(app(&mut window).asked(), None);
        let text = app(&mut window).with_editor(|editor| editor.active_tab().map(|tab| tab.document().text().to_string()));
        assert_eq!(text.as_deref(), Some("zero\none\ntwo\nthree mine\nfour\nFIVE\n"));
        // The same line on both sides is still a question.
        app(&mut window).mount_active_editor();
        fs::write(&file, "zero\none\ntwo\nTHREE\nfour\nFIVE\n").expect("another program");
        app(&mut window).workspace_handle_disk_change(&file);
        assert!(app(&mut window).asked().is_some());
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_person_goes_on_typing_where_they_were() {
        let (mut window, folder) = with_a_file("joined");
        let file = folder.join("project/lines.rs");
        fs::write(&file, BASE).expect("a file");
        app(&mut window).open_file_at(file.clone(), None, None);
        window.comes_to_rest();
        let at = |window: &mut crate::app::typing_tests::Window, line: usize, column: usize| {
            app(window).with_editor(|editor| editor.active_tab_mut().expect("a tab").document_mut().move_to(TextPosition::new(line, column), false));
            app(window).mount_active_editor();
        };
        at(&mut window, 2, 5);
        window.types(" mine");
        fs::write(&file, "zero\none\ntwo\nthree\nfour\nFIVE\n").expect("another program");
        let text = |window: &mut crate::app::typing_tests::Window| {
            let text = app(window).with_editor(|editor| editor.active_tab().map(|tab| (tab.document().text().to_string(), tab.is_dirty())).expect("a tab"));
            app(window).mount_active_editor();
            text
        };
        // Open files are looked at after so many seconds of frames, which are 94 of them here. On a busy PC those take longer than
        // the time that is enough for them otherwise, so it has to be both.
        let (end, mut frames) = (Instant::now() + Duration::from_secs(20), 0);
        while !text(&mut window).0.starts_with("zero") {
            let hex = app(&mut window);
            assert!(frames < 300 || Instant::now() < end, "after {frames} frames, asks {}, {}", hex.asked().is_some(), hex.shell_said());
            window.frame();
            frames += 1;
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app(&mut window).asked().is_none());
        assert!(app(&mut window).shell_said().contains("Another program changed other lines of lines.rs"), "{}", app(&mut window).shell_said());
        window.types("!");
        assert_eq!(text(&mut window), ("zero\none\ntwo\nthree mine!\nfour\nFIVE\n".to_owned(), true));
        // Saving asks nothing any more, because it is known what the file holds.
        crate::app::shortcut_tests::press(&mut window, horizon_ui::commands::KeyStroke::new(horizon_input::Key::S, true, false, false));
        window.comes_to_rest();
        assert_eq!(fs::read_to_string(&file).expect("the file"), "zero\none\ntwo\nthree mine!\nfour\nFIVE\n");
        assert!(app(&mut window).asked().is_none());
        let _ = fs::remove_dir_all(&folder);
    }
}
