# `hex_ide::preview` host API

Registration (crate owner): `pub mod preview;` in `src/lib.rs`. No new dependencies
(`horizon-ui`, `horizon-graphics`, `horizon-input`, `horizon-layout`, `horizon-core`, `glam`, `thiserror`).
Nothing in this module reads files at construction; `new()` is cheap everywhere. No cargo or tests were run.

## Events the host carries out

```rust
pub enum PreviewEvent {
    OpenFile { path: PathBuf, line: usize, column: usize }, // 0-based, path exists and is inside the scope
    OpenExternal(String),                                    // http/https/mailto, only after the user clicked
    Status { text: String, is_error: bool },
    Close,                                                   // picture view: Escape (if enabled)
}
impl PreviewEvent { pub fn into_app_action(self) -> Option<AppAction> }
// OpenFile -> OpenFile / OpenFileAt, Status -> StatusMessage, Close -> CloseActiveTab,
// OpenExternal -> None (bridge has no variant; host opens the URL, or add AppAction::OpenExternal(String)).
```

## Kinds and layout

```rust
PreviewKind::of(&Path) -> Option<PreviewKind>   // Markdown (.md/.markdown) | Picture
is_markdown_path(&Path) -> bool;  is_picture_path(&Path) -> bool;  PICTURE_EXTENSIONS

PreviewLayout::new(PreviewMode) / default()   // mode Source, ratio 0.5
  .mode() / .set_mode(m) / .cycle() / .toggle()        // F7 = toggle(): Source <-> Preview
  .ratio() / .set_ratio(f32)                           // editor share, clamped 0.2..0.8
  .rects(bounds: Rect) -> PreviewRects { editor, preview, divider: Option<Rect> }
  .is_stacked(bounds) -> bool                          // SideBySide narrower than 560 px stacks vertically
  .divider_hit(bounds, point) -> bool;  .drag_to(bounds, pointer)
PreviewMode::{Source, Preview, SideBySide}: .shows_editor() .shows_preview() .label() .cycle() .toggle()
```

## MarkdownPreview (the page; one instance serves every Markdown tab)

```rust
MarkdownPreview::new() -> Self
.mount(&mut Ui, parent: Option<WidgetId>, &hex Theme) -> WidgetId   // hidden until set_visible(true)
.unmount(&mut Ui)         .root() -> Option<WidgetId>        .owns(WidgetId) -> bool
.set_visible(&mut Ui, bool)
.apply_theme(&mut Ui, &Theme)                                 // on theme change
.set_zoom(&mut Ui, f32, &Theme)                               // code zoom: page width + text size
.begin_document(&mut Ui, Option<PathBuf>, roots: impl IntoIterator<Item = PathBuf>)  // on tab change
.sync_with(&mut Ui, version: u64, dt: f32, &Theme, text: impl FnOnce() -> String) -> bool
      // every tick; `text` is called only when `version` changed; rebuild at most every 0.15 s;
      // uses the editor's CURRENT UNSAVED text. Returns true when the page was rebuilt.
.set_source(&mut Ui, &str, &Theme)                            // immediate rebuild
.layout(&mut Ui, bounds: Rect, &Theme)                        // on resize (bounds relative to parent when mounted under one)
.handle_action(&mut Ui, WidgetId, &Action, &Theme) -> Option<PreviewEvent>
.follow(&mut Ui, url: &str) -> Option<PreviewEvent>           // same as a click, for command-driven links
.scroll_fraction(&Ui) -> f32 / .set_scroll_fraction(&mut Ui, f32) // side-by-side scroll sync
.scroll_to_anchor(&mut Ui, "heading-slug") -> bool
.scope() -> &PreviewScope;  .source() -> &str
```

Host loop: `for (id, action) in ui.drain_actions() { if md.owns(id) { if let Some(e) = md.handle_action(&mut ui, id, &action, &theme) { ... } } }`.
Folding a `<details>` section is handled inside `handle_action` (it re-lays out itself, returns `None`).

## PicturePreview (a picture tab) and PictureView (the widget)

```rust
PicturePreview::new() -> Self
.mount(&mut Ui, Option<WidgetId>, &Theme) -> WidgetId   .unmount(&mut Ui)   .root()   .has_widget(id)
.open(&mut Ui, &Path) -> Result<PictureSummary, PictureError>   // reads + decodes; explicit user open
.show(&mut Ui, LoadedPicture)   .clear(&mut Ui)   .picture() -> Option<&LoadedPicture>
.set_visible(&mut Ui, bool)   .apply_theme(&mut Ui, &Theme)   .layout(&mut Ui, Rect)
.info_line(&Ui) -> Option<String>        // "{w} × {h}   {zoom}%"
.fit(&mut Ui)  .actual_size(&mut Ui)  .zoom_steps(&mut Ui, i32)
.handle_action(WidgetId, &Action) -> Option<PreviewEvent>
PictureSummary { name, width, height, bytes }.status() -> String     // "{name}, {w} by {h}"
LoadedPicture::open(&Path, max_edge: Option<u32>) / open_in_scope(&Path, &PreviewScope, Option<u32>)
PictureError::{NotAPicture, Outside, TooLarge, Unreadable}
PictureView::view() -> &ImageView        // zoom, pan and turns are horizon_ui::image_view
```

Controls: wheel zooms round the pointer, `+`/`-`, `0` fit, `1` actual size, arrows pan 40 px, drag pans,
double click / smart zoom toggles fit and 1:1, zoom 5 %..3200 %. The corner says the color under the pointer. `PictureView::close_on_escape` (default false)
makes Escape send `Action::Custom(PICTURE_CLOSE)`.

## PreviewScope (path confinement)

```rust
PreviewScope::new() / for_document(path) / .with_roots(iter)
.set_document(Option<PathBuf>) .set_roots(iter) .base_directory() .allows(&Path) -> bool
.resolve_file(&str) -> Option<PathBuf>
.classify_link(&str) -> LinkTarget { Ignored, Anchor, External, File{path,line,column}, NotFound, Blocked{url,reason} }
.resolve_image(&str) -> ImageSource { Local, Remote, Data, Missing, Blocked }
```

A local link or picture resolves only inside the document's own folder or an authorised root (canonical
paths, so `..` and symlinks cannot leave). Remote and `data:` pictures are never fetched or decoded (alt-text
card). Schemes other than http, https, mailto and file are refused.
