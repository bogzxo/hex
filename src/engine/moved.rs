//! A file of the project that gets another name or another folder is still found. What names it, in a scene, a prefab, a
//! script or `project.hor`, gets its new name. It doesn't matter which program moved it, because a file that is moved keeps
//! the time it was written and its length.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use horizon::terrain::tile_of_name;

use super::assets_dock::{AssetsDock, Category};
use super::listing::Stamp;

/// Folders in folders that are looked into, as the dock does.
const DEEPEST: usize = 24;

/// A file with the path it had and the one it has.
pub(crate) type Moved = (PathBuf, PathBuf);

/// Which of the files that are `gone` are among those that `came`. One that could be several isn't guessed.
pub(super) fn moved(mut gone: Vec<(&Path, &Stamp)>, came: &[(&Path, &Stamp)]) -> Vec<Moved> {
    gone.sort();
    // Who has the same name in the end is it rather than another file of the same length from the same second.
    let likeness = |old: &Path, new: &Path| {
        let same = old.components().rev().zip(new.components().rev()).take_while(|(old, new)| old == new).count();
        (same, old.parent() == new.parent())
    };
    let mut free: Vec<&(&Path, &Stamp)> = came.iter().collect();
    let mut found = Vec::new();
    for (old, stamp) in gone.into_iter().filter(|(_, stamp)| stamp.0.is_some()) {
        let is_it = |new: &Path, other: &Stamp| other == stamp && Category::path(new) == Category::path(old);
        let mut like: Vec<_> = (free.iter().enumerate())
            .filter(|(_, (new, other))| is_it(new, other))
            .map(|(at, (new, _))| (likeness(old, new), at))
            .collect();
        like.sort_by_key(|(likeness, _)| Reverse(*likeness));
        match like[..] {
            [(best, _), (next, _), ..] if best == next => {}
            [(_, at), ..] => found.push((old.to_owned(), free.swap_remove(at).0.to_owned())),
            [] => {}
        }
    }
    found
}

/// The files that were moved with `from`, which is a folder now called `to`, or the file itself.
pub(crate) fn along(from: &Path, to: &Path) -> Vec<Moved> {
    if !to.is_dir() {
        return vec![(from.to_owned(), to.to_owned())];
    }
    // Also those that the dock doesn't show, as the heights of a terrain and a LUT.
    fn below(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && depth < DEEPEST => below(&entry.path(), depth + 1, found),
                Ok(kind) if kind.is_file() => found.push(entry.path()),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    below(to, 0, &mut found);
    found.sort();
    found.into_iter().filter_map(|new| Some((from.join(new.strip_prefix(to).ok()?), new))).collect()
}

/// What stands in a text for a file, and what has to stand there now.
pub(crate) struct Names {
    /// `assets/crate.glb`, in quotes.
    paths: HashMap<String, String>,
    /// `prefabs.crate` and `scenes.cave`, without any.
    dotted: HashMap<String, String>,
}

/// A place in a line, and what belongs there.
type Edit = (Range<usize>, String);

fn inside(root: &Path, path: &Path) -> Option<String> {
    Some(path.strip_prefix(root).ok()?.to_str()?.replace('\\', "/"))
}

/// How a scene or prefab is called without quotes, if it can be.
fn dotted(path: &str) -> Option<String> {
    let name = path.strip_suffix(".prefab.hor").or_else(|| path.strip_suffix(".scene.hor"))?;
    let is_word = |part: &str| part.chars().all(is_word) && part.starts_with(|first: char| !first.is_ascii_digit());
    name.split('/').all(is_word).then(|| name.replace('/', "."))
}

/// Whether a name without a dot stands for a scene or prefab between these parts of its line, as in `entity A: Crate {` and
/// `change_scene(Cave)`. A name that is declared there or has a value of its own doesn't.
fn names_a_file(before: &str, behind: &str) -> bool {
    before.trim_end().ends_with([':', '(', ',', '=', '[']) && !behind.trim_start().starts_with(':')
}

fn is_word(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '_'
}

/// The folders of terrains that all of their files among `paths` have left for the same other one. A scene names the folder.
fn terrains(paths: &HashMap<String, String>) -> HashMap<String, String> {
    let mut folders: HashMap<&str, Option<&str>> = HashMap::new();
    for (old, new) in paths {
        let (Some((old, tile)), Some((new, name))) = (old.rsplit_once('/'), new.rsplit_once('/')) else { continue };
        if old != new && tile == name && tile_of_name(tile).is_some() {
            folders.entry(old).and_modify(|to| *to = to.filter(|to| *to == new)).or_insert(Some(new));
        }
    }
    folders.into_iter().filter_map(|(old, new)| Some((old.to_owned(), new?.to_owned()))).collect()
}

fn has_tiles(folder: &Path) -> bool {
    let mut files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    files.any(|file| file.file_name().to_str().and_then(tile_of_name).is_some())
}

impl Names {
    /// Without any when the files aren't in the game at `root`, or when it is none.
    pub fn new(root: &Path, moved: &[Moved]) -> Option<Self> {
        if !root.join("project.hor").is_file() {
            return None;
        }
        let mut paths: HashMap<_, _> = moved.iter().filter_map(|(old, new)| inside(root, old).zip(inside(root, new))).collect();
        let terrains = terrains(&paths);
        // One that still has a part of its files goes on under its name.
        paths.extend(terrains.into_iter().filter(|(old, _)| !has_tiles(&root.join(old))));
        let dotted = paths.iter().filter_map(|(old, new)| dotted(old).zip(dotted(new))).collect();
        (!paths.is_empty()).then_some(Self { paths, dotted })
    }

    /// The first of them, for what is said about it, and how many there are.
    pub fn said(&self) -> String {
        let (old, new) = self.paths.iter().min().expect("there is one");
        match self.paths.len() {
            1 => format!("{old} renamed to {new}"),
            count => format!("{old} renamed to {new}, {} more files moved", count - 1),
        }
    }

    /// The new place of the file at `path`.
    pub(super) fn of(&self, root: &Path, path: &Path) -> Option<PathBuf> {
        Some(root.join(self.paths.get(&inside(root, path)?)?))
    }

    pub(super) fn paths(&self) -> impl Iterator<Item = (&str, &str)> {
        self.paths.iter().map(|(old, new)| (&**old, &**new))
    }

    /// What is different in one line, from its beginning to its end.
    pub fn edits(&self, line: &str) -> Vec<Edit> {
        let mut edits = Vec::new();
        let mut at = 0;
        while let Some(first) = line[at..].chars().next() {
            let rest = &line[at..];
            if first == '"' {
                let mut escaped = false;
                let end = rest[1..].find(|letter| {
                    let ends = letter == '"' && !escaped;
                    escaped = letter == '\\' && !escaped;
                    ends
                });
                let text = &rest[1..end.map_or(rest.len(), |end| end + 1)];
                // A part of a model stands behind its file.
                let file = if self.paths.contains_key(text) { text } else { text.split('#').next().unwrap_or(text) };
                if let Some(new) = self.paths.get(file) {
                    edits.push((at + 1..at + 1 + file.len(), new.clone()));
                }
                at += (text.len() + 2).min(rest.len());
            } else if is_word(first) {
                let name = &rest[..rest.find(|letter| !is_word(letter) && letter != '.').unwrap_or(rest.len())];
                // The longest that is one, because its values and functions stand behind it.
                let ends = name.match_indices('.').map(|(end, _)| end).chain([name.len()]);
                let known = ends.filter_map(|end| Some((end, self.dotted.get(&name[..end])?)));
                // A file beside project.hor has a name without a dot, which an entity or a type may have as well.
                let known = known.filter(|(end, _)| name[..*end].contains('.') || names_a_file(&line[..at], &rest[name.len()..])).last();
                if let Some((end, new)) = known {
                    edits.push((at..at + end, new.clone()));
                }
                at += name.len();
            } else {
                at += first.len_utf8();
            }
        }
        edits
    }

    /// The whole text with the new names, and how many there are. `None` when there are none.
    pub fn apply(&self, text: &str) -> Option<(String, usize)> {
        let (mut new, mut count) = (String::with_capacity(text.len()), 0);
        for line in text.split_inclusive('\n') {
            let mut from = 0;
            for (place, name) in self.edits(line) {
                new += &line[from..place.start];
                new += &name;
                from = place.end;
                count += 1;
            }
            new += &line[from..];
        }
        (count > 0).then_some((new, count))
    }

    /// Writes the new names into the files of the project, without those that `has` says somebody else takes care of.
    /// Gives each file that had one, and what went wrong with it.
    pub fn write(&self, root: &Path, has: impl Fn(&Path) -> bool) -> Vec<(PathBuf, Result<(), String>)> {
        let scan = AssetsDock::scan(root);
        let unread: Vec<_> = scan.failures().map(|(path, why)| (path.to_path_buf(), Err(why))).collect();
        let files = scan.files.into_iter().map(|(path, _)| path).chain([root.join("project.hor")]);
        let texts = files.filter(|path| path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("hor")) && !has(path));
        let named = texts.filter_map(|path| {
            let (text, _) = self.apply(&std::fs::read_to_string(&path).ok()?)?;
            // Who reads it meanwhile sees the old one whole.
            let written = crate::editor::write_note(&path, text.as_bytes()).map_err(std::io::Error::from);
            Some((path, written.map_err(|error| error.to_string())))
        });
        named.chain(unread).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;

    #[test]
    fn a_moved_file_is_known_again_and_nothing_is_guessed() {
        let at = |second: u64| (Some(SystemTime::UNIX_EPOCH + Duration::from_secs(second)), 5);
        let (one, two, none) = (at(1), at(2), (None, 5));
        let moved = |gone: &[(&str, Stamp)], came: &[(&str, Stamp)]| {
            let paths = |list: &'_ [(&str, Stamp)]| list.iter().map(|(path, stamp)| (PathBuf::from(path), *stamp)).collect::<Vec<_>>();
            let (gone, came) = (paths(gone), paths(came));
            let came: Vec<_> = came.iter().map(|(path, stamp)| (&**path, stamp)).collect();
            let found = super::moved(gone.iter().map(|(path, stamp)| (&**path, stamp)).collect(), &came);
            found.into_iter().map(|(old, new)| format!("{} {}", old.display(), new.display())).collect::<Vec<_>>()
        };
        assert_eq!(moved(&[("a.png", one)], &[("b.png", one), ("c.png", two)]), ["a.png b.png"]);
        // Another kind, another time and no time at all are other files.
        assert!(moved(&[("a.png", one)], &[("a.ogg", one), ("b.png", two)]).is_empty());
        assert!(moved(&[("a.png", none)], &[("b.png", none)]).is_empty());
        // A whole folder out of one archive has one time.
        let (gone, came) = ([("old/a.png", one), ("old/b.png", one)], [("new/a.png", one), ("new/b.png", one)]);
        assert_eq!(moved(&gone, &came), ["old/a.png new/a.png", "old/b.png new/b.png"].map(|pair| pair.replace('/', "/")));
        assert!(moved(&[("a.png", one)], &[("x/b.png", one), ("x/c.png", one)]).is_empty());
    }

    /// A scene names the folder of a terrain and none of its files.
    #[test]
    fn a_terrain_that_moves_is_named_by_its_folder() {
        let paths = |pairs: &[(&str, &str)]| pairs.iter().map(|(old, new)| (old.to_string(), new.to_string())).collect::<HashMap<_, _>>();
        let found = |pairs: &[(&str, &str)]| {
            let mut found: Vec<_> = terrains(&paths(pairs)).into_iter().collect();
            found.sort();
            found
        };
        let isle = ("terrain/Main_Isle".to_owned(), "terrain/Isle".to_owned());
        let whole = [("terrain/Main_Isle/0_0.exr", "terrain/Isle/0_0.exr"), ("terrain/Main_Isle/-1_0.exr", "terrain/Isle/-1_0.exr")];
        assert_eq!(found(&whole), [isle]);
        assert!(found(&[whole[0], ("terrain/Main_Isle/-1_0.exr", "terrain/Other/-1_0.exr")]).is_empty(), "it went two ways");
        assert!(found(&[("terrain/Main_Isle/0_0.exr", "terrain/Main_Isle/0_1.exr"), ("paint/a.png", "ink/a.png")]).is_empty());

        let root = std::env::temp_dir().join(format!("hex-moved-terrain-{}", std::process::id()));
        std::fs::create_dir_all(root.join("terrain/Isle")).unwrap();
        std::fs::write(root.join("project.hor"), "").unwrap();
        std::fs::write(root.join("terrain/Isle/0_0.exr"), "").unwrap();
        let names = Names::new(&root, &along(&root.join("terrain/Main_Isle"), &root.join("terrain/Isle"))).unwrap();
        let (text, count) = names.apply("Terrain3D ground { heights: \"terrain/Main_Isle\" }").unwrap();
        assert_eq!((&*text, count), ("Terrain3D ground { heights: \"terrain/Isle\" }", 1));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_text_gets_the_new_names_and_nothing_else() {
        let names = |pairs: &[(&str, &str)]| {
            let paths: HashMap<_, _> = pairs.iter().map(|(old, new)| (old.to_string(), new.to_string())).collect();
            let dotted = paths.iter().filter_map(|(old, new)| dotted(old).zip(dotted(new))).collect();
            Names { paths, dotted }
        };
        let names = names(&[
            ("assets/crate.glb", "assets/yard/box.glb"),
            ("prefabs/crate.prefab.hor", "prefabs/yard/box.prefab.hor"),
            ("scenes/cave.scene.hor", "scenes/hall.scene.hor"),
            ("Country.scene.hor", "Land.scene.hor"),
        ]);
        let new = |text: &str| names.apply(text);
        let text = "entity A: prefabs.crate {\n    Model3D model { mesh: \"assets/crate.glb#Lid (2)\" },\n}\n";
        let want = "entity A: prefabs.yard.box {\n    Model3D model { mesh: \"assets/yard/box.glb#Lid (2)\" },\n}\n";
        assert_eq!(new(text), Some((want.to_owned(), 2)));
        assert_eq!(new("change_scene(scenes.cave, fade: 0s);").unwrap().0, "change_scene(scenes.hall, fade: 0s);");
        assert_eq!(new("change_scene(Country, fade: 0s);").unwrap().0, "change_scene(Land, fade: 0s);");
        assert_eq!(new("entity Country: Country {").unwrap().0, "entity Country: Land {");
        assert_eq!(new("let x = prefabs.crate.spawn();").unwrap().0, "let x = prefabs.yard.box.spawn();");
        assert_eq!(new("entry_scene: \"scenes/cave.scene.hor\",\r\n").unwrap().0, "entry_scene: \"scenes/hall.scene.hor\",\r\n");
        for other in [
            "prefabs.crate2, my.prefabs.crate, prefabs.cratered",
            "\"see assets/crate.glb\", \"assets/crate.glb.bak\", assets/crate.glb",
            "\"a \\\" assets/crate.glb\"",
            "\"open",
            "entity Country {",
            "entity Country: prefabs.land {",
            "paint(red, Country: 2);",
            "",
        ] {
            assert_eq!(new(other), None, "{other}");
        }
    }
}
