//! Which agent has seen and changed which file. Two agents may work on one file, but never without knowing it: whoever wants to
//! write what another has changed in the meantime hears first what stands there now.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::host::Caller;

/// So much is remembered of one file.
const MOST_TOUCHES: usize = 64;

/// What another agent has put into a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct News {
    pub(super) by: u64,
    /// The first line of it, from 1, where there still is one.
    pub(super) line: Option<u32>,
    pub(super) new: String,
}

struct Touch {
    who: Caller,
    /// What it wrote there, or nothing for one that only read.
    wrote: Option<(Option<u32>, String)>,
}

/// The files that agents have read and changed with the tools of Hex, and those that their own tools have changed.
#[derive(Default)]
pub(super) struct Touched {
    files: HashMap<PathBuf, Vec<Touch>>,
}

impl Touched {
    fn add(&mut self, path: &Path, touch: Touch) {
        let touches = self.files.entry(path.to_path_buf()).or_default();
        if touches.len() >= MOST_TOUCHES {
            touches.remove(0);
        }
        touches.push(touch);
    }

    /// An agent knows what stands in a file now.
    pub(super) fn seen(&mut self, path: &Path, who: Caller) {
        if who.chat.is_some() {
            self.add(path, Touch { who, wrote: None });
        }
    }

    /// An agent has changed a file.
    pub(super) fn wrote(&mut self, path: &Path, who: Caller, line: Option<u32>, new: &str) {
        self.add(path, Touch { who, wrote: Some((line, new.to_owned())) });
    }

    /// What others have changed in a file since `me` has seen it. One that has never seen it hears only of those that are still at
    /// work, because it may have read the file with a tool of its own after the others were done. Which agent a caller is may have
    /// turned out by now, and `name` says it.
    pub(super) fn news(&self, path: &Path, me: u64, name: impl Fn(Caller) -> Option<u64>, is_at_work: impl Fn(u64) -> bool) -> Vec<News> {
        let touches: &[Touch] = self.files.get(path).map(Vec::as_slice).unwrap_or_default();
        let last = touches.iter().rposition(|touch| name(touch.who) == Some(me));
        let since = touches[last.map_or(0, |at| at + 1)..].iter();
        since
            .filter_map(|touch| {
                let (line, new) = touch.wrote.clone()?;
                let by = name(touch.who).filter(|by| *by != me)?;
                (last.is_some() || is_at_work(by)).then_some(News { by, line, new })
            })
            .collect()
    }

    /// The chats that are gone have seen nothing.
    pub(super) fn keep(&mut self, is_there: impl Fn(u64) -> bool) {
        self.files.retain(|_, touches| {
            touches.retain(|touch| touch.who.chat.is_some_and(&is_there));
            !touches.is_empty()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn call(chat: u64, call: u64) -> Caller {
        Caller { chat: Some(chat), call }
    }

    /// Calls 5 and above of chat 1 are those of agent 9, which runs in its program.
    fn name(who: Caller) -> Option<u64> {
        if who.chat == Some(1) && who.call >= 5 { Some(9) } else { who.chat }
    }

    #[test]
    fn whoever_has_seen_a_file_hears_what_others_did_there_since() {
        let path = Path::new("a.hor");
        let mut all = Touched::default();
        let by = |all: &Touched, me: u64| all.news(path, me, name, |_| false).iter().map(|news| news.by).collect::<Vec<_>>();
        all.seen(path, call(1, 1));
        all.seen(path, call(2, 2));
        all.wrote(path, call(2, 3), Some(4), "two");
        assert_eq!((by(&all, 1), by(&all, 2)), (vec![2], Vec::<u64>::new()));
        assert_eq!(all.news(path, 1, name, |_| false), [News { by: 2, line: Some(4), new: "two".to_owned() }]);
        all.seen(path, call(1, 4));
        assert!(by(&all, 1).is_empty(), "it has read it again");
        // An agent in the same program is somebody else.
        all.wrote(path, call(1, 5), None, "nine");
        assert_eq!((by(&all, 1), by(&all, 2), by(&all, 9)), (vec![9], vec![9], Vec::<u64>::new()));
        assert_eq!(all.news(Path::new("b.hor"), 1, name, |_| true), []);
    }

    #[test]
    fn whoever_has_not_seen_a_file_hears_only_of_those_that_still_work_on_it() {
        let path = Path::new("a.hor");
        let mut all = Touched::default();
        all.wrote(path, call(2, 3), None, "two");
        all.wrote(path, call(3, 4), None, "three");
        let by: Vec<u64> = all.news(path, 1, name, |id| id == 3).iter().map(|news| news.by).collect();
        assert_eq!(by, [3]);
        all.keep(|chat| chat != 3);
        assert_eq!(all.news(path, 1, name, |_| true).len(), 1);
        for number in 0..200 {
            all.seen(path, call(1, number % 5));
        }
        assert_eq!(all.files[path].len(), MOST_TOUCHES);
    }
}
