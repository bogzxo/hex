//! `HidlProjectConfigWindow` (`900×640` draggable/resizable floating subwindow) — Visual editor
//! for `project.hor` with a `190px` left navigation rail, live `Open project.hor Source` (`{ }`)
//! button, interactive capability toggles, typing/execution radio cards, window defaults, and
//! live serialized `project.hor` preview.

use std::cell::Cell;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::motion::ScrollEase;
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

use super::model::{ExecutionProfile, HidlProjectManifest, TypingMode, edit_project_hor, serialize_project_hor};

pub const CONFIG_WIDTH: f32 = 900.0;
pub const CONFIG_HEIGHT: f32 = 640.0;
const RAIL_W: f32 = 190.0;

const SECTIONS: &[&str] = &[
    "General & Identity",
    "Typing & Execution",
    "Capabilities & Sandbox",
    "Window & Horizon.UI",
    "Assets & Localization",
    "Dependencies & Preview",
];

/// Events emitted by [`HidlProjectConfigWindow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigEvent {
    Close,
    OpenSource,
    Save,
}

/// Visual `project.hor` editor window.
pub struct HidlProjectConfigWindow {
    pub manifest: HidlProjectManifest,
    pub section: usize,
    pub dirty: bool,
    /// The text of the file, if there is one, and what stood in it.
    source: Option<String>,
    opened: HidlProjectManifest,
    hover: Option<Vec2>,
    last_bounds: Cell<Rect>,
    preview_scroll: f32,
    preview_scroll_ease: ScrollEase,
    events: Vec<ConfigEvent>,
}

impl Default for HidlProjectConfigWindow {
    fn default() -> Self {
        Self::new(None, HidlProjectManifest::default())
    }
}

impl HidlProjectConfigWindow {
    #[must_use]
    pub fn new(source: Option<String>, manifest: HidlProjectManifest) -> Self {
        Self {
            source,
            opened: manifest.clone(),
            manifest,
            section: 0,
            dirty: false,
            hover: None,
            last_bounds: Cell::new(Rect::ZERO),
            preview_scroll: 0.0,
            preview_scroll_ease: ScrollEase::new(),
            events: Vec::new(),
        }
    }

    pub fn set_manifest(&mut self, source: Option<String>, manifest: HidlProjectManifest) {
        self.source = source;
        self.opened = manifest.clone();
        self.manifest = manifest;
        self.dirty = false;
    }

    /// `source` with what was changed here, or a new file if there is none.
    pub fn text_from(&self, source: Option<&str>) -> Result<String, String> {
        match source {
            Some(source) => edit_project_hor(source, &self.opened, &self.manifest),
            None => Ok(serialize_project_hor(&self.manifest)),
        }
    }

    fn preview(&self) -> String {
        self.text_from(self.source.as_deref()).unwrap_or_else(|error| format!("// This file can't be changed here, {error}."))
    }

    pub fn take_events(&mut self) -> Vec<ConfigEvent> {
        std::mem::take(&mut self.events)
    }

    fn source_rect(b: Rect) -> Rect {
        Rect::new(b.x + 10.0, b.bottom() - 46.0, RAIL_W - 20.0, 32.0)
    }

    fn save_rect(b: Rect) -> Rect {
        Rect::new(b.right() - 20.0 - 128.0, b.bottom() - 46.0, 128.0, 32.0)
    }

    fn rail_item_rect(b: Rect, idx: usize) -> Rect {
        Rect::new(
            b.x + 10.0,
            b.y + 14.0 + idx as f32 * 36.0,
            RAIL_W - 20.0,
            30.0,
        )
    }
}

impl HidlProjectConfigWindow {
    fn paint_body(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        let f = Font::ui();
        let fs = f.semibold();
        let mono = Font::mono();
        let hairline = t.hairline();

        // Left 190px navigation rail
        c.fill_rect(
            Rect::new(b.x, b.y, RAIL_W, b.height),
            t.background.with_alpha(0.55),
        );
        c.fill_rect(Rect::new(b.x + RAIL_W, b.y, 1.0, b.height), hairline);
        let sr = Self::source_rect(b);
        c.rounded_rect(sr, 6.0, t.surface);
        c.stroke_rect(sr, 6.0, 1.0, hairline);
        let sw = f.measure("{}  Open project.hor", 11.5).x;
        c.text(
            &f,
            "{}  Open project.hor",
            Vec2::new(
                sr.x + (sr.width - sw) * 0.5,
                sr.y + (sr.height - f.line_height(11.5)) * 0.5,
            ),
            11.5,
            t.text,
        );

        for (i, &label) in SECTIONS.iter().enumerate() {
            let rr = Self::rail_item_rect(b, i);
            let sel = self.section == i;
            if sel {
                c.rounded_rect(rr, 6.0, t.accent.with_alpha(0.16));
            }
            c.text(
                if sel { &fs } else { &f },
                label,
                Vec2::new(rr.x + 12.0, rr.y + 7.0),
                12.0,
                if sel { t.accent } else { t.muted },
            );
        }

        // Body content
        let cx = b.x + RAIL_W + 24.0;
        let cw = b.width - RAIL_W - 48.0;
        let mut y = b.y + 20.0;
        c.text(&fs, SECTIONS[self.section], Vec2::new(cx, y), 15.0, t.text);
        y += 30.0;

        let m = &self.manifest;
        match self.section {
            0 => {
                let rows = [
                    ("Package Name", m.name.as_str()),
                    ("Version", m.version.as_str()),
                    ("Entry File", m.entry.as_str()),
                    ("Root Namespace", m.namespace.as_str()),
                    ("Authors", m.authors.as_str()),
                    ("Icon Path", m.icon.as_str()),
                ];
                for (k, v) in rows {
                    c.text(&f, k, Vec2::new(cx, y), 12.0, t.muted);
                    let box_r = Rect::new(cx + 160.0, y - 4.0, (cw - 160.0).max(160.0), 28.0);
                    c.rounded_rect(box_r, 6.0, t.background);
                    c.stroke_rect(box_r, 6.0, 1.0, hairline);
                    c.text(
                        &f,
                        if v.is_empty() { "—" } else { v },
                        Vec2::new(box_r.x + 10.0, box_r.y + 6.0),
                        12.0,
                        t.text,
                    );
                    y += 42.0;
                }
            }
            1 => {
                c.text(&f, "Typing Mode", Vec2::new(cx, y), 12.0, t.muted);
                y += 22.0;
                for mode in TypingMode::ALL {
                    let card = Rect::new(cx, y, cw, 54.0);
                    let on = m.typing == mode;
                    c.rounded_rect(
                        card,
                        8.0,
                        if on {
                            t.accent.with_alpha(0.14)
                        } else {
                            t.background
                        },
                    );
                    c.stroke_rect(card, 8.0, 1.0, if on { t.accent } else { hairline });
                    c.text(
                        &fs,
                        mode.label(),
                        Vec2::new(card.x + 16.0, card.y + 10.0),
                        12.5,
                        if on { t.accent } else { t.text },
                    );
                    c.text(
                        &f,
                        mode.description(),
                        Vec2::new(card.x + 16.0, card.y + 30.0),
                        11.0,
                        t.muted,
                    );
                    y += 64.0;
                }
                y += 10.0;
                c.text(&f, "Execution Profile", Vec2::new(cx, y), 12.0, t.muted);
                y += 22.0;
                for prof in ExecutionProfile::ALL {
                    let card = Rect::new(cx, y, cw, 38.0);
                    let on = m.profile == prof;
                    c.rounded_rect(
                        card,
                        8.0,
                        if on {
                            t.accent.with_alpha(0.14)
                        } else {
                            t.background
                        },
                    );
                    c.stroke_rect(card, 8.0, 1.0, if on { t.accent } else { hairline });
                    c.text(
                        &f,
                        prof.label(),
                        Vec2::new(card.x + 16.0, card.y + 10.0),
                        12.0,
                        if on { t.accent } else { t.text },
                    );
                    y += 46.0;
                }
                c.text(
                    &f,
                    &format!(
                        "Timeline Snapshot Ticks: {}   ·   Digest Every: {} tick(s)",
                        m.timeline_ticks, m.digest_every
                    ),
                    Vec2::new(cx, y + 6.0),
                    11.5,
                    t.muted,
                );
            }
            2 => {
                let caps = [
                    ("std/core (pure builtins & math)", m.capabilities.std_core),
                    ("std/sys.fs read access", m.capabilities.std_sys_fs_read),
                    ("std/sys.fs write access", m.capabilities.std_sys_fs_write),
                    ("std/sys.time (clock & timers)", m.capabilities.std_sys_time),
                    (
                        "std/sys.log (structured logging)",
                        m.capabilities.std_sys_log,
                    ),
                    (
                        "Horizon.UI desktop windowing",
                        m.capabilities.horizon_ui_window,
                    ),
                ];
                for (label, on) in caps {
                    let row = Rect::new(cx, y, cw, 38.0);
                    c.rounded_rect(row, 8.0, t.background);
                    c.stroke_rect(row, 8.0, 1.0, hairline);
                    c.text(
                        &f,
                        label,
                        Vec2::new(row.x + 16.0, row.y + 10.0),
                        12.0,
                        t.text,
                    );
                    let pill = Rect::new(row.right() - 56.0, row.y + 8.0, 42.0, 22.0);
                    c.rounded_rect(pill, 11.0, if on { t.accent } else { t.elevated });
                    let knob_x = if on {
                        pill.right() - 19.0
                    } else {
                        pill.x + 3.0
                    };
                    c.rounded_rect(
                        Rect::new(knob_x, pill.y + 3.0, 16.0, 16.0),
                        8.0,
                        if on { t.on_accent } else { t.text },
                    );
                    y += 46.0;
                }
                let seed_text = m
                    .capabilities
                    .deterministic_rng_seed
                    .map_or_else(|| "Disabled".to_owned(), |s| s.to_string());
                c.text(
                    &f,
                    &format!("Deterministic RNG Seed: {seed_text}"),
                    Vec2::new(cx, y + 10.0),
                    12.0,
                    t.muted,
                );
            }
            3 => {
                let rows = [
                    ("Window Title", m.window.title.clone()),
                    (
                        "Initial Size",
                        format!("{} × {}", m.window.width, m.window.height),
                    ),
                    (
                        "Resizable",
                        if m.window.resizable { "Yes" } else { "No" }.to_owned(),
                    ),
                    (
                        "Dark Chrome",
                        if m.window.dark_chrome { "Yes" } else { "No" }.to_owned(),
                    ),
                    ("Default Theme", m.theme.clone()),
                ];
                for (k, v) in rows {
                    c.text(&f, k, Vec2::new(cx, y), 12.0, t.muted);
                    c.text(&f, &v, Vec2::new(cx + 160.0, y), 12.5, t.text);
                    y += 36.0;
                }
            }
            4 => {
                c.text(&f, "Asset Globs", Vec2::new(cx, y), 12.0, t.muted);
                c.text(&f, &m.asset_globs, Vec2::new(cx + 140.0, y), 12.5, t.text);
                y += 38.0;
                c.text(
                    &f,
                    "Locale ($locale) Globs",
                    Vec2::new(cx, y),
                    12.0,
                    t.muted,
                );
                c.text(&f, &m.locale_globs, Vec2::new(cx + 140.0, y), 12.5, t.text);
            }
            _ => {
                let preview = self.preview();
                let box_r = Rect::new(cx, y, cw, (b.bottom() - y - 68.0).max(120.0));
                c.rounded_rect(box_r, 8.0, t.background);
                c.stroke_rect(box_r, 8.0, 1.0, hairline);
                let line_h = mono.line_height(11.0) + 1.0;
                c.clipped(box_r, |c| {
                    let mut py = box_r.y + 12.0 - self.preview_scroll;
                    for line in preview.lines() {
                        if py > box_r.bottom() - 8.0 {
                            break;
                        }
                        if py + line_h >= box_r.y {
                            c.text(
                                &mono,
                                line,
                                Vec2::new(box_r.x + 14.0, py),
                                11.0,
                                t.text.with_alpha(0.9),
                            );
                        }
                        py += line_h;
                    }
                });
            }
        }

        // Footer Save button
        c.fill_rect(
            Rect::new(b.x + RAIL_W, b.bottom() - 58.0, b.width - RAIL_W, 1.0),
            hairline,
        );
        let status = if self.dirty {
            "Unsaved changes"
        } else {
            "Synced with project.hor"
        };
        c.text(
            &f,
            status,
            Vec2::new(cx, b.bottom() - 36.0),
            11.5,
            if self.dirty { t.accent } else { t.muted },
        );
        let save_r = Self::save_rect(b);
        c.rounded_rect(save_r, 6.0, t.accent);
        let sw = f.measure("Save project.hor", 12.0).x;
        c.text(
            &f,
            "Save project.hor",
            Vec2::new(
                (save_r.x + (save_r.width - sw) * 0.5).round(),
                (save_r.y + (save_r.height - f.line_height(12.0)) * 0.5).round(),
            ),
            12.0,
            t.on_accent,
        );
    }
}

impl Widget for HidlProjectConfigWindow {
    fn accepts_scroll(&self) -> bool {
        true
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        let bounds = self.last_bounds.get();
        let b = bounds;
        if !b.contains(point) {
            return None;
        }
        let mut hot = Self::source_rect(b).contains(point)
            || Self::save_rect(b).contains(point)
            || (0..SECTIONS.len()).any(|i| Self::rail_item_rect(b, i).contains(point));
        // Same geometry as the click handling below.
        let cx = b.x + RAIL_W + 24.0;
        let cw = b.width - RAIL_W - 48.0;
        let mut y = b.y + 50.0;
        if self.section == 1 {
            y += 22.0;
            for _ in TypingMode::ALL {
                hot |= Rect::new(cx, y, cw, 54.0).contains(point);
                y += 64.0;
            }
            y += 32.0;
            for _ in ExecutionProfile::ALL {
                hot |= Rect::new(cx, y, cw, 38.0).contains(point);
                y += 46.0;
            }
        } else if self.section == 2 {
            for _ in 0..6 {
                hot |= Rect::new(cx, y, cw, 38.0).contains(point);
                y += 46.0;
            }
        }
        hot.then_some(Cursor::Pointer)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let mut redraw = false;
        let next = self.preview_scroll_ease.step(self.preview_scroll, dt, 1.0);
        if (next - self.preview_scroll).abs() > 0.01 {
            self.preview_scroll = next;
            redraw = true;
        }
        if self.preview_scroll_ease.take_needs_frame() {
            redraw = true;
        }
        if redraw {
            ctx.redraw();
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.last_bounds.set(ctx.bounds);
        self.paint_body(ctx);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let b = self.last_bounds.get();
        match &event.event {
            InputEvent::Pointer(ptr) => match ptr.phase {
                Phase::Move => {
                    // Redraw when moving inside the window or when leaving it so hover fills clear
                    // without causing per-pixel redraws while idle outside the window.
                    let prev_in = self.hover.is_some_and(|p| b.contains(p));
                    let next_in = b.contains(ptr.position);
                    self.hover = Some(ptr.position);
                    if prev_in || next_in {
                        ctx.redraw();
                    }
                }
                Phase::Down if ptr.button == MouseButton::Left => {
                    let position = ptr.position;
                    if !b.contains(position) {
                        return;
                    }
                    if Self::source_rect(b).contains(position) {
                        self.events.push(ConfigEvent::OpenSource);
                    } else if Self::save_rect(b).contains(position) {
                        self.events.push(ConfigEvent::Save);
                    } else {
                        for i in 0..SECTIONS.len() {
                            if Self::rail_item_rect(b, i).contains(position) {
                                self.section = i;
                            }
                        }
                        // Interactive toggles on Typing & Execution and Capabilities tabs.
                        let cx = b.x + RAIL_W + 24.0;
                        let cw = b.width - RAIL_W - 48.0;
                        let mut y = b.y + 50.0;
                        if self.section == 1 {
                            y += 22.0;
                            for mode in TypingMode::ALL {
                                if Rect::new(cx, y, cw, 54.0).contains(position) {
                                    self.manifest.typing = mode;
                                    self.dirty = true;
                                }
                                y += 64.0;
                            }
                            y += 32.0;
                            for prof in ExecutionProfile::ALL {
                                if Rect::new(cx, y, cw, 38.0).contains(position) {
                                    self.manifest.profile = prof;
                                    self.dirty = true;
                                }
                                y += 46.0;
                            }
                        } else if self.section == 2 {
                            for idx in 0..6 {
                                if Rect::new(cx, y, cw, 38.0).contains(position) {
                                    let caps = &mut self.manifest.capabilities;
                                    match idx {
                                        0 => caps.std_core = !caps.std_core,
                                        1 => caps.std_sys_fs_read = !caps.std_sys_fs_read,
                                        2 => caps.std_sys_fs_write = !caps.std_sys_fs_write,
                                        3 => caps.std_sys_time = !caps.std_sys_time,
                                        4 => caps.std_sys_log = !caps.std_sys_log,
                                        _ => caps.horizon_ui_window = !caps.horizon_ui_window,
                                    }
                                    self.dirty = true;
                                }
                                y += 46.0;
                            }
                        }
                    }
                    ctx.consume();
                    ctx.redraw();
                }
                _ => {}
            },
            InputEvent::Scroll(scroll) if b.contains(event.mouse) => {
                if self.section == 5 {
                    let delta = scroll.pixels(Vec2::new(b.width, b.height));
                    let preview = self.preview();
                    let line_h = Font::mono().line_height(11.0) + 1.0;
                    let content_h = preview.lines().count() as f32 * line_h + 24.0;
                    let view_h = (b.bottom() - (b.y + 50.0) - 68.0).max(120.0);
                    let max_scroll = (content_h - view_h).max(0.0);
                    if scroll.unit == horizon_input::ScrollUnit::Lines {
                        self.preview_scroll_ease
                            .wheel(self.preview_scroll, -delta.y, max_scroll);
                        ctx.request_smooth();
                    } else {
                        self.preview_scroll =
                            (self.preview_scroll - delta.y).clamp(0.0, max_scroll);
                        self.preview_scroll_ease.stop();
                    }
                    ctx.redraw();
                }
                ctx.consume();
            }
            _ => {}
        }
    }
}
