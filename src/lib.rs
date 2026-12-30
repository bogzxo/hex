//! Hex, a code editor and the editor of the Horizon engine.
//!
//! Feature modules are owned independently and registered here as they land on disk.

pub mod about;
pub mod agentic;
pub(crate) mod answers;
pub mod app;
pub mod bridge;
mod database;
pub mod designer;
pub mod dock;
pub mod dusk_mode;
pub mod editor;
pub mod engine;
pub mod extensions;
pub mod finder_start;
pub mod hidl_project;
pub mod hidl_reference;
mod jsonc;
pub mod look;
pub mod menus;
pub mod modules;
pub mod multibuffer;
pub mod new_project;
pub mod notebooks;
pub mod palette;
pub mod preview;
mod profile;
pub mod search;
pub mod settings;
mod skills;
pub mod start_screen;
#[cfg(test)]
mod test_parts;
pub mod testing;
pub mod theme;
pub mod tools;
mod trust_record;
pub mod vcs;
mod words;
pub mod workspace;

/// The version as a program needs it, such as 5.0.0.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The version as people say it, such as 5.0.
pub const SHORT_VERSION: &str = concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"));

pub use profile::{FOLDER as PROFILE_FOLDER, begin as take_earlier_settings_along, keep_private as keep_profile_private};
pub use app::{CodeWindow, EngineWindow, HexApp, LaunchOptions, by_hand};
pub use bridge::{
    ActionQueue, AppAction, AppSnapshot, BottomTab, CommandDescriptor, DiagnosticItem,
    DocumentLocation, Severity, SidebarView, StatusInfo,
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    fn starts(folder: &Path, start: &str, found: &mut BTreeMap<String, usize>) {
        for entry in std::fs::read_dir(folder).expect("the folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                starts(&path, start, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).expect("the source");
                let text = text.replace('\r', "");
                let used = text.split("#[cfg(test)]\nmod ").next().unwrap_or_default();
                let count = used.matches(start).count()
                    - ["Palette", "Planned"].map(|other| used.matches(&[other, start].concat()).count()).iter().sum::<usize>();
                if count > 0 {
                    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
                    let name = path.strip_prefix(source).expect("a source").display();
                    found.insert(name.to_string().replace('\\', "/"), count);
                }
            }
        }
    }

    /// It changes the environment, which nobody may read meanwhile. So it comes before anything that could start a thread.
    #[test]
    fn the_vector_width_for_linux_is_set_first() {
        let main = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs")).expect("the source").replace('\r', "");
        let (_, main) = main.split_once("\nfn main() -> Result<(), horizon::RunError> {").expect("the program");
        let mut lines = main.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("//"));
        assert_eq!(lines.next(), Some("#[cfg(target_os = \"linux\")]"));
        assert_eq!(lines.next(), Some("horizon::graphics::cpu_vulkan::limit_vector_width();"));
    }

    /// On Windows a program for the console flashes up a window unless it is started with
    /// `horizon_tooling::process::hidden`. These are the starts that go around it.
    #[test]
    fn only_what_shows_a_window_is_started_without_hiding_it() {
        let meant = [
            // The file manager or the program a file belongs to.
            ("app/agentic.rs", 1),
            ("app/previews.rs", 3),
            // Another window of Hex.
            ("app/window_commands.rs", 1),
            ("app/workspace.rs", 3),
            // Hide the window themselves, after everything else is set.
            ("app/engine_mode.rs", 1),
            ("engine/publish.rs", 1),
            // The signature of a game for macOS, only on a Mac.
            ("engine/publish/package.rs", 1),
            // Without a console window by the flag that it sets itself.
            ("app/updates.rs", 1),
            // The shell on a Mac, and Hex once more on Linux. Neither is there on Windows.
            ("finder_start.rs", 2),
            // Only where it isn't Windows, to end a program with everything it started.
            ("tools/programs.rs", 1),
            // Tests that ask git themselves, which no user ever starts.
            ("app/vcs/branch_tests.rs", 2),
            ("vcs/panel/tests.rs", 2),
        ];
        let mut found = BTreeMap::new();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        starts(&source, &["Command", "::new("].concat(), &mut found);
        let meant: BTreeMap<_, _> = meant.map(|(file, n)| (file.to_owned(), n)).into();
        assert_eq!(found, meant);
    }
}
