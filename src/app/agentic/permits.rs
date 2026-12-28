//! What agents may do in a project without asking, until the person takes it back. The records lie in Hex's own folder, so no
//! project can allow anything to whoever opens it.

use std::path::{Path, PathBuf};

use crate::agentic::looks;
use crate::app::HexApp;
use crate::modules::sha256_hex;
use crate::trust_record::{Kind, Record};
use crate::words::joined;

const COMMANDS: Kind = Kind {
    word: "commands_of_agents",
    about: "// Commands that agents may run in a folder without asking\n",
};

/// Programs of which a yes to one command says nothing about the next one: they run what stands behind them, take something away or
/// write over it, change the computer, or send something to others.
const ONLY_ONCE: &str = " \
    awk bash builtin bun bunx cmd command conda csh deno doas env eval exec expect fish gawk gdb ksh lldb lua mise nice node nohup npx nu parallel perl php pnpx podman powershell pwsh py \
    python python2 python3 pythonw rscript ruby runas rustup sed setsid sh source start stdbuf strace sudo time timeout uvx watch wsl xargs zsh \
    chmod chown copy cp dd del erase ln mi mkfs move mv rd ren rename ri rm rmdir robocopy shred srm tee truncate unlink xcopy \
    apt apt-get attrib brew choco cipher crontab diskpart dnf flatpak format icacls kill killall launchctl msiexec net pacman pkill reg regedit sc schtasks scoop service setx shutdown \
    snap systemctl takeown taskkill winget wmic yum \
    ansible aws az curl docker firebase fly flyctl ftp gcloud gh glab gsutil heroku helm iex irm iwr kubectl mail nc ncat netlify pulumi rclone rsync s3cmd saps scp sendmail sftp ssh \
    surge svn telnet terraform tofu twine vercel wget wrangler ";
/// What programs send to others, publish, delete or can't take back, by the word for it.
const TASKS_ONLY_ONCE: &str = " clean cleanall delete deploy destroy distclean drop erase logout login owner prune publish purge push release remove reset rm sync undeploy uninstall unpublish upload yank ";
/// What PowerShell only does once, by the verb in the name of a command such as `Remove-Item`.
const VERBS_ONLY_ONCE: &str = " add clear copy disable enable invoke move new out register remove rename restart send set start stop uninstall unregister write ";
/// All that `git` may do for good. The rest can't be undone, or others see it.
const GIT_MAY: &str = " add blame commit describe diff fetch grep log ls-files rev-parse shortlog show status ";
/// Words of a shell that stand where a program could, in `for a in b; do hidl test; done`.
const SHELL_WORDS: &str = " begin break case catch continue do done elif else end esac exit fi filter finally for foreach function if in param process return select switch then trap try until while ";
/// More than these can't be read on a button.
const MOST_ON_A_BUTTON: usize = 3;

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

fn is_one_of(words: &str, word: &str) -> bool {
    !word.is_empty() && !word.contains(' ') && words.contains(&format!(" {} ", word.to_ascii_lowercase()))
}

/// What the person has to allow so that `command` may run without asking: the program and what it is to do, such as `hidl test`, for
/// each command in it. Those that only read in `folder` need nothing. `None` as soon as one of them can only be allowed once.
fn families(command: &str, folder: &Path) -> Option<Vec<String>> {
    let (line, is_powershell) = looks::unwrapped(command);
    let line = line.replace("2>&1", "").replace("2>/dev/null", "").replace("2>$null", "");
    let mut found = Vec::new();
    // A sign in quotes is taken for one that parts two commands. That only asks for more than is needed.
    for part in line.split(['|', ';', '&', '\n', '\r']).map(str::trim).filter(|part| !part.is_empty()) {
        let only_looks = if is_powershell { looks::only_looks(&format!("powershell -Command {part}"), folder) } else { looks::only_looks(part, folder) };
        if only_looks {
            continue;
        }
        let family = family(part)?;
        if !found.contains(&family) {
            found.push(family);
        }
    }
    (1..=MOST_ON_A_BUTTON).contains(&found.len()).then_some(found)
}

/// The part of one command that can be allowed for good, the program and what it is to do, such as `hidl test`. `None` for one with
/// anything that a shell reads in its own way, for one that only reads but not in the project, and for what may only run once.
fn family(command: &str) -> Option<String> {
    let is_plain = |letter: char| letter.is_alphanumeric() || " _-./\\:=,+@\"'".contains(letter);
    if !command.chars().all(is_plain) {
        return None;
    }
    let is_word = |word: &&str| word.starts_with(|first: char| first.is_ascii_alphanumeric()) && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_-.:".contains(&byte));
    let mut words = command.split_whitespace();
    let program = words.next().filter(is_word)?;
    let name = program.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let is_once = |name: &str| is_one_of(ONLY_ONCE, name) || is_one_of(TASKS_ONLY_ONCE, name) || name.split_once('-').is_some_and(|(verb, _)| is_one_of(VERBS_ONLY_ONCE, verb));
    if is_once(name) || is_one_of(SHELL_WORDS, name) || looks::is_reader(name) || name.contains(['.', ':']) {
        return None;
    }
    let Some(task) = words.next() else { return Some(name.to_owned()) };
    let task = Some(task).filter(is_word)?;
    if name == "git" {
        return is_one_of(GIT_MAY, task).then(|| format!("git {task}"));
    }
    // Some programs do several things in one command, such as `gradle build publish` or `dotnet nuget push`. Behind these a word is only
    // the name of a test.
    let names_tests = task == "test" && ["cargo", "dotnet", "go", "hidl", "npm", "pnpm", "yarn"].contains(&name);
    let takes_away = |word: &str| word.split(['-', ':', '=', '/', '"', '\'']).any(|word| is_one_of(TASKS_ONLY_ONCE, word));
    if takes_away(task) || !names_tests && words.clone().any(takes_away) {
        return None;
    }
    // `npm run build` isn't `npm run clean`.
    match task {
        "x" | "exec" | "dlx" => None,
        "run" | "run-script" => words.next().filter(is_word).filter(|what| !is_once(&what.to_ascii_lowercase())).map(|what| format!("{name} {task} {what}")),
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
        let (Some(folder), Some(families)) = (self.primary_root(), self.agentic_families(command)) else { return false };
        let kept = kept(COMMANDS, &mut self.agentic_state.commands);
        families.iter().all(|family| kept.sum_of(&key(&folder, family)).is_some())
    }

    /// What the button of the card for `command` offers, if the person can allow it for good here. Never an empty list.
    pub(crate) fn agentic_families(&self, command: &str) -> Option<Vec<String>> {
        let folder = self.primary_root().filter(|_| self.tools.is_workspace_trusted())?;
        families(command, &folder)
    }

    pub(in crate::app) fn agentic_always_run(&mut self, command: &str) {
        let (Some(folder), Some(families)) = (self.primary_root(), self.agentic_families(command)) else { return };
        let record = kept(COMMANDS, &mut self.agentic_state.commands);
        let given: Result<(), String> = families.iter().try_for_each(|family| give(record, key(&folder, family)));
        let all = joined(&families, "and");
        match given {
            Ok(()) => self.set_status(format!("Agents can now run {all} in {} without asking. To revoke: \"Agents: Revoke Allowed Commands in This Project\".", folder.display()), false),
            Err(why) => self.set_status(format!("Allowed until Hex is closed. The permission can't be saved: {why}"), true),
        }
    }

    pub(super) fn agentic_ask_again(&mut self) {
        let Some(folder) = self.primary_root() else { return };
        let commands: Vec<Permit> = self.agentic_permits().into_iter().filter(|permit| permit.folder == folder && permit.what != What::Repairs).collect();
        for permit in &commands {
            self.agentic_take_back(permit);
        }
        if commands.is_empty() {
            self.set_status("No commands are permanently allowed in this project", false);
        } else {
            self.set_status(format!("Permission revoked for {} in this project. Hex asks again.", crate::words::counted(commands.len(), "command")), false);
        }
    }

    /// Everything that is allowed for good, by folder.
    pub(crate) fn agentic_permits(&mut self) -> Vec<Permit> {
        let repairs = self.agentic_state.repairs.by_itself().keys().map(|folder| Permit {
            folder: PathBuf::from(folder),
            says: "Repair stopped games automatically".to_owned(),
            what: What::Repairs,
        });
        let mut all: Vec<Permit> = repairs.collect();
        all.extend(kept(COMMANDS, &mut self.agentic_state.commands).keys().filter_map(|key| {
            let (folder, command) = key.rsplit_once('|')?;
            Some(Permit { folder: PathBuf::from(folder), says: format!("Run `{command}`"), what: What::Command(command.to_owned()) })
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
            self.set_status(format!("Revoked until Hex is closed. This can't be saved: {why}"), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::agentic::repair;

    #[test]
    fn each_command_of_a_line_counts_by_itself() {
        let folder = Path::new(if cfg!(windows) { "D:\\Work\\yard" } else { "/work/yard" });
        let wanted = |line: &str| families(line, folder).map(|families| families.join(", ")).unwrap_or_default();
        assert_eq!(wanted("hidl test scripts/Tests.hor && git push"), "", "it leaves the computer");
        for (line, all) in [
            ("hidl test scripts/Tests.hor", "hidl test"),
            ("cd scripts && hidl test Tests.hor 2>&1 | tail -20", "hidl test"),
            ("cargo fmt; cargo test --lib && cargo test reset", "cargo fmt, cargo test"),
            ("bash -lc 'cargo fmt && cargo test'", "cargo fmt, cargo test"),
            ("\"C:\\Program Files\\PowerShell\\7\\pwsh.exe\" -Command 'hidl check; Get-Content project.hor'", "hidl check"),
        ] {
            assert_eq!(wanted(line), all, "{line}");
        }
        let once = [
            "", "ls", "hidl test; rm -r scripts", "hidl test | tee a", "hidl test | sh", "git push; hidl test", "cat ../a; hidl test", "cd .. && hidl test", "hidl test\nrm a", "hidl test \\\nrm a", "a b; c d; e f; g h",
            "bash -lc 'hidl test && git push'", "pwsh -Command 'hidl test; Remove-Item a'", "for a in b; do hidl test; done", "hidl test > a",
        ];
        for line in once {
            assert_eq!(wanted(line), "", "{line}");
        }
    }

    #[test]
    fn only_a_plain_command_can_be_allowed_for_good() {
        for (command, wanted) in [
            ("hidl test scripts/Tests.hor", "hidl test"),
            ("Cargo.exe test --lib -- \"a name\"", "cargo test"),
            ("npm run build -- --watch", "npm run build"),
            ("npm test -- push", "npm test"),
            ("git commit -m \"The push and the reset\"", "git commit"),
            ("dotnet test Push.Tests", "dotnet test"),
            ("uv run pytest", "uv run pytest"),
            ("rust-analyzer diagnostics .", "rust-analyzer diagnostics"),
        ] {
            assert_eq!(family(command).as_deref(), Some(wanted), "{command}");
        }
        let refused = [
            "", "hidl test && git push", "hidl test; rm a", "hidl test | sh", "hidl test > a", "hidl test\nrm a", "hidl test `a`", "hidl test $(a)", "hidl test %a%",
            "hidl test & a", "python a.py", "bash -c hidl", "git push", "git -C a status", "npx a", "npm exec a", "npm run", "./hidl test", "C:\\a\\hidl.exe test", "a.bat test",
            "git pull", "git stash drop", "cargo publish", "cargo clean", "npm run deploy:prod", "npm run build-and-publish", "npm unpublish a", "dotnet nuget push a", "gradle build publish", "mvn clean install", "gh pr create",
            "uv run python a.py", "timeout 60 rm a", "Remove-Item a", "Invoke-WebRequest a", "kubectl delete a", "rg left ../other", "cat /etc/hosts", "deploy",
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
