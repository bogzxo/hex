//! What a game loads of the open scene near the camera and what always, and why. The engine decides it, for a game and here alike.
//! That takes a while in a scene of many square kilometers, so a thread of its own does it, for the newest scene only.
//! What of such a scene is loaded here is in [`parts`], and what a save prepares for the game in [`for_game`].

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::Arc;
use std::time::{Duration, Instant};

use horizon::assets2d::{EntitySpec, Loading, SceneSpec};
use horizon::hidl::uses::{ScriptUses, Spot};
use horizon::scene3d::streaming::authored::{CellInfo, Decision, Key, Plan, Why, plan};

use self::parts::{Job, Part};
use super::document::{Document, SCATTER};

mod for_game;
pub(super) mod parts;

/// So long nothing may change before the scene is looked at again, since somebody may be dragging something.
const SETTLES: Duration = Duration::from_millis(300);
/// A script that is longer says nothing here, as in the Inspector.
const LONGEST: u64 = 512 * 1024;
pub(super) const GROUND: &str = "Terrain3D";
pub(super) const AREA: &str = "Area3D";

/// How the open scene is cut into cells, as far as that is known.
#[derive(Default)]
pub(super) struct Cells {
    /// The scene that all of this is about.
    path: PathBuf,
    wanted: Option<Wanted>,
    /// When it may begin with what is wanted.
    due: Option<Instant>,
    /// How often a file changed that can name an entity.
    files: u64,
    at_work: Option<Receiver<(Planned, Option<Names>)>>,
    names: Option<Names>,
    planned: Option<Arc<Planned>>,
    /// What is loaded of the large scenes that were open.
    parts: HashMap<PathBuf, Part>,
    job: Option<Job>,
    /// Cooks for the game what the last save changed.
    game_job: Option<Job>,
    /// The roots that were chosen last, whose cells are loaded.
    chosen: Vec<String>,
    /// Whether the files had what the scene has when that was asked last.
    is_saved: bool,
    /// Something else is loaded than what the view and the map show.
    is_other_part: bool,
}

struct Wanted {
    scene: Arc<SceneSpec>,
    files: u64,
}

/// What the scripts name, and what it was read from.
#[derive(Clone)]
struct Names {
    files: u64,
    layouts: Vec<String>,
    uses: Arc<ScriptUses>,
}

/// A scene as it was read, and its cells.
pub(super) struct Planned {
    scene: Arc<SceneSpec>,
    pub plan: Plan,
    /// The cells of a large scene.
    cells: BTreeMap<Key, Cell>,
}

struct Cell {
    info: CellInfo,
    /// The entities that are in this cell only, each with everything below it, by their places at the root of the scene and in an area
    /// there. A terrain that [is split](is_split) isn't among them.
    roots: Vec<Box<[usize]>>,
    /// Another one with each change of what is in the cell, apart from the heights of a terrain.
    mark: u64,
    /// The meshes that it is in from afar, this one first and then each larger one.
    branch: Vec<Key>,
}

/// Why an entity is loaded as it is, for the line below `loading`.
pub(super) struct Reason {
    pub says: String,
    pub more: String,
    /// The line of a script or a layout that is the reason.
    pub at: Option<Spot>,
}

impl Cells {
    /// A script, a layout or a list of them is another one.
    pub fn files_changed(&mut self) {
        self.files += 1;
    }

    pub fn planned(&self) -> Option<&Arc<Planned>> {
        self.planned.as_ref()
    }

    /// Goes on with the plan of `scene`. `scripts` gives the root of the project and its scripts, once they are read. Returns whether
    /// the plan is another one, and when to ask again.
    pub fn tick(
        &mut self,
        path: &Path,
        scene: Option<&Arc<SceneSpec>>,
        scripts: impl FnOnce() -> (PathBuf, Vec<PathBuf>),
    ) -> (bool, Option<Duration>) {
        let mut news = false;
        if self.path != path || scene.is_none() {
            path.clone_into(&mut self.path);
            (self.wanted, self.due, self.at_work, self.job, self.game_job) = (None, None, None, None, None);
            news = self.planned.take().is_some();
            self.is_other_part = true;
        }
        let Some(scene) = scene else { return (news, None) };
        let is_other = self.wanted.as_ref().is_none_or(|wanted| wanted.files != self.files || !Arc::ptr_eq(&wanted.scene, scene));
        if is_other {
            // The first plan of a scene doesn't wait for anybody.
            let wait = if self.wanted.is_some() { SETTLES } else { Duration::ZERO };
            self.wanted = Some(Wanted { scene: scene.clone(), files: self.files });
            self.due = Some(Instant::now() + wait);
        }
        match self.at_work.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => {}
            Some(Err(TryRecvError::Disconnected)) => self.at_work = None,
            Some(Ok((planned, names))) => {
                (self.at_work, self.names) = (None, names.or(self.names.take()));
                (self.planned, news) = (Some(Arc::new(planned)), true);
            }
        }
        let Some(due) = self.due else { return (news, None) };
        let left = due.saturating_duration_since(Instant::now());
        // The one at work wakes the window when it has ended.
        if left.is_zero() && self.at_work.is_none() {
            self.due = None;
            self.begin(scripts());
        }
        (news, self.due.map(|_| left).filter(|left| !left.is_zero()))
    }

    fn begin(&mut self, (root, scripts): (PathBuf, Vec<PathBuf>)) {
        let Some(wanted) = &self.wanted else { return };
        let (scene, files, known) = (wanted.scene.clone(), wanted.files, self.names.clone());
        let (tell, told) = channel();
        let work = move || {
            _ = tell.send(Planned::new(scene, files, known, &root, &scripts));
            drop(tell);
            crate::answers::wake();
        };
        // Without a thread nothing says why something is loaded, and everything is.
        self.at_work = std::thread::Builder::new().name("cells of the scene".into()).spawn(work).ok().map(|_| told);
    }
}

impl Planned {
    fn new(scene: Arc<SceneSpec>, files: u64, known: Option<Names>, root: &Path, scripts: &[PathBuf]) -> (Self, Option<Names>) {
        let whole = plan(&scene, &ScriptUses::default());
        if !whole.streamed {
            return (Self { scene, plan: whole, cells: BTreeMap::new() }, None);
        }
        let layouts = scene.layouts();
        let names = known.filter(|known| known.files == files && known.layouts == layouts).unwrap_or_else(|| {
            let uses = Arc::new(read(root, scripts, &layouts));
            Names { files, layouts, uses }
        });
        let plan = plan(&scene, &names.uses);
        let cells = cells(&scene, &plan, root);
        (Self { scene, plan, cells }, Some(names))
    }

    /// What was decided for an entity of the document. Entities go by their names from the root of the scene down, since the document
    /// may have changed since, and the first of a name counts.
    pub fn decision(&self, document: &Document, id: usize) -> Option<&Decision> {
        let mut above = vec![document.entities.get(id)?];
        while let Some(parent) = above.last().and_then(|entity| entity.parent) {
            above.push(&document.entities[parent]);
        }
        let (mut path, mut level) = (Vec::with_capacity(above.len()), &self.scene.entities);
        for entity in above.iter().rev() {
            let at = level.iter().position(|spec| spec.name == entity.name)?;
            path.push(at);
            level = &level[at].children;
        }
        self.plan.decision(&path)
    }

    /// Why the entity is loaded as it is. `None` where that needs no words, as in a scene that is loaded as a whole.
    pub fn reason(&self, document: &Document, id: usize) -> Option<Reason> {
        if !self.plan.streamed {
            return None;
        }
        reason(self.decision(document, id)?)
    }
}

/// What the scripts and layouts of a project name in its scenes.
fn read(root: &Path, scripts: &[PathBuf], layouts: &[String]) -> ScriptUses {
    let text = |path: &Path| {
        let is_short = std::fs::metadata(path).is_ok_and(|file| file.len() <= LONGEST);
        is_short.then(|| std::fs::read_to_string(path).ok()).flatten()
    };
    let inside = |path: &Path| path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/");
    let mut scripts: Vec<_> = scripts.iter().filter_map(|path| Some((inside(path), text(path)?))).collect();
    // The first one that names something is the one that is told.
    scripts.sort_unstable();
    let scripts = scripts.iter().map(|(path, text)| (&**path, &**text));
    ScriptUses::with_layouts(scripts, layouts.iter().cloned(), |path| text(&root.join(path)))
}

/// Whether an entity can have children in cells of their own. Whether it has, [`Plan::opens`] says.
pub(super) fn can_open(entity: &EntitySpec) -> bool {
    has(entity, AREA) || has(entity, SCATTER)
}

pub(super) fn has(entity: &EntitySpec, component: &str) -> bool {
    entity.components.iter().any(|own| own.type_name == component)
}

/// The models that an entity shows, with everything below it.
fn models<'s>(entity: &'s EntitySpec, take: &mut dyn FnMut(&'s str)) {
    let shows = entity.components.iter().filter(|component| matches!(&*component.type_name, "Mesh3D" | "PlantKind3D"));
    for (name, value) in shows.flat_map(|component| &component.properties) {
        if let Some(path) = value.as_str().filter(|path| name.eq_ignore_ascii_case("asset") && !path.is_empty()) {
            take(path);
        }
    }
    entity.children.iter().for_each(|child| models(child, take));
}

/// What goes into a cell as one: the entities at the root of the scene, and for an area or a scattered group those in it.
fn units<'s>(scene: &'s SceneSpec, plan: &'s Plan) -> impl Iterator<Item = (Box<[usize]>, &'s EntitySpec)> {
    scene.entities.iter().enumerate().flat_map(|(at, entity)| {
        let opens = plan.opens(at);
        let own = (!opens).then(|| (Box::from([at]), entity));
        let inner = entity.children.iter().filter(move |_| opens).enumerate();
        own.into_iter().chain(inner.map(move |(inner, entity)| (Box::from([at, inner]), entity)))
    })
}

/// Whether what is at this place is a terrain that is loaded section by section. One without a file of heights, or with something below
/// it, is in one cell as a whole.
fn is_split(plan: &Plan, at: &[usize]) -> bool {
    plan.keys(at).iter().any(|key| plan.sections(at, *key).next().is_some())
}

fn cells(scene: &SceneSpec, plan: &Plan, root: &Path) -> BTreeMap<Key, Cell> {
    /// Takes what is written to it.
    #[derive(Clone)]
    struct Mark(DefaultHasher);
    impl std::fmt::Write for Mark {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            text.hash(&mut self.0);
            Ok(())
        }
    }
    let mut cells: BTreeMap<_, _> = plan.cells.iter().map(|info| (info.key, (info, Vec::new(), Mark(DefaultHasher::new())))).collect();
    let mut written = HashMap::new();
    for (at, entity) in units(scene, plan) {
        let above = at.get(1).map(|_| &scene.entities[at[0]].transform3d);
        if is_split(plan, &at) {
            let ground = format!("{above:?}{entity:?}");
            for key in plan.keys(&at) {
                if let Some((.., mark)) = cells.get_mut(key) {
                    ground.hash(&mut mark.0);
                }
            }
            continue;
        }
        let [key] = plan.keys(&at) else { continue };
        let Some((_, roots, mark)) = cells.get_mut(key) else { continue };
        _ = std::fmt::Write::write_fmt(mark, format_args!("{above:?}"));
        roots.push(at);
        _ = std::fmt::Write::write_fmt(mark, format_args!("{entity:?}"));
        models(entity, &mut |path| {
            let modified = |path: &str| std::fs::metadata(root.join(path)).and_then(|file| file.modified()).ok();
            written.entry(path).or_insert_with(|| modified(path)).hash(&mut mark.0);
        });
    }
    let cell = |(key, (info, roots, mark)): (Key, (&CellInfo, _, Mark))| (key, Cell { info: info.clone(), roots, mark: mark.0.finish(), branch: plan.proxy_branch(key) });
    cells.into_iter().map(cell).collect()
}

fn reason(decision: &Decision) -> Option<Reason> {
    let when = if decision.loading == Loading::Near { "Near" } else { "Always" };
    let place = |spot: &Spot| spot.file.rsplit('/').next().unwrap_or(&spot.file).to_owned();
    let named = |says: String, what: String, spot: &Spot| Reason {
        says: format!("{when}, {says}"),
        more: format!("{}, line {}: {what}\nClick to open", spot.file, spot.line),
        at: Some(spot.clone()),
    };
    let plain = |says: String, more: &str| Reason { says: format!("{when}, {says}"), more: more.to_owned(), at: None };
    Some(match &decision.why {
        Why::SmallScene | Why::Set => return None,
        Why::Still => plain("static object".to_owned(), "Static objects are loaded with the cell they are in"),
        Why::Named { name, spot } => named(format!("{} names it", place(spot)), format!("names `{name}`"), spot),
        Why::Tag { tag, spot } => named(format!("{} queries {tag}", place(spot)), format!("queries the tag `{tag}`"), spot),
        Why::Kind { kind, spot } => named(format!("{} queries {kind}", place(spot)), format!("queries all `{kind}`"), spot),
        Why::RunsScript { component } => plain(format!("runs {component}"), "Entities that run a script are always loaded"),
        Why::Component { component } => plain(format!("has {component}"), "Only static components are loaded in cells"),
        Why::Field { entity, component } => plain(format!("set in {entity}"), &format!("A field of {component} on {entity} has the name of this entity")),
        Why::Contains { child } => plain(format!("because of {child}"), "An entity is loaded together with its children"),
        Why::Within { parent } => plain(format!("with {parent}"), "An entity is loaded together with its parent"),
    })
}

#[cfg(test)]
pub(in crate::engine) mod tests {
    use super::*;

    pub fn planned(scene: &str, script: &str) -> (Planned, Document) {
        let spec = Arc::new(SceneSpec::parse(scene).unwrap());
        let known = Names { files: 1, layouts: vec![], uses: Arc::new(ScriptUses::of([("scripts/Gate.hor", script)])) };
        let (planned, _) = Planned::new(spec, 1, Some(known), Path::new("."), &[]);
        (planned, Document::parse("Valley.scene.hor".into(), scene.to_owned()).unwrap())
    }

    pub const SCENE: &str = "scene 3d
entity Tower { position: (900, 0, 0), PrototypeBlock3D block {}, entity Lamp { OmniLight3D light {} } }
entity Rock { position: (-900, 0, 0), PrototypeBlock3D block {} }
entity Crate { RigidBody3D body {} }
entity Bell { loading: always, PrototypeBlock3D block {} }
";

    #[test]
    fn an_entity_says_why_it_is_loaded() {
        let (planned, document) = planned(SCENE, "namespace Valley;\nbehaviour Gate {\n    on ready { scene.Tower.enabled = false; }\n}\n");
        let of = |name: &str| {
            let id = document.entities.iter().position(|entity| entity.name == name).unwrap();
            planned.reason(&document, id).map(|reason| (reason.says, reason.at.map(|spot| spot.line)))
        };
        assert_eq!(of("Tower"), Some(("Always, Gate.hor names it".to_owned(), Some(3))));
        assert_eq!(of("Lamp"), Some(("Always, with Tower".to_owned(), None)));
        assert_eq!(of("Rock"), Some(("Near, static object".to_owned(), None)));
        assert_eq!(of("Crate"), Some(("Always, has RigidBody3D".to_owned(), None)));
        assert_eq!(of("Bell"), None, "somebody has set it");
    }

    #[test]
    fn a_small_scene_needs_no_reasons() {
        let (planned, document) = planned("scene 3d\nentity Rock { PrototypeBlock3D block {} }\n", "");
        assert!(!planned.plan.streamed);
        assert!(planned.reason(&document, 0).is_none());
    }

    #[test]
    fn the_plan_follows_the_scene_and_the_files() {
        let mut cells = Cells::default();
        let path = Path::new("Valley.scene.hor");
        let until_there = |cells: &mut Cells, scene: &Arc<SceneSpec>| {
            let began = Instant::now();
            while !cells.tick(Path::new("Valley.scene.hor"), Some(scene), || (PathBuf::from("."), vec![])).0 {
                assert!(began.elapsed() < Duration::from_secs(10), "no plan");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let scene = Arc::new(SceneSpec::parse(SCENE).unwrap());
        until_there(&mut cells, &scene);
        assert!(cells.planned().unwrap().plan.streamed);
        assert_eq!(cells.tick(path, Some(&scene), || unreachable!("nothing is new")), (false, None));
        cells.files_changed();
        let (news, wait) = cells.tick(path, Some(&scene), || unreachable!("it waits first"));
        assert!(!news && wait.is_some());
        until_there(&mut cells, &scene);
        assert!(cells.tick(path, None, || unreachable!()).0, "no scene is open");
        assert!(cells.planned().is_none());
    }
}
