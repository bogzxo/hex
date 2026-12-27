//! `.hex-workspace` HIDL serialization and `RunTarget` record.
//! Ported from `Hex.Core.HexWorkspace` and `Hex.Core.HexRunTarget`.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use horizon_hidl::{HidlDocument, HidlObject, Runtime, Value};

use crate::workspace::paths::{
    full_path, path_key, paths_same, read_folder, read_path, write_path,
};
use crate::workspace::tags::FinderTags;

pub const WORKSPACE_EXTENSION: &str = ".hex-workspace";
pub const DEFAULT_CONFIGURATION: &str = "Debug";

/// What F5 / Run launches in a workspace.
/// Matches C# `HexRunTarget`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunTargetKind {
    Task,
    Project,
    HorizonPreview,
}

impl RunTargetKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Project => "project",
            Self::HorizonPreview => "horizon_preview",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "task" => Some(Self::Task),
            "project" => Some(Self::Project),
            "horizon_preview" => Some(Self::HorizonPreview),
            _ => None,
        }
    }
}

/// Active run target persisted in `.hex-workspace`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunTarget {
    pub kind: RunTargetKind,
    pub path: PathBuf,
    pub name: String,
}

impl RunTarget {
    pub fn from_hidl(value: &Value, relative_to: &Path) -> Option<Self> {
        let kind = RunTargetKind::parse(value.get("kind")?.as_str()?)?;
        let raw_path = value.get("path")?.as_str()?;
        if raw_path.is_empty() {
            return None;
        }
        let name = value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Some(Self {
            kind,
            path: read_path(raw_path, relative_to),
            name,
        })
    }

    pub fn to_hidl(&self, relative_to: Option<&Path>) -> HidlObject {
        HidlObject::new()
            .add("kind", self.kind.as_str())
            .add("path", write_path(&self.path, relative_to))
            .add("name", self.name.as_str())
    }

    pub fn same(&self, other: &Self) -> bool {
        self.kind == other.kind && self.name == other.name && paths_same(&self.path, &other.path)
    }
}

/// Decoded contents of a `.hex-workspace` HIDL file.
#[derive(Debug, Clone, Default)]
pub(crate) struct WorkspaceDocument {
    pub folders: Vec<PathBuf>,
    pub expanded: BTreeMap<String, PathBuf>,
    pub open_files: Vec<PathBuf>,
    pub watches: Vec<String>,
    pub run_target: Option<RunTarget>,
    pub terminal: Option<Value>,
    pub solution_view: Option<bool>,
    pub panel: Option<bool>,
    pub solution: Option<PathBuf>,
    pub configuration: String,
    pub face: Option<String>,
    pub launch_profiles: BTreeMap<String, (PathBuf, String)>,
    pub file_tags: BTreeMap<String, (PathBuf, FinderTags)>,
}

/// Parse a `.hex-workspace` HIDL string using `horizon_hidl::Runtime`.
pub(crate) fn parse_workspace_hidl(
    code: &str,
    relative_to: &Path,
) -> io::Result<WorkspaceDocument> {
    let mut runtime = Runtime::new();
    runtime
        .run(code, |name, _| {
            Err(format!(
                "host call '{name}' is not allowed in a workspace file"
            ))
        })
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;

    let ws_val = runtime.get("workspace").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "a workspace file has to declare an object called workspace",
        )
    })?;
    if ws_val.as_object().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a workspace file has to declare an object called workspace",
        ));
    }

    let mut seen_folders = BTreeSet::new();
    let mut folders = Vec::new();
    for raw in read_string_list(&ws_val, "folders") {
        let folder = read_folder(raw, relative_to);
        if seen_folders.insert(path_key(&folder)) {
            folders.push(folder);
        }
    }

    let mut expanded = BTreeMap::new();
    for raw in read_string_list(&ws_val, "expanded") {
        let folder = read_folder(raw, relative_to);
        expanded.insert(path_key(&folder), folder);
    }

    let open_files = read_string_list(&ws_val, "open")
        .into_iter()
        .map(|raw| read_path(raw, relative_to))
        .collect();

    let mut seen_watches = BTreeSet::new();
    let mut watches = Vec::new();
    for raw in read_string_list(&ws_val, "watches") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen_watches.insert(trimmed.to_string()) {
            watches.push(trimmed.to_string());
        }
    }

    let run_target = ws_val
        .get("run_target")
        .and_then(|v| RunTarget::from_hidl(v, relative_to));

    let terminal = ws_val
        .get("terminal")
        .filter(|v| v.as_object().is_some())
        .cloned();

    let solution_view = ws_val.get("solution_view").and_then(Value::as_bool);
    let panel = ws_val.get("panel").and_then(Value::as_bool);

    let solution = ws_val
        .get("solution")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| read_path(s, relative_to));

    let configuration = ws_val
        .get("configuration")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_CONFIGURATION)
        .to_string();

    let face = ws_val
        .get("face")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut launch_profiles = BTreeMap::new();
    if let Some(items) = ws_val.get("launch_profiles").and_then(Value::as_array) {
        for item in items {
            let Some(project) = item
                .get("project")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(profile) = item
                .get("profile")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let resolved = read_path(project, relative_to);
            launch_profiles.insert(path_key(&resolved), (resolved, profile.to_string()));
        }
    }

    let mut file_tags = BTreeMap::new();
    if let Some(items) = ws_val.get("file_tags").and_then(Value::as_array) {
        for item in items {
            let Some(raw_path) = item
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let tags = item
                .get("tags")
                .map(read_finder_tags)
                .unwrap_or(FinderTags::NONE);
            if !tags.is_empty() {
                let resolved = read_path(raw_path, relative_to);
                file_tags.insert(path_key(&resolved), (resolved, tags));
            }
        }
    }

    Ok(WorkspaceDocument {
        folders,
        expanded,
        open_files,
        watches,
        run_target,
        terminal,
        solution_view,
        panel,
        solution,
        configuration,
        face,
        launch_profiles,
        file_tags,
    })
}

/// Serialize a workspace document into `.hex-workspace` HIDL text.
pub(crate) fn write_workspace_hidl(
    doc: &WorkspaceDocument,
    relative_to: Option<&Path>,
) -> io::Result<String> {
    let mut expanded_paths: Vec<&PathBuf> = doc.expanded.values().collect();
    expanded_paths.sort_by(|a, b| {
        a.to_string_lossy()
            .to_ascii_lowercase()
            .cmp(&b.to_string_lossy().to_ascii_lowercase())
    });

    let mut obj = HidlObject::new()
        .add(
            "folders",
            string_list(doc.folders.iter().map(|p| write_path(p, relative_to))),
        )
        .add(
            "expanded",
            string_list(
                expanded_paths
                    .into_iter()
                    .map(|p| write_path(p, relative_to)),
            ),
        )
        .add(
            "open",
            string_list(doc.open_files.iter().map(|p| write_path(p, relative_to))),
        );

    if !doc.watches.is_empty() {
        obj = obj.add("watches", string_list(doc.watches.iter().cloned()));
    }
    if let Some(target) = &doc.run_target {
        obj = obj.add("run_target", target.to_hidl(relative_to));
    }
    if let Some(terminal) = &doc.terminal {
        obj = obj.add("terminal", terminal.clone());
    }
    if let Some(view) = doc.solution_view {
        obj = obj.add("solution_view", view);
    }
    if let Some(panel) = doc.panel {
        obj = obj.add("panel", panel);
    }
    if let Some(solution) = &doc.solution {
        obj = obj.add("solution", write_path(solution, relative_to));
    }
    if !doc.configuration.is_empty() && doc.configuration != DEFAULT_CONFIGURATION {
        obj = obj.add("configuration", doc.configuration.as_str());
    }
    if let Some(face) = doc.face.as_deref().filter(|s| !s.is_empty()) {
        obj = obj.add("face", face);
    }

    if !doc.launch_profiles.is_empty() {
        let mut entries: Vec<(&PathBuf, &String)> = doc
            .launch_profiles
            .values()
            .map(|(p, profile)| (p, profile))
            .collect();
        entries.sort_by(|(a, _), (b, _)| {
            a.to_string_lossy()
                .to_ascii_lowercase()
                .cmp(&b.to_string_lossy().to_ascii_lowercase())
        });
        let objects: Vec<HidlObject> = entries
            .into_iter()
            .map(|(project, profile)| {
                HidlObject::new()
                    .add("project", write_path(project, relative_to))
                    .add("profile", profile.as_str())
            })
            .collect();
        obj = obj.add("launch_profiles", objects);
    }

    if !doc.file_tags.is_empty() {
        let mut entries: Vec<(&PathBuf, FinderTags)> = doc
            .file_tags
            .values()
            .filter(|(_, t)| !t.is_empty())
            .map(|(p, t)| (p, *t))
            .collect();
        entries.sort_by(|(a, _), (b, _)| {
            a.to_string_lossy()
                .to_ascii_lowercase()
                .cmp(&b.to_string_lossy().to_ascii_lowercase())
        });
        if !entries.is_empty() {
            let objects: Vec<HidlObject> = entries
                .into_iter()
                .map(|(path, tags)| {
                    HidlObject::new()
                        .add("path", write_path(path, relative_to))
                        .add(
                            "tags",
                            string_list(tags.names().into_iter().map(str::to_string)),
                        )
                })
                .collect();
            obj = obj.add("file_tags", objects);
        }
    }

    HidlDocument::new()
        .comment("A workspace of HexRS, the folders it has open. Open it with File, Open workspace.")
        .declare("workspace", obj, None)
        .write()
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))
}

/// Normalize a folder path consistently with `HexWorkspace.Add`.
pub(crate) fn normalize_folder(path: &Path) -> PathBuf {
    crate::workspace::paths::trim_trailing_sep(&full_path(path))
}

fn read_string_list<'a>(obj: &'a Value, key: &str) -> Vec<&'a str> {
    let Some(items) = obj.get(key).and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .collect()
}

fn read_finder_tags(value: &Value) -> FinderTags {
    match value {
        Value::Number(n) => FinderTags::from_bits((*n as i64) as u8),
        Value::Array(items) => {
            let mut mask = FinderTags::NONE;
            for item in items {
                if let Some(name) = item.as_str() {
                    if let Some(tag) = FinderTags::parse_name(name) {
                        mask = mask.union(tag);
                    }
                }
            }
            mask
        }
        Value::String(text) => FinderTags::parse_csv(text),
        _ => FinderTags::NONE,
    }
}

fn string_list(items: impl IntoIterator<Item = String>) -> Value {
    Value::Array(items.into_iter().map(Value::String).collect())
}
