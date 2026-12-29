//! How a CMake project is prepared for its first build: with a preset of its `CMakePresets.json` where it has one, else into `build`.
//!
//! A project with vcpkg or another compiler says so in a preset and can't be prepared without it. The files are only read here. CMake
//! itself could list the presets, but this is also asked before a folder is trusted.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// What comes before the first build of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preparation {
    pub into: PathBuf,
    pub preset: Option<String>,
    /// The build type to ask for, where the preset has none.
    kind: Option<&'static str>,
}

impl Preparation {
    #[must_use]
    pub fn of(folder: &Path, is_release: bool) -> Self {
        let kind = if is_release { "Release" } else { "Debug" };
        let mut usable = Presets::read(folder).usable();
        let of_kind = usable.iter().position(|one| one.kind.as_deref() == Some(kind)).unwrap_or(0);
        if of_kind < usable.len() {
            let one = usable.swap_remove(of_kind);
            return Self { into: one.into, preset: Some(one.name), kind: one.kind.is_none().then_some(kind) };
        }
        Self { into: folder.join("build"), preset: None, kind: Some(kind) }
    }

    /// What it takes beside the folders.
    #[must_use]
    pub fn options(&self) -> Vec<String> {
        let preset = self.preset.as_ref().map(|preset| format!("--preset={preset}"));
        preset.into_iter().chain(self.kind.map(|kind| format!("-DCMAKE_BUILD_TYPE={kind}"))).collect()
    }

    /// The arguments of CMake, started in the folder of the project. `into` is the folder for the build as it is to be written.
    #[must_use]
    pub fn arguments(&self, into: &str) -> Vec<String> {
        ["-S", ".", "-B", into].into_iter().map(str::to_owned).chain(self.options()).collect()
    }
}

/// The folders that the presets of a project build into, whether one was used or not.
#[must_use]
pub fn folders(folder: &Path) -> Vec<PathBuf> {
    Presets::read(folder).usable().into_iter().map(|one| one.into).collect()
}

struct Usable {
    name: String,
    into: PathBuf,
    kind: Option<String>,
}

/// The configure presets of a project by their names, in the order of the files.
struct Presets<'a> {
    folder: &'a Path,
    names: Vec<String>,
    all: BTreeMap<String, Value>,
}

/// Files that include files, and presets that inherit from presets, go this deep.
const DEEPEST: usize = 8;

const SYSTEM: &str = if cfg!(windows) {
    "Windows"
} else if cfg!(target_os = "macos") {
    "Darwin"
} else {
    "Linux"
};

impl<'a> Presets<'a> {
    fn read(folder: &'a Path) -> Self {
        let mut presets = Self { folder, names: Vec::new(), all: BTreeMap::new() };
        for file in ["CMakePresets.json", "CMakeUserPresets.json"] {
            presets.add(&folder.join(file), 0);
        }
        presets
    }

    fn add(&mut self, file: &Path, depth: usize) {
        let Some(mut said) = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()) else { return };
        if depth < DEEPEST {
            for other in said["include"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                self.add(&file.parent().unwrap_or(self.folder).join(other), depth + 1);
            }
        }
        for preset in said.get_mut("configurePresets").and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(name) = preset["name"].as_str().map(str::to_owned) else { continue };
            if self.all.insert(name.clone(), preset.take()).is_none() {
                self.names.push(name);
            }
        }
    }

    /// Those that a person can choose on this system.
    fn usable(&self) -> Vec<Usable> {
        let usable = |name: &String| {
            let preset = self.all.get(name)?;
            if preset["hidden"] == true || !self.find(preset, &["condition"], 0).is_none_or(|condition| self.holds(condition, name)) {
                return None;
            }
            let into = match self.find(preset, &["binaryDir"], 0).and_then(Value::as_str) {
                Some(into) => self.folder.join(self.fill(into, name)?).components().collect(),
                None => self.folder.join("build"),
            };
            let kind = self.find(preset, &["cacheVariables", "CMAKE_BUILD_TYPE"], 0);
            let kind = kind.and_then(|kind| kind.as_str().or_else(|| kind["value"].as_str()));
            Some(Usable { name: name.clone(), into, kind: kind.map(str::to_owned) })
        };
        self.names.iter().filter_map(usable).collect()
    }

    /// A value of a preset, or of the first one it inherits from that has it.
    fn find<'b>(&'b self, preset: &'b Value, path: &[&str], depth: usize) -> Option<&'b Value> {
        let own = path.iter().try_fold(preset, |value, part| value.get(part)).filter(|value| !value.is_null());
        if own.is_some() || depth == DEEPEST {
            return own;
        }
        let inherits = &preset["inherits"];
        let names = inherits.as_array().map_or_else(|| inherits.as_str().into_iter().collect(), |all| all.iter().filter_map(Value::as_str).collect::<Vec<_>>());
        names.into_iter().filter_map(|name| self.all.get(name)).find_map(|from| self.find(from, path, depth + 1))
    }

    /// A text with its places filled in. `None` for one that only CMake knows.
    fn fill(&self, text: &str, name: &str) -> Option<String> {
        let mut filled = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            filled += &rest[..at];
            let (what, inside) = rest[at + 1..].split_once('{')?;
            let (key, after) = inside.split_once('}')?;
            let folder = |folder: Option<&Path>| Some(folder?.to_string_lossy().into_owned());
            filled += &match (what, key) {
                ("", "sourceDir") => folder(Some(self.folder))?,
                ("", "sourceParentDir") => folder(self.folder.parent())?,
                ("", "sourceDirName") => self.folder.file_name()?.to_string_lossy().into_owned(),
                ("", "presetName") => name.to_owned(),
                ("", "hostSystemName") => SYSTEM.to_owned(),
                ("", "pathListSep") => (if cfg!(windows) { ";" } else { ":" }).to_owned(),
                ("env" | "penv", key) => std::env::var(key).unwrap_or_default(),
                _ => return None,
            };
            rest = after;
        }
        Some(filled + rest)
    }

    /// Whether a condition holds here. One that isn't understood does, as CMake says more about it than Hex could.
    fn holds(&self, condition: &Value, name: &str) -> bool {
        let text = |value: &Value| value.as_str().and_then(|text| self.fill(text, name));
        let all = |key: &str| condition[key].as_array().into_iter().flatten();
        let is_same = || text(&condition["lhs"]) == text(&condition["rhs"]);
        let is_in = || all("list").any(|one| text(one) == text(&condition["string"]));
        match condition["type"].as_str() {
            None => condition.as_bool().unwrap_or(true),
            Some("const") => condition["value"].as_bool().unwrap_or(true),
            Some("equals") => is_same(),
            Some("notEquals") => !is_same(),
            Some("inList") => is_in(),
            Some("notInList") => !is_in(),
            Some("anyOf") => all("conditions").any(|one| self.holds(one, name)),
            Some("allOf") => all("conditions").all(|one| self.holds(one, name)),
            Some("not") => !self.holds(&condition["condition"], name),
            Some(_) => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project with vcpkg was prepared without its preset, and CMake found none of its packages.
    #[test]
    fn a_project_is_prepared_with_its_preset_for_debugging() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        let plain = Preparation::of(root, false);
        assert_eq!((plain.into.clone(), plain.arguments("build").join(" ")), (root.join("build"), "-S . -B build -DCMAKE_BUILD_TYPE=Debug".to_owned()));

        std::fs::write(root.join("shared.json"), r#"{ "version": 6, "configurePresets": [{ "name": "base", "hidden": true, "binaryDir": "${sourceDir}/out/${presetName}" }] }"#).expect("a file");
        let other = if SYSTEM == "Windows" { "Linux" } else { "Windows" };
        let presets = format!(
            r#"{{ "version": 6, "include": ["shared.json"], "configurePresets": [
                {{ "name": "elsewhere", "inherits": "base", "condition": {{ "type": "equals", "lhs": "${{hostSystemName}}", "rhs": "{other}" }}, "cacheVariables": {{ "CMAKE_BUILD_TYPE": "Debug" }} }},
                {{ "name": "release", "inherits": "base", "cacheVariables": {{ "CMAKE_BUILD_TYPE": "Release" }} }},
                {{ "name": "debug", "inherits": ["base"], "cacheVariables": {{ "CMAKE_BUILD_TYPE": {{ "type": "STRING", "value": "Debug" }} }} }}
            ] }}"#
        );
        std::fs::write(root.join("CMakePresets.json"), presets).expect("a file");
        let debug = Preparation::of(root, false);
        assert_eq!((debug.into.clone(), debug.preset.as_deref()), (root.join("out/debug").components().collect(), Some("debug")));
        assert_eq!(debug.arguments("out/debug").join(" "), "-S . -B out/debug --preset=debug");
        assert_eq!(Preparation::of(root, true).preset.as_deref(), Some("release"));
        assert_eq!(folders(root).len(), 2, "one is for another system");
    }

    #[test]
    fn presets_that_inherit_in_a_circle_end() {
        let folder = tempfile::tempdir().expect("a folder");
        let text = r#"{ "configurePresets": [{ "name": "a", "inherits": "b" }, { "name": "b", "inherits": "a" }, { "name": "c", "binaryDir": "$unknown{x}" }] }"#;
        std::fs::write(folder.path().join("CMakePresets.json"), text).expect("a file");
        let first = Preparation::of(folder.path(), false);
        assert_eq!((first.preset.as_deref(), first.arguments("build").join(" ").as_str()), (Some("a"), "-S . -B build --preset=a -DCMAKE_BUILD_TYPE=Debug"));
        assert_eq!(folders(folder.path()).len(), 2);
    }
}
