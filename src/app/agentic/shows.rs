//! What the workspace shows: the chats with their agents, what was said in the chosen one, and what all of them have changed.

use horizon::ui::chat::{ChatCard, ChatCards, ChatRow, ChatSummary};
use horizon::ui::look::Ink;
use horizon::ui::theme::Tone;

use super::*;
use crate::agentic::changed::count;
use crate::agentic::family::{Families, Whole};
use crate::agentic::view::ViewWork;
use crate::app::HexApp;
use crate::words::counted;

/// How many changed files the card of an agent names.
const MOST_FILES: usize = 3;
/// Bytes of a task or an answer that a card takes. It shows only their first lines.
const MOST_SAID: usize = 600;

fn title_of(chat: &Chat) -> String {
    rows::named(chat).to_owned()
}

/// The beginning of a text, as much of it as a card could show.
fn beginning(text: &str) -> String {
    let end = (0..=MOST_SAID.min(text.len())).rev().find(|end| text.is_char_boundary(*end)).unwrap_or(0);
    text[..end].trim().to_owned()
}

/// The first line of what the person said, where the title has only the beginning of it.
fn whole_title(chat: &Chat) -> Option<&str> {
    let asked = chat.messages.iter().find(|message| message.role == Role::User).filter(|message| title_from(&message.text) == chat.title)?;
    asked.text.lines().map(str::trim).find(|line| !line.is_empty()).filter(|_| chat.title.ends_with('…'))
}

/// What does the work of an agent, where that isn't the same as for the one who has started it.
fn named(chat: &Chat, fleet: &Fleet) -> Option<ProviderKind> {
    let above = chat.helper.as_ref().and_then(|helper| fleet.chat(helper.of))?;
    (above.provider != chat.provider).then_some(chat.provider)
}

/// The row where an agent was started, with how it stands now.
fn row_of_agent(whole: &Whole<'_>, asks: Option<&str>, when: String) -> Step {
    let agent = whole.chat;
    let mut step = Step::begins(0, steps::AGENTS, &serde_json::Map::new());
    let mark = match agent.state {
        ChatState::Failed => steps::Mark::Bad,
        ChatState::Waiting => steps::Mark::Asks,
        _ => steps::Mark::Plain,
    };
    step.says = format!("\u{201c}{}\u{201d}", title_of(agent).replace('`', "'"));
    step.result = Some((mark, rows::note_of_agent(whole, asks, None).replace('`', "")));
    step.runs = agent.is_running();
    step.took = when;
    step
}

/// Who has given an agent a message, or a chat the answers of its agents, and when.
fn who_said(chat: &Chat, at: usize, fleet: &Fleet, now: u64) -> String {
    let message = &chat.messages[at];
    let Some(from) = message.from.filter(|_| message.role == Role::User) else { return String::new() };
    let clock = rows::clock(message.at_ms, now);
    let Some(helper) = &chat.helper else { return format!("Its agents answered at {clock}") };
    let who = match fleet.chat(from) {
        Some(above) if above.is_helper() => format!("\u{201c}{}\u{201d}", above.title),
        _ if from == helper.of || fleet.top(chat.id) == from => "The chat".to_owned(),
        _ => "Another agent".to_owned(),
    };
    let is_first = chat.messages[..at].iter().all(|message| message.role != Role::User);
    if is_first { format!("{who} gave it this task at {clock}") } else { format!("{who} wrote this at {clock}") }
}

impl HexApp {
    /// A chat or an agent as the list has it.
    fn agentic_row(&self, families: &Families<'_>, whole: &Whole<'_>, now: u64) -> ViewChat {
        let state = &self.agentic_state;
        let chat = whole.chat;
        let asks = self.agent_tools_wants(chat.id);
        let says = if chat.is_helper() { rows::note_of_agent(whole, asks.as_deref(), named(chat, &state.fleet)) } else { rows::note(whole, asks.as_deref()) };
        let holds = if whole.agents.is_empty() {
            ChatSummary::default()
        } else {
            let (name, note, dot, more) = rows::of_agents(&whole.agents);
            ChatSummary { name, note, tone: dot.look().0, more }
        };
        let group = rows::Part::of(whole, now);
        let name = title_of(chat);
        ViewChat {
            running: chat.is_running(),
            has_messages: !chat.messages.is_empty(),
            has_answer: chat.answer().is_some(),
            has_changes: !whole.changes.is_empty(),
            row: ChatRow {
                id: chat.id,
                of: chat.helper.as_ref().map(|helper| helper.of),
                group: rows::Part::ALL.iter().position(|part| *part == group).unwrap_or_default(),
                tip: format!("{}\n{says}", whole_title(chat).unwrap_or(&name)),
                name,
                says,
                when: self.agentic_when(whole, now),
                dot: rows::dot(whole).look(),
                is_new: chat.unread > 0,
                is_busy: chat.is_running() || families.agents(chat.id).iter().any(|agent| agent.is_running()),
                holds,
            },
        }
    }

    /// When something happened last in a chat. One that asks shows the oldest question, and here how many wait behind it.
    fn agentic_when(&self, whole: &Whole<'_>, now: u64) -> String {
        match self.agent_tools_behind(whole.chat.id) {
            0 => rows::when(whole, now),
            more => format!("{more} more"),
        }
    }

    /// The card of an agent or of a copy of a chat.
    fn agentic_card(&self, whole: &Whole<'_>, depth: usize, now: u64) -> ChatCard {
        let chat = whole.chat;
        let asks = self.agent_tools_wants(chat.id);
        let error = || chat.messages.iter().rev().find(|message| message.error).map(|message| beginning(&message.text));
        let (says, tone) = match chat.state {
            ChatState::Waiting => (rows::note(whole, asks.as_deref()), Tone::Warning),
            ChatState::Failed => (error().unwrap_or_else(|| "it failed".to_owned()), Tone::Danger),
            ChatState::Working | ChatState::Idle => (rows::note(whole, None), Tone::Neutral),
            ChatState::Stopped | ChatState::Done => match chat.answer() {
                Some(answer) => (beginning(answer), Tone::Neutral),
                None => (rows::note(whole, None), Tone::Neutral),
            },
        };
        let quiet = Ink::Tone(Tone::Neutral);
        let mut notes = Vec::new();
        let more = self.agent_tools_behind(chat.id);
        if more > 0 {
            notes.push((counted(more, "more question"), Ink::Tone(Tone::Warning)));
        }
        // Its last words don't tell that somebody stopped it.
        if chat.state == ChatState::Stopped && chat.answer().is_some() {
            notes.push(("stopped".to_owned(), quiet));
        }
        if chat.tokens > 0 {
            let here = if chat.provider == ProviderKind::Local { " on this computer" } else { "" };
            notes.push((format!("{} tokens{here}", rows::about_so_many(chat.tokens)), quiet));
        }
        let paths = whole.paths();
        for path in paths.iter().take(MOST_FILES) {
            let [_, added, removed] = count(whole.changes.iter().map(|(_, change)| *change).filter(|change| change.path == *path));
            notes.push((path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned(), quiet));
            notes.extend((added > 0).then(|| (format!("+{added}"), Ink::Tone(Tone::Success))));
            notes.extend((removed > 0).then(|| (format!("\u{2212}{removed}"), Ink::Tone(Tone::Danger))));
        }
        if paths.len() > MOST_FILES {
            notes.push((format!("and {} more", paths.len() - MOST_FILES), quiet));
        } else if paths.is_empty() {
            let [files, ..] = chat.accepted;
            notes.push((if files > 0 { format!("{} accepted", counted(files, "file")) } else { "changed nothing".to_owned() }, quiet));
        }
        let worked = rows::worked(chat, now);
        let program = chat.provider.title();
        ChatCard {
            id: chat.id,
            depth,
            name: title_of(chat),
            dot: rows::dot(whole).look(),
            when: if worked > 0 { format!("{program}, {}", rows::took(worked)) } else { program.to_owned() },
            task: beginning(chat.task()),
            says,
            tone,
            notes,
        }
    }

    /// What the person reads of a chat in its row and on its card, with what stands at the end of the row.
    #[cfg(test)]
    pub(in crate::app) fn agentic_says_test(&self, chat: u64) -> [String; 3] {
        let families = self.agentic_state.fleet.families();
        let whole = families.whole(chat).expect("the chat");
        let row = self.agentic_row(&families, &whole, 1).row;
        [row.says, row.when, self.agentic_card(&whole, 0, 1).says]
    }

    /// What everybody does who works for the chat at the top, and its copies.
    fn agentic_work(&self, families: &Families<'_>, top: u64, now: u64) -> ViewWork {
        let fleet = &self.agentic_state.fleet;
        let agents = families.agents(top);
        let card = |chat: &Chat, depth: usize| families.whole(chat.id).map(|whole| self.agentic_card(&whole, depth, now));
        let mut cards = Vec::new();
        if !agents.is_empty() {
            cards.push(ChatCards { name: String::new(), cards: agents.iter().filter_map(|agent| card(agent, fleet.depth(agent.id).saturating_sub(1))).collect() });
        }
        let is_copy = |other: &&Chat| other.parent == Some(top) || fleet.chat(top).is_some_and(|chat| chat.parent == Some(other.id));
        let copies: Vec<ChatCard> = fleet.chats.iter().filter(is_copy).filter_map(|copy| card(copy, 0)).collect();
        if !copies.is_empty() {
            cards.push(ChatCards { name: "Copies of this chat".to_owned(), cards: copies });
        }
        let worked: u64 = agents.iter().map(|agent| rows::worked(agent, now)).sum();
        let tokens: u64 = agents.iter().map(|agent| agent.tokens).sum();
        let mut says = Vec::new();
        if !agents.is_empty() {
            says.push(format!("{} of work", rows::took(worked)));
        }
        if tokens > 0 {
            says.push(format!("{} tokens, counted in the chat", rows::about_so_many(tokens)));
        }
        let most = self.agentic_most_agents();
        let rules = format!("Up to {} for a chat at once, fewer if memory is short. None may do more than the chat itself.", if most == 1 { "1 agent works".to_owned() } else { format!("{most} agents work") });
        ViewWork {
            many: agents.len(),
            says: says.join(", "),
            can_stop: agents.iter().any(|agent| agent.is_running()),
            cards,
            foot: if agents.is_empty() { format!("No agent works for this chat. It starts some when parts of its work can be done apart. {rules}") } else { rules },
        }
    }

    pub(super) fn agentic_push_snapshot(&mut self) {
        let Some(id) = self.agentic_state.widget else { return };
        let now = clock_ms();
        self.agentic_compare_scenes();
        let repairs = self.agentic_repairs_by_itself();
        let preview = self.agentic_preview();
        let trouble = self.agentic_trouble();
        let provider = self.agentic_provider();
        let state = &self.agentic_state;
        // What was said is lent to the view, while the rest of the state is written to.
        let fleet = &self.agentic_state.fleet;
        let families = fleet.families();
        let selected = fleet.selected_chat();
        let whole = selected.and_then(|chat| families.whole(chat.id));
        let chats = fleet.visible().into_iter().filter_map(|chat| Some(self.agentic_row(&families, &families.whole(chat.id)?, now)));
        let providers = state.providers.iter().map(|provider| ViewProvider {
            kind: provider.kind,
            title: provider.row_title(),
            ready: provider.status.is_ready(),
            status: provider.status.word().to_owned(),
        });
        let above = selected.into_iter().flat_map(|chat| fleet.line_of(chat.id).into_iter().skip(1));
        let mut above: Vec<(u64, String)> = above.filter_map(|id| Some((id, title_of(fleet.chat(id)?)))).collect();
        above.reverse();
        let of_agent = |agent: Whole<'_>| (agent.chat.id, row_of_agent(&agent, self.agent_tools_wants(agent.chat.id).as_deref(), self.agentic_when(&agent, now)));
        let row = |chat: &Chat, at: usize| ViewRow { agent: chat.messages[at].agent.and_then(|agent| families.whole(agent)).map(of_agent), above: who_said(chat, at, fleet, now) };
        let has_row = |message: &Message| message.agent.is_some() || message.from.is_some() && message.role == Role::User;
        let with_row = selected.into_iter().flat_map(|chat| chat.messages.iter().enumerate().filter(|(_, message)| has_row(message)).map(move |(at, _)| (chat, at)));
        let said = ViewSaid {
            messages: selected.map(|chat| chat.messages.as_slice()).unwrap_or_default(),
            rows: with_row.map(|(chat, at)| (at, row(chat, at))).collect(),
            changes: whole.iter().flat_map(|whole| &whole.changes).map(|(_, change)| *change).collect(),
        };
        let seen = selected.map(saw::of).unwrap_or_default().into_iter().map(|saw| ViewSaw { good: saw.good, runs: false, when: rows::clock(saw.at_ms, now), says: saw.says });
        let looks = selected.and_then(saw::runs).map(|says| ViewSaw { good: None, runs: true, says: says.to_owned(), when: "now".to_owned() });

        let model = selected.map_or("", |chat| chat.model.as_str());
        let model_options = self.agentic_model_options(provider);
        let named = model_options.iter().find(|(value, _)| !model.is_empty() && value == model).map(|(_, name)| name.clone());
        // One that the program doesn't offer any more is called as it was chosen.
        let model_label = named.unwrap_or_else(|| if model.is_empty() { BY_ITSELF.to_owned() } else { model.to_owned() });
        let (effort_index, efforts) = self.agentic_efforts();
        let works = selected.is_some_and(|chat| if chat.is_inside() { chat.is_running() } else { state.turns.contains_key(&chat.id) });
        let snapshot = ViewSnapshot {
            chats: chats.collect(),
            providers: providers.collect(),
            provider,
            selected_chat: fleet.selected,
            above,
            agent: selected.filter(|chat| chat.is_helper()).map(Chat::is_inside),
            title: selected.map(title_of).unwrap_or_default(),
            about: selected.map(|chat| rows::about(chat, families.taken(chat.id).0, now)).unwrap_or_default(),
            trouble,
            asks: selected.map(|chat| self.agent_tools_asks(chat.id)).unwrap_or_default(),
            queued: selected.map(|chat| chat.queued.clone()).unwrap_or_default(),
            side: state.side,
            preview,
            scenes: state.scenes.found.clone(),
            unsure: whole.as_ref().map(|whole| self.agentic_unsure(whole)).unwrap_or_default(),
            plan: selected.map(|chat| chat.plan.clone()).unwrap_or_default(),
            saw: seen.chain(looks).collect(),
            frames: selected.and_then(saw::frames).map(|frames| shown_frames(&frames, now)),
            work: selected.map(|chat| self.agentic_work(&families, fleet.top(chat.id), now)).unwrap_or_default(),
            repairs,
            model_label,
            model_value: model.to_owned(),
            model_options,
            effort_label: effort_name(&efforts[effort_index]),
            effort_index,
            effort_options: efforts.iter().map(|word| effort_name(word)).collect(),
            mode_value: selected.map_or(PermissionMode::Auto, |chat| chat.mode),
            has_commands: state.offered.contains_key(&provider),
            running: works,
            can_stop: works || selected.is_some_and(|chat| chat.lacks.is_some()) || whole.is_some_and(|whole| whole.agents.iter().any(|agent| agent.is_running())),
            fleet_visible: !state.fleet_hidden,
            filter_active: !fleet.filter.trim().is_empty(),
        };
        if let Some(view) = self.ui.get_mut::<AgenticView>(id) {
            self.agentic_state.shown.fill(view, snapshot, &said);
        }
    }
}
