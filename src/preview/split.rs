//! Where the editor and the preview sit: source only, preview only, or side by side.
//!
//! C# Hex switches a Markdown file between its code and its preview with F7 (`HexView.Markdown`,
//! `DawnScene.ToggleView`). The Rust workbench adds the side-by-side arrangement, the preview
//! following the editor's current (unsaved) text. This is only geometry and state: the host owns
//! the editor widget and the preview widget and places them in the rectangles given here.

use glam::Vec2;
use horizon_core::Rect;

/// Narrower than this and a side-by-side view stacks the preview under the editor instead.
pub const MIN_SIDE_BY_SIDE_WIDTH: f32 = 560.0;
/// The strip between the two panes, for dragging.
pub const DIVIDER: f32 = 6.0;
/// The share of the room the editor may have, at the least and the most.
pub const MIN_RATIO: f32 = 0.2;
/// See [`MIN_RATIO`].
pub const MAX_RATIO: f32 = 0.8;

/// How a previewable document is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewMode {
    /// The editor alone.
    #[default]
    Source,
    /// The preview alone (C# `HexView.Markdown`).
    Preview,
    /// The editor and the preview together.
    SideBySide,
}

impl PreviewMode {
    /// Source, then preview, then both, then source again.
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::Source => Self::Preview,
            Self::Preview => Self::SideBySide,
            Self::SideBySide => Self::Source,
        }
    }

    /// F7: between the source and the preview (side by side goes to the source).
    #[must_use]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Source => Self::Preview,
            Self::Preview | Self::SideBySide => Self::Source,
        }
    }

    /// Whether the editor is shown.
    #[must_use]
    pub const fn shows_editor(self) -> bool {
        !matches!(self, Self::Preview)
    }

    /// Whether the preview is shown.
    #[must_use]
    pub const fn shows_preview(self) -> bool {
        !matches!(self, Self::Source)
    }

    /// A name for a button or the status line.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::Preview => "Preview",
            Self::SideBySide => "Side by Side",
        }
    }
}

/// The rectangles of the panes for a mode in a room. `None` for a pane that is not shown.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PreviewRects {
    pub editor: Option<Rect>,
    pub preview: Option<Rect>,
    /// The strip between the panes, `None` unless both are shown.
    pub divider: Option<Rect>,
}

/// The mode and the split of one previewable document.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreviewLayout {
    mode: PreviewMode,
    ratio: f32,
}

impl Default for PreviewLayout {
    fn default() -> Self {
        Self::new(PreviewMode::Source)
    }
}

impl PreviewLayout {
    /// The editor and the preview share the room equally at first.
    #[must_use]
    pub const fn new(mode: PreviewMode) -> Self {
        Self { mode, ratio: 0.5 }
    }

    #[must_use]
    pub const fn mode(&self) -> PreviewMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: PreviewMode) {
        self.mode = mode;
    }

    /// Source -> preview -> side by side -> source.
    pub fn cycle(&mut self) -> PreviewMode {
        self.mode = self.mode.cycle();
        self.mode
    }

    /// Source <-> preview.
    pub fn toggle(&mut self) -> PreviewMode {
        self.mode = self.mode.toggle();
        self.mode
    }

    /// The editor's share of the room when side by side.
    #[must_use]
    pub const fn ratio(&self) -> f32 {
        self.ratio
    }

    pub fn set_ratio(&mut self, ratio: f32) {
        if ratio.is_finite() {
            self.ratio = ratio.clamp(MIN_RATIO, MAX_RATIO);
        }
    }

    /// Whether the panes are stacked (the room is too narrow for them beside each other).
    #[must_use]
    pub fn is_stacked(&self, bounds: Rect) -> bool {
        self.mode == PreviewMode::SideBySide && bounds.width < MIN_SIDE_BY_SIDE_WIDTH
    }

    /// Where each pane goes in `bounds`.
    #[must_use]
    pub fn rects(&self, bounds: Rect) -> PreviewRects {
        match self.mode {
            PreviewMode::Source => PreviewRects {
                editor: Some(bounds),
                ..PreviewRects::default()
            },
            PreviewMode::Preview => PreviewRects {
                preview: Some(bounds),
                ..PreviewRects::default()
            },
            PreviewMode::SideBySide if self.is_stacked(bounds) => {
                let room = (bounds.height - DIVIDER).max(0.0);
                let top = (room * self.ratio).round();
                PreviewRects {
                    editor: Some(Rect::new(bounds.x, bounds.y, bounds.width, top)),
                    divider: Some(Rect::new(bounds.x, bounds.y + top, bounds.width, DIVIDER)),
                    preview: Some(Rect::new(
                        bounds.x,
                        bounds.y + top + DIVIDER,
                        bounds.width,
                        (room - top).max(0.0),
                    )),
                }
            }
            PreviewMode::SideBySide => {
                let room = (bounds.width - DIVIDER).max(0.0);
                let left = (room * self.ratio).round();
                PreviewRects {
                    editor: Some(Rect::new(bounds.x, bounds.y, left, bounds.height)),
                    divider: Some(Rect::new(bounds.x + left, bounds.y, DIVIDER, bounds.height)),
                    preview: Some(Rect::new(
                        bounds.x + left + DIVIDER,
                        bounds.y,
                        (room - left).max(0.0),
                        bounds.height,
                    )),
                }
            }
        }
    }

    /// Whether `point` is on the divider (a few pixels either side for an easier grab).
    #[must_use]
    pub fn divider_hit(&self, bounds: Rect, point: Vec2) -> bool {
        self.rects(bounds).divider.is_some_and(|d| {
            let grab = if self.is_stacked(bounds) {
                Rect::new(d.x, d.y - 3.0, d.width, d.height + 6.0)
            } else {
                Rect::new(d.x - 3.0, d.y, d.width + 6.0, d.height)
            };
            grab.contains(point)
        })
    }

    /// Moves the divider to the pointer while it is dragged.
    pub fn drag_to(&mut self, bounds: Rect, pointer: Vec2) {
        if self.mode != PreviewMode::SideBySide {
            return;
        }
        let (along, room) = if self.is_stacked(bounds) {
            (pointer.y - bounds.y, bounds.height)
        } else {
            (pointer.x - bounds.x, bounds.width)
        };
        let usable = (room - DIVIDER).max(1.0);
        self.set_ratio((along - DIVIDER * 0.5) / usable);
    }
}
