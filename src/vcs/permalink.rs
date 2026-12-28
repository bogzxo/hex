//! The address of a file on the web pages of its repository's remote, at the commit that is checked out, so that it
//! shows the same lines for good, and the address of a branch. For GitHub, GitLab, Bitbucket, SourceHut, and Gitea and
//! Forgejo as on Codeberg.

use std::path::Path;

use super::process::{self, DEFAULT_TIMEOUT};

/// What is done with an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkUse {
    Copy,
    Open,
}

/// The place in a file that is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedPlace {
    /// Its path in the repository, with `/`.
    pub file: String,
    /// The first and the last line, counted from 1.
    pub lines: (usize, usize),
    /// The text in the editor isn't that of the file.
    pub unsaved: bool,
}

/// The branch that is checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedBranch {
    pub name: String,
    /// The branch that it follows, such as `origin/main`.
    pub upstream: Option<String>,
    /// How many commits that one lacks.
    pub ahead: u32,
}

/// What there is to be a page of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkedPage {
    Lines(LinkedPlace),
    Branch(LinkedBranch),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permalink {
    pub address: String,
    /// What whoever opens it has to know.
    pub note: Option<&'static str>,
}

const NOT_PUSHED: &str = "The page is there once the commit is pushed.";
const CHANGED: &str = "The file has changes that aren't committed, so the lines can be others there.";
const NOT_ALL_PUSHED: &str = "It has your newest commits once they are pushed.";

/// The address of a page. It starts programs, so it isn't for the thread of the window.
pub fn page_of(root: &Path, page: &LinkedPage) -> Result<Permalink, String> {
    match page {
        LinkedPage::Lines(place) => permalink(root, place),
        LinkedPage::Branch(branch) => branch_page(root, branch),
    }
}

fn remotes_of(root: &Path) -> Result<String, String> {
    let said = process::run(root, &["remote", "-v"], None, DEFAULT_TIMEOUT);
    if said.ok() { Ok(said.output) } else { Err(said.said()) }
}

/// The remote of a branch and its pages, of what `git remote -v` says.
fn pages_of<'a>(remotes: &'a str, upstream: Option<&str>) -> Result<(&'a str, Site), String> {
    let Some((name, url)) = remote_of(remotes, upstream) else {
        return Err("This repository has no remote, so there is no page to link to.".to_owned());
    };
    let site = Site::of(url).ok_or_else(|| format!("Hex doesn't know what the web pages of the remote '{name}' are called."))?;
    Ok((name, site))
}

fn branch_page(root: &Path, branch: &LinkedBranch) -> Result<Permalink, String> {
    let remotes = remotes_of(root)?;
    let upstream = branch.upstream.as_deref();
    let (name, site) = pages_of(&remotes, upstream)?;
    // It can have another name there.
    let there = upstream.and_then(|upstream| upstream.strip_prefix(name)?.strip_prefix('/'));
    let there = there.ok_or_else(|| format!("The branch '{}' isn't on '{name}' yet. Publish Branch puts it there.", branch.name))?;
    Ok(Permalink { address: site.branch(there), note: (branch.ahead > 0).then_some(NOT_ALL_PUSHED) })
}

/// Asks git for the commit, the remote and whether the commit was pushed.
fn permalink(root: &Path, place: &LinkedPlace) -> Result<Permalink, String> {
    let ask = |arguments: &[&str]| {
        let said = process::run(root, arguments, None, DEFAULT_TIMEOUT);
        if said.ok() { Ok(said.output) } else { Err(said.said()) }
    };
    // Letters such as [ in the name of the file are no pattern.
    let only = format!(":(literal){}", place.file);
    let status = ask(&["status", "--porcelain=v2", "-z", "--branch", "--ignored", "--", &only])?;
    let status = read_status(&status)?;
    let remotes = remotes_of(root)?;
    let (name, site) = pages_of(&remotes, status.upstream)?;
    let pushed = match status.ahead {
        Some(commits) => commits == 0,
        None => {
            let theirs = format!("refs/remotes/{name}/");
            !ask(&["for-each-ref", "--contains", status.commit, "--count=1", "--format=%(refname)", &theirs])?.trim().is_empty()
        }
    };
    let note = if !pushed {
        Some(NOT_PUSHED)
    } else if status.changed || place.unsaved {
        Some(CHANGED)
    } else {
        None
    };
    Ok(Permalink { address: site.address(status.commit, &place.file, place.lines), note })
}

/// What `git status` says of the branch and of one file.
#[derive(Debug, PartialEq, Eq)]
struct Status<'a> {
    commit: &'a str,
    upstream: Option<&'a str>,
    /// How many commits the remote branch lacks. `None` without one.
    ahead: Option<usize>,
    changed: bool,
}

fn read_status(said: &str) -> Result<Status<'_>, String> {
    const NOT_COMMITTED: &str = "This file isn't committed yet, so there is no page to link to.";
    let mut status = Status { commit: "", upstream: None, ahead: None, changed: false };
    for line in said.split('\0') {
        if let Some(commit) = line.strip_prefix("# branch.oid ") {
            status.commit = commit;
        } else if let Some(upstream) = line.strip_prefix("# branch.upstream ") {
            status.upstream = Some(upstream);
        } else if let Some(counts) = line.strip_prefix("# branch.ab +") {
            status.ahead = counts.split(' ').next().and_then(|count| count.parse().ok());
        } else if line.starts_with(['?', '!']) || line.starts_with("1 A") {
            return Err(NOT_COMMITTED.to_owned());
        } else if line.starts_with(['1', '2', 'u']) {
            status.changed = true;
        }
    }
    if status.commit.len() < 7 || !status.commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(NOT_COMMITTED.to_owned());
    }
    Ok(status)
}

/// The name and the address of the remote that a branch belongs to, of what `git remote -v` says. Else it's `origin`,
/// or the first one there is.
fn remote_of<'a>(remotes: &'a str, upstream: Option<&str>) -> Option<(&'a str, &'a str)> {
    let fetched = remotes.lines().filter_map(|line| line.split_once(" (fetch)")?.0.split_once('\t'));
    let fetched: Vec<(&str, &str)> = fetched.collect();
    let of_the_branch = |name: &str| upstream.is_some_and(|up| up.strip_prefix(name).is_some_and(|rest| rest.starts_with('/')));
    let found = fetched.iter().find(|(name, _)| of_the_branch(name));
    found.or_else(|| fetched.iter().find(|(name, _)| *name == "origin")).or(fetched.first()).copied()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Host {
    GitHub,
    GitLab,
    Bitbucket,
    /// Gitea and Forgejo.
    Gitea,
    SourceHut,
}

/// The web pages of one repository.
#[derive(Debug, PartialEq, Eq)]
struct Site {
    host: Host,
    /// Such as `https://github.com/a/b`.
    front: String,
}

impl Site {
    /// Reads the address of a remote, in one of the forms that git takes. What stands before an `@`, a name or a
    /// password, is left out.
    fn of(remote: &str) -> Option<Self> {
        let (scheme, server, path) = match remote.split_once("://") {
            Some((scheme, rest)) => {
                let (server, path) = rest.split_once('/')?;
                (scheme, server, path)
            }
            // `git@github.com:a/b.git`
            None => {
                let (server, path) = remote.split_once(':')?;
                ("ssh", server, path)
            }
        };
        let server = server.rsplit('@').next()?.to_ascii_lowercase();
        let (name, port) = server.split_once(':').map_or((server.as_str(), None), |(name, port)| (name, Some(port)));
        let web = matches!(scheme, "http" | "https");
        if !web && !matches!(scheme, "ssh" | "git" | "git+ssh" | "ssh+git") {
            return None;
        }
        let name = known_name(name);
        let part = |wanted: &str| name.split('.').any(|part| part == wanted);
        let host = if name == "bitbucket.org" {
            Host::Bitbucket
        } else if name == "git.sr.ht" {
            Host::SourceHut
        } else if part("github") {
            Host::GitHub
        } else if part("gitlab") {
            Host::GitLab
        } else if part("codeberg") || part("gitea") || part("forgejo") {
            Host::Gitea
        } else {
            return None;
        };
        let path = path.trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        if !path.contains('/') {
            return None;
        }
        let scheme = if scheme == "http" { "http" } else { "https" };
        // The port of ssh isn't the one of the pages.
        let port = port.filter(|port| web && port.bytes().all(|byte| byte.is_ascii_digit()));
        let port = port.map_or(String::new(), |port| format!(":{port}"));
        Some(Self { host, front: format!("{scheme}://{name}{port}/{}", escaped(path)) })
    }

    /// The page of a branch by its name there.
    fn branch(&self, name: &str) -> String {
        let between = match self.host {
            Host::GitHub | Host::SourceHut => "tree",
            Host::GitLab => "-/tree",
            Host::Bitbucket => "branch",
            Host::Gitea => "src/branch",
        };
        format!("{}/{between}/{}", self.front, escaped(name))
    }

    fn address(&self, commit: &str, file: &str, (first, last): (usize, usize)) -> String {
        let front = &self.front;
        let shown = escaped(file);
        // A readme is shown as a page there, which has no lines, unless its text is asked for.
        let is_page = Path::new(file).extension().is_some_and(|kind| kind.eq_ignore_ascii_case("md"));
        let one = first == last;
        match self.host {
            Host::GitHub => {
                let text = if is_page { "?plain=1" } else { "" };
                let lines = if one { format!("L{first}") } else { format!("L{first}-L{last}") };
                format!("{front}/blob/{commit}/{shown}{text}#{lines}")
            }
            Host::GitLab => {
                let text = if is_page { "?plain=1" } else { "" };
                let lines = if one { format!("L{first}") } else { format!("L{first}-{last}") };
                format!("{front}/-/blob/{commit}/{shown}{text}#{lines}")
            }
            Host::Bitbucket => {
                let lines = if one { format!("lines-{first}") } else { format!("lines-{first}:{last}") };
                format!("{front}/src/{commit}/{shown}#{lines}")
            }
            Host::Gitea => {
                let text = if is_page { "?display=source" } else { "" };
                let lines = if one { format!("L{first}") } else { format!("L{first}-L{last}") };
                format!("{front}/src/commit/{commit}/{shown}{text}#{lines}")
            }
            Host::SourceHut => {
                let lines = if one { format!("L{first}") } else { format!("L{first}-{last}") };
                format!("{front}/tree/{commit}/item/{shown}#{lines}")
            }
        }
    }
}

/// The name of the pages for a server that only takes ssh, and for one with an ending that somebody with two accounts
/// gave it in the settings of ssh, such as `github.com-work`.
fn known_name(name: &str) -> &str {
    match name {
        "ssh.github.com" => return "github.com",
        "altssh.gitlab.com" => return "gitlab.com",
        "altssh.bitbucket.org" => return "bitbucket.org",
        _ => {}
    }
    let known = ["github.com", "gitlab.com", "bitbucket.org", "codeberg.org"];
    let ours = known.into_iter().find(|known| name.strip_prefix(known).is_some_and(|rest| rest.starts_with('-')));
    ours.unwrap_or(name)
}

/// A path as it stands in an address.
fn escaped(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::test_repository::make;
    use super::*;

    #[test]
    fn a_remote_has_its_pages_whatever_form_its_address_has() {
        let same = [
            "https://github.com/a/b.git",
            "https://github.com/a/b/",
            "https://somebody:token@github.com/a/b",
            "git@github.com:a/b.git",
            "git@github.com-work:a/b.git",
            "ssh://git@ssh.github.com:443/a/b.git",
            "git://GitHub.com/a/b",
        ];
        for remote in same {
            let site = Site::of(remote).unwrap_or_else(|| panic!("{remote}"));
            assert_eq!((site.host, site.front.as_str()), (Host::GitHub, "https://github.com/a/b"), "{remote}");
        }
        let own = Site::of("http://gitlab.mine.org:8080/group/sub/b.git").expect("a server of their own");
        assert_eq!((own.host, own.front.as_str()), (Host::GitLab, "http://gitlab.mine.org:8080/group/sub/b"));
        for other in ["C:/github/a", "../github", "/srv/github.com/a", "file:///github.com/a/b", "https://example.org/a/b", "https://github.com/a", ""] {
            assert_eq!(Site::of(other), None, "{other}");
        }
    }

    #[test]
    fn each_host_has_its_own_way_to_say_lines() {
        let cases = [
            ("https://github.com/a/b", "https://github.com/a/b/blob/c0/src/a%20b.rs#L3-L7"),
            ("https://gitlab.com/a/b", "https://gitlab.com/a/b/-/blob/c0/src/a%20b.rs#L3-7"),
            ("https://bitbucket.org/a/b", "https://bitbucket.org/a/b/src/c0/src/a%20b.rs#lines-3:7"),
            ("https://codeberg.org/a/b", "https://codeberg.org/a/b/src/commit/c0/src/a%20b.rs#L3-L7"),
            ("https://git.sr.ht/~a/b", "https://git.sr.ht/~a/b/tree/c0/item/src/a%20b.rs#L3-7"),
        ];
        for (remote, wanted) in cases {
            assert_eq!(Site::of(remote).expect("a known one").address("c0", "src/a b.rs", (3, 7)), wanted);
        }
        let github = Site::of("https://github.com/a/b").expect("a known one");
        assert_eq!(github.address("c0", "README.md", (3, 3)), "https://github.com/a/b/blob/c0/README.md?plain=1#L3");
    }

    #[test]
    fn a_branch_has_its_page_where_it_was_pushed_to() {
        let cases = [
            ("https://github.com/a/b", "https://github.com/a/b/tree/feat/%23one"),
            ("https://gitlab.com/a/b", "https://gitlab.com/a/b/-/tree/feat/%23one"),
            ("https://bitbucket.org/a/b", "https://bitbucket.org/a/b/branch/feat/%23one"),
            ("https://codeberg.org/a/b", "https://codeberg.org/a/b/src/branch/feat/%23one"),
            ("https://git.sr.ht/~a/b", "https://git.sr.ht/~a/b/tree/feat/%23one"),
        ];
        for (remote, wanted) in cases {
            assert_eq!(Site::of(remote).expect("a known one").branch("feat/#one"), wanted);
        }

        let root = std::env::temp_dir().join(format!("hex-branch-page-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a folder");
        make(&root, &[("main", "first", &[("a.rs", "one\n")])]);
        let branch = |upstream: Option<&str>, ahead| LinkedBranch { name: "mine".to_owned(), upstream: upstream.map(str::to_owned), ahead };
        let without = branch_page(&root, &branch(None, 0)).expect_err("no remote");
        assert!(without.contains("no remote"), "{without}");
        let config = root.join(".git/config");
        let known = fs::read_to_string(&config).expect("the settings");
        let remote = "[remote \"origin\"]\n\turl = git@github.com:a/b.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n";
        fs::write(&config, known + remote).expect("the settings");
        let not_there = branch_page(&root, &branch(None, 0)).expect_err("nobody pushed it");
        assert!(not_there.contains("'mine' isn't on 'origin' yet"), "{not_there}");
        let page = |ahead| branch_page(&root, &branch(Some("origin/theirs"), ahead)).expect("a page");
        assert_eq!(page(0), Permalink { address: "https://github.com/a/b/tree/theirs".to_owned(), note: None });
        assert_eq!(page(2).note, Some(NOT_ALL_PUSHED));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_remote_of_the_branch_is_taken() {
        let said = "fork\thttps://github.com/me/b (fetch)\nfork\thttps://github.com/me/b (push)\n\
                    origin\thttps://github.com/a/b (fetch)\norigin\thttps://github.com/a/b (push)\n";
        assert_eq!(remote_of(said, Some("fork/main")), Some(("fork", "https://github.com/me/b")));
        assert_eq!(remote_of(said, Some("forked/main")), Some(("origin", "https://github.com/a/b")));
        assert_eq!(remote_of(said, None), Some(("origin", "https://github.com/a/b")));
        assert_eq!(remote_of("", None), None);
    }

    #[test]
    fn a_link_says_when_the_page_is_not_there_or_has_other_lines() {
        let root = std::env::temp_dir().join(format!("hex-permalink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a folder");
        make(&root, &[("main", "first", &[("a[1].rs", "one\ntwo\n")])]);
        let place = |file: &str| LinkedPlace { file: file.to_owned(), lines: (2, 2), unsaved: false };
        let without = permalink(&root, &place("a[1].rs")).expect_err("no remote");
        assert!(without.contains("no remote"), "{without}");

        // The remote is only written down, nobody is asked.
        let config = root.join(".git/config");
        let known = fs::read_to_string(&config).expect("the settings");
        fs::write(&config, known + "[remote \"origin\"]\n\turl = git@github.com:a/b.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n").expect("the settings");
        let link = permalink(&root, &place("a[1].rs")).expect("a link");
        let commit = fs::read_to_string(root.join(".git/refs/heads/main")).expect("the commit").trim().to_owned();
        assert_eq!(link.address, format!("https://github.com/a/b/blob/{commit}/a%5B1%5D.rs#L2"));
        assert_eq!(link.note, Some(NOT_PUSHED));

        fs::create_dir_all(root.join(".git/refs/remotes/origin")).expect("a folder");
        fs::write(root.join(".git/refs/remotes/origin/main"), format!("{commit}\n")).expect("what was pushed");
        assert_eq!(permalink(&root, &place("a[1].rs")).expect("a link").note, None);
        let unsaved = LinkedPlace { unsaved: true, ..place("a[1].rs") };
        assert_eq!(permalink(&root, &unsaved).expect("a link").note, Some(CHANGED));
        fs::write(root.join("a[1].rs"), "zero\none\ntwo\n").expect("a change");
        assert_eq!(permalink(&root, &place("a[1].rs")).expect("a link").note, Some(CHANGED));

        fs::write(root.join("new.rs"), "").expect("a new file");
        let new = permalink(&root, &place("new.rs")).expect_err("not committed");
        assert!(new.contains("isn't committed"), "{new}");
        let _ = fs::remove_dir_all(&root);
    }
}
