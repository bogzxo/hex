//! The names in the file in front, in the side bar: a field to look for one, their order, and a list with the one lit that the
//! caret is in.

use std::rc::Rc;

use horizon_input::{Key, Modifiers};
use horizon_syntax::SyntaxKind;
use horizon_ui::controls::Tool;
use horizon_ui::lists::{LineSign, LineSource, ListLine};
use horizon_ui::look::{Icon, Ink};
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{Action, EventCtx};

use crate::search::SymbolKind;

const NAME: &str = "name";
const ORDER: &str = "order";
const LIST: &str = "names";

/// What it asks when somebody is done with it. A chosen name is [`Action::Selected`] with its number in the file.
pub(super) const LEAVE: &str = "leave";

/// How the outline is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Order {
    /// As written in the file, members under what holds them.
    #[default]
    Position,
    /// Alphabetical, flat.
    Name,
    /// Grouped by kind, alphabetical inside a kind.
    Kind,
}

impl Order {
    const ALL: [Self; 3] = [Self::Position, Self::Name, Self::Kind];
    const LABELS: [&str; 3] = ["In order", "By name", "By kind"];

    const fn label(self) -> &'static str {
        Self::LABELS[self as usize]
    }

    fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
}

/// One declaration of the active document.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub(super) name: String,
    pub(super) line: usize,
    pub(super) column: usize,
    pub(super) depth: usize,
    pub(super) kind: SymbolKind,
}

/// The names that are shown, in their order.
#[derive(Default)]
struct Names {
    items: Rc<Vec<Item>>,
    /// Which of them.
    shown: Vec<usize>,
    is_flat: bool,
}

impl LineSource for Names {
    fn count(&self) -> usize {
        self.shown.len()
    }

    fn line(&self, at: usize) -> ListLine {
        let item = &self.items[self.shown[at]];
        let is_impl = item.name.starts_with("impl ") || item.name == "impl";
        let (sign, kind) = if is_impl { ("symbol-namespace", SyntaxKind::Type) } else { super::sign_of(item.kind) };
        ListLine {
            sign: Icon::named(sign).map(|sign| LineSign::Icon(sign, Ink::Code(kind))),
            name: item.name.clone(),
            says: vec![(if is_impl { "impl" } else { item.kind.label() }.to_owned(), Tone::Neutral)],
            depth: if self.is_flat { 0 } else { item.depth },
            ..ListLine::default()
        }
    }

    fn is_head(&self, _at: usize) -> bool {
        false
    }

    fn parent(&self, at: usize) -> Option<usize> {
        let depth = |at: usize| self.items[self.shown[at]].depth;
        (0..at).rev().find(|&above| !self.is_flat && depth(above) < depth(at))
    }
}

pub(in crate::app) type OutlinePanel = View<Outline>;

#[derive(Default)]
pub(in crate::app) struct Outline {
    names: Rc<Names>,
    order: Order,
    looked_for: String,
    /// The declaration that the caret is in.
    follow: Option<usize>,
    /// The line that is lit, until the caret goes to another declaration.
    lit: Option<usize>,
    asks: Asks,
}

impl Outline {
    pub(super) fn items(&self) -> &[Item] {
        &self.names.items
    }

    pub(super) fn set_items(&mut self, items: Vec<Item>) {
        self.show(Rc::new(items));
    }

    /// The declaration that the caret is in.
    pub(super) fn follow(&mut self, item: Option<usize>) {
        if self.follow != item {
            self.follow = item;
            self.light();
        }
    }

    /// What the caret is in.
    pub(super) fn followed(&self) -> Option<&Item> {
        self.items().get(self.follow?)
    }

    /// A name can be typed at once.
    pub(super) fn take_keyboard(&mut self) {
        self.asks.keyboard(NAME);
    }

    fn show(&mut self, items: Rc<Vec<Item>>) {
        let looked_for = self.looked_for.to_lowercase();
        let has = |item: &Item| looked_for.is_empty() || item.name.to_lowercase().contains(&looked_for);
        let mut shown: Vec<usize> = (0..items.len()).filter(|&at| has(&items[at])).collect();
        match self.order {
            Order::Position => {}
            Order::Name => shown.sort_by_cached_key(|&at| items[at].name.to_lowercase()),
            Order::Kind => shown.sort_by_cached_key(|&at| (items[at].kind.label(), items[at].name.to_lowercase())),
        }
        self.names = Rc::new(Names { items, shown, is_flat: self.order != Order::Position });
        self.light();
    }

    pub(super) fn set_order(&mut self, order: Order) {
        self.order = order;
        self.show_again();
    }

    fn show_again(&mut self) {
        self.show(Rc::clone(&self.names.items));
    }

    /// Of the names that are left the first is lit, for Enter, and else the one that the caret is in.
    fn light(&mut self) {
        let shown = &self.names.shown;
        self.lit = if self.looked_for.is_empty() { shown.iter().position(|&at| Some(at) == self.follow) } else { (!shown.is_empty()).then_some(0) };
        self.asks.reveal(LIST);
    }

    fn step(&mut self, down: bool) {
        let Some(last) = self.names.shown.len().checked_sub(1) else { return };
        self.lit = Some(match self.lit {
            None => 0,
            Some(lit) if down => (lit + 1).min(last),
            Some(lit) => lit.saturating_sub(1),
        });
        self.asks.reveal(LIST);
    }

    fn go(&self, line: Option<usize>, ctx: &mut EventCtx) {
        if let Some(&item) = line.and_then(|line| self.names.shown.get(line)) {
            ctx.emit(Action::Selected(item));
        }
    }
}

impl ViewModel for Outline {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        let order = Tool::new(ORDER, self.order.label()).with_tip("As in the file, by name or by kind").among(&Order::LABELS);
        parts.field(NAME, Field { hint: "Search names", is_search: true, tools: vec![order], ..Field::new(&self.looked_for) });
        let names = Rc::clone(&self.names) as Rc<dyn LineSource>;
        let empty = if self.looked_for.is_empty() { "Nothing in this file has a name" } else { "No name has that in it" };
        parts.list(LIST, Rows::new(names).chosen(self.lit).empty(empty));
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        match (part, said) {
            (NAME, Said::Typed(text)) => {
                self.looked_for = text;
                self.show_again();
            }
            (NAME, Said::Entered) => self.go(self.lit, ctx),
            (NAME, Said::Pressed(_)) => {
                self.set_order(self.order.next());
            }
            (LIST, Said::Chose(line)) => self.lit = line,
            (LIST, Said::Took(line, _)) => self.go(Some(line), ctx),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    /// The arrow keys move the light in the list while a name is typed.
    fn key(&mut self, spot: Spot, key: Key, _mods: Modifiers, ctx: &mut EventCtx) -> bool {
        match key {
            Key::Up | Key::Down if spot == Spot::Field(NAME) => self.step(key == Key::Down),
            Key::Escape => ctx.emit(Action::Custom(LEAVE.to_owned())),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_found_in_every_order_and_the_first_one_that_is_left_is_lit() {
        let item = |name: &str, line, depth, kind| Item { name: name.to_owned(), line, column: 0, depth, kind };
        let mut outline = Outline::default();
        outline.set_items(vec![
            item("World", 0, 0, SymbolKind::Struct),
            item("spawn", 2, 1, SymbolKind::Function),
            item("Actor", 9, 0, SymbolKind::Struct),
            item("run", 11, 1, SymbolKind::Function),
        ]);
        outline.follow(Some(3));
        let seen = |outline: &Outline| (0..outline.names.count()).map(|at| outline.names.line(at).name).collect::<Vec<_>>();
        assert_eq!((seen(&outline), outline.lit), (["World", "spawn", "Actor", "run"].map(str::to_owned).to_vec(), Some(3)));
        assert_eq!((outline.names.parent(3), outline.names.parent(2)), (Some(2), None));

        outline.set_order(Order::Name);
        assert_eq!((seen(&outline), outline.lit), (["Actor", "run", "spawn", "World"].map(str::to_owned).to_vec(), Some(1)));

        outline.looked_for = "W".to_owned();
        outline.show_again();
        assert_eq!((seen(&outline), outline.lit), (["spawn", "World"].map(str::to_owned).to_vec(), Some(0)));
        outline.step(true);
        outline.step(true);
        assert_eq!(outline.lit, Some(1));
        // The caret goes on, and what is looked for stays.
        outline.follow(Some(0));
        assert_eq!(outline.lit, Some(0));
        outline.looked_for = "nothing".to_owned();
        outline.show_again();
        assert_eq!(outline.lit, None);
    }
}
