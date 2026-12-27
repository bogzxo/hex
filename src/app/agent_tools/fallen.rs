//! Games whose program ended in the middle of a run: what is left of one, and whether it ends again when it is played again.
//!
//! A script that fails only stops the game, which can still be asked everything (`past.rs`). When the program itself ends, there
//! is nobody left to ask. What stays is a file with what was pressed, which the player writes while it runs, and its last words.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::Arc;

use horizon::bridge::drive::{Film, MOST_TICKS, Run};
use horizon_agent::Cancel;
use horizon_agent::answer::short;
use serde_json::Value;

use super::desk::Desk;
use super::game::Game;
use super::past::{NOT_REPAIRED, PASSED};
use super::play::{Slot, end_of_test, moment, wide};

/// Ticks that are played after the one that the program ended in.
const AFTERWARDS: u64 = 120;
/// The last ticks are drawn too, because a program may have ended while it drew. So many lie between two frames.
const DRAWN: u32 = 180;
const BETWEEN: u32 = 6;
/// The player writes how far it is at least this often.
const HEARD_EVERY: u64 = 60;
/// Lines about what was pressed.
const MOST_PRESSED: usize = 24;

/// Where the player keeps what the person presses, until the next run. The folder keeps itself out of Git.
pub(in crate::app) fn inputs_of(root: &Path) -> std::io::Result<PathBuf> {
    let folder = root.join(".hex").join("cache").join("last_run");
    std::fs::create_dir_all(&folder)?;
    let ignored = folder.join(".gitignore");
    if !ignored.exists() {
        std::fs::write(ignored, "*\n")?;
    }
    Ok(folder.join("inputs.jsonl"))
}

#[derive(Debug, Clone)]
pub(in crate::app) struct Fallen {
    pub(super) root: PathBuf,
    /// Nothing where the file says it.
    pub(super) scene: Option<PathBuf>,
    pub(super) test: Option<String>,
    pub(super) inputs: PathBuf,
    /// Holds that file, for the game of an agent.
    pub(super) folder: Option<Arc<tempfile::TempDir>>,
    /// What it wrote last beside the bridge.
    pub(super) said: Vec<String>,
    /// How it ended, such as `exit code: 0xc0000005`.
    pub(super) ended: String,
}

/// What the file of inputs says about the whole run.
#[derive(Debug, PartialEq, Eq)]
struct Came {
    scene: String,
    /// The last tick that it wrote something for.
    tick: u64,
    /// It had no room for more.
    is_full: bool,
}

fn lines_of(text: &str) -> impl Iterator<Item = Value> {
    // The last line may be cut off.
    text.lines().skip(1).map_while(|line| serde_json::from_str(line).ok())
}

fn came_to(text: &str) -> Option<Came> {
    let head: Value = serde_json::from_str(text.lines().next()?).ok()?;
    let last = lines_of(text).last().unwrap_or_default();
    Some(Came { scene: head["scene"].as_str()?.to_owned(), tick: last["tick"].as_u64().unwrap_or(0), is_full: last["full"] == true })
}

/// What was pressed from a tick on, a line for each tick in which that changed.
fn pressed_since(text: &str, from: u64) -> String {
    let mut told = Vec::new();
    let mut held: Vec<String> = Vec::new();
    for line in lines_of(text) {
        let tick = line["tick"].as_u64().unwrap_or(0);
        let mut now = held.clone();
        if line["all"] == true {
            now.clear();
        }
        for action in line["actions"].as_array().into_iter().flatten() {
            let (Some(name), Some(axis)) = (action[0].as_str(), action[1].as_f64()) else { continue };
            // Where the mouse is matters only when something is pressed there.
            if ["look_x", "look_y", "pointer_x", "pointer_y"].contains(&name) {
                continue;
            }
            now.retain(|one| one.split(' ').next() != Some(name));
            if action[2] == true || axis.abs() > 0.05 {
                now.push(if axis == 1.0 { name.to_owned() } else { format!("{name} {axis:.1}") });
            }
        }
        let mut news = if now == held { Vec::new() } else { vec![if now.is_empty() { "nothing".to_owned() } else { now.join(", ") }] };
        held = now;
        news.extend(line["said"].as_array().into_iter().flatten().filter_map(|said| Some(format!("{} in the layout", said[0].as_str()?))));
        news.extend(line["button"].as_str().map(|button| format!("the button {button}")));
        if tick >= from && !news.is_empty() {
            told.push(format!("  tick {tick}: {}", news.join(", ")));
        }
    }
    let over = told.len().saturating_sub(MOST_PRESSED);
    let before = if over > 0 { format!("  ({over} changes before)\n") } else { String::new() };
    match told.is_empty() {
        true if held.is_empty() => "Nothing was pressed.".to_owned(),
        true => format!("Held all the time: {}.", held.join(", ")),
        false => format!("Pressed:\n{before}{}", told[over..].join("\n")),
    }
}

impl Fallen {
    pub(in crate::app) fn of_the_person(root: PathBuf, inputs: PathBuf, said: Vec<String>, status: ExitStatus) -> Self {
        Self { root, scene: None, test: None, inputs, folder: None, said, ended: status.to_string() }
    }

    fn whose(&self) -> &'static str {
        if self.folder.is_some() { "Your game" } else { "The person's game" }
    }

    fn text(&self) -> String {
        std::fs::read_to_string(&self.inputs).unwrap_or_default()
    }

    fn last_words(&self) -> String {
        if self.said.is_empty() { " It said nothing about it.".to_owned() } else { format!("\nIt said last:\n{}", self.said.join("\n")) }
    }

    /// Answers `crash` with `read`.
    pub(super) fn told(&self, seconds: f64) -> String {
        let text = self.text();
        let mut said = format!("The program of {} has ended by itself ({}). No script failed, so there is no line and no value of it.", self.whose().to_lowercase(), self.ended);
        match came_to(&text) {
            Some(came) => {
                let _ = write!(said, "\nIt played {} and ended in tick {} or up to a second later.{}", came.scene, came.tick, self.last_words());
                let from = came.tick.saturating_sub((seconds * 60.0) as u64);
                let _ = write!(said, "\n{}", pressed_since(&text, from));
                said.push_str("\nMend what may be the reason, then call crash with try_again. It plays the same inputs from the start and says whether the program ends again.");
            }
            None => {
                let _ = write!(said, " It ended before its first tick.{}", self.last_words());
            }
        }
        said
    }
}

impl Desk {
    /// The game that ended by itself and that nothing has replaced since then: the chat's own, or else the person's.
    pub(super) fn fallen(&self, slot: &mut Slot) -> Result<Option<Fallen>, String> {
        slot.forget_gone();
        if slot.played.is_some() || slot.fell.is_some() {
            return Ok(slot.fell.clone());
        }
        self.host.in_window(|hex| hex.engine_fallen())
    }

    /// Plays the same inputs once more, in a game of the chat's own and with everything as it is now.
    pub(super) fn play_fallen(&self, slot: &mut Slot, fell: &Fallen, cancel: &Cancel) -> Result<String, String> {
        let came = came_to(&fell.text()).ok_or("It ended before its first tick, so there is nothing to play again. play with start shows whether it starts now.")?;
        let scene = fell.scene.clone().unwrap_or_else(|| fell.root.join(&came.scene));
        // The file may be written anew while this one plays.
        let copy = tempfile::NamedTempFile::new().map_err(|why| why.to_string())?;
        std::fs::copy(&fell.inputs, copy.path()).map_err(|why| format!("What was pressed can't be read: {why}"))?;
        slot.end_game();
        let game = slot.played.insert(Game::start(self, &fell.root, &scene, fell.test.as_deref(), Some(copy.path()), cancel)?);
        let to = came.tick + HEARD_EVERY + AFTERWARDS;
        let drawn = u64::from(DRAWN).min(to);
        let mut gone = 0;
        let played = loop {
            if gone >= to || game.known.fault.is_some() || game.known.test.is_some() {
                break Ok(());
            }
            let (ticks, film) = match (to - drawn).saturating_sub(gone) {
                0 => (to - gone, Some(Film { size: wide(640), every: Some(BETWEEN), ..Film::default() })),
                before => (before.min(u64::from(MOST_TICKS)), None),
            };
            let before = game.known.tick;
            if let Err(why) = game.run(Run { ticks: ticks as u32, ..Run::default() }, film, cancel) {
                break Err(why);
            }
            if game.known.tick == before {
                break Ok(());
            }
            gone += ticks;
        };
        let played = match played {
            Err(why) if game.is_there() => return Err(why),
            played => played.map(|()| (moment(&game.known), game.known.fault.clone(), game.known.test.clone(), game.known.tick)),
        };
        let what = "Played from the start with the same inputs and the files as they are now.";
        match played {
            Err(why) => {
                slot.forget_gone();
                Ok(format!("{what}{NOT_REPAIRED}The program ended again. {why}"))
            }
            Ok((at, Some(fault), ..)) => Ok(format!("{what}{NOT_REPAIRED}The program goes on, but a script fails, at {at}: {}. crash with read says more.", short(fault["message"].as_str().unwrap_or_default(), 400))),
            Ok((at, None, test, tick)) => {
                slot.fell = None;
                let test = test.map(|test| format!(" {}", end_of_test(&test))).unwrap_or_default();
                if tick < came.tick && test.is_empty() {
                    return Ok(format!("{what} NOT SHOWN. It ended by itself at {at}, before tick {}, where the program ended last time.", came.tick));
                }
                let short = if came.is_full { " What was pressed after that tick was too much to keep, so this isn't the whole run." } else { "" };
                Ok(format!(
                    "{what}{PASSED}The program ended in tick {} last time, and now it goes well there and after it.{test} Your game stands at {at}.{short}\nOnly the last {:.0} s were drawn, without a window. How long a thread func took and saved games aren't the same as then, so if nothing was changed that explains it, the reason may be one of these.",
                    came.tick,
                    f64::from(DRAWN) / 60.0
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = concat!(
        r#"{"seed":7,"scene":"scenes/Main.scene.hor"}"#, "\n",
        r#"{"tick":0,"actions":[["move_x",0.0,false,false],["jump",0.0,false,false],["pointer_x",0.4,false,false]],"all":true}"#, "\n",
        r#"{"tick":30,"actions":[["move_x",1.0,true,true]]}"#, "\n",
        r#"{"tick":31,"actions":[["move_x",1.0,true,false]]}"#, "\n",
        r#"{"tick":91}"#, "\n",
        r#"{"tick":100,"actions":[["jump",0.5,true,true]],"said":[["play",null]]}"#, "\n",
        r#"{"tick":120,"actions":[["move_x",0.0,false,false],["jump",0.0,false,false]]}"#, "\n",
        r#"{"tick":130,"act"#
    );

    #[test]
    fn the_file_says_how_far_the_game_came_and_what_was_pressed() {
        assert_eq!(came_to(FILE), Some(Came { scene: "scenes/Main.scene.hor".to_owned(), tick: 120, is_full: false }));
        assert_eq!(pressed_since(FILE, 60), "Pressed:\n  tick 100: move_x, jump 0.5, play in the layout\n  tick 120: nothing");
        assert_eq!(pressed_since(FILE, 125), "Nothing was pressed.");
        assert!(came_to("").is_none());
    }

    #[test]
    fn a_game_of_the_person_says_where_it_ended() {
        let folder = tempfile::tempdir().expect("a folder");
        let inputs = inputs_of(folder.path()).expect("a place");
        assert!(inputs.with_file_name(".gitignore").is_file());
        std::fs::write(&inputs, FILE).expect("written");
        let fell = Fallen { root: folder.path().to_path_buf(), scene: None, test: None, inputs, folder: None, said: vec!["it hurts".to_owned()], ended: "exit code: 101".to_owned() };
        let told = fell.told(1.0);
        assert!(told.contains("the person's game has ended by itself (exit code: 101)") && told.contains("in tick 120") && told.contains("it hurts"), "{told}");
        std::fs::remove_file(&fell.inputs).expect("gone");
        assert!(fell.told(1.0).contains("before its first tick"));
    }
}
