//! What Hex does itself when an agent repairs the game of the person: it reads the crash before the agent begins, and when the
//! agent says that it is done, it looks whether the game is repaired. It has the same tools for that as the agents.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use horizon::bridge::drive::Run;
use horizon_agent::answer::short;
use horizon_agent::{Cancel, Project as _};
use serde_json::json;

use super::desk::Desk;
use super::game::Game;
use super::past::{GOES_ON, HELD, NOT_REPAIRED, NO_FAULT, PASSED};
use crate::app::HexApp;
use crate::testing::hidl::tests_in;

/// A tick that a debugger holds fails a moment after it was let go.
const TO_FAIL: Duration = Duration::from_secs(5);
/// Calls that are told of a script that failed.
const MOST_FRAMES: usize = 8;
/// More new tests than this aren't tried.
const MOST_TESTS: usize = 3;
/// A test that isn't over after so many ticks, two minutes of the game, isn't tried any longer.
const LONGEST_TEST: u32 = 7_200;

/// The files of a game that say what happens in it, with their texts.
pub(in crate::app) type Texts = HashMap<PathBuf, String>;

/// A crash as an agent would read it, and the game as it was then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct Read {
    pub(in crate::app) told: String,
    pub(in crate::app) before: Texts,
}

/// What Hex saw of a repair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum Tried {
    /// The same inputs don't stop the game any more, and this is known of the new tests.
    Holds(Vec<String>),
    Fails(String),
    /// Nobody can say it, and why.
    Unknown(String),
}

/// What a test did with the repair and without it.
fn proof(name: &str, with: &Result<bool, String>, without: &Result<bool, String>) -> String {
    match (with, without) {
        (Ok(true), Ok(false)) => format!("The new test \"{name}\" passes, and without the repair it fails."),
        (Ok(true), Ok(true)) => format!("The new test \"{name}\" passes without the repair too, so it shows nothing."),
        (Ok(false), _) => format!("The new test \"{name}\" doesn't pass."),
        (Err(why), _) | (_, Err(why)) => format!("The new test \"{name}\" couldn't be tried: {}", why.lines().next().unwrap_or_default()),
    }
}

/// The tests that play in a scene and weren't there before, each with its file and its scene.
fn new_tests(before: &Texts, now: &Texts) -> Vec<(PathBuf, String, String)> {
    let names = |path: &Path, text: &str| tests_in(text, path, "").into_iter().filter_map(|test| Some((test.name, test.scene?))).collect::<Vec<_>>();
    let mut new = Vec::new();
    for (path, text) in now {
        let old = before.get(path).map(|text| names(path, text)).unwrap_or_default();
        // A file with other things in it may have a part of the repair. Then nobody can say what the test does without it.
        let has_only_tests = !before.contains_key(path) || path.file_name().is_some_and(|name| name.to_string_lossy().to_lowercase().contains("test"));
        let of_it = names(path, text).into_iter().filter(|(name, _)| has_only_tests && old.iter().all(|(other, _)| other != name));
        new.extend(of_it.map(|(name, scene)| (path.clone(), name, scene)));
    }
    new.sort();
    new.truncate(MOST_TESTS);
    new
}

impl Desk {
    fn texts_of(&self, root: &Path) -> Texts {
        let is_text = |path: &PathBuf| path.extension().is_some_and(|end| end.eq_ignore_ascii_case("hor"));
        horizon_agent::files::below(root).into_iter().filter(is_text).filter_map(|path| Some((path.clone(), self.text(&path).ok()?))).collect()
    }

    fn read_the_crash(&self, root: &Path, cancel: &Cancel) -> Result<Read, String> {
        let before = self.texts_of(root);
        let end = Instant::now() + TO_FAIL;
        loop {
            let answer = self.crash(json!({}), cancel);
            let told = answer.said();
            if answer.failed {
                return Err(told);
            }
            let has_failed = !told.contains(NO_FAULT);
            if has_failed && !told.contains(GOES_ON) {
                return Ok(Read { told, before });
            }
            if has_failed || Instant::now() > end || cancel.is_stopped() {
                return Err("The game goes on, so there is nothing to repair.".to_owned());
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    fn try_the_repair(&self, root: &Path, before: &Texts, cancel: &Cancel) -> Tried {
        let answer = self.crash(json!({ "do": "try_again" }), cancel);
        let said = answer.said();
        // A game that was played for it isn't needed any more.
        super::play::held(&self.slot()).end_game();
        if !answer.failed && said.contains(NOT_REPAIRED) {
            Tried::Fails(said)
        } else if answer.failed && said.starts_with(HELD) {
            // The game would have gone on if the script were another one now.
            Tried::Fails(format!("The game still stands where it failed, so nothing has repaired it yet.{NOT_REPAIRED}{said}"))
        } else if answer.failed || !said.contains(PASSED) {
            Tried::Unknown(said)
        } else {
            Tried::Holds(self.prove(root, before, cancel))
        }
    }

    /// Plays each new test with the repair and without it. One that passes either way would pass with the fault too.
    fn prove(&self, root: &Path, before: &Texts, cancel: &Cancel) -> Vec<String> {
        let now = self.texts_of(root);
        let tests = new_tests(before, &now);
        let tried = tests.into_iter().take_while(|_| !cancel.is_stopped()).map(|(path, name, scene)| {
            let mut old = before.clone();
            old.extend(now.get_key_value(&path).map(|(path, text)| (path.clone(), text.clone())));
            // Two games at once take half the time of two in a row.
            let (with, without) = std::thread::scope(|scope| {
                let without = scope.spawn(|| self.passes(root, &name, &scene, &old, cancel));
                (self.passes(root, &name, &scene, &Texts::new(), cancel), without.join())
            });
            proof(&name, &with, &without.unwrap_or_else(|_| Err("it broke off".to_owned())))
        });
        tried.collect()
    }

    /// Whether a test passes when these texts stand in place of what is there now.
    fn passes(&self, root: &Path, name: &str, scene: &str, instead: &Texts, cancel: &Cancel) -> Result<bool, String> {
        let scene = self.scene_path(Some(scene))?;
        let mut game = Game::start_as(self, root, &scene, name, instead, cancel)?;
        if game.known.test.is_none() && game.known.fault.is_none() {
            game.run(Run { ticks: LONGEST_TEST, ..Run::default() }, None, cancel)?;
        }
        match (&game.known.test, &game.known.fault) {
            (_, Some(_)) => Ok(false),
            (Some(test), None) => Ok(test["result"] == "passed"),
            (None, None) => Err("it isn't over after two minutes".to_owned()),
        }
    }
}

impl HexApp {
    /// What the debugger of the person shows of a script that failed, for as long as it holds their game there.
    pub(super) fn agent_tools_held_fault(&self) -> Option<String> {
        let debug = &self.tools.debug;
        let why = debug.trap_text().filter(|_| debug.is_game() && debug.is_trapped())?;
        let folders = self.agent_tools.host.as_ref()?.folders();
        let mut told = format!("{HELD}: {why}");
        for frame in debug.frames().iter().take(MOST_FRAMES) {
            let file = frame.file.as_deref().map(|file| folders.show(Path::new(file))).unwrap_or_default();
            let _ = write!(told, "\n{file}:{} in {}", frame.line + 1, frame.name);
        }
        for value in debug.scopes().first().map(|scope| debug.cached_variables(scope.reference)).unwrap_or_default() {
            let _ = write!(told, "\n  {} = {}", value.name, short(&value.value, 200));
        }
        told.push_str("\nIt can be played again when they let it go on there, with Continue. A game of your own needs nobody: play with start, then send_input.");
        Some(told)
    }

    /// Does something with the tools for Hex itself, on a thread of its own, and wakes the window when it is done.
    fn agent_tools_do<T: Send + 'static>(&self, work: impl FnOnce(&Desk) -> T + Send + 'static) -> Option<Receiver<T>> {
        self.agent_tools_do_in(None, work)
    }

    /// The same with the game of a chat.
    pub(super) fn agent_tools_do_in<T: Send + 'static>(&self, chat: Option<u64>, work: impl FnOnce(&Desk) -> T + Send + 'static) -> Option<Receiver<T>> {
        let host = self.agent_tools.host.clone()?;
        let (send, done) = channel();
        std::thread::spawn(move || {
            let desk = Desk { host, chat };
            // Nobody listens when it was given up meanwhile.
            let _ = send.send(work(&desk));
            desk.host.wake();
        });
        Some(done)
    }

    /// Reads how the game of the person stopped.
    pub(in crate::app) fn agent_tools_read_crash(&self, root: PathBuf, cancel: Cancel) -> Option<Receiver<Result<Read, String>>> {
        self.agent_tools_do(move |desk| desk.read_the_crash(&root, &cancel))
    }

    /// Plays the same inputs as before that crash, and the new tests with the repair and without it.
    pub(in crate::app) fn agent_tools_try_repair(&self, root: PathBuf, before: Texts, cancel: Cancel) -> Option<Receiver<Tried>> {
        self.agent_tools_do(move |desk| desk.try_the_repair(&root, &before, &cancel))
    }

    /// Only the new tests, when the agent has played the same inputs itself since its last change.
    pub(in crate::app) fn agent_tools_prove_tests(&self, root: PathBuf, before: Texts, cancel: Cancel) -> Option<Receiver<Tried>> {
        self.agent_tools_do(move |desk| Tried::Holds(desk.prove(&root, &before, &cancel)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST: &str = "// It failed\n@scene(scenes.Main)\ntest \"the door opens\" {\n    await 1s;\n}\n";

    #[test]
    fn a_new_test_is_tried_only_where_nothing_of_the_repair_stands_beside_it() {
        let texts = |all: &[(&str, &str)]| all.iter().map(|(path, text)| (PathBuf::from(path), (*text).to_owned())).collect::<Texts>();
        let script = "namespace Yard;\nfunc open(): bool => true;\n";
        let before = texts(&[("scripts/Door.hor", script)]);
        let found = |now: &[(&str, &str)]| new_tests(&before, &texts(now)).into_iter().map(|(path, name, scene)| format!("{} {name} {scene}", path.display())).collect::<Vec<_>>();
        assert_eq!(found(&[("scripts/Door.hor", script), ("scripts/CrashTests.hor", TEST)]), ["scripts/CrashTests.hor the door opens scenes.Main"]);
        assert!(found(&[("scripts/Door.hor", &format!("{script}{TEST}"))]).is_empty(), "the repair may stand there too");
        assert!(found(&[("scripts/CrashTests.hor", &TEST.replace("@scene(scenes.Main)\n", ""))]).is_empty(), "it plays in no scene");
        let had_it = texts(&[("scripts/CrashTests.hor", TEST)]);
        let more = format!("{TEST}\n{}", TEST.replace("the door", "the gate"));
        assert_eq!(new_tests(&had_it, &texts(&[("scripts/CrashTests.hor", &more)])).len(), 1);
    }

    #[test]
    fn a_test_shows_something_only_if_it_fails_without_the_repair() {
        let said = |with, without| proof("it opens", &with, &without);
        assert_eq!(said(Ok(true), Ok(false)), "The new test \"it opens\" passes, and without the repair it fails.");
        assert!(said(Ok(true), Ok(true)).ends_with("so it shows nothing."));
        assert!(said(Ok(false), Ok(false)).ends_with("doesn't pass."));
        assert!(said(Ok(true), Err("no scene\nmore".to_owned())).ends_with("couldn't be tried: no scene"));
    }
}
