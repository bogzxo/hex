//! What agents may do in a project without asking, until the person takes it back. The records lie in Hex's own folder, so no
//! project can allow anything to whoever opens it.

use std::path::{Path, PathBuf};

use crate::app::HexApp;
use crate::modules::sha256_hex;
use crate::trust_record::{Kind, Record};

const COMMANDS: Kind = Kind {
    word: "commands_of_agents",
    about: "// The commands that agents run in a folder without asking first.\n",
};

/// Programs that run what stands behind them, or that take something away. A yes to one command of theirs says nothing about
/// the next one.
const ONLY_ONCE: [&str; 46] = [
    "bash", "bun", "bunx", "chmod", "chown", "cmd", "cp", "curl", "dd", "del", "deno", "docker", "env", "erase", "eval", "exec", "ftp", "kill", "ln",
    "mkfs", "mv", "node", "npx", "perl", "php", "pnpx", "powershell", "pwsh", "py", "python", "python3", "rd", "rm", "rmdir", "ruby", "scp", "sh",
    "source", "ssh", "start", "sudo", "taskkill", "uvx", "wget", "xargs", "zsh",
];
/// What `git` does here can't be undone, or others see it.
const GIT_ONLY_ONCE: [&str; 11] = ["checkout", "clean", "config", "mv", "push", "rebase", "remote", "reset", "restore", "rm", "submodule"];

/// The command that takes back what agents may run in the project that is open.
pub(super) const ASK_AGAIN: &str = "agentic.ask_again";

/// Something that is allowed for good in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Permit {
    pub(crate) folder: PathBuf,
    /// What an agent does without asking, as a sentence without its end.
    pub(crate) says: String,
    what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    Repairs,
    Command(String),
}

/// The part of a command that can be allowed for good, the program and what it is to do, such as `hidl test`. `None` for more than
/// one command, for one with anything that a shell reads in its own way, and for a program of [`ONLY_ONCE`].
pub(crate) fn family(command: &str) -> Option<String> {
    let is_plain = |letter: char| letter.is_alphanumeric() || " _-./\\:=,+@\"'".contains(letter);
    if !command.chars().all(is_plain) {
        return None;
    }
    let is_word = |word: &&str| word.starts_with(|first: char| first.is_ascii_alphanumeric()) && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-.:".contains(&byte));
    let mut words = command.split_whitespace();
    let program = words.next().filter(is_word)?;
    let name = program.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    if ONLY_ONCE.contains(&name) || name.contains(['.', ':']) {
        return None;
    }
    let Some(task) = words.next() else { return Some(name.to_owned()) };
    let task = Some(task).filter(is_word)?;
    if name == "git" && GIT_ONLY_ONCE.contains(&task) {
        return None;
    }
    // `npm run build` isn't `npm run clean`.
    match task {
        "x" | "exec" | "dlx" => None,
        "run" | "run-script" => Some(format!("{name} {task} {}", words.next().filter(is_word)?)),
        _ => Some(format!("{name} {task}")),
    }
}

fn key(folder: &Path, command: &str) -> String {
    format!("{}|{command}", folder.display())
}

/// The record of a kind, as it is now. It is read when it is needed first, and again when another window has written it.
pub(super) fn kept(kind: Kind, record: &mut Option<Record>) -> &mut Record {
    let record = record.get_or_insert_with(|| match crate::app::session::rust_hex_data_dir() {
        Some(folder) => Record::read(kind, folder.join(format!("{}.hor", kind.word))).0,
        None => Record::empty(kind),
    });
    record.read_again();
    record
}

/// Allows what `key` says. A record holds a checksum behind each of its keys, and the key itself is all that was shown here.
pub(super) fn give(record: &mut Record, key: String) -> Result<(), String> {
    let sum = sha256_hex(key.as_bytes());
    record.give(key, sum)
}

impl HexApp {
    /// Whether the program of a chat may run `command` without asking. Never in a folder that isn't trusted.
    pub(super) fn agentic_may_run(&mut self, command: &str) -> bool {
        let (Some(folder), Some(family)) = (self.primary_root(), family(command)) else { return false };
        self.tools.is_workspace_trusted() && kept(COMMANDS, &mut self.agentic_state.commands).sum_of(&key(&folder, &family)).is_some()
    }

    /// What the button of the card for `command` offers, if the person can allow it for good here.
    pub(crate) fn agentic_family(&self, command: &str) -> Option<String> {
        family(command).filter(|_| self.primary_root().is_some() && self.tools.is_workspace_trusted())
    }

    pub(in crate::app) fn agentic_always_run(&mut self, command: &str) {
        let (Some(folder), Some(family)) = (self.primary_root(), self.agentic_family(command)) else { return };
        match give(kept(COMMANDS, &mut self.agentic_state.commands), key(&folder, &family)) {
            Ok(()) => self.set_status(format!("Agents run {family} in {} without asking. \"Agents: Ask Again Before Commands in This Project\" takes that back.", folder.display()), false),
            Err(why) => self.set_status(format!("It is allowed until Hex is closed, because it couldn't be kept: {why}"), true),
        }
    }

    pub(super) fn agentic_ask_again(&mut self) {
        let Some(folder) = self.primary_root() else { return };
        let commands: Vec<Permit> = self.agentic_permits().into_iter().filter(|permit| permit.folder == folder && permit.what != What::Repairs).collect();
        for permit in &commands {
            self.agentic_take_back(permit);
        }
        if commands.is_empty() {
            self.set_status("No command is allowed for good in this project.", false);
        } else {
            self.set_status(format!("Hex asks again before {} in this project.", crate::words::counted(commands.len(), "command")), false);
        }
    }

    /// Everything that is allowed for good, by folder.
    pub(crate) fn agentic_permits(&mut self) -> Vec<Permit> {
        let repairs = self.agentic_state.repairs.by_itself().keys().map(|folder| Permit {
            folder: PathBuf::from(folder),
            says: "Repairs a game that stopped".to_owned(),
            what: What::Repairs,
        });
        let mut all: Vec<Permit> = repairs.collect();
        all.extend(kept(COMMANDS, &mut self.agentic_state.commands).keys().filter_map(|key| {
            let (folder, command) = key.rsplit_once('|')?;
            Some(Permit { folder: PathBuf::from(folder), says: format!("Runs `{command}`"), what: What::Command(command.to_owned()) })
        }));
        all.sort_by(|one, other| (&one.folder, &one.says).cmp(&(&other.folder, &other.says)));
        all
    }

    /// From now on it is asked again.
    pub(crate) fn agentic_take_back(&mut self, permit: &Permit) {
        let taken = match &permit.what {
            What::Repairs => self.agentic_state.repairs.by_itself().take_back(&permit.folder.to_string_lossy()),
            What::Command(command) => kept(COMMANDS, &mut self.agentic_state.commands).take_back(&key(&permit.folder, command)),
        };
        if let Err(why) = taken {
            self.set_status(format!("It is asked again until Hex is closed, but this couldn't be kept: {why}"), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::agentic::repair;

    #[test]
    fn only_a_plain_command_can_be_allowed_for_good() {
        for (command, wanted) in [
            ("hidl test scripts/Tests.hor", "hidl test"),
            ("Cargo.exe test --lib -- \"a name\"", "cargo test"),
            ("npm run build -- --watch", "npm run build"),
            ("git status", "git status"),
            ("ls", "ls"),
        ] {
            assert_eq!(family(command).as_deref(), Some(wanted), "{command}");
        }
        let refused = [
            "", "hidl test && git push", "hidl test; rm a", "hidl test | sh", "hidl test > a", "hidl test\nrm a", "hidl test `a`", "hidl test $(a)", "hidl test %a%",
            "hidl test & a", "python a.py", "bash -c hidl", "git push", "git -C a status", "npx a", "npm exec a", "npm run", "./hidl test", "C:\\a\\hidl.exe test", "a.bat test",
        ];
        for command in refused {
            assert_eq!(family(command), None, "{command}");
        }
    }

    #[test]
    fn what_is_allowed_for_good_is_in_the_list_and_can_be_taken_back() {
        let mut app = HexApp::new(crate::app::LaunchOptions::default());
        app.agentic_state.commands = Some(Record::empty(COMMANDS));
        app.agentic_state.repairs.by_itself = Some(Record::empty(COMMANDS));
        for (folder, command) in [("/yard", "hidl test"), ("/bakery", "cargo test")] {
            give(app.agentic_state.commands.as_mut().expect("the record"), key(Path::new(folder), command)).expect("kept for this run");
        }
        let permits = app.agentic_permits();
        let said: Vec<_> = permits.iter().map(|permit| (permit.folder.display().to_string(), permit.says.as_str())).collect();
        assert_eq!(said, [("/bakery".to_owned(), "Runs `cargo test`"), ("/yard".to_owned(), "Runs `hidl test`")]);
        app.agentic_take_back(&permits[1]);
        assert_eq!(app.agentic_permits(), permits[..1]);
        assert!(!app.agentic_may_run("cargo test"), "no folder is open here");
    }

    #[test]
    fn what_was_allowed_is_still_allowed_in_the_next_run() {
        let folder = tempfile::tempdir().expect("a folder");
        for kind in [COMMANDS, repair::BY_ITSELF] {
            let file = folder.path().join(format!("{}.hor", kind.word));
            let yard = key(Path::new("C:\\work\\yard"), "hidl test");
            give(&mut Record::read(kind, file.clone()).0, yard.clone()).expect("written");
            let (record, wrong) = Record::read(kind, file);
            assert_eq!((record.sum_of(&yard).is_some(), wrong), (true, None));
        }
    }
}
