//! What stands below the tree of the Explorer: the outline of the file in front, and what the Time Machine has of it. Each is a line
//! that says something while it is folded, and none is there without a file.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use horizon::prelude::*;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_layout::{Direction, Fill, Layout, Style};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Ui, Widget, WidgetId};

mod lines;

pub(super) use self::lines::{Line, LineList};
use super::HexApp;
use super::dawn_extras::{Kept, ago, kept_of};
use crate::bridge::SidebarView;
use horizon_ui::look::parts;
use horizon_ui::look::{corner, height, line, space};
use horizon_ui::theme::Tone;
use crate::vcs::diff::{diff_lines, split_diff_lines};
use crate::workspace::{ExplorerPanel, Workspace};

/// The most of the side bar that the lines of a part take, so that the tree and the other part have room as well.
const SHARE: f32 = 0.36;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Outline,
    TimeMachine,
}

impl Part {
    pub(super) const ALL: [Self; 2] = [Self::Outline, Self::TimeMachine];

    const fn name(self) -> &'static str {
        match self {
            Self::Outline => "Outline",
            Self::TimeMachine => "Time Machine",
        }
    }

    /// What it is called in the session.
    const fn key(self) -> &'static str {
        match self {
            Self::Outline => "outline",
            Self::TimeMachine => "time_machine",
        }
    }
}

/// The widgets, all in the user interface of the side bar.
#[derive(Clone, Copy, Debug)]
pub(super) struct Widgets {
    page: WidgetId,
    heads: [WidgetId; 2],
    /// What is seen of each while it is open.
    bodies: [WidgetId; 2],
    saves: WidgetId,
}

/// What the Time Machine has of a file, as it was read last.
struct Saves {
    of: PathBuf,
    kept: Vec<Kept>,
    /// The lines that came and went with each, `None` for the first one. Empty while the part is folded, as nobody sees it.
    lines: Vec<Option<[usize; 2]>>,
}

#[derive(Default)]
pub(super) struct Sections {
    widgets: Option<Widgets>,
    open: [bool; 2],
    /// The file in front, also while its history is compared with it.
    file: Option<PathBuf>,
    saves: Option<Saves>,
    /// What the running thread reads, and whether it counts lines.
    reads: Option<(PathBuf, bool)>,
    /// Something was saved since it was read.
    is_old: bool,
    answers: Option<(Sender<Saves>, Receiver<Saves>)>,
}

impl Sections {
    pub(super) const fn is_open(&self, part: Part) -> bool {
        self.open[part as usize]
    }

    /// The names of the open parts, for the session.
    pub(super) fn said_open(&self) -> Vec<String> {
        Part::ALL.into_iter().filter(|part| self.is_open(*part)).map(|part| part.key().to_owned()).collect()
    }

    pub(super) fn open_said(&mut self, said: &[String]) {
        self.open = Part::ALL.map(|part| said.iter().any(|name| name == part.key()));
    }

    /// Reads what the Time Machine has of the file, when that isn't known yet.
    fn read(&mut self) {
        let Some(file) = self.file.clone() else { return };
        let counts = self.is_open(Part::TimeMachine);
        let is_known = self.saves.as_ref().is_some_and(|saves| saves.of == file && (!counts || saves.lines.len() == saves.kept.len()));
        if self.reads.is_some() || is_known && !self.is_old {
            return;
        }
        let answer = self.answers.get_or_insert_with(mpsc::channel).0.clone();
        let of = file.clone();
        let read = move || {
            let kept = kept_of(&of);
            let lines = if counts { lines_of_each(&kept) } else { Vec::new() };
            let _ = answer.send(Saves { of, kept, lines });
        };
        if std::thread::Builder::new().name("hex-history".to_owned()).spawn(read).is_ok() {
            self.is_old = false;
            self.reads = Some((file, counts));
        }
    }

    /// Takes what a thread has read. `true` when there is something new to show.
    fn take(&mut self) -> bool {
        let Some(saves) = self.answers.as_ref().and_then(|(_, answers)| answers.try_recv().ok()) else { return false };
        self.reads = None;
        // The file in front may be another one by now.
        let is_wanted = self.file.as_ref() == Some(&saves.of);
        if is_wanted {
            self.saves = Some(saves);
        }
        is_wanted
    }
}

/// How many lines came and went with each save, from the newest on. The oldest has nothing to compare it with.
fn lines_of_each(kept: &[Kept]) -> Vec<Option<[usize; 2]>> {
    let mut texts = kept.iter().map(|kept| fs::read_to_string(&kept.file).unwrap_or_default());
    let mut newer = texts.next().unwrap_or_default();
    let mut lines = Vec::with_capacity(kept.len());
    for older in texts {
        let hunks = diff_lines(&split_diff_lines(&older), &split_diff_lines(&newer));
        let count = |of: fn(&crate::vcs::diff::DiffHunk) -> usize| hunks.iter().map(of).sum();
        lines.push(Some([count(|hunk| hunk.new_count), count(|hunk| hunk.old_count)]));
        newer = older;
    }
    lines.resize(kept.len(), None);
    lines
}

/// What holds parts one below the other and is nothing to see itself.
struct Page;

impl Widget for Page {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &Font, _available: Vec2) -> Vec2 {
        Vec2::ZERO
    }

    fn paint(&self, _ctx: &mut Paint<'_>) {}
}

/// The line with the name of a part, which folds it.
struct Head {
    part: Part,
    says: String,
    is_open: bool,
}

impl Widget for Head {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x, height::HEAD + line::THIN)
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        bounds.contains(point).then_some(Cursor::Pointer)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (t, area) = (ctx.theme, ctx.bounds);
        ctx.canvas.fill_rect(area, t.panel());
        parts::rule(ctx.canvas, t, area.x, area.y, area.width);
        let place = Rect::new(area.x + space::NEAR, area.y + line::THIN + space::TIGHT, area.width - space::NEAR * 2.0, area.height - line::THIN - space::TIGHT * 2.0);
        if ctx.hovered {
            parts::row(ctx.canvas, t, place, false, 1.0);
        }
        if ctx.focus_visible() {
            parts::ring(ctx.canvas, t, place, corner::FIELD);
        }
        let words = Rect::new(area.x + space::EDGE, place.y, (area.width - space::EDGE * 2.0).max(0.0), place.height);
        parts::part(ctx.canvas, ctx.font, t, words, self.part.name(), &self.says, self.is_open);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let is_pressed = match &event.event {
            InputEvent::Pointer(pointer) => {
                pointer.phase == Phase::Down && pointer.button == MouseButton::Left && ctx.bounds.contains(pointer.position)
            }
            InputEvent::Key { key: Key::Enter | Key::KeypadEnter | Key::Space, down: true, .. } => ctx.focused,
            _ => false,
        };
        if is_pressed {
            ctx.emit(Action::Pressed);
            ctx.consume();
            ctx.redraw();
        }
    }
}

/// One below the other, as wide as the page and `high`.
fn below(high: f32) -> Style {
    Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), fill: Fill::Horizontal, size: vec2(0.0, high), ..Style::default() }
}

impl HexApp {
    /// Puts the Explorer into the side bar, with the parts below it.
    pub(super) fn sections_mount(&mut self) {
        let open = self.sections.open;
        let made = self.with_sidebar_ui(|ui| {
            let page = ui.add(Page);
            let stack = Layout::Stack { direction: Direction::Vertical, spacing: 0.0, stretch: true };
            ui.set_style(
                page,
                Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), fill: Fill::Both, layout: stack, ..Style::default() },
            );
            let tree = ui.add_child(page, ExplorerPanel::new(Workspace::default()));
            // It has the room that the parts leave, however many files it shows.
            ui.set_style(tree, Style { grow: 1.0, ..below(1.0) });
            let part = |ui: &mut Ui, part: Part| {
                let head = ui.add_child(page, Head { part, says: String::new(), is_open: open[part as usize] });
                ui.set_style(head, below(height::HEAD + line::THIN));
                head
            };
            let outline_head = part(ui, Part::Outline);
            let outline = ui.add_child(page, super::outline::OutlineKeys);
            let saves_head = part(ui, Part::TimeMachine);
            let saves = ui.add_child(page, LineList::new("It is kept from the next save on", Some("Put Back")));
            for body in [outline, saves] {
                ui.set_style(body, below(1.0));
                ui.set_visible(body, false);
            }
            for head in [outline_head, saves_head] {
                ui.set_visible(head, false);
            }
            (tree, Widgets { page, heads: [outline_head, saves_head], bodies: [outline, saves], saves })
        });
        if let Some((tree, widgets)) = made {
            self.explorer_panel = Some(tree);
            self.sections.widgets = Some(widgets);
            self.outline_build(widgets.bodies[Part::Outline as usize]);
        }
    }

    pub(super) fn sections_page(&self) -> Option<WidgetId> {
        self.sections.widgets.map(|widgets| widgets.page)
    }

    /// Whether somebody sees the lines of a part.
    pub(super) fn sections_shows(&self, part: Part) -> bool {
        self.sections.is_open(part) && self.sidebar_shows(SidebarView::Explorer)
    }

    pub(super) fn sections_open(&mut self, part: Part, is_open: bool) {
        self.sections.open[part as usize] = is_open;
        self.ui.request_redraw();
    }

    /// The Time Machine has something new of `path`.
    pub(super) fn sections_saved(&mut self, path: &Path) {
        self.sections.is_old |= self.sections.file.as_deref() == Some(path);
    }

    /// Keeps the parts in step with the file in front. Once a frame.
    pub(super) fn sections_tick(&mut self) {
        // What is compared with the history of a file is a page of its own, and the history stays.
        if !self.editor.active_tab().is_some_and(|tab| tab.is_diff()) {
            let file = self.editor.active_path().map(Path::to_path_buf);
            if self.sections.file != file {
                self.sections.file = file;
                self.sections.saves = None;
            }
        }
        let Some(widgets) = self.sections.widgets.filter(|_| self.sidebar_shows(SidebarView::Explorer)) else { return };
        let Some(outline) = self.outline_list() else { return };
        let lists = [outline, widgets.saves];
        self.sections.read();
        let is_new = self.sections.take();
        if self.sections.reads.is_some() {
            self.ui.request_redraw();
        }
        let has_file = self.sections.file.is_some();
        let open = self.sections.open;
        let saves = self.sections.saves.as_ref();
        let newest = saves.and_then(|saves| saves.kept.first());
        let says = [
            if open[0] { String::new() } else { self.outline_says() },
            newest.filter(|_| !open[1]).map_or_else(String::new, |newest| format!("saved {}", ago(newest.when))),
        ];
        let rows = saves.filter(|_| is_new).map(|saves| {
            let lines = saves.lines.iter().copied().chain(std::iter::repeat(None));
            saves.kept.iter().zip(lines).map(|(kept, lines)| save_line(kept, lines)).collect::<Vec<_>>()
        });
        let is_seen = Part::ALL.map(|part| has_file && open[part as usize]);
        // What each body is high: all of its lines, as far as there is room.
        let high = |ui: &Ui, at: usize| {
            let most = ui.bounds(widgets.page).map_or(0.0, |page| (page.height * SHARE).floor());
            let list = ui.get::<LineList>(lists[at]).map_or(0.0, LineList::whole);
            (list + if at == Part::Outline as usize { super::outline::FILTER_H } else { 0.0 }).min(most)
        };
        let stands = self.read_sidebar_ui(|ui| {
            (0..Part::ALL.len()).all(|at| {
                ui.is_visible(widgets.heads[at]) == has_file
                    && ui.is_visible(widgets.bodies[at]) == is_seen[at]
                    && ui.style(widgets.bodies[at]).is_some_and(|style| style.size.y == high(ui, at))
                    && ui.get::<Head>(widgets.heads[at]).is_some_and(|head| head.says == says[at] && head.is_open == open[at])
            })
        });
        // A window whose widgets nobody touches isn't drawn again.
        if rows.is_none() && stands == Some(true) {
            return;
        }
        self.with_sidebar_ui(|ui| {
            if let Some(rows) = rows
                && let Some(list) = ui.get_mut::<LineList>(widgets.saves)
            {
                list.set_lines(rows);
            }
            for at in 0..Part::ALL.len() {
                let high = high(ui, at);
                ui.set_visible(widgets.heads[at], has_file);
                ui.set_visible(widgets.bodies[at], is_seen[at]);
                if let Some(style) = ui.style_mut(widgets.bodies[at]) {
                    style.size.y = high;
                }
                if let Some(head) = ui.get_mut::<Head>(widgets.heads[at]) {
                    head.says.clone_from(&says[at]);
                    head.is_open = open[at];
                }
            }
        });
    }

    /// Actions of the parts. `true` when `widget` is one of them.
    pub(super) fn sections_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(widgets) = self.sections.widgets else { return false };
        if let Some(part) = Part::ALL.into_iter().find(|part| widgets.heads[*part as usize] == widget) {
            if matches!(action, Action::Pressed) {
                self.sections_open(part, !self.sections.is_open(part));
            }
            return true;
        }
        if widget != widgets.saves {
            return false;
        }
        let kept = |at: usize| Some(self.sections.saves.as_ref()?.kept.get(at)?.file.clone());
        match action {
            Action::Selected(at) => {
                if let Some(file) = kept(*at) {
                    self.dawn_history_compare(&file);
                }
            }
            Action::Custom(at) => {
                if let Some(file) = at.parse().ok().and_then(kept) {
                    self.dawn_history_restore(&file);
                }
            }
            _ => {}
        }
        true
    }
}

fn save_line(kept: &Kept, lines: Option<[usize; 2]>) -> Line {
    let says = match lines {
        Some([came, went]) => [(came, '+', Tone::Success), (went, '\u{2212}', Tone::Danger)]
            .into_iter()
            .filter(|(count, ..)| *count > 0)
            .map(|(count, sign, tone)| (format!("{sign}{count}"), tone))
            .collect(),
        None => Vec::new(),
    };
    Line { sign: None, name: ago(kept.when), says, depth: 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_save_says_what_came_and_went_with_it() {
        let folder = std::env::temp_dir().join(format!("hex-saves-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        let texts = ["one\ntwo\nthree\nfour\n", "one\nthree\nfour\n", "one\n2\n"];
        let kept: Vec<Kept> = texts
            .iter()
            .enumerate()
            .map(|(at, text)| {
                let file = folder.join(format!("{at}.snap"));
                fs::write(&file, text).expect("a save");
                Kept { file, when: 0, bytes: text.len() as u64 }
            })
            .collect();
        assert_eq!(lines_of_each(&kept), [Some([1, 0]), Some([2, 1]), None]);
        assert!(lines_of_each(&[]).is_empty());
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn the_session_knows_the_open_parts_by_name() {
        let mut sections = Sections::default();
        sections.open_said(&["time_machine".to_owned(), "something else".to_owned()]);
        assert!(sections.is_open(Part::TimeMachine) && !sections.is_open(Part::Outline));
        assert_eq!(sections.said_open(), ["time_machine"]);
    }
}
