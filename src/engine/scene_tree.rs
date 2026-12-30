//! The scene tree of the Engine workspace: its lines, and what somebody wants done with the entities in it.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon::ui::EmptyState;
use horizon_input::{Key, Modifiers};
use horizon_ui::EventCtx;
use horizon_ui::controls::Tool;
use horizon_ui::lists::{Landing, LineInk, LinePart, LineSign, LineSource, LineTool, ListLine, Taken};
use horizon_ui::look::{Icon, Ink};
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Field, Parts, Rows, Said, Spot, ViewModel};

use super::document::{Document, Entity, is_place, unquote};
use super::inspector::{Kind, Property};
use super::{schema3d, tags};
use super::thumbs::{Thumb, ThumbCache};
use super::viewport3d::SelectionSet;

/// Siblings whose names differ only in a trailing number fold into one row from this many.
const GROUP: usize = 4;
/// How many pixels an image beside a name needs at most, on a screen with twice as many of them.
const SMALL_IMAGE: f32 = 32.0;
/// How much of the height of a line at its upper and its lower edge is for what goes beside it.
const QUARTER: f32 = 0.25;

/// Matches a prefab or asset reference authored on this entity.
fn uses(doc: &Document, node: &Entity, asked: &str) -> bool {
    let matches = |path: &str| {
        let path = unquote(path);
        !path.is_empty() && path.to_lowercase().replace('\\', "/").contains(asked)
    };
    if node.base.as_deref().is_some_and(|base| matches(base) || matches(&base.replace('.', "/"))) {
        return true;
    }
    let reference = |at, kind: Option<&str>, field: &super::document::Field| {
        let raw = &doc.source[field.value.clone()];
        matches(raw)
            && kind.and_then(|kind| schema3d::field(kind, &field.name, |field| schema3d::editor(field.kind)))
                .unwrap_or_else(|| Property::new(at, &field.name, raw).kind) == Kind::Reference
    };
    node.fields.iter().any(|field| reference(None, None, field))
        || node.components.iter().enumerate().any(|(at, component)| {
            component.fields.iter().any(|field| reference(Some(at), Some(&component.kind), field))
        })
}

/// What an entity is, by the first of these components it has. A lamp in its case is a lamp, and a player with a hull a
/// player.
const SIGNS: &[(&str, Icon)] = &[
    ("Camera3D", Icon::CAMERA),
    ("Camera2D", Icon::CAMERA),
    ("DirectionalLight3D", Icon::SUN),
    ("Environment3D", Icon::SKY),
    ("EnvironmentVolume3D", Icon::CLOUD),
    ("FogVolume3D", Icon::CLOUD),
    ("Water3D", Icon::WATER),
    ("River3D", Icon::WATER),
    ("Road3D", Icon::PATH),
    ("TerrainHole3D", Icon::PATH),
    ("PathMesh3D", Icon::PATH),
    ("Tube3D", Icon::PATH),
    ("Path3D", Icon::PATH),
    ("OmniLight3D", Icon::LIGHT),
    ("SpotLight3D", Icon::LIGHT),
    ("Light2D", Icon::LIGHT),
    ("LightProbeVolume3D", Icon::PROBE),
    ("ReflectionProbe3D", Icon::PROBE),
    ("CharacterBody3D", Icon::PERSON),
    ("CharacterBody2D", Icon::PERSON),
    ("Terrain3D", Icon::TERRAIN),
    ("PlantField3D", Icon::PLANTS),
    ("ParticleEmitter3D", Icon::PARTICLES),
    ("Mesh3D", Icon::MESH),
    ("PrototypeBlock3D", Icon::BLOCK),
    ("Sprite2D", Icon::SPRITE),
    ("SpriteRenderer", Icon::SPRITE),
    ("Tilemap2D", Icon::LAYOUT),
    ("CanvasLayer", Icon::LAYERS),
    ("AudioSource3D", Icon::SOUND),
    ("AudioArea3D", Icon::SOUND),
    ("AudioSource2D", Icon::SOUND),
    ("AudioListener3D", Icon::SOUND),
    ("Footsteps3D", Icon::SOUND),
    ("FootstepSound3D", Icon::SOUND),
    ("RigidBody3D", Icon::BODY),
    ("RigidBody2D", Icon::BODY),
    ("SpringArm3D", Icon::JOINT),
    ("Joint3D", Icon::JOINT),
    ("Ragdoll3D", Icon::PERSON),
    ("Hair3D", Icon::PERSON),
    ("Outfit3D", Icon::PERSON),
    ("Garment3D", Icon::PERSON),
    ("SoftMotion3D", Icon::PERSON),
    ("BoneAttachment3D", Icon::JOINT),
    ("Collider3D", Icon::COLLIDER),
];

/// Whether a copy of a prefab says something else than the prefab. Where it stands, its name and its lock are its own anyway.
fn differs(node: &Entity) -> bool {
    node.base.is_some() && (!node.components.is_empty() || node.fields.iter().any(|field| !is_place(&field.name)))
}

/// The icon of a kind of component, for one that says what an entity is.
pub(super) fn sign_of_kind(kind: &str) -> Option<Icon> {
    SIGNS.iter().find(|(own, _)| *own == kind).map(|(_, icon)| *icon)
}

/// The component that says what an entity is.
pub(super) fn main_kind(node: &Entity) -> Option<&str> {
    let own = |wanted: &str| node.components.iter().map(|part| &*part.kind).find(|kind| kind.rsplit('.').next() == Some(wanted));
    SIGNS.iter().find_map(|(kind, _)| own(kind)).or_else(|| node.components.first().map(|part| &*part.kind))
}

/// The icon of an entity, in the tree and at the head of the Inspector.
pub(super) fn sign(node: &Entity, is_parent: bool) -> Icon {
    if node.base.is_some() {
        return Icon::PREFAB;
    }
    let has = |wanted: &str| node.components.iter().any(|part| part.kind.rsplit('.').next() == Some(wanted));
    match SIGNS.iter().find(|(kind, _)| has(kind)) {
        Some((_, icon)) => *icon,
        // Only there to hold the others together.
        None if is_parent && node.components.is_empty() => Icon::GROUP,
        None => Icon::ENTITY,
    }
}

/// The name without its trailing number, for a name that has one.
fn numbered(name: &str) -> Option<&str> {
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    (prefix.len() < name.len() && !prefix.is_empty()).then_some(prefix)
}

/// What stays the same for a group while the text is edited.
fn group_key(doc: &Document, parent: Option<usize>, prefix: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    parent
        .map(|parent| doc.entities[parent].name.as_str())
        .hash(&mut hasher);
    prefix.hash(&mut hasher);
    hasher.finish()
}

/// Something the tree wants of the workspace, which has the document.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Wish {
    /// This entity is chosen, and nothing else.
    Choose(usize),
    /// This one as well, or no longer.
    ChooseAlso(usize),
    /// All between it and the one that was chosen last.
    ChooseUpTo(usize),
    /// Its script, or its name where it has none.
    Open(usize),
    Show(usize),
    Lock(usize),
    Rename(usize, String),
    Move {
        id: usize,
        parent: Option<usize>,
        before: Option<usize>,
        /// Its place in the new parent is the number it had, and not the place in the world.
        keeps_numbers: bool,
    },
    /// The list with what can be added.
    Add,
    SelectionSets,
    SaveSet,
    RecallSet(usize),
    ManageSet(usize),
    ExitIsolate,
}

/// What the workspace knows that the tree shows.
pub(super) struct Now<'a> {
    pub doc: Option<&'a Document>,
    /// The small image of each entity of `doc` that has one, by its index.
    pub pictures: &'a Rc<[Option<Rc<Path>>]>,
    pub selected: Option<usize>,
    /// Others that are chosen with it.
    pub also: &'a [usize],
    pub running: bool,
    pub isolated_out: Option<&'a Rc<HashSet<usize>>>,
    pub sets: &'a [SelectionSet],
}

#[derive(Clone)]
struct Row {
    name: Rc<str>,
    depth: usize,
    of: Of,
}

#[derive(Clone)]
enum Of {
    Entity {
        id: usize,
        sign: Icon,
        picture: Option<Rc<Path>>,
        /// Whether its children are shown, for one that has some.
        is_open: Option<bool>,
        differs: bool,
        is_seen: bool,
        is_locked: bool,
        isolated_out: bool,
    },
    /// A run of numbered siblings, such as `RoadStrip0` to `RoadStrip95`.
    Group { key: u64, members: Rc<[usize]>, is_open: bool },
    /// Of the running game, where it is switched on.
    Remote(bool),
}

/// A line whatever stands above it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Entity(usize),
    Group(u64),
}

impl Row {
    fn at(&self) -> Option<At> {
        match &self.of {
            Of::Entity { id, .. } => Some(At::Entity(*id)),
            Of::Group { key, .. } => Some(At::Group(*key)),
            Of::Remote(_) => None,
        }
    }

    const fn is_open(&self) -> Option<bool> {
        match &self.of {
            Of::Entity { is_open, .. } => *is_open,
            Of::Group { is_open, .. } => Some(*is_open),
            Of::Remote(_) => None,
        }
    }
}

/// The rows as the list draws them. Only those in sight are made, and only for them an image is asked for.
struct Lines {
    rows: Rc<[Row]>,
    chosen: Rc<HashSet<usize>>,
    thumbs: Rc<ThumbCache>,
}

struct SetLines(Rc<[(String, usize)]>);

impl LineSource for SetLines {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn line(&self, at: usize) -> ListLine {
        let Some((name, count)) = self.0.get(at) else { return ListLine::default() };
        ListLine {
            name: name.clone(),
            note: count.to_string(),
            sign: Some(LineSign::Icon(Icon::LIST, Ink::Tone(Tone::Neutral))),
            tools: vec![LineTool::new(Icon::MORE, "Manage selection set")],
            ..ListLine::default()
        }
    }
}

impl LineSource for Lines {
    fn count(&self) -> usize {
        self.rows.len()
    }

    fn id(&self, at: usize) -> Option<u64> {
        match self.rows.get(at)?.at()? {
            At::Entity(id) => Some(id as u64),
            At::Group(key) => Some(key | 1 << 63),
        }
    }

    fn parent(&self, at: usize) -> Option<usize> {
        let depth = self.rows.get(at)?.depth;
        self.rows[..at].iter().rposition(|above| above.is_open().is_some() && above.depth < depth)
    }

    fn line(&self, at: usize) -> ListLine {
        let Some(row) = self.rows.get(at) else { return ListLine::default() };
        let line = ListLine { name: row.name.to_string(), depth: row.depth, keeps_room: true, ..ListLine::default() };
        let quiet = Ink::Tone(Tone::Neutral);
        match &row.of {
            Of::Remote(is_on) => ListLine { is_quiet: !is_on, keeps_room: false, ..line },
            Of::Group { members, is_open, .. } => ListLine {
                sign: Some(LineSign::Icon(Icon::GROUP, quiet)),
                opens: Some(*is_open),
                note: members.len().to_string(),
                // The name of a closed one says that something in it is chosen.
                tone: (!is_open && members.iter().any(|id| self.chosen.contains(id))).then_some(Tone::Accent),
                ..line
            },
            Of::Entity { id, sign, picture, is_open, differs, is_seen, is_locked, isolated_out } => {
                let picture = picture.as_deref().and_then(|path| match self.thumbs.of(path) {
                    Thumb::Ready(shot) => Some(shot.over(SMALL_IMAGE).clone()),
                    _ => None,
                });
                let (eye, see) = if *isolated_out {
                    (Icon::EYE_OFF, "Exit Isolate")
                } else if *is_seen {
                    (Icon::EYE, "Hide")
                } else {
                    (Icon::EYE_OFF, "Show")
                };
                let visible = *is_seen && !isolated_out;
                let lock = if *is_locked { "Unlock" } else { "Lock: not selectable in the viewport" };
                ListLine {
                    sign: Some(LineSign::Icon(*sign, quiet)),
                    picture,
                    opens: *is_open,
                    mark: differs.then_some((Tone::Accent, "differs from its prefab")),
                    is_selected: self.chosen.contains(id),
                    strength: if visible { LineInk::Full } else { LineInk::Off },
                    // Only where somebody looks, or where the state isn't the usual one.
                    tools: vec![
                        LineTool::new(eye, see).on(!visible),
                        LineTool::new(Icon::LOCK, lock).on(*is_locked).faint(!is_locked),
                    ],
                    ..line
                }
            }
        }
    }
}

/// What the rows were made from.
#[derive(Clone, PartialEq)]
struct Listed {
    path: PathBuf,
    revision: u64,
    pictures: *const [Option<Rc<Path>>],
    isolated: Option<Rc<HashSet<usize>>>,
}

const HEAD: &str = "head";
const SEARCH: &str = "search";
const TREE: &str = "tree";
const NOTHING: &str = "nothing";
/// The buttons in the head.
const ADD: &str = "add";
const FIND: &str = "find";
const SETS: &str = "sets";
const SET_HEAD: &str = "selection sets head";
const SET_ROWS: &str = "selection sets";
const REMOTE: &str = "remote";
const LOCAL: &str = "local";

/// The scene tree. What it does to the scene it leaves in [`Self::take_wishes`].
pub(super) struct SceneTree {
    filter: String,
    matches: Option<usize>,
    sets: Rc<[(String, usize)]>,
    is_searching: bool,
    collapsed: HashSet<usize>,
    /// The groups that are open.
    expanded: HashSet<u64>,
    /// Whether it shows the entities of the running game.
    is_remote: bool,
    is_running: bool,
    is_3d: bool,
    remote_rows: Vec<(usize, String, bool)>,
    listed: Option<Listed>,
    rows: Rc<[Row]>,
    chosen: Rc<HashSet<usize>>,
    /// The parent of each entity.
    parents: Rc<[Option<usize>]>,
    selected: Option<usize>,
    lines: Rc<Lines>,
    thumbs: Rc<ThumbCache>,
    /// How many images had been made when the lines were.
    turn: u64,
    /// Where the keyboard is.
    at: Option<At>,
    /// Where something of another panel would land.
    landing: Option<Landing>,
    wrong: Option<String>,
    asks: Asks,
    wishes: Vec<Wish>,
}

impl SceneTree {
    pub fn new(thumbs: Rc<ThumbCache>) -> Self {
        let (rows, chosen): (Rc<[Row]>, Rc<HashSet<usize>>) = Default::default();
        let lines = Rc::new(Lines { rows: Rc::clone(&rows), chosen: Rc::clone(&chosen), thumbs: Rc::clone(&thumbs) });
        Self {
            filter: String::new(),
            matches: None,
            sets: Rc::from([]),
            is_searching: false,
            collapsed: HashSet::new(),
            expanded: HashSet::new(),
            is_remote: false,
            is_running: false,
            is_3d: false,
            remote_rows: Vec::new(),
            listed: None,
            rows,
            chosen,
            parents: Rc::from([]),
            selected: None,
            lines,
            thumbs,
            turn: 0,
            at: None,
            landing: None,
            wrong: None,
            asks: Asks::default(),
            wishes: Vec::new(),
        }
    }

    /// The list, for who has to know where a line is.
    pub const LIST: &'static str = TREE;
    pub const HEAD: &'static str = HEAD;

    pub fn has_wishes(&self) -> bool {
        !self.wishes.is_empty()
    }

    pub fn take_wishes(&mut self) -> Vec<Wish> {
        std::mem::take(&mut self.wishes)
    }

    /// Another scene is open. Nothing of the folds and of the search belongs to it.
    pub fn begin_anew(&mut self) {
        self.collapsed.clear();
        self.expanded.clear();
        self.end_search();
        self.listed = None;
        self.at = None;
        self.asks.top(TREE);
    }

    /// The rows are made anew from the document with the next [`Self::learn`].
    fn forget(&mut self) {
        self.listed = None;
    }

    /// Whether [`Self::learn`] would change anything.
    pub fn is_behind(&self, now: &Now<'_>) -> bool {
        self.is_running != now.running
            || self.selected != now.selected
            || self.listed != now.listed()
            || self.turn != self.thumbs.turn()
            || !self.has_chosen(now)
            || !self.has_sets(now)
    }

    fn has_chosen(&self, now: &Now<'_>) -> bool {
        let all = || now.selected.iter().chain(now.also.iter().filter(|id| Some(**id) != now.selected));
        all().count() == self.chosen.len() && all().all(|id| self.chosen.contains(id))
    }

    fn has_sets(&self, now: &Now<'_>) -> bool {
        self.sets.len() == now.sets.len() && self.sets.iter().zip(now.sets).all(|((name, count), set)| *name == set.name && *count == set.paths.len())
    }

    /// Takes what the workspace knows by now.
    pub fn learn(&mut self, now: &Now<'_>) {
        self.is_running = now.running;
        self.is_3d = now.doc.is_some_and(Document::is_3d);
        self.is_remote &= now.running;
        let is_other = self.listed != now.listed();
        if is_other {
            self.listed = now.listed();
            self.parents = now.doc.map_or_else(|| Rc::from([]), |doc| doc.entities.iter().map(|node| node.parent).collect());
        }
        if !self.has_chosen(now) {
            self.chosen = Rc::new(now.selected.into_iter().chain(now.also.iter().copied()).collect());
        }
        if !self.has_sets(now) {
            self.sets = now.sets.iter().map(|set| (set.name.clone(), set.paths.len())).collect();
        }
        if self.selected != now.selected {
            self.selected = now.selected;
            self.at = now.selected.map(At::Entity);
        }
        if is_other {
            let (rows, matches) = self.list(now);
            (self.rows, self.matches) = (rows.into(), matches);
        }
        self.renew();
    }

    /// The images of files may be others now.
    pub fn look_again(&mut self) {
        self.renew();
    }

    /// Whether a line shows an image, so that a file is worth another look.
    pub fn has_pictures(&self) -> bool {
        let is_one = |row: &Row| matches!(&row.of, Of::Entity { picture: Some(_), .. });
        !self.is_remote && self.rows.iter().any(is_one)
    }

    /// The lines are made anew from the same rows, each when it comes into sight.
    fn renew(&mut self) {
        self.turn = self.thumbs.turn();
        self.lines = Rc::new(Lines {
            rows: Rc::clone(&self.rows),
            chosen: Rc::clone(&self.chosen),
            thumbs: Rc::clone(&self.thumbs),
        });
    }

    /// What the running game has. Nothing can be done with it from here.
    pub fn set_remote(&mut self, rows: Vec<(usize, String, bool)>) {
        if self.remote_rows != rows {
            self.remote_rows = rows;
            if self.is_remote {
                self.forget();
            }
        }
    }

    /// Goes back to the entities of the file.
    pub fn show_local(&mut self) {
        if std::mem::take(&mut self.is_remote) {
            self.forget();
        }
    }

    pub fn is_remote(&self) -> bool {
        self.is_remote
    }

    pub fn begin_search(&mut self) {
        self.is_searching = true;
        self.asks.keyboard(SEARCH);
    }

    fn end_search(&mut self) {
        self.is_searching = false;
        if !std::mem::take(&mut self.filter).is_empty() {
            self.forget();
        }
    }

    /// Lets somebody type another name over the one of an entity.
    pub fn begin_rename(&mut self, id: usize) {
        if let Some(line) = self.line_of(At::Entity(id)) {
            self.wrong = None;
            self.asks.write(TREE, line, LinePart::Name, &*self.rows[line].name, "Entity name");
            self.asks.keyboard(TREE);
        }
    }

    /// Marks where something of another panel would land, see [`Self::parent_for`].
    pub fn set_landing(&mut self, landing: Option<Landing>) {
        self.landing = landing;
    }

    pub fn landing(&self) -> Option<Landing> {
        self.landing
    }

    /// The entity that something let go over a line becomes a child of, `None` for one beside the outermost, and `Err` where it
    /// can't land.
    pub fn parent_for(&self, line: Option<usize>) -> Result<Option<usize>, ()> {
        let Some(row) = line.and_then(|line| self.rows.get(line)) else {
            return if self.is_remote { Err(()) } else { Ok(None) };
        };
        match &row.of {
            Of::Entity { id, .. } => Ok(Some(*id)),
            // Beside the members of a group.
            Of::Group { members, .. } => Ok(members.first().and_then(|first| *self.parents.get(*first)?)),
            Of::Remote(_) => Err(()),
        }
    }

    /// The entity on a line, for the menu that opens there.
    pub fn entity_on(&self, line: usize) -> Option<usize> {
        match self.rows.get(line)?.of {
            Of::Entity { id, .. } => Some(id),
            _ => None,
        }
    }

    /// Opens what hides an entity and brings it into view.
    pub fn reveal(&mut self, doc: &Document, id: usize) {
        self.end_search();
        self.show_local();
        let mut current = Some(id).filter(|id| *id < doc.entities.len());
        while let Some(index) = current {
            let node = &doc.entities[index];
            if let Some(prefix) = numbered(&node.name) {
                self.expanded.insert(group_key(doc, node.parent, prefix));
            }
            if let Some(parent) = node.parent {
                self.collapsed.remove(&parent);
            }
            current = node.parent;
        }
        self.at = Some(At::Entity(id));
        self.forget();
        self.asks.reveal(TREE);
    }

    fn line_of(&self, wanted: At) -> Option<usize> {
        self.rows.iter().position(|row| row.at() == Some(wanted))
    }

    fn matching(doc: &Document, id: usize, words: &[String]) -> bool {
        let node = &doc.entities[id];
        words.iter().all(|word| {
            if let Some(kind) = word.strip_prefix("t:") {
                let mut kinds = node.components.iter().map(|part| &*part.kind).chain(node.base.as_deref());
                kinds.any(|own| own.to_lowercase().contains(kind))
            } else if let Some(tag) = word.strip_prefix("tag:") {
                tags::of(node, &doc.source).any(|one| one.to_lowercase() == tag)
            } else if let Some(asset) = word.strip_prefix("uses:") {
                uses(doc, node, &asset.trim_matches('"').replace('\\', "/"))
            } else {
                node.name.to_lowercase().contains(word.trim_matches('"'))
            }
        })
    }

    fn list(&self, now: &Now<'_>) -> (Vec<Row>, Option<usize>) {
        if self.is_remote {
            let filter = self.filter.trim().to_lowercase();
            let found = self.remote_rows.iter().filter(|(_, name, _)| name.to_lowercase().contains(&filter));
            let rows: Vec<_> = found.map(|(depth, name, is_on)| Row { name: name.as_str().into(), depth: *depth, of: Of::Remote(*is_on) }).collect();
            let matches = (!filter.is_empty()).then_some(rows.len());
            return (rows, matches);
        }
        let Some(doc) = now.doc else { return (vec![], None) };
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); doc.entities.len()];
        let mut roots = Vec::new();
        for (id, entity) in doc.entities.iter().enumerate() {
            match entity.parent {
                Some(parent) => children[parent].push(id),
                None => roots.push(id),
            }
        }
        let listing = Listing { doc, pictures: now.pictures, children, isolated_out: now.isolated_out.map(Rc::as_ref) };
        // A search lists every match by itself, so that none hides in a group.
        if !self.filter.trim().is_empty() {
            let mut quoted = false;
            let words: Vec<_> = self.filter.split(|ch: char| {
                if ch == '"' {
                    quoted = !quoted;
                }
                ch.is_whitespace() && !quoted
            }).filter(|word| !word.is_empty()).map(str::to_lowercase).collect();
            let mut shown = vec![false; doc.entities.len()];
            let mut matches = 0;
            for id in (0..doc.entities.len()).rev() {
                let matched = Self::matching(doc, id, &words);
                matches += usize::from(matched);
                if shown[id] || matched {
                    shown[id] = true;
                    if let Some(parent) = doc.entities[id].parent {
                        shown[parent] = true;
                    }
                }
            }
            let found = (0..doc.entities.len()).filter(|id| shown[*id]);
            return (found.map(|id| listing.row(id, doc.depth(id), None)).collect(), Some(matches));
        }
        let mut rows = Vec::new();
        self.list_siblings(&listing, None, &roots, 0, &mut rows);
        (rows, None)
    }

    fn list_siblings(&self, listing: &Listing<'_>, parent: Option<usize>, siblings: &[usize], depth: usize, rows: &mut Vec<Row>) {
        let name = |id: usize| listing.doc.entities[id].name.as_str();
        let mut at = 0;
        while at < siblings.len() {
            let prefix = numbered(name(siblings[at]));
            let run = prefix.map_or(1, |prefix| siblings[at..].iter().take_while(|&&id| numbered(name(id)) == Some(prefix)).count());
            let members = &siblings[at..at + run];
            at += run;
            let mut inner = depth;
            if let Some(prefix) = prefix.filter(|_| run >= GROUP) {
                let key = group_key(listing.doc, parent, prefix);
                let is_open = self.expanded.contains(&key);
                let title = prefix.trim_end_matches(['_', '-', ' ', '.']);
                rows.push(Row { name: title.into(), depth, of: Of::Group { key, members: members.into(), is_open } });
                if !is_open {
                    continue;
                }
                inner += 1;
            }
            for &id in members {
                let children = &listing.children[id];
                let is_open = !self.collapsed.contains(&id);
                rows.push(listing.row(id, inner, (!children.is_empty()).then_some(is_open)));
                if is_open {
                    self.list_siblings(listing, Some(id), children, inner + 1, rows);
                }
            }
        }
    }

    fn switch(&mut self, line: usize) {
        let Some(row) = self.rows.get(line) else { return };
        self.at = row.at();
        match self.at {
            Some(At::Entity(id)) if row.is_open().is_some() => {
                if !self.collapsed.remove(&id) {
                    self.collapsed.insert(id);
                }
            }
            Some(At::Group(key)) => {
                if !self.expanded.remove(&key) {
                    self.expanded.insert(key);
                }
            }
            _ => return,
        }
        self.forget();
    }

    fn take(&mut self, line: usize, how: Taken) {
        let Some(row) = self.rows.get(line) else { return };
        self.at = row.at();
        let id = match self.at {
            Some(At::Entity(id)) => id,
            // Nothing is behind the name of a group but what is in it. With the keys for several it stays as it is.
            Some(At::Group(_)) if !matches!(how, Taken::Also | Taken::UpTo) => return self.switch(line),
            _ => return,
        };
        self.wish(match how {
            Taken::Pressed => Wish::Choose(id),
            Taken::Also => Wish::ChooseAlso(id),
            Taken::UpTo => Wish::ChooseUpTo(id),
            Taken::Twice => Wish::Open(id),
            Taken::Entered | Taken::Beside => return self.begin_rename(id),
        });
    }

    fn wish(&mut self, wish: Wish) {
        // A press on another line says that it is chosen, and then that it was taken.
        if self.wishes.last() != Some(&wish) {
            self.wishes.push(wish);
        }
    }

    /// Whether an entity is another one or somewhere in it.
    fn is_in(&self, id: usize, holder: usize) -> bool {
        let up = |id: &usize| self.parents.get(*id).copied().flatten();
        std::iter::successors(Some(id), up).any(|id| id == holder)
    }

    /// Where the entity on a line lands when it is let go over another one, so far down in its line, or below them all.
    fn lands_over(&self, from: usize, over: Option<(usize, f32)>) -> Option<Landing> {
        let id = self.entity_on(from)?;
        let Some((line, down)) = over else { return Some(Landing::All) };
        let Of::Entity { id: target, is_open, .. } = self.rows.get(line)?.of else { return None };
        if self.is_in(target, id) {
            return None;
        }
        Some(match down {
            down if down < QUARTER => Landing::Before(line),
            down if down <= 1.0 - QUARTER => Landing::Line(line),
            // Its children are below it already, so it comes before them.
            _ if is_open == Some(true) => Landing::Before(line + 1),
            _ => Landing::After(line),
        })
    }

    /// Where that is in the scene: the new parent, and the sibling that it would stand before.
    fn place_of(&self, lands: Landing) -> Option<(Option<usize>, Option<usize>)> {
        let entity = |line: usize| match &self.rows.get(line)?.of {
            Of::Entity { id, .. } => Some(*id),
            Of::Group { members, .. } => members.first().copied(),
            Of::Remote(_) => None,
        };
        let parent = |id: usize| self.parents.get(id).copied().flatten();
        Some(match lands {
            Landing::All => (None, None),
            Landing::Line(line) => (Some(entity(line)?), None),
            Landing::Before(line) => {
                let next = entity(line)?;
                (parent(next), Some(next))
            }
            Landing::After(line) => {
                let last = entity(line)?;
                let holder = parent(last);
                (holder, (last + 1..self.parents.len()).find(|other| self.parents[*other] == holder))
            }
        })
    }

    /// Where in the head the button for something new is, for the list that opens below it.
    pub fn add_button(&self) -> usize {
        if self.is_running { 3 } else { 1 }
    }

    pub fn sets_button(&self) -> Option<(&'static str, usize)> {
        (self.is_3d && !self.is_running).then_some((SET_HEAD, 0))
    }

    fn head_tools(&self) -> Vec<Tool> {
        let icon = |id, icon, tip| Tool::new(id, "").with_icon(Some(icon)).with_tip(tip);
        let mut tools = Vec::new();
        if self.is_running {
            tools.push(Tool::choice(REMOTE, "Remote", self.is_remote).with_tip("Entities of the running game"));
            tools.push(Tool::choice(LOCAL, "Local", !self.is_remote).with_tip("Entities of the scene file"));
        }
        tools.push(icon(FIND, Icon::SEARCH, "Search by name, t:Component, tag:value or uses:asset"));
        tools.push(icon(ADD, Icon::ADD, "Add an entity"));
        debug_assert_eq!(tools.iter().position(|tool| tool.id == ADD), Some(self.add_button()));
        tools
    }
}

impl Now<'_> {
    fn listed(&self) -> Option<Listed> {
        let doc = self.doc?;
        Some(Listed { path: doc.path.clone(), revision: doc.revision(), pictures: Rc::as_ptr(self.pictures), isolated: self.isolated_out.cloned() })
    }
}

/// What the rows of a document are made from.
struct Listing<'a> {
    doc: &'a Document,
    pictures: &'a [Option<Rc<Path>>],
    children: Vec<Vec<usize>>,
    isolated_out: Option<&'a HashSet<usize>>,
}

impl Listing<'_> {
    fn row(&self, id: usize, depth: usize, is_open: Option<bool>) -> Row {
        let node = &self.doc.entities[id];
        let picture = self.pictures.get(id).cloned().flatten().filter(|_| node.base.is_none());
        let of = Of::Entity {
            id,
            sign: sign(node, !self.children[id].is_empty()),
            picture,
            is_open,
            differs: differs(node),
            is_seen: node.visible(&self.doc.source),
            is_locked: node.locked(&self.doc.source),
            isolated_out: self.isolated_out.is_some_and(|hidden| hidden.contains(&id)),
        };
        Row { name: node.name.as_str().into(), depth, of }
    }
}

impl ViewModel for SceneTree {
    /// The workspace has the menu, as it is the same one as in the viewport.
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        parts.head(HEAD, "Scene Tree", self.head_tools());
        if self.is_searching || !self.filter.is_empty() {
            parts.field(SEARCH, Field { hint: "Name, t:Component, tag:value or uses:asset", is_search: true, ..Field::new(&self.filter) });
            if let Some(matches) = self.matches.filter(|matches| *matches > 0) {
                let message = if matches == 1 { "1 matching entity".to_owned() } else { format!("{matches} matching entities") };
                parts.words("matches", message, Tone::Neutral);
            }
        }
        let is_empty = self.rows.is_empty();
        if is_empty && self.filter.is_empty() && !self.is_remote && self.listed.is_some() {
            let says = || {
                EmptyState::new(
                    "symbol-class",
                    "Empty scene",
                    "Drag an asset into the viewport, or add an entity with +",
                )
            };
            parts.own(NOTHING, None, says, |_| ());
        } else {
            let lines: Rc<dyn LineSource> = Rc::<Lines>::clone(&self.lines);
            let empty = match (self.is_remote, self.filter.is_empty()) {
                (_, false) => "No matching entities",
                (true, true) => "Waiting for the game",
                (false, true) => "",
            };
            let at = self.at.and_then(|at| self.line_of(at));
            parts.list(TREE, Rows::new(lines).chosen(at).several().landing(self.landing).empty(empty).wrong(self.wrong.clone()));
        }
        if self.sets_button().is_some() {
            let add = Tool::new(ADD, "").with_icon(Some(Icon::ADD)).with_tip("Save selected entities").off(self.selected.is_none());
            let menu = Tool::new(SETS, "").with_icon(Some(Icon::MORE)).with_tip("Selection Sets").off(self.sets.is_empty());
            parts.head(SET_HEAD, "Selection Sets", vec![add, menu]);
            if !self.sets.is_empty() {
                parts.list(SET_ROWS, Rows::new(Rc::new(SetLines(Rc::clone(&self.sets)))).at_most(4));
            }
        }
    }

    fn heard(&mut self, part: &'static str, said: Said, _ctx: &mut EventCtx) {
        match (part, said) {
            (HEAD, Said::Pressed(id)) => match id.as_str() {
                ADD => self.wish(Wish::Add),
                FIND if self.is_searching => self.end_search(),
                FIND => self.begin_search(),
                id => {
                    self.is_remote = id == REMOTE;
                    self.forget();
                }
            },
            (SET_HEAD, Said::Pressed(id)) if id == ADD => self.wish(Wish::SaveSet),
            (SET_HEAD, Said::Pressed(id)) if id == SETS => self.wish(Wish::SelectionSets),
            (SET_ROWS, Said::Took(line, Taken::Pressed | Taken::Entered)) => self.wish(Wish::RecallSet(line)),
            (SET_ROWS, Said::Tool(line, _)) => self.wish(Wish::ManageSet(line)),
            (SEARCH, Said::Typed(text)) => {
                self.filter = text;
                self.is_searching = true;
                self.forget();
                self.asks.top(TREE);
            }
            (SEARCH, Said::Entered) => self.asks.keyboard(TREE),
            (TREE, Said::Chose(Some(line))) => {
                self.at = self.rows.get(line).and_then(Row::at);
                if let Some(At::Entity(id)) = self.at {
                    self.wish(Wish::Choose(id));
                }
            }
            (TREE, Said::Took(line, how)) => self.take(line, how),
            (TREE, Said::Switched(line)) => {
                // The arrow of a line leaves what is chosen as it is.
                if let Some(id) = self.entity_on(line)
                    && self.wishes.last() == Some(&Wish::Choose(id))
                {
                    self.wishes.pop();
                }
                self.switch(line);
            }
            (TREE, Said::Tool(line, which)) => {
                if let Some(id) = self.entity_on(line) {
                    let isolated_out = matches!(self.rows.get(line).map(|row| &row.of), Some(Of::Entity { isolated_out: true, .. }));
                    self.wish(match which {
                        0 if isolated_out => Wish::ExitIsolate,
                        0 => Wish::Show(id),
                        _ => Wish::Lock(id),
                    });
                }
            }
            (TREE, Said::Writing(name)) => self.wrong = name.trim().is_empty().then(|| "Entity name required".to_owned()),
            (TREE, Said::Wrote(line, name)) => {
                if let Some(id) = self.entity_on(line) {
                    self.wish(Wish::Rename(id, name));
                }
                self.wrong = None;
            }
            (TREE, Said::GaveUp) => self.wrong = None,
            (TREE, Said::Dropped { lands, keys, .. }) => {
                let id = self.at.and_then(|at| self.line_of(at)).and_then(|from| self.entity_on(from));
                if let Some((id, (parent, before))) = id.zip(self.place_of(lands)) {
                    self.wish(Wish::Move { id, parent, before, keeps_numbers: keys.alt });
                }
            }
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn key(&mut self, spot: Spot, key: Key, _mods: Modifiers, _ctx: &mut EventCtx) -> bool {
        if key == Key::Escape && spot == Spot::Field(SEARCH) {
            self.end_search();
            self.asks.keyboard(TREE);
            return true;
        }
        false
    }

    fn carries(&self, _list: &'static str, line: usize) -> Option<String> {
        self.entity_on(line)?;
        Some(self.rows[line].name.to_string())
    }

    fn lands_at(&self, _list: &'static str, over: Option<(usize, f32)>, _copies: bool) -> Option<Landing> {
        self.lands_over(self.line_of(self.at?)?, over)
    }
}

#[cfg(test)]
mod tests;
