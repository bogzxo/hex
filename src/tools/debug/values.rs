//! What of the values of a stopped program is known from the stop before: which are others now, and which ones were
//! open. A debugger numbers its values anew at every stop, so they are told apart by the way to them, which is the
//! function, the scope and the names.

use std::collections::{HashMap, HashSet};

use horizon_tooling::{DebugScope, DebugVariable};

/// What the code of an object calls itself. What is in there is looked at as well, so that a change of it is seen without
/// opening it.
const ITSELF: [&str; 2] = ["this", "self"];

/// A value that the stop before had another one for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueChange {
    /// As the code writes it, like `this.speed`.
    pub name: String,
    pub before: String,
    pub now: String,
    /// The number of what holds it, and its place in there.
    pub at: (i32, usize),
}

#[derive(Debug, Default)]
pub(super) struct SeenValues {
    /// The way to what is behind each number of this stop.
    ways: HashMap<i32, String>,
    /// What the code calls it.
    names: HashMap<i32, String>,
    now: HashMap<String, String>,
    before: HashMap<String, String>,
    /// The number of what holds it, and its place in there.
    changed: HashSet<(i32, usize)>,
    /// The values that are in `changed`, in the order in which they came.
    changes: Vec<ValueChange>,
    /// The numbers of this stop that are open.
    open: HashSet<i32>,
    /// The ways somebody opened or closed.
    chosen: HashMap<String, bool>,
}

impl SeenValues {
    /// The program stopped again.
    pub fn stopped(&mut self) {
        self.before = std::mem::take(&mut self.now);
        self.frame_changed();
    }

    /// Another function of the call stack is looked at. What was seen in the others stays known for the next stop.
    pub fn frame_changed(&mut self) {
        self.ways.clear();
        self.names.clear();
        self.changed.clear();
        self.changes.clear();
        self.open.clear();
    }

    /// The program is over. What was open stays open in the next one.
    pub fn ended(&mut self) {
        let chosen = std::mem::take(&mut self.chosen);
        *self = Self { chosen, ..Self::default() };
    }

    pub fn scopes(&mut self, function: &str, scopes: &[DebugScope]) {
        for (index, scope) in scopes.iter().enumerate() {
            // The first one has the values of the function itself, which is what somebody wants to see.
            let open = self.chosen.get(&scope_way(&scope.name)).copied().unwrap_or(index == 0);
            if open {
                self.open.insert(scope.reference);
            }
            self.ways.insert(scope.reference, format!("{function}\n{}", scope.name));
        }
    }

    /// Something that isn't in a scope, like the value under the mouse. It is open from the start.
    pub fn root(&mut self, name: &str, reference: i32) {
        self.ways.insert(reference, format!("\n{name}"));
        self.names.insert(reference, name.to_owned());
        self.open.insert(reference);
    }

    /// Takes in what is behind `reference`, and says what of it is to be looked into: what is open, and what the code calls
    /// itself.
    pub fn values(&mut self, reference: i32, values: &[DebugVariable]) -> Vec<i32> {
        let Some(way) = self.ways.get(&reference).cloned() else {
            return Vec::new();
        };
        let holder = self.names.get(&reference).cloned().unwrap_or_default();
        self.changed.retain(|(parent, _)| *parent != reference);
        self.changes.retain(|change| change.at.0 != reference);
        let mut same_name = HashMap::new();
        let mut open = Vec::new();
        for (index, value) in values.iter().enumerate() {
            // Two of one name are there when an inner block has its own.
            let nth: &mut usize = same_name.entry(value.name.as_str()).or_default();
            let way = format!("{way}\n{}\n{nth}", value.name);
            *nth += 1;
            if let Some(before) = self.before.get(&way).filter(|before| **before != value.value) {
                self.changed.insert((reference, index));
                self.changes.push(ValueChange {
                    name: member(&holder, &value.name),
                    before: before.clone(),
                    now: value.value.clone(),
                    at: (reference, index),
                });
            }
            if value.reference > 0 {
                if self.chosen.get(&way) == Some(&true) {
                    self.open.insert(value.reference);
                    open.push(value.reference);
                } else if holder.is_empty() && ITSELF.contains(&value.name.as_str()) {
                    open.push(value.reference);
                }
                self.names.insert(value.reference, member(&holder, &value.name));
                self.ways.insert(value.reference, way.clone());
            }
            self.now.insert(way, value.value.clone());
        }
        open
    }

    /// Opens or closes what is behind `reference`. True when it is open now.
    pub fn toggle(&mut self, reference: i32, scopes: &[DebugScope]) -> bool {
        let open = !self.open.remove(&reference);
        if open {
            self.open.insert(reference);
        }
        let way = match scopes.iter().find(|scope| scope.reference == reference) {
            Some(scope) => Some(scope_way(&scope.name)),
            None => self.ways.get(&reference).cloned(),
        };
        if let Some(way) = way {
            self.chosen.insert(way, open);
        }
        open
    }

    pub fn open(&self) -> &HashSet<i32> {
        &self.open
    }

    pub fn changed(&self) -> &HashSet<(i32, usize)> {
        &self.changed
    }

    /// What is another value now, those of the function first. Of one that holds others, what changed in it says it better
    /// than itself.
    pub fn changes(&self) -> Vec<ValueChange> {
        let holds_one = |name: &str| {
            let inner = |change: &ValueChange| {
                let rest = change.name.strip_prefix(name);
                rest.is_some_and(|rest| rest.starts_with(['.', '[']))
            };
            self.changes.iter().any(inner)
        };
        let mut changes: Vec<ValueChange> =
            self.changes.iter().filter(|change| !holds_one(&change.name)).cloned().collect();
        changes.sort_by_key(|change| change.name.contains(['.', '[']));
        // A value under the mouse is there a second time.
        let mut said = HashSet::new();
        changes.retain(|change| said.insert(change.name.clone()));
        changes
    }
}

/// How code writes what is in `holder`.
fn member(holder: &str, name: &str) -> String {
    if holder.is_empty() || name.starts_with('[') {
        format!("{holder}{name}")
    } else if name.starts_with(|first: char| first.is_ascii_digit()) {
        format!("{holder}[{name}]")
    } else {
        format!("{holder}.{name}")
    }
}

/// A scope that was opened is open in every function.
fn scope_way(name: &str) -> String {
    format!("scope\n{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(name: &str, value: &str, reference: i32) -> DebugVariable {
        DebugVariable {
            name: name.into(),
            value: value.into(),
            type_name: None,
            reference,
            read_only: false,
            evaluate_name: None,
            memory_reference: None,
            indexed_variables: None,
            named_variables: None,
        }
    }

    fn scope(name: &str, reference: i32) -> DebugScope {
        DebugScope { name: name.into(), reference }
    }

    #[test]
    fn a_value_is_marked_when_the_stop_before_had_another_one() {
        let mut seen = SeenValues::default();
        seen.scopes("walk", &[scope("Locals", 1)]);
        seen.values(1, &[value("x", "1", 0), value("x", "8", 0), value("at", "Point", 2)]);
        seen.values(2, &[value("y", "5", 0)]);
        assert!(seen.changed().is_empty());

        // The same ones under other numbers.
        seen.stopped();
        seen.scopes("walk", &[scope("Locals", 11)]);
        seen.values(11, &[value("x", "1", 0), value("x", "9", 0), value("at", "Point", 12)]);
        seen.values(12, &[value("y", "6", 0)]);
        assert_eq!(*seen.changed(), HashSet::from([(11, 1), (12, 0)]));

        // Another function has its own x.
        seen.stopped();
        seen.scopes("jump", &[scope("Locals", 21)]);
        seen.values(21, &[value("x", "3", 0)]);
        assert!(seen.changed().is_empty());
    }

    /// The code of an object looks at itself all the time, so a change in there is seen while it is closed.
    #[test]
    fn a_change_has_the_name_that_code_has_for_it_and_the_value_before() {
        let mut seen = SeenValues::default();
        let mut stop = |numbers: [i32; 3], speed: &str, height: &str, first: &str| {
            seen.stopped();
            seen.scopes("fixed_tick", &[scope("Locals", numbers[0])]);
            let whole = format!("Body {height}");
            let held = [value("this", "Player", numbers[1]), value("body", &whole, numbers[2]), value("vy", speed, 0)];
            assert_eq!(seen.values(numbers[0], &held), [numbers[1]], "only itself is looked into");
            seen.values(numbers[1], &[value("speed", speed, 0)]);
            seen.values(numbers[2], &[value("height", height, 0), value("0", first, 0)]);
            seen.changes().into_iter().map(|change| [change.name, change.before, change.now]).collect::<Vec<_>>()
        };
        assert!(stop([1, 2, 3], "0", "1.5", "a").is_empty());
        let changes = stop([4, 5, 6], "7.27", "1.6", "b");
        assert_eq!(changes, [
            ["vy", "0", "7.27"],
            ["this.speed", "0", "7.27"],
            ["body.height", "1.5", "1.6"],
            ["body[0]", "a", "b"],
        ]);
        assert!(stop([7, 8, 9], "7.27", "1.6", "b").is_empty());
    }

    #[test]
    fn what_was_seen_further_up_the_call_stack_counts_at_the_next_stop() {
        let mut seen = SeenValues::default();
        seen.scopes("inner", &[scope("Locals", 1)]);
        seen.values(1, &[value("x", "1", 0)]);
        seen.frame_changed();
        seen.scopes("outer", &[scope("Locals", 2)]);
        seen.values(2, &[value("x", "2", 0)]);
        seen.stopped();
        seen.scopes("inner", &[scope("Locals", 3)]);
        seen.values(3, &[value("x", "2", 0)]);
        assert!(seen.changed().contains(&(3, 0)));
    }

    #[test]
    fn what_was_open_is_open_at_the_next_stop() {
        let mut seen = SeenValues::default();
        let scopes = [scope("Locals", 1), scope("Globals", 2)];
        seen.scopes("walk", &scopes);
        assert_eq!(*seen.open(), HashSet::from([1]));
        assert!(seen.values(1, &[value("at", "Point", 3), value("to", "Point", 4)]).is_empty());
        assert!(seen.toggle(4, &scopes));
        assert!(seen.toggle(2, &scopes));

        seen.stopped();
        let scopes = [scope("Locals", 11), scope("Globals", 12)];
        seen.scopes("walk", &scopes);
        assert_eq!(seen.values(11, &[value("at", "Point", 13), value("to", "Point", 14)]), [14]);
        assert_eq!(*seen.open(), HashSet::from([11, 12, 14]));

        // One that was closed stays closed, also in the next program.
        assert!(!seen.toggle(11, &scopes));
        seen.ended();
        seen.scopes("jump", &[scope("Locals", 21), scope("Globals", 22)]);
        assert_eq!(*seen.open(), HashSet::from([22]));
    }
}
