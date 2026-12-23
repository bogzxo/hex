//! Registry, discovery, and cloning helpers for Hex's three bundled Horizon + HIDL v1 sample
//! game projects under `samples/`.

use std::fs;
use std::path::{Path, PathBuf};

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
        summary: "Coyote-time jumping, enemy stomps,\n? coin blocks & fireballs.",
        command_id: "sample.open_super_solstice",
        default_name: "super_solstice",
        default_namespace: "SuperSolstice",
        entry_scene: "scenes/World1_1.scene.hor",
    },
    SampleProject {
        slug: "rad_horizon_racer",
        title: "Rad Horizon Racer (Retro Pseudo-3D)",
        short_title: "Rad Racer",
        badge: "Pseudo-3D",
        summary: "OutRun-style perspective road,\nhills, palms, traffic & turbo.",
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
        summary: "Dash combat, torch lighting &\noff-thread thread func A* AI.",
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

/// Candidate locations searched for `<samples>/<slug>`.
#[must_use]
pub fn sample_search_candidates(slug: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        out.push(dir.join("samples").join(slug));
        if let Some(p1) = dir.parent() {
            out.push(p1.join("samples").join(slug));
            out.push(p1.join("hex").join("samples").join(slug));
            if let Some(p2) = p1.parent() {
                out.push(p2.join("samples").join(slug));
                out.push(p2.join("hex").join("samples").join(slug));
                if let Some(p3) = p2.parent() {
                    out.push(p3.join("samples").join(slug));
                    out.push(p3.join("hex").join("samples").join(slug));
                }
            }
        }
    }
    out.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("samples")
            .join(slug),
    );
    if let Ok(cwd) = std::env::current_dir() {
        out.push(cwd.join("samples").join(slug));
        out.push(cwd.join("hex").join("samples").join(slug));
    }
    out.push(Path::new(r"D:\Dev\rust\hex\samples").join(slug));
    out
}

/// Locate a bundled sample directory on disk (`<root>/samples/<slug>` containing `project.hor`).
#[must_use]
pub fn locate_sample_dir(slug: &str) -> Option<PathBuf> {
    sample_search_candidates(slug)
        .into_iter()
        .find(|p| p.join("project.hor").is_file())
}

/// Clone a bundled sample game into `parent_dir/name`, returning `(project_root, entry_path)`.
pub fn clone_sample(
    slug: &str,
    parent_dir: &Path,
    name: &str,
    namespace: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let sample = find_sample(slug).ok_or_else(|| format!("Unknown bundled sample '{slug}'."))?;
    let src = locate_sample_dir(slug).ok_or_else(|| {
        format!(
            "Bundled sample '{}' was not found under samples/{slug}.",
            sample.title
        )
    })?;
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err("Project name cannot be empty.".to_owned());
    }
    let dest = parent_dir.join(clean_name);
    copy_dir_recursive(&src, &dest)?;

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
            rename_namespace(&dest, &old, clean_ns)?;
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
    Ok((dest, entry))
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

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("Failed to create {}: {e}", dst.display()))?;
    let entries =
        fs::read_dir(src).map_err(|e| format!("Failed to read {}: {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed to read entry in {}: {e}", src.display()))?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(name_str.as_ref(), ".git" | "target" | "bin" | "obj") {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        let ty = entry
            .file_type()
            .map_err(|e| format!("Failed to inspect {}: {e}", from.display()))?;
        if ty.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if ty.is_file() {
            fs::copy(&from, &to).map_err(|e| {
                format!("Failed to copy {} to {}: {e}", from.display(), to.display())
            })?;
        }
    }
    Ok(())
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
    fn all_three_bundled_samples_exist_with_entry_scenes() {
        for sample in BUNDLED_SAMPLES {
            let dir = locate_sample_dir(sample.slug)
                .unwrap_or_else(|| panic!("missing bundled sample '{}'", sample.slug));
            assert!(
                dir.join("project.hor").is_file(),
                "{}/project.hor missing",
                sample.slug
            );
            assert!(
                dir.join(sample.entry_scene).is_file(),
                "{}/{} missing",
                sample.slug,
                sample.entry_scene
            );
        }
    }

    #[test]
    fn solstice_dungeon_can_be_located_and_cloned() {
        let src = locate_sample_dir("solstice_dungeon").expect("solstice_dungeon exists");
        assert!(src.join("project.hor").is_file());
        assert!(src.join("scenes/Dungeon1.scene.hor").is_file());
        assert!(src.join("scripts/Pathfinding.hor").is_file());

        let parent =
            std::env::temp_dir().join(format!("hex-sample-clone-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&parent);
        fs::create_dir_all(&parent).unwrap();
        let (dest, entry) =
            clone_sample("solstice_dungeon", &parent, "MyDungeon", "MyDungeon").unwrap();
        assert!(dest.join("project.hor").is_file());
        assert!(entry.is_file());
        let manifest = fs::read_to_string(dest.join("project.hor")).unwrap();
        assert!(manifest.contains("name: \"MyDungeon\","));
        assert!(manifest.contains("namespace: MyDungeon,"));
        let _ = fs::remove_dir_all(&parent);
    }
}
