//! Diagnostics coordination hooks between `tools` and Horizon `CodeEditor`.

use std::path::Path;

use horizon_text::TextDocument;
use horizon_tooling::{Diagnostic, DiagnosticSeverity, LspPosition, LspRange};
use horizon_ui::editor::CodeEditor;

use crate::bridge::{DiagnosticItem, Severity};
use crate::editor::file_io::paths_equal;

/// Filters `items` to diagnostics targeting `path`.
pub fn diagnostics_for_path(items: &[DiagnosticItem], path: &Path) -> Vec<DiagnosticItem> {
    items
        .iter()
        .filter(|d| paths_equal(&d.path, path))
        .cloned()
        .collect()
}

/// Counts `(errors, warnings)` across a slice of bridge diagnostics.
pub fn count_diagnostics(items: &[DiagnosticItem]) -> (usize, usize) {
    crate::tools::output::count_diagnostics(items)
}

/// Converts a shared [`DiagnosticItem`] into an LSP [`Diagnostic`] for `CodeEditor`.
pub fn to_lsp_diagnostic(item: &DiagnosticItem) -> Diagnostic {
    let line = u32::try_from(item.line).unwrap_or(u32::MAX);
    let col = u32::try_from(item.column).unwrap_or(u32::MAX);
    let length = u32::try_from(item.length).unwrap_or(0);
    let code = item.code();
    Diagnostic {
        range: LspRange::new(
            LspPosition::new(line, col),
            LspPosition::new(line, col.saturating_add(length)),
        ),
        // Only an error tints its line and marks the gutter red; information is a blue squiggle
        // and a hint is dotted.
        severity: Some(match item.severity {
            Severity::Error => DiagnosticSeverity::Error,
            Severity::Warning => DiagnosticSeverity::Warning,
            Severity::Info => DiagnosticSeverity::Information,
            Severity::Hint => DiagnosticSeverity::Hint,
        }),
        code: (!code.is_empty()).then(|| code.into()),
        source: Some("hex".to_owned()),
        message: item.message.clone(),
        related_information: Vec::new(),
    }
}

/// A range that says only where it starts goes to the end of the word there, and none goes past its line.
fn under_words(mut said: Diagnostic, doc: &TextDocument) -> Diagnostic {
    let (start, end) = (said.range.start, &mut said.range.end);
    let Some(line) = doc.lines().get(start.line as usize) else {
        return said;
    };
    let after = || {
        line.chars().scan(0, |at, ch| {
            let here = *at;
            *at += ch.len_utf16() as u32;
            Some((here, ch))
        })
    };
    if end.character <= start.character {
        let word = after().skip_while(|(at, _)| *at < start.character);
        let word = word.take_while(|(_, ch)| ch.is_alphanumeric() || *ch == '_');
        end.character = start.character + word.map(|(_, ch)| ch.len_utf16() as u32).sum::<u32>();
    }
    let whole = line.trim_end().encode_utf16().count() as u32;
    end.character = end.character.min(whole).max(start.character);
    said
}

/// Applies matching [`DiagnosticItem`] entries to a tab's `CodeEditor` overlay.
pub fn apply_bridge_diagnostics(
    editor: &mut CodeEditor,
    path: Option<&Path>,
    items: &[DiagnosticItem],
) -> Vec<DiagnosticItem> {
    let Some(path) = path else {
        editor.services_mut().clear_diagnostics();
        return Vec::new();
    };
    let matching = diagnostics_for_path(items, path);
    if matching.is_empty() {
        editor.services_mut().clear_diagnostics();
        return matching;
    }
    let doc = editor.document().clone();
    let lsp: Vec<Diagnostic> = matching
        .iter()
        .map(|item| under_words(to_lsp_diagnostic(item), &doc))
        .collect();
    editor.services_mut().set_diagnostics_from_lsp(&doc, &lsp);
    matching
}

/// Applies raw LSP diagnostics directly to a tab's `CodeEditor`.
pub fn apply_lsp_diagnostics(editor: &mut CodeEditor, diagnostics: &[Diagnostic]) {
    if diagnostics.is_empty() {
        editor.services_mut().clear_diagnostics();
        return;
    }
    let doc = editor.document().clone();
    editor
        .services_mut()
        .set_diagnostics_from_lsp(&doc, diagnostics);
}

/// Clears all diagnostic underlines from a `CodeEditor`.
pub fn clear_diagnostics(editor: &mut CodeEditor) {
    editor.services_mut().clear_diagnostics();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // The two spellings of one path are Windows' own, and elsewhere they are two files.
    #[cfg(windows)]
    #[test]
    fn apply_bridge_diagnostics_matches_windows_extended_and_slash_paths() {
        let mut editor = CodeEditor::new("");
        let text = (1..=25)
            .map(|n| format!("let line_{n}: int = {n};"))
            .collect::<Vec<_>>()
            .join("\n");
        editor.set_text(&text);

        let item = DiagnosticItem {
            length: 0,
            path: PathBuf::from(r"\\?\D:\foo\bar.hor"),
            line: 17,
            column: 22,
            message: "Expected an expression".to_owned(),
            severity: Severity::Error,
            source: String::new(),
        };
        let tab_path = Path::new("d:/foo/bar.hor");
        let applied = apply_bridge_diagnostics(&mut editor, Some(tab_path), &[item]);
        assert_eq!(applied.len(), 1);
        let diags = editor.services().diagnostics();
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].range.start.line, 17);
        assert_eq!(diags[0].severity, DiagnosticSeverity::Error);
    }

    #[test]
    fn performance_information_is_never_an_error_in_the_editor() {
        let item = DiagnosticItem {
            length: 0,
            path: PathBuf::from("go.hor"),
            line: 0,
            column: 0,
            message: "boxed access (P001)".to_owned(),
            severity: Severity::Info,
            source: String::new(),
        };
        let diagnostic = to_lsp_diagnostic(&item);
        assert_eq!(diagnostic.severity, Some(DiagnosticSeverity::Information));
        assert_eq!(diagnostic.code, Some("P001".into()));
        assert_eq!(count_diagnostics(&[item]), (0, 0));
    }

    #[test]
    fn a_problem_is_underlined_as_far_as_it_goes() {
        let mut editor = CodeEditor::new("me.sprite.order = 1;");
        let mut end = |column, length| {
            let item = DiagnosticItem {
                path: PathBuf::from("a.hor"),
                line: 0,
                column,
                length,
                message: "No such member".to_owned(),
                severity: Severity::Error,
                source: String::new(),
            };
            apply_bridge_diagnostics(&mut editor, Some(Path::new("a.hor")), &[item]);
            editor.services().diagnostics()[0].range.end.column
        };
        assert_eq!(end(3, 12), 15);
        // The compiler's own output only says where it begins.
        assert_eq!(end(10, 0), 15);
        // Nothing goes past the end of the line.
        assert_eq!(end(10, 200), 20);
    }
}
