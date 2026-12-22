//! Clipboard history (C# `DawnScene.MacrosAndClipboard`): what was copied or cut in the editor is
//! kept, newest first; `Ctrl+Shift+V` lists it and pastes the row that is chosen. Entries can be
//! pinned, and pinned ones outlive the run (`clips.json` in the Rust Hex data folder).

use horizon::ui::commands::Choice;
use horizon_input::{InputState, Key};
use serde_json::{Value, json};

use super::super::HexApp;
use super::{DawnPick, data_folder};

/// How many entries are kept (pinned ones do not count).
const KEEP: usize = 50;
/// Longest text kept, in bytes: a whole file copied by accident is not worth keeping.
const MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Clip {
    text: String,
    pinned: bool,
}

/// The history, newest first.
#[derive(Default)]
pub(super) struct ClipState {
    clips: Vec<Clip>,
}

fn file() -> Option<std::path::PathBuf> {
    Some(data_folder("")?.join("clips.json"))
}

/// One line of a clip for a list row: first non-blank line, cut at 80 characters.
fn row_text(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let shown: String = line.chars().take(80).collect();
    let more = text.lines().filter(|l| !l.trim().is_empty()).count() > 1;
    match (line.chars().count() > 80, more) {
        (true, _) | (_, true) => format!("{shown}…"),
        _ => shown,
    }
}

impl HexApp {
    /// Pinned entries of the last run.
    pub(super) fn dawn_clips_load(&mut self) {
        let Some(path) = file() else {
            return;
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let mut loaded: Vec<Clip> = items
            .iter()
            .filter_map(|item| item.as_str())
            .map(|text| Clip {
                text: text.to_owned(),
                pinned: true,
            })
            .collect();
        // Copies made before the file was read stay in front.
        loaded.retain(|c| !self.dawn_state.clips.clips.iter().any(|k| k.text == c.text));
        self.dawn_state.clips.clips.extend(loaded);
    }

    fn dawn_clips_save(&self) {
        let Some(path) = file() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let items: Vec<Value> = self
            .dawn_state
            .clips
            .clips
            .iter()
            .filter(|c| c.pinned)
            .map(|c| json!(c.text))
            .collect();
        let _ = std::fs::write(path, Value::Array(items).to_string());
    }

    /// A copy or cut in the editor this frame (`Ctrl+C`, `Ctrl+X`, `Ctrl+Insert`, `Shift+Delete`)
    /// puts the selection in the history. Read before the editor handles the key, as a cut removes it.
    pub(super) fn dawn_clips_capture(&mut self, input: &InputState) {
        let ctrl = input.down(Key::ControlLeft) || input.down(Key::ControlRight);
        let shift = input.down(Key::ShiftLeft) || input.down(Key::ShiftRight);
        let alt = input.down(Key::AltLeft) || input.down(Key::AltRight);
        let copy = (ctrl && !shift && !alt && (input.pressed(Key::C) || input.pressed(Key::X) || input.pressed(Key::Insert)))
            || (shift && !ctrl && !alt && input.pressed(Key::Delete));
        if !copy || self.dawn_picker_open() || self.palette.is_some() {
            return;
        }
        let text = self.with_editor(|ed| ed.selected_text());
        self.mount_active_editor();
        if text.is_empty() || text.len() > MAX_BYTES {
            return;
        }
        let clips = &mut self.dawn_state.clips.clips;
        let pinned = clips.iter().find(|c| c.text == text).is_some_and(|c| c.pinned);
        clips.retain(|c| c.text != text);
        clips.insert(0, Clip { text, pinned });
        let mut unpinned = 0;
        clips.retain(|c| {
            if c.pinned {
                return true;
            }
            unpinned += 1;
            unpinned <= KEEP
        });
        if pinned {
            self.dawn_clips_save();
        }
    }

    /// `Ctrl+Shift+V`: the history as a list; choosing a row pastes it. `pin` lists it for pinning.
    pub(super) fn dawn_clipboard_history(&mut self, pin: bool) {
        if self.dawn_state.clips.clips.is_empty() {
            self.set_status("The clipboard history is empty (copy something first)", false);
            return;
        }
        let rows: Vec<(Choice, DawnPick)> = self
            .dawn_state
            .clips
            .clips
            .iter()
            .enumerate()
            .map(|(i, clip)| {
                let mut choice = Choice::new("c", row_text(&clip.text));
                choice.icon = if clip.pinned { "pin" } else { "clipboard" }.to_owned();
                let lines = clip.text.lines().count().max(1);
                choice.detail = format!("{} line{}", lines, if lines == 1 { "" } else { "s" });
                if clip.pinned {
                    choice.quiet = "pinned".to_owned();
                }
                (choice, if pin { DawnPick::ClipPin(i) } else { DawnPick::ClipPaste(i) })
            })
            .collect();
        self.dawn_pick(if pin { "Pin or Unpin a Copy" } else { "Clipboard History" }, rows);
    }

    /// Pastes entry `index` at the caret.
    pub(super) fn dawn_clipboard_paste(&mut self, index: usize) {
        let Some(text) = self.dawn_state.clips.clips.get(index).map(|c| c.text.clone()) else {
            return;
        };
        self.with_editor(|ed| ed.paste_text(&text));
        self.mount_active_editor();
        self.after_direct_edit();
        self.focus_editor_slot();
    }

    /// Pins entry `index`, or unpins it when it is pinned.
    pub(super) fn dawn_clipboard_pin(&mut self, index: usize) {
        let Some(clip) = self.dawn_state.clips.clips.get_mut(index) else {
            return;
        };
        clip.pinned = !clip.pinned;
        let message = if clip.pinned { "Copy pinned" } else { "Copy unpinned" };
        self.dawn_clips_save();
        self.set_status(message, false);
    }

    /// Clear Clipboard History: everything, pinned ones too.
    pub(super) fn dawn_clipboard_clear(&mut self) {
        let removed = self.dawn_state.clips.clips.len();
        self.dawn_state.clips.clips.clear();
        self.dawn_clips_save();
        self.set_status(format!("Cleared {removed} copies from the history"), false);
    }
}
