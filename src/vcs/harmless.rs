//! The settings of a repository that start no program, whatever comes with it.
//!
//! What isn't here counts as unknown, and Hex asks before it starts git. So a new setting of git is never let through
//! by mistake, and an entry only belongs here if its value can't become a command, an option of one or the way to
//! another computer that nobody has named.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf, Prefix};

/// One line of a config as git reads it.
#[derive(Clone, Debug)]
pub(super) struct Setting {
    /// The section and the name behind the last dot are in small letters, what stands between them is as it was written.
    pub key: String,
    /// `None` for a name without a `=`, which means yes.
    pub value: Option<String>,
    /// The file it is from.
    pub origin: String,
    /// Whether key and value are as they stand there. Git takes any bytes.
    pub is_text: bool,
}

/// What an entry is looked at together with.
pub(super) struct Around<'a> {
    pub folder: &'a Path,
    pub git: &'a Path,
    /// The remotes that have an address in this config.
    pub remotes: HashSet<&'a str>,
    /// Git LFS starts what its extensions name.
    pub has_lfs_extension: bool,
}

impl<'a> Around<'a> {
    pub fn of(folder: &'a Path, git: &'a Path, settings: &'a [Setting]) -> Self {
        let remotes = settings.iter().filter_map(|setting| setting.key.strip_prefix("remote.")?.strip_suffix(".url"));
        let has_lfs_extension = settings.iter().any(|setting| setting.key.starts_with("lfs.extension."));
        Self { folder, git, remotes: remotes.collect(), has_lfs_extension }
    }
}

enum Kind {
    YesNo,
    /// Yes, no or one of these.
    Or(&'static [&'static str]),
    One(&'static [&'static str]),
    Number,
    /// One word that can't be an option.
    Word,
    /// Only ever shown or written into a commit.
    Text,
    /// A file or folder that git only reads.
    Path,
    Address,
    /// The name of a remote that this config has.
    Remote,
    /// `+refs/heads/*:refs/remotes/origin/*`
    Refs,
}

use Kind::{Address, Number, One, Or, Path as File, Refs, Remote, Text, Word, YesNo};

const NO: &[&str] = &["false", "no", "off", "0"];
const YES: &[&str] = &["true", "yes", "on", "1"];

type List = &'static [(&'static str, &'static [(&'static str, Kind)])];

/// Entries without a name between section and key.
const PLAIN: List = &[
    ("core", &[
        ("repositoryformatversion", One(&["0", "1"])),
        ("filemode", YesNo),
        ("bare", YesNo),
        ("logallrefupdates", Or(&["always"])),
        ("symlinks", YesNo),
        ("ignorecase", YesNo),
        ("precomposeunicode", YesNo),
        ("autocrlf", Or(&["input"])),
        ("eol", One(&["lf", "crlf", "native"])),
        ("safecrlf", Or(&["warn"])),
        ("longpaths", YesNo),
        ("sparsecheckout", YesNo),
        ("sparsecheckoutcone", YesNo),
        ("untrackedcache", Or(&["keep"])),
        // Git's own monitor. Anything but yes and no is a command.
        ("fsmonitor", YesNo),
        ("preloadindex", YesNo),
        ("fscache", YesNo),
        ("splitindex", YesNo),
        ("commitgraph", YesNo),
        ("multipackindex", YesNo),
        ("trustctime", YesNo),
        ("checkstat", One(&["default", "minimal"])),
        ("quotepath", YesNo),
        ("hidedotfiles", Or(&["dotgitonly"])),
        ("sharedrepository", Word),
        ("abbrev", Word),
        ("compression", Number),
        ("loosecompression", Number),
        ("bigfilethreshold", Number),
        ("whitespace", Word),
        ("excludesfile", File),
        ("attributesfile", File),
        // Without these a checkout could write into the git folder.
        ("protectntfs", One(YES)),
        ("protecthfs", One(YES)),
    ]),
    ("extensions", &[
        ("objectformat", One(&["sha1", "sha256"])),
        ("compatobjectformat", One(&["sha1", "sha256"])),
        ("refstorage", One(&["files", "reftable"])),
        ("worktreeconfig", YesNo),
        ("relativeworktrees", YesNo),
        ("preciousobjects", YesNo),
        ("noop", Word),
        ("partialclone", Remote),
    ]),
    ("user", &[("name", Text), ("email", Text), ("signingkey", File), ("useconfigonly", YesNo)]),
    ("author", &[("name", Text), ("email", Text)]),
    ("committer", &[("name", Text), ("email", Text)]),
    ("commit", &[("gpgsign", YesNo), ("cleanup", Word), ("verbose", Or(&["2"]))]),
    ("tag", &[("gpgsign", YesNo), ("forcesignannotated", YesNo), ("sort", Word)]),
    ("gpg", &[("format", One(&["openpgp", "x509", "ssh"]))]),
    ("init", &[("defaultbranch", Word)]),
    ("pull", &[("rebase", Or(&["merges"])), ("ff", Or(&["only"]))]),
    ("push", &[
        ("default", One(&["nothing", "current", "upstream", "tracking", "simple", "matching"])),
        ("autosetupremote", YesNo),
        ("followtags", YesNo),
        ("recursesubmodules", One(&["no", "false", "check"])),
    ]),
    ("fetch", &[
        ("prune", YesNo),
        ("prunetags", YesNo),
        ("parallel", Number),
        ("writecommitgraph", YesNo),
        ("recursesubmodules", Or(&["on-demand"])),
    ]),
    ("merge", &[
        ("ff", Or(&["only"])),
        ("conflictstyle", One(&["merge", "diff3", "zdiff3"])),
        ("renames", YesNo),
        ("directoryrenames", Or(&["conflict"])),
        ("autostash", YesNo),
        ("log", Word),
        ("stat", YesNo),
    ]),
    ("rebase", &[("autostash", YesNo), ("autosquash", YesNo), ("updaterefs", YesNo), ("stat", YesNo)]),
    ("rerere", &[("enabled", YesNo), ("autoupdate", YesNo)]),
    ("checkout", &[("defaultremote", Remote), ("guess", YesNo), ("workers", Number)]),
    ("branch", &[
        ("autosetupmerge", Or(&["always", "inherit", "simple"])),
        ("autosetuprebase", One(&["never", "local", "remote", "always"])),
        ("sort", Word),
    ]),
    ("worktree", &[("guessremote", YesNo), ("userelativepaths", YesNo)]),
    ("status", &[
        ("showuntrackedfiles", Or(&["normal", "all"])),
        ("relativepaths", YesNo),
        ("short", YesNo),
        ("branch", YesNo),
        ("aheadbehind", YesNo),
        ("renames", Or(&["copies", "copy"])),
        ("showstash", YesNo),
    ]),
    ("log", &[("date", Word), ("decorate", Or(&["short", "full", "auto"])), ("follow", YesNo), ("showsignature", One(NO))]),
    ("diff", &[
        ("algorithm", One(&["default", "myers", "minimal", "patience", "histogram"])),
        ("renames", Or(&["copies", "copy"])),
        ("renamelimit", Number),
        ("context", Number),
        ("colormoved", Word),
        ("mnemonicprefix", YesNo),
        ("noprefix", YesNo),
        ("indentheuristic", YesNo),
        ("ignoresubmodules", One(&["none", "untracked", "dirty", "all"])),
    ]),
    ("color", &[("ui", Or(&["auto", "always", "never"]))]),
    ("blame", &[("ignorerevsfile", File), ("date", Word)]),
    ("i18n", &[("commitencoding", Word), ("logoutputencoding", Word)]),
    ("gc", &[
        ("auto", Number),
        ("autodetach", YesNo),
        ("autopacklimit", Number),
        ("writecommitgraph", YesNo),
        ("pruneexpire", Word),
        ("reflogexpire", Word),
        ("reflogexpireunreachable", Word),
    ]),
    ("maintenance", &[("auto", YesNo), ("strategy", One(&["none", "incremental", "geometric", "gc"]))]),
    ("index", &[("version", Number), ("threads", Word), ("sparse", YesNo), ("skiphash", YesNo)]),
    ("feature", &[("manyfiles", YesNo), ("experimental", YesNo)]),
    ("pack", &[("threads", Number), ("window", Number), ("depth", Number), ("usesparse", YesNo), ("writereverseindex", YesNo)]),
    ("receive", &[("denycurrentbranch", Or(&["refuse", "ignore", "warn", "updateinstead"])), ("denynonfastforwards", YesNo)]),
    ("uploadpack", &[("allowfilter", YesNo), ("allowanysha1inwant", YesNo), ("allowtipsha1inwant", YesNo)]),
    ("protocol", &[("version", One(&["0", "1", "2"]))]),
    ("http", &[("postbuffer", Number)]),
    ("submodule", &[("active", Text), ("recurse", YesNo), ("fetchjobs", Number)]),
    ("lfs", &[("repositoryformatversion", One(&["0"])), ("locksverify", YesNo)]),
    ("gui", &[("wmstate", Text), ("geometry", Text), ("encoding", Word)]),
];

/// Entries with a name in between, such as that of a branch.
const NAMED: List = &[
    ("remote", &[
        ("url", Address),
        ("pushurl", Address),
        ("fetch", Refs),
        ("push", Refs),
        ("tagopt", One(&["--tags", "--no-tags"])),
        ("prune", YesNo),
        ("prunetags", YesNo),
        ("mirror", YesNo),
        ("promisor", YesNo),
        ("partialclonefilter", Word),
        ("skipdefaultupdate", YesNo),
        ("skipfetchall", YesNo),
        ("followremotehead", Word),
        // What the program of GitHub writes for itself.
        ("gh-resolved", Word),
    ]),
    ("branch", &[
        ("remote", Remote),
        ("pushremote", Remote),
        ("merge", Word),
        ("rebase", Or(&["merges"])),
        ("description", Text),
        // Written by VS Code and its extension for GitHub.
        ("vscode-merge-base", Word),
        ("github-pr-owner-number", Word),
        ("github-pr-base-branch", Word),
    ]),
    ("submodule", &[
        ("url", Address),
        ("active", YesNo),
        ("branch", Word),
        ("update", One(&["checkout", "rebase", "merge", "none"])),
        ("ignore", One(&["none", "untracked", "dirty", "all"])),
        ("fetchrecursesubmodules", Or(&["on-demand"])),
    ]),
    ("lfs", &[("access", One(&["none", "basic", "negotiate", "private"])), ("locksverify", YesNo)]),
    ("maintenance", &[("enabled", YesNo), ("auto", Number), ("schedule", One(&["none", "hourly", "daily", "weekly"]))]),
];

/// How Git LFS writes itself into a config, which is the same everywhere.
const OF_LFS: &[(&str, &[&str])] = &[
    ("clean", &["git-lfs clean -- %f"]),
    ("smudge", &["git-lfs smudge -- %f", "git-lfs smudge --skip -- %f"]),
    ("process", &["git-lfs filter-process", "git-lfs filter-process --skip"]),
    ("required", YES),
];

/// What git ships itself or what the installer of Git for Windows brings. An alias would be an unknown entry.
const KEEPERS: &[&str] = &["", "manager", "manager-core", "store", "cache", "osxkeychain", "wincred", "libsecret"];

/// Beside one of these a new address could get a password or be a command itself.
const OF_THE_NETWORK: &[&str] = &["credential.", "http.", "url.", "protocol.", "core.sshcommand", "core.gitproxy", "core.askpass"];

pub(super) fn is_harmless(setting: &Setting, around: &Around) -> bool {
    let Setting { key, value, is_text, .. } = setting;
    let has_odd_letters = |text: &str| text.chars().any(char::is_control);
    if !is_text || has_odd_letters(key) || value.as_deref().is_some_and(has_odd_letters) {
        return false;
    }
    let Some((section, rest)) = key.split_once('.') else { return false };
    let known = |list: List, name: &str| {
        let entries = list.iter().find(|(known, _)| *known == section)?.1;
        entries.iter().find(|(known, _)| *known == name).map(|(_, kind)| kind)
    };
    let Some((name, last)) = rest.rsplit_once('.') else {
        return match (section, rest, value) {
            ("core", "worktree", Some(value)) => is_same_folder(&around.git.join(value), around.folder),
            ("credential", "helper", Some(value)) => KEEPERS.contains(&value.as_str()),
            _ => known(PLAIN, rest).is_some_and(|kind| fits(kind, value.as_deref(), around)),
        };
    };
    match (section, value) {
        ("filter", Some(value)) if name == "lfs" => {
            !around.has_lfs_extension && OF_LFS.iter().any(|(known, texts)| *known == last && texts.contains(&value.as_str()))
        }
        // The name is an address here.
        ("lfs", _) if !is_address(name) => false,
        _ => is_a_name(name) && known(NAMED, last).is_some_and(|kind| fits(kind, value.as_deref(), around)),
    }
}

/// Whether the entry decides what git does with an address.
pub(super) fn is_of_the_network(key: &str) -> bool {
    let of_a_remote = key.starts_with("remote.") && [".vcs", ".uploadpack", ".receivepack"].iter().any(|end| key.ends_with(end));
    of_a_remote || OF_THE_NETWORK.iter().any(|start| key.starts_with(start))
}

pub(super) fn has_an_address(key: &str) -> bool {
    (key.starts_with("remote.") || key.starts_with("submodule.")) && (key.ends_with(".url") || key.ends_with(".pushurl"))
}

fn fits(kind: &Kind, value: Option<&str>, around: &Around) -> bool {
    let is_one = |value: &str, words: &[&str]| words.iter().any(|word| word.eq_ignore_ascii_case(value));
    let is_yes_or_no = |value: &str| value.is_empty() || is_one(value, YES) || is_one(value, NO);
    let Some(value) = value else { return matches!(kind, YesNo | Or(_)) };
    let is_option = value.starts_with('-');
    match kind {
        YesNo => is_yes_or_no(value),
        Or(words) => is_yes_or_no(value) || is_one(value, words),
        One(words) => is_one(value, words),
        Number => {
            let digits = value.trim_start_matches('-').trim_end_matches(['k', 'm', 'g', 'K', 'M', 'G']);
            !digits.is_empty() && digits.len() < 20 && digits.bytes().all(|byte| byte.is_ascii_digit())
        }
        Word | Refs => !is_option && !value.contains(|c: char| c.is_whitespace() || "\"'`$;&|<>\\!".contains(c)),
        Text => !is_option,
        // Git gives a meaning of its own to `:(`.
        File => !is_option && !value.starts_with(":(") && !is_elsewhere(Path::new(value)),
        Address => value.is_empty() || is_address(value),
        Remote => value == "." || is_a_name(value) && around.remotes.contains(value),
    }
}

/// Git gives such names to commands of its own.
fn is_a_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && !name.contains("::")
}

/// An address that git goes to by itself. `foo::x` is one for a program called `git-remote-foo`.
fn is_address(address: &str) -> bool {
    if address.starts_with(['-', '~']) || address.contains("::") {
        return false;
    }
    if let Some((scheme, rest)) = address.split_once("://") {
        return match scheme.to_ascii_lowercase().as_str() {
            "https" | "http" | "ssh" | "git" | "git+ssh" | "ssh+git" => {
                // The name of the computer can be an option for `ssh`.
                let computer = rest.split('/').next().unwrap_or_default().rsplit('@').next().unwrap_or_default();
                !computer.is_empty() && !computer.starts_with('-') && !rest.starts_with('-')
            }
            // With a `%` it is another path for git than the one that stands there.
            "file" => rest.starts_with('/') && !rest.contains('%') && !is_elsewhere(Path::new(rest)),
            _ => false,
        };
    }
    let first = address.split(['/', '\\']).next().unwrap_or_default();
    match first.split_once(':') {
        // `C:/work/a`
        Some((drive, _)) if drive.len() == 1 && drive.starts_with(|c: char| c.is_ascii_alphabetic()) => true,
        // `git@github.com:a/b`
        Some((computer, path)) => {
            let is_plain = |c: char| c.is_ascii_alphanumeric() || "-._~@[]%".contains(c);
            let name = computer.rsplit('@').next().unwrap_or_default();
            computer.chars().all(is_plain) && !name.is_empty() && !name.starts_with('-') && !path.starts_with('-')
        }
        None => !is_elsewhere(Path::new(address)),
    }
}

/// The folder that an address stands for, if it is on this computer.
pub(super) fn local_path(address: &str) -> Option<PathBuf> {
    if address.is_empty() || address.contains("::") {
        return None;
    }
    if let Some((scheme, rest)) = address.split_once("://") {
        let path = decoded(rest);
        let has_drive = cfg!(windows) && path.starts_with('/') && path.as_bytes().get(2) == Some(&b':');
        return scheme.eq_ignore_ascii_case("file").then(|| PathBuf::from(if has_drive { &path[1..] } else { &path }));
    }
    let first = address.split(['/', '\\']).next().unwrap_or_default();
    let is_far = first.split_once(':').is_some_and(|(computer, _)| !cfg!(windows) || computer.len() != 1);
    (!is_far).then(|| PathBuf::from(address))
}

/// An address with what stands for `%2F` and the like.
fn decoded(address: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = address.as_bytes();
    while let [first, after @ ..] = rest {
        let digits = after.get(..2).and_then(|digits| std::str::from_utf8(digits).ok());
        let digits = digits.filter(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()));
        match digits.and_then(|digits| u8::from_str_radix(digits, 16).ok()) {
            Some(byte) if *first == b'%' => {
                bytes.push(byte);
                rest = &after[2..];
            }
            _ => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Whether a path in `from` leads to another computer. One that is on another computer itself may stay there.
pub(super) fn leads_elsewhere(from: &Path, to: &Path) -> bool {
    is_elsewhere(to) && share_of(to) != share_of(from)
}

/// The name of the computer and of what it shares.
fn share_of(path: &Path) -> Option<(String, String)> {
    if !is_elsewhere(path) {
        return None;
    }
    let text = path.to_string_lossy().to_lowercase();
    let mut parts = text.split(['/', '\\']).filter(|part| !part.is_empty()).peekable();
    if parts.next_if_eq(&"?").is_some() {
        parts.next_if_eq(&"unc");
    }
    Some((parts.next()?.to_owned(), parts.next()?.to_owned()))
}

/// Whether the text of a path already names another computer or a device. Asking Windows about such a path offers the
/// user's login there.
pub(super) fn is_elsewhere(path: &Path) -> bool {
    let text = path.to_string_lossy();
    // `\??\` is how Windows itself writes the beginning of `\\?\`.
    let is_double = cfg!(windows)
        && text.starts_with(['/', '\\'])
        && (text[1..].starts_with(['/', '\\']) || text[1..].starts_with("??"));
    let is_far = match path.components().next() {
        Some(Component::Prefix(prefix)) => !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => false,
    };
    is_far || is_double && !matches!(path.components().next(), Some(Component::Prefix(_)))
}

pub(super) fn is_same_folder(one: &Path, other: &Path) -> bool {
    let real = |path: &Path| -> Option<PathBuf> { dunce::canonicalize(path).ok() };
    !is_elsewhere(one) && real(one).is_some_and(|one| Some(one) == real(other))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(line: &str) -> Setting {
        let (key, value) = line.split_once('=').map_or((line, None), |(key, value)| (key, Some(value.to_owned())));
        Setting { key: key.to_owned(), value, origin: String::new(), is_text: true }
    }

    fn harmless(lines: &[&str], at: usize) -> bool {
        let settings: Vec<Setting> = lines.iter().map(|line| setting(line)).collect();
        let here = std::env::temp_dir();
        is_harmless(&settings[at], &Around::of(&here, &here, &settings))
    }

    #[test]
    fn what_git_and_its_helpers_write_by_themselves_is_harmless() {
        let lines = [
            "core.repositoryformatversion=1",
            "core.filemode=false",
            "core.bare",
            "core.autocrlf=input",
            "core.fsmonitor=true",
            "core.sharedrepository=0660",
            "core.bigfilethreshold=512m",
            "extensions.partialclone=origin",
            "extensions.objectformat=sha256",
            "extensions.refstorage=reftable",
            "user.name=Jürgen O'Neil",
            "user.email=j@example.com",
            "remote.origin.url=https://github.com/a/b.git",
            "remote.origin.fetch=+refs/heads/*:refs/remotes/origin/*",
            "remote.origin.promisor=true",
            "remote.origin.partialclonefilter=blob:none",
            "remote.origin.tagopt=--no-tags",
            "remote.origin.gh-resolved=base",
            "branch.main.remote=origin",
            "branch.a.b/c.merge=refs/heads/a.b/c",
            "branch.local.remote=.",
            "branch.main.vscode-merge-base=origin/main",
            "submodule.active=.",
            "submodule.libs/x.url=../x.git",
            "submodule.libs/x.update=rebase",
            "lfs.repositoryformatversion=0",
            "lfs.https://github.com/a/b.git/info/lfs.access=basic",
            "lfs.https://github.com/a/b.git/info/lfs.locksverify=true",
            "filter.lfs.clean=git-lfs clean -- %f",
            "filter.lfs.smudge=git-lfs smudge -- %f",
            "filter.lfs.process=git-lfs filter-process",
            "filter.lfs.required=true",
            "maintenance.auto=false",
            "maintenance.commit-graph.schedule=hourly",
            "credential.helper=manager",
            "pull.rebase=true",
        ];
        for at in 0..lines.len() {
            assert!(harmless(&lines, at), "{}", lines[at]);
        }
    }

    #[test]
    fn whatever_can_start_a_program_or_is_new_is_not() {
        let lines = [
            "core.fsmonitor=tool",
            "core.hookspath=.husky",
            "core.sshcommand=ssh",
            "core.gitproxy=x",
            "core.askpass=x",
            "core.pager=less",
            "core.editor=vi",
            "core.alternaterefscommand=x",
            "core.protectntfs=false",
            "core.protecthfs=0",
            "core.worktree=../elsewhere",
            "core.somethingnew=true",
            "something.new=true",
            "extensions.partialclone=--upload-pack=x",
            "extensions.partialclone=unknown",
            "extensions.refstorage=x://y",
            "filter.x.clean=cat",
            "filter.lfs.clean=git-lfs clean -- %f; x",
            "filter.lfs.required=false",
            "diff.external=x",
            "diff.x.textconv=x",
            "diff.x.command=x",
            "merge.x.driver=x",
            "merge.tool=x",
            "pull.twohead=x",
            "hook.x.command=x",
            "hook.x.event=post-commit",
            "alias.st=status",
            "alias..remote-x=!x",
            "include.path=more",
            "includeif.onbranch:main.path=more",
            "gc.recentobjectshook=x",
            "uploadpack.packobjectshook=x",
            "gpg.program=x",
            "gpg.ssh.program=x",
            "log.showsignature=true",
            "credential.helper=!x",
            "credential.helper=foo",
            "credential.https://example.com.helper=manager",
            "http.extraheader=x",
            "url.ext::x.insteadof=y",
            "protocol.ext.allow=always",
            "remote.-x.promisor=true",
            "remote.-x.url=https://example.com/a",
            "remote.x.uploadpack=x",
            "remote.x.receivepack=x",
            "remote.x.vcs=foo",
            "remotes.default=-x",
            "branch.main.remote=https://example.com/a",
            "branch.main.pushremote=-x",
            "branch.main.mergeoptions=--strategy=x",
            "submodule.x.update=!x",
            "submodule.-x.active=true",
            "lfs.extension.x.clean=x",
            "trailer.x.command=x",
            "user.name=-x",
            "core.eol",
            "core.excludesfile=:(optional)ignored",
            "core.attributesfile=:(optional)//host/share/x",
            "blame.ignorerevsfile=:(optional)x",
        ];
        for at in 0..lines.len() {
            assert!(!harmless(&lines, at), "{}", lines[at]);
        }
        let not_text = Setting { is_text: false, ..setting("user.name=x") };
        let here = std::env::temp_dir();
        assert!(!is_harmless(&not_text, &Around::of(&here, &here, &[])));
        assert!(!harmless(&["user.name=a\u{1b}[2J"], 0));
        // Git LFS starts what its extensions name, so its own lines aren't harmless beside one.
        assert!(!harmless(&["filter.lfs.clean=git-lfs clean -- %f", "lfs.extension.x.clean=x"], 0));
    }

    #[test]
    fn an_address_is_ordinary_or_it_isnt_one() {
        let fine = [
            "https://example.com/a",
            "HTTPS://user@example.com:8443/a",
            "ssh://git@example.com:22/a",
            "git@example.com:a/b.git",
            "example.com:a",
            "git://example.com/a",
            "file:///home/a",
            "/home/a",
            "../a",
            "C:/work/a",
            r"C:\work\a",
        ];
        for address in fine {
            assert!(is_address(address), "{address}");
        }
        let wrong = [
            "ext::sh -c x",
            "foo::https://example.com/a",
            "foo.bar::x",
            "-x",
            "--upload-pack=x",
            "ssh://-oProxyCommand=x/a",
            "ssh://user@-oProxyCommand=x/a",
            "-oProxyCommand=x:a",
            "user@-oProxyCommand=x:a",
            "example.com:-x",
            "foo://example.com/a",
            "file://example.com/a",
            "a b:c",
            "~/a",
            "file:///%2Fhost/share/a",
            "file:///%5C%5Chost/share",
            "file:///C%3A/a",
        ];
        for address in wrong {
            assert!(!is_address(address), "{address}");
        }
        for path in [r"\\host\share\a", "//host/share/a", r"\/host\share", r"\\?\UNC\host\share\a", r"\\.\pipe\x", r"\??\UNC\host\share\a"] {
            assert_eq!(is_elsewhere(Path::new(path)), cfg!(windows), "{path}");
            assert_eq!(is_address(path), !cfg!(windows), "{path}");
        }
        for path in ["/home/a", "a/b", "C:/a", r"\\?\C:\a", ""] {
            assert!(!is_elsewhere(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn a_project_on_another_computer_may_stay_there() {
        let from = Path::new(r"\\Host\Share\project");
        assert!(!leads_elsewhere(from, Path::new("//host/share/project/.git/worktrees/a")));
        assert!(!leads_elsewhere(from, Path::new(r"\\?\UNC\host\share\b")));
        assert!(!leads_elsewhere(from, Path::new("C:/a")));
        assert_eq!(leads_elsewhere(from, Path::new("//host/other/a")), cfg!(windows));
        assert_eq!(leads_elsewhere(Path::new("C:/a"), from), cfg!(windows));
    }

    #[test]
    fn a_folder_on_this_computer_is_known_by_its_address() {
        let of = |address| local_path(address).map(|path| path.to_string_lossy().into_owned());
        assert_eq!(of("../a").as_deref(), Some("../a"));
        assert_eq!(of("file:///home/a").as_deref(), Some("/home/a"));
        assert_eq!(of("file:///home/a%20b%2Fc%").as_deref(), Some("/home/a b/c%"));
        for far in ["https://example.com/a", "git@example.com:a", "example.com:a", "ext::x", ""] {
            assert_eq!(of(far), None, "{far}");
        }
        if cfg!(windows) {
            assert_eq!(of("C:/a").as_deref(), Some("C:/a"));
            assert_eq!(of("file:///C:/a").as_deref(), Some("C:/a"));
            assert_eq!(of("file:///C%3A/a").as_deref(), Some("C:/a"));
        }
    }

    #[test]
    fn an_address_counts_beside_what_has_to_do_with_the_network() {
        for key in ["credential.helper", "http.extraheader", "url.x.insteadof", "core.sshcommand", "remote.x.vcs", "remote.x.uploadpack"] {
            assert!(is_of_the_network(key), "{key}");
        }
        for key in ["core.hookspath", "filter.x.clean", "remote.x.fetch", "remote.x.url"] {
            assert!(!is_of_the_network(key), "{key}");
        }
        assert!(has_an_address("remote.a.b.pushurl") && has_an_address("submodule.x.url") && !has_an_address("remote.x.fetch"));
    }
}
