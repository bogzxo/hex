//! A game that an agent plays or looks into: one of its own without a window, or the one that the person plays.
//!
//! Both are asked by the same messages of the bridge ([`Drive`]). A game of its own stands still between two questions, so an
//! agent may think for as long as it likes, and it can't get in the way of the person, who may play another one meanwhile.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead as _, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use horizon::bridge::drive::{Drive, Film, Run};
use horizon::bridge::debug;
use horizon::bridge::{BridgeMessage, HelloAck, MemoryLink, PROTOCOL_VERSION, PumpHandle};
use horizon_agent::{Cancel, Project as _};
use horizon_bridge::editor::{Caller, GameDoor};
use serde_json::{Value, json};

use super::desk::Desk;
use super::fallen::Fallen;
use super::host::Host;
use crate::app::engine_mode::{AskedOfGame, script_name};
use crate::engine::asked::Scene;
use crate::engine::publish::{Target, locate_player};
use crate::tools::programs::{self, Started};

/// How an error begins when the program isn't there any more.
pub(super) const ENDED: &str = "The game ended.";
/// A level that is read for the first time is cooked first, which takes a while.
const FOR_THE_START: Duration = Duration::from_secs(900);
/// How long one question may take.
const LONGEST: Duration = Duration::from_secs(600);
/// How long a game that is told to stand still may take for it.
const FOR_A_HALT: Duration = Duration::from_secs(5);
/// Lines of a game that are kept.
const MOST_LINES: usize = 4000;
/// The file in the folder of a game that says what was pressed.
const INPUTS: &str = "inputs.jsonl";
/// Lines that are kept of what the program wrote when it ended.
const LAST_WORDS: usize = 30;

/// A line that the game said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Line {
    pub(super) tick: u64,
    pub(super) wrong: bool,
    pub(super) text: String,
}

/// What a game has said so far, and where it stands.
#[derive(Debug, Default)]
pub(super) struct Known {
    pub(super) tick: u64,
    /// Ticks a second.
    pub(super) rate: f64,
    pub(super) running: bool,
    pub(super) fault: Option<Value>,
    /// How the scene test went that it was started for, when it is over.
    pub(super) test: Option<Value>,
    pub(super) lines: VecDeque<Line>,
    /// Older lines that had no room any more.
    pub(super) left_out: u64,
    /// How many of the newest no answer had yet.
    pub(super) new: usize,
}

impl Known {
    /// Takes the state that every answer carries.
    pub(super) fn take(&mut self, told: &Value) {
        self.tick = told["tick"].as_u64().unwrap_or(self.tick);
        self.rate = told["ticksPerSecond"].as_f64().filter(|rate| *rate > 0.0).unwrap_or(60.0);
        self.running = told["running"] == true;
        self.fault = told.get("fault").filter(|fault| !fault.is_null()).cloned();
        self.test = told.get("test").cloned();
        self.left_out += told["linesLeftOut"].as_u64().unwrap_or(0);
        let new = told["log"].as_array().map(Vec::as_slice).unwrap_or_default();
        self.lines.extend(new.iter().map(|line| Line {
            tick: line["tick"].as_u64().unwrap_or(self.tick),
            wrong: line["wrong"] == true,
            text: line["text"].as_str().unwrap_or_default().to_owned(),
        }));
        let over = self.lines.len().saturating_sub(MOST_LINES);
        self.lines.drain(..over);
        self.left_out += over as u64;
        self.new = (self.new + new.len()).min(self.lines.len());
    }
}

/// The files of a game as they were at some time, by what is in them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Stamp(HashMap<PathBuf, u64>);

/// The process of a game of the agent's own.
struct Own {
    process: Started,
    link: MemoryLink,
    _pump: PumpHandle,
    /// What it wrote last beside the bridge, which says why it ended.
    words: Arc<Mutex<VecDeque<String>>>,
    request: i64,
    /// Texts that aren't saved, and the frames that it draws.
    folder: tempfile::TempDir,
    stamp: Stamp,
    /// The text of its scene that it has. Nothing for a prefab, which stands in a scene of its own.
    has: Option<String>,
    /// Why it didn't take something that it was told.
    refused: Vec<String>,
    /// How scripts that were sent have compiled, by the number of their save.
    compiled: Vec<(i64, Result<(), String>)>,
    /// Takes the game's words to the debugger that looks into it.
    debugger: Option<debug::Inbox>,
}

enum Way {
    Own(Box<Own>),
    /// Through the window, which has the connection to it, and the number of its process.
    Persons(Arc<Host>, u32),
}

pub(super) struct Game {
    way: Way,
    /// The folder of the project.
    pub(super) root: PathBuf,
    /// The scene it was started in.
    pub(super) scene: PathBuf,
    /// The test that it is there for.
    test: Option<String>,
    pub(super) known: Known,
}

fn hash_of(value: impl std::hash::Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher as _};
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// A path below the project as the engine writes it.
fn inside(root: &Path, path: &Path) -> Option<String> {
    Some(path.strip_prefix(root).ok()?.to_str()?.replace('\\', "/"))
}

impl Stamp {
    /// Texts count by what they say, so that saving one changes nothing. Everything else counts by its time and length.
    fn of(root: &Path, unsaved: &HashMap<PathBuf, String>) -> Self {
        let hash = |path: &PathBuf| {
            if let Some(text) = unsaved.get(path) {
                return Some(hash_of(text));
            }
            if path.extension().is_some_and(|ending| ending == "hor") {
                return super::desk::read_disk(path).ok().map(hash_of);
            }
            let about = std::fs::metadata(path).ok()?;
            Some(hash_of((about.len(), about.modified().ok())))
        };
        let mut all = horizon_agent::files::below(root);
        all.extend(unsaved.keys().cloned());
        Self(all.into_iter().filter_map(|path| Some((path.clone(), hash(&path)?))).collect())
    }

    /// What is new, different or gone since `before`, in order.
    fn changed(&self, before: &Self) -> Vec<PathBuf> {
        let mut changed: Vec<PathBuf> = self.0.iter().filter(|(path, hash)| before.0.get(*path) != Some(hash)).map(|(path, _)| path.clone()).collect();
        changed.extend(before.0.keys().filter(|path| !self.0.contains_key(*path)).cloned());
        changed.sort();
        changed
    }
}

impl Desk {
    /// The texts of a project that aren't saved.
    fn unsaved_below(&self, root: &Path) -> Result<HashMap<PathBuf, String>, String> {
        let paths = self.unsaved().into_iter().filter(|path| path.starts_with(root));
        paths.map(|path| self.text(&path).map(|text| (path, text))).collect()
    }
}

impl Own {
    /// `instead` stands in place of the files with these names, whatever is in them now.
    fn start(desk: &Desk, root: &Path, scene: &Path, test: Option<&str>, inputs: Option<&Path>, instead: &HashMap<PathBuf, String>, cancel: &Cancel) -> Result<Self, String> {
        let player = locate_player(Target::host()).map_err(|why| format!("The program that runs games isn't here. {why}"))?;
        let mut unsaved = desk.unsaved_below(root)?;
        unsaved.extend(instead.iter().map(|(path, text)| (path.clone(), text.clone())));
        let folder = tempfile::tempdir().map_err(|why| why.to_string())?;
        let texts = folder.path().join("unsaved");
        std::fs::create_dir_all(&texts).map_err(|why| why.to_string())?;
        for (path, text) in &unsaved {
            let to = texts.join(path.strip_prefix(root).unwrap_or(path));
            std::fs::create_dir_all(to.parent().unwrap_or(&texts)).and_then(|()| std::fs::write(&to, text)).map_err(|why| why.to_string())?;
        }
        let stamp = Stamp::of(root, &unsaved);
        let mut name = inside(root, scene).ok_or("The scene isn't in the folder of the game.")?;
        let mut has = unsaved.get(scene).cloned().map_or_else(|| super::desk::read_disk(scene).ok(), Some);
        if name.ends_with(".prefab.hor") {
            has = None;
            // A prefab is no scene, so one is made with a copy of it and a light.
            name = "shown-by-an-agent.scene.hor".to_owned();
            let source = desk.text(scene)?;
            std::fs::write(texts.join(&name), around(&inside(root, scene).unwrap_or_default(), &source)).map_err(|why| why.to_string())?;
        }
        let mut door = GameDoor::open().map_err(|why| why.to_string())?;
        let mut command = horizon_tooling::process::hidden(player);
        command.arg("--project").arg(root).args(["--scene", &name, "--bridge", door.endpoint(), "--no-window"]).arg("--unsaved").arg(&texts);
        command.arg("--keep-inputs").arg(folder.path().join(INPUTS));
        door.let_in(&mut command);
        if let Some(inputs) = inputs {
            command.arg("--play-inputs").arg(inputs);
        }
        if let Some(test) = test {
            command.args(["--scene-test", test]);
        }
        command.current_dir(root).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut process = programs::start(command).map_err(|why| format!("The game didn't start: {why}"))?;
        let words = Arc::default();
        keep_last(process.child.stdout.take(), &words, false);
        keep_last(process.child.stderr.take(), &words, true);
        let end = Instant::now() + FOR_THE_START;
        let Caller { link, pump, hello } = loop {
            if let Some(caller) = door.game() {
                break caller;
            }
            if cancel.is_stopped() {
                return Err("Stopped.".to_owned());
            }
            if process.child.try_wait().is_ok_and(|ended| ended.is_some()) || Instant::now() > end {
                return Err(format!("The game didn't start.{}", last_words(&words)));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut own = Self { process, link, _pump: pump, words, request: 0, folder, stamp, has, refused: Vec::new(), compiled: Vec::new(), debugger: None };
        let accepted = hello.protocol_version == PROTOCOL_VERSION;
        let ack = HelloAck { protocol_version: PROTOCOL_VERSION, accepted, width: None, height: None, scale: None, transport: None, hdr: None };
        let _ = own.link.send(&BridgeMessage::HelloAck(ack));
        if accepted { Ok(own) } else { Err("The program that runs games is from another version than Hex.".to_owned()) }
    }

    /// Keeps what a message says to others than whoever waits for an answer.
    fn note(&mut self, message: &BridgeMessage) {
        if let BridgeMessage::ReloadResult(done) = message
            && done.kind == "scripts"
        {
            let result = if done.ok { Ok(()) } else { Err(done.error.clone().unwrap_or_else(|| "the game refused them".to_owned())) };
            self.compiled.push((done.request_id.unwrap_or(i64::MAX), result));
        }
        match message {
            BridgeMessage::Error { message, .. } => self.refused.push(message.clone()),
            BridgeMessage::ReloadResult(done) if done.kind == "asset" && !done.ok => self.refused.push(done.error.clone().unwrap_or_default()),
            _ => {}
        }
        if let (Some(packet), Some(inbox)) = (debug::packet(message), &self.debugger)
            && !inbox.push(packet)
        {
            self.debugger = None;
        }
    }

    /// An error that begins with [`ENDED`] when the program is over.
    fn has_not_ended(&mut self) -> Result<(), String> {
        if !self.link.is_closed() && !self.process.child.try_wait().is_ok_and(|ended| ended.is_some()) {
            return Ok(());
        }
        // Its last words are on their way through other pipes.
        std::thread::sleep(Duration::from_millis(200));
        Err(format!("{ENDED}{}", last_words(&self.words)))
    }

    /// Takes what the game says without being asked. It waits for that so long at most.
    fn listen(&mut self, patience: Duration) -> Result<(), String> {
        self.link.wait_readable(patience);
        while let Ok(Some(message)) = self.link.try_read_message() {
            self.note(&message);
        }
        self.has_not_ended()
    }

    /// Reads until something is what was waited for.
    fn read<T>(&mut self, end: Instant, cancel: &Cancel, mut take: impl FnMut(&BridgeMessage) -> Option<T>) -> Result<T, String> {
        loop {
            while let Ok(Some(message)) = self.link.try_read_message() {
                self.note(&message);
                if let Some(taken) = take(&message) {
                    return Ok(taken);
                }
            }
            self.has_not_ended()?;
            if cancel.is_stopped() {
                return Err("Stopped.".to_owned());
            }
            if Instant::now() > end {
                return Err("The game doesn't answer.".to_owned());
            }
            self.link.wait_readable(Duration::from_millis(100));
        }
    }

    fn drive(&mut self, what: Drive, cancel: &Cancel) -> Result<Value, String> {
        self.request += 1;
        let number = self.request;
        let send = |own: &mut Self, request_id, what| own.link.send(&BridgeMessage::Drive { request_id, what }).map_err(|why| format!("The game is gone: {why}"));
        send(self, number, what)?;
        let answered = |number: i64| {
            move |message: &BridgeMessage| match message {
                BridgeMessage::Driven(driven) if driven.request_id == number => Some(driven.result.clone()),
                _ => None,
            }
        };
        match self.read(Instant::now() + LONGEST, cancel, answered(number)) {
            Ok(result) => result,
            Err(why) if self.link.is_closed() => Err(why),
            Err(why) => {
                // It goes on otherwise, and the next question would wait behind this one.
                self.request += 1;
                let halt = self.request;
                send(self, halt, Drive::Hold)?;
                self.read(Instant::now() + FOR_A_HALT, &Cancel::default(), answered(halt)).map(drop).inspect_err(|_| self.process.end()).ok();
                Err(why)
            }
        }
    }

    fn travel(&mut self, op: &str, args: Value, cancel: &Cancel) -> Result<Value, String> {
        self.link.send(&BridgeMessage::TimeTravel { op: op.to_owned(), args }).map_err(|why| format!("The game is gone: {why}"))?;
        self.read(Instant::now() + LONGEST, cancel, |message| match message {
            BridgeMessage::TimeTravelState { state, .. } if state["news"] == true => None,
            BridgeMessage::TimeTravelState { ok, state, error } => Some(if *ok { Ok(state.clone()) } else { Err(error.clone().unwrap_or_else(|| "the game refused it".to_owned())) }),
            _ => None,
        })?
    }

    /// Tells a game that still stands at its first tick what is new in its scene and in the files that it shows. `false` where it has to
    /// begin anew for that.
    fn catch_up(&mut self, desk: &Desk, root: &Path, scene: &Path, cancel: &Cancel) -> Result<bool, String> {
        let unsaved = desk.unsaved_below(root)?;
        let now = Stamp::of(root, &unsaved);
        let mut news = Vec::new();
        for path in now.changed(&self.stamp) {
            let (is_there, was_there) = (now.0.contains_key(&path), self.stamp.0.contains_key(&path));
            let name = path.to_string_lossy();
            if path == scene {
                let Some(had) = self.has.as_deref().filter(|_| is_there) else { return Ok(false) };
                let text = unsaved.get(scene).cloned().map_or_else(|| super::desk::read_disk(scene), Ok)?;
                let Some(edits) = Scene::read(root, scene, &text)?.edits_since(had) else { return Ok(false) };
                // They may name files that are new too, which come first.
                news.extend(edits);
                self.has = Some(text);
            } else if name.ends_with(".scene.hor") {
                // It is in another one.
            } else if !is_there || name.ends_with(".hor") && (was_there || !name.ends_with(".prefab.hor")) {
                return Ok(false);
            } else if let Some(path) = inside(root, &path) {
                news.insert(0, BridgeMessage::ReloadAsset { path, request_id: None });
            }
            self.puts_beside(root, &path, unsaved.get(&path).map(String::as_str))?;
        }
        self.stamp = now;
        self.refused.clear();
        for message in &news {
            self.link.send(message).map_err(|why| format!("The game is gone: {why}"))?;
        }
        if !news.is_empty() {
            // Its answer comes after everything that it had to say to these.
            self.drive(Drive::Run(Run::default()), cancel)?;
        }
        Ok(self.refused.is_empty())
    }

    /// Shows another text of its scene, until it catches up again. `false` where it can't without beginning anew.
    fn show_text(&mut self, root: &Path, scene: &Path, text: &str, cancel: &Cancel) -> Result<bool, String> {
        let Some(had) = self.has.as_deref() else { return Ok(false) };
        let Some(edits) = Scene::read(root, scene, text)?.edits_since(had) else { return Ok(false) };
        self.puts_beside(root, scene, Some(text))?;
        self.has = Some(text.to_owned());
        // So that the present text is new to it.
        self.stamp.0.insert(scene.to_path_buf(), hash_of(text) ^ 1);
        self.refused.clear();
        for message in &edits {
            self.link.send(message).map_err(|why| format!("The game is gone: {why}"))?;
        }
        self.drive(Drive::Run(Run::default()), cancel)?;
        Ok(self.refused.is_empty())
    }

    /// Keeps the text of a file that isn't saved where the game looks first, or takes the one away that is there.
    fn puts_beside(&self, root: &Path, path: &Path, text: Option<&str>) -> Result<(), String> {
        let texts = self.folder.path().join("unsaved");
        let to = texts.join(path.strip_prefix(root).unwrap_or(path));
        match text {
            Some(text) => std::fs::create_dir_all(to.parent().unwrap_or(&texts)).and_then(|()| std::fs::write(&to, text)).map_err(|why| why.to_string()),
            None if to.is_file() => std::fs::remove_file(&to).map_err(|why| why.to_string()),
            None => Ok(()),
        }
    }

    /// Lets the game have scripts that were written since it has them, and says what else is different by now.
    fn keep_up(&mut self, desk: &Desk, root: &Path, cancel: &Cancel) -> Result<Option<String>, String> {
        let unsaved = desk.unsaved_below(root)?;
        let now = Stamp::of(root, &unsaved);
        if now == self.stamp {
            return Ok(None);
        }
        let changed = now.changed(&self.stamp);
        let (scripts, others): (Vec<PathBuf>, Vec<PathBuf>) = changed.into_iter().partition(|path| now.0.contains_key(path) && script_name(root, path).is_some());
        let mut said = Vec::new();
        if !scripts.is_empty() {
            let sources = scripts.iter().filter_map(|path| Some(json!({ "path": script_name(root, path)?, "text": desk.text(path).ok()? })));
            let sources: Vec<Value> = sources.collect();
            self.compiled.clear();
            let sent = self.travel("reload_scripts", json!({ "sources": sources }), cancel)?;
            let save = sent["save"].as_i64().unwrap_or(0);
            let known = |own: &Self| own.compiled.iter().find(|(number, _)| *number >= save).map(|(_, result)| result.clone());
            let result = match known(self) {
                Some(result) => result,
                None => {
                    self.read(Instant::now() + LONGEST, cancel, |message| matches!(message, BridgeMessage::ReloadResult(done) if done.kind == "scripts" && done.request_id.is_none_or(|number| number >= save)).then_some(()))?;
                    known(self).unwrap_or(Ok(()))
                }
            };
            let names: Vec<String> = scripts.iter().take(6).filter_map(|path| inside(root, path)).collect();
            said.push(match result {
                Ok(()) => format!("The game has your present {} now.", names.join(", ")),
                Err(why) => format!("The game still runs the scripts from before, because the new ones don't compile:\n{why}"),
            });
        }
        // Only the scripts are in the game by now. The others are said again and again until it is started anew.
        for path in &scripts {
            if let Some(hash) = now.0.get(path) {
                self.stamp.0.insert(path.clone(), *hash);
            }
        }
        if !others.is_empty() {
            let names: Vec<String> = others.iter().take(4).filter_map(|path| inside(root, path)).collect();
            let more = others.len().saturating_sub(names.len());
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            said.push(format!("Changed since the game began, which it doesn't have: {}{more}. play with start begins anew with it.", names.join(", ")));
        }
        Ok(Some(said.join("\n")))
    }
}

/// A scene in which a prefab stands alone.
fn around(prefab: &str, source: &str) -> String {
    let is_3d = source.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with("//")).is_some_and(|line| line.split_whitespace().nth(1) == Some("3d"));
    if is_3d {
        format!("scene 3d\n\nentity Sun {{\n    rotation: (-50, 30, 0),\n    DirectionalLight3D light {{}},\n}}\n\nentity Shown: \"{prefab}\" {{}}\n")
    } else {
        format!("scene 2d\n\nentity Shown: \"{prefab}\" {{}}\n")
    }
}

/// Reads what the program writes, so that it never waits for a reader, and keeps the end of it.
fn keep_last(pipe: Option<impl Read + Send + 'static>, words: &Arc<Mutex<VecDeque<String>>>, keeps: bool) {
    let Some(pipe) = pipe else { return };
    let words = Arc::clone(words);
    std::thread::spawn(move || {
        for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok).filter(|_| keeps) {
            let line = String::from_utf8_lossy(&line).trim_end().trim_start_matches("horizon-player: ").to_owned();
            let mut words = words.lock().unwrap_or_else(PoisonError::into_inner);
            if !line.is_empty() {
                words.push_back(line);
            }
            while words.len() > LAST_WORDS {
                words.pop_front();
            }
        }
    });
}

fn last_words(words: &Mutex<VecDeque<String>>) -> String {
    let words = words.lock().unwrap_or_else(PoisonError::into_inner);
    if words.is_empty() { String::new() } else { format!(" It said last:\n{}", words.iter().cloned().collect::<Vec<_>>().join("\n")) }
}

impl Game {
    /// Starts a scene or shows a prefab, and waits until everything in it is there. With `test` the game is there for that test, and
    /// with `inputs` it is played as that file says before anybody else plays it.
    pub(super) fn start(desk: &Desk, root: &Path, scene: &Path, test: Option<&str>, inputs: Option<&Path>, cancel: &Cancel) -> Result<Self, String> {
        let own = Own::start(desk, root, scene, test, inputs, &HashMap::new(), cancel)?;
        Self::begun(own, root, scene, test, cancel)
    }

    /// Starts a test in its scene, with other texts in place of what is in these files now.
    pub(super) fn start_as(desk: &Desk, root: &Path, scene: &Path, test: &str, instead: &HashMap<PathBuf, String>, cancel: &Cancel) -> Result<Self, String> {
        let own = Own::start(desk, root, scene, Some(test), None, instead, cancel)?;
        Self::begun(own, root, scene, Some(test), cancel)
    }

    fn begun(own: Own, root: &Path, scene: &Path, test: Option<&str>, cancel: &Cancel) -> Result<Self, String> {
        let test = test.map(str::to_owned);
        let mut game = Self { way: Way::Own(Box::new(own)), root: root.to_path_buf(), scene: scene.to_path_buf(), test, known: Known::default() };
        game.drive(Drive::Run(Run::default()), cancel)?;
        Ok(game)
    }

    /// The game that the person plays, if one runs.
    pub(super) fn of_the_person(desk: &Desk, root: &Path) -> Result<Self, String> {
        const NONE: &str = "No game runs. play with start begins one.";
        let host = Arc::clone(&desk.host);
        let asked = host.in_window(|hex| Some((hex.engine_child_id()?, hex.engine_open_document())))?;
        let (number, scene) = asked.ok_or(NONE)?;
        let mut game = Self { way: Way::Persons(host, number), root: root.to_path_buf(), scene: scene.unwrap_or_default(), test: None, known: Known::default() };
        game.drive(Drive::Run(Run::default()), &Cancel::default())?;
        Ok(game)
    }

    #[cfg(test)]
    pub(super) fn process(&self) -> Option<u32> {
        match &self.way {
            Way::Own(own) => Some(own.process.child.id()),
            Way::Persons(..) => None,
        }
    }

    pub(super) const fn is_own(&self) -> bool {
        matches!(self.way, Way::Own(_))
    }

    /// Whether it is the game of this process of the person's.
    pub(super) fn is_of(&self, process: u32) -> bool {
        matches!(self.way, Way::Persons(_, number) if number == process)
    }

    /// Whether it can still be asked something.
    pub(super) fn is_there(&mut self) -> bool {
        match &mut self.way {
            Way::Own(own) => !own.link.is_closed() && matches!(own.process.child.try_wait(), Ok(None)),
            Way::Persons(host, number) => {
                let number = *number;
                host.in_window(move |hex| hex.engine_child_id() == Some(number)).unwrap_or(false)
            }
        }
    }

    /// Ends it. Windows may take seconds to give back what a program had on a busy GPU, and nobody waits for that.
    pub(super) fn end(mut self) {
        if let Way::Own(own) = &mut self.way {
            own.process.end();
            let _ = std::thread::Builder::new().name("game-end".to_owned()).spawn(move || drop(self));
        }
    }

    /// What is left of a game of the agent's own whose program ended by itself. Nothing if it ended as a game does.
    pub(super) fn fell(self) -> Option<Fallen> {
        let Way::Own(own) = self.way else { return None };
        let mut own = *own;
        // The link closes a moment before the program is gone.
        let end = Instant::now() + Duration::from_secs(2);
        let status = loop {
            match own.process.child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
                _ => return None,
            }
        };
        if status.success() {
            return None;
        }
        let said = own.words.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect();
        let inputs = own.folder.path().join(INPUTS);
        Some(Fallen { root: self.root, scene: Some(self.scene), test: self.test, inputs, folder: Some(Arc::new(own.folder)), said, ended: status.to_string() })
    }

    /// Asks the game something and takes over the state it answers with.
    pub(super) fn drive(&mut self, what: Drive, cancel: &Cancel) -> Result<Value, String> {
        let told = match &mut self.way {
            Way::Own(own) => own.drive(what, cancel),
            Way::Persons(host, number) => persons(host, *number, AskedOfGame::Drive(what), cancel),
        }?;
        self.known.take(&told);
        Ok(told)
    }

    /// Streams for a debugger that looks into a game of the agent's own. One that was there before hears nothing any more.
    pub(super) fn debugger(&mut self) -> Result<(debug::Input, debug::Output), String> {
        let Way::Own(own) = &mut self.way else { return Err("The person's game has its debugger in the window.".to_owned()) };
        let (inbox, input, output) = debug::over(own.link.clone());
        own.debugger = Some(inbox);
        Ok((input, output))
    }

    /// Takes what the game says without being asked, for so long at most.
    pub(super) fn listen(&mut self, patience: Duration) -> Result<(), String> {
        match &mut self.way {
            Way::Own(own) => own.listen(patience),
            Way::Persons(..) => Ok(()),
        }
    }

    /// Asks for the time that was recorded.
    pub(super) fn travel(&mut self, op: &'static str, args: Value, cancel: &Cancel) -> Result<Value, String> {
        match &mut self.way {
            Way::Own(own) => own.travel(op, args, cancel),
            Way::Persons(host, number) => persons(host, *number, AskedOfGame::Travel(op, args), cancel),
        }
    }

    /// Whether every file is as it was when the game began.
    pub(super) fn is_present(&self, desk: &Desk) -> bool {
        match &self.way {
            Way::Own(own) => desk.unsaved_below(&self.root).is_ok_and(|unsaved| Stamp::of(&self.root, &unsaved) == own.stamp),
            Way::Persons(..) => true,
        }
    }

    /// Whether the game shows its scene as the files have it now, before its first tick. It is told what is new where that is possible.
    pub(super) fn catch_up(&mut self, desk: &Desk, cancel: &Cancel) -> bool {
        let (root, scene) = (self.root.clone(), self.scene.clone());
        match &mut self.way {
            Way::Own(own) => own.catch_up(desk, &root, &scene, cancel).unwrap_or(false),
            Way::Persons(..) => false,
        }
    }

    /// Shows another text of its scene, until it is asked to catch up again. `false` where that isn't possible.
    pub(super) fn show_text(&mut self, text: &str, cancel: &Cancel) -> bool {
        let (root, scene) = (self.root.clone(), self.scene.clone());
        match &mut self.way {
            Way::Own(own) => own.show_text(&root, &scene, text, cancel).unwrap_or(false),
            Way::Persons(..) => false,
        }
    }

    /// Gives a game of the agent's own the scripts as they are now. The person's gets them from Hex when they are saved.
    pub(super) fn keep_up(&mut self, desk: &Desk, cancel: &Cancel) -> Result<Option<String>, String> {
        let root = self.root.clone();
        match &mut self.way {
            Way::Own(own) => own.keep_up(desk, &root, cancel),
            Way::Persons(..) => Ok(None),
        }
    }

    /// Notes that a game of the agent's own has the scripts as they are now.
    pub(super) fn has_scripts_now(&mut self, desk: &Desk) -> Result<(), String> {
        if let Way::Own(own) = &mut self.way {
            let now = Stamp::of(&self.root, &desk.unsaved_below(&self.root)?);
            let is_script = |path: &PathBuf| script_name(&self.root, path).is_some();
            own.stamp.0.retain(|path, _| !is_script(path));
            own.stamp.0.extend(now.0.into_iter().filter(|(path, _)| is_script(path)));
        }
        Ok(())
    }

    /// Lets ticks go by, or none, and gives the frames that were drawn meanwhile as PNGs with the answer.
    pub(super) fn run(&mut self, mut run: Run, film: Option<Film>, cancel: &Cancel) -> Result<(Value, Vec<Vec<u8>>), String> {
        // The frames of the person's game are written by it, so they need a folder outside of the project too.
        let aside;
        let folder = match (&self.way, &film) {
            (_, None) => None,
            (Way::Own(own), _) => Some(own.folder.path().join("frames")),
            (Way::Persons(..), _) => {
                aside = tempfile::tempdir().map_err(|why| why.to_string())?;
                Some(aside.path().to_path_buf())
            }
        };
        if let (Some(film), Some(folder)) = (film, &folder) {
            std::fs::create_dir_all(folder).map_err(|why| why.to_string())?;
            run.film = Some(Film { folder: folder.to_string_lossy().into_owned(), ..film });
        }
        let told = self.drive(Drive::Run(run), cancel)?;
        let mut frames = Vec::new();
        for frame in told["frames"].as_array().into_iter().flatten() {
            let file = PathBuf::from(frame["file"].as_str().unwrap_or_default());
            // The game says where they are, but only those in this folder are read.
            if folder.as_ref().is_some_and(|folder| file.parent() == Some(folder)) {
                frames.push(std::fs::read(&file).map_err(|why| format!("A frame can't be read: {why}"))?);
                let _ = std::fs::remove_file(&file);
            }
        }
        Ok((told, frames))
    }
}

/// Asks the person's game through the window and waits for the answer.
fn persons(host: &Arc<Host>, number: u32, asked: AskedOfGame, cancel: &Cancel) -> Result<Value, String> {
    const GONE: &str = "The person's game has ended.";
    let answer: Option<(u32, Receiver<Result<Value, String>>)> = host.in_window(move |hex| hex.engine_ask_game(asked))?;
    let (now, answer) = answer.ok_or("The person's game doesn't listen, it may still be starting.")?;
    if now != number {
        return Err(GONE.to_owned());
    }
    let end = Instant::now() + LONGEST;
    loop {
        match answer.recv_timeout(Duration::from_millis(50)) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Disconnected) => return Err(GONE.to_owned()),
            Err(RecvTimeoutError::Timeout) if cancel.is_stopped() => return Err("Stopped.".to_owned()),
            Err(RecvTimeoutError::Timeout) if Instant::now() > end => return Err("The person's game doesn't answer.".to_owned()),
            // What the game says is read between two frames of the window.
            Err(RecvTimeoutError::Timeout) => host.wake(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_of_every_answer_is_kept_with_its_lines() {
        let mut known = Known::default();
        known.take(&json!({ "tick": 12, "ticksPerSecond": 50, "running": false, "log": [{ "tick": 11, "text": "hello", "wrong": false }, { "tick": 12, "text": "no", "wrong": true }] }));
        assert_eq!((known.new, known.tick, known.rate, known.lines.len()), (2, 12, 50.0, 2));
        assert_eq!(known.lines[1], Line { tick: 12, wrong: true, text: "no".to_owned() });
        known.new = 0;
        known.take(&json!({ "tick": 13, "fault": { "message": "x" }, "linesLeftOut": 4 }));
        assert!(known.fault.is_some() && known.left_out == 4 && known.new == 0);
        known.take(&json!({ "tick": 13 }));
        assert!(known.fault.is_none(), "it was repaired");
    }

    #[test]
    fn a_stamp_says_which_files_are_different_by_what_is_in_them() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        let file = |name: &str, text: &str| {
            std::fs::write(root.join(name), text).expect("written");
            root.join(name)
        };
        let (script, scene) = (file("Door.hor", "a"), file("Yard.scene.hor", "b"));
        let before = Stamp::of(root, &HashMap::new());
        // Unsaved first, then saved with the same text.
        let unsaved = Stamp::of(root, &HashMap::from([(script.clone(), "c".to_owned())]));
        assert_eq!(unsaved.changed(&before), std::slice::from_ref(&script));
        file("Door.hor", "c");
        assert_eq!(Stamp::of(root, &HashMap::new()), unsaved);
        std::fs::remove_file(&scene).expect("removed");
        let new = file("New.hor", "");
        assert_eq!(Stamp::of(root, &HashMap::new()).changed(&before), [script, new, scene]);
    }

    #[test]
    fn a_prefab_stands_in_a_scene_of_its_kind() {
        assert!(around("prefabs/lamp.prefab.hor", "// a lamp\nprefab 3d\nentity Lamp {}\n").contains("scene 3d\n\nentity Sun"));
        assert_eq!(around("a.prefab.hor", "prefab 2d\nentity A {}\n"), "scene 2d\n\nentity Shown: \"a.prefab.hor\" {}\n");
    }
}
