//! A look at a file from the Explorer with the space bar: its code, how large an image is, or what else there is to say about it.
//! The arrow keys go to the file above and below, Enter opens the one that is shown, and the space bar or Escape closes it.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon_input::{Key, Modifiers};
use horizon_syntax::{Highlighter, LineState, SyntaxSpan};
use horizon_ui::controls::Tool;
use horizon_ui::lists::{LineNumber, LineSource, ListLine};
use horizon_ui::look::Icon;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{Action, EventCtx};

use super::facts::{format_size, format_size_exact, looks_like_text, parse_image_header};
use crate::words::counted;
use crate::workspace::paths::file_name_str;

/// How large it is where there is room.
pub const QUICKLOOK_WIDTH: f32 = 720.0;
pub const QUICKLOOK_HEIGHT: f32 = 520.0;

const HEAD: &str = "head";
const FACTS: &str = "facts";
const LINES: &str = "lines";
const SAYS: &str = "says";

// What it asks of its host.
pub const CLOSE: &str = "quicklook:close";
pub const OPEN: &str = "quicklook:open";
pub const ABOVE: &str = "quicklook:prev";
pub const BELOW: &str = "quicklook:next";

/// So much of a file is read, it is only to look at.
const MAX_READ_BYTES: u64 = 128 * 1024;

/// What there is to see of a file.
#[derive(Clone, Debug)]
pub enum QuickLookContent {
    Text {
        lines: Vec<String>,
        /// The file goes on.
        truncated: bool,
    },
    Image {
        format: String,
        width: u32,
        height: u32,
    },
    Binary {
        summary: String,
    },
    Directory {
        entries: usize,
    },
    Error(String),
}

/// Loads lightweight metadata and preview content for `path` without stalling on huge files.
#[must_use]
pub fn load_quicklook(path: &Path) -> (String, QuickLookContent) {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(err) => {
            return (
                "Unavailable".to_owned(),
                QuickLookContent::Error(format!("Cannot read file: {err}")),
            );
        }
    };
    if meta.is_dir() {
        let count = fs::read_dir(path)
            .map(|rd| rd.flatten().count())
            .unwrap_or(0);
        return (
            counted(count, "item"),
            QuickLookContent::Directory { entries: count },
        );
    }

    let size_bytes = meta.len();
    let size_label = format_size(size_bytes);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let bytes = match fs::File::open(path) {
        Ok(file) => {
            use std::io::Read;
            let mut buf = Vec::new();
            let _ = file.take(MAX_READ_BYTES).read_to_end(&mut buf);
            buf
        }
        Err(err) => {
            return (
                size_label,
                QuickLookContent::Error(format!("Cannot open file: {err}")),
            );
        }
    };

    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tga" | "hdr" | "exr"
    ) && let Some(info) = parse_image_header(&bytes)
    {
        return (
            format!("{size_label} \u{b7} {}\u{d7}{}", info.width, info.height),
            QuickLookContent::Image {
                format: info.format,
                width: info.width,
                height: info.height,
            },
        );
    }

    if looks_like_text(path) {
        let encoding = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            "UTF-8 BOM"
        } else {
            "UTF-8"
        };
        let text = String::from_utf8_lossy(&bytes);
        let all_lines: Vec<&str> = text.lines().collect();
        let total = if size_bytes <= MAX_READ_BYTES {
            Some(all_lines.len())
        } else {
            None
        };
        let mut lines: Vec<String> = all_lines.iter().map(|line| line.replace('\t', "    ")).collect();
        let truncated = size_bytes > MAX_READ_BYTES;
        if truncated {
            // It ends somewhere in this one.
            lines.pop();
        }
        let subtitle = match total {
            Some(n) => format!("{size_label} \u{b7} {} \u{b7} {encoding}", counted(n, "line")),
            None => format!("{size_label} \u{b7} {encoding} (excerpt)"),
        };
        return (
            subtitle,
            QuickLookContent::Text { lines, truncated },
        );
    }

    let summary = format!(
        "Binary file ({}) \u{b7} {}",
        format_size_exact(size_bytes),
        if ext.is_empty() { "no extension" } else { &ext }
    );
    (size_label, QuickLookContent::Binary { summary })
}

/// The lines of the file, colored from the first one down to the last that was seen.
struct Code {
    lines: Vec<String>,
    reader: Option<Highlighter>,
    colored: RefCell<Colored>,
}

#[derive(Default)]
struct Colored {
    lines: Vec<Vec<SyntaxSpan>>,
    /// How the line after the last one begins, such as in the middle of a comment.
    then: LineState,
}

impl Code {
    fn new(path: &Path, lines: Vec<String>) -> Self {
        let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or_default();
        Self { lines, reader: Highlighter::for_extension(ending), colored: RefCell::default() }
    }

    fn colors_of(&self, at: usize) -> Vec<SyntaxSpan> {
        let Some(reader) = &self.reader else { return Vec::new() };
        let mut colored = self.colored.borrow_mut();
        while colored.lines.len() <= at {
            let read = reader.highlight_line(&self.lines[colored.lines.len()], &colored.then);
            colored.then = read.end_state;
            colored.lines.push(read.spans);
        }
        colored.lines[at].clone()
    }
}

impl LineSource for Code {
    fn count(&self) -> usize {
        self.lines.len()
    }

    fn line(&self, at: usize) -> ListLine {
        ListLine {
            number: Some(LineNumber { now: at + 1, most: self.lines.len() }),
            name: self.lines[at].clone(),
            is_code: true,
            spans: self.colors_of(at),
            ..ListLine::default()
        }
    }

    fn is_head(&self, _at: usize) -> bool {
        false
    }

    fn is_text(&self) -> bool {
        true
    }

    fn parent(&self, _at: usize) -> Option<usize> {
        None
    }
}

pub type QuickLookView = View<QuickLook>;

#[derive(Default)]
pub struct QuickLook {
    path: Option<PathBuf>,
    /// Its size, and what is known at once.
    facts: String,
    code: Option<Rc<Code>>,
    /// What there is to say about a file that has no lines to show, or about the rest of one that is long.
    says: String,
    is_wrong: bool,
    asks: Asks,
}

impl QuickLook {
    pub fn show_path(&mut self, path: PathBuf) {
        let (facts, content) = load_quicklook(&path);
        (self.facts, self.is_wrong, self.code) = (facts, false, None);
        self.says = match content {
            QuickLookContent::Text { lines, truncated } => {
                self.code = Some(Rc::new(Code::new(&path, lines)));
                if truncated { "This is only its beginning.".to_owned() } else { String::new() }
            }
            QuickLookContent::Image { format, width, height } => format!("{format} image \u{b7} {width} \u{d7} {height} px"),
            QuickLookContent::Binary { summary } => summary,
            QuickLookContent::Directory { entries } => format!("Folder with {}", counted(entries, "item")),
            QuickLookContent::Error(why) => {
                self.is_wrong = true;
                why
            }
        };
        self.path = Some(path);
        self.asks.top(LINES);
    }

    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
}

fn ask(ctx: &mut EventCtx, what: &str) {
    ctx.emit(Action::Custom(what.to_owned()));
}

impl ViewModel for QuickLook {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        parts.stands_over_the_rest();
        let name = self.path.as_deref().map(file_name_str).unwrap_or_default();
        let tool = |id, icon, tip| Tool::new(id, "").with_icon(Some(icon)).with_tip(tip);
        let tools = vec![
            tool(ABOVE, Icon::ARROW_UP, "The file above, with the Up key"),
            tool(BELOW, Icon::ARROW_DOWN, "The file below, with the Down key"),
            tool(OPEN, Icon::OPEN, "Open it").with_keys("Enter"),
            tool(CLOSE, Icon::CLOSE, "Close").with_keys("Escape"),
        ];
        parts.head(HEAD, name, tools);
        parts.words(FACTS, self.facts.as_str(), Tone::Neutral);
        if let Some(code) = &self.code {
            parts.list(LINES, Rows::new(Rc::clone(code) as Rc<dyn LineSource>).empty("There is nothing in it"));
        }
        if !self.says.is_empty() {
            parts.words(SAYS, self.says.as_str(), if self.is_wrong { Tone::Danger } else { Tone::Neutral });
        }
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        match (part, said) {
            (HEAD, Said::Pressed(id)) => ask(ctx, &id),
            (LINES, Said::Took(_, horizon_ui::lists::Taken::Twice)) => ask(ctx, OPEN),
            _ => {}
        }
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }

    fn key(&mut self, spot: Spot, key: Key, _mods: Modifiers, ctx: &mut EventCtx) -> bool {
        let is_button = matches!(spot, Spot::Bar(_)) && self.code.is_some();
        match key {
            Key::Escape => ask(ctx, CLOSE),
            Key::Up => ask(ctx, ABOVE),
            Key::Down => ask(ctx, BELOW),
            // A button that somebody went to with Tab does what it says.
            Key::Space if !is_button => ask(ctx, CLOSE),
            Key::Enter | Key::KeypadEnter if !is_button => ask(ctx, OPEN),
            _ => return false,
        }
        true
    }

    fn pressed_beside(&mut self, ctx: &mut EventCtx) -> bool {
        ask(ctx, CLOSE);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_over_several_lines_has_its_color_in_each_of_them() {
        let lines = ["/* one", "two */", "fn three() {}"].map(str::to_owned).to_vec();
        let code = Code::new(Path::new("a.rs"), lines);
        // The last one is asked for first, as when somebody jumps to the end.
        let kinds = |at| code.line(at).spans.iter().map(|span| span.kind).collect::<Vec<_>>();
        assert!(!kinds(2).contains(&horizon_syntax::SyntaxKind::Comment), "{:?}", kinds(2));
        assert_eq!(kinds(1).first(), Some(&horizon_syntax::SyntaxKind::Comment));
    }

    #[test]
    fn a_file_is_shown_with_all_of_its_lines_and_what_is_no_text_with_words() {
        let folder = std::env::temp_dir().join(format!("hex-look-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        let text = "line\n".repeat(100);
        fs::write(folder.join("a.txt"), text).expect("a file");
        fs::write(folder.join("b.bin"), [0_u8, 159, 146, 150]).expect("a file");
        let mut look = QuickLook::default();
        look.show_path(folder.join("a.txt"));
        assert_eq!(look.code.as_ref().map(|code| code.count()), Some(100));
        assert!(look.says.is_empty() && look.facts.contains("100 lines"), "{}", look.facts);
        look.show_path(folder.join("b.bin"));
        assert!(look.code.is_none() && look.says.starts_with("Binary file"), "{}", look.says);
        look.show_path(folder.join("gone.txt"));
        assert!(look.is_wrong);
        let _ = fs::remove_dir_all(&folder);
    }
}
