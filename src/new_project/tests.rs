use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::hidl_project::TypingMode;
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
    Order { name: name.to_owned(), folder, tool_version: None, git: false, namespace: String::new(), typing: TypingMode::Checked }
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
    table().languages.iter().flat_map(|language| language.types.iter().map(move |one| (language, one)))
}

#[test]
fn the_table_is_whole() {
    let mut wrong = Vec::new();
    let mut ids = HashSet::new();
    let setups: HashSet<_> = default_tool_requirements().into_iter().map(|tool| tool.id).chain(default_server_catalog().into_iter().map(|it| it.name)).collect();
    for language in &table().languages {
        if !ids.insert(language.id.clone()) {
            wrong.push(format!("{} is there twice", language.id));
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
        if !one.says.ends_with('.') || one.about.ends_with('.') {
            wrong.push(format!("{id}, one is a sentence and the other isn't"));
        }
        if one.files.is_some() && one.hidl.is_some() {
            wrong.push(format!("{id} is made in two ways"));
        }
        if one.files.is_some() && files_of(one, "x").is_empty() {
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
        for (at, name) in ["my first thing", "2048", "class", "Über-App", "greeting", "a.b_C"].into_iter().enumerate() {
            let what = format!("{}/{} {name}", language.id, one.id);
            let root = folder.0.join(format!("{}_{}_{at}", language.id, one.id));
            let made = make(one, language.tool.as_ref(), &order(name, root.clone()), &|| false);
            // HIDL can't read a project with such a name.
            if one.hidl.is_some() && !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b" -_".contains(&byte)) {
                assert!(made.is_err_and(|why| why.contains("letters from a to z")) && !root.exists(), "{what}");
                continue;
            }
            let made = made.unwrap_or_else(|why| panic!("{what}, {why}"));
            assert_eq!((made.folder.as_path(), &made.but), (root.as_path(), &None), "{what}");
            if let Some(opens) = &made.opens
                && !opens.is_file()
            {
                wrong.push(format!("{what} opens {}, which isn't there", opens.display()));
            }
            let files = inside(&root);
            if one.files.is_some() {
                let paths: Vec<_> = files.iter().map(|(path, _)| path.clone()).collect();
                assert_eq!(paths, files_of(one, name), "{what}");
                for (path, bytes) in &files {
                    let text = String::from_utf8_lossy(bytes);
                    if path.contains("{{") || text.contains("{{") || !path.is_ascii() {
                        wrong.push(format!("{what} leaves something open in {path}"));
                    }
                }
            }
            // A second one doesn't go there, and nothing of the first changes.
            if !files.is_empty() {
                let refused = make(one, language.tool.as_ref(), &order(name, root.clone()), &|| false).expect_err("it says no");
                assert!(refused.contains("never writes over"), "{what}, {refused}");
                assert!(inside(&root) == files, "{what}");
            }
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
    assert_eq!(Place::of(&full).refusal().as_deref(), Some("There are 2 files in it. Hex never writes over them."));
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
fn what_was_used_last_comes_first_and_the_empty_folder_last() {
    let (order, used) = table().in_order(&["rust".to_owned(), "nothing".to_owned(), "python".to_owned(), "rust".to_owned()]);
    let ids: Vec<_> = order.iter().map(|language| language.id.as_str()).collect();
    assert_eq!(used, 2);
    assert_eq!(ids[..4], ["rust", "python", "hidl", "c"]);
    assert_eq!(ids.last(), Some(&"none"));
    assert_eq!(ids.len(), table().languages.len());
}

#[test]
fn only_what_was_tried_is_offered() {
    let shown = table().shown();
    assert_eq!(shown.languages.len(), table().languages.len(), "every language can be found");
    for language in &shown.languages {
        assert!(!language.types.is_empty(), "{} has an empty page", language.name);
        assert!(language.types.iter().all(|one| !one.proven.is_empty() || one.id == "empty"), "{}", language.name);
    }
    let mut some = table().clone();
    for language in &mut some.languages {
        for one in &mut language.types {
            one.proven = if one.id == "library" { "tried".to_owned() } else { String::new() };
        }
    }
    let shown = some.shown();
    let html = shown.language("html").expect("HTML");
    assert_eq!(html.types.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["empty"]);
    assert!(html.types[0].says.contains("no ready-made project for HTML"), "{}", html.types[0].says);
    assert!(table().find("html", "empty").is_some(), "and it can be made");
    assert_eq!(shown.language("rust").expect("Rust").types.len(), 1);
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
