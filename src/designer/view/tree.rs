//! The Hierarchy: what is in the layout, and what is in what.

use std::rc::Rc;

use horizon_ui::controls::Tool;
use horizon_ui::look::{Icon, Ink};
use horizon_ui::lists::{Landing, LinePart, LineSign, LineTool, ListLine, Taken};
use horizon_ui::theme::Tone;
use horizon_ui::view::{Field, Parts, Rows, Said, Side};

use super::{Change, Designer, FILTER, TREE, TREE_HEAD, catalog};
use crate::designer::extras;
use crate::designer::session::TreeRow;
use crate::designer::shape::is_valid_name;

/// The icons of a line, from the left.
const HIDE: usize = 0;

impl Designer {
    pub(super) fn hierarchy(&self, parts: &mut Parts) {
        let count = self.session.shape().parts.len();
        let count = if count == 0 { Vec::new() } else { vec![Tool::words(count.to_string())] };
        parts.head(TREE_HEAD, "Hierarchy", count);
        parts.field(FILTER, Field { hint: "Search components", is_search: true, ..Field::new(&self.filter) });
        let rows = self.rows();
        let primary = self.session.primary().map(|part| &part.name);
        let chosen = rows.iter().position(|row| Some(&row.name) == primary);
        let empty = if self.filter.trim().is_empty() { "No components" } else { "No matching components" };
        let lines: Vec<_> = rows.iter().map(|row| self.line(row)).collect();
        parts.list(TREE, Rows::new(Rc::new(lines)).chosen(chosen).several().empty(empty).wrong(self.wrong_name.clone()));
    }

    /// The components that have a line at the moment. A search finds those in closed ones too.
    pub(super) fn rows(&self) -> Vec<TreeRow> {
        let rows = self.session.tree();
        if !self.filter.trim().is_empty() {
            return extras::filter_rows(&rows, &self.filter);
        }
        let mut closed = None;
        let is_there = |row: &TreeRow| {
            if closed.is_some_and(|depth| row.depth > depth) {
                return false;
            }
            closed = (row.has_children && self.collapsed.contains(&row.name)).then_some(row.depth);
            true
        };
        rows.into_iter().filter(is_there).collect()
    }

    fn line(&self, row: &TreeRow) -> ListLine {
        let (icon, family) = catalog::kind_look(&row.kind);
        let (is_hidden, is_locked) = (self.hidden.contains(&row.name), self.locked.contains(&row.name));
        let is_searched = !self.filter.trim().is_empty();
        let hide = if is_hidden { (Icon::EYE_OFF, "Show on Canvas") } else { (Icon::EYE, "Hide on Canvas") };
        let lock = if is_locked { "Unlock on Canvas" } else { "Lock on Canvas" };
        ListLine {
            sign: Some(LineSign::Icon(icon, Ink::Kind(family))),
            name: row.name.clone(),
            says: vec![(row.kind.clone(), Tone::Neutral)],
            depth: row.depth,
            opens: (row.has_children && !is_searched).then(|| !self.collapsed.contains(&row.name)),
            keeps_room: true,
            is_selected: self.session.is_selected(&row.name),
            is_quiet: is_hidden,
            tools: vec![LineTool::new(hide.0, hide.1).on(is_hidden), LineTool::new(Icon::LOCK, lock).on(is_locked)],
            ..ListLine::default()
        }
    }

    pub(super) fn name_in(&self, line: usize) -> Option<String> {
        self.rows().into_iter().nth(line).map(|row| row.name)
    }

    pub(super) fn tip_of_line(&self, line: usize) -> Option<String> {
        let row = self.rows().into_iter().nth(line)?;
        let what = catalog::describe_kind(&row.kind);
        (!what.is_empty()).then(|| format!("{}, {}. {what}.", row.name, row.kind))
    }

    pub(super) fn tree_says(&mut self, said: Said) {
        match said {
            Said::Chose(at) => {
                self.before = Some(self.session.selection().to_vec());
                self.choose(at.and_then(|at| self.name_in(at)).into_iter().collect());
            }
            Said::Took(at, how) => {
                if let Some(name) = self.name_in(at) {
                    self.take(at, name, how);
                }
            }
            Said::Switched(at) => {
                if let Some(name) = self.name_in(at)
                    && !self.collapsed.remove(&name)
                {
                    self.collapsed.insert(name);
                }
            }
            Said::Tool(at, which) => {
                if let Some(name) = self.name_in(at) {
                    let of = if which == HIDE { &mut self.hidden } else { &mut self.locked };
                    if !of.remove(&name) {
                        of.insert(name);
                    }
                }
            }
            Said::Writing(name) => {
                let from = self.session.primary().map(|part| part.name.clone());
                self.wrong_name = self.wrong_name_for(&name, from.as_deref());
            }
            Said::Wrote(at, name) => {
                self.wrong_name = None;
                let from = self.name_in(at);
                if let Some(from) = from.filter(|from| *from != name) {
                    self.rename(from, name.trim());
                }
            }
            Said::GaveUp => self.wrong_name = None,
            Said::Lifted(at) => {
                self.carried = self.name_in(at);
                // The press that began it was for this one alone, and the others that were chosen stay so.
                if let (Some(before), Some(name)) = (self.before.take(), &self.carried)
                    && before.contains(name)
                {
                    self.choose(before);
                }
            }
            Said::Dropped { lands, .. } => self.put_down(lands),
            _ => {}
        }
    }

    fn take(&mut self, at: usize, name: String, how: Taken) {
        match how {
            Taken::Also => {
                let mut names = self.session.selection().to_vec();
                let had = names.len();
                names.retain(|chosen| *chosen != name);
                if names.len() == had {
                    names.push(name);
                }
                self.choose(names);
            }
            Taken::UpTo => {
                let rows = self.rows();
                let from = self.session.primary().and_then(|part| rows.iter().position(|row| row.name == part.name));
                let (first, last) = (from.unwrap_or(at).min(at), from.unwrap_or(at).max(at));
                let mut names: Vec<_> = rows[first..=last].iter().map(|row| row.name.clone()).collect();
                // The one it began with stays the one whose values are shown.
                if first == at {
                    names.reverse();
                }
                names.rotate_left(1);
                self.choose(names);
            }
            Taken::Pressed => self.choose(vec![name]),
            Taken::Twice | Taken::Entered | Taken::Beside => {
                self.choose(vec![name]);
                self.open_values();
            }
        }
    }

    /* Names */

    /// Lets somebody type over the name of the selected component.
    pub(super) fn begin_rename(&mut self) -> bool {
        let Some(name) = self.session.primary().map(|part| part.name.clone()) else {
            return false;
        };
        // It has to have a line for that.
        self.filter.clear();
        let mut around = self.session.shape().find(&name).and_then(|part| part.parent()).map(str::to_owned);
        while let Some(outer) = around {
            self.collapsed.remove(&outer);
            around = self.session.shape().find(&outer).and_then(|part| part.parent()).map(str::to_owned);
        }
        if self.is_narrow {
            self.open = Some(Side::Left);
        }
        if let Some(at) = self.rows().iter().position(|row| row.name == name) {
            self.asks.reveal(TREE);
            self.asks.write(TREE, at, LinePart::Name, name, "");
        }
        true
    }

    fn wrong_name_for(&self, name: &str, from: Option<&str>) -> Option<String> {
        let name = name.trim();
        if Some(name) == from {
            None
        } else if !is_valid_name(name) {
            Some("Names can only contain letters, digits and _, and must start with a letter".to_owned())
        } else if self.session.shape().find(name).is_some() {
            Some(format!("{name} already exists"))
        } else {
            None
        }
    }

    fn rename(&mut self, from: String, to: &str) {
        match self.wrong_name_for(to, Some(&from)) {
            Some(why) => self.say(&why, true),
            None => {
                self.change(Change::Rename { from, to: to.to_owned() });
            }
        }
    }

    /* Putting something elsewhere */

    /// Where the part that goes with the pointer lands: before or after another one, or in one that holds others.
    pub(super) fn lands_in_tree(&self, over: Option<(usize, f32)>) -> Option<Landing> {
        let (moving, (line, down)) = (self.carried.as_deref()?, over?);
        let row = self.rows().into_iter().nth(line)?;
        if self.session.shape().is_inside(&row.name, moving) {
            return None;
        }
        let holds = catalog::is_container(&row.kind);
        let is_open = row.has_children && !self.collapsed.contains(&row.name);
        match down {
            // Nothing is beside the outermost one, and below the line of an open one comes the first that is in it.
            _ if row.depth == 0 => holds.then_some(Landing::Line(line)),
            ..0.25 => Some(Landing::Before(line)),
            _ if holds && (is_open || down < 0.75) => Some(Landing::Line(line)),
            ..0.5 => Some(Landing::Before(line)),
            _ => Some(Landing::After(line)),
        }
    }

    fn put_down(&mut self, lands: Landing) {
        let (Some(moving), Landing::Line(line) | Landing::Before(line) | Landing::After(line)) = (self.carried.take(), lands) else {
            return;
        };
        let Some(over) = self.name_in(line) else {
            return;
        };
        let shape = self.session.shape();
        let into = matches!(lands, Landing::Line(_));
        let parent = if into { Some(over.clone()) } else { shape.find(&over).and_then(|part| part.parent()).map(str::to_owned) };
        let beside = shape.children_of(parent.as_deref()).filter(|part| part.name != moving);
        let beside: Vec<_> = beside.map(|part| part.name.as_str()).collect();
        let at = beside.iter().position(|name| *name == over).unwrap_or(beside.len());
        let index = if matches!(lands, Landing::After(_)) { at + 1 } else { at };
        self.step = None;
        self.change(Change::Move { name: moving, parent, index });
    }
}
