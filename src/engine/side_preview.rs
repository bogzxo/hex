//! The picture of a scene or prefab beside its text. The host gives it the editor's text and caret
//! line; a drag in the picture makes new text, which the host puts back in the editor as one edit.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::{Font, Image};
use horizon_input::{Event, InputEvent, MouseButton, Phase, ScrollUnit};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use super::document::{Document, Transform};
use super::scene_tree::ROW;
use super::thumbs::{Thumb, ThumbCache};
use super::viewport::{Overlay, Viewport};
use super::{Region, label, prefabs};

pub(crate) const CLOSE: &str = "engine:preview_close";
/// The picture was dragged: the host takes the new text with [`SidePreview::take_edit`].
pub(crate) const EDIT: &str = "engine:preview_edit";
/// An entity was picked: the host moves the caret to [`SidePreview::selected_line`].
pub(crate) const SELECT: &str = "engine:preview_select";

const HEADER: f32 = 28.0;

struct Drag {
    id: usize,
    pointer: Vec2,
    initial: Transform,
    before: String,
}

pub(crate) struct SidePreview {
    document: Option<Document>,
    project: Option<PathBuf>,
    viewport: Viewport,
    thumbs: ThumbCache,
    selected: Option<usize>,
    drag: Option<Drag>,
    pan: Option<(Vec2, Vec2)>,
    edit: Option<String>,
    title: String,
    /// The picture of each entity's line, counted from 0, for margin badges.
    icons: RefCell<Vec<(usize, Image)>>,
    icons_stale: Cell<bool>,
    /// Goes up each time the pictures may differ from what was last handed out.
    icons_revision: Cell<u64>,
    icons_changed: Cell<bool>,
}

impl SidePreview {
    pub(crate) fn new() -> Self {
        let mut viewport = Viewport::default();
        viewport.gizmos = false;
        Self {
            document: None,
            project: None,
            viewport,
            thumbs: ThumbCache::default(),
            selected: None,
            drag: None,
            pan: None,
            edit: None,
            title: String::new(),
            icons: RefCell::new(Vec::new()),
            icons_stale: Cell::new(true),
            icons_revision: Cell::new(0),
            icons_changed: Cell::new(true),
        }
    }

    /// Shows the text of the document at `path`. Text that does not parse, as while it is being
    /// typed, leaves the last picture.
    pub(crate) fn show(&mut self, path: &Path, workspace: Option<&Path>, source: String) {
        let same = self.document.as_ref().is_some_and(|doc| doc.path == path);
        if same
            && self
                .document
                .as_ref()
                .is_some_and(|doc| doc.source == source)
        {
            return;
        }
        let Ok(document) = Document::parse(path.to_owned(), source) else {
            if !same {
                self.document = None;
                self.selected = None;
            }
            return;
        };
        if !same {
            self.project = prefabs::base_dir(workspace, path);
            self.thumbs.set_root(workspace);
            self.viewport.reset_assets();
            self.selected = None;
            self.title = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
        }
        self.drag = None;
        if self
            .selected
            .is_some_and(|id| id >= document.entities.len())
        {
            self.selected = None;
        }
        self.document = Some(document);
        self.icons_stale.set(true);
        self.icons_changed.set(true);
    }

    /// Lights up the entity the caret is in. `line` counts from 0.
    pub(crate) fn caret(&mut self, line: usize) -> bool {
        let next = self
            .document
            .as_ref()
            .and_then(|doc| doc.entity_at_line(line));
        let changed = next != self.selected;
        self.selected = next;
        changed
    }

    /// The line the picked entity starts on, counted from 0.
    pub(crate) fn selected_line(&self) -> Option<usize> {
        let doc = self.document.as_ref()?;
        Some(doc.line_of(self.selected?))
    }

    /// The text a drag made.
    pub(crate) fn take_edit(&mut self) -> Option<String> {
        self.edit.take()
    }

    /// The small picture of each entity that has one, by the line it starts on.
    pub(crate) fn line_icons(&self) -> std::cell::Ref<'_, Vec<(usize, Image)>> {
        self.refresh_icons();
        self.icons.borrow()
    }

    fn refresh_icons(&self) {
        if !self.icons_stale.replace(false) {
            return;
        }
        self.thumbs.poll();
        let mut icons = self.icons.borrow_mut();
        let before = icons.len();
        icons.clear();
        let (Some(doc), Some(root)) = (&self.document, self.project.as_deref()) else {
            return;
        };
        for id in 0..doc.entities.len() {
            let path = match doc.entities[id].base.as_deref() {
                Some(base) => prefabs::locate(root, base).ok(),
                None => prefabs::look(doc, id, &mut |_| None)
                    .asset_path
                    .filter(|asset| !asset.is_empty())
                    .map(|asset| root.join(asset)),
            };
            let Some(path) = path else {
                continue;
            };
            match self.thumbs.of(&path) {
                Thumb::Ready(image) => icons.push((doc.line_of(id), image)),
                // Asked again when the worker has it.
                Thumb::Loading => self.icons_stale.set(true),
                Thumb::Icon | Thumb::Missing(_) => {}
            }
        }
        if self.icons_changed.replace(false) || icons.len() != before {
            self.icons_revision.set(self.icons_revision.get() + 1);
        }
    }

    /// Changes when [`Self::line_icons`] has something new, once that has been called.
    pub(crate) fn icons_revision(&self) -> u64 {
        self.icons_revision.get()
    }

    /// Whether a picture is still being made.
    pub(crate) fn icons_pending(&self) -> bool {
        self.icons_stale.get()
    }

    fn view(bounds: Rect) -> Rect {
        Rect::new(
            bounds.x + 1.0,
            bounds.y + HEADER,
            (bounds.width - 2.0).max(0.0),
            (bounds.height - HEADER - 1.0).max(0.0),
        )
    }

    fn close_button(bounds: Rect) -> Rect {
        Rect::new(bounds.right() - 26.0, bounds.y + 3.0, 22.0, 22.0)
    }
}

impl Widget for SidePreview {
    fn measure(&self, _: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        let t = ctx.theme;
        self.thumbs.poll();
        ctx.canvas.shadow(
            bounds,
            8.0,
            14.0,
            horizon_core::Color::rgba(0.0, 0.0, 0.0, 0.28),
        );
        ctx.canvas.rounded_rect(bounds, 8.0, t.floating());
        let view = Self::view(bounds);
        // The viewport reports what it would have pressed; the preview has no use for it.
        let mut hits: Vec<Region> = Vec::new();
        self.viewport.paint(
            ctx,
            view,
            self.document.as_ref(),
            self.project.as_deref(),
            self.selected,
            true,
            &Overlay::default(),
            &mut hits,
        );
        ctx.canvas
            .stroke_rect(bounds, 8.0, 1.0, t.hairline_strong());
        let title = Rect::new(bounds.x + 10.0, bounds.y, bounds.width - 42.0, HEADER);
        ctx.canvas.clipped(title, |canvas| {
            label(
                canvas,
                ctx.font,
                &self.title,
                title.x,
                title.y + 6.0,
                t.text,
            )
        });
        let close = Self::close_button(bounds);
        label(
            ctx.canvas,
            ctx.font,
            "\u{d7}",
            close.x + 6.0,
            close.y + 3.0,
            t.readable_muted(),
        );
        self.refresh_icons();
        if self.thumbs.pending() {
            ctx.redraw_after(0.05);
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.viewport.tick(Self::view(ctx.bounds), dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        if self.drag.is_some() || self.pan.is_some() {
            return Some(Cursor::Grabbing);
        }
        Self::close_button(bounds)
            .contains(point)
            .then_some(Cursor::Pointer)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let view = Self::view(ctx.bounds);
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down => {
                if Self::close_button(ctx.bounds).contains(p.position) {
                    ctx.emit(Action::Custom(CLOSE.into()));
                } else if view.contains(p.position) && p.button == MouseButton::Middle {
                    self.pan = Some((p.position, self.viewport.pan));
                    ctx.capture();
                } else if view.contains(p.position) && p.button == MouseButton::Left {
                    let Some(doc) = &self.document else {
                        return;
                    };
                    self.selected = self.viewport.pick(view, doc, p.position);
                    if let Some(id) = self.selected {
                        self.drag = Some(Drag {
                            id,
                            pointer: p.position,
                            initial: doc.entities[id].transform(&doc.source),
                            before: doc.source.clone(),
                        });
                        ctx.emit(Action::Custom(SELECT.into()));
                    } else {
                        self.pan = Some((p.position, self.viewport.pan));
                    }
                    ctx.capture();
                }
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                if let Some((from, pan)) = self.pan {
                    self.viewport.pan = pan + p.position - from;
                    ctx.consume();
                    ctx.redraw();
                } else if let (Some(drag), Some(doc)) = (&self.drag, &mut self.document) {
                    let delta = p.position - drag.pointer;
                    // A click that trembles is not a move.
                    if delta.length_squared() < 9.0 && doc.source == drag.before {
                        return;
                    }
                    let parent = doc.entities[drag.id]
                        .parent
                        .map_or(glam::Affine2::IDENTITY, |parent| doc.world(parent));
                    if parent.matrix2.determinant().abs() < 0.00001 {
                        return;
                    }
                    let start = parent.transform_point2(drag.initial.position);
                    let world = start + delta * Vec2::new(1.0, -1.0) / self.viewport.zoom;
                    let mut next = drag.initial;
                    next.position = parent
                        .inverse()
                        .transform_point2(self.viewport.snapped(world));
                    let _ = doc.transform(drag.id, next, false);
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(p) if matches!(p.phase, Phase::Up | Phase::Cancel) => {
                self.pan = None;
                if let (Some(drag), Some(doc)) = (self.drag.take(), &mut self.document)
                    && doc.source != drag.before
                {
                    if p.phase == Phase::Cancel {
                        doc.cancel_edit(drag.before);
                    } else {
                        self.edit = Some(doc.source.clone());
                        self.icons_stale.set(true);
                        ctx.emit(Action::Custom(EDIT.into()));
                    }
                }
                ctx.release();
                ctx.redraw();
            }
            InputEvent::Scroll(scroll) => {
                let notches = match scroll.unit {
                    ScrollUnit::Lines => scroll.delta.y,
                    _ => scroll.pixels(view.size()).y / (ROW * 3.0),
                };
                self.viewport.zoom_by(event.mouse, notches);
                ctx.consume();
                ctx.request_smooth();
                ctx.redraw();
            }
            _ => {}
        }
    }
}
