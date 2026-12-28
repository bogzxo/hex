//! The question before a game starts from a folder that nobody has trusted yet.
//!
//! The player runs the scripts of a game step by step or as machine code of its own, and they reach nothing outside of the game.
//! Only the network is open to them, and that only where `project.hor` asks for it. A game that is built first is a program like
//! any other.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use hidl_compiler::Module;
use hidl_compiler::packages::parse_manifest;

use super::super::HexApp;
use super::super::ask::Question;

const PROJECT: &str = "project.hor";

/// What the scripts of a game may reach once it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reach {
    Nothing,
    Network,
    /// Whatever a program can.
    Everything,
}

impl Reach {
    /// The reach of the game in `root` when the player runs it.
    pub(super) fn in_the_player(root: &Path) -> Self {
        let text = match fs::read_to_string(root.join(PROJECT)) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Self::Nothing,
            Err(_) => return Self::Network,
        };
        // The player says what is wrong with a file that can't be read. Until then nobody knows what it asks for.
        let asks = parse_manifest(Module { path: PROJECT, source: &text })
            .map_or(true, |project| project.uses.iter().flatten().any(|name| name == "net"));
        if asks { Self::Network } else { Self::Nothing }
    }

    const fn words(self) -> [&'static str; 2] {
        match self {
            Self::Nothing | Self::Network => [
                "This game may use the network",
                "While it runs it can connect to servers and send them what you do in it. Trust the folder only if you know where \
                 the game is from, as its programs and tests may run then too.",
            ],
            Self::Everything => [
                "This game runs as a program of its own",
                "It is built from the code in this folder and can then do whatever you can. Trust the folder only if you know where \
                 the code is from.",
            ],
        }
    }
}

impl HexApp {
    /// Whether the game in `root` may start now. If not, the window in which somebody pressed Play asks, and after a yes it
    /// starts the way it was asked for.
    pub(super) fn engine_may_play(&mut self, root: &Path, reach: Reach) -> bool {
        let Some(folder) = self.tools.untrusted_folder_of(root).filter(|_| reach != Reach::Nothing) else { return true };
        let [heading, message] = reach.words();
        let question = Question::careful(format!("play {}", root.display()), heading, message, ["Trust and Play", "Not Now"])
            .with_code(root.display().to_string());
        self.set_status("The game waits, as this folder is not trusted yet.", false);
        self.ask(question, move |app, answer| {
            if answer == Some(0) {
                app.tools_trust(&[folder]);
                app.engine_run_again();
            } else {
                app.set_status("The game was not started.", false);
            }
        });
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_reaches_the_network_only_if_its_project_asks_for_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let project = |more: &str| {
            let text = format!("project {{\n    name: \"Yard\",\n    namespace: Yard,\n    version: 0.1.0,\n{more}}}\n");
            fs::write(folder.path().join(PROJECT), text).expect("written");
            Reach::in_the_player(folder.path())
        };
        assert_eq!(Reach::in_the_player(folder.path()), Reach::Nothing, "scripts without a project");
        for (more, reach) in [
            ("", Reach::Nothing),
            ("    // uses: [net],\n", Reach::Nothing),
            ("    uses: [],\n", Reach::Nothing),
            ("    uses: [net],\n", Reach::Network),
            ("    uses: [fs, net],\n", Reach::Network),
            ("    uses: [net\n", Reach::Network),
        ] {
            assert_eq!(project(more), reach, "{more}");
        }
        fs::write(folder.path().join(PROJECT), [0xff, 0xfe, 0x00]).expect("written");
        assert_eq!(Reach::in_the_player(folder.path()), Reach::Network, "a file that is no text");
    }
}
