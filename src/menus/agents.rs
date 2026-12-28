//! Agents and Help.

use super::row::{Row, head, line, run};
use super::state::{MenuState, Workspace};
use crate::agentic::model::Side;

pub(super) fn rows(state: &MenuState) -> Vec<Row> {
    let agents = &state.agents;
    let on = |row: Row| row.off_unless(!agents.is_off, "agents are off");
    let is_here = state.workspace == Workspace::Agentic;
    let show = on(run(if is_here { "Show Code" } else { "Show Agents" }, "agentic.toggle").named("Show Agents or Code"));
    let connect = on(run("Connect Another Program...", "agentic.connect").named("Show How to Connect Claude Code (MCP)"));
    let skills = on(run("Add Agent Skills to Project", "agentic.add_skills")).off_unless(state.folder.is_some(), "no folder is open");
    if !agents.is_off && !agents.is_set_up && !agents.has_chats {
        return vec![head("No agent is set up yet"), show, connect, skills];
    }
    let chat = |row: Row| on(row).off_unless(agents.has_chats, "no chats yet");
    let tab = |label: &str, side: Side| on(run(label, side.command())).checked(is_here && agents.side == side);
    vec![
        show,
        on(run("New Chat", "agents.new")),
        line(),
        chat(run("Next Chat That Needs Me", "agentic.next_needing_me")),
        chat(run("Next Chat", "agentic.next")),
        chat(run("Previous Chat", "agentic.previous")),
        chat(run("Parent Chat", "agentic.parent").named("Go to Parent Chat")),
        chat(run("Stop", "agentic.stop")).off_unless(agents.is_running, "nothing runs"),
        line(),
        on(run("Write to the Agent", "agentic.write")),
        tab("Changes", Side::Changes),
        tab("Plan", Side::Plan),
        tab("Agents of This Chat", Side::Agents),
        line(),
        connect,
        skills,
    ]
}

pub(super) fn help() -> Vec<Row> {
    vec![
        run("Guide", "help.guide").named("Getting Started with Hex"),
        run("HIDL Reference", "help.hidl"),
        run("Keyboard Shortcuts", "open_shortcuts").only_here(),
        line(),
        run("New in Hex", "help.release_notes"),
        line(),
        run("Check for Updates", "help.check_updates"),
        run("Modules and Updates...", "help.modules"),
        run("About Hex", "help.about"),
    ]
}
