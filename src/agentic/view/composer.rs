//! What the composer offers: the model, the effort and what the agent may do, how a message is sent, and what waits for its turn.

use horizon_ui::ContextMenuEntry;
use horizon_ui::chat::{ChatButton, ChatComposer, ChatComposing, ChatLookUp};

use super::ViewSnapshot;
use crate::agentic::model::{PermissionMode, ProviderKind};

/// The ids of what the menu of the composer has of Hex.
pub(super) const OPEN_FILE: &str = "open-file";
pub(super) const FILE: &str = "file";

/// What the menu of the composer has besides Cut, Copy and Paste.
pub(super) fn offers() -> Vec<ContextMenuEntry> {
    vec![
        ContextMenuEntry::new(OPEN_FILE, "Add the Open File").with_separator_before(true),
        ContextMenuEntry::new(FILE, "Add a File\u{2026}"),
        ContextMenuEntry::new(ChatComposer::CLEAR, "Clear").with_separator_before(true),
    ]
}

fn button(name: impl Into<String>, tip: impl Into<String>) -> ChatButton {
    ChatButton { name: name.into(), tip: tip.into() }
}

/// A message goes into a turn that runs, or waits for its end. One to an agent goes to it or to its chat and never waits.
pub(super) const fn can_wait(snap: &ViewSnapshot) -> bool {
    snap.running && snap.agent.is_none()
}

pub(super) fn composing(snap: &ViewSnapshot) -> ChatComposing {
    let is_agent = snap.agent.is_some();
    let sends = if can_wait(snap) {
        vec![button("Send Now", "The agent hears it while it works (Enter)"), button("After This Turn", "It is sent when this turn is over (Ctrl+Enter)")]
    } else {
        vec![button("Send", if snap.running { "The agent hears it while it works (Enter)" } else { "Enter sends, Shift+Enter begins a new line" })]
    };
    let hint = match (is_agent, snap.has_commands) {
        (true, _) => "Write to this agent",
        (false, true) => "Write a message, @ for a file, a symbol or an entity, / for a command",
        (false, false) => "Write a message, @ for a file, a symbol or an entity",
    };
    ChatComposing {
        hint: hint.to_owned(),
        // What an agent may do and what does its work is up to its chat.
        choices: if is_agent { Vec::new() } else { choices(snap) },
        note: if is_agent { agent_may(snap.mode_value).to_owned() } else { String::new() },
        sends,
        waiting: snap.queued.clone(),
        waits_for: "After this turn".to_owned(),
        looks_up: vec![ChatLookUp { sign: '@', is_first: false }, ChatLookUp { sign: '/', is_first: true }],
    }
}

/// The three buttons at the left, in the order of [`super::menu::CHOICES`].
fn choices(snap: &ViewSnapshot) -> Vec<ChatButton> {
    // Without a chosen model it says at least whose it is.
    let is_unnamed = snap.model_value.is_empty() && snap.provider != ProviderKind::Local;
    let model = if is_unnamed { format!("{}, default model", snap.provider.title()) } else { snap.model_label.clone() };
    let effort = if snap.effort_index == 0 { "Default effort".to_owned() } else { format!("{} effort", snap.effort_label) };
    let mode = snap.mode_value;
    vec![
        button(model, "Which agent answers, and with which model"),
        button(effort, "How long it thinks before it answers"),
        button(mode.label(), format!("{}, {}", mode.label(), mode.says())),
    ]
}

/// What an agent may do, which is never more than its chat.
const fn agent_may(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Auto => "It may do what its chat may, and asks before it changes or runs something",
        PermissionMode::AcceptEdits => "It may do what its chat may, and asks before commands",
        PermissionMode::Judged => "It may do what its chat may. A model decides about its commands for you, and it can be wrong",
        PermissionMode::Plan => "It may do what its chat may, which is to read",
        PermissionMode::Bypass => "It may do what its chat may, and asks nobody",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_chat_that_works_has_messages_that_wait() {
        let names = |snap: &ViewSnapshot| composing(snap).sends.into_iter().map(|send| send.name).collect::<Vec<_>>();
        let chat = ViewSnapshot { running: true, ..ViewSnapshot::default() };
        assert_eq!(names(&chat), ["Send Now", "After This Turn"]);
        let agent = ViewSnapshot { agent: Some(true), ..chat };
        assert_eq!(names(&agent), ["Send"]);
        let has = composing(&agent);
        assert!(has.choices.is_empty() && has.note.starts_with("It may do what its chat may"));
        assert_eq!(names(&ViewSnapshot::default()), ["Send"]);
    }
}
