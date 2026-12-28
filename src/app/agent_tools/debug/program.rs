//! Programs, servers and tests under the debugger, for the tools that ask a game where one is played: `evaluate`, `log`, `crash`,
//! `time_travel` and `measure`. HIDL's debugger keeps each step of such a program, so all of them have an answer there as well.

use std::fmt::Write as _;

use serde_json::json;

use super::*;
use crate::app::agent_tools::past::{About, Go, Travel};
use crate::tools::debug::{CausalWrite, parse_causal_write};

/// Writes of a value that are told in one answer, the last one first.
const MOST_WRITES: usize = 6;
/// Rows of each table of `measure`.
const MOST_ROWS: usize = 15;
const ONLY_HIDL: &str = "Only the debugger of HIDL keeps what was. In other languages a breakpoint further up and start get there again.";

/// What a program was started with, to start it once more.
#[derive(Clone)]
pub(super) struct Start {
    pub(super) adapter: DebugAdapterSpec,
    pub(super) options: LaunchOptions,
}

impl Desk {
    /// Does something with the program that this chat debugs. `None` when there is none, so whoever asks means a game.
    pub(in crate::app::agent_tools) fn in_program<R>(&self, cancel: &Cancel, does: impl FnOnce(&mut Hand<'_>) -> Result<R, String>) -> Result<Option<R>, String> {
        let slot = self.slot();
        let mut slot = held(&slot);
        let Some(debugged) = slot.debugged.as_mut().filter(|debugged| matches!(debugged.whose, Whose::Program)) else { return Ok(None) };
        let mut hand = Hand { desk: self, debugged, game: None, cancel };
        hand.wait_a_little()?;
        does(&mut hand).map(Some)
    }

    /// Starts the program that this chat debugs once more with the code as it is now, and lets it run until it fails or ends. `None`
    /// when it debugs none.
    pub(in crate::app::agent_tools) fn program_again(&self, cancel: &Cancel) -> Result<Option<String>, String> {
        let slot = self.slot();
        let mut slot = held(&slot);
        let Some(debugged) = slot.debugged.take_if(|debugged| matches!(debugged.whose, Whose::Program)) else { return Ok(None) };
        let (what, start) = (debugged.what.clone(), debugged.start.clone());
        let failed_before = debugged.stand.fault.is_some() || debugged.failed;
        drop(debugged);
        let Some(Start { adapter, options }) = start else { return Err(format!("{what} was started by its own tool, so Hex can't start it again. debug with start does.")) };
        // Only a fault stops it now.
        let stops = std::mem::take(&mut slot.stops);
        let said = self.launch(&mut slot, &adapter, options, what.clone(), None, cancel);
        slot.stops = stops;
        let said = said?;
        let Some(debugged) = &slot.debugged else { return Ok(Some(said)) };
        let head = match (&debugged.stand.fault, &debugged.stand.ended) {
            (Some(_), _) => "It failed again.".to_owned(),
            (None, Some(_)) if debugged.failed => "It ended with an error.".to_owned(),
            (None, Some(_)) if failed_before => "The repair holds: it ran to its end and nothing failed.".to_owned(),
            (None, Some(_)) => "It ran to its end and nothing failed.".to_owned(),
            (None, None) => "Nothing has failed so far, and it still runs.".to_owned(),
        };
        Ok(Some(format!("{head}\n{said}")))
    }

    /// Evaluates a line of HIDL with the functions of the project while nothing runs: a test that does nothing, behind the script that the
    /// line is about, stands still at its first line for as long as it takes. No file is changed for that.
    pub(in crate::app::agent_tools) fn evaluate_alone(&self, root: &Path, code: &str, cancel: &Cancel) -> Result<String, String> {
        const TEST: &str = "a line that an agent tries";
        let (script, text) = self.script_for(root, code)?;
        let adapter = self.host.in_window(|hex| hex.tools.resolve_adapter(crate::tools::hidl::HIDL_ADAPTER_ID))?.map_err(|refusal| self.no_debugger(refusal))?;
        let mut options = LaunchOptions::new(dunce::simplified(&script).to_string_lossy(), dunce::simplified(root).to_string_lossy());
        options.kind = HIDL_KIND.to_owned();
        let source = format!("{text}\n\ntest \"{TEST}\" {{\n    let ready = true;\n    assert ready;\n}}\n");
        options.more = vec![("source".to_owned(), json!(source)), ("test".to_owned(), json!(TEST)), ("stopOnEntry".to_owned(), json!(true))];
        let session = DebugSession::start(&adapter.command, &adapter.args, crate::tools::hidl::debugger_folder(&options), true).map_err(|why| format!("{} didn't start: {why}", adapter.display_name))?;
        let mut debugged = Debugged::new(session, Whose::Program, "The line".to_owned());
        debugged.session.launch(options, Vec::new());
        let mut hand = Hand { desk: self, debugged: &mut debugged, game: None, cancel };
        hand.until_begun()?;
        hand.until_stopped(0, FOR_AN_ANSWER)?;
        let said = hand.runs_line(code)?;
        Ok(format!("{said}\nNothing runs, so it ran by itself as a line of {} would, without a scene.", self.folders().show(&script)))
    }

    /// The script that a program of this folder begins in.
    pub(in crate::app::agent_tools) fn script_with_main(&self, root: &Path) -> Option<PathBuf> {
        scripts(root).find(|path| self.text(path).is_ok_and(|text| declares(&text, "main")))
    }

    /// The script whose names a line uses, with its text: the one that has most of the functions that are called in it, or the first
    /// that begins the program.
    fn script_for(&self, root: &Path, code: &str) -> Result<(PathBuf, String), String> {
        let called = calls_in(code);
        let rated = scripts(root).filter_map(|path| {
            let text = self.text(&path).ok()?;
            let has = called.iter().filter(|name| declares(&text, name)).count();
            Some((has, declares(&text, "main"), path, text))
        });
        let best = rated.reduce(|best, one| if (one.0, one.1) > (best.0, best.1) { one } else { best });
        best.map(|(_, _, path, text)| (path, text)).ok_or_else(|| "This project has no script yet.".to_owned())
    }
}

/// The names of the functions that are called in a line.
fn calls_in(code: &str) -> Vec<&str> {
    let is_word = |letter: char| letter.is_alphanumeric() || letter == '_';
    let ends = code.match_indices('(').map(|(at, _)| code[..at].trim_end());
    let mut names: Vec<&str> = ends.map(|front| &front[front.trim_end_matches(is_word).len()..]).filter(|name| !name.is_empty()).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// The scripts below a folder, without its scenes, prefabs and other data.
fn scripts(root: &Path) -> impl Iterator<Item = PathBuf> {
    horizon_agent::files::below(root).into_iter().filter(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        name.strip_suffix(".hor").is_some_and(|name| !name.contains('.') && name != "project")
    })
}

/// Whether a script has a function, struct or behaviour of this name.
fn declares(text: &str, name: &str) -> bool {
    text.lines().any(|line| {
        let mut words = line.split(|letter: char| !letter.is_alphanumeric() && letter != '_').filter(|word| !word.is_empty());
        words.find(|word| matches!(*word, "func" | "struct" | "behaviour" | "object")).is_some() && words.next() == Some(name)
    })
}

impl Hand<'_> {
    /// Asks the debugger of HIDL something that no other debugger knows.
    fn ask(&mut self, command: &str, arguments: Value) -> Result<Value, String> {
        if !self.debugged.session.is_hidl() {
            return Err(ONLY_HIDL.to_owned());
        }
        let asked = self.debugged.session.extension_request(command, arguments);
        match self.answer(asked)? {
            DebugAnswer::Custom { body, .. } => Ok(body),
            _ => Err("The debugger has no answer to that.".to_owned()),
        }
    }

    /// Answers `evaluate`.
    pub(in crate::app::agent_tools) fn runs_line(&mut self, code: &str) -> Result<String, String> {
        let frame = self.frame()?.id;
        let asked = self.debugged.session.evaluate(code, frame, "repl");
        let value = match self.answer(asked)? {
            DebugAnswer::Evaluated(it) => match (it.value, it.error) {
                (Some(value), _) => value,
                (None, why) => return Err(why.unwrap_or_else(|| "It has no value.".to_owned())),
            },
            _ => return Err("The debugger doesn't know it.".to_owned()),
        };
        let mut lines = Lines::new(MOST_VALUES);
        self.show(&DebugVariable { name: String::new(), ..value }, "", 2, &mut lines);
        Ok(lines.finish("Ask for a part of it.").trim_start_matches([' ', '=']).to_owned())
    }

    /// Answers `log`: what the program wrote, also what an answer had already.
    pub(in crate::app::agent_tools) fn wrote(&mut self, limit: usize) -> String {
        self.debugged.said.clear();
        self.debugged.left_out = 0;
        let wrote = &self.debugged.wrote;
        let shown: Vec<String> = wrote.iter().skip(wrote.len().saturating_sub(limit)).map(|line| short(line, 400)).collect();
        match wrote.len() {
            0 => format!("{} has written nothing.", self.debugged.what),
            all if all > shown.len() => format!("{}, the last {} of {all} lines:\n{}", self.debugged.what, shown.len(), shown.join("\n")),
            _ => format!("{} wrote:\n{}", self.debugged.what, shown.join("\n")),
        }
    }

    /// Answers `crash`.
    pub(in crate::app::agent_tools) fn fell(&mut self, what: About) -> Result<String, String> {
        match what {
            About::Read if self.debugged.stand.fault.is_some() => Ok(format!("{}\nRepair it, then call crash with try_again, which starts it again with your repair.", self.told())),
            About::Read => Ok(format!("Nothing has failed in it.\n{}", self.told())),
            About::TryAgain => Err("There is nothing to try again.".to_owned()),
            About::MakeTest => Err("Only a game keeps what was pressed. Write the test yourself, with the values that the stack shows, and run it with run_tests.".to_owned()),
        }
    }

    /// Answers `time_travel`. A program has no ticks, so its steps count, one for each statement.
    pub(in crate::app::agent_tools) fn travels(&mut self, asked: &Travel) -> Result<String, String> {
        let status = self.ask("hidl/timeline", json!({ "stepCount": 0, "heatmap": false }))?;
        let number = |key: &str| status[key].as_u64().unwrap_or(0);
        let (now, last) = (number("currentStep"), number("totalSteps").max(1));
        Ok(match asked.what {
            Go::Status => {
                let why = status["reverse"]["reason"].as_str().map(|why| format!(" It can't go back: {why}.")).unwrap_or_default();
                format!("{} has no ticks, its steps count, one for each statement. It stands at step {now} of {last}.{why} to with tick goes to a step, back and forward go by ticks of them, and who_changed tells which line wrote a value.", self.debugged.what)
            }
            Go::To | Go::Back | Go::Forward => {
                let step = match asked.what {
                    Go::To => asked.tick.ok_or("to needs tick, which is a step here.")?,
                    Go::Back => now.saturating_sub(asked.ticks.unwrap_or(1)),
                    _ => now + asked.ticks.unwrap_or(1),
                };
                let before = self.debugged.stand.stops;
                self.ask("hidl/jumpToStep", json!({ "step": step.clamp(1, last) }))?;
                self.until_stopped(before, FOR_AN_ANSWER)?;
                let further = if step > last { format!(" It hasn't come further than step {last} yet, debug with continue goes on.") } else { String::new() };
                format!("Step {} of {last}.{further} {}", step.clamp(1, last), self.told())
            }
            Go::WhoChanged => {
                let name = asked.expression.as_deref().map(str::trim).filter(|name| !name.is_empty()).ok_or("who_changed needs expression.")?;
                let frame = self.frame()?.id;
                let mut before = None;
                let mut said = String::new();
                for at in 0..MOST_WRITES {
                    let mut arguments = json!({ "name": name, "frameId": frame });
                    if let Some(step) = before {
                        arguments["beforeStep"] = json!(step);
                    }
                    let write = match parse_causal_write(&self.ask("hidl/lastWrite", arguments)?) {
                        Ok(write) => write,
                        Err(why) if at == 0 => return Ok(format!("{name}: {why}")),
                        Err(_) => break,
                    };
                    _ = write_line(&mut said, &self.write_said(&write));
                    before = Some(write.step);
                    if write.previous_step.is_none() {
                        break;
                    }
                }
                format!("{name} was written here, the last time first:{said}")
            }
            Go::Replay => return Err("A program begins anew each time. crash with try_again starts it again with your present code.".to_owned()),
            Go::Trail | Go::Save | Go::Load | Go::States => return Err("Only a game has that. Here to, back, forward and who_changed work.".to_owned()),
        })
    }

    fn write_said(&self, write: &CausalWrite) -> String {
        let path = real(&write.path).unwrap_or_else(|| write.path.clone());
        format!("step {} at {}:{}, {} became {}: {}", write.step, self.desk.folders().show(&path), write.line + 1, short(&write.old_value, LONGEST_VALUE), short(&write.new_value, LONGEST_VALUE), short(write.statement.trim(), 160))
    }

    /// Answers `measure`: where the steps of the program went, by function and by line.
    pub(in crate::app::agent_tools) fn costs(&mut self) -> Result<String, String> {
        let costs = self.ask("hidl/functionCosts", json!({}))?;
        let number = |row: &Value, key: &str| row[key].as_u64().unwrap_or(0);
        let mut functions: Vec<&Value> = costs["functions"].as_array().into_iter().flatten().collect();
        let steps = |row: &Value| number(row, "steps") + number(row, "workerSteps");
        functions.sort_by_key(|row| std::cmp::Reverse((steps(row), number(row, "calls"))));
        let all = functions.iter().map(|row| steps(row)).sum::<u64>().max(1);
        let mut said = format!("{}, {all} steps so far. By function, without what it calls:\n  share    steps    calls  allocations", self.debugged.what);
        for row in functions.iter().take(MOST_ROWS) {
            let share = steps(row) as f64 * 100.0 / all as f64;
            _ = write!(said, "\n{share:>6.1} % {:>8} {:>8} {:>12}  {} at {}", steps(row), number(row, "calls") + number(row, "workerCalls"), number(row, "allocations"), row["name"].as_str().unwrap_or_default(), self.shown(row));
        }
        if functions.len() > MOST_ROWS {
            _ = write!(said, "\n... {} more functions", functions.len() - MOST_ROWS);
        }
        let map = self.ask("hidl/heatmap", json!({}))?;
        let mut lines: Vec<(u64, u64, String)> = Vec::new();
        for (path, rows) in map["files"].as_object().into_iter().flatten() {
            let file = self.desk.folders().resolve(path).ok();
            let text = file.as_ref().and_then(|file| self.desk.text(file).ok());
            let shown = file.map_or_else(|| path.clone(), |file| self.desk.folders().show(&file));
            for row in rows.as_array().into_iter().flatten() {
                let at = |place: usize| row[place].as_u64().unwrap_or(0);
                let says = text.as_ref().and_then(|text| text.lines().nth(usize::try_from(at(0)).ok()?.checked_sub(1)?)).unwrap_or_default();
                lines.push((at(1) + at(5), at(3), format!("{shown}:{}: {}", at(0), short(says.trim(), 120))));
            }
        }
        lines.sort_by_key(|(runs, allocations, _)| std::cmp::Reverse((*runs, *allocations)));
        said += "\nLines that ran most often:\n    runs  allocations";
        for (runs, allocations, place) in lines.iter().take(MOST_ROWS) {
            _ = write!(said, "\n{runs:>8} {allocations:>12}  {place}");
        }
        if costs["truncated"] == true {
            said += "\nIt ran longer than the debugger keeps, so this is only its beginning.";
        }
        Ok(said)
    }

    fn shown(&self, row: &Value) -> String {
        let path = row["path"].as_str().unwrap_or_default();
        let file = self.desk.folders().resolve(path).map_or_else(|_| path.to_owned(), |file| self.desk.folders().show(&file));
        format!("{file}:{}", row["line"].as_u64().unwrap_or(0))
    }
}

fn write_line(said: &mut String, line: &str) -> std::fmt::Result {
    write!(said, "\n{line}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_belongs_to_the_script_with_its_functions() {
        assert_eq!(calls_in("worth(2, price (3)) + Shop.Main.sum([1]) * (4)"), ["price", "sum", "worth"]);
        let text = "namespace Shop.Main;\n\nstruct Sale { price: int }\n\nasync func worth(sale: Sale): int => 1;\n    // func hidden\n";
        assert!(declares(text, "worth") && declares(text, "Sale") && !declares(text, "price") && !declares(text, "main"));
    }
}
