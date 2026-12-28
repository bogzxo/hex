//! What can be taken back in a chat, turn by turn, and what agents ask beside a line of code, as lines of the list at the top
//! right of what was said.

use horizon_ui::chat::{ChatPast, ChatPastEvent};
use horizon_ui::lists::{LineTool, ListLine};

use super::AgenticEvent;
use crate::agentic::undo::{FileSummary, TurnSummary};
use crate::words::counted;

/// The most typed in a reply.
const MOST_REPLY: usize = 500;

/// A question waiting beside a line of code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRow {
    pub id: u64,
    /// The file's name.
    pub name: String,
    /// 1-based.
    pub line: usize,
    pub question: String,
}

/// What a line of the list is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Name(&'static str),
    Question(u64),
    /// The answers to a question.
    Answers(u64),
    Turn(u32),
    File(u32, usize),
    Hunk(u32, usize, usize),
}

#[derive(Default)]
pub(super) struct Past {
    turns: Vec<TurnSummary>,
    questions: Vec<QuestionRow>,
    /// The turn whose files are shown.
    opened: Option<u32>,
    lines: Vec<Of>,
}

impl Past {
    /// The turns that can still be taken back, newest first.
    pub(super) fn set_turns(&mut self, view: &mut ChatPast, turns: Vec<TurnSummary>) {
        if self.turns != turns {
            self.turns = turns;
            self.fill(view);
        }
    }

    /// The questions that wait for an answer. A new one opens the list, so it isn't missed.
    pub(super) fn set_questions(&mut self, view: &mut ChatPast, questions: Vec<QuestionRow>) {
        if self.questions == questions {
            return;
        }
        let is_asked = questions.iter().any(|new| !self.questions.iter().any(|old| old.id == new.id));
        self.questions = questions;
        self.fill(view);
        if is_asked {
            view.show(true);
        }
    }

    fn says(&self) -> String {
        let questions = (!self.questions.is_empty()).then(|| counted(self.questions.len(), "question"));
        let turns = (!self.turns.is_empty()).then(|| format!("Undo \u{b7} {}", counted(self.turns.len(), "turn")));
        questions.into_iter().chain(turns).collect::<Vec<_>>().join(" \u{b7} ")
    }

    fn fill(&mut self, view: &mut ChatPast) {
        let (of, lines): (Vec<Of>, Vec<ListLine>) = self.lines().into_iter().unzip();
        let before = std::mem::replace(&mut self.lines, of);
        view.set(self.says(), lines, |at| self.lines.iter().position(|now| before.get(at) == Some(now)));
    }

    fn lines(&self) -> Vec<(Of, ListLine)> {
        let named = |name: &'static str| (Of::Name(name), ListLine { name: name.to_owned(), is_label: true, ..ListLine::default() });
        let mut lines = Vec::new();
        if !self.questions.is_empty() {
            lines.push(named("Questions from agents"));
        }
        for asked in &self.questions {
            lines.push((Of::Question(asked.id), ListLine { name: format!("{}:{}  {}", asked.name, asked.line, asked.question), ..ListLine::default() }));
            lines.push((Of::Answers(asked.id), ListLine { tools: ["Yes", "No", "Reply"].map(LineTool::button).to_vec(), ..ListLine::default() }));
        }
        if !self.turns.is_empty() {
            lines.push(named("Turns you can undo"));
        }
        for turn in &self.turns {
            let files = counted(turn.files.len() + turn.of_agents, "file");
            let by_agents = match (turn.files.len(), turn.of_agents) {
                (_, 0) => String::new(),
                (0, _) => " of its agents".to_owned(),
                (_, some) => format!(", {some} of its agents"),
            };
            let is_open = self.opened == Some(turn.number);
            lines.push((
                Of::Turn(turn.number),
                ListLine {
                    name: format!("{}  ({files}{by_agents})", turn.label),
                    opens: (!turn.files.is_empty()).then_some(is_open),
                    keeps_room: true,
                    tools: vec![LineTool::button("Undo turn")],
                    ..ListLine::default()
                },
            ));
            for (at, file) in turn.files.iter().enumerate().filter(|_| is_open) {
                lines.push((Of::File(turn.number, at), line_of(file)));
                // With one change the button of the file does the same.
                let hunks = if file.hunks.len() < 2 { &[] } else { file.hunks.as_slice() };
                lines.extend(hunks.iter().enumerate().map(|(hunk, change)| {
                    let name = format!("line {}  +{} -{}", change.line, change.added, change.removed);
                    (Of::Hunk(turn.number, at, hunk), ListLine { name, depth: 2, is_quiet: true, tools: vec![LineTool::button("Revert")], ..ListLine::default() })
                }));
            }
        }
        lines
    }

    /// What the person wants with a line. One that only shows more or less does so here.
    pub(super) fn wants(&mut self, view: &mut ChatPast, event: ChatPastEvent) -> Option<AgenticEvent> {
        match event {
            ChatPastEvent::Took(at) | ChatPastEvent::Switched(at) => match *self.lines.get(at)? {
                Of::Question(id) => return Some(AgenticEvent::OpenQuestion(id)),
                Of::Turn(turn) => {
                    self.opened = (self.opened != Some(turn)).then_some(turn);
                    self.fill(view);
                }
                _ => {}
            },
            ChatPastEvent::Tool(at, tool) => match *self.lines.get(at)? {
                Of::Answers(id) => match tool {
                    0 => return Some(AgenticEvent::AnswerQuestion { id, answer: "Yes".to_owned() }),
                    1 => return Some(AgenticEvent::AnswerQuestion { id, answer: "No".to_owned() }),
                    _ => view.write(at, "Reply"),
                },
                Of::Turn(turn) => return Some(AgenticEvent::UndoTurn(turn)),
                Of::File(turn, file) => return Some(AgenticEvent::UndoFile { turn, file }),
                Of::Hunk(turn, file, hunk) => return Some(AgenticEvent::UndoHunk { turn, file, hunk }),
                Of::Name(_) | Of::Question(_) => {}
            },
            ChatPastEvent::Wrote(at, text) => {
                let answer: String = text.trim().chars().take(MOST_REPLY).collect();
                if let Some(Of::Answers(id)) = self.lines.get(at)
                    && !answer.is_empty()
                {
                    return Some(AgenticEvent::AnswerQuestion { id: *id, answer });
                }
            }
        }
        None
    }
}

fn line_of(file: &FileSummary) -> ListLine {
    let what = match file {
        FileSummary { undoable: false, .. } => " \u{b7} can't be undone, not recorded",
        FileSummary { created: true, .. } => " \u{b7} new",
        FileSummary { deleted: true, .. } => " \u{b7} deleted",
        _ => "",
    };
    let tools = if file.undoable { vec![LineTool::button("Revert file")] } else { Vec::new() };
    ListLine { name: format!("{}{what}", file.name), depth: 1, tools, ..ListLine::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::undo::HunkSummary;

    fn turn(number: u32, files: Vec<FileSummary>) -> TurnSummary {
        TurnSummary { number, label: format!("Turn {number}"), files, of_agents: 0 }
    }

    fn file(name: &str, undoable: bool, hunks: usize) -> FileSummary {
        let hunks = (0..hunks).map(|at| HunkSummary { line: at + 1, added: 1, removed: 0 }).collect();
        FileSummary { at: 0, path: name.into(), name: name.into(), created: false, deleted: false, undoable, others: Vec::new(), hunks }
    }

    fn says(past: &Past) -> Vec<String> {
        past.lines().into_iter().map(|(_, line)| line.name).collect()
    }

    #[test]
    fn a_turn_opens_to_its_files_and_those_to_their_changes() {
        let (mut past, mut view) = (Past::default(), ChatPast::new());
        past.set_turns(&mut view, vec![turn(2, vec![file("a.hor", true, 2), file("b.png", false, 0)]), turn(1, Vec::new())]);
        assert_eq!((past.says().as_str(), says(&past)), ("Undo \u{b7} 2 turns", vec!["Turns you can undo".to_owned(), "Turn 2  (2 files)".into(), "Turn 1  (0 files)".into()]));
        assert_eq!(past.wants(&mut view, ChatPastEvent::Tool(1, 0)), Some(AgenticEvent::UndoTurn(2)));
        assert_eq!(past.wants(&mut view, ChatPastEvent::Took(1)), None);
        assert_eq!(says(&past)[2..6], ["a.hor", "line 1  +1 -0", "line 2  +1 -0", "b.png \u{b7} can't be undone, not recorded"]);
        assert_eq!(past.wants(&mut view, ChatPastEvent::Tool(2, 0)), Some(AgenticEvent::UndoFile { turn: 2, file: 0 }));
        assert_eq!(past.wants(&mut view, ChatPastEvent::Tool(4, 0)), Some(AgenticEvent::UndoHunk { turn: 2, file: 0, hunk: 1 }));
        past.wants(&mut view, ChatPastEvent::Switched(1));
        assert_eq!(says(&past).len(), 3);
    }

    #[test]
    fn a_question_opens_the_list_and_is_answered_there() {
        let asked = |id| QuestionRow { id, name: "Gate.hor".into(), line: 3, question: "Is this right?".into() };
        let (mut past, mut view) = (Past::default(), ChatPast::new());
        past.set_questions(&mut view, vec![asked(7)]);
        assert!(view.is_open());
        assert_eq!((past.says().as_str(), says(&past)[1].as_str()), ("1 question", "Gate.hor:3  Is this right?"));
        assert_eq!(past.wants(&mut view, ChatPastEvent::Took(1)), Some(AgenticEvent::OpenQuestion(7)));
        let answer = |answer: &str| Some(AgenticEvent::AnswerQuestion { id: 7, answer: answer.into() });
        assert_eq!(past.wants(&mut view, ChatPastEvent::Tool(2, 1)), answer("No"));
        assert_eq!(past.wants(&mut view, ChatPastEvent::Tool(2, 2)), None);
        assert!(view.is_writing());

        // What is typed stays with its question when another one comes above it.
        past.set_questions(&mut view, vec![asked(8), asked(7)]);
        assert!(view.is_writing());
        assert_eq!(past.wants(&mut view, ChatPastEvent::Wrote(4, " Look at line 5 ".into())), answer("Look at line 5"));
        assert_eq!(past.wants(&mut view, ChatPastEvent::Wrote(4, "  ".into())), None);
        past.set_questions(&mut view, Vec::new());
        assert!(!view.is_open());
    }
}
