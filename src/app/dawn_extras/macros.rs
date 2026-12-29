//! Keyboard macros (C# `DawnScene.MacrosAndClipboard`): `Ctrl+Shift+R` starts recording and stops
//! it, `Ctrl+Shift+E` replays the last one (only when there is one: otherwise the chord still
//! shows the Explorer), Replay Macro 10 Times and Replay Saved Macro are on the palette.
//!
//! A macro is the text that was typed, the editing keys that were pressed (arrows, Home, End,
//! Enter, Tab, Backspace and Delete, with Shift or Ctrl) and the editor commands that were run.
//! Replay puts them into the active document the way the keys do. Recorded macros are kept in
//! `macros.json` in the Rust Hex data folder.

use horizon::ui::commands::Choice;
use horizon_input::{InputState, Key};
use serde_json::{Value, json};

use super::super::HexApp;
use super::{DawnPick, data_folder};

/// How many recorded macros are kept.
const KEEP: usize = 20;
/// The most steps a macro records, so a forgotten recording does not eat memory.
const MAX_STEPS: usize = 20_000;

/// The editing keys a macro records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MacroKey {
    Enter,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

impl MacroKey {
    const ALL: [(Key, MacroKey, &'static str); 10] = [
        (Key::Enter, MacroKey::Enter, "enter"),
        (Key::Tab, MacroKey::Tab, "tab"),
        (Key::Backspace, MacroKey::Backspace, "backspace"),
        (Key::Delete, MacroKey::Delete, "delete"),
        (Key::Left, MacroKey::Left, "left"),
        (Key::Right, MacroKey::Right, "right"),
        (Key::Up, MacroKey::Up, "up"),
        (Key::Down, MacroKey::Down, "down"),
        (Key::Home, MacroKey::Home, "home"),
        (Key::End, MacroKey::End, "end"),
    ];

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(_, k, _)| *k == self).map_or("", |(_, _, n)| n)
    }

    fn from_name(name: &str) -> Option<MacroKey> {
        Self::ALL.iter().find(|(_, _, n)| *n == name).map(|(_, k, _)| *k)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Text(String),
    Key { key: MacroKey, ctrl: bool, shift: bool },
    Command(String),
}

#[derive(Debug, Clone)]
struct Macro {
    name: String,
    steps: Vec<Step>,
}

/// The recording in progress and the macros recorded so far, newest first.
#[derive(Default)]
pub(super) struct MacroState {
    recording: Option<Vec<Step>>,
    saved: Vec<Macro>,
    counter: usize,
}

fn file() -> Option<std::path::PathBuf> {
    Some(data_folder("")?.join("macros.json"))
}

fn step_json(step: &Step) -> Value {
    match step {
        Step::Text(text) => json!(["t", text]),
        Step::Key { key, ctrl, shift } => json!(["k", key.name(), ctrl, shift]),
        Step::Command(id) => json!(["c", id]),
    }
}

fn step_from_json(value: &Value) -> Option<Step> {
    let parts = value.as_array()?;
    match parts.first()?.as_str()? {
        "t" => Some(Step::Text(parts.get(1)?.as_str()?.to_owned())),
        "k" => Some(Step::Key {
            key: MacroKey::from_name(parts.get(1)?.as_str()?)?,
            ctrl: parts.get(2)?.as_bool()?,
            shift: parts.get(3)?.as_bool()?,
        }),
        "c" => Some(Step::Command(parts.get(1)?.as_str()?.to_owned())),
        _ => None,
    }
}

/// The editor commands a macro records and replays: the ones that edit the active document.
fn replayable_command(id: &str) -> bool {
    matches!(
        id,
        "dawn.comment" | "dawn.uncomment" | "dawn.carets_line_ends" | "edit.comment_selection" | "edit.uncomment_selection"
    )
}

fn steps_label(count: usize) -> String {
    format!("{count} step{}", if count == 1 { "" } else { "s" })
}

impl HexApp {
    pub(super) fn dawn_macros_load(&mut self) {
        let Some(path) = file() else {
            return;
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let st = &mut self.dawn_state.macros;
        st.saved = items
            .iter()
            .filter_map(|item| {
                let name = item.get("name")?.as_str()?.to_owned();
                let steps: Vec<Step> = item.get("steps")?.as_array()?.iter().filter_map(step_from_json).collect();
                (!steps.is_empty()).then_some(Macro { name, steps })
            })
            .collect();
        st.counter = st.saved.len();
    }

    fn dawn_macros_save(&self) {
        let Some(path) = file() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let items: Vec<Value> = self
            .dawn_state
            .macros
            .saved
            .iter()
            .map(|m| json!({ "name": m.name, "steps": m.steps.iter().map(step_json).collect::<Vec<_>>() }))
            .collect();
        let _ = std::fs::write(path, Value::Array(items).to_string());
    }

    /// Whether Replay Last Macro has a macro to replay.
    pub(in crate::app) fn dawn_macro_can_replay(&self) -> bool {
        self.dawn_state.macros.recording.is_none() && !self.dawn_state.macros.saved.is_empty()
    }

    /// While recording, the typed text and editing keys of this frame become steps.
    pub(super) fn dawn_macro_record(&mut self, input: &InputState) {
        if self.dawn_state.macros.recording.is_none() || self.dawn_picker_open() || self.palette.is_some() {
            return;
        }
        let ctrl = input.modifiers.primary();
        let shift = input.down(Key::ShiftLeft) || input.down(Key::ShiftRight);
        let alt = input.down(Key::AltLeft) || input.down(Key::AltRight);
        if alt {
            return;
        }
        let steps = self.dawn_state.macros.recording.as_mut().expect("checked above");
        if steps.len() >= MAX_STEPS {
            return;
        }
        if !ctrl {
            let typed: String = input.text.chars().filter(|c| !c.is_control()).collect();
            if !typed.is_empty() {
                match steps.last_mut() {
                    Some(Step::Text(text)) => text.push_str(&typed),
                    _ => steps.push(Step::Text(typed)),
                }
            }
        }
        for (key, macro_key, _) in MacroKey::ALL {
            if input.pressed(key) {
                steps.push(Step::Key { key: macro_key, ctrl, shift });
            }
        }
    }

    /// A command ran: while recording, an editing one is a step.
    pub(super) fn dawn_macro_note_command(&mut self, cmd: &str) {
        if !replayable_command(cmd) {
            return;
        }
        if let Some(steps) = self.dawn_state.macros.recording.as_mut() {
            steps.push(Step::Command(cmd.to_owned()));
        }
    }

    /// `Ctrl+Shift+R`: start recording, or stop and keep what was recorded.
    pub(super) fn dawn_macro_toggle(&mut self) {
        let Some(steps) = self.dawn_state.macros.recording.take() else {
            self.dawn_state.macros.recording = Some(Vec::new());
            self.set_status(self.with_keys("Recording macro. Press {keys} to stop", "dawn.macro_toggle"), false);
            return;
        };
        if steps.is_empty() {
            self.set_status("Recording stopped, no input recorded", false);
            return;
        }
        let st = &mut self.dawn_state.macros;
        st.counter += 1;
        let count = steps.len();
        let name = format!("Macro {}", st.counter);
        st.saved.insert(0, Macro { name, steps });
        st.saved.truncate(KEEP);
        self.dawn_macros_save();
        self.set_status(format!("Macro recorded ({})", steps_label(count)), false);
    }

    /// Replay Last Macro, `times` times.
    pub(super) fn dawn_macro_replay(&mut self, times: usize) {
        if self.dawn_state.macros.recording.is_some() {
            self.set_status(self.with_keys("Stop recording first ({keys})", "dawn.macro_toggle"), false);
            return;
        }
        if self.dawn_state.macros.saved.is_empty() {
            self.set_status(self.with_keys("No macro recorded. Press {keys} to record one", "dawn.macro_toggle"), false);
            return;
        }
        self.dawn_macro_run(0, times);
    }

    /// Replay Saved Macro: the one at `index` of the list.
    pub(super) fn dawn_macro_replay_saved(&mut self, index: usize) {
        if self.dawn_state.macros.saved.get(index).is_some() {
            self.dawn_macro_run(index, 1);
        }
    }

    fn dawn_macro_run(&mut self, index: usize, times: usize) {
        let Some(mac) = self.dawn_state.macros.saved.get(index).cloned() else {
            return;
        };
        for _ in 0..times {
            for step in &mac.steps {
                match step {
                    Step::Command(id) => {
                        if !self.dawn_run_command(id) {
                            self.documents_run_command(id);
                        }
                    }
                    other => {
                        self.with_editor(|ed| {
                            if let Some(w) = ed.active_widget_mut().filter(|w| !w.read_only) {
                                apply(w, other);
                            }
                        });
                    }
                }
            }
        }
        self.mount_active_editor();
        self.after_direct_edit();
        self.set_status(format!("Replayed {}", mac.name), false);
    }

    /// List Macros: the recorded ones; choosing a row replays it.
    pub(super) fn dawn_macro_list(&mut self) {
        let rows: Vec<(Choice, DawnPick)> = self
            .dawn_state
            .macros
            .saved
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let mut choice = Choice::new("m", m.name.clone());
                choice.icon = "play".to_owned();
                choice.detail = steps_label(m.steps.len());
                (choice, DawnPick::Macro(i))
            })
            .collect();
        if rows.is_empty() {
            self.set_status(self.with_keys("No macro recorded. Press {keys} to record one", "dawn.macro_toggle"), false);
            return;
        }
        self.dawn_pick("Replay Saved Macro", rows);
    }
}

/// One step of a macro in the document of `w`.
fn apply(w: &mut horizon_ui::editor::CodeEditor, step: &Step) {
    match step {
        Step::Text(text) => w.insert_text(text),
        Step::Key { key, ctrl, shift } => match key {
            MacroKey::Enter => w.insert_text("\n"),
            MacroKey::Tab => w.insert_text("    "),
            MacroKey::Backspace if *ctrl => w.document_mut().delete_word(-1),
            MacroKey::Backspace => w.document_mut().backspace(),
            MacroKey::Delete if *ctrl => w.document_mut().delete_word(1),
            MacroKey::Delete => w.document_mut().delete(),
            MacroKey::Left if *ctrl => w.document_mut().move_word(-1, *shift),
            MacroKey::Left => w.document_mut().move_horizontally(-1, *shift),
            MacroKey::Right if *ctrl => w.document_mut().move_word(1, *shift),
            MacroKey::Right => w.document_mut().move_horizontally(1, *shift),
            MacroKey::Up => w.document_mut().move_vertically(-1, *shift),
            MacroKey::Down => w.document_mut().move_vertically(1, *shift),
            MacroKey::Home if *ctrl => w.document_mut().move_to_start(*shift),
            MacroKey::Home => w.document_mut().move_home(*shift),
            MacroKey::End if *ctrl => w.document_mut().move_to_end(*shift),
            MacroKey::End => w.document_mut().move_end(*shift),
        },
        Step::Command(_) => {}
    }
}
