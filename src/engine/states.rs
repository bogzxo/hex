//! Saving the state of the running game under a name and loading it again.
//!
//! The game keeps the states and says which there are. Hex shows them beside Play and marks them on the time line.

use serde_json::Value;

use super::play::PlayState;
use super::*;

/// The state that keeps the game as it was before another one was loaded.
pub(crate) const BEFORE_LOADING: &str = "Before loading";

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GameState {
    pub name: String,
    /// It is made when the tick is over in which a debugger holds the game.
    pub is_pending: bool,
    pub tick: u64,
    pub scene: String,
    pub bytes: u64,
    /// Why the game can't be brought to it now.
    pub why: Option<String>,
    /// Whether it lies on the time line.
    pub is_in_history: bool,
}

/// What can be done with a state in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StateDo {
    Load,
    Rename,
    Delete,
}

/// The states of an answer that has them.
pub(super) fn parse_states(state: &Value) -> Option<Vec<GameState>> {
    let one = |state: &Value| {
        Some(GameState {
            name: state["name"].as_str()?.to_owned(),
            is_pending: state["pending"] == true,
            tick: state["tick"].as_u64().unwrap_or(0),
            scene: state["scene"].as_str().unwrap_or_default().to_owned(),
            bytes: state["bytes"].as_u64().unwrap_or(0),
            why: state["why"].as_str().map(str::to_owned),
            is_in_history: state["inHistory"] == true,
        })
    };
    Some(state.get("states")?.as_array()?.iter().filter_map(one).collect())
}

/// The next free name, so that saving asks for nothing.
fn next_name(states: &[GameState]) -> String {
    let is_free = |name: &String| states.iter().all(|state| state.name != *name);
    (1..).map(|number| format!("Snapshot {number}")).find(is_free).unwrap_or_default()
}

fn file_of(scene: &str) -> &str {
    let file = scene.rsplit('/').next().unwrap_or(scene);
    file.strip_suffix(".scene.hor").unwrap_or(file)
}

impl GameState {
    /// The line of the list.
    fn told(&self, scene: Option<&str>) -> String {
        if self.is_pending {
            return format!("{}   when the tick is over", self.name);
        }
        let megabytes = self.bytes as f64 / 1_048_576.0;
        let place = if scene.is_some_and(|scene| scene != self.scene) { format!(", {}", file_of(&self.scene)) } else { String::new() };
        format!("{}   tick {}, {megabytes:.1} MB{place}", self.name, self.tick)
    }
}

impl EngineWorkspaceView {
    /// The lines of the list, the last one saved first.
    pub(super) fn state_menu(&self) -> Vec<(String, Hit)> {
        if self.play.states.is_empty() {
            return vec![("Nothing is saved yet".to_owned(), Hit::Note)];
        }
        let scene = self.play.scene.as_deref();
        let one = |(at, state): (usize, &GameState)| {
            (state.told(scene), if state.is_pending { Hit::Note } else { Hit::State(at, StateDo::Load) })
        };
        let note = ("After loading, the game writes no saves until it is started again".to_owned(), Hit::Note);
        self.play.states.iter().enumerate().rev().map(one).chain([note]).collect()
    }

    /// Whether nothing is known that keeps a state from being loaded.
    pub(crate) fn state_fits(&self, name: &str) -> bool {
        self.play.states.iter().any(|state| state.name == name && state.why.is_none())
    }

    /// The buttons at the end of a line of the list.
    pub(super) fn paint_state_buttons(&self, ctx: &mut Paint<'_>, row: Rect, at: usize, hits: &mut Vec<Region>) {
        let Some(state) = self.play.states.get(at) else {
            return;
        };
        if let Some(why) = &state.why {
            hits.push(Region::new(row, Hit::State(at, StateDo::Load), format!("It can't be loaded now: {why}")));
        }
        let buttons = [(StateDo::Delete, "trash", "x", "Delete"), (StateDo::Rename, "edit", "=", "Rename")];
        for (place, (what, name, fallback, hint)) in buttons.into_iter().enumerate() {
            let rect = Rect::new(row.right() - 26.0 * (place + 1) as f32, row.y, 24.0, row.height);
            let over = self.hover.is_some_and(|point| rect.contains(point));
            ctx.canvas.rounded_rect(rect, 4.0, if over { ctx.theme.elevated } else { ctx.theme.floating() });
            icon(ctx.canvas, ctx.font, rect, name, fallback, if over { ctx.theme.text } else { ctx.theme.readable_muted() });
            hits.push(Region::new(rect, Hit::State(at, what), hint));
        }
    }

    pub(super) fn press_state(&mut self, at: usize, what: StateDo, ctx: &mut EventCtx) {
        let Some(name) = self.play.states.get(at).map(|state| state.name.clone()) else {
            return;
        };
        match what {
            StateDo::Load => {
                self.popup = None;
                ctx.emit(Action::Custom(format!("engine:load_state:{name}")));
            }
            StateDo::Delete => ctx.emit(Action::Custom(format!("engine:delete_state:{name}"))),
            StateDo::Rename => self.begin_edit(Edit::State(name.clone()), name),
        }
    }

    pub(super) fn save_state(&mut self, ctx: &mut EventCtx) {
        ctx.emit(Action::Custom(format!("engine:save_state:{}", next_name(&self.play.states))));
    }

    /// The new name that was typed for a state, once.
    pub(crate) fn take_renamed_state(&mut self) -> Option<(String, String)> {
        self.play.renamed.take()
    }
}

impl PlayState {
    /// The places of the marks on the time line, from 0 to 1, each with its name.
    pub(super) fn state_marks(&self) -> impl Iterator<Item = (f32, &str)> {
        let range = self.history.map(|history| (history.oldest, history.newest)).filter(|(oldest, newest)| newest > oldest);
        self.states.iter().filter_map(move |state| {
            let (oldest, newest) = range?;
            let is_there = state.is_in_history && (oldest..=newest).contains(&state.tick);
            is_there.then(|| ((state.tick - oldest) as f32 / (newest - oldest) as f32, state.name.as_str()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::runtime::History;
    use serde_json::json;

    fn answer() -> Value {
        json!({ "status": {}, "states": [
            { "name": "Snapshot 1", "tick": 300, "scene": "scenes/Main.scene.hor", "bytes": 3_145_728, "fits": true, "why": null, "inHistory": true },
            { "name": "Snapshot 3", "tick": 90, "scene": "scenes/Cave.scene.hor", "bytes": 1024, "fits": false, "why": "the scene has changed", "inHistory": false },
            { "name": "boss", "pending": true },
        ] })
    }

    #[test]
    fn the_states_are_told_as_the_game_has_them() {
        let states = parse_states(&answer()).expect("states");
        let told: Vec<_> = states.iter().map(|state| state.told(Some("scenes/Main.scene.hor"))).collect();
        assert_eq!(told, ["Snapshot 1   tick 300, 3.0 MB", "Snapshot 3   tick 90, 0.0 MB, Cave", "boss   when the tick is over"]);
        assert_eq!(states[1].why.as_deref(), Some("the scene has changed"));
        assert_eq!(next_name(&states), "Snapshot 2", "the first one that is free");
        assert_eq!(next_name(&[]), "Snapshot 1");
        assert_eq!(parse_states(&json!({ "status": {} })), None, "the answer to something else");
    }

    /// One from before the game went back isn't on the line, even if there is a tick of its number.
    #[test]
    fn only_states_of_this_history_are_marked() {
        let mut play = PlayState::default();
        play.states = parse_states(&answer()).expect("states");
        assert_eq!(play.state_marks().count(), 0, "no time line, no marks");
        play.set_history(History { tick: 400, oldest: 200, newest: 400, ..History::default() });
        assert_eq!(play.state_marks().collect::<Vec<_>>(), [(0.5, "Snapshot 1")]);
        play.set_history(History { tick: 400, oldest: 301, newest: 400, ..History::default() });
        assert_eq!(play.state_marks().count(), 0, "it fell out of the history");
    }
}
