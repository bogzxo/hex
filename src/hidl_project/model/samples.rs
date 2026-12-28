//! Registry, discovery, and cloning helpers for Hex's three bundled Horizon + HIDL v1 sample
//! game projects under `samples/`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use include_dir::{Dir, include_dir};
use sha2::{Digest, Sha256};

/// They are part of the program, so that a Hex that lies alone in a folder has them too, and only those it was made with.
static SAMPLES: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/samples");
/// In a copy of a sample: what Hex has written there, a line with checksum and path for each file.
const WRITTEN: &str = ".hex/sample.txt";

/// Metadata for one bundled sample game project shipped with Hex.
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
}

/// The three canonical bundled sample games.
pub const BUNDLED_SAMPLES: [SampleProject; 3] = [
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
    },
];

/// Look up a bundled sample by folder slug.
#[must_use]
pub fn find_sample(slug: &str) -> Option<&'static SampleProject> {
    BUNDLED_SAMPLES.iter().find(|s| s.slug == slug)
}

/// Look up a bundled sample by command palette ID (`sample.open_*`).
#[must_use]
pub fn find_sample_by_command(command_id: &str) -> Option<&'static SampleProject> {
    BUNDLED_SAMPLES.iter().find(|s| s.command_id == command_id)
}

/// The files of a sample with their paths in it, separated by `/`.
#[must_use]
pub fn files_of(slug: &str) -> Vec<(String, &'static [u8])> {
    let mut files = Vec::new();
    let mut folders: Vec<_> = SAMPLES.get_dir(slug).into_iter().collect();
    while let Some(folder) = folders.pop() {
        folders.extend(folder.dirs());
        for file in folder.files() {
            let path = file.path().strip_prefix(slug).expect("a file of the sample");
            // What a build leaves in the folder is no part of it.
            if !path.iter().any(|part| [".hex", "bin", "obj", "target", "dist"].iter().any(|own| part == *own)) {
                files.push((path.to_string_lossy().replace('\\', "/"), file.contents()));
            }
        }
    }
    files.sort_unstable();
    files
}

/// The text of a file of a sample.
#[must_use]
pub fn text_of(slug: &str, path: &str) -> Option<&'static str> {
    SAMPLES.get_file(format!("{slug}/{path}"))?.contents_utf8()
}

fn write_files(files: &[(String, &[u8])], folder: &Path) -> io::Result<()> {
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
/// is renewed. If somebody has changed it, it moves out of the way first, and the answer is where it is then.
pub fn put_copy(slug: &str, folder: &Path) -> io::Result<Option<PathBuf>> {
    let files = files_of(slug);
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
    let sample = find_sample(slug).ok_or_else(|| format!("Unknown bundled sample '{slug}'."))?;
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err("Project name cannot be empty.".to_owned());
    }
    write_files(&files_of(slug), dest).map_err(|e| format!("Failed to write {}: {e}", dest.display()))?;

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

    #[test]
    fn registry_contains_all_three_bundled_samples() {
        assert_eq!(BUNDLED_SAMPLES.len(), 3);
        assert!(find_sample("super_solstice").is_some());
        assert!(find_sample("rad_horizon_racer").is_some());
        assert!(find_sample("solstice_dungeon").is_some());
        assert_eq!(
            find_sample_by_command("sample.open_solstice_dungeon").map(|s| s.slug),
            Some("solstice_dungeon")
        );
    }

    #[test]
    fn all_three_bundled_samples_are_in_the_program() {
        for sample in BUNDLED_SAMPLES {
            let files = files_of(sample.slug);
            for file in ["project.hor", sample.entry_scene] {
                assert!(files.iter().any(|(path, _)| path == file), "{}/{file} is missing", sample.slug);
            }
        }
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
