//! What Hex shows to help, hosted on the workbench: the readiness line above the code (`N1`), the
//! "Performance Overview" card and plain-English errors (`N2`). The models live in
//! `readiness`, `lightness` and `tools::explain`; this module places their widgets and carries out
//! what they ask for.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon_core::Insets;
use horizon_ui::details::Details;
use horizon_ui::display::Graph;
use horizon_ui::look::{height, space};
use horizon_ui::notices::{NoticeBar, Pressed};
use horizon_ui::{Action, FloatingCard, WidgetId};

use super::HexApp;
use super::lightness::{FRAME_MS, FRAMES, Helper, Lightness};
use super::readiness::{Need, Readiness, ReadinessEvent};
use crate::bridge::{AppAction, DiagnosticItem};
use crate::tools::explain::{ExplainPrefs, Explanation, Lang, Problem, explain};
use crate::tools::tasks::{HexTask, TaskGroup, TaskPlan, TaskTerminal};

/// The terminal tab an install started from the readiness line runs in.
pub(super) const INSTALL_TAB: &str = "readiness\ninstall";
/// Where the card stands among the widgets of the window: over the code, and below every window and question.
const CARD_Z: i32 = super::dawn_extras::NOTE_Z;

const CARD_W: f32 = 386.0;
const GRAPH_H: f32 = 56.0;

/// The card with the numbers of Hex itself: its graph of the last frames, and the facts below it.
#[derive(Clone, Copy)]
struct Card {
    frame: WidgetId,
    graph: WidgetId,
    facts: WidgetId,
}

/// The state of this module. [`Default`] does no work.
pub(super) struct GuidanceState {
    readiness: Readiness,
    bar: Option<WidgetId>,
    bar_shown: bool,
    bar_y: f32,
    lightness: Lightness,
    card: Option<Card>,
    mark: Option<WidgetId>,
    window_measured: bool,
    prefs: ExplainPrefs,
    data_dir: Option<PathBuf>,
    /// The problems last shown, and what is known about each, in the same order.
    problems: Arc<[DiagnosticItem]>,
    explanations: Vec<Option<Explanation>>,
}

impl Default for GuidanceState {
    fn default() -> Self {
        Self {
            readiness: Readiness::default(),
            bar: None,
            bar_shown: false,
            bar_y: -1.0,
            lightness: Lightness::default(),
            card: None,
            mark: None,
            window_measured: false,
            prefs: ExplainPrefs::default(),
            data_dir: None,
            problems: Vec::new().into(),
            explanations: Vec::new(),
        }
    }
}

impl HexApp {
    // ------------------------------------------------------------------------------------------
    // Startup
    // ------------------------------------------------------------------------------------------

    /// Reads what is kept in the data folder.
    pub(super) fn guidance_load(&mut self, data_dir: &Path) {
        self.guidance.prefs = ExplainPrefs::load(data_dir);
        self.guidance.data_dir = Some(data_dir.to_path_buf());
    }

    // ------------------------------------------------------------------------------------------
    // Per frame
    // ------------------------------------------------------------------------------------------

    pub(super) fn guidance_tick(&mut self, dt: f32) {
        self.guidance_tick_readiness(dt);
        self.guidance_tick_card(dt);
    }

    /// When it wants the next frame if nothing happens until then.
    pub(super) fn guidance_waits(&self) -> Option<Duration> {
        self.guidance.readiness.looks_in().map(Duration::from_secs_f32)
    }

    /// The first frame is on screen, and each frame says how long it took to build.
    pub(super) fn guidance_frame(&mut self, build_ms: f32) {
        if !self.guidance.window_measured && self.startup_frames >= 1 {
            self.guidance.window_measured = true;
            let ms = self.started_at.elapsed().as_secs_f32() * 1000.0;
            self.guidance.lightness.window_opened(ms);
        }
        self.guidance.lightness.frame(build_ms);
        if self.guidance.lightness.is_open()
            && let Some(graph) = self.guidance.card.and_then(|card| self.ui.get_mut::<Graph>(card.graph))
        {
            graph.push(build_ms, build_ms);
        }
    }

    // ------------------------------------------------------------------------------------------
    // The readiness line
    // ------------------------------------------------------------------------------------------

    /// Whether the readiness line may still come, which moves the code down.
    #[cfg(test)]
    pub(super) fn guidance_is_looking(&self) -> bool {
        self.guidance.readiness.is_busy()
    }

    /// As when the search for the tools of a language ends.
    #[cfg(test)]
    pub(super) fn guidance_found(&mut self, file: &Path, helper: bool) {
        self.guidance.readiness.found(file, helper);
        self.guidance_refresh_bar();
    }

    /// The height the readiness line takes above the code, nothing while there is no line.
    pub(super) fn guidance_bar_height(&self) -> f32 {
        if self.guidance.bar_shown { NoticeBar::HEIGHT } else { 0.0 }
    }

    fn guidance_tick_readiness(&mut self, dt: f32) {
        let path = if self.mode_covers_workbench() {
            None
        } else {
            self.editor.active_path()
        };
        let changed = self.guidance.readiness.tick(path, || self.tools.pythons(), dt);
        if changed {
            self.guidance_refresh_bar();
        }
        if let Some(language) = self.guidance.readiness.take_installed() {
            self.tools_server_installed(language.server_name());
        }
        self.guidance_place_bar();
    }

    fn guidance_refresh_bar(&mut self) {
        let Some(line) = self.guidance.readiness.line().cloned() else {
            return;
        };
        let bar = match self.guidance.bar {
            Some(id) => id,
            None => {
                let Some(id) = self.with_center_ui(|ui| {
                    let id = ui.add(NoticeBar::default());
                    ui.set_z(id, 2);
                    ui.set_visible(id, false);
                    id
                }) else {
                    return;
                };
                self.guidance.bar = Some(id);
                id
            }
        };
        self.with_center_ui(|ui| {
            if let Some(widget) = ui.get_mut::<NoticeBar>(bar) {
                widget.say(line.bar());
            }
        });
        self.ui.request_redraw();
    }

    /// Shows the bar while there is something to say and the code is on screen, under the
    /// breadcrumbs. It comes and goes when no button is held on the code and no card stands over it,
    /// or a press on the button of the card would miss.
    fn guidance_place_bar(&mut self) {
        let Some(bar) = self.guidance.bar else {
            return;
        };
        let editor = self.editor_slot;
        let shown = self.guidance.readiness.line().is_some()
            && !self.mode_covers_workbench()
            && editor.is_some_and(|slot| {
                self.read_center_ui(|ui| ui.is_visible(slot))
                    .unwrap_or(false)
            });
        let y = self.outline_crumbs_height();
        if shown == self.guidance.bar_shown && (!shown || y == self.guidance.bar_y) {
            return;
        }
        let card = self.with_mounted_editor(|ed| ed.services().hover_card()).flatten();
        if self.documents_text_stays() || card.is_some() {
            return;
        }
        self.guidance.bar_shown = shown;
        self.guidance.bar_y = y;
        self.with_center_ui(|ui| {
            ui.set_style(
                bar,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    position: vec2(0.0, y),
                    fill: Fill::Horizontal,
                    size: vec2(0.0, NoticeBar::HEIGHT),
                    ..Style::default()
                },
            );
            ui.set_visible(bar, shown);
        });
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    /// A click on the readiness line. True when the action was the line's.
    pub(super) fn guidance_handle_center_action(
        &mut self,
        widget: WidgetId,
        action: &Action,
    ) -> bool {
        if self.guidance.bar != Some(widget) {
            return false;
        }
        let Some(pressed) = Pressed::of(action) else {
            return true;
        };
        match self.guidance.readiness.handle(pressed) {
            Some(ReadinessEvent::Install { need, command, .. }) => {
                self.guidance_install(need, &command)
            }
            Some(ReadinessEvent::Run) => {
                self.queue
                    .push(AppAction::RunCommand("run.start".to_owned()));
            }
            Some(ReadinessEvent::Select) => self.queue.push(AppAction::RunCommand("python.select".to_owned())),
            Some(ReadinessEvent::Dismissed) | None => {}
        }
        self.guidance_refresh_bar();
        self.guidance_place_bar();
        true
    }

    /// Runs the install command in a terminal of its own, where it can be watched.
    fn guidance_install(&mut self, need: Need, command: &str) {
        let folder = self
            .primary_root()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let task = HexTask {
            name: match need {
                Need::Runner => "Install language tools",
                Need::Helper => "Install language server",
            }
            .to_owned(),
            command: command.to_owned(),
            folder: String::new(),
            group: TaskGroup::Custom("install".to_owned()),
            is_default: false,
            depends_on: String::new(),
            terminal: TaskTerminal::default(),
            root: folder.clone(),
        };
        let plan = TaskPlan {
            root_task: task.clone(),
            chain: vec![task],
            tab_id: INSTALL_TAB.to_owned(),
            working_folder: folder,
            command_line: command.to_owned(),
        };
        // Pressing the button was the consent: the command is Hex's own, not the workspace's.
        if !self.terminal_run_consented_plan(plan) {
            self.guidance_install_finished();
        }
    }

    /// Which Python runs a file, or what a project asks for, may be another one now.
    pub(super) fn guidance_look_again(&mut self) {
        self.guidance.readiness.look_again();
    }

    pub(super) fn guidance_install_finished(&mut self) {
        self.guidance.readiness.install_finished();
        self.guidance_refresh_bar();
    }

    // ------------------------------------------------------------------------------------------
    // Performance Overview
    // ------------------------------------------------------------------------------------------

    /// The mark in the title bar opens the card.
    pub(super) fn guidance_take_mark(&mut self, mark: WidgetId) {
        self.ui.set_tooltip(mark, Some("Performance Overview"));
        self.guidance.mark = Some(mark);
    }

    pub(super) fn guidance_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.guidance.mark == Some(widget) && *action == Action::Pressed {
            self.guidance_toggle_card();
            return true;
        }
        if self.guidance.card.is_some_and(|card| card.frame == widget) && matches!(action, Action::Custom(what) if what == FloatingCard::CLOSED) {
            self.guidance_close_card();
            return true;
        }
        false
    }

    /// Opens the card or closes it. It is beside what somebody does, so the keyboard stays where it is.
    pub(super) fn guidance_toggle_card(&mut self) {
        if self.guidance_close_card() {
            return;
        }
        self.guidance.lightness.open();
        let card = match self.guidance.card {
            Some(card) => card,
            None => self.guidance_make_card(),
        };
        if let Some(graph) = self.ui.get_mut::<Graph>(card.graph) {
            graph.clear();
        }
        self.guidance_fill_card();
        self.ui.set_visible(card.frame, true);
        self.ui.request_redraw();
    }

    fn guidance_make_card(&mut self) -> Card {
        let mut frame = FloatingCard::new("Performance");
        frame.sits_below = true;
        frame.note = format!("Last {FRAMES} frames. The line marks {FRAME_MS:.1} ms.");
        let frame = self.ui.add(frame);
        self.ui.set_z(frame, CARD_Z);
        let mut graph = Graph::new(FRAMES);
        (graph.boxed, graph.line, graph.budget, graph.top) = (false, FRAME_MS, FRAME_MS, FRAME_MS * 2.0);
        graph.unit = "ms".to_owned();
        let graph = self.ui.add_child(frame, graph);
        let facts = self.ui.add_child(frame, Details::new());
        let below = |top: f32, high: f32, fill: Fill| Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            position: vec2(0.0, top),
            size: vec2(0.0, high),
            fill,
            ..Style::default()
        };
        let beside = Insets::new(space::EDGE, 0.0, space::EDGE, 0.0);
        self.ui.set_style(graph, Style { margin: beside, ..below(0.0, GRAPH_H, Fill::Horizontal) });
        self.ui.set_style(facts, Style { margin: Insets::new(0.0, GRAPH_H, 0.0, 0.0), ..below(0.0, 0.0, Fill::Both) });
        *self.guidance.card.insert(Card { frame, graph, facts })
    }

    /// Closes the card. True when it was open.
    pub(super) fn guidance_close_card(&mut self) -> bool {
        if !self.guidance.lightness.is_open() {
            return false;
        }
        self.guidance.lightness.close();
        if let Some(card) = self.guidance.card {
            self.ui.set_visible(card.frame, false);
        }
        self.ui.request_redraw();
        true
    }

    /// What the card says now, as high as that is, in the lower right corner beside a note that is open.
    fn guidance_fill_card(&mut self) {
        let Some(card) = self.guidance.card else {
            return;
        };
        let page = self.guidance.lightness.page();
        let mut size = vec2(CARD_W, GRAPH_H + FloatingCard::AROUND.y + height::STATUS);
        if let Some(facts) = self.ui.get_mut::<Details>(card.facts) {
            facts.show(page);
            size.y += facts.height(CARD_W - FloatingCard::AROUND.x);
        }
        if let Some(frame) = self.ui.get_mut::<FloatingCard>(card.frame) {
            frame.between = [size; 2];
        }
        let beside = self.dawn_note_width().map_or(0.0, |wide| wide + space::EDGE);
        let style = Style {
            anchor: Origin::BottomRight,
            pivot: Some(Origin::BottomRight),
            position: vec2(-space::EDGE - beside, -self.chrome_float_floor() - space::EDGE),
            size,
            ..Style::default()
        };
        if self.ui.style(card.frame) != Some(&style) {
            self.ui.set_style(card.frame, style);
        }
    }

    fn guidance_tick_card(&mut self, dt: f32) {
        if !self.guidance.lightness.is_open() {
            return;
        }
        let game = self.engine_child_id();
        let (lsp, debug) = (&self.tools.lsp, &self.tools.debug);
        self.guidance.lightness.tick(dt, || {
            let helper = |name: &str, pid: u32| Helper {
                pid,
                // A server taken from a path is named by its file, not by where it lives.
                name: std::path::Path::new(name).file_stem().map_or_else(
                    || name.to_owned(),
                    |stem| stem.to_string_lossy().into_owned(),
                ),
            };
            game.map(|pid| helper("game", pid))
                .into_iter()
                .chain(lsp.processes().map(|(name, pid)| helper(name, pid)))
                .chain(debug.adapter_process().map(|pid| helper("debugger", pid)))
                .collect()
        });
        self.guidance_fill_card();
        // While it is open it shows each frame.
        self.ui.request_redraw();
    }

    // ------------------------------------------------------------------------------------------
    // Errors that teach
    // ------------------------------------------------------------------------------------------

    /// Explains `item` with the file's text as it is in the editor, when it is open.
    fn guidance_explain(&self, item: &DiagnosticItem) -> Option<Explanation> {
        let lang = Lang::of_path(&item.path)?;
        let code = item.code();
        let lines = self
            .editor
            .tabs()
            .iter()
            .find(|tab| tab.path() == Some(item.path.as_path()))
            .map_or(&[][..], |tab| tab.document().lines());
        explain(
            lang,
            Problem {
                message: &item.message,
                code: (!code.is_empty()).then_some(code.as_str()),
                line: item.line,
            },
            lines,
        )
    }

    /// Keeps the problems and their explanations. Call with the editor unmounted, so that every
    /// tab holds its own text. Returns what the Problems panel shows beside them, and whether it
    /// shows the raw message first.
    pub(super) fn guidance_set_problems(
        &mut self,
        problems: Arc<[DiagnosticItem]>,
    ) -> (Vec<Option<Explanation>>, bool) {
        let explanations = if self.guidance.prefs.enabled {
            problems
                .iter()
                .map(|item| self.guidance_explain(item))
                .collect()
        } else {
            Vec::new()
        };
        self.guidance.problems = problems;
        self.guidance.explanations = explanations;
        (
            self.guidance.explanations.clone(),
            self.guidance.prefs.raw_first,
        )
    }

    /// The problems as last shown, with what is known about each in the same order. Nothing is when explanations are off.
    pub(super) fn guidance_known(&self) -> (&[DiagnosticItem], &[Option<Explanation>]) {
        (&self.guidance.problems, &self.guidance.explanations)
    }

    /// Whether what the compiler says goes before the plain words.
    pub(super) fn guidance_raw_first(&self) -> bool {
        self.guidance.prefs.raw_first
    }

    /// Opens the file of `item` and applies the fix its explanation offers, as one undoable edit.
    pub(super) fn guidance_fix(&mut self, item: &DiagnosticItem) {
        let column = self.rooms_byte_at(&item.path, item.line, item.column);
        self.dispatch(AppAction::OpenFileAt { path: item.path.clone(), line: item.line, column });
        self.unmount_active_editor();
        let fix = self.guidance_explain(item).and_then(|found| found.fix);
        let new_line = fix.and_then(|fix| {
            let tab = self.editor.active_tab()?;
            if tab.path() != Some(item.path.as_path()) {
                return None;
            }
            let line = tab.document().lines().get(fix.line)?;
            let mut text = line.get(..fix.start)?.to_owned();
            text.push_str(&fix.insert);
            text.push_str(line.get(fix.end..)?);
            Some((fix.line, text, fix.label))
        });
        self.mount_active_editor();
        match new_line {
            Some((line, text, label)) if self.replace_buffer_line(line, &text) => {
                self.set_status(format!("Fixed: {label}"), false);
            }
            _ => self.set_status("No automatic fix for this problem", false),
        }
    }

    /// Palette command: fixes the first explained problem on the caret's line.
    pub(super) fn guidance_fix_at_caret(&mut self) {
        let caret = self.read_active_editor(|tab, widget| {
            (
                tab.path().map(Path::to_path_buf),
                widget.document().caret().line,
            )
        });
        self.mount_active_editor();
        let Some((Some(path), line)) = caret else {
            return;
        };
        let item = self
            .guidance
            .problems
            .iter()
            .zip(&self.guidance.explanations)
            .find(|(item, explanation)| {
                item.line == line
                    && explanation.as_ref().is_some_and(|e| e.fix.is_some())
                    && crate::tools::debug::same_debug_source(&item.path, &path)
            })
            .map(|(item, _)| item.clone());
        match item {
            Some(item) => self.guidance_fix(&item),
            None => self.set_status("No automatic fix for the problems on this line", false),
        }
    }

    /// Palette commands: the two switches of the explanations.
    pub(super) fn guidance_toggle_explain(&mut self, raw_first: bool) {
        let prefs = &mut self.guidance.prefs;
        let message = if raw_first {
            prefs.raw_first = !prefs.raw_first;
            if prefs.raw_first {
                "Compiler messages are shown first"
            } else {
                "Explanations are shown first"
            }
        } else {
            prefs.enabled = !prefs.enabled;
            if prefs.enabled {
                "Errors are shown with an explanation"
            } else {
                "Errors are shown as reported by the compiler"
            }
        };
        let saved = self
            .guidance
            .data_dir
            .as_deref()
            .map(|dir| self.guidance.prefs.save(dir));
        if let Some(Err(error)) = saved {
            self.set_status(format!("Can't save the setting: {error}"), true);
        } else {
            self.set_status(message, false);
        }
        self.diagnostics_dirty = true;
    }
}
