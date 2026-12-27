//! Agents and Help.

use super::row::{Row, head, line, run};
use super::state::{MenuState, Workspace};
use crate::agentic::model::Stage;

pub(super) fn rows(state: &MenuState) -> Vec<Row> {
    let agents = &state.agents;
    let on = |row: Row| row.off_unless(!agents.is_off, "off for this run");
    let is_here = state.workspace == Workspace::Agentic;
    let show = on(run(if is_here { "Show Code" } else { "Show Agents" }, "agentic.toggle").named("Show Agents or Code"));
    let connect = run("Connect Another Program...", "agentic.connect").named("Show How to Connect Claude Code (MCP)");
    if !agents.is_off && !agents.is_set_up && !agents.has_chats {
        return vec![head("No agent is set up yet"), show, connect];
    }
    let chat = |row: Row| on(row).off_unless(agents.has_chats, "no chats yet");
    let stage = |label: &str, id: &str, stage| on(run(label, id)).checked(is_here && agents.stage == stage);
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
        stage("Chat", "agentic.stage_chat", Stage::Chat),
        stage("Inbox", "agentic.stage_inbox", Stage::Inbox),
        stage("Changes", "agentic.stage_changes", Stage::Changes),
        stage("Plan", "agentic.stage_plan", Stage::Plan),
        line(),
        connect,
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
        run("About Hex", "help.about"),
    ]
}
