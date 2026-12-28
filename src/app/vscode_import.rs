//! Import VS Code settings (C# `DawnScene.SettingsImport`): the user's `settings.json` and `keybindings.json` read and put into Hex's own
//! settings and `dawn_keys.hor`. Command `preferences.import_vscode`.
//!
//! The files are JSON with comments and trailing commas, as VS Code writes and reads them. Each
//! VS Code id Hex has too is a line of [`apply_setting`]; one Hex has not got, or whose value Hex
//! cannot take, is counted as left. Keybindings go through the commands Hex has under the same
//! names ([`command_for`]).
//!
//! It also owns the first steps of the start screen (`welcome.step.<id>`): each one is marked done in
//! `welcome_done` and then does its thing.

use std::path::PathBuf;

use horizon_ui::commands::tidy_shortcut;
use serde_json::Value;

use super::HexApp;
use crate::bridge::AppAction;
use crate::settings::{KEYS_FILE, Keybindings, LINE_HEIGHTS, Settings, save_to};
use crate::theme::CODE_PX;
use crate::words::counted;

/// The text of a JSON-with-comments file as plain JSON: `//` and `/* */` comments and a comma
/// before `}` or `]` taken out, strings left as they are.
fn strip_jsonc(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            out.push(c);
            i += 1;
            while i < chars.len() {
                let d = chars[i];
                out.push(d);
                i += 1;
                if d == '\\' && i < chars.len() {
                    out.push(chars[i]);
                    i += 1;
                } else if d == '"' {
                    break;
                }
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    // Commas left after the last of something.
    let chars: Vec<char> = out.chars().collect();
    let mut tidy = String::with_capacity(out.len());
    let mut in_string = false;
    let mut escaped = false;
    for (i, &c) in chars.iter().enumerate() {
        if in_string {
            tidy.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
        } else if c == ',' {
            let next = chars[i + 1..].iter().find(|n| !n.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                continue;
            }
        }
        tidy.push(c);
    }
    tidy
}

/// Parses a VS Code JSON-with-comments file.
pub(super) fn read_jsonc(text: &str) -> Result<Value, String> {
    serde_json::from_str(&strip_jsonc(text)).map_err(|e| e.to_string())
}

/// Where programs keep their settings in the home folder.
const SETTINGS_AT_HOME: &str = if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" };

/// `%APPDATA%\<product>\User\<file>`, or below `~/Library/Application Support` on a Mac, for Code, then Insiders, then VSCodium: the first that exists.
pub(super) fn vscode_file(name: &str) -> Option<PathBuf> {
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from).or_else(|| {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(SETTINGS_AT_HOME)))
    })?;
    ["Code", "Code - Insiders", "VSCodium"]
        .iter()
        .map(|product| roaming.join(product).join("User").join(name))
        .find(|path| path.is_file())
}

fn flag(value: &Value) -> Option<bool> {
    value.as_bool()
}

/// A word of VS Code's that is on or off in Hex.
fn words(value: &Value, table: &[(&str, bool)]) -> Option<bool> {
    let word = value.as_str()?;
    table.iter().find(|(w, _)| *w == word).map(|(_, on)| *on)
}

/// Whether VS Code runs the actions of a kind before it saves a file.
fn runs_on_save(value: &Value, kind: &str) -> bool {
    if let Some(kinds) = value.as_array() {
        return kinds.iter().any(|it| it.as_str() == Some(kind));
    }
    value.get(kind).is_some_and(|when| when.as_bool().unwrap_or(when.as_str() != Some("never")))
}

/// A word of VS Code's that is one of Hex's.
fn choice(value: &Value, table: &[(&str, &str)]) -> Option<String> {
    let word = value.as_str()?;
    table.iter().find(|(w, _)| *w == word).map(|(_, hex)| (*hex).to_owned())
}

/// Sets what VS Code id `id` is in Hex to `value`. `Some(true)` when set, `Some(false)` when Hex
/// has the setting but cannot take the value, `None` for an id Hex has not got.
fn apply_setting(s: &mut Settings, id: &str, value: &Value) -> Option<bool> {
    macro_rules! set {
        ($field:expr, $value:expr) => {
            match $value {
                Some(v) => {
                    $field = v;
                    Some(true)
                }
                None => Some(false),
            }
        };
    }
    match id {
        "editor.tabSize" => set!(
            s.tab_size,
            value.as_i64().filter(|n| (1..=16).contains(n)).map(|n| n as i32)
        ),
        "editor.insertSpaces" => set!(s.insert_spaces, flag(value)),
        "editor.detectIndentation" => set!(s.detect_indentation, flag(value)),
        "editor.formatOnSave" => set!(s.format_on_save, flag(value)),
        "editor.codeActionsOnSave" => {
            if !value.is_array() && !value.is_object() {
                return Some(false);
            }
            s.fix_all_on_save = runs_on_save(value, "source.fixAll");
            s.organize_imports_on_save = runs_on_save(value, "source.organizeImports");
            Some(true)
        }
        "editor.formatOnType" => set!(s.format_on_type, flag(value)),
        "editor.minimap.enabled" => set!(s.minimap, flag(value)),
        "editor.inlayHints.enabled" => set!(
            s.inlay_hints,
            words(
                value,
                &[("on", true), ("onUnlessPressed", true), ("off", false), ("offUnlessPressed", false)]
            )
        ),
        "editor.codeLens" => set!(s.code_lens_references, flag(value)),
        "editor.occurrencesHighlight" => set!(
            s.mark_symbol,
            words(value, &[("singleFile", true), ("multiFile", true), ("off", false)])
        ),
        "editor.wordBasedSuggestions" => set!(
            s.word_suggestions,
            words(
                value,
                &[("currentDocument", true), ("matchingDocuments", true), ("allDocuments", true), ("off", false)]
            )
        ),
        "editor.lineNumbers" => set!(
            s.line_numbers,
            words(value, &[("on", true), ("relative", true), ("interval", true), ("off", false)])
        ),
        "editor.scrollBeyondLastLine" => set!(s.scroll_past_end, flag(value)),
        "editor.guides.indentation" => set!(s.indent_guides, flag(value)),
        "editor.linkedEditing" => set!(s.linked_editing, flag(value)),
        "editor.unicodeHighlight.ambiguousCharacters" => set!(s.unicode_highlight, flag(value)),
        "editor.renderWhitespace" => set!(
            s.render_whitespace,
            choice(
                value,
                &[("none", "none"), ("boundary", "boundary"), ("selection", "selection"), ("all", "all")]
            )
        ),
        "editor.stickyScroll.enabled" => set!(s.sticky_scroll, flag(value)),
        "editor.columnSelection" => set!(s.column_selection, flag(value)),
        "diffEditor.renderSideBySide" => set!(s.diff_unified, flag(value).map(|beside| !beside)),
        "diffEditor.ignoreTrimWhitespace" => set!(s.diff_ignore_whitespace, flag(value)),
        "diffEditor.hideUnchangedRegions.enabled" => set!(s.diff_hide_unchanged, flag(value)),
        "breadcrumbs.enabled" => set!(s.breadcrumbs, flag(value)),
        "workbench.editor.enablePreview" => set!(s.preview_tabs, flag(value)),
        "editor.rulers" => set!(
            s.rulers,
            value.as_array().and_then(|a| {
                a.iter()
                    .map(|v| v.as_i64().filter(|n| *n > 0).map(|n| n as i32))
                    .collect::<Option<Vec<i32>>>()
            })
        ),
        "editor.cursorStyle" => set!(
            s.cursor_style,
            choice(
                value,
                &[
                    ("line", "line"),
                    ("line-thin", "line"),
                    ("block", "block"),
                    ("block-outline", "block"),
                    ("underline", "underline"),
                    ("underline-thin", "underline"),
                ]
            )
        ),
        "editor.wordWrap" => set!(
            s.wrap_code,
            words(
                value,
                &[("on", true), ("wordWrapColumn", true), ("bounded", true), ("off", false)]
            )
        ),
        "editor.fontSize" => set!(
            s.code_zoom,
            value
                .as_f64()
                .filter(|px| *px > 0.0)
                .map(|px| (px as f32 / CODE_PX).clamp(0.5, 3.0))
        ),
        // Up to 8 it is taken times the size of the text there too, above that it is in px, and 0 leaves it to VS Code.
        "editor.lineHeight" => set!(
            s.line_height,
            value.as_f64().map(|height| height as f32).filter(|height| *height >= 1.0).map(|height| {
                let times = if height < 8.0 { height } else { height / (CODE_PX * s.code_zoom) };
                times.clamp(LINE_HEIGHTS[0], LINE_HEIGHTS[1])
            })
        ),
        "editor.fontFamily" => set!(
            s.code_font,
            value.as_str().and_then(|list| {
                list.split(',')
                    .map(|name| name.trim().trim_matches(|c| c == '\'' || c == '"').trim())
                    .find(|name| !name.is_empty() && !name.eq_ignore_ascii_case("monospace"))
                    .map(str::to_owned)
            })
        ),
        "files.trimTrailingWhitespace" => set!(s.trim_whitespace, flag(value)),
        "files.insertFinalNewline" => set!(s.final_newline, flag(value)),
        "files.autoSave" => {
            let (pause, leaving) = match value.as_str() {
                Some("afterDelay") => (true, false),
                Some("onFocusChange" | "onWindowChange") => (false, true),
                Some("off") => (false, false),
                _ => return Some(false),
            };
            (s.auto_save, s.auto_save_on_focus_change) = (pause, leaving);
            Some(true)
        }
        "files.autoSaveDelay" => set!(
            s.auto_save_delay,
            value
                .as_f64()
                .filter(|ms| *ms > 0.0)
                .map(|ms| (ms / 1000.0).clamp(0.25, 60.0) as f32)
        ),
        "workbench.colorTheme" => set!(
            s.theme_mode,
            value.as_str().and_then(|name| {
                let name = name.to_ascii_lowercase();
                if name.contains("light") {
                    Some("light".to_owned())
                } else if name.contains("dark") || name.contains("night") || name.contains("monokai") {
                    Some("dark".to_owned())
                } else {
                    None
                }
            })
        ),
        _ => None,
    }
}

/// The commands of VS Code that Hex has too, for the keys.
const COMMANDS: &[(&str, &str)] = &[
    ("workbench.action.files.save", "file.save"),
    ("workbench.action.files.saveAs", "file.save_as"),
    ("workbench.action.files.saveAll", "file.save_all"),
    ("workbench.action.files.openFile", "file.open"),
    ("workbench.action.files.openFileFolder", "file.open"),
    ("workbench.action.files.openFolder", "file.open_folder"),
    ("workbench.action.files.newUntitledFile", "file.new"),
    ("workbench.action.closeActiveEditor", "file.close_tab"),
    ("undo", "edit.undo"),
    ("redo", "edit.redo"),
    ("actions.find", "edit.find_in_file"),
    ("editor.action.startFindReplace", "edit.replace_in_file"),
    ("workbench.action.findInFiles", "edit.find_in_files"),
    ("workbench.action.replaceInFiles", "edit.replace_in_files"),
    ("workbench.action.showCommands", "view.command_palette"),
    ("workbench.action.quickOpen", "view.quick_open"),
    ("workbench.action.gotoSymbol", "go.symbol"),
    ("workbench.action.navigateBack", "places.back"),
    ("workbench.action.navigateForward", "places.forward"),
    ("workbench.action.navigateToLastEditLocation", "places.last_edit"),
    ("workbench.action.gotoLine", "go.line"),
    ("workbench.action.toggleSidebarVisibility", "view.toggle_sidebar"),
    ("workbench.action.togglePanel", "view.toggle_bottom"),
    ("workbench.action.toggleMaximizedPanel", "view.maximize_panel"),
    ("workbench.view.explorer", "view.explorer"),
    ("workbench.view.search", "view.search"),
    ("workbench.view.scm", "view.vcs"),
    ("workbench.action.terminal.toggleTerminal", "panel.terminal"),
    ("workbench.action.terminal.focus", "panel.terminal"),
    ("workbench.action.terminal.new", "terminal.new"),
    ("workbench.action.keepEditor", "documents.keep_open"),
    ("workbench.action.pinEditor", "documents.pin"),
    ("workbench.action.unpinEditor", "documents.pin"),
    ("workbench.action.terminal.runSelectedText", "terminal.run_selection"),
    ("workbench.action.quickOpenPreviousRecentlyUsedEditorInGroup", "go.recent_tab"),
    ("workbench.action.quickOpenPreviousRecentlyUsedEditor", "go.recent_tab"),
    ("workbench.action.quickOpenLeastRecentlyUsedEditorInGroup", "go.recent_tab_back"),
    ("workbench.action.quickOpenLeastRecentlyUsedEditor", "go.recent_tab_back"),
    ("workbench.action.nextEditor", "go.next_tab"),
    ("workbench.action.previousEditor", "go.prev_tab"),
    ("workbench.action.zoomIn", "view.zoom_in"),
    ("editor.action.fontZoomIn", "view.zoom_in"),
    ("workbench.action.zoomOut", "view.zoom_out"),
    ("editor.action.fontZoomOut", "view.zoom_out"),
    ("workbench.action.zoomReset", "view.zoom_reset"),
    ("editor.action.fontZoomReset", "view.zoom_reset"),
    ("workbench.actions.view.problems", "panel.problems"),
    ("workbench.action.quit", "app.quit"),
    ("workbench.action.openRecent", "file.open_recent"),
    ("workbench.action.clearRecentFiles", "file.clear_recent"),
    ("workbench.action.newWindow", "file.new_window"),
    ("workbench.action.closeFolder", "file.close_folder"),
    ("workbench.action.addRootFolder", "workspace.add_folder"),
    ("workbench.action.openWorkspace", "workspace.open"),
    ("workbench.action.saveWorkspaceAs", "workspace.save_as"),
    ("workbench.action.toggleFullScreen", "view.full_screen"),
    ("workbench.action.focusActiveEditorGroup", "view.focus_editor"),
    ("workbench.action.focusFirstEditorGroup", "view.focus_editor"),
    ("workbench.action.focusSideBar", "view.focus_side_bar"),
    ("workbench.action.focusPanel", "view.focus_panel"),
    ("workbench.action.focusNextPart", "view.focus_next_part"),
    ("workbench.action.focusPreviousPart", "view.focus_previous_part"),
    ("workbench.action.files.saveWithoutFormatting", "file.save_without_formatting"),
    ("workbench.action.files.revert", "file.revert"),
    ("workbench.action.files.copyPathOfActiveFile", "file.copy_path"),
    ("copyFilePath", "file.copy_path"),
    ("copyRelativeFilePath", "file.copy_relative_path"),
    ("workbench.action.files.revealActiveFileInWindows", "file.reveal"),
    ("revealFileInOS", "file.reveal"),
    ("workbench.action.reopenClosedEditor", "documents.reopen_closed"),
    ("workbench.action.closeOtherEditors", "documents.close_others"),
    ("workbench.action.closeEditorsToTheRight", "documents.close_right"),
    ("workbench.action.closeUnmodifiedEditors", "documents.close_saved"),
    ("workbench.action.closeAllEditors", "documents.close_all"),
    ("workbench.files.action.compareWithClipboard", "diff.compare_clipboard"),
    ("workbench.files.action.compareWithSaved", "diff.compare_saved"),
    ("workbench.action.openSettings", "view.settings"),
    ("workbench.action.splitEditor", "editor.split"),
    ("workbench.action.splitEditorDown", "editor.split_down"),
    ("workbench.action.moveEditorToNextGroup", "editor.move_to_next_group"),
    ("workbench.action.moveEditorToPreviousGroup", "editor.move_to_previous_group"),
    ("workbench.action.toggleZenMode", "dawn.zen"),
    ("editor.action.toggleMinimap", "view.toggle_minimap"),
    ("editor.action.toggleRenderWhitespace", "view.toggle_whitespace"),
    ("editor.action.toggleStickyScroll", "view.toggle_sticky_scroll"),
    ("editor.action.toggleTabFocusMode", "view.toggle_tab_moves_focus"),
    ("editor.action.toggleColumnSelection", "view.toggle_column_selection"),
    ("editor.action.toggleWordWrap", "dawn.word_wrap"),
    ("breadcrumbs.toggle", "view.toggle_breadcrumbs"),
    ("workbench.action.output.toggleOutput", "panel.output"),
    ("workbench.action.editor.changeLanguageMode", "dawn.language_mode"),
    ("workbench.action.editor.changeEncoding", "file.encoding"),
    ("workbench.action.showAllSymbols", "go.all"),
    ("editor.action.clipboardCutAction", "edit.cut"),
    ("editor.action.clipboardCopyAction", "edit.copy"),
    ("editor.action.clipboardPasteAction", "edit.paste"),
    ("editor.action.clipboardCopyWithSyntaxHighlightingAction", "edit.copy_with_colors"),
    ("editor.action.selectAll", "edit.select_all"),
    ("editor.action.copyLinesUpAction", "edit.copy_line_up"),
    ("editor.action.copyLinesDownAction", "edit.copy_line_down"),
    ("editor.action.moveLinesUpAction", "edit.move_line_up"),
    ("editor.action.moveLinesDownAction", "edit.move_line_down"),
    ("editor.action.duplicateSelection", "edit.duplicate_line"),
    ("editor.action.deleteLines", "edit.delete_line"),
    ("editor.action.joinLines", "edit.join_lines"),
    ("editor.action.insertLineAfter", "edit.open_line_below"),
    ("editor.action.insertLineBefore", "edit.open_line_above"),
    ("editor.action.indentLines", "edit.indent"),
    ("editor.action.outdentLines", "edit.outdent"),
    ("editor.action.commentLine", "edit.toggle_comment"),
    ("editor.action.addCommentLine", "edit.comment_selection"),
    ("editor.action.removeCommentLine", "edit.uncomment_selection"),
    ("editor.action.blockComment", "edit.toggle_block_comment"),
    ("editor.action.transposeLetters", "edit.transpose"),
    ("editor.action.sortLinesAscending", "edit.sort_lines"),
    ("editor.action.sortLinesDescending", "edit.sort_lines_backward"),
    ("editor.action.removeDuplicateLines", "edit.remove_double_lines"),
    ("editor.action.reverseLines", "edit.reverse_lines"),
    ("editor.action.trimTrailingWhitespace", "edit.trim_line_ends"),
    ("editor.action.indentationToSpaces", "edit.indent_with_spaces"),
    ("editor.action.indentationToTabs", "edit.indent_with_tabs"),
    ("editor.action.transformToUppercase", "edit.upper_case"),
    ("editor.action.transformToLowercase", "edit.lower_case"),
    ("editor.action.transformToTitlecase", "edit.title_case"),
    ("editor.action.transformToSnakecase", "edit.snake_case"),
    ("editor.action.transformToCamelcase", "edit.camel_case"),
    ("editor.action.transformToPascalcase", "edit.pascal_case"),
    ("editor.action.transformToKebabcase", "edit.kebab_case"),
    ("deleteWordLeft", "edit.delete_word_backward"),
    ("deleteWordRight", "edit.delete_word_forward"),
    ("deleteWordPartLeft", "edit.delete_previous_subword"),
    ("deleteWordPartRight", "edit.delete_next_subword"),
    ("cursorWordPartLeft", "edit.previous_subword"),
    ("cursorWordPartRight", "edit.next_subword"),
    ("cursorWordPartLeftSelect", "edit.select_previous_subword"),
    ("cursorWordPartRightSelect", "edit.select_next_subword"),
    ("expandLineSelection", "edit.expand_selection"),
    ("editor.action.addSelectionToNextFindMatch", "edit.add_next_occurrence"),
    ("editor.action.moveSelectionToNextFindMatch", "edit.skip_occurrence"),
    ("editor.action.selectHighlights", "edit.select_all_occurrences"),
    ("editor.action.changeAll", "edit.select_all_occurrences"),
    ("editor.action.insertCursorAbove", "edit.add_caret_above"),
    ("editor.action.insertCursorBelow", "edit.add_caret_below"),
    ("editor.action.insertCursorAtEndOfEachLineSelected", "dawn.carets_line_ends"),
    ("removeSecondaryCursors", "edit.collapse_carets"),
    ("cursorUndo", "edit.undo_caret"),
    ("cursorRedo", "edit.redo_caret"),
    ("editor.action.smartSelect.expand", "edit.grow_selection"),
    ("editor.action.smartSelect.shrink", "edit.shrink_selection"),
    ("editor.action.jumpToBracket", "edit.go_to_bracket"),
    ("editor.action.selectToBracket", "edit.select_to_bracket"),
    ("editor.action.removeBrackets", "edit.remove_brackets"),
    ("editor.action.wordHighlight.next", "edit.next_symbol_highlight"),
    ("editor.action.wordHighlight.prev", "edit.previous_symbol_highlight"),
    ("editor.fold", "edit.fold"),
    ("editor.unfold", "edit.unfold"),
    ("editor.toggleFold", "edit.toggle_fold"),
    ("editor.foldRecursively", "edit.fold_inside"),
    ("editor.unfoldRecursively", "edit.unfold_inside"),
    ("editor.foldAllExcept", "edit.fold_all_except"),
    ("editor.unfoldAllExcept", "edit.unfold_all_except"),
    ("editor.gotoParentFold", "edit.go_to_parent_fold"),
    ("editor.foldAll", "edit.fold_all"),
    ("editor.unfoldAll", "edit.unfold_all"),
    ("editor.foldLevel1", "edit.fold_level_1"),
    ("editor.foldLevel2", "edit.fold_level_2"),
    ("editor.foldLevel3", "edit.fold_level_3"),
    ("editor.foldLevel4", "edit.fold_level_4"),
    ("editor.foldLevel5", "edit.fold_level_5"),
    ("editor.foldLevel6", "edit.fold_level_6"),
    ("editor.foldLevel7", "edit.fold_level_7"),
    ("editor.foldAllMarkerRegions", "edit.fold_regions"),
    ("editor.unfoldAllMarkerRegions", "edit.unfold_regions"),
    ("editor.foldAllBlockComments", "edit.fold_comments"),
    ("editor.createFoldingRangeFromSelection", "edit.fold_selection"),
    ("editor.action.revealDefinition", "lsp.go_to_definition"),
    ("search.action.focusNextSearchResult", "search.next_result"),
    ("search.action.focusPreviousSearchResult", "search.previous_result"),
    ("editor.action.revealDefinitionAside", "editor.definition_to_side"),
    ("editor.action.peekDefinition", "editor.peek_definition"),
    ("editor.action.revealDeclaration", "lsp.go_to_declaration"),
    ("editor.action.goToTypeDefinition", "lsp.go_to_type_definition"),
    ("editor.action.goToImplementation", "lsp.go_to_implementation"),
    ("editor.action.goToReferences", "lsp.find_references"),
    ("references-view.findReferences", "lsp.find_references"),
    ("editor.action.referenceSearch.trigger", "editor.peek_references"),
    ("editor.showCallHierarchy", "editor.callers"),
    ("references-view.showCallHierarchy", "editor.callers"),
    ("editor.showSupertypes", "editor.supertypes"),
    ("editor.showSubtypes", "editor.subtypes"),
    ("editor.action.rename", "lsp.rename"),
    ("editor.action.quickFix", "lsp.code_actions"),
    ("editor.action.autoFix", "lsp.fix_all"),
    ("editor.action.fixAll", "lsp.fix_all"),
    ("editor.action.organizeImports", "lsp.organize_imports"),
    ("editor.action.formatDocument", "lsp.format_document"),
    ("editor.action.formatSelection", "lsp.format_selection"),
    ("editor.action.showHover", "lsp.hover"),
    ("workbench.action.showHover", "view.show_tip"),
    ("editor.action.triggerSuggest", "lsp.trigger_completion"),
    ("editor.action.marker.next", "dawn.next_problem"),
    ("editor.action.marker.nextInFiles", "dawn.next_problem"),
    ("editor.action.marker.prev", "dawn.prev_problem"),
    ("editor.action.marker.prevInFiles", "dawn.prev_problem"),
    ("workbench.action.editor.nextChange", "diff.next_change"),
    ("workbench.action.editor.previousChange", "diff.prev_change"),
    ("markdown.showPreview", "preview.toggle"),
    ("markdown.showPreviewToSide", "preview.side_by_side"),
    ("workbench.action.debug.start", "debug.continue"),
    ("workbench.action.debug.continue", "debug.continue"),
    ("workbench.action.debug.run", "run.without_debugging"),
    ("workbench.action.debug.selectandstart", "run.select_target"),
    ("workbench.action.debug.stop", "debug.stop"),
    ("workbench.action.debug.restart", "debug.restart"),
    ("workbench.action.debug.stepOver", "debug.step_over"),
    ("workbench.action.debug.stepInto", "debug.step_into"),
    ("workbench.action.debug.stepOut", "debug.step_out"),
    ("workbench.action.debug.stepBack", "debug.step_back"),
    ("workbench.action.debug.reverseContinue", "debug.reverse_continue"),
    ("editor.debug.action.toggleBreakpoint", "debug.toggle_breakpoint"),
    ("editor.debug.action.runToCursor", "debug.run_to_cursor"),
    ("workbench.action.tasks.build", "tasks.run_build_task"),
    ("workbench.action.tasks.runTask", "tasks.run_task"),
    ("workbench.action.tasks.configureTaskRunner", "tasks.configure_tasks"),
    ("testing.runAll", "test.run_all"),
    ("testing.runAtCursor", "test.run_here"),
    ("testing.debugAtCursor", "test.debug_context"),
    ("testing.reRunFailTests", "test.run_failed"),
    ("testing.reRunLastRun", "test.repeat"),
    ("testing.cancelRun", "test.cancel"),
    ("testing.refreshTests", "test.refresh"),
    ("git.commit", "vcs.commit"),
    ("git.stage", "vcs.stage_file"),
    ("git.unstage", "vcs.unstage_file"),
    ("git.stageAll", "vcs.stage_all"),
    ("git.unstageAll", "vcs.unstage_all"),
    ("git.clean", "vcs.discard_file"),
    ("git.cleanAll", "vcs.discard_all"),
    ("git.stageSelectedRanges", "vcs.stage_change"),
    ("git.unstageSelectedRanges", "vcs.unstage_change"),
    ("git.revertSelectedRanges", "vcs.revert_change"),
    ("git.openChange", "vcs.open_changes"),
    ("git.fetch", "vcs.fetch"),
    ("git.pull", "vcs.pull"),
    ("git.pullRebase", "vcs.pull_rebase"),
    ("git.push", "vcs.push"),
    ("git.sync", "vcs.sync"),
    ("git.checkout", "vcs.switch_branch"),
    ("git.branch", "vcs.new_branch"),
    ("git.stash", "vcs.stash_push"),
    ("git.stashPopLatest", "vcs.stash_pop"),
    ("git.undoCommit", "vcs.undo_commit"),
    ("git.clone", "vcs.clone"),
    ("workbench.action.terminal.kill", "terminal.close_pane"),
    ("workbench.action.terminal.clear", "terminal.clear"),
    ("workbench.action.terminal.copySelection", "terminal.copy"),
    ("workbench.action.terminal.paste", "terminal.paste"),
    ("workbench.action.terminal.selectAll", "terminal.select_all"),
    ("workbench.action.terminal.focusNext", "terminal.next_tab"),
    ("workbench.action.terminal.focusPrevious", "terminal.previous_tab"),
    ("workbench.action.terminal.rename", "terminal.rename_tab"),
    ("workbench.action.terminal.focusFind", "terminal.find"),
    ("workbench.action.terminal.scrollToTop", "terminal.scroll_top"),
    ("workbench.action.terminal.scrollToBottom", "terminal.scroll_bottom"),
    ("workbench.action.terminal.scrollToPreviousCommand", "terminal.previous_command"),
    ("workbench.action.terminal.scrollToNextCommand", "terminal.next_command"),
];

/// The Hex command a VS Code command id is, for the keybindings.
fn command_for(vscode: &str) -> Option<&'static str> {
    COMMANDS.iter().find(|(theirs, _)| *theirs == vscode).map(|(_, hex)| *hex)
}

/// Takes the keys of a `keybindings.json` over. VS Code writes a changed key as two entries, the new one and one with a
/// `-` before the command, which takes the old key away.
fn take_keys(items: &[Value], keybindings: &mut Keybindings, mac: bool, report: &mut ImportReport) {
    let entry = |item: &Value| {
        let text = |name: &str| item.get(name)?.as_str().map(str::to_owned);
        Some((tidy_chord(&text("key")?, mac), text("command")?))
    };
    let (gone, given): (Vec<_>, Vec<_>) = items.iter().filter_map(entry).partition(|(_, command)| command.starts_with('-'));
    for (chord, command) in given {
        if command_for(&command).is_some_and(|hex| keybindings.rebind(hex, &chord, true)) {
            report.keys += 1;
        } else {
            report.left += 1;
        }
    }
    for (chord, command) in gone {
        let old = tidy_shortcut(&chord);
        let taken = |hex: &&str| old.is_some() && keybindings.shortcut_of(hex).and_then(tidy_shortcut) == old;
        if let Some(hex) = command_for(&command[1..]).filter(taken)
            && keybindings.rebind(hex, "", true)
        {
            report.keys += 1;
        }
    }
}

/// `ctrl+shift+p` as `Ctrl+Shift+P`; a chord of two (`ctrl+k ctrl+c`) keeps both parts. On a `mac` `cmd` is what
/// Hex writes as Ctrl, and `ctrl` is Control itself.
fn tidy_chord(written: &str, mac: bool) -> String {
    written
        .split_whitespace()
        .map(|part| {
            part.split('+')
                .map(|key| match key.to_ascii_lowercase().as_str() {
                    "ctrl" | "control" if mac => "RawCtrl".to_owned(),
                    "ctrl" | "control" => "Ctrl".to_owned(),
                    "shift" => "Shift".to_owned(),
                    "alt" => "Alt".to_owned(),
                    "cmd" | "meta" | "win" | "super" => "Ctrl".to_owned(),
                    "escape" => "Esc".to_owned(),
                    other => {
                        let mut chars = other.chars();
                        chars.next().map_or(String::new(), |first| {
                            first.to_uppercase().collect::<String>() + chars.as_str()
                        })
                    }
                })
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What an import did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct ImportReport {
    pub(super) set: usize,
    pub(super) left: usize,
    pub(super) keys: usize,
}

impl HexApp {
    /// The commands of this file for the palette and the menus.
    pub(super) fn vscode_import_commands() -> Vec<crate::bridge::CommandDescriptor> {
        vec![crate::bridge::CommandDescriptor {
            id: "preferences.import_vscode",
            label: "Preferences: Import VS Code Settings",
            category: "Preferences",
            shortcut: "",
            action: AppAction::RunCommand("preferences.import_vscode".to_owned()),
        }]
    }

    /// `preferences.import_vscode` and `welcome.step.*`. `true` when `cmd` was one of them.
    pub(super) fn vscode_import_run_command(&mut self, cmd: &str) -> bool {
        if cmd == "preferences.import_vscode" {
            self.vscode_import();
            return true;
        }
        if let Some(step) = cmd.strip_prefix("welcome.step.") {
            self.welcome_step(step);
            return true;
        }
        false
    }

    /// The user's VS Code settings and keybindings brought over, saved, and said in the status bar.
    fn vscode_import(&mut self) {
        let settings_file = vscode_file("settings.json");
        let keys_file = vscode_file("keybindings.json");
        if settings_file.is_none() && keys_file.is_none() {
            self.set_status(
                "No VS Code settings found (searched Code, Code - Insiders and VSCodium)",
                true,
            );
            return;
        }
        let mut report = ImportReport::default();
        let snippets = self.snippets_import();

        if let Some(path) = settings_file {
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| read_jsonc(&text))
            {
                Ok(Value::Object(map)) => {
                    let mut s = self.settings.borrow_mut();
                    // The size of the text comes before the height of its lines, which can be in px.
                    let mut map: Vec<_> = map.iter().collect();
                    map.sort_by_key(|(id, _)| *id);
                    for (id, value) in map {
                        match apply_setting(&mut s, id, value) {
                            Some(true) => report.set += 1,
                            _ => report.left += 1,
                        }
                    }
                }
                Ok(_) => {
                    self.set_status(format!("{} isn't a settings object", path.display()), true);
                    return;
                }
                Err(e) => {
                    self.set_status(format!("Can't read {}: {e}", path.display()), true);
                    return;
                }
            }
        }

        if let Some(path) = keys_file {
            if let Ok(Value::Array(items)) = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| read_jsonc(&text))
            {
                take_keys(&items, &mut self.keybindings.borrow_mut(), cfg!(target_os = "macos"), &mut report);
            }
        }

        self.vscode_import_save(report.keys > 0);
        self.preferences_refresh();
        let mut said = format!("Imported {} from VS Code", counted(report.set, "setting"));
        if report.keys > 0 {
            said.push_str(&format!(", {}", counted(report.keys, "key")));
        }
        if snippets > 0 {
            said.push_str(&format!(", {} of snippets", counted(snippets, "file")));
        }
        if report.left > 0 {
            said.push_str(&format!(", {} skipped (no equivalent in Hex)", report.left));
        }
        self.set_status(said, false);
    }

    /// Writes the user's settings (and the hand keys) where the settings window writes them.
    fn vscode_import_save(&mut self, keys: bool) {
        let Some(storage) = self.session_state.storage.clone() else {
            return;
        };
        let path = self.settings.borrow().file_path().map(std::path::Path::to_path_buf);
        let Some(path) = path else {
            return;
        };
        let saved = save_to(storage.as_ref(), &path, &self.settings.borrow());
        if let Err(err) = saved {
            self.set_status(format!("Can't save the settings: {err}"), true);
            return;
        }
        if keys {
            if let Some(dir) = path.parent() {
                let _ = self
                    .keybindings
                    .borrow()
                    .save_to(storage.as_ref(), &dir.join(KEYS_FILE));
            }
        }
    }

    /// Writes the user's settings after a change made on the start screen.
    pub(super) fn welcome_save(&mut self) {
        self.vscode_import_save(false);
        self.preferences_refresh();
    }

    /// One of the first steps was pressed: it counts as done, then it does its thing.
    fn welcome_step(&mut self, step: &str) {
        self.welcome_mark_done(step);
        match step {
            "look" => self.subwindows_open_setting("theme_mode"),
            "agents" => self.queue.push(AppAction::RunCommand("agents.new".to_owned())),
            "servers" => self.queue.push(AppAction::RevealSidebarView(crate::bridge::SidebarView::Tools)),
            "lesson" => self.queue.push(AppAction::RunCommand("welcome.lesson.jump".to_owned())),
            _ => {}
        }
        self.start_feed();
    }

    /// Adds `step` to the settings' `welcome_done` list (once) and saves.
    fn welcome_mark_done(&mut self, step: &str) {
        {
            let mut s = self.settings.borrow_mut();
            if s.welcome_done.split(',').any(|d| d == step) {
                return;
            }
            if s.welcome_done.is_empty() {
                s.welcome_done = step.to_owned();
            } else {
                s.welcome_done = format!("{},{step}", s.welcome_done);
            }
        }
        self.vscode_import_save(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_trailing_commas_read() {
        let text = "{\n // size\n \"editor.tabSize\": 2, /* x */\n \"files.exclude\": {\"a//b\": true,},\n}";
        let v = read_jsonc(text).unwrap();
        assert_eq!(v["editor.tabSize"], 2);
        assert_eq!(v["files.exclude"]["a//b"], true);
    }

    #[test]
    fn chords_are_tidied() {
        assert_eq!(tidy_chord("ctrl+shift+p", false), "Ctrl+Shift+P");
        assert_eq!(tidy_chord("ctrl+k ctrl+c", false), "Ctrl+K Ctrl+C");
        assert_eq!(tidy_chord("cmd+k ctrl+shift+c", true), "Ctrl+K RawCtrl+Shift+C");
    }

    #[test]
    fn every_key_goes_to_a_command_that_is_there() {
        let mut app = HexApp::new(crate::app::LaunchOptions::default());
        app.build_ui();
        let there = |id: &str| app.commands.iter().any(|command| command.id == id);
        let wrong: Vec<_> = COMMANDS.iter().filter(|(_, hex)| !there(hex)).collect();
        assert!(wrong.is_empty(), "{wrong:?}");
        let twice: Vec<_> = COMMANDS.iter().filter(|(theirs, _)| COMMANDS.iter().filter(|(other, _)| other == theirs).count() > 1).collect();
        assert!(twice.is_empty(), "{twice:?}");
    }

    #[test]
    fn a_key_that_was_moved_leaves_its_old_place() {
        let items = read_jsonc(
            r#"[
                { "key": "ctrl+shift+d", "command": "editor.action.copyLinesDownAction", "when": "editorTextFocus" },
                { "key": "shift+alt+down", "command": "-editor.action.copyLinesDownAction" },
                { "key": "ctrl+b", "command": "-workbench.action.toggleSidebarVisibility" },
                { "key": "f1", "command": "nobody.has.this" },
            ]"#,
        );
        let items = items.expect("a list");
        let commands = [("edit.copy_line_down", "Shift+Alt+Down"), ("view.toggle_sidebar", "Ctrl+B")].map(|(id, shortcut)| {
            crate::bridge::CommandDescriptor { id, label: id, category: "", shortcut, action: AppAction::Undo }
        });
        let mut keys = Keybindings::from_commands(&commands);
        let mut report = ImportReport::default();
        take_keys(items.as_array().expect("a list"), &mut keys, false, &mut report);
        assert_eq!(keys.shortcut_of("edit.copy_line_down"), Some("Ctrl+Shift+D"));
        assert_eq!(keys.shortcut_of("view.toggle_sidebar").unwrap_or_default(), "", "it has no key any more");
        assert_eq!((report.keys, report.left), (2, 1));
    }

    #[test]
    fn settings_map() {
        let mut s = Settings::default();
        assert_eq!(apply_setting(&mut s, "editor.tabSize", &Value::from(2)), Some(true));
        assert_eq!(s.tab_size, 2);
        assert_eq!(apply_setting(&mut s, "editor.wordWrap", &Value::from("sideways")), Some(false));
        assert_eq!(apply_setting(&mut s, "nope", &Value::from(1)), None);
        // The same 14 px and the same 21 px from line to line as there.
        assert_eq!(apply_setting(&mut s, "editor.fontSize", &Value::from(14)), Some(true));
        assert_eq!((s.code_zoom * CODE_PX).round(), 14.0);
        assert_eq!(apply_setting(&mut s, "editor.lineHeight", &Value::from(21)), Some(true));
        assert!((s.line_height - 1.5).abs() < 0.001, "{}", s.line_height);
        assert_eq!(apply_setting(&mut s, "editor.lineHeight", &Value::from(1.8)), Some(true));
        assert!((s.line_height - 1.8).abs() < 0.001, "{}", s.line_height);
        assert_eq!(apply_setting(&mut s, "editor.lineHeight", &Value::from(0)), Some(false), "VS Code decides itself then");
        assert_eq!(apply_setting(&mut s, "files.autoSave", &Value::from("onFocusChange")), Some(true));
        assert_eq!((s.auto_save, s.auto_save_on_focus_change), (false, true));
    }
}
