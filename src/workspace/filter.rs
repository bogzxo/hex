//! Which entries the Explorer leaves out of its tree and its change watching.
//!
//! Matches C# `DawnScene.SideTree.AddFolderRows`: only what `files.exclude` says is gone from the
//! explorer, so `.github`, `.env`, `bin` and `node_modules` show the way they do in VS Code.
//! `search.exclude` and `.gitignore` belong to quick open and Find in Files. The globs are the
//! shared [`crate::search::Excludes`] (C# `HexExcludes`), matched against the forward-slash path
//! relative to the workspace folder that holds the entry.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::search::Excludes;
use crate::workspace::paths::file_name_str;

/// The Explorer's entry filter: `files.exclude` globs plus two optional extras.
///
/// The default reads no settings and touches no disk: it is Hex's usual `files.exclude`
/// (`.git`, `.svn`, `.hg`, `CVS`, `.DS_Store`, `Thumbs.db`, `.vs`). The host replaces the globs
/// with the user's through `Workspace::set_files_exclude`.
#[derive(Debug, Clone)]
pub struct EntryFilter {
    excludes: Excludes,
    /// Extra lower-case names hidden at any depth (empty by default).
    ignored_names: BTreeSet<String>,
    /// Whether dot-names show (`true` by default, as in C#).
    show_hidden: bool,
}

impl Default for EntryFilter {
    fn default() -> Self {
        Self {
            excludes: Excludes::usual(),
            ignored_names: BTreeSet::new(),
            show_hidden: true,
        }
    }
}

impl EntryFilter {
    /// Replaces the `files.exclude` globs (C# `HexSettings.FilesExclude`).
    pub fn set_files_exclude<I, S>(&mut self, patterns: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.excludes = Excludes::new(patterns, std::iter::empty::<&str>(), false);
    }

    pub fn ignored_names(&self) -> &BTreeSet<String> {
        &self.ignored_names
    }

    pub fn set_ignored_names(&mut self, names: BTreeSet<String>) {
        self.ignored_names = names;
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        self.show_hidden = show;
    }
}

/// An [`EntryFilter`] bound to the workspace folders its paths are relative to.
#[derive(Clone, Copy)]
pub struct Visibility<'a> {
    pub filter: &'a EntryFilter,
    pub roots: &'a [PathBuf],
}

impl Visibility<'_> {
    /// Whether the Explorer leaves `path` out. A workspace folder itself is never hidden.
    pub fn hidden(&self, path: &Path, is_dir: bool) -> bool {
        let name = file_name_str(path);
        if name.starts_with("~syncthing~") || (!is_dir && name.contains(".sync-conflict")) {
            return true;
        }
        if !self.filter.show_hidden && name.starts_with('.') {
            return true;
        }
        if !self.filter.ignored_names.is_empty()
            && self
                .filter
                .ignored_names
                .contains(&name.to_ascii_lowercase())
        {
            return true;
        }
        match self.root_of(path) {
            Some(root) => {
                let relative = Excludes::relative(root, path);
                !relative.is_empty() && self.filter.excludes.hidden(&relative, is_dir)
            }
            // Outside every folder (a solution item): only the name can match.
            None => self.filter.excludes.hidden(&name, is_dir),
        }
    }

    /// The deepest workspace folder holding `path`.
    fn root_of(&self, path: &Path) -> Option<&Path> {
        self.roots
            .iter()
            .map(PathBuf::as_path)
            .filter(|root| is_under(path, root))
            .max_by_key(|root| root.components().count())
    }
}

fn is_under(path: &Path, root: &Path) -> bool {
    if path.starts_with(root) {
        return true;
    }
    if !cfg!(windows) {
        return false;
    }
    let (p, r) = (normal(path), normal(root));
    p.len() > r.len() && p.starts_with(&r) && p.as_bytes()[r.len()] == b'/'
}

fn normal(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}
