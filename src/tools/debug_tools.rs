//! The tools for a program that is debugged. They stand in the row of the tabs, in the place of Run.

use horizon_ui::controls::Tool;
use horizon_ui::look::{Icon, Variant};
use horizon_ui::theme::Tone;

use super::debug_panel::{DebugViewAction, apply_debug_actions};
use crate::bridge::AppAction;
use crate::tools::Tools;
use crate::tools::debug::DapState;

const HEAT: &str = "hidl.toggle_heatmap";

/// The tools for the program as it is now, none while nothing is debugged. `keys` has the keys of a command, as somebody set
/// them or else the usual ones. In a narrow row the first one is an icon like the others.
pub fn debug_tools(tools: &Tools, is_heat_on: bool, is_narrow: bool, keys: &dyn Fn(&str, &str) -> String) -> Vec<Tool> {
    let debug = &tools.debug;
    if !debug.is_debugging() {
        return Vec::new();
    }
    let is_stopped = debug.is_stopped();
    let tool = |id: &str, icon: Icon, name: &str, usual: &str| {
        let keys = keys(id, usual);
        let tip = if keys.is_empty() { name.to_owned() } else { format!("{name} ({keys})") };
        Tool::new(id, "").with_icon(Some(icon)).with_tip(tip)
    };
    let mut first = if is_stopped || debug.is_held_game() {
        let go = tool("debug.continue", Icon::CONTINUE, "Continue", "F5").with_variant(Variant::Go);
        Tool { text: "Continue".to_owned(), keys: keys("debug.continue", "F5"), ..go }
    } else {
        let why_not = if debug.state() == Some(DapState::Running) { "" } else { "The program is about to start" };
        let pause = tool("debug.pause", Icon::PAUSE, "Pause", "").with_variant(Variant::Secondary).off_because(why_not);
        Tool { text: "Pause".to_owned(), ..pause }
    };
    if is_narrow {
        first.text.clear();
        first.keys.clear();
    }
    let runs = if is_stopped { "" } else { "The program runs. It has to stop at a line first" };
    let mut row = vec![
        first,
        tool("debug.step_over", Icon::STEP, "Step Over", "F10").off_because(runs),
        tool("debug.step_into", Icon::STEP_INTO, "Step Into", "F11").off_because(runs),
        tool("debug.step_out", Icon::STEP_OUT, "Step Out", "Shift+F11").off_because(runs),
    ];
    // Few debuggers can go back in time.
    if debug.is_hidl() || debug.can_step_back() {
        let why_not = if is_stopped { debug.reverse_unavailable_reason().unwrap_or("There is nothing before this") } else { runs };
        let back = |tool: Tool, can: bool| tool.off_because(if can { "" } else { why_not });
        let step = tool("debug.step_back", Icon::BACK, "Step Back", "Alt+F10").apart();
        let reverse = tool("debug.reverse_continue", Icon::REVERSE, "Run Back to the Last Stop", "Alt+F5");
        row.extend([back(step, debug.can_step_back()), back(reverse, debug.can_reverse_continue())]);
    }
    let shows_heat = debug.is_hidl() || is_heat_on;
    if shows_heat {
        row.push(tool(HEAT, Icon::HEAT, "How Often Each Line Ran", "F7").chosen(is_heat_on).apart());
    }
    let again = tool("debug.restart", Icon::AGAIN, "Restart", "Ctrl+Shift+F5");
    row.extend([
        if shows_heat { again } else { again.apart() },
        tool("debug.stop", Icon::STOP, "Stop", "Shift+F5").with_tone(Tone::Danger),
    ]);
    row
}

/// Does what a tool is for, and answers with what the app has to do.
pub fn use_debug_tool(id: &str, tools: &mut Tools) -> Vec<AppAction> {
    let action = match id {
        // A game that is held at no line of a script goes on and back as well, which its debugger knows nothing of.
        "debug.continue" | "debug.pause" => DebugViewAction::ContinueOrPause,
        "debug.step_over" => DebugViewAction::StepOver,
        "debug.step_into" => DebugViewAction::StepIn,
        "debug.step_out" => DebugViewAction::StepOut,
        "debug.step_back" => DebugViewAction::StepBack,
        "debug.reverse_continue" => DebugViewAction::ReverseContinue,
        "debug.restart" => DebugViewAction::Restart,
        "debug.stop" => DebugViewAction::Stop,
        other => return vec![AppAction::RunCommand(other.to_owned())],
    };
    let mut out = Vec::new();
    apply_debug_actions(tools, vec![action], &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ribbon::GameTime;

    fn usual(_: &str, usual: &str) -> String {
        usual.to_owned()
    }

    #[test]
    fn a_held_game_can_go_back_and_on() {
        let mut tools = Tools::new();
        assert_eq!(debug_tools(&tools, true, false, &usual), Vec::new());
        // With an input that ends at once the session would be over at some moment of the test.
        let _connection = tools.debug.attach_silent_game();
        let is_on = |tools: &Tools, id: &str| {
            debug_tools(tools, false, false, &usual).iter().any(|tool| tool.id == id && !tool.is_off)
        };
        assert!(!is_on(&tools, "debug.step_back") && !is_on(&tools, "debug.continue"));
        tools.debug.ribbon_mut().set_game(Some(GameTime { oldest: 1, tick: 9, is_held: true }));
        assert!(is_on(&tools, "debug.step_back") && is_on(&tools, "debug.continue"));
        assert!(!is_on(&tools, "debug.reverse_continue") && !is_on(&tools, "debug.step_over"), "its debugger holds nothing");

        for id in ["debug.step_back", "debug.continue"] {
            assert_eq!(use_debug_tool(id, &mut tools), Vec::new());
        }
        assert_eq!(tools.debug.ribbon_mut().take_engine_target(), Some(8));
        assert!(tools.debug.ribbon_mut().take_goes_on());
    }

    #[test]
    fn the_first_tool_says_its_name_where_there_is_room() {
        let mut tools = Tools::new();
        let _connection = tools.debug.attach_silent_game();
        tools.debug.ribbon_mut().set_game(Some(GameTime { oldest: 1, tick: 9, is_held: true }));
        let first = |is_narrow| debug_tools(&tools, false, is_narrow, &usual).swap_remove(0);
        assert_eq!((&*first(false).text, &*first(false).keys), ("Continue", "F5"));
        assert_eq!((&*first(true).text, &*first(true).tip), ("", "Continue (F5)"));
    }
}
