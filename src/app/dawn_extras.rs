//! The everyday workflows of C# Dawn that sit around the editor, ported to Rust Hex:
//!
//! * scratchpads (`Ctrl+N`, `Ctrl+Alt+N`), files of text put down without thinking where
//!   (C# `DawnScene.Scratchpads`), kept in the Rust Hex data folder under `scratchpads`;
//! * Time Machine / local history (`Ctrl+Alt+H`, `DawnScene.TimeMachine`): a snapshot of every
//!   save under `history`, a picker over them, a side-by-side comparison and a restore;
//! * bookmarks (`Ctrl+Alt+K`, `DawnScene.Bookmarks`), per workspace, with next, previous and a list;
//! * clipboard history (`Ctrl+Shift+V`, `DawnScene.MacrosAndClipboard`'s kill ring);
//! * keyboard macros (`Ctrl+Shift+R` records, `Ctrl+Shift+E` replays);
//! * Quick Note (`Ctrl+K N`, `DawnScene.QuickNote`), a note pad that stays across runs;
//! * Zen Mode (`Ctrl+K Z`, `DawnScene.Quiet`) and Stage Focus Mode (`Shift+Alt+Z`,
//!   `DawnScene.FocusMode`);
//! * Next / Previous Problem (`F8`, `Shift+F8`), Word Wrap (`Alt+Z`), Change Language Mode
//!   (`Ctrl+K M`), Switch Editor View, Comment / Uncomment Selection, Add Cursors to Line Ends.
//!
//! Every command is a `dawn.*` host command (`AppAction::RunCommand`), so `bridge.rs` and the
//! exhaustive matches on its enums stay as they are. Commands and their C# chords are in
//! [`super::commands::dawn_catalog`].

mod bookmarks;
mod clips;
mod focus;
mod history;
pub(super) use self::history::{Kept, keep_version, kept_of};
#[cfg(test)]
pub(super) use self::history::folder_of;
// The lesson and the scratchpad's evaluator are self-contained modules of their own; they are
// declared here, by path, because this module is their only user.
#[path = "lessons.rs"]
pub(super) mod lessons;
mod live;
#[path = "../tools/live_scratch.rs"]
mod live_scratch;
mod macros;
mod note;
pub(super) use self::note::NOTE_Z;
pub(in crate::app) mod onboarding;
mod picker;
mod scratch;

use std::path::PathBuf;

use horizon_input::InputState;
use horizon_ui::editor::CodeEditor;

use super::HexApp;
use crate::bridge::AppAction;
use crate::editor::TabId;
use crate::settings::Settings;

pub(super) use self::picker::{CURRENT, DawnPick};

/// The Rust Hex data folder's `sub` folder (never C# Hex's), `None` without a data folder.
pub(super) fn data_folder(sub: &str) -> Option<PathBuf> {
    Some(super::session::rust_hex_data_dir()?.join(sub))
}

/// FNV-1a of a string as 16 hex digits: names the folder of a file's history and a workspace's note.
pub(crate) fn key_of(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Milliseconds since the Unix epoch.
pub(super) fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// `5 min ago`, `2 h ago`, `3 days ago` for a time in Unix milliseconds (C# `HexGit.Ago`).
pub(super) fn ago(ms: u64) -> String {
    let secs = now_unix_ms().saturating_sub(ms) / 1000;
    match secs {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// `2026-12-21 09:41:07` (UTC) for a time in Unix milliseconds.
fn stamp(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Per-instance state of the workflows. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct DawnState {
    picker: picker::PickerState,
    scratch: scratch::ScratchState,
    history: history::HistoryState,
    bookmarks: bookmarks::BookmarkState,
    clips: clips::ClipState,
    macros: macros::MacroState,
    note: note::NoteState,
    focus: focus::FocusState,
    onboarding: onboarding::OnboardingState,
    live: live::LiveState,
    started: bool,
}

impl HexApp {
    /// Whether one of this module's pickers is open (it owns the keyboard like the palette does).
    pub(super) fn dawn_picker_open(&self) -> bool {
        self.dawn_state.picker.is_open() || self.agentic_models_open() || self.databases_are_open()
    }

    pub(super) fn dawn_picker_widget(&self) -> Option<horizon_ui::WidgetId> {
        self.dawn_state.picker.widget()
    }

    /// Whether Zen or Stage Focus Mode has the tab row, the breadcrumbs and the panel strip away.
    pub(super) fn dawn_chrome_hidden(&self) -> bool {
        self.dawn_state.focus.chrome_hidden()
    }

    /// Whether Stage Focus Mode has the activity bar away.
    pub(super) fn dawn_rail_hidden(&self) -> bool {
        self.dawn_state.focus.rail_hidden()
    }

    /// First thing in `update`: what the frame's keys mean to the macro recorder and the
    /// clipboard history, read while the editor still holds the selection.
    pub(super) fn dawn_pre_update(&mut self, input: &InputState) {
        self.dawn_clips_capture(input);
        self.dawn_macro_record(input);
    }

    /// Every frame, with the editor unmounted: autosave of scratchpads, bookmark tracking, the
    /// note pad's save, Zen and Stage Focus's restore on `Esc`.
    pub(super) fn dawn_tick(&mut self, dt: f32, input: &InputState) {
        if !self.dawn_state.started {
            self.dawn_state.started = true;
            self.dawn_scratch_sweep();
            self.dawn_bookmarks_load();
            self.dawn_clips_load();
            self.dawn_macros_load();
            self.dawn_onboarding_load();
        }
        self.dawn_scratch_tick(dt);
        self.dawn_bookmarks_tick(dt);
        self.dawn_note_key(input);
        self.dawn_note_tick(dt);
        self.dawn_focus_tick(input);
        self.dawn_onboarding_tick();
        self.dawn_live_tick(dt);
        self.dawn_scrub_tick(input);
    }

    /// Every action, before the app handles it: the welcome view's own commands, and the runs
    /// the getting started list ticks off. `true` when the action was one of those commands.
    pub(super) fn dawn_observe_action(&mut self, action: &AppAction) -> bool {
        self.dawn_onboarding_action(action)
    }

    /// The editor of the tab `id`, wherever it is: mounted on screen or held by its tab.
    pub(super) fn dawn_with_code_mut<R>(
        &mut self,
        id: TabId,
        f: impl FnOnce(&mut CodeEditor) -> R,
    ) -> Option<R> {
        if self.mounted_tab == Some(id) {
            let slot = self.editor_slot?;
            self.with_center_ui(|center| center.get_mut::<CodeEditor>(slot).map(f))
                .flatten()
        } else {
            self.editor.tab_by_id_mut(id).map(|tab| f(tab.editor_mut()))
        }
    }

    /// A UI action of the pickers, the note pad. `true` when `widget` is theirs.
    pub(super) fn dawn_handle_ui_action(
        &mut self,
        widget: horizon_ui::WidgetId,
        action: &horizon_ui::Action,
    ) -> bool {
        self.dawn_picker_action(widget, action)
            || self.agentic_models_action(widget, action)
            || self.databases_action(widget, action)
            || self.dawn_note_action(widget, action)
            || self.dawn_onboarding_ui_action(widget, action)
    }

    /// A shown side bar view while a mode hid the panels leaves that mode.
    pub(super) fn dawn_leave_focus_modes(&mut self) {
        self.dawn_focus_leave_quietly();
    }

    /// A command ran: while a macro records, it is a step of it.
    pub(super) fn dawn_note_command(&mut self, cmd: &str) {
        self.dawn_macro_note_command(cmd);
    }

    /// A save wrote `path` with `text`: a snapshot for the Time Machine.
    pub(super) fn dawn_on_saved(&mut self, path: &std::path::Path, text: Option<&str>) {
        self.dawn_history_on_saved(path, text);
    }

    /// The `dawn.*` commands and the outline's. `true` when `cmd` was one of them.
    pub(super) fn dawn_run_command(&mut self, cmd: &str) -> bool {
        if self.outline_run_command(cmd) {
            return true;
        }
        match cmd {
            // File
            "dawn.new_scratchpad" => self.dawn_new_scratchpad(".txt"),
            "dawn.new_scratchpad_in" => self.dawn_new_scratchpad_in(),
            "dawn.open_scratchpad" => self.dawn_open_scratchpad(),
            "dawn.move_scratchpad" => self.dawn_move_scratchpad(),
            "dawn.time_machine" => self.dawn_time_machine(),
            "dawn.time_machine_restore" => self.dawn_time_machine_restore_last(),
            "dawn.live_python" => self.dawn_live_python_toggle(),
            // Go
            "dawn.bookmark_toggle" => self.dawn_bookmark_toggle(),
            "dawn.bookmark_next" => self.dawn_bookmark_step(true),
            "dawn.bookmark_prev" => self.dawn_bookmark_step(false),
            "dawn.bookmark_list" => self.dawn_bookmark_list(),
            "dawn.bookmark_clear" => self.dawn_bookmark_clear(),
            "dawn.next_problem" => self.dawn_problem_step(true),
            "dawn.prev_problem" => self.dawn_problem_step(false),
            // Edit
            "dawn.clipboard_history" => self.dawn_clipboard_history(false),
            "dawn.clipboard_pin" => self.dawn_clipboard_history(true),
            "dawn.clipboard_clear" => self.dawn_clipboard_clear(),
            "dawn.macro_toggle" => self.dawn_macro_toggle(),
            "dawn.macro_replay" => self.dawn_macro_replay(1),
            "dawn.macro_replay_10" => self.dawn_macro_replay(10),
            "dawn.macro_list" => self.dawn_macro_list(),
            "dawn.comment" => self.dawn_edit(|ed| ed.comment_selection()),
            "dawn.uncomment" => self.dawn_edit(|ed| ed.uncomment_selection()),
            "dawn.carets_line_ends" => self.dawn_edit(|ed| ed.carets_at_line_ends()),
            // View
            "dawn.quick_note" => self.dawn_note_toggle(),
            "view.show_tip" => self.dawn_show_tip(),
            "dawn.zen" => self.dawn_zen_toggle(),
            "dawn.focus" => self.dawn_stage_toggle(),
            "dawn.word_wrap" => self.dawn_switch("Word wrap", |settings| &mut settings.wrap_code),
            "view.toggle_hidden_files" => self.dawn_switch("Hidden files", |settings| &mut settings.show_hidden_files),
            "view.toggle_minimap" => self.dawn_switch("Minimap", |settings| &mut settings.minimap),
            "view.toggle_line_numbers" => self.dawn_switch("Line numbers", |settings| &mut settings.line_numbers),
            "view.toggle_sticky_scroll" => self.dawn_switch("Sticky scroll", |settings| &mut settings.sticky_scroll),
            "view.toggle_inlay_hints" => self.dawn_switch("Inlay hints", |settings| &mut settings.inlay_hints),
            "view.toggle_breadcrumbs" => self.dawn_switch("Breadcrumbs", |settings| &mut settings.breadcrumbs),
            "view.toggle_column_selection" => {
                self.dawn_switch("Column selection", |settings| &mut settings.column_selection);
            }
            "view.toggle_whitespace" => self.dawn_toggle_whitespace(),
            "file.encoding" => self.shell_open_encoding_picker(),
            "dawn.language_mode" => self.dawn_language_mode(),
            "dawn.switch_view" => self.dawn_switch_view(),
            _ => return self.window_command(cmd),
        }
        true
    }

    /// An edit of the active document through the editor, with the follow-up every edit has.
    fn dawn_edit(&mut self, f: impl FnOnce(&mut crate::editor::Editor)) {
        self.with_editor(f);
        self.mount_active_editor();
        self.after_direct_edit();
    }

    /// What a change made to a document without a key press (a macro, a paste from the history, a
    /// restore) still has to tell: the tab is dirty, Tools and the extensions have a new text.
    pub(super) fn after_direct_edit(&mut self) {
        self.tabs_dirty = true;
        if let Some((path, lines)) = self.documents_edit_snapshot() {
            self.tools_on_document_edited(&path, lines);
            if self.extensions.list().iter().any(|rec| rec.is_active()) {
                self.notify_extension_change(&path);
            }
        }
    }

    /// The tooltip of what has the keyboard, for somebody who has no pointer on it. In code that is what the pointer would show there.
    fn dawn_show_tip(&mut self) {
        if self.shell_command_context().editor_focused {
            self.queue.push(AppAction::RunCommand("lsp.hover".to_owned()));
        } else if !self.ui.show_tip_of_focus() {
            self.set_status("No tooltip for the focused element", false);
        }
    }

    /// Something of the editor on or off, saved with the rest of the settings.
    pub(super) fn dawn_switch(&mut self, name: &str, setting: fn(&mut Settings) -> &mut bool) {
        let on = {
            let mut settings = self.settings.borrow_mut();
            let on = setting(&mut settings);
            *on = !*on;
            *on
        };
        self.preferences_refresh();
        self.set_status(format!("{name} {}", if on { "on" } else { "off" }), false);
    }

    /// Every space and tab as a sign, or only those that are selected.
    fn dawn_toggle_whitespace(&mut self) {
        let all = {
            let mut settings = self.settings.borrow_mut();
            let all = settings.render_whitespace != "all";
            settings.render_whitespace = if all { "all" } else { "selection" }.to_owned();
            all
        };
        self.preferences_refresh();
        self.set_status(if all { "Whitespace shown" } else { "Whitespace shown in the selection" }, false);
    }

    /// `Ctrl+K M`: the language of the active document, picked from all there are.
    pub(super) fn dawn_language_mode(&mut self) {
        let (mut languages, current, label) =
            self.with_editor(|ed| (ed.available_languages(), ed.active_language_id(), ed.active_language_label()));
        self.mount_active_editor();
        if self.editor.is_empty() {
            return;
        }
        languages.sort_by_key(|language| language.name.to_lowercase());
        let mut auto = horizon_ui::commands::Choice::new("auto", "Auto Detect");
        auto.icon = "wand".to_owned();
        auto.detail = format!("now {label}");
        let row = |language: horizon_syntax::CodeLanguage| {
            let mut choice = horizon_ui::commands::Choice::new(language.id.clone(), language.name);
            choice.quiet = language.id.clone();
            if language.id == current {
                choice.detail = CURRENT.to_owned();
            }
            (choice, DawnPick::Language(Some(language.id)))
        };
        let rows = std::iter::once((auto, DawnPick::Language(None))).chain(languages.into_iter().map(row)).collect();
        self.dawn_pick("Select a language for this file", rows);
    }

    /// Switch Editor View: the preview of Markdown or the cells of a table back and forth, and a layout as code, as both, and as a design.
    fn dawn_switch_view(&mut self) {
        let ran = if let Some(mode) = self.designer_mode() {
            self.designer_show(mode.next());
            true
        } else if self.table_is_possible() {
            self.table_run_command("table.toggle")
        } else {
            self.previews_run_command("preview.toggle")
        };
        if !ran {
            self.set_status("No other view for this file", false);
        }
    }

    /// `F8` / `Shift+F8`: the next or previous problem after the caret, the files in path order.
    fn dawn_problem_step(&mut self, forward: bool) {
        let mut problems = crate::tools::output::merge_owned_diagnostics(
            self.tools.all_diagnostics(),
            &self.terminal_problems,
        );
        problems.sort_by(|a, b| (&a.path, a.line, a.column).cmp(&(&b.path, b.line, b.column)));
        if problems.is_empty() {
            self.set_status("No problems", false);
            return;
        }
        let here = self.active_location().map(|at| {
            let column = self.rooms_column_at(&at.path, at.line, at.column);
            (at.path, at.line, column)
        });
        let key = |p: &crate::bridge::DiagnosticItem| (p.path.clone(), p.line, p.column);
        let pick = match here {
            Some(at) => {
                if forward {
                    problems
                        .iter()
                        .find(|p| key(p) > at)
                        .or_else(|| problems.first())
                } else {
                    problems
                        .iter()
                        .rev()
                        .find(|p| key(p) < at)
                        .or_else(|| problems.last())
                }
            }
            None => problems.first(),
        };
        if let Some(problem) = pick {
            let (path, line) = (problem.path.clone(), problem.line);
            let column = self.rooms_byte_at(&path, line, problem.column);
            self.queue.push(AppAction::OpenFileAt { path: path.clone(), line, column });
            self.intelligence_show_problem(path, line);
        }
    }
}
