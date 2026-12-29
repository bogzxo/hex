//! What the widgets of the debugger ask for, and how it is done.

use std::path::PathBuf;

use crate::bridge::AppAction;
use crate::tools::Tools;
use crate::tools::debug::StopField;

/// Strongly typed actions emitted by [`DebugPanel`] for the app host to route to [`Tools`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugViewAction {
    ContinueOrPause,
    StepOver,
    StepIn,
    StepOut,
    Restart,
    Stop,
    ToggleHexLocals,
    SelectThread(i32),
    SelectFrame(usize),
    ToggleValue(i32),
    ToggleBreakpointEnabled {
        path: PathBuf,
        line: u32,
    },
    RemoveBreakpoint {
        path: PathBuf,
        line: u32,
    },
    /// Stop where this value changes.
    StopAtChanges {
        reference: i32,
        name: String,
    },
    IgnoreChanges(String),
    /// Stop at such exceptions or let them pass.
    SetExceptionFilter {
        id: String,
        on: bool,
    },
    RemoveWatch(usize),
    OpenLocation {
        path: PathBuf,
        line: usize,
        column: usize,
    },
    CopyCallStack,
    /// Ask what gave this value what it holds.
    AskWhy(String),
    /// Draw this value over time.
    PinValue(String),
    /// Back to the previous line (a HIDL session records its history).
    StepBack,
    /// Back to the previous breakpoint, or the start of the entry.
    ReverseContinue,
    /// Stop at the entry of a tick (`hidl/jumpToTick`).
    JumpToTick(u64),
    /// Swap the active editor's text into the session stopped on a fault (`hidl/fixAndResume`).
    FixAndResume,
    /// Answer the trapped call with a value and go on (`hidl/patch`).
    PatchFault(String),
    /// End the entry that trapped (`hidl/abandon`).
    AbandonEntry,
    AddWatch(String),
    EditWatch {
        index: usize,
        expression: String,
    },
    ClearWatches,
    /// The condition, the hit count or the message of a breakpoint. An empty text takes it away.
    SetStopField {
        path: PathBuf,
        line: u32,
        field: StopField,
        text: String,
    },
    EnableAllBreakpoints,
    DisableAllBreakpoints,
    RemoveAllBreakpoints,
    SetVariable {
        reference: i32,
        name: String,
        value: String,
    },
    /// A line typed into the debug console.
    SubmitConsole(String),
    ClearConsole,
}

/// Runs what the debug widgets asked for ([`DebugPanel`], the tools, the console, Time Travel, the
/// values pane) against the tools; whatever has to reach the app host (open a file, say
/// something in the status bar, run a command) is pushed to `app_out`.
pub fn apply_debug_actions(
    tools: &mut Tools,
    actions: Vec<DebugViewAction>,
    app_out: &mut Vec<AppAction>,
) {
    fn say(app_out: &mut Vec<AppAction>, text: impl Into<String>, is_error: bool) {
        app_out.push(AppAction::StatusMessage {
            text: text.into(),
            is_error,
        });
    }
    for act in actions {
        match act {
            DebugViewAction::ContinueOrPause => tools.debug.continue_or_pause(),
            DebugViewAction::StepOver => tools.debug.step_over(),
            DebugViewAction::StepIn => tools.debug.step_in(),
            DebugViewAction::StepOut => tools.debug.step_out(),
            // As with their keys: only the app can stop and start a game that is debugged.
            DebugViewAction::Restart => app_out.push(AppAction::RunCommand("debug.restart".to_owned())),
            DebugViewAction::Stop => app_out.push(AppAction::RunCommand("debug.stop".to_owned())),
            DebugViewAction::ToggleHexLocals => {
                let next = !tools.debug.hex_locals();
                tools.debug.set_hex_locals(next);
            }
            DebugViewAction::SelectThread(id) => {
                let _ = tools.debug.select_thread(id);
            }
            DebugViewAction::SelectFrame(idx) => {
                let _ = tools.debug.select_frame(idx);
                if let Some(loc) = tools.debug.active_location() {
                    app_out.push(AppAction::OpenFileAt {
                        path: loc.path,
                        line: loc.line,
                        column: loc.column,
                    });
                }
            }
            DebugViewAction::ToggleValue(reference) => tools.debug.toggle_value(reference),
            DebugViewAction::ToggleBreakpointEnabled { path, line } => {
                if let Some(bp) = tools.debug.breakpoint_at(&path, line) {
                    let next = !bp.enabled;
                    tools.debug.set_breakpoint_enabled(&path, line, next);
                }
            }
            DebugViewAction::RemoveBreakpoint { path, line } => {
                tools.debug.remove_breakpoint(&path, line);
            }
            DebugViewAction::StopAtChanges { reference, name } => {
                tools.debug.stop_at_changes(reference, &name);
            }
            DebugViewAction::IgnoreChanges(id) => tools.debug.ignore_changes(&id),
            DebugViewAction::SetExceptionFilter { id, on } => {
                if let Err(err) = tools.debug.set_exception_filter(&id, on) {
                    say(app_out, err, true);
                }
            }
            DebugViewAction::RemoveWatch(idx) => {
                tools.debug.remove_watch(idx);
            }
            DebugViewAction::OpenLocation { path, line, column } => {
                app_out.push(AppAction::OpenFileAt { path, line, column });
            }
            DebugViewAction::CopyCallStack => app_out.push(AppAction::RunCommand("debug.copy_call_stack".to_owned())),
            DebugViewAction::AskWhy(name) => {
                if let Err(why_not) = tools.debug.ask_why(&name) {
                    say(app_out, why_not, true);
                }
            }
            DebugViewAction::PinValue(name) => {
                if !tools.debug.pin_value(&name) {
                    say(app_out, format!("'{name}' is already pinned, or the maximum number of pins is reached."), false);
                }
            }
            DebugViewAction::StepBack => {
                if !tools.debug.step_back() {
                    let why = tools
                        .debug
                        .reverse_unavailable_reason()
                        .unwrap_or("this debugger doesn't support stepping back")
                        .to_owned();
                    say(app_out, why, true);
                }
            }
            DebugViewAction::ReverseContinue => {
                if !tools.debug.reverse_continue() {
                    let why = tools
                        .debug
                        .reverse_unavailable_reason()
                        .unwrap_or("this debugger doesn't support running back")
                        .to_owned();
                    say(app_out, why, true);
                }
            }
            DebugViewAction::JumpToTick(tick) => {
                if tools.debug.jump_to_tick(tick).is_none() {
                    say(app_out, "Going to a tick requires a HIDL debug session.", true);
                }
            }
            DebugViewAction::FixAndResume => {
                // the text to swap in is the editor's, which the host owns
                app_out.push(AppAction::RunCommand("debug.fix_and_resume".to_owned()));
            }
            DebugViewAction::PatchFault(expression) => {
                if let Err(err) = tools.debug.patch_fault(&expression) {
                    say(app_out, err, true);
                }
            }
            DebugViewAction::AbandonEntry => {
                if let Err(err) = tools.debug.abandon_entry() {
                    say(app_out, err, true);
                }
            }
            DebugViewAction::AddWatch(expression) => {
                let expression = expression.trim();
                if !expression.is_empty() {
                    tools.debug.add_watch(expression);
                }
            }
            DebugViewAction::EditWatch { index, expression } => {
                let expression = expression.trim().to_owned();
                if expression.is_empty() {
                    tools.debug.remove_watch(index);
                } else {
                    tools.debug.edit_watch(index, expression);
                }
            }
            DebugViewAction::ClearWatches => tools.debug.clear_watches(),
            DebugViewAction::SetStopField { path, line, field, text } => {
                if let Err(why_not) = field.set(&mut tools.debug, &path, line, &text) {
                    say(app_out, why_not, true);
                }
            }
            DebugViewAction::EnableAllBreakpoints => tools.debug.set_all_breakpoints_enabled(true),
            DebugViewAction::DisableAllBreakpoints => {
                tools.debug.set_all_breakpoints_enabled(false)
            }
            DebugViewAction::RemoveAllBreakpoints => tools.debug.remove_all_breakpoints(),
            DebugViewAction::SetVariable {
                reference,
                name,
                value,
            } => {
                if let Err(err) = tools.debug.set_variable(reference, &name, &value) {
                    say(app_out, err, true);
                }
            }
            DebugViewAction::SubmitConsole(line) => {
                let more = tools.debug.submit_console(&line, None);
                app_out.extend(more);
            }
            DebugViewAction::ClearConsole => tools.debug.console_mut().clear(),
        }
    }
}
