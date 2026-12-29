//! Where the program of a project is that its own tool builds or runs: CMake, Dub, Go and the package managers of Node.
//!
//! Everything here reads the disk only, so it can be asked at any time. What builds a CMake project for a debugger is one command
//! ([`cmake_build`]), because a build that a person waits for is one task in the terminal.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::catalog::ProjectKind;
use super::cmake::Preparation;
use super::launch::ProgramCall;
use super::{node, stacks};
use crate::testing::native::cmake_folder;

/// Prepares the build if there is none, and leaves the kind of an older one as it is. The empty file asks CMake to write down
/// what it builds and where.
const CMAKE_SCRIPT: &str = r#"# Hex builds a project with this for its debugger.
set(first)
if(NOT EXISTS "${INTO}/CMakeCache.txt")
  set(first ${FIRST})
endif()
file(WRITE "${INTO}/.cmake/api/v1/query/client-hex/codemodel-v2" "")
execute_process(COMMAND "${CMAKE_COMMAND}" -S "${FROM}" -B "${INTO}" ${first} RESULT_VARIABLE failed)
if(failed)
  message(FATAL_ERROR "CMake can't prepare the build.")
endif()
execute_process(COMMAND "${CMAKE_COMMAND}" --build "${INTO}" --config Debug RESULT_VARIABLE failed)
if(failed)
  message(FATAL_ERROR "The build failed.")
endif()
"#;

/// Builds the CMake project in `folder`, where it was built before or into its `build` folder.
pub fn cmake_build(folder: &Path) -> std::io::Result<ProgramCall> {
    let script = std::env::temp_dir().join("hex-debug").join("build.cmake");
    if std::fs::read_to_string(&script).ok().as_deref() != Some(CMAKE_SCRIPT) {
        std::fs::create_dir_all(script.parent().unwrap_or(&script))?;
        std::fs::write(&script, CMAKE_SCRIPT)?;
    }
    let first = Preparation::of(folder, false);
    let into = cmake_folder(folder).unwrap_or_else(|| first.into.clone());
    // CMake takes a backslash for the beginning of a sign such as a line break.
    let plain = |path: &Path| path.to_string_lossy().replace('\\', "/");
    let first = format!("-DFIRST={}", first.options().join(";"));
    let arguments = vec![format!("-DFROM={}", plain(folder)), format!("-DINTO={}", plain(&into)), first, "-P".to_owned(), plain(&script)];
    Ok(ProgramCall { program: "cmake".to_owned(), arguments })
}

/// The programs that CMake builds in the project in `folder` with their names, as it wrote them down in the last build. Only those
/// that are there. One that CTest runs is left out beside others, it is debugged from the list of tests.
pub fn cmake_programs(folder: &Path) -> Vec<(String, PathBuf)> {
    let Some(into) = cmake_folder(folder) else { return Vec::new() };
    let mut programs = programs_in(&into).unwrap_or_default();
    let tests = tests_of(&into, 0).replace('\\', "/").to_lowercase();
    let is_test = |path: &Path| path.file_name().is_some_and(|name| tests.contains(&format!("/{}\"", name.to_string_lossy().to_lowercase())));
    if programs.iter().any(|(_, path)| !is_test(path)) {
        programs.retain(|(_, path)| !is_test(path));
    }
    programs
}

/// What CMake wrote down for CTest in a folder of a build and in those below it that it names.
fn tests_of(folder: &Path, depth: usize) -> String {
    const DEEPEST: usize = 8;
    let mut text = std::fs::read_to_string(folder.join("CTestTestfile.cmake")).unwrap_or_default();
    if depth < DEEPEST {
        let below: Vec<PathBuf> = text.lines().filter_map(|line| Some(folder.join(line.trim().strip_prefix("subdirs(")?.strip_suffix(')')?.trim_matches('"')))).collect();
        for folder in below {
            text.push_str(&tests_of(&folder, depth + 1));
        }
    }
    text
}

fn programs_in(into: &Path) -> Option<Vec<(String, PathBuf)>> {
    let reply = into.join(".cmake/api/v1/reply");
    let read = |name: &str| serde_json::from_str::<Value>(&std::fs::read_to_string(reply.join(name)).ok()?).ok();
    let names = std::fs::read_dir(&reply).ok()?.flatten().filter_map(|entry| entry.file_name().into_string().ok());
    // The name has the time in it, so the last one is the present one.
    let index = read(&names.filter(|name| name.starts_with("index-")).max()?)?;
    let model = index["objects"].as_array()?.iter().find(|object| object["kind"] == "codemodel")?["jsonFile"].as_str().and_then(read)?;
    let kinds = model["configurations"].as_array()?;
    let kind = kinds.iter().find(|kind| kind["name"] == "Debug").or_else(|| kinds.first())?;
    let mut found = Vec::new();
    for target in kind["targets"].as_array()?.iter().filter_map(|target| read(target["jsonFile"].as_str()?)) {
        if target["type"] != "EXECUTABLE" || target["isGeneratorProvided"] == true {
            continue;
        }
        let named = target["nameOnDisk"].as_str();
        let all = target["artifacts"].as_array().into_iter().flatten().filter_map(|artifact| artifact["path"].as_str());
        // Beside the program there may be its symbols and a library to link against.
        let path = all.map(|path| into.join(path)).find(|path| named.is_none_or(|named| path.file_name().is_some_and(|name| name == named)));
        if let (Some(name), Some(path)) = (target["name"].as_str(), path.filter(|path| path.is_file())) {
            found.push((name.to_owned(), path));
        }
    }
    found.sort();
    Some(found)
}

/// The program that Dub builds from `dub.json` or `dub.sdl`, whether it is there or not. A library has none.
pub fn dub_program(manifest: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let folder = manifest.parent()?;
    let is_json = manifest.extension().is_some_and(|ending| ending == "json");
    let json = if is_json { serde_json::from_str::<Value>(&text).ok()? } else { Value::Null };
    let of = |name: &str| {
        if is_json {
            return json[name].as_str().map(str::to_owned);
        }
        let value = text.lines().find_map(|line| line.trim_start().strip_prefix(name)?.strip_prefix([' ', '\t']))?.trim();
        Some(value.trim_matches(['"', '`']).to_owned())
    };
    let kind = of("targetType").unwrap_or_default();
    // Without a type it is a program when it has a source file that Dub takes for one.
    let begins = ["app.d", "main.d"].iter().any(|name| folder.join("source").join(name).is_file() || folder.join("src").join(name).is_file());
    if !(kind == "executable" || (kind.is_empty() || kind == "autodetect") && (begins || of("mainSourceFile").is_some())) {
        return None;
    }
    let name = of("targetName").or_else(|| of("name"))?;
    let path = folder.join(of("targetPath").unwrap_or_default()).join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    Some(path.components().collect())
}

/// The programs of the Go module in `folder` with their names: the folder itself, and those below `cmd`.
pub fn go_programs(folder: &Path) -> Vec<(String, PathBuf)> {
    let files = |folder: &Path| std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect::<Vec<_>>();
    let is_program = |folder: &Path| {
        let is_source = |path: &PathBuf| path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.ends_with(".go") && !name.ends_with("_test.go"));
        files(folder).iter().filter(|path| is_source(path)).any(|path| {
            std::fs::read_to_string(path).is_ok_and(|text| text.lines().any(|line| line.split_whitespace().take(2).eq(["package", "main"])))
        })
    };
    let mut folders = vec![folder.to_path_buf()];
    folders.extend(files(&folder.join("cmd")).into_iter().filter(|path| path.is_dir()));
    folders.retain(|folder| is_program(folder));
    folders.sort();
    let named = |folder: PathBuf| Some((folder.file_name()?.to_string_lossy().into_owned(), folder));
    folders.into_iter().filter_map(named).collect()
}

/// What starts a package of Node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeStart {
    /// A script of its `package.json`, run by its package manager.
    Script { manager: &'static str, name: &'static str, arguments: Vec<&'static str> },
    File(PathBuf),
}

/// Scripts that start a package, the ones for working on it first. In Next.js and others `start` runs what `build` has made.
pub const START_SCRIPTS: [&str; 4] = ["dev", "start:dev", "start", "serve"];

/// What starts the package in `folder`: a script of its stack or of [`START_SCRIPTS`], or else its main file.
pub fn node_start(folder: &Path) -> Option<NodeStart> {
    let about = node::package(folder)?;
    let stack = stacks::find(ProjectKind::NodeTypeScript, folder, &stacks::of_package(&about)).main;
    let own = stack.into_iter().flat_map(|stack| &stack.scripts).find_map(|script| {
        let (name, arguments) = script.split_first()?;
        node::script(&about, name).map(|_| NodeStart::Script { manager: node::manager(folder), name, arguments: arguments.iter().map(String::as_str).collect() })
    });
    own.or_else(|| page_start(folder))
}

/// What only serves the page of a package whose own scripts start a program with it.
pub fn page_start(folder: &Path) -> Option<NodeStart> {
    let about = node::package(folder)?;
    if let Some(name) = START_SCRIPTS.into_iter().find(|name| node::script(&about, name).is_some()) {
        return Some(NodeStart::Script { manager: node::manager(folder), name, arguments: Vec::new() });
    }
    let main = about.get("main").and_then(Value::as_str);
    let names = main.into_iter().chain(["index.js", "server.js", "src/index.js", "index.ts", "src/index.ts"]);
    names.map(|name| folder.join(name).components().collect::<PathBuf>()).find(|path| path.is_file()).map(NodeStart::File)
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

    #[test]
    fn cmake_says_which_programs_it_built() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        assert!(cmake_programs(root).is_empty());
        let reply = |name: &str, text: &str| write(root, &format!("build/.cmake/api/v1/reply/{name}"), text);
        write(root, "build/CMakeCache.txt", "");
        reply("index-2026-01-01.json", r#"{ "objects": [] }"#);
        reply("index-2026-12-27.json", r#"{ "objects": [{ "kind": "cache" }, { "kind": "codemodel", "jsonFile": "model.json" }] }"#);
        reply("model.json", r#"{ "configurations": [{ "name": "Release", "targets": [] }, { "name": "Debug", "targets": [{ "jsonFile": "shop.json" }, { "jsonFile": "lib.json" }, { "jsonFile": "old.json" }] }] }"#);
        reply("shop.json", r#"{ "name": "shop", "type": "EXECUTABLE", "nameOnDisk": "shop.exe", "artifacts": [{ "path": "Debug/shop.pdb" }, { "path": "Debug/shop.exe" }] }"#);
        reply("lib.json", r#"{ "name": "cart", "type": "STATIC_LIBRARY", "artifacts": [{ "path": "Debug/cart.lib" }] }"#);
        reply("old.json", r#"{ "name": "old", "type": "EXECUTABLE", "nameOnDisk": "old.exe", "artifacts": [{ "path": "Debug/old.exe" }] }"#);
        let shop = write(root, "build/Debug/shop.exe", "");
        write(root, "build/Debug/shop.pdb", "");
        let found = cmake_programs(root);
        assert_eq!(found.len(), 1, "what isn't built isn't there: {found:?}");
        assert!(found[0].0 == "shop" && crate::workspace::paths_same(&found[0].1, &shop), "{found:?}");
        let build = cmake_build(root).expect("a script");
        assert!(build.arguments[1].starts_with("-DINTO=") && build.arguments[1].ends_with("/build") && !build.arguments[1].contains('\\'), "{build:?}");
    }

    #[test]
    fn a_program_that_ctest_runs_is_not_what_f5_starts() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        let reply = |name: &str, text: &str| write(root, &format!("build/.cmake/api/v1/reply/{name}"), text);
        write(root, "build/CMakeCache.txt", "");
        reply("index-2026-12-28.json", r#"{ "objects": [{ "kind": "codemodel", "jsonFile": "model.json" }] }"#);
        reply("model.json", r#"{ "configurations": [{ "name": "Debug", "targets": [{ "jsonFile": "shop.json" }, { "jsonFile": "tests.json" }] }] }"#);
        reply("shop.json", r#"{ "name": "shop", "type": "EXECUTABLE", "nameOnDisk": "shop.exe", "artifacts": [{ "path": "shop.exe" }] }"#);
        reply("tests.json", r#"{ "name": "shop-tests", "type": "EXECUTABLE", "nameOnDisk": "shop-tests.exe", "artifacts": [{ "path": "tests/shop-tests.exe" }] }"#);
        let shop = write(root, "build/shop.exe", "");
        write(root, "build/tests/shop-tests.exe", "");
        let names = || cmake_programs(root).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(names(), ["shop", "shop-tests"], "nobody says that one is a test");
        write(root, "build/CTestTestfile.cmake", "subdirs(\"tests\")\n");
        write(root, "build/tests/CTestTestfile.cmake", "add_test([=[greeting]=] \"C:/work/build/tests/shop-tests.exe\")\n");
        assert_eq!(names(), ["shop"]);
        std::fs::remove_file(shop).expect("gone");
        assert_eq!(names(), ["shop-tests"], "a library has nothing else");
    }

    #[test]
    fn dub_builds_a_program_or_a_library() {
        let folder = tempfile::tempdir().expect("a folder");
        let program = |file: &str, text: &str| dub_program(&write(folder.path(), file, text));
        let end = std::env::consts::EXE_SUFFIX;
        assert_eq!(program("a/dub.json", r#"{ "name": "shop", "targetType": "executable", "targetPath": "bin" }"#), Some(folder.path().join("a/bin").join(format!("shop{end}")).components().collect()));
        assert_eq!(program("b/dub.json", r#"{ "name": "cart", "targetType": "library" }"#), None);
        write(folder.path(), "c/source/app.d", "void main() {}");
        assert_eq!(program("c/dub.sdl", "name \"till\"\ntargetName \"till-2\"\n"), Some(folder.path().join("c").join(format!("till-2{end}")).components().collect()));
        assert_eq!(program("d/dub.sdl", "name \"parts\"\n"), None);
    }

    #[test]
    fn programs_of_go_and_node_are_found() {
        let folder = tempfile::tempdir().expect("a folder");
        let root = folder.path();
        write(root, "go/cart.go", "// Package shop is a shop.\npackage shop\n");
        write(root, "go/cmd/till/main.go", "package main\n\nfunc main() {}\n");
        write(root, "go/cmd/parts/parts.go", "package parts\n");
        write(root, "go/cmd/parts/parts_test.go", "package main\n");
        assert_eq!(go_programs(&root.join("go")).into_iter().map(|(name, _)| name).collect::<Vec<_>>(), ["till"]);

        write(root, "web/package.json", r#"{ "scripts": { "dev": "vite", "start": "" } }"#);
        write(root, "web/pnpm-lock.yaml", "");
        assert_eq!(node_start(&root.join("web")), Some(NodeStart::Script { manager: "pnpm", name: "dev", arguments: Vec::new() }));
        write(root, "tool/package.json", r#"{ "main": "./lib/tool.js" }"#);
        assert_eq!(node_start(&root.join("tool")), None, "its file isn't there");
        let main = write(root, "tool/lib/tool.js", "");
        assert!(matches!(node_start(&root.join("tool")), Some(NodeStart::File(file)) if crate::workspace::paths_same(&file, &main)));
    }
}
