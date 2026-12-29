use horizon_core::Rect;
use horizon_ui::chat::ChatEntry;

use super::*;
use crate::agentic::model::Message;

fn chat(id: u64) -> ViewChat {
    ViewChat { row: ChatRow { id, name: format!("Chat {id}"), ..ChatRow::default() }, has_messages: true, ..ViewChat::default() }
}

fn snap(selected: u64) -> ViewSnapshot {
    ViewSnapshot { chats: vec![chat(1), chat(2)], selected_chat: Some(selected), title: format!("Chat {selected}"), ..ViewSnapshot::default() }
}

fn wants(shown: &mut Shown, view: &mut AgenticView, event: ChatViewEvent) -> Vec<AgenticEvent> {
    let mut wants = Vec::new();
    shown.heard(view, event, &mut wants);
    wants
}

fn picks(shown: &mut Shown, view: &mut AgenticView, name: &str) -> Vec<AgenticEvent> {
    let (menu, picks) = view.menu().cloned().expect("a menu").into_parts();
    let id = menu.items.iter().find(|item| item.label == name).and_then(|item| item.id).expect("the entry");
    let mut wants = Vec::new();
    shown.picked(view, picks[id as usize - 1].clone(), &mut wants);
    wants
}

#[test]
fn what_is_pressed_says_what_the_person_wants() {
    let (mut shown, mut view) = (Shown::default(), new_view());
    let messages = [Message::new(Role::User, "Do it", 1), Message::new(Role::Agent, "It is **done**.\n\n```rs\nlet a = 1;\n```", 1)];
    let said = ViewSaid { messages: &messages, ..ViewSaid::default() };
    shown.fill(&mut view, ViewSnapshot { can_stop: true, ..snap(1) }, &said);
    assert_eq!((view.said.entries().len(), view.title.name(), view.takes_escape), (2, "Chat 1", true));

    let send = |by| ChatViewEvent::Composer(ChatComposerEvent::Send { text: "And this".into(), by });
    assert_eq!(wants(&mut shown, &mut view, send(0)), [AgenticEvent::Send("And this".into())]);
    assert_eq!(wants(&mut shown, &mut view, send(1)), [AgenticEvent::SendLater("And this".into())]);
    assert_eq!(wants(&mut shown, &mut view, ChatViewEvent::Escape), [AgenticEvent::Stop]);
    assert_eq!(wants(&mut shown, &mut view, ChatViewEvent::Tool(STOP.into(), Rect::ZERO)), [AgenticEvent::Stop]);
    assert_eq!(wants(&mut shown, &mut view, ChatViewEvent::Tab(1)), [AgenticEvent::Side(Side::Plan)]);
    assert_eq!(wants(&mut shown, &mut view, ChatViewEvent::Starter(2)), [AgenticEvent::Send(Starter::RunTests.prompt().into())]);

    let menu = |entry| ChatViewEvent::Menu(ChatPart::Entry(entry), Rect::ZERO);
    assert!(wants(&mut shown, &mut view, menu(1)).is_empty());
    assert!(matches!(&picks(&mut shown, &mut view, "Copy Message Text")[..], [AgenticEvent::Copy(text)] if text.starts_with("It is done.")));
    assert_eq!(picks(&mut shown, &mut view, "Copy Message Markdown"), [AgenticEvent::Copy(messages[1].text.clone())]);
    assert_eq!(picks(&mut shown, &mut view, "Retry from Here"), [AgenticEvent::RetryFrom { chat: 1, message: 1 }]);
    assert!(wants(&mut shown, &mut view, menu(0)).is_empty() && picks(&mut shown, &mut view, "Quote in Composer").is_empty());
    assert_eq!(view.composer.text(), "> Do it\n");
}

#[test]
fn a_menu_of_the_composer_goes_with_its_chat() {
    let (mut shown, mut view) = (Shown::default(), new_view());
    shown.fill(&mut view, snap(1), &ViewSaid::default());
    let mode = CHOICES.iter().position(|menu| *menu == menu::Menu::Mode).expect("the button");
    let choose = || ChatViewEvent::Composer(ChatComposerEvent::Choose(mode, Rect::ZERO));
    wants(&mut shown, &mut view, choose());
    assert_eq!(picks(&mut shown, &mut view, PermissionMode::Plan.label()), [AgenticEvent::PickMode(PermissionMode::Plan)]);
    shown.fill(&mut view, snap(1), &ViewSaid::default());
    assert_eq!(view.menu_of(), Some(mode), "nothing has become another");
    shown.fill(&mut view, snap(2), &ViewSaid::default());
    assert!(view.menu().is_none());

    // The menu of a chat in the list stays, and its name is typed there although the list was put away.
    shown.fill(&mut view, ViewSnapshot { fleet_visible: false, ..snap(1) }, &ViewSaid::default());
    wants(&mut shown, &mut view, ChatViewEvent::Tool(MORE.into(), Rect::ZERO));
    assert_eq!(picks(&mut shown, &mut view, "Rename\u{2026}"), [AgenticEvent::ToggleFleet]);
    assert_eq!(view.at(), ChatPane::List);
}

#[test]
fn a_text_that_hex_puts_into_the_composer_is_not_one_that_the_person_writes() {
    let (mut shown, mut view) = (Shown::default(), new_view());
    assert!(!shown.take_written(&view));
    shown.write(&mut view, "@gate.hor ");
    assert_eq!((view.composer.text(), view.at(), shown.take_written(&view)), ("@gate.hor ", ChatPane::Composer, false));
    view.composer.insert("Look");
    assert_eq!([shown.take_written(&view), shown.take_written(&view)], [true, false]);
    view.composer.set_text("  ");
    assert!(!shown.take_written(&view), "nothing to send");
}

#[test]
fn an_answer_that_grows_changes_only_its_own_entry() {
    let (mut shown, mut view) = (Shown::default(), new_view());
    let mut messages: Vec<Message> = (0..1000).map(|at| Message::new(if at % 2 == 0 { Role::User } else { Role::Agent }, format!("Message {at}"), 1)).collect();
    shown.fill(&mut view, snap(1), &ViewSaid { messages: &messages, ..ViewSaid::default() });
    let before = view.said.entries().to_vec();
    messages[999].text.push_str(" goes on");
    shown.fill(&mut view, snap(1), &ViewSaid { messages: &messages, ..ViewSaid::default() });
    let other = view.said.entries().iter().zip(&before).filter(|(now, before)| now != before).count();
    assert_eq!((view.said.entries().len(), other), (1000, 1));
    assert_eq!(view.said.entries()[999], ChatEntry::Answer("Message 999 goes on".into()));
}
