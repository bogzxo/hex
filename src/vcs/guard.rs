//! Keeps a repository from starting programs in Hex by its own config.
//!
//! Hex asks git by itself about every folder that somebody opens, and `.git/config` came with the folder. Git runs what
//! that file names as `core.fsmonitor`, as a filter, a `textconv`, a hook or for the network, so opening a folder from
//! a stranger would be enough. What the user's own config names, and what git does when the user asks for a commit, a
//! pull or a fetch, stays as it is.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use super::refs::git_folders;

/// Commands that only tell something. Hex runs them without being asked.
const READS: &[&str] =
    &["--version", "blame", "diff", "for-each-ref", "log", "ls-files", "remote", "rev-parse", "show", "status"];
/// A hook is looked for in a folder that can't be there.
const NO_HOOKS: [&str; 2] = ["-c", "core.hooksPath=/dev/null"];
const PROGRAMS: &str = r"^(filter\..*|lfs\.extension\..*|hook\..*\.command)$";
/// What git may start for the network.
const NETWORK: &str = r"^(core\.(sshcommand|gitproxy|alternaterefscommand)|gc\.recentobjectshook|credential\.(.*\.)?helper|remote\..*\.(uploadpack|vcs)|protocol\..*|hook\..*\.command)$";
/// What Hex doesn't start and somebody could miss in what it shows.
const SEEN: &str = r"^(core\.fsmonitor|filter\..*\.(clean|process)|diff\.external|diff\..*\.(textconv|command))$";
/// How Git LFS writes itself into a config, which is the same everywhere.
const OF_LFS: &[&str] = &[
    "git-lfs clean -- %f",
    "git-lfs smudge -- %f",
    "git-lfs smudge --skip -- %f",
    "git-lfs filter-process",
    "git-lfs filter-process --skip",
];

/// Puts `arguments` on a `git` that will run in `folder`.
pub(super) fn give(git: &mut Command, folder: &Path, arguments: &[&str]) {
    // Git's own monitor only makes a status faster, so nobody misses anything.
    git.args(["-c", "core.fsmonitor=false"]);
    let at = verb(arguments);
    let (before, rest) = arguments.split_at(at);
    let is_stash = rest.first() == Some(&"stash");
    let reads = match rest {
        ["stash", what, ..] => ["list", "show"].contains(what),
        [verb, ..] => READS.contains(verb),
        [] => false,
    };
    if !reads {
        git.args(arguments);
        return;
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
    if matches!(verb, ["status" | "blame" | "diff" | "log" | "show"] | ["stash", "show"]) {
        without_programs(git, folder);
        // Git gets a file that a partial clone lacks over the network, in the middle of a `show`.
        if mentions(folder, &["promisor", "partialclone"]) && !network_programs(folder).is_empty() {
            git.env("GIT_NO_LAZY_FETCH", "1").env("GIT_ALLOW_PROTOCOL", "none");
        }
    }
}

/// The arguments for a fetch that nobody asked for, or why there is none.
pub(super) fn fetch_unasked(folder: &Path) -> Result<Vec<&'static str>, String> {
    let programs = network_programs(folder);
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
fn without_programs(git: &mut Command, folder: &Path) {
    // `core.hooksPath` is in many configs and already dealt with, a hook of the config itself starts with a bracket.
    if !mentions(folder, &["filter", "lfs", "[hook"]) {
        return;
    }
    let own = own_config(folder, PROGRAMS);
    // Git LFS starts what its extensions name.
    let has_lfs_extension = own.iter().any(|(key, _)| key.starts_with("lfs."));
    let mut off: Vec<String> = Vec::new();
    for (key, value) in &own {
        if let Some(hook) = key.strip_suffix(".command").filter(|key| key.starts_with("hook.")) {
            off.push(format!("{hook}.enabled"));
        } else if key.starts_with("filter.") && (has_lfs_extension || !OF_LFS.contains(&value.as_str())) {
            off.push(key.clone());
        }
    }
    if has_lfs_extension {
        off.extend(["clean", "smudge", "process", "required"].map(|what| format!("filter.lfs.{what}")));
    }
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
}

impl LeftOut {
    pub(super) fn of(folder: &Path) -> Self {
        let look = if mentions(folder, &["fsmonitor", "filter", "external", "textconv", "command"]) {
            let is_program = |key: &str, value: &str| match key {
                // Git's own monitor. It only saves time.
                "core.fsmonitor" => !["true", "false", "yes", "no", "on", "off", "1", "0", ""].contains(&value),
                _ => !value.is_empty() && !OF_LFS.contains(&value),
            };
            let own = own_config(folder, SEEN).into_iter();
            own.filter(|(key, value)| is_program(key, value)).map(|(key, _)| key).collect()
        } else {
            Vec::new()
        };
        Self { look, fetch: network_programs(folder), has_submodules: folder.join(".gitmodules").is_file() }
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
fn network_programs(folder: &Path) -> Vec<String> {
    let words = ["sshcommand", "gitproxy", "alternaterefs", "recentobjects", "helper", "uploadpack", "vcs", "protocol", "[hook"];
    if !mentions(folder, &words) {
        return Vec::new();
    }
    let own = own_config(folder, NETWORK).into_iter();
    own.filter(|(key, value)| !is_known(key, value)).map(|(key, _)| key).collect()
}

/// Two entries that many repositories have and that name no program of theirs.
fn is_known(key: &str, value: &str) -> bool {
    if key.ends_with(".helper") {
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

fn is_whole(own: &Path, common: &Path) -> bool {
    let head = fs::read_to_string(own.join("HEAD")).unwrap_or_default();
    let head = head.trim_end();
    let names_a_commit = head.len() >= 40 && head.bytes().all(|byte| byte.is_ascii_hexdigit());
    (names_a_commit || head.starts_with("ref: refs/")) && common.join("objects").is_dir() && common.join("refs").is_dir()
}

/// The entries whose names fit `wanted` and that the user's own config doesn't have. Git reads them, with every file
/// that the config takes in, and starts nothing for that.
fn own_config(folder: &Path, wanted: &str) -> Vec<(String, String)> {
    let ask = |scope: &[&str]| {
        let mut git = horizon_tooling::process::hidden("git");
        git.current_dir(folder).arg("config").args(scope).args(["-z", "--get-regexp", wanted]).stdin(Stdio::null());
        git.output().ok()
    };
    // It ends with 1 if there is none. One from before 2020 can't tell the scope, then all of them count as its own.
    match ask(&["--show-scope"]) {
        Some(said) if matches!(said.status.code(), Some(0 | 1)) => {
            let said = String::from_utf8_lossy(&said.stdout);
            let mut parts = said.split('\0');
            let mut own = Vec::new();
            while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
                if !["system", "global", "command"].contains(&scope) {
                    own.push(entry_of(entry));
                }
            }
            own
        }
        _ => ask(&[]).map_or_else(Vec::new, |said| {
            let said = String::from_utf8_lossy(&said.stdout);
            said.split('\0').filter(|entry| !entry.is_empty()).map(entry_of).collect()
        }),
    }
}

fn entry_of(entry: &str) -> (String, String) {
    let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
    (key.to_owned(), value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::repository::GitRepository;
    use std::path::PathBuf;

    /// A repository whose config will name a command that only writes a file.
    struct Scratch {
        folder: PathBuf,
        root: PathBuf,
        marker: PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("hex-guard-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            let root = folder.join("repo");
            fs::create_dir_all(&root).unwrap();
            let scratch = Self { marker: folder.join("marker"), root, folder };
            scratch.git(&["init", "-q", "-b", "main"]);
            for (key, value) in [("user.name", "T"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
                scratch.config(key, value);
            }
            scratch.config("core.autocrlf", "false");
            fs::write(scratch.root.join(".gitattributes"), "*.txt filter=x diff=x\n").unwrap();
            for text in ["one\n", "two\n"] {
                fs::write(scratch.root.join("a.txt"), text).unwrap();
                scratch.git(&["add", "."]);
                scratch.git(&["commit", "-qm", "A step"]);
            }
            fs::write(scratch.root.join("a.txt"), "put away\n").unwrap();
            scratch.git(&["stash", "push", "-q"]);
            // As long as before, so that git has to compare what is in it.
            fs::write(scratch.root.join("a.txt"), "six\n").unwrap();
            scratch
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

        fn config(&self, key: &str, value: &str) {
            self.git(&["config", key, value]);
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
            let _ = (git.status(), git.branches(), git.tags(), git.log("HEAD", 9), git.file_log(&file, 9));
            let _ = (git.has_commit(), git.conflict_count(), git.staged_content(&file), git.at_commit(&file, "HEAD"));
            let _ = (git.diff_file(&file, false), git.diff_file(&file, true), git.blame(&file, "six\n"));
            let _ = (git.show_commit("HEAD"), git.stash_list(), git.stash_show(0), git.last_message());
            let _ = (git.operation(), git.unmerged_files(), git.has_remote(), git.recent_messages(3));
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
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

    #[test]
    fn a_file_that_the_config_takes_in_counts_as_the_repositorys_own() {
        for (at, key) in ["include.path", "includeIf.onbranch:main.path"].into_iter().enumerate() {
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

    #[test]
    fn a_broken_git_folder_doesnt_hide_the_config_of_the_one_around_it() {
        let scratch = Scratch::new("broken");
        let inner = scratch.root.join("inner");
        fs::create_dir_all(inner.join(".git")).unwrap();
        fs::write(inner.join("a.txt"), "one\n").unwrap();
        scratch.git(&["add", "inner/a.txt"]);
        scratch.git(&["commit", "-qm", "Another"]);
        fs::write(inner.join("a.txt"), "two\n").unwrap();
        scratch.config("filter.x.clean", &format!("{}; cat", scratch.command()));
        for head in ["", "nothing", "ref: refs/heads/main"] {
            fs::write(inner.join(".git/HEAD"), head).unwrap();
            scratch.look(&inner);
            assert!(!scratch.ran(), "{head}");
        }
    }

    #[test]
    fn a_fetch_that_nobody_asked_for_starts_nothing_of_the_repository() {
        let far = Scratch::new("far");
        let near = far.root.to_string_lossy().into_owned();
        let asks_who = format!("http://{}/x", asks_for_a_password());
        let cases = [
            ("remote.origin.uploadpack", near.as_str(), ""),
            ("core.sshCommand", "ssh://localhost/x", ""),
            ("credential.helper", asks_who.as_str(), "!"),
            ("hook.x.command", near.as_str(), ""),
        ];
        for (key, url, before) in cases {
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
        // One that the user asks for is git's as always.
        let scratch = Scratch::new("asked");
        scratch.config("remote.origin.url", &far.root.to_string_lossy());
        scratch.config("remote.origin.uploadpack", &format!("{} #", scratch.command()));
        let _ = fs::remove_file(&scratch.marker);
        let _ = GitRepository::new(&scratch.root).fetch();
        assert!(scratch.ran());
    }

    #[test]
    fn hooks_run_for_what_the_user_does_and_not_for_the_fetch_in_the_background() {
        for within in ["hooks", "repo/.git/hooks"] {
            hooks_in(within);
        }
    }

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
            give(&mut git, &scratch.root, &["status"]);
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
