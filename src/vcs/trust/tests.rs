use super::*;
use crate::vcs::repository::GitRepository;
use crate::vcs::{Answer, RowKind, SourceControl, SourceControlAction, guard};
use std::time::{Duration, Instant};

/// A folder for repositories. A program that git would start only writes the file `marker`.
struct Scratch {
    folder: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-trust-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        Self { folder: real(&folder).unwrap() }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// A repository with two commits.
    fn repository(&self, name: &str) -> PathBuf {
        let root = self.at(name);
        fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        for text in ["one\n", "two\n"] {
            fs::write(root.join("a.txt"), text).unwrap();
            git(&root, &["add", "."]);
            git(&root, &["commit", "-qm", "A step"]);
        }
        root
    }

    /// A command for a setting. The shell that comes with git runs it.
    fn command(&self) -> String {
        format!("echo x > '{}'; cat", self.at("marker").display().to_string().replace('\\', "/"))
    }

    fn hook(&self, root: &Path, name: &str) -> PathBuf {
        let file = root.join(".git/hooks").join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, format!("#!/bin/sh\necho x > '{}'\n", self.at("marker").display().to_string().replace('\\', "/"))).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        file
    }

    /// Whether a program ran since this was asked the last time.
    fn has_run(&self) -> bool {
        fs::remove_file(self.at("marker")).is_ok()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Git as it is, without anything of Hex.
fn git(folder: &Path, arguments: &[&str]) -> String {
    let done = Command::new("git")
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
        .args(["-c", "protocol.file.allow=always"])
        .args(arguments)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(done.status.success(), "git {arguments:?}: {done:?}");
    String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

fn asked(root: &Path) -> Arc<Asked> {
    match look(root) {
        Verdict::Unknown(asked) => asked,
        verdict => panic!("{}: {verdict:?}", root.display()),
    }
}

fn change(root: &Path) {
    let now = fs::read_to_string(root.join("a.txt")).unwrap_or_default();
    fs::write(root.join("a.txt"), now + "more\n").unwrap();
}

fn commit(root: &Path) -> Result<(), String> {
    change(root);
    let name = ["-c", "user.name=T", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
    let said = crate::vcs::process::run(root, &[&name[..], &["commit", "-qam", "More"]].concat(), None, DEFAULT_TIMEOUT);
    if said.ok() { Ok(()) } else { Err(said.said()) }
}

#[test]
fn the_usual_kinds_of_repositories_never_ask() {
    let scratch = Scratch::new("kinds");
    let origin = scratch.repository("origin");
    let address = format!("file://{}{}", if cfg!(windows) { "/" } else { "" }, origin.display().to_string().replace('\\', "/"));
    let clone = |name: &str, options: &[&str]| {
        let to = scratch.at(name);
        git(&scratch.folder, &[&["clone", "-q"], options, &[address.as_str(), to.to_str().unwrap()]].concat());
        to
    };
    let mut kinds = vec![
        origin.clone(),
        clone("plain", &[]),
        clone("shallow", &["--depth=1"]),
        clone("partial", &["--filter=blob:none"]),
        clone("sparse", &["--sparse"]),
        clone("shared", &["--shared"]),
    ];

    let pushed = clone("pushed", &[]);
    git(&pushed, &["switch", "-qc", "work/a.b"]);
    git(&pushed, &["push", "-q", "-u", "origin", "work/a.b"]);
    git(&pushed, &["config", "branch.work/a.b.description", "What it is for"]);
    kinds.push(pushed);

    let outer = clone("outer", &[]);
    git(&outer, &["submodule", "--quiet", "add", &address, "libs/inner"]);
    git(&outer, &["commit", "-qm", "A submodule"]);
    kinds.extend([outer.join("libs/inner"), outer]);

    let tree = scratch.at("tree");
    git(&origin, &["worktree", "add", "-q", "-b", "other", tree.to_str().unwrap()]);
    kinds.push(tree);

    // What Git LFS writes with `git lfs install --local`, `git lfs track` and its first use.
    let large = clone("large", &[]);
    for (key, value) in [
        ("lfs.repositoryformatversion", "0"),
        ("filter.lfs.clean", "git-lfs clean -- %f"),
        ("filter.lfs.smudge", "git-lfs smudge -- %f"),
        ("filter.lfs.process", "git-lfs filter-process"),
        ("filter.lfs.required", "true"),
        ("lfs.https://example.com/a.git/info/lfs.access", "basic"),
    ] {
        git(&large, &["config", key, value]);
    }
    let lost = "This repository is configured for Git LFS but 'git-lfs' was not found on your path. If you no longer wish to \
                use Git LFS, remove this hook by deleting the";
    for name in ["pre-push", "post-checkout", "post-commit", "post-merge"] {
        let text = format!(
            "#!/bin/sh\ncommand -v git-lfs >/dev/null 2>&1 || {{ printf >&2 \"\\n%s\\n\\n\" \"{lost} '{name}' file in the \
             hooks directory (set by 'core.hookspath'; usually '.git/hooks').\"; exit 2; }}\ngit lfs {name} \"$@\"\n",
        );
        fs::write(scratch.hook(&large, name), text).unwrap();
    }
    kinds.push(large);

    let asks: Vec<String> = kinds
        .iter()
        .flat_map(|root| {
            let settings = if let Verdict::Unknown(asked) = look(root) { vec![asked] } else { Vec::new() };
            settings.into_iter().chain(before_writing(root, true, true))
        })
        .map(|asked| format!("{}: {:?} {:?}", asked.folder.display(), asked.shown, asked.why))
        .collect();
    assert!(asks.is_empty(), "{} of {} ask: {asks:#?}", asks.len(), kinds.len());
}

#[test]
fn nothing_starts_before_somebody_has_said_yes() {
    let scratch = Scratch::new("yes");
    let root = scratch.repository("a");
    let repository = GitRepository::new(&root);
    fs::write(root.join(".gitattributes"), "*.txt filter=x\n").unwrap();
    git(&root, &["config", "filter.x.clean", &scratch.command()]);
    change(&root);
    scratch.has_run();

    let first = asked(&root);
    assert!(first.shown[0].starts_with("filter.x.clean = echo x"), "{:?}", first.shown);
    assert!(repository.status().unwrap_err().contains("filter.x.clean"));
    assert!(commit(&root).is_err() && repository.fetch_unasked().is_err());
    assert!(!scratch.has_run());

    // After the yes git runs as in a terminal.
    give(&first).unwrap();
    assert_eq!(look(&root), Verdict::Trusted);
    commit(&root).unwrap();
    assert!(scratch.has_run());

    // What is harmless may change.
    git(&root, &["switch", "-qc", "other"]);
    git(&root, &["config", "branch.other.remote", "."]);
    git(&root, &["remote", "add", "origin", "https://example.com/a.git"]);
    git(&root, &["config", "user.name", "Somebody"]);
    assert_eq!(look(&root), Verdict::Trusted);

    // Anything else asks again, and what was shown before doesn't answer that.
    git(&root, &["config", "filter.x.smudge", "cat"]);
    assert_eq!(asked(&root).shown.len(), 2);
    give(&first).unwrap();
    asked(&root);
    git(&root, &["config", "--unset", "filter.x.smudge"]);
    assert_eq!(look(&root), Verdict::Trusted);

    let key = first.yes.as_ref().unwrap().0[0].clone();
    assert!(trusted().contains(&(About::Settings, key.clone())));
    take_back(About::Settings, &key).unwrap();
    asked(&root);
}

#[test]
fn every_setting_that_isnt_known_stops_git() {
    let scratch = Scratch::new("each");
    let root = scratch.repository("a");
    let command = scratch.command();
    let clean = fs::read(root.join(".git/config")).unwrap();
    let keys = [
        "core.fsmonitor",
        "core.sshCommand",
        "core.hooksPath",
        "core.askPass",
        "core.gitProxy",
        "core.alternateRefsCommand",
        "core.somethingNew",
        "credential.helper",
        "credential.https://example.com.helper",
        "diff.external",
        "diff.x.textconv",
        "diff.x.command",
        "filter.x.process",
        "filter..clean",
        "gc.recentObjectsHook",
        "gpg.program",
        "hook.x.command",
        "alias.remote-foo",
        "merge.x.driver",
        "remote.origin.uploadpack",
        "remote.origin.vcs",
        "remote.-x.promisor",
        "protocol.ext.allow",
        "submodule.x.update",
        "sequence.editor",
        "something.new",
    ];
    for key in keys {
        fs::write(root.join(".git/config"), &clean).unwrap();
        git(&root, &["config", key, &command]);
        scratch.has_run();
        assert!(asked(&root).can_be_trusted(), "{key}");
        assert!(GitRepository::new(&root).status().is_err(), "{key}");
        assert!(crate::vcs::create_checkpoint(&root, None).is_err(), "{key}");
        assert!(!scratch.has_run(), "{key}");
    }
    // Settings that git can't read either.
    fs::write(root.join(".git/config"), "[core\n").unwrap();
    assert!(!asked(&root).can_be_trusted());
    fs::write(root.join(".git/config"), clean).unwrap();
    assert_eq!(look(&root), Verdict::Harmless);
}

#[test]
fn what_the_settings_take_in_counts_with_them() {
    let scratch = Scratch::new("include");
    let root = scratch.repository("a");
    let more = scratch.at("more");
    fs::write(&more, "[user]\n\tname = T\n").unwrap();
    // It doesn't count on this branch, but on another one it would.
    let on_another = "includeIf.onbranch:other.path";
    git(&root, &["config", on_another, more.to_str().unwrap()]);
    let first = asked(&root);
    give(&first).unwrap();
    assert_eq!(look(&root), Verdict::Trusted);

    fs::write(&more, "[core]\n\tsshCommand = x\n").unwrap();
    let second = asked(&root);
    assert!(second.shown.contains(&"core.sshcommand = x".to_owned()), "{:?}", second.shown);
    fs::write(&more, "[user]\n\tname = T\n").unwrap();
    assert_eq!(look(&root), Verdict::Trusted);
}

#[test]
fn a_new_address_asks_where_something_is_set_for_the_network() {
    let scratch = Scratch::new("address");
    let root = scratch.repository("a");
    git(&root, &["remote", "add", "origin", "https://example.com/a.git"]);
    git(&root, &["config", "credential.helper", "foo"]);
    give(&asked(&root)).unwrap();
    git(&root, &["config", "branch.main.remote", "origin"]);
    assert_eq!(look(&root), Verdict::Trusted);
    git(&root, &["remote", "add", "other", "https://example.org/a.git"]);
    asked(&root);
}

#[test]
fn nobody_is_asked_to_trust_what_hex_cant_follow() {
    let scratch = Scratch::new("follow");
    let root = scratch.repository("a");
    let clean = fs::read(root.join(".git/config")).unwrap();
    for (key, value) in [("include.path", "~somebody/x"), ("include.path", "%(prefix)/x")] {
        git(&root, &["config", key, value]);
        assert!(!asked(&root).can_be_trusted(), "{key} = {value}");
        fs::write(root.join(".git/config"), &clean).unwrap();
    }
    if cfg!(windows) {
        for key in ["include.path", "core.worktree"] {
            git(&root, &["config", "-f", ".git/config", key, "//host.invalid/share/x"]);
            let asked = asked(&root);
            assert!(!asked.can_be_trusted() && asked.why.as_ref().unwrap().contains("another computer"), "{key}: {asked:?}");
            fs::write(root.join(".git/config"), &clean).unwrap();
        }
        // Objects from there are only shown, since they decide nothing about the settings.
        fs::write(root.join(".git/objects/info/alternates"), "//host.invalid/share/x\n").unwrap();
        assert!(asked(&root).shown[0].starts_with("objects/info/alternates"));
        fs::remove_file(root.join(".git/objects/info/alternates")).unwrap();
    }
    assert_eq!(look(&root), Verdict::Harmless);

    // Git would go on looking further up, so an inner one that isn't whole mustn't pass for the outer one.
    let inner = root.join("inner");
    fs::create_dir_all(inner.join(".git")).unwrap();
    assert!(!asked(&inner).can_be_trusted());
    fs::remove_dir(inner.join(".git")).unwrap();
    assert_eq!(look(&inner), Verdict::Harmless);
}

#[test]
fn the_git_folder_of_another_project_brings_no_trust_along() {
    let scratch = Scratch::new("another");
    let root = scratch.repository("a");
    git(&root, &["config", "filter.x.clean", "./clean.sh"]);
    give(&asked(&root)).unwrap();
    give(&before_hooks(&scratch, &root)).unwrap();
    // A work tree that git has made shares it.
    let tree = scratch.at("tree");
    git(&root, &["worktree", "add", "-q", "-b", "other", tree.to_str().unwrap()]);
    assert_eq!(look(&tree), Verdict::Trusted);
    assert!(before_writing(&tree, false, true).is_empty());

    let other = |name: &str, leads_to: PathBuf| {
        let other = scratch.at(name);
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join(".git"), format!("gitdir: {}\n", leads_to.display())).unwrap();
        other
    };
    // Git mustn't write the way back anew for whoever asks, however old it is.
    let way_back = root.join(".git/worktrees/tree/gitdir");
    let before = fs::read(&way_back).unwrap();
    let days_ago = SystemTime::now() - Duration::from_secs(3 * 24 * 3600);
    fs::File::options().write(true).open(&way_back).unwrap().set_modified(days_ago).unwrap();
    for other in [other("b", root.join(".git")), other("c", root.join(".git/worktrees/tree"))] {
        give(&asked(&other)).unwrap();
        assert!(GitRepository::new(&other).status().is_ok());
        assert_eq!(before_writing(&other, false, true).len(), 1, "{}", other.display());
        assert_eq!(look(&root), Verdict::Trusted);
        assert_eq!(look(&tree), Verdict::Trusted);
    }
    assert_eq!(fs::read(&way_back).unwrap(), before);

    // A git folder of its own that only says to go on in the trusted one.
    let other = scratch.at("d");
    leads_on(&other.join(".git"), &root.join(".git"));
    let first = asked(&other);
    assert!(first.shown.iter().any(|line| line.starts_with("commondir = ")), "{:?}", first.shown);
    assert!(GitRepository::new(&other).status().is_err());
    give(&first).unwrap();
    assert!(GitRepository::new(&other).status().is_ok());
    let hooks = before_writing(&other, false, true);
    assert!(hooks.len() == 1 && hooks[0].about == About::Hooks, "{hooks:?}");
    assert_eq!(look(&root), Verdict::Trusted);
}

/// Makes a git folder that has nothing but the way to another one.
fn leads_on(folder: &Path, to: &Path) {
    fs::create_dir_all(folder).unwrap();
    fs::copy(to.join("HEAD"), folder.join("HEAD")).unwrap();
    fs::write(folder.join("commondir"), format!("{}\n", to.display())).unwrap();
}

#[test]
fn a_git_folder_of_somebody_elses_with_harmless_settings_asks_too() {
    let scratch = Scratch::new("lent");
    let root = scratch.repository("a");
    let other = scratch.at("b");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join(".git"), format!("gitdir: {}\n", root.join(".git").display())).unwrap();
    let first = asked(&other);
    assert!(first.can_be_trusted() && first.shown[0].starts_with(".git leads to "), "{:?}", first.shown);
    give(&first).unwrap();
    assert_eq!(look(&other), Verdict::Trusted);
    assert_eq!(look(&root), Verdict::Harmless);
}

#[test]
fn a_remote_in_an_old_form_is_shown() {
    let scratch = Scratch::new("old");
    let root = scratch.repository("a");
    let target = scratch.at("target.git");
    git(&scratch.folder, &["init", "-q", "--bare", target.to_str().unwrap()]);
    fs::write(target.join("hooks/post-receive"), "#!/bin/sh\n").unwrap();
    // Older versions of git made this one for every repository.
    fs::create_dir_all(root.join(".git/branches")).unwrap();
    assert_eq!(look(&root), Verdict::Harmless);
    for (folder, text) in [("remotes", "URL: ../target.git\n"), ("remotes/more", "URL: ../target.git\n"), ("branches", "../target.git#main\n")] {
        let file = root.join(".git").join(folder).join("origin");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        let first = asked(&root);
        assert_eq!(first.shown, [format!("{folder}/origin = {}", text.trim_end())]);
        assert!(GitRepository::new(&root).fetch_unasked().is_err());
        give(&first).unwrap();
        // A push to there is asked about like one to an address in the config.
        assert!(before_writing(&root, false, true).is_empty());
        let asks = before_writing(&root, true, true);
        assert!(asks.len() == 1 && asks[0].is_of(&target), "{folder}: {asks:?}");
        fs::write(&file, "URL: ../other.git\n").unwrap();
        asked(&root);
        fs::remove_file(&file).unwrap();
        assert_eq!(look(&root), Verdict::Harmless);
    }
}

#[test]
fn a_name_that_git_folders_dont_have_asks_once() {
    let scratch = Scratch::new("names");
    let root = scratch.repository("a");
    fs::write(root.join(".git/index.lock.bak"), "").unwrap();
    fs::create_dir_all(root.join(".git/lfs/tmp")).unwrap();
    assert_eq!(look(&root), Verdict::Harmless);
    fs::write(root.join(".git/something-new"), "a").unwrap();
    let first = asked(&root);
    assert_eq!(first.shown, ["something-new"]);
    give(&first).unwrap();
    // Git doesn't read it, and the program that it belongs to may go on writing.
    fs::write(root.join(".git/something-new"), "b").unwrap();
    assert_eq!(look(&root), Verdict::Trusted);
}

#[test]
fn a_yes_holds_for_the_content_of_what_git_reads() {
    let scratch = Scratch::new("content");
    let root = scratch.repository("a");
    let write = |name: &str, text: &str| {
        let file = root.join(".git").join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    // By itself this one says nothing that starts a program.
    write("info/attributes", "*.a text\n");
    assert_eq!(look(&root), Verdict::Harmless);
    git(&root, &["config", "filter.x.clean", "cat"]);
    let first = asked(&root);
    assert_eq!(first.shown, ["filter.x.clean = cat", "info/attributes"]);
    give(&first).unwrap();
    assert_eq!(look(&root), Verdict::Trusted);
    write("info/attributes", "*.a filter=x\n");
    give(&asked(&root)).unwrap();
    assert_eq!(look(&root), Verdict::Trusted);

    // Windows opens each of them whatever the size of its letters.
    for (name, before, after) in [
        ("commondir", ".\n", "./\n"),
        ("CommonDir", ".\n", "./\n"),
        ("GitDir", "a\n", "b\n"),
        ("Remotes/origin", "URL: ../a\n", "URL: ../a\nPush: main\n"),
        ("BRANCHES/origin", "../a\n", "../a\n\n"),
    ] {
        write(name, before);
        let first = asked(&root);
        assert!(first.shown.iter().any(|line| line.starts_with(name)), "{name}: {:?}", first.shown);
        give(&first).unwrap();
        assert_eq!(look(&root), Verdict::Trusted, "{name}");
        write(name, after);
        asked(&root);
        fs::remove_file(root.join(".git").join(name)).unwrap();
        // Another size of the letters would only be another name for the same folder.
        if let Some((folder, _)) = name.split_once('/') {
            fs::remove_dir(root.join(".git").join(folder)).unwrap();
        }
    }
}

#[test]
fn a_submodule_that_isnt_checked_out_is_asked_about() {
    let scratch = Scratch::new("deinit");
    let root = scratch.repository("a");
    let from = scratch.repository("b");
    git(&root, &["submodule", "--quiet", "add", from.to_str().unwrap(), "libs/x"]);
    git(&root, &["commit", "-qm", "A submodule"]);
    git(&root, &["submodule", "--quiet", "deinit", "-f", "libs/x"]);
    let module = root.join(".git/modules/libs/x");
    assert!(module.join("HEAD").is_file() && !root.join("libs/x/.git").exists());
    git(&root, &["config", "submodule.recurse", "true"]);
    let asks = before_writing(&root, false, true);
    assert!(asks.is_empty(), "{asks:?}");

    git(&root, &["config", "-f", module.join("config").to_str().unwrap(), "core.sshCommand", "x"]);
    let asks = before_writing(&root, false, true);
    assert!(asks.len() == 1 && asks[0].is_of(&root.join("libs/x")), "{asks:?}");
    assert_eq!(asks[0].shown, ["core.sshcommand = x"]);
    assert!(commit(&root).is_err());
    // The outer one can still be looked at.
    assert!(GitRepository::new(&root).status().is_ok());
    give(&asks[0]).unwrap();
    assert!(before_writing(&root, false, true).is_empty());

    fs::create_dir_all(module.join("hooks")).unwrap();
    fs::write(module.join("hooks/post-checkout"), "#!/bin/sh\n").unwrap();
    let asks = before_writing(&root, false, true);
    assert!(asks.len() == 1 && asks[0].about == About::Hooks && asks[0].is_of(&root.join("libs/x")), "{asks:?}");
    // Without this setting nothing of Hex goes there.
    git(&root, &["config", "submodule.recurse", "false"]);
    assert!(before_writing(&root, false, true).is_empty());
    git(&root, &["config", "submodule.recurse", "true"]);
    give(&asks[0]).unwrap();
    assert!(before_writing(&root, false, true).is_empty());

    // What only says to go on elsewhere can't be trusted.
    fs::write(module.join("commondir"), ".\n").unwrap();
    let asks = before_writing(&root, false, true);
    assert!(asks.len() == 1 && !asks[0].can_be_trusted(), "{asks:?}");
    fs::remove_file(module.join("commondir")).unwrap();
    fs::write(root.join(".git/modules/y"), "gitdir: ../../elsewhere\n").unwrap();
    let asks = before_writing(&root, false, true);
    assert!(asks.len() == 1 && !asks[0].can_be_trusted(), "{asks:?}");
    fs::remove_file(root.join(".git/modules/y")).unwrap();

    // A linked work tree has its own.
    let tree = scratch.at("tree");
    git(&root, &["-c", "submodule.recurse=false", "worktree", "add", "-q", "-b", "other", tree.to_str().unwrap()]);
    assert!(before_writing(&tree, false, true).is_empty());
    let own = root.join(".git/worktrees/tree/modules/z");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    git(&scratch.folder, &["init", "-q", "--bare", own.to_str().unwrap()]);
    git(&root, &["config", "-f", own.join("config").to_str().unwrap(), "core.sshCommand", "x"]);
    let asks = before_writing(&tree, false, true);
    assert!(asks.len() == 1 && asks[0].shown == ["core.sshcommand = x"], "{asks:?}");
}

#[test]
fn what_goes_over_the_network_stays_out_of_the_submodules() {
    let scratch = Scratch::new("network");
    let root = scratch.repository("a");
    for verb in ["fetch", "pull", "push"] {
        let mut git = Command::new("git");
        guard::give(&mut git, &root, &[verb, "--quiet"]).unwrap();
        let given: Vec<&str> = git.get_args().filter_map(|argument| argument.to_str()).collect();
        assert!(given.windows(2).any(|pair| pair == ["-c", "submodule.recurse=false"]), "{given:?}");
        assert!(given.ends_with(&[verb, "--no-recurse-submodules", "--quiet"]), "{given:?}");
    }
}

#[test]
fn a_switch_doesnt_go_into_a_repository_that_nobody_was_asked_about() {
    let scratch = Scratch::new("switch");
    let root = scratch.repository("a");
    git(&root, &["config", "submodule.recurse", "true"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    git(&root, &["switch", "-qc", "other"]);
    git(&root, &["update-index", "--add", "--cacheinfo", &format!("160000,{head},p")]);
    git(&root, &["commit", "-qm", "A submodule"]);
    git(&root, &["-c", "submodule.recurse=false", "switch", "-q", "main"]);
    let switch = || crate::vcs::process::run(&root, &["switch", "--", "other"], None, DEFAULT_TIMEOUT);
    let _ = fs::remove_dir_all(root.join("p"));
    scratch.repository("a/p");
    let said = switch();
    assert!(!said.ok() && said.said().contains("Move that one away"), "{}", said.said());
    assert_eq!(git(&root, &["branch", "--show-current"]), "main");
    git(&root, &["config", "submodule.recurse", "false"]);
    let said = switch();
    assert!(!said.said().contains("Move that one away"), "{}", said.said());
}

#[test]
fn leaving_the_hooks_out_isnt_promised_for_a_push_into_the_project() {
    let scratch = Scratch::new("home");
    let root = scratch.repository("a");
    scratch.hook(&root, "post-receive");
    let push = || {
        guard::leave_hooks_out(true);
        let said = crate::vcs::process::run(&root, &["push", "--quiet"], None, DEFAULT_TIMEOUT);
        guard::leave_hooks_out(false);
        said
    };
    git(&root, &["config", "remote.origin.push", "main:refs/heads/copy"]);
    for address in [".", "./", ".git", "../a"] {
        git(&root, &["config", "remote.origin.url", address]);
        let said = push();
        assert!(said.said().contains("can't be left out"), "{address}: {}", said.said());
    }
    git(&root, &["config", "remote.origin.url", "https://example.invalid/a.git"]);
    assert!(!may_push_to_itself(&root));
    git(&root, &["config", "branch.main.remote", "."]);
    assert!(may_push_to_itself(&root));
    assert!(!scratch.has_run());
}

#[test]
fn a_link_to_another_computer_is_found_anywhere_in_the_refs() {
    let scratch = Scratch::new("links");
    let root = scratch.repository("a");
    let below = root.join(".git/refs/heads/x/y");
    fs::create_dir_all(&below).unwrap();
    assert_eq!(look(&root), Verdict::Harmless);
    #[cfg(windows)]
    let (near, far) = {
        use std::os::windows::fs::symlink_dir as link;
        (link(&scratch.folder, below.join("near")), link(r"\\host.invalid\share", below.join("far")))
    };
    #[cfg(unix)]
    let (near, far) = {
        use std::os::unix::fs::symlink as link;
        (link(&scratch.folder, below.join("near")), link("/nowhere", below.join("far")))
    };
    if near.is_err() || far.is_err() {
        // Windows only lets some users make links.
        return eprintln!("no links here, so this wasn't tested");
    }
    if cfg!(windows) {
        assert!(!asked(&root).can_be_trusted());
        fs::remove_dir(below.join("far")).unwrap();
    }
    let first = asked(&root);
    assert!(first.shown.iter().any(|line| line.starts_with("refs/heads/x/y/near leads to ")), "{:?}", first.shown);
}

#[test]
fn every_other_way_to_write_a_path_asks() {
    let scratch = Scratch::new("written");
    let root = scratch.repository("a");
    let clean = fs::read(root.join(".git/config")).unwrap();
    for (key, value) in [
        ("core.excludesFile", ":(optional)//host.invalid/share/x"),
        ("core.attributesFile", ":(optional)more"),
        ("blame.ignoreRevsFile", ":(optional)more"),
        ("remote.origin.url", "file:///%2Fhost.invalid/share/a"),
        ("remote.origin.url", "file:///%5C%5Chost.invalid/share"),
        ("remote.origin.url", "file:///C%3A/a"),
    ] {
        git(&root, &["config", "-f", ".git/config", key, value]);
        assert_eq!(asked(&root).shown, [format!("{} = {value}", key.to_lowercase())]);
        assert!(GitRepository::new(&root).status().is_err());
        fs::write(root.join(".git/config"), &clean).unwrap();
    }
    // The hooks are asked about where git finds them.
    fs::create_dir_all(root.join(".more")).unwrap();
    fs::write(root.join(".more/pre-commit"), "#!/bin/sh\n").unwrap();
    git(&root, &["config", "core.hooksPath", ":(optional).more"]);
    give(&asked(&root)).unwrap();
    let asks = before_writing(&root, false, true);
    assert!(asks.len() == 1 && asks[0].about == About::Hooks && asks[0].shown == ["pre-commit"], "{asks:?}");
}

#[test]
fn a_push_to_what_only_leads_on_asks() {
    let scratch = Scratch::new("target");
    let root = scratch.repository("a");
    let real_one = scratch.repository("b");
    scratch.hook(&real_one, "post-receive");
    leads_on(&scratch.at("x"), &real_one.join(".git"));
    leads_on(&scratch.at("y/.git"), &real_one.join(".git"));
    for name in ["x", "y"] {
        git(&root, &["config", "remote.origin.url", &format!("../{name}")]);
        assert_eq!(look(&root), Verdict::Harmless);
        assert!(before_writing(&root, false, true).is_empty());
        let asks = before_writing(&root, true, true);
        assert!(asks.len() == 1 && asks[0].is_of(&scratch.at(name)), "{name}: {asks:?}");
        assert!(crate::vcs::process::run(&root, &["push", "origin", "main"], None, DEFAULT_TIMEOUT).said().contains("Hex doesn't run git"));
    }
    assert!(!scratch.has_run());

    // A file that leads on, and the end that git adds behind a slash.
    fs::write(scratch.at("plain"), "gitdir: b/.git\n").unwrap();
    let bare = scratch.at("bare.git");
    git(&scratch.folder, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    fs::write(bare.join("hooks/post-receive"), "#!/bin/sh\n").unwrap();
    for (address, to) in [("../plain", scratch.at("plain")), ("../bare/", bare.clone()), ("../bare//", bare)] {
        git(&root, &["config", "remote.origin.url", address]);
        let asks = before_writing(&root, true, true);
        assert!(asks.len() == 1 && asks[0].is_of(&to), "{address}: {asks:?}");
    }
}

#[test]
fn a_rebase_with_commands_goes_on_in_the_terminal() {
    let scratch = Scratch::new("steps");
    let root = scratch.repository("a");
    let run = |arguments: &[&str]| crate::vcs::process::run(&root, arguments, None, DEFAULT_TIMEOUT);
    fs::create_dir_all(root.join(".git/rebase-merge")).unwrap();
    for step in ["exec x", " x x", "pick 1234567 A\nexec x"] {
        fs::write(root.join(".git/rebase-merge/git-rebase-todo"), step).unwrap();
        let said = run(&["-c", "core.editor=true", "rebase", "--continue"]);
        assert!(said.said().contains("in the terminal"), "{step}: {}", said.said());
    }
    assert!(run(&["status"]).ok());
}

fn before_hooks(scratch: &Scratch, root: &Path) -> Arc<Asked> {
    scratch.hook(root, "pre-commit");
    let mut asked = before_writing(root, false, true);
    assert_eq!(asked.len(), 1, "{asked:?}");
    asked.remove(0)
}

#[test]
fn a_hook_runs_only_as_it_was_shown() {
    let scratch = Scratch::new("hooks");
    let root = scratch.repository("a");
    scratch.hook(&root, "pre-commit.sample");
    assert!(before_writing(&root, false, true).is_empty());

    let asked = before_hooks(&scratch, &root);
    assert_eq!((asked.about, &asked.shown[..]), (About::Hooks, &["pre-commit".to_owned()][..]));
    // What only reads goes on without a question.
    assert!(GitRepository::new(&root).status().is_ok());
    assert!(commit(&root).unwrap_err().contains("pre-commit"));
    assert!(!scratch.has_run());

    guard::leave_hooks_out(true);
    let done = commit(&root);
    guard::leave_hooks_out(false);
    done.unwrap();
    assert!(!scratch.has_run());

    give(&asked).unwrap();
    commit(&root).unwrap();
    assert!(scratch.has_run());

    let file = scratch.hook(&root, "pre-commit");
    fs::write(&file, fs::read_to_string(&file).unwrap() + "echo more\n").unwrap();
    assert!(commit(&root).is_err());
    assert!(!scratch.has_run());

    // Only the exact text of Git LFS is known.
    fs::remove_file(&file).unwrap();
    let hook = scratch.hook(&root, "pre-push");
    fs::write(&hook, "#!/bin/sh\ngit lfs pre-push \"$@\"\n").unwrap();
    assert!(before_writing(&root, false, true).is_empty());
    fs::write(&hook, "#!/bin/sh\ngit lfs pre-push \"$@\"; x\n").unwrap();
    assert_eq!(before_writing(&root, false, true).len(), 1);
}

#[test]
fn a_submodule_and_a_remote_on_this_computer_are_asked_about_too() {
    let scratch = Scratch::new("inner");
    let root = scratch.repository("a");
    let inner = scratch.repository("a/inner");
    let head = git(&inner, &["rev-parse", "HEAD"]);
    git(&root, &["update-index", "--add", "--cacheinfo", &format!("160000,{head},inner")]);
    assert!(before_writing(&root, false, true).is_empty());
    git(&inner, &["config", "filter.x.clean", "x"]);
    let asked = before_writing(&root, false, true);
    assert_eq!(asked.len(), 1);
    assert!(asked[0].is_of(&inner) && !asked[0].is_of(&root));
    // The outer one can still be looked at.
    assert!(GitRepository::new(&root).status().is_ok());
    assert!(commit(&root).is_err());
    // Leaving out the hooks of the outer one doesn't answer it.
    guard::leave_hooks_out(true);
    let done = commit(&root);
    guard::leave_hooks_out(false);
    assert!(done.is_err());
    give(&asked[0]).unwrap();

    let remote = scratch.at("remote.git");
    git(&scratch.folder, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git(&root, &["remote", "add", "origin", "../remote"]);
    assert!(before_writing(&root, true, true).is_empty());
    fs::create_dir_all(remote.join("hooks")).unwrap();
    fs::write(remote.join("hooks/post-receive"), "#!/bin/sh\n").unwrap();
    assert!(before_writing(&root, false, true).is_empty());
    let asked = before_writing(&root, true, true);
    assert_eq!(asked.len(), 1);
    assert!(asked[0].is_of(&remote));
}

#[test]
fn what_is_shown_cant_play_tricks_with_letters() {
    let setting = Setting {
        key: "a.b".to_owned(),
        value: Some("x\u{202e}\n\u{1b}[2J\u{200b}y".to_owned()),
        origin: String::new(),
        is_text: true,
    };
    assert_eq!(told(&setting), "a.b = x\u{fffd}\u{fffd}\u{fffd}[2J\u{fffd}y");
    assert!(shortened(&"ä".repeat(500)).chars().count() <= LONGEST_SHOWN + 1);
}

/// Runs the frames of the panel until `done` says so.
fn wait(vcs: &mut SourceControl, what: &str, done: impl Fn(&SourceControl) -> bool) {
    let start = Instant::now();
    while !done(vcs) {
        assert!(start.elapsed() < Duration::from_secs(30), "no {what}: {:?}", vcs.last_notice());
        vcs.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_panel_asks_in_place_of_the_changes() {
    let scratch = Scratch::new("panel");
    let root = scratch.repository("a");
    for at in 0..7 {
        git(&root, &["config", &format!("filter.x{at}.clean"), "x"]);
    }
    let mut vcs = SourceControl::new();
    vcs.attach_workspace(vec![root.clone()]);
    wait(&mut vcs, "question", |vcs| vcs.repositories().first().is_some_and(|repo| repo.asks.is_some()));
    let rows = vcs.rows();
    let texts: Vec<&str> = rows.iter().map(|row| row.text.as_str()).collect();
    assert_eq!(texts.iter().filter(|text| text.starts_with("filter.x")).count(), 5, "{texts:?}");
    assert!(texts.contains(&"and 2 more"));
    let yes = rows.iter().find(|row| row.kind == RowKind::Button && row.text == "Trust This Repository").unwrap();
    assert!(matches!(yes.primary_action, Some(SourceControlAction::TrustRepository { .. })));
    vcs.dispatch(yes.primary_action.clone().unwrap());
    wait(&mut vcs, "status", |vcs| vcs.repositories()[0].status.is_some());
    assert!(vcs.repositories()[0].asks.is_none());

    // A program or a hand changes them while Hex is open.
    git(&root, &["config", "filter.y.clean", "x"]);
    vcs.request_refresh(root);
    wait(&mut vcs, "second question", |vcs| vcs.repositories()[0].asks.is_some());
    assert!(vcs.repositories()[0].status.is_none());
}

#[test]
fn a_commit_waits_for_the_answer_about_the_hooks() {
    let scratch = Scratch::new("waits");
    let root = scratch.repository("a");
    for (key, value) in [("user.name", "T"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
        git(&root, &["config", key, value]);
    }
    scratch.hook(&root, "post-commit");
    let mut vcs = SourceControl::new();
    vcs.attach_workspace(vec![root.clone()]);
    wait(&mut vcs, "status", |vcs| vcs.repositories().first().is_some_and(|repo| repo.status.is_some()));
    let commits = || git(&root, &["rev-list", "--count", "HEAD"]);
    let ask = |vcs: &mut SourceControl, answer: Answer| {
        change(&root);
        git(&root, &["add", "."]);
        scratch.has_run();
        vcs.commit(root.clone(), "More".to_owned(), false, false);
        wait(vcs, "question", |vcs| vcs.question().is_some());
        let question = vcs.question().unwrap();
        assert!(question.can_be_trusted() && question.can_go_without());
        assert_eq!(question.doing(), "Commit");
        vcs.answer(answer);
        assert!(vcs.question().is_none());
    };
    ask(&mut vcs, Answer::Cancel);
    assert_eq!(commits(), "2");
    let is_done = |vcs: &SourceControl| vcs.last_notice().is_some_and(|notice| notice.text.contains("ommitted"));
    ask(&mut vcs, Answer::WithoutHooks);
    wait(&mut vcs, "commit without the hook", is_done);
    assert_eq!(commits(), "3");
    assert!(!scratch.has_run());
    ask(&mut vcs, Answer::Trust);
    wait(&mut vcs, "commit with the hook", |_| commits() == "4" && scratch.at("marker").exists());
}
