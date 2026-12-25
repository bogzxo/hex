//! What the registry does with an extension that runs as a [`Machine`]: it starts it, tells it what happens in Hex, and
//! hands on what it asks for.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use horizon_hidl::Value;

use super::gate::Guarded;
use super::machine::{Answer, Ask, Ended, Event, Machine, SharedScreen, Waits};
use super::manifest::{ExtensionError, ExtensionManifest, ExtensionSource};
use super::own_files::OwnFiles;
use super::prepared::OfProject;
use super::project::{PROJECT_FILE, build, read_manifest};
use super::runtime::same_file;
use super::time_limit::TimeLimit;
use super::trust::Trust;
use super::{ExtensionNotice, Extensions};
use crate::bridge::DiagnosticItem;

/// While somebody types, those who listen for a change hear of it when the keys rest this long, or at the latest after
/// [`LONGEST_TYPING`].
const TYPING_RESTS: Duration = Duration::from_millis(150);
const LONGEST_TYPING: Duration = Duration::from_secs(1);
/// How often one setting may set off another before that counts as a circle.
const MOST_ROUNDS: usize = 8;

/// What the machines share.
#[derive(Default)]
pub(super) struct Running {
    pub(super) screen: SharedScreen,
    limit: TimeLimit,
    /// The folder in which every extension has one of its own, for the files it keeps.
    pub(super) kept_root: Option<PathBuf>,
    asked: Vec<Asked>,
    typed: Option<Typed>,
    starts: u32,
    copied: Vec<String>,
    problems: HashMap<(String, PathBuf), Vec<DiagnosticItem>>,
    are_problems_new: bool,
    /// The settings that extensions changed themselves, by the id of the extension.
    pub(super) new_values: HashSet<(String, String)>,
}

/// Something only the window can do, and which start of which extension wants it.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub extension_id: String,
    pub extension_name: String,
    start: u32,
    pub ask: Ask,
}

/// A change that isn't told yet.
struct Typed {
    path: PathBuf,
    since: Instant,
    last: Instant,
}

impl Typed {
    fn due(&self) -> Instant {
        (self.last + TYPING_RESTS).min(self.since + LONGEST_TYPING)
    }
}

/// A machine, and its number among all that were started.
pub(super) struct Runs {
    machine: Machine,
    start: u32,
    /// The checksum of its files.
    sum: String,
}

impl Runs {
    pub(super) fn machine(&self) -> &Machine {
        &self.machine
    }
}

impl Extensions {
    /// Starts the extension `index`, from what another thread read of it or from its folder. One of the user only runs
    /// if these files are the ones that were trusted.
    pub(super) fn start_machine(
        &mut self,
        index: usize,
        read: Option<Result<OfProject, String>>,
    ) -> Result<(), ExtensionError> {
        self.stop(index);
        self.heed_the_record();
        let entry = &mut self.entries[index];
        let read = read.unwrap_or_else(|| {
            let files = OwnFiles::read(&entry.manifest.folder)?;
            Ok(OfProject { files: Arc::new(files), built: None })
        });
        let unreadable = |message| ExtensionError::Runtime { extension: entry.manifest.id.clone(), message };
        let OfProject { files, built } = read.map_err(unreadable)?;
        if entry.manifest.source == ExtensionSource::User {
            let id = entry.manifest.id.clone();
            if !self.trusted.allows(&files) {
                let was_trusted = self.trusted.knows(files.folder());
                entry.trust = if was_trusted { Trust::Changed } else { Trust::Missing };
                return Err(if was_trusted { ExtensionError::Changed(id) } else { ExtensionError::NotTrusted(id) });
            }
            entry.trust = Trust::Given;
        }
        // Its settings and its name are those of the files that run, not of the ones that Hex saw first.
        entry.manifest = manifest_of(&entry.manifest, &files)?;
        let built = built.unwrap_or_else(|| build(&files));
        if let Some(reason) = &entry.manifest.wrong {
            let path = entry.manifest.manifest_path.clone();
            return Err(ExtensionError::InvalidManifest { path, reason: reason.clone() });
        }
        let id = entry.manifest.id.clone();
        let failed = |message| ExtensionError::Runtime { extension: id.clone(), message };
        let built = match built {
            Ok(built) => built,
            Err(refused) => {
                self.tell_problems(&id, refused.problems);
                return Err(failed(refused.message));
            }
        };
        let values = self.settings_values.get(&id.to_ascii_lowercase()).cloned().unwrap_or_default();
        let kept = self.running.kept_root.as_ref().map(|root| root.join(&id));
        let screen = Rc::clone(&self.running.screen);
        let sum = if entry.manifest.source == ExtensionSource::User { files.sum().to_owned() } else { String::new() };
        let started = Machine::start(built, &entry.manifest, files, &values, kept, screen, &mut self.running.limit);
        let (machine, wrong) = started.map_err(failed)?;
        self.running.starts += 1;
        self.entries[index].runs = Some(Runs { machine, start: self.running.starts, sum });
        self.collect_machine(index, wrong.into_iter().collect());
        Ok(())
    }

    /// Stops what isn't trusted any more because somebody took the trust back in another window of Hex. This is asked
    /// before anything of an extension of the user runs, so a window that rests needn't be woken for it.
    pub(super) fn heed_the_record(&mut self) {
        let (is_new, wrong) = self.trusted.read_again();
        if !is_new {
            return;
        }
        for index in 0..self.entries.len() {
            let entry = &mut self.entries[index];
            if entry.manifest.source != ExtensionSource::User {
                continue;
            }
            let sum = self.trusted.sum_of(&entry.manifest.folder);
            entry.trust = match &entry.runs {
                Some(runs) if sum == Some(runs.sum.as_str()) => Trust::Given,
                // Whether these are the files that somebody trusted is seen when it starts.
                None if sum.is_some() && entry.trust != Trust::Changed => Trust::Given,
                _ if sum.is_some() => Trust::Changed,
                _ => Trust::Missing,
            };
            if entry.runs.is_some() && entry.trust != Trust::Given {
                self.stop(index);
                let id = self.entries[index].manifest.id.clone();
                self.approved_edits.clear_for_extension(&id);
                let why = wrong.as_ref().map_or_else(
                    || "The trust in it was taken back in another window of Hex, so it is stopped.".to_owned(),
                    |why| format!("Hex can't read any more which of your extensions it may run, so it is stopped. {why}"),
                );
                self.note(index, why);
            }
        }
    }

    /// Ends whatever runs of an extension and takes back what it left on the screen.
    pub(super) fn stop(&mut self, index: usize) -> bool {
        let entry = &mut self.entries[index];
        let (runs, runtime) = (entry.runs.take(), entry.runtime.take());
        if let Some(runtime) = &runtime {
            runtime.request_cancel();
        }
        let id = entry.manifest.id.clone();
        self.running.asked.retain(|asked| asked.extension_id != id);
        let before = self.running.problems.len();
        self.running.problems.retain(|(owner, _), _| *owner != id);
        self.running.are_problems_new |= self.running.problems.len() != before;
        let did_run = runs.is_some() || runtime.is_some();
        if did_run {
            self.notices.push(ExtensionNotice::TitleNote { extension_id: id, text: String::new() });
        }
        did_run
    }

    /// Runs something of the machine of `index` and hands on what it asked for. `None` if there is none that may run.
    fn with_machine<R>(
        &mut self,
        index: usize,
        run: impl FnOnce(&mut Machine, &mut TimeLimit) -> (R, Vec<String>),
    ) -> Option<R> {
        let entry = &self.entries[index];
        if !entry.enabled || entry.failed.is_some() || entry.runs.is_none() {
            return None;
        }
        if entry.manifest.source == ExtensionSource::User {
            self.heed_the_record();
        }
        let runs = self.entries[index].runs.as_mut()?;
        let (result, failed) = run(&mut runs.machine, &mut self.running.limit);
        self.collect_machine(index, failed);
        Some(result)
    }

    fn collect_machine(&mut self, index: usize, mut failed: Vec<String>) {
        let manifest = &self.entries[index].manifest;
        let (id, name) = (manifest.id.clone(), manifest.name.clone());
        let mut rounds = 0;
        loop {
            // A mistake in one function is said, and the others go on.
            for text in failed.drain(..) {
                self.notices.push(notice(&id, &name, text, true));
            }
            let Some(runs) = &mut self.entries[index].runs else { return };
            let (start, asks) = (runs.start, runs.machine.take_asks());
            let mut changed = Vec::new();
            for ask in asks {
                match ask {
                    Ask::SetSetting { name, value } => changed.push((name, value)),
                    Ask::TitleNote(text) => {
                        self.notices.push(ExtensionNotice::TitleNote { extension_id: id.clone(), text });
                    }
                    Ask::Say { message, is_wrong } => self.notices.push(notice(&id, &name, message, is_wrong)),
                    Ask::Problems { file, found } => self.set_problems(&id, file, found),
                    Ask::Copy(text) => self.running.copied.push(text),
                    ask => self.running.asked.push(Asked {
                        extension_id: id.clone(),
                        extension_name: name.clone(),
                        start,
                        ask,
                    }),
                }
            }
            if changed.is_empty() {
                return;
            }
            rounds += 1;
            for (setting, value) in changed {
                self.settings_values.entry(id.to_ascii_lowercase()).or_default().insert(setting.clone(), value);
                self.running.new_values.insert((id.clone(), setting.clone()));
                if rounds > MOST_ROUNDS {
                    failed.push(format!("its setting '{setting}' changes again and again when it hears of a change"));
                } else if let Some(runs) = &mut self.entries[index].runs {
                    failed.extend(runs.machine.raise(&mut self.running.limit, Event::Setting, &setting));
                }
            }
            if rounds > MOST_ROUNDS {
                if let Some(runs) = &mut self.entries[index].runs {
                    runs.machine.take_asks();
                }
                for text in failed.drain(..) {
                    self.notices.push(notice(&id, &name, text, true));
                }
                return;
            }
        }
    }

    /// Tells every machine that something happened.
    pub(super) fn raise_in_machines(&mut self, event: Event, what: &str) {
        for index in 0..self.entries.len() {
            self.with_machine(index, |machine, limit| ((), machine.raise(limit, event, what)));
        }
    }

    pub(super) fn machines_listen_to(&self, event: Event) -> bool {
        let mut running = self.entries.iter().filter(|entry| entry.enabled && entry.failed.is_none());
        running.any(|entry| entry.runs.as_ref().is_some_and(|runs| runs.machine.listens_to(event)))
    }

    /// Whether the machine of `index` took the Tab key.
    pub(super) fn tab_in_machine(&mut self, index: usize) -> bool {
        self.with_machine(index, |machine, limit| machine.take_tab(limit)).unwrap_or(false)
    }

    pub(super) fn command_in_machine(&mut self, index: usize, title: &str) -> Result<(), ExtensionError> {
        let ended = self.with_machine(index, |machine, limit| match machine.run_command(limit, title) {
            Some(Ended::Failed(why)) => (true, vec![why]),
            ended => (ended.is_some(), Vec::new()),
        });
        let extension = self.entries[index].manifest.id.clone();
        match ended {
            Some(true) => Ok(()),
            Some(false) => Err(ExtensionError::CommandNotFound { extension, command: title.to_owned() }),
            None => Err(ExtensionError::NotActive(extension)),
        }
    }

    /// Gives the machine of `index` another value for a setting, and tells it.
    pub(super) fn setting_in_machine(&mut self, index: usize, name: &str, value: &Value) {
        self.with_machine(index, |machine, limit| {
            let is_new = machine.set_setting(name, value);
            ((), if is_new { machine.raise(limit, Event::Setting, name) } else { Vec::new() })
        });
    }

    /// Gives a menu or a question its answer.
    pub fn answer(&mut self, asked: &Asked, waits: Waits, answer: Answer) {
        let Some(index) = self.find_index(&asked.extension_id) else { return };
        // It was started again meanwhile, and what waited is gone.
        if self.entries[index].runs.as_ref().is_none_or(|runs| runs.start != asked.start) {
            return;
        }
        self.with_machine(index, |machine, limit| ((), machine.answer(limit, waits, answer).into_iter().collect()));
    }

    /// What only the window can do, in the order in which it was asked for.
    pub fn take_asked(&mut self) -> Vec<Asked> {
        std::mem::take(&mut self.running.asked)
    }

    /// Whether the extension that asked still runs, and wasn't started again since.
    pub fn still_asks(&self, asked: &Asked) -> bool {
        let entry = self.get(&asked.extension_id);
        entry.and_then(|entry| entry.runs.as_ref()).is_some_and(|runs| runs.start == asked.start)
    }

    pub(super) fn take_copied(&mut self) -> Vec<String> {
        std::mem::take(&mut self.running.copied)
    }

    // ---------------------------------------------------------------------
    // Times
    // ---------------------------------------------------------------------

    /// Somebody typed in `path`.
    pub(super) fn note_typing(&mut self, path: &Path) {
        if !self.machines_listen_to(Event::Change) {
            return;
        }
        let now = Instant::now();
        match &mut self.running.typed {
            Some(typed) if typed.path == path => typed.last = now,
            typed => *typed = Some(Typed { path: path.to_owned(), since: now, last: now }),
        }
    }

    /// Tells of what was typed in another file than the one that comes on screen now, while its text is still there.
    pub fn tell_before(&mut self, next: Option<&Path>) {
        let typed = self.running.typed.as_ref();
        if typed.is_some_and(|typed| next.is_none_or(|next| !same_file(next, &typed.path))) {
            self.tell_typed();
        }
    }

    fn tell_typed(&mut self) {
        if let Some(typed) = self.running.typed.take() {
            self.raise_in_machines(Event::Change, &typed.path.to_string_lossy());
        }
    }

    /// When a machine has something to do again. A window that rests has to be woken for it.
    pub fn next_due(&self) -> Option<Instant> {
        let running = self.entries.iter().filter(|entry| entry.enabled && entry.failed.is_none());
        let machines = running.filter_map(|entry| entry.runs.as_ref()?.machine.next_due());
        machines.chain(self.running.typed.as_ref().map(Typed::due)).min()
    }

    pub(super) fn machines_due(&self, now: Instant) -> bool {
        let mut running = self.entries.iter().filter(|entry| entry.enabled && entry.failed.is_none());
        self.running.typed.as_ref().is_some_and(|typed| typed.due() <= now)
            || running.any(|entry| entry.runs.as_ref().is_some_and(|runs| runs.machine.is_due(now)))
    }

    pub(super) fn run_due_machines(&mut self, now: Instant) {
        if self.running.typed.as_ref().is_some_and(|typed| typed.due() <= now) {
            self.tell_typed();
        }
        for index in 0..self.entries.len() {
            if self.entries[index].runs.as_ref().is_some_and(|runs| runs.machine.is_due(now)) {
                self.with_machine(index, |machine, limit| ((), machine.run_due(limit)));
            }
        }
    }

    // ---------------------------------------------------------------------
    // Problems
    // ---------------------------------------------------------------------

    pub(super) fn set_problems(&mut self, id: &str, file: PathBuf, found: Vec<DiagnosticItem>) {
        let key = (id.to_owned(), file);
        let problems = &mut self.running.problems;
        if problems.get(&key).map_or(&[][..], Vec::as_slice) == found.as_slice() {
            return;
        }
        if found.is_empty() {
            problems.remove(&key);
        } else {
            problems.insert(key, found);
        }
        self.running.are_problems_new = true;
    }

    fn tell_problems(&mut self, id: &str, problems: Vec<DiagnosticItem>) {
        let mut files: HashMap<PathBuf, Vec<DiagnosticItem>> = HashMap::new();
        for problem in problems {
            files.entry(problem.path.clone()).or_default().push(problem);
        }
        for (file, found) in files {
            self.set_problems(id, file, found);
        }
    }

    /// What the extensions found in files, and what is wrong in the scripts of one that doesn't compile.
    pub fn problems(&self) -> impl Iterator<Item = &DiagnosticItem> {
        self.running.problems.values().flatten()
    }

    /// Whether they are others than when this was last asked.
    pub fn take_problems_changed(&mut self) -> bool {
        std::mem::take(&mut self.running.are_problems_new)
    }

    /// The settings that extensions changed themselves since this was last asked, with the id of the extension. They
    /// have to be saved.
    pub fn take_new_values(&mut self) -> HashSet<(String, String)> {
        std::mem::take(&mut self.running.new_values)
    }

    /// Where the extensions keep files of their own. Nothing is made there before one asks for its folder.
    pub fn set_kept_root(&mut self, root: Option<PathBuf>) {
        self.running.kept_root = root;
    }

    /// The folders that no extension may change. Those of the extensions themselves are added to them.
    pub fn set_guarded(&mut self, guarded: Guarded) {
        self.running.screen.borrow_mut().guarded = guarded;
        self.guard_extensions();
    }

    pub(super) fn guard_extensions(&mut self) {
        let mut screen = self.running.screen.borrow_mut();
        let folders = &mut screen.guarded.extensions;
        for entry in &self.entries {
            if !folders.contains(&entry.manifest.folder) {
                folders.push(entry.manifest.folder.clone());
            }
        }
    }

    /// One step of indentation in the file on screen.
    pub fn set_editor_indent(&mut self, indent: &str) {
        let mut screen = self.running.screen.borrow_mut();
        if screen.indent != indent {
            indent.clone_into(&mut screen.indent);
        }
    }
}

fn notice(id: &str, name: &str, text: String, is_error: bool) -> ExtensionNotice {
    let (extension_id, extension_name) = (id.to_owned(), name.to_owned());
    if is_error {
        ExtensionNotice::Notify { extension_id, extension_name, text, is_error }
    } else {
        ExtensionNotice::Say { extension_id, extension_name, text }
    }
}

/// What `project.hor` among these files says, for the extension that `known` is about.
pub(super) fn manifest_of(known: &ExtensionManifest, files: &OwnFiles) -> Result<ExtensionManifest, ExtensionError> {
    let wrong = |reason: &str| {
        let path = known.folder.join(PROJECT_FILE);
        ExtensionError::InvalidManifest { path, reason: reason.to_owned() }
    };
    let text = files.text(PROJECT_FILE).ok_or_else(|| wrong("it isn't there or can't be read"))?;
    let read = read_manifest(&known.folder, known.source, text)?;
    read.ok_or_else(|| wrong("it has no 'extension' any more"))
}
