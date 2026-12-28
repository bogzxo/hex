//! Compiler problem matchers beyond the line-oriented ones of [`super::output::extract_problems`]
//! (rustc, MSBuild, gcc/clang, Python), the Rust counterpart of `Hex.Dawn.HexBuildProblems`:
//!
//! - **CMake**: `CMake Error at CMakeLists.txt:12 (add_library):` with its indented body.
//! - **Linker**: `lld-link: error: undefined symbol: f` / `ld.lld: error: ...` with the
//!   `>>> referenced by file.c:12` lines that place it; one with no place goes to the built file.
//! - **.NET SDK**: `A compatible .NET SDK was not found.` placed on the `global.json` it names.
//! - **HIDL**: `hidl check`/`run`/`test` write `path:line:col: severity[CODE]: message` (`error`,
//!   `warning`, `info` or `hint`), `path:line:col: CODE message` for a runtime fault, one JSON
//!   object a line with `--message-format=json`, and `info[P016]: path::function ...` in
//!   `--perf-report`.
//! - **Go, dmd and ldc, Maven, ruff, svelte-check**: each in its own form, see [`OTHER_FORMS`].
//!
//! Every matcher is a pure function over text, so a task's output can be read as it comes (line by
//! line) or once at its end (with the exit code, which the linker and SDK matchers need). Problems
//! are 0-based, like every other [`DiagnosticItem`].

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::bridge::{DiagnosticItem, Severity};
use crate::tools::output::extract_problems;

/// What a compiler says with its code in front (`CS1061: what`) put the way a language server says
/// it (`what (CS1061)`), so the same problem reads the same wherever it came from
/// (`DawnScene.CodeAfter`).
pub fn code_after(message: &str) -> String {
    let Some((code, said)) = message.split_once(": ") else {
        return message.to_owned();
    };
    if looks_like_code(code) && !said.is_empty() {
        format!("{said} ({code})")
    } else {
        message.to_owned()
    }
}

fn looks_like_code(code: &str) -> bool {
    let digits = code.trim_start_matches(|c: char| c.is_ascii_uppercase());
    digits.len() < code.len() && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// The code a problem is known by, what is in brackets at the end of what it says (`CS0029`), empty
/// when it has none (`DawnScene.CodeOf`).
pub fn code_of(message: &str) -> String {
    let trimmed = message.trim_end();
    let Some(open) = trimmed.rfind('(') else {
        return String::new();
    };
    let Some(inner) = trimmed[open + 1..].strip_suffix(')') else {
        return String::new();
    };
    let letters = inner
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .count();
    let rest = &inner[letters..];
    if letters > 0 && !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
        inner.to_owned()
    } else {
        String::new()
    }
}

/// Whether a server says what a build said: on the same line, with the same code (or the same
/// words, for a problem with no code) (`DawnScene.SaidLive`).
pub fn said_live(live: &[DiagnosticItem], problem: &DiagnosticItem) -> bool {
    let code = code_of(&problem.message);
    live.iter().any(|d| {
        d.path == problem.path
            && d.line == problem.line
            && if code.is_empty() {
                d.message == problem.message
            } else {
                code_of(&d.message) == code
            }
    })
}

/// Every problem the output of a finished build or task says: the line matchers, then the
/// matchers that read more than one line or need the exit code. `built_file` is what a problem with
/// no place of its own is put on (the project or file that was built).
pub fn read_build_problems(
    output: &str,
    exit_code: i32,
    built_file: Option<&Path>,
    base_dir: Option<&Path>,
) -> Vec<DiagnosticItem> {
    let mut problems = extract_problems(output, base_dir);
    for item in &mut problems {
        item.message = code_after(&item.message);
    }
    let extra = extra_problems(output, exit_code, built_file, base_dir);
    // the generic `path:line:col: message` matcher also read a HIDL fault, without the code in
    // brackets; the HIDL matcher's reading replaces it
    problems.retain(|p| {
        !extra.iter().any(|e| {
            let code = code_of(&e.message);
            e.path == p.path && e.line == p.line && !code.is_empty() && p.message.contains(&code)
        })
    });
    problems.extend(extra);
    dedupe(problems)
}

/// Only the matchers [`extract_problems`] does not have: CMake, the linker, the .NET SDK and
/// HIDL's. For output read while it comes in, where the exit code is not known yet (`exit_code` 0
/// then leaves the linker and SDK matchers off).
pub fn extra_problems(
    output: &str,
    exit_code: i32,
    built_file: Option<&Path>,
    base_dir: Option<&Path>,
) -> Vec<DiagnosticItem> {
    let text = output.replace("\r\n", "\n");
    let mut out = Vec::new();
    if text.contains("CMake ") {
        out.extend(cmake_problems(&text, built_file, base_dir));
    }
    if exit_code != 0 && text.contains(": error: ") {
        out.extend(linker_problems(&text, built_file, base_dir));
    }
    if exit_code != 0 && text.contains("A compatible .NET SDK was not found.") {
        out.extend(dotnet_sdk_problem(&text, built_file));
    }
    out.extend(hidl_problems(&text, base_dir));
    out.extend(other_compilers(&text, base_dir));
    out
}

/// What Go, dmd and ldc, Maven, ruff and svelte-check say, each in a form of its own.
static OTHER_FORMS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let forms = [
        r"^(?:vet: )?(?P<file>(?:[A-Za-z]:)?[^\s:][^:]*\.go):(?P<line>\d+)(?::(?P<column>\d+))?: (?P<message>.+)$",
        r"^(?P<file>\S.*?\.di?)\((?P<line>\d+)(?:,(?P<column>\d+))?\): (?P<level>Error|Warning|Deprecation): (?P<message>.+)$",
        r"^\[(?P<level>ERROR|WARNING)\] (?P<file>.+?\.(?:java|kt)):\[(?P<line>\d+),(?P<column>\d+)\] (?P<message>.+)$",
        r"^(?P<file>\S.*?\.pyi?):(?P<line>\d+):(?P<column>\d+): (?P<message>[A-Z]+\d+ .+)$",
        r#"^\d+ (?P<level>ERROR|WARNING) "(?P<file>[^"]+)" (?P<line>\d+):(?P<column>\d+) "(?P<message>.*)"$"#,
    ];
    forms.iter().filter_map(|form| Regex::new(form).ok()).collect()
});

fn other_compilers(text: &str, base_dir: Option<&Path>) -> Vec<DiagnosticItem> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = strip_ansi(line);
        let Some(said) = OTHER_FORMS.iter().find_map(|form| form.captures(line.trim_end())) else { continue };
        let number = |name: &str| said.name(name).and_then(|number| number.as_str().parse::<usize>().ok()).map_or(0, |number| number.saturating_sub(1));
        // Maven writes `/C:/src/A.java`.
        let file = &said["file"];
        let file = file.strip_prefix('/').filter(|rest| rest.as_bytes().get(1) == Some(&b':')).unwrap_or(file);
        let is_error = said.name("level").is_none_or(|level| level.as_str().eq_ignore_ascii_case("error"));
        out.push(DiagnosticItem {
            length: 0,
            path: resolve(file, base_dir),
            line: number("line"),
            column: number("column"),
            message: said["message"].trim().to_owned(),
            severity: Severity::of(is_error),
            source: String::new(),
        });
    }
    out
}

/// A problem listed once: a build says its warnings as it goes and again at the end.
pub fn dedupe(problems: Vec<DiagnosticItem>) -> Vec<DiagnosticItem> {
    let mut out: Vec<DiagnosticItem> = Vec::with_capacity(problems.len());
    for problem in problems {
        if !out.contains(&problem) {
            out.push(problem);
        }
    }
    out
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn resolve(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let path = PathBuf::from(raw.trim());
    match base_dir {
        Some(base) if path.is_relative() => base.join(path),
        _ => path,
    }
}

fn cmake_problems(
    text: &str,
    built_file: Option<&Path>,
    base_dir: Option<&Path>,
) -> Vec<DiagnosticItem> {
    let Ok(header) = Regex::new(
        r"^CMake (Error|Warning(?: \(dev\))?)(?: at (.+?):(\d+)(?: \([^)]*\))?| in (.+?))?:\s*(.*)$",
    ) else {
        return Vec::new();
    };
    let lines: Vec<String> = text.split('\n').map(strip_ansi).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(caps) = header.captures(lines[i].trim_end()) else {
            i += 1;
            continue;
        };
        let file = caps
            .get(2)
            .or_else(|| caps.get(4))
            .map(|m| resolve(m.as_str(), base_dir))
            .or_else(|| built_file.map(Path::to_path_buf));
        let warning = caps[1].starts_with("Warning");
        let line_number = caps
            .get(3)
            .and_then(|m| m.as_str().parse::<usize>().ok())
            .unwrap_or(1);
        let mut message: Vec<String> = Vec::new();
        let first = caps.get(5).map_or("", |m| m.as_str()).trim();
        if !first.is_empty() {
            message.push(first.to_owned());
        }
        // CMake indents the body of a diagnostic; blank lines separate paragraphs; an unindented
        // line is the next heading
        while i + 1 < lines.len()
            && (lines[i + 1].trim().is_empty() || lines[i + 1].starts_with(char::is_whitespace))
        {
            i += 1;
            message.push(lines[i].trim().to_owned());
        }
        i += 1;
        let Some(file) = file else { continue };
        let mut body = message.join("\n").trim().to_owned();
        if body.is_empty() {
            body = caps[0].trim().to_owned();
        }
        out.push(DiagnosticItem {
            length: 0,
            path: file,
            line: line_number.saturating_sub(1),
            column: 0,
            message: body,
            severity: Severity::of(!warning),
            source: String::new(),
        });
    }
    out
}

fn linker_problems(
    text: &str,
    built_file: Option<&Path>,
    base_dir: Option<&Path>,
) -> Vec<DiagnosticItem> {
    let (Ok(header), Ok(reference)) = (
        Regex::new(r"^(?:lld-link|ld\.lld)(?:\.exe)?: error: (.+)$"),
        Regex::new(r"^>>> referenced by (.+?):(\d+)(?: \((.+?):\d+\))?$"),
    ) else {
        return Vec::new();
    };
    let lines: Vec<String> = text.split('\n').map(strip_ansi).collect();
    let mut out: Vec<DiagnosticItem> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(head) = header.captures(line.trim_end()) else {
            continue;
        };
        let message = head[1].to_owned();
        let mut located = false;
        for next in lines.iter().skip(i + 1) {
            if !next.starts_with(">>>") {
                break;
            }
            let Some(at) = reference.captures(next.trim_end()) else {
                continue;
            };
            let Ok(number) = at[2].parse::<usize>() else {
                continue;
            };
            if number < 1 {
                continue;
            }
            located = true;
            let file = at.get(3).map_or(&at[1], |m| m.as_str());
            let item = DiagnosticItem {
                length: 0,
                path: resolve(file, base_dir),
                line: number - 1,
                column: 0,
                message: message.clone(),
                severity: Severity::Error,
                source: String::new(),
            };
            if !out.contains(&item) {
                out.push(item);
            }
        }
        if !located && let Some(file) = built_file {
            let item = DiagnosticItem {
                length: 0,
                path: file.to_path_buf(),
                line: 0,
                column: 0,
                message: line.trim().to_owned(),
                severity: Severity::Error,
                source: String::new(),
            };
            if !out.contains(&item) {
                out.push(item);
            }
        }
    }
    out
}

fn dotnet_sdk_problem(text: &str, built_file: Option<&Path>) -> Option<DiagnosticItem> {
    let lines: Vec<String> = text
        .split('\n')
        .map(|l| strip_ansi(l).trim().to_owned())
        .collect();
    const MISSING: &str = "A compatible .NET SDK was not found.";
    if !lines.iter().any(|l| l == MISSING) {
        return None;
    }
    const GLOBAL: &str = "global.json file: ";
    let file = lines
        .iter()
        .find_map(|l| l.strip_prefix(GLOBAL))
        .filter(|f| f.to_ascii_lowercase().ends_with("global.json"))
        .map(PathBuf::from)
        .or_else(|| built_file.map(Path::to_path_buf))?;
    let details: Vec<&str> = lines
        .iter()
        .filter(|l| {
            l.as_str() == MISSING
                || l.starts_with("Requested SDK version:")
                || l.starts_with("Install the [")
        })
        .map(String::as_str)
        .collect();
    Some(DiagnosticItem {
        length: 0,
        path: file,
        line: 0,
        column: 0,
        message: details.join("\n"),
        severity: Severity::Error,
        source: String::new(),
    })
}

/// One line of `hidl check --message-format=json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidlDiagnostic {
    pub code: String,
    pub severity: Severity,
    /// As the compiler wrote it.
    pub file: String,
    /// 0-based.
    pub line: usize,
    /// 0-based.
    pub column: usize,
    pub message: String,
    pub help: Option<String>,
    /// Inside, or reached from, a tick hook or parallel work.
    pub hot: bool,
}

/// Reads the JSON objects among the lines of `output`; other lines are passed over.
pub fn parse_hidl_json(output: &str) -> Vec<HidlDiagnostic> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if !line.starts_with('{') {
                return None;
            }
            let value: serde_json::Value = serde_json::from_str(line).ok()?;
            let text = |key: &str| {
                let found = value.get(key).and_then(serde_json::Value::as_str);
                found.map(str::to_owned)
            };
            let place = |key: &str| {
                let number = value.get(key).and_then(serde_json::Value::as_u64);
                number.map_or(0, |n| usize::try_from(n.saturating_sub(1)).unwrap_or(0))
            };
            Some(HidlDiagnostic {
                code: text("code")?,
                severity: Severity::from_label(&text("severity")?)?,
                file: text("file")?,
                line: place("line"),
                column: place("col"),
                message: text("message")?,
                help: text("help"),
                hot: value
                    .get("hot")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect()
}

/// `hidl` names a project's module `<package>/<path>`; in the project the file is `<path>`.
pub fn without_package<'a>(file: &'a str, root: &Path) -> &'a str {
    match file.split_once(['/', '\\']) {
        Some((_, rest)) if !root.join(file).is_file() && root.join(rest).is_file() => rest,
        _ => file,
    }
}

/// What a running game of the project at `root` has against new scripts: `path:line: E001 message` for each problem, or a
/// reason without a place, which goes to the first of the `scripts` it doesn't have. The first line may say what it was
/// about to do. What is said of the `settled` ones is over.
pub fn refused_scripts(why: &str, scripts: &[String], settled: &[String], root: &Path) -> Vec<DiagnosticItem> {
    let script = scripts.first().map_or("", String::as_str);
    let mut out: Vec<DiagnosticItem> = Vec::new();
    let error = |script: &str, line: usize, message: String| DiagnosticItem {
        path: root.join(without_package(script, root)),
        line,
        column: 0,
        length: 0,
        message,
        severity: Severity::Error,
        source: String::new(),
    };
    let why = why.strip_prefix("script compilation failed:").unwrap_or(why);
    for line in why.lines().filter(|line| !line.trim().is_empty()) {
        let line = line.strip_prefix("reload: ").unwrap_or(line);
        let place = line.split_once(".hor:").map(|(path, said)| (&line[..path.len() + 4], said));
        // It may also name a script in the middle of a sentence.
        match place.filter(|(path, _)| !path.contains(' ') || root.join(path).is_file()) {
            Some((path, said)) => {
                let numbered = said.split_once(": ").and_then(|(line, said)| Some((line.parse::<usize>().ok()?, said)));
                let (line, said) = numbered.unwrap_or((1, said));
                let message = match said.trim().split_once(' ') {
                    Some((code, said)) if looks_like_code(code) => format!("{said} ({code})"),
                    _ => said.trim().to_owned(),
                };
                out.push(error(path, line.saturating_sub(1), message));
            }
            None => match out.last_mut() {
                Some(last) => last.message = format!("{}\n{}", last.message, line.trim_end()),
                None => out.push(error(script, 0, line.trim().to_owned())),
            },
        }
    }
    let settled: Vec<PathBuf> = settled.iter().map(|script| root.join(without_package(script, root))).collect();
    out.retain(|problem| !settled.contains(&problem.path));
    if out.is_empty() {
        out.push(error(script, 0, "Rejected by the game".into()));
    }
    out
}

/// `path:line:col: V001 integer division by zero`, `path:line: warning[P005]: ...`, the JSON form
/// and the notes of `--perf-report`, as `hidl` writes them.
fn hidl_problems(text: &str, base_dir: Option<&Path>) -> Vec<DiagnosticItem> {
    // Asked about every piece of output as it comes.
    static MATCHERS: LazyLock<Option<(Regex, Regex)>> = LazyLock::new(|| {
        Some((
            Regex::new(
                r"^\s*(.+?\.hor):(\d+)(?::(\d+))?:\s*(?:(error|warning|info|hint|note|help)\s*)?\[?([A-Z]\d{3})\]?:?\s+(.+)$",
            )
            .ok()?,
            Regex::new(r"^\s*(warning|info|hint)\[([A-Z]\d{3})\]:\s*(.+?\.hor)::(.+)$").ok()?,
        ))
    });
    let Some((coded, note)) = &*MATCHERS else {
        return Vec::new();
    };
    let place = |file: &str| {
        let file = base_dir.map_or(file, |root| without_package(file, root));
        resolve(file, base_dir)
    };
    let mut out: Vec<DiagnosticItem> = parse_hidl_json(text)
        .into_iter()
        .map(|d| DiagnosticItem {
            length: 0,
            path: place(&d.file),
            line: d.line,
            column: d.column,
            message: format!("{} ({})", d.message, d.code),
            severity: d.severity,
            source: String::new(),
        })
        .collect();
    for raw in text.split('\n') {
        let line = strip_ansi(raw);
        let line = line.trim_end();
        if let Some(caps) = coded.captures(line) {
            let number = caps[2].parse::<usize>().unwrap_or(1).saturating_sub(1);
            let column = caps
                .get(3)
                .and_then(|m| m.as_str().parse::<usize>().ok())
                .unwrap_or(1)
                .saturating_sub(1);
            out.push(DiagnosticItem {
                length: 0,
                path: place(&caps[1]),
                line: number,
                column,
                message: format!("{} ({})", caps[6].trim(), &caps[5]),
                severity: caps
                    .get(4)
                    .and_then(|m| Severity::from_label(m.as_str()))
                    .unwrap_or(Severity::Error),
                source: String::new(),
            });
        } else if let Some(caps) = note.captures(line) {
            out.push(DiagnosticItem {
                length: 0,
                path: place(&caps[3]),
                line: 0,
                column: 0,
                message: format!("{} ({})", caps[4].trim(), &caps[2]),
                severity: Severity::from_label(&caps[1]).unwrap_or(Severity::Info),
                source: String::new(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_in_front_goes_behind() {
        assert_eq!(code_after("CS1061: no member"), "no member (CS1061)");
        assert_eq!(code_after("plain message"), "plain message");
        assert_eq!(code_of("no member (CS1061)"), "CS1061");
        assert_eq!(code_of("no editable members"), "");
    }

    #[test]
    fn each_compiler_is_understood_in_its_own_form() {
        let said = "# example.com/shop\nvet: ./main.go:5:2: undefined: price\nsource/app.d(10,5): Error: undefined identifier `x`\n[ERROR] /C:/shop/src/Main.java:[3,9] cannot find symbol\na/b.py:1:8: F401 `os` imported but unused\n1590680326283 WARNING \"src/App.svelte\" 4:20 \"Unused selector\"\n    main_test.go:12: got 3\n";
        let found: Vec<_> = other_compilers(said, None).into_iter().map(|it| (it.path, it.line, it.column, it.message, it.severity)).collect();
        let one = |path: &str, line, column, message: &str, severity| (PathBuf::from(path), line, column, message.to_owned(), severity);
        assert_eq!(
            found,
            [
                one("./main.go", 4, 1, "undefined: price", Severity::Error),
                one("source/app.d", 9, 4, "undefined identifier `x`", Severity::Error),
                one("C:/shop/src/Main.java", 2, 8, "cannot find symbol", Severity::Error),
                one("a/b.py", 0, 7, "F401 `os` imported but unused", Severity::Error),
                one("src/App.svelte", 3, 19, "Unused selector", Severity::Warning),
            ]
        );
    }

    #[test]
    fn cmake_errors_read_with_their_body() {
        let text = "CMake Error at CMakeLists.txt:12 (add_library):\n  Cannot find source file:\n\n    a.c\n\nnext heading";
        let found = cmake_problems(text, None, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].line, 11);
        assert!(found[0].message.contains("Cannot find source file:"));
        assert!(found[0].is_error());
    }

    #[test]
    fn linker_errors_are_placed_by_their_references() {
        let text = "lld-link: error: undefined symbol: f\n>>> referenced by main.c:7\n";
        let found = linker_problems(text, None, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].line, 6);
        assert_eq!(found[0].message, "undefined symbol: f");
    }

    #[test]
    fn hidl_faults_keep_their_code() {
        let found = hidl_problems("scripts/go.hor:4:9: V001 integer division by zero", None);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].line, found[0].column), (3, 8));
        assert_eq!(found[0].message, "integer division by zero (V001)");
        assert!(found[0].is_error());
    }

    #[test]
    fn hidl_severities_are_read_from_compiler_output() {
        let text = "a.hor:1:1: warning[P005]: serial par map\n\
                    a.hor:2:3: info[P001]: boxed access\n\
                    a.hor:3:1: hint[P014]: closure per call\n\
                    \x20 info[P016]: scripts/b.hor::step stays on VM interpreter (closure)";
        let found = hidl_problems(text, None);
        let said: Vec<_> = found.iter().map(|d| (d.code(), d.severity)).collect();
        assert_eq!(
            said,
            [
                ("P005".to_owned(), Severity::Warning),
                ("P001".to_owned(), Severity::Info),
                ("P014".to_owned(), Severity::Hint),
                ("P016".to_owned(), Severity::Info),
            ]
        );
        assert!(found.iter().all(DiagnosticItem::is_perf));
        assert_eq!(found[3].path, PathBuf::from("scripts/b.hor"));
    }

    #[test]
    fn what_a_game_has_against_scripts_gets_its_places() {
        let root = Path::new("game");
        let found = |why: &str| -> Vec<(PathBuf, usize, String)> {
            let items = refused_scripts(why, &["scripts/Sent.hor".into()], &["scripts/Old.hor".into()], root);
            items.into_iter().map(|item| (item.path, item.line, item.message)).collect()
        };
        let at = |path: &str, line: usize, message: &str| (root.join(path), line, message.to_owned());
        assert_eq!(
            found("script compilation failed:\nscripts/A.hor:12: E001 Unknown name 'x'\n  did you mean 'y'?\nscripts/B.hor:1: nothing has this name"),
            [
                at("scripts/A.hor", 11, "Unknown name 'x' (E001)\n  did you mean 'y'?"),
                at("scripts/B.hor", 0, "nothing has this name"),
            ]
        );
        assert_eq!(
            found("reload: scripts/A.hor: a function inside 'jump' uses other variables"),
            [at("scripts/A.hor", 0, "a function inside 'jump' uses other variables")]
        );
        // Without a place it stands in the script that was sent.
        assert_eq!(found("script compilation failed:\nthe program is too large"), [at("scripts/Sent.hor", 0, "the program is too large")]);
        assert_eq!(
            found("script failed: Hero in scripts/A.hor:3: no"),
            [at("scripts/Sent.hor", 0, "script failed: Hero in scripts/A.hor:3: no")]
        );
        assert_eq!(found("script compilation failed:\n"), [at("scripts/Sent.hor", 0, "Rejected by the game")]);
        // The game has taken another one since, or it is gone.
        assert_eq!(found("scripts/Old.hor:3: E001 over\nscripts/A.hor:4: E002 not yet"), [at("scripts/A.hor", 3, "not yet (E002)")]);
        assert_eq!(found("scripts/Old.hor:3: E001 over"), [at("scripts/Sent.hor", 0, "Rejected by the game")]);
    }

    #[test]
    fn hidl_json_diagnostics_are_read_line_by_line() {
        let text = concat!(
            "Performance report:\n",
            r#"{"code":"P005","severity":"warning","file":"s\\a.hor","line":4,"col":9,"#,
            r#""end_line":4,"end_col":12,"message":"serial","help":"use let","cost":null,"hot":true}"#,
        );
        let found = parse_hidl_json(text);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].line, found[0].column), (3, 8));
        assert_eq!(found[0].severity, Severity::Warning);
        assert_eq!(found[0].file, "s\\a.hor");
        assert_eq!(found[0].help.as_deref(), Some("use let"));
        assert!(found[0].hot);
        let items = hidl_problems(text, None);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].message, "serial (P005)");
    }

    #[test]
    fn performance_codes_are_the_p_family_below_one_hundred() {
        use crate::bridge::is_performance_code;
        assert!(
            ["P001", "P017", "P099"]
                .iter()
                .all(|c| is_performance_code(c))
        );
        assert!(
            !["P000", "P100", "C001", "P01", "PX01", ""]
                .iter()
                .any(|c| is_performance_code(c))
        );
    }
}
