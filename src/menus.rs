//! What stands in the menus of Hex. Each is a table of rows with what they do, how things stand with them, and why one can't be
//! used now. The menu bar and the menus of a right click themselves are controls of Horizon UI.
//!
//! A row says no keys. They come from the table of keys when a menu opens, so they are those of the user. Whatever the menus offer,
//! the command palette has too, under a name that says enough without the menu around it.

mod agents;
mod bar;
mod comparison;
mod context;
mod documents;
mod edit;
mod file;
mod git;
mod go;
pub(crate) mod row;
mod run;
mod state;
#[cfg(test)]
pub(crate) mod tests;
mod view;

pub use bar::{MainMenu, Titles, palette_commands, titles_of};
pub use comparison::{ComparisonMenu, ComparisonOptions, MergeOptions, of_comparison, of_comparison_options, of_merge_options};
pub use context::{TabMenuAction, TabMenuFacts, of_editor, of_tab, of_terminal};
pub use row::KeysOf;
pub use state::{AgentState, EditorShows, FileState, GitState, MenuState, RunState, SceneState, TerminalState, TestState, Workspace, Workspaces};

const NO_FILE: &str = "no file is open";
/// In place of it where a scene or a terminal is on screen, since the text it is about may well be open behind it.
const IN_CODE: &str = "in Code only";
const NO_FOLDER: &str = "no folder is open";
const NO_REPOSITORY: &str = "no repository";
const NO_TERMINAL: &str = "no terminal is open";
const NO_SELECTION: &str = "nothing is selected";
