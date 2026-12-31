//! Files that come from outside the project, let go over the Engine workspace. They are copied into the folder where
//! others of their kind are, beside the window, and whatever a model needs comes along with it.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::Vec2;
use horizon_core::Rect;
use horizon_input::Modifiers;

use super::{EngineWorkspaceView, clips};
use super::assets_dock::Category;
use super::file_editor::{ProjectSave, copy_relative, remove_project_file, save_project_file};
use super::nature_set::Offer;

/// Formats of 3D programs that Hex can't read.
const FOREIGN: [&str; 8] = ["blend", "dae", "3ds", "max", "stl", "ply", "usd", "usdz"];

/// What was let go together, and where.
pub(super) struct Incoming {
    pub(super) results: Receiver<Result<Arrived, String>>,
    /// Only one alone goes into the scene, several would all stand in the same place.
    pub(super) place: Option<Vec2>,
}

pub(super) enum Arrived {
    /// It lies in the project now.
    File(PathBuf),
    /// It is there for its clips. It stays where it is until somebody takes one of them.
    Clips(PathBuf),
    /// The models of the biomes are in the project, and this says how many.
    Set(String),
}

/// Whether nothing but clips is read from such a file. A `.glb` may have a model or clips in it, or both.
fn has_only_clips(file: &Path) -> bool {
    matches!(&*ending(file), "fbx" | "bvh")
}

fn ending(file: &Path) -> String {
    file.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase()
}

/// The kind of a file that belongs into a project as it is. Texts such as scripts and scenes are opened instead.
fn kind_of(file: &Path) -> Option<Category> {
    Category::path(file).filter(|kind| {
        matches!(kind, Category::Models | Category::Sprites | Category::Audio | Category::Tilemaps)
    })
}

/// Whether it is for [`EngineWorkspaceView::take_files`].
pub(crate) fn is_for_the_project(file: &Path) -> bool {
    kind_of(file).is_some() || has_only_clips(file) || FOREIGN.contains(&&*ending(file)) || matches!(&*ending(file), "bin" | "mtl")
}

/// `%20` and the like in the address of a file.
pub(super) fn plain(address: &str) -> String {
    let bytes = address.as_bytes();
    let mut plain = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%').then(|| address.get(at + 1..at + 3)).flatten();
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) => {
                plain.push(byte);
                at += 3;
            }
            None => {
                plain.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&plain).into_owned()
}

/// How far into an `.obj` it is enough to look while somebody waits. It may be large, and most programs name what
/// belongs to it at its top.
pub(super) const TOP: u64 = 1 << 16;

/// What stands behind `mtllib` in the first `most` bytes of an `.obj`.
fn libraries(model: &Path, most: u64) -> Vec<String> {
    let Ok(file) = std::fs::File::open(model) else { return vec![] };
    let mut file = BufReader::new(file.take(most));
    let (mut line, mut found) = (Vec::new(), Vec::new());
    while file.read_until(b'\n', &mut line).is_ok_and(|count| count > 0) {
        // The next line belongs to it.
        if let Some(start) = line.trim_ascii_end().strip_suffix(b"\\") {
            line.truncate(start.len());
            line.push(b' ');
            continue;
        }
        if let Some(rest) = line.trim_ascii_start().strip_prefix(b"mtllib")
            && rest.first().is_some_and(u8::is_ascii_whitespace)
        {
            found.push(String::from_utf8_lossy(rest).trim().replace('\\', "/"));
        }
        line.clear();
    }
    found
}

/// The name of a picture in a line of an `.mtl`, without the options before it. It can have spaces, and so can they.
fn without_options(line: &str) -> String {
    let mut words = line.split_whitespace().peekable();
    while let Some(option) =
        words.next_if(|word| word.starts_with('-') && word[1..].starts_with(|c: char| c.is_ascii_alphabetic()))
    {
        // How many words can follow, and whether all of them are there.
        let (most, fixed) = match option {
            "-o" | "-s" | "-t" => (3, false),
            "-mm" => (2, true),
            _ => (1, true),
        };
        for _ in 0..most {
            if words.next_if(|word| fixed || word.parse::<f32>().is_ok()).is_none() {
                break;
            }
        }
    }
    words.collect::<Vec<_>>().join(" ")
}

/// The JSON of a glTF file, which stands before everything else in one that is binary.
pub(super) fn json_of(model: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(model)?;
    let mut json = Vec::new();
    file.by_ref().take(20).read_to_end(&mut json)?;
    if !json.starts_with(b"glTF") {
        file.read_to_end(&mut json)?;
        return Ok(json.strip_prefix(b"\xef\xbb\xbf").map(<[u8]>::to_vec).unwrap_or(json));
    }
    let length = match json.get(12..) {
        Some(&[a, b, c, d, b'J', b'S', b'O', b'N']) => u32::from_le_bytes([a, b, c, d]),
        _ => 0,
    };
    json.clear();
    file.take(length.into()).read_to_end(&mut json)?;
    Ok(json)
}

/// Whether other files can belong to it.
pub(super) fn is_model(file: &Path) -> bool {
    matches!(&*ending(file), "gltf" | "glb" | "obj")
}

/// The files that a model names, by their paths from its folder, also those that are not there. Of an `.obj` only the
/// first `most` bytes are looked at.
pub(super) fn named_by(model: &Path, most: u64) -> Vec<String> {
    let folder = model.parent().unwrap_or(Path::new(""));
    let is_there = |name: &String| folder.join(name).is_file();
    let mut named = Vec::new();
    match &*ending(model) {
        "gltf" | "glb" => {
            let json = json_of(model).unwrap_or_default();
            let Ok(document) = serde_json::from_slice::<serde_json::Value>(&json) else { return vec![] };
            let lists = ["buffers", "images"].into_iter().filter_map(|list| document[list].as_array());
            let addresses = lists.flatten().filter_map(|item| item["uri"].as_str());
            let is_inside = |uri: &str| uri.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("data:"));
            named.extend(addresses.filter(|uri| !is_inside(uri)).map(plain));
        }
        "obj" => {
            for line in libraries(model, most) {
                // One line can name several libraries, but most programs also write a name with spaces as it is.
                let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
                let several = !is_there(&line) && words.iter().any(is_there);
                for library in if several { words } else { vec![line] } {
                    let text = std::fs::read(folder.join(&library)).unwrap_or_default();
                    let text = String::from_utf8_lossy(&text).replace("\\\r\n", " ").replace("\\\n", " ");
                    for line in text.lines() {
                        let Some((word, rest)) = line.trim().split_once(char::is_whitespace) else { continue };
                        let is_shown = matches!(
                            word,
                            "map_Kd" | "map_Bump" | "map_bump" | "bump" | "norm" | "map_Ke" | "map_Pr" | "map_Pm"
                        );
                        if is_shown || word.starts_with("map_") || word == "disp" {
                            let name = without_options(rest).replace('\\', "/");
                            // Nobody misses one that the engine doesn't show.
                            if is_shown || is_there(&name) {
                                named.push(name);
                            }
                        }
                    }
                    named.push(library);
                }
            }
        }
        _ => {}
    }
    named.retain(|name| !name.is_empty());
    named
}

/// A binary glTF file with nothing but its JSON.
#[cfg(test)]
pub(super) fn glb(json: &str) -> String {
    let json = format!("{json:<width$}", width = json.len().next_multiple_of(4));
    let word = |number: usize| {
        assert!(number < 128, "more would be no text");
        format!("{}\0\0\0", char::from(number as u8))
    };
    format!("glTF{}{}{}JSON{json}", word(2), word(20 + json.len()), word(json.len()))
}

/// The files a model comes with, those that are there. An error if they can't keep their place beside it.
fn companions(model: &Path) -> Result<BTreeSet<String>, String> {
    let folder = model.parent().unwrap_or(Path::new(""));
    let named: BTreeSet<String> = named_by(model, TOP).into_iter().filter(|name| folder.join(name).is_file()).collect();
    let inside = |name: &&String| Path::new(name).components().all(|part| matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir));
    match named.iter().find(|name| !inside(name)) {
        Some(name) => Err(format!(
            "{} requires {name}, which isn't in the same folder. Export the model as a single .glb file and drop that.",
            model.file_name().unwrap_or_default().to_string_lossy()
        )),
        None => Ok(named),
    }
}

/// The folder where most files of a kind are, or the usual one.
fn home(root: &Path, files: &[PathBuf], kind: Category) -> PathBuf {
    let models: BTreeSet<&Path> =
        files.iter().filter(|file| kind_of(file) == Some(Category::Models)).filter_map(|file| file.parent()).collect();
    let mut folders: BTreeMap<&Path, usize> = BTreeMap::new();
    for file in files.iter().filter(|file| kind_of(file) == Some(kind)) {
        let Some(folder) = file.parent() else { continue };
        // Pictures beside a model are its textures. A model with files of its own has a folder of its own.
        let folder = match kind {
            Category::Sprites if models.contains(folder) => continue,
            Category::Models if folder.file_name() == file.file_stem() => folder.parent().unwrap_or(folder),
            _ => folder,
        };
        *folders.entry(folder).or_default() += 1;
    }
    // Of equal ones it is the first, which is the one further up.
    let most = folders.into_iter().rev().max_by_key(|(_, count)| *count);
    most.map(|(folder, _)| folder.to_owned()).filter(|folder| folder.starts_with(root)).unwrap_or_else(|| {
        let name = match kind {
            Category::Models => "models",
            Category::Audio => "sounds",
            Category::Tilemaps => "tilemaps",
            _ => "sprites",
        };
        let assets = root.join("assets");
        if assets.is_dir() { assets.join(name) } else { root.join(name) }
    })
}

/// Whether two files hold the same.
pub(super) fn alike(a: &Path, b: &Path) -> bool {
    let read = || -> std::io::Result<bool> {
        let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
        if a.metadata()?.len() != b.metadata()?.len() {
            return Ok(false);
        }
        let (mut left, mut right) = (vec![0; 1 << 16], vec![0; 1 << 16]);
        loop {
            let count = a.read(&mut left)?;
            if count == 0 {
                return Ok(true);
            }
            b.read_exact(&mut right[..count])?;
            if left[..count] != right[..count] {
                return Ok(false);
            }
        }
    };
    read().unwrap_or(false)
}

/// Copies a file under a name that nobody looks at and gives it its own once all of it is there.
pub(super) fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    let folder = to.parent().unwrap_or(Path::new(""));
    std::fs::create_dir_all(folder)?;
    let part = folder.join(format!(".{}.part", to.file_name().unwrap_or_default().to_string_lossy()));
    let copied = std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to));
    if copied.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    copied
}

/// Copies a file with everything it needs into `home` and says where it is now. One that is there already is taken as
/// it is, and another one of that name stays.
pub(super) fn take_in(root: &Path, home: &Path, file: &Path) -> Result<PathBuf, String> {
    take_in_with(root, home, file, |model, _| Ok(model.to_owned()))
}

pub(super) fn create_file(root: &Path, file: &Path, bytes: &[u8]) -> Result<(), String> {
    match save_project_file(root, file, bytes, |disk| disk.is_none())? {
        ProjectSave::Written => Ok(()),
        ProjectSave::Changed(_) => Err(format!("{} is already in this project.", file.display())),
    }
}

/// Writes new files into the project, all of them or none.
pub(super) fn create_files(root: &Path, files: Vec<(PathBuf, Vec<u8>)>) -> Result<Vec<PathBuf>, String> {
    let mut written = Vec::new();
    for (path, bytes) in files {
        if let Err(why) = create_file(root, &path, &bytes) {
            return Err(take_back(root, written, why));
        }
        written.push((path, fingerprint(&bytes)));
    }
    Ok(written.into_iter().map(|(path, _)| path).collect())
}

/// Removes what a failed import wrote. Gives the reason, and with it what had to stay.
fn take_back(root: &Path, written: Vec<(PathBuf, u64)>, mut why: String) -> String {
    for (path, saved) in written.into_iter().rev() {
        match remove_project_file(root, &path, |disk| disk.map(fingerprint) == Some(saved)) {
            Ok(ProjectSave::Written) => {}
            Ok(ProjectSave::Changed(_)) => why.push_str(&format!(" {} has since changed.", path.display())),
            Err(cleanup) => why.push_str(&format!(" {cleanup}")),
        }
    }
    why
}

fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    hash.finish()
}

/// Lets a caller finish an import, and takes back the files made here if any step fails.
pub(super) fn take_in_with<T>(
    root: &Path,
    home: &Path,
    file: &Path,
    finish: impl FnOnce(&Path, Vec<PathBuf>) -> Result<T, String>,
) -> Result<T, String> {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let beside = companions(file)?;
    let from = file.parent().unwrap_or(Path::new(""));
    for number in 1.. {
        let numbered = if number == 1 { stem.clone() } else { format!("{stem}_{number}") };
        let to = if beside.is_empty() {
            home.join(&numbered).with_added_extension(ending(file))
        } else {
            home.join(&numbered).join(&name)
        };
        let folder = to.parent().unwrap_or(home).to_owned();
        if to.exists() {
            if alike(file, &to) && beside.iter().all(|name| alike(&from.join(name), &folder.join(name))) {
                return finish(&to, vec![]);
            }
            continue;
        }
        let companions = beside.iter().map(|name| (from.join(name), folder.join(name)));
        if companions.clone().any(|(from, to)| to.exists() && !alike(&from, &to)) {
            continue;
        }
        let mut written = Vec::<(PathBuf, u64)>::new();
        let copied = (|| {
            // The model itself comes last, so that nobody reads it without the others.
            let pending = companions.filter(|(from, to)| !alike(from, to)).chain([(file.to_owned(), to.clone())]);
            for (from, target) in pending {
                let relative = copy_relative(root, &target)?;
                let bytes = std::fs::read(&from).map_err(|error| format!("Can't read {}: {error}", from.display()))?;
                create_file(root, &relative, &bytes)?;
                written.push((relative, fingerprint(&bytes)));
            }
            finish(&to, written.iter().map(|(path, _)| path.clone()).collect())
        })();
        return copied.map_err(|why| take_back(root, written, why));
    }
    unreachable!("there is always another number")
}

/// Copies one file into the folder of a project where others of its kind are, and says where it is now.
pub(super) fn bring(root: &Path, files: &[PathBuf], file: &Path) -> Result<PathBuf, String> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    match kind_of(file) {
        Some(kind) => take_in(root, &home(root, files, kind), file),
        None if FOREIGN.contains(&&*ending(file)) => Err(format!("Can't read {name}. Models must be .glb, .gltf or .obj files. In Blender, export as glTF 2.0 (.glb).")),
        None => Err(format!("{name} isn't a model, texture, sound or tilemap.")),
    }
}

impl EngineWorkspaceView {
    /// Takes files that were let go at `at` into the project. One alone is also put into the scene there, if the scene
    /// shows such things.
    pub(crate) fn take_files(&mut self, mut files: Vec<PathBuf>, at: Vec2) {
        let Some(root) = self.root.clone() else {
            return self.push_console("Open a project before dropping files".into(), true);
        };
        if let [file] = files.as_slice()
            && self.editors.drop_file(file, at)
        {
            return;
        }
        // What a model brings along itself, when the whole folder was dropped.
        let brought: BTreeSet<PathBuf> = files
            .iter()
            .flat_map(|file| named_by(file, TOP).into_iter().map(|name| file.parent().unwrap_or(Path::new("")).join(name)))
            .collect();
        files.retain(|file| !brought.contains(file));
        let mut jobs = Vec::new();
        let mut clips = Vec::new();
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match kind_of(&file) {
                Some(kind) => jobs.push((home(&root, &self.files(), kind), file)),
                None if has_only_clips(&file) => clips.push(file),
                None if FOREIGN.contains(&&*ending(&file)) => self.push_console(
                    format!("Can't import {name}. Supported model formats: .glb, .gltf, .obj."),
                    true,
                ),
                None => self.push_console(format!("{name} is part of a model. Drop the .gltf or .obj file instead."), true),
            }
        }
        if jobs.is_empty() && clips.is_empty() {
            return;
        }
        let place = (jobs.len() + clips.len() == 1).then_some(at);
        let (send, results) = channel();
        let work = move || {
            let clips = clips.into_iter().map(|file| (None, file));
            for (home, file) in jobs.into_iter().map(|(home, file)| (Some(home), file)).chain(clips) {
                let result = match home {
                    // What a `.glb` is for can only be said once it is read.
                    Some(_) if place.is_some() && clips::is_for_its_clips(&file) => Ok(Arrived::Clips(file)),
                    Some(home) if !file.starts_with(&root) => take_in(&root, &home, &file).map(Arrived::File),
                    Some(_) => Ok(Arrived::File(file)),
                    None => Ok(Arrived::Clips(file)),
                };
                if send.send(result).is_err() {
                    return;
                }
            }
        };
        match std::thread::Builder::new().name("files into the project".into()).spawn(work) {
            Ok(_) => self.incoming.push(Incoming { results, place }),
            Err(error) => self.push_console(format!("Can't copy the files: {error}"), true),
        }
    }

    /// Whether files are still on their way.
    pub(crate) fn is_taking_files(&self) -> bool {
        !self.incoming.is_empty()
    }

    /// Puts what has arrived into the scene. Whether something is to be drawn again.
    pub(crate) fn follow_incoming(&mut self, bounds: Rect) -> bool {
        let mut arrived = Vec::new();
        self.incoming.retain(|incoming| {
            loop {
                match incoming.results.try_recv() {
                    Ok(result) => arrived.push((result, incoming.place)),
                    Err(error) => break error == TryRecvError::Empty,
                }
            }
        });
        let any = !arrived.is_empty();
        for (result, place) in arrived {
            match result {
                Ok(Arrived::Clips(file)) if place.is_some() => self.try_clips(file),
                Ok(Arrived::Clips(file)) => {
                    let name = file.file_name().unwrap_or_default().to_string_lossy();
                    self.push_console(format!("{name} contains animation clips. Drop it alone to preview them on a character."), true);
                }
                Ok(Arrived::File(file)) => {
                    self.push_console(format!("{} added to the project", self.reference(&file)), false);
                    let view = self.layout(bounds).view;
                    let shown = if self.is_3d() { Category::Models } else { Category::Sprites };
                    let Some(at) = place.filter(|at| view.contains(*at) && kind_of(&file) == Some(shown)) else { continue };
                    if self.document.is_none() || self.running {
                        continue;
                    }
                    if self.is_3d() {
                        self.drop_3d(file, at, view, Modifiers::default());
                    } else {
                        let world = self.viewport.snapped(self.viewport.to_world(view, at));
                        self.spawn_asset(file, None, world);
                    }
                }
                Ok(Arrived::Set(says)) => self.push_console(says, false),
                Err(error) => self.push_console(error, true),
            }
        }
        // Whether they are there or not, the panel no longer says that they are on their way.
        let is_copying = self.view3d.get_mut().as_ref().is_some_and(|view| matches!(view.brush.offer, Offer::Copies(_)));
        if any && is_copying {
            self.renew_biome();
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("hex-incoming-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let file = self.0.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, text).unwrap();
            file
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_model_brings_its_files_along() {
        let (outside, project) = (Folder::new("from"), Folder::new("to"));
        let text = r#"{"buffers":[{"uri":"my%20room.bin"}],"images":[{"uri":"tex/wood.png"},{"uri":"gone.png"},{"uri":"data:abc"}]}"#;
        let room = outside.write("room.gltf", text);
        outside.write("my room.bin", "12345");
        outside.write("tex/wood.png", "wood");
        let home = project.0.join("models");
        let take = |file: &Path| take_in(&project.0, &home, file);
        let there = take(&room).unwrap();
        assert_eq!(there, home.join("room/room.gltf"));
        assert_eq!(std::fs::read_to_string(home.join("room/my room.bin")).unwrap(), "12345");
        assert!(home.join("room/tex/wood.png").is_file());
        assert_eq!(take(&room).unwrap(), there, "it is there already");
        outside.write("tex/wood.png", "dark");
        assert_eq!(take(&room).unwrap(), home.join("room_2/room.gltf"), "the old one stays as it was");

        outside.write("chair.mtl", "newmtl a\nmap_Kd -s 1 1 1 seat.png\n");
        outside.write("seat.png", "seat");
        let chair = outside.write("chair.obj", "mtllib chair.mtl\nv 0 0 0\n");
        assert_eq!(take(&chair).unwrap(), home.join("chair/chair.obj"));
        assert!(home.join("chair/seat.png").is_file() && home.join("chair/chair.mtl").is_file());

        outside.write("old lamp.mtl", "newmtl a\nmap_Kd -s 1 1 1 green glass.png\n");
        outside.write("green glass.png", "glass");
        let lamp = outside.write("lamp.obj", "mtllib old lamp.mtl\nv 0 0 0\n");
        take(&lamp).unwrap();
        assert!(home.join("lamp/green glass.png").is_file() && home.join("lamp/old lamp.mtl").is_file());

        outside.write("dark sky.png", "sky");
        let dome = outside.write("dome.glb", &glb(r#"{"images":[{"uri":"dark%20sky.png"},{"bufferView":0}]}"#));
        assert_eq!(take(&dome).unwrap(), home.join("dome/dome.glb"));
        assert_eq!(std::fs::read_to_string(home.join("dome/dark sky.png")).unwrap(), "sky");

        let up = outside.write("deep/hall.gltf", r#"{"images":[{"uri":"../seat.png"}]}"#);
        assert!(take(&up).unwrap_err().contains("../seat.png"));
        let left: Vec<_> = std::fs::read_dir(&home).unwrap().map(|file| file.unwrap().file_name()).collect();
        assert_eq!(left.len(), 5, "{left:?}");
    }

    #[test]
    fn files_go_where_others_of_their_kind_are() {
        let project = Folder::new("home");
        let files: Vec<_> = ["art/a.png", "art/b.png", "models/room/room.gltf", "models/room/wood.png", "models/ball.glb"]
            .iter()
            .map(|name| project.0.join(name))
            .collect();
        assert_eq!(home(&project.0, &files, Category::Sprites), project.0.join("art"));
        assert_eq!(home(&project.0, &files, Category::Models), project.0.join("models"));
        assert_eq!(home(&project.0, &files, Category::Audio), project.0.join("sounds"));
        std::fs::create_dir_all(project.0.join("assets")).unwrap();
        assert_eq!(home(&project.0, &files, Category::Audio), project.0.join("assets/sounds"));
    }

    /// A picture dropped on a 2D scene is copied into the project and stands where it was let go.
    #[test]
    fn a_dropped_picture_is_in_the_scene() {
        let (outside, project) = (Folder::new("picture"), Folder::new("game"));
        project.write("project.hor", "project { name: \"Game\" }\n");
        project.write("scenes/Main.scene.hor", "scene 2d\n");
        let picture = outside.write("tree.png", "not looked at");
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(project.0.clone()), None);
        let bounds = Rect::new(0.0, 0.0, 1600.0, 900.0);
        let middle = view.layout(bounds).view.center();
        let wait = |view: &mut EngineWorkspaceView| {
            let started = std::time::Instant::now();
            while view.is_taking_files() {
                view.follow_incoming(bounds);
                assert!(started.elapsed().as_secs() < 20, "it never came");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        view.take_files(vec![picture.clone()], middle);
        wait(&mut view);
        assert!(project.0.join("sprites/tree.png").is_file());
        let source = |view: &EngineWorkspaceView| view.document.as_ref().unwrap().source.clone();
        let after = source(&view);
        assert!(after.contains("sprites/tree.png") && after.contains("Sprite2D"), "{after}");

        let other = outside.write("bush.png", "another");
        view.take_files(vec![picture, other, outside.write("chair.fbx", "")], middle);
        wait(&mut view);
        assert!(project.0.join("sprites/bush.png").is_file());
        assert_eq!(source(&view), after, "several are only in the project");
    }
}
