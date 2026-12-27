//! Commands that only read, and only in the folder of the project, such as `rg left scripts | head`. An agent asks for many of
//! them, and nothing is lost by a yes. Whatever isn't plainly one of them is asked about, also when it would be harmless.

use std::path::Path;

/// None of them writes, starts something else or asks another computer.
const READS: [&str; 28] = [
    "cat", "cd", "dir", "echo", "find", "findstr", "gc", "gci", "get-childitem", "get-content", "get-location", "grep", "head", "ls", "measure-object", "out-string",
    "pwd", "rg", "select-object", "select-string", "set-location", "sls", "sort", "sort-object", "tail", "test-path", "true", "wc",
];
/// With these a shell does more than it is told in the first word, or one of the commands above does.
const STRANGE: [&str; 15] = ["`", "$", ">", "<", "(", "{", "#", "://", "-exec", "-delete", "-ok", "-fprint", "-fls", "--pre", "--hostname-bin"];

/// Whether `command` only reads, and only inside of `folder`.
#[must_use]
pub fn only_looks(command: &str, folder: &Path) -> bool {
    is_made_of(command, folder, reads)
}

/// Whether every part of `command`, as it stands between `|`, `;` and `&`, is one that `may` run, and none of them names a place outside
/// of `folder`. It hears the name of the program and the whole part.
pub fn is_made_of(command: &str, folder: &Path, may: impl Fn(&str, &str) -> bool) -> bool {
    let command = unwrapped(command).replace("2>&1", "").replace("2>/dev/null", "").replace("2>$null", "");
    let Some(command) = without_signs_in_texts(&command) else { return false };
    if STRANGE.iter().any(|word| command.contains(word)) {
        return false;
    }
    let mut parts = command.split(['|', ';', '&', '\n', '\r']).map(str::trim).filter(|part| !part.is_empty()).peekable();
    parts.peek().is_some()
        && parts.all(|part| {
            let name = part.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
            may(name.strip_suffix(".exe").unwrap_or(&name), part) && part.split_whitespace().all(|word| is_inside(word, folder))
        })
}

/// Whether a part of a command only reads.
pub fn reads(name: &str, part: &str) -> bool {
    // `sort` can write into a file and start another program, each with an option of its own.
    let is_plain = |word: &str| !word.starts_with('-') || word[1..].chars().all(|letter| "nrubfhdiVk,.0123456789".contains(letter));
    READS.contains(&name) && (name != "sort" || part.split_whitespace().skip(1).all(is_plain))
}

/// The command with a `_` for every sign in a quoted text that means something else outside of it, such as the `|` in `rg 'left|right'`.
/// `None` where two shells may not agree on what is quoted.
fn without_signs_in_texts(command: &str) -> Option<String> {
    if command.contains(['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}', '\u{201c}', '\u{201d}', '\u{201e}']) || ["\\'", "\\\"", "--%"].iter().any(|word| command.contains(word)) {
        return None;
    }
    let mut out = String::with_capacity(command.len());
    let mut quote = None;
    let mut letters = command.chars().peekable();
    while let Some(letter) = letters.next() {
        out.push(match quote {
            None => {
                quote = Some(letter).filter(|letter| matches!(letter, '"' | '\''));
                letter
            }
            Some(end) if letter == end => {
                quote = None;
                letter
            }
            Some(_) if matches!(letter, '\n' | '\r') => return None,
            Some(_) if "|;&<>(){}#".contains(letter) => '_',
            Some('\'') if matches!(letter, '$' | '`') => '_',
            // The end of a line in what `grep` looks for.
            Some(end) if letter == '$' && letters.peek() == Some(&end) => '_',
            Some(_) => letter,
        });
    }
    quote.is_none().then_some(out)
}

/// Whether a word of a command names no place outside of `folder`.
fn is_inside(word: &str, folder: &Path) -> bool {
    let word = word.rsplit('=').next().unwrap_or(word).replace(['"', '\'', ','], "").to_lowercase();
    let folder = folder.to_string_lossy().replace('\\', "/").to_lowercase();
    // One shell takes a `\` for a place in a path, the other leaves it out.
    ["/", ""].iter().all(|instead| is_path_inside(&word.replace('\\', instead), &folder)) || cfg!(windows) && is_path_inside(&word.replace('\\', "/"), &folder) && word.contains(":\\")
}

fn is_path_inside(word: &str, folder: &str) -> bool {
    if word.split('/').any(|part| part == "..") || word.starts_with(['~', '%']) {
        return false;
    }
    let whole = match word.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => word.to_owned(),
        // Git's shell writes `/d/work` for `D:\work`.
        [b'/', letter, b'/', ..] if cfg!(windows) && letter.is_ascii_alphabetic() => format!("{}:{}", *letter as char, &word[2..]),
        [b'/', _, _, ..] => word.to_owned(),
        // `env:` and the like are places of PowerShell too.
        _ => return !word.split_once(':').is_some_and(|(place, _)| ["env", "hkcu", "hklm", "registry", "filesystem", "variable", "function", "cert", "alias"].contains(&place)),
    };
    whole == "/dev/null" || whole == folder || whole.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// The command itself, where a program names the shell that is to run it, as in `pwsh.exe -Command 'ls'` or `bash -lc "ls"`.
fn unwrapped(command: &str) -> &str {
    let command = command.trim();
    for flag in [" -Command ", " -lc ", " -c "] {
        let Some((shell, inner)) = command.split_once(flag) else { continue };
        let name = shell.split(" -").next().unwrap_or(shell).trim().trim_matches(['"', '\'']);
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
        if ["pwsh", "powershell", "bash", "sh", "zsh"].contains(&name.strip_suffix(".exe").unwrap_or(&name)) {
            let inner = inner.trim();
            let quote = inner.chars().next().filter(|first| ['"', '\''].contains(first));
            return quote.and_then(|quote| inner.strip_prefix(quote)?.strip_suffix(quote)).unwrap_or(inner);
        }
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_plainly_reads_in_the_project_needs_no_question() {
        let folder = if cfg!(windows) { "D:\\Work\\game" } else { "/work/game" };
        let there = Path::new(folder);
        let own = [format!("cat {folder}/src/main.rs"), format!("cd \"{folder}\" && ls"), format!("ls {folder}")];
        let reading = [
            "Get-ChildItem -Recurse -File | Select-Object FullName", "cd scripts && grep -rn left .", "ls; cat project.hor", "grep x y 2>/dev/null", "rg 'left$' scripts | sort -u | head -20", "bash -lc 'ls src'",
            "\"C:\\Program Files\\PowerShell\\7\\pwsh.exe\" -Command 'Get-Content -Raw src/main.rs'", "find . -name '*.hor'", "rg \"left|right$\" scripts", "grep -E '^func (a|b)' x.hor", "Get-Content scripts\\Walker.hor -TotalCount 40", "sort -k2 -n a.txt",
        ];
        for command in reading.into_iter().chain(own.iter().map(String::as_str)) {
            assert!(only_looks(command, there), "{command}");
        }
        let other = [
            "", "rm -r scripts", "ls && del project.hor", "cat a > b", "find . -delete", "find . -fls out", "echo $(rm a)", "echo `rm a`", "ls\nrm a", "cat (Remove-Item a)", "hidl test", "git log", "cat ../other/a", "cat ~/.ssh/id",
            "cat C:/Users/a", "cat /etc/passwd", "cat </etc/passwd", "cat D:\\Work\\game2\\a", "Get-Content $env:USERPROFILE\\a", "Get-ChildItem env:", "cat $HOME/a", "cat .\"\"./a", "cat $'\\x2e./a'", "cat \\\\server\\share\\a", "sort -o a b",
            "sort --compress-program=rm a", "rg --pre rm a", "rg --hostname-bin rm a", "bash -c 'rm a'", "ls | xargs rm", "ls | ForEach-Object { rm $_ }", "curl https://example.com", "cat.cmd a", "./cat a", "cat --a=/etc/passwd",
            "ls 'a", "ls # '\nrm a #'", "ls \u{2018}'\u{2019}; rm a #'", "ls \\'; rm a; \\'", "ls --% ' | rm a '", "ls \"$(rm a)\"", "ls \"$a\"", "ls 'a\nrm b'", "ls 'a'; rm 'b'",
        ];
        for command in other {
            assert!(!only_looks(command, there), "{command}");
        }
    }
}
