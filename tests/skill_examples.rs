//! The skills that ship with Hex. The `hidl` in Hex checks each page of `horizon-games` as a project of its own. Horizon's `tests/skill.rs`
//! plays the examples, and HIDL's own tests run those of the skill `hidl`. Both are written in those repositories, and
//! `packaging/skills.py` copies them here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

/// HIDL lies beside this repository, as Hex is built from it.
#[path = "../../hidl/rust/crates/hidl-cli/tests/documents/pages.rs"]
mod documents;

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

/// The pages of a skill by their path in it, `None` if there is no such skill.
fn pages(skill: &Path) -> Option<BTreeMap<String, String>> {
    let read = |path: PathBuf| fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).replace("\r\n", "\n");
    if !skill.join("SKILL.md").is_file() {
        return None;
    }
    let mut pages = BTreeMap::from([("SKILL.md".to_owned(), read(skill.join("SKILL.md")))]);
    for entry in fs::read_dir(skill.join("references")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "md") {
            pages.insert(format!("references/{}", path.file_name().unwrap().to_string_lossy()), read(path));
        }
    }
    Some(pages)
}

/// Whether it went well, and what it said.
fn hidl(folder: &Path, args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_hex-ide")).arg("hidl").args(args).current_dir(folder).output().unwrap();
    let said = [output.stdout, output.stderr].map(|bytes| String::from_utf8_lossy(&bytes).replace("\r\n", "\n"));
    (output.status.success(), said.concat())
}

#[test]
fn every_example_is_right() {
    let hex = Path::new(env!("CARGO_MANIFEST_DIR"));
    let figure = fs::read(hex.join("src/engine/character/figure.glb")).unwrap();
    let pages = pages(&hex.join("skills/horizon-games")).expect("skills/horizon-games in Hex");
    let first = &pages["SKILL.md"];
    let root = std::env::temp_dir().join(format!("hex-skill-{}", std::process::id()));
    let mut checked = 0;
    for (name, page) in &pages {
        let own = files(page);
        if own.is_empty() {
            continue;
        }
        let mut project = if page.contains("The examples belong to the game in") { files(first) } else { BTreeMap::new() };
        project.extend(own);
        let folder = root.join(name.replace(['/', '.'], "-"));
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
            assert!(well && !said.contains("warning"), "{name}, {typing}\n{said}");
        }
        let all = fences(page);
        for (index, (kind, text)) in all.iter().enumerate() {
            let Some(file) = kind.strip_prefix("hor wrong=") else { continue };
            put(&folder, file, text);
            let (well, said) = hidl(&folder, &["check", "."]);
            assert!(!well && said.contains(all[index + 1].1.trim()), "{name}, {file}\n{said}");
            fs::remove_file(folder.join(file)).unwrap();
        }
        checked += 1;
    }
    let _ = fs::remove_dir_all(root);
    assert!(checked > 10, "only {checked} pages with examples");
}

/// All documents of the repository, not only the skills.
#[test]
fn the_documents_have_no_dead_link_and_no_form_that_is_gone() {
    let all = documents::all(Path::new(env!("CARGO_MANIFEST_DIR")));
    let (count, wrong) = documents::links(&all);
    assert!(count > 50 && wrong.is_empty(), "{count} {wrong:#?}");
    let found = documents::old_forms(&all);
    assert!(found.is_empty(), "{found:#?}");
    for page in all.iter().filter(|page| !documents::is_change_log(&page.name)) {
        // The examples of the guide are put into a game by `the_scripts_of_the_guide_are_right`.
        let is_read = page.name.starts_with("skills/") || page.name == "docs/guide/first-3d-game.md";
        for block in documents::blocks(&page.text).iter().filter(|block| block.kind != "hor fragment") {
            assert!(is_read && block.kind != "hor", "{}:{}: no test reads this example, `{}`", page.name, block.line, block.kind);
        }
    }
}

#[test]
fn the_skills_are_those_of_hidl_and_horizon() {
    let hex = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (name, repository) in [("hidl", "hidl"), ("horizon-games", "horizon")] {
        let shipped = pages(&hex.join("skills").join(name)).unwrap_or_else(|| panic!("skills/{name} in Hex"));
        let source = hex.join("..").join(repository).join(".agents/skills").join(name);
        let Some(written) = pages(&source) else {
            // Written past the test harness, which shows nothing of a test that passes.
            let _ = writeln!(std::io::stderr(), "skipped: {} isn't there to compare skills/{name} with", source.display());
            continue;
        };
        let all: BTreeSet<_> = shipped.keys().chain(written.keys()).collect();
        let other: Vec<_> = all.into_iter().filter(|page| shipped.get(*page) != written.get(*page)).collect();
        assert!(other.is_empty(), "{name} differs in {other:?}. Run packaging/skills.py.");
    }
}
