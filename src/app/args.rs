//! Command-line argument parsing for Hex IDE, following C# `DawnProgram` / `HexLaunch`.
//!
//! Any argument that is neither an option nor an option's value is a file or a folder, from
//! wherever Hex was started: `file:12` and `file:12:3` put the caret there (a drive's colon is no
//! line), `--goto` / `-g` is one more of them (the way `code -g` has it), `--open` takes `--line`
//! wherever it stands, and the first folder named on its own is the workspace unless `--folder`
//! says otherwise.

use std::path::{Path, PathBuf};

/// A file requested on the command line, with optional 1-based line and column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileArg {
    pub path: PathBuf,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchOptions {
    pub folder: Option<PathBuf>,
    pub files: Vec<FileArg>,
    pub window_size: Option<(u32, u32)>,
    pub ui_scale: Option<f32>,
    pub show_help: bool,
    pub show_version: bool,
    /// `--modules`: list the optional modules and leave, no window.
    pub show_modules: bool,
    /// `--diff <left> <right>`: a side-by-side comparison of two files opened as a tab.
    pub diff: Option<(PathBuf, PathBuf)>,
    /// `--window`, `--new-window` or `-n`: a window of its own rather than handing files to a running Hex.
    pub own_window: bool,
    /// `--fresh`: start clean, on the explorer, with no workspace, tabs, backups or last file of before.
    pub fresh: bool,
    /// `--view design|code|table`: the view the first file comes up in.
    pub view: Option<String>,
    /// `--face code|engine|agentic|terminal` (also `--face=engine`): the face asked for.
    pub face: Option<String>,
    /// `--mcp`: no window, but the tools of the Hex that runs, on stdin and stdout for the agent that started this.
    pub mcp: bool,
    /// `--no-ai`: this run without any of the agents.
    pub no_ai: bool,
    /// `--link` / `--link-port <n>`: Hex Link on for this run, and the port it listens on.
    pub link: bool,
    pub link_port: Option<u16>,
    /// `--workspace <folder>`: where layouts go when nobody says otherwise (not a folder to open).
    pub layouts_folder: Option<PathBuf>,
    /// `--cwd <folder>`: the folder the first terminal starts in.
    pub terminal_cwd: Option<PathBuf>,
    /// `--exit`: close once the checks are done (only meaningful with `--check` or `--selftest`).
    pub exit_after: bool,
    /// `--enable-module` / `--no-module` / `--disable-module`, in the order given.
    pub module_overrides: Vec<ModuleOverride>,
    /// What there is to say once the window is there, about something that went wrong before.
    pub notice: Option<String>,
}

/// One `--enable-module`, `--no-module` or `--disable-module` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleOverride {
    pub id: String,
    pub enable: bool,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            folder: None,
            files: Vec::new(),
            window_size: None,
            ui_scale: None,
            show_help: false,
            show_version: false,
            show_modules: false,
            diff: None,
            own_window: false,
            fresh: false,
            view: None,
            face: None,
            mcp: false,
            no_ai: false,
            link: false,
            link_port: None,
            layouts_folder: None,
            terminal_cwd: None,
            exit_after: false,
            module_overrides: Vec::new(),
            notice: None,
        }
    }
}

pub const HELP_TEXT: &str = "\
Hex, a code editor and the editor of the Horizon engine

USAGE:
  hex-ide [OPTIONS] [PATHS...]

Any path on its own is a file to open or a folder to open as the workspace, from wherever
Hex was started. Dropping files or a folder on the exe is the same as naming them.

PATHS:
  file[:line[:col]]       Open file (optionally at 1-based line and column)
  folder                  Open folder as workspace root (the first one named)

OPTIONS:
  --folder <DIR>          Open directory as workspace root
  --open <FILE>           Open file on startup
  -g, --goto <FILE:L:C>   Open file at line and column
  --line <N>              Line for the files of --open
  --diff <LEFT> <RIGHT>   Open a side-by-side comparison of two files
  -n, --window            A window of its own rather than the Hex that's running
  --fresh                 Start clean: no workspace, tabs, backups or last file of before
  --view <design|code|table>  Which view the first file comes up in
  --face <code|engine|agentic|terminal>   Which workspace to start in
  --cwd <DIR>             The folder the first terminal starts in
  --workspace <DIR>       Where layouts go when nobody says otherwise
  --size <WxH>            Window size (maximised otherwise)
  --scale <FACTOR>        How big the UI is drawn, 1 as it comes
  --no-ai                 This run without any of the agents
  --mcp                   Offer the tools of the running Hex to an agent (MCP on stdin and stdout)
  --link                  Hex Link on for this run
  --link-port <N>         The port Link listens on for this run
  --enable-module <ID[,...]>  Enable optional modules for this run
  --no-module <ID[,...]>  Disable optional modules for this run (alias: --disable-module)
  --modules               List the optional modules and exit
  -v, --version           Print version and exit
  -h, --help              Print this help and exit
";

/// The optional modules of C# Hex (`HexModuleId`), for `--modules`.
pub const MODULE_IDS: [&str; 8] = [
    "link", "local_ai", "agentic", "notebooks", "designer", "photos", "horizon", "graphics",
];

// The options that take the one argument after them and nothing else of ours.
const WITH_VALUE: &[&str] = &[
    "--open",
    "--workspace",
    "--size",
    "--scale",
    "--view",
    "--line",
    "--folder",
    "--goto",
    "-g",
    "--cwd",
    "--link-port",
    "--workspace-file",
    "--face",
    "--enable-module",
    "--no-module",
    "--disable-module",
    "--profile",
    "--photo",
];

// The options that take every argument after them up to the next option.
const WITH_VALUES: &[&str] = &["--check", "--selftest", "--console"];

/// Parse CLI arguments (excluding argv[0]) relative to `cwd`.
pub fn parse_args<I, S>(args: I, cwd: &Path) -> Result<LaunchOptions, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut opts = LaunchOptions::default();

    // `--line` belongs to every `--open`, wherever it stands in the line.
    let line_asked = value_after(&args, "--line")
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n > 0);

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        i += 1;
        let lower = arg.to_ascii_lowercase();
        match lower.as_str() {
            "-h" | "--help" | "-?" | "/?" | "/h" => {
                opts.show_help = true;
                return Ok(opts);
            }
            "-v" | "--version" => {
                opts.show_version = true;
                return Ok(opts);
            }
            "--modules" => {
                opts.show_modules = true;
                return Ok(opts);
            }
            "--window" | "--new-window" | "-n" => opts.own_window = true,
            "--fresh" => opts.fresh = true,
            "--mcp" => opts.mcp = true,
            "--no-ai" => opts.no_ai = true,
            "--link" => opts.link = true,
            "--exit" => opts.exit_after = true,
            "--folder" => {
                let value = take_value(&args, &mut i, arg)?;
                let resolved = resolve_path(cwd, &value);
                // A folder that is there is the workspace, one that isn't is left as it is, the
                // first folder named on its own stays.
                if resolved.is_dir() {
                    opts.folder = Some(resolved);
                }
            }
            "--workspace" => {
                let value = take_value(&args, &mut i, arg)?;
                opts.layouts_folder = Some(resolve_path(cwd, &value));
            }
            "--cwd" => {
                let value = take_value(&args, &mut i, arg)?;
                opts.terminal_cwd = Some(resolve_path(cwd, &value));
            }
            "--open" => {
                let value = take_value(&args, &mut i, arg)?;
                let path = resolve_path(cwd, value.trim_matches('"'));
                opts.files.push(FileArg {
                    path,
                    line: line_asked,
                    column: None,
                });
            }
            "-g" | "--goto" => {
                let value = take_value(&args, &mut i, arg)?;
                opts.files.push(parse_file_arg(&value, cwd));
            }
            "--line" => {
                // Its number was read up front for every --open, here it only steps over it.
                let _ = take_value(&args, &mut i, arg)?;
            }
            "--diff" => {
                let left = take_value(&args, &mut i, arg)?;
                let right = args
                    .get(i)
                    .filter(|v| !v.starts_with('-'))
                    .cloned()
                    .ok_or_else(|| "--diff needs two files: --diff <left> <right>".to_string())?;
                i += 1;
                opts.diff = Some((resolve_path(cwd, &left), resolve_path(cwd, &right)));
            }
            "--size" => {
                let value = take_value(&args, &mut i, arg)?;
                let parsed = parse_size(&value)
                    .ok_or_else(|| format!("invalid --size value (expected WxH): {value}"))?;
                opts.window_size = Some(parsed);
            }
            "--scale" => {
                let value = take_value(&args, &mut i, arg)?;
                let scale: f32 = value
                    .parse()
                    .map_err(|_| format!("invalid --scale value: {value}"))?;
                if scale.is_finite() && scale > 0.25 && scale <= 4.0 {
                    opts.ui_scale = Some(scale);
                } else {
                    return Err(format!("--scale out of range (0.25..=4.0): {value}"));
                }
            }
            "--view" => {
                // A bare option before another option is ignored, as C# does for --face.
                if let Some(value) = optional_value(&args, &mut i) {
                    opts.view = Some(value);
                }
            }
            "--face" => {
                if let Some(value) = optional_value(&args, &mut i) {
                    opts.face = Some(value);
                }
            }
            "--link-port" => {
                let value = take_value(&args, &mut i, arg)?;
                opts.link_port = value
                    .parse::<u16>()
                    .ok()
                    .filter(|&port| port > 0);
            }
            "--enable-module" | "--no-module" | "--disable-module" => {
                let enable = lower == "--enable-module";
                if let Some(value) = optional_value(&args, &mut i) {
                    for id in value.split(',').map(str::trim).filter(|id| !id.is_empty()) {
                        opts.module_overrides.push(ModuleOverride {
                            id: id.to_ascii_lowercase(),
                            enable,
                        });
                    }
                }
            }
            other if other.starts_with("--face=") => {
                let value = &arg["--face=".len()..];
                if !value.is_empty() {
                    opts.face = Some(value.to_string());
                }
            }
            other if WITH_VALUE.contains(&other) => {
                // Options of the other faces (--profile, --photo, ...) that take one value.
                i += 1;
            }
            other if WITH_VALUES.contains(&other) => {
                while i < args.len() && !args[i].starts_with("--") {
                    i += 1;
                }
            }
            other if other.starts_with('-') || arg.is_empty() => {
                // Ignore unknown flags rather than crashing when launched by shells/wrappers.
            }
            _ => {
                let resolved = resolve_path(cwd, arg.trim_matches('"'));
                if resolved.is_dir() {
                    if opts.folder.is_none() {
                        opts.folder = Some(resolved);
                    }
                } else {
                    opts.files.push(parse_file_arg(arg, cwd));
                }
            }
        }
    }

    // `--folder` beats a folder that was named on its own, wherever each stood.
    if let Some(folder) = value_after(&args, "--folder") {
        let resolved = resolve_path(cwd, folder.trim_matches('"'));
        if resolved.is_dir() {
            opts.folder = Some(resolved);
        }
    }

    Ok(opts)
}

fn value_after<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let index = args.iter().position(|a| a == name)?;
    args.get(index + 1).map(String::as_str)
}

/// The value of an option that needs one, the cursor moved past it.
fn take_value(args: &[String], at: &mut usize, name: &str) -> Result<String, String> {
    match args.get(*at) {
        Some(value) => {
            *at += 1;
            Ok(value.clone())
        }
        None => Err(format!("missing value after {name}")),
    }
}

/// The value of an option that may stand bare: the next argument unless it is an option.
fn optional_value(args: &[String], at: &mut usize) -> Option<String> {
    match args.get(*at) {
        Some(value) if !value.starts_with('-') => {
            *at += 1;
            Some(value.clone())
        }
        _ => None,
    }
}

fn resolve_path(cwd: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() { p } else { cwd.join(p) }
}

fn parse_size(raw: &str) -> Option<(u32, u32)> {
    let (w, h) = raw.split_once('x').or_else(|| raw.split_once('X'))?;
    let width: u32 = w.trim().parse().ok()?;
    let height: u32 = h.trim().parse().ok()?;
    (width >= 320 && height >= 200).then_some((width, height))
}

/// Parses `path`, `path:line`, or `path:line:col`, preserving Windows drive prefixes like `C:\foo.rs:12:4`.
/// A file that is there by the whole of what was said is that file, colons and all.
fn parse_file_arg(raw: &str, cwd: &Path) -> FileArg {
    let raw = raw.trim().trim_matches('"');
    let direct = resolve_path(cwd, raw);
    if direct.exists() {
        return FileArg {
            path: direct,
            line: None,
            column: None,
        };
    }

    // Split off trailing :col and :line only when they parse as integers and leave a non-empty path.
    let mut base = raw;
    let mut trailing = Vec::new();
    for _ in 0..2 {
        let Some((prefix, suffix)) = base.rsplit_once(':') else {
            break;
        };
        if prefix.len() <= 1 || suffix.is_empty() {
            // Do not split a Windows drive letter like `C:`.
            break;
        }
        if !suffix.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        let Ok(num) = suffix.parse::<usize>() else {
            break;
        };
        trailing.push(num);
        base = prefix;
    }

    let (line, column) = match trailing.as_slice() {
        [col, line] => (Some(*line), Some(*col)),
        [line] => (Some(*line), None),
        _ => (None, None),
    };

    FileArg {
        path: resolve_path(cwd, base),
        line,
        column,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> LaunchOptions {
        parse_args(args.iter().copied(), Path::new("C:\\work")).expect("parses")
    }

    #[test]
    fn option_values_are_not_files() {
        let opts = parse(&["--view", "table", "--face", "engine", "--no-module", "link,photos", "a.rs"]);
        assert_eq!(opts.files.len(), 1);
        assert_eq!(opts.view.as_deref(), Some("table"));
        assert_eq!(opts.face.as_deref(), Some("engine"));
        assert_eq!(opts.module_overrides.len(), 2);
    }

    #[test]
    fn line_after_open_applies_either_order() {
        let opts = parse(&["--line", "42", "--open", "a.rs"]);
        assert_eq!(opts.files[0].line, Some(42));
        let opts = parse(&["--open", "a.rs", "--line", "42"]);
        assert_eq!(opts.files[0].line, Some(42));
    }

    #[cfg(windows)]
    #[test]
    fn goto_takes_line_and_column() {
        let opts = parse(&["--goto", "C:\\src\\a.rs:12:3", "-g", "b.rs:7"]);
        assert_eq!(opts.files[0].path, PathBuf::from("C:\\src\\a.rs"));
        assert_eq!((opts.files[0].line, opts.files[0].column), (Some(12), Some(3)));
        assert_eq!((opts.files[1].line, opts.files[1].column), (Some(7), None));
    }

    #[cfg(windows)]
    #[test]
    fn diff_needs_two_files() {
        let opts = parse(&["--diff", "a.rs", "b.rs"]);
        assert_eq!(
            opts.diff,
            Some((PathBuf::from("C:\\work\\a.rs"), PathBuf::from("C:\\work\\b.rs")))
        );
        assert!(parse_args(["--diff", "a.rs"], Path::new("C:\\work")).is_err());
    }

    #[test]
    fn help_and_version_stop_parsing() {
        assert!(parse(&["--help"]).show_help);
        assert!(parse(&["x", "--version"]).show_version);
        assert!(parse(&["--modules"]).show_modules);
    }
}
