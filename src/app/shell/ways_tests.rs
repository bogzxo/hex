//! Every way from one workspace to another ends in the one that was asked for, whichever of them was made first.

use std::fs;

use super::modes::WorkspaceMode::{self, Agentic, Dawn, Dusk, Engine};
use crate::app::shortcut_tests::{app, with_a_file};
use crate::app::typing_tests::Window;
use crate::bridge::AppAction;

/// Each workspace after each other one.
const ROUND: [WorkspaceMode; 13] = [Dawn, Engine, Dawn, Agentic, Dawn, Dusk, Engine, Agentic, Engine, Dusk, Agentic, Dusk, Dawn];

/// Goes the whole round with a click on the tab, with the command of the tabs and with what the other commands of a workspace call.
pub(in crate::app) fn goes_everywhere(window: &mut Window) {
    let hex = app(window);
    hex.ensure_bottom_mounted();
    // Without a shell, which the terminal would start for itself.
    hex.terminal_with(|term| term.open_tab(None, None, false));
    for way in ["click", "command", "call"] {
        let mut from = None;
        for to in ROUND {
            match way {
                "click" => {
                    let hex = app(window);
                    let tab = hex.shell_mode_pill(to).expect("the tab");
                    let at = hex.ui.bounds(tab).expect("its place").center();
                    assert_eq!(hex.ui.hit_test(at), Some(tab), "{to:?}");
                    window.click(at.x, at.y);
                }
                "command" => app(window).dispatch(AppAction::RunCommand(command(to).to_owned())),
                _ => match to {
                    Dawn => app(window).shell_switch_mode(Dawn),
                    Engine => app(window).engine_enter(),
                    Agentic => app(window).agentic_set_active(true),
                    Dusk => app(window).dusk_enter(),
                },
            }
            for _ in 0..3 {
                window.frame();
            }
            is_shown(window, to, &format!("{way} from {from:?} to {to:?}"));
            from = Some(to);
        }
    }
}

fn command(to: WorkspaceMode) -> &'static str {
    match to {
        Dawn => "shell.mode.dawn",
        Engine => "engine.enter",
        Agentic => "shell.mode.agentic",
        Dusk => "dusk.enter",
    }
}

/// It is the only one that is on, its tab is marked, and its content is the only one in the window. The terminal is a panel of the code's.
fn is_shown(window: &mut Window, wanted: WorkspaceMode, how: &str) {
    let hex = app(window);
    let on = [hex.engine_active(), hex.agentic_is_active(), hex.dusk_active()];
    assert_eq!(on, [Engine, Agentic, Dusk].map(|one| one == wanted), "{how}: which are on");
    assert_eq!(hex.shell_workspace_mode(), wanted, "{how}: the marked tab");
    let seen = [hex.workbench_host, hex.engine_state_widget(), hex.agentic_state_widget()]
        .map(|view| view.is_some_and(|view| hex.ui.is_visible(view)));
    assert_eq!(seen, [matches!(wanted, Dawn | Dusk), wanted == Engine, wanted == Agentic], "{how}: what is in the window");
}

/// The view that was made last lies on top of the others, so both orders have to be right.
#[test]
fn every_way_to_a_workspace_shows_it() {
    for first in [Engine, Agentic] {
        let (mut window, folder) = with_a_file("ways");
        for to in [first, Dawn] {
            app(&mut window).shell_switch_mode(to);
            window.frame();
        }
        goes_everywhere(&mut window);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
