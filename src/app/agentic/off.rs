//! Agents that are switched off while Hex runs, by their module or with all AI features.

use super::*;
use crate::app::HexApp;

/// How soon the last words of a program are looked for.
const SOON: Duration = Duration::from_millis(50);

impl HexApp {
    /// Stops every agent as the Stop button does, and ends the programs, the server with the tools of Hex and the repair of a game.
    /// The chats stay, with what was said and what waits in them. Gives how many agents were at work.
    pub(in crate::app) fn agentic_switch_off(&mut self) -> usize {
        if self.agentic_state.active {
            self.shell_run_mode_command("shell.mode.dawn");
        }
        self.agentic_drop_repair();
        let at_work: Vec<u64> = self.agentic_state.fleet.chats.iter().filter(|chat| chat.is_running()).map(|chat| chat.id).collect();
        for id in &at_work {
            self.agentic_stop(*id);
        }
        let state = &mut self.agentic_state;
        state.waits.clear();
        state.ahead.clear();
        // Programs that were being looked for are looked for again once agents are switched on.
        if state.found.take().is_some() | state.versions.take().is_some() {
            state.looked = false;
        }
        state.honest.hinted = None;
        for (_, program) in state.programs.drain() {
            // It gets a moment to end by itself. Hex waits for that if it is closed right after.
            self.farewell.run("hex-close-agent", move || drop(program));
        }
        self.agentic_end_asked();
        self.with_mounted_editor(|editor| editor.set_agent_hints(Vec::new()));
        self.agent_tools_close();
        // Chats that nobody has looked at in this session aren't read, and a list without them must not take their place.
        if self.agentic_state.limits_loaded {
            self.agentic_save_chats();
        }
        at_work.len()
    }

    /// Whether agents are switched off and the last turns still have something to say or to keep.
    pub(in crate::app) fn agentic_is_ending(&self) -> bool {
        let state = &self.agentic_state;
        let is_left = !state.turns.is_empty() || !state.honest.settling.is_empty() || state.unsaved;
        is_left && !self.module_enabled(ModuleId::Agentic)
    }

    /// Once a frame until that is done: how the turns end and what they have changed, so that it can still be undone.
    pub(super) fn agentic_poll_last(&mut self, c: &mut SceneContext<'_>) {
        self.agentic_poll_turns();
        self.agentic_poll_settled();
        self.agentic_keep_turns();
        self.agentic_save_meanwhile(c);
        c.commands.request_redraw_after(SOON);
    }
}
