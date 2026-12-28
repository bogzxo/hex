//! Run, Test and Terminal: programs, their debugger, the tasks of a project and its tests.

use horizon_ui::theme::Tone;

use super::row::{Row, does, line, opens, run};
use super::state::MenuState;
use super::{NO_FILE, NO_FOLDER};
use crate::bridge::AppAction;

pub(super) fn rows(state: &MenuState) -> Vec<Row> {
    let now = &state.run;
    let step = |label: &str, id: &str| run(label, id).off_unless(now.is_stopped, "nothing is paused");
    let in_folder = |row: Row| row.off_unless(state.folder.is_some(), NO_FOLDER);
    // A script alone runs without a folder too.
    let startable = |row: Row| row.off_unless(state.folder.is_some() || state.file.is_open, NO_FOLDER);
    let launch = now.launch.and_then(|at| now.launches.get(at)).map_or("", |(_, name)| name);
    let count = if now.breakpoints == 0 { String::new() } else { now.breakpoints.to_string() };
    let in_engine = |row: Row| row.only_if(state.scene.is_some()).off_unless(!now.game_runs, "it runs already");
    vec![
        in_engine(run("Play the Open Scene", "engine.run")),
        in_engine(run("Play the Game", "engine.run_game").named("Play the Game from Its First Scene")),
        line(),
        startable(run(if now.is_stopped { "Continue" } else { "Start Debugging" }, "debug.continue"))
            .off_unless(now.is_stopped || !now.is_debugging, "it runs already"),
        startable(run("Run Without Debugging", "run.without_debugging")),
        run("Stop", "debug.stop").named("Stop Debugging").off_unless(now.is_debugging || now.game_runs, "nothing runs"),
        run("Restart", "debug.restart").named("Restart Debugging").off_unless(now.is_debugging, "nothing is debugged"),
        opens("Launch Configuration", launches(state)).end(launch).off_unless(!now.launches.is_empty(), "nothing to start here"),
        line(),
        step("Step Over", "debug.step_over"),
        step("Step Into", "debug.step_into"),
        step("Step Out", "debug.step_out"),
        step("Run to Cursor", "debug.run_to_cursor"),
        line(),
        run("Toggle Breakpoint", "debug.toggle_breakpoint").off_unless(state.file.has_path, NO_FILE),
        opens("Breakpoints", breakpoints(state)).end(count),
        opens("Time Travel", time_travel(state)).only_if(now.can_time_travel),
        line(),
        in_folder(run("Build", "tasks.run_build_task").named("Run Build Task")),
        in_folder(run("Run Task...", "tasks.run_task")),
        in_folder(run("Configure Tasks...", "tasks.configure_tasks")),
        run("Publish...", "engine.publish_game").only_if(now.can_publish),
    ]
}

fn launches(state: &MenuState) -> Vec<Row> {
    let row = |(at, (id, name)): (usize, &(String, String))| {
        let action = AppAction::RunCommand(format!("run.select_target:{id}"));
        does(name.replace('&', "&&"), action).checked(state.run.launch == Some(at)).only_here()
    };
    state.run.launches.iter().enumerate().map(row).collect()
}

fn breakpoints(state: &MenuState) -> Vec<Row> {
    let here = |row: Row| row.off_unless(state.file.has_path, NO_FILE);
    let all = |row: Row| row.off_unless(state.run.breakpoints > 0, "none is set");
    vec![
        here(run("Add a Condition...", "debug.breakpoint.condition").named("Edit Breakpoint Condition...")),
        here(run("Enable or Disable", "debug.toggle_breakpoint_enabled").named("Enable or Disable Breakpoint")),
        line(),
        all(run("Enable All", "debug.enable_all_breakpoints").named("Enable All Breakpoints")),
        all(run("Disable All", "debug.disable_all_breakpoints").named("Disable All Breakpoints")),
        all(run("Remove All", "debug.remove_all_breakpoints").named("Remove All Breakpoints")),
    ]
}

fn time_travel(state: &MenuState) -> Vec<Row> {
    let paused = |row: Row, can| row.off_unless(can, "nothing is paused");
    vec![
        run("Show the Timeline", "debug.time_travel").named("Show or Hide Time Travel").checked(state.shows.time_travel),
        paused(run("Step Back", "debug.step_back"), state.run.can_go_back),
        paused(run("Reverse Continue", "debug.reverse_continue"), state.run.can_go_back),
        paused(run("Fix and Resume", "debug.fix_and_resume"), state.run.is_stopped),
        line(),
        run("Live Values in the Code", "hidl.toggle_live_values").named("Toggle Inline Live Values").checked(state.shows.live_values),
        run("Heatmap", "hidl.toggle_heatmap").named("Toggle Execution Heatmap").checked(state.shows.heatmap),
        line(),
        run("Record a Replay", "hidl.replay_record"),
        run("Verify a Replay", "hidl.replay_verify"),
    ]
}

pub(super) fn tests(state: &MenuState) -> Vec<Row> {
    let tests = &state.tests;
    let idle = |row: Row| row.off_unless(!tests.is_running, "tests are running");
    let here = |row: Row| idle(row.off_unless(state.file.has_path, NO_FILE));
    let failed = if tests.failed == 0 { String::new() } else { tests.failed.to_string() };
    vec![
        idle(run("Run All Tests", "test.run_all").off_unless(state.folder.is_some(), NO_FOLDER)),
        here(run("Run Tests Here", "test.run_here")),
        here(run("Debug Tests Here", "test.debug_here")),
        idle(run("Run Failed Tests", "test.run_failed").off_unless(tests.failed > 0, "none failed")).end_in(failed, Tone::Danger),
        idle(run("Run Again", "test.repeat").off_unless(tests.has_run, "none ran yet")),
        run("Stop Tests", "test.cancel").only_if(tests.is_running),
        line(),
        run("Show Tests", "test.explorer").only_here(),
        run("Look for Tests Again", "test.refresh").off_unless(state.folder.is_some(), NO_FOLDER),
    ]
}

pub(super) fn terminal(state: &MenuState) -> Vec<Row> {
    let open = |row: Row| row.off_unless(state.has_terminal, "no terminal is open");
    let shells = state.shells.iter().map(|(id, name)| {
        does(name.replace('&', "&&"), AppAction::RunCommand(format!("terminal.new_with_profile:{id}"))).only_here()
    });
    let knows_shells = !state.shells.is_empty();
    vec![
        does("New Terminal", AppAction::NewTerminal),
        opens("New Terminal with Profile", shells.collect()).only_if(knows_shells),
        run("New Terminal with Profile...", "terminal.new_with_profile").only_if(!knows_shells),
        open(run("Split Right", "terminal.split").named("Split Terminal")),
        open(run("Split Down", "terminal.split_down").named("Split Terminal Down")),
        line(),
        run("Run Selected Text", "terminal.run_selection").off_unless(state.file.is_open, NO_FILE),
        open(run("Copy Output of Last Command", "terminal.copy_output")),
        open(run("Previous Command", "terminal.previous_command").named("Go to Previous Command")),
        open(run("Next Command", "terminal.next_command").named("Go to Next Command")),
        line(),
        open(run("Clear", "terminal.clear").named("Clear Terminal")),
        open(run("Rename...", "terminal.rename_tab").named("Rename Terminal...")),
        open(run("Kill Terminal", "terminal.close_tab")),
    ]
}
