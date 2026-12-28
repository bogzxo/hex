//! Hex IDE application integration for documents: the real side-by-side/unified diff viewer as a
//! tab, the split editor (two live panes with a draggable divider), Back/Forward places, external
//! change handling and the editor user commands that had no menu entry yet.
//!
//! The mounted editor stays authoritative: every widget here is swapped in and out of the center
//! `Ui` with the same guarded swap as `HexApp::mount_active_editor`, so the `Editor` owns the real
//! widgets (and so every dirty buffer) whenever `with_editor` runs.
//!
//! Host wiring (owned by `src/app.rs`):
//! - Declare `mod documents;` and add `documents_state: documents::DocumentsState` initialised with
//!   `documents::DocumentsState::default()` on `HexApp`.
//! - `unmount_active_editor`: first line `self.documents_unmount();`.
//! - `mount_active_editor`: call `self.documents_mount();` as the last statement of the method and
//!   in the `mounted_tab == wanted` early return.
//! - `focus_editor_slot`: `let slot_id = self.documents_focus_target().or(self.editor_slot);`.
//! - `update`: after the final `self.mount_active_editor();` call `self.documents_tick(c.input);`.
//! - `poll_background_modules`: `self.documents_follow_typing();` before the tools are polled.
//! - The `poll_external_changes` result in `update`: `self.documents_handle_external(external);`.
//! - `RunCommand`: try `self.documents_run_command(&cmd)` first; add
//!   `commands.extend(HexApp::documents_commands())` to the catalog.
//! - Auto Save (`auto_save.rs`) saves with `ed.save_tab_quietly()`, which does not tidy.

use std::collections::VecDeque;
use std::path::PathBuf;

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::editor::CodeEditor;
use horizon::ui::{Action, Ui, WidgetId};
use horizon_input::{InputState, MouseButton};
use horizon_syntax::FoldKind;
use horizon_ui::containers::{SplitAxis, Splitter};
use horizon_text::{LetterCase, TextDocument, TextPosition};

use super::saving_words;
use super::windows::SHEET_Z;
use crate::bridge::{AppAction, CommandDescriptor};
use crate::dock::{DockWorkbenchHost, SecondRow};
use crate::editor::{
    ChangeStep, DiffKind, DiffViewAction, Editor, EditorError, EditorTab, ExternalChangeKind, PendingClosePrompt, SaveOutcome,
    SideBySideDiff, TabId, TabPlace,
};
use crate::theme::ComparisonMenu;

/// Smallest width either split pane may be dragged to, and the smallest height when they are above each other.
const MIN_PANE_W: f32 = 120.0;
const MIN_PANE_H: f32 = 72.0;
/// How far from an edge of the editor a tab is let go to split it there, as a part of its size.
const EDGE: f32 = 1.0 / 3.0;
/// Pointer distance from an even split within which the divider snaps to the middle.
const SPLIT_SNAP_UNITS: f32 = 12.0;

/// The keys that grow a selection and shrink it again. On a Mac Option and Shift with an arrow select words.
const GROW: &str = if cfg!(target_os = "macos") { "Ctrl+Shift+Alt+Right" } else { "Shift+Alt+Right" };
const SHRINK: &str = if cfg!(target_os = "macos") { "Ctrl+Shift+Alt+Left" } else { "Shift+Alt+Left" };

/// The `edit.` commands that write lines or the letters of a selection anew.
const CHANGES_LINES: &[&str] = &[
    "sort_lines",
    "sort_lines_backward",
    "remove_double_lines",
    "reverse_lines",
    "trim_line_ends",
    "indent_with_spaces",
    "indent_with_tabs",
    "upper_case",
    "lower_case",
    "title_case",
    "snake_case",
    "camel_case",
    "pascal_case",
    "kebab_case",
];

fn change_lines(document: &mut TextDocument, name: &str, tab_size: usize) {
    let case = match name {
        "upper_case" => LetterCase::Upper,
        "lower_case" => LetterCase::Lower,
        "title_case" => LetterCase::Title,
        "snake_case" => LetterCase::Snake,
        "camel_case" => LetterCase::Camel,
        "pascal_case" => LetterCase::Pascal,
        "kebab_case" => LetterCase::Kebab,
        _ => {
            match name {
                "sort_lines" | "sort_lines_backward" => document.sort_lines(name == "sort_lines_backward"),
                "remove_double_lines" => document.remove_double_lines(),
                "reverse_lines" => document.reverse_lines(),
                "trim_line_ends" => document.trim_line_ends(),
                _ => document.indent_with(name == "indent_with_tabs", tab_size),
            };
            return;
        }
    };
    document.change_case(case);
}

#[derive(Clone, Copy, PartialEq)]
struct AppliedLayout {
    split: bool,
    stacked: bool,
    width: i32,
    height: i32,
    top: i32,
    /// The width of the left pane, or the height of the upper one.
    first: i32,
    /// The height of what stands between two panes above each other, the tabs and breadcrumbs of the lower one.
    head: i32,
    active_left: bool,
}

/// Per-instance host state for document views inside `HexApp`.
///
/// Cheap and side-effect-free: builds no widgets and touches no files until the first
/// [`HexApp::documents_mount`].
#[derive(Default)]
pub(super) struct DocumentsState {
    /// The tab and text version last seen in each pane, for `documents_follow_typing`.
    typed: [Option<(TabId, u64)>; 2],
    /// The tabs that were unsaved when the strip was last made.
    pub(super) shown_unsaved: Vec<TabId>,
    /// The tabs that the language servers know of, or would if there was one for them.
    pub(super) told: Vec<TabId>,
    /// The tabs whose file was gone when the strip was last made.
    pub(super) shown_deleted: Vec<TabId>,
    /// The tabs of each group in the order of its row, to know which one was clicked.
    pub(super) rows: [Vec<TabId>; 2],
    /// The tab that is dragged out of its row.
    dragged: Option<TabId>,
    /// The comparison of the group with the keyboard, and the one of the other group.
    diff_slot: Option<WidgetId>,
    mounted_diff: Option<TabId>,
    second_diff_slot: Option<WidgetId>,
    mounted_second_diff: Option<TabId>,
    secondary_slot: Option<WidgetId>,
    mounted_secondary: Option<TabId>,
    /// The tab that was in the second pane last, also while its editor is back in it.
    seen_secondary: Option<TabId>,
    /// The second pane shows the active file once more.
    mounted_twin: bool,
    /// Stands in the second pane while its editor is looked at beside the first.
    stand_in: Option<CodeEditor>,
    /// The line between both panes.
    line: Option<WidgetId>,
    /// The share of the room that the line was given last. Another one is where somebody dragged it.
    line_ratio: f32,
    applied: Option<AppliedLayout>,
    /// Active in-compositor top-anchored confirmation sheet (`ShowSheet`).
    sheet: Option<DocumentsSheet>,
    /// What else another program changed, to be asked about when the sheet is gone.
    changed: VecDeque<Changed>,
}

impl DocumentsState {
    /// Whether the text of a tab other than the one in the editor slot is on screen.
    pub(super) fn mounted_beside(&self) -> bool {
        self.mounted_diff.is_some() || self.mounted_secondary.is_some() || self.mounted_second_diff.is_some()
    }
}

/// Top-anchored in-compositor confirmation sheet (C# `ShowSheet`: `460px` card unfurling over
/// `0.26s` beneath the titlebar with `UIScrim * 0.75` dim).
struct DocumentsSheet {
    widget: WidgetId,
    previous_focus: Option<WidgetId>,
    kind: SheetKind,
}

/// Something with unsaved changes whose file another program wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Changed {
    Tab(TabId),
    /// A scene or a prefab of the Engine workspace.
    Scene(PathBuf),
}

#[derive(Debug, Clone)]
enum SheetKind {
    ChangedOutside {
        changed: Changed,
        name: String,
    },
    DirtyClose {
        title: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SheetOutcome {
    Save,
    DontSave,
    SaveAs,
    Cancel,
}

const SHEET_WIDTH: f32 = 460.0;
const SHEET_HEIGHT: f32 = 168.0;
const SHEET_UNFURL_SECS: f32 = 0.26;

struct DirtyCloseSheetWidget {
    title: String,
    body: String,
    primary_label: String,
    danger_label: String,
    cancel_label: String,
    /// What the button in the middle means.
    middle: SheetOutcome,
    progress: f32,
    closing: bool,
    outcome: Option<SheetOutcome>,
    hover: Option<glam::Vec2>,
}

impl DirtyCloseSheetWidget {
    fn new(
        title: impl Into<String>,
        body: impl Into<String>,
        primary_label: impl Into<String>,
        danger_label: impl Into<String>,
        cancel_label: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            primary_label: primary_label.into(),
            danger_label: danger_label.into(),
            cancel_label: cancel_label.into(),
            middle: SheetOutcome::Cancel,
            progress: 0.0,
            closing: false,
            outcome: None,
            hover: None,
        }
    }

    fn card_rect(&self, bounds: horizon_core::Rect) -> horizon_core::Rect {
        let t = self.progress.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        let ease = 1.0 - inv * inv * inv;
        let x = bounds.x + ((bounds.width - SHEET_WIDTH) * 0.5).max(16.0);
        let w = SHEET_WIDTH.min((bounds.width - 32.0).max(240.0));
        let start_y = bounds.y - SHEET_HEIGHT + 8.0;
        let target_y = bounds.y + 36.0;
        horizon_core::Rect::new(x, start_y + (target_y - start_y) * ease, w, SHEET_HEIGHT)
    }

    fn button_rects(
        &self,
        card: horizon_core::Rect,
    ) -> (horizon_core::Rect, horizon_core::Rect, horizon_core::Rect) {
        let bh = 30.0;
        let by = card.bottom() - bh - 16.0;
        // A letter of 12 pixels is hardly ever wider than 6.8.
        let wide = |label: &str, least: f32| (label.chars().count() as f32 * 6.8 + 20.0).max(least);
        let (save, cancel, danger) =
            (wide(&self.primary_label, 88.0), wide(&self.cancel_label, 84.0), wide(&self.danger_label, 108.0));
        let save = horizon_core::Rect::new(card.right() - 16.0 - save, by, save, bh);
        let cancel = horizon_core::Rect::new(save.x - 8.0 - cancel, by, cancel, bh);
        let danger = horizon_core::Rect::new(card.x + 16.0, by, danger, bh);
        (danger, cancel, save)
    }
}

impl horizon_ui::Widget for DirtyCloseSheetWidget {
    fn measure(&self, _font: &horizon_graphics::Font, available: glam::Vec2) -> glam::Vec2 {
        available
    }

    fn paint(&self, ctx: &mut horizon_ui::Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        let a = self.progress.clamp(0.0, 1.0);
        // UIScrim * 0.75 backdrop dim.
        c.fill_rect(b, horizon_core::Color::rgba(0.0, 0.0, 0.0, 0.55 * a));
        let card = self.card_rect(b);
        c.rounded_rect(
            horizon_core::Rect::new(
                card.x - 6.0,
                card.y + 6.0,
                card.width + 12.0,
                card.height + 12.0,
            ),
            14.0,
            horizon_core::Color::rgba(0.0, 0.0, 0.0, 0.42 * a),
        );
        c.rounded_rect(card, 10.0, t.surface.with_alpha(0.99 * a));
        c.stroke_rect(
            card,
            10.0,
            1.0,
            t.border.with_alpha(t.border.a.max(0.2) * a),
        );

        c.text(
            ctx.font,
            &self.title,
            glam::Vec2::new(card.x + 18.0, card.y + 18.0),
            14.5,
            t.text.with_alpha(a),
        );
        let mut by = card.y + 46.0;
        for line in self.body.lines() {
            c.text(
                ctx.font,
                line,
                glam::Vec2::new(card.x + 18.0, by),
                12.0,
                t.muted.with_alpha(a),
            );
            by += ctx.font.line_height(12.0) + 2.0;
        }
        let draw_btn = |c: &mut horizon_graphics::Canvas,
                        rect: horizon_core::Rect,
                        label: &str,
                        fill: horizon_core::Color,
                        ink: horizon_core::Color| {
            let hovered = self.hover.is_some_and(|p| rect.contains(p));
            let f = if hovered {
                fill.with_alpha((fill.a + 0.14).min(1.0) * a)
            } else {
                fill.with_alpha(fill.a * a)
            };
            c.rounded_rect(rect, 6.0, f);
            let lw = ctx.font.measure(label, 12.0).x;
            c.text(
                ctx.font,
                label,
                glam::Vec2::new(
                    rect.x + (rect.width - lw) * 0.5,
                    rect.y + (rect.height - ctx.font.line_height(12.0)) * 0.5,
                ),
                12.0,
                ink.with_alpha(a),
            );
        };

        let (danger, cancel, save) = self.button_rects(card);
        draw_btn(
            c,
            danger,
            &self.danger_label,
            t.danger,
            horizon_core::Color::WHITE,
        );
        draw_btn(c, cancel, &self.cancel_label, t.elevated, t.text);
        draw_btn(c, save, &self.primary_label, t.accent, t.on_accent);
    }

    fn event(&mut self, ctx: &mut horizon_ui::EventCtx, event: &horizon_input::Event) {
        match &event.event {
            horizon_input::InputEvent::Pointer(p) if p.phase == horizon_input::Phase::Move => {
                self.hover = Some(p.position);
                ctx.redraw();
            }
            horizon_input::InputEvent::Scroll(_) => ctx.consume(),
            horizon_input::InputEvent::Pointer(p)
                if p.button == horizon_input::MouseButton::Left
                    && p.phase == horizon_input::Phase::Down =>
            {
                let position = p.position;
                let card = self.card_rect(ctx.bounds);
                let (danger, cancel, save) = self.button_rects(card);
                if danger.contains(position) {
                    self.outcome = Some(SheetOutcome::DontSave);
                    self.closing = true;
                } else if cancel.contains(position) {
                    self.outcome = Some(self.middle);
                    self.closing = true;
                } else if !card.contains(position) {
                    self.outcome = Some(SheetOutcome::Cancel);
                    self.closing = true;
                } else if save.contains(position) {
                    self.outcome = Some(SheetOutcome::Save);
                    self.closing = true;
                }
                ctx.consume();
                ctx.redraw();
            }
            horizon_input::InputEvent::Key {
                key: horizon_input::Key::Escape,
                down: true,
                ..
            } => {
                self.outcome = Some(SheetOutcome::Cancel);
                self.closing = true;
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

fn fill_both() -> Style {
    Style {
        anchor: Origin::TopLeft,
        pivot: Some(Origin::TopLeft),
        fill: Fill::Both,
        ..Default::default()
    }
}

/// The place in an action of a dragged tab.
fn point_of(text: &str) -> Option<Vec2> {
    let (x, y) = text.split_once(':')?;
    Some(vec2(x.parse().ok()?, y.parse().ok()?))
}

fn pane(at: Rect) -> Style {
    Style {
        anchor: Origin::TopLeft,
        pivot: Some(Origin::TopLeft),
        position: at.min(),
        size: at.size(),
        fill: Fill::None,
        ..Default::default()
    }
}

fn show(center: &mut Ui, id: Option<WidgetId>, visible: bool) {
    if let Some(id) = id
        && center.is_visible(id) != visible
    {
        center.set_visible(id, visible);
    }
}

impl super::HexApp {
    // ------------------------------------------------------------------
    // Mounting
    // ------------------------------------------------------------------

    fn documents_ensure_slots(&mut self) {
        if self.documents_state.diff_slot.is_some() {
            return;
        }
        let Some(wb_id) = self.workbench_host else {
            return;
        };
        let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id) else {
            return;
        };
        let center = wb.ensure_center_ui();

        let diff = center.add(SideBySideDiff::placeholder());
        center.set_style(diff, fill_both());
        center.set_visible(diff, false);

        let second_diff = center.add(SideBySideDiff::placeholder());
        center.set_style(second_diff, pane(Rect::ZERO));
        center.set_visible(second_diff, false);

        let secondary = center.add(CodeEditor::new(""));
        center.set_style(secondary, pane(Rect::ZERO));
        center.set_visible(secondary, false);

        let line = center.add(Splitter::default());
        center.set_style(line, pane(Rect::ZERO));
        center.set_visible(line, false);

        self.documents_state.diff_slot = Some(diff);
        self.documents_state.second_diff_slot = Some(second_diff);
        self.documents_state.secondary_slot = Some(secondary);
        self.documents_state.line = Some(line);
        self.documents_state.line_ratio = Splitter::default().ratio;
    }

    /// Returns every widget this module mounted to the `Editor`. Call before touching tabs.
    pub(super) fn documents_unmount(&mut self) {
        self.documents_sync_mounts([None, None], None, false);
    }

    /// Mounts what the active tab needs beyond the primary editor slot (the diff viewer, the
    /// second split pane) and lays the center out. Idempotent; call after `mount_active_editor`.
    pub(super) fn documents_mount(&mut self) {
        if self.workbench_host.is_none() {
            return;
        }
        self.documents_ensure_slots();
        let is_diff = |id: &TabId| self.editor.tab_by_id(*id).is_some_and(|(_, tab)| tab.is_diff());
        let (front, beside) = (self.editor.active_tab().map(EditorTab::id), self.documents_tab_beside());
        let want_diffs = [front.filter(is_diff), beside.filter(is_diff)];
        let want_secondary = beside.filter(|id| !is_diff(id));
        self.documents_sync_mounts(want_diffs, want_secondary, self.editor.is_twin());
        self.documents_layout();
    }

    /// The tab that the group without the keyboard shows, unless it is the one of the other group too.
    pub(super) fn documents_tab_beside(&self) -> Option<TabId> {
        let (front, beside) = self.editor.split_tabs();
        beside.filter(|_| beside != front)
    }

    /// The tab whose editor is in the second split pane.
    pub(super) fn documents_split_tab(&self) -> Option<TabId> {
        self.documents_state.mounted_secondary
    }

    /// Whether an editor in the window has the text of `tab` now.
    pub(super) fn documents_is_mounted(&self, tab: TabId) -> bool {
        self.mounted_tab == Some(tab) || self.documents_state.mounted_secondary == Some(tab)
    }

    /// The editor of the window that has the text of `tab` now.
    fn documents_slot_of(&self, tab: TabId) -> Option<WidgetId> {
        let state = &self.documents_state;
        let shown = [(self.mounted_tab, self.editor_slot), (state.mounted_secondary, state.secondary_slot)];
        shown.into_iter().find_map(|(shown, slot)| slot.filter(|_| shown == Some(tab)))
    }

    /// Looks at the text of `tab` without waking the window. While an editor shows it, the text is there and the document of
    /// the tab is empty, so nobody may look only at that one.
    pub(super) fn documents_read_text<R>(&self, tab: TabId, look: impl FnOnce(&TextDocument) -> R) -> Option<R> {
        match self.documents_slot_of(tab) {
            Some(slot) => {
                self.read_center_ui(|ui| ui.get::<CodeEditor>(slot).map(|code| look(code.document()))).flatten()
            }
            None => self.editor.tab_by_id(tab).map(|(_, tab)| look(tab.document())),
        }
    }

    /// Runs `work` on the editor in the second split pane.
    pub(super) fn documents_with_split_editor<R>(
        &mut self,
        work: impl FnOnce(&mut CodeEditor) -> R,
    ) -> Option<R> {
        let slot = self.documents_state.secondary_slot?;
        let wb = self.ui.get_mut::<DockWorkbenchHost>(self.workbench_host?)?;
        wb.ensure_center_ui().get_mut::<CodeEditor>(slot).map(work)
    }

    /// Runs `work` on the comparison that is in the window, in the group with the keyboard.
    pub(super) fn documents_with_shown_diff<R>(
        &mut self,
        work: impl FnOnce(&mut SideBySideDiff) -> R,
    ) -> Option<R> {
        self.documents_with_diff(false, work)
    }

    /// The same for the other group with `beside`.
    pub(super) fn documents_with_diff<R>(
        &mut self,
        beside: bool,
        work: impl FnOnce(&mut SideBySideDiff) -> R,
    ) -> Option<R> {
        let state = &self.documents_state;
        let (mounted, slot) = if beside {
            (state.mounted_second_diff, state.second_diff_slot)
        } else {
            (state.mounted_diff, state.diff_slot)
        };
        let slot = slot.filter(|_| mounted.is_some())?;
        let wb = self.ui.get_mut::<DockWorkbenchHost>(self.workbench_host?)?;
        wb.ensure_center_ui()
            .get_mut::<SideBySideDiff>(slot)
            .map(work)
    }

    fn documents_sync_mounts(
        &mut self,
        want_diffs: [Option<TabId>; 2],
        want_secondary: Option<TabId>,
        want_twin: bool,
    ) {
        let Some(wb_id) = self.workbench_host else {
            return;
        };
        let theme = self.ui.theme;
        let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id) else {
            return;
        };
        let center = wb.ensure_center_ui();
        let state = &mut self.documents_state;
        let editor = &mut self.editor;

        let mut diffs = [
            (state.diff_slot, &mut state.mounted_diff, want_diffs[0]),
            (state.second_diff_slot, &mut state.mounted_second_diff, want_diffs[1]),
        ];
        // Both go back into their tabs first, since two that change places would each be asked for while they are out.
        for (slot, mounted, want) in &mut diffs {
            if **mounted != *want
                && let (Some(old), Some(slot)) = (mounted.take(), *slot)
                && let Some(slot) = center.get_mut::<SideBySideDiff>(slot)
                && !editor.swap_tab_diff(old, slot)
            {
                // The tab went away while mounted: do not hand its diff to the next tab.
                *slot = SideBySideDiff::placeholder();
            }
        }
        for (slot, mounted, want) in diffs {
            if *mounted != want
                && let (Some(id), Some(slot)) = (want, slot)
                && let Some(slot) = center.get_mut::<SideBySideDiff>(slot)
                && editor.swap_tab_diff(id, slot)
            {
                slot.take_colors(&theme);
                *mounted = Some(id);
            }
        }

        if state.mounted_twin && !want_twin {
            state.mounted_twin = false;
            if let Some(slot_id) = state.secondary_slot
                && let Some(slot) = center.get_mut::<CodeEditor>(slot_id)
                && !editor.swap_twin_widget(slot)
            {
                *slot = CodeEditor::new("");
            }
        }
        if state.mounted_secondary != want_secondary {
            if let (Some(old), Some(slot_id)) =
                (state.mounted_secondary.take(), state.secondary_slot)
                && let Some(slot) = center.get_mut::<CodeEditor>(slot_id)
                && !editor.swap_tab_widget(old, slot)
            {
                *slot = CodeEditor::new("");
            }
            if let (Some(id), Some(slot_id)) = (want_secondary, state.secondary_slot)
                && let Some(slot) = center.get_mut::<CodeEditor>(slot_id)
                && editor.swap_tab_widget(id, slot)
            {
                state.mounted_secondary = Some(id);
                let left = state.seen_secondary.replace(id);
                if left != Some(id) {
                    slot.end_drag();
                    if let Some(left) = left {
                        editor.end_drag_in(left);
                    }
                    if center.captured() == Some(slot_id) {
                        center.cancel_capture();
                    }
                }
            }
        }
        if want_twin
            && !state.mounted_twin
            && let Some(slot_id) = state.secondary_slot
            && let Some(slot) = center.get_mut::<CodeEditor>(slot_id)
        {
            state.mounted_twin = editor.swap_twin_widget(slot);
        }
    }

    fn documents_body_rect(&self) -> Rect {
        self.workbench_host
            .and_then(|id| self.ui.get::<DockWorkbenchHost>(id))
            .map(|wb| wb.center_rects().1)
            .unwrap_or(Rect::ZERO)
    }

    /// The room that the two panes of a split share, below the rows above the text and without what stands between them.
    fn documents_split_room(&self) -> Rect {
        let (body, top) = (self.documents_body_rect(), self.outline_text_top());
        let height = body.height - top - self.documents_lower_head();
        Rect::new(body.x, body.y + top, body.width.max(0.0), height.max(0.0))
    }

    /// The height of the tabs and the breadcrumbs of the lower one of two editors above each other.
    fn documents_lower_head(&self) -> f32 {
        if !self.editor.is_split() || !self.editor.is_split_stacked() {
            return 0.0;
        }
        let host = self.workbench_host.and_then(|id| self.ui.get::<DockWorkbenchHost>(id));
        host.map_or(0.0, |host| host.center_rects().0.height) + self.outline_crumbs_height()
    }

    /// The line between two panes, which says how long each of them is.
    fn documents_line(&self) -> Splitter {
        let (axis, least) = if self.editor.is_split_stacked() {
            (SplitAxis::Vertical, MIN_PANE_H)
        } else {
            (SplitAxis::Horizontal, MIN_PANE_W)
        };
        Splitter::new(axis, self.editor.split_ratio()).with_least(least, least).with_snap(SPLIT_SNAP_UNITS)
    }

    /// How long the first of two panes is, in the direction the editor is split in.
    fn documents_first_pane(&self) -> f32 {
        let first = self.documents_line().first_rect(self.documents_split_room());
        if self.editor.is_split_stacked() { first.height } else { first.width }
    }

    /// The place of a group from the corner of the document area, without its tabs. The breadcrumbs are at its top.
    pub(super) fn documents_group_place(&self, group: usize) -> Rect {
        let body = self.documents_body_rect();
        let whole = Rect::new(0.0, 0.0, body.width, body.height);
        if !self.editor.is_split() {
            return if group == 0 { whole } else { Rect::ZERO };
        }
        let first = self.documents_first_pane();
        if self.editor.is_split_stacked() {
            let end = self.outline_text_top() + first;
            let begin = end + Splitter::GAP + self.documents_lower_head() - self.outline_crumbs_height();
            [Rect::new(0.0, 0.0, body.width, end), Rect::new(0.0, begin, body.width, (body.height - begin).max(0.0))][group]
        } else {
            let begin = first + Splitter::GAP;
            [Rect::new(0.0, 0.0, first, body.height), Rect::new(begin, 0.0, (body.width - begin).max(0.0), body.height)][group]
        }
    }

    /// The place of what a group shows, below the rows above it.
    pub(super) fn documents_text_place(&self, group: usize) -> Rect {
        let place = self.documents_group_place(group);
        // The rows that belong to the program and not to a file are at the top only.
        let is_lower = group == 1 && self.editor.is_split_stacked();
        let top = if is_lower { self.outline_crumbs_height() } else { self.outline_text_top() };
        Rect::new(place.x, place.y + top, place.width, (place.height - top).max(0.0))
    }

    /// Whether something else is shown in place of the editor of a tab, a picture, a table or a merge.
    fn documents_is_covered(&self, tab: TabId) -> bool {
        self.previews_has_picture(tab) || self.table_is_of(tab) || self.vcs_merge_is_of(tab)
    }

    fn documents_layout(&mut self) {
        let Some(wb_id) = self.workbench_host else {
            return;
        };
        let has_docs = !self.editor.is_empty();
        // A contributed view owns the center.
        let overlay = self.extensions_overlay_active();
        // A picture, a rendered page, the layout designer, a table or a merge stand in place of the editor.
        let covered = self.previews_covers_editor()
            || self.designer_covers_editor()
            || self.table_covers_editor()
            || self.vcs_merge_visible();
        let state = &self.documents_state;
        let diff_mounted = state.mounted_diff.is_some();
        let second_diff_shown = state.mounted_second_diff.is_some() && !overlay;
        let second_shown = (state.mounted_secondary.is_some_and(|tab| !self.documents_is_covered(tab)) || state.mounted_twin)
            && !overlay;
        let split = self.editor.is_split() && !overlay;
        let front = self.editor.group_in_use();
        let stacked = self.editor.is_split_stacked();
        let room = self.documents_split_room();
        let first = self.documents_first_pane();
        let places = [front, 1 - front].map(|group| self.documents_text_place(group));
        let top = self.outline_text_top();
        // Between two editors beside each other the line begins at their breadcrumbs.
        let line = self.documents_line();
        let line_room = if stacked {
            Rect::new(0.0, top, room.width, room.height)
        } else {
            Rect::new(0.0, 0.0, room.width, self.documents_body_rect().height)
        };
        let wanted = AppliedLayout {
            split,
            stacked,
            width: room.width.round() as i32,
            height: room.height.round() as i32,
            top: top.round() as i32,
            first: first as i32,
            head: self.documents_lower_head().round() as i32,
            active_left: front == 0,
        };

        let slot = self.editor_slot;
        let state = &self.documents_state;
        let (diff, second_diff, secondary, line_slot) =
            (state.diff_slot, state.second_diff_slot, state.secondary_slot, state.line);
        let changed = state.applied != Some(wanted);
        let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id) else {
            return;
        };
        let second_row = if !split {
            SecondRow::None
        } else if stacked {
            SecondRow::Below(top + first + Splitter::GAP)
        } else {
            SecondRow::Beside(first + Splitter::GAP)
        };
        wb.place_tab_rows(second_row, front);
        let center = wb.ensure_center_ui();

        show(center, diff, diff_mounted && !overlay);
        show(center, second_diff, second_diff_shown);
        show(center, slot, has_docs && !diff_mounted && !overlay && !covered);
        show(center, secondary, second_shown);
        show(center, line_slot, split);

        if !changed {
            return;
        }
        self.documents_state.applied = Some(wanted);
        if split {
            for id in [slot, diff].into_iter().flatten() {
                center.set_style(id, pane(places[0]));
            }
            for id in [secondary, second_diff].into_iter().flatten() {
                center.set_style(id, pane(places[1]));
            }
            if let Some(id) = line_slot {
                center.set_style(id, pane(line_room));
                if let Some(shown) = center.get_mut::<Splitter>(id) {
                    (shown.axis, shown.ratio) = (line.axis, line.ratio);
                    (shown.min_first, shown.min_second, shown.snap) = (line.min_first, line.min_second, line.snap);
                }
                self.documents_state.line_ratio = line.ratio;
            }
        } else {
            for id in [slot, diff].into_iter().flatten() {
                let mut style = fill_both();
                style.margin.top = top;
                center.set_style(id, style);
            }
        }
    }

    /// The center widget of the second split pane, once it has been made.
    pub(super) fn documents_secondary_slot(&self) -> Option<WidgetId> {
        self.documents_state.secondary_slot
    }

    /// The center widget of the diff viewer, once it has been made.
    pub(super) fn documents_diff_slot(&self) -> Option<WidgetId> {
        self.documents_state.diff_slot
    }

    #[cfg(test)]
    pub(super) fn documents_second_diff_slot(&self) -> Option<WidgetId> {
        self.documents_state.second_diff_slot
    }

    /// The center widget that shows what the group without the keyboard has, a text or a comparison.
    fn documents_slot_beside(&self) -> Option<WidgetId> {
        let state = &self.documents_state;
        if state.mounted_second_diff.is_some() { state.second_diff_slot } else { state.secondary_slot }
    }

    /// Whether nothing may open a row above or between the lines now. The pointer would suddenly be over another line,
    /// or a menu that belongs to a word would stand beside another one.
    pub(super) fn documents_text_stays(&self) -> bool {
        self.documents_code_is_held() || self.shell_tab_menu_open()
    }

    /// Whether the mouse button is held on the code, to choose text or to carry it somewhere.
    pub(super) fn documents_code_is_held(&self) -> bool {
        if self.mode_covers_workbench() {
            return false;
        }
        let state = &self.documents_state;
        let slots = [self.editor_slot, state.secondary_slot, state.diff_slot, state.second_diff_slot];
        self.read_center_ui(|ui| ui.captured().is_some_and(|held| slots.contains(&Some(held)) && ui.is_visible(held)))
            .unwrap_or(false)
    }

    /// The center widget that should hold the keyboard for the active tab, when it is not the
    /// primary editor slot (the diff viewer).
    pub(super) fn documents_focus_target(&self) -> Option<WidgetId> {
        if self.documents_state.mounted_diff.is_some() {
            self.documents_state.diff_slot
        } else {
            None
        }
    }

    // ------------------------------------------------------------------
    // Per-frame work
    // ------------------------------------------------------------------

    /// Per-frame: keeps mounts and layout current, applies divider drags, lets the keyboard follow
    /// the clicked split pane, forwards diff toolbar requests, tracks Back/Forward places and
    /// handles the document shortcuts.
    pub(super) fn documents_tick(&mut self, input: &InputState) {
        self.documents_mount();
        self.documents_poll_side_buttons(input);
        self.documents_apply_line();
        self.documents_follow_split_focus();
        self.documents_follow_twin();
        self.documents_poll_diff_actions();
        self.compare_show_tools();
        self.whole_file_tick();
        let caret = self.documents_live_caret();
        self.editor.note_place(caret);
    }

    /// Whether the keyboard and pointer belong to something other than the documents: a list to
    /// choose from, whether it was open when the frame began (`self.palette`, which a key
    /// that closed it this frame has already been spent on) or was opened since by the queue,
    /// or a view that owns the center.
    pub(super) fn documents_input_is_taken(&self) -> bool {
        self.palette.is_some()
            || self.nav_picker_open()
            || self.extensions_overlay_active()
    }

    fn documents_poll_side_buttons(&mut self, input: &InputState) {
        if self.documents_input_is_taken() {
            return;
        }
        if input.button(MouseButton::Button4).pressed {
            self.documents_run_command("places.back");
        } else if input.button(MouseButton::Button5).pressed {
            self.documents_run_command("places.forward");
        }
    }

    /// What the line between two panes was dragged to is the share of the first one from now on.
    fn documents_apply_line(&mut self) {
        if !self.editor.is_split() {
            return;
        }
        let was = self.documents_state.line_ratio;
        let ratio = self.workbench_host.zip(self.documents_state.line).and_then(|(host, line)| {
            let host = self.ui.get::<DockWorkbenchHost>(host)?;
            host.read_center_ui(|center| center.get::<Splitter>(line).map(|line| line.ratio)).flatten()
        });
        let Some(ratio) = ratio.filter(|ratio| *ratio != was) else {
            return;
        };
        self.editor.set_split_ratio(ratio);
        // A share that is too small or too large was cut, and the line goes back to where that is.
        self.documents_state.applied = None;
        self.documents_state.line_ratio = ratio;
        self.tabs_dirty = true;
        self.layout_dirty = true;
    }

    /// The side with the keyboard is the file Hex is about: once the pointer is released, a click
    /// into the other pane makes that tab the active one (panes keep their sides).
    pub(super) fn documents_follow_split_focus(&mut self) {
        if !self.editor.is_split() {
            return;
        }
        // A picture, a table or a merge has a widget of its own.
        let beside = self.documents_tab_beside();
        let cover = beside.and_then(|tab| {
            self.previews_picture_widget(tab).or_else(|| self.table_widget(tab)).or_else(|| self.vcs_merge_widget(tab))
        });
        let slots = [self.documents_slot_beside(), cover];
        let Some(wb_id) = self.workbench_host else {
            return;
        };
        let wants_focus = self
            .ui
            .get_mut::<DockWorkbenchHost>(wb_id)
            .map(|wb| {
                let center = wb.ensure_center_ui();
                center.focused().is_some() && slots.contains(&center.focused()) && center.captured().is_none()
            })
            .unwrap_or(false);
        if wants_focus {
            self.documents_go_to_other_pane();
        }
    }

    pub(super) fn documents_go_to_other_pane(&mut self) {
        let group = 1 - self.editor.group_in_use();
        if let Some(tab) = self.editor.shown_in_group(group) {
            self.documents_show_in(group, tab);
        }
    }

    /// Brings a tab to the front in one of the groups, which has the keyboard then.
    pub(super) fn documents_show_in(&mut self, group: usize, tab: TabId) {
        let is_there = self.editor.shown_in_group(group) == Some(tab);
        if is_there && group != self.editor.group_in_use() && self.editor.is_twin() {
            self.documents_turn_twin();
            self.tabs_dirty = true;
        } else if let Some((index, _)) = self.editor.tab_by_id(tab) {
            self.editor.aim_at_group(group);
            self.select_tab(index);
        }
    }

    /// What was done with the tabs of a group.
    pub(super) fn documents_route_tab_action(&mut self, group: usize, action: &Action) {
        let row = &self.documents_state.rows[group];
        let at = |place: &str| row.get(place.parse::<usize>().ok()?).copied();
        let raw = match action {
            Action::Selected(place) => {
                if let Some(tab) = row.get(*place).copied() {
                    self.documents_show_in(group, tab);
                }
                return;
            }
            Action::Custom(raw) => raw.as_str(),
            _ => return,
        };
        if let Some(tab) = raw.strip_prefix("close:").and_then(at) {
            self.documents_close_in(group, tab);
        } else if let Some(tab) = raw.strip_prefix("hex.tab_keep:").and_then(at) {
            self.keep_tab(Some(tab));
        } else if let Some((from, to)) = raw.strip_prefix("tab-moved:").and_then(|places| places.split_once("->")) {
            let place = |tab: Option<TabId>| self.editor.tab_by_id(tab?).map(|(place, _)| place);
            let (moved, goes) = (at(from), at(to));
            if let (Some(moved), Some(from), Some(to), Ok(row_to)) = (moved, place(moved), place(goes), to.parse()) {
                self.move_tab(from, to);
                // The row stays as the pointer left it until the button is up, and so does what is known of it.
                let row = &mut self.documents_state.rows[group];
                row.retain(|tab| *tab != moved);
                row.insert(row.len().min(row_to), moved);
            }
            self.tabs_dirty = true;
        } else if let Some(tab) = raw.strip_prefix("hex.tab_drag_start:").and_then(at) {
            self.documents_state.dragged = Some(tab);
        } else if let Some(point) = raw.strip_prefix("hex.tab_drag_move:").and_then(point_of) {
            let mark = self.documents_state.dragged.and_then(|tab| self.documents_drop_place(group, tab, point));
            self.documents_mark_drop(mark.map(|(_, mark)| mark));
        } else if let Some(point) = raw.strip_prefix("hex.tab_drag_drop:").and_then(point_of) {
            let dragged = self.documents_state.dragged.take();
            let place = dragged.and_then(|tab| Some((tab, self.documents_drop_place(group, tab, point)?.0)));
            self.documents_mark_drop(None);
            if let Some((tab, place)) = place {
                let before = self.documents_tab_at(point).filter(|(row, _)| place == TabPlace::Group(*row));
                self.documents_move_to_group(tab, place, before.map(|(_, tab)| tab));
            }
            self.tabs_dirty = true;
        } else if raw == "hex.tab_drag_cancel" {
            self.documents_state.dragged = None;
            self.documents_mark_drop(None);
            self.tabs_dirty = true;
        }
    }

    /// Closes a tab of a group. The file stays open when the other group has it too.
    pub(super) fn documents_close_in(&mut self, group: usize, tab: TabId) {
        if self.with_editor(|ed| ed.leave_group(tab, group)) {
            self.after_tab_change();
        } else if let Some((index, _)) = self.editor.tab_by_id(tab) {
            self.mount_active_editor();
            self.queue.push(AppAction::CloseTab(index));
        }
        // The row has taken it away by itself, also when the question about unsaved text is answered with no.
        self.tabs_dirty = true;
    }

    /// The tab at a point of the window, with the group whose row it is in.
    pub(super) fn documents_tab_at(&mut self, point: Vec2) -> Option<(usize, TabId)> {
        let font = self.ui.font.clone();
        let (group, place) = self.ui.get_mut::<DockWorkbenchHost>(self.workbench_host?)?.tab_at(&font, point)?;
        Some((group, *self.documents_state.rows[group].get(place)?))
    }

    fn documents_mark_drop(&mut self, mark: Option<Rect>) {
        if let Some(host) = self.workbench_host.and_then(|id| self.ui.get_mut::<DockWorkbenchHost>(id)) {
            host.mark_drop(mark);
        }
    }

    /// Where a tab goes that is let go at `point`, and what is marked for it. Without a second group each edge of the
    /// editor makes one.
    fn documents_drop_place(&self, from: usize, tab: TabId, point: Vec2) -> Option<(TabPlace, Rect)> {
        let host = self.ui.get::<DockWorkbenchHost>(self.workbench_host?)?;
        let body = host.center_rects().1;
        if self.editor.is_split() {
            let to = 1 - from;
            let row = host.tab_rows()[to];
            let place = self.documents_group_place(to);
            let place = Rect::new(body.x + place.x, body.y + place.y, place.width, place.height);
            let mark = [row, place].into_iter().find(|area| area.contains(point))?;
            return Some((TabPlace::Group(to), mark));
        }
        let can_stay = self.editor.tab_count() > 1 || self.editor.tab_by_id(tab).is_some_and(|(_, tab)| tab.can_split());
        if !body.contains(point) || !can_stay {
            return None;
        }
        let (x, y) = ((point.x - body.x) / body.width, (point.y - body.y) / body.height);
        let (group, stacked) = match (x, y) {
            (..EDGE, _) => (0, false),
            (x, _) if x > 1.0 - EDGE => (1, false),
            (_, ..EDGE) => (0, true),
            (_, y) if y > 1.0 - EDGE => (1, true),
            _ => return None,
        };
        let half = if stacked { vec2(body.width, body.height * 0.5) } else { vec2(body.width * 0.5, body.height) };
        let at = body.min() + half * if stacked { vec2(0.0, group as f32) } else { vec2(group as f32, 0.0) };
        Some((TabPlace::NewGroup { group, stacked }, Rect::new(at.x, at.y, half.x, half.y)))
    }

    /// Puts a tab into another group, before one of its tabs or behind all of them.
    fn documents_move_to_group(&mut self, tab: TabId, place: TabPlace, before: Option<TabId>) {
        self.keep_tab(Some(tab));
        let moved = self.with_editor(|ed| {
            let moved = ed.move_to_group(tab, place);
            if moved {
                ed.put_before(tab, before);
            }
            moved
        });
        if moved {
            self.after_tab_change();
        } else {
            self.mount_active_editor();
            self.set_status("There is nothing to put this tab beside.", false);
        }
    }

    /// The active tab goes into the first group, the left or upper one, or into the second.
    fn documents_move_active(&mut self, group: usize) {
        let Some(tab) = self.editor.active_tab().map(EditorTab::id) else { return };
        let place = if self.editor.is_split() {
            TabPlace::Group(group)
        } else {
            TabPlace::NewGroup { group, stacked: false }
        };
        if place != TabPlace::Group(self.editor.group_in_use()) {
            self.documents_move_to_group(tab, place, None);
        }
    }

    /// The keyboard goes to the first pane of a split, the left or upper one, or to the second.
    fn documents_focus_pane(&mut self, left: bool) {
        if !self.editor.is_split() {
            self.set_status("The editor isn't split.", false);
        } else if self.editor.active_pane_is_left() != left {
            self.documents_go_to_other_pane();
        }
        self.focus_editor_slot();
    }

    /// Closes every tab without unsaved changes that isn't pinned. Nothing has to be asked for them. The last one goes first, so that
    /// the places of the others stay right.
    pub(super) fn documents_close_saved(&mut self) {
        // Whether the tab in front has unsaved text is read from its editor, which has to be back in it.
        let tabs = self.with_editor(|editor| editor.tab_summaries());
        self.mount_active_editor();
        for tab in tabs.iter().rev().filter(|tab| !tab.dirty && !tab.pinned) {
            self.queue.push(AppAction::CloseTab(tab.index));
        }
    }

    /// Runs `work` on the editor of the active file and on its second view.
    fn documents_with_twins(&mut self, work: impl FnOnce(&mut CodeEditor, &mut CodeEditor)) {
        let (Some(real), Some(twin)) = (self.editor_slot, self.documents_state.secondary_slot)
        else {
            return;
        };
        let mut beside = (self.documents_state.stand_in.take())
            .unwrap_or_else(|| CodeEditor::new(String::new()));
        self.with_center_ui(|center| {
            let Some(slot) = center.get_mut::<CodeEditor>(twin) else {
                return;
            };
            std::mem::swap(slot, &mut beside);
            if let Some(code) = center.get_mut::<CodeEditor>(real) {
                work(code, &mut beside);
            }
            if let Some(slot) = center.get_mut::<CodeEditor>(twin) {
                std::mem::swap(slot, &mut beside);
            }
        });
        self.documents_state.stand_in = Some(beside);
    }

    /// The other pane of a file shown twice was clicked: the editor with the text goes there and
    /// takes the caret, scroll and folds of that pane over, so there is one history whichever pane is
    /// written in.
    fn documents_turn_twin(&mut self) {
        self.documents_follow_twin();
        self.documents_with_twins(|real, twin| real.swap_view(twin));
        self.editor.turn_twin();
        self.documents_layout();
        self.focus_editor_slot();
        self.layout_dirty = true;
    }

    /// What is written or marked in one pane of a file shown twice shows in the other.
    fn documents_follow_twin(&mut self) {
        if !self.documents_state.mounted_twin {
            return;
        }
        let (Some(real), Some(twin)) = (self.editor_slot, self.documents_state.secondary_slot)
        else {
            return;
        };
        let behind = self.with_center_ui(|center| {
            match (
                center.get::<CodeEditor>(twin),
                center.get::<CodeEditor>(real),
            ) {
                (Some(twin), Some(real)) => twin.is_behind(real),
                _ => false,
            }
        });
        if behind == Some(true) {
            self.documents_with_twins(|real, twin| twin.follow(real));
        }
    }

    /// Looks at the comparison in the group with the keyboard, or in the other one with `beside`, without waking the window.
    pub(super) fn documents_look_at_diff<R>(&self, beside: bool, look: impl FnOnce(&SideBySideDiff) -> R) -> Option<R> {
        let state = &self.documents_state;
        let (mounted, slot) = if beside {
            (state.mounted_second_diff, state.second_diff_slot)
        } else {
            (state.mounted_diff, state.diff_slot)
        };
        let slot = slot.filter(|_| mounted.is_some())?;
        self.read_center_ui(|ui| ui.get::<SideBySideDiff>(slot).map(look))?
    }

    fn documents_poll_diff_actions(&mut self) {
        if self.documents_look_at_diff(false, SideBySideDiff::wants_something) != Some(true) {
            return;
        }
        let actions = self.documents_with_shown_diff(SideBySideDiff::take_actions).unwrap_or_default();
        for action in actions {
            match action {
                DiffViewAction::Look(look) => {
                    {
                        let mut settings = self.settings.borrow_mut();
                        settings.diff_unified = look.unified;
                        settings.diff_ignore_whitespace = look.ignore_space;
                        settings.diff_hide_unchanged = look.hide_unchanged;
                    }
                    self.session_state.controller.mark_dirty();
                    self.preferences_refresh();
                }
                DiffViewAction::Stage { was, text, whole } => {
                    let Some((path, staged)) = self.documents_shown_diff_of_git(false) else { continue };
                    self.vcs.borrow_mut().stage_version(&path, staged, was, text, whole);
                }
            }
        }
    }

    /// The file whose comparison with one of Git's versions is in the group with the keyboard, or in the other one with `beside`, and
    /// whether that is the staged one with the last commit.
    pub(super) fn documents_shown_diff_of_git(&self, beside: bool) -> Option<(PathBuf, bool)> {
        self.documents_look_at_diff(beside, |diff| {
            let is_gits = matches!(diff.kind, DiffKind::Changes | DiffKind::Staged);
            is_gits.then(|| (diff.path().to_path_buf(), diff.kind == DiffKind::Staged))
        })?
    }

    /// A right click in the comparison that is in the window, and what its menu has to know.
    pub(super) fn documents_right_click_in_diff(&mut self, at: Vec2) -> Option<ComparisonMenu> {
        self.documents_state.mounted_diff?;
        let slot = self.documents_state.diff_slot?;
        let bounds = self.with_center_ui(|center| center.bounds(slot)).flatten()?;
        self.documents_with_shown_diff(|diff| {
            diff.right_click(bounds, at)?;
            let code = diff.focused_editor();
            Some(ComparisonMenu {
                actions: diff.change_actions().collect(),
                on_change: diff.change_at_caret().is_some(),
                has_selection: code.document().has_selection(),
                can_type: !code.read_only,
                look: diff.look(),
                has_file: diff.path().is_file(),
            })
        })?
    }

    /// Leaves the comparison for the file itself, at the same line.
    fn documents_open_compared_file(&mut self) {
        let place = self.documents_with_shown_diff(|diff| (diff.path().to_path_buf(), diff.line_in_file()));
        match place {
            Some((path, line)) if path.is_file() => {
                self.queue.push(AppAction::OpenFileAt { path, line, column: 0 });
            }
            Some(_) => self.set_status("The file isn't there any more.", true),
            None => self.set_status("The active tab is not a diff.", true),
        }
    }

    /// Caret of the mounted active editor, for [`crate::editor::Editor::note_place`].
    fn documents_live_caret(&mut self) -> Option<(TabId, TextPosition)> {
        let tab = self.mounted_tab?;
        if self.documents_state.mounted_diff.is_some() {
            return None;
        }
        let slot = self.editor_slot?;
        let caret = self
            .with_center_ui(|center| center.get::<CodeEditor>(slot).map(|e| e.caret_position()))
            .flatten()?;
        Some((tab, caret))
    }

    /// `(path, lines)` of the document a language server should hear about after an edit, `None`
    /// for tabs that have no such document (diff viewers, untitled buffers).
    pub(super) fn documents_edit_snapshot(&mut self) -> Option<(PathBuf, Vec<String>)> {
        self.with_editor(|ed| {
            let tab = ed.active_tab()?;
            if tab.is_diff() {
                return None;
            }
            let path = tab.path()?.to_path_buf();
            let lines = tab.document().lines().to_vec();
            Some((path, lines))
        })
    }

    /// Once a frame: tells the language server, the extensions and the line counts about text the
    /// editor changed by itself. The editor reports no action for it, so the document's version is
    /// what shows it. Costs two comparisons while nothing is typed.
    pub(super) fn documents_follow_typing(&mut self) {
        let mounted = [
            (self.editor_slot, self.mounted_tab),
            (
                self.documents_state.secondary_slot,
                self.documents_state.mounted_secondary,
            ),
        ];
        for (pane, (slot, tab)) in mounted.into_iter().enumerate() {
            let (Some(slot), Some(tab)) = (slot, tab) else {
                continue;
            };
            let there = self.with_center_ui(|center| {
                center.get::<CodeEditor>(slot).map(|code| (code.document().version(), code.caret_position()))
            });
            let Some((version, caret)) = there.flatten() else {
                continue;
            };
            let seen = self.documents_state.typed[pane].replace((tab, version));
            if seen.is_none_or(|(was, at)| was != tab || at == version) {
                continue;
            }
            // A text that is as it was saved was read from the disk again, or is back where it began.
            if self.documents_follow_unsaved(slot, tab) {
                self.editor.note_edit(tab, caret);
            }
            let Some(path) = self
                .editor
                .tab_by_id(tab)
                .filter(|(_, tab)| !tab.is_diff())
                .and_then(|(_, tab)| tab.path().map(std::path::Path::to_path_buf))
            else {
                continue;
            };
            let extensions = self.extensions.list().iter().any(|rec| rec.is_active());
            if self.tools_follows_edits(&path) {
                self.tools_follow_document(&path, slot);
            }
            if extensions {
                self.notify_extension_change(&path);
            }
        }
        for path in self.tools.lsp.take_behind() {
            self.documents_tell_all(&path, mounted);
        }
    }

    /// Gives the language server the whole text of `path` again.
    fn documents_tell_all(&mut self, path: &std::path::Path, mounted: [(Option<WidgetId>, Option<TabId>); 2]) {
        let Some(tab) = (self.editor.tabs().iter()).find(|tab| !tab.is_diff() && tab.path() == Some(path)) else {
            return;
        };
        let id = tab.id();
        let slot = mounted.into_iter().find_map(|(slot, shown)| slot.filter(|_| shown == Some(id)));
        if let Some(slot) = slot {
            self.tools_follow_document(path, slot);
        } else {
            let lines = tab.document().lines().to_vec();
            self.tools_on_document_edited(path, lines);
        }
    }

    /// Whether `tab` has changes that its file doesn't have. A tab that is shown has its text in a
    /// pane of the window, and asking the tab alone would find nothing there.
    pub(super) fn documents_is_unsaved(&self, tab: &EditorTab) -> bool {
        let (id, state) = (Some(tab.id()), &self.documents_state);
        let slot_if = |shown: Option<TabId>, slot| if shown == id { slot } else { None };
        if self.vcs_merge_is_of(tab.id()) {
            return self.vcs_merge_has_dot();
        }
        let there = if tab.is_diff() {
            slot_if(state.mounted_diff, state.diff_slot)
                .or_else(|| slot_if(state.mounted_second_diff, state.second_diff_slot))
                .and_then(|slot| {
                    self.read_center_ui(|ui| ui.get::<SideBySideDiff>(slot).map(SideBySideDiff::is_right_dirty))
                })
        } else if tab.is_placeholder() {
            None
        } else {
            self.documents_slot_of(tab.id()).and_then(|slot| {
                self.read_center_ui(|ui| ui.get::<CodeEditor>(slot).map(|code| tab.is_dirty_in(code)))
            })
        };
        there.flatten().unwrap_or_else(|| tab.is_dirty())
    }

    /// Tells the language servers and the extensions about each tab that came in another way than most, by going back,
    /// by opening a closed tab again or by a rename that changed its file.
    pub(super) fn documents_tell_of_new_tabs(&mut self) {
        if self.restored_tools_pending {
            return;
        }
        let open = self.open_tabs();
        self.documents_state.told.retain(|id| open.contains(id));
        let told = &self.documents_state.told;
        let untold = |tab: &&EditorTab| !tab.is_diff() && !tab.is_placeholder() && !told.contains(&tab.id());
        let new = self.editor.tabs().iter().filter(untold);
        let new: Vec<_> = new.filter_map(|tab| tab.path().map(std::path::Path::to_path_buf)).collect();
        if new.is_empty() {
            return;
        }
        for path in &new {
            self.tools_on_document_opened(path);
            self.notify_extension_open(path);
        }
        self.mount_active_editor();
    }

    /// The first letter of a change puts the unsaved mark on the tab, and undoing it takes it away. `true` when the
    /// tab has unsaved changes.
    fn documents_follow_unsaved(&mut self, slot: WidgetId, id: TabId) -> bool {
        let Some(wb) = self
            .workbench_host
            .and_then(|host| self.ui.get_mut::<DockWorkbenchHost>(host))
        else {
            return false;
        };
        let Some(code) = wb
            .center_ui_mut()
            .and_then(|center| center.get::<CodeEditor>(slot))
        else {
            return false;
        };
        let unsaved = self
            .editor
            .tab_by_id(id)
            .is_some_and(|(_, tab)| !tab.is_diff() && tab.is_dirty_in(code));
        if unsaved != self.documents_state.shown_unsaved.contains(&id) {
            self.tabs_dirty = true;
        }
        unsaved
    }

    // ------------------------------------------------------------------
    // External changes
    // ------------------------------------------------------------------

    /// Reloads clean tabs whose file changed on disk, asks before replacing unsaved work, and
    /// reports deleted files (`DawnScene.DiskChanges`).
    pub(super) fn documents_handle_external(&mut self, changed: Vec<(TabId, ExternalChangeKind)>) {
        for (id, kind) in changed {
            let Some((index, name, dirty, path)) = self.editor.tab_by_id(id).map(|(i, t)| {
                (
                    i,
                    t.name().to_owned(),
                    t.is_dirty(),
                    t.path().map(std::path::Path::to_path_buf),
                )
            }) else {
                continue;
            };
            match kind {
                ExternalChangeKind::Modified => {
                    if dirty {
                        if !self.documents_join(id) {
                            self.documents_ask_changed(Changed::Tab(id));
                        }
                        continue;
                    }
                    match self.with_editor(|ed| ed.accept_external_change(index)) {
                        Ok(()) => {
                            let mut own = false;
                            if let Some(path) = path {
                                own = self.editor.tab(index).is_some_and(|tab| {
                                    self.engine_has_written(&path, &tab.document().text().to_string())
                                });
                                let now = self.now_ms();
                                let text = self.editor.tab(index).map(|tab| tab.document().text()).unwrap_or_default();
                                self.tools.on_document_edited(&path, text.split('\n').map(ToOwned::to_owned).collect(), now);
                                self.engine_follow_script(&path, &text);
                            }
                            if !own {
                                self.set_status(format!("Reloaded {name} (changed on disk)"), false);
                            }
                        }
                        Err(err) => {
                            self.set_status(format!("Could not reload {name}: {err}"), true);
                        }
                    }
                }
                ExternalChangeKind::Deleted => {
                    self.set_status(
                        format!("{name} was deleted on disk. Save to bring it back."),
                        true,
                    );
                }
            }
        }
        self.mount_active_editor();
        self.tabs_dirty = true;
    }

    // ------------------------------------------------------------------
    // Commands
    // ------------------------------------------------------------------

    /// Commands for the palette (ids routed by [`Self::documents_run_command`]).
    pub(super) fn documents_commands() -> Vec<CommandDescriptor> {
        fn command(
            id: &'static str,
            label: &'static str,
            category: &'static str,
            shortcut: &'static str,
        ) -> CommandDescriptor {
            CommandDescriptor {
                id,
                label,
                category,
                shortcut,
                action: AppAction::RunCommand(id.to_owned()),
            }
        }
        vec![
            command("editor.split", "View: Split Editor", "View", "Ctrl+\\"),
            command("editor.split_down", "View: Split Editor Down", "View", "Ctrl+K Ctrl+\\"),
            command("view.focus_left_editor", "View: Focus Left Editor", "View", "Ctrl+K Ctrl+Left"),
            command("view.focus_right_editor", "View: Focus Right Editor", "View", "Ctrl+K Ctrl+Right"),
            command("view.focus_upper_editor", "View: Focus Upper Editor", "View", "Ctrl+K Ctrl+Up"),
            command("view.focus_lower_editor", "View: Focus Lower Editor", "View", "Ctrl+K Ctrl+Down"),
            command("editor.move_to_next_group", "View: Move Editor into Next Group", "View", "Ctrl+K Shift+Right"),
            command("editor.move_to_previous_group", "View: Move Editor into Previous Group", "View", "Ctrl+K Shift+Left"),
            command("places.back", "Go: Back", "Go", crate::settings::GO_BACK),
            command(
                "places.forward",
                "Go: Forward",
                "Go",
                crate::settings::GO_FORWARD,
            ),
            command("places.last_edit", "Go: Last Edit Location", "Go", "Ctrl+K Ctrl+Q"),
            command("diff.compare_saved", "File: Compare with Saved", "File", "Ctrl+K D"),
            command("diff.compare_clipboard", "File: Compare with Clipboard", "File", "Ctrl+K C"),
            command("diff.compare_with", "File: Compare Active File With...", "File", ""),
            command(
                "file.save_without_formatting",
                "File: Save without Formatting",
                "File",
                "Ctrl+K Ctrl+Shift+S",
            ),
            command(
                "diff.toggle_mode",
                "Git: Toggle Diff View Mode",
                "Source Control",
                "",
            ),
            command("diff.toggle_whitespace", "Git: Toggle Ignore Whitespace in Diffs", "Source Control", ""),
            command("diff.toggle_unchanged", "Git: Toggle Collapse Unchanged Lines in Diffs", "Source Control", ""),
            command("diff.open_file", "Git: Open File from Diff", "Source Control", ""),
            command("diff.next_change", "Go: Next Change", "Go", "Alt+F5"),
            command(
                "diff.prev_change",
                "Go: Previous Change",
                "Go",
                "Shift+Alt+F5",
            ),
            command(
                "documents.pin",
                "File: Pin or Unpin Tab",
                "File",
                "Ctrl+K Shift+Enter",
            ),
            command("documents.keep_open", "View: Keep Editor", "View", "Ctrl+K Enter"),
            command(
                "documents.reopen_closed",
                "File: Reopen Closed Tab",
                "File",
                "Ctrl+Shift+T",
            ),
            command(
                "documents.close_others",
                "File: Close Other Tabs",
                "File",
                "",
            ),
            command("documents.close_right", "File: Close Tabs to the Right", "File", ""),
            command("documents.close_saved", "File: Close Saved Tabs", "File", "Ctrl+K U"),
            command("documents.close_all", "File: Close All Tabs", "File", "Ctrl+K Ctrl+W"),
            command(
                "edit.duplicate_line",
                "Edit: Duplicate Line",
                "Edit",
                "Ctrl+Shift+D",
            ),
            command(
                "edit.delete_line",
                "Edit: Delete Line",
                "Edit",
                "Ctrl+Shift+K",
            ),
            command(
                "edit.join_lines",
                "Edit: Join Lines",
                "Edit",
                "Ctrl+Shift+J",
            ),
            command("edit.move_line_up", "Edit: Move Line Up", "Edit", "Alt+Up"),
            command(
                "edit.move_line_down",
                "Edit: Move Line Down",
                "Edit",
                "Alt+Down",
            ),
            command(
                "edit.copy_line_up",
                "Edit: Copy Line Up",
                "Edit",
                "Shift+Alt+Up",
            ),
            command(
                "edit.copy_line_down",
                "Edit: Copy Line Down",
                "Edit",
                "Shift+Alt+Down",
            ),
            command(
                "edit.open_line_below",
                "Edit: Insert Line Below",
                "Edit",
                "Ctrl+Enter",
            ),
            command(
                "edit.open_line_above",
                "Edit: Insert Line Above",
                "Edit",
                "Ctrl+Shift+Enter",
            ),
            command(
                "edit.toggle_comment",
                "Edit: Toggle Line Comment",
                "Edit",
                "Ctrl+/",
            ),
            command(
                "edit.toggle_block_comment",
                "Edit: Toggle Block Comment",
                "Edit",
                "Shift+Alt+A",
            ),
            command(
                "edit.comment_selection",
                "Edit: Add Line Comment",
                "Edit",
                "Ctrl+K Ctrl+C",
            ),
            command(
                "edit.uncomment_selection",
                "Edit: Remove Line Comment",
                "Edit",
                "Ctrl+K Ctrl+U",
            ),
            command("edit.previous_subword", "Edit: Move to Previous Subword", "Edit", "Ctrl+Alt+Left"),
            command("edit.next_subword", "Edit: Move to Next Subword", "Edit", "Ctrl+Alt+Right"),
            command("edit.select_previous_subword", "Edit: Select to Previous Subword", "Edit", ""),
            command("edit.select_next_subword", "Edit: Select to Next Subword", "Edit", ""),
            command("edit.delete_previous_subword", "Edit: Delete Previous Subword", "Edit", ""),
            command("edit.delete_next_subword", "Edit: Delete Next Subword", "Edit", ""),
            command("edit.indent", "Edit: Indent Lines", "Edit", ""),
            command("edit.outdent", "Edit: Outdent Lines", "Edit", ""),
            command("edit.select_all", "Edit: Select All", "Edit", "Ctrl+A"),
            command("edit.select_word", "Edit: Select Word", "Edit", ""),
            command(
                "edit.expand_selection",
                "Edit: Select Line",
                "Edit",
                "Ctrl+L",
            ),
            command(
                "edit.add_next_occurrence",
                "Edit: Add Next Occurrence",
                "Edit",
                "Ctrl+D",
            ),
            command(
                "edit.select_all_occurrences",
                "Edit: Select All Occurrences",
                "Edit",
                "Ctrl+Shift+L",
            ),
            command(
                "edit.add_caret_above",
                "Edit: Add Cursor Above",
                "Edit",
                "Ctrl+Alt+Up",
            ),
            command(
                "edit.add_caret_below",
                "Edit: Add Cursor Below",
                "Edit",
                "Ctrl+Alt+Down",
            ),
            command(
                "edit.collapse_carets",
                "Edit: Remove Secondary Cursors",
                "Edit",
                "Esc",
            ),
            command("edit.skip_occurrence", "Edit: Skip Occurrence", "Edit", "Ctrl+K Ctrl+N"),
            command("edit.undo_caret", "Edit: Undo Cursor Move", "Edit", "Ctrl+U"),
            command("edit.redo_caret", "Edit: Redo Cursor Move", "Edit", ""),
            command("edit.shrink_selection", "Edit: Shrink Selection", "Edit", SHRINK),
            command("edit.grow_selection", "Edit: Expand Selection", "Edit", GROW),
            command("edit.select_to_bracket", "Edit: Select to Bracket", "Edit", ""),
            // The text answers their keys itself, as every other box does.
            command("edit.cut", "Edit: Cut", "Edit", ""),
            command("edit.copy", "Edit: Copy", "Edit", ""),
            command("edit.paste", "Edit: Paste", "Edit", ""),
            command("edit.copy_with_colors", "Edit: Copy with Syntax Highlighting", "Edit", ""),
            command("edit.remove_brackets", "Edit: Remove Brackets", "Edit", "Ctrl+Alt+Backspace"),
            command("edit.sort_lines", "Edit: Sort Lines Ascending", "Edit", ""),
            command("edit.sort_lines_backward", "Edit: Sort Lines Descending", "Edit", ""),
            command("edit.remove_double_lines", "Edit: Delete Duplicate Lines", "Edit", ""),
            command("edit.reverse_lines", "Edit: Reverse Lines", "Edit", ""),
            command("edit.trim_line_ends", "Edit: Trim Trailing Whitespace", "Edit", "Ctrl+K Ctrl+X"),
            command("edit.replace_unusual", "Edit: Replace Ambiguous and Invisible Characters", "Edit", ""),
            command("edit.indent_with_spaces", "Edit: Convert Indentation to Spaces", "Edit", ""),
            command("edit.indent_with_tabs", "Edit: Convert Indentation to Tabs", "Edit", ""),
            command("edit.upper_case", "Edit: Transform to Uppercase", "Edit", ""),
            command("edit.lower_case", "Edit: Transform to Lowercase", "Edit", ""),
            command("edit.title_case", "Edit: Transform to Title Case", "Edit", ""),
            command("edit.snake_case", "Edit: Transform to Snake Case", "Edit", ""),
            command("edit.camel_case", "Edit: Transform to Camel Case", "Edit", ""),
            command("edit.pascal_case", "Edit: Transform to Pascal Case", "Edit", ""),
            command("edit.kebab_case", "Edit: Transform to Kebab Case", "Edit", ""),
            command("edit.transpose", "Edit: Transpose Characters", "Edit", ""),
            command(
                "edit.delete_word_backward",
                "Edit: Delete Word Left",
                "Edit",
                "",
            ),
            command(
                "edit.delete_word_forward",
                "Edit: Delete Word Right",
                "Edit",
                "",
            ),
            command("edit.fold", "Edit: Fold", "Edit", "Ctrl+Shift+["),
            command("edit.unfold", "Edit: Unfold", "Edit", "Ctrl+Shift+]"),
            command("edit.toggle_fold", "Edit: Toggle Fold", "Edit", "Ctrl+K Ctrl+L"),
            command("edit.fold_inside", "Edit: Fold Recursively", "Edit", "Ctrl+K Ctrl+["),
            command("edit.unfold_inside", "Edit: Unfold Recursively", "Edit", "Ctrl+K Ctrl+]"),
            command("edit.fold_all_except", "Edit: Fold All Except Here", "Edit", "Ctrl+K Ctrl+-"),
            command("edit.unfold_all_except", "Edit: Unfold All Except Here", "Edit", "Ctrl+K Ctrl+="),
            command("edit.go_to_parent_fold", "Go: Parent Fold", "Go", ""),
            command("edit.fold_level_1", "Edit: Fold Level 1", "Edit", "Ctrl+K Ctrl+1"),
            command("edit.fold_level_2", "Edit: Fold Level 2", "Edit", "Ctrl+K Ctrl+2"),
            command("edit.fold_level_3", "Edit: Fold Level 3", "Edit", "Ctrl+K Ctrl+3"),
            command("edit.fold_level_4", "Edit: Fold Level 4", "Edit", "Ctrl+K Ctrl+4"),
            command("edit.fold_level_5", "Edit: Fold Level 5", "Edit", "Ctrl+K Ctrl+5"),
            command("edit.fold_level_6", "Edit: Fold Level 6", "Edit", "Ctrl+K Ctrl+6"),
            command("edit.fold_level_7", "Edit: Fold Level 7", "Edit", "Ctrl+K Ctrl+7"),
            command("edit.fold_all", "Edit: Fold All", "Edit", "Ctrl+K Ctrl+0"),
            command("edit.fold_regions", "Edit: Fold All Regions", "Edit", "Ctrl+K Ctrl+8"),
            command("edit.unfold_regions", "Edit: Unfold All Regions", "Edit", "Ctrl+K Ctrl+9"),
            command("edit.fold_comments", "Edit: Fold All Block Comments", "Edit", "Ctrl+K Ctrl+/"),
            command("edit.fold_selection", "Edit: Fold Selection", "Edit", "Ctrl+K Ctrl+,"),
            command(
                "edit.unfold_all",
                "Edit: Unfold All",
                "Edit",
                "Ctrl+K Ctrl+J",
            ),
            command(
                "edit.toggle_all_folds",
                "Edit: Fold or Unfold All",
                "Edit",
                "",
            ),
            command(
                "edit.go_to_bracket",
                "Go: Matching Bracket",
                "Go",
                "Ctrl+Shift+\\",
            ),
            // F7 is this in code that has no execution heatmap, see `tools_f7_command`.
            command("edit.next_symbol_highlight", "Go: Next Symbol Highlight", "Go", ""),
            command("edit.previous_symbol_highlight", "Go: Previous Symbol Highlight", "Go", "Shift+F7"),
        ]
    }

    /// Runs a document command by id. Returns `false` when `cmd` is not one of ours.
    pub(super) fn documents_run_command(&mut self, cmd: &str) -> bool {
        match cmd {
            "editor.split" => self.documents_toggle_split(false),
            "editor.split_down" => self.documents_toggle_split(true),
            "view.focus_left_editor" | "view.focus_upper_editor" => self.documents_focus_pane(true),
            "view.focus_right_editor" | "view.focus_lower_editor" => self.documents_focus_pane(false),
            "editor.move_to_next_group" => self.documents_move_active(1),
            "editor.move_to_previous_group" => self.documents_move_active(0),
            "places.back" => self.documents_navigate(Editor::navigate_back, "There is nowhere further back to go."),
            "places.forward" => self.documents_navigate(Editor::navigate_forward, "There is nowhere further on to go."),
            "places.last_edit" => self.documents_navigate(Editor::go_to_last_edit, "There is no other edit to go to."),
            "diff.compare_saved" => self.documents_compare_with_saved(),
            "diff.compare_clipboard" => self.shell_compare_clipboard(),
            "diff.compare_with" => self.compare_active_with(),
            "file.save_without_formatting" => self.save_without_formatting(),
            "diff.toggle_mode" => {
                let mode = self.with_editor(|ed| ed.toggle_active_diff_mode());
                self.mount_active_editor();
                if mode.is_none() {
                    self.set_status("The active tab is not a diff.", true);
                }
            }
            "diff.toggle_whitespace" => {
                self.dawn_switch("Ignoring whitespace in diffs", |settings| &mut settings.diff_ignore_whitespace);
            }
            "diff.toggle_unchanged" => {
                self.dawn_switch("Collapsing unchanged lines in diffs", |settings| &mut settings.diff_hide_unchanged);
            }
            "diff.open_file" => self.documents_open_compared_file(),
            "diff.next_change" | "diff.prev_change" => {
                let next = cmd == "diff.next_change";
                let step = self.with_editor(|ed| ed.step_diff_change(next));
                self.mount_active_editor();
                match step {
                    Some(ChangeStep::Moved(_)) => {}
                    // The C# words (`diff.last_change`, `diff.first_change`).
                    Some(ChangeStep::AtEnd) => self.set_status(
                        if next {
                            "that's the last change"
                        } else {
                            "that's the first change"
                        },
                        false,
                    ),
                    None => self.set_status("The active tab is not a diff.", true),
                }
            }
            "documents.pin" => self.documents_toggle_pin(),
            "documents.keep_open" => self.keep_tab(self.editor.active_tab().map(crate::editor::EditorTab::id)),
            "documents.reopen_closed" => self.documents_reopen_closed(),
            "documents.close_others" => self.documents_close_many(Editor::request_close_others),
            "documents.close_right" => self.documents_close_many(Editor::request_close_right),
            "documents.close_saved" => self.documents_close_saved(),
            "documents.close_all" => self.documents_close_many(Editor::request_close_all),
            other => {
                let Some(name) = other.strip_prefix("edit.") else {
                    return false;
                };
                if !self.documents_edit_command(name) {
                    return false;
                }
            }
        }
        true
    }

    fn documents_toggle_split(&mut self, stacked: bool) {
        let was_split = self.editor.is_split();
        let split = self.with_editor(|ed| ed.toggle_split(stacked));
        self.mount_active_editor();
        self.tabs_dirty = true;
        self.layout_dirty = true;
        if split {
            self.set_status(
                match (was_split, stacked) {
                    (false, false) => "The file is shown twice, side by side.",
                    (false, true) => "The file is shown twice, one above the other.",
                    (true, false) => "The editors are side by side.",
                    (true, true) => "The editors are above each other.",
                },
                false,
            );
            self.focus_editor_slot();
        } else if was_split {
            self.set_status("Editor joined back into one file.", false);
        } else if self.editor.active_tab().is_some_and(|t| !t.can_split()) {
            self.set_status("Only code files can be shown twice.", true);
        } else {
            self.set_status("Open a code file to split the editor.", true);
        }
    }

    /// Opens the tab at `index` beside the active one (the tab menu's "Open to the Side").
    pub(super) fn documents_open_to_side(&mut self, index: usize) {
        let Some(id) = self.editor.tab(index).map(|t| t.id()) else {
            return;
        };
        let opened = self.with_editor(|ed| ed.open_to_side(id));
        self.mount_active_editor();
        self.layout_dirty = true;
        if opened {
            self.tabs_dirty = true;
            if self.editor.is_twin() {
                self.focus_editor_slot();
            }
        } else {
            self.set_status("That tab cannot be opened to the side.", true);
        }
    }

    /// Goes to a place that the editor remembers, or says that there is none.
    fn documents_navigate(&mut self, go: fn(&mut Editor) -> Result<bool, EditorError>, nowhere: &str) {
        let known = self.open_tabs();
        match self.with_editor(go) {
            Ok(true) => {
                // A closed file opens again, as one to look at.
                self.look_at_new_tab(&known);
                self.after_tab_change();
            }
            Ok(false) => self.set_status(nowhere, false),
            Err(err) => self.set_status(format!("Cannot go there: {err}"), true),
        }
    }

    fn documents_compare_with_saved(&mut self) {
        match self.with_editor(|ed| ed.compare_active_with_saved()) {
            Ok(Some(_)) => {
                self.sync_editor_visibility();
                self.mount_active_editor();
                self.focus_editor_slot();
                self.tabs_dirty = true;
                self.layout_dirty = true;
            }
            Ok(None) => self.mount_active_editor(),
            Err(err) => {
                self.mount_active_editor();
                self.set_status(format!("Cannot compare with the saved file: {err}"), true);
            }
        }
    }

    fn documents_toggle_pin(&mut self) {
        let pinned = self.with_editor(|ed| {
            let index = ed.active_index()?;
            let now = ed.tab(index)?.is_pinned();
            ed.pin_tab(index, !now).then_some(!now)
        });
        self.mount_active_editor();
        self.tabs_dirty = true;
        match pinned {
            Some(true) => self.set_status("Pinned tab.", false),
            Some(false) => self.set_status("Unpinned tab.", false),
            None => {}
        }
    }

    fn documents_reopen_closed(&mut self) {
        match self.with_editor(|ed| ed.reopen_closed()) {
            Ok(Some(id)) => {
                // A picture comes back as a placeholder tab; the previews give it its viewer again
                // (they open the picture as a tab of their own, so the bare placeholder goes).
                let placeholder = self
                    .editor
                    .tab_by_id(id)
                    .filter(|(_, tab)| tab.is_placeholder())
                    .and_then(|(index, tab)| tab.path().map(|p| (index, p.to_path_buf())));
                if let Some((index, path)) = placeholder {
                    self.with_editor(|ed| ed.close_tab_force(index));
                    if !self.previews_open_picture(&path) {
                        // Not a picture the previews show: nothing to put on the placeholder.
                        self.set_status(format!("Cannot reopen '{}' here.", path.display()), true);
                    }
                }
                self.vcs
                    .borrow_mut()
                    .set_open_file(self.editor.active_path().map(std::path::Path::to_path_buf));
                self.sync_editor_visibility();
                self.mount_active_editor();
                self.focus_editor_slot();
                self.tabs_dirty = true;
                self.layout_dirty = true;
            }
            Ok(None) => {
                self.mount_active_editor();
                self.set_status("No closed tab to reopen.", false);
            }
            Err(err) => {
                self.mount_active_editor();
                self.set_status(format!("Cannot reopen the closed tab: {err}"), true);
            }
        }
    }

    /// Closes many tabs, keeping pinned ones, asking before any unsaved work is dropped.
    fn documents_close_many(&mut self, which: fn(&mut Editor, bool) -> Option<PendingClosePrompt>) {
        let before = self.editor.open_paths();
        let prompt = self.with_editor(|ed| which(ed, true));
        if let Some(prompt) = prompt {
            self.resolve_dirty_prompt(prompt);
        }
        let after = self.editor.open_paths();
        for path in before.iter().filter(|p| !after.contains(p)) {
            self.tools.on_document_closed(path);
        }
        self.vcs
            .borrow_mut()
            .set_open_file(self.editor.active_path().map(std::path::Path::to_path_buf));
        self.sync_editor_visibility();
        self.mount_active_editor();
        if !self.editor.is_empty() {
            self.focus_editor_slot();
        }
        self.tabs_dirty = true;
        self.layout_dirty = true;
    }

    /// The editor user commands (`edit.*` ids); `false` for a name that is not one.
    fn documents_edit_command(&mut self, name: &str) -> bool {
        if name == "copy_with_colors" {
            self.shell_copy_with_colors();
            return true;
        }
        let tab_size = self.settings.borrow().tab_size.max(1) as usize;
        let known = self.with_editor(|ed| {
            let caret = |ed: &mut Editor| Some(ed.active_widget_mut()?.document().caret());
            let before = caret(ed);
            match name {
                "duplicate_line" => ed.duplicate_line(),
                "delete_line" => ed.delete_lines(),
                "join_lines" => ed.join_lines(),
                "move_line_up" => ed.move_lines_up(),
                "move_line_down" => ed.move_lines_down(),
                "copy_line_up" => ed.copy_line_up(),
                "copy_line_down" => ed.copy_line_down(),
                "open_line_below" => ed.open_line_below(),
                "open_line_above" => ed.open_line_above(),
                "toggle_comment" => ed.toggle_comment(),
                "toggle_block_comment" => ed.toggle_block_comment(),
                "comment_selection" => ed.comment_selection(),
                "uncomment_selection" => ed.uncomment_selection(),
                "carets_at_line_ends" => ed.carets_at_line_ends(),
                "indent" => ed.indent_lines(),
                "outdent" => ed.outdent_lines(),
                "select_all" => ed.select_all(),
                "select_word" => ed.select_word_at_caret(),
                "expand_selection" => ed.expand_line_selection(),
                "add_next_occurrence" => {
                    ed.add_next_occurrence();
                }
                "select_all_occurrences" => {
                    ed.select_all_occurrences();
                }
                "add_caret_above" => ed.add_caret_above(),
                "add_caret_below" => ed.add_caret_below(),
                "collapse_carets" => ed.collapse_carets(),
                "transpose" => ed.transpose_chars(),
                "skip_occurrence" | "undo_caret" | "redo_caret" | "grow_selection" | "shrink_selection"
                | "select_to_bracket" | "remove_brackets" | "replace_unusual" => {
                    if let Some(widget) = ed.active_widget_mut() {
                        let _ = match name {
                            "skip_occurrence" => widget.document_mut().skip_occurrence(),
                            "undo_caret" | "redo_caret" => widget.undo_caret_move(name == "redo_caret"),
                            "grow_selection" => widget.grow_selection(),
                            "shrink_selection" => widget.shrink_selection(),
                            "remove_brackets" => widget.remove_brackets(),
                            "replace_unusual" => widget.replace_unusual(None) > 0,
                            _ => widget.select_to_bracket(),
                        };
                    }
                }
                "delete_word_backward" => ed.delete_word_backward(),
                "delete_word_forward" => ed.delete_word_forward(),
                _ if name.ends_with("_subword") => {
                    let direction = if name.contains("previous") { -1 } else { 1 };
                    if let Some(widget) = ed.active_widget_mut() {
                        if !name.starts_with("delete_") {
                            widget.document_mut().move_word_part(direction, name.starts_with("select_"));
                        } else if !widget.read_only {
                            widget.document_mut().delete_word_part(direction);
                        }
                    }
                }
                "fold" => {
                    ed.fold_at_caret();
                }
                "unfold" => {
                    ed.unfold_at_caret();
                }
                "toggle_fold" | "fold_inside" | "unfold_inside" | "fold_regions" | "unfold_regions" | "fold_comments"
                | "fold_selection" | "fold_all_except" | "unfold_all_except" | "go_to_parent_fold" => {
                    if let Some(widget) = ed.active_widget_mut() {
                        match name {
                            "fold_inside" => widget.fold_at_caret_and_inside(),
                            "unfold_inside" => widget.unfold_at_caret_and_inside(),
                            "fold_all_except" => widget.fold_all_but_here(),
                            "unfold_all_except" => widget.unfold_all_but_here(),
                            "go_to_parent_fold" => {
                                let _ = widget.go_to_parent_fold();
                            }
                            "fold_regions" => widget.fold_kind(FoldKind::Region),
                            "unfold_regions" => widget.unfold_kind(FoldKind::Region),
                            "fold_comments" => widget.fold_kind(FoldKind::Comment),
                            "fold_selection" => {
                                let (start, end) = (widget.document().selection_start(), widget.document().selection_end());
                                let over = end.line > start.line && end.column == 0;
                                widget.fold_lines(&[(start.line, end.line - usize::from(over))]);
                            }
                            _ => {
                                let _ = widget.unfold_at_caret() || widget.fold_at_caret();
                            }
                        }
                    }
                }
                _ if name.starts_with("fold_level_") => {
                    let Some(level) = name["fold_level_".len()..].parse().ok() else {
                        return false;
                    };
                    if let Some(widget) = ed.active_widget_mut() {
                        widget.fold_level(level);
                    }
                }
                "unfold_all" => ed.unfold_all(),
                "fold_all" => ed.fold_all(),
                "toggle_all_folds" => ed.toggle_all_folds(),
                "go_to_bracket" => ed.go_to_bracket(),
                "next_symbol_highlight" => ed.go_to_symbol_highlight(true),
                "previous_symbol_highlight" => ed.go_to_symbol_highlight(false),
                _ if CHANGES_LINES.contains(&name) => {
                    if let Some(widget) = ed.active_widget_mut()
                        && !widget.read_only
                    {
                        change_lines(widget.document_mut(), name, tab_size);
                    }
                }
                _ => return false,
            }
            // The view follows the caret, but stays where it is when it only selected more of what is there.
            if !(name.starts_with("select_all") || name.ends_with("_selection"))
                && caret(ed) != before
                && let Some(widget) = ed.active_widget_mut()
            {
                widget.reveal_caret();
            }
            true
        });
        self.mount_active_editor();
        if known {
            self.tabs_dirty = true;
            self.focus_editor_slot();
        }
        known
    }

    /// Saves a tab whichever is on screen now, after the server was asked or from a room.
    pub(super) fn documents_save_tab(&mut self, tab: TabId) {
        let outcome = self.with_editor(|ed| {
            let index = ed.tab_by_id(tab).map(|(index, _)| index)?;
            Some(ed.save_tab_aside(index, true))
        });
        match outcome {
            Some(Ok(SaveOutcome::Saved(path))) => {
                self.after_path_saved(&path);
                self.tabs_dirty = true;
                self.set_status(format!("Saved {}", path.display()), false);
            }
            Some(Ok(SaveOutcome::Writing(path))) => self.set_status(saving_words(&path), false),
            Some(Ok(SaveOutcome::Unchanged(path))) => {
                self.set_status(format!("No changes in {}", path.display()), false);
            }
            Some(Ok(SaveOutcome::ReadOnly)) => self.set_status("Buffer is read-only", true),
            Some(Ok(SaveOutcome::NeedsPath)) => {}
            Some(Ok(SaveOutcome::ExternalConflict(_))) => self.documents_ask_changed(Changed::Tab(tab)),
            Some(Err(err)) => self.set_status(format!("Save failed: {err}"), true),
            None => {}
        }
        self.mount_active_editor();
    }

    // ------------------------------------------------------------------
    // In-compositor top-anchored confirmation sheet (`ShowSheet`)
    // ------------------------------------------------------------------

    /// Asks which text of a file counts that another program wrote while it has unsaved changes here. Until somebody
    /// answers nothing is written and nothing thrown away.
    pub(super) fn documents_ask_changed(&mut self, changed: Changed) {
        let asked = self.documents_state.sheet.as_ref().is_some_and(
            |sheet| matches!(&sheet.kind, SheetKind::ChangedOutside { changed: asked, .. } if *asked == changed),
        );
        if !asked && !self.documents_state.changed.contains(&changed) {
            self.documents_state.changed.push_back(changed);
        }
        self.documents_next_changed();
    }

    /// What the sheet asks, if one is open.
    #[cfg(test)]
    pub(super) fn documents_question(&self) -> Option<String> {
        let sheet = self.documents_state.sheet.as_ref()?;
        self.ui.get::<DirtyCloseSheetWidget>(sheet.widget).map(|sheet| sheet.body.clone())
    }

    /// Presses a button of the sheet.
    #[cfg(test)]
    pub(super) fn documents_answer(&mut self, outcome: SheetOutcome) {
        let Some(widget) = self.documents_state.sheet.as_ref().map(|sheet| sheet.widget) else { return };
        if let Some(sheet) = self.ui.get_mut::<DirtyCloseSheetWidget>(widget) {
            (sheet.outcome, sheet.closing) = (Some(outcome), true);
        }
    }

    /// Shows the next question if no sheet is open.
    fn documents_next_changed(&mut self) {
        if self.documents_state.sheet.is_some() || self.documents_state.changed.is_empty() {
            return;
        }
        // Whether a tab has unsaved text is read from its editor, which has to be back in it.
        self.unmount_active_editor();
        while let Some(changed) = self.documents_state.changed.pop_front() {
            let name = match &changed {
                Changed::Tab(id) => (self.editor.tab_by_id(*id).filter(|(_, tab)| tab.is_dirty())).map(|(_, tab)| tab.name().to_owned()),
                Changed::Scene(path) if self.engine_is_unsaved(path) => {
                    path.file_name().map(|name| name.to_string_lossy().into_owned())
                }
                Changed::Scene(_) => None,
            };
            if let Some(name) = name {
                self.documents_show_changed(changed, name);
                return;
            }
        }
    }

    fn documents_show_changed(&mut self, changed: Changed, name: String) {
        if matches!(changed, Changed::Scene(_)) {
            self.engine_asks_beside_the_code();
        }
        let gone = matches!(&changed, Changed::Scene(path) if !path.exists());
        let path = match &changed {
            Changed::Tab(id) => self.editor.tab_by_id(*id).and_then(|(_, tab)| tab.path().map(std::path::Path::to_path_buf)),
            Changed::Scene(path) => Some(path.clone()),
        };
        let who = path.and_then(|path| self.agentic_who_changes(&path)).unwrap_or_else(|| "Another program".to_owned());
        let mut sheet = if gone {
            DirtyCloseSheetWidget::new(
                "File Deleted",
                format!("{name} was deleted,\nand it has unsaved changes here. Nothing is written yet."),
                "Save Again",
                "Not Now",
                "Save As...",
            )
        } else {
            DirtyCloseSheetWidget::new(
                "File Changed on Disk",
                format!(
                    "{who} changed {name},\nand it has unsaved changes here. Nothing is written yet.\n\
                     Ctrl+Z brings your changes back if you take the other."
                ),
                "Keep My Version",
                "Reload from Disk",
                "Save As...",
            )
        };
        sheet.middle = SheetOutcome::SaveAs;
        let previous_focus = self.ui.focused();
        let widget = self.ui.add(sheet);
        self.ui.set_z(widget, SHEET_Z);
        self.ui.set_modal(widget, true);
        self.ui.set_style(
            widget,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                fill: Fill::Both,
                ..Style::default()
            },
        );
        self.ui.set_keyboard_focus(Some(widget));
        self.documents_state.sheet = Some(DocumentsSheet {
            widget,
            previous_focus,
            kind: SheetKind::ChangedOutside { changed, name },
        });
        self.ui.request_redraw();
    }

    /// Does what was answered to [`Self::documents_ask_changed`].
    fn documents_answer_changed(&mut self, changed: Changed, name: String, outcome: SheetOutcome) {
        // Of a file that was deleted there is no other text to take.
        let gone = matches!(&changed, Changed::Scene(path) if !path.exists());
        if outcome == SheetOutcome::Cancel || gone && outcome == SheetOutcome::DontSave {
            self.set_status(format!("{name} is not saved. Saving it asks again."), true);
            return;
        }
        let id = match changed {
            Changed::Tab(id) => id,
            Changed::Scene(path) => return self.engine_answer_changed(&path, outcome),
        };
        let Some(index) = self.editor.tab_by_id(id).map(|(index, _)| index) else { return };
        match outcome {
            SheetOutcome::SaveAs => {
                self.select_tab(index);
                self.save_active(true);
            }
            SheetOutcome::Save => match self.with_editor(|ed| ed.save_tab_force(index)) {
                Ok(SaveOutcome::Saved(path)) => {
                    self.after_path_saved(&path);
                    self.set_status(format!("Saved {}", path.display()), false);
                }
                Ok(_) => {}
                Err(err) => self.set_status(format!("Save failed: {err}"), true),
            },
            _ => match self.with_editor(|ed| ed.accept_external_change(index)) {
                Ok(()) => {
                    let tab = self.editor.tab(index);
                    if let Some(path) = tab.and_then(|tab| tab.path().map(std::path::Path::to_path_buf)) {
                        let text = tab.map(|tab| tab.document().text()).unwrap_or_default();
                        let now = self.now_ms();
                        self.tools.on_document_edited(&path, text.split('\n').map(ToOwned::to_owned).collect(), now);
                        self.engine_follow_script(&path, &text);
                    }
                    self.set_status(format!("Reloaded {name}. Ctrl+Z brings your changes back."), false);
                }
                Err(err) => self.set_status(format!("Could not reload {name}: {err}"), true),
            },
        }
        self.mount_active_editor();
        self.tabs_dirty = true;
    }

    /// Shows the in-compositor dirty-close sheet (`Don't Save` / `Cancel` / `Save`).
    #[allow(dead_code)] // ready for `resolve_dirty_prompt` hook in `app.rs`
    pub(super) fn documents_show_dirty_sheet(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
    ) {
        if self.documents_state.sheet.is_some() {
            return;
        }
        let title = title.into();
        let sheet = DirtyCloseSheetWidget::new(title.clone(), body, "Save", "Don't Save", "Cancel");
        let previous_focus = self.ui.focused();
        let widget = self.ui.add(sheet);
        self.ui.set_z(widget, SHEET_Z);
        self.ui.set_modal(widget, true);
        self.ui.set_style(
            widget,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                fill: Fill::Both,
                ..Style::default()
            },
        );
        self.ui.set_keyboard_focus(Some(widget));
        self.documents_state.sheet = Some(DocumentsSheet {
            widget,
            previous_focus,
            kind: SheetKind::DirtyClose { title },
        });
        self.ui.request_redraw();
    }

    /// Per-frame animation and completion handler for the in-compositor confirmation sheet.
    pub(super) fn documents_tick_sheet(&mut self, dt: f32) {
        let Some((widget, closing)) = self.documents_state.sheet.as_ref().map(|s| {
            let closing = self
                .ui
                .get::<DirtyCloseSheetWidget>(s.widget)
                .is_some_and(|w| w.closing);
            (s.widget, closing)
        }) else {
            return;
        };
        let step = (dt.max(0.0) / SHEET_UNFURL_SECS).clamp(0.0, 1.0);
        let mut done = false;
        let mut outcome = None;
        if let Some(sheet) = self.ui.get_mut::<DirtyCloseSheetWidget>(widget) {
            let before = sheet.progress;
            if closing {
                sheet.progress = (sheet.progress - step).max(0.0);
                if sheet.progress <= 0.001 {
                    done = true;
                    outcome = sheet.outcome;
                }
            } else {
                sheet.progress = (sheet.progress + step).min(1.0);
            }
            // Open and still, the sheet needs no frames
            if done || sheet.progress != before {
                self.ui.request_redraw();
            }
        }
        if !done {
            return;
        }
        let Some(sheet) = self.documents_state.sheet.take() else {
            return;
        };
        self.ui.remove(sheet.widget);
        self.ui.set_keyboard_focus(sheet.previous_focus);
        match (sheet.kind, outcome.unwrap_or(SheetOutcome::Cancel)) {
            (SheetKind::ChangedOutside { changed, name }, outcome) => {
                self.documents_answer_changed(changed, name, outcome);
                self.documents_next_changed();
            }
            (SheetKind::DirtyClose { title }, SheetOutcome::Save) => {
                self.set_status(format!("Saving {title}..."), false);
                self.queue
                    .push(crate::bridge::AppAction::RunCommand("file.save".to_owned()));
            }
            (SheetKind::DirtyClose { title }, SheetOutcome::DontSave) => {
                self.set_status(format!("Closed {title} without saving."), false);
            }
            (SheetKind::DirtyClose { .. }, _) => {
                self.focus_editor_slot();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::app::{HexApp, LaunchOptions};
    use crate::tools::lsp::Edited;

    #[test]
    fn a_file_that_comes_back_is_open_in_its_server_again() {
        let (mut window, folder) = with_a_file("comes-back");
        // Files outside of the project go to the server that runs, like the source of a library.
        let library = folder.join("library");
        std::fs::create_dir(&library).expect("a folder");
        let [first, second] = ["first", "second"].map(|name| {
            let file = library.join(format!("{name}.cs"));
            std::fs::write(&file, name).expect("a file");
            file
        });
        let hex = app(&mut window);
        let server = hex.tools.lsp.open_over_pipes(&first, vec!["first".to_owned()]);
        assert_eq!(server.text(), "first");
        hex.open_file_at(second.clone(), None, None);
        assert_eq!(server.text(), "second");
        window.frame();
        for way in ["documents.reopen_closed", "places.back"] {
            app(&mut window).dispatch(AppAction::CloseActiveTab);
            window.frame();
            assert_ne!(app(&mut window).editor.active_path(), Some(second.as_path()), "{way}");
            app(&mut window).dispatch(AppAction::RunCommand(way.to_owned()));
            window.frame();
            assert_eq!(app(&mut window).editor.active_path(), Some(second.as_path()), "{way}");
            assert_eq!(server.text(), "second", "{way}");
        }
        for _ in 0..3 {
            window.frame();
        }
        assert_eq!(server.heard(), None, "and only once");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_last_edit_is_found_from_anywhere_and_then_the_one_before_it() {
        let (mut window, folder) = with_a_file("last-edit");
        let long = folder.join("project").join("long.rs");
        std::fs::write(&long, "// a line\n".repeat(200)).expect("a file");
        let go = |window: &mut Window| {
            app(window).dispatch(AppAction::RunCommand("places.last_edit".to_owned()));
            window.frame();
            let tab = app(window).editor.active_tab().expect("a tab");
            let (id, name) = (tab.id(), tab.name().to_owned());
            let line = app(window).dawn_with_code_mut(id, |code| code.caret_position().line).expect("the text");
            (name, line)
        };
        let to_line = |window: &mut Window, line| {
            app(window).open_file_at(long.clone(), Some(line), None);
            window.frame();
        };
        to_line(&mut window, 7);
        assert_eq!(go(&mut window), ("long.rs".to_owned(), 7), "nobody wrote anything yet");

        window.types("a");
        window.frame();
        for line in [100, 104] {
            to_line(&mut window, line);
            window.types("b");
            window.frame();
        }
        to_line(&mut window, 180);
        let main = folder.join("project").join("main.rs");
        app(&mut window).open_file_at(main, None, None);
        window.frame();
        assert_eq!(go(&mut window), ("long.rs".to_owned(), 104), "the last one");
        assert_eq!(go(&mut window), ("long.rs".to_owned(), 7), "line 100 is the same place as 104");
        assert_eq!(go(&mut window), ("long.rs".to_owned(), 7), "there is no other");
        // From somewhere else it begins with the last one again.
        to_line(&mut window, 60);
        assert_eq!(go(&mut window), ("long.rs".to_owned(), 104));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_whole_text_goes_out_after_an_edit_the_server_refused() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("behind.txt");
        std::fs::write(&file, "one\ntwo\n").expect("a file");
        let mut app = HexApp::new(LaunchOptions::default());
        app.session_startup(Some(folder.path().join("data")), None, None);
        app.build_ui();
        app.open_file_at(file.clone(), None, None);
        // The server has less than the editor, so an edit of the second line doesn't fit.
        let server = app.tools.lsp.open_over_pipes(&file, vec!["one".to_owned()]);
        assert_eq!(server.text(), "one");
        let tab = app.mounted_tab.expect("a tab");
        let known = app.dawn_with_code_mut(tab, |code| code.document().stamp()).expect("the editor");
        app.tools.lsp.document_changed(&file, Edited::Lines(Vec::new()), known, 0);
        app.documents_follow_typing();
        app.dawn_with_code_mut(tab, |code| {
            code.document_mut().move_to(TextPosition::new(1, 0), false);
            code.insert_text("new ");
        });
        app.documents_follow_typing();
        app.tools.lsp.flush_document(&file);
        app.documents_follow_typing();
        app.tools.lsp.flush_document(&file);
        assert_eq!(server.text(), "one\nnew two\n");
    }
}
