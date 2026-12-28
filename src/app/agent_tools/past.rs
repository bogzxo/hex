//! `time_travel` and `crash`: what a game was, why it became what it is, and whether a repair holds.
//!
//! The history belongs to the engine. Questions about it change nothing, so they may be asked of the person's game as well.
//! Going back in it is something else, and there only happens while it stands still.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use horizon::bridge::drive::{Film, Run};
use horizon_agent::answer::{Lines, short};
use horizon_agent::{Answer, Cancel, Change, NewText, Part, Project as _, code};
use serde::Deserialize;
use serde_json::{Value, json};

use super::desk::Desk;
use super::game::{ENDED, Game};
use super::play::{NO_GAME, Which, held, moment, new_lines, table, wide};
use crate::app::engine_mode::script_name;

/// Ticks that a game goes on for after a crash that didn't come again.
const AFTERWARDS: u64 = 60;
const MOST_WRITES: usize = 6;
const LONGEST_VALUE: usize = 200;
/// Places of a trail that are shown.
const PLACES: usize = 24;

/// So long a game may take to go on after its script was repaired.
const TO_GO_ON: Duration = Duration::from_secs(4);
/// What the game says when it is asked for another tick while it stands in one.
const IN_A_TICK: &str = "stopped in the middle of a tick";

/// Hex finds this and the next words again in these answers, to know how a repair went. An answer begins like this while the
/// person's debugger still holds their game.
pub(super) const HELD: &str = "The person's debugger holds their game where a script failed";
pub(super) const NO_FAULT: &str = "No script has failed in it.";
pub(super) const GOES_ON: &str = "The game goes on since then with other scripts.";
pub(super) const PASSED: &str = " PASSED. ";
pub(super) const NOT_REPAIRED: &str = " NOT REPAIRED. ";
pub(super) const AFTER_A_REPAIR: &str = "Repair the script, then call crash with try_again. It plays the same inputs with your repair.";
/// Said about an entity whose place says nothing, such as one that only has a script.
const NOT_ITS_PLACE: &str = "Values of its components and scripts come with read, here at each tick you go to, or with play and every for many ticks.";
const NO_MORE_TRIES: &str = "That was the last of three tries. Say what you know about the reason, and end your turn.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Go {
    Status,
    To,
    Back,
    Forward,
    WhoChanged,
    Trail,
    Replay,
    Save,
    Load,
    States,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Travel {
    #[serde(rename = "do")]
    pub(super) what: Go,
    pub(super) tick: Option<u64>,
    pub(super) ticks: Option<u64>,
    entity: Option<String>,
    pub(super) expression: Option<String>,
    name: Option<String>,
    /// Values as they are where it stands afterwards.
    #[serde(default)]
    pub(super) read: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum About {
    #[default]
    Read,
    TryAgain,
    MakeTest,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Crash {
    #[serde(rename = "do")]
    what: About,
    seconds_before: Option<f64>,
    name: Option<String>,
}

/// A name that a call needs.
fn given<'a>(value: Option<&'a str>, name: &str, what: &str) -> Result<&'a str, String> {
    value.map(str::trim).filter(|value| !value.is_empty()).ok_or_else(|| format!("{what} needs {name}."))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

impl Desk {
    /// Where a script is that the engine names, and what the line says now.
    fn line_at(&self, game: &Game, place: &Value) -> String {
        let path = game.root.join(text(place, "path"));
        let line = place["line"].as_u64().unwrap_or(0);
        let shown = if path.is_file() { self.folders().show(&path) } else { text(place, "path").to_owned() };
        let says = self.text(&path).ok().and_then(|text| Some(text.lines().nth(usize::try_from(line).ok()?.checked_sub(1)?)?.trim().to_owned()));
        let says = says.filter(|says| !says.is_empty()).map(|says| format!(": {}", short(&says, 160))).unwrap_or_default();
        let function = match text(place, "function") {
            "" => String::new(),
            function => format!(" in {function}"),
        };
        format!("{shown}:{line}{function}{says}")
    }

    /// Answers `time_travel`.
    pub(super) fn time_travel(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Travel = code::arguments(asked)?;
        if let Some(said) = self.in_program(cancel, |hand| hand.travels(&asked))? {
            return Ok(said);
        }
        let goes = matches!(asked.what, Go::To | Go::Back | Go::Forward | Go::Load);
        // Nobody wants a new game to ask about its past.
        let ((said, new), game) = self.with_game(Which::Any, cancel, |game| {
            if goes && game.known.running {
                if !game.is_own() {
                    return Err("The person's game is running, and nobody takes them back in time while they play. play with pause stops it.".to_owned());
                }
                game.travel("pause", Value::Null, cancel)?;
            }
            let said = self.travel_in(game, &asked, cancel)?;
            // Where it stands now, with its fault.
            let told = game.run(Run { read: asked.read.clone(), ..Run::default() }, None, cancel)?.0;
            let said = match goes {
                true => format!("{}{said}", self.told(game, &told)),
                false => said,
            };
            let said = said + &table(&asked.read, &told["rows"]);
            Ok((said, new_lines(&mut game.known)))
        })?;
        Ok(format!("{game}: {said}{new}"))
    }

    fn travel_in(&self, game: &mut Game, asked: &Travel, cancel: &Cancel) -> Result<String, String> {
        let now = game.known.tick;
        let rate = if game.known.rate > 0.0 { game.known.rate } else { 60.0 };
        let entity = || given(asked.entity.as_deref(), "entity", "trail and replay");
        Ok(match asked.what {
            Go::Status => {
                let status = game.travel("status", Value::Null, cancel)?;
                status_of(&status, rate)
            }
            Go::To | Go::Back | Go::Forward => {
                let tick = match asked.what {
                    Go::To => asked.tick.ok_or("to needs tick.")?,
                    Go::Back => now.saturating_sub(asked.ticks.unwrap_or(1)),
                    _ => now + asked.ticks.unwrap_or(1),
                };
                let status = game.travel("status", Value::Null, cancel)?;
                if let Some([first, last]) = range_of(&status).filter(|[first, last]| !(*first..=*last).contains(&tick)) {
                    return Err(format!("Tick {tick} isn't in the history, which goes from {first} to {last}. play with run makes new ticks."));
                }
                game.travel("rewind_to_tick", json!({ "tick": tick }), cancel)?;
                " play with run goes on from here and forgets what came after it.".to_owned()
            }
            Go::WhoChanged => {
                let expression = given(asked.expression.as_deref(), "expression", "who_changed")?;
                let told = game.travel("last_change", json!({ "expression": expression, "tick": asked.tick }), cancel)?;
                self.change_of(game, expression, &told, now, rate)
            }
            Go::Trail => {
                let told = game.travel("entity_trail", json!({ "entity": entity()? }), cancel)?;
                let trail: Vec<Value> = told["trail"].as_array().cloned().unwrap_or_default();
                let asked = asked.ticks.map(|ticks| now.saturating_sub(ticks));
                let trail: Vec<&Value> = trail.iter().filter(|pose| pose["tick"].as_u64() >= asked).collect();
                if trail.is_empty() {
                    return Err("The history has no place of it. Give the path of an entity, as scene_read with running shows it.".to_owned());
                }
                format!("{}\n{}", entity()?, places_of(&trail))
            }
            Go::Replay => {
                let entity = entity()?;
                let from = asked.tick.or_else(|| Some(now.saturating_sub(asked.ticks?))).ok_or("replay needs the tick it begins at, or ticks before now.")?;
                let told = game.travel("preview_replay", json!({ "entity": entity, "tick": from }), cancel)?;
                self.difference_of(game, entity, &told)
            }
            Go::Save => {
                let name = given(asked.name.as_deref(), "name", "save")?;
                let told = game.travel("save_state", json!({ "name": name }), cancel)?;
                format!("{name} is saved{}. load takes the game back to it, also after it was started anew.", if told["comesLater"] == true { " as soon as the tick is over" } else { "" })
            }
            Go::Load => {
                let name = given(asked.name.as_deref(), "name", "load")?;
                let told = game.travel("load_state", json!({ "name": name }), cancel)?;
                match told["note"].as_str() {
                    Some(note) => format!(" It is {name} now. {note}"),
                    None => format!(" It is {name} now."),
                }
            }
            Go::States => states_of(&game.travel("states", Value::Null, cancel)?, rate),
        })
    }

    fn change_of(&self, game: &Game, expression: &str, told: &Value, now: u64, rate: f64) -> String {
        let change = &told["change"];
        let Some(tick) = change["tick"].as_u64() else {
            let since = range_of(&told["status"]).map(|[first, _]| format!(" since tick {first}, where the history begins")).unwrap_or_default();
            return format!("{expression} hasn't changed{since}.");
        };
        let value = |of: &Value, key: &str| short(text(of, key), LONGEST_VALUE);
        let ago = now.saturating_sub(tick);
        let ago = if ago == 0 { "the present one".to_owned() } else { format!("{ago} before now, {:.2} s", ago as f64 / rate) };
        let mut said = format!("{expression} went from {} to {} in tick {tick}, {ago}.", value(change, "before"), value(change, "after"));
        let writes = change["writes"].as_array().map(Vec::as_slice).unwrap_or_default();
        if writes.is_empty() {
            said.push_str("\nNo script wrote it in that tick. The engine did, such as physics, an animation or a parent that moved.");
        }
        for write in writes.iter().rev().take(MOST_WRITES) {
            let places = write["places"].as_array().map(Vec::as_slice).unwrap_or_default();
            let first = places.first().map_or_else(|| "code of the engine".to_owned(), |place| self.line_at(game, place));
            let _ = write!(said, "\n{first}\n  {} became {}", value(write, "before"), value(write, "after"));
            for caller in places.iter().skip(1) {
                let _ = write!(said, "\n  called from {}", self.line_at(game, caller));
            }
        }
        if writes.len() > MOST_WRITES {
            let _ = write!(said, "\n{} earlier writes in the same tick.", writes.len() - MOST_WRITES);
        }
        let _ = write!(said, "\nwho_changed with tick {} finds the change before it.", tick.saturating_sub(1));
        said
    }

    fn difference_of(&self, game: &Game, entity: &str, told: &Value) -> String {
        let poses = |key: &str| told[key].as_array().cloned().unwrap_or_default();
        let (before, after) = (poses("before"), poses("after"));
        let (from, to) = (told["fromTick"].as_u64().unwrap_or(0), told["toTick"].as_u64().unwrap_or(0));
        let at = |tick: &Value| before.iter().find(|pose| pose["tick"] == *tick);
        let apart = after.iter().find_map(|pose| {
            let was = at(&pose["tick"])?;
            (apart(was, pose) > 0.001).then_some((was, pose))
        });
        let mut said = format!("Played from tick {from} to {to} again with the same inputs and your present scripts. Nothing in the game has changed by it.");
        match apart {
            None if after.is_empty() => said.push_str("\nThere is no place to compare."),
            None => {
                let _ = write!(said, "\n{entity} takes exactly the same way.");
            }
            Some((was, is)) => {
                let _ = write!(said, "\n{entity} is somewhere else from tick {} on: {} before, {} now.", is["tick"], place_of(was), place_of(is));
                if let (Some(was), Some(is)) = (before.last(), after.last()) {
                    let _ = write!(said, "\nAt the end, in tick {}: {} before, {} now.", is["tick"], place_of(was), place_of(is));
                }
            }
        }
        if !told["fault"].is_null() {
            let _ = write!(said, "\nA script fails now in tick {}: {}: {}", told["fault"]["tick"], self.line_at(game, &told["fault"]), text(&told["fault"], "message"));
        }
        said
    }

    /// Answers `crash`. A chat that repairs the person's game has only so many tries.
    pub(super) fn crash(&self, asked: Value, cancel: &Cancel) -> Answer {
        let chat = self.chat.filter(|_| asked["do"] == "try_again");
        if let Some(chat) = chat
            && self.host.in_window(move |hex| hex.agentic_tries_left(chat)) == Ok(Some(0))
        {
            return Answer::error(NO_MORE_TRIES);
        }
        let mut answer = self.answer_crash(asked, cancel);
        let said = answer.said();
        let holds = said.contains(PASSED) && !said.contains(NOT_REPAIRED);
        if let Some(chat) = chat.filter(|_| !answer.failed && (holds || said.contains(NOT_REPAIRED)))
            && self.host.in_window(move |hex| hex.agentic_tried(chat, holds)) == Ok(Some(0))
            && !holds
        {
            answer.parts.push(Part::Text(NO_MORE_TRIES.to_owned()));
        }
        answer
    }

    fn answer_crash(&self, asked: Value, cancel: &Cancel) -> Answer {
        let answer = || -> Result<Answer, String> {
            let asked: Crash = code::arguments(asked)?;
            let of_a_program = match asked.what {
                About::TryAgain => self.program_again(cancel)?,
                what => self.in_program(cancel, |hand| hand.fell(what))?,
            };
            if let Some(said) = of_a_program {
                return Ok(Answer::text(said));
            }
            let seconds = asked.seconds_before.unwrap_or(3.0).clamp(0.0, 600.0);
            if let Some(said) = self.answer_fallen(asked.what, seconds, cancel)? {
                return Ok(said);
            }
            // The tick isn't over as long as a debugger looks into it, so nothing can be played again yet.
            // A script that was repaired lets the game go on there, a moment after it was saved.
            let is_of_the_person = held(&self.slot()).played.is_none();
            let until = Instant::now() + if asked.what == About::TryAgain { TO_GO_ON } else { Duration::ZERO };
            let is_late = || cancel.is_stopped() || Instant::now() >= until;
            loop {
                while is_of_the_person && let Some(fault) = self.host.in_window(|hex| hex.agent_tools_held_fault())? {
                    if asked.what == About::Read {
                        return Ok(Answer::text(fault));
                    }
                    if is_late() {
                        return Err(fault);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                let answer = match asked.what {
                    About::Read => self.read_crash(seconds, cancel),
                    About::TryAgain => self.try_again(seconds, cancel).map(Answer::text),
                    About::MakeTest => self.make_test(asked.name.as_deref(), cancel).map(Answer::text),
                };
                // The game stops a moment before the debugger of Hex hears of it.
                match answer {
                    Err(why) if is_of_the_person && why.contains(IN_A_TICK) && !is_late() => std::thread::sleep(Duration::from_millis(50)),
                    // It ended in the moment since it was looked for above.
                    Err(why) if why.starts_with(ENDED) => return self.answer_fallen(asked.what, seconds, cancel)?.ok_or(why),
                    Err(why) if why == NO_GAME => {
                        return Err("No game runs, neither yours nor the person's, so there is no crash to look at. Bring it about: send_input starts a game of your own and presses what the person says they pressed. If a script fails then, its answer has the place, the values and the inputs.".to_owned());
                    }
                    answer => return answer,
                }
            }
        };
        answer().unwrap_or_else(Answer::error)
    }

    /// Answers `crash` for a game whose program ended by itself, if there is one.
    fn answer_fallen(&self, what: About, seconds: f64, cancel: &Cancel) -> Result<Option<Answer>, String> {
        let slot = self.slot();
        let mut slot = held(&slot);
        let Some(fell) = self.fallen(&mut slot)? else { return Ok(None) };
        let said = match what {
            About::Read => Ok(fell.told(seconds)),
            About::TryAgain => self.play_fallen(&mut slot, &fell, cancel),
            About::MakeTest => Err("The program ended and no script failed. A test of the scripts can't say that it won't happen again. try_again can.".to_owned()),
        };
        said.map(|said| Some(Answer::text(said)))
    }

    fn read_crash(&self, seconds: f64, cancel: &Cancel) -> Result<Answer, String> {
        let ((said, frame), game) = self.with_crashed(cancel, |game| {
            let ticks = (seconds * game.known.rate.max(1.0)).round() as u64;
            let told = game.travel("crash", json!({ "ticks": ticks }), cancel)?;
            let Some(tick) = told["fault"]["tick"].as_u64() else {
                return Ok((format!("{NO_FAULT} It is at {}.{}", moment(&game.known), new_lines(&mut game.known)), None));
            };
            let mut said = self.crash_of(game, &told);
            let lines = game.known.lines.iter().filter(|line| line.tick + ticks >= tick && line.tick <= tick);
            let lines: Vec<String> = lines.map(|line| format!("tick {}{}: {}", line.tick, if line.wrong { ", error" } else { "" }, short(&line.text, LONGEST_VALUE))).collect();
            if !lines.is_empty() {
                let _ = write!(said, "\nWhat it said before:\n{}", lines[lines.len().saturating_sub(12)..].join("\n"));
            }
            game.known.new = 0;
            // The game stands where it failed, so this is the last that was to be seen of it.
            let frame = match told["stands"] == true {
                true => game.run(Run::default(), Some(Film { size: wide(768), ..Film::default() }), cancel).ok().and_then(|(_, frames)| frames.into_iter().next()),
                false => None,
            };
            let _ = write!(said, "\n{AFTER_A_REPAIR}");
            Ok((said, frame))
        })?;
        let answer = Answer::text(format!("{game}: {said}"));
        Ok(frame.iter().fold(answer, |answer, frame| answer.with_image("image/png", frame)))
    }

    pub(super) fn crash_of(&self, game: &Game, told: &Value) -> String {
        let fault = &told["fault"];
        let rate = game.known.rate.max(1.0);
        let whose = told["entity"].as_str().map(|entity| format!(" on {entity}")).unwrap_or_default();
        let tick = fault["tick"].as_u64().unwrap_or(0);
        let mut said = format!("{} of {}{whose} failed in tick {tick}, {:.2} s after the start: {}\n{}", text(fault, "hook"), text(fault, "typeName"), tick as f64 / rate, text(fault, "message"), self.line_at(game, fault));
        if told["stands"] != true {
            let _ = write!(said, "\n{GOES_ON}");
        }
        let stack = told["stack"].as_array().map(Vec::as_slice).unwrap_or_default();
        for (at, stood) in stack.iter().enumerate() {
            if at > 0 || self.line_at(game, stood) != self.line_at(game, fault) {
                let _ = write!(said, "\n{}{}", if at > 0 { "called from " } else { "" }, self.line_at(game, stood));
            }
            let values = stood["values"].as_array().into_iter().flatten();
            for value in values {
                let _ = write!(said, "\n  {} = {}", value[0].as_str().unwrap_or_default(), short(value[1].as_str().unwrap_or_default(), LONGEST_VALUE));
            }
        }
        if let Some(why) = told["why"].as_str() {
            let _ = write!(said, "\nThe values can't be shown: {why}.");
        }
        let _ = write!(said, "\n{}", pressed_of(&told["pressed"], tick));
        said
    }

    /// Whether the repair holds: the ticks before the crash once more, with the scripts as they are now.
    fn try_again(&self, seconds: f64, cancel: &Cancel) -> Result<String, String> {
        let (said, game) = self.with_crashed(cancel, |game| {
            let told = game.travel("crash", json!({ "ticks": 0 }), cancel)?;
            let Some(crashed) = told["fault"]["tick"].as_u64() else {
                return Err("No script has failed in this game, so there is nothing to try again. play and send_input may bring the crash back.".to_owned());
            };
            let sources = self.scripts_now(&game.root)?;
            let first = range_of(&told["status"]).map_or(0, |[first, _]| first);
            let from = crashed.saturating_sub((seconds * game.known.rate.max(1.0)).round() as u64).max(first);
            // The person goes on in their game as it is. Saving the scripts gives them the repair.
            let keeps = game.is_own();
            let told = game.travel("try_again", json!({ "tick": from, "after": AFTERWARDS, "sources": sources, "keeps": keeps }), cancel).map_err(|why| format!("The present scripts can't be tried: {why}"))?;
            if keeps && told["fault"].is_null() {
                game.has_scripts_now(self)?;
            }
            game.run(Run::default(), None, cancel)?;
            Ok(self.tried(game, &told))
        })?;
        Ok(format!("{game}: {said}"))
    }

    fn tried(&self, game: &Game, told: &Value) -> String {
        let (from, crashed, to) = (told["from"].as_u64().unwrap_or(0), told["crashed"].as_u64().unwrap_or(0), told["to"].as_u64().unwrap_or(0));
        let fault = &told["fault"];
        let played = format!("Played from tick {from} on with the same inputs and your present scripts.");
        let Some(tick) = fault["tick"].as_u64() else {
            let own = if game.is_own() { " Your game stands there now." } else { " Nothing in the person's game has changed." };
            return format!("{played}{PASSED}Tick {crashed}, which failed before, goes well, and so do the {} after it.{own}", to.saturating_sub(crashed));
        };
        let how = match tick.cmp(&crashed) {
            std::cmp::Ordering::Less => format!("It fails even earlier than before, in tick {tick} and not in {crashed}"),
            std::cmp::Ordering::Equal => "It fails in the same tick".to_owned(),
            std::cmp::Ordering::Greater => format!("Tick {crashed} goes well now, but it fails in tick {tick}"),
        };
        format!("{played}{NOT_REPAIRED}{how}: {}\n{}", text(fault, "message"), self.line_at(game, fault))
    }

    /// The texts of all scripts of a game as they are now, saved or not.
    fn scripts_now(&self, root: &std::path::Path) -> Result<Vec<Value>, String> {
        let scripts = horizon_agent::files::below(root).into_iter().filter_map(|path| Some((script_name(root, &path)?, path)));
        scripts.map(|(name, path)| Ok(json!({ "path": name, "text": self.text(&path)? }))).collect()
    }

    /// Writes a scene test that presses what was pressed before the crash.
    fn make_test(&self, name: Option<&str>, cancel: &Cancel) -> Result<String, String> {
        let ((source, name, root), _) = self.with_crashed(cancel, |game| {
            let told = game.travel("crash", json!({ "ticks": u64::MAX }), cancel)?;
            let Some(tick) = told["fault"]["tick"].as_u64() else { return Err("No script has failed in this game.".to_owned()) };
            if range_of(&told["status"]).is_none_or(|[first, _]| first > 1) {
                return Err("The history doesn't reach back to the start of the scene any more, and a test begins there. Bring the crash about in a game of your own: play with start, then send_input. Then call make_test.".to_owned());
            }
            let scene = game.scene.file_name().and_then(|name| name.to_str()).and_then(|name| name.strip_suffix(".scene.hor"));
            let scene = scene.filter(|name| name.chars().all(|letter| letter.is_ascii_alphanumeric() || letter == '_')).ok_or("The scene has no name that a test could use.")?;
            let name = sentence(name).unwrap_or_else(|| format!("{} doesn't fail", text(&told["fault"], "typeName")));
            Ok((test_of(&told, &name, scene, tick), name, game.root.clone()))
        })?;
        let (path, before) = self.place_for_tests(&root)?;
        let after = match &before {
            Some(before) if before.contains(&format!("test \"{name}\"")) => return Err(format!("{} has a test \"{name}\" already. Give another sentence.", self.folders().show(&path))),
            Some(before) => format!("{}\n\n{source}", before.trim_end()),
            None => format!("// Crashes that were repaired, played again.\n\n{source}"),
        };
        let changed = self.change(Change::Texts(vec![NewText { path: path.clone(), before, text: after }]))?;
        let saved = if changed.not_saved.is_empty() { "" } else { " The file isn't saved yet." };
        Ok(format!("The test \"{name}\" stands in {}.{saved}\n{source}Run it with run_tests. It is worth something only if it fails without your repair, so try that too.", self.folders().show(&path)))
    }

    /// The file for tests of crashes, beside the other scripts, and what is in it.
    fn place_for_tests(&self, root: &std::path::Path) -> Result<(PathBuf, Option<String>), String> {
        let folder = root.join("scripts");
        let folder = if folder.is_dir() { folder } else { root.to_path_buf() };
        let path = folder.join("CrashTests.hor");
        let before = if path.is_file() { Some(self.text(&path)?) } else { None };
        Ok((path, before))
    }
}

/// The oldest and the newest tick of a history.
fn range_of(status: &Value) -> Option<[u64; 2]> {
    Some([status["range"][0].as_u64()?, status["range"][1].as_u64()?])
}

fn status_of(status: &Value, rate: f64) -> String {
    let tick = status["tick"].as_u64().unwrap_or(0);
    let Some([first, last]) = range_of(status) else { return format!("It is at tick {tick} and keeps no history.") };
    let mut said = format!("It is at tick {tick}{}. The history goes from tick {first} to {last}, {:.1} s.", if status["paused"] == true { " and stands still" } else { "" }, (last - first) as f64 / rate);
    if let Some(at) = status["history"]["differsAt"].as_u64() {
        let _ = write!(said, " Tick {at} doesn't come out the same when it is played again, so something in it depends on more than its inputs.");
    }
    said
}

fn states_of(told: &Value, rate: f64) -> String {
    let states = told["states"].as_array().map(Vec::as_slice).unwrap_or_default();
    if states.is_empty() {
        return "No state is saved. save with a name keeps the present one.".to_owned();
    }
    let mut lines = Lines::new(60);
    lines.note(&format!("{} saved states:", states.len()));
    for state in states {
        let tick = state["tick"].as_u64().unwrap_or(0);
        let wrong = state["why"].as_str().map(|why| format!(", can't be loaded: {why}")).unwrap_or_default();
        lines.push(&format!("{} of {}, tick {tick}, {:.1} s{wrong}", text(state, "name"), text(state, "scene"), tick as f64 / rate));
    }
    lines.finish("")
}

/// Where an entity is, in 3D or in 2D.
fn place_of(pose: &Value) -> String {
    let short = |value: &Value| format!("{:.2}", value.as_f64().unwrap_or(0.0));
    match pose["space"].as_array() {
        Some(space) => format!("({})", space.iter().map(short).collect::<Vec<_>>().join(", ")),
        None => format!("({}, {})", short(&pose["x"]), short(&pose["y"])),
    }
}

fn apart(a: &Value, b: &Value) -> f64 {
    let lanes = |pose: &Value| match pose["space"].as_array() {
        Some(space) => space.iter().map(|lane| lane.as_f64().unwrap_or(0.0)).collect::<Vec<_>>(),
        None => ["x", "y", "rotation"].iter().map(|lane| pose[lane].as_f64().unwrap_or(0.0)).collect(),
    };
    lanes(a).iter().zip(lanes(b)).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)
}

/// A trail, with fewer places when there are many. Where something stands still only its first and last tick are named.
fn places_of(trail: &[&Value]) -> String {
    if let [first, .., last] = trail
        && trail.iter().all(|pose| apart(first, pose) <= 0.001)
    {
        return format!("It never moved, from tick {} to {}: {}. {NOT_ITS_PLACE}", first["tick"], last["tick"], place_of(last));
    }
    let mut turns: Vec<&Value> = Vec::new();
    for (at, pose) in trail.iter().enumerate() {
        let moves = |other: Option<&&Value>| other.is_none_or(|other| apart(other, pose) > 0.001);
        if moves(at.checked_sub(1).and_then(|before| trail.get(before))) || moves(trail.get(at + 1)) {
            turns.push(pose);
        }
    }
    let every = turns.len().div_ceil(PLACES).max(1);
    let last = turns.len().saturating_sub(1);
    let shown = turns.iter().enumerate().filter(|(at, _)| at % every == 0 || *at == last);
    shown.map(|(_, pose)| format!("tick {}: {}", pose["tick"], place_of(pose))).collect::<Vec<_>>().join("\n")
}

/// What was held when, in the ticks before a crash.
fn pressed_of(pressed: &Value, crashed: u64) -> String {
    let pressed = pressed.as_array().map(Vec::as_slice).unwrap_or_default();
    let is_something = |change: &&Value| !change["held"].as_array().is_none_or(Vec::is_empty) || !change["layouts"].is_null();
    if !pressed.iter().any(|change| is_something(&change)) {
        return "Nothing was pressed before it.".to_owned();
    }
    let mut lines = vec!["What was pressed before it:".to_owned()];
    for change in &pressed[pressed.len().saturating_sub(20)..] {
        let tick = change["tick"].as_u64().unwrap_or(0);
        let held = change["held"].as_array().into_iter().flatten().map(|held| match held[1].as_f64() {
            Some(1.0) | None => held[0].as_str().unwrap_or_default().to_owned(),
            Some(value) => format!("{} {value}", held[0].as_str().unwrap_or_default()),
        });
        let mut held: Vec<String> = held.collect();
        held.extend(change["layouts"].as_array().into_iter().flatten().filter_map(|part| Some(format!("{} in the layout", part.as_str()?))));
        let held = if held.is_empty() { "nothing".to_owned() } else { held.join(", ") };
        lines.push(format!("  {} ticks before: {held}", crashed.saturating_sub(tick)));
    }
    lines.join("\n")
}

/// What a test can have as its sentence, if anything was said.
fn sentence(name: Option<&str>) -> Option<String> {
    let words: Vec<&str> = name?.split_whitespace().collect();
    Some(words.join(" ").replace('"', "'").replace('\\', "")).filter(|name| !name.is_empty())
}

/// The source of a scene test that presses the same as before a crash, each in its tick. It is good when nothing fails in it.
fn test_of(told: &Value, name: &str, scene: &str, crashed: u64) -> String {
    let fault = &told["fault"];
    let mut source = format!("// It failed in {}:{}: {}\n@scene(scenes.{scene})\ntest \"{name}\" {{\n", text(fault, "path"), fault["line"], short(&text(fault, "message").replace('\n', " "), 160));
    // The test begins at the end of the first tick, and what it presses is there in the next one.
    let mut now = 2;
    let wait = |source: &mut String, now: &mut u64, tick: u64| {
        if tick > *now {
            let _ = writeln!(source, "    await {}fr;", tick - *now);
            *now = tick;
        }
    };
    let mut held: Vec<(String, f64)> = Vec::new();
    let mut left_out = false;
    for change in told["pressed"].as_array().into_iter().flatten() {
        let next: Vec<(String, f64)> = change["held"].as_array().into_iter().flatten().map(|held| (held[0].as_str().unwrap_or_default().to_owned(), held[1].as_f64().unwrap_or(1.0))).collect();
        left_out |= !change["layouts"].is_null();
        if next == held {
            continue;
        }
        wait(&mut source, &mut now, change["tick"].as_u64().unwrap_or(0));
        for (action, _) in held.iter().filter(|(action, _)| next.iter().all(|(other, _)| other != action)) {
            let _ = writeln!(source, "    input.release({action});");
        }
        for (action, value) in next.iter().filter(|pressed| !held.contains(pressed)) {
            let value = if *value == 1.0 { String::new() } else { format!(", {value:?}") };
            let _ = writeln!(source, "    input.press({action}{value});");
        }
        held = next;
    }
    // A little longer than until the tick that failed.
    wait(&mut source, &mut now, crashed + 30);
    if left_out {
        source.push_str("    // Buttons of a layout were pressed too, which a test can't do yet.\n");
    }
    source.push_str("}\n");
    source
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_presses_in_the_same_ticks_as_the_person_did() {
        let told = json!({
            "fault": { "path": "scripts/Gate.hor", "line": 12, "message": "index 3 is outside of a list of 3" },
            "pressed": [
                { "tick": 10, "held": [["jump", 1.0]] },
                { "tick": 14, "held": [["move_x", -1.0]] },
                { "tick": 20, "held": [] },
            ],
        });
        let source = test_of(&told, "the gate opens", "Yard", 40);
        assert_eq!(
            source,
            "// It failed in scripts/Gate.hor:12: index 3 is outside of a list of 3\n@scene(scenes.Yard)\ntest \"the gate opens\" {\n    await 8fr;\n    input.press(jump);\n    await 4fr;\n    input.release(jump);\n    input.press(move_x, -1.0);\n    await 6fr;\n    input.release(move_x);\n    await 50fr;\n}\n"
        );
        assert_eq!(sentence(Some(" the \"gate\"\n opens\\ ")).as_deref(), Some("the 'gate' opens"));
        assert_eq!((sentence(Some("  ")), sentence(None)), (None, None));
    }

    #[test]
    fn what_was_pressed_is_told_by_how_long_before() {
        let pressed = json!([{ "tick": 90, "held": [["jump", 1.0], ["move_x", 0.5]] }, { "tick": 95, "held": [] }]);
        assert_eq!(pressed_of(&pressed, 100), "What was pressed before it:\n  10 ticks before: jump, move_x 0.5\n  5 ticks before: nothing");
        assert_eq!(pressed_of(&json!([{ "tick": 1, "held": [] }]), 9), "Nothing was pressed before it.");
    }

    #[test]
    fn a_trail_names_where_something_begins_to_move_and_stops() {
        let pose = |tick: u64, x: f64| json!({ "tick": tick, "x": x, "y": 0.0, "rotation": 0.0, "space": null });
        let trail: Vec<Value> = (0..10).map(|tick| pose(tick, 0.0)).chain((10..13).map(|tick| pose(tick, tick as f64))).chain((13..20).map(|tick| pose(tick, 12.0))).collect();
        let said = places_of(&trail.iter().collect::<Vec<_>>());
        assert_eq!(said, "tick 0: (0.00, 0.00)\ntick 9: (0.00, 0.00)\ntick 10: (10.00, 0.00)\ntick 11: (11.00, 0.00)\ntick 12: (12.00, 0.00)\ntick 19: (12.00, 0.00)");
        let still = places_of(&trail[13..].iter().collect::<Vec<_>>());
        assert!(still.starts_with("It never moved, from tick 13 to 19: (12.00, 0.00). Values of its components and scripts come with read"), "{still}");
        let space = json!({ "tick": 3, "space": [1.0, 2.0, 3.5] });
        assert_eq!(place_of(&space), "(1.00, 2.00, 3.50)");
        assert!((apart(&space, &json!({ "space": [1.0, 2.0, 3.0] })) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn the_status_says_how_far_one_can_go_back() {
        let said = status_of(&json!({ "tick": 120, "paused": true, "range": [0, 120], "history": { "differsAt": null } }), 60.0);
        assert_eq!(said, "It is at tick 120 and stands still. The history goes from tick 0 to 120, 2.0 s.");
        assert_eq!(status_of(&json!({ "tick": 5, "range": null }), 60.0), "It is at tick 5 and keeps no history.");
    }
}
