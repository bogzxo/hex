//! Glob, exclude, `.gitignore`, and search-scope matching for Hex Find in Files.
//!
//! Direct Rust port of C# `Hex.Core/Search/{HexGlob,HexGlob.Ignore,HexExcludes,HexIgnoreFile,HexScope}.cs`.

use regex::{Regex, RegexBuilder};
use std::fs;
use std::path::Path;

/// What the Explorer, quick open and the search leave out: what other programs keep in a project for themselves, and what Hex does.
pub const USUAL_FILES_EXCLUDE: &[&str] = &[
    "**/.git",
    "**/.svn",
    "**/.hg",
    "**/CVS",
    "**/.DS_Store",
    "**/Thumbs.db",
    "**/.vs",
    "**/.hex",
];

/// Default `search.exclude` globs matching C# `HexSettings.UsualSearchExclude`.
pub const USUAL_SEARCH_EXCLUDE: &[&str] = &[
    "**/node_modules",
    "**/bin",
    "**/obj",
    "**/venv",
    "**/.venv",
    "**/__pycache__",
    "**/target",
    "**/dist",
    "**/.terraform",
    "**/.gradle",
    "**/.tox",
    "**/.pytest_cache",
    "**/Build History",
];

/// A single compiled glob pattern from `files.exclude`, `search.exclude`, include/exclude boxes,
/// or a `.gitignore` file.
#[derive(Clone, Debug)]
pub struct Glob {
    parts: Vec<String>,
    ignore_parts: Option<Vec<Option<Regex>>>,
    folder_only: bool,
    anchored: bool,
}

impl Glob {
    /// Whether this pattern ended with `/` and only matches directories.
    pub fn folder_only(&self) -> bool {
        self.folder_only
    }

    /// Whether this pattern is anchored to the root rather than matching a basename at any depth.
    pub fn anchored(&self) -> bool {
        self.anchored
    }

    /// Parses a VS Code / Hex exclude or scope glob, expanding `{a,b}` brace groups.
    /// Returns an empty vector for empty or root-only patterns.
    pub fn parse(pattern: &str) -> Vec<Self> {
        let normalized = pattern.trim().replace('\\', "/");
        let mut out = Vec::new();
        let mut expanded = Vec::new();
        expand_braces(&normalized, 0, &mut expanded);

        for mut written in expanded {
            let folder_only = written.ends_with('/');
            while written.ends_with('/') {
                written.pop();
            }
            if let Some(rest) = written.strip_prefix("./") {
                written = rest.to_owned();
            }
            let leading = written.starts_with('/');
            let trimmed = written.trim_start_matches('/');
            if trimmed.is_empty() {
                continue;
            }
            let anchored = leading || trimmed.contains('/');
            let parts: Vec<String> = trimmed
                .split('/')
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect();
            if parts.is_empty() {
                continue;
            }
            out.push(Self {
                parts,
                ignore_parts: None,
                folder_only,
                anchored,
            });
        }
        out
    }

    /// Parses many glob patterns into one flat list.
    pub fn parse_all<I, S>(patterns: I) -> Vec<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut out = Vec::new();
        for pat in patterns {
            out.extend(Self::parse(pat.as_ref()));
        }
        out
    }

    /// Parses a single `.gitignore` rule (already stripped of a leading `!` negation flag).
    /// Braces and leading spaces are literal; backslash escapes the next character.
    pub fn parse_ignore(raw: &str, ignore_case: bool) -> Option<Self> {
        let bytes = raw.as_bytes();
        let mut end = bytes.len();
        while end > 0 && bytes[end - 1] == b' ' {
            let mut esc = end as isize - 2;
            while esc >= 0 && bytes[esc as usize] == b'\\' {
                esc -= 1;
            }
            if ((end as isize - 2) - esc) % 2 != 0 {
                break;
            }
            end -= 1;
        }
        let pattern = &raw[..end];
        let folder_only = pattern.ends_with('/');
        let leading = pattern.starts_with('/');
        let start = usize::from(leading);
        let stop = pattern.len().checked_sub(usize::from(folder_only))?;
        if stop <= start {
            return None;
        }
        let body = &pattern[start..stop];
        let parts: Vec<String> = body.split('/').map(str::to_owned).collect();
        if parts.iter().any(|p| p.is_empty()) {
            return None;
        }

        let mut matchers = Vec::with_capacity(parts.len());
        for part in &parts {
            if part == "**" {
                matchers.push(None);
                continue;
            }
            let expr = ignore_expression(part)?;
            let regex = RegexBuilder::new(&expr)
                .case_insensitive(ignore_case)
                .dot_matches_new_line(true)
                .size_limit(256 * 1024)
                .build()
                .ok()?;
            matchers.push(Some(regex));
        }

        let anchored = leading || parts.len() > 1;
        Some(Self {
            parts,
            ignore_parts: Some(matchers),
            folder_only,
            anchored,
        })
    }

    /// Matches a forward-slash relative path inside the root folder.
    pub fn matches(&self, relative: &str, is_folder: bool) -> bool {
        if self.folder_only && !is_folder {
            return false;
        }
        if !self.anchored {
            let name = match relative.rfind('/') {
                Some(idx) => &relative[idx + 1..],
                None => relative,
            };
            return self.part_matches(0, name);
        }
        let split: Vec<&str> = relative.split('/').filter(|s| !s.is_empty()).collect();
        self.matches_parts(&split)
    }

    /// Matches against pre-split path components to avoid repeated splitting across glob lists.
    pub fn matches_with_split<'a>(
        &self,
        relative: &'a str,
        is_folder: bool,
        split: &mut Option<Vec<&'a str>>,
    ) -> bool {
        if self.folder_only && !is_folder {
            return false;
        }
        if !self.anchored {
            let name = match relative.rfind('/') {
                Some(idx) => &relative[idx + 1..],
                None => relative,
            };
            return self.part_matches(0, name);
        }
        let parts =
            split.get_or_insert_with(|| relative.split('/').filter(|s| !s.is_empty()).collect());
        self.matches_parts(parts)
    }

    fn matches_parts(&self, path: &[&str]) -> bool {
        let mut at = 0usize;
        let mut on = 0usize;
        let mut star: Option<usize> = None;
        let mut consumed = 0usize;

        while at < self.parts.len() || on < path.len() {
            if at < self.parts.len() && self.parts[at] == "**" {
                if at == self.parts.len() - 1 {
                    return self.ignore_parts.is_none() || on < path.len();
                }
                star = Some(at);
                at += 1;
                consumed = on;
            } else if at < self.parts.len() && on < path.len() && self.part_matches(at, path[on]) {
                at += 1;
                on += 1;
            } else if let Some(s) = star
                && consumed < path.len()
            {
                at = s + 1;
                consumed += 1;
                on = consumed;
            } else {
                return false;
            }
        }
        true
    }

    fn part_matches(&self, idx: usize, part: &str) -> bool {
        match &self.ignore_parts {
            None => wild_match(&self.parts[idx], part),
            Some(list) => list[idx].as_ref().is_none_or(|re| re.is_match(part)),
        }
    }
}

/// Workspace exclude policy combining `files.exclude`, `search.exclude`, and `.gitignore` usage.
#[derive(Clone, Debug)]
pub struct Excludes {
    hidden: Vec<Glob>,
    skipped: Vec<Glob>,
    use_ignore_files: bool,
    /// The pattern text `hidden` and `skipped` were compiled from, so two filters can be compared.
    source: (Vec<String>, Vec<String>),
}

/// Two filters are equal when they were built from the same patterns and ignore-file switch.
impl PartialEq for Excludes {
    fn eq(&self, other: &Self) -> bool {
        self.use_ignore_files == other.use_ignore_files && self.source == other.source
    }
}

impl Eq for Excludes {}

impl Default for Excludes {
    fn default() -> Self {
        Self::usual()
    }
}

impl Excludes {
    /// Builds an exclude filter from `files.exclude` and `search.exclude` pattern lists.
    pub fn new<I1, S1, I2, S2>(files: I1, search: I2, use_ignore_files: bool) -> Self
    where
        I1: IntoIterator<Item = S1>,
        S1: AsRef<str>,
        I2: IntoIterator<Item = S2>,
        S2: AsRef<str>,
    {
        let files: Vec<String> = files.into_iter().map(|p| p.as_ref().to_owned()).collect();
        let search: Vec<String> = search.into_iter().map(|p| p.as_ref().to_owned()).collect();
        let hidden = Glob::parse_all(&files);
        let mut skipped = hidden.clone();
        skipped.extend(Glob::parse_all(&search));
        Self {
            hidden,
            skipped,
            use_ignore_files,
            source: (files, search),
        }
    }

    /// Hex's default excludes (`USUAL_FILES_EXCLUDE`, `USUAL_SEARCH_EXCLUDE`, `.gitignore` on).
    pub fn usual() -> Self {
        Self::new(
            USUAL_FILES_EXCLUDE.iter().copied(),
            USUAL_SEARCH_EXCLUDE.iter().copied(),
            true,
        )
    }

    /// Whether workspace walks consult `.gitignore` files.
    pub fn use_ignore_files(&self) -> bool {
        self.use_ignore_files
    }

    /// Whether `files.exclude` hides this relative path from the explorer and searches.
    pub fn hidden(&self, relative: &str, is_folder: bool) -> bool {
        any_glob(&self.hidden, relative, is_folder)
    }

    /// Whether `files.exclude` or `search.exclude` skips this relative path during search walks.
    pub fn skipped(&self, relative: &str, is_folder: bool) -> bool {
        any_glob(&self.skipped, relative, is_folder)
    }

    /// Whether `relative` is or resides inside a skipped folder.
    pub fn in_skipped_folder(&self, relative: &str) -> bool {
        let mut from = 0usize;
        loop {
            let next = relative[from..].find('/').map(|i| from + i);
            let folder = match next {
                Some(idx) => &relative[..idx],
                None => relative,
            };
            if !folder.is_empty() && self.skipped(folder, true) {
                return true;
            }
            match next {
                Some(idx) => from = idx + 1,
                None => return false,
            }
        }
    }

    /// Forward-slash relative path inside `root` (`""` for `root` itself).
    pub fn relative(root: &Path, path: &Path) -> String {
        match path.strip_prefix(root) {
            Ok(rel) => {
                let s = rel.to_string_lossy().replace('\\', "/");
                if s == "." { String::new() } else { s }
            }
            Err(_) => {
                let full = path.to_string_lossy().replace('\\', "/");
                let base = root.to_string_lossy().replace('\\', "/");
                let base = base.trim_end_matches('/');
                if full.len() > base.len()
                    && full.as_bytes()[base.len()] == b'/'
                    && full[..base.len()].eq_ignore_ascii_case(base)
                {
                    full[base.len() + 1..].to_owned()
                } else {
                    full
                }
            }
        }
    }
}

/// Parsed `.gitignore` file anchored at a folder relative to the walk root.
#[derive(Clone, Debug)]
pub struct IgnoreFile {
    under: String,
    rules: Vec<(Glob, bool)>,
}

impl IgnoreFile {
    pub const FILE: &'static str = ".gitignore";

    /// Loads `<folder>/.gitignore`, returning `None` if absent, unreadable, or containing no rules.
    pub fn load_in(folder: &Path, under: &str) -> Option<Self> {
        let path = folder.join(Self::FILE);
        let text = fs::read_to_string(path).ok()?;
        let lines = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
        Self::from_lines(lines, under, cfg!(windows))
    }

    /// Parses `.gitignore` rules from lines.
    pub fn from_lines<'a>(
        lines: impl IntoIterator<Item = &'a str>,
        under: &str,
        ignore_case: bool,
    ) -> Option<Self> {
        let mut rules = Vec::new();
        for raw in lines {
            if raw.is_empty() || raw.starts_with('#') {
                continue;
            }
            let (negated, pat) = match raw.strip_prefix('!') {
                Some(rest) => (true, rest),
                None => (false, raw),
            };
            if let Some(glob) = Glob::parse_ignore(pat, ignore_case) {
                rules.push((glob, negated));
            }
        }
        (!rules.is_empty()).then(|| Self {
            under: under.to_owned(),
            rules,
        })
    }

    /// Evaluates this `.gitignore` for `relative`, returning `otherwise` if no rule matches.
    pub fn says(&self, relative: &str, is_folder: bool, otherwise: bool) -> bool {
        let inside = if self.under.is_empty() {
            relative
        } else {
            let prefix_len = self.under.len();
            if relative.len() <= prefix_len + 1
                || relative.as_bytes()[prefix_len] != b'/'
                || !relative[..prefix_len].eq_ignore_ascii_case(&self.under)
            {
                return otherwise;
            }
            &relative[prefix_len + 1..]
        };

        let mut ignored = otherwise;
        let mut split = None;
        for (glob, negated) in &self.rules {
            if glob.matches_with_split(inside, is_folder, &mut split) {
                ignored = !*negated;
            }
        }
        ignored
    }

    /// Evaluates a chain of `.gitignore` files from outermost to innermost.
    pub fn ignored(files: &[IgnoreFile], relative: &str, is_folder: bool) -> bool {
        let mut ignored = false;
        for file in files {
            ignored = file.says(relative, is_folder, ignored);
        }
        ignored
    }
}

/// Include/exclude glob filter corresponding to the two scope boxes under Hex's Search query.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    include: Vec<Glob>,
    exclude: Vec<Glob>,
}

impl Scope {
    /// Parses include and exclude glob boxes, returning `None` if both are empty.
    pub fn parse(include: &str, exclude: &str) -> Option<Self> {
        let inc = Glob::parse_all(Self::split(include));
        let exc = Glob::parse_all(Self::split(exclude));
        (!inc.is_empty() || !exc.is_empty()).then_some(Self {
            include: inc,
            exclude: exc,
        })
    }

    /// Splits a comma-separated glob list without splitting commas inside `{...}` braces.
    pub fn split(written: &str) -> Vec<&str> {
        let mut parts = Vec::new();
        let mut depth = 0usize;
        let mut from = 0usize;
        for (idx, ch) in written.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    let piece = written[from..idx].trim();
                    if !piece.is_empty() {
                        parts.push(piece);
                    }
                    from = idx + 1;
                }
                _ => {}
            }
        }
        let tail = written[from..].trim();
        if !tail.is_empty() {
            parts.push(tail);
        }
        parts
    }

    /// Returns whether `inside` (or optional multi-root `named`, e.g. `"app/src/main.rs"`)
    /// passes both the include and exclude glob sets.
    pub fn keeps(&self, inside: &str, named: Option<&str>) -> bool {
        if !self.include.is_empty()
            && !covers(&self.include, inside)
            && !named.is_some_and(|n| covers(&self.include, n))
        {
            return false;
        }
        !covers(&self.exclude, inside) && !named.is_some_and(|n| covers(&self.exclude, n))
    }
}

fn any_glob(globs: &[Glob], relative: &str, is_folder: bool) -> bool {
    let mut split = None;
    globs
        .iter()
        .any(|g| g.matches_with_split(relative, is_folder, &mut split))
}

fn covers(globs: &[Glob], relative: &str) -> bool {
    if globs.is_empty() {
        return false;
    }
    if any_glob(globs, relative, false) {
        return true;
    }
    let mut from = 0usize;
    while let Some(rel_idx) = relative[from..].find('/') {
        let slash = from + rel_idx;
        if slash > 0 && any_glob(globs, &relative[..slash], true) {
            return true;
        }
        from = slash + 1;
    }
    false
}

/// Case-insensitive wildcard match (`*` = any run, `?` = one char) matching C# `HexGlob.Wild`.
fn wild_match(pattern: &str, name: &str) -> bool {
    // Nearly every name is ASCII, and a walk asks this about a hundred times for each file.
    if pattern.is_ascii() && name.is_ascii() {
        let (p, n) = (pattern.as_bytes(), name.as_bytes());
        return wild(p, n, (&b'*', &b'?'), u8::eq_ignore_ascii_case);
    }
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let n: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    wild(&p, &n, (&'*', &'?'), char::eq)
}

fn wild<T: PartialEq>(p: &[T], n: &[T], (run, one): (&T, &T), same: fn(&T, &T) -> bool) -> bool {
    let (mut pi, mut ni) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut resume = 0usize;

    while ni < n.len() {
        if pi < p.len() && (p[pi] == *one || same(&p[pi], &n[ni])) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == *run {
            star = Some(pi);
            pi += 1;
            resume = ni;
        } else if let Some(s) = star {
            pi = s + 1;
            resume += 1;
            ni = resume;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == *run {
        pi += 1;
    }
    pi == p.len()
}

/// Expands `{a,b}` brace groups recursively, capped at 128 expansions to prevent pathological input.
fn expand_braces(pattern: &str, depth: usize, out: &mut Vec<String>) {
    const MAX_EXPANSIONS: usize = 128;
    if out.len() >= MAX_EXPANSIONS || depth > 8 {
        out.push(pattern.to_owned());
        return;
    }
    let Some(open) = pattern.find('{') else {
        out.push(pattern.to_owned());
        return;
    };
    let Some(rel_close) = pattern[open + 1..].find('}') else {
        out.push(pattern.to_owned());
        return;
    };
    let close = open + 1 + rel_close;
    let prefix = &pattern[..open];
    let suffix = &pattern[close + 1..];
    for choice in pattern[open + 1..close].split(',') {
        if out.len() >= MAX_EXPANSIONS {
            break;
        }
        let mut next = String::with_capacity(prefix.len() + choice.len() + suffix.len());
        next.push_str(prefix);
        next.push_str(choice);
        next.push_str(suffix);
        expand_braces(&next, depth + 1, out);
    }
}

fn ignore_expression(pattern: &str) -> Option<String> {
    let mut expr = String::from(r"\A");
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                expr.push_str(".*");
                while i + 1 < chars.len() && chars[i + 1] == '*' {
                    i += 1;
                }
            }
            '?' => expr.push('.'),
            '[' => {
                i = append_ignore_class(&mut expr, &chars, i)?;
            }
            '\\' => {
                i += 1;
                if i == chars.len() {
                    return None;
                }
                push_regex_escaped(&mut expr, chars[i]);
            }
            c => push_regex_escaped(&mut expr, c),
        }
        i += 1;
    }
    expr.push_str(r"\z");
    Some(expr)
}

fn append_ignore_class(expr: &mut String, chars: &[char], open: usize) -> Option<usize> {
    expr.push('[');
    let mut i = open + 1;
    let mut first = i;
    if i < chars.len() && matches!(chars[i], '!' | '^') {
        expr.push('^');
        i += 1;
        first = i;
    }
    while i < chars.len() {
        let mut c = chars[i];
        if c == ']' && i > first {
            expr.push(']');
            return Some(i);
        }
        if c == '[' && i + 1 < chars.len() && chars[i + 1] == ':' {
            let mut close = i + 2;
            while close + 1 < chars.len() && !(chars[close] == ':' && chars[close + 1] == ']') {
                close += 1;
            }
            if close + 1 >= chars.len() {
                return None;
            }
            let name: String = chars[i + 2..close].iter().collect();
            let range = ignore_posix_class(&name)?;
            expr.push_str(range);
            i = close + 2;
            continue;
        }
        let literal = c == '\\';
        if literal {
            i += 1;
            if i == chars.len() {
                return None;
            }
            c = chars[i];
        }
        if matches!(c, '\\' | '[' | ']' | '^') || (literal && c == '-') {
            expr.push('\\');
        }
        expr.push(c);
        i += 1;
    }
    None
}

fn ignore_posix_class(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "alnum" => "A-Za-z0-9",
        "alpha" => "A-Za-z",
        "blank" => " \\t",
        "cntrl" => r"\x00-\x1f\x7f",
        "digit" => "0-9",
        "graph" => r"\x21-\x7e",
        "lower" => "a-z",
        "print" => r"\x20-\x7e",
        "punct" => r"\x21-\x2f\x3a-\x40\x5b-\x60\x7b-\x7e",
        "space" => r"\x09-\x0d ",
        "upper" => "A-Z",
        "xdigit" => "A-Fa-f0-9",
        _ => return None,
    })
}

fn push_regex_escaped(out: &mut String, ch: char) {
    if matches!(
        ch,
        '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
    ) {
        out.push('\\');
    }
    out.push(ch);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_match_names_in_any_case_and_script() {
        for (pattern, name, fits) in [
            ("target", "Target", true),
            ("target", "targets", false),
            ("*.log", "BUILD.LOG", true),
            ("*.log", ".log", true),
            ("*.log", "log", false),
            ("a*b*c", "a-b-b-c", true),
            ("a*b*c", "a-b-b-d", false),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("**", "", true),
            ("", "", true),
            ("", "a", false),
            // One of the two is not ASCII.
            ("\u{c4}*", "\u{e4}pfel", true),
            ("?pfel", "\u{e4}pfel", true),
            ("*.txt", "\u{e4}.TXT", true),
            ("k", "\u{212a}", true),
            ("\u{e4}", "a", false),
        ] {
            assert_eq!(wild_match(pattern, name), fits, "{pattern} {name}");
        }
    }
}
