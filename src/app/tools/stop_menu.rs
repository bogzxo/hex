//! The menu of a line's breakpoint, on a right click where the breakpoints are drawn, and the box that takes the
//! condition, the message or the count of one.

use std::collections::HashMap;
use std::path::PathBuf;

use horizon::prelude::*;
use horizon::ui::commands::{MenuItemModel, MenuModel};
use horizon::ui::editor::CodeEditor;
use horizon::ui::{Action, WidgetId};
use horizon_text::TextPosition;

use crate::app::HexApp;
use crate::app::rename::RenamePrompt;
use crate::bridge::{AppAction, CommandDescriptor};
use crate::tools::debug::BreakpointSpec;

/// Before what a command does with a breakpoint. After it, and after a colon, comes the line; without one it is the
/// line of the caret.
const STOP: &str = "debug.breakpoint.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopField {
    Condition,
    Message,
    Count,
}

impl StopField {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "condition" => Self::Condition,
            "message" => Self::Message,
            "count" => Self::Count,
            _ => return None,
        })
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Condition => "Stops only when this is true, as in speed > 4",
            Self::Message => "Writes this instead of stopping, with {speed} as the value",
            Self::Count => "Stops the 5th time with 5, from then on with >=5, each 5th time with %5",
        }
    }

    fn text_in(self, stop: &BreakpointSpec) -> String {
        match self {
            Self::Condition => stop.condition.clone().unwrap_or_default(),
            Self::Message => stop.log_message.clone().unwrap_or_default(),
            Self::Count => stop.hit_condition.map(|count| count.to_string()).unwrap_or_default(),
        }
    }
}

/// The box that is open.
pub(in crate::app) struct StopPrompt {
    prompt: RenamePrompt,
    path: PathBuf,
    line: u32,
    field: StopField,
}

#[cfg(test)]
impl StopPrompt {
    pub(in crate::app) fn input(&self) -> WidgetId {
        self.prompt.input
    }
}

impl std::fmt::Debug for StopPrompt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StopPrompt({:?} of line {} in {})", self.field, self.line, self.path.display())
    }
}

pub(in crate::app) fn stop_commands() -> Vec<CommandDescriptor> {
    let command = |id: &'static str, label| CommandDescriptor {
        id,
        label,
        category: "Run",
        shortcut: "",
        action: AppAction::RunCommand(id.to_owned()),
    };
    vec![
        command("debug.breakpoint.condition", "Edit Breakpoint Condition..."),
        command("debug.breakpoint.message", "Edit Breakpoint Message..."),
        command("debug.breakpoint.count", "Edit Breakpoint Hit Count..."),
    ]
}

/// What the menu of a line has, by what is there already.
fn entries(stop: Option<&BreakpointSpec>, stopped: bool) -> Vec<Option<(&'static str, &'static str)>> {
    let mut entries = match stop {
        None => vec![
            Some(("Add Breakpoint", "toggle")),
            Some(("Add Conditional Breakpoint...", "condition")),
            Some(("Add Breakpoint That Writes a Message...", "message")),
        ],
        Some(stop) => vec![
            Some(("Remove Breakpoint", "toggle")),
            Some(if stop.enabled { ("Disable Breakpoint", "enable") } else { ("Enable Breakpoint", "enable") }),
            None,
            Some(("Edit Condition...", "condition")),
            Some(("Edit Message...", "message")),
            Some(("Edit Hit Count...", "count")),
        ],
    };
    if stopped {
        entries.extend([None, Some(("Run to This Line", "run_to"))]);
    }
    entries
}

impl HexApp {
    /// The menu for the breakpoint strip under `at`, `None` where the code or something else is.
    pub(in crate::app) fn stop_menu_at(&mut self, at: Vec2) -> Option<(MenuModel, HashMap<u64, AppAction>)> {
        let slot = self.editor_slot?;
        let line = self.read_center_ui(|ui| ui.get::<CodeEditor>(slot)?.breakpoint_line_at(at)).flatten()?;
        let path = self.editor.active_path()?.to_path_buf();
        let debug = &self.tools.debug;
        let stop = debug.breakpoint_at(&path, line as u32);
        let mut model = MenuModel::new("Breakpoint");
        let mut actions = HashMap::new();
        for (id, entry) in (1..).zip(entries(stop, debug.is_stopped())) {
            let Some((label, does)) = entry else {
                model.add_separator();
                continue;
            };
            let mut item = MenuItemModel::action(id, label);
            if does == "toggle" {
                item.shortcut = "F9".to_owned();
            }
            model.add_item(item);
            actions.insert(id, AppAction::RunCommand(format!("{STOP}{does}:{line}")));
        }
        Some((model, actions))
    }

    pub(super) fn stop_run_command(&mut self, cmd: &str) -> bool {
        let Some(does) = cmd.strip_prefix(STOP) else {
            return false;
        };
        let (does, line) = match does.split_once(':') {
            Some((does, line)) => (does, line.parse::<u32>().ok()),
            None => (does, None),
        };
        let at = self.active_location();
        self.mount_active_editor();
        let Some(at) = at else {
            self.set_status("Open a file to put breakpoints in it", true);
            return true;
        };
        let line = line.unwrap_or(at.line as u32);
        let debug = &mut self.tools.debug;
        match does {
            "toggle" => _ = debug.toggle_breakpoint(&at.path, line),
            "enable" => {
                let on = debug.breakpoint_at(&at.path, line).is_some_and(|stop| !stop.enabled);
                debug.set_breakpoint_enabled(&at.path, line, on);
            }
            "run_to" => _ = debug.run_to_cursor(&at.path, line),
            field => match StopField::of(field) {
                Some(field) => self.stop_open_prompt(at.path, line, field),
                None => return false,
            },
        }
        self.stop_was_changed();
        true
    }

    fn stop_was_changed(&mut self) {
        self.tools_state.last_gutter_path = None;
        self.tools_sync_active_editor_gutter();
        self.tools_state.debug_panel_dirty = true;
    }

    fn stop_open_prompt(&mut self, path: PathBuf, line: u32, field: StopField) {
        let start = |code: &CodeEditor| {
            let text = code.document().line_at(line as usize);
            code.place_of(TextPosition::new(line as usize, text.len() - text.trim_start().len()))
        };
        let place = self.with_mounted_editor(|code| start(code)).flatten();
        let Some(place) = place else {
            self.set_status("The line has to be on the screen", true);
            return;
        };
        let stop = self.tools.debug.breakpoint_at(&path, line);
        let text = stop.map(|stop| field.text_in(stop)).unwrap_or_default();
        let prompt = self.rename_open(text, place);
        self.rename_set_hint(&prompt, field.hint());
        self.tools_state.stop_prompt = Some(StopPrompt { prompt, path, line, field });
    }

    /// Takes what the box says. True when `widget` is a part of it.
    pub(in crate::app) fn stop_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let open = self.tools_state.stop_prompt.as_ref();
        if !open.is_some_and(|open| widget == open.prompt.card || widget == open.prompt.input) {
            return false;
        }
        let text = match action {
            Action::Submitted(text) => Some(text.trim().to_owned()),
            Action::Custom(name) if name == "dismiss" => None,
            _ => return true,
        };
        if let Some(open) = self.tools_state.stop_prompt.take() {
            self.ui.remove(open.prompt.card);
            match open.prompt.previous_focus {
                Some(id) => self.ui.set_keyboard_focus(Some(id)),
                None => self.focus_editor_slot(),
            }
            if let Some(text) = text {
                self.stop_take_text(&open, &text);
            }
        }
        true
    }

    fn stop_take_text(&mut self, open: &StopPrompt, text: &str) {
        let (path, line) = (open.path.as_path(), open.line);
        let debug = &mut self.tools.debug;
        let count = crate::tools::debug::parse_hit_condition(text);
        if let (StopField::Count, Err(why_not)) = (open.field, &count) {
            let why_not = why_not.clone();
            self.set_status(why_not, true);
            return;
        }
        if debug.breakpoint_at(path, line).is_none() {
            if text.is_empty() {
                return;
            }
            debug.toggle_breakpoint(path, line);
        }
        let given = (!text.is_empty()).then(|| text.to_owned());
        match open.field {
            StopField::Condition => _ = debug.set_breakpoint_condition(path, line, given),
            StopField::Message => _ = debug.set_breakpoint_log_message(path, line, given),
            StopField::Count => _ = debug.set_breakpoint_hit_condition(path, line, count.ok().flatten()),
        }
        self.stop_was_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_of_a_line_has_what_fits_its_breakpoint() {
        let labels = |stop: Option<&BreakpointSpec>, stopped| -> Vec<&str> {
            entries(stop, stopped).into_iter().flatten().map(|(label, _)| label).collect()
        };
        assert_eq!(labels(None, false)[0], "Add Breakpoint");
        assert!(!labels(None, false).contains(&"Run to This Line"));
        let mut stop = BreakpointSpec::new("a.hor".into(), 3);
        assert!(labels(Some(&stop), true).contains(&"Run to This Line"));
        assert!(labels(Some(&stop), true).contains(&"Disable Breakpoint"));
        stop.enabled = false;
        assert!(labels(Some(&stop), false).contains(&"Enable Breakpoint"));
    }
}
