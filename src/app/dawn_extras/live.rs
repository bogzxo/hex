//! Host of the living scratchpad (`tools/live_scratch.rs`): when typing in a scratchpad pauses,
//! the pad is evaluated off the UI thread and each line's value is shown at its end. Nothing runs
//! for other files, and closing the pad drops what was running.

use horizon_ui::editor::InlineLineValue;

use super::super::HexApp;
use super::live_scratch::{Evaluation, LineResult, ScratchLanguage};
use super::scratch::is_scratchpad;
use crate::editor::TabId;

/// How long typing has to stop before the pad is evaluated.
const PAUSE_SECS: f32 = 0.35;

#[derive(Default)]
pub(super) struct LiveState {
    /// The scratchpad being watched, its document version and how long it has stood still.
    watched: Option<(TabId, u64, f32)>,
    /// The version last handed to an evaluation.
    evaluated: Option<(TabId, u64)>,
    running: Option<(TabId, u64, Evaluation)>,
    /// The tab that carries values now.
    shown: Option<TabId>,
    /// Scratchpads the user allowed to run Python.
    python: Vec<TabId>,
}

impl HexApp {
    /// `dawn.live_python`: allow or stop running this Python scratchpad while it is typed.
    pub(super) fn dawn_live_python_toggle(&mut self) {
        let Some(tab) = self.editor.active_tab() else {
            return;
        };
        let id = tab.id();
        let is_python_pad = tab.path().is_some_and(|p| {
            is_scratchpad(p) && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("py"))
        });
        if !is_python_pad {
            self.set_status(self.with_keys("Open a Python scratchpad first ({keys})", "dawn.new_scratchpad_in"), false);
            return;
        }
        let live = &mut self.dawn_state.live;
        let on = if live.python.contains(&id) {
            live.python.retain(|&t| t != id);
            false
        } else {
            live.python.push(id);
            true
        };
        live.watched = None;
        live.evaluated = None;
        if !on {
            self.dawn_live_release();
        }
        self.set_status(
            if on {
                "This scratchpad now runs as you type. It runs real Python with your rights."
            } else {
                "This scratchpad no longer runs by itself"
            },
            false,
        );
        self.ui.request_redraw();
    }

    /// Stops what runs and takes the values away.
    fn dawn_live_release(&mut self) {
        self.dawn_state.live.running = None;
        self.dawn_state.live.watched = None;
        self.dawn_state.live.evaluated = None;
        if let Some(tab) = self.dawn_state.live.shown.take() {
            self.dawn_with_code_mut(tab, |code| code.set_line_values(Vec::new()));
            self.ui.request_redraw();
        }
    }

    /// Every frame. Free of allocations unless a scratchpad was just edited or a result arrived.
    pub(super) fn dawn_live_tick(&mut self, dt: f32) {
        let pad = self.editor.active_tab().and_then(|tab| {
            let path = tab.path().filter(|p| is_scratchpad(p) && !tab.is_diff())?;
            let language = ScratchLanguage::for_extension(path.extension()?.to_str()?)?;
            (language != ScratchLanguage::Python || self.dawn_state.live.python.contains(&tab.id()))
                .then_some((tab.id(), language))
        });
        let Some((id, language)) = pad else {
            let live = &self.dawn_state.live;
            if live.watched.is_some() || live.shown.is_some() || live.running.is_some() {
                self.dawn_live_release();
            }
            return;
        };
        let Some(version) = self.read_active_editor(|_, code| code.document().version()) else {
            return;
        };

        // A result that belongs to the text as it is now is shown.
        if let Some((of, at, evaluation)) = self.dawn_state.live.running.as_mut() {
            let (of, at) = (*of, *at);
            match evaluation.poll() {
                Some(results) => {
                    self.dawn_state.live.running = None;
                    if of == id && at == version {
                        self.dawn_live_show(id, results);
                    }
                }
                // Keep frames coming until it is there; the deadline bounds the wait.
                None => self.ui.request_redraw(),
            }
        }

        let live = &mut self.dawn_state.live;
        let still = match live.watched {
            Some((tab, seen, still)) if tab == id && seen == version => still + dt,
            _ => 0.0,
        };
        live.watched = Some((id, version, still));
        if live.evaluated == Some((id, version)) {
            return;
        }
        if still < PAUSE_SECS {
            // The pause is measured in frames, so ask for them until it is over.
            self.ui.request_redraw();
            return;
        }
        live.evaluated = Some((id, version));
        let source = self.read_active_editor(|_, code| code.document().text());
        self.dawn_state.live.running = source
            .and_then(|source| Evaluation::start(language, source))
            .map(|evaluation| (id, version, evaluation));
        self.ui.request_redraw();
    }

    fn dawn_live_show(&mut self, id: TabId, results: Vec<LineResult>) {
        let values: Vec<InlineLineValue> = results
            .into_iter()
            .map(|r| InlineLineValue {
                line: r.line,
                text: if r.error {
                    format!("\u{2715} {}", r.text)
                } else {
                    r.text
                },
                changed: r.error,
            })
            .collect();
        self.dawn_state.live.shown = Some(id);
        self.dawn_with_code_mut(id, |code| code.set_line_values(values));
        self.ui.request_redraw();
    }
}
