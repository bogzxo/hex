//! Repositories for tests, made with two programs. With `git init`, `config`, `add` and `commit` for each step it took a
//! dozen, and on Windows that was a third of the time of the tests about branches.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

use horizon_tooling::process::hidden;

/// What a new repository has, with a name for the commits that a test makes later.
const CONFIG: &str = "[core]\n\trepositoryformatversion = 0\n\tfilemode = false\n\tbare = false\n\tlogallrefupdates = true\n\
                      \tautocrlf = false\n[user]\n\tname = Test\n\temail = test@example.com\n[commit]\n\tgpgsign = false\n";

/// A commit. The branch it is on, what it says, and the files that it changes with what is in them.
pub(crate) type Step<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

/// Makes `folder` a repository with these commits, on `main`. What lies in it already belongs to the first one, and
/// another branch begins where `main` is by then. A `.git` that is there stays as it is.
pub(crate) fn make(folder: &Path, steps: &[Step]) {
    let git = folder.join(".git");
    if !git.exists() {
        for inner in ["objects/info", "objects/pack", "refs/heads", "refs/tags", "info"] {
            fs::create_dir_all(git.join(inner)).unwrap();
        }
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(git.join("config"), CONFIG).unwrap();
    }
    let mut there = Vec::new();
    files_in(folder, "", &mut there);

    let mut told: Vec<u8> = Vec::new();
    let mut begun = vec!["main"];
    // Each is a second younger than the one before, so that the order of a list doesn't depend on the clock.
    let first = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() - steps.len() as u64;
    for (at, (branch, message, files)) in steps.iter().enumerate() {
        let date = first + at as u64;
        write!(told, "commit refs/heads/{branch}\ncommitter Test <test@example.com> {date} +0000\n").unwrap();
        data(&mut told, format!("{message}\n").as_bytes());
        if !begun.contains(branch) {
            begun.push(branch);
            told.extend(b"from refs/heads/main\n");
        }
        for (name, content) in std::mem::take(&mut there) {
            file(&mut told, &name, &content);
        }
        for (name, content) in *files {
            file(&mut told, name, content.as_bytes());
        }
    }
    run(folder, &["fast-import", "--quiet"], &told);
    run(folder, &["reset", "-q", "--hard"], b"");
}

/// What the index has of these files, with one program for all of them.
pub(crate) fn staged(folder: &Path, names: &[String]) -> Vec<Vec<u8>> {
    let asked: String = names.iter().map(|name| format!(":{name}\n")).collect();
    let said = run(folder, &["cat-file", "--batch"], asked.as_bytes());
    let mut left = said.as_slice();
    let next = |name: &String| {
        // The hash, the kind and the size in a line, the bytes, and the end of a line.
        let end = left.iter().position(|byte| *byte == b'\n').unwrap();
        let size = String::from_utf8_lossy(&left[..end]).rsplit(' ').next().and_then(|size| size.parse::<usize>().ok());
        let size = size.unwrap_or_else(|| panic!("{name} isn't staged"));
        let bytes = left[end + 1..][..size].to_vec();
        left = &left[end + 1 + size + 1..];
        bytes
    };
    names.iter().map(next).collect()
}

fn data(told: &mut Vec<u8>, bytes: &[u8]) {
    writeln!(told, "data {}", bytes.len()).unwrap();
    told.extend(bytes);
    told.push(b'\n');
}

fn file(told: &mut Vec<u8>, name: &str, content: &[u8]) {
    writeln!(told, "M 100644 inline {name}").unwrap();
    data(told, content);
}

fn files_in(folder: &Path, before: &str, found: &mut Vec<(String, Vec<u8>)>) {
    for entry in fs::read_dir(folder).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        if name == ".git" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            files_in(&path, &format!("{before}{name}/"), found);
        } else {
            found.push((format!("{before}{name}"), fs::read(path).unwrap()));
        }
    }
}

/// Runs git in `folder` and gives what it says.
pub(crate) fn run(folder: &Path, arguments: &[&str], input: &[u8]) -> Vec<u8> {
    let mut git = hidden("git");
    // The settings of whoever runs the tests don't count here.
    git.env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", folder.join("no-such-config"));
    git.arg("-C").arg(folder).args(arguments).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = git.spawn().expect("git runs");
    child.stdin.take().unwrap().write_all(input).unwrap();
    let done = child.wait_with_output().unwrap();
    assert!(done.status.success(), "git {arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
    done.stdout
}
