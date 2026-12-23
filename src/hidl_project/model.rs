//! Data model, bidirectional `project.hor` parser/serializer, and project scaffolder.

use std::fs;
use std::path::{Path, PathBuf};

mod game2d;
mod game3d;
#[cfg(test)]
mod play_tests;
pub mod samples;

/// Starter project templates shown in the New HIDL Project wizard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ProjectTemplate {
    #[default]
    DesktopApp,
    Scene2d,
    Scene3d,
    CliScript,
    Library,
    SampleSuperSolstice,
    SampleRadHorizonRacer,
    SampleSolsticeDungeon,
}

impl ProjectTemplate {
    /// The starter templates, three in the first row of cards and two below.
    pub const ALL: [Self; 5] = [
        Self::DesktopApp,
        Self::Scene2d,
        Self::Scene3d,
        Self::CliScript,
        Self::Library,
    ];

    /// Bundled sample game templates shown in the lower sample strip.
    pub const SAMPLES: [Self; 3] = [
        Self::SampleSuperSolstice,
        Self::SampleRadHorizonRacer,
        Self::SampleSolsticeDungeon,
    ];

    #[must_use]
    pub const fn sample_slug(self) -> Option<&'static str> {
        match self {
            Self::SampleSuperSolstice => Some("super_solstice"),
            Self::SampleRadHorizonRacer => Some("rad_horizon_racer"),
            Self::SampleSolsticeDungeon => Some("solstice_dungeon"),
            _ => None,
        }
    }

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::DesktopApp => "Horizon.UI Desktop App",
            Self::Scene2d => "2D Game",
            Self::Scene3d => "3D Game",
            Self::CliScript => "CLI / Automation Script",
            Self::Library => "HIDL Library / Package",
            Self::SampleSuperSolstice => "Super Solstice",
            Self::SampleRadHorizonRacer => "Rad Horizon Racer",
            Self::SampleSolsticeDungeon => "Solstice Dungeon",
        }
    }

    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Self::DesktopApp => "GUI · .exe",
            Self::Scene2d => "Ready to play",
            Self::Scene3d => "Ready to play",
            Self::CliScript => "std/sys",
            Self::Library => "Package",
            Self::SampleSuperSolstice => "Platformer",
            Self::SampleRadHorizonRacer => "Pseudo-3D",
            Self::SampleSolsticeDungeon => "Action RPG",
        }
    }

    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::DesktopApp => "\u{25A3}",
            Self::Scene2d => "\u{25B6}",
            Self::Scene3d => "\u{25C6}",
            Self::CliScript => ">_",
            Self::Library => "{}",
            Self::SampleSuperSolstice => "\u{2605}",
            Self::SampleRadHorizonRacer => "\u{2691}",
            Self::SampleSolsticeDungeon => "\u{2694}",
        }
    }

    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::DesktopApp => {
                "Pure-Rust Horizon.UI widgets with live state.\nBuilds into a standalone native .exe."
            }
            Self::Scene2d => {
                "Player prefab, scene, coins and a HIDL script.\nPress Play or open it in the Engine."
            }
            Self::Scene3d => {
                "A yard of blocks, a player who walks and jumps,\ncoins and a gate. Press Play and build on."
            }
            Self::CliScript => {
                "Entry point func main(args: list<text>): int.\nUses capability-gated std/sys modules."
            }
            Self::Library => {
                "Reusable HIDL module with smoke tests.\nShare shapes, helpers, and macros cleanly."
            }
            Self::SampleSuperSolstice => "Coyote-time jumping, stomps,\n? coin blocks & fireballs.",
            Self::SampleRadHorizonRacer => {
                "OutRun perspective road, hills,\npalms, traffic & turbo."
            }
            Self::SampleSolsticeDungeon => "Dash combat, torches & off-thread\nthread func A* AI.",
        }
    }

    #[must_use]
    pub const fn entry_file(self) -> &'static str {
        match self {
            Self::DesktopApp => "src/app.hor",
            Self::Scene2d => "scripts/PlayerController.hor",
            Self::Scene3d => "scenes/Main.scene.hor",
            Self::CliScript => "src/main.hor",
            Self::Library => "src/lib.hor",
            Self::SampleSuperSolstice => "scenes/World1_1.scene.hor",
            Self::SampleRadHorizonRacer => "scenes/CoastHighway.scene.hor",
            Self::SampleSolsticeDungeon => "scenes/Dungeon1.scene.hor",
        }
    }
}

/// HIDL typing enforcement mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypingMode {
    Loose,
    #[default]
    Gradual,
    Strict,
}

impl TypingMode {
    pub const ALL: [Self; 3] = [Self::Loose, Self::Gradual, Self::Strict];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Loose => "loose",
            Self::Gradual => "checked",
            Self::Strict => "strict",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Loose => "Loose",
            Self::Gradual => "Gradual",
            Self::Strict => "Strict",
        }
    }

    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Loose => "Rapid prototyping; inferred values and flexible assignments.",
            Self::Gradual => "Typed boundaries with opt-in inference inside function bodies.",
            Self::Strict => "Full static type and unit checking across every declaration.",
        }
    }

    #[must_use]
    pub fn from_str_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "loose" => Self::Loose,
            "strict" => Self::Strict,
            "checked" | "gradual" => Self::Gradual,
            _ => Self::Gradual,
        }
    }
}

/// Execution profile for HIDL runs and builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecutionProfile {
    #[default]
    DebugVm,
    DevJit,
    ReleaseAot,
}

impl ExecutionProfile {
    pub const ALL: [Self; 3] = [Self::DebugVm, Self::DevJit, Self::ReleaseAot];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DebugVm => "debug_vm",
            Self::DevJit => "dev_jit",
            Self::ReleaseAot => "release_aot",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::DebugVm => "Debug VM + Full Time-Travel",
            Self::DevJit => "Dev Cranelift JIT",
            Self::ReleaseAot => "Release Production AOT",
        }
    }

    #[must_use]
    pub fn from_str_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "dev_jit" | "jit" => Self::DevJit,
            "release_aot" | "aot" | "release" => Self::ReleaseAot,
            _ => Self::DebugVm,
        }
    }
}

/// Capability sandbox grants written to `project.hor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    pub std_core: bool,
    pub std_sys_fs_read: bool,
    pub std_sys_fs_write: bool,
    pub std_sys_time: bool,
    pub std_sys_log: bool,
    pub horizon_ui_window: bool,
    pub deterministic_rng_seed: Option<u64>,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            std_core: true,
            std_sys_fs_read: false,
            std_sys_fs_write: false,
            std_sys_time: true,
            std_sys_log: true,
            horizon_ui_window: true,
            deterministic_rng_seed: Some(1337),
        }
    }
}

/// Window & Horizon.UI defaults for desktop apps and interactive scenes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowDefaults {
    pub width: u32,
    pub height: u32,
    pub title: String,
    pub resizable: bool,
    pub dark_chrome: bool,
}

impl Default for WindowDefaults {
    fn default() -> Self {
        Self {
            width: 1024,
            height: 680,
            title: "HIDL App".to_owned(),
            resizable: true,
            dark_chrome: true,
        }
    }
}

/// Full visual representation of a HIDL v1 `project.hor` manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidlProjectManifest {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub namespace: String,
    pub authors: String,
    pub icon: String,
    pub typing: TypingMode,
    pub profile: ExecutionProfile,
    pub timeline_ticks: u32,
    pub digest_every: u32,
    pub capabilities: Capabilities,
    pub window: WindowDefaults,
    pub asset_globs: String,
    pub locale_globs: String,
    pub theme: String,
    /// Preserved trailing comments or custom `build(b: Build) { ... }` blocks.
    pub preserved_tail: String,
    /// Extra `project { ... }` entries kept verbatim, one per line: the game keys of a 2D project
    /// (`entry_scene`, `layers`, ...) that the form does not edit.
    pub extra_fields: String,
}

impl Default for HidlProjectManifest {
    fn default() -> Self {
        Self {
            name: "my_hidl_app".to_owned(),
            version: "0.1.0".to_owned(),
            entry: "src/app.hor".to_owned(),
            namespace: "App".to_owned(),
            authors: String::new(),
            icon: String::new(),
            typing: TypingMode::Gradual,
            profile: ExecutionProfile::DebugVm,
            timeline_ticks: 1200,
            digest_every: 1,
            capabilities: Capabilities::default(),
            window: WindowDefaults::default(),
            asset_globs: "assets/**".to_owned(),
            locale_globs: "locales/*.hor".to_owned(),
            theme: "Aero Dark".to_owned(),
            preserved_tail: String::new(),
            extra_fields: String::new(),
        }
    }
}

/// Reads a `project.hor` string into [`HidlProjectManifest`], keeping any custom `build(...)`
/// block or trailing comments verbatim in `preserved_tail`.
#[must_use]
pub fn parse_project_hor(source: &str) -> HidlProjectManifest {
    let mut m = HidlProjectManifest {
        entry: String::new(),
        ..HidlProjectManifest::default()
    };
    let mut tail_lines = Vec::new();
    let mut extra_lines: Vec<&str> = Vec::new();
    let mut in_tail = false;
    let mut extra_depth: i32 = 0;

    for raw in source.lines() {
        let line = raw.trim();
        if in_tail || line.starts_with("func build(") || line.starts_with("build(") {
            in_tail = true;
            tail_lines.push(raw);
            continue;
        }
        if extra_depth > 0 {
            extra_lines.push(line);
            extra_depth += brace_bracket_delta(line);
            if extra_depth < 0 {
                extra_depth = 0;
            }
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim().trim_end_matches(',').trim();
        let unquoted = val.trim_matches('"');
        match key {
            "name" => m.name = unquoted.to_owned(),
            "version" => m.version = unquoted.to_owned(),
            "entry" => m.entry = unquoted.to_owned(),
            "namespace" => m.namespace = unquoted.to_owned(),
            "authors" => m.authors = unquoted.to_owned(),
            "icon" => m.icon = unquoted.to_owned(),
            "typing" => m.typing = TypingMode::from_str_name(unquoted),
            "profile" => m.profile = ExecutionProfile::from_str_name(unquoted),
            "timeline_ticks" => {
                if let Ok(n) = unquoted.parse::<u32>() {
                    m.timeline_ticks = n.clamp(60, 10_000);
                }
            }
            "digest_every" => {
                if let Ok(n) = unquoted.parse::<u32>() {
                    m.digest_every = n.clamp(1, 120);
                }
            }
            "std_core" => m.capabilities.std_core = parse_bool(unquoted, m.capabilities.std_core),
            "std_sys_fs_read" => {
                m.capabilities.std_sys_fs_read =
                    parse_bool(unquoted, m.capabilities.std_sys_fs_read)
            }
            "std_sys_fs_write" => {
                m.capabilities.std_sys_fs_write =
                    parse_bool(unquoted, m.capabilities.std_sys_fs_write)
            }
            "std_sys_time" => {
                m.capabilities.std_sys_time = parse_bool(unquoted, m.capabilities.std_sys_time)
            }
            "std_sys_log" => {
                m.capabilities.std_sys_log = parse_bool(unquoted, m.capabilities.std_sys_log)
            }
            "horizon_ui_window" => {
                m.capabilities.horizon_ui_window =
                    parse_bool(unquoted, m.capabilities.horizon_ui_window)
            }
            "rng_seed" => {
                m.capabilities.deterministic_rng_seed = unquoted.parse::<u64>().ok();
            }
            "width" => {
                if let Ok(w) = unquoted.parse::<u32>() {
                    m.window.width = w.max(240);
                }
            }
            "height" => {
                if let Ok(h) = unquoted.parse::<u32>() {
                    m.window.height = h.max(180);
                }
            }
            "title" => m.window.title = unquoted.to_owned(),
            "resizable" => m.window.resizable = parse_bool(unquoted, m.window.resizable),
            "dark_chrome" => m.window.dark_chrome = parse_bool(unquoted, m.window.dark_chrome),
            "assets" => m.asset_globs = unquoted.to_owned(),
            "locales" => m.locale_globs = unquoted.to_owned(),
            "theme" => m.theme = unquoted.to_owned(),
            key if game2d::KEPT_KEYS.contains(&key) => {
                extra_lines.push(line);
                let delta = brace_bracket_delta(val);
                if delta > 0 {
                    extra_depth = delta;
                }
            }
            _ => {}
        }
    }
    m.extra_fields = extra_lines.join("\n");
    m.preserved_tail = tail_lines.join("\n");
    m
}

fn parse_bool(s: &str, fallback: bool) -> bool {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" => true,
        "false" => false,
        _ => fallback,
    }
}

fn brace_bracket_delta(s: &str) -> i32 {
    let mut in_str = false;
    let mut escaped = false;
    let mut delta = 0i32;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_str => escaped = true,
            '"' => in_str = !in_str,
            '{' | '[' if !in_str => delta += 1,
            '}' | ']' if !in_str => delta -= 1,
            _ => {}
        }
    }
    delta
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_qualified_path(s: &str, min_segments: usize) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() >= min_segments && parts.iter().all(|p| is_ident(p))
}

fn normalize_namespace(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    if is_qualified_path(trimmed, 1) {
        trimmed.to_owned()
    } else {
        "App".to_owned()
    }
}

fn normalize_version(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    let mut parts = trimmed.split('.');
    if let (Some(a), Some(b), Some(c), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
        && a.parse::<u32>().is_ok()
        && b.parse::<u32>().is_ok()
        && c.parse::<u32>().is_ok()
    {
        return format!("{a}.{b}.{c}");
    }
    "0.1.0".to_owned()
}

fn normalize_entry(raw: &str, namespace: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    if is_qualified_path(trimmed, 2) {
        trimmed.to_owned()
    } else {
        format!("{namespace}.main")
    }
}

/// Serializes [`HidlProjectManifest`] back to valid HIDL v1 `project.hor` syntax accepted by
/// `hidl-compiler::packages::parse_manifest`: quoted `name`, bare dotted `namespace`, bare
/// three-part `version`, bare qualified `entry`, bare `typing` mode, and preserved game keys.
#[must_use]
pub fn serialize_project_hor(m: &HidlProjectManifest) -> String {
    let namespace = normalize_namespace(&m.namespace);
    let version = normalize_version(&m.version);
    // A library has none.
    let entry = match m.entry.trim() {
        "" => String::new(),
        entry => format!("    entry: {},\n", normalize_entry(entry, &namespace)),
    };
    let seed = m
        .capabilities
        .deterministic_rng_seed
        .map_or_else(|| "none".to_owned(), |s| s.to_string());
    let mut out = format!(
        "// HIDL v1 Project Manifest (managed by Hex)\n\
project {{\n\
    name: \"{name}\",\n\
    namespace: {namespace},\n\
    version: {version},\n\
{entry}\
    authors: \"{authors}\",\n\
    icon: \"{icon}\",\n\
    typing: {typing},\n\
    profile: {profile},\n\
    timeline_ticks: {ticks},\n\
    digest_every: {digest},\n\
    theme: \"{theme}\",\n\
    assets: \"{assets}\",\n\
    locales: \"{locales}\",\n\
{extra}    capabilities: {{\n\
        std_core: {std_core},\n\
        std_sys_fs_read: {fs_read},\n\
        std_sys_fs_write: {fs_write},\n\
        std_sys_time: {sys_time},\n\
        std_sys_log: {sys_log},\n\
        horizon_ui_window: {ui_win},\n\
        rng_seed: {seed},\n\
    }},\n\
    window: {{\n\
        title: \"{win_title}\",\n\
        width: {win_w},\n\
        height: {win_h},\n\
        resizable: {resizable},\n\
        dark_chrome: {dark_chrome},\n\
    }},\n\
}}\n",
        name = m.name,
        version = version,
        entry = entry,
        namespace = namespace,
        authors = m.authors,
        icon = m.icon,
        typing = m.typing.as_str(),
        profile = m.profile.as_str(),
        ticks = m.timeline_ticks,
        digest = m.digest_every,
        theme = m.theme,
        extra = extra_fields(&m.extra_fields),
        assets = m.asset_globs,
        locales = m.locale_globs,
        std_core = m.capabilities.std_core,
        fs_read = m.capabilities.std_sys_fs_read,
        fs_write = m.capabilities.std_sys_fs_write,
        sys_time = m.capabilities.std_sys_time,
        sys_log = m.capabilities.std_sys_log,
        ui_win = m.capabilities.horizon_ui_window,
        seed = seed,
        win_title = m.window.title,
        win_w = m.window.width,
        win_h = m.window.height,
        resizable = m.window.resizable,
        dark_chrome = m.window.dark_chrome,
    );
    if !m.preserved_tail.trim().is_empty() {
        out.push('\n');
        out.push_str(m.preserved_tail.trim_end());
        out.push('\n');
    }
    out
}

/// The preserved game keys as indented `project { ... }` lines, each ending in a newline.
fn extra_fields(fields: &str) -> String {
    fields
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| format!("    {line}\n"))
        .collect()
}

/// Scaffolds a new HIDL v1 project on disk, returning `(project_root, entry_file_path)`.
pub fn scaffold_project(
    template: ProjectTemplate,
    parent_dir: &Path,
    name: &str,
    namespace: &str,
    typing: TypingMode,
    theme: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err("Project name cannot be empty.".to_owned());
    }
    if let Some(c) = clean_name.chars().find(|c| c.is_control() || r#"/\:*?"<>|"#.contains(*c)) {
        return Err(format!("A project name can't have {c} in it."));
    }
    let root = parent_dir.join(clean_name);
    // What is there is somebody's work.
    if fs::read_dir(&root).is_ok_and(|mut inside| inside.next().is_some()) || root.is_file() {
        return Err(format!("There is already a {clean_name} in that folder. Choose another name."));
    }
    if let Some(slug) = template.sample_slug() {
        return samples::clone_sample(slug, parent_dir, clean_name, namespace);
    }
    if matches!(template, ProjectTemplate::Scene2d | ProjectTemplate::Scene3d) {
        let namespace = namespace.trim();
        let namespace = if namespace.is_empty() {
            "App"
        } else {
            namespace
        };
        fs::create_dir_all(&root)
            .map_err(|e| format!("Failed to create {}: {e}", root.display()))?;
        return match template {
            ProjectTemplate::Scene3d => game3d::scaffold(&root, clean_name, namespace, typing),
            _ => game2d::scaffold(&root, clean_name, namespace, typing),
        };
    }
    fs::create_dir_all(root.join("src"))
        .map_err(|e| format!("Failed to create {}: {e}", root.display()))?;

    let manifest = HidlProjectManifest {
        name: clean_name.to_owned(),
        entry: match template {
            ProjectTemplate::Library => String::new(),
            _ => template.entry_file().to_owned(),
        },
        namespace: if namespace.trim().is_empty() {
            "App".to_owned()
        } else {
            namespace.trim().to_owned()
        },
        typing,
        theme: theme.to_owned(),
        window: WindowDefaults {
            title: clean_name.to_owned(),
            ..WindowDefaults::default()
        },
        ..HidlProjectManifest::default()
    };
    fs::write(root.join("project.hor"), serialize_project_hor(&manifest))
        .map_err(|e| format!("Failed to write project.hor: {e}"))?;

    let ns = &manifest.namespace;
    match template {
        ProjectTemplate::DesktopApp => {
            fs::create_dir_all(root.join("layouts")).ok();
            let app_src = format!(
                "namespace {ns};\n\n\
func main(args: list<text>): int {{\n\
    let app_state = core.ui.state(new {{ count: 0 }});\n\
    let root = core.ui.stack(new {{\n\
        id: \"root\",\n\
        direction: \"vertical\",\n\
        spacing: 12,\n\
        padding: 20,\n\
        children: [\n\
            core.ui.label(new {{ text: \"{clean_name} — Horizon.UI App\", bold: true }}),\n\
            core.ui.button(new {{ id: \"inc_btn\", text: \"Increment\" }}),\n\
        ],\n\
    }});\n\
    let win = core.ui.window(new {{\n\
        title: \"{clean_name}\",\n\
        width: {w},\n\
        height: {h},\n\
        resizable: true,\n\
        root: root,\n\
    }});\n\
    core.ui.run(win)\n\
}}\n",
                w = manifest.window.width,
                h = manifest.window.height,
            );
            fs::write(root.join("src/app.hor"), app_src)
                .map_err(|e| format!("Failed to write src/app.hor: {e}"))?;
            fs::write(
                root.join("layouts/main.hor"),
                format!("namespace {ns}.Layouts;\n\nstruct MainLayout {{\n    padding: int = 20,\n    gap: int = 12,\n}}\n"),
            )
            .ok();
        }
        // Scaffolded above by `game2d`, `game3d` and `samples`.
        ProjectTemplate::Scene2d
        | ProjectTemplate::Scene3d
        | ProjectTemplate::SampleSuperSolstice
        | ProjectTemplate::SampleRadHorizonRacer
        | ProjectTemplate::SampleSolsticeDungeon => {}
        ProjectTemplate::CliScript => {
            let cli_src = format!(
                "namespace {ns};\n\n\
func main(args: list<text>): int {{\n\
    let _ = args;\n\
    0\n\
}}\n"
            );
            fs::write(root.join("src/main.hor"), cli_src)
                .map_err(|e| format!("Failed to write src/main.hor: {e}"))?;
        }
        ProjectTemplate::Library => {
            fs::create_dir_all(root.join("tests")).ok();
            let lib_src = format!(
                "namespace {ns};\n\n\
func add(a: int, b: int): int => a + b;\n"
            );
            fs::write(root.join("src/lib.hor"), lib_src)
                .map_err(|e| format!("Failed to write src/lib.hor: {e}"))?;
            fs::write(
                root.join("tests/smoke.hor"),
                format!("namespace {ns}.Tests;\n\nusing {ns};\n\nfunc test_add(): bool => add(2, 3) == 5;\n"),
            )
            .ok();
        }
    }

    let entry_path = root.join(template.entry_file());
    Ok((root, entry_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_edit_save_writes_valid_v2_project_hor() {
        let original = r#"// HIDL v1 Project Manifest (managed by Hex)
project {
    name: "Starter",
    namespace: Starter,
    version: 0.1.0,
    entry: Starter.main,
    typing: checked,
    entry_scene: "scenes/Main.scene.hor",
    tick_rate: 60,
    layers: [ground, actors, pickups],
    tags: [player, pickup, hazard],
    actions: [move_x, jump, fire],
    keep: true,
    workers: 4,
    uses: [fs],
    dependencies: {
        Other: "../other",
    },
    options: { trace: false },
    allow_loose: [Starter.Old],
    rust_plugins: ["tools"],
}
"#;
        let mut manifest = parse_project_hor(original);
        assert_eq!(manifest.name, "Starter");
        assert_eq!(manifest.namespace, "Starter");
        assert_eq!(manifest.version, "0.1.0");
        assert_eq!(manifest.entry, "Starter.main");
        assert_eq!(manifest.typing, TypingMode::Gradual);

        // Simulate user edits in HidlProjectConfigWindow.
        manifest.typing = TypingMode::Strict;
        manifest.capabilities.std_sys_fs_read = true;
        manifest.profile = ExecutionProfile::DevJit;

        let saved = serialize_project_hor(&manifest);
        assert!(saved.contains("name: \"Starter\","));
        assert!(saved.contains("namespace: Starter,"));
        assert!(saved.contains("version: 0.1.0,"));
        assert!(saved.contains("entry: Starter.main,"));
        assert!(saved.contains("typing: strict,"));
        assert!(saved.contains("profile: dev_jit,"));
        assert!(!saved.contains("namespace: \"Starter\""));
        assert!(!saved.contains("version: \"0.1.0\""));
        assert!(!saved.contains("entry: \"Starter.main\""));
        assert!(!saved.contains("typing: \"strict\""));
        assert!(saved.contains("entry_scene: \"scenes/Main.scene.hor\","));
        assert!(saved.contains("tick_rate: 60,"));
        assert!(saved.contains("layers: [ground, actors, pickups],"));
        assert!(saved.contains("tags: [player, pickup, hazard],"));
        assert!(saved.contains("actions: [move_x, jump, fire],"));
        assert!(saved.contains("keep: true,"));
        assert!(saved.contains("workers: 4,"));
        for kept in [
            "uses: [fs],",
            "Other: \"../other\",",
            "options: { trace: false },",
            "allow_loose: [Starter.Old],",
            "rust_plugins: [\"tools\"],",
        ] {
            assert!(saved.contains(kept), "{kept} is lost in {saved}");
        }
        assert!(saved.contains("std_sys_fs_read: true,"));

        // Re-parsing preserves every field cleanly.
        let reloaded = parse_project_hor(&saved);
        assert_eq!(reloaded.name, manifest.name);
        assert_eq!(reloaded.namespace, manifest.namespace);
        assert_eq!(reloaded.version, manifest.version);
        assert_eq!(reloaded.entry, manifest.entry);
        assert_eq!(reloaded.typing, TypingMode::Strict);
        assert_eq!(reloaded.profile, ExecutionProfile::DevJit);
        assert!(reloaded.capabilities.std_sys_fs_read);
        assert_eq!(reloaded.extra_fields.lines().count(), 14);
    }

    #[test]
    fn legacy_file_entry_normalizes_to_qualified_symbol() {
        let manifest = HidlProjectManifest {
            name: "my_app".to_owned(),
            namespace: "Game.Core".to_owned(),
            version: "1.2.3".to_owned(),
            entry: "src/app.hor".to_owned(),
            ..HidlProjectManifest::default()
        };
        let saved = serialize_project_hor(&manifest);
        assert!(saved.contains("namespace: Game.Core,"));
        assert!(saved.contains("version: 1.2.3,"));
        assert!(saved.contains("entry: Game.Core.main,"));
    }
}
