//! Draggable divider between the two panes of a split editor (`Hex.Shell.HexSplitter`).

use std::cell::Cell;
use std::rc::Rc;

use glam::Vec2;
use horizon_core::Rect;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::widget::{Cursor, EventCtx, Paint, Widget};

/// Width of the gap between split panes, in logical pixels (`DawnEditorSplitTree.DefaultGap`).
pub const SPLIT_GAP: f32 = 5.0;

/// Shared hand-off between a mounted [`SplitHandle`] and its host: the handle writes where the
/// pointer is while dragging, the host takes it once per frame and turns it into a split ratio.
#[derive(Clone, Default)]
pub struct SplitDrag {
    pointer_x: Rc<Cell<Option<f32>>>,
    reset: Rc<Cell<bool>>,
}

impl SplitDrag {
    pub fn new() -> Self {
        Self::default()
    }

    /// Latest pointer x (in the divider's coordinate space) requested since the last call.
    pub fn take_pointer_x(&self) -> Option<f32> {
        self.pointer_x.take()
    }

    /// Whether the divider was double-clicked (back to an even split) since the last call.
    pub fn take_reset(&self) -> bool {
        self.reset.replace(false)
    }

    fn request(&self, x: f32) {
        self.pointer_x.set(Some(x));
    }

    fn request_reset(&self) {
        self.reset.set(true);
    }
}

/// Thin vertical divider widget with a resize cursor and pointer capture while dragged.
pub struct SplitHandle {
    drag: SplitDrag,
    dragging: bool,
    last_down_time: Option<f64>,
}

impl SplitHandle {
    pub fn new(drag: SplitDrag) -> Self {
        Self {
            drag,
            dragging: false,
            last_down_time: None,
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }
}

impl Widget for SplitHandle {
    fn measure(&self, _font: &horizon_graphics::Font, available: Vec2) -> Vec2 {
        Vec2::new(SPLIT_GAP, available.y.max(1.0))
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        Some(Cursor::ResizeHorizontal)
    }

    /// Pressing the divider must not take the keyboard from the editor beside it.
    fn leaves_focus(&self) -> bool {
        true
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let active = self.dragging || ctx.hovered || ctx.pressed;
        if active {
            ctx.canvas.fill_rect(b, ctx.theme.accent.with_alpha(0.35));
        }
        let line_w = if active { 2.0 } else { 1.0 };
        let line = Rect::new(b.x + (b.width - line_w) * 0.5, b.y, line_w, b.height);
        ctx.canvas.fill_rect(
            line,
            if active {
                ctx.theme.accent
            } else {
                ctx.theme.border
            },
        );
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::Pointer(ptr) => match ptr.phase {
                Phase::Down if ptr.button == MouseButton::Left && ctx.bounds.contains(ptr.position) => {
                    let double = self
                        .last_down_time
                        .is_some_and(|prev| event.time - prev < 0.35);
                    self.last_down_time = Some(event.time);
                    if double {
                        self.drag.request_reset();
                    } else {
                        self.dragging = true;
                        ctx.capture();
                    }
                    ctx.consume();
                    ctx.redraw();
                }
                Phase::Move if self.dragging => {
                    self.drag.request(ptr.position.x);
                    ctx.consume();
                    ctx.redraw();
                }
                Phase::Up | Phase::Cancel if self.dragging => {
                    self.drag.request(ptr.position.x);
                    self.dragging = false;
                    ctx.release();
                    ctx.consume();
                    ctx.redraw();
                }
                _ => {}
            },
            InputEvent::MouseMotion(point) if self.dragging => {
                self.drag.request(point.x);
                ctx.redraw();
            }
            InputEvent::Focus(false) if self.dragging => {
                self.dragging = false;
                ctx.release();
                ctx.redraw();
            }
            _ => {}
        }
    }
}
