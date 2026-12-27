//! What the next turn of a chat is asked with: the session of the agent's program that it carries on, or, where there
//! is none, the words that were said before. A copied chat and a chat whose session is gone have none.

use super::model::{Chat, Message, ProviderKind, Role};
use std::fmt::Write as _;

/// The most characters of the words before that are sent along. The oldest are left out.
const MOST_HISTORY: usize = 60_000;

/// What a turn is asked with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextTurn {
    /// The session to carry on with.
    pub session: Option<String>,
    /// The question, with the words before it when there is no session.
    pub prompt: String,
    /// The question with the words before it, for a program that doesn't know the session any more.
    pub anew: String,
    /// The words before as pairs of a role and a text, for the model on this computer.
    pub history: Vec<(String, String)>,
}

impl Chat {
    /// What `text` is asked with. Every program hears with each message what the chat may do now.
    pub fn next_turn(&self, text: &str) -> NextTurn {
        let history = said_before(&self.messages);
        let anew = with_history(&history, text);
        let prompt = if self.session.is_some() || self.provider == ProviderKind::Local { text.to_owned() } else { anew.clone() };
        NextTurn { session: self.session.clone(), prompt, anew, history }
    }
}

/// Stands for the answer to something that was never answered.
const NO_ANSWER: &str = "(There was no answer.)";

/// The questions, each with all of its answer. What was said before there was one belongs to the same question.
fn said_before(messages: &[Message]) -> Vec<(String, String)> {
    let mut said: Vec<(String, String)> = Vec::new();
    let mut asked: Option<String> = None;
    for message in messages {
        match message.role {
            Role::User => match &mut asked {
                Some(before) => {
                    before.push_str("\n\n");
                    before.push_str(&message.text);
                }
                None => asked = Some(message.text.clone()),
            },
            Role::Agent => {
                if let Some(question) = asked.take() {
                    said.push(("user".to_owned(), question));
                    said.push(("assistant".to_owned(), message.text.clone()));
                } else if let Some((_, answer)) = said.last_mut() {
                    answer.push_str("\n\n");
                    answer.push_str(&message.text);
                }
            }
            Role::Notice | Role::Tool => {}
        }
    }
    if let Some(question) = asked {
        said.push(("user".to_owned(), question));
        said.push(("assistant".to_owned(), NO_ANSWER.to_owned()));
    }
    said
}

/// `text` with the words before it, the newest of them when they are too many.
fn with_history(history: &[(String, String)], text: &str) -> String {
    let mut room = MOST_HISTORY;
    let mut first = history.len();
    while first >= 2 {
        let size: usize = history[first - 2..first].iter().map(|(_, text)| text.chars().count()).sum();
        if size > room {
            break;
        }
        room -= size;
        first -= 2;
    }
    if history.is_empty() {
        return text.to_owned();
    }
    let mut prompt = String::from("Prior conversation for context:\n");
    if first > 0 {
        prompt.push_str("\n(The older part of it is left out.)\n");
    }
    for (role, text) in &history[first..] {
        let speaker = if role == "user" { "User" } else { "Agent" };
        let _ = write!(prompt, "\n{speaker}: {text}\n");
    }
    let _ = write!(prompt, "\nCurrent user message:\n{text}");
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::model::{Fleet, PermissionMode};

    fn chat(provider: ProviderKind, mode: PermissionMode) -> Chat {
        let mut fleet = Fleet::default();
        fleet.new_chat(provider, 1);
        let mut chat = fleet.chats.remove(0);
        chat.mode = mode;
        chat
    }

    fn say(chat: &mut Chat, said: &[(Role, &str)]) {
        chat.messages.extend(said.iter().map(|(role, text)| Message::new(*role, *text, 1)));
    }

    #[test]
    fn a_chat_with_a_session_sends_only_the_question() {
        for provider in [ProviderKind::ClaudeCode, ProviderKind::Codex, ProviderKind::Antigravity] {
            let mut chat = chat(provider, PermissionMode::AcceptEdits);
            assert_eq!(chat.next_turn("one").prompt, "one", "nothing was said before");
            say(&mut chat, &[(Role::User, "one"), (Role::Agent, "first")]);
            chat.session = Some("s".to_owned());
            let turn = chat.next_turn("two");
            assert_eq!((turn.prompt.as_str(), turn.session.as_deref()), ("two", Some("s")));
            // When the program lost the session, the words before are there.
            assert!(turn.anew.contains("User: one") && turn.anew.contains("Agent: first") && turn.anew.ends_with("two"));
        }
    }

    #[test]
    fn a_chat_without_a_session_sends_what_was_said_with_whole_answers() {
        let mut chat = chat(ProviderKind::ClaudeCode, PermissionMode::Auto);
        say(&mut chat, &[(Role::User, "one"), (Role::Agent, "I look."), (Role::Tool, "Read a.rs"), (Role::Agent, "It is 5.")]);
        say(&mut chat, &[(Role::User, "never answered"), (Role::Notice, "Stopped")]);
        let turn = chat.next_turn("two");
        assert_eq!(turn.session, None);
        assert_eq!(turn.prompt, "Prior conversation for context:\n\nUser: one\n\nAgent: I look.\n\nIt is 5.\n\nUser: never answered\n\nAgent: (There was no answer.)\n\nCurrent user message:\ntwo");
        assert_eq!(turn.history.len(), 4);
    }

    #[test]
    fn nothing_that_was_asked_is_lost_when_an_answer_never_came() {
        let mut chat = chat(ProviderKind::Codex, PermissionMode::Auto);
        say(&mut chat, &[(Role::User, "one"), (Role::Notice, "It ended"), (Role::User, "and two"), (Role::Agent, "both done"), (Role::User, "three")]);
        let said: Vec<_> = chat.next_turn("four").history.into_iter().map(|(_, text)| text).collect();
        assert_eq!(said, ["one\n\nand two", "both done", "three", NO_ANSWER]);
    }

    #[test]
    fn the_oldest_words_are_left_out_when_they_are_too_many() {
        let mut chat = chat(ProviderKind::Antigravity, PermissionMode::Auto);
        let long = "x".repeat(MOST_HISTORY / 2);
        say(&mut chat, &[(Role::User, "oldest"), (Role::Agent, &long), (Role::User, "newest"), (Role::Agent, &long)]);
        let prompt = chat.next_turn("now").prompt;
        assert!(!prompt.contains("oldest") && prompt.contains("newest") && prompt.contains("left out"));
        assert!(prompt.chars().count() < MOST_HISTORY + 300);
    }

    #[test]
    fn the_model_on_this_computer_gets_the_words_as_a_list() {
        let mut chat = chat(ProviderKind::Local, PermissionMode::Auto);
        say(&mut chat, &[(Role::User, "one"), (Role::Agent, "first")]);
        let turn = chat.next_turn("two");
        assert_eq!((turn.prompt.as_str(), turn.history.len()), ("two", 2));
    }
}
