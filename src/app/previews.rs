//! Hex IDE application integration for previews: Markdown beside (or instead of) the editor on the
//! live, possibly unsaved, text, and pictures opened as pictures instead of as text.
//!
//! Translates C# `HexView.Markdown` (F7 between the code and the page), `DawnScene.Images`
//! (a picture tab with pan, zoom, fit and its size) and the safe link handling of `app/terminal.rs`.
//!
//! The mounted editor stays authoritative: nothing here swaps, owns or copies an editor widget.
//! The Markdown page only reads the document held by the mounted editor slot, and a picture tab is
//! an ordinary read-only, empty `Editor` tab (never written to, never saved, never dirty) whose
//! center is covered by a `PictureView`. Diff, split, merge, extension and welcome views win over
//! previews: nothing is shown while any of them owns the center.
//!
//! Markdown opens as the page, as C# Hex's does (`DawnScene.Code.cs`: "Markdown comes up as it
//! reads"), with a Source / Preview / Side by Side toolbar floating at the top right of the center.
//! In side by side the page and the code editor follow each other's scrolling by fraction. A picture
//! tab is a path-bound placeholder tab (`Editor::open_placeholder`), so `open_paths()`-based session
//! restore (which calls `previews_open_picture`), Copy Path, reopening a closed tab and the rest see
//! the real file; a placeholder that has no viewer yet (a reopened one) gets one when it becomes
//! the active tab.
//!
//! Host wiring (owned by `src/app.rs`, see the hand-off in the task result for exact blocks):
//! - Declare `mod previews;` and add `previews_state: previews::PreviewsState` initialised with
//!   `previews::PreviewsState::default()` on `HexApp`.
//! - `open_file_at`: first line `if self.previews_open_picture(&path) { return; }`.
//! - `update`: after `self.documents_tick(..)` (the last editor mount) call `self.previews_tick(dt);`.
//! - `focus_editor_slot`: `.or(self.previews_focus_target())` before `self.editor_slot`.
//! - `drain_ui_actions`, `ActionOrigin::Center` arm: `previews_handle_center_action`.
//! - `RunCommand`: try `self.previews_run_command(&cmd)`; add `HexApp::previews_commands()` to the
//!   catalog.
//! - Tab strip, title and status bar: `previews_tab_name`, `previews_status_override`.
//! - Clipboard: each frame `for text in self.previews_take_clipboard() { c.commands.copy_text(text) }`
//!   where a `SceneContext` is at hand (the way the terminal does it).
//! - Goto line / search result into a Markdown tab: `self.previews_reveal_source()` after the tab is
//!   active, so the line is seen in the code and not hidden behind the page.

mod followed;
pub(super) mod pairs;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::controls::Button;
use horizon::ui::editor::CodeEditor;
use horizon::ui::platform::{ConfirmAlertRequest, PlatformDialogs};
use horizon::ui::{Action, Elevation, Paint, Ui, Widget, WidgetId, paint_elevation};

use crate::bridge::{AppAction, CommandDescriptor};
use crate::dock::DockWorkbenchHost;
use crate::editor::{SplitDrag, SplitHandle, TabId};
use crate::preview::{
    MarkdownPreview, PictureError, PicturePreview, PictureSummary, PreviewEvent, PreviewLayout,
    PreviewMode, is_markdown_path, is_picture_path,
};
use crate::theme::Theme;

/// How a Markdown file shows when it is first looked at. C# Hex opens `.md` as the page
/// (`HexView.Markdown`), the source a press of F7 away.
const MARKDOWN_OPEN_MODE: PreviewMode = PreviewMode::Preview;
/// How far the page and the code may differ in scroll fraction before one is taken to have moved.
const SYNC_EPSILON: f32 = 0.002;
/// Depth of the floating toolbars: above the page, the picture and the editor.
const TOOLBAR_Z: i32 = 60;
/// Room between a toolbar and the top and right edges of what it floats on. The right is wider so
/// the toolbar clears a scrollbar.
const TOOLBAR_TOP: f32 = 12.0;
const TOOLBAR_RIGHT: f32 = 22.0;
/// Room inside a toolbar round its buttons, and between them.
const TOOLBAR_PAD: f32 = 6.0;
const TOOLBAR_GAP: f32 = 4.0;
/// Seconds between looks at a shown picture's file for changes.
const PICTURE_WATCH_SECONDS: f32 = 1.0;
/// Longest address handed to the operating system.
const MAX_URL_LEN: usize = 2048;
/// Longest address shown in the confirmation.
const SHOWN_URL_LEN: usize = 240;

/// One picture tab: the decoded picture, its viewer widget and the file it came from.
struct PicturePane {
    path: PathBuf,
    preview: PicturePreview,
    stamp: Option<SystemTime>,
    applied: Option<Rect>,
}

/// Per-instance host state for previews inside `HexApp`.
///
/// Cheap and side-effect-free: builds no widgets and reads no files until a Markdown tab is first
/// previewed or a picture is opened.
#[derive(Default)]
pub(super) struct PreviewsState {
    markdown: MarkdownPreview,
    markdown_mounted: bool,
    markdown_tab: Option<TabId>,
    markdown_fed: Option<(TabId, u64)>,
    markdown_rect: Option<Rect>,
    restore_scroll: Option<f32>,
    layouts: HashMap<TabId, PreviewLayout>,
    scrolls: HashMap<TabId, f32>,
    pictures: HashMap<TabId, PicturePane>,
    pairs: HashMap<TabId, pairs::PairPane>,
    handle: Option<WidgetId>,
    handle_rect: Option<Rect>,
    drag: SplitDrag,
    slot_rect: Option<Rect>,
    focus_pending: bool,
    watch_clock: f32,
    /// What the page and the code last were, as scroll fractions, while they follow each other.
    sync: Option<(f32, f32)>,
    /// Text a code block's Copy button wants on the clipboard, for the host to take.
    clipboard: Vec<String>,
    /// Placeholder tabs whose picture could not be read: not tried again every frame.
    failed: HashSet<TabId>,
    markdown_bar: Option<Toolbar>,
    picture_bar: Option<Toolbar>,
    pair_bar: Option<Toolbar>,
}

/// One button of a floating toolbar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Source,
    Page,
    Split,
    Fit,
    Actual,
    ZoomOut,
    ZoomIn,
    Turn,
    Checker,
    Grid,
    ExposureDown,
    ExposureUp,
    Tone,
    Beside,
    Swipe,
    Difference,
}

impl Tool {
    const MARKDOWN: [Self; 3] = [Self::Source, Self::Page, Self::Split];
    const PICTURE: [Self; 10] = [
        Self::Fit,
        Self::Actual,
        Self::ZoomOut,
        Self::ZoomIn,
        Self::Turn,
        Self::Checker,
        Self::Grid,
        Self::ExposureDown,
        Self::ExposureUp,
        Self::Tone,
    ];

    /// The ways to look at two versions of an image.
    const COMPARING: [Self; 3] = [Self::Beside, Self::Swipe, Self::Difference];
    const PAIR: [Self; 9] = [
        Self::Beside,
        Self::Swipe,
        Self::Difference,
        Self::Fit,
        Self::Actual,
        Self::ZoomOut,
        Self::ZoomIn,
        Self::Checker,
        Self::Grid,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::Page => "Preview",
            Self::Split => "Split",
            Self::Fit => "Fit",
            Self::Actual => "1:1",
            Self::ZoomOut => "-",
            Self::ZoomIn => "+",
            Self::Turn => "Turn",
            Self::Checker => "α",
            Self::Grid => "Grid",
            Self::ExposureDown => "EV-",
            Self::ExposureUp => "EV+",
            Self::Tone => "Tone",
            Self::Beside => "Side by Side",
            Self::Swipe => "Swipe",
            Self::Difference => "Difference",
        }
    }

    fn icon(self) -> Option<&'static str> {
        match self {
            Self::Source => Some("code"),
            Self::Page => Some("preview"),
            Self::Split => Some("layout"),
            Self::Turn => Some("redo"),
            Self::Checker => Some("eye"),
            Self::Grid => Some("table"),
            _ => None,
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Self::Source => "Edit the Markdown text; F7 switches between source and preview",
            Self::Page => "Read Markdown natively; F7 switches between source and preview",
            Self::Split => "Source and preview side by side, scrolling together",
            Self::Fit => "Fit the image to the window (0)",
            Self::Actual => "One image pixel to one screen pixel (1)",
            Self::ZoomOut => "Zoom out (-)",
            Self::ZoomIn => "Zoom in (+)",
            Self::Turn => "Rotate the image 90° clockwise (R)",
            Self::Checker => "Checkerboard behind transparent parts (B)",
            Self::Grid => "Grid between image pixels when zoomed in far (G)",
            Self::ExposureDown => "HDR: a quarter stop darker, Shift a whole stop ([)",
            Self::ExposureUp => "HDR: a quarter stop brighter, Shift a whole stop (])",
            Self::Tone => "HDR: Reinhard, ACES or Linear tone map (T)",
            Self::Beside => "Both versions beside each other (S)",
            Self::Swipe => "The new version over the old one, with a line to drag (W)",
            Self::Difference => "Mark the pixels that differ (D)",
        }
    }
}

/// Elevated `E2` backdrop painted beneath a floating preview toolbar (with an optional `sunken`
/// segmented track and `raised` active thumb for Markdown mode switching).
struct ToolbarBackdrop {
    segmented: bool,
    active_rect: Option<Rect>,
}

impl Widget for ToolbarBackdrop {
    fn visual_outset(&self) -> f32 {
        Elevation::E2.outset()
    }

    fn measure(&self, _font: &horizon::graphics::Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        if b.is_empty() {
            return;
        }
        paint_elevation(
            ctx.canvas,
            b,
            8.0,
            ctx.theme.elevated,
            Elevation::E2,
            ctx.theme,
        );
        if self.segmented {
            let track = Rect::new(
                b.x + 3.0,
                b.y + 3.0,
                (b.width - 6.0).max(0.0),
                (b.height - 6.0).max(0.0),
            );
            ctx.canvas.rounded_rect(track, 6.0, ctx.theme.sunken());
            if let Some(active) = self.active_rect {
                let thumb = Rect::new(b.x + active.x, b.y + active.y, active.width, active.height);
                paint_elevation(
                    ctx.canvas,
                    thumb,
                    5.0,
                    ctx.theme.raised(),
                    Elevation::E1,
                    ctx.theme,
                );
            }
        }
    }
}

/// A row of flat buttons on an elevated `E2` surface, floating over the top right of the center.
struct Toolbar {
    panel: WidgetId,
    segmented: bool,
    buttons: Vec<(WidgetId, Tool, f32)>,
    height: f32,
    rect: Option<Rect>,
    local_rects: Vec<Rect>,
}

impl Toolbar {
    fn mount(ui: &mut Ui, _theme: &Theme, tools: &[Tool], segmented: bool) -> Self {
        let panel = ui.add(ToolbarBackdrop {
            segmented,
            active_rect: None,
        });
        ui.set_z(panel, TOOLBAR_Z);
        let mut buttons = Vec::with_capacity(tools.len());
        let mut height = 0.0f32;
        for &tool in tools {
            let mut button = Button::new(tool.label());
            button.set_flat(true);
            button.set_animated(false);
            if segmented {
                button.set_suppress_selected_fill(true);
            }
            if let Some(icon) = tool.icon() {
                let _ = button.set_icon(icon);
            }
            let size = button.measure(&ui.font, vec2(4096.0, 4096.0));
            height = height.max(size.y);
            let id = ui.add(button);
            ui.set_z(id, TOOLBAR_Z + 1);
            ui.set_tooltip(id, Some(tool.tip()));
            buttons.push((id, tool, size.x));
        }
        Self {
            panel,
            segmented,
            buttons,
            height,
            rect: None,
            local_rects: Vec::new(),
        }
    }

    fn restyle(&self, _ui: &mut Ui, _theme: &Theme) {}

    fn owns(&self, id: WidgetId) -> Option<Tool> {
        self.buttons
            .iter()
            .find(|(b, ..)| *b == id)
            .map(|(_, tool, _)| *tool)
    }

    fn show(&mut self, ui: &mut Ui, visible: bool) {
        set_shown(ui, self.panel, visible);
        for (id, ..) in &self.buttons {
            set_shown(ui, *id, visible);
        }
    }

    /// Floats the bar at the top right of `anchor`, wrapping cleanly to a second row if narrow so
    /// no button ever clips past the viewport edge (e.g. at 1024×720).
    fn place(&mut self, ui: &mut Ui, anchor: Rect, selected: impl Fn(Tool) -> bool) {
        let max_row_w = (anchor.width - TOOLBAR_RIGHT - 8.0).max(160.0);
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut cur_w = TOOLBAR_PAD * 2.0;
        let mut widest = 0.0f32;
        for (idx, (_, _, w)) in self.buttons.iter().enumerate() {
            let add_w = *w
                + if rows.last().is_some_and(|r| !r.is_empty()) {
                    TOOLBAR_GAP
                } else {
                    0.0
                };
            if rows.last().is_some_and(|r| !r.is_empty()) && cur_w + add_w > max_row_w {
                widest = widest.max(cur_w);
                rows.push(vec![idx]);
                cur_w = TOOLBAR_PAD * 2.0 + *w;
            } else {
                rows.last_mut().unwrap().push(idx);
                cur_w += add_w;
            }
        }
        widest = widest.max(cur_w);
        let height = rows.len() as f32 * self.height
            + rows.len().saturating_sub(1) as f32 * TOOLBAR_GAP
            + TOOLBAR_PAD * 2.0;
        let rect = Rect::new(
            (anchor.right() - TOOLBAR_RIGHT - widest).max(anchor.x + 8.0),
            anchor.y + TOOLBAR_TOP,
            widest,
            height,
        );
        if self.rect != Some(rect) {
            ui.set_style(self.panel, pane_style(rect));
            self.local_rects.resize(self.buttons.len(), Rect::ZERO);
            let mut ry = rect.y + TOOLBAR_PAD;
            for row in &rows {
                let mut rx = rect.x + TOOLBAR_PAD;
                for &idx in row {
                    let (id, _, w) = &self.buttons[idx];
                    let br = Rect::new(rx, ry, *w, self.height);
                    ui.set_style(*id, pane_style(br));
                    self.local_rects[idx] =
                        Rect::new(br.x - rect.x, br.y - rect.y, br.width, br.height);
                    rx += w + TOOLBAR_GAP;
                }
                ry += self.height + TOOLBAR_GAP;
            }
            self.rect = Some(rect);
        }
        self.show(ui, true);
        let mut active_rect = None;
        for (idx, (id, tool, _)) in self.buttons.iter().enumerate() {
            let on = selected(*tool);
            if on && self.segmented {
                active_rect = self.local_rects.get(idx).copied();
            }
            if ui.get::<Button>(*id).is_some_and(|b| b.selected() != on)
                && let Some(b) = ui.get_mut::<Button>(*id)
            {
                b.set_selected(on);
            }
        }
        if self.segmented
            && let Some(backdrop) = ui.get_mut::<ToolbarBackdrop>(self.panel)
        {
            backdrop.active_rect = active_rect;
        }
    }
}

/// Fraction of the way down the editor in the slot.
fn editor_fraction(ui: &Ui, slot: WidgetId) -> Option<f32> {
    ui.get::<CodeEditor>(slot).map(CodeEditor::scroll_fraction)
}

/// Makes the page and the code in `slot` follow each other: what moved since the last frame leads,
/// the code when both did. `st.sync` is cleared to start over from the code's place (a new
/// document, a rebuilt page, a new size).
fn follow_scroll(ui: &mut Ui, st: &mut PreviewsState, slot: WidgetId) {
    let Some(code) = editor_fraction(ui, slot) else {
        return;
    };
    let page = st.markdown.scroll_goal_fraction(ui);
    let Some((last_code, last_page)) = st.sync else {
        st.markdown.set_scroll_fraction(ui, code);
        st.sync = Some((code, st.markdown.scroll_goal_fraction(ui)));
        return;
    };
    if (code - last_code).abs() > SYNC_EPSILON {
        st.markdown.set_scroll_fraction(ui, code);
        st.sync = Some((code, st.markdown.scroll_goal_fraction(ui)));
    } else if (page - last_page).abs() > SYNC_EPSILON {
        let now = ui.get_mut::<CodeEditor>(slot).map_or(code, |e| {
            e.set_scroll_fraction(page);
            e.scroll_fraction()
        });
        st.sync = Some((now, page));
    }
}

/// What the center shows for the active tab.
#[derive(Clone, PartialEq)]
enum View {
    /// Nothing of the previews: the editor, a diff or another view owns the center.
    None,
    Picture(TabId),
    /// Two versions of an image.
    Pair(TabId),
    Markdown {
        id: TabId,
        path: PathBuf,
    },
}

/// Everything a frame needs from the app, borrowed field by field so the center `Ui`, the theme
/// and the state can be used together.
struct Parts<'a> {
    ui: &'a mut Ui,
    theme: &'a Theme,
    state: &'a mut PreviewsState,
    /// The document body in window space (the center `Ui` is positioned relative to its corner).
    window_body: Rect,
    /// Where the editor of the group with the keyboard is, from that corner.
    body: Rect,
    /// The tab of the other group, and where its editor is.
    beside: Option<(TabId, Rect)>,
}

fn pane_style(r: Rect) -> Style {
    Style {
        anchor: Origin::TopLeft,
        pivot: Some(Origin::TopLeft),
        position: vec2(r.x, r.y),
        size: vec2(r.width.max(0.0), r.height.max(0.0)),
        fill: Fill::None,
        ..Default::default()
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

fn set_shown(ui: &mut Ui, id: WidgetId, visible: bool) {
    if ui.is_visible(id) != visible {
        ui.set_visible(id, visible);
    }
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

impl Parts<'_> {
    /// Brings the center widgets in line with `view`. Returns a status line to say, if any.
    #[allow(clippy::too_many_arguments)]
    fn apply(
        &mut self,
        view: &View,
        slot: Option<WidgetId>,
        split: bool,
        zoom: f32,
        dt: f32,
        crumb_top: f32,
        roots: Vec<PathBuf>,
    ) -> Option<(String, bool)> {
        let ui = &mut *self.ui;
        let theme = self.theme;
        let st = &mut *self.state;
        // Leaves the room of the breadcrumbs and the other rows above the text, so preview toolbars never clip
        // under them.
        let body = self.body;
        let usable = body.width > 1.0 && body.height > 1.0;
        let mut say = None;

        // The divider's hand-off is taken every frame so a stale drag never lands later.
        let reset = st.drag.take_reset();
        let pointer_x = st.drag.take_pointer().map(|pointer| pointer.x);

        let layout = match view {
            View::Markdown { id, .. } => {
                let entry = st
                    .layouts
                    .entry(*id)
                    .or_insert_with(|| PreviewLayout::new(MARKDOWN_OPEN_MODE));
                if entry.mode() == PreviewMode::SideBySide && !entry.is_stacked(body) {
                    if reset {
                        entry.set_ratio(0.5);
                    } else if let Some(x) = pointer_x {
                        entry.drag_to(body, vec2(x - self.window_body.x, 0.0));
                    }
                }
                Some(*entry)
            }
            _ => None,
        };
        let mode = layout.map(|l| l.mode());
        let rects = layout.map(|l| l.rects(body));

        // ---- pictures -----------------------------------------------------------------------
        let active_picture = match view {
            View::Picture(id) => Some(*id),
            _ => None,
        };
        let places = [active_picture.map(|id| (id, body)), self.beside];
        for (id, pane) in &mut st.pictures {
            let place = places.iter().flatten().find(|(shown, _)| shown == id).map(|(_, place)| *place);
            let place = place.filter(|place| place.width > 1.0 && place.height > 1.0);
            if let Some(root) = pane.preview.root() {
                set_shown(ui, root, place.is_some());
            }
            if let Some(place) = place.filter(|place| pane.applied != Some(*place)) {
                pane.preview.layout(ui, place);
                pane.applied = Some(place);
            }
        }
        if let Some(id) = active_picture {
            st.watch_clock += dt.max(0.0);
            if st.watch_clock >= PICTURE_WATCH_SECONDS {
                st.watch_clock = 0.0;
                if let Some(pane) = st.pictures.get_mut(&id) {
                    let stamp = modified(&pane.path);
                    if stamp != pane.stamp {
                        pane.stamp = stamp;
                        say = Some(match pane.preview.open(ui, &pane.path) {
                            Ok(summary) => {
                                pane.applied = None;
                                (format!("Reloaded {}", summary.status()), false)
                            }
                            Err(err) => (format!("Image not reloaded: {err}"), true),
                        });
                    }
                }
            }
        }

        let active_pair = match view {
            View::Pair(id) if usable => Some(*id),
            _ => None,
        };
        st.place_pairs(ui, [active_pair.map(|id| (id, body)), self.beside]);

        // ---- the Markdown page --------------------------------------------------------------
        let markdown_shown = match (view, mode) {
            (View::Markdown { id, path }, Some(mode)) if usable && mode.shows_preview() => {
                if !st.markdown_mounted {
                    st.markdown.mount(ui, None, theme);
                    st.markdown_mounted = true;
                }
                let mut relayout = false;
                let mut rebuilt = false;
                if st.markdown_tab != Some(*id) {
                    relayout = true;
                    if let Some(old) = st.markdown_tab
                        && st.layouts.contains_key(&old)
                    {
                        let at = st.markdown.scroll_fraction(ui);
                        st.scrolls.insert(old, at);
                    }
                    st.markdown.begin_document(ui, Some(path.clone()), roots);
                    st.markdown_tab = Some(*id);
                    st.markdown_fed = None;
                    st.markdown_rect = None;
                    st.restore_scroll = st.scrolls.get(id).copied();
                }
                let rect = rects.and_then(|r| r.preview).unwrap_or(body);
                st.markdown.set_zoom(ui, zoom, theme);
                if st.markdown_rect != Some(rect) {
                    st.markdown.layout(ui, rect, theme);
                    st.markdown_rect = Some(rect);
                    relayout = true;
                }
                let version = slot
                    .and_then(|s| ui.get::<CodeEditor>(s))
                    .map(|e| e.document().version());
                if let Some(version) = version {
                    let text = if st.markdown_fed != Some((*id, version)) {
                        st.markdown_fed = Some((*id, version));
                        slot.and_then(|s| ui.get::<CodeEditor>(s))
                            .map(|e| e.document().text())
                    } else {
                        None
                    };
                    rebuilt = match text {
                        Some(text) => st.markdown.sync_with(ui, version, dt, theme, move || text),
                        None => st.markdown.sync_with(ui, version, dt, theme, String::new),
                    };
                    if rebuilt && let Some(at) = st.restore_scroll.take() {
                        st.markdown.set_scroll_fraction(ui, at);
                    }
                }
                // Side by side the page and the code scroll together
                match slot {
                    Some(slot) if mode == PreviewMode::SideBySide => {
                        if relayout || rebuilt {
                            st.sync = None;
                        }
                        follow_scroll(ui, st, slot);
                    }
                    _ => st.sync = None,
                }
                true
            }
            _ => false,
        };
        if st.markdown_mounted
            && let Some(root) = st.markdown.root()
        {
            set_shown(ui, root, markdown_shown);
        }
        if !markdown_shown {
            st.sync = None;
        }

        // ---- the editor slot ------------------------------------------------------------------
        if let Some(slot) = slot {
            let want_visible = match view {
                View::Picture(_) | View::Pair(_) if usable => Some(false),
                View::Markdown { .. } if usable => mode.map(PreviewMode::shows_editor),
                _ => None,
            };
            if let Some(v) = want_visible {
                set_shown(ui, slot, v);
            }
            let want_rect = match (view, mode, rects) {
                (View::Markdown { .. }, Some(PreviewMode::SideBySide), Some(r)) if usable => {
                    r.editor
                }
                _ => None,
            };
            match want_rect {
                Some(r) => {
                    let reset_by_documents =
                        ui.style(slot).is_some_and(|s| matches!(s.fill, Fill::Both));
                    if st.slot_rect != Some(r) || reset_by_documents {
                        ui.set_style(slot, pane_style(r));
                        st.slot_rect = Some(r);
                    }
                }
                None => {
                    // The split editor owns the slot's style while it is on: leave it alone.
                    if st.slot_rect.take().is_some() && !split {
                        let mut style = fill_both();
                        style.margin = Insets::new(0.0, crumb_top, 0.0, 0.0);
                        ui.set_style(slot, style);
                    }
                }
            }
        }

        // ---- the divider ----------------------------------------------------------------------
        let want_divider = match (view, layout, rects) {
            (View::Markdown { .. }, Some(l), Some(r)) if usable && !l.is_stacked(body) => r.divider,
            _ => None,
        };
        match want_divider {
            Some(r) => {
                let handle = *st
                    .handle
                    .get_or_insert_with(|| ui.add(SplitHandle::new(st.drag.clone())));
                if st.handle_rect != Some(r) {
                    ui.set_style(handle, pane_style(r));
                    st.handle_rect = Some(r);
                }
                set_shown(ui, handle, true);
            }
            None => {
                if let Some(handle) = st.handle {
                    set_shown(ui, handle, false);
                }
            }
        }

        // ---- the toolbars ---------------------------------------------------------------------
        let markdown_anchor = match (view, mode) {
            (View::Markdown { .. }, Some(mode)) if usable => {
                Some(if mode == PreviewMode::SideBySide {
                    rects.and_then(|r| r.preview).unwrap_or(body)
                } else {
                    body
                })
            }
            _ => None,
        };
        match markdown_anchor {
            Some(anchor) => {
                let bar = st
                    .markdown_bar
                    .get_or_insert_with(|| Toolbar::mount(ui, theme, &Tool::MARKDOWN, true));
                bar.place(ui, anchor, |tool| match tool {
                    Tool::Source => mode == Some(PreviewMode::Source),
                    Tool::Page => mode == Some(PreviewMode::Preview),
                    Tool::Split => mode == Some(PreviewMode::SideBySide),
                    _ => false,
                });
            }
            None => {
                if let Some(bar) = &mut st.markdown_bar {
                    bar.show(ui, false);
                }
            }
        }
        match active_picture {
            Some(id) if usable => {
                let (checker, grid) = st.pictures.get(&id).map_or((false, false), |p| {
                    (p.preview.checkerboard(ui), p.preview.pixel_grid(ui))
                });
                let bar = st
                    .picture_bar
                    .get_or_insert_with(|| Toolbar::mount(ui, theme, &Tool::PICTURE, false));
                bar.place(ui, body, |tool| match tool {
                    Tool::Checker => checker,
                    Tool::Grid => grid,
                    _ => false,
                });
            }
            _ => {
                if let Some(bar) = &mut st.picture_bar {
                    bar.show(ui, false);
                }
            }
        }
        if let Some(id) = active_pair {
            let on = Tool::PAIR.map(|tool| st.is_on_in_pair(ui, id, tool).then_some(tool));
            let has_two = st.has_two(ui, id);
            let bar = st.pair_bar.get_or_insert_with(|| Toolbar::mount(ui, theme, &Tool::PAIR, false));
            bar.place(ui, body, |tool| on.contains(&Some(tool)));
            for (button, ..) in bar.buttons.iter().filter(|(_, tool, _)| Tool::COMPARING.contains(tool)) {
                ui.set_enabled(*button, has_two);
            }
        } else if let Some(bar) = &mut st.pair_bar {
            bar.show(ui, false);
        }
        say
    }
}

impl super::HexApp {
    // ------------------------------------------------------------------
    // Plumbing
    // ------------------------------------------------------------------

    fn previews_parts(&mut self) -> Option<Parts<'_>> {
        let front = self.editor.group_in_use();
        let body = self.documents_text_place(front);
        let beside = self.documents_tab_beside().map(|tab| (tab, self.documents_text_place(1 - front)));
        let beside = beside.filter(|_| !self.extensions_overlay_active());
        let wb_id = self.workbench_host?;
        let wb = self.ui.get_mut::<DockWorkbenchHost>(wb_id)?;
        let window_body = wb.center_rects().1;
        let ui = wb.ensure_center_ui();
        Some(Parts {
            ui,
            theme: &self.theme,
            state: &mut self.previews_state,
            window_body,
            body,
            beside,
        })
    }

    /// Whether a tab shows a picture, or two of them, in place of a text.
    pub(super) fn previews_has_picture(&self, tab: TabId) -> bool {
        self.previews_state.pictures.contains_key(&tab) || self.previews_state.pairs.contains_key(&tab)
    }

    /// The center widget with the picture of a tab.
    pub(super) fn previews_picture_widget(&self, tab: TabId) -> Option<WidgetId> {
        let pair = || self.previews_state.pairs.get(&tab)?.view();
        self.previews_state.pictures.get(&tab).map_or_else(pair, |pane| pane.preview.root())
    }

    /// What the center shows for the active tab right now.
    fn previews_view(&self) -> View {
        let Some(tab) = self.editor.active_tab() else {
            return View::None;
        };
        if tab.is_diff() || self.extensions_overlay_active() {
            return View::None;
        }
        let id = tab.id();
        if self.previews_state.pictures.contains_key(&id) {
            return View::Picture(id);
        }
        if self.previews_state.pairs.contains_key(&id) {
            return View::Pair(id);
        }
        // The page reads the editor held by the slot: only when that is this tab.
        if self.mounted_tab == Some(id)
            && !self.editor.is_split()
            && let Some(path) = tab.path().filter(|p| is_markdown_path(p))
        {
            return View::Markdown {
                id,
                path: path.to_path_buf(),
            };
        }
        View::None
    }

    /// Whether previews, not the editor slot, fill the center now (a picture, or a Markdown page
    /// shown alone). For the host's visibility code: `documents_layout` shows the slot every frame
    /// unless told this is true.
    pub(super) fn previews_covers_editor(&self) -> bool {
        match self.previews_view() {
            View::Picture(_) | View::Pair(_) => true,
            View::Markdown { id, .. } => {
                self.previews_state
                    .layouts
                    .get(&id)
                    .map_or(MARKDOWN_OPEN_MODE, PreviewLayout::mode)
                    == PreviewMode::Preview
            }
            View::None => false,
        }
    }

    /// The center widget that should hold the keyboard for the active tab, when it is not the
    /// editor slot (the picture viewer, or the Markdown page shown alone).
    pub(super) fn previews_focus_target(&self) -> Option<WidgetId> {
        match self.previews_view() {
            View::Picture(id) => self.previews_state.pictures.get(&id)?.preview.root(),
            View::Pair(id) => self.previews_state.pairs.get(&id)?.view(),
            View::Markdown { .. } if self.previews_covers_editor() => {
                self.previews_state.markdown.root()
            }
            _ => None,
        }
    }

    /// The name a picture tab shows in the strip and the title (the placeholder tab's own name is
    /// `Untitled N`). `None` for every other tab.
    pub(super) fn previews_tab_name(&self, id: TabId) -> Option<String> {
        self.previews_state
            .pictures
            .get(&id)
            .map(|p| file_label(&p.path))
    }

    /// Whether the tab is a picture tab: it has no file text, so the host must not tell language
    /// servers or the session's crash-recovery backups about it.
    pub(super) fn previews_is_picture_tab(&self, id: TabId) -> bool {
        self.previews_state.pictures.contains_key(&id) || self.previews_state.pairs.contains_key(&id)
    }

    /// `(cursor text, language text)` for the status bar while a picture is shown:
    /// `{width} × {height}   {zoom}%` and `Picture`.
    pub(super) fn previews_status_override(&mut self) -> Option<(String, &'static str)> {
        let id = match self.previews_view() {
            View::Picture(id) => id,
            View::Pair(id) => return Some((self.previews_pair_info(id)?, "Image")),
            _ => return None,
        };
        let p = self.previews_parts()?;
        let line = p.state.pictures.get(&id)?.preview.info_line(&*p.ui)?;
        Some((line, "Picture"))
    }

    /// Restyles previews after a theme change.
    pub(super) fn previews_apply_theme(&mut self) {
        let Some(p) = self.previews_parts() else {
            return;
        };
        if p.state.markdown_mounted {
            p.state.markdown.apply_theme(p.ui, p.theme);
        }
        for pane in p.state.pictures.values_mut() {
            pane.preview.apply_theme(p.ui, p.theme);
        }
        p.state.style_pairs(p.ui, p.theme);
        for bar in [&p.state.markdown_bar, &p.state.picture_bar, &p.state.pair_bar]
            .into_iter()
            .flatten()
        {
            bar.restyle(p.ui, p.theme);
        }
    }

    /// Lets go of state and widgets of tabs that are gone (every close path: close, close others,
    /// close all, reopen). A closed picture tab frees its decoded picture.
    fn previews_sweep(&mut self) {
        let gone: Vec<TabId> = {
            let st = &self.previews_state;
            st.pictures
                .keys()
                .chain(st.pairs.keys())
                .chain(st.layouts.keys())
                .chain(st.scrolls.keys())
                .copied()
                .filter(|id| self.editor.tab_by_id(*id).is_none())
                .collect()
        };
        self.previews_state
            .failed
            .retain(|id| self.editor.tab_by_id(*id).is_some());
        if gone.is_empty() {
            return;
        }
        let Some(p) = self.previews_parts() else {
            for id in &gone {
                self.previews_state.pictures.remove(id);
                self.previews_state.pairs.remove(id);
                self.previews_state.layouts.remove(id);
                self.previews_state.scrolls.remove(id);
            }
            return;
        };
        for id in &gone {
            if let Some(mut pane) = p.state.pictures.remove(id) {
                pane.preview.clear(p.ui);
                pane.preview.unmount(p.ui);
            }
            p.state.drop_pair(p.ui, *id);
            p.state.layouts.remove(id);
            p.state.scrolls.remove(id);
            if p.state.markdown_tab == Some(*id) {
                p.state.markdown_tab = None;
                p.state.markdown_fed = None;
            }
        }
    }

    // ------------------------------------------------------------------
    // Opening pictures
    // ------------------------------------------------------------------

    /// Opens a picture as a picture tab instead of as text (no Binary File prompt, no text
    /// corruption). `true` when the path was a picture and has been handled, whether it opened or
    /// said why not; `false` when it is not a picture, so the caller opens it as text as before.
    /// The tab is a path-bound placeholder (`Editor::open_placeholder`), one tab for one file.
    pub(super) fn previews_open_picture(&mut self, path: &Path) -> bool {
        if !is_picture_path(path) || self.workbench_host.is_none() {
            return false;
        }
        let existing = self
            .previews_state
            .pictures
            .iter()
            .find(|(id, pane)| self.editor.tab_by_id(**id).is_some() && same_path(&pane.path, path))
            .map(|(id, _)| *id);
        if let Some(id) = existing {
            self.with_editor(|ed| ed.select_tab_id(id));
            self.previews_after_open(path, None);
            return true;
        }

        // Load before making a tab, so a file that is not a picture leaves nothing behind.
        let (preview, summary) = match self.previews_load_picture(path) {
            None => return false,
            Some(Ok(loaded)) => loaded,
            Some(Err(err)) => {
                self.set_status(
                    format!("{} couldn't be read as an image: {err}", file_label(path)),
                    true,
                );
                return true;
            }
        };
        let id = self.with_editor(|ed| ed.open_placeholder(path));
        self.previews_state.failed.remove(&id);
        self.previews_state.pictures.insert(
            id,
            PicturePane {
                path: path.to_path_buf(),
                preview,
                stamp: modified(path),
                applied: None,
            },
        );
        self.previews_after_open(path, Some(summary.status()));
        true
    }

    /// Reads a picture into a viewer that is mounted and hidden. `None` without a center to mount in.
    fn previews_load_picture(
        &mut self,
        path: &Path,
    ) -> Option<Result<(PicturePreview, PictureSummary), PictureError>> {
        let p = self.previews_parts()?;
        let mut preview = PicturePreview::new();
        preview.mount(p.ui, None, p.theme);
        if let Some(root) = preview.root() {
            p.ui.set_visible(root, false);
        }
        Some(match preview.open(p.ui, path) {
            Ok(summary) => Ok((preview, summary)),
            Err(err) => {
                preview.unmount(p.ui);
                Err(err)
            }
        })
    }

    /// Gives the active tab a viewer when it is a placeholder for a picture that has none: a tab
    /// restored with the session or brought back by Reopen Closed Tab.
    fn previews_adopt_active(&mut self) {
        let Some(tab) = self.editor.active_tab() else {
            return;
        };
        let (id, wanted) = (
            tab.id(),
            tab.is_placeholder()
                && !tab.is_diff()
                && tab.path().is_some_and(is_picture_path)
                && !self.previews_state.pictures.contains_key(&tab.id())
                && !self.previews_state.failed.contains(&tab.id()),
        );
        if !wanted {
            return;
        }
        let Some(path) = tab.path().map(Path::to_path_buf) else {
            return;
        };
        match self.previews_load_picture(&path) {
            None => {}
            Some(Ok((preview, summary))) => {
                self.previews_state.pictures.insert(
                    id,
                    PicturePane {
                        stamp: modified(&path),
                        path,
                        preview,
                        applied: None,
                    },
                );
                self.tabs_dirty = true;
                self.layout_dirty = true;
                self.set_status(summary.status(), false);
            }
            Some(Err(err)) => {
                self.previews_state.failed.insert(id);
                self.set_status(
                    format!("{} couldn't be read as an image: {err}", file_label(&path)),
                    true,
                );
            }
        }
    }

    fn previews_after_open(&mut self, path: &Path, status: Option<String>) {
        self.session_on_file_opened(path);
        self.refresh_welcome_recents();
        self.vcs.borrow_mut().set_open_file(None);
        self.sync_editor_visibility();
        self.mount_active_editor();
        self.focus_editor_slot();
        self.tabs_dirty = true;
        self.layout_dirty = true;
        self.set_status(status.unwrap_or_else(|| file_label(path)), false);
    }

    // ------------------------------------------------------------------
    // Per-frame work
    // ------------------------------------------------------------------

    /// Per-frame: places the Markdown page, the picture viewer and the divider, keeps the Markdown
    /// page following the editor's current text, reloads a picture whose file changed, and drops
    /// what closed tabs held. Call after `documents_tick` (the last editor mount).
    pub(super) fn previews_tick(&mut self, dt: f32) {
        self.previews_sweep();
        self.previews_adopt_active();
        let view = self.previews_view();
        self.previews_tick_pairs(&view, dt);
        let slot = self.editor_slot;
        let split = self.editor.is_split();
        let zoom = self.editor.zoom();
        let crumb_top = self.outline_text_top();
        // The authorised roots are only needed when the page switches to another document.
        let roots = match &view {
            View::Markdown { id, .. }
                if self.previews_state.markdown_tab != Some(*id)
                    && self
                        .previews_state
                        .layouts
                        .get(id)
                        .map_or(MARKDOWN_OPEN_MODE, PreviewLayout::mode)
                        .shows_preview() =>
            {
                self.workspace_folders()
            }
            _ => Vec::new(),
        };
        let say = match self.previews_parts() {
            Some(mut p) => {
                // Advance animated 45° out-of-gamut HDR zebras automatically each frame.
                if let View::Picture(id) = view
                    && let Some(root) = p
                        .state
                        .pictures
                        .get(&id)
                        .and_then(|pane| pane.preview.root())
                    && let Some(pic_view) = p.ui.get_mut::<crate::preview::PictureView>(root)
                    && pic_view.tick_hdr(dt)
                {
                    p.ui.request_redraw();
                }
                p.apply(&view, slot, split, zoom, dt, crumb_top, roots)
            }
            None => None,
        };
        if let Some((text, is_error)) = say {
            self.set_status(text, is_error);
        }
        if self.previews_state.focus_pending && view != View::None {
            self.previews_state.focus_pending = false;
            self.focus_editor_slot();
        }
    }

    // ------------------------------------------------------------------
    // Actions from the center Ui
    // ------------------------------------------------------------------

    /// Offers a routed center action to the previews. `true` when it was theirs (a link click, a
    /// section fold, the picture viewer's Escape) and must not be handled further.
    pub(super) fn previews_handle_center_action(
        &mut self,
        widget: WidgetId,
        action: &Action,
    ) -> bool {
        let tool = [
            &self.previews_state.markdown_bar,
            &self.previews_state.picture_bar,
            &self.previews_state.pair_bar,
        ]
        .into_iter()
        .flatten()
        .find_map(|bar| bar.owns(widget));
        if let Some(tool) = tool {
            if matches!(action, Action::Pressed) {
                self.previews_run_tool(tool);
            }
            return true;
        }
        if self.previews_state.owns_pair(widget) {
            return true;
        }
        let event = {
            let Some(p) = self.previews_parts() else {
                return false;
            };
            if p.state.markdown_mounted && p.state.markdown.owns(widget) {
                Some(
                    p.state
                        .markdown
                        .handle_action(p.ui, widget, action, p.theme),
                )
            } else {
                p.state
                    .pictures
                    .values_mut()
                    .find(|pane| pane.preview.has_widget(widget))
                    .map(|pane| pane.preview.handle_action(widget, action))
            }
        };
        let Some(event) = event else {
            return false;
        };
        if let Some(event) = event {
            self.previews_apply_event(event);
        }
        true
    }

    fn previews_apply_event(&mut self, event: PreviewEvent) {
        match event {
            PreviewEvent::OpenExternal(url) => self.previews_open_external(&url),
            PreviewEvent::CopyText(text) => {
                self.previews_state.clipboard.push(text);
                self.set_status("Copied code block.", false);
            }
            other => {
                if matches!(other, PreviewEvent::ShowSource { .. }) {
                    self.previews_reveal_source();
                }
                if let Some(action) = other.into_app_action() {
                    self.queue.push(action);
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Links
    // ------------------------------------------------------------------

    /// Opens a clicked web or mail link in the system's program, after the user confirms the exact
    /// address. Only plain `http`, `https` and `mailto` addresses pass; nothing is fetched here.
    fn previews_open_external(&mut self, target: &str) {
        let url = match validate_external(target) {
            Ok(url) => url.to_owned(),
            Err(reason) => {
                self.set_status(format!("Link not opened: {reason}"), true);
                return;
            }
        };
        let mut shown: String = url.chars().take(SHOWN_URL_LEN).collect();
        if shown.len() < url.len() {
            shown.push('…');
        }
        let request = ConfirmAlertRequest::new(
            "Open link?",
            format!("The preview links to:\n\n{shown}\n\nOpen it with the default program?"),
        )
        .with_labels("Open", "Cancel");
        if !PlatformDialogs::confirm_alert(&request) {
            self.set_status("Link not opened", false);
            return;
        }
        match open_external_url(&url) {
            Ok(()) => self.set_status(format!("Opened {shown}"), false),
            Err(reason) => self.set_status(format!("Link not opened: {reason}"), true),
        }
    }

    // ------------------------------------------------------------------
    // Commands
    // ------------------------------------------------------------------

    pub(super) fn previews_commands() -> Vec<CommandDescriptor> {
        fn command(
            id: &'static str,
            label: &'static str,
            shortcut: &'static str,
        ) -> CommandDescriptor {
            CommandDescriptor {
                id,
                label,
                category: "View",
                shortcut,
                action: AppAction::RunCommand(id.to_owned()),
            }
        }
        vec![
            command("preview.toggle", "View: Toggle Markdown Preview", "F7"),
            command("preview.show_source", "View: Markdown Source", ""),
            command("preview.show_page", "View: Markdown Preview", ""),
            command(
                "preview.side_by_side",
                "View: Markdown Preview Side by Side",
                "",
            ),
            command("preview.picture_fit", "View: Image Fit to Window", ""),
            command("preview.picture_actual", "View: Image Actual Size", ""),
            command("preview.picture_cover", "View: Image Fill Window", ""),
            command("preview.picture_zoom_in", "View: Image Zoom In", ""),
            command("preview.picture_zoom_out", "View: Image Zoom Out", ""),
            command("preview.picture_turn", "View: Image Turn Clockwise", ""),
            command(
                "preview.picture_checkerboard",
                "View: Image Toggle Checkerboard",
                "",
            ),
            command(
                "preview.picture_grid",
                "View: Image Toggle Pixel Grid",
                "",
            ),
            command("preview.compare_beside", "View: Compare Images Side by Side", ""),
            command("preview.compare_swipe", "View: Compare Images with a Swipe", ""),
            command("preview.compare_difference", "View: Mark the Pixels That Differ", ""),
            command(
                "preview.picture_exposure_down",
                "View: HDR Image Exposure Down",
                "",
            ),
            command(
                "preview.picture_exposure_up",
                "View: HDR Image Exposure Up",
                "",
            ),
            command(
                "preview.picture_tonemap",
                "View: HDR Image Cycle Tone Map",
                "",
            ),
            command(
                "preview.picture_false_color",
                "View: HDR Image Toggle False Color",
                "",
            ),
            command(
                "preview.picture_zebras",
                "View: HDR Image Toggle Out-of-Gamut Zebras",
                "",
            ),
            command(
                "preview.picture_split",
                "View: HDR Image Compare with SDR",
                "",
            ),
        ]
    }

    /// Runs one of [`Self::previews_commands`]. `true` when `cmd` was a preview command.
    pub(super) fn previews_run_command(&mut self, cmd: &str) -> bool {
        match cmd {
            "preview.toggle" => self.previews_change_mode(PreviewLayout::toggle),
            "preview.show_source" => self.previews_set_mode(PreviewMode::Source),
            "preview.show_page" => self.previews_set_mode(PreviewMode::Preview),
            "preview.side_by_side" => self.previews_change_mode(|layout| {
                let next = if layout.mode() == PreviewMode::SideBySide {
                    PreviewMode::Source
                } else {
                    PreviewMode::SideBySide
                };
                layout.set_mode(next);
                next
            }),
            "preview.picture_fit" => self.previews_run_tool(Tool::Fit),
            "preview.picture_actual" => self.previews_run_tool(Tool::Actual),
            "preview.picture_zoom_in" => self.previews_run_tool(Tool::ZoomIn),
            "preview.picture_zoom_out" => self.previews_run_tool(Tool::ZoomOut),
            "preview.picture_turn" => self.previews_run_tool(Tool::Turn),
            "preview.picture_checkerboard" => self.previews_run_tool(Tool::Checker),
            "preview.picture_grid" => self.previews_run_tool(Tool::Grid),
            "preview.compare_beside" => self.previews_run_tool(Tool::Beside),
            "preview.compare_swipe" => self.previews_run_tool(Tool::Swipe),
            "preview.compare_difference" => self.previews_run_tool(Tool::Difference),
            "preview.picture_exposure_down" => self.previews_run_tool(Tool::ExposureDown),
            "preview.picture_exposure_up" => self.previews_run_tool(Tool::ExposureUp),
            "preview.picture_tonemap" => self.previews_run_tool(Tool::Tone),
            "preview.picture_false_color" => {
                self.previews_picture_op(|pane, ui| pane.preview.toggle_overlay(ui, 0));
            }
            "preview.picture_zebras" => {
                self.previews_picture_op(|pane, ui| pane.preview.toggle_overlay(ui, 1));
            }
            "preview.picture_split" => {
                self.previews_picture_op(|pane, ui| pane.preview.toggle_overlay(ui, 2));
            }
            "preview.picture_cover" => {
                self.previews_picture_op(|pane, ui| {
                    pane.preview.cover(ui);
                    None
                });
            }
            _ => return false,
        }
        true
    }

    /// Carries out a toolbar button, or the command that stands for it, and gives the keyboard back
    /// to what the button was beside.
    fn previews_run_tool(&mut self, tool: Tool) {
        if let View::Pair(id) = self.previews_view() {
            self.previews_run_pair_tool(id, tool);
            self.previews_state.focus_pending = true;
            return;
        }
        match tool {
            Tool::Source => self.previews_set_mode(PreviewMode::Source),
            Tool::Page => self.previews_set_mode(PreviewMode::Preview),
            Tool::Split => self.previews_set_mode(PreviewMode::SideBySide),
            Tool::Fit => self.previews_picture_op(|pane, ui| {
                pane.preview.fit(ui);
                None
            }),
            Tool::Actual => self.previews_picture_op(|pane, ui| {
                pane.preview.actual_size(ui);
                None
            }),
            Tool::ZoomIn => self.previews_picture_op(|pane, ui| {
                pane.preview.zoom_steps(ui, 1);
                None
            }),
            Tool::ZoomOut => self.previews_picture_op(|pane, ui| {
                pane.preview.zoom_steps(ui, -1);
                None
            }),
            Tool::Turn => self.previews_picture_op(|pane, ui| {
                pane.preview.turn(ui);
                None
            }),
            Tool::Checker => self.previews_picture_op(|pane, ui| {
                let on = pane.preview.toggle_checkerboard(ui);
                Some(format!("Checkerboard {}", if on { "on" } else { "off" }))
            }),
            Tool::Grid => self.previews_picture_op(|pane, ui| {
                let on = pane.preview.toggle_pixel_grid(ui);
                Some(format!("Pixel grid {}", if on { "on" } else { "off" }))
            }),
            Tool::ExposureDown => {
                self.previews_picture_op(|pane, ui| pane.preview.step_exposure(ui, -1, false));
            }
            Tool::ExposureUp => {
                self.previews_picture_op(|pane, ui| pane.preview.step_exposure(ui, 1, false));
            }
            Tool::Tone => self.previews_picture_op(|pane, ui| pane.preview.cycle_tonemap(ui)),
            Tool::Beside | Tool::Swipe | Tool::Difference => {
                self.set_status("Open the change of an image, or compare two images in the Explorer, first.", true);
            }
        }
        self.previews_state.focus_pending = true;
    }

    /// Text that code blocks' Copy buttons put aside since the last call, for the host to write to
    /// the clipboard (`c.commands.copy_text(text)`), oldest first.
    #[allow(dead_code)] // called by the host once it flushes the clipboard
    pub(super) fn previews_take_clipboard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.previews_state.clipboard)
    }

    /// Shows the code of the active Markdown tab when only the page is up: for a goto-line or a
    /// search hit that would otherwise land behind the page. Side by side and source are left as
    /// they are.
    pub(super) fn previews_reveal_source(&mut self) {
        let alone = match self.previews_view() {
            View::Markdown { id, .. } => {
                self.previews_state
                    .layouts
                    .get(&id)
                    .map_or(MARKDOWN_OPEN_MODE, PreviewLayout::mode)
                    == PreviewMode::Preview
            }
            _ => false,
        };
        if alone {
            self.previews_set_mode(PreviewMode::Source);
        }
    }

    fn previews_set_mode(&mut self, mode: PreviewMode) {
        self.previews_change_mode(|layout| {
            layout.set_mode(mode);
            mode
        });
    }

    fn previews_change_mode(&mut self, change: impl FnOnce(&mut PreviewLayout) -> PreviewMode) {
        let Some((id, name)) = self
            .editor
            .active_tab()
            .filter(|t| !t.is_diff() && t.path().is_some_and(is_markdown_path))
            .map(|t| (t.id(), t.name().to_owned()))
        else {
            self.set_status("Open a Markdown file to preview it.", true);
            return;
        };
        if self.editor.is_split() {
            self.set_status("Close the split editor to preview Markdown.", true);
            return;
        }
        let layout = self
            .previews_state
            .layouts
            .entry(id)
            .or_insert_with(|| PreviewLayout::new(MARKDOWN_OPEN_MODE));
        let mode = change(layout);
        self.layout_dirty = true;
        // The editor slot is hidden while the page is alone: give it the keyboard back next frame,
        // once it is shown again.
        self.previews_state.focus_pending = mode.shows_editor();
        self.set_status(
            match mode {
                PreviewMode::Source => format!("Source of {name}"),
                PreviewMode::Preview | PreviewMode::SideBySide => format!("Preview of {name}"),
            },
            false,
        );
    }

    fn previews_picture_op(
        &mut self,
        op: impl FnOnce(&mut PicturePane, &mut Ui) -> Option<String>,
    ) {
        let View::Picture(id) = self.previews_view() else {
            self.set_status("Open an image first.", true);
            return;
        };
        let say = self.previews_parts().and_then(|p| {
            let pane = p.state.pictures.get_mut(&id)?;
            op(pane, p.ui)
        });
        if let Some(text) = say {
            self.set_status(text, false);
        }
    }
}

// ----------------------------------------------------------------------------------------------
// Opening links
// ----------------------------------------------------------------------------------------------

/// Only plain `http`, `https` and `mailto` addresses without whitespace, quotes or control
/// characters are handed to the operating system, as a single argv element (no shell parses it).
pub(crate) fn validate_external(target: &str) -> Result<&str, &'static str> {
    let url = target.trim();
    if url.is_empty() || url.len() > MAX_URL_LEN {
        return Err("the link is empty or too long");
    }
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:"))
    {
        return Err("only http, https and mail links are opened");
    }
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '<' | '>' | '`' | '^'))
    {
        return Err("the link contains unsafe characters");
    }
    Ok(url)
}

/// Opens a link with the program that the variable `BROWSER` names, or with the one of the system.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_external_url(target: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};

    let url = validate_external(target).map_err(str::to_owned)?;
    let mut command = if let Some(program) = std::env::var_os("BROWSER").filter(|name| !name.is_empty()) {
        // It may be a script, whose console would flash up.
        let mut c = horizon_tooling::process::hidden(program);
        c.arg(url);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler").arg(url);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("cannot start the program: {err}"))?;
    // Reap the launcher without blocking the UI thread.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn open_external_url(target: &str) -> Result<(), String> {
    validate_external(target).map_err(str::to_owned)?;
    Err("links cannot be opened from this build".to_owned())
}
