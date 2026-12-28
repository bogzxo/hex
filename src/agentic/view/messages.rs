//! What was said and done in a chat, as entries of the view. Only what has become another is made anew, so an answer that is being
//! said costs as much in a long chat as in a short one.

use std::borrow::Cow;
use std::collections::HashMap;

use horizon_ui::chat::{ChatEntry, ChatNamed, ChatShot, ChatSign, ChatStep, ChatTranscript, ChatTranscriptEvent};
use horizon_ui::theme::Tone;

use super::AgenticEvent;
use crate::agentic::mentions::{self, Mention};
use crate::agentic::model::{FileChange, Message, Role};
use crate::agentic::models::effort_name;
use crate::agentic::steps::{Mark, Step};

/// Bytes of one message that the view shows. Laying out more takes longer than a frame.
const MOST_SHOWN: usize = 48 * 1024;

/// What a message shows that isn't its own: how the agent stands that was started there, and who has said it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewRow {
    pub agent: Option<(u64, Step)>,
    /// Quiet words above it, such as who gave an agent its task.
    pub above: String,
}

/// What the selected chat has said and changed. It is only lent, because a long chat is a lot to copy for each word that is said.
#[derive(Debug, Default)]
pub struct ViewSaid<'a> {
    pub messages: &'a [Message],
    /// By the place of their messages. Most have none.
    pub rows: HashMap<usize, ViewRow>,
    pub changes: Vec<&'a FileChange>,
}

struct Kept {
    message: Message,
    row: Option<ViewRow>,
}

/// The messages that the view shows, and which entry each of them is in.
#[derive(Default)]
pub(super) struct Said {
    chat: Option<u64>,
    kept: Vec<Kept>,
    /// The first message of each entry. Files that are read one after the other are one entry.
    first: Vec<usize>,
}

impl Said {
    pub(super) fn fill(&mut self, view: &mut ChatTranscript, chat: Option<u64>, said: &ViewSaid<'_>) {
        if self.chat != chat {
            *self = Self { chat, ..Self::default() };
        }
        view.open(chat);
        let (mut at, mut entry) = (0, 0);
        while at < said.messages.len() {
            let end = at + together(&said.messages[at..]);
            let ended = self.first.get(entry + 1).copied().unwrap_or(self.kept.len());
            let is_same = self.first.get(entry) == Some(&at) && ended == end && (at..end).all(|one| self.has(one, said));
            if !is_same {
                view.put(entry, entry_of(&said.messages[at..end], said.rows.get(&at)));
                self.keep(entry, at..end, said);
            }
            (at, entry) = (end, entry + 1);
        }
        self.first.truncate(entry);
        self.kept.truncate(at);
        view.cut(entry);
    }

    fn has(&self, at: usize, said: &ViewSaid<'_>) -> bool {
        self.kept.get(at).is_some_and(|kept| kept.message == said.messages[at] && kept.row.as_ref() == said.rows.get(&at))
    }

    fn keep(&mut self, entry: usize, messages: std::ops::Range<usize>, said: &ViewSaid<'_>) {
        match self.first.get_mut(entry) {
            Some(first) => *first = messages.start,
            None => self.first.push(messages.start),
        }
        for at in messages {
            let new = Kept { message: said.messages[at].clone(), row: said.rows.get(&at).cloned() };
            match self.kept.get_mut(at) {
                Some(kept) => *kept = new,
                None => self.kept.push(new),
            }
        }
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// The place of the message that an entry is about, and the message.
    pub(super) fn message(&self, entry: usize) -> Option<(usize, &Message)> {
        let at = *self.first.get(entry)?;
        Some((at, &self.kept.get(at)?.message))
    }

    /// Whether the person has said something up to this message, so that it can be asked again from there.
    pub(super) fn was_asked(&self, message: usize) -> bool {
        self.kept.iter().take(message + 1).any(|kept| kept.message.role == Role::User)
    }

    /// What the person wants with an entry.
    pub(super) fn wants(&self, event: ChatTranscriptEvent) -> Option<AgenticEvent> {
        match event {
            ChatTranscriptEvent::Open(agent) => Some(AgenticEvent::SelectChat(agent)),
            ChatTranscriptEvent::Button(entry) => match self.message(entry)?.1 {
                message if message.error => Some(AgenticEvent::Retry),
                message => message.step.as_ref()?.look.clone().map(AgenticEvent::LookFrom),
            },
            ChatTranscriptEvent::Named(entry, number) => {
                let (_, named) = mentions::read(&shown(&self.message(entry)?.1.text));
                named.into_iter().nth(number).map(AgenticEvent::OpenNamed)
            }
            ChatTranscriptEvent::Link(page) => Some(AgenticEvent::OpenLink(page)),
            ChatTranscriptEvent::Answer { question, answer } => Some(AgenticEvent::Answer { question, answer }),
        }
    }
}

/// The call that a message is about, if it is about one.
fn step_of(message: &Message) -> Option<Cow<'_, Step>> {
    match &message.step {
        _ if message.error => None,
        Some(step) => Some(Cow::Borrowed(step)),
        None => (message.role == Role::Tool).then(|| Cow::Owned(Step::of_own(&message.text))),
    }
}

/// Whether a message only says that a file was read.
fn is_reading(message: &Message) -> bool {
    let own = || message.role == Role::Tool && message.text.starts_with("Read ");
    !message.error && message.agent.is_none() && message.step.as_ref().map_or_else(own, Step::is_reading)
}

/// How many messages from the first on are one entry.
fn together(messages: &[Message]) -> usize {
    messages.iter().take_while(|message| is_reading(message)).count().max(1)
}

/// The entry of some messages, the first of which it is about.
fn entry_of(messages: &[Message], row: Option<&ViewRow>) -> ChatEntry {
    let message = &messages[0];
    if message.error {
        return ChatEntry::Trouble { says: shown(&message.text), button: "Try Again".to_owned() };
    }
    if messages.len() > 1 {
        let steps: Vec<Step> = messages.iter().filter_map(step_of).map(Cow::into_owned).collect();
        return ChatEntry::Step(row_of(&Step::together(&steps)));
    }
    if let Some((agent, step)) = row.and_then(|row| row.agent.as_ref()) {
        return ChatEntry::Step(ChatStep { leads_to: Some(*agent), ..row_of(step) });
    }
    if let Some(step) = step_of(message) {
        return ChatEntry::Step(row_of(&step));
    }
    let text = shown(&message.text);
    match message.role {
        Role::User => {
            let (says, named) = mentions::read(&text);
            ChatEntry::Own { says, above: row.map_or_else(String::new, |row| row.above.clone()), named: named.into_iter().map(name_of).collect() }
        }
        Role::Notice => ChatEntry::Notice(text),
        Role::Agent | Role::Tool => ChatEntry::Answer(text),
    }
}

fn name_of(named: Mention) -> ChatNamed {
    let sign = match named.line {
        None => ChatSign::File,
        Some(_) if named.is_entity => ChatSign::Icon("symbol-object"),
        Some(_) => ChatSign::Icon("symbol-method"),
    };
    ChatNamed { name: named.name, sign, tip: String::new() }
}

/// The row of a call.
fn row_of(step: &Step) -> ChatStep {
    let tone = |mark: Mark| match mark {
        Mark::Good => Tone::Success,
        Mark::Bad => Tone::Danger,
        Mark::Plain => Tone::Neutral,
        Mark::Asks => Tone::Warning,
    };
    ChatStep {
        icon: step.icon(),
        says: step.says.clone(),
        result: step.result.as_ref().map(|(mark, said)| (tone(*mark), said.clone())),
        took: step.took.clone(),
        runs: step.runs,
        answer: step.answer.clone(),
        has_change: step.has_change,
        shots: step.images.iter().map(|shot| ChatShot { file: shot.file.clone(), size: shot.size }).collect(),
        about: about(step),
        button: if step.look.is_some() { "Look From Here".to_owned() } else { String::new() },
        leads_to: None,
    }
}

/// What the first image of a call shows, for its corner.
fn about(step: &Step) -> Vec<String> {
    let Some(shot) = step.images.first() else { return Vec::new() };
    let look = step.look.as_ref();
    let from = look.and_then(|look| look.entity.as_deref()).map(|entity| entity.rsplit('/').next().unwrap_or(entity).to_owned());
    let view = look.map(|look| effort_name(look.view.as_deref().unwrap_or("lit")));
    from.into_iter().chain([format!("{} \u{d7} {}", shot.size[0], shot.size[1])]).chain(view).collect()
}

/// What the view shows of a message: all of it, or the beginning and the end of one that is far too long.
fn shown(text: &str) -> String {
    if text.len() <= MOST_SHOWN {
        return text.to_owned();
    }
    let half = MOST_SHOWN / 2;
    let head = &text[..text.floor_char_boundary(half)];
    let head = &head[..head.rfind('\n').filter(|at| *at > half / 2).unwrap_or(head.len())];
    let tail = &text[text.ceil_char_boundary(text.len() - half)..];
    let tail = &tail[tail.find('\n').filter(|at| *at < half / 2).map_or(0, |at| at + 1)..];
    // Code that is cut in the middle stays code on both sides.
    let is_in_code = |before: &str| before.lines().filter(|line| line.trim_start().starts_with("```")).count() % 2 == 1;
    let ends = if is_in_code(head) { "\n```" } else { "" };
    let begins = if is_in_code(&text[..text.len() - tail.len()]) { "```\n" } else { "" };
    let out = crate::words::size_of((text.len() - head.len() - tail.len()) as u64);
    format!("{head}{ends}\n\n*{out} are left out here. Copy Transcript as Markdown has all of it.*\n\n{begins}{tail}")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::{Map, json};

    use super::*;
    use crate::agentic::steps::Shot;

    fn message(role: Role, text: &str) -> Message {
        Message::new(role, text, 1)
    }

    fn fill(said: &mut Said, view: &mut ChatTranscript, messages: &[Message]) {
        said.fill(view, Some(1), &ViewSaid { messages, ..ViewSaid::default() });
    }

    #[test]
    fn files_that_are_read_in_a_row_are_one_entry() {
        let mut all = vec![
            message(Role::Agent, "I look."),
            message(Role::Tool, "Read a/One.hor"),
            message(Role::Tool, "Read a/Two.hor"),
            message(Role::Tool, "Run ls"),
            message(Role::Tool, "Read a/One.hor"),
        ];
        let (mut said, mut view) = (Said::default(), ChatTranscript::new());
        fill(&mut said, &mut view, &all);
        assert_eq!(said.first, [0, 1, 3, 4]);
        let says = |view: &ChatTranscript| {
            let step = |entry: &ChatEntry| if let ChatEntry::Step(step) = entry { step.says.clone() } else { String::new() };
            view.entries().iter().map(step).collect::<Vec<_>>()
        };
        assert_eq!(says(&view), ["", "Read `One.hor` and 1 more", "Ran `ls`", "Read `One.hor`"]);

        // One more joins the last row, and the others stay what they were.
        all.push(message(Role::Tool, "Read a/Two.hor"));
        fill(&mut said, &mut view, &all);
        assert_eq!((said.first.as_slice(), says(&view)[3].as_str()), ([0, 1, 3, 4].as_slice(), "Read `One.hor` and 1 more"));
        assert_eq!(said.message(3).map(|(at, _)| at), Some(4));
        fill(&mut said, &mut view, &all[..1]);
        assert_eq!((said.first.len(), said.kept.len(), view.entries().len()), (1, 1, 1));
    }

    #[test]
    fn a_row_in_the_middle_follows_its_agent() {
        let all = [message(Role::User, "Do it"), Message::of_agent(7, "Gate", 1), message(Role::Agent, "Done.")];
        let (mut said, mut view) = (Said::default(), ChatTranscript::new());
        let mut show = |says: &str| {
            let mut step = Step::begins(0, "agents", &Map::new());
            step.says = says.to_owned();
            let rows = HashMap::from([(1, ViewRow { agent: Some((7, step)), ..ViewRow::default() }), (0, ViewRow { above: "The chat wrote this".to_owned(), ..ViewRow::default() })]);
            said.fill(&mut view, Some(1), &ViewSaid { messages: &all, rows, ..ViewSaid::default() });
            view.entries().to_vec()
        };
        let before = show("works");
        assert!(matches!(&before[0], ChatEntry::Own { above, .. } if above == "The chat wrote this"));
        let after = show("is over");
        assert!(matches!(&after[1], ChatEntry::Step(step) if step.says == "is over" && step.leads_to == Some(7)));
        assert_eq!((&before[0], &before[2]), (&after[0], &after[2]));
    }

    #[test]
    fn what_can_be_pressed_in_an_entry_says_what_it_is() {
        let given = json!({ "entity": "Yard/Gate", "from": [1.0, 2.0, 3.0] });
        let given = given.as_object().expect("an object");
        let mut step = Step::begins(1, "screenshot", given);
        step.ends(given, "Yard.scene.hor, 1920 by 1080 pixels.", false, Duration::ZERO);
        step.images = vec![Shot { file: "a.png".into(), size: [1920, 1080] }];
        let trouble = Message { error: true, ..message(Role::Notice, "It ended.") };
        let all = [message(Role::User, "Look at @scripts/gate.hor and `Gate` (Yard.scene.hor:3)"), Message::of_step(step, 1), trouble];
        let (mut said, mut view) = (Said::default(), ChatTranscript::new());
        fill(&mut said, &mut view, &all);
        let ChatEntry::Own { says, named, .. } = &view.entries()[0] else { panic!("the message") };
        assert_eq!((says.as_str(), named.len()), ("Look at gate.hor and Gate", 2));
        assert_eq!([named[0].sign, named[1].sign], [ChatSign::File, ChatSign::Icon("symbol-method")]);
        let ChatEntry::Step(row) = &view.entries()[1] else { panic!("the screenshot") };
        assert_eq!((row.about.join(", ").as_str(), row.button.as_str()), ("Gate, 1920 \u{d7} 1080, Lit", "Look From Here"));

        let named = said.wants(ChatTranscriptEvent::Named(0, 1));
        assert!(matches!(named, Some(AgenticEvent::OpenNamed(Mention { line: Some(2), .. }))));
        assert!(matches!(said.wants(ChatTranscriptEvent::Button(1)), Some(AgenticEvent::LookFrom(look)) if look.scene == "Yard.scene.hor"));
        assert_eq!(said.wants(ChatTranscriptEvent::Button(2)), Some(AgenticEvent::Retry));
        assert!(said.was_asked(2));
    }

    #[test]
    fn of_a_very_long_answer_the_view_gets_both_ends() {
        assert_eq!(shown("short"), "short");
        let long = format!("begin\n```rs\n{}```\nthe end", "let \u{fc} = 1;\n".repeat(400_000));
        let seen = shown(&long);
        assert!(seen.len() < MOST_SHOWN + 200 && seen.starts_with("begin\n```rs\n") && seen.ends_with("```\nthe end"));
        assert!(seen.contains("\n```\n\n*4.5 MB are left out here."), "the code before it ends: {}", &seen[MOST_SHOWN / 2 - 40..MOST_SHOWN / 2 + 160]);
        assert_eq!(seen.matches("```").count(), 4);
        assert!(shown(&"\u{fc}".repeat(MOST_SHOWN)).len() < MOST_SHOWN + 200, "without a line end too");
    }
}
