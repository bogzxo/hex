//! A row of a menu as the tables of this module write it, and how it becomes one of Horizon UI.

use horizon_ui::commands::MenuItemModel;
use horizon_ui::menus::MenuEntries;
use horizon_ui::theme::Tone;

use crate::bridge::AppAction;

/// The keys of what a row does as they are set now. `None` for what has no place in the table of keys, then the row says its own.
pub type KeysOf<'a, T> = &'a dyn Fn(&T) -> Option<String>;

#[derive(Debug, Clone)]
pub(super) enum Does<T> {
    /// A line between two groups.
    Nothing,
    /// A quiet line that says what the rows below it are about.
    Heads,
    Runs(T),
    Opens(Vec<Row<T>>),
}

/// What a row says and does, and how things stand with it.
#[derive(Debug, Clone)]
pub struct Row<T = AppAction> {
    pub(super) label: String,
    pub(super) does: Does<T>,
    /// What the palette calls it where its label says too little without the menu around it.
    pub(super) name: Option<&'static str>,
    /// The palette doesn't list it: it has it under another name, or in a list of its own.
    pub(super) is_only_here: bool,
    keys: &'static str,
    dot: Option<[u8; 3]>,
    end: String,
    tone: Tone,
    /// Why it can't be used now, empty if it can.
    pub(super) why: &'static str,
    is_checked: bool,
    is_risky: bool,
    is_away: bool,
}

/// A row that does something.
pub(crate) fn does<T>(label: impl Into<String>, action: T) -> Row<T> {
    Row::new(label.into(), Does::Runs(action))
}

/// A row that runs the command `id`.
pub(crate) fn run(label: impl Into<String>, id: &str) -> Row {
    does(label, AppAction::RunCommand(id.to_owned()))
}

/// A row that opens a menu of its own.
pub(crate) fn opens<T>(label: &str, rows: Vec<Row<T>>) -> Row<T> {
    Row::new(label.to_owned(), Does::Opens(rows))
}

/// A quiet line above some rows. Its rows end at the next [`line`].
pub(crate) fn head<T>(label: impl Into<String>) -> Row<T> {
    Row::new(label.into(), Does::Heads)
}

/// The line between two groups. It is only there if there are rows on both sides.
pub(crate) fn line<T>() -> Row<T> {
    Row::new(String::new(), Does::Nothing)
}

impl<T> Row<T> {
    fn new(label: String, does: Does<T>) -> Self {
        Self {
            label,
            does,
            name: None,
            is_only_here: false,
            keys: "",
            dot: None,
            end: String::new(),
            tone: Tone::Neutral,
            why: "",
            is_checked: false,
            is_risky: false,
            is_away: false,
        }
    }

    /// Turns it off for a reason, a few words that stand at its end. The first reason that holds is the one that is said.
    pub(crate) fn off_unless(mut self, is_on: bool, why: &'static str) -> Self {
        if !is_on && self.why.is_empty() {
            self.why = why;
        }
        self
    }

    /// Gives another reason in it and in the menus inside, wherever `why` is the reason.
    pub(super) fn say_instead(&mut self, why: &str, other: &'static str) {
        if self.why == why {
            self.why = other;
        }
        if let Does::Opens(rows) = &mut self.does {
            rows.iter_mut().for_each(|row| row.say_instead(why, other));
        }
    }

    /// Leaves it out unless it means something here. The palette has it all the same.
    pub(crate) fn only_if(mut self, is_here: bool) -> Self {
        self.is_away |= !is_here;
        self
    }

    pub(crate) const fn checked(mut self, is_checked: bool) -> Self {
        self.is_checked = is_checked;
        self
    }

    /// How things stand, at its end where it has no keys.
    pub(crate) fn end(self, end: impl Into<String>) -> Self {
        self.end_in(end, Tone::Neutral)
    }

    pub(crate) fn end_in(mut self, end: impl Into<String>, tone: Tone) -> Self {
        (self.end, self.tone) = (end.into(), tone);
        self
    }

    /// What can't be undone is red while it is lit.
    pub(crate) const fn risky(mut self) -> Self {
        self.is_risky = true;
        self
    }

    pub(super) const fn named(mut self, name: &'static str) -> Self {
        self.name = Some(name);
        self
    }

    pub(super) const fn only_here(mut self) -> Self {
        self.is_only_here = true;
        self
    }

    /// Keys that the table of keys doesn't have, since they belong to one place only.
    pub(crate) const fn keys(mut self, keys: &'static str) -> Self {
        self.keys = keys;
        self
    }

    /// A dot of this color in front of it, for a menu of colors.
    pub(crate) const fn dot(mut self, color: [u8; 3]) -> Self {
        self.dot = Some(color);
        self
    }

    /// What it can't be used for now, as the rows around it say it.
    pub(super) const fn is_on(&self) -> bool {
        self.why.is_empty()
    }

    /// All rows that do something in it and in the menus inside, with whether each of them can be used.
    pub(super) fn each<'a>(&'a self, is_on: bool, look: &mut dyn FnMut(&'a Self, &'a T, bool)) {
        let is_on = is_on && self.is_on();
        match &self.does {
            Does::Runs(action) => look(self, action, is_on),
            Does::Opens(rows) => rows.iter().for_each(|row| row.each(is_on, look)),
            Does::Nothing | Does::Heads => {}
        }
    }
}

/// The rows as entries of a menu, each with what it does.
pub(crate) fn entries_of<T>(rows: Vec<Row<T>>, keys_of: KeysOf<'_, T>) -> MenuEntries<T> {
    let mut entries = MenuEntries::new();
    for row in rows {
        if row.is_away {
            continue;
        }
        let (keys, item): (_, &mut MenuItemModel) = match row.does {
            Does::Nothing => {
                entries.add_separator();
                continue;
            }
            Does::Heads => {
                entries.add_head(row.label);
                continue;
            }
            Does::Runs(action) => {
                let keys = keys_of(&action).unwrap_or_else(|| row.keys.to_owned());
                (keys, entries.add(row.label, action))
            }
            Does::Opens(rows) => {
                let inner = entries_of(rows, keys_of);
                // With nothing in it there is nothing to open, and it says so.
                if inner.is_empty() && row.why.is_empty() {
                    continue;
                }
                (String::new(), entries.add_menu(row.label, inner))
            }
        };
        (item.shortcut, item.dot) = (keys, row.dot);
        (item.end, item.end_tone) = (row.end, row.tone);
        (item.checked, item.is_destructive) = (row.is_checked, row.is_risky);
        if !row.why.is_empty() {
            item.off_because(row.why);
        }
    }
    entries
}
