//! What new HIDL projects are written from, and single fields of a `project.hor`.

use std::fs;
use std::path::{Path, PathBuf};

mod fields;
pub(crate) mod game2d;
mod game3d;
#[cfg(test)]
pub(crate) mod play_tests;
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
    SampleForest,
    SampleBistro,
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

    /// Sample games shown in the lower sample strip.
    pub const SAMPLES: [Self; 5] = [
        Self::SampleSuperSolstice,
        Self::SampleRadHorizonRacer,
        Self::SampleSolsticeDungeon,
        Self::SampleForest,
        Self::SampleBistro,
    ];

    #[must_use]
    pub const fn sample_slug(self) -> Option<&'static str> {
        match self {
            Self::SampleSuperSolstice => Some("super_solstice"),
            Self::SampleRadHorizonRacer => Some("rad_horizon_racer"),
            Self::SampleSolsticeDungeon => Some("solstice_dungeon"),
            Self::SampleForest => Some("forest"),
            Self::SampleBistro => Some("bistro"),
            _ => None,
        }
    }

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::DesktopApp => "Desktop App",
            Self::Scene2d => "2D Game",
            Self::Scene3d => "3D Game",
            Self::CliScript => "Console App",
            Self::Library => "Library",
            Self::SampleSuperSolstice => "Super Solstice",
            Self::SampleRadHorizonRacer => "Rad Horizon Racer",
            Self::SampleSolsticeDungeon => "Solstice Dungeon",
            Self::SampleForest => "Forest",
            Self::SampleBistro => "Bistro",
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
            Self::SampleForest => "Landscape",
            Self::SampleBistro => "Destruction",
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
            Self::SampleForest => "\u{25B2}",
            Self::SampleBistro => "\u{25C8}",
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
            Self::SampleForest => "Walk through 14 km of hills, rivers\nand forest generated from a seed.",
            Self::SampleBistro => "Paris street at night in heavy rain,\nwith windows, glass and furniture that break.",
        }
    }

    #[must_use]
    pub const fn entry_file(self) -> &'static str {
        match self {
            Self::DesktopApp => "scripts/Main.hor",
            Self::Scene2d | Self::Scene3d => "scenes/Main.scene.hor",
            Self::CliScript => "src/main.hor",
            Self::Library => "src/lib.hor",
            Self::SampleSuperSolstice => "scenes/Level1.scene.hor",
            Self::SampleRadHorizonRacer => "scenes/CoastHighway.scene.hor",
            Self::SampleSolsticeDungeon => "scenes/Dungeon1.scene.hor",
            Self::SampleForest => "scenes/Forest.scene.hor",
            Self::SampleBistro => "scenes/Bistro.scene.hor",
        }
    }
}

/// HIDL typing enforcement mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypingMode {
    Loose,
    #[default]
    Checked,
    Strict,
}

impl TypingMode {
    pub const ALL: [Self; 3] = [Self::Loose, Self::Checked, Self::Strict];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Loose => "loose",
            Self::Checked => "checked",
            Self::Strict => "strict",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Loose => "Loose",
            Self::Checked => "Checked",
            Self::Strict => "Strict",
        }
    }
}

/// The text of the value of a field of the project itself.
pub(crate) fn project_field<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    fields::get(source, name)
}

/// The file with `value` as the value of a field of the project itself. `None` if it has no project that can be read to its end.
pub(crate) fn set_project_field(source: &str, name: &str, value: &str) -> Option<String> {
    fields::set(source, name, value)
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

/// The `project.hor` of a new project that is no game. Nobody starts a library, so it has no entry.
fn project_source(name: &str, namespace: &str, has_entry: bool, typing: TypingMode) -> String {
    let entry = if has_entry { format!("    entry: {namespace}.main,\n") } else { String::new() };
    let (name, typing) = (horizon_hidl::write_value(&horizon_hidl::Value::String(name.to_owned())), typing.as_str());
    format!("project {{\n    name: {name},\n    namespace: {namespace},\n    version: 0.1.0,\n{entry}    typing: {typing},\n}}\n")
}

/// The app that `hidl new --app` begins with, so that there is one of them to keep right. It calls itself `Starter` there.
const APP: [(&str, &str); 3] = [
    ("scripts/Main.hor", include_str!("../../../hidl/rust/crates/hidl-services/templates/app/scripts/Main.hor")),
    ("scripts/Tests.hor", include_str!("../../../hidl/rust/crates/hidl-services/templates/app/scripts/Tests.hor")),
    ("layouts/main.layout.hor", include_str!("../../../hidl/rust/crates/hidl-services/templates/app/layouts/main.layout.hor")),
];

fn desktop_app(root: PathBuf, name: &str, namespace: &str, typing: TypingMode) -> Result<(PathBuf, PathBuf), String> {
    let quoted = horizon_hidl::write_value(&horizon_hidl::Value::String(name.to_owned()));
    let own = |text: &str| text.split("\"Starter\"").map(|part| part.replace("Starter", namespace)).collect::<Vec<_>>().join(&quoted);
    let project = ("project.hor", project_source(name, namespace, true, typing));
    for (path, text) in std::iter::once(project).chain(APP.map(|(path, text)| (path, own(text)))) {
        let path = root.join(path);
        let failed = |error: std::io::Error| format!("Failed to write {}: {error}", path.display());
        path.parent().map_or(Ok(()), fs::create_dir_all).map_err(failed)?;
        fs::write(&path, text).map_err(failed)?;
    }
    let opens = root.join(ProjectTemplate::DesktopApp.entry_file());
    Ok((root, opens))
}

/// Writes a new project into the folder `root`, which has nothing in it yet. Gives the folder and the file to begin with.
pub fn scaffold_project(
    template: ProjectTemplate,
    root: &Path,
    name: &str,
    namespace: &str,
    typing: TypingMode,
) -> Result<(PathBuf, PathBuf), String> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err("The project name can't be empty.".to_owned());
    }
    // What is there is somebody's work.
    if fs::read_dir(root).is_ok_and(|mut inside| inside.next().is_some()) || root.is_file() {
        return Err(format!("Folder not empty: {}", root.display()));
    }
    let root = root.to_path_buf();
    if let Some(slug) = template.sample_slug() {
        return samples::clone_sample(slug, &root, clean_name, namespace);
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
    if template == ProjectTemplate::DesktopApp {
        return desktop_app(root, clean_name, &normalize_namespace(namespace), typing);
    }
    fs::create_dir_all(root.join("src"))
        .map_err(|e| format!("Failed to create {}: {e}", root.display()))?;

    let ns = &normalize_namespace(namespace);
    let has_entry = template != ProjectTemplate::Library;
    fs::write(root.join("project.hor"), project_source(clean_name, ns, has_entry, typing))
        .map_err(|e| format!("Failed to write project.hor: {e}"))?;

    match template {
        // Scaffolded above, by `game2d`, `game3d` and `samples` too.
        ProjectTemplate::DesktopApp
        | ProjectTemplate::Scene2d
        | ProjectTemplate::Scene3d
        | ProjectTemplate::SampleSuperSolstice
        | ProjectTemplate::SampleRadHorizonRacer
        | ProjectTemplate::SampleSolsticeDungeon
        | ProjectTemplate::SampleForest
        | ProjectTemplate::SampleBistro => {}
        ProjectTemplate::CliScript => {
            let cli_src = format!(
                r#"namespace {ns};

// What it says is made by a function of its own, so that a test can look at it.
func greeting(name: text): text => $"Hello, {{name}}!";

func main(args: list<text>): int {{
    let name = args.length > 0 ? args[0] : "world";
    println(greeting(name));
    0
}}
"#
            );
            game2d::put(&root, "tests/greeting.hor", format!(
                "namespace {ns}.Tests;\n\nusing {ns};\n\ntest \"greeting contains the name\" {{ assert greeting(\"Ada\") == \"Hello, Ada!\"; }}\n"
            ))?;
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
                format!("namespace {ns}.Tests;\n\nusing {ns};\n\ntest \"add returns the sum\" {{ assert add(2, 3) == 5; }}\n"),
            )
            .ok();
        }
    }

    let entry_path = root.join(template.entry_file());
    Ok((root, entry_path))
}

/// Those whose module is there. The forest isn't in the source tree.
#[cfg(test)]
fn installed_samples() -> impl Iterator<Item = ProjectTemplate> {
    ProjectTemplate::SAMPLES.into_iter().filter(|sample| sample.sample_slug().is_some_and(samples::is_installed))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing stands in the file that nobody reads.
    #[test]
    fn a_new_project_says_only_what_counts() {
        let source = project_source("Ada's Yard", "Yard", true, TypingMode::Checked);
        let read = hidl_compiler::packages::parse_manifest(hidl_compiler::Module { path: "project.hor", source: &source });
        assert_eq!(read.expect("a project").name, "Ada's Yard");
        for unread in ["capabilities", "window", "assets", "locales", "theme", "icon"] {
            assert!(!source.contains(unread), "{unread}");
        }
        assert!(!project_source("Editing", "Editing", false, TypingMode::Checked).contains("entry"));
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
        for template in ProjectTemplate::ALL.into_iter().chain(installed_samples()) {
            for typing in TypingMode::ALL {
                let name = format!("{template:?} {}", typing.as_str());
                let (root, _) = scaffold_project(template, &parent.join(&name), &name, "Starter", typing).expect(&name);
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
}
