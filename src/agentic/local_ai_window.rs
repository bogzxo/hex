//! Floating `Local AI` (`llama.cpp`) manager subwindow (`960×680`, matching C# `LocalAiController.Window.cs`).
//!
//! Draggable, resizable floating subwindow with:
//! * `36px` titlebar (`Local AI` + `×` close button)
//! * `Simple | Advanced` segmented switch
//! * Left navigation (`Overview`, `Engine`, `Models`, `Logs`) in Advanced mode
//! * `llama-server` and `.gguf` model picker buttons + actionable missing-model notice
//! * Context length and GPU layers interactive sliders
//! * Start / Stop server button
//! * Live server log tail view.

use std::cell::{Cell, RefCell};

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

/// The strip above the pages that holds the Simple | Advanced switch.
const SWITCH_H: f32 = 40.0;
const NAV_W: f32 = 176.0;
const PAD: f32 = 18.0;
const FONT_PX: f32 = 13.0;
const SMALL_PX: f32 = 12.0;
const BTN_H: f32 = 30.0;

fn on_accent_fg(theme: &horizon_ui::Theme) -> Color {
    let a = theme.accent;
    let lum = 0.299 * a.r + 0.587 * a.g + 0.114 * a.b;
    let o = theme.on_accent;
    let olum = 0.299 * o.r + 0.587 * o.g + 0.114 * o.b;
    if (lum - olum).abs() < 0.25 {
        if lum > 0.55 {
            theme.background
        } else {
            Color::WHITE
        }
    } else {
        o
    }
}

const CTX_MIN: u32 = 2048;
const CTX_MAX: u32 = 65536;
const GPU_MAX: u32 = 99;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LocalAiPage {
    #[default]
    Overview,
    Engine,
    Models,
    Logs,
}

impl LocalAiPage {
    const ALL: [Self; 4] = [Self::Overview, Self::Engine, Self::Models, Self::Logs];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Engine => "Engine",
            Self::Models => "Models",
            Self::Logs => "Logs",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalAiEvent {
    BrowseServer,
    BrowseModel,
    ToggleServer(bool),
    SetContext(u32),
    SetGpuLayers(u32),
    RefreshStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalAiSnapshot {
    pub server_path: String,
    pub model_path: String,
    pub port: u16,
    pub context_len: u32,
    pub gpu_layers: u32,
    pub offload: String,
    pub running: bool,
    pub status_line: String,
    pub issue: Option<String>,
    pub logs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    ModeSimple,
    ModeAdvanced,
    Nav(LocalAiPage),
    BrowseServer,
    BrowseModel,
    ToggleServer,
    Refresh,
    ContextSlider,
    GpuSlider,
}

/// Draggable, resizable floating `Local AI` (`llama.cpp`) subwindow.
pub struct LocalAiWindow {
    snap: LocalAiSnapshot,
    icon_font: Option<Font>,
    events: Vec<LocalAiEvent>,
    advanced: bool,
    page: LocalAiPage,
    hover: Option<Hit>,
    hits: RefCell<Vec<(Rect, Hit)>>,
    last_bounds: Cell<Rect>,
    ctx_slider_rect: Cell<Rect>,
    gpu_slider_rect: Cell<Rect>,
    dragging_slider: Option<Hit>,
}

impl Default for LocalAiWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalAiWindow {
    pub fn new() -> Self {
        Self {
            snap: LocalAiSnapshot::default(),
            icon_font: None,
            events: Vec::new(),
            advanced: false,
            page: LocalAiPage::Overview,
            hover: None,
            hits: RefCell::new(Vec::new()),
            last_bounds: Cell::new(Rect::ZERO),
            ctx_slider_rect: Cell::new(Rect::ZERO),
            gpu_slider_rect: Cell::new(Rect::ZERO),
            dragging_slider: None,
        }
    }

    pub fn set_icon_font(&mut self, font: Font) {
        self.icon_font = Some(font);
    }

    pub fn set_snapshot(&mut self, snap: LocalAiSnapshot) {
        self.snap = snap;
    }

    pub fn take_events(&mut self) -> Vec<LocalAiEvent> {
        std::mem::take(&mut self.events)
    }

    fn draw_button(
        &self,
        ctx: &mut Paint<'_>,
        rect: Rect,
        label: &str,
        primary: bool,
        hit: Hit,
        hits: &mut Vec<(Rect, Hit)>,
    ) {
        let t = ctx.theme;
        let hovered = self.hover == Some(hit);
        let accent_fg = on_accent_fg(t);
        let bg = if primary {
            if hovered {
                t.accent.lerp(accent_fg, 0.14)
            } else {
                t.accent
            }
        } else if hovered {
            t.hover
        } else {
            t.elevated
        };
        ctx.canvas.rounded_rect(rect, 6.0, bg);
        if !primary {
            ctx.canvas.stroke_rect(rect, 6.0, 1.0, t.border);
        }
        let fg = if primary { accent_fg } else { t.text };
        let label_px = FONT_PX - 0.5;
        let tw = ctx.font.measure(label, label_px).x;
        ctx.canvas.text(
            ctx.font,
            label,
            Vec2::new(
                (rect.x + (rect.width - tw) * 0.5).round(),
                (rect.y + (rect.height - ctx.font.line_height(label_px)) * 0.5).round(),
            ),
            label_px,
            fg,
        );
        hits.push((rect, hit));
    }

    fn draw_slider(
        &self,
        ctx: &mut Paint<'_>,
        rect: Rect,
        label: &str,
        value_text: &str,
        fraction: f32,
        hit: Hit,
        hits: &mut Vec<(Rect, Hit)>,
    ) {
        let t = ctx.theme;
        ctx.canvas.text(
            ctx.font,
            label,
            Vec2::new(rect.x, rect.y - 20.0),
            SMALL_PX,
            t.muted,
        );
        let vw = ctx.font.measure(value_text, SMALL_PX).x;
        ctx.canvas.text(
            ctx.font,
            value_text,
            Vec2::new(rect.x + rect.width - vw, rect.y - 20.0),
            SMALL_PX,
            t.text,
        );
        let track = Rect::new(rect.x, rect.y + 7.0, rect.width, 6.0);
        ctx.canvas
            .rounded_rect(track, 3.0, t.border.with_alpha(0.75));
        let f = fraction.clamp(0.0, 1.0);
        if f > 0.0 {
            ctx.canvas.rounded_rect(
                Rect::new(track.x, track.y, track.width * f, track.height),
                3.0,
                t.accent,
            );
        }
        ctx.canvas.circle(
            Vec2::new(track.x + track.width * f, track.y + 3.0),
            7.0,
            on_accent_fg(t),
        );
        hits.push((rect, hit));
    }

    fn update_slider(&mut self, which: Hit, x: f32) {
        match which {
            Hit::ContextSlider => {
                let r = self.ctx_slider_rect.get();
                if r.width > 1.0 {
                    let t = ((x - r.x) / r.width).clamp(0.0, 1.0);
                    let raw = CTX_MIN as f32 + t * (CTX_MAX - CTX_MIN) as f32;
                    let snapped = ((raw / 1024.0).round() as u32 * 1024).clamp(CTX_MIN, CTX_MAX);
                    if snapped != self.snap.context_len {
                        self.snap.context_len = snapped;
                        self.events.push(LocalAiEvent::SetContext(snapped));
                    }
                }
            }
            Hit::GpuSlider => {
                let r = self.gpu_slider_rect.get();
                if r.width > 1.0 {
                    let t = ((x - r.x) / r.width).clamp(0.0, 1.0);
                    let layers = (t * GPU_MAX as f32).round() as u32;
                    if layers != self.snap.gpu_layers {
                        self.snap.gpu_layers = layers;
                        self.events.push(LocalAiEvent::SetGpuLayers(layers));
                    }
                }
            }
            _ => {}
        }
    }

    fn hit_at(&self, p: Vec2) -> Option<Hit> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(_, h)| *h)
    }
}

impl LocalAiWindow {
    fn paint_window(&self, ctx: &mut Paint<'_>) {
        let win = ctx.bounds;
        self.last_bounds.set(win);
        let mut hits = Vec::new();

        let t = *ctx.theme;
        let seg_r = Rect::new(win.right() - PAD - 152.0, win.y + 7.0, 152.0, 26.0);

        // Simple | Advanced segmented switch
        ctx.canvas.rounded_rect(seg_r, 6.0, t.background);
        ctx.canvas.stroke_rect(seg_r, 6.0, 1.0, t.border);
        let simple_r = Rect::new(seg_r.x + 2.0, seg_r.y + 2.0, 73.0, 22.0);
        let adv_r = Rect::new(seg_r.x + 77.0, seg_r.y + 2.0, 73.0, 22.0);
        let accent_fg = on_accent_fg(&t);
        for (r, label, active, hit) in [
            (simple_r, "Simple", !self.advanced, Hit::ModeSimple),
            (adv_r, "Advanced", self.advanced, Hit::ModeAdvanced),
        ] {
            if active {
                ctx.canvas.rounded_rect(r, 4.0, t.accent);
            }
            let tw = ctx.font.measure(label, SMALL_PX).x;
            ctx.canvas.text(
                ctx.font,
                label,
                Vec2::new(
                    (r.x + (r.width - tw) * 0.5).round(),
                    (r.y + (r.height - ctx.font.line_height(SMALL_PX)) * 0.5).round(),
                ),
                SMALL_PX,
                if active { accent_fg } else { t.muted },
            );
            hits.push((r, hit));
        }

        let body_y = win.y + SWITCH_H;
        let mut content_x = win.x + PAD;
        let mut content_w = win.width - PAD * 2.0;

        // Left nav in Advanced mode
        if self.advanced {
            let nav = Rect::new(win.x + 1.0, body_y, NAV_W, win.height - SWITCH_H - 1.0);
            ctx.canvas.fill_rect(nav, t.background);
            ctx.canvas.fill_rect(
                Rect::new(nav.x + nav.width - 1.0, nav.y, 1.0, nav.height),
                t.border,
            );
            let mut ny = body_y + 14.0;
            for p in LocalAiPage::ALL {
                let item = Rect::new(nav.x + 10.0, ny, nav.width - 20.0, 30.0);
                let active = self.page == p;
                if active {
                    ctx.canvas
                        .rounded_rect(item, 6.0, t.accent.with_alpha(0.20));
                } else if self.hover == Some(Hit::Nav(p)) {
                    ctx.canvas.rounded_rect(item, 6.0, t.text.with_alpha(0.05));
                }
                ctx.canvas.text(
                    ctx.font,
                    p.label(),
                    Vec2::new(item.x + 12.0, item.y + 7.0),
                    FONT_PX - 0.5,
                    if active { t.text } else { t.muted },
                );
                hits.push((item, Hit::Nav(p)));
                ny += 36.0;
            }
            content_x = nav.x + nav.width + PAD;
            content_w = win.x + win.width - content_x - PAD;
        }

        let mut y = body_y + 18.0;

        // Actionable issue banner if model or server is missing
        if let Some(issue) = self.snap.issue.as_deref() {
            let warn = t.warning();
            let banner = Rect::new(content_x, y, content_w, 42.0);
            ctx.canvas.rounded_rect(banner, 7.0, warn.with_alpha(0.14));
            ctx.canvas
                .stroke_rect(banner, 7.0, 1.0, warn.with_alpha(0.6));
            ctx.canvas.text(
                ctx.font,
                issue,
                Vec2::new(banner.x + 12.0, banner.y + 13.0),
                SMALL_PX,
                warn,
            );
            y += banner.height + 14.0;
        }

        let show_overview = !self.advanced || self.page == LocalAiPage::Overview;
        let show_engine = !self.advanced || self.page == LocalAiPage::Engine;
        let show_models = !self.advanced || self.page == LocalAiPage::Models;
        let show_logs = !self.advanced || self.page == LocalAiPage::Logs;

        if show_overview {
            let card = Rect::new(content_x, y, content_w, 66.0);
            ctx.canvas.rounded_rect(card, 8.0, t.elevated);
            ctx.canvas.stroke_rect(card, 8.0, 1.0, t.border);
            let dot_c = if self.snap.running {
                t.success
            } else {
                t.danger
            };
            ctx.canvas
                .circle(Vec2::new(card.x + 18.0, card.y + 24.0), 5.0, dot_c);
            let state_text = if self.snap.running {
                format!("Running on port {}", self.snap.port)
            } else {
                "Server stopped".to_owned()
            };
            ctx.canvas.text(
                ctx.font,
                &state_text,
                Vec2::new(card.x + 32.0, card.y + 15.0),
                FONT_PX,
                t.text,
            );
            ctx.canvas.text(
                ctx.font,
                &self.snap.status_line,
                Vec2::new(card.x + 32.0, card.y + 38.0),
                SMALL_PX,
                t.muted,
            );
            self.draw_button(
                ctx,
                Rect::new(card.x + card.width - 210.0, card.y + 18.0, 90.0, BTN_H),
                "Refresh",
                false,
                Hit::Refresh,
                &mut hits,
            );
            self.draw_button(
                ctx,
                Rect::new(card.x + card.width - 112.0, card.y + 18.0, 98.0, BTN_H),
                if self.snap.running {
                    "Stop server"
                } else {
                    "Start server"
                },
                !self.snap.running,
                Hit::ToggleServer,
                &mut hits,
            );
            y += card.height + 14.0;
        }

        if show_models || show_engine {
            let card_h = if show_engine && show_models {
                120.0
            } else {
                72.0
            };
            let card = Rect::new(content_x, y, content_w, card_h);
            ctx.canvas.rounded_rect(card, 8.0, t.elevated);
            ctx.canvas.stroke_rect(card, 8.0, 1.0, t.border);
            let mut ry = card.y + 14.0;
            if show_engine {
                let srv = if self.snap.server_path.is_empty() {
                    "Not configured (will search PATH)"
                } else {
                    self.snap.server_path.as_str()
                };
                ctx.canvas.text(
                    ctx.font,
                    "llama-server binary",
                    Vec2::new(card.x + 14.0, ry),
                    SMALL_PX,
                    t.muted,
                );
                ctx.canvas.text(
                    ctx.font,
                    srv,
                    Vec2::new(card.x + 14.0, ry + 18.0),
                    FONT_PX - 0.5,
                    t.text,
                );
                self.draw_button(
                    ctx,
                    Rect::new(card.x + card.width - 112.0, ry + 6.0, 98.0, 28.0),
                    "Browse…",
                    false,
                    Hit::BrowseServer,
                    &mut hits,
                );
                ry += 50.0;
            }
            if show_models {
                let mdl = if self.snap.model_path.is_empty() {
                    "No .gguf model selected"
                } else {
                    self.snap.model_path.as_str()
                };
                ctx.canvas.text(
                    ctx.font,
                    "Model (.gguf)",
                    Vec2::new(card.x + 14.0, ry),
                    SMALL_PX,
                    t.muted,
                );
                ctx.canvas.text(
                    ctx.font,
                    mdl,
                    Vec2::new(card.x + 14.0, ry + 18.0),
                    FONT_PX - 0.5,
                    t.text,
                );
                self.draw_button(
                    ctx,
                    Rect::new(card.x + card.width - 112.0, ry + 6.0, 98.0, 28.0),
                    "Pick .gguf…",
                    true,
                    Hit::BrowseModel,
                    &mut hits,
                );
            }
            y += card.height + 14.0;
        }

        if show_engine {
            let card = Rect::new(content_x, y, content_w, 126.0);
            ctx.canvas.rounded_rect(card, 8.0, t.elevated);
            ctx.canvas.stroke_rect(card, 8.0, 1.0, t.border);
            let ctx_r = Rect::new(card.x + 18.0, card.y + 34.0, card.width - 36.0, 22.0);
            let gpu_r = Rect::new(card.x + 18.0, card.y + 88.0, card.width - 36.0, 22.0);
            self.ctx_slider_rect.set(ctx_r);
            self.gpu_slider_rect.set(gpu_r);
            let ctx_frac =
                (self.snap.context_len.saturating_sub(CTX_MIN)) as f32 / (CTX_MAX - CTX_MIN) as f32;
            self.draw_slider(
                ctx,
                ctx_r,
                "Context length (tokens)",
                &format!("{} tokens", self.snap.context_len),
                ctx_frac,
                Hit::ContextSlider,
                &mut hits,
            );
            let gpu_frac = self.snap.gpu_layers as f32 / GPU_MAX as f32;
            self.draw_slider(
                ctx,
                gpu_r,
                "GPU layers (-ngl)",
                &format!("{}", self.snap.gpu_layers),
                gpu_frac,
                Hit::GpuSlider,
                &mut hits,
            );
            y += card.height + 14.0;
        }

        if show_logs {
            let bottom = win.y + win.height - 20.0;
            let log_h = (bottom - y).max(80.0);
            let card = Rect::new(content_x, y, content_w, log_h);
            ctx.canvas.rounded_rect(card, 8.0, t.background);
            ctx.canvas.stroke_rect(card, 8.0, 1.0, t.border);
            ctx.canvas.text(
                ctx.font,
                "Live log tail",
                Vec2::new(card.x + 12.0, card.y + 10.0),
                SMALL_PX,
                t.muted,
            );
            let mut ly = card.y + 30.0;
            if self.snap.logs.is_empty() {
                ctx.canvas.text(
                    ctx.font,
                    "No llama-server output yet. Start the server or check your model path.",
                    Vec2::new(card.x + 12.0, ly),
                    SMALL_PX,
                    t.muted.with_alpha(0.75),
                );
            } else {
                for line in self.snap.logs.iter().rev().take(18).rev() {
                    if ly + 16.0 > card.y + card.height - 8.0 {
                        break;
                    }
                    ctx.canvas.text(
                        ctx.font,
                        line,
                        Vec2::new(card.x + 12.0, ly),
                        SMALL_PX,
                        t.text,
                    );
                    ly += 16.0;
                }
            }
        }

        *self.hits.borrow_mut() = hits;
    }
}

impl Widget for LocalAiWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_window(ctx);
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        match self.hit_at(point) {
            Some(_) => Some(Cursor::Pointer),
            None => None,
        }
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let win = self.last_bounds.get();
        let consumed = match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                let position = p.position;
                if let Some(slider) = self.dragging_slider {
                    self.update_slider(slider, position.x);
                    true
                } else {
                    self.hover = self.hit_at(position);
                    win.contains(position)
                }
            }
            InputEvent::Pointer(p) if p.button == MouseButton::Left && p.phase == Phase::Down => {
                let position = p.position;
                if !win.contains(position) {
                    false
                } else {
                    match self.hit_at(position) {
                        Some(Hit::ModeSimple) => self.advanced = false,
                        Some(Hit::ModeAdvanced) => self.advanced = true,
                        Some(Hit::Nav(p)) => self.page = p,
                        Some(Hit::BrowseServer) => self.events.push(LocalAiEvent::BrowseServer),
                        Some(Hit::BrowseModel) => self.events.push(LocalAiEvent::BrowseModel),
                        Some(Hit::ToggleServer) => {
                            self.events
                                .push(LocalAiEvent::ToggleServer(!self.snap.running));
                        }
                        Some(Hit::Refresh) => self.events.push(LocalAiEvent::RefreshStatus),
                        Some(Hit::ContextSlider) => {
                            self.dragging_slider = Some(Hit::ContextSlider);
                            ctx.capture();
                            self.update_slider(Hit::ContextSlider, position.x);
                        }
                        Some(Hit::GpuSlider) => {
                            self.dragging_slider = Some(Hit::GpuSlider);
                            ctx.capture();
                            self.update_slider(Hit::GpuSlider, position.x);
                        }
                        None => {}
                    }
                    true
                }
            }
            InputEvent::Pointer(p)
                if matches!(p.phase, Phase::Up | Phase::Cancel)
                    && self.dragging_slider.is_some() =>
            {
                self.dragging_slider = None;
                ctx.release();
                true
            }
            InputEvent::Scroll(_) if win.contains(event.mouse) => true,
            _ => false,
        };
        if consumed {
            ctx.consume();
            ctx.redraw();
        }
    }
}
