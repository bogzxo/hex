//! Files that come from outside the project, let go over the Engine workspace. They are copied into the folder where
//! others of their kind are, beside the window, and whatever a model needs comes along with it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::Vec2;
use horizon_core::Rect;
use horizon_input::Modifiers;

use super::EngineWorkspaceView;
use super::assets_dock::Category;

/// Formats of 3D programs that Hex can't read.
const FOREIGN: [&str; 9] = ["fbx", "blend", "dae", "3ds", "max", "stl", "ply", "usd", "usdz"];

/// What was let go together, and where.
pub(super) struct Incoming {
    results: Receiver<Result<PathBuf, String>>,
    /// Only one alone goes into the scene, several would all stand in the same place.
    place: Option<Vec2>,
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
    kind_of(file).is_some() || FOREIGN.contains(&&*ending(file)) || matches!(&*ending(file), "bin" | "mtl")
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
const TOP: u64 = 1 << 16;

/// What stands behind `mtllib` in the first `most` bytes of an `.obj`.
fn libraries(model: &Path, most: u64) -> Vec<String> {
    let Ok(file) = std::fs::File::open(model) else { return vec![] };
    let mut file = BufReader::new(file.take(most));
    let (mut line, mut found) = (Vec::new(), Vec::new());
    while file.read_until(b'\n', &mut line).is_ok_and(|count| count > 0) {
        if let Some(rest) = line.trim_ascii_start().strip_prefix(b"mtllib")
            && rest.first().is_some_and(u8::is_ascii_whitespace)
        {
            found.push(String::from_utf8_lossy(rest).trim().replace('\\', "/"));
        }
        line.clear();
    }
    found
}

/// The files that a model names, by their paths from its folder. A `.glb` has everything in itself. Of an `.obj` only
/// the first `most` bytes are looked at.
pub(super) fn named_by(model: &Path, most: u64) -> Vec<String> {
    let folder = model.parent().unwrap_or(Path::new(""));
    let is_there = |name: &String| folder.join(name).is_file();
    match &*ending(model) {
        "gltf" => {
            let text = std::fs::read(model).unwrap_or_default();
            let Ok(document) = serde_json::from_slice::<serde_json::Value>(&text) else { return vec![] };
            let lists = ["buffers", "images"].into_iter().filter_map(|list| document[list].as_array());
            let addresses = lists.flatten().filter_map(|item| item["uri"].as_str());
            addresses.filter(|address| !address.starts_with("data:")).map(plain).collect()
        }
        "obj" => {
            let mut named = Vec::new();
            for line in libraries(model, most) {
                // One line can name several libraries, but most programs also write a name with spaces as it is.
                let libraries: Vec<String> = if is_there(&line) {
                    vec![line]
                } else {
                    line.split_whitespace().map(str::to_owned).filter(is_there).collect()
                };
                for library in libraries {
                    let text = std::fs::read(folder.join(&library)).unwrap_or_default();
                    for line in String::from_utf8_lossy(&text).lines() {
                        let Some((word, rest)) = line.trim().split_once(char::is_whitespace) else { continue };
                        let is_map = word.starts_with("map_") || matches!(word, "bump" | "disp" | "norm");
                        if !is_map || rest.len() > 1024 {
                            continue;
                        }
                        // Options stand before the name and there can be spaces in it, so nothing says where it
                        // begins. Every end of the line that is a file counts.
                        let words: Vec<&str> = rest.split_whitespace().collect();
                        let ends = (0..words.len()).map(|from| words[from..].join(" ").replace('\\', "/"));
                        named.extend(ends.filter(is_there));
                    }
                    named.push(library);
                }
            }
            named
        }
        _ => vec![],
    }
}

/// The files a model comes with, those that are there. An error if they can't keep their place beside it.
fn companions(model: &Path) -> Result<BTreeSet<String>, String> {
    let folder = model.parent().unwrap_or(Path::new(""));
    let named: BTreeSet<String> = named_by(model, TOP).into_iter().filter(|name| folder.join(name).is_file()).collect();
    let inside = |name: &&String| Path::new(name).components().all(|part| matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir));
    match named.iter().find(|name| !inside(name)) {
        Some(name) => Err(format!(
            "{} needs {name}, which is not in its folder. Save it as one .glb file and drop that",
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
fn alike(a: &Path, b: &Path) -> bool {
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
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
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
fn take_in(home: &Path, file: &Path) -> Result<PathBuf, String> {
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
                return Ok(to);
            }
            continue;
        }
        // The model itself comes last, so that nobody reads it without the others.
        let mut all = beside.iter().map(|name| (from.join(name), folder.join(name)));
        let copied = all.try_for_each(|(from, to)| copy(&from, &to)).and_then(|()| copy(file, &to));
        return copied.map(|()| to).map_err(|error| format!("{name} could not be copied into the project: {error}"));
    }
    unreachable!("there is always another number")
}

impl EngineWorkspaceView {
    /// Takes files that were let go at `at` into the project. One alone is also put into the scene there, if the scene
    /// shows such things.
    pub(crate) fn take_files(&mut self, mut files: Vec<PathBuf>, at: Vec2) {
        let Some(root) = self.root.clone() else {
            return self.push_console("Open a project first, then files can be dropped into it".into(), true);
        };
        // What a model brings along itself, when the whole folder was dropped.
        let brought: BTreeSet<PathBuf> = files
            .iter()
            .flat_map(|file| named_by(file, TOP).into_iter().map(|name| file.parent().unwrap_or(Path::new("")).join(name)))
            .collect();
        files.retain(|file| !brought.contains(file));
        let mut jobs = Vec::new();
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match kind_of(&file) {
                Some(kind) => jobs.push((home(&root, &self.dock.files, kind), file)),
                None if FOREIGN.contains(&&*ending(&file)) => self.push_console(
                    format!("{name} can't be read. Models are .glb, .gltf or .obj, and Blender for example saves .glb"),
                    true,
                ),
                None => self.push_console(format!("{name} belongs to a model. Drop the .gltf or .obj file itself"), true),
            }
        }
        if jobs.is_empty() {
            return;
        }
        let place = (jobs.len() == 1).then_some(at);
        let (send, results) = channel();
        let work = move || {
            for (home, file) in jobs {
                let result = if file.starts_with(&root) { Ok(file) } else { take_in(&home, &file) };
                if send.send(result).is_err() {
                    return;
                }
            }
        };
        match std::thread::Builder::new().name("files into the project".into()).spawn(work) {
            Ok(_) => self.incoming.push(Incoming { results, place }),
            Err(error) => self.push_console(format!("The files could not be copied: {error}"), true),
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
                Ok(file) => {
                    self.push_console(format!("{} is in the project", self.reference(&file)), false);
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
                Err(error) => self.push_console(error, true),
            }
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
        let there = take_in(&home, &room).unwrap();
        assert_eq!(there, home.join("room/room.gltf"));
        assert_eq!(std::fs::read_to_string(home.join("room/my room.bin")).unwrap(), "12345");
        assert!(home.join("room/tex/wood.png").is_file());
        assert_eq!(take_in(&home, &room).unwrap(), there, "it is there already");
        outside.write("tex/wood.png", "dark");
        assert_eq!(take_in(&home, &room).unwrap(), home.join("room_2/room.gltf"), "the old one stays as it was");

        outside.write("chair.mtl", "newmtl a\nmap_Kd -s 1 1 1 seat.png\n");
        outside.write("seat.png", "seat");
        let chair = outside.write("chair.obj", "mtllib chair.mtl\nv 0 0 0\n");
        assert_eq!(take_in(&home, &chair).unwrap(), home.join("chair/chair.obj"));
        assert!(home.join("chair/seat.png").is_file() && home.join("chair/chair.mtl").is_file());

        outside.write("old lamp.mtl", "newmtl a\nmap_Kd -s 1 1 1 green glass.png\n");
        outside.write("green glass.png", "glass");
        let lamp = outside.write("lamp.obj", "mtllib old lamp.mtl\nv 0 0 0\n");
        take_in(&home, &lamp).unwrap();
        assert!(home.join("lamp/green glass.png").is_file() && home.join("lamp/old lamp.mtl").is_file());

        let up = outside.write("deep/hall.gltf", r#"{"images":[{"uri":"../seat.png"}]}"#);
        assert!(take_in(&home, &up).unwrap_err().contains("../seat.png"));
        let left: Vec<_> = std::fs::read_dir(&home).unwrap().map(|file| file.unwrap().file_name()).collect();
        assert_eq!(left.len(), 4, "{left:?}");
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
