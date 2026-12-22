//! Diagnostics coordination hooks between `tools` and Horizon `CodeEditor`.

use std::path::Path;

use horizon_tooling::{Diagnostic, DiagnosticSeverity, LspRange};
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
    let code = item.code();
    Diagnostic {
        range: LspRange::point(line, col),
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
    let lsp: Vec<Diagnostic> = matching.iter().map(to_lsp_diagnostic).collect();
    let doc = editor.document().clone();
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
            path: PathBuf::from(r"\\?\D:\foo\bar.hor"),
            line: 17,
            column: 22,
            message: "Expected an expression".to_owned(),
            severity: Severity::Error,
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
            path: PathBuf::from("go.hor"),
            line: 0,
            column: 0,
            message: "boxed access (P001)".to_owned(),
            severity: Severity::Info,
        };
        let diagnostic = to_lsp_diagnostic(&item);
        assert_eq!(diagnostic.severity, Some(DiagnosticSeverity::Information));
        assert_eq!(diagnostic.code, Some("P001".into()));
        assert_eq!(count_diagnostics(&[item]), (0, 0));
    }
}
