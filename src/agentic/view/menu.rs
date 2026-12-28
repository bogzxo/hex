//! The menus of the workspace: the model, the effort and what a chat may do at the composer, what can be done with a chat, an
//! agent or several of them, and with something that was said.

use horizon_ui::chat::{ChatList, ChatPart};
use horizon_ui::menus::MenuEntries;

use super::messages::Said;
use super::{AgenticEvent, ViewChat, ViewSnapshot};
use crate::agentic::model::{PermissionMode, ProviderKind};

/// The buttons of the composer that open one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    /// Which agent, and which of its models.
    Model,
    Effort,
    Mode,
}

/// In the order of the buttons.
pub(super) const CHOICES: [Menu; 3] = [Menu::Model, Menu::Effort, Menu::Mode];

/// What an entry does.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Says(AgenticEvent),
    /// Lets the person type another name.
    Rename(u64),
    /// Shows a chat, and what is typed goes there.
    Write(u64),
    /// Opens or folds the agents below a chat.
    Fold(u64, bool),
    /// Something with an entry of this chat. Its text is only taken once that is chosen.
    Of { chat: Option<u64>, entry: usize, does: Does },
}

/// What can be done with something that was said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    CopyText,
    CopyMarkdown,
    Quote,
    Retry,
    /// With the code of this block.
    CopyCode(usize),
    InsertCode(usize),
}

/// What a menu for several chats knows of them: why nothing can be stopped, copied or removed, if that is so.
struct Several {
    stop: Option<&'static str>,
    copy: Option<&'static str>,
    remove: Option<&'static str>,
}

fn several(chats: &[&ViewChat]) -> Several {
    let because = |is_so: bool, why: &'static str| is_so.then_some(why);
    Several {
        stop: because(!chats.iter().any(|chat| chat.running), "none is at work"),
        copy: because(!chats.iter().any(|chat| chat.has_answer), "none is there yet"),
        remove: because(chats.iter().any(|chat| chat.running && chat.row.of.is_some()), "one is at work"),
    }
}

/// One more entry, which can't be picked if there is a reason.
fn add(menu: &mut MenuEntries<Pick>, name: &str, pick: Pick, keys: &str, why_not: Option<&str>) {
    let entry = menu.add(name, pick);
    keys.clone_into(&mut entry.shortcut);
    if let Some(why) = why_not {
        entry.off_because(why);
    }
}

/// One of several of which one is chosen, with a few words behind it.
fn put(menu: &mut MenuEntries<Pick>, name: &str, event: AgenticEvent, says: &str, is_chosen: bool) {
    let entry = menu.add(name, Pick::Says(event));
    says.clone_into(&mut entry.shortcut);
    entry.checked = is_chosen;
}

fn chat_of(snap: &ViewSnapshot, id: u64) -> Option<&ViewChat> {
    snap.chats.iter().find(|chat| chat.row.id == id)
}

/// Whether somebody who works for `id` is at work, and `None` if nobody works for it.
fn agents_work(snap: &ViewSnapshot, id: u64) -> Option<bool> {
    let mut found = None;
    let mut above = vec![id];
    // Each stands after the one it works for.
    for chat in &snap.chats {
        if chat.row.of.is_some_and(|of| above.contains(&of)) {
            above.push(chat.row.id);
            found = Some(found.unwrap_or(false) || chat.running);
        }
    }
    found
}

/// What can be done with one chat or agent. An entry that can't be picked says why.
fn of_chat(snap: &ViewSnapshot, list: &ChatList, chat: &ViewChat) -> MenuEntries<Pick> {
    let id = chat.row.id;
    let agents = agents_work(snap, id);
    let is_agent = chat.row.of.is_some();
    let unless = |is_so: bool, why: &'static str| (!is_so).then_some(why);
    let says = Pick::Says;
    let mut menu = MenuEntries::new();
    add(&mut menu, "Open", says(AgenticEvent::SelectChat(id)), "Enter", None);
    add(&mut menu, "Send a Message\u{2026}", Pick::Write(id), "", None);
    add(&mut menu, "Stop", says(AgenticEvent::StopChats(vec![id])), "", unless(chat.running, if is_agent { "is over" } else { "isn't at work" }));
    if let Some(works) = agents {
        add(&mut menu, "Stop All Agents", says(AgenticEvent::StopAgents(id)), "", unless(works, "none is at work"));
    }
    if is_agent {
        add(&mut menu, "Try Again", says(AgenticEvent::TryAgain(id)), "", unless(!chat.running, "is at work"));
    }
    menu.add_separator();
    let [show, undo] = if agents.is_some() { ["Show Changes of All", "Undo Changes of All\u{2026}"] } else { ["Show Its Changes", "Undo Its Changes\u{2026}"] };
    add(&mut menu, show, says(AgenticEvent::ShowChanges(id)), "", unless(chat.has_changes, "has none"));
    add(&mut menu, undo, says(AgenticEvent::UndoChat(id)), "", unless(chat.has_changes, "has none"));
    if is_agent {
        add(&mut menu, "Copy Its Answer", says(AgenticEvent::CopyAnswers(vec![id])), "", unless(chat.has_answer, "not there yet"));
        add(&mut menu, "Copy Its Task", says(AgenticEvent::CopyTask(id)), "", None);
    } else {
        add(&mut menu, "Copy Transcript as Markdown", says(AgenticEvent::CopyTranscript(id)), "", unless(chat.has_messages, "is empty"));
    }
    menu.add_separator();
    add(&mut menu, "Rename\u{2026}", Pick::Rename(id), "F2", None);
    if agents.is_some() {
        let is_open = list.is_open(id);
        add(&mut menu, if is_open { "Fold Its Agents" } else { "Unfold Its Agents" }, Pick::Fold(id, !is_open), if is_open { "Left" } else { "Right" }, None);
    }
    if let Some(of) = chat.row.of {
        add(&mut menu, "Go to Parent", says(AgenticEvent::SelectChat(of)), "Left", None);
        add(&mut menu, "Turn into a Chat of Its Own", says(AgenticEvent::DuplicateChat(id)), "", None);
        menu.add_separator();
        add(&mut menu, "Remove from the List", says(AgenticEvent::CloseChats(vec![id])), "Delete", unless(!chat.running, "is at work"));
    } else {
        add(&mut menu, "Duplicate Chat", says(AgenticEvent::DuplicateChat(id)), "", None);
        menu.add_separator();
        let why = if chat.has_messages { "is at work" } else { "is empty" };
        add(&mut menu, "Clear Chat Messages", says(AgenticEvent::ClearChat(id)), "", unless(chat.has_messages && !chat.running, why));
        add(&mut menu, "Delete Chat", says(AgenticEvent::CloseChats(vec![id])), "Delete", None);
    }
    menu
}

/// What can be done with all that are chosen in the list.
fn of_several(snap: &ViewSnapshot, ids: &[u64]) -> MenuEntries<Pick> {
    let chats: Vec<&ViewChat> = ids.iter().filter_map(|id| chat_of(snap, *id)).collect();
    let can = several(&chats);
    let are_agents = chats.iter().all(|chat| chat.row.of.is_some());
    let mut menu = MenuEntries::new();
    add(&mut menu, "Stop", Pick::Says(AgenticEvent::StopChats(ids.to_vec())), "", can.stop);
    add(&mut menu, "Copy Their Answers", Pick::Says(AgenticEvent::CopyAnswers(ids.to_vec())), "", can.copy);
    menu.add_separator();
    add(&mut menu, if are_agents { "Remove from the List" } else { "Delete Chats" }, Pick::Says(AgenticEvent::CloseChats(ids.to_vec())), "", can.remove);
    menu
}

/// What can be done with one chat or with several.
pub(super) fn of_chats(snap: &ViewSnapshot, list: &ChatList, ids: &[u64]) -> MenuEntries<Pick> {
    match ids {
        [id] => chat_of(snap, *id).map_or_else(MenuEntries::new, |chat| of_chat(snap, list, chat)),
        _ => of_several(snap, ids),
    }
}

/// The menu of the button above the chat: what can be done with it, and with the workspace.
pub(super) fn more(snap: &ViewSnapshot, list: &ChatList) -> MenuEntries<Pick> {
    let mut menu = snap.selected_chat.map_or_else(MenuEntries::new, |id| of_chats(snap, list, &[id]));
    menu.add_separator();
    for (name, event) in [
        (if snap.fleet_visible { "Hide the Chats" } else { "Show the Chats" }, AgenticEvent::ToggleFleet),
        ("Agent Programs\u{2026}", AgenticEvent::AgentSystems),
        ("Tools of Hex\u{2026}", AgenticEvent::HarnessCalls),
        ("Open Agent Data\u{2026}", AgenticEvent::AgentData),
        ("Settings", AgenticEvent::OpenSettings),
    ] {
        menu.add(name, Pick::Says(event));
    }
    menu
}

/// What a button of the composer offers.
pub(super) fn of_choice(snap: &ViewSnapshot, menu: Menu) -> MenuEntries<Pick> {
    let mut entries = MenuEntries::new();
    match menu {
        Menu::Model => {
            for (value, name) in &snap.model_options {
                put(&mut entries, name, AgenticEvent::PickModel(value.clone()), "", *value == snap.model_value);
            }
            entries.add_separator();
            let is_empty = !snap.selected_chat.and_then(|id| chat_of(snap, id)).is_some_and(|chat| chat.has_messages);
            for provider in &snap.providers {
                let is_it = provider.kind == snap.provider;
                let says = match (provider.ready, is_it) {
                    (false, _) => provider.status.as_str(),
                    (true, true) => "this chat",
                    (true, false) if is_empty => "",
                    (true, false) => "in a new chat",
                };
                put(&mut entries, &provider.title, AgenticEvent::PickProvider(provider.kind), says, is_it);
            }
            if snap.provider == ProviderKind::Local {
                entries.add_separator();
                entries.add("Set Up Local AI\u{2026}", Pick::Says(AgenticEvent::ProviderDetail(ProviderKind::Local)));
            }
        }
        Menu::Effort => {
            for (at, name) in snap.effort_options.iter().enumerate() {
                put(&mut entries, name, AgenticEvent::PickEffort(at), "", at == snap.effort_index);
            }
        }
        Menu::Mode => {
            for mode in PermissionMode::ALL.into_iter().filter(|mode| mode.is_for(snap.provider)) {
                put(&mut entries, mode.label(), AgenticEvent::PickMode(mode), mode.says(), mode == snap.mode_value);
            }
        }
    }
    entries
}

/// What can be done with something that was said, or with the code in it.
pub(super) fn of_part(snap: &ViewSnapshot, said: &Said, part: ChatPart) -> MenuEntries<Pick> {
    let mut menu = MenuEntries::new();
    let put = |menu: &mut MenuEntries<Pick>, name: &str, icon: &str, entry: usize, does: Does| {
        icon.clone_into(&mut menu.add(name, Pick::Of { chat: snap.selected_chat, entry, does }).icon);
    };
    match part {
        ChatPart::Code { entry, block } => {
            put(&mut menu, "Copy Code Block", "copy", entry, Does::CopyCode(block));
            put(&mut menu, "Insert Code into Composer", "", entry, Does::InsertCode(block));
            menu.add_separator();
            put(&mut menu, "Copy Full Message Markdown", "", entry, Does::CopyMarkdown);
        }
        ChatPart::Entry(entry) => {
            put(&mut menu, "Copy Message Text", "copy", entry, Does::CopyText);
            put(&mut menu, "Copy Message Markdown", "", entry, Does::CopyMarkdown);
            put(&mut menu, "Quote in Composer", "", entry, Does::Quote);
            menu.add_separator();
            let retry = menu.add("Retry from Here", Pick::Of { chat: snap.selected_chat, entry, does: Does::Retry });
            "refresh".clone_into(&mut retry.icon);
            if snap.running {
                retry.off_because("is at work");
            } else if !said.message(entry).is_some_and(|(at, _)| said.was_asked(at)) {
                retry.off_because("nothing to retry");
            }
        }
    }
    menu
}

#[cfg(test)]
mod tests {
    use horizon_ui::chat::{ChatRow, ChatTranscript};

    use super::*;
    use crate::agentic::model::{Message, Role};
    use crate::agentic::view::ViewSaid;

    fn chat(id: u64, of: Option<u64>, running: bool) -> ViewChat {
        ViewChat { row: ChatRow { id, of, name: format!("Chat {id}"), is_busy: running, ..ChatRow::default() }, running, has_messages: true, has_answer: !running, has_changes: !running }
    }

    fn snap(chats: Vec<ViewChat>) -> ViewSnapshot {
        ViewSnapshot { chats, selected_chat: Some(1), ..ViewSnapshot::default() }
    }

    /// The entries of a menu, each with the reason why it can't be picked.
    fn entries(menu: &MenuEntries<Pick>) -> Vec<(String, String)> {
        menu.items().map(|item| (item.label.clone(), if item.enabled { String::new() } else { item.why.clone() })).collect()
    }

    fn of(snap: &ViewSnapshot, ids: &[u64]) -> Vec<(String, String)> {
        let mut list = ChatList::new();
        list.set_rows(snap.chats.iter().map(|chat| chat.row.clone()).collect(), snap.selected_chat, false);
        entries(&of_chats(snap, &list, ids))
    }

    fn names(entries: &[(String, String)]) -> Vec<&str> {
        entries.iter().map(|(name, _)| name.as_str()).collect()
    }

    #[test]
    fn the_menu_of_an_agent_has_what_can_be_done_and_says_why_something_can_not() {
        let snap = snap(vec![chat(1, None, true), chat(2, Some(1), true), chat(3, Some(1), false)]);
        let works = of(&snap, &[2]);
        let all = [
            "Open", "Send a Message\u{2026}", "Stop", "Try Again", "Show Its Changes", "Undo Its Changes\u{2026}", "Copy Its Answer", "Copy Its Task", "Rename\u{2026}", "Go to Parent", "Turn into a Chat of Its Own", "Remove from the List",
        ];
        assert_eq!(names(&works), all);
        let off: Vec<(&str, &str)> = works.iter().filter(|(_, why)| !why.is_empty()).map(|(name, why)| (name.as_str(), why.as_str())).collect();
        assert_eq!(off, [("Try Again", "is at work"), ("Show Its Changes", "has none"), ("Undo Its Changes\u{2026}", "has none"), ("Copy Its Answer", "not there yet"), ("Remove from the List", "is at work")]);
        let done = of(&snap, &[3]);
        assert_eq!(names(&done), all);
        assert_eq!(done.iter().filter(|(_, why)| !why.is_empty()).collect::<Vec<_>>(), [&("Stop".to_owned(), "is over".to_owned())]);
    }

    #[test]
    fn the_menu_of_a_chat_with_agents_has_what_is_for_all_of_them() {
        let snap = snap(vec![chat(1, None, false), chat(2, Some(1), true), chat(4, None, false)]);
        let there = of(&snap, &[1]);
        for name in ["Stop All Agents", "Show Changes of All", "Undo Changes of All\u{2026}", "Fold Its Agents", "Duplicate Chat", "Delete Chat"] {
            assert!(there.iter().any(|(entry, why)| entry == name && why.is_empty()), "{name} in {there:?}");
        }
        assert!(there.contains(&("Stop".to_owned(), "isn't at work".to_owned())));
        let alone = of(&snap, &[4]);
        assert!(!names(&alone).iter().any(|name| name.contains("Agents") || name.contains("of All") || name.contains("Parent")), "{alone:?}");
    }

    #[test]
    fn the_menu_of_several_does_the_same_with_each() {
        let snap = snap(vec![chat(1, None, false), chat(2, Some(1), true), chat(3, Some(1), false)]);
        assert_eq!(of(&snap, &[2, 3]), [("Stop".to_owned(), String::new()), ("Copy Their Answers".to_owned(), String::new()), ("Remove from the List".to_owned(), "one is at work".to_owned())]);
        assert_eq!(names(&of(&snap, &[1, 3]))[2], "Delete Chats");
    }

    #[test]
    fn something_that_was_said_is_only_asked_again_when_somebody_has_asked() {
        let (mut said, mut view) = (Said::default(), ChatTranscript::new());
        let messages = [Message::new(Role::Agent, "Hello", 1), Message::new(Role::User, "Do it", 1), Message::new(Role::Agent, "Done", 1)];
        said.fill(&mut view, Some(1), &ViewSaid { messages: &messages, ..ViewSaid::default() });
        let mut snap = snap(vec![chat(1, None, false)]);
        let last = |snap: &ViewSnapshot, entry: usize| entries(&of_part(snap, &said, ChatPart::Entry(entry))).pop().expect("an entry");
        assert_eq!(last(&snap, 0), ("Retry from Here".to_owned(), "nothing to retry".to_owned()));
        assert_eq!(last(&snap, 2), ("Retry from Here".to_owned(), String::new()));
        snap.running = true;
        assert_eq!(last(&snap, 2).1, "is at work");
        let code = entries(&of_part(&snap, &said, ChatPart::Code { entry: 2, block: 0 }));
        assert_eq!(names(&code), ["Copy Code Block", "Insert Code into Composer", "Copy Full Message Markdown"]);
    }
}
