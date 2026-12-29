//! Agents and Help.

use super::row::{Row, head, line, run};
use super::state::{MenuState, Workspace};
use crate::agentic::model::Side;

pub(super) fn rows(state: &MenuState) -> Vec<Row> {
    let agents = &state.agents;
    let on = |row: Row| row.off_unless(!agents.is_off, "agents are disabled");
    let is_here = state.workspace == Workspace::Agentic;
    let show = on(run(if is_here { "Show Code" } else { "Show Agents" }, "agentic.toggle").named("Show Agents or Code"));
    let connect = on(run("Connect External Agent...", "agentic.connect").named("Connect External Agent (MCP)"));
    let skills = on(run("Add Agent Skills to Project", "agentic.add_skills")).off_unless(state.folder.is_some(), "no folder is open");
    if !agents.is_off && !agents.is_set_up && !agents.has_chats {
        return vec![head("No agents configured"), show, connect, skills];
    }
    let chat = |row: Row| on(row).off_unless(agents.has_chats, "no chats");
    let tab = |label: &str, side: Side| on(run(label, side.command())).checked(is_here && agents.side == side);
    vec![
        show,
        on(run("New Chat", "agents.new")),
        line(),
        chat(run("Next Chat Awaiting Input", "agentic.next_needing_me")),
        chat(run("Next Chat", "agentic.next")),
        chat(run("Previous Chat", "agentic.previous")),
        chat(run("Parent Chat", "agentic.parent").named("Go to Parent Chat")),
        chat(run("Stop", "agentic.stop")).off_unless(agents.is_running, "no agent running"),
        line(),
        on(run("Focus Message Input", "agentic.write")),
        tab("Changes", Side::Changes),
        tab("Plan", Side::Plan),
        tab("Agents of This Chat", Side::Agents),
        line(),
        connect,
        skills,
    ]
}

pub(super) fn help(state: &MenuState) -> Vec<Row> {
    let mut rows = vec![
        run("Guide", "help.guide").named("Getting Started with Hex"),
        run("HIDL Reference", "help.hidl"),
        run("Keyboard Shortcuts", "open_shortcuts").only_here(),
        line(),
        run("Release Notes", "help.release_notes"),
        line(),
        run("Check for Updates", "help.check_updates"),
    ];
    if state.has_installer {
        rows.push(run("Modules and Updates...", "help.modules"));
    }
    rows.push(run("About Hex", "help.about"));
    rows
}
