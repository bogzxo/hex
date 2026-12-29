//! Breakpoints that stay with their lines while the text around them changes, and what of the debugger Hex keeps for a
//! project from one run to the next.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use horizon_text::TextDocument;
use serde::{Deserialize, Serialize};

use super::{BreakpointSpec, DebugManager, parse_hit_condition};

/// What is written down of a breakpoint. The rest is known only while a program runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct KeptBreakpoint {
    path: PathBuf,
    line: u32,
    /// What the line says, to find it again in a file that was changed elsewhere.
    text: Option<String>,
    off: bool,
    condition: Option<String>,
    hits: Option<String>,
    log: Option<String>,
}

/// Breakpoints, watches and what else to stop at, of one project.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptStops {
    breakpoints: Vec<KeptBreakpoint>,
    functions: Vec<String>,
    watches: Vec<String>,
    exceptions: BTreeMap<String, bool>,
    /// What F5 starts there, when somebody chose it.
    pub launch: Option<String>,
    /// The arguments of its programs, by the ids of their configurations.
    pub arguments: BTreeMap<String, Vec<String>>,
}

impl KeptStops {
    pub fn read(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    pub fn write(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// Where the line `at` is after `old` lines from `first` on were replaced by `new`. In the replaced ones it is the
/// line that says what it said, or else the one that is as far down.
fn after_edit(at: usize, text: Option<&str>, first: usize, old: usize, new: &[String]) -> usize {
    if at < first {
        return at;
    }
    if at >= first + old {
        return at - old + new.len();
    }
    let offset = at - first;
    first + same_line(offset, text, new).unwrap_or_else(|| offset.min(new.len().saturating_sub(1)))
}

/// The line nearest to `at` that says `text`.
fn same_line(at: usize, text: Option<&str>, lines: &[String]) -> Option<usize> {
    let text = text.filter(|text| !text.is_empty())?;
    let says_so = lines.iter().enumerate().filter(|(_, line)| line.trim() == text);
    says_so.map(|(line, _)| line).min_by_key(|line| line.abs_diff(at))
}

impl DebugManager {
    /// Moves the breakpoints of `path` along with the edits of `doc` since the last time. Whether one moved.
    ///
    /// The debugger isn't told before the file is saved, because the program was built from what the file said.
    pub fn breakpoints_follow(&mut self, path: &Path, doc: &TextDocument) -> bool {
        let Some(list) = self.breakpoints.get_mut(path) else {
            return false;
        };
        let now = doc.stamp();
        let before = self.followed.get(path).copied();
        if before == Some(now) && list.iter().all(|bp| bp.text.is_some()) {
            return false;
        }
        self.followed.insert(path.to_owned(), now);
        let lines = doc.lines();
        let edit = before.and_then(|stamp| doc.lines_since(stamp));
        let last = lines.len().saturating_sub(1);
        let mut moved = false;
        for bp in list.iter_mut() {
            let at = bp.line as usize;
            let found = match (&bp.text, edit) {
                // One without a text was set after the edit.
                (None, _) => Some(at),
                (_, Some((_, 0, _))) => None,
                (text, Some((first, old, new))) => {
                    let known = at < lines.len() + old - new.len();
                    known.then(|| after_edit(at, text.as_deref(), first, old, new).min(last))
                }
                (text, None) => {
                    let stays = lines.get(at).is_some_and(|line| Some(line.trim()) == text.as_deref());
                    if stays { None } else { same_line(at, text.as_deref(), lines) }
                }
            };
            // Without its line it stays as it is, to find the line again when the file has it back.
            let Some(to) = found else {
                continue;
            };
            if to != at {
                moved = true;
                bp.bound_line = (bp.bound_line + to as u32).saturating_sub(bp.line).min(last as u32);
                bp.line = to as u32;
            }
            // Only what was written in the line itself makes it say something else.
            let written = edit.is_none_or(|(first, _, new)| (first..first + new.len()).contains(&to));
            if bp.text.is_none() || written {
                let text = lines.get(to).map_or("", |line| line.trim());
                if bp.text.as_deref() != Some(text) {
                    bp.text = Some(text.to_owned());
                    self.stops_changed = true;
                }
            }
        }
        if moved {
            list.sort_by_key(|bp| bp.line);
            list.dedup_by_key(|bp| bp.line);
            self.stops_changed = true;
            self.debug_revision += 1;
        }
        moved
    }

    /// A file was saved, so its lines are what the debugger is to know now.
    pub fn breakpoints_saved(&mut self, path: &Path) {
        if self.breakpoints.contains_key(path) {
            self.sync_file_breakpoints(path);
        }
    }

    /// The breakpoints of a file, or of all files in a folder, go with it to its new place.
    pub fn breakpoints_renamed(&mut self, old: &Path, new: &Path) {
        let of_it: Vec<PathBuf> =
            self.breakpoints.keys().filter(|path| path.starts_with(old)).cloned().collect();
        for path in of_it {
            let Some(mut list) = self.breakpoints.remove(&path) else {
                continue;
            };
            self.followed.remove(&path);
            self.sync_file_breakpoints(&path);
            let to = match path.strip_prefix(old) {
                Ok(rest) if !rest.as_os_str().is_empty() => new.join(rest),
                _ => new.to_owned(),
            };
            for bp in &mut list {
                bp.path.clone_from(&to);
            }
            self.breakpoints.insert(to.clone(), list);
            self.sync_file_breakpoints(&to);
        }
    }

    /// Whether what is kept of a project changed since this was last asked.
    pub fn take_stops_changed(&mut self) -> bool {
        std::mem::take(&mut self.stops_changed)
    }

    pub fn kept_stops(&self) -> KeptStops {
        let kept = |bp: &BreakpointSpec| KeptBreakpoint {
            path: bp.path.clone(),
            line: bp.line,
            text: bp.text.clone(),
            off: !bp.enabled,
            condition: bp.condition.clone(),
            hits: bp.hit_condition.map(|hits| hits.to_string()),
            log: bp.log_message.clone(),
        };
        // Those that a pinned value brought along go with it.
        let watches = self.watches.iter().map(|watch| &watch.expression);
        KeptStops {
            breakpoints: self.breakpoints.values().flatten().map(kept).collect(),
            functions: self.function_breakpoints.clone(),
            watches: watches.filter(|name| !self.pin_watches.contains(name)).cloned().collect(),
            exceptions: self.exception_choice.clone(),
            launch: None,
            arguments: BTreeMap::new(),
        }
    }

    /// Takes what was kept of a project in place of what there is, which is another project's.
    pub fn take_kept_stops(&mut self, kept: KeptStops) {
        self.remove_all_breakpoints();
        self.followed.clear();
        for bp in kept.breakpoints {
            let mut spec = BreakpointSpec::new(bp.path.clone(), bp.line);
            spec.text = bp.text;
            spec.enabled = !bp.off;
            spec.condition = bp.condition;
            spec.hit_condition = bp.hits.and_then(|hits| parse_hit_condition(&hits).ok().flatten());
            spec.log_message = bp.log;
            self.breakpoints.entry(bp.path).or_default().push(spec);
        }
        self.function_breakpoints = kept.functions;
        self.exception_choice = kept.exceptions;
        let pinned = std::mem::take(&mut self.pin_watches);
        self.watches.retain(|watch| pinned.contains(&watch.expression));
        self.pin_watches = pinned;
        for expression in kept.watches {
            self.add_watch(expression);
        }
        self.stops_changed = false;
        self.debug_revision += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_text::TextPosition;

    fn write_at(doc: &mut TextDocument, line: usize, column: usize, text: &str) {
        let at = TextPosition::new(line, column);
        doc.set_caret(at, at);
        doc.insert(text);
    }

    fn lines_of(debug: &DebugManager, path: &Path) -> Vec<u32> {
        debug.file_breakpoints(path).iter().map(|bp| bp.line).collect()
    }

    #[test]
    fn breakpoints_stay_with_their_lines() {
        let path = Path::new("a.py");
        let mut debug = DebugManager::default();
        let mut doc = TextDocument::from_text("one\ntwo\nthree\nfour");
        debug.toggle_breakpoint(path, 1);
        debug.toggle_breakpoint(path, 3);
        assert!(!debug.breakpoints_follow(path, &doc));

        write_at(&mut doc, 0, 3, "\nnew\nnewer");
        assert!(debug.breakpoints_follow(path, &doc));
        assert_eq!(lines_of(&debug, path), [3, 5]);

        // A new line before the text of the line pushes it down, behind it the line stays.
        write_at(&mut doc, 3, 0, "\n");
        debug.breakpoints_follow(path, &doc);
        assert_eq!(lines_of(&debug, path), [4, 6]);
        write_at(&mut doc, 4, 3, "\n");
        debug.breakpoints_follow(path, &doc);
        assert_eq!(lines_of(&debug, path), [4, 7]);

        // One that is set after an edit is where it was put.
        write_at(&mut doc, 0, 0, "\n");
        debug.toggle_breakpoint(path, 0);
        debug.breakpoints_follow(path, &doc);
        assert_eq!(lines_of(&debug, path), [0, 5, 8]);
    }

    #[test]
    fn what_is_kept_comes_back_and_finds_its_lines() {
        let path = Path::new("a.py");
        let mut debug = DebugManager::default();
        let doc = TextDocument::from_text("one\ntwo\nthree");
        debug.toggle_breakpoint(path, 1);
        debug.set_breakpoint_condition(path, 1, Some("x > 2".to_owned()));
        debug.set_breakpoint_hit_condition(path, 1, parse_hit_condition(">=5").unwrap());
        debug.set_breakpoint_enabled(path, 1, false);
        debug.breakpoints_follow(path, &doc);
        debug.add_watch("total");
        debug.toggle_function_breakpoint("main").unwrap();
        debug.set_exception_filter("raised", true).unwrap();
        assert!(debug.take_stops_changed());
        assert!(!debug.take_stops_changed());

        let text = debug.kept_stops().write();
        let mut next = DebugManager::default();
        next.toggle_breakpoint(Path::new("of_another_project.py"), 7);
        next.take_kept_stops(KeptStops::read(&text).expect("what was written"));
        assert!(!next.take_stops_changed());
        assert_eq!(next.kept_stops(), debug.kept_stops());

        // The file was changed outside of Hex meanwhile.
        let doc = TextDocument::from_text("zero\none\nhalf\ntwo\nthree");
        assert!(next.breakpoints_follow(path, &doc));
        let bp = next.breakpoint_at(path, 3).expect("the breakpoint at its line");
        assert_eq!(bp.condition.as_deref(), Some("x > 2"));
        assert!(!bp.enabled && bp.hit_condition.is_some());
    }

    #[test]
    fn breakpoints_wait_for_lines_that_are_gone() {
        let path = Path::new("a.py");
        let mut debug = DebugManager::default();
        let whole = "one\ntwo\nthree\nfour";
        for line in 1..4 {
            debug.toggle_breakpoint(path, line);
        }
        debug.breakpoints_follow(path, &TextDocument::from_text(whole));

        // Another branch of the project has less in the file, and something is typed there.
        let mut short = TextDocument::from_text("one\ntwo");
        assert!(!debug.breakpoints_follow(path, &short));
        assert_eq!(lines_of(&debug, path), [1, 2, 3]);
        write_at(&mut short, 0, 0, "zero ");
        assert!(!debug.breakpoints_follow(path, &short));
        assert!(!debug.breakpoints_follow(path, &TextDocument::from_text("")));

        let back = TextDocument::from_text(&format!("new\n{whole}"));
        assert!(debug.breakpoints_follow(path, &back));
        assert_eq!(lines_of(&debug, path), [2, 3, 4]);
    }

    #[test]
    fn a_renamed_folder_takes_its_breakpoints_along() {
        let mut debug = DebugManager::default();
        debug.toggle_breakpoint(Path::new("src/a.py"), 1);
        debug.toggle_breakpoint(Path::new("other/b.py"), 2);
        debug.breakpoints_renamed(Path::new("src"), Path::new("source"));
        assert_eq!(lines_of(&debug, Path::new("source/a.py")), [1]);
        assert_eq!(lines_of(&debug, Path::new("other/b.py")), [2]);
        assert_eq!(debug.breakpoint_count(), 2);
    }
}
