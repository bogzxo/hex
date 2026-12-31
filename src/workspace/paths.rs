use std::path::{Component, Path, PathBuf};
use std::{fs, io};

/// What is in a folder. All that follows a project looks at its folders through this, so that a test can make one unreadable.
pub(crate) fn read_dir(folder: &Path) -> io::Result<fs::ReadDir> {
    #[cfg(test)]
    if unreadable::is(folder) {
        return Err(io::Error::other("too many open files"));
    }
    fs::read_dir(folder)
}

/// Whether a read failed because the file or folder isn't there. Any other failure says nothing about that.
pub(crate) fn is_gone(why: &io::Error) -> bool {
    matches!(why.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// Whether the same read may work in a moment, as with too many open files. Without permission it never does.
pub(crate) fn may_pass(why: &io::Error) -> bool {
    !is_gone(why) && !matches!(why.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::InvalidData)
}

/// Folders that can't be read for a while, in the thread of a test.
#[cfg(test)]
pub(crate) mod unreadable {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    thread_local!(static FOLDERS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) });

    pub(crate) fn set(folders: &[&Path]) {
        FOLDERS.with_borrow_mut(|all| *all = folders.iter().map(|folder| super::full_path(folder)).collect());
    }

    pub(super) fn is(folder: &Path) -> bool {
        FOLDERS.with_borrow(|all| all.contains(&super::full_path(folder)))
    }
}

/// Normalize a path to an absolute path without resolving symlinks or adding
/// Windows verbatim (`\\?\`) prefixes, and without one it came with. Resolves `.` and `..` lexically.
pub(crate) fn full_path(path: &Path) -> PathBuf {
    let path = dunce::simplified(path);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };

    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                // Never pop past a root or prefix component.
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }

    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

/// Remove trailing directory separators except on filesystem/drive roots.
pub(crate) fn trim_trailing_sep(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let trimmed = if cfg!(windows) {
        let bytes = raw.as_bytes();
        // Keep drive roots like "C:\" intact.
        if bytes.len() == 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/')
        {
            raw.as_ref()
        } else {
            let s = raw.trim_end_matches(['/', '\\']);
            if s.len() == 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':' {
                return PathBuf::from(format!("{s}\\"));
            } else {
                s
            }
        }
    } else {
        let s = raw.trim_end_matches('/');
        if s.is_empty() && raw.starts_with('/') {
            "/"
        } else {
            s
        }
    };

    PathBuf::from(trimmed)
}

/// Resolve a path stored in a `.hex-workspace` file relative to `relative_to`.
/// Matches C# `WorkspacePaths.Read`.
pub(crate) fn read_path(raw: &str, relative_to: &Path) -> PathBuf {
    let normalized = if cfg!(windows) {
        raw.replace('/', "\\")
    } else {
        raw.replace('\\', "/")
    };
    let candidate = Path::new(&normalized);
    if candidate.is_absolute() {
        full_path(candidate)
    } else {
        full_path(&relative_to.join(candidate))
    }
}

/// Resolve a folder stored in a `.hex-workspace` file relative to `relative_to`.
/// Handles legacy Windows workspaces that dropped the trailing slash on drive roots (e.g. `"C:"`).
/// Matches C# `WorkspacePaths.ReadFolder`.
pub(crate) fn read_folder(raw: &str, relative_to: &Path) -> PathBuf {
    if cfg!(windows) {
        let bytes = raw.as_bytes();
        if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let mut with_sep = String::with_capacity(3);
            with_sep.push_str(raw);
            with_sep.push('\\');
            return trim_trailing_sep(&read_path(&with_sep, relative_to));
        }
    }
    trim_trailing_sep(&read_path(raw, relative_to))
}

/// Compute a portable forward-slash relative path from `base` to `target`,
/// returning `target` with forward slashes when on a different drive/root.
/// Matches C# `WorkspacePaths.Write`.
pub(crate) fn write_path(path: &Path, relative_to: Option<&Path>) -> String {
    let Some(base) = relative_to else {
        return to_forward_slashes(path);
    };
    let target = full_path(path);
    let base = full_path(base);
    match relative_from(&target, &base) {
        Some(rel) => {
            if rel.as_os_str().is_empty() {
                ".".to_string()
            } else {
                to_forward_slashes(&rel)
            }
        }
        None => to_forward_slashes(&target),
    }
}

/// Pure lexical relative path calculation matching `Path.GetRelativePath`.
/// Returns `None` if the two paths do not share the same prefix/root.
pub(crate) fn relative_from(target: &Path, base: &Path) -> Option<PathBuf> {
    let target_comps: Vec<Component<'_>> = target.components().collect();
    let base_comps: Vec<Component<'_>> = base.components().collect();

    if target_comps.first() != base_comps.first() {
        // On Windows, compare drive prefixes case-insensitively.
        if cfg!(windows) {
            match (target_comps.first(), base_comps.first()) {
                (Some(Component::Prefix(a)), Some(Component::Prefix(b)))
                    if a.as_os_str()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()) => {}
                _ => return None,
            }
        } else {
            return None;
        }
    }

    let mut common = 0;
    while common < target_comps.len() && common < base_comps.len() {
        if component_eq(target_comps[common], base_comps[common]) {
            common += 1;
        } else {
            break;
        }
    }

    let mut out = PathBuf::new();
    for _ in common..base_comps.len() {
        out.push("..");
    }
    for comp in &target_comps[common..] {
        out.push(comp.as_os_str());
    }
    Some(out)
}

fn component_eq(a: Component<'_>, b: Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    } else {
        a == b
    }
}

/// Convert path separators to `/` for portable storage and display.
pub(crate) fn to_forward_slashes(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if cfg!(windows) {
        raw.replace('\\', "/")
    } else {
        raw.into_owned()
    }
}

/// Platform-appropriate path equality (case-insensitive on Windows).
pub(crate) fn paths_same(a: &Path, b: &Path) -> bool {
    let a = trim_trailing_sep(&full_path(a));
    let b = trim_trailing_sep(&full_path(b));
    if cfg!(windows) {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

/// Whether `b` is what stands at `a` already, written the same or in other cases. A disk of macOS finds `readme.md` under
/// `README.md` too, and one that tells them apart can have both, so the file itself says it.
pub(crate) fn is_same_entry(a: &Path, b: &Path) -> bool {
    if paths_same(a, b) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let entry = |path: &Path| path.symlink_metadata().ok().map(|entry| (entry.dev(), entry.ino()));
        let lower = |path: &Path| full_path(path).to_string_lossy().to_lowercase();
        lower(a) == lower(b) && entry(a).is_some_and(|it| entry(b) == Some(it))
    }
    #[cfg(not(unix))]
    false
}

/// Canonical lookup key for sets/maps keyed by path.
pub(crate) fn path_key(path: &Path) -> String {
    let normalized = trim_trailing_sep(&full_path(path));
    let text = normalized.to_string_lossy();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.into_owned()
    }
}

/// True when `path` equals `parent` or resides inside `parent`.
pub(crate) fn is_under(path: &Path, parent: &Path) -> bool {
    let child = trim_trailing_sep(&full_path(path));
    let root = trim_trailing_sep(&full_path(parent));
    if paths_same(&child, &root) {
        return true;
    }

    let child_s = child.to_string_lossy();
    let root_s = root.to_string_lossy();
    let root_trimmed = root_s.trim_end_matches(['/', '\\']);
    if child_s.len() <= root_trimmed.len() {
        return false;
    }

    let prefix_matches = if cfg!(windows) {
        child_s
            .as_bytes()
            .get(..root_trimmed.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(root_trimmed.as_bytes()))
    } else {
        child_s.starts_with(root_trimmed)
    };

    if !prefix_matches {
        return false;
    }

    let sep = child_s.as_bytes()[root_trimmed.len()];
    sep == b'/' || sep == b'\\'
}

/// True when `path` is a filesystem root (e.g. `/` or `C:\`).
pub(crate) fn is_fs_root(path: &Path) -> bool {
    let full = full_path(path);
    full.parent().is_none()
}

/// Display name of a folder; preserves drive roots like `C:\` or `/`.
/// Matches C# `WorkspacePaths.FolderName`.
pub(crate) fn folder_name(folder: &Path) -> String {
    let trimmed = trim_trailing_sep(folder);
    match trimmed.file_name().and_then(|n| n.to_str()) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => folder.to_string_lossy().into_owned(),
    }
}

/// File name component as UTF-8 lossy string, stripping trailing separators.
pub(crate) fn file_name_str(path: &Path) -> String {
    let trimmed = trim_trailing_sep(path);
    trimmed
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Stem (without last extension) matching .NET `Path.GetFileNameWithoutExtension`.
/// Unlike Rust's `file_stem`, treats dotfiles like `.env` as having stem `.env` and no extension.
pub(crate) fn file_stem_dotnet(name: &str) -> (&str, &str) {
    if let Some(dot) = name.rfind('.') {
        if dot > 0 {
            return (&name[..dot], &name[dot..]);
        }
    }
    (name, "")
}

/// True when `name` is a single safe file or folder name with no separators or traversal.
/// Matches C# `HexExplorer.IsPlainName`.
pub(crate) fn is_plain_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    !name.chars().any(is_invalid_filename_char)
}

pub(crate) fn is_invalid_filename_char(c: char) -> bool {
    if c == '\0' || c == '/' || c == '\\' || (c as u32) < 0x20 {
        return true;
    }
    if cfg!(windows) {
        matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')
    } else {
        false
    }
}

/// Natural case-insensitive comparison matching explorer sorting (e.g. `file2` < `file10`).
pub(crate) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();

    loop {
        match (ia.peek().copied(), ib.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(&c) = ia.peek() {
                    if c.is_ascii_digit() {
                        na.push(c);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut nb = String::new();
                while let Some(&c) = ib.peek() {
                    if c.is_ascii_digit() {
                        nb.push(c);
                        ib.next();
                    } else {
                        break;
                    }
                }
                let za = na.trim_start_matches('0');
                let zb = nb.trim_start_matches('0');
                let ord = za.len().cmp(&zb.len()).then_with(|| za.cmp(zb));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                // Tie-break on leading zero count so order stays deterministic.
                let len_ord = na.len().cmp(&nb.len());
                if len_ord != std::cmp::Ordering::Equal {
                    return len_ord;
                }
            }
            (Some(ca), Some(cb)) => {
                ia.next();
                ib.next();
                let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Find an unused path in `folder`, appending ` copy`, ` copy 2`, etc. before the extension.
/// Dotfiles like `.env` keep their leading dot (`.env copy`).
/// Matches C# `HexExplorer.FreeName`.
pub(crate) fn free_name(folder: &Path, name: &str) -> PathBuf {
    let direct = folder.join(name);
    if !direct.exists() {
        return direct;
    }

    let (stem, ext) = file_stem_dotnet(name);
    let mut n = 1usize;
    loop {
        let candidate_name = if n == 1 {
            format!("{stem} copy{ext}")
        } else {
            format!("{stem} copy {n}{ext}")
        };
        let candidate = folder.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Whether `text` ends in `end`, in large or small letters. So many bytes before its end can be the middle of a letter.
fn ends_in(text: &str, end: &str) -> bool {
    let last = text.len().checked_sub(end.len()).and_then(|at| text.get(at..));
    last.is_some_and(|last| last.eq_ignore_ascii_case(end))
}

/// Case-insensitive suffix check for file extensions (e.g. `has_ext(path, ".sln")`).
pub(crate) fn has_ext(path: &Path, ext_with_dot: &str) -> bool {
    ends_in(&file_name_str(path), ext_with_dot)
}

/// True when `path` is a `.sln` or `.slnx` solution file.
pub(crate) fn is_solution_file(path: &Path) -> bool {
    has_ext(path, ".sln") || has_ext(path, ".slnx")
}

/// True when `path` is an MSBuild project file (`*.*proj`).
pub(crate) fn is_project_file(path: &Path) -> bool {
    let name = file_name_str(path);
    name.rfind('.').is_some_and(|dot| ends_in(&name[dot + 1..], "proj"))
}

/// True when `path` is a `.hex-workspace` file.
pub(crate) fn is_hex_workspace_file(path: &Path) -> bool {
    has_ext(path, ".hex-workspace")
}

/// Validate a typed file/folder name relative to `folder`.
/// Matches C# `HexExplorer.NameProblem`.
pub(crate) fn name_problem(
    folder: &Path,
    typed: &str,
    current: Option<&Path>,
    default_extension: &str,
) -> Option<String> {
    let trimmed = typed.trim();
    let normalized = trimmed.replace('\\', "/");
    let last_owned: String;
    let mut parts: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Some("Name can't be empty".to_string());
    }

    for part in &parts {
        if *part == "." || *part == ".." {
            return Some("Name can't contain '.' or '..' as a folder".to_string());
        }
        if let Some(bad) = part.chars().find(|&c| is_invalid_filename_char(c)) {
            if (bad as u32) < 0x20 {
                return Some(format!(
                    "Name contains control character U+{:04X}",
                    bad as u32
                ));
            }
            return Some(format!("Name contains invalid character '{bad}'"));
        }
    }

    if !default_extension.is_empty() {
        let (_, ext) = file_stem_dotnet(parts[parts.len() - 1]);
        if ext.is_empty() {
            last_owned = format!("{}{}", parts[parts.len() - 1], default_extension);
            let idx = parts.len() - 1;
            parts[idx] = &last_owned;
        }
    }

    let mut target = folder.to_path_buf();
    for part in &parts {
        target.push(part);
    }
    let target = full_path(&target);
    let same_as_current = current.is_some_and(|cur| is_same_entry(&target, cur));
    if !same_as_current && target.exists() {
        return Some(format!(
            "'{}' already exists",
            parts.last().copied().unwrap_or(trimmed)
        ));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_other_cases_is_the_same_entry_only_where_the_disk_says_so() {
        let folder = std::env::temp_dir().join(format!("hex-same-entry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let (lower, upper, other) = (folder.join("old.rs"), folder.join("Old.rs"), folder.join("new.rs"));
        for path in [&lower, &upper, &other] {
            std::fs::write(path, "").expect("written");
        }
        let has_both = std::fs::read_dir(&folder).expect("the folder").count() == 3;
        assert_eq!(is_same_entry(&lower, &upper), !has_both);
        assert!(is_same_entry(&lower, &lower) && !is_same_entry(&lower, &other));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_name_can_have_any_letters_before_its_ending() {
        for name in ["Café.md", "Straße.md", "日本語.md", "Notes.größe", "a.日本語", "a.projé", "🌻", "é"] {
            for path in [PathBuf::from(name), Path::new("日本語").join(name)] {
                assert!(!has_ext(&path, ".sln") && !is_solution_file(&path), "{name}");
                assert!(!is_project_file(&path) && !is_hex_workspace_file(&path), "{name}");
            }
        }
        assert!(has_ext(Path::new("Café.MD"), ".md"));
        assert!(is_solution_file(Path::new("Straße.SLN")) && is_solution_file(Path::new("日本語.slnx")));
        assert!(is_project_file(Path::new("Café.csproj")) && is_project_file(Path::new("日本語.größeProj")));
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_written_in_full_is_the_one_its_files_lie_in() {
        let folder = full_path(Path::new(r"\\?\C:\game"));
        assert_eq!(folder, Path::new(r"C:\game"));
        assert!(Path::new(r"C:\game\prefabs\player.prefab.hor").starts_with(&folder));
    }
}
