//! Where the steps of scripts went, by function and by line, for `measure`: those of a program from its beginning, those of a game
//! over a number of ticks.

use std::fmt::Write as _;

use serde_json::json;

use super::*;

/// Rows of each table.
const MOST_ROWS: usize = 15;
/// Ticks that a game goes on for at most while its scripts are counted.
const MOST_TICKS: u32 = 3600;
/// How often a game that goes on by itself is asked how far it is.
const LOOKS: Duration = Duration::from_millis(100);
/// So long a game that goes on by itself may take for its next tick.
const FOR_A_TICK: Duration = Duration::from_secs(1);

impl Desk {
    /// What the scripts of a game cost over so many ticks. Without a game the scene begins, or the first one of the project.
    pub(in crate::app::agent_tools) fn costs_of_scripts(&self, scene: Option<&str>, ticks: u32, cancel: &Cancel) -> Result<String, String> {
        let slot = self.slot();
        let mut slot = held(&slot);
        let slot = &mut *slot;
        slot.forget_gone();
        if scene.is_some() || slot.played.is_none() && self.host.in_window(|hex| hex.engine_child_id())?.is_none() {
            slot.debugged = None;
            self.start(slot, scene, None, cancel)?;
        }
        let was_there = slot.debugged.is_some();
        if !was_there {
            slot.debugged = Some(self.attach(slot, cancel)?);
        }
        let Slot { played, debugged, .. } = &mut *slot;
        let asked = debugged.as_mut().ok_or("Nothing is debugged.")?;
        let whose = if let Whose::Persons(process) = asked.whose { Some(process) } else { None };
        let game = if asked.is_in_own_game() { played.as_mut() } else { None };
        let said = Hand { desk: self, debugged: asked, game, cancel }.costs_over(ticks.clamp(1, MOST_TICKS));
        // One that somebody uses stays, also when it has just stopped at one of their breakpoints.
        if !was_there && !debugged.as_ref().is_some_and(|debugged| debugged.stand.is_stopped) {
            slot.debugged = None;
            if let Some(process) = whose {
                self.host.in_window(move |hex| hex.agent_leaves_game(process))?;
            }
        }
        said
    }
}

impl Hand<'_> {
    /// Has the game count for so many ticks and says what they cost.
    fn costs_over(&mut self, ticks: u32) -> Result<String, String> {
        self.wait_a_little()?;
        self.hears_of_a_stop()?;
        if self.debugged.stand.is_stopped {
            return Err(format!("It stands still in a script, and a stretch of the game is counted from tick to tick. debug with continue lets it go on.\n{}", self.told()));
        }
        let mut from = self.begin_to_count()?;
        // A debugger that has just come to a game hears of its tick only with the next one.
        let end = Instant::now() + FOR_A_TICK;
        while from == 0 && !self.debugged.is_in_own_game() && Instant::now() < end {
            std::thread::sleep(LOOKS);
            from = self.begin_to_count()?;
        }
        let stood = self.tick_of_own();
        let before = self.debugged.stand.stops;
        let went = if self.debugged.is_in_own_game() { self.go_on(before, ticks) } else { self.waits_for(from + u64::from(ticks)) };
        let costs = went.and_then(|()| self.ask("hidl/functionCosts", json!({})));
        let said = costs.and_then(|costs| {
            // A game of its own says itself how many went by.
            let now = self.tick_of_own().or_else(|| costs["tick"].as_u64()).unwrap_or(0);
            let counted = now.saturating_sub(stood.or_else(|| costs["since"].as_u64()).unwrap_or(from));
            let mut said = self.by_function(&costs, &format!("{} over {counted} ticks", self.debugged.what), counted);
            said += &self.by_line()?;
            said += "\nIt counts the steps of the scripts, since they are the same each time. The rest of a frame, such as physics and drawing, is in measure without ticks.";
            if self.debugged.stand.is_stopped {
                _ = write!(said, "\nA stop came before all {ticks} ticks were over.\n{}", self.told());
            }
            Ok(said)
        });
        // Counting costs a little, and nobody needs it any more.
        let _ = self.ask("hidl/countCosts", json!({ "on": false }));
        said
    }

    /// Has the game count from now on, and says at which tick its debugger is.
    fn begin_to_count(&mut self) -> Result<u64, String> {
        Ok(self.ask("hidl/countCosts", json!({}))?["tick"].as_u64().unwrap_or(0))
    }

    /// The tick of a game of the agent's own.
    fn tick_of_own(&self) -> Option<u64> {
        self.game.as_ref().map(|game| game.known.tick)
    }

    /// Waits until a game that goes on by itself is at a tick, or stands still.
    fn waits_for(&mut self, tick: u64) -> Result<(), String> {
        let end = Instant::now() + FOR_A_STOP;
        loop {
            let at = self.ask("hidl/functionCosts", json!({}))?["tick"].as_u64().unwrap_or(0);
            if at >= tick || self.debugged.stand.is_stopped || Instant::now() > end {
                return Ok(());
            }
            std::thread::sleep(LOOKS);
        }
    }

    /// Answers `measure` for a program: where all its steps went until now.
    pub(in crate::app::agent_tools) fn costs(&mut self) -> Result<String, String> {
        let costs = self.ask("hidl/functionCosts", json!({}))?;
        let mut said = self.by_function(&costs, &self.debugged.what, 0);
        said += &self.by_line()?;
        if costs["truncated"] == true {
            said += "\nIt ran longer than the debugger keeps, so this is only its beginning.";
        }
        Ok(said)
    }

    /// The table of the functions. With `ticks` it says too what one of them takes.
    fn by_function(&self, costs: &Value, what: &str, ticks: u64) -> String {
        let number = |row: &Value, key: &str| row[key].as_u64().unwrap_or(0);
        let mut functions: Vec<&Value> = costs["functions"].as_array().into_iter().flatten().collect();
        let steps = |row: &Value| number(row, "steps") + number(row, "workerSteps");
        functions.sort_by_key(|row| std::cmp::Reverse((steps(row), number(row, "calls"))));
        let all = functions.iter().map(|row| steps(row)).sum::<u64>();
        let each = all.checked_div(ticks).map_or_else(|| " so far".to_owned(), |each| format!(", {each} for each tick"));
        let mut said = format!("{what}, {all} steps{each}. By function, without what it calls:\n  share    steps    calls  allocations");
        for row in functions.iter().take(MOST_ROWS) {
            let share = steps(row) as f64 * 100.0 / all.max(1) as f64;
            _ = write!(said, "\n{share:>6.1} % {:>8} {:>8} {:>12}  {} at {}", steps(row), number(row, "calls") + number(row, "workerCalls"), number(row, "allocations"), row["name"].as_str().unwrap_or_default(), self.shown(row));
        }
        if functions.len() > MOST_ROWS {
            _ = write!(said, "\n... {} more functions", functions.len() - MOST_ROWS);
        }
        said
    }

    /// The table of the lines.
    fn by_line(&mut self) -> Result<String, String> {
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
        let mut said = "\nLines that ran most often:\n    runs  allocations".to_owned();
        for (runs, allocations, place) in lines.iter().take(MOST_ROWS) {
            _ = write!(said, "\n{runs:>8} {allocations:>12}  {place}");
        }
        Ok(said)
    }

    fn shown(&self, row: &Value) -> String {
        let path = row["path"].as_str().unwrap_or_default();
        let file = self.desk.folders().resolve(path).map_or_else(|_| path.to_owned(), |file| self.desk.folders().show(&file));
        format!("{file}:{}", row["line"].as_u64().unwrap_or(0))
    }
}
