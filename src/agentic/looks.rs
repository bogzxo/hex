//! Commands that only read, and only in the folder of the project, such as `rg left scripts | head`. An agent asks for many of
//! them, and nothing is lost by a yes. Whatever isn't plainly one of them is asked about, also when it would be harmless.

use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};

/// None of them writes, starts something else or asks another computer.
const READS: [&str; 28] = [
    "cat", "cd", "dir", "echo", "find", "findstr", "gc", "gci", "get-childitem", "get-content", "get-location", "grep", "head", "ls", "measure-object", "out-string",
    "pwd", "rg", "select-object", "select-string", "set-location", "sls", "sort", "sort-object", "tail", "test-path", "true", "wc",
];
/// With these a shell does more than it is told in the first word, or one of the commands above does.
const STRANGE: [&str; 15] = ["`", "$", ">", "<", "(", "{", "#", "://", "-exec", "-delete", "-ok", "-fprint", "-fls", "--pre", "--hostname-bin"];

/// Commands that show what they are given and have no option that would do more, so a name that only the shell knows may stand there.
const TAKES_ANY: [&str; 13] = ["cat", "echo", "findstr", "gc", "gci", "get-childitem", "get-content", "grep", "head", "ls", "tail", "test-path", "wc"];
/// Programs that may be asked for their version.
const VERSIONED: [&str; 14] = ["bun", "cargo", "clang", "cmake", "dotnet", "gcc", "git", "go", "hidl", "java", "node", "npm", "python", "rustc"];
/// Stands for a name that a loop goes through.
const NAMED: char = '\u{1}';
/// Stands for the beginning or the end of a loop.
const LOOP: &str = "\u{2}";

/// Whether `command` only reads, and only inside of `folder`.
#[must_use]
pub fn only_looks(command: &str, folder: &Path) -> bool {
    is_made_of(command, folder, reads)
}

/// Whether every part of `command`, as it stands between `|`, `;` and `&`, is one that `may` run, and none of them names a place outside
/// of `folder`. It hears the name of the program and the whole part.
pub fn is_made_of(command: &str, folder: &Path, may: impl Fn(&str, &str) -> bool) -> bool {
    let (command, is_powershell) = unwrapped(command);
    let command = command.replace("2>&1", "").replace("2>/dev/null", "").replace("2>$null", "");
    if command.contains([NAMED, '\u{2}']) {
        return false;
    }
    let command = if is_powershell { with_names_of_powershell(&command) } else { with_names_of_loops(&command) };
    let Some(command) = without_signs_in_texts(&command) else { return false };
    let command = if is_powershell { without_blocks(&command) } else { command };
    if STRANGE.iter().any(|word| command.contains(word)) || is_powershell && command.replace("&&", "").contains('&') {
        return false;
    }
    let mut parts = command.split(['|', ';', '&', '\n', '\r']).map(str::trim).filter(|part| !part.is_empty()).peekable();
    parts.peek().is_some()
        && parts.all(|part| {
            let inside = |words: &str| words.split_whitespace().all(|word| is_inside(word, folder));
            if is_powershell && (part == LOOP || is_text(part) || is_comparison(part)) {
                return inside(part);
            }
            let part = if is_powershell { part } else { part.strip_prefix("do ").map_or(part, str::trim) };
            if !is_powershell && ["do", "done"].contains(&part) {
                return true;
            }
            if let Some(words) = goes_through(part).filter(|_| !is_powershell) {
                return !words.split_whitespace().any(|word| word.starts_with('-') || word.contains(NAMED)) && inside(words);
            }
            let mut words = part.split_whitespace();
            let name = words.next().unwrap_or_default().to_ascii_lowercase();
            let name = name.strip_suffix(".exe").unwrap_or(&name);
            if part.contains(NAMED) && !(TAKES_ANY.contains(&name) && (name == "echo" || words.clone().all(is_named_plainly))) {
                return false;
            }
            let asks_version = VERSIONED.contains(&name) && words.clone().eq(["--version"]);
            (asks_version || may(name, part)) && inside(part)
        })
}

// -- loops -----------------------------------------------------------------------------------

/// A name that a loop may give to what it goes through. Others mean something to the shell, such as `PATH`.
fn is_plain_name(name: &str) -> bool {
    let mut letters = name.bytes();
    letters.next().is_some_and(|first| first.is_ascii_lowercase())
        && letters.all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == b'_')
        && name.len() <= 12
        && !name.ends_with("path")
        && !["args", "error", "false", "home", "host", "input", "null", "profile", "psitem", "pwd", "status", "this", "true"].contains(&name)
}

/// The command with [`NAMED`] for each `$f` where it has a `for f in src/*.ts; do`. The words behind the `in` are looked at like any others,
/// so the name stands for something in the project.
fn with_names_of_loops(command: &str) -> String {
    static LOOPS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[;&\n]|\bdo)\s*for\s+(\w+)\s+in\s+[^;\n]+[;\n]\s*do\s").expect("it is one"));
    static NAMES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$(?:\{(\w+)\}|(\w+))").expect("it is one"));
    let names: Vec<&str> = LOOPS.captures_iter(command).filter_map(|found| Some(found.get(1)?.as_str())).collect();
    if names.is_empty() || !names.iter().all(|name| is_plain_name(name)) {
        return command.to_owned();
    }
    let put = |found: &Captures<'_>| {
        let name = found.get(1).or(found.get(2)).map_or("", |name| name.as_str());
        if names.contains(&name) { NAMED.to_string() } else { found[0].to_owned() }
    };
    NAMES.replace_all(command, put).into_owned()
}

/// The words behind the `in` of a part such as `for f in src/*.ts`.
fn goes_through(part: &str) -> Option<&str> {
    let (name, words) = part.strip_prefix("for ")?.split_once(" in ")?;
    (is_plain_name(name.trim()) && !words.trim().is_empty()).then_some(words)
}

/// The command with [`NAMED`] for what the first `ForEach-Object` or `Where-Object` hands on. Only where that comes from
/// `Get-ChildItem`, which finds nothing outside of the folders that it is given. Behind it `$_` may be anything, a line of a file too.
fn with_names_of_powershell(command: &str) -> String {
    static GIVEN: LazyLock<Regex> = LazyLock::new(|| {
        let names = r"(?:\.(?:FullName|Name|BaseName|Extension|Length|LastWriteTime)\b)?";
        Regex::new(&format!(r"(?i)\$\(\$_{names}\)|\$_{names}")).expect("it is one")
    });
    static LISTED: LazyLock<Regex> = LazyLock::new(|| {
        let sifts = r"(?:(?:sort-object|sort|where-object|where)\b|\?)";
        Regex::new(&format!(r"(?i)^\s*(?:get-childitem|gci|ls|dir)\b[^|;&\n]*(?:\|\s*{sifts}[^|;&\n]*)*\|\s*(?:{sifts}|(?:foreach-object|foreach)\b|%)\s*\{{")).expect("it is one")
    });
    let block = LISTED.find(command).and_then(|begins| Some(begins.end() + command[begins.end()..].find('}')?));
    let (first, rest) = command.split_at(block.unwrap_or(0));
    // Anything else that a file has may lead out of the project, such as the folder that it is in.
    let put = |found: &Captures<'_>| {
        let goes_on = found.get(0).is_some_and(|name| first[name.end()..].starts_with('.'));
        if goes_on { found[0].to_owned() } else { NAMED.to_string() }
    };
    GIVEN.replace_all(first, put).into_owned() + rest
}

/// The command with [`LOOP`] for the braces of `ForEach-Object { … }` and `Where-Object { … }`. Braces of other kinds stay.
fn without_blocks(command: &str) -> String {
    static BEGINS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\|\s*(?:foreach-object|foreach|%|where-object|where|\?)\s*\{([^{}]*)\}").expect("it is one"));
    BEGINS.replace_all(command, format!("|{LOOP};$1;{LOOP}")).into_owned()
}

/// Whether PowerShell only shows this part, because it is a text in quotes, or a name, and nothing else.
fn is_text(part: &str) -> bool {
    part.chars().eq([NAMED]) || ['"', '\''].iter().any(|quote| part.len() > 1 && part.starts_with(*quote) && part.ends_with(*quote) && part.matches(*quote).count() == 2)
}

/// Whether this part compares what PowerShell hands on, such as `$_.Name -like '*.ts'`.
fn is_comparison(part: &str) -> bool {
    static COMPARES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\x01\s+-i?(?:not)?(?:eq|ne|gt|lt|ge|le|like|match)\s+[^\s=+]+$").expect("it is one"));
    COMPARES.is_match(part)
}

/// Whether what a loop goes through is a whole part of a path here, so nothing can be put together from it that leads elsewhere.
fn is_named_plainly(word: &str) -> bool {
    let word = word.replace(['"', '\''], "").replace('\\', "/");
    let mut parts = word.split(NAMED);
    let before = parts.next().unwrap_or_default();
    let Some(after) = parts.next() else { return true };
    let mut next = after.chars();
    let goes_on = match (next.next(), next.next()) {
        (None, _) | (Some('/'), _) => true,
        (Some('.'), Some(second)) => second.is_ascii_alphanumeric(),
        (Some(first), _) => first.is_ascii_alphanumeric() || "-_".contains(first),
    };
    parts.next().is_none() && goes_on && (before.is_empty() || before.ends_with('/') && before != "/")
}

/// Whether `command` writes into `/tmp`, or may do so. What only reads there isn't meant, nor a text in which the word stands.
#[must_use]
pub fn writes_to_tmp(command: &str) -> bool {
    /// They read all that they are given and write nothing, or what they write stands behind a `>`.
    const ALSO_READ: [&str; 13] = ["awk", "bash", "cmp", "diff", "file", "jq", "less", "more", "node", "python", "python3", "source", "stat"];
    /// They write to the last place that they are given.
    const INTO_THE_LAST: [&str; 2] = ["cp", "copy"];
    static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:"[^"]*"|'[^']*'|[^\s|;&<>"'])+|>+|[|;&\n]+"#).expect("it is one"));
    let is_place = |word: &str| {
        let word = word.replace(['"', '\''], "");
        let word = word.rsplit('=').next().unwrap_or_default();
        word == "/tmp" || word.starts_with("/tmp/")
    };
    // One with a space in it is more likely a sentence.
    let is_there = |word: &str| is_place(word) && !word.contains(char::is_whitespace);
    let command = without_documents(unwrapped(command).0);
    let mut stands_there = false;
    let mut parts: Vec<Vec<&str>> = vec![Vec::new()];
    for word in WORDS.find_iter(&command).map(|word| word.as_str()) {
        if word.starts_with(['|', ';', '&', '\n']) {
            parts.push(Vec::new());
        } else if let Some(part) = parts.last_mut() {
            part.push(word);
        }
    }
    parts.iter().any(|part| {
        if part.windows(2).any(|two| two[0].starts_with('>') && (is_place(two[1]) || stands_there && !two[1].starts_with(['/', '$', '1', '2']))) {
            return true;
        }
        // Names that are set in front of a program.
        let mut words = part.iter().skip_while(|word| word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && !name.starts_with('-')));
        let sets = part.iter().take_while(|word| word.contains('=')).any(|word| is_there(word));
        let name = words.next().map(|word| word.rsplit(['/', '\\']).next().unwrap_or(word).to_ascii_lowercase()).unwrap_or_default();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        let given: Vec<&str> = words.copied().collect();
        if ["cd", "pushd", "set-location"].contains(&name) {
            stands_there = given.iter().any(|word| is_there(word));
            return false;
        }
        let only_reads = name.is_empty() || READS.contains(&name) || ALSO_READ.contains(&name);
        sets || !only_reads && if INTO_THE_LAST.contains(&name) { given.last().is_some_and(|word| is_there(word) || stands_there && !word.starts_with(['/', '$'])) } else { stands_there || given.iter().any(|word| is_there(word)) }
    })
}

/// The command without the lines that a shell hands to a program as they are, from `<<EOF` to `EOF`.
fn without_documents(command: &str) -> String {
    static BEGINS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<<-?\s*["']?(\w+)["']?"#).expect("it is one"));
    let mut out = String::with_capacity(command.len());
    let mut until: Option<String> = None;
    for line in command.lines() {
        match &until {
            Some(end) if line.trim() == end => until = None,
            Some(_) => {}
            None => {
                until = BEGINS.captures(line).map(|found| found[1].to_owned());
                out.push_str(&BEGINS.replace_all(line, ""));
                out.push('\n');
            }
        }
    }
    out
}

/// Whether a program only reads. Where it does so is another question.
pub fn is_reader(name: &str) -> bool {
    READS.contains(&name)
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

/// The same for one path, both with `/` and in small letters.
pub fn is_path_inside(word: &str, folder: &str) -> bool {
    // A shell takes `.*` for the folder above too.
    let is_above = |part: &str| part == ".." || part.len() > 1 && part.starts_with('.') && part[1..].chars().all(|letter| "*?[].".contains(letter));
    if word.split('/').any(is_above) || word.starts_with(['~', '%']) {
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

/// The command itself, where a program names the shell that is to run it, as in `pwsh.exe -Command 'ls'` or `bash -lc "ls"`, and whether
/// that shell is PowerShell.
pub fn unwrapped(command: &str) -> (&str, bool) {
    let command = command.trim();
    for flag in [" -Command ", " -lc ", " -c "] {
        let Some((shell, inner)) = command.split_once(flag) else { continue };
        let name = shell.split(" -").next().unwrap_or(shell).trim().trim_matches(['"', '\'']);
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        if ["pwsh", "powershell", "bash", "sh", "zsh"].contains(&name) {
            let inner = inner.trim();
            let quote = inner.chars().next().filter(|first| ['"', '\''].contains(first));
            let whole = quote.and_then(|quote| inner.strip_prefix(quote)?.strip_suffix(quote).filter(|inside| !inside.contains(quote)));
            return (whole.unwrap_or(inner), ["pwsh", "powershell"].contains(&name));
        }
    }
    (command, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_that_writes_to_tmp_is_told_from_one_that_reads_there() {
        let writes = [
            "echo a > /tmp/a", "ls >> \"/tmp/a b\"", "ls 2>/tmp/log", "mkdir -p /tmp/x", "cp a.txt /tmp", "cp a.txt '/tmp/b'", "mv a /tmp/a", "ls | tee /tmp/a", "cargo build --target-dir=/tmp/t", "TMPDIR=/tmp/x cargo test", "curl -o /tmp/a x",
            "cd /tmp && touch a", "cd /tmp; echo a > b", "bash -lc 'git clone x /tmp/x'", "cat > /tmp/a.py <<'EOF'\nprint(1)\nEOF", "python a.py &> /tmp/log", "rm -rf /tmp/x", "cd /tmp && cp /etc/hosts .",
        ];
        for command in writes {
            assert!(writes_to_tmp(command), "{command}");
        }
        let others = [
            "", "cat /tmp/a", "ls -la /tmp", "grep x /tmp/a > b", "cp /tmp/a .", "python /tmp/a.py", "diff /tmp/a b", "cd /tmp && ls", "cd /tmp && cat a; cd src; touch b", "echo a > $TEMP/a", "mkdir \"$TEMP/x\"", "rm tmp/a", "rm ./tmp/a", "touch /tmpfiles/a",
            "git commit -m \"/tmp is not for us\"", "cat > a.md <<EOF\nmkdir /tmp/x\nEOF\nls", "cd /tmp && ls 2>/dev/null",
        ];
        for command in others {
            assert!(!writes_to_tmp(command), "{command}");
        }
    }

    #[test]
    fn only_what_plainly_reads_in_the_project_needs_no_question() {
        let folder = if cfg!(windows) { "D:\\Work\\game" } else { "/work/game" };
        let there = Path::new(folder);
        let own = [format!("cat {folder}/src/main.rs"), format!("cd \"{folder}\" && ls"), format!("ls {folder}")];
        let reading = [
            "Get-ChildItem -Recurse -File | Select-Object FullName", "cd scripts && grep -rn left .", "ls; cat project.hor", "grep x y 2>/dev/null", "rg 'left$' scripts | sort -u | head -20", "bash -lc 'ls src'",
            "\"C:\\Program Files\\PowerShell\\7\\pwsh.exe\" -Command 'Get-Content -Raw src/main.rs'", "find . -name '*.hor'", "rg \"left|right$\" scripts", "grep -E '^func (a|b)' x.hor", "Get-Content scripts\\Walker.hor -TotalCount 40", "sort -k2 -n a.txt",
            "cat README.md package.json; for f in src/*.ts; do echo \"== $f\"; cat -n $f; done; node --version", "for f in a.txt b.txt\ndo\nhead -5 \"${f}\"\ndone | head", "for dir in src tests; do ls $dir; wc -l $dir/*.rs; cat src/$dir.txt; done",
            "powershell -Command Get-ChildItem ledger\\*.py,README.md | ForEach-Object { \"=== $($_.FullName)\"; Get-Content $_.FullName -Encoding utf8 }", "pwsh -Command gci src | ? { $_.Name -like '*.ts' } | % { $_.Name }",
            "powershell -Command \"=== a\"; Get-Content a.txt; \"=== b\"",
        ];
        for command in reading.into_iter().chain(own.iter().map(String::as_str)) {
            assert!(only_looks(command, there), "{command}");
        }
        let other = [
            "", "rm -r scripts", "ls && del project.hor", "cat a > b", "find . -delete", "find . -fls out", "echo $(rm a)", "echo `rm a`", "ls\nrm a", "cat (Remove-Item a)", "hidl test", "git log", "cat ../other/a", "cat ~/.ssh/id",
            "cat C:/Users/a", "cat /etc/passwd", "cat </etc/passwd", "cat D:\\Work\\game2\\a", "Get-Content $env:USERPROFILE\\a", "Get-ChildItem env:", "cat $HOME/a", "cat .\"\"./a", "cat $'\\x2e./a'", "cat \\\\server\\share\\a", "sort -o a b",
            "sort --compress-program=rm a", "rg --pre rm a", "rg --hostname-bin rm a", "bash -c 'rm a'", "ls | xargs rm", "ls | ForEach-Object { rm $_ }", "curl https://example.com", "cat.cmd a", "./cat a", "cat --a=/etc/passwd",
            "ls 'a", "ls # '\nrm a #'", "ls \u{2018}'\u{2019}; rm a #'", "ls \\'; rm a; \\'", "ls --% ' | rm a '", "ls \"$(rm a)\"", "ls \"$a\"", "ls 'a\nrm b'", "ls 'a'; rm 'b'",
            "for f in src/*; do rm $f; done", "for f in ../*; do cat $f; done", "for f in .*; do cat $f/a; done", "for f in .; do cat .$f/a; done", "for f in .; do cat $f$f/a; done", "for f in etc/passwd; do cat /$f; done", "for f in c; do cat $f:/a; done",
            "for PATH in evil; do ls; done", "for f in a; do $f; done", "for f in $(ls); do cat $f; done", "for f in a; do sort $f; done", "for f in a; do cat $f > b; done", "for f in a; do cat $g; done", "for f in a; do find $f; done", "cat $f", "node --version --eval x", "node a.js",
            "gci src | % { Get-Content $_ }", "pwsh -Command Get-Content list.txt | ForEach-Object { Get-Content $_ }", "pwsh -Command gci | % { Get-Content $_ } | % { Get-Content $_ }", "pwsh -Command gci | % { $_.Name }; Get-Content l | % { Get-Content $_ }",
            "pwsh -Command gci | % { Get-Content $_ | % { Get-Content $_ } }", "pwsh -Command gci | % { $_.Delete() }", "pwsh -Command gci | % { \"$($_.Delete())\" }", "pwsh -Command gci | % { $_.IsReadOnly = 1 }", "pwsh -Command gci | % { ls $_.Directory.Parent }", "pwsh -Command gci | % { ls $_.Name.Parent }",
            "pwsh -Command & \"evil\"", "pwsh -Command gci | % { & $_ }", "pwsh -Command gci | % { Remove-Item $_ }", "pwsh -Command gci ../a | % { Get-Content $_ }", "pwsh -Command . \"./evil.ps1\"", "\"evil\"",
        ];
        for command in other {
            assert!(!only_looks(command, there), "{command}");
        }
    }
}
