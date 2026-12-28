//! Who calls the tools of Hex. The way in knows only the chat whose program calls. That one tells which of its agents it was, a
//! moment before the call is here or a moment after it.

use std::collections::HashMap;

/// The calls of one program in one turn.
#[derive(Debug, Default)]
pub struct Calls {
    /// Those that were here before the program told of them: the number, the tool and what its row says.
    early: Vec<(u64, String, String)>,
    /// Those that the program has told of and that aren't here yet, with the chat they are in.
    told: Vec<(u64, String, String)>,
    who: HashMap<u64, u64>,
}

/// Takes the one out that says the same. A program may leave something out of what it tells, so the same tool is enough.
fn take(waits: &mut Vec<(u64, String, String)>, tool: &str, says: &str) -> Option<u64> {
    let is_same = |(_, other, words): &(u64, String, String)| other == tool && words == says;
    let at = waits.iter().position(is_same).or_else(|| waits.iter().position(|(_, other, _)| other == tool))?;
    Some(waits.remove(at).0)
}

impl Calls {
    /// The program tells that the chat `who` calls a tool. Gives the number of the call if it is here already.
    pub fn told(&mut self, who: u64, tool: &str, says: &str) -> Option<u64> {
        let number = take(&mut self.early, tool, says);
        match number {
            Some(number) => drop(self.who.insert(number, who)),
            None => self.told.push((who, tool.to_owned(), says.to_owned())),
        }
        number
    }

    /// A call is here. Gives the chat that makes it if the program has told that already.
    pub fn came(&mut self, number: u64, tool: &str, says: &str) -> Option<u64> {
        let who = take(&mut self.told, tool, says);
        match who {
            Some(who) => drop(self.who.insert(number, who)),
            None => self.early.push((number, tool.to_owned(), says.to_owned())),
        }
        who
    }

    #[must_use]
    pub fn who(&self, number: u64) -> Option<u64> {
        self.who.get(&number).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_with_the_agent_that_makes_it_whatever_is_here_first() {
        let mut calls = Calls::default();
        assert_eq!(calls.told(11, "read_file", "Reads `a.hor`"), None);
        assert_eq!(calls.came(1, "read_file", "Reads `b.hor`"), Some(11), "the same tool is enough where nothing fits better");
        assert_eq!(calls.told(11, "read_file", "Reads `a.hor`"), None);
        assert_eq!(calls.told(12, "read_file", "Reads `b.hor`"), None);
        assert_eq!(calls.came(2, "read_file", "Reads `b.hor`"), Some(12));
        assert_eq!(calls.came(3, "read_file", "Reads `a.hor`"), Some(11));

        assert_eq!(calls.came(4, "search", "Searches for `x`"), None);
        assert_eq!(calls.came(5, "search", "Searches for `y`"), None);
        assert_eq!(calls.told(12, "search", "Searches for `y`"), Some(5));
        assert_eq!(calls.told(7, "outline", "Reads the outline of the project"), None, "one that isn't here yet has nothing to do with the others");
        assert_eq!(calls.told(11, "search", "Searches for `x`"), Some(4));
        assert_eq!([1, 2, 3, 4, 5, 6].map(|number| calls.who(number)), [Some(11), Some(12), Some(11), Some(11), Some(12), None]);
    }
}
