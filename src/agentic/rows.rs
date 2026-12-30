//! What the list of chats and the line above a chat say about it, in words: which part of the list it is in, what it does at the
//! moment, how long it has worked. It is worked out from the chat, so an agent has no say in it.

use chrono::{DateTime, Local, TimeZone as _};
use horizon_ui::theme::Tone;

use super::changed;
use super::family::{Lack, Whole};
use super::model::{Chat, ChatState, PlanState, ProviderKind, Role};
use super::steps::{AGENTS, Step};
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
            Self::NeedsYou => "Needs Input",
            Self::AtWork => "Running",
            Self::Today => "Finished Today",
            Self::Before => "Older",
        }
    }

    /// The part a chat is in with those who work for it: if one of them needs the person, the chat does. A new one, in which nobody
    /// has said anything, is among those of today.
    #[must_use]
    pub fn of(whole: &Whole<'_>, now_ms: u64) -> Self {
        let is = |state: ChatState| is_any(whole, state);
        if needs_you(whole) {
            Self::NeedsYou
        } else if is(ChatState::Working) {
            Self::AtWork
        } else if local(last_of(whole)).date_naive() == local(now_ms).date_naive() {
            Self::Today
        } else {
            Self::Before
        }
    }
}

/// What the dot in front of a chat says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Needs,
    Works,
    /// It has changed something, or was to do a part of the work and has done it.
    Changed,
    /// It has only said something, or nothing yet.
    Said,
    Failed,
}

impl Dot {
    /// Its color, and whether it is filled.
    #[must_use]
    pub const fn look(self) -> (Tone, bool) {
        match self {
            Self::Needs => (Tone::Warning, true),
            Self::Works => (Tone::Info, true),
            Self::Changed => (Tone::Success, true),
            Self::Said => (Tone::Neutral, false),
            Self::Failed => (Tone::Danger, true),
        }
    }
}

/// Whether the chat or one of its agents is in this state.
fn is_any(whole: &Whole<'_>, state: ChatState) -> bool {
    whole.chat.state == state || whole.agents.iter().any(|agent| agent.state == state)
}

/// Whether the chat or one of its agents waits for the person.
fn needs_you(whole: &Whole<'_>) -> bool {
    is_any(whole, ChatState::Waiting) || whole.chat.asks || whole.agents.iter().any(|agent| agent.asks)
}

#[must_use]
pub fn dot(whole: &Whole<'_>) -> Dot {
    let (chat, is) = (whole.chat, |state: ChatState| is_any(whole, state));
    match chat.state {
        _ if needs_you(whole) => Dot::Needs,
        _ if is(ChatState::Working) => Dot::Works,
        // An agent that failed is told of below the chat, which may have found another way.
        ChatState::Failed => Dot::Failed,
        _ if !whole.changes.is_empty() || chat.accepted[0] > 0 => Dot::Changed,
        ChatState::Done if chat.is_helper() => Dot::Changed,
        _ => Dot::Said,
    }
}

/// What a chat is called.
#[must_use]
pub fn named(chat: &Chat) -> &str {
    if chat.title.is_empty() { "New chat" } else { &chat.title }
}

fn local(ms: u64) -> DateTime<Local> {
    i64::try_from(ms).ok().and_then(|ms| Local.timestamp_millis_opt(ms).single()).unwrap_or_default()
}

/// When something was last said or done in it.
#[must_use]
pub fn last_ms(chat: &Chat) -> u64 {
    chat.messages.last().map_or(chat.started_ms, |last| last.at_ms.max(chat.started_ms))
}

fn last_of(whole: &Whole<'_>) -> u64 {
    whole.agents.iter().map(|agent| last_ms(agent)).fold(last_ms(whole.chat), u64::max)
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
pub fn when(whole: &Whole<'_>, now_ms: u64) -> String {
    let (chat, last) = (whole.chat, last_of(whole));
    match Part::of(whole, now_ms) {
        Part::NeedsYou | Part::AtWork => {
            let began = chat.turn_began_ms.or_else(|| whole.agents.iter().filter_map(|agent| agent.turn_began_ms).min());
            lasting(now_ms.saturating_sub(began.unwrap_or(last)))
        }
        // How long an agent took says more than when it was, which its chat says.
        Part::Today | Part::Before if chat.is_helper() && chat.worked_ms > 0 => took(chat.worked_ms),
        Part::Today | Part::Before => clock(last, now_ms),
    }
}

/// `40 s` or `4 min`.
#[must_use]
pub fn took(ms: u64) -> String {
    if ms < 60_000 { format!("{} s", ms.div_ceil(1000)) } else { lasting(ms) }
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

/// What it does at the moment, if it has done anything since the person spoke.
fn does(chat: &Chat) -> Option<String> {
    let mut since = chat.messages.iter().rev().take_while(|message| message.role != Role::User);
    let last = since.find(|message| message.role == Role::Tool)?;
    // The marks around code mean nothing in a line that has none.
    Some(small(&last.step.as_ref().map_or_else(|| Step::of_own(&last.text).says, |step| step.says.clone())).replace('`', ""))
}

/// Whether it does nothing until its agents are done.
#[must_use]
pub fn waits_for(Whole { chat, agents, .. }: &Whole<'_>) -> bool {
    let last = chat.messages.iter().rev().find(|message| matches!(message.role, Role::Tool | Role::User));
    let started = last.is_some_and(|message| message.agent.is_some() || message.step.as_ref().is_some_and(|step| step.tool == AGENTS && step.runs));
    agents.iter().any(|agent| agent.is_running()) && (!chat.is_running() || started)
}

/// The second line of the row of an agent. `named` is what does its work, where that isn't the same as for its chat.
#[must_use]
pub fn note_of_agent(whole: &Whole<'_>, asks: Option<&str>, named: Option<ProviderKind>) -> String {
    let agent = whole.chat;
    let says = match agent.state {
        _ if agent.asks => note(whole, asks),
        ChatState::Stopped | ChatState::Done => {
            let [files, added, removed] = match count(whole) {
                [0, ..] => agent.accepted,
                changed => changed,
            };
            let ended = if agent.state == ChatState::Stopped { "stopped" } else { "answered" };
            match files {
                0 => format!("{ended}, no changes"),
                _ => format!("{ended}, {}{}", counted(files, "file"), lines(added, removed)),
            }
        }
        _ => note(whole, asks),
    };
    let who = match named {
        Some(ProviderKind::Local) => "local model",
        Some(other) => other.title(),
        None => return says,
    };
    match agent.state {
        state if agent.asks || state == ChatState::Waiting => format!("{who} {says}"),
        ChatState::Working if says.starts_with("step ") => format!("{who}: {says}"),
        ChatState::Working => format!("{who} {says}"),
        _ => says,
    }
}

/// What the line says that stands for the agents of a chat: how many there are, and in the color of `Dot` what the person should see
/// even if it is folded, with the rest behind it.
#[must_use]
pub fn of_agents(agents: &[&Chat]) -> (String, String, Dot, String) {
    let count = |state: ChatState| agents.iter().filter(|agent| agent.state == state && !agent.asks && agent.lacks.is_none()).count();
    let [failed, works, stopped] = [ChatState::Failed, ChatState::Working, ChatState::Stopped].map(count);
    let needs = agents.iter().filter(|agent| agent.asks || agent.state == ChatState::Waiting && agent.lacks.is_none()).count();
    let waits = agents.iter().filter(|agent| agent.lacks.is_some()).count();
    let mut says = Vec::new();
    if needs > 0 {
        says.push((format!("{needs} {} you", if needs == 1 { "needs" } else { "need" }), Dot::Needs));
    }
    if failed > 0 {
        says.push((format!("{failed} failed"), Dot::Failed));
    }
    if works > 0 {
        says.push((format!("{works} running"), Dot::Said));
    }
    if waits > 0 {
        says.push((format!("{waits} {}", if waits == 1 { "waits" } else { "wait" }), Dot::Said));
    }
    if says.is_empty() {
        says.push((if stopped > 0 { format!("{stopped} stopped") } else { "done".to_owned() }, Dot::Said));
    }
    let (first, dot) = says.remove(0);
    let more: Vec<String> = says.into_iter().map(|(says, _)| says).collect();
    (format!("{},", counted(agents.len(), "agent")), first, dot, more.join(", "))
}

fn count(whole: &Whole<'_>) -> [usize; 3] {
    changed::count(whole.changes.iter().map(|(_, change)| *change))
}

/// The second line of its row. `asks` is what it waits for.
#[must_use]
pub fn note(whole: &Whole<'_>, asks: Option<&str>) -> String {
    let chat = whole.chat;
    let last = |role: Role| chat.messages.iter().rev().find(|message| message.role == role);
    // A question can also be open where no turn runs.
    let state = if chat.asks { ChatState::Waiting } else { chat.state };
    match state {
        ChatState::Waiting => asks.map_or_else(|| "waiting for input".to_owned(), small),
        _ if chat.lacks.is_some() => chat.lacks.map_or("", Lack::says).to_owned(),
        _ if waits_for(whole) => "waiting for its agents".to_owned(),
        ChatState::Idle => "no messages".to_owned(),
        ChatState::Working => {
            let step = plan_of(chat).map(|[at, of]| format!("step {at} of {of}"));
            match (does(chat), step) {
                (Some(does), Some(step)) => format!("{does}, {step}"),
                (Some(one), None) | (None, Some(one)) => one,
                (None, None) => "thinks".to_owned(),
            }
        }
        ChatState::Failed => {
            let why = chat.messages.iter().rev().find(|message| message.error).and_then(|message| message.text.lines().next());
            why.map_or_else(|| "failed".to_owned(), str::to_owned)
        }
        ChatState::Stopped | ChatState::Done => {
            let [files, added, removed] = count(whole);
            let begin = if chat.state == ChatState::Stopped { "stopped, " } else { "" };
            if files > 0 {
                format!("{begin}pending review, {}{}", counted(files, "file"), lines(added, removed))
            } else if chat.accepted[0] > 0 {
                let [files, added, removed] = chat.accepted;
                format!("{begin}accepted, {}{}", counted(files, "file"), lines(added, removed))
            } else if last(Role::Agent).is_some() {
                format!("{begin}answered, no changes")
            } else {
                format!("{begin}no changes")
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

/// How long its turns have taken, with the one that runs.
#[must_use]
pub fn worked(chat: &Chat, now_ms: u64) -> u64 {
    chat.worked_ms + chat.turn_began_ms.map_or(0, |began| now_ms.saturating_sub(began))
}

/// Without what changes with every word, which nobody reads.
#[must_use]
pub fn about_so_many(tokens: u64) -> String {
    let step = match tokens {
        0..1000 => 1,
        1000..100_000 => 100,
        _ => 1000,
    };
    thousands(tokens / step * step)
}

/// The line behind the title, with the `tokens` that it and its agents have taken: when it began, how long it has worked, and what it has taken.
#[must_use]
pub fn about(chat: &Chat, tokens: u64, now_ms: u64) -> String {
    if chat.messages.is_empty() {
        return String::new();
    }
    let mut says = Vec::new();
    if chat.is_helper() {
        says.push(chat.provider.title().to_owned());
    }
    if let Some(lacks) = chat.lacks {
        says.push(lacks.says().to_owned());
    } else if chat.started_ms >= FIRST_MS {
        says.push(format!("began {}", clock(chat.started_ms, now_ms)));
    }
    let worked = worked(chat, now_ms);
    if worked > 0 {
        says.push(format!("{} runtime", took(worked)));
    }
    if tokens > 0 {
        says.push(format!("{} tokens", about_so_many(tokens)));
    }
    let [used, fits] = chat.context;
    if used > 0 && fits > 0 {
        says.push(format!("context {}% used", (used * 100 / fits).min(100)));
    }
    says.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::family::Families;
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

    /// The chat alone, without agents.
    fn alone(chat: &Chat) -> Whole<'_> {
        Families::of(std::slice::from_ref(chat)).whole(chat.id).unwrap()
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
            assert_eq!(Part::of(&alone(&chat(state)), now), part, "{state:?}");
        }
    }

    /// The chat goes where the person is needed, with all that belongs to it.
    #[test]
    fn a_chat_stands_where_its_agents_need_it() {
        use ChatState::{Done, Failed, Idle, Stopped, Waiting, Working};
        for (top, agent, part, looks) in [
            (Working, Waiting, Part::NeedsYou, Dot::Needs),
            (Done, Waiting, Part::NeedsYou, Dot::Needs),
            (Failed, Waiting, Part::NeedsYou, Dot::Needs),
            (Waiting, Done, Part::NeedsYou, Dot::Needs),
            (Done, Working, Part::AtWork, Dot::Works),
            (Stopped, Working, Part::AtWork, Dot::Works),
            (Idle, Working, Part::AtWork, Dot::Works),
            (Working, Failed, Part::AtWork, Dot::Works),
            (Done, Done, Part::Today, Dot::Said),
            (Done, Failed, Part::Today, Dot::Said),
            (Failed, Done, Part::Today, Dot::Failed),
            (Stopped, Stopped, Part::Today, Dot::Said),
        ] {
            let mut fleet = Fleet::default();
            let id = fleet.new_chat(ProviderKind::Codex, noon());
            let first = fleet.new_helper(id, None, "One", "Look", noon()).expect("an agent");
            let below = fleet.new_helper(first, None, "Two", "Look", noon()).expect("an agent of it");
            for (id, state) in [(id, top), (first, Done), (below, agent)] {
                fleet.chat_mut(id).expect("it is there").state = state;
            }
            let whole = fleet.families().whole(id).expect("the chat");
            assert_eq!((Part::of(&whole, noon()), dot(&whole)), (part, looks), "{top:?} with {agent:?}");
        }
    }

    #[test]
    fn the_line_for_all_agents_says_first_what_the_person_should_see() {
        use ChatState::{Done, Failed, Stopped, Waiting, Working};
        let says = |states: &[ChatState]| {
            let chats: Vec<Chat> = states.iter().map(|state| chat(*state)).collect();
            let (name, says, dot, more) = of_agents(&chats.iter().collect::<Vec<_>>());
            (format!("{name} {says}{}{more}", if more.is_empty() { "" } else { ", " }), dot)
        };
        assert_eq!(says(&[Done, Done, Done]), ("3 agents, done".to_owned(), Dot::Said));
        assert_eq!(says(&[Done]), ("1 agent, done".to_owned(), Dot::Said));
        assert_eq!(says(&[Done, Stopped]), ("2 agents, 1 stopped".to_owned(), Dot::Said));
        assert_eq!(says(&[Working, Waiting, Failed, Working]), ("4 agents, 1 needs you, 1 failed, 2 running".to_owned(), Dot::Needs));
        assert_eq!(says(&[Failed, Done]), ("2 agents, 1 failed".to_owned(), Dot::Failed));

        let mut agents = [Working, Working, Working].map(chat);
        agents[1].lacks = Some(Lack::Place);
        agents[2].lacks = Some(Lack::Memory);
        let (name, first, _, more) = of_agents(&agents.iter().collect::<Vec<_>>());
        assert_eq!([name, first, more], ["3 agents,", "1 running", "2 wait"]);
    }

    #[test]
    fn an_agent_that_hasn_t_begun_says_what_it_waits_for() {
        let mut waits = chat(ChatState::Working);
        waits.lacks = Some(Lack::Memory);
        assert_eq!(note_of_agent(&alone(&waits), None, None), "waiting for memory");
        assert_eq!(note_of_agent(&alone(&waits), None, Some(ProviderKind::Codex)), format!("{} waiting for memory", ProviderKind::Codex.title()));
        assert_eq!(about(&waits, 0, noon()), "waiting for memory");
        waits.lacks = Some(Lack::Place);
        assert_eq!(note(&alone(&waits), None), "waiting for another agent to finish");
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
        assert_eq!(when(&alone(&works), noon()), "now");
        works.turn_began_ms = Some(noon() - 11 * 60_000);
        assert_eq!(when(&alone(&works), noon()), "11 min");
        works.turn_began_ms = Some(noon() - 150 * 60_000);
        assert_eq!(when(&alone(&works), noon()), "2 h");
        assert_eq!(when(&alone(&chat(ChatState::Done)), noon()), "11:00");
    }

    #[test]
    fn the_second_line_says_what_it_does_or_did() {
        assert_eq!(note(&alone(&chat(ChatState::Waiting)), Some("Wants to run `hidl test`")), "wants to run `hidl test`");
        let mut works = chat(ChatState::Working);
        assert_eq!(note(&alone(&works), None), "thinks");
        let item = |state| PlanItem { text: String::new(), state };
        works.plan = vec![item(PlanState::Done), item(PlanState::Active), item(PlanState::Pending)];
        assert_eq!(note(&alone(&works), None), "step 2 of 3");

        let mut done = chat(ChatState::Done);
        assert_eq!(note(&alone(&done), None), "no changes");
        done.messages.push(Message::new(Role::Agent, "It opens to the inside.", noon()));
        assert_eq!(note(&alone(&done), None), "answered, no changes");
        let change = |path: &str| FileChange { path: path.into(), tool: "Edit".into(), old: "a".into(), new: "a\nb\nc".into(), ..FileChange::default() };
        done.changes = vec![change("Gate.hor"), change("Gate.hor"), change("Lamp.hor")];
        assert_eq!(note(&alone(&done), None), "pending review, 2 files, +6");
        done.changes.clear();
        done.accepted = [1, 14, 3];
        assert_eq!(note(&alone(&done), None), "accepted, 1 file, +14 \u{2212}3");

        let mut failed = chat(ChatState::Failed);
        let mut why = Message::new(Role::Notice, "Nobody is signed in.\nMore of it", noon());
        why.error = true;
        failed.messages.push(why);
        assert_eq!(note(&alone(&failed), None), "Nobody is signed in.");
    }

    #[test]
    fn the_line_behind_the_title_leaves_out_what_isn_t_known() {
        let mut chat = chat(ChatState::Done);
        assert_eq!(about(&chat, 0, noon()), "began 11:00");
        chat.worked_ms = 12_400;
        assert_eq!(about(&chat, 0, noon()), "began 11:00, 13 s runtime");
        chat.worked_ms = 3 * 60_000;
        chat.context = [32_000, 200_000];
        assert_eq!(about(&chat, 31_234, noon()), "began 11:00, 3 min runtime, 31\u{202f}200 tokens, context 16% used");
        chat.messages.clear();
        assert_eq!(about(&chat, 0, noon()), "");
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
