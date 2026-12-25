//! Extensions that are a project of HIDL: what their `project.hor` says about them, and the program that their scripts
//! become.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hidl_compiler::bytecode::Program;
use hidl_compiler::mir::FnId;
use hidl_compiler::packages::extension::{self, Setting, SettingKind};
use hidl_compiler::packages::{ManifestError, Package, parse_manifest, resolve_packages};
use hidl_compiler::{Module, Profile, Resolution, Site, compile_resolved};
use hidl_syntax::{data, files};
use horizon_hidl::Value;

use super::manifest::{
    ExtensionError, ExtensionManifest, ExtensionManifestFormat, ExtensionSetting, ExtensionSettingKind,
    ExtensionSource,
};
use crate::bridge::{DiagnosticItem, Severity};

pub const PROJECT_FILE: &str = "project.hor";

/// The most scripts an extension may have, and the most bytes in one of them.
const MOST_FILES: usize = 500;
const MOST_BYTES: u64 = 4 << 20;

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
        is_agent_system: false,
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

/// Reads and compiles an extension. That takes some milliseconds, so it isn't for the thread that draws.
pub fn build(folder: &Path) -> Result<Built, Refused> {
    let refused = |message: String| Refused { message, problems: Vec::new() };
    let manifest = std::fs::read_to_string(folder.join(PROJECT_FILE)).map_err(|error| refused(error.to_string()))?;
    let mut scripts = scripts(folder).map_err(refused)?;
    if let Some(settings) = extension::settings_script(&manifest) {
        scripts.push((extension::SETTINGS_FILE.to_owned(), settings));
    }
    let modules: Vec<Module<'_>> = scripts.iter().map(|(path, source)| Module { path, source }).collect();
    let project = Module { path: PROJECT_FILE, source: &manifest };
    let of_manifest = |error: ManifestError| {
        let source = match error.path.as_str() {
            PROJECT_FILE => manifest.as_str(),
            path => scripts.iter().find(|(own, _)| own == path).map_or("", |(_, source)| source),
        };
        let (line, column) = place(source, error.start);
        Refused::with(vec![item(folder, &error.path, line, column, error.message)])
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
            linked.packages.get(at) == Some(&info.name) && linked.namespaces.get(at).is_some_and(|it| it == namespace)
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
    let call = program.lookup(extension::LIBRARY.script.path, "call").ok_or_else(|| missing("hex.call"))?;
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
            Some((site, file)) => {
                let (line, column) = place(file.source, site.span.start);
                item(folder, &file.path, line, column, message)
            }
            None => item(folder, PROJECT_FILE, 0, 0, message),
        });
        Self::with(problems.collect())
    }
}

fn item(folder: &Path, file: &str, line: usize, column: usize, message: String) -> DiagnosticItem {
    DiagnosticItem { path: folder.join(file), line, column, length: 0, message, severity: Severity::Error }
}

/// The line and the column of a place in a text, both from 0 and in letters.
pub(super) fn place(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..text.floor_char_boundary(at)];
    let line = before.rfind('\n').map_or(0, |end| end + 1);
    (before.matches('\n').count(), before[line..].chars().count())
}

/// The scripts of the folder by their paths in it. A file that only holds data, as `snippets { … }`, is none of them.
fn scripts(folder: &Path) -> Result<Vec<(String, String)>, String> {
    let mut found = Vec::new();
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(within) = waiting.pop() {
        let entries = std::fs::read_dir(&within).map_err(|error| format!("{}: {error}", within.display()))?;
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            // A link could lead out of the extension, so none is followed.
            if kind.is_dir() {
                if !files::is_left_out(&entry.file_name().to_string_lossy()) {
                    waiting.push(path);
                }
            } else if kind.is_file() && path.extension().is_some_and(|ending| ending == "hor") {
                found.push(path);
            }
        }
    }
    let paths: Vec<String> = found.iter().filter_map(|path| relative(folder, path)).collect();
    let mut own: Vec<&str> = files::scripts(paths.iter().map(String::as_str));
    own.sort_unstable();
    if own.len() > MOST_FILES {
        return Err(format!("it has more than {MOST_FILES} scripts"));
    }
    let mut scripts = Vec::with_capacity(own.len());
    for path in own {
        let file: PathBuf = folder.join(path);
        let told = |error: std::io::Error| format!("{path}: {error}");
        if std::fs::metadata(&file).map_err(told)?.len() > MOST_BYTES {
            return Err(format!("{path} is larger than {} MB", MOST_BYTES >> 20));
        }
        let text = std::fs::read_to_string(&file).map_err(told)?;
        if !data::is_data(&hidl_syntax::parse(&text, Default::default()).ast) {
            scripts.push((path.to_owned(), text));
        }
    }
    Ok(scripts)
}

fn relative(folder: &Path, path: &Path) -> Option<String> {
    Some(path.strip_prefix(folder).ok()?.to_str()?.replace('\\', "/"))
}
