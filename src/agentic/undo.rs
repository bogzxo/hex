//! What each turn of an agent changed, kept so that it can be taken back: a whole turn, one file
//! or one hunk. Only the files a turn changed are kept, as they were before and after, on disk under
//! the chat's own folder and not much more than [`MOST_BYTES_PER_CHAT`] of it.
//!
//! A turn changes files with tools, which say what they do, and with commands, which don't. So the
//! project is looked at before and after it, and what somebody else saved meanwhile stays theirs.
//!
//! Taking something back never writes over later work: where the user changed the same lines since,
//! it says so and leaves the file alone. Every text here has `\n` line endings; the caller puts
//! back the file's own.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::before::{Crlf, Differs, Project, key, lf};
pub use super::before::{Before, Held, Reading, Stamp, read_held};
use crate::editor::write_note;
use crate::vcs::line_diff::{self, GitHunk};

/// The most kept for one chat; the oldest turns go first.
pub const MOST_BYTES_PER_CHAT: u64 = 50 * 1024 * 1024;
/// Of a new file that is larger only its size and time are kept, which is enough to delete it again.
const MOST_NEW_BYTES: usize = 256 * 1024;
/// The most hunks listed for one file.
const MOST_HUNKS: usize = 24;
/// So long the end of a turn waits until the project before it has been read.
const TO_READ: Duration = Duration::from_secs(60);

/// One line range of a file that a turn changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkSummary {
    /// 1-based, in the file as the turn left it.
    pub line: usize,
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSummary {
    /// Its place in the turn.
    pub at: usize,
    pub path: PathBuf,
    /// The file name, for the list.
    pub name: String,
    pub created: bool,
    pub deleted: bool,
    /// What was there before is known, so it can be put back.
    pub undoable: bool,
    /// The chats that may have written it as well.
    pub others: Vec<u64>,
    pub hunks: Vec<HunkSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSummary {
    pub number: u32,
    /// The first line of what was asked.
    pub label: String,
    pub files: Vec<FileSummary>,
    /// How many more files only its agents have changed, those with programs of their own. The store doesn't know them.
    pub of_agents: usize,
}

/// The kept state of one file of one turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub path: PathBuf,
    pub before: Before,
    /// `None` when the turn deleted the file.
    pub after: Option<Held>,
    /// It was changed where the person had text that they hadn't saved, so it isn't on the disk.
    pub unsaved: bool,
    /// How many folders above a new file are new too.
    pub folders: usize,
    /// How the lines of the file ended before the turn, where that is known.
    pub crlf: Crlf,
    /// The chats that worked at the same time, if no tool has told of the whole change. Then a command did it, and it could be
    /// one of theirs.
    pub others: Vec<u64>,
}

#[derive(Debug, Clone)]
struct Touched {
    path: PathBuf,
    /// The file as Hex first saw it in this turn; `Some(None)` when it was not there.
    early: Option<Option<Held>>,
    /// What a tool of Hex did, with the whole text before and after. The person may have written between two of them.
    exact: Vec<(Option<String>, Option<String>)>,
    /// What the program of the agent says about its own tools.
    edits: Vec<(String, String)>,
    /// The whole text of its last full write.
    written: Option<String>,
    unsaved: bool,
}

/// What somebody else did to a file during a turn.
#[derive(Debug, Clone)]
enum Foreign {
    /// They left this in it, and nobody knows what it was before.
    Left(Option<Held>),
    /// They made the one of the other.
    Changed { by_person: bool, before: Before, after: Option<Held> },
    /// The program of another agent says this about its tools.
    Told(Touched),
}

/// What Hex has of a file that is open in it.
#[derive(Debug, Clone, Default)]
pub struct Open {
    /// As it was last read or written.
    pub saved: Option<String>,
    /// What the person hasn't saved.
    pub unsaved: Option<String>,
}

/// The turn that is running.
#[derive(Debug, Clone)]
pub struct ActiveTurn {
    /// Its number in the chat.
    pub number: u32,
    label: String,
    files: Vec<Touched>,
    /// What others did to a file while the turn ran, in that order.
    others: HashMap<String, Vec<Foreign>>,
    /// The chats that have worked during the turn.
    beside: BTreeSet<u64>,
    /// The project before it.
    pub before: Reading,
    began: SystemTime,
}

/// The text of a file with `\n` endings: `Ok(None)` when it is not there.
pub fn read_text(path: &Path) -> Result<Option<String>, ()> {
    match read_held(path) {
        Ok(None) => Ok(None),
        Ok(Some(Held::Text(text))) => Ok(Some(text)),
        _ => Err(()),
    }
}

/// `content` with the edits `(old, new)` undone, newest first. `None` when any of them can't be
/// undone for certain: its new text is gone, was changed or is there more than once.
#[must_use]
pub fn revert_edits(content: &str, edits: &[(String, String)]) -> Option<String> {
    let crlf = content.contains("\r\n");
    let ending = |text: &str| {
        if crlf {
            lf(text).replace('\n', "\r\n")
        } else {
            lf(text)
        }
    };
    let mut text = content.to_owned();
    for (old, new) in edits.iter().rev() {
        let (old, new) = (ending(old), ending(new));
        if old.is_empty() || new.is_empty() {
            return None;
        }
        // An edit that never landed, or was undone already: its new text is only part of the old.
        if old.contains(&new) && text.contains(&old) {
            return None;
        }
        let mut found = text.match_indices(&new);
        let (at, _) = found.next()?;
        if found.next().is_some() {
            return None;
        }
        text.replace_range(at..at + new.len(), &old);
    }
    Some(text)
}

impl Foreign {
    /// What was in the file after it, where that is certain.
    const fn left(&self) -> Option<&Option<Held>> {
        match self {
            Self::Left(after) | Self::Changed { after, .. } => Some(after),
            Self::Told(_) => None,
        }
    }
}

impl ActiveTurn {
    /// Starts to follow a turn run in `folder`, for the request `asked`.
    #[must_use]
    pub fn begin(folder: &Path, asked: &str) -> Self {
        let first = asked.lines().map(str::trim).find(|line| !line.is_empty());
        Self {
            number: 1,
            label: first.unwrap_or("").chars().take(48).collect(),
            files: Vec::new(),
            others: HashMap::new(),
            beside: BTreeSet::new(),
            before: Reading::of(folder),
            began: SystemTime::now(),
        }
    }

    /// The files that the agent said it has changed so far.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().map(|file| file.path.as_path())
    }

    fn file(&mut self, path: &Path) -> &mut Touched {
        let at = self.files.iter().position(|file| key(&file.path) == key(path)).unwrap_or_else(|| {
            let early = read_held(path).ok();
            self.files.push(Touched { path: path.to_path_buf(), early, exact: Vec::new(), edits: Vec::new(), written: None, unsaved: false });
            self.files.len() - 1
        });
        &mut self.files[at]
    }

    /// The agent said it changes `path`: `old` became `new`, or `new` is the whole file.
    pub fn touched(&mut self, path: &Path, tool: &str, old: &str, new: &str) {
        let file = self.file(path);
        match tool {
            "Write" => {
                file.written = Some(lf(new));
                file.edits.clear();
            }
            "Delete" => {
                file.written = None;
                file.edits.clear();
            }
            _ => file.edits.push((lf(old), lf(new))),
        }
    }

    /// A tool of Hex is about to give a file this text. `None` stands for no file. `unsaved` text isn't on the disk.
    pub fn changes(&mut self, path: &Path, before: Option<&str>, after: Option<&str>, unsaved: bool) {
        let file = self.file(path);
        let (before, after) = (before.map(lf), after.map(lf));
        file.unsaved |= unsaved;
        match file.exact.last_mut() {
            Some(last) if last.1 == before => last.1 = after,
            _ => file.exact.push((before, after)),
        }
    }

    /// The person saved this in a file, which had `before` until then if that is known. `None` when it is gone.
    pub fn saved(&mut self, path: &Path, before: Option<&str>, held: Option<Held>) {
        let of = key(path);
        // A tool saves its own change the same way.
        let wrote = self.files.iter().find(|file| key(&file.path) == of).and_then(|file| file.exact.last());
        if wrote.is_some_and(|(_, after)| after.as_deref() == held.as_ref().and_then(Held::text)) {
            return;
        }
        let did = match before {
            Some(before) => Foreign::Changed { by_person: true, before: Before::Held(before.into()), after: held },
            None => Foreign::Left(held),
        };
        self.hears(of, did);
    }

    /// Another agent made `after` of `before`.
    pub fn changed_by_another(&mut self, path: &Path, before: Before, after: Option<Held>) {
        self.hears(key(path), Foreign::Changed { by_person: false, before, after });
    }

    fn hears(&mut self, of: String, did: Foreign) {
        let before = self.others.entry(of).or_default();
        // What a tool has changed is saved like a text of the person, and then it is told twice.
        if did.left().is_none_or(|now| before.last().and_then(Foreign::left) != Some(now)) {
            before.push(did);
        }
    }

    /// Another agent is still at work, and its program has said this about the files so far. What a tool of Hex did for it is
    /// known already.
    pub fn hears_of(&mut self, other: &Self) {
        for file in other.files.iter().filter(|file| file.exact.is_empty()) {
            self.hears(key(&file.path), Foreign::Told(file.clone()));
        }
    }

    /// What a file would have held at the end if only the others had changed it, from what it held `at_first` and holds `now`.
    /// The error is as near as that can be known, because they wrote in the same lines.
    fn without_own(&self, of: &str, at_first: Before, now: Option<&Held>) -> Result<Before, Before> {
        let has_told = self.files.iter().any(|file| key(&file.path) == of);
        let (mut text, mut is_sure) = (at_first, true);
        for did in self.others.get(of).into_iter().flatten() {
            let (by_person, before, after) = match did {
                Foreign::Left(left) => {
                    // Something of this turn may be in there.
                    is_sure &= !has_told;
                    text = as_before(left.clone());
                    continue;
                }
                Foreign::Changed { by_person, before, after } => (*by_person, before.clone(), after.clone()),
                Foreign::Told(file) => match file.left_whole(now) {
                    Some(whole) => {
                        text = as_before(whole);
                        continue;
                    }
                    None => (false, file.without(now), now.cloned()),
                },
            };
            match put_onto(&text, &before, after.as_ref()) {
                Some(both) => text = both,
                None => {
                    is_sure = false;
                    // What the person wrote is never called something of an agent.
                    if by_person {
                        text = as_before(after);
                    }
                }
            }
        }
        if is_sure { Ok(text) } else { Err(text) }
    }

    /// Another chat, or an agent, works in the project at the same time.
    pub fn is_beside(&mut self, chat: u64) {
        self.beside.insert(chat);
    }

    /// Works out what each file held before the turn and holds now. `open` is what Hex has of the files it has open, by
    /// [`Self::key_of`].
    pub fn settle(&self, open: &HashMap<String, Open>) -> Vec<Stored> {
        let project = self.before.wait(TO_READ);
        let differs = project.map(Project::differs).unwrap_or_default();
        let crlf: HashMap<String, Crlf> = differs.iter().map(|it| (key(&it.path), it.crlf)).collect();
        let crlf = |of: &str| crlf.get(of).copied().flatten();
        // Only the ends of its lines are others, which a list of changes can't show.
        let turned: HashSet<String> = differs.iter().filter(|it| it.ends_differ).map(|it| key(&it.path)).collect();
        let mut found: Vec<(Differs, bool)> = Vec::with_capacity(differs.len());
        for mut it in differs {
            let left = self.without_own(&key(&it.path), it.before, it.now.as_ref());
            let is_sure = left.is_ok();
            it.before = left.unwrap_or_else(|near| near);
            found.push((it, is_sure));
        }
        let mut stored: Vec<Stored> = Vec::new();
        let mut done: HashSet<String> = HashSet::new();
        for file in &self.files {
            let of = key(&file.path);
            if file.unsaved
                && let Some(now) = open.get(&of).and_then(|open| open.unsaved.as_deref())
            {
                let now = Some(Held::from(now));
                stored.push(Stored { path: file.path.clone(), before: file.without(now.as_ref()), after: now, unsaved: true, folders: 0, crlf: crlf(&of), others: Vec::new() });
                done.insert(of);
                continue;
            }
            // The file itself says more than the tools do, because a command may have changed it too. Only where others wrote in
            // the same lines the tools know better.
            let is_known = project.is_some_and(|project| project.had(&file.path).is_some());
            let is_unsure = found.iter().any(|(it, is_sure)| !is_sure && key(&it.path) == of);
            if is_known && !(is_unsure && file.is_told()) {
                continue;
            }
            done.insert(of.clone());
            let crlf = crlf(&of);
            let Ok(now) = read_held(&file.path) else { continue };
            let mut before = file.without(now.as_ref());
            if before == Before::Unknown
                && let Some(text) = open.get(&of).and_then(|open| open.saved.as_deref()).map(Held::from)
                && Some(&text) != now.as_ref()
            {
                before = Before::Held(text);
            }
            // What the agent wrote, so that a later change of the user's counts as the user's
            let after = match (&file.written, now) {
                (Some(written), Some(_)) if file.exact.is_empty() => Some(Held::Text(written.clone())),
                (_, now) => now,
            };
            stored.push(Stored { path: file.path.clone(), before, after, unsaved: false, folders: 0, crlf, others: Vec::new() });
        }
        for (Differs { path, before, now, crlf, .. }, _) in found {
            let of = key(&path);
            if done.contains(&of) {
                continue;
            }
            let is_told = self.files.iter().any(|file| key(&file.path) == of && file.explains(&before, now.as_ref()));
            let others = if is_told { Vec::new() } else { self.beside.iter().copied().collect() };
            stored.push(Stored { path, before, after: now, unsaved: false, folders: 0, crlf, others });
        }
        stored.retain(|it| match (&it.before, &it.after) {
            (Before::Absent, None) => false,
            (Before::Held(before), Some(after)) => before != after || turned.contains(&key(&it.path)),
            _ => true,
        });
        for it in &mut stored {
            if it.before == Before::Absent {
                it.folders = self.new_folders(&it.path);
                if it.after.as_ref().is_some_and(|after| match after {
                    Held::Text(text) => text.len() > MOST_NEW_BYTES,
                    Held::Raw(bytes) => bytes.len() > MOST_NEW_BYTES,
                    Held::Large(_) => false,
                }) {
                    it.after = Held::large(&it.path);
                }
            }
            if matches!(it.before, Before::Held(Held::Large(_))) {
                it.before = Before::Unknown;
            }
        }
        stored
    }

    /// What `open` is asked with in [`Self::settle`].
    pub fn key_of(path: &Path) -> String {
        key(path)
    }

    /// The first line of what was asked.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// How many of the folders above a file were made in this turn.
    fn new_folders(&self, path: &Path) -> usize {
        let is_new = |folder: &&Path| fs::metadata(folder).and_then(|meta| meta.created()).is_ok_and(|made| made >= self.began);
        path.ancestors().skip(1).take_while(is_new).count()
    }
}

impl Touched {
    /// Whether what was said about it is enough to take it back out of a text that somebody else has changed too.
    fn is_told(&self) -> bool {
        !matches!(self.without(read_held(&self.path).ok().flatten().as_ref()), Before::Unknown)
    }

    /// Its last whole text with what was changed in that afterwards.
    fn wrote(&self) -> Option<String> {
        self.edits.iter().try_fold(self.written.clone()?, |text, (old, new)| text.contains(old.as_str()).then(|| text.replacen(old.as_str(), new, 1)))
    }

    /// What the agent left there if it wrote or deleted it as a whole.
    fn left_whole(&self, now: Option<&Held>) -> Option<Option<Held>> {
        if self.written.is_some() {
            return self.wrote().map(|text| Some(Held::Text(text)));
        }
        (self.exact.is_empty() && self.edits.is_empty() && now.is_none()).then_some(None)
    }

    /// Whether what was said about it is all that lies between the two texts.
    fn explains(&self, before: &Before, after: Option<&Held>) -> bool {
        if self.written.is_some() {
            return self.exact.is_empty() && self.wrote().as_deref() == after.and_then(Held::text);
        }
        match (&self.exact[..], after) {
            // It was deleted, and is gone.
            ([], None) => self.edits.is_empty(),
            _ => self.without(after) == *before,
        }
    }

    /// What `now` would be without what the agent did here.
    fn without(&self, now: Option<&Held>) -> Before {
        if !self.exact.is_empty() {
            if !self.edits.is_empty() || self.written.is_some() {
                return Before::Unknown;
            }
            let mut left = now.cloned();
            for (before, after) in self.exact.iter().rev() {
                let before = before.as_deref().map_or(Before::Absent, |text| Before::Held(Held::from(text)));
                let after = after.as_deref().map(Held::from);
                match undo_text(&before, after.as_ref(), left.as_ref(), None) {
                    Ok(without) => left = without,
                    // The person wrote on in the same lines. Then they decide what stays.
                    Err(_) => return Before::Unknown,
                }
            }
            return left.map_or(Before::Absent, Before::Held);
        }
        let unrecorded = self.written.is_some() || self.edits.is_empty() || self.edits.iter().any(|(old, new)| old.is_empty() || new.is_empty());
        let undone = now.and_then(Held::text).filter(|_| !unrecorded).and_then(|now| revert_edits(now, &self.edits));
        match (undone, &self.early) {
            (Some(text), _) => Before::Held(Held::Text(text)),
            (None, Some(None)) => Before::Absent,
            (None, Some(Some(early))) if Some(early) != now && early.text() != self.written.as_deref() => Before::Held(early.clone()),
            _ => Before::Unknown,
        }
    }
}

fn as_before(held: Option<Held>) -> Before {
    held.map_or(Before::Absent, Before::Held)
}

/// `text` with the change that made `after` of `before`. `None` where that isn't certain.
fn put_onto(text: &Before, before: &Before, after: Option<&Held>) -> Option<Before> {
    let after = as_before(after.cloned());
    if *text == after {
        return Some(after);
    }
    let held = |it: &Before| match it {
        Before::Held(held) => Some(Some(held.clone())),
        Before::Absent => Some(None),
        Before::Unknown => None,
    };
    undo_text(&after, held(before)?.as_ref(), held(text)?.as_ref(), None).ok().map(as_before)
}

/// Splits keeping the endings, so that putting the parts together gives the text again.
fn parts(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn overlaps(user: &GitHunk, start: usize, end: usize) -> bool {
    let user_end = user.old_start + user.old_count;
    if user.old_count == 0 || start == end {
        user.old_start <= end && start <= user_end
    } else {
        user.old_start < end && start < user_end
    }
}

/// What the file should hold with the turn's change (or only its hunk `hunk`) taken back:
/// `Ok(None)` to delete it. `before` and `after` are what the turn found and left, `current` what
/// is there now. An error says why nothing may be written.
pub fn undo_text(
    before: &Before,
    after: Option<&Held>,
    current: Option<&Held>,
    hunk: Option<usize>,
) -> Result<Option<Held>, &'static str> {
    const CHANGED: &str = "the same lines were changed since";
    let before = match before {
        Before::Unknown => return Err("the previous content wasn't recorded"),
        Before::Absent => None,
        Before::Held(held) => Some(held),
    };
    let texts = (before.and_then(Held::text), after.and_then(Held::text), current.and_then(Held::text));
    let (Some(before), Some(after), Some(current)) = texts else {
        // A file made or deleted as a whole is put back only when nothing happened to it since
        return if current == after {
            Ok(before.cloned())
        } else {
            Err(CHANGED)
        };
    };
    if hunk.is_none() && current == after {
        return Ok(Some(before.into()));
    }
    let (old, new, now) = (parts(before), parts(after), parts(current));
    let agent = line_diff::diff(&old, &new);
    let user = line_diff::diff(&new, &now);
    // Text that somebody typed beside the agent never had its change, and one that was taken back by hand has it no longer.
    let since_before = line_diff::diff(&old, &now);
    let is_as_before = |change: &GitHunk| !since_before.iter().any(|user| overlaps(user, change.old_start, change.old_start + change.old_count));
    let mut wanted: Vec<&GitHunk> = match hunk {
        Some(at) => vec![agent.get(at).ok_or("the change no longer exists")?],
        None => agent.iter().collect(),
    };
    // from the bottom up, so the places above stay where they are
    wanted.sort_by(|a, b| b.new_start.cmp(&a.new_start));
    let mut out = now.clone();
    for change in wanted {
        let (start, end) = (change.new_start, change.new_start + change.new_count);
        if user.iter().any(|u| overlaps(u, start, end)) {
            if is_as_before(change) {
                continue;
            }
            return Err(CHANGED);
        }
        let moved: isize = user
            .iter()
            .filter(|u| u.old_start + u.old_count <= start)
            .map(|u| u.new_count as isize - u.old_count as isize)
            .sum();
        let from = start.checked_add_signed(moved).ok_or(CHANGED)?;
        let to = from + change.new_count;
        if to > out.len() {
            return Err(CHANGED);
        }
        out.splice(
            from..to,
            old[change.old_start..change.old_start + change.old_count]
                .iter()
                .copied(),
        );
    }
    Ok(Some(Held::Text(out.concat())))
}

/// What the list says about a file, with what is needed to read it again.
fn entry_of(stored: &Stored, held: &Names) -> Value {
    let hunks: Vec<[usize; 3]> = match (&stored.before, &stored.after) {
        (Before::Held(Held::Text(before)), Some(Held::Text(after))) => line_diff::diff(&parts(before), &parts(after))
            .into_iter()
            .take(MOST_HUNKS)
            .map(|h| [h.new_start + 1, h.new_count, h.old_count])
            .collect(),
        _ => Vec::new(),
    };
    json!({
        "path": stored.path.to_string_lossy(),
        "before": held.before,
        "after": held.after,
        "unsaved": stored.unsaved,
        "folders": stored.folders,
        "crlf": stored.crlf,
        "others": stored.others,
        "hunks": hunks,
        "done": false,
    })
}

/// How the two sides of a file are kept.
struct Names {
    before: Value,
    after: Value,
}

fn others_of(entry: &Value) -> Vec<u64> {
    entry["others"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect()
}

fn summary_of(at: usize, entry: &Value) -> Option<FileSummary> {
    if entry["done"] == true {
        return None;
    }
    let path = PathBuf::from(entry["path"].as_str()?);
    let number = |value: &Value| value.as_u64().and_then(|number| usize::try_from(number).ok()).unwrap_or_default();
    let hunks = entry["hunks"].as_array()?.iter().map(|hunk| HunkSummary { line: number(&hunk[0]), added: number(&hunk[1]), removed: number(&hunk[2]) });
    Some(FileSummary {
        at,
        name: path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |name| name.to_string_lossy().into_owned()),
        created: entry["before"] == ABSENT,
        deleted: entry["after"] == ABSENT,
        undoable: entry["before"] != UNKNOWN,
        others: others_of(entry),
        hunks: hunks.collect(),
        path,
    })
}

const ABSENT: &str = "absent";
const UNKNOWN: &str = "unknown";

/// The kept turns of all chats, under one folder.
#[derive(Debug, Clone)]
pub struct UndoStore {
    root: PathBuf,
}

impl UndoStore {
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("agent-undo"),
        }
    }

    fn chat_dir(&self, chat: u64) -> PathBuf {
        self.root.join(chat.to_string())
    }

    /// The numbers of the kept turns of a chat, oldest first.
    fn turns(&self, chat: u64) -> Vec<u32> {
        let mut turns: Vec<u32> = fs::read_dir(self.chat_dir(chat))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect();
        turns.sort_unstable();
        turns
    }

    /// The numbers of the kept turns of a chat, the oldest first.
    #[must_use]
    pub fn numbers(&self, chat: u64) -> Vec<u32> {
        self.turns(chat)
    }

    /// The number of the next turn of a chat.
    #[must_use]
    pub fn next(&self, chat: u64) -> u32 {
        self.turns(chat).last().map_or(1, |last| last + 1)
    }

    fn turn_dir(&self, chat: u64, turn: u32) -> PathBuf {
        self.chat_dir(chat).join(turn.to_string())
    }

    fn index(&self, chat: u64, turn: u32) -> Option<Value> {
        serde_json::from_slice(&fs::read(self.turn_dir(chat, turn).join("turn.json")).ok()?).ok()
    }

    /// Keeps what a turn has changed, in place of what was kept of it before. While it runs that happens again and again, so
    /// that it can be taken back too when Hex or the whole computer ends in the middle of it.
    pub fn keep(&self, chat: u64, turn: u32, label: &str, files: &[Stored]) -> std::io::Result<()> {
        let folder = self.turn_dir(chat, turn);
        if files.is_empty() {
            return match fs::remove_dir_all(&folder) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        fs::create_dir_all(&folder)?;
        let old: Vec<PathBuf> = fs::read_dir(&folder)?.flatten().map(|entry| entry.path()).collect();
        // The old list stays right until the new one is there, so nothing it names is written over.
        let names = old.iter().filter_map(|path| path.file_stem()?.to_str()?.split('-').next()?.parse::<u32>().ok());
        let time = names.max().map_or(1, |last| last + 1);
        let mut entries = Vec::with_capacity(files.len());
        for (at, file) in files.iter().enumerate() {
            let side = |side: &str, held: &Held| -> std::io::Result<Value> {
                let (end, bytes) = match held {
                    Held::Text(text) => ("text", text.as_bytes()),
                    Held::Raw(bytes) => ("raw", bytes.as_slice()),
                    Held::Large(stamp) => return Ok(json!([stamp.len, stamp.at])),
                };
                let name = format!("{time}-{at}-{side}.{end}");
                fs::write(folder.join(&name), bytes)?;
                Ok(name.into())
            };
            let before = match &file.before {
                Before::Absent => ABSENT.into(),
                Before::Unknown => UNKNOWN.into(),
                Before::Held(held) => side("before", held)?,
            };
            let after = file.after.as_ref().map_or(Ok(ABSENT.into()), |held| side("after", held))?;
            entries.push(entry_of(file, &Names { before, after }));
        }
        let list = folder.join("turn.json");
        write_note(&list, json!({ "label": label, "files": entries }).to_string().as_bytes()).map_err(std::io::Error::other)?;
        for path in old.into_iter().filter(|path| *path != list) {
            let _ = fs::remove_file(path);
        }
        self.prune(chat);
        Ok(())
    }

    fn prune(&self, chat: u64) {
        let turns = self.turns(chat);
        let size = |turn: u32| -> u64 {
            fs::read_dir(self.turn_dir(chat, turn))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| entry.metadata().ok())
                .map(|meta| meta.len())
                .sum()
        };
        let mut total = 0;
        // newest first: everything from the first turn that no longer fits is let go, but never the newest itself
        for (at, &turn) in turns.iter().rev().enumerate() {
            total += size(turn);
            if at > 0 && total > MOST_BYTES_PER_CHAT {
                let _ = fs::remove_dir_all(self.turn_dir(chat, turn));
            }
        }
    }

    /// The kept state of file `file` of a turn, unless it was taken back already.
    #[must_use]
    pub fn load(&self, chat: u64, turn: u32, file: usize) -> Option<Stored> {
        let index = self.index(chat, turn)?;
        let entry = index.get("files")?.get(file)?;
        if entry["done"] == true {
            return None;
        }
        let folder = self.turn_dir(chat, turn);
        let side = |name: &Value| -> Option<Held> {
            if let Some(stamp) = name.as_array() {
                return Some(Held::Large(Stamp { len: stamp.first()?.as_u64()?, at: stamp.get(1)?.as_u64()? }));
            }
            let name = name.as_str()?;
            let bytes = fs::read(folder.join(name)).ok()?;
            if name.ends_with(".text") { String::from_utf8(bytes).ok().map(Held::Text) } else { Some(Held::Raw(bytes)) }
        };
        let before = match &entry["before"] {
            name if name == ABSENT => Before::Absent,
            name if name == UNKNOWN => Before::Unknown,
            name => Before::Held(side(name)?),
        };
        let after = if entry["after"] == ABSENT { None } else { Some(side(&entry["after"])?) };
        Some(Stored {
            path: PathBuf::from(entry["path"].as_str()?),
            before,
            after,
            unsaved: entry["unsaved"] == true,
            folders: entry["folders"].as_u64().and_then(|count| usize::try_from(count).ok()).unwrap_or_default(),
            crlf: entry["crlf"].as_bool(),
            others: others_of(entry),
        })
    }

    /// The places of the files of a turn that weren't taken back.
    #[must_use]
    pub fn files(&self, chat: u64, turn: u32) -> Vec<usize> {
        self.summary(chat, turn).map_or_else(Vec::new, |turn| turn.files.iter().map(|file| file.at).collect())
    }

    /// Files of a turn were taken back, each by its place. What is given stays of it, when it was only a hunk.
    pub fn taken_back(&self, chat: u64, turn: u32, files: Vec<(usize, Option<Held>)>) {
        let folder = self.turn_dir(chat, turn);
        let Some(mut index) = self.index(chat, turn) else { return };
        for (at, left) in files {
            let of_it = left.and_then(|after| Some(Stored { after: Some(after), ..self.load(chat, turn, at)? }));
            let Some(entry) = index["files"].get_mut(at) else { continue };
            match of_it.as_ref().zip(entry["after"].as_str().map(str::to_owned)) {
                Some((stored, name)) if name.ends_with(".text") => {
                    let text = stored.after.as_ref().and_then(Held::text).unwrap_or_default();
                    let _ = fs::write(folder.join(&name), text);
                    let names = Names { before: entry["before"].take(), after: name.into() };
                    *entry = entry_of(stored, &names);
                }
                _ => entry["done"] = json!(true),
            }
        }
        let _ = write_note(&folder.join("turn.json"), index.to_string().as_bytes());
    }

    fn summary(&self, chat: u64, number: u32) -> Option<TurnSummary> {
        let index = self.index(chat, number)?;
        let files: Vec<FileSummary> = index["files"].as_array()?.iter().enumerate().filter_map(|(at, entry)| summary_of(at, entry)).collect();
        let label = index["label"].as_str()?.to_owned();
        (!files.is_empty()).then_some(TurnSummary { number, label, files, of_agents: 0 })
    }

    /// What can still be taken back of a chat, newest turn first.
    #[must_use]
    pub fn summaries(&self, chat: u64) -> Vec<TurnSummary> {
        self.turns(chat).into_iter().rev().filter_map(|number| self.summary(chat, number)).collect()
    }

    /// Lets go of everything kept for a chat that was closed or cleared.
    pub fn forget(&self, chat: u64) {
        let folder = self.chat_dir(chat);
        if folder.is_dir() {
            let _ = fs::remove_dir_all(folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Before {
        Before::Held(value.into())
    }

    fn undone(before: &Before, after: Option<&str>, current: Option<&str>, hunk: Option<usize>) -> Result<Option<String>, &'static str> {
        let (after, current) = (after.map(Held::from), current.map(Held::from));
        undo_text(before, after.as_ref(), current.as_ref(), hunk).map(|held| held.and_then(|held| held.text().map(str::to_owned)))
    }

    #[test]
    fn later_edits_elsewhere_are_kept() {
        let (after, current) = ("a\nB\nc\nd\ne\n", "a\nB\nc\nd\nE\n");
        assert_eq!(undone(&text("a\nb\nc\nd\ne\n"), Some(after), Some(current), None), Ok(Some("a\nb\nc\nd\nE\n".to_owned())));
    }

    #[test]
    fn a_line_the_user_changed_again_is_never_written_over() {
        assert!(undone(&text("a\nb\n"), Some("a\nB\n"), Some("a\nmine\n"), None).is_err());
        assert!(undone(&Before::Absent, Some("new\n"), Some("new, mine\n"), None).is_err());
        assert!(undone(&Before::Unknown, Some("x"), Some("x"), None).is_err());
    }

    #[test]
    fn text_that_never_had_the_change_stays_as_it_is() {
        let (before, after) = (text("a\nb\nc\nd\n"), "A\nb\nc\nD\n");
        // Somebody typed beside the first line before the agent changed it, and hasn't saved that yet.
        assert_eq!(undone(&before, Some(after), Some("a\nmine\nc\nD\n"), None), Ok(Some("a\nmine\nc\nd\n".to_owned())));
        // Only half of what the agent put in is gone.
        assert!(undone(&text("a\nc\n"), Some("a\nb\nB\nc\n"), Some("a\nb\nc\n"), None).is_err());
    }

    #[test]
    fn one_hunk_of_two_is_taken_back() {
        let after = "A\nb\nc\nd\nE\n";
        assert_eq!(undone(&text("a\nb\nc\nd\ne\n"), Some(after), Some(after), Some(1)), Ok(Some("A\nb\nc\nd\ne\n".to_owned())));
    }

    #[test]
    fn whole_files_are_made_and_deleted() {
        assert_eq!(undone(&Before::Absent, Some("x\n"), Some("x\n"), None), Ok(None));
        assert_eq!(undone(&text("x\n"), None, None, None), Ok(Some("x\n".to_owned())));
        let (old, new) = (Held::Raw(vec![0, 1]), Held::Raw(vec![0, 2]));
        assert_eq!(undo_text(&Before::Held(old.clone()), Some(&new), Some(&new), None), Ok(Some(old.clone())));
        assert!(undo_text(&Before::Held(old.clone()), Some(&new), Some(&old), None).is_err());
    }

    fn settled(turn: &ActiveTurn, folder: &Path) -> Vec<(String, Before, Option<Held>)> {
        let name = |path: &Path| path.strip_prefix(folder).expect("a file of the project").to_string_lossy().into_owned();
        turn.settle(&HashMap::new()).into_iter().map(|it| (name(&it.path), it.before, it.after)).collect()
    }

    /// A turn in a folder with these files, once Hex has read them.
    fn turn_in(files: &[(&str, &str)]) -> (tempfile::TempDir, ActiveTurn) {
        let folder = tempfile::tempdir().expect("a folder");
        files.iter().for_each(|(name, text)| fs::write(folder.path().join(name), text).expect("written"));
        let turn = ActiveTurn::begin(folder.path(), "tidy up");
        assert!(turn.settle(&HashMap::new()).is_empty());
        (folder, turn)
    }

    #[test]
    fn a_file_that_a_turn_deleted_comes_back_with_its_first_text() {
        let (folder, mut turn) = turn_in(&[("old.txt", "one\n")]);
        for name in ["old.txt", "own.txt"] {
            let path = folder.path().join(name);
            turn.touched(&path, "Write", "", "two\n");
            fs::write(&path, "two\n").expect("written");
            turn.touched(&path, "Delete", "two\n", "");
            fs::remove_file(&path).expect("gone");
        }
        // What the turn made and deleted itself was never there for anybody else.
        assert_eq!(settled(&turn, folder.path()), [("old.txt".to_owned(), text("one\n"), None)]);
    }

    #[test]
    fn a_command_after_a_tool_belongs_to_the_turn_too() {
        let (folder, mut turn) = turn_in(&[("a.txt", "one\ntwo\n"), ("b.txt", "b\n")]);
        let path = folder.path().join("a.txt");
        turn.touched(&path, "Edit", "one", "ONE");
        fs::write(&path, "ONE\nTWO\n").expect("written");
        fs::write(folder.path().join("b.txt"), "B\n").expect("written");
        fs::create_dir(folder.path().join("new")).expect("a folder");
        fs::write(folder.path().join("new/c.txt"), "c\n").expect("written");
        let all = turn.settle(&HashMap::new());
        assert_eq!(all.iter().map(|it| it.before.clone()).collect::<Vec<_>>(), [text("one\ntwo\n"), text("b\n"), Before::Absent]);
        assert_eq!(all.iter().map(|it| it.folders).collect::<Vec<_>>(), [0, 0, 1], "the folder of the project is older");
    }

    #[test]
    fn what_the_person_saved_meanwhile_stays_theirs() {
        let (folder, mut turn) = turn_in(&[("a.txt", "one\ntwo\nthree\nfour\nfive\n"), ("b.txt", "b\n"), ("c.txt", "c\n")]);
        let path = |name: &str| folder.path().join(name);
        let saves = |turn: &mut ActiveTurn, name: &str, text: &str| {
            fs::write(path(name), text).expect("written");
            turn.saved(&path(name), None, Some(text.into()));
        };
        // The agent, the person and the agent again in one file, and each of them alone in another.
        turn.changes(&path("a.txt"), Some("one\ntwo\nthree\nfour\nfive\n"), Some("ONE\ntwo\nthree\nfour\nfive\n"), false);
        saves(&mut turn, "a.txt", "ONE\ntwo\nmine\nfour\nfive\n");
        turn.changes(&path("a.txt"), Some("ONE\ntwo\nmine\nfour\nfive\n"), Some("ONE\ntwo\nmine\nfour\nFIVE\n"), false);
        fs::write(path("a.txt"), "ONE\ntwo\nmine\nfour\nFIVE\n").expect("written");
        saves(&mut turn, "b.txt", "mine\n");
        saves(&mut turn, "c.txt", "mine\n");
        fs::write(path("c.txt"), "of a command\n").expect("written");
        let all = settled(&turn, folder.path());
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(all[0].1, text("one\ntwo\nmine\nfour\nfive\n"));
        assert_eq!((all[1].0.as_str(), &all[1].1), ("c.txt", &text("mine\n")));
    }

    #[test]
    fn what_a_command_changed_before_somebody_else_wrote_is_not_lost() {
        let (folder, mut turn) = turn_in(&[("a.txt", "one\ntwo\nthree\n"), ("b.txt", "one\ntwo\nthree\n"), ("c.txt", "one\ntwo\n")]);
        let path = |name: &str| folder.path().join(name);
        turn.is_beside(7);
        // A command of the turn, and after that the person in the first file and another agent in the second.
        for name in ["a.txt", "b.txt"] {
            fs::write(path(name), "ONE\ntwo\nthree\n").expect("written");
            fs::write(path(name), "ONE\ntwo\nTHREE\n").expect("written");
        }
        turn.saved(&path("a.txt"), Some("ONE\ntwo\nthree\n"), Some("ONE\ntwo\nTHREE\n".into()));
        turn.changed_by_another(&path("b.txt"), text("ONE\ntwo\nthree\n"), Some("ONE\ntwo\nTHREE\n".into()));
        // The same is told once more when the turn of the other one is over.
        turn.changed_by_another(&path("b.txt"), text("one\ntwo\nthree\n"), Some("one\ntwo\nTHREE\n".into()));
        // Both in one line. Then the change of the other agent is only in doubt, and what the person wrote is theirs.
        fs::write(path("c.txt"), "ours, theirs\ntwo\n").expect("written");
        let mut in_doubt = turn.clone();
        in_doubt.changed_by_another(&path("c.txt"), text("ours\ntwo\n"), Some("ours, theirs\ntwo\n".into()));
        turn.saved(&path("c.txt"), Some("ours\ntwo\n"), Some("ours, theirs\ntwo\n".into()));
        let befores = |turn: &ActiveTurn| settled(turn, folder.path()).into_iter().map(|(name, before, _)| (name, before)).collect::<Vec<_>>();
        let both = ["a.txt", "b.txt"].map(|name| (name.to_owned(), text("one\ntwo\nTHREE\n")));
        assert_eq!(befores(&turn), both);
        assert_eq!(befores(&in_doubt), [&both[..], &[("c.txt".to_owned(), text("one\ntwo\n"))]].concat());
        assert!(in_doubt.settle(&HashMap::new()).iter().all(|it| it.others == [7]));
    }

    #[test]
    fn what_the_program_of_another_agent_told_is_not_of_this_turn() {
        let (folder, mut turn) = turn_in(&[("a.txt", "one\ntwo\nthree\n"), ("gone.txt", "x\n")]);
        let path = |name: &str| folder.path().join(name);
        let mut other = ActiveTurn::begin(folder.path(), "the other");
        turn.is_beside(7);
        turn.touched(&path("a.txt"), "Edit", "one", "ONE");
        other.touched(&path("a.txt"), "Edit", "three", "THREE");
        fs::write(path("a.txt"), "ONE\ntwo\nTHREE\n").expect("written");
        other.touched(&path("new.txt"), "Write", "", "n\n");
        fs::write(path("new.txt"), "n\n").expect("written");
        other.touched(&path("gone.txt"), "Delete", "x\n", "");
        fs::remove_file(path("gone.txt")).expect("gone");
        turn.hears_of(&other);
        let all = turn.settle(&HashMap::new());
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!((&all[0].before, all[0].others.len()), (&text("one\ntwo\nTHREE\n"), 0));
    }

    #[test]
    fn a_change_in_text_that_is_not_saved_is_kept_with_that_text() {
        let (folder, mut turn) = turn_in(&[("a.txt", "one\ntwo\nthree\n")]);
        let path = folder.path().join("a.txt");
        turn.changes(&path, Some("one\ntwo\nmine\n"), Some("ONE\ntwo\nmine\n"), true);
        let open = HashMap::from([(ActiveTurn::key_of(&path), Open { saved: None, unsaved: Some("ONE\ntwo\nmine too\n".to_owned()) })]);
        let all = turn.settle(&open);
        assert!(all.len() == 1 && all[0].unsaved);
        assert_eq!((&all[0].before, &all[0].after), (&text("one\ntwo\nmine too\n"), &Some("ONE\ntwo\nmine too\n".into())));
    }

    #[test]
    fn a_turn_is_kept_while_it_runs_and_read_again() {
        let folder = tempfile::tempdir().expect("a folder");
        let store = UndoStore::new(folder.path());
        let file = |name: &str, before: Before, after: Option<Held>| Stored { path: folder.path().join(name), before, after, unsaved: false, folders: 0, crlf: Some(true), others: Vec::new() };
        let first = [file("a.txt", text("a\nb\nc\n"), Some("A\nb\nc\n".into()))];
        store.keep(7, store.next(7), "tidy up", &first).expect("kept");
        let large = Held::Large(Stamp { len: 5, at: 6 });
        let all = [
            file("a.txt", text("a\nb\nc\n"), Some("A\nb\nC\n".into())),
            file("b.bin", Before::Held(Held::Raw(vec![0, 200])), None),
            file("c.bin", Before::Absent, Some(large)),
            file("d.txt", Before::Unknown, Some("d".into())),
        ];
        store.keep(7, 1, "tidy up", &all).expect("kept again");
        assert_eq!((0..all.len()).map(|at| store.load(7, 1, at).expect("a file")).collect::<Vec<_>>(), all);
        assert_eq!((store.next(7), fs::read_dir(store.turn_dir(7, 1)).expect("a folder").count()), (2, 5), "nothing of the first time is left");
        let listed = &store.summaries(7)[0].files;
        assert_eq!(listed.iter().map(|it| (it.created, it.deleted, it.undoable, it.hunks.len())).collect::<Vec<_>>(), [(false, false, true, 2), (false, true, true, 0), (true, false, true, 0), (false, false, false, 0)]);
        store.taken_back(7, 1, vec![(0, Some("a\nb\nC\n".into())), (1, None)]);
        let listed = &store.summaries(7)[0].files;
        assert_eq!((listed.len(), listed[0].hunks.len(), listed[1].at), (3, 1, 2));
        store.keep(7, 1, "tidy up", &[]).expect("nothing to keep");
        assert!(store.summaries(7).is_empty());
    }
}
