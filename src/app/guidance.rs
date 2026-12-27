//! What Hex shows to help, hosted on the workbench: the readiness line above the code (`N1`), the
//! tools that appear on first use (`N4`), the "Performance Overview" card (`N30`) and plain-English
//! errors (`N2`). The models live in `readiness`, `reveal`, `lightness` and `tools::explain`; this
//! module places their widgets and carries out what they ask for.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::Vec2;
use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon_input::{Event, InputEvent, InputState, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget, WidgetId};

use super::HexApp;
use super::lightness::{ACTION_CLOSE, CARD_W, Helper, Lightness, LightnessCard};
use super::readiness::{BAR_H, Need, Readiness, ReadinessBar, ReadinessEvent};
use super::reveal::{Feature, Reveal};
use crate::bridge::{AppAction, BottomTab, DiagnosticItem, SidebarView};
use crate::tools::explain::{ExplainPrefs, Explanation, Lang, Problem, explain};
use crate::tools::tasks::{HexTask, TaskGroup, TaskPlan, TaskTerminal};

/// The terminal tab an install started from the readiness line runs in.
pub(super) const INSTALL_TAB: &str = "readiness\ninstall";
/// [`Action::Custom`] the Hex mark emits.
const ACTION_OPEN_CARD: &str = "lightness.open";
/// Where the card stands among the widgets of the window: above every floating window.
const CARD_Z: i32 = 900;
/// How often the slower signs of first use are looked for (seconds).
const REVEAL_POLL_SECS: f32 = 0.5;
/// A file this long reveals the outline.
const LONG_FILE_LINES: usize = 200;

/// The state of this module. [`Default`] does no work and shows every tool.
pub(super) struct GuidanceState {
    readiness: Readiness,
    bar: Option<WidgetId>,
    bar_shown: bool,
    bar_y: f32,
    pub(super) reveal: Reveal,
    /// The rail buttons that wait for first use.
    pub(super) rail: Vec<(WidgetId, Feature)>,
    poll: f32,
    lightness: Lightness,
    card: Option<WidgetId>,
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
            reveal: Reveal::everything(),
            rail: Vec::new(),
            poll: 0.0,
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

/// The clickable area over the Hex mark in the title bar. It paints nothing.
struct MarkButton;

impl Widget for MarkButton {
    fn measure(&self, _font: &horizon_graphics::Font, available: Vec2) -> Vec2 {
        available
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        Some(Cursor::Pointer)
    }

    fn paint(&self, _ctx: &mut Paint<'_>) {}

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if let InputEvent::Pointer(p) = &event.event
            && p.phase == Phase::Down
            && p.button == MouseButton::Left
            && ctx.bounds.contains(p.position)
        {
            ctx.emit(Action::Custom(ACTION_OPEN_CARD.to_owned()));
            ctx.consume();
        }
    }
}

/// The feature behind a rail button, by `ActivityEntry::id`.
pub(super) fn rail_feature(id: &str) -> Option<Feature> {
    match id {
        "explorer" => Some(Feature::Explorer),
        "search" => Some(Feature::SearchView),
        "source_control" => Some(Feature::SourceControl),
        "agents" => Some(Feature::Assistant),
        "structure" => Some(Feature::Outline),
        "run" => Some(Feature::DebugPanel),
        "testing" => Some(Feature::Testing),
        "extensions" => Some(Feature::Extensions),
        _ => None,
    }
}

impl HexApp {
    // ------------------------------------------------------------------------------------------
    // Startup
    // ------------------------------------------------------------------------------------------

    /// Reads what is kept in the data folder. `existing_user` is true when an earlier run of Hex
    /// left settings or a session there.
    pub(super) fn guidance_load(&mut self, data_dir: &Path, existing_user: bool) {
        self.guidance.reveal = Reveal::load(Some(data_dir), existing_user);
        if self.guidance.reveal.shows_all() {
            self.settings.borrow_mut().show_all_tools = true;
        }
        self.guidance.prefs = ExplainPrefs::load(data_dir);
        self.guidance.data_dir = Some(data_dir.to_path_buf());
    }

    // ------------------------------------------------------------------------------------------
    // Per frame
    // ------------------------------------------------------------------------------------------

    pub(super) fn guidance_tick(&mut self, input: &InputState, dt: f32) {
        self.guidance_tick_reveal(dt);
        self.guidance_tick_readiness(dt);
        self.guidance_tick_card(input, dt);
    }

    /// The first frame is on screen, and each frame says how long it took to build.
    pub(super) fn guidance_frame(&mut self, build_ms: f32) {
        if !self.guidance.window_measured && self.startup_frames >= 1 {
            self.guidance.window_measured = true;
            let ms = self.started_at.elapsed().as_secs_f32() * 1000.0;
            self.guidance.lightness.window_opened(ms);
        }
        self.guidance.lightness.frame(build_ms);
    }

    // ------------------------------------------------------------------------------------------
    // Tools that appear on first use
    // ------------------------------------------------------------------------------------------

    pub(super) fn guidance_is_visible(&self, feature: Feature) -> bool {
        self.guidance.reveal.is_visible(feature)
    }

    /// The first natural use of a tool: it shows from now on.
    pub(super) fn guidance_reveal(&mut self, feature: Feature) {
        let Some(hint) = self.guidance.reveal.reveal(feature) else {
            return;
        };
        if !self.status.message_is_error {
            self.set_status(hint, false);
        }
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    fn guidance_tick_reveal(&mut self, dt: f32) {
        let show_all = self.settings.borrow().show_all_tools;
        if show_all != self.guidance.reveal.shows_all() {
            self.guidance.reveal.set_show_all(show_all);
            self.layout_dirty = true;
            self.ui.request_redraw();
        }
        if show_all {
            return;
        }
        // Whatever is on show has been used.
        if self.sidebar_visible {
            match self.sidebar_view {
                SidebarView::Explorer => self.guidance_reveal(Feature::Explorer),
                SidebarView::Search => self.guidance_reveal(Feature::SearchView),
                SidebarView::SourceControl => self.guidance_reveal(Feature::SourceControl),
                SidebarView::Tools => self.guidance_reveal(Feature::DebugPanel),
                _ => {}
            }
        }
        if self.bottom_visible {
            match self.bottom_tab {
                BottomTab::Terminal => self.guidance_reveal(Feature::Terminal),
                BottomTab::Problems => self.guidance_reveal(Feature::Problems),
                BottomTab::DebugConsole => self.guidance_reveal(Feature::DebugPanel),
                BottomTab::Output => {}
            }
        }
        if self.status.errors > 0 {
            self.guidance_reveal(Feature::Problems);
        }
        if self.tools.debug.is_debugging() {
            self.guidance_reveal(Feature::DebugPanel);
        }
        if self.testing_sidebar_active() {
            self.guidance_reveal(Feature::Testing);
        }
        if self.outline_covers_sidebar() {
            self.guidance_reveal(Feature::Outline);
        }
        if self.agentic_is_active() {
            self.guidance_reveal(Feature::Assistant);
        }
        if self.editor.tabs().len() >= 2 {
            self.guidance_reveal(Feature::Explorer);
        }

        self.guidance.poll -= dt;
        if self.guidance.poll > 0.0 {
            return;
        }
        self.guidance.poll = REVEAL_POLL_SECS;
        if !self.guidance_is_visible(Feature::Explorer) && self.primary_root().is_some() {
            self.guidance_reveal(Feature::Explorer);
        }
        if !self.guidance_is_visible(Feature::SourceControl)
            && self.vcs.borrow().active_repository().is_some()
        {
            self.guidance_reveal(Feature::SourceControl);
        }
        if !self.guidance_is_visible(Feature::Testing) && self.testing_found_tests() {
            self.guidance_reveal(Feature::Testing);
        }
        if !self.guidance_is_visible(Feature::TimeRibbon)
            // Only the debugger of HIDL can go back in time.
            && self.tools.debug.has_breakpoint_in_hidl()
        {
            self.guidance_reveal(Feature::TimeRibbon);
        }
        // Someone who switched the minimap off has met it.
        if !self.settings.borrow().minimap {
            self.guidance_reveal(Feature::Minimap);
        }
        const OF_A_LONG_FILE: [Feature; 3] =
            [Feature::Outline, Feature::Minimap, Feature::Breadcrumbs];
        if OF_A_LONG_FILE
            .iter()
            .any(|&feature| !self.guidance_is_visible(feature))
        {
            let long = self
                .read_active_editor(|_, widget| widget.document().lines().len())
                .is_some_and(|lines| lines > LONG_FILE_LINES);
            self.mount_active_editor();
            if long {
                for feature in OF_A_LONG_FILE {
                    self.guidance_reveal(feature);
                }
            }
        }
    }

    /// Palette command: turns the setting that shows every tool on or off.
    pub(super) fn guidance_toggle_show_all(&mut self) {
        let on = !self.settings.borrow().show_all_tools;
        self.settings.borrow_mut().show_all_tools = on;
        self.set_status(
            if on {
                "Every tool is shown"
            } else {
                "Tools appear as you use them"
            },
            false,
        );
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
        if self.guidance.bar_shown { BAR_H } else { 0.0 }
    }

    fn guidance_tick_readiness(&mut self, dt: f32) {
        let path = if self.mode_covers_workbench() {
            None
        } else {
            self.editor.active_path()
        };
        let changed = self.guidance.readiness.tick(path, dt);
        if self.guidance.readiness.is_busy() {
            // The tools are looked for off this thread: keep looking at what came back.
            self.ui.request_redraw();
        }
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
                    let id = ui.add(ReadinessBar::new());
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
            if let Some(widget) = ui.get_mut::<ReadinessBar>(bar) {
                widget.set_line(&line);
            }
        });
        self.ui.request_redraw();
    }

    /// Shows the bar while there is something to say and the code is on screen, under the
    /// breadcrumbs and the time ribbon. It comes and goes when no button is held on the code and no card stands over it,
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
        let y = self.outline_crumbs_height() + self.tools_ribbon_height();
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
                    size: vec2(0.0, BAR_H),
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
        let Action::Custom(name) = action else {
            return true;
        };
        match self.guidance.readiness.handle(name) {
            Some(ReadinessEvent::Install { need, command, .. }) => {
                self.guidance_install(need, command)
            }
            Some(ReadinessEvent::Run) => {
                self.queue
                    .push(AppAction::RunCommand("run.start".to_owned()));
            }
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

    pub(super) fn guidance_install_finished(&mut self) {
        self.guidance.readiness.install_finished();
        self.guidance_refresh_bar();
    }

    // ------------------------------------------------------------------------------------------
    // Proof of Lightness
    // ------------------------------------------------------------------------------------------

    /// Puts the clickable area over the Hex mark, `side` wide at `position`.
    pub(super) fn guidance_mount_mark(&mut self, position: Vec2, side: f32, z: i32) {
        if let Some(id) = self.guidance.mark {
            if let Some(style) = self.ui.style_mut(id) {
                style.position = position;
            }
            return;
        }
        let id = self.ui.add(MarkButton);
        self.ui.set_style(
            id,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                position,
                size: vec2(side, side),
                ..Style::default()
            },
        );
        self.ui.set_z(id, z);
        self.ui.set_tooltip(id, Some("Performance Overview"));
        self.guidance.mark = Some(id);
    }

    pub(super) fn guidance_handle_ui_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Action::Custom(name) = action else {
            return false;
        };
        if self.guidance.mark == Some(widget) && name == ACTION_OPEN_CARD {
            if self.guidance.lightness.is_open() {
                self.guidance_close_card();
            } else {
                self.guidance_open_card();
            }
            return true;
        }
        if self.guidance.card == Some(widget) && name == ACTION_CLOSE {
            self.guidance_close_card();
            return true;
        }
        false
    }

    pub(super) fn guidance_open_card(&mut self) {
        self.guidance.lightness.open();
        let card = match self.guidance.card {
            Some(id) => id,
            None => {
                let id = self.ui.add(LightnessCard::new());
                self.ui.set_z(id, CARD_Z);
                self.guidance.card = Some(id);
                id
            }
        };
        self.guidance_fill_card();
        self.ui.set_visible(card, true);
        self.ui.set_keyboard_focus(Some(card));
        self.ui.request_redraw();
    }

    /// Closes the card. True when it was open.
    pub(super) fn guidance_close_card(&mut self) -> bool {
        if !self.guidance.lightness.is_open() {
            return false;
        }
        self.guidance.lightness.close();
        if let Some(card) = self.guidance.card {
            self.ui.set_visible(card, false);
        }
        self.focus_editor_slot();
        self.ui.request_redraw();
        true
    }

    fn guidance_fill_card(&mut self) {
        let Some(card) = self.guidance.card else {
            return;
        };
        let rows = self.guidance.lightness.rows();
        let mut height = 0.0;
        if let Some(widget) = self.ui.get_mut::<LightnessCard>(card) {
            widget.set_rows(rows);
            height = widget.desired_height();
        }
        self.ui.set_style(
            card,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                position: vec2(12.0, super::TITLE_BAR_H + 4.0),
                size: vec2(CARD_W, height),
                ..Style::default()
            },
        );
    }

    fn guidance_tick_card(&mut self, input: &InputState, dt: f32) {
        if !self.guidance.lightness.is_open() {
            return;
        }
        // A press anywhere else closes the card; the mark toggles it itself.
        if input.button(MouseButton::Left).pressed {
            let inside = |id: Option<WidgetId>| {
                id.and_then(|id| self.ui.style(id)).is_some_and(|style| {
                    Rect::new(
                        style.position.x,
                        style.position.y,
                        style.size.x,
                        style.size.y,
                    )
                    .contains(input.mouse)
                })
            };
            if !inside(self.guidance.card) && !inside(self.guidance.mark) {
                self.guidance_close_card();
                return;
            }
        }
        let game = self.engine_child_id();
        let (lsp, debug) = (&self.tools.lsp, &self.tools.debug);
        let changed = self.guidance.lightness.tick(dt, || {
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
        if changed {
            self.guidance_fill_card();
        }
        // While it is open the numbers are read once a second.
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

    /// What the hover says about an explained problem on `line` of `path` between the byte columns
    /// `start` and `end`. Empty when there is none.
    pub(super) fn guidance_hover_text(
        &self,
        path: &Path,
        line: usize,
        start: usize,
        end: usize,
    ) -> String {
        let Some((item, explanation)) = self.guidance_hover_problem(path, line, start, end) else {
            return String::new();
        };
        let (message, plain) = (prose(&item.message), prose(&explanation.plain));
        if self.guidance.prefs.raw_first {
            format!("{message}\n\n{plain}")
        } else {
            format!("{plain}\n\n{message}")
        }
    }

    /// The button the hover over a problem offers, when its explanation has a sure fix: what it
    /// does and the problem it does it to.
    pub(super) fn guidance_hover_fix(
        &self,
        path: &Path,
        line: usize,
        start: usize,
        end: usize,
    ) -> Option<(String, DiagnosticItem)> {
        let (item, explanation) = self.guidance_hover_problem(path, line, start, end)?;
        let fix = explanation.fix.as_ref()?;
        Some((format!("Fix it: {}", fix.label), item.clone()))
    }

    fn guidance_hover_problem(
        &self,
        path: &Path,
        line: usize,
        start: usize,
        end: usize,
    ) -> Option<(&DiagnosticItem, &Explanation)> {
        self.guidance
            .problems
            .iter()
            .zip(&self.guidance.explanations)
            .filter_map(|(item, explanation)| Some((item, explanation.as_ref()?)))
            .find(|(item, _)| {
                item.line == line
                    && item.column + 1 >= start
                    && item.column <= end
                    && crate::tools::debug::same_debug_source(&item.path, path)
            })
    }

    /// Opens the file of `item` and applies the fix its explanation offers, as one undoable edit.
    pub(super) fn guidance_fix(&mut self, item: &DiagnosticItem) {
        self.dispatch(AppAction::OpenFileAt {
            path: item.path.clone(),
            line: item.line,
            column: item.column,
        });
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
            _ => self.set_status("There is no sure fix for this problem", false),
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
            None => self.set_status("No sure fix for a problem on this line", false),
        }
    }

    /// Palette commands: the two switches of the explanations.
    pub(super) fn guidance_toggle_explain(&mut self, raw_first: bool) {
        let prefs = &mut self.guidance.prefs;
        let message = if raw_first {
            prefs.raw_first = !prefs.raw_first;
            if prefs.raw_first {
                "The compiler's own message is shown first"
            } else {
                "The plain explanation is shown first"
            }
        } else {
            prefs.enabled = !prefs.enabled;
            if prefs.enabled {
                "Errors are explained in plain words"
            } else {
                "Errors are shown as the compiler says them"
            }
        };
        let saved = self
            .guidance
            .data_dir
            .as_deref()
            .map(|dir| self.guidance.prefs.save(dir));
        if let Some(Err(error)) = saved {
            self.set_status(format!("Could not keep the choice: {error}"), true);
        } else {
            self.set_status(message, false);
        }
        self.diagnostics_dirty = true;
    }
}

/// `text` for the hover card, which reads Markdown: each line stays a line of its own, and the
/// characters of a compiler's message are not taken for marks.
fn prose(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut code = false;
    for c in text.trim().chars() {
        match c {
            '`' => code = !code,
            '\n' => {
                out.push_str("\n\n");
                continue;
            }
            '\r' => continue,
            '\\' | '*' | '_' | '[' | '#' | '-' | '>' | '|' if !code => out.push('\\'),
            _ => {}
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod prose_tests {
    #[test]
    fn a_compilers_message_keeps_its_stars_and_lines() {
        assert_eq!(
            super::prose("'char *' to 'int *'\nuse `my_cast`"),
            "'char \\*' to 'int \\*'\n\nuse `my_cast`"
        );
    }
}
