//! The markers a stopped merge leaves in a file. Each side has its color of the merge editor, and a row above the first marker
//! offers to keep one side or both, as in VS Code. The commands of the merge editor (`vcs::VCS_MERGE_COMMANDS`) work on
//! the text here while that editor isn't open.

use horizon_core::Color;
use horizon_text::{TextEdit, TextPosition};
use horizon_ui::editor::{CodeEditor, CodeLensItem, LineHighlight};
use horizon_ui::look::Family;
use horizon_ui::theme::Tone;

use crate::bridge::AppAction;
use crate::editor::TabId;
use crate::vcs::{GitConflict, GitConflictPick, find_conflicts};

/// Git merges files that people write. A longer text is data, and looking through it after every word would be felt.
const MOST_LINES: usize = 100_000;

/// What is offered above a conflict, with the command that does it.
const OFFERS: [(&str, &str); 4] = [
    ("Accept Current Change", "vcs.merge.accept_current"),
    ("Accept Incoming Change", "vcs.merge.accept_incoming"),
    ("Accept Both Changes", "vcs.merge.accept_both"),
    ("Open Merge Editor", "vcs.show_merge"),
];

/// The conflicts in the text on show.
#[derive(Default)]
pub(super) struct Conflicts {
    seen: Option<(TabId, u64)>,
    found: Vec<GitConflict>,
}

impl Conflicts {
    /// The rows of buttons above the conflicts.
    pub(super) fn offers(&self) -> impl Iterator<Item = CodeLensItem> + '_ {
        let of_one = |at: &GitConflict| {
            let line = at.start;
            OFFERS.map(|(title, command)| CodeLensItem {
                line,
                title: title.to_owned(),
                above: true,
                command: command.to_owned(),
            })
        };
        self.found.iter().flat_map(of_one)
    }

    /// The colours were taken off the lines for something else, and are put back at the next look.
    pub(super) fn paint_again(&mut self) {
        if !self.found.is_empty() {
            self.seen = None;
        }
    }
}

fn conflicts_in(lines: &[String]) -> Vec<GitConflict> {
    // Nearly every text has none, and is left after one look at each line's first letters.
    if lines.len() > MOST_LINES || !lines.iter().any(|line| line.starts_with("<<<<<<<")) {
        return Vec::new();
    }
    find_conflicts(lines)
}

/// The edit that leaves what was picked of a conflict and takes its markers out.
fn settled(lines: &[String], at: GitConflict, pick: GitConflictPick) -> TextEdit {
    let (current, incoming) = (&lines[at.start + 1..at.current_end()], &lines[at.middle + 1..at.end]);
    let none: &[String] = &[];
    let (first, second) = match pick {
        GitConflictPick::Current => (current, none),
        GitConflictPick::Incoming => (incoming, none),
        GitConflictPick::Both => (current, incoming),
        GitConflictPick::BothIncomingFirst => (incoming, current),
    };
    let kept: Vec<&str> = first.iter().chain(second).map(String::as_str).collect();
    let mut text = kept.join("\n");
    let (mut start, mut end) = (TextPosition::new(at.start, 0), TextPosition::new(at.end + 1, 0));
    if at.end + 1 < lines.len() {
        if !kept.is_empty() {
            text.push('\n');
        }
    } else {
        // Nothing follows, so the line break before it goes when nothing is kept.
        end = TextPosition::new(at.end, lines[at.end].len());
        if kept.is_empty() && at.start > 0 {
            start = TextPosition::new(at.start - 1, lines[at.start - 1].len());
        }
    }
    TextEdit { start, end, text }
}

/// The conflict the caret is in, or else the next one, or the last.
fn near(found: &[GitConflict], line: usize) -> Option<GitConflict> {
    found.iter().find(|at| line <= at.end).or(found.last()).copied()
}

fn marks(found: &[GitConflict], [current, incoming, base]: [Color; 3]) -> Vec<LineHighlight> {
    let mut marks = Vec::with_capacity(found.len() * 5);
    for at in found {
        let mut mark = |from: usize, to: usize, color: Color, strong: f32| {
            if from < to {
                marks.push(LineHighlight { line: from, count: to - from, color: color.with_alpha(strong), number: None });
            }
        };
        mark(at.start, at.start + 1, current, 0.30);
        mark(at.start + 1, at.current_end(), current, 0.13);
        mark(at.current_end(), at.middle, base, 0.10);
        mark(at.middle + 1, at.end, incoming, 0.13);
        mark(at.end, at.end + 1, incoming, 0.30);
    }
    marks
}

impl super::HexApp {
    /// Looks for conflicts when the text on show is another one, and colours their lines. In a text without any it looks
    /// once the typing rests. Whether the rows of buttons have to change.
    pub(super) fn conflicts_sync(&mut self, tab: TabId, version: u64, rested: bool) -> bool {
        let seen = self.conflicts.seen;
        let same_tab = seen.is_some_and(|(of, _)| of == tab);
        if seen == Some((tab, version)) || (same_tab && !rested && self.conflicts.found.is_empty()) {
            return false;
        }
        let Some(found) = self.with_mounted_editor(|code| conflicts_in(code.document().lines())) else {
            return false;
        };
        let had_some = !self.conflicts.found.is_empty();
        self.conflicts = Conflicts { seen: Some((tab, version)), found };
        if self.conflicts.found.is_empty() && !had_some {
            return false;
        }
        let theme = self.ui.theme;
        let marks = marks(&self.conflicts.found, [theme.ink_of(Tone::Info), theme.kind(Family::Script), theme.quiet()]);
        self.with_mounted_editor(|code| code.set_line_highlights(marks));
        true
    }

    /// Whether the text on show has a conflict in it.
    pub(super) fn conflicts_are_here(&mut self) -> bool {
        self.with_mounted_editor(|code| !conflicts_in(code.document().lines()).is_empty()).unwrap_or(false)
    }

    /// A command of the merge editor for the conflict at the caret. `false` when the text has none.
    pub(super) fn conflicts_run(&mut self, id: &str) -> bool {
        let pick = match id {
            "vcs.merge.accept_current" => Some(GitConflictPick::Current),
            "vcs.merge.accept_incoming" => Some(GitConflictPick::Incoming),
            "vcs.merge.accept_both" => Some(GitConflictPick::Both),
            "vcs.merge.accept_both_theirs_first" => Some(GitConflictPick::BothIncomingFirst),
            "vcs.merge.next" | "vcs.merge.prev" => None,
            _ => return false,
        };
        let settle = |code: &mut CodeEditor| -> Option<bool> {
            let line = code.caret_position().line;
            let found = conflicts_in(code.document().lines());
            let at = near(&found, line)?;
            let edit = settled(code.document().lines(), at, pick?);
            Some(!code.read_only && code.document_mut().apply_edits(&[edit]))
        };
        if pick.is_some() {
            return match self.with_mounted_editor(settle).flatten() {
                Some(true) => true,
                Some(false) => {
                    self.set_status("This file is read-only", true);
                    true
                }
                None => false,
            };
        }
        let Some(path) = self.editor.active_path().map(std::path::Path::to_path_buf) else { return false };
        let to = self.with_mounted_editor(|code| {
            let line = code.caret_position().line;
            let found = conflicts_in(code.document().lines());
            // Round and round, as in the merge editor.
            let to = if id == "vcs.merge.next" {
                found.iter().find(|at| at.start > line).or(found.first())
            } else {
                found.iter().rfind(|at| at.start < line).or(found.last())
            };
            to.map(|at| at.start)
        });
        let Some(line) = to.flatten() else { return false };
        self.queue.push(AppAction::OpenFileAt { path, line, column: 0 });
        true
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::vcs::settle_conflict;

    const TEXT: &str = "fn name() {\n<<<<<<< HEAD\n    \"rectangle\"\n=======\n    \"box\"\n>>>>>>> feature\n}\n\n\
                        <<<<<<< HEAD\none\n||||||| base\nnone\n=======\n>>>>>>> feature";

    #[test]
    fn a_settled_conflict_leaves_the_picked_lines_and_nothing_else() {
        let lines: Vec<String> = TEXT.split('\n').map(str::to_owned).collect();
        let found = conflicts_in(&lines);
        assert_eq!(found.len(), 2);
        for at in found {
            for pick in [
                GitConflictPick::Current,
                GitConflictPick::Incoming,
                GitConflictPick::Both,
                GitConflictPick::BothIncomingFirst,
            ] {
                let mut text = horizon_text::TextDocument::from_text(TEXT);
                assert!(text.apply_edits(&[settled(&lines, at, pick)]));
                assert_eq!(text.text(), settle_conflict(&lines, at, pick).join("\n"), "{pick:?} of {at:?}");
                text.undo();
                assert_eq!(text.text(), TEXT, "one step back");
            }
        }
    }

    fn run(window: &mut Window, id: &str) {
        app(window).queue.push(AppAction::RunCommand(id.to_owned()));
        window.frame();
        window.frame();
    }

    #[test]
    fn a_conflict_in_an_open_file_is_settled_there() {
        let (mut window, folder) = with_a_file("conflict-in-text");
        let file = app(&mut window).editor.active_path().expect("the file").to_path_buf();
        let offers = |window: &mut Window| {
            let lenses = app(window).with_mounted_editor(|code| code.lenses().to_vec()).expect("an editor");
            lenses.into_iter().filter(|lens| lens.title == "Accept Both Changes").map(|lens| lens.line).collect::<Vec<_>>()
        };
        let text = |window: &mut Window| {
            app(window).with_mounted_editor(|code| code.document().text()).expect("an editor").replace("\r\n", "\n")
        };
        assert!(offers(&mut window).is_empty());
        app(&mut window).with_mounted_editor(|code| code.document_mut().replace(TEXT));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while offers(&mut window) != [1, 8] {
            assert!(std::time::Instant::now() < end, "{:?}", offers(&mut window));
            window.frame();
        }
        let colored = app(&mut window).with_mounted_editor(|code| code.line_highlights().len());
        assert_eq!(colored, Some(8), "the markers, the sides that have lines, and what was there before");

        app(&mut window).queue.push(AppAction::OpenFileAt { path: file, line: 0, column: 0 });
        run(&mut window, "vcs.merge.next");
        run(&mut window, "vcs.merge.accept_incoming");
        let first = "fn name() {\n    \"box\"\n}\n\n";
        assert!(text(&mut window).starts_with(first), "{}", text(&mut window));
        assert_eq!(offers(&mut window), [4], "the other one moved up");
        run(&mut window, "vcs.merge.accept_current");
        assert_eq!(text(&mut window), format!("{first}one"));
        window.frame();
        assert!(offers(&mut window).is_empty());
        let colored = app(&mut window).with_mounted_editor(|code| code.line_highlights().len());
        assert_eq!(colored, Some(0));
        run(&mut window, "vcs.merge.accept_current");
        assert!(app(&mut window).status.message.contains("No conflict in this file"), "{}", app(&mut window).status.message);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
