//! Hex language-server selection, trust/opt-in policy, and editor lifecycle glue.
//!
//! Direct port of C# `HexLanguages.{cs, Missing.cs, Settings.cs, Workspace.cs}` and
//! `HexSettings.Languages.cs`. Pure selection and policy helpers do zero spawning or
//! network I/O. Untrusted workspaces and unopted tools NEVER auto-start servers or
//! execute workspace-supplied commands.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::tools::stacks;
use crate::settings::workspace_trust_key;
use crate::tools::catalog::{
    LanguageServerSpec, ServerCatalog, pick_solution, root_satisfies_needs,
};
use crate::tools::hidl::{HIDL_SERVER_NAME, classify_hor, resolve_hidl_binary};

/// User-added custom language server from settings (mirrors `Hex.Core.HexAddedServer`).
/// Never populated automatically from untrusted workspace files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedServerSpec {
    pub language_id: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub command: String,
    pub args: Vec<String>,
}

impl AddedServerSpec {
    pub fn to_server_spec(&self) -> LanguageServerSpec {
        let exts: Vec<String> = self
            .extensions
            .iter()
            .map(|e| {
                if e.starts_with('.') {
                    e.clone()
                } else {
                    format!(".{e}")
                }
            })
            .collect();
        LanguageServerSpec {
            name: self.name.clone(),
            command: self.command.clone(),
            args: self.args.clone(),
            language_id: self.language_id.clone(),
            extensions: exts,
            language_ids: BTreeMap::new(),
            about: format!("Custom language server for {}", self.language_id),
            install: None,
            update: None,
            repo: None,
            version_args: None,
            reload_patterns: Vec::new(),
            needs_patterns: Vec::new(),
            settings: None,
            initialization_options: None,
            pull_diagnostics: false,
            tools: Vec::new(),
            tools_optional: Vec::new(),
            project_checks: Vec::new(),
            instead_for: Vec::new(),
            beside_for: Vec::new(),
            forwards: None,
        }
    }
}

/// Server enablement, settings overlay, file associations, missing-card suppression,
/// and explicit trust/opt-in policy (mirrors `HexSettings.Languages.cs` + `HexLanguages.Missing.cs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerPolicy {
    /// Global switch for language servers.
    pub enabled: bool,
    /// Explicit per-server disable list (case-insensitive keys normalized to lowercase).
    pub disabled_servers: BTreeSet<String>,
    /// Optional explicit allow-list; when `Some`, only listed servers may start.
    pub enabled_servers: Option<BTreeSet<String>>,
    /// Per-server executable overrides (`HexSettings.ServerPaths`).
    pub server_paths: BTreeMap<String, String>,
    /// Per-server JSON settings overlaid onto catalog defaults (`HexSettings.ServerSettings`).
    pub server_settings: BTreeMap<String, Value>,
    /// Glob -> language_id associations (`HexSettings.FileAssociations`, e.g. `"*.weird" -> "python"`).
    pub file_associations: BTreeMap<String, String>,
    /// Whether missing-server notices are shown (`HexLanguages.MissingCards`).
    pub missing_cards: bool,
    /// Servers permanently silenced via "Don't show again" (`HexLanguages.MISSING_QUIET`).
    pub quiet_missing: BTreeSet<String>,
    /// The folders that the user trusts, as `workspace_trust_key` writes them. What lies in one is trusted with it.
    pub trusted_folders: BTreeSet<String>,
    /// User-defined custom servers from user settings (`HexSettings.AddedServers`).
    pub added_servers: Vec<AddedServerSpec>,
    /// One-shot migration marker (`HexSettings.CSharpAnalyzersMoved`).
    pub csharp_analyzers_moved: bool,
}

/// Whether `folder` is one of `trusted` or lies in one.
pub fn is_trusted(trusted: &BTreeSet<String>, folder: &Path) -> bool {
    if trusted.is_empty() {
        return false;
    }
    let Ok(folder) = std::path::absolute(folder) else { return false };
    // `trusted/../other` isn't in `trusted`.
    let goes_up = folder.components().any(|part| part == std::path::Component::ParentDir);
    !goes_up && folder.ancestors().any(|around| trusted.contains(&workspace_trust_key(around)))
}

/// Whether `path` is `folder` or lies in it.
pub fn lies_in(path: &Path, folder: &Path) -> bool {
    let folder = workspace_trust_key(folder);
    path.ancestors().any(|around| workspace_trust_key(around) == folder)
}

impl Default for ServerPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled_servers: BTreeSet::new(),
            enabled_servers: None,
            server_paths: BTreeMap::new(),
            server_settings: BTreeMap::new(),
            file_associations: BTreeMap::new(),
            missing_cards: true,
            quiet_missing: BTreeSet::new(),
            trusted_folders: BTreeSet::new(),
            added_servers: Vec::new(),
            csharp_analyzers_moved: true,
        }
    }
}

impl ServerPolicy {
    pub fn is_server_enabled(&self, name: &str) -> bool {
        if !self.enabled {
            return false;
        }
        let lower = name.to_ascii_lowercase();
        if self.disabled_servers.contains(&lower) {
            return false;
        }
        if let Some(ref allow) = self.enabled_servers {
            return allow.contains(&lower);
        }
        true
    }

    /// Whether a program may run code that lies in `folder`.
    pub fn trusts(&self, folder: &Path) -> bool {
        is_trusted(&self.trusted_folders, folder)
    }

    pub fn set_trust(&mut self, folder: &Path, trusted: bool) {
        let Ok(folder) = std::path::absolute(folder) else { return };
        if trusted {
            self.trusted_folders.insert(workspace_trust_key(&folder));
        } else {
            // It would still be trusted with a folder around it.
            for around in folder.ancestors() {
                self.trusted_folders.remove(&workspace_trust_key(around));
            }
        }
    }

    pub fn set_server_enabled(&mut self, name: &str, enabled: bool) {
        let lower = name.to_ascii_lowercase();
        if enabled {
            self.disabled_servers.remove(&lower);
            if let Some(ref mut allow) = self.enabled_servers {
                allow.insert(lower);
            }
        } else {
            self.disabled_servers.insert(lower.clone());
            if let Some(ref mut allow) = self.enabled_servers {
                allow.remove(&lower);
            }
        }
    }

    pub fn quiet_missing_server(&mut self, name: &str) {
        self.quiet_missing.insert(name.to_ascii_lowercase());
    }

    pub fn is_missing_quiet(&self, name: &str) -> bool {
        self.quiet_missing.contains(&name.to_ascii_lowercase())
    }

    pub fn command_override(&self, name: &str) -> Option<&str> {
        self.server_paths
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
    }

    pub fn settings_overlay(&self, name: &str) -> Option<&Value> {
        self.server_settings
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }

    /// Applies the C# `HexLanguages.MoveOldAnalyzersDefault` migration once.
    /// Returns `true` if policy changed and should be saved by the settings owner.
    pub fn move_old_analyzers_default(&mut self) -> bool {
        if self.csharp_analyzers_moved {
            return false;
        }
        self.csharp_analyzers_moved = true;
        if let Some(Value::Object(root)) = self.server_settings.get_mut("csharp")
            && let Some(Value::Object(section)) = root.get_mut("csharp")
            && section.get("analyzersEnabled").and_then(Value::as_bool) == Some(true)
        {
            section.remove("analyzersEnabled");
            if section.is_empty() {
                root.remove("csharp");
            }
            if root.is_empty() {
                self.server_settings.remove("csharp");
            }
        }
        true
    }
}

/// Nonblocking user-facing feedback when a language server is absent or its folder isn't trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingServerNotice {
    pub path: PathBuf,
    pub server_name: String,
    pub language_id: String,
    pub command: String,
    pub message: String,
    pub install_hint: Option<String>,
    pub can_quiet: bool,
    pub needs_trust: bool,
    /// What it said when it is there but does not run, such as rustup's stand-in for a component that was
    /// never installed.
    pub failure: Option<String>,
}

/// Pure result of resolving which server (if any) handles a document.
#[derive(Debug, Clone)]
pub enum ServerSelection {
    Selected {
        spec: LanguageServerSpec,
        command: String,
        root: PathBuf,
        solution: Option<PathBuf>,
        located: Option<PathBuf>,
        needs_satisfied: bool,
        trusted: bool,
    },
    Disabled {
        server_name: String,
    },
    NoServer,
}

/// Outcome of a document lifecycle hook (`on_document_opened`, `on_document_moved`, etc.).
#[derive(Debug, Clone)]
pub enum DocumentLifecycleOutcome {
    Started {
        server_key: String,
        server_name: String,
        root: PathBuf,
        solution: Option<PathBuf>,
    },
    NeedsTrust {
        notice: MissingServerNotice,
    },
    Missing(MissingServerNotice),
    MissingAlreadyNotified {
        server_name: String,
    },
    SkippedNoServer,
    SkippedDisabled {
        server_name: String,
    },
    SkippedMissingProject {
        server_name: String,
        root: PathBuf,
    },
    SkippedDeferred,
    /// rustup is being asked whether the server is installed; `Tools::take_answered` names the document afterwards.
    Asking {
        server_name: String,
    },
}

/// Strips backup suffixes (`Foo.cs.orig` -> `Foo.cs`) matching `CodeLanguages.WithoutBackupSuffix`.
pub fn strip_backup_suffix(path: &Path) -> PathBuf {
    const SUFFIXES: &[&str] = &[".orig", ".bak", ".old", ".tmp", ".backup"];
    let name = match path.file_name().and_then(|n| n.to_str()) {
        Some(n) => n,
        None => return path.to_path_buf(),
    };
    let lower = name.to_ascii_lowercase();
    for suffix in SUFFIXES {
        if lower.ends_with(suffix) && name.len() > suffix.len() {
            let trimmed = &name[..name.len() - suffix.len()];
            return match path.parent() {
                Some(parent) => parent.join(trimmed),
                None => PathBuf::from(trimmed),
            };
        }
    }
    if let Some(trimmed) = name.strip_suffix('~')
        && !trimmed.is_empty()
    {
        return match path.parent() {
            Some(parent) => parent.join(trimmed),
            None => PathBuf::from(trimmed),
        };
    }
    path.to_path_buf()
}

/// Resolves `HexSettings.FileAssociations` glob -> language_id (most specific pattern wins).
pub fn association_language_for<'a>(path: &Path, policy: &'a ServerPolicy) -> Option<&'a str> {
    let bare = strip_backup_suffix(path);
    let file_name = bare
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let full = bare
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let mut best: Option<(usize, &str)> = None;
    for (pattern, lang) in &policy.file_associations {
        let pat = pattern.replace('\\', "/").to_ascii_lowercase();
        let matched = if pat.contains('/') {
            simple_glob_match(&pat, &full)
        } else {
            simple_glob_match(&pat, &file_name)
        };
        if matched {
            let specificity = pat.chars().filter(|c| *c != '*' && *c != '?').count();
            if best.is_none_or(|(prev, _)| specificity > prev) {
                best = Some((specificity, lang.as_str()));
            }
        }
    }
    best.map(|(_, lang)| lang)
}

/// Selects the workspace root for `path` matching `HexLanguages.Workspace.cs:57-90`:
/// 1. Longest matching workspace folder containing `path`
/// 2. Nearest ancestor containing any `spec.reload_patterns` file
/// 3. `path`'s own parent folder
pub fn server_root_for(
    path: &Path,
    workspace_roots: &[PathBuf],
    spec: &LanguageServerSpec,
) -> PathBuf {
    let norm = normalize_slashes(path);
    let mut best_ws: Option<&PathBuf> = None;
    let mut best_len = 0usize;
    for root in workspace_roots {
        let r = normalize_slashes(root);
        let prefix = if r.ends_with('/') {
            r.clone()
        } else {
            format!("{r}/")
        };
        if (norm == r || norm.starts_with(&prefix)) && r.len() > best_len {
            best_len = r.len();
            best_ws = Some(root);
        }
    }
    if let Some(ws) = best_ws {
        return ws.clone();
    }

    let own_dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    if !spec.reload_patterns.is_empty() {
        let mut cursor = Some(own_dir.as_path());
        let mut steps = 0usize;
        while let Some(dir) = cursor
            && steps < 16
        {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    if spec.reloads_for(&entry.path()) {
                        return dir.to_path_buf();
                    }
                }
            }
            cursor = dir.parent();
            steps += 1;
        }
    }

    own_dir
}

/// Picks the `{solution}` for `root` (selected workspace solution when inside `root`, else `pick_solution`).
pub fn solution_for_root(
    root: &Path,
    selected_solution: Option<&Path>,
    spec: &LanguageServerSpec,
) -> Option<PathBuf> {
    if !spec.args.iter().any(|a| a.contains("{solution}")) {
        return None;
    }
    if let Some(sel) = selected_solution
        && sel.parent() == Some(root)
        && sel.is_file()
    {
        return Some(sel.to_path_buf());
    }
    if !root.is_dir() {
        return None;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return None;
    };
    let mut sols = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if (lower.ends_with(".sln") || lower.ends_with(".slnx")) && p.is_file() {
                sols.push(p);
            }
        }
    }
    sols.sort();
    pick_solution(root, &sols)
}

/// Pure server selection mirroring `HexLanguages.cs:176-197` + `HexSettings.AddedServers`.
/// Checks user-added servers first, then file extension (backup suffix stripped), then language id.
pub fn select_server(
    catalog: &ServerCatalog,
    policy: &ServerPolicy,
    path: &Path,
    workspace_roots: &[PathBuf],
    selected_solution: Option<&Path>,
    explicit_language_id: Option<&str>,
) -> ServerSelection {
    let bare = strip_backup_suffix(path);
    let effective_lang = explicit_language_id.or_else(|| association_language_for(path, policy));

    // 1. User-added servers override built-in catalog entries for matching language or extension.
    let mut matched: Option<LanguageServerSpec> = policy
        .added_servers
        .iter()
        .map(AddedServerSpec::to_server_spec)
        .find(|spec| {
            spec.handles_path(&bare) || effective_lang.is_some_and(|id| spec.reads_language(id))
        });

    let added = matched.is_some();

    // 2. Built-in catalog: extension match wins over highlighter language (HexLanguages.cs:182-185).
    if matched.is_none() {
        matched = catalog.for_path(&bare).cloned();
    }
    if matched.is_none()
        && let Some(lang) = effective_lang
    {
        matched = catalog.for_language(lang).cloned();
    }

    let Some(mut spec) = matched else {
        return ServerSelection::NoServer;
    };

    // A `.hor` file whose language the user set to something else stays away from the HIDL server.
    if spec.name == HIDL_SERVER_NAME
        && bare
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("hor"))
        && !classify_hor(effective_lang).is_hidl()
    {
        return ServerSelection::NoServer;
    }

    if !policy.is_server_enabled(&spec.name) {
        return ServerSelection::Disabled {
            server_name: spec.name,
        };
    }

    // A stack can have a server that knows more of the same files. Without it the usual one is as good as before.
    if !added {
        let has_instead = catalog.servers().iter().any(|spec| spec.is_instead(&bare));
        let is_told = stacks::table().stacks.iter().any(|stack| stack.settings.contains_key(&spec.name));
        let stacks = if has_instead || is_told { stacks::around(&bare, workspace_roots) } else { Vec::new() };
        let mut servers = stacks.iter().flat_map(|stack| &stack.servers).filter_map(|name| catalog.server(name));
        let is_there = |spec: &LanguageServerSpec| super::places::place_of(policy.command_override(&spec.name).unwrap_or_else(|| catalog.command_for(spec))).is_some();
        if let Some(instead) = servers.find(|spec| spec.is_instead(&bare) && policy.is_server_enabled(&spec.name) && is_there(spec)) {
            spec = instead.clone();
        }
        for settings in stacks.iter().filter_map(|stack| stack.settings.get(&spec.name)) {
            spec.settings = Some(merge_json(spec.settings.take(), settings));
        }
    }

    // Apply per-server settings overlay on top of catalog defaults.
    if let Some(overlay) = policy.settings_overlay(&spec.name) {
        spec.settings = Some(merge_json(spec.settings.take(), overlay));
    }

    let mut command = policy
        .command_override(&spec.name)
        .unwrap_or_else(|| catalog.command_for(&spec))
        .to_owned();
    let root = server_root_for(&bare, workspace_roots, &spec);
    let solution = solution_for_root(&root, selected_solution, &spec);
    let needs_satisfied = root_satisfies_needs(&root, &spec);
    let located = if spec.name == HIDL_SERVER_NAME {
        // Explicit user override, otherwise embedded Hex itself (`<hex-ide> hidl lsp --stdio`).
        let found = resolve_hidl_binary(Some(command.as_str()));
        if let Some(path) = &found {
            command = path.to_string_lossy().into_owned();
            spec.args = crate::tools::hidl::with_embedded_prefix(path, spec.args);
        }
        found
    } else {
        let mut found = super::places::place_of(&command);
        if found.is_none()
            && command == super::java::SERVER
            && let Some((java, arguments)) = super::java::fetched_server(&root)
        {
            command = java.to_string_lossy().into_owned();
            spec.args = arguments;
            found = Some(java);
        }
        found
    };
    // First-party HIDL (`hidl.exe` module or embedded) auto-starts on any `.hor` file
    // (including standalone files without `project.hor`) unless the user explicitly disabled it.
    let trusted = if spec.name == HIDL_SERVER_NAME && located.is_some() {
        true
    } else {
        policy.trusts(&root)
    };

    ServerSelection::Selected {
        spec,
        command,
        root,
        solution,
        located,
        needs_satisfied,
        trusted,
    }
}

/// Deep-merges `overlay` JSON object over `base`, returning the merged value.
pub fn merge_json(base: Option<Value>, overlay: &Value) -> Value {
    match (base, overlay) {
        (Some(Value::Object(mut b)), Value::Object(o)) => {
            for (k, v) in o {
                let existing = b.remove(k);
                b.insert(k.clone(), merge_json(existing, v));
            }
            Value::Object(b)
        }
        (_, other) => other.clone(),
    }
}

/// Creates a clean `Map` entry helper for future server settings updates.
pub fn set_nested_setting(root: &mut Value, dotted_path: &str, value: Value) {
    let parts: Vec<&str> = dotted_path.split('.').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return;
    }
    if !root.is_object() {
        *root = Value::Object(Map::new());
    }
    let mut cur = root;
    for part in &parts[..parts.len() - 1] {
        let obj = match cur {
            Value::Object(map) => map,
            _ => return,
        };
        cur = obj
            .entry((*part).to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !cur.is_object() {
            *cur = Value::Object(Map::new());
        }
    }
    if let Value::Object(map) = cur {
        map.insert(parts[parts.len() - 1].to_owned(), value);
    }
}

fn normalize_slashes(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let trimmed = s.trim_end_matches('/');
    if cfg!(windows) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_owned()
    }
}

fn simple_glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_p: Option<usize> = None;
    let mut star_t = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stack_brings_its_own_servers_along() {
        let folder = tempfile::tempdir().expect("a folder");
        let shop = folder.path().join("shop");
        std::fs::create_dir_all(shop.join("src")).expect("a folder");
        let depends = |on: &str| std::fs::write(shop.join("package.json"), format!(r#"{{ "dependencies": {{ {on} }} }}"#)).expect("a file");
        let roots = [folder.path().to_path_buf()];
        // Any program that is there stands for the server.
        let program = std::env::current_exe().expect("this test").to_string_lossy().into_owned();
        let mut catalog = ServerCatalog::new();
        let policy = ServerPolicy::default();
        let chosen = |catalog: &ServerCatalog, file: &str| match select_server(catalog, &policy, &shop.join(file), &roots, None, None) {
            ServerSelection::Selected { spec, .. } => spec,
            other => panic!("{other:?}"),
        };
        depends(r#""vue": "^3""#);
        assert_eq!(chosen(&catalog, "src/App.vue").name, "vue");
        catalog.set_command_override("vtsls", program);
        assert_eq!(chosen(&catalog, "src/main.ts").name, "vtsls", "it knows what a component is");
        depends(r#""react-dom": "^19", "tailwindcss": "^4""#);
        assert_eq!(chosen(&catalog, "src/main.ts").name, "typescript");
        let css = chosen(&catalog, "src/style.css").settings.expect("settings");
        assert_eq!(css["css"]["lint"]["unknownAtRules"], "ignore", "`@theme` is one of Tailwind");
        assert_eq!(css["css"]["validate"], true);
        depends(r#""react-dom": "^19""#);
        assert!(chosen(&catalog, "src/style.css").settings.expect("settings")["css"].get("lint").is_none());
    }

    #[test]
    fn a_tailwind_project_routes_html_to_its_tailwind_server() {
        let folder = tempfile::tempdir().expect("a project folder");
        let package = include_str!("../new_project/files/html/tailwind/package.json.tpl").replace("{{kebab}}", "tailwind-page");
        std::fs::write(folder.path().join("package.json"), package).expect("the template package");
        let page = folder.path().join("index.html");
        let mut tools = crate::tools::Tools::new();
        tools.set_workspace_roots(Some(folder.path().to_path_buf()), Vec::new());
        let beside = tools.servers_beside(&page);
        let languages: Vec<_> = beside.iter().map(|spec| (spec.name.as_str(), spec.language_id_for(&page))).collect();
        assert_eq!(languages, [("tailwind", "html")]);
    }
}
