//! "Errors that teach" (`N2`): offline, plain-English explanations for the errors people hit most
//! in Python, C and C++, C#, Rust and HIDL, with a fix that can be applied where the fix is
//! certain enough to offer. No network, no model, one table.
//!
//! The raw message always stays available; [`ExplainPrefs`] turns the explanations off, or shows
//! the raw message first, for people who prefer the compiler's own words.

use std::path::Path;

/// The languages with rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Python,
    C,
    CSharp,
    Rust,
    Hidl,
}

impl Lang {
    #[must_use]
    pub fn of_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        let is = |wanted: &str| extension.eq_ignore_ascii_case(wanted);
        if is("py") || is("pyw") {
            Some(Self::Python)
        } else if ["c", "h", "cpp", "hpp", "cc", "cxx"].iter().any(|e| is(e)) {
            Some(Self::C)
        } else if is("cs") {
            Some(Self::CSharp)
        } else if is("rs") {
            Some(Self::Rust)
        } else if is("hor") {
            Some(Self::Hidl)
        } else {
            None
        }
    }
}

/// An error as a compiler or interpreter reported it.
#[derive(Debug, Clone, Copy)]
pub struct Problem<'a> {
    pub message: &'a str,
    /// The diagnostic code (`CS0029`, `E0502`), when there is one.
    pub code: Option<&'a str>,
    /// 0-based line.
    pub line: usize,
}

/// A one-line edit: the bytes `start..end` of `line` become `insert`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub label: String,
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub insert: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    /// One sentence in plain English.
    pub plain: String,
    pub fix: Option<Fix>,
}

/// The pro's switches, kept in the data folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExplainPrefs {
    pub enabled: bool,
    pub raw_first: bool,
}

impl Default for ExplainPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            raw_first: false,
        }
    }
}

const PREFS_FILE: &str = "explain.txt";

impl ExplainPrefs {
    #[must_use]
    pub fn load(data_dir: &Path) -> Self {
        let text = std::fs::read_to_string(data_dir.join(PREFS_FILE)).unwrap_or_default();
        Self {
            enabled: !text.lines().any(|l| l.trim() == "off"),
            raw_first: text.lines().any(|l| l.trim() == "raw_first"),
        }
    }

    /// # Errors
    /// When the data folder cannot be written.
    pub fn save(self, data_dir: &Path) -> std::io::Result<()> {
        let mut text = String::new();
        if !self.enabled {
            text.push_str("off\n");
        }
        if self.raw_first {
            text.push_str("raw_first\n");
        }
        std::fs::create_dir_all(data_dir)?;
        std::fs::write(data_dir.join(PREFS_FILE), text)
    }
}

/// How a rule's fix is worked out.
#[derive(Debug, Clone, Copy)]
enum Mend {
    None,
    /// The first quoted name is a misspelling of a name used in the file.
    DidYouMean,
    /// Put this at the end of the line's code.
    Append(&'static str),
    /// The same, on the line above the reported one (compilers report a missing `;` late).
    AppendAbove(&'static str),
    /// Replace the first `from` of the line by `to`.
    Swap(&'static str, &'static str),
    /// Indent one step more.
    Indent,
    /// Give the line the indentation of the line above.
    Align,
    /// Add `mut` after the `let` that declares the first quoted name.
    AddMut,
    /// Add an import of the first quoted name at the top, when it is a well-known module.
    Import,
}

struct Rule {
    lang: Lang,
    /// The diagnostic code, matched against the problem's code or the message.
    code: &'static str,
    /// Every one of these has to be in the message.
    has: &'static [&'static str],
    /// `{0}` and `{1}` are the message's first and second quoted names.
    plain: &'static str,
    mend: Mend,
}

const fn rule(
    lang: Lang,
    code: &'static str,
    has: &'static [&'static str],
    plain: &'static str,
    mend: Mend,
) -> Rule {
    Rule {
        lang,
        code,
        has,
        plain,
        mend,
    }
}

use Lang::{C, CSharp, Hidl, Python, Rust};
use Mend::{AddMut, Align, Append, AppendAbove, DidYouMean, Import, Indent, Swap};

/// More specific rules come before general ones: the first that matches is used.
static RULES: &[Rule] = &[
    // ----- Python -----------------------------------------------------------------------------
    // A traceback says `NameError: name 'x' is not defined`, a language server `"x" is not
    // defined`.
    rule(
        Python,
        "",
        &["is not defined"],
        "Python does not know the name '{0}': it is misspelled, or used before it is given a value.",
        DidYouMean,
    ),
    rule(
        Python,
        "",
        &["UnboundLocalError"],
        "'{0}' is assigned inside this function, so Python treats it as local and it has no value yet here.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["expected ':'"],
        "A line that opens a block (if, for, while, def, class) has to end with a colon.",
        Append(":"),
    ),
    rule(
        Python,
        "",
        &["expected an indented block"],
        "The line above opens a block, so this line has to be indented further.",
        Indent,
    ),
    rule(
        Python,
        "",
        &["unexpected indent"],
        "This line is indented more than the lines around it, with nothing opening a block.",
        Align,
    ),
    rule(
        Python,
        "",
        &["unindent does not match"],
        "This line's indentation does not line up with any block above it.",
        Align,
    ),
    rule(
        Python,
        "",
        &["inconsistent use of tabs and spaces"],
        "Tabs and spaces are mixed in the indentation; use only spaces.",
        Align,
    ),
    rule(
        Python,
        "",
        &["Maybe you meant '=='"],
        "A condition compares with ==; a single = gives a value.",
        Swap("=", "=="),
    ),
    rule(
        Python,
        "",
        &["Missing parentheses in call to 'print'"],
        "print is a function: its value goes in parentheses.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["was never closed"],
        "A '{0}' is opened and never closed.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["unmatched ')'"],
        "There is a closing parenthesis with no opening one.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["unterminated string literal"],
        "A string is missing its closing quote.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["EOL while scanning string literal"],
        "A string is missing its closing quote.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["unexpected EOF"],
        "The file ends while a bracket or block is still open.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["ModuleNotFoundError"],
        "The package '{0}' is not installed for the Python that runs this file (pip install it).",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["ImportError", "cannot import name"],
        "The module '{1}' has nothing called '{0}'; check the spelling.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["AttributeError", "object has no attribute"],
        "A value of type '{0}' has no '{1}'.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["TypeError", "can only concatenate str"],
        "Text can only be joined with text: wrap the other value in str().",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["TypeError", "unsupported operand type"],
        "These two kinds of value cannot be combined with that operator; convert one of them.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["TypeError", "missing", "required positional argument"],
        "The function needs more values than the call gives it.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["TypeError", "positional argument", "given"],
        "The call gives the function more values than it takes.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["TypeError", "object is not callable"],
        "Parentheses are used on a '{0}', which is not a function.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["TypeError", "object is not subscriptable"],
        "Square brackets are used on a '{0}', which has no items.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["TypeError", "object is not iterable"],
        "A loop needs a collection, and a '{0}' is a single value.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["IndexError"],
        "The position asked for is past the end of the list; positions start at 0.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["KeyError"],
        "The dictionary has no entry for that key; use .get() if it may be missing.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["ValueError", "invalid literal for int"],
        "The text is not a whole number, so int() cannot read it.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["ZeroDivisionError"],
        "Something was divided by zero; check the divisor first.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["RecursionError"],
        "A function keeps calling itself and never stops; it needs a case that returns.",
        Mend::None,
    ),
    rule(
        Python,
        "",
        &["FileNotFoundError"],
        "There is no file at that path, seen from the folder the program runs in.",
        Mend::None,
    ),
    // ----- C and C++ --------------------------------------------------------------------------
    rule(
        C,
        "",
        &["expected ';' after"],
        "A statement is missing its semicolon.",
        Append(";"),
    ),
    rule(
        C,
        "",
        &["expected ';' before"],
        "The statement before this line is missing its semicolon.",
        AppendAbove(";"),
    ),
    rule(
        C,
        "C2143",
        &["missing ';' before"],
        "The statement before this line is missing its semicolon.",
        AppendAbove(";"),
    ),
    rule(
        C,
        "",
        &["expected '}'"],
        "A '{{' is never closed.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["expected ')'"],
        "A parenthesis is never closed.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["use of undeclared identifier"],
        "'{0}' was never declared, or is spelled differently where it was.",
        DidYouMean,
    ),
    rule(
        C,
        "",
        &["undeclared (first use"],
        "'{0}' was never declared, or is spelled differently where it was.",
        DidYouMean,
    ),
    rule(
        C,
        "C2065",
        &["undeclared identifier"],
        "'{0}' was never declared, or is spelled differently where it was.",
        DidYouMean,
    ),
    rule(
        C,
        "",
        &["implicit declaration of function"],
        "'{0}' is called before it is declared; include its header or declare it above.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["call to undeclared function"],
        "'{0}' is called before it is declared; include its header or declare it above.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["undefined reference to"],
        "'{0}' is declared but no compiled file defines it.",
        Mend::None,
    ),
    rule(
        C,
        "LNK2019",
        &["unresolved external symbol"],
        "A function is declared but no compiled file defines it.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["file not found"],
        "The header '{0}' is not where the compiler looks.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["No such file or directory"],
        "A header or file named in the code does not exist there.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["incompatible pointer"],
        "A pointer to one type is used where a pointer to another is needed.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["incompatible integer to pointer"],
        "A number is used where an address is needed; did you mean &?",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["format specifies type"],
        "The printf format does not match the value's type.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["expects argument of type"],
        "The printf or scanf format does not match the value's type.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["too few arguments"],
        "The function needs more values than the call gives it.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["too many arguments"],
        "The call gives the function more values than it takes.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["redefinition of"],
        "'{0}' is declared twice in the same place.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["control reaches end of non-void function"],
        "A function that returns a value has a path with no return.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["non-void function does not return a value"],
        "A function that returns a value has a path with no return.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["assignment of read-only"],
        "The value was declared const, so it cannot be changed.",
        Mend::None,
    ),
    rule(
        C,
        "",
        &["Segmentation fault"],
        "The program touched memory that is not its own: a bad pointer or an index past the end.",
        Mend::None,
    ),
    // ----- C# ---------------------------------------------------------------------------------
    rule(
        CSharp,
        "CS1002",
        &[],
        "A statement is missing its semicolon.",
        Append(";"),
    ),
    rule(CSharp, "CS1513", &[], "A '{{' is never closed.", Mend::None),
    rule(
        CSharp,
        "CS1026",
        &[],
        "A parenthesis is never closed.",
        Append(")"),
    ),
    rule(
        CSharp,
        "CS0103",
        &[],
        "'{0}' was never declared here, or is spelled differently where it was.",
        DidYouMean,
    ),
    rule(
        CSharp,
        "CS0029",
        &[],
        "A '{0}' cannot be put into a '{1}' without converting it.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0266",
        &[],
        "Turning '{0}' into '{1}' can lose data, so it has to be written as a cast.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0165",
        &[],
        "'{0}' is read before every path has given it a value.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0117",
        &[],
        "'{0}' has no member called '{1}'.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS1061",
        &[],
        "'{0}' has no member called '{1}'; check the spelling or a missing using.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0246",
        &[],
        "The type '{0}' is unknown here: a using line or a package reference is missing.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0120",
        &[],
        "'{0}' belongs to an object; make one first, or mark the member static.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0122",
        &[],
        "'{0}' is private to its class.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0161",
        &[],
        "A method that returns a value has a path with no return.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS1501",
        &[],
        "No version of '{0}' takes that many values.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS1503",
        &[],
        "A value of the wrong type is passed to a method.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0019",
        &[],
        "The operator '{0}' does not work between these two types.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0136",
        &[],
        "'{0}' is already declared in an enclosing block.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS0128",
        &[],
        "'{0}' is declared twice.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS8602",
        &[],
        "This value may be null here; check it before using it.",
        Mend::None,
    ),
    rule(
        CSharp,
        "CS8600",
        &[],
        "A value that may be null is put where null is not expected.",
        Mend::None,
    ),
    rule(
        CSharp,
        "",
        &["NullReferenceException"],
        "Something that was null was used as an object.",
        Mend::None,
    ),
    rule(
        CSharp,
        "",
        &["IndexOutOfRangeException"],
        "The position asked for is past the end of the array; positions start at 0.",
        Mend::None,
    ),
    // ----- Rust -------------------------------------------------------------------------------
    rule(
        Rust,
        "E0425",
        &["cannot find"],
        "Nothing called '{0}' is in scope; check the spelling.",
        DidYouMean,
    ),
    rule(
        Rust,
        "E0384",
        &[],
        "'{0}' was declared without mut, so it cannot be given a second value.",
        AddMut,
    ),
    rule(
        Rust,
        "E0596",
        &[],
        "'{0}' has to be declared mut to be changed or borrowed mutably.",
        AddMut,
    ),
    rule(
        Rust,
        "E0382",
        &[],
        "'{0}' was moved somewhere else and cannot be used afterwards; borrow it with & or clone it.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0502",
        &[],
        "'{0}' is borrowed for reading and for changing at the same time; finish with one first.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0499",
        &[],
        "'{0}' is mutably borrowed twice at once; finish with the first borrow before the second.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0505",
        &[],
        "'{0}' is moved while a borrow of it is still in use.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0506",
        &[],
        "'{0}' is changed while something still borrows it.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0597",
        &[],
        "'{0}' is dropped while something still refers to it; let it live longer.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0515",
        &[],
        "A reference to a local value cannot be returned; return the value itself.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0507",
        &[],
        "A value cannot be moved out of a borrow; clone it or take a reference.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0106",
        &[],
        "A returned reference has to say which input it borrows from (a lifetime).",
        Mend::None,
    ),
    rule(
        Rust,
        "E0308",
        &[],
        "The value here is not of the type that is expected.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0277",
        &[],
        "The type does not have an ability (trait) this use needs.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0599",
        &[],
        "The type has no method called '{0}', or the trait that adds it is not imported.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0433",
        &[],
        "'{0}' is unknown here; a use line may be missing.",
        Import,
    ),
    rule(
        Rust,
        "E0412",
        &[],
        "There is no type called '{0}' in scope.",
        DidYouMean,
    ),
    rule(
        Rust,
        "E0432",
        &[],
        "The use line names '{0}', which does not exist.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0061",
        &[],
        "The call gives a different number of values than the function takes.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0004",
        &[],
        "The match does not cover every case.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0023",
        &[],
        "The pattern has the wrong number of parts.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0369",
        &[],
        "That operator does not work on these types.",
        Mend::None,
    ),
    rule(
        Rust,
        "E0614",
        &[],
        "Only references can be dereferenced with *.",
        Mend::None,
    ),
    rule(
        Rust,
        "",
        &["expected `;`"],
        "A statement is missing its semicolon.",
        Append(";"),
    ),
    // ----- HIDL -------------------------------------------------------------------------------
    rule(
        Hidl,
        "T004",
        &["mut"],
        "'{0}' was declared with let, so it cannot change; declare it with let mut.",
        AddMut,
    ),
    rule(
        Hidl,
        "T004",
        &[],
        "The value here is not of the type the annotation asks for.",
        Mend::None,
    ),
    rule(
        Hidl,
        "T010",
        &[],
        "The type checker cannot match this value with how it is used.",
        Mend::None,
    ),
    rule(
        Hidl,
        "C003",
        &[],
        "'{0}' cannot be used this way here; the compiler rejects it before the program runs.",
        Mend::None,
    ),
    rule(
        Hidl,
        "",
        &["is not defined"],
        "Nothing called '{0}' is defined here; check the spelling.",
        DidYouMean,
    ),
    rule(
        Hidl,
        "",
        &["expected ';'"],
        "A statement is missing its semicolon.",
        AppendAbove(";"),
    ),
    rule(
        Hidl,
        "",
        &["expected '}'"],
        "A '{{' is never closed.",
        Mend::None,
    ),
    rule(
        Hidl,
        "",
        &["expected ')'"],
        "A parenthesis is never closed.",
        Append(")"),
    ),
    rule(
        Hidl,
        "",
        &["unterminated string"],
        "A string is missing its closing quote.",
        Mend::None,
    ),
    rule(
        Hidl,
        "",
        &["index", "out of"],
        "The position asked for is past the end of the list; positions start at 0.",
        Mend::None,
    ),
    rule(
        Hidl,
        "",
        &["cannot assign"],
        "That name cannot be given a new value; declare it with let mut.",
        Mend::None,
    ),
    rule(
        Hidl,
        "",
        &["immutable"],
        "'{0}' cannot change; declare it with let mut.",
        AddMut,
    ),
];

/// Explains `problem` with the rules of `lang`. `lines` is the file as it is now, used to build
/// the fix; `None` when no rule knows the message.
#[must_use]
pub fn explain<S: AsRef<str>>(
    lang: Lang,
    problem: Problem<'_>,
    lines: &[S],
) -> Option<Explanation> {
    let rule = RULES.iter().find(|rule| {
        rule.lang == lang && matches_code(rule, &problem) && {
            rule.has.iter().all(|part| problem.message.contains(part))
        }
    })?;
    let names = quoted(problem.message);
    let fix = mend(rule.mend, lang, &names, problem.line, lines);
    let mut plain = fill(rule.plain, &names);
    if let (Mend::DidYouMean, Some(fix)) = (rule.mend, &fix) {
        plain.push_str(&format!(" Did you mean '{}'?", fix.insert));
    }
    Some(Explanation { plain, fix })
}

fn matches_code(rule: &Rule, problem: &Problem<'_>) -> bool {
    // A rule with a code and no text needs the code; with both, the text is enough, since some
    // tools leave the code out.
    rule.code.is_empty()
        || problem.code == Some(rule.code)
        || problem.message.contains(rule.code)
        || !rule.has.is_empty() && problem.code.is_none()
}

/// The first two names the message puts in quotes (`'x'`, `` `x` ``, `"x"`, `‘x’`).
fn quoted(message: &str) -> [&str; 2] {
    let mut names = [""; 2];
    let mut found = 0;
    let mut rest = message;
    while found < 2 {
        let Some((at, open)) = rest
            .char_indices()
            .find(|&(_, c)| matches!(c, '\'' | '`' | '"' | '\u{2018}'))
        else {
            break;
        };
        // An apostrophe inside a word ("can't") opens nothing.
        let inside_word = open == '\''
            && rest[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let after = &rest[at + open.len_utf8()..];
        if inside_word {
            rest = after;
            continue;
        }
        let close = if open == '\u{2018}' { '\u{2019}' } else { open };
        let Some(end) = after.find(close) else {
            break;
        };
        names[found] = &after[..end];
        found += 1;
        rest = &after[end + close.len_utf8()..];
    }
    names
}

fn fill(template: &str, names: &[&str; 2]) -> String {
    let text = template
        .replace("{0}", if names[0].is_empty() { "?" } else { names[0] })
        .replace("{1}", if names[1].is_empty() { "?" } else { names[1] });
    text.replace("{{", "{")
}

fn mend<S: AsRef<str>>(
    mend: Mend,
    lang: Lang,
    names: &[&str; 2],
    line: usize,
    lines: &[S],
) -> Option<Fix> {
    let text = lines.get(line)?.as_ref();
    let indent = text.len() - text.trim_start().len();
    let at = |line: usize, start: usize, end: usize, insert: &str, label: String| {
        Some(Fix {
            label,
            line,
            start,
            end,
            insert: insert.to_owned(),
        })
    };
    match mend {
        Mend::None => None,
        Mend::DidYouMean => {
            let wrong = names[0];
            let start = find_word(text, wrong)?;
            let right = closest(wrong, lang, lines)?;
            at(
                line,
                start,
                start + wrong.len(),
                &right,
                format!("Change to '{right}'"),
            )
        }
        Mend::Append(what) => {
            let end = code_end(text, lang);
            (!text[..end].ends_with(what))
                .then_some(())
                .and_then(|()| at(line, end, end, what, format!("Add '{what}'")))
        }
        Mend::AppendAbove(what) => {
            let above = (0..line)
                .rev()
                .find(|&i| !lines[i].as_ref().trim().is_empty())?;
            let text = lines[above].as_ref();
            let end = code_end(text, lang);
            (!text[..end].ends_with(what))
                .then_some(())
                .and_then(|()| at(above, end, end, what, format!("Add '{what}'")))
        }
        Mend::Swap(from, to) => {
            // Only a lone `=`: not part of `==`, `<=`, `+=` and the like.
            let bytes = text.as_bytes();
            let start = text.match_indices(from).map(|(i, _)| i).find(|&i| {
                let before = i.checked_sub(1).map(|p| bytes[p]);
                let after = bytes.get(i + from.len()).copied();
                !matches!(
                    before,
                    Some(b'=' | b'<' | b'>' | b'!' | b'+' | b'-' | b'*' | b'/')
                ) && after != Some(b'=')
            })?;
            at(line, start, start + from.len(), to, format!("Use '{to}'"))
        }
        Mend::Indent => at(line, 0, 0, "    ", "Indent this line".to_owned()),
        Mend::Align => {
            let above = (0..line)
                .rev()
                .map(|i| lines[i].as_ref())
                .find(|l| !l.trim().is_empty())?;
            let width = above.len() - above.trim_start().len();
            let mut wanted = above[..width].replace('\t', "    ");
            if above.trim_end().ends_with(':') {
                wanted.push_str("    ");
            }
            (wanted != text[..indent]).then_some(())?;
            at(line, 0, indent, &wanted, "Line it up".to_owned())
        }
        Mend::AddMut => {
            let name = names[0];
            let declared = (0..=line).rev().find_map(|i| {
                let text = lines[i].as_ref();
                let lead = text.len() - text.trim_start().len();
                let rest = text[lead..].strip_prefix("let ")?;
                let found = rest.trim_start();
                (found.starts_with(name)
                    && !found[name.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))
                .then_some((i, lead + "let ".len()))
            })?;
            (!name.is_empty()).then_some(())?;
            at(
                declared.0,
                declared.1,
                declared.1,
                "mut ",
                "Add 'mut'".to_owned(),
            )
        }
        Mend::Import => {
            let path = match names[0] {
                "HashMap" => "std::collections::HashMap",
                "HashSet" => "std::collections::HashSet",
                "BTreeMap" => "std::collections::BTreeMap",
                "VecDeque" => "std::collections::VecDeque",
                "Path" => "std::path::Path",
                "PathBuf" => "std::path::PathBuf",
                "Arc" => "std::sync::Arc",
                "Mutex" => "std::sync::Mutex",
                "Rc" => "std::rc::Rc",
                "RefCell" => "std::cell::RefCell",
                _ => return None,
            };
            // Above the first line that is not a comment or an attribute of the file.
            let first = lines
                .iter()
                .position(|l| {
                    let l = l.as_ref().trim_start();
                    !(l.starts_with("//") || l.starts_with("#!"))
                })
                .unwrap_or(0);
            at(
                first,
                0,
                0,
                &format!("use {path};\n"),
                format!("Add use {path}"),
            )
        }
    }
}

/// Where the code of a line ends: before its comment and the blanks in front of it.
fn code_end(text: &str, lang: Lang) -> usize {
    let marker = if lang == Python { "#" } else { "//" };
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        match quote {
            Some(open) => {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == open {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' && lang == Python => quote = Some(c),
            None if text[index..].starts_with(marker) => {
                return text[..index].trim_end().len();
            }
            None => {}
        }
    }
    text.trim_end().len()
}

/// The byte where `word` stands alone in `text`.
fn find_word(text: &str, word: &str) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).map(|(i, _)| i).find(|&i| {
        !text[..i].chars().next_back().is_some_and(is_word)
            && !text[i + word.len()..].chars().next().is_some_and(is_word)
    })
}

const fn builtins(lang: Lang) -> &'static [&'static str] {
    match lang {
        Python => &[
            "print",
            "len",
            "range",
            "input",
            "int",
            "float",
            "str",
            "list",
            "dict",
            "set",
            "True",
            "False",
            "None",
            "open",
            "sum",
            "min",
            "max",
            "sorted",
            "enumerate",
        ],
        C => &[
            "printf", "scanf", "malloc", "free", "strlen", "memcpy", "sizeof", "return", "NULL",
        ],
        CSharp => &["Console", "WriteLine", "ReadLine", "string", "List", "Math"],
        Rust => &[
            "println", "String", "Vec", "Some", "None", "Ok", "Err", "Option", "Result",
        ],
        Hidl => &["print", "len", "range", "push", "true", "false", "null"],
    }
}

/// The name in the file (or a builtin) closest to `wrong`: at most two letters away, and no more
/// than a third of the word.
fn closest<S: AsRef<str>>(wrong: &str, lang: Lang, lines: &[S]) -> Option<String> {
    let length = wrong.chars().count();
    if length < 2 {
        return None;
    }
    let most = (length / 3).clamp(1, 2);
    let mut best: Option<(usize, &str)> = None;
    let consider = |candidate: &'_ str| -> Option<usize> {
        if candidate == wrong || candidate.chars().count().abs_diff(length) > most {
            return None;
        }
        let distance = distance(wrong, candidate);
        (distance <= most).then_some(distance)
    };
    let names = lines.iter().flat_map(|line| {
        line.as_ref()
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.starts_with(|c: char| c.is_ascii_digit()) && !w.is_empty())
    });
    for candidate in names.chain(builtins(lang).iter().copied()) {
        if let Some(distance) = consider(candidate)
            && best.is_none_or(|(d, _)| distance < d)
        {
            best = Some((distance, candidate));
        }
    }
    best.map(|(_, name)| name.to_owned())
}

/// Edit distance where swapping two neighbouring letters counts once.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut before = vec![0usize; b.len() + 1];
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut row = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        row[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            row[j] = (previous[j] + 1)
                .min(row[j - 1] + 1)
                .min(previous[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        std::mem::swap(&mut before, &mut previous);
        std::mem::swap(&mut previous, &mut row);
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(message: &str, line: usize) -> Problem<'_> {
        Problem {
            message,
            code: None,
            line,
        }
    }

    #[test]
    fn suggests_the_name_that_was_meant() {
        let lines = ["total = 0", "print(totl)"];
        let found = explain(
            Python,
            problem("NameError: name 'totl' is not defined", 1),
            &lines,
        )
        .expect("known");
        assert!(found.plain.ends_with("Did you mean 'total'?"));
        let fix = found.fix.expect("fix");
        assert_eq!((fix.start, fix.end, fix.insert.as_str()), (6, 10, "total"));
    }

    #[test]
    fn explains_a_name_a_language_server_does_not_know() {
        let lines = ["name = 'Ada'", "print(nmae)"];
        let found = explain(
            Python,
            Problem {
                message: "\"nmae\" is not defined",
                code: Some("reportUndefinedVariable"),
                line: 1,
            },
            &lines,
        )
        .expect("known");
        let fix = found.fix.expect("fix");
        assert_eq!((fix.start, fix.end, fix.insert.as_str()), (6, 10, "name"));
    }

    #[test]
    fn adds_a_semicolon_before_the_comment() {
        let lines = ["var x = 1 // one"];
        let found = explain(
            CSharp,
            Problem {
                message: "; expected",
                code: Some("CS1002"),
                line: 0,
            },
            &lines,
        )
        .expect("known");
        assert_eq!(found.fix.expect("fix").start, 9);
    }

    #[test]
    fn makes_a_rust_value_mutable() {
        let lines = ["let count = 0;", "count += 1;"];
        let found = explain(
            Rust,
            Problem {
                message: "cannot assign twice to immutable variable `count`",
                code: Some("E0384"),
                line: 1,
            },
            &lines,
        )
        .expect("known");
        let fix = found.fix.expect("fix");
        assert_eq!((fix.line, fix.start, fix.insert.as_str()), (0, 4, "mut "));
    }

    #[test]
    fn reads_quoted_names_and_skips_apostrophes() {
        assert_eq!(quoted("can't convert 'int' to `String`"), ["int", "String"]);
        assert_eq!(quoted("nothing quoted"), ["", ""]);
    }

    #[test]
    fn has_rules_for_more_than_sixty_errors_and_stays_quiet_otherwise() {
        assert!(RULES.len() >= 60);
        assert_eq!(explain(Python, problem("something odd", 0), &["x"]), None);
    }
}
