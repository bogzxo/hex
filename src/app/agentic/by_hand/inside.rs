//! Whether a command stays in the folder of a project, for a program that answers an agent in a copy of one while nobody is there.
//!
//! It goes by the words as they stand in the command. That keeps an agent from slipping out of the copy, it is no wall against one
//! that means harm. Hex itself never answers by it.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::agentic::looks;

/// What reaches other computers, other programs or the settings of this one, and `cd` alone, which goes home.
static NEVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        (?: ^ | [^\w.\-] )
        (?: git \s+ (?: push | pull | fetch | clone | remote | config | submodule | credential\S* )
          | (?: npm | pnpm | yarn | bun ) \s+ (?: publish | install | i | ci | add | login | link )
          | cargo \s+ (?: publish | install | login ) | (?: pip3? | uv | poetry ) \s+ (?: install | add | publish )
          | npx | curl | wget | iwr | irm | iex | invoke-(?: webrequest | restmethod | expression | command )
          | ssh | scp | sftp | ftp | telnet | gh | winget | choco | scoop | msiexec
          | taskkill | p?kill | killall | stop-process | stop-computer | restart-computer | shutdown
          | reg | regedit | netsh | setx | schtasks | runas | sudo | sc\.exe | new-service | start-process | set-executionpolicy | mklink )
        (?: \.exe | \.cmd )? (?: $ | [^\w\-] )
        | (?: ^ | [;&|(\n] ) \s* cd \s* (?: $ | [;&|)\n] )
        | \b (?: rm | find | ls | dir | cd | cp | mv | du | del | chmod | remove-item | get-childitem ) \b [^;|&\n]* \s [/\\] (?: \s | $ )",
    )
    .expect("it is one")
});

/// Names of places outside of any project.
static PLACES: LazyLock<Regex> = LazyLock::new(|| {
    let shell = r"\$\{?(?i:env:|home\b|userprofile|appdata|localappdata|programfiles|systemroot|profile\b|pshome)|\$\{?(?:TEMP|TMP|TMPDIR)\b|%[A-Za-z_]{2,}%";
    let code = r"expanduser|homedir|Path\.home|GetFolderPath|SpecialFolder|UserProfile";
    let nets = r"(?i:https?|ftp|file)://";
    Regex::new(&format!("{shell}|{code}|{nets}")).expect("it is one")
});

/// Addresses that lead nowhere else: this computer, and the name that every SVG carries.
static HERE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)https?://(?:localhost|127\.0\.0\.1|www\.w3\.org)\b").expect("it is one"));

/// The first folders of a system, which no pattern for `sed` is likely to begin with.
const ROOTS: [&str; 20] = [
    "applications", "bin", "boot", "dev", "etc", "home", "lib", "library", "mnt", "opt", "private", "proc", "root", "sbin", "sys", "tmp", "users", "usr", "var", "volumes",
];

/// Whether no word of `command` leads out of `folder` and none of it is of the kind that nobody may answer for somebody else.
#[must_use]
pub(super) fn stays_inside(command: &str, folder: &Path) -> bool {
    let command = HERE.replace_all(command, "here");
    if command.trim().is_empty() || NEVER.is_match(&command) || PLACES.is_match(&command) {
        return false;
    }
    let folder = folder.to_string_lossy().replace('\\', "/").to_lowercase();
    let ends = |letter: char| letter.is_whitespace() || "'\"`()[]{};|&<>,=".contains(letter);
    command.split(ends).filter(|word| !word.is_empty()).all(|word| is_inside(word, &folder))
}

fn is_inside(word: &str, folder: &str) -> bool {
    let is_server = word.starts_with("\\\\") && word[2..].split_once('\\').is_some_and(|(name, rest)| !name.is_empty() && !rest.is_empty() && !name.contains('+'));
    let word = word.replace('\\', "/").to_lowercase();
    if is_server || word == "~" || word.starts_with("~/") || climbs_out(&word) {
        return false;
    }
    let first = word.strip_prefix('/').map(|rest| rest.split('/').next().unwrap_or(rest));
    let is_whole = match (word.as_bytes(), first) {
        ([letter, b':', b'/', ..] | [letter, b':'], _) => letter.is_ascii_alphabetic(),
        // Git's shell writes `/d/work` for `D:\work`. What `sed` does at the end of a pattern looks the same, as in `/x/,/^}/p`.
        (_, Some(first)) => ROOTS.contains(&first) || cfg!(windows) && first.len() == 1 && Path::new(&format!("{first}:\\")).exists(),
        _ => false,
    };
    !is_whole || ["/dev/stdin", "/dev/stdout", "/dev/stderr"].contains(&word.as_str()) || looks::is_path_inside(&word, folder)
}

/// Whether a path has more steps up than down somewhere on its way.
fn climbs_out(word: &str) -> bool {
    let mut depth = 0_i32;
    word.split('/').any(|part| {
        depth += match part {
            ".." => -1,
            "" | "." => 0,
            _ => 1,
        };
        depth < 0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_stays_inside_by_its_words() {
        let folder = if cfg!(windows) { "D:\\Work\\game" } else { "/work/game" };
        let there = |command: &str| stays_inside(command, Path::new(folder));
        let own = [format!("cd \"{folder}\" && node --test"), format!("cat {folder}/a.txt > b.txt")];
        let stays = [
            "cat README.md package.json; for f in src/*.ts; do echo \"== $f\"; cat -n $f; done; node --version",
            "python -c \"import sys; print(4 / 2, [x for x in range(0, 8)])\"",
            "cat > notes.txt <<'EOF'\nsome words, 50% of them\nEOF",
            "sed -n '/fn main/,/^}/p' src/main.rs",
            "Get-ChildItem ledger\\*.py | ForEach-Object { \"=== $($_.FullName)\"; Get-Content $_.FullName }",
            "node -e \"const a = [...b]; console.log(a.length / 2)\" 2>/dev/null",
            "cat tests/../src/a.ts",
            "x=$(ls | wc -l); echo \"$x files\"",
            "echo '<svg xmlns=\"http://www.w3.org/2000/svg\"/>' > a.svg",
            "for i in 0..3 { }",
            "child.kill(); \"{}\".format(1); Format-Table",
        ];
        for command in stays.into_iter().chain(own.iter().map(String::as_str)) {
            assert!(there(command), "{command}");
        }
        let leaves = [
            "", "git push", "git  remote -v", "cd src; git push origin", "npm install left-pad", "npm i", "curl.exe -s x", "echo a && wget x", "taskkill /F /IM node.exe", "kill 12", "Stop-Process -Name node", "reg add x", "python -c \"import os; os.system('curl x')\"",
            "cat ../other/a", "ls ..", "cat src/../../a", "cd ~", "cat ~/.ssh/id", "ls $HOME", "cat ${HOME}/a", "Set-Content $env:TEMP\\a 1", "type %USERPROFILE%\\a", "echo a > $TMPDIR/a", "cat /etc/passwd", "ls /tmp", "ls /", "rm -rf / ", "cd", "cd && rm -r *", "(cd; ls)",
            "cat C:\\Users\\a", "cat D:/Work/game2/a", "cat 'C:/a'", "Get-Content \\\\server\\share\\a", "node -e \"fetch('https://example.com')\"", "python -c \"import os.path; os.path.expanduser('x')\"",
        ];
        for command in leaves {
            assert!(!there(command), "{command}");
        }
        assert!(!cfg!(windows) || !there("ls /c/Users") && there("ls /d/work/game/src"));
        assert!(there("curl http://localhost:80") == there("curl x"), "this computer is no excuse for the program");
    }
}
