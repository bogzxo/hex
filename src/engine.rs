//! Retained editor for Horizon scene and prefab documents.

mod add_menu;
#[cfg(test)]
mod add_tests;
mod anim_editor;
pub(crate) mod asked;
mod assets_dock;
pub(crate) mod bar;
mod beside;
mod biomes3d;
mod children;
mod clips;
mod color_value;
mod conditions;
mod copying;
mod curve_popover;
mod dock;
mod document;
mod environment3d;
mod file_editor;
mod blockout;
mod block_mesh;
mod building_art;
pub(crate) mod breaking;
pub(crate) mod cutting;
pub(crate) mod ruining;
pub(crate) mod character;
mod gizmos;
mod gizmos3d;
mod grass3d;
mod ground3d;
mod landscape_brush;
mod growth_paint;
mod hair3d;
mod grounds3d;
mod person;
mod prefab_picture;
mod model_sets;
mod models;
pub(crate) mod incoming;
mod inspector;
mod ahead;
mod cells;
mod library3d;
pub(crate) use copying::ASK as PASTE;
pub(crate) use grass3d::MapAsked;
pub(crate) use library3d::Shelf;
pub(crate) mod listing;
mod marker_checks;
pub(crate) mod marker_kinds;
mod marker_list;
mod markers3d;
mod lands;
mod masks;
mod material3d;
mod menus;
pub(crate) mod morph;
pub(crate) mod moved;
mod nature_set;
mod nothing;
mod particles3d;
mod pipeline;
mod plates;
mod play;
pub(crate) use person::PersonAt;
pub(crate) use play::movement_override;
pub(crate) use saves::{CHANGED_MEANWHILE, LANDSCAPE_PAINTING, SaveAnswer, SaveNews};
pub(crate) use growth_paint::GrowthConflict;
mod prefabs;
mod presets3d;
mod project_names;
pub(crate) mod publish;
mod path3d;
mod floor_plan;
mod ways;
mod rig3d;
pub(crate) mod runtime;
mod saves;
mod scene_change;
mod schema3d;
mod scene_tree;
mod sculpt3d;
mod selection;
mod side3d;
pub(crate) mod side_preview;
mod snap3d;
pub(crate) mod states;
mod tags;
pub(crate) mod thumbs;
mod together;
mod tools;
mod tree_pane;
mod trails;
mod typing;
mod values;
mod viewport;
mod viewport3d;
mod world3d;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use glam::Vec2;
use horizon_core::diagnostics::SlowRender;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Draw2D, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_ui::accessibility::{AccessNode, Role};
use horizon_ui::{Action, ContextMenuEntry, Cursor, EventCtx, Paint, Widget};

use assets_dock::{AssetsDock, Category, Tab};
use color_value::Picking;
use curve_popover::Popover;
use document::{COMPONENTS, Document, Transform, Write, quoted, unquote, vector};
use gizmos::{Handle, Pull, Tool};
use inspector::{Inspector, Kind, Property};
use listing::{Lister, Listing};
use play::PlayState;
use children::Children;
use selection::AlongFlat;
use thumbs::ThumbCache;
use together::Bases;
use typing::{Editor, Typed};
use viewport::{Ghost, Overlay, Viewport};

use crate::workspace::paths::{is_gone, may_pass};

/// The smallest an entity can be on screen for the travelling picture to land on it.
const ICON_MIN: f32 = 16.0;

const DETAIL_HINT: &str = "How fine the 3D view is: pixel error, triangle budget and distance of full detail";
/// The height of the line with the time below a 2D scene, and what is free above it.
const TIME_LINE: f32 = 42.0;
const PIPELINE_HINT: &str = "Render settings: lighting, path tracing, bloom. The preview updates.";
/// How often the files of the open documents are looked at.
const LOOK_AT_FILES: Duration = Duration::from_secs(1);

/// The height of a line in the lists here. A notch of the wheel moves three of them.
const ROW: f32 = 24.0;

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
    Tool(Tool),
    Split(usize),
    AddEntity,
    SelectionSets,
    SelectionSet(usize),
    /// Only says something at the pointer.
    Note,
    Create(Option<String>),
    /// A button over the 3D view.
    View3D(viewport3d::Chip),
    /// An entry of the menu "Arrange" of the 3D view.
    Arrange(viewport3d::Arrange),
    /// An entry of a list of the panel for scattering.
    Scatter(viewport3d::Offers, String),
    Replace(String),
    ManageSet(String),
    RenameSet(String),
    ConfirmDeleteSet(String),
    DeleteSet(String),
    /// The icon of an entity in the 3D view.
    Mark(usize),
    /// Puts down markers, of the kind with this name or of the last one.
    PlaceMarks,
    PlaceKind(String),
    NewKind,
    /// The time of the running game, below a 2D scene.
    Timeline,

    // The bar, the tabs of the files and the plates over the viewport: `press_bar`.
    Toolbar(&'static str),
    SceneMenu,
    Scene(usize),
    /// The states of the running game that can be loaded.
    StatesMenu,
    State(usize, states::StateDo),
    /// What else can be done with the game, beside Play.
    PlayMenu,
    FileTab(PathBuf),
    CloseFile(PathBuf),
    /// Closes a file, with `true` after its changes are written.
    CloseNow(PathBuf, bool),
    OpenSample(&'static str),
    PipelineMenu,
    /// The render preset with this word.
    Preset(&'static str),
    NewFile { prefab: bool, solid: bool },
    /// The file of a document that can't be read, in the text editor.
    OpenAsText(PathBuf),

    // The values at the right: `press_value`.
    /// Searches the values at the right, by their names.
    FindValues,
    EndFindValues,
    OpenPrefab,
    ApplyPrefab,
    RevertPrefab,
    /// The rig of a model, by its path in the project.
    EditRig(String),
    /// The scene of an area, by its path in the project.
    OpenArea(String),
    /// A line of a file of the project, the first one being 1.
    Source(String, u32),
    AddComponent,
    Component(String),
    FoldComponent(usize),
    /// A group of fields, by the kind of its component and its name.
    FoldGroup(Rc<str>),
    RemoveComponent(usize),
    Property(Property),
    Choice(Property, String),
    /// A point of a curve, 0 or 1.
    Popover(usize),
    PopoverBody,
    PopoverClose,
    PopoverPreset(usize),
    PopoverText,
    /// A tag in the list of all of them, and how many of the chosen have it.
    Tag(String, tags::Has),
    /// One that the project doesn't have yet.
    NewTag(String),
    /// Takes a tag from all that are chosen.
    TakeTag(String),
    ManageTags,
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
        let value = document::vector3(input).ok_or("Expected three numbers, for example (0, 1, 0)")?;
        match key {
            "position" => place.position = value,
            "rotation" => place.rotation = value,
            "scale" => place.scale = value,
            _ => return Err("Not a field of a 3D transform".into()),
        }
        return Ok(Write::Place(place));
    }
    let mut transform = doc.entities[id].transform(&doc.source);
    if key == "rotation" {
        let degrees = document::measure(input).filter(|(_, unit)| matches!(*unit, "" | "deg"));
        transform.rotation = degrees.ok_or("Expected an angle, for example 90deg")?.0;
    } else if key == "origin" {
        transform.pivot = document::pivot_of(input).ok_or("Expected an origin, for example center")?;
    } else {
        let vector = vector(input).ok_or("Expected two numbers, for example (0, 1)")?;
        match key {
            "position" => transform.position = vector,
            "scale" => transform.scale = vector,
            "size" => transform.size = vector.max(Vec2::ONE),
            _ => return Err("Unknown transform field".into()),
        }
    }
    Ok(Write::Transform(transform))
}

fn label(canvas: &mut impl Draw2D, font: &Font, value: &str, x: f32, y: f32, ink: Color) {
    canvas.text(font, value, Vec2::new(x, y), 13.0, ink);
}

fn pill(ctx: &mut Paint<'_>, rect: Rect, text: &str, active: bool) {
    let t = ctx.theme;
    // A chosen pill is filled neutrally: the accent is for the one thing to do.
    let fill = if active {
        t.text.with_alpha(0.12)
    } else {
        t.filled()
    };
    ctx.canvas.rounded_rect(rect, 5.0, fill);
    if active {
        ctx.canvas.stroke_rect(rect, 5.0, 1.0, t.line());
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
    /// A toggle that is on, filled neutrally.
    On,
    /// It can't be used now.
    Off,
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
            Some(if hovered { t.hover } else { t.filled() }),
            Some(t.line()),
            t.text,
        ),
        Button::Plain => (hovered.then_some(t.hover), Some(t.line()), t.text),
        Button::On => (
            Some(t.text.with_alpha(0.12)),
            Some(t.line()),
            t.text,
        ),
        Button::Off => (None, Some(t.line()), t.text.with_alpha(0.45)),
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

/// A scene at which nobody works at the moment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StillScene {
    /// Changes with everything that is seen of it.
    pub seen: u64,
    /// Where it is in the window.
    pub area: Rect,
    /// Nothing in it is chosen, so there is no outline.
    pub is_clear: bool,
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
    ToolNumber(u8),
    CutName(usize),
    TerrainMap(sculpt3d::height_maps::Field),
    /// Which values the Inspector or the tab Environment shows.
    Values,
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
    /// What a new preset of the environment is called.
    Preset,
    SelectionSet,
    RenameSet(String),
    SavedView(usize),
}

struct Pictures {
    document: PathBuf,
    revision: u64,
    entities: Rc<[Option<Rc<Path>>]>,
}

#[derive(Clone)]
enum Popup {
    Scenes,
    Pipeline,
    Play,
    States,
    /// What becomes of the changes of a file that is to be closed.
    Closing(PathBuf),
    Create,
    Characters,
    Components,
    Options(Property, Vec<(String, String)>),
    Prefabs,
    /// What is drawn over a 2D scene.
    Overlays,
    /// What the 3D view can show in place of the finished picture, how fine it is, the light in it, and where it looks from.
    Views,
    Qualities,
    Lights,
    Cameras,
    ManageViews(viewport3d::ViewMenu),
    MoreTools,
    MoreLooks,
    /// What can be done with all that is chosen in the 3D view.
    Arrange,
    Replace(Rc<[String]>),
    SelectionSets,
    ManageSets(viewport3d::SetMenu),
    /// The tags of the project, for the field that they are in.
    Tags(Property, Vec<String>),
    /// The kinds of markers.
    Kinds,
    /// What the panel for scattering offers, each with what it is called in a recipe.
    Scatter(viewport3d::Offers, Rc<[(String, String)]>),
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
            Self::Play | Self::States => Some(Hit::PlayMenu),
            Self::Closing(path) => Some(Hit::FileTab(path.clone())),
            Self::Pipeline => Some(Hit::PipelineMenu),
            Self::Overlays => Some(Hit::Toolbar("overlays")),
            Self::Views => Some(Hit::View3D(viewport3d::Chip::Views)),
            Self::Qualities => Some(Hit::View3D(viewport3d::Chip::Qualities)),
            Self::Lights => Some(Hit::View3D(viewport3d::Chip::Lights)),
            Self::Cameras | Self::ManageViews(_) => Some(Hit::View3D(viewport3d::Chip::Cameras)),
            Self::MoreTools => Some(Hit::View3D(viewport3d::Chip::MoreTools)),
            Self::MoreLooks => Some(Hit::View3D(viewport3d::Chip::MoreLooks)),
            Self::Arrange | Self::Replace(_) => Some(Hit::Arrange(viewport3d::Arrange::Menu)),
            Self::SelectionSets | Self::ManageSets(_) => Some(Hit::SelectionSets),
            Self::Create => Some(Hit::AddEntity),
            Self::Components => Some(Hit::AddComponent),
            Self::Options(property, _) | Self::Tags(property, _) => Some(Hit::Property(property.clone())),
            Self::Kinds => Some(Hit::PlaceMarks),
            Self::Scatter(offers, _) => Some(EngineWorkspaceView::opener(*offers)),
            Self::Prefabs | Self::Characters => None,
        }
    }
}

enum Drag {
    Split(usize),
    Pan {
        point: Vec2,
        pan: Vec2,
    },
    /// A file of the project, from its card in the dock.
    Asset(usize),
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
        part: usize,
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
    /// The scripts that were written with their texts, and those that are gone without one.
    pub scripts: Vec<(PathBuf, Option<String>)>,
    pub moved: Vec<moved::Moved>,
    /// Models, pictures, sounds, tile maps and prefabs that were written, came or went, as the game names them.
    pub assets: Vec<String>,
}

pub(crate) struct EngineWorkspaceView {
    told: bar::Told,
    copied: copying::Copied,
    /// The open files as their tabs stand.
    order: RefCell<Vec<PathBuf>>,
    root: Option<PathBuf>,
    document: Option<Document>,
    open_documents: HashMap<PathBuf, Document>,
    scenes: Vec<PathBuf>,
    selected: Option<usize>,
    /// What is chosen beside it, and how many entities the document had then.
    also: (Vec<usize>, usize),
    children: Children,
    /// When the files of the images in the tree were looked at last.
    looked_at: Instant,
    viewport: Viewport,
    view3d: viewport3d::Held,
    /// Those of files that are no scenes. One of them may be in front of the document.
    editors: file_editor::FileEditors,
    /// The models of the project, for everything that shows them. Empty until something does.
    library3d: Shelf,
    inspector: Inspector,
    /// What of the open scene a game loads near the camera.
    cells: cells::Cells,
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
    /// The entry of the open list that the keys are at.
    menu_at: Cell<Option<usize>>,
    /// The list itself.
    menu_list: RefCell<Option<horizon_ui::menus::PickList>>,
    /// Where the text that is typed was drawn.
    typed: Cell<Option<Typed>>,
    click: Option<(Hit, f64)>,
    space: bool,
    eject: bool,
    pub(crate) running: bool,
    install_characters: bool,
    woman_module: Option<PathBuf>,
    woman_installed_for_menu: Cell<Option<bool>>,
    pub(crate) paused: bool,
    pub(crate) frame_ms: f32,
    /// What is wrong with the scripts that the running game was sent last, with a few words on what it runs now.
    pub(crate) refused: Option<(&'static str, crate::bridge::DiagnosticItem)>,
    /// The program changed something here since the last tick, which asks for the frame that shows it.
    is_behind: bool,
    play_document: Option<Document>,
    play_keep: bool,
    /// The scene that runs, as the preview was last told of it.
    live: Option<Document>,
    /// The open prefab, as the preview was last told of it, and the names that lead to its copies in the scene that runs.
    copies: Option<(Document, Vec<Vec<String>>)>,
    /// The scene the running game went to, when it isn't the open one.
    elsewhere: Option<String>,
    /// Documents that a busy disk is still writing.
    saves: saves::Saves,
    cut_trash: Option<std::sync::mpsc::Receiver<viewport3d::CutTrashResult>>,
    /// When the files of the open documents were looked at last, and as what.
    files_seen: (Option<Instant>, HashMap<PathBuf, (Option<SystemTime>, u64)>),
    /// A file was missing or couldn't be read at the last look, so there has to be another one.
    files_unsure: bool,
    /// The last document that was chosen, if it can't be read.
    unread: Option<Unread>,
    /// The scene the project says the game starts with.
    first_scene: Option<PathBuf>,
    /// Whether `project.hor` couldn't be read for it.
    first_scene_unread: bool,
    /// Whether the folder is trusted, so that its models may be cooked before a scene shows them.
    is_trusted: bool,
    /// Notices what other programs do in the folder of the project.
    lister: Lister,
    /// Files from outside the project that are being copied into it.
    incoming: Vec<incoming::Incoming>,
    files_to_open: Vec<(PathBuf, Option<(usize, usize)>)>,
    /// A height map that the person is to be asked for.
    asks_map: Option<MapAsked>,
    last_height_range: [f32; 2],
    scripts: Vec<(Rc<document::Script>, PathBuf)>,
    behaviours: HashMap<String, (PathBuf, (usize, usize))>,
    prefab_target: Option<Option<usize>>,
    /// The directory the references of the open document start from.
    project: Option<PathBuf>,
    thumbs: Rc<ThumbCache>,
    /// The pictures of the scene tree's rows, for a document and its revision.
    pictures: RefCell<Option<Pictures>>,
    /// Where each prefab reference of the tree leads, until the files are listed again.
    located: RefCell<HashMap<String, Option<Rc<Path>>>>,
    popover: Option<Popover>,
    /// The color that somebody chooses for a field in the card beside it.
    picking: Option<Picking>,
    /// What a dragged asset would look like, for as long as it is dragged over.
    ghost: Option<Ghost>,
    /// Where an `Alt` click waits for the running game's answer.
    pending_pick: Option<(Rect, Vec2)>,
    play: PlayState,
    /// Where the view was last painted.
    view_area: Cell<Rect>,
    /// How much of its lower edge is taken by what stands there, so that a word over the scene goes above it.
    foot: Cell<f32>,
    /// The plates with buttons over the viewport, for a screen reader.
    toolbars: RefCell<Vec<AccessNode>>,
    /// All else that lies over a 3D scene. It is empty while none is on show.
    over_scene: RefCell<viewport3d::OverScene>,
    /// Whether `Shift` was held for the click being handled.
    shift: bool,
    /// The same of `Ctrl`, or `Cmd` on a Mac.
    primary: bool,
    /// What the files of the project call their tags, kinds of markers and fields.
    names: project_names::ProjectNames,
    marks: markers3d::Held,
    list: marker_list::MarkerList,
    checks: marker_checks::Checks,
    /// The card with a kind of marker, which the program has open beside the list.
    kind: marker_kinds::KindSlot,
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
    /// Shows the models that others in its window show too, so that none of them is cooked twice.
    pub(crate) fn with_models(mut self, shelf: Shelf) -> Self {
        self.library3d = shelf;
        self
    }

    pub(crate) fn new() -> Self {
        let thumbs = Rc::new(ThumbCache::default());
        Self {
            told: bar::Told::default(),
            order: RefCell::default(),
            root: None,
            document: None,
            open_documents: HashMap::new(),
            scenes: Vec::new(),
            selected: None,
            also: Default::default(),
            children: Children::new(&thumbs),
            looked_at: Instant::now(),
            viewport: Viewport::default(),
            view3d: Default::default(),
            editors: Default::default(),
            library3d: Default::default(),
            inspector: Inspector::default(),
            cells: cells::Cells::default(),
            widths: [252.0, 352.0, 216.0],
            hits: RefCell::new(Vec::new()),
            context: Cell::new(None),
            context_property: RefCell::new(None),
            popup: None,
            edit: None,
            drag: None,
            hover: None,
            popup_area: Cell::default(),
            menu_at: Cell::default(),
            menu_list: RefCell::default(),
            typed: Cell::default(),
            click: None,
            space: false,
            eject: false,
            running: false,
            install_characters: false,
            woman_module: character::woman::folder(),
            woman_installed_for_menu: Cell::new(None),
            paused: false,
            frame_ms: 0.0,
            refused: None,
            is_behind: false,
            play_document: None,
            saves: saves::Saves::default(),
            cut_trash: None,
            files_seen: Default::default(),
            files_unsure: false,
            unread: None,
            first_scene: None,
            first_scene_unread: false,
            is_trusted: false,
            lister: Lister::alone(),
            play_keep: false,
            live: None,
            copies: None,
            elsewhere: None,
            files_to_open: Vec::new(),
            asks_map: None,
            last_height_range: [0.0, 50.0],
            incoming: Vec::new(),
            scripts: Vec::new(),
            behaviours: HashMap::new(),
            prefab_target: None,
            project: None,
            thumbs,
            pictures: RefCell::new(None),
            located: RefCell::new(HashMap::new()),
            popover: None,
            copied: copying::Copied::default(),
            picking: None,
            ghost: None,
            pending_pick: None,
            play: PlayState::default(),
            view_area: Cell::new(Rect::ZERO),
            foot: Cell::new(TIME_LINE),
            toolbars: RefCell::default(),
            over_scene: RefCell::default(),
            shift: false,
            primary: false,
            names: Default::default(),
            marks: Default::default(),
            list: Default::default(),
            checks: Default::default(),
            kind: Default::default(),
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
        // The files of a project wait behind another one. Without any, only what isn't saved stays.
        if self.root.is_none() {
            let _ = self.finish_saves();
            self.open_documents.retain(|_, document| document.dirty());
            self.editors.close_saved();
        }
        self.selected = None;
        self.children.tree.get_mut().begin_anew();
        self.inspector = Inspector::default();
        self.viewport.reset_assets();
        self.play_document = None;
        (self.names, self.list, self.checks) = Default::default();
        self.end_kind();
        self.goes_to = None;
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
        // Until somebody says so of this one.
        self.is_trusted = false;
    }

    /// Nothing of a folder is worked on by itself before somebody trusts it.
    pub(crate) fn set_trusted(&mut self, is_trusted: bool) {
        if std::mem::replace(&mut self.is_trusted, is_trusted) != is_trusted {
            self.cook_ahead();
        }
    }

    #[cfg(test)]
    pub(in crate::engine) fn cells_planned(&self) -> bool {
        self.cells.planned().is_some()
    }

    fn refresh_files(&mut self) {
        let _slow = SlowRender::scope("the files of a project", "list");
        let listing = self.root.as_deref().map(|root| Listing::since(self.lister.known(), root)).unwrap_or_default();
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
        self.cells.files_changed();
        let scripts: Vec<PathBuf> = self
            .files()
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
        let dock = self.children.dock.get_mut();
        let selected = dock.selected.and_then(|index| dock.files.get(index)).cloned();
        dock.selected = selected.and_then(|file| files.iter().position(|other| *other == file));
        dock.set_files(self.root.as_deref(), files);
        self.names.forget();
        self.forget_pictures();
        self.scenes = self
            .files()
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
        if self.first_scene_unread {
            self.read_first_scene();
        }
        let Some((now, changes)) = self.lister.poll(&root) else { return FolderNews::default() };
        // The open documents may be among them, so their files are looked at right after this.
        self.files_seen.0 = None;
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
            self.cells.files_changed();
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
        let growth: Vec<_> = others.iter().filter(|path| growth_paint::is_growth_file(path)).cloned().collect();
        self.growth_files_changed(&growth);
        let mut parts = of(&[Category::Prefabs, Category::Scenes]);
        // The scene that is open is known already as it was saved.
        parts.retain(|path| self.document.as_ref().is_none_or(|document| document.path != *path));
        self.scene_files_changed_3d(&parts, changes.manifest);
        self.viewport.assets_changed();
        if !of(&[Category::Models, Category::Sprites, Category::Scenes, Category::Prefabs]).is_empty() {
            self.cook_ahead();
        }
        let mut scripts = Vec::new();
        let manifest = root.join("project.hor");
        for path in of(&[Category::Scripts]).into_iter().filter(|path| *path != manifest) {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    self.script_saved(&path, &text);
                    scripts.push((path, Some(text)));
                }
                // An empty one declares nothing.
                Err(_) if changes.gone.contains(&path) => {
                    self.script_saved(&path, "");
                    scripts.push((path, None));
                }
                Err(_) => {}
            }
        }
        let mut assets = of(&[Category::Models, Category::Sprites, Category::Audio, Category::Tilemaps, Category::Prefabs, Category::Environments, Category::Materials, Category::Garments]);
        assets.extend(beside);
        assets.extend(growth);
        let inside = |path: PathBuf| Some(path.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/"));
        FolderNews { redraw: true, scripts, assets: assets.into_iter().filter_map(inside).collect(), moved: changes.renamed }
    }

    /// Paint sidecars are cooked by the 3D library, and open scenes may still hold their last saved snapshot.
    fn growth_files_changed(&mut self, files: &[PathBuf]) {
        if files.is_empty() {
            return;
        }
        if let Some(library) = self.library3d.there() {
            library.growth_files_changed(files);
        }
        let docs = self.document.iter_mut().chain(&mut self.play_document).chain(&mut self.live);
        for document in docs.chain(self.open_documents.values_mut()) {
            if document.growth.files_changed(files, &document.source) {
                self.saves.ask_growth_change(document, None, false);
            }
        }
    }

    /// Goes along with files that have another name now: the open documents among them, and those that name them and have
    /// unsaved changes. Gives the latter, whose files are left as they are.
    pub(crate) fn take_names(&mut self, names: &moved::Names) -> Vec<PathBuf> {
        let Some(root) = self.root.clone() else { return Vec::new() };
        let _ = self.finish_saves();
        let others = std::mem::take(&mut self.open_documents);
        self.open_documents = others.into_iter().map(|(path, document)| (names.of(&root, &path).unwrap_or(path), document)).collect();
        let shown = self.document.iter_mut().chain(&mut self.play_document).chain(&mut self.live);
        for document in shown.chain(self.open_documents.values_mut()) {
            if let Some(new) = names.of(&root, &document.path) {
                document.rename_scene(new);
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
        self.first_scene_unread = false;
        let Some(root) = self.root.as_deref() else {
            self.first_scene = None;
            return;
        };
        match publish::read_entry_scene(root) {
            Ok(scene) => self.first_scene = scene.map(|scene| root.join(scene)),
            // The one of this project stays until its file can be read again.
            Err(why) if may_pass(&why) => {
                self.first_scene_unread = true;
                self.first_scene.take_if(|scene| !scene.starts_with(root));
            }
            Err(_) => self.first_scene = None,
        }
    }

    /// The scene the game starts with and its place in the list of scenes, while it is there.
    fn first_scene_listed(&self) -> Option<(usize, &Path)> {
        let first = self.first_scene.as_deref()?;
        Some((self.scenes.iter().position(|scene| scene == first)?, first))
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

    /// Whether the Assets panel has a file with this name.
    #[cfg(test)]
    pub(crate) fn lists_file(&self, name: &str) -> bool {
        self.files().iter().any(|path| path.ends_with(name))
    }

    /// The text of the open scene.
    #[cfg(test)]
    pub(crate) fn document_text(&self) -> Option<&str> {
        self.document.as_ref().map(|document| document.source.as_str())
    }

    /// When [`Self::follow_files`] has to look again although nothing in the folder changes any more.
    pub(crate) fn files_delay(&self) -> Option<Duration> {
        self.files_unsure.then_some(LOOK_AT_FILES)
    }

    /// Nobody sees the workspace, so the folder of the project isn't looked at until [`Self::follow_folder`] is called again.
    pub(crate) fn leave_folder(&mut self) {
        self.lister.leave();
    }

    /// Whether the folder of the project is looked at now and then.
    pub(crate) fn follows_folder(&self) -> bool {
        self.lister.is_at_work()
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
        self.is_behind = true;
        if matches!(Category::path(path), Some(Category::Environments | Category::Materials | Category::Garments | Category::Outfits)) {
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
        self.cells.files_changed();
        self.play.forget();
    }

    pub(crate) fn push_console(&mut self, text: String, stderr: bool) {
        self.dock().push(&text, stderr);
    }
    /// Adds to the last line of the game, and ends it.
    pub(crate) fn grow_console(&mut self, text: &str, stderr: bool, ends: bool) {
        self.dock().grow(text, stderr, ends);
    }
    pub(crate) fn drain_open(&mut self) -> Vec<(PathBuf, Option<(usize, usize)>)> {
        std::mem::take(&mut self.files_to_open)
    }

    pub(crate) fn set_runtime(&mut self, running: bool, paused: bool) {
        if running && !self.running {
            self.end_range(false);
            if let Some(view) = self.view3d.get_mut().as_mut() {
                view.forget_fall();
                view.pause_navigation();
                if view.scene.clear_isolation().is_some() {
                    view.scene.read_again();
                }
            }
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
            (self.live, self.copies) = (None, None);
            self.eject = false;
            self.children.tree.get_mut().show_local();
            self.children.tree.get_mut().set_remote(Vec::new());
            self.dock().forget_times();
        }
        self.running = running;
        self.paused = paused;
    }

    /// From here on edits of the open document go to the preview, when it runs `scene`.
    pub(crate) fn follow_scene(&mut self, scene: &std::path::Path) {
        self.live = self.document.as_ref().filter(|document| same_file(&document.path, scene)).cloned();
        self.copies = self.copies_in(scene);
        let inside = self.root.as_deref().and_then(|root| scene.strip_prefix(root).ok()).unwrap_or(scene);
        self.elsewhere = self.live.is_none().then(|| inside.to_string_lossy().replace('\\', "/"));
    }

    /// The open prefab as the game has read it, and the names that lead to its copies in `scene`. `None` without any.
    fn copies_in(&self, scene: &std::path::Path) -> Option<(Document, Vec<Vec<String>>)> {
        let (root, document) = (self.root.as_deref()?, self.document.as_ref()?);
        if same_file(&document.path, scene) {
            return None;
        }
        let running = Document::load(scene).ok()?;
        let is_open = |base: &str| prefabs::locate(root, base).is_ok_and(|path| same_file(&path, &document.path));
        let names = pipeline::numbered_paths(&running).into_iter().zip(&running.entities);
        let copies: Vec<_> = names.filter(|(_, entity)| entity.base.as_deref().is_some_and(is_open)).map(|(names, _)| names).collect();
        let read = Document::load(&document.path).ok()?;
        (!copies.is_empty()).then_some((read, copies))
    }

    /// The names that lead to what is chosen, which stay when the text around it is another one.
    fn chosen_paths(&self) -> Vec<Vec<String>> {
        let Some(document) = &self.document else { return Vec::new() };
        let mut names = pipeline::numbered_paths(document);
        let also = self.also.0.iter().copied();
        let ids = self.selected.into_iter().chain(also).filter(|id| *id < names.len());
        ids.collect::<Vec<_>>().into_iter().map(|id| std::mem::take(&mut names[id])).collect()
    }

    /// The document on show got another text that nobody typed here. What was `chosen` stays so, if it is still there.
    fn has_other_text(&mut self, chosen: &[Vec<String>]) {
        let Some(document) = &self.document else { return };
        let names = pipeline::numbered_paths(document);
        let mut found = chosen.iter().filter_map(|name| names.iter().position(|other| other == name));
        self.selected = found.next();
        self.also.0 = found.collect();
        self.popover = None;
        self.forget_pictures();
        self.result(Ok(()));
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
        self.files_unsure = false;
        for path in open {
            // Until its save is through, the file has a text of Hex that the document doesn't count as its own yet.
            if self.saves.is_writing(path) {
                self.files_unsure = true;
                continue;
            }
            let stamp = match std::fs::metadata(path) {
                Ok(file) => (file.modified().ok(), file.len()),
                Err(why) if is_gone(&why) => (None, 0),
                Err(_) => {
                    self.files_unsure = true;
                    continue;
                }
            };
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
                } else {
                    self.files_unsure = true;
                }
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                self.files_unsure = true;
                continue;
            };
            self.files_seen.1.insert(path.clone(), stamp);
            let shown = self.document.as_ref().is_some_and(|document| document.path == path);
            let chosen = if shown { self.chosen_paths() } else { Vec::new() };
            // What a stopped game leaves behind is the scene as its file has it.
            let kept = self.play_document.as_mut().filter(|document| document.path == path);
            let waits = kept.map(|kept| kept.follow_file(text.clone()).is_err() && kept.dirty());
            let document = if shown { self.document.as_mut() } else { self.open_documents.get_mut(&path) };
            let Some(document) = document else { continue };
            document.works_for(self.saves.request_of(&path, &text));
            let followed = document.follow_file(text);
            document.works_for(None);
            match followed {
                Ok(false) => {}
                Ok(true) if shown => {
                    self.has_other_text(&chosen);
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
        if let (Some((told, copies)), Some(doc)) = (&mut self.copies, &self.document) {
            if !self.running || told.source == doc.source || told.path != doc.path {
                return Vec::new();
            }
            let inspector = &self.inspector;
            let edits = pipeline::live_edits(told, doc, &|script, field, given| inspector.script_default(script, field, given));
            told.clone_from(doc);
            return pipeline::in_copies(&edits, copies);
        }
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
        let mut edits = pipeline::live_edits(live, doc, &|script, field, given| inspector.script_default(script, field, given));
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
        self.children.tree.get_mut().set_remote(Vec::new());
        // The game read the file, which may be behind the document. The next look sends what differs.
        self.live = if is_open { Document::load(&path).ok() } else { None };
        self.copies = self.copies_in(&path);
        self.elsewhere = (!is_open).then(|| scene.to_owned());
        self.push_console(format!("Scene changed to {scene}"), false);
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
            self.children.tree.get_mut().set_remote(rows);
        }
        if let Some(metrics) = sample.metrics {
            self.dock().tell_metrics(metrics);
        }
        if sample.worker_count.is_some() || sample.worker_tasks.is_some() {
            self.dock().tell_workers(sample.worker_count, sample.worker_tasks);
        }
        for (message, stderr) in sample.logs {
            // A drag that the preview cannot follow says so once.
            if stderr && self.dock().log().lines().next_back().is_some_and(|line| line.says == message) {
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

    /// The scene as it stands, to take an image of it. None while a part of it is on its way or somebody is at work in it.
    pub(crate) fn stands_still(&self) -> Option<StillScene> {
        let document = self.document.as_ref()?;
        let is_busy = self.editors.is_in_front() || self.popup.is_some() || self.edit.is_some() || self.drag.is_some() || self.running;
        let glides = (self.viewport.zoom - self.viewport.zoom_goal).abs() > f32::EPSILON;
        if is_busy || glides || self.is_loading_3d() {
            return None;
        }
        let mut seen = DefaultHasher::new();
        (&document.path, document.revision()).hash(&mut seen);
        let mut place = vec![self.viewport.pan.x, self.viewport.pan.y, self.viewport.zoom];
        if self.is_3d() {
            let held = self.view3d.borrow();
            let eye = &held.as_ref()?.stage.camera;
            if eye.is_moving() {
                return None;
            }
            place.extend([eye.position.x, eye.position.y, eye.position.z, eye.angles.x, eye.angles.y]);
        }
        place.iter().for_each(|number| number.to_bits().hash(&mut seen));
        Some(StillScene { seen: seen.finish(), area: self.view_area.get(), is_clear: self.selected.is_none() })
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
        self.is_behind = true;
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
        let _slow = SlowRender::scope("a scene file", "open");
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
                self.children.tree.get_mut().begin_anew();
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
                self.saves.unread(&path, format!("Can't open {name}: {error}"));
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
        let pending = self.shape_saving_path();
        current
            .into_iter()
            .chain(self.open_documents.values())
            .filter(|document| document.dirty() || pending.as_ref() == Some(&document.path))
            .map(|document| &document.path)
            .chain(&self.editors.unsaved())
            .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
            .collect()
    }

    /// Whether there is a step back and one forward from here. `None` while neither a scene nor another file is open. The editor of
    /// another file says nothing about its steps, so both are offered then.
    pub(crate) fn steps(&self) -> Option<[bool; 2]> {
        if self.editors.is_in_front() {
            return Some([true; 2]);
        }
        self.document.as_ref().map(|document| self.steps_with_scatter(document))
    }

    pub(crate) fn history(&mut self, redo: bool) {
        // Copies whose panel is open are no step yet, and they are what somebody wants to take back.
        if self.end_array(false) || self.scatter_history(redo) || !redo && self.end_scatter(false) {
            return;
        }
        self.is_behind = true;
        if self.editors.history(redo) {
            return;
        }
        self.refresh_growth_history();
        if let Some(document) = self.document.as_ref() {
            if let Some(path) = document.changed_growth_for_step(redo) {
                if !self.saves.ask_growth_change(document, Some(path), false) {
                    self.result(Err(format!("Wait for Hex to reload {path} before using Undo or Redo.")));
                }
                return;
            }
        }
        self.remember_choice();
        // A scene that is saved goes along with the other files of its step, or its file would say something else than they.
        let is_of_several = |doc: &Document| doc.next_file_changes(redo).is_some_and(|all| !together::is_of_a_prefab(&all));
        let goes_along = self.document.as_ref().is_some_and(|doc| !doc.dirty() && is_of_several(doc));
        let said = match self.step_files(redo) {
            Ok(said) => said,
            Err(why) => return self.result(Err(why)),
        };
        if let Some(doc) = &mut self.document && let Err(why) = doc.move_history(redo) {
            return self.result(Err(why));
        }
        self.follow_scatter_history();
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
        let above = horizon_ui::look::height::BAR;
        let head = bounds.y + above;
        let hides_dock = self.editors.hide_dock();
        let bottom = if hides_dock { 0.0 } else { self.widths[2].min((bounds.height - above - 135.0).max(48.0)) };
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
                if hides_dock { Rect::default() } else { Rect::new(bounds.x, view.bottom() - 4.0, bounds.width, 8.0) },
            ],
        }
    }

    /// Whether the values at the right can be scrolled at this point, which they can't below an open menu or field.
    fn values_scroll_at(&self, bounds: Rect, point: Vec2) -> bool {
        let is_free = self.popup.is_none() && self.edit.is_none() && self.drag.is_none() && !self.editors.is_in_front();
        let side = if self.shows_environment() { &self.environment.overflow } else { &self.inspector.overflow };
        is_free && side.get() > 0.0 && self.layout(bounds).inspect.contains(point)
    }

    /// Where the pointer is, for what lights up below it. Nothing does below an open list, or while something is pulled.
    fn pointer(&self) -> Option<Vec2> {
        self.hover.filter(|_| self.popup.is_none() && self.drag.is_none())
    }

    fn hit(&self, point: Vec2) -> Option<Hit> {
        let hits = self.hits.borrow();
        let on = hits.iter().rfind(|region| region.area.contains(point)).map(|region| region.hit.clone());
        on.or_else(|| self.on_scene(point))
    }

    fn cut_list_at(&self, point: Vec2) -> bool {
        use viewport3d::{CUT_ROWS, Chip, tool_panel::Part};
        matches!(self.hit(point), Some(Hit::View3D(Chip::Tool(Part::List(CUT_ROWS) | Part::Row(CUT_ROWS, _) | Part::RowMenu(CUT_ROWS, _)))))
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
    /// Says over the running game that something is wrong with its newest scripts. A click goes to the reason.
    fn paint_refused(&self, ctx: &mut Paint<'_>, view: Rect, hits: &mut Vec<Region>) {
        let Some((text, refused)) = self.refused.as_ref().filter(|_| self.running) else { return };
        let wide = ctx.font.measure(text, 13.0).x + 33.0;
        let rect = Rect::new(view.x + plates::AWAY, view.bottom() - self.foot.get() - 24.0, wide, 24.0);
        let over = self.hover.is_some_and(|point| rect.contains(point));
        icon_button(ctx, rect, Some(("warning", "!")), text, Button::Stop, over);
        let file = refused.path.file_name().unwrap_or_default().to_string_lossy();
        let hint = format!("{file}:{}: {}. Click to open.", refused.line + 1, refused.message);
        hits.push(Region::new(rect, Hit::Toolbar("refused"), hint));
    }

    fn options(&self, popup: &Popup) -> Vec<(String, Hit)> {
        match popup {
            Popup::Scenes => {
                let mut items = vec![
                    ("New 2D Scene".into(), Hit::NewFile { prefab: false, solid: false }),
                    ("New 3D Scene".into(), Hit::NewFile { prefab: false, solid: true }),
                    ("New Prefab".into(), Hit::NewFile { prefab: true, solid: false }),
                    ("New 3D Prefab".into(), Hit::NewFile { prefab: true, solid: true }),
                ];
                items.extend(
                    self.scenes
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (self.short_path(p), Hit::Scene(i))),
                );
                items.push(heading("Sample Games"));
                let samples = crate::hidl_project::samples::SAMPLES.iter();
                items.extend(samples.map(|sample| (sample.title.to_owned(), Hit::OpenSample(sample.slug))));
                items
            }
            Popup::Play => self.play_menu(),
            Popup::Closing(path) => self.closing_menu(path),
            Popup::Pipeline => pipeline::PRESETS
                .iter()
                .map(|(name, word)| ((*name).to_owned(), Hit::Preset(word)))
                .collect(),
            Popup::Create => {
                let filter = match &self.edit {
                    Some(edit) if matches!(edit.kind, Edit::New) => edit.text().to_lowercase(),
                    _ => String::new(),
                };
                // The headings say nothing over the few that are left.
                best_first(self.all_to_add().filter(|(_, hit)| filter.is_empty() || *hit != Hit::Note), &filter)
            }
            Popup::Characters => Self::character_choices().into(),
            Popup::Components => {
                let filter = self
                    .edit
                    .as_ref()
                    .map_or("", |edit| edit.text())
                    .to_lowercase();
                let is_below = self.selected().and_then(|id| self.document.as_ref()?.entities.get(id)?.parent).is_some();
                let kinds = self.component_kinds().into_iter().filter(|kind| !is_below || kind != cells::AREA);
                let all = kinds.chain(self.scripts.iter().map(|(script, _)| script.name.clone()));
                best_first(all.map(|name| (name.clone(), Hit::Component(name))), &filter)
            }
            Popup::Options(property, choices) => {
                let filter = match &self.edit {
                    Some(edit) if matches!(edit.kind, Edit::File) => edit.text().to_lowercase(),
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
            Popup::Overlays => self.overlays().map(|(name, action, _)| (name.to_owned(), Hit::Toolbar(action))).into(),
            Popup::Views => self.view_menu(),
            Popup::Qualities => self.quality_menu(),
            Popup::Lights => self.light_menu(),
            Popup::Cameras => self.camera_menu(),
            Popup::ManageViews(menu) => self.manage_views_menu(*menu),
            Popup::MoreTools => self.more_tools_3d(),
            Popup::MoreLooks => self.more_looks_3d(),
            Popup::Arrange => self.arrange_menu(),
            Popup::Replace(files) => {
                let filter = self.edit.as_ref().map_or("", |edit| edit.text()).to_lowercase();
                let all = files.iter().map(|file| (file.clone(), Hit::Replace(file.clone())));
                best_first(all, &filter).into_iter().take(MOST_FILES).collect()
            }
            Popup::SelectionSets => self.selection_sets_menu(),
            Popup::ManageSets(menu) => self.manage_sets_menu(menu),
            Popup::Tags(_, names) => self.tag_menu(names),
            Popup::Kinds => self.kind_menu(),
            Popup::Scatter(offers, all) => {
                let filter = self.edit.as_ref().map_or("", |edit| edit.text()).to_lowercase();
                let all = all.iter().map(|(name, value)| (name.clone(), Hit::Scatter(*offers, value.clone())));
                best_first(all, &filter).into_iter().take(MOST_FILES).collect()
            }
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
            Hit::Scatter(viewport3d::Offers::Things | viewport3d::Offers::PathModels | viewport3d::Offers::AddPathModel | viewport3d::Offers::Interiors | viewport3d::Offers::Art | viewport3d::Offers::Kit, file) => Some(self.project.as_deref()?.join(file)),
            Hit::Replace(file) => Some(self.project.as_deref()?.join(file)),
            _ => None,
        }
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
        if editor.is_touched && matches!(editor.kind, Edit::Field(..) | Edit::State(_)) {
            self.take_typed();
        }
        // The reason of what wasn't taken stays in the console, and what was searched for has been found.
        let searched = |editor: &Editor| {
            use Edit::*;
            matches!(editor.kind, Values | File | Component | New | Tag | Preset)
        };
        let done = |editor: &Editor| editor.fault.is_some() || !editor.is_touched || searched(editor);
        if self.edit.as_ref().is_some_and(done) {
            self.edit = None;
        }
    }

    /// Writes what was typed where it belongs, as Enter does.
    fn take_typed(&mut self) {
        let Some(mut editor) = self.edit.take() else {
            return;
        };
        match editor.kind.clone() {
            Edit::State(name) => {
                let new = editor.text().trim().to_owned();
                self.play.renamed = (!new.is_empty() && new != name).then_some((name, new));
            }
            Edit::Field(..) if editor.differs && editor.text().is_empty() => {}
            // Who empties a number that may be open wants it open again.
            Edit::Field(id, ref property) if editor.text().trim().is_empty() && self.may_be_open(id, property) => {
                self.reset_field(property);
            }
            Edit::Field(id, ref property) => {
                let part = editor.axis.as_ref().filter(|_| !editor.text().contains(['(', ',']));
                let part = part.map(|(axis, _)| *axis);
                let value = property.unit.read(&editor.value(property.kind.axes().unwrap_or(1)));
                let numbers = editor.axis.is_some() || matches!(property.kind, Kind::Number | Kind::Bounded);
                let wrong = numbers && inspector::parts(&value).any(|part| document::measure(part).is_none());
                editor.fault = if wrong {
                    Some(format!("Not a number: {}", editor.text().trim()))
                } else {
                    self.write_part(id, property, &value, part)
                };
                // It stays open with what was typed, and says what is wrong with it.
                if editor.fault.is_some() {
                    self.edit = Some(editor);
                    return;
                }
            }
            Edit::Component => {
                let typed = !editor.text().trim().is_empty();
                self.edit = Some(editor);
                let first = self.options(&Popup::Components).into_iter().next();
                self.edit = None;
                if let Some((_, Hit::Component(kind))) = first.filter(|_| typed) {
                    self.add_component(&kind);
                }
            }
            Edit::New => {
                // The list is what the typed text leaves of it, so the text has to be there.
                let typed = !editor.text().is_empty();
                self.edit = Some(editor);
                let first = self.options(&Popup::Create).into_iter().next();
                // What is made may open a list of its own.
                (self.popup, self.edit) = (None, None);
                if let Some((_, Hit::Create(kind))) = first.filter(|_| typed) {
                    self.create_beside(kind.as_deref());
                }
                return;
            }
            Edit::File if matches!(self.popup, Some(Popup::Scatter(..) | Popup::Replace(_))) => {
                let typed = !editor.text().trim().is_empty();
                self.edit = Some(editor);
                let first = self.popup.as_ref().and_then(|popup| self.options(popup).into_iter().next());
                (self.popup, self.edit) = (None, None);
                match first.filter(|_| typed) {
                    Some((_, Hit::Scatter(offers, name))) => self.take_offer(offers, &name),
                    Some((_, Hit::Replace(file))) => self.replace_chosen(&file),
                    _ => {}
                }
            }
            Edit::File => {
                let filter = editor.text().to_lowercase();
                if let Some(Popup::Options(property, files)) = self.popup.take()
                    && let Some(id) = self.owner(&property)
                    && !filter.is_empty()
                    && let Some((_, file)) = files.iter().find(|(name, _)| name.to_lowercase().contains(&filter))
                {
                    self.write_property(id, &property, file);
                }
            }
            Edit::Tag => {
                let typed = !editor.text().trim().is_empty();
                self.edit = Some(editor);
                let first = self.popup.as_ref().and_then(|popup| self.options(popup).into_iter().next());
                match first.map(|(_, hit)| hit).filter(|_| typed) {
                    Some(Hit::Tag(tag, has)) => self.press_tag(&tag, has),
                    Some(Hit::NewTag(tag)) => self.make_tag(&tag),
                    _ => (self.popup, self.edit) = (None, None),
                }
                // The list stays for the next one.
                return;
            }
            Edit::Preset => {
                if let Err(why) = self.save_preset(editor.text()) {
                    editor.fault = Some(why);
                    self.edit = Some(editor);
                    return;
                }
            }
            Edit::CutName(_) => {
                if let Err(why) = self.type_cut_name(editor.text()) {
                    editor.fault = Some(why);
                    self.edit = Some(editor);
                    return;
                }
            }
            Edit::SelectionSet => {
                if let Err(why) = self.save_selection_set(editor.text()) {
                    editor.fault = Some(why);
                    self.edit = Some(editor);
                    return;
                }
            }
            Edit::ToolNumber(which) => {
                if let Err(why) = self.type_tool_number(which, editor.text()) {
                    editor.fault = Some(why.to_owned());
                    self.edit = Some(editor);
                    return;
                }
            }
            Edit::TerrainMap(field) => {
                if let Err(why) = self.write_height_map_field(field, editor.text()) {
                    editor.fault = Some(why);
                    self.edit = Some(editor);
                    return;
                }
            }
            Edit::SavedView(slot) => {
                if let Err(why) = self.rename_view(slot, editor.text()) {
                    editor.fault = Some(why);
                    self.edit = Some(editor);
                    return;
                }
            }
            Edit::RenameSet(ref name) => {
                if let Err(why) = self.rename_set(name.clone(), editor.text()) {
                    editor.fault = Some(why);
                    self.edit = Some(editor);
                    return;
                }
            }
            Edit::Values => {}
        }
        self.popup = None;
    }

    /// The plus button and entity menu add beside the selection in 2D. In 3D, utility entities stand alone and a layer goes to the ground it paints.
    fn create_beside(&mut self, kind: Option<&str>) {
        if kind.is_some_and(|entry| self.create_character(entry)) {
            return;
        }
        if !self.is_3d() {
            let parent = self.selected().and_then(|id| self.document.as_ref()?.entities.get(id)?.parent);
            self.create(parent, kind, Vec2::ZERO, None);
            return;
        }
        if kind == Some(document::SCATTER) {
            return self.begin_scatter();
        }
        if kind.is_some_and(|kind| self.create_blocks(kind)) {
            return;
        }
        let chosen = self.selected().and_then(|id| Some((id, self.document.as_ref()?.entities.get(id)?)));
        let has = |kind: &str| chosen.is_some_and(|(_, node)| node.component(kind).is_some());
        // The camera is what is chosen in a scene that was just opened.
        const STANDS_ALONE: [&str; 16] = [
            "Camera3D", "DirectionalLight3D", "OmniLight3D", "SpotLight3D", "LightProbeVolume3D", "ReflectionProbe3D", "Environment3D",
            "EnvironmentVolume3D", "FogVolume3D", "Path3D", "Water3D", "River3D", "Road3D", "PathMesh3D", "Scatter3D", "TerrainHole3D",
        ];
        let stands_alone = chosen.is_some_and(|(_, node)| node.parent.is_none()) && STANDS_ALONE.into_iter().any(has);
        let is_prefab = self.document.as_ref().is_some_and(|document| document.format.prefab());
        match kind {
            Some(layer @ "TerrainLayer3D") if has("Terrain3D") => self.add_component(layer),
            Some(plants @ grass3d::KIND) if has(grass3d::GRASS) => self.add_component(plants),
            // The contents of another scene file are always at the root.
            Some(cells::AREA) => self.create(None, kind, Vec2::ZERO, None),
            _ => self.create(self.selected().filter(|_| !stands_alone || is_prefab), kind, Vec2::ZERO, None),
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
        let under = doc.place_for(parent);
        let name = doc.free_name(under, kind.unwrap_or(if reference.is_some() { "Instance" } else { "Entity" }));
        let result = doc.create(parent, &name, kind.map(|kind| (kind, &*fields)), position, reference);
        let added = result.is_ok().then(|| doc.entities.iter().position(|node| node.parent == under && node.name == name)).flatten();
        self.result(result);
        if added.is_some() {
            self.select(added);
        }
    }

    fn activate(&mut self, hit: Hit, point: Vec2, bounds: Rect, ctx: &mut EventCtx, time: f64) {
        let double = self
            .click
            .as_ref()
            .is_some_and(|(last, then)| *last == hit && (0.0..0.36).contains(&(time - then)));
        self.click = Some((hit.clone(), time));
        self.menu_at.set(None);
        self.close_popover_for(&hit);
        // Whoever a place belongs to does what it is for, and hands on what is not its own.
        let left = self.press_bar(hit, bounds, ctx);
        let left = left.and_then(|hit| self.press_value(hit, point, bounds, double, ctx));
        match left {
            Some(Hit::Tool(tool)) => self.viewport.tool = tool,
            Some(Hit::View3D(chip)) => self.press_3d(chip),
            Some(Hit::Arrange(entry)) => self.arrange(entry),
            Some(Hit::Mark(index)) => self.found_3d(ctx, Some(index), self.shift || self.primary),
            Some(Hit::Split(which)) => self.drag = Some(Drag::Split(which)),
            Some(Hit::AddEntity) => self.toggle_create(),
            Some(Hit::SelectionSets) => self.show_selection_sets(),
            Some(Hit::SelectionSet(at)) => self.recall_selection_set(at),
            Some(Hit::ManageSet(name)) => self.popup = Some(Popup::ManageSets(viewport3d::SetMenu::Actions(name))),
            Some(Hit::RenameSet(name)) => self.begin_rename_set(name),
            Some(Hit::ConfirmDeleteSet(name)) => self.popup = Some(Popup::ManageSets(viewport3d::SetMenu::ConfirmDelete(name))),
            Some(Hit::DeleteSet(name)) => self.delete_set(name),
            Some(Hit::PlaceMarks) => self.place_marks(),
            Some(Hit::PlaceKind(kind)) => self.place_kind(&kind),
            Some(Hit::NewKind) => self.new_kind(),
            Some(Hit::Timeline) => self.press_timeline(point, ctx),
            Some(Hit::Note) => {}
            Some(Hit::Create(kind)) => {
                // What is made may open a list of its own.
                (self.popup, self.edit) = (None, None);
                self.create_beside(kind.as_deref());
            }
            _ => {}
        }
        if self.drag.is_some() {
            ctx.capture();
        }
        ctx.redraw();
    }

    /// Whether a running game shows what its scripts draw.
    pub(crate) fn shows_drawings(&self) -> bool {
        self.viewport.drawings
    }

    fn rename(&mut self) {
        let Some(id) = self.selected() else { return };
        // It may be hidden in the tree, where its name is typed.
        self.reveal(id);
        self.update_tree();
        self.children.tree.get_mut().begin_rename(id);
    }

    /// Opens the list with what can be added, or closes it.
    fn toggle_create(&mut self) {
        if matches!(self.popup, Some(Popup::Create)) {
            (self.popup, self.edit) = (None, None);
        } else {
            self.woman_installed_for_menu.set(None);
            self.popup = Some(Popup::Create);
            self.begin_edit(Edit::New, String::new());
        }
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
        self.choose_of_menu();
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
            "play-from" => self.play_from = self.selected().and_then(|id| self.path_of(id)),
            "place-marker" => self.place_marks(),
            add_menu::SEARCH => self.toggle_create(),
            id if self.arrange_action(id) => {}
            "duplicate" => self.duplicate_chosen(),
            "delete" => self.delete_chosen(),
            id => {
                let Some(kind) = id.strip_prefix(add_menu::CREATE) else { return false };
                self.create_beside(Some(kind));
            }
        }
        true
    }

    /// Chooses the entity whose menu was opened in the tree.
    fn choose_of_menu(&mut self) {
        // The menu of one of several is that of them all.
        if let Some(id) = self.context.take()
            && !self.also().contains(&id)
        {
            self.select(Some(id).filter(|i| *i != usize::MAX));
            self.remember_choice();
        }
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
            Some(Drag::Asset(file)) => {
                let path = self.files().get(*file).cloned();
                self.carry_over_tree(Some(at), layout.tree);
                if self.is_3d() {
                    self.carry_3d(path.as_deref(), at, layout.view, modifiers);
                }
                // What it would look like in the scene is made once.
                if self.ghost.is_none()
                    && let (Some(root), Some(path)) = (self.project.as_deref(), &path)
                    && matches!(Category::path(path), Some(Category::Sprites | Category::Prefabs))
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

    fn end_drag(&mut self, at: Vec2, bounds: Rect, cancel: bool) {
        self.viewport.guides = [None, None];
        self.play.arc_before = None;
        if matches!(self.drag, Some(Drag::Asset(_))) {
            return self.let_go_of_card();
        }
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
            _ => {}
        }
    }
}

impl EngineWorkspaceView {
    /// The scene or prefab that is open: its tree, what it looks like, and what is chosen in it. `dragged` is where an asset is.
    fn paint_document(
        &self,
        ctx: &mut Paint<'_>,
        layout: &Regions,
        dragged: Option<Vec2>,
        hits: &mut Vec<Region>,
    ) {
        let selected = self.selected();
        let doc = self.document.as_ref();
        // The list with what can be added opens below its button.
        hits.extend(self.add_button(layout.tree).map(|button| Region::new(button, Hit::AddEntity, "Add an entity")));
        hits.extend(self.selection_sets_button(layout.tree).map(|button| Region::new(button, Hit::SelectionSets, "Selection Sets")));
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
                (self.unread.as_ref(), self.first_scene_listed()),
                self.hover,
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
            self.foot.set(TIME_LINE);
            self.paint_plates_2d(ctx, layout.view, hits);
            self.paint_timeline(ctx, layout.view, hits);
        }
        self.paint_refused(ctx, layout.view, hits);
        let plain_size = doc.zip(selected).and_then(|(doc, id)| self.viewport.plain_size(doc, id));
        self.inspector.plain_size.set(plain_size);
        self.inspector.rooms.replace(self.rooms_for_inspector());
        if self.shows_environment() {
            self.paint_environment(ctx, layout.inspect, hits);
        } else {
            let isolated = self.view3d.borrow().as_ref().is_some_and(|view| view.scene.isolation_counts().is_some());
            self.inspector.paint(
                ctx,
                (layout.inspect, self.side_room(layout.inspect)),
                doc,
                selected,
                &self.also(),
                self.project.as_deref(),
                &self.thumbs,
                (self.pointer(), isolated),
                hits,
            );
        }
        self.paint_side_tabs(ctx, layout.inspect, hits);
    }
}

impl Widget for EngineWorkspaceView {
    fn access_node(&self, bounds: Rect) -> Option<AccessNode> {
        let tree = AccessNode::new(Role::Group, "Scene Tree", self.children.tree.area()).with_children(self.children.tree.access_nodes());
        let tree = self.children.tree.is_shown().then_some(tree);
        let dock = AccessNode::new(Role::Group, "Dock", self.children.dock.area()).with_children(self.children.dock.access_nodes());
        let toolbars = self.toolbars.borrow();
        let over = self.over_scene.borrow().access();
        let own = toolbars.iter().cloned().chain(over).chain(self.menu_node());
        Some(AccessNode::new(Role::Group, "Engine", bounds).with_children(tree.into_iter().chain([dock])).with_children(own))
    }

    fn measure(&self, _: &Font, available: Vec2) -> Vec2 {
        available
    }
    fn focusable(&self) -> bool {
        true
    }
    fn accepts_text(&self) -> bool {
        self.edit.is_some() || self.children.accepts_text() || self.editors.accepts_text()
    }
    fn wants_tab(&self) -> bool {
        // One of several numbers, where it goes to the next.
        let is_typed = self.edit.as_ref().is_some_and(|editor| editor.axis.is_some());
        is_typed || self.children.have_keyboard() || self.editors.wants_tab()
    }
    fn accepts_scroll(&self) -> bool {
        true
    }
    fn paint(&self, ctx: &mut Paint<'_>) {
        let area = ctx.bounds;
        ctx.canvas.fill_rect(area, ctx.theme.window());
        let layout = self.layout(area);
        // The list of the last frame is filled again, so that a steady frame grows nothing.
        let mut hits = self.hits.take();
        hits.clear();
        self.toolbars.borrow_mut().clear();
        self.over_scene.borrow_mut().clear();
        let selected = self.selected();
        let doc = self.document.as_ref();
        let dragged = self.hover.filter(|_| self.ghost.is_some());
        self.view_area.set(layout.view);
        self.paint_bar(ctx, area, &mut hits);
        let in_front = self.editors.is_in_front();
        if in_front {
            self.editors.paint(ctx, Self::room_in_front(&layout), &self.told.save);
        } else {
            self.paint_document(ctx, &layout, dragged, &mut hits);
        }
        // Their menus lie over the viewport.
        self.children.paint(ctx);
        self.paint_edge(ctx, layout.view);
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
                ctx.theme.line()
            };
            let line = if i == 2 {
                Rect::new(splitter.x, splitter.center().y, splitter.width, width)
            } else {
                Rect::new(splitter.center().x, splitter.y, width, splitter.height)
            };
            ctx.canvas.fill_rect(line, color);
            hits.push(Region::new(splitter, Hit::Split(i), "Resize Pane"));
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
                ctx.theme.chosen_ink(),
            );
        }
        self.paint_popup(ctx, area, &mut hits);
        if let Some(popover) = &self.popover
            && (selected == Some(popover.id) || popover.property.entity.is_some())
        {
            popover.paint(ctx, area, self.hover, &mut hits);
        }
        // The thumbnail goes with the pointer once it has left the dock. Over a 2D scene the ghost stands for the asset.
        if let Some(Drag::Asset(file)) = self.drag
            && let Some(point) = self.hover.filter(|point| !layout.dock.contains(*point) && !(self.ghost.is_some() && layout.view.contains(*point)))
            && let Some(path) = self.files().get(file)
        {
            let ghost = Rect::new(point.x + 6.0, point.y + 6.0, 56.0, 56.0);
            thumbs::paint(ctx.canvas, ctx.theme, ghost, &self.thumbs.of(path), path, false, 0.7);
        }
        *self.hits.borrow_mut() = hits;
        if self.thumbs.pending() {
            ctx.redraw_after(0.05);
        }
    }

    fn wants_drawing(&self) -> bool {
        self.is_behind
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if std::mem::take(&mut self.is_behind) {
            ctx.redraw();
        }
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
        self.tick_panes(ctx, &layout, dt);
        let changed = self.viewport.tick(layout.view, dt);
        if changed {
            ctx.redraw();
            ctx.request_smooth();
        }
    }

    fn cursor(&self, _: Rect, point: Vec2) -> Option<Cursor> {
        if self.edit.is_some() && self.typed.get().is_some_and(|typed| typed.field.contains(point)) {
            return Some(Cursor::Text);
        }
        if let Some(cursor) = self.children.cursor().or_else(|| self.editors.cursor()) {
            return Some(cursor);
        }
        match self.drag {
            Some(Drag::Split(2)) => Some(Cursor::ResizeVertical),
            Some(Drag::Split(_) | Drag::Scrub { .. }) => Some(Cursor::ResizeHorizontal),
            Some(_) => Some(Cursor::Grabbing),
            None => match self.hit(point) {
                Some(Hit::Split(2)) => Some(Cursor::ResizeVertical),
                Some(Hit::Split(_) | Hit::Timeline) => Some(Cursor::ResizeHorizontal),
                Some(Hit::PopoverText) => Some(Cursor::Text),
                Some(Hit::Popover(_)) => Some(Cursor::Crosshair),
                Some(Hit::PopoverBody) => Some(Cursor::Default),
                Some(Hit::Mark(_)) | None => self.over_scene.borrow().cursor(point),
                Some(_) => Some(Cursor::Pointer),
            },
        }
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        if self.drag.is_some() || !bounds.contains(point) {
            return None;
        }
        if self.children.are_under_pointer() {
            let is_opener = matches!(self.popup, Some(Popup::Create)) && self.hit(point) == Some(Hit::AddEntity);
            return self.children.tooltip_at(point).filter(|_| !is_opener);
        }
        let hits = self.hits.borrow();
        let Some(region) = hits.iter().rfind(|region| region.area.contains(point)) else {
            return self.hint_on_scene(point).or_else(|| self.tooltip_in_front(bounds, point));
        };
        // The help of what opened a list or a picker would lie over it.
        let popover = self.popover.as_ref().map(|popover| Hit::Property(popover.property.clone()));
        let list = self.popup.as_ref().and_then(Popup::opened_by);
        let is_open = [popover, list].into_iter().flatten().any(|hit| hit == region.hit);
        (!is_open).then(|| region.hint.as_str().to_string())
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        let in_pane = self.children.can_autoscroll_at(point).filter(|_| self.drag.is_none());
        in_pane.unwrap_or_else(|| (false, self.values_scroll_at(bounds, point)))
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta: Vec2) -> bool {
        if let Some(has_moved) = self.children.autoscroll_at(anchor, delta) {
            return has_moved;
        }
        if !self.values_scroll_at(bounds, anchor) {
            return false;
        }
        let (offset, max) = self.side_scroll();
        let old = *offset;
        *offset = (old + delta.y).clamp(0.0, max);
        old != *offset
    }

    fn context_menu_at(&self, bounds: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        self.context.set(None);
        self.context_property.borrow_mut().take();
        let layout = self.layout(bounds);
        if self.editors.is_in_front() {
            return vec![];
        }
        use viewport3d::{CUT_ROWS, Chip, tool_panel::Part};
        if let Some(Hit::View3D(Chip::Tool(Part::Row(CUT_ROWS, row) | Part::RowMenu(CUT_ROWS, row)))) = self.hit(point) {
            return self.cut_row_menu(row);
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
                    ContextMenuEntry::new("property-script-line", "Copy as Script Code").with_icon("copy"),
                    ContextMenuEntry::new("property-scene-line", "Copy as Scene Code"),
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
        self.copied.at.set(self.is_bare(layout.view, point).then_some(point));
        let id = if self.is_bare(layout.view, point) {
            // The click has chosen what it is about.
            self.selected()
        } else if layout.tree.contains(point) && !self.children.tree.get().is_remote() {
            let id = self.entity_in_tree(layout.tree, point);
            self.context.set(Some(id.unwrap_or(usize::MAX)));
            id
        } else {
            return Vec::new();
        };
        self.entity_menu(id)
    }

    fn on_context_menu_action(&mut self, id: &str, ctx: &mut EventCtx) -> bool {
        if self.act_on_cut_row(id) {
            ctx.focus();
            ctx.redraw();
            return true;
        }
        if matches!(id, "property-script-line" | "property-scene-line") {
            let property = self.context_property.borrow_mut().take();
            let line = property.and_then(|property| self.line_of(&property, id == "property-script-line"));
            line.into_iter().for_each(|line| ctx.copy_text(line));
            return true;
        }
        let is_clipboard = matches!(id, "copy" | "cut" | "paste");
        // The entity of a line of the tree is chosen first, as for all else in its menu.
        if is_clipboard {
            self.choose_of_menu();
            match id {
                "paste" => self.ask_to_paste(ctx),
                id => _ = self.copy_to_clipboard(ctx, id == "cut"),
            }
        }
        if is_clipboard || self.context_action(id) {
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
        if self.is_3d() && self.graphics_event(ctx, event) {
            return;
        }
        let area = ctx.bounds;
        // A press beside the card with the colors keeps the one that was chosen, before anything else is changed.
        if matches!(&event.event, InputEvent::Pointer(p) if p.phase == Phase::Down) {
            self.end_pick(true);
        }
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down => self.focus_cut_list(self.cut_list_at(p.position)),
            InputEvent::Focus(false) => self.focus_cut_list(false),
            _ => {}
        }
        if self.point_at_text(ctx, event) || self.array_before(ctx, event) || self.scatter_before(ctx, event) {
            return;
        }
        let layout = self.layout(area);
        self.remember_choice();
        if self.event_in_panes(ctx, event, &layout) {
            return;
        }
        if self.event_in_front(ctx, event, &layout) || self.is_3d() && self.event_3d(ctx, event, layout.view) {
            return;
        }
        match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                self.hover = area.contains(p.position).then_some(p.position);
                self.menu_at.set(None);
                if self.drag.is_some() {
                    self.move_drag(p.position, area, event.modifiers);
                    self.ask_rewind(ctx);
                    ctx.request_smooth();
                    ctx.consume();
                }
                ctx.redraw();
            }
            InputEvent::MouseMotion(_) => {
                self.hover = area.contains(event.mouse).then_some(event.mouse);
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
                self.end_drag(p.position, area, p.phase == Phase::Cancel);
                ctx.release();
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Focus(false) => {
                self.space = false;
                self.end_drag(event.mouse, area, true);
                ctx.release();
            }
            InputEvent::Pointer(p) if p.phase == Phase::Down => {
                if p.button == MouseButton::Middle
                    && let Some(Hit::FileTab(path) | Hit::CloseFile(path)) = self.hit(p.position)
                {
                    self.close_file(path);
                    ctx.redraw();
                    ctx.consume();
                    return;
                }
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
                // The ground of an open list does nothing, and what is typed in it stays.
                if self.hit(p.position) == Some(Hit::Note) && self.popup_area.get().is_some_and(|area| area.contains(p.position)) {
                    ctx.consume();
                    return;
                }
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
                if layout.view.contains(event.mouse) {
                    let zooms = event.modifiers.control || event.modifiers.primary();
                    self.viewport.scroll(layout.view, event.mouse, scroll, zooms);
                } else if layout.inspect.contains(event.mouse) {
                    let (scroll, max) = self.side_scroll();
                    *scroll = (*scroll - delta).clamp(0.0, max);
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
                if self.type_text(text) =>
            {
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Paste(text) if self.document.is_some() && !self.editors.is_in_front() => {
                self.paste_entities(text, None);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key { key, down, .. } => {
                if *down && self.steer_menu(ctx, *key, event.time) {
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                if self.edit.is_some() {
                    if *down {
                        self.type_key(ctx, *key, event.modifiers);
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
                    Key::C if primary && self.copy_to_clipboard(ctx, false) => {}
                    Key::X if primary && self.copy_to_clipboard(ctx, true) => {}
                    // The text comes as an event of its own.
                    Key::V if primary => {}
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

    /// The key that is held for a shortcut, Command on macOS.
    pub(super) const COMMAND: Key = if horizon_ui::display::PRIMARY_IS_COMMAND { Key::SuperLeft } else { Key::ControlLeft };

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
    fn a_running_scene_hears_of_an_open_prefab_for_each_of_its_copies() {
        let root = std::env::temp_dir().join(format!("hex-prefab-live-{}", std::process::id()));
        for folder in ["scenes", "prefabs"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let (scene, prefab) = (root.join("scenes/Main.scene.hor"), root.join("prefabs/runner.prefab.hor"));
        std::fs::write(&scene, "scene 3d\nentity Hall {\n    entity One: prefabs.runner {},\n}\nentity Two: prefabs.runner {}\nentity Other: prefabs.lamp {}\n").unwrap();
        let runner = "prefab 3d\nentity Runner {\n    position: (0, 0, 0),\n    entity Model {\n        SoftMotion3D soft { chest: { amount: 1.5 } },\n    },\n}\n";
        std::fs::write(&prefab, runner).unwrap();
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        view.load(prefab.clone());
        view.set_runtime(true, false);
        view.follow_scene(&scene);
        assert!(view.live_edits().is_empty(), "the game has read the prefab");
        // The place of the root is that of each copy.
        let changed = runner.replace("1.5", "2.5").replace("(0, 0, 0)", "(3, 0, 0)");
        view.document = Some(Document::parse(prefab.clone(), changed).unwrap());
        let edits = view.live_edits();
        let told: Vec<_> = edits
            .iter()
            .map(|edit| match edit {
                horizon::bridge::BridgeMessage::SetComponent { entity, component, fields } => format!("{} {component} {fields}", entity.join("/")),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(told, [r#"Hall/One/Model SoftMotion3D "chest.amount": 2.5"#, r#"Two/Model SoftMotion3D "chest.amount": 2.5"#]);
        assert!(view.live_edits().is_empty(), "it is told once");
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
        assert!(view.said().is_empty());
        goes_to(&mut view, "scenes/Cave.scene.hor");
        goes_to(&mut view, "scenes/Cave.scene.hor");
        assert_eq!(view.said().len(), 1, "it is said once");
        edit(&mut view, 7);
        assert!(view.live_edits().is_empty(), "the cave has nothing to do with it");
        // Back in the menu, the game has read the file, and hears of what isn't saved.
        goes_to(&mut view, "scenes/Menu.scene.hor");
        let edits = format!("{:?}", view.live_edits());
        assert!(edits.contains('7'), "{edits}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_the_program_changes_in_the_workspace_is_drawn_without_asking_for_the_window() {
        let mut shown = Shown::new("scene 2d\nentity A {\n    position: (0, 0),\n}\n");
        let rests = |shown: &mut Shown| {
            (0..20).any(|_| {
                shown.frame();
                !shown.ui.needs_redraw()
            })
        };
        assert!(rests(&mut shown), "a scene that stands still isn't drawn over and over");
        let stopped = || bar::Told { stopped: Some("Hop.hor, line 3".into()), ..Default::default() };
        let changes: [(&str, fn(&mut EngineWorkspaceView)); 3] = [
            ("another step is taken back", |view| view.history(false)),
            ("a script was written", |view| view.script_saved(Path::new("scripts/Hop.hor"), &hop(300))),
            ("the game was taken back", |view| view.rewound_to(3)),
        ];
        for (what, change) in changes {
            change(shown.view_mut());
            assert!(shown.ui.needs_redraw(), "{what}");
            assert!(rests(&mut shown), "{what}, and it is drawn once");
        }
        shown.view_mut().tell(stopped());
        assert!(shown.ui.needs_redraw());
        assert!(rests(&mut shown));
        // The program says so in every frame.
        shown.view_mut().tell(stopped());
        assert!(!shown.ui.needs_redraw(), "it is no news");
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
            // As after a press in it. Without the keyboard the first arrow key would only bring it here.
            ui.set_focus(Some(id));
            let mut shown = Self { ui, id, input: InputState::default() };
            shown.frame();
            shown
        }

        pub(super) fn frame(&mut self) {
            self.ui.update(&self.input, Self::BOUNDS, 0.6);
            self.input.end_frame();
            self.ui.draw(&mut Canvas::new(), 1.0);
        }

        /// The same with the 3D viewport, which is only there once the window has drawn it.
        pub(super) fn look(&mut self) {
            self.frame();
            self.view().draw_3d(None, &mut horizon::Frame::default());
            self.frame();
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

        #[track_caller]
        pub(super) fn area(&self, wanted: impl Fn(&Hit) -> bool) -> Rect {
            self.view().hits.borrow().iter().rfind(|region| wanted(&region.hit)).expect("it is on show").area
        }

        /// Where the first thing in the dock with this name is, as a screen reader finds it.
        pub(super) fn in_dock(&self, name: &str) -> Rect {
            fn find(nodes: &[AccessNode], name: &str) -> Option<Rect> {
                nodes.iter().find_map(|node| if node.name == name { Some(node.bounds) } else { find(&node.children, name) })
            }
            let all = self.view().children.dock.access_nodes();
            find(&all, name).unwrap_or_else(|| panic!("{name} isn't on show"))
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
                source: String::new(),
            };
            view.refused = Some(("Running old scripts", why));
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
        assert_eq!((editor.text(), editor.axis.as_ref().map(|axis| axis.0)), ("2", Some(1)));
        let spot = shown.view().edit_spot(editor, &shown.view().hits.borrow()).unwrap();
        assert!(position.contains(spot.center()) && spot.contains(y), "{spot:?} over {position:?}");

        // What is no number stays in the box with the reason, and what was there stays in the scene.
        shown.type_in("8x");
        shown.send(InputEvent::key(Key::Enter, true));
        assert_eq!(shown.view().edit.as_ref().unwrap().fault.as_deref(), Some("Not a number: 8x"));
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
        let mut shown = Shown::new("scene 3d\nentity ViewCamera {\n    position: (0, 2, 8),\n    Camera3D camera {},\n}\n");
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
        assert_eq!(shown.view().edit.as_ref().expect("a field to write in").text(), "");
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(shown.view().edit.is_none() && shown.source() == before, "nothing typed changes nothing");

        shown.click(number(&shown));
        shown.type_in("50");
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(shown.source().contains("focal_length: 50"), "{}", shown.source());
        assert!(!hint(&shown).contains("not set"), "{}", hint(&shown));

        shown.click(number(&shown));
        assert_eq!(shown.view().edit.as_ref().expect("one click on the number is enough").text(), "50");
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
        assert!(at("Block") < at("Room") && at("Room") < at("Block Presets"));
        assert!(at("Block Presets") < at("Room with Separate Walls") && at("Room with Separate Walls") < at("Lights"));
        assert!(at("Lights") < at("OmniLight3D") && at("OmniLight3D") < at("Physics") && at("Physics") < at("Collider3D"));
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
        assert!(view.type_text("omnil"));
        let left = names(view);
        assert!(left.len() < all && left.contains(&"OmniLight3D".to_owned()) && !left.contains(&"Block".to_owned()), "{left:?}");
        view.take_typed();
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
            ("terrain", "Small Terrain, 128 m"),
            ("stairs", "Stairs"),
            // All lights fit equally well, and what fits equally well keeps its order.
            ("light", "OmniLight3D"),
            ("wall", "Room with Separate Walls"),
        ] {
            assert_eq!(first(view, typed).as_deref(), Some(wanted), "{typed}");
        }
        (view.popup, view.edit) = (None, None);

        // Enter without a word makes nothing, and what was typed doesn't stay behind after a press beside the menu.
        shown.click(button.center());
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.take_typed();
        assert_eq!(view.document.as_ref().unwrap().entities.len(), 2);
        assert!(view.edit.is_none());
        shown.click(button.center());
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        assert!(view.type_text("smo"));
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
        view.dock_mut().set_files(Some(&root), files.iter().map(|file| root.join(file)).collect());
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
        assert!(view.type_text("MOS"));
        assert_eq!(offered(view), ["maps/moss.png"]);
        view.take_typed();
        assert!(view.popup.is_none() && view.edit.is_none());
        let source = &view.document.as_ref().unwrap().source;
        // The colour that told the layer apart would tint the picture.
        assert!(source.contains("base_color_map: \"maps/moss.png\"") && source.contains("base_color: 0xffffff"), "{source}");
        assert!(source.contains(document::GROUND_COLORS[1]), "{source}");

        let second = map(layer(view, 1));
        view.name_file(&second, &root.join("models/chair.glb"));
        assert!(!view.document.as_ref().unwrap().source.contains("chair"));
        assert!(view.said().last().is_some_and(|line| line.contains("doesn't match this field")));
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
        let dock = view.dock_mut();
        dock.set_files(Some(&root), files[1..].iter().map(|(file, _)| root.join(file)).collect());
        dock.is_deep = true;
        let started = Instant::now();
        while dock.poll_clips().1 {
            assert!(started.elapsed().as_secs() < 20, "the models are never read");
            std::thread::sleep(Duration::from_millis(2));
        }
        let cards = |shown: &mut Shown| {
            fn names(node: &AccessNode, all: &mut Vec<String>) {
                all.extend((node.role == Role::ListBoxOption).then(|| node.name.clone()));
                node.children.iter().for_each(|node| names(node, all));
            }
            shown.frame();
            let mut all = Vec::new();
            shown.view().children.dock.access_nodes().iter().for_each(|node| names(node, &mut all));
            all.join(", ")
        };
        let folded = "chair, fern, unused";
        assert_eq!(cards(&mut shown), folded);

        // The number on the thumbnail of the model shows them behind its card, and puts them away again.
        let fern = 1;
        shown.view_mut().dock_mut().fold(fern);
        let unfolded = "chair, fern, leaf diffuse, leaf_normal, moss, unused";
        assert_eq!(cards(&mut shown), unfolded);
        shown.view_mut().dock_mut().category = Category::Models;
        assert_eq!(cards(&mut shown), unfolded.trim_end_matches(", unused"));
        shown.view_mut().dock_mut().category = Category::All;
        shown.view_mut().dock_mut().fold(fern);
        assert_eq!(cards(&mut shown), folded);

        // Whoever looks for textures sees them all, and a search finds one by its own name.
        shown.view_mut().dock_mut().category = Category::Textures;
        assert_eq!(cards(&mut shown), "leaf diffuse, leaf_normal, unused, moss, oak_diffuse");
        let dock = shown.view_mut().dock_mut();
        (dock.category, dock.search) = (Category::All, "Leaf".into());
        assert_eq!(cards(&mut shown), "leaf diffuse, leaf_normal");
        shown.view_mut().dock_mut().search = "fern".into();
        assert_eq!(cards(&mut shown), "fern, unused");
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
        assert_eq!(labels, ["None", "Hero", "Coin (2 with this name)"]);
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
        assert_eq!(labels, ["Current sprite clip", "jog (not in the file)", "run", "rest"]);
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
    fn a_field_follows_the_one_that_its_default_and_its_range_name() {
        let script = "component Health { max: int in 1 to 1_000 = 6, current: int in 0 to max = max }\n";
        let entity = |name: &str, max: u32| format!("entity {name} {{\n    position: (0, 0),\n    Health health {{\n        max: {max},\n    }},\n}}\n");
        let mut shown = Shown::new(&format!("scene 2d\nentity A {{\n    position: (0, 0),\n    Health health {{\n    }},\n}}\n{}", entity("B", 3)));
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.read_script(Path::new("scripts/Health.hor"), script);
        view.inspector.invalidate();
        shown.frame();
        let current = |shown: &Shown| {
            let hits = shown.view().hits.borrow();
            let mut found = hits.iter().filter_map(|region| match &region.hit {
                Hit::Property(property) if &*property.key == "current" => Some(property.clone()),
                _ => None,
            });
            found.next().unwrap()
        };
        let has = |shown: &Shown, id: usize, property: &inspector::Property| shown.view().value_of(id, property, &mut Default::default());
        let seen = current(&shown);
        assert_eq!((seen.range, has(&shown, 0, &seen).as_deref()), (Some((0.0, 6.0)), Some("6")));

        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        view.document.as_mut().unwrap().write_field(0, Some(0), "max", "12".into()).unwrap();
        shown.frame();
        let seen = current(&shown);
        assert_eq!((seen.range, has(&shown, 0, &seen).as_deref()), (Some((0.0, 12.0)), Some("12")));

        // Of two that are chosen each keeps to its own.
        shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap().choose(vec![1, 0]);
        shown.frame();
        let seen = current(&shown);
        let others = shown.view().others_have(0, &seen);
        let others: Vec<_> = others.iter().map(|(id, property, value)| (*id, property.range, &**value)).collect();
        assert_eq!(others, [(1, Some((0.0, 3.0)), "3")]);
        assert_ne!(shown.view().differs(0, &seen), 0);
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
                      entity Hall {\n    position: (0, 0, 0),\n}\nentity Pond {\n    Water3D water {},\n}\nentity Ground {\n    Terrain3D ground {},\n}\n";
        let mut shown = Shown::new(source);
        let view = shown.ui.get_mut::<EngineWorkspaceView>(shown.id).unwrap();
        let named = |view: &EngineWorkspaceView, name: &str| {
            view.document.as_ref().unwrap().entities.iter().position(|node| node.name == name)
        };
        view.select(named(view, "Sun"));
        view.create_beside(Some("Camera3D"));
        let camera = named(view, "Camera").unwrap();
        assert_eq!(view.document.as_ref().unwrap().entities[camera].parent, None);
        view.select(named(view, "Pond"));
        view.create_beside(Some("Mesh3D"));
        let model = named(view, "Mesh").unwrap();
        assert_eq!(view.document.as_ref().unwrap().entities[model].parent, None);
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
        assert_eq!(document.entities.len(), 7);
        // A scene opens with its camera chosen, and a road below that would hang in the air and turn with it.
        view.select(named(view, "Camera"));
        view.create_beside(Some("Road3D"));
        let road = named(view, "Road").unwrap();
        assert_eq!(view.document.as_ref().unwrap().entities[road].parent, None);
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
        // The button stands right behind the fields now and no longer at the bottom of the window, so there is more room below it.
        let rows = shown.view().hits.borrow();
        let is_row = |region: &&Region| matches!(region.hit, Hit::Component(..));
        let [first, last] = [rows.iter().find(is_row), rows.iter().rfind(is_row)].map(|row| row.expect("a list").area);
        assert!(first.y >= button.bottom() && last.bottom() <= Shown::BOUNDS.bottom(), "{first:?} to {last:?} at {button:?}");
        assert!(first.x < button.right() && last.right() > button.x, "{first:?} to {last:?} at {button:?}");
    }

    /// What is new in the folder, looked at now.
    fn look(view: &mut EngineWorkspaceView) -> FolderNews {
        view.lister.hurry();
        for _ in 0..2_000 {
            let has_looked = view.lister.has_looked();
            let news = view.follow_folder();
            if news.redraw || has_looked {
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
            view.files().iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        view.dock_mut().selected = Some(2);
        assert_eq!(shown(&view), ["project.hor", "Main.scene.hor", "Hop.hor"]);
        let news = look(&mut view);
        assert!(!news.redraw && news.scripts.is_empty() && news.moved.is_empty());

        // Another program copies a model there and writes the script.
        write("models/chair.glb", "a model");
        write("scripts/Hop.hor", &hop(4500));
        let FolderNews { redraw, scripts, assets, .. } = look(&mut view);
        assert!(redraw);
        assert_eq!(assets, ["models/chair.glb"], "a game that runs hears of the model");
        assert_eq!(scripts, [(root.join("scripts").join("Hop.hor"), Some(hop(4500)))]);
        assert_eq!(shown(&view), ["chair.glb", "project.hor", "Main.scene.hor", "Hop.hor"]);
        assert_eq!(view.dock().selected, Some(3), "the script is still the one that is chosen");
        assert_eq!(view.scripts.len(), 1);
        assert_eq!(view.scripts[0].0.fields[0].value, "4500");

        std::fs::remove_file(root.join("models/chair.glb")).unwrap();
        std::fs::remove_file(root.join("scripts/Hop.hor")).unwrap();
        let news = look(&mut view);
        assert!(news.redraw);
        assert_eq!(news.scripts, [(root.join("scripts").join("Hop.hor"), None)], "and of a script that is gone");
        assert_eq!(shown(&view), ["project.hor", "Main.scene.hor"]);
        assert!(view.scripts.is_empty() && view.behaviours.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Paint sidecars enter the file listing so a game already in Play hears of their changes.
    #[test]
    fn the_folder_watcher_reports_new_and_removed_growth_to_play() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        std::fs::write(root.join("project.hor"), "project {}\n").unwrap();
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.to_owned()), None);
        look(&mut view);

        std::fs::create_dir(root.join("growth")).unwrap();
        let paint = root.join("growth/wall.growth");
        std::fs::write(&paint, growth_paint::empty(0.08).bytes()).unwrap();
        assert_eq!(look(&mut view).assets, ["growth/wall.growth"]);

        std::fs::remove_file(&paint).unwrap();
        assert_eq!(look(&mut view).assets, ["growth/wall.growth"]);
    }

    /// Git and every text editor write the files beside a model, and the scene goes on with what they say.
    #[test]
    fn a_rig_file_written_outside_cooks_its_model_again() {
        let root = std::env::temp_dir().join(format!("hex-rig-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("models")).unwrap();
        std::fs::write(root.join("project.hor"), "project {\n}\n").unwrap();
        std::fs::write(root.join("models/figure.glb"), character::plain_figure()).unwrap();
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
