use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::hidl_project::TypingMode;
use crate::hidl_project::samples::{find_sample, is_installed};
use crate::tools::catalog::{default_server_catalog, default_tool_requirements};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("hex-new-project-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn order(name: &str, folder: PathBuf) -> Order {
    Order { name: name.to_owned(), word: String::new(), folder, tool_version: None, git: false, namespace: String::new(), typing: TypingMode::Checked }
}

/// The files below `folder`, from there and with a slash, and their text.
fn inside(folder: &Path) -> Vec<(String, Vec<u8>)> {
    fn collect(root: &Path, folder: &Path, found: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(folder).expect("a folder").map(|entry| entry.expect("an entry").path()) {
            if entry.is_dir() {
                collect(root, &entry, found);
            } else {
                let path = entry.strip_prefix(root).expect("below it").to_string_lossy().replace('\\', "/");
                found.push((path, fs::read(&entry).expect("a file")));
            }
        }
    }
    let mut found = Vec::new();
    collect(folder, folder, &mut found);
    found.sort();
    found
}

/// Each type with its language.
fn every() -> impl Iterator<Item = (&'static Language, &'static ProjectType)> {
    let is_there = |one: &&ProjectType| one.hidl.as_deref().and_then(find_sample).is_none_or(|sample| is_installed(sample.slug));
    table().languages.iter().flat_map(move |language| language.types.iter().filter(is_there).map(move |one| (language, one)))
}

#[test]
fn the_table_is_whole() {
    let mut wrong = Vec::new();
    let mut ids = HashSet::new();
    let setups: HashSet<_> = default_tool_requirements().into_iter().map(|tool| tool.id).chain(default_server_catalog().into_iter().map(|it| it.name)).collect();
    for language in &table().languages {
        let parts: Vec<_> = language.types.chunk_by(|a, b| a.group == b.group).map(|part| part[0].group).collect();
        if (1..parts.len()).any(|at| parts[..at].contains(&parts[at])) {
            wrong.push(format!("{} shows the title of a group twice", language.id));
        }
        if !ids.insert(language.id.clone()) {
            wrong.push(format!("duplicate file {}", language.id));
        }
        if let Some(tool) = language.tool.as_ref().filter(|tool| !setups.contains(&tool.setup)) {
            wrong.push(format!("nothing sets up {}", tool.setup));
        }
        if language.known_for().chars().count() > 34 {
            wrong.push(format!("{} says too much for its row", language.id));
        }
    }
    for (language, one) in every() {
        let id = format!("{}/{}", language.id, one.id);
        if !ids.insert(id.clone()) {
            wrong.push(format!("{id} is there twice"));
        }
        if one.about.chars().count() > 26 {
            wrong.push(format!("{id} says too much below its name"));
        }
        if one.says.is_empty() || one.says.ends_with('.') != one.says.contains(". ") || one.about.ends_with('.') {
            wrong.push(format!("{id}, descriptions should be short phrases without trailing periods, or whole sentences if there is more than one"));
        }
        if one.files.is_some() && one.hidl.is_some() {
            wrong.push(format!("{id} is made in two ways"));
        }
        if one.files.is_some() && files_of(one, "x", "").is_empty() {
            wrong.push(format!("{id} has no files"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_type_is_made_whole_under_any_name() {
    let folder = Folder::new("names");
    let mut wrong = Vec::new();
    for (language, one) in every() {
        for (at, name) in ["my first thing", "2048", "class", "Über-App", "greeting", "a.b_C", "Ada's Yard", "Tom & Jerry", "日本の庭"].into_iter().enumerate() {
            let what = format!("{}/{} {name}", language.id, one.id);
            let root = folder.0.join(format!("{}_{}_{at}", language.id, one.id));
            let made = make(one, language.tool.as_ref(), &order(name, root.clone()), &|| false).unwrap_or_else(|why| panic!("{what}, {why}"));
            assert_eq!((made.folder.as_path(), &made.but), (root.as_path(), &None), "{what}");
            if let Some(opens) = &made.opens
                && !opens.is_file()
            {
                wrong.push(format!("{what} opens {}, which isn't there", opens.display()));
            }
            let files = inside(&root);
            if one.files.is_some() {
                let paths: Vec<_> = files.iter().map(|(path, _)| path.clone()).collect();
                assert_eq!(paths, files_of(one, name, ""), "{what}");
                for (path, bytes) in &files {
                    let text = String::from_utf8_lossy(bytes);
                    // Pages of several stacks have double braces of their own, always with a space behind them.
                    let is_open = |text: &str| text.split("{{").skip(1).any(|rest| rest.split_once("}}").is_some_and(|(what, _)| !what.is_empty() && what.chars().all(|c| c.is_ascii_lowercase() || c == '_')));
                    if path.contains("{{") || is_open(&text) || !path.is_ascii() {
                        wrong.push(format!("{what} leaves something open in {path}"));
                    }
                }
            }
            // A second one doesn't go there, and nothing of the first changes.
            if !files.is_empty() {
                let refused = make(one, language.tool.as_ref(), &order(name, root.clone()), &|| false).expect_err("it says no");
                assert!(refused.contains("never overwritten"), "{what}, {refused}");
                assert!(inside(&root) == files, "{what}");
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What is loaded has to be the version that was tried, and the window names the commands before they run.
#[test]
fn a_stack_says_what_it_loads_and_pins_it() {
    let folder = Folder::new("stacks");
    let mut wrong = Vec::new();
    for (language, one) in every().filter(|(_, one)| one.group == Group::Stacks) {
        let id = format!("{}/{}", language.id, one.id);
        let root = folder.0.join(id.replace('/', "_"));
        let made = make(one, language.tool.as_ref(), &order("Coin Shop", root.clone()), &|| false).unwrap_or_else(|why| panic!("{id}, {why}"));
        assert_eq!(made.loads, make::loads_of(one, "Coin Shop", ""), "{id}");
        if made.loads.iter().any(|command| command.contains("{{") || command.trim().is_empty()) {
            wrong.push(format!("{id} leaves something open in {:?}", made.loads));
        }
        let text = |file: &str| fs::read_to_string(root.join(file)).unwrap_or_default();
        let packages: serde_json::Value = serde_json::from_str(&text("package.json")).unwrap_or_default();
        for (name, version) in ["dependencies", "devDependencies"].iter().flat_map(|key| packages[key].as_object().into_iter().flatten()) {
            if !version.as_str().is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit())) {
                wrong.push(format!("{id} takes any {name}"));
            }
        }
        for line in text("requirements.txt").lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
            if !line.contains("==") {
                wrong.push(format!("{id} takes any {line}"));
            }
        }
        let needs_packages = !packages.is_null() || root.join("requirements.txt").is_file();
        if needs_packages && one.download.is_none() {
            wrong.push(format!("{id} doesn't say what it loads"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn what_cannot_be_made_whole_leaves_nothing_behind() {
    let folder = Folder::new("broken");
    let program = table().find("rust", "program").expect("a program");
    fs::write(folder.0.join("a_file"), "mine").expect("a file");
    for (name, at) in [("", "x"), ("a:b", "x"), ("fine", "a_file"), ("fine", "a_file/below")] {
        assert!(make(program, None, &order(name, folder.0.join(at)), &|| false).is_err(), "{name} in {at}");
    }
    // A template that ends in the middle, when files were written already.
    let broken = ProjectType { opens: String::new(), hidl: Some("nothing".to_owned()), files: None, ..program.clone() };
    assert!(make(&broken, None, &order("fine", folder.0.join("deep/er")), &|| false).is_err());
    let stopped = make(program, None, &order("fine", folder.0.join("deep/er")), &|| true);
    assert_eq!(stopped.expect_err("it stops"), make::STOPPED);
    let game = table().find("hidl", "game_2d").expect("a game");
    assert!(make(game, None, &order("fine", folder.0.join("deep")), &|| true).is_err());
    assert_eq!(inside(&folder.0), [("a_file".to_owned(), b"mine".to_vec())]);
    assert_eq!(fs::read_dir(&folder.0).expect("the folder").count(), 1, "no empty folder either");
}

#[test]
fn a_place_says_what_is_there() {
    let folder = Folder::new("places");
    let full = folder.0.join("shop");
    fs::create_dir(&full).expect("a folder");
    assert_eq!(Place::of(&full), Place::Free, "nothing is in it");
    fs::write(full.join("one"), "").expect("a file");
    assert_eq!(Place::of(&full), Place::Taken(1, false));
    fs::write(full.join("two"), "").expect("a file");
    assert_eq!(Place::of(&full).refusal().as_deref(), Some("Folder contains 2 files. Existing files are never overwritten."));
    assert_eq!(Place::of(&full.join("one")), Place::AFile);
    assert_eq!(Place::of(&folder.0.join("not/there")), Place::Free);
    for unclear in ["games/new", "", "D:\\Code\\..\\Windows"] {
        assert_eq!(Place::of(Path::new(unclear)), Place::NotWhole, "{unclear}");
    }
    fs::create_dir(folder.0.join("shop_2")).expect("a folder");
    fs::write(folder.0.join("shop_2/one"), "").expect("a file");
    assert_eq!(free_beside(&full), Some(folder.0.join("shop_3")));
}

#[test]
fn hidl_comes_first_and_the_entry_for_all_others_last() {
    let table = table();
    let ids: Vec<_> = table.in_order().iter().map(|language| language.id.as_str()).collect();
    assert_eq!(ids[..3], ["hidl", "c", "csharp"]);
    assert_eq!(ids.last(), Some(&OTHER));
    assert_eq!(ids.len(), table.languages.len());
}

#[test]
fn only_what_was_tried_is_offered() {
    let shown = table().shown();
    assert!(shown.language(OTHER).is_some());
    for language in &shown.languages {
        assert!(!language.types.is_empty(), "{} has an empty page", language.name);
        assert!(language.types.iter().all(|one| !one.proven.is_empty() || language.id == OTHER), "{}", language.name);
    }
    let mut some = table().clone();
    for language in &mut some.languages {
        for one in &mut language.types {
            one.proven = if one.id == "library" { "tried".to_owned() } else { String::new() };
        }
    }
    let shown = some.shown();
    assert_eq!(shown.language("rust").expect("Rust").types.len(), 1);
    assert!(shown.language("html").is_none(), "nothing of it was tried");
    let other = shown.language(OTHER).expect("the entry for it");
    assert!(other.words.contains(&"HTML and CSS".to_owned()), "its name leads there: {:?}", other.words);
    assert_eq!(other.types.len(), 1);
}

#[test]
fn sample_games_are_offered_with_their_module() {
    let hidl = |table: &Table| table.language("hidl").expect("HIDL").types.iter().map(|one| one.id.clone()).collect::<Vec<_>>();
    let mut some = table().clone();
    some.keep_samples(|_| true);
    assert_eq!(hidl(&some), hidl(table()));
    some.keep_samples(|slug| slug == "super_solstice");
    let left = hidl(&some);
    assert!(left.contains(&"super_solstice".to_owned()) && left.contains(&"game_3d".to_owned()), "{left:?}");
    assert!(!left.contains(&"rad_horizon_racer".to_owned()) && !left.contains(&"solstice_dungeon".to_owned()), "{left:?}");
}

#[test]
fn a_repository_begins_in_it_unless_there_is_one_around() {
    let folder = Folder::new("git");
    let program = table().find("python", "program").expect("a program");
    let with_git = |at: &str| Order { git: true, ..order("fine", folder.0.join(at)) };
    let made = make(program, None, &with_git("one"), &|| false).expect("a project");
    assert_eq!(made.but, None);
    assert!(folder.0.join("one/.git").exists());
    make(program, None, &with_git("one/inner"), &|| false).expect("a project");
    assert!(!folder.0.join("one/inner/.git").exists(), "it belongs to the one around it");
}

/// The editor looks for a header before anything was built, and for the types of Node before `npm install`.
#[test]
fn a_new_project_opens_without_errors() {
    let folder = Folder::new("flags");
    for (language, ending) in [("c", "h"), ("cpp", "hpp")] {
        for id in ["program", "library"] {
            let root = folder.0.join(format!("{language}-{id}"));
            make(table().find(language, id).expect("a type"), None, &order("fine", root.clone()), &|| false).expect("a project");
            let flags = fs::read_to_string(root.join("compile_flags.txt")).expect("the flags for clangd");
            assert!(flags.lines().any(|flag| flag == "-Iinclude") && root.join("include/fine/greeting").with_extension(ending).is_file(), "{language}/{id}: {flags}");
        }
    }
    for id in ["program", "library"] {
        let root = folder.0.join(format!("typescript-{id}"));
        make(table().find("typescript", id).expect("a type"), None, &order("fine", root.clone()), &|| false).expect("a project");
        assert!(!fs::read_to_string(root.join("tsconfig.json")).expect("its options").contains("\"types\""), "{id}");
    }
}

/// clang alone doesn't build a project of CMake, and the page has to name the program that somebody needs.
#[test]
fn a_missing_program_that_builds_is_named() {
    let mut tool = table().language("rust").and_then(|rust| rust.tool.clone()).expect("the tool of Rust");
    // Only a program in the folder for temporary files counts in a test. It does nothing, so it has no version either.
    let folder = Folder::new("builder");
    let path = folder.0.as_os_str();
    assert_eq!(tools::look_in(&tool, path), Found::Missing);
    fs::write(folder.0.join(format!("cargo{}", std::env::consts::EXE_SUFFIX)), "").expect("a program");
    tool.builds_with = Some("Builder of Nothing".to_owned());
    assert_eq!(tools::look_in(&tool, path), Found::Without("Builder of Nothing".to_owned()));
}

/// macOS, Debian, Ubuntu and Fedora have a `python3` and no `python`.
#[test]
fn python_is_looked_for_by_the_name_it_has_on_this_system() {
    let of = |id: &str| table().language(id).and_then(|language| language.tool.clone()).expect("a tool");
    let names: &[&str] = if cfg!(windows) { &["python"] } else { &["python3", "python"] };
    assert_eq!(of("python").names(), names);
    assert_eq!(of("rust").names(), ["cargo"]);
}
