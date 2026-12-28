//! What the window that publishes a project says, and the run behind it. The window is a form of Horizon UI, so it can go from one
//! window of Hex to the other while the run goes on here.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use horizon_ui::look::Family;
use horizon_ui::publish::{
    Package, PackagePart, PublishButton, PublishCheck, PublishChoice, PublishForm, PublishPlace, PublishRun, PublishStep, StepState,
};
use horizon_ui::theme::Tone;

use super::program::TESTS;
use super::{Event, Manifest, Options, Readiness, Report, STAGES, Stage, Target, Tier, Wake};
use crate::testing::format_duration;
use crate::words::counted;

const SCRIPTS: &str = "scripts";
const LIGHT: &str = "light";
const TESTS_FIRST: &str = "tests";
/// What the buttons of the window ask for.
pub(crate) const SHOW: &str = "show";
pub(crate) const PLAY: &str = "play";
pub(crate) const RUN: &str = "run";
pub(crate) const HOW: &str = "how";
pub(crate) const INSTALL: &str = "install";
const BROKEN: &str = "broken";
const SLOW: &str = "slow";

/// How large the player is that goes along, for the sizes in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Player {
    bytes: u64,
    /// The compiler of shaders beside it, which only a 3D game takes along.
    compiler: u64,
}

impl Player {
    /// Where the package can go, each with its player. A program is its own player, and HIDL makes it for the system it is on.
    fn all(options: &Options) -> Vec<(Target, Option<Self>)> {
        if options.program.is_some() {
            let size = options.hidl.as_ref().and_then(|hidl| std::fs::metadata(hidl).ok()).map(|facts| facts.len());
            return vec![(Target::host(), size.map(|bytes| Self { bytes, compiler: 0 }))];
        }
        Target::places().into_iter().map(|target| (target, Self::of(target))).collect()
    }

    fn of(target: Target) -> Option<Self> {
        if target == Target::PackOnly {
            return Some(Self::default());
        }
        let path = super::locate_player(target).ok()?;
        let size = |path: &Path| std::fs::metadata(path).map_or(0, |facts| facts.len());
        let folder = path.parent()?;
        if target == Target::Web {
            // The page is a few files, and all of them go along.
            let files = std::fs::read_dir(folder).ok()?.flatten();
            return Some(Self { bytes: files.map(|file| size(&file.path())).sum(), compiler: 0 });
        }
        Some(Self { bytes: size(&path), compiler: if target.windows() { size(&folder.join(super::package::COMPILER[0])) } else { 0 } })
    }
}

/// A size as people say it, with a digit after the point only where it matters.
fn short(count: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = count as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit > 0 && value < 9.95 { format!("{value:.1} {}", UNITS[unit]) } else { format!("{value:.0} {}", UNITS[unit]) }
}

/// The file and the place, counted from 0, that a line such as `scripts/go.hor:3:9: message` begins with.
fn place_in(line: &str) -> Option<(&str, usize, usize)> {
    let (file, rest) = line.split_at(line.find(".hor:")? + 4);
    let mut numbers = rest[1..].splitn(3, ':');
    let mut number = || numbers.next()?.trim().parse::<usize>().ok()?.checked_sub(1);
    Some((file, number()?, number()?))
}

pub(crate) struct Publishing {
    options: Options,
    /// As it is written in the window. It may lie in the project.
    folder: String,
    players: Vec<(Target, Option<Player>)>,
    /// How the scripts run in what is made, in a few words, as far as the project says it.
    how: String,
    contents: Option<Result<Manifest, String>>,
    readiness: Option<Readiness>,
    look: Option<Receiver<Event>>,
    stages: [Option<Stage>; STAGES.len()],
    work: Option<Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    result: Option<Result<Report, String>>,
    was_stopped: bool,
    took: Option<Duration>,
    /// What the tools said since the window was filled last.
    lines: Vec<String>,
    wake: Wake,
}

impl Publishing {
    pub(crate) fn new(options: Options, wake: Wake) -> Self {
        let mut one = Self::resting(options, wake);
        one.look_again();
        one
    }

    fn resting(options: Options, wake: Wake) -> Self {
        Self {
            folder: options.output.display().to_string(),
            options,
            players: Vec::new(),
            how: String::new(),
            contents: None,
            readiness: None,
            look: None,
            stages: Default::default(),
            work: None,
            cancel: Arc::default(),
            result: None,
            was_stopped: false,
            took: None,
            lines: Vec::new(),
            wake,
        }
    }

    /// The window comes up again, perhaps for another project. A run that still goes on keeps all it has.
    pub(crate) fn begin(&mut self, new: Options) {
        if self.is_running() {
            return;
        }
        let source = |options: &Options| options.program.as_ref().map(|program| program.source.clone());
        let old = std::mem::replace(&mut self.options, new);
        let new = &mut self.options;
        if (&old.root, source(&old)) == (&new.root, source(new)) {
            // Its name, its version or what it begins with may be another one by now.
            (new.target, new.tier, new.light, new.output) = (old.target, old.tier, old.light, old.output);
            if let (Some(new), Some(old)) = (&mut new.program, old.program) {
                new.tests = old.tests;
            }
        } else {
            if new.program.is_none() && old.program.is_none() {
                (new.target, new.tier, new.light) = (old.target, old.tier, old.light);
            }
            self.folder = new.output.display().to_string();
            self.took = None;
        }
        self.result = None;
        self.was_stopped = false;
        self.look_again();
    }

    /// Goes through the files and the scripts of the project on a thread.
    fn look_again(&mut self) {
        self.players = Player::all(&self.options);
        let (send, look) = channel();
        let (options, wake) = (self.options.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let say = |event| {
                let _ = send.send(event);
                wake.iter().for_each(|wake| wake());
            };
            say(Event::Preview(super::preview(&options)));
            if let Some(readiness) = super::analyse(&options) {
                say(Event::Readiness(Box::new(readiness)));
            }
        });
        (self.contents, self.readiness, self.look) = (None, None, Some(look));
    }

    pub(crate) const fn is_running(&self) -> bool {
        self.work.is_some()
    }

    pub(crate) fn root(&self) -> &Path {
        &self.options.root
    }

    pub(crate) fn name(&self) -> &str {
        &self.options.name
    }

    pub(crate) const fn result(&self) -> Option<&Result<Report, String>> {
        self.result.as_ref()
    }

    pub(crate) fn set_place(&mut self, id: &str) {
        if let Some(target) = Target::places().into_iter().find(|target| target.id() == id) {
            self.options.target = target;
            // What was made was for another place.
            self.result = None;
            self.was_stopped = false;
        }
    }

    /// How the scripts run in what is made. Empty if nothing says it.
    pub(crate) fn set_how(&mut self, how: String) {
        self.how = how;
    }

    /// Where the code is that runs while this is published: the tests of a program, and what builds its plugins.
    pub(crate) fn runs_code_of(&self) -> Option<PathBuf> {
        self.options.program.as_ref().map(|program| program.source.clone())
    }

    pub(crate) fn set_folder(&mut self, folder: &str) {
        folder.clone_into(&mut self.folder);
    }

    /// The folder that the package goes into, whole.
    pub(crate) fn whole_folder(&self) -> PathBuf {
        self.options.root.join(self.folder.trim())
    }

    pub(crate) fn set_choice(&mut self, id: &str, at: usize) {
        match id {
            SCRIPTS => self.options.tier = if at == 0 { Tier::Bytecode } else { Tier::AotImage },
            LIGHT => self.options.light = at == 0,
            TESTS_FIRST => {
                if let Some(program) = &mut self.options.program {
                    program.tests = at == 0;
                }
            }
            _ => {}
        }
    }

    pub(crate) fn start(&mut self) {
        if self.is_running() || self.folder.trim().is_empty() {
            return;
        }
        let mut options = Options { output: self.whole_folder(), ..self.options.clone() };
        if !options.target.takes_machine_code() {
            options.tier = Tier::Bytecode;
        }
        self.cancel = Arc::default();
        options.cancel = Some(Arc::clone(&self.cancel));
        self.stages = Default::default();
        self.lines.clear();
        (self.result, self.was_stopped) = (None, false);
        let (send, work) = channel();
        super::spawn(options, send, self.wake.clone());
        self.work = Some(work);
    }

    pub(crate) fn stop(&mut self) {
        if self.is_running() && !self.cancel.swap(true, Ordering::Relaxed) {
            self.lines.push("Stops after the current step".to_owned());
        }
    }

    /// For a test that waits, and wants to say how far it got: where the game goes, each step and the result.
    #[cfg(test)]
    pub(crate) fn how_far(&self) -> String {
        format!("{}, steps {:?}, result {:?}", self.options.target.id(), self.stages, self.result.as_ref().map(|result| result.as_ref().map(|_| "done")))
    }

    /// What was made, a folder or a file.
    pub(crate) fn product(&self) -> Option<&Path> {
        Some(&self.result.as_ref()?.as_ref().ok()?.output)
    }

    /// Where the page can be opened that was made for the browser.
    pub(crate) fn serve(&self) -> Result<String, String> {
        super::serve::serve(self.product().ok_or("Nothing published yet")?)
    }

    /// The place in a script that the button of a check leads to.
    pub(crate) fn place_of(&self, id: &str) -> Option<(PathBuf, usize, usize)> {
        let readiness = self.readiness.as_ref()?;
        let line = match id {
            BROKEN => readiness.failure.as_deref(),
            SLOW => Self::slowest(readiness),
            _ => None,
        };
        let (file, line, column) = place_in(line?)?;
        Some((self.options.root.join(file), line, column))
    }

    fn slowest(readiness: &Readiness) -> Option<&str> {
        readiness.sites.iter().chain(&readiness.fallbacks).next().map(String::as_str)
    }

    /// Takes what the threads have sent. `true` if there was something.
    pub(crate) fn poll(&mut self) -> bool {
        let mut has_news = false;
        while let Some(look) = &self.look {
            match look.try_recv() {
                Ok(Event::Preview(contents)) => self.contents = Some(contents),
                // What a run has found is newer.
                Ok(Event::Readiness(readiness)) if self.work.is_none() && self.readiness.is_none() => self.readiness = Some(*readiness),
                Ok(_) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.look = None,
            }
            has_news = true;
        }
        while let Some(work) = &self.work {
            match work.try_recv() {
                Ok(Event::Stage(at, stage)) => {
                    if let Some(slot) = self.stages.get_mut(at) {
                        *slot = Some(stage);
                    }
                }
                Ok(Event::Readiness(readiness)) => self.readiness = Some(*readiness),
                Ok(Event::Log(line)) => self.lines.push(line),
                Ok(Event::Done(result)) => self.end(result),
                Ok(Event::Preview(_)) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.end(Err("Internal error while publishing".to_owned())),
            }
            has_news = true;
        }
        has_news
    }

    fn end(&mut self, result: Result<Report, String>) {
        self.work = None;
        self.was_stopped = result.is_err() && self.cancel.load(Ordering::Relaxed);
        if let Ok(report) = &result {
            self.took = Some(Duration::from_millis(report.millis));
        }
        self.result = Some(result).filter(|_| !self.was_stopped);
    }

    /// Writes all that the window shows.
    pub(crate) fn fill(&mut self, form: &mut PublishForm) {
        form.set_project(self.name(), self.about());
        form.set_places(self.places());
        form.choose_place(self.options.target.id());
        form.set_folder(&self.folder);
        form.set_choices(self.choices());
        form.set_package(self.package());
        form.set_checks(self.checks());
        form.set_steps(self.steps());
        form.set_hint(self.hint());
        // The lines belong to the run, and one that begins has none.
        form.set_run(self.run());
        self.lines.drain(..).for_each(|line| form.say(line));
    }

    fn manifest(&self) -> Option<&Manifest> {
        self.contents.as_ref()?.as_ref().ok()
    }

    fn about(&self) -> String {
        let version = &self.options.version;
        if let Some(program) = &self.options.program {
            let is_script = program.folder() != program.source;
            return match &program.entry {
                Some(entry) => format!("{version}, entry point {entry}"),
                None if is_script => program.source.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                None => version.clone(),
            };
        }
        match self.manifest().and_then(|contents| Path::new(&contents.entry_scene).file_name()) {
            Some(scene) => format!("{version}, entry scene {}", scene.to_string_lossy()),
            None => version.clone(),
        }
    }

    fn player(&self, target: Target) -> Option<Player> {
        self.players.iter().find(|(place, _)| *place == target)?.1
    }

    /// How large the player and what goes along with it are. Hex packs the files afterwards, so it is about this much.
    fn player_bytes(&self, target: Target) -> Option<u64> {
        let player = self.player(target)?;
        Some(player.bytes + if self.manifest().is_some_and(|contents| contents.is_3d) { player.compiler } else { 0 })
    }

    fn places(&self) -> Vec<PublishPlace> {
        let contents = self.manifest().map(Manifest::bytes);
        let place = |target: Target| {
            let player = self.player_bytes(target);
            let end = match (player, contents) {
                (None, _) if self.options.program.is_some() => NO_MODULE.to_owned(),
                (None, _) => missing_in_short(target).to_owned(),
                (Some(player), Some(contents)) => format!("\u{2248} {}", short(player + contents)),
                (Some(_), None) => String::new(),
            };
            PublishPlace {
                id: target.id().to_owned(),
                name: target.label().to_owned(),
                says: match &self.options.program {
                    Some(_) => {
                        let name = self.options.product();
                        format!("{}, single executable, no dependencies", name.file_name().unwrap_or_default().to_string_lossy())
                    }
                    None => target.detail(&self.options.file_name()),
                },
                end,
                refuses: player.is_none(),
                button: format!("Publish {}", target.purpose()),
            }
        };
        self.players.iter().map(|(target, _)| place(*target)).collect()
    }

    fn choices(&self) -> Vec<PublishChoice> {
        let choice = |id: &str, name: &str, names: [&str; 2], chosen: usize, says: [&str; 2]| PublishChoice {
            id: id.to_owned(),
            name: name.to_owned(),
            names: names.map(str::to_owned).to_vec(),
            chosen,
            says: says[chosen].to_owned(),
        };
        if let Some(program) = &self.options.program {
            let says = ["Runs all tests first. A failed test cancels the build.", "Builds without running tests"];
            return vec![choice(TESTS_FIRST, "Tests", ["Run", "Skip"], usize::from(!program.tests), says)];
        }
        let Some(contents) = self.manifest() else { return Vec::new() };
        let mut choices = Vec::new();
        if contents.scripts > 0 && self.options.target.takes_machine_code() {
            let chosen = usize::from(self.options.tier == Tier::AotImage);
            let says = ["Platform-independent", "Faster, one build per platform"];
            choices.push(choice(SCRIPTS, "Scripts", ["Bytecode", "Bytecode + Native"], chosen, says));
        }
        if contents.lit > 0 {
            let says = ["Adds a few minutes to the build. Final lighting from the first frame.", "Faster build. Lighting converges during the first launch."];
            choices.push(choice(LIGHT, "Lighting", ["Bake", "Compute at Runtime"], usize::from(!self.options.light), says));
        }
        choices
    }

    fn package(&self) -> Package {
        let contents = match &self.contents {
            None => return Package::Reads,
            Some(Err(_)) => return Package::Is { says: String::new(), parts: Vec::new() },
            Some(Ok(contents)) => contents,
        };
        let part = |name: &str, bytes: u64, family: Family| PackagePart { name: name.to_owned(), bytes, says: short(bytes), family };
        let player = self.player_bytes(self.options.target).unwrap_or_default();
        if self.options.program.is_some() {
            // Its scripts are machine code in there and add next to nothing.
            let parts = if player > 0 { vec![part("Runtime", player, Family::Weather)] } else { Vec::new() };
            return Package::Is { says: format!("\u{2248} {}, 1 file", short(player)), parts };
        }
        let mut parts: Vec<_> = contents.weights.iter().map(|(family, bytes)| part(name_of(*family), *bytes, *family)).collect();
        parts.sort_by_key(|part| std::cmp::Reverse(part.bytes));
        if player > 0 {
            parts.insert(0, part("Player", player, Family::Weather));
        }
        let mut says = format!("\u{2248} {}, {}", short(player + contents.bytes()), counted(contents.files(), "file"));
        if contents.stripped > 0 {
            says.push_str(&format!(", {} excluded", contents.stripped));
        }
        Package::Is { says, parts }
    }

    fn checks(&self) -> Vec<PublishCheck> {
        let check = |id: &str, tone: Tone, says: String, button: &str| PublishCheck { id: id.to_owned(), tone, says, button: button.to_owned() };
        let mut checks = Vec::new();
        let target = self.options.target;
        let is_program = self.options.program.is_some();
        if is_program && self.player(target).is_none() {
            let says = "Building the program requires the module HIDL, which isn't installed.";
            checks.push(check(INSTALL, Tone::Danger, says.to_owned(), "Install HIDL"));
        } else if self.player(target).is_none() {
            checks.push(check("player", Tone::Danger, missing(target), ""));
        }
        let contents = match &self.contents {
            None => return checks,
            Some(Err(why)) => {
                checks.push(check("contents", Tone::Danger, why.clone(), ""));
                return checks;
            }
            Some(Ok(contents)) => contents,
        };
        if let Some((model, file)) = contents.missing.first() {
            let more = match contents.missing.len() - 1 {
                0 => String::new(),
                more => format!(" {} more missing.", counted(more, "file")),
            };
            checks.push(check("missing", Tone::Danger, format!("{model} references {file}, which doesn't exist.{more}"), ""));
        }
        checks.extend(self.check_of_scripts(contents, &check));
        if !self.how.is_empty() {
            checks.push(check(HOW, Tone::Neutral, self.how.clone(), "Change..."));
        }
        if is_program {
            if contents.stripped > 0 {
                let some = some_of(&contents.stripped_paths, contents.stripped);
                let says = format!("{} referenced by scripts not in the executable: {some}. Ship them next to it.", counted(contents.stripped, "file"));
                checks.push(check("stripped", Tone::Warning, says, ""));
            }
            let others: Vec<_> = [Target::Windows, Target::MacApp, Target::Linux].into_iter().filter(|other| *other != target).map(Target::label).collect();
            checks.push(check("others", Tone::Neutral, format!("Builds for {} require Hex on that platform", others.join(" and ")), ""));
        } else if contents.stripped > 0 {
            let says = format!("{} excluded ({})", counted(contents.stripped, "unused file"), short(contents.stripped_bytes));
            checks.push(check("stripped", Tone::Neutral, says, ""));
        }
        checks
    }

    fn check_of_scripts(&self, contents: &Manifest, check: &dyn Fn(&str, Tone, String, &str) -> PublishCheck) -> Vec<PublishCheck> {
        if contents.scripts == 0 {
            return Vec::new();
        }
        let Some(readiness) = &self.readiness else {
            let says = if self.look.is_some() { "Checking scripts..." } else { "Scripts not checked: the module HIDL isn't installed" };
            return vec![check(SCRIPTS, Tone::Neutral, says.to_owned(), "")];
        };
        let button = |line: Option<&str>| if line.and_then(place_in).is_some() { "Go to Line" } else { "" };
        if let Some(failure) = &readiness.failure {
            let says = format!("Script errors block the build. First error: {failure}");
            return vec![check(BROKEN, Tone::Danger, says, button(Some(failure)))];
        }
        let says = match readiness.warnings {
            0 => "No script errors".to_owned(),
            count => format!("No script errors, {}", counted(count, "warning")),
        };
        let mut checks = vec![check(SCRIPTS, Tone::Success, says, "")];
        if let Some(slowest) = Self::slowest(readiness) {
            let says = format!("{} in scripts. First: {slowest}", counted(readiness.performance, "performance warning"));
            checks.push(check(SLOW, Tone::Warning, says, button(Some(slowest))));
        }
        checks
    }

    fn steps(&self) -> Vec<PublishStep> {
        let nothing = |at: usize| match &self.options.program {
            Some(program) if at == TESTS && !program.tests => "skipped",
            Some(_) if at == TESTS => "no tests",
            _ => "nothing to do",
        };
        let step = |(at, (name, stage)): (usize, (&&str, &Option<Stage>))| {
            let (state, end) = match stage {
                None => (StepState::Waits, String::new()),
                Some(Stage::Running) => (StepState::Runs, String::new()),
                Some(Stage::Passed(millis)) => (StepState::Done, format_duration(Duration::from_millis(*millis))),
                Some(Stage::Skipped) => (StepState::Skipped, nothing(at).to_owned()),
                Some(Stage::Failed) => (StepState::Failed, String::new()),
            };
            PublishStep { name: (*name).to_owned(), state, end }
        };
        self.options.steps().iter().zip(&self.stages).enumerate().map(step).collect()
    }

    fn hint(&self) -> String {
        match self.took {
            _ if self.was_stopped => "Canceled, nothing published".to_owned(),
            Some(took) if self.result.is_none() => format!("Last run: {}", format_duration(took)),
            _ => String::new(),
        }
    }

    fn run(&self) -> PublishRun {
        match &self.result {
            _ if self.is_running() => PublishRun::Runs,
            None => PublishRun::Ready,
            Some(Err(why)) => PublishRun::Failed { title: "Publish failed".to_owned(), says: why.clone() },
            Some(Ok(report)) => {
                let button = |id: &str, name: &str| PublishButton { id: id.to_owned(), name: name.to_owned() };
                let mut buttons = vec![button(SHOW, if cfg!(windows) { "Show in Explorer" } else if cfg!(target_os = "macos") { "Show in Finder" } else { "Open Folder" })];
                if self.options.program.is_some() {
                    buttons.push(button(RUN, "Run"));
                } else if self.options.target == Target::Web {
                    buttons.push(button(PLAY, "Play in Browser"));
                }
                let took = format_duration(Duration::from_millis(report.millis));
                PublishRun::Done { title: format!("Published ({}, {took})", short(report.bytes)), says: report.output.display().to_string(), buttons }
            }
        }
    }
}

/// The first of these files. `count` is how many there are.
fn some_of(paths: &[String], count: usize) -> String {
    let some: Vec<_> = paths.iter().take(3).map(String::as_str).collect();
    if count > some.len() { format!("{} and {} more", some.join(", "), count - some.len()) } else { some.join(", ") }
}

const fn name_of(family: Family) -> &'static str {
    match family {
        Family::Script | Family::Scene => "Scripts and scenes",
        Family::Model => "Models",
        Family::Motion => "Animations",
        Family::Material => "Textures and materials",
        Family::Sound => "Sounds",
        Family::Weather | Family::Other => "Other files",
    }
}

const NO_MODULE: &str = "Module not installed";

/// Why it can't be made here, at the end of its row.
const fn missing_in_short(target: Target) -> &'static str {
    match target {
        Target::Web => NO_MODULE,
        Target::MacApp if !cfg!(target_os = "macos") => "Requires macOS",
        Target::Linux if !cfg!(target_os = "linux") => "Requires Linux",
        Target::Windows if !cfg!(windows) => "Requires Windows",
        _ => "Player missing",
    }
}

/// The same with what can be done about it.
fn missing(target: Target) -> String {
    if target == Target::Web {
        return "Requires the module Publish for the Browser. Install it in Help > Modules and Updates.".to_owned();
    }
    if target == Target::host() {
        let place = std::env::current_exe().ok().and_then(|exe| super::player_candidates(&exe, target).into_iter().next());
        let place = place.map_or_else(String::new, |place| format!(" at {}", place.display()));
        return format!("Player not found{place}. Reinstall Hex to restore it.");
    }
    let place = target.label();
    format!("Publishing {} requires Hex on {place}. Hex includes only the player for its own platform.", target.purpose())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::publish::program::Program;

    fn contents() -> Manifest {
        Manifest {
            entry_scene: "scenes/Main.scene.hor".to_owned(),
            scenes: 2,
            scripts: 3,
            lit: 1,
            assets: 4,
            asset_bytes: 28 << 20,
            weights: vec![(Family::Scene, 1 << 20), (Family::Sound, 8 << 20), (Family::Material, 20 << 20)],
            stripped: 5,
            stripped_bytes: 3 << 20,
            stripped_paths: ["a.png", "b.png", "c.wav", "d.glb", "e.glb"].map(str::to_owned).to_vec(),
            ..Manifest::default()
        }
    }

    fn publishing() -> Publishing {
        let mut options = Options::for_project(Path::new("harbour"));
        options.target = Target::host();
        let mut one = Publishing::resting(options, None);
        let player = Player { bytes: 60 << 20, compiler: 20 << 20 };
        one.players = Target::places().into_iter().map(|target| (target, (target != Target::Web).then_some(player))).collect();
        one.contents = Some(Ok(contents()));
        one
    }

    fn report(millis: u64) -> Report {
        Report { output: PathBuf::from("dist/harbour-windows"), bytes: 90 << 20, millis }
    }

    #[test]
    fn a_place_without_a_player_says_what_can_be_done_about_it() {
        for target in [Target::Windows, Target::Linux, Target::MacApp, Target::Web] {
            let (short, long) = (missing_in_short(target), missing(target));
            assert!(short.len() <= 20, "{short}");
            let way = match target {
                _ if target == Target::host() => "Reinstall Hex",
                Target::Web => "Modules and Updates",
                _ => "requires Hex on",
            };
            assert!(long.contains(way), "{long}");
        }
    }

    #[test]
    fn this_computer_is_the_first_place_and_one_without_a_player_says_so() {
        let one = publishing();
        let places = one.places();
        assert_eq!((places[0].id.as_str(), places.len()), (Target::host().id(), 5));
        assert_eq!(places[0].end, "\u{2248} 89 MB");
        let web = places.iter().find(|place| place.id == "browser").expect("the browser");
        assert_eq!((web.refuses, web.end.as_str(), web.button.as_str()), (true, "Module not installed", "Publish for Browser"));
        let mut one = one;
        one.set_place("browser");
        let checks = one.checks();
        assert!(checks[0].tone == Tone::Danger && checks[0].says.contains("Modules and Updates"), "{checks:?}");
    }

    #[test]
    fn the_package_says_what_makes_it_big() {
        let mut one = publishing();
        let Package::Is { says, parts } = one.package() else { panic!("it was read") };
        assert_eq!(says, "\u{2248} 89 MB, 10 files, 5 excluded");
        let names: Vec<_> = parts.iter().map(|part| (part.name.as_str(), part.says.as_str())).collect();
        assert_eq!(names, [("Player", "60 MB"), ("Textures and materials", "20 MB"), ("Sounds", "8.0 MB"), ("Scripts and scenes", "1.0 MB")]);
        // Only a 3D game takes the compiler of shaders along.
        if let Some(Ok(contents)) = &mut one.contents {
            contents.is_3d = true;
        }
        assert_eq!(one.places()[0].end, "\u{2248} 109 MB");
    }

    #[test]
    fn machine_code_is_only_offered_where_it_runs() {
        let mut one = publishing();
        let ids = |one: &Publishing| one.choices().into_iter().map(|choice| choice.id).collect::<Vec<_>>();
        assert_eq!(ids(&one), [SCRIPTS, LIGHT]);
        one.set_choice(SCRIPTS, 1);
        assert_eq!(one.choices()[0].chosen, 1);
        one.set_place("browser");
        assert_eq!(ids(&one), [LIGHT]);
        one.set_choice(LIGHT, 1);
        assert!(!one.options.light && one.choices()[0].chosen == 1);
    }

    #[test]
    fn a_check_leads_to_its_place_in_the_script() {
        assert_eq!(place_in("scripts/go.hor:3:9: it is slow"), Some(("scripts/go.hor", 2, 8)));
        assert_eq!(place_in("scripts/go.hor::run has no native code"), None);
        assert_eq!(place_in("the module can't be read"), None);
        let mut one = publishing();
        one.readiness = Some(Readiness { performance: 2, sites: vec!["scripts/go.hor:3:9: it is slow".to_owned()], ..Readiness::default() });
        let slow = one.checks().into_iter().find(|check| check.id == SLOW).expect("a word about it");
        assert_eq!((slow.says.as_str(), slow.button.as_str()), ("2 performance warnings in scripts. First: scripts/go.hor:3:9: it is slow", "Go to Line"));
        assert_eq!(one.place_of(SLOW), Some((Path::new("harbour").join("scripts/go.hor"), 2, 8)));
        assert_eq!(one.place_of(BROKEN), None);
        one.readiness = Some(Readiness { errors: 1, failure: Some("hidl check failed".to_owned()), ..Readiness::default() });
        let broken = one.checks().into_iter().find(|check| check.id == BROKEN).expect("a word about it");
        assert!(broken.tone == Tone::Danger && broken.button.is_empty(), "{broken:?}");
    }

    /// The window can be made anew at any time, for another window of Hex, and says the same.
    #[test]
    fn the_window_follows_the_run() {
        let mut one = publishing();
        let mut form = PublishForm::new();
        one.fill(&mut form);
        assert!(form.can_publish() && *form.run() == PublishRun::Ready);
        let (send, work) = channel();
        one.work = Some(work);
        for event in [Event::Stage(0, Stage::Passed(1200)), Event::Stage(1, Stage::Running), Event::Log("Reading".to_owned())] {
            send.send(event).expect("it listens");
        }
        assert!(one.poll());
        one.fill(&mut form);
        assert!(form.is_running() && form.said() == ["Reading"]);
        one.stop();
        one.stop();
        one.fill(&mut form);
        assert_eq!(form.said().len(), 2, "it says once that it stops");
        send.send(Event::Done(Err("Cancelled".to_owned()))).expect("it listens");
        assert!(one.poll());
        one.fill(&mut form);
        assert_eq!((form.run(), one.hint().as_str()), (&PublishRun::Ready, "Canceled, nothing published"));

        one.cancel = Arc::default();
        one.end(Ok(report(18_000)));
        one.fill(&mut form);
        assert!(matches!(form.run(), PublishRun::Done { title, buttons, .. } if title == "Published (90 MB, 18.0 s)" && buttons.len() == 1));
        one.set_place("content");
        assert_eq!(one.hint(), "Last run: 18.0 s");
        one.end(Err("The disk is full".to_owned()));
        one.fill(&mut form);
        assert!(matches!(form.run(), PublishRun::Failed { says, .. } if says == "The disk is full"));
    }

    /// The same window makes a program that isn't a game, with what matters there and nothing of players and scenes.
    #[test]
    fn a_program_has_its_own_steps_and_choices() {
        let program = Program { source: PathBuf::from("harbour"), entry: Some("Harbour.Main.main".to_owned()), tests: true };
        let mut one = Publishing::resting(Options { hidl: None, ..Options::for_program(program) }, None);
        one.players = Player::all(&one.options);
        let contents = Manifest { scripts: 3, stripped: 1, stripped_paths: vec!["data/names.csv".to_owned()], ..Manifest::default() };
        one.contents = Some(Ok(contents));
        let places = one.places();
        assert_eq!((places.len(), places[0].refuses, places[0].end.as_str()), (1, true, "Module not installed"));
        assert_eq!((one.checks()[0].id.as_str(), one.checks()[0].button.as_str()), (INSTALL, "Install HIDL"));

        one.players = vec![(Target::host(), Some(Player { bytes: 31 << 20, compiler: 0 }))];
        assert_eq!((one.places()[0].end.as_str(), one.about().as_str()), ("\u{2248} 31 MB", "0.1.0, entry point Harbour.Main.main"));
        assert!(one.places()[0].says.starts_with("harbour") && one.places()[0].says.contains("no dependencies"));
        assert!(matches!(one.package(), Package::Is { says, .. } if says == "\u{2248} 31 MB, 1 file"));
        one.set_how("Script configuration: Default".to_owned());
        let checks = one.checks();
        let ids: Vec<_> = checks.iter().map(|check| check.id.as_str()).collect();
        assert_eq!(ids, [SCRIPTS, HOW, "stripped", "others"]);
        assert_eq!(checks[2].says, "1 file referenced by scripts not in the executable: data/names.csv. Ship them next to it.");

        assert_eq!(one.steps().iter().map(|step| step.name.as_str()).collect::<Vec<_>>(), super::super::program::STEPS);
        one.stages[TESTS] = Some(Stage::Skipped);
        assert_eq!(one.steps()[TESTS].end, "no tests");
        assert_eq!(one.choices().iter().map(|choice| choice.id.as_str()).collect::<Vec<_>>(), [TESTS_FIRST]);
        one.set_choice(TESTS_FIRST, 1);
        assert_eq!((one.choices()[0].chosen, one.steps()[TESTS].end.as_str()), (1, "skipped"));
        assert_eq!(one.runs_code_of(), Some(PathBuf::from("harbour")));
        assert_eq!(publishing().runs_code_of(), None);

        one.end(Ok(report(3_000)));
        assert!(matches!(one.run(), PublishRun::Done { buttons, .. } if buttons.iter().map(|button| button.id.as_str()).eq([SHOW, RUN])));
        // What was chosen stays for the same program, and a game begins with its own.
        let again = one.options.program.clone().expect("a program");
        one.begin(Options { hidl: None, ..Options::for_program(Program { tests: true, ..again }) });
        assert!(one.options.program.as_ref().is_some_and(|program| !program.tests) && one.result().is_none());
        one.begin(Options { hidl: None, ..Options::for_project(Path::new("harbour")) });
        assert_eq!((one.places().len(), one.steps().len()), (5, STAGES.len()));
    }

    #[test]
    fn sizes_are_short() {
        assert_eq!([0, 999, 1000, 1536, 9 << 20, 96 << 20, 1 << 30].map(short), ["0 B", "999 B", "1.0 KB", "1.5 KB", "9.0 MB", "96 MB", "1.0 GB"]);
    }
}
