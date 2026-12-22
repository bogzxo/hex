//! Symbol list widget for the Structure / Outline pane, rendering real Codicon symbol glyphs
//! with theme-tinted kind colors, indentation, `impl` block styling, hover/selection pills, and
//! virtualized scrolling (replacing plain ASCII `C / S / f / M` rows in a `ListBox<String>`).

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase, ScrollUnit};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Theme, Widget};

use crate::search::SymbolKind;

const ROW_H: f32 = 24.0;
const INDENT_W: f32 = 14.0;
const SIDE_PAD: f32 = 8.0;
const ICON_PX: f32 = 13.0;
const ICON_GAP: f32 = 7.0;
const TEXT_PX: f32 = 12.5;
const DETAIL_PX: f32 = 11.0;

/// One display row inside [`OutlineList`].
#[derive(Debug, Clone)]
pub(super) struct SymbolRow {
    pub(super) name: String,
    pub(super) kind: SymbolKind,
    pub(super) kind_label: &'static str,
    pub(super) depth: usize,
    pub(super) is_impl: bool,
}

fn symbol_icon(kind: SymbolKind, is_impl: bool) -> &'static str {
    if is_impl {
        return "symbol-namespace";
    }
    match kind {
        SymbolKind::Class => "symbol-class",
        SymbolKind::Interface => "symbol-interface",
        SymbolKind::Struct => "symbol-struct",
        SymbolKind::Enum => "symbol-enum",
        SymbolKind::Trait => "symbol-interface",
        SymbolKind::Function => "symbol-function",
        SymbolKind::Method => "symbol-method",
        SymbolKind::Property => "symbol-property",
        SymbolKind::Field => "symbol-field",
        SymbolKind::Constant => "symbol-constant",
        SymbolKind::Variable => "symbol-variable",
        SymbolKind::Module => "symbol-module",
        SymbolKind::Other => "symbol-misc",
    }
}

fn symbol_color(kind: SymbolKind, is_impl: bool, theme: &Theme) -> Color {
    if is_impl {
        return theme.muted;
    }
    match kind {
        SymbolKind::Class | SymbolKind::Struct | SymbolKind::Enum => theme.warning(),
        SymbolKind::Interface | SymbolKind::Trait => theme.info(),
        SymbolKind::Function | SymbolKind::Method => theme.accent,
        SymbolKind::Constant => theme.success,
        SymbolKind::Module => theme.muted,
        _ => theme.text.with_alpha(0.82),
    }
}

fn is_dark_theme(theme: &Theme) -> bool {
    let b = theme.background;
    0.299 * b.r + 0.587 * b.g + 0.114 * b.b < 0.5
}

pub(super) struct OutlineList {
    rows: Vec<SymbolRow>,
    selected: Option<usize>,
    hover: Option<usize>,
    scroll_y: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
}

impl OutlineList {
    fn max_scroll(&self, view_height: f32) -> f32 {
        (self.rows.len() as f32 * ROW_H - view_height).max(0.0)
    }

    pub(super) fn new() -> Self {
        Self {
            rows: Vec::new(),
            selected: None,
            hover: None,
            scroll_y: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
        }
    }

    pub(super) fn set_rows(&mut self, rows: Vec<SymbolRow>) {
        self.rows = rows;
        self.hover = None;
        if self.selected.is_some_and(|i| i >= self.rows.len()) {
            self.selected = None;
        }
    }

    pub(super) fn select_only(&mut self, row: usize) {
        if row < self.rows.len() {
            self.selected = Some(row);
        }
    }

    fn row_at(&self, bounds: Rect, pos: Vec2) -> Option<usize> {
        if !bounds.contains(pos) {
            return None;
        }
        let idx = ((pos.y - bounds.y + self.scroll_y) / ROW_H).floor() as isize;
        (idx >= 0 && (idx as usize) < self.rows.len()).then_some(idx as usize)
    }
}

impl Widget for OutlineList {
    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        let viewport = bounds;
        (
            false,
            viewport.contains(point) && self.max_scroll(viewport.height) > 0.0,
        )
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        let viewport = bounds;
        if !viewport.contains(anchor) {
            return false;
        }
        self.scroll_ease.stop();
        let previous = self.scroll_y;
        self.scroll_y = (previous + delta_px.y).clamp(0.0, self.max_scroll(viewport.height));
        self.scroll_y != previous
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
            let max_scroll = self.max_scroll(ctx.bounds.height);
            self.scroll_ease.clamp(max_scroll);
            self.scroll_ease.take_needs_frame();
            let next = self
                .scroll_ease
                .step(self.scroll_y, dt, 1.0)
                .clamp(0.0, max_scroll);
            if next != self.scroll_y {
                self.scroll_y = next;
                ctx.redraw();
            }
            if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(120.0), available.y.max(80.0))
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.row_at(bounds, point).map(|_| Cursor::Pointer)
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        ctx.canvas.fill_rect(b, t.surface);
        if self.rows.is_empty() {
            let msg = "No symbols";
            let w = ctx.font.measure(msg, TEXT_PX).x;
            ctx.canvas.text(
                ctx.font,
                msg,
                Vec2::new((b.x + (b.width - w) * 0.5).round(), (b.y + 20.0).round()),
                TEXT_PX,
                t.muted,
            );
            return;
        }

        let icons = Font::icons();
        let dark = is_dark_theme(t);
        let first = (self.scroll_y / ROW_H).floor().max(0.0) as usize;
        let count = (b.height / ROW_H).ceil() as usize + 2;
        let last = (first + count).min(self.rows.len());
        let mut buf = [0u8; 4];

        ctx.canvas.clipped(b, |c| {
            for idx in first..last {
                let row = &self.rows[idx];
                let y = (b.y + idx as f32 * ROW_H - self.scroll_y).round();
                let pill = Rect::new(b.x + 6.0, y + 1.0, (b.width - 12.0).max(0.0), ROW_H - 2.0);
                if self.selected == Some(idx) {
                    c.rounded_rect(
                        pill,
                        5.0,
                        t.accent.with_alpha(if dark { 0.20 } else { 0.14 }),
                    );
                } else if self.hover == Some(idx) {
                    c.rounded_rect(pill, 5.0, t.text.with_alpha(0.06));
                }

                let mut x = b.x + SIDE_PAD + 4.0 + row.depth as f32 * INDENT_W;
                if row.depth > 0 {
                    for level in 0..row.depth {
                        let gx = b.x + SIDE_PAD + 10.0 + level as f32 * INDENT_W;
                        c.fill_rect(Rect::new(gx, y, 1.0, ROW_H), t.border.with_alpha(0.5));
                    }
                }

                let icon_name = symbol_icon(row.kind, row.is_impl);
                if let Some(ch) = crate::theme::icon_char(icon_name) {
                    let s = ch.encode_utf8(&mut buf);
                    let iw = icons.measure(s, ICON_PX).x;
                    let iy = (y + (ROW_H - icons.line_height(ICON_PX)) * 0.5).round();
                    c.text(
                        &icons,
                        s,
                        Vec2::new((x + (ICON_PX - iw) * 0.5).round(), iy),
                        ICON_PX,
                        symbol_color(row.kind, row.is_impl, t),
                    );
                }
                x += ICON_PX + ICON_GAP;

                let right_pad = 12.0;
                let detail_w = ctx.font.measure(row.kind_label, DETAIL_PX).x;
                let show_detail = pill.right() - right_pad - detail_w > x + 64.0;
                if show_detail {
                    c.text(
                        ctx.font,
                        row.kind_label,
                        Vec2::new(
                            (pill.right() - right_pad - detail_w).round(),
                            (y + (ROW_H - ctx.font.line_height(DETAIL_PX)) * 0.5).round(),
                        ),
                        DETAIL_PX,
                        t.muted.with_alpha(0.75),
                    );
                }
                let clip_w = if show_detail {
                    (pill.right() - right_pad - detail_w - 8.0 - x).max(0.0)
                } else {
                    (pill.right() - right_pad - x).max(0.0)
                };
                c.clipped(Rect::new(x, y, clip_w, ROW_H), |inner| {
                    let face = if row.is_impl {
                        ctx.font.semibold()
                    } else {
                        ctx.font.clone()
                    };
                    inner.text(
                        &face,
                        &row.name,
                        Vec2::new(
                            x.round(),
                            (y + (ROW_H - face.line_height(TEXT_PX)) * 0.5).round(),
                        ),
                        TEXT_PX,
                        if row.is_impl {
                            t.text.with_alpha(0.92)
                        } else {
                            t.text
                        },
                    );
                });
            }
        });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let next = self.row_at(ctx.bounds, *pos);
                if next != self.hover {
                    self.hover = next;
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if ctx.bounds.contains(event.mouse) => {
                let max_scroll = self.max_scroll(ctx.bounds.height);
                if scroll.unit == ScrollUnit::Lines {
                    let delta = scroll.delta.y * 3.0 * ROW_H;
                    self.scroll_ease.wheel(self.scroll_y, -delta, max_scroll);
                    ctx.request_smooth();
                } else {
                    let delta = scroll.pixels(ctx.bounds.size()).y;
                    self.scroll_y = (self.scroll_y - delta).clamp(0.0, max_scroll);
                    self.scroll_ease.stop();
                    ctx.redraw();
                }
                ctx.consume();
            }
            InputEvent::Pointer(ptr)
                if ptr.phase == Phase::Down && ptr.button == MouseButton::Left =>
            {
                if let Some(row) = self.row_at(ctx.bounds, ptr.position) {
                    self.selected = Some(row);
                    ctx.emit(Action::Selected(row));
                    ctx.consume();
                    ctx.redraw();
                }
            }
            _ => {}
        }
    }
}
