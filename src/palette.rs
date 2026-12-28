//! The commands that can be looked for by their name: those of Hex, of its menus, of its extensions and of its terminal. What can run
//! now, which were used last, and which of them fit to what is typed. The list that shows them is the one for everything, see
//! `app/navigation/list.rs`.

mod filter;
mod model;
mod old_names;

use std::collections::{HashMap, HashSet};

use horizon_ui::commands::RecentList;

use crate::bridge::{AppAction, CommandDescriptor};
use crate::extensions::ExtensionCommandInfo;

pub use self::filter::{FoundCommand, chosen_match_spans, find_commands};
pub use self::model::{CommandSource, PaletteCommand, PaletteContext, PaletteWhen, infer_command_icon, infer_standard_when};
pub(crate) use self::old_names::{OLD_NAMES, of as other_names};

/// How many commands are remembered as the last ones used.
const MOST_RECENT: usize = 20;
/// How often a command is clicked before its keys are worth telling.
const CLICKS_FOR_A_TIP: u32 = 3;

/// Whether choosing `id` can be taken back, so that it may be shown while it is only lit.
#[must_use]
pub fn is_previewable(id: &str) -> bool {
    ["theme.set:", "appearance.preset:", "editor.text_size:"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
}

/// Commands that stand in no menu. Each is a `RunCommand` of its own id.
fn built_in_commands() -> impl Iterator<Item = PaletteCommand> {
    let sizes = [90, 100, 110, 125, 150, 175].map(|percent| {
        (
            format!("editor.text_size:{percent}"),
            format!("Editor Text Size: {percent}%"),
            "Preferences",
        )
    });
    let modes = [
        ("dark", "Dark"),
        ("light", "Light"),
        ("system", "Like the System"),
    ];
    let modes = modes.map(|(mode, name)| {
        (
            format!("appearance.mode:{mode}"),
            format!("Theme Mode: {name}"),
            "Preferences",
        )
    });
    let others = [
        (
            "dawn.live_python".to_owned(),
            "Run This Python Scratchpad As I Type (on / off)".to_owned(),
            "Scratchpad",
        ),
        (
            "welcome.lesson.jump".to_owned(),
            "Make a Character Jump Higher (60 second lesson)".to_owned(),
            "Help",
        ),
    ];
    sizes
        .into_iter()
        .chain(modes)
        .chain(others)
        .map(|(id, label, category)| {
            let action = AppAction::RunCommand(id.clone());
            let mut command = PaletteCommand::new(id, label, action);
            command.category = category.to_owned();
            command
        })
}

/// All commands there are now, and which of them were used last.
pub struct CommandCatalog {
    fixed: Vec<PaletteCommand>,
    /// Those that come and go with the menus, the extensions and the terminal.
    others: Vec<PaletteCommand>,
    recent: RecentList,
    /// How often each command was run with the mouse.
    clicks: HashMap<String, u32>,
}

impl Default for CommandCatalog {
    fn default() -> Self {
        Self {
            fixed: Vec::new(),
            others: Vec::new(),
            recent: RecentList::new(MOST_RECENT),
            clicks: HashMap::new(),
        }
    }
}

impl CommandCatalog {
    /// The commands of the workbench, each with the keys at the same place in `keys`. An empty text says that it has none now, a
    /// missing one leaves those it comes with.
    pub fn set_commands(&mut self, commands: &[CommandDescriptor], keys: &[String]) {
        let shown = |command| PaletteCommand::from_descriptor(command).with_standard_when();
        self.fixed = commands.iter().map(shown).collect();
        for (command, keys) in self.fixed.iter_mut().zip(keys) {
            command.shortcut.clone_from(keys);
        }
    }

    pub fn set_extension_commands(&mut self, commands: &[ExtensionCommandInfo]) {
        let commands = commands.iter().map(PaletteCommand::from_extension_command);
        self.set_source_commands(CommandSource::Extension, commands.collect());
    }

    /// All that come from `source`, in place of those that came from there before.
    pub fn set_source_commands(&mut self, source: CommandSource, commands: Vec<PaletteCommand>) {
        self.others.retain(|command| command.source != source);
        self.others.extend(commands);
    }

    /// One more, or the one with its id anew.
    pub fn register_command(&mut self, command: PaletteCommand) {
        match self.others.iter_mut().find(|known| known.id == command.id) {
            Some(known) => *known = command,
            None => self.others.push(command),
        }
    }

    // ----- which were used -------------------------------------------------------------------

    /// The ids of those used last, the newest first.
    #[must_use]
    pub fn recent(&self) -> &[String] {
        self.recent.items()
    }

    pub fn remember(&mut self, id: &str) {
        self.recent.remember(id);
    }

    /// Those used last as a file has them.
    #[must_use]
    pub fn recent_as_json(&self) -> String {
        serde_json::to_string(self.recent.items()).unwrap_or_else(|_| "[]".to_owned())
    }

    /// Takes them out of a file again. One that can't be read says that none was used.
    pub fn set_recent_from_json(&mut self, raw: &str) {
        let ids: Vec<String> = serde_json::from_str(raw).unwrap_or_default();
        self.recent = RecentList::new(MOST_RECENT);
        self.recent.set_items(ids);
    }

    /// Counts a click on a command. After some of them it gives the command, if it has keys that are worth telling.
    pub fn was_clicked(&mut self, id: &str) -> Option<PaletteCommand> {
        let mut commands = self.others.iter().chain(&self.fixed);
        let command = commands.find(|command| command.id == id && !command.shortcut.is_empty())?;
        let clicks = self.clicks.entry(id.to_owned()).or_insert(0);
        *clicks = clicks.saturating_add(1);
        (*clicks == CLICKS_FOR_A_TIP).then(|| command.clone())
    }

    // ----- what there is ---------------------------------------------------------------------

    /// All of them. One that comes and goes takes the place of the fixed one with its id.
    #[must_use]
    pub fn all_commands(&self) -> Vec<PaletteCommand> {
        let mut all: Vec<PaletteCommand> = Vec::with_capacity(self.fixed.len() + self.others.len());
        let mut places: HashMap<&str, usize> = HashMap::with_capacity(all.capacity());
        for command in self.fixed.iter().chain(&self.others) {
            match places.get(command.id.as_str()) {
                Some(&at) => all[at] = command.clone(),
                None => {
                    places.insert(&command.id, all.len());
                    all.push(command.clone());
                }
            }
        }
        all.extend(built_in_commands().filter(|command| !places.contains_key(command.id.as_str())));
        all
    }

    /// What `id` does.
    #[must_use]
    pub fn action_of(&self, id: &str) -> AppAction {
        let mut commands = self.others.iter().chain(&self.fixed);
        let command = commands.find(|command| command.id == id);
        command.map_or_else(|| AppAction::RunCommand(id.to_owned()), |command| command.action.clone())
    }

    /// The ids of those that can't run now.
    #[must_use]
    pub fn not_now(commands: &[PaletteCommand], context: &PaletteContext) -> HashSet<String> {
        let commands = commands.iter().filter(|command| !command.is_available(context));
        commands.map(|command| command.id.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_third_click_is_worth_a_tip_and_only_that_one() {
        let mut catalog = CommandCatalog::default();
        let command = |id: &str, keys: &str| {
            let mut command = PaletteCommand::new(id, id, AppAction::RunCommand(id.to_owned()));
            command.shortcut = keys.to_owned();
            command
        };
        catalog.register_command(command("one", "Ctrl+1"));
        catalog.register_command(command("none", ""));
        let tips = |catalog: &mut CommandCatalog, id: &str| (0..5).map(|_| catalog.was_clicked(id).is_some()).collect::<Vec<_>>();
        assert_eq!(tips(&mut catalog, "one"), [false, false, true, false, false]);
        assert!(!tips(&mut catalog, "none").contains(&true));
    }

    #[test]
    fn the_last_ones_used_come_out_of_the_file_as_they_went_in() {
        let mut catalog = CommandCatalog::default();
        catalog.remember("one");
        catalog.remember("two");
        let written = catalog.recent_as_json();
        let mut again = CommandCatalog::default();
        again.set_recent_from_json(&written);
        assert_eq!(again.recent(), ["two", "one"]);
        again.set_recent_from_json("not a list");
        assert!(again.recent().is_empty());
    }
}
