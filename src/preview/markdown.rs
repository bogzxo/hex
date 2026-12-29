//! The native Markdown preview: the page a `.md` file reads as, built from the editor's current
//! (possibly unsaved) text.
//!
//! Port of C# `NotebookController.Markdown.cs` / `MarkdownPagePanel.cs` / `MarkdownRich.cs`:
//!
//! * a desk with a paper page 800 px wide (times the code zoom), centred, shrinking with the room;
//! * text, lists, quotes, tables, rules, fenced code and links by Horizon's `RichText`;
//! * local pictures, shown at their size (or the `width=` asked for), never wider than the page,
//!   with a framed alt-text card for missing, remote and blocked ones;
//! * formulas in LaTeX, whose mistakes lead to their line;
//! * collapsible `<details>` sections;
//! * links: `#heading` scrolls, web and mail links go to the host, local files open at `:line`,
//!   `:line:col` or `#L42`, all confined to the [`PreviewScope`];
//! * the page is rebuilt from the text at most every 0.15 s while it is being typed.

use horizon_ui::look::text;
use horizon_ui::look::corner;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::SystemTime;

use glam::Vec2;
use horizon_core::{Insets, Origin, Rect};
use horizon_graphics::Font;
use horizon_layout::Style;
use horizon_ui::controls::Button;
use horizon_ui::image_view::{ImageFit, ImageView};
use horizon_ui::panels::{Panel, ScrollPanel};
use horizon_ui::rich_text::{RichText, rich_plain};
use horizon_ui::{Action, FormulaView, Ui, Widget, WidgetId};

use crate::theme::Theme;

use super::PreviewEvent;
use super::blocks::{
    AlertKind, Block, ColumnAlign, ImageRef, TableBlock, extract_headings, split_blocks,
};
use super::links::{ImageSource, LinkTarget, PreviewScope};
use super::picture::{LoadedPicture, MARKDOWN_IMAGE_MAX_EDGE};

/// The page is this wide at zoom 1 (`PAGE_WIDTH`).
const PAGE_WIDTH: f32 = 760.0;
/// The least room between the page and the edge of the view (`PAGE_MARGIN`).
const PAGE_MARGIN: f32 = 24.0;
/// Room between the paper's edge and its text (`PAGE_INNER`).
const PAGE_INNER: f32 = 48.0;
/// The desk above and below the paper (`MarkdownPagePanel.Gap`).
const PAGE_GAP: f32 = 16.0;
/// Text starts this far from the top of the content (`16 + 36`).
const PAGE_TOP: f32 = 16.0 + 36.0;
/// Text ends this far from the bottom of the content (`16 + 48`).
const PAGE_BOTTOM: f32 = 16.0 + 48.0;
/// Space between blocks (`Spacing = 6`).
const SPACING: f32 = 6.0;
/// Wait between rebuilds while typing (`markdownDelay`).
const REBUILD_DELAY: f32 = 0.15;
/// Most pictures laid out for one page; the rest show as alt-text cards.
const MAX_PICTURES: usize = 128;
/// A picture bigger than this is not decoded for a page.
const PAGE_PICTURE_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Entries the decoded-picture cache keeps (`localImageKeys.Count > 256` in C#).
const CACHE_LIMIT: usize = 64;
const HEADER_HEIGHT: f32 = 26.0;
const LINK_BUTTON_HEIGHT: f32 = 22.0;
const DETAILS_PAD: Insets = Insets::new(10.0, 6.0, 10.0, 8.0);
const DETAILS_INDENT: f32 = 14.0;
/// The strip of a code card that holds the language and the Copy button.
const CODE_HEADER: f32 = 26.0;
const COPY_WIDTH: f32 = 76.0;
/// Room round the text of a table cell.
const CELL_PAD_X: f32 = 10.0;
const CELL_PAD_Y: f32 = 5.0;
/// The narrowest a table column is squeezed to.
const CELL_MIN_WIDTH: f32 = 56.0;

/// What a laid-out Markdown page is made of.
enum Node {
    Frontmatter(FrontmatterNode),
    Alert(AlertNode),
    Text(WidgetId),
    Images(Vec<ImageItem>),
    Details(DetailsNode),
    Code(CodeNode),
    Table(TableNode),
    Formula(WidgetId),
}

/// A YAML frontmatter metadata card (`--- ... ---`).
struct FrontmatterNode {
    frame: WidgetId,
    rows: Vec<(WidgetId, WidgetId)>,
}

/// A styled GFM alert card (`> [!NOTE]`, `> [!TIP]`, `> [!IMPORTANT]`, `> [!WARNING]`, `> [!CAUTION]`).
struct AlertNode {
    kind: AlertKind,
    frame: WidgetId,
    bar: WidgetId,
    title: WidgetId,
    body: Vec<Node>,
}

/// A fenced code block: a framed card with the language, a Copy button and the highlighted code.
struct CodeNode {
    frame: WidgetId,
    divider: WidgetId,
    badge: WidgetId,
    copy: WidgetId,
    body: WidgetId,
}

/// A table: a frame, tinted header/zebra row panels, a grid of cell texts (header row first),
/// and separator lines (row separators first, then column separators).
struct TableNode {
    frame: WidgetId,
    row_bgs: Vec<(usize, WidgetId)>,
    cells: Vec<Vec<WidgetId>>,
    lines: Vec<WidgetId>,
    columns: usize,
}

struct ImageItem {
    kind: ImageKind,
    /// The size to draw a picture at, before it is shrunk to the page.
    size: Vec2,
    link_button: Option<WidgetId>,
}

enum ImageKind {
    Picture(WidgetId),
    Fallback {
        frame: WidgetId,
        alt: WidgetId,
        note: Option<WidgetId>,
    },
}

struct DetailsNode {
    frame: WidgetId,
    header: WidgetId,
    open: bool,
    summary: String,
    body: Vec<Node>,
}

struct Mounted {
    root: WidgetId,
    scroll: WidgetId,
    page: WidgetId,
    anchored: bool,
}

/// Pictures read for pages, kept by file and modification time so typing does not decode again.
#[derive(Default)]
struct PictureCache {
    entries: HashMap<(PathBuf, Option<SystemTime>), Result<LoadedPicture, String>>,
}

impl PictureCache {
    fn get(&mut self, path: &std::path::Path) -> Result<LoadedPicture, String> {
        let stamp = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let key = (path.to_path_buf(), stamp);
        if let Some(hit) = self.entries.get(&key) {
            return hit.clone();
        }
        if self.entries.len() >= CACHE_LIMIT {
            self.entries.clear();
        }
        let loaded = match std::fs::metadata(path).map(|m| m.len()) {
            Ok(bytes) if bytes > PAGE_PICTURE_MAX_BYTES => {
                Err("image too large to preview".to_owned())
            }
            Ok(_) => LoadedPicture::open(path, Some(MARKDOWN_IMAGE_MAX_EDGE))
                .map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        self.entries.insert(key, loaded.clone());
        loaded
    }
}

/// The Markdown preview of one document. One instance serves every Markdown tab: call
/// [`begin_document`](Self::begin_document) when the shown file changes.
///
/// ```ignore
/// let mut md = MarkdownPreview::new();                          // cheap, no widgets
/// let root = md.mount(&mut ui, Some(editor_slot), &theme);
/// md.begin_document(&mut ui, Some(path), workspace_folders);   // on tab change
/// // every tick:
/// md.sync_with(&mut ui, document_version, dt, &theme, || editor_text());
/// md.layout(&mut ui, preview_rect);                             // on resize
/// // for every action the Ui produced:
/// if let Some(event) = md.handle_action(&mut ui, widget, &action, &theme) { ... }
/// ```
pub struct MarkdownPreview {
    scope: PreviewScope,
    mounted: Option<Mounted>,
    nodes: Vec<Node>,
    owned: Vec<WidgetId>,
    text_ids: Vec<WidgetId>,
    link_buttons: HashMap<WidgetId, String>,
    copy_buttons: HashMap<WidgetId, String>,
    toc_buttons: Vec<(WidgetId, String)>,
    /// The formulas with a place of their own, and the lines they are written in.
    formulas: HashMap<WidgetId, usize>,
    placed: HashMap<WidgetId, (f32, f32)>,
    source_version: Option<u64>,
    pending: Option<String>,
    shown_source: String,
    delay: f32,
    zoom: f32,
    last_bounds: Rect,
    cache: PictureCache,
    pictures_in_page: usize,
}

impl Default for MarkdownPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl MarkdownPreview {
    /// Cheap and side-effect-free: no widget, no file access.
    #[must_use]
    pub fn new() -> Self {
        Self {
            scope: PreviewScope::new(),
            mounted: None,
            nodes: Vec::new(),
            owned: Vec::new(),
            text_ids: Vec::new(),
            link_buttons: HashMap::new(),
            copy_buttons: HashMap::new(),
            toc_buttons: Vec::new(),
            formulas: HashMap::new(),
            placed: HashMap::new(),
            source_version: None,
            pending: None,
            shown_source: String::new(),
            delay: 0.0,
            zoom: 1.0,
            last_bounds: Rect::ZERO,
            cache: PictureCache::default(),
            pictures_in_page: 0,
        }
    }

    // ---- mounting ----------------------------------------------------------------------

    /// The preview's top widget, once mounted.
    #[must_use]
    pub fn root(&self) -> Option<WidgetId> {
        self.mounted.as_ref().map(|m| m.root)
    }

    /// Whether `id` is a widget of this preview (so the host knows whose action it is).
    #[must_use]
    pub fn owns(&self, id: WidgetId) -> bool {
        self.mounted.as_ref().is_some_and(|m| {
            m.root == id || m.scroll == id || m.page == id
        }) || self.text_ids.contains(&id)
            || self.link_buttons.contains_key(&id)
            || self.copy_buttons.contains_key(&id)
            || self.toc_buttons.iter().any(|(b, _)| *b == id)
            || find_header(&self.nodes, id)
    }

    /// Adds the preview under `parent` (or at the top of the `Ui`). Hidden until
    /// [`set_visible`](Self::set_visible).
    pub fn mount(&mut self, ui: &mut Ui, parent: Option<WidgetId>, theme: &Theme) -> WidgetId {
        if let Some(existing) = self.root() {
            return existing;
        }
        let c = theme.colors();
        let mut desk = Panel::new();
        desk.color = Some(c.panel_bg.with_alpha(1.0));
        desk.clip = true;
        let root = match parent {
            Some(p) => ui.add_child(p, desk),
            None => ui.add(desk),
        };
        let scroll = ui.add_child(root, ScrollPanel::new());
        let mut paper = Panel::new();
        paper.color = Some(c.editor_bg.with_alpha(1.0));
        paper.radius = theme.ui_theme().radius(corner::BUTTON);
        paper.outline = Some(c.border);
        let page = ui.add_child(scroll, paper);
        self.mounted = Some(Mounted {
            root,
            scroll,
            page,
            anchored: parent.is_some(),
        });
        ui.set_visible(root, false);
        if !self.shown_source.is_empty() {
            let text = std::mem::take(&mut self.shown_source);
            self.rebuild(ui, &text, theme);
        }
        root
    }

    /// Takes the preview out of the `Ui`. The text shown is remembered for a later mount.
    pub fn unmount(&mut self, ui: &mut Ui) {
        self.clear_page(ui);
        if let Some(m) = self.mounted.take() {
            ui.remove(m.root);
        }
    }

    /// Shows or hides the preview.
    pub fn set_visible(&mut self, ui: &mut Ui, visible: bool) {
        if let Some(m) = &self.mounted {
            ui.set_visible(m.root, visible);
        }
    }

    /// Restyles the page after a theme change (colours, type sizes) and lays it out again.
    pub fn apply_theme(&mut self, ui: &mut Ui, theme: &Theme) {
        let Some(m) = &self.mounted else {
            return;
        };
        let (root, page) = (m.root, m.page);
        let c = theme.colors();
        if let Some(p) = ui.get_mut::<Panel>(root) {
            p.color = Some(c.panel_bg.with_alpha(1.0));
        }
        if let Some(p) = ui.get_mut::<Panel>(page) {
            p.color = Some(c.editor_bg.with_alpha(1.0));
            p.radius = theme.ui_theme().radius(corner::BUTTON);
            p.outline = Some(c.border);
        }
        self.restyle(ui, theme);
        self.layout(ui, self.last_bounds);
    }

    /// The code zoom (C# `settings.CodeZoom`): page width and text size scale with it.
    pub fn set_zoom(&mut self, ui: &mut Ui, zoom: f32, theme: &Theme) {
        let zoom = if zoom.is_finite() { zoom.clamp(0.4, 4.0) } else { 1.0 };
        if (zoom - self.zoom).abs() < f32::EPSILON {
            return;
        }
        self.zoom = zoom;
        self.restyle(ui, theme);
        self.layout(ui, self.last_bounds);
    }

    // ---- the document ------------------------------------------------------------------

    /// What local links and pictures may read.
    #[must_use]
    pub const fn scope(&self) -> &PreviewScope {
        &self.scope
    }

    /// A different document is shown: its path (for relative links and pictures; `None` for an
    /// untitled buffer) and the authorised roots. The page goes back to the top and is rebuilt on
    /// the next [`sync_with`](Self::sync_with).
    pub fn begin_document(
        &mut self,
        ui: &mut Ui,
        document: Option<PathBuf>,
        roots: impl IntoIterator<Item = PathBuf>,
    ) {
        self.scope.set_document(document);
        self.scope.set_roots(roots);
        self.source_version = None;
        self.pending = None;
        self.delay = 0.0;
        if let Some(m) = &self.mounted
            && let Some(scroll) = ui.get_mut::<ScrollPanel>(m.scroll)
        {
            scroll.set_offset(0.0);
        }
    }

    /// Follows the editor: when `version` (the document's change counter) differs from the last one
    /// seen, `text` is asked for the current, possibly unsaved, text and the page is rebuilt from it,
    /// at most every 0.15 s. Call every tick with the seconds since the last. True when the page was
    /// rebuilt.
    pub fn sync_with(
        &mut self,
        ui: &mut Ui,
        version: u64,
        dt: f32,
        theme: &Theme,
        text: impl FnOnce() -> String,
    ) -> bool {
        if self.mounted.is_none() {
            return false;
        }
        if self.source_version != Some(version) {
            self.source_version = Some(version);
            self.pending = Some(text());
        }
        self.delay -= dt.max(0.0);
        if self.delay > 0.0 {
            return false;
        }
        let Some(source) = self.pending.take() else {
            return false;
        };
        self.delay = REBUILD_DELAY;
        self.rebuild(ui, &source, theme);
        true
    }

    /// Rebuilds the page from `text` now.
    pub fn set_source(&mut self, ui: &mut Ui, text: &str, theme: &Theme) {
        self.pending = None;
        self.delay = REBUILD_DELAY;
        self.rebuild(ui, text, theme);
    }

    /// The Markdown the page was built from.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.shown_source
    }

    // ---- scrolling ---------------------------------------------------------------------

    /// How far down the page is, 0 to 1 (for following the editor's scroll in side-by-side view).
    #[must_use]
    pub fn scroll_fraction(&self, ui: &Ui) -> f32 {
        let Some(scroll) = self
            .mounted
            .as_ref()
            .and_then(|m| ui.get::<ScrollPanel>(m.scroll))
        else {
            return 0.0;
        };
        let max = scroll.max_offset();
        if max <= 0.0 { 0.0 } else { (scroll.offset() / max).clamp(0.0, 1.0) }
    }

    /// Where the page is scrolling to as a fraction of its length: [`scroll_fraction`](Self::scroll_fraction)
    /// once the glide ends. A host that follows the page against another view reads this, so its
    /// own scrolling is not taken for the user's.
    pub fn scroll_goal_fraction(&self, ui: &Ui) -> f32 {
        let Some(scroll) = self
            .mounted
            .as_ref()
            .and_then(|m| ui.get::<ScrollPanel>(m.scroll))
        else {
            return 0.0;
        };
        let max = scroll.max_offset();
        if max <= 0.0 { 0.0 } else { (scroll.offset_goal() / max).clamp(0.0, 1.0) }
    }

    /// Scrolls the page to a fraction of its length.
    pub fn set_scroll_fraction(&mut self, ui: &mut Ui, fraction: f32) {
        if let Some(m) = &self.mounted
            && let Some(scroll) = ui.get_mut::<ScrollPanel>(m.scroll)
        {
            let target = fraction.clamp(0.0, 1.0) * scroll.max_offset();
            if (scroll.offset_goal() - target).abs() > 0.5 {
                scroll.set_offset(target);
            }
        }
    }

    /// Scrolls the preview by `pages` viewport heights (for `PageUp`/`PageDown`).
    pub fn scroll_by_pages(&mut self, ui: &mut Ui, pages: f32) {
        if let Some(m) = &self.mounted
            && let Some(scroll) = ui.get_mut::<ScrollPanel>(m.scroll)
        {
            let target = (scroll.offset_goal() + pages * self.last_bounds.height.max(120.0))
                .clamp(0.0, scroll.max_offset());
            scroll.scroll_target_to_top(target, true);
        }
    }

    /// Scrolls smoothly to the top (`end = false`) or bottom (`end = true`) of the document.
    pub fn scroll_to_edge(&mut self, ui: &mut Ui, end: bool) {
        if let Some(m) = &self.mounted
            && let Some(scroll) = ui.get_mut::<ScrollPanel>(m.scroll)
        {
            let target = if end { scroll.max_offset() } else { 0.0 };
            scroll.scroll_target_to_top(target, true);
        }
    }

    /// Scrolls to the heading `#anchor` names. False when the document has no such heading.
    pub fn scroll_to_anchor(&mut self, ui: &mut Ui, anchor: &str) -> bool {
        let anchor = anchor.trim_start_matches('#');
        if anchor.is_empty() {
            return false;
        }
        let font = Font::ui();
        let mut hit = None;
        for &id in &self.text_ids {
            let Some(&(y, width)) = self.placed.get(&id) else {
                continue;
            };
            if let Some(text) = ui.get::<RichText>(id)
                && let Some(top) = text.heading_top(&font, width, anchor)
            {
                hit = Some(y + top);
                break;
            }
        }
        let (Some(y), Some(m)) = (hit, self.mounted.as_ref()) else {
            return false;
        };
        if let Some(scroll) = ui.get_mut::<ScrollPanel>(m.scroll) {
            scroll.scroll_target_to_top((y - 16.0).max(0.0), true);
        }
        true
    }

    // ---- actions -----------------------------------------------------------------------

    /// Reads one action of the `Ui`. Clicking a `<details>` header folds it; clicking a link gives
    /// the event the host must carry out. `None` when the action is not this preview's or needs
    /// nothing from the host.
    pub fn handle_action(
        &mut self,
        ui: &mut Ui,
        id: WidgetId,
        action: &Action,
    ) -> Option<PreviewEvent> {
        match action {
            Action::Custom(url) if self.text_ids.contains(&id) => self.follow(ui, url),
            Action::Pressed => {
                if let Some(url) = self.link_buttons.get(&id).cloned() {
                    return self.follow(ui, &url);
                }
                if let Some(&line) = self.formulas.get(&id) {
                    return Some(PreviewEvent::ShowSource { line });
                }
                if let Some((_, slug)) = self.toc_buttons.iter().find(|(b, _)| *b == id).cloned() {
                    let _ = self.scroll_to_anchor(ui, &slug);
                    return None;
                }
                if let Some(code) = self.copy_buttons.get(&id).cloned() {
                    if let Some(button) = ui.get_mut::<Button>(id) {
                        button.label = "Copied".to_owned();
                        let _ = button.set_icon("check");
                    }
                    return Some(PreviewEvent::CopyText(code));
                }
                if toggle_details(&mut self.nodes, id) {
                    let visible = true;
                    show_nodes(ui, &self.nodes, visible);
                    self.layout(ui, self.last_bounds);
                }
                None
            }
            _ => None,
        }
    }

    /// Follows a link as if it was clicked. Never opens or fetches anything itself: it gives the
    /// event for the host.
    pub fn follow(&mut self, ui: &mut Ui, url: &str) -> Option<PreviewEvent> {
        match self.scope.classify_link(url) {
            LinkTarget::Anchor(anchor) => {
                if self.scroll_to_anchor(ui, &anchor) {
                    None
                } else {
                    Some(PreviewEvent::Status {
                        text: format!("No heading '#{anchor}' in this document"),
                        is_error: false,
                    })
                }
            }
            elsewhere => elsewhere.into_event(),
        }
    }

    // ---- building ----------------------------------------------------------------------

    fn clear_page(&mut self, ui: &mut Ui) {
        for id in self.owned.drain(..) {
            ui.remove(id);
        }
        self.nodes.clear();
        self.text_ids.clear();
        self.link_buttons.clear();
        self.copy_buttons.clear();
        self.toc_buttons.clear();
        self.formulas.clear();
        self.placed.clear();
        self.pictures_in_page = 0;
    }

    fn rebuild(&mut self, ui: &mut Ui, source: &str, theme: &Theme) {
        if self.mounted.is_none() {
            self.shown_source = source.to_owned();
            return;
        }
        self.clear_page(ui);
        self.shown_source = source.to_owned();
        let headings = extract_headings(source);
        if headings.len() >= 2 {
            for (_level, title, slug) in headings.into_iter().take(12) {
                let label: String = title.chars().take(24).collect();
                let mut btn = Button::new(label);
                btn.set_variant(horizon_ui::look::Variant::Ghost);
                if let Some(id) = self.adopt(ui, btn) {
                    ui.set_tooltip(id, Some(format!("Go to #{slug}").as_str()));
                    self.toc_buttons.push((id, slug));
                }
            }
        }
        let blocks = split_blocks(source);
        self.nodes = self.build_nodes(ui, &blocks);
        self.restyle(ui, theme);
        self.layout(ui, self.last_bounds);
    }

    fn scroll_id(&self) -> Option<WidgetId> {
        self.mounted.as_ref().map(|m| m.scroll)
    }

    fn adopt(&mut self, ui: &mut Ui, widget: impl Widget) -> Option<WidgetId> {
        let scroll = self.scroll_id()?;
        let id = add_prose(ui, scroll, widget);
        self.owned.push(id);
        Some(id)
    }

    fn build_nodes(&mut self, ui: &mut Ui, blocks: &[Block]) -> Vec<Node> {
        let mut nodes = Vec::new();
        for block in blocks {
            match block {
                Block::Frontmatter(entries) => {
                    let mut frame = Panel::new();
                    frame.radius = 6.0;
                    let Some(frame_id) = self.adopt(ui, frame) else {
                        continue;
                    };
                    let mut rows = Vec::new();
                    for (key, val) in entries {
                        let mut k = RichText::from_markdown(&format!("**{}**", rich_plain(key)));
                        k.muted = true;
                        k.selectable = false;
                        let mut v = RichText::new();
                        v.set_markup(&rich_plain(val));
                        v.wrap = true;
                        v.selectable = true;
                        if let (Some(kid), Some(vid)) = (self.adopt(ui, k), self.adopt(ui, v)) {
                            rows.push((kid, vid));
                        }
                    }
                    nodes.push(Node::Frontmatter(FrontmatterNode {
                        frame: frame_id,
                        rows,
                    }));
                }
                Block::Alert { kind, body } => {
                    let mut frame = Panel::new();
                    frame.radius = 6.0;
                    let Some(frame_id) = self.adopt(ui, frame) else {
                        continue;
                    };
                    let mut bar = Panel::new();
                    bar.radius = 2.0;
                    let Some(bar_id) = self.adopt(ui, bar) else {
                        continue;
                    };
                    let mut title = RichText::from_markdown(&format!(
                        "$({}) **{}**",
                        kind.icon(),
                        kind.title()
                    ));
                    title.selectable = false;
                    let Some(title_id) = self.adopt(ui, title) else {
                        continue;
                    };
                    let body_nodes = self.build_nodes(ui, body);
                    nodes.push(Node::Alert(AlertNode {
                        kind: *kind,
                        frame: frame_id,
                        bar: bar_id,
                        title: title_id,
                        body: body_nodes,
                    }));
                }
                Block::Text(markdown) => {
                    let mut text = RichText::from_markdown(markdown);
                    text.wrap = true;
                    text.selectable = true;
                    if let Some(id) = self.adopt(ui, text) {
                        self.text_ids.push(id);
                        nodes.push(Node::Text(id));
                    }
                }
                Block::Images(images) => {
                    let items: Vec<ImageItem> = images
                        .iter()
                        .filter_map(|image| self.build_image(ui, image))
                        .collect();
                    if !items.is_empty() {
                        nodes.push(Node::Images(items));
                    }
                }
                Block::Code { language, code } => {
                    let mut frame = Panel::new();
                    frame.radius = 6.0;
                    let Some(frame_id) = self.adopt(ui, frame) else {
                        continue;
                    };
                    let Some(divider_id) = self.adopt(ui, Panel::new()) else {
                        continue;
                    };
                    let mut badge = RichText::new();
                    badge.set_markup(&rich_plain(if language.is_empty() { "code" } else { language.as_str() }));
                    badge.muted = true;
                    badge.selectable = false;
                    let Some(badge_id) = self.adopt(ui, badge) else {
                        continue;
                    };
                    let mut copy = Button::new("Copy");
                    copy.set_variant(horizon_ui::look::Variant::Ghost);
                    let _ = copy.set_icon("copy");
                    let Some(copy_id) = self.adopt(ui, copy) else {
                        continue;
                    };
                    self.copy_buttons.insert(copy_id, code.clone());
                    // The fence is longer than any run of backticks in the code, so it cannot end early
                    let longest = code
                        .split(|c: char| c != '`')
                        .map(str::len)
                        .max()
                        .unwrap_or(0);
                    let fence = "`".repeat(longest.max(2) + 1);
                    let mut body = RichText::from_markdown(&format!("{fence}{language}\n{code}\n{fence}"));
                    body.wrap = true;
                    body.selectable = true;
                    let Some(body_id) = self.adopt(ui, body) else {
                        continue;
                    };
                    self.text_ids.push(body_id);
                    nodes.push(Node::Code(CodeNode {
                        frame: frame_id,
                        divider: divider_id,
                        badge: badge_id,
                        copy: copy_id,
                        body: body_id,
                    }));
                }
                Block::Formula { latex, line } => {
                    let formula = FormulaView::new(latex.clone()).with_place(format!("line {}", line + 1));
                    if let Some(id) = self.adopt(ui, formula) {
                        self.formulas.insert(id, *line);
                        nodes.push(Node::Formula(id));
                    }
                }
                Block::Table(table) => {
                    if let Some(node) = self.build_table(ui, table) {
                        nodes.push(node);
                    }
                }
                Block::Details {
                    summary,
                    open,
                    body,
                } => {
                    let mut frame = Panel::new();
                    frame.radius = 6.0;
                    let Some(frame_id) = self.adopt(ui, frame) else {
                        continue;
                    };
                    let mut header = Button::new(summary.clone());
                    header.set_variant(horizon_ui::look::Variant::Ghost);
                    header.set_align_origin(Origin::Left);
                    let _ = header.set_icon(if *open { "chevron-down" } else { "chevron-right" });
                    let Some(header_id) = self.adopt(ui, header) else {
                        continue;
                    };
                    let body_nodes = self.build_nodes(ui, body);
                    nodes.push(Node::Details(DetailsNode {
                        frame: frame_id,
                        header: header_id,
                        open: *open,
                        summary: summary.clone(),
                        body: body_nodes,
                    }));
                }
            }
        }
        // Closed sections hide what is in them
        show_nodes(ui, &nodes, true);
        nodes
    }

    fn build_table(&mut self, ui: &mut Ui, table: &TableBlock) -> Option<Node> {
        let mut frame = Panel::new();
        frame.radius = 6.0;
        let frame_id = self.adopt(ui, frame)?;
        let columns = table.header.len();
        let row_count = 1 + table.rows.len();
        let mut row_bgs = Vec::new();
        for r in 0..row_count {
            if r == 0 || r % 2 == 0 {
                if let Some(bg_id) = self.adopt(ui, Panel::new()) {
                    row_bgs.push((r, bg_id));
                }
            }
        }
        let mut cells = Vec::new();
        for (r, row) in std::iter::once(&table.header).chain(table.rows.iter()).enumerate() {
            let mut ids = Vec::new();
            for (c, cell) in row.iter().enumerate() {
                // The header row is bold
                let source = if r == 0 && !cell.is_empty() {
                    format!("**{cell}**")
                } else {
                    cell.clone()
                };
                let mut text = RichText::from_markdown(&source);
                text.wrap = true;
                text.selectable = true;
                text.align = match table.aligns.get(c) {
                    Some(ColumnAlign::Center) => Origin::Top,
                    Some(ColumnAlign::Right) => Origin::TopRight,
                    _ => Origin::TopLeft,
                };
                if let Some(id) = self.adopt(ui, text) {
                    self.text_ids.push(id);
                    ids.push(id);
                }
            }
            cells.push(ids);
        }
        let mut lines = Vec::new();
        for _ in 0..cells.len().saturating_sub(1) + columns.saturating_sub(1) {
            if let Some(id) = self.adopt(ui, Panel::new()) {
                lines.push(id);
            }
        }
        Some(Node::Table(TableNode {
            frame: frame_id,
            row_bgs,
            cells,
            lines,
            columns,
        }))
    }

    fn build_image(&mut self, ui: &mut Ui, image: &ImageRef) -> Option<ImageItem> {
        let alt = image.display_alt();
        let source = self.scope.resolve_image(&image.source);
        let mut note = source.fallback_note().to_owned();
        let mut loaded = None;
        if let ImageSource::Local(path) = &source {
            if self.pictures_in_page >= MAX_PICTURES {
                note = "image limit of this page reached".to_owned();
            } else {
                match self.cache.get(path) {
                    Ok(picture) => {
                        self.pictures_in_page += 1;
                        loaded = Some(picture);
                    }
                    Err(problem) => note = problem,
                }
            }
        }

        let link = image.link.clone().filter(|l| !l.trim().is_empty());
        let tooltip = match &link {
            Some(url) => format!("{alt} — {url}"),
            None => alt.clone(),
        };

        let (kind, size) = if let Some(picture) = loaded {
            // The picture's own size, or the width asked for with the height following it
            let natural = Vec2::new(picture.width as f32, picture.height as f32);
            let size = match (image.width, image.height) {
                (Some(w), Some(h)) => Vec2::new(w, h),
                (Some(w), None) => Vec2::new(w, natural.y * (w / natural.x.max(1.0))),
                (None, Some(h)) => Vec2::new(natural.x * (h / natural.y.max(1.0)), h),
                (None, None) => natural,
            };
            let mut view = ImageView::from_image(picture.image);
            view.fit = ImageFit::Stretch;
            let id = self.adopt(ui, view)?;
            ui.set_tooltip(id, Some(tooltip.as_str()));
            (ImageKind::Picture(id), size)
        } else {
            let mut frame = Panel::new();
            frame.radius = 6.0;
            let frame_id = self.adopt(ui, frame)?;
            let mut alt_text = RichText::new();
            alt_text.set_markup(&format!("$(file-media) {}", rich_plain(&alt)));
            alt_text.wrap = true;
            alt_text.selectable = false;
            let alt_id = add_prose(ui, frame_id, alt_text);
            let note_id = (!note.is_empty()).then(|| {
                let mut t = RichText::new();
                t.set_markup(&rich_plain(&note));
                t.wrap = true;
                t.muted = true;
                t.selectable = false;
                add_prose(ui, frame_id, t)
            });
            ui.set_tooltip(frame_id, Some(tooltip.as_str()));
            (
                ImageKind::Fallback {
                    frame: frame_id,
                    alt: alt_id,
                    note: note_id,
                },
                Vec2::ZERO,
            )
        };

        let mut link_button = None;
        if let Some(url) = link
            && let Some(scroll) = self.scroll_id()
        {
            let mut button = Button::new(alt.clone());
            button.set_variant(horizon_ui::look::Variant::Ghost);
            let _ = button.set_icon("link-external");
            let id = add_prose(ui, scroll, button);
            self.owned.push(id);
            self.link_buttons.insert(id, url);
            link_button = Some(id);
        }
        Some(ImageItem {
            kind,
            size,
            link_button,
        })
    }

    /// Colours and sizes every widget of the page from the theme and the zoom.
    fn restyle(&mut self, ui: &mut Ui, theme: &Theme) {
        let c = theme.colors();
        let body = text::NAME * self.zoom;
        let caption = text::SMALL * self.zoom;
        let mut frames: Vec<WidgetId> = Vec::new();
        let mut code_frames: Vec<WidgetId> = Vec::new();
        let mut alerts: Vec<(AlertKind, WidgetId, WidgetId, WidgetId)> = Vec::new();
        let mut row_bgs: Vec<(usize, WidgetId)> = Vec::new();
        let mut texts: Vec<(WidgetId, bool)> = Vec::new();
        let mut lines: Vec<WidgetId> = Vec::new();
        collect_styled(
            &self.nodes,
            &mut frames,
            &mut code_frames,
            &mut alerts,
            &mut row_bgs,
            &mut texts,
            &mut lines,
        );
        for &id in &self.text_ids {
            if let Some(t) = ui.get_mut::<RichText>(id) {
                t.font_size = body;
                t.color = Some(c.text);
            }
        }
        for &id in self.formulas.keys() {
            if let Some(formula) = ui.get_mut::<FormulaView>(id) {
                formula.font_size = body;
            }
        }
        for (id, is_note) in texts {
            if let Some(t) = ui.get_mut::<RichText>(id) {
                t.font_size = if is_note { caption } else { body };
                t.color = if is_note { None } else { Some(c.text) };
            }
        }
        let ut = theme.ui_theme();
        for id in frames {
            if let Some(p) = ui.get_mut::<Panel>(id) {
                p.color = Some(c.panel_bg.with_alpha(1.0));
                p.outline = Some(c.subtle_border);
            }
        }
        for id in code_frames {
            if let Some(p) = ui.get_mut::<Panel>(id) {
                p.color = Some(ut.field());
                p.outline = Some(c.subtle_border);
            }
        }
        for (r, id) in row_bgs {
            if let Some(p) = ui.get_mut::<Panel>(id) {
                p.color = Some(if r == 0 {
                    ut.accent.with_alpha(if ut.is_dark() { 0.14 } else { 0.10 })
                } else {
                    ut.text.with_alpha(if ut.is_dark() { 0.035 } else { 0.03 })
                });
                p.outline = None;
            }
        }
        for (kind, frame_id, bar_id, title_id) in alerts {
            let accent = match kind {
                AlertKind::Note => ut.info(),
                AlertKind::Tip => ut.success,
                AlertKind::Important => ut.accent,
                AlertKind::Warning => ut.warning(),
                AlertKind::Caution => ut.danger,
            };
            if let Some(p) = ui.get_mut::<Panel>(frame_id) {
                p.color = Some(accent.with_alpha(if ut.is_dark() { 0.11 } else { 0.08 }));
                p.outline = Some(accent.with_alpha(0.32));
            }
            if let Some(p) = ui.get_mut::<Panel>(bar_id) {
                p.color = Some(accent);
                p.outline = None;
            }
            if let Some(t) = ui.get_mut::<RichText>(title_id) {
                t.font_size = caption;
                t.color = Some(accent);
            }
        }
        for id in lines {
            if let Some(p) = ui.get_mut::<Panel>(id) {
                p.color = Some(c.subtle_border);
                p.outline = None;
            }
        }
    }

    // ---- layout ------------------------------------------------------------------------

    /// Places the preview in `bounds` and the page's blocks inside it.
    pub fn layout(&mut self, ui: &mut Ui, bounds: Rect) {
        self.last_bounds = bounds;
        let Some(m) = &self.mounted else {
            return;
        };
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let (root, scroll, page, anchored) = (m.root, m.scroll, m.page, m.anchored);
        let origin = if anchored { Vec2::ZERO } else { bounds.min() };
        place(ui, root, origin.x, origin.y, bounds.width, bounds.height);
        place(ui, scroll, 0.0, 0.0, bounds.width, bounds.height);

        let font = Font::ui();
        let room = bounds.width.max(120.0);
        let page_w = (PAGE_WIDTH * self.zoom).min((room - PAGE_MARGIN * 2.0).max(120.0));
        let margin = ((room - page_w) / 2.0).max(0.0);
        let inner = PAGE_INNER.min(page_w * 0.08);
        let text_w = (page_w - inner * 2.0 - 14.0).max(80.0);
        let x = margin + inner;

        self.placed.clear();
        let mut y = PAGE_TOP;
        if !self.toc_buttons.is_empty() {
            let mut tx = x;
            let mut row_h = 0.0f32;
            for (btn, _) in &self.toc_buttons {
                let label_w = ui
                    .get::<Button>(*btn)
                    .map_or(72.0, |b| b.measure(&font, Vec2::new(4096.0, 24.0)).x.ceil() + 4.0)
                    .min(text_w);
                if tx > x && tx + label_w > x + text_w {
                    tx = x;
                    y += 30.0;
                }
                place(ui, *btn, tx, y, label_w, 24.0);
                tx += label_w + 10.0;
                row_h = 24.0;
            }
            if row_h > 0.0 {
                y += row_h + SPACING * 2.0;
            }
        }
        let mut ctx = LayoutCtx {
            ui,
            font: &font,
            placed: &mut self.placed,
            body_px: text::NAME * self.zoom,
        };
        y = layout_nodes(&mut ctx, &self.nodes, x, y, text_w);
        let content = (y + PAGE_BOTTOM - SPACING).max(bounds.height);
        place(
            ui,
            page,
            margin,
            PAGE_GAP,
            page_w,
            (content - PAGE_GAP * 2.0).max(0.0),
        );
        if let Some(sp) = ui.get_mut::<ScrollPanel>(scroll) {
            sp.set_content_height(content);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Layout helpers
// ---------------------------------------------------------------------------------------------

/// Adds a widget of the page with the interface font. The page shares its [`Ui`] with the code editors, whose font is the
/// code font as long as one of them is on show, so a page that took the font it finds would be measured with one and
/// painted with the other.
fn add_prose(ui: &mut Ui, parent: WidgetId, widget: impl Widget) -> WidgetId {
    let id = ui.add_child(parent, widget);
    ui.set_font(id, Some(Font::ui()));
    id
}

struct LayoutCtx<'a> {
    ui: &'a mut Ui,
    font: &'a Font,
    placed: &'a mut HashMap<WidgetId, (f32, f32)>,
    body_px: f32,
}

fn layout_nodes(ctx: &mut LayoutCtx<'_>, nodes: &[Node], x: f32, mut y: f32, width: f32) -> f32 {
    for node in nodes {
        match node {
            Node::Frontmatter(fm) => {
                let mut cur_y = y + 8.0;
                for (kid, vid) in &fm.rows {
                    let kw = (width * 0.28).clamp(80.0, 160.0);
                    let vw = (width - kw - 24.0).max(60.0);
                    let kh = text_height(ctx, *kid, kw);
                    let vh = text_height(ctx, *vid, vw);
                    let rh = kh.max(vh).max(18.0);
                    place(ctx.ui, *kid, x + 10.0, cur_y, kw, rh);
                    place(ctx.ui, *vid, x + 16.0 + kw, cur_y, vw, rh);
                    cur_y += rh + 4.0;
                }
                let h = (cur_y + 4.0 - y).max(28.0);
                place(ctx.ui, fm.frame, x, y, width, h);
                y += h + SPACING * 2.0;
            }
            Node::Alert(alert) => {
                let inner_x = x + 16.0;
                let inner_w = (width - 26.0).max(60.0);
                let title_h = text_height(ctx, alert.title, inner_w).max(18.0);
                place(ctx.ui, alert.title, inner_x, y + 8.0, inner_w, title_h);
                let body_end = layout_nodes(ctx, &alert.body, inner_x, y + 12.0 + title_h, inner_w);
                let total_h = (body_end + 4.0 - y).max(title_h + 20.0);
                place(ctx.ui, alert.frame, x, y, width, total_h);
                place(ctx.ui, alert.bar, x, y, 4.0, total_h);
                y += total_h + SPACING * 2.0;
            }
            Node::Text(id) => {
                let height = ctx
                    .ui
                    .get::<RichText>(*id)
                    .map_or(0.0, |t| t.measure(ctx.font, Vec2::new(width, 0.0)).y)
                    .ceil();
                place(ctx.ui, *id, x, y, width, height);
                ctx.placed.insert(*id, (y, width));
                y += height + SPACING;
            }
            Node::Formula(id) => {
                let formula = ctx.ui.get::<FormulaView>(*id);
                let height = formula.map_or(0.0, |f| f.measure(ctx.font, Vec2::new(width, 0.0)).y).ceil();
                place(ctx.ui, *id, x, y, width, height);
                y += height + SPACING;
            }
            Node::Images(items) => {
                y = layout_images(ctx, items, x, y, width);
            }
            Node::Details(details) => {
                y = layout_details(ctx, details, x, y, width);
            }
            Node::Code(code) => {
                y = layout_code(ctx, code, x, y, width);
            }
            Node::Table(table) => {
                y = layout_table(ctx, table, x, y, width);
            }
        }
    }
    y
}

fn layout_code(ctx: &mut LayoutCtx<'_>, code: &CodeNode, x: f32, y: f32, width: f32) -> f32 {
    let body_h = text_height(ctx, code.body, width);
    let copy_w = ctx
        .ui
        .get::<Button>(code.copy)
        .map_or(COPY_WIDTH, |b| {
            b.measure(ctx.font, Vec2::new(4096.0, 22.0)).x
        })
        .max(COPY_WIDTH);
    place(ctx.ui, code.frame, x, y, width, CODE_HEADER + body_h);
    place(ctx.ui, code.divider, x + 1.0, y + CODE_HEADER - 1.0, (width - 2.0).max(0.0), 1.0);
    place(
        ctx.ui,
        code.badge,
        x + 10.0,
        y + 4.0,
        (width - copy_w - 24.0).max(40.0),
        18.0,
    );
    place(
        ctx.ui,
        code.copy,
        x + width - copy_w - 6.0,
        y + 2.0,
        copy_w,
        22.0,
    );
    place(ctx.ui, code.body, x, y + CODE_HEADER, width, body_h);
    y + CODE_HEADER + body_h + SPACING
}

/// Column widths for a table that is wider than the room: the columns that are narrower than their
/// share keep their width and the wide ones give way, none under [`CELL_MIN_WIDTH`].
fn fit_columns(want: &[f32], width: f32) -> Vec<f32> {
    let mut out = want.to_vec();
    let mut fixed = vec![false; want.len()];
    loop {
        let free: f32 = out.iter().zip(&fixed).filter(|(_, f)| !**f).map(|(w, _)| *w).sum();
        let held: f32 = out.iter().zip(&fixed).filter(|(_, f)| **f).map(|(w, _)| *w).sum();
        let room = width - held;
        if free <= room || room <= 0.0 || free <= 0.0 {
            break;
        }
        let scale = room / free;
        let mut changed = false;
        for i in 0..out.len() {
            if !fixed[i] && out[i] * scale < CELL_MIN_WIDTH {
                out[i] = CELL_MIN_WIDTH;
                fixed[i] = true;
                changed = true;
            }
        }
        if !changed {
            for i in 0..out.len() {
                if !fixed[i] {
                    out[i] *= scale;
                }
            }
            break;
        }
    }
    out
}

fn layout_table(ctx: &mut LayoutCtx<'_>, table: &TableNode, x: f32, y: f32, width: f32) -> f32 {
    let columns = table.columns.max(1);
    let mut want = vec![CELL_MIN_WIDTH; columns];
    for row in &table.cells {
        for (c, id) in row.iter().enumerate().take(columns) {
            // A very wide measure gives the cell's text on one line
            let natural = ctx
                .ui
                .get::<RichText>(*id)
                .map_or(0.0, |t| t.measure(ctx.font, Vec2::new(4096.0, 0.0)).x);
            want[c] = want[c].max(natural.ceil() + CELL_PAD_X * 2.0 + 12.0);
        }
    }
    let widths = if want.iter().sum::<f32>() <= width {
        want
    } else {
        fit_columns(&want, width)
    };
    let total_w: f32 = widths.iter().sum();

    let mut row_tops = Vec::with_capacity(table.cells.len());
    let mut row_heights = Vec::with_capacity(table.cells.len());
    let mut cursor = y;
    for row in &table.cells {
        row_tops.push(cursor);
        let mut tallest = 0.0f32;
        let mut cell_x = x;
        for (c, id) in row.iter().enumerate().take(columns) {
            let inner = (widths[c] - CELL_PAD_X * 2.0).max(8.0);
            let height = text_height(ctx, *id, inner);
            place(ctx.ui, *id, cell_x + CELL_PAD_X, cursor + CELL_PAD_Y, inner, height);
            tallest = tallest.max(height);
            cell_x += widths[c];
        }
        let rh = tallest + CELL_PAD_Y * 2.0;
        row_heights.push(rh);
        cursor += rh;
    }
    let total_h = cursor - y;
    place(ctx.ui, table.frame, x, y, total_w, total_h);
    for (r, bg_id) in &table.row_bgs {
        if let (Some(&top), Some(&rh)) = (row_tops.get(*r), row_heights.get(*r)) {
            place(ctx.ui, *bg_id, x + 1.0, top, (total_w - 2.0).max(0.0), rh);
        }
    }

    // The row separators, then the column separators
    let mut lines = table.lines.iter();
    for top in row_tops.iter().skip(1) {
        if let Some(line) = lines.next() {
            place(ctx.ui, *line, x + 1.0, *top, (total_w - 2.0).max(0.0), 1.0);
        }
    }
    let mut edge = x;
    for width in widths.iter().take(columns - 1) {
        edge += *width;
        if let Some(line) = lines.next() {
            place(ctx.ui, *line, edge, y + 1.0, 1.0, (total_h - 2.0).max(0.0));
        }
    }
    y + total_h + SPACING
}

fn layout_images(ctx: &mut LayoutCtx<'_>, items: &[ImageItem], x: f32, mut y: f32, width: f32) -> f32 {
    let mut cursor = 0.0f32;
    let mut row_height = 0.0f32;
    for item in items {
        // Size of the item and, for a linked picture, the button under it
        let (item_w, item_h) = match &item.kind {
            ImageKind::Picture(_) => {
                let mut size = item.size.max(Vec2::splat(1.0));
                if size.x > width {
                    size *= width / size.x;
                }
                (size.x, size.y)
            }
            ImageKind::Fallback { alt, note, .. } => {
                let inner_w = (width - 20.0).max(40.0);
                let alt_h = text_height(ctx, *alt, inner_w);
                let note_h = note.map_or(0.0, |n| text_height(ctx, n, inner_w));
                let want_w = fallback_width(ctx, *alt, *note).min(width);
                (want_w, alt_h + note_h + 12.0 + if note_h > 0.0 { 2.0 } else { 0.0 })
            }
        };
        let button_h = item
            .link_button
            .map_or(0.0, |_| LINK_BUTTON_HEIGHT + 2.0);
        if cursor > 0.0 && cursor + item_w > width {
            y += row_height + SPACING;
            cursor = 0.0;
            row_height = 0.0;
        }
        let at = Vec2::new(x + cursor, y);
        match &item.kind {
            ImageKind::Picture(id) => place(ctx.ui, *id, at.x, at.y, item_w, item_h),
            ImageKind::Fallback { frame, alt, note } => {
                place(ctx.ui, *frame, at.x, at.y, item_w, item_h);
                let inner_w = (item_w - 20.0).max(40.0);
                let alt_h = text_height(ctx, *alt, inner_w);
                place(ctx.ui, *alt, 10.0, 6.0, inner_w, alt_h);
                if let Some(note) = note {
                    let note_h = text_height(ctx, *note, inner_w);
                    place(ctx.ui, *note, 10.0, 6.0 + alt_h + 2.0, inner_w, note_h);
                }
            }
        }
        if let Some(button) = item.link_button {
            let label_w = ctx
                .ui
                .get::<Button>(button)
                .map_or(80.0, |b| ctx.font.measure(&b.label, ctx.body_px).x + 44.0)
                .clamp(60.0, 260.0)
                .min(width);
            place(
                ctx.ui,
                button,
                at.x,
                at.y + item_h + 2.0,
                label_w,
                LINK_BUTTON_HEIGHT,
            );
        }
        cursor += item_w.max(1.0) + SPACING;
        row_height = row_height.max(item_h + button_h);
    }
    y + row_height + SPACING
}

fn text_height(ctx: &LayoutCtx<'_>, id: WidgetId, width: f32) -> f32 {
    ctx.ui
        .get::<RichText>(id)
        .map_or(0.0, |t| t.measure(ctx.font, Vec2::new(width, 0.0)).y)
        .ceil()
}

fn fallback_width(ctx: &LayoutCtx<'_>, alt: WidgetId, note: Option<WidgetId>) -> f32 {
    // A very wide measure gives the text on one line
    let natural = |id: WidgetId| {
        ctx.ui
            .get::<RichText>(id)
            .map_or(0.0, |t| t.measure(ctx.font, Vec2::new(4096.0, 0.0)).x)
    };
    let widest = natural(alt).max(note.map_or(0.0, natural));
    (widest + 20.0 + 4.0).max(120.0).ceil()
}

fn layout_details(
    ctx: &mut LayoutCtx<'_>,
    details: &DetailsNode,
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    let header_w = (ctx.font.measure(&details.summary, ctx.body_px).x + 56.0)
        .clamp(160.0, (width - DETAILS_PAD.horizontal()).max(160.0));
    place(
        ctx.ui,
        details.header,
        x + DETAILS_PAD.left,
        y + DETAILS_PAD.top,
        header_w,
        HEADER_HEIGHT,
    );
    let mut bottom = y + DETAILS_PAD.top + HEADER_HEIGHT;
    if details.open {
        bottom += 4.0;
        let body_x = x + DETAILS_PAD.left + DETAILS_INDENT;
        let body_w = (width - DETAILS_PAD.horizontal() - DETAILS_INDENT - 4.0).max(60.0);
        let end = layout_nodes(ctx, &details.body, body_x, bottom, body_w);
        bottom = (end - SPACING).max(bottom);
    }
    bottom += DETAILS_PAD.bottom;
    place(ctx.ui, details.frame, x, y, width, bottom - y);
    bottom + SPACING
}

fn place(ui: &mut Ui, id: WidgetId, x: f32, y: f32, w: f32, h: f32) {
    ui.set_style(
        id,
        Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            position: Vec2::new(x, y),
            size: Vec2::new(w.max(0.0), h.max(0.0)),
            ..Default::default()
        },
    );
}

// ---------------------------------------------------------------------------------------------
// Tree helpers
// ---------------------------------------------------------------------------------------------

fn find_header(nodes: &[Node], id: WidgetId) -> bool {
    nodes.iter().any(|node| match node {
        Node::Details(d) => d.header == id || find_header(&d.body, id),
        _ => false,
    })
}

/// Folds or unfolds the section whose header is `id`. False when none is.
fn toggle_details(nodes: &mut [Node], id: WidgetId) -> bool {
    for node in nodes {
        if let Node::Details(d) = node {
            if d.header == id {
                d.open = !d.open;
                return true;
            }
            if toggle_details(&mut d.body, id) {
                return true;
            }
        }
    }
    false
}

/// Shows or hides what the sections hide: a closed section's body is not shown, and the header's
/// icon says which way it is.
fn show_nodes(ui: &mut Ui, nodes: &[Node], visible: bool) {
    for node in nodes {
        match node {
            Node::Frontmatter(fm) => {
                ui.set_visible(fm.frame, visible);
                for (k, v) in &fm.rows {
                    ui.set_visible(*k, visible);
                    ui.set_visible(*v, visible);
                }
            }
            Node::Alert(alert) => {
                ui.set_visible(alert.frame, visible);
                ui.set_visible(alert.bar, visible);
                ui.set_visible(alert.title, visible);
                show_nodes(ui, &alert.body, visible);
            }
            Node::Text(id) | Node::Formula(id) => ui.set_visible(*id, visible),
            Node::Images(items) => {
                for item in items {
                    match &item.kind {
                        ImageKind::Picture(id) => ui.set_visible(*id, visible),
                        ImageKind::Fallback { frame, .. } => ui.set_visible(*frame, visible),
                    }
                    if let Some(button) = item.link_button {
                        ui.set_visible(button, visible);
                    }
                }
            }
            Node::Code(code) => {
                for id in [code.frame, code.divider, code.badge, code.copy, code.body] {
                    ui.set_visible(id, visible);
                }
            }
            Node::Table(table) => {
                ui.set_visible(table.frame, visible);
                for (_, bg) in &table.row_bgs {
                    ui.set_visible(*bg, visible);
                }
                for id in table.lines.iter().chain(table.cells.iter().flatten()) {
                    ui.set_visible(*id, visible);
                }
            }
            Node::Details(d) => {
                ui.set_visible(d.frame, visible);
                ui.set_visible(d.header, visible);
                if let Some(button) = ui.get_mut::<Button>(d.header) {
                    let _ = button.set_icon(if d.open { "chevron-down" } else { "chevron-right" });
                }
                show_nodes(ui, &d.body, visible && d.open);
            }
        }
    }
}

/// The panels and text of picture cards, code cards, alerts, tables and sections, for colouring.
fn collect_styled(
    nodes: &[Node],
    frames: &mut Vec<WidgetId>,
    code_frames: &mut Vec<WidgetId>,
    alerts: &mut Vec<(AlertKind, WidgetId, WidgetId, WidgetId)>,
    row_bgs: &mut Vec<(usize, WidgetId)>,
    texts: &mut Vec<(WidgetId, bool)>,
    lines: &mut Vec<WidgetId>,
) {
    for node in nodes {
        match node {
            Node::Frontmatter(fm) => {
                frames.push(fm.frame);
                for (k, v) in &fm.rows {
                    texts.push((*k, true));
                    texts.push((*v, false));
                }
            }
            Node::Alert(alert) => {
                alerts.push((alert.kind, alert.frame, alert.bar, alert.title));
                collect_styled(
                    &alert.body,
                    frames,
                    code_frames,
                    alerts,
                    row_bgs,
                    texts,
                    lines,
                );
            }
            Node::Text(_) | Node::Formula(_) => {}
            Node::Images(items) => {
                for item in items {
                    if let ImageKind::Fallback { frame, alt, note } = &item.kind {
                        frames.push(*frame);
                        texts.push((*alt, false));
                        if let Some(note) = note {
                            texts.push((*note, true));
                        }
                    }
                }
            }
            Node::Details(d) => {
                frames.push(d.frame);
                collect_styled(
                    &d.body,
                    frames,
                    code_frames,
                    alerts,
                    row_bgs,
                    texts,
                    lines,
                );
            }
            Node::Code(code) => {
                code_frames.push(code.frame);
                lines.push(code.divider);
                texts.push((code.badge, true));
            }
            Node::Table(table) => {
                frames.push(table.frame);
                row_bgs.extend(table.row_bgs.iter().copied());
                lines.extend(table.lines.iter().copied());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page came up while the code font was still the one of the center, was measured with it and painted with the
    /// other, so its first block was too low for its lines and got a scrollbar of its own.
    #[test]
    fn a_block_has_room_for_its_lines_whatever_font_the_editors_have() {
        let theme = Theme::default();
        let source = "# Mix\n\nA *small* project with **several** languages.\n\n- Rust\n- Python\n- TypeScript\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        for before in [Font::mono(), Font::ui()] {
            let mut ui = Ui::new();
            ui.font = before;
            let mut page = MarkdownPreview::new();
            page.mount(&mut ui, None, &theme);
            page.set_visible(&mut ui, true);
            let window = Rect::new(0.0, 0.0, 1000.0, 800.0);
            page.layout(&mut ui, window);
            page.set_source(&mut ui, source, &theme);
            for after in [Font::ui(), Font::mono()] {
                ui.font = after;
                ui.update(&horizon_input::InputState::default(), window, 0.0);
                assert!(page.text_ids.len() > 4);
                for &id in &page.text_ids {
                    let (text, bounds) = (ui.get::<RichText>(id).expect("a text"), ui.bounds(id).expect("placed"));
                    let hidden = text.max_scroll(&Font::ui(), bounds);
                    assert!(hidden <= 0.5, "{hidden} of {:?} is out of sight", text.plain_text());
                }
            }
        }
    }

    #[test]
    fn a_block_of_hidl_on_the_page_has_the_colors_of_the_editor() {
        let code = "entity Door {\n    on change open { }\n}\nonce { }";
        let colors = |fence: &str| {
            let theme = Theme::default();
            let mut ui = Ui::new();
            let mut page = MarkdownPreview::new();
            page.mount(&mut ui, None, &theme);
            page.set_visible(&mut ui, true);
            page.layout(&mut ui, Rect::new(0.0, 0.0, 1000.0, 800.0), &theme);
            page.set_source(&mut ui, &format!("# Doors\n\n```{fence}\n{code}\n```\n"), &theme);
            let runs = page.text_ids.iter().flat_map(|&id| ui.get::<RichText>(id).expect("a text").runs().to_vec());
            runs.filter_map(|run| Some((run.text.trim().to_owned(), run.syntax?))).filter(|(word, _)| !word.is_empty()).collect::<Vec<_>>()
        };
        let read = horizon_syntax::Highlighter::new(horizon_syntax::Language::Hidl).highlight(code);
        let editor = code.lines().zip(&read.lines).flat_map(|(line, spans)| {
            spans.iter().map(|span| (line[span.start..span.end()].trim().to_owned(), span.kind)).filter(|(word, _)| !word.is_empty())
        });
        let editor = editor.collect::<Vec<_>>();
        assert!(editor.len() > 5, "{editor:?}");
        assert_eq!(colors("hidl"), editor);
        assert_eq!(colors("hor"), editor);
        assert_eq!(colors("text"), []);
    }

    #[test]
    fn a_formula_has_its_place_and_its_mistake_leads_to_its_line() {
        let theme = Theme::default();
        let mut ui = Ui::new();
        let mut page = MarkdownPreview::new();
        page.mount(&mut ui, None, &theme);
        page.set_visible(&mut ui, true);
        page.layout(&mut ui, Rect::new(0.0, 0.0, 1000.0, 800.0), &theme);
        page.set_source(&mut ui, "One\n\n$$\\frac{a}{b}$$\n\nTwo\n\n$$\\foo$$\n", &theme);
        let of_line = |line: usize| *page.formulas.iter().find(|(_, at)| **at == line).expect("a formula").0;
        let (good, wrong) = (of_line(2), of_line(6));
        ui.update(&horizon_input::InputState::default(), Rect::new(0.0, 0.0, 1000.0, 800.0), 0.0);
        let height = |id: WidgetId| ui.bounds(id).expect("placed").height;
        assert!(height(good) > 30.0 && height(wrong) > 30.0, "{} {}", height(good), height(wrong));
        let event = page.handle_action(&mut ui, wrong, &Action::Pressed, &theme);
        assert_eq!(event, Some(PreviewEvent::ShowSource { line: 6 }));
    }
}
