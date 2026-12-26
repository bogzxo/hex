//! Link and image-target resolution for document previews.
//!
//! Direct port of the link rules in C# `NotebookController.HandleMarkdownLink`,
//! `ResolveMarkdownFilePath` and `ResolveMarkdownImagePath`
//! (`Hex.Modules/Hex.Module.Notebooks/NotebookController.MarkdownRich.cs`), with one deliberate
//! difference: every local path is confined to a [`PreviewScope`] (the explicitly opened document's
//! own folder plus the authorised workspace roots). The C# preview opened any absolute path.
//!
//! Nothing here touches the network, launches anything or reads file contents. Classifying a link
//! only inspects the file system to decide whether a local target exists inside the scope.

use std::path::{Path, PathBuf};

use super::PreviewEvent;

/// Where a preview may read local files from: the explicitly opened document's folder and the
/// authorised roots (workspace folders). Paths are compared after canonicalisation, so `..`
/// segments and symlinks cannot leave the scope.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreviewScope {
    document: Option<PathBuf>,
    roots: Vec<PathBuf>,
}

impl PreviewScope {
    /// An empty scope: nothing local resolves.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            document: None,
            roots: Vec::new(),
        }
    }

    /// A scope for one explicitly opened document (its own folder is authorised).
    #[must_use]
    pub fn for_document(path: impl Into<PathBuf>) -> Self {
        Self {
            document: Some(path.into()),
            roots: Vec::new(),
        }
    }

    /// Adds authorised roots (the workspace folders).
    #[must_use]
    pub fn with_roots(mut self, roots: impl IntoIterator<Item = PathBuf>) -> Self {
        self.roots = roots.into_iter().collect();
        self
    }

    /// The document being previewed, `None` for an untitled buffer.
    pub fn set_document(&mut self, path: Option<PathBuf>) {
        self.document = path;
    }

    /// Replaces the authorised roots.
    pub fn set_roots(&mut self, roots: impl IntoIterator<Item = PathBuf>) {
        self.roots = roots.into_iter().collect();
    }

    /// The previewed document's path.
    #[must_use]
    pub fn document(&self) -> Option<&Path> {
        self.document.as_deref()
    }

    /// The authorised roots.
    #[must_use]
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// What relative links are resolved against first: the document's folder, else the first root
    /// (C# `ActiveMarkdownBaseDirectory`).
    #[must_use]
    pub fn base_directory(&self) -> Option<PathBuf> {
        self.document_directory().or_else(|| self.roots.first().cloned())
    }

    fn document_directory(&self) -> Option<PathBuf> {
        let doc = self.document.as_deref()?;
        let parent = doc.parent()?;
        Some(if parent.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            parent.to_path_buf()
        })
    }

    /// Whether `path` (which must exist) is inside the document's folder or an authorised root.
    #[must_use]
    pub fn allows(&self, path: &Path) -> bool {
        let Ok(canon) = std::fs::canonicalize(path) else {
            return false;
        };
        self.document_directory()
            .into_iter()
            .chain(self.roots.iter().cloned())
            .filter_map(|base| std::fs::canonicalize(base).ok())
            .any(|base| canon.starts_with(base))
    }

    /// Resolves `target` (a relative or absolute path or a `file://` URI, already stripped of any
    /// line suffix) to an existing, in-scope file. Relative paths try the document's folder first,
    /// then every root, as C# does.
    #[must_use]
    pub fn resolve_file(&self, target: &str) -> Option<PathBuf> {
        let target = target.trim();
        if target.is_empty() || target.contains('\0') {
            return None;
        }
        let decoded = match file_uri_to_path(target) {
            Some(path) => path,
            None => percent_decode(target),
        };
        let candidate = Path::new(&decoded);
        if candidate.is_absolute() {
            return self.accept(candidate.to_path_buf());
        }
        let mut bases: Vec<PathBuf> = Vec::new();
        if let Some(base) = self.document_directory() {
            bases.push(base);
        }
        bases.extend(self.roots.iter().cloned());
        bases
            .into_iter()
            .find_map(|base| self.accept(base.join(candidate)))
    }

    fn accept(&self, candidate: PathBuf) -> Option<PathBuf> {
        if !candidate.is_file() || !self.allows(&candidate) {
            return None;
        }
        std::fs::canonicalize(&candidate).ok().map(simplify)
    }

    /// Classifies a Markdown link (see [`LinkTarget`]). Never fetches anything.
    #[must_use]
    pub fn classify_link(&self, raw: &str) -> LinkTarget {
        let url = raw.trim();
        if url.is_empty() {
            return LinkTarget::Ignored;
        }
        if url.chars().any(char::is_control) {
            return LinkTarget::Blocked {
                url: url.chars().filter(|c| !c.is_control()).collect(),
                reason: BlockedReason::ControlCharacters,
            };
        }

        // 1. In-document heading anchor (#slug)
        if let Some(anchor) = url.strip_prefix('#') {
            return LinkTarget::Anchor(percent_decode(anchor));
        }

        // 2. External web or mail link, handed to the host to open on the user's click
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
        {
            return LinkTarget::External(url.to_owned());
        }

        // 3. Anything else with a scheme is refused (javascript:, data:, vscode:, ...), except file://
        if let Some(scheme) = scheme_of(url)
            && !scheme.eq_ignore_ascii_case("file")
        {
            return LinkTarget::Blocked {
                url: url.to_owned(),
                reason: BlockedReason::UnsupportedScheme(scheme.to_ascii_lowercase()),
            };
        }

        // 4. A local file, optionally with #L42, :line or :line:col
        let (path, line, column) = split_location(url);
        match self.resolve_file(&path) {
            Some(path) => LinkTarget::File { path, line, column },
            None => {
                // A file whose name holds a literal '?' wins over a query; otherwise strip the query.
                if let Some((without_query, _)) = path.split_once('?')
                    && let Some(path) = self.resolve_file(without_query)
                {
                    return LinkTarget::File { path, line, column };
                }
                if self.exists_unscoped(&path) {
                    LinkTarget::Blocked {
                        url: url.to_owned(),
                        reason: BlockedReason::OutsideScope,
                    }
                } else {
                    LinkTarget::NotFound(url.to_owned())
                }
            }
        }
    }

    /// Whether `target` names an existing file that `resolve_file` refused, because it lies outside
    /// the document's folder and the authorised roots (so the user is told it was refused rather than
    /// missing).
    fn exists_unscoped(&self, target: &str) -> bool {
        let target = target.trim();
        let decoded = file_uri_to_path(target).unwrap_or_else(|| percent_decode(target));
        let candidate = Path::new(&decoded);
        if candidate.as_os_str().is_empty() || decoded.contains('\0') {
            return false;
        }
        if candidate.is_absolute() {
            return candidate.is_file();
        }
        self.document_directory()
            .into_iter()
            .chain(self.roots.iter().cloned())
            .any(|base| base.join(candidate).is_file())
    }

    /// Classifies an image source: a local in-scope file, or why it will not be shown. Remote and
    /// `data:` images are never fetched or decoded, the preview shows their alt text instead.
    #[must_use]
    pub fn resolve_image(&self, source: &str) -> ImageSource {
        let raw = source.trim();
        if raw.is_empty() {
            return ImageSource::Missing;
        }
        let clean = strip_query_and_fragment(raw);
        let lower = clean.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            return ImageSource::Remote;
        }
        if lower.starts_with("data:") {
            return ImageSource::Data;
        }
        if let Some(scheme) = scheme_of(clean)
            && !scheme.eq_ignore_ascii_case("file")
        {
            return ImageSource::Blocked;
        }
        match self.resolve_file(clean) {
            Some(path) => ImageSource::Local(path),
            None if self.exists_unscoped(clean) => ImageSource::Blocked,
            None => ImageSource::Missing,
        }
    }
}

/// What a Markdown link points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// Nothing to do (an empty destination).
    Ignored,
    /// A heading of the same document (without the `#`, percent-decoded).
    Anchor(String),
    /// An `http://`, `https://` or `mailto:` address, for the host to open on the user's click.
    External(String),
    /// A local file inside the scope. `line` and `column` are 0-based (0 when not given).
    File {
        path: PathBuf,
        line: usize,
        column: usize,
    },
    /// A local target that does not exist.
    NotFound(String),
    /// Refused: see [`BlockedReason`].
    Blocked { url: String, reason: BlockedReason },
}

impl LinkTarget {
    /// What the app does with a link that somebody clicked, in the page or in its text. A heading of the same document
    /// is found by whoever shows the document.
    #[must_use]
    pub fn into_event(self) -> Option<PreviewEvent> {
        let error = |text| Some(PreviewEvent::Status { text, is_error: true });
        match self {
            Self::Ignored | Self::Anchor(_) => None,
            Self::External(url) => Some(PreviewEvent::OpenExternal(url)),
            Self::File { path, line, column } => Some(PreviewEvent::OpenFile { path, line, column }),
            Self::NotFound(url) => error(format!("Could not find link target '{url}'.")),
            Self::Blocked { url, reason } => error(match reason {
                BlockedReason::UnsupportedScheme(scheme) => format!("Links of the kind '{scheme}:' are not opened."),
                BlockedReason::OutsideScope => format!("'{url}' is outside the opened folders and was not opened."),
                BlockedReason::ControlCharacters => "That link holds control characters and was not opened.".to_owned(),
            }),
        }
    }
}

/// Why a link or image was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockedReason {
    /// A scheme other than http, https, mailto or file.
    UnsupportedScheme(String),
    /// The target exists but lies outside the document's folder and the authorised roots.
    OutsideScope,
    /// The link holds control characters.
    ControlCharacters,
}

/// What an image source resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    /// An existing, in-scope local file.
    Local(PathBuf),
    /// An `http(s)` picture: never fetched.
    Remote,
    /// An inline `data:` URI: not decoded.
    Data,
    /// A local file that does not exist.
    Missing,
    /// A local file outside the scope, or a scheme the preview does not read.
    Blocked,
}

impl ImageSource {
    /// A short reason shown under the alt text when the picture itself is not.
    #[must_use]
    pub const fn fallback_note(&self) -> &'static str {
        match self {
            Self::Local(_) => "",
            Self::Remote => "remote images are not fetched",
            Self::Data => "inline images are not shown",
            Self::Missing => "image not found",
            Self::Blocked => "image is outside the opened folders",
        }
    }
}

/// The leading run of at least two ASCII letters followed by `:`, when what follows is not a line
/// number (so `src:12` stays a file with a line while `javascript:alert(1)` is a scheme).
fn scheme_of(url: &str) -> Option<&str> {
    let letters = url.bytes().take_while(u8::is_ascii_alphabetic).count();
    if letters < 2 || url.as_bytes().get(letters) != Some(&b':') {
        return None;
    }
    let rest = &url[letters + 1..];
    if rest.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some(&url[..letters])
}

fn strip_query_and_fragment(source: &str) -> &str {
    let end = source.find(['?', '#']).unwrap_or(source.len());
    &source[..end]
}

/// Splits `path`, `#L42`, `:line` and `:line:col` the way C# does. Lines and columns are 0-based.
/// A `file://` URI is left alone for the resolver to convert.
fn split_location(url: &str) -> (String, usize, usize) {
    let mut target = url.to_owned();
    let mut line = 0usize;
    let mut column = 0usize;

    if let Some(at) = target.find('#') {
        let fragment = target[at + 1..].to_owned();
        target.truncate(at);
        if let Some(rest) = fragment.strip_prefix(['L', 'l']) {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(number) = digits.parse::<usize>()
                && number > 0
            {
                line = number - 1;
            }
        }
    }

    // Trailing :line or :line:col (a Windows drive colon at index 1 is not one)
    if let Some(last) = target.rfind(':')
        && last > 1
        && let Ok(trailing) = target[last + 1..].parse::<usize>()
        && trailing > 0
    {
        let before = target[..last].to_owned();
        let mut with_column = None;
        if let Some(prev) = before.rfind(':')
            && prev > 1
            && let Ok(row) = before[prev + 1..].parse::<usize>()
            && row > 0
        {
            with_column = Some((row - 1, prev));
        }
        if let Some((row, prev)) = with_column {
            line = row;
            column = trailing - 1;
            target = before[..prev].to_owned();
        } else {
            line = trailing - 1;
            target = before;
        }
    }
    (target, line, column)
}

/// Decodes `%XX` escapes as UTF-8, leaving malformed escapes as they are.
#[must_use]
pub fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && at + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_value(bytes[at + 1]), hex_value(bytes[at + 2]))
        {
            out.push(hi << 4 | lo);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// `file:///C:/a%20b.md` or `file:///home/a.md` as a path, `None` when `text` is not a file URI.
fn file_uri_to_path(text: &str) -> Option<String> {
    let lower = text.get(..7)?.to_ascii_lowercase();
    if lower != "file://" {
        return None;
    }
    let mut rest = &text[7..];
    // file://localhost/x and file:///x
    if let Some(after) = rest.strip_prefix("localhost") {
        rest = after;
    }
    let decoded = percent_decode(rest);
    let bytes = decoded.as_bytes();
    // /C:/dir on Windows has no drive-less meaning
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(decoded[1..].to_owned());
    }
    Some(decoded)
}

/// Windows canonical paths carry a `\\?\` prefix the rest of Hex never shows; drop it for plain
/// drive paths.
fn simplify(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
            return PathBuf::from(rest);
        }
    }
    path
}
