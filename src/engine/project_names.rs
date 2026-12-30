//! The names that the files of a project share: its tags, its kinds of markers and their fields, and the presets of its
//! environment. What names them is read
//! on a thread, and a name changes in every file at once, as one step back.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::SystemTime;

use hidl_compiler::gameplay::{self, Declared, schema};
use hidl_compiler::markers;
use hidl_compiler::world::{self, Surroundings};
use hidl_syntax::{Ast, NodeKind, TokenKind};

use super::assets_dock::Category;
use super::document::{Document, Field, FileChange, script_enums, unquote};
use super::prefabs;
use super::presets3d::Presets;
use horizon::assets3d::AssetPath;
use horizon::components3d::{Garments3D, Materials3D};
use horizon::scene::World;
use super::tags::{self, TAGS};

/// The texts of the material files and the garments of a project, and what the engine reads in them.
#[derive(Clone, Debug, Default)]
pub(super) struct Looks(Arc<BTreeMap<String, String>>, Arc<(Materials3D, Garments3D)>);

impl Looks {
    fn new(texts: BTreeMap<String, String>) -> Self {
        let places: Vec<_> = texts.keys().cloned().collect();
        // What is wrong in one is told where it is opened.
        let read = |path: &str| texts.get(path).cloned().ok_or_else(|| format!("File not found: {path}"));
        let read = (Materials3D::load(&places, read).0, Garments3D::load(&places, read).0);
        Self(Arc::new(texts), Arc::new(read))
    }

    /// The files as they are written, by their places in the project.
    pub fn texts(&self) -> &BTreeMap<String, String> {
        &self.0
    }

    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.1, &other.1)
    }

    fn garments(&self) -> &Garments3D {
        let (_, garments) = &*self.1;
        garments
    }

    /// Lets a scene know them.
    pub fn provide(&self, world: &mut World) {
        let (materials, garments) = &*self.1;
        materials.clone().provide(world);
        garments.clone().provide(world);
    }
}

/// A file larger than this names nothing that is looked for.
const LARGEST: usize = 4 << 20;

/// An entity of a scene or prefab of the project that has a kind of marker or a tag.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Listed {
    /// The names that lead to it from the top.
    pub path: Vec<String>,
    /// The line it starts on, counted from 0.
    pub line: usize,
    pub tags: Vec<String>,
    /// Its components of scripts: what each is called, its kind, and what is written in it.
    pub kinds: Vec<Mark>,
}

/// A component of a script on an entity.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Mark {
    pub kind: String,
    pub fields: Vec<(String, String)>,
}

/// A component of a script that has a `@marker`.
#[derive(Clone, Debug)]
pub(super) struct KindOf {
    pub kind: markers::Kind,
    pub file: PathBuf,
}

/// A behaviour that belongs to a kind of marker: all that it expects is what such a marker has.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Rule {
    pub name: String,
    /// What each part of the entity has to be called, and what it is.
    pub expects: Vec<(String, String)>,
}

/// What one file of the project names.
#[derive(Debug, Default)]
pub(super) struct FileNames {
    /// The tags it gives or asks for, each as often as it stands there.
    pub tags: Vec<String>,
    /// Every word of a script, for whether it says the name of a kind.
    words: BTreeSet<String>,
    pub entities: Vec<Listed>,
    materials: BTreeSet<AssetPath>,
    garments: BTreeSet<AssetPath>,
    prefabs: BTreeSet<String>,
}

pub(super) type MaterialScenes = Arc<BTreeMap<AssetPath, Vec<PathBuf>>>;

/// The files of a project with what they name.
#[derive(Clone, Debug, Default)]
pub(super) struct Index {
    /// The tags that `project.hor` declares, in its order.
    pub tags: Vec<String>,
    pub kinds: Vec<KindOf>,
    /// The behaviours that a scene can give to any entity which has the parts that they expect.
    pub rules: Vec<Rule>,
    pub files: BTreeMap<PathBuf, Arc<FileNames>>,
    pub presets: Presets,
    /// The material files and the garments, by their places in the project.
    pub looks: Looks,
    pub material_scenes: MaterialScenes,
    stamps: HashMap<PathBuf, Stamp>,
    /// What the scripts declared when the scenes were read with them.
    declared: Arc<(Declared, BTreeMap<String, gameplay::Place>)>,
}

type Stamp = (Option<SystemTime>, u64);

impl Index {
    pub fn kind(&self, name: &str) -> Option<&KindOf> {
        self.kinds.iter().find(|kind| kind.kind.name == name)
    }

    fn of(&self, category: Category) -> impl Iterator<Item = (&PathBuf, &Arc<FileNames>)> {
        self.files.iter().filter(move |(path, _)| Category::path(path) == Some(category))
    }

    /// What a document that is open has now, with the numbers of its entities.
    pub fn listed(&self, doc: &Document) -> Vec<(usize, Listed)> {
        listed(doc, &self.declared.1)
    }

    /// Whether a script asks for a tag.
    pub fn asks_tag(&self, tag: &str) -> bool {
        self.of(Category::Scripts).any(|(_, file)| file.tags.iter().any(|one| one == tag))
    }

    /// Whether a script says the name of a kind anywhere but where it is declared.
    pub fn asks_kind(&self, name: &str) -> bool {
        self.of(Category::Scripts).any(|(_, file)| file.words.contains(name))
    }

    /// How often a tag stands in the scenes and prefabs, and how often in scripts.
    pub fn uses(&self, tag: &str) -> (usize, usize) {
        let count = |file: &Arc<FileNames>| file.tags.iter().filter(|one| *one == tag).count();
        let of = |category| self.of(category).map(|(_, file)| count(file)).sum::<usize>();
        (of(Category::Scenes) + of(Category::Prefabs), of(Category::Scripts))
    }

    /// Reads the files, those anew that were written since `self`. `shown` has the text of the open document, which may
    /// not be on the disk yet.
    fn read(&self, root: &Path, files: &[PathBuf], shown: Option<&(PathBuf, String)>) -> Self {
        let mut new = Self::default();
        let mut changed: Vec<(PathBuf, String)> = vec![];
        for path in files.iter().filter(|path| path.extension().is_some_and(|end| end == "hor")) {
            let held = shown.filter(|(open, _)| open == path);
            let stamp = std::fs::metadata(path).map_or((None, 0), |file| (file.modified().ok(), file.len()));
            let known = self.files.get(path).filter(|_| held.is_none() && self.stamps.get(path) == Some(&stamp));
            match known {
                Some(known) => drop(new.files.insert(path.clone(), Arc::clone(known))),
                None => {
                    let text = held.map(|(_, text)| text.clone()).or_else(|| std::fs::read_to_string(path).ok());
                    changed.extend(text.filter(|text| text.len() < LARGEST).map(|text| (path.clone(), text)));
                }
            }
            // The next look reads the shown one from the disk again.
            if held.is_none() {
                new.stamps.insert(path.clone(), stamp);
            }
        }
        let manifest = std::fs::read_to_string(root.join("project.hor")).unwrap_or_default();
        new.tags = horizon::assets2d::project_tags(&manifest);

        let is_preset = |path: &&PathBuf| Category::path(path) == Some(Category::Environments);
        let read = |path: &PathBuf| Some((path.clone(), std::fs::read_to_string(path).ok().filter(|text| text.len() < LARGEST)?));
        let presets = Presets::of_files(files.iter().filter(is_preset).filter_map(read).collect());
        // The tab that shows them is built again only for others.
        new.presets = if presets.is_like(&self.presets) { self.presets.clone() } else { presets };

        let is_look = |path: &&PathBuf| matches!(Category::path(path), Some(Category::Materials | Category::Garments | Category::Outfits));
        let place = |path: &Path| path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/");
        let texts: BTreeMap<_, _> = files.iter().filter(is_look).filter_map(read).map(|(path, text)| (place(&path), text)).collect();
        new.looks = if texts == *self.looks.0 { self.looks.clone() } else { Looks::new(texts) };

        let (mut declared, mut types) = (Declared::default(), BTreeMap::new());
        let is_script = |path: &Path| Category::path(path) == Some(Category::Scripts);
        let mut asts = vec![];
        for path in files.iter().filter(|path| is_script(path)) {
            let text = changed.iter().find(|(other, _)| other == path).map(|(_, text)| text.clone());
            let Some(text) = text.or_else(|| std::fs::read_to_string(path).ok()).filter(|text| text.len() < LARGEST) else {
                continue;
            };
            let ast = hidl_syntax::parse(&text, Default::default()).ast;
            types.extend(world::component_types(&ast));
            declared.enums.extend(script_enums(&text));
            asts.push((path, ast));
        }
        for (path, ast) in asts {
            if !new.files.contains_key(path) {
                new.files.insert(path.clone(), Arc::new(of_script(&ast)));
            }
            let kinds = markers::kinds(&ast, &declared.enums).into_iter();
            new.kinds.extend(kinds.map(|kind| KindOf { kind, file: path.clone() }));
            new.rules.extend(rules(&ast));
        }
        new.kinds.sort_by(|a, b| a.kind.name.cmp(&b.kind.name));
        new.declared = Arc::new((declared, types));
        // Another field of a script may take tags now, so the scenes are read again with it.
        let is_same = *new.declared == *self.declared;
        for path in files.iter().filter(|path| matches!(Category::path(path), Some(Category::Scenes | Category::Prefabs))) {
            if is_same && new.files.contains_key(path) {
                continue;
            }
            let text = changed.iter().find(|(other, _)| other == path).map(|(_, text)| text.clone());
            let text = text.or_else(|| std::fs::read_to_string(path).ok()).filter(|text| text.len() < LARGEST);
            if let Some(text) = text {
                new.files.insert(path.clone(), Arc::new(of_document(path, text, &new.declared)));
            }
        }
        let material_scenes = new.find_material_scenes(root);
        new.material_scenes = if material_scenes == *self.material_scenes { self.material_scenes.clone() } else { Arc::new(material_scenes) };
        new
    }

    fn find_material_scenes(&self, root: &Path) -> BTreeMap<AssetPath, Vec<PathBuf>> {
        let mut scenes = BTreeMap::<_, Vec<_>>::new();
        let mut prefabs = BTreeMap::<String, Option<PathBuf>>::new();
        for (scene, names) in self.of(Category::Scenes) {
            let mut scene_materials = BTreeSet::new();
            let mut pending = vec![names.as_ref()];
            let mut visited = BTreeSet::new();
            while let Some(names) = pending.pop() {
                scene_materials.extend(names.materials.iter().cloned());
                scene_materials.extend(names.garments.iter().filter_map(|path| self.looks.garments().get(path).map(|file| file.fabric.clone()))
                    .filter(|fabric| !fabric.is_empty()));
                for base in &names.prefabs {
                    let path = prefabs.entry(base.clone()).or_insert_with(|| super::prefabs::locate(root, base).ok());
                    if let Some(path) = path.as_ref().filter(|path| visited.insert((*path).clone())) {
                        pending.extend(self.files.get(path).map(Arc::as_ref));
                    }
                }
            }
            for material in scene_materials {
                scenes.entry(material).or_default().push(scene.clone());
            }
        }
        scenes
    }
}

fn parsed(text: &str) -> Arc<Ast> {
    hidl_syntax::parse(text, Default::default()).ast
}

/// The words of a file, each with its place and with the text before it that is no space.
fn words(ast: &Ast) -> impl Iterator<Item = (Range<usize>, &str, &str)> {
    let tokens = ast.tokens.iter().filter(|token| !token.kind.is_trivia());
    let mut before = "";
    tokens.filter_map(move |token| {
        let text = token.span.text(ast.source()).unwrap_or_default();
        let last = std::mem::replace(&mut before, text);
        (token.kind == TokenKind::Word).then_some((token.span.start..token.span.end, text, last))
    })
}

/// The places of the tags in a script. A variable of it that is called like one isn't one.
fn tags_in_script(ast: &Ast) -> Vec<(Range<usize>, String)> {
    let named = gameplay::names_in_script(ast).into_iter().filter(|named| named.of == "tag");
    let named: Vec<_> = named.collect();
    if named.is_empty() {
        return vec![];
    }
    // Whatever is declared counts in the function, the class or the file that it stands in.
    let holds = |kind: NodeKind| {
        matches!(kind, NodeKind::Function | NodeKind::Lambda | NodeKind::Class | NodeKind::Shape | NodeKind::File | NodeKind::For)
    };
    let declares = |kind: NodeKind| {
        use NodeKind::*;
        matches!(kind, Parameter | Let | Var | Const | Field | Pattern | For | Function | Class | Shape)
    };
    let scope = |inner: hidl_syntax::Span| {
        let around = ast.nodes.iter().filter(|node| {
            holds(node.kind) && node.span.start <= inner.start && inner.end <= node.span.end && node.name != Some(inner)
        });
        around.map(|node| node.span).min_by_key(|span| span.end - span.start)
    };
    let own: Vec<_> = (ast.nodes.iter())
        .filter(|node| declares(node.kind))
        .filter_map(|node| Some((node.name?.text(ast.source())?, scope(node.name?)?)))
        .collect();
    let is_free = |at: usize, name: &str| {
        !own.iter().any(|(other, scope)| *other == name && (scope.start..scope.end).contains(&at))
    };
    let free = named.into_iter().filter(|named| is_free(named.span.start, &named.name));
    free.map(|named| (named.span.start..named.span.end, named.name)).collect()
}

fn tags_in_document(ast: &Ast, (declared, types): &(Declared, BTreeMap<String, gameplay::Place>)) -> Vec<(Range<usize>, String)> {
    let around = Surroundings { declared, types, entity: &|_| None, missing: &|_| None, names: None };
    let named = world::names_in_document(ast, &around).into_iter().filter(|named| named.of == "tag");
    named.map(|named| (named.span.start..named.span.end, named.name)).collect()
}

/// The behaviours of a script that expect something, and need nothing else said when they are given to an entity.
fn rules(ast: &Ast) -> Vec<Rule> {
    let text = |span: Option<hidl_syntax::Span>| span?.text(ast.source());
    let below = |id: usize, kind: NodeKind| ast.nodes[id].children.iter().copied().filter(move |&id| ast.nodes[id].kind == kind);
    let is_behaviour = |&id: &usize| ast.nodes[id].kind == NodeKind::Class && text(ast.nodes[id].operator) == Some("behaviour");
    let rule = |id: usize| {
        let has_default = |id: usize| ast.nodes[id].children.iter().any(|&id| !matches!(ast.nodes[id].kind, NodeKind::Annotation | NodeKind::Type));
        // One for a prefab is that prefab's own.
        if below(id, NodeKind::Reference).next().is_some() || !below(id, NodeKind::Parameter).all(has_default) {
            return None;
        }
        let fields = below(id, NodeKind::Contract).flat_map(|id| below(id, NodeKind::Field));
        let part = |id: usize| {
            let ty = below(id, NodeKind::Type).next()?;
            Some((text(ast.nodes[id].name)?.to_owned(), ast.nodes[ty].span.text(ast.source())?.trim().to_owned()))
        };
        let expects = fields.map(part).collect::<Option<Vec<_>>>()?;
        (!expects.is_empty()).then_some(Rule { name: text(ast.nodes[id].name)?.to_owned(), expects })
    };
    ast.nodes[ast.root].children.iter().copied().filter(is_behaviour).filter_map(rule).collect()
}

fn of_script(ast: &Ast) -> FileNames {
    let is_declared = |at: &Range<usize>| ast.nodes.iter().any(|node| {
        node.kind == NodeKind::Shape && node.name.is_some_and(|name| name.start == at.start)
    });
    FileNames {
        tags: tags_in_script(ast).into_iter().map(|(_, name)| name).collect(),
        words: (words(ast))
            .filter(|(_, word, _)| word.starts_with(|first: char| first.is_uppercase()))
            .filter(|(at, ..)| !is_declared(at))
            .map(|(_, word, _)| word.to_owned())
            .collect(),
        entities: vec![],
        ..FileNames::default()
    }
}

fn of_document(path: &Path, text: String, declared: &(Declared, BTreeMap<String, gameplay::Place>)) -> FileNames {
    let tags = tags_in_document(&parsed(&text), declared).into_iter().map(|(_, name)| name).collect();
    let mut names = FileNames { tags, ..FileNames::default() };
    if let Ok(doc) = Document::parse_alone(path.to_owned(), text) {
        names.entities = listed(&doc, &declared.1).into_iter().map(|(_, listed)| listed).collect();
        for entity in &doc.entities {
            names.prefabs.extend(entity.base.iter().cloned());
            for component in &entity.components {
                let is_garment = component.kind == "Garment3D";
                for field in component.fields.iter().filter(|field| field.name == "material" || (is_garment && field.name == "garment")) {
                    let value = unquote(&doc.source[field.value.clone()]);
                    if field.name == "material" && value.ends_with(".material.hor") {
                        names.materials.insert(AssetPath::new(&value));
                    } else if is_garment && field.name == "garment" {
                        names.garments.insert(AssetPath::new(&value));
                    }
                }
            }
        }
    }
    names
}

/// The entities of a document that have a tag or a component of a script.
fn listed(doc: &Document, types: &BTreeMap<String, gameplay::Place>) -> Vec<(usize, Listed)> {
    let lines = doc.entity_lines();
    let mut paths: Vec<Vec<String>> = Vec::with_capacity(doc.entities.len());
    let mut out = vec![];
    for (index, (entity, line)) in doc.entities.iter().zip(lines).enumerate() {
        let above = entity.parent.map(|parent| paths[parent].clone()).unwrap_or_default();
        let path: Vec<_> = above.into_iter().chain([entity.name.clone()]).collect();
        paths.push(path.clone());
        let own = entity.components.iter().filter(|component| types.contains_key(&component.kind));
        let value = |field: &Field| (field.name.clone(), doc.source[field.value.clone()].to_owned());
        let kinds: Vec<_> = own
            .map(|part| Mark { kind: part.kind.clone(), fields: part.fields.iter().map(value).collect() })
            .collect();
        let tags: Vec<_> = tags::of(entity, &doc.source).map(str::to_owned).collect();
        if !kinds.is_empty() || !tags.is_empty() {
            out.push((index, Listed { path, line, tags, kinds }));
        }
    }
    out
}

/// What gets another name.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum What {
    Tag,
    Kind,
    /// A field of this kind.
    Field(String),
}

impl What {
    fn is_called(&self) -> &'static str {
        match self {
            Self::Tag => "tag",
            Self::Kind => "kind",
            Self::Field(_) => "field",
        }
    }
}

/// A new name with all that it changes. Nothing is written yet.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Renaming {
    pub names: Vec<(What, String, String)>,
    pub changes: Vec<FileChange>,
    /// How many places each file has.
    pub places: Vec<(PathBuf, usize)>,
    /// Scripts that say the name where it may mean something else. They stay as they are.
    pub left: Vec<PathBuf>,
    /// Whether it reaches further than the script it comes from, so that somebody is asked first.
    pub is_asked: bool,
}

impl Renaming {
    pub fn title(&self) -> String {
        let names: Vec<_> = self.names.iter().map(|(_, from, to)| format!("{from} to {to}")).collect();
        format!("Rename {}", names.join(", "))
    }

    /// What it does, as a sentence for who decides.
    pub fn says(&self) -> String {
        let count: usize = self.places.iter().map(|(_, count)| count).sum();
        let of = |count: usize, one: &str| format!("{count} {one}{}", if count == 1 { "" } else { "s" });
        format!("{} in {}", of(count, "place"), of(self.places.len(), "file"))
    }
}

/// Words that can't be a name.
const KEYWORDS: &[&str] = &[
    "and", "as", "break", "case", "class", "component", "const", "continue", "else", "entity", "enum", "false", "for", "func",
    "if", "import", "in", "is", "let", "new", "none", "not", "null", "or", "return", "switch", "true", "var", "while", "with",
];

/// Why something can't be called `name`, as a sentence.
pub(super) fn why_no_name(name: &str) -> Option<String> {
    let mut letters = name.chars();
    let begins = letters.next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    if name.is_empty() {
        return Some("Name required".into());
    }
    if !begins || !letters.all(|letter| letter.is_ascii_alphanumeric() || letter == '_') {
        return Some("Names consist of letters, digits and _, and start with a letter".into());
    }
    KEYWORDS.contains(&name).then(|| format!("{name} is a reserved word in HIDL"))
}

/// `text` with something else in each of these places.
fn replaced(text: &str, mut places: Vec<Range<usize>>, new: &str) -> String {
    places.sort_by_key(|place| place.start);
    places.dedup();
    let (mut out, mut from) = (String::with_capacity(text.len()), 0);
    for place in places {
        out.push_str(&text[from..place.start]);
        out.push_str(new);
        from = place.end;
    }
    out.push_str(&text[from..]);
    out
}

/// The names in `tags: [a, b]` of a `project.hor`, with their places.
fn listed_in(manifest: &Ast, name: &str) -> Vec<(Range<usize>, String)> {
    let mut tokens = manifest.tokens.iter().filter(|token| !token.kind.is_trivia());
    let text = |token: &hidl_syntax::Token| token.span.text(manifest.source()).unwrap_or_default().to_owned();
    while let Some(token) = tokens.next() {
        let mut after = tokens.clone();
        if text(token) == name
            && after.next().is_some_and(|token| text(token) == ":")
            && after.next().is_some_and(|token| text(token) == "[")
        {
            let inside = after.take_while(|token| text(token) != "]").filter(|token| text(token) != ",");
            return inside.map(|token| (token.span.start..token.span.end, unquote(&text(token)))).collect();
        }
    }
    vec![]
}

/// A `project.hor` with one more tag, behind those it has and as they are written.
pub(super) fn with_tag(manifest: &str, tag: &str) -> Result<String, String> {
    let there = listed_in(&parsed(manifest), TAGS);
    let Some((last, _)) = there.last() else {
        let added = hidl_syntax::data::with_project_entry(manifest, &[TAGS], &format!("[{tag}]"));
        return added.map_err(|why| why.first().map_or_else(|| "Can't read project.hor".into(), |why| why.message.clone()));
    };
    if there.iter().any(|(_, name)| name == tag) {
        return Ok(manifest.to_owned());
    }
    let line = manifest[..last.start].rfind('\n').map_or(0, |at| at + 1);
    let before = &manifest[line..last.start];
    let gap = if before.trim().is_empty() { format!(",\n{before}") } else { ", ".into() };
    Ok(format!("{}{gap}{tag}{}", &manifest[..last.end], &manifest[last.end..]))
}

/// The same with one less.
pub(super) fn without_tag(manifest: &str, tag: &str) -> String {
    let there = listed_in(&parsed(manifest), TAGS);
    let Some(at) = there.iter().position(|(_, name)| name == tag) else { return manifest.to_owned() };
    let own = &there[at].0;
    let gone = match (there.get(at + 1), at.checked_sub(1)) {
        (Some((next, _)), _) => own.start..next.start,
        (None, Some(before)) => there[before].0.end..own.end,
        (None, None) => own.clone(),
    };
    format!("{}{}", &manifest[..gone.start], &manifest[gone.end..])
}

/// The files of a project as texts, the shown document with what is in it now.
struct Texts {
    root: PathBuf,
    files: Vec<(PathBuf, String)>,
}

impl Texts {
    fn read(root: &Path, files: &[PathBuf], shown: Option<(PathBuf, String)>) -> Self {
        let text = |path: &PathBuf| match &shown {
            Some((open, text)) if open == path => Some(text.clone()),
            _ => std::fs::read_to_string(path).ok(),
        };
        let own = files.iter().filter(|path| path.extension().is_some_and(|end| end == "hor"));
        let mut files: Vec<_> = own.filter_map(|path| Some((path.clone(), text(path)?))).collect();
        // One that was made just now isn't in the list yet.
        files.extend(shown.filter(|(open, _)| !files.iter().any(|(path, _)| path == open)));
        Self { root: root.to_owned(), files }
    }

    fn scripts(&self) -> impl Iterator<Item = &(PathBuf, String)> {
        self.files.iter().filter(|(path, _)| Category::path(path) == Some(Category::Scripts))
    }

    fn documents(&self) -> impl Iterator<Item = &(PathBuf, String)> {
        self.files.iter().filter(|(path, _)| matches!(Category::path(path), Some(Category::Scenes | Category::Prefabs)))
    }

    fn manifest(&self) -> PathBuf {
        self.root.join("project.hor")
    }

    /// The same for several names, one after the other, once `script` has its new text.
    fn rename_all(mut self, script: Option<FileChange>, names: Vec<(What, String, String)>) -> Result<Renaming, String> {
        // The first kind of a project comes with a file of its own.
        if let Some(script) = script.as_ref().filter(|script| script.before.is_empty())
            && !self.files.iter().any(|(path, _)| *path == script.path)
        {
            self.files.push((script.path.clone(), String::new()));
        }
        let before = self.files.clone();
        if let Some(script) = script {
            let held = self.files.iter_mut().find(|(path, _)| *path == script.path);
            let Some((_, text)) = held.filter(|(_, text)| *text == script.before) else {
                return Err("The script was changed in the meantime. Open the type again.".into());
            };
            *text = script.after;
        }
        let mut places: BTreeMap<PathBuf, usize> = BTreeMap::new();
        let mut left = vec![];
        for (what, from, to) in &names {
            let one = self.rename(what.clone(), from, to)?;
            for (path, count) in one.places {
                *places.entry(path).or_default() += count;
            }
            left.extend(one.left);
            for change in one.changes {
                if let Some((_, text)) = self.files.iter_mut().find(|(path, _)| *path == change.path) {
                    *text = change.after;
                }
            }
        }
        left.sort();
        left.dedup();
        let changes = before.into_iter().zip(self.files).filter(|((_, before), (_, after))| before != after);
        let changes = changes.map(|((path, before), (_, after))| FileChange { path, before, after });
        let is_asked = !names.is_empty();
        Ok(Renaming { names, changes: changes.collect(), places: places.into_iter().collect(), left, is_asked })
    }

    /// Everything that has to change for `from` to be called `to`.
    fn rename(&self, what: What, from: &str, to: &str) -> Result<Renaming, String> {
        if let Some(why) = why_no_name(to) {
            return Err(why);
        }
        let mut found: Vec<(&PathBuf, &String, Vec<Range<usize>>)> = vec![];
        let mut left = vec![];
        match &what {
            What::Tag => self.tag_places(from, to, &mut found)?,
            What::Kind => self.kind_places(from, to, &mut found)?,
            What::Field(kind) => self.field_places(kind, from, to, &mut found, &mut left)?,
        }
        found.retain(|(.., places)| !places.is_empty());
        if found.is_empty() {
            return Err(format!("{} {from} not found in this project", what.is_called()));
        }
        let places = found.iter().map(|(path, _, places)| ((*path).clone(), places.len())).collect();
        let changes = found.into_iter().map(|(path, text, places)| FileChange {
            path: path.clone(),
            before: text.clone(),
            after: replaced(text, places, to),
        });
        Ok(Renaming { changes: changes.collect(), names: vec![(what, from.into(), to.into())], places, left, is_asked: true })
    }

    fn tag_places<'a>(
        &'a self,
        from: &str,
        to: &str,
        found: &mut Vec<(&'a PathBuf, &'a String, Vec<Range<usize>>)>,
    ) -> Result<(), String> {
        let of = |places: Vec<(Range<usize>, String)>| {
            places.into_iter().filter(|(_, name)| name == from).map(|(place, _)| place).collect::<Vec<_>>()
        };
        let (mut declared, mut types) = (Declared::default(), BTreeMap::new());
        let manifest = self.manifest();
        for (path, text) in self.scripts() {
            let ast = parsed(text);
            if *path == manifest {
                let there = listed_in(&ast, TAGS);
                if there.iter().any(|(_, name)| name == to) {
                    return Err(format!("Tag {to} already exists"));
                }
                found.push((path, text, of(there)));
                continue;
            }
            types.extend(world::component_types(&ast));
            declared.enums.extend(script_enums(text));
            if text.contains(from) {
                found.push((path, text, of(tags_in_script(&ast))));
            }
        }
        let around = (declared, types);
        for (path, text) in self.documents().filter(|(_, text)| text.contains(from)) {
            found.push((path, text, of(tags_in_document(&parsed(text), &around))));
        }
        Ok(())
    }

    fn kind_places<'a>(
        &'a self,
        from: &str,
        to: &str,
        found: &mut Vec<(&'a PathBuf, &'a String, Vec<Range<usize>>)>,
    ) -> Result<(), String> {
        let known = [&schema::D2, &schema::D3].into_iter().flat_map(|schema| schema.components);
        if known.map(|component| component.name).any(|name| name == to) {
            return Err(format!("{to} is a component of the engine"));
        }
        for (path, text) in self.scripts() {
            let ast = parsed(text);
            let declares = |node: &hidl_syntax::Node| node.name.and_then(|name| name.text(ast.source())) == Some(to);
            let is_type = |kind: NodeKind| {
                matches!(kind, NodeKind::Shape | NodeKind::Class | NodeKind::Enum | NodeKind::Interface | NodeKind::Union)
            };
            if ast.nodes.iter().any(|node| is_type(node.kind) && declares(node)) {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                return Err(format!("{file} already declares {to}"));
            }
            // What stands behind a dot is a value of an enum or a field.
            let own = words(&ast).filter(|(_, word, before)| *word == from && *before != ".");
            found.push((path, text, own.map(|(place, ..)| place).collect()));
        }
        for (path, text) in self.documents().filter(|(_, text)| text.contains(from)) {
            let Ok(doc) = Document::parse_alone(path.clone(), text.clone()) else { continue };
            let parts = doc.entities.iter().flat_map(|entity| &entity.components).filter(|part| part.kind == from);
            found.push((path, text, parts.map(|part| part.kind_place()).collect()));
        }
        Ok(())
    }

    fn field_places<'a>(
        &'a self,
        kind: &str,
        from: &str,
        to: &str,
        found: &mut Vec<(&'a PathBuf, &'a String, Vec<Range<usize>>)>,
        left: &mut Vec<PathBuf>,
    ) -> Result<(), String> {
        let asts: Vec<_> = self.scripts().map(|(path, text)| (path, text, parsed(text))).collect();
        let text_of = |ast: &Ast, span: Option<hidl_syntax::Span>| {
            span.and_then(|span| span.text(ast.source())).unwrap_or_default().trim().to_owned()
        };
        // Whether anything else has a member of that name, so that `.team` may mean another one.
        let of_engine = [&schema::D2, &schema::D3].into_iter().any(|schema| {
            let parts = schema.components.iter().flat_map(|part| part.members);
            parts.chain(schema.shapes.iter().flat_map(|shape| shape.members)).any(|member| member.name == from)
        });
        let mut is_alone = !of_engine;
        for (.., ast) in &asts {
            for holder in ast.nodes.iter().filter(|node| matches!(node.kind, NodeKind::Shape | NodeKind::Class | NodeKind::Interface)) {
                let is_own = text_of(ast, holder.name) == kind;
                let mut members = holder.children.iter().map(|&id| text_of(ast, ast.nodes[id].name));
                if is_own && members.clone().any(|name| name == to) {
                    return Err(format!("{kind} already has a field {to}"));
                }
                is_alone &= is_own || !members.any(|name| name == from);
            }
        }
        for (path, text, ast) in &asts {
            let mut places = vec![];
            let mut is_unsure = false;
            // In the component itself, also in what stands in front of it, such as `@needs(each: team)`.
            let own = ast.nodes.iter().filter(|node| node.kind == NodeKind::Shape && text_of(ast, node.name) == kind);
            let own: Vec<_> = own
                .map(|node| {
                    let notes = node.children.iter().map(|&id| &ast.nodes[id]);
                    let notes = notes.filter(|note| note.kind == NodeKind::Annotation).map(|note| note.span.start);
                    notes.fold(node.span.start, usize::min)..node.span.end
                })
                .collect();
            // The fields that `SpawnPoint { team: red }` gives.
            let made = ast.nodes.iter().filter(|node| node.kind == NodeKind::Construction);
            let made: Vec<_> = made
                .filter(|node| node.span.text(ast.source()).is_some_and(|text| {
                    text.strip_prefix(kind).is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
                }))
                .flat_map(|node| node.children.iter().filter_map(|&id| ast.nodes[id].name))
                .map(|name| name.start)
                .collect();
            for (place, _, before) in words(ast).filter(|(_, word, _)| *word == from) {
                if own.iter().any(|own| own.contains(&place.start)) || made.contains(&place.start) {
                    places.push(place);
                } else if before == "." {
                    if is_alone { places.push(place) } else { is_unsure = true }
                }
            }
            found.push((*path, *text, places));
            if is_unsure {
                left.push((*path).clone());
            }
        }
        let mut prefabs = Bases { root: &self.root, texts: self, read: HashMap::new() };
        for (path, text) in self.documents().filter(|(_, text)| text.contains(from)) {
            let Ok(doc) = Document::parse_alone(path.clone(), text.clone()) else { continue };
            let mut places = vec![];
            for entity in &doc.entities {
                for part in entity.components.iter().filter(|part| part.kind == kind) {
                    places.extend(part.fields.iter().filter(|field| field.name == from).map(Field::name_place));
                }
                // `spawn.team: red` of a copy.
                for field in &entity.fields {
                    let Some((part, name)) = field.name.rsplit_once('.') else { continue };
                    let Some(base) = entity.base.as_deref().filter(|_| name == from) else { continue };
                    if prefabs.kind_of(base, part).as_deref() == Some(kind) {
                        let end = field.name_place().end;
                        places.push(end - name.len()..end);
                    }
                }
            }
            found.push((path, text, places));
        }
        Ok(())
    }
}

/// The prefabs that copies name, for what a dotted field of one is in.
struct Bases<'a> {
    root: &'a Path,
    texts: &'a Texts,
    read: HashMap<PathBuf, Option<Document>>,
}

impl Bases<'_> {
    /// The kind of the component that `part` leads to in a copy of `base`, as in `Child.spawn`.
    fn kind_of(&mut self, base: &str, part: &str) -> Option<String> {
        let names: Vec<_> = part.split('.').collect();
        let (last, children) = names.split_last()?;
        let mut path = prefabs::locate(self.root, base).ok()?;
        let mut children = children.iter().peekable();
        // A prefab can be a copy of another one.
        for _ in 0..32 {
            let texts = self.texts;
            let doc = self.read.entry(path.clone()).or_insert_with(|| {
                let text = texts.files.iter().find(|(other, _)| *other == path)?.1.clone();
                Document::parse_alone(path.clone(), text).ok()
            });
            let doc = doc.as_ref()?;
            let mut at = 0;
            while let Some(name) = children.peek() {
                let below = |entity: &super::document::Entity| entity.parent == Some(at) && entity.name == ***name;
                let Some(next) = doc.entities.iter().position(below) else { break };
                at = next;
                children.next();
            }
            let entity = doc.entities.get(at)?;
            if children.peek().is_none()
                && let Some(part) = entity.components.iter().find(|part| part.name == **last)
            {
                return Some(part.kind.clone());
            }
            path = prefabs::locate(self.root, entity.base.as_deref()?).ok()?;
        }
        None
    }
}

/// Reads and renames on threads, for the one who shows it.
#[derive(Default)]
pub(super) struct ProjectNames {
    pub index: Arc<Index>,
    /// Another number for each index.
    pub revision: u64,
    reading: Option<Receiver<Index>>,
    /// Something was written since the last look.
    stale: bool,
    looking: Option<Receiver<Result<Renaming, String>>>,
}

impl ProjectNames {
    /// Has the files read again soon.
    pub fn forget(&mut self) {
        self.stale = true;
    }

    /// Whether something was written that the index doesn't have yet.
    pub fn is_reading(&self) -> bool {
        self.reading.is_some() || self.stale
    }

    pub fn is_busy(&self) -> bool {
        self.is_reading() || self.looking.is_some()
    }

    /// Looks whether an answer is there, and starts to read when something is new. Whether there is another index.
    pub fn poll(&mut self, root: Option<&Path>, files: &[PathBuf]) -> bool {
        let mut is_new = false;
        if let Some(answer) = &self.reading {
            match answer.try_recv() {
                Ok(index) => {
                    (self.index, self.reading, is_new) = (Arc::new(index), None, true);
                    self.revision += 1;
                }
                Err(TryRecvError::Disconnected) => self.reading = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(root) = root.filter(|_| self.stale && self.reading.is_none()) {
            self.stale = false;
            let (send, receive) = channel();
            let (root, files, known) = (root.to_owned(), files.to_vec(), Arc::clone(&self.index));
            let work = move || _ = send.send(known.read(&root, &files, None));
            if std::thread::Builder::new().name("project names".into()).spawn(work).is_ok() {
                self.reading = Some(receive);
            }
        }
        is_new
    }

    /// Reads them now, for a test that needs the answer at once.
    #[cfg(test)]
    pub fn read_now(&mut self, root: &Path, files: &[PathBuf]) {
        (self.stale, self.reading) = (false, None);
        self.index = Arc::new(self.index.read(root, files, None));
        self.revision += 1;
    }

    /// Looks for all that has to change for new names. `script` is a script that gets another text before that, and belongs
    /// to the same step.
    pub fn look_for(
        &mut self,
        root: &Path,
        files: &[PathBuf],
        shown: Option<(PathBuf, String)>,
        script: Option<FileChange>,
        names: Vec<(What, String, String)>,
    ) {
        let (send, receive) = channel();
        let (root, files) = (root.to_owned(), files.to_vec());
        let work = move || _ = send.send(Texts::read(&root, &files, shown).rename_all(script, names));
        if std::thread::Builder::new().name("new name".into()).spawn(work).is_ok() {
            self.looking = Some(receive);
        }
    }

    /// What was found, once.
    pub fn found(&mut self) -> Option<Result<Renaming, String>> {
        let answer = match self.looking.as_ref()?.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("Can't scan the project files".into()),
        };
        self.looking = None;
        Some(answer)
    }
}

/// The fields of a mark that are written, by their names.
#[cfg(test)]
fn written<'a>(mark: &'a Mark, name: &str) -> Option<&'a str> {
    mark.fields.iter().find(|(key, _)| key == name).map(|(_, value)| &**value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPTS: &str = "enum Team { red, blue }\n\n\
        @marker(icon: person, color: 0x5AA9E6, shape: figure) @needs(each: team)\ncomponent SpawnPoint {\n    team: Team = red,\n}\n\n\
        component Zone {\n    order: int = 1,\n}\n";
    const PLAY: &str = "// The night is only a word here.\nbehaviour Rules {\n    func update(dt: float) {\n        \
        for point in world.all(SpawnPoint) {\n            if night in point.entity.tags and point.team == red {\n                \
        print(\"night\")\n            }\n        }\n    }\n\n    func touched(night: Entity) {\n        print(night.name)\n    }\n}\n";
    const SCENE: &str = "scene 3d\n\nentity night {\n    position: (0, 0, 0),\n    tags: [night, player],\n    SpawnPoint start {\n        \
        team: blue, // night\n    },\n}\n\nentity Two: prefabs.base {\n    at: (4, 0, 0),\n    home.team: blue,\n}\n";
    const BASE: &str = "prefab 3d\n\nentity Base {\n    tags: [night],\n    SpawnPoint home {},\n}\n";
    const MANIFEST: &str = "project {\n    name: \"Night\",\n    tags: [player, night],\n}\n";

    fn texts() -> Texts {
        let root = std::env::temp_dir().join(format!("hex-names-{}-{:?}", std::process::id(), std::thread::current().id()));
        let files = [
            ("project.hor", MANIFEST),
            ("scripts/Markers.hor", SCRIPTS),
            ("scripts/Rules.hor", PLAY),
            ("scenes/Main.scene.hor", SCENE),
            ("prefabs/base.prefab.hor", BASE),
        ];
        let files = files.map(|(name, text)| {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            (path, text.to_owned())
        });
        Texts { root, files: files.into() }
    }

    fn after(renaming: &Renaming, name: &str) -> String {
        renaming.changes.iter().find(|change| change.path.ends_with(name)).map(|change| change.after.clone()).unwrap_or_default()
    }

    #[test]
    fn used_by_names_scenes_that_use_a_material_directly_or_through_a_prefab_garment() {
        let root = tempfile::tempdir().unwrap();
        let material = "leather.material.hor";
        let scene = root.path().join("Room.scene.hor");
        let prefab = root.path().join("visitor.prefab.hor");
        let direct = root.path().join("Hall.scene.hor");
        let files = [
            (root.path().join(material), "material Leather {}"),
            (root.path().join("coat.garment.hor"), r#"let garment = { slot: "top", model: "coat.glb", fabric: "leather.material.hor" };"#),
            (prefab, "prefab 3d\nentity Visitor { Garment3D coat { garment: \"coat.garment.hor\" }, }"),
            (scene.clone(), "scene 3d\nentity Guest: visitor {}"),
            (direct.clone(), "scene 3d\nentity Chair { Material3D finish { material: \"leather.material.hor\" }, }"),
        ];
        for (path, text) in &files {
            std::fs::write(path, text).unwrap();
        }
        let paths = files.map(|(path, _)| path);
        let found = Index::default().read(root.path(), &paths, None);
        assert_eq!(found.material_scenes.get(&AssetPath::new(material)), Some(&vec![direct, scene]));
    }

    #[test]
    fn a_tag_gets_its_new_name_wherever_it_means_the_tag() {
        let texts = texts();
        let renaming = texts.rename(What::Tag, "night", "dark").unwrap();
        assert_eq!(after(&renaming, "project.hor"), MANIFEST.replace("player, night", "player, dark"));
        // The words of a comment, a text, a name of an entity and a parameter stay.
        assert_eq!(after(&renaming, "Rules.hor"), PLAY.replace("if night in", "if dark in"));
        assert_eq!(after(&renaming, "Main.scene.hor"), SCENE.replace("[night, player]", "[dark, player]"));
        assert_eq!(after(&renaming, "base.prefab.hor"), BASE.replace("[night]", "[dark]"));
        assert_eq!(renaming.says(), "4 places in 4 files");
        assert!(texts.rename(What::Tag, "night", "player").unwrap_err().contains("already"));
        assert!(texts.rename(What::Tag, "night", "very dark").is_err());
        assert!(texts.rename(What::Tag, "day", "dark").unwrap_err().contains("day not found"));
    }

    #[test]
    fn a_kind_and_its_fields_get_new_names_too() {
        let texts = texts();
        let kind = texts.rename(What::Kind, "SpawnPoint", "Start").unwrap();
        assert_eq!(after(&kind, "Markers.hor"), SCRIPTS.replace("SpawnPoint", "Start"));
        assert_eq!(after(&kind, "Rules.hor"), PLAY.replace("SpawnPoint", "Start"));
        assert_eq!(after(&kind, "Main.scene.hor"), SCENE.replace("SpawnPoint", "Start"));
        assert!(texts.rename(What::Kind, "SpawnPoint", "Zone").unwrap_err().contains("already"));
        assert!(texts.rename(What::Kind, "SpawnPoint", "RigidBody3D").unwrap_err().contains("engine"));

        let field = texts.rename(What::Field("SpawnPoint".into()), "team", "side").unwrap();
        assert_eq!(after(&field, "Markers.hor"), SCRIPTS.replace("each: team", "each: side").replace("team: Team", "side: Team"));
        assert_eq!(after(&field, "Rules.hor"), PLAY.replace("point.team", "point.side"));
        assert_eq!(after(&field, "Main.scene.hor"), SCENE.replace("team: blue", "side: blue"));
        assert!(field.left.is_empty());
    }

    #[test]
    fn a_script_changes_with_its_names_in_one_step() {
        let of = texts();
        let markers = of.files[1].0.clone();
        let after_edit = SCRIPTS.replace("shape: figure", "shape: point");
        let script = FileChange { path: markers.clone(), before: SCRIPTS.into(), after: after_edit.clone() };
        let names = vec![
            (What::Field("SpawnPoint".into()), "team".to_owned(), "side".to_owned()),
            (What::Kind, "SpawnPoint".to_owned(), "Start".to_owned()),
        ];
        let all = of.rename_all(Some(script.clone()), names).unwrap();
        let wanted = after_edit.replace("SpawnPoint", "Start").replace("each: team", "each: side").replace("team: Team", "side: Team");
        assert_eq!(after(&all, "Markers.hor"), wanted);
        assert_eq!(after(&all, "Main.scene.hor"), SCENE.replace("SpawnPoint", "Start").replace("team: blue", "side: blue"));
        assert!(all.changes.iter().all(|change| change.path != markers || change.before == SCRIPTS));
        assert_eq!(all.title(), "Rename team to side, SpawnPoint to Start");
        // Without a name nobody has to be asked, and a text that is another one by now stops it.
        assert!(!texts().rename_all(Some(script.clone()), vec![]).unwrap().is_asked);
        let old = FileChange { before: "component A {}".into(), ..script };
        assert!(texts().rename_all(Some(old), vec![]).unwrap_err().contains("meantime"));
        let path = markers.with_file_name("New.hor");
        let new = FileChange { path: path.clone(), before: String::new(), after: "component A {}\n".into() };
        let made = texts().rename_all(Some(new.clone()), vec![]).unwrap();
        assert_eq!(made.changes, [new]);
    }

    #[test]
    fn a_field_that_others_have_too_is_left_alone_in_scripts() {
        let mut texts = texts();
        texts.files[1].1.push_str("\ncomponent Flag {\n    team: Team = red,\n}\n");
        let field = texts.rename(What::Field("SpawnPoint".into()), "team", "side").unwrap();
        assert!(after(&field, "Rules.hor").is_empty());
        assert!(field.left.iter().any(|path| path.ends_with("Rules.hor")));
        assert!(after(&field, "Markers.hor").contains("component Flag {\n    team: Team"));
    }

    #[test]
    fn a_behaviour_belongs_to_a_kind_if_it_needs_nothing_else_said() {
        let script = "behaviour Goes(speed: f32 = 1) { expects { zone: Zone, hull: Collider3D } }\n\
            behaviour Asks(speed: f32) { expects { zone: Zone } }\n\
            behaviour Hers() for prefabs.hero { expects { zone: Zone } }\n\
            behaviour Alone() { }\n";
        let expects = [("zone", "Zone"), ("hull", "Collider3D")].map(|(name, ty)| (name.to_owned(), ty.to_owned()));
        assert_eq!(rules(&parsed(script)), [Rule { name: "Goes".into(), expects: expects.into() }]);
    }

    #[test]
    fn the_index_knows_what_is_asked_for() {
        let texts = texts();
        let files: Vec<_> = texts.files.iter().map(|(path, _)| path.clone()).collect();
        let index = Index::default().read(&texts.root, &files, None);
        assert_eq!(index.tags, ["player", "night"]);
        assert_eq!(index.kinds.iter().map(|kind| &*kind.kind.name).collect::<Vec<_>>(), ["SpawnPoint"]);
        assert!(index.asks_kind("SpawnPoint") && !index.asks_kind("Zone"));
        assert!(index.asks_tag("night") && !index.asks_tag("player"));
        assert_eq!((index.uses("night"), index.uses("player")), ((2, 1), (1, 0)));
        let scene = &index.files[&files[3]].entities;
        assert_eq!((scene.len(), &*scene[0].path[0], scene[0].line), (1, "night", 2));
        assert_eq!(written(&scene[0].kinds[0], "team"), Some("blue"));
        // What nobody wrote isn't read again.
        let again = index.read(&texts.root, &files, None);
        assert!(files[1..].iter().all(|path| Arc::ptr_eq(&index.files[path], &again.files[path])));
    }

    #[test]
    fn a_tag_comes_and_goes_as_the_list_is_written() {
        assert_eq!(with_tag(MANIFEST, "wet").unwrap(), MANIFEST.replace("night]", "night, wet]"));
        assert_eq!(with_tag(MANIFEST, "night").unwrap(), MANIFEST);
        let lines = "project {\n    tags: [\n        player, // who plays\n        night,\n    ],\n}\n";
        assert_eq!(with_tag(lines, "wet").unwrap(), lines.replace("night,", "night,\n        wet,"));
        let none = with_tag("project {\n    name: \"A\",\n}\n", "wet").unwrap();
        assert!(none.contains("tags: [wet]"), "{none}");
        assert_eq!(without_tag(MANIFEST, "player"), MANIFEST.replace("player, ", ""));
        assert_eq!(without_tag(MANIFEST, "night"), MANIFEST.replace(", night", ""));
        assert_eq!(without_tag(MANIFEST, "wet"), MANIFEST);
    }
}
