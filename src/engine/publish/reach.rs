//! What a published game ships (D16): everything reachable from its entry scene, its scripts and
//! its `keep` globs. A file nothing names stays out of the package.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use hidl_syntax::files as script_files;
use horizon_ui::look::Family;

use super::package::is_3d_document;
use crate::engine::incoming::{is_model, named_by};

/// Most project files looked at, and the most bytes read from one text file.
const MOST_FILES: usize = 50_000;
const MOST_TEXT: u64 = 8 * 1024 * 1024;
/// Extensions of assets that hold names of other files.
const TEXT_ASSETS: &[&str] = &[
    "json",
    "tmx",
    "tsx",
    "ldtk",
    "atlas",
    "spritesheet",
    "anim",
    "txt",
    "toml",
    "ron",
    "xml",
    "hor",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Project,
    Scene,
    Prefab,
    Layout,
    Script,
    Asset,
}

#[derive(Clone, Debug)]
pub(crate) struct File {
    /// Path relative to the project, with `/` separators.
    pub path: String,
    pub kind: Kind,
    pub size: u64,
}

/// What the file is by its name. The folder says nothing, as the game takes a prefab or a layout from any.
pub(super) fn kind_of(path: &str) -> Kind {
    let lower = path.to_ascii_lowercase();
    if lower == "project.hor" {
        Kind::Project
    } else if lower.ends_with(".scene.hor") {
        Kind::Scene
    } else if lower.ends_with(".prefab.hor") {
        Kind::Prefab
    } else if lower.ends_with(".layout.hor") {
        Kind::Layout
    } else if lower.ends_with(".hor") {
        Kind::Script
    } else {
        Kind::Asset
    }
}

/// Every file of a project that could be shipped.
pub(crate) struct Inventory {
    pub files: Vec<File>,
}

impl Inventory {
    /// Lists `root`, leaving out hidden folders, build output, `skip` and anything that is not a
    /// plain file or folder.
    pub fn scan(root: &Path, skip: &[PathBuf]) -> io::Result<Self> {
        let mut files = Vec::new();
        let mut todo = vec![root.to_path_buf()];
        while let Some(dir) = todo.pop() {
            if horizon::scene3d::streaming::edits::Edits::recover_directory(&dir)? {
                horizon::core::log_info!("Restored the last complete landscape save in {}.", dir.display());
            }
            let mut entries: Vec<_> = fs::read_dir(&dir)?.collect::<Result<_, _>>()?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    if !script_files::is_left_out(&name) && !skip.contains(&path) {
                        todo.push(path);
                    }
                } else if kind.is_file() && !name.starts_with('.') {
                    if files.len() >= MOST_FILES {
                        return Err(io::Error::other("The project has too many files"));
                    }
                    let Ok(relative) = path.strip_prefix(root) else {
                        continue;
                    };
                    let Some(relative) = relative.to_str().map(|p| p.replace('\\', "/")) else {
                        continue;
                    };
                    if relative.ends_with(".hpak") {
                        continue;
                    }
                    files.push(File {
                        kind: kind_of(&relative),
                        size: entry.metadata()?.len(),
                        path: relative,
                    });
                }
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        // The game takes the same ones, wherever they are. What else ends like a script is of another project.
        let paths = files.iter().map(|file: &File| file.path.as_str());
        let scripts: BTreeSet<_> = script_files::scripts(paths).into_iter().map(str::to_owned).collect();
        for file in &mut files {
            if scripts.contains(&file.path) {
                file.kind = Kind::Script;
            } else if file.kind == Kind::Script {
                file.kind = Kind::Asset;
            }
        }
        Ok(Self { files })
    }
}

#[derive(Debug, PartialEq)]
enum Token {
    Name(String),
    Text(String),
    Number(String),
    Mark(char),
}

/// Words (with their dotted paths), strings and punctuation of `source`, comments dropped.
fn tokens(source: &str) -> Vec<Token> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let word = |c: char| c.is_alphanumeric() || c == '_';
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if c == '"' {
            let mut text = String::new();
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                }
                text.push(chars[i]);
                i += 1;
            }
            i += 1;
            out.push(Token::Text(text));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            loop {
                while i < chars.len() && word(chars[i]) {
                    i += 1;
                }
                if chars.get(i) == Some(&'.')
                    && chars
                        .get(i + 1)
                        .is_some_and(|c| c.is_alphabetic() || *c == '_')
                {
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(Token::Name(chars[start..i].iter().collect()));
        } else if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && (word(chars[i]) || chars[i] == '.') {
                i += 1;
            }
            out.push(Token::Number(chars[start..i].iter().collect()));
        } else {
            out.push(Token::Mark(c));
            i += 1;
        }
    }
    out
}

/// The value written after `key:` at any depth of a `project.hor`: a string, a word or a number.
pub(crate) fn project_value(source: &str, key: &str) -> Option<String> {
    let tokens = tokens(source);
    tokens.iter().enumerate().find_map(|(at, token)| {
        if !matches!(token, Token::Name(name) if name == key)
            || tokens.get(at + 1) != Some(&Token::Mark(':'))
        {
            return None;
        }
        match tokens.get(at + 2)? {
            Token::Text(value) | Token::Name(value) | Token::Number(value) => Some(value.clone()),
            _ => None,
        }
    })
}

/// The strings of `keep: [...]` in a `project.hor`.
fn keep_globs(source: &str) -> Vec<String> {
    let tokens = tokens(source);
    let mut keep = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if matches!(token, Token::Name(name) if name == "keep")
            && tokens.get(at + 1) == Some(&Token::Mark(':'))
            && tokens.get(at + 2) == Some(&Token::Mark('['))
        {
            for token in &tokens[at + 3..] {
                match token {
                    Token::Text(glob) => keep.push(glob.clone()),
                    Token::Mark(',') => {}
                    _ => break,
                }
            }
        }
    }
    keep
}

/// Whether `text` (a path) matches `glob`: `*` and `?` stay inside a folder, `**` crosses them.
pub(crate) fn glob(glob: &str, text: &str) -> bool {
    fn go(pattern: &[u8], text: &[u8]) -> bool {
        match pattern.split_first() {
            None => text.is_empty(),
            Some((b'*', rest)) => {
                if let Some(rest) = rest.strip_prefix(b"*") {
                    let rest = rest.strip_prefix(b"/").unwrap_or(rest);
                    (0..=text.len()).any(|skip| go(rest, &text[skip..]))
                } else {
                    (0..=text.len())
                        .take_while(|&skip| skip == 0 || text[skip - 1] != b'/')
                        .any(|skip| go(rest, &text[skip..]))
                }
            }
            Some((b'?', rest)) => text
                .split_first()
                .is_some_and(|(c, tail)| *c != b'/' && go(rest, tail)),
            Some((c, rest)) => text
                .split_first()
                .is_some_and(|(t, tail)| t == c && go(rest, tail)),
        }
    }
    go(glob.trim_start_matches("./").as_bytes(), text.as_bytes())
}

/// A name a document or script can use for a file.
fn normal(segment: &str) -> String {
    segment.to_ascii_lowercase().replace(['-', ' '], "_")
}

fn is_picture(extension: &str) -> bool {
    matches!(extension, "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ase" | "aseprite")
}

/// What the surface maps of a picture add to its name: `hero_n.png` goes with `hero.png`. A game
/// that shows another picture takes the maps named after it without naming them.
const MAPS: [&str; 7] = [
    "_n",
    "_normal",
    "_orm",
    "_mask",
    "_roughness",
    "_e",
    "_emissive",
];

struct Index<'a> {
    by_path: HashMap<String, &'a File>,
    by_name: HashMap<String, &'a File>,
}

impl<'a> Index<'a> {
    fn new(files: &'a [File]) -> Self {
        let mut index = Self {
            by_path: HashMap::new(),
            by_name: HashMap::new(),
        };
        for file in files {
            index.by_path.insert(file.path.to_ascii_lowercase(), file);
            let (stem, folder) = match file.path.rsplit_once('/') {
                Some((folder, name)) => (name, folder),
                None => (file.path.as_str(), ""),
            };
            let stem = stem.split_once('.').map_or(stem, |(stem, _)| stem);
            let folder: Vec<String> = folder
                .split('/')
                .filter(|part| !part.is_empty())
                .map(normal)
                .collect();
            let dotted = |parts: &[String], last: &str| {
                let mut all = parts.to_vec();
                all.push(normal(last));
                all.join(".")
            };
            match file.kind {
                Kind::Scene => {
                    index.name(dotted(&folder, stem), file);
                    index.name(format!("scenes.{}", normal(stem)), file);
                }
                Kind::Prefab => {
                    index.name(dotted(&folder, stem), file);
                    index.name(format!("prefabs.{}", normal(stem)), file);
                }
                Kind::Layout => {
                    index.name(dotted(&folder, stem), file);
                    index.name(format!("layouts.{}", normal(stem)), file);
                }
                Kind::Asset if file.path.to_ascii_lowercase().ends_with(".environment.hor") => {
                    index.name(format!("environments.{}", normal(stem)), file);
                }
                Kind::Asset if file.path.to_ascii_lowercase().ends_with(".material.hor") => {
                    index.name(format!("materials.{}", normal(stem)), file);
                }
                Kind::Asset if file.path.to_ascii_lowercase().ends_with(".garment.hor") => {
                    index.name(format!("garments.{}", normal(stem)), file);
                }
                _ => {}
            }
        }
        index
    }

    /// The surface maps that belong to a picture.
    fn maps(&self, file: &File) -> impl Iterator<Item = &'a File> {
        let path = file.path.to_ascii_lowercase();
        let parts = path
            .rsplit_once('.')
            .filter(|(_, extension)| is_picture(extension))
            .map(|(stem, extension)| (stem.to_owned(), extension.to_owned()));
        parts.into_iter().flat_map(move |(stem, extension)| {
            MAPS.iter()
                .filter_map(move |map| self.by_path.get(&format!("{stem}{map}.{extension}")))
                .copied()
        })
    }

    fn name(&mut self, key: String, file: &'a File) {
        self.by_name.entry(key).or_insert(file);
    }

    /// The document that a name such as `prefabs.coin` or `scenes.cave` stands for, also with more behind it.
    fn dotted(&self, name: &str) -> Option<&'a File> {
        let name = normal(name);
        let mut end = name.len();
        loop {
            if let Some(file) = self.by_name.get(&name[..end]) {
                return Some(file);
            }
            end = name[..end].rfind('.')?;
        }
    }

    /// The files a string may name. More than one if the same path leads somewhere from the folder of the project and
    /// from the folder of `owner`: one too many costs a little space, and one that is missing costs the game.
    fn text(&self, owner: &str, text: &str) -> Vec<&'a File> {
        if text.len() > 512 {
            return Vec::new();
        }
        let places = script_files::places(owner, text);
        let found: Vec<_> =
            places.iter().filter_map(|path| self.by_path.get(&path.to_ascii_lowercase()).copied()).collect();
        if found.is_empty() && !text.contains(['/', ' ']) {
            return self.dotted(text).into_iter().collect();
        }
        found
    }

    /// The committed cell files directly in the folder named by a landscape's `edits`.
    fn folder(&self, owner: &str, text: &str) -> Vec<&'a File> {
        let name = text.trim_end_matches('/');
        if name.is_empty() || name.len() > 512 {
            return Vec::new();
        }
        let places: Vec<_> = script_files::places(owner, name).iter().map(|place| place.to_ascii_lowercase()).collect();
        self.by_path.iter().filter_map(|(path, file)| {
            let (folder, name) = path.rsplit_once('/')?;
            if !places.iter().any(|place| place == folder) {
                return None;
            }
            (!name.starts_with('.') && name.ends_with(".tile")).then_some(*file)
        }).collect()
    }

    /// The file that a model names. The engine looks for it from the folder of the model and nowhere else.
    fn beside(&self, model: &str, name: &str) -> Option<&'a File> {
        let place = script_files::places(model, name).into_iter().next()?;
        self.by_path.get(&place.to_ascii_lowercase()).copied()
    }
}

/// The 3D components whose files are cooked, and the fields that name them. Whatever is named anywhere else is read as
/// it is.
const COOKED: [&str; 5] = ["Mesh3D", "Material3D", "ParticleEmitter3D", "TerrainLayer3D", "PlantKind3D"];
const COOKED_FIELDS: [&str; 6] = ["asset", "model", "base_color_map", "normal_map", "orm_map", "emissive_map"];
/// The groups of a `Material3D` with textures, and the fields in them that name one. The material files are read as they are.
const COOKED_GROUPS: [&str; 3] = ["maps", "detail", "layer"];
const COOKED_TEXTURES: [&str; 9] = ["base_color", "normal", "roughness", "metallic", "occlusion", "height", "emissive", "orm", "mask"];

/// The field that names a folder in place of a file: what was changed by hand about a `Landscape3D`.
const FOLDER_FIELD: &str = "edits";

/// How a document or a script names a file.
#[derive(Clone, Debug, PartialEq)]
enum Way {
    /// In a field of a component whose files are cooked.
    Cooked,
    /// In a field of the component with this name, which another document has: `mesh.asset: "models/chair.glb"`.
    Of(String),
    Other,
}

/// What a document, script or data file refers to, and how. Only what stands `in_3d` is cooked. `components` learns of
/// the names that components have there who reads the files of those that are called so.
fn references<'a>(
    index: &Index<'a>,
    owner: &str,
    source: &str,
    in_3d: bool,
    components: &mut HashMap<String, Asker>,
) -> Vec<(&'a File, Way)> {
    let tokens = tokens(source);
    let mut found = Vec::new();
    // Whether each open brace belongs to a cooked component.
    let mut open = Vec::new();
    let mut cover_map = None;
    let is_garment = owner.to_ascii_lowercase().ends_with(".garment.hor");
    for (at, token) in tokens.iter().enumerate() {
        let before = |steps: usize| at.checked_sub(steps).map(|at| &tokens[at]);
        let cover_key = cover_map == Some(open.len()) && matches!(tokens.get(at + 1), Some(Token::Mark(':')));
        match token {
            Token::Mark('{') => {
                let mut is_cooked = false;
                if let (Some(Token::Name(group)), Some(Token::Mark(':'))) = (before(2), before(1)) {
                    is_cooked = open.last() == Some(&true) && COOKED_GROUPS.contains(&&**group);
                    if is_garment && open.len() == 1 && group == "covers_garments" {
                        cover_map = Some(open.len() + 1);
                    }
                } else if let [Token::Name(word), Token::Name(_)] = &tokens[..tokens.len().min(2)]
                    && word == "material"
                    && open.is_empty()
                {
                    // A material file has the fields of a `Material3D`.
                    is_cooked = true;
                } else if let [Token::Name(word), Token::Name(name)] = &tokens[..tokens.len().min(2)]
                    && word == "let"
                    && name == "garment"
                    && open.is_empty()
                {
                    is_cooked = true;
                } else if let (Some(Token::Name(kind)), Some(Token::Name(name))) = (before(2), before(1)) {
                    is_cooked = COOKED.contains(&&**kind);
                    let asker = if is_cooked { Asker::Cooked } else { Asker::Game };
                    let known = components.entry(name.clone()).or_insert_with(|| asker.clone());
                    if *known != asker {
                        *known = Asker::Unsure;
                    }
                }
                open.push(is_cooked);
            }
            Token::Mark('}') => {
                if cover_map == Some(open.len()) {
                    cover_map = None;
                }
                open.pop();
            }
            Token::Name(_) | Token::Text(_) if cover_key => {}
            Token::Name(name) => found.extend(index.dotted(name).map(|file| (file, Way::Other))),
            Token::Text(text) => {
                if in_3d
                    && let (Some(Token::Name(field)), Some(Token::Mark(':'))) = (before(2), before(1))
                    && field.rsplit('.').next() == Some(FOLDER_FIELD)
                {
                    found.extend(index.folder(owner, text).into_iter().map(|file| (file, Way::Other)));
                    continue;
                }
                let way = match (before(2), before(1)) {
                    (Some(Token::Name(field)), Some(Token::Mark(':'))) if in_3d => match field.rsplit_once('.') {
                        None if open.last() == Some(&true) && [&COOKED_FIELDS[..], &COOKED_TEXTURES].concat().contains(&&**field) => Way::Cooked,
                        Some((path, last)) if COOKED_FIELDS.contains(&last) => {
                            Way::Of(path.rsplit('.').next().unwrap_or(path).to_owned())
                        }
                        Some((path, last)) if COOKED_TEXTURES.contains(&last) => match path.rsplit_once('.') {
                            Some((of, group)) if COOKED_GROUPS.contains(&group) => Way::Of(of.rsplit('.').next().unwrap_or(of).to_owned()),
                            _ => Way::Other,
                        },
                        _ => Way::Other,
                    },
                    _ => Way::Other,
                };
                found.extend(index.text(owner, text).into_iter().map(|file| (file, way.clone())));
            }
            Token::Number(_) | Token::Mark(_) => {}
        }
    }
    found
}

/// The files that scripts name in their text, such as a table that a program reads. A folder that they put together themselves can't be
/// seen here.
pub(super) fn named_by_scripts<'a>(root: &Path, inventory: &'a Inventory) -> Vec<&'a File> {
    let index = Index::new(&inventory.files);
    let mut found: Vec<&File> = Vec::new();
    for script in inventory.files.iter().filter(|file| file.kind == Kind::Script && file.size <= MOST_TEXT) {
        let Ok(source) = fs::read_to_string(root.join(&script.path)) else { continue };
        for (file, _) in references(&index, &script.path, &source, false, &mut HashMap::new()) {
            if file.kind == Kind::Asset && !found.iter().any(|known| known.path == file.path) {
                found.push(file);
            }
        }
    }
    found
}

/// A string-only look at a data file in a format that is not HIDL: every quoted value.
fn quoted_values(source: &str) -> Vec<String> {
    tokens(source)
        .into_iter()
        .filter_map(|token| match token {
            Token::Text(text) => Some(text),
            _ => None,
        })
        .collect()
}

/// The GLBs in ruins that no project text or retained editor text names.
pub(in crate::engine) fn unreferenced_cut_models<'a>(
    root: &Path,
    retained: impl IntoIterator<Item = (&'a str, &'a str)>,
    code: Vec<(String, Vec<String>)>,
) -> Result<Vec<String>, String> {
    let inventory = Inventory::scan(root, &[]).map_err(|why| why.to_string())?;
    let index = Index::new(&inventory.files);
    let mut named = BTreeSet::new();
    let mut scan = |owner: &str, source: &str| {
        for value in quoted_values(source) {
            named.extend(index.text(owner, &value).into_iter().map(|file| file.path.as_str()));
        }
    };
    let mut keep = Vec::new();
    for file in &inventory.files {
        if file.kind != Kind::Asset || file.path.ends_with(".hor") {
            let source = fs::read_to_string(root.join(&file.path)).map_err(|why| format!("{}: {why}", file.path))?;
            scan(&file.path, &source);
            if file.kind == Kind::Project {
                keep = keep_globs(&source);
            }
        }
    }
    for (owner, source) in retained {
        scan(owner, source);
    }
    for (owner, lines) in code {
        for line in lines {
            scan(&owner, &line);
        }
    }
    Ok(inventory.files.iter().filter(|file| {
        let piece = file.path.strip_prefix("ruins/").is_some_and(|name| {
            !name.contains('/') && name.to_ascii_lowercase().ends_with(".glb")
        });
        piece && !named.contains(file.path.as_str()) && !keep.iter().any(|pattern| glob(pattern, &file.path))
    }).map(|file| file.path.clone()).collect())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub entry_scene: String,
    pub scenes: usize,
    pub prefabs: usize,
    pub scripts: usize,
    pub layouts: usize,
    /// Scenes and prefabs with light probes, whose light can be finished before anybody plays.
    pub lit: usize,
    pub assets: usize,
    pub asset_bytes: u64,
    /// How large the files of each family are together. All text counts as a scene.
    pub weights: Vec<(Family, u64)>,
    pub is_3d: bool,
    pub stripped: usize,
    pub stripped_bytes: u64,
    /// What stays out, for the preview and the log.
    pub stripped_paths: Vec<String>,
    /// The models that name a file which is not there, and the names of these files.
    pub missing: BTreeSet<(String, String)>,
}

impl Manifest {
    /// How large all of it is before it is packed.
    pub fn bytes(&self) -> u64 {
        self.weights.iter().map(|(_, bytes)| bytes).sum()
    }

    /// How many files go along, with `project.hor`.
    pub const fn files(&self) -> usize {
        self.scenes + self.prefabs + self.scripts + self.layouts + self.assets + 1
    }
}

/// What a file that is no text of HIDL counts as.
fn family_of(path: &str) -> Family {
    horizon_ui::look::files::kind_of(Path::new(path)).0.family().unwrap_or(Family::Other)
}

/// Why a file ships.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Asker {
    /// Something that reads the file itself while the game runs, such as a script or a sprite.
    Game,
    /// `keep` in `project.hor`.
    Keep,
    /// A 3D component, which takes the cooked file where there is one.
    Cooked,
    /// Something with the name of a component that is a cooked one in one place and something else in another, or that
    /// is nowhere to be found.
    Unsure,
    /// Another file, by its path: a model, a list, or the picture that a surface map is for.
    File(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub kept: BTreeSet<String>,
    pub manifest: Manifest,
    /// Who asked for each of the kept files. The entry scene, the scripts and `project.hor` need nobody.
    asked: BTreeMap<String, BTreeSet<Asker>>,
}

impl Plan {
    /// The files that nobody reads once those in `cooked` are cooked: these themselves, and what only they name, such as
    /// the buffers of a glTF file. When in doubt a file ships, since one too many costs only space.
    pub(super) fn at_home(&self, cooked: &BTreeSet<String>) -> BTreeSet<String> {
        let mut home = BTreeSet::new();
        loop {
            let nobody_reads = |file: &String, askers: &BTreeSet<Asker>| {
                askers.iter().all(|asker| match asker {
                    Asker::Game | Asker::Keep | Asker::Unsure => false,
                    Asker::Cooked => cooked.contains(file),
                    Asker::File(by) => home.contains(by),
                })
            };
            let more: Vec<String> = self
                .asked
                .iter()
                .filter(|(file, askers)| !home.contains(*file) && nobody_reads(file, askers))
                .map(|(file, _)| file.clone())
                .collect();
            if more.is_empty() {
                return home;
            }
            home.extend(more);
        }
    }

    /// Whether a document or a script is known to read the file itself, wherever a cooked one may stand for it.
    pub(super) fn is_read(&self, file: &str) -> bool {
        self.asked.get(file).is_some_and(|askers| askers.contains(&Asker::Game))
    }
}

/// What `plan` has found so far.
#[derive(Default)]
struct Found<'a> {
    kept: BTreeSet<String>,
    asked: BTreeMap<String, BTreeSet<Asker>>,
    queue: VecDeque<&'a File>,
}

impl<'a> Found<'a> {
    fn add(&mut self, file: &'a File) {
        if self.kept.insert(file.path.clone()) {
            self.queue.push_back(file);
        }
    }

    fn ask(&mut self, file: &'a File, asker: Asker) {
        self.asked.entry(file.path.clone()).or_default().insert(asker);
        self.add(file);
    }
}

/// Works out what `root` ships. `fallback` names the entry scene when `project.hor` has no
/// `entry_scene`.
pub(crate) fn plan(
    root: &Path,
    inventory: &Inventory,
    fallback: Option<&str>,
) -> Result<Plan, String> {
    let files = &inventory.files;
    let index = Index::new(files);
    let read = |file: &File| -> Option<String> {
        (file.size <= MOST_TEXT)
            .then(|| fs::read_to_string(root.join(&file.path)).ok())
            .flatten()
    };
    let project = files.iter().find(|f| f.kind == Kind::Project);
    let source = project.and_then(read).unwrap_or_default();
    let keep = keep_globs(&source);
    let authored = project_value(&source, "entry_scene");
    let scenes: Vec<&File> = files.iter().filter(|f| f.kind == Kind::Scene).collect();
    let entry = authored
        .iter()
        .map(String::as_str)
        .chain(fallback)
        .find_map(|name| index.text("project.hor", name).into_iter().find(|f| f.kind == Kind::Scene))
        .or_else(|| {
            scenes
                .iter()
                .copied()
                .find(|f| f.path.to_ascii_lowercase().contains("main"))
        })
        .or_else(|| scenes.first().copied())
        .ok_or("No .scene.hor file to publish")?;

    let mut found = Found::default();
    let mut missing = BTreeSet::new();
    let mut components = HashMap::new();
    // What a document changes in a component of another one, which may not have been read yet.
    let mut changes: Vec<(&File, String)> = Vec::new();
    let entry_path = entry.path.clone();
    found.add(entry);
    for file in files {
        if matches!(file.kind, Kind::Project | Kind::Script) {
            found.add(file);
        }
        if keep.iter().any(|pattern| glob(pattern, &file.path)) {
            found.ask(file, Asker::Keep);
        }
    }
    while let Some(file) = found.queue.pop_front() {
        let itself = || Asker::File(file.path.clone());
        for map in index.maps(file) {
            found.ask(map, itself());
        }
        let ending = file.path.rsplit_once('.').map(|(_, ending)| ending.to_ascii_lowercase());
        let ending = ending.unwrap_or_default();
        if is_model(Path::new(&file.path)) {
            // A model has its own way to write the names of its files, and it may be larger than any other text.
            for name in named_by(&root.join(&file.path), u64::MAX) {
                match index.beside(&file.path, &name) {
                    Some(next) => found.ask(next, itself()),
                    None => _ = missing.insert((file.path.clone(), name)),
                }
            }
            continue;
        }
        if file.kind == Kind::Asset && !TEXT_ASSETS.contains(&&*ending) {
            continue;
        }
        let Some(source) = read(file) else {
            continue;
        };
        if file.kind == Kind::Asset && !file.path.ends_with(".hor") {
            for next in quoted_values(&source).iter().flat_map(|text| index.text(&file.path, text)) {
                found.ask(next, itself());
            }
            continue;
        }
        let is_look = [".material.hor", ".garment.hor"].iter().any(|end| file.path.to_ascii_lowercase().ends_with(end));
        let in_3d = is_look || matches!(file.kind, Kind::Scene | Kind::Prefab) && is_3d_document(source.as_bytes());
        for (next, way) in references(&index, &file.path, &source, in_3d, &mut components) {
            match way {
                Way::Cooked => found.ask(next, Asker::Cooked),
                Way::Other => found.ask(next, Asker::Game),
                Way::Of(component) => {
                    found.add(next);
                    changes.push((next, component));
                }
            }
        }
    }
    for (file, component) in changes {
        found.ask(file, components.get(&component).cloned().unwrap_or(Asker::Unsure));
    }
    let Found { kept, asked, .. } = found;

    let mut manifest = Manifest {
        entry_scene: entry_path,
        missing,
        ..Manifest::default()
    };
    for file in files {
        if kept.contains(&file.path) {
            if let Some(text) = matches!(file.kind, Kind::Scene | Kind::Prefab).then(|| read(file)).flatten() {
                manifest.lit += usize::from(text.contains("LightProbeVolume3D"));
                manifest.is_3d |= is_3d_document(text.as_bytes());
            }
            let family = if file.kind == Kind::Asset { family_of(&file.path) } else { Family::Scene };
            match manifest.weights.iter_mut().find(|(other, _)| *other == family) {
                Some((_, bytes)) => *bytes += file.size,
                None => manifest.weights.push((family, file.size)),
            }
            match file.kind {
                Kind::Scene => manifest.scenes += 1,
                Kind::Prefab => manifest.prefabs += 1,
                Kind::Layout => manifest.layouts += 1,
                Kind::Script => manifest.scripts += 1,
                Kind::Asset => {
                    manifest.assets += 1;
                    manifest.asset_bytes += file.size;
                }
                Kind::Project => {}
            }
        } else {
            manifest.stripped += 1;
            manifest.stripped_bytes += file.size;
            manifest.stripped_paths.push(file.path.clone());
        }
    }
    Ok(Plan { kept, manifest, asked })
}

/// A short size for the log and the preview.
pub(crate) fn bytes(count: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = count as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{count} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// `source` without its comments and trailing blanks, for a compact, stable baked copy.
pub(crate) fn strip_comments(source: &str) -> String {
    let chars: Vec<char> = source.replace("\r\n", "\n").chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            out.push(c);
            i += 1;
            while i < chars.len() {
                out.push(chars[i]);
                if chars[i] == '\\' && i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                i += 1;
                if chars[i - 1] == '"' {
                    break;
                }
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            // `///` documents the next item and stays; `//` is dropped.
            let keep = chars.get(i + 2) == Some(&'/');
            while i < chars.len() && chars[i] != '\n' {
                if keep {
                    out.push(chars[i]);
                }
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    let mut lines: Vec<&str> = out.lines().map(str::trim_end).collect();
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    let text = lines.join("\n");
    format!("{}\n", text.trim_matches('\n'))
}

#[cfg(test)]
mod tests {
    use super::super::cook3d::{can_run_in_a_browser, Cooked};
    use super::*;
    use crate::engine::incoming::glb;

    #[test]
    fn globs_cross_folders_only_with_two_stars() {
        assert!(glob("assets/**", "assets/a/b.png"));
        assert!(glob("assets/*.png", "assets/a.png"));
        assert!(!glob("assets/*.png", "assets/a/b.png"));
        assert!(glob("assets/**/*.ogg", "assets/audio/music/loop.ogg"));
        assert!(!glob("assets/?.png", "assets/ab.png"));
    }

    /// The files `plan` keeps of a project with these.
    fn kept(name: &str, files: &[(&str, &str)]) -> BTreeSet<String> {
        planned(name, files).kept
    }

    fn planned(name: &str, files: &[(&str, &str)]) -> Plan {
        let root = std::env::temp_dir().join(format!("hex-reach-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let plan = plan(&root, &Inventory::scan(&root, &[]).unwrap(), None).unwrap();
        let _ = fs::remove_dir_all(&root);
        plan
    }

    #[test]
    fn a_published_cut_keeps_the_named_bake_and_its_original() {
        let kept = kept("cut-assets", &[
            ("project.hor", "project { entry_scene: \"scenes/Main.scene.hor\" }"),
            ("scenes/Main.scene.hor", "scene 3d\nentity A { Mesh3D mesh { asset: \"ruins/Current.glb\" }, Cut3D cut { model: \"models/Original.glb\", baked: \"ruins/Current.glb\" } }"),
            ("models/Original.glb", ""),
            ("ruins/Current.glb", ""),
            ("ruins/Prior.glb", ""),
        ]);
        assert!(kept.contains("models/Original.glb"));
        assert!(kept.contains("ruins/Current.glb"));
        assert!(!kept.contains("ruins/Prior.glb"));
    }

    #[test]
    fn of_two_files_with_one_name_the_one_that_is_meant_ships() {
        let kept = kept("places", &[
            ("project.hor", "project { entry_scene: \"scenes/Main.scene.hor\" }"),
            ("scenes/Main.scene.hor", "scene 2d\nentity A { Tilemap2D map { asset: \"maps/a.tmx\" }, Sprite2D sprite { asset: \"hero.png\" } }\n"),
            ("scripts/Hero.hor", "func hit() { play_sound(\"hit.wav\"); }"),
            ("maps/a.tmx", "<image source=\"tiles.png\"/>"),
            ("maps/tiles.png", ""),
            // The game looks for what a scene or a script names in the folder of the project and nowhere else.
            ("hero.png", ""),
            ("scenes/hero.png", ""),
            ("assets/hero.png", ""),
            ("hit.wav", ""),
            ("scripts/hit.wav", ""),
            ("assets/hit.wav", ""),
        ]);
        let of: Vec<_> = kept.iter().filter(|path| !path.ends_with(".hor")).collect();
        assert_eq!(of, ["hero.png", "hit.wav", "maps/a.tmx", "maps/tiles.png"]);
    }

    #[test]
    fn the_inventory_recovers_an_interrupted_landscape_save_before_publishing() {
        use horizon::content::{ContentStore, DiskSource};
        use horizon::scene3d::streaming::edits::{Edits, Paint, Record, Stroke};
        use std::sync::Arc;

        let root = tempfile::tempdir().unwrap();
        let tiles = root.path().join("landscape/Valley");
        let store = ContentStore::new(Arc::new(DiskSource::with_root(root.path())));
        let edits = Edits::open(&store, "landscape/Valley").unwrap();
        edits.apply(Stroke(vec![Record::Paint { vertex: [0, 0], value: Paint { grass: Some(50), ..Paint::default() } }])).unwrap();
        edits.save().unwrap();
        let before = fs::read(tiles.join("0_0.tile")).unwrap();
        fs::write(tiles.join(".landscape-saving"), b"[[[0,0],true],[[1,0],false]]").unwrap();
        fs::write(tiles.join(".0_0.tile-before-save"), &before).unwrap();
        fs::write(tiles.join("0_0.tile"), b"some of the next stroke").unwrap();
        fs::write(tiles.join("1_0.tile"), b"a new tile from the next stroke").unwrap();
        Inventory::scan(root.path(), &[]).unwrap();
        assert!(!tiles.join(".landscape-saving").exists());
        assert!(!tiles.join("1_0.tile").exists());
        assert_eq!(fs::read(tiles.join("0_0.tile")).unwrap(), before);

        fs::write(tiles.join(".landscape-saving"), b"[[[0,0],true]]").unwrap();
        fs::write(tiles.join(".0_0.tile-before-save"), b"an unreadable tile").unwrap();
        let error = Inventory::scan(root.path(), &[]).err().expect("an unreadable backup stops publishing").to_string();
        assert!(error.contains(".0_0.tile-before-save") && error.contains("Restore the last saved tile or delete"), "{error}");
        assert_eq!(fs::read(tiles.join("0_0.tile")).unwrap(), before);
    }

    #[test]
    fn a_landscape_ships_with_what_was_changed_by_hand() {
        let kept = kept("landscape", &[
            ("project.hor", "project { entry_scene: \"scenes/Main.scene.hor\" }"),
            (
                "scenes/Main.scene.hor",
                "scene 3d\nentity Land { Landscape3D land { biome: \"prefabs/forest.prefab.hor\", edits: \"landscape/Valley\" } }\n\
                 entity Other : prefabs.hills { land.edits: \"landscape/Hills/\" }\n",
            ),
            ("prefabs/forest.prefab.hor", "prefab 3d\nentity Forest { GroundCover3D cover { kind: fern }, Mesh3D mesh { asset: \"models/fern.glb\" } }\n"),
            ("prefabs/hills.prefab.hor", "prefab 3d\nentity Hills { Landscape3D land { biome: \"prefabs/forest.prefab.hor\" } }\n"),
            ("models/fern.glb", ""),
            ("landscape/Valley/-3_12.plants", ""),
            ("landscape/Valley/-3_12.paint", ""),
            ("landscape/Valley/-3_12.tile", ""),
            ("landscape/Hills/0_0.tile", ""),
            ("landscape/Hills/.landscape.lock", ""),
            ("landscape/Hills/.landscape-saving", "[]"),
            ("landscape/Hills/.0_0.tile-before-save", ""),
            ("landscape/Valley/.0_0.tile-before-save", ""),
            ("landscape/Valley2/0_0.tile", ""),
            ("landscape/Old/0_0.tile", ""),
        ]);
        for path in ["landscape/Valley/-3_12.tile", "landscape/Hills/0_0.tile", "models/fern.glb"] {
            assert!(kept.contains(path), "{path} is missing in {kept:?}");
        }
        for path in ["landscape/Valley/-3_12.plants", "landscape/Valley/-3_12.paint", "landscape/Hills/.landscape.lock", "landscape/Hills/.landscape-saving", "landscape/Hills/.0_0.tile-before-save", "landscape/Valley/.0_0.tile-before-save", "landscape/Valley2/0_0.tile", "landscape/Old/0_0.tile"] {
            assert!(!kept.contains(path), "nothing names {path}");
        }
    }

    #[test]
    fn names_stand_for_documents_only() {
        let kept = kept("names", &[
            ("project.hor", "project { entry_scene: \"scenes/Main.scene.hor\" }"),
            ("scenes/Main.scene.hor", "scene 2d\nentity A : prefabs.coin { sprite.layer: 1 }\n"),
            ("prefabs/coin.prefab.hor", "prefab 2d\nentity Coin { Sprite2D sprite { asset: \"assets/sprites/coin.png\" } }\n"),
            ("scripts/A.hor", "func f() { let a = assets.sprites.hero; }"),
            ("assets/sprites/coin.png", ""),
            ("assets/sprites/hero.png", ""),
        ]);
        assert!(kept.contains("assets/sprites/coin.png"), "{kept:?}");
        assert!(!kept.contains("assets/sprites/hero.png"), "{kept:?}");
    }

    #[test]
    fn models_ship_with_the_files_they_are_made_of() {
        let root = std::env::temp_dir().join(format!("hex-reach-models-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("models")).unwrap();
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        write("project.hor", "project { entry_scene: \"Main.scene.hor\" }");
        write(
            "Main.scene.hor",
            r#"scene 3d
entity Ring { Mesh3D mesh { asset: "models/ring.glb" } }
entity Chair { Mesh3D mesh { asset: "models/room.gltf#Chair" } }
"#,
        );
        write("models/ring.glb", "");
        write("models/other.glb", "");
        write("models/room.gltf", r#"{"buffers":[{"uri":"room.bin"}],"images":[{"uri":"wood.png"}]}"#);
        write("models/room.bin", "");
        write("models/wood.png", "");
        let inventory = Inventory::scan(&root, &[]).unwrap();
        let plan = plan(&root, &inventory, None).unwrap();
        for name in ["ring.glb", "room.gltf", "room.bin", "wood.png"] {
            assert!(plan.kept.contains(&format!("models/{name}")), "{name}");
        }
        assert_eq!(plan.manifest.stripped_paths, ["models/other.glb"]);
        let _ = fs::remove_dir_all(&root);
    }

    /// Programs write a space in the address of a file as `%20`.
    #[test]
    fn a_gltf_ships_with_files_that_have_spaces_in_their_names() {
        let kept = kept("gltf-spaces", &[
            ("project.hor", "project { entry_scene: \"Main.scene.hor\" }"),
            ("Main.scene.hor", "scene 3d\nentity A { Mesh3D mesh { asset: \"models/old room.gltf\" } }\n"),
            (
                "models/old room.gltf",
                r#"{"buffers":[{"uri":"old%20room.bin"}],"images":[{"uri":"my%20maps/dark%20wood.png"},{"uri":"../b%C3%A4r.png"}]}"#,
            ),
            ("models/old room.bin", ""),
            ("models/my maps/dark wood.png", ""),
            ("models/my maps/light wood.png", ""),
            ("b\u{e4}r.png", ""),
        ]);
        let of: Vec<_> = kept.iter().filter(|path| !path.ends_with(".hor")).collect();
        assert_eq!(of, ["b\u{e4}r.png", "models/my maps/dark wood.png", "models/old room.bin", "models/old room.gltf"]);
    }

    /// An `.obj` names its materials in a file of their own, and only that one names the pictures.
    #[test]
    fn an_obj_ships_with_its_materials_and_their_pictures() {
        let far_down = format!("{}mtllib a.mtl b.mtl\n", "v 0 0 0\n".repeat(10_000));
        let kept = kept("obj-spaces", &[
            ("project.hor", "project { entry_scene: \"Main.scene.hor\" }"),
            (
                "Main.scene.hor",
                "scene 3d\nentity A { Mesh3D mesh { asset: \"models/chair.obj\" } }\nentity B { Mesh3D mesh { asset: \"models/far.obj\" } }\n",
            ),
            ("models/chair.obj", "# a chair\nmtllib \\\r\n old chair.mtl\nv 0 0 0\n"),
            ("models/old chair.mtl", "newmtl seat\nmap_Kd -s 1 1 1 \\\nmy maps\\dark wood.png\nnorm bumps.png\n"),
            ("models/my maps/dark wood.png", ""),
            ("models/bumps.png", ""),
            ("models/far.obj", &far_down),
            ("models/a.mtl", "newmtl a\nmap_Kd a.png\n"),
            ("models/b.mtl", "newmtl b\nbump -bm 0.5 b.png\n"),
            ("models/a.png", ""),
            ("models/b.png", ""),
            ("models/other.mtl", ""),
            ("models/other.png", ""),
        ]);
        let of: Vec<_> = kept.iter().filter(|path| !path.ends_with(".hor")).collect();
        assert_eq!(of, [
            "models/a.mtl",
            "models/a.png",
            "models/b.mtl",
            "models/b.png",
            "models/bumps.png",
            "models/chair.obj",
            "models/far.obj",
            "models/my maps/dark wood.png",
            "models/old chair.mtl",
        ]);
    }

    /// Most have everything in themselves, but the pictures can also lie beside one.
    #[test]
    fn a_glb_ships_with_the_pictures_outside_of_it() {
        let kept = kept("glb-outside", &[
            ("project.hor", "project { entry_scene: \"Main.scene.hor\" }"),
            ("Main.scene.hor", "scene 3d\nentity A { Mesh3D mesh { asset: \"models/dome.glb\" } }\n"),
            ("models/dome.glb", &glb(r#"{"images":[{"uri":"../sky/dark%20sky.png"},{"bufferView":0}]}"#)),
            ("sky/dark sky.png", ""),
            ("sky/other.png", ""),
        ]);
        let of: Vec<_> = kept.iter().filter(|path| !path.ends_with(".hor")).collect();
        assert_eq!(of, ["models/dome.glb", "sky/dark sky.png"]);
    }

    #[test]
    fn models_that_name_files_which_are_not_there_are_told() {
        let plan = planned("missing", &[
            ("project.hor", "project { entry_scene: \"Main.scene.hor\" }"),
            (
                "Main.scene.hor",
                "scene 3d\nentity A { Mesh3D mesh { asset: \"m/a.gltf\" } }\nentity B { Mesh3D mesh { asset: \"m/b.glb\" } }\nentity C { Mesh3D mesh { asset: \"m/c.obj\" } }\nentity D { Mesh3D mesh { asset: \"m/d.obj\" } }\n",
            ),
            ("m/a.gltf", r#"{"buffers":[{"uri":"a.bin"},{"uri":"data:,x"}],"images":[{"uri":"dark%20wood.png"},{"uri":"dark%20wood.png"}]}"#),
            ("m/a.bin", ""),
            ("m/b.glb", &glb(r#"{"images":[{"uri":"far.png"},{"uri":"../../up.png"}]}"#)),
            // The engine would not look here.
            ("far.png", ""),
            ("m/c.obj", "mtllib c.mtl\n"),
            ("m/c.mtl", "newmtl c\nmap_Kd -bm 1 -o 0 0 old wood.png\ndisp nobody shows it.png\n"),
            ("m/d.obj", "mtllib old d.mtl\n"),
            ("m/lonely.gltf", r#"{"images":[{"uri":"nobody.png"}]}"#),
        ]);
        let missing: Vec<_> = plan.manifest.missing.iter().map(|(model, file)| (&**model, &**file)).collect();
        assert_eq!(missing, [
            ("m/a.gltf", "dark wood.png"),
            ("m/b.glb", "../../up.png"),
            ("m/b.glb", "far.png"),
            ("m/c.obj", "old wood.png"),
            ("m/d.obj", "old d.mtl"),
        ]);
        assert!(!plan.kept.contains("far.png"));
    }

    /// What only cooked models and materials ask for stays at home. Whatever anybody else reads ships.
    #[test]
    fn a_file_stays_at_home_only_if_all_who_asked_for_it_are_cooked() {
        let plan = planned("home", &[
            ("project.hor", "project { entry_scene: \"Main.scene.hor\", keep: [\"m/wo*.png\", \"kept/*.obj\"] }"),
            (
                "Main.scene.hor",
                r#"scene 3d
entity Room { Mesh3D mesh { asset: "m/room.gltf#Chair" }, Material3D paint { maps: { base_color: "m/paint.png" } } }
entity Kept { Mesh3D mesh { asset: "kept/box.obj" } }
entity Table : prefabs.table { mesh.asset: "m/round.obj", paint.maps.base_color: "m/red.png", door.asset: "m/door.obj" }
entity Broken { Mesh3D mesh { asset: "m/broken.gltf" } }
entity Swap { Swapper swap { asset: "m/swap.obj" }, Mesh3D mesh { asset: "m/swap.obj" } }
"#,
            ),
            (
                "prefabs/table.prefab.hor",
                "prefab 3d\nentity Table { Mesh3D mesh { asset: \"m/table.obj\" }, Material3D paint { }, Door door { } }\n",
            ),
            ("Show.hor", "func show(name: text) { sprite.asset = $\"m/{name}.png\"; sprite.asset = \"m/hero.png\"; }\nlet maps = [\"maps/a.tmx\", \"maps/list.json\"];"),
            (
                "m/room.gltf",
                r#"{"buffers":[{"uri":"room.bin"}],"images":[{"uri":"wood.png"},{"uri":"stone.png"},{"uri":"leaf.png"},{"uri":"hero_n.png"},{"uri":"grass.png"},{"uri":"both.png"}]}"#,
            ),
            ("m/room.bin", ""),
            // A glob keeps it, for the path that the script puts together.
            ("m/wood.png", ""),
            // Of two with one name only the other one is in the map.
            ("maps/a.tmx", "<image source=\"../tiles/stone.png\"/>"),
            ("m/stone.png", ""),
            ("tiles/stone.png", ""),
            ("maps/list.json", "[\"m/leaf.png\", \"m/grass_orm.png\"]"),
            ("m/leaf.png", ""),
            // The script shows the picture, and nobody but the model names its surface map.
            ("m/hero.png", ""),
            ("m/hero_n.png", ""),
            ("m/grass.png", ""),
            // The map of a picture that stays at home does as well.
            ("m/grass_n.png", ""),
            // Unless somebody else asks for it, here the list.
            ("m/grass_orm.png", ""),
            ("m/paint.png", ""),
            ("m/red.png", ""),
            ("m/table.obj", ""),
            ("m/round.obj", ""),
            ("m/door.obj", ""),
            ("m/swap.obj", ""),
            // What can't be cooked ships with its files, also with those that a cooked one names.
            ("m/broken.gltf", r#"{"buffers":[{"uri":"broken.bin"}],"images":[{"uri":"both.png"}]}"#),
            ("m/broken.bin", ""),
            ("m/both.png", ""),
            ("kept/box.obj", "mtllib box.mtl\n"),
            ("kept/box.mtl", "newmtl a\n"),
        ]);
        let cooked = ["m/room.gltf", "m/paint.png", "m/red.png", "m/table.obj", "m/round.obj", "m/door.obj", "m/swap.obj", "kept/box.obj"];
        let home = plan.at_home(&cooked.map(str::to_owned).into());
        assert_eq!(home.iter().collect::<Vec<_>>(), [
            "m/grass.png",
            "m/grass_n.png",
            "m/paint.png",
            "m/red.png",
            "m/room.bin",
            "m/room.gltf",
            "m/round.obj",
            "m/stone.png",
            "m/table.obj",
        ]);
        assert!(home.is_subset(&plan.kept));
        assert!(plan.kept.contains("m/grass_orm.png"));
        assert!(plan.at_home(&BTreeSet::new()).is_empty());
    }

    /// Two components can have one name, and then nobody knows which of them `mesh.asset` means. The file ships, but it
    /// is no reason to refuse a game for the browser.
    #[test]
    fn a_name_that_two_components_share_refuses_no_browser() {
        let scene = "scene 3d\nentity Table : prefabs.table { mesh.asset: \"m/round.obj\", door.asset: \"m/door.obj\" }\nentity Hero : prefabs.player { }\n";
        let plan = planned("shared", &[
            ("project.hor", "project { entry_scene: \"Main.scene.hor\" }"),
            ("Main.scene.hor", scene),
            ("prefabs/table.prefab.hor", "prefab 3d\nentity Table { Mesh3D mesh { }, Door door { } }\n"),
            ("prefabs/player.prefab.hor", "prefab 3d\nentity Player { PrototypeBlock3D mesh { } }\n"),
            ("m/round.obj", ""),
            ("m/door.obj", ""),
        ]);
        assert!(plan.kept.contains("prefabs/player.prefab.hor"));
        let cooked = |files: &[&str]| Cooked {
            replaced: files.iter().map(|&file| file.to_owned()).collect(),
            ..Cooked::default()
        };
        let entries = [("Main.scene.hor".to_owned(), scene.as_bytes().to_vec())].into();
        let runs = |asset: &str, cooked: &Cooked| can_run_in_a_browser(&entries, &[asset], &plan, cooked).is_ok();
        let both = cooked(&["m/round.obj", "m/door.obj"]);
        assert!(plan.at_home(&both.replaced).is_empty());
        assert!(runs("m/round.obj", &both));
        // Without a cooked file it can't be shown there, and a door always reads the file itself.
        assert!(!runs("m/round.obj", &cooked(&[])));
        assert!(!runs("m/door.obj", &both));
    }

    #[test]
    fn scenes_that_scripts_name_ship_with_what_is_in_them() {
        let root = std::env::temp_dir().join(format!("hex-reach-scenes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("scenes")).unwrap();
        fs::create_dir_all(root.join("models")).unwrap();
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        write("project.hor", "project { entry_scene: \"scenes/menu.scene.hor\" }");
        for name in ["menu", "level1", "level_2", "secret", "draft"] {
            write(&format!("scenes/{name}.scene.hor"), &format!("scene 3d\nentity Room {{ Mesh3D mesh {{ asset: \"models/{name}.glb\" }} }}\n"));
            write(&format!("models/{name}.glb"), "");
        }
        // A scene is a value, so it need not stand in the call.
        write(
            "Game.hor",
            "let levels = [scenes.level1, scenes.level_2];\nbehaviour Door { on enter(o) { change_scene(scenes.secret, fade: 0s); } }",
        );
        let inventory = Inventory::scan(&root, &[]).unwrap();
        let plan = plan(&root, &inventory, None).unwrap();
        assert_eq!(plan.manifest.scenes, 4);
        assert_eq!(plan.manifest.stripped_paths, ["models/draft.glb", "scenes/draft.scene.hor"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn presets_of_the_environment_ship_with_what_they_build_on() {
        let plan = planned("presets", &[
            ("project.hor", "project { entry_scene: \"Main.scene.hor\" }"),
            ("Main.scene.hor", "scene 3d\nentity Sky { Environment3D environment { } }\n"),
            ("Night.hor", "func fall() { environment.blend_to(environments.storm_night, 20s); }"),
            ("environments/storm_night.environment.hor", "environment Storm: environments.rain { grading: { lut: \"looks/cold.cube\" } }"),
            ("environments/rain.environment.hor", "environment Rain { weather: { rain: 0.4 } }"),
            ("environments/noon.environment.hor", "environment Noon { time_of_day: 12 }"),
            ("looks/cold.cube", ""),
        ]);
        for path in ["environments/storm_night.environment.hor", "environments/rain.environment.hor", "looks/cold.cube"] {
            assert!(plan.kept.contains(path), "{path}");
        }
        assert!(!plan.kept.contains("environments/noon.environment.hor"));
    }

    /// A material file is read by the game, and its textures are cooked, also those of what it builds on and of its layer.
    #[test]
    fn material_files_ship_with_their_textures() {
        let plan = planned("materials", &[
            ("project.hor", "project { entry_scene: \"Main.scene.hor\" }"),
            (
                "Main.scene.hor",
                "scene 3d\nentity Wall { PrototypeBlock3D block { }, Material3D paint { material: \"materials/wet.material.hor\", maps: { normal: \"m/n.png\" } } }\n",
            ),
            ("Rain.hor", "behaviour Rain { on ready { me.paint.material = materials.dry; } }"),
            ("materials/wet.material.hor", "material Wet: materials.brick { layer: { material: \"materials/moss.material.hor\", mask: \"m/mask.png\" } }"),
            ("materials/brick.material.hor", "material Brick { maps: { base_color: \"m/brick.png\" } }"),
            ("materials/moss.material.hor", "material Moss { maps: { height: \"m/moss.png\" } }"),
            ("materials/dry.material.hor", "material Dry { }"),
            ("materials/steel.material.hor", "material Steel { }"),
            ("m/n.png", ""),
            ("m/mask.png", ""),
            ("m/brick.png", ""),
            ("m/moss.png", ""),
        ]);
        for path in ["wet", "brick", "moss", "dry"].map(|name| format!("materials/{name}.material.hor")) {
            assert!(plan.kept.contains(&path), "{path}");
        }
        for path in ["m/n.png", "m/mask.png", "m/brick.png", "m/moss.png"] {
            assert!(plan.kept.contains(path), "{path}");
        }
        assert!(!plan.kept.contains("materials/steel.material.hor"));
    }

    /// The model of a garment is cooked and its fabric is read, also for one that only a script names.
    #[test]
    fn garments_ship_with_their_models_and_fabrics() {
        let plan = planned("garments", &[
            ("project.hor", "project { entry_scene: \"Main.scene.hor\" }"),
            ("Main.scene.hor", "scene 3d\nentity Ada { Garment3D top { garment: \"clothes/shirt.garment.hor\" }, Outfit3D outfit { } }\n"),
            ("Dresser.hor", "behaviour Dresser { on ready { me.outfit.wear(garments.coat); } }"),
            ("clothes/shirt.garment.hor", r#"let garment = { slot: "top", model: "clothes/shirt.glb", fabric: "materials/wool.material.hor", covers_garments: { "clothes/hat.obj": [] } };"#),
            ("clothes/coat.garment.hor", "let garment = { slot: \"outer\", model: \"clothes/coat.obj\" };"),
            ("clothes/hat.garment.hor", "let garment = { slot: \"hat\", model: \"clothes/hat.obj\" };"),
            ("materials/wool.material.hor", "material Wool { }"),
            ("clothes/shirt.glb", ""),
            ("clothes/coat.obj", ""),
            ("clothes/hat.obj", ""),
        ]);
        for path in ["clothes/shirt.garment.hor", "clothes/coat.garment.hor", "clothes/shirt.glb", "clothes/coat.obj", "materials/wool.material.hor"] {
            assert!(plan.kept.contains(path), "{path}");
        }
        assert!(!plan.kept.contains("clothes/hat.garment.hor") && !plan.kept.contains("clothes/hat.obj"));
    }

    #[test]
    fn surface_maps_ship_with_what_they_are_for() {
        let root = std::env::temp_dir().join(format!("hex-reach-maps-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sprites")).unwrap();
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        write("project.hor", "let project = { entry_scene: \"Main.scene.hor\" };");
        write(
            "Main.scene.hor",
            r#"scene 2d
entity Hero : "Hero.prefab.hor" { sprite.normal_map: "sprites/dents.png" }
entity Torch {
  Sprite2D sprite {
    asset: "sprites/torch.png",
    orm_map: "sprites/metal.png",
    emissive_map: "sprites/fire.png",
  },
}
"#,
        );
        write(
            "Hero.prefab.hor",
            r#"prefab 2d
entity Hero {
  Sprite2D sprite {
    asset: "sprites/idle.png",
    normal_map: "sprites/bumps.png",
    orm_map: "sprites/mask.png",
    emissive_map: "sprites/eyes.png",
  },
}
"#,
        );
        write("Hero.hor", "behaviour Hero { on ready { me.sprite.asset = \"sprites/run.png\"; } }");
        let shipped = [
            "dents", "torch", "metal", "fire", "idle", "bumps", "mask", "eyes", "run", "run_n",
            "run_orm", "run_e", "idle_normal",
        ];
        for name in shipped.iter().chain(&["walk", "walk_n"]) {
            write(&format!("sprites/{name}.png"), "");
        }
        let inventory = Inventory::scan(&root, &[]).unwrap();
        let plan = plan(&root, &inventory, None).unwrap();
        for name in shipped {
            assert!(plan.kept.contains(&format!("sprites/{name}.png")), "{name}");
        }
        assert_eq!(
            plan.manifest.stripped_paths,
            ["sprites/walk.png", "sprites/walk_n.png"]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn comments_are_dropped_but_doc_comments_and_strings_stay() {
        let text = strip_comments("// a\nlet x = \"//y\"; /* b */\n\n\n/// doc\nlet z = 1;  \n");
        assert_eq!(text, "let x = \"//y\";\n\n/// doc\nlet z = 1;\n");
    }
}
