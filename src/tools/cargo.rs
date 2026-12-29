//! What a `Cargo.toml` says that there is to run, and where Cargo put a program that it built.
//!
//! The manifest is read without starting Cargo. Where a program lies only Cargo knows, as the settings of a folder or of the user may
//! move the target folder, so that is taken from the messages of a build.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::launch::ProgramCall;

/// One program of a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    /// The features without which Cargo doesn't build it.
    pub features: Vec<String>,
}

/// What a manifest says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    /// Its package, `None` for a manifest that only holds a workspace together.
    pub package: Option<String>,
    pub is_workspace: bool,
    pub programs: Vec<Program>,
    /// The one that `cargo run` starts: the only one, or the one in `default-run`.
    pub default_program: Option<String>,
}

impl Manifest {
    #[must_use]
    pub fn read(path: &Path) -> Option<Self> {
        let table: toml::Table = std::fs::read_to_string(path).ok()?.parse().ok()?;
        let folder = path.parent()?;
        let is_workspace = table.contains_key("workspace");
        let Some(package) = table.get("package").and_then(toml::Value::as_table) else {
            return Some(Self { is_workspace, ..Self::default() });
        };
        let text = |key: &str| package.get(key).and_then(toml::Value::as_str).map(str::to_owned);
        let name = text("name")?;
        let mut programs: Vec<Program> = Vec::new();
        for told in table.get("bin").and_then(toml::Value::as_array).into_iter().flatten() {
            let Some(name) = told.get("name").and_then(toml::Value::as_str) else { continue };
            let features = told.get("required-features").and_then(toml::Value::as_array).into_iter().flatten();
            programs.push(Program { name: name.to_owned(), features: features.filter_map(|one| one.as_str().map(str::to_owned)).collect() });
        }
        if package.get("autobins").and_then(toml::Value::as_bool) != Some(false) {
            let mut found: Vec<String> = Vec::new();
            if folder.join("src/main.rs").is_file() {
                found.push(name.clone());
            }
            let mut below: Vec<PathBuf> = std::fs::read_dir(folder.join("src/bin")).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
            below.sort();
            for path in below {
                let is_program = path.join("main.rs").is_file() || path.extension().is_some_and(|ending| ending == "rs");
                if let Some(name) = path.file_stem().filter(|_| is_program) {
                    found.push(name.to_string_lossy().into_owned());
                }
            }
            // A `[[bin]]` that names the file of one gives it another name.
            let told: Vec<String> = table.get("bin").and_then(toml::Value::as_array).into_iter().flatten().filter_map(|bin| Some(bin.get("path")?.as_str()?.replace('\\', "/"))).collect();
            let is_told = |found: &str| {
                let files = [format!("src/bin/{found}.rs"), format!("src/bin/{found}/main.rs")];
                told.iter().any(|path| files.contains(path) || path == "src/main.rs" && found == name)
            };
            for name in found {
                if !is_told(&name) && programs.iter().all(|one| one.name != name) {
                    programs.push(Program { name, features: Vec::new() });
                }
            }
        }
        let only = (programs.len() == 1).then(|| programs[0].name.clone());
        let default_program = text("default-run").or(only);
        Some(Self { package: Some(name), is_workspace, programs, default_program })
    }

    /// The program that is meant with `name`, or without one the one that `cargo run` starts.
    #[must_use]
    pub fn program(&self, name: Option<&str>) -> Option<&Program> {
        let name = name.or(self.default_program.as_deref())?;
        self.programs.iter().find(|one| one.name == name)
    }

    /// `run` or `build` for one program, with what it needs. Names the program only where there are several.
    #[must_use]
    pub fn arguments(&self, command: &str, program: &Program) -> Vec<String> {
        let mut arguments = vec![command.to_owned()];
        if self.programs.len() > 1 {
            arguments.extend(["--bin".to_owned(), program.name.clone()]);
        }
        if !program.features.is_empty() {
            arguments.extend(["--features".to_owned(), program.features.join(",")]);
        }
        arguments
    }
}

/// Builds one program and says in messages for programs what came of it. After a build that is done this takes a moment.
#[must_use]
pub fn build_that_says_where(manifest: &Path, program: Option<&str>) -> Option<ProgramCall> {
    let read = Manifest::read(manifest)?;
    let program = read.program(program)?;
    let mut arguments = read.arguments("build", program);
    arguments.extend(["--message-format=json".to_owned(), "--manifest-path".to_owned(), manifest.to_string_lossy().into_owned()]);
    Some(ProgramCall { program: "cargo".to_owned(), arguments })
}

/// The program `name` of `manifest` among the messages of a build.
#[must_use]
pub fn built_in(messages: &str, manifest: &Path, name: &str) -> Option<PathBuf> {
    let messages = messages.lines().filter(|line| line.starts_with('{')).filter_map(|line| serde_json::from_str::<Value>(line).ok());
    let mut found = messages.filter(|message| {
        let is_program = message["target"]["kind"].as_array().is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"));
        message["reason"] == "compiler-artifact" && is_program && message["target"]["name"] == name && message["profile"]["test"] != true
    });
    let of_it = found.find(|message| message["manifest_path"].as_str().is_some_and(|path| crate::workspace::paths_same(Path::new(path), manifest)))?;
    of_it["executable"].as_str().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, file: &str, text: &str) -> PathBuf {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
        std::fs::write(&path, text).expect("written");
        path
    }

    fn names(manifest: &Manifest) -> Vec<&str> {
        manifest.programs.iter().map(|one| one.name.as_str()).collect()
    }

    #[test]
    fn a_manifest_says_which_programs_there_are() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        let read = |path: &Path| Manifest::read(path).expect("a manifest");

        let library = write(root, "cart/Cargo.toml", "[package]\nname = \"cart\"\n");
        write(root, "cart/src/lib.rs", "");
        assert_eq!((names(&read(&library)).len(), read(&library).default_program), (0, None));

        let several = write(
            root,
            "shop/Cargo.toml",
            "[package]\nname = \"shop\" # the shop\n[[bin]]\nname = \"till\"\npath = \"src/bin/desk.rs\"\nrequired-features = [\"paper\"]\n[features]\npaper = []\n",
        );
        write(root, "shop/src/main.rs", "fn main() {}");
        write(root, "shop/src/bin/desk.rs", "fn main() {}");
        write(root, "shop/src/bin/stock/main.rs", "fn main() {}");
        write(root, "shop/src/bin/notes.txt", "");
        let shop = read(&several);
        assert_eq!((names(&shop), shop.default_program.as_deref()), (vec!["till", "shop", "stock"], None));
        let till = shop.program(Some("till")).expect("it is one");
        assert_eq!(shop.arguments("run", till), ["run", "--bin", "till", "--features", "paper"]);

        let renamed = write(root, "lamp/Cargo.toml", "[package]\nname = \"lamp\"\n[[bin]]\nname = \"light\"\npath = \"src/main.rs\"\n");
        write(root, "lamp/src/main.rs", "fn main() {}");
        let lamp = read(&renamed);
        assert_eq!((names(&lamp), lamp.default_program.as_deref()), (vec!["light"], Some("light")));
        assert_eq!(lamp.arguments("run", &lamp.programs[0]), ["run"]);

        let workspace = read(&write(root, "Cargo.toml", "[workspace]\nmembers = [\"cart\", \"shop\"]\n"));
        assert!(workspace.is_workspace && workspace.package.is_none() && workspace.programs.is_empty());
    }

    #[test]
    fn the_program_is_where_cargo_says() {
        let folder = tempfile::tempdir().expect("a folder");
        let manifest = write(folder.path(), "Cargo.toml", "");
        let other = write(folder.path(), "other/Cargo.toml", "");
        let message = |manifest: &Path, kind: &str, name: &str, at: Value| {
            serde_json::json!({ "reason": "compiler-artifact", "manifest_path": manifest, "target": { "kind": [kind], "name": name }, "profile": { "test": false }, "executable": at }).to_string()
        };
        let said = [
            "   Compiling shop".to_owned(),
            message(&manifest, "lib", "shop", Value::Null),
            message(&other, "bin", "shop", "wrong/shop".into()),
            message(&manifest, "bin", "till", "elsewhere/debug/till".into()),
            message(&manifest, "bin", "shop", "elsewhere/debug/shop".into()),
        ]
        .join("\n");
        assert_eq!(built_in(&said, &manifest, "shop"), Some(PathBuf::from("elsewhere/debug/shop")));
        assert_eq!(built_in(&said, &manifest, "stock"), None);
    }
}
