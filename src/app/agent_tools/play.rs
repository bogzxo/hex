//! `play`, `send_input`, `evaluate`, `log`, `screenshot`, `film`, `measure`, and `scene_read` of a game that runs.
//!
//! A chat plays a game of its own, which has no window. Where it starts none, it looks into the one that the person plays, and
//! never lets ticks go by there or presses anything in it.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use horizon::bridge::drive::{Drive, Film as Frames, Look, MOST_TICKS, Measure, Press, Run};
use horizon::desktop::{decode_png, encode_png_rgba};
use horizon_agent::answer::{Lines, short};
use horizon_agent::{Answer, Cancel, Project as _, Sheet, code};
use serde::Deserialize;
use serde_json::{Value, json};

use super::debug::{Debugged, Stops};
use super::desk::Desk;
use super::fallen::Fallen;
use super::game::{Game, Known, Line};
use super::past::AFTER_A_REPAIR;
use crate::engine::asked::Stand;

/// A game that nobody asked anything for so long is ended.
const IDLE: Duration = Duration::from_secs(300);
/// More games than this don't run at once for all chats together. The one that waited longest ends for the next.
const MOST_GAMES: usize = 4;
/// Ticks of a run that says nothing else.
const TICKS: u32 = 60;
/// Ticks that a run waits for its condition when it says nothing else.
const PATIENT: u32 = 1800;
/// Ticks after the last input, in which something comes of it.
const AFTERWARDS: u32 = 30;
/// Ticks between inputs that come one after the other, and before each look at what came of them.
const PAUSE: u32 = 10;
/// Inputs that an answer names with how long they were held.
const MOST_HELD: usize = 8;
/// New lines of the log that an answer repeats.
const NEW_LINES: usize = 20;
const MOST_ROWS: usize = 200;
/// Ticks that a game is asked for at once, so that a long run can be stopped in between.
const PART: u32 = 3600;
/// A run that goes on for longer ends between two parts, so that nobody waits for a condition that never comes true.
const LONG_ENOUGH: Duration = Duration::from_secs(120);
/// The width of a film sheet. Models see larger images smaller.
const SHEET: u32 = 1568;
const MOST_FRAMES: u32 = 36;
const LONGEST_VALUE: usize = 400;
pub(super) const NO_GAME: &str = "No game runs. play with start begins one of your own.";

/// The games of one chat, and what it debugs.
#[derive(Default)]
pub(super) struct Slot {
    /// What is debugged, which may be the game it plays. It goes before the game does.
    pub(super) debugged: Option<Debugged>,
    /// Its breakpoints, which are there for the next start too.
    pub(super) stops: Stops,
    /// The one it plays.
    pub(super) played: Option<Game>,
    /// What is left of the last one, if its program ended by itself.
    pub(super) fell: Option<Fallen>,
    /// One that stands at its first tick, to look at scenes without disturbing the other.
    still: Option<Game>,
}

impl Slot {
    /// Ends the chat's game if it has one, and the debugger with it if that looked into the game.
    pub(super) fn end_game(&mut self) -> bool {
        self.take_game().map(Game::end).is_some()
    }

    fn take_game(&mut self) -> Option<Game> {
        self.debugged.take_if(|debugged| debugged.is_in_own_game());
        self.played.take()
    }

    /// Lets go of a game that has ended itself.
    pub(super) fn forget_gone(&mut self) -> bool {
        let is_gone = self.played.as_mut().is_some_and(|game| !game.is_there());
        if is_gone {
            self.fell = self.take_game().and_then(Game::fell);
        }
        is_gone
    }
}

/// The games of all chats, and what is known of the person's.
#[derive(Default)]
pub(super) struct Games {
    slots: Mutex<HashMap<Option<u64>, (Arc<Mutex<Slot>>, Instant)>>,
    /// Its lines go to whoever asks first, so they are kept here for all.
    pub(super) persons: Mutex<Option<Game>>,
    /// A thread looks for games that nobody needs any more.
    is_swept: AtomicBool,
}

pub(super) fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Games {
    /// Ends the games of a chat that is gone. A call that still runs has its own hold of them and ends them when it is over.
    pub(super) fn forget(&self, chat: u64) {
        let gone = held(&self.slots).remove(&Some(chat));
        end(gone.map(|(slot, _)| slot));
    }

    /// Ends all of them.
    pub(super) fn clear(&self) {
        let all = std::mem::take(&mut *held(&self.slots));
        end(all.into_values().map(|(slot, _)| slot));
    }

    #[cfg(test)]
    pub(super) fn process_of(&self, chat: u64) -> Option<u32> {
        let slot = Arc::clone(&held(&self.slots).get(&Some(chat))?.0);
        held(&slot).played.as_ref()?.process()
    }

    fn sweep(&self) -> bool {
        let mut slots = held(&self.slots);
        // One that is in use is held by its call too.
        let old = slots.extract_if(|_, (slot, used)| used.elapsed() > IDLE && Arc::strong_count(slot) == 1);
        let old: Vec<_> = old.map(|(_, (slot, _))| slot).collect();
        let is_empty = slots.is_empty();
        drop(slots);
        end(old);
        is_empty
    }
}

/// A game takes a moment to end, and the window doesn't wait for it.
fn end(slots: impl IntoIterator<Item = Arc<Mutex<Slot>>>) {
    let slots: Vec<_> = slots.into_iter().collect();
    if !slots.is_empty() {
        std::thread::spawn(move || drop(slots));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Do {
    Start,
    Run,
    GoOn,
    Pause,
    Stop,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Play {
    #[serde(rename = "do")]
    what: Do,
    scene: Option<String>,
    ticks: Option<u32>,
    #[serde(default)]
    read: Vec<String>,
    every: Option<u32>,
    until: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    events: Vec<Press>,
    ticks: Option<u32>,
    #[serde(default)]
    read: Vec<String>,
    #[serde(default)]
    screenshot: bool,
    /// Each of them begins when the one before is over and `pause` ticks have gone by, and there is a look after each.
    #[serde(default)]
    one_by_one: bool,
    pause: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evaluate {
    code: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Level {
    #[default]
    All,
    Warning,
    Error,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Log {
    since_tick: Option<u64>,
    level: Level,
    limit: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Shot {
    scene: Option<String>,
    camera: Option<String>,
    from: Option<Vec<f32>>,
    look_at: Option<[f32; 3]>,
    entity: Option<String>,
    view: Option<String>,
    running: bool,
    complete: bool,
    metres: Option<f32>,
    width: Option<u32>,
    height: Option<u32>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum As {
    #[default]
    Best,
    Sheet,
    Video,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Film {
    from_tick: Option<u64>,
    ticks: Option<u32>,
    frames: Option<u32>,
    camera: Option<String>,
    crop: Option<[f32; 4]>,
    #[serde(rename = "as")]
    form: As,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Measured {
    scene: Option<String>,
    ticks: Option<u32>,
    camera: Option<String>,
    frames: Option<u32>,
    width: Option<u32>,
    height: Option<u32>,
}

/// Which of the games of a chat a call means.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    /// Its own, which begins if there is none.
    Own,
    /// Its own or else the person's.
    Any,
}

pub(super) fn wide(width: u32) -> [u32; 2] {
    let width = width.clamp(64, 3840) / 2 * 2;
    [width, (width * 9 / 16).max(2) / 2 * 2]
}

/// Puts inputs one behind the other, each with `pause` ticks after it. Its own `at` is what it waits beside that. Says after which
/// ticks there is something to see of each.
fn one_by_one(events: &mut [Press], pause: u32) -> Vec<u32> {
    let mut over = 0_u32;
    let after = events.iter_mut().map(|event| {
        event.at = event.at.saturating_add(over);
        over = event.at.saturating_add(event.lasts.unwrap_or(1).max(1)).saturating_add(pause);
        over
    });
    after.collect()
}

/// How long each key and action was held, because whoever sees a game go on asks whether one still is.
fn held_for(events: &[Press], ticks: u32) -> String {
    let named = events.iter().filter_map(|event| Some((event.action.as_ref().or(event.key.as_ref())?, event)));
    let all: Vec<String> = named
        .map(|(name, event)| {
            let whole = event.lasts.unwrap_or(1).max(1);
            match ticks.saturating_sub(event.at) {
                0 => format!("{name} not at all, the game stopped before it"),
                went if went < whole => format!("{name} for {went} of {whole} ticks"),
                _ if whole == 1 => format!("{name} for 1 tick"),
                _ => format!("{name} for {whole} ticks"),
            }
        })
        .collect();
    let more = if all.len() > MOST_HELD { format!(" and {} more", all.len() - MOST_HELD) } else { String::new() };
    if all.is_empty() { String::new() } else { format!("\nHeld and let go again: {}{more}.", all[..all.len().min(MOST_HELD)].join(", ")) }
}

/// Frames side by side on one image, each with its tick, for a model that sees one image better than twelve.
fn sheet_of(told: &Value, pngs: &[Vec<u8>], part: horizon_agent::sheet::Part) -> Result<Sheet, String> {
    let numbers = told["frames"].as_array().into_iter().flatten().map(|frame| frame["tick"].as_u64().unwrap_or(0));
    let mut sheet = Sheet::new([part[2], part[3]], pngs.len(), SHEET);
    for (png, number) in pngs.iter().zip(numbers) {
        let image = decode_png(png).map_err(|why| why.to_string())?;
        sheet.add(&image.rgba, [image.width, image.height], part, number);
    }
    Ok(sheet)
}

/// The size of each frame on a sheet. Large ones when there are few of them.
fn on_a_sheet(frames: usize) -> [u32; 2] {
    wide(match frames {
        ..=1 => 960,
        ..=4 => 768,
        ..=6 => 512,
        _ => 384,
    })
}

/// `tick 120, 2 s`.
pub(super) fn moment(known: &Known) -> String {
    let seconds = known.tick as f64 / known.rate;
    format!("tick {}, {} s", known.tick, (seconds * 100.0).round() / 100.0)
}

impl Desk {
    pub(super) fn slot(&self) -> Arc<Mutex<Slot>> {
        let games = &self.host.games;
        let (slot, crowded) = {
            let mut slots = held(&games.slots);
            let others = slots.iter().filter(|(chat, (slot, _))| **chat != self.chat && Arc::strong_count(slot) == 1);
            let oldest = others.min_by_key(|(_, (_, used))| *used).map(|(chat, _)| *chat);
            let crowded = if slots.len() >= MOST_GAMES && !slots.contains_key(&self.chat) { oldest.and_then(|chat| slots.remove(&chat)) } else { None };
            let (slot, used) = slots.entry(self.chat).or_insert_with(|| (Arc::default(), Instant::now()));
            *used = Instant::now();
            (Arc::clone(slot), crowded)
        };
        end(crowded.map(|(slot, _)| slot));
        if !games.is_swept.swap(true, Ordering::SeqCst) {
            let host = Arc::downgrade(&self.host);
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(20));
                    let Some(host) = host.upgrade() else { return };
                    if host.games.sweep() {
                        host.games.is_swept.store(false, Ordering::SeqCst);
                        return;
                    }
                }
            });
        }
        slot
    }

    /// The folder of the game, if the project is one that the player can run.
    pub(super) fn hidl_game(&self, scene: Option<&Path>) -> Result<PathBuf, String> {
        let root = self.game(scene);
        if root.join("project.hor").is_file() {
            Ok(root)
        } else {
            Err("This project has no project.hor, and only games in HIDL are played here.".to_owned())
        }
    }

    /// The scene of a call: the one it names, then the open scene, then the game's entry scene.
    fn scene_to_play(&self, name: Option<&str>) -> Result<(PathBuf, PathBuf), String> {
        if name.is_none_or(|name| name.trim().is_empty()) {
            if let Some(path) = self.open_scene().ok().flatten().filter(|path| path.to_string_lossy().to_ascii_lowercase().ends_with(".scene.hor")) {
                return Ok((self.hidl_game(Some(&path))?, path));
            }
            if let Ok(root) = self.hidl_game(None)
                && let Some(entry) = crate::engine::publish::entry_scene(&root).map(|entry| root.join(entry)).filter(|entry| entry.is_file())
            {
                return Ok((root, horizon_agent::place::real(&entry).unwrap_or(entry)));
            }
        }
        let path = self.scene_path(name)?;
        Ok((self.hidl_game(Some(&path))?, path))
    }

    /// Starts the chat's game in a scene, or a test that plays in it.
    pub(super) fn start(&self, slot: &mut Slot, name: Option<&str>, test: Option<&str>, cancel: &Cancel) -> Result<(), String> {
        let (root, scene) = self.scene_to_play(name)?;
        // The one before ends first, or both would need their memory at once.
        slot.end_game();
        slot.fell = None;
        slot.played = Some(Game::start(self, &root, &scene, test, None, cancel)?);
        Ok(())
    }

    /// Does something with a game and says what is new about it.
    pub(super) fn with_game<T>(&self, which: Which, cancel: &Cancel, work: impl FnOnce(&mut Game) -> Result<T, String>) -> Result<(T, String), String> {
        self.with_any_game(which, true, cancel, work)
    }

    /// Does something with a game that failed. It doesn't get newer scripts for it, or it would have no fault any more.
    pub(super) fn with_crashed<T>(&self, cancel: &Cancel, work: impl FnOnce(&mut Game) -> Result<T, String>) -> Result<(T, String), String> {
        self.with_any_game(Which::Any, false, cancel, work)
    }

    fn with_any_game<T>(&self, which: Which, keeps_up: bool, cancel: &Cancel, work: impl FnOnce(&mut Game) -> Result<T, String>) -> Result<(T, String), String> {
        let slot = self.slot();
        let mut slot = held(&slot);
        let is_gone = slot.forget_gone();
        if slot.played.is_none() && which == Which::Any {
            let mut persons = held(&self.host.games.persons);
            let process = self.host.in_window(|hex| hex.engine_child_id())?;
            match process {
                Some(process) if persons.as_ref().is_some_and(|game| game.is_of(process)) => {}
                Some(_) => *persons = Some(Game::of_the_person(self, &self.game(None))?),
                None if slot.fell.is_some() => return Err("The program of your game has ended by itself. crash says what is known of it, and play with start begins it again.".to_owned()),
                None if is_gone => return Err("Your game has ended. play with start begins it again.".to_owned()),
                None => return Err(NO_GAME.to_owned()),
            }
            let game = persons.as_mut().ok_or("No game runs.")?;
            return Ok((work(game)?, "The person's game".to_owned()));
        }
        let mut news = String::new();
        match &mut slot.played {
            Some(game) => {
                if let Some(said) = keeps_up.then(|| game.keep_up(self, cancel)).transpose()?.flatten() {
                    news = said + "\n";
                }
            }
            None => self.start(&mut slot, None, None, cancel)?,
        }
        let game = slot.played.as_mut().ok_or("No game runs.")?;
        let made = work(game)?;
        Ok((made, format!("{news}Your game of {}", self.folders().show(&game.scene))))
    }

    /// Where a game stands after a call, with why it didn't go on and its new lines.
    pub(super) fn told(&self, game: &Game, told: &Value) -> String {
        let known = &game.known;
        let mut said = moment(known);
        if known.running {
            said.push_str(", it goes on");
        }
        said.push_str(match told["stopped"].as_str() {
            Some("ended") => ". It has ended itself",
            Some("breakpoint") => ". It stands at a breakpoint",
            Some("until") => ". The condition is true",
            Some("stuck") => ". It makes no tick any more, something in it hangs",
            Some("held") => ". It was held",
            Some("test") => ". The test is over",
            Some("nothing_to_click") => ". It stopped there",
            Some("long_enough") => ". That took two minutes, so it stopped here and run goes on",
            _ => "",
        });
        said.push_str(&told["why"].as_str().map(|why| format!(", because {why}")).unwrap_or_default());
        said.push('.');
        if let Some(fault) = &known.fault {
            said.push_str(&format!("\n{}", self.fault(game, fault)));
        }
        if let Some(test) = &known.test {
            said.push_str(&format!("\n{}", end_of_test(test)));
        }
        said
    }

    /// As [`told`](Self::told), and of a script that has failed all that is known, so that nobody has to ask for it.
    fn told_all(&self, game: &mut Game, told: &Value, cancel: &Cancel) -> String {
        let said = self.told(game, told);
        if game.known.fault.is_none() || !game.is_own() {
            return said;
        }
        match game.travel("crash", json!({ "ticks": 2 * TICKS }), cancel) {
            Ok(crash) if crash["fault"]["tick"].is_u64() => format!("{said}\n{}\n{AFTER_A_REPAIR}", self.crash_of(game, &crash)),
            _ => said,
        }
    }

    fn fault(&self, game: &Game, fault: &Value) -> String {
        let text = |key: &str| fault[key].as_str().unwrap_or_default();
        let place = game.root.join(text("path"));
        let place = if place.is_file() { self.folders().show(&place) } else { text("path").to_owned() };
        let hook = if text("hook").is_empty() { String::new() } else { format!(" in {} of {}", text("hook"), text("typeName")) };
        format!("A fault stopped it at tick {}: {place}:{}{hook}: {}", fault["tick"], fault["line"], text("message"))
    }

    /// Answers `play`.
    pub(super) fn play(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Play = code::arguments(asked)?;
        if asked.what == Do::Stop {
            let slot = self.slot();
            let mut slot = held(&slot);
            slot.still = None;
            return Ok(if slot.end_game() { "Your game is over." } else { "You have no game that runs. The person ends theirs with Stop." }.to_owned());
        }
        let scene = asked.scene.as_deref().map(str::trim).filter(|scene| !scene.is_empty());
        let mut begun = "";
        match (asked.what, scene) {
            (Do::Start, _) => {
                let slot = self.slot();
                self.start(&mut held(&slot), scene, None, cancel)?;
            }
            // Whoever names a scene wants it from its beginning.
            (Do::Run, Some(_)) => begun = self.begin_in(scene, cancel)?,
            (_, Some(_)) => return Err("scene goes with start and run.".to_owned()),
            _ => {}
        }
        let ticks = asked.ticks.unwrap_or(match asked.what {
            Do::Run if asked.until.is_some() => PATIENT,
            Do::Run if asked.read.is_empty() => TICKS,
            _ => 0,
        });
        let which = if asked.what == Do::Pause || asked.what == Do::GoOn { Which::Any } else { Which::Own };
        let ((said, new), game) = self.with_game(which, cancel, |game| {
            let told = match asked.what {
                Do::GoOn => game.drive(Drive::GoOn, cancel)?,
                Do::Pause => game.drive(Drive::Hold, cancel)?,
                _ => {
                    let run = Run { ticks, read: asked.read.clone(), every: asked.every, until: asked.until.clone(), ..Run::default() };
                    let begun = Instant::now();
                    in_parts(&run, |part| Ok(game.run(part, None, cancel)?.0), || begun.elapsed() > LONG_ENOUGH)?
                }
            };
            Ok((self.told_all(game, &told, cancel) + &table(&asked.read, &told["rows"]), new_lines(&mut game.known)))
        })?;
        Ok(format!("{begun}{game}: {said}{new}"))
    }

    /// Begins the chat's game in a scene, unless it stands there at its first tick already. Says so if one ended for it.
    fn begin_in(&self, scene: Option<&str>, cancel: &Cancel) -> Result<&'static str, String> {
        let (_, path) = self.scene_to_play(scene)?;
        let slot = self.slot();
        let mut slot = held(&slot);
        let is_there = slot.played.as_mut().is_some_and(|game| game.is_there());
        let is_fresh = slot.played.as_ref().is_some_and(|game| game.scene == path && game.known.tick == 0 && !game.known.running && game.is_present(self));
        if is_there && is_fresh {
            return Ok("");
        }
        self.start(&mut slot, scene, None, cancel)?;
        Ok(if is_there { "It began anew, because scene was given. run without scene goes on where the game stands.\n" } else { "" })
    }

    /// Answers `send_input`.
    pub(super) fn send_input(&self, asked: Value, cancel: &Cancel) -> Answer {
        let answer = || -> Result<Answer, String> {
            let mut asked: Input = code::arguments(asked)?;
            let mut looks = if asked.one_by_one { one_by_one(&mut asked.events, asked.pause.unwrap_or(PAUSE)) } else { Vec::new() };
            // There is one at the end anyway.
            let last = looks.pop().unwrap_or_else(|| {
                asked.events.iter().map(|event| event.at.saturating_add(event.lasts.unwrap_or(1))).max().unwrap_or(0).saturating_add(AFTERWARDS)
            });
            let ticks = if asked.one_by_one { asked.ticks.unwrap_or(0).max(last) } else { asked.ticks.unwrap_or(last) };
            if asked.screenshot && looks.len() >= MOST_FRAMES as usize {
                return Err(format!("{MOST_FRAMES} screenshots are possible at once, and one after each input would be more. Nothing was pressed."));
            }
            let size = on_a_sheet(looks.len() + 1);
            let film = asked.screenshot.then(|| Frames { size, ..Frames::default() });
            let run = Run { ticks, events: asked.events.clone(), read: asked.read.clone(), looks, ..Run::default() };
            let ((said, sheet), game) = self.with_game(Which::Own, cancel, |game| {
                let (told, frames) = game.run(run, film, cancel)?;
                let went = told["ticks"].as_u64().unwrap_or(0) as u32;
                let mut said = self.told_all(game, &told, cancel) + &held_for(&asked.events, went) + &table(&asked.read, &told["rows"]) + &new_lines(&mut game.known);
                let sheet = match frames.as_slice() {
                    [] => None,
                    [one] => Some(one.clone()),
                    several => {
                        let sheet = sheet_of(&told, several, [0, 0, size[0], size[1]])?;
                        let _ = write!(said, "\n{} frames, {} beside each other, each with its tick. The places in click are pixels of one of them, which has {} by {}.", several.len(), sheet.columns(), size[0], size[1]);
                        let ([width, height], pixels) = sheet.finish();
                        Some(encode_png_rgba(width, height, &pixels).map_err(|why| why.to_string())?)
                    }
                };
                Ok((said, sheet))
            })?;
            let answer = Answer::text(format!("{game}: {said}"));
            Ok(sheet.iter().fold(answer, |answer, sheet| answer.with_image("image/png", sheet)))
        };
        answer().unwrap_or_else(Answer::error)
    }

    /// Answers `evaluate`.
    pub(super) fn evaluate(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Evaluate = code::arguments(asked)?;
        if let Some(said) = self.in_program(cancel, |hand| hand.runs_line(&asked.code))? {
            return Ok(said);
        }
        if held(&self.slot()).played.is_none() && self.host.in_window(|hex| hex.engine_child_id())?.is_none() {
            return self.evaluate_alone(&self.hidl_game(None)?, &asked.code, cancel);
        }
        let ((value, new), game) = self.with_game(Which::Any, cancel, |game| {
            let told = game.drive(Drive::Evaluate { code: asked.code }, cancel)?;
            let value = told["value"].as_str().map_or_else(|| "it ran and has no value".to_owned(), |value| short(value, LONGEST_VALUE * 4));
            Ok((value, self.told(game, &told) + &new_lines(&mut game.known)))
        })?;
        Ok(format!("{value}\n{game}: {new}"))
    }

    /// Answers `log`.
    pub(super) fn log(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Log = code::arguments(asked)?;
        if let Some(said) = self.in_program(cancel, |hand| Ok(hand.wrote(asked.limit.unwrap_or(40))))? {
            return Ok(said);
        }
        let (said, game) = self.with_game(Which::Any, cancel, |game| {
            let told = game.drive(Drive::Run(Run::default()), cancel)?;
            game.known.new = 0;
            Ok(format!("{}\n{}", self.told(game, &told), lines_of(&game.known, &asked)))
        })?;
        Ok(format!("{game}: {said}"))
    }

    /// From where a call wants to look.
    pub(super) fn look(&self, camera: Option<&str>) -> Result<Option<Look>, String> {
        match camera.map(str::trim).filter(|camera| !camera.is_empty()) {
            None => Ok(None),
            Some("editor") => {
                let look = self.host.in_window(|hex| hex.engine_person_looks())?;
                look.map(Some).ok_or_else(|| "The person has no scene open in the Engine workspace, so there is no view of theirs.".to_owned())
            }
            Some(entity) => Ok(Some(Look { entity: Some(entity.to_owned()), ..Look::default() })),
        }
    }

    /// Does something with a scene as its files have it now, before its first tick.
    pub(super) fn with_scene<T>(&self, name: Option<&str>, cancel: &Cancel, work: impl FnOnce(&mut Game) -> Result<T, String>) -> Result<(T, PathBuf), String> {
        let path = self.scene_path(name)?;
        let root = self.hidl_game(Some(&path))?;
        let slot = self.slot();
        let mut slot = held(&slot);
        let stands = |game: &mut Game| game.scene == path && game.known.tick == 0 && !game.known.running && game.is_there();
        // The one that is played stays as it began.
        let shows = |game: &mut Option<Game>| game.as_mut().is_some_and(|game| stands(game) && game.is_present(self));
        let Slot { played, still, .. } = &mut *slot;
        let game = if shows(played) {
            played
        } else {
            if !still.as_mut().is_some_and(|game| stands(game) && game.catch_up(self, cancel)) {
                *still = None;
                *still = Some(Game::start(self, &root, &path, None, None, cancel)?);
            }
            still
        };
        Ok((work(game.as_mut().ok_or("No game runs.")?)?, path))
    }

    /// Answers `screenshot`.
    pub(super) fn screenshot(&self, asked: Value, cancel: &Cancel) -> Answer {
        let answer = || -> Result<Answer, String> {
            let asked: Shot = code::arguments(asked)?;
            let view = asked.view.clone().filter(|view| view != "lit");
            // With a height it is a window of that size, whose interface has no more room than that.
            let (size, as_window) = match (asked.width, asked.height) {
                (width, None) => (wide(width.unwrap_or(960)), false),
                (width, Some(height)) => ([width.unwrap_or(height * 16 / 9), height].map(|side| side.clamp(64, 3840) / 2 * 2), true),
            };
            let wide = size[0] as f32 / size[1] as f32;
            let stand = match asked.camera.as_deref().map(str::trim) {
                Some("above") => Some(Stand::Above { on: asked.look_at, metres: asked.metres, wide }),
                Some("player") => Some(Stand::Player { from: asked.from.clone(), to: asked.look_at }),
                _ => None,
            };
            let (look, stands) = match stand {
                Some(stand) => {
                    let path = self.scene_path(asked.scene.as_deref())?;
                    let (look, said) = self.host.measuring.stand(&self.game(Some(&path)), &path, self.text(&path)?, stand, cancel)?;
                    (look, format!(", {said}"))
                }
                None => {
                    let mut look = self.look(asked.camera.as_deref())?.unwrap_or_default();
                    look.entity = asked.entity.clone().or(look.entity);
                    if asked.from.is_some() {
                        (look.from, look.at) = (asked.from.clone(), asked.look_at);
                    } else if asked.look_at.is_some() {
                        look.at = asked.look_at;
                    }
                    (look, String::new())
                }
            };
            let look = Some(look).filter(|look| *look != Look::default());
            let shoot = |game: &mut Game| {
                let (told, frames) = game.run(Run::default(), Some(Frames { size, look, view, as_window, quick: !asked.complete, ..Frames::default() }), cancel)?;
                let frame = frames.into_iter().next().ok_or("No frame came.")?;
                Ok((frame, moment(&game.known), missing(&told, asked.complete) + &complaints(&game.known)))
            };
            let ((frame, at, wrong), what) = if asked.running {
                let ((frame, at, wrong), game) = self.with_game(Which::Any, cancel, shoot)?;
                ((frame, at, wrong), game)
            } else {
                let (made, path) = self.with_scene(asked.scene.as_deref(), cancel, shoot)?;
                (made, self.folders().show(&path))
            };
            let at = if asked.running { format!(" at {at}") } else { String::new() };
            let view = asked.view.filter(|view| view != "lit").map(|view| format!(", as {view}")).unwrap_or_default();
            Ok(Answer::text(format!("{what}{at}{view}{stands}, {} by {} pixels.{wrong}", size[0], size[1])).with_image("image/png", &frame))
        };
        answer().unwrap_or_else(Answer::error)
    }

    /// Answers `film`.
    pub(super) fn film(&self, asked: Value, cancel: &Cancel) -> Answer {
        let answer = || -> Result<Answer, String> {
            let asked: Film = code::arguments(asked)?;
            let frames = asked.frames.unwrap_or(12).clamp(2, MOST_FRAMES);
            let ticks = asked.ticks.unwrap_or(120).max(1);
            let every = ticks.div_ceil(frames - 1);
            // With a crop the frame is large and only its part is shown.
            let size = if asked.crop.is_some() { wide(960) } else { on_a_sheet(frames as usize) };
            let part = match asked.crop {
                Some([x, y, width, height]) => {
                    let [x, y] = [(x, size[0]), (y, size[1])].map(|(at, most)| (at.max(0.0) as u32).min(most - 1));
                    [x, y, (width.max(1.0) as u32).min(size[0] - x), (height.max(1.0) as u32).min(size[1] - y)]
                }
                None => [0, 0, size[0], size[1]],
            };
            let look = self.look(asked.camera.as_deref())?;
            let ((said, sheet), game) = self.with_game(Which::Own, cancel, |game| {
                let back = game.known.tick;
                if let Some(tick) = asked.from_tick {
                    game.travel("pause", Value::Null, cancel)?;
                    game.travel("rewind_to_tick", json!({ "tick": tick }), cancel)?;
                }
                let (told, pngs) = match asked.from_tick {
                    // The ticks were recorded, so each is shown as it was and none is made anew.
                    Some(from) => self.recorded(game, from, ticks, every, size, look.as_ref(), cancel).and_then(|made| {
                        game.travel("rewind_to_tick", json!({ "tick": back }), cancel)?;
                        Ok(made)
                    })?,
                    None => game.run(Run { ticks, ..Run::default() }, Some(Frames { size, every: Some(every), look, ..Frames::default() }), cancel)?,
                };
                let sheet = sheet_of(&told, &pngs, part)?;
                Ok((self.told(game, &told) + &new_lines(&mut game.known), (sheet, pngs.len())))
            })?;
            let ((sheet, count), rate) = (sheet, every);
            let columns = sheet.columns();
            let ([width, height], pixels) = sheet.finish();
            let png = encode_png_rgba(width, height, &pixels).map_err(|why| why.to_string())?;
            let video = if asked.form == As::Video { " There are no videos here yet, so this is a sheet." } else { "" };
            let text = format!("{game}: {said}\n{count} frames, {rate} ticks apart, {columns} beside each other. The number in each is its tick.{video}");
            Ok(Answer::text(text).with_image("image/png", &png))
        };
        answer().unwrap_or_else(Answer::error)
    }

    /// Frames of ticks that were recorded.
    #[expect(clippy::too_many_arguments)]
    fn recorded(&self, game: &mut Game, from: u64, ticks: u32, every: u32, size: [u32; 2], look: Option<&Look>, cancel: &Cancel) -> Result<(Value, Vec<Vec<u8>>), String> {
        let (mut frames, mut pngs, mut last) = (Vec::new(), Vec::new(), None);
        for tick in (from..=from + u64::from(ticks)).step_by(every as usize) {
            game.travel("rewind_to_tick", json!({ "tick": tick }), cancel)?;
            let (told, drawn) = game.run(Run::default(), Some(Frames { size, look: look.cloned(), ..Frames::default() }), cancel)?;
            let now = told["tick"].as_u64();
            // Behind the newest tick it stays where it is.
            if last == now {
                break;
            }
            last = now;
            frames.extend(told["frames"].as_array().cloned().unwrap_or_default());
            pngs.extend(drawn);
        }
        Ok((json!({ "frames": frames }), pngs))
    }

    /// Answers `measure`.
    pub(super) fn measure(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Measured = code::arguments(asked)?;
        if asked.scene.is_none()
            && let Some(said) = self.in_program(cancel, |hand| hand.costs())?
        {
            return Ok(said);
        }
        if let Some(ticks) = asked.ticks {
            return self.costs_of_scripts(asked.scene.as_deref(), ticks, cancel);
        }
        let look = self.look(asked.camera.as_deref())?;
        let size = [asked.width.unwrap_or(1920), asked.height.unwrap_or(1080)];
        let what = Drive::Measure(Measure { frames: asked.frames.unwrap_or(120).clamp(10, 2000), size, look });
        let measure = |game: &mut Game| Ok((game.drive(what, cancel)?, moment(&game.known)));
        let plays = asked.scene.is_none() && held(&self.slot()).played.is_some();
        let (times, what) = if plays {
            let ((told, at), game) = self.with_game(Which::Own, cancel, measure)?;
            (told, format!("{game} at {at}"))
        } else {
            let ((told, _), path) = self.with_scene(asked.scene.as_deref(), cancel, measure)?;
            (told, self.folders().show(&path))
        };
        Ok(format!("{what}, {} by {} pixels:\n{}", size[0], size[1], times_of(&times["times"])))
    }

    /// Answers `scene_read` with `running`.
    pub(super) fn read_running(&self, entity: Option<&str>, find: Option<&str>, depth: usize, limit: usize) -> Result<String, String> {
        let cancel = Cancel::default();
        let entity = entity.map(str::trim).filter(|entity| !entity.is_empty());
        let (said, game) = self.with_game(Which::Any, &cancel, |game| {
            let told = game.travel("entities", Value::Null, &cancel)?;
            game.known.tick = told["status"]["tick"].as_u64().unwrap_or(game.known.tick);
            let mut said = tree(&told["entities"], entity, find, depth, limit)?;
            if let Some(entity) = entity {
                let path = entity.replace('/', ".");
                let read: Vec<String> = ["position", "rotation", "scale"].iter().map(|field| format!("scene.{path}.{field}")).collect();
                // A name that is no word in HIDL, or one of several, can't be read this way. The tree is still worth something.
                if let Ok((told, _)) = game.run(Run { read: read.clone(), ..Run::default() }, None, &cancel) {
                    said.push_str(&table(&read, &told["rows"]));
                }
            }
            Ok(format!("{}.\n{said}", moment(&game.known)))
        })?;
        Ok(format!("{game}: {said}\nplay with read shows values of components and scripts, such as scene.Player.position."))
    }
}

/// Lets a game run in parts that `go` runs one after the other, until all ticks are over, something stopped it or it was
/// `enough`. What it says together is what one long run would say.
fn in_parts(run: &Run, mut go: impl FnMut(Run) -> Result<Value, String>, enough: impl Fn() -> bool) -> Result<Value, String> {
    let part = match run.every {
        // Each part ends with a row, and so none is missing or too much between two of them.
        Some(every @ 1..=MOST_TICKS) => PART.next_multiple_of(every).min(MOST_TICKS / every * every),
        Some(every) if every > MOST_TICKS => return Err(format!("every is {every}, and {MOST_TICKS} is the most.")),
        _ => PART,
    };
    let (mut gone, mut rows) = (0_u32, Vec::new());
    loop {
        let ticks = part.min(run.ticks - gone);
        let mut told = go(Run { ticks, ..run.clone() })?;
        let went = told["ticks"].as_u64().and_then(|went| u32::try_from(went).ok()).unwrap_or(ticks).min(ticks);
        gone += went;
        let new = told["rows"].as_array_mut().map(std::mem::take).unwrap_or_default();
        if run.every.is_none() {
            rows = new;
        } else {
            let is_known = |row: &Value| rows.last().is_some_and(|last: &Value| last["tick"] == row["tick"]);
            let first = usize::from(new.first().is_some_and(is_known));
            rows.extend(new.into_iter().skip(first));
        }
        let is_over = gone >= run.ticks || went < ticks || !told["stopped"].is_null() || !told["fault"].is_null();
        if !is_over && !enough() {
            continue;
        }
        told["ticks"] = json!(gone);
        told["rows"] = json!(rows);
        if !is_over {
            told["stopped"] = json!("long_enough");
        }
        return Ok(told);
    }
}

/// The values that were read, one below the other, or as a table with a row for each tick.
pub(super) fn table(read: &[String], rows: &Value) -> String {
    let rows = rows.as_array().map(Vec::as_slice).unwrap_or_default();
    let value = |value: &Value| match value {
        Value::String(text) => short(text, LONGEST_VALUE),
        other => format!("can't be read, {}", other["error"].as_str().unwrap_or("nobody says why")),
    };
    let values = |row: &Value| row["values"].as_array().into_iter().flatten().map(value).collect::<Vec<_>>();
    match rows {
        [] => String::new(),
        [row] => read.iter().zip(values(row)).fold(String::new(), |mut said, (name, value)| {
            let _ = write!(said, "\n{name} = {value}");
            said
        }),
        rows => {
            let mut lines = Lines::new(MOST_ROWS);
            lines.note(&format!("\ntick | {}", read.join(" | ")));
            for row in rows {
                lines.push(&format!("{} | {}", row["tick"], values(row).join(" | ")));
            }
            lines.finish("Read less often with every.")
        }
    }
}

/// How a test that plays in a scene went.
pub(super) fn end_of_test(test: &Value) -> String {
    let at = test["at"]["file"].as_str().map(|file| format!(" at {file}:{}", test["at"]["line"])).unwrap_or_default();
    let why = test["reason"].as_str().map(|why| format!(": {why}")).unwrap_or_default();
    format!("The test {}{at}{why}.", test["result"].as_str().unwrap_or("is over"))
}

fn line_of(line: &Line) -> String {
    format!("tick {}{}: {}", line.tick, if line.wrong { ", error" } else { "" }, short(&line.text, LONGEST_VALUE))
}

/// What the game said that no answer had yet.
pub(super) fn new_lines(known: &mut Known) -> String {
    let new = std::mem::take(&mut known.new);
    if new == 0 {
        return String::new();
    }
    let shown = known.lines.iter().skip(known.lines.len() - new.min(NEW_LINES)).map(line_of).collect::<Vec<_>>().join("\n");
    let more = if new > NEW_LINES { format!("\n{} lines before them, log shows them.", new - NEW_LINES) } else { String::new() };
    format!("\nThe game said:\n{shown}{more}")
}

/// What was wrong when the game began, such as a model that isn't there.
fn complaints(known: &Known) -> String {
    let wrong: Vec<String> = known.lines.iter().filter(|line| line.wrong).take(8).map(line_of).collect();
    if wrong.is_empty() { String::new() } else { format!("\nThe game complained:\n{}", wrong.join("\n")) }
}

/// What isn't in the frame that a game has drawn.
fn missing(told: &Value, was_complete: bool) -> String {
    let Some(missing) = told["frames"][0]["missing"].as_str() else { return String::new() };
    let more = if was_complete { "" } else { " complete waits for it." };
    format!("\nNot in this frame: {missing}.{more}")
}

fn lines_of(known: &Known, asked: &Log) -> String {
    // The game tells only what it says and what it complains about, so a warning is one of the latter.
    let fits = |line: &&Line| line.tick >= asked.since_tick.unwrap_or(0) && (asked.level == Level::All || line.wrong);
    let all: Vec<&Line> = known.lines.iter().filter(fits).collect();
    if all.is_empty() {
        return "It said nothing.".to_owned();
    }
    let limit = asked.limit.unwrap_or(40).max(1);
    let shown: Vec<String> = all.iter().skip(all.len().saturating_sub(limit)).map(|line| line_of(line)).collect();
    let before = all.len() - shown.len();
    let head = if before > 0 || known.left_out > 0 { format!("... {} older lines. Give limit or since_tick.\n", before as u64 + known.left_out) } else { String::new() };
    head + &shown.join("\n")
}

fn times_of(times: &Value) -> String {
    let three = |of: &Value| format!("{:.2} ms, 99 of 100 below {:.2} ms, slowest {:.2} ms", of["median"].as_f64().unwrap_or(0.0), of["p99"].as_f64().unwrap_or(0.0), of["max"].as_f64().unwrap_or(0.0));
    let mut said = match &times["gpuMs"] {
        Value::Null => "This GPU tells no times.".to_owned(),
        gpu => format!("GPU {}", three(gpu)),
    };
    let _ = write!(said, "\nCPU {}, to draw it without the scripts", three(&times["cpuMs"]));
    let steps = times["steps"].as_array().into_iter().flatten().filter(|step| step[1].as_f64().unwrap_or(0.0) >= 0.005);
    let steps: Vec<String> = steps.map(|step| format!("{} {:.2}", step[0].as_str().unwrap_or_default(), step[1].as_f64().unwrap_or(0.0))).collect();
    if !steps.is_empty() {
        let _ = write!(said, "\nms by pass: {}", steps.join(", "));
    }
    let counts = times["counts"].as_object().into_iter().flatten().filter(|(_, count)| count.as_u64() != Some(0));
    let counts: Vec<String> = counts.map(|(name, count)| format!("{name} {count}")).collect();
    let _ = write!(said, "\n{}{}{} draw calls", counts.join(", "), if counts.is_empty() { "" } else { ", " }, times["drawCalls"]);
    said + "\nOther programs use the same GPU, so compare only what was measured in the same minutes."
}

/// The entities of a running game as a tree. What comes from the scene has its path there, and what the game made has a star.
fn tree(entities: &Value, below: Option<&str>, find: Option<&str>, depth: usize, limit: usize) -> Result<String, String> {
    let all = entities.as_array().map(Vec::as_slice).unwrap_or_default();
    let name = |entity: &Value| entity["name"].as_str().filter(|name| !name.is_empty()).unwrap_or("(no name)").to_owned();
    let numbers: HashMap<u64, usize> = all.iter().enumerate().filter_map(|(at, entity)| Some((entity["entityId"].as_u64()?, at))).collect();
    let above = |at: usize| all[at]["parentId"].as_u64().and_then(|parent| numbers.get(&parent)).copied();
    let mut children = vec![Vec::new(); all.len()];
    let mut roots = Vec::new();
    for at in 0..all.len() {
        match above(at) {
            Some(parent) => children[parent].push(at),
            None => roots.push(at),
        }
    }
    let path = |at: usize| {
        let mut names = vec![name(&all[at])];
        let mut now = at;
        // A list from another program could go in a circle.
        while let Some(parent) = above(now).filter(|_| names.len() < 64) {
            names.push(name(&all[parent]));
            now = parent;
        }
        names.reverse();
        names.join("/")
    };
    let shown = |at: usize| if all[at]["scenePath"].is_null() { "*" } else { "" };
    let mut lines = Lines::new(limit.max(1));
    if let Some(words) = find.map(str::trim).filter(|words| !words.is_empty()) {
        let words = words.to_lowercase();
        let found: Vec<usize> = (0..all.len()).filter(|at| name(&all[*at]).to_lowercase().contains(&words)).collect();
        lines.note(&format!("{} of {} entities:", found.len(), all.len()));
        for at in found {
            lines.push(&format!("{}{}", path(at), shown(at)));
        }
        return Ok(lines.finish("Give more of the name."));
    }
    let start = match below {
        None => roots,
        Some(wanted) => {
            let is_it = |at: &usize| all[*at]["scenePath"].as_str() == Some(wanted) || path(*at) == wanted || name(&all[*at]) == wanted;
            vec![(0..all.len()).find(is_it).ok_or_else(|| format!("No entity {wanted} is in the game now. find looks for a part of a name."))?]
        }
    };
    if below.is_none() {
        lines.note(&format!("{} entities, those with a star were made by the game:", all.len()));
    }
    let mut waiting: Vec<(usize, usize)> = start.into_iter().rev().map(|at| (at, 0)).collect();
    while let Some((at, deep)) = waiting.pop() {
        let inside = children[at].len();
        let hidden = if deep + 1 >= depth.max(1) && inside > 0 { format!(" ({inside} inside)") } else { String::new() };
        lines.push(&format!("{}{}{}{hidden}", "  ".repeat(deep), name(&all[at]), shown(at)));
        if hidden.is_empty() {
            waiting.extend(children[at].iter().rev().map(|child| (*child, deep + 1)));
        }
    }
    Ok(lines.finish("Give entity, find or a larger limit."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_scene_takes_precedence_over_the_entry_scene() {
        use super::super::host::Host;
        use crate::app::{HexApp, LaunchOptions};

        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        std::fs::write(root.join("project.hor"), "project {\n    entry_scene: \"Entry.scene.hor\",\n}\n").unwrap();
        let entry = root.join("Entry.scene.hor");
        let open = root.join("Second.Scene.hor");
        std::fs::write(&entry, "scene 2d\n").unwrap();
        std::fs::write(&open, "scene 2d\n").unwrap();

        let mut hex = HexApp::new(LaunchOptions { no_ai: true, ..Default::default() });
        hex.test_data_dir = Some(root.join("data"));
        hex.build_ui();
        hex.open_file_at(open.clone(), None, None);

        let (host, jobs) = Host::new();
        host.is_open(vec![root.to_path_buf()], true, &Default::default(), Default::default());
        let desk = Desk { host, chat: None };
        let resolved = std::thread::spawn(move || {
            [desk.scene_to_play(None), desk.scene_to_play(Some("Entry.scene.hor"))].map(|result| result.unwrap().1)
        });
        for job in jobs {
            job(&mut hex);
        }
        assert_eq!(resolved.join().unwrap(), [open, entry].map(|path| horizon_agent::place::real(&path).unwrap()));
    }

    fn known(lines: &[(u64, bool, &str)]) -> Known {
        let mut known = Known::default();
        let lines: Vec<Value> = lines.iter().map(|(tick, wrong, text)| json!({ "tick": tick, "wrong": wrong, "text": text })).collect();
        known.take(&json!({ "tick": 90, "ticksPerSecond": 60, "log": lines }));
        known
    }

    #[test]
    fn one_row_is_a_list_and_several_are_a_table() {
        let read = ["scene.A.position".to_owned(), "scene.B.open".to_owned()];
        let row = |tick: u64| json!({ "tick": tick, "values": ["(1, 2, 3)", { "error": "there is no B" }] });
        assert_eq!(table(&read, &json!([row(3)])), "\nscene.A.position = (1, 2, 3)\nscene.B.open = can't be read, there is no B");
        let said = table(&read, &json!([row(3), row(6)]));
        assert!(said.starts_with("\ntick | scene.A.position | scene.B.open\n3 | (1, 2, 3) | can't"), "{said}");
        assert_eq!(table(&read, &Value::Null), "");
    }

    /// A game that stands at `tick`, stops at `stops` and says how many ticks it was asked for each time.
    fn goes(asked: Run, stops: u32) -> (Value, Vec<u32>) {
        let (mut tick, mut parts) = (100_u32, Vec::new());
        let run = |run: Run| {
            assert_eq!(run.refuses(), None);
            parts.push(run.ticks);
            let ticks = run.ticks.min(stops - tick);
            let row = |tick: u32| json!({ "tick": tick, "values": [tick.to_string()] });
            let rows: Vec<Value> = match run.every {
                Some(every) => (0..=ticks).filter(|done| done % every == 0 || *done == ticks).map(|done| row(tick + done)).collect(),
                None => vec![row(tick + ticks)],
            };
            tick += ticks;
            Ok(json!({ "tick": tick, "ticks": ticks, "rows": rows, "stopped": (ticks < run.ticks).then_some("until") }))
        };
        let told = in_parts(&asked, run, || false).expect("a run");
        (told, parts)
    }

    #[test]
    fn a_long_run_is_asked_for_in_parts_and_told_as_one() {
        let ticks = |told: &Value| told["rows"].as_array().expect("rows").iter().map(|row| row["tick"].as_u64().expect("a tick")).collect::<Vec<_>>();
        let (told, parts) = goes(Run { ticks: 40_000, ..Run::default() }, u32::MAX);
        assert_eq!((parts.iter().sum::<u32>(), told["ticks"].as_u64(), ticks(&told)), (40_000, Some(40_000), vec![40_100]));
        assert!(parts.len() > 1 && told["stopped"].is_null());
        // No row twice where two parts meet, and none that nobody asked for.
        for every in [1000, 7, 3599, 20_000] {
            let (told, _) = goes(Run { ticks: 40_000, every: Some(every), ..Run::default() }, u32::MAX);
            let wanted: Vec<u64> = (0..=40_000).filter(|done| done % u64::from(every) == 0 || *done == 40_000).map(|done| 100 + done).collect();
            assert_eq!(ticks(&told), wanted, "{every}");
        }
        let (told, parts) = goes(Run { ticks: 40_000, until: Some("x".into()), ..Run::default() }, 5_000);
        assert_eq!((told["ticks"].as_u64(), told["stopped"].as_str(), parts.len()), (Some(4_900), Some("until"), 2));
        assert_eq!(goes(Run::default(), u32::MAX).1, [0], "a run without ticks reads values");
        assert!(in_parts(&Run { ticks: 50_000, every: Some(40_000), ..Run::default() }, |_| panic!("it runs"), || false).is_err());
    }

    #[test]
    fn a_run_that_takes_too_long_says_how_far_it_came() {
        let told = in_parts(&Run { ticks: 40_000, ..Run::default() }, |run| Ok(json!({ "ticks": run.ticks })), || true).expect("a run");
        assert_eq!((told["ticks"].as_u64(), told["stopped"].as_str()), (Some(u64::from(PART)), Some("long_enough")));
        let told = in_parts(&Run { ticks: 60, ..Run::default() }, |run| Ok(json!({ "ticks": run.ticks })), || true).expect("a run");
        assert!(told["stopped"].is_null(), "it was over anyway");
    }

    #[test]
    fn the_log_says_what_is_new_and_how_to_get_the_rest() {
        let mut known = known(&[(1, false, "one"), (5, true, "two"), (9, false, "three")]);
        known.new = 2;
        assert_eq!(new_lines(&mut known), "\nThe game said:\ntick 5, error: two\ntick 9: three");
        assert_eq!(new_lines(&mut known), "", "each is said once");
        let said = |asked: Value| lines_of(&known, &serde_json::from_value(asked).expect("a log"));
        assert_eq!(said(json!({ "since_tick": 5 })), "tick 5, error: two\ntick 9: three");
        assert_eq!(said(json!({ "level": "error" })), "tick 5, error: two");
        assert_eq!(said(json!({ "limit": 1 })), "... 2 older lines. Give limit or since_tick.\ntick 9: three");
        assert_eq!(said(json!({ "since_tick": 10 })), "It said nothing.");
        assert_eq!(moment(&known), "tick 90, 1.5 s");
        assert_eq!(complaints(&known), "\nThe game complained:\ntick 5, error: two");
    }

    #[test]
    fn a_running_game_is_a_tree_with_a_star_at_what_it_made() {
        let entity = |id: u64, name: &str, parent: Option<u64>, scene: Option<&str>| json!({ "entityId": id, "name": name, "parentId": parent, "scenePath": scene });
        let all = json!([entity(1, "Yard", None, Some("Yard")), entity(2, "Lamp", Some(1), Some("Yard/Lamp")), entity(3, "Bulb", Some(2), Some("Yard/Lamp/Bulb")), entity(4, "Spark", None, None)]);
        let said = |below: Option<&str>, find: Option<&str>, depth: usize| tree(&all, below, find, depth, 80);
        assert_eq!(said(None, None, 2).expect("a tree"), "4 entities, those with a star were made by the game:\nYard\n  Lamp (1 inside)\nSpark*");
        assert_eq!(said(Some("Yard/Lamp"), None, 3).expect("a tree"), "Lamp\n  Bulb");
        assert_eq!(said(None, Some("bul"), 1).expect("found"), "1 of 4 entities:\nYard/Lamp/Bulb");
        assert!(said(Some("Door"), None, 1).expect_err("none").contains("find looks"));
        assert!(tree(&all, None, None, 5, 2).expect("cut").ends_with("... 2 more. Give entity, find or a larger limit."));
    }

    #[test]
    fn inputs_come_one_by_one_and_say_how_long_they_were_held() {
        let press = |key: &str, at: u32, lasts: Option<u32>| Press { at, lasts, key: Some(key.to_owned()), ..Press::default() };
        let mut events = vec![press("Right", 0, Some(20)), press("Space", 5, None), Press { click_on: Some("Undo".to_owned()), ..Press::default() }];
        assert_eq!(one_by_one(&mut events, 10), [30, 46, 57]);
        assert_eq!(events.iter().map(|event| event.at).collect::<Vec<_>>(), [0, 35, 46]);
        assert_eq!(held_for(&events, 57), "\nHeld and let go again: Right for 20 ticks, Space for 1 tick.");
        assert_eq!(held_for(&events, 12), "\nHeld and let go again: Right for 12 of 20 ticks, Space not at all, the game stopped before it.");
        assert_eq!(held_for(&events[2..], 57), "");
    }

    #[test]
    fn times_say_what_takes_longest() {
        let three = json!({ "median": 4.0, "p99": 5.5, "max": 6.0 });
        let said = times_of(&json!({ "gpuMs": three, "cpuMs": three, "steps": [["shadows", 2.0], ["sky", 0.001]], "counts": { "clusters": 1200, "none": 0 }, "drawCalls": 7 }));
        assert!(said.starts_with("GPU 4.00 ms, 99 of 100 below 5.50 ms, slowest 6.00 ms\nCPU"), "{said}");
        assert!(said.contains("\nms by pass: shadows 2.00\nclusters 1200, 7 draw calls\n"), "{said}");
        assert_eq!(wide(961), [960, 540]);
    }

    #[test]
    fn a_film_has_at_most_as_many_frames_as_were_asked_for() {
        for ticks in 1..400_u32 {
            for frames in 2..MOST_FRAMES {
                let every = ticks.div_ceil(frames - 1);
                let count = ticks / every + 1 + u32::from(!ticks.is_multiple_of(every));
                assert!(count <= frames, "{ticks} ticks, {frames} frames");
            }
        }
    }
}
