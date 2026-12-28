//! A look at a file from the Explorer with the space bar: its code, an image, or what else there is to say about it.
//! The arrow keys go to the file above and below, Enter opens the one that is shown, and the space bar or Escape closes it.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use horizon_graphics::Image;
use horizon_input::{Key, Modifiers};
use horizon_syntax::{Highlighter, LineState, SyntaxSpan};
use horizon_ui::controls::Tool;
use horizon_ui::image_view::ImageView;
use horizon_ui::lists::{LineNumber, LineSource, ListLine};
use horizon_ui::look::Icon;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Parts, Rows, Said, Spot, View, ViewModel};
use horizon_ui::{Action, EventCtx};

use super::facts::{format_size, format_size_exact, looks_like_text, parse_image_header};
use crate::preview::{LoadedPicture, PictureError, is_picture_path};
use crate::words::counted;
use crate::workspace::paths::file_name_str;

/// How large it is where there is room.
pub const QUICKLOOK_WIDTH: f32 = 720.0;
pub const QUICKLOOK_HEIGHT: f32 = 520.0;

const HEAD: &str = "head";
const FACTS: &str = "facts";
const LINES: &str = "lines";
const IMAGE: &str = "image";
const SAYS: &str = "says";

// What it asks of its host.
pub const CLOSE: &str = "quicklook:close";
pub const OPEN: &str = "quicklook:open";
pub const ABOVE: &str = "quicklook:prev";
pub const BELOW: &str = "quicklook:next";

/// So much of a file is read, it is only to look at.
const MAX_READ_BYTES: u64 = 128 * 1024;
/// An image is made no larger than this for it, which is sharp in its card at 200 %.
const MOST_PIXELS: u32 = 1440;
/// How often it looks whether an image is there, in seconds.
const LOOKS: f32 = 0.02;

/// What there is to see of a file.
#[derive(Clone, Debug)]
pub enum QuickLookContent {
    Text {
        lines: Vec<String>,
        /// The file goes on.
        truncated: bool,
    },
    /// The image itself comes by itself.
    Image,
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
                QuickLookContent::Error(format!("Can't read the file: {err}")),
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
                QuickLookContent::Error(format!("Can't open the file: {err}")),
            );
        }
    };

    if is_picture_path(path) {
        let pixels = parse_image_header(&bytes).map(|info| (info.width, info.height));
        return (facts_of_image(path, size_bytes, pixels), QuickLookContent::Image);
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

fn facts_of_image(path: &Path, bytes: u64, pixels: Option<(u32, u32)>) -> String {
    let format = path.extension().map(|ending| ending.to_string_lossy().to_ascii_uppercase()).unwrap_or_default();
    let size = format_size(bytes);
    match pixels {
        Some((width, height)) => format!("{format} \u{b7} {width} \u{d7} {height} \u{b7} {size}"),
        None => format!("{format} \u{b7} {size}"),
    }
}

/// An image that is read beside the interface. There is one at a time, however fast somebody goes through a folder.
struct Reading {
    path: PathBuf,
    image: Receiver<Result<LoadedPicture, PictureError>>,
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
    image: Option<Image>,
    reading: Option<Reading>,
    /// What there is to say about a file that has no lines to show, or about the rest of one that is long.
    says: String,
    is_wrong: bool,
    asks: Asks,
}

impl QuickLook {
    pub fn show_path(&mut self, path: PathBuf) {
        let (facts, content) = load_quicklook(&path);
        let is_image = matches!(content, QuickLookContent::Image);
        (self.facts, self.is_wrong, self.code, self.image) = (facts, false, None, None);
        self.says = match content {
            QuickLookContent::Text { lines, truncated } => {
                self.code = Some(Rc::new(Code::new(&path, lines)));
                if truncated { "Preview truncated".to_owned() } else { String::new() }
            }
            QuickLookContent::Image => String::new(),
            QuickLookContent::Binary { summary } => summary,
            QuickLookContent::Directory { entries } => format!("Folder, {}", counted(entries, "item")),
            QuickLookContent::Error(why) => {
                self.is_wrong = true;
                why
            }
        };
        self.path = Some(path);
        self.asks.top(LINES);
        if is_image && self.reading.is_none() {
            self.read_image();
        }
    }

    fn read_image(&mut self) {
        let Some(path) = self.path.clone() else { return };
        let (tell, image) = crate::answers::channel();
        let of = path.clone();
        // Nobody listens any more when it was closed meanwhile.
        let read = move || drop(tell.send(LoadedPicture::open(&of, Some(MOST_PIXELS))));
        match std::thread::Builder::new().name("quick look".into()).spawn(read) {
            Ok(_) => self.reading = Some(Reading { path, image }),
            Err(why) => (self.says, self.is_wrong) = (why.to_string(), true),
        }
    }

    /// Takes the image once it is read. True when there is something else to show then.
    fn take_image(&mut self) -> bool {
        let Some(reading) = &self.reading else { return false };
        let read = match reading.image.try_recv() {
            Err(TryRecvError::Empty) => return false,
            read => read.ok(),
        };
        let is_this = self.path.as_ref() == Some(&reading.path);
        self.reading = None;
        if !is_this {
            // Somebody went on to another file meanwhile.
            if self.path.as_deref().is_some_and(|path| is_picture_path(path) && path.is_file()) {
                self.read_image();
            }
            return false;
        }
        match read {
            Some(Ok(read)) => {
                self.facts = facts_of_image(&read.path, read.bytes, Some((read.width, read.height)));
                self.image = Some(read.image);
            }
            Some(Err(why)) => (self.says, self.is_wrong) = (why.to_string(), true),
            None => (self.says, self.is_wrong) = ("The image can't be read".to_owned(), true),
        }
        true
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
            tool(OPEN, Icon::OPEN, "Open").with_keys("Enter"),
            tool(CLOSE, Icon::CLOSE, "Close").with_keys("Escape"),
        ];
        parts.head(HEAD, name, tools);
        parts.words(FACTS, self.facts.as_str(), Tone::Neutral);
        if let Some(code) = &self.code {
            parts.list(LINES, Rows::new(Rc::clone(code) as Rc<dyn LineSource>).empty("Empty"));
        }
        if let Some(image) = &self.image {
            let change = |view: &mut ImageView| {
                if !view.image().is_some_and(|shown| shown.is_same(image)) {
                    view.set_image(Some(image.clone()));
                    view.reset();
                }
            };
            parts.own(IMAGE, None, || ImageView::new(None).with_zoom(), change);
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
        let is_button = matches!(spot, Spot::Bar(_)) && (self.code.is_some() || self.image.is_some());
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

    fn passed(&mut self, ctx: &mut EventCtx, _dt: f32) -> bool {
        let is_there = self.take_image();
        if self.reading.is_some() {
            ctx.redraw_after(LOOKS);
        }
        is_there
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
        // Bytes that are no image, although the file says so.
        fs::write(folder.join("c.png"), [0_u8; 40]).expect("a file");
        look.show_path(folder.join("c.png"));
        wait_for_the_image(&mut look);
        assert!(look.is_wrong && look.image.is_none() && look.says.contains("c.png"), "{}", look.says);
        // Nothing is wrong with these.
        let others: [(&str, &[u8], &str); 3] = [("d.gif", b"GIF89a\x01\0\x01\0", "GIF"), ("e.webp", b"RIFF\x04\0\0\0WEBP", "WebP"), ("f.tga", &[0; 40], "TGA")];
        for (name, bytes, format) in others {
            fs::write(folder.join(name), bytes).expect("a file");
            look.show_path(folder.join(name));
            wait_for_the_image(&mut look);
            assert_eq!(look.says, format!("Hex can't display {format} images yet."));
        }
        let _ = fs::remove_dir_all(&folder);
    }

    fn wait_for_the_image(look: &mut QuickLook) {
        let since = std::time::Instant::now();
        while look.reading.is_some() {
            assert!(since.elapsed().as_secs() < 30, "the image never came");
            look.take_image();
            std::thread::yield_now();
        }
    }

    /// A bitmap with one color.
    fn bitmap(width: i32, height: i32) -> Vec<u8> {
        let row = (width as usize * 3).next_multiple_of(4);
        let mut file = b"BM".to_vec();
        file.extend([(54 + row * height as usize) as u32, 0, 54, 40].map(u32::to_le_bytes).concat());
        file.extend([width, height].map(i32::to_le_bytes).concat());
        file.extend([1_u16, 24].map(u16::to_le_bytes).concat());
        file.extend([0_u8; 24]);
        file.resize(54 + row * height as usize, 200);
        file
    }

    #[test]
    fn an_image_is_shown_and_who_goes_on_meanwhile_sees_the_next_one() {
        let folder = std::env::temp_dir().join(format!("hex-look-at-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        for (name, width) in [("a.bmp", 3), ("b.bmp", 5), ("c.bmp", 1500)] {
            fs::write(folder.join(name), bitmap(width, 2)).expect("a file");
        }
        let mut look = QuickLook::default();
        for name in ["a.bmp", "b.bmp"] {
            look.show_path(folder.join(name));
        }
        wait_for_the_image(&mut look);
        assert_eq!(look.image.as_ref().map(Image::width), Some(5), "{}", look.says);
        assert!(look.says.is_empty() && look.facts.starts_with("BMP \u{b7} 5 \u{d7} 2"), "{}", look.facts);
        look.show_path(folder.join("c.bmp"));
        assert!(look.image.is_none(), "the one before stands there under the name of the next");
        wait_for_the_image(&mut look);
        assert_eq!(look.image.as_ref().map(Image::width), Some(MOST_PIXELS));
        assert!(look.facts.contains("1500"), "{}", look.facts);
        let _ = fs::remove_dir_all(&folder);
    }
}
