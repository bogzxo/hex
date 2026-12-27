//! Retained editor for Horizon scene and prefab documents.

#[cfg(test)]
mod add_tests;
mod anim_editor;
mod assets_dock;
mod beside;
mod biomes3d;
mod camera3d;
mod clips;
mod color_popover;
mod conditions;
mod document;
mod environment3d;
mod file_editor;
mod blockout;
pub(crate) mod character;
mod gizmos;
mod gizmos3d;
mod grass3d;
mod ground3d;
mod grounds3d;
mod model_picture;
mod prefab_picture;
mod models;
pub(crate) mod incoming;
mod inspector;
mod library3d;
pub(crate) mod listing;
mod marker_checks;
mod marker_kinds;
mod marker_list;
mod markers3d;
mod lands;
mod masks;
pub(crate) mod morph;
pub(crate) mod moved;
mod particles3d;
mod pipeline;
mod play;
pub(crate) use play::movement_override;
pub(crate) use saves::SaveNews;
mod prefabs;
mod presets3d;
mod project_names;
pub(crate) mod publish;
mod path3d;
mod rig3d;
pub(crate) mod runtime;
mod saves;
mod schema3d;
mod scene_tree;
mod sculpt3d;
mod selection;
pub(crate) mod side_preview;
mod snap3d;
mod stage3d;
pub(crate) mod states;
mod tags;
pub(crate) mod thumbs;
mod together;
mod tools;
mod trails;
mod viewport;
mod viewport3d;
pub(crate) mod window_bar;
mod world3d;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Widget};

use anim_editor::Control;
use assets_dock::{AssetsDock, Category, Severity, Tab};
use color_popover::{Part, Popover};
use document::{COMPONENTS, Document, Transform, Write, quoted, unquote, vector};
use gizmos::{Handle, Pull, Tool};
use inspector::{Inspector, Kind, Property};
use listing::{Lister, Listing};
use play::PlayState;
use scene_tree::{ROW, SceneTree};
use selection::AlongFlat;
use thumbs::ThumbCache;
use together::Bases;
use viewport::{Ghost, Overlay, Viewport};

/// The smallest an entity can be on screen for the travelling picture to land on it.
const ICON_MIN: f32 = 16.0;

const TOOLBAR: f32 = 40.0;
const DETAIL_HINT: &str = "How fine the 3D view is: pixel error, triangle budget and distance of full detail";
const PIPELINE_HINT: &str = "How the scene is rendered: lighting, path tracing, bloom. The preview follows";
/// How often the files of the open documents are looked at.
const LOOK_AT_FILES: Duration = Duration::from_secs(1);

/// As many files as a list shows at once. Typing finds the others.
const MOST_FILES: usize = 120;

/// A document that was to be shown and can't be read.
struct Unread {
    path: PathBuf,
    why: String,
    /// When its file was written, so that it is tried again once somebody repaired it.
    written: Option<SystemTime>,
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|file| file.modified()).ok()
}

#[derive(Clone, Debug, PartialEq)]
enum Hit {
    Toolbar(&'static str),
    Tool(Tool),
    Split(usize),
    SceneMenu,
    Scene(usize),
    /// The states of the running game that can be loaded.
    StatesMenu,
    State(usize, states::StateDo),
    SamplesMenu,
    OpenSample(&'static str),
    PipelineMenu,
    /// The render preset with this word.
    Preset(&'static str),
    NewFile { prefab: bool, solid: bool },
    /// The file of a document that can't be read, in the text editor.
    OpenAsText(PathBuf),
    AddEntity,
    /// Only says something at the pointer.
    Note,
    Create(Option<String>),
    Entity(usize),
    Fold(usize),
    Visibility(usize),
    Lock(usize),
    FilterTree,
    Remote(bool),
    OpenPrefab,
    ApplyPrefab,
    RevertPrefab,
    /// The rig of a model, by its path in the project.
    EditRig(String),
    AddComponent,
    Component(String),
    FoldComponent(usize),
    RemoveComponent(usize),
    Property(Property),
    Choice(Property, String),
    DockTab(Tab),
    AssetCategory(Category),
    AssetSearch,
    AssetList,
    Asset(usize),
    /// The textures below the card of a model.
    AssetFold(usize),
    Severity(Option<Severity>),
    ConsoleLocation(usize),
    ProfilerHint,
    /// A folded run of numbered siblings in the tree.
    Group(u64),
    Popover(Part),
    PopoverBody,
    PopoverClose,
    PopoverPreset(usize),
    PopoverText,
    ClipStep(Control, i32),
    ClipPlay,
    ClipLoop,
    ClipCopy,
    ClipSave,
    ClipApply,
    Timeline,
    /// A button over the 3D view.
    View3D(viewport3d::Chip),
    /// An entry of the menu "Arrange" of the 3D view.
    Arrange(viewport3d::Arrange),
    /// A tag in the list of all of them, and how many of the chosen have it.
    Tag(String, tags::Has),
    /// One that the project doesn't have yet.
    NewTag(String),
    /// Takes a tag from all that are chosen.
    TakeTag(String),
    ManageTags,
    /// The icon of an entity in the 3D view.
    Mark(usize),
    PlaceMarks,
    PlaceKind(String),
    NewKind,
    Listed(marker_list::Press),
    KindDialog(marker_kinds::Press),
    Environment(environment3d::Press),
}

/// A line of a menu that only says what the ones below it are.
fn heading(text: &str) -> (String, Hit) {
    (text.to_owned(), Hit::Note)
}

/// The tooltip of a region, without copying text that is kept elsewhere.
enum Hint {
    Static(&'static str),
    Owned(String),
    Kept(Rc<str>),
    Reason(Arc<str>),
}

impl Hint {
    fn as_str(&self) -> &str {
        match self {
            Self::Static(text) => text,
            Self::Owned(text) => text,
            Self::Kept(text) => text,
            Self::Reason(text) => text,
        }
    }
}

impl From<&'static str> for Hint {
    fn from(text: &'static str) -> Self {
        Self::Static(text)
    }
}

impl From<String> for Hint {
    fn from(text: String) -> Self {
        Self::Owned(text)
    }
}

impl From<Rc<str>> for Hint {
    fn from(text: Rc<str>) -> Self {
        Self::Kept(text)
    }
}

impl From<Arc<str>> for Hint {
    fn from(text: Arc<str>) -> Self {
        Self::Reason(text)
    }
}

struct Region {
    area: Rect,
    hit: Hit,
    hint: Hint,
}

impl Region {
    fn new(area: Rect, hit: Hit, hint: impl Into<Hint>) -> Self {
        Self {
            area,
            hit,
            hint: hint.into(),
        }
    }
}

/// What puts `input` into one of the fields that say where an entity is.
fn place_write(doc: &Document, id: usize, key: &str, input: &str) -> Result<Write, String> {
    if doc.is_3d() {
        let mut place = doc.entities[id].place(&doc.source);
        let value = document::vector3(input).ok_or("Enter three numbers as (x, y, z)")?;
        match key {
            "position" => place.position = value,
            "rotation" => place.rotation = value,
            "scale" => place.scale = value,
            _ => return Err("A 3D entity has no such field".into()),
        }
        return Ok(Write::Place(place));
    }
    let mut transform = doc.entities[id].transform(&doc.source);
    if key == "rotation" {
        let degrees = document::measure(input).filter(|(_, unit)| matches!(*unit, "" | "deg"));
        transform.rotation = degrees.ok_or("Enter an angle such as 90deg")?.0;
    } else if key == "origin" {
        transform.pivot = document::pivot_of(input).ok_or("There is no such origin")?;
    } else {
        let vector = vector(input).ok_or("Enter two numbers as (x, y)")?;
        match key {
            "position" => transform.position = vector,
            "scale" => transform.scale = vector,
            "size" => transform.size = vector.max(Vec2::ONE),
            _ => return Err("Unknown transform field".into()),
        }
    }
    Ok(Write::Transform(transform))
}

fn label(canvas: &mut Canvas, font: &Font, value: &str, x: f32, y: f32, ink: Color) {
    canvas.text(font, value, Vec2::new(x, y), 13.0, ink);
}

fn pill(ctx: &mut Paint<'_>, rect: Rect, text: &str, active: bool) {
    let t = ctx.theme;
    // A chosen pill is filled neutrally: the accent is for the one thing to do.
    let fill = if active {
        t.text.with_alpha(0.12)
    } else {
        t.raised()
    };
    ctx.canvas.rounded_rect(rect, 5.0, fill);
    if active {
        ctx.canvas.stroke_rect(rect, 5.0, 1.0, t.hairline_strong());
    }
    let width = ctx.font.measure(text, 13.0).x;
    ctx.canvas.clipped(rect, |canvas| {
        label(
            canvas,
            ctx.font,
            text,
            rect.x + ((rect.width - width) * 0.5).max(4.0),
            rect.center().y - 8.0,
            t.text,
        )
    });
}

/// How a toolbar button looks.
#[derive(Clone, Copy)]
enum Button {
    /// The one filled button at rest: Play.
    Go,
    /// The same button while the game runs.
    Stop,
    /// A lesser action that is still a button to look at: Publish.
    Secondary,
    Plain,
    /// Like it, and nothing around it until the pointer is there.
    Quiet,
    /// A toggle that is on, filled neutrally.
    On,
    /// It can't be used now.
    Off,
    /// The same of one that has nothing around it.
    Faint,
}

fn tool_button(ctx: &mut Paint<'_>, rect: Rect, text: &str, look: Button, hovered: bool) {
    icon_button(ctx, rect, None, text, look, hovered);
}

/// A button with a codicon, or its fallback glyph, before its text.
fn icon_button(
    ctx: &mut Paint<'_>,
    rect: Rect,
    glyph: Option<(&str, &str)>,
    text: &str,
    look: Button,
    hovered: bool,
) {
    let t = ctx.theme;
    let on = |fill: Color| {
        if fill.luminance() > 0.35 {
            Color::rgb8(14, 20, 16)
        } else {
            Color::WHITE
        }
    };
    let (fill, edge, ink) = match look {
        Button::Go | Button::Stop => {
            let base = if matches!(look, Button::Go) {
                t.success
            } else {
                t.danger
            };
            let fill = if hovered {
                base.lerp(t.text, 0.12)
            } else {
                base
            };
            (Some(fill), None, on(fill))
        }
        Button::Secondary => (
            Some(if hovered { t.hover } else { t.raised() }),
            Some(t.hairline_strong()),
            t.text,
        ),
        Button::Plain => (hovered.then_some(t.hover), Some(t.hairline()), t.text),
        Button::Quiet => (hovered.then_some(t.hover), None, t.text),
        Button::On => (
            Some(t.text.with_alpha(0.12)),
            Some(t.hairline_strong()),
            t.text,
        ),
        Button::Off => (None, Some(t.hairline()), t.text.with_alpha(0.45)),
        Button::Faint => (None, None, t.text.with_alpha(0.45)),
    };
    if let Some(fill) = fill {
        ctx.canvas.rounded_rect(rect, 5.0, fill);
    }
    if let Some(edge) = edge {
        ctx.canvas.stroke_rect(rect, 5.0, 1.0, edge);
    }
    let lead = match glyph {
        Some(_) if text.is_empty() => 16.0,
        Some(_) => 19.0,
        None => 0.0,
    };
    let width = ctx.font.measure(text, 13.0).x + lead;
    let x = rect.x + ((rect.width - width) * 0.5).max(4.0);
    ctx.canvas.clipped(rect, |canvas| {
        if let Some((name, fallback)) = glyph {
            icon(
                canvas,
                ctx.font,
                Rect::new(x, rect.y, 16.0, rect.height),
                name,
                fallback,
                ink,
            );
        }
        label(canvas, ctx.font, text, x + lead, rect.center().y - 8.0, ink)
    });
}

fn icon(canvas: &mut Canvas, font: &Font, rect: Rect, name: &str, fallback: &str, color: Color) {
    let icons = Font::icons();
    let mut bytes = [0; 4];
    let (font, text): (&Font, &str) = if let Some(ch) = crate::theme::Theme::codicon(name) {
        (&icons, ch.encode_utf8(&mut bytes))
    } else {
        (font, fallback)
    };
    let width = font.measure(text, 13.0).x;
    label(
        canvas,
        font,
        text,
        rect.center().x - width * 0.5,
        rect.center().y - 8.0,
        color,
    );
}

#[derive(Clone, Copy)]
struct Regions {
    tree: Rect,
    view: Rect,
    inspect: Rect,
    dock: Rect,
    splits: [Rect; 3],
}

#[derive(Clone)]
enum Edit {
    Name(usize),
    Tree,
    Assets,
    Component,
    /// What to make, in the menu of new things.
    New,
    /// Which file of a list with all of them.
    File,
    /// Another name for a state of the running game.
    State(String),
    Field(usize, Property),
    /// A tag to give or to take.
    Tag,
    /// What the list of markers is searched for.
    Find,
    /// Another name in every file of the project.
    Rename(project_names::What, String),
    DeclareTag,
    /// What a new preset of the environment is called.
    Preset,
}

struct Pictures {
    document: PathBuf,
    revision: u64,
    entities: Rc<[Option<Rc<Path>>]>,
}

/// A pane of the workspace that scrolls.
#[derive(Clone, Copy)]
enum Pane {
    Tree,
    Inspector,
    Dock,
}

struct Editor {
    kind: Edit,
    text: String,
    all: bool,
    /// Which number of a field with several is typed, and all of them as they were.
    axis: Option<(usize, String)>,
    /// Why the document didn't take the text.
    fault: Option<String>,
    /// Those that are chosen have different values there. Nothing is written until somebody types one.
    differs: bool,
}

impl Editor {
    /// The value of the whole field. Who types all numbers of one at once can do so in any of them.
    fn value(&self, count: usize) -> String {
        let text = self.text.trim();
        match &self.axis {
            Some((axis, raw)) if !text.contains(['(', ',']) => {
                let mut values: Vec<_> = inspector::parts(raw).filter(|part| !part.is_empty()).collect();
                values.resize(count.max(axis + 1), "0");
                values[*axis] = text;
                format!("({})", values.join(", "))
            }
            Some(_) if !text.starts_with('(') => format!("({text})"),
            _ => self.text.clone(),
        }
    }
}

#[derive(Clone)]
enum Popup {
    Scenes,
    Pipeline,
    Samples,
    States,
    Create,
    Components,
    Options(Property, Vec<(String, String)>),
    Prefabs,
    /// What the 3D view can show in place of the finished picture.
    Views,
    /// What can be done with all that is chosen in the 3D view.
    Arrange,
    /// The tags of the project, for the field that they are in.
    Tags(Property, Vec<String>),
    /// The kinds of markers.
    Kinds,
}

/// How well a name fits what is typed, which is in lower case: 0 when that is a whole word of it, 1 when a word begins with
/// it, 2 when it is somewhere inside, and nothing when it isn't there at all.
fn fits(name: &str, typed: &str) -> Option<u8> {
    let letters: Vec<char> = name.chars().collect();
    let small: Vec<char> = letters.iter().map(|letter| letter.to_lowercase().next().unwrap_or(*letter)).collect();
    let typed: Vec<char> = typed.chars().collect();
    if typed.is_empty() {
        return Some(0);
    }
    let places = small.windows(typed.len()).enumerate().filter(|(_, part)| *part == typed);
    let ranks = places.map(|(at, _)| {
        // The names of components are written together, `OmniLight3D`.
        let begins = at == 0 || !letters[at - 1].is_alphanumeric() || letters[at].is_uppercase() && letters[at - 1].is_lowercase();
        let ends = letters.get(at + typed.len()).is_none_or(|next| !next.is_alphanumeric());
        match (begins, ends) {
            (true, true) => 0,
            (true, false) => 1,
            _ => 2,
        }
    });
    ranks.min()
}

/// The entries of a menu that fit what is typed, the best first, as Enter takes the first one. Without that, `rain` finds
/// "Yard terrain" before "Rain".
fn best_first(entries: impl Iterator<Item = (String, Hit)>, typed: &str) -> Vec<(String, Hit)> {
    let mut found: Vec<_> = entries.filter_map(|entry| Some((fits(&entry.0, typed)?, entry))).collect();
    // Those that fit equally well stay in their order.
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, entry)| entry).collect()
}

impl Popup {
    /// What opens it when it is pressed, and what it then stands beside.
    fn opened_by(&self) -> Option<Hit> {
        match self {
            Self::Scenes => Some(Hit::SceneMenu),
            Self::Samples => Some(Hit::SamplesMenu),
            Self::States => Some(Hit::StatesMenu),
            Self::Pipeline => Some(Hit::PipelineMenu),
            Self::Views => Some(Hit::View3D(viewport3d::Chip::Views)),
            Self::Arrange => Some(Hit::Arrange(viewport3d::Arrange::Menu)),
            Self::Create => Some(Hit::AddEntity),
            Self::Components => Some(Hit::AddComponent),
            Self::Options(property, _) | Self::Tags(property, _) => Some(Hit::Property(property.clone())),
            Self::Kinds => Some(Hit::PlaceMarks),
            Self::Prefabs => None,
        }
    }
}

enum Drag {
    Split(usize),
    Pan {
        point: Vec2,
        pan: Vec2,
    },
    Tree {
        id: usize,
        start: Vec2,
    },
    Asset {
        index: usize,
        start: Vec2,
    },
    Gizmo {
        id: usize,
        handle: Handle,
        point: Vec2,
        initial: Transform,
        /// The others that are chosen and go with it.
        along: AlongFlat,
        before: String,
    },
    /// A frame that chooses what is in it.
    Frame(Vec2),
    Scrub {
        id: usize,
        property: Property,
        axis: usize,
        point: Vec2,
        raw: String,
        /// The others that are chosen, with what they had.
        others: Vec<(usize, Property, String)>,
        before: String,
    },
    /// A large control of the tab Environment, the time or the weather.
    Environment {
        control: environment3d::Press,
        bar: Rect,
        before: String,
    },
    /// The slider of a bounded field, where `bar` was painted.
    Range {
        id: usize,
        property: Property,
        bar: Rect,
        before: String,
    },
    Popover {
        part: Part,
        before: String,
    },
    /// The timeline, by the area that was hit.
    Timeline {
        area: Rect,
    },
}

/// What [`EngineWorkspaceView::follow_folder`] found.
#[derive(Default)]
pub(crate) struct FolderNews {
    /// Whether something is to be drawn again.
    pub redraw: bool,
    /// The scripts that were written.
    pub scripts: Vec<(PathBuf, String)>,
    pub moved: Vec<moved::Moved>,
    /// Models, pictures, sounds, tile maps and prefabs that were written, came or went, as the game names them.
    pub assets: Vec<String>,
}

pub(crate) struct EngineWorkspaceView {
    /// The row at the top while the workspace has a window of its own.
    own_window: Option<window_bar::WindowBar>,
    root: Option<PathBuf>,
    document: Option<Document>,
    open_documents: HashMap<PathBuf, Document>,
    scenes: Vec<PathBuf>,
    selected: Option<usize>,
    /// What is chosen beside it, and how many entities the document had then.
    also: (Vec<usize>, usize),
    tree: SceneTree,
    viewport: Viewport,
    view3d: viewport3d::Held,
    /// Those of files that are no scenes. One of them may be in front of the document.
    editors: file_editor::FileEditors,
    /// The models of the project, for everything that shows them. Empty until something does.
    library3d: RefCell<Option<Rc<library3d::Library3D>>>,
    inspector: Inspector,
    dock: AssetsDock,
    widths: [f32; 3],
    hits: RefCell<Vec<Region>>,
    context: Cell<Option<usize>>,
    context_property: RefCell<Option<Property>>,
    popup: Option<Popup>,
    edit: Option<Editor>,
    drag: Option<Drag>,
    hover: Option<Vec2>,
    /// Where the open list is, as it was painted last.
    popup_area: Cell<Option<Rect>>,
    click: Option<(Hit, f64)>,
    space: bool,
    eject: bool,
    pub(crate) running: bool,
    pub(crate) paused: bool,
    pub(crate) frame_ms: f32,
    /// What is wrong with the scripts that the running game was sent last, with a few words on what it runs now.
    pub(crate) refused: Option<(&'static str, crate::bridge::DiagnosticItem)>,
    play_document: Option<Document>,
    play_keep: bool,
    /// The scene that runs, as the preview was last told of it.
    live: Option<Document>,
    /// The scene the running game went to, when it isn't the open one.
    elsewhere: Option<String>,
    /// Documents that a busy disk is still writing.
    saves: saves::Saves,
    /// When the files of the open documents were looked at last, and as what.
    files_seen: (Option<Instant>, HashMap<PathBuf, (Option<SystemTime>, u64)>),
    /// The last document that was chosen, if it can't be read.
    unread: Option<Unread>,
    /// The scene the project says the game starts with.
    first_scene: Option<PathBuf>,
    /// Notices what other programs do in the folder of the project.
    lister: Lister,
    /// Files from outside the project that are being copied into it.
    incoming: Vec<incoming::Incoming>,
    files_to_open: Vec<(PathBuf, Option<(usize, usize)>)>,
    scripts: Vec<(Rc<document::Script>, PathBuf)>,
    behaviours: HashMap<String, (PathBuf, (usize, usize))>,
    prefab_target: Option<Option<usize>>,
    /// The directory the references of the open document start from.
    project: Option<PathBuf>,
    thumbs: ThumbCache,
    /// The pictures of the scene tree's rows, for a document and its revision.
    pictures: RefCell<Option<Pictures>>,
    /// Where each prefab reference of the tree leads, until the files are listed again.
    located: RefCell<HashMap<String, Option<Rc<Path>>>>,
    popover: Option<Popover>,
    /// What a dragged asset would look like, for as long as it is dragged over.
    ghost: Option<Ghost>,
    /// Where an `Alt` click waits for the running game's answer.
    pending_pick: Option<(Rect, Vec2)>,
    play: PlayState,
    /// Where the view and the tree were last painted.
    view_area: Cell<Rect>,
    tree_area: Cell<Rect>,
    /// Whether `Shift` was held for the click being handled.
    shift: bool,
    /// The same of `Ctrl`, or `Cmd` on a Mac.
    primary: bool,
    /// What the files of the project call their tags, kinds of markers and fields.
    names: project_names::ProjectNames,
    marks: markers3d::Held,
    list: marker_list::MarkerList,
    checks: marker_checks::Checks,
    kind_dialog: Option<marker_kinds::KindDialog>,
    environment: environment3d::EnvironmentTab,
    /// An entity the view moves to once it has the scene.
    goes_to: Option<usize>,
    /// The entity the game is to begin at, for the app to start it.
    play_from: Option<String>,
    /// The files that are open as text with changes that aren't saved.
    pub(crate) unsaved_tabs: Vec<PathBuf>,
}

/// Fields as the lines of a component.
fn lines_of(fields: &[(String, String)]) -> String {
    fields.iter().map(|(name, value)| format!("{name}: {value}")).collect::<Vec<_>>().join("\n")
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

impl EngineWorkspaceView {
    pub(crate) fn new() -> Self {
        Self {
            own_window: None,
            root: None,
            document: None,
            open_documents: HashMap::new(),
            scenes: Vec::new(),
            selected: None,
            also: Default::default(),
            tree: SceneTree::default(),
            viewport: Viewport::default(),
            view3d: Default::default(),
            editors: Default::default(),
            library3d: Default::default(),
            inspector: Inspector::default(),
            dock: AssetsDock::default(),
            widths: [244.0, 306.0, 202.0],
            hits: RefCell::new(Vec::new()),
            context: Cell::new(None),
            context_property: RefCell::new(None),
            popup: None,
            edit: None,
            drag: None,
            hover: None,
            popup_area: Cell::default(),
            click: None,
            space: false,
            eject: false,
            running: false,
            paused: false,
            frame_ms: 0.0,
            refused: None,
            play_document: None,
            saves: saves::Saves::default(),
            files_seen: Default::default(),
            unread: None,
            first_scene: None,
            lister: Lister::default(),
            play_keep: false,
            live: None,
            elsewhere: None,
            files_to_open: Vec::new(),
            incoming: Vec::new(),
            scripts: Vec::new(),
            behaviours: HashMap::new(),
            prefab_target: None,
            project: None,
            thumbs: ThumbCache::default(),
            pictures: RefCell::new(None),
            located: RefCell::new(HashMap::new()),
            popover: None,
            ghost: None,
            pending_pick: None,
            play: PlayState::default(),
            view_area: Cell::new(Rect::ZERO),
            tree_area: Cell::new(Rect::ZERO),
            shift: false,
            primary: false,
            names: Default::default(),
            marks: Default::default(),
            list: Default::default(),
            checks: Default::default(),
            kind_dialog: None,
            environment: Default::default(),
            goes_to: None,
            play_from: None,
            unsaved_tabs: Vec::new(),
        }
    }

    pub(crate) fn set_workspace_data(&mut self, root: Option<PathBuf>, preferred: Option<PathBuf>) {
        if self.root == root && self.document.is_some() {
            return;
        }
        self.root = root;
        self.project = self.root.clone();
        self.thumbs.set_root(self.root.as_deref());
        if let Some(mut document) = self.document.take() {
            if self.running && !self.play_keep {
                if let Some(baseline) = self.play_document.take() {
                    document = baseline;
                }
            }
            self.open_documents.insert(document.path.clone(), document);
        }
        self.selected = None;
        self.tree = SceneTree::default();
        self.inspector = Inspector::default();
        self.viewport.reset_assets();
        self.play_document = None;
        (self.names, self.list, self.checks) = Default::default();
        (self.kind_dialog, self.goes_to) = (None, None);
        *self.marks.get_mut() = Default::default();
        self.marks.get_mut().keeps = self.root.as_deref().map(markers3d::Keeps::read).unwrap_or_default();
        self.refresh_files();
        let first = preferred
            .filter(|path| self.scenes.contains(path))
            .or_else(|| self.first_scene.clone().filter(|path| self.scenes.contains(path)))
            .or_else(|| {
                self.scenes
                    .iter()
                    .find(|p| Category::path(p) == Some(Category::Scenes))
                    .or_else(|| self.scenes.first())
                    .cloned()
            });
        if let Some(path) = first {
            self.load(path);
        }
    }

    fn refresh_files(&mut self) {
        let listing = self.root.as_deref().map(Listing::of).unwrap_or_default();
        self.show_files(listing.paths());
        self.lister.start(listing);
        self.read_first_scene();
        self.thumbs.clear();
        self.models_changed(&[]);
        self.scene_files_changed_3d(&[], true);
        self.editors.files_changed(&[]);
        self.scripts.clear();
        self.behaviours.clear();
        self.inspector.scripts.clear();
        self.inspector.enums.clear();
        self.inspector.invalidate();
        let scripts: Vec<PathBuf> = self
            .dock
            .files
            .iter()
            .filter(|p| Category::path(p) == Some(Category::Scripts))
            .take(512)
            .cloned()
            .collect();
        for path in scripts {
            if std::fs::metadata(&path).map_or(true, |m| m.len() > 512 * 1024) {
                continue;
            }
            if let Ok(source) = std::fs::read_to_string(&path) {
                self.read_script(&path, &source);
            }
        }
    }

    /// Lists `files` among the assets. The chosen one stays chosen.
    fn show_files(&mut self, files: Vec<PathBuf>) {
        let selected = self.dock.selected.and_then(|index| self.dock.files.get(index)).cloned();
        self.dock.selected = selected.and_then(|file| files.iter().position(|other| *other == file));
        self.dock.set_files(self.root.as_deref(), files);
        self.names.forget();
        self.forget_pictures();
        self.scenes = self
            .dock
            .files
            .iter()
            .filter(|p| {
                matches!(
                    Category::path(p),
                    Some(Category::Scenes | Category::Prefabs)
                )
            })
            .cloned()
            .collect();
    }

    /// Takes over what other programs did in the project's folder: files that came, went or were written, and the
    /// layers that the project names.
    pub(crate) fn follow_folder(&mut self) -> FolderNews {
        // The list doesn't move under a drag.
        if self.drag.is_some() {
            return FolderNews::default();
        }
        let Some(root) = self.root.clone() else { return FolderNews::default() };
        let Some((now, changes)) = self.lister.poll(&root) else { return FolderNews::default() };
        if changes.moved {
            self.show_files(now.paths());
        }
        if changes.manifest {
            self.read_first_scene();
        }
        if changes.manifest || changes.written.iter().any(|path| Self::has_names(path)) {
            self.names.forget();
        }
        let of = |kinds: &[Category]| {
            let is = |path: &&PathBuf| Category::path(path).is_some_and(|kind| kinds.contains(&kind));
            changes.written.iter().chain(&changes.gone).filter(is).cloned().collect::<Vec<_>>()
        };
        let others: Vec<_> = changes.written.iter().chain(&changes.gone).cloned().collect();
        if !others.is_empty() {
            self.editors.files_changed(&others);
        }
        // The cooked models know their textures only by the files. What stands beside a model is cooked into it as well.
        let is_beside_a_model = |path: &&PathBuf| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            name.ends_with(".rig.hor") || name.ends_with(".clips.hor")
        };
        let beside: Vec<_> = others.iter().filter(is_beside_a_model).cloned().collect();
        let mut models = of(&[Category::Models, Category::Sprites]);
        models.extend_from_slice(&beside);
        if !models.is_empty() {
            self.models_changed(&models);
        }
        self.scene_files_changed_3d(&of(&[Category::Prefabs]), changes.manifest);
        self.viewport.assets_changed();
        let mut scripts = Vec::new();
        let manifest = root.join("project.hor");
        for path in of(&[Category::Scripts]).into_iter().filter(|path| *path != manifest) {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    self.script_saved(&path, &text);
                    scripts.push((path, text));
                }
                // An empty one declares nothing.
                Err(_) if changes.gone.contains(&path) => self.script_saved(&path, ""),
                Err(_) => {}
            }
        }
        let mut assets = of(&[Category::Models, Category::Sprites, Category::Audio, Category::Tilemaps, Category::Prefabs, Category::Environments]);
        assets.extend(beside);
        let inside = |path: PathBuf| Some(path.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/"));
        FolderNews { redraw: true, scripts, assets: assets.into_iter().filter_map(inside).collect(), moved: changes.renamed }
    }

    /// Goes along with files that have another name now: the open documents among them, and those that name them and have
    /// unsaved changes. Gives the latter, whose files are left as they are.
    pub(crate) fn take_names(&mut self, names: &moved::Names) -> Vec<PathBuf> {
        let Some(root) = self.root.clone() else { return Vec::new() };
        self.finish_saves();
        let others = std::mem::take(&mut self.open_documents);
        self.open_documents = others.into_iter().map(|(path, document)| (names.of(&root, &path).unwrap_or(path), document)).collect();
        let shown = self.document.iter_mut().chain(&mut self.play_document).chain(&mut self.live);
        for document in shown.chain(self.open_documents.values_mut()) {
            if let Some(new) = names.of(&root, &document.path) {
                document.path = new;
            }
            for (old, new) in names.paths() {
                document.rename_kept(old, new, &root);
            }
        }
        let mut taken = Vec::new();
        let mut errors = Vec::new();
        for document in self.document.iter_mut().chain(self.open_documents.values_mut()).filter(|document| document.dirty()) {
            let Some((text, _)) = names.apply(&document.source) else { continue };
            taken.push(document.path.clone());
            errors.extend(document.change_text(text).err());
        }
        self.read_first_scene();
        for error in errors {
            self.push_console(error, true);
        }
        taken
    }

    fn read_first_scene(&mut self) {
        self.first_scene = self.root.as_deref().and_then(|root| Some(root.join(publish::entry_scene(root)?)));
    }

    /// The scene that is open, as the game knows it: its path below the project's folder. `None` for a prefab.
    pub(crate) fn open_scene(&self) -> Option<String> {
        let path = self.document.as_ref().map(|document| &document.path)?;
        let inside = path.strip_prefix(self.root.as_deref()?).ok()?;
        (Category::path(path) == Some(Category::Scenes)).then(|| inside.to_string_lossy().replace('\\', "/"))
    }

    /// What the second Play button says: it plays the game from its first scene, and is there only while another
    /// one is open.
    fn play_first_label(&self) -> Option<String> {
        const MOST: usize = 14;
        let first = self.first_scene.as_deref()?;
        let open = self.open_scene().map(|_| &self.document.as_ref().unwrap().path)?;
        if self.running || open == first {
            return None;
        }
        let name = first.file_name()?.to_str()?;
        let name = name.strip_suffix(".scene.hor").unwrap_or(name);
        let short: String = name.chars().take(MOST).collect();
        Some(format!("Play {short}{}", if short.len() < name.len() { "\u{2026}" } else { "" }))
    }

    /// When [`Self::follow_folder`] wants to be asked again.
    pub(crate) fn folder_delay(&self) -> Option<Duration> {
        self.lister.delay()
    }

    /// Takes what the script at `path` declares: its behaviours and their fields.
    fn read_script(&mut self, path: &Path, source: &str) {
        for (name, line, column) in document::behaviour_locations(source) {
            self.behaviours
                .entry(name)
                .or_insert_with(|| (path.to_path_buf(), (line, column)));
        }
        for script in document::script_components(source) {
            let script = Rc::new(script);
            self.inspector.scripts.insert(script.name.clone(), Rc::clone(&script));
            self.scripts.push((script, path.to_path_buf()));
        }
        let enums = document::script_enums(source).into_iter();
        self.inspector.enums.extend(enums.map(|(name, words)| (name, words.into(), path.to_path_buf())));
    }

    /// A script of this project was written. What it declares is read again, so the inspector
    /// and the jump arc go by the new defaults.
    pub(crate) fn script_saved(&mut self, path: &Path, source: &str) {
        if Category::path(path) == Some(Category::Environments) {
            self.names.forget();
        }
        if Category::path(path) != Some(Category::Scripts) || source.len() > 512 * 1024 {
            return;
        }
        // A file that is gone still has the folder it was in.
        let real = |p: &Path| {
            let there = |up: &Path| Some(up.canonicalize().ok()?.join(p.strip_prefix(up).ok()?));
            p.ancestors().find_map(there).unwrap_or_else(|| p.to_path_buf())
        };
        let written = real(path);
        if !self
            .root
            .as_deref()
            .is_some_and(|root| written.starts_with(real(root)))
        {
            return;
        }
        let shown = &mut self.inspector.scripts;
        self.scripts.retain(|(script, held)| {
            let stale = real(held) == written;
            if stale {
                shown.remove(&script.name);
            }
            !stale
        });
        self.behaviours.retain(|_, (held, _)| real(held) != written);
        self.inspector.enums.retain(|(_, _, held)| real(held) != written);
        self.read_script(path, source);
        self.names.forget();
        self.inspector.invalidate();
        self.play.forget();
    }

    pub(crate) fn push_console(&mut self, text: String, stderr: bool) {
        self.dock.push(text, stderr);
    }
    /// Adds to the last line of the game, and ends it.
    pub(crate) fn grow_console(&mut self, text: &str, stderr: bool, ends: bool) {
        self.dock.grow(text, stderr, ends);
    }
    pub(crate) fn drain_open(&mut self) -> Vec<(PathBuf, Option<(usize, usize)>)> {
        std::mem::take(&mut self.files_to_open)
    }

    pub(crate) fn set_runtime(&mut self, running: bool, paused: bool) {
        if running && !self.running {
            self.editors.go_behind();
            self.play_document = self.document.clone();
            self.play_keep = false;
            self.elsewhere = None;
            self.play.begin();
        } else if !running && self.running {
            self.play.end();
            if let Some(document) = self.play_document.take()
                && !self.play_keep
            {
                self.document = Some(document);
                self.result(Ok(()));
            }
            self.live = None;
            self.eject = false;
            self.tree.remote = false;
            self.tree.remote_rows.clear();
            self.dock.metrics = None;
            self.dock.worker_tasks.clear();
            self.dock.worker_count = 0;
        }
        self.running = running;
        self.paused = paused;
    }

    /// From here on edits of the open document go to the preview, when it runs `scene`.
    pub(crate) fn follow_scene(&mut self, scene: &std::path::Path) {
        self.live = self.document.as_ref().filter(|document| same_file(&document.path, scene)).cloned();
        let inside = self.root.as_deref().and_then(|root| scene.strip_prefix(root).ok()).unwrap_or(scene);
        self.elsewhere = self.live.is_none().then(|| inside.to_string_lossy().replace('\\', "/"));
    }

    /// Takes over what other programs, agents and the text editor wrote into the files of the open documents. A
    /// running game hears of it like of any edit. Whether something is to be drawn again.
    pub(crate) fn follow_files(&mut self) -> bool {
        let looked = &mut self.files_seen.0;
        if self.drag.is_some() || self.edit.is_some() || looked.is_some_and(|at| at.elapsed() < LOOK_AT_FILES) {
            return false;
        }
        *looked = Some(Instant::now());
        self.remember_choice();
        if let Some(unread) = self.unread.take_if(|unread| self.document.is_none() && modified(&unread.path) != unread.written)
        {
            self.load(unread.path);
        }
        let seen = &self.files_seen.1;
        let open = self.document.iter().map(|document| &document.path).chain(self.open_documents.keys());
        let mut changed = Vec::new();
        for path in open {
            // Until its save is through, the file has a text of Hex that the document doesn't count as its own yet.
            if self.saves.is_writing(path) {
                continue;
            }
            let stamp = std::fs::metadata(path).map_or((None, 0), |file| (file.modified().ok(), file.len()));
            let before = seen.get(path);
            // Many programs delete a file and write it anew, so only one that is still missing at the next look is
            // gone. A length says which look it is.
            let stamp = match before {
                Some((None, looks)) if stamp.0.is_none() => (None, 2.max(*looks)),
                Some(_) if stamp.0.is_none() => (None, 1),
                _ => stamp,
            };
            if before != Some(&stamp) && (before.is_some() || stamp.0.is_some()) {
                changed.push((path.clone(), stamp));
            }
        }
        let mut redraw = self.document.as_mut().is_some_and(document::Document::follow_prefabs);
        for (path, stamp) in changed {
            if stamp.0.is_none() {
                self.files_seen.1.insert(path.clone(), stamp);
                if stamp.1 == 2 {
                    if self.is_unsaved(&path) { self.saves.changed(path) } else { self.saves.gone(path) }
                    redraw = true;
                }
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            self.files_seen.1.insert(path.clone(), stamp);
            let shown = self.document.as_ref().is_some_and(|document| document.path == path);
            let chosen: Vec<Vec<String>> = match &self.document {
                Some(document) if shown => {
                    let mut names = pipeline::numbered_paths(document);
                    let also = self.also.0.iter().copied();
                    let ids = self.selected.into_iter().chain(also).filter(|id| *id < names.len());
                    ids.collect::<Vec<_>>().into_iter().map(|id| std::mem::take(&mut names[id])).collect()
                }
                _ => Vec::new(),
            };
            // What a stopped game leaves behind is the scene as its file has it.
            let kept = self.play_document.as_mut().filter(|document| document.path == path);
            let waits = kept.map(|kept| kept.follow_file(text.clone()).is_err() && kept.dirty());
            let document = if shown { self.document.as_mut() } else { self.open_documents.get_mut(&path) };
            let Some(document) = document else { continue };
            match document.follow_file(text) {
                Ok(false) => {}
                Ok(true) if shown => {
                    let names = pipeline::numbered_paths(document);
                    let find = |name: &Vec<String>| names.iter().position(|other| other == name);
                    let mut found = chosen.iter().filter_map(find);
                    self.selected = found.next();
                    self.also.0 = found.collect();
                    self.popover = None;
                    self.forget_pictures();
                    self.result(Ok(()));
                    redraw = true;
                }
                Ok(true) => redraw = true,
                Err(_) if waits.unwrap_or_else(|| document.dirty()) => {
                    self.saves.changed(path);
                    redraw = true;
                }
                Err(why) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    self.push_console(format!("{name}: {why}"), true);
                    redraw = true;
                }
            }
        }
        redraw
    }

    /// What the preview has not been told of yet.
    pub(crate) fn live_edits(&mut self) -> Vec<horizon::bridge::BridgeMessage> {
        let (Some(live), Some(doc)) = (&mut self.live, &self.document) else {
            return Vec::new();
        };
        if !self.running
            || live.revision() == doc.revision()
            || live.source == doc.source
            || live.path != doc.path
        {
            return Vec::new();
        }
        let inspector = &self.inspector;
        let mut edits = pipeline::live_edits(live, doc, &|script, field| inspector.script_default(script, field));
        live.clone_from(doc);
        for edit in &mut edits {
            // The game knows its files by their place in the project.
            if let horizon::bridge::BridgeMessage::AddToScene { path, .. } = edit
                && let Some(root) = &self.root
                && let Ok(inside) = doc.path.strip_prefix(root)
            {
                *path = inside.to_string_lossy().replace('\\', "/");
            }
        }
        edits
    }

    fn set_preset(&mut self, word: &str) {
        let Some(doc) = &mut self.document else {
            return;
        };
        let result = pipeline::set_preset(doc, word);
        if let Ok(id) = result {
            self.select(Some(id));
        }
        self.result(result.map(|_| ()));
    }

    /// The game went to another scene by itself. Where it is and what it changes there has nothing to do with the
    /// open document, unless that is the scene.
    fn game_is_in(&mut self, scene: &str) {
        let path = self.root.as_deref().unwrap_or(Path::new("")).join(scene);
        let is_open = self.document.as_ref().is_some_and(|document| same_file(&document.path, &path));
        let known = if is_open { self.elsewhere.is_none() } else { self.elsewhere.as_deref() == Some(scene) };
        if known {
            return;
        }
        self.play.begin();
        self.tree.remote_rows.clear();
        // The game read the file, which may be behind the document. The next look sends what differs.
        self.live = if is_open { Document::load(&path).ok() } else { None };
        self.elsewhere = (!is_open).then(|| scene.to_owned());
        self.push_console(format!("The game is in {scene} now."), false);
    }

    pub(crate) fn runtime_sample(&mut self, mut sample: runtime::Sample) {
        if let Some(scene) = sample.scene.take() {
            if self.play.scene.as_deref() != Some(&*scene) {
                self.play.scene = Some(scene.clone());
            }
            self.game_is_in(&scene);
        }
        if self.elsewhere.is_some() {
            (sample.entities, sample.replay, sample.changes, sample.picked) = (None, None, None, None);
        }
        if let Some(history) = sample.history {
            // The game may show an earlier tick than the one it was asked for.
            if self.play.history.is_some_and(|before| history.tick < before.tick) {
                self.play.trails.rewind(history.tick);
            }
            self.play.set_history(history);
        }
        if let Some(places) = sample.entities {
            self.play.live.set_places(places);
            self.select_stopped();
        }
        if let Some(replay) = &sample.replay {
            self.show_replay(replay);
        }
        if let Some(picked) = sample.picked {
            self.picked(picked);
        }
        if let Some(changes) = &sample.changes {
            self.take_changes(changes);
        }
        if let Some(heat) = sample.heat {
            self.play.heat = heat;
        }
        if let Some(states) = sample.states.take() {
            self.play.states = states;
        }
        if let Some(rows) = sample.rows {
            self.tree.remote_rows = rows;
        }
        if let Some(metrics) = sample.metrics {
            self.dock.metrics = Some(metrics);
        }
        if let Some(count) = sample.worker_count {
            self.dock.worker_count = count;
        }
        if let Some(tasks) = sample.worker_tasks {
            self.dock.worker_tasks = tasks;
        }
        for (message, stderr) in sample.logs {
            // A drag that the preview cannot follow says so once.
            if stderr
                && self
                    .dock
                    .console
                    .back()
                    .is_some_and(|line| line.text == message)
            {
                continue;
            }
            self.push_console(message, stderr);
        }
    }

    /// What is chosen, how far the scene is moved and zoomed, the view it is drawn in, and where a thing stands there.
    #[cfg(test)]
    pub(crate) fn seen(&self, id: usize) -> (Option<usize>, Vec2, f32, Rect, Vec2) {
        let (view, scene) = (&self.viewport, self.view_area.get());
        let at = self.document.as_ref().map_or(Vec2::ZERO, |doc| doc.world(id).translation);
        (self.selected(), view.pan, view.zoom_goal, scene, view.to_screen(scene, at))
    }

    /// The scene or prefab on show.
    pub(crate) fn document_path(&self) -> Option<&Path> {
        self.document
            .as_ref()
            .map(|document| document.path.as_path())
    }

    /// Where the travelling picture lands in a view laid out at `bounds`: on the picked entity,
    /// or in the middle of the viewport.
    pub(crate) fn morph_target(&self, bounds: Rect) -> Rect {
        let view = self.layout(bounds).view;
        let middle = Rect::from_min_size(view.center() - Vec2::splat(32.0), Vec2::splat(64.0));
        let (Some(document), Some(id)) = (&self.document, self.selected) else {
            return middle;
        };
        let on_screen = if document.is_3d() {
            self.place_3d(view, document, id).unwrap_or(middle)
        } else {
            self.viewport.screen_rect(view, document, id)
        };
        if on_screen.width >= ICON_MIN
            && on_screen.height >= ICON_MIN
            && view.contains(on_screen.center())
        {
            on_screen
        } else {
            middle
        }
    }

    /// The thumbnail that stands for the picked entity, as far as it has been made.
    pub(crate) fn morph_picture(&self) -> Option<morph::Picture> {
        let document = self.document.as_ref()?;
        let base = self
            .selected
            .and_then(|id| document.entities.get(id))
            .and_then(|entity| entity.base.as_deref())
            .zip(self.project.as_deref())
            .and_then(|(base, root)| prefabs::locate(root, base).ok());
        self.thumbs.poll();
        Some(morph::Picture(
            self.thumbs.of(base.as_deref().unwrap_or(&document.path)),
        ))
    }

    pub(crate) fn focus_document(&mut self, path: PathBuf, line: usize) {
        if !matches!(
            Category::path(&path),
            Some(Category::Scenes | Category::Prefabs)
        ) {
            return;
        }
        if self.document.as_ref().is_some_and(|document| document.path == path) {
            self.editors.go_behind();
        } else {
            self.load(path.clone());
        }
        if let Some(doc) = self.document.as_ref().filter(|doc| doc.path == path)
            && let Some(id) = doc.entity_at_line(line)
        {
            self.select(Some(id));
            self.reveal(id);
        }
    }

    fn entity_behaviour(&self, id: usize) -> Option<&(PathBuf, (usize, usize))> {
        let node = self.document.as_ref()?.entities.get(id)?;
        node.components
            .iter()
            .find_map(|component| self.behaviours.get(component.kind.rsplit('.').next()?))
            .or_else(|| {
                let root = self.project.as_deref()?;
                let mut base = node.base.clone();
                for _ in 0..prefabs::MAX_PREFAB_DEPTH {
                    let path = prefabs::locate(root, base.as_deref()?).ok()?;
                    let cached = self.open_documents.get(&path);
                    let stored = if cached.is_none() {
                        Document::load(&path).ok()
                    } else {
                        None
                    };
                    let prefab = cached.or(stored.as_ref())?.entities.first()?;
                    if let Some(script) = prefab.components.iter().find_map(|component| {
                        self.behaviours.get(component.kind.rsplit('.').next()?)
                    }) {
                        return Some(script);
                    }
                    base.clone_from(&prefab.base);
                }
                None
            })
    }

    fn load(&mut self, path: PathBuf) {
        if self.running {
            self.push_console("Stop the preview before switching documents.".into(), true);
            return;
        }
        self.editors.go_behind();
        if self.document.as_ref().is_some_and(|doc| doc.path == path) {
            return;
        }
        let next = self
            .open_documents
            .remove(&path)
            .map_or_else(|| Document::load(&path), Ok);
        match next {
            Ok(document) => {
                if let Some(previous) = self.document.take() {
                    self.open_documents.insert(previous.path.clone(), previous);
                }
                self.selected = (!document.entities.is_empty()).then_some(0);
                self.tree.collapsed.clear();
                self.tree.offset = 0.0;
                self.inspector.scroll = 0.0;
                self.inspector.collapsed.clear();
                self.project = prefabs::base_dir(self.root.as_deref(), &document.path);
                self.document = Some(document);
                self.unread = None;
                self.saves.settled(&path);
                self.forget_pictures();
            }
            Err(error) => {
                self.push_console(format!("{}: {error}", path.display()), true);
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.saves.unread(&path, format!("{name} can't be opened, {error}"));
                self.unread = Some(Unread { written: modified(&path), path, why: error });
            }
        }
    }

    fn create_document(&mut self, prefab: bool, solid: bool) {
        if self.running {
            self.push_console("Stop the preview before creating a document.".into(), true);
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        match Document::new_file(&root, prefab, solid) {
            Ok(document) => {
                let path = document.path.clone();
                self.refresh_files();
                self.load(path);
            }
            Err(error) => self.push_console(error, true),
        }
    }

    fn result(&mut self, result: Result<(), String>) {
        // A command may have written a prefab.
        self.viewport.assets_changed();
        self.inspector.invalidate();
        self.play.forget();
        if let Err(error) = result {
            self.push_console(error, true);
        }
        if self
            .document
            .as_ref()
            .is_none_or(|doc| self.selected.is_some_and(|id| id >= doc.entities.len()))
        {
            self.selected = None;
        }
    }

    /// The scenes and prefabs with changes that are not on disk. A preview's own changes count
    /// only when they are being kept.
    pub(crate) fn unsaved_documents(&self) -> Vec<String> {
        let current = if self.running && !self.play_keep {
            self.play_document.as_ref()
        } else {
            self.document.as_ref()
        };
        current
            .into_iter()
            .chain(self.open_documents.values())
            .filter(|document| document.dirty())
            .map(|document| &document.path)
            .chain(&self.editors.unsaved())
            .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
            .collect()
    }

    pub(crate) fn history(&mut self, redo: bool) {
        if self.editors.history(redo) {
            return;
        }
        self.remember_choice();
        // A scene that is saved goes along with the other files of its step, or its file would say something else than they.
        let is_of_several = |doc: &Document| doc.next_file_changes(redo).is_some_and(|all| !together::is_of_a_prefab(&all));
        let goes_along = self.document.as_ref().is_some_and(|doc| !doc.dirty() && is_of_several(doc));
        let said = match self.step_files(redo) {
            Ok(said) => said,
            Err(why) => return self.result(Err(why)),
        };
        if let Some(doc) = &mut self.document {
            if redo {
                doc.redo();
            } else {
                doc.undo();
            }
        }
        if goes_along {
            self.save_aside();
        }
        self.result(said.map_or(Ok(()), Err));
        let chosen = self.document.as_ref().map(|document| document.chosen.clone()).unwrap_or_default();
        if chosen != self.chosen() {
            self.choose(chosen);
        }
    }

    fn forget_pictures(&mut self) {
        *self.pictures.get_mut() = None;
        self.located.get_mut().clear();
    }

    /// What each row of the scene tree shows: the prefab an entity instances, else its picture.
    fn tree_pictures(&self) -> Rc<[Option<Rc<Path>>]> {
        let Some(doc) = &self.document else {
            return Rc::from([]);
        };
        let mut kept = self.pictures.borrow_mut();
        if let Some(kept) = kept.as_ref()
            && kept.revision == doc.revision()
            && kept.document == doc.path
        {
            return Rc::clone(&kept.entities);
        }
        let root = self.project.as_deref();
        let mut located = self.located.borrow_mut();
        let entities: Rc<[Option<Rc<Path>>]> = (0..doc.entities.len())
            .map(|id| match doc.entities[id].base.as_deref() {
                Some(base) => {
                    if let Some(path) = located.get(base) {
                        return path.clone();
                    }
                    let path: Option<Rc<Path>> = root
                        .and_then(|root| prefabs::locate(root, base).ok())
                        .map(Rc::from);
                    located.insert(base.to_owned(), path.clone());
                    path
                }
                None => prefabs::look(doc, id, &mut |_| None)
                    .asset_path
                    .filter(|asset| !asset.is_empty())
                    .and_then(|asset| Some(Rc::from(root?.join(asset)))),
            })
            .collect();
        *kept = Some(Pictures {
            document: doc.path.clone(),
            revision: doc.revision(),
            entities: Rc::clone(&entities),
        });
        entities
    }

    /// `path` as the open document writes a reference to it.
    fn reference(&self, path: &Path) -> String {
        match self
            .project
            .as_deref()
            .and_then(|root| path.strip_prefix(root).ok())
        {
            Some(inside) => inside.to_string_lossy().replace('\\', "/"),
            None => self.short_path(path),
        }
    }

    fn layout(&self, bounds: Rect) -> Regions {
        let above = self.head();
        let head = bounds.y + above;
        let bottom = self.widths[2].min((bounds.height - above - 135.0).max(48.0));
        let available = (bounds.width - 140.0).max(20.0);
        let left = self.widths[0].min(available * 0.45);
        let right = self.widths[1].min(available - left);
        let height = (bounds.height - above - bottom).max(0.0);
        let view = Rect::new(
            bounds.x + left,
            head,
            (bounds.width - left - right).max(0.0),
            height,
        );
        Regions {
            tree: Rect::new(bounds.x, head, left, height),
            view,
            inspect: Rect::new(view.right(), head, right, height),
            dock: Rect::new(bounds.x, view.bottom(), bounds.width, bottom),
            splits: [
                Rect::new(view.x - 4.0, head, 8.0, height),
                Rect::new(view.right() - 4.0, head, 8.0, height),
                Rect::new(bounds.x, view.bottom() - 4.0, bounds.width, 8.0),
            ],
        }
    }

    /// The pane under `point` that has something to scroll. None under an open menu or field.
    fn scroll_pane(&self, bounds: Rect, point: Vec2) -> Option<Pane> {
        if self.popup.is_some() || self.edit.is_some() || self.drag.is_some() {
            return None;
        }
        let layout = self.layout(bounds);
        if self.editors.is_in_front() && !layout.dock.contains(point) {
            None
        } else if SceneTree::list(layout.tree).contains(point) {
            (self.tree.max_scroll(self.document.as_ref(), layout.tree) > 0.0).then_some(Pane::Tree)
        } else if layout.inspect.contains(point) {
            let side = if self.shows_environment() { &self.environment.overflow } else { &self.inspector.overflow };
            (side.get() > 0.0).then_some(Pane::Inspector)
        } else if AssetsDock::body(layout.dock).contains(point) {
            (self.dock.max_scroll(layout.dock) > 0.0).then_some(Pane::Dock)
        } else {
            None
        }
    }

    fn hit(&self, point: Vec2) -> Option<Hit> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|region| region.area.contains(point))
            .map(|region| region.hit.clone())
    }

    /// Whether a point is on the scene itself, with nothing over it.
    fn is_bare(&self, view: Rect, point: Vec2) -> bool {
        view.contains(point) && self.hit(point).is_none() && self.popup.is_none() && self.edit.is_none()
    }

    /// Chooses what a right click has found. A thing that is chosen with others leaves them chosen as well.
    fn choose_for_menu(&mut self, found: Option<usize>) {
        if found.is_none_or(|id| !self.chosen().contains(&id)) {
            self.select(found);
            if let Some(id) = found {
                self.reveal(id);
            }
        }
    }

    fn select(&mut self, id: Option<usize>) {
        if self.selected != id {
            self.popover = None;
        }
        self.selected = id;
        self.also.0.clear();
        self.inspector.scroll = 0.0;
    }

    fn selected(&self) -> Option<usize> {
        let id = self.selected?;
        self.document.as_ref()?.entities.get(id).map(|_| id)
    }

    /// What the button says that opens the list of scenes.
    fn scene_title(&self) -> String {
        let shown = self.editors.title().or_else(|| {
            let document = self.document.as_ref()?;
            Some((document.path.file_name()?.to_string_lossy().into_owned(), document.dirty()))
        });
        let (name, dirty) = shown.unwrap_or_else(|| ("Scene / Prefab".into(), false));
        format!("{name}{} ⌄", if dirty { " *" } else { "" })
    }

    fn paint_toolbar(&self, ctx: &mut Paint<'_>, bounds: Rect, hits: &mut Vec<Region>) {
        ctx.canvas.fill_rect(
            Rect::new(bounds.x, bounds.y, bounds.width, TOOLBAR),
            ctx.theme.surface,
        );
        let mut x = bounds.x + 7.0;
        let title = self.scene_title();
        // Wide enough for the name with room around it, within reason.
        let wide = (ctx.font.measure(&title, 13.0).x + 28.0)
            .clamp(140.0, 250.0)
            .min(bounds.width * 0.3);
        let scene = Rect::new(x, bounds.y + 5.0, wide, 29.0);
        let own_menu = matches!(self.popup, Some(Popup::Samples | Popup::Pipeline | Popup::States));
        let hover = self.hover;
        let over = |rect: Rect| hover.is_some_and(|point| rect.contains(point));
        let toggle = |on: bool| if on { Button::On } else { Button::Plain };
        tool_button(
            ctx,
            scene,
            &title,
            toggle(self.popup.is_some() && !own_menu),
            over(scene),
        );
        hits.push(Region::new(scene, Hit::SceneMenu, "Switch scene or prefab"));
        x = scene.right() + 6.0;
        let samples_btn = Rect::new(x, scene.y, 90.0, scene.height);
        if samples_btn.right() <= bounds.right() - 108.0 {
            tool_button(
                ctx,
                samples_btn,
                "Samples ⌄",
                toggle(matches!(self.popup, Some(Popup::Samples))),
                over(samples_btn),
            );
            hits.push(Region::new(
                samples_btn,
                Hit::SamplesMenu,
                "Open a bundled sample game",
            ));
            x = samples_btn.right() + 7.0;
        } else {
            x = scene.right() + 7.0;
        }
        let first = self.play_first_label();
        let first = first.as_deref().unwrap_or_default();
        let play = [
            (
                if self.running { "Stop" } else { "Play" },
                if self.running {
                    "engine:stop"
                } else {
                    "engine:run"
                },
                if self.running { "Stop the game (F5)" } else { "Play the scene that is open (F5)" },
                "",
                74.0,
            ),
            (
                first,
                "engine:run_game",
                "Play the game from the scene it starts with",
                "",
                ctx.font.measure(first, 13.0).x + 24.0,
            ),
            ("", "engine:script_runs", "How scripts run, and how far back in time the game can go", "", 28.0),
            (
                if self.paused { "Resume" } else { "Pause" },
                "engine:pause",
                "Pause / resume (F8)",
                "Pause (F8): start the game first",
                62.0,
            ),
            (
                "Step",
                "engine:step",
                "Step one tick (.)",
                "Step one tick (.): start the game first",
                46.0,
            ),
            (
                "Back",
                "engine:back",
                "Step back (,)",
                "Step back (,): start the game first",
                46.0,
            ),
            ("Save Snapshot", "engine:save_state", "Keep the game as it is now, to load it again later", "", 108.0),
            ("Load Snapshot", "states", "The snapshots of the game that were saved", "", 108.0),
            (
                "Eject",
                "eject",
                "Eject or return to the editor camera",
                "Eject from the game camera: start the game first",
                48.0,
            ),
            (
                "Keep Changes",
                "keep",
                "Keep authored changes made during preview",
                "",
                103.0,
            ),
        ];
        for (name, action, hint, stopped, width) in play {
            let only_playing = matches!(action, "keep" | "states" | "engine:save_state");
            if (only_playing && !self.running) || (name.is_empty() && action != "engine:script_runs") {
                continue;
            }
            if x + width > bounds.right() - 100.0 {
                break;
            }
            let rect = Rect::new(x, scene.y, width, scene.height);
            let off = !self.running && !stopped.is_empty();
            let look = match action {
                "engine:run" => Button::Go,
                "engine:stop" => Button::Stop,
                _ if off => Button::Off,
                "eject" => toggle(self.eject),
                "keep" => toggle(self.play_keep),
                "states" => toggle(matches!(self.popup, Some(Popup::States))),
                _ => Button::Plain,
            };
            let glyph = match action {
                "engine:run" => Some(("debug-start", "\u{25b6}")),
                "engine:stop" => Some(("debug-stop", "\u{25a0}")),
                "engine:script_runs" => Some(("settings-gear", "\u{2699}")),
                _ => None,
            };
            icon_button(ctx, rect, glyph, name, look, over(rect) && !off);
            let hit = if action == "states" { Hit::StatesMenu } else { Hit::Toolbar(action) };
            hits.push(Region::new(rect, hit, if off { stopped } else { hint }));
            x += width + 4.0;
        }
        let render = Rect::new(x + 5.0, scene.y, 152.0, scene.height);
        if self.document.is_some() && !self.editors.is_in_front() && render.right() + 62.0 <= bounds.right() - 96.0 {
            if self.is_3d() {
                // The presets of the 2D renderer mean nothing there.
                tool_button(ctx, render, "3D detail ⌄", toggle(self.shows_detail_3d()), over(render));
                hits.push(Region::new(
                    render,
                    Hit::View3D(viewport3d::Chip::Detail),
                    DETAIL_HINT,
                ));
            } else {
                let preset = self.document.as_ref().and_then(pipeline::label);
                tool_button(
                    ctx,
                    render,
                    &format!("{} ⌄", preset.unwrap_or("Rendering")),
                    toggle(matches!(self.popup, Some(Popup::Pipeline))),
                    over(render),
                );
                hits.push(Region::new(
                    render,
                    Hit::PipelineMenu,
                    PIPELINE_HINT,
                ));
            }
            x = render.right() + 4.0;
        }
        let publish = Rect::new(bounds.right() - 96.0, scene.y, 88.0, scene.height);
        if publish.x > scene.right() + 4.0 {
            tool_button(ctx, publish, "Publish...", Button::Secondary, over(publish));
            hits.push(Region::new(
                publish,
                Hit::Toolbar("engine:publish_game"),
                "Publish Game",
            ));
        }
        if x + 62.0 <= publish.x {
            let save = Rect::new(x + 5.0, scene.y, 51.0, scene.height);
            tool_button(ctx, save, "Save", Button::Plain, over(save));
            hits.push(Region::new(
                save,
                Hit::Toolbar("save"),
                "Save scene or prefab",
            ));
        }
    }

    fn paint_view_tools(&self, ctx: &mut Paint<'_>, view: Rect, hits: &mut Vec<Region>) {
        let mut x = view.x + 8.0;
        let y = view.y + 7.0;
        for (tool, key, _) in Tool::ALL {
            let (name, hint) = match tool {
                Tool::Hand => ("grabber", "Hand / Pan (Q)"),
                Tool::Move => ("move", "Move (W)"),
                Tool::Rotate => ("sync", "Rotate (E)"),
                Tool::Scale => ("screen-full", "Scale (R)"),
                Tool::Rect => ("symbol-ruler", "Rect and pivot (T)"),
                Tool::Transform => ("target", "Transform (Y)"),
            };
            let r = Rect::new(x, y, 26.0, 26.0);
            pill(ctx, r, "", self.viewport.tool == tool);
            icon(ctx.canvas, ctx.font, r, name, key, ctx.theme.text);
            hits.push(Region::new(r, Hit::Tool(tool), hint));
            x += 29.0;
        }
        let zoom = Rect::new(view.right() - 71.0, y, 64.0, 26.0);
        let zoom_y = if zoom.x <= x { y + 30.0 } else { y };
        let zoom = Rect::new(zoom.x, zoom_y, zoom.width, zoom.height);
        pill(
            ctx,
            zoom,
            &format!("{:.0}%", self.viewport.zoom * 100.0),
            false,
        );
        hits.push(Region::new(
            zoom,
            Hit::Toolbar("zoom"),
            "Reset zoom to 100%",
        ));
        let mut x = view.x + 8.0;
        let mut y = y + 30.0;
        let snap = match self.viewport.snap {
            Some(1.0) => "1 px",
            Some(8.0) => "8 px",
            Some(16.0) => "16 px",
            Some(_) => "32 px",
            None => "No snap",
        };
        for (name, action, active) in [
            ("Grid", "grid", self.viewport.grid),
            ("Colliders", "colliders", self.viewport.colliders),
            ("Hit/Hurt", "hitboxes", self.viewport.hitboxes),
            ("Cameras", "cameras", self.viewport.cameras),
            ("Gizmos", "gizmos", self.viewport.gizmos),
            ("Script drawings", "drawings", self.viewport.drawings),
            (snap, "snap", self.viewport.snap.is_some()),
        ] {
            // Room for the check is kept either way, so that the row does not move.
            let w = ctx.font.measure(name, 13.0).x + 33.0;
            if x + w >= zoom.x && y == zoom_y || x + w >= view.right() - 7.0 {
                x = view.x + 8.0;
                y += 28.0;
            }
            let rect = Rect::new(x, y, w, 23.0);
            // Over the scene a button needs its own backing.
            ctx.canvas.rounded_rect(rect, 5.0, ctx.theme.raised());
            let look = if active { Button::On } else { Button::Plain };
            let over = self.hover.is_some_and(|point| rect.contains(point));
            let glyph = active.then_some(("check", "\u{2713}"));
            icon_button(ctx, rect, glyph, name, look, over);
            hits.push(Region::new(
                rect,
                Hit::Toolbar(action),
                match action {
                    "snap" => "Cycle pixel or grid snapping. Hold the primary modifier to invert.",
                    "drawings" => "Lines, shapes and texts that scripts draw with debug while the game runs.",
                    _ => name,
                },
            ));
            x += w + 4.0;
        }
        if self.running {
            ctx.canvas
                .stroke_rect(view, 0.0, 1.0, ctx.theme.accent.with_alpha(0.62));
            label(
                ctx.canvas,
                ctx.font,
                if self.paused { "PAUSED" } else { "PLAYING" },
                view.x + 10.0,
                view.bottom() - 24.0,
                ctx.theme.accent_text(),
            );
        }
    }

    /// Says over the running game that something is wrong with its newest scripts. A click goes to the reason.
    fn paint_refused(&self, ctx: &mut Paint<'_>, view: Rect, hits: &mut Vec<Region>) {
        let Some((text, refused)) = self.refused.as_ref().filter(|_| self.running) else { return };
        let wide = ctx.font.measure(text, 13.0).x + 33.0;
        // Above the line with the time and the counts of the renderer.
        let rect = Rect::new(view.x + 8.0, view.bottom() - 66.0, wide, 24.0);
        let over = self.hover.is_some_and(|point| rect.contains(point));
        icon_button(ctx, rect, Some(("warning", "!")), text, Button::Stop, over);
        let file = refused.path.file_name().unwrap_or_default().to_string_lossy();
        let hint = format!("{file}:{}: {}. Click to go there", refused.line + 1, refused.message);
        hits.push(Region::new(rect, Hit::Toolbar("refused"), hint));
    }

    fn options(&self, popup: &Popup) -> Vec<(String, Hit)> {
        match popup {
            Popup::Scenes => {
                let mut items = vec![
                    ("+ New 2D Scene".into(), Hit::NewFile { prefab: false, solid: false }),
                    ("+ New 3D Scene".into(), Hit::NewFile { prefab: false, solid: true }),
                    ("+ New Prefab".into(), Hit::NewFile { prefab: true, solid: false }),
                    ("+ New 3D Prefab".into(), Hit::NewFile { prefab: true, solid: true }),
                ];
                items.extend(
                    self.scenes
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (self.short_path(p), Hit::Scene(i))),
                );
                items
            }
            Popup::Samples => crate::hidl_project::samples::BUNDLED_SAMPLES
                .iter()
                .map(|s| (s.title.to_owned(), Hit::OpenSample(s.slug)))
                .collect(),
            Popup::Pipeline => pipeline::PRESETS
                .iter()
                .map(|(name, word)| ((*name).to_owned(), Hit::Preset(word)))
                .collect(),
            Popup::Create => {
                let filter = match &self.edit {
                    Some(edit) if matches!(edit.kind, Edit::New) => edit.text.to_lowercase(),
                    _ => String::new(),
                };
                let all = std::iter::once(("Empty entity".into(), Hit::Create(None)))
                    .chain(self.block_menu())
                    .chain([heading("With a component")])
                    .chain(self.component_kinds().into_iter().map(|kind| (kind.clone(), Hit::Create(Some(kind)))));
                // The headings say nothing over the few that are left.
                best_first(all.filter(|(_, hit)| filter.is_empty() || *hit != Hit::Note), &filter)
            }
            Popup::Components => {
                let filter = self
                    .edit
                    .as_ref()
                    .map_or("", |edit| edit.text.as_str())
                    .to_lowercase();
                let all = self.component_kinds().into_iter().chain(self.scripts.iter().map(|(script, _)| script.name.clone()));
                best_first(all.map(|name| (name.clone(), Hit::Component(name))), &filter)
            }
            Popup::Options(property, choices) => {
                let filter = match &self.edit {
                    Some(edit) if matches!(edit.kind, Edit::File) => edit.text.to_lowercase(),
                    _ => String::new(),
                };
                choices
                    .iter()
                    .filter(|(name, _)| filter.is_empty() || name.to_lowercase().contains(&filter))
                    .take(MOST_FILES)
                    .map(|(name, value)| (name.clone(), Hit::Choice(property.clone(), value.clone())))
                    .collect()
            }
            Popup::States => self.state_menu(),
            Popup::Views => self.view_menu(),
            Popup::Arrange => self.arrange_menu(),
            Popup::Tags(_, names) => self.tag_menu(names),
            Popup::Kinds => self.kind_menu(),
            Popup::Prefabs => self
                .scenes
                .iter()
                .enumerate()
                .filter(|(_, p)| Category::path(p) == Some(Category::Prefabs))
                .map(|(i, p)| (self.short_path(p), Hit::Scene(i)))
                .collect(),
        }
    }

    fn short_path(&self, path: &Path) -> String {
        self.root
            .as_deref()
            .and_then(|root| path.strip_prefix(root).ok())
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// The file a line of a menu stands for, to show its picture.
    fn option_file(&self, hit: &Hit) -> Option<PathBuf> {
        match hit {
            Hit::Scene(i) => self.scenes.get(*i).cloned(),
            Hit::Choice(property, value) if property.kind == Kind::Reference => {
                let file = unquote(value);
                if file.is_empty() {
                    return None;
                }
                Some(self.project.as_deref()?.join(file))
            }
            _ => None,
        }
    }

    /// Where the box to type in is: over what is typed. `None` where that isn't on show.
    fn edit_spot(&self, editor: &Editor, hits: &[Region]) -> Option<Rect> {
        let find = |hit: &Hit| hits.iter().rfind(|region| region.hit == *hit).map(|region| region.area);
        match &editor.kind {
            Edit::Name(id) => {
                let row = find(&Hit::Entity(*id))?;
                Some(Rect::new(row.x + 21.0, row.y + 1.0, (row.width - 63.0).max(40.0), row.height - 2.0))
            }
            Edit::Tree => find(&Hit::FilterTree),
            Edit::Assets => find(&Hit::AssetSearch),
            Edit::Component | Edit::New | Edit::File | Edit::State(_) | Edit::Tag => None,
            Edit::Find => find(&Hit::Listed(marker_list::Press::Search)),
            Edit::Rename(_, name) => find(&Hit::Listed(marker_list::Press::Show(marker_list::Show::Tag(name.clone())))),
            Edit::DeclareTag => {
                let plus = find(&Hit::Listed(marker_list::Press::DeclareTag))?;
                Some(Rect::new(plus.right() - 200.0, plus.y, 200.0, plus.height))
            }
            Edit::Preset => {
                let save = find(&Hit::Environment(environment3d::Press::SavePreset))?;
                Some(Rect::new(save.right() - 200.0, save.y, 200.0, save.height))
            }
            Edit::Field(_, property) => {
                let field = find(&Hit::Property(property.clone()))?;
                let Some((axis, count)) = editor.axis.as_ref().map(|part| part.0).zip(property.kind.axes()) else {
                    return Some(field);
                };
                // Wider than the number was, for one with more digits.
                let wide = (field.width / count as f32).max(84.0).min(field.width);
                let x = field.x + axis as f32 * field.width / count as f32;
                Some(Rect::new(x.min(field.right() - wide), field.y, wide, field.height))
            }
        }
    }

    fn paint_input(ctx: &mut Paint<'_>, editor: &Editor, input: Rect) {
        // What was there doesn't shine through.
        ctx.canvas.rounded_rect(input, 4.0, ctx.theme.floating());
        ctx.canvas.rounded_rect(input, 4.0, if editor.all { ctx.theme.accent_tint() } else { ctx.theme.sunken() });
        let edge = if editor.fault.is_some() { ctx.theme.danger } else { ctx.theme.accent };
        ctx.canvas.stroke_rect(input, 4.0, 1.0, edge);
        let shift = (ctx.font.measure(&editor.text, 13.0).x - input.width + 12.0).max(0.0);
        let y = input.y + (input.height - 20.0) * 0.5;
        ctx.canvas.clipped(input, |canvas| {
            label(canvas, ctx.font, &editor.text, input.x + 5.0 - shift, y, ctx.theme.text)
        });
    }

    fn paint_popup(&self, ctx: &mut Paint<'_>, area: Rect, hits: &mut Vec<Region>) {
        const TITLED: f32 = 64.0;
        self.popup_area.set(None);
        if let Some(editor) = &self.edit
            && let Some(input) = self.edit_spot(editor, hits)
        {
            Self::paint_input(ctx, editor, input);
            if let Some(fault) = &editor.fault {
                let width = (ctx.font.measure(fault, 13.0).x + 16.0).min(area.width - 16.0);
                let x = input.x.min(area.right() - 8.0 - width).max(area.x + 8.0);
                let said = Rect::new(x, input.bottom() + 3.0, width, 25.0);
                ctx.canvas.rounded_rect(said, 5.0, ctx.theme.floating());
                ctx.canvas.stroke_rect(said, 5.0, 1.0, ctx.theme.danger);
                ctx.canvas.clipped(said, |canvas| {
                    label(canvas, ctx.font, fault, said.x + 8.0, said.y + 3.0, ctx.theme.text)
                });
            }
            return;
        }
        let options = self.popup.as_ref().map(|popup| self.options(popup)).unwrap_or_default();
        // A list opens at what was pressed.
        let button = self.popup.as_ref().and_then(Popup::opened_by);
        let button = button.and_then(|hit| hits.iter().rfind(|region| region.hit == hit)).map(|region| region.area);
        let anchor = button.unwrap_or(Rect::new(area.x + 8.0, area.y, 0.0, 36.0));
        let head = if self.edit.is_some() { TITLED + 4.0 } else { 0.0 };
        // Below it, or above it when there is more room.
        let below = area.bottom() - 12.0 - anchor.bottom() - 4.0 - head;
        let above = anchor.y - 4.0 - area.y - 12.0 - head;
        let up = below < above && 8.0 + options.len() as f32 * 25.0 > below;
        let max_rows = ((if up { above } else { below } - 8.0) / 25.0).floor().max(1.0) as usize;
        let columns = options.len().div_ceil(max_rows).clamp(1, 3);
        // A line that only says something is read to its end.
        let said = options.iter().filter(|(_, hit)| *hit == Hit::Note);
        let said = said.map(|(text, _)| ctx.font.measure(text, 13.0).x + 20.0).fold(288.0, f32::max);
        let width = ((area.width - 16.0) / columns as f32).min(said.min(560.0));
        let height = head + if options.is_empty() { 0.0 } else { 8.0 + options.len().min(max_rows) as f32 * 25.0 };
        let left = anchor.x.min(area.right() - 8.0 - width * columns as f32).max(area.x + 8.0);
        let top = if up { anchor.y - 4.0 - height } else { anchor.bottom() + 4.0 };
        self.popup_area.set(self.popup.as_ref().map(|_| Rect::new(left, top, width * columns as f32, height)));
        if let Some(editor) = &self.edit {
            let title = match &editor.kind {
                Edit::Name(_) => "Entity name",
                Edit::Tree => "Filter scene tree",
                Edit::Assets => "Search assets",
                Edit::Component => "Find component",
                Edit::New => "Find what to make",
                Edit::File => "Find file",
                Edit::State(_) => "New name of the snapshot",
                Edit::Tag => "Find or make a tag",
                Edit::Find => "Search places",
                Edit::Rename(..) => "New name in every file",
                Edit::DeclareTag => "New tag",
                Edit::Preset => "New preset",
                Edit::Field(_, property) => &*property.key,
            };
            let rect = Rect::new(left, top, width, TITLED);
            ctx.canvas.rounded_rect(rect, 6.0, ctx.theme.floating());
            ctx.canvas.stroke_rect(rect, 6.0, 1.0, ctx.theme.hairline_strong());
            label(ctx.canvas, ctx.font, title, rect.x + 10.0, rect.y + 8.0, ctx.theme.text);
            Self::paint_input(ctx, editor, Rect::new(rect.x + 9.0, rect.y + 29.0, width - 18.0, 27.0));
        }
        if options.is_empty() {
            return;
        }
        let rect = Rect::new(left, top + head, width * columns as f32, height - head);
        ctx.canvas.rounded_rect(rect, 7.0, ctx.theme.floating());
        ctx.canvas
            .stroke_rect(rect, 7.0, 1.0, ctx.theme.hairline_strong());
        for (i, (text, hit)) in options.into_iter().take(max_rows * columns).enumerate() {
            let row = Rect::new(
                rect.x + 3.0 + (i / max_rows) as f32 * width,
                rect.y + 4.0 + (i % max_rows) as f32 * 25.0,
                width - 6.0,
                24.0,
            );
            if hit == Hit::Note {
                let muted = ctx.theme.readable_muted();
                ctx.canvas.clipped(row, |canvas| label(canvas, ctx.font, &text, row.x + 7.0, row.y + 4.0, muted));
                hits.push(Region::new(row, hit, text));
                continue;
            }
            if self.hover.is_some_and(|p| row.contains(p)) {
                ctx.canvas.rounded_rect(row, 4.0, ctx.theme.hover);
            }
            let file = self.option_file(&hit);
            let theme = ctx.theme;
            ctx.canvas.clipped(row, |c| {
                let Some(file) = &file else {
                    let picture = Rect::new(row.x + 5.0, row.y + 4.0, 16.0, 16.0);
                    let indent = match &hit {
                        Hit::Tag(_, has) => {
                            if let Some((name, fallback)) = tags::sign(*has) {
                                icon(c, ctx.font, picture, name, fallback, theme.accent_text());
                            }
                            22.0
                        }
                        Hit::PlaceKind(kind) => {
                            if let Some(kind) = self.names.index.kind(kind) {
                                let marker = &kind.kind.marker;
                                let color = markers3d::color_of(marker.color);
                                markers3d::paint_disc(c, ctx.font, picture, Some(marker.icon), color, false);
                            }
                            22.0
                        }
                        Hit::NewTag(_) | Hit::ManageTags | Hit::NewKind => 22.0,
                        _ => 0.0,
                    };
                    label(c, ctx.font, &text, row.x + 7.0 + indent, row.y + 4.0, theme.text);
                    return;
                };
                let picture = Rect::new(row.x + 4.0, row.y + 2.0, 20.0, 20.0);
                let thumb = self.thumbs.of(file);
                thumbs::paint(c, theme, ctx.font, picture, &thumb, file, false, 1.0);
                // The file name first, so that it is never the part cut off.
                let (folder, name) = text.rsplit_once('/').unwrap_or(("", &text));
                let x = picture.right() + 8.0;
                label(c, ctx.font, name, x, row.y + 4.0, theme.text);
                let after = x + ctx.font.measure(name, 13.0).x + 8.0;
                label(
                    c,
                    ctx.font,
                    folder,
                    after,
                    row.y + 4.0,
                    theme.readable_muted(),
                );
            });
            let state = if let Hit::State(at, _) = &hit { Some(*at) } else { None };
            hits.push(Region::new(row, hit, text));
            if let Some(at) = state {
                self.paint_state_buttons(ctx, row, at, hits);
            }
        }
    }

    fn begin_edit(&mut self, kind: Edit, current: String) {
        self.popover = None;
        self.edit = Some(Editor {
            kind,
            text: current,
            all: true,
            axis: None,
            fault: None,
            differs: false,
        });
    }

    /// Types a field of the inspector, or the one number of it that `axis` names.
    fn edit_field(&mut self, id: usize, property: Property, value: &str, axis: Option<usize>) {
        self.popup = None;
        let part = axis.and_then(|axis| inspector::parts(value).nth(axis)).map(str::to_owned);
        let axis = axis.filter(|_| property.kind.axes().is_some());
        let differs = self.differs(id, &property) & axis.map_or(u8::MAX, |axis| 1 << axis) != 0;
        let text = part.filter(|_| axis.is_some()).unwrap_or_else(|| unquote(value));
        let is_empty = differs || inspector::is_open(&property, value);
        self.begin_edit(Edit::Field(id, property), if is_empty { String::new() } else { text });
        if let Some(editor) = &mut self.edit {
            editor.differs = differs;
            editor.axis = axis.map(|axis| (axis, value.to_owned()));
        }
    }

    /// Takes what was typed for one of several numbers and goes on to the next, or `back` to the one before. Behind the last
    /// one nothing is typed any more.
    fn next_number(&mut self, back: bool) {
        let Some(editor) = &self.edit else { return };
        let (Edit::Field(id, property), Some((axis, _))) = (&editor.kind, &editor.axis) else { return };
        let (id, property) = (*id, property.clone());
        let next = if back { axis.checked_sub(1) } else { Some(axis + 1) };
        self.edit_text(Some(Key::Enter), None);
        let next = next.filter(|next| property.kind.axes().is_some_and(|count| *next < count));
        // What is no number stays in its box.
        if self.edit.is_none()
            && let Some(value) = next.and_then(|_| self.shown_value(id, &property))
        {
            self.edit_field(id, property, &value, next);
        }
    }

    /// What a field has, or would have if nothing is written.
    fn shown_value(&self, id: usize, property: &Property) -> Option<String> {
        self.value_of(id, property, &mut Bases::default())
    }

    /// Closes the open list when something else is pressed than one of its lines or what opened it, which closes it itself.
    fn leave_popup(&mut self, hit: &Hit, at: Vec2) {
        let is_of_it = |popup: &Popup| {
            self.popup_area.get().is_some_and(|area| area.contains(at)) || popup.opened_by().as_ref() == Some(hit)
        };
        if self.popup.as_ref().is_some_and(|popup| !is_of_it(popup)) {
            (self.popup, self.edit) = (None, None);
        }
    }

    /// Something else was pressed. What was typed counts, as after Enter.
    fn leave_edit(&mut self) {
        let Some(editor) = &self.edit else { return };
        if !editor.all && matches!(editor.kind, Edit::Name(_) | Edit::Field(..) | Edit::State(_)) {
            self.edit_text(Some(Key::Enter), None);
        }
        // The reason of what wasn't taken stays in the console, and what was searched for has been found.
        let searched = |editor: &Editor| {
            use Edit::*;
            matches!(editor.kind, File | Component | New | Tag | Find | Rename(..) | DeclareTag | Preset)
        };
        let done = |editor: &Editor| editor.fault.is_some() || editor.all || searched(editor);
        if self.edit.as_ref().is_some_and(done) {
            self.edit = None;
        }
    }

    fn edit_text(&mut self, key: Option<Key>, text: Option<&str>) -> bool {
        let Some(editor) = &mut self.edit else {
            return false;
        };
        match (key, text) {
            (Some(Key::Escape), _) => {
                self.edit = None;
                self.popup = None;
                return true;
            }
            (Some(Key::Enter | Key::KeypadEnter), _) => {
                let Some(mut editor) = self.edit.take() else {
                    return false;
                };
                match editor.kind {
                    Edit::Name(id) => {
                        let result = self
                            .document
                            .as_mut()
                            .map_or(Ok(()), |doc| doc.rename(id, &editor.text));
                        self.result(result);
                    }
                    Edit::State(name) => {
                        let new = editor.text.trim().to_owned();
                        self.play.renamed = (!new.is_empty() && new != name).then_some((name, new));
                    }
                    Edit::Field(..) if editor.differs && editor.text.is_empty() => {}
                    // Who empties a number that may be open wants it open again.
                    Edit::Field(id, ref property) if editor.text.trim().is_empty() && self.may_be_open(id, property) => {
                        self.reset_field(property);
                    }
                    Edit::Field(id, ref property) => {
                        let part = editor.axis.as_ref().filter(|_| !editor.text.contains(['(', ',']));
                        let part = part.map(|(axis, _)| *axis);
                        let value = editor.value(property.kind.axes().unwrap_or(1));
                        let numbers = editor.axis.is_some() || matches!(property.kind, Kind::Number | Kind::Bounded);
                        let wrong = numbers && inspector::parts(&value).any(|part| document::measure(part).is_none());
                        editor.fault = if wrong {
                            Some(format!("{} is no number", editor.text.trim()))
                        } else {
                            self.write_part(id, property, &value, part)
                        };
                        // It stays open with what was typed, and says what is wrong with it.
                        if editor.fault.is_some() {
                            self.edit = Some(editor);
                            return true;
                        }
                    }
                    Edit::Component => {
                        self.edit = Some(editor);
                        let first = self.options(&Popup::Components).into_iter().next();
                        self.edit = None;
                        if let Some((_, Hit::Component(kind))) = first {
                            self.add_component(&kind);
                        }
                    }
                    Edit::New => {
                        // The list is what the typed text leaves of it, so the text has to be there.
                        let typed = !editor.text.is_empty();
                        self.edit = Some(editor);
                        let first = self.options(&Popup::Create).into_iter().next();
                        self.edit = None;
                        if let Some((_, Hit::Create(kind))) = first.filter(|_| typed) {
                            self.create_beside(kind.as_deref());
                        }
                    }
                    Edit::File => {
                        let filter = editor.text.to_lowercase();
                        if let Some(Popup::Options(property, files)) = self.popup.take()
                            && let Some(id) = self.owner(&property)
                            && !filter.is_empty()
                            && let Some((_, file)) = files.iter().find(|(name, _)| name.to_lowercase().contains(&filter))
                        {
                            self.write_property(id, &property, file);
                        }
                    }
                    Edit::Tag => {
                        let typed = !editor.text.trim().is_empty();
                        self.edit = Some(editor);
                        let first = self.popup.as_ref().and_then(|popup| self.options(popup).into_iter().next());
                        match first.map(|(_, hit)| hit).filter(|_| typed) {
                            Some(Hit::Tag(tag, has)) => self.press_tag(&tag, has),
                            Some(Hit::NewTag(tag)) => self.make_tag(&tag),
                            _ => (self.popup, self.edit) = (None, None),
                        }
                        // The list stays for the next one.
                        return true;
                    }
                    Edit::Rename(ref what, ref from) => {
                        let (what, from) = (what.clone(), from.clone());
                        if let Err(why) = self.look_for_name(what, &from, editor.text.trim()) {
                            editor.fault = Some(why);
                            self.edit = Some(editor);
                            return true;
                        }
                    }
                    Edit::DeclareTag => {
                        if let Err(why) = self.declare_tag(editor.text.trim()) {
                            editor.fault = Some(why);
                            self.edit = Some(editor);
                            return true;
                        }
                    }
                    Edit::Preset => {
                        if let Err(why) = self.save_preset(&editor.text) {
                            editor.fault = Some(why);
                            self.edit = Some(editor);
                            return true;
                        }
                    }
                    Edit::Tree | Edit::Assets | Edit::Find => {}
                }
                self.popup = None;
                return true;
            }
            (Some(Key::Backspace | Key::Delete), _) => {
                if editor.all {
                    editor.text.clear();
                } else {
                    editor.text.pop();
                }
            }
            (None, Some(text)) => {
                if editor.all {
                    editor.text.clear();
                }
                editor
                    .text
                    .extend(text.chars().filter(|ch| !ch.is_control()).take(2048));
            }
            _ => return false,
        }
        editor.all = false;
        editor.fault = None;
        match editor.kind {
            Edit::Tree => {
                self.tree.filter.clone_from(&editor.text);
                self.tree.offset = 0.0;
            }
            Edit::Assets => {
                self.dock.search.clone_from(&editor.text);
                self.dock.offset = 0.0;
            }
            Edit::Find => {
                self.list.search.clone_from(&editor.text);
                self.dock.offset = 0.0;
            }
            _ => {}
        }
        true
    }

    /// Writes a field. Returns why it can't be written.
    fn write_property(&mut self, id: usize, property: &Property, raw: &str) -> Option<String> {
        self.write_part(id, property, raw, None)
    }

    /// The same, when only the number `part` of it was typed. The others that are chosen keep the rest of theirs.
    fn write_part(&mut self, id: usize, property: &Property, raw: &str, part: Option<usize>) -> Option<String> {
        if &*property.key == "preset"
            && self
                .document
                .as_ref()
                .is_some_and(|doc| pipeline::is_component(doc, id, property.component))
        {
            self.set_preset(&unquote(raw));
            return None;
        }
        if property.component.is_none() && &*property.key == "name" {
            let result = self.document.as_mut()?.rename(id, &unquote(raw));
            let fault = result.as_ref().err().cloned();
            self.result(result);
            return fault;
        }
        self.write_typed(id, property, raw, part)
    }

    fn add_component(&mut self, kind: &str) {
        let Some(id) = self.selected() else { return };
        let also = self.also();
        // A model doesn't turn white by it: its own material is what one goes on from.
        let own = if kind == "Material3D" { self.material_of(id) } else { Ok(None) };
        let own = match own {
            Err(why) if also.is_empty() => return self.result(Err(why)),
            own => own.ok().flatten(),
        };
        let script = self.places_for_script(kind);
        match (&mut self.document, script) {
            (Some(document), Some(places)) => {
                let mut came: Vec<_> = places.iter().flat_map(|(_, parts)| parts).map(|(_, kind)| kind.as_str()).collect();
                came.sort_unstable();
                came.dedup();
                let said = format!("{kind} needs {}, so that came along.", came.join(", "));
                let result = document.add_script(kind, &places);
                if result.is_ok() {
                    self.push_console(said, false);
                }
                self.result(result);
            }
            (Some(document), _) if kind == "Terrain3D" => {
                let lies = self.view3d.get_mut().as_ref().and_then(|view| view.lies(id));
                let result = document.add_ground(id, lies);
                self.result(result);
            }
            _ if !also.is_empty() => self.add_everywhere(kind),
            _ => self.write_component(id, kind, own),
        }
        // It comes after all the others, which is often below what there is room for.
        if let Some(doc) = &self.document
            && let Some(node) = doc.entities.get(id)
            && let Some(added) = node.components.iter().rposition(|component| component.kind == kind)
        {
            self.inspector.show_component(doc, id, &also, added, self.project.as_deref());
        }
    }

    fn write_component(&mut self, id: usize, kind: &str, own: Option<Vec<(String, String)>>) {
        let Some(doc) = &mut self.document else {
            return;
        };
        if let Some(fields) = own {
            let fields: Vec<_> = fields.iter().map(|(name, value)| (&**name, &**value)).collect();
            let result = doc.add_component_with_fields(id, kind, &fields);
            self.result(result);
            return;
        }
        if kind == grass3d::KIND {
            return self.add_plants(id, None);
        }
        // The inspector shows what a script declares, so the document holds only what somebody changes.
        let fields = self.first_fields(kind);
        let fields: Vec<_> = fields.iter().map(|(name, value)| (&**name, &**value)).collect();
        let Some(doc) = &mut self.document else { return };
        let result = doc.add_component_with_fields(id, kind, &fields);
        self.result(result);
    }

    /// What a new component can't do without. Plants on a terrain grow all over it. Beside one they keep to its base too, and so off
    /// painted paths and the bed of a brook. Without a terrain nothing would grow by that.
    /// A map has no usual file, and a scene with a map of none is refused, so it starts with the
    /// first one of the project. Without any the console says what is missing.
    fn first_fields(&mut self, kind: &str) -> Vec<(String, String)> {
        if kind == grass3d::GRASS {
            let own = self.field_on_land();
            if !own.is_empty() {
                return own;
            }
            let all = self.document.iter().flat_map(|document| &document.entities);
            let is_on_terrain = all.into_iter().any(|node| node.component("Terrain3D").is_some());
            return is_on_terrain.then(|| ("grows_on".to_owned(), "base".to_owned())).into_iter().collect();
        }
        if kind != "Tilemap2D" {
            return vec![];
        }
        let is_map = |path: &&PathBuf| {
            let name = path.to_string_lossy().to_ascii_lowercase();
            name.ends_with(".tmx") || name.ends_with(".tiles.hor")
        };
        let inside = |path: &PathBuf| Some(path.strip_prefix(self.root.as_ref()?).ok()?.to_string_lossy().replace('\\', "/"));
        let Some(map) = self.dock.files.iter().filter(is_map).find_map(inside) else {
            self.push_console("This project has no map yet. Add a .tmx or a .tiles.hor file and choose it in the Inspector.".to_owned(), false);
            return vec![];
        };
        vec![("asset".to_owned(), document::quoted(&map))]
    }

    /// What the plus button and the menu of an entity add. It goes under the chosen entity, but not under a sun, which is chosen in a new scene and
    /// would turn all of it. A layer goes to the chosen ground itself, as it paints no other.
    fn create_beside(&mut self, kind: Option<&str>) {
        if kind.is_some_and(|kind| self.create_blocks(kind)) {
            return;
        }
        let chosen = self.selected().and_then(|id| Some((id, self.document.as_ref()?.entities.get(id)?)));
        let has = |kind: &str| chosen.is_some_and(|(_, node)| node.component(kind).is_some());
        let sun = chosen.is_some_and(|(_, node)| node.parent.is_none()) && has("DirectionalLight3D");
        let is_prefab = self.document.as_ref().is_some_and(|document| document.format.prefab());
        match kind {
            Some(layer @ "TerrainLayer3D") if has("Terrain3D") => self.add_component(layer),
            Some(plants @ grass3d::KIND) if has(grass3d::GRASS) => self.add_component(plants),
            _ => self.create(self.selected().filter(|_| !sun || is_prefab), kind, Vec2::ZERO, None),
        }
    }

    fn create(
        &mut self,
        parent: Option<usize>,
        kind: Option<&str>,
        position: Vec2,
        reference: Option<(&str, &str)>,
    ) {
        if self.is_3d() {
            self.create_3d(parent, kind, reference, None);
            return;
        }
        let fields = kind.filter(|_| reference.is_none()).map(|kind| lines_of(&self.first_fields(kind))).unwrap_or_default();
        let Some(doc) = &mut self.document else {
            return;
        };
        let result = doc.create(
            parent,
            kind.unwrap_or(if reference.is_some() {
                "Instance"
            } else {
                "Entity"
            }),
            kind.map(|kind| (kind, &*fields)),
            position,
            reference,
        );
        self.result(result);
    }

    fn activate(&mut self, hit: Hit, point: Vec2, bounds: Rect, ctx: &mut EventCtx, time: f64) {
        let double = self
            .click
            .as_ref()
            .is_some_and(|(last, then)| *last == hit && (0.0..0.36).contains(&(time - then)));
        self.click = Some((hit.clone(), time));
        self.close_popover_for(&hit);
        match hit {
            Hit::Toolbar(action) => match action {
                // Shown disabled until a game runs.
                "engine:pause" | "engine:step" | "engine:back" | "eject" if !self.running => {}
                "save" => {
                    self.save_aside();
                }
                "engine:save_state" => self.save_state(ctx),
                "zoom" => self.viewport.reset(self.layout(bounds).view),
                "grid" => self.viewport.grid = !self.viewport.grid,
                "colliders" => self.viewport.colliders = !self.viewport.colliders,
                "hitboxes" => self.viewport.hitboxes = !self.viewport.hitboxes,
                "cameras" => self.viewport.cameras = !self.viewport.cameras,
                "gizmos" => self.viewport.gizmos = !self.viewport.gizmos,
                "drawings" => self.viewport.drawings = !self.viewport.drawings,
                "snap" => {
                    self.viewport.snap = match self.viewport.snap {
                        Some(1.0) => Some(8.0),
                        Some(8.0) => Some(16.0),
                        Some(16.0) => Some(32.0),
                        Some(_) => None,
                        None => Some(1.0),
                    }
                }
                "refused" => {
                    let place = self.refused.as_ref().map(|(_, why)| (why.path.clone(), Some((why.line, why.column))));
                    self.files_to_open.extend(place);
                }
                "eject" => {
                    self.eject = !self.eject;
                    ctx.emit(Action::Custom(
                        if self.eject {
                            "engine:eject"
                        } else {
                            "engine:return"
                        }
                        .into(),
                    ));
                }
                "keep" => {
                    let before = self.play_keep;
                    self.play_keep = true;
                    if !self.save_aside() {
                        self.play_keep = before;
                    }
                }
                _ => ctx.emit(Action::Custom(action.to_owned())),
            },
            Hit::Tool(tool) => self.viewport.tool = tool,
            Hit::View3D(chip) => self.press_3d(chip),
            Hit::Arrange(entry) => self.arrange(entry),
            Hit::Tag(tag, has) => self.press_tag(&tag, has),
            Hit::NewTag(tag) => self.make_tag(&tag),
            Hit::TakeTag(tag) => self.press_tag(&tag, tags::Has::All),
            Hit::ManageTags => {
                (self.popup, self.edit) = (None, None);
                (self.dock.tab, self.dock.offset) = (Tab::Markers, 0.0);
            }
            Hit::Mark(index) => self.found_3d(ctx, Some(index), self.shift || self.primary),
            Hit::PlaceMarks => self.place_marks(),
            Hit::PlaceKind(kind) => self.place_kind(&kind),
            Hit::NewKind => self.new_kind(),
            Hit::Listed(press) => self.press_listed(press, double),
            Hit::KindDialog(press) => self.press_kind(press),
            Hit::Split(which) => self.drag = Some(Drag::Split(which)),
            Hit::SceneMenu => {
                self.popup = match self.popup {
                    Some(Popup::Scenes) => None,
                    _ => Some(Popup::Scenes),
                };
            }
            Hit::StatesMenu => {
                self.popup = match self.popup {
                    Some(Popup::States) => None,
                    _ => Some(Popup::States),
                };
            }
            Hit::State(at, what) => self.press_state(at, what, ctx),
            Hit::SamplesMenu => {
                self.popup = if matches!(self.popup, Some(Popup::Samples)) {
                    None
                } else {
                    Some(Popup::Samples)
                };
            }
            Hit::PipelineMenu => {
                self.popup = match self.popup {
                    Some(Popup::Pipeline) => None,
                    _ => Some(Popup::Pipeline),
                };
            }
            Hit::Preset(word) => {
                self.set_preset(word);
                self.popup = None;
            }
            Hit::OpenSample(slug) => {
                self.popup = None;
                ctx.emit(Action::Custom(format!("engine:open_sample:{slug}")));
            }
            Hit::Scene(i) => {
                if let Some(path) = self.scenes.get(i).cloned() {
                    if let Some(parent) = self.prefab_target.take() {
                        self.spawn_asset(path, parent, Vec2::ZERO);
                    } else {
                        self.load(path);
                    }
                }
                self.popup = None;
            }
            Hit::OpenAsText(path) => self.files_to_open.push((path, None)),
            Hit::NewFile { prefab, solid } => {
                self.create_document(prefab, solid);
                self.popup = None;
            }
            Hit::AddEntity if matches!(self.popup, Some(Popup::Create)) => (self.popup, self.edit) = (None, None),
            Hit::AddEntity => {
                self.popup = Some(Popup::Create);
                self.begin_edit(Edit::New, String::new());
            }
            Hit::Note => {}
            Hit::Create(kind) => {
                self.create_beside(kind.as_deref());
                self.popup = None;
                self.edit = None;
            }
            Hit::Entity(id) if self.shift || self.primary => {
                if self.shift {
                    self.choose_up_to(id);
                } else {
                    self.choose_also(id);
                }
            }
            Hit::Entity(id) => {
                self.select(Some(id));
                if double {
                    if let Some((path, location)) = self.entity_behaviour(id).cloned() {
                        self.files_to_open.push((path, Some(location)));
                    } else {
                        self.rename();
                    }
                } else {
                    self.drag = Some(Drag::Tree { id, start: point });
                }
            }
            Hit::Fold(id) => {
                if !self.tree.collapsed.remove(&id) {
                    self.tree.collapsed.insert(id);
                }
            }
            Hit::Visibility(id) | Hit::Lock(id) => {
                if let Some(doc) = &mut self.document {
                    let (field, value) = if hit == Hit::Visibility(id) {
                        ("enabled", !doc.entities[id].visible(&doc.source))
                    } else {
                        ("locked", !doc.entities[id].locked(&doc.source))
                    };
                    let result = doc.write_field(id, None, field, value.to_string());
                    self.result(result);
                }
            }
            Hit::FilterTree => self.begin_edit(Edit::Tree, self.tree.filter.clone()),
            Hit::Remote(remote) => self.tree.remote = remote,
            Hit::OpenPrefab => self.prefab_command("open"),
            Hit::ApplyPrefab => self.prefab_command("apply"),
            Hit::RevertPrefab => self.prefab_command("revert"),
            Hit::EditRig(model) => {
                if let Some(root) = self.project.clone().or_else(|| self.root.clone()) {
                    self.open_rig(&root.join(horizon::assets3d::AssetPath::new(&model).file()));
                }
            }
            Hit::AddComponent if matches!(self.popup, Some(Popup::Components)) => (self.popup, self.edit) = (None, None),
            Hit::AddComponent => {
                self.popup = Some(Popup::Components);
                self.begin_edit(Edit::Component, String::new());
            }
            Hit::Component(kind) => {
                self.add_component(&kind);
                self.popup = None;
                self.edit = None;
            }
            Hit::FoldComponent(i) if i >= environment3d::FOLDS => self.environment.fold(i - environment3d::FOLDS),
            Hit::FoldComponent(i) => {
                let source = self
                    .selected()
                    .and_then(|id| self.document.as_ref()?.entities[id].components.get(i))
                    .and_then(|component| self.behaviours.get(component.kind.rsplit('.').next()?))
                    .cloned();
                if double && let Some((path, location)) = source {
                    self.files_to_open.push((path, Some(location)));
                } else if !self.inspector.collapsed.remove(&i) {
                    self.inspector.collapsed.insert(i);
                }
            }
            Hit::RemoveComponent(i) => self.remove_everywhere(i),
            Hit::Property(property) => self.edit_property(property, point, bounds, double),
            Hit::Environment(press) => {
                if let Some(text) = self.press_environment(press, point.x) {
                    ctx.copy_text(text);
                }
            }
            Hit::Choice(property, value) => {
                if let Some(id) = self.owner(&property) {
                    self.write_property(id, &property, &value);
                }
                (self.popup, self.edit) = (None, None);
            }
            Hit::DockTab(tab) => {
                self.dock.tab = tab;
                self.dock.offset = 0.0;
            }
            Hit::AssetCategory(category) => {
                self.dock.category = category;
                self.dock.offset = 0.0;
            }
            Hit::AssetSearch => self.begin_edit(Edit::Assets, self.dock.search.clone()),
            Hit::AssetList => {
                self.dock.list = !self.dock.list;
                self.dock.offset = 0.0;
            }
            Hit::AssetFold(model) => self.dock.fold(model),
            Hit::Asset(index) => {
                self.dock.selected = Some(index);
                if double {
                    if let Some(path) = self.dock.files.get(index).cloned() {
                        match Category::path(&path) {
                            Some(Category::Scenes | Category::Prefabs) => self.load(path),
                            Some(Category::Scripts | Category::Environments) => self.files_to_open.push((path, None)),
                            Some(Category::Sprites) => self.dock.tab = Tab::Animation,
                            _ if self.dock.is_animation(&path) => self.try_clips(path),
                            _ if incoming::is_model(&path) => self.open_rig(&path),
                            _ => {}
                        }
                    }
                } else {
                    self.drag = Some(Drag::Asset {
                        index,
                        start: point,
                    });
                }
            }
            Hit::Severity(severity) => {
                self.dock.severity = severity;
                self.dock.offset = 0.0;
            }
            Hit::ConsoleLocation(index) => {
                if let Some((mut path, row, col)) = self
                    .dock
                    .console
                    .get(index)
                    .and_then(|line| assets_dock::location(&line.text))
                {
                    if path.is_relative()
                        && let Some(root) = &self.root
                    {
                        path = root.join(path);
                    }
                    self.files_to_open.push((path, Some((row, col))));
                }
            }
            Hit::ProfilerHint | Hit::PopoverBody => {}
            Hit::Group(key) => {
                if !self.tree.expanded.remove(&key) {
                    self.tree.expanded.insert(key);
                }
            }
            Hit::Popover(part) => {
                if let Some(doc) = &self.document {
                    self.drag = Some(Drag::Popover {
                        part,
                        before: doc.source.clone(),
                    });
                    if self
                        .popover
                        .as_mut()
                        .is_some_and(|popover| popover.drag(part, point))
                    {
                        self.write_popover(false);
                    }
                }
            }
            Hit::PopoverClose | Hit::PopoverPreset(_) | Hit::PopoverText => {
                self.popover_hit(&hit, ctx);
            }
            Hit::ClipStep(control, by) => {
                self.dock
                    .anim
                    .step(control, if self.shift { by * 8 } else { by });
            }
            Hit::ClipPlay => self.dock.anim.toggle_play(),
            Hit::ClipLoop => self.dock.anim.toggle_loop(),
            Hit::ClipCopy => {
                if let Some(snippet) = self.dock.anim.snippet() {
                    ctx.copy_text(snippet);
                    self.push_console("Copied the sprite sheet with this clip.".into(), false);
                }
            }
            Hit::ClipSave => {
                self.save_clip();
            }
            Hit::ClipApply => self.apply_clip(),
            Hit::Timeline => {
                let area = self
                    .hits
                    .borrow()
                    .iter()
                    .rfind(|region| region.hit == Hit::Timeline)
                    .map(|region| region.area);
                if let Some(area) = area {
                    self.drag = Some(Drag::Timeline { area });
                    self.scrub_timeline(point.x, area);
                    self.ask_rewind(ctx);
                }
            }
        }
        if self.drag.is_some() {
            ctx.capture();
        }
        ctx.redraw();
    }

    fn edit_property(&mut self, property: Property, point: Vec2, bounds: Rect, double: bool) {
        let Some(id) = self.owner(&property) else { return };
        self.environment_changes(&property);
        if property.kind == Kind::Tags {
            let is_open = matches!(self.popup, Some(Popup::Tags(..)));
            if is_open { (self.popup, self.edit) = (None, None) } else { self.open_tags() }
            return;
        }
        // A click picks a colour or shapes a curve; a second one types it.
        if matches!(property.kind, Kind::Color | Kind::Curve) && !double {
            self.open_popover(property, bounds);
            return;
        }
        let arc = self.predicted_arc();
        let Some(value) = self.shown_value(id, &property) else { return };
        // There is nothing to drag yet.
        let double = double || inspector::is_open(&property, &value);
        let Some(doc) = &self.document else { return };
        // The slider of a bounded field follows the pointer itself.
        if property.kind == Kind::Bounded && property.range.is_some() && !double {
            let area = self
                .hits
                .borrow()
                .iter()
                .rfind(|region| matches!(&region.hit, Hit::Property(p) if *p == property))
                .map(|region| region.area);
            if let Some(bar) = area.map(inspector::slider)
                && (bar.x - 6.0..=bar.right() + 6.0).contains(&point.x)
            {
                self.drag = Some(Drag::Range {
                    id,
                    property,
                    bar,
                    before: doc.source.clone(),
                });
                self.play.arc_before = arc;
                self.slide(point.x);
                return;
            }
        }
        let options = match property.kind {
            Kind::Choice if let Some(words) = &property.words => {
                words.iter().map(|word| (word.clone(), word.clone())).collect()
            }
            Kind::Toggle => {
                let on = value == "true" && self.differs(id, &property) == 0;
                self.write_property(id, &property, if on { "false" } else { "true" });
                return;
            }
            Kind::Choice if let Some(words) = self.words_of(id, &property) => words
                .iter()
                .map(|word| ((*word).to_owned(), (*word).to_owned()))
                .collect(),
            Kind::Choice if &*property.key == "origin" => {
                document::ORIGINS.iter().map(|(name, _)| ((*name).to_owned(), (*name).to_owned())).collect()
            }
            Kind::Choice if matches!(property.key.rsplit('.').next(), Some("layer" | "sorting_layer")) => {
                let manifest = self.project.as_ref().map(|root| std::fs::read_to_string(root.join("project.hor")));
                let layers = horizon::assets2d::project_layers(&manifest.and_then(Result::ok).unwrap_or_default());
                layers.into_iter().map(|name| (name.clone(), name)).collect()
            }
            Kind::Choice if pipeline::choices(&property.key).is_some() => {
                pipeline::choices(&property.key).unwrap_or_default()
            }
            Kind::Choice => self
                .document
                .as_ref()
                .into_iter()
                .flat_map(|doc| {
                    doc.entities.iter().filter_map(|entity| {
                        document::field_value(&entity.fields, &doc.source, &[&*property.key])
                    })
                })
                .map(|raw| (unquote(raw), raw.to_owned()))
                .collect(),
            Kind::Reference if double => {
                let path = PathBuf::from(unquote(&value));
                if !path.as_os_str().is_empty() {
                    let full = if path.is_absolute() {
                        path
                    } else {
                        self.project
                            .as_ref()
                            .map_or(path.clone(), |root| root.join(&path))
                    };
                    self.files_to_open.push((full, None));
                }
                (self.popup, self.edit) = (None, None);
                return;
            }
            Kind::Text if property.component.is_some() && &*property.key == inspector::PAINTED => {
                // One click too many would otherwise put its text into a box to write in.
                if value.trim_matches('"').is_empty() {
                    return;
                }
                let options = vec![("Clear what was painted".to_owned(), quoted(""))];
                self.popup = Some(Popup::Options(property, options));
                return;
            }
            Kind::Text if !self.names_for(id, &property).is_empty() => {
                let is_entity = matches!(&*property.key, "follow" | "to");
                let shown = |name: &String| {
                    let same = |doc: &Document| doc.entities.iter().filter(|node| node.name == *name).count();
                    match self.document.as_ref().filter(|_| is_entity).map_or(1, same) {
                        0 | 1 => name.clone(),
                        // The game takes the first it finds, which may be another one than is meant.
                        same => format!("{name} ({same} have this name)"),
                    }
                };
                let names = self.names_for(id, &property);
                // The game takes a name that isn't there without a word, so it is said here.
                let now = Some(unquote(&value)).filter(|now| !now.is_empty() && !names.contains(now));
                let place = if is_entity { "in this scene" } else { "in the file" };
                let missing = now.map(|now| (format!("{now} (not {place})"), quoted(&now)));
                let none = if self.is_field_of(id, &property, "Animator2D") { "What the sprite shows" } else { "None" };
                let names = names.into_iter().map(|name| (shown(&name), quoted(&name)));
                std::iter::once((none.to_owned(), quoted(""))).chain(missing).chain(names).collect()
            }
            Kind::Reference => {
                let wanted = self.files_for(id, &property, &value).map(|(wanted, _)| wanted);
                let is_wanted = |path: &&PathBuf| Category::path(path) == wanted && !self.dock.is_animation(path);
                let files = self.dock.files.iter().filter(|path| wanted.is_none() || is_wanted(path));
                // Only a surface map can be left empty again from the menu.
                let none = inspector::is_map(&property.key).then(String::new);
                let files = none.into_iter().chain(files.map(|path| self.reference(path)));
                let shown = |path: String| (if path.is_empty() { "None".into() } else { path.clone() }, quoted(&path));
                files.map(shown).collect()
            }
            Kind::Number | Kind::Pair | Kind::Triple | Kind::Rect | Kind::Bounded if !double => {
                let axis = self.axis_at(&property, point, bounds).unwrap_or(0);
                self.drag = Some(Drag::Scrub {
                    id,
                    axis,
                    point,
                    raw: value,
                    others: self.others_have(id, &property),
                    property,
                    before: doc.source.clone(),
                });
                self.play.arc_before = arc;
                return;
            }
            _ => Vec::new(),
        };
        if !options.is_empty() && !double {
            let files = property.kind == Kind::Reference;
            self.popup = Some(Popup::Options(property, options));
            if files {
                self.begin_edit(Edit::File, String::new());
            }
        } else {
            let axis = self.axis_at(&property, point, bounds);
            self.edit_field(id, property, &value, axis);
        }
    }

    /// Which number of a field is at `point`. `None` for one with a single value.
    fn axis_at(&self, property: &Property, point: Vec2, bounds: Rect) -> Option<usize> {
        let count = property.kind.axes()?;
        let area = self.property_area(property, bounds);
        Some((((point.x - area.x) / area.width * count as f32).floor() as usize).min(count - 1))
    }

    /// The files a field takes, and what one of them is called. `None` for one that may name any.
    fn files_for(&self, id: usize, property: &Property, value: &str) -> Option<(Category, &'static str)> {
        if inspector::is_picture(&property.key, value) {
            return Some((Category::Sprites, "a picture"));
        }
        if self.is_field_of(id, property, "Mesh3D")
            || &*property.key == "asset" && self.is_field_of(id, property, grass3d::KIND)
        {
            return Some((Category::Models, "a model"));
        }
        if &*property.key == "preset" && self.is_field_of(id, property, environment3d::VOLUME) {
            return Some((Category::Environments, "a preset of the environment"));
        }
        match property.key.rsplit('.').next()? {
            "clip" | "audio" => Some((Category::Audio, "a sound")),
            "prefab" => Some((Category::Prefabs, "a prefab")),
            _ => None,
        }
    }

    /// The words a field of a 3D component takes.
    fn is_field_of(&self, id: usize, property: &Property, kind: &str) -> bool {
        let component = |doc: &Document| Some(doc.entities.get(id)?.components.get(property.component?)?.kind == kind);
        self.document.as_ref().and_then(component) == Some(true)
    }

    /// Whether a running game shows what its scripts draw.
    pub(crate) fn shows_drawings(&self) -> bool {
        self.viewport.drawings
    }

    /// The names a text field can have: clips and bones of a model, clips of a sprite sheet, or other entities. Empty
    /// for any other field.
    fn names_for(&self, id: usize, property: &Property) -> Vec<String> {
        match &*property.key {
            "clip" if self.is_field_of(id, property, "Animator2D") => self.clips_of_sheet(id),
            "follow" if self.is_field_of(id, property, "Camera2D") => self.other_entities(id),
            "to" if self.is_field_of(id, property, "Joint3D") => self.other_entities(id),
            _ => self.names_of_model(id, property),
        }
    }

    /// The clips of the sheet that the sprite beside an animator shows.
    fn clips_of_sheet(&self, id: usize) -> Vec<String> {
        let sheet = || {
            let doc = self.document.as_ref()?;
            let sprite = doc.entities[id].component("Sprite2D")?;
            let file = unquote(document::field_value(&sprite.fields, &doc.source, &["asset"])?);
            horizon::atlas::SpriteSheetDefinition::open(self.project.as_ref()?.join(file)).ok()
        };
        let Some(sheet) = sheet() else { return vec![] };
        let mut names: Vec<String> = sheet.animations.keys().cloned().collect();
        // Every picture of a sheet is a clip too. Those that move come first.
        names.sort_by_key(|name| !sheet.get(name).is_some_and(|sprite| sprite.is_animated()));
        names
    }

    /// The names of all entities but this one, each once, as the tree has them.
    fn other_entities(&self, id: usize) -> Vec<String> {
        let mut seen = HashSet::new();
        let entities = self.document.iter().flat_map(|doc| doc.entities.iter().enumerate());
        let others = entities.filter(|(at, node)| *at != id && !node.name.is_empty() && seen.insert(node.name.clone()));
        others.map(|(_, node)| node.name.clone()).collect()
    }

    /// The clips or bones a field can name, from the model it is about. Empty for any other field, and until the model
    /// is ready.
    fn names_of_model(&self, id: usize, property: &Property) -> Vec<String> {
        let names = || {
            let doc = self.document.as_ref()?;
            let (clips, owner) = match &*property.key {
                "clip" | "blend" if self.is_field_of(id, property, "Animator3D") => (true, id),
                "left" | "right" if self.is_field_of(id, property, "FootPlacement3D") => (false, id),
                // What hangs on a bone is a child of the one that has the bones.
                "bone" if self.is_field_of(id, property, "BoneAttachment3D") => (false, doc.entities[id].parent?),
                _ => return None,
            };
            let mesh = doc.entities[owner].component("Mesh3D")?;
            let rig = self.rig_of(&unquote(document::field_value(&mesh.fields, &doc.source, &["asset"])?))?;
            let mut names: Vec<String> = match clips {
                true => rig.clips.iter().map(|clip| clip.name.clone()).collect(),
                false => rig.joints.iter().map(|joint| joint.name.clone()).collect(),
            };
            let mut seen = HashSet::new();
            names.retain(|name| !name.is_empty() && seen.insert(name.clone()));
            Some(names)
        };
        names().unwrap_or_default()
    }

    fn words_of(&self, id: usize, property: &Property) -> Option<&'static [&'static str]> {
        let doc = self.document.as_ref()?;
        let component = doc.entities[id].components.get(property.component?)?;
        schema3d::choices(&component.kind, &property.key)
            .or_else(|| inspector::choices(&component.kind, &property.key))
    }

    /// The components that an entity of the open document can have.
    fn component_kinds(&self) -> Vec<String> {
        if self.is_3d() {
            schema3d::components().to_vec()
        } else {
            COMPONENTS.iter().map(|kind| (*kind).to_owned()).collect()
        }
    }

    fn rename(&mut self) {
        let Some(id) = self.selected() else { return };
        let name = self.document.as_ref().unwrap().entities[id].name.clone();
        self.begin_edit(Edit::Name(id), name);
    }

    fn prefab_command(&mut self, action: &str) {
        let Some(id) = self.selected() else { return };
        if matches!(action, "revert" | "apply") {
            let result = if action == "revert" { self.revert_chosen() } else { self.apply_changes(id, None) };
            return self.result(result);
        }
        let result = (|| -> Result<(), String> {
            let doc = self.document.as_ref().ok_or("No scene")?;
            let base = doc.entities[id].base.as_ref().ok_or("No prefab instance")?;
            let root = self.project.as_deref().ok_or("No workspace")?;
            let path = prefabs::locate(root, base)?;
            if action == "open" {
                self.load(path);
                return Ok(());
            }
            self.change_prefab(&path, |doc, prefab| {
                if !prefab.format.prefab() || prefab.entities.is_empty() {
                    return Err("The prefab has no editable root".into());
                }
                match action {
                    "unpack" => doc.unpack_from(id, prefab),
                    _ => Ok(()),
                }
            })
        })();
        self.result(result);
    }

    fn context_action(&mut self, id: &str) -> bool {
        self.remember_choice();
        let property = self.context_property.borrow_mut().take();
        if let Some(property) = property {
            if id == "edit-curve" {
                let anchor = self.view_area.get();
                self.open_popover(property, anchor);
                return true;
            }
            if id == "script"
                && let Some((_, path)) = self.scripts.iter().find(|(script, _)| {
                    let kind = &script.name;
                    let Some(index) = self.selected else {
                        return false;
                    };
                    let Some(doc) = &self.document else {
                        return false;
                    };
                    property
                        .component
                        .is_some_and(|i| doc.entities[index].components[i].kind == *kind)
                })
            {
                self.files_to_open.push((path.clone(), None));
                return true;
            }
            if id == "property-reset" {
                self.reset_field(&property);
                return true;
            }
            if let Some(index) = self.owner(&property)
                && matches!(id, "property-revert" | "property-apply")
            {
                let result = match id {
                    "property-apply" => self.apply_changes(index, Some(&property)),
                    _ => self.revert_property(index, &property),
                };
                self.result(result);
                return true;
            }
        }
        if let Some(id) = self.context.take() {
            // The menu of one of several is that of them all.
            if !self.also().contains(&id) {
                self.select(Some(id).filter(|i| *i != usize::MAX));
                self.remember_choice();
            }
        }
        match id {
            "empty" => self.create_beside(None),
            "instantiate" => {
                self.prefab_target = Some(self.selected());
                self.popup = Some(Popup::Prefabs);
            }
            "save-prefab" => {
                if let Some(id) = self.selected() {
                    let result = self.save_as_prefab(id);
                    self.result(result);
                }
            }
            "rename" => self.rename(),
            "open" | "apply" | "revert" | "unpack" => self.prefab_command(id),
            "set-down" => self.set_down_3d(),
            "play-from" => self.play_from = self.selected().and_then(|id| self.path_of(id)),
            "place-marker" => self.place_marks(),
            "group" => self.arrange(viewport3d::Arrange::Group),
            "ungroup" => self.arrange(viewport3d::Arrange::Ungroup),
            "to-view" => self.arrange(viewport3d::Arrange::ToView),
            "from-view" => self.arrange(viewport3d::Arrange::FromView),
            "duplicate" => self.duplicate_chosen(),
            "delete" => self.delete_chosen(),
            kind if self.component_kinds().iter().any(|known| known == kind) => {
                self.create_beside(Some(kind));
            }
            _ => return false,
        }
        true
    }

    /// The names that lead to an entity from the top, as the player takes them.
    fn path_of(&self, id: usize) -> Option<String> {
        let document = self.document.as_ref()?;
        let up = std::iter::successors(Some(id), |id| document.entities[*id].parent);
        let mut names: Vec<_> = up.map(|id| &*document.entities[id].name).collect();
        names.reverse();
        Some(names.join("."))
    }

    /// The marker that is chosen, for a game that begins there.
    pub(crate) fn place_to_play(&self) -> Option<String> {
        let id = self.selected()?;
        self.open_scene()?;
        let marks = self.marks.borrow();
        let is_place = marks.all().any(|(mark, _)| mark.index == id && mark.kind.is_some());
        self.path_of(id).filter(|_| is_place)
    }

    /// Gives the prefab of a copy the value the copy has in a field.
    fn save_as_prefab(&mut self, id: usize) -> Result<(), String> {
        use std::io::Write;
        let doc = self.document.as_ref().ok_or("No scene")?;
        let root = self.root.as_ref().ok_or("No workspace")?;
        let name: String = doc.entities[id]
            .name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let path = Document::folder(root, true).join(format!("{}.prefab.hor", name.trim()));
        let source = doc.prefab_source(id);
        Document::parse(path.clone(), source.clone())?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists => {
                    format!("There is a prefab {} already. Give the entity another name first", name.trim())
                }
                _ => error.to_string(),
            })?;
        if let Err(error) = file.write_all(source.as_bytes()) {
            let _ = std::fs::remove_file(path);
            return Err(error.to_string());
        }
        let shown = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        self.push_console(format!("Saved as {shown}"), false);
        self.refresh_files();
        Ok(())
    }
}

impl EngineWorkspaceView {
    fn move_drag(&mut self, at: Vec2, bounds: Rect, modifiers: horizon_input::Modifiers) {
        let layout = self.layout(bounds);
        match &self.drag {
            Some(Drag::Range { .. }) => return self.slide(at.x),
            Some(Drag::Environment { .. }) => return self.slide_environment(at.x),
            Some(Drag::Popover { part, .. }) => {
                let part = *part;
                if self
                    .popover
                    .as_mut()
                    .is_some_and(|popover| popover.drag(part, at))
                {
                    self.write_popover(false);
                }
                return;
            }
            Some(Drag::Timeline { area }) => {
                let area = *area;
                return self.scrub_timeline(at.x, area);
            }
            Some(Drag::Asset { index, start }) => {
                let (index, start) = (*index, *start);
                if self.is_3d() {
                    let path = self.dock.files.get(index).filter(|_| start.distance(at) > 6.0).cloned();
                    self.carry_3d(path.as_deref(), at, layout.view, modifiers);
                }
                // The picture of the asset is made once, when it is clear that it is dragged.
                if self.ghost.is_none()
                    && start.distance(at) > 6.0
                    && let (Some(root), Some(path)) =
                        (self.project.as_deref(), self.dock.files.get(index))
                    && matches!(
                        Category::path(path),
                        Some(Category::Sprites | Category::Prefabs)
                    )
                {
                    self.ghost = self.viewport.ghost(root, path);
                }
                return;
            }
            _ => {}
        }
        let Some(drag) = &self.drag else { return };
        match drag {
            Drag::Split(which) => {
                self.widths[*which] = match *which {
                    0 => (at.x - bounds.x).clamp(180.0, 440.0),
                    1 => (bounds.right() - at.x).clamp(240.0, 500.0),
                    _ => (bounds.bottom() - at.y).clamp(140.0, 420.0),
                };
            }
            Drag::Pan { point, pan } => self.viewport.pan = *pan + at - *point,
            Drag::Gizmo {
                id,
                handle,
                point,
                initial,
                along,
                ..
            } => {
                let Some(doc) = self.document.as_mut() else {
                    return;
                };
                let parent = doc.entities[*id]
                    .parent
                    .map_or(glam::Affine2::IDENTITY, |p| doc.world(p));
                if parent.matrix2.determinant().abs() < 0.00001 {
                    return;
                }
                let pull = Pull {
                    handle: *handle,
                    initial,
                    parent,
                    from: *point,
                    to: at,
                    center: self.viewport.to_screen(layout.view, parent.transform_point2(initial.position)),
                    zoom: self.viewport.zoom,
                    steps: modifiers.shift,
                };
                let t = pull.pose(|wanted| {
                    self.viewport.adjusted(doc, *id, along.ids(), wanted, modifiers.primary(), self.viewport.zoom)
                });
                let own = std::iter::once((*id, Write::Transform(t)));
                let others = along.places(*handle, parent * t.affine(), &t);
                let _ = doc.write_all(own.chain(others).collect(), false);
            }
            Drag::Scrub {
                id,
                property,
                axis,
                point,
                raw,
                others,
                ..
            } => {
                let delta = at.x - point.x;
                if delta.abs() < 1.0 {
                    return;
                }
                let solid = self.is_3d();
                let Some(by) = together::pull(property, raw, delta, modifiers.shift, solid) else { return };
                // The same difference for each, so that they keep their steps.
                let own = (*id, property, raw);
                let all = std::iter::once(own).chain(others.iter().map(|(id, property, raw)| (*id, property, raw)));
                let next = |(id, property, raw): (usize, &Property, &String)| {
                    Some((id, property.clone(), together::raised(property, raw, *axis, by, solid)?))
                };
                let all = all.filter_map(next).collect();
                let _ = self.write_each(all, false);
            }
            _ => {}
        }
    }

    fn end_drag(&mut self, at: Vec2, bounds: Rect, event: &Event, cancel: bool) {
        self.viewport.guides = [None, None];
        self.ghost = None;
        self.carry_3d(None, at, bounds, event.modifiers);
        self.play.arc_before = None;
        let drag = self.drag.take();
        // A number that was pressed and not pulled is typed.
        let pressed = match &drag {
            Some(Drag::Scrub { id, property, axis, raw, before, .. })
                if !cancel && self.document.as_ref().is_some_and(|doc| doc.source == *before) =>
            {
                Some((*id, property.clone(), raw.clone(), *axis))
            }
            _ => None,
        };
        if let Some((id, property, raw, axis)) = pressed {
            self.edit_field(id, property, &raw, Some(axis));
        }
        match drag {
            Some(
                Drag::Gizmo { before, .. }
                | Drag::Scrub { before, .. }
                | Drag::Range { before, .. }
                | Drag::Environment { before, .. }
                | Drag::Popover { before, .. },
            ) => {
                if let Some(doc) = &mut self.document {
                    if cancel {
                        doc.cancel_edit(before);
                    } else {
                        doc.finish_edit(before);
                    }
                }
            }
            Some(Drag::Frame(from)) if !cancel && from.distance(at) > 4.0 => {
                let view = self.layout(bounds).view;
                let found = self.document.as_ref().map(|doc| self.viewport.within(view, doc, selection::frame(from, at)));
                let found = found.unwrap_or_default();
                let mut chosen = self.chosen();
                chosen.retain(|id| !found.contains(id));
                chosen.extend(found);
                self.choose(chosen);
            }
            Some(Drag::Tree { id, start }) if !cancel && start.distance(at) > 6.0 => {
                let target = self
                    .hits
                    .borrow()
                    .iter()
                    .rev()
                    .find_map(|region| match region.hit {
                        Hit::Entity(target) if region.area.contains(at) && target != id => {
                            Some((target, region.area))
                        }
                        _ => None,
                    });
                let at_empty_tree = self.layout(bounds).tree.contains(at) && self.hit(at).is_none();
                if let Some(doc) = &mut self.document {
                    if let Some((target, row)) = target {
                        let sibling = at.y < row.y + 5.0 || at.y > row.bottom() - 5.0;
                        let parent = if sibling {
                            doc.entities[target].parent
                        } else {
                            Some(target)
                        };
                        let before = if at.y < row.y + 5.0 {
                            Some(target)
                        } else if sibling {
                            ((target + 1)..doc.entities.len())
                                .find(|i| doc.entities[*i].parent == parent)
                        } else {
                            None
                        };
                        let result = doc.reparent(id, parent, before, event.modifiers.alt);
                        self.moved_in_tree(result);
                    } else if at_empty_tree {
                        let result = doc.reparent(id, None, None, event.modifiers.alt);
                        self.moved_in_tree(result);
                    }
                }
            }
            Some(Drag::Asset { index, start }) if !cancel && start.distance(at) > 6.0 => {
                self.drop_asset(index, at, bounds, event.modifiers);
            }
            _ => {}
        }
    }
}

impl EngineWorkspaceView {
    /// Chooses what was moved to another place in the scene tree.
    fn moved_in_tree(&mut self, moved: Result<usize, String>) {
        if let Ok(at) = moved {
            self.select(Some(at));
        }
        self.result(moved.map(drop));
    }

    /// Lets the asset card under the pointer act out its frames.
    fn hover_card(&mut self) {
        let card = match self.hover.and_then(|point| self.hit(point)) {
            Some(Hit::Asset(index)) => Some(index),
            _ => None,
        };
        self.dock.hover_card(card, self.project.as_deref());
    }
}

impl EngineWorkspaceView {
    /// The scene or prefab that is open: its tree, what it looks like, and what is chosen in it. `drag` is where a row of the tree
    /// is dragged, and `dragged` where an asset is.
    fn paint_document(
        &self,
        ctx: &mut Paint<'_>,
        layout: &Regions,
        drag: Option<Vec2>,
        dragged: Option<Vec2>,
        hits: &mut Vec<Region>,
    ) {
        let selected = self.selected();
        let doc = self.document.as_ref();
        let pictures = self.tree_pictures();
        self.tree.paint(
            ctx,
            layout.tree,
            doc,
            &pictures,
            &self.thumbs,
            selected,
            &self.also(),
            self.running,
            drag,
            dragged,
            hits,
        );
        let arc = self.predicted_arc();
        let tuning = self.tuning();
        let overlay = Overlay {
            live: self.live_transforms(),
            drag: self
                .ghost
                .as_ref()
                .zip(dragged.filter(|point| layout.view.contains(*point)))
                .map(|(ghost, point)| {
                    let world = self.viewport.to_world(layout.view, point);
                    (ghost, self.viewport.snapped(world))
                }),
            // The way of the last run is there to be compared with this one. Beside a game that has ended it would look
            // like something of the scene.
            trails: self.running.then_some(&self.play.trails),
            followed: self.followed(),
            arc: arc.as_ref(),
            arc_before: self.play.arc_before.as_ref().filter(|_| tuning),
        };
        if self.is_3d() {
            self.paint_3d(ctx, layout.view, hits);
        } else {
            self.viewport.paint(
                ctx,
                layout.view,
                doc,
                self.project.as_deref(),
                self.unread.as_ref(),
                selected,
                &self.also(),
                self.eject,
                &overlay,
                hits,
            );
            if let (Some(Drag::Frame(from)), Some(to)) = (&self.drag, self.hover) {
                let frame = selection::frame(*from, to);
                ctx.canvas.clipped(layout.view, |canvas| {
                    canvas.fill_rect(frame, ctx.theme.accent.with_alpha(0.12));
                    canvas.stroke_rect(frame, 0.0, 1.0, ctx.theme.accent);
                });
            }
            self.paint_view_tools(ctx, layout.view, hits);
            self.paint_timeline(ctx, layout.view, hits);
        }
        self.paint_refused(ctx, layout.view, hits);
        let plain_size = doc.zip(selected).and_then(|(doc, id)| self.viewport.plain_size(doc, id));
        self.inspector.plain_size.set(plain_size);
        if self.shows_environment() {
            self.paint_environment(ctx, layout.inspect, hits);
        } else {
            self.inspector.paint(
                ctx,
                layout.inspect,
                doc,
                selected,
                &self.also(),
                self.project.as_deref(),
                &self.thumbs,
                hits,
            );
        }
        self.paint_side_tabs(ctx, layout.inspect, hits);
    }
}

impl Widget for EngineWorkspaceView {
    fn measure(&self, _: &Font, available: Vec2) -> Vec2 {
        available
    }
    fn focusable(&self) -> bool {
        true
    }
    fn accepts_text(&self) -> bool {
        self.edit.is_some() || self.kind_dialog.is_some()
    }
    fn wants_tab(&self) -> bool {
        // One of several numbers, where it goes to the next.
        self.kind_dialog.is_some() || self.edit.as_ref().is_some_and(|editor| editor.axis.is_some())
    }
    fn accepts_scroll(&self) -> bool {
        true
    }
    fn contains_hit_point(&self, bounds: Rect, _: &Font, point: Vec2) -> bool {
        self.is_of_the_workspace(bounds, point)
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let area = ctx.bounds;
        let head = if self.own_window.is_some() { self.head() } else { 0.0 };
        ctx.canvas.fill_rect(Rect::new(area.x, area.y + head, area.width, area.height - head), ctx.theme.ground());
        let layout = self.layout(area);
        self.thumbs.poll();
        // The list of the last frame is filled again, so that a steady frame grows nothing.
        let mut hits = self.hits.take();
        hits.clear();
        let selected = self.selected();
        let doc = self.document.as_ref();
        let drag = self
            .hover
            .filter(|_| matches!(self.drag, Some(Drag::Tree { .. })));
        let dragged = self.hover.filter(|_| self.ghost.is_some());
        self.view_area.set(layout.view);
        self.tree_area.set(layout.tree);
        match &self.own_window {
            Some(bar) => self.paint_window_bar(ctx, area, bar, &mut hits),
            None => self.paint_toolbar(ctx, area, &mut hits),
        }
        let in_front = self.editors.is_in_front();
        if in_front {
            self.editors.paint(ctx, Self::room_in_front(&layout));
        } else {
            self.paint_document(ctx, &layout, drag, dragged, &mut hits);
        }
        self.paint_stopped(ctx, layout.view, &mut hits);
        self.dock
            .paint(ctx, layout.dock, &self.thumbs, self.frame_ms, &mut hits);
        if self.dock.tab == Tab::Markers {
            self.paint_markers(ctx, layout.dock, &mut hits);
        }
        for (i, splitter) in layout.splits.into_iter().enumerate() {
            // The two at the sides belong to the scene.
            if in_front && i != 2 {
                continue;
            }
            let active = self.hover.is_some_and(|p| splitter.contains(p))
                || matches!(self.drag, Some(Drag::Split(which)) if which == i);
            let width = if active { 2.0 } else { 1.0 };
            let color = if active {
                ctx.theme.accent
            } else {
                ctx.theme.hairline()
            };
            let line = if i == 2 {
                Rect::new(splitter.x, splitter.center().y, splitter.width, width)
            } else {
                Rect::new(splitter.center().x, splitter.y, width, splitter.height)
            };
            ctx.canvas.fill_rect(line, color);
            hits.push(Region::new(splitter, Hit::Split(i), "Resize pane"));
        }
        if let (
            Some(Drag::Gizmo {
                id,
                handle: Handle::Rotate,
                ..
            }),
            Some(doc),
            Some(point),
        ) = (&self.drag, doc, self.hover)
        {
            label(
                ctx.canvas,
                ctx.font,
                &format!(
                    "{:.1}°",
                    doc.entities[*id].transform(&doc.source).rotation
                ),
                point.x + 10.0,
                point.y + 8.0,
                ctx.theme.accent_text(),
            );
        }
        self.paint_popup(ctx, area, &mut hits);
        if let Some(popover) = &self.popover
            && (selected == Some(popover.id) || popover.property.entity.is_some())
        {
            popover.paint(ctx, area, &mut hits);
        }
        // Over the scene the ghost stands for the asset.
        if let Some(Drag::Asset { index, start }) = self.drag
            && let Some(point) = self.hover.filter(|point| {
                start.distance(*point) > 6.0
                    && !(self.ghost.is_some() && layout.view.contains(*point))
            })
            && let Some(path) = self.dock.files.get(index)
        {
            let ghost = Rect::new(point.x + 6.0, point.y + 6.0, 56.0, 56.0);
            let thumb = self.thumbs.of(path);
            thumbs::paint(
                ctx.canvas, ctx.theme, ctx.font, ghost, &thumb, path, false, 0.7,
            );
        }
        self.paint_kind_dialog(ctx, area, &mut hits);
        *self.hits.borrow_mut() = hits;
        if self.thumbs.pending() {
            ctx.redraw_after(0.05);
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.editors.is_in_front() {
            self.tick_in_front(ctx, dt);
        } else if self.is_3d() {
            self.tick_3d(ctx, dt);
        }
        if let Some(delay) = self.tick_names() {
            ctx.redraw_after(delay);
        }
        let over = self.hover.and_then(|point| self.hit(point));
        if let Some(delay) = self.rest_on_preset(over) {
            ctx.redraw_after(delay);
        }
        let layout = self.layout(ctx.bounds);
        let hovered = self.hover.and_then(|p| match self.hit(p) {
            Some(Hit::Entity(id) | Hit::Visibility(id) | Hit::Lock(id)) => Some(id),
            _ => None,
        });
        let mut changed = self.tree.tick(hovered, dt) | self.viewport.tick(layout.view, dt);
        let mut smooth = changed;
        if self.tree.ease.needs_frame() || self.tree.ease.goal.is_some() {
            let max = self.tree.max_scroll(self.document.as_ref(), layout.tree);
            self.tree.ease.take_needs_frame();
            self.tree.ease.clamp(max);
            let offset = self
                .tree
                .ease
                .step(self.tree.offset, dt, 1.0)
                .clamp(0.0, max);
            changed |= offset != self.tree.offset;
            self.tree.offset = offset;
            smooth |= self.tree.ease.needs_frame() || self.tree.ease.goal.is_some();
        }
        if changed {
            ctx.redraw();
        }
        if smooth {
            ctx.request_smooth();
        }
    }

    fn cursor(&self, _: Rect, point: Vec2) -> Option<Cursor> {
        match self.drag {
            Some(Drag::Split(2)) => Some(Cursor::ResizeVertical),
            Some(Drag::Split(_) | Drag::Scrub { .. }) => Some(Cursor::ResizeHorizontal),
            Some(_) => Some(Cursor::Grabbing),
            None => match self.hit(point) {
                Some(Hit::Split(2)) => Some(Cursor::ResizeVertical),
                Some(Hit::Split(_) | Hit::Timeline) => Some(Cursor::ResizeHorizontal),
                Some(Hit::FilterTree | Hit::AssetSearch | Hit::PopoverText) => Some(Cursor::Text),
                Some(Hit::Popover(_)) => Some(Cursor::Crosshair),
                Some(Hit::PopoverBody) => Some(Cursor::Default),
                Some(Hit::Toolbar("engine:pause" | "engine:step" | "engine:back" | "eject"))
                    if !self.running =>
                {
                    Some(Cursor::NotAllowed)
                }
                Some(_) => Some(Cursor::Pointer),
                None => None,
            },
        }
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if self.drag.is_some() || !bounds.contains(point) {
            return None;
        }
        let hits = self.hits.borrow();
        let Some(region) = hits.iter().rfind(|region| region.area.contains(point)) else {
            return self.tooltip_in_front(bounds, point);
        };
        // The help of what opened a list or a picker would lie over it.
        let popover = self.popover.as_ref().map(|popover| Hit::Property(popover.property.clone()));
        let list = self.popup.as_ref().and_then(Popup::opened_by);
        let is_open = [popover, list].into_iter().flatten().any(|hit| hit == region.hit);
        (!is_open).then(|| region.hint.as_str().to_string())
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        (false, self.scroll_pane(bounds, point).is_some())
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta: Vec2) -> bool {
        let Some(pane) = self.scroll_pane(bounds, anchor) else {
            return false;
        };
        let layout = self.layout(bounds);
        let (offset, max, by) = match pane {
            Pane::Tree => {
                let max = self.tree.max_scroll(self.document.as_ref(), layout.tree);
                self.tree.ease.stop();
                (&mut self.tree.offset, max, delta.y)
            }
            Pane::Inspector => {
                let (scroll, max) = self.side_scroll();
                (scroll, max, delta.y)
            }
            Pane::Dock => {
                let max = self.dock.max_scroll(layout.dock);
                // The console counts its offset up from the newest line.
                let by = if self.dock.tab == Tab::Console {
                    -delta.y
                } else {
                    delta.y
                };
                (&mut self.dock.offset, max, by)
            }
        };
        let old = *offset;
        *offset = (old + by).clamp(0.0, max);
        old != *offset
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        self.context.set(None);
        self.context_property.borrow_mut().take();
        let layout = self.layout(bounds);
        if self.editors.is_in_front() && !layout.dock.contains(point) {
            return vec![];
        }
        if let Some(Hit::Property(property)) = self.hit(point) {
            let mut entries = Vec::new();
            if self
                .owner(&property)
                .and_then(|i| {
                    self.document
                        .as_ref()
                        .and_then(|d| d.entities[i].base.as_ref())
                })
                .is_some()
            {
                entries.extend([
                    ContextMenuEntry::new("property-revert", "Revert Property"),
                    ContextMenuEntry::new("property-apply", "Apply to Prefab"),
                ]);
            }
            let has_line = self.line_of(&property, true).is_some();
            if has_line {
                entries.extend([
                    ContextMenuEntry::new("property-script-line", "Copy Line for a Script").with_icon("copy"),
                    ContextMenuEntry::new("property-scene-line", "Copy Line for a Scene"),
                ]);
            }
            if self.is_3d() && self.is_written(&property) {
                entries.push(ContextMenuEntry::new("property-reset", "Reset to Default").with_separator_before(has_line));
            }
            if property.component.is_some() && !has_line {
                entries.push(ContextMenuEntry::new("script", "Open Component Source"));
            }
            if property.kind == Kind::Curve {
                entries.push(
                    ContextMenuEntry::new("edit-curve", "Edit Curve\u{2026}").with_shortcut("F9"),
                );
            }
            *self.context_property.borrow_mut() = Some(property);
            return entries;
        }
        if self.document.is_none() {
            return Vec::new();
        }
        let id = if self.is_bare(layout.view, point) {
            // The click has chosen what it is about.
            self.selected()
        } else if layout.tree.contains(point) && !self.tree.remote {
            let id = match self.hit(point) {
                Some(Hit::Entity(id) | Hit::Visibility(id) | Hit::Lock(id) | Hit::Fold(id)) => Some(id),
                _ => None,
            };
            self.context.set(Some(id.unwrap_or(usize::MAX)));
            id
        } else {
            return Vec::new();
        };
        let prefab = id.is_some_and(|i| self.document.as_ref().unwrap().entities[i].base.is_some());
        let mut entries = vec![];
        // What one opens the menu of a marker for comes first.
        if id.is_some() && self.place_to_play().is_some() {
            let shortcut = if cfg!(target_os = "macos") { "Cmd+F5" } else { "Ctrl+F5" };
            entries.push(ContextMenuEntry::new("play-from", "Play From Here").with_icon("play").with_shortcut(shortcut));
        }
        let first = entries.len();
        entries.push(ContextMenuEntry::new("empty", "Create Empty Entity").with_icon("add").with_separator_before(first > 0));
        if self.is_3d() {
            entries.push(ContextMenuEntry::new("place-marker", "Place Markers").with_icon("location").with_shortcut("M"));
        }
        entries.extend(
            self.component_kinds()
                .into_iter()
                .filter(|kind| {
                    !matches!(&**kind, "RigidBody2D" | "Animator2D" | "RigidBody3D")
                })
                .map(|kind| {
                    let title = format!("Create {} · {kind}", if self.is_3d() { "3D" } else { "2D" });
                    ContextMenuEntry::new(kind, title)
                }),
        );
        entries.extend([
            ContextMenuEntry::new("instantiate", "Instantiate Prefab...").with_separator_before(true),
            ContextMenuEntry::new("save-prefab", "Save as Prefab...").with_enabled(id.is_some()),
            ContextMenuEntry::new("open", "Open Prefab").with_enabled(prefab),
            ContextMenuEntry::new("apply", "Apply Overrides to Prefab").with_enabled(prefab),
            ContextMenuEntry::new("revert", "Revert Overrides").with_enabled(prefab),
            ContextMenuEntry::new("unpack", "Unpack Prefab").with_enabled(prefab),
            ContextMenuEntry::new("duplicate", "Duplicate")
                .with_shortcut(if cfg!(target_os = "macos") {
                    "Cmd+D"
                } else {
                    "Ctrl+D"
                })
                .with_enabled(id.is_some())
                .with_separator_before(true),
            ContextMenuEntry::new("rename", "Rename")
                .with_shortcut("F2")
                .with_enabled(id.is_some()),
            ContextMenuEntry::new("delete", "Delete")
                .with_danger(true)
                .with_enabled(id.is_some()),
        ]);
        if self.is_3d() {
            let set_down = ContextMenuEntry::new("set-down", "Snap to Floor").with_shortcut("End").with_enabled(id.is_some());
            let is_group = id.is_some_and(|id| self.document.as_ref().is_some_and(|document| document.is_group(id)));
            let at = entries.len() - 2;
            entries.splice(at..at, [
                set_down,
                ContextMenuEntry::new("group", "Group").with_enabled(id.is_some()),
                ContextMenuEntry::new("ungroup", "Ungroup").with_enabled(is_group),
                ContextMenuEntry::new("to-view", "Align with View").with_enabled(id.is_some()),
                ContextMenuEntry::new("from-view", "Align View to Selection").with_enabled(id.is_some()),
            ]);
        }
        entries
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        if matches!(id, "property-script-line" | "property-scene-line") {
            let property = self.context_property.borrow_mut().take();
            let line = property.and_then(|property| self.line_of(&property, id == "property-script-line"));
            line.into_iter().for_each(|line| ctx.copy_text(line));
            return true;
        }
        if self.context_action(id) {
            if let Some(place) = self.play_from.take() {
                ctx.emit(Action::Custom(format!("engine:run_from:{place}")));
            }
            ctx.focus();
            ctx.redraw();
            true
        } else {
            false
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let area = ctx.bounds;
        if self.kind_dialog.is_some() {
            return self.kind_event(ctx, event);
        }
        let layout = self.layout(area);
        self.remember_choice();
        if self.event_in_front(ctx, event, &layout) || self.is_3d() && self.event_3d(ctx, event, layout.view) {
            return;
        }
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                self.hover = area.contains(p.position).then_some(p.position);
                if self.drag.is_some() {
                    self.move_drag(p.position, area, event.modifiers);
                    self.ask_rewind(ctx);
                    ctx.request_smooth();
                    ctx.consume();
                } else {
                    self.hover_card();
                }
                ctx.redraw();
            }
            InputEvent::MouseMotion(_) => {
                self.hover = area.contains(event.mouse).then_some(event.mouse);
                if self.drag.is_none() {
                    self.hover_card();
                }
                ctx.redraw();
            }
            InputEvent::Pointer(p)
                if matches!(p.phase, Phase::Up | Phase::Cancel) && self.drag.is_some() =>
            {
                if p.phase == Phase::Up
                    && matches!(
                        self.drag,
                        Some(
                            Drag::Pan { .. }
                                | Drag::Gizmo { .. }
                                | Drag::Split(_)
                                | Drag::Scrub { .. }
                                | Drag::Range { .. }
                                | Drag::Environment { .. }
                                | Drag::Popover { .. }
                                | Drag::Timeline { .. }
                        )
                    )
                {
                    self.move_drag(p.position, area, event.modifiers);
                    self.ask_rewind(ctx);
                }
                self.end_drag(p.position, area, event, p.phase == Phase::Cancel);
                ctx.release();
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Focus(false) => {
                self.space = false;
                self.dock.hover_card(None, None);
                self.end_drag(event.mouse, area, event, true);
                ctx.release();
            }
            InputEvent::Pointer(p) if p.phase == Phase::Down => {
                if p.button == MouseButton::Right {
                    // The menu that opens is about what is under the pointer, or about all that is chosen with it.
                    if self.is_bare(layout.view, p.position)
                        && let Some(doc) = &self.document
                    {
                        let live = self.live_transforms();
                        let found = self.viewport.pick_live(layout.view, doc, p.position, live);
                        self.choose_for_menu(found);
                        ctx.focus();
                        ctx.redraw();
                    }
                    return;
                }
                self.shift = event.modifiers.shift;
                self.primary = event.modifiers.primary();
                // A press on the bare scene, with nothing open over it.
                let bare = self.is_bare(layout.view, p.position);
                if bare && p.button == MouseButton::Left && event.modifiers.alt {
                    ctx.focus();
                    self.popover = None;
                    self.jump_to_code(p.position, layout.view, ctx);
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                // The ejected camera picks what the game has on screen; bare ground pans.
                if bare
                    && p.button == MouseButton::Left
                    && self.eject
                    && !self.space
                    && let Some(doc) = &self.document
                    && let Some(id) = self.viewport.pick_live(
                        layout.view,
                        doc,
                        p.position,
                        self.live_transforms(),
                    )
                {
                    ctx.focus();
                    self.select(Some(id));
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                if layout.view.contains(p.position)
                    && (p.button == MouseButton::Middle
                        || p.button == MouseButton::Left
                            && bare
                            && (self.space || self.eject || self.viewport.tool == Tool::Hand))
                {
                    self.drag = Some(Drag::Pan {
                        point: p.position,
                        pan: self.viewport.pan,
                    });
                    ctx.focus();
                    ctx.capture();
                    ctx.consume();
                    return;
                }
                if p.button != MouseButton::Left {
                    return;
                }
                ctx.focus();
                self.leave_edit();
                if let Some(hit) = self.hit(p.position) {
                    self.leave_popup(&hit, p.position);
                    self.activate(hit, p.position, area, ctx, event.time);
                    ctx.consume();
                    return;
                }
                if self.popup.take().is_some()
                    || self.edit.take().is_some()
                    || self.popover.take().is_some()
                {
                    ctx.redraw();
                    ctx.consume();
                    return;
                }
                if layout.view.contains(p.position)
                    && let Some(doc) = &self.document
                {
                    if self.viewport.gizmos
                        && let Some(id) = self.selected()
                        && !doc.entities[id].locked(&doc.source)
                    {
                        let world = self
                            .live_transforms()
                            .map_or_else(|| doc.world(id), |live| play::world_of(doc, id, live));
                        let origin = self.viewport.to_screen(layout.view, world.translation);
                        let rect = self.viewport.screen_rect(layout.view, doc, id);
                        if let Some(handle) =
                            gizmos::pick(self.viewport.tool, origin, rect, p.position)
                        {
                            let mut initial = doc.entities[id].transform(&doc.source);
                            // A size is only written by who pulls at it, and then the one that is seen.
                            if matches!(handle, Handle::Edge(_))
                                && let Some(size) = self.viewport.plain_size(doc, id)
                            {
                                initial.size = size;
                            }
                            let along = AlongFlat::new(doc, id, &self.also(), initial);
                            self.drag = Some(Drag::Gizmo {
                                along,
                                id,
                                handle,
                                point: p.position,
                                initial,
                                before: doc.source.clone(),
                            });
                            ctx.capture();
                            ctx.consume();
                            ctx.redraw();
                            return;
                        }
                    }
                    match self.viewport.pick(layout.view, doc, p.position) {
                        Some(found) if self.shift || self.primary => self.choose_also(found),
                        Some(found) => self.select(Some(found)),
                        // Over bare ground a frame is drawn, and with a key what is chosen stays chosen.
                        None => {
                            if !(self.shift || self.primary) {
                                self.select(None);
                            }
                            self.drag = Some(Drag::Frame(p.position));
                            ctx.capture();
                        }
                    }
                    ctx.redraw();
                    ctx.consume();
                }
            }
            InputEvent::Scroll(scroll) => {
                // An open menu covers the panes, which must not move under it.
                if self.popup.is_some() {
                    ctx.consume();
                    return;
                }
                // The popover stands beside a field that is about to move.
                self.popover = None;
                let delta = match scroll.unit {
                    ScrollUnit::Lines => scroll.delta.y * ROW * 3.0,
                    _ => scroll.pixels(layout.view.size()).y,
                };
                if SceneTree::list(layout.tree).contains(event.mouse) {
                    let max = self.tree.max_scroll(self.document.as_ref(), layout.tree);
                    if scroll.unit == ScrollUnit::Lines {
                        self.tree.ease.wheel(self.tree.offset, -delta, max);
                        ctx.request_smooth();
                    } else {
                        self.tree.offset = (self.tree.offset - delta).clamp(0.0, max);
                        self.tree.ease.stop();
                        ctx.redraw();
                    }
                    ctx.consume();
                    return;
                } else if layout.view.contains(event.mouse) {
                    let zooms = event.modifiers.control || event.modifiers.primary();
                    self.viewport.scroll(layout.view, event.mouse, scroll, zooms);
                } else if layout.inspect.contains(event.mouse) {
                    let (scroll, max) = self.side_scroll();
                    *scroll = (*scroll - delta).clamp(0.0, max);
                } else if layout.dock.contains(event.mouse) && self.scroll_kinds(layout.dock, event.mouse, delta) {
                } else if layout.dock.contains(event.mouse) {
                    let max = self.dock.max_scroll(layout.dock);
                    self.dock.offset = if self.dock.tab == Tab::Console {
                        (self.dock.offset + delta).clamp(0.0, max)
                    } else {
                        (self.dock.offset - delta).clamp(0.0, max)
                    };
                } else {
                    return;
                }
                ctx.consume();
                ctx.request_smooth();
                ctx.redraw();
            }
            InputEvent::Magnify(amount) if layout.view.contains(event.mouse) => {
                if self.popup.is_none() {
                    self.popover = None;
                    self.viewport.pinch(layout.view, event.mouse, *amount);
                }
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Text(text) | InputEvent::Paste(text)
                if self.edit_text(None, Some(text)) =>
            {
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key { key, down, .. } => {
                if let Some(edit) = &mut self.edit {
                    if *down && event.modifiers.primary() && *key == Key::A {
                        edit.all = true;
                    } else if *down && *key == Key::Tab && edit.axis.is_some() {
                        self.next_number(event.modifiers.shift);
                    } else if *down {
                        self.edit_text(Some(*key), None);
                    }
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                if *key == Key::Space {
                    self.space = *down;
                    ctx.consume();
                    return;
                }
                if !*down {
                    return;
                }
                let primary = event.modifiers.primary();
                match *key {
                    Key::C if primary && self.popover.is_some() => {
                        if let Some(popover) = &self.popover {
                            ctx.copy_text(popover.value());
                        }
                    }
                    Key::F9 if self.edit_curve() => {}
                    Key::A if primary => self.choose_all(),
                    Key::S if primary => ctx.emit(Action::Custom("engine:shortcut-save".into())),
                    Key::Z if primary => ctx.emit(Action::Custom(
                        if event.modifiers.shift {
                            "engine:shortcut-redo"
                        } else {
                            "engine:shortcut-undo"
                        }
                        .into(),
                    )),
                    Key::Y if primary => ctx.emit(Action::Custom("engine:shortcut-redo".into())),
                    Key::D if primary => {
                        self.context.set(None);
                        self.context_property.borrow_mut().take();
                        self.context_action("duplicate");
                    }
                    Key::Delete => {
                        self.context.set(None);
                        self.context_property.borrow_mut().take();
                        self.context_action("delete");
                    }
                    Key::F2 | Key::Enter | Key::KeypadEnter if self.selected().is_some() => {
                        self.rename()
                    }
                    Key::Q => self.viewport.tool = Tool::Hand,
                    Key::W => self.viewport.tool = Tool::Move,
                    Key::E => self.viewport.tool = Tool::Rotate,
                    Key::R => self.viewport.tool = Tool::Scale,
                    Key::T => self.viewport.tool = Tool::Rect,
                    Key::Y => self.viewport.tool = Tool::Transform,
                    Key::F => {
                        if let Some(doc) = &self.document {
                            self.viewport.frame(layout.view, doc, self.selected());
                        }
                    }
                    Key::Comma => ctx.emit(Action::Custom("engine:back".into())),
                    Key::Escape => {
                        self.popup = None;
                        self.edit = None;
                        self.popover = None;
                    }
                    _ => return,
                }
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod script_saved_tests {
    use horizon_input::InputState;
    use horizon_ui::{Ui, WidgetId};

    use super::*;

    fn hop(jump: u32) -> String {
        format!("behaviour Hop(jump_velocity: f32 = {jump}) {{\n}}\n")
    }

    #[test]
    fn the_scene_follows_its_file_and_so_does_the_running_game() {
        let root = std::env::temp_dir().join(format!("hex-follows-file-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("Main.scene.hor");
        let entity = |name: &str, x: u32| format!("entity {name} {{\n  position: ({x}, 0, 0)\n}}\n");
        std::fs::write(&path, format!("scene 3d\n{}{}", entity("A", 1), entity("B", 1))).unwrap();
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        view.load(path.clone());
        view.select(Some(1));
        view.set_runtime(true, false);
        view.follow_scene(&path);
        assert!(!view.follow_files());
        view.files_seen.0 = None;
        // One goes, one comes and the chosen one moves.
        std::fs::write(&path, format!("scene 3d\n{}{}", entity("B", 25), entity("Lamp", 3))).unwrap();
        assert!(view.follow_files());
        assert!(!view.follow_files(), "it was looked at just now");
        assert_eq!(view.selected, Some(0), "B is still the one that is chosen");
        let edits = format!("{:?}", view.live_edits());
        for wanted in ["RemoveFromScene", "AddToScene", "Lamp", "25"] {
            assert!(edits.contains(wanted), "{wanted} in {edits}");
        }
        // Stop doesn't bring the old scene back.
        view.set_runtime(false, false);
        assert!(view.document.as_ref().unwrap().source.contains("Lamp"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_game_that_goes_to_another_scene_leaves_the_open_one_alone() {
        let root = std::env::temp_dir().join(format!("hex-game-elsewhere-{}", std::process::id()));
        std::fs::create_dir_all(root.join("scenes")).unwrap();
        let path = root.join("scenes/Menu.scene.hor");
        std::fs::write(&path, "scene 3d\nentity A {\n  position: (1, 0, 0)\n}\n").unwrap();
        std::fs::write(root.join("scenes/Cave.scene.hor"), "scene 3d\nentity A {}\n").unwrap();
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        view.load(path.clone());
        view.set_runtime(true, false);
        view.follow_scene(&path);
        let goes_to = |view: &mut EngineWorkspaceView, scene: &str| {
            view.runtime_sample(runtime::Sample { scene: Some(scene.into()), ..Default::default() });
        };
        let edit = |view: &mut EngineWorkspaceView, x: u32| {
            let source = view.document.as_ref().unwrap().source.clone();
            let old = source[source.find("position: (").unwrap()..].split(',').next().unwrap().to_owned();
            let source = source.replace(&old, &format!("position: ({x}"));
            view.document = Some(Document::parse(path.clone(), source).unwrap());
        };
        // What the start tells is no news.
        goes_to(&mut view, "scenes/Menu.scene.hor");
        assert!(view.dock.console.is_empty());
        goes_to(&mut view, "scenes/Cave.scene.hor");
        goes_to(&mut view, "scenes/Cave.scene.hor");
        assert_eq!(view.dock.console.len(), 1, "it is said once");
        edit(&mut view, 7);
        assert!(view.live_edits().is_empty(), "the cave has nothing to do with it");
        // Back in the menu, the game has read the file, and hears of what isn't saved.
        goes_to(&mut view, "scenes/Menu.scene.hor");
        let edits = format!("{:?}", view.live_edits());
        assert!(edits.contains('7'), "{edits}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The view in a window that nobody sees.
    pub(super) struct Shown {
        pub(super) ui: Ui,
        pub(super) id: WidgetId,
        input: InputState,
    }

    impl Shown {
        pub(super) const BOUNDS: Rect = Rect::new(0.0, 0.0, 1600.0, 900.0);

        pub(super) fn new(source: &str) -> Self {
            let mut view = EngineWorkspaceView::new();
            view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
            view.select(Some(0));
            let mut ui = Ui::new();
            let id = ui.add(view);
            ui.style_mut(id).unwrap().size = Self::BOUNDS.size();
            let mut shown = Self { ui, id, input: InputState::default() };
            shown.frame();
            shown
        }

        pub(super) fn frame(&mut self) {
            self.ui.update(&self.input, Self::BOUNDS, 0.6);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        pub(super) fn send(&mut self, event: InputEvent) {
            self.input.push(event);
            self.frame();
        }

        pub(super) fn click(&mut self, at: Vec2) {
            for down in [true, false] {
                self.send(InputEvent::mouse(MouseButton::Left, down, at));
            }
        }

        pub(super) fn type_in(&mut self, text: &str) {
            self.send(InputEvent::Text(text.into()));
        }

        pub(super) fn view(&self) -> &EngineWorkspaceView {
            self.ui.get(self.id).unwrap()
        }

        pub(super) fn view_mut(&mut self) -> &mut EngineWorkspaceView {
            self.ui.get_mut(self.id).unwrap()
        }

        pub(super) fn area(&self, wanted: impl Fn(&Hit) -> bool) -> Rect {
            self.view().hits.borrow().iter().rfind(|region| wanted(&region.hit)).expect("it is on show").area
        }

        pub(super) fn field(&self, key: &str) -> Rect {
            self.area(|hit| matches!(hit, Hit::Property(property) if &*property.key == key))
        }

        pub(super) fn source(&self) -> String {
            self.view().document.as_ref().unwrap().source.clone()
        }
    }

    #[test]
    fn a_game_with_old_scripts_says_so_and_leads_to_the_reason() {
        for scene in ["scene 2d\nentity A {\n  position: (1, 2)\n}\n", "scene 3d\nentity A {\n    position: (1, 2, 3),\n}\n"] {
            let mut shown = Shown::new(scene);
            let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
            let why = crate::bridge::DiagnosticItem {
                path: "scripts/A.hor".into(),
                line: 11,
                column: 0,
                length: 0,
                message: "Unknown name 'x' (E001)".into(),
                severity: crate::bridge::Severity::Error,
            };
            view.refused = Some(("Still runs the old scripts", why));
            let is_sign = |region: &Region| region.hit == Hit::Toolbar("refused");
            shown.frame();
            assert!(!shown.view().hits.borrow().iter().any(is_sign), "no game runs");
            shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap().set_runtime(true, false);
            shown.frame();
            let sign = shown.area(|hit| *hit == Hit::Toolbar("refused"));
            assert!(shown.view().layout(Shown::BOUNDS).view.contains(sign.center()));
            shown.click(sign.center());
            let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
            assert_eq!(view.drain_open(), [(PathBuf::from("scripts/A.hor"), Some((11, 0)))]);
            view.refused = None;
            shown.frame();
            assert!(!shown.view().hits.borrow().iter().any(is_sign));
        }
    }

    #[test]
    fn a_number_is_typed_where_it_stands() {
        let mut shown = Shown::new("scene 2d\nentity A {\n  position: (1, 2)\n  tags: [hero]\n}\n");
        let position = shown.field("position");
        let y = Vec2::new(position.x + position.width * 0.75, position.center().y);
        shown.click(y);
        let editor = shown.view().edit.as_ref().expect("one click is enough");
        assert_eq!((editor.text.as_str(), editor.axis.as_ref().map(|axis| axis.0)), ("2", Some(1)));
        let spot = shown.view().edit_spot(editor, &shown.view().hits.borrow()).unwrap();
        assert!(position.contains(spot.center()) && spot.contains(y), "{spot:?} over {position:?}");

        // What is no number stays in the box with the reason, and what was there stays in the scene.
        shown.type_in("8x");
        shown.send(InputEvent::key(Key::Enter, true));
        assert_eq!(shown.view().edit.as_ref().unwrap().fault.as_deref(), Some("8x is no number"));
        assert!(shown.source().contains("position: (1, 2)"));
        shown.send(InputEvent::key(Key::Backspace, true));
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(shown.view().edit.is_none());
        assert!(shown.source().contains("position: (1, 8)"), "{}", shown.source());

        // All of them at once, taken by a click somewhere else.
        shown.click(y);
        shown.type_in("5, 6");
        let empty = shown.view().layout(Shown::BOUNDS).tree;
        shown.click(Vec2::new(empty.center().x, empty.bottom() - 4.0));
        assert!(shown.view().edit.is_none());
        assert!(shown.source().contains("position: (5, 6)"), "{}", shown.source());
    }

    /// It said `null`, which tells nobody what the game does with it.
    #[test]
    fn a_number_that_is_left_open_takes_one_and_can_be_open_again() {
        let mut shown = Shown::new("scene 3d\nentity Eye {\n    position: (0, 2, 8),\n    Camera3D camera {},\n}\n");
        let hint = |shown: &Shown| {
            let hits = shown.view().hits.borrow();
            let of_it = |region: &&Region| matches!(&region.hit, Hit::Property(property) if &*property.key == "focal_length");
            hits.iter().find(of_it).filter(|region| region.area.height > 20.0).map(|region| region.hint.as_str().to_owned())
        };
        // The camera has more fields than there is room for.
        while hint(&shown).is_none() {
            let (scroll, most) = shown.view_mut().side_scroll();
            assert!(*scroll < most, "it isn't in the Inspector");
            *scroll = (*scroll + 40.0).min(most);
            shown.frame();
        }
        let hint = |shown: &Shown| hint(shown).expect("it is on show");
        assert!(hint(&shown).ends_with("focal_length: not set \u{b7} click to enter a number"), "{}", hint(&shown));
        let before = shown.source();
        // On the number itself. Once there is one, the middle of the field is its slider, which a click moves.
        let number = |shown: &Shown| {
            let field = shown.field("focal_length");
            Vec2::new(field.right() - 20.0, field.center().y)
        };
        shown.click(number(&shown));
        assert_eq!(shown.view().edit.as_ref().expect("a box to write in").text, "");
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(shown.view().edit.is_none() && shown.source() == before, "nothing typed changes nothing");

        shown.click(number(&shown));
        shown.type_in("50");
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(shown.source().contains("focal_length: 50"), "{}", shown.source());
        assert!(!hint(&shown).contains("not set"), "{}", hint(&shown));

        shown.click(number(&shown));
        assert_eq!(shown.view().edit.as_ref().expect("one click on the number is enough").text, "50");
        shown.send(InputEvent::key(Key::Backspace, true));
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(shown.view().edit.is_none(), "an empty box is no mistake here");
        assert!(!shown.source().contains("focal_length") && hint(&shown).contains("not set"), "{}", shown.source());
    }

    #[test]
    fn tab_goes_from_one_number_to_the_next() {
        let mut shown = Shown::new("scene 3d\nentity A {\n    position: (1, 2, 3),\n}\n");
        let position = shown.field("position");
        shown.click(Vec2::new(position.x + position.width * 0.15, position.center().y));
        for (axis, typed) in [(0, "4"), (1, "5"), (2, "6")] {
            assert!(shown.ui.wants_tab_input());
            assert_eq!(shown.view().edit.as_ref().unwrap().axis.as_ref().unwrap().0, axis);
            shown.type_in(typed);
            shown.send(InputEvent::key(Key::Tab, true));
        }
        assert!(shown.view().edit.is_none());
        assert!(shown.source().contains("position: (4, 5, 6)"), "{}", shown.source());

        // And back again. What is no number keeps its box.
        shown.click(Vec2::new(position.x + position.width * 0.5, position.center().y));
        shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap().next_number(true);
        assert_eq!(shown.view().edit.as_ref().unwrap().axis.as_ref().unwrap().0, 0);
        shown.type_in("x");
        shown.send(InputEvent::key(Key::Tab, true));
        let editor = shown.view().edit.as_ref().unwrap();
        assert!(editor.axis.as_ref().unwrap().0 == 0 && editor.fault.is_some());
    }

    #[test]
    fn an_empty_view_offers_a_scene_of_both_kinds_or_a_whole_game() {
        let mut shown = Shown::new("scene 2d\n");
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        (view.document, view.project) = (None, None);
        shown.frame();
        let button = shown.area(|hit| *hit == Hit::Toolbar("engine:new_game"));
        shown.click(button.center());
        let asked: Vec<_> = shown.ui.drain_actions().collect();
        assert!(asked.iter().any(|(_, action)| *action == Action::Custom("engine:new_game".into())), "{asked:?}");
        shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap().project = Some(std::env::temp_dir());
        shown.frame();
        let [flat, solid] = [false, true]
            .map(|solid| shown.area(|hit| *hit == Hit::NewFile { prefab: false, solid }));
        assert!(flat.intersection(solid).is_none(), "{flat:?} {solid:?}");
    }

    #[test]
    fn the_menu_for_new_entities_says_what_its_parts_are() {
        let shown = Shown::new("scene 3d\nentity Thing {\n    position: (0, 0, 0),\n}\n");
        let names: Vec<_> = shown.view().options(&Popup::Create).into_iter().map(|(name, _)| name).collect();
        let at = |name: &str| names.iter().position(|other| other == name).unwrap_or_else(|| panic!("{name} in {names:?}"));
        assert!(at("One block") < at("Room") && at("Room") < at("Several blocks to start with"));
        assert!(at("Several blocks to start with") < at("Room of single walls") && at("Room of single walls") < at("With a component"));
        let count = names.len();
        let mut once = names.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), count, "no name twice: {names:?}");
    }

    #[test]
    fn typing_searches_the_menu_for_new_entities() {
        let mut shown = Shown::new("scene 3d\nentity Thing {\n    position: (0, 0, 0),\n}\n");
        let button = shown.area(|hit| *hit == Hit::AddEntity);
        shown.click(button.center());
        let names = |view: &EngineWorkspaceView| -> Vec<String> {
            view.options(&Popup::Create).into_iter().map(|(name, _)| name).collect()
        };
        let all = names(shown.view()).len();
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        assert!(view.edit_text(None, Some("omnil")));
        let left = names(view);
        assert!(left.len() < all && left.contains(&"OmniLight3D".to_owned()) && !left.contains(&"One block".to_owned()), "{left:?}");
        assert!(view.edit_text(Some(Key::Enter), None));
        assert!(view.popup.is_none() && view.edit.is_none());
        let document = view.document.as_ref().unwrap();
        assert!(document.entities.len() == 2 && document.source.contains("OmniLight3D"), "{}", document.source);

        // Enter takes the first one, so a whole word comes before the start of one, and that before what is only inside.
        let first = |view: &mut EngineWorkspaceView, typed: &str| {
            view.begin_edit(Edit::New, typed.into());
            view.options(&Popup::Create).into_iter().map(|(name, _)| name).next()
        };
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        for (typed, wanted) in [
            ("rain", "Rain"),
            ("wind", "Wind"),
            ("terrain", "Yard terrain, 128 m"),
            ("stairs", "Stairs"),
            // All lights fit equally well, and what fits equally well keeps its order.
            ("light", "OmniLight3D"),
            ("wall", "Room of single walls"),
        ] {
            assert_eq!(first(view, typed).as_deref(), Some(wanted), "{typed}");
        }
        (view.popup, view.edit) = (None, None);

        // Enter without a word makes nothing, and what was typed doesn't stay behind after a press beside the menu.
        shown.click(button.center());
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        assert!(view.edit_text(Some(Key::Enter), None));
        assert_eq!(view.document.as_ref().unwrap().entities.len(), 2);
        assert!(view.edit.is_none());
        shown.click(button.center());
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        assert!(view.edit_text(None, Some("smo")));
        view.leave_edit();
        assert!(view.edit.is_none());
    }

    #[test]
    fn a_picture_of_the_ground_is_searched_by_typing_or_dropped_on_its_field() {
        let mut shown = Shown::new("scene 3d\nentity Floor {\n    position: (0, 0, 0),\n}\n");
        let root = std::env::temp_dir().join(format!("hex-ground-pictures-{}", std::process::id()));
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.document.as_mut().unwrap().add_ground(0, None).unwrap();
        (view.root, view.project) = (Some(root.clone()), Some(root.clone()));
        let files = ["maps/cobbles.png", "maps/moss.png", "models/chair.glb", "scripts/Coin.hor"];
        view.dock.files = files.iter().map(|file| root.join(file)).collect();
        let layer = |view: &EngineWorkspaceView, nth: usize| {
            let parts = &view.document.as_ref().unwrap().entities[0].components;
            parts.iter().enumerate().filter(|(_, part)| part.kind == "TerrainLayer3D").nth(nth).unwrap().0
        };
        let map = |part: usize| Property::new(Some(part), "base_color_map", "\"\"");
        let first = map(layer(view, 0));
        assert!(first.kind == Kind::Reference);
        view.edit_property(first, Vec2::ZERO, Shown::BOUNDS, false);
        let offered = |view: &EngineWorkspaceView| -> Vec<String> {
            view.options(view.popup.as_ref().unwrap()).into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(offered(shown.view()), ["None", "maps/cobbles.png", "maps/moss.png"]);
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        assert!(view.edit_text(None, Some("MOS")));
        assert_eq!(offered(view), ["maps/moss.png"]);
        assert!(view.edit_text(Some(Key::Enter), None));
        assert!(view.popup.is_none() && view.edit.is_none());
        let source = &view.document.as_ref().unwrap().source;
        // The colour that told the layer apart would tint the picture.
        assert!(source.contains("base_color_map: \"maps/moss.png\"") && source.contains("base_color: 0xffffff"), "{source}");
        assert!(source.contains(document::GROUND_COLORS[1]), "{source}");

        let second = map(layer(view, 1));
        view.name_file(&second, &root.join("models/chair.glb"));
        assert!(!view.document.as_ref().unwrap().source.contains("chair"));
        assert!(view.dock.console.back().is_some_and(|line| line.text.contains("takes a picture")));
        view.name_file(&second, &root.join("maps/cobbles.png"));
        assert!(view.document.as_ref().unwrap().source.contains("base_color_map: \"maps/cobbles.png\""));
    }

    /// Whether it is added to something or as something new.
    #[test]
    fn new_plants_keep_to_the_base_of_a_terrain_and_grow_on_anything_without_one() {
        let grounds = [
            ("Terrain3D ground { size: (64, 64) }", Some("base")),
            ("PrototypeBlock3D block { size: (60, 1, 60) }", None),
        ];
        for (ground, says) in grounds {
            let mut shown = Shown::new(&format!("scene 3d\nentity Ground {{\n    {ground},\n}}\nentity Meadow {{}}\n"));
            let view = shown.view_mut();
            view.select(Some(1));
            view.add_component("PlantField3D");
            view.select(None);
            view.create_beside(Some("PlantField3D"));
            let document = view.document.as_ref().unwrap();
            let fields = document.entities.iter().filter_map(|node| node.component("PlantField3D"));
            let grows_on = fields.map(|field| document::field_value(&field.fields, &document.source, &["grows_on"]));
            assert_eq!(grows_on.collect::<Vec<_>>(), [says, says], "{}", document.source);
        }
    }

    #[test]
    fn the_textures_of_a_model_are_folded_below_its_card() {
        let root = std::env::temp_dir().join(format!("hex-folded-textures-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models/fern/textures")).unwrap();
        let fern = r#"{"meshes":[{"primitives":[]}],"images":[{"uri":"textures/leaf%20diffuse.jpg"},
            {"uri":"./textures/leaf_normal.jpg"},{"uri":"../moss.png"},{"uri":"data:image/png;base64,"},{"bufferView":0}]}"#;
        // In the order of the names, as a project is listed. Nobody names the last texture of the fern.
        let files = [
            ("chair.mtl", "newmtl Wood\nmap_Kd oak_diffuse.png\n"),
            ("models/chair.obj", "mtllib ../chair.mtl\n"),
            ("models/fern/fern.gltf", fern),
            ("models/fern/textures/leaf diffuse.jpg", ""),
            ("models/fern/textures/leaf_normal.jpg", ""),
            ("models/fern/textures/unused.jpg", ""),
            ("models/moss.png", ""),
            ("models/oak_diffuse.png", ""),
        ];
        for (file, text) in files {
            std::fs::write(root.join(file), text).unwrap();
        }
        let mut shown = Shown::new("scene 3d\nentity A {}\n");
        let view = shown.view_mut();
        view.dock.set_files(Some(&root), files[1..].iter().map(|(file, _)| root.join(file)).collect());
        let started = Instant::now();
        while view.dock.poll_clips().1 {
            assert!(started.elapsed().as_secs() < 20, "the models are never read");
            std::thread::sleep(Duration::from_millis(2));
        }
        let cards = |shown: &mut Shown| {
            shown.frame();
            let view = shown.view();
            let hits = view.hits.borrow();
            let names = hits.iter().filter_map(|region| match region.hit {
                Hit::Asset(index) => view.dock.files[index].file_name()?.to_str(),
                _ => None,
            });
            names.collect::<Vec<_>>().join(", ")
        };
        let folded = "chair.obj, fern.gltf, unused.jpg";
        assert_eq!(cards(&mut shown), folded);

        // A click on the number behind the name of the model shows them behind its card, and a second one puts them away.
        let chip = shown.area(|hit| matches!(hit, Hit::AssetFold(_))).center();
        shown.click(chip);
        let unfolded = "chair.obj, fern.gltf, leaf diffuse.jpg, leaf_normal.jpg, moss.png, unused.jpg";
        assert_eq!(cards(&mut shown), unfolded);
        assert_eq!(shown.view().dock.selected, None, "it was no click on the model");
        shown.view_mut().dock.category = Category::Models;
        assert_eq!(cards(&mut shown), unfolded.trim_end_matches(", unused.jpg"));
        shown.view_mut().dock.category = Category::All;
        shown.frame();
        shown.click(chip);
        assert_eq!(cards(&mut shown), folded);

        // Whoever looks for textures sees them all, and a search finds one by its own name.
        let view = shown.view_mut();
        view.dock.category = Category::Textures;
        assert_eq!(cards(&mut shown), "leaf diffuse.jpg, leaf_normal.jpg, unused.jpg, moss.png, oak_diffuse.png");
        let view = shown.view_mut();
        (view.dock.category, view.dock.search) = (Category::All, "Leaf".into());
        assert_eq!(cards(&mut shown), "leaf diffuse.jpg, leaf_normal.jpg");
        shown.view_mut().dock.search = "fern".into();
        assert_eq!(cards(&mut shown), "fern.gltf, unused.jpg");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_a_script_needs_is_saved_the_way_its_type_is_written() {
        let script = "enum Kind { small, large }\n\
                      behaviour Many(number: f32, place: vec3, turn: angle, kind: Kind, says: text, wait: duration = 2s, \
                      all: list<int> = [], mood: Kind = Kind.small) {}\n";
        let mut shown = Shown::new("scene 2d\nentity A {\n    position: (0, 0),\n    Many many {},\n}\n");
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.read_script(Path::new("scripts/Many.hor"), script);
        view.inspector.invalidate();
        view.select(Some(0));
        shown.frame();
        let property = |shown: &Shown, name: &str| {
            let hits = shown.view().hits.borrow();
            let found = hits.iter().find_map(|region| match &region.hit {
                Hit::Property(property) if &*property.key == name => Some(property.clone()),
                _ => None,
            });
            found.unwrap_or_else(|| panic!("{name} isn't on show"))
        };
        let typed = [
            ("number", "2.5", "2.5"),
            ("place", "(1, 2, 3)", "(1, 2, 3)"),
            ("turn", "30", "30deg"),
            ("kind", "Kind.large", "large"),
            ("says", "well", "\"well\""),
            ("wait", "3", "3s"),
            ("all", "[1, 2]", "[1, 2]"),
            ("mood", "large", "large"),
        ];
        for (name, text, saved) in typed {
            let field = property(&shown, name);
            let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
            assert_eq!(view.write_property(0, &field, text), None);
            let source = &view.document.as_ref().unwrap().source;
            assert!(source.contains(&format!("{name}: {saved},")), "{name}: {source}");
            shown.frame();
        }

        // An enum has its cases to choose from, also where the scene has one in quotes.
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.document.as_mut().unwrap().write_field(0, Some(0), "kind", "\"5\"".into()).unwrap();
        shown.frame();
        let field = property(&shown, "kind");
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.edit_property(field.clone(), Vec2::ZERO, Shown::BOUNDS, false);
        let offered: Vec<_> = view.options(view.popup.as_ref().unwrap()).into_iter().map(|(name, _)| name).collect();
        assert_eq!(offered, ["small", "large"]);
        assert_eq!(view.write_property(0, &field, "small"), None);
        assert!(view.document.as_ref().unwrap().source.contains("kind: small,"));
    }

    #[test]
    fn a_field_that_names_something_offers_what_there_is() {
        let folder = tempfile::tempdir().unwrap();
        let sheet = "let sheet = {\n    images: {\n        hero: {\n            file: \"hero.png\",\n            cell: (8, 8),\n            sprites: {\n\
                     run: { cell: (0, 0), step: (8, 0), frames: 2, time: 0.1 },\n                rest: { cell: (0, 1) },\n            },\n        },\n    },\n};\n";
        std::fs::write(folder.path().join("hero.sheet.hor"), sheet).unwrap();
        let mut shown = Shown::new(
            "scene 2d\nentity Hero {\n    Sprite2D sprite {\n        asset: \"hero.sheet.hor\",\n    },\n    Animator2D animator {\n        clip: \"\",\n    },\n}\n\
             entity Coin {}\nentity Coin {}\nentity View {\n    Camera2D view {\n        follow: \"\",\n    },\n}\n",
        );
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.project = Some(folder.path().to_path_buf());
        let clip = Property::new(Some(1), "clip", "\"\"");
        assert_eq!(view.names_for(0, &clip), ["run", "rest"]);
        let follow = Property::new(Some(0), "follow", "\"\"");
        assert_eq!(view.names_for(3, &follow), ["Hero", "Coin"]);
        view.select(Some(3));
        view.edit_property(follow.clone(), Vec2::ZERO, Shown::BOUNDS, false);
        let Some(Popup::Options(_, offered)) = view.popup.take() else { panic!("a list") };
        let labels: Vec<_> = offered.iter().map(|(label, _)| &**label).collect();
        assert_eq!(labels, ["None", "Hero", "Coin (2 have this name)"]);
        assert_eq!(offered[2].1, "\"Coin\"");
        assert_eq!(view.write_property(3, &follow, &offered[1].1), None);
        assert!(view.document.as_ref().unwrap().source.contains("follow: \"Hero\","));
        assert!(view.names_for(0, &follow).is_empty());

        // A name that isn't there may come while the game runs, so it stays and is marked.
        assert_eq!(view.write_property(0, &clip, "\"jog\""), None);
        view.select(Some(0));
        view.edit_property(clip.clone(), Vec2::ZERO, Shown::BOUNDS, false);
        let Some(Popup::Options(_, offered)) = view.popup.take() else { panic!("a list") };
        let labels: Vec<_> = offered.iter().map(|(label, _)| &**label).collect();
        assert_eq!(labels, ["What the sprite shows", "jog (not in the file)", "run", "rest"]);
    }

    #[test]
    fn parameters_stand_in_their_groups_and_hide_behind_their_conditions() {
        let script = "enum Kind { melee, ranged }\n\
                      behaviour Slime(way: f32 = 60, kind: Kind = Kind.melee, @group(\"Jump\") jumps: bool = false, \
                      @when(jumps) jump_speed: f32 = 300, @group(\"Shot\") @when(kind == ranged) reach: f32 = 9, \
                      @when(walks) odd: f32 = 1) {}\n";
        // What has a value in the scene keeps its place in the script.
        let entity = |name: &str| {
            format!("entity {name} {{\n    position: (0, 0),\n    Slime slime {{\n        reach: 5,\n        way: 7,\n    }},\n}}\n")
        };
        let mut shown = Shown::new(&format!("scene 2d\n{}{}", entity("A"), entity("B")));
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.read_script(Path::new("scripts/Slime.hor"), script);
        view.inspector.invalidate();
        shown.frame();
        let fields = |shown: &Shown| -> Vec<String> {
            let hits = shown.view().hits.borrow();
            let mut fields: Vec<_> = hits
                .iter()
                .filter_map(|region| match &region.hit {
                    Hit::Property(property) if property.component.is_some() => Some((region.area.y, property.key.to_string())),
                    _ => None,
                })
                .collect();
            fields.sort_by(|a, b| a.0.total_cmp(&b.0));
            fields.into_iter().map(|(_, key)| key).collect()
        };
        // Nobody knows `walks`, so `odd` stays.
        assert_eq!(fields(&shown), ["way", "kind", "jumps", "odd"]);
        let write = |shown: &mut Shown, id: usize, key: &str, value: &str| {
            let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
            view.document.as_mut().unwrap().write_field(id, Some(0), key, value.into()).unwrap();
            shown.frame();
        };
        write(&mut shown, 0, "jumps", "true");
        assert_eq!(fields(&shown), ["way", "kind", "jumps", "jump_speed", "odd"]);
        write(&mut shown, 0, "kind", "ranged");
        assert_eq!(fields(&shown), ["way", "kind", "jumps", "jump_speed", "reach", "odd"]);
        write(&mut shown, 0, "kind", "melee");
        assert!(shown.source().contains("reach: 5,"), "what is hidden stays in the file");

        // With two that differ in what a condition asks about it is shown.
        shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap().choose(vec![0, 1]);
        shown.frame();
        assert_eq!(fields(&shown), ["way", "kind", "jumps", "jump_speed", "odd"]);
        write(&mut shown, 0, "jumps", "false");
        assert_eq!(fields(&shown), ["way", "kind", "jumps", "odd"]);
    }

    #[test]
    fn the_help_of_a_button_does_not_cover_the_list_it_opened() {
        let mut shown = Shown::new("scene 2d\nentity A {\n    position: (0, 0),\n}\n");
        let at = shown.area(|hit| *hit == Hit::AddEntity).center();
        let help = |shown: &Shown| shown.view().tooltip_at(Shown::BOUNDS, at).filter(|text| !text.is_empty());
        assert!(help(&shown).is_some());
        shown.click(at);
        assert!(shown.view().popup.is_some());
        assert_eq!(help(&shown), None);
        shown.click(at);
        assert!(shown.view().popup.is_none() && help(&shown).is_some());
    }

    #[test]
    fn a_new_component_is_scrolled_to() {
        let parts = ["OmniLight3D light", "SpotLight3D spot", "Camera3D camera", "PrototypeBlock3D block"];
        let parts: String = parts.iter().map(|part| format!("    {part} {{\n    }},\n")).collect();
        let mut shown = Shown::new(&format!("scene 3d\nentity Thing {{\n    position: (0, 0, 0),\n{parts}}}\n"));
        let is_there = |shown: &Shown| {
            let hits = shown.view().hits.borrow();
            hits.iter().any(|region| region.hit == Hit::RemoveComponent(4) && region.area.height > 20.0)
        };
        shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap().add_component("RigidBody3D");
        shown.frame();
        assert!(is_there(&shown), "{}", shown.view().inspector.scroll);
        let view = shown.view();
        assert!(view.inspector.scroll > 0.0 && view.inspector.scroll <= view.inspector.overflow.get());
    }

    #[test]
    fn nothing_new_goes_under_the_sun() {
        let source = "scene 3d\nentity Sun {\n    rotation: (-0.8, 0, 0),\n    DirectionalLight3D light {},\n}\n\
                      entity Hall {\n    position: (0, 0, 0),\n}\nentity Ground {\n    Terrain3D ground {},\n}\n";
        let mut shown = Shown::new(source);
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        let named = |view: &EngineWorkspaceView, name: &str| {
            view.document.as_ref().unwrap().entities.iter().position(|node| node.name == name)
        };
        view.select(named(view, "Sun"));
        view.create_beside(Some("Camera3D"));
        let camera = named(view, "Camera").unwrap();
        assert_eq!(view.document.as_ref().unwrap().entities[camera].parent, None);
        // A group is there to put things into.
        view.select(named(view, "Hall"));
        view.create_beside(Some("OmniLight3D"));
        let lamp = named(view, "OmniLight").unwrap();
        assert_eq!(view.document.as_ref().unwrap().entities[lamp].parent, named(view, "Hall"));
        view.select(named(view, "Ground"));
        view.create_beside(Some("TerrainLayer3D"));
        // A kind of plant goes to the field it grows in, and none stand there until somebody paints them.
        let ground = named(view, "Ground").unwrap();
        view.document.as_mut().unwrap().add_component(ground, "PlantField3D").unwrap();
        view.create_beside(Some("PlantKind3D"));
        view.create_beside(Some("PlantKind3D"));
        let document = view.document.as_ref().unwrap();
        let ground = &document.entities[ground];
        assert_eq!(ground.components.iter().filter(|component| component.kind == "PlantKind3D").count(), 2);
        let kind = ground.component("PlantKind3D").unwrap();
        assert_eq!(document::field_value(&kind.fields, &document.source, &["density"]), Some("0"));
        assert!(document.entities[named(view, "Ground").unwrap()].component("TerrainLayer3D").is_some());
        assert_eq!(document.entities.len(), 5);
    }

    #[test]
    fn a_prefab_is_saved_where_the_project_keeps_them() {
        let root = std::env::temp_dir().join(format!("hex-save-prefab-{}", std::process::id()));
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        let mut view = EngineWorkspaceView::new();
        view.root = Some(root.clone());
        let source = "scene 3d\nentity Crate {\n    position: (1, 0, 0),\n}\n";
        view.document = Some(Document::parse(root.join("Test.scene.hor"), source.into()).unwrap());
        view.save_as_prefab(0).unwrap();
        assert!(root.join("prefabs/Crate.prefab.hor").is_file());
        let why = view.save_as_prefab(0).unwrap_err();
        assert!(why.contains("a prefab Crate already"), "{why}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_list_opens_at_its_field() {
        let mut shown = Shown::new("scene 2d\nentity A {\n  origin: center\n}\nentity B {\n  origin: center\n}\n");
        let field = shown.field("origin");
        shown.click(field.center());
        // `area` gives what lies on top, which is the last row of a list. The first one is by the field, however many there are.
        let rows = shown.view().hits.borrow();
        let first = rows.iter().find(|region| matches!(region.hit, Hit::Choice(..))).expect("a list").area;
        drop(rows);
        assert!(first.x < field.right() && first.right() > field.x, "{first:?} at {field:?}");
        assert!(first.y > field.y && first.y < field.bottom() + 120.0, "{first:?} at {field:?}");

        shown.send(InputEvent::key(Key::Escape, true));
        let button = shown.area(|hit| *hit == Hit::AddComponent);
        shown.click(button.center());
        let last = shown.area(|hit| matches!(hit, Hit::Component(..)));
        assert!(last.bottom() <= button.y && last.right() > button.x, "{last:?} over {button:?}");
    }

    /// What is new in the folder, looked at now.
    fn look(view: &mut EngineWorkspaceView) -> FolderNews {
        view.lister.hurry();
        view.follow_folder();
        for _ in 0..2_000 {
            let news = view.follow_folder();
            if news.redraw || view.folder_delay() != Some(Duration::from_millis(30)) {
                return news;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the look at the folder didn't end");
    }

    #[test]
    fn the_assets_follow_the_folder_of_the_project() {
        let root = std::env::temp_dir().join(format!("hex-follows-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for folder in ["scenes", "scripts", "models"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        write("project.hor", "project {\n    layers: [world],\n}\n");
        write("scenes/Main.scene.hor", "scene 3d\nentity A {\n}\n");
        write("scripts/Hop.hor", &hop(300));
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        let shown = |view: &EngineWorkspaceView| -> Vec<String> {
            view.dock.files.iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        view.dock.selected = Some(2);
        assert_eq!(shown(&view), ["project.hor", "Main.scene.hor", "Hop.hor"]);
        let news = look(&mut view);
        assert!(!news.redraw && news.scripts.is_empty() && news.moved.is_empty());
        assert!(view.folder_delay().is_some_and(|wait| wait > Duration::from_secs(1)), "the window mostly rests");

        // Another program copies a model there and writes the script.
        write("models/chair.glb", "a model");
        write("scripts/Hop.hor", &hop(4500));
        let FolderNews { redraw, scripts, assets, .. } = look(&mut view);
        assert!(redraw);
        assert_eq!(assets, ["models/chair.glb"], "a game that runs hears of the model");
        assert_eq!(scripts, [(root.join("scripts").join("Hop.hor"), hop(4500))]);
        assert_eq!(shown(&view), ["chair.glb", "project.hor", "Main.scene.hor", "Hop.hor"]);
        assert_eq!(view.dock.selected, Some(3), "the script is still the one that is chosen");
        assert_eq!(view.scripts.len(), 1);
        assert_eq!(view.scripts[0].0.fields[0].value, "4500");

        std::fs::remove_file(root.join("models/chair.glb")).unwrap();
        std::fs::remove_file(root.join("scripts/Hop.hor")).unwrap();
        assert!(look(&mut view).redraw);
        assert_eq!(shown(&view), ["project.hor", "Main.scene.hor"]);
        assert!(view.scripts.is_empty() && view.behaviours.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Git and every text editor write the files beside a model, and the scene goes on with what they say.
    #[test]
    fn a_rig_file_written_outside_cooks_its_model_again() {
        let root = std::env::temp_dir().join(format!("hex-rig-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("models")).unwrap();
        std::fs::write(root.join("project.hor"), "project {\n}\n").unwrap();
        std::fs::write(root.join("models/figure.glb"), include_bytes!("engine/character/figure.glb")).unwrap();
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        let library = view.library_3d(&root);
        library.models.borrow_mut().need(horizon::render3d::GpuLayer(1), vec!["models/figure.glb".into()]);
        // The rig of the model, once it is cooked and another one than `before`.
        let cooked = |before: Option<&std::sync::Arc<horizon::render3d::nanite::mesh3d::rig::Rig>>| {
            let end = std::time::Instant::now() + Duration::from_secs(30);
            loop {
                let mut models = library.models.borrow_mut();
                models.poll(&mut Vec::new());
                let rig = models.rig("models/figure.glb");
                if let Some(rig) = rig.filter(|rig| before.is_none_or(|before| !std::sync::Arc::ptr_eq(before, rig))) {
                    return rig;
                }
                drop(models);
                assert!(std::time::Instant::now() < end, "not cooked, with one before: {}", before.is_some());
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let first = cooked(None);
        look(&mut view);
        std::fs::write(root.join("models/figure.rig.hor"), "let rig = { ragdoll: { colliders: { head: { radius: 0.2 } } } };").unwrap();
        let news = look(&mut view);
        assert_eq!(news.assets, ["models/figure.rig.hor"], "a game that runs hears of it");
        cooked(Some(&first));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn play_starts_the_scene_that_is_open_and_names_the_first_one() {
        let root = std::env::temp_dir().join(format!("hex-plays-open-{}", std::process::id()));
        std::fs::create_dir_all(root.join("scenes")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        write("project.hor", "project {\n    entry_scene: \"scenes/Main.scene.hor\",\n}\n");
        for name in ["Attic", "Main"] {
            write(&format!("scenes/{name}.scene.hor"), "scene 3d\nentity A {\n}\n");
        }
        write("lamp.prefab.hor", "prefab 3d\nentity Lamp {\n}\n");
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        let plays = |view: &EngineWorkspaceView| (view.open_scene(), view.play_first_label());
        assert_eq!(plays(&view), (Some("scenes/Main.scene.hor".into()), None), "the first scene opens first");
        view.load(root.join("scenes").join("Attic.scene.hor"));
        assert_eq!(plays(&view), (Some("scenes/Attic.scene.hor".into()), Some("Play Main".into())));
        view.load(root.join("lamp.prefab.hor"));
        assert_eq!(plays(&view), (None, None), "Play with a prefab open is the game from its start");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_jump_arc_follows_a_saved_default() {
        let root = std::env::temp_dir().join(format!("hex-arc-default-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for folder in ["scripts", "scenes", "prefabs"] {
            std::fs::create_dir_all(root.join(folder)).expect("a project folder");
        }
        let script = root.join("scripts/Hop.hor");
        std::fs::write(&script, hop(300)).expect("a script");
        std::fs::write(
            root.join("prefabs/frog.prefab.hor"),
            "prefab 2d\nentity Frog {\n  Hop hop {\n  }\n}\n",
        )
        .expect("a prefab");
        std::fs::write(
            root.join("scenes/Main.scene.hor"),
            "scene 2d\nentity One : prefabs.frog {\n  position: (0, 0)\n}\n",
        )
        .expect("a scene");

        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        view.selected = Some(0);
        assert_eq!(view.tunables(0).jump, Some(300.0));
        let low = view.predicted_arc().expect("an arc");

        std::fs::write(&script, hop(500)).expect("the new default");
        view.script_saved(&script, &hop(500));
        assert_eq!(view.tunables(0).jump, Some(500.0));
        let high = view.predicted_arc().expect("an arc");
        let top = |arc: &[glam::Vec2]| arc.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!(top(&high) > top(&low));
        assert_eq!(view.scripts.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
