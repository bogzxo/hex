//! Solution (`.sln`, `.slnx`), MSBuild project (`*.*proj`), and lightweight Cargo manifest reading.
//! Ported from `Hex.Core.Projects.DotnetSolutions`, `DotnetSolutionTree`, and `DotnetProjects`.

use std::collections::{BTreeSet, HashMap};
use std::{fs, io};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::workspace::paths::{
    file_name_str, file_stem_dotnet, full_path, has_ext, is_project_file, is_solution_file,
    may_pass, natural_cmp, path_key, paths_same, read_dir,
};
use crate::workspace::xml::{self, XmlElement};

const FOLDER_KIND_GUID: &str = "2150E333-8FDC-42A3-9474-1A3956D46DE8";
const CENTRAL_PACKAGES_FILE: &str = "Directory.Packages.props";
const IMPORTED_MSBUILD_FILES: [&str; 3] = [
    "Directory.Build.props",
    "Directory.Build.targets",
    "Directory.Packages.props",
];

/// A NuGet package reference taken by a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolutionPackage {
    pub name: String,
    pub version: String,
}

/// A project file entry (compile/content/none/etc.) reported by evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolutionProjectFile {
    pub path: PathBuf,
    pub display_path: String,
    pub item_types: String,
    pub linked: bool,
}

/// Metadata and dependencies read statically from a `.csproj`/`.fsproj`/`.vbproj` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolutionProject {
    pub path: PathBuf,
    pub name: String,
    pub folder: PathBuf,
    pub references: Vec<PathBuf>,
    pub packages: Vec<SolutionPackage>,
    pub files: Vec<SolutionProjectFile>,
    pub output_type: Option<String>,
    pub target_frameworks: Vec<String>,
    pub root_namespace: Option<String>,
    pub assembly_name: Option<String>,
    pub is_program: bool,
    pub is_tests: bool,
    pub is_sdk_style: bool,
    pub(crate) stamp: String,
}

/// A solution folder (Visual Studio virtual grouping) and its nested folders, projects, and solution items.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SolutionFolder {
    pub name: String,
    pub folders: Vec<SolutionFolder>,
    pub projects: Vec<SolutionProject>,
    pub files: Vec<PathBuf>,
}

impl SolutionFolder {
    pub fn iter_projects<'a>(&'a self, out: &mut Vec<&'a SolutionProject>) {
        for project in &self.projects {
            out.push(project);
        }
        for folder in &self.folders {
            folder.iter_projects(out);
        }
    }

    fn sort_recursive(&mut self) {
        self.folders.sort_by(|a, b| natural_cmp(&a.name, &b.name));
        self.projects.sort_by(|a, b| natural_cmp(&a.name, &b.name));
        self.files
            .sort_by(|a, b| natural_cmp(&file_name_str(a), &file_name_str(b)));
        for child in &mut self.folders {
            child.sort_recursive();
        }
    }
}

/// A `.sln` or `.slnx` solution tree read directly off disk without spawning the .NET SDK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolutionTree {
    pub path: PathBuf,
    pub name: String,
    pub folder: PathBuf,
    pub root: SolutionFolder,
    pub configurations: Vec<String>,
}

impl SolutionTree {
    /// Read a solution file, reusing projects from `before` whose file stamps have not changed.
    pub fn read(solution: &Path, before: Option<&SolutionTree>) -> io::Result<Self> {
        let full = full_path(solution);
        let text = fs::read_to_string(&full)?;
        let folder = full
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let name = file_stem_dotnet(&file_name_str(&full)).0.to_string();

        let mut known: HashMap<String, SolutionProject> = HashMap::new();
        if let Some(prev) = before {
            for project in prev.projects() {
                known
                    .entry(path_key(&project.path))
                    .or_insert_with(|| project.clone());
            }
        }
        let mut props_cache: HashMap<String, HashMap<String, String>> = HashMap::new();

        let mut tree = Self {
            path: full.clone(),
            name,
            folder,
            root: SolutionFolder::default(),
            configurations: Vec::new(),
        };

        let mut load_project = |proj_path: PathBuf| -> SolutionProject {
            let key = path_key(&proj_path);
            let current_stamp = stamp_of(&proj_path);
            if let Some(cached) = known.get(&key) {
                if cached.stamp == current_stamp {
                    return cached.clone();
                }
            }
            read_project_cached(&proj_path, &mut props_cache)
        };

        if has_ext(&full, ".slnx") {
            tree.read_slnx(&text, &mut load_project);
        } else {
            tree.read_sln(&text, &mut load_project);
        }

        if tree.configurations.is_empty() {
            tree.configurations.push("Debug".to_string());
            tree.configurations.push("Release".to_string());
        }
        tree.root.sort_recursive();
        Ok(tree)
    }

    /// Every project in the solution across all solution folders.
    pub fn projects(&self) -> Vec<&SolutionProject> {
        let mut out = Vec::new();
        self.root.iter_projects(&mut out);
        out
    }

    /// Find the startup project (program that is not a test project), preferring one named like the solution.
    pub fn startup_project(&self) -> Option<&SolutionProject> {
        let programs: Vec<&SolutionProject> = self
            .projects()
            .into_iter()
            .filter(|p| p.is_program && !p.is_tests)
            .collect();
        if programs.is_empty() {
            return None;
        }
        programs
            .iter()
            .copied()
            .find(|p| p.name.eq_ignore_ascii_case(&self.name))
            .or_else(|| programs.first().copied())
    }

    fn resolve(&self, raw: &str) -> Option<PathBuf> {
        if raw.is_empty() {
            return None;
        }
        let normalized = if cfg!(windows) {
            raw.replace('/', "\\")
        } else {
            raw.replace('\\', "/")
        };
        let full = full_path(&self.folder.join(normalized));
        full.is_file().then_some(full)
    }

    fn read_sln(&mut self, text: &str, load_project: &mut dyn FnMut(PathBuf) -> SolutionProject) {
        let mut folders: HashMap<String, SolutionFolder> = HashMap::new();
        let mut projects: HashMap<String, SolutionProject> = HashMap::new();
        let mut order: Vec<String> = Vec::new();

        let lines: Vec<&str> = text.lines().collect();
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i].trim_end_matches('\r');
            if let Some((kind_guid, name, path_str, entry_guid)) = parse_sln_project_line(line) {
                let key = entry_guid.to_ascii_lowercase();
                if kind_guid.eq_ignore_ascii_case(FOLDER_KIND_GUID) {
                    let mut folder = SolutionFolder {
                        name: name.to_string(),
                        ..SolutionFolder::default()
                    };
                    // Read SolutionItems section until EndProject.
                    let mut j = i + 1;
                    let mut in_items = false;
                    while j < lines.len() {
                        let inner = lines[j].trim();
                        if inner.starts_with("EndProject")
                            && !inner.starts_with("EndProjectSection")
                        {
                            break;
                        }
                        if inner.starts_with("ProjectSection(SolutionItems)") {
                            in_items = true;
                        } else if inner.starts_with("EndProjectSection") {
                            in_items = false;
                        } else if in_items {
                            if let Some((left, _)) = inner.split_once('=') {
                                if let Some(resolved) = self.resolve(left.trim()) {
                                    folder.files.push(resolved);
                                }
                            }
                        }
                        j += 1;
                    }
                    folders.insert(key.clone(), folder);
                    order.push(key);
                } else if let Some(resolved) = self.resolve(path_str) {
                    projects.insert(key.clone(), load_project(resolved));
                    order.push(key);
                }
            }
            i += 1;
        }

        let mut parents: HashMap<String, String> = HashMap::new();
        if let Some(nested) = sln_global_section(text, "NestedProjects") {
            for line in nested.lines() {
                if let Some((child, parent)) = parse_sln_nested_line(line) {
                    parents.insert(child.to_ascii_lowercase(), parent.to_ascii_lowercase());
                }
            }
        }

        // Build hierarchy bottom-up using temporary folder-child lists so we avoid aliasing issues.
        let mut child_folders: HashMap<String, Vec<String>> = HashMap::new();
        let mut root_folder_keys: Vec<String> = Vec::new();
        let mut folder_projects: HashMap<String, Vec<SolutionProject>> = HashMap::new();
        let mut root_projects: Vec<SolutionProject> = Vec::new();

        for guid in order {
            let parent_key = parents.get(&guid).filter(|p| folders.contains_key(*p));
            if folders.contains_key(&guid) {
                if let Some(pk) = parent_key {
                    child_folders.entry(pk.clone()).or_default().push(guid);
                } else {
                    root_folder_keys.push(guid);
                }
            } else if let Some(project) = projects.remove(&guid) {
                if let Some(pk) = parent_key {
                    folder_projects.entry(pk.clone()).or_default().push(project);
                } else {
                    root_projects.push(project);
                }
            }
        }

        fn assemble(
            guid: &str,
            folders: &mut HashMap<String, SolutionFolder>,
            child_folders: &HashMap<String, Vec<String>>,
            folder_projects: &mut HashMap<String, Vec<SolutionProject>>,
            visiting: &mut BTreeSet<String>,
        ) -> Option<SolutionFolder> {
            if !visiting.insert(guid.to_string()) {
                return None;
            }
            let mut folder = folders.remove(guid)?;
            if let Some(projs) = folder_projects.remove(guid) {
                folder.projects.extend(projs);
            }
            if let Some(children) = child_folders.get(guid) {
                for child_guid in children {
                    if let Some(child) = assemble(
                        child_guid,
                        folders,
                        child_folders,
                        folder_projects,
                        visiting,
                    ) {
                        folder.folders.push(child);
                    }
                }
            }
            visiting.remove(guid);
            Some(folder)
        }

        let mut visiting = BTreeSet::new();
        for guid in root_folder_keys {
            if let Some(folder) = assemble(
                &guid,
                &mut folders,
                &child_folders,
                &mut folder_projects,
                &mut visiting,
            ) {
                self.root.folders.push(folder);
            }
        }
        // Any disconnected cycle folders fall back to root rather than disappearing.
        let leftover: Vec<String> = folders.keys().cloned().collect();
        for guid in leftover {
            if let Some(folder) = assemble(
                &guid,
                &mut folders,
                &child_folders,
                &mut folder_projects,
                &mut visiting,
            ) {
                self.root.folders.push(folder);
            }
        }
        self.root.projects.extend(root_projects);

        if let Some(configs) = sln_global_section(text, "SolutionConfigurationPlatforms") {
            for line in configs.lines() {
                let trimmed = line.trim();
                if let Some((lhs, _)) = trimmed.split_once('=') {
                    if let Some((cfg, _)) = lhs.split_once('|') {
                        let cfg = cfg.trim();
                        if !cfg.is_empty()
                            && !self
                                .configurations
                                .iter()
                                .any(|c| c.eq_ignore_ascii_case(cfg))
                        {
                            self.configurations.push(cfg.to_string());
                        }
                    }
                }
            }
        }
    }

    fn read_slnx(&mut self, text: &str, load_project: &mut dyn FnMut(PathBuf) -> SolutionProject) {
        let Some(root) = xml::parse_root(text) else {
            return;
        };

        for child in &root.children {
            match child.name.as_str() {
                "Project" => {
                    if let Some(path) = child.attr("Path") {
                        if let Some(resolved) = self.resolve(path) {
                            self.root.projects.push(load_project(resolved));
                        }
                    }
                }
                "Folder" => {
                    if let Some(name) = child.attr("Name") {
                        let mut projects_to_add = Vec::new();
                        let mut files_to_add = Vec::new();
                        for item in &child.children {
                            let Some(path) = item.attr("Path") else {
                                continue;
                            };
                            let Some(resolved) = self.resolve(path) else {
                                continue;
                            };
                            if item.name == "Project" {
                                projects_to_add.push(load_project(resolved));
                            } else if item.name == "File" {
                                files_to_add.push(resolved);
                            }
                        }
                        let target = ensure_slnx_folder(&mut self.root, name);
                        target.projects.extend(projects_to_add);
                        target.files.extend(files_to_add);
                    }
                }
                "Configurations" => {
                    for cfg in &child.children {
                        if cfg.name == "BuildType" {
                            if let Some(name) = cfg.attr("Name") {
                                if !name.is_empty()
                                    && !self
                                        .configurations
                                        .iter()
                                        .any(|c| c.eq_ignore_ascii_case(name))
                                {
                                    self.configurations.push(name.to_string());
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn ensure_slnx_folder<'a>(root: &'a mut SolutionFolder, path: &str) -> &'a mut SolutionFolder {
    let mut current = root;
    for part in path.split('/').filter(|s| !s.is_empty()) {
        let existing_idx = current
            .folders
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(part));
        let idx = match existing_idx {
            Some(i) => i,
            None => {
                current.folders.push(SolutionFolder {
                    name: part.to_string(),
                    ..SolutionFolder::default()
                });
                current.folders.len() - 1
            }
        };
        current = &mut current.folders[idx];
    }
    current
}

/// Parse `Project("{kind}") = "Name", "Path", "{guid}"` without allocating regex engines.
fn parse_sln_project_line(line: &str) -> Option<(&str, &str, &str, &str)> {
    let rest = line.strip_prefix("Project(\"{")?;
    let (kind_guid, rest) = rest.split_once("}\")")?;
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let (name, rest) = parse_quoted(rest)?;
    let rest = rest.trim_start().strip_prefix(',')?.trim_start();
    let (path, rest) = parse_quoted(rest)?;
    let rest = rest.trim_start().strip_prefix(',')?.trim_start();
    let (guid_raw, _) = parse_quoted(rest)?;
    let guid = guid_raw.strip_prefix('{')?.strip_suffix('}')?;
    Some((kind_guid, name, path, guid))
}

fn parse_quoted(input: &str) -> Option<(&str, &str)> {
    let rest = input.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some((&rest[..end], &rest[end + 1..]))
}

fn parse_sln_nested_line(line: &str) -> Option<(&str, &str)> {
    let (left, right) = line.split_once('=')?;
    let child = left.trim().strip_prefix('{')?.strip_suffix('}')?;
    let parent = right.trim().strip_prefix('{')?.strip_suffix('}')?;
    Some((child, parent))
}

fn sln_global_section<'a>(text: &'a str, section_name: &str) -> Option<&'a str> {
    let needle = format!("GlobalSection({section_name})");
    let start = text.find(&needle)?;
    let after_header = text[start..].find('\n').map(|o| start + o + 1)?;
    let end_rel = text[after_header..].find("EndGlobalSection")?;
    Some(&text[after_header..after_header + end_rel])
}

/// Read an MSBuild project file statically without invoking `dotnet`.
pub fn read_project(project: &Path) -> SolutionProject {
    let mut cache = HashMap::new();
    read_project_cached(project, &mut cache)
}

fn read_project_cached(
    project: &Path,
    props_cache: &mut HashMap<String, HashMap<String, String>>,
) -> SolutionProject {
    let full = full_path(project);
    let name = file_stem_dotnet(&file_name_str(&full)).0.to_string();
    let folder = full
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let stamp = stamp_of(&full);

    let Ok(text) = fs::read_to_string(&full) else {
        return SolutionProject {
            path: full,
            name,
            folder,
            references: Vec::new(),
            packages: Vec::new(),
            files: Vec::new(),
            output_type: None,
            target_frameworks: Vec::new(),
            root_namespace: None,
            assembly_name: None,
            is_program: false,
            is_tests: false,
            is_sdk_style: false,
            stamp,
        };
    };

    let Some(root) = xml::parse_root(&text) else {
        return SolutionProject {
            path: full,
            name,
            folder,
            references: Vec::new(),
            packages: Vec::new(),
            files: Vec::new(),
            output_type: None,
            target_frameworks: Vec::new(),
            root_namespace: None,
            assembly_name: None,
            is_program: false,
            is_tests: false,
            is_sdk_style: false,
            stamp,
        };
    };

    let is_sdk_style = root.name.eq_ignore_ascii_case("Project")
        && (root.attr("Sdk").is_some()
            || root.child("Sdk").is_some()
            || root
                .children
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case("Import") && c.attr("Sdk").is_some()));

    let mut output_type: Option<String> = None;
    let mut target_framework: Option<String> = None;
    let mut target_frameworks_raw: Option<String> = None;
    let mut is_test_project = false;
    let mut root_namespace: Option<String> = None;
    let mut assembly_name: Option<String> = None;
    let mut references: Vec<PathBuf> = Vec::new();
    let mut ref_keys: BTreeSet<String> = BTreeSet::new();
    let mut packages: Vec<SolutionPackage> = Vec::new();
    let mut central_versions: Option<HashMap<String, String>> = None;
    let mut has_test_sdk = false;

    for group in &root.children {
        if group.name.eq_ignore_ascii_case("PropertyGroup") {
            for prop in &group.children {
                let value = prop.inner_text(&text).trim().to_string();
                if value.is_empty() {
                    continue;
                }
                if prop.name.eq_ignore_ascii_case("OutputType") {
                    output_type = Some(value);
                } else if prop.name.eq_ignore_ascii_case("TargetFramework") {
                    target_framework = Some(value);
                } else if prop.name.eq_ignore_ascii_case("TargetFrameworks") {
                    target_frameworks_raw = Some(value);
                } else if prop.name.eq_ignore_ascii_case("IsTestProject") {
                    is_test_project = value.eq_ignore_ascii_case("true");
                } else if prop.name.eq_ignore_ascii_case("RootNamespace") {
                    root_namespace = Some(value);
                } else if prop.name.eq_ignore_ascii_case("AssemblyName") {
                    assembly_name = Some(value);
                }
            }
        } else if group.name.eq_ignore_ascii_case("ItemGroup") {
            for item in &group.children {
                let Some(include) = item.attr("Include").filter(|s| !s.is_empty()) else {
                    continue;
                };
                if item.name.eq_ignore_ascii_case("ProjectReference") {
                    if include.contains("$(") {
                        continue;
                    }
                    let norm = if cfg!(windows) {
                        include.replace('/', "\\")
                    } else {
                        include.replace('\\', "/")
                    };
                    let ref_path = full_path(&folder.join(norm));
                    let key = path_key(&ref_path);
                    if ref_keys.insert(key) {
                        references.push(ref_path);
                    }
                } else if item.name.eq_ignore_ascii_case("PackageReference") {
                    if include.eq_ignore_ascii_case("Microsoft.NET.Test.Sdk") {
                        has_test_sdk = true;
                    }
                    let version = item
                        .attr("VersionOverride")
                        .filter(|v| !v.is_empty())
                        .or_else(|| item.attr("Version").filter(|v| !v.is_empty()))
                        .map(str::to_string)
                        .or_else(|| {
                            item.child("Version")
                                .map(|el| el.inner_text(&text).trim().to_string())
                                .filter(|v| !v.is_empty())
                        })
                        .or_else(|| {
                            let central = central_versions
                                .get_or_insert_with(|| load_central_versions(&folder, props_cache));
                            central.get(&include.to_ascii_lowercase()).cloned()
                        })
                        .unwrap_or_default();
                    packages.push(SolutionPackage {
                        name: include.to_string(),
                        version,
                    });
                }
            }
        }
    }

    packages.sort_by(|a, b| natural_cmp(&a.name, &b.name));

    let mut target_frameworks = Vec::new();
    if let Some(tf) = target_framework {
        target_frameworks.push(tf);
    }
    if let Some(tfs) = target_frameworks_raw {
        for part in tfs.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if !target_frameworks
                .iter()
                .any(|t| t.eq_ignore_ascii_case(part))
            {
                target_frameworks.push(part.to_string());
            }
        }
    }

    let is_program = output_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("Exe") || t.eq_ignore_ascii_case("WinExe"));

    SolutionProject {
        path: full,
        name,
        folder,
        references,
        packages,
        files: Vec::new(),
        output_type,
        target_frameworks,
        root_namespace,
        assembly_name,
        is_program,
        is_tests: is_test_project || has_test_sdk,
        is_sdk_style,
        stamp,
    }
}

fn load_central_versions(
    folder: &Path,
    cache: &mut HashMap<String, HashMap<String, String>>,
) -> HashMap<String, String> {
    let Some(file) = nearest_file(folder, CENTRAL_PACKAGES_FILE) else {
        return HashMap::new();
    };
    let key = path_key(&file);
    if let Some(existing) = cache.get(&key) {
        return existing.clone();
    }

    let mut versions = HashMap::new();
    if let Ok(text) = fs::read_to_string(&file) {
        if let Some(root) = xml::parse_root(&text) {
            for group in &root.children {
                if !group.name.eq_ignore_ascii_case("ItemGroup") {
                    continue;
                }
                for item in &group.children {
                    if item.name.eq_ignore_ascii_case("PackageVersion") {
                        if let (Some(name), Some(version)) =
                            (item.attr("Include"), item.attr("Version"))
                        {
                            versions.insert(name.to_ascii_lowercase(), version.to_string());
                        }
                    }
                }
            }
        }
    }

    cache.insert(key, versions.clone());
    versions
}

fn nearest_file(folder: &Path, file_name: &str) -> Option<PathBuf> {
    let mut at = Some(full_path(folder));
    while let Some(dir) = at {
        let candidate = dir.join(file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
        at = dir.parent().map(Path::to_path_buf);
    }
    None
}

/// Timestamp stamp of a project file and its ancestor MSBuild props/targets imports.
pub(crate) fn stamp_of(project: &Path) -> String {
    let full = full_path(project);
    let mut stamp = mtime_nanos(&full).to_string();
    let mut at = full.parent().map(Path::to_path_buf);
    while let Some(dir) = at {
        for name in IMPORTED_MSBUILD_FILES {
            let file = dir.join(name);
            if file.is_file() {
                stamp.push('|');
                stamp.push_str(&file.to_string_lossy());
                stamp.push('@');
                stamp.push_str(&mtime_nanos(&file).to_string());
            }
        }
        at = dir.parent().map(Path::to_path_buf);
    }
    stamp
}

fn mtime_nanos(path: &Path) -> u128 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// True when `path` is a file that affects a solution tree (`.sln`, `.slnx`, `*.*proj`, `.props`, `.targets`).
pub fn solution_matters(path: &Path) -> bool {
    is_solution_file(path)
        || is_project_file(path)
        || has_ext(path, ".props")
        || has_ext(path, ".targets")
}

/// True when a project file is SDK-style (`<Project Sdk="...">`, `<Sdk>`, or `<Import Sdk="...">`).
pub fn is_sdk_project(path: &Path) -> bool {
    if !is_project_file(path) {
        return false;
    }
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let Some(root) = xml::parse_root(&text) else {
        return false;
    };
    root.name.eq_ignore_ascii_case("Project")
        && (root.attr("Sdk").is_some()
            || root.child("Sdk").is_some()
            || root
                .children
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case("Import") && c.attr("Sdk").is_some()))
}

/// Return all project paths listed in a `.sln` or `.slnx` file that exist on disk.
pub fn projects_in(solution: &Path) -> Vec<PathBuf> {
    let full = full_path(solution);
    let folder = full
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let Ok(text) = fs::read_to_string(&full) else {
        return Vec::new();
    };

    let mut raw_paths = Vec::new();
    if has_ext(&full, ".slnx") {
        if let Some(root) = xml::parse_root(&text) {
            collect_slnx_projects(&root, &mut raw_paths);
        }
    } else {
        for line in text.lines() {
            if let Some((_, _, path_str, _)) = parse_sln_project_line(line.trim_end_matches('\r')) {
                if is_project_file(Path::new(path_str)) {
                    raw_paths.push(path_str.to_string());
                }
            }
        }
    }

    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for raw in raw_paths {
        let norm = if cfg!(windows) {
            raw.replace('/', "\\")
        } else {
            raw.replace('\\', "/")
        };
        let resolved = full_path(&folder.join(norm));
        if resolved.is_file() && seen.insert(path_key(&resolved)) {
            out.push(resolved);
        }
    }
    out
}

fn collect_slnx_projects(element: &XmlElement, out: &mut Vec<String>) {
    for child in &element.children {
        if child.name == "Project" {
            if let Some(path) = child.attr("Path") {
                out.push(path.to_string());
            }
        }
        collect_slnx_projects(child, out);
    }
}

/// Discover solutions at the top level of the given folders (`.slnx` supersedes `.sln` of the same name).
///
/// Fails if one of them can't be read just now.
pub fn solutions_in(folders: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for folder in folders {
        let entries = match read_dir(folder) {
            Ok(entries) => entries,
            Err(why) if may_pass(&why) => return Err(why),
            Err(_) => continue,
        };
        let mut here: Vec<PathBuf> = entries
            .flatten()
            .map(|e| full_path(&e.path()))
            .filter(|p| p.is_file() && is_solution_file(p))
            .collect();
        here.sort_by(|a, b| natural_cmp(&file_name_str(a), &file_name_str(b)));

        for solution in &here {
            if has_ext(solution, ".sln") {
                let mut slnx_name = solution.as_os_str().to_os_string();
                slnx_name.push("x");
                let slnx_path = PathBuf::from(slnx_name);
                if here.iter().any(|p| paths_same(p, &slnx_path)) {
                    continue;
                }
            }
            found.push(solution.clone());
        }
    }
    Ok(found)
}

/// Return the sole top-level solution across `folders`, or `None` for zero or multiple.
pub fn only_solution_in(folders: &[PathBuf]) -> io::Result<Option<PathBuf>> {
    let found = solutions_in(folders)?;
    Ok(if found.len() == 1 { found.into_iter().next() } else { None })
}

/// Find the default build target in a folder (`.slnx` > `.sln` > SDK `*.*proj` > 2 levels down).
/// Matches C# `DotnetSolutions.BuildTargetIn`.
pub fn build_target_in(folder: &Path) -> Option<PathBuf> {
    let full = full_path(folder);
    let name = file_name_str(&full);
    let Ok(entries) = fs::read_dir(&full) else {
        return None;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| full_path(&e.path()))
        .filter(|p| p.is_file())
        .collect();
    files.sort_by(|a, b| natural_cmp(&file_name_str(a), &file_name_str(b)));

    for ext in [".slnx", ".sln"] {
        let solutions: Vec<&PathBuf> = files
            .iter()
            .filter(|p| has_ext(p, ext) && !projects_in(p).is_empty())
            .collect();
        if !solutions.is_empty() {
            return solutions
                .iter()
                .copied()
                .find(|s| {
                    file_stem_dotnet(&file_name_str(s))
                        .0
                        .eq_ignore_ascii_case(&name)
                })
                .or_else(|| solutions.first().copied())
                .cloned();
        }
    }

    if let Some(proj) = files.iter().find(|p| is_sdk_project(p)) {
        return Some(proj.clone());
    }

    projects_under(&full, 2).into_iter().next()
}

/// Return SDK-style projects under `folder` up to `depth` levels down, skipping `bin`, `obj`, `node_modules`, and dotfiles.
pub fn projects_under(folder: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_projects_under(folder, depth, &mut out);
    out
}

fn collect_projects_under(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let path = full_path(&entry.path());
        if path.is_dir() {
            let name = file_name_str(&path);
            if matches!(name.as_str(), "bin" | "obj" | "node_modules") || name.starts_with('.') {
                continue;
            }
            dirs.push(path);
        }
    }
    dirs.sort_by(|a, b| natural_cmp(&file_name_str(a), &file_name_str(b)));

    for sub in dirs {
        if let Ok(files) = fs::read_dir(&sub) {
            let mut projs: Vec<PathBuf> = files
                .flatten()
                .map(|e| full_path(&e.path()))
                .filter(|p| p.is_file() && is_sdk_project(p))
                .collect();
            projs.sort_by(|a, b| natural_cmp(&file_name_str(a), &file_name_str(b)));
            out.extend(projs);
        }
        collect_projects_under(&sub, depth - 1, out);
    }
}

/// Nearest SDK-style MSBuild project enclosing `path`.
pub fn project_of(path: &Path) -> Option<PathBuf> {
    let full = full_path(path);
    let start = if full.is_dir() {
        Some(full)
    } else {
        full.parent().map(Path::to_path_buf)
    };
    let mut at = start;
    while let Some(dir) = at {
        if let Ok(entries) = fs::read_dir(&dir) {
            let mut projs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| full_path(&e.path()))
                .filter(|p| p.is_file() && is_sdk_project(p))
                .collect();
            projs.sort_by(|a, b| natural_cmp(&file_name_str(a), &file_name_str(b)));
            if let Some(found) = projs.into_iter().next() {
                return Some(found);
            }
        }
        at = dir.parent().map(Path::to_path_buf);
    }
    None
}

/// Lightweight metadata extracted from a `Cargo.toml` for Rust workspace/crate folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CargoPackageInfo {
    pub manifest_path: PathBuf,
    pub package_name: Option<String>,
    pub edition: Option<String>,
    pub workspace_members: Vec<String>,
    pub dependencies: Vec<String>,
}

/// Parse lightweight metadata (`[package]`, `[workspace].members`, `[dependencies]` keys) from `Cargo.toml`.
pub fn read_cargo_manifest(path: &Path) -> io::Result<CargoPackageInfo> {
    let text = fs::read_to_string(path)?;
    let mut section = String::new();
    let mut package_name = None;
    let mut edition = None;
    let mut workspace_members = Vec::new();
    let mut dependencies = Vec::new();
    let mut in_members = false;

    for raw_line in text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = header.trim().to_string();
            in_members = false;
            continue;
        }
        if in_members {
            for quoted in extract_toml_strings(line) {
                workspace_members.push(quoted);
            }
            if line.contains(']') {
                in_members = false;
            }
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();

        match section.as_str() {
            "package" => {
                if key == "name" {
                    package_name = extract_toml_strings(val).into_iter().next();
                } else if key == "edition" {
                    edition = extract_toml_strings(val).into_iter().next();
                }
            }
            "workspace" if key == "members" => {
                for quoted in extract_toml_strings(val) {
                    workspace_members.push(quoted);
                }
                if val.contains('[') && !val.contains(']') {
                    in_members = true;
                }
            }
            "dependencies" | "dev-dependencies" | "build-dependencies" => {
                if !key.is_empty() && !dependencies.iter().any(|d| d == key) {
                    dependencies.push(key.to_string());
                }
            }
            _ => {}
        }
    }

    dependencies.sort_by(|a, b| natural_cmp(a, b));

    Ok(CargoPackageInfo {
        manifest_path: full_path(path),
        package_name,
        edition,
        workspace_members,
        dependencies,
    })
}

fn strip_toml_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (idx, ch) in line.char_indices() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch == '#' {
            return &line[..idx];
        }
    }
    line
}

fn extract_toml_strings(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '"' || chars[i] == '\'' {
            let q = chars[i];
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != q {
                if chars[i] == '\\' && q == '"' && i + 1 < chars.len() {
                    i += 1;
                }
                s.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                out.push(s);
            }
        }
        i += 1;
    }
    out
}
