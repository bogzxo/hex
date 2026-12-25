//! The designer as a widget: the hierarchy of the layout on the left, the design surface in the middle, the inspector
//! on the right, and a bar of commands over them. It is a self-painted [`Widget`] like the other views of Hex, and it
//! owns a [`DesignerSession`], so everything it shows is the code of the layout and everything it does is a verified
//! edit of that code.
//!
//! The host (the app) keeps the editor and the file. It feeds the view the editor's text with
//! [`DesignerView::pull_from`], writes what the designer changed back with [`DesignerView::push_to`] when
//! [`DesignerAction::TextChanged`] says so, and routes the rest of [`DesignerAction`] (show the code, ask for trust,
//! a line for the status bar) with [`DesignerView::drain_actions`], the way the Debug and Problems views are.
//!
//! A layout that is not trusted is shown from its text, as data, and no code of it runs. A trusted one is built by the
//! engine into a private [`Ui`](horizon_ui::Ui) that is painted and asked where things are and never given input.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_text::TextDocument;
use horizon_ui::compositor::UiFit;
use horizon_ui::layout_script::Design;
use horizon_ui::motion::ScrollEase;
use horizon_ui::{Cursor, Elevation, EventCtx, Paint, Theme, Widget, paint_elevation};
use serde_json::Value;
use web_time::Instant;

use super::arrange;
use super::catalog;
use super::inspector::{self, Editor};
use super::preview::{self, LivePreview, StaticPreview, USUAL_DESIGN};
use super::resize::{self, Grip};
use super::service::{Change, ServiceModel, ServiceRequest};
use super::session::{DesignerSession, Notice, SyncOutcome, Trust};
use super::shape::LayoutPart;
use super::thumb::{self, ThumbState, Thumbnails};
use super::values::{self, Field, Literal};
use super::wire::{self, WirePosition, WireValue};

mod arranging;
mod editors;
mod handles;
#[cfg(test)]
mod served;
mod wiring;

use editors::{Picker, SliderDrag};
use handles::{FrameDrag, Marquee};

/// A size as it is written everywhere in the designer, `1600 × 900`.
fn size_text((width, height): (f32, f32)) -> String {
    format!("{} \u{00d7} {}", values::write_number(width.into()), values::write_number(height.into()))
}

const HEADER_H: f32 = 36.0;
const BANNER_H: f32 = 22.0;
const PANE_HEAD_H: f32 = 36.0;
const ROW_H: f32 = 24.0;
const PROP_H: f32 = 26.0;
const MENU_ROW_H: f32 = 22.0;
const TREE_W: f32 = 230.0;
const INSPECTOR_W: f32 = 300.0;
const INSPECTOR_MIN_W: f32 = 280.0;
const RULER_W: f32 = 20.0;
const STAGE_MARGIN: f32 = 24.0;
const FOOT_H: f32 = 46.0;
const INDENT_W: f32 = 14.0;
const PAD: f32 = 8.0;
/// Left and right padding of the toolbar.
const TOOLBAR_PAD: f32 = 10.0;
/// Padding of a pane header and of the hierarchy.
const HEAD_PAD: f32 = 12.0;
/// Padding of the inspector's sections.
const SECTION_PAD: f32 = 14.0;
/// Inset of a hierarchy row's selection pill from the pane's edges.
const ROW_INSET: f32 = 4.0;
/// Space between two toolbar buttons of a group.
const BUTTON_GAP: f32 = 4.0;
/// Space between two toolbar groups: 8px, the divider and 8px.
const GROUP_GAP: f32 = 17.0;
const FONT_PX: f32 = 12.5;
const SMALL_PX: f32 = 11.0;
const DRAG_START: f32 = 3.0;
const DOUBLE_CLICK_SECONDS: f32 = 0.4;
const WARN: Color = Color {
    r: 0.95,
    g: 0.72,
    b: 0.25,
    a: 1.0,
};

/// What the view asks of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum DesignerAction {
    /// The designer changed the code (an edit, an undo, a redo). Write it to the editor with
    /// [`DesignerView::push_to`].
    TextChanged,
    /// Show this place of the code in the editor, 0-based.
    ShowSource { line: usize, column: usize },
    /// The selection changed to a component whose code is at this place (0-based): move the editor's caret there if
    /// it is set to follow the designer, and don't take the focus. Only sent when [`DesignerView::set_follow_caret`]
    /// is on.
    SelectionAt { line: usize, column: usize },
    /// The person asked to run the layout's code in the preview. The app decides, from its workspace trust, and calls
    /// [`DesignerView::set_trust`] if it agrees.
    RequestTrust,
    /// A line for the status bar.
    Status(Notice),
    /// Code for the host's clipboard: the selection was copied or cut.
    CopyText(String),
    /// Save/flush and launch the active layout in Hex's embedded HIDL Time-Travel debugger (`F5`).
    DebugLayout,
    /// Save/flush and run the active layout via `<current_exe> hidl run --jit` (`Ctrl+F5`).
    RunLivePreview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Add,
    Duplicate,
    Delete,
    Undo,
    Redo,
    Code,
    ZoomOut,
    ZoomIn,
    Fit,
    Trust,
    Grid,
    Guides,
    Screen,
    Backdrop,
    Debug,
    /// Opens the menu of the buttons the header has no room for.
    More,
}

/// The order in which buttons leave a narrow header for the `More` menu: first what has a key or a
/// gesture of its own or is seldom pressed, last adding a component and debugging.
const LEAVE_ORDER: [Button; 15] = [
    Button::Guides,
    Button::Grid,
    Button::Backdrop,
    Button::Code,
    Button::ZoomOut,
    Button::ZoomIn,
    Button::Fit,
    Button::Trust,
    Button::Screen,
    Button::Duplicate,
    Button::Delete,
    Button::Redo,
    Button::Undo,
    Button::Debug,
    Button::Add,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pane {
    Tree,
    Surface,
    Inspector,
}

#[derive(Clone, Debug)]
enum MenuAction {
    Add(String),
    Word {
        owner: String,
        key: String,
        word: String,
    },
    Style {
        owner: String,
        style: Option<String>,
    },
    Screen {
        width: f32,
        height: f32,
    },
    /// Back to the screen the layout is made for.
    OwnScreen,
    Command(arranging::Command),
    /// A button of the header that moved into the `More` menu, with where that menu hung.
    Button(Button, Rect),
}

#[derive(Clone, Debug)]
struct MenuItem {
    label: String,
    detail: String,
    /// `None` is a heading.
    action: Option<MenuAction>,
    current: bool,
}

#[derive(Clone, Debug)]
struct Menu {
    anchor: Rect,
    width: f32,
    items: Vec<MenuItem>,
    scroll: f32,
    hover: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Property {
        owner: String,
        key: String,
    },
    Rename(String),
    Screen,
    /// The words the hierarchy is narrowed to.
    Filter,
    /// The `$locale` key being renamed, as it is now.
    LocaleKey(String),
}

#[derive(Clone, Debug)]
struct Edit {
    target: Target,
    field: Field,
    buffer: String,
    /// Byte offset of the caret.
    cursor: usize,
    /// The other end of the selection, if there is one.
    anchor: Option<usize>,
    gesture: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    Into(String),
    Before(String),
    After(String),
}

#[derive(Clone, Debug)]
enum Drag {
    Pan {
        from: Vec2,
        pan: Vec2,
    },
    /// A move or a resize of a component of the surface, written when the pointer is let go.
    Frame(Box<FrameDrag>),
    /// Over empty space: selects what it covers.
    Marquee(Marquee),
    /// A slider of the inspector, see `slider`.
    Slider,
    /// The square or a strip of the colour picker, see `picker`.
    Picker,
    Tree {
        name: String,
        from: Vec2,
        started: bool,
        over: Option<Place>,
    },
}

#[derive(Clone, Debug)]
enum Row {
    Title,
    Name,
    Section(&'static str),
    Screen,
    Prop {
        key: String,
        set: bool,
    },
    Note(String),
    /// Where the component is and how big, live while a handle is dragged.
    Readout,
    /// The style of the component, from the server's styles.
    Style,
    /// What a `$key` says, under the property it is in.
    Locale(String),
    /// The picture a property names, under it.
    Thumb(String),
}

/// The keys held, as the last event had them.
#[derive(Clone, Copy, Debug, Default)]
struct Held {
    shift: bool,
    alt: bool,
    control: bool,
}

impl Held {
    fn of(event: &Event) -> Self {
        Self {
            shift: event.modifiers.shift,
            alt: event.modifiers.alt,
            control: event.modifiers.control || event.modifiers.super_key,
        }
    }
}

#[derive(Default)]
struct Cache {
    revision: Option<u64>,
    /// The room the layout has on the screen it is looked at on, in its own units.
    design: (f32, f32),
    /// The screen the layout says it is made for, as of a state of the code.
    made_for: Option<Design>,
    made_for_code: Option<u64>,
    stat: StaticPreview,
    /// The code and the room that the live preview was built from.
    live_for: Option<(u64, (f32, f32))>,
    live: Option<LivePreview>,
    live_error: Option<String>,
}

struct Frame {
    header: Rect,
    banner: Option<Rect>,
    tree: Rect,
    surface: Rect,
    inspector: Rect,
}

/// The designer for one layout.
pub struct DesignerView {
    session: DesignerSession,
    actions: Vec<DesignerAction>,
    status: Option<Notice>,

    zoom: f32,
    pan: Vec2,
    surface: Cell<Rect>,
    cache: RefCell<Cache>,

    pane: Pane,
    collapsed: HashSet<String>,
    tree_scroll: f32,
    tree_scroll_ease: ScrollEase,
    inspector_scroll: f32,
    inspector_scroll_ease: ScrollEase,
    menu_scroll_ease: ScrollEase,
    hover_button: Option<Button>,
    hover_row: Option<String>,
    hover_prop: Option<String>,
    hover_surface: Option<String>,
    menu: Option<Menu>,
    edit: Option<Edit>,
    drag: Option<Drag>,
    last_click: Option<(Instant, String)>,
    nudged: Option<(Instant, u64)>,
    gestures: u64,

    /// What the HIDL server said about the layout, and what is waiting to be asked of it.
    wire: ServiceModel,
    pending_since: Option<Instant>,
    revision_seen: (u64, Instant),
    /// The changes the server is asked for after the one it is making.
    waiting: VecDeque<Change>,
    /// The id of what was pasted, to select it when the tree with it is there.
    made: Option<String>,
    follow_caret: bool,
    last_caret: Option<WirePosition>,
    announced: Vec<String>,
    thumbs: RefCell<Thumbnails>,
    thumb_wanted: RefCell<Vec<String>>,
    thumb_roots: Vec<PathBuf>,
    grid: Option<f32>,
    smart_guides: bool,
    hover_grip: Option<Grip>,
    held: Cell<Held>,
    picker: Option<Picker>,
    slider: Option<SliderDrag>,
    /// What was last copied, as code, for a paste in this layout.
    clipboard: Option<String>,
    /// Components the canvas leaves alone.
    locked: HashSet<String>,
    /// The words the hierarchy is narrowed to, empty for all of it.
    filter: String,
    /// What is behind the screen on the canvas.
    backdrop: arranging::Backdrop,
    /// Components the canvas does not draw or pick.
    hidden: HashSet<String>,
}

impl DesignerView {
    pub fn new(session: DesignerSession) -> Self {
        Self {
            session,
            actions: Vec::new(),
            status: None,
            zoom: 0.0,
            pan: Vec2::ZERO,
            surface: Cell::new(Rect::new(0.0, 0.0, 0.0, 0.0)),
            cache: RefCell::new(Cache::default()),
            pane: Pane::Surface,
            collapsed: HashSet::new(),
            tree_scroll: 0.0,
            tree_scroll_ease: ScrollEase::new(),
            inspector_scroll: 0.0,
            inspector_scroll_ease: ScrollEase::new(),
            menu_scroll_ease: ScrollEase::new(),
            hover_button: None,
            hover_row: None,
            hover_prop: None,
            hover_surface: None,
            menu: None,
            edit: None,
            drag: None,
            last_click: None,
            nudged: None,
            gestures: 0,
            wire: ServiceModel::default(),
            pending_since: None,
            revision_seen: (0, Instant::now()),
            waiting: VecDeque::new(),
            made: None,
            follow_caret: false,
            last_caret: None,
            announced: Vec::new(),
            thumbs: RefCell::new(Thumbnails::default()),
            thumb_wanted: RefCell::new(Vec::new()),
            thumb_roots: Vec::new(),
            grid: None,
            smart_guides: true,
            hover_grip: None,
            held: Cell::new(Held::default()),
            picker: None,
            slider: None,
            clipboard: None,
            locked: HashSet::new(),
            filter: String::new(),
            backdrop: arranging::Backdrop::default(),
            hidden: HashSet::new(),
        }
    }

    /// A view of a layout's code. `path` is where it is on disk, if it is (includes of a trusted layout are read from
    /// its folder).
    pub fn open(text: impl Into<String>, path: Option<std::path::PathBuf>, trust: Trust) -> Self {
        Self::new(DesignerSession::open(text, path, trust))
    }

    pub fn session(&self) -> &DesignerSession {
        &self.session
    }

    /// For the host to change the session itself. Prefer the methods of the view, which also tell the host's own
    /// [`DesignerAction`]s.
    pub fn session_mut(&mut self) -> &mut DesignerSession {
        &mut self.session
    }

    pub fn into_session(self) -> DesignerSession {
        self.session
    }

    /// What the view wants of the app since the last call, in order.
    pub fn drain_actions(&mut self) -> Vec<DesignerAction> {
        std::mem::take(&mut self.actions)
    }

    /* The editor's document */

    /// Takes the editor's text if it changed since the designer last looked or wrote. Closes what is being typed into
    /// when the layout changes under it.
    pub fn pull_from(&mut self, document: &TextDocument) -> SyncOutcome {
        let outcome = self.session.pull_from(document);
        if outcome != SyncOutcome::Unchanged {
            self.close_transients();
        }
        outcome
    }

    /// Takes the editor's text, for a host that holds the document apart from the view. Closes what is being typed into
    /// when the layout changes under it.
    pub fn sync_text(&mut self, text: &str) -> SyncOutcome {
        let outcome = self.session.sync_text(text);
        if outcome != SyncOutcome::Unchanged {
            self.close_transients();
        }
        outcome
    }

    /// Closes what is open over a layout that changed under it.
    fn close_transients(&mut self) {
        self.edit = None;
        self.menu = None;
        self.drag = None;
        self.picker = None;
        self.slider = None;
    }

    /// Writes the designer's code into the editor's document, as one change. Says whether the document changed.
    pub fn push_to(&mut self, document: &mut TextDocument) -> bool {
        self.session.push_to(document)
    }

    /* Commands, for the app's key bindings and menus */

    pub fn set_trust(&mut self, trust: Trust) {
        self.session.set_trust(trust);
    }

    pub fn undo(&mut self) -> bool {
        let before = self.session.revision();
        let done = self.session.undo();
        self.finish(before);
        done
    }

    pub fn redo(&mut self) -> bool {
        let before = self.session.revision();
        let done = self.session.redo();
        self.finish(before);
        done
    }

    /// Adds a component of a kind: inside of the selected one if it holds things, next to it otherwise.
    pub fn add(&mut self, kind: &str) -> Option<String> {
        if !catalog::is_known_kind(kind) {
            self.say(
                &format!("{kind} is not a kind of component the layout language makes."),
                true,
            );
            return None;
        }
        let parent = self.session.primary().and_then(|part| {
            if catalog::is_container(&part.kind) {
                Some(part.name.clone())
            } else {
                part.parent().map(str::to_owned)
            }
        });
        let name = self.session.shape().unique_name(kind);
        let properties = catalog::starting_properties(kind)
            .into_iter()
            .map(|(key, written)| {
                let value = inspector::local_to_wire(&written, &key, None);
                (key, value)
            })
            .collect();
        let made = self.change(Change::Add {
            kind: kind.to_owned(),
            name: name.clone(),
            parent,
            index: None,
            properties,
        });
        made.then_some(name)
    }

    pub fn delete_selection(&mut self) {
        let names = self.session.selection().to_vec();
        if names.is_empty() {
            return;
        }
        self.change(Change::Delete { names });
    }

    /// Copies the selected component with what is in it, next to it.
    pub fn duplicate_selection(&mut self) {
        let Some(part) = self.session.primary() else {
            return;
        };
        let (name, parent) = (part.name.clone(), part.parent().map(str::to_owned));
        let Some(code) = self.code_of(&name) else {
            self.say("The HIDL server hasn't read the layout yet.", false);
            return;
        };
        let siblings = self.session.shape().children_of(parent.as_deref());
        let index = siblings.take_while(|sibling| sibling.name != name).count() + 1;
        self.change(Change::Paste {
            code,
            parent,
            index: Some(index),
            label: format!("duplicate {name}"),
        });
    }

    pub fn zoom_in(&mut self) {
        self.zoom_by(1.25);
    }

    pub fn zoom_out(&mut self) {
        self.zoom_by(0.8);
    }

    /// Fits the layout's screen to the surface again.
    pub fn zoom_fit(&mut self) {
        self.zoom = 0.0;
        self.pan = Vec2::ZERO;
    }

    /// Shows the declaration of the selected component in the editor.
    pub fn show_source(&mut self) {
        let position = self
            .session
            .primary()
            .and_then(|part| self.place_of(&part.name));
        if let Some((line, column)) = position {
            self.actions
                .push(DesignerAction::ShowSource { line, column });
        }
    }

    fn zoom_by(&mut self, factor: f32) {
        let surface = self.surface.get();
        let design = self.cache.borrow().design;
        let design = if design.0 >= 1.0 {
            design
        } else {
            USUAL_DESIGN
        };
        let current = self.effective_zoom(surface, design);
        self.zoom = (current * factor).clamp(0.05, 16.0);
        self.pan *= self.zoom / current;
    }

    /// Called after something changed the layout from inside of the view: tells the app, and shows what the session
    /// said about it.
    fn finish(&mut self, before: u64) {
        if let Some(notice) = self.session.take_notice() {
            self.status = Some(notice.clone());
            self.actions.push(DesignerAction::Status(notice));
        }
        if self.session.revision() != before
            && self.actions.last() != Some(&DesignerAction::TextChanged)
        {
            self.actions.push(DesignerAction::TextChanged);
        }
    }

    fn next_gesture(&mut self) -> u64 {
        self.gestures += 1;
        self.gestures
    }

    /* The preview */

    fn ensure_static(&self, font: &Font) {
        let revision = self.session.revision();
        let mut cache = self.cache.borrow_mut();
        if cache.revision == Some(revision) {
            return;
        }
        let code = self.session.code_revision();
        if cache.made_for_code != Some(code) {
            cache.made_for_code = Some(code);
            // While somebody types and the layout doesn't read, the last screen stays.
            if let Ok(design) = preview::made_for(self.session.text()) {
                cache.made_for = design;
            }
        }
        let design = preview::room_on(cache.made_for, self.screen_shown(cache.made_for));
        let measure = |text: &str, px: f32| {
            let size = font.measure(text, px);
            (size.x, size.y)
        };
        cache.stat = preview::build_static(self.session.shape(), design, &measure);
        cache.design = design;
        cache.revision = Some(revision);
    }

    /// The screen the layout is looked at on: the one somebody chose, or the one it is made for.
    fn screen_shown(&self, made_for: Option<Design>) -> (f32, f32) {
        let own = made_for.map_or(USUAL_DESIGN, |design| design.size.into());
        self.session.screen().unwrap_or(own)
    }

    /// The engine's own build of the layout, for a layout that is trusted and parses.
    fn ensure_live(&self) {
        let mut cache = self.cache.borrow_mut();
        if self.session.trust() != Trust::Trusted
            || self.session.is_broken()
            || !self.session.is_layout()
        {
            cache.live = None;
            cache.live_error = None;
            cache.live_for = None;
            return;
        }
        let key = (self.session.code_revision(), cache.design);
        if cache.live_for == Some(key) {
            return;
        }
        match LivePreview::build(self.session.text(), self.session.path(), cache.design) {
            Ok(live) => {
                cache.live = Some(live);
                cache.live_error = None;
            }
            Err(why) => {
                cache.live = None;
                cache.live_error = Some(why);
            }
        }
        cache.live_for = Some(key);
    }

    fn live_is_current(&self, cache: &Cache) -> bool {
        cache.live.is_some()
            && self.session.trust() == Trust::Trusted
            && cache.live_for == Some((self.session.code_revision(), cache.design))
    }

    /// The picture an image component of the surface shows, when it names one the designer can read.
    fn image_path_of(&self, name: &str) -> Option<String> {
        let part = self.session.shape().find(name)?;
        if part.kind != "image" {
            return None;
        }
        let path = ["image", "texture", "sprite", "source", "file"]
            .iter()
            .find_map(|key| part.value(key).and_then(|_| self.asset_path(name, key)))?;
        let lower = path.to_ascii_lowercase();
        ["png", "jpg", "jpeg", "qoi", "bmp", "hdr", "exr"]
            .iter()
            .any(|extension| lower.ends_with(&format!(".{extension}")))
            .then_some(path)
    }

    /// The component under a point of the layout's screen.
    fn pick(&self, point: Vec2, font: &Font) -> Option<String> {
        self.pick_any(point, font)
            .filter(|name| !self.locked.contains(name) && !self.hidden.contains(name))
    }

    fn pick_any(&self, point: Vec2, font: &Font) -> Option<String> {
        self.ensure_static(font);
        let cache = self.cache.borrow();
        if self.live_is_current(&cache) {
            let place = cache.live.as_ref().and_then(|live| live.place_under(point));
            return place.and_then(|place| self.name_written_at(place));
            return None;
        }
        cache.stat.name_at(point).map(str::to_owned)
    }

    fn name_written_at(&self, place: (usize, usize)) -> Option<String> {
        let here = |name: &str| {
            let at = self.wire.position_of(name);
            at.is_some_and(|at| (at.line as usize + 1, at.character as usize + 1) == place)
        };
        let names = self.session.shape().parts.iter().map(|part| &part.name);
        names.into_iter().find(|name| here(name)).cloned()
    }

    fn rect_of(&self, name: &str) -> Option<Rect> {
        if let Some(rect) = self.dragged_rect(name) {
            return Some(rect);
        }
        let cache = self.cache.borrow();
        if self.live_is_current(&cache) {
            let place = self
                .wire
                .position_of(name)
                .map(|at| (at.line as usize + 1, at.character as usize + 1));
            if let Some(rect) = place
                .zip(cache.live.as_ref())
                .and_then(|(place, live)| live.rect_at(place))
            {
                return Some(rect);
            }
        }
        cache.stat.node(name).map(|node| node.rect)
    }

    fn effective_zoom(&self, surface: Rect, design: (f32, f32)) -> f32 {
        if self.zoom > 0.0 {
            return self.zoom;
        }
        let inner_w = (surface.width - RULER_W - STAGE_MARGIN * 2.0).max(16.0);
        let inner_h = (surface.height - RULER_W - STAGE_MARGIN * 2.0).max(16.0);
        let fit = (inner_w / design.0).min(inner_h / design.1);
        if fit.is_finite() && fit > 0.0 {
            fit.clamp(0.05, 8.0)
        } else {
            1.0
        }
    }

    /// Where the layout's screen starts on the surface and how many pixels a layout unit is.
    fn transform(&self, surface: Rect, design: (f32, f32)) -> (Vec2, f32) {
        let zoom = self.effective_zoom(surface, design);
        let center = Vec2::new(
            surface.x + RULER_W + (surface.width - RULER_W) * 0.5,
            surface.y + RULER_W + (surface.height - RULER_W) * 0.5,
        );
        let origin = center - Vec2::new(design.0, design.1) * zoom * 0.5 + self.pan;
        (origin, zoom)
    }

    /* Geometry */

    fn banner(&self) -> Option<(String, bool, Option<(usize, usize)>)> {
        if let Some(problem) = self.session.problems().first() {
            let more = self.session.problems().len().saturating_sub(1);
            let tail = if more > 0 {
                format!("  (+{more} more)")
            } else {
                String::new()
            };
            return Some((
                format!(
                    "Line {}:{}  {}{tail}",
                    problem.line, problem.column, problem.message
                ),
                true,
                Some((
                    problem.line.saturating_sub(1),
                    problem.column.saturating_sub(1),
                )),
            ));
        }
        self.status
            .as_ref()
            .map(|notice| (notice.text.clone(), notice.is_error, None))
    }

    fn frame(&self, bounds: Rect) -> Frame {
        let header = Rect::new(bounds.x, bounds.y, bounds.width, HEADER_H);
        let mut top = bounds.y + HEADER_H;
        let banner = self
            .banner()
            .map(|_| Rect::new(bounds.x, top, bounds.width, BANNER_H));
        if banner.is_some() {
            top += BANNER_H;
        }
        let height = (bounds.y + bounds.height - top).max(0.0);
        let tree_w = TREE_W.min(bounds.width * 0.28);
        let inspector_w = INSPECTOR_W
            .min(bounds.width * 0.34)
            .max(INSPECTOR_MIN_W.min((bounds.width - tree_w - 160.0).max(0.0)));
        Frame {
            header,
            banner,
            tree: Rect::new(bounds.x, top, tree_w, height),
            surface: Rect::new(
                bounds.x + tree_w,
                top,
                (bounds.width - tree_w - inspector_w).max(0.0),
                height,
            ),
            inspector: Rect::new(
                bounds.x + bounds.width - inspector_w,
                top,
                inspector_w,
                height,
            ),
        }
    }

    /// The buttons of the header with their places. The ones there is no room for are not
    /// among them; `More` stands for those.
    fn buttons(&self, header: Rect, font: &Font) -> Vec<(Button, Rect, String, bool)> {
        let gone = self.hidden_buttons(header, font);
        self.place_buttons(header, font, &gone)
    }

    /// The buttons that left the header for the `More` menu, so that the rest do not overlap.
    fn hidden_buttons(&self, header: Rect, font: &Font) -> Vec<Button> {
        let mut gone = Vec::new();
        for leaving in LEAVE_ORDER {
            let placed = self.place_buttons(header, font, &gone);
            if Self::buttons_fit(header, &placed) {
                break;
            }
            gone.push(leaving);
        }
        gone
    }

    /// Whether no button covers another or leaves the header.
    fn buttons_fit(header: Rect, placed: &[(Button, Rect, String, bool)]) -> bool {
        let mut spans: Vec<(f32, f32)> = placed
            .iter()
            .map(|(_, rect, ..)| (rect.x, rect.x + rect.width))
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        spans.iter().all(|&(from, to)| {
            from >= header.x + TOOLBAR_PAD && to <= header.x + header.width - TOOLBAR_PAD
        }) && spans
            .windows(2)
            .all(|pair| pair[0].1 + BUTTON_GAP <= pair[1].0)
    }

    /// Every button there is, in its usual order, with what it says and whether it can be pressed.
    fn button_list(&self) -> [(Button, String, bool); 15] {
        let broken = self.session.is_broken();
        let selected = !self.session.selection().is_empty();
        let trust = match self.session.trust() {
            Trust::Untrusted => "Preview: data",
            Trust::Trusted => "Preview: live",
        };
        [
            (
                Button::Add,
                "+ Add".to_owned(),
                !broken && self.session.is_layout(),
            ),
            (
                Button::Duplicate,
                "Duplicate".to_owned(),
                !broken && selected,
            ),
            (Button::Delete, "Delete".to_owned(), !broken && selected),
            (Button::Undo, "Undo".to_owned(), self.session.can_undo()),
            (Button::Redo, "Redo".to_owned(), self.session.can_redo()),
            (
                Button::Code,
                "Code".to_owned(),
                self.session.primary().is_some(),
            ),
            (Button::Debug, "Debug (F5)".to_owned(), true),
            (Button::Trust, trust.to_owned(), true),
            (
                Button::Screen,
                "Screen".to_owned(),
                self.session.is_layout(),
            ),
            (
                Button::Backdrop,
                format!("Bg: {}", self.backdrop.label()),
                self.session.is_layout(),
            ),
            (
                Button::Guides,
                "Guides".to_owned(),
                self.session.is_layout(),
            ),
            (Button::Grid, "Grid".to_owned(), self.session.is_layout()),
            (Button::Fit, "Fit".to_owned(), true),
            (Button::ZoomIn, "+".to_owned(), true),
            (Button::ZoomOut, "\u{2212}".to_owned(), true),
        ]
    }

    fn place_buttons(
        &self,
        header: Rect,
        font: &Font,
        gone: &[Button],
    ) -> Vec<(Button, Rect, String, bool)> {
        let mut left: Vec<_> = self.button_list().into();
        let mut right = left.split_off(6);
        left.retain(|(button, ..)| !gone.contains(button));
        right.retain(|(button, ..)| !gone.contains(button));
        if !gone.is_empty() {
            right.insert(0, (Button::More, String::new(), true));
        }
        let mut out = Vec::new();
        let mut x = header.x + TOOLBAR_PAD;
        let mut last_group = None;
        for (button, label, enabled) in left {
            if last_group.is_some_and(|group| group != Self::button_group(button)) {
                x += GROUP_GAP - BUTTON_GAP;
            }
            last_group = Some(Self::button_group(button));
            let icon_w = if Self::button_icon(button).is_some() {
                18.0
            } else {
                0.0
            };
            let width = font.measure(&label, SMALL_PX).x + 16.0 + icon_w;
            out.push((
                button,
                Rect::new(x, header.y + 5.0, width, header.height - 10.0),
                label,
                enabled,
            ));
            x += width + BUTTON_GAP;
        }
        let mut right_edge = header.x + header.width - TOOLBAR_PAD;
        let mut last_group = None;
        for (button, label, enabled) in right {
            if last_group.is_some_and(|group| group != Self::button_group(button)) {
                right_edge -= GROUP_GAP - BUTTON_GAP;
            }
            last_group = Some(Self::button_group(button));
            let icon_only = matches!(button, Button::ZoomIn | Button::ZoomOut | Button::More);
            let width = if icon_only {
                header.height - 10.0
            } else {
                let icon_w = if Self::button_icon(button).is_some() {
                    18.0
                } else {
                    0.0
                };
                (font.measure(&label, SMALL_PX).x + 16.0 + icon_w).max(28.0)
            };
            right_edge -= width;
            out.push((
                button,
                Rect::new(right_edge, header.y + 5.0, width, header.height - 10.0),
                label,
                enabled,
            ));
            right_edge -= BUTTON_GAP;
        }
        out
    }

    /// The group of the toolbar a button belongs to; a divider is drawn between two groups.
    fn button_group(button: Button) -> u8 {
        match button {
            Button::Add | Button::Duplicate | Button::Delete => 0,
            Button::Undo | Button::Redo => 1,
            Button::Code => 2,
            Button::Debug | Button::Trust => 3,
            Button::Screen | Button::Backdrop | Button::Guides | Button::Grid => 4,
            Button::More => 6,
            _ => 5,
        }
    }

    fn filter_box(tree: Rect) -> Rect {
        Rect::new(
            tree.x + HEAD_PAD,
            tree.y + PANE_HEAD_H + 4.0,
            (tree.width - 2.0 * HEAD_PAD).max(0.0),
            FILTER_H - 8.0,
        )
    }

    fn tree_body(tree: Rect) -> Rect {
        Rect::new(
            tree.x,
            tree.y + PANE_HEAD_H + FILTER_H,
            tree.width,
            (tree.height - PANE_HEAD_H - FILTER_H - 18.0).max(0.0),
        )
    }

    fn inspector_body(inspector: Rect) -> Rect {
        Rect::new(
            inspector.x,
            inspector.y + PANE_HEAD_H,
            inspector.width,
            (inspector.height - PANE_HEAD_H - FOOT_H).max(0.0),
        )
    }

    /// The rows of the hierarchy that are shown: what is inside of a folded component is not.
    fn visible_tree(&self) -> Vec<super::session::TreeRow> {
        let mut out = Vec::new();
        let mut hidden_below: Option<usize> = None;
        for row in self.filtered_tree() {
            if let Some(depth) = hidden_below {
                if row.depth > depth {
                    continue;
                }
                hidden_below = None;
            }
            if row.has_children && self.collapsed.contains(&row.name) {
                hidden_below = Some(row.depth);
            }
            out.push(row);
        }
        out
    }

    fn inspector_rows(&self) -> Vec<Row> {
        let Some(part) = self.session.primary() else {
            let mut rows = vec![Row::Section("Screen"), Row::Screen];
            if let Some(design) = self.cache.borrow().made_for {
                let how = match design.fit {
                    UiFit::Contain => "keeps its proportions",
                    UiFit::Stretch => "fills the screen",
                };
                rows.push(Row::Note(format!("Made for {}, {how}", size_text(design.size.into()))));
            }
            rows.push(Row::Note("Select a component to see its properties.".to_owned()));
            return rows;
        };
        let mut rows = vec![Row::Title, Row::Name];
        if self.session.is_layout() {
            rows.push(Row::Readout);
        }
        if self.has_style_row() {
            rows.push(Row::Style);
        }
        rows.push(Row::Section("Properties"));
        let known = catalog::inspector_properties(&part.kind);
        for key in &known {
            rows.push(Row::Prop {
                key: key.clone(),
                set: part.value(key).is_some(),
            });
            self.detail_rows(part, key, &mut rows);
        }
        let extras: Vec<&String> = part
            .properties
            .iter()
            .map(|(key, _)| key)
            .filter(|key| !known.contains(key))
            .collect();
        if !extras.is_empty() {
            rows.push(Row::Section("Also set"));
            for key in extras {
                rows.push(Row::Prop {
                    key: key.clone(),
                    set: true,
                });
                self.detail_rows(part, key, &mut rows);
            }
        }
        if self.session.selection().len() > 1 {
            rows.push(Row::Note(format!(
                "{} components are selected; this is {}.",
                self.session.selection().len(),
                part.name
            )));
        }
        rows
    }

    /// The rows under a property that say more about its value: what a `$key` says, the picture a path is.
    fn detail_rows(&self, part: &LayoutPart, key: &str, rows: &mut Vec<Row>) {
        match self.editor_of(part, key) {
            Editor::Locale if self.locale_detail(&part.name, key).is_some() => {
                rows.push(Row::Locale(key.to_owned()))
            }
            Editor::Asset => {
                if let Some(path) = self.asset_path(&part.name, key) {
                    rows.push(Row::Thumb(path));
                }
            }
            _ => {}
        }
    }

    fn row_height(row: &Row) -> f32 {
        match row {
            Row::Title => 48.0,
            Row::Section(_) => 30.0,
            Row::Note(_) => 32.0,
            Row::Readout => editors::READOUT_H,
            Row::Locale(_) => editors::LOCALE_H,
            Row::Thumb(_) => editors::THUMB_H,
            _ => PROP_H,
        }
    }

    fn inspector_items(&self, body: Rect) -> Vec<(Row, Rect)> {
        let mut y = body.y - self.inspector_scroll;
        let mut out = Vec::new();
        for row in self.inspector_rows() {
            let height = Self::row_height(&row);
            out.push((row, Rect::new(body.x, y, body.width, height)));
            y += height;
        }
        out
    }

    fn inspector_content_height(&self) -> f32 {
        self.inspector_rows().iter().map(Self::row_height).sum()
    }

    fn value_cell(row: Rect) -> Rect {
        let label = (row.width * 0.36).round().clamp(72.0, 112.0);
        Rect::new(
            row.x + label,
            row.y + 2.0,
            (row.width - label - SECTION_PAD - 20.0 - PAD).max(0.0),
            row.height - 4.0,
        )
    }

    fn clear_cell(row: Rect) -> Rect {
        Rect::new(
            row.x + row.width - SECTION_PAD - 18.0,
            row.y + 4.0,
            18.0,
            row.height - 8.0,
        )
    }

    /* Editing a value */

    fn typed_form(field: Field, raw: &str) -> String {
        match (field, values::parse_literal(raw)) {
            (Field::Text | Field::TextAsTyped, Literal::Text(text)) => text.replace('\n', "\\n"),
            (Field::Vector(_), Literal::Vector(numbers)) => numbers
                .iter()
                .map(|n| values::write_number(*n))
                .collect::<Vec<_>>()
                .join(", "),
            (Field::Word | Field::Name, Literal::Text(text) | Literal::Name(text)) => text,
            _ => raw.lines().next().unwrap_or("").trim().to_owned(),
        }
    }

    fn begin_edit(&mut self, target: Target) {
        let gesture = self.next_gesture();
        let (field, buffer) = match &target {
            Target::Rename(name) => (Field::Code, name.clone()),
            Target::Filter => (Field::Code, self.filter.clone()),
            Target::LocaleKey(key) => (Field::Code, key.clone()),
            Target::Screen => {
                let (w, h) = self.screen_shown(self.cache.borrow().made_for);
                (
                    Field::Vector(2),
                    format!(
                        "{}, {}",
                        values::write_number(w.into()),
                        values::write_number(h.into())
                    ),
                )
            }
            Target::Property { owner, key } => {
                let part = self.session.shape().find(owner);
                let raw = part.and_then(|part| part.value(key)).unwrap_or("");
                let literal = (!raw.is_empty()).then(|| values::parse_literal(raw));
                let field = catalog::field_for(key, literal.as_ref());
                (field, Self::typed_form(field, raw))
            }
        };
        let cursor = buffer.len();
        self.edit = Some(Edit {
            target,
            field,
            anchor: (!buffer.is_empty()).then_some(0),
            buffer,
            cursor,
            gesture,
        });
    }

    /// Writes what was typed. A value that doesn't fit keeps the field open with the reason.
    fn commit_edit(&mut self) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        if edit.target == Target::Filter {
            self.set_tree_filter(edit.buffer.trim());
            return;
        }
        if let Target::LocaleKey(from) = &edit.target {
            let to = edit.buffer.trim().trim_start_matches('$').to_owned();
            if !to.is_empty() && to != *from {
                self.rename_locale_key(from, &to);
            }
            return;
        }
        let result = match &edit.target {
            Target::Screen => {
                values::from_field(Field::Vector(2), &edit.buffer).and_then(|written| {
                    let screen = values::parse_literal(&written).as_pair();
                    match screen.filter(|(width, height)| *width >= 1.0 && *height >= 1.0) {
                        Some(screen) => Ok(self.session.set_screen(Some(screen))),
                        None => {
                            Err("the screen has to be bigger than nothing either way".to_owned())
                        }
                    }
                })
            }
            _ => self.typed_change(&edit).map(|change| {
                if let Some(change) = change {
                    self.change(change);
                }
            }),
        };
        if let Err(why) = result {
            self.status = Some(Notice {
                text: why,
                is_error: true,
            });
            self.edit = Some(edit);
        }
    }

    /// What typing into a field changes, or why it can't be that.
    fn typed_change(&self, edit: &Edit) -> Result<Option<Change>, String> {
        Ok(match &edit.target {
            Target::Rename(from) => {
                let to = edit.buffer.trim();
                if !to.is_empty() && !super::shape::is_valid_name(to) {
                    return Err(format!("{to} can't be the name of a component."));
                }
                (!to.is_empty() && to != from).then(|| Change::Rename {
                    from: from.clone(),
                    to: to.to_owned(),
                })
            }
            Target::Property { owner, key } => {
                if edit.buffer.trim().is_empty() {
                    let clear = self
                        .session
                        .shape()
                        .find(owner)
                        .is_some_and(|part| part.value(key).is_some())
                        .then(|| Change::Clear {
                            owner: owner.clone(),
                            key: key.clone(),
                        });
                    return Ok(clear);
                }
                let existing = self.current_typed(owner, key);
                let typed = edit.buffer.trim();
                let color = inspector::is_color_property(key)
                    .then(|| wire::parse_color_literal(typed))
                    .flatten();
                let value = match color {
                    Some(rgba) => WireValue::Color {
                        rgba,
                        literal: wire::color_literal(rgba),
                    },
                    None => inspector::local_to_wire(
                        &values::from_field(edit.field, typed)?,
                        key,
                        existing,
                    ),
                };
                Some(Change::Set {
                    owner: owner.clone(),
                    key: key.clone(),
                    value,
                    gesture: Some(edit.gesture),
                })
            }
            Target::Screen | Target::Filter | Target::LocaleKey(_) => None,
        })
    }

    fn start_property(&mut self, owner: &str, key: &str) {
        let Some(part) = self.session.shape().find(owner) else {
            return;
        };
        if key.starts_with("on_") {
            return;
        }
        let raw = part.value(key).map(str::to_owned);
        let literal = raw.as_deref().map(values::parse_literal);
        if literal.as_ref().is_some_and(Literal::is_code) {
            self.status = Some(Notice {
                text: format!("{key} is code. Change it in the code."),
                is_error: false,
            });
            return;
        }
        let field = catalog::field_for(key, literal.as_ref());
        match field {
            Field::Bool => self.toggle_checkbox(owner, key),
            _ => self.begin_edit(Target::Property {
                owner: owner.to_owned(),
                key: key.to_owned(),
            }),
        }
    }

    /// The screens a layout is commonly designed for.
    fn open_screen_menu(&mut self, anchor: Rect) {
        let now = self.session.screen();
        let own = self.cache.borrow().made_for.map(|design| MenuItem {
            label: format!("Made for {}", size_text(design.size.into())),
            detail: String::new(),
            action: Some(MenuAction::OwnScreen),
            current: now.is_none(),
        });
        let presets = arrange::SCREEN_PRESETS
            .iter()
            .map(|(name, (width, height))| MenuItem {
                label: (*name).to_owned(),
                detail: String::new(),
                action: Some(MenuAction::Screen {
                    width: *width,
                    height: *height,
                }),
                current: now == Some((*width, *height)),
            });
        let items = own.into_iter().chain(presets).collect();
        self.menu = Some(Menu {
            anchor,
            width: 260.0,
            items,
            scroll: 0.0,
            hover: None,
        });
    }

    fn open_add_menu(&mut self, anchor: Rect) {
        let mut items = Vec::new();
        for (group, kinds) in catalog::PALETTE_GROUPS {
            items.push(MenuItem {
                label: (*group).to_owned(),
                detail: String::new(),
                action: None,
                current: false,
            });
            for kind in *kinds {
                items.push(MenuItem {
                    label: (*kind).to_owned(),
                    detail: catalog::describe_kind(kind).to_owned(),
                    action: Some(MenuAction::Add((*kind).to_owned())),
                    current: false,
                });
            }
        }
        self.menu = Some(Menu {
            anchor,
            width: 340.0,
            items,
            scroll: 0.0,
            hover: None,
        });
    }

    /// The menu of what the header has no room for. What cannot be pressed now is left out.
    fn open_more_menu(&mut self, header: Rect, font: &Font, anchor: Rect) {
        let gone = self.hidden_buttons(header, font);
        let items: Vec<MenuItem> = self
            .button_list()
            .into_iter()
            .filter(|(button, _, enabled)| *enabled && gone.contains(button))
            .map(|(button, label, _)| {
                let (label, detail) = match button {
                    Button::Add => ("Add Component".to_owned(), ""),
                    Button::Duplicate => (label, "Ctrl+D"),
                    Button::Delete => (label, "Del"),
                    Button::Undo => (label, "Ctrl+Z"),
                    Button::Redo => (label, crate::settings::REDO),
                    Button::Code => ("Show in Code".to_owned(), ""),
                    Button::ZoomIn => ("Zoom In".to_owned(), ""),
                    Button::ZoomOut => ("Zoom Out".to_owned(), ""),
                    Button::Fit => ("Fit to Window".to_owned(), ""),
                    Button::Debug => ("Debug".to_owned(), "F5"),
                    _ => (label, ""),
                };
                MenuItem {
                    label,
                    detail: detail.to_owned(),
                    action: Some(MenuAction::Button(button, anchor)),
                    current: self.button_is_on(button),
                }
            })
            .collect();
        self.menu = Some(Menu {
            anchor,
            width: 240.0,
            items,
            scroll: 0.0,
            hover: None,
        });
    }

    /// Whether a button that switches something shows it as switched on.
    fn button_is_on(&self, button: Button) -> bool {
        match button {
            Button::Trust => self.session.trust() == Trust::Trusted,
            Button::Grid => self.grid.is_some(),
            Button::Guides => self.smart_guides,
            Button::Backdrop => self.backdrop != arranging::Backdrop::Dark,
            _ => false,
        }
    }

    fn menu_rect(menu: &Menu, bounds: Rect) -> Rect {
        let height = (menu.items.len() as f32 * MENU_ROW_H)
            .min(360.0)
            .min(bounds.height - 8.0)
            .max(MENU_ROW_H);
        let width = menu.width.min(bounds.width);
        let mut x = menu.anchor.x;
        let mut y = menu.anchor.y + menu.anchor.height + 2.0;
        if x + width > bounds.x + bounds.width {
            x = (bounds.x + bounds.width - width).max(bounds.x);
        }
        if y + height > bounds.y + bounds.height {
            y = (menu.anchor.y - height - 2.0).max(bounds.y);
        }
        Rect::new(x, y, width, height)
    }

    fn run_menu(&mut self, action: MenuAction) {
        match action {
            MenuAction::Add(kind) => {
                let _ = self.add(&kind);
            }
            MenuAction::Word { owner, key, word } => {
                // Another anchor moves the component's `pos` so it stays where it is
                if key == "anchor" {
                    if let Some(change) = self.rebased_anchor(&owner, &word) {
                        self.change(change);
                        return;
                    }
                }
                self.change(Change::Set {
                    owner,
                    key,
                    value: WireValue::Word(word),
                    gesture: None,
                });
            }
            MenuAction::Style { owner, style } => {
                self.change(Change::SetStyle { owner, style });
            }
            MenuAction::Command(command) => self.run_command(command),
            MenuAction::Button(button, anchor) => self.press_button(button, anchor),
            MenuAction::Screen { width, height } => {
                self.session.set_screen(Some((width, height)));
            }
            MenuAction::OwnScreen => self.session.set_screen(None),
        }
    }

    /* Moving things on the surface */

    fn position_of(&self, name: &str) -> Option<(f32, f32)> {
        // From where it will be, when it is on its way already
        let literal = match self.coming(name, "pos") {
            Some(value) => Some(values::parse_literal(&value.source())),
            None => self.session.literal(name, "pos"),
        };
        match literal {
            None => Some((0.0, 0.0)),
            Some(Literal::Vector(numbers)) if numbers.len() == 2 => {
                Some((numbers[0] as f32, numbers[1] as f32))
            }
            _ => None,
        }
    }

    fn set_position(&mut self, name: &str, x: f32, y: f32, gesture: u64) {
        let existing = self.current_typed(name, "pos").cloned();
        let value = inspector::pair_like(
            existing.as_ref(),
            (f64::from(x.round()), f64::from(y.round())),
            false,
        );
        self.change(Change::Set {
            owner: name.to_owned(),
            key: "pos".to_owned(),
            value,
            gesture: Some(gesture),
        });
    }

    fn nudge(&mut self, dx: f32, dy: f32) {
        let Some(name) = self.session.primary().map(|part| part.name.clone()) else {
            return;
        };
        let Some((x, y)) = self.position_of(&name) else {
            self.status = Some(Notice {
                text: "pos is code. Change it in the code.".to_owned(),
                is_error: false,
            });
            return;
        };
        let now = Instant::now();
        let gesture = match self.nudged {
            Some((at, gesture)) if now.duration_since(at).as_secs_f32() < 0.8 => gesture,
            _ => self.next_gesture(),
        };
        self.nudged = Some((now, gesture));
        self.set_position(&name, x + dx, y - dy, gesture);
    }

    /* The hierarchy */

    fn drop_at(
        &self,
        rows: &[super::session::TreeRow],
        body: Rect,
        point: Vec2,
        moving: &str,
    ) -> Option<Place> {
        if !body.contains(point) {
            return None;
        }
        let index = ((point.y - body.y + self.tree_scroll) / ROW_H).floor();
        if index < 0.0 || index as usize >= rows.len() {
            return None;
        }
        let row = &rows[index as usize];
        if row.name == moving || self.session.shape().is_inside(&row.name, moving) {
            return None;
        }
        let into = catalog::is_container(&row.kind);
        let within = (point.y - body.y + self.tree_scroll) / ROW_H - index;
        Some(if within < 0.25 {
            Place::Before(row.name.clone())
        } else if within > 0.75 {
            Place::After(row.name.clone())
        } else if into {
            Place::Into(row.name.clone())
        } else if within < 0.5 {
            Place::Before(row.name.clone())
        } else {
            Place::After(row.name.clone())
        })
    }

    fn drop_component(&mut self, moving: &str, target: Place) {
        let shape = self.session.shape();
        let (parent, index) = match &target {
            Place::Into(name) => {
                let count = shape
                    .children_of(Some(name.as_str()))
                    .filter(|part| part.name != moving)
                    .count();
                (Some(name.clone()), count)
            }
            Place::Before(name) | Place::After(name) => {
                let Some(part) = shape.find(name) else {
                    return;
                };
                let parent = part.parent().map(str::to_owned);
                let siblings: Vec<&str> = shape
                    .children_of(parent.as_deref())
                    .map(|part| part.name.as_str())
                    .filter(|sibling| *sibling != moving)
                    .collect();
                let at = siblings
                    .iter()
                    .position(|sibling| *sibling == name.as_str())
                    .unwrap_or(siblings.len());
                (
                    parent,
                    if matches!(target, Place::After(_)) {
                        at + 1
                    } else {
                        at
                    },
                )
            }
        };
        self.change(Change::Move {
            name: moving.to_owned(),
            parent,
            index,
        });
    }

    fn select_with(&mut self, name: &str, additive: bool) {
        if additive {
            self.session.toggle_selected(name);
        } else {
            self.session.select(Some(name));
        }
        self.inspector_scroll = 0.0;
        self.inspector_scroll_ease.stop();
    }

    fn double_click(&mut self, name: &str) -> bool {
        let now = Instant::now();
        let hit = matches!(&self.last_click, Some((at, last))
            if last == name && now.duration_since(*at).as_secs_f32() < DOUBLE_CLICK_SECONDS);
        self.last_click = if hit {
            None
        } else {
            Some((now, name.to_owned()))
        };
        hit
    }

    /* Input */

    fn on_move(&mut self, ctx: &mut EventCtx, frame: &Frame, point: Vec2, held: Held) -> bool {
        if let Some(menu) = &mut self.menu {
            let rect = Self::menu_rect(menu, ctx.bounds);
            let hover = rect
                .contains(point)
                .then(|| ((point.y - rect.y + menu.scroll) / MENU_ROW_H).floor() as usize)
                .filter(|index| *index < menu.items.len());
            let changed = menu.hover != hover;
            menu.hover = hover;
            return changed;
        }

        match self.drag.clone() {
            Some(Drag::Pan { from, pan }) => {
                self.pan = pan + (point - from);
                return true;
            }
            Some(Drag::Frame(drag)) => {
                self.drag_frame(*drag, point, frame.surface, held);
                return true;
            }
            Some(Drag::Marquee(marquee)) => {
                self.update_marquee(marquee, point);
                return true;
            }
            Some(Drag::Slider) => {
                self.move_slider(point.x);
                return true;
            }
            Some(Drag::Picker) => {
                self.picker_move(point, ctx.bounds);
                return true;
            }
            Some(Drag::Tree {
                name,
                from,
                started,
                ..
            }) => {
                let started = started || (point - from).length() >= DRAG_START;
                let over = if started {
                    let rows = self.visible_tree();
                    self.drop_at(&rows, Self::tree_body(frame.tree), point, &name)
                } else {
                    None
                };
                self.drag = Some(Drag::Tree {
                    name,
                    from,
                    started,
                    over,
                });
                return true;
            }
            None => {}
        }

        let mut dirty = false;
        let ui_font = Font::ui();
        let buttons = self.buttons(frame.header, &ui_font);
        let hover_button = buttons
            .iter()
            .find(|(_, rect, _, enabled)| *enabled && rect.contains(point))
            .map(|(button, ..)| *button);
        dirty |= hover_button != self.hover_button;
        self.hover_button = hover_button;

        let tree_body = Self::tree_body(frame.tree);
        let hover_row = if tree_body.contains(point) {
            let rows = self.visible_tree();
            let index = ((point.y - tree_body.y + self.tree_scroll) / ROW_H).floor();
            (index >= 0.0)
                .then(|| rows.get(index as usize).map(|row| row.name.clone()))
                .flatten()
        } else {
            None
        };
        dirty |= hover_row != self.hover_row;
        self.hover_row = hover_row;

        let body = Self::inspector_body(frame.inspector);
        let hover_prop = if body.contains(point) {
            self.inspector_items(body)
                .into_iter()
                .find_map(|(row, rect)| match row {
                    Row::Prop { key, .. } if rect.contains(point) => Some(key),
                    _ => None,
                })
        } else {
            None
        };
        dirty |= hover_prop != self.hover_prop;
        self.hover_prop = hover_prop;

        let hover_surface = if frame.surface.contains(point) && self.session.is_layout() {
            self.ensure_static(&ctx.font);
            let design = self.cache.borrow().design;
            let has_reason = self.surface_reason(&self.cache.borrow()).is_some();
            let (_, pct_r, fit_r, one_r) = Self::zoom_pill_rects(frame.surface, has_reason);
            if fit_r.contains(point) {
                self.zoom_fit();
                return true;
            }
            if one_r.contains(point) {
                self.zoom = 1.0;
                self.pan = Vec2::ZERO;
                return true;
            }
            if pct_r.contains(point) {
                self.zoom_fit();
                return true;
            }
            let (origin, zoom) = self.transform(frame.surface, design);
            self.pick((point - origin) / zoom, &ctx.font)
        } else {
            None
        };
        dirty |= hover_surface != self.hover_surface;
        self.hover_surface = hover_surface;

        let grip = if frame.surface.contains(point) && self.menu.is_none() && self.picker.is_none()
        {
            Some(self.grip_under(frame.surface, point)).filter(|grip| !grip.is_none())
        } else {
            None
        };
        dirty |= grip != self.hover_grip;
        self.hover_grip = grip;
        dirty
    }

    fn on_press(
        &mut self,
        ctx: &mut EventCtx,
        frame: &Frame,
        event: &Event,
        button: MouseButton,
        point: Vec2,
    ) -> bool {
        let additive =
            event.modifiers.control || event.modifiers.shift || event.modifiers.super_key;

        if self.picker.is_some() {
            return self.picker_press(ctx, point);
        }

        if let Some(menu) = self.menu.clone() {
            let rect = Self::menu_rect(&menu, ctx.bounds);
            self.menu = None;
            if rect.contains(point) {
                let index = ((point.y - rect.y + menu.scroll) / MENU_ROW_H).floor();
                if index >= 0.0 {
                    if let Some(MenuItem {
                        action: Some(action),
                        ..
                    }) = menu.items.get(index as usize).cloned()
                    {
                        self.run_menu(action);
                    }
                }
            }
            return true;
        }

        if button == MouseButton::Right {
            return self.open_context_menu(&ctx.font, frame.surface, point);
        }
        if button == MouseButton::Middle {
            self.drag = Some(Drag::Pan {
                from: point,
                pan: self.pan,
            });
            ctx.capture();
            return true;
        }
        if button != MouseButton::Left {
            return false;
        }

        // What is being typed into ends when the press is anywhere but in it
        if self.edit.is_some() {
            let inside = Self::inspector_body(frame.inspector).contains(point)
                && self
                    .inspector_items(Self::inspector_body(frame.inspector))
                    .iter()
                    .any(|(row, rect)| {
                        matches!(row, Row::Prop { .. } | Row::Name | Row::Screen)
                            && Self::value_cell(*rect).contains(point)
                    });
            if !inside {
                self.commit_edit();
                if self.edit.is_some() {
                    return true;
                }
            }
        }

        if let Some((_, _, goto)) = self
            .banner()
            .filter(|_| frame.banner.is_some_and(|rect| rect.contains(point)))
        {
            match goto {
                Some((line, column)) => self
                    .actions
                    .push(DesignerAction::ShowSource { line, column }),
                None => self.status = None,
            }
            return true;
        }

        if frame.header.contains(point) {
            let ui_font = Font::ui();
            let hit = self
                .buttons(frame.header, &ui_font)
                .into_iter()
                .find(|(_, rect, _, enabled)| *enabled && rect.contains(point));
            if let Some((button, rect, ..)) = hit {
                if button == Button::More {
                    self.open_more_menu(frame.header, &ui_font, rect);
                } else {
                    self.press_button(button, rect);
                }
            }
            return true;
        }

        if frame.tree.contains(point) {
            self.pane = Pane::Tree;
            let body = Self::tree_body(frame.tree);
            if Self::filter_box(frame.tree).contains(point) {
                self.begin_edit(Target::Filter);
                return true;
            }
            if !body.contains(point) {
                return true;
            }
            let rows = self.visible_tree();
            let index = ((point.y - body.y + self.tree_scroll) / ROW_H).floor();
            let Some(row) = (index >= 0.0).then(|| rows.get(index as usize)).flatten() else {
                self.session.clear_selection();
                return true;
            };
            let name = row.name.clone();
            // The lock and the eye at the right of the row
            if point.x >= body.x + body.width - ICON_W {
                if !self.locked.remove(&name) {
                    self.locked.insert(name);
                }
                return true;
            }
            if point.x >= body.x + body.width - 2.0 * ICON_W {
                self.toggle_hidden(&name);
                return true;
            }
            let chevron_x = body.x + HEAD_PAD + row.depth as f32 * INDENT_W;
            if row.has_children && point.x >= chevron_x - 2.0 && point.x < chevron_x + INDENT_W {
                if !self.collapsed.remove(&name) {
                    self.collapsed.insert(name);
                }
                return true;
            }
            if self.double_click(&name) {
                self.begin_edit(Target::Rename(name));
                return true;
            }
            self.select_with(&name, additive);
            self.drag = Some(Drag::Tree {
                name,
                from: point,
                started: false,
                over: None,
            });
            ctx.capture();
            return true;
        }

        if frame.inspector.contains(point) {
            self.pane = Pane::Inspector;
            let body = Self::inspector_body(frame.inspector);
            if !body.contains(point) {
                return true;
            }
            let owner = self.session.primary().map(|part| part.name.clone());
            for (row, rect) in self.inspector_items(body) {
                if !rect.contains(point) {
                    continue;
                }
                match row {
                    Row::Name => {
                        if let Some(owner) = owner.clone() {
                            self.begin_edit(Target::Rename(owner));
                        }
                    }
                    Row::Screen => self.begin_edit(Target::Screen),
                    Row::Style => {
                        if let Some(owner) = owner.clone() {
                            self.open_style_menu(&owner, Self::value_cell(rect));
                        }
                    }
                    Row::Prop { key, set } => {
                        let Some(owner) = owner.clone() else {
                            return true;
                        };
                        if set && Self::clear_cell(rect).contains(point) {
                            self.change(Change::Clear { owner, key });
                        } else {
                            self.press_property(ctx, &owner, &key, Self::value_cell(rect), point);
                        }
                    }
                    _ => {}
                }
                break;
            }
            return true;
        }

        if frame.surface.contains(point) {
            self.pane = Pane::Surface;
            ctx.capture();
            if !self.session.is_layout() {
                return true;
            }
            self.ensure_static(&ctx.font);
            // A handle of the selected component resizes it
            let grip = self.grip_under(frame.surface, point);
            if !grip.is_none() {
                if let Some(name) = self.handled() {
                    self.begin_frame(&name, grip, point);
                }
                return true;
            }
            let design = self.cache.borrow().design;
            let has_reason = self.surface_reason(&self.cache.borrow()).is_some();
            let (_, pct_r, fit_r, one_r) = Self::zoom_pill_rects(frame.surface, has_reason);
            if fit_r.contains(point) {
                self.zoom_fit();
                return true;
            }
            if one_r.contains(point) {
                self.zoom = 1.0;
                self.pan = Vec2::ZERO;
                return true;
            }
            if pct_r.contains(point) {
                self.zoom_fit();
                return true;
            }
            let (origin, zoom) = self.transform(frame.surface, design);
            match self.pick((point - origin) / zoom, &ctx.font) {
                Some(name) => {
                    if self.double_click(&name) {
                        self.show_source();
                        return true;
                    }
                    if additive {
                        self.session.toggle_selected(&name);
                    } else {
                        self.session.select(Some(&name));
                        self.begin_frame(&name, Grip::NONE, point);
                    }
                }
                None => {
                    // Over nothing: a drag selects what it covers, and a click selects nothing
                    self.drag = Some(Drag::Marquee(Marquee {
                        from: point,
                        now: point,
                        additive,
                        started: false,
                    }));
                }
            }
            return true;
        }
        false
    }

    fn on_release(&mut self, ctx: &mut EventCtx, surface: Rect) -> bool {
        ctx.release();
        match self.drag.take() {
            Some(Drag::Tree {
                name,
                started: true,
                over: Some(target),
                ..
            }) => {
                self.drop_component(&name, target);
                true
            }
            Some(Drag::Frame(drag)) => {
                self.finish_frame(*drag);
                true
            }
            Some(Drag::Marquee(marquee)) => {
                self.finish_marquee(marquee, surface);
                true
            }
            Some(Drag::Slider) => {
                self.end_slider();
                true
            }
            Some(Drag::Picker) => {
                self.picker_release();
                true
            }
            Some(_) => true,
            None => false,
        }
    }

    /// A press on the value of a property of the inspector: what happens is what the property is edited with.
    fn press_property(
        &mut self,
        ctx: &mut EventCtx,
        owner: &str,
        key: &str,
        cell: Rect,
        point: Vec2,
    ) {
        let Some(editor) = self
            .session
            .shape()
            .find(owner)
            .map(|part| self.editor_of(part, key))
        else {
            return;
        };
        match editor {
            Editor::Locked(reason) => self.say(&reason, false),
            Editor::Slider(spec) => {
                let (track, number) = Self::slider_cells(cell);
                if number.contains(point) {
                    self.start_property(owner, key);
                } else {
                    self.begin_slider(owner, key, spec, track, point.x);
                    ctx.capture();
                }
            }
            Editor::Color => self.open_picker(owner, key, cell),
            Editor::Choice(words) => self.open_choice_menu(owner, key, &words, cell),
            Editor::Checkbox => self.toggle_checkbox(owner, key),
            _ => self.start_property(owner, key),
        }
    }

    fn toggle_checkbox(&mut self, owner: &str, key: &str) {
        let default = matches!(key, "visible" | "enabled");
        let now = match self.current_typed(owner, key) {
            Some(WireValue::Bool(on)) => *on,
            _ => self
                .session
                .literal(owner, key)
                .and_then(|literal| literal.as_bool())
                .unwrap_or(default),
        };
        self.change(Change::Set {
            owner: owner.to_owned(),
            key: key.to_owned(),
            value: WireValue::Bool(!now),
            gesture: None,
        });
    }

    fn press_button(&mut self, button: Button, rect: Rect) {
        match button {
            Button::Add => self.open_add_menu(rect),
            Button::Duplicate => self.duplicate_selection(),
            Button::Delete => self.delete_selection(),
            Button::Undo => {
                self.undo();
            }
            Button::Redo => {
                self.redo();
            }
            Button::Code => self.show_source(),
            Button::ZoomIn => self.zoom_in(),
            Button::ZoomOut => self.zoom_out(),
            Button::Fit => self.zoom_fit(),
            Button::Screen => self.open_screen_menu(rect),
            Button::Grid => self.toggle_grid(),
            Button::Guides => self.toggle_smart_guides(),
            Button::Backdrop => self.cycle_backdrop(),
            Button::Debug => self.actions.push(DesignerAction::DebugLayout),
            // Pressed with the header's place, which `on_press` has.
            Button::More => {}
            Button::Trust => match self.session.trust() {
                Trust::Untrusted => self.actions.push(DesignerAction::RequestTrust),
                Trust::Trusted => self.session.set_trust(Trust::Untrusted),
            },
        }
    }

    fn on_scroll(
        &mut self,
        ctx: &mut EventCtx,
        frame: &Frame,
        event: &Event,
        delta: Vec2,
        immediate: bool,
    ) -> bool {
        let point = event.mouse;
        if let Some(menu) = &mut self.menu {
            let rect = Self::menu_rect(menu, ctx.bounds);
            let limit = (menu.items.len() as f32 * MENU_ROW_H - rect.height).max(0.0);
            if immediate {
                menu.scroll = (menu.scroll - delta.y).clamp(0.0, limit);
                self.menu_scroll_ease.stop();
            } else {
                self.menu_scroll_ease.wheel(menu.scroll, -delta.y, limit);
                ctx.request_smooth();
            }
            return true;
        }
        if frame.tree.contains(point) {
            let body = Self::tree_body(frame.tree);
            let limit = (self.visible_tree().len() as f32 * ROW_H - body.height).max(0.0);
            if immediate {
                self.tree_scroll = (self.tree_scroll - delta.y).clamp(0.0, limit);
                self.tree_scroll_ease.stop();
            } else {
                self.tree_scroll_ease
                    .wheel(self.tree_scroll, -delta.y, limit);
                ctx.request_smooth();
            }
            return true;
        }
        if frame.inspector.contains(point) {
            let body = Self::inspector_body(frame.inspector);
            let limit = (self.inspector_content_height() - body.height).max(0.0);
            if immediate {
                self.inspector_scroll = (self.inspector_scroll - delta.y).clamp(0.0, limit);
                self.inspector_scroll_ease.stop();
            } else {
                self.inspector_scroll_ease
                    .wheel(self.inspector_scroll, -delta.y, limit);
                ctx.request_smooth();
            }
            return true;
        }
        if frame.surface.contains(point) {
            if event.modifiers.control || event.modifiers.super_key {
                if matches!(&event.event, InputEvent::Scroll(scroll) if scroll.glides()) {
                    return true;
                }
                self.zoom_at(frame.surface, point, (delta.y * 0.0025).exp());
            } else if event.modifiers.shift {
                self.pan.x += delta.y + delta.x;
            } else {
                self.pan += delta;
            }
            return true;
        }
        false
    }

    /// Makes the layout larger by a factor. What is under the point stays there.
    fn zoom_at(&mut self, surface: Rect, point: Vec2, factor: f32) {
        let design = self.cache.borrow().design;
        let design = if design.0 >= 1.0 { design } else { USUAL_DESIGN };
        let (origin, zoom) = self.transform(surface, design);
        let next = (zoom * factor).clamp(0.05, 16.0);
        let keep = point - (point - origin) * (next / zoom);
        self.zoom = next;
        let (moved, _) = self.transform(surface, design);
        self.pan += keep - moved;
    }

    fn on_text_key(&mut self, key: Key, event: &Event) -> bool {
        let primary = event.modifiers.control || event.modifiers.super_key;
        let shift = event.modifiers.shift;
        let Some(edit) = self.edit.as_mut() else {
            return false;
        };
        match key {
            Key::Escape => {
                self.edit = None;
            }
            Key::Enter | Key::KeypadEnter | Key::Tab => self.commit_edit(),
            Key::Backspace => {
                if !edit.delete_selection() && edit.cursor > 0 {
                    let to = edit.cursor;
                    let from = previous_boundary(&edit.buffer, to);
                    edit.buffer.replace_range(from..to, "");
                    edit.cursor = from;
                }
            }
            Key::Delete => {
                if !edit.delete_selection() && edit.cursor < edit.buffer.len() {
                    let from = edit.cursor;
                    let to = next_boundary(&edit.buffer, from);
                    edit.buffer.replace_range(from..to, "");
                }
            }
            Key::Left => {
                let to = if edit.anchor.is_some() && !shift {
                    edit.selection().0
                } else {
                    previous_boundary(&edit.buffer, edit.cursor)
                };
                edit.move_to(to, shift);
            }
            Key::Right => {
                let to = if edit.anchor.is_some() && !shift {
                    edit.selection().1
                } else {
                    next_boundary(&edit.buffer, edit.cursor)
                };
                edit.move_to(to, shift);
            }
            Key::Home => edit.move_to(0, shift),
            Key::End => edit.move_to(edit.buffer.len(), shift),
            Key::A if primary => {
                edit.anchor = Some(0);
                edit.cursor = edit.buffer.len();
            }
            Key::Up | Key::Down if edit.field == Field::Number => {
                let step = if shift { 10.0 } else { 1.0 } * if key == Key::Up { 1.0 } else { -1.0 };
                let Ok(now) = edit.buffer.trim().parse::<f64>() else {
                    return true;
                };
                let mut next = now + step;
                if let Target::Property { key, .. } = &edit.target {
                    if let Some((low, high)) = catalog::range(key) {
                        next = next.clamp(f64::from(low), f64::from(high));
                    }
                }
                edit.buffer = values::write_number(next);
                edit.cursor = edit.buffer.len();
                edit.anchor = None;
                // Made at once, as one step of the history for the whole run of them
                let change = self
                    .edit
                    .as_ref()
                    .and_then(|edit| self.typed_change(edit).ok().flatten());
                if let Some(change) = change {
                    self.change(change);
                }
            }
            _ => {}
        }
        true
    }

    fn on_key(&mut self, ctx: &mut EventCtx, key: Key, event: &Event) -> bool {
        if self.picker.is_some() && self.picker_key(key) {
            return true;
        }
        if self.edit.is_some() {
            return self.on_text_key(key, event);
        }
        let primary = event.modifiers.control || event.modifiers.super_key;
        let shift = event.modifiers.shift;
        if self.menu.is_some() {
            if key == Key::Escape {
                self.menu = None;
                return true;
            }
            return false;
        }
        let _ = ctx;
        match key {
            Key::Z if primary && shift => {
                self.redo();
            }
            Key::Z if primary => {
                self.undo();
            }
            Key::Y if primary => {
                self.redo();
            }
            Key::F if primary && self.pane == Pane::Tree => {
                self.say(
                    "Type words to narrow the hierarchy, Enter to apply, empty to show all.",
                    false,
                );
                self.begin_edit(Target::Filter);
            }
            Key::D if primary => self.duplicate_selection(),
            _ if primary && self.arrange_key(key, true, shift) => {}
            Key::Delete | Key::Backspace if !primary => self.delete_selection(),
            Key::Escape => {
                if self.session.selection().is_empty() {
                    return false;
                }
                self.session.clear_selection();
            }
            Key::F2 => {
                if let Some(name) = self.session.primary().map(|part| part.name.clone()) {
                    self.begin_edit(Target::Rename(name));
                } else {
                    return false;
                }
            }
            Key::F5 => {
                if event.modifiers.primary() {
                    self.actions.push(DesignerAction::RunLivePreview);
                } else {
                    self.actions.push(DesignerAction::DebugLayout);
                }
            }
            Key::Up | Key::Down if self.pane == Pane::Tree => {
                self.session.select_step(key == Key::Down)
            }
            Key::Left | Key::Right if self.pane == Pane::Tree => {
                let Some(part) = self.session.primary().map(|part| part.name.clone()) else {
                    return false;
                };
                if key == Key::Left {
                    self.collapsed.insert(part);
                } else {
                    self.collapsed.remove(&part);
                }
            }
            Key::Left | Key::Right | Key::Up | Key::Down if self.session.primary().is_some() => {
                let step = if shift { 10.0 } else { 1.0 };
                let (dx, dy) = match key {
                    Key::Left => (-step, 0.0),
                    Key::Right => (step, 0.0),
                    Key::Up => (0.0, -step),
                    _ => (0.0, step),
                };
                self.nudge(dx, dy);
            }
            _ => return false,
        }
        true
    }
}

impl Edit {
    fn selection(&self) -> (usize, usize) {
        match self.anchor {
            Some(anchor) => (anchor.min(self.cursor), anchor.max(self.cursor)),
            None => (self.cursor, self.cursor),
        }
    }

    fn delete_selection(&mut self) -> bool {
        let (from, to) = self.selection();
        if self.anchor.is_none() || from == to {
            self.anchor = None;
            return false;
        }
        self.buffer.replace_range(from..to, "");
        self.cursor = from;
        self.anchor = None;
        true
    }

    fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to.min(self.buffer.len());
    }

    fn insert(&mut self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if text.is_empty() {
            return;
        }
        self.delete_selection();
        self.buffer.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }
}

fn previous_boundary(text: &str, from: usize) -> usize {
    let mut at = from.min(text.len());
    while at > 0 {
        at -= 1;
        if text.is_char_boundary(at) {
            break;
        }
    }
    at
}

fn next_boundary(text: &str, from: usize) -> usize {
    let mut at = from + 1;
    while at < text.len() && !text.is_char_boundary(at) {
        at += 1;
    }
    at.min(text.len())
}

/* Painting */

fn ellipsize(font: &Font, text: &str, px: f32, width: f32) -> String {
    if width <= 0.0 {
        return String::new();
    }
    if font.measure(text, px).x <= width {
        return text.to_owned();
    }
    let mut kept: Vec<char> = text.chars().collect();
    while !kept.is_empty() {
        kept.pop();
        let candidate: String = kept.iter().collect::<String>() + "\u{2026}";
        if font.measure(&candidate, px).x <= width {
            return candidate;
        }
    }
    String::new()
}

/// Text with its middle on a line, at x.
fn put(canvas: &mut Canvas, font: &Font, text: &str, x: f32, middle: f32, px: f32, color: Color) {
    if text.is_empty() {
        return;
    }
    let height = font.measure(text, px).y;
    canvas.text(font, text, Vec2::new(x, middle - height * 0.5), px, color);
}

fn put_in(canvas: &mut Canvas, font: &Font, text: &str, rect: Rect, px: f32, color: Color) {
    let fitted = ellipsize(font, text, px, rect.width);
    put(
        canvas,
        font,
        &fitted,
        rect.x,
        rect.y + rect.height * 0.5,
        px,
        color,
    );
}

fn centered(canvas: &mut Canvas, font: &Font, text: &str, rect: Rect, px: f32, color: Color) {
    let size = font.measure(text, px);
    canvas.text(
        font,
        text,
        Vec2::new(
            rect.x + (rect.width - size.x) * 0.5,
            rect.y + (rect.height - size.y) * 0.5,
        ),
        px,
        color,
    );
}

fn color_of(rgba: [f32; 4]) -> Color {
    Color::rgba(rgba[0], rgba[1], rgba[2], rgba[3])
}

fn to_screen(rect: Rect, origin: Vec2, zoom: f32) -> Rect {
    Rect::new(
        origin.x + rect.x * zoom,
        origin.y + rect.y * zoom,
        rect.width * zoom,
        rect.height * zoom,
    )
}

/// What a value looks like in the inspector.
fn shown(raw: &str) -> String {
    match values::parse_literal(raw) {
        Literal::Text(text) => text.replace('\n', "\u{21b5}"),
        Literal::Vector(numbers) => numbers
            .iter()
            .map(|n| values::write_number(*n))
            .collect::<Vec<_>>()
            .join(", "),
        Literal::Code => {
            let first = raw.lines().next().unwrap_or("").trim();
            if raw.lines().count() > 1 {
                format!("{first} \u{2026}")
            } else {
                first.to_owned()
            }
        }
        _ => raw.lines().next().unwrap_or("").trim().to_owned(),
    }
}

fn kind_color(theme: &Theme, kind: &str) -> Color {
    if catalog::is_container(kind) {
        theme.accent
    } else if !catalog::is_known_kind(kind) {
        theme.danger
    } else {
        theme.success
    }
}

fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "panel" | "card" | "box" => "layout",
        "stack" | "row" | "column" | "grid" | "split" => "layers",
        "scroll" | "scroll_panel" => "list_flat",
        "label" | "text" | "rich_text" => "symbol_string",
        "textbox" | "input" | "text_input" | "search" => "edit",
        "button" | "icon_button" => "primitive_square",
        "checkbox" | "toggle" | "switch" => "symbol_boolean",
        "slider" | "progress" | "stepper" => "symbol_number",
        "dropdown" | "select" | "selector" | "combo" => "list_selection",
        "image" | "picture" | "icon" => "file_media",
        "table" | "data_grid" => "table",
        "color" | "swatch" => "symbol_color",
        _ if catalog::is_container(kind) => "package",
        _ => "symbol_field",
    }
}

impl DesignerView {
    fn button_icon(button: Button) -> Option<&'static str> {
        match button {
            Button::Add => Some("add"),
            Button::Duplicate => Some("copy"),
            Button::Delete => Some("trash"),
            Button::Undo => Some("discard"),
            Button::Redo => Some("redo"),
            Button::Code => Some("code"),
            Button::Debug => Some("debug-start"),
            Button::Trust => Some("play"),
            Button::Screen => Some("device-desktop"),
            Button::Backdrop => Some("symbol-color"),
            Button::Guides => Some("magnet"),
            Button::Grid => Some("table"),
            Button::Fit => Some("screen-full"),
            Button::ZoomIn => Some("zoom-in"),
            Button::ZoomOut => Some("zoom-out"),
            Button::More => Some("ellipsis"),
        }
    }

    fn draw_codicon(canvas: &mut Canvas, name: &str, center: Vec2, px: f32, color: Color) {
        let Some(ch) = horizon_ui::display::codicon_char(name) else {
            return;
        };
        let mut buf = [0u8; 4];
        let glyph = ch.encode_utf8(&mut buf);
        let icons = Font::icons();
        let size = icons.measure(glyph, px);
        canvas.text(
            &icons,
            glyph,
            Vec2::new(center.x - size.x * 0.5, center.y - size.y * 0.5),
            px,
            color,
        );
    }

    fn paint_button(
        canvas: &mut Canvas,
        font: &Font,
        theme: &Theme,
        rect: Rect,
        icon: Option<&str>,
        label: &str,
        enabled: bool,
        hover: bool,
        active: bool,
        accent: bool,
    ) {
        if accent && enabled {
            canvas.rounded_rect(
                rect,
                5.0,
                theme.success.with_alpha(if hover { 0.34 } else { 0.22 }),
            );
            canvas.stroke_rect(rect, 5.0, 1.0, theme.success.with_alpha(0.55));
        } else if active {
            canvas.rounded_rect(rect, 5.0, theme.accent.with_alpha(0.28));
        } else if hover {
            canvas.rounded_rect(rect, 5.0, theme.hover);
        }
        let color = if !enabled {
            theme.muted.with_alpha(0.45)
        } else if accent {
            theme.success
        } else if active {
            theme.accent
        } else {
            theme.text
        };
        if let Some(name) = icon {
            let icon_only = label.is_empty() || label == "+" || label == "\u{2212}";
            if icon_only {
                Self::draw_codicon(canvas, name, rect.center(), 13.0, color);
                return;
            }
            // 8px padding, the 12px icon, a 6px gap, the label and 8px padding
            Self::draw_codicon(
                canvas,
                name,
                Vec2::new(rect.x + 14.0, rect.center().y),
                12.0,
                color,
            );
            let text_area = Rect::new(
                rect.x + 26.0,
                rect.y,
                (rect.width - 34.0).max(0.0),
                rect.height,
            );
            put_in(canvas, font, label, text_area, SMALL_PX, color);
        } else {
            centered(canvas, font, label, rect, SMALL_PX, color);
        }
    }

    fn paint_header(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, frame: &Frame) {
        canvas.fill_rect(frame.header, theme.surface);
        canvas.fill_rect(
            Rect::new(
                frame.header.x,
                frame.header.y + frame.header.height - 1.0,
                frame.header.width,
                1.0,
            ),
            theme.border,
        );
        let buttons = self.buttons(frame.header, font);
        for &(button, rect, ref label, enabled) in &buttons {
            let active = self.button_is_on(button);
            Self::paint_button(
                canvas,
                font,
                theme,
                rect,
                Self::button_icon(button),
                label,
                enabled,
                self.hover_button == Some(button),
                active,
                button == Button::Debug,
            );
        }
        // A hairline between two groups of buttons, 8px from each
        for pair in buttons.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if Self::button_group(a.0) == Self::button_group(b.0) {
                continue;
            }
            let (near, far) = if a.1.x < b.1.x {
                (&a.1, &b.1)
            } else {
                (&b.1, &a.1)
            };
            if (far.x - (near.x + near.width) - GROUP_GAP).abs() > 0.5 {
                continue;
            }
            let x = near.x + near.width + 8.0;
            canvas.fill_rect(
                Rect::new(x, frame.header.y + 9.0, 1.0, frame.header.height - 18.0),
                theme
                    .text
                    .with_alpha(if theme.is_dark() { 0.07 } else { 0.10 }),
            );
        }
        // The title, between the buttons of the left and of the right
        let design = self.cache.borrow().design;
        let zoom = self.effective_zoom(
            frame.surface,
            if design.0 >= 1.0 {
                design
            } else {
                USUAL_DESIGN
            },
        );
        let title = self.session.title();
        let info = format!("{title}   {:.0}%", zoom * 100.0);
        let on_right = |button: &Button| {
            matches!(
                button,
                Button::Debug
                    | Button::Trust
                    | Button::Fit
                    | Button::ZoomIn
                    | Button::ZoomOut
                    | Button::Grid
                    | Button::Guides
                    | Button::Screen
                    | Button::Backdrop
                    | Button::More
            )
        };
        let left = buttons
            .iter()
            .filter(|(b, ..)| !on_right(b))
            .map(|(_, r, ..)| r.x + r.width)
            .fold(frame.header.x, f32::max);
        let right = buttons
            .iter()
            .filter(|(b, ..)| on_right(b))
            .map(|(_, r, ..)| r.x)
            .fold(frame.header.x + frame.header.width, f32::min);
        let area = Rect::new(
            left + 12.0,
            frame.header.y,
            (right - left - 24.0).max(0.0),
            frame.header.height,
        );
        put_in(canvas, font, &info, area, SMALL_PX, theme.muted);
    }

    fn paint_banner(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, rect: Rect) {
        let Some((text, is_error, goto)) = self.banner() else {
            return;
        };
        let tint = if is_error { theme.danger } else { theme.accent };
        canvas.clipped(rect, |c| {
            c.fill_rect(rect, tint.with_alpha(0.16));
            c.fill_rect(Rect::new(rect.x, rect.y, 3.0, rect.height), tint);
            let hint = if goto.is_some() {
                "  \u{2014} click to show it"
            } else {
                ""
            };
            put_in(
                c,
                font,
                &format!("{text}{hint}"),
                Rect::new(
                    rect.x + HEAD_PAD + 4.0,
                    rect.y,
                    (rect.width - 2.0 * HEAD_PAD - 4.0).max(0.0),
                    rect.height,
                ),
                SMALL_PX,
                theme.text,
            );
        });
    }

    fn pane_head(
        canvas: &mut Canvas,
        font: &Font,
        theme: &Theme,
        rect: Rect,
        title: &str,
        right: &str,
    ) {
        let head = Rect::new(rect.x, rect.y, rect.width, PANE_HEAD_H);
        canvas.fill_rect(head, theme.surface);
        canvas.fill_rect(
            Rect::new(head.x, head.y + head.height - 1.0, head.width, 1.0),
            theme.hairline(),
        );
        put(
            canvas,
            &font.semibold(),
            title,
            head.x + HEAD_PAD,
            head.y + head.height * 0.5,
            15.0,
            theme.text,
        );
        if !right.is_empty() {
            let width = font.measure(right, SMALL_PX).x;
            put(
                canvas,
                font,
                right,
                head.x + head.width - width - HEAD_PAD,
                head.y + head.height * 0.5,
                SMALL_PX,
                theme.muted,
            );
        }
    }

    fn paint_tree(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, frame: &Frame) {
        let rect = frame.tree;
        canvas.fill_rect(rect, theme.background);
        canvas.fill_rect(
            Rect::new(rect.x + rect.width - 1.0, rect.y, 1.0, rect.height),
            theme.border,
        );
        Self::pane_head(
            canvas,
            font,
            theme,
            rect,
            "Hierarchy",
            &format!("{}", self.session.shape().parts.len()),
        );

        let boxed = Self::filter_box(rect);
        c_filter_box(
            canvas,
            font,
            theme,
            boxed,
            &self.filter,
            self.edit
                .as_ref()
                .and_then(|edit| match &edit.target {
                    Target::Filter => Some(edit.buffer.clone()),
                    Target::LocaleKey(from) => Some(format!("${from} \u{2192} ${}", edit.buffer)),
                    _ => None,
                })
                .as_deref(),
        );
        let body = Self::tree_body(rect);
        let rows = self.visible_tree();
        let drag_over = match &self.drag {
            Some(Drag::Tree {
                started: true,
                over,
                ..
            }) => over.clone(),
            _ => None,
        };
        canvas.clipped(body, |c| {
            if rows.is_empty() {
                put_in(
                    c,
                    font,
                    "No components yet. Use + Add.",
                    Rect::new(
                        body.x + HEAD_PAD,
                        body.y + 4.0,
                        body.width - 2.0 * HEAD_PAD,
                        ROW_H,
                    ),
                    SMALL_PX,
                    theme.muted,
                );
            }
            for (index, row) in rows.iter().enumerate() {
                let y = body.y + index as f32 * ROW_H - self.tree_scroll;
                if y + ROW_H < body.y || y > body.y + body.height {
                    continue;
                }
                let line = Rect::new(body.x, y, body.width, ROW_H);
                // A 5px-rounded pill, inset 4px from the pane's edges
                let pill = Rect::new(
                    line.x + ROW_INSET,
                    line.y + 1.0,
                    (line.width - 2.0 * ROW_INSET).max(0.0),
                    (line.height - 2.0).max(0.0),
                );
                if self.session.is_selected(&row.name) {
                    c.rounded_rect(pill, 5.0, theme.selection);
                } else if self.hover_row.as_deref() == Some(row.name.as_str()) {
                    c.rounded_rect(pill, 5.0, theme.hover);
                }
                let middle = y + ROW_H * 0.5;
                let x = body.x + HEAD_PAD + row.depth as f32 * INDENT_W;
                if row.has_children {
                    let glyph = if self.collapsed.contains(&row.name) {
                        "\u{25b8}"
                    } else {
                        "\u{25be}"
                    };
                    put(c, font, glyph, x, middle, SMALL_PX, theme.muted);
                }
                let badge = Rect::new(x + INDENT_W, y + 4.0, 16.0, ROW_H - 8.0);
                c.rounded_rect(badge, 3.0, kind_color(theme, &row.kind).with_alpha(0.18));
                Self::draw_codicon(
                    c,
                    kind_icon(&row.kind),
                    badge.center(),
                    11.0,
                    kind_color(theme, &row.kind),
                );
                let name_x = badge.x + badge.width + 8.0;
                let kind_w = font.measure(&row.kind, SMALL_PX).x;
                let name_w =
                    (body.x + body.width - name_x - kind_w - 2.0 * PAD - 2.0 * ICON_W).max(20.0);
                let locked = self.locked.contains(&row.name);
                let hidden = self.hidden.contains(&row.name);
                let lit = |on: bool| {
                    if on {
                        theme.accent
                    } else {
                        theme.muted.with_alpha(0.55)
                    }
                };
                Self::draw_codicon(
                    c,
                    if locked { "lock" } else { "unlock" },
                    Vec2::new(body.x + body.width - ICON_W * 0.5, middle),
                    11.5,
                    lit(locked),
                );
                Self::draw_codicon(
                    c,
                    if hidden { "eye-closed" } else { "eye" },
                    Vec2::new(body.x + body.width - ICON_W * 1.5, middle),
                    11.5,
                    lit(hidden),
                );
                put_in(
                    c,
                    font,
                    &row.name,
                    Rect::new(name_x, y, name_w, ROW_H),
                    FONT_PX,
                    theme.text,
                );
                put(
                    c,
                    font,
                    &row.kind,
                    body.x + body.width - kind_w - PAD - 2.0 * ICON_W,
                    middle,
                    SMALL_PX,
                    theme.muted,
                );

                if let Some(drop) = &drag_over {
                    match drop {
                        Place::Into(name) if *name == row.name => {
                            c.stroke_rect(line, 2.0, 1.5, theme.accent)
                        }
                        Place::Before(name) if *name == row.name => c.fill_rect(
                            Rect::new(line.x, line.y - 1.0, line.width, 2.0),
                            theme.accent,
                        ),
                        Place::After(name) if *name == row.name => c.fill_rect(
                            Rect::new(line.x, line.y + ROW_H - 1.0, line.width, 2.0),
                            theme.accent,
                        ),
                        _ => {}
                    }
                }
            }
        });

        let foot = Rect::new(rect.x, rect.y + rect.height - 18.0, rect.width, 18.0);
        canvas.fill_rect(foot, theme.surface);
        put_in(
            canvas,
            font,
            &self.service_summary(),
            Rect::new(
                foot.x + HEAD_PAD,
                foot.y,
                foot.width - 2.0 * HEAD_PAD,
                foot.height,
            ),
            SMALL_PX - 1.0,
            theme.muted,
        );
    }

    fn paint_surface(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, frame: &Frame) {
        let area = frame.surface;
        self.surface.set(area);
        // Subtle theme-aware stage checkerboard behind the design screen.
        let stage_a = if theme.is_dark() {
            Color::rgb(0.110, 0.106, 0.141) // #1C1B24
        } else {
            theme.surface
        };
        let stage_b = if theme.is_dark() {
            Color::rgb(0.125, 0.122, 0.165) // #201F2A
        } else {
            theme.background
        };
        canvas.fill_rect(area, stage_a);
        if !self.session.is_layout() {
            canvas.clipped(area, |c| {
                centered(
                    c,
                    font,
                    "This file isn't a layout (no #define layout or layout; header).",
                    area,
                    FONT_PX,
                    theme.muted,
                );
            });
            return;
        }
        self.ensure_static(font);
        self.ensure_live();
        let cache = self.cache.borrow();
        let design = cache.design;
        let (origin, zoom) = self.transform(area, design);
        let screen = Rect::new(origin.x, origin.y, design.0 * zoom, design.1 * zoom);
        let canvas_area = Rect::new(
            area.x + RULER_W,
            area.y + RULER_W,
            (area.width - RULER_W).max(0.0),
            (area.height - RULER_W).max(0.0),
        );

        canvas.clipped(canvas_area, |c| {
            // Subtle background checker across the whole stage area.
            let tile = 16.0;
            let mut ry = (canvas_area.y / tile).floor() * tile;
            while ry < canvas_area.bottom() {
                let row_idx = (ry / tile).round() as i32;
                let mut rx = (canvas_area.x / tile).floor() * tile;
                while rx < canvas_area.right() {
                    let col_idx = (rx / tile).round() as i32;
                    if (row_idx + col_idx).rem_euclid(2) == 1 {
                        c.fill_rect(Rect::new(rx, ry, tile, tile), stage_b);
                    }
                    rx += tile;
                }
                ry += tile;
            }
            match self.backdrop {
                arranging::Backdrop::Dark => c.fill_rect(screen, theme.background),
                arranging::Backdrop::Light => c.fill_rect(screen, Color::rgb(0.96, 0.96, 0.97)),
                arranging::Backdrop::Checker => {
                    let (ck_a, ck_b) = if theme.is_dark() {
                        (Color::rgb(0.16, 0.16, 0.20), Color::rgb(0.22, 0.22, 0.27))
                    } else {
                        (Color::rgb(0.80, 0.80, 0.82), Color::rgb(0.62, 0.62, 0.66))
                    };
                    c.fill_rect(screen, ck_a);
                    let size = (16.0 * zoom).clamp(6.0, 48.0);
                    c.clipped(screen, |c| {
                        let mut row = 0;
                        let mut y = screen.y;
                        while y < screen.y + screen.height {
                            let mut x = screen.x + if row % 2 == 0 { size } else { 0.0 };
                            while x < screen.x + screen.width {
                                c.fill_rect(Rect::new(x, y, size, size), ck_b);
                                x += size * 2.0;
                            }
                            y += size;
                            row += 1;
                        }
                    });
                }
            }
            let live = self.live_is_current(&cache);
            if live {
                if let Some(live) = &cache.live {
                    live.paint(c, area, origin, zoom);
                }
            } else {
                for node in cache
                    .stat
                    .nodes
                    .iter()
                    .filter(|node| !self.hidden.contains(&node.name))
                {
                    let mut at = node.rect;
                    if let Some(rect) = self.dragged_rect(&node.name) {
                        at = rect;
                    } else if let Some(offset) = self.dragged_offset(&node.name) {
                        at.x += offset.x;
                        at.y += offset.y;
                    }
                    let rect = to_screen(at, origin, zoom);
                    if rect.width < 0.5 || rect.height < 0.5 {
                        continue;
                    }
                    let faint = if node.hidden { 0.35 } else { 1.0 };
                    match node.fill {
                        Some(fill) => c.rounded_rect(
                            rect,
                            2.0,
                            color_of(fill).with_alpha(color_of(fill).a * faint),
                        ),
                        None => c.rounded_rect(rect, 2.0, theme.border.with_alpha(0.14 * faint)),
                    }
                    match node.outline {
                        Some(outline) => c.stroke_rect(rect, 2.0, 1.0, color_of(outline)),
                        None => {
                            c.stroke_rect(rect, 2.0, 1.0, theme.border.with_alpha(0.55 * faint))
                        }
                    }
                    if let Some(path) = self.image_path_of(&node.name) {
                        self.want_thumb(&path);
                        if let Some(ThumbState::Ready(picture)) = self.thumbs.borrow().get(&path) {
                            let (w, h) = thumb::fit_within(
                                (picture.width, picture.height),
                                (rect.width, rect.height),
                            );
                            let at = Rect::new(
                                rect.x + (rect.width - w) * 0.5,
                                rect.y + (rect.height - h) * 0.5,
                                w,
                                h,
                            );
                            c.image(&picture.image, at, Color::WHITE.with_alpha(faint));
                        }
                    }
                    // What a `$key` says in the layout's language, when the server's preview says it
                    let localized = node
                        .text
                        .as_deref()
                        .filter(|text| text.starts_with('$'))
                        .and_then(|_| self.localized_text(&node.name));
                    let shown_text = localized.as_deref().or(node.text.as_deref());
                    c.clipped(rect, |c| {
                        let px = (14.0 * zoom).clamp(7.0, 40.0);
                        match shown_text {
                            Some(text) if !text.is_empty() => {
                                let size = font.measure(text, px);
                                c.text(
                                    font,
                                    text,
                                    Vec2::new(
                                        rect.x + (rect.width - size.x).max(0.0) * 0.5,
                                        rect.y + (rect.height - size.y).max(0.0) * 0.5,
                                    ),
                                    px,
                                    theme.text.with_alpha(faint),
                                );
                            }
                            _ if rect.width > 50.0 && rect.height > 16.0 => {
                                c.text(
                                    font,
                                    &node.kind,
                                    Vec2::new(rect.x + 4.0, rect.y + 2.0),
                                    9.5,
                                    theme.muted.with_alpha(0.8 * faint),
                                );
                            }
                            _ => {}
                        }
                    });
                }
            }
            c.stroke_rect(screen, 0.0, 1.0, theme.border);

            // Under the pointer
            if let Some(name) = &self.hover_surface {
                if !self.session.is_selected(name) {
                    if let Some(rect) = self.rect_of(name) {
                        c.stroke_rect(
                            to_screen(rect, origin, zoom),
                            2.0,
                            1.0,
                            theme.accent.with_alpha(0.6),
                        );
                    }
                }
            }
            // What is selected
            for name in self.session.selection() {
                let Some(rect) = self.rect_of(name) else {
                    continue;
                };
                let rect = to_screen(rect, origin, zoom);
                c.rounded_rect(rect, 2.0, theme.accent.with_alpha(0.08));
                c.stroke_rect(rect, 2.0, 1.5, theme.accent);
                if self
                    .session
                    .primary()
                    .is_some_and(|part| &part.name == name)
                {
                    let label_w = font.measure(name, SMALL_PX).x + 10.0;
                    let tag = Rect::new(rect.x, (rect.y - 16.0).max(area.y), label_w, 15.0);
                    c.rounded_rect(tag, 2.0, theme.accent);
                    centered(c, font, name, tag, SMALL_PX, theme.on_accent);
                }
            }
            self.paint_frame(c, font, theme, canvas_area, origin, zoom);
        });

        // 20px top & left rulers with tick marks and monospace layout-unit labels.
        let mono = Font::mono();
        let top_ruler = Rect::new(area.x + RULER_W, area.y, canvas_area.width, RULER_W);
        let left_ruler = Rect::new(area.x, area.y + RULER_W, RULER_W, canvas_area.height);
        let corner_box = Rect::new(area.x, area.y, RULER_W, RULER_W);
        canvas.fill_rect(top_ruler, theme.surface);
        canvas.fill_rect(left_ruler, theme.surface);
        canvas.fill_rect(corner_box, theme.surface);
        canvas.fill_rect(
            Rect::new(area.x, area.y + RULER_W - 1.0, area.width, 1.0),
            theme.border,
        );
        canvas.fill_rect(
            Rect::new(area.x + RULER_W - 1.0, area.y, 1.0, area.height),
            theme.border,
        );
        let major = if zoom < 0.35 {
            200.0
        } else if zoom < 0.75 {
            100.0
        } else {
            50.0
        };
        let minor = major * 0.5;
        canvas.clipped(top_ruler, |c| {
            let start_u = ((top_ruler.x - origin.x) / zoom / minor).floor() * minor;
            let end_u = ((top_ruler.right() - origin.x) / zoom / minor).ceil() * minor;
            let mut u = start_u;
            while u <= end_u {
                let px = origin.x + u * zoom;
                let is_major = (u / major).round().mul_add(-major, u).abs() < 0.5;
                let tick_h = if is_major { 9.0 } else { 4.0 };
                c.fill_rect(
                    Rect::new(px, top_ruler.bottom() - tick_h, 1.0, tick_h),
                    theme.muted.with_alpha(if is_major { 0.6 } else { 0.3 }),
                );
                if is_major {
                    let lbl = format!("{:.0}", u);
                    c.text(
                        &mono,
                        &lbl,
                        Vec2::new(px + 2.0, top_ruler.y + 2.0),
                        9.0,
                        theme.muted,
                    );
                }
                u += minor;
            }
        });
        canvas.clipped(left_ruler, |c| {
            let start_u = ((left_ruler.y - origin.y) / zoom / minor).floor() * minor;
            let end_u = ((left_ruler.bottom() - origin.y) / zoom / minor).ceil() * minor;
            let mut u = start_u;
            while u <= end_u {
                let py = origin.y + u * zoom;
                let is_major = (u / major).round().mul_add(-major, u).abs() < 0.5;
                let tick_w = if is_major { 9.0 } else { 4.0 };
                c.fill_rect(
                    Rect::new(left_ruler.right() - tick_w, py, tick_w, 1.0),
                    theme.muted.with_alpha(if is_major { 0.6 } else { 0.3 }),
                );
                if is_major {
                    let lbl = format!("{:.0}", u);
                    c.text(
                        &mono,
                        &lbl,
                        Vec2::new(left_ruler.x + 1.0, py + 1.0),
                        8.0,
                        theme.muted,
                    );
                }
                u += minor;
            }
        });

        // Why the engine's build isn't what is shown
        let reason = self.surface_reason(&cache);
        let (pill, pct_r, fit_r, one_r) = Self::zoom_pill_rects(area, reason.is_some());
        paint_elevation(canvas, pill, 7.0, theme.raised(), Elevation::E1, theme);
        let mono = Font::mono();
        let pct_label = format!("{:.0}%", zoom * 100.0);
        centered(canvas, &mono, &pct_label, pct_r, SMALL_PX, theme.text);
        canvas.fill_rect(
            Rect::new(fit_r.x, pill.y + 6.0, 1.0, pill.height - 12.0),
            theme.hairline(),
        );
        centered(
            canvas,
            font,
            "Fit",
            fit_r,
            SMALL_PX,
            if self.zoom <= 0.0 {
                theme.accent_text()
            } else {
                theme.muted
            },
        );
        canvas.fill_rect(
            Rect::new(one_r.x, pill.y + 6.0, 1.0, pill.height - 12.0),
            theme.hairline(),
        );
        centered(
            canvas,
            &mono,
            "1:1",
            one_r,
            SMALL_PX,
            if (zoom - 1.0).abs() < 0.01 && self.zoom > 0.0 {
                theme.accent_text()
            } else {
                theme.muted
            },
        );
        if let Some(text) = reason {
            let strip = Rect::new(area.x, area.y + area.height - 20.0, area.width, 20.0);
            canvas.fill_rect(strip, theme.surface.with_alpha(0.9));
            put_in(
                canvas,
                font,
                &text,
                Rect::new(
                    strip.x + PAD,
                    strip.y,
                    strip.width - 2.0 * PAD,
                    strip.height,
                ),
                SMALL_PX,
                theme.muted,
            );
        }
    }

    fn surface_reason(&self, cache: &Cache) -> Option<String> {
        if self.session.trust() == Trust::Trusted && !self.session.is_broken() {
            cache
                .live_error
                .clone()
                .map(|why| format!("Live preview failed, shown as data: {why}"))
        } else if self.session.trust() == Trust::Untrusted {
            Some("Shown as data. The files it names are not read.".to_owned())
        } else {
            None
        }
    }

    fn zoom_pill_rects(area: Rect, has_reason: bool) -> (Rect, Rect, Rect, Rect) {
        let pct_w = 48.0;
        let fit_w = 34.0;
        let one_w = 36.0;
        let total_w = pct_w + fit_w + one_w;
        let h = 26.0;
        let bottom_offset = if has_reason { 30.0 } else { 12.0 };
        let x = (area.right() - 12.0 - total_w).max(area.x + RULER_W + 4.0);
        let y = (area.bottom() - bottom_offset - h).max(area.y + RULER_W + 4.0);
        let pill = Rect::new(x, y, total_w, h);
        let pct = Rect::new(x, y, pct_w, h);
        let fit = Rect::new(x + pct_w, y, fit_w, h);
        let one = Rect::new(x + pct_w + fit_w, y, one_w, h);
        (pill, pct, fit, one)
    }

    fn paint_inspector(&self, canvas: &mut Canvas, font: &Font, theme: &Theme, frame: &Frame) {
        let rect = frame.inspector;
        canvas.fill_rect(rect, theme.background);
        canvas.fill_rect(Rect::new(rect.x, rect.y, 1.0, rect.height), theme.border);
        Self::pane_head(canvas, font, theme, rect, "Inspector", "");
        let body = Self::inspector_body(rect);
        let part = self.session.primary();
        canvas.clipped(body, |c| {
            for (row, line) in self.inspector_items(body) {
                if line.y + line.height < body.y || line.y > body.y + body.height {
                    continue;
                }
                let middle = line.y + line.height * 0.5;
                match &row {
                    Row::Title => {
                        if let Some(part) = part {
                            put(c, &font.semibold(), &part.name, line.x + SECTION_PAD, line.y + 18.0, 14.0, theme.text);
                            put(c, font, &part.kind, line.x + SECTION_PAD, line.y + 36.0, SMALL_PX, kind_color(theme, &part.kind));
                        }
                    }
                    Row::Section(title) => {
                        c.fill_rect(Rect::new(line.x, line.y + line.height - 1.0, line.width, 1.0), theme.border.with_alpha(0.5));
                        put(c, &font.semibold(), &title.to_uppercase(), line.x + SECTION_PAD, middle + 2.0, SMALL_PX - 1.0, theme.muted);
                    }
                    Row::Note(text) => {
                        put_in(c, font, text, Rect::new(line.x + SECTION_PAD, line.y, line.width - 2.0 * SECTION_PAD, line.height), SMALL_PX, theme.muted);
                    }
                    Row::Name => {
                        put(c, font, "name", line.x + SECTION_PAD, middle, SMALL_PX, theme.muted);
                        let cell = Self::value_cell(line);
                        let value = part.map_or("", |part| part.name.as_str());
                        self.paint_cell(c, font, theme, cell, value, Target::Rename(value.to_owned()), true, None);
                    }
                    Row::Screen => {
                        put(c, font, "size", line.x + SECTION_PAD, middle, SMALL_PX, theme.muted);
                        let cell = Self::value_cell(line);
                        let (w, h) = self.screen_shown(self.cache.borrow().made_for);
                        let value = format!("{}, {}", values::write_number(w.into()), values::write_number(h.into()));
                        self.paint_cell(c, font, theme, cell, &value, Target::Screen, true, None);
                    }
                    Row::Readout | Row::Style | Row::Locale(_) | Row::Thumb(_) => {
                        self.paint_extra_row(c, font, theme, &row, line);
                    }
                    Row::Prop { key, set } => {
                        if self.hover_prop.as_deref() == Some(key.as_str()) {
                            c.fill_rect(line, theme.hover.with_alpha(0.5));
                        }
                        let label_w = (Self::value_cell(line).x - line.x - SECTION_PAD - PAD).max(0.0);
                        put_in(
                            c,
                            font,
                            key,
                            Rect::new(line.x + SECTION_PAD, line.y, label_w, line.height),
                            SMALL_PX,
                            if *set { theme.text } else { theme.muted },
                        );
                        let cell = Self::value_cell(line);
                        let owner = part.map(|part| part.name.clone()).unwrap_or_default();
                        let raw = part.and_then(|part| part.value(key)).unwrap_or("");
                        let literal = (!raw.is_empty()).then(|| values::parse_literal(raw));
                        let target = Target::Property { owner: owner.clone(), key: key.clone() };
                        let editor = part.map_or(Editor::Code, |part| self.editor_of(part, key));
                        if let Editor::Slider(spec) = &editor {
                            let value = part.and_then(|part| self.number_of(part, key));
                            self.paint_slider(c, font, theme, cell, spec, value, *set);
                        } else if let Editor::Locked(_) = &editor {
                            self.paint_locked(c, font, theme, cell, raw);
                        } else if matches!(editor, Editor::Checkbox) {
                            let known_bool = match self.current_typed(&owner, key) {
                                Some(WireValue::Bool(on)) => Some(*on),
                                _ => literal.as_ref().and_then(Literal::as_bool),
                            };
                            let on = known_bool.unwrap_or(false);
                            let known = known_bool.is_some();
                            let boxed = Rect::new(cell.x, cell.y + 3.0, cell.height - 6.0, cell.height - 6.0);
                            c.stroke_rect(boxed, 3.0, 1.0, theme.border);
                            if known && on {
                                c.rounded_rect(Rect::new(boxed.x + 3.0, boxed.y + 3.0, boxed.width - 6.0, boxed.height - 6.0), 2.0, theme.accent);
                            }
                            if !known {
                                put(c, font, "default", boxed.x + boxed.width + 6.0, cell.y + cell.height * 0.5, SMALL_PX, theme.muted.with_alpha(0.7));
                            }
                        } else {
                            let swatch = matches!(editor, Editor::Color)
                                || key.contains("color")
                                || key == "outline"
                                || key == "fill" && matches!(literal, Some(Literal::Vector(ref v)) if v.len() >= 3);
                            let tint = swatch
                                .then(|| self.color_of_property(&owner, key))
                                .flatten()
                                .map(color_of);
                            self.paint_cell(c, font, theme, cell, &if *set { shown(raw) } else { String::new() }, target, !key.starts_with("on_"), tint);
                        }
                        if *set {
                            let clear = Self::clear_cell(line);
                            centered(c, font, "\u{00d7}", clear, 13.0, theme.muted);
                        }
                    }
                }
            }
        });

        let foot = Rect::new(rect.x, rect.y + rect.height - FOOT_H, rect.width, FOOT_H);
        canvas.fill_rect(foot, theme.surface);
        canvas.fill_rect(Rect::new(foot.x, foot.y, foot.width, 1.0), theme.border);
        let mut lines: Vec<(String, Color)> = Vec::new();
        if let Some(part) = part {
            if let Some(key) = &self.hover_prop {
                lines.push((
                    catalog::describe_property(&part.kind, key).to_owned(),
                    theme.muted,
                ));
            }
            if lines.is_empty() {
                lines.push((catalog::describe_kind(&part.kind).to_owned(), theme.muted));
            }
        }
        for (index, (text, color)) in lines.iter().take(3).enumerate() {
            put_in(
                canvas,
                font,
                text,
                Rect::new(
                    foot.x + SECTION_PAD,
                    foot.y + 5.0 + index as f32 * 13.0,
                    foot.width - 2.0 * SECTION_PAD,
                    13.0,
                ),
                SMALL_PX - 0.5,
                *color,
            );
        }
    }

    /// One value of the inspector, or the field being typed into when this is it.
    #[allow(clippy::too_many_arguments)]
    fn paint_cell(
        &self,
        c: &mut Canvas,
        font: &Font,
        theme: &Theme,
        cell: Rect,
        text: &str,
        target: Target,
        editable: bool,
        tint: Option<Color>,
    ) {
        let editing = self.edit.as_ref().filter(|edit| edit.target == target);
        let mut inner = Rect::new(cell.x + 6.0, cell.y, cell.width - 10.0, cell.height);
        match editing {
            Some(edit) => {
                c.rounded_rect(cell, 6.0, theme.sunken());
                c.stroke_rect(cell, 6.0, 1.0, theme.accent);
                let (from, to) = edit.selection();
                if edit.anchor.is_some() && from != to {
                    let x0 = font.measure(&edit.buffer[..from], FONT_PX).x;
                    let x1 = font.measure(&edit.buffer[..to], FONT_PX).x;
                    c.fill_rect(
                        Rect::new(inner.x + x0, cell.y + 3.0, x1 - x0, cell.height - 6.0),
                        theme.selection,
                    );
                }
                put(
                    c,
                    font,
                    &edit.buffer,
                    inner.x,
                    cell.y + cell.height * 0.5,
                    FONT_PX,
                    theme.text,
                );
                let caret = font
                    .measure(&edit.buffer[..edit.cursor.min(edit.buffer.len())], FONT_PX)
                    .x;
                c.fill_rect(
                    Rect::new(inner.x + caret, cell.y + 4.0, 1.0, cell.height - 8.0),
                    theme.text,
                );
            }
            None => {
                c.rounded_rect(cell, 6.0, theme.sunken());
                c.stroke_rect(cell, 6.0, 1.0, theme.hairline_strong());
                if let Some(tint) = tint {
                    let chip = Rect::new(inner.x, cell.y + 5.0, 12.0, cell.height - 10.0);
                    c.rounded_rect(chip, 2.0, tint);
                    c.stroke_rect(chip, 2.0, 1.0, theme.border);
                    inner.x += 18.0;
                    inner.width -= 18.0;
                }
                if text.is_empty() {
                    put_in(
                        c,
                        font,
                        "\u{2014}",
                        inner,
                        FONT_PX,
                        theme.muted.with_alpha(0.5),
                    );
                } else {
                    put_in(
                        c,
                        font,
                        text,
                        inner,
                        FONT_PX,
                        if editable { theme.text } else { theme.muted },
                    );
                }
            }
        }
    }

    fn paint_menu(
        &self,
        canvas: &mut Canvas,
        font: &Font,
        theme: &Theme,
        bounds: Rect,
        menu: &Menu,
    ) {
        let rect = Self::menu_rect(menu, bounds);
        paint_elevation(canvas, rect, 12.0, theme.elevated, Elevation::E2, theme);
        canvas.clipped(rect, |c| {
            for (index, item) in menu.items.iter().enumerate() {
                let y = rect.y + index as f32 * MENU_ROW_H - menu.scroll;
                if y + MENU_ROW_H < rect.y || y > rect.y + rect.height {
                    continue;
                }
                let line = Rect::new(rect.x, y, rect.width, MENU_ROW_H);
                let middle = y + MENU_ROW_H * 0.5;
                if item.action.is_none() {
                    put(
                        c,
                        font,
                        &item.label.to_uppercase(),
                        rect.x + PAD,
                        middle,
                        SMALL_PX - 1.0,
                        theme.muted,
                    );
                    continue;
                }
                if menu.hover == Some(index) {
                    let pill = Rect::new(
                        line.x + 4.0,
                        line.y + 1.0,
                        (line.width - 8.0).max(0.0),
                        (line.height - 2.0).max(0.0),
                    );
                    c.rounded_rect(pill, 4.0, theme.hover);
                }
                let color = if item.current {
                    theme.accent
                } else {
                    theme.text
                };
                put(
                    c,
                    font,
                    &item.label,
                    rect.x + PAD + 6.0,
                    middle,
                    FONT_PX,
                    color,
                );
                if !item.detail.is_empty() {
                    let at = rect.x + PAD + 6.0 + 110.0;
                    put_in(
                        c,
                        font,
                        &item.detail,
                        Rect::new(at, y, rect.x + rect.width - at - PAD, MENU_ROW_H),
                        SMALL_PX - 0.5,
                        theme.muted,
                    );
                }
            }
        });
    }
}

impl Widget for DesignerView {
    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let mut redraw = false;
        let next_tree = self.tree_scroll_ease.step(self.tree_scroll, dt, 1.0);
        if (next_tree - self.tree_scroll).abs() > 0.01 {
            self.tree_scroll = next_tree;
            redraw = true;
        }
        let next_insp = self
            .inspector_scroll_ease
            .step(self.inspector_scroll, dt, 1.0);
        if (next_insp - self.inspector_scroll).abs() > 0.01 {
            self.inspector_scroll = next_insp;
            redraw = true;
        }
        if let Some(menu) = &mut self.menu {
            let next_menu = self.menu_scroll_ease.step(menu.scroll, dt, 1.0);
            if (next_menu - menu.scroll).abs() > 0.01 {
                menu.scroll = next_menu;
                redraw = true;
            }
        } else {
            self.menu_scroll_ease.stop();
        }
        if self.tree_scroll_ease.take_needs_frame()
            || self.inspector_scroll_ease.take_needs_frame()
            || self.menu_scroll_ease.take_needs_frame()
        {
            redraw = true;
        }
        if redraw {
            ctx.redraw();
        }
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(640.0), available.y.max(320.0))
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let ui_font = Font::ui();
        let (font, theme, bounds) = (&ui_font, ctx.theme, ctx.bounds);
        let frame = self.frame(bounds);
        let canvas = &mut *ctx.canvas;
        canvas.fill_rect(bounds, theme.background);
        // The surface goes first: it sets the zoom the header shows
        self.paint_surface(canvas, font, theme, &frame);
        self.paint_tree(canvas, font, theme, &frame);
        self.paint_inspector(canvas, font, theme, &frame);
        self.paint_header(canvas, font, theme, &frame);
        if let Some(banner) = frame.banner {
            self.paint_banner(canvas, font, theme, banner);
        }
        if let Some(menu) = &self.menu {
            self.paint_menu(canvas, font, theme, bounds, menu);
        }
        if let Some(picker) = &self.picker {
            self.paint_picker(canvas, font, theme, bounds, picker);
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let frame = self.frame(ctx.bounds);
        let held = Held::of(event);
        self.held.set(held);
        let handled = match &event.event {
            InputEvent::MouseMotion(point) => self.on_move(ctx, &frame, *point, held),
            InputEvent::Pointer(pointer) => match pointer.phase {
                Phase::Move => self.on_move(ctx, &frame, pointer.position, held),
                Phase::Down
                    if ctx.bounds.contains(pointer.position)
                        || self.menu.is_some()
                        || self.picker.is_some() =>
                {
                    ctx.focus();
                    self.on_press(ctx, &frame, event, pointer.button, pointer.position)
                }
                Phase::Up | Phase::Cancel => self.on_release(ctx, frame.surface),
                _ => false,
            },
            InputEvent::Scroll(scroll) if ctx.bounds.contains(event.mouse) => {
                let delta = scroll.pixels(Vec2::new(ctx.bounds.width, ctx.bounds.height));
                let immediate = scroll.unit != horizon_input::ScrollUnit::Lines;
                self.on_scroll(ctx, &frame, event, delta, immediate)
            }
            InputEvent::Magnify(amount) if frame.surface.contains(event.mouse) => {
                // An open menu or list covers the layout.
                if self.menu.is_none() && self.picker.is_none() {
                    self.zoom_at(frame.surface, event.mouse, amount.exp());
                }
                true
            }
            InputEvent::Key {
                key, down: true, ..
            } if ctx.focused || self.edit.is_some() || self.picker.is_some() => {
                self.on_key(ctx, *key, event)
            }
            InputEvent::Text(text) | InputEvent::Paste(text) => match self.edit.as_mut() {
                Some(edit) => {
                    edit.insert(text);
                    true
                }
                None => self.picker_text(text),
            },
            _ => false,
        };
        if handled {
            self.announce_selection();
            ctx.consume();
            ctx.redraw();
        }
    }

    fn cursor(&self, _bounds: Rect, _point: Vec2) -> Option<Cursor> {
        match &self.drag {
            Some(Drag::Pan { .. }) => return Some(Cursor::Grabbing),
            Some(Drag::Frame(drag)) if drag.started => {
                return Some(handles::cursor_for(drag.grip).unwrap_or(Cursor::Move));
            }
            Some(Drag::Slider | Drag::Picker) => return Some(Cursor::Pointer),
            _ => {}
        }
        if let Some(grip) = self.hover_grip {
            return handles::cursor_for(grip);
        }
        if self.hover_button.is_some() {
            Some(Cursor::Pointer)
        } else if self.hover_surface.is_some() {
            Some(Cursor::Move)
        } else if self.hover_row.is_some() || self.hover_prop.is_some() {
            Some(Cursor::Pointer)
        } else {
            None
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.edit.is_some() || self.picker_is_typing()
    }

    fn wants_tab(&self) -> bool {
        self.edit.is_some() || self.picker_is_typing()
    }

    fn accepts_scroll(&self) -> bool {
        true
    }
}

/// The part of a layout the view is showing, for the host's use in a status bar or window title.
pub fn selected_summary(view: &DesignerView) -> String {
    match view.session().selection() {
        [] => String::new(),
        [only] => view
            .session()
            .shape()
            .find(only)
            .map_or_else(String::new, |part: &LayoutPart| {
                format!("{} ({})", part.name, part.kind)
            }),
        many => format!("{} components", many.len()),
    }
}

/// Height of the search box above the hierarchy.
const FILTER_H: f32 = 32.0;
/// Width of the lock and the eye at the right of a hierarchy row.
const ICON_W: f32 = 20.0;

/// The hierarchy's search box: what is typed while it is edited, else the words it is narrowed to, else a hint.
fn c_filter_box(
    canvas: &mut Canvas,
    font: &Font,
    theme: &Theme,
    rect: Rect,
    filter: &str,
    typing: Option<&str>,
) {
    canvas.rounded_rect(rect, 3.0, theme.surface);
    canvas.stroke_rect(
        rect,
        3.0,
        1.0,
        if typing.is_some() {
            theme.accent
        } else {
            theme.border
        },
    );
    let (text, color) = match (typing, filter) {
        (Some(buffer), _) => (format!("{buffer}|"), theme.text),
        (None, "") => ("Search components (Ctrl+F)".to_owned(), theme.muted),
        (None, filter) => (filter.to_owned(), theme.text),
    };
    put_in(
        canvas,
        font,
        &text,
        Rect::new(rect.x + 6.0, rect.y, rect.width - 12.0, rect.height),
        SMALL_PX,
        color,
    );
}

#[cfg(test)]
mod toolbar_tests {
    use super::*;

    const LAYOUT: &str = "layout\nstack root {\n    button play { label: \"Play\" },\n}\n";

    fn view() -> DesignerView {
        DesignerView::open(LAYOUT, None, Trust::Untrusted)
    }

    fn header(width: f32) -> Rect {
        Rect::new(100.0, 40.0, width, HEADER_H)
    }

    /// Every width the toolbar can get, from a sliver of a split view to 4K. A scaled window hands the
    /// view fewer of its own units, so 150 % and 200 % are the narrower ones of these.
    fn widths() -> impl Iterator<Item = f32> {
        (60..=3840).map(|width| width as f32)
    }

    #[test]
    fn toolbar_buttons_never_overlap_or_leave_the_header() {
        let view = view();
        let font = Font::ui();
        for width in widths() {
            let header = header(width);
            let mut rects: Vec<Rect> = view
                .buttons(header, &font)
                .into_iter()
                .map(|(_, rect, ..)| rect)
                .collect();
            rects.sort_by(|a, b| a.x.total_cmp(&b.x));
            for rect in &rects {
                assert!(
                    rect.x >= header.x && rect.x + rect.width <= header.x + header.width,
                    "width {width}: {rect:?} leaves {header:?}"
                );
            }
            for pair in rects.windows(2) {
                assert!(
                    pair[0].x + pair[0].width <= pair[1].x,
                    "width {width}: {:?} covers {:?}",
                    pair[0],
                    pair[1]
                );
            }
        }
    }

    #[test]
    fn every_button_is_in_the_header_or_in_the_more_menu() {
        let mut view = view();
        view.session_mut().select(Some("play"));
        let font = Font::ui();
        let all: Vec<Button> = view.button_list().iter().map(|(b, ..)| *b).collect();
        for width in widths() {
            let header = header(width);
            let placed = view.buttons(header, &font);
            let more = placed.iter().find(|(b, ..)| *b == Button::More);
            let mut shown: Vec<Button> = placed
                .iter()
                .map(|(b, ..)| *b)
                .filter(|b| *b != Button::More)
                .collect();
            if let Some(&(_, rect, ..)) = more {
                view.open_more_menu(header, &font, rect);
                let menu = view.menu.take().expect("the menu");
                shown.extend(menu.items.iter().map(|item| match item.action {
                    Some(MenuAction::Button(button, _)) => button,
                    _ => panic!("a row that is no button"),
                }));
            }
            // A sliver has no room even for the menu's own button.
            if width < TOOLBAR_PAD * 2.0 + HEADER_H {
                continue;
            }
            for (button, _, enabled) in view.button_list() {
                assert!(
                    shown.contains(&button) || !enabled,
                    "width {width}: {button:?} cannot be reached"
                );
            }
            assert!(shown.len() <= all.len());
        }
        // Wide enough, everything is in the header as before.
        let placed = view.buttons(header(1600.0), &font);
        assert_eq!(placed.len(), all.len());
        assert!(placed.iter().all(|(b, ..)| *b != Button::More));
        assert!(horizon_ui::display::codicon_char("ellipsis").is_some());
    }
}
