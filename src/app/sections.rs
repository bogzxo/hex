//! What stands below the tree of the Explorer: the outline of the file in front, and what the Time Machine has of it. Each is a line
//! that says something while it is folded, and none is there without a file.

mod time_machine;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use horizon::prelude::*;
use horizon_layout::{Direction, Fill, Layout, Style};
use horizon_ui::panels::{Collapsible, Panel};
use horizon_ui::{Action, Ui, WidgetId};

use super::HexApp;
use super::outline::OutlinePanel;
use self::time_machine::TimeMachinePanel;
use super::dawn_extras::{Kept, ago, kept_of, now_unix_ms};
use super::waits::ago_turns_in;
use crate::answers::{Teller, channel};
use crate::bridge::SidebarView;
use horizon_ui::look::{height, line};
use horizon_ui::theme::SurfaceRole;
use crate::vcs::diff::{diff_lines, split_diff_lines};
use crate::workspace::ExplorerPanel;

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
}

/// What a thread has read of the Time Machine.
struct Saves {
    of: PathBuf,
    kept: Vec<Kept>,
    /// The lines that came and went with each, `None` for the first one. Empty while the part is folded, as nobody sees it.
    lines: Vec<Option<[usize; 2]>>,
}

#[derive(Clone, Copy)]
struct Known {
    /// When the last one was.
    newest: Option<u64>,
    /// The lines that came and went are counted.
    is_counted: bool,
}

#[derive(Default)]
pub(super) struct Sections {
    widgets: Option<Widgets>,
    open: [bool; 2],
    /// The file in front, also while its history is compared with it.
    file: Option<PathBuf>,
    /// What is known of the saves of `file`. They themselves are in the panel.
    known: Option<Known>,
    /// What the running thread reads, and whether it counts lines.
    reads: Option<(PathBuf, bool)>,
    /// Something was saved since it was read.
    is_old: bool,
    answers: Option<(Teller<Saves>, Receiver<Saves>)>,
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
        let is_known = self.known.is_some_and(|known| !counts || known.is_counted);
        if self.reads.is_some() || is_known && !self.is_old {
            return;
        }
        let answer = self.answers.get_or_insert_with(channel).0.clone();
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

    /// Takes what a thread has read, when it is about the file in front.
    fn take(&mut self) -> Option<Saves> {
        let saves = self.answers.as_ref().and_then(|(_, answers)| answers.try_recv().ok())?;
        self.reads = None;
        if self.file.as_ref() != Some(&saves.of) {
            return None;
        }
        self.known = Some(Known { newest: saves.kept.first().map(|kept| kept.when), is_counted: saves.lines.len() == saves.kept.len() });
        Some(saves)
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

/// One below the other, as wide as the page and `high`.
fn below(high: f32) -> Style {
    Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), fill: Fill::Horizontal, size: vec2(0.0, high), ..Style::default() }
}

impl HexApp {
    /// Puts the Explorer into the side bar, with the parts below it.
    pub(super) fn sections_mount(&mut self) {
        let open = self.sections.open;
        let made = self.with_sidebar_ui(|ui| {
            // Its color is that of the theme, also of the next one.
            let mut ground = Panel::new();
            (ground.surface, ground.outline) = (Some(SurfaceRole::Panel), Some(Color::TRANSPARENT));
            let page = ui.add(ground);
            let stack = Layout::Stack { direction: Direction::Vertical, spacing: 0.0, stretch: true };
            ui.set_style(
                page,
                Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), fill: Fill::Both, layout: stack, ..Style::default() },
            );
            let tree = ui.add_child(page, ExplorerPanel::default());
            // It has the room that the parts leave, however many files it shows.
            ui.set_style(tree, Style { grow: 1.0, ..below(1.0) });
            let part = |ui: &mut Ui, part: Part| {
                // The lines are a list of their own beside it, which scrolls, so it has nothing in it to fold.
                let head = Collapsible::new(part.name()).with_rule().with_expanded(open[part as usize]);
                let head = ui.add_child(page, head);
                ui.set_style(head, below(height::HEAD + line::THIN));
                head
            };
            let outline_head = part(ui, Part::Outline);
            let outline = ui.add_child(page, OutlinePanel::default());
            let saves_head = part(ui, Part::TimeMachine);
            let saves = ui.add_child(page, TimeMachinePanel::default());
            for body in [outline, saves] {
                ui.set_style(body, below(1.0));
                ui.set_visible(body, false);
            }
            for head in [outline_head, saves_head] {
                ui.set_visible(head, false);
            }
            (tree, Widgets { page, heads: [outline_head, saves_head], bodies: [outline, saves] })
        });
        if let Some((tree, widgets)) = made {
            self.explorer_panel = Some(tree);
            self.sections.widgets = Some(widgets);
            self.outline_read_again();
        }
    }

    pub(super) fn sections_body(&self, part: Part) -> Option<WidgetId> {
        self.sections.widgets.map(|widgets| widgets.bodies[part as usize])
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

    /// How long until the times of the saves in the Explorer read differently.
    pub(super) fn sections_turn_in(&self) -> Option<Duration> {
        let newest = self.sections.known.and_then(|known| known.newest).filter(|_| self.sidebar_shows(SidebarView::Explorer))?;
        Some(ago_turns_in(now_unix_ms().saturating_sub(newest) / 1000))
    }

    /// Keeps the parts in step with the file in front. Once a frame.
    pub(super) fn sections_tick(&mut self) {
        // What is compared with the history of a file is a page of its own, and the history stays.
        if !self.editor.active_tab().is_some_and(|tab| tab.is_diff()) {
            let file = self.editor.active_path().map(Path::to_path_buf);
            if self.sections.file != file {
                self.sections.file = file;
                self.sections.known = None;
            }
        }
        let Some(widgets) = self.sections.widgets.filter(|_| self.sidebar_shows(SidebarView::Explorer)) else { return };
        self.sections.read();
        let read = self.sections.take();
        let has_file = self.sections.file.is_some();
        let open = self.sections.open;
        let newest = self.sections.known.and_then(|known| known.newest);
        let says = [
            if open[0] { String::new() } else { self.outline_says() },
            newest.filter(|_| !open[1]).map_or_else(String::new, |newest| format!("saved {}", ago(newest))),
        ];
        let is_seen = Part::ALL.map(|part| has_file && open[part as usize]);
        // What each body is high: all of its lines, as far as there is room.
        let high = |ui: &Ui, at: usize| {
            let page = ui.bounds(widgets.page).unwrap_or(Rect::ZERO);
            let high = if at == Part::Outline as usize {
                ui.get::<OutlinePanel>(widgets.bodies[at]).map(|outline| outline.height_with(page.width, usize::MAX))
            } else {
                ui.get::<TimeMachinePanel>(widgets.bodies[at]).map(|saves| saves.height_with(page.width, usize::MAX))
            };
            high.unwrap_or(0.0).min((page.height * SHARE).floor())
        };
        let stands = self.read_sidebar_ui(|ui| {
            (0..Part::ALL.len()).all(|at| {
                ui.is_visible(widgets.heads[at]) == has_file
                    && ui.is_visible(widgets.bodies[at]) == is_seen[at]
                    && ui.style(widgets.bodies[at]).is_some_and(|style| style.size.y == high(ui, at))
                    && ui.get::<Collapsible>(widgets.heads[at]).is_some_and(|head| head.says == says[at] && head.is_expanded() == open[at])
            })
        });
        // A window whose widgets nobody touches isn't drawn again.
        if read.is_none() && stands == Some(true) {
            return;
        }
        self.with_sidebar_ui(|ui| {
            if let Some(read) = read
                && let Some(saves) = ui.get_mut::<TimeMachinePanel>(widgets.bodies[Part::TimeMachine as usize])
            {
                saves.set(read.kept, read.lines);
            }
            for at in 0..Part::ALL.len() {
                let high = high(ui, at);
                ui.set_visible(widgets.heads[at], has_file);
                ui.set_visible(widgets.bodies[at], is_seen[at]);
                if let Some(style) = ui.style_mut(widgets.bodies[at]) {
                    style.size.y = high;
                }
                if let Some(head) = ui.get_mut::<Collapsible>(widgets.heads[at]) {
                    head.says.clone_from(&says[at]);
                    head.set_expanded(open[at]);
                }
            }
        });
    }

    /// Actions of the parts. `true` when `widget` is one of them.
    pub(super) fn sections_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(widgets) = self.sections.widgets else { return false };
        if let Some(part) = Part::ALL.into_iter().find(|part| widgets.heads[*part as usize] == widget) {
            let head = widget;
            let is_open = self.read_sidebar_ui(|ui| ui.get::<Collapsible>(head).map(Collapsible::is_expanded)).flatten();
            if let Some(is_open) = is_open.filter(|_| matches!(action, Action::Changed)) {
                self.sections_open(part, is_open);
            }
            return true;
        }
        if widget != widgets.bodies[Part::TimeMachine as usize] {
            return false;
        }
        let (at, puts_back) = match action {
            Action::Selected(at) => (*at, false),
            Action::Command(at) => (*at as usize, true),
            _ => return true,
        };
        let file = self.read_sidebar_ui(|ui| ui.get::<TimeMachinePanel>(widget)?.file(at).map(Path::to_path_buf)).flatten();
        match file {
            Some(file) if puts_back => self.dawn_history_restore(&file),
            Some(file) => self.dawn_history_compare(&file),
            None => {}
        }
        true
    }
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
