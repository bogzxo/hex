//! Import VS Code settings (C# `DawnScene.SettingsImport`, the Welcome checklist's "Coming from
//! VS Code?" line): the user's `settings.json` and `keybindings.json` read and put into Hex's own
//! settings and `dawn_keys.hor`. Command `preferences.import_vscode`.
//!
//! The files are JSON with comments and trailing commas, as VS Code writes and reads them. Each
//! VS Code id Hex has too is a line of [`apply_setting`]; one Hex has not got, or whose value Hex
//! cannot take, is counted as left. Keybindings go through the commands Hex has under the same
//! names ([`command_for`]).
//!
//! It also owns the Welcome checklist's steps (`welcome.step.<id>`): each one is marked done in
//! `welcome_done` and then does its thing, and the switches flip the setting.

use std::path::PathBuf;

use serde_json::Value;

use super::HexApp;
use crate::bridge::AppAction;
use crate::settings::{KEYS_FILE, Settings, save_to};

/// Code's base editor font size: `editor.fontSize` over it is Hex's code zoom.
const BASE_FONT_PX: f64 = 14.0;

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
                .map(|px| (px / BASE_FONT_PX).clamp(0.5, 3.0) as f32)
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
        "files.autoSave" => set!(
            s.auto_save,
            words(value, &[("afterDelay", true), ("off", false)])
        ),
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

/// The Hex command a VS Code command id is, for the keybindings.
fn command_for(vscode: &str) -> Option<&'static str> {
    Some(match vscode {
        "workbench.action.files.save" => "file.save",
        "workbench.action.files.saveAs" => "file.save_as",
        "workbench.action.files.saveAll" => "file.save_all",
        "workbench.action.files.openFile" | "workbench.action.files.openFileFolder" => "file.open",
        "workbench.action.files.openFolder" => "file.open_folder",
        "workbench.action.files.newUntitledFile" => "file.new",
        "workbench.action.closeActiveEditor" => "file.close_tab",
        "undo" => "edit.undo",
        "redo" => "edit.redo",
        "actions.find" => "edit.find_in_file",
        "editor.action.startFindReplace" => "edit.replace_in_file",
        "workbench.action.findInFiles" => "edit.find_in_files",
        "workbench.action.replaceInFiles" => "edit.replace_in_files",
        "workbench.action.showCommands" => "view.command_palette",
        "workbench.action.quickOpen" => "view.quick_open",
        "workbench.action.gotoSymbol" => "go.symbol",
        "workbench.action.navigateBack" => "places.back",
        "workbench.action.navigateForward" => "places.forward",
        "workbench.action.navigateToLastEditLocation" => "places.last_edit",
        "workbench.action.gotoLine" => "go.line",
        "workbench.action.toggleSidebarVisibility" => "view.toggle_sidebar",
        "workbench.action.togglePanel" => "view.toggle_bottom",
        "workbench.view.explorer" => "view.explorer",
        "workbench.view.search" => "view.search",
        "workbench.view.scm" => "view.vcs",
        "workbench.action.terminal.toggleTerminal" | "workbench.action.terminal.focus" => "panel.terminal",
        "workbench.action.terminal.new" => "terminal.new",
        "workbench.action.keepEditor" => "documents.keep_open",
        "workbench.action.pinEditor" | "workbench.action.unpinEditor" => "documents.pin",
        "workbench.action.terminal.runSelectedText" => "terminal.run_selection",
        "workbench.action.quickOpenPreviousRecentlyUsedEditorInGroup"
        | "workbench.action.quickOpenPreviousRecentlyUsedEditor" => "go.recent_tab",
        "workbench.action.quickOpenLeastRecentlyUsedEditorInGroup"
        | "workbench.action.quickOpenLeastRecentlyUsedEditor" => "go.recent_tab_back",
        "workbench.action.nextEditor" => "go.next_tab",
        "workbench.action.previousEditor" => "go.prev_tab",
        "workbench.action.zoomIn" | "editor.action.fontZoomIn" => "view.zoom_in",
        "workbench.action.zoomOut" | "editor.action.fontZoomOut" => "view.zoom_out",
        "workbench.action.zoomReset" | "editor.action.fontZoomReset" => "view.zoom_reset",
        "workbench.actions.view.problems" => "panel.problems",
        "workbench.action.quit" => "app.quit",
        "workbench.action.openRecent" => "file.open_recent",
        "workbench.action.clearRecentFiles" => "file.clear_recent",
        "workbench.action.newWindow" => "file.new_window",
        "workbench.action.closeFolder" => "file.close_folder",
        "workbench.action.addRootFolder" => "workspace.add_folder",
        "workbench.action.openWorkspace" => "workspace.open",
        "workbench.action.saveWorkspaceAs" => "workspace.save_as",
        "workbench.action.toggleFullScreen" => "view.full_screen",
        "workbench.action.focusActiveEditorGroup" | "workbench.action.focusFirstEditorGroup" => "view.focus_editor",
        "workbench.action.focusSideBar" => "view.focus_side_bar",
        "workbench.action.focusPanel" => "view.focus_panel",
        "workbench.action.focusNextPart" => "view.focus_next_part",
        "workbench.action.focusPreviousPart" => "view.focus_previous_part",
        _ => return None,
    })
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
                "No VS Code settings found (looked in Code, Code - Insiders and VSCodium)",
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
                    for (id, value) in &map {
                        match apply_setting(&mut s, id, value) {
                            Some(true) => report.set += 1,
                            _ => report.left += 1,
                        }
                    }
                }
                Ok(_) => {
                    self.set_status(format!("{} is not a settings object", path.display()), true);
                    return;
                }
                Err(e) => {
                    self.set_status(format!("{} does not read: {e}", path.display()), true);
                    return;
                }
            }
        }

        if let Some(path) = keys_file {
            if let Ok(Value::Array(items)) = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| read_jsonc(&text))
            {
                for item in &items {
                    let (Some(key), Some(command)) = (
                        item.get("key").and_then(Value::as_str),
                        item.get("command").and_then(Value::as_str),
                    ) else {
                        continue;
                    };
                    let Some(hex) = command_for(command) else {
                        report.left += 1;
                        continue;
                    };
                    let chord = tidy_chord(key, cfg!(target_os = "macos"));
                    if self.keybindings.borrow_mut().rebind(hex, &chord, true) {
                        report.keys += 1;
                    } else {
                        report.left += 1;
                    }
                }
            }
        }

        self.vscode_import_save(report.keys > 0);
        self.preferences_refresh();
        let mut said = format!("Imported {} VS Code setting(s)", report.set);
        if report.keys > 0 {
            said.push_str(&format!(" and {} key(s)", report.keys));
        }
        if snippets > 0 {
            said.push_str(&format!(", {snippets} file(s) of snippets"));
        }
        if report.left > 0 {
            said.push_str(&format!(", {} left (Hex has no match)", report.left));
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
            self.set_status(format!("Could not save settings: {err}"), true);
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

    /// Writes the user's settings after a change made from the Welcome page.
    fn welcome_save(&mut self) {
        self.vscode_import_save(false);
        self.preferences_refresh();
    }

    /// A step of the Getting started list pressed: it is ticked off, then it does its thing.
    fn welcome_step(&mut self, step: &str) {
        if step != "servers" {
            self.welcome_mark_done(step);
        }
        match step {
            "look" => self.subwindows_open_setting("theme_mode"),
            "size" => self.subwindows_open_setting("interface_size"),
            "agents" => self.queue.push(AppAction::RunCommand("agents.new".to_owned())),
            "vs_keys" => {
                {
                    let mut s = self.settings.borrow_mut();
                    s.visual_studio_keys = !s.visual_studio_keys;
                    s.visual_studio_keys_chosen = true;
                }
                self.welcome_save();
            }
            "persistent" => {
                {
                    let mut s = self.settings.borrow_mut();
                    s.persistent_process = !s.persistent_process;
                }
                self.welcome_save();
            }
            "servers" => self.queue.push(AppAction::RevealSidebarView(
                crate::bridge::SidebarView::Tools,
            )),
            "import_vscode" => self.vscode_import(),
            _ => {}
        }
        self.chrome_feed_welcome();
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
    fn settings_map() {
        let mut s = Settings::default();
        assert_eq!(apply_setting(&mut s, "editor.tabSize", &Value::from(2)), Some(true));
        assert_eq!(s.tab_size, 2);
        assert_eq!(apply_setting(&mut s, "editor.wordWrap", &Value::from("sideways")), Some(false));
        assert_eq!(apply_setting(&mut s, "nope", &Value::from(1)), None);
    }
}
