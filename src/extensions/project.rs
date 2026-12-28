//! Extensions that are a project of HIDL: what their `project.hor` says about them, and the program that their scripts
//! become.

use std::path::Path;
use std::sync::Arc;

use hidl_compiler::bytecode::Program;
use hidl_compiler::mir::FnId;
use hidl_compiler::packages::extension::{self, Setting, SettingKind};
use hidl_compiler::packages::{ManifestError, Package, parse_manifest, resolve_packages};
use hidl_compiler::{Module, Profile, Resolution, Site, compile_resolved};
use hidl_syntax::{data, files};
use horizon_hidl::Value;

use super::own_files::OwnFiles;
use super::manifest::{
    ExtensionError, ExtensionManifest, ExtensionManifestFormat, ExtensionSetting, ExtensionSettingKind,
    ExtensionSource,
};
use crate::bridge::{DiagnosticItem, Severity};

pub const PROJECT_FILE: &str = "project.hor";

/// The most scripts an extension may have, and the most bytes in one of them.
const MOST_FILES: usize = 500;
const MOST_BYTES: usize = 4 << 20;

/// A program that is ready to run, made on another thread than the one that draws.
pub struct Built {
    pub program: Arc<Program>,
    /// The function that `entry` names, which runs once at the start.
    pub main: Option<FnId>,
    /// The one of the library through which Hex calls everything an extension listens with.
    pub call: FnId,
    pub commands: Vec<ProjectCommand>,
}

/// A function that stands in the palette.
pub struct ProjectCommand {
    pub title: String,
    pub shortcut: Option<String>,
    pub function: FnId,
}

/// Why there is no program: a sentence for the list of extensions, and every mistake at its place.
#[derive(Debug)]
pub struct Refused {
    pub message: String,
    pub problems: Vec<DiagnosticItem>,
}

/// What `project.hor` says about the extension. `None` for a project that is no extension.
pub fn read_manifest(
    folder: &Path,
    source: ExtensionSource,
    text: &str,
) -> Result<Option<ExtensionManifest>, ExtensionError> {
    let path = folder.join(PROJECT_FILE);
    let module = Module { path: PROJECT_FILE, source: text };
    let wrong = |error: ManifestError| {
        let (line, column) = place(text, error.start);
        let reason = format!("line {}, column {}, {}", line + 1, column + 1, error.message);
        ExtensionError::InvalidManifest { path: path.clone(), reason }
    };
    let Some(read) = extension::read(module).map_err(wrong)? else {
        return Ok(None);
    };
    let project = parse_manifest(module).map_err(wrong)?;
    let id = folder.file_name().and_then(|name| name.to_str()).unwrap_or(&project.name).to_owned();
    let [major, minor, patch] = project.version;
    Ok(Some(ExtensionManifest {
        folder: folder.to_path_buf(),
        manifest_path: path,
        format: ExtensionManifestFormat::Project,
        source,
        name: if project.name.is_empty() { id.clone() } else { project.name },
        id,
        description: read.about,
        version: format!("{major}.{minor}.{patch}"),
        author: project.author.unwrap_or_default(),
        settings_layout: None,
        native: None,
        settings: read.settings.into_iter().map(setting).collect(),
        module: None,
        wrong: None,
    }))
}

fn setting(of: Setting) -> ExtensionSetting {
    let mut it = ExtensionSetting {
        key: of.name,
        title: of.title,
        about: of.about,
        kind: ExtensionSettingKind::Text,
        default: Value::Null,
        choices: Vec::new(),
        labels: Vec::new(),
        help: Vec::new(),
        least: 0.0,
        most: 0.0,
        step: 0.0,
        slider: false,
        is_whole: false,
    };
    match of.kind {
        SettingKind::Flag(on) => {
            it.kind = ExtensionSettingKind::Flag;
            it.default = Value::Bool(on);
        }
        SettingKind::Text(text) => it.default = Value::String(text),
        SettingKind::Path(path) => {
            it.kind = ExtensionSettingKind::Path;
            it.default = Value::String(path);
        }
        SettingKind::Number { default, least, most, step, is_whole } => {
            it.kind = ExtensionSettingKind::Number;
            it.default = Value::Number(default);
            it.is_whole = is_whole;
            // With one end only there is no range that a slider or the check for one could use.
            if let (Some(least), Some(most)) = (least, most) {
                (it.least, it.most) = (least, most);
            }
            it.step = step.unwrap_or(if is_whole { 1.0 } else { 0.0 });
        }
        SettingKind::Choice { default, choices } => {
            it.kind = ExtensionSettingKind::Choice;
            it.default = Value::String(default);
            for choice in choices {
                it.choices.push(choice.value);
                it.labels.push(choice.title);
                it.help.push(choice.about);
            }
        }
    }
    it
}

/// Compiles an extension. That takes some milliseconds, so it isn't for the thread that draws.
pub fn build(own: &OwnFiles) -> Result<Built, Refused> {
    let folder = own.folder();
    let refused = |message: String| Refused { message, problems: Vec::new() };
    let manifest = own.text(PROJECT_FILE).ok_or_else(|| refused(format!("{PROJECT_FILE} can't be read")))?;
    let mut scripts = scripts(own).map_err(refused)?;
    if let Some(settings) = extension::settings_script(manifest) {
        scripts.push((extension::SETTINGS_FILE.to_owned(), settings));
    }
    let modules: Vec<Module<'_>> = scripts.iter().map(|(path, source)| Module { path, source }).collect();
    let project = Module { path: PROJECT_FILE, source: manifest };
    let of_manifest = |error: ManifestError| {
        let own = scripts.iter().find(|(own, _)| *own == error.path).map(|(_, source)| source.as_str());
        let (file, (line, column)) = match own {
            _ if error.path == PROJECT_FILE => (PROJECT_FILE, place(manifest, error.start)),
            Some(source) => (error.path.as_str(), place(source, error.start)),
            // About the library of Hex, which gets in the way of what this project calls itself.
            None => (PROJECT_FILE, place(manifest, manifest.find("namespace").unwrap_or(0))),
        };
        Refused::with(vec![item(folder, file, line, column, error.message)])
    };

    let mut resolution = resolve_packages(&[Package { manifest: project, modules: &modules }])
        .map_err(|mut errors| of_manifest(errors.swap_remove(0)))?;
    resolution.errors.retain(|error| error.severity.is_error());
    if !resolution.errors.is_empty() {
        let all = resolution.errors.iter().map(|error| (Some(error.site), error.told()));
        return Err(Refused::at(folder, &resolution, all));
    }
    let program = compile_resolved(&resolution, Profile::Dev)
        .map_err(|error| Refused::at(folder, &resolution, error.problems().into_iter()))?;

    let info = parse_manifest(project).map_err(of_manifest)?;
    let linked = resolution.project.as_ref();
    let function = |wanted: &str| {
        let (namespace, name) = wanted.rsplit_once('.')?;
        let linked = linked?;
        let own = (0..resolution.files.len()).filter(|&at| {
            linked.packages.get(at).is_some_and(|it| it == info.called()) && linked.namespaces.get(at).is_some_and(|it| it == namespace)
        });
        own.filter_map(|at| program.lookup(&resolution.files[at].path, name)).next()
    };
    let missing = |name: &str| refused(format!("there is no function '{name}'"));
    let main = match &info.entry {
        Some((entry, _)) => Some(function(entry).ok_or_else(|| missing(entry))?),
        None => None,
    };
    let commands = extension::commands(&info.namespace, &modules).map_err(of_manifest)?;
    let commands = commands.into_iter().map(|command| {
        let function = function(&command.function).ok_or_else(|| missing(&command.function))?;
        Ok(ProjectCommand { title: command.title, shortcut: command.shortcut, function })
    });
    let commands = commands.collect::<Result<_, _>>()?;
    let library = format!("{}/{}", extension::LIBRARY.name, extension::LIBRARY.script.path);
    // Only the library that comes with HIDL is called, and no file of an extension in its place.
    if !resolution.files.iter().any(|file| file.path == library && file.source == extension::LIBRARY.script.source) {
        return Err(refused("the functions of Hex aren't linked to it".to_owned()));
    }
    let call = program.lookup(&library, "call").ok_or_else(|| missing("hex.call"))?;
    Ok(Built { program: Arc::new(program), main, call, commands })
}

impl Refused {
    fn with(problems: Vec<DiagnosticItem>) -> Self {
        let first = problems.first().map(|it| {
            let file = it.path.file_name().unwrap_or_default().to_string_lossy();
            format!("{file}, line {}, {}", it.line + 1, it.message)
        });
        let more = match problems.len() {
            0 | 1 => String::new(),
            count => format!(" (and {} more in Problems)", count - 1),
        };
        Self { message: first.unwrap_or_else(|| "it doesn't compile".to_owned()) + &more, problems }
    }

    fn at(folder: &Path, res: &Resolution<'_>, all: impl Iterator<Item = (Option<Site>, String)>) -> Self {
        let problems = all.map(|(site, message)| match site.and_then(|site| Some((site, res.files.get(site.file)?))) {
            // The library isn't in the folder, and nobody can change it there.
            Some((site, file)) if is_library(file.source) => {
                let line = place(file.source, site.span.start).0 + 1;
                item(folder, PROJECT_FILE, 0, 0, format!("{IN_LIBRARY}, line {line}, {message}"))
            }
            Some((site, file)) => {
                let (line, column) = place(file.source, site.span.start);
                item(folder, in_package(&file.path), line, column, message)
            }
            None => item(folder, PROJECT_FILE, 0, 0, message),
        });
        Self::with(problems.collect())
    }
}

/// What stands in place of the name of a file for a mistake in the library that an extension calls Hex with.
const IN_LIBRARY: &str = "Hex's own library";

fn is_library(source: &str) -> bool {
    source == extension::LIBRARY.script.source
}

/// What a file of the program is called for somebody who reads about a mistake in it.
pub(super) fn told(path: &str) -> &str {
    let library = extension::LIBRARY;
    let is_library = path.split_once('/') == Some((library.name, library.script.path));
    if is_library { IN_LIBRARY } else { in_package(path) }
}

/// The path of a script in its own folder. The compiler puts the name of the package in front of it.
fn in_package(path: &str) -> &str {
    path.split_once('/').map_or(path, |(_, own)| own)
}

fn item(folder: &Path, file: &str, line: usize, column: usize, message: String) -> DiagnosticItem {
    DiagnosticItem { path: folder.join(file), line, column, length: 0, message, severity: Severity::Error, source: String::new() }
}

/// The line and the column of a place in a text, both from 0 and in letters.
pub(super) fn place(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..text.floor_char_boundary(at)];
    let line = before.rfind('\n').map_or(0, |end| end + 1);
    (before.matches('\n').count(), before[line..].chars().count())
}

/// The scripts by their paths in the folder. A file that only holds data, as `snippets { … }`, is none of them.
fn scripts(folder: &OwnFiles) -> Result<Vec<(String, String)>, String> {
    let mut own: Vec<&str> = files::scripts(folder.paths().filter(|path| path.ends_with(".hor")));
    own.sort_unstable();
    if own.len() > MOST_FILES {
        return Err(format!("it has more than {MOST_FILES} scripts"));
    }
    let mut scripts = Vec::with_capacity(own.len());
    for path in own {
        if folder.bytes(path).is_some_and(|bytes| bytes.len() > MOST_BYTES) {
            return Err(format!("{path} is larger than {} MB", MOST_BYTES >> 20));
        }
        let text = folder.text(path).ok_or_else(|| format!("{path} isn't written in UTF-8"))?;
        if !data::is_data(&hidl_syntax::parse(text, Default::default()).ast) {
            scripts.push((path.to_owned(), text.to_owned()));
        }
    }
    Ok(scripts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// The project is called as the library, and has a file and a function at the same place in it.
    #[test]
    fn a_mistake_says_whose_file_it_is_in() {
        assert_eq!(told("hex/hex.hor"), IN_LIBRARY);
        assert_eq!(told("mine/hex.hor"), "hex.hor");
        assert_eq!(told("mine/parts/clock.hor"), "parts/clock.hor");
    }

    #[test]
    fn a_name_that_is_the_one_of_the_library_is_a_mistake_in_the_project() {
        let folder = tempfile::tempdir().unwrap();
        let project = "project {\n    name: \"mine\",\n    namespace: hex,\n    version: 1.0.0,\n    \
                       \"extension\": { about: \"Made by a test.\" },\n}\n";
        fs::write(folder.path().join("project.hor"), project).unwrap();
        fs::write(folder.path().join("main.hor"), "namespace hex;\nfunc main() {}\n").unwrap();
        let refused = build(&OwnFiles::read(folder.path()).unwrap()).err().expect("the name is taken");
        assert!(!refused.problems.is_empty());
        for problem in &refused.problems {
            assert!(problem.path.is_file(), "{} isn't there: {}", problem.path.display(), problem.message);
        }
    }

    /// Whatever somebody calls it, what New Project writes is an extension that Hex can start.
    #[test]
    fn a_new_extension_is_right_under_any_name() {
        let folder = tempfile::tempdir().unwrap();
        let one = crate::new_project::table().find("hidl", "extension").expect("the type");
        for (at, name) in ["Word Count", "2048", "class", "\u{dc}ber-App", "hex", "Settings", "core", "a.b_C", "Ada's Counter", "\u{65e5}\u{672c}"].into_iter().enumerate() {
            let order = crate::new_project::Order {
                name: name.to_owned(),
                word: String::new(),
                folder: folder.path().join(at.to_string()),
                tool_version: None,
                git: false,
                namespace: String::new(),
                typing: crate::hidl_project::TypingMode::Strict,
            };
            let made = crate::new_project::make(one, None, &order, &|| false).expect(name);
            let text = fs::read_to_string(made.folder.join(PROJECT_FILE)).unwrap();
            let manifest = read_manifest(&made.folder, ExtensionSource::User, &text).expect(name).expect("it is an extension");
            assert!(manifest.wrong.is_none(), "{name}, {:?}", manifest.wrong);
            let built = build(&OwnFiles::read(&made.folder).unwrap()).unwrap_or_else(|why| panic!("{name}, {why:?}"));
            assert_eq!(built.commands.iter().map(|one| one.title.as_str()).collect::<Vec<_>>(), ["Count Words"], "{name}");
        }
    }

    #[test]
    fn only_the_library_of_hidl_is_what_hex_calls() {
        let folder = tempfile::tempdir().unwrap();
        let project = "project {\n    name: \"hex\",\n    namespace: Own,\n    version: 1.0.0,\n    entry: Own.main,\n    \
                       \"extension\": { about: \"Made by a test.\" },\n}\n";
        let script = "namespace Own;\ninternal func call(number: int, what: text): bool { return true; }\nfunc main() {}\n";
        fs::write(folder.path().join("project.hor"), project).unwrap();
        fs::write(folder.path().join("hex.hor"), script).unwrap();
        let refused = build(&OwnFiles::read(folder.path()).unwrap()).err().expect("it is refused").message;
        assert!(refused.contains("aren't linked to it") || refused.contains("Duplicate package 'hex'"), "{refused}");
    }
}
