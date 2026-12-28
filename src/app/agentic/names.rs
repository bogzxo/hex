//! What a message can name: after `@` the files, declarations and entities of the folder, after `/` the commands of the
//! agent's program. The list itself is in the view.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

use horizon_ui::chat::{ChatName, ChatSign, MOST_NAMES};

use crate::HexApp;
use crate::agentic::mentions;
use crate::agentic::models::Command;
use crate::search::{QuickOpenFile, QuickOpenSymbol, SymbolKind};

/// How many declarations stand below the files at least, if there are that many.
const DECLARATIONS: usize = 3;

type Found = (Vec<QuickOpenFile>, Vec<QuickOpenSymbol>);

/// What was typed, and the search for it.
#[derive(Default)]
pub(super) struct Search {
    asked: String,
    /// What the index knew when it began. It is asked again once that knows more.
    known: (u64, usize),
    comes: Option<Receiver<Found>>,
    cancel: Arc<AtomicBool>,
}

impl HexApp {
    /// `asked` is typed in the message, with its sign, or nothing that names something any more.
    pub(super) fn agentic_look_up(&mut self, asked: String) {
        self.agentic_state.names.cancel.store(true, Ordering::Relaxed);
        self.agentic_state.names = Search { asked, ..Search::default() };
        let asked = &self.agentic_state.names.asked;
        if let Some(name) = asked.strip_prefix('/') {
            let offered = self.agentic_state.offered.get(&self.agentic_provider()).map(Vec::as_slice).unwrap_or_default();
            let (asked, found) = (asked.clone(), commands(offered, name));
            self.agentic_with_view(|_, view| view.composer.set_names(&asked, found));
        } else if let Some(name) = asked.strip_prefix('@') {
            let (name, cancel) = (name.to_owned(), self.agentic_state.names.cancel.clone());
            let comes = self.nav_find_names(name, MOST_NAMES, cancel);
            let known = self.nav_names_known();
            (self.agentic_state.names.comes, self.agentic_state.names.known) = (Some(comes), known);
        }
    }

    /// Gives the view what was found, and looks again when the folder is read further.
    pub(super) fn agentic_poll_names(&mut self) {
        let names = &mut self.agentic_state.names;
        if let Some(Ok((files, symbols))) = names.comes.as_ref().map(Receiver::try_recv) {
            names.comes = None;
            let asked = names.asked.clone();
            self.agentic_with_view(|_, view| view.composer.set_names(&asked, together(files, symbols)));
        }
        let names = &self.agentic_state.names;
        if names.comes.is_none() && names.asked.starts_with('@') && names.known != self.nav_names_known() {
            let asked = names.asked.clone();
            self.agentic_look_up(asked);
        }
    }
}

/// Those that begin with `name`, and behind them those that only have it in them.
fn commands(offered: &[Command], name: &str) -> Vec<ChatName> {
    let name = name.to_lowercase();
    let has = |command: &&Command| command.name.to_lowercase().contains(&name);
    let mut found: Vec<&Command> = offered.iter().filter(has).collect();
    found.sort_by_key(|command| !command.name.to_lowercase().starts_with(&name));
    let named = |command: &Command| {
        let name = format!("/{}", command.name);
        ChatName { puts: name.clone(), name, says: command.does.clone(), sign: ChatSign::Icon("terminal") }
    };
    found.into_iter().take(MOST_NAMES).map(named).collect()
}

/// Files first, but declarations keep some of the room.
fn together(files: Vec<QuickOpenFile>, symbols: Vec<QuickOpenSymbol>) -> Vec<ChatName> {
    let declarations = symbols.len().min(DECLARATIONS.max(MOST_NAMES.saturating_sub(files.len())));
    let files = files.into_iter().take(MOST_NAMES - declarations).map(|file| {
        let puts = mentions::file(&file.relative);
        let folder = file.relative.strip_suffix(&file.file_name).unwrap_or_default().trim_end_matches('/').to_owned();
        ChatName { name: file.file_name, says: folder, sign: ChatSign::File, puts }
    });
    let symbols = symbols.into_iter().take(declarations).map(|found| {
        let entry = found.entry;
        let whole = if entry.container.is_empty() { entry.name.clone() } else { format!("{}.{}", entry.container, entry.name) };
        ChatName {
            says: entry.detail(),
            sign: ChatSign::Icon(crate::app::outline::sign_of(entry.kind).0),
            puts: mentions::place(&whole, &entry.relative, entry.line, entry.kind == SymbolKind::Entity),
            name: entry.name,
        }
    });
    files.chain(symbols).collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::search::SymbolEntry;

    fn file(relative: &str) -> QuickOpenFile {
        let file_name = relative.rsplit('/').next().unwrap_or_default().to_owned();
        QuickOpenFile { path: PathBuf::from(relative), relative: relative.into(), file_name, score: 0, match_indices: Vec::new() }
    }

    fn symbol(name: &str, container: &str, kind: SymbolKind) -> QuickOpenSymbol {
        let entry = SymbolEntry { name: name.into(), container: container.into(), kind, path: PathBuf::from("a"), relative: "scripts/a.hor".into(), line: 11, column: 0 };
        QuickOpenSymbol { entry, score: 0, match_indices: Vec::new() }
    }

    #[test]
    fn files_and_declarations_share_the_list() {
        let files = || (0..9).map(|at| file(&format!("scripts/f{at}.hor"))).collect::<Vec<_>>();
        let symbols = || (0..9).map(|at| symbol(&format!("s{at}"), "", SymbolKind::Function)).collect::<Vec<_>>();
        let count = |all: Vec<ChatName>| (all.iter().filter(|one| one.sign == ChatSign::File).count(), all.len());
        assert_eq!(count(together(files(), symbols())), (MOST_NAMES - DECLARATIONS, MOST_NAMES));
        assert_eq!(count(together(files(), Vec::new())), (MOST_NAMES, MOST_NAMES));
        assert_eq!(count(together(files().split_off(8), symbols())), (1, MOST_NAMES));
    }

    #[test]
    fn a_message_says_where_a_thing_is() {
        let all = together(vec![file("my art/tree one.png")], vec![symbol("jump", "Player", SymbolKind::Method), symbol("Gate", "", SymbolKind::Entity)]);
        let puts: Vec<&str> = all.iter().map(|one| one.puts.as_str()).collect();
        assert_eq!(puts, ["@\"my art/tree one.png\"", "`Player.jump` (scripts/a.hor:12)", "the entity `Gate` (scripts/a.hor:12)"]);
        assert_eq!(all[0].says, "my art");
    }

    #[test]
    fn commands_that_begin_with_the_word_come_first() {
        let offered: Vec<Command> = ["autocompact", "Compact", "clear"].map(|name| Command { name: name.into(), does: String::new() }).into();
        let names: Vec<String> = commands(&offered, "comp").into_iter().map(|one| one.name).collect();
        assert_eq!(names, ["/Compact", "/autocompact"]);
    }
}
