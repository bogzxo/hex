//! Hex's own floating windows: Settings (`Ctrl+,`), Keyboard Shortcuts (`Ctrl+K Ctrl+S`), About,
//! What's Changed and the HIDL Reference. Each is a [`FloatingWindow`] frame holding one of the
//! widgets below, mounted on first use and ordered by the window stack (`windows.rs`).

use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::{Vec2, vec2};
use horizon_core::{Color, Rect};
use horizon_graphics::{Font, Image};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::controls::ButtonVariant;
use horizon_ui::{Action, EventCtx, FloatingWindow, Paint, Widget, WidgetId, WindowSize};

use super::HexApp;
use super::shell::{RELEASE_NAME, RELEASE_VERSION};
use super::windows::{Mounted, mount_window};
use crate::bridge::AppAction;
use crate::settings::{SettingsPanel, SettingsPanelTab, save_to};
use crate::theme::AppIconVariant;

const SETTINGS_MIN_W: f32 = 640.0;
const SETTINGS_MIN_H: f32 = 420.0;
const SETTINGS_MAX_W: f32 = 1500.0;
const SETTINGS_MAX_H: f32 = 1000.0;
const ABOUT_H: f32 = 296.0;
const KEYBINDINGS_H: f32 = 580.0;
const RELEASE_H: f32 = 460.0;
const HIDL_REF_H: f32 = 520.0;

/// The footer buttons of the Settings window.
pub(in crate::app) const SETTINGS_FILE_COMMAND: u64 = 0x4845_5801;
pub(in crate::app) const SETTINGS_KEYS_COMMAND: u64 = 0x4845_5802;

/// The windows this module holds, each mounted when it is first opened.
#[derive(Default)]
pub(in crate::app) struct SubwindowsState {
    settings: Option<Mounted>,
    keybindings: Option<Mounted>,
    about: Option<Mounted>,
    whats_changed: Option<Mounted>,
    hidl_ref: Option<Mounted>,
}

// ---- Keyboard Shortcuts 4-column floating subwindow ---------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortCol {
    Command,
    Keybinding,
    When,
    Source,
}

#[derive(Debug, Clone)]
struct KeyRow {
    command: String,
    id: String,
    keybinding: String,
    when: String,
    source: String,
    modified: bool,
}

struct KeybindingsWindow {
    rows: Vec<KeyRow>,
    query: String,
    search_focused: bool,
    recording: Option<usize>,
    sort: SortCol,
    ascending: bool,
    scroll_y: f32,
    hover: Option<Vec2>,
    selected: Option<usize>,
}

impl KeybindingsWindow {
    fn new(rows: Vec<KeyRow>) -> Self {
        Self {
            rows,
            query: String::new(),
            search_focused: true,
            recording: None,
            sort: SortCol::Command,
            ascending: true,
            scroll_y: 0.0,
            hover: None,
            selected: None,
        }
    }

    fn filtered(&self) -> Vec<usize> {
        let q = self.query.trim().to_ascii_lowercase();
        let only_modified = q.contains("@modified");
        let needle = q.replace("@modified", "").trim().to_owned();
        let mut idx: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                if only_modified && !r.modified {
                    return false;
                }
                needle.is_empty()
                    || r.command.to_ascii_lowercase().contains(&needle)
                    || r.id.to_ascii_lowercase().contains(&needle)
                    || r.keybinding.to_ascii_lowercase().contains(&needle)
                    || r.when.to_ascii_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect();
        idx.sort_by(|&a, &b| {
            let ra = &self.rows[a];
            let rb = &self.rows[b];
            let ord = match self.sort {
                SortCol::Command => ra.command.cmp(&rb.command),
                SortCol::Keybinding => ra.keybinding.cmp(&rb.keybinding),
                SortCol::When => ra.when.cmp(&rb.when),
                SortCol::Source => ra.source.cmp(&rb.source),
            };
            if self.ascending { ord } else { ord.reverse() }
        });
        idx
    }

    fn header_rect(bounds: Rect) -> Rect {
        Rect::new(bounds.x + 12.0, bounds.y + 46.0, bounds.width - 24.0, 26.0)
    }

    fn search_rect(bounds: Rect) -> Rect {
        Rect::new(bounds.x + 12.0, bounds.y + 10.0, bounds.width - 130.0, 28.0)
    }

    fn modified_pill_rect(bounds: Rect) -> Rect {
        Rect::new(bounds.right() - 108.0, bounds.y + 10.0, 96.0, 28.0)
    }

    fn col_splits(header: Rect) -> [f32; 4] {
        [
            header.width * 0.42,
            header.width * 0.22,
            header.width * 0.20,
            header.width * 0.16,
        ]
    }
}

impl Widget for KeybindingsWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        let list = self.filtered();
        {
            let search = Self::search_rect(b);
            c.rounded_rect(search, 6.0, t.background);
            c.stroke_rect(
                search,
                6.0,
                1.0,
                if self.search_focused {
                    t.accent
                } else {
                    t.border
                },
            );
            let st = if self.query.is_empty() {
                "Type to search commands, keys, or @modified..."
            } else {
                &self.query
            };
            let sy = search.y + (search.height - ctx.font.line_height(12.0)) * 0.5;
            c.text(
                ctx.font,
                st,
                Vec2::new(search.x + 10.0, sy),
                12.0,
                if self.query.is_empty() {
                    t.muted
                } else {
                    t.text
                },
            );

            // @modified filter pill
            let pill = Self::modified_pill_rect(b);
            let mod_on = self.query.contains("@modified");
            c.rounded_rect(pill, 6.0, if mod_on { t.accent } else { t.elevated });
            let pw = ctx.font.measure("@modified", 11.5).x;
            c.text(
                ctx.font,
                "@modified",
                Vec2::new(
                    pill.x + (pill.width - pw) * 0.5,
                    pill.y + (pill.height - ctx.font.line_height(11.5)) * 0.5,
                ),
                11.5,
                if mod_on { t.on_accent } else { t.text },
            );

            // 4-column header
            let header = Self::header_rect(b);
            c.fill_rect(header, t.background.with_alpha(0.7));
            let widths = Self::col_splits(header);
            let cols = [
                ("Command", SortCol::Command),
                ("Keybinding", SortCol::Keybinding),
                ("When", SortCol::When),
                ("Source", SortCol::Source),
            ];
            let mut cx = header.x + 8.0;
            let hy = header.y + (header.height - ctx.font.line_height(11.5)) * 0.5;
            for (i, (label, col)) in cols.iter().enumerate() {
                let arrow = if self.sort == *col {
                    if self.ascending {
                        " \u{25B2}"
                    } else {
                        " \u{25BC}"
                    }
                } else {
                    ""
                };
                c.text(
                    ctx.font,
                    &format!("{label}{arrow}"),
                    Vec2::new(cx, hy),
                    11.5,
                    t.muted,
                );
                cx += widths[i];
            }
            c.line(
                Vec2::new(header.x, header.bottom()),
                Vec2::new(header.right(), header.bottom()),
                1.0,
                t.border,
            );

            // Rows
            let body = Rect::new(
                header.x,
                header.bottom(),
                header.width,
                (b.bottom() - header.bottom() - 28.0).max(0.0),
            );
            let row_h = 26.0;
            c.clipped(body, |c| {
                for (vi, &ri) in list.iter().enumerate() {
                    let ry = body.y + vi as f32 * row_h - self.scroll_y;
                    if ry + row_h < body.y || ry > body.bottom() {
                        continue;
                    }
                    let rr = Rect::new(body.x, ry, body.width, row_h);
                    let is_sel = self.selected == Some(ri);
                    if is_sel {
                        c.fill_rect(rr, t.selection.with_alpha(0.5));
                    } else if vi % 2 == 1 {
                        c.fill_rect(rr, t.hover.with_alpha(0.35));
                    }
                    let row = &self.rows[ri];
                    let ty = ry + (row_h - ctx.font.line_height(11.5)) * 0.5;
                    let mut x = body.x + 8.0;
                    c.text(ctx.font, &row.command, Vec2::new(x, ty), 11.5, t.text);
                    x += widths[0];
                    let kb = if self.recording == Some(ri) {
                        "Press desired key..."
                    } else {
                        row.keybinding.as_str()
                    };
                    c.text(
                        ctx.font,
                        kb,
                        Vec2::new(x, ty),
                        11.5,
                        if self.recording == Some(ri) {
                            t.accent
                        } else {
                            t.text.with_alpha(0.9)
                        },
                    );
                    x += widths[1];
                    c.text(ctx.font, &row.when, Vec2::new(x, ty), 11.0, t.muted);
                    x += widths[2];
                    c.text(ctx.font, &row.source, Vec2::new(x, ty), 11.0, t.muted);
                }
            });

            // Footer hint
            let foot = format!(
                "{} shortcuts  ·  Alt+K to record key  ·  Esc to close",
                list.len()
            );
            c.text(
                ctx.font,
                &foot,
                Vec2::new(b.x + 14.0, b.bottom() - 22.0),
                11.0,
                t.muted,
            );
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                self.hover = Some(p.position);
                if ctx.bounds.contains(p.position) {
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) => {
                if ctx
                    .bounds
                    .contains(self.hover.unwrap_or(ctx.bounds.center()))
                {
                    let max_scroll = (self.filtered().len() as f32 * 26.0 - 200.0).max(0.0);
                    let dy = if scroll.unit == horizon_input::ScrollUnit::Lines {
                        scroll.delta.y * 34.0
                    } else {
                        scroll.pixels(ctx.bounds.size()).y
                    };
                    self.scroll_y = (self.scroll_y - dy).clamp(0.0, max_scroll);
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(p) if p.button == MouseButton::Left && p.phase == Phase::Down => {
                let position = &p.position;
                if !ctx.bounds.contains(*position) {
                    return;
                }
                let pill = Self::modified_pill_rect(ctx.bounds);
                if pill.contains(*position) {
                    if self.query.contains("@modified") {
                        self.query = self.query.replace("@modified", "").trim().to_owned();
                    } else {
                        self.query = format!("@modified {}", self.query).trim().to_owned();
                    }
                    self.scroll_y = 0.0;
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                let header = Self::header_rect(ctx.bounds);
                if header.contains(*position) {
                    let widths = Self::col_splits(header);
                    let rel = position.x - header.x;
                    let col = if rel < widths[0] {
                        SortCol::Command
                    } else if rel < widths[0] + widths[1] {
                        SortCol::Keybinding
                    } else if rel < widths[0] + widths[1] + widths[2] {
                        SortCol::When
                    } else {
                        SortCol::Source
                    };
                    if self.sort == col {
                        self.ascending = !self.ascending;
                    } else {
                        self.sort = col;
                        self.ascending = true;
                    }
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                let body = Rect::new(
                    header.x,
                    header.bottom(),
                    header.width,
                    (ctx.bounds.bottom() - header.bottom() - 28.0).max(0.0),
                );
                if body.contains(*position) {
                    let vi = ((position.y - body.y + self.scroll_y) / 26.0).floor() as isize;
                    let list = self.filtered();
                    if vi >= 0 && (vi as usize) < list.len() {
                        let ri = list[vi as usize];
                        self.selected = Some(ri);
                        self.search_focused = false;
                    }
                } else if Self::search_rect(ctx.bounds).contains(*position) {
                    self.search_focused = true;
                }
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Text(text) => {
                if self.search_focused && self.recording.is_none() {
                    self.query.push_str(text);
                    self.scroll_y = 0.0;
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key {
                key, down: true, ..
            } => {
                // `Escape` first gives up a key being recorded; otherwise it is the window's.
                if *key == Key::Escape {
                    if self.recording.take().is_some() {
                        ctx.consume();
                        ctx.redraw();
                    }
                    return;
                }
                if event.modifiers.alt && *key == Key::K {
                    if let Some(ri) = self.selected {
                        self.recording = Some(ri);
                        ctx.consume();
                        ctx.redraw();
                        return;
                    }
                }
                if let Some(ri) = self.recording {
                    let mut parts = Vec::new();
                    if event.modifiers.primary() {
                        parts.push("Ctrl");
                    }
                    if event.modifiers.alt {
                        parts.push("Alt");
                    }
                    if event.modifiers.shift {
                        parts.push("Shift");
                    }
                    let key_name = format!("{key:?}");
                    parts.push(&key_name);
                    if let Some(row) = self.rows.get_mut(ri) {
                        row.keybinding = parts.join("+");
                        row.modified = true;
                    }
                    self.recording = None;
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                if self.search_focused && *key == Key::Backspace {
                    self.query.pop();
                    self.scroll_y = 0.0;
                    ctx.consume();
                    ctx.redraw();
                }
            }
            _ => {}
        }
    }
}

// ---- About Hex (440×296 fixed size) -------------------------------------------------------------

struct AboutWindow {
    icon: Option<Image>,
}

impl AboutWindow {
    fn new() -> Self {
        Self {
            icon: AppIconVariant::Stable.decode().ok(),
        }
    }
}

impl Widget for AboutWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        {
            let cx = b.x + b.width * 0.5;
            if let Some(img) = &self.icon {
                let side = 72.0;
                c.image(
                    img,
                    Rect::new(cx - side * 0.5, b.y + 26.0, side, side),
                    Color::WHITE,
                );
            }
            let title = format!("Hex 3  ·  {RELEASE_VERSION} {RELEASE_NAME}");
            let tw = ctx.font.measure(&title, 18.0).x;
            c.text(
                ctx.font,
                &title,
                Vec2::new(cx - tw * 0.5, b.y + 112.0),
                18.0,
                t.text,
            );
            let sub = "Built on Rust Horizon Engine  ·  HIDL v1";
            let sw = ctx.font.measure(sub, 12.5).x;
            c.text(
                ctx.font,
                sub,
                Vec2::new(cx - sw * 0.5, b.y + 144.0),
                12.5,
                t.accent,
            );
            let build = format!(
                "Target: {} / {}  ·  {}",
                std::env::consts::OS,
                std::env::consts::ARCH,
                if cfg!(debug_assertions) {
                    "Debug build"
                } else {
                    "Release build"
                }
            );
            let bw = ctx.font.measure(&build, 11.5).x;
            c.text(
                ctx.font,
                &build,
                Vec2::new(cx - bw * 0.5, b.y + 178.0),
                11.5,
                t.muted,
            );
            let note = "Code editor, visual layout designer, terminal & agent workspace.";
            let nw = ctx.font.measure(note, 11.0).x;
            c.text(
                ctx.font,
                note,
                Vec2::new(cx - nw * 0.5, b.y + 206.0),
                11.0,
                t.muted.with_alpha(0.85),
            );
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if matches!(event.event, InputEvent::Scroll(_)) {
            ctx.consume();
        }
    }
}

// ---- What's Changed / Release Notes -------------------------------------------------------------

const WHATS_CHANGED_NOTES: &[(&str, &str)] = &[
    (
        "Horizon Aero Blue Chrome",
        "Active mode pills, toggles, primary buttons, and Activity Bar indicators align with 4.0.9 Adderall while keeping the orange H brand icon.",
    ),
    (
        "Floating Settings & Tool Windows",
        "Settings (Ctrl+,), Keyboard Shortcuts (Ctrl+K Ctrl+S), About Hex, Release Notes, and HIDL Reference open in draggable, resizable floating windows.",
    ),
    (
        "Appearance Presets & OS Overrides",
        "Save custom Theme + Mode + Material looks, undo the last preset change in one click, and see system accessibility overrides.",
    ),
    (
        "Bottom-Right Liquid Glass Quick Note",
        "Cite the active file and line with clickable jump-back chips, saved globally to quick_note.md.",
    ),
    (
        "In-Compositor Sheets & Animated Toasts",
        "Unsaved close prompts drop smoothly beneath the title bar; toasts slide in, pause on hover, and swipe right to dismiss.",
    ),
];

struct WhatsChangedWindow {}

impl WhatsChangedWindow {
    fn new() -> Self {
        Self {}
    }
}

impl Widget for WhatsChangedWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        {
            let mut y = b.y + 18.0;
            let w = b.width - 40.0;
            for (heading, body) in WHATS_CHANGED_NOTES {
                c.text(ctx.font, heading, Vec2::new(b.x + 20.0, y), 13.5, t.accent);
                y += ctx.font.line_height(13.5) + 4.0;
                for range in ctx.font.wrap(body, 12.0, w) {
                    let line = &body[range];
                    c.text(
                        ctx.font,
                        line,
                        Vec2::new(b.x + 20.0, y),
                        12.0,
                        t.text.with_alpha(0.92),
                    );
                    y += ctx.font.line_height(12.0) + 2.0;
                }
                y += 12.0;
            }
            c.text(
                ctx.font,
                "Esc to close",
                Vec2::new(b.x + 20.0, b.bottom() - 24.0),
                11.0,
                t.muted,
            );
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if matches!(event.event, InputEvent::Scroll(_)) {
            ctx.consume();
        }
    }
}

// ---- HIDL Reference floating subwindow ----------------------------------------------------------

const HIDL_TOPICS: &[(&str, &str)] = &[
    (
        "let name = expr;",
        "Bind a value or configuration table inside a .hor layout or theme file.",
    ),
    (
        "vec(r, g, b, a)",
        "4-component float vector used for colors, sizes, and positions.",
    ),
    (
        "#define NAME",
        "Preprocessor macro guard for conditional layout or shader blocks.",
    ),
    (
        "panel { ... }",
        "Container node with layout direction, padding, gap, and surface fill.",
    ),
    (
        "button { label, action }",
        "Interactive control bound to a command or scene handler.",
    ),
    (
        "syntax { keyword, text, ... }",
        "Editor token color table for shipped and custom themes.",
    ),
    (
        "metrics { corner_radius, row_height }",
        "Chrome geometry tokens applied to Horizon UI widgets.",
    ),
    (
        "anchor / pivot",
        "Normalized placement rules inside a parent layout container.",
    ),
    (
        "include \"path.hor\"",
        "Reuse shared definitions across layouts and themes.",
    ),
];

struct HidlRefWindow {
    query: String,
}

impl HidlRefWindow {
    fn new() -> Self {
        Self {
            query: String::new(),
        }
    }
}

impl Widget for HidlRefWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        {
            let search = Rect::new(b.x + 16.0, b.y + 12.0, b.width - 32.0, 28.0);
            c.rounded_rect(search, 6.0, t.background);
            c.stroke_rect(search, 6.0, 1.0, t.accent.with_alpha(0.7));
            let st = if self.query.is_empty() {
                "Filter HIDL directives, layout nodes, and tokens..."
            } else {
                &self.query
            };
            c.text(
                ctx.font,
                st,
                Vec2::new(
                    search.x + 10.0,
                    search.y + (search.height - ctx.font.line_height(12.0)) * 0.5,
                ),
                12.0,
                if self.query.is_empty() {
                    t.muted
                } else {
                    t.text
                },
            );
            let q = self.query.trim().to_ascii_lowercase();
            let mut y = search.bottom() + 14.0;
            for (syntax, desc) in HIDL_TOPICS {
                if !q.is_empty()
                    && !syntax.to_ascii_lowercase().contains(&q)
                    && !desc.to_ascii_lowercase().contains(&q)
                {
                    continue;
                }
                if y > b.bottom() - 40.0 {
                    break;
                }
                c.text(ctx.font, syntax, Vec2::new(b.x + 18.0, y), 12.5, t.accent);
                y += ctx.font.line_height(12.5) + 2.0;
                c.text(
                    ctx.font,
                    desc,
                    Vec2::new(b.x + 18.0, y),
                    11.5,
                    t.text.with_alpha(0.88),
                );
                y += ctx.font.line_height(11.5) + 12.0;
            }
            c.text(
                ctx.font,
                "Type to filter  ·  Esc to close",
                Vec2::new(b.x + 18.0, b.bottom() - 22.0),
                11.0,
                t.muted,
            );
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::Scroll(_) => ctx.consume(),
            InputEvent::Text(text) => {
                self.query.push_str(text);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key {
                key: Key::Backspace,
                down: true,
                ..
            } => {
                self.query.pop();
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

fn centered_rect(viewport: Vec2, w: f32, h: f32) -> Rect {
    let x = ((viewport.x - w) * 0.5).max(16.0).round();
    let y = ((viewport.y - h) * 0.5).max(40.0).round();
    Rect::new(
        x,
        y,
        w.min(viewport.x - 32.0).max(200.0),
        h.min(viewport.y - 64.0).max(160.0),
    )
}

fn settings_default_rect(viewport: Vec2) -> Rect {
    let w = (viewport.x * 0.72)
        .clamp(SETTINGS_MIN_W, SETTINGS_MAX_W)
        .min((viewport.x - 32.0).max(SETTINGS_MIN_W));
    let h = (viewport.y * 0.78)
        .clamp(SETTINGS_MIN_H, SETTINGS_MAX_H)
        .min((viewport.y - 64.0).max(SETTINGS_MIN_H));
    centered_rect(viewport, w, h)
}

fn mark_whats_changed_seen() {
    let path = PathBuf::from("whats_changed_seen.txt");
    let _ = std::fs::write(path, format!("{RELEASE_VERSION} {RELEASE_NAME}\n"));
}

impl HexApp {
    /// Returns the floating [`SettingsPanel`] widget ID if mounted.
    pub(in crate::app) fn subwindows_settings_widget(&self) -> Option<WidgetId> {
        self.subwindows_state.settings.map(|window| window.body)
    }

    /// Closes the Settings window. `false` when it isn't open.
    pub(in crate::app) fn subwindows_close_settings(&mut self) -> bool {
        let Some(window) = self.subwindows_state.settings else {
            return false;
        };
        if !self.window_is_open(window) {
            return false;
        }
        self.window_hide(window);
        true
    }

    /// Opens the floating Settings subwindow at the setting `key`.
    pub(in crate::app) fn subwindows_open_setting(&mut self, key: &str) {
        self.subwindows_open_settings();
        if let Some(panel) = self
            .subwindows_settings_widget()
            .and_then(|id| self.ui.get_mut::<SettingsPanel>(id))
        {
            panel.set_tab(SettingsPanelTab::Preferences);
            panel.settings_page_mut().reveal(key);
        }
    }

    /// Opens the floating Settings subwindow (`Ctrl+,` / gear icon).
    pub(in crate::app) fn subwindows_open_settings(&mut self) {
        let window = match self.subwindows_state.settings {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("Settings")
                    .with_icon("settings_gear")
                    .with_size(WindowSize::Large)
                    .with_body_padding(0.0)
                    .with_resizable(vec2(SETTINGS_MIN_W, SETTINGS_MIN_H))
                    .with_footer_button(
                        "Open settings.hor",
                        ButtonVariant::Ghost,
                        SETTINGS_FILE_COMMAND,
                    )
                    .with_footer_button(
                        "Keyboard Shortcuts",
                        ButtonVariant::Ghost,
                        SETTINGS_KEYS_COMMAND,
                    );
                let panel =
                    SettingsPanel::new(Rc::clone(&self.settings), Rc::clone(&self.keybindings));
                let window = mount_window(&mut self.ui, frame, panel);
                // The first time it takes its share of the screen; after that it is where the
                // reader left it.
                let viewport = self.subwindows_viewport();
                if let Some(frame) = self.ui.get_mut::<FloatingWindow>(window.frame) {
                    frame.place(settings_default_rect(viewport));
                }
                self.subwindows_state.settings = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    fn subwindows_viewport(&self) -> Vec2 {
        if self.last_viewport.x > 0.0 {
            self.last_viewport
        } else {
            vec2(1440.0, 900.0)
        }
    }

    /// Opens the floating Keyboard Shortcuts subwindow (`Ctrl+K Ctrl+S`).
    pub(in crate::app) fn subwindows_open_keybindings(&mut self) {
        let rows: Vec<KeyRow> = self
            .commands
            .iter()
            .map(|cmd| {
                let kb = self.keybindings.borrow();
                let binding = kb
                    .shortcut_of(cmd.id)
                    .map(|s| s.to_owned())
                    .unwrap_or_else(|| cmd.shortcut.to_owned());
                let modified = kb
                    .original_of(cmd.label)
                    .is_some_and(|orig| orig != binding.as_str());
                KeyRow {
                    command: cmd.label.to_owned(),
                    id: cmd.id.to_owned(),
                    keybinding: binding,
                    when: String::new(),
                    source: if modified { "User" } else { "Default" }.to_owned(),
                    modified,
                }
            })
            .collect();
        let window = match self.subwindows_state.keybindings {
            Some(window) => {
                if let Some(table) = self.ui.get_mut::<KeybindingsWindow>(window.body) {
                    table.rows = rows;
                }
                window
            }
            None => {
                let frame = FloatingWindow::new("Keyboard Shortcuts")
                    .with_icon("keyboard")
                    .with_size(WindowSize::Large)
                    .with_height(KEYBINDINGS_H)
                    .with_body_padding(0.0)
                    .with_resizable(vec2(560.0, 340.0));
                let window = mount_window(&mut self.ui, frame, KeybindingsWindow::new(rows));
                self.subwindows_state.keybindings = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    /// Opens the About Hex window.
    pub(in crate::app) fn subwindows_open_about(&mut self) {
        let window = match self.subwindows_state.about {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("About Hex")
                    .with_icon("info")
                    .with_size(WindowSize::Small)
                    .with_height(ABOUT_H)
                    .with_body_padding(0.0);
                let window = mount_window(&mut self.ui, frame, AboutWindow::new());
                self.subwindows_state.about = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    /// Opens the 4.0.9 Adderall Release Notes / What's Changed subwindow.
    pub(in crate::app) fn subwindows_open_whats_changed(&mut self) {
        mark_whats_changed_seen();
        let window = match self.subwindows_state.whats_changed {
            Some(window) => window,
            None => {
                let title = format!("What's New in Hex {RELEASE_VERSION} {RELEASE_NAME}");
                let frame = FloatingWindow::new(title)
                    .with_icon("history")
                    .with_size(WindowSize::Small)
                    .with_height(RELEASE_H)
                    .with_body_padding(0.0)
                    .with_resizable(vec2(420.0, 300.0));
                let window = mount_window(&mut self.ui, frame, WhatsChangedWindow::new());
                self.subwindows_state.whats_changed = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    /// Opens the searchable HIDL v1 Reference subwindow.
    pub(in crate::app) fn subwindows_open_hidl_reference(&mut self) {
        let window = match self.subwindows_state.hidl_ref {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("HIDL v1 Reference")
                    .with_icon("book")
                    .with_size(WindowSize::Medium)
                    .with_height(HIDL_REF_H)
                    .with_body_padding(0.0)
                    .with_resizable(vec2(460.0, 320.0));
                let window = mount_window(&mut self.ui, frame, HidlRefWindow::new());
                self.subwindows_state.hidl_ref = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    /// The footer buttons of the Settings window.
    pub(in crate::app) fn subwindows_handle_ui_action(
        &mut self,
        widget: WidgetId,
        action: &Action,
    ) -> bool {
        if self.subwindows_state.settings.map(|window| window.frame) != Some(widget) {
            return false;
        }
        match action {
            Action::Command(SETTINGS_FILE_COMMAND) => {
                self.queue
                    .push(AppAction::RunCommand("settings.open_file".to_owned()));
                true
            }
            Action::Command(SETTINGS_KEYS_COMMAND) => {
                self.subwindows_open_keybindings();
                true
            }
            _ => false,
        }
    }

    /// Opens the user's settings as text. Without a file there is nothing in it yet that differs from the usual.
    fn subwindows_open_settings_file(&mut self) {
        let Some(path) = self.settings.borrow().file_path().map(Path::to_path_buf) else {
            return;
        };
        if !path.exists() {
            let saved = self.session_state.storage.clone().map(|storage| save_to(storage.as_ref(), &path, &self.settings.borrow()));
            if let Some(Err(error)) = saved {
                self.set_status(format!("The settings can't be opened: {error}"), true);
                return;
            }
        }
        self.queue.push(AppAction::OpenFile(path));
    }

    /// Handles subwindow commands from menus, palette, or Welcome footer links.
    pub(in crate::app) fn subwindows_run_command(&mut self, id: &str) -> bool {
        match id {
            "settings.open" | "workbench.action.openSettings" => {
                self.subwindows_open_settings();
            }
            "settings.open_file" => self.subwindows_open_settings_file(),
            "keybindings.open" | "workbench.action.openGlobalKeybindings" => {
                self.subwindows_open_keybindings();
            }
            "help.about" => self.subwindows_open_about(),
            "help.whats_changed" | "help.release_notes" => self.subwindows_open_whats_changed(),
            // `help.hidl` is what the Help menu and the Welcome footer send.
            "help.hidl" | "help.hidl_reference" | "help.language_reference" => {
                self.subwindows_open_hidl_reference();
            }
            _ => return false,
        }
        true
    }
}
