//! Moving components, and lining them up.

use glam::Vec2;
use horizon_core::Rect;

use super::{Change, Designer, Literal, WireValue, arrange, inspector, placing, preview, values};
use crate::designer::arrange::{Align, Spread};
use crate::designer::placing::Placement;

/// A pair of numbers written the way the property writes its pair already. Whole numbers stay whole.
pub(super) fn pair_value(existing: Option<&WireValue>, a: f32, b: f32, prefer_size: bool) -> WireValue {
    let (a, b) = (f64::from(placing::tenths(a)), f64::from(placing::tenths(b)));
    if a.fract() == 0.0 && b.fract() == 0.0 {
        inspector::pair_like(existing, (a, b), prefer_size)
    } else {
        WireValue::Tuple(vec![WireValue::Float(a), WireValue::Float(b)])
    }
}

impl Designer {
    /// Whether a property is written as code, which a drag doesn't write over.
    pub(super) fn is_code(&self, name: &str, key: &str) -> bool {
        match self.coming(name, key) {
            Some(value) => value.is_dynamic(),
            None => self.session.literal(name, key).is_some_and(|literal| literal.is_code()),
        }
    }

    /// The `pos` of a component, from where it will be when it is on its way already. `None` when it is code.
    pub(super) fn position_of(&self, name: &str) -> Option<(f32, f32)> {
        let literal = match self.coming(name, "pos") {
            Some(value) => Some(values::parse_literal(&value.source())),
            None => self.session.literal(name, "pos"),
        };
        match literal {
            None => Some((0.0, 0.0)),
            Some(Literal::Vector(numbers)) if numbers.len() == 2 => Some((numbers[0] as f32, numbers[1] as f32)),
            _ => None,
        }
    }

    /// Lines up the selected components on an edge or a middle.
    pub fn align_selection(&mut self, how: Align) {
        if let Some((names, rects)) = self.arrangeable(2) {
            self.step = None;
            self.move_each(&names, &arrange::align(&rects, how), how.label(), None);
        }
    }

    /// Makes the gaps between the selected components equal.
    pub fn distribute_selection(&mut self, how: Spread) {
        if let Some((names, rects)) = self.arrangeable(3) {
            self.step = None;
            self.move_each(&names, &arrange::distribute(&rects, how), how.label(), None);
        }
    }

    /// The chosen components and where they are, if there are enough of them.
    fn arrangeable(&mut self, least: usize) -> Option<(Vec<String>, Vec<Rect>)> {
        self.refresh();
        let chosen = self.session.selection().iter();
        let places = chosen.filter_map(|name| Some((name.clone(), self.rect_of(name)?)));
        let (names, rects): (Vec<_>, Vec<_>) = places.unzip();
        if names.len() < least {
            self.say(&format!("Select at least {least} components"), false);
            return None;
        }
        Some((names, rects))
    }

    /// Moves each component by its own step, as one change. One whose `pos` is code or that is placed by what it is in stays, which
    /// is said.
    pub(super) fn move_each(&mut self, names: &[String], moves: &[Vec2], label: &str, gesture: Option<u64>) {
        let (mut edits, mut stay, mut go) = (Vec::new(), Vec::new(), Vec::new());
        for (name, by) in names.iter().zip(moves) {
            if *by == Vec2::ZERO {
                continue;
            }
            let is_placed = self.placement_of(name).is_none_or(|placement| placement.ordered);
            let Some((x, y)) = self.position_of(name).filter(|_| !is_placed) else {
                stay.push(name.as_str());
                continue;
            };
            let value = pair_value(self.typed(name, "pos"), x + by.x, y - by.y, false);
            edits.push((name.clone(), vec![("pos".to_owned(), value)]));
            go.push((name.clone(), *by));
        }
        let stayed = match stay.as_slice() {
            [] => None,
            [one] => Some(format!("{one} not moved: pos is an expression or set by the container")),
            many => Some(format!("{} not moved: pos is an expression or set by the container", many.join(", "))),
        };
        if !edits.is_empty() && self.change(Change::SetEach { edits, label: label.to_owned(), gesture }) {
            for (name, by) in go {
                self.shift(&name, by);
            }
        }
        if let Some(stayed) = stayed {
            self.say(&stayed, false);
        }
    }

    /// The change that gives a component another anchor and leaves it where it is on the screen, with its pivot too, since that would
    /// go along with the anchor. `None` where that can't be worked out, and the anchor is only a word to write.
    pub(super) fn rebased_anchor(&self, owner: &str, word: &str) -> Option<Change> {
        let part = self.session.shape().find(owner)?;
        let (rect, placement) = (self.rect_of(owner)?, self.placement_of(owner)?);
        if placement.ordered || ["pos", "anchor", "pivot", "size"].iter().any(|key| self.is_code(owner, key)) {
            return None;
        }
        let moved = Placement { anchor: preview::origin_factor(word), ..placement };
        let (x, y) = placing::pos_size_for(rect, &moved).0?;
        let mut new = vec![("anchor".to_owned(), WireValue::Word(word.to_owned()))];
        if part.value("pivot").is_none() {
            // The pivot follows the anchor until it is written.
            let was = self.session.literal(owner, "anchor");
            let was = was.as_ref().and_then(|literal| literal.as_text().or_else(|| literal.as_name())).unwrap_or("center");
            new.push(("pivot".to_owned(), WireValue::Word(was.to_owned())));
        }
        new.push(("pos".to_owned(), pair_value(self.typed(owner, "pos"), x, y, false)));
        Some(Change::SetMany { owner: owner.to_owned(), values: new, label: format!("anchor of {owner}"), gesture: None })
    }
}
