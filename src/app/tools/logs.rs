//! What the debugger, the tasks and a script said, below the code: the Debug Console, the Output with its channels, and the
//! values of a HIDL script. They are a log and a list of Horizon UI. Here they get what is new, and what is pressed in them
//! is done.

use std::collections::VecDeque;
use std::path::PathBuf;

use glam::vec2;
use horizon::ui::{Action, Ui, WidgetId};
use horizon_core::{Insets, Origin};
use horizon_graphics::Font;
use horizon_layout::{Fill, Style};
use horizon_syntax::Language;
use horizon_ui::controls::{Tool, Toolbar};
use horizon_ui::lists::{LineList, LineTool, ListLine};
use horizon_ui::log_view::{LogLine, LogView};
use horizon_ui::look::{Icon, height, space};
use horizon_ui::theme::Tone;

use super::super::{HexApp, TAB_STRIP_H, below_header};
use crate::bridge::AppAction;
use crate::dock::{BOTTOM_ID, DockWorkbenchHost};
use crate::tools::debug::is_unset;
use crate::tools::debug_console::{ConsoleEntry, ConsoleEntryKind};
use crate::tools::hidl_values::{HidlValues, ValueRow};
use crate::tools::output::{OutputChannelId, OutputLine, OutputStream};
use crate::tools::{DebugViewAction, apply_debug_actions};

/// Where the buttons of the channels are below the tabs of the panel, and where the lines of a channel begin.
pub(in crate::app) const CHANNELS_TOP: f32 = space::HAIR;
pub(in crate::app) const OUTPUT_TOP: f32 = CHANNELS_TOP + height::BUTTON + space::HAIR;

/// Which lines a log shows, by the numbers they had when they came.
#[derive(Debug, Clone, Copy, Default)]
struct Shown {
    first: u64,
    next: u64,
}

impl Shown {
    /// Takes the lines away that are gone and adds the new ones. `first` is the number of the first of `lines`. The last one
    /// that is shown may have gone on since then.
    fn follow<T>(
        &mut self,
        log: &mut LogView,
        first: u64,
        lines: impl ExactSizeIterator<Item = T>,
        line: impl Fn(T) -> LogLine,
    ) {
        let next = first + lines.len() as u64;
        if first >= self.next {
            log.clear();
        } else {
            log.forget(first.saturating_sub(self.first) as usize);
        }
        let known = self.next.saturating_sub(first) as usize;
        for (at, new) in lines.enumerate().skip(known.saturating_sub(1)) {
            let new = line(new);
            if at >= known {
                log.push(new);
                continue;
            }
            let more = log.lines().next_back().and_then(|last| new.says.strip_prefix(last.says.as_str()));
            if let Some(more) = more.filter(|more| !more.is_empty()) {
                log.grow(more);
            }
        }
        *self = Self { first, next };
    }
}

/// What the logs were last given.
#[derive(Debug, Default)]
pub(in crate::app) struct Logs {
    console: Shown,
    /// How often the console changed, and whether an expression can be answered.
    console_seen: Option<(u64, bool)>,
    output: Shown,
    output_seen: Option<(OutputChannelId, u64)>,
    channels: usize,
    values_seen: Option<u64>,
    /// The folders whose files are links in the logs.
    folders: Option<Vec<PathBuf>>,
}

impl Logs {
    /// The console and the list of values were mounted anew and are empty.
    pub(super) fn console_is_new(&mut self) {
        (self.console, self.console_seen) = Default::default();
        (self.values_seen, self.folders) = Default::default();
    }

    /// The same for the Output.
    pub(in crate::app) fn output_is_new(&mut self) {
        (self.output, self.output_seen) = Default::default();
        self.folders = None;
    }
}

fn console_line(entry: &ConsoleEntry, language: Option<Language>) -> LogLine {
    let line = LogLine::new(entry.text.clone());
    match entry.kind {
        // A command to the console is no code.
        ConsoleEntryKind::Input => LogLine::asked(entry.text.clone(), language.filter(|_| !entry.text.starts_with(':'))),
        ConsoleEntryKind::Result | ConsoleEntryKind::Info => line.in_ink(Tone::Neutral),
        ConsoleEntryKind::Error => line.in_ink(Tone::Danger),
        ConsoleEntryKind::Output => line,
    }
}

fn output_line(line: &OutputLine) -> LogLine {
    let said = LogLine::new(line.text.clone());
    if line.is_error || line.stream == OutputStream::Stderr {
        said.in_ink(Tone::Danger)
    } else if line.stream == OutputStream::System {
        said.in_ink(Tone::Neutral)
    } else {
        said
    }
}

/// The values below a line that says of when they are.
fn value_lines(values: &HidlValues) -> Vec<ListLine> {
    let again = LineTool::new(Icon::AGAIN, "Evaluate Again");
    let copy = Icon::named("copy").map(|icon| LineTool::new(icon, "Copy All"));
    let head = ListLine {
        name: values.status(),
        is_head: true,
        is_quiet: true,
        tools: std::iter::once(again).chain(copy).collect(),
        ..ListLine::default()
    };
    let line = |row: &ValueRow| ListLine {
        name: row.line(),
        is_code: true,
        depth: row.depth,
        opens: (row.reference > 0).then_some(row.expanded),
        point: row.changed.then_some((Tone::Warning, true)),
        keeps_room: true,
        is_quiet: is_unset(&row.value, row.type_name.as_deref()),
        says: row.type_name.iter().map(|kind| (kind.clone(), Tone::Neutral)).collect(),
        ..ListLine::default()
    };
    std::iter::once(head).chain(values.rows().iter().map(line)).collect()
}

/// The name of a value as the debugger is asked for it. Its path begins with the scope, which is no part of it.
fn asked_name(path: &str) -> String {
    let name = path.split_once('/').map_or(path, |(_, name)| name);
    name.replace('/', ".").replace(".[", "[")
}

/// The buttons that choose what the Output shows, by the number of the channel.
fn channel_tools(channels: &[OutputChannelId], active: &OutputChannelId) -> Vec<Tool> {
    let clear = Tool::new(LogView::CLEAR, "").with_icon(Icon::named("clear-all")).with_tip("Clear").apart();
    let channel = |(at, id): (usize, &OutputChannelId)| Tool::new(at.to_string(), id.label()).chosen(id == active);
    channels.iter().enumerate().map(channel).chain([clear]).collect()
}

/// The log of the tasks and tools, and the buttons of its channels.
pub(in crate::app) fn mount_output(ui: &mut Ui, code: Font) -> (WidgetId, WidgetId) {
    let mut log = LogView::new("No output yet").that_clears();
    log.set_code_font(code);
    let log = ui.add(log);
    ui.set_style(log, below_header(TAB_STRIP_H + OUTPUT_TOP));
    let channels = ui.add(Toolbar::default());
    ui.set_z(channels, 1);
    ui.set_style(
        channels,
        Style {
            fill: Fill::Horizontal,
            size: vec2(0.0, height::BUTTON),
            margin: Insets::new(space::NEAR, TAB_STRIP_H + CHANNELS_TOP, space::NEAR, 0.0),
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            ..Style::default()
        },
    );
    (log, channels)
}

/// The console and the values, which are mounted with the debugger.
pub(super) fn mount_console(ui: &mut Ui, code: Font) -> (WidgetId, WidgetId) {
    let mut console = LogView::new("").with_prompt("").that_clears();
    console.set_code_font(code.clone());
    let mut values = LineList::new("");
    values.set_code_font(code);
    (ui.add(console), ui.add(values))
}

/// Runs `run` on a log in the panel below.
fn with_log(ui: &mut Ui, host: Option<WidgetId>, log: Option<WidgetId>, run: impl FnOnce(&mut LogView)) {
    let Some(host) = host.and_then(|host| ui.get_mut::<DockWorkbenchHost>(host)) else {
        return;
    };
    let mut page = host.dock_host.ensure_pane_ui(BOTTOM_ID);
    if let Some(log) = log.and_then(|log| page.get_mut::<LogView>(log)) {
        run(log);
    }
}

impl HexApp {
    /// Whether a page of the panel below is seen, without drawing it again.
    fn log_is_seen(&self, page: Option<WidgetId>) -> bool {
        let host = self.workbench_host.and_then(|host| self.ui.get::<DockWorkbenchHost>(host));
        let (Some(host), Some(page)) = (host.filter(|_| self.bottom_visible), page) else {
            return false;
        };
        host.dock_host.ensure_pane_ui(BOTTOM_ID).is_visible(page)
    }

    /// Gives the logs that are seen what is new.
    pub(super) fn logs_poll(&mut self) {
        let ids = self.tools_state.panel_ids;
        let logs = &self.tools_state.logs;

        let console = self.tools.debug.console();
        let console_now = (console.revision(), self.tools.debug.is_stopped());
        let shows_console = logs.console_seen != Some(console_now) && self.log_is_seen(ids.console);

        let active = self.tools.output.active_channel();
        let revision = self.tools.output.channel(active).map_or(0, |channel| channel.revision());
        let is_same = logs.output_seen.as_ref().is_some_and(|(channel, seen)| channel == active && *seen == revision);
        let is_same = is_same && logs.channels == self.tools.output.channel_count();
        let shows_output = !is_same && self.log_is_seen(self.output_panel);

        let values_now = self.tools.hidl_values.revision();
        let shows_values = logs.values_seen != Some(values_now) && self.log_is_seen(ids.values);

        let has_folders = |folders: &[PathBuf]| logs.folders.as_deref() == Some(folders);
        let has_folders = self.read_workspace_folders(has_folders).unwrap_or(logs.folders.is_some());
        if !has_folders && self.output_panel.is_some() {
            self.logs_take_folders();
        }

        if shows_console {
            self.logs_feed_console(console_now);
        }
        if shows_output {
            self.logs_feed_output(revision);
        }
        if shows_values {
            self.logs_feed_values(values_now);
        }
    }

    fn logs_take_folders(&mut self) {
        let folders = self.workspace_folders();
        let named: Vec<String> = folders.iter().map(|folder| folder.to_string_lossy().into_owned()).collect();
        for log in [self.output_panel, self.tools_state.panel_ids.console] {
            with_log(&mut self.ui, self.workbench_host, log, |log| log.set_folders(named.clone()));
        }
        self.tools_state.logs.folders = Some(folders);
    }

    fn logs_feed_console(&mut self, now: (u64, bool)) {
        let debug = &self.tools.debug;
        let console = debug.console();
        let language = if debug.is_hidl() {
            Some(Language::Hidl)
        } else {
            debug.active_location().and_then(|place| Language::from_path(&place.path.to_string_lossy()))
        };
        let (_, is_stopped) = now;
        let hint = if is_stopped { "Expression, or :help" } else { "Expressions are evaluated when the program pauses, :help" };
        let shown = &mut self.tools_state.logs.console;
        with_log(&mut self.ui, self.workbench_host, self.tools_state.panel_ids.console, |log| {
            shown.follow(log, console.first(), console.entries(), |entry| console_line(entry, language));
            log.set_history(console.history().to_vec());
            log.set_hint(hint);
        });
        self.tools_state.logs.console_seen = Some(now);
    }

    fn logs_feed_output(&mut self, revision: u64) {
        let output = &self.tools.output;
        let active = output.active_channel();
        let nothing = VecDeque::new();
        let (first, lines) =
            output.channel(active).map_or((0, &nothing), |channel| (channel.first(), channel.shared_lines()));
        let logs = &mut self.tools_state.logs;
        if logs.output_seen.as_ref().is_none_or(|(channel, _)| channel != active) {
            logs.output = Shown::default();
        }
        with_log(&mut self.ui, self.workbench_host, self.output_panel, |log| {
            logs.output.follow(log, first, lines.iter(), |line| output_line(line));
        });
        logs.output_seen = Some((active.clone(), revision));
        logs.channels = output.channel_count();
        let tools = channel_tools(&output.channel_ids(), active);
        let bar = self.tools_state.panel_ids.channels;
        self.with_bottom_ui(|ui| {
            if let Some(bar) = bar.and_then(|bar| ui.get_mut::<Toolbar>(bar)) {
                bar.set_tools(tools);
            }
        });
    }

    fn logs_feed_values(&mut self, revision: u64) {
        let lines = value_lines(&self.tools.hidl_values);
        let values = self.tools_state.panel_ids.values;
        self.with_bottom_ui(|ui| {
            if let Some(list) = values.and_then(|values| ui.get_mut::<LineList>(values)) {
                list.set_lines(lines);
            }
        });
        self.tools_state.logs.values_seen = Some(revision);
    }

    /// The font of the code is another one.
    pub(in crate::app) fn logs_take_font(&mut self) {
        let face = self.theme.code_font_face();
        let ids = self.tools_state.panel_ids;
        for log in [self.output_panel, ids.console] {
            with_log(&mut self.ui, self.workbench_host, log, |log| log.set_code_font(face.clone()));
        }
        self.with_bottom_ui(|ui| {
            if let Some(list) = ids.values.and_then(|values| ui.get_mut::<LineList>(values)) {
                list.set_code_font(face.clone());
            }
        });
        self.tools_cards_take_font(face);
    }

    /// Opens the console with the beginning of one of its commands typed, so that only the expression is left. An
    /// expression that is there already stays behind it.
    pub(super) fn logs_begin_in_console(&mut self, command: &str) {
        self.dispatch(AppAction::ShowBottomTab(crate::bridge::BottomTab::DebugConsole));
        with_log(&mut self.ui, self.workbench_host, self.tools_state.panel_ids.console, |log| {
            let typed = log.typed();
            let expression = if typed.starts_with(':') { typed.split_once(' ').map_or("", |(_, rest)| rest) } else { typed };
            let begun = format!("{command}{expression}");
            log.set_typed(&begun);
        });
    }

    fn logs_do(&mut self, action: DebugViewAction) {
        let mut out = Vec::new();
        apply_debug_actions(&mut self.tools, vec![action], &mut out);
        self.tools_state.debug_panel_dirty = true;
        self.tools_state.last_gutter_path = None;
        self.queue.extend(out);
    }

    /// Goes where the link leads that was pressed.
    fn logs_follow_link(&mut self, log: WidgetId) {
        let link = self.with_bottom_ui(|ui| ui.get::<LogView>(log).and_then(|log| log.link().cloned())).flatten();
        if let Some(action) = link.and_then(|link| self.terminal_file_link_action(&link)) {
            self.queue.push(action);
        }
    }

    /// Something was pressed or typed in one of the pages of the panel below. True when it was one of these.
    pub(in crate::app) fn logs_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let ids = self.tools_state.panel_ids;
        let is = |page: Option<WidgetId>| page == Some(widget);
        if is(ids.console) {
            match action {
                Action::Submitted(line) => self.logs_do(DebugViewAction::SubmitConsole(line.clone())),
                Action::Custom(what) if what == LogView::CLEAR => self.logs_do(DebugViewAction::ClearConsole),
                Action::Selected(_) => self.logs_follow_link(widget),
                _ => {}
            }
        } else if is(self.output_panel) || is(ids.channels) {
            match action {
                Action::Custom(what) if what == LogView::CLEAR => {
                    let active = self.tools.output.active_channel().clone();
                    self.tools.output.clear(&active);
                }
                Action::Custom(channel) => {
                    let mut channels = self.tools.output.channel_ids();
                    if let Some(at) = channel.parse().ok().filter(|at| *at < channels.len()) {
                        self.tools.output.set_active_channel(channels.swap_remove(at));
                    }
                }
                Action::Selected(_) => self.logs_follow_link(widget),
                _ => {}
            }
        } else if is(ids.values) {
            self.logs_values_pressed(action);
        } else {
            return false;
        }
        self.ui.request_redraw();
        true
    }

    fn logs_values_pressed(&mut self, action: &Action) {
        match LineList::tool(action) {
            Some((_, 0)) => {
                self.tools.refresh_hidl_values();
                self.queue.push(AppAction::RunCommand("hidl.live_values".to_owned()));
                return;
            }
            Some(_) => {
                self.tools_state.pending_clipboard = Some(self.tools.hidl_values.text());
                return;
            }
            None => {}
        }
        let at = match action {
            Action::Selected(at) => *at,
            Action::Command(at) => *at as usize,
            _ => return,
        };
        // The first line only says of when the values are.
        let Some(row) = at.checked_sub(1).and_then(|at| self.tools.hidl_values.rows().get(at)) else {
            return;
        };
        if row.reference > 0 {
            let reference = row.reference;
            if self.tools.hidl_values.toggle(reference) {
                let _ = self.tools.debug.request_variables(reference);
            }
            self.tools.refresh_hidl_values();
        } else {
            self.logs_do(DebugViewAction::AskWhy(asked_name(&row.path)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::debug_console::DebugConsole;

    fn says(log: &LogView) -> Vec<&str> {
        log.lines().map(|line| line.says.as_str()).collect()
    }

    #[test]
    fn a_log_takes_only_what_is_new_and_lets_go_of_what_is_gone() {
        let (mut log, mut shown) = (LogView::new(""), Shown::default());
        let follow = |shown: &mut Shown, log: &mut LogView, first: u64, lines: &[&str]| {
            shown.follow(log, first, lines.iter(), |line| LogLine::new(*line));
        };
        follow(&mut shown, &mut log, 0, &["a", "b"]);
        // A line that is there isn't asked for again, so another text at its number changes nothing.
        follow(&mut shown, &mut log, 0, &["x", "x", "c"]);
        assert_eq!(says(&log), ["a", "b", "c"]);
        follow(&mut shown, &mut log, 2, &["x", "d"]);
        assert_eq!(says(&log), ["c", "d"], "the oldest two are gone");
        follow(&mut shown, &mut log, 3, &["d and on", "e"]);
        assert_eq!(says(&log), ["d and on", "e"], "a line that wasn't at its end goes on");
        follow(&mut shown, &mut log, 5, &[]);
        assert!(log.is_empty(), "somebody emptied it");
        follow(&mut shown, &mut log, 9, &["j"]);
        assert_eq!(says(&log), ["j"], "more came at once than are kept");
    }

    #[test]
    fn the_console_counts_the_lines_that_are_gone() {
        let mut console = DebugConsole::new();
        console.push_result("one\ntwo");
        assert_eq!((console.first(), console.entries().len()), (0, 2));
        console.clear();
        console.push_input("three");
        assert_eq!((console.first(), console.entries().len()), (2, 1));
        assert!(console_line(console.entries().next().expect("a line"), None).is_asked);
    }

    #[test]
    fn a_value_is_asked_for_without_its_scope() {
        assert_eq!(asked_name("Locals/me/items/[0]"), "me.items[0]");
        assert_eq!(asked_name("speed"), "speed");
    }
}
