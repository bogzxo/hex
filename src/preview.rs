//! Document previews for the Hex workbench: Markdown beside (or instead of) the editor, using the
//! editor's current unsaved text, and local pictures with pan, zoom and fit.
//!
//! Translates the C# preview workflows of `Hex.Dawn` (`HexView.Markdown`,
//! `NotebookController.Markdown*.cs`, `DawnScene.Images.cs`, `HexPictureView`). This is document
//! preview only: not the palette's QuickLook and not the layout designer's template previews.
//!
//! * [`MarkdownPreview`]: the page, link handling, local pictures, collapsible sections.
//! * [`PicturePreview`] / [`PictureView`]: a picture tab with pan, zoom, fit and its dimensions.
//! * [`PairView`]: two versions of a picture, to see what changed.
//! * [`PreviewLayout`] / [`PreviewMode`]: source, preview or side by side, and where each pane goes.
//! * [`PreviewScope`]: what local paths a preview may read (the document's folder and the
//!   authorised roots). Nothing here fetches from the network, runs a script or opens an
//!   application: a clicked web link comes back as [`PreviewEvent::OpenExternal`] for the host.
//!
//! Every type is cheap to construct (`new()` creates no widget and touches no file); widgets are
//! added by `mount`. The host owns [`Ui`](horizon_ui::Ui) draining, tab bookkeeping and the editor.

mod blocks;
mod hdr;
mod links;
mod markdown;
mod pair;
mod picture;
mod split;

use std::path::{Path, PathBuf};

use crate::bridge::AppAction;

pub use blocks::{Block, ColumnAlign, ImageRef, TableBlock, line_of_heading, split_blocks};
pub use hdr::{HdrBuffer, HdrProbe, Look, Tonemap, exposure_gain, false_color};
pub use links::{BlockedReason, ImageSource, LinkTarget, PreviewScope, percent_decode};
pub use markdown::MarkdownPreview;
pub use pair::{PairMode, PairView, PicturePair, Version};
pub use picture::{
    LEAST_ZOOM, LoadedPicture, MARKDOWN_IMAGE_MAX_EDGE, MAX_PICTURE_BYTES, MOST_ZOOM, PAN_STEP,
    PICTURE_CLOSE, PICTURE_EXTENSIONS, PictureError, PicturePreview, PictureSummary,
    PictureTransform, PictureView, SMOOTH_FROM, VIEW_PADDING, ZOOM_STEP, checker_colors, file_size_text,
    format_name, info_line, is_picture_path,
};
pub use split::{
    DIVIDER, MAX_RATIO, MIN_RATIO, MIN_SIDE_BY_SIDE_WIDTH, PreviewLayout, PreviewMode, PreviewRects,
};

/// What kind of preview a file has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreviewKind {
    /// `.md` and `.markdown`, rendered from the editor's text.
    Markdown,
    /// A picture opened as a picture instead of as text.
    Picture,
}

impl PreviewKind {
    /// The preview a path gets, `None` for a file that is only text.
    #[must_use]
    pub fn of(path: &Path) -> Option<Self> {
        if is_markdown_path(path) {
            Some(Self::Markdown)
        } else if is_picture_path(path) {
            Some(Self::Picture)
        } else {
            None
        }
    }
}

/// Whether a file is Markdown by its extension (`DawnScene.IsMarkdownFile`).
#[must_use]
pub fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// What a preview asks the host to do. Previews never carry these out themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewEvent {
    /// Open a local file (already checked to exist inside the [`PreviewScope`]) at a 0-based line
    /// and column, both 0 when the link named none.
    OpenFile {
        path: PathBuf,
        line: usize,
        column: usize,
    },
    /// Open a web or mail address in the system's browser or mail program. Sent only after the
    /// user clicked it; the preview does not open it.
    OpenExternal(String),
    /// Say something in the status bar.
    Status { text: String, is_error: bool },
    /// The user asked for the picture view to close (Escape).
    Close,
    /// Show the text of the document at this line, counted from 0, in place of the page.
    ShowSource { line: usize },
    /// Put this text on the clipboard (a code block's Copy button). The host owns the clipboard.
    CopyText(String),
}

impl PreviewEvent {
    /// The bridge action for the event. [`OpenExternal`](Self::OpenExternal) has none in
    /// `bridge::AppAction` yet, the host opens the address itself (or gains an
    /// `AppAction::OpenExternal(String)`), so it gives `None`; so does [`CopyText`](Self::CopyText).
    #[must_use]
    pub fn into_app_action(self) -> Option<AppAction> {
        match self {
            Self::OpenFile { path, line, column } => Some(if line == 0 && column == 0 {
                AppAction::OpenFile(path)
            } else {
                AppAction::OpenFileAt { path, line, column }
            }),
            Self::ShowSource { line } => Some(AppAction::GoToLine(line + 1)),
            Self::OpenExternal(_) => None,
            Self::Status { text, is_error } => Some(AppAction::StatusMessage { text, is_error }),
            Self::Close => Some(AppAction::CloseActiveTab),
            Self::CopyText(_) => None,
        }
    }
}
