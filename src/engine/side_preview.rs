//! The preview of a scene or prefab beside its text. The host gives it the text and the line of the caret. A drag in a 2D one makes new
//! text, which the host puts back into the editor as one edit. The card round it, with the title, is a control of Horizon UI.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use glam::Vec2;
use horizon::graphics::Card;
use horizon_core::Rect;
use horizon_graphics::{Font, Image};
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::accessibility::{AccessNode, Role};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use super::document::{Document, Transform};
use super::thumbs::{Thumb, ThumbCache};
use super::library3d::Shelf;
use super::side3d::Side3D;
use super::viewport::{Overlay, Viewport};
use super::{Region, prefabs};

/// The picture was dragged: the host takes the new text with [`SidePreview::take_edit`].
pub(crate) const EDIT: &str = "engine:preview_edit";
/// An entity was picked: the host moves the caret to [`SidePreview::selected_line`].
pub(crate) const SELECT: &str = "engine:preview_select";

/// How long a prefab that wasn't found is not looked for again.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// A text longer than this is read on a thread, so that typing in a big scene doesn't wait for it.
const LONG: usize = 64 * 1024;

/// A long text that is being read on a thread.
struct Reading {
    path: PathBuf,
    workspace: Option<PathBuf>,
    done: Receiver<Option<Document>>,
    /// What was typed meanwhile, to be read next.
    next: Option<(PathBuf, Option<PathBuf>, String)>,
}

/// Which file each entity's picture is made from. Asking the disk for each of thousands of entities would hold up the
/// window, and most of them share a few files.
#[derive(Default)]
struct Pictured {
    /// Whether the document as it is now was read.
    read: bool,
    files: Vec<PathBuf>,
    /// The line an entity starts on, counted from 0, and which of the files is its own.
    places: Vec<(usize, usize)>,
    /// Where each prefab is by the name it is called, or when it wasn't found.
    prefabs: HashMap<String, Result<PathBuf, Instant>>,
}

impl Reading {
    fn start(path: PathBuf, workspace: Option<PathBuf>, source: String) -> Self {
        let (send, done) = channel();
        let of = path.clone();
        std::thread::spawn(move || {
            let _ = send.send(Document::parse(of, source).ok());
        });
        Self {
            path,
            workspace,
            done,
            next: None,
        }
    }
}

impl Pictured {
    fn read(&mut self, doc: &Document, root: &Path) {
        self.read = true;
        self.files.clear();
        self.places.clear();
        let mut known: HashMap<PathBuf, usize> = HashMap::new();
        for (id, line) in doc.entity_lines().into_iter().enumerate() {
            let path = match doc.entities[id].base.as_deref() {
                Some(base) => self.prefab(root, base),
                None => prefabs::look(doc, id, &mut |_| None)
                    .asset_path
                    .filter(|asset| !asset.is_empty())
                    .map(|asset| root.join(asset)),
            };
            let Some(path) = path else {
                continue;
            };
            let file = *known.entry(path).or_insert_with_key(|path| {
                self.files.push(path.clone());
                self.files.len() - 1
            });
            self.places.push((line, file));
        }
    }

    fn prefab(&mut self, root: &Path, base: &str) -> Option<PathBuf> {
        match self.prefabs.get(base) {
            Some(Ok(path)) => return Some(path.clone()),
            Some(Err(missed)) if missed.elapsed() < LOOK_AGAIN => return None,
            _ => {}
        }
        let found = prefabs::locate(root, base).map_err(|_| Instant::now());
        let path = found.as_ref().ok().cloned();
        self.prefabs.insert(base.to_owned(), found);
        path
    }
}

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
    /// The text can't be read as it is now, so what is shown is what it was before.
    is_behind: bool,
    /// Another text or entity is shown since the last tick, which asks for the frame.
    has_news: bool,
    /// The models of the project, and the 3D scene that is made of them.
    shelf: Shelf,
    solid: RefCell<Option<Side3D>>,
    /// Where it was painted last.
    area: Cell<Rect>,
    /// The picture of each entity's line, counted from 0, for margin badges.
    icons: RefCell<Vec<(usize, Image)>>,
    icons_stale: Cell<bool>,
    pictured: RefCell<Pictured>,
    reading: Option<Reading>,
    /// Goes up each time the pictures may differ from what was last handed out.
    icons_revision: Cell<u64>,
    icons_changed: Cell<bool>,
}

impl SidePreview {
    pub(crate) fn new(shelf: Shelf) -> Self {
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
            is_behind: false,
            has_news: false,
            shelf,
            solid: RefCell::default(),
            area: Cell::default(),
            icons: RefCell::new(Vec::new()),
            icons_stale: Cell::new(true),
            pictured: RefCell::default(),
            reading: None,
            icons_revision: Cell::new(0),
            icons_changed: Cell::new(true),
        }
    }

    /// Shows the text of the document at `path`. Text that does not parse, as while it is being
    /// typed, leaves the last picture. A long one is shown by [`Self::poll`] when it was read.
    pub(crate) fn show(&mut self, path: &Path, workspace: Option<&Path>, source: String) {
        let shown = (self.document.as_ref()).filter(|doc| doc.path == path);
        if shown.is_some_and(|doc| doc.source == source) {
            self.reading = None;
            return;
        }
        if source.len() < LONG {
            self.reading = None;
            let document = Document::parse(path.to_owned(), source).ok();
            self.take(path, workspace, document);
            return;
        }
        if shown.is_none() {
            // Pictures and entities of another file don't belong to these lines.
            self.take(path, workspace, None);
        }
        let workspace = workspace.map(Path::to_owned);
        match &mut self.reading {
            Some(reading) => reading.next = Some((path.to_owned(), workspace, source)),
            None => self.reading = Some(Reading::start(path.to_owned(), workspace, source)),
        }
    }

    /// Takes what was read on the thread. Says whether there is something new to show.
    pub(crate) fn poll(&mut self) -> bool {
        let Some(reading) = &mut self.reading else {
            return false;
        };
        let document = match reading.done.try_recv() {
            Ok(document) => document,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        };
        let next = reading
            .next
            .take()
            .map(|(path, workspace, source)| Reading::start(path, workspace, source));
        let done = std::mem::replace(&mut self.reading, next);
        if let Some(done) = done
            && (self.reading.as_ref()).is_none_or(|next| next.path == done.path)
        {
            self.take(&done.path, done.workspace.as_deref(), document);
        }
        true
    }

    /// Whether a text is still being read.
    pub(crate) fn reading(&self) -> bool {
        self.reading.is_some()
    }

    fn take(&mut self, path: &Path, workspace: Option<&Path>, document: Option<Document>) {
        self.has_news = true;
        let same = self.document.as_ref().is_some_and(|doc| doc.path == path);
        self.is_behind = same && document.is_none();
        let Some(document) = document else {
            if !same {
                self.document = None;
                *self.solid.get_mut() = None;
                self.selected = None;
                self.icons_stale.set(true);
                self.icons_changed.set(true);
            }
            return;
        };
        if !same {
            self.project = prefabs::base_dir(workspace, path);
            self.thumbs.set_root(workspace);
            self.viewport.reset_assets();
            *self.pictured.get_mut() = Pictured::default();
            self.selected = None;
        }
        self.drag = None;
        if self
            .selected
            .is_some_and(|id| id >= document.entities.len())
        {
            self.selected = None;
        }
        self.document = Some(document);
        self.pictured.get_mut().read = false;
        self.icons_stale.set(true);
        self.icons_changed.set(true);
    }

    /// Lights up the entity the caret is in. `line` counts from 0.
    pub(crate) fn caret(&mut self, line: usize) {
        let next = self
            .document
            .as_ref()
            .and_then(|doc| doc.entity_at_line(line));
        self.has_news |= next != self.selected;
        self.selected = next;
    }

    /// The line the picked entity starts on, counted from 0.
    pub(crate) fn selected_line(&self) -> Option<usize> {
        let doc = self.document.as_ref()?;
        Some(doc.line_of(self.selected?))
    }

    /// The text a drag made. None while newer text is being read, which the drag didn't know of.
    pub(crate) fn take_edit(&mut self) -> Option<String> {
        self.edit.take().filter(|_| self.reading.is_none())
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
        let mut pictured = self.pictured.borrow_mut();
        if !pictured.read {
            pictured.read(doc, root);
        }
        let thumbs: Vec<_> = (pictured.files.iter())
            .map(|path| self.thumbs.of(path))
            .collect();
        // Asked again when the worker has it.
        if thumbs.iter().any(|thumb| matches!(thumb, Thumb::Loading)) {
            self.icons_stale.set(true);
        }
        for &(line, file) in &pictured.places {
            if let Thumb::Ready(shot) = &thumbs[file] {
                icons.push((line, shot.small.clone()));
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

    /// Whether the text says something that can't be shown, so that what is seen is older than the text.
    pub(crate) fn is_behind(&self) -> bool {
        self.is_behind || self.solid.borrow().as_ref().is_some_and(|solid| solid.unreadable().is_some())
    }

    /// Puts a 3D scene into the frame, for the renderer. Nothing is done for a 2D one.
    pub(crate) fn draw_3d(&self, card: Option<&Card>, frame: &mut horizon::Frame) {
        let Some(document) = self.document.as_ref().filter(|document| document.is_3d()) else {
            return;
        };
        let area = self.area.get();
        if area.width < 1.0 || area.height < 1.0 {
            return;
        }
        let root = self.project.as_deref().or(document.path.parent()).unwrap_or(Path::new("."));
        let library = self.shelf.library(root);
        let mut held = self.solid.borrow_mut();
        let solid = match &mut *held {
            Some(solid) if solid.is_of(&library, &document.path) => solid,
            other => other.insert(Side3D::new(library, &document.path)),
        };
        solid.draw(document, self.selected, area, card, frame);
    }

    /// Files of the project that others wrote. The models hear of it from the Engine workspace, which looks after them.
    pub(crate) fn files_changed(&mut self, files: &[PathBuf]) {
        if let Some(solid) = self.solid.get_mut() {
            solid.files_changed(files);
        }
    }

    fn solid(&mut self) -> Option<&mut Side3D> {
        if !self.document.as_ref()?.is_3d() {
            return None;
        }
        self.solid.get_mut().as_mut()
    }
}

impl Widget for SidePreview {
    fn measure(&self, _: &Font, available: Vec2) -> Vec2 {
        available
    }

    /// The keys fly through a 3D scene while a button is held in it.
    fn focusable(&self) -> bool {
        self.document.as_ref().is_some_and(Document::is_3d)
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let view = ctx.bounds;
        self.area.set(view);
        self.thumbs.poll();
        if self.document.as_ref().is_some_and(Document::is_3d) {
            match &*self.solid.borrow() {
                Some(solid) => solid.paint(ctx, view),
                // It is made when the frame is drawn, and seen in the next one.
                None => ctx.redraw_after(0.0),
            }
            self.refresh_icons();
            return;
        }
        // The viewport reports what it would have pressed; the preview has no use for it.
        let mut hits: Vec<Region> = Vec::new();
        self.viewport.paint(
            ctx,
            view,
            self.document.as_ref(),
            self.project.as_deref(),
            (None, None),
            None,
            self.selected,
            &[],
            true,
            &Overlay::default(),
            &mut hits,
        );
        self.refresh_icons();
        if self.thumbs.pending() {
            ctx.redraw_after(0.05);
        }
    }

    fn wants_drawing(&self) -> bool {
        self.has_news
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if std::mem::take(&mut self.has_news) {
            ctx.redraw();
        }
        if let Some(solid) = self.solid() {
            if let Some(found) = solid.tick(ctx, dt) {
                self.selected = found;
                if found.is_some() {
                    ctx.emit(Action::Custom(SELECT.into()));
                }
                ctx.redraw();
            }
            return;
        }
        if self.viewport.tick(ctx.bounds, dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
    }

    fn cursor(&self, _: Rect, _: Vec2) -> Option<Cursor> {
        let turns = self.solid.borrow().as_ref().is_some_and(Side3D::is_held);
        (turns || self.drag.is_some() || self.pan.is_some()).then_some(Cursor::Grabbing)
    }

    fn access_node(&self, bounds: Rect) -> Option<AccessNode> {
        let chosen = self.document.as_ref().zip(self.selected).map(|(doc, id)| doc.entities[id].name.as_str());
        let node = AccessNode::new(Role::Canvas, "Preview of the scene", bounds);
        Some(node.with_value(chosen.unwrap_or_default()))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let view = ctx.bounds;
        if let Some(solid) = self.solid() {
            solid.event(ctx, event, view);
            if matches!(&event.event, InputEvent::Pointer(p) if matches!(p.phase, Phase::Up | Phase::Cancel)) {
                // Who looked around goes on typing.
                ctx.hand_back_focus();
            }
            return;
        }
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down => {
                if view.contains(p.position) && p.button == MouseButton::Middle {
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
                        self.pictured.get_mut().read = false;
                        self.icons_stale.set(true);
                        ctx.emit(Action::Custom(EDIT.into()));
                    }
                }
                ctx.release();
                ctx.redraw();
            }
            InputEvent::Scroll(scroll) => {
                let zooms = event.modifiers.control || event.modifiers.primary();
                self.viewport.scroll(view, event.mouse, scroll, zooms);
                ctx.consume();
                ctx.request_smooth();
                ctx.redraw();
            }
            InputEvent::Magnify(amount) => {
                self.viewport.pinch(view, event.mouse, *amount);
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}
