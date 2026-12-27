//! The task picker: the `tasks.hor` tasks of the workspace (and the suggested ones) grouped as
//! Build, Test, Run and Watch, filtered by what is typed, each with how it last ended. A choice
//! becomes a [`TaskPlan`] (dependencies first), which the host runs in a terminal tab.
//!
//! [`TaskPicker`] is the model and [`TaskPickerPanel`] the widget over it; the widget emits
//! `AppAction::RunCommand("tasks.run:<tab id>")`, which `HexApp` answers by finding the task with
//! that [`HexTask::tab_id`] and running its plan (see [`TaskPicker::run_command_for`] and
//! [`task_for_run_command`]).

use horizon::ui::controls::ListRow;
use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

use crate::bridge::AppAction;
use crate::tools::tasks::{HexTask, TaskGroup, TaskManager, TaskPlan, TaskRunState};

/// The prefix of the command a picked task is run with.
pub const RUN_COMMAND_PREFIX: &str = "tasks.run:";

/// Which section of the picker a task is listed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PickerGroup {
    Build,
    Test,
    Run,
    /// Rebuilds or reruns when files change (`dotnet watch`, `cargo watch`, `--watch`).
    Watch,
    Other,
}

impl PickerGroup {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Test => "Test",
            Self::Run => "Run",
            Self::Watch => "Watch",
            Self::Other => "Other",
        }
    }

    /// The group a task is listed under: a `watch` group, or a command that watches, is Watch
    /// whatever its group says.
    pub fn of(task: &HexTask) -> Self {
        if is_watch(task) {
            return Self::Watch;
        }
        match &task.group {
            TaskGroup::Build => Self::Build,
            TaskGroup::Test => Self::Test,
            TaskGroup::Run => Self::Run,
            TaskGroup::Custom(_) => Self::Other,
        }
    }
}

/// Whether a task keeps running and reacts to file changes.
pub fn is_watch(task: &HexTask) -> bool {
    if task.group.as_str().eq_ignore_ascii_case("watch") {
        return true;
    }
    let command = task.command.to_ascii_lowercase();
    command.split_whitespace().any(|word| {
        matches!(word, "watch" | "--watch" | "-w" | "--watch-all" | "serve" | "--serve")
            || word.starts_with("--watch=")
    }) || task.name.to_ascii_lowercase().contains("watch")
}

/// One listed task with how it last ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEntry {
    pub task: HexTask,
    pub group: PickerGroup,
    pub state: TaskRunState,
}

impl TaskEntry {
    /// The state as a short word for the row.
    pub fn state_label(&self) -> String {
        match self.state {
            TaskRunState::Idle => String::new(),
            TaskRunState::Running => "running".to_owned(),
            TaskRunState::Succeeded(_) => "ok".to_owned(),
            TaskRunState::Failed(code) => format!("failed {code}"),
        }
    }
}

/// What the picker lists, filtered and ordered, and which row is chosen.
#[derive(Debug, Clone, Default)]
pub struct TaskPicker {
    entries: Vec<TaskEntry>,
    filter: String,
    /// Index into [`TaskPicker::visible`].
    selected: usize,
}

impl TaskPicker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lists `tasks` with the run state `manager` knows for each. The chosen row stays on the same
    /// task when it is still there.
    pub fn set_tasks(&mut self, tasks: &[HexTask], manager: &TaskManager) {
        let chosen = self.selected_task().map(HexTask::tab_id);
        self.entries = tasks
            .iter()
            .map(|task| TaskEntry {
                group: PickerGroup::of(task),
                state: manager.run_state(&task.tab_id()),
                task: task.clone(),
            })
            .collect();
        self.entries.sort_by(|a, b| {
            (a.group, !a.task.is_default, a.task.name.to_ascii_lowercase())
                .cmp(&(b.group, !b.task.is_default, b.task.name.to_ascii_lowercase()))
        });
        self.selected = chosen
            .and_then(|id| self.visible().iter().position(|e| e.task.tab_id() == id))
            .unwrap_or(0);
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, filter: impl Into<String>) {
        self.filter = filter.into();
        self.selected = 0;
    }

    /// The entries the filter lets through, in listing order.
    pub fn visible(&self) -> Vec<&TaskEntry> {
        self.entries
            .iter()
            .filter(|e| matches_filter(&self.filter, e))
            .collect()
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn select(&mut self, index: usize) {
        let count = self.visible().len();
        self.selected = index.min(count.saturating_sub(1));
    }

    /// Moves the choice by `delta` rows, wrapping round the list.
    pub fn move_selection(&mut self, delta: isize) {
        let count = self.visible().len() as isize;
        if count == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(count) as usize;
    }

    pub fn selected_task(&self) -> Option<&HexTask> {
        self.visible().get(self.selected).map(|e| &e.task)
    }

    /// The command that runs `task`.
    pub fn run_command_for(task: &HexTask) -> String {
        format!("{RUN_COMMAND_PREFIX}{}", task.tab_id())
    }

    /// The plan of the chosen task, dependencies first. `all_tasks` is every known task (the plan
    /// follows `depends_on` through them).
    pub fn plan(
        &self,
        manager: &TaskManager,
        all_tasks: &[HexTask],
        powershell: bool,
    ) -> Result<TaskPlan, String> {
        let task = self
            .selected_task()
            .ok_or_else(|| "No task is chosen.".to_owned())?;
        manager.build_plan(all_tasks, task, powershell)
    }

    /// The sections with their tasks, for a plain list (the empty ones left out).
    pub fn grouped(&self) -> Vec<(PickerGroup, Vec<&TaskEntry>)> {
        let mut out: Vec<(PickerGroup, Vec<&TaskEntry>)> = Vec::new();
        for entry in self.visible() {
            match out.last_mut() {
                Some((group, list)) if *group == entry.group => list.push(entry),
                _ => out.push((entry.group, vec![entry])),
            }
        }
        out
    }
}

/// The task a `tasks.run:<tab id>` command names.
pub fn task_for_run_command<'a>(command: &str, tasks: &'a [HexTask]) -> Option<&'a HexTask> {
    let tab_id = command.strip_prefix(RUN_COMMAND_PREFIX)?;
    tasks.iter().find(|t| t.tab_id() == tab_id).or_else(|| {
        // a bare name, as typed in a keybinding or the command palette
        tasks.iter().find(|t| t.name == tab_id)
    })
}

/// Every word of the filter appears in the task's name, group, command or folder.
fn matches_filter(filter: &str, entry: &TaskEntry) -> bool {
    let filter = filter.trim();
    if filter.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} {} {}",
        entry.task.name,
        entry.group.label(),
        entry.task.command,
        entry.task.folder
    )
    .to_ascii_lowercase();
    filter
        .to_ascii_lowercase()
        .split_whitespace()
        .all(|word| hay.contains(word))
}

// ===========================================================================
// Widget
// ===========================================================================

const ROW_H: f32 = ListRow::HEIGHT;
const FILTER_H: f32 = 28.0;
const FONT_PX: f32 = 12.5;
const SMALL_PX: f32 = 11.0;
const PAD_X: f32 = 8.0;

#[derive(Debug, Clone)]
enum PickerRow {
    Header(PickerGroup, usize),
    Task(usize),
}

/// What is typed to narrow the list, with its caret in bytes, always between two characters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct InputLine {
    text: String,
    caret: usize,
}

impl InputLine {
    fn take(&mut self) -> String {
        self.caret = 0;
        std::mem::take(&mut self.text)
    }

    /// Inserts typed or pasted text at the caret; control characters and line breaks go.
    fn insert(&mut self, incoming: &str) {
        let clean: String = incoming
            .chars()
            .map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        if clean.is_empty() {
            return;
        }
        self.text.insert_str(self.caret, &clean);
        self.caret += clean.len();
    }

    fn backspace(&mut self) {
        if self.caret == 0 {
            return;
        }
        let start = self.previous_boundary(self.caret);
        self.text.replace_range(start..self.caret, "");
        self.caret = start;
    }

    fn delete(&mut self) {
        if self.caret >= self.text.len() {
            return;
        }
        let end = self.next_boundary(self.caret);
        self.text.replace_range(self.caret..end, "");
    }

    fn left(&mut self) {
        self.caret = self.previous_boundary(self.caret);
    }

    fn right(&mut self) {
        self.caret = self.next_boundary(self.caret);
    }

    fn home(&mut self) {
        self.caret = 0;
    }

    fn end(&mut self) {
        self.caret = self.text.len();
    }

    fn previous_boundary(&self, from: usize) -> usize {
        self.text[..from]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self, from: usize) -> usize {
        self.text[from..]
            .chars()
            .next()
            .map_or(self.text.len(), |c| from + c.len_utf8())
    }
}

/// The picker as a list with a filter line: type to narrow, Up/Down to choose, Enter to run,
/// Escape to clear the filter.
pub struct TaskPickerPanel {
    picker: TaskPicker,
    input: InputLine,
    scroll_y: f32,
    hover_row: Option<usize>,
    app_actions: Vec<AppAction>,
}

impl Default for TaskPickerPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskPickerPanel {
    pub fn new() -> Self {
        Self {
            picker: TaskPicker::new(),
            input: InputLine::default(),
            scroll_y: 0.0,
            hover_row: None,
            app_actions: Vec::new(),
        }
    }

    pub fn picker(&self) -> &TaskPicker {
        &self.picker
    }

    /// Refreshes the list from the tasks and what they last did.
    pub fn set_tasks(&mut self, tasks: &[HexTask], manager: &TaskManager) {
        self.picker.set_tasks(tasks, manager);
    }

    pub fn drain_app_actions(&mut self) -> Vec<AppAction> {
        std::mem::take(&mut self.app_actions)
    }

    fn rows(&self) -> Vec<PickerRow> {
        let visible = self.picker.visible();
        let mut rows = Vec::new();
        let mut last_group = None;
        for (i, entry) in visible.iter().enumerate() {
            if last_group != Some(entry.group) {
                let count = visible.iter().filter(|e| e.group == entry.group).count();
                rows.push(PickerRow::Header(entry.group, count));
                last_group = Some(entry.group);
            }
            rows.push(PickerRow::Task(i));
        }
        rows
    }

    fn list_rect(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x,
            bounds.y + FILTER_H,
            bounds.width,
            (bounds.height - FILTER_H).max(0.0),
        )
    }

    fn run_selected(&mut self) {
        if let Some(task) = self.picker.selected_task() {
            let command = TaskPicker::run_command_for(task);
            self.app_actions.push(AppAction::RunCommand(command));
        }
    }

    fn sync_filter(&mut self) {
        let text = self.input.text.clone();
        self.picker.set_filter(text);
        self.scroll_y = 0.0;
    }

    /// Keeps the chosen row on screen.
    fn reveal_selection(&mut self, list: Rect) {
        let rows = self.rows();
        let Some(at) = rows
            .iter()
            .position(|r| matches!(r, PickerRow::Task(i) if *i == self.picker.selected_index()))
        else {
            return;
        };
        let top = at as f32 * ROW_H;
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if top + ROW_H > self.scroll_y + list.height {
            self.scroll_y = top + ROW_H - list.height;
        }
    }
}

impl Widget for TaskPickerPanel {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(240.0), available.y.max(140.0))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        self.hover_row.map(|_| Cursor::Pointer)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        ctx.canvas.fill_rect(bounds, ctx.theme.background);

        let bar = Rect::new(bounds.x, bounds.y, bounds.width, FILTER_H);
        ctx.canvas.fill_rect(bar, ctx.theme.elevated);
        ctx.canvas.fill_rect(
            Rect::new(bar.x, bar.y + FILTER_H - 1.0, bar.width, 1.0),
            ctx.theme.border,
        );
        let hint = if self.input.text.is_empty() {
            "Filter tasks (build, test, watch, name...)"
        } else {
            self.input.text.as_str()
        };
        ctx.canvas.text(
            ctx.font,
            hint,
            Vec2::new(bar.x + PAD_X, bar.y + 7.0),
            FONT_PX,
            if self.input.text.is_empty() {
                ctx.theme.muted
            } else {
                ctx.theme.text
            },
        );
        if ctx.focused {
            let caret = bar.x + PAD_X + ctx.font.measure(&self.input.text[..self.input.caret], FONT_PX).x;
            ctx.canvas.fill_rect(
                Rect::new(caret, bar.y + 6.0, 1.5, FILTER_H - 12.0),
                ctx.theme.accent,
            );
        }

        let list = Self::list_rect(bounds);
        let visible = self.picker.visible();
        let rows = self.rows();
        let max_scroll = (rows.len() as f32 * ROW_H - list.height).max(0.0);
        let scroll = self.scroll_y.clamp(0.0, max_scroll);
        ctx.canvas.clipped(list, |c| {
            if visible.is_empty() {
                let text = if self.picker.is_empty() {
                    "No tasks yet. Configure Tasks in the Run menu sets some up."
                } else {
                    "No task matches."
                };
                c.text(
                    ctx.font,
                    text,
                    Vec2::new(list.x + PAD_X, list.y + 5.0),
                    SMALL_PX,
                    ctx.theme.muted,
                );
            }
            let mut y = list.y - scroll;
            for (idx, row) in rows.iter().enumerate() {
                let rect = Rect::new(list.x, y, list.width, ROW_H);
                y += ROW_H;
                if rect.y + rect.height < list.y || rect.y > list.y + list.height {
                    continue;
                }
                match row {
                    PickerRow::Header(group, count) => {
                        c.fill_rect(rect, ctx.theme.surface.with_alpha(0.65));
                        c.text(
                            ctx.font,
                            &format!("{}  {count}", group.label().to_ascii_uppercase()),
                            Vec2::new(rect.x + PAD_X, rect.y + 4.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                    }
                    PickerRow::Task(i) => {
                        let Some(entry) = visible.get(*i) else {
                            continue;
                        };
                        let chosen = *i == self.picker.selected_index();
                        let hovered = self.hover_row == Some(idx);
                        ListRow::paint_state(c, ctx.theme, rect, chosen, hovered);
                        let name = if entry.task.is_default {
                            format!("{} *", entry.task.name)
                        } else {
                            entry.task.name.clone()
                        };
                        c.text(
                            ctx.font,
                            &name,
                            Vec2::new(rect.x + 16.0, rect.y + 3.0),
                            FONT_PX,
                            ctx.theme.text,
                        );
                        let state = entry.state_label();
                        let state_color = match entry.state {
                            TaskRunState::Running => Color::rgba(0.95, 0.72, 0.25, 1.0),
                            TaskRunState::Succeeded(_) => ctx.theme.success,
                            TaskRunState::Failed(_) => ctx.theme.danger,
                            TaskRunState::Idle => ctx.theme.muted,
                        };
                        let tail = if state.is_empty() {
                            entry.task.command.clone()
                        } else {
                            state.clone()
                        };
                        let tw = ctx.font.measure(&tail, SMALL_PX).x.min(rect.width * 0.5);
                        let name_w = ctx.font.measure(&name, FONT_PX).x;
                        if rect.x + 16.0 + name_w + 12.0 + tw <= rect.x + rect.width {
                            c.text(
                                ctx.font,
                                &tail,
                                Vec2::new(rect.x + rect.width - tw - PAD_X, rect.y + 4.0),
                                SMALL_PX,
                                if state.is_empty() { ctx.theme.muted } else { state_color },
                            );
                        }
                    }
                }
            }
        });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let list = Self::list_rect(ctx.bounds);
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let hover = if list.contains(*pos) {
                    let idx = ((pos.y - list.y + self.scroll_y) / ROW_H).floor() as isize;
                    (idx >= 0 && (idx as usize) < self.rows().len()).then_some(idx as usize)
                } else {
                    None
                };
                if hover != self.hover_row {
                    self.hover_row = hover;
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if list.contains(event.mouse) => {
                let max = (self.rows().len() as f32 * ROW_H - list.height).max(0.0);
                let delta = scroll.pixels(Vec2::new(list.width, list.height)).y;
                self.scroll_y = (self.scroll_y - delta).clamp(0.0, max);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Pointer(ptr) if ptr.phase == Phase::Down && ptr.button == MouseButton::Left => {
                if !ctx.bounds.contains(ptr.position) {
                    return;
                }
                ctx.focus();
                ctx.consume();
                if list.contains(ptr.position) {
                    let idx = ((ptr.position.y - list.y + self.scroll_y) / ROW_H).floor() as isize;
                    if idx >= 0
                        && let Some(PickerRow::Task(i)) = self.rows().get(idx as usize).cloned()
                    {
                        self.picker.select(i);
                        self.run_selected();
                    }
                }
                ctx.redraw();
            }
            InputEvent::Key { key, down: true, .. } => {
                match *key {
                    Key::Enter | Key::KeypadEnter => self.run_selected(),
                    Key::Escape => {
                        self.input.take();
                        self.sync_filter();
                    }
                    Key::Up => self.picker.move_selection(-1),
                    Key::Down => self.picker.move_selection(1),
                    Key::Backspace => {
                        self.input.backspace();
                        self.sync_filter();
                    }
                    Key::Delete => {
                        self.input.delete();
                        self.sync_filter();
                    }
                    Key::Left => self.input.left(),
                    Key::Right => self.input.right(),
                    Key::Home => self.input.home(),
                    Key::End => self.input.end(),
                    _ => return,
                }
                self.reveal_selection(list);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Text(text) | InputEvent::Paste(text) => {
                self.input.insert(text.lines().next().unwrap_or(""));
                self.sync_filter();
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_is_changed_between_two_characters() {
        let mut line = InputLine::default();
        line.insert("h\u{e9}llo");
        line.left();
        line.backspace();
        assert_eq!(line.text, "h\u{e9}lo");
        line.insert("\u{e9}\n");
        assert_eq!(line.text, "h\u{e9}l\u{e9} o");
    }
    use std::path::PathBuf;

    use crate::tools::tasks::TaskTerminal;

    fn task(name: &str, command: &str, group: TaskGroup, is_default: bool) -> HexTask {
        HexTask {
            name: name.to_owned(),
            command: command.to_owned(),
            folder: String::new(),
            group,
            is_default,
            depends_on: String::new(),
            terminal: TaskTerminal::Panel,
            root: PathBuf::from("."),
        }
    }

    #[test]
    fn a_watching_command_is_listed_under_watch() {
        let t = task("dev", "dotnet watch run", TaskGroup::Run, false);
        assert_eq!(PickerGroup::of(&t), PickerGroup::Watch);
        let t = task("go", "cargo run", TaskGroup::Run, false);
        assert_eq!(PickerGroup::of(&t), PickerGroup::Run);
    }

    #[test]
    fn the_filter_narrows_and_the_choice_wraps() {
        let manager = TaskManager::default();
        let mut picker = TaskPicker::new();
        picker.set_tasks(
            &[
                task("build", "cargo build", TaskGroup::Build, true),
                task("test", "cargo test", TaskGroup::Test, false),
                task("watch tests", "cargo watch -x test", TaskGroup::Custom("watch".into()), false),
            ],
            &manager,
        );
        assert_eq!(picker.visible().len(), 3);
        picker.set_filter("test");
        assert_eq!(picker.visible().len(), 2);
        picker.move_selection(-1);
        assert_eq!(picker.selected_task().map(|t| t.name.as_str()), Some("watch tests"));
        let tasks = [task("build", "cargo build", TaskGroup::Build, true)];
        let found = task_for_run_command(
            &TaskPicker::run_command_for(&task("build", "cargo build", TaskGroup::Build, true)),
            &tasks,
        );
        assert!(found.is_some());
    }
}
