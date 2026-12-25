//! Data model, bidirectional `project.hor` parser/serializer, and project scaffolder.

use std::fs;
use std::path::{Path, PathBuf};

mod fields;
mod game2d;
mod game3d;
#[cfg(test)]
mod play_tests;
pub mod samples;

/// Starter project templates shown in the New Project wizard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ProjectTemplate {
    DesktopApp,
    #[default]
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
        Self::Scene2d,
        Self::Scene3d,
        Self::DesktopApp,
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
            Self::DesktopApp => "Desktop App",
            Self::Scene2d => "2D Game",
            Self::Scene3d => "3D Game",
            Self::CliScript => "Terminal Program",
            Self::Library => "Library",
            Self::SampleSuperSolstice => "Super Solstice",
            Self::SampleRadHorizonRacer => "Rad Horizon Racer",
            Self::SampleSolsticeDungeon => "Solstice Dungeon",
        }
    }

    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Self::DesktopApp => "Window",
            Self::Scene2d => "Ready to play",
            Self::Scene3d => "Ready to play",
            Self::CliScript => "Text",
            Self::Library => "Code",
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
                "A window with buttons and text.\nBuilds into a program of its own."
            }
            Self::Scene2d => {
                "A hero who walks and jumps, ground and coins.\nPress Play and build on."
            }
            Self::Scene3d => {
                "A yard of blocks, a player who walks and jumps,\ncoins and a gate. Press Play and build on."
            }
            Self::CliScript => {
                "A program without a window that runs in the\nterminal. Reads files and writes text."
            }
            Self::Library => {
                "Code that other projects use, with tests.\nNothing to run by itself."
            }
            Self::SampleSuperSolstice => "Run, jump on enemies, hit blocks\nfor coins and throw fireballs.",
            Self::SampleRadHorizonRacer => {
                "Race along the coast, over hills\nand past traffic, with turbo."
            }
            Self::SampleSolsticeDungeon => "Dash combat, torches, and enemies\nthat find their way to you.",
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
        }
    }
}

/// Reads the fields of a `project.hor` that Hex has a place for into [`HidlProjectManifest`].
#[must_use]
pub fn parse_project_hor(source: &str) -> HidlProjectManifest {
    let get = |group: &str, name: &str| fields::get(source, group, name).map(|value| value.trim_matches('"'));
    let text = |group: &str, name: &str, usual: String| get(group, name).map_or(usual, str::to_owned);
    let number = |group: &str, name: &str, usual: u32| get(group, name).and_then(|value| value.parse().ok()).unwrap_or(usual);
    let flag = |group: &str, name: &str, usual: bool| get(group, name).map_or(usual, |value| parse_bool(value, usual));
    let usual = HidlProjectManifest::default();
    let (caps, window) = (usual.capabilities, usual.window);
    HidlProjectManifest {
        name: text("", "name", usual.name),
        version: text("", "version", usual.version),
        entry: text("", "entry", String::new()),
        namespace: text("", "namespace", usual.namespace),
        authors: text("", "authors", usual.authors),
        icon: text("", "icon", usual.icon),
        typing: get("", "typing").map_or(usual.typing, TypingMode::from_str_name),
        profile: get("", "profile").map_or(usual.profile, ExecutionProfile::from_str_name),
        timeline_ticks: number("", "timeline_ticks", usual.timeline_ticks).clamp(60, 10_000),
        digest_every: number("", "digest_every", usual.digest_every).clamp(1, 120),
        capabilities: Capabilities {
            std_core: flag("capabilities", "std_core", caps.std_core),
            std_sys_fs_read: flag("capabilities", "std_sys_fs_read", caps.std_sys_fs_read),
            std_sys_fs_write: flag("capabilities", "std_sys_fs_write", caps.std_sys_fs_write),
            std_sys_time: flag("capabilities", "std_sys_time", caps.std_sys_time),
            std_sys_log: flag("capabilities", "std_sys_log", caps.std_sys_log),
            horizon_ui_window: flag("capabilities", "horizon_ui_window", caps.horizon_ui_window),
            deterministic_rng_seed: get("capabilities", "rng_seed").map_or(caps.deterministic_rng_seed, |seed| seed.parse().ok()),
        },
        window: WindowDefaults {
            width: number("window", "width", window.width).max(240),
            height: number("window", "height", window.height).max(180),
            title: text("window", "title", window.title),
            resizable: flag("window", "resizable", window.resizable),
            dark_chrome: flag("window", "dark_chrome", window.dark_chrome),
        },
        asset_globs: text("", "assets", usual.asset_globs),
        locale_globs: text("", "locales", usual.locale_globs),
        theme: text("", "theme", usual.theme),
    }
}

/// The text of a `project.hor` with what was changed from `before` to `after`. What the window doesn't show stays, and so does what
/// somebody else changed in the file since `before` was read from it.
pub fn edit_project_hor(source: &str, before: &HidlProjectManifest, after: &HidlProjectManifest) -> Result<String, String> {
    if !fields::is_whole(source) {
        return Err("it has no project that can be read to its end. Repair it in the editor first".to_owned());
    }
    let mut out = source.to_owned();
    for (old, (group, name, value)) in written(before).into_iter().zip(written(after)) {
        // The window has no way to take the entry of a project away.
        if old.2 != value && !value.is_empty() {
            out = fields::set(&out, group, name, &value).ok_or_else(|| format!("{name} can't be changed in it"))?;
        }
    }
    Ok(out)
}

fn parse_bool(s: &str, fallback: bool) -> bool {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" => true,
        "false" => false,
        _ => fallback,
    }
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

/// All fields as they stand in the file: the group or nothing, the name and the text of the value. A library has no entry, so that
/// value is empty.
fn written(m: &HidlProjectManifest) -> [(&'static str, &'static str, String); 25] {
    let quoted = |text: &str| format!("\"{text}\"");
    let namespace = normalize_namespace(&m.namespace);
    let entry = match m.entry.trim() {
        "" => String::new(),
        entry => normalize_entry(entry, &namespace),
    };
    let (caps, window) = (&m.capabilities, &m.window);
    [
        ("", "name", quoted(&m.name)),
        ("", "namespace", namespace),
        ("", "version", normalize_version(&m.version)),
        ("", "entry", entry),
        ("", "authors", quoted(&m.authors)),
        ("", "icon", quoted(&m.icon)),
        ("", "typing", m.typing.as_str().to_owned()),
        ("", "profile", m.profile.as_str().to_owned()),
        ("", "timeline_ticks", m.timeline_ticks.to_string()),
        ("", "digest_every", m.digest_every.to_string()),
        ("", "theme", quoted(&m.theme)),
        ("", "assets", quoted(&m.asset_globs)),
        ("", "locales", quoted(&m.locale_globs)),
        ("capabilities", "std_core", caps.std_core.to_string()),
        ("capabilities", "std_sys_fs_read", caps.std_sys_fs_read.to_string()),
        ("capabilities", "std_sys_fs_write", caps.std_sys_fs_write.to_string()),
        ("capabilities", "std_sys_time", caps.std_sys_time.to_string()),
        ("capabilities", "std_sys_log", caps.std_sys_log.to_string()),
        ("capabilities", "horizon_ui_window", caps.horizon_ui_window.to_string()),
        ("capabilities", "rng_seed", caps.deterministic_rng_seed.map_or_else(|| "none".to_owned(), |seed| seed.to_string())),
        ("window", "title", quoted(&window.title)),
        ("window", "width", window.width.to_string()),
        ("window", "height", window.height.to_string()),
        ("window", "resizable", window.resizable.to_string()),
        ("window", "dark_chrome", window.dark_chrome.to_string()),
    ]
}

/// A new `project.hor`, as `hidl-compiler::packages::parse_manifest` reads it.
#[must_use]
pub fn serialize_project_hor(m: &HidlProjectManifest) -> String {
    let mut out = "// HIDL v1 Project Manifest (managed by Hex)\nproject {\n".to_owned();
    let mut open = "";
    for (group, name, value) in written(m).into_iter().filter(|(.., value)| !value.is_empty()) {
        if group != open {
            out += if open.is_empty() { "" } else { "    },\n" };
            out += &format!("    {group}: {{\n");
            open = group;
        }
        let indent = if group.is_empty() { "    " } else { "        " };
        out += &format!("{indent}{name}: {value},\n");
    }
    out + "    },\n}\n"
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
                r#"namespace {ns};

func main(args: list<text>): int {{
    let app_state = core.ui.state(new {{ count: 0 }});
    let root = core.ui.stack(new {{
        id: "root",
        direction: "vertical",
        spacing: 12,
        padding: 20,
        children: [
            core.ui.label(new {{ text: "{clean_name} — Horizon.UI App", bold: true }}),
            core.ui.button(new {{ id: "inc_btn", text: "Increment" }}),
        ],
    }});
    let win = core.ui.window(new {{
        title: "{clean_name}",
        width: {w},
        height: {h},
        resizable: true,
        root: root,
    }});
    core.ui.run(win)
}}
"#,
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
                r#"namespace {ns};

func main(args: list<text>): int {{
    let _ = args;
    0
}}
"#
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
    layers: [ground, actors, pickups],
    tags: [player, pickup, hazard],
    actions: {
        open_map: [M, Pad.Y],
    },
    keep: true,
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

        let saved = edit_project_hor(original, &parse_project_hor(original), &manifest).expect("a whole project");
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
        assert!(saved.contains("layers: [ground, actors, pickups],"));
        assert!(saved.contains("tags: [player, pickup, hazard],"));
        assert!(saved.contains("open_map: [M, Pad.Y],"));
        assert!(saved.contains("keep: true,"));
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

    fn scripts_in(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                scripts_in(&path, found);
            } else if path.extension().is_some_and(|end| end == "hor") {
                found.push(path);
            }
        }
    }

    #[test]
    fn every_file_of_a_new_project_is_as_the_formatter_writes_it() {
        let parent = std::env::temp_dir().join(format!("hex-new-formatted-{}", std::process::id()));
        let _ = fs::remove_dir_all(&parent);
        fs::create_dir_all(&parent).expect("a temporary folder");
        let mut wrong = vec![];
        for template in ProjectTemplate::ALL.into_iter().chain(ProjectTemplate::SAMPLES) {
            for typing in TypingMode::ALL {
                let name = format!("{template:?} {}", typing.as_str());
                let (root, _) = scaffold_project(template, &parent, &name, "Starter", typing, "Aero Dark").expect(&name);
                let mut files = vec![];
                scripts_in(&root, &mut files);
                assert!(files.contains(&root.join("project.hor")), "{name}");
                for path in files {
                    let text = fs::read_to_string(&path).expect("a text");
                    let shown = path.strip_prefix(&parent).expect("below it").display();
                    // The formatter leaves a file with a mistake as it is, which would count as well written.
                    let parsed = hidl_syntax::parse(&text, hidl_syntax::ParseOptions { retain_trivia: true });
                    if let Some(error) = parsed.errors.first() {
                        wrong.push(format!("{shown}: {}", error.message));
                        continue;
                    }
                    let formatted = hidl_syntax::format(&parsed.ast);
                    if formatted != text {
                        let same = text.lines().zip(formatted.lines()).take_while(|(is, wanted)| is == wanted).count();
                        let [is, wanted] = [&text, &formatted].map(|text| text.lines().nth(same).unwrap_or("the end"));
                        wrong.push(format!("{shown}:{}: {is:?} instead of {wanted:?}", same + 1));
                    }
                }
            }
        }
        let _ = fs::remove_dir_all(&parent);
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_save_changes_nothing_that_was_not_changed() {
        let original = "// Mine.\r\nproject {\r\n    name: \"Yard\", // the name\r\n    namespace: Yard,\r\n    version: 1.0.0,\r\n    typing: checked,\r\n    \
            lints: { unused: deny },\r\n    save_folder: \"yard\",\r\n    options: { title: \"no window\", trace: false },\r\n    \
            window: { width: 800, title: \"A {yard}\" }\r\n}\r\n\r\nfunc build() { let project = 1; }\r\n";
        let opened = parse_project_hor(original);
        assert_eq!((opened.window.width, opened.window.title.as_str(), opened.entry.as_str()), (800, "A {yard}", ""));
        assert_eq!(edit_project_hor(original, &opened, &opened).as_deref(), Ok(original));

        let mut after = opened.clone();
        after.typing = TypingMode::Strict;
        after.window.height = 600;
        after.capabilities.std_sys_fs_read = true;
        // Somebody else has changed the file since.
        let since = original.replace("unused: deny", "unused: warn").replace("1.0.0", "1.1.0");
        let expected = since
            .replace("typing: checked", "typing: strict")
            .replace("\"A {yard}\" }\r\n}", "\"A {yard}\", \r\n        height: 600,\r\n    },\r\n    capabilities: {\r\n        std_sys_fs_read: true,\r\n    },\r\n}");
        let saved = edit_project_hor(&since, &opened, &after).expect("a whole project");
        assert_eq!(saved, expected);
        assert_eq!(parse_project_hor(&saved), HidlProjectManifest { version: "1.1.0".to_owned(), ..after.clone() });
        for broken in ["", "project {\n    name: \"Yard\",\n", "func build() {}\n"] {
            assert!(edit_project_hor(broken, &opened, &after).is_err(), "{broken}");
        }
    }
}
