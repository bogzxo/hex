//! Horizon.UI widgets for the Hex Source Control sidebar and GPU-rendered Git commit graph.
//!
//! Direct Rust port of C# `Hex.Dawn.HexGit.SourceControl`, `HexGit.CommitBox`, `HexGit.Filter`,
//! `HexGit.Stash`, and `DawnScene.GitGraphView` built directly on `horizon_ui::Widget` and
//! `horizon_graphics::Canvas`.
//!
//! - All background Git work is triggered strictly by explicit user interactions (clicks, keys,
//!   context menu actions, or host API calls).
//! - `tick()` only drains completed worker events via [`SourceControl::pump`].
//! - Destructive operations (`Discard`, `StashDrop`) always route through an explicit confirmation
//!   prompt inside the sidebar before invoking Git.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::controls::TextBox;
use horizon_ui::display::{codicon_char, icon_clock, paint_icon_glyph};
use horizon_ui::theme::{READABLE_CONTRAST, TextRole, composite, ensure_contrast};
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, SidebarHeader, Theme, Widget};

use super::SourceControl;
use super::blame::{format_relative_time, now_unix_secs};
use super::graph::{GitGraphRow, max_lanes};
use super::message_box::MessageBox;
use super::status::GitChange;
use super::stories::{StoryBoard, StoryFile};
use super::view::{
    CommitBoxState, ContextMenuItem, NoticeKind, PendingConfirm, RowKind, RowTone, SidebarMode,
    SourceControlAction, SourceControlRow, commit_menu, commit_row_menu, context_menu_for_row, remote_menu,
};

/// Shared controller handle allowing `app.rs` and [`SourceControlView`] to share one `SourceControl`.
pub type SharedSourceControl = Rc<RefCell<SourceControl>>;

const HEADER_HEIGHT: f32 = horizon_ui::theme::ThemeMetrics::PANE_HEADER_H;
/// The room the header keeps for its title: the inset, "Source Control" at 15px and a gap.
const HEADER_TITLE_ROOM: f32 = 134.0;
const MODE_BAR_HEIGHT: f32 = 26.0;
/// The line under the message that says it is too long.
const LENGTH_NOTE_HEIGHT: f32 = 18.0;
const COMMIT_BUTTON_HEIGHT: f32 = 30.0;
const FILTER_HEIGHT: f32 = 28.0;
const NOTICE_HEIGHT: f32 = 26.0;
const MOST_NOTICE_LINES: usize = 3;
const CONFIRM_HEIGHT: f32 = 66.0;
const ROW_PAD_X: f32 = 10.0;
/// The space over and under a paragraph.
const PARAGRAPH_PAD: f32 = 3.0;
const INDENT_STEP: f32 = 16.0;
const ICON_BOX: f32 = 16.0;
const ACTION_BTN_SIZE: f32 = 20.0;
const GRAPH_ROW_HEIGHT: f32 = 30.0;
const GRAPH_LANE_SPACING: f32 = 16.0;
const GRAPH_LEFT_PAD: f32 = 14.0;
const GRAPH_NODE_RADIUS: f32 = 4.2;
const GRAPH_STROKE_WIDTH: f32 = 2.0;
const GRAPH_BEZIER_STEPS: usize = 14;
const MENU_ROW_HEIGHT: f32 = 24.0;
const MENU_MIN_WIDTH: f32 = 176.0;
const STASH_ROW_HEIGHT: f32 = 40.0;
const STORY_HEAD_HEIGHT: f32 = 18.0;
const STORY_ROW_HEIGHT: f32 = 24.0;
/// The most suggested commits shown at once.
const STORIES_SHOWN: usize = 4;
const STORY_BUTTON_WIDTH: f32 = 46.0;

const LANE_PALETTE: [Color; 8] = [
    Color::rgb8(92, 173, 255),
    Color::rgb8(92, 217, 122),
    Color::rgb8(242, 168, 61),
    Color::rgb8(194, 117, 245),
    Color::rgb8(61, 214, 214),
    Color::rgb8(245, 112, 143),
    Color::rgb8(173, 214, 87),
    Color::rgb8(250, 138, 82),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TextTarget {
    #[default]
    None,
    Commit,
    Filter,
}

#[derive(Clone, Debug)]
struct FlatRow {
    row: SourceControlRow,
    depth: usize,
    /// The lines of a paragraph. All rows of the list are equally high, so it takes as many as it needs, one behind the
    /// other, and each paints the lines that lie in it.
    lines: Rc<Vec<String>>,
    part: usize,
}

/// What the lines of a paragraph depend on.
struct Paper {
    font: Font,
    width: f32,
    px: f32,
    row_h: f32,
}

impl Paper {
    fn is_like(&self, other: &Self) -> bool {
        let size = |paper: &Self| (paper.width, paper.px, paper.row_h, paper.font.measure("Paragraph", paper.px).x);
        size(self) == size(other)
    }

    fn line_height(font: &Font, px: f32) -> f32 {
        (font.line_height(px) + 1.0).ceil()
    }

    /// A paragraph in lines, and how many rows of the list it takes.
    fn lines_of(&self, text: &str, depth: usize) -> (Vec<String>, usize) {
        let room = self.width - ROW_PAD_X * 2.0 - depth as f32 * INDENT_STEP;
        let ranges = self.font.wrap(text, self.px, room.max(60.0));
        let lines: Vec<String> = ranges.into_iter().map(|range| text[range].to_owned()).collect();
        let height = lines.len() as f32 * Self::line_height(&self.font, self.px) + PARAGRAPH_PAD * 2.0;
        (lines, (height / self.row_h).ceil().max(1.0) as usize)
    }
}

#[derive(Clone, Debug)]
struct ContextMenu {
    position: Vec2,
    items: Vec<ContextMenuItem>,
    hovered: Option<usize>,
}

#[derive(Clone, Debug)]
struct LayoutRects {
    header: Rect,
    header_buttons: Vec<(Rect, HeaderButton)>,
    mode_bar: Rect,
    mode_tabs: [(Rect, SidebarMode); 3],
    commit_input: Rect,
    /// What is wrong with the length of the message, and where that is said.
    length_note: Option<(Rect, String)>,
    commit_button: Rect,
    amend_toggle: Rect,
    filter_input: Rect,
    stash_bar: Option<(Rect, Rect)>,
    /// The suggested commits, when there are any.
    stories: Option<Rect>,
    body: Rect,
    confirm_bar: Option<(Rect, Rect, Rect)>,
    notice_bar: Option<Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderButton {
    Refresh,
    Sync,
    Graph,
    Stashes,
    StashPush,
}

/// Interactive Source Control sidebar widget backed by a [`SharedSourceControl`].
pub struct SourceControlView {
    controller: SharedSourceControl,
    /// The flattened rows and the revision of the model they were built at.
    flat: RefCell<Option<(u64, Rc<Vec<FlatRow>>)>>,
    paper: RefCell<Option<Paper>>,
    mode: SidebarMode,
    message: MessageBox,
    /// The repository whose message is shown.
    message_of: Option<PathBuf>,
    filter_box: TextBox,
    focus_target: TextTarget,
    /// The field that had the caret when the keyboard went elsewhere. It gets it back.
    left_from: TextTarget,
    /// The field in which a button is held.
    pressed_in: TextTarget,
    selected_row_id: Option<String>,
    selected_stash: Option<usize>,
    hover_pos: Option<Vec2>,
    scroll_offset: f32,
    graph_scroll: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
    graph_ease: horizon_ui::motion::ScrollEase,
    menu: Option<ContextMenu>,
    pending_confirm: Option<PendingConfirm>,
    stories: StoryBoard,
    last_row_height: Cell<f32>,
    last_changes_row_count: Cell<Option<usize>>,
    last_font_px: Cell<f32>,
}

impl Default for SourceControlView {
    fn default() -> Self {
        Self::new(Rc::new(RefCell::new(SourceControl::default())))
    }
}

impl SourceControlView {
    /// Creates a sidebar view attached to an existing shared [`SourceControl`] controller.
    #[must_use]
    pub fn new(controller: SharedSourceControl) -> Self {
        Self {
            controller,
            flat: RefCell::new(None),
            paper: RefCell::new(None),
            mode: SidebarMode::Changes,
            message: MessageBox::new(),
            message_of: None,
            filter_box: filter_box(),
            focus_target: TextTarget::None,
            left_from: TextTarget::Commit,
            pressed_in: TextTarget::None,
            selected_row_id: None,
            selected_stash: None,
            hover_pos: None,
            scroll_offset: 0.0,
            graph_scroll: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            graph_ease: horizon_ui::motion::ScrollEase::new(),
            menu: None,
            pending_confirm: None,
            stories: StoryBoard::default(),
            last_row_height: Cell::new(24.0),
            last_changes_row_count: Cell::new(None),
            last_font_px: Cell::new(12.5),
        }
    }

    /// Creates a sidebar view owning a fresh, idle [`SourceControl`] controller.
    #[must_use]
    pub fn new_owned() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn controller(&self) -> &SharedSourceControl {
        &self.controller
    }

    #[must_use]
    pub fn mode(&self) -> SidebarMode {
        self.mode
    }

    /// The caret goes into the commit message.
    pub fn type_message(&mut self) {
        self.mode = SidebarMode::Changes;
        self.focus_target = TextTarget::Commit;
    }

    /// The font of the commit message, that of the code.
    pub fn set_code_font(&mut self, font: Font) {
        self.message.set_font(font);
    }

    /// Shows what the controller has. A commit empties the message, a branch or a merge brings one along, Escape empties the
    /// filter.
    fn show_texts(&mut self) {
        let ctrl = self.controller.borrow();
        let repo = ctrl.active_repository();
        let draft = repo.map_or("", |repo| ctrl.commit_draft_for(repo));
        let is_other = self.message_of.as_deref() != repo;
        self.message.show(draft, is_other, repo.is_some());
        if is_other {
            self.message_of = repo.map(PathBuf::from);
        }
        if self.filter_box.text() != ctrl.filter() {
            self.filter_box.set_text(ctrl.filter());
        }
        let hint = match self.mode {
            SidebarMode::Graph => "Filter commits...",
            SidebarMode::Stashes => "Filter stashes...",
            SidebarMode::Changes => "Filter changes...",
        };
        if self.filter_box.placeholder != hint {
            self.filter_box.set_placeholder(hint);
        }
        // The graph has no message.
        if self.mode == SidebarMode::Graph && self.focus_target == TextTarget::Commit {
            self.focus_target = TextTarget::None;
        }
    }

    fn field(rects: &LayoutRects, target: TextTarget) -> Rect {
        match target {
            TextTarget::None => Rect::ZERO,
            TextTarget::Commit => rects.commit_input,
            TextTarget::Filter => rects.filter_input,
        }
    }

    fn field_at(rects: &LayoutRects, point: Vec2) -> TextTarget {
        let is_there = |&target: &TextTarget| Self::field(rects, target).contains(point);
        [TextTarget::Commit, TextTarget::Filter].into_iter().find(is_there).unwrap_or_default()
    }

    /// Runs `act` with the filter field as if it were a widget of its own.
    fn with_filter<R>(&mut self, bounds: Rect, ctx: &mut EventCtx, act: impl FnOnce(&mut TextBox, &mut EventCtx) -> R) -> R {
        let field = self.compute_rects(bounds).filter_input;
        let holds = ctx.focused && self.focus_target == TextTarget::Filter;
        let filter_box = &mut self.filter_box;
        let act = |ctx: &mut EventCtx| {
            ctx.focused = holds;
            act(filter_box, ctx)
        };
        ctx.forward(field, act).0
    }

    /// Gives an event to one of the fields, and the controller what changed in it.
    fn send_to(&mut self, target: TextTarget, ctx: &mut EventCtx, event: &Event) {
        let bounds = ctx.bounds;
        match target {
            TextTarget::None => return,
            TextTarget::Commit => {
                let field = self.compute_rects(bounds).commit_input;
                self.message.event(field, ctx, self.focus_target == target, event);
            }
            TextTarget::Filter => self.with_filter(bounds, ctx, |filter, ctx| filter.event(ctx, event)),
        }
        self.keep_texts(ctx);
    }

    fn keep_texts(&mut self, ctx: &mut EventCtx) {
        if let Some(message) = self.message.take_changed() {
            self.controller.borrow_mut().set_commit_message(message.to_owned());
            ctx.redraw();
        }
        if self.filter_box.text() != self.controller.borrow().filter() {
            self.controller.borrow_mut().set_filter(self.filter_box.text().to_owned());
            self.scroll_ease.stop();
            self.graph_ease.stop();
            self.scroll_offset = 0.0;
            self.graph_scroll = 0.0;
            ctx.redraw();
        }
    }

    /// Switches the visible Source Control pane without firing background Git work.
    pub fn set_mode(&mut self, mode: SidebarMode) {
        if self.mode != mode {
            self.mode = mode;
            self.menu = None;
            self.scroll_offset = 0.0;
            self.scroll_ease.stop();
            self.graph_ease.stop();
            self.last_changes_row_count.set(None);
        }
    }

    /// Switches pane and explicitly requests repository data when switching to Graph or Stashes.
    pub fn switch_mode_and_load(&mut self, mode: SidebarMode) {
        self.set_mode(mode);
        let active = self
            .controller
            .borrow()
            .active_repository()
            .map(PathBuf::from);
        let Some(repo) = active else {
            return;
        };
        let mut ctrl = self.controller.borrow_mut();
        match mode {
            SidebarMode::Changes => {}
            SidebarMode::Graph => {
                if ctrl.graph().repo.as_deref() != Some(repo.as_path()) && !ctrl.graph().loading {
                    ctrl.request_graph(repo, None, super::GRAPH_COMMITS);
                }
            }
            SidebarMode::Stashes => {
                if ctrl.stashes().repo.as_deref() != Some(repo.as_path()) && !ctrl.stashes().loading
                {
                    ctrl.request_stashes(repo);
                }
            }
        }
    }

    /// Dispatches an explicit user action, intercepting destructive operations for confirmation.
    pub fn trigger_action(&mut self, action: SourceControlAction, ctx: &mut EventCtx) {
        let action = self.controller.borrow().with_all_if_none_staged(action);
        let settled = matches!(action, SourceControlAction::CommitAll { .. }) && !self.controller.borrow().asks_before_all();
        if !settled && let Some((message, confirm_label)) = question_before(&action) {
            // Enter answers it, so it can't go into the message any more.
            self.focus_target = TextTarget::None;
            self.pending_confirm = Some(PendingConfirm { message, confirm_label, action });
            ctx.redraw();
            return;
        }
        match action {
            SourceControlAction::ShowFailureDetails => {
                self.controller.borrow_mut().show_failure_details();
                ctx.redraw();
            }
            SourceControlAction::LoadGraph {
                repo,
                revision,
                max_count,
            } => {
                self.mode = SidebarMode::Graph;
                self.controller
                    .borrow_mut()
                    .dispatch(SourceControlAction::LoadGraph {
                        repo,
                        revision,
                        max_count,
                    });
                ctx.redraw();
            }
            SourceControlAction::LoadStashes { repo } => {
                self.mode = SidebarMode::Stashes;
                self.controller
                    .borrow_mut()
                    .dispatch(SourceControlAction::LoadStashes { repo });
                ctx.redraw();
            }
            SourceControlAction::OpenFile { path } => {
                let label = path.to_string_lossy().into_owned();
                self.controller
                    .borrow_mut()
                    .dispatch(SourceControlAction::OpenFile { path });
                ctx.emit(Action::Custom(format!("vcs:open_file:{label}")));
                ctx.redraw();
            }
            SourceControlAction::OpenDiff { repo, path, staged } => {
                let label = path.to_string_lossy().into_owned();
                self.controller
                    .borrow_mut()
                    .dispatch(SourceControlAction::OpenDiff { repo, path, staged });
                ctx.emit(Action::Custom(format!("vcs:open_diff:{label}")));
                ctx.redraw();
            }
            SourceControlAction::ShowCommit { repo, hash } => {
                let h = hash.clone();
                self.controller
                    .borrow_mut()
                    .dispatch(SourceControlAction::ShowCommit { repo, hash });
                ctx.emit(Action::Custom(format!("vcs:show_commit:{h}")));
                ctx.redraw();
            }
            SourceControlAction::OpenMerge { repo, path } => {
                let label = path.to_string_lossy().into_owned();
                self.controller
                    .borrow_mut()
                    .dispatch(SourceControlAction::OpenMerge { repo, path });
                ctx.emit(Action::Custom(format!("vcs:open_merge:{label}")));
                ctx.redraw();
            }
            other => {
                self.controller.borrow_mut().dispatch(other);
                ctx.redraw();
            }
        }
    }

    fn compute_rects(&self, bounds: Rect) -> LayoutRects {
        let mut y = bounds.y;
        let header = Rect::new(bounds.x, y, bounds.width, HEADER_HEIGHT);
        y += HEADER_HEIGHT;

        let btn_size = 28.0;
        let btn_gap = 2.0;
        let mut bx = header.right() - 8.0 - btn_size;
        let by = header.y + (HEADER_HEIGHT - btn_size) * 0.5;
        let mut header_buttons = Vec::with_capacity(5);
        // Only as many header actions as leave "Source Control" whole. The last ones go first: the
        // mode bar below reaches the graph and the stashes too.
        let fitting = ((header.width - 8.0 - HEADER_TITLE_ROOM) / (btn_size + btn_gap))
            .floor()
            .max(0.0) as usize;
        for kind in [
            HeaderButton::Refresh,
            HeaderButton::Sync,
            HeaderButton::StashPush,
            HeaderButton::Stashes,
            HeaderButton::Graph,
        ]
        .into_iter()
        .take(fitting)
        {
            header_buttons.push((Rect::new(bx, by, btn_size, btn_size), kind));
            bx -= btn_size + btn_gap;
        }

        let mode_bar = Rect::new(bounds.x, y, bounds.width, MODE_BAR_HEIGHT);
        let tab_w = (bounds.width / 3.0).max(1.0);
        let mode_tabs = [
            (
                Rect::new(bounds.x, y, tab_w, MODE_BAR_HEIGHT),
                SidebarMode::Changes,
            ),
            (
                Rect::new(bounds.x + tab_w, y, tab_w, MODE_BAR_HEIGHT),
                SidebarMode::Graph,
            ),
            (
                Rect::new(
                    bounds.x + tab_w * 2.0,
                    y,
                    (bounds.width - tab_w * 2.0).max(0.0),
                    MODE_BAR_HEIGHT,
                ),
                SidebarMode::Stashes,
            ),
        ];
        y += MODE_BAR_HEIGHT + 10.0;

        let pad_x = 10.0;
        let inner_w = (bounds.width - pad_x * 2.0).max(0.0);

        let (commit_input, length_note, commit_button, amend_toggle) = if self.mode == SidebarMode::Graph {
            (Rect::ZERO, None, Rect::ZERO, Rect::ZERO)
        } else {
            // The files below keep the larger part of the panel.
            let input = Rect::new(bounds.x + pad_x, y, inner_w, self.message.height(inner_w, bounds.height * 0.4));
            y += input.height;
            let too_long = self.message.too_long(self.controller.borrow().message_lengths());
            let length_note = too_long.map(|note| (Rect::new(input.x, y + 2.0, inner_w, LENGTH_NOTE_HEIGHT), note));
            y += if length_note.is_some() { LENGTH_NOTE_HEIGHT + 4.0 } else { 8.0 };

            // The Amend checkbox sits beside the Commit button (VS Code's amend, C# `git.amend_command`).
            let amend_w = 62.0_f32.min(inner_w * 0.4);
            let btn = Rect::new(
                bounds.x + pad_x,
                y,
                (inner_w - amend_w - 8.0).max(0.0),
                COMMIT_BUTTON_HEIGHT,
            );
            let amend = Rect::new(btn.right() + 8.0, y, amend_w, COMMIT_BUTTON_HEIGHT);
            y += COMMIT_BUTTON_HEIGHT + 10.0;
            (input, length_note, btn, amend)
        };

        let filter_input = Rect::new(bounds.x + pad_x, y, inner_w, FILTER_HEIGHT);
        y += FILTER_HEIGHT + 8.0;

        let stash_bar = if self.mode == SidebarMode::Stashes {
            let half = ((inner_w - 6.0) * 0.5).max(0.0);
            let left = Rect::new(bounds.x + pad_x, y, half, 24.0);
            let right = Rect::new(bounds.x + pad_x + half + 6.0, y, half, 24.0);
            y += 30.0;
            Some((left, right))
        } else {
            None
        };

        let shown = self.stories.stories().len().min(STORIES_SHOWN);
        let stories = (self.mode == SidebarMode::Changes && shown > 0).then(|| {
            let height = STORY_HEAD_HEIGHT + shown as f32 * STORY_ROW_HEIGHT;
            let area = Rect::new(bounds.x + pad_x, y, inner_w, height);
            y += height + 6.0;
            area
        });

        let mut bottom = bounds.bottom();
        let notice_bar = self.controller.borrow().last_notice().map(|notice| {
            let more = self.notice_lines(&notice.text, bounds.width).len().saturating_sub(1);
            let height = NOTICE_HEIGHT + more as f32 * self.notice_line_height();
            bottom -= height;
            Rect::new(bounds.x, bottom, bounds.width, height)
        });

        let confirm_bar = if self.pending_confirm.is_some() {
            bottom -= CONFIRM_HEIGHT;
            let bar = Rect::new(
                bounds.x + 6.0,
                bottom + 4.0,
                (bounds.width - 12.0).max(0.0),
                CONFIRM_HEIGHT - 8.0,
            );
            let btn_w = 68.0;
            let btn_h = 22.0;
            let by = bar.bottom() - btn_h - 6.0;
            let cancel = Rect::new(bar.right() - btn_w - 6.0, by, btn_w, btn_h);
            let ok = Rect::new(cancel.x - btn_w - 6.0, by, btn_w, btn_h);
            Some((bar, ok, cancel))
        } else {
            None
        };

        let body = Rect::new(bounds.x, y, bounds.width, (bottom - y).max(0.0));
        LayoutRects {
            header,
            header_buttons,
            mode_bar,
            mode_tabs,
            commit_input,
            length_note,
            commit_button,
            amend_toggle,
            filter_input,
            stash_bar,
            stories,
            body,
            confirm_bar,
            notice_bar,
        }
    }

    /// A notice in lines, the last one cut if it needs more of them than it gets.
    fn notice_lines(&self, text: &str, width: f32) -> Vec<String> {
        let paper = self.paper.borrow();
        let Some(paper) = paper.as_ref() else { return vec![text.to_owned()] };
        let (px, room) = (self.last_font_px.get(), (width - 16.0).max(60.0));
        let ranges = paper.font.wrap(text, px, room);
        let mut lines: Vec<String> = ranges.iter().take(MOST_NOTICE_LINES).map(|range| text[range.clone()].trim().to_owned()).collect();
        if let (true, Some(last)) = (ranges.len() > MOST_NOTICE_LINES, lines.last_mut()) {
            *last = fit_text(&paper.font, &text[ranges[MOST_NOTICE_LINES - 1].start..], px, room);
        }
        lines
    }

    fn notice_line_height(&self) -> f32 {
        self.paper.borrow().as_ref().map_or(0.0, |paper| Paper::line_height(&paper.font, self.last_font_px.get()))
    }

    /// The row and the *Stage* button of the suggestion at `index`.
    fn story_rects(area: Rect, index: usize) -> (Rect, Rect) {
        let row = Rect::new(
            area.x,
            area.y + STORY_HEAD_HEIGHT + index as f32 * STORY_ROW_HEIGHT,
            area.width,
            STORY_ROW_HEIGHT,
        );
        let button = Rect::new(
            row.right() - STORY_BUTTON_WIDTH,
            row.y + 2.0,
            STORY_BUTTON_WIDTH,
            row.height - 4.0,
        );
        (row, button)
    }

    /// Moves the suggested commits on: they are read once the unstaged files stand still.
    fn tick_stories(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.mode != SidebarMode::Changes {
            return;
        }
        let signature = {
            let ctrl = self.controller.borrow();
            ctrl.active_repository()
                .and_then(|root| ctrl.repositories().iter().find(|r| r.root == root))
                .filter(|repo| repo.status.is_some())
                .map(|repo| {
                    let mut hasher = DefaultHasher::new();
                    repo.root.hash(&mut hasher);
                    repo.status_serial.hash(&mut hasher);
                    hasher.finish()
                })
        };
        let controller = &self.controller;
        let changed = self.stories.tick(signature, dt, || {
            let ctrl = controller.borrow();
            let root = ctrl.active_repository()?;
            let repo = ctrl.repositories().iter().find(|r| r.root == root)?;
            let mut files: Vec<StoryFile> = repo
                .status
                .as_ref()?
                .files
                .values()
                .filter(|(_, state)| {
                    state.unstaged
                        && !state.is_repository()
                        && state.change != GitChange::Conflicted
                })
                .map(|(path, state)| StoryFile {
                    path: path.clone(),
                    untracked: state.change == GitChange::Untracked,
                })
                .collect();
            files.sort_by(|a, b| a.path.cmp(&b.path));
            Some((repo.root.clone(), files))
        });
        if changed {
            ctx.redraw();
        }
        if signature.is_some() && self.stories.busy() {
            ctx.request_smooth();
        }
    }

    /// Stages the files of a suggestion, on the press of its button only, and offers its title as
    /// the commit message when there is none yet.
    fn stage_story(&mut self, index: usize, ctx: &mut EventCtx) {
        let Some(story) = self.stories.stories().get(index) else {
            return;
        };
        let (title, paths) = (story.title.clone(), story.paths.clone());
        let Some(repo) = self
            .controller
            .borrow()
            .active_repository()
            .map(PathBuf::from)
        else {
            return;
        };
        if self
            .controller
            .borrow()
            .commit_draft_for(&repo)
            .trim()
            .is_empty()
        {
            self.controller.borrow_mut().set_commit_message(title);
        }
        self.trigger_action(SourceControlAction::Stage { repo, paths }, ctx);
    }

    fn paint_stories(&self, ctx: &mut Paint<'_>, area: Rect, px: f32, radius: f32) {
        let theme = ctx.theme;
        draw_text_centered_y(
            ctx.canvas,
            ctx.font,
            "Suggested commits",
            area.x,
            area.y + STORY_HEAD_HEIGHT * 0.5,
            px,
            theme.muted,
        );
        for (index, story) in self
            .stories
            .stories()
            .iter()
            .take(STORIES_SHOWN)
            .enumerate()
        {
            let (row, button) = Self::story_rects(area, index);
            let count = story.paths.len();
            let room = (button.x - row.x - 34.0).max(0.0);
            let title = fit_text(ctx.font, &story.title, px, room);
            draw_text_centered_y(
                ctx.canvas,
                ctx.font,
                &title,
                row.x,
                row.center().y,
                px,
                theme.text,
            );
            draw_text_centered_y(
                ctx.canvas,
                ctx.font,
                &count.to_string(),
                button.x - 26.0,
                row.center().y,
                px,
                theme.muted,
            );
            paint_small_button(
                ctx.canvas,
                ctx.font,
                theme,
                button,
                "Stage",
                self.hover_pos.is_some_and(|p| button.contains(p)),
                px,
                radius,
            );
        }
    }

    /// The rows of the Changes tab as they are shown, built again only if the model changed.
    fn flat_rows(&self) -> Rc<Vec<FlatRow>> {
        let ctrl = self.controller.borrow();
        let revision = ctrl.rows_revision();
        if let Some((built, flat)) = self.flat.borrow().as_ref()
            && *built == revision
        {
            return Rc::clone(flat);
        }
        let mut flat = Vec::new();
        flatten_rows(ctrl.rows(), 0, self.paper.borrow().as_ref(), &mut flat);
        let flat = Rc::new(flat);
        *self.flat.borrow_mut() = Some((revision, Rc::clone(&flat)));
        flat
    }

    /// Has the paragraphs cut into lines anew if they are painted in another way than before.
    fn use_paper(&self, paper: Paper) {
        let mut now = self.paper.borrow_mut();
        if !now.as_ref().is_some_and(|now| now.is_like(&paper)) {
            *now = Some(paper);
            *self.flat.borrow_mut() = None;
        }
    }

    fn scroll_body(&self, bounds: Rect) -> Rect {
        self.compute_rects(bounds).body
    }

    fn body_row_height(&self) -> f32 {
        match self.mode {
            SidebarMode::Changes => self.last_row_height.get(),
            SidebarMode::Graph => GRAPH_ROW_HEIGHT,
            SidebarMode::Stashes => STASH_ROW_HEIGHT,
        }
    }

    fn body_scroll_state(&mut self) -> (&mut f32, &mut horizon_ui::motion::ScrollEase) {
        match self.mode {
            SidebarMode::Graph => (&mut self.graph_scroll, &mut self.graph_ease),
            SidebarMode::Changes | SidebarMode::Stashes => {
                (&mut self.scroll_offset, &mut self.scroll_ease)
            }
        }
    }

    fn max_body_scroll(&self, body_h: f32) -> f32 {
        match self.mode {
            SidebarMode::Changes => {
                let rows = self
                    .last_changes_row_count
                    .get()
                    .unwrap_or_else(|| self.flat_rows().len());
                (rows as f32 * self.last_row_height.get() - body_h).max(0.0)
            }
            SidebarMode::Graph => {
                let count = self.controller.borrow().graph().rows.len();
                (count as f32 * GRAPH_ROW_HEIGHT - body_h).max(0.0)
            }
            SidebarMode::Stashes => {
                let count = self.controller.borrow().shown_stashes().len();
                (count as f32 * STASH_ROW_HEIGHT - body_h).max(0.0)
            }
        }
    }

    fn open_context_menu(&mut self, pos: Vec2, row: &SourceControlRow) {
        let items = context_menu_for_row(row);
        if items.is_empty() {
            self.menu = None;
            return;
        }
        self.menu = Some(ContextMenu {
            position: pos,
            items,
            hovered: None,
        });
    }

    /// The Commit button's right click: the other ways of committing, the remote work, and the
    /// branch, tag and stash work of C#'s Git menu, for the active repository.
    fn open_commit_menu(&mut self, pos: Vec2) {
        let (repo, has_remote, status) = {
            let ctrl = self.controller.borrow();
            let Some(root) = ctrl.active_repository().map(PathBuf::from) else {
                return;
            };
            let state = ctrl.repositories().iter().find(|r| r.root == root);
            (
                root,
                state.is_some_and(|r| r.has_remote),
                state.and_then(|r| r.status.clone()),
            )
        };
        let mut items = commit_menu(&repo, has_remote);
        for (i, mut item) in remote_menu(&repo, status.as_ref(), has_remote)
            .into_iter()
            .enumerate()
        {
            item.separator_before = i == 0;
            items.push(item);
        }
        let more = |label: &str, icon: &'static str, action: SourceControlAction, sep: bool| {
            ContextMenuItem {
                label: label.to_owned(),
                icon,
                destructive: false,
                separator_before: sep,
                action,
            }
        };
        items.push(more(
            "Stash Changes",
            "git-stash",
            SourceControlAction::StashPush {
                repo: repo.clone(),
                message: None,
                include_untracked: false,
            },
            true,
        ));
        items.push(more(
            "Stash (Include Untracked)",
            "git-stash",
            SourceControlAction::StashPush {
                repo: repo.clone(),
                message: None,
                include_untracked: true,
            },
            false,
        ));
        items.push(more(
            "Pop Latest Stash",
            "git-stash-pop",
            SourceControlAction::PopLatestStash { repo: repo.clone() },
            false,
        ));
        self.menu = Some(ContextMenu {
            position: pos,
            items,
            hovered: None,
        });
    }

    /// A click on the failure notice: the buttons its failure offers and all of git's words.
    /// Returns `false` when the notice is not about a failure.
    fn open_failure_menu(&mut self, pos: Vec2) -> bool {
        let Some(failure) = self.controller.borrow().last_failure().cloned() else {
            return false;
        };
        let mut items: Vec<ContextMenuItem> = failure
            .actions
            .iter()
            .map(|offered| ContextMenuItem {
                label: offered.label.clone(),
                icon: "refresh",
                destructive: matches!(offered.action, SourceControlAction::DeleteBranch { force: true, .. }),
                separator_before: false,
                action: offered.action.clone(),
            })
            .collect();
        items.push(ContextMenuItem {
            label: "Show Details".to_owned(),
            icon: "info",
            destructive: false,
            separator_before: !items.is_empty(),
            action: SourceControlAction::ShowFailureDetails,
        });
        self.menu = Some(ContextMenu {
            position: pos,
            items,
            hovered: None,
        });
        true
    }

    fn handle_pointer_down(&mut self, ctx: &mut EventCtx, event: &Event, pos: Vec2, button: MouseButton) {
        ctx.focus();
        let rects = self.compute_rects(ctx.bounds);

        // 1. Active context menu intercepts clicks first.
        if let Some(menu) = self.menu.take() {
            let mrect = compute_menu_rect(
                &menu,
                &ctx.font,
                self.last_font_px.get(),
                ctx.bounds,
                ctx.viewport,
            );
            if let Some(idx) = menu_item_at(&menu, mrect, pos) {
                if button == MouseButton::Left {
                    let action = menu.items[idx].action.clone();
                    self.trigger_action(action, ctx);
                }
                ctx.consume();
                return;
            }
            if button == MouseButton::Right && rects.body.contains(pos) {
                // Fall through to open menu on the newly right-clicked row.
            } else {
                ctx.redraw();
                ctx.consume();
                return;
            }
        }

        // 2. Pending confirmation bar intercepts its buttons.
        if let Some((_, ok_rect, cancel_rect)) = rects.confirm_bar {
            if button == MouseButton::Left {
                if ok_rect.contains(pos) {
                    if let Some(confirm) = self.pending_confirm.take() {
                        self.controller.borrow_mut().dispatch(confirm.action);
                        ctx.redraw();
                        ctx.consume();
                        return;
                    }
                }
                if cancel_rect.contains(pos) {
                    self.pending_confirm = None;
                    ctx.redraw();
                    ctx.consume();
                    return;
                }
            }
        }

        // A press in a field is the field's. The right button opens the menu of texts there once it is let go.
        let field = Self::field_at(&rects, pos);
        if field != TextTarget::None {
            if self.focus_target != field {
                self.leave_field(ctx, event);
            }
            self.focus_target = field;
            self.pressed_in = field;
            self.send_to(field, ctx, event);
            ctx.redraw();
            return;
        }

        if button == MouseButton::Right
            && (rects.commit_button.contains(pos) || rects.amend_toggle.contains(pos))
        {
            self.open_commit_menu(pos);
            ctx.redraw();
            ctx.consume();
            return;
        }
        if button == MouseButton::Left {
            if let Some(nrect) = rects.notice_bar {
                if nrect.contains(pos) && self.open_failure_menu(pos) {
                    ctx.redraw();
                    ctx.consume();
                    return;
                }
            }
            // Header buttons
            for (rect, kind) in &rects.header_buttons {
                if rect.contains(pos) {
                    let active = self
                        .controller
                        .borrow()
                        .active_repository()
                        .map(PathBuf::from);
                    match kind {
                        HeaderButton::Refresh => {
                            self.controller.borrow_mut().request_refresh_all();
                        }
                        HeaderButton::Sync => {
                            // A sync, or a publish for a branch that follows nothing; honest
                            // errors (no remote, rejected push) come back as notices.
                            self.controller.borrow_mut().sync_pressed();
                        }
                        HeaderButton::Graph => self.switch_mode_and_load(SidebarMode::Graph),
                        HeaderButton::Stashes => self.switch_mode_and_load(SidebarMode::Stashes),
                        HeaderButton::StashPush => {
                            if let Some(repo) = active {
                                let msg =
                                    self.controller.borrow().commit_draft_for(&repo).to_owned();
                                let message = (!msg.trim().is_empty()).then_some(msg);
                                self.controller
                                    .borrow_mut()
                                    .stash_push(repo, message, false);
                                self.switch_mode_and_load(SidebarMode::Stashes);
                            }
                        }
                    }
                    ctx.redraw();
                    ctx.consume();
                    return;
                }
            }

            // Mode tabs
            for (rect, mode) in rects.mode_tabs {
                if rect.contains(pos) {
                    self.switch_mode_and_load(mode);
                    ctx.redraw();
                    ctx.consume();
                    return;
                }
            }

            if rects.amend_toggle.contains(pos) {
                self.focus_target = TextTarget::None;
                // Without git there is nothing to amend, and the controller leaves it off.
                let amending = self.controller.borrow().is_amending();
                self.controller.borrow_mut().set_amend(!amending);
                ctx.redraw();
                ctx.consume();
                return;
            }
            if rects.commit_button.contains(pos) {
                self.focus_target = TextTarget::None;
                let commit_box = self.controller.borrow().commit_box();
                if let Some(repo) = commit_box.repo {
                    self.trigger_action(
                        SourceControlAction::Commit {
                            repo,
                            no_verify: commit_box.no_verify,
                            sign_off: commit_box.sign_off,
                        },
                        ctx,
                    );
                }
                ctx.consume();
                return;
            }

            if let Some(area) = rects.stories
                && area.contains(pos)
            {
                let pressed = (0..STORIES_SHOWN)
                    .find(|&index| Self::story_rects(area, index).1.contains(pos));
                if let Some(index) = pressed {
                    self.stage_story(index, ctx);
                }
                ctx.consume();
                return;
            }

            // Stash bar buttons
            if let Some((stash_btn, stash_all_btn)) = rects.stash_bar {
                let active = self
                    .controller
                    .borrow()
                    .active_repository()
                    .map(PathBuf::from);
                if let Some(repo) = active {
                    if stash_btn.contains(pos) {
                        let msg = self.controller.borrow().commit_draft_for(&repo).to_owned();
                        let message = (!msg.trim().is_empty()).then_some(msg);
                        self.controller
                            .borrow_mut()
                            .stash_push(repo, message, false);
                        ctx.redraw();
                        ctx.consume();
                        return;
                    }
                    if stash_all_btn.contains(pos) {
                        let msg = self.controller.borrow().commit_draft_for(&repo).to_owned();
                        let message = (!msg.trim().is_empty()).then_some(msg);
                        self.controller.borrow_mut().stash_push(repo, message, true);
                        ctx.redraw();
                        ctx.consume();
                        return;
                    }
                }
            }
        }

        // Body hit-testing per active mode.
        if !rects.body.contains(pos) {
            return;
        }
        self.focus_target = TextTarget::None;

        match self.mode {
            SidebarMode::Changes => self.handle_changes_click(ctx, rects.body, pos, button),
            SidebarMode::Graph => self.handle_graph_click(ctx, rects.body, pos, button),
            SidebarMode::Stashes => self.handle_stashes_click(ctx, rects.body, pos, button),
        }
        ctx.consume();
    }

    fn handle_changes_click(
        &mut self,
        ctx: &mut EventCtx,
        body: Rect,
        pos: Vec2,
        button: MouseButton,
    ) {
        let row_h = self.last_row_height.get();
        let flat = self.flat_rows();
        let rel_y = pos.y - body.y + self.scroll_offset;
        let idx = (rel_y / row_h).floor() as isize;
        if idx < 0 || idx as usize >= flat.len() {
            return;
        }
        let item = &flat[idx as usize];
        self.selected_row_id = Some(item.row.id.clone());

        if button == MouseButton::Right {
            self.open_context_menu(pos, &item.row);
            ctx.redraw();
            return;
        }
        if button != MouseButton::Left {
            return;
        }

        let row_y = body.y + idx as f32 * row_h - self.scroll_offset;
        let row_rect = Rect::new(body.x, row_y, body.width, row_h);

        // Inline action buttons sit left of the right-aligned badge.
        let action_rects = row_action_rects(row_rect, &item.row);
        for (arect, act_idx) in action_rects {
            if arect.contains(pos) {
                let action = item.row.actions[act_idx].action.clone();
                self.trigger_action(action, ctx);
                return;
            }
        }

        if let Some(primary) = item.row.primary_action.clone() {
            self.trigger_action(primary, ctx);
        }
    }

    fn handle_graph_click(
        &mut self,
        ctx: &mut EventCtx,
        body: Rect,
        pos: Vec2,
        button: MouseButton,
    ) {
        if !matches!(button, MouseButton::Left | MouseButton::Right) {
            return;
        }
        let rel_y = pos.y - body.y + self.graph_scroll;
        let idx = (rel_y / GRAPH_ROW_HEIGHT).floor() as isize;
        if idx < 0 {
            return;
        }
        let idx = idx as usize;
        let (repo, selected_before, hash) = {
            let ctrl = self.controller.borrow();
            let g = ctrl.graph();
            if idx >= g.rows.len() {
                return;
            }
            (
                g.repo.clone(),
                g.selected_index,
                g.rows[idx].commit.hash.clone(),
            )
        };
        if button == MouseButton::Right {
            let items = {
                let mut ctrl = self.controller.borrow_mut();
                ctrl.select_graph_row(Some(idx));
                repo.map_or_else(Vec::new, |repo| commit_row_menu(&repo, &ctrl.graph().rows[idx].commit))
            };
            self.menu = (!items.is_empty()).then_some(ContextMenu { position: pos, items, hovered: None });
            ctx.redraw();
            return;
        }
        if selected_before == Some(idx) {
            if let Some(repo) = repo {
                self.trigger_action(SourceControlAction::ShowCommit { repo, hash }, ctx);
            }
        } else {
            self.controller.borrow_mut().select_graph_row(Some(idx));
            ctx.redraw();
        }
    }

    fn handle_stashes_click(
        &mut self,
        ctx: &mut EventCtx,
        body: Rect,
        pos: Vec2,
        button: MouseButton,
    ) {
        if button != MouseButton::Left {
            return;
        }
        let row_h = STASH_ROW_HEIGHT;
        let rel_y = pos.y - body.y + self.scroll_offset;
        let idx = (rel_y / row_h).floor() as isize;
        if idx < 0 {
            return;
        }
        let idx = idx as usize;
        let (repo, entry_index) = {
            let ctrl = self.controller.borrow();
            let Some(entry) = ctrl.shown_stashes().get(idx).map(|entry| entry.index) else { return };
            (ctrl.stashes().repo.clone(), entry)
        };
        self.selected_stash = Some(entry_index);
        let Some(repo) = repo else {
            ctx.redraw();
            return;
        };
        let row_y = body.y + idx as f32 * row_h - self.scroll_offset;
        let row_rect = Rect::new(body.x, row_y, body.width, row_h);
        let buttons = stash_action_rects(row_rect);
        let actions = [
            SourceControlAction::StashApply {
                repo: repo.clone(),
                index: entry_index,
            },
            SourceControlAction::StashPop {
                repo: repo.clone(),
                index: entry_index,
            },
            SourceControlAction::StashShow {
                repo: repo.clone(),
                index: entry_index,
            },
            SourceControlAction::StashDrop {
                repo,
                index: entry_index,
            },
        ];
        for (brect, action) in buttons.into_iter().zip(actions) {
            if brect.contains(pos) {
                self.trigger_action(action, ctx);
                return;
            }
        }
        ctx.redraw();
    }

    /// Tells the field with the caret that it loses it.
    fn leave_field(&mut self, ctx: &mut EventCtx, event: &Event) {
        let left = Event { event: InputEvent::Focus(false), ..event.clone() };
        self.send_to(self.focus_target, ctx, &left);
        self.focus_target = TextTarget::None;
        self.pressed_in = TextTarget::None;
    }

    /// Does what a key asks for in the panel. Says whether the key belongs to the field with the caret instead.
    fn handle_key(&mut self, ctx: &mut EventCtx, key: Key, mods: horizon_input::Modifiers) -> bool {
        if key == Key::Escape {
            if self.menu.take().is_some() || self.pending_confirm.take().is_some() {
                ctx.redraw();
                ctx.consume();
                return false;
            }
            if self.focus_target == TextTarget::Filter {
                self.controller.borrow_mut().set_filter(String::new());
            }
            if self.focus_target != TextTarget::None {
                self.focus_target = TextTarget::None;
                ctx.redraw();
                ctx.consume();
                return false;
            }
        }

        // Enter says yes to a question that loses nothing. The others take a click.
        if key == Key::Enter && self.pending_confirm.as_ref().is_some_and(|asked| !asked.loses_work()) {
            if let Some(asked) = self.pending_confirm.take() {
                self.controller.borrow_mut().dispatch(asked.action);
            }
            ctx.redraw();
            ctx.consume();
            return false;
        }

        // Ctrl+Alt+Enter or Ctrl+Enter commits from anywhere inside the sidebar.
        if key == Key::Enter && mods.primary() {
            let commit_box = self.controller.borrow().commit_box();
            if let Some(repo) = commit_box.repo {
                self.trigger_action(
                    SourceControlAction::Commit {
                        repo,
                        no_verify: commit_box.no_verify,
                        sign_off: commit_box.sign_off,
                    },
                    ctx,
                );
                ctx.consume();
                return false;
            }
        }

        if self.focus_target == TextTarget::Commit {
            if !self.message.leaves_with(key, mods) {
                return MessageBox::takes(key, mods);
            }
            // Walk the recent commit messages (older with Up, newer with Down).
            let older = key == Key::Up;
            let mut ctrl = self.controller.borrow_mut();
            if let Some(repo) = ctrl.active_repository().map(PathBuf::from) {
                ctrl.recall_message(&repo, older);
                self.message.show_recalled(ctrl.commit_draft_for(&repo), older);
            }
            ctx.redraw();
            ctx.consume();
            return false;
        }
        if self.focus_target == TextTarget::Filter {
            // Down goes on to what was found.
            if key != Key::Down {
                return !matches!(key, Key::Enter | Key::KeypadEnter | Key::Tab | Key::Up);
            }
            self.focus_target = TextTarget::None;
        }

        match self.mode {
            SidebarMode::Changes => self.handle_changes_key(ctx, key),
            SidebarMode::Graph => self.handle_graph_key(ctx, key),
            SidebarMode::Stashes => {}
        }
        false
    }

    fn handle_changes_key(&mut self, ctx: &mut EventCtx, key: Key) {
        let flat = self.flat_rows();
        if flat.is_empty() {
            return;
        }
        let cur = self
            .selected_row_id
            .as_deref()
            .and_then(|id| flat.iter().position(|f| f.row.id == id));

        match key {
            Key::Down => {
                let next = cur.map(|i| (i + 1).min(flat.len() - 1)).unwrap_or(0);
                self.selected_row_id = Some(flat[next].row.id.clone());
                ctx.redraw();
                ctx.consume();
            }
            Key::Up => {
                let next = cur.map(|i| i.saturating_sub(1)).unwrap_or(0);
                self.selected_row_id = Some(flat[next].row.id.clone());
                ctx.redraw();
                ctx.consume();
            }
            Key::Enter => {
                if let Some(i) = cur {
                    if let Some(primary) = flat[i].row.primary_action.clone() {
                        self.trigger_action(primary, ctx);
                        ctx.consume();
                    }
                }
            }
            Key::Space => {
                if let Some(i) = cur {
                    let row = &flat[i].row;
                    let toggle = row.actions.iter().find_map(|a| match &a.action {
                        SourceControlAction::Stage { .. } | SourceControlAction::Unstage { .. } => {
                            Some(a.action.clone())
                        }
                        _ => None,
                    });
                    if let Some(action) = toggle {
                        self.trigger_action(action, ctx);
                        ctx.consume();
                    }
                }
            }
            Key::Delete => {
                if let Some(i) = cur {
                    let row = &flat[i].row;
                    let discard = row.actions.iter().find_map(|a| match &a.action {
                        SourceControlAction::Discard { .. } => Some(a.action.clone()),
                        _ => None,
                    });
                    if let Some(action) = discard {
                        self.trigger_action(action, ctx);
                        ctx.consume();
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_graph_key(&mut self, ctx: &mut EventCtx, key: Key) {
        let (len, cur, repo) = {
            let ctrl = self.controller.borrow();
            let g = ctrl.graph();
            (g.rows.len(), g.selected_index, g.repo.clone())
        };
        if len == 0 {
            return;
        }
        let next = match key {
            Key::Down => Some(cur.map(|i| (i + 1).min(len - 1)).unwrap_or(0)),
            Key::Up => Some(cur.map(|i| i.saturating_sub(1)).unwrap_or(0)),
            Key::Home => Some(0),
            Key::End => Some(len - 1),
            Key::Enter => {
                if let (Some(i), Some(repo)) = (cur, repo) {
                    let hash = self.controller.borrow().graph().rows[i].commit.hash.clone();
                    self.trigger_action(SourceControlAction::ShowCommit { repo, hash }, ctx);
                    ctx.consume();
                }
                return;
            }
            _ => None,
        };
        if let Some(i) = next {
            self.controller.borrow_mut().select_graph_row(Some(i));
            let top = i as f32 * GRAPH_ROW_HEIGHT;
            let body_h = self.compute_rects(ctx.bounds).body.height;
            if top < self.graph_scroll {
                self.graph_scroll = top;
            } else if top + GRAPH_ROW_HEIGHT > self.graph_scroll + body_h {
                self.graph_scroll = (top + GRAPH_ROW_HEIGHT - body_h).max(0.0);
            }
            ctx.redraw();
            ctx.consume();
        }
    }
}

impl Widget for SourceControlView {
    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        let body = self.scroll_body(bounds);
        (
            false,
            self.menu.is_none() && body.contains(point) && self.max_body_scroll(body.height) > 0.0,
        )
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let body = self.scroll_body(bounds);
        if self.menu.is_some() || !body.contains(anchor) {
            return false;
        }
        let max_scroll = self.max_body_scroll(body.height);
        let (offset, ease) = self.body_scroll_state();
        ease.stop();
        let previous = *offset;
        *offset = (previous + delta_px.y).clamp(0.0, max_scroll);
        *offset != previous
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        match self.focus_target {
            TextTarget::None => false,
            TextTarget::Commit => self.controller.borrow().active_repository().is_some(),
            TextTarget::Filter => true,
        }
    }

    fn theme_changed(&mut self, theme: &Theme) {
        self.message.theme_changed(theme);
        self.filter_box.theme_changed(theme);
    }

    fn scale_changed(&mut self, ui_scale: f32, display_scale: f32) {
        self.message.scale_changed(ui_scale, display_scale);
        self.filter_box.scale_changed(ui_scale, display_scale);
    }

    fn prepare_measure(&mut self, _font: &Font) -> bool {
        self.message.prepare_measure()
    }

    fn interpolating(&self) -> bool {
        self.mode != SidebarMode::Graph && self.message.interpolating()
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        let rects = self.compute_rects(bounds);
        match Self::field_at(&rects, point) {
            _ if self.menu.is_some() => Vec::new(),
            TextTarget::None => Vec::new(),
            TextTarget::Commit => self.message.menu(rects.commit_input, point),
            TextTarget::Filter => self.filter_box.context_menu_at(rects.filter_input, point),
        }
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        let bounds = ctx.bounds;
        let done = match self.focus_target {
            TextTarget::None => false,
            TextTarget::Commit => {
                let field = self.compute_rects(bounds).commit_input;
                self.message.menu_action(field, ctx, id)
            }
            TextTarget::Filter => self.with_filter(bounds, ctx, |filter, ctx| filter.on_context_menu_action(id, ctx)),
        };
        self.keep_texts(ctx);
        done
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(220.0), available.y.max(240.0))
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.controller.borrow_mut().pump() {
            ctx.redraw();
        }
        self.show_texts();
        let bounds = ctx.bounds;
        if self.mode != SidebarMode::Graph {
            let field = self.compute_rects(bounds).commit_input;
            self.message.tick(field, ctx, self.focus_target == TextTarget::Commit, dt);
        }
        self.with_filter(bounds, ctx, |filter, ctx| filter.tick(ctx, dt));
        self.tick_stories(ctx, dt);
        let ease = match self.mode {
            SidebarMode::Graph => &self.graph_ease,
            SidebarMode::Changes | SidebarMode::Stashes => &self.scroll_ease,
        };
        if ease.needs_frame() || ease.goal.is_some() {
            let max_scroll = self.max_body_scroll(self.scroll_body(ctx.bounds).height);
            let (offset, ease) = self.body_scroll_state();
            ease.clamp(max_scroll);
            ease.take_needs_frame();
            let next = ease.step(*offset, dt, 1.0).clamp(0.0, max_scroll);
            if next != *offset {
                *offset = next;
                ctx.redraw();
            }
            if ease.needs_frame() || ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        self.show_texts();
        match &event.event {
            InputEvent::Pointer(ptr) => match ptr.phase {
                Phase::Down if ptr.button != MouseButton::Middle => {
                    self.handle_pointer_down(ctx, event, ptr.position, ptr.button);
                }
                Phase::Move => {
                    self.send_to(self.pressed_in, ctx, event);
                    let prev_in = self.hover_pos.is_some_and(|p| ctx.bounds.contains(p));
                    let next_in = ctx.bounds.contains(ptr.position);
                    self.hover_pos = next_in.then_some(ptr.position);
                    let mut menu_changed = false;
                    let font_px = self.last_font_px.get();
                    if let Some(menu) = &mut self.menu {
                        let mrect =
                            compute_menu_rect(menu, &ctx.font, font_px, ctx.bounds, ctx.viewport);
                        let next_item = menu_item_at(menu, mrect, ptr.position);
                        menu_changed = next_item != menu.hovered;
                        menu.hovered = next_item;
                    }
                    if prev_in || next_in || menu_changed {
                        ctx.redraw();
                    }
                }
                Phase::Up | Phase::Cancel => {
                    let pressed_in = std::mem::take(&mut self.pressed_in);
                    self.send_to(pressed_in, ctx, event);
                }
                Phase::Down => {}
            },
            InputEvent::MouseMotion(pos) => {
                let prev_in = self.hover_pos.is_some_and(|p| ctx.bounds.contains(p));
                let next_in = ctx.bounds.contains(*pos);
                self.hover_pos = next_in.then_some(*pos);
                if prev_in || next_in {
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) => {
                let field = self.compute_rects(ctx.bounds).commit_input;
                // With Ctrl the wheel makes code larger, which this isn't.
                if field.contains(event.mouse) && self.message.scrolls(field) && !event.modifiers.primary() {
                    self.send_to(TextTarget::Commit, ctx, event);
                    ctx.consume();
                    return;
                }
                let body = self.scroll_body(ctx.bounds);
                if body.contains(event.mouse) {
                    let max_scroll = self.max_body_scroll(body.height);
                    let row_h = self.body_row_height();
                    let (offset, ease) = self.body_scroll_state();
                    if scroll.unit == ScrollUnit::Lines {
                        let delta = scroll.delta.y * 3.0 * row_h;
                        ease.wheel(*offset, -delta, max_scroll);
                        ctx.request_smooth();
                    } else {
                        let delta = scroll.pixels(body.size()).y;
                        *offset = (*offset - delta).clamp(0.0, max_scroll);
                        ease.stop();
                        ctx.redraw();
                    }
                    ctx.consume();
                }
            }
            InputEvent::Key {
                key,
                down: true,
                repeat: _,
            } => {
                if self.handle_key(ctx, *key, event.modifiers) {
                    self.send_to(self.focus_target, ctx, event);
                }
            }
            InputEvent::Focus(false) => {
                self.left_from = self.focus_target;
                self.leave_field(ctx, event);
                self.menu = None;
                ctx.redraw();
            }
            InputEvent::Focus(true) => {
                self.focus_target = self.left_from;
                self.show_texts();
                self.send_to(self.focus_target, ctx, event);
                ctx.redraw();
            }
            InputEvent::Text(_) | InputEvent::Paste(_) | InputEvent::Composition { .. } => {
                self.send_to(self.focus_target, ctx, event);
            }
            _ => {}
        }
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let area = self.compute_rects(bounds).stories?;
        self.stories
            .stories()
            .iter()
            .take(STORIES_SHOWN)
            .enumerate()
            .find(|&(index, _)| Self::story_rects(area, index).0.contains(point))
            .map(|(_, story)| story.detail.clone())
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let rects = self.compute_rects(bounds);
        if rects.commit_input.contains(point) || rects.filter_input.contains(point) {
            return Some(Cursor::Text);
        }
        if rects.commit_button.contains(point)
            || rects.amend_toggle.contains(point) && self.controller.borrow().can_amend()
            || rects.header_buttons.iter().any(|(r, _)| r.contains(point))
            || rects.mode_tabs.iter().any(|(r, _)| r.contains(point))
        {
            return Some(Cursor::Pointer);
        }
        if rects.body.contains(point) {
            return Some(Cursor::Pointer);
        }
        if let Some(area) = rects.stories
            && (0..self.stories.stories().len().min(STORIES_SHOWN))
                .any(|index| Self::story_rects(area, index).1.contains(point))
        {
            return Some(Cursor::Pointer);
        }
        None
    }

    fn overlay_bounds(&self, bounds: Rect, viewport: Rect) -> Option<Rect> {
        if self.menu.is_some() {
            Some(if viewport.is_empty() {
                bounds
            } else {
                viewport
            })
        } else {
            None
        }
    }

    fn paint_overlay(&self, ctx: &mut Paint<'_>) {
        let Some(menu) = &self.menu else {
            return;
        };
        let rect = compute_menu_rect(
            menu,
            ctx.font,
            self.last_font_px.get(),
            ctx.bounds,
            ctx.viewport,
        );
        let radius = ctx.theme.radius(6.0);
        ctx.canvas
            .shadow(rect, radius, 12.0, Color::rgba(0.0, 0.0, 0.0, 0.42));
        ctx.canvas.rounded_rect(rect, radius, ctx.theme.elevated);
        ctx.canvas.stroke_rect(rect, radius, 1.0, ctx.theme.border);

        let px = ctx.theme.text_size(12.5, TextRole::Caption);
        let mut y = rect.y + 4.0;
        for (idx, item) in menu.items.iter().enumerate() {
            if item.separator_before {
                let sy = y + 3.0;
                ctx.canvas.line(
                    Vec2::new(rect.x + 8.0, sy),
                    Vec2::new(rect.right() - 8.0, sy),
                    1.0,
                    ctx.theme.border.with_alpha(0.7),
                );
                y += 7.0;
            }
            let item_rect = Rect::new(rect.x + 4.0, y, rect.width - 8.0, MENU_ROW_HEIGHT);
            if menu.hovered == Some(idx) {
                ctx.canvas
                    .rounded_rect(item_rect, 4.0, ctx.theme.hover.with_alpha(0.55));
            }
            let ink = if item.destructive {
                ctx.theme.danger
            } else {
                ctx.theme.text
            };
            draw_icon_glyph(
                ctx.canvas,
                ctx.font,
                item.icon,
                Vec2::new(item_rect.x + 12.0, item_rect.center().y),
                px,
                ink,
            );
            draw_text_centered_y(
                ctx.canvas,
                ctx.font,
                &item.label,
                item_rect.x + 26.0,
                item_rect.center().y,
                px,
                ink,
            );
            y += MENU_ROW_HEIGHT;
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_between(ctx, 1.0);
    }

    fn paint_between(&self, ctx: &mut Paint<'_>, fraction: f32) {
        if ctx.bounds.is_empty() {
            return;
        }
        let ctrl = self.controller.borrow();
        let notice = ctrl.last_notice();
        let commit_box = ctrl.commit_box();
        let filter = ctrl.filter();
        let graph_rows = &ctrl.graph().rows;
        let graph_selected = ctrl.graph().selected_index;
        let graph_loading = ctrl.graph().loading;
        let stashes = ctrl.shown_stashes();
        let stashes_loading = ctrl.stashes().loading;
        let active_branch = ctrl
            .active_repository()
            .and_then(|root| ctrl.repositories().iter().find(|r| r.root == root))
            .and_then(|r| r.status.as_ref())
            .map(|s| s.branch_display())
            .unwrap_or_default();

        let rects = self.compute_rects(ctx.bounds);
        let theme = ctx.theme;
        let font = ctx.font;
        let body_px = theme.text_size(12.5, TextRole::Body);
        let caption_px = theme.text_size(11.5, TextRole::Caption);
        let radius = theme.radius(5.0);
        let row_h = theme.row_height(24.0);
        self.last_row_height.set(row_h);
        self.last_font_px.set(caption_px);
        self.use_paper(Paper { font: font.clone(), width: rects.body.width, px: body_px, row_h });

        ctx.canvas.fill_rect(ctx.bounds, theme.surface);
        ctx.canvas
            .stroke_rect(ctx.bounds, 0.0, 1.0, theme.border.with_alpha(0.35));

        let right_limit = rects
            .header_buttons
            .last()
            .map(|(r, _)| r.x - 8.0)
            .unwrap_or(rects.header.right() - 10.0);
        let title_end = SidebarHeader::paint_bar(ctx, rects.header, "Source Control", right_limit);
        if !active_branch.is_empty() && right_limit - title_end > 48.0 {
            let chip_x = title_end + 8.0;
            let max_w = (right_limit - chip_x - 4.0).max(0.0);
            if max_w > 34.0 {
                let chip_label = fit_text(font, &active_branch, caption_px, max_w - 16.0);
                let tw = font.measure(&chip_label, caption_px).x;
                let chip = Rect::new(
                    chip_x,
                    rects.header.center().y - 10.0,
                    (tw + 16.0).min(max_w),
                    20.0,
                );
                ctx.canvas.rounded_rect(chip, 5.0, theme.accent_tint());
                draw_text_centered_y(
                    ctx.canvas,
                    font,
                    &chip_label,
                    chip.x + 8.0,
                    chip.center().y,
                    caption_px,
                    theme.accent_text(),
                );
            }
        }
        for (rect, kind) in &rects.header_buttons {
            let hovered = self.hover_pos.is_some_and(|p| rect.contains(p));
            if hovered {
                ctx.canvas
                    .rounded_rect(*rect, 6.0, theme.hover.with_alpha(0.6));
            }
            let icon = match kind {
                HeaderButton::Refresh => "refresh",
                HeaderButton::Sync => "sync",
                HeaderButton::Graph => "git_branch",
                HeaderButton::Stashes => "archive",
                HeaderButton::StashPush => "cloud_upload",
            };
            let active = matches!(
                (kind, self.mode),
                (HeaderButton::Graph, SidebarMode::Graph)
                    | (HeaderButton::Stashes, SidebarMode::Stashes)
            );
            draw_icon_glyph(
                ctx.canvas,
                font,
                icon,
                rect.center(),
                16.0,
                if active {
                    theme.accent_text()
                } else {
                    theme.text_dim()
                },
            );
        }

        // Mode strip (Changes / Graph / Stashes)
        ctx.canvas.line(
            Vec2::new(rects.mode_bar.x, rects.mode_bar.bottom()),
            Vec2::new(rects.mode_bar.right(), rects.mode_bar.bottom()),
            1.0,
            theme.border.with_alpha(0.6),
        );
        for (rect, mode) in rects.mode_tabs {
            let label = match mode {
                SidebarMode::Changes => "Changes",
                SidebarMode::Graph => "Graph",
                SidebarMode::Stashes => "Stashes",
            };
            let selected = self.mode == mode;
            let hovered = self.hover_pos.is_some_and(|p| rect.contains(p));
            if hovered && !selected {
                ctx.canvas.fill_rect(rect, theme.hover.with_alpha(0.25));
            }
            let tw = font.measure(label, caption_px).x;
            let tab_font = if selected {
                font.semibold()
            } else {
                font.clone()
            };
            draw_text_centered_y(
                ctx.canvas,
                &tab_font,
                label,
                rect.center().x - tw * 0.5,
                rect.center().y,
                caption_px,
                if selected { theme.accent } else { theme.muted },
            );
            if selected {
                ctx.canvas.fill_rect(
                    Rect::new(
                        rect.x + 6.0,
                        rect.bottom() - 2.0,
                        (rect.width - 12.0).max(0.0),
                        2.0,
                    ),
                    theme.accent,
                );
            }
        }

        // Commit box input + button (hidden on the Graph tab so commits get full sidebar height).
        if self.mode != SidebarMode::Graph {
            let hint = if commit_box.placeholder.is_empty() { "Commit message" } else { &commit_box.placeholder };
            self.message.paint(rects.commit_input, ctx, self.focus_target == TextTarget::Commit, hint, fraction);
            if let Some((place, note)) = &rects.length_note {
                let note = fit_text(font, note, caption_px, place.width);
                draw_text_centered_y(ctx.canvas, font, &note, place.x + 2.0, place.center().y, caption_px, theme.warning());
            }
            paint_commit_button(
                ctx.canvas,
                font,
                theme,
                &commit_box,
                rects.commit_button,
                self.hover_pos
                    .is_some_and(|p| rects.commit_button.contains(p)),
                caption_px,
                radius,
            );

            // Amend checkbox beside the Commit button, the remote's state under the input
            let can_amend = ctrl.can_amend();
            paint_small_button_in(
                ctx.canvas,
                font,
                theme,
                rects.amend_toggle,
                if commit_box.amend { "Amend on" } else { "Amend" },
                can_amend && self.hover_pos.is_some_and(|p| rects.amend_toggle.contains(p)),
                caption_px,
                radius,
                if can_amend { theme.text } else { theme.muted },
            );
            if commit_box.amend {
                ctx.canvas
                    .stroke_rect(rects.amend_toggle, radius, 1.5, theme.accent);
            }
        }

        // Filter input
        self.filter_box.paint(&mut Paint {
            canvas: &mut *ctx.canvas,
            font,
            theme,
            bounds: rects.filter_input,
            viewport: ctx.viewport,
            scale: ctx.scale,
            focused: ctx.focused && self.focus_target == TextTarget::Filter,
            hovered: self.hover_pos.is_some_and(|p| rects.filter_input.contains(p)),
            pressed: false,
            enabled: ctx.enabled,
        });

        // Optional Stash action bar
        if let Some((stash_btn, stash_all_btn)) = rects.stash_bar {
            paint_small_button(
                ctx.canvas,
                font,
                theme,
                stash_btn,
                "Stash",
                self.hover_pos.is_some_and(|p| stash_btn.contains(p)),
                caption_px,
                radius,
            );
            paint_small_button(
                ctx.canvas,
                font,
                theme,
                stash_all_btn,
                "Stash + Untracked",
                self.hover_pos.is_some_and(|p| stash_all_btn.contains(p)),
                caption_px,
                radius,
            );
        }

        if let Some(area) = rects.stories {
            self.paint_stories(ctx, area, caption_px, radius);
        }

        // Scrollable body
        ctx.canvas.clipped(rects.body, |canvas| match self.mode {
            SidebarMode::Changes => {
                let flat = self.flat_rows();
                self.last_changes_row_count.set(Some(flat.len()));
                paint_changes_tree(
                    canvas,
                    font,
                    theme,
                    rects.body,
                    &flat,
                    self.selected_row_id.as_deref(),
                    self.hover_pos,
                    self.scroll_offset,
                    theme.row_height(24.0),
                    body_px,
                    caption_px,
                );
            }
            SidebarMode::Graph => {
                if graph_loading && graph_rows.is_empty() {
                    draw_text_centered_y(
                        canvas,
                        font,
                        "Loading commit graph...",
                        rects.body.x + 12.0,
                        rects.body.y + 20.0,
                        body_px,
                        theme.muted,
                    );
                } else {
                    paint_graph_rows(
                        canvas,
                        font,
                        theme,
                        rects.body,
                        graph_rows,
                        graph_selected,
                        self.hover_pos,
                        filter,
                        self.graph_scroll,
                        body_px,
                        caption_px,
                    );
                }
            }
            SidebarMode::Stashes => {
                paint_stashes(
                    canvas,
                    font,
                    theme,
                    rects.body,
                    &stashes,
                    stashes_loading,
                    self.selected_stash,
                    self.hover_pos,
                    self.scroll_offset,
                    body_px,
                    caption_px,
                );
            }
        });

        // The question before an action
        if let (Some(confirm), Some((bar, ok, cancel))) = (&self.pending_confirm, rects.confirm_bar)
        {
            ctx.canvas.rounded_rect(bar, radius, theme.elevated);
            let tone = if confirm.loses_work() { theme.danger } else { theme.accent };
            ctx.canvas.stroke_rect(bar, radius, 1.0, tone.with_alpha(0.7));
            let msg = fit_text(
                font,
                &confirm.message,
                caption_px,
                (bar.width - 14.0).max(0.0),
            );
            draw_text_centered_y(
                ctx.canvas,
                font,
                &msg,
                bar.x + 8.0,
                bar.y + 15.0,
                caption_px,
                theme.text,
            );
            ctx.canvas.rounded_rect(ok, 4.0, tone);
            let ow = font.measure(&confirm.confirm_label, caption_px).x;
            draw_text_centered_y(
                ctx.canvas,
                font,
                &confirm.confirm_label,
                ok.center().x - ow * 0.5,
                ok.center().y,
                caption_px,
                if confirm.loses_work() { Color::WHITE } else { theme.on_accent },
            );
            paint_small_button(
                ctx.canvas,
                font,
                theme,
                cancel,
                "Cancel",
                self.hover_pos.is_some_and(|p| cancel.contains(p)),
                caption_px,
                4.0,
            );
        }

        // Notice bar
        if let (Some(n), Some(nrect)) = (notice, rects.notice_bar) {
            let tint = match n.kind {
                NoticeKind::Info => theme.success,
                NoticeKind::Warning => theme.warning(),
                NoticeKind::Error => theme.danger,
            };
            ctx.canvas.fill_rect(nrect, tint.with_alpha(0.16));
            ctx.canvas.line(
                Vec2::new(nrect.x, nrect.y),
                Vec2::new(nrect.right(), nrect.y),
                1.0,
                tint.with_alpha(0.6),
            );
            for (index, line) in self.notice_lines(&n.text, nrect.width).iter().enumerate() {
                let y = nrect.y + NOTICE_HEIGHT * 0.5 + index as f32 * self.notice_line_height();
                draw_text_centered_y(ctx.canvas, font, line, nrect.x + 8.0, y, caption_px, tint);
            }
        }
    }
}

/// Standalone GPU-rendered Git commit graph widget for modals, tabs, or dock panes.
pub struct GitGraphWidget {
    rows: Vec<GitGraphRow>,
    selected_index: Option<usize>,
    hover_pos: Option<Vec2>,
    filter: String,
    scroll_offset: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
}

impl Default for GitGraphWidget {
    fn default() -> Self {
        Self::new()
    }
}

impl GitGraphWidget {
    #[must_use]
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            selected_index: None,
            hover_pos: None,
            filter: String::new(),
            scroll_offset: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
        }
    }

    pub fn set_rows(&mut self, rows: Vec<GitGraphRow>) {
        self.selected_index = (!rows.is_empty()).then_some(0);
        self.scroll_offset = 0.0;
        self.scroll_ease.stop();
        self.rows = rows;
    }

    pub fn set_filter(&mut self, query: String) {
        self.filter = query;
    }

    #[must_use]
    pub fn selected_row(&self) -> Option<&GitGraphRow> {
        self.selected_index.and_then(|i| self.rows.get(i))
    }
}

impl Widget for GitGraphWidget {
    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        (
            false,
            bounds.contains(point) && self.rows.len() as f32 * GRAPH_ROW_HEIGHT > bounds.height,
        )
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        if !bounds.contains(anchor) {
            return false;
        }
        self.scroll_ease.stop();
        let max_scroll = (self.rows.len() as f32 * GRAPH_ROW_HEIGHT - bounds.height).max(0.0);
        let previous = self.scroll_offset;
        self.scroll_offset = (previous + delta_px.y).clamp(0.0, max_scroll);
        self.scroll_offset != previous
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
            let max_scroll =
                (self.rows.len() as f32 * GRAPH_ROW_HEIGHT - ctx.bounds.height).max(0.0);
            self.scroll_ease.clamp(max_scroll);
            self.scroll_ease.take_needs_frame();
            let next = self
                .scroll_ease
                .step(self.scroll_offset, dt, 1.0)
                .clamp(0.0, max_scroll);
            if next != self.scroll_offset {
                self.scroll_offset = next;
                ctx.redraw();
            }
            if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(320.0), available.y.max(180.0))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let max_scroll = (self.rows.len() as f32 * GRAPH_ROW_HEIGHT - ctx.bounds.height).max(0.0);
        match &event.event {
            InputEvent::Pointer(ptr) => match ptr.phase {
                Phase::Move => {
                    self.hover_pos = Some(ptr.position);
                    ctx.redraw();
                }
                Phase::Down if ptr.button == MouseButton::Left => {
                    ctx.focus();
                    let rel_y = ptr.position.y - ctx.bounds.y + self.scroll_offset;
                    let idx = (rel_y / GRAPH_ROW_HEIGHT).floor() as isize;
                    if idx >= 0 && (idx as usize) < self.rows.len() {
                        let i = idx as usize;
                        if self.selected_index == Some(i) {
                            let hash = self.rows[i].commit.hash.clone();
                            ctx.emit(Action::Custom(format!("vcs:show_commit:{hash}")));
                        } else {
                            self.selected_index = Some(i);
                            ctx.emit(Action::Selected(i));
                        }
                        ctx.redraw();
                        ctx.consume();
                    }
                }
                _ => {}
            },
            InputEvent::Scroll(scroll) => {
                if scroll.unit == ScrollUnit::Lines {
                    let delta = scroll.delta.y * 3.0 * GRAPH_ROW_HEIGHT;
                    self.scroll_ease
                        .wheel(self.scroll_offset, -delta, max_scroll);
                    ctx.request_smooth();
                } else {
                    let delta = scroll.pixels(ctx.bounds.size()).y;
                    self.scroll_offset = (self.scroll_offset - delta).clamp(0.0, max_scroll);
                    self.scroll_ease.stop();
                    ctx.redraw();
                }
                ctx.consume();
            }
            InputEvent::Key {
                key, down: true, ..
            } if !self.rows.is_empty() => {
                let cur = self.selected_index.unwrap_or(0);
                let page = (ctx.bounds.height / GRAPH_ROW_HEIGHT).max(1.0) as usize;
                let next = match key {
                    Key::Up => Some(cur.saturating_sub(1)),
                    Key::Down => Some((cur + 1).min(self.rows.len() - 1)),
                    Key::PageUp => Some(cur.saturating_sub(page)),
                    Key::PageDown => Some((cur + page).min(self.rows.len() - 1)),
                    Key::Home => Some(0),
                    Key::End => Some(self.rows.len() - 1),
                    Key::Enter => {
                        let hash = self.rows[cur].commit.hash.clone();
                        ctx.emit(Action::Custom(format!("vcs:show_commit:{hash}")));
                        ctx.consume();
                        None
                    }
                    _ => None,
                };
                if let Some(i) = next {
                    self.selected_index = Some(i);
                    let top = i as f32 * GRAPH_ROW_HEIGHT;
                    if top < self.scroll_offset {
                        self.scroll_offset = top;
                    } else if top + GRAPH_ROW_HEIGHT > self.scroll_offset + ctx.bounds.height {
                        self.scroll_offset = (top + GRAPH_ROW_HEIGHT - ctx.bounds.height).max(0.0);
                    }
                    ctx.emit(Action::Selected(i));
                    ctx.redraw();
                    ctx.consume();
                }
            }
            _ => {}
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        if ctx.bounds.is_empty() {
            return;
        }
        let body_px = ctx.theme.text_size(12.5, TextRole::Body);
        let caption_px = ctx.theme.text_size(11.0, TextRole::Caption);
        ctx.canvas.fill_rect(ctx.bounds, ctx.theme.surface);
        ctx.canvas.clipped(ctx.bounds, |canvas| {
            paint_graph_rows(
                canvas,
                ctx.font,
                ctx.theme,
                ctx.bounds,
                &self.rows,
                self.selected_index,
                self.hover_pos,
                &self.filter,
                self.scroll_offset,
                body_px,
                caption_px,
            );
        });
    }
}

fn compute_menu_rect(
    menu: &ContextMenu,
    font: &Font,
    font_px: f32,
    bounds: Rect,
    viewport: Rect,
) -> Rect {
    let max_label = menu
        .items
        .iter()
        .map(|i| font.measure(&i.label, font_px).x)
        .fold(0.0f32, f32::max);
    let width = (max_label + 44.0)
        .max(MENU_MIN_WIDTH)
        .min(bounds.width.max(MENU_MIN_WIDTH));
    let sep_count = menu.items.iter().filter(|i| i.separator_before).count();
    let height = menu.items.len() as f32 * MENU_ROW_HEIGHT + sep_count as f32 * 7.0 + 8.0;
    let limit = if viewport.is_empty() {
        bounds
    } else {
        viewport
    };
    let x = menu
        .position
        .x
        .min((limit.right() - width - 4.0).max(limit.x));
    let y = menu
        .position
        .y
        .min((limit.bottom() - height - 4.0).max(limit.y));
    Rect::new(x, y, width, height)
}

fn menu_item_at(menu: &ContextMenu, rect: Rect, point: Vec2) -> Option<usize> {
    if !rect.contains(point) {
        return None;
    }
    let mut y = rect.y + 4.0;
    for (idx, item) in menu.items.iter().enumerate() {
        if item.separator_before {
            y += 7.0;
        }
        let item_rect = Rect::new(rect.x + 2.0, y, rect.width - 4.0, MENU_ROW_HEIGHT);
        if item_rect.contains(point) {
            return Some(idx);
        }
        y += MENU_ROW_HEIGHT;
    }
    None
}

/* ---------- Painting helpers ---------- */

/// What the graph writes a hash or a badge label in: `tint`, moved toward black or white as far as
/// it takes to read (4.5:1) on `ground`, the row or badge it is written on.
fn graph_ink(tint: Color, ground: Color) -> Color {
    ensure_contrast(tint.with_alpha(1.0), ground, READABLE_CONTRAST)
}

/// The fill a graph row is read against, selected or not.
fn graph_row_ground(theme: &Theme, selected: bool) -> Color {
    if selected {
        composite(theme.selection, theme.surface)
    } else {
        theme.surface
    }
}

/// Black or white, whichever is further from `ink`.
fn readable_side(ink: Color) -> Color {
    use horizon_ui::theme::contrast_ratio;
    if contrast_ratio(ink, Color::BLACK) > contrast_ratio(ink, Color::WHITE) {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_commit_button(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    state: &CommitBoxState,
    button_rect: Rect,
    button_hovered: bool,
    caption_px: f32,
    radius: f32,
) {
    let (fill, on_fill) = crate::theme::accent_fill_and_ink(theme);
    let bg = if state.ready {
        if button_hovered {
            // Away from the ink, so the label reads at least as well under the pointer.
            fill.lerp(readable_side(on_fill), 0.10)
        } else {
            fill
        }
    } else {
        theme.elevated
    };
    let ink = if state.ready { on_fill } else { theme.muted };
    canvas.rounded_rect(button_rect, radius, bg);
    if !state.ready {
        canvas.stroke_rect(button_rect, radius, 1.0, theme.border);
    }
    let label = if state.button_label.is_empty() {
        "Commit"
    } else {
        &state.button_label
    };
    let tw = font.measure(label, caption_px).x;
    draw_text_centered_y(
        canvas,
        font,
        label,
        button_rect.center().x - tw * 0.5,
        button_rect.center().y,
        caption_px,
        ink,
    );
}

fn filter_box() -> TextBox {
    let mut field = TextBox::new("");
    field.set_max_length(400);
    // The size of the letters in the list below.
    field.set_text_scale(12.5 / 14.0);
    field
}

#[allow(clippy::too_many_arguments)]
fn paint_small_button(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    rect: Rect,
    label: &str,
    hovered: bool,
    px: f32,
    radius: f32,
) {
    paint_small_button_in(canvas, font, theme, rect, label, hovered, px, radius, theme.text);
}

#[allow(clippy::too_many_arguments)]
fn paint_small_button_in(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    rect: Rect,
    label: &str,
    hovered: bool,
    px: f32,
    radius: f32,
    ink: Color,
) {
    canvas.rounded_rect(
        rect,
        radius,
        if hovered { theme.hover } else { theme.elevated },
    );
    canvas.stroke_rect(rect, radius, 1.0, theme.border);
    let tw = font.measure(label, px).x;
    draw_text_centered_y(
        canvas,
        font,
        label,
        rect.center().x - tw * 0.5,
        rect.center().y,
        px,
        ink,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_changes_tree(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    body: Rect,
    flat: &[FlatRow],
    selected_id: Option<&str>,
    hover_pos: Option<Vec2>,
    scroll_offset: f32,
    row_h: f32,
    body_px: f32,
    caption_px: f32,
) {
    if flat.is_empty() || (flat.len() == 1 && flat[0].row.id == "git:none") {
        let cx = body.x + body.width * 0.5;
        let cy = body.y
            + (body.height * 0.42)
                .max(60.0)
                .min((body.height - 40.0).max(60.0));
        draw_icon_glyph(
            canvas,
            font,
            "source_control",
            Vec2::new(cx, cy - 30.0),
            32.0,
            theme.text_dim().with_alpha(0.65),
        );
        let title_font = font.semibold();
        let title = if flat.is_empty() {
            "No changes"
        } else {
            "No Git repository"
        };
        let tw = title_font.measure(title, 15.0).x;
        canvas.text(
            &title_font,
            title,
            Vec2::new((cx - tw * 0.5).round(), (cy - 4.0).round()),
            15.0,
            theme.text,
        );
        let hint = if flat.is_empty() {
            "Your working tree is clean."
        } else {
            "Open a folder with a Git repository to track changes."
        };
        let room = (body.width - 36.0).max(40.0);
        let mut hy = cy + 20.0;
        for range in font.wrap(hint, 12.5, room) {
            let line = &hint[range];
            let lw = font.measure(line, 12.5).x;
            canvas.text(
                font,
                line,
                Vec2::new((cx - lw * 0.5).round(), hy.round()),
                12.5,
                theme.text_dim(),
            );
            hy += font.line_height(12.5) + 2.0;
        }
        return;
    }
    let first = (scroll_offset / row_h).floor().max(0.0) as usize;
    let last =
        (((scroll_offset + body.height) / row_h).ceil().max(0.0) as usize + 1).min(flat.len());

    for (idx, item) in flat.iter().enumerate().take(last).skip(first) {
        let y = body.y + idx as f32 * row_h - scroll_offset;
        let row_rect = Rect::new(body.x, y, body.width, row_h);
        let row = &item.row;
        let is_selected = selected_id == Some(row.id.as_str());
        let is_hovered = hover_pos.is_some_and(|p| row_rect.contains(p));

        if row.kind == RowKind::Button {
            let btn = Rect::new(
                row_rect.x + 8.0,
                row_rect.y + 2.0,
                (row_rect.width - 16.0).max(0.0),
                row_h - 4.0,
            );
            let bg = if row.tone == RowTone::Accent {
                theme.accent
            } else if is_hovered {
                theme.hover
            } else {
                theme.elevated
            };
            canvas.rounded_rect(btn, theme.radius(4.0), bg);
            let ink = if row.tone == RowTone::Accent {
                theme.on_accent
            } else {
                theme.text
            };
            let tw = font.measure(&row.text, caption_px).x;
            draw_text_centered_y(
                canvas,
                font,
                &row.text,
                btn.center().x - tw * 0.5,
                btn.center().y,
                caption_px,
                ink,
            );
            continue;
        }

        if row.kind == RowKind::Paragraph {
            let high = Paper::line_height(font, body_px);
            let top = y - item.part as f32 * row_h + PARAGRAPH_PAD;
            let x = row_rect.x + ROW_PAD_X + item.depth as f32 * INDENT_STEP;
            for (at, line) in item.lines.iter().enumerate() {
                let line_y = top + at as f32 * high;
                if (y..y + row_h).contains(&(line_y + high * 0.5)) {
                    canvas.text(font, line, Vec2::new(x, line_y.round()), body_px, resolve_tone(theme, row.tone));
                }
            }
            continue;
        }

        if is_selected {
            canvas.fill_rect(row_rect, theme.selection);
        } else if is_hovered {
            canvas.fill_rect(row_rect, theme.hover.with_alpha(0.35));
        }

        let mut x = row_rect.x + ROW_PAD_X + item.depth as f32 * INDENT_STEP;
        if row.expandable {
            let chev = if row.expanded {
                "chevron-down"
            } else {
                "chevron-right"
            };
            draw_icon_glyph(
                canvas,
                font,
                chev,
                Vec2::new(x + 6.0, row_rect.center().y),
                caption_px,
                theme.muted,
            );
            x += 14.0;
        }

        let tone_color = resolve_tone(theme, row.tone);
        if !row.icon.is_empty() && row.kind != RowKind::Note {
            draw_icon_glyph(
                canvas,
                font,
                row.icon,
                Vec2::new(x + 7.0, row_rect.center().y),
                body_px,
                tone_color,
            );
            x += ICON_BOX + 2.0;
        }

        // Right-aligned badge + optional hover action icons
        let mut right_limit = row_rect.right() - 8.0;
        if !row.badge.is_empty() {
            let bw = font.measure(&row.badge, caption_px).x;
            let badge_color = resolve_tone(theme, row.badge_tone);
            if matches!(row.kind, RowKind::Section(_) | RowKind::RepoHeading) {
                let pill = Rect::new(
                    right_limit - bw - 10.0,
                    row_rect.center().y - 8.0,
                    bw + 10.0,
                    16.0,
                );
                canvas.rounded_rect(pill, 8.0, theme.elevated);
                draw_text_centered_y(
                    canvas,
                    font,
                    &row.badge,
                    pill.x + 5.0,
                    pill.center().y,
                    caption_px,
                    theme.muted,
                );
                right_limit = pill.x - 6.0;
            } else {
                draw_text_centered_y(
                    canvas,
                    font,
                    &row.badge,
                    right_limit - bw,
                    row_rect.center().y,
                    caption_px,
                    badge_color,
                );
                right_limit -= bw + 6.0;
            }
        }

        if is_hovered && !row.actions.is_empty() {
            for (arect, act_idx) in row_action_rects(row_rect, row) {
                if hover_pos.is_some_and(|p| arect.contains(p)) {
                    canvas.rounded_rect(arect, 3.0, theme.hover.with_alpha(0.75));
                }
                let act = &row.actions[act_idx];
                draw_icon_glyph(
                    canvas,
                    font,
                    act.icon,
                    arect.center(),
                    caption_px,
                    if matches!(act.action, SourceControlAction::Discard { .. }) {
                        theme.danger
                    } else {
                        theme.text
                    },
                );
                right_limit = right_limit.min(arect.x - 4.0);
            }
        }

        let room = (right_limit - x).max(0.0);
        let title_px = if matches!(row.kind, RowKind::Section(_) | RowKind::RepoHeading) {
            caption_px
        } else {
            body_px
        };
        let shown_text = fit_text(font, &row.text, title_px, room);
        draw_text_centered_y(
            canvas,
            font,
            &shown_text,
            x,
            row_rect.center().y,
            title_px,
            tone_color,
        );
        let used = font.measure(&shown_text, title_px).x;
        if !row.detail.is_empty() && used + 18.0 < room {
            let detail_room = room - used - 8.0;
            let detail = fit_text(font, &row.detail, caption_px, detail_room);
            if !detail.is_empty() {
                draw_text_centered_y(
                    canvas,
                    font,
                    &detail,
                    x + used + 8.0,
                    row_rect.center().y,
                    caption_px,
                    theme.muted,
                );
            }
        }
    }

    paint_scrollbar(
        canvas,
        theme,
        body,
        flat.len() as f32 * row_h,
        scroll_offset,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_graph_rows(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    body: Rect,
    rows: &[GitGraphRow],
    selected: Option<usize>,
    hover_pos: Option<Vec2>,
    filter: &str,
    scroll_offset: f32,
    body_px: f32,
    caption_px: f32,
) {
    if rows.is_empty() {
        draw_text_centered_y(
            canvas,
            font,
            "No commits to display",
            body.x + 12.0,
            body.y + 20.0,
            body_px,
            theme.muted,
        );
        return;
    }

    let lanes = max_lanes(rows).max(1);
    let graph_w =
        (GRAPH_LEFT_PAD + lanes as f32 * GRAPH_LANE_SPACING + 10.0).min(body.width * 0.45);
    let text_x = body.x + graph_w;
    let query = filter.trim().to_ascii_lowercase();
    let now = now_unix_secs();

    let first = (scroll_offset / GRAPH_ROW_HEIGHT).floor().max(0.0) as usize;
    let last = (((scroll_offset + body.height) / GRAPH_ROW_HEIGHT)
        .ceil()
        .max(0.0) as usize
        + 1)
    .min(rows.len());

    // Pass 1: selection and hover pills
    for i in first..last {
        let y = body.y + i as f32 * GRAPH_ROW_HEIGHT - scroll_offset;
        let rect = Rect::new(
            body.x + 2.0,
            y + 1.0,
            (body.width - 4.0).max(0.0),
            GRAPH_ROW_HEIGHT - 2.0,
        );
        if selected == Some(i) {
            canvas.rounded_rect(rect, 4.0, theme.selection);
            canvas.stroke_rect(rect, 4.0, 1.0, theme.accent.with_alpha(0.55));
        } else if hover_pos.is_some_and(|p| rect.contains(p)) {
            canvas.rounded_rect(rect, 4.0, theme.hover.with_alpha(0.28));
        }
    }

    let lane_x = |lane: usize| body.x + GRAPH_LEFT_PAD + lane as f32 * GRAPH_LANE_SPACING;

    // Pass 2: pass-through vertical rails & cubic Bezier lane edges
    for (i, row) in rows.iter().enumerate().take(last).skip(first) {
        let y0 = body.y + (i as f32 + 0.5) * GRAPH_ROW_HEIGHT - scroll_offset;
        let y1 = y0 + GRAPH_ROW_HEIGHT;
        for &(lane, color_idx) in &row.pass_through_lanes {
            let x = lane_x(lane);
            canvas.line(
                Vec2::new(x, y0),
                Vec2::new(x, y1),
                GRAPH_STROKE_WIDTH,
                lane_color(theme, color_idx),
            );
        }
        for edge in &row.outgoing_edges {
            let from_x = lane_x(edge.from_lane);
            let to_x = lane_x(edge.to_lane);
            let color = lane_color(theme, edge.color_index);
            if (to_x - from_x).abs() < 0.5 {
                canvas.line(
                    Vec2::new(from_x, y0),
                    Vec2::new(to_x, y1),
                    GRAPH_STROKE_WIDTH,
                    color,
                );
            } else {
                draw_bezier_edge(canvas, Vec2::new(from_x, y0), Vec2::new(to_x, y1), color);
            }
        }
    }

    // Pass 3: commit dots, ref badges, short hash, subject, and author/time metadata
    for (i, row) in rows.iter().enumerate().take(last).skip(first) {
        let commit = &row.commit;
        let cy = body.y + (i as f32 + 0.5) * GRAPH_ROW_HEIGHT - scroll_offset;
        let nx = lane_x(row.lane);
        let node_color = lane_color(theme, row.color_index);
        let matches = query.is_empty() || graph_commit_matches(commit, &query);
        let dim = if matches { 1.0 } else { 0.42 };
        let ground = graph_row_ground(theme, selected == Some(i));

        if commit.is_head {
            let halo = Rect::from_center_size(
                Vec2::new(nx, cy),
                Vec2::splat((GRAPH_NODE_RADIUS + 3.0) * 2.0),
            );
            canvas.stroke_rect(halo, GRAPH_NODE_RADIUS + 3.0, 1.5, theme.accent);
        }
        if commit.parents.len() > 1 {
            let node =
                Rect::from_center_size(Vec2::new(nx, cy), Vec2::splat(GRAPH_NODE_RADIUS * 2.0));
            canvas.rounded_rect(node, GRAPH_NODE_RADIUS, theme.surface);
            canvas.stroke_rect(node, GRAPH_NODE_RADIUS, 2.0, node_color);
        } else {
            canvas.circle(Vec2::new(nx, cy), GRAPH_NODE_RADIUS, node_color);
        }

        let mut cx = text_x;
        let right = body.right() - 10.0;
        if commit.is_head && !commit.refs.iter().any(|r| r == "HEAD") {
            cx = draw_ref_badge(
                canvas,
                font,
                cx,
                cy,
                "HEAD",
                theme.accent,
                ground,
                caption_px,
                dim,
                right,
            );
        }
        for rname in &commit.refs {
            let tint = if rname == "HEAD" {
                theme.accent
            } else if rname.starts_with("tag: ") {
                theme.warning()
            } else if rname.contains('/') {
                theme.info()
            } else {
                theme.success
            };
            cx = draw_ref_badge(
                canvas, font, cx, cy, rname, tint, ground, caption_px, dim, right,
            );
        }

        let ago = format_relative_time(commit.timestamp_secs, now);
        let meta = if ago.is_empty() {
            commit.author.clone()
        } else {
            format!("{} \u{00B7} {ago}", commit.author)
        };
        let meta_w = font.measure(&meta, caption_px).x;
        let show_meta = body.width > 280.0 && cx + meta_w + 90.0 < right;
        let subject_right = if show_meta {
            right - meta_w - 10.0
        } else {
            right
        };
        if show_meta {
            draw_text_centered_y(
                canvas,
                font,
                &meta,
                right - meta_w,
                cy,
                caption_px,
                theme.muted.with_alpha(theme.muted.a * dim),
            );
        }

        let hash_w = font.measure(&commit.short_hash, caption_px).x;
        if cx + hash_w + 16.0 < subject_right {
            draw_text_centered_y(
                canvas,
                font,
                &commit.short_hash,
                cx,
                cy,
                caption_px,
                graph_ink(theme.accent_text(), ground).with_alpha(dim),
            );
            cx += hash_w + 6.0;
        }
        let max_subj = (subject_right - cx).max(0.0);
        if max_subj > 16.0 {
            let subj = fit_text(font, &commit.subject, body_px, max_subj);
            draw_text_centered_y(
                canvas,
                font,
                &subj,
                cx,
                cy,
                body_px,
                theme.text.with_alpha(theme.text.a * dim),
            );
        }
    }

    paint_scrollbar(
        canvas,
        theme,
        body,
        rows.len() as f32 * GRAPH_ROW_HEIGHT,
        scroll_offset,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_stashes(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    body: Rect,
    entries: &[&super::stash::GitStashEntry],
    loading: bool,
    selected: Option<usize>,
    hover_pos: Option<Vec2>,
    scroll_offset: f32,
    body_px: f32,
    caption_px: f32,
) {
    if loading && entries.is_empty() {
        draw_text_centered_y(
            canvas,
            font,
            "Loading stashes...",
            body.x + 12.0,
            body.y + 20.0,
            body_px,
            theme.muted,
        );
        return;
    }
    if entries.is_empty() {
        draw_text_centered_y(
            canvas,
            font,
            "No stashes",
            body.x + 12.0,
            body.y + 20.0,
            body_px,
            theme.muted,
        );
        return;
    }
    let row_h = STASH_ROW_HEIGHT;
    let now = now_unix_secs();
    for (idx, entry) in entries.iter().enumerate() {
        let y = body.y + idx as f32 * row_h - scroll_offset;
        if y + row_h < body.y || y > body.bottom() {
            continue;
        }
        let rect = Rect::new(body.x, y, body.width, row_h);
        if selected == Some(entry.index) {
            canvas.fill_rect(rect, theme.selection);
        } else if hover_pos.is_some_and(|p| rect.contains(p)) {
            canvas.fill_rect(rect, theme.hover.with_alpha(0.3));
        }

        let btns = stash_action_rects(rect);
        let right_limit = btns[0].x - 6.0;
        let room = (right_limit - (rect.x + 10.0)).max(0.0);
        let title = fit_text(font, entry.short_message(), body_px, room);
        draw_text_centered_y(
            canvas,
            font,
            &title,
            rect.x + 10.0,
            rect.y + 13.0,
            body_px,
            theme.text,
        );

        let ago = format_relative_time(entry.timestamp_secs, now);
        let sub = if ago.is_empty() {
            entry.name.clone()
        } else {
            format!("{} \u{00B7} {ago}", entry.name)
        };
        let sub_fit = fit_text(font, &sub, caption_px, room);
        draw_text_centered_y(
            canvas,
            font,
            &sub_fit,
            rect.x + 10.0,
            rect.y + 29.0,
            caption_px,
            theme.muted,
        );

        let icons = [
            ("git-stash-apply", false),
            ("git-stash-pop", false),
            ("eye", false),
            ("trash", true),
        ];
        for (brect, (icon, destructive)) in btns.into_iter().zip(icons) {
            if hover_pos.is_some_and(|p| brect.contains(p)) {
                canvas.rounded_rect(brect, 3.0, theme.hover.with_alpha(0.75));
            }
            draw_icon_glyph(
                canvas,
                font,
                icon,
                brect.center(),
                caption_px,
                if destructive {
                    theme.danger
                } else {
                    theme.text
                },
            );
        }
    }
    paint_scrollbar(
        canvas,
        theme,
        body,
        entries.len() as f32 * row_h,
        scroll_offset,
    );
}

fn draw_bezier_edge(canvas: &mut Canvas, p0: Vec2, p3: Vec2, color: Color) {
    let dy = p3.y - p0.y;
    let p1 = Vec2::new(p0.x, p0.y + dy * 0.55);
    let p2 = Vec2::new(p3.x, p3.y - dy * 0.55);
    let mut pts = Vec::with_capacity(GRAPH_BEZIER_STEPS + 1);
    for step in 0..=GRAPH_BEZIER_STEPS {
        let t = step as f32 / GRAPH_BEZIER_STEPS as f32;
        let u = 1.0 - t;
        let p = u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3;
        pts.push(p);
    }
    canvas.polyline(&pts, GRAPH_STROKE_WIDTH, color);
}

#[allow(clippy::too_many_arguments)]
fn draw_ref_badge(
    canvas: &mut Canvas,
    font: &Font,
    x: f32,
    center_y: f32,
    label: &str,
    tint: Color,
    ground: Color,
    px: f32,
    dim: f32,
    max_x: f32,
) -> f32 {
    let tw = font.measure(label, px).x;
    let bw = tw + 10.0;
    if x + bw > max_x {
        return x;
    }
    let rect = Rect::new(x, center_y - 8.5, bw, 17.0);
    canvas.rounded_rect(rect, 4.0, tint.with_alpha(0.20 * dim));
    canvas.stroke_rect(rect, 4.0, 1.0, tint.with_alpha(0.72 * dim));
    draw_text_centered_y(
        canvas,
        font,
        label,
        x + 5.0,
        center_y,
        px,
        graph_ink(tint, composite(tint.with_alpha(0.20), ground)).with_alpha(dim),
    );
    rect.right() + 5.0
}

fn paint_scrollbar(canvas: &mut Canvas, theme: &Theme, body: Rect, content_h: f32, scroll: f32) {
    let max_scroll = (content_h - body.height).max(0.0);
    if max_scroll <= 0.0 {
        return;
    }
    let thumb_h = (body.height * (body.height / content_h)).max(22.0);
    let t = (scroll / max_scroll).clamp(0.0, 1.0);
    let y = body.y + 2.0 + t * (body.height - thumb_h - 4.0).max(0.0);
    let thumb = Rect::new(body.right() - 5.0, y, 3.0, thumb_h);
    canvas.rounded_rect(thumb, 1.5, theme.muted.with_alpha(0.45));
}

fn row_action_rects(row_rect: Rect, row: &SourceControlRow) -> Vec<(Rect, usize)> {
    let mut right = row_rect.right() - 10.0;
    if !row.badge.is_empty() {
        right -= 24.0;
    }
    let y = row_rect.center().y - ACTION_BTN_SIZE * 0.5;
    let mut out = Vec::with_capacity(row.actions.len());
    for idx in (0..row.actions.len()).rev() {
        right -= ACTION_BTN_SIZE;
        out.push((Rect::new(right, y, ACTION_BTN_SIZE, ACTION_BTN_SIZE), idx));
        right -= 2.0;
    }
    out.reverse();
    out
}

fn stash_action_rects(row_rect: Rect) -> [Rect; 4] {
    let y = row_rect.center().y - ACTION_BTN_SIZE * 0.5;
    let r = row_rect.right() - 10.0;
    [
        Rect::new(
            r - ACTION_BTN_SIZE * 4.0 - 6.0,
            y,
            ACTION_BTN_SIZE,
            ACTION_BTN_SIZE,
        ),
        Rect::new(
            r - ACTION_BTN_SIZE * 3.0 - 4.0,
            y,
            ACTION_BTN_SIZE,
            ACTION_BTN_SIZE,
        ),
        Rect::new(
            r - ACTION_BTN_SIZE * 2.0 - 2.0,
            y,
            ACTION_BTN_SIZE,
            ACTION_BTN_SIZE,
        ),
        Rect::new(r - ACTION_BTN_SIZE, y, ACTION_BTN_SIZE, ACTION_BTN_SIZE),
    ]
}

/// Lists `rows` and the children of the open ones. The rows in `out` have no children of their own.
fn flatten_rows(rows: Vec<SourceControlRow>, depth: usize, paper: Option<&Paper>, out: &mut Vec<FlatRow>) {
    for mut row in rows {
        let children = std::mem::take(&mut row.children);
        let open = row.expandable && row.expanded;
        let (lines, parts) = match paper {
            Some(paper) if row.kind == RowKind::Paragraph => paper.lines_of(&row.text, depth),
            _ => (Vec::new(), 1),
        };
        let lines = Rc::new(lines);
        for part in 1..parts {
            // The arrow keys find a row by its name, so each has one of its own.
            let row = SourceControlRow { id: format!("{}:{part}", row.id), ..row.clone() };
            out.push(FlatRow { row, depth, lines: Rc::clone(&lines), part });
        }
        out.insert(out.len() + 1 - parts, FlatRow { row, depth, lines, part: 0 });
        if open {
            flatten_rows(children, depth + 1, paper, out);
        }
    }
}

fn lane_color(theme: &Theme, idx: usize) -> Color {
    if idx == 0 {
        theme.accent
    } else {
        LANE_PALETTE[idx % LANE_PALETTE.len()]
    }
}

fn resolve_tone(theme: &Theme, tone: RowTone) -> Color {
    match tone {
        RowTone::Normal => theme.text,
        RowTone::Muted => theme.muted,
        RowTone::Accent => theme.accent,
        RowTone::Warning => theme.warning(),
        RowTone::Error | RowTone::Deleted | RowTone::Conflict => theme.danger,
        RowTone::Added | RowTone::Untracked => theme.success,
        RowTone::Modified => theme.warning(),
        RowTone::Renamed => theme.info(),
    }
}

fn graph_commit_matches(commit: &super::graph::GitGraphCommit, query_lower: &str) -> bool {
    commit.subject.to_ascii_lowercase().contains(query_lower)
        || commit.short_hash.to_ascii_lowercase().contains(query_lower)
        || commit.hash.to_ascii_lowercase().contains(query_lower)
        || commit.author.to_ascii_lowercase().contains(query_lower)
        || commit
            .refs
            .iter()
            .any(|r| r.to_ascii_lowercase().contains(query_lower))
}

pub(super) fn draw_text_centered_y(
    canvas: &mut Canvas,
    font: &Font,
    text: &str,
    x: f32,
    center_y: f32,
    px: f32,
    color: Color,
) {
    let lh = font.line_height(px);
    let top_y = center_y - lh * 0.5;
    canvas.text(font, text, Vec2::new(x, top_y), px, color);
}

fn draw_icon_glyph(
    canvas: &mut Canvas,
    font: &Font,
    name: &str,
    center: Vec2,
    px: f32,
    color: Color,
) {
    // Prefer real Codicon vector glyphs (trying both exact and underscore forms).
    let alt = name.replace('-', "_");
    if let Some(ch) = codicon_char(name).or_else(|| codicon_char(&alt)) {
        let size = px.max(12.0);
        let rect = Rect::new(center.x - size * 0.5, center.y - size * 0.5, size, size);
        paint_icon_glyph(canvas, ch, rect, color, 1.0, icon_clock());
        return;
    }
    let fallback = match name {
        "chevron-down" | "chevron_down" => "\u{25be}",
        "chevron-right" | "chevron_right" => "\u{25b8}",
        "add" => "+",
        "remove" => "\u{2212}",
        "discard" => "\u{2715}",
        "refresh" => "\u{21bb}",
        "sync" => "\u{21c4}",
        "check" => "\u{2713}",
        "cloud-upload" | "cloud_upload" => "\u{21e7}",
        "archive" => "\u{25a3}",
        "git-branch" | "git_branch" => "\u{2387}",
        "git-stash" | "git_stash" => "\u{25a3}",
        "list-flat" | "list_flat" => "\u{2261}",
        "eye" => "\u{25c9}",
        "trash" => "\u{2715}",
        "go-to-file" | "go_to_file" => "\u{2192}",
        "diff" => "\u{b1}",
        _ => "\u{b7}",
    };
    let sz = font.measure(fallback, px);
    draw_text_centered_y(
        canvas,
        font,
        fallback,
        center.x - sz.x * 0.5,
        center.y,
        px,
        color,
    );
}

pub(super) fn fit_text(font: &Font, text: &str, px: f32, max_width: f32) -> String {
    if max_width <= 0.0 || text.is_empty() {
        return String::new();
    }
    if font.measure(text, px).x <= max_width {
        return text.to_owned();
    }
    let ellipsis = "...";
    let ew = font.measure(ellipsis, px).x;
    if max_width <= ew {
        return String::new();
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let (mut lo, mut hi) = (0usize, ends.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate = format!("{}{ellipsis}", &text[..ends[mid]]);
        if font.measure(&candidate, px).x <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    format!("{}{ellipsis}", text[..ends[lo]].trim_end())
}

/// What the panel asks before something that can lose work, and what its button says.
fn question_before(action: &SourceControlAction) -> Option<(String, String)> {
    let (message, button) = match action {
        SourceControlAction::Discard { paths, .. } => {
            let what = match paths.as_slice() {
                [path] => path.file_name().map_or_else(|| "file".to_owned(), |name| name.to_string_lossy().into_owned()),
                _ => format!("{} files", paths.len()),
            };
            (format!("Discard changes in {what}? This cannot be undone."), "Discard")
        }
        SourceControlAction::DiscardLines { .. } => {
            ("Discard the selected changed lines in the working tree? This cannot be undone.".to_owned(), "Discard")
        }
        SourceControlAction::StashDrop { index, .. } => (format!("Drop stash@{{{index}}}? This cannot be undone."), "Drop"),
        SourceControlAction::AbortOperation { .. } => ("Resolved conflicts and changes since then are lost.".to_owned(), "Abort"),
        SourceControlAction::DeleteBranch { name, force: true, .. } => {
            (format!("Commits that are only on {name} are lost."), "Delete")
        }
        SourceControlAction::CommitAll { paths, .. } => {
            let what = if paths.len() == 1 { "the change".to_owned() } else { format!("all {} changes", paths.len()) };
            (format!("Nothing is staged. Commit {what}?"), "Commit All")
        }
        _ => return None,
    };
    Some((message, button.to_owned()))
}

#[cfg(test)]
mod question_tests {
    use super::*;
    use crate::vcs::{GitOperation, SmartCommitMode};

    /// Presses Commit in a repository with two changes and nothing staged, answers with Enter if
    /// that is asked for, and gives the last subject and what the panel says went wrong.
    fn commit_all(mode: SmartCommitMode, name: &str) -> (bool, String, Option<String>) {
        let folder = std::env::temp_dir().join(format!("hex-commit-all-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let git = |arguments: &[&str]| {
            let done = std::process::Command::new("git").arg("-C").arg(&folder).args(arguments).output().unwrap();
            assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
            String::from_utf8_lossy(&done.stdout).trim_end().to_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        for (key, value) in [("user.name", "Test"), ("user.email", "test@example.com"), ("core.autocrlf", "false")] {
            git(&["config", key, value]);
        }
        std::fs::write(folder.join("a"), "1").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        std::fs::write(folder.join("a"), "2").unwrap();
        std::fs::write(folder.join("new"), "1").unwrap();

        let mut view = SourceControlView::new_owned();
        let controller = view.controller.clone();
        let wait = |done: &dyn Fn(&crate::vcs::SourceControl) -> bool| {
            let start = std::time::Instant::now();
            while !done(&*controller.borrow()) {
                assert!(start.elapsed().as_secs() < 30);
                controller.borrow_mut().tick(std::time::Instant::now());
                controller.borrow_mut().pump();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        controller.borrow_mut().attach_workspace(vec![folder.clone()]);
        controller.borrow_mut().set_smart_commit(mode);
        wait(&|vcs| vcs.commit_box().change_count == 2);
        let repo = controller.borrow().active_repository().unwrap().to_path_buf();
        controller.borrow_mut().set_commit_message("two".to_owned());

        let bounds = Rect::new(0.0, 0.0, 400.0, 600.0);
        let mut ctx = EventCtx::new(bounds, bounds, true, true, false, true, Font::default());
        view.trigger_action(SourceControlAction::Commit { repo, no_verify: false, sign_off: false }, &mut ctx);
        let asked = view.pending_confirm.as_ref().map(|asked| asked.message.clone());
        if let Some(message) = &asked {
            assert_eq!(message, "Nothing is staged. Commit all 2 changes?");
            view.handle_key(&mut ctx, Key::Enter, horizon_input::Modifiers::default());
            assert!(view.pending_confirm.is_none());
        }
        wait(&|vcs| vcs.last_notice().is_some());
        let failed = controller.borrow().last_notice().filter(|notice| notice.is_error()).map(|notice| notice.text.clone());
        let out = (asked.is_some(), git(&["log", "-1", "--format=%s"]), failed);
        if out.1 == "two" {
            assert_eq!(git(&["status", "--short"]), "");
        }
        let _ = std::fs::remove_dir_all(&folder);
        out
    }

    #[test]
    fn a_commit_with_nothing_staged_asks_takes_all_or_says_why_not() {
        assert_eq!(commit_all(SmartCommitMode::Ask, "ask"), (true, "two".to_owned(), None));
        assert_eq!(commit_all(SmartCommitMode::Always, "always"), (false, "two".to_owned(), None));
        let why = "git commit failed: Nothing is staged. Stage the changes to commit first.";
        assert_eq!(commit_all(SmartCommitMode::Never, "never"), (false, "one".to_owned(), Some(why.to_owned())));
    }

    #[test]
    fn nothing_that_loses_work_goes_without_a_question() {
        let repo = PathBuf::from("no-such-repository");
        let delete = |force| SourceControlAction::DeleteBranch { repo: repo.clone(), name: "topic".to_owned(), force };
        let abort = SourceControlAction::AbortOperation { repo: repo.clone(), operation: GitOperation::Rebasing };
        for action in [delete(true), abort, SourceControlAction::StashDrop { repo: repo.clone(), index: 0 }] {
            let mut view = SourceControlView::new_owned();
            let bounds = Rect::new(0.0, 0.0, 400.0, 600.0);
            let mut ctx = EventCtx::new(bounds, bounds, true, true, false, true, Font::default());
            view.trigger_action(action.clone(), &mut ctx);
            assert_eq!(view.pending_confirm.as_ref().map(|asked| &asked.action), Some(&action));
        }
        // Git itself refuses that one if it would lose something.
        assert_eq!(question_before(&delete(false)), None);
    }
}

#[cfg(test)]
mod message_tests {
    use horizon_input::{InputState, Modifiers};
    use horizon_ui::{Ui, WidgetId};

    use super::*;

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 400.0, 700.0);

    /// The panel with two repositories that have a commit each.
    struct Panel {
        ui: Ui,
        id: WidgetId,
        input: InputState,
        vcs: SharedSourceControl,
        folder: PathBuf,
    }

    impl Panel {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("hex-message-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            let repositories = ["first", "second"].map(|name| {
                let repository = folder.join(name);
                std::fs::create_dir_all(&repository).unwrap();
                let git = |arguments: &[&str]| {
                    let done = std::process::Command::new("git").arg("-C").arg(&repository).args(arguments).output().unwrap();
                    assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
                };
                git(&["init", "-q", "-b", "main"]);
                for (key, value) in [("user.name", "Test"), ("user.email", "test@example.com"), ("core.autocrlf", "false")] {
                    git(&["config", key, value]);
                }
                std::fs::write(repository.join("a"), "1").unwrap();
                git(&["add", "-A"]);
                git(&["commit", "-q", "-m", &format!("Begin {name}")]);
                repository
            });
            let vcs: SharedSourceControl = Rc::new(RefCell::new(SourceControl::new()));
            vcs.borrow_mut().attach_workspace(repositories.into());
            let mut ui = Ui::new();
            let id = ui.add(SourceControlView::new(Rc::clone(&vcs)));
            ui.style_mut(id).unwrap().size = BOUNDS.size();
            let mut panel = Self { ui, id, input: InputState::default(), vcs, folder };
            let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while panel.vcs.borrow().repositories().iter().filter(|repository| repository.status.is_some()).count() < 2 {
                assert!(std::time::Instant::now() < until, "both repositories are read");
                panel.vcs.borrow_mut().tick(std::time::Instant::now());
                panel.frame();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panel.goes_to("first");
            panel
        }

        fn frame(&mut self) {
            self.ui.update(&self.input, BOUNDS, 0.016);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        fn send(&mut self, event: InputEvent) {
            self.input.push(event);
            self.frame();
        }

        fn goes_to(&mut self, repository: &str) {
            let root = self.folder.join(repository);
            self.vcs.borrow_mut().set_active_repository(Some(root));
            self.frame();
            assert!(self.vcs.borrow().active_repository().is_some_and(|active| active.ends_with(repository)));
        }

        fn view(&self) -> &SourceControlView {
            self.ui.get(self.id).unwrap()
        }

        fn click(&mut self, target: TextTarget) {
            let at = SourceControlView::field(&self.view().compute_rects(BOUNDS), target).center();
            for down in [true, false] {
                self.send(InputEvent::mouse(MouseButton::Left, down, at));
            }
            assert_eq!(self.view().focus_target, target);
        }

        fn types(&mut self, text: &str) {
            for letter in text.chars() {
                self.send(InputEvent::Text(letter.to_string()));
            }
        }

        fn key(&mut self, key: Key) {
            self.send(InputEvent::key(key, true));
            self.send(InputEvent::key(key, false));
        }

        fn with_primary(&mut self, key: Key) {
            let mac = cfg!(target_os = "macos");
            self.send(InputEvent::Modifiers(Modifiers { control: !mac, super_key: mac, ..Modifiers::default() }));
            self.key(key);
            self.send(InputEvent::Modifiers(Modifiers::default()));
        }

        fn draft(&self) -> String {
            let vcs = self.vcs.borrow();
            vcs.commit_draft_for(vcs.active_repository().unwrap()).to_owned()
        }

        fn end(self) {
            let folder = self.folder.clone();
            drop(self);
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn a_message_is_written_like_any_text() {
        let mut panel = Panel::new("text");
        panel.click(TextTarget::Commit);
        let low = panel.view().compute_rects(BOUNDS).commit_input.height;
        panel.types("Frst line");
        panel.key(Key::Home);
        panel.key(Key::Right);
        panel.types("i");
        assert_eq!(panel.draft(), "First line");
        panel.key(Key::End);
        panel.key(Key::Enter);
        panel.types("why");
        assert_eq!(panel.draft(), "First line\nwhy");
        assert!(panel.view().compute_rects(BOUNDS).commit_input.height > low + 5.0, "it grows with its text");
        panel.with_primary(Key::Z);
        assert!(panel.draft().starts_with("First line") && !panel.draft().contains("why"), "{:?}", panel.draft());
        panel.with_primary(Key::A);
        panel.types("x");
        assert_eq!(panel.draft(), "x");
        panel.end();
    }

    #[test]
    fn a_line_that_is_too_long_is_named_while_the_caret_is_in_it() {
        let mut panel = Panel::new("long");
        panel.vcs.borrow_mut().set_message_lengths(10, 20);
        panel.click(TextTarget::Commit);
        let note = |panel: &Panel| panel.view().compute_rects(BOUNDS).length_note.map(|(_, note)| note);
        panel.types("0123456789");
        assert_eq!(note(&panel), None);
        panel.types("ab");
        assert_eq!(note(&panel).as_deref(), Some("2 characters over 10 in this line"));
        panel.key(Key::Enter);
        panel.types("0123456789ab");
        assert_eq!(note(&panel), None, "the other lines may be longer");
        panel.end();
    }

    #[test]
    fn every_repository_keeps_its_message_and_older_ones_come_back() {
        let mut panel = Panel::new("drafts");
        panel.click(TextTarget::Commit);
        panel.types("for the first");
        panel.goes_to("second");
        assert_eq!(panel.draft(), "");
        panel.types("mine");
        panel.goes_to("first");
        assert_eq!(panel.draft(), "for the first");
        panel.goes_to("second");
        assert_eq!(panel.draft(), "mine");
        // Up goes to the beginning of the text first, and from there to the messages before.
        panel.key(Key::Home);
        panel.key(Key::Up);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while panel.draft() == "mine" {
            assert!(std::time::Instant::now() < until, "the older message comes");
            panel.key(Key::Up);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(panel.draft(), "Begin second");
        panel.key(Key::End);
        panel.key(Key::Down);
        assert_eq!(panel.draft(), "mine");
        panel.end();
    }

    #[test]
    fn the_filter_is_written_in_its_middle_and_emptied_with_escape() {
        let mut panel = Panel::new("filter");
        panel.click(TextTarget::Filter);
        panel.types("abd");
        panel.key(Key::Left);
        panel.types("c");
        assert_eq!(panel.vcs.borrow().filter(), "abcd");
        assert_eq!(panel.draft(), "", "it isn't the message");
        panel.key(Key::Escape);
        assert_eq!(panel.vcs.borrow().filter(), "");
        assert_eq!(panel.view().filter_box.text(), "");
        panel.end();
    }
}

#[cfg(test)]
mod paragraph_tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn a_notice_gets_as_many_lines_as_it_needs_up_to_three() {
        let controller: SharedSourceControl = Rc::new(RefCell::new(SourceControl::new()));
        let view = SourceControlView::new(Rc::clone(&controller));
        *view.paper.borrow_mut() = Some(Paper { font: Font::ui(), width: 390.0, px: 12.5, row_h: 28.0 });
        let bar_for = |text: &str| {
            controller.borrow_mut().refuse(text);
            let bar = view.compute_rects(Rect::new(0.0, 0.0, 390.0, 600.0)).notice_bar.expect("a notice");
            (bar.height, view.notice_lines(text, bar.width))
        };
        assert_eq!(bar_for("Pushed main."), (NOTICE_HEIGHT, vec!["Pushed main.".to_owned()]));
        let stopped = "git merge stopped on 1 conflicted file. Resolve it in Source Control, then continue or abort.";
        let (height, lines) = bar_for(stopped);
        assert_eq!((lines.len(), lines.join(" ")), (2, stopped.to_owned()));
        assert!(height > NOTICE_HEIGHT + 10.0, "{height}");
        let (_, lines) = bar_for(&[stopped; 4].join(" "));
        assert!(lines.len() == MOST_NOTICE_LINES && lines[2].ends_with("..."), "{lines:?}");
    }

    #[test]
    fn a_paragraph_uses_the_width_of_the_panel() {
        let text = "This repository has settings or files in .git that Hex doesn't know as harmless. They can start programs.";
        let row = |kind, text: &str| SourceControlRow { kind, ..super::super::view::note_row(text, text) };
        let flat = |width: f32| {
            let paper = Paper { font: Font::ui(), width, px: 12.5, row_h: 28.0 };
            let mut out = Vec::new();
            flatten_rows(vec![row(RowKind::Paragraph, text), row(RowKind::Note, "after")], 0, Some(&paper), &mut out);
            (paper, out)
        };
        let (paper, rows) = flat(390.0);
        let lines = &rows[0].lines;
        assert_eq!(lines.join(" "), text);
        let room = 390.0 - ROW_PAD_X * 2.0;
        for pair in lines.windows(2) {
            let next = pair[1].split(' ').next().unwrap();
            let with_next = paper.font.measure(&format!("{} {next}", pair[0]), paper.px).x;
            assert!(paper.font.measure(&pair[0], paper.px).x <= room && with_next > room, "{pair:?}");
        }
        assert_eq!(rows.last().unwrap().row.text, "after");
        assert_eq!(rows.iter().map(|row| row.part).collect::<Vec<_>>(), [(0..rows.len() - 1).collect(), vec![0]].concat());
        let names: HashSet<&str> = rows.iter().map(|row| row.row.id.as_str()).collect();
        assert_eq!(names.len(), rows.len());
        // Two lines need two rows of a list. With more of them it shows that they stand closer than rows.
        let (_, narrow) = flat(200.0);
        assert!(narrow.len() > rows.len());
        assert!(narrow.len() - 1 < narrow[0].lines.len(), "{} rows for {:?}", narrow.len() - 1, narrow[0].lines);
    }
}

#[cfg(test)]
mod graph_contrast_tests {
    use super::*;
    use horizon_ui::theme::contrast_ratio;

    #[test]
    fn the_graph_hash_reads_in_every_theme_selected_or_not() {
        for (key, _) in crate::theme::AVAILABLE_THEMES {
            let theme = crate::theme::Theme::by_name(key).expect("a shipped theme loads");
            let ui = theme.ui_theme();
            for selected in [false, true] {
                let ground = graph_row_ground(ui, selected).with_alpha(1.0);
                let ink = graph_ink(ui.accent_text(), ground);
                let ratio = contrast_ratio(ink, ground);
                assert!(
                    ratio >= READABLE_CONTRAST,
                    "{key}, selected {selected}: hash {ratio:.2}:1"
                );
            }
        }
    }
}
