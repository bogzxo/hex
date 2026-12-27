//! Explorer navigation tree for both folder view and solution view.
//! Includes compact single-child folder chains, companion file nesting,
//! natural sorting, filtering, expansion, and single/multi/range selection.
//! Ported from `Hex.Dawn.HexExplorer.Files` and `Hex.Core.Projects.DotnetSolutionTree`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use crate::workspace::filter::Visibility;
use crate::workspace::ops::is_leftover;
use crate::workspace::paths::{
    file_name_str, folder_name, full_path, natural_cmp, path_key, paths_same,
};
use crate::workspace::solution::{SolutionFolder, SolutionProject, SolutionTree};
use crate::workspace::tags::FinderTags;

const DEFAULT_COMPACT_DEPTH: usize = 8;

/// Which hierarchy the explorer sidebar renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ExplorerViewMode {
    #[default]
    Folders,
    Solution,
}

/// Semantic kind of a row in the explorer tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeKind {
    WorkspaceRoot,
    Directory,
    File,
    NestedFile,
    SolutionRoot,
    SolutionFolder,
    SolutionProject,
    SolutionItem,
    ProjectDependencies,
    ProjectReferencesGroup,
    ProjectPackagesGroup,
    ProjectReference,
    PackageReference,
}

impl NodeKind {
    pub const fn is_folder(self) -> bool {
        matches!(
            self,
            Self::WorkspaceRoot
                | Self::Directory
                | Self::SolutionRoot
                | Self::SolutionFolder
                | Self::SolutionProject
                | Self::ProjectDependencies
                | Self::ProjectReferencesGroup
                | Self::ProjectPackagesGroup
        )
    }

    pub const fn is_file(self) -> bool {
        matches!(self, Self::File | Self::NestedFile | Self::SolutionItem)
    }

    pub const fn is_root(self) -> bool {
        matches!(self, Self::WorkspaceRoot | Self::SolutionRoot)
    }
}

/// Flattened visible row returned by [`crate::workspace::Workspace::visible_rows`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    /// Stable expansion/selection key (real filesystem path for files/dirs,
    /// synthetic `sln:...` key for virtual solution nodes).
    pub key: String,
    /// Real filesystem path when backed by disk; `None` for virtual nodes.
    pub path: Option<PathBuf>,
    /// Display label (may include compact chain like `src / main / rs`).
    pub label: String,
    /// Indentation depth (0 = top-level root).
    pub depth: usize,
    pub kind: NodeKind,
    pub is_expanded: bool,
    pub is_selected: bool,
    pub is_root: bool,
    pub is_cut: bool,
    pub is_leftover: bool,
    pub has_children: bool,
    pub tags: FinderTags,
    /// Optional secondary badge text (e.g. package version or target framework).
    pub detail: Option<String>,
    /// How much is in a folder that is folded.
    pub count: Option<usize>,
}

/// Companion / generated file grouping result matching `HexExplorer.NestedFileGroup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NestedFileGroup {
    pub parent: PathBuf,
    pub children: Vec<PathBuf>,
}

const STEM_NESTING_RULES: &[(&str, &[&str])] = &[
    (".designer.cs", &[".cs"]),
    (".g.cs", &[".cs"]),
    (".g.i.cs", &[".cs"]),
    (".generated.cs", &[".cs"]),
    (".xaml.cs", &[".xaml"]),
    (".axaml.cs", &[".axaml"]),
    (".razor.cs", &[".razor"]),
    (".razor.css", &[".razor"]),
    (".d.ts.map", &[".d.ts", ".ts", ".tsx"]),
    (".d.ts", &[".ts", ".tsx", ".js"]),
    (".js.map", &[".js", ".ts", ".tsx"]),
    (".min.js.map", &[".min.js", ".js"]),
    (".min.js", &[".js"]),
    (".ts.map", &[".ts", ".tsx"]),
    (".css.map", &[".css", ".scss"]),
    (".min.css.map", &[".min.css", ".css"]),
    (".min.css", &[".css"]),
    (".pb.cs", &[".proto"]),
    (".pb.go", &[".proto"]),
    (".pb.h", &[".proto"]),
    (".pb.cc", &[".proto"]),
    (".hor.bak", &[".hor"]),
    (".hor.orig", &[".hor"]),
    (".csproj.user", &[".csproj"]),
];

const EXACT_NESTING_RULES: &[(&str, &[&str])] = &[
    (
        "package.json",
        &[
            "package-lock.json",
            "yarn.lock",
            "pnpm-lock.yaml",
            "bun.lock",
            "bun.lockb",
            ".npmrc",
            "tsconfig.tsbuildinfo",
        ],
    ),
    ("Cargo.toml", &["Cargo.lock"]),
    ("go.mod", &["go.sum"]),
    ("pyproject.toml", &["poetry.lock", "uv.lock", "pdm.lock"]),
];

/// Group companion/generated files under their parent file in the same folder.
/// Ported from `HexExplorer.GroupNestedFiles`.
pub(crate) fn group_nested_files(files: &[PathBuf], enabled: bool) -> Vec<NestedFileGroup> {
    if !enabled || files.len() <= 1 {
        return files
            .iter()
            .map(|f| NestedFileGroup {
                parent: f.clone(),
                children: Vec::new(),
            })
            .collect();
    }

    let mut by_name: HashMap<String, &PathBuf> = HashMap::with_capacity(files.len());
    for file in files {
        by_name
            .entry(file_name_str(file).to_ascii_lowercase())
            .or_insert(file);
    }

    let mut children_of: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut nested_set: BTreeSet<String> = BTreeSet::new();

    for file in files {
        let name = file_name_str(file);
        let Some(parent) = find_nesting_parent(&name, &by_name) else {
            continue;
        };
        if paths_same(parent, file) {
            continue;
        }
        nested_set.insert(path_key(file));
        children_of
            .entry(path_key(parent))
            .or_default()
            .push(file.clone());
    }

    let mut groups = Vec::with_capacity(files.len() - nested_set.len());
    for file in files {
        let key = path_key(file);
        if nested_set.contains(&key) {
            continue;
        }
        let children = children_of.remove(&key).unwrap_or_default();
        groups.push(NestedFileGroup {
            parent: file.clone(),
            children,
        });
    }
    groups
}

fn find_nesting_parent<'a>(
    file_name: &str,
    by_name: &HashMap<String, &'a PathBuf>,
) -> Option<&'a PathBuf> {
    let lower = file_name.to_ascii_lowercase();

    for (parent_name, child_names) in EXACT_NESTING_RULES {
        if child_names.iter().any(|c| c.eq_ignore_ascii_case(&lower)) {
            if let Some(parent) = by_name.get(&parent_name.to_ascii_lowercase()) {
                return Some(*parent);
            }
        }
    }

    for (child_suffix, parent_exts) in STEM_NESTING_RULES {
        if lower.len() > child_suffix.len() && lower.ends_with(child_suffix) {
            let stem = &lower[..lower.len() - child_suffix.len()];
            for ext in *parent_exts {
                let candidate = format!("{stem}{ext}");
                if let Some(parent) = by_name.get(&candidate) {
                    return Some(*parent);
                }
            }
        }
    }

    if lower.len() > 3 && lower.ends_with(".js") {
        let stem = &lower[..lower.len() - 3];
        if let Some(p) = by_name.get(&format!("{stem}.ts")) {
            return Some(*p);
        }
        if let Some(p) = by_name.get(&format!("{stem}.tsx")) {
            return Some(*p);
        }
    } else if lower.len() > 4 && lower.ends_with(".css") {
        let stem = &lower[..lower.len() - 4];
        if let Some(p) = by_name.get(&format!("{stem}.scss")) {
            return Some(*p);
        }
    }

    None
}

/// Parameters borrowed from `Workspace` while building tree rows.
pub(crate) struct TreeBuildContext<'a> {
    pub folders: &'a [PathBuf],
    pub solution: Option<&'a SolutionTree>,
    pub view_mode: ExplorerViewMode,
    pub expanded_paths: &'a BTreeMap<String, PathBuf>,
    pub expanded_virtual: &'a BTreeSet<String>,
    pub selected: &'a BTreeSet<String>,
    pub file_tags: &'a BTreeMap<String, (PathBuf, FinderTags)>,
    pub entries: Visibility<'a>,
    pub compact_folders: bool,
    pub file_nesting: bool,
    pub filter: &'a str,
    pub is_cut: &'a dyn Fn(&Path) -> bool,
}

/// Rebuild the flattened visible row list for the explorer.
pub(crate) fn build_visible_rows(ctx: &TreeBuildContext<'_>) -> Vec<TreeRow> {
    let filter_lower = ctx.filter.trim().to_ascii_lowercase();
    let mut rows = Vec::new();

    match ctx.view_mode {
        ExplorerViewMode::Solution => {
            if let Some(sln) = ctx.solution {
                build_solution_rows(sln, ctx, &filter_lower, &mut rows);
                return rows;
            }
            build_folder_rows(ctx, &filter_lower, &mut rows);
        }
        ExplorerViewMode::Folders => {
            build_folder_rows(ctx, &filter_lower, &mut rows);
        }
    }

    rows
}

fn build_folder_rows(ctx: &TreeBuildContext<'_>, filter_lower: &str, out: &mut Vec<TreeRow>) {
    // A row for the only folder would say what the title of the window says, and push everything else to the right.
    if let [only] = ctx.folders {
        collect_dir_children(only, 0, ctx, filter_lower, None, out);
        return;
    }
    for root in ctx.folders {
        let key = path_key(root);
        let is_expanded = !filter_lower.is_empty() || ctx.expanded_paths.contains_key(&key);
        let tags = tags_for(ctx, &key);
        let is_selected = ctx.selected.contains(&key);
        let label = folder_name(root);

        let mut children = Vec::new();
        if is_expanded {
            collect_dir_children(root, 1, ctx, filter_lower, None, &mut children);
        }
        let has_children = if is_expanded {
            !children.is_empty()
        } else {
            dir_has_visible_entries(root, ctx)
        };

        out.push(TreeRow {
            key,
            path: Some(root.clone()),
            label,
            depth: 0,
            kind: NodeKind::WorkspaceRoot,
            is_expanded,
            is_selected,
            is_root: true,
            is_cut: false,
            is_leftover: false,
            has_children,
            tags,
            detail: None,
            count: None,
        });
        out.extend(children);
    }
}

/// `own` is set only for the top level of a project's own folder in the Solution view: like
/// Solution Explorer (C# `DawnScene.SideTree`), that listing leaves out `bin`, `obj` and the
/// project file itself. The Folders view and everything deeper show them, and `files.exclude`
/// still applies to both.
fn collect_dir_children(
    dir: &Path,
    depth: usize,
    ctx: &TreeBuildContext<'_>,
    filter_lower: &str,
    own: Option<&SolutionProject>,
    out: &mut Vec<TreeRow>,
) {
    let (mut dirs, mut files) = read_visible_entries(dir, ctx);
    if let Some(project) = own {
        dirs.retain(|d| !matches!(file_name_str(d).as_str(), "bin" | "obj"));
        files.retain(|f| !paths_same(f, &project.path));
    }
    dirs.sort_by(|a, b| natural_cmp(&file_name_str(a), &file_name_str(b)));
    files.sort_by(|a, b| natural_cmp(&file_name_str(a), &file_name_str(b)));

    for sub in dirs {
        let (target_dir, label, known_count) =
            if ctx.compact_folders && filter_lower.is_empty() {
                compact_folder_chain(&sub, ctx, DEFAULT_COMPACT_DEPTH)
            } else {
                (sub.clone(), file_name_str(&sub), None)
            };

        let key = path_key(&target_dir);
        let expanded = !filter_lower.is_empty() || ctx.expanded_paths.contains_key(&key);
        let label_matches =
            filter_lower.is_empty() || label.to_ascii_lowercase().contains(filter_lower);

        let mut child_rows = Vec::new();
        if expanded && known_count != Some(0) {
            collect_dir_children(
                &target_dir,
                depth + 1,
                ctx,
                filter_lower,
                None,
                &mut child_rows,
            );
        }

        if !filter_lower.is_empty() && !label_matches && child_rows.is_empty() {
            continue;
        }

        let count = known_count.unwrap_or_else(|| count_visible_entries(&target_dir, ctx));
        let has_children = if expanded { !child_rows.is_empty() } else { count > 0 };

        out.push(TreeRow {
            key: key.clone(),
            path: Some(target_dir.clone()),
            label,
            depth,
            kind: NodeKind::Directory,
            is_expanded: expanded && has_children,
            is_selected: ctx.selected.contains(&key),
            is_root: false,
            is_cut: (ctx.is_cut)(&target_dir),
            is_leftover: false,
            has_children,
            tags: tags_for(ctx, &key),
            detail: None,
            count: (!expanded).then_some(count),
        });
        out.extend(child_rows);
    }

    let groups = group_nested_files(&files, ctx.file_nesting && filter_lower.is_empty());
    for group in groups {
        let parent_key = path_key(&group.parent);
        let parent_label = file_name_str(&group.parent);
        if !filter_lower.is_empty() && !parent_label.to_ascii_lowercase().contains(filter_lower) {
            continue;
        }

        let has_nested = !group.children.is_empty();
        let expanded = has_nested && ctx.expanded_paths.contains_key(&parent_key);

        out.push(TreeRow {
            key: parent_key.clone(),
            path: Some(group.parent.clone()),
            label: parent_label,
            depth,
            kind: NodeKind::File,
            is_expanded: expanded,
            is_selected: ctx.selected.contains(&parent_key),
            is_root: false,
            is_cut: (ctx.is_cut)(&group.parent),
            is_leftover: is_leftover(&group.parent),
            has_children: has_nested,
            tags: tags_for(ctx, &parent_key),
            detail: None,
            count: None,
        });

        if expanded {
            for child in group.children {
                let child_key = path_key(&child);
                out.push(TreeRow {
                    key: child_key.clone(),
                    path: Some(child.clone()),
                    label: file_name_str(&child),
                    depth: depth + 1,
                    kind: NodeKind::NestedFile,
                    is_expanded: false,
                    is_selected: ctx.selected.contains(&child_key),
                    is_root: false,
                    is_cut: (ctx.is_cut)(&child),
                    is_leftover: is_leftover(&child),
                    has_children: false,
                    tags: tags_for(ctx, &child_key),
                    detail: None,
                    count: None,
                });
            }
        }
    }
}

/// Collapse single-child directory chains (`src/main/rs` -> `src / main / rs`).
/// Also reports how many visible entries the terminal directory has, if that is known already, so callers
/// avoid a redundant second `fs::read_dir` syscall on unexpanded folders.
/// Ported from `HexExplorer.CompactFolderChain`.
fn compact_folder_chain(
    start: &Path,
    ctx: &TreeBuildContext<'_>,
    max_depth: usize,
) -> (PathBuf, String, Option<usize>) {
    let mut current = start.to_path_buf();
    let mut label = file_name_str(&current);
    let mut known_count = None;

    for _ in 0..max_depth {
        let (dirs, files) = read_visible_entries(&current, ctx);
        if !files.is_empty() || dirs.len() != 1 {
            known_count = Some(files.len() + dirs.len());
            break;
        }
        known_count = None;
        let next = &dirs[0];
        let next_name = file_name_str(next);
        label.push_str(" / ");
        label.push_str(&next_name);
        current = next.clone();
    }

    (current, label, known_count)
}

fn read_visible_entries(dir: &Path, ctx: &TreeBuildContext<'_>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return (dirs, files);
    };

    for entry in entries.flatten() {
        let path = full_path(&entry.path());
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if ctx.entries.hidden(&path, file_type.is_dir()) {
            continue;
        }
        if file_type.is_dir() {
            dirs.push(path);
        } else if file_type.is_file() || file_type.is_symlink() {
            files.push(path);
        }
    }

    (dirs, files)
}

fn count_visible_entries(dir: &Path, ctx: &TreeBuildContext<'_>) -> usize {
    let (dirs, files) = read_visible_entries(dir, ctx);
    dirs.len() + files.len()
}

fn dir_has_visible_entries(dir: &Path, ctx: &TreeBuildContext<'_>) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if !ctx.entries.hidden(&full_path(&entry.path()), is_dir) {
            return true;
        }
    }
    false
}

fn build_solution_rows(
    sln: &SolutionTree,
    ctx: &TreeBuildContext<'_>,
    filter_lower: &str,
    out: &mut Vec<TreeRow>,
) {
    let root_key = format!("sln:root:{}", path_key(&sln.path));
    let expanded = !filter_lower.is_empty()
        || ctx.expanded_virtual.contains(&root_key)
        || ctx.expanded_paths.contains_key(&path_key(&sln.path));

    let count = sln.projects().len();
    let detail = Some(if count == 1 {
        "1 project".to_string()
    } else {
        format!("{count} projects")
    });

    out.push(TreeRow {
        count: None,
        key: root_key.clone(),
        path: Some(sln.path.clone()),
        label: format!("Solution '{}'", sln.name),
        depth: 0,
        kind: NodeKind::SolutionRoot,
        is_expanded: expanded,
        is_selected: ctx.selected.contains(&root_key),
        is_root: true,
        is_cut: false,
        is_leftover: false,
        has_children: !sln.root.folders.is_empty()
            || !sln.root.projects.is_empty()
            || !sln.root.files.is_empty(),
        tags: tags_for(ctx, &path_key(&sln.path)),
        detail,
    });

    if expanded {
        collect_solution_folder_rows(&sln.root, "sln:folder", 1, ctx, filter_lower, out);
    }
}

fn collect_solution_folder_rows(
    folder: &SolutionFolder,
    key_prefix: &str,
    depth: usize,
    ctx: &TreeBuildContext<'_>,
    filter_lower: &str,
    out: &mut Vec<TreeRow>,
) {
    for sub in &folder.folders {
        let key = format!("{key_prefix}/{}", sub.name.to_ascii_lowercase());
        let expanded = !filter_lower.is_empty() || ctx.expanded_virtual.contains(&key);
        let mut child_rows = Vec::new();
        if expanded {
            collect_solution_folder_rows(sub, &key, depth + 1, ctx, filter_lower, &mut child_rows);
        }
        let matches =
            filter_lower.is_empty() || sub.name.to_ascii_lowercase().contains(filter_lower);
        if !filter_lower.is_empty() && !matches && child_rows.is_empty() {
            continue;
        }
        let has_children =
            !sub.folders.is_empty() || !sub.projects.is_empty() || !sub.files.is_empty();
        out.push(TreeRow {
            key: key.clone(),
            path: None,
            label: sub.name.clone(),
            depth,
            kind: NodeKind::SolutionFolder,
            is_expanded: expanded && has_children,
            is_selected: ctx.selected.contains(&key),
            is_root: false,
            is_cut: false,
            is_leftover: false,
            has_children,
            tags: FinderTags::NONE,
            detail: None,
            count: None,
        });
        out.extend(child_rows);
    }

    for project in &folder.projects {
        collect_solution_project_rows(project, depth, ctx, filter_lower, out);
    }

    for file in &folder.files {
        let key = path_key(file);
        let label = file_name_str(file);
        if !filter_lower.is_empty() && !label.to_ascii_lowercase().contains(filter_lower) {
            continue;
        }
        out.push(TreeRow {
            key: key.clone(),
            path: Some(file.clone()),
            label,
            depth,
            kind: NodeKind::SolutionItem,
            is_expanded: false,
            is_selected: ctx.selected.contains(&key),
            is_root: false,
            is_cut: (ctx.is_cut)(file),
            is_leftover: is_leftover(file),
            has_children: false,
            tags: tags_for(ctx, &key),
            detail: None,
            count: None,
        });
    }
}

fn collect_solution_project_rows(
    project: &SolutionProject,
    depth: usize,
    ctx: &TreeBuildContext<'_>,
    filter_lower: &str,
    out: &mut Vec<TreeRow>,
) {
    let key = path_key(&project.path);
    let expanded = !filter_lower.is_empty() || ctx.expanded_paths.contains_key(&key);
    let matches =
        filter_lower.is_empty() || project.name.to_ascii_lowercase().contains(filter_lower);

    let mut child_rows = Vec::new();
    if expanded {
        // Dependencies node (ProjectReferences + PackageReferences).
        if !project.references.is_empty() || !project.packages.is_empty() {
            let deps_key = format!("sln:deps:{key}");
            let deps_expanded =
                !filter_lower.is_empty() || ctx.expanded_virtual.contains(&deps_key);
            let mut dep_children = Vec::new();
            if deps_expanded {
                if !project.references.is_empty() {
                    let refs_key = format!("sln:refs:{key}");
                    let refs_expanded =
                        !filter_lower.is_empty() || ctx.expanded_virtual.contains(&refs_key);
                    let mut ref_items = Vec::new();
                    if refs_expanded {
                        for ref_path in &project.references {
                            let ref_label =
                                crate::workspace::paths::file_stem_dotnet(&file_name_str(ref_path))
                                    .0
                                    .to_string();
                            if !filter_lower.is_empty()
                                && !ref_label.to_ascii_lowercase().contains(filter_lower)
                            {
                                continue;
                            }
                            let rk = format!("sln:ref:{key}:{}", path_key(ref_path));
                            ref_items.push(TreeRow {
                                key: rk.clone(),
                                path: Some(ref_path.clone()),
                                label: ref_label,
                                depth: depth + 3,
                                kind: NodeKind::ProjectReference,
                                is_expanded: false,
                                is_selected: ctx.selected.contains(&rk),
                                is_root: false,
                                is_cut: false,
                                is_leftover: false,
                                has_children: false,
                                tags: FinderTags::NONE,
                                detail: None,
                                count: None,
                            });
                        }
                    }
                    if filter_lower.is_empty() || !ref_items.is_empty() {
                        dep_children.push(TreeRow {
                            key: refs_key.clone(),
                            path: None,
                            label: "Projects".to_string(),
                            depth: depth + 2,
                            kind: NodeKind::ProjectReferencesGroup,
                            is_expanded: refs_expanded,
                            is_selected: ctx.selected.contains(&refs_key),
                            is_root: false,
                            is_cut: false,
                            is_leftover: false,
                            has_children: true,
                            tags: FinderTags::NONE,
                            detail: Some(project.references.len().to_string()),
                            count: None,
                        });
                        dep_children.extend(ref_items);
                    }
                }

                if !project.packages.is_empty() {
                    let pkgs_key = format!("sln:pkgs:{key}");
                    let pkgs_expanded =
                        !filter_lower.is_empty() || ctx.expanded_virtual.contains(&pkgs_key);
                    let mut pkg_items = Vec::new();
                    if pkgs_expanded {
                        for pkg in &project.packages {
                            if !filter_lower.is_empty()
                                && !pkg.name.to_ascii_lowercase().contains(filter_lower)
                            {
                                continue;
                            }
                            let pk = format!("sln:pkg:{key}:{}", pkg.name.to_ascii_lowercase());
                            pkg_items.push(TreeRow {
                                key: pk.clone(),
                                path: None,
                                label: pkg.name.clone(),
                                depth: depth + 3,
                                kind: NodeKind::PackageReference,
                                is_expanded: false,
                                is_selected: ctx.selected.contains(&pk),
                                is_root: false,
                                is_cut: false,
                                is_leftover: false,
                                has_children: false,
                                tags: FinderTags::NONE,
                                detail: (!pkg.version.is_empty()).then(|| pkg.version.clone()),
                                count: None,
                            });
                        }
                    }
                    if filter_lower.is_empty() || !pkg_items.is_empty() {
                        dep_children.push(TreeRow {
                            key: pkgs_key.clone(),
                            path: None,
                            label: "Packages".to_string(),
                            depth: depth + 2,
                            kind: NodeKind::ProjectPackagesGroup,
                            is_expanded: pkgs_expanded,
                            is_selected: ctx.selected.contains(&pkgs_key),
                            is_root: false,
                            is_cut: false,
                            is_leftover: false,
                            has_children: true,
                            tags: FinderTags::NONE,
                            detail: Some(project.packages.len().to_string()),
                            count: None,
                        });
                        dep_children.extend(pkg_items);
                    }
                }
            }

            if filter_lower.is_empty() || !dep_children.is_empty() {
                child_rows.push(TreeRow {
                    key: deps_key.clone(),
                    path: None,
                    label: "Dependencies".to_string(),
                    depth: depth + 1,
                    kind: NodeKind::ProjectDependencies,
                    is_expanded: deps_expanded,
                    is_selected: ctx.selected.contains(&deps_key),
                    is_root: false,
                    is_cut: false,
                    is_leftover: false,
                    has_children: true,
                    tags: FinderTags::NONE,
                    detail: None,
                    count: None,
                });
                child_rows.extend(dep_children);
            }
        }

        // Project directory contents.
        collect_dir_children(
            &project.folder,
            depth + 1,
            ctx,
            filter_lower,
            Some(project),
            &mut child_rows,
        );
    }

    if !filter_lower.is_empty() && !matches && child_rows.is_empty() {
        return;
    }

    let detail = if !project.target_frameworks.is_empty() {
        Some(project.target_frameworks.join("; "))
    } else {
        project.output_type.clone()
    };

    out.push(TreeRow {
        count: None,
        key: key.clone(),
        path: Some(project.path.clone()),
        label: project.name.clone(),
        depth,
        kind: NodeKind::SolutionProject,
        is_expanded: expanded,
        is_selected: ctx.selected.contains(&key),
        is_root: false,
        is_cut: (ctx.is_cut)(&project.path),
        is_leftover: false,
        has_children: true,
        tags: tags_for(ctx, &key),
        detail,
    });
    out.extend(child_rows);
}

fn tags_for(ctx: &TreeBuildContext<'_>, key: &str) -> FinderTags {
    ctx.file_tags
        .get(key)
        .map(|(_, t)| *t)
        .unwrap_or(FinderTags::NONE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::filter::EntryFilter;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn compact_folder_chain_reports_how_much_is_in_it() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!("hex_tree_compact_{nanos}"));
        let _ = fs::remove_dir_all(&root);
        let chain = root.join("a").join("b").join("c");
        fs::create_dir_all(&chain).unwrap();
        let empty = root.join("empty");
        fs::create_dir_all(&empty).unwrap();
        let non_empty = root.join("full");
        fs::create_dir_all(&non_empty).unwrap();
        fs::write(non_empty.join("x.rs"), "fn main() {}\n").unwrap();
        fs::write(non_empty.join("y.rs"), "fn util() {}\n").unwrap();

        let filter = EntryFilter::default();
        let roots = vec![root.clone()];
        let expanded = BTreeMap::new();
        let expanded_v = BTreeSet::new();
        let selected = BTreeSet::new();
        let tags = BTreeMap::new();
        let ctx = TreeBuildContext {
            folders: &roots,
            solution: None,
            view_mode: ExplorerViewMode::Folders,
            expanded_paths: &expanded,
            expanded_virtual: &expanded_v,
            selected: &selected,
            file_tags: &tags,
            entries: Visibility {
                filter: &filter,
                roots: &roots,
            },
            compact_folders: true,
            file_nesting: false,
            filter: "",
            is_cut: &|_| false,
        };

        let (dir_chain, label_chain, count_chain) =
            compact_folder_chain(&root.join("a"), &ctx, DEFAULT_COMPACT_DEPTH);
        assert_eq!(dir_chain, chain);
        assert_eq!(label_chain, "a / b / c");
        assert_eq!(count_chain, Some(0));

        let (_, _, count_empty) = compact_folder_chain(&empty, &ctx, DEFAULT_COMPACT_DEPTH);
        assert_eq!(count_empty, Some(0));

        let (_, _, count_full) = compact_folder_chain(&non_empty, &ctx, DEFAULT_COMPACT_DEPTH);
        assert_eq!(count_full, Some(2));

        // The only folder has no row, and a folded one says how much is in it.
        let rows = |folders: &[PathBuf], open: &[&Path]| {
            let open = open.iter().map(|folder| (path_key(folder), folder.to_path_buf())).collect();
            let rows = build_visible_rows(&TreeBuildContext { folders, expanded_paths: &open, ..ctx });
            rows.into_iter().map(|row| (row.label, row.depth, row.count)).collect::<Vec<_>>()
        };
        let row = |label: &str, depth, count| (label.to_owned(), depth, count);
        let folded = [row("a / b / c", 0, Some(0)), row("empty", 0, Some(0)), row("full", 0, Some(2))];
        assert_eq!(rows(&roots, &[]), folded);
        let open = rows(&roots, &[&non_empty]);
        assert_eq!(open[2..], [row("full", 0, None), row("x.rs", 1, None), row("y.rs", 1, None)]);
        let two = [root.clone(), empty.clone()];
        assert_eq!(rows(&two, &[&root])[..2], [row(&folder_name(&root), 0, None), row("a / b / c", 1, Some(0))]);

        let _ = fs::remove_dir_all(&root);
    }
}
