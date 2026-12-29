//! The breadcrumbs under the tab strip: where the file is and, in code, where the caret is in it.
//!
//! Port of `UpdateCrumbs` in C# `DawnScene.Tabs.cs`. Pure data: the folders from the workspace root
//! (or the file's own folder) down, the file, then the outline entries the caret's line is inside
//! of, outermost first. The host draws them and acts on a click by [`CrumbTarget`].

use std::path::{Component, Path, PathBuf};

/// What a click on a crumb does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CrumbTarget {
    /// A folder crumb: reveal the file in the explorer (C# `RevealInExplorer(document)`).
    RevealFile,
    /// The file's own crumb, unless it stands for a declaration too: nothing.
    None,
    /// An outline crumb: put the caret at this 0-based `(line, column)`.
    Symbol { line: usize, column: usize },
}

/// Which kind of piece a crumb is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrumbKind {
    Folder,
    File,
    /// A top-level declaration (`symbol-variable`).
    Declaration,
    /// A key inside a declaration (`symbol-field`).
    Field,
}

/// One piece of the breadcrumbs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub text: String,
    pub kind: CrumbKind,
    pub target: CrumbTarget,
}

/// One line of an outline (C# `OutlineEntry`): a name, where it is (from 0), how deep in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineCrumb {
    pub name: String,
    pub line: usize,
    pub column: usize,
    pub depth: usize,
}

/// The folder names of a file's crumbs: from the workspace folder that holds it (the folder's own
/// name first), or from the file's own folder when no workspace folder does.
pub fn folder_names(file: &Path, roots: &[PathBuf]) -> Vec<String> {
    let Some(dir) = file.parent() else {
        return Vec::new();
    };
    let root = roots
        .iter()
        .find(|root| starts_with_path(file, root))
        .map(PathBuf::as_path)
        .unwrap_or(dir);
    // Relative to the root's parent, so the root's own name is the first crumb.
    let base = root.parent().unwrap_or(root);
    let Some(rest) = strip_prefix_path(dir, base) else {
        return dir
            .file_name()
            .map(|n| vec![n.to_string_lossy().into_owned()])
            .unwrap_or_default();
    };
    rest.components()
        .filter_map(|c| match c {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

/// The outline entries `line` is inside of, the outermost first (C# `OutlineAt`).
pub fn outline_chain(outline: &[OutlineCrumb], line: usize) -> Vec<&OutlineCrumb> {
    let mut chain: Vec<&OutlineCrumb> = Vec::new();
    for entry in outline {
        if entry.line > line {
            break;
        }
        while chain.last().is_some_and(|last| last.depth >= entry.depth) {
            chain.pop();
        }
        chain.push(entry);
    }
    chain
}

/// The breadcrumbs of a document: folders, the file, then (for code) the outline entries the
/// caret's line is inside of. `file_name` is the tab's name for an untitled document. The folder of the project is only
/// named where there are several, the title bar has it already. An entry with the name of its file isn't said twice, and the word
/// that stands for both goes to the entry.
pub fn breadcrumbs(
    path: Option<&Path>,
    file_name: &str,
    roots: &[PathBuf],
    outline: &[OutlineCrumb],
    caret_line: usize,
) -> Vec<Crumb> {
    let mut crumbs = Vec::new();
    if let Some(path) = path {
        let of_project = usize::from(matches!(roots, [root] if starts_with_path(path, root)));
        for folder in folder_names(path, roots).into_iter().skip(of_project) {
            crumbs.push(Crumb {
                text: folder,
                kind: CrumbKind::Folder,
                target: CrumbTarget::RevealFile,
            });
        }
    }
    let name = path
        .filter(|p| !p.as_os_str().is_empty())
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.to_owned());
    let stem = name.split('.').next().unwrap_or_default().to_owned();
    let chain = outline_chain(outline, caret_line);
    let is_file = |entry: &OutlineCrumb| entry.depth == 0 && entry.name == stem;
    let place_of = |entry: &OutlineCrumb| CrumbTarget::Symbol { line: entry.line, column: entry.column };
    crumbs.push(Crumb {
        text: name,
        kind: CrumbKind::File,
        target: chain.iter().find(|entry| is_file(entry)).map_or(CrumbTarget::None, |entry| place_of(entry)),
    });
    for entry in chain.into_iter().filter(|entry| !is_file(entry)) {
        crumbs.push(Crumb {
            text: entry.name.clone(),
            kind: if entry.depth == 0 {
                CrumbKind::Declaration
            } else {
                CrumbKind::Field
            },
            target: place_of(entry),
        });
    }
    crumbs
}

/// `path` relative to `base` when it is inside it (case-insensitive on Windows).
fn strip_prefix_path(path: &Path, base: &Path) -> Option<PathBuf> {
    let mut rest = path.components();
    for want in base.components() {
        let got = rest.next()?;
        if !components_equal(got, want) {
            return None;
        }
    }
    Some(rest.as_path().to_path_buf())
}

fn starts_with_path(path: &Path, root: &Path) -> bool {
    strip_prefix_path(path, root).is_some()
}

fn components_equal(a: Component<'_>, b: Component<'_>) -> bool {
    if a == b {
        return true;
    }
    // Windows paths compare without regard to case.
    #[cfg(windows)]
    {
        a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, line: usize, depth: usize) -> OutlineCrumb {
        OutlineCrumb { name: name.to_owned(), line, column: 0, depth }
    }

    #[test]
    fn outline_chain_is_outermost_first_and_stops_after_the_line() {
        let outline = [entry("a", 0, 0), entry("a.x", 1, 1), entry("b", 5, 0), entry("b.y", 6, 1)];
        let names: Vec<_> = outline_chain(&outline, 1).iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a", "a.x"]);
        let names: Vec<_> = outline_chain(&outline, 5).iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["b"]);
    }

    #[test]
    fn folders_start_at_the_workspace_folder() {
        let roots = [PathBuf::from("/work/proj")];
        let names = folder_names(Path::new("/work/proj/src/ui/a.rs"), &roots);
        assert_eq!(names, ["proj", "src", "ui"]);
    }

    #[test]
    fn folders_without_a_workspace_folder_are_the_files_own() {
        let names = folder_names(Path::new("/elsewhere/deep/a.rs"), &[]);
        assert_eq!(names, ["deep"]);
    }

    #[test]
    fn a_name_is_said_once() {
        let outline = [entry("Gate", 0, 0), entry("open", 1, 1), entry("Gate", 2, 2)];
        let said = |roots: &[PathBuf]| -> Vec<String> {
            let crumbs = breadcrumbs(Some(Path::new("/work/proj/scripts/Gate.hor")), "", roots, &outline, 2);
            crumbs.into_iter().map(|crumb| crumb.text).collect()
        };
        assert_eq!(said(&["/work/proj".into()]), ["scripts", "Gate.hor", "open", "Gate"]);
        let file = &breadcrumbs(Some(Path::new("/work/proj/Gate.hor")), "", &[], &outline, 1)[1];
        assert_eq!((file.kind, &file.target), (CrumbKind::File, &CrumbTarget::Symbol { line: 0, column: 0 }), "it stands for both");
        assert_eq!(said(&["/work/proj".into(), "/work/other".into()])[0], "proj");
    }

    #[test]
    fn untitled_documents_show_only_their_name() {
        let crumbs = breadcrumbs(None, "Untitled", &[], &[], 0);
        assert_eq!(crumbs.len(), 1);
        assert_eq!(crumbs[0].text, "Untitled");
    }
}
