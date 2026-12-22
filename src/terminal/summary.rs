//! What a command of a terminal tab came to, said in one line above its output: how many errors,
//! how long it took and where the first one is, with what can be done about it. A command can be
//! set to run again whenever a file of the workspace is saved, until it passes.
//!
//! This module only keeps the facts and lays out the line. The shell is read and typed into by
//! [`super::Terminal`].

use glam::Vec2;
use horizon_core::Rect;
use horizon_terminal::problems::ProblemReader;

use super::{TerminalProblem, TerminalTabId};

/// The height of the line.
pub(super) const STRIP_H: f32 = 26.0;
/// The most commands kept, the oldest dropped first.
const MOST_SUMMARIES: usize = 8;
/// The most of a failed command's output kept for an agent to read, in bytes from its end.
const MOST_OUTPUT_BYTES: usize = 6000;
const GAP: f32 = 4.0;

/// A button of the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StripButton {
    Open,
    Rerun,
    AskAgent,
    OnSave,
    Dismiss,
}

impl StripButton {
    /// From right to left, the way they are placed.
    const ALL: [Self; 5] = [
        Self::Dismiss,
        Self::OnSave,
        Self::AskAgent,
        Self::Rerun,
        Self::Open,
    ];

    const fn width(self) -> f32 {
        match self {
            Self::Dismiss => 22.0,
            Self::OnSave => 108.0,
            Self::AskAgent => 76.0,
            Self::Rerun => 52.0,
            Self::Open => 46.0,
        }
    }

    pub(super) const fn label(self, on_save: bool) -> &'static str {
        match self {
            Self::Dismiss => "\u{d7}",
            Self::OnSave if on_save => "\u{2713} Rerun on save",
            Self::OnSave => "Rerun on save",
            Self::AskAgent => "Ask Agent",
            Self::Rerun => "Rerun",
            Self::Open => "Open",
        }
    }
}

/// One command that failed, or that is watched.
#[derive(Debug, Clone)]
pub(super) struct BlockSummary {
    pub(super) tab: TerminalTabId,
    pub(super) command: String,
    pub(super) failed: bool,
    /// Where the first error is, 0-based.
    pub(super) first: Option<(String, usize, usize)>,
    pub(super) rerun_on_save: bool,
    /// Typed again and not done yet.
    pub(super) running: bool,
    /// Shown above the tab's output.
    pub(super) visible: bool,
    /// The end of the output of the last failure.
    pub(super) output: String,
    pub(super) headline: String,
}

impl BlockSummary {
    fn offers(&self, button: StripButton) -> bool {
        match button {
            StripButton::Open => self.failed && self.first.is_some(),
            StripButton::Rerun | StripButton::AskAgent => self.failed,
            StripButton::OnSave | StripButton::Dismiss => true,
        }
    }

    /// Where each button is on `strip`, right to left. Buttons that do not apply are left out.
    pub(super) fn buttons(&self, strip: Rect) -> impl Iterator<Item = (StripButton, Rect)> + '_ {
        let mut right = strip.right() - GAP;
        StripButton::ALL
            .into_iter()
            .filter(|&button| self.offers(button))
            .map(move |button| {
                let width = button.width();
                right -= width;
                let rect = Rect::new(right, strip.y + 3.0, width, strip.height - 6.0);
                right -= GAP;
                (button, rect)
            })
    }

    pub(super) fn button_at(&self, strip: Rect, point: Vec2) -> Option<StripButton> {
        self.buttons(strip)
            .find(|(_, rect)| rect.contains(point))
            .map(|(button, _)| button)
    }
}

/// How a command ended.
pub(super) struct Finished<'a> {
    pub(super) tab: TerminalTabId,
    pub(super) command: &'a str,
    pub(super) code: i32,
    pub(super) seconds: Option<f32>,
    /// Empty for a command that passed.
    pub(super) output: &'a str,
    /// What relative paths in the output are relative to.
    pub(super) folder: Option<&'a str>,
}

/// The summaries of all tabs, and how many commands each tab's shell has finished.
#[derive(Debug, Default)]
pub(super) struct Summaries {
    list: Vec<BlockSummary>,
    seen: Vec<(TerminalTabId, u32)>,
}

impl Summaries {
    /// Whether the shell of `tab` finished a command since it was last asked.
    pub(super) fn note_finished(&mut self, tab: TerminalTabId, finished: u32) -> bool {
        match self.seen.iter_mut().find(|(id, _)| *id == tab) {
            Some((_, seen)) => {
                let more = finished > *seen;
                *seen = finished;
                more
            }
            None => {
                self.seen.push((tab, finished));
                finished > 0
            }
        }
    }

    pub(super) fn record(&mut self, done: &Finished<'_>) {
        if done.command.trim().is_empty() {
            return;
        }
        let at = self
            .list
            .iter()
            .position(|s| s.tab == done.tab && s.command == done.command);
        // The line is about the last command: another one takes it off the screen
        for summary in &mut self.list {
            if summary.tab == done.tab {
                summary.visible = false;
            }
        }
        let took = done
            .seconds
            .map_or_else(String::new, |s| format!(" \u{b7} {s:.1} s"));
        if done.code == 0 {
            // Only a command that failed before has something to say when it passes
            let Some(summary) = at.and_then(|at| self.list.get_mut(at)) else {
                return;
            };
            summary.failed = false;
            summary.running = false;
            summary.visible = true;
            summary.first = None;
            summary.output.clear();
            summary.headline = format!("\u{2713} Passed{took} \u{b7} {}", summary.command);
            return;
        }
        let (errors, first) = errors_of(done.output, done.folder);
        let what = match errors {
            0 => format!("exit code {}", done.code),
            1 => "1 error".to_owned(),
            more => format!("{more} errors"),
        };
        let place = first.as_ref().map_or_else(String::new, |(path, line, _)| {
            format!(" \u{b7} {}:{}", short_path(path, done.folder), line + 1)
        });
        let mut cut = done.output.len().saturating_sub(MOST_OUTPUT_BYTES);
        while !done.output.is_char_boundary(cut) {
            cut += 1;
        }
        let summary = BlockSummary {
            tab: done.tab,
            command: done.command.to_owned(),
            failed: true,
            first,
            rerun_on_save: at.is_some_and(|at| self.list[at].rerun_on_save),
            running: false,
            visible: true,
            output: done.output[cut..].to_owned(),
            headline: format!("\u{2717} {what}{took}{place}"),
        };
        match at {
            Some(at) => self.list[at] = summary,
            None => {
                if self.list.len() >= MOST_SUMMARIES {
                    let oldest = self.list.iter().position(|s| !s.rerun_on_save);
                    self.list.remove(oldest.unwrap_or(0));
                }
                self.list.push(summary);
            }
        }
    }

    /// The summary shown above the output of `tab`.
    pub(super) fn shown(&self, tab: TerminalTabId) -> Option<(usize, &BlockSummary)> {
        self.list
            .iter()
            .enumerate()
            .find(|(_, s)| s.tab == tab && s.visible)
    }

    pub(super) fn get_mut(&mut self, at: usize) -> Option<&mut BlockSummary> {
        self.list.get_mut(at)
    }

    pub(super) fn get(&self, at: usize) -> Option<&BlockSummary> {
        self.list.get(at)
    }

    /// The places of the commands to type again after a save.
    pub(super) fn watched(&self) -> impl Iterator<Item = usize> + '_ {
        self.list
            .iter()
            .enumerate()
            .filter(|(_, s)| s.rerun_on_save && !s.running)
            .map(|(at, _)| at)
    }

    /// Forgets what a closed tab had.
    pub(super) fn forget_tab(&mut self, tab: TerminalTabId) {
        self.list.retain(|s| s.tab != tab);
        self.seen.retain(|(id, _)| *id != tab);
    }
}

/// How many errors the output names, and where the first one is.
fn errors_of(output: &str, folder: Option<&str>) -> (usize, Option<(String, usize, usize)>) {
    let mut text = String::with_capacity(output.len() + 1);
    text.push_str(output);
    // The reader works on whole lines
    text.push('\n');
    let mut found: Vec<TerminalProblem> = Vec::new();
    for raw in ProblemReader::shipped().feed_str(&text) {
        let problem = TerminalProblem::from_horizon(raw, folder);
        if !problem.warning && !found.iter().any(|other| other.same_as(&problem)) {
            found.push(problem);
        }
    }
    let first = found.first().map(|p| (p.path.clone(), p.line, p.column));
    (found.len(), first)
}

/// `path` as it reads from `folder`.
fn short_path<'a>(path: &'a str, folder: Option<&str>) -> &'a str {
    folder
        .and_then(|folder| path.strip_prefix(folder))
        .map_or(path, |rest| rest.trim_start_matches(['/', '\\']))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done<'a>(command: &'a str, code: i32, output: &'a str) -> Finished<'a> {
        Finished {
            tab: TerminalTabId(1),
            command,
            code,
            seconds: Some(1.5),
            output,
            folder: None,
        }
    }

    #[test]
    fn a_failure_is_summed_up_and_turns_green_when_it_passes() {
        let mut summaries = Summaries::default();
        summaries.record(&done("cargo build", 101, "nothing to read"));
        let (at, shown) = summaries.shown(TerminalTabId(1)).expect("shown");
        assert!(shown.failed);
        assert_eq!(shown.headline, "\u{2717} exit code 101 \u{b7} 1.5 s");
        summaries.get_mut(at).expect("kept").rerun_on_save = true;

        summaries.record(&done("ls", 0, ""));
        assert!(summaries.shown(TerminalTabId(1)).is_none());
        assert_eq!(summaries.watched().count(), 1);

        summaries.record(&done("cargo build", 0, ""));
        let (_, shown) = summaries.shown(TerminalTabId(1)).expect("shown again");
        assert!(!shown.failed && shown.rerun_on_save);
    }

    #[test]
    fn only_more_finished_commands_count() {
        let mut summaries = Summaries::default();
        assert!(!summaries.note_finished(TerminalTabId(1), 0));
        assert!(summaries.note_finished(TerminalTabId(1), 1));
        assert!(!summaries.note_finished(TerminalTabId(1), 1));
    }
}
