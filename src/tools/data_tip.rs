//! What the mouse rests on while a program is stopped, with its value and what is in it.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use horizon_core::Rect;
use horizon_tooling::DebugVariable;
use horizon_ui::controls::Tool;
use horizon_ui::look::Icon;
use horizon_ui::value_tip::{TipAsk, TipModel, TipValue, ValueTip};

use super::debug::{DebugManager, is_unset, shown_value};

/// More of what is in a list than this isn't laid out. The debug panel has all of it.
const MOST_ROWS: usize = 500;

// The buttons of the card.
const WATCH: &str = "watch";
const WHY: &str = "why";

/// What `line` means with the word from `start` to `end`: the word with what it belongs to, as in `self.position.x`. `None`
/// for a call, which would run something, and for what comes out of one.
pub fn looked_expression(line: &str, start: usize, end: usize) -> Option<&str> {
    let word = line.get(start..end)?;
    if word.is_empty() || word.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let after = line[end..].trim_start();
    let is_macro = ["!(", "![", "!{"].iter().any(|open| after.starts_with(open));
    if after.starts_with('(') || is_macro {
        return None;
    }
    let mut from = start;
    loop {
        let before = &line[..from];
        let link = ["?.", "->", "::"].into_iter().find(|link| before.ends_with(link));
        let link = link.or((before.ends_with('.') && !before.ends_with("..")).then_some("."));
        let Some(link) = link else {
            return Some(&line[from..end]);
        };
        let mut owner = &before[..before.len() - link.len()];
        while owner.ends_with(']') {
            owner = &owner[..index_start(owner)?];
        }
        let name = owner.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_').len();
        if name == owner.len() {
            return None;
        }
        from = name;
    }
}

/// Where the last `[...]` of `text` starts, `None` when a call is in it.
fn index_start(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (at, c) in text.char_indices().rev() {
        match c {
            ']' => depth += 1,
            '[' if depth == 1 => return Some(at),
            '[' => depth -= 1,
            '(' => return None,
            _ => {}
        }
    }
    None
}

/// Where a value of the card belongs, to open it or to give it another value.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    /// What it is in.
    parent: i32,
    name: String,
    /// What is in it, 0 when nothing is.
    reference: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TipAction {
    Toggle(i32),
    Watch(String),
    /// Which statement gave it its value.
    Why(String),
    Set { parent: i32, name: String, value: String },
    SetRoot { expression: String, value: String },
}

/// The card over the code.
pub type DataTip = ValueTip<Looked>;

/// A card about nothing yet.
pub fn data_tip() -> DataTip {
    ValueTip::of(Looked::default())
}

/// The value that the mouse rests on.
#[derive(Default)]
pub struct Looked {
    /// The word it is about.
    word: Rect,
    expression: String,
    root: Option<TipValue>,
    rows: Vec<TipValue>,
    /// Where each of the rows belongs.
    places: Vec<Place>,
    tools: Vec<Tool>,
    actions: Vec<TipAction>,
}

impl Looked {
    /// Shows `root`, or shows it anew when something in it was opened or answered. True when it looks different now.
    pub fn show(&mut self, word: Rect, expression: &str, root: &DebugVariable, debug: &DebugManager) -> bool {
        let mut found = Found { debug, above: HashSet::new(), seen: HashMap::new(), rows: Vec::new(), places: Vec::new() };
        found.add(root.reference, 0);
        let (rows, places) = (found.rows, found.places);
        let value = TipValue { name: expression.to_owned(), ..value_of(root, id_of(&("", expression))) };
        // Only the debugger of HIDL knows what changed a value.
        let tools = tools(debug.is_hidl());
        let same = self.word == word
            && self.root.as_ref() == Some(&value)
            && self.rows == rows
            && self.places == places
            && self.tools.len() == tools.len();
        if same {
            return false;
        }
        expression.clone_into(&mut self.expression);
        (self.word, self.root, self.rows, self.places, self.tools) = (word, Some(value), rows, places, tools);
        true
    }

    pub fn close(&mut self) {
        *self = Self { actions: std::mem::take(&mut self.actions), ..Self::default() };
    }

    pub fn drain_actions(&mut self) -> Vec<TipAction> {
        std::mem::take(&mut self.actions)
    }

    fn place_of(&self, id: u64) -> Option<&Place> {
        let row = self.rows.iter().position(|row| row.id == id)?;
        self.places.get(row)
    }
}

fn tools(knows_why: bool) -> Vec<Tool> {
    let tool = |id, icon, tip| Tool::new(id, "").with_icon(Icon::named(icon)).with_tip(tip);
    let mut tools = vec![tool(WATCH, "eye", "Add to Watch")];
    if knows_why {
        tools.push(tool(WHY, "history", "Show the statement that set this value"));
    }
    tools
}

fn id_of(what: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

fn value_of(value: &DebugVariable, id: u64) -> TipValue {
    let kind = value.type_name.as_deref();
    TipValue {
        id,
        name: value.name.clone(),
        value: shown_value(&value.value, kind).to_owned(),
        kind: kind.unwrap_or_default().to_owned(),
        has_more: value.reference > 0,
        is_unset: is_unset(&value.value, kind),
        draft: (!value.read_only).then(|| value.value.clone()),
        ..TipValue::default()
    }
}

/// What is in a value as far as it is open and was answered.
struct Found<'a> {
    debug: &'a DebugManager,
    /// What the next one is in itself, for a value that has itself in it.
    above: HashSet<i32>,
    /// How often a name came in a value, as some languages show one twice.
    seen: HashMap<(i32, String), usize>,
    rows: Vec<TipValue>,
    places: Vec<Place>,
}

impl Found<'_> {
    fn add(&mut self, parent: i32, depth: usize) {
        if parent <= 0 || !self.above.insert(parent) {
            return;
        }
        let debug = self.debug;
        for (index, value) in debug.cached_variables(parent).iter().enumerate() {
            if self.rows.len() >= MOST_ROWS {
                break;
            }
            let is_open = value.reference > 0 && debug.open_values().contains(&value.reference);
            let has_changed = debug.changed_values().contains(&(parent, index));
            let row = self.row(parent, value);
            self.rows.push(TipValue { depth, is_open, has_changed, ..row });
            if is_open {
                self.add(value.reference, depth + 1);
            }
        }
        self.above.remove(&parent);
    }

    /// A value has the same id as long as it is in the same value under the same name.
    fn row(&mut self, parent: i32, value: &DebugVariable) -> TipValue {
        let before = self.seen.entry((parent, value.name.clone())).or_default();
        let id = id_of(&(parent, &value.name, *before));
        *before += 1;
        self.places.push(Place { parent, name: value.name.clone(), reference: value.reference });
        value_of(value, id)
    }
}

impl TipModel for Looked {
    fn word(&self) -> Rect {
        self.word
    }

    fn root(&self) -> Option<&TipValue> {
        self.root.as_ref()
    }

    fn rows(&self) -> &[TipValue] {
        &self.rows
    }

    fn tools(&self) -> &[Tool] {
        &self.tools
    }

    fn asked(&mut self, what: TipAsk) {
        let expression = || self.expression.clone();
        let action = match what {
            TipAsk::Button(id) if id == WATCH => Some(TipAction::Watch(expression())),
            TipAsk::Button(_) => Some(TipAction::Why(expression())),
            TipAsk::Open(id) => self.place_of(id).map(|place| TipAction::Toggle(place.reference)),
            TipAsk::Write(id, value) if self.root.as_ref().is_some_and(|root| root.id == id) => {
                Some(TipAction::SetRoot { expression: expression(), value })
            }
            TipAsk::Write(id, value) => {
                self.place_of(id).map(|place| TipAction::Set { parent: place.parent, name: place.name.clone(), value })
            }
        };
        self.actions.extend(action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The word is the one that ends at `|`.
    fn looked(line: &str) -> Option<String> {
        let end = line.find('|').unwrap();
        let line = line.replace('|', "");
        let start = line[..end].trim_end_matches(|c: char| c.is_alphanumeric() || c == '_').len();
        looked_expression(&line, start, end).map(str::to_owned)
    }

    #[test]
    fn a_value_is_looked_at_with_what_it_belongs_to() {
        for (line, expression) in [
            ("let speed| = 4;", "speed"),
            ("    self.position.x| += 1.0;", "self.position.x"),
            ("    self.position|.x += 1.0;", "self.position"),
            ("node->next|->value", "node->next"),
            ("ratio * rows[i][j + 1].height|", "rows[i][j + 1].height"),
            ("for i in 0..count| {", "count"),
            ("player?.name|", "player?.name"),
            ("if a| != b", "a"),
        ] {
            assert_eq!(looked(line).as_deref(), Some(expression), "{line}");
        }
    }

    fn variable(name: &str, reference: i32) -> DebugVariable {
        DebugVariable {
            name: name.to_owned(),
            value: "1".to_owned(),
            type_name: None,
            reference,
            read_only: false,
            evaluate_name: None,
            memory_reference: None,
            indexed_variables: None,
            named_variables: None,
        }
    }

    /// A card about `me` with these in it, by what they are in.
    fn card(values: &[(i32, &str, i32)]) -> Looked {
        let debug = DebugManager::default();
        let mut found = Found { debug: &debug, above: HashSet::new(), seen: HashMap::new(), rows: Vec::new(), places: Vec::new() };
        for &(parent, name, reference) in values {
            let row = found.row(parent, &variable(name, reference));
            found.rows.push(row);
        }
        let root = value_of(&variable("me", 1), id_of(&("", "me")));
        Looked { expression: "me".to_owned(), root: Some(root), rows: found.rows, places: found.places, ..Looked::default() }
    }

    #[test]
    fn a_value_is_known_again_as_long_as_it_is_in_the_same_place() {
        let closed = card(&[(1, "a", 2), (1, "b", 0), (1, "b", 0)]);
        let opened = card(&[(1, "a", 2), (2, "b", 0), (1, "b", 0), (1, "b", 0)]);
        let ids = |card: &Looked| card.rows.iter().map(|row| row.id).collect::<Vec<_>>();
        let (closed, opened) = (ids(&closed), ids(&opened));
        assert_eq!(closed, [opened[0], opened[2], opened[3]]);
        assert!(!closed.contains(&opened[1]) && closed[1] != closed[2]);
        // After a step the values have other numbers.
        assert!(ids(&card(&[(8, "a", 9), (8, "b", 0)])).iter().all(|id| !opened.contains(id)));
    }

    #[test]
    fn what_was_done_with_a_row_goes_to_its_variable() {
        let mut card = card(&[(1, "a", 2), (2, "b", 0)]);
        let ids: Vec<u64> = card.root.iter().chain(&card.rows).map(|value| value.id).collect();
        let write = |id| TipAsk::Write(id, "7".to_owned());
        for what in [write(ids[0]), write(ids[2]), TipAsk::Open(ids[1]), write(5)] {
            card.asked(what);
        }
        for id in [WATCH, WHY] {
            card.asked(TipAsk::Button(id.to_owned()));
        }
        let me = || "me".to_owned();
        let expected = [
            TipAction::SetRoot { expression: me(), value: "7".into() },
            TipAction::Set { parent: 2, name: "b".into(), value: "7".into() },
            TipAction::Toggle(2),
            TipAction::Watch(me()),
            TipAction::Why(me()),
        ];
        assert_eq!(card.drain_actions(), expected);
    }

    #[test]
    fn a_look_never_calls_anything() {
        for line in
            ["fire|(target)", "world.spawn| (x)", "first(list).name|", "rows[next()].height|", "println|!(\"\")", "42|"]
        {
            assert_eq!(looked(line), None, "{line}");
        }
    }
}
