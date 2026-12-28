//! What Hex tells every git that it starts, so that a repository's own settings start no program.
//!
//! Hex asks git by itself about every folder that somebody opens, and `.git/config` came with the folder. So git isn't
//! started before [`trust`] knows its settings, and nothing that writes before it knows the hooks. Behind that lies a
//! second line. Where the user hasn't said yes to the settings, the programs that Hex knows of are switched off as
//! well. What the user's own config names always stays as it is.

use std::cell::{Cell, OnceCell};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

use regex::bytes::{Regex, RegexBuilder};

use super::process::{DEFAULT_TIMEOUT, finish};
use super::refs::{git_folders, is_whole};
use super::trust::{self, About, Verdict};

/// Commands that only tell something. Hex runs them without being asked.
const READS: &[&str] =
    &["blame", "cat-file", "diff", "for-each-ref", "log", "ls-files", "remote", "rev-parse", "show", "status"];
/// A hook is looked for in a folder that can't be there.
const NO_HOOKS: [&str; 2] = ["-c", "core.hooksPath=/dev/null"];
static PROGRAMS: LazyLock<Regex> = LazyLock::new(|| names(r"^(filter\..*|lfs\.extension\..*|hook\..*\.command)$"));
/// What git may start for the network. It gives the name of a remote to a `git fetch` of its own, where one that begins
/// with `-` is an option, and an alias stands in for a helper that isn't installed. [`is_known`] has the harmless ones.
static NETWORK: LazyLock<Regex> = LazyLock::new(|| names(r"^(core\.(sshcommand|gitproxy|alternaterefscommand)|gc\.recentobjectshook|credential\.(.*\.)?helper|remote\..*\.(uploadpack|vcs)|remote\.-.*|extensions\.partialclone|alias\..*|protocol\..*|hook\..*\.command)$"));
/// What Hex doesn't start and somebody could miss in what it shows.
static SEEN: LazyLock<Regex> = LazyLock::new(|| names(r"^(core\.fsmonitor|filter\..*\.(clean|process)|diff\.external|diff\..*\.(textconv|command))$"));
/// How Git LFS writes itself into a config, which is the same everywhere.
const OF_LFS: &[&str] = &[
    "git-lfs clean -- %f",
    "git-lfs smudge -- %f",
    "git-lfs smudge --skip -- %f",
    "git-lfs filter-process",
    "git-lfs filter-process --skip",
];

thread_local! {
    static WITHOUT_HOOKS: Cell<bool> = const { Cell::new(false) };
}

/// Whether what writes on this thread leaves the hooks of the project out, because the user said so.
pub(super) fn leave_hooks_out(is_so: bool) {
    WITHOUT_HOOKS.set(is_so);
}

/// Puts `arguments` on a `git` that will run in `folder`. An error says why that `git` mustn't be started.
pub(super) fn give(git: &mut Command, folder: &Path, arguments: &[&str]) -> Result<(), String> {
    trust::is_of_another_git(git);
    // A status that nobody waits for must not get in the way of another git, in a submodule neither.
    git.env("GIT_OPTIONAL_LOCKS", "0");
    // Git's own monitor only makes a status faster, so nobody misses anything. And git can take an alias with nearly
    // the right name for a helper that isn't there.
    git.args(["-c", "core.fsmonitor=false", "-c", "help.autocorrect=0"]);
    let at = verb(arguments);
    let (before, rest) = arguments.split_at(at);
    let is_stash = rest.first() == Some(&"stash");
    // Neither of them looks at a repository.
    let is_new = rest.first() == Some(&"init") && fs::symlink_metadata(folder.join(".git")).is_err();
    if is_new || rest == ["--version"] {
        git.args(NO_HOOKS).args(arguments);
        return Ok(());
    }
    let is_trusted = match trust::look(folder) {
        Verdict::Harmless => false,
        Verdict::Trusted => true,
        Verdict::Unknown(asked) => return Err(asked.told()),
    };
    let reads = match rest {
        ["stash", what, ..] => ["list", "show"].contains(what),
        ["config", how, ..] => how.starts_with("--get"),
        [verb, ..] => READS.contains(verb),
        [] => false,
    };
    if !reads {
        if rest.starts_with(&["rebase", "--continue"]) {
            goes_on_without_commands(folder)?;
        }
        // A fetch that nobody asked for has them off already.
        if !before.windows(2).any(|pair| pair == NO_HOOKS) {
            hooks(git, folder, rest.first() == Some(&"push"))?;
        }
        // Git would go into every submodule that a commit names, and nobody can be asked about those beforehand.
        git.args(["-c", "submodule.recurse=false"]);
        git.args(before).args(rest.first());
        if matches!(rest, ["fetch" | "pull" | "push", ..]) {
            git.arg("--no-recurse-submodules");
        }
        git.args(rest.iter().skip(1));
        return Ok(());
    }
    git.args(NO_HOOKS).args(["-c", "log.showSignature=false"]).args(before);
    let (verb, rest) = rest.split_at(if is_stash { 2 } else { 1 });
    git.args(verb);
    match verb {
        ["status"] => {
            // A submodule has a config of its own, and git would ask it with that.
            git.arg("--ignore-submodules=dirty");
        }
        ["blame"] => {
            git.arg("--no-textconv");
        }
        ["diff" | "log" | "show"] | ["stash", "show"] => {
            git.args(["--no-ext-diff", "--no-textconv", "--submodule=short", "--ignore-submodules=dirty"]);
        }
        _ => {}
    }
    git.args(rest);
    if is_trusted {
        return Ok(());
    }
    let own = OwnConfig::of(folder);
    if matches!(verb, ["status" | "blame" | "diff" | "log" | "show"] | ["stash", "show"]) {
        without_programs(git, &own)?;
    }
    // Git gets what a partial clone lacks over the network, in the middle of a `show` or a list of the branches.
    if mentions(folder, &["promisor", "partialclone"]) && !network_programs(&own)?.is_empty() {
        git.env("GIT_NO_LAZY_FETCH", "1").env("GIT_ALLOW_PROTOCOL", "none");
    }
    Ok(())
}

/// An error if a rebase that waits has commands among its steps. They lie in the git folder and aren't in any list.
fn goes_on_without_commands(folder: &Path) -> Result<(), String> {
    let (own, _) = git_folders(folder).ok_or("The rebase can't be found.")?;
    let steps = match fs::read(own.join("rebase-merge/git-rebase-todo")) {
        Ok(steps) => steps,
        Err(error) if super::layout::is_missing(&error) => return Ok(()),
        Err(error) => return Err(format!("Hex can't read the steps of the rebase. {error}")),
    };
    let steps = String::from_utf8_lossy(&steps);
    let mut words = steps.lines().filter_map(|step| step.split_whitespace().next());
    if words.any(|word| ["exec", "x"].iter().any(|command| word.eq_ignore_ascii_case(command))) {
        return Err("This rebase has commands among its steps, which Hex doesn't run. \
                    Go on with `git rebase --continue` in the terminal."
            .to_owned());
    }
    Ok(())
}

/// An error if something that writes would run a hook that nobody has said yes to.
fn hooks(git: &mut Command, folder: &Path, pushes: bool) -> Result<(), String> {
    let without = WITHOUT_HOOKS.get();
    let asked = trust::before_writing(folder, pushes, false);
    if let Some(asked) = asked.iter().find(|asked| !(without && asked.about == About::Hooks && asked.is_of(folder))) {
        return Err(asked.told());
    }
    if without && pushes && trust::may_push_to_itself(folder) {
        return Err("This push can end in the project itself, where its hooks can't be left out.".to_owned());
    }
    if without {
        git.args(NO_HOOKS);
        let off: Vec<String> = trust::own_hooks(folder).iter().map(|hook| format!("{hook}.enabled")).collect();
        switch_off(git, &off);
    }
    Ok(())
}

/// The arguments for a fetch that nobody asked for, or why there is none.
pub(super) fn fetch_unasked(folder: &Path) -> Result<Vec<&'static str>, String> {
    let is_trusted = trust::look(folder) == Verdict::Trusted;
    let programs = if is_trusted { Vec::new() } else { network_programs(&OwnConfig::of(folder))? };
    if !programs.is_empty() {
        return Err(format!("{} of this repository names a program for the network", listed(&programs)));
    }
    let mut arguments = NO_HOOKS.to_vec();
    arguments.extend(["-c", "gc.auto=0", "-c", "maintenance.auto=false"]);
    // A submodule could name such a program in its own config.
    arguments.extend(["fetch", "--all", "--prune", "--quiet", "--no-recurse-submodules"]);
    Ok(arguments)
}

/// Where the verb stands, behind the options for git itself.
fn verb(arguments: &[&str]) -> usize {
    let mut at = 0;
    while let Some(option) = arguments.get(at) {
        match *option {
            "-c" | "-C" => at += 2,
            "--version" => break,
            option if option.starts_with('-') => at += 1,
            _ => break,
        }
    }
    at.min(arguments.len())
}

/// Takes the filters and hooks away that only the repository's own config names. A file then counts as changed if a
/// filter would have made another one of it.
fn without_programs(git: &mut Command, own: &OwnConfig) -> Result<(), String> {
    // `core.hooksPath` is in many configs and already dealt with, a hook of the config itself starts with a bracket.
    if !mentions(own.folder, &["filter", "lfs", "[hook"]) {
        return Ok(());
    }
    let own = own.fitting(&PROGRAMS)?;
    // Git LFS starts what its extensions name.
    let has_lfs_extension = own.iter().any(|entry| entry.key.starts_with("lfs."));
    let mut off: Vec<String> = Vec::new();
    for Entry { key, value, is_text, .. } in own {
        let before = off.len();
        if let Some(hook) = key.strip_suffix(".command").filter(|key| key.starts_with("hook.")) {
            off.push(format!("{hook}.enabled"));
        } else if key.starts_with("filter.") && (has_lfs_extension || !OF_LFS.contains(&value.as_str())) {
            off.push(key.clone());
        }
        if off.len() > before && !is_text {
            return Err(format!(
                "The config of this repository names a program in a way that Hex can't switch off ({}), so Hex doesn't ask \
                 git about it",
                listed(&off[before..])
            ));
        }
    }
    if has_lfs_extension {
        off.extend(["clean", "smudge", "process", "required"].map(|what| format!("filter.lfs.{what}")));
    }
    switch_off(git, &off);
    Ok(())
}

/// Gives each of these settings a value that starts nothing.
fn switch_off(git: &mut Command, off: &[String]) {
    // By these variables and not with `-c`, since a filter can have a `=` in its name.
    let before = std::env::var("GIT_CONFIG_COUNT").ok().and_then(|count| count.parse().ok()).unwrap_or(0_usize);
    for (at, key) in off.iter().enumerate() {
        let value = if key.ends_with(".required") || key.ends_with(".enabled") { "false" } else { "" };
        git.env(format!("GIT_CONFIG_KEY_{}", before + at), key);
        git.env(format!("GIT_CONFIG_VALUE_{}", before + at), value);
    }
    if !off.is_empty() {
        git.env("GIT_CONFIG_COUNT", (before + off.len()).to_string());
    }
}

/// What Hex doesn't do for a repository by itself, because its own config names a program there. The names of the
/// entries say why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    look: Vec<String>,
    fetch: Vec<String>,
    has_submodules: bool,
    /// How a push would treat the submodules in a terminal.
    push_mode: Option<&'static str>,
    /// Whether a switch in a terminal would bring them along.
    follows: bool,
}

/// How a push in `folder` would treat the submodules in a terminal, if there are any and somebody has set that.
pub(super) fn push_mode(folder: &Path) -> Option<&'static str> {
    folder.join(".gitmodules").is_file().then(|| trust::push_mode(folder)).flatten()
}

impl LeftOut {
    pub(super) fn of(folder: &Path) -> Self {
        let has_submodules = folder.join(".gitmodules").is_file();
        let push_mode = push_mode(folder);
        let follows = has_submodules && trust::recurses(folder);
        // There git runs as in a terminal.
        if trust::look(folder) == Verdict::Trusted {
            return Self { has_submodules, push_mode, follows, ..Self::default() };
        }
        let own = OwnConfig::of(folder);
        let look = if mentions(folder, &["fsmonitor", "filter", "external", "textconv", "command"]) {
            let is_program = |key: &str, value: &str| match key {
                // Git's own monitor. It only saves time.
                "core.fsmonitor" => !["true", "false", "yes", "no", "on", "off", "1", "0", ""].contains(&value),
                _ => !value.is_empty() && !OF_LFS.contains(&value),
            };
            let seen = own.fitting(&SEEN).unwrap_or_default().into_iter();
            seen.filter(|entry| is_program(&entry.key, &entry.value)).map(|entry| entry.key.clone()).collect()
        } else {
            Vec::new()
        };
        let fetch = network_programs(&own).unwrap_or_default();
        Self { look, fetch, has_submodules, push_mode, follows }
    }

    /// What to know before a push, with the command that does what Hex leaves out.
    pub fn told_of_push(&self) -> Option<String> {
        let mode = self.push_mode?;
        Some(format!("Push in Hex doesn't check or push the submodules. This does: git push --recurse-submodules={mode}"))
    }

    /// The same for a switch or a pull. A commit of everything would otherwise take the submodules back unnoticed.
    pub fn told_of_switch(&self) -> Option<String> {
        let told = "After a switch or a pull in Hex the submodules stay as they were. This brings them along: git submodule update --recursive";
        self.follows.then(|| told.to_owned())
    }

    /// One line about it, if there is something. `fetches` says whether Hex would fetch by itself.
    pub fn told(&self, name: &str, fetches: bool) -> Option<String> {
        let mut parts = Vec::new();
        if !self.look.is_empty() {
            parts.push(format!("Hex shows it without what its own config would start for that ({})", listed(&self.look)));
        }
        if fetches && !self.fetch.is_empty() {
            let why = listed(&self.fetch);
            parts.push(format!("the background fetch is off, since its own config names a program for it ({why})"));
        }
        if self.has_submodules {
            parts.push("changes that aren't committed in a submodule are only shown in the submodule".to_owned());
        }
        (!parts.is_empty()).then(|| format!("{name}: {}.", parts.join("; ")))
    }
}

/// Names that a stranger can have written, short and without anything that a line can't show.
fn listed(keys: &[String]) -> String {
    let shown = |key: &String| -> String {
        let plain = key.chars().map(|c| if c.is_ascii_graphic() { c } else { '?' });
        plain.take(48).collect()
    };
    let first: Vec<String> = keys.iter().take(3).map(shown).collect();
    let more = if keys.len() > 3 { format!(" and {} more", keys.len() - 3) } else { String::new() };
    format!("{}{more}", first.join(", "))
}

/// The entries of the repository's own config by which git would start a program for the network.
fn network_programs(own: &OwnConfig) -> Result<Vec<String>, String> {
    let words = ["sshcommand", "gitproxy", "alternaterefs", "recentobjects", "helper", "uploadpack", "vcs", "protocol", "[hook", "alias", "partialclone"];
    // The `-` that a remote's name begins with, in all the ways to write it.
    let dashes = ["\"-", "\"\\-", ".-"];
    if !mentions(own.folder, &words) && !mentions(own.folder, &dashes) {
        return Ok(Vec::new());
    }
    let own = own.fitting(&NETWORK)?.into_iter();
    Ok(own.filter(|entry| !is_known(&entry.key, &entry.value)).map(|entry| entry.key.clone()).collect())
}

/// Entries that many repositories have and that name no program of theirs for the network.
fn is_known(key: &str, value: &str) -> bool {
    if key == "extensions.partialclone" {
        return !value.starts_with('-');
    }
    // `[alias ""]` is the same as `[alias]`, and `[alias "REMOTE-x"]` fits a `git remote-x` too.
    if let Some(name) = key.strip_prefix("alias.") {
        let name = name.trim_start_matches('.').to_lowercase();
        return !["credential-", "remote-"].iter().any(|helper| name.starts_with(helper));
    }
    if key.starts_with("credential.") && key.ends_with(".helper") {
        return value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    }
    // `ssh -i ~/.ssh/work -o IdentitiesOnly=yes`, for somebody with several keys.
    let is_plain = |c: char| c.is_ascii_alphanumeric() || " ~_-=./:\\".contains(c);
    let mut words = value.split_whitespace();
    if key != "core.sshcommand" || !value.chars().all(is_plain) || words.next() != Some("ssh") {
        return false;
    }
    while let Some(word) = words.next() {
        let next = words.next();
        let fits = match word {
            "-i" => next.is_some_and(|key| !key.starts_with('-')),
            "-o" => next.is_some_and(|option| option.eq_ignore_ascii_case("IdentitiesOnly=yes")),
            _ => false,
        };
        if !fits {
            return false;
        }
    }
    true
}

/// Whether the repository's own config has one of these words in it or takes in another file. Most have none, and that
/// saves a second `git` for each question.
fn mentions(folder: &Path, words: &[&str]) -> bool {
    // Git passes over a `.git` that isn't whole and takes the config of a folder further up.
    let Some((own, common)) = git_folders(folder).filter(|(own, common)| is_whole(own, common)) else { return true };
    let mut texts = Vec::new();
    for file in [common.join("config"), own.join("config.worktree")] {
        match fs::read(&file) {
            Ok(bytes) => texts.push(String::from_utf8_lossy(&bytes).to_ascii_lowercase()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return true,
        }
    }
    texts.iter().any(|text| text.contains("include") || words.iter().any(|word| text.contains(word)))
}

/// Finds names as `git config --get-regexp` does in the language `C`, where `.` fits every byte.
fn names(wanted: &str) -> Regex {
    let names = RegexBuilder::new(wanted).unicode(false).dot_matches_new_line(true).build();
    names.expect("the names that Hex looks for are written right")
}

/// One line of a config.
#[derive(Debug, PartialEq)]
struct Entry {
    /// The key as it stands there.
    name: Vec<u8>,
    key: String,
    value: String,
    /// Whether the key is as it stands there. Git takes any bytes for a name, and only text can be given back to it.
    is_text: bool,
}

/// The entries that the user's own config doesn't have, read once for all that is looked for in them. Starting git takes
/// far longer on Windows than the rest of a question.
struct OwnConfig<'a> {
    folder: &'a Path,
    entries: OnceCell<Vec<Entry>>,
}

impl<'a> OwnConfig<'a> {
    fn of(folder: &'a Path) -> Self {
        Self { folder, entries: OnceCell::new() }
    }

    fn fitting(&self, wanted: &Regex) -> Result<Vec<&Entry>, String> {
        let entries = match self.entries.get() {
            Some(entries) => entries,
            None => {
                let entries = own_config(self.folder)?;
                self.entries.get_or_init(|| entries)
            }
        };
        Ok(entries.iter().filter(|entry| wanted.is_match(&entry.name)).collect())
    }
}

/// While a config stays as it is and takes no other file in, git isn't asked again.
fn own_config(folder: &Path) -> Result<Vec<Entry>, String> {
    if !mentions(folder, &[])
        && let Some(entries) = trust::own_entries(folder)
    {
        return Ok(entries.iter().map(|entry| entry_of(entry)).collect());
    }
    asked_config(folder, &["--list"])
}

/// The same from git. It reads every file that the config takes in and starts nothing for that.
fn asked_config(folder: &Path, what: &[&str]) -> Result<Vec<Entry>, String> {
    let ask = |scope: &[&str]| {
        let mut git = horizon_tooling::process::hidden("git");
        trust::is_of_another_git(&mut git);
        git.current_dir(folder).env("LC_ALL", "C");
        git.args(["config", "-z"]).args(scope).args(what);
        finish(git, &["config"], None, DEFAULT_TIMEOUT)
    };
    // It ends with 1 if there is none. One from before 2020 can't tell the scope, then all of them count as its own.
    let (exit, said, _) = ask(&["--show-scope"])?;
    if matches!(exit, 0 | 1) {
        let mut parts = said.split(|byte| *byte == 0);
        let mut own = Vec::new();
        while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
            if ![b"system".as_slice(), b"global", b"command"].contains(&scope) {
                own.push(entry_of(entry));
            }
        }
        return Ok(own);
    }
    match ask(&[])? {
        (0 | 1, said, _) => {
            Ok(said.split(|byte| *byte == 0).filter(|entry| !entry.is_empty()).map(entry_of).collect())
        }
        // Then Hex doesn't know what git would start.
        (_, _, why) => Err(String::from_utf8_lossy(&why).trim().to_owned()),
    }
}

fn entry_of(entry: &[u8]) -> Entry {
    let end = entry.iter().position(|byte| *byte == b'\n').unwrap_or(entry.len());
    let (key, value) = (&entry[..end], entry.get(end + 1..).unwrap_or_default());
    let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
    Entry { name: key.to_vec(), key: text(key), value: text(value), is_text: std::str::from_utf8(key).is_ok() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_parts::{Part, in_parts};
    use crate::vcs::repository::{GitRepository, Refs};
    use crate::vcs::test_repository::make;
    use std::path::PathBuf;
    use std::process::Stdio;
    use std::sync::OnceLock;

    /// A repository whose config will name a command that only writes a file.
    struct Scratch {
        folder: PathBuf,
        root: PathBuf,
        marker: PathBuf,
    }

    /// What git makes of a new repository with its commits. The next ones of a test are copies, since Windows needs
    /// longer to start git ten times than for all the rest. A folder has no content.
    static MADE: OnceLock<Vec<(PathBuf, Option<Vec<u8>>)>> = OnceLock::new();

    fn all_in(folder: &Path, root: &Path, found: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            let name = path.strip_prefix(root).unwrap().to_owned();
            if path.is_dir() {
                found.push((name, None));
                all_in(&path, root, found);
            } else {
                found.push((name, Some(fs::read(&path).unwrap())));
            }
        }
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            // These tests are about what lies behind the first line.
            trust::switch_off(true);
            let folder = std::env::temp_dir().join(format!("hex-guard-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            let root = folder.join("repo");
            fs::create_dir_all(&root).unwrap();
            let scratch = Self { marker: folder.join("marker"), root, folder };
            let made = MADE.get_or_init(|| {
                scratch.make();
                let mut found = Vec::new();
                all_in(&scratch.root, &scratch.root, &mut found);
                found
            });
            for (name, content) in made {
                let path = scratch.root.join(name);
                match content {
                    _ if path.exists() => {}
                    None => fs::create_dir_all(path).unwrap(),
                    Some(content) => fs::write(path, content).unwrap(),
                }
            }
            // As long as before, so that git has to compare what is in it.
            fs::write(scratch.root.join("a.txt"), "six\n").unwrap();
            scratch
        }

        fn make(&self) {
            self.git(&["init", "-q", "-b", "main"]);
            self.write("[user]\n\tname = T\n\temail = t@example.com\n[commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n");
            fs::write(self.root.join(".gitattributes"), "*.txt filter=x diff=x\n").unwrap();
            make(&self.root, &[("main", "A step", &[("a.txt", "one\n")]), ("main", "A step", &[("a.txt", "two\n")])]);
            fs::write(self.root.join("a.txt"), "put away\n").unwrap();
            self.git(&["stash", "push", "-q"]);
        }

        /// Git as it is, without anything of Hex. It says whether the command ran.
        fn git(&self, arguments: &[&str]) -> bool {
            let _ = fs::remove_file(&self.marker);
            let mut git = Command::new("git");
            git.args(arguments).current_dir(&self.root).env("GIT_OPTIONAL_LOCKS", "0").stdin(Stdio::null());
            git.env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never").env("GIT_ASKPASS", "");
            git.output().unwrap();
            self.ran()
        }

        /// Adds an entry, without git unless there may be one of this name already, whose place it has to take.
        fn config(&self, key: &str, value: &str) {
            let (section, name) = key.rsplit_once('.').unwrap();
            let before = fs::read_to_string(self.root.join(".git/config")).unwrap_or_default().to_lowercase();
            if before.is_empty() || before.contains(&format!("\t{} =", name.to_lowercase())) {
                self.git(&["config", key, value]);
                return;
            }
            let quoted = |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
            let heading = section.split_once('.').map_or_else(|| section.to_owned(), |(section, sub)| format!("{section} {}", quoted(sub)));
            self.write(format!("[{heading}]\n\t{name} = {}\n", quoted(value)));
        }

        /// Puts lines into the config as they are.
        fn write(&self, lines: impl AsRef<[u8]>) {
            let mut config = fs::read(self.root.join(".git/config")).unwrap();
            config.extend(lines.as_ref());
            fs::write(self.root.join(".git/config"), config).unwrap();
        }

        /// Takes away what stands behind a name, as a partial clone lacks it.
        fn lose(&self, name: &str) {
            let said = Command::new("git").args(["rev-parse", name]).current_dir(&self.root).output().unwrap();
            let id = String::from_utf8(said.stdout).unwrap();
            let object = self.root.join(".git/objects").join(&id[..2]).join(id[2..].trim());
            // It is read-only, and Windows doesn't take such a file away.
            fs::rename(&object, self.folder.join("lost")).unwrap();
        }

        /// The command, for the shell that git gives it to.
        fn command(&self) -> String {
            format!("echo ran >> '{}'", self.marker.to_string_lossy().replace('\\', "/"))
        }

        fn ran(&self) -> bool {
            self.marker.exists()
        }

        /// Everything that Hex asks without being told to, and what it shows of a commit or a stash.
        fn look(&self, root: &Path) {
            let _ = fs::remove_file(&self.marker);
            let git = GitRepository::new(root);
            let file = root.join("a.txt");
            let _ = (git.status(), git.refs(Refs::All), git.log("HEAD", 9), git.file_log(&file, 9));
            let _ = (git.has_commit(), git.conflict_count(), git.staged_content(&file), git.diff_texts(&file, true));
            let _ = (git.diff_file(&file, false), git.diff_file(&file, true), git.blame(&file, "six\n"));
            let _ = (git.show_commit("HEAD"), git.stash_list(), git.stash_show(0), git.last_message());
            let _ = (git.standing(), git.unmerged_files(), git.recent_messages(3));
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            trust::switch_off(false);
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    /// A computer that says to every question that it needs a password first.
    fn asks_for_a_password() -> std::net::SocketAddr {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.read(&mut [0; 4096]);
                let no = "HTTP/1.1 401 No\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(no.as_bytes());
            }
        });
        at
    }

    const LOOKS: &[&[&str]] = &[&["status", "--porcelain"], &["diff"], &["show", "HEAD"], &["stash", "show", "-p"]];

    #[test]
    fn looking_at_a_repository_starts_nothing_that_its_config_names() {
        let cases: &[(&str, &[&str], &str)] = &[
            ("monitor", &["core.fsmonitor"], " #"),
            ("clean", &["filter.x.clean"], "; cat"),
            ("named", &["filter.x=y.clean", "filter.x.clean"], "; cat"),
            ("process", &["filter.x.process"], ""),
            ("textconv", &["diff.x.textconv"], "; cat"),
            ("external", &["diff.external"], " #"),
            ("driver", &["diff.x.command"], " #"),
        ];
        std::thread::scope(|threads| {
            for (name, keys, end) in cases {
                threads.spawn(move || {
                    let scratch = Scratch::new(name);
                    for key in *keys {
                        scratch.config(key, &format!("{}{end}", scratch.command()));
                    }
                    assert!(LOOKS.iter().any(|look| scratch.git(look)), "{name} does nothing in git itself");
                    scratch.look(&scratch.root);
                    assert!(!scratch.ran(), "{name}");
                    let changed = GitRepository::new(&scratch.root).status().unwrap();
                    assert!(format!("{changed:?}").contains("a.txt"), "{name}: {changed:?}");
                    let diff = GitRepository::new(&scratch.root).diff_file(&scratch.root.join("a.txt"), false).unwrap();
                    assert!(format!("{diff:?}").contains("six"), "{name}: {diff:?}");
                });
            }
        });
    }

    /// A folder that somebody got with its `.git` in it can have that anywhere.
    #[test]
    fn a_git_file_that_points_elsewhere_and_a_linked_tree_are_looked_at_too() {
        let scratch = Scratch::new("elsewhere");
        fs::rename(scratch.root.join(".git"), scratch.folder.join("elsewhere")).unwrap();
        fs::write(scratch.root.join(".git"), "gitdir: ../elsewhere\n").unwrap();
        scratch.config("filter.x.clean", &format!("{}; cat", scratch.command()));
        scratch.config("diff.x.textconv", &format!("{}; cat", scratch.command()));
        assert!(LOOKS.iter().any(|look| scratch.git(look)));
        scratch.look(&scratch.root);
        assert!(!scratch.ran());

        // A linked tree has a config of its own beside the one it shares.
        let scratch = Scratch::new("linked");
        let tree = scratch.folder.join("tree");
        scratch.config("extensions.worktreeConfig", "true");
        scratch.git(&["worktree", "add", "-q", "-b", "other", &tree.to_string_lossy()]);
        let own = tree.to_string_lossy().into_owned();
        scratch.git(&["-C", &own, "config", "--worktree", "filter.x.clean", &format!("{}; cat", scratch.command())]);
        fs::write(tree.join("a.txt"), "six\n").unwrap();
        assert!(scratch.git(&["-C", &own, "diff"]));
        scratch.look(&tree);
        assert!(!scratch.ran());
    }

    /// Git takes only the end of the line off, so ` real` is another folder than `real`.
    #[test]
    fn hex_looks_into_the_same_shared_folder_as_git() {
        let scratch = Scratch::new("shared");
        let git = scratch.root.join(".git");
        for name in ["real", " real"] {
            fs::create_dir_all(git.join(name)).unwrap();
            fs::rename(git.join("objects"), git.join(name).join("objects")).unwrap();
            fs::rename(git.join("refs"), git.join(name).join("refs")).unwrap();
            fs::copy(git.join("config"), git.join(name).join("config")).unwrap();
            if name == "real" {
                // The harmless one is only there to be found by somebody who reads the name wrong.
                fs::rename(git.join("real/objects"), git.join("objects")).unwrap();
                fs::rename(git.join("real/refs"), git.join("refs")).unwrap();
                fs::create_dir_all(git.join("real/objects")).unwrap();
                fs::create_dir_all(git.join("real/refs")).unwrap();
            }
        }
        fs::write(git.join("commondir"), " real\n").unwrap();
        let own = format!("[filter \"x\"]\n\tclean = \"{}; cat\"\n", scratch.command());
        let config = fs::read_to_string(git.join(" real/config")).unwrap();
        fs::write(git.join(" real/config"), config + &own).unwrap();
        assert!(scratch.git(&["diff"]), "git itself reads the other folder");
        scratch.look(&scratch.root);
        assert!(!scratch.ran());

        fs::write(git.join("commondir"), b"\xffreal\n").unwrap();
        assert_eq!(git_folders(&scratch.root), None, "a name that isn't text");
        assert!(mentions(&scratch.root, &["filter"]));
        fs::write(git.join("commondir"), "real\r\n").unwrap();
        assert_eq!(git_folders(&scratch.root), Some((git.clone(), git.join("real"))));
        fs::remove_file(git.join("commondir")).unwrap();
        assert_eq!(git_folders(&scratch.root), Some((git.clone(), git)));
    }

    #[test]
    fn a_git_folder_that_git_passes_over_doesnt_count() {
        let scratch = Scratch::new("whole");
        let git = scratch.root.join(".git");
        assert!(is_whole(&git, &git));
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            fs::rename(git.join("HEAD"), git.join("real")).unwrap();
            symlink("real", git.join("HEAD")).unwrap();
            assert!(!is_whole(&git, &git), "a link");
            fs::rename(git.join("real"), git.join("HEAD")).unwrap();
            assert!(is_whole(&git, &git));
            fs::set_permissions(git.join("refs"), fs::Permissions::from_mode(0o600)).unwrap();
            assert!(!is_whole(&git, &git), "nobody may enter");
            fs::set_permissions(git.join("refs"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::rename(git.join("refs"), git.join("others")).unwrap();
        assert!(!is_whole(&git, &git));
    }

    /// Nobody can give git such a name back to switch it off.
    #[test]
    fn a_filter_whose_name_isnt_text_means_that_git_isnt_asked() {
        let scratch = Scratch::new("bytes");
        let lines = [b"[filter \"\xff\"]\n\tclean = \"".as_slice(), scratch.command().as_bytes(), b"; cat\"\n"].concat();
        scratch.write(lines);
        fs::write(scratch.root.join(".gitattributes"), b"*.txt filter=\xff\n").unwrap();
        assert!(scratch.git(&["diff"]), "it does nothing in git itself");
        scratch.look(&scratch.root);
        assert!(!scratch.ran());
        let why = GitRepository::new(&scratch.root).status().unwrap_err();
        assert!(why.contains("can't switch off") && why.contains("filter."), "{why}");

        // Bytes that name no program stop nothing.
        let scratch = Scratch::new("bytes-elsewhere");
        scratch.write(b"[user]\n\tname = J\xfcrgen\n[branch \"\xff\"]\n\tremote = x\n[filter \"y\"]\n\tclean = cat\n");
        assert!(GitRepository::new(&scratch.root).status().is_ok());
        // A filter without a name is one too.
        let scratch = Scratch::new("nameless");
        scratch.write(format!("[filter \"\"]\n\tclean = \"{}; cat\"\n", scratch.command()));
        fs::write(scratch.root.join(".gitattributes"), "*.txt filter=\n").unwrap();
        assert!(scratch.git(&["diff"]));
        scratch.look(&scratch.root);
        assert!(!scratch.ran());
        assert!(GitRepository::new(&scratch.root).status().is_ok());
    }

    /// What is kept of a config has to be what git would say, and only for as long as it says that.
    #[test]
    fn a_config_that_stays_as_it_is_is_read_once() {
        let started = || crate::vcs::process::STARTED.get();
        let scratch = Scratch::new("once");
        let root = &scratch.root;
        scratch.write(b"[FILTER \"With = Sign\"]\n\tClean = a; b # c\n\tsmudge\n\tprocess = \"two\\nlines\"\n[filter \"x\"]\n\tclean = cat\n\tclean = tac\n");
        scratch.write(b"[filter \"\xff\"]\n\tclean = \xfc\n[lfs \"extension.Foo\"]\n\tclean = y\n[hook \"One.Two\"]\n\tcommand = z\n[hooks]\n\tcommand = no\n");
        scratch.write(b"[Core]\n\tsshCommand = ssh -i ~/.ssh/work\n\tFSMonitor\n[remote \"-x\"]\n\turl = a\n[Credential \"https://a.b\"]\n\tHELPER = store\n");
        scratch.write(b"[alias]\n\tST = status\n[protocol]\n\tversion = 2\n[diff]\n\texternal = d\n[diff \"X\"]\n\ttextConv = e\n");
        scratch.config("extensions.worktreeConfig", "true");
        fs::write(root.join(".git/config.worktree"), "[filter \"of-tree\"]\n\tclean = f\n").unwrap();
        assert!(trust::own_entries(root).is_some(), "nothing is taken in");
        for (wanted, least) in [(&*PROGRAMS, 9), (&*NETWORK, 6), (&*SEEN, 8)] {
            let said = asked_config(root, &["--get-regexp", wanted.as_str()]).unwrap();
            assert!(said.len() >= least, "{wanted}: {said:?}");
            let before = started();
            assert_eq!(OwnConfig::of(root).fitting(wanted).unwrap(), said.iter().collect::<Vec<_>>(), "{wanted}");
            assert_eq!(started(), before, "{wanted}: git wasn't asked again");
        }

        // Another config is another answer, also in the file of the work tree.
        scratch.write(b"[filter \"later\"]\n\tclean = g\n");
        let has = |key: &str| OwnConfig::of(root).fitting(&PROGRAMS).unwrap().iter().any(|entry| entry.key == key);
        assert!(has("filter.later.clean") && has("filter.of-tree.clean"));
        fs::write(root.join(".git/config.worktree"), "[filter \"of-now\"]\n\tclean = f\n").unwrap();
        assert!(has("filter.of-now.clean") && !has("filter.of-tree.clean"));

        // The whole text counts. A change that keeps the length and the time of the file is one as well.
        let config = root.join(".git/config");
        let (mut text, time) = (fs::read(&config).unwrap(), fs::metadata(&config).unwrap().modified().unwrap());
        let at = text.windows(5).position(|part| part == b"later").unwrap();
        text[at..at + 5].copy_from_slice(b"after");
        fs::write(&config, text).unwrap();
        fs::File::options().write(true).open(&config).unwrap().set_modified(time).unwrap();
        assert!(has("filter.after.clean") && !has("filter.later.clean"));

        // What another file says can change without a trace in the config, so git is asked each time.
        fs::write(root.join(".git/more"), "[filter \"more\"]\n\tclean = h\n").unwrap();
        scratch.config("include.path", "more");
        assert!(has("filter.more.clean"));
        fs::write(root.join(".git/more"), "[filter \"other\"]\n\tclean = h\n").unwrap();
        assert!(has("filter.other.clean") && !has("filter.more.clean"));
        let (own, before) = (OwnConfig::of(root), started());
        assert!(own.fitting(&PROGRAMS).unwrap().len() > 9 && own.fitting(&NETWORK).unwrap().len() >= 6);
        assert_eq!(started(), before + 1, "once for one question");
    }

    #[test]
    fn a_config_that_git_cant_read_is_an_error_with_gits_words() {
        let scratch = Scratch::new("unreadable");
        scratch.write("[filter \"x\"\n");
        let why = GitRepository::new(&scratch.root).status().unwrap_err();
        assert!(why.contains("bad config"), "{why}");
        assert!(GitRepository::new(&scratch.root).fetch_unasked().is_err());
    }

    #[test]
    fn a_submodule_starts_nothing_by_a_config_of_its_own() {
        let inner = Scratch::new("inner");
        let scratch = Scratch::new("outer");
        let from = inner.root.to_string_lossy().into_owned();
        scratch.git(&["-c", "protocol.file.allow=always", "submodule", "add", "-q", &from, "sub"]);
        scratch.git(&["commit", "-qam", "A submodule"]);
        let sub = scratch.root.join("sub");
        for (key, end) in [("core.fsmonitor", " #"), ("filter.x.clean", "; cat"), ("diff.x.textconv", "; cat")] {
            scratch.git(&["-C", "sub", "config", key, &format!("{}{end}", scratch.command())]);
        }
        fs::write(sub.join("a.txt"), "six\n").unwrap();
        assert!(scratch.git(&["status"]), "git itself asks the submodule");
        scratch.look(&scratch.root);
        assert!(!scratch.ran(), "from outside");
        scratch.look(&sub);
        assert!(!scratch.ran(), "opened itself");
        let told = LeftOut::of(&scratch.root).told("outer", true).unwrap();
        assert!(told.contains("only shown in the submodule"), "{told}");
    }

    in_parts!(a_file_that_the_config_takes_in_counts_as_the_repositorys_own, files_taken_in, one two);

    fn files_taken_in(part: Part) {
        for (at, key) in ["include.path", "includeIf.onbranch:main.path"].into_iter().enumerate().filter(|(n, _)| part.has(*n)) {
            let scratch = Scratch::new(&format!("include-{at}"));
            let command = scratch.command();
            let own = format!(
                "[filter \"x\"]\n\tclean = \"{command}; cat\"\n\trequired = true\n[core]\n\tsshCommand = \"{command} #\"\n"
            );
            fs::write(scratch.root.join(".git/more"), own).unwrap();
            scratch.config(key, "more");
            assert!(LOOKS.iter().any(|look| scratch.git(look)), "{key}");
            scratch.look(&scratch.root);
            assert!(!scratch.ran(), "{key}");
            // A filter that has to work would fail each question if it were only taken away.
            let git = GitRepository::new(&scratch.root);
            assert!(git.diff_file(&scratch.root.join("a.txt"), false).is_ok());
            assert!(git.fetch_unasked().is_err(), "{key}");
        }
    }

    in_parts!(a_broken_git_folder_doesnt_hide_the_config_of_the_one_around_it, broken_folders, one two three);

    fn broken_folders(part: Part) {
        let scratch = Scratch::new("broken");
        let inner = scratch.root.join("inner");
        fs::create_dir_all(inner.join(".git")).unwrap();
        fs::write(inner.join("a.txt"), "one\n").unwrap();
        scratch.git(&["add", "inner/a.txt"]);
        scratch.git(&["commit", "-qm", "Another"]);
        fs::write(inner.join("a.txt"), "two\n").unwrap();
        scratch.config("filter.x.clean", &format!("{}; cat", scratch.command()));
        for (_, head) in ["", "nothing", "ref: refs/heads/main"].into_iter().enumerate().filter(|(n, _)| part.has(*n)) {
            fs::write(inner.join(".git/HEAD"), head).unwrap();
            scratch.look(&inner);
            assert!(!scratch.ran(), "{head}");
        }
    }

    in_parts!(a_fetch_that_nobody_asked_for_starts_nothing_of_the_repository, unasked_fetches, one two three four);

    fn unasked_fetches(part: Part) {
        let far = Scratch::new("far");
        let near = far.root.to_string_lossy().into_owned();
        let asks_who = format!("http://{}/x", asks_for_a_password());
        let cases = [
            ("remote.origin.uploadpack", near.as_str(), ""),
            ("core.sshCommand", "ssh://localhost/x", ""),
            ("credential.helper", asks_who.as_str(), "!"),
            ("hook.x.command", near.as_str(), ""),
        ];
        for (_, (key, url, before)) in cases.into_iter().enumerate().filter(|(n, _)| part.has(*n)) {
            let scratch = Scratch::new(&format!("fetch-{}", key.replace('.', "-")));
            let git = GitRepository::new(&scratch.root);
            scratch.config("remote.origin.url", &near);
            scratch.config("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*");
            assert_eq!(git.fetch_unasked(), Ok(()));
            scratch.git(&["update-ref", "-d", "refs/remotes/origin/main"]);

            scratch.config("remote.origin.url", url);
            if key == "hook.x.command" {
                scratch.config("hook.x.event", "reference-transaction");
            }
            if key == "credential.helper" {
                // The helpers of the computer aren't asked after an empty one.
                scratch.config(key, "");
            }
            scratch.git(&["config", "--add", key, &format!("{before}{} #", scratch.command())]);
            let fires = scratch.git(&["fetch", "--all", "--quiet"]);
            // A git from before 2026 has no hooks in its config.
            assert!(fires || key == "hook.x.command", "{key} does nothing in git itself");
            let _ = fs::remove_file(&scratch.marker);
            assert!(git.fetch_unasked().unwrap_err().contains(&key.to_ascii_lowercase()), "{key}");
            scratch.look(&scratch.root);
            assert!(!scratch.ran(), "{key}");
            let told = LeftOut::of(&scratch.root);
            assert!(told.told("repo", true).unwrap().contains("the background fetch is off"), "{key}");
            assert_eq!(told.told("repo", false), None, "{key}");
        }
    }

    #[test]
    fn a_fetch_that_the_user_asks_for_is_gits_as_always() {
        let far = Scratch::new("far-asked");
        let scratch = Scratch::new("asked");
        scratch.config("remote.origin.url", &far.root.to_string_lossy());
        scratch.config("remote.origin.uploadpack", &format!("{} #", scratch.command()));
        let _ = fs::remove_file(&scratch.marker);
        let _ = GitRepository::new(&scratch.root).fetch();
        assert!(scratch.ran());
    }

    // Git gives names out of the config on to commands of its own.
    in_parts!(a_name_that_is_an_option_or_an_alias_stops_the_fetch_in_the_background, names_that_do_something, one two three);

    fn names_that_do_something(part: Part) {
        let far = Scratch::new("far-names");
        let near = far.root.to_string_lossy().replace('\\', "/");
        let asks_who = format!("http://{}/x", asks_for_a_password());
        let origin = |url: &str| format!("[remote \"origin\"]\n\turl = {url}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n");
        type Lines<'a> = &'a dyn Fn(&str) -> String;
        let cases: [(&str, Lines, &str); 7] = [
            ("option", &|it| format!("{}[remote \"--upload-pack={it} #\"]\n\turl = {near}\n", origin(&near)), "remote.-"),
            ("escaped", &|it| format!("{}[remote \"\\--upload-pack={it} #\"]\n\turl = {near}\n", origin(&near)), "remote.-"),
            (
                "credential",
                &|it| format!("{}[credential]\n\thelper =\n\thelper = foo\n[alias]\n\tcredential-foo = \"!{it} #\"\n", origin(&asks_who)),
                "alias.credential-foo",
            ),
            ("remote", &|it| format!("{}[alias]\n\tremote-foo = \"!{it} #\"\n", origin("foo::x")), "alias.remote-foo"),
            ("section", &|it| format!("{}[alias \"remote-foo\"]\n\tcommand = \"!{it} #\"\n", origin("foo::x")), "alias.remote-foo"),
            ("nameless", &|it| format!("{}[alias \"\"]\n\tremote-foo = \"!{it} #\"\n", origin("foo::x")), "alias..remote-foo"),
            ("capitals", &|it| format!("{}[alias \"REMOTE-foo\"]\n\tbar = \"!{it} #\"\n", origin("foo.bar::x")), "alias.REMOTE-foo.bar"),
        ];
        for (_, (name, lines, key)) in cases.into_iter().enumerate().filter(|(n, _)| part.has(*n)) {
            let scratch = Scratch::new(&format!("name-{name}"));
            scratch.write(lines(&scratch.command()));
            let fires = scratch.git(&["fetch", "--all", "--prune", "--quiet"]);
            // A git from before 2026 has no aliases with a name in quotes.
            assert!(fires || ["section", "nameless", "capitals"].contains(&name), "{name} does nothing in git itself");
            let _ = fs::remove_file(&scratch.marker);
            let why = GitRepository::new(&scratch.root).fetch_unasked().unwrap_err();
            assert!(why.contains(key), "{name}: {why}");
            assert!(!scratch.ran(), "{name}");
        }
        if part.at > 0 {
            return;
        }
        // Git can take the most similar alias. Only the name of the helper is wrong then, so nothing is said about it.
        let scratch = Scratch::new("name-near");
        let near_it = format!("[help]\n\tautocorrect = immediate\n[alias]\n\txremote-foo = \"!{} #\"\n", scratch.command());
        scratch.write(origin("foo::x") + &near_it);
        assert!(scratch.git(&["fetch", "--all", "--quiet"]), "it does nothing in git itself");
        let _ = fs::remove_file(&scratch.marker);
        assert!(GitRepository::new(&scratch.root).fetch_unasked().is_err());
        assert!(!scratch.ran());
        // Other names and aliases are everywhere and stop nothing.
        let scratch = Scratch::new("name-plain");
        scratch.write(format!("{}[alias]\n\tst = status\n[branch \"-x\"]\n\tremote = origin\n", origin(&near)));
        assert_eq!(GitRepository::new(&scratch.root).fetch_unasked(), Ok(()));
    }

    /// Git gets what is missing by itself, with whatever the config names for that.
    #[test]
    fn what_a_partial_clone_lacks_isnt_fetched_with_a_program_of_the_repository() {
        let far = Scratch::new("far-partial");
        let near = far.root.to_string_lossy().replace('\\', "/");
        let partial = format!("[remote \"origin\"]\n\turl = {near}\n\tpromisor = true\n[extensions]\n\tpartialClone = origin\n");
        let uploadpack = |it: &str| format!("{partial}[remote \"origin\"]\n\tuploadpack = \"{it} #\"\n");
        let option = |it: &str| format!("{partial}[remote \"--upload-pack={it} #\"]\n\tpromisor = true\n");
        let named = |it: &str| {
            format!("[remote \"origin\"]\n\turl = {near}\n[extensions]\n\tpartialClone = \"--upload-pack={it} #\"\n")
        };
        type Lines<'a> = &'a (dyn Fn(&str) -> String + Sync);
        let cases: [(&str, &str, Lines, &[&str]); 5] = [
            ("extension", "HEAD:a.txt", &named, &["diff"]),
            ("file", "HEAD:a.txt", &option, &["diff"]),
            ("commit", "HEAD", &uploadpack, &["status"]),
            ("branch", "old", &uploadpack, &["for-each-ref", "--sort=-committerdate", "--format=%(subject)"]),
            ("stash", "stash@{0}", &uploadpack, &["stash", "list"]),
        ];
        std::thread::scope(|threads| {
            for (name, lost, lines, asked) in cases {
                threads.spawn(move || {
                    let scratch = Scratch::new(&format!("partial-{name}"));
                    scratch.git(&["branch", "old", "HEAD~1"]);
                    scratch.config("core.repositoryformatversion", "1");
                    scratch.write(lines(&scratch.command()));
                    scratch.lose(lost);
                    assert!(scratch.git(asked), "{name} does nothing in git itself");
                    scratch.look(&scratch.root);
                    assert!(!scratch.ran(), "{name}");
                });
            }
        });
    }

    in_parts!(
        hooks_run_for_what_the_user_does_and_not_for_the_fetch_in_the_background,
        |part| hooks_in(["hooks", "repo/.git/hooks"][part.at]),
        in_a_folder_of_their_own in_the_repository
    );

    fn hooks_in(within: &str) {
        let name = within.replace(['/', '.'], "-");
        let far = Scratch::new(&format!("far-{name}"));
        let scratch = Scratch::new(&name);
        let hooks = scratch.folder.join(within);
        fs::create_dir_all(&hooks).unwrap();
        for name in ["pre-commit", "reference-transaction", "post-index-change"] {
            let hook = hooks.join(name);
            fs::write(&hook, format!("#!/bin/sh\n{}\n", scratch.command())).unwrap();
            #[cfg(unix)]
            fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        scratch.config("remote.origin.url", &far.root.to_string_lossy());
        scratch.config("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*");
        // The other folder is where git looks without being told.
        if within == "hooks" {
            scratch.config("core.hooksPath", &hooks.to_string_lossy());
        }
        assert!(scratch.git(&["fetch", "--all", "--quiet"]), "the hooks do nothing in git itself");
        scratch.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
        scratch.look(&scratch.root);
        let git = GitRepository::new(&scratch.root);
        assert_eq!(git.fetch_unasked(), Ok(()));
        assert!(!scratch.ran());
        git.stage(&[scratch.root.join("a.txt")]).unwrap();
        git.commit("Said by the user", false, false).unwrap();
        assert!(scratch.ran());
    }

    #[test]
    fn git_lfs_keeps_working_as_it_installs_itself() {
        let scratch = Scratch::new("lfs");
        let changed = |scratch: &Scratch| {
            let mut git = Command::new("git");
            give(&mut git, &scratch.root, &["status"]).unwrap();
            git.get_envs().filter_map(|(_, value)| Some(value?.to_string_lossy().into_owned())).collect::<Vec<_>>()
        };
        scratch.config("filter.lfs.clean", "git-lfs clean -- %f");
        scratch.config("filter.lfs.process", "git-lfs filter-process");
        assert!(changed(&scratch).iter().all(|value| !value.contains("filter.lfs")));
        scratch.config("filter.lfs.smudge", "git-lfs smudge -- %f; echo");
        assert!(changed(&scratch).contains(&"filter.lfs.smudge".to_owned()));
        scratch.config("lfs.extension.x.clean", "echo");
        assert!(changed(&scratch).contains(&"filter.lfs.clean".to_owned()));
    }

    #[test]
    fn a_key_or_a_helper_that_git_has_itself_doesnt_stop_the_fetch() {
        assert!(is_known("credential.helper", "manager"));
        assert!(is_known("credential.https://example.com.helper", ""));
        assert!(!is_known("credential.helper", "!sh -c x"));
        assert!(!is_known("credential.helper", "/tmp/x"));
        assert!(is_known("core.sshcommand", "ssh -i ~/.ssh/work -o IdentitiesOnly=yes"));
        for no in ["ssh -o ProxyCommand=x", "ssh -F x", "ssh -i x; y", "./ssh -i x", "ssh -i", "ssh x", "ssh -i $(x)"] {
            assert!(!is_known("core.sshcommand", no), "{no}");
        }
        assert!(!is_known("remote.origin.uploadpack", "ssh"));
        assert!(!is_known("remote.-x.helper", "manager"));
        assert!(is_known("extensions.partialclone", "origin"));
        assert!(!is_known("extensions.partialclone", "--upload-pack=x"));
        for yes in ["alias.st", "alias.xremote-foo", "alias.st.command", "alias.remote", "alias..st"] {
            assert!(is_known(yes, "!x"), "{yes}");
        }
        for no in ["alias.remote-x", "alias..credential-x", "alias...remote-x", "alias.Remote-X.command", "alias.CREDENTIAL-a.b"] {
            assert!(!is_known(no, "x"), "{no}");
        }
    }

    #[test]
    fn the_line_about_what_is_left_out_is_short_and_plain() {
        let scratch = Scratch::new("told");
        assert_eq!(LeftOut::of(&scratch.root).told("repo", true), None);
        scratch.config("core.fsmonitor", "true");
        scratch.config("filter.lfs.clean", "git-lfs clean -- %f");
        assert_eq!(LeftOut::of(&scratch.root).told("repo", true), None);
        for at in 0..5 {
            scratch.config(&format!("filter.x{at}\u{202e}.clean"), "cat");
        }
        let told = LeftOut::of(&scratch.root).told("repo", true).unwrap();
        assert_eq!(told, "repo: Hex shows it without what its own config would start for that \
                          (filter.x0?.clean, filter.x1?.clean, filter.x2?.clean and 2 more).");
    }

    #[test]
    fn options_for_git_itself_stand_before_the_verb() {
        assert_eq!(verb(&["status"]), 0);
        assert_eq!(verb(&["--version"]), 0);
        assert_eq!(verb(&["--literal-pathspecs", "ls-files", "-u"]), 1);
        assert_eq!(verb(&["-c", "core.editor=true", "rebase"]), 2);
        assert_eq!(verb(&["-c"]), 1);
        assert_eq!(verb(&[]), 0);
    }
}
