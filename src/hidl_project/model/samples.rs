//! The sample projects. The three games are a module of their own and lie beside the program when it is installed, because their
//! art isn't free to use for others, and everything in the program itself is. The forest is another module because of its size.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use horizon::desktop::PlatformPaths;
use sha2::{Digest, Sha256};

/// What playing, publishing or a build leaves in the folder of a game.
const LEFT: [&str; 5] = [".hex", "bin", "obj", "target", "dist"];
/// In a copy of a sample: what Hex has written there, a line with checksum and path for each file.
const WRITTEN: &str = ".hex/sample.txt";

/// What Hex knows about a sample game, also without the module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleProject {
    pub slug: &'static str,
    pub title: &'static str,
    pub short_title: &'static str,
    pub badge: &'static str,
    pub summary: &'static str,
    pub command_id: &'static str,
    pub default_name: &'static str,
    pub default_namespace: &'static str,
    pub entry_scene: &'static str,
    /// The name of the module it comes with.
    pub module: &'static str,
    /// What the list of the installer calls that module.
    pub module_id: &'static str,
    /// So large that Hex keeps no copy of its own. Opening it asks where the new project goes.
    pub is_large: bool,
    /// Its module may follow in a later list. Until then Hex doesn't mention it.
    pub comes_later: bool,
}

impl SampleProject {
    /// What somebody reads who opens it without its module.
    #[must_use]
    pub fn missing(&self) -> String {
        if self.is_large && !cfg!(windows) {
            return format!("{} is only available in Hex for Windows.", self.module);
        }
        format!("Module not installed: {}. Install it from Help > Modules and Updates.", self.module)
    }
}

/// The module with the three games.
const GAMES: &str = "Sample Games";
/// The module with the landscape. The packages for Linux and macOS don't have it.
const FOREST: &str = "Forest Sample";
/// The module with the street that breaks. It is for Windows only as well.
const BISTRO: &str = "Bistro Sample";

pub const SAMPLES: [SampleProject; 5] = [
    SampleProject {
        slug: "super_solstice",
        title: "Super Solstice (2D Side-Scroller)",
        short_title: "Super Solstice",
        badge: "Platformer",
        summary: "Run, jump on enemies, hit blocks\nfor coins and throw fireballs.",
        command_id: "sample.open_super_solstice",
        default_name: "super_solstice",
        default_namespace: "SuperSolstice",
        entry_scene: "scenes/Level1.scene.hor",
        module: GAMES,
        module_id: "samples",
        is_large: false,
        comes_later: false,
    },
    SampleProject {
        slug: "rad_horizon_racer",
        title: "Rad Horizon Racer (Retro Pseudo-3D)",
        short_title: "Rad Racer",
        badge: "Pseudo-3D",
        summary: "Race along the coast, over hills\nand past traffic, with turbo.",
        command_id: "sample.open_rad_horizon_racer",
        default_name: "rad_horizon_racer",
        default_namespace: "RadHorizonRacer",
        entry_scene: "scenes/CoastHighway.scene.hor",
        module: GAMES,
        module_id: "samples",
        is_large: false,
        comes_later: false,
    },
    SampleProject {
        slug: "solstice_dungeon",
        title: "Solstice Dungeon (Top-Down 2D)",
        short_title: "Dungeon",
        badge: "Action RPG",
        summary: "Dash combat, torches, and enemies\nthat find their way to you.",
        command_id: "sample.open_solstice_dungeon",
        default_name: "solstice_dungeon",
        default_namespace: "SolsticeDungeon",
        entry_scene: "scenes/Dungeon1.scene.hor",
        module: GAMES,
        module_id: "samples",
        is_large: false,
        comes_later: false,
    },
    SampleProject {
        slug: "forest",
        title: "Forest (Streamed 3D Landscape)",
        short_title: "Forest",
        badge: "Landscape",
        summary: "Walk through 14 km of hills, rivers\nand forest generated from a seed.",
        command_id: "sample.open_forest",
        default_name: "forest",
        default_namespace: "Forest",
        entry_scene: "scenes/Forest.scene.hor",
        module: FOREST,
        module_id: "forest",
        is_large: true,
        comes_later: false,
    },
    SampleProject {
        slug: "bistro",
        title: "Bistro (Breakable 3D Street)",
        short_title: "Bistro",
        badge: "Destruction",
        summary: "Paris street at night in heavy rain,\nwith windows, glass and furniture that break.",
        command_id: "sample.open_bistro",
        default_name: "bistro",
        default_namespace: "Bistro",
        entry_scene: "scenes/Bistro.scene.hor",
        module: BISTRO,
        module_id: "bistro",
        is_large: true,
        comes_later: true,
    },
];

/// Those that menus name: all but one that comes later and isn't installed.
pub fn listed() -> impl Iterator<Item = &'static SampleProject> {
    SAMPLES.iter().filter(|sample| !sample.comes_later || is_installed(sample.slug))
}

/// Look up a sample game by folder slug.
#[must_use]
pub fn find_sample(slug: &str) -> Option<&'static SampleProject> {
    SAMPLES.iter().find(|s| s.slug == slug)
}

/// Look up a sample game by command palette ID (`sample.open_*`).
#[must_use]
pub fn find_sample_by_command(command_id: &str) -> Option<&'static SampleProject> {
    SAMPLES.iter().find(|s| s.command_id == command_id)
}

/// Where the games are: `samples` beside the program, on macOS in `Contents/Resources`, unless `HEX_SAMPLES` names another folder.
#[must_use]
pub fn folder() -> PathBuf {
    std::env::var_os("HEX_SAMPLES").filter(|path| !path.is_empty()).map_or_else(beside, PathBuf::from)
}

fn beside() -> PathBuf {
    let source = source();
    let beside = PlatformPaths::program().ok().map(|program| program.join("samples"));
    beside.filter(|folder| source.is_none() || folder.is_dir()).or(source).unwrap_or_else(|| "samples".into())
}

/// Those in the source tree, for tests and for a Hex that somebody works on. A program that is built to be shipped doesn't know the path.
fn source() -> Option<PathBuf> {
    #[cfg(any(debug_assertions, test))]
    return Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("samples"));
    #[cfg(not(any(debug_assertions, test)))]
    return None;
}

/// Whether the module with this game is installed.
#[must_use]
pub fn is_installed(slug: &str) -> bool {
    is_in(&folder(), slug)
}

fn is_in(folder: &Path, slug: &str) -> bool {
    folder.join(slug).join("project.hor").is_file()
}

/// The files of a sample with their paths in it, separated by `/`. The error is [`SampleProject::missing`] if the module isn't there.
pub fn files_of(slug: &str) -> io::Result<Vec<(String, Vec<u8>)>> {
    files_in(&folder().join(slug), slug)
}

fn files_in(root: &Path, slug: &str) -> io::Result<Vec<(String, Vec<u8>)>> {
    let read = |path: String| fs::read(root.join(&path)).map(|bytes| (path, bytes));
    paths_in(root, slug)?.into_iter().map(read).collect()
}

/// The files of the sample at `root`, without what a run has left there.
fn paths_in(root: &Path, slug: &str) -> io::Result<Vec<String>> {
    if !root.join("project.hor").is_file() {
        let why = find_sample(slug).map_or_else(|| format!("Unknown sample '{slug}'."), SampleProject::missing);
        return Err(io::Error::new(io::ErrorKind::NotFound, why));
    }
    let (mut files, mut folders) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let (path, kind) = (entry.path(), entry.file_type()?);
            if LEFT.iter().any(|own| entry.file_name() == *own) {
                continue;
            }
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                files.push(path.strip_prefix(root).expect("a file of the sample").to_string_lossy().replace('\\', "/"));
            }
        }
    }
    files.sort_unstable();
    Ok(files)
}

/// The text of a file of a sample. Without the module there is none.
#[must_use]
pub fn text_of(slug: &str, path: &str) -> Option<String> {
    fs::read_to_string(folder().join(slug).join(path)).ok()
}

fn write_files(files: &[(String, Vec<u8>)], folder: &Path) -> io::Result<()> {
    for (path, bytes) in files {
        let path = folder.join(path);
        fs::create_dir_all(path.parent().expect("a folder"))?;
        fs::write(path, bytes)?;
    }
    Ok(())
}

fn line_of(path: &str, bytes: &[u8]) -> String {
    let sum = Sha256::digest(bytes);
    let sum: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{sum}  {path}\n")
}

/// Puts the sample into `folder`, a place where it can be changed. A copy from another Hex may not work with this one, so it
/// is renewed. If somebody has changed it, it moves out of the way first, and the answer is where it is then. Without the module
/// a copy that is there already stays as it is.
pub fn put_copy(slug: &str, folder: &Path) -> io::Result<Option<PathBuf>> {
    put_copy_from(files_of(slug), slug, folder)
}

fn put_copy_from(files: io::Result<Vec<(String, Vec<u8>)>>, slug: &str, folder: &Path) -> io::Result<Option<PathBuf>> {
    let files = match files {
        Err(error) if error.kind() == io::ErrorKind::NotFound && folder.join("project.hor").is_file() => return Ok(None),
        files => files?,
    };
    let new: String = files.iter().map(|(path, bytes)| line_of(path, bytes)).collect();
    let mut kept = None;
    if folder.join("project.hor").is_file() {
        let old = fs::read_to_string(folder.join(WRITTEN)).unwrap_or_default();
        if old == new {
            return Ok(None);
        }
        let paths: Vec<&str> = old.lines().filter_map(|line| Some(line.split_once("  ")?.1)).collect();
        let now = paths.iter().map(|path| Some(line_of(path, &fs::read(folder.join(path)).ok()?)));
        if !old.is_empty() && now.collect::<Option<String>>().as_ref() == Some(&old) {
            for path in paths.iter().filter(|path| !files.iter().any(|(new, _)| new == *path)) {
                fs::remove_file(folder.join(path))?;
            }
        } else {
            let own = |number: u32| folder.with_file_name(format!("{slug}_changed_{number}"));
            let free = (1..).map(own).find(|path| !path.exists()).expect("a free name");
            fs::rename(folder, &free)?;
            kept = Some(free);
        }
    }
    write_files(&files, folder)?;
    fs::create_dir_all(folder.join(".hex"))?;
    fs::write(folder.join(WRITTEN), new)?;
    Ok(kept)
}

/// Writes a sample game into the folder `dest` under a name of its own. Gives the folder and the scene to begin with.
pub fn clone_sample(
    slug: &str,
    dest: &Path,
    name: &str,
    namespace: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let sample = find_sample(slug).ok_or_else(|| format!("Unknown sample game '{slug}'."))?;
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err("The project name can't be empty.".to_owned());
    }
    let from = folder().join(slug);
    let copy = |path: String| {
        let to = dest.join(&path);
        fs::create_dir_all(to.parent().expect("a folder"))?;
        // A copy of a file keeps that it can't be written to, and somebody may have installed the module that way.
        fs::write(to, fs::read(from.join(path))?)
    };
    let paths = paths_in(&from, slug).map_err(|e| e.to_string())?;
    paths.into_iter().try_for_each(copy).map_err(|e| format!("Failed to write {}: {e}", dest.display()))?;

    // Rewrite manifest package name/namespace only when the user customized them.
    let manifest_path = dest.join("project.hor");
    if let Ok(mut text) = fs::read_to_string(&manifest_path) {
        let mut changed = false;
        let clean_ns = namespace.trim();
        if let Some(updated) = replace_manifest_field(&text, "name", &format!("\"{clean_name}\"")) {
            text = updated;
            changed = true;
        }
        if !clean_ns.is_empty()
            && clean_ns.split('.').all(|seg| {
                !seg.is_empty() && seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
            && let Some(old) = manifest_field(&text, "namespace")
            && old != clean_ns
            && let Some(updated) = replace_manifest_field(&text, "namespace", clean_ns)
        {
            // The scripts say where they belong as well, and so does the entry.
            rename_namespace(dest, &old, clean_ns)?;
            text = updated;
            if let Some(entry) = manifest_field(&text, "entry")
                && let Some(rest) = entry
                    .strip_prefix(&old)
                    .filter(|rest| rest.starts_with('.'))
            {
                let entry = format!("{clean_ns}{rest}");
                text = replace_manifest_field(&text, "entry", &entry).unwrap_or(text);
            }
            changed = true;
        }
        if changed {
            let _ = fs::write(&manifest_path, text);
        }
    }

    let entry = dest.join(sample.entry_scene);
    let entry = if entry.is_file() {
        entry
    } else {
        manifest_path
    };
    Ok((dest.to_path_buf(), entry))
}

/// What `key: value,` says in a line of a manifest.
fn manifest_field(source: &str, key: &str) -> Option<String> {
    source.lines().find_map(|line| {
        let value = line.trim_start().strip_prefix(key)?.trim_start();
        let value = value.strip_prefix(':')?.trim().trim_end_matches(',');
        Some(value.trim_end().to_owned())
    })
}

/// Writes the namespace `new` where the scripts below `folder` say `old`, in their own header and
/// in what they are `using`.
fn rename_namespace(folder: &Path, old: &str, new: &str) -> Result<(), String> {
    let failed =
        |path: &Path, e: std::io::Error| format!("Failed to change {}: {e}", path.display());
    for entry in fs::read_dir(folder).map_err(|e| failed(folder, e))? {
        let path = entry.map_err(|e| failed(folder, e))?.path();
        if path.is_dir() {
            rename_namespace(&path, old, new)?;
        } else if path.extension().is_some_and(|end| end == "hor") {
            let text = fs::read_to_string(&path).map_err(|e| failed(&path, e))?;
            let line = |line: &str| {
                let header = ["namespace ", "using "]
                    .iter()
                    .find(|word| line.starts_with(**word))?;
                let rest = line[header.len()..].strip_prefix(old)?;
                rest.starts_with(['.', ';'])
                    .then(|| format!("{header}{new}{rest}"))
            };
            let lines = text
                .split_inclusive('\n')
                .map(|l| line(l).unwrap_or_else(|| l.to_owned()));
            let renamed: String = lines.collect();
            if renamed != text {
                fs::write(&path, renamed).map_err(|e| failed(&path, e))?;
            }
        }
    }
    Ok(())
}

fn replace_manifest_field(source: &str, key: &str, value: &str) -> Option<String> {
    let mut found = false;
    let mut lines = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix(key)
            && rest.trim_start().starts_with(':')
        {
            let indent_len = line.len() - trimmed.len();
            let indent = &line[..indent_len];
            let trailing = if line.trim_end().ends_with(',') {
                ","
            } else {
                ""
            };
            lines.push(format!("{indent}{key}: {value}{trailing}"));
            found = true;
        } else {
            lines.push(line.to_owned());
        }
    }
    found.then(|| {
        let mut out = lines.join("\n");
        if source.ends_with('\n') {
            out.push('\n');
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Those that lie in the source tree.
    fn games() -> impl Iterator<Item = &'static SampleProject> {
        SAMPLES.iter().filter(|sample| sample.module == GAMES)
    }

    #[test]
    fn a_game_is_only_there_with_its_module() {
        assert!(games().all(|sample| is_installed(sample.slug)));
        let empty = tempfile::tempdir().expect("a folder");
        assert!(SAMPLES.iter().all(|sample| !is_in(empty.path(), sample.slug)));
    }

    #[test]
    fn a_sample_that_comes_later_is_listed_only_if_it_is_installed() {
        let later: Vec<_> = SAMPLES.iter().filter(|sample| sample.comes_later).map(|sample| sample.slug).collect();
        assert_eq!(later, ["bistro"]);
        assert_eq!(listed().any(|sample| sample.slug == "bistro"), is_installed("bistro"));
        assert!(listed().any(|sample| sample.slug == "forest"), "its module is in the list of this version");
    }

    #[test]
    fn registry_contains_all_samples() {
        assert_eq!((SAMPLES.len(), games().count()), (5, 3));
        assert!(find_sample("forest").is_some_and(|forest| forest.is_large && forest.missing().contains("Forest Sample")));
        assert!(find_sample("super_solstice").is_some());
        assert!(find_sample("rad_horizon_racer").is_some());
        assert!(find_sample("solstice_dungeon").is_some());
        assert_eq!(
            find_sample_by_command("sample.open_solstice_dungeon").map(|s| s.slug),
            Some("solstice_dungeon")
        );
    }

    #[test]
    fn the_module_has_all_three_games_and_nothing_a_run_has_left() {
        for sample in games() {
            let files = files_of(sample.slug).unwrap();
            for file in ["project.hor", sample.entry_scene] {
                assert!(files.iter().any(|(path, _)| path == file), "{}/{file} is missing", sample.slug);
            }
            assert!(!files.iter().any(|(path, _)| path.split('/').any(|part| LEFT.contains(&part))), "{}", sample.slug);
        }
    }

    #[test]
    fn what_a_run_leaves_in_a_game_is_no_part_of_it() {
        let game = tempfile::tempdir().unwrap();
        for file in ["project.hor", "scripts/Game.hor", ".hex/settings.hor", "dist/game.hpak", "scripts/bin/old.dll"] {
            let path = game.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        let names: Vec<_> = files_in(game.path(), "super_solstice").unwrap().into_iter().map(|(name, bytes)| (name.as_bytes() == bytes, name)).collect();
        assert_eq!(names, [(true, "project.hor".to_owned()), (true, "scripts/Game.hor".to_owned())]);
    }

    #[test]
    fn without_the_module_a_game_says_so_and_a_copy_from_before_still_opens() {
        let place = tempfile::tempdir().unwrap();
        let copy = place.path().join("super_solstice");
        let gone = || files_in(&place.path().join("nowhere"), "super_solstice");
        let error = put_copy_from(gone(), "super_solstice", &copy).unwrap_err();
        assert_eq!((error.kind(), error.to_string().as_str()), (io::ErrorKind::NotFound, &*SAMPLES[0].missing()));
        assert!(!copy.exists(), "nothing is left behind");
        fs::create_dir(&copy).unwrap();
        fs::write(copy.join("project.hor"), "mine").unwrap();
        assert_eq!(put_copy_from(gone(), "super_solstice", &copy).unwrap(), None);
        assert_eq!(fs::read_to_string(copy.join("project.hor")).unwrap(), "mine");
    }

    /// The copy in the profile is renewed when Hex is, and nobody loses what they have built in it.
    #[test]
    fn a_copy_of_a_sample_is_renewed_and_changes_are_kept() {
        let parent = std::env::temp_dir().join(format!("hex-sample-copy-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&parent);
        let folder = parent.join("super_solstice");
        let put = || put_copy("super_solstice", &folder).unwrap();
        let (manifest, more) = (folder.join("project.hor"), folder.join("scripts/Old.hor"));
        assert_eq!(put(), None);
        let right = fs::read_to_string(&manifest).unwrap();

        // One of an older Hex, with a file that is no part of it any more.
        fs::write(&manifest, "old").unwrap();
        fs::write(&more, "older").unwrap();
        let older = line_of("project.hor", b"old") + &line_of("scripts/Old.hor", b"older");
        fs::write(folder.join(WRITTEN), &older).unwrap();
        assert_eq!(put(), None);
        assert_eq!((fs::read_to_string(&manifest).unwrap(), more.exists()), (right.clone(), false));

        // Changes in one of this Hex stay where they are.
        fs::write(&manifest, "mine").unwrap();
        assert_eq!(put(), None);
        assert_eq!(fs::read_to_string(&manifest).unwrap(), "mine");
        // And those in an older one are beside the new one.
        fs::write(folder.join(WRITTEN), older).unwrap();
        let kept = put().expect("a place");
        assert_eq!(fs::read_to_string(kept.join("project.hor")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(&manifest).unwrap(), right);
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn solstice_dungeon_can_be_cloned() {
        let parent =
            std::env::temp_dir().join(format!("hex-sample-clone-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&parent);
        fs::create_dir_all(&parent).unwrap();
        let (dest, entry) =
            clone_sample("solstice_dungeon", &parent.join("MyDungeon"), "MyDungeon", "MyDungeon").unwrap();
        assert!(dest.join("project.hor").is_file());
        assert!(entry.is_file());
        let manifest = fs::read_to_string(dest.join("project.hor")).unwrap();
        assert!(manifest.contains("name: \"MyDungeon\","));
        assert!(manifest.contains("namespace: MyDungeon,"));
        let _ = fs::remove_dir_all(&parent);
    }
}
