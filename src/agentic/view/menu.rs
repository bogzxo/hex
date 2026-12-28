//! The menus of the workspace: the model, the effort and what a chat may do at the composer, and what can be done with a chat,
//! an agent or several of them.

use horizon_ui::menus::{InnerMenu, MenuAnswer, MenuEntries};

use super::panes::ViewChat;
use super::{AgenticEvent, AgenticView, Event, EventCtx, PermissionMode, Rect};
use crate::agentic::model::{ProviderKind, Side};

/// The buttons of the composer that open one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    /// Which agent, and which of its models.
    Model,
    Effort,
    Mode,
}

/// What an entry does.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Pick {
    Says(AgenticEvent),
    /// Lets the person type another name.
    Rename(u64),
    /// Shows a chat, and what is typed goes there.
    Write(u64),
    /// Opens or folds the agents below a chat.
    Fold(u64, bool),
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
        entry.turn_off(why);
    }
}

/// One of several of which one is chosen, with a few words behind it.
fn put(menu: &mut MenuEntries<Pick>, name: &str, event: AgenticEvent, says: &str, is_chosen: bool) {
    let entry = menu.add(name, Pick::Says(event));
    says.clone_into(&mut entry.shortcut);
    entry.checked = is_chosen;
}

impl AgenticView {
    fn chat_of(&self, id: u64) -> Option<&ViewChat> {
        self.snap.chats.iter().find(|chat| chat.row.id == id)
    }

    /// Whether somebody who works for `id` is at work, and `None` if nobody works for it.
    fn agents_work(&self, id: u64) -> Option<bool> {
        let mut found = None;
        let mut above = vec![id];
        // Each stands after the one it works for.
        for chat in &self.snap.chats {
            if chat.row.of.is_some_and(|of| above.contains(&of)) {
                above.push(chat.row.id);
                found = Some(found.unwrap_or(false) || chat.running);
            }
        }
        found
    }

    /// What can be done with one chat or agent. An entry that can't be picked says why.
    fn chat_menu(&self, chat: &ViewChat) -> MenuEntries<Pick> {
        let id = chat.row.id;
        let agents = self.agents_work(id);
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
            let is_open = self.list.is_open(id);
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
    fn menu_of_several(&self, ids: &[u64]) -> MenuEntries<Pick> {
        let chats: Vec<&ViewChat> = ids.iter().filter_map(|id| self.chat_of(*id)).collect();
        let can = several(&chats);
        let are_agents = chats.iter().all(|chat| chat.row.of.is_some());
        let mut menu = MenuEntries::new();
        add(&mut menu, "Stop", Pick::Says(AgenticEvent::StopChats(ids.to_vec())), "", can.stop);
        add(&mut menu, "Copy Their Answers", Pick::Says(AgenticEvent::CopyAnswers(ids.to_vec())), "", can.copy);
        menu.add_separator();
        add(&mut menu, if are_agents { "Remove from the List" } else { "Delete Chats" }, Pick::Says(AgenticEvent::CloseChats(ids.to_vec())), "", can.remove);
        menu
    }

    pub(super) fn open_chats_menu(&mut self, ids: &[u64], place: Rect) {
        let menu = match ids {
            [id] => self.chat_of(*id).map(|chat| self.chat_menu(chat)),
            _ => Some(self.menu_of_several(ids)),
        };
        self.menu = menu.and_then(|menu| InnerMenu::open_beside(menu, place));
        self.menu_of = None;
    }

    /// The menu of the button above the chat: what can be done with it, and with the workspace.
    pub(super) fn open_more_menu(&mut self, place: Rect) {
        let mut menu = self.snap.selected_chat.and_then(|id| self.chat_of(id)).map_or_else(MenuEntries::new, |chat| self.chat_menu(chat));
        menu.add_separator();
        for (name, event) in [
            (if self.snap.fleet_visible { "Hide the Chats" } else { "Show the Chats" }, AgenticEvent::ToggleFleet),
            ("Agent Programs\u{2026}", AgenticEvent::AgentSystems),
            ("Tools of Hex\u{2026}", AgenticEvent::HarnessCalls),
            ("Open Agent Data\u{2026}", AgenticEvent::AgentData),
            ("Settings", AgenticEvent::OpenSettings),
        ] {
            menu.add(name, Pick::Says(event));
        }
        self.menu = InnerMenu::open_beside(menu, place);
        self.menu_of = None;
    }

    /// What a button of the composer offers.
    fn entries_of(&self, menu: Menu) -> MenuEntries<Pick> {
        let snap = &self.snap;
        let mut entries = MenuEntries::new();
        match menu {
            Menu::Model => {
                for (value, name) in &snap.model_options {
                    put(&mut entries, name, AgenticEvent::PickModel(value.clone()), "", *value == snap.model_value);
                }
                entries.add_separator();
                for provider in &snap.providers {
                    let is_it = provider.kind == snap.provider;
                    let says = match (provider.ready, is_it) {
                        (false, _) => provider.status.as_str(),
                        (true, true) => "this chat",
                        (true, false) if snap.messages.is_empty() => "",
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

    /// Opens the menu of a button of the composer, or closes it.
    pub(super) fn turn_menu(&mut self, menu: Menu, place: Rect) {
        if self.menu_of.take() == Some(menu) && self.menu.take().is_some() {
            return;
        }
        self.menu = InnerMenu::open_beside(self.entries_of(menu), place);
        self.menu_of = Some(menu);
    }

    /// The labels of the menu that is open.
    #[cfg(test)]
    pub(super) fn menu_labels(&self) -> Vec<&str> {
        self.menu.as_ref().map(|menu| menu.entries().labels()).unwrap_or_default()
    }

    /// Gives the open menu an event. `true` when that is all that is to be done with it.
    pub(super) fn menu_event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let Some(menu) = &mut self.menu else { return false };
        let answer = menu.event(ctx, event);
        if answer == MenuAnswer::Open {
            return true;
        }
        self.menu = None;
        self.menu_of = None;
        ctx.redraw();
        if let MenuAnswer::Picked(pick) = &answer {
            self.picked(pick.clone());
        }
        answer != MenuAnswer::Passed
    }

    fn picked(&mut self, pick: Pick) {
        match pick {
            Pick::Says(event) => {
                if matches!(event, AgenticEvent::ShowChanges(_)) {
                    self.show_side(Side::Changes);
                }
                self.events.push(event);
            }
            Pick::Rename(id) => self.begin_rename(id),
            Pick::Write(id) => {
                self.events.push(AgenticEvent::SelectChat(id));
                self.focus_composer();
            }
            Pick::Fold(id, is_open) => self.list.fold(id, is_open),
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_ui::chat::ChatRow;

    use super::*;
    use crate::agentic::view::ViewSnapshot;

    fn chat(id: u64, of: Option<u64>, running: bool) -> ViewChat {
        ViewChat { row: ChatRow { id, of, name: format!("Chat {id}"), is_busy: running, ..ChatRow::default() }, running, has_messages: true, has_answer: !running, has_changes: !running }
    }

    fn view(chats: Vec<ViewChat>) -> AgenticView {
        let mut view = AgenticView::new();
        view.set_snapshot(ViewSnapshot { chats, selected_chat: Some(1), ..ViewSnapshot::default() });
        view
    }

    /// The entries of the open menu, each with the reason why it can't be picked.
    fn entries(view: &AgenticView) -> Vec<(String, String)> {
        let menu = view.menu.as_ref().expect("a menu");
        menu.entries().items().map(|item| (item.label.clone(), if item.enabled { String::new() } else { item.why.clone() })).collect()
    }

    fn names(entries: &[(String, String)]) -> Vec<&str> {
        entries.iter().map(|(name, _)| name.as_str()).collect()
    }

    #[test]
    fn the_menu_of_an_agent_has_what_can_be_done_and_says_why_something_can_not() {
        let mut view = view(vec![chat(1, None, true), chat(2, Some(1), true), chat(3, Some(1), false)]);
        view.open_chats_menu(&[2], Rect::ZERO);
        let works = entries(&view);
        let all = [
            "Open", "Send a Message\u{2026}", "Stop", "Try Again", "Show Its Changes", "Undo Its Changes\u{2026}", "Copy Its Answer", "Copy Its Task", "Rename\u{2026}", "Go to Parent", "Turn into a Chat of Its Own", "Remove from the List",
        ];
        assert_eq!(names(&works), all);
        let off: Vec<(&str, &str)> = works.iter().filter(|(_, why)| !why.is_empty()).map(|(name, why)| (name.as_str(), why.as_str())).collect();
        assert_eq!(off, [("Try Again", "is at work"), ("Show Its Changes", "has none"), ("Undo Its Changes\u{2026}", "has none"), ("Copy Its Answer", "not there yet"), ("Remove from the List", "is at work")]);
        view.open_chats_menu(&[3], Rect::ZERO);
        let done = entries(&view);
        assert_eq!(names(&done), all);
        assert_eq!(done.iter().filter(|(_, why)| !why.is_empty()).collect::<Vec<_>>(), [&("Stop".to_owned(), "is over".to_owned())]);
    }

    #[test]
    fn the_menu_of_a_chat_with_agents_has_what_is_for_all_of_them() {
        let mut view = view(vec![chat(1, None, false), chat(2, Some(1), true), chat(4, None, false)]);
        view.open_chats_menu(&[1], Rect::ZERO);
        let there = entries(&view);
        for name in ["Stop All Agents", "Show Changes of All", "Undo Changes of All\u{2026}", "Fold Its Agents", "Duplicate Chat", "Delete Chat"] {
            assert!(there.iter().any(|(entry, why)| entry == name && why.is_empty()), "{name} in {there:?}");
        }
        assert!(there.contains(&("Stop".to_owned(), "isn't at work".to_owned())));
        view.open_chats_menu(&[4], Rect::ZERO);
        let alone = entries(&view);
        assert!(!names(&alone).iter().any(|name| name.contains("Agents") || name.contains("of All") || name.contains("Parent")), "{alone:?}");
    }

    #[test]
    fn the_menu_of_several_does_the_same_with_each() {
        let mut view = view(vec![chat(1, None, false), chat(2, Some(1), true), chat(3, Some(1), false)]);
        view.open_chats_menu(&[2, 3], Rect::ZERO);
        assert_eq!(entries(&view), [("Stop".to_owned(), String::new()), ("Copy Their Answers".to_owned(), String::new()), ("Remove from the List".to_owned(), "one is at work".to_owned())]);
        view.picked(Pick::Says(AgenticEvent::StopChats(vec![2, 3])));
        assert!(view.take_events().contains(&AgenticEvent::StopChats(vec![2, 3])));
        view.open_chats_menu(&[1, 3], Rect::ZERO);
        assert_eq!(names(&entries(&view))[2], "Delete Chats");
    }
}
