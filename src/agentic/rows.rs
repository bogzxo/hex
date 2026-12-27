//! What the list of chats and the line above a chat say about it, in words: which part of the list it is in, what it does at the
//! moment, how long it has worked. It is worked out from the chat, so an agent has no say in it.

use chrono::{DateTime, Local, TimeZone as _};

use super::changed;
use super::model::{Chat, ChatState, PlanState, Role};
use super::steps::Step;
use crate::words::counted;

/// The parts of the list, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    NeedsYou,
    AtWork,
    Today,
    Before,
}

impl Part {
    pub const ALL: [Self; 4] = [Self::NeedsYou, Self::AtWork, Self::Today, Self::Before];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::AtWork => "At work",
            Self::Today => "Finished today",
            Self::Before => "Before today",
        }
    }

    /// The part a chat is in. A new one, in which nobody has said anything, is among those of today.
    #[must_use]
    pub fn of(chat: &Chat, now_ms: u64) -> Self {
        match chat.state {
            ChatState::Waiting => Self::NeedsYou,
            ChatState::Working => Self::AtWork,
            _ if local(last_ms(chat)).date_naive() == local(now_ms).date_naive() => Self::Today,
            _ => Self::Before,
        }
    }
}

/// What the dot in front of a chat says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Needs,
    Works,
    /// It has changed something.
    Changed,
    /// It has only said something, or nothing yet.
    Said,
    Failed,
}

#[must_use]
pub fn dot(chat: &Chat) -> Dot {
    match chat.state {
        ChatState::Waiting => Dot::Needs,
        ChatState::Working => Dot::Works,
        ChatState::Failed => Dot::Failed,
        _ if !chat.changes.is_empty() || chat.accepted[0] > 0 => Dot::Changed,
        _ => Dot::Said,
    }
}

fn local(ms: u64) -> DateTime<Local> {
    i64::try_from(ms).ok().and_then(|ms| Local.timestamp_millis_opt(ms).single()).unwrap_or_default()
}

/// When something was last said or done in it.
#[must_use]
pub fn last_ms(chat: &Chat) -> u64 {
    chat.messages.last().map_or(chat.started_ms, |last| last.at_ms.max(chat.started_ms))
}

/// Before this, in 2001, there was no Hex. Chats once kept the time since its start instead.
pub const FIRST_MS: u64 = 1_000_000_000_000;

/// The time of the day, or the day when it isn't today. Nothing where it isn't known.
#[must_use]
pub fn clock(at_ms: u64, now_ms: u64) -> String {
    if at_ms < FIRST_MS {
        return String::new();
    }
    let (at, now) = (local(at_ms), local(now_ms));
    let form = match (at.date_naive() == now.date_naive(), at.format("%Y").to_string() == now.format("%Y").to_string()) {
        (true, _) => "%-H:%M",
        (false, true) => "%-d %b",
        (false, false) => "%-d %b %Y",
    };
    at.format(form).to_string()
}

/// `4 min`, or `now` for less than one.
fn lasting(ms: u64) -> String {
    match ms / 60_000 {
        0 => "now".to_owned(),
        minutes @ 1..=119 => format!("{minutes} min"),
        minutes => format!("{} h", minutes / 60),
    }
}

/// What stands at the end of its row: for how long it works or waits, or when it was over.
#[must_use]
pub fn when(chat: &Chat, now_ms: u64) -> String {
    match Part::of(chat, now_ms) {
        Part::NeedsYou | Part::AtWork => lasting(now_ms.saturating_sub(chat.turn_began_ms.unwrap_or_else(|| last_ms(chat)))),
        Part::Today | Part::Before => clock(last_ms(chat), now_ms),
    }
}

/// `, +14 −3`, without the one that is nothing.
fn lines(added: usize, removed: usize) -> String {
    match (added, removed) {
        (0, 0) => String::new(),
        (added, 0) => format!(", +{added}"),
        (0, removed) => format!(", \u{2212}{removed}"),
        (added, removed) => format!(", +{added} \u{2212}{removed}"),
    }
}

/// The first letter small, as it follows a name or stands in the second line.
fn small(text: &str) -> String {
    let mut letters = text.chars();
    let (first, second) = (letters.next(), text.chars().nth(1));
    match first {
        // A name such as `HUD.hor` stays as it is.
        Some(first) if second.is_none_or(|second| !second.is_uppercase()) => first.to_lowercase().chain(letters).collect(),
        _ => text.to_owned(),
    }
}

/// The step of the plan that it is at, and how many there are.
#[must_use]
pub fn plan_of(chat: &Chat) -> Option<[usize; 2]> {
    let done = chat.plan.iter().filter(|item| item.state == PlanState::Done).count();
    let active = chat.plan.iter().any(|item| item.state == PlanState::Active);
    (!chat.plan.is_empty()).then(|| [done + usize::from(active), chat.plan.len()])
}

/// The second line of its row. `asks` is what it waits for.
#[must_use]
pub fn note(chat: &Chat, asks: Option<&str>) -> String {
    let last = |role: Role| chat.messages.iter().rev().find(|message| message.role == role);
    match chat.state {
        ChatState::Idle => "nothing said yet".to_owned(),
        ChatState::Waiting => asks.map_or_else(|| "waits for you".to_owned(), small),
        ChatState::Working => {
            // Only what it has done since the person spoke.
            let since = chat.messages.iter().rev().take_while(|message| message.role != Role::User);
            let does = since.filter(|message| message.role == Role::Tool).map(|message| small(&message.step.as_ref().map_or_else(|| Step::of_own(&message.text).says, |step| step.says.clone()))).next();
            let step = plan_of(chat).map(|[at, of]| format!("step {at} of {of}"));
            match (does, step) {
                (Some(does), Some(step)) => format!("{does}, {step}"),
                (Some(one), None) | (None, Some(one)) => one,
                (None, None) => "thinks".to_owned(),
            }
        }
        ChatState::Failed => {
            let why = chat.messages.iter().rev().find(|message| message.error).and_then(|message| message.text.lines().next());
            why.map_or_else(|| "it failed".to_owned(), str::to_owned)
        }
        ChatState::Stopped | ChatState::Done => {
            let [files, added, removed] = changed::count(&chat.changes);
            let begin = if chat.state == ChatState::Stopped { "stopped, " } else { "" };
            if files > 0 {
                format!("{begin}to be accepted, {}{}", counted(files, "file"), lines(added, removed))
            } else if chat.accepted[0] > 0 {
                let [files, added, removed] = chat.accepted;
                format!("{begin}accepted, {}{}", counted(files, "file"), lines(added, removed))
            } else if last(Role::Agent).is_some() {
                format!("{begin}an answer, nothing changed")
            } else {
                format!("{begin}nothing changed")
            }
        }
    }
}

/// `31 000`, with a narrow space that doesn't break.
#[must_use]
pub fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut said = String::with_capacity(digits.len() + digits.len() / 3 * 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            said.push('\u{202f}');
        }
        said.push(digit);
    }
    said
}

/// The line behind the title: when it began, how long it has worked, and what it has taken.
#[must_use]
pub fn about(chat: &Chat, now_ms: u64) -> String {
    if chat.messages.is_empty() {
        return String::new();
    }
    let mut says = Vec::new();
    if chat.started_ms >= FIRST_MS {
        says.push(format!("began {}", clock(chat.started_ms, now_ms)));
    }
    let worked = chat.worked_ms + chat.turn_began_ms.map_or(0, |began| now_ms.saturating_sub(began));
    match worked {
        0 => {}
        1..60_000 => says.push(format!("{} s of work", worked.div_ceil(1000))),
        _ => says.push(format!("{} of work", lasting(worked))),
    }
    if chat.tokens > 0 {
        // The exact number changes with every word, and nobody reads it.
        says.push(format!("{} tokens", thousands(if chat.tokens < 1000 { chat.tokens } else { chat.tokens / 1000 * 1000 })));
    }
    let [used, fits] = chat.context;
    if used > 0 && fits > 0 {
        says.push(format!("context {} % full", (used * 100 / fits).min(100)));
    }
    says.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::model::{FileChange, Fleet, Message, PlanItem, ProviderKind};

    /// A noon, so that an hour before it is the same day everywhere.
    fn noon() -> u64 {
        Local.with_ymd_and_hms(2026, 12, 27, 12, 0, 0).unwrap().timestamp_millis() as u64
    }

    fn chat(state: ChatState) -> Chat {
        let mut fleet = Fleet::default();
        let id = fleet.new_chat(ProviderKind::Codex, noon() - 3_600_000);
        let chat = fleet.chat_mut(id).unwrap();
        chat.messages.push(Message::new(Role::User, "Open the gate", noon() - 3_600_000));
        chat.state = state;
        chat.clone()
    }

    #[test]
    fn a_chat_is_in_the_part_that_fits_it() {
        let day = 86_400_000;
        for (state, now, part) in [
            (ChatState::Waiting, noon() + 3 * day, Part::NeedsYou),
            (ChatState::Working, noon() + 3 * day, Part::AtWork),
            (ChatState::Done, noon(), Part::Today),
            (ChatState::Failed, noon(), Part::Today),
            (ChatState::Done, noon() + day, Part::Before),
        ] {
            assert_eq!(Part::of(&chat(state), now), part, "{state:?}");
        }
    }

    #[test]
    fn a_time_is_a_clock_today_and_a_day_before() {
        assert_eq!(clock(noon() - 10_080_000, noon()), "9:12");
        assert_eq!(clock(noon() - 3 * 86_400_000, noon()), "24 Dec");
        assert_eq!(clock(noon() - 400 * 86_400_000, noon()), "22 Nov 2025");
    }

    #[test]
    fn a_chat_at_work_says_for_how_long() {
        let mut works = chat(ChatState::Working);
        works.turn_began_ms = Some(noon() - 30_000);
        assert_eq!(when(&works, noon()), "now");
        works.turn_began_ms = Some(noon() - 11 * 60_000);
        assert_eq!(when(&works, noon()), "11 min");
        works.turn_began_ms = Some(noon() - 150 * 60_000);
        assert_eq!(when(&works, noon()), "2 h");
        assert_eq!(when(&chat(ChatState::Done), noon()), "11:00");
    }

    #[test]
    fn the_second_line_says_what_it_does_or_did() {
        assert_eq!(note(&chat(ChatState::Waiting), Some("Wants to run `hidl test`")), "wants to run `hidl test`");
        let mut works = chat(ChatState::Working);
        assert_eq!(note(&works, None), "thinks");
        let item = |state| PlanItem { text: String::new(), state };
        works.plan = vec![item(PlanState::Done), item(PlanState::Active), item(PlanState::Pending)];
        assert_eq!(note(&works, None), "step 2 of 3");

        let mut done = chat(ChatState::Done);
        assert_eq!(note(&done, None), "nothing changed");
        done.messages.push(Message::new(Role::Agent, "It opens to the inside.", noon()));
        assert_eq!(note(&done, None), "an answer, nothing changed");
        let change = |path: &str| FileChange { path: path.into(), tool: "Edit".into(), old: "a".into(), new: "a\nb\nc".into(), line: None, turn: None };
        done.changes = vec![change("Gate.hor"), change("Gate.hor"), change("Lamp.hor")];
        assert_eq!(note(&done, None), "to be accepted, 2 files, +6");
        done.changes.clear();
        done.accepted = [1, 14, 3];
        assert_eq!(note(&done, None), "accepted, 1 file, +14 \u{2212}3");

        let mut failed = chat(ChatState::Failed);
        let mut why = Message::new(Role::Notice, "Nobody is signed in.\nMore of it", noon());
        why.error = true;
        failed.messages.push(why);
        assert_eq!(note(&failed, None), "Nobody is signed in.");
    }

    #[test]
    fn the_line_behind_the_title_leaves_out_what_isn_t_known() {
        let mut chat = chat(ChatState::Done);
        assert_eq!(about(&chat, noon()), "began 11:00");
        chat.worked_ms = 12_400;
        assert_eq!(about(&chat, noon()), "began 11:00, 13 s of work");
        chat.worked_ms = 3 * 60_000;
        chat.tokens = 31_234;
        chat.context = [32_000, 200_000];
        assert_eq!(about(&chat, noon()), "began 11:00, 3 min of work, 31\u{202f}000 tokens, context 16 % full");
        chat.messages.clear();
        assert_eq!(about(&chat, noon()), "");
    }

    #[test]
    fn a_large_number_is_in_groups_of_three() {
        assert_eq!([0, 999, 1000, 1_234_567].map(thousands), ["0", "999", "1\u{202f}000", "1\u{202f}234\u{202f}567"]);
    }

    #[test]
    fn a_name_in_capitals_keeps_them() {
        assert_eq!([small("Changed Gate.hor"), small("HUD.hor"), small("")], ["changed Gate.hor", "HUD.hor", ""]);
    }
}
