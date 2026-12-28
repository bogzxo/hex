//! What the Time Machine has of the file in front, from the newest save on, with the lines that came and went with each.

use std::path::Path;
use std::rc::Rc;

use horizon_ui::lists::{LineSource, ListLine};
use horizon_ui::menus::MenuEntries;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Parts, Rows, Said, View, ViewModel};
use horizon_ui::{Action, EventCtx};

use crate::app::dawn_extras::{Kept, ago};

const LIST: &str = "saves";

#[derive(Default)]
struct Lines {
    kept: Vec<Kept>,
    /// The lines that came and went with each, `None` for the first save. Shorter while they aren't counted yet.
    changes: Vec<Option<[usize; 2]>>,
}

impl LineSource for Lines {
    fn count(&self) -> usize {
        self.kept.len()
    }

    fn line(&self, at: usize) -> ListLine {
        let [came, went] = self.changes.get(at).copied().flatten().unwrap_or_default();
        let says = [(came, '+', Tone::Success), (went, '\u{2212}', Tone::Danger)];
        ListLine {
            name: ago(self.kept[at].when),
            says: says.into_iter().filter(|(count, ..)| *count > 0).map(|(count, sign, tone)| (format!("{sign}{count}"), tone)).collect(),
            ..ListLine::default()
        }
    }

    fn is_head(&self, _at: usize) -> bool {
        false
    }

    /// A save that comes on top leaves the ones that are read where they are.
    fn id(&self, at: usize) -> Option<u64> {
        Some(self.kept[at].when)
    }

    fn parent(&self, _at: usize) -> Option<usize> {
        None
    }
}

pub(in crate::app) type TimeMachinePanel = View<TimeMachine>;

/// It asks with [`Action::Selected`] to compare a save with the file, and with [`Action::Command`] to put one back.
#[derive(Default)]
pub(in crate::app) struct TimeMachine {
    lines: Rc<Lines>,
    /// The save that is lit, by when it was.
    lit: Option<u64>,
    asks: Asks,
}

/// What the menu of a save offers.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) enum Pick {
    Compare(usize),
    PutBack(usize),
}

impl TimeMachine {
    pub(super) fn set(&mut self, kept: Vec<Kept>, changes: Vec<Option<[usize; 2]>>) {
        self.lines = Rc::new(Lines { kept, changes });
    }

    pub(super) fn file(&self, at: usize) -> Option<&Path> {
        Some(&self.lines.kept.get(at)?.file)
    }
}

impl ViewModel for TimeMachine {
    type Pick = Pick;

    fn build(&self, parts: &mut Parts) {
        let lit = self.lines.kept.iter().position(|kept| Some(kept.when) == self.lit);
        let lines = Rc::clone(&self.lines) as Rc<dyn LineSource>;
        parts.list(LIST, Rows::new(lines).chosen(lit).empty("No history yet. It is recorded from the next save.").offer("Restore"));
    }

    fn heard(&mut self, _part: &'static str, said: Said, ctx: &mut EventCtx) {
        match said {
            Said::Chose(line) => self.lit = line.and_then(|line| Some(self.lines.kept.get(line)?.when)),
            Said::Took(line, _) => ctx.emit(Action::Selected(line)),
            Said::Offered(line) => ctx.emit(Action::Command(line as u64)),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn menu(&self, _part: &'static str, at: Option<usize>) -> MenuEntries<Pick> {
        let mut entries = MenuEntries::new();
        if let Some(at) = at {
            entries.add("Compare with Current", Pick::Compare(at));
            entries.add("Restore", Pick::PutBack(at));
        }
        entries
    }

    fn picked(&mut self, pick: Pick, ctx: &mut EventCtx) {
        ctx.emit(match pick {
            Pick::Compare(at) => Action::Selected(at),
            Pick::PutBack(at) => Action::Command(at as u64),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_that_is_new_leaves_the_light_where_it_was() {
        let kept = |whens: &[u64]| whens.iter().map(|&when| Kept { file: format!("{when}.snap").into(), when, bytes: 1 }).collect::<Vec<_>>();
        let mut saves = TimeMachine::default();
        saves.set(kept(&[20, 10]), vec![Some([2, 0]), None]);
        let says = |saves: &TimeMachine, at: usize| saves.lines.line(at).says;
        assert_eq!((says(&saves, 0), says(&saves, 1)), (vec![("+2".to_owned(), Tone::Success)], Vec::new()));
        saves.lit = Some(10);
        let mut panel = TimeMachinePanel::of(saves);
        assert_eq!(panel.list(LIST).and_then(|list| list.chosen()), Some(1));
        panel.set(kept(&[30, 20, 10]), Vec::new());
        assert_eq!((panel.file(0), panel.file(9)), (Some(Path::new("30.snap")), None));
        assert_eq!(panel.lines.id(2), Some(10));
    }
}
