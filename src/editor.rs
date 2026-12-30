//! Multi-tab document editor controller built directly on Horizon's `CodeEditor`
//! and `TextDocument`.
//!
//! Covers open/save/save-as/revert, dirty tab tracking, Unicode encoding/BOM
//! handling, uniform and mixed line-ending preservation, undo/redo, selection and
//! editing commands, language mode overrides/associations, external disk-change
//! handling, and diagnostics hooks with `tools`.

mod breadcrumbs;
mod diagnostics;
mod diff;
mod disk;
mod file_io;
mod groups;
pub(crate) mod legacy;
mod nav;
mod saving;
mod watch;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use horizon_syntax::{CodeLanguage, PLAIN_TEXT};
use horizon_text::{LineEnding, TextDocument, TextEdit, TextPosition};
use horizon_tooling::{Diagnostic, PositionEncodingKind, TextEdit as FileEdit};
use horizon_ui::compare::{ChangeStep, CompareLook};
use horizon_ui::editor::{CodeEditor, LINE_SPACING, WhitespaceMode};
use horizon_ui::editor_services::apply_lsp_edits;
use horizon_ui::settings::DiskStorage;
use web_time::Instant;

pub(crate) use self::file_io::write_atomic_if;
use self::file_io::{read_again, read_as};
use crate::bridge::{
    ActionQueue, AppAction, DiagnosticItem, DocumentLocation, Severity, StatusInfo,
};
use crate::settings::editorconfig_for_path;

pub use self::breadcrumbs::{
    Crumb, CrumbKind, CrumbTarget, OutlineCrumb, breadcrumbs, folder_names, outline_chain,
};
pub use self::diagnostics::{count_diagnostics, diagnostics_for_path, to_lsp_diagnostic};
pub(crate) use self::diff::no_comparison;
pub use self::diff::{ChangeAction, DiffKind, DiffViewAction, SideBySideDiff, Versions};
pub use self::file_io::{
    EditorError, FileStamp, LoadedFile, NUL_DISPLAY_CHAR, Prepared, TextEncoding, decode_bytes,
    detect_encoding, detect_line_ending, encode_text, has_mixed_line_endings, line_ending_label,
    normalize_to_lf, paths_equal, read_binary_lossy, read_document_file, with_line_endings,
    write_atomic, write_note,
};
pub use self::groups::TabPlace;
pub use self::nav::{EditPlaces, NavLocation, NavigationHistory};
pub(crate) use self::disk::{Disk, NOT_NOTICED, OnTheirWay};
pub use self::saving::Written;
pub use self::watch::{ExternalChangeKind, ExternalChangeState};

const EXTERNAL_POLL_INTERVAL: Duration = Duration::from_millis(500);
const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 3.0;
const ZOOM_STEP: f32 = 0.1;
const MAX_CLOSED_HISTORY: usize = 32;
/// How far (in lines) the caret has to go in one frame to count as a jump worth a place.
const PLACE_JUMP_LINES: usize = 12;

/// Stable identifier for an open editor tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

/// Result of [`Editor::open_checked`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenOutcome {
    Opened(TabId),
    AlreadyOpen(TabId),
    /// Matches C# `DawnScene.Documents.cs`: prompt before opening files with NUL bytes.
    BinaryPrompt {
        path: PathBuf,
        encoding: TextEncoding,
    },
}

/// Result of saving a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved(PathBuf),
    /// On its way to a disk that takes its time, [`Editor::take_written`] says when it is there.
    /// Only the saves called `aside` give this.
    Writing(PathBuf),
    Unchanged(PathBuf),
    NeedsPath,
    ReadOnly,
    ExternalConflict(PathBuf),
}

/// Who waits for a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// The caller, until the file is on the disk.
    Here,
    /// Nobody when it takes longer, `quiet` when the person did not ask for the save.
    Aside { quiet: bool },
}

/// Result of closing a tab with dirty-state checking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseOutcome {
    Closed(TabId),
    NeedsConfirmation(TabId),
    NotFound,
}

/// User choice resolving a [`PendingClosePrompt`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosePromptChoice {
    Save,
    DontSave,
    Cancel,
}

/// Confirmation state for closing one or more dirty tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingClosePrompt {
    pub tab_ids: Vec<TabId>,
    pub names: Vec<String>,
    pub closing_all: bool,
}

/// Lightweight read-only view of a tab for rendering the tab bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabSummary {
    pub id: TabId,
    pub index: usize,
    pub name: String,
    /// The quiet word behind the name of a comparison.
    pub note: &'static str,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub pinned: bool,
    /// The next file that is opened for a look takes the place of this one.
    pub preview: bool,
    pub read_only: bool,
    pub external_change: Option<ExternalChangeKind>,
    pub language_label: String,
    pub encoding_label: &'static str,
    pub line_ending_label: &'static str,
}

/// What a save does to a file's text first (`trim_whitespace`, `final_newline` in the settings). Both
/// are applied as one undoable step and only by saves the user asked for, never by the autosave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveTransforms {
    /// Strip spaces and tabs from the ends of lines.
    pub trim_whitespace: bool,
    /// End a non-empty file with a newline.
    pub final_newline: bool,
}

impl Default for SaveTransforms {
    /// The settings' own defaults: trim on, final newline off.
    fn default() -> Self {
        Self {
            trim_whitespace: true,
            final_newline: false,
        }
    }
}

impl SaveTransforms {
    /// What holds for the file at `path`: the `.editorconfig` files above it go before the settings.
    fn of_file(self, path: &Path) -> Self {
        let says = editorconfig_for_path(path, &DiskStorage);
        Self {
            trim_whitespace: says.trim_trailing_whitespace.unwrap_or(self.trim_whitespace),
            final_newline: says.insert_final_newline.unwrap_or(self.final_newline),
        }
    }

    /// The edits that tidy `document`, none when it is already tidy. Port of `Tidied` in
    /// `DawnScene.Conveniences.cs`: lines are `'\n'`-separated and only `' '` and `'\t'` are trimmed.
    pub fn edits_for(self, document: &TextDocument) -> Vec<TextEdit> {
        let mut edits = Vec::new();
        if !self.trim_whitespace && !self.final_newline {
            return edits;
        }
        let count = document.line_count();
        for line in 0..count {
            let text = document.line_at(line);
            let kept = if self.trim_whitespace {
                text.trim_end_matches([' ', '\t']).len()
            } else {
                text.len()
            };
            let last = line + 1 == count;
            // The last line has text left only when the file doesn't already end in a newline.
            let needs_newline = self.final_newline && last && kept > 0;
            if kept == text.len() && !needs_newline {
                continue;
            }
            edits.push(TextEdit {
                start: TextPosition::new(line, kept),
                end: TextPosition::new(line, text.len()),
                text: if needs_newline {
                    "\n".to_owned()
                } else {
                    String::new()
                },
            });
        }
        edits
    }
}

/// View configuration pushed from `settings` into open and newly created tabs.
#[derive(Debug, Clone, PartialEq)]
pub struct EditorViewConfig {
    pub base_font_px: f32,
    /// How high a line is, taken times the size of its text.
    pub line_spacing: f32,
    pub tab_size: usize,
    pub word_wrap: bool,
    pub minimap: bool,
    pub whitespace: WhitespaceMode,
    pub ligatures: bool,
    pub rulers: Vec<usize>,
    pub indent_guides: bool,
    pub linked_editing: bool,
    pub continue_lines: bool,
    pub unicode_highlight: bool,
    pub scroll_past_end: bool,
    pub bracket_scope_guides: bool,
    pub highlight_todos: bool,
    pub line_numbers: bool,
    pub sticky_scroll: bool,
    /// What is wrong with a line stands after its text.
    pub problems_in_lines: bool,
    /// Tab leaves the text and goes to the next control, for people who work without a mouse.
    pub tab_moves_focus: bool,
    /// A drag selects the same columns of every line.
    pub column_selection: bool,
    /// How two versions of a file are compared.
    pub diff: CompareLook,
}

impl Default for EditorViewConfig {
    fn default() -> Self {
        Self {
            base_font_px: 14.0,
            line_spacing: LINE_SPACING,
            tab_size: 4,
            word_wrap: false,
            minimap: true,
            whitespace: WhitespaceMode::None,
            ligatures: false,
            rulers: Vec::new(),
            indent_guides: true,
            linked_editing: true,
            continue_lines: true,
            unicode_highlight: true,
            scroll_past_end: true,
            bracket_scope_guides: true,
            highlight_todos: true,
            line_numbers: true,
            sticky_scroll: true,
            problems_in_lines: true,
            tab_moves_focus: false,
            column_selection: false,
            diff: CompareLook::default(),
        }
    }
}

/// One open document tab backed directly by Horizon's [`CodeEditor`].
pub struct EditorTab {
    id: TabId,
    name: String,
    path: Option<PathBuf>,
    /// The original filename of a named, unsaved tab, before its title was made unique.
    language_hint: Option<PathBuf>,
    pinned: bool,
    /// The file was opened for a look, see [`Self::is_preview`].
    preview: bool,
    saved_text: Arc<str>,
    /// The one before the saves that nobody has asked for yet, see [`Editor::take_saved_before`].
    saved_before: Option<Arc<str>>,
    /// The same copy as `saved_text` when the file has the line ends the editor works with.
    disk_text: Option<Arc<str>>,
    encoding: TextEncoding,
    saved_encoding: TextEncoding,
    line_ending: LineEnding,
    saved_line_ending: LineEnding,
    disk_stamp: Option<FileStamp>,
    external_change: ExternalChangeState,
    language_override: Option<String>,
    contains_nul_lossy: bool,
    /// The text lost bytes of its file when it was read, so it is not written back over it.
    bytes_lost: bool,
    diagnostics: Vec<DiagnosticItem>,
    diff: Option<Box<SideBySideDiff>>,
    /// A path-bound read-only stand-in for a file shown by something other than the text editor (a
    /// picture, a custom viewer). It carries the real path and name but holds no file text, so it
    /// is never read as UTF-8, saved, reloaded or watched, and it is never dirty.
    placeholder: bool,
    widget: CodeEditor,
    /// The editor is in a pane of the window, and `widget` only stands in for it: its text is not that of the file.
    widget_is_out: bool,
    /// The same for `diff`.
    diff_is_out: bool,
    /// Whether the text differs from the saved one, and which two texts that was said of. It is asked for every tab
    /// in every frame.
    compared: RefCell<Option<Compared>>,
    /// Which of the two groups of a split have it.
    groups: [bool; 2],
    /// The quiet word behind its name, for a comparison.
    note: &'static str,
}

/// The key of a document, the saved text it was compared with, and whether they differ.
type Compared = ((u64, u64), Arc<str>, bool);

impl EditorTab {
    pub fn id(&self) -> TabId {
        self.id
    }

    /// When the file was written last, as far as Hex has seen it.
    pub fn saved_at(&self) -> Option<std::time::SystemTime> {
        self.disk_stamp?.modified
    }

    /// Which of the two groups of a split have it.
    #[must_use]
    pub fn groups(&self) -> [bool; 2] {
        self.groups
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Which version of the file it shows, in a word, and nothing for the file itself.
    pub const fn note(&self) -> &'static str {
        self.note
    }

    /// Its name with that word, where nothing else says that it is a comparison.
    pub fn long_name(&self) -> String {
        if self.note.is_empty() { self.name.clone() } else { format!("{} ({})", self.name, self.note) }
    }

    /// What it shows is in its file, which somebody else writes, as Hex does for a notebook.
    pub(crate) fn text_is_saved(&mut self) {
        self.saved_text = self.widget.document().text().as_str().into();
    }

    /// Gives a tab with no file a name of its own (a multibuffer, a notebook) in place of `Untitled N`.
    pub fn set_display_name(&mut self, name: impl Into<String>) {
        self.name = name.into();
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn is_pinned(&self) -> bool {
        self.pinned
    }

    /// Whether the next file that is opened for a look takes the place of this one. One that somebody wrote in or
    /// pinned stays, also after it was saved or everything was undone.
    pub fn is_preview(&self) -> bool {
        let document = self.widget.document();
        self.preview && !self.pinned && !self.is_dirty() && !document.can_undo() && !document.can_redo()
    }

    pub fn set_pinned(&mut self, pinned: bool) {
        self.pinned = pinned;
    }

    /// Whether this tab only stands for a file shown by a preview (see [`Editor::open_placeholder`]).
    pub fn is_placeholder(&self) -> bool {
        self.placeholder
    }

    pub fn is_read_only(&self) -> bool {
        if self.placeholder {
            return true;
        }
        match self.diff.as_deref() {
            Some(diff) => !diff.is_editable(),
            None => self.widget.read_only,
        }
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        if self.placeholder {
            return;
        }
        match self.diff.as_deref_mut() {
            // A diff tab's editability follows its kind; only the working copy can be toggled.
            Some(diff) if diff.is_editable() => diff.right_editor_mut().read_only = read_only,
            Some(_) => {}
            None => self.widget.read_only = read_only,
        }
    }

    pub fn encoding(&self) -> TextEncoding {
        self.encoding
    }

    pub fn saved_encoding(&self) -> TextEncoding {
        self.saved_encoding
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn saved_line_ending(&self) -> LineEnding {
        self.saved_line_ending
    }

    pub fn bytes_lost(&self) -> bool {
        self.bytes_lost
    }

    pub fn contains_nul_lossy(&self) -> bool {
        self.contains_nul_lossy
    }

    pub fn external_change(&self) -> &ExternalChangeState {
        &self.external_change
    }

    /// The language of a tab without a file. One that isn't known leaves it as it is.
    pub fn set_language(&mut self, language: &str) {
        if self.widget.set_language_id(language) {
            self.language_override = Some(language.to_owned());
        }
    }

    pub fn language_override(&self) -> Option<&str> {
        self.language_override.as_deref()
    }

    fn set_texts(&mut self, saved: &str, disk: &str) {
        let (saved, disk) = shared_texts(saved, disk);
        let before = std::mem::replace(&mut self.saved_text, saved);
        self.saved_before.get_or_insert(before);
        self.disk_text = Some(disk);
    }

    pub fn saved_text(&self) -> &str {
        &self.saved_text
    }

    pub fn disk_text(&self) -> Option<&str> {
        self.disk_text.as_deref()
    }

    /// What was saved here last, and what another program has written into the file since.
    pub fn both_sides(&self) -> Option<(&str, &str)> {
        match &self.external_change {
            ExternalChangeState::Modified { text, .. } if !self.placeholder && self.diff.is_none() => Some((&self.saved_text, text)),
            _ => None,
        }
    }

    /// What another program has written counts as saved from now on. The text in the tab stays, and this gives the other one.
    fn settle_external_change(&mut self) -> Option<(Arc<str>, LineEnding)> {
        if !matches!(self.external_change, ExternalChangeState::Modified { .. }) {
            return None;
        }
        let ExternalChangeState::Modified { disk_text, text, encoding, line_ending, stamp } = std::mem::take(&mut self.external_change) else { return None };
        self.saved_text = Arc::clone(&text);
        self.saved_before = None;
        self.disk_text = Some(disk_text);
        (self.encoding, self.saved_encoding) = (encoding, encoding);
        (self.line_ending, self.saved_line_ending) = (line_ending, line_ending);
        self.disk_stamp = stamp;
        Some((text, line_ending))
    }

    /// Writes `edits` into the unsaved text, which has what another program wrote as well then and stays unsaved.
    pub fn join_external_change(&mut self, edits: &[FileEdit]) -> bool {
        if !apply_lsp_edits(self.widget.document_mut(), edits, PositionEncodingKind::Utf8) {
            return false;
        }
        if let Some((_, line_ending)) = self.settle_external_change() {
            self.widget.document_mut().set_line_ending(line_ending);
        }
        true
    }

    pub fn is_dirty(&self) -> bool {
        if self.placeholder {
            return false;
        }
        if let Some(diff) = &self.diff {
            return diff.is_right_dirty();
        }
        self.is_dirty_in(&self.widget)
    }

    /// Whether the text in `widget`, the one of this tab wherever it is now, has unsaved changes.
    /// For a tab that is neither a diff nor a placeholder.
    pub(crate) fn is_dirty_in(&self, widget: &CodeEditor) -> bool {
        self.text_differs(widget.document())
            || self.encoding != self.saved_encoding
            || self.line_ending != self.saved_line_ending
    }

    fn text_differs(&self, document: &TextDocument) -> bool {
        let key = document.text_key();
        let mut compared = self.compared.borrow_mut();
        if let Some((of, saved, differs)) = compared.as_ref()
            && *of == key
            && Arc::ptr_eq(saved, &self.saved_text)
        {
            debug_assert_eq!(*differs, !document.text_equals(&self.saved_text));
            return *differs;
        }
        let differs = !document.text_equals(&self.saved_text);
        *compared = Some((key, Arc::clone(&self.saved_text), differs));
        differs
    }

    pub fn is_diff(&self) -> bool {
        self.diff.is_some()
    }

    pub(crate) fn is_of(&self, path: &Path) -> bool {
        self.path.as_deref().is_some_and(|it| paths_equal(it, path))
    }

    pub fn diff(&self) -> Option<&SideBySideDiff> {
        self.diff.as_deref()
    }

    pub fn diff_mut(&mut self) -> Option<&mut SideBySideDiff> {
        self.diff.as_deref_mut()
    }

    pub fn diff_kind(&self) -> Option<DiffKind> {
        self.diff.as_deref().map(|d| d.kind)
    }

    /// Where the file is and which of its declarations the caret is in.
    pub fn breadcrumbs(&self, roots: &[PathBuf], outline: &[OutlineCrumb]) -> Vec<Crumb> {
        let outline = if self.can_split() { outline } else { &[] };
        breadcrumbs(self.path(), &self.name, roots, outline, self.caret().line)
    }

    pub fn can_split(&self) -> bool {
        self.diff.is_none() && !self.placeholder
    }

    pub fn caret(&self) -> TextPosition {
        match self.diff.as_deref() {
            Some(diff) => diff.focused_caret(),
            None => self.widget.caret_position(),
        }
    }

    /// 1-based `(line, column)` for status-bar display. The column counts what the caret steps over, not bytes.
    pub fn line_col_1based(&self) -> (usize, usize) {
        let pos = self.caret();
        let column = if self.is_diff() { pos.column } else { self.widget.document().grapheme_column(pos) };
        (pos.line + 1, column + 1)
    }

    pub fn language_id(&self) -> String {
        if let Some(id) = &self.language_override {
            return id.clone();
        }
        let first_line = self.widget.document().lines().first().map(String::as_str);
        if let Some(path) = self.language_path() {
            let path_str = path.to_string_lossy();
            if let Some(lang) = self
                .widget
                .registry()
                .language_for_file(&path_str, first_line)
            {
                return lang.id;
            }
        }
        PLAIN_TEXT.to_owned()
    }

    fn language_path(&self) -> Option<&Path> {
        self.path.as_deref().or(self.language_hint.as_deref())
    }

    /// Backups store the tab title, which can include the number appended by `new_file_named`.
    pub(crate) fn restore_numbered_language(&mut self) {
        let Some(title) = self.language_hint.as_deref().and_then(Path::to_str) else { return };
        let Some((original, number)) = title.rsplit_once(' ') else { return };
        let registry = self.widget.registry();
        if number.parse::<usize>().is_ok_and(|number| number >= 2)
            && registry.language_for_file(title, None).is_none()
            && registry.language_for_file(original, None).is_some()
        {
            self.widget.set_file_path(original);
            self.language_hint = Some(PathBuf::from(original));
        }
    }

    pub fn language_label(&self) -> String {
        let id = self.language_id();
        if id.eq_ignore_ascii_case(PLAIN_TEXT) {
            return "Plain Text".to_owned();
        }
        self.widget
            .registry()
            .language_for_id(&id)
            .map(|l| l.name)
            .unwrap_or(id)
    }

    pub fn diagnostics(&self) -> &[DiagnosticItem] {
        &self.diagnostics
    }

    pub fn diagnostic_counts(&self) -> (usize, usize) {
        count_diagnostics(&self.diagnostics)
    }

    /// The editor holding this tab's text. A diff tab answers with its working-copy pane, so
    /// commands, status and symbol lookups see the real source rather than the empty stand-in.
    pub fn editor(&self) -> &CodeEditor {
        match self.diff.as_deref() {
            Some(diff) => diff.right_editor(),
            None => &self.widget,
        }
    }

    pub fn editor_mut(&mut self) -> &mut CodeEditor {
        match self.diff.as_deref_mut() {
            Some(diff) => diff.right_editor_mut(),
            None => &mut self.widget,
        }
    }

    pub fn document(&self) -> &TextDocument {
        self.editor().document()
    }

    pub fn document_mut(&mut self) -> &mut TextDocument {
        self.editor_mut().document_mut()
    }

    pub fn summary(&self, index: usize) -> TabSummary {
        TabSummary {
            id: self.id,
            index,
            name: self.name.clone(),
            note: self.note,
            path: self.path.clone(),
            dirty: self.is_dirty(),
            pinned: self.pinned,
            preview: self.is_preview(),
            read_only: self.is_read_only(),
            external_change: self.external_change.kind(),
            language_label: self.language_label(),
            encoding_label: self.encoding.label(),
            line_ending_label: line_ending_label(self.line_ending),
        }
    }

    pub fn status_info(&self, errors: usize, warnings: usize) -> StatusInfo {
        let (line, column) = self.line_col_1based();
        StatusInfo {
            branch: None,
            file_label: self.name.clone(),
            language: self.language_label(),
            line,
            column,
            encoding: format!(
                "{} {}",
                self.encoding.label(),
                line_ending_label(self.line_ending)
            ),
            errors,
            warnings,
            message: String::new(),
            message_is_error: false,
        }
    }
}

/// The second view of a file that is shown beside itself. The tab has the text and its history.
struct Twin {
    widget: CodeEditor,
    is_set_up: bool,
}

/// Multi-document editor state manager for Hex IDE.
///
/// Cheap and side-effect-free on [`Editor::default`]: opens no files and performs
/// no disk I/O until explicitly instructed.
pub struct Editor {
    tabs: Vec<EditorTab>,
    active: Option<usize>,
    /// The tabs in the order they were in front last, the newest first.
    used: Vec<TabId>,
    next_id: u64,
    next_untitled: u64,
    config: EditorViewConfig,
    save_transforms: SaveTransforms,
    /// Whether `.editorconfig` files have a say in how a save tidies.
    uses_editorconfig: bool,
    zoom: f32,
    file_associations: Vec<(String, String)>,
    language_overrides: Vec<(PathBuf, String)>,
    diagnostics: Arc<[DiagnosticItem]>,
    closed_history: Vec<PathBuf>,
    /// The entries of `closed_history` that were placeholder tabs (reopened as placeholders).
    closed_placeholders: Vec<PathBuf>,
    nav_history: NavigationHistory,
    place_was: Option<NavLocation>,
    going_places: bool,
    edit_places: EditPlaces,
    split_enabled: bool,
    split_secondary: Option<TabId>,
    split_ratio: f32,
    /// The panes are above each other and not side by side. The upper one counts as the left one.
    split_stacked: bool,
    split_focused_secondary: bool,
    /// The active tab is in the left pane.
    split_active_left: bool,
    /// Where the next tab comes to the front, if somebody said so.
    aim: Option<groups::Aim>,
    twin: Option<Twin>,
    pending_close: Option<PendingClosePrompt>,
    last_external_poll: Option<Instant>,
    saves: saving::Saves,
    /// Texts of files that another thread has written beside them, for the saves that come next.
    pub(crate) ready: Vec<Prepared>,
    actions: ActionQueue,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active: None,
            used: Vec::new(),
            next_id: 1,
            next_untitled: 1,
            config: EditorViewConfig::default(),
            save_transforms: SaveTransforms::default(),
            uses_editorconfig: false,
            zoom: 1.0,
            file_associations: Vec::new(),
            language_overrides: Vec::new(),
            diagnostics: Vec::new().into(),
            closed_history: Vec::new(),
            closed_placeholders: Vec::new(),
            nav_history: NavigationHistory::default(),
            place_was: None,
            going_places: false,
            edit_places: EditPlaces::default(),
            split_enabled: false,
            split_secondary: None,
            split_ratio: 0.5,
            split_stacked: false,
            split_focused_secondary: false,
            split_active_left: true,
            aim: None,
            twin: None,
            pending_close: None,
            last_external_poll: None,
            saves: saving::Saves::default(),
            ready: Vec::new(),
            actions: ActionQueue::new(),
        }
    }
}

impl Editor {
    pub fn new() -> Self {
        Self::default()
    }

    // ---------------------------------------------------------------------
    // Tab queries & host widget access
    // ---------------------------------------------------------------------

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn active_tab(&self) -> Option<&EditorTab> {
        self.active.and_then(|i| self.tabs.get(i))
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut EditorTab> {
        self.active.and_then(|i| self.tabs.get_mut(i))
    }

    pub fn tab(&self, index: usize) -> Option<&EditorTab> {
        self.tabs.get(index)
    }

    pub fn tab_mut(&mut self, index: usize) -> Option<&mut EditorTab> {
        self.tabs.get_mut(index)
    }

    pub fn tab_by_id(&self, id: TabId) -> Option<(usize, &EditorTab)> {
        self.tabs.iter().enumerate().find(|(_, t)| t.id == id)
    }

    pub fn tab_by_id_mut(&mut self, id: TabId) -> Option<&mut EditorTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn tabs(&self) -> &[EditorTab] {
        &self.tabs
    }

    pub fn tab_summaries(&self) -> Vec<TabSummary> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| tab.summary(i))
            .collect()
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active_tab().and_then(EditorTab::path)
    }

    /// The breadcrumbs of the active tab (`UpdateCrumbs`): folders from the workspace folder down,
    /// the file, then the `outline` entries the caret's line is inside of. Empty without a tab, and
    /// for a diff (its title says where it is) only the file.
    pub fn active_breadcrumbs(&self, roots: &[PathBuf], outline: &[OutlineCrumb]) -> Vec<Crumb> {
        self.active_tab().map(|tab| tab.breadcrumbs(roots, outline)).unwrap_or_default()
    }

    pub fn open_paths(&self) -> Vec<PathBuf> {
        self.tabs.iter().filter_map(|t| t.path.clone()).collect()
    }

    pub fn has_dirty_tabs(&self) -> bool {
        self.tabs.iter().any(EditorTab::is_dirty)
    }

    /// The tab with the text of `path`. A comparison of the file is another tab, which stays what it is.
    pub fn index_of_path(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.diff.is_none() && tab.is_of(path))
    }

    /// What was in a file before it was saved from its tab, once for all the saves since the last time. `None` when that isn't
    /// known, as for a file that was new.
    pub(crate) fn take_saved_before(&mut self, path: &Path) -> Option<Arc<str>> {
        let at = self.index_of_path(path)?;
        self.tabs[at].saved_before.take()
    }

    /// The tab that comes forward when `path` is opened. A comparison in which somebody wrote is one too, because the file
    /// would otherwise be open twice with two different texts.
    fn index_to_open(&self, path: &Path) -> Option<usize> {
        self.index_of_path(path)
            .or_else(|| self.tabs.iter().position(|tab| tab.diff.is_some() && tab.is_of(path) && tab.is_dirty()))
    }

    /// The editor with the keyboard in the active tab. A comparison has several of them.
    pub fn active_widget(&self) -> Option<&CodeEditor> {
        let tab = self.active_tab()?;
        Some(tab.diff().map_or(&tab.widget, SideBySideDiff::focused_editor))
    }

    pub fn active_widget_mut(&mut self) -> Option<&mut CodeEditor> {
        let tab = self.active_tab_mut()?;
        Some(tab.diff.as_deref_mut().map_or(&mut tab.widget, SideBySideDiff::focused_editor_mut))
    }

    /// Swaps the real Horizon [`CodeEditor`] widget of tab `id` with `slot`.
    /// Lets a host mount the active tab's widget inside a `Ui` tree without
    /// losing undo history, folds, scroll, selections, or diagnostics.
    pub fn swap_tab_widget(&mut self, id: TabId, slot: &mut CodeEditor) -> bool {
        let Some(tab) = self.tab_by_id_mut(id) else {
            return false;
        };
        std::mem::swap(&mut tab.widget, slot);
        tab.widget_is_out = !tab.widget_is_out;
        true
    }

    /// Ends a drag in the text of a tab whose editor is in it, as when another one comes to the front.
    pub(crate) fn end_drag_in(&mut self, id: TabId) {
        if let Some(tab) = self.tab_by_id_mut(id) {
            tab.widget.end_drag();
        }
    }

    /// Swaps the real diff viewer of tab `id` with `slot` (the `Ui`-mounted stand-in), the way
    /// [`Self::swap_tab_widget`] mounts a [`CodeEditor`]. Returns `false` when `id` is not a diff tab.
    pub fn swap_tab_diff(&mut self, id: TabId, slot: &mut SideBySideDiff) -> bool {
        let Some(tab) = self.tab_by_id_mut(id) else {
            return false;
        };
        let Some(diff) = tab.diff.as_deref_mut() else {
            return false;
        };
        std::mem::swap(diff, slot);
        tab.diff_is_out = !tab.diff_is_out;
        true
    }

    pub fn status_info(&self) -> StatusInfo {
        let (errors, warnings) = self.diagnostic_counts();
        match self.active_tab() {
            Some(tab) => tab.status_info(errors, warnings),
            None => StatusInfo {
                errors,
                warnings,
                ..StatusInfo::default()
            },
        }
    }

    pub fn take_actions(&mut self) -> Vec<AppAction> {
        self.actions.drain().collect()
    }

    // ---------------------------------------------------------------------
    // Opening, creating, switching, and closing tabs
    // ---------------------------------------------------------------------

    /// Creates a new empty untitled text tab and makes it active.
    pub fn new_file(&mut self) -> TabId {
        let seq = self.next_untitled;
        self.next_untitled += 1;
        let name = if seq == 1 {
            "Untitled".to_owned()
        } else {
            format!("Untitled {seq}")
        };
        let id = self.alloc_id();
        let mut widget = CodeEditor::new("");
        self.configure_widget(&mut widget, None);
        widget.set_language_id(PLAIN_TEXT);

        let tab = EditorTab {
            id,
            name,
            path: None,
            language_hint: None,
            pinned: false,
            preview: false,
            saved_text: "".into(),
            saved_before: None,
            disk_text: None,
            encoding: TextEncoding::Utf8,
            saved_encoding: TextEncoding::Utf8,
            line_ending: LineEnding::Lf,
            saved_line_ending: LineEnding::Lf,
            disk_stamp: None,
            external_change: ExternalChangeState::Clean,
            language_override: Some(PLAIN_TEXT.to_owned()),
            contains_nul_lossy: false,
            bytes_lost: false,
            diagnostics: Vec::new(),
            diff: None,
            placeholder: false,
            widget,
            widget_is_out: false,
            diff_is_out: false,
            compared: RefCell::default(),
            groups: [false; 2],
            note: "",
        };
        self.tabs.push(tab);
        self.bring_forward(self.tabs.len() - 1);
        id
    }

    /// A new tab without a file under a name of its own, coloured as a file of that name would be.
    /// Another untitled tab with the name gets the new one a number.
    pub fn new_file_named(&mut self, requested_name: &str) -> TabId {
        let next = self.next_untitled;
        let id = self.new_file();
        let taken = |name: &str| {
            self.tabs
                .iter()
                .any(|tab| tab.id != id && tab.path.is_none() && tab.name == name)
        };
        let name = std::iter::once(requested_name.to_owned())
            .chain((2..).map(|n| format!("{requested_name} {n}")))
            .find(|name| !taken(name))
            .unwrap_or_else(|| requested_name.to_owned());
        // The numbers of new tabs go on after the ones that are taken.
        self.next_untitled = match name.strip_prefix("Untitled") {
            Some("") => next.max(2),
            Some(n) => n.trim().parse().map_or(next, |n: u64| next.max(n + 1)),
            None => next,
        };
        if let Some(tab) = self.tab_by_id_mut(id) {
            if !requested_name.starts_with("Untitled") {
                tab.widget.set_file_path(requested_name);
                tab.language_hint = Some(PathBuf::from(requested_name));
                tab.language_override = None;
            }
            tab.name = name;
        }
        id
    }

    /// Shows a text of Hex that nobody writes in, such as a commit, in a tab that is called `name`.
    pub fn open_text(&mut self, name: &str, language: &str, text: &str) -> TabId {
        let next = self.next_untitled;
        let id = self.new_file();
        // It takes no number away from a new file.
        self.next_untitled = next;
        if let Some(tab) = self.tab_by_id_mut(id) {
            tab.name = name.to_owned();
            tab.widget.set_language_id(language);
            tab.language_override = Some(language.to_owned());
            tab.widget.set_text(text);
            tab.text_is_saved();
            tab.set_read_only(true);
        }
        id
    }

    /// Opens a path-bound, read-only placeholder tab for `path` (a picture or other custom preview
    /// the text editor does not show). The tab carries the real path and file name and is never
    /// dirty, so session restore, Copy Path, Copy Relative Path, Reveal in Explorer and rename
    /// retargeting treat it as the file it stands for, and the file's bytes are never read as text.
    /// An existing tab for `path` is activated instead.
    pub fn open_placeholder(&mut self, path: &Path) -> TabId {
        if let Some(existing) = self.index_of_path(path) {
            self.select_tab(existing);
            return self.tabs[existing].id;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        self.push_placeholder(name, "", Some(path))
    }

    /// Opens a tab called `name` for something that is no single file, like two versions of an image. It has no
    /// path, so it doesn't come back with the session.
    pub fn open_stand_in(&mut self, name: String, note: &'static str) -> TabId {
        self.push_placeholder(name, note, None)
    }

    fn push_placeholder(&mut self, name: String, note: &'static str, path: Option<&Path>) -> TabId {
        let id = self.alloc_id();
        let mut widget = CodeEditor::new("");
        widget.read_only = true;
        self.configure_widget(&mut widget, path);
        widget.set_language_id(PLAIN_TEXT);
        let prev = self.active_tab().map(EditorTab::id);
        if prev.is_some() {
            self.record_nav_point();
        }
        self.tabs.push(EditorTab {
            id,
            name,
            path: path.map(Path::to_path_buf),
            language_hint: None,
            pinned: false,
            preview: false,
            saved_text: "".into(),
            saved_before: None,
            disk_text: None,
            encoding: TextEncoding::Utf8,
            saved_encoding: TextEncoding::Utf8,
            line_ending: LineEnding::Lf,
            saved_line_ending: LineEnding::Lf,
            disk_stamp: path.and_then(FileStamp::from_path),
            external_change: ExternalChangeState::Clean,
            language_override: Some(PLAIN_TEXT.to_owned()),
            contains_nul_lossy: false,
            bytes_lost: false,
            diagnostics: Vec::new(),
            diff: None,
            placeholder: true,
            widget,
            widget_is_out: false,
            diff_is_out: false,
            compared: RefCell::default(),
            groups: [false; 2],
            note,
        });
        let index = self.tabs.len() - 1;
        self.active = Some(index);
        self.sync_split_after_select(prev, id);
        id
    }

    /// Opens `path` in a tab (or activates the existing tab if already open).
    /// Returns [`EditorError::BinaryFile`] for files containing NUL bytes; use
    /// [`Editor::open_binary_as_text`] if the user chooses to open anyway.
    pub fn open(&mut self, path: &Path) -> Result<TabId, EditorError> {
        match self.open_checked(path)? {
            OpenOutcome::Opened(id) | OpenOutcome::AlreadyOpen(id) => Ok(id),
            OpenOutcome::BinaryPrompt { path, encoding } => {
                Err(EditorError::BinaryFile { path, encoding })
            }
        }
    }

    /// Opens `path` and distinguishes new tabs, already-open tabs, and binary prompts.
    pub fn open_checked(&mut self, path: &Path) -> Result<OpenOutcome, EditorError> {
        if let Some(existing) = self.index_to_open(path) {
            self.bring_forward(existing);
            return Ok(OpenOutcome::AlreadyOpen(self.tabs[existing].id));
        }

        let loaded = match read_document_file(path) {
            Err(_) if read_binary_lossy(path).is_some() => {
                return Ok(OpenOutcome::BinaryPrompt {
                    path: path.to_path_buf(),
                    encoding: TextEncoding::Utf8,
                });
            }
            loaded => loaded?,
        };
        if loaded.contains_nul {
            return Ok(OpenOutcome::BinaryPrompt {
                path: path.to_path_buf(),
                encoding: loaded.encoding,
            });
        }

        let id = self.insert_loaded_tab(path, loaded, false);
        Ok(OpenOutcome::Opened(id))
    }

    /// Opens `path` in a tab behind the one in front, for a change made to a file that is not on
    /// show. `None` when it cannot be read as text.
    pub fn open_background(&mut self, path: &Path) -> Option<TabId> {
        let front = self.active;
        // Neither group shows it.
        let split = std::mem::take(&mut self.split_enabled);
        let opened = match self.open_checked(path) {
            Ok(OpenOutcome::Opened(id) | OpenOutcome::AlreadyOpen(id)) => Some(id),
            _ => None,
        };
        self.split_enabled = split;
        self.active = front;
        self.adopt_tabs();
        opened
    }

    /// Opens a file even if it contains NUL bytes, replacing `\0` with `'\u{2400}'`
    /// just like C# Hex (`OpenTextWithEncoding(path, source.Replace('\0', '\u2400'), encoding)`).
    pub fn open_binary_as_text(&mut self, path: &Path) -> Result<TabId, EditorError> {
        if let Some(existing) = self.index_to_open(path) {
            self.bring_forward(existing);
            return Ok(self.tabs[existing].id);
        }

        let (mut loaded, bytes_lost) = match read_document_file(path) {
            Ok(loaded) => (loaded, false),
            Err(error) => (read_binary_lossy(path).ok_or(error)?, true),
        };
        let lossy = loaded.contains_nul;
        if lossy {
            loaded.text = loaded.text.replace('\0', &NUL_DISPLAY_CHAR.to_string()).into();
        }
        let id = self.insert_loaded_tab(path, loaded, lossy);
        if let Some(tab) = self.tabs.last_mut() {
            // A NUL shown as a sign would be saved as that sign.
            tab.bytes_lost = bytes_lost || lossy;
        }
        Ok(id)
    }

    /// Opens `path` and moves the caret to the requested 0-based `line` and `column`.
    pub fn open_at(
        &mut self,
        path: &Path,
        line: usize,
        column: usize,
    ) -> Result<TabId, EditorError> {
        self.record_nav_point();
        let id = self.open(path)?;
        self.go_to_position_raw(line, column);
        Ok(id)
    }

    pub fn jump_to_location(&mut self, location: &DocumentLocation) -> Result<TabId, EditorError> {
        self.open_at(&location.path, location.line, location.column)
    }

    pub fn select_tab(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            let prev = self.active_tab().map(EditorTab::id);
            let next = self.tabs[index].id;
            if prev != Some(next) {
                self.record_nav_point();
            }
            self.note_used();
            self.active = Some(index);
            self.note_used();
            self.sync_split_after_select(prev, next);
            true
        } else {
            false
        }
    }

    pub fn select_tab_id(&mut self, id: TabId) -> bool {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == id) {
            self.select_tab(idx)
        } else {
            false
        }
    }

    /// Remembers that the tab in front is the one used last. Costs a comparison while nothing changed.
    pub fn note_used(&mut self) {
        let Some(id) = self.active_tab().map(EditorTab::id) else {
            return;
        };
        if self.used.first() == Some(&id) {
            return;
        }
        let tabs = &self.tabs;
        self.used
            .retain(|used| *used != id && tabs.iter().any(|tab| tab.id == *used));
        self.used.insert(0, id);
    }

    /// Every tab, the one in front first and then the others as they were last used. The ones nobody
    /// looked at yet follow in the order of the strip.
    #[must_use]
    pub fn tabs_by_use(&self) -> Vec<TabId> {
        let front = self.active_tab().map(EditorTab::id);
        let mut order: Vec<TabId> = Vec::with_capacity(self.tabs.len());
        let used = self.used.iter().copied();
        let strip = self.tabs.iter().map(|tab| tab.id);
        for id in front.into_iter().chain(used).chain(strip) {
            if !order.contains(&id) && self.tabs.iter().any(|tab| tab.id == id) {
                order.push(id);
            }
        }
        order
    }

    pub fn next_tab(&mut self) -> bool {
        self.cycle_tabs(1)
    }

    pub fn prev_tab(&mut self) -> bool {
        self.cycle_tabs(-1)
    }

    pub fn pin_tab(&mut self, index: usize, pinned: bool) -> bool {
        let Some(tab) = self.tabs.get_mut(index) else {
            return false;
        };
        tab.pinned = pinned;
        tab.preview = false;
        // Keep pinned tabs grouped at the front of the strip, matching C# Hex.
        let active_id = self.active_tab().map(EditorTab::id);
        let tab = self.tabs.remove(index);
        let target = self.tabs.iter().take_while(|t| t.pinned).count();
        self.tabs.insert(target, tab);
        self.active = active_id.and_then(|id| self.tabs.iter().position(|t| t.id == id));
        true
    }

    /// Moves a tab along the strip. Pinned tabs stay in front of the others, and the tab in front stays there.
    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return false;
        }
        let active_id = self.active_tab().map(EditorTab::id);
        let tab = self.tabs.remove(from);
        let pinned = self.tabs.iter().filter(|tab| tab.pinned).count();
        let place = if tab.pinned { to.min(pinned) } else { to.max(pinned) };
        self.tabs.insert(place, tab);
        self.active = active_id.and_then(|id| self.tabs.iter().position(|t| t.id == id));
        place != from
    }

    /// Makes a tab the one for looking at files. Gives the tab that was it before, which is to be closed. One that is to
    /// stay by now, or that the other group has too, stays as an ordinary tab.
    pub fn begin_preview(&mut self, id: TabId) -> Option<TabId> {
        // Each group has one of its own.
        let (is_split, here) = (self.is_split(), self.group_in_use());
        let is_here = |tab: &EditorTab| !is_split || tab.groups[here];
        let is_only_here = |tab: &EditorTab| !is_split || !tab.groups[1 - here];
        let earlier = self
            .tabs
            .iter()
            .find(|tab| tab.id != id && tab.is_preview() && is_here(tab) && is_only_here(tab))
            .map(EditorTab::id);
        for tab in self.tabs.iter_mut().filter(|tab| is_here(tab)) {
            tab.preview = tab.id == id || Some(tab.id) == earlier;
        }
        earlier
    }

    /// Closes the tab that was only looked at and puts another in its place. It isn't among the closed tabs, which
    /// would only be a list of everything that was clicked.
    pub fn replace_preview(&mut self, gone: TabId, by: TabId) {
        let Some((place, _)) = self.tab_by_id(gone) else { return };
        let closed_before = self.closed_history.clone();
        self.close_tab_force(place);
        self.closed_history = closed_before;
        if let Some((now, _)) = self.tab_by_id(by) {
            self.move_tab(now, place);
        }
    }

    /// Makes a tab that is for looking at files an ordinary one. Whether it was one.
    pub fn keep_tab(&mut self, id: TabId) -> bool {
        self.tab_by_id_mut(id).is_some_and(|tab| std::mem::take(&mut tab.preview))
    }

    /// The same for the tabs that somebody has written in.
    pub fn keep_changed_tabs(&mut self) {
        for tab in &mut self.tabs {
            tab.preview = tab.is_preview();
        }
    }

    /// Marks a tab as one for looking at files, as it was in the last session.
    pub(crate) fn restore_preview(&mut self, id: TabId) {
        if let Some(tab) = self.tab_by_id_mut(id) {
            tab.preview = true;
        }
    }

    pub fn close_active(&mut self) -> CloseOutcome {
        match self.active {
            Some(i) => self.close_tab(i),
            None => CloseOutcome::NotFound,
        }
    }

    pub fn close_tab(&mut self, index: usize) -> CloseOutcome {
        let Some(tab) = self.tabs.get(index) else {
            return CloseOutcome::NotFound;
        };
        if tab.is_dirty() {
            return CloseOutcome::NeedsConfirmation(tab.id);
        }
        let id = tab.id;
        self.close_tab_force(index);
        CloseOutcome::Closed(id)
    }

    pub fn close_tab_force(&mut self, index: usize) -> Option<PathBuf> {
        if index >= self.tabs.len() {
            return None;
        }
        self.note_used();
        let was_in_front = self.active == Some(index);
        let removed = self.tabs.remove(index);
        let closed_id = removed.id;
        self.used.retain(|id| *id != closed_id);
        let closed_path = removed.path.clone();
        if let Some(path) = &closed_path {
            if removed.diff.is_none() {
                self.push_closed_history(path.clone(), removed.placeholder);
            }
        }
        self.nav_history.prune_closed_untitled(closed_id);
        let before = self
            .used
            .iter()
            .find_map(|id| self.tabs.iter().position(|tab| tab.id == *id));
        if self.tabs.is_empty() {
            self.active = None;
        } else if was_in_front && before.is_some() {
            // Back to what was looked at before, not to whatever stands beside it.
            self.active = before;
        } else if let Some(act) = self.active {
            if act >= self.tabs.len() {
                self.active = Some(self.tabs.len() - 1);
            } else if index < act {
                self.active = Some(act - 1);
            }
        }
        self.sync_split_after_close();
        closed_path
    }

    /// Closes all clean tabs of the group in use except `active` (and pinned tabs when `keep_pinned` is true).
    /// Returns IDs of dirty tabs that still need user confirmation.
    pub fn close_others(&mut self, keep_pinned: bool) -> Vec<TabId> {
        let keep_id = self.active_tab().map(EditorTab::id);
        self.close_matching(keep_pinned, self.only_group(), |tab| Some(tab.id) != keep_id)
    }

    /// Closes all clean tabs behind `active` in its group, those to the right of it.
    /// Returns IDs of dirty tabs that still need user confirmation.
    pub fn close_right(&mut self, keep_pinned: bool) -> Vec<TabId> {
        let Some(active) = self.active else { return Vec::new() };
        let right: Vec<TabId> = self.tabs[active + 1..].iter().map(EditorTab::id).collect();
        self.close_matching(keep_pinned, self.only_group(), |tab| right.contains(&tab.id))
    }

    /// Closes all clean tabs (keeping pinned tabs when `keep_pinned` is true).
    /// Returns IDs of dirty tabs that still need user confirmation.
    pub fn close_all(&mut self, keep_pinned: bool) -> Vec<TabId> {
        self.close_matching(keep_pinned, None, |_| true)
    }

    /// The group in use, `None` where there is only one.
    fn only_group(&self) -> Option<usize> {
        self.is_split().then(|| self.group_in_use())
    }

    pub fn reopen_closed(&mut self) -> Result<Option<TabId>, EditorError> {
        while let Some(path) = self.closed_history.pop() {
            if path.exists() {
                self.record_nav_point();
                // A picture or other preview comes back as its stand-in, never read as text.
                let was_placeholder = self
                    .closed_placeholders
                    .iter()
                    .any(|p| paths_equal(p, &path));
                self.closed_placeholders.retain(|p| !paths_equal(p, &path));
                if was_placeholder {
                    return Ok(Some(self.open_placeholder(&path)));
                }
                return self.open(&path).map(Some);
            }
        }
        Ok(None)
    }

    pub fn closed_history_len(&self) -> usize {
        self.closed_history.len()
    }

    pub fn closed_history(&self) -> &[PathBuf] {
        &self.closed_history
    }

    pub fn dirty_tabs(&self) -> Vec<(usize, TabId, String)> {
        self.tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.is_dirty())
            .map(|(i, t)| (i, t.id, t.name.clone()))
            .collect()
    }

    pub fn pending_close_prompt(&self) -> Option<&PendingClosePrompt> {
        self.pending_close.as_ref()
    }

    pub fn request_close_tab(&mut self, index: usize) -> Option<PendingClosePrompt> {
        let tab = self.tabs.get(index)?;
        if !tab.is_dirty() {
            self.close_tab_force(index);
            return None;
        }
        let prompt = PendingClosePrompt {
            tab_ids: vec![tab.id],
            names: vec![tab.name.clone()],
            closing_all: false,
        };
        self.pending_close = Some(prompt.clone());
        Some(prompt)
    }

    pub fn request_close_active(&mut self) -> Option<PendingClosePrompt> {
        let index = self.active?;
        self.request_close_tab(index)
    }

    pub fn request_close_others(&mut self, keep_pinned: bool) -> Option<PendingClosePrompt> {
        let dirty_ids = self.close_others(keep_pinned);
        self.ask_to_close(dirty_ids, false)
    }

    pub fn request_close_right(&mut self, keep_pinned: bool) -> Option<PendingClosePrompt> {
        let dirty_ids = self.close_right(keep_pinned);
        self.ask_to_close(dirty_ids, false)
    }

    pub fn request_close_all(&mut self, keep_pinned: bool) -> Option<PendingClosePrompt> {
        let dirty_ids = self.close_all(keep_pinned);
        self.ask_to_close(dirty_ids, true)
    }

    /// As [`Self::request_close_all`], but as long as one tab has changes none is closed, for whoever may still say no.
    pub fn request_exit(&mut self) -> Option<PendingClosePrompt> {
        let dirty_ids: Vec<TabId> = self.tabs.iter().filter(|tab| tab.is_dirty()).map(|tab| tab.id).collect();
        if dirty_ids.is_empty() {
            return self.request_close_all(false);
        }
        self.ask_to_close(dirty_ids, true)
    }

    fn ask_to_close(&mut self, dirty_ids: Vec<TabId>, closing_all: bool) -> Option<PendingClosePrompt> {
        if dirty_ids.is_empty() {
            return None;
        }
        let names = dirty_ids
            .iter()
            .filter_map(|&id| self.tab_by_id(id).map(|(_, t)| t.name.clone()))
            .collect();
        let prompt = PendingClosePrompt {
            tab_ids: dirty_ids,
            names,
            closing_all,
        };
        self.pending_close = Some(prompt.clone());
        Some(prompt)
    }

    /// Resolves the active close-confirmation prompt. Returns `true` when all targeted
    /// tabs were closed (or `false` if cancelled or waiting on Save As / conflict).
    pub fn resolve_close_prompt(&mut self, choice: ClosePromptChoice) -> Result<bool, EditorError> {
        let Some(prompt) = self.pending_close.take() else {
            return Ok(true);
        };
        match choice {
            ClosePromptChoice::Cancel => Ok(false),
            ClosePromptChoice::DontSave => {
                for id in prompt.tab_ids {
                    if let Some((idx, _)) = self.tab_by_id(id) {
                        self.close_tab_force(idx);
                    }
                }
                Ok(true)
            }
            ClosePromptChoice::Save => {
                let mut blocked = Vec::new();
                for id in prompt.tab_ids {
                    let Some((idx, _)) = self.tab_by_id(id) else {
                        continue;
                    };
                    match self.save_tab_inner(idx, None, false)? {
                        SaveOutcome::Saved(_) | SaveOutcome::Writing(_) | SaveOutcome::Unchanged(_) => {
                            if let Some((still, _)) = self.tab_by_id(id) {
                                self.close_tab_force(still);
                            }
                        }
                        SaveOutcome::NeedsPath
                        | SaveOutcome::ExternalConflict(_)
                        | SaveOutcome::ReadOnly => {
                            blocked.push(id);
                        }
                    }
                }
                if blocked.is_empty() {
                    Ok(true)
                } else {
                    let names = blocked
                        .iter()
                        .filter_map(|&id| self.tab_by_id(id).map(|(_, t)| t.name.clone()))
                        .collect();
                    self.pending_close = Some(PendingClosePrompt {
                        tab_ids: blocked,
                        names,
                        closing_all: prompt.closing_all,
                    });
                    Ok(false)
                }
            }
        }
    }

    // ---------------------------------------------------------------------
    // Diff viewer (unified & side-by-side)
    // ---------------------------------------------------------------------

    /// Opens or refreshes a diff tab for `path` using real `before` and `after` source text.
    pub fn open_diff(
        &mut self,
        path: &Path,
        kind: DiffKind,
        title: impl Into<String>,
        before: &str,
        after: &str,
        line: Option<usize>,
    ) -> TabId {
        let title = title.into();
        let existing = self.tabs.iter().position(|t| {
            t.diff
                .as_deref()
                .is_some_and(|d| d.kind == kind && paths_equal(d.path(), path))
        });
        if let Some(index) = existing.filter(|&index| self.tabs[index].is_dirty()) {
            // Another view would drop what was typed into this one.
            self.actions.push(AppAction::StatusMessage {
                text: format!("'{}' has unsaved changes and wasn't reloaded", self.tabs[index].name),
                is_error: false,
            });
            self.select_tab(index);
            return self.tabs[index].id;
        }

        // A right side that can be saved needs all that the tab of a file knows about it. `after` may be older
        // than the file, and it has neither its encoding nor its ends of lines.
        let file = kind.is_editable().then(|| read_document_file(path));
        let locked = match &file {
            Some(Ok(file)) => file.contains_nul,
            Some(Err(EditorError::NotFound(_))) | None => false,
            Some(Err(_)) => true,
        };
        let file = file.and_then(Result::ok).filter(|_| !locked);
        let after = match &file {
            Some(file) if kind == DiffKind::Changes => &file.text,
            _ => after,
        };

        let tab_idx = if let Some(idx) = existing {
            // Where it was scrolled to and what was folded away stay when nothing is new.
            let tab = &mut self.tabs[idx];
            if let Some(diff) = tab.diff.as_deref_mut() {
                diff.title.clone_from(&title);
                diff.take_versions(before, Some(after));
                if let Some(target_line) = line {
                    diff.jump_to_line(target_line);
                }
            }
            tab.name = title;
            tab.saved_text = after.into();
            idx
        } else {
            let id = self.alloc_id();
            let mut diff_view = diff::compare(path, &title, kind, before, after);
            diff::dress(&mut diff_view, &self.config, self.zoom);
            if let Some(target_line) = line {
                diff_view.jump_to_line(target_line);
            }
            let mut placeholder = CodeEditor::new("");
            placeholder.read_only = true;
            self.configure_widget(&mut placeholder, Some(path));
            self.tabs.push(EditorTab {
                id,
                name: title,
                path: Some(path.to_path_buf()),
                language_hint: None,
                pinned: false,
                preview: false,
                saved_text: after.into(),
                saved_before: None,
                disk_text: None,
                encoding: TextEncoding::Utf8,
                saved_encoding: TextEncoding::Utf8,
                line_ending: LineEnding::Lf,
                saved_line_ending: LineEnding::Lf,
                disk_stamp: None,
                external_change: ExternalChangeState::Clean,
                language_override: None,
                contains_nul_lossy: false,
                bytes_lost: false,
                diagnostics: Vec::new(),
                diff: Some(Box::new(diff_view)),
                placeholder: false,
                widget: placeholder,
                widget_is_out: false,
                diff_is_out: false,
                compared: RefCell::default(),
                groups: [false; 2],
                note: kind.note(),
            });
            self.tabs.len() - 1
        };

        let tab = &mut self.tabs[tab_idx];
        if locked && let Some(diff) = tab.diff.as_deref_mut() {
            // It isn't text that can be written back.
            diff.set_editable(false);
        }
        tab.disk_text = file.as_ref().map(|file| Arc::clone(&file.disk_text));
        tab.encoding = file.as_ref().map_or(TextEncoding::Utf8, |file| file.encoding);
        tab.saved_encoding = tab.encoding;
        tab.line_ending = file.as_ref().map_or(LineEnding::Lf, |file| file.line_ending);
        tab.saved_line_ending = tab.line_ending;
        tab.disk_stamp = file.and_then(|file| file.stamp);

        let id = self.tabs[tab_idx].id;
        self.select_tab(tab_idx);
        id
    }

    /// Opens a comparison of `before` and `after`, two texts that may have nothing to do with each other, for `path`.
    pub fn open_side_by_side_diff(
        &mut self,
        path: &Path,
        title: impl Into<String>,
        before: &str,
        after: &str,
    ) -> TabId {
        self.open_diff(path, DiffKind::Compare, title, before, after, None)
    }

    /// Compares the active document buffer against its file on disk (`DawnScene.CompareWithSaved`).
    pub fn compare_active_with_saved(&mut self) -> Result<Option<TabId>, EditorError> {
        let Some(tab) = self.active_tab() else {
            return Ok(None);
        };
        if tab.is_diff() {
            return Ok(None);
        }
        let Some(path) = tab.path.clone() else {
            return Ok(None);
        };
        let loaded = read_again(&path, tab.saved_encoding, tab.disk_text.as_deref())?;
        let after = tab.widget.document().text();
        if *after == *loaded.text {
            self.actions.push(AppAction::StatusMessage {
                text: format!("No unsaved changes in '{}'", tab.name),
                is_error: false,
            });
            return Ok(None);
        }
        let title = tab.name.clone();
        let line = Some(tab.caret().line);
        Ok(Some(self.open_diff(
            &path,
            DiffKind::Saved,
            title,
            &loaded.text,
            &after,
            line,
        )))
    }

    pub fn active_diff(&self) -> Option<&SideBySideDiff> {
        self.active_tab().and_then(EditorTab::diff)
    }

    pub fn active_diff_mut(&mut self) -> Option<&mut SideBySideDiff> {
        self.active_tab_mut().and_then(EditorTab::diff_mut)
    }

    /// Goes between one text and two beside each other. `false` when the active tab is not a diff.
    pub fn toggle_active_diff_mode(&mut self) -> bool {
        let Some(diff) = self.active_diff_mut() else { return false };
        let unified = !diff.look().unified;
        diff.show_unified(unified);
        true
    }

    /// Alt+F5 / Shift+Alt+F5 in a diff tab: the next change after the caret or the one before it,
    /// without wrapping. `None` when the active tab is not a diff.
    pub fn step_diff_change(&mut self, forward: bool) -> Option<ChangeStep> {
        Some(self.active_diff_mut()?.step_change(forward))
    }

    pub fn next_diff_hunk(&mut self) -> Option<usize> {
        self.active_diff_mut()?.next_hunk()
    }

    pub fn prev_diff_hunk(&mut self) -> Option<usize> {
        self.active_diff_mut()?.prev_hunk()
    }

    /// Closes any unstaged `Changes` diff tabs referencing `path` (matches `CloseChangesOf`). One with unsaved
    /// changes stays, nobody was asked about them.
    pub fn close_diffs_for_path(&mut self, path: &Path) {
        let mut i = 0;
        while i < self.tabs.len() {
            let matches = self.tabs[i].diff.as_deref().is_some_and(|d| {
                d.kind == DiffKind::Changes && !d.is_right_dirty() && paths_equal(d.path(), path)
            });
            if matches {
                self.close_tab_force(i);
            } else {
                i += 1;
            }
        }
    }

    // ---------------------------------------------------------------------
    // Back / Forward navigation history
    // ---------------------------------------------------------------------

    pub fn record_nav_point(&mut self) {
        if let Some(loc) = self.current_nav_location() {
            self.nav_history.record(loc);
        }
    }

    pub fn can_navigate_back(&self) -> bool {
        self.nav_history.can_go_back()
    }

    pub fn can_navigate_forward(&self) -> bool {
        self.nav_history.can_go_forward()
    }

    /// Alt+Left: back to the place the caret was. Places in files that are gone are skipped.
    pub fn navigate_back(&mut self) -> Result<bool, EditorError> {
        self.navigate(true)
    }

    /// Alt+Right: on to the place left by going back.
    pub fn navigate_forward(&mut self) -> Result<bool, EditorError> {
        self.navigate(false)
    }

    fn navigate(&mut self, back: bool) -> Result<bool, EditorError> {
        let open: Vec<TabId> = self.tabs.iter().map(|t| t.id).collect();
        self.nav_history.prune_top(back, |loc| {
            open.contains(&loc.tab_id) || loc.path.as_deref().is_some_and(Path::exists)
        });
        let current = self.current_nav_location();
        let target = if back {
            self.nav_history.go_back(current)
        } else {
            self.nav_history.go_forward(current)
        };
        let Some(target) = target else {
            return Ok(false);
        };
        self.going_places = true;
        self.apply_nav_location(&target)?;
        Ok(true)
    }

    /// Remembers that somebody wrote at the caret of a tab.
    pub fn note_edit(&mut self, id: TabId, caret: TextPosition) {
        if let Some((_, tab)) = self.tab_by_id(id).filter(|(_, tab)| !tab.is_diff() && !tab.placeholder) {
            let path = tab.path.clone();
            self.edit_places.note(id, path.as_deref(), caret.line, caret.column);
        }
    }

    /// Goes to where somebody wrote last, and asked again to the place before that. `false` when there is none.
    pub fn go_to_last_edit(&mut self) -> Result<bool, EditorError> {
        let open: Vec<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        let is_there =
            |place: &NavLocation| open.contains(&place.tab_id) || place.path.as_deref().is_some_and(Path::exists);
        let here = self.current_nav_location();
        let Some(place) = self.edit_places.step_back(here.as_ref(), is_there) else {
            return Ok(false);
        };
        self.record_nav_point();
        self.going_places = true;
        self.apply_nav_location(&place)?;
        Ok(true)
    }

    /// Per-frame place tracking (`DawnScene.UpdatePlaces`): feed it where the caret of the mounted
    /// active document is (`None` when there is none, or it is a diff). A place is noted when the
    /// caret jumps into another tab or [`PLACE_JUMP_LINES`] lines away in one go; typing and stepping
    /// about do not count. Hosts that mount the live widget elsewhere pass its caret here.
    pub fn note_place(&mut self, caret: Option<(TabId, TextPosition)>) {
        // Asked every frame: a caret that stood still in the same file is not a new place.
        if let (Some((id, pos)), Some(was)) = (caret, &self.place_was)
            && was.tab_id == id
            && was.line == pos.line
            && was.column == pos.column
            && self.tab_by_id(id).is_some_and(|(_, tab)| {
                tab.diff.is_none() && !tab.placeholder && tab.path == was.path
            })
        {
            return;
        }
        let now = caret.and_then(|(id, pos)| {
            let (_, tab) = self.tab_by_id(id)?;
            if tab.diff.is_some() || tab.placeholder {
                return None;
            }
            Some(NavLocation {
                tab_id: id,
                path: tab.path.clone(),
                line: pos.line,
                column: pos.column,
            })
        });
        if now == self.place_was {
            return;
        }
        if !self.going_places
            && let (Some(was), Some(here)) = (&self.place_was, &now)
            && (was.tab_id != here.tab_id || was.line.abs_diff(here.line) >= PLACE_JUMP_LINES)
        {
            self.nav_history.remember(was.clone());
        }
        self.going_places = false;
        self.place_was = now;
    }

    // ---------------------------------------------------------------------
    // Split-editor current-document consistency
    // ---------------------------------------------------------------------

    pub fn is_split(&self) -> bool {
        self.split_enabled && self.split_secondary.is_some()
    }

    pub fn split_tabs(&self) -> (Option<TabId>, Option<TabId>) {
        let primary = self.active_tab().map(EditorTab::id);
        (primary, self.split_secondary.filter(|_| self.split_enabled))
    }

    /// Whether both panes show the active file.
    pub fn is_twin(&self) -> bool {
        self.is_split()
            && self.twin.is_some()
            && self.split_secondary == self.active_tab().map(EditorTab::id)
    }

    /// Whether the pane with the active tab is the left one of a split.
    pub fn active_pane_is_left(&self) -> bool {
        self.split_active_left || !self.is_split()
    }

    pub fn set_active_pane_left(&mut self, left: bool) {
        self.split_active_left = left;
    }

    /// Shows the active file a second time beside itself, with a caret, scroll and folds of its own.
    pub fn split_with_itself(&mut self) -> bool {
        let Some(active) = self.active_tab().filter(|tab| tab.can_split()) else {
            return false;
        };
        let (id, twin) = (active.id, Twin::of(active));
        if !self.is_split() {
            self.begin_groups(0);
        }
        if let Some(tab) = self.tab_by_id_mut(id) {
            tab.groups = [true; 2];
        }
        self.twin = Some(twin);
        self.split_enabled = true;
        self.split_secondary = Some(id);
        self.split_focused_secondary = false;
        // The new pane is the one that is used next, so a file opened now comes up in it.
        self.split_active_left = false;
        true
    }

    /// Exchanges the second view of the active file with `slot`, the way [`Self::swap_tab_widget`]
    /// does it with the editor of a tab.
    pub fn swap_twin_widget(&mut self, slot: &mut CodeEditor) -> bool {
        let Some(mut twin) = self.twin.take() else {
            return false;
        };
        if !twin.is_set_up {
            let tab = self.active_tab();
            self.configure_widget(&mut twin.widget, tab.and_then(EditorTab::language_path));
            if let Some(id) = tab.and_then(EditorTab::language_override) {
                twin.widget.set_language_id(id);
            }
            twin.is_set_up = true;
        }
        std::mem::swap(&mut twin.widget, slot);
        self.twin = Some(twin);
        true
    }

    /// The panes of a file shown twice changed their roles: the one with the text is on the other side.
    pub fn turn_twin(&mut self) {
        self.split_active_left = !self.split_active_left;
    }

    /// Settings or the language changed: the second view takes them over when it is next shown.
    fn twin_needs_setup(&mut self) {
        if let Some(twin) = &mut self.twin {
            twin.is_set_up = false;
        }
    }

    pub fn is_split_stacked(&self) -> bool {
        self.split_stacked
    }

    pub fn set_split_stacked(&mut self, stacked: bool) {
        self.split_stacked = stacked;
    }

    pub fn split_ratio(&self) -> f32 {
        self.split_ratio
    }

    pub fn set_split_ratio(&mut self, ratio: f32) {
        self.split_ratio = ratio.clamp(0.15, 0.85);
    }

    pub fn focused_tab_id(&self) -> Option<TabId> {
        if self.is_split() && self.split_focused_secondary {
            return self.split_secondary;
        }
        self.active_tab().map(EditorTab::id)
    }

    pub fn focus_split_pane(&mut self, secondary: bool) -> bool {
        if secondary && !self.is_split() {
            return false;
        }
        self.split_focused_secondary = secondary;
        true
    }

    /// Shows the active file twice, side by side or above each other. The same again goes back to one pane, and the other
    /// way turns the two panes.
    pub fn toggle_split(&mut self, stacked: bool) -> bool {
        if self.is_split() && self.split_stacked == stacked {
            self.unsplit();
            return false;
        }
        if !self.is_split() && !self.split_with_itself() {
            return false;
        }
        self.split_stacked = stacked;
        true
    }

    pub fn open_to_side(&mut self, id: TabId) -> bool {
        let Some((_, target)) = self.tab_by_id(id) else {
            return false;
        };
        if !target.can_split() {
            return false;
        }
        let is_active = self.active_tab().map(EditorTab::id) == Some(id);
        if !self.is_split() {
            self.split_stacked = false;
            if is_active {
                return self.split_with_itself();
            }
            self.begin_groups(0);
            self.split_enabled = true;
            self.split_active_left = true;
        }
        let side = usize::from(self.split_active_left);
        if let Some(tab) = self.tab_by_id_mut(id) {
            tab.groups[side] = true;
        }
        self.split_secondary = Some(id);
        self.split_focused_secondary = !is_active;
        self.pair_up();
        true
    }

    pub fn unsplit(&mut self) {
        self.split_enabled = false;
        self.split_secondary = None;
        self.split_focused_secondary = false;
        self.twin = None;
        self.aim = None;
    }

    // ---------------------------------------------------------------------
    // Saving, Save As, and Reverting
    // ---------------------------------------------------------------------

    /// Re-points the open tab for `old` at `new` after the caller confirmed the filesystem rename.
    ///
    /// Keeps `TabId`, dirty state, buffer, selection, undo history, saved/disk snapshots and the
    /// change-watch stamp. Performs no file I/O and never saves. Diff tabs, jump history and the
    /// reopen list that reference `old` follow along. Returns `true` when anything was retargeted;
    /// returns `false` (changing nothing) when `old` is not open, or when `new` is already open
    /// in another tab (or would duplicate an existing diff tab).
    pub fn retarget_path(&mut self, old: &Path, new: &Path) -> bool {
        if old.as_os_str().is_empty() || new.as_os_str().is_empty() {
            return false;
        }
        let primary = self.tabs.iter().position(|t| {
            t.diff.is_none() && t.path.as_deref().is_some_and(|p| paths_equal(p, old))
        });

        // Validate everything before mutating so a rejection leaves all tabs untouched.
        for (i, tab) in self.tabs.iter().enumerate() {
            let Some(tab_path) = tab.path.as_deref() else {
                continue;
            };
            match tab.diff.as_deref() {
                None => {
                    if Some(i) != primary && paths_equal(tab_path, new) {
                        return false;
                    }
                }
                Some(diff) => {
                    if paths_equal(diff.path(), old) {
                        let clash = self.tabs.iter().enumerate().any(|(j, other)| {
                            j != i
                                && other.diff.as_deref().is_some_and(|d| {
                                    d.kind == diff.kind
                                        && paths_equal(d.path(), new)
                                        && !paths_equal(d.path(), old)
                                })
                        });
                        if clash {
                            return false;
                        }
                    }
                }
            }
        }

        let mut changed = false;
        let new_name = new
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| new.to_string_lossy().into_owned());

        if let Some(index) = primary {
            let new_key = new.to_string_lossy().into_owned();
            let old_key = self.tabs[index]
                .path
                .as_deref()
                .map(|p| p.to_string_lossy().into_owned());
            let had_override = self.tabs[index].language_override.clone();
            let tab = &mut self.tabs[index];
            tab.path = Some(new.to_path_buf());
            tab.name = new_name.clone();
            if let Some(old_key) = old_key {
                tab.widget.registry_mut().set_override(&old_key, None);
            }
            match &had_override {
                Some(lang_id) => {
                    tab.widget
                        .registry_mut()
                        .set_override(&new_key, Some(lang_id.as_str()));
                }
                None => tab.widget.set_file_path(&new_key),
            }
            tab.diagnostics = diagnostics::apply_bridge_diagnostics(
                &mut tab.widget,
                Some(new),
                &self.diagnostics,
            );
            if let Some(lang_id) = had_override {
                self.set_stored_override(old.to_path_buf(), None);
                self.set_stored_override(new.to_path_buf(), Some(lang_id));
            } else {
                self.language_overrides
                    .retain(|(p, _)| !paths_equal(p, old) || paths_equal(p, new));
            }
            changed = true;
        }

        for tab in &mut self.tabs {
            let Some(diff) = tab.diff.as_deref_mut() else {
                continue;
            };
            if paths_equal(diff.path(), old) {
                diff::retarget(diff, new);
                tab.path = Some(new.to_path_buf());
                changed = true;
            }
        }

        if changed {
            self.nav_history.retarget_path(old, new);
            for entry in self
                .closed_history
                .iter_mut()
                .chain(self.closed_placeholders.iter_mut())
            {
                if paths_equal(entry, old) {
                    *entry = new.to_path_buf();
                }
            }
            let mut seen: Vec<PathBuf> = Vec::new();
            for entry in self.closed_history.drain(..).rev().collect::<Vec<_>>() {
                if !seen.iter().any(|p| paths_equal(p, &entry)) {
                    seen.push(entry);
                }
            }
            seen.reverse();
            self.closed_history = seen;
        }
        changed
    }

    pub fn save_active(&mut self) -> Result<SaveOutcome, EditorError> {
        let Some(index) = self.active else {
            return Err(EditorError::MissingPath);
        };
        self.save_tab_inner(index, None, false)
    }

    /// Saves the active tab without holding up the window when the disk is busy. The file gets the text as it is
    /// now, whatever is typed before it is written.
    pub fn save_active_aside(&mut self, tidy: bool) -> Result<SaveOutcome, EditorError> {
        let Some(index) = self.active else {
            return Err(EditorError::MissingPath);
        };
        self.save_tab_aside(index, tidy)
    }

    /// Like [`Self::save_active_aside`] for any tab.
    pub fn save_tab_aside(&mut self, index: usize, tidy: bool) -> Result<SaveOutcome, EditorError> {
        self.save_tab_core(index, None, false, tidy, Wait::Aside { quiet: false })
    }

    /// The save settings the next saves tidy files with.
    pub fn save_transforms(&self) -> SaveTransforms {
        self.save_transforms
    }

    /// Sets `trim_whitespace` and `final_newline` from the settings, to be pushed with
    /// [`Editor::apply_editor_settings`] whenever they change.
    pub fn set_save_transforms(&mut self, transforms: SaveTransforms) {
        self.save_transforms = transforms;
    }

    /// Whether the `.editorconfig` files above a file go before the save settings.
    pub fn set_uses_editorconfig(&mut self, uses: bool) {
        self.uses_editorconfig = uses;
    }

    /// Saves a tab as it is, without tidying it. Auto Save goes through here, a file being typed into is never rewritten
    /// behind the caret. It only waits until the file is on the disk with `here`.
    pub fn save_tab_quietly(&mut self, index: usize, here: bool) -> Result<SaveOutcome, EditorError> {
        let wait = if here { Wait::Here } else { Wait::Aside { quiet: true } };
        self.save_tab_core(index, None, false, false, wait)
    }

    /// Writes a tab over whatever its file has now.
    pub fn save_tab_force(&mut self, index: usize) -> Result<SaveOutcome, EditorError> {
        self.save_tab_inner(index, None, true)
    }

    pub fn save_tab(&mut self, index: usize) -> Result<SaveOutcome, EditorError> {
        self.save_tab_inner(index, None, false)
    }

    pub fn save_active_as(&mut self, path: &Path) -> Result<SaveOutcome, EditorError> {
        let Some(index) = self.active else {
            return Err(EditorError::MissingPath);
        };
        self.save_tab_inner(index, Some(path), false)
    }

    pub fn save_as(&mut self, index: usize, path: &Path) -> Result<SaveOutcome, EditorError> {
        self.save_tab_inner(index, Some(path), false)
    }

    pub fn save_all(&mut self) -> Vec<(TabId, Result<SaveOutcome, EditorError>)> {
        self.save_all_core(Wait::Here)
    }

    /// Like [`Self::save_all`] without holding up the window when the disk is busy.
    pub fn save_all_aside(&mut self) -> Vec<(TabId, Result<SaveOutcome, EditorError>)> {
        self.save_all_core(Wait::Aside { quiet: false })
    }

    fn save_all_core(&mut self, wait: Wait) -> Vec<(TabId, Result<SaveOutcome, EditorError>)> {
        let mut results = Vec::new();
        for index in 0..self.tabs.len() {
            let tab = &self.tabs[index];
            if !tab.is_dirty() || tab.path.is_none() || tab.is_read_only() {
                continue;
            }
            let id = tab.id;
            let outcome = self.save_tab_core(index, None, false, true, wait);
            results.push((id, outcome));
        }
        results
    }

    pub fn revert_active(&mut self) -> Result<bool, EditorError> {
        let Some(index) = self.active else {
            return Ok(false);
        };
        if self.tabs[index].path.is_none() {
            return Ok(false);
        }
        self.reload_tab(index)?;
        Ok(true)
    }

    pub fn reload_tab(&mut self, index: usize) -> Result<(), EditorError> {
        let Some(path) = self.tabs.get(index).and_then(|t| t.path.clone()) else {
            return Err(EditorError::InvalidTab(index));
        };
        if self.tabs[index].placeholder {
            // Nothing of the file is held as text; the preview reloads its own picture.
            return Ok(());
        }
        // What Hex is still writing belongs to the file that is read.
        self.finish_saves();
        if self.tabs[index].diff.as_deref().is_some_and(|diff| !diff.is_editable()) {
            // It compares two texts that aren't the file.
            return Ok(());
        }
        let tab = &self.tabs[index];
        let loaded = read_again(&path, tab.saved_encoding, tab.disk_text.as_deref())?;
        self.show_loaded(index, loaded);
        Ok(())
    }

    /// Reads the file of the shown tab in another encoding. `false` when not all of its bytes have a character there, and
    /// then the file can't be saved from here. Nothing happens to a tab with unsaved changes that can be saved first.
    pub fn reopen_active_as(&mut self, encoding: TextEncoding) -> Result<bool, EditorError> {
        self.finish_saves();
        let may = |tab: &EditorTab| (!tab.is_dirty() || tab.bytes_lost) && !tab.is_diff();
        let index = self.active.filter(|&index| may(&self.tabs[index]));
        let index = index.ok_or(EditorError::MissingPath)?;
        let path = self.tabs[index].path.clone().ok_or(EditorError::MissingPath)?;
        let (loaded, lost) = read_as(&path, encoding)?;
        self.tabs[index].bytes_lost = lost;
        self.show_loaded(index, loaded);
        Ok(!lost)
    }

    fn show_loaded(&mut self, index: usize, mut loaded: LoadedFile) {
        let lossy = loaded.contains_nul;
        if lossy {
            loaded.text = loaded.text.replace('\0', &NUL_DISPLAY_CHAR.to_string()).into();
        }
        let tab = &mut self.tabs[index];
        tab.saved_text = Arc::clone(&loaded.text);
        tab.saved_before = None;
        tab.disk_text = Some(Arc::clone(&loaded.disk_text));
        tab.encoding = loaded.encoding;
        tab.saved_encoding = loaded.encoding;
        tab.line_ending = loaded.line_ending;
        tab.saved_line_ending = loaded.line_ending;
        tab.disk_stamp = loaded.stamp;
        tab.contains_nul_lossy = lossy;
        tab.bytes_lost |= lossy;
        tab.external_change = ExternalChangeState::Clean;
        // Preserve undo when reverting so an accidental reload can be undone.
        if let Some(diff) = tab.diff.as_deref_mut() {
            let is_saved = diff.kind == DiffKind::Saved;
            diff.read_again(is_saved.then_some(&*loaded.text), &loaded.text);
            if lossy {
                diff.set_editable(false);
            }
            return;
        }
        tab.widget.document_mut().replace(&loaded.text);
        tab.widget
            .document_mut()
            .set_line_ending(loaded.line_ending);
    }

    // ---------------------------------------------------------------------
    // Encoding / BOM / Line endings
    // ---------------------------------------------------------------------

    pub fn active_encoding(&self) -> Option<TextEncoding> {
        self.active_tab().map(EditorTab::encoding)
    }

    pub fn active_line_ending(&self) -> Option<LineEnding> {
        self.active_tab().map(EditorTab::line_ending)
    }

    pub fn set_active_encoding(&mut self, encoding: TextEncoding) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        tab.encoding = encoding;
        true
    }

    pub fn set_active_line_ending(&mut self, ending: LineEnding) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        tab.line_ending = ending;
        tab.document_mut().set_line_ending(ending);
        true
    }

    // ---------------------------------------------------------------------
    // Undo/redo, selection, and editing commands (delegated to Horizon)
    // ---------------------------------------------------------------------

    pub fn can_undo(&self) -> bool {
        self.active_widget()
            .is_some_and(|w| w.document().can_undo())
    }

    pub fn can_redo(&self) -> bool {
        self.active_widget()
            .is_some_and(|w| w.document().can_redo())
    }

    pub fn undo(&mut self) -> bool {
        let Some(w) = self.active_widget_mut() else {
            return false;
        };
        if w.read_only || !w.document().can_undo() {
            return false;
        }
        w.document_mut().undo();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(w) = self.active_widget_mut() else {
            return false;
        };
        if w.read_only || !w.document().can_redo() {
            return false;
        }
        w.document_mut().redo();
        true
    }

    pub fn select_all(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().select_all();
        }
    }

    pub fn expand_line_selection(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().expand_line_selection();
        }
    }

    pub fn add_next_occurrence(&mut self) -> bool {
        self.active_widget_mut()
            .is_some_and(|w| w.document_mut().add_next_occurrence())
    }

    pub fn select_all_occurrences(&mut self) -> bool {
        self.active_widget_mut()
            .is_some_and(|w| w.document_mut().select_all_occurrences())
    }

    pub fn add_caret_above(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().add_caret_vertically(-1);
        }
    }

    pub fn add_caret_below(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().add_caret_vertically(1);
        }
    }

    pub fn carets_at_line_ends(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().carets_at_line_ends();
        }
    }

    pub fn collapse_carets(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().collapse_carets();
        }
    }

    /// What copying takes, the lines of the carets when nothing is selected.
    pub fn copy_selection(&self) -> Option<String> {
        let text = self.active_widget()?.text_to_copy();
        (!text.is_empty()).then_some(text)
    }

    pub fn cut_selection(&mut self) -> Option<String> {
        let w = self.active_widget_mut().filter(|w| !w.read_only)?;
        let text = w.cut_text();
        (!text.is_empty()).then_some(text)
    }

    pub fn paste_text(&mut self, text: &str) {
        if let Some(w) = self.active_widget_mut().filter(|w| !w.read_only) {
            w.paste_text(text);
        }
    }

    pub fn insert_text(&mut self, text: &str) {
        if let Some(w) = self.active_widget_mut() {
            w.insert_text(text);
        }
    }

    pub fn delete_word_backward(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().delete_word(-1);
        }
    }

    pub fn delete_word_forward(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().delete_word(1);
        }
    }

    pub fn toggle_comment(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().toggle_comment();
        }
    }

    pub fn toggle_block_comment(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().toggle_block_comment();
        }
    }

    pub fn indent_lines(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().indent_whole_lines();
        }
    }

    pub fn outdent_lines(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().outdent();
        }
    }

    pub fn duplicate_line(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().duplicate();
        }
    }

    pub fn move_lines_up(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().move_lines(-1);
        }
    }

    pub fn move_lines_down(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().move_lines(1);
        }
    }

    pub fn go_to_line(&mut self, line_1based: usize) {
        self.record_nav_point();
        let line = line_1based.saturating_sub(1);
        self.go_to_position_raw(line, 0);
    }

    pub fn go_to_position(&mut self, line_0based: usize, col_0based: usize) {
        self.record_nav_point();
        self.go_to_position_raw(line_0based, col_0based);
    }

    pub fn move_to_start(&mut self, selecting: bool) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().move_to_start(selecting);
        }
    }

    pub fn move_to_end(&mut self, selecting: bool) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().move_to_end(selecting);
        }
    }

    pub fn move_word(&mut self, direction: i32, selecting: bool) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().move_word(direction, selecting);
        }
    }

    pub fn move_home(&mut self, selecting: bool) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().move_home(selecting);
        }
    }

    pub fn move_end(&mut self, selecting: bool) {
        if let Some(w) = self.active_widget_mut() {
            w.document_mut().move_end(selecting);
        }
    }

    pub fn select_word_at_caret(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            let caret = w.caret_position();
            w.document_mut().select_word_at(caret);
        }
    }

    pub fn copy_line_up(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().copy_lines_dir(-1);
        }
    }

    pub fn copy_line_down(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().copy_lines_dir(1);
        }
    }

    pub fn delete_lines(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().delete_lines();
        }
    }

    pub fn join_lines(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().join_lines();
        }
    }

    pub fn open_line_below(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().new_line_below();
        }
    }

    pub fn open_line_above(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().new_line_above();
        }
    }

    pub fn transpose_chars(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().transpose();
        }
    }

    pub fn kill_to_line_end(&mut self) -> Option<String> {
        let w = self.active_widget_mut()?;
        if w.read_only {
            return None;
        }
        Some(w.document_mut().kill_to_line_end())
    }

    pub fn comment_selection(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().comment_selection();
        }
    }

    pub fn uncomment_selection(&mut self) {
        if let Some(w) = self.active_widget_mut()
            && !w.read_only
        {
            w.document_mut().uncomment_selection();
        }
    }

    pub fn caret_count(&self) -> usize {
        self.active_widget()
            .map_or(0, |w| w.document().caret_count())
    }

    pub fn has_selection(&self) -> bool {
        self.active_widget()
            .is_some_and(|w| w.document().has_selection())
    }

    pub fn selected_text(&self) -> String {
        self.active_widget()
            .map(|w| w.document().selected_text())
            .unwrap_or_default()
    }

    pub fn fold_at_caret(&mut self) -> bool {
        self.active_widget_mut()
            .is_some_and(CodeEditor::fold_at_caret)
    }

    pub fn unfold_at_caret(&mut self) -> bool {
        self.active_widget_mut()
            .is_some_and(CodeEditor::unfold_at_caret)
    }

    pub fn unfold_all(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            w.unfold_all();
        }
    }

    pub fn fold_all(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            w.fold_all(1);
        }
    }

    /// Folds everything, or opens everything when something is folded.
    pub fn toggle_all_folds(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            if w.folded_lines().is_empty() {
                w.fold_all(1);
            } else {
                w.unfold_all();
            }
        }
    }

    pub fn go_to_bracket(&mut self) {
        if let Some(w) = self.active_widget_mut() {
            w.go_to_bracket();
        }
    }

    /// The next place, or the one before, where the symbol at the caret is written.
    pub fn go_to_symbol_highlight(&mut self, forward: bool) {
        if let Some(w) = self.active_widget_mut() {
            w.go_to_symbol_mark(forward);
        }
    }

    pub fn toggle_fold_at(&mut self, line: usize) {
        if let Some(w) = self.active_widget_mut() {
            w.toggle_fold_at(line);
        }
    }

    // ---------------------------------------------------------------------
    // Language mode (mirrors DawnScene.LanguageMode.cs)
    // ---------------------------------------------------------------------

    pub fn available_languages(&self) -> Vec<CodeLanguage> {
        if let Some(tab) = self.active_tab() {
            return tab.widget.registry().languages();
        }
        horizon_syntax::LanguageRegistry::new().languages()
    }

    /// The name people know a language by.
    pub fn name_of_language(&self, id: &str) -> Option<String> {
        self.available_languages().into_iter().find(|language| language.id == id).map(|language| language.name)
    }

    pub fn active_language_id(&self) -> String {
        self.active_tab()
            .map_or_else(|| PLAIN_TEXT.to_owned(), EditorTab::language_id)
    }

    pub fn active_language_label(&self) -> String {
        self.active_tab()
            .map_or_else(|| "Plain Text".to_owned(), EditorTab::language_label)
    }

    /// Sets the language mode of the active tab. Pass `None` to return to Auto Detect.
    pub fn set_active_language_id(&mut self, language_id: Option<&str>) -> bool {
        let Some(index) = self.active else {
            return false;
        };
        if self.tabs[index].diff.is_some() || self.tabs[index].placeholder {
            return false;
        }
        self.twin_needs_setup();
        let path_opt = self.tabs[index].path.clone();
        match language_id {
            Some(id) => {
                let ok = self.tabs[index].widget.set_language_id(id);
                if !ok {
                    return false;
                }
                self.tabs[index].language_override = Some(id.to_owned());
                if let Some(path) = path_opt {
                    let key = path.to_string_lossy().to_string();
                    self.tabs[index]
                        .widget
                        .registry_mut()
                        .set_override(&key, Some(id));
                    self.set_stored_override(path, Some(id.to_owned()));
                }
                true
            }
            None => {
                self.tabs[index].language_override = None;
                if let Some(path) = path_opt {
                    let key = path.to_string_lossy().to_string();
                    self.tabs[index]
                        .widget
                        .registry_mut()
                        .set_override(&key, None);
                    self.tabs[index].widget.set_file_path(&key);
                    self.set_stored_override(path, None);
                } else {
                    let tab = &mut self.tabs[index];
                    if let Some(hint) = &tab.language_hint {
                        tab.widget.set_file_path(&hint.to_string_lossy());
                    } else {
                        tab.widget.set_language_id(PLAIN_TEXT);
                    }
                }
                true
            }
        }
    }

    /// Applies `files.associations` globs across all open and future tabs.
    pub fn set_file_associations(&mut self, entries: Vec<(String, String)>) {
        self.file_associations = entries;
        self.twin_needs_setup();
        for tab in &mut self.tabs {
            tab.widget
                .registry_mut()
                .set_associations(self.file_associations.clone());
            if tab.language_override.is_none()
                && let Some(key) = tab.language_path().map(|path| path.to_string_lossy().into_owned())
            {
                tab.widget.set_file_path(&key);
            }
        }
    }

    // ---------------------------------------------------------------------
    // External change handling
    // ---------------------------------------------------------------------

    /// The next poll looks at the files, however short ago the last one was. For a change that is known of.
    pub fn poll_external_next(&mut self) {
        self.last_external_poll = None;
    }

    /// Rate-limited poll across open file-backed tabs for external edits/deletions.
    /// Returns only tabs whose external-change status newly transitioned.
    pub fn poll_external_changes(&mut self) -> Vec<(TabId, ExternalChangeKind)> {
        let now = Instant::now();
        if let Some(last) = self.last_external_poll
            && now.duration_since(last) < EXTERNAL_POLL_INTERVAL
        {
            return Vec::new();
        }
        self.last_external_poll = Some(now);

        let mut changed = Vec::new();
        for index in 0..self.tabs.len() {
            let prev = self.tabs[index].external_change.kind();
            if let Some(next) = self.check_tab_external_change(index)
                && Some(next) != prev
            {
                changed.push((self.tabs[index].id, next));
            }
        }
        changed
    }

    /// The tabs whose file was gone at the last look at the disk.
    pub fn deleted_tabs(&self) -> impl Iterator<Item = TabId> {
        let deleted = |tab: &&EditorTab| tab.external_change.kind() == Some(ExternalChangeKind::Deleted);
        self.tabs.iter().filter(deleted).map(|tab| tab.id)
    }

    /// Immediately inspects the disk file for `index` and updates its
    /// [`ExternalChangeState`]. Clean tabs with matching `disk_text` stay clean.
    pub fn check_tab_external_change(&mut self, index: usize) -> Option<ExternalChangeKind> {
        let tab = self.tabs.get_mut(index)?;
        if tab.diff.is_some() || tab.placeholder {
            // A diff compares two snapshots, a placeholder holds no file text: neither has a disk
            // baseline to go stale (the preview watches its own file).
            return None;
        }
        if self.saves.of(tab.id).is_some() {
            // The change on the disk may be Hex's own.
            return None;
        }
        let path = tab.path.as_deref()?;
        let state =
            watch::check_disk_change(path, tab.disk_text.as_deref(), tab.encoding, tab.disk_stamp)?;
        let kind = state.kind();
        tab.external_change = state;
        kind
    }

    /// Accepts a pending external change by loading the updated bytes from disk.
    pub fn accept_external_change(&mut self, index: usize) -> Result<(), EditorError> {
        let Some(tab) = self.tabs.get_mut(index) else {
            return Err(EditorError::InvalidTab(index));
        };
        if tab.placeholder {
            return Ok(());
        }
        if let Some((text, line_ending)) = tab.settle_external_change() {
            tab.widget.document_mut().replace(&text);
            tab.widget.document_mut().set_line_ending(line_ending);
            return Ok(());
        }
        self.reload_tab(index)
    }

    pub fn dismiss_external_change(&mut self, index: usize) {
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.external_change = ExternalChangeState::Clean;
        }
    }

    // ---------------------------------------------------------------------
    // Diagnostics hooks (coordination with `tools`)
    // ---------------------------------------------------------------------

    /// Routes shared bridge diagnostics into every matching open tab's `CodeEditor`.
    pub fn set_diagnostics(&mut self, items: &[DiagnosticItem]) {
        self.set_shared_diagnostics(items.into());
    }

    /// The problems that are shown.
    pub(crate) fn shared_diagnostics(&self) -> &[DiagnosticItem] {
        &self.diagnostics
    }

    /// [`Self::set_diagnostics`] with a list others hold as well.
    pub(crate) fn set_shared_diagnostics(&mut self, items: Arc<[DiagnosticItem]>) {
        for tab in &mut self.tabs {
            tab.diagnostics =
                diagnostics::apply_bridge_diagnostics(&mut tab.widget, tab.path.as_deref(), &items);
        }
        self.diagnostics = items;
    }

    /// Applies LSP diagnostics directly to the open tab matching `path`.
    pub fn set_tab_lsp_diagnostics(&mut self, path: &Path, items: &[Diagnostic]) -> bool {
        let Some(index) = self.index_of_path(path) else {
            return false;
        };
        let tab = &mut self.tabs[index];
        diagnostics::apply_lsp_diagnostics(&mut tab.widget, items);
        tab.diagnostics = items
            .iter()
            .map(|d| DiagnosticItem {
                length: if d.range.end.line == d.range.start.line {
                    d.range
                        .end
                        .character
                        .saturating_sub(d.range.start.character) as usize
                } else {
                    0
                },
                path: path.to_path_buf(),
                line: d.range.start.line as usize,
                column: d.range.start.character as usize,
                message: d.message.clone(),
                severity: match d.severity {
                    None | Some(horizon_tooling::DiagnosticSeverity::Error) => Severity::Error,
                    Some(horizon_tooling::DiagnosticSeverity::Warning) => Severity::Warning,
                    Some(horizon_tooling::DiagnosticSeverity::Information) => Severity::Info,
                    Some(horizon_tooling::DiagnosticSeverity::Hint) => Severity::Hint,
                },
                source: d.source.clone().unwrap_or_default(),
            })
            .collect();
        true
    }

    pub fn clear_diagnostics(&mut self) {
        self.diagnostics = Vec::new().into();
        for tab in &mut self.tabs {
            tab.diagnostics.clear();
            diagnostics::clear_diagnostics(&mut tab.widget);
        }
    }

    pub fn diagnostic_counts(&self) -> (usize, usize) {
        count_diagnostics(&self.diagnostics)
    }

    pub fn active_diagnostic_counts(&self) -> (usize, usize) {
        self.active_tab()
            .map_or((0, 0), EditorTab::diagnostic_counts)
    }

    // ---------------------------------------------------------------------
    // Settings & zoom
    // ---------------------------------------------------------------------

    pub fn config(&self) -> &EditorViewConfig {
        &self.config
    }

    /// Gives an editor that isn't a tab the look of the tabs.
    pub fn dress(&self, code: &mut CodeEditor) {
        apply_view_config(code, &self.config, self.zoom);
    }

    /// Let Tab leave the text, or type again. Returns what it does from now on.
    pub fn toggle_tab_moves_focus(&mut self) -> bool {
        let leaves = !self.config.tab_moves_focus;
        self.config.tab_moves_focus = leaves;
        self.twin_needs_setup();
        for tab in &mut self.tabs {
            tab.widget.set_tab_moves_focus(leaves);
        }
        leaves
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The font size at zoom 1.
    pub fn base_font_px(&self) -> f32 {
        self.config.base_font_px
    }

    pub fn set_base_font_size(&mut self, px: f32) {
        self.config.base_font_px = px.clamp(8.0, 48.0);
        self.apply_zoom_to_tabs();
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.apply_zoom_to_tabs();
    }

    pub fn zoom_in(&mut self) {
        self.set_zoom(self.zoom + ZOOM_STEP);
    }

    pub fn zoom_out(&mut self) {
        self.set_zoom(self.zoom - ZOOM_STEP);
    }

    pub fn zoom_reset(&mut self) {
        self.set_zoom(1.0);
    }

    pub fn apply_editor_settings(&mut self, config: EditorViewConfig) {
        self.config = config;
        self.twin_needs_setup();
        let zoom = self.zoom;
        let cfg = self.config.clone();
        for tab in &mut self.tabs {
            apply_view_config(&mut tab.widget, &cfg, zoom);
            if let Some(diff) = tab.diff.as_deref_mut() {
                diff::dress(diff, &cfg, zoom);
            }
        }
    }

    // ---------------------------------------------------------------------
    // Private helpers
    // ---------------------------------------------------------------------

    fn alloc_id(&mut self) -> TabId {
        let id = TabId(self.next_id);
        self.next_id += 1;
        id
    }

    fn insert_loaded_tab(&mut self, path: &Path, loaded: LoadedFile, lossy: bool) -> TabId {
        let id = self.alloc_id();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let mut widget = CodeEditor::new(&*loaded.text);
        widget.document_mut().set_line_ending(loaded.line_ending);
        self.configure_widget(&mut widget, Some(path));

        let language_override = self
            .language_overrides
            .iter()
            .find(|(p, _)| paths_equal(p, path))
            .map(|(_, id)| id.clone());
        if let Some(ref lang_id) = language_override {
            widget.set_language_id(lang_id);
        }

        let diags =
            diagnostics::apply_bridge_diagnostics(&mut widget, Some(path), &self.diagnostics);

        // The editor breaks a line at a lone carriage return too, which binary files are full of.
        // Nothing was typed, so what it holds is what counts as saved.
        let saved_text = if lossy { widget.document().text().into() } else { loaded.text };
        let tab = EditorTab {
            id,
            name,
            path: Some(path.to_path_buf()),
            language_hint: None,
            pinned: false,
            preview: false,
            saved_text,
            saved_before: None,
            disk_text: Some(loaded.disk_text),
            encoding: loaded.encoding,
            saved_encoding: loaded.encoding,
            line_ending: loaded.line_ending,
            saved_line_ending: loaded.line_ending,
            disk_stamp: loaded.stamp,
            external_change: ExternalChangeState::Clean,
            language_override,
            contains_nul_lossy: lossy,
            bytes_lost: false,
            diagnostics: diags,
            diff: None,
            placeholder: false,
            widget,
            widget_is_out: false,
            diff_is_out: false,
            compared: RefCell::default(),
            groups: [false; 2],
            note: "",
        };
        self.tabs.push(tab);
        self.bring_forward(self.tabs.len() - 1);
        id
    }

    fn configure_widget(&self, widget: &mut CodeEditor, path: Option<&Path>) {
        apply_view_config(widget, &self.config, self.zoom);
        if !self.file_associations.is_empty() {
            widget
                .registry_mut()
                .set_associations(self.file_associations.clone());
        }
        for (override_path, lang_id) in &self.language_overrides {
            let key = override_path.to_string_lossy();
            widget.registry_mut().set_override(&key, Some(lang_id));
        }
        if let Some(path) = path {
            let key = path.to_string_lossy();
            widget.set_file_path(&key);
        }
    }

    fn apply_zoom_to_tabs(&mut self) {
        self.twin_needs_setup();
        let px = (self.config.base_font_px * self.zoom).clamp(6.0, 96.0);
        for tab in &mut self.tabs {
            tab.widget.set_font_size(px);
            for code in tab.diff.as_deref_mut().into_iter().flat_map(SideBySideDiff::editors_mut) {
                code.set_font_size(px);
            }
        }
    }

    fn go_to_position_raw(&mut self, line_0based: usize, col_0based: usize) {
        if let Some(w) = self.active_widget_mut() {
            let doc = w.document_mut();
            let clamped = doc.clamp(TextPosition::new(line_0based, col_0based));
            doc.move_to(clamped, false);
            w.reveal_caret();
            w.focus_text();
        }
    }

    fn current_nav_location(&self) -> Option<NavLocation> {
        let tab = self.active_tab()?;
        if tab.is_diff() || tab.placeholder {
            return None;
        }
        let pos = tab.caret();
        Some(NavLocation {
            tab_id: tab.id,
            path: tab.path.clone(),
            line: pos.line,
            column: pos.column,
        })
    }

    fn apply_nav_location(&mut self, target: &NavLocation) -> Result<(), EditorError> {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == target.tab_id) {
            let prev = self.active_tab().map(EditorTab::id);
            self.active = Some(idx);
            self.sync_split_after_select(prev, target.tab_id);
            self.go_to_position_raw(target.line, target.column);
            return Ok(());
        }
        if let Some(path) = &target.path
            && path.exists()
        {
            self.open(path)?;
            self.go_to_position_raw(target.line, target.column);
        }
        Ok(())
    }

    /// Puts a tab in front, in the pane that is used.
    fn bring_forward(&mut self, index: usize) {
        let prev = self.active_tab().map(EditorTab::id);
        self.active = Some(index);
        self.sync_split_after_select(prev, self.tabs[index].id);
        if let Some(widget) = self.active_widget_mut() {
            widget.focus_text();
        }
    }

    fn cycle_tabs(&mut self, by: isize) -> bool {
        let here = self.tabs_of_group(self.group_in_use());
        if here.len() <= 1 {
            return false;
        }
        let current = here.iter().position(|place| Some(*place) == self.active).unwrap_or(0) as isize;
        let next = (current + by).rem_euclid(here.len() as isize) as usize;
        self.select_tab(here[next])
    }

    /// With a `group` only its tabs, and one that the other group has too is only taken out of it.
    fn close_matching<F>(&mut self, keep_pinned: bool, group: Option<usize>, should_close: F) -> Vec<TabId>
    where
        F: Fn(&EditorTab) -> bool,
    {
        let mut dirty = Vec::new();
        let active_id = self.active_tab().map(EditorTab::id);
        let mut kept = Vec::with_capacity(self.tabs.len());
        let mut closed_paths: Vec<(PathBuf, bool)> = Vec::new();

        for mut tab in self.tabs.drain(..) {
            let mut keep = !should_close(&tab) || (keep_pinned && tab.pinned);
            if let Some(group) = group.filter(|_| !keep) {
                keep = !tab.groups[group] || tab.groups[1 - group];
                tab.groups[group] &= !keep;
            }
            if keep {
                kept.push(tab);
            } else if tab.is_dirty() {
                dirty.push(tab.id);
                kept.push(tab);
            } else if tab.diff.is_none()
                && let Some(path) = tab.path
            {
                closed_paths.push((path, tab.placeholder));
            }
        }

        for (path, placeholder) in closed_paths {
            self.push_closed_history(path, placeholder);
        }
        self.tabs = kept;
        self.active = active_id
            .and_then(|id| self.tabs.iter().position(|t| t.id == id))
            .or_else(|| self.tabs.len().checked_sub(1));
        self.sync_split_after_close();
        dirty
    }

    fn push_closed_history(&mut self, path: PathBuf, placeholder: bool) {
        self.closed_placeholders.retain(|p| !paths_equal(p, &path));
        if placeholder {
            self.closed_placeholders.push(path.clone());
        }
        self.closed_history.retain(|p| !paths_equal(p, &path));
        if self.closed_history.len() >= MAX_CLOSED_HISTORY {
            self.closed_history.remove(0);
        }
        self.closed_history.push(path);
    }

    fn set_stored_override(&mut self, path: PathBuf, lang_id: Option<String>) {
        self.language_overrides
            .retain(|(p, _)| !paths_equal(p, &path));
        if let Some(id) = lang_id {
            self.language_overrides.push((path, id));
        }
    }

    fn save_tab_inner(
        &mut self,
        index: usize,
        save_as_path: Option<&Path>,
        force: bool,
    ) -> Result<SaveOutcome, EditorError> {
        self.save_tab_core(index, save_as_path, force, true, Wait::Here)
    }

    /// The one guarded write path. `tidy` applies the save transforms first, as one undo step.
    fn save_tab_core(
        &mut self,
        index: usize,
        save_as_path: Option<&Path>,
        force: bool,
        tidy: bool,
        wait: Wait,
    ) -> Result<SaveOutcome, EditorError> {
        // Whoever waits for this save waits for the ones before it, or an older text would come after it. So does a
        // comparison, whose file may be saved from its own tab just now.
        if wait == Wait::Here || self.tabs.get(index).is_some_and(|tab| tab.diff.is_some()) {
            self.finish_saves();
        }
        let (transforms, uses_editorconfig) = (self.save_transforms, self.uses_editorconfig);
        let Some(tab) = self.tabs.get_mut(index) else {
            return Err(EditorError::InvalidTab(index));
        };
        if tab.placeholder {
            return Ok(SaveOutcome::ReadOnly);
        }
        // What stands in for an editor in a pane has another text, so there is nothing here to save.
        let is_out = if tab.diff.is_some() { tab.diff_is_out } else { tab.widget_is_out };
        if is_out {
            return Err(EditorError::TextIsOut(tab.name.clone()));
        }
        if let Some(diff) = tab.diff.as_deref_mut() {
            if !diff.is_editable() {
                return Ok(SaveOutcome::ReadOnly);
            }
            let target = save_as_path
                .map(Path::to_path_buf)
                .unwrap_or_else(|| diff.path().to_path_buf());
            let same_path = paths_equal(diff.path(), &target);
            if same_path && !diff.is_right_dirty() {
                return Ok(SaveOutcome::Unchanged(target));
            }
            if !force
                && same_path
                && watch::has_external_conflict(
                    &target,
                    tab.disk_text.as_deref(),
                    tab.encoding,
                    tab.disk_stamp,
                )
            {
                return Ok(SaveOutcome::ExternalConflict(target));
            }
            let working_text = diff.right_editor().document().text();
            let has_text = std::fs::metadata(&target).is_ok_and(|file| file.len() > 0);
            if !force && same_path && has_text && nobody_emptied(diff.right_editor().document()) {
                return Err(EditorError::NobodyEmptied(target));
            }
            let on_disk = with_line_endings(
                &working_text,
                tab.disk_text.as_deref(),
                tab.line_ending,
                tab.saved_line_ending,
            );
            let bytes = encode_text(&on_disk, tab.encoding)?;
            legacy::remember(&target, tab.encoding.legacy());
            write_atomic(&target, &bytes)?;
            if same_path {
                diff.mark_saved();
                tab.set_texts(&working_text, &on_disk);
                tab.saved_encoding = tab.encoding;
                tab.saved_line_ending = tab.line_ending;
                tab.disk_stamp = FileStamp::from_path(&target);
            }
            self.actions.push(AppAction::StatusMessage {
                text: format!("Saved '{}'", target.display()),
                is_error: false,
            });
            return Ok(SaveOutcome::Saved(target));
        }
        if tab.widget.read_only {
            return Ok(SaveOutcome::ReadOnly);
        }

        let target = match save_as_path.or(tab.path.as_deref()) {
            Some(p) => p.to_path_buf(),
            None => return Ok(SaveOutcome::NeedsPath),
        };

        let same_path = tab
            .path
            .as_deref()
            .is_some_and(|existing| paths_equal(existing, &target));
        if tab.bytes_lost && same_path {
            return Ok(SaveOutcome::ReadOnly);
        }

        // While a save of this file is on its way, the disk has the old text or the one Hex wrote.
        let on_its_way = self.saves.of(tab.id);
        if !force
            && same_path
            && on_its_way.is_none()
            && watch::has_external_conflict(
                &target,
                tab.disk_text.as_deref(),
                tab.encoding,
                tab.disk_stamp,
            )
        {
            return Ok(SaveOutcome::ExternalConflict(target));
        }

        // Asked before the text is tidied, which is an edit as well.
        let nobody_emptied = !force
            && same_path
            && !tab.saved_text.is_empty()
            && nobody_emptied(tab.widget.document());
        // Tidied after the conflict check and before the unchanged one, as a save in C# is: a clean file
        // with trailing spaces is tidied and so written. One step to undo, the caret goes where its text goes.
        if tidy {
            let transforms = if uses_editorconfig { transforms.of_file(&target) } else { transforms };
            let edits = transforms.edits_for(tab.widget.document());
            if !edits.is_empty() {
                tab.widget.document_mut().apply_edits(&edits);
            }
        }

        let current_text = tab.widget.document().text();
        if let Some(saving) = on_its_way
            && saving.text == *current_text
            && saving.encoding == tab.encoding
            && saving.line_ending == tab.line_ending
        {
            return Ok(SaveOutcome::Writing(target));
        }
        let unchanged = same_path
            && on_its_way.is_none()
            && *current_text == *tab.saved_text
            && tab.encoding == tab.saved_encoding
            && tab.line_ending == tab.saved_line_ending
            && tab.disk_text.is_some();

        if unchanged {
            tab.external_change = ExternalChangeState::Clean;
            return Ok(SaveOutcome::Unchanged(target));
        }
        if nobody_emptied {
            return Err(EditorError::NobodyEmptied(target));
        }

        let on_disk = with_line_endings(
            &current_text,
            tab.disk_text.as_deref(),
            tab.line_ending,
            tab.saved_line_ending,
        );
        let bytes = encode_text(&on_disk, tab.encoding)?;
        legacy::remember(&target, tab.encoding.legacy());
        if let Wait::Aside { quiet } = wait
            && same_path
        {
            let saving = saving::Saving {
                tab: tab.id,
                target: target.clone(),
                text: current_text.to_string(),
                on_disk,
                encoding: tab.encoding,
                line_ending: tab.line_ending,
                quiet,
            };
            return Ok(if self.write_aside(saving, bytes)? {
                SaveOutcome::Saved(target)
            } else {
                SaveOutcome::Writing(target)
            });
        }
        Prepared::put(&mut self.ready, &target, &bytes)?;

        let stamp = FileStamp::from_path(&target);
        tab.bytes_lost = false;
        tab.path = Some(target.clone());
        tab.name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| target.to_string_lossy().into_owned());
        tab.set_texts(&current_text, &on_disk);
        if !same_path {
            tab.saved_before = None;
        }
        tab.saved_encoding = tab.encoding;
        tab.saved_line_ending = tab.line_ending;
        tab.disk_stamp = stamp;
        tab.external_change = ExternalChangeState::Clean;

        if !same_path && tab.language_override.is_none() {
            let key = target.to_string_lossy();
            tab.widget.set_file_path(&key);
        }
        if !same_path {
            tab.diagnostics = diagnostics::apply_bridge_diagnostics(
                &mut tab.widget,
                Some(&target),
                &self.diagnostics,
            );
        }

        self.actions.push(AppAction::StatusMessage {
            text: format!("Saved '{}'", target.display()),
            is_error: false,
        });
        Ok(SaveOutcome::Saved(target))
    }
}

/// Whether `document` is empty without an edit that made it so. Then it isn't what somebody wants in a file that has a
/// text, whatever went wrong before. Where the person was asked and chose this text, it isn't looked at.
fn nobody_emptied(document: &TextDocument) -> bool {
    let is_empty = document.line_count() <= 1 && document.line_at(0).is_empty();
    is_empty && !document.can_undo() && !document.can_redo()
}

/// The text of a file as the editor holds it and as the disk does: one copy when they are the same.
fn shared_texts(saved: &str, disk: &str) -> (Arc<str>, Arc<str>) {
    let saved: Arc<str> = saved.into();
    let disk = if *saved == *disk {
        Arc::clone(&saved)
    } else {
        disk.into()
    };
    (saved, disk)
}

fn apply_view_config(widget: &mut CodeEditor, cfg: &EditorViewConfig, zoom: f32) {
    widget.set_font_size((cfg.base_font_px * zoom).clamp(6.0, 96.0));
    widget.set_line_spacing(cfg.line_spacing);
    widget.set_tab_size(cfg.tab_size);
    widget.set_word_wrap(cfg.word_wrap);
    widget.set_minimap(cfg.minimap);
    widget.set_whitespace(cfg.whitespace);
    widget.set_ligatures(cfg.ligatures);
    widget.set_rulers(cfg.rulers.clone());
    widget.set_indent_guides(cfg.indent_guides);
    widget.set_linked_editing(cfg.linked_editing);
    widget.set_continues_lines(cfg.continue_lines);
    widget.set_unicode_highlight(cfg.unicode_highlight);
    widget.scroll_past_end = cfg.scroll_past_end;
    widget.set_bracket_scope_guides(cfg.bracket_scope_guides);
    widget.set_highlight_todos(cfg.highlight_todos);
    widget.line_numbers = cfg.line_numbers;
    widget.sticky_scroll = cfg.sticky_scroll;
    widget.problem_text = cfg.problems_in_lines;
    widget.set_tab_moves_focus(cfg.tab_moves_focus);
    widget.set_column_selection(cfg.column_selection);
}
