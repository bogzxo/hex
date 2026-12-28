//! Formatting by the language server: the whole file, what is selected, and what was typed just now.

use std::path::Path;

use horizon_text::{TextDocument, TextPosition};
use horizon_tooling::LspRange;

use super::HexApp;
use super::tools::sessions::character_of;

/// How a text is indented, as a server that formats it asks: the columns of one step, and whether they are spaces.
/// It's what the file does, the settings only say how wide a tab is.
pub(super) fn steps_of(document: &TextDocument, tab_size: u32) -> (u32, bool) {
    let step = document.indent();
    if step.is_empty() || step.starts_with('\t') { (tab_size, false) } else { (step.len() as u32, true) }
}

impl HexApp {
    fn format_steps(&mut self) -> (u32, bool) {
        let tab_size = self.settings.borrow().tab_size.max(1) as u32;
        let steps = self.with_editor(|ed| ed.active_tab().map(|tab| steps_of(tab.document(), tab_size)));
        self.mount_active_editor();
        steps.unwrap_or((tab_size, true))
    }

    pub(super) fn tools_format_active(&mut self) {
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        let (tab_size, spaces) = self.format_steps();
        let id = self.tools.request_format(&mark.path, tab_size, spaces);
        match id {
            Some(_) => self.tools_keep_mark(id, mark),
            None => self.tools_notify_no_server(&mark.path, "Format Document"),
        }
    }

    /// Formats what is selected, or the line of the caret.
    pub(super) fn tools_format_selection(&mut self) {
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        let encoding = self.tools.lsp.position_encoding_of(&mark.path);
        let range = self.with_editor(|ed| {
            let document = ed.active_tab()?.document();
            let of = |at: TextPosition| character_of(document.line_at(at.line), at, encoding);
            let line = mark.at.line;
            let (start, end) = if document.has_selection() {
                (document.selection_start(), document.selection_end())
            } else {
                (TextPosition::new(line, 0), TextPosition::new(line, document.line_at(line).len()))
            };
            Some(LspRange::new(of(start), of(end)))
        });
        let (tab_size, spaces) = self.format_steps();
        let id = range.and_then(|range| self.tools.request_format_range(&mark.path, range, tab_size, spaces));
        match id {
            Some(_) => self.tools_keep_mark(id, mark),
            None => self.tools_notify_no_server(&mark.path, "Format Selection"),
        }
    }

    /// Asks for what the server puts right after `typed`, if it does that and the settings want it.
    pub(super) fn format_as_typed(&mut self, path: &Path, typed: char) {
        if !self.settings.borrow().format_on_type || !self.tools.lsp.triggers_formatting(path, typed) {
            return;
        }
        // An answer is about one place only.
        let one_caret = self.with_mounted_editor(|code| code.document().caret_count() == 1);
        if one_caret != Some(true) {
            return;
        }
        let Some(mark) = self.tools_request_origin(None) else {
            return;
        };
        self.mount_active_editor();
        let (tab_size, spaces) = self.format_steps();
        let at = mark.lsp;
        let id = self.tools.lsp.format_on_type(&mark.path, at.line, at.character, typed, tab_size, spaces);
        self.tools_keep_mark(id, mark);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use horizon_input::Key;
    use horizon_tooling::{Answer, LspPosition, TextEdit};
    use horizon_ui::commands::KeyStroke;

    use super::*;
    use crate::app::shortcut_tests::{app, press, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::tools::lsp::{LspCompleted, LspRequestKind, RequestId};

    #[test]
    fn a_file_is_formatted_with_the_steps_it_has() {
        let mut document = TextDocument::from_text("a\n");
        for (step, asked) in [("  ", (2, true)), ("    ", (4, true)), ("\t", (8, false))] {
            document.set_indent(step);
            assert_eq!(steps_of(&document, 8), asked, "{step:?}");
        }
    }

    /// The answer of a server to something asked when the text was as it is now, or before `typed` was written.
    fn answer(window: &mut Window, kind: LspRequestKind, insert: (u32, u32, &str), typed: &str) {
        let app = app(window);
        let mark = app.tools_request_origin(None).expect("a place in a file");
        app.mount_active_editor();
        let path = mark.path.clone();
        let id = RequestId::next();
        app.tools_keep_mark(Some(id), mark);
        if !typed.is_empty() {
            app.with_mounted_editor(|code| code.insert_text(typed));
        }
        let at = LspPosition::new(insert.0, insert.1);
        let edits = vec![TextEdit { range: LspRange::new(at, at), new_text: insert.2.to_owned() }];
        let answer = Answer::Edits(Some(edits));
        app.tools_handle_lsp_response(LspCompleted { id, server_key: String::new(), path: Some(path), kind, answer });
        window.frame();
    }

    #[test]
    fn what_a_server_puts_right_while_typing_leaves_the_caret_and_is_dropped_when_late() {
        let (mut window, folder) = with_a_file("format-typed");
        let file = folder.join("project").join("typed.txt");
        fs::write(&file, "let a 1\nnext\n").expect("a file");
        app(&mut window).open_file_at(file, None, None);
        window.frame();
        window.frame();
        let place = |window: &mut Window| app(window).with_mounted_editor(|code| code.document().caret());
        app(&mut window).with_mounted_editor(|code| {
            code.document_mut().move_to(TextPosition::new(0, 6), false);
            code.insert_text("= ");
        });
        let said = app(&mut window).status.message.clone();
        answer(&mut window, LspRequestKind::FormatOnType, (0, 9, ";"), "");
        assert_eq!(window.text(), "let a = 1;\nnext\n");
        assert_eq!(place(&mut window), Some(TextPosition::new(0, 8)));
        // It happens with every line, so nothing is said about it.
        assert_eq!(app(&mut window).status.message, said);
        // More was typed before the answer came.
        answer(&mut window, LspRequestKind::FormatOnType, (0, 0, "late"), "2");
        assert_eq!(window.text(), "let a = 21;\nnext\n");
        assert_eq!(app(&mut window).status.message, said);
        // One step back takes back only what the server did.
        press(&mut window, KeyStroke::new(Key::Z, true, false, false));
        press(&mut window, KeyStroke::new(Key::Z, true, false, false));
        assert_eq!(window.text(), "let a = 1\nnext\n");
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_file_without_a_server_says_so() {
        let (mut window, folder) = with_a_file("format-selection");
        let file = folder.join("project").join("notes.txt");
        fs::write(&file, "one\n").expect("a file");
        app(&mut window).open_file_at(file, None, None);
        window.frame();
        app(&mut window).dispatch(crate::bridge::AppAction::RunCommand("lsp.format_selection".to_owned()));
        window.frame();
        let said = app(&mut window).status.message.clone();
        assert!(said.starts_with("Format Selection requires a language server"), "{said}");
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
