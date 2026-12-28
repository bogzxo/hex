//! The examples of the skill `horizon-games`, which lies in Horizon's repository and is shipped with Hex. The `hidl` in Hex checks each
//! page as a project of its own. Horizon's `tests/skill.rs` plays them, and HIDL's own tests run those of the skill `hidl`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The fences of a page, each with what stands behind its quotes.
fn fences(page: &str) -> Vec<(String, String)> {
    let (mut fences, mut open): (Vec<_>, Option<(String, String)>) = (Vec::new(), None);
    for line in page.lines() {
        match (line.strip_prefix("```"), &mut open) {
            (Some(kind), None) => open = Some((kind.trim().to_owned(), String::new())),
            (Some(_), Some(_)) => fences.extend(open.take()),
            (None, Some((_, text))) => {
                text.push_str(line);
                text.push('\n');
            }
            (None, None) => {}
        }
    }
    fences
}

fn files(page: &str) -> BTreeMap<String, String> {
    let named = fences(page).into_iter().filter_map(|(kind, text)| Some((kind.strip_prefix("hor file=")?.to_owned(), text)));
    named.collect()
}

fn put(folder: &Path, file: &str, text: impl AsRef<[u8]>) {
    let path = folder.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Whether it went well, and what it said.
fn hidl(folder: &Path, args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_hex-ide")).arg("hidl").args(args).current_dir(folder).output().unwrap();
    let said = [output.stdout, output.stderr].map(|bytes| String::from_utf8_lossy(&bytes).replace("\r\n", "\n"));
    (output.status.success(), said.concat())
}

#[test]
fn every_example_is_right() {
    let skill = Path::new(env!("CARGO_MANIFEST_DIR")).join("../horizon/.agents/skills/horizon-games");
    let figure = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine/character/figure.glb")).unwrap();
    let read = |path: PathBuf| fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).replace("\r\n", "\n");
    let first = read(skill.join("SKILL.md"));
    let mut pages = vec![("SKILL".to_owned(), first.clone())];
    for entry in fs::read_dir(skill.join("references")).unwrap() {
        let path = entry.unwrap().path();
        pages.push((path.file_stem().unwrap().to_string_lossy().into_owned(), read(path)));
    }
    let root = std::env::temp_dir().join(format!("hex-skill-{}", std::process::id()));
    let mut checked = 0;
    for (name, page) in &pages {
        let own = files(page);
        if own.is_empty() {
            continue;
        }
        let mut project = if page.contains("The examples belong to the game in") { files(&first) } else { BTreeMap::new() };
        project.extend(own);
        let folder = root.join(name);
        for (file, text) in &project {
            put(&folder, file, text);
            for asset in text.split('"').filter(|part| ["assets/", "terrain/"].iter().any(|of| part.starts_with(of))) {
                if asset.contains('.') && !asset.contains(['{', '\n']) {
                    // One without anything in it stands in for each model, except where an animation or a bone is named.
                    let model: &[u8] = if asset.ends_with("guard.glb") { &figure } else { b"glTF\x02\0\0\0\x18\0\0\0\x04\0\0\0JSON{}  " };
                    put(&folder, asset, if asset.ends_with(".glb") { model } else { b"" });
                }
            }
        }
        for typing in ["checked", "strict"] {
            let (well, said) = hidl(&folder, &["check", "--typing", typing, "."]);
            assert!(well && !said.contains("warning"), "{name}.md, {typing}\n{said}");
        }
        let all = fences(page);
        for (index, (kind, text)) in all.iter().enumerate() {
            let Some(file) = kind.strip_prefix("hor wrong=") else { continue };
            put(&folder, file, text);
            let (well, said) = hidl(&folder, &["check", "."]);
            assert!(!well && said.contains(all[index + 1].1.trim()), "{name}.md, {file}\n{said}");
            fs::remove_file(folder.join(file)).unwrap();
        }
        checked += 1;
    }
    let _ = fs::remove_dir_all(root);
    assert!(checked > 10, "only {checked} pages with examples");
}
