//! Contributed extension view host and approved-edit queue on Horizon.UI.
//!
//! Direct Rust translation of `Hex.Dawn/Extensions/DawnScene.ExtensionUI.cs`
//! and `ExtensionUI.cs`, mounting real confined `.hor` layouts via
//! `horizon_ui::layout_script::UiLayout::load_with_resolver`.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use horizon::ui::controls::ListRow;
use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_hidl::Value;
use horizon_input::{InputEvent, Key, MouseButton, Phase};
use horizon_ui::layout_script::UiLayout;
use horizon_ui::widget::{Cursor, EventCtx, Paint, Widget};
use horizon_ui::Ui;

use crate::extensions::manifest::{
    ExtensionError, ExtensionViewContribution, resolve_confined_path,
};
use crate::extensions::runtime::{
    ExtensionEditRequest, ExtensionNotice, ExtensionUiRequest,
};

const HEADER_H: f32 = 30.0;
const ROW_H: f32 = ListRow::HEIGHT;
const PAD: f32 = 8.0;
const LABEL_PX: f32 = 12.0;
const SMALL_PX: f32 = 11.0;

/// One extension edit queued for explicit user/host approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingExtensionEdit {
    pub id: u64,
    pub request: ExtensionEditRequest,
}

/// Caller-owned queue holding extension edits until approved or rejected.
#[derive(Debug, Default)]
pub struct ApprovedEditQueue {
    next_id: u64,
    pending: Vec<PendingExtensionEdit>,
}

impl ApprovedEditQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enqueue(&mut self, request: ExtensionEditRequest) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.push(PendingExtensionEdit { id, request });
        id
    }

    pub fn extend(&mut self, requests: impl IntoIterator<Item = ExtensionEditRequest>) {
        for req in requests {
            self.enqueue(req);
        }
    }

    pub fn pending(&self) -> &[PendingExtensionEdit] {
        &self.pending
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn approve(&mut self, id: u64) -> Option<ExtensionEditRequest> {
        let pos = self.pending.iter().position(|e| e.id == id)?;
        Some(self.pending.remove(pos).request)
    }

    pub fn reject(&mut self, id: u64) -> bool {
        let before = self.pending.len();
        self.pending.retain(|e| e.id != id);
        self.pending.len() < before
    }

    pub fn clear_for_extension(&mut self, extension_id: &str) {
        self.pending.retain(|e| match &e.request {
            ExtensionEditRequest::Select {
                extension_id: owner, ..
            }
            | ExtensionEditRequest::ReplaceText {
                extension_id: owner, ..
            } => !owner.eq_ignore_ascii_case(extension_id),
        });
    }
}

/// Actions emitted by [`ExtensionContributedView`] for caller-owned dispatch.
#[derive(Debug, Clone)]
pub enum ViewHostAction {
    Reload {
        extension_id: String,
        view_id: String,
    },
    Close {
        view_id: String,
    },
    InvokeMenuItem {
        extension_id: String,
        callback: Value,
    },
    SubmitPrompt {
        extension_id: String,
        callback: Value,
        value: String,
    },
    CancelPrompt,
    ApproveEdit(u64),
    RejectEdit(u64),
}

/// Loads a contributed `.hor` layout file strictly confined inside `extension_folder`
/// (including nested `include(...)` calls). Never allows parent-dir or symlink escapes.
pub fn mount_view_layout(
    ui: &mut Ui,
    extension_folder: &Path,
    layout_rel_path: &str,
) -> Result<UiLayout, ExtensionError> {
    let target = resolve_confined_path(extension_folder, layout_rel_path).map_err(|reason| {
        ExtensionError::InvalidManifest {
            path: extension_folder.join(layout_rel_path),
            reason,
        }
    })?;
    let source = fs::read_to_string(&target).map_err(|source| ExtensionError::Io {
        path: target.clone(),
        source,
    })?;
    let folder = extension_folder.to_path_buf();
    let mut resolver = move |rel: &str| -> Result<String, String> {
        let inc = resolve_confined_path(&folder, rel)?;
        fs::read_to_string(&inc).map_err(|e| format!("failed to read '{rel}': {e}"))
    };
    UiLayout::load_with_resolver(
        ui,
        &source,
        target.to_string_lossy().into_owned(),
        Some(&mut resolver),
    )
    .map_err(|reason| ExtensionError::InvalidManifest {
        path: target,
        reason,
    })
}

/// Returns whether a view contribution's `when` rule matches a document
/// (ports C# `DawnScene.ExtensionUI.ViewIsFor`: `.ext1, .ext2` or `#define` key).
pub fn view_matches_document(
    view: &ExtensionViewContribution,
    path: Option<&Path>,
    defines: &[&str],
) -> bool {
    let Some(when) = view.when.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    if when.starts_with('.') {
        let ext = path
            .and_then(Path::extension)
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        if ext.is_empty() {
            return false;
        }
        return when
            .split(',')
            .map(str::trim)
            .any(|candidate| candidate.eq_ignore_ascii_case(&ext));
    }
    defines.iter().any(|d| *d == when)
}

/// Real Horizon.UI widget hosting one contributed extension view along with its
/// notices, interactive menu/prompt requests, and approved-edit controls.
pub struct ExtensionContributedView {
    pub contribution: ExtensionViewContribution,
    pub extension_name: String,
    pub extension_folder: PathBuf,
    mounted_ui: Option<RefCell<Ui>>,
    mount_error: Option<String>,
    notices: Vec<ExtensionNotice>,
    active_ui_request: Option<ExtensionUiRequest>,
    prompt_input: String,
    prompt_focused: bool,
    pending_edits: Vec<PendingExtensionEdit>,
    actions: Vec<ViewHostAction>,
}

impl ExtensionContributedView {
    pub fn new(
        contribution: ExtensionViewContribution,
        extension_name: impl Into<String>,
        extension_folder: impl Into<PathBuf>,
    ) -> Self {
        Self {
            contribution,
            extension_name: extension_name.into(),
            extension_folder: extension_folder.into(),
            mounted_ui: None,
            mount_error: None,
            notices: Vec::new(),
            active_ui_request: None,
            prompt_input: String::new(),
            prompt_focused: false,
            pending_edits: Vec::new(),
            actions: Vec::new(),
        }
    }

    /// Loads the view's confined `.hor` layout into an embedded Horizon [`Ui`].
    pub fn load_layout(&mut self) -> Result<(), ExtensionError> {
        let mut ui = Ui::new();
        match mount_view_layout(&mut ui, &self.extension_folder, &self.contribution.layout) {
            Ok(_) => {
                self.mounted_ui = Some(RefCell::new(ui));
                self.mount_error = None;
                Ok(())
            }
            Err(err) => {
                self.mounted_ui = None;
                self.mount_error = Some(err.to_string());
                Err(err)
            }
        }
    }

    pub fn mount_error(&self) -> Option<&str> {
        self.mount_error.as_deref()
    }

    pub fn set_notices(&mut self, notices: Vec<ExtensionNotice>) {
        self.notices = notices;
    }

    pub fn push_ui_request(&mut self, req: ExtensionUiRequest) {
        if let ExtensionUiRequest::Prompt { value, .. } = &req {
            self.prompt_input = value.clone();
            self.prompt_focused = true;
        }
        self.active_ui_request = Some(req);
    }

    pub fn has_active_ui_request(&self) -> bool {
        self.active_ui_request.is_some()
    }

    pub fn clear_ui_request(&mut self) {
        self.active_ui_request = None;
        self.prompt_focused = false;
    }

    pub fn set_pending_edits(&mut self, edits: Vec<PendingExtensionEdit>) {
        self.pending_edits = edits;
    }

    /// Whether [`take_actions`](Self::take_actions) has something to give. Asked first, as a mutable borrow builds the view again.
    pub fn has_actions(&self) -> bool {
        !self.actions.is_empty()
    }

    pub fn take_actions(&mut self) -> Vec<ViewHostAction> {
        std::mem::take(&mut self.actions)
    }

    fn header_buttons(bounds: Rect) -> (Rect, Rect) {
        let close = Rect::new(bounds.right() - PAD - 52.0, bounds.y + 4.0, 52.0, HEADER_H - 8.0);
        let reload = Rect::new(close.x - 6.0 - 58.0, bounds.y + 4.0, 58.0, HEADER_H - 8.0);
        (reload, close)
    }
}

impl Widget for ExtensionContributedView {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(240.0), available.y.max(120.0))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.prompt_focused
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let (reload, close) = Self::header_buttons(bounds);
        if reload.contains(point) || close.contains(point) {
            return Some(Cursor::Pointer);
        }
        None
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        ctx.canvas.fill_rect(b, ctx.theme.background);

        let header = Rect::new(b.x, b.y, b.width, HEADER_H);
        ctx.canvas.fill_rect(header, ctx.theme.elevated);
        ctx.canvas.fill_rect(
            Rect::new(b.x, header.bottom() - 1.0, b.width, 1.0),
            ctx.theme.border,
        );
        let heading = format!("{}  ·  {}", self.contribution.title, self.extension_name);
        ctx.canvas.text(
            ctx.font,
            &heading,
            Vec2::new(header.x + PAD, header.y + 7.0),
            LABEL_PX,
            ctx.theme.text,
        );

        let (reload, close) = Self::header_buttons(b);
        for (rect, label) in [(reload, "Reload"), (close, "Close")] {
            ctx.canvas.fill_rect(rect, ctx.theme.surface);
            ctx.canvas.stroke_rect(rect, 3.0, 1.0, ctx.theme.border);
            let m = ctx.font.measure(label, SMALL_PX);
            ctx.canvas.text(
                ctx.font,
                label,
                Vec2::new(rect.x + (rect.width - m.x) * 0.5, rect.y + (rect.height - m.y) * 0.5),
                SMALL_PX,
                ctx.theme.text,
            );
        }

        let mut y = header.bottom() + PAD;
        let x = b.x + PAD;
        let w = (b.width - PAD * 2.0).max(80.0);

        if let Some(err) = &self.mount_error {
            ctx.canvas.text(
                ctx.font,
                &format!("Layout error: {err}"),
                Vec2::new(x, y),
                SMALL_PX,
                ctx.theme.danger,
            );
            y += ROW_H;
        }

        // Notices
        for notice in self.notices.iter().rev().take(3) {
            let (text, color) = match notice {
                ExtensionNotice::TitleNote { text, .. } => (text.as_str(), ctx.theme.muted),
                ExtensionNotice::Say { text, .. } => (text.as_str(), ctx.theme.text),
                ExtensionNotice::Notify { text, is_error, .. } => (
                    text.as_str(),
                    if *is_error {
                        ctx.theme.danger
                    } else {
                        ctx.theme.accent
                    },
                ),
            };
            ctx.canvas.text(ctx.font, text, Vec2::new(x, y), SMALL_PX, color);
            y += 18.0;
        }

        // Embedded real Horizon layout if loaded
        if let Some(ui_cell) = &self.mounted_ui {
            let body = Rect::new(b.x, y, b.width, (b.bottom() - y).max(0.0));
            ctx.canvas.clipped(body, |canvas| {
                ui_cell.borrow_mut().draw(canvas, ctx.scale);
            });
        }

        // Active menu/prompt overlay
        if let Some(req) = &self.active_ui_request {
            let card_y = (b.bottom() - 150.0).max(y);
            let card = Rect::new(x, card_y, w, (b.bottom() - card_y - PAD).max(60.0));
            ctx.canvas.fill_rect(card, ctx.theme.elevated);
            ctx.canvas.stroke_rect(card, 4.0, 1.0, ctx.theme.accent);
            match req {
                ExtensionUiRequest::Menu { items, .. } => {
                    let mut iy = card.y + 6.0;
                    for item in items.iter().take(5) {
                        ctx.canvas.text(
                            ctx.font,
                            &item.label,
                            Vec2::new(card.x + 8.0, iy),
                            SMALL_PX,
                            ctx.theme.text,
                        );
                        iy += ROW_H;
                    }
                }
                ExtensionUiRequest::Prompt {
                    title,
                    text,
                    button,
                    ..
                } => {
                    ctx.canvas.text(ctx.font, title, Vec2::new(card.x + 8.0, card.y + 6.0), LABEL_PX, ctx.theme.text);
                    ctx.canvas.text(ctx.font, text, Vec2::new(card.x + 8.0, card.y + 24.0), SMALL_PX, ctx.theme.muted);
                    let input_rect = Rect::new(card.x + 8.0, card.y + 44.0, (card.width - 16.0).max(40.0), 24.0);
                    ctx.canvas.fill_rect(input_rect, ctx.theme.surface);
                    ctx.canvas.stroke_rect(input_rect, 3.0, 1.0, ctx.theme.accent);
                    ctx.canvas.text(ctx.font, &self.prompt_input, Vec2::new(input_rect.x + 6.0, input_rect.y + 5.0), SMALL_PX, ctx.theme.text);
                    let ok_rect = Rect::new(card.right() - 8.0 - 72.0, card.bottom() - 28.0, 72.0, 22.0);
                    ctx.canvas.fill_rect(ok_rect, ctx.theme.accent);
                    ctx.canvas.text(ctx.font, button, Vec2::new(ok_rect.x + 12.0, ok_rect.y + 4.0), SMALL_PX, ctx.theme.on_accent);
                }
            }
        }

        // Pending approved edits indicator
        if !self.pending_edits.is_empty() {
            let bar = Rect::new(x, b.bottom() - 28.0, w, 22.0);
            ctx.canvas.fill_rect(bar, ctx.theme.surface);
            ctx.canvas.stroke_rect(bar, 3.0, 1.0, ctx.theme.border);
            let label = format!("{} to approve", crate::words::counted(self.pending_edits.len(), "edit"));
            ctx.canvas.text(ctx.font, &label, Vec2::new(bar.x + 8.0, bar.y + 4.0), SMALL_PX, ctx.theme.text);
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &horizon_input::Event) {
        let b = ctx.bounds;
        let (reload, close) = Self::header_buttons(b);
        match &event.event {
            InputEvent::Pointer(ptr) if ptr.button == MouseButton::Left && ptr.phase == Phase::Down => {
                let pos = ptr.position;
                if reload.contains(pos) {
                    self.actions.push(ViewHostAction::Reload {
                        extension_id: self.contribution.extension_id.clone(),
                        view_id: self.contribution.id.clone(),
                    });
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                if close.contains(pos) {
                    self.actions.push(ViewHostAction::Close {
                        view_id: self.contribution.id.clone(),
                    });
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                if let Some(req) = self.active_ui_request.clone() {
                    let x = b.x + PAD;
                    let w = (b.width - PAD * 2.0).max(80.0);
                    let card_y = (b.bottom() - 150.0).max(b.y + HEADER_H + PAD);
                    let card = Rect::new(x, card_y, w, (b.bottom() - card_y - PAD).max(60.0));
                    match req {
                        ExtensionUiRequest::Menu { extension_id, items } => {
                            let mut iy = card.y + 6.0;
                            for item in items.into_iter().take(5) {
                                let row = Rect::new(card.x + 4.0, iy - 2.0, card.width - 8.0, ROW_H);
                                if row.contains(pos) {
                                    if let Some(cb) = item.callback {
                                        self.actions.push(ViewHostAction::InvokeMenuItem {
                                            extension_id,
                                            callback: cb,
                                        });
                                    }
                                    self.active_ui_request = None;
                                    ctx.consume();
                                    ctx.redraw();
                                    return;
                                }
                                iy += ROW_H;
                            }
                        }
                        ExtensionUiRequest::Prompt {
                            extension_id,
                            callback,
                            ..
                        } => {
                            let ok_rect = Rect::new(card.right() - 8.0 - 72.0, card.bottom() - 28.0, 72.0, 22.0);
                            if ok_rect.contains(pos) {
                                if let Some(cb) = callback {
                                    self.actions.push(ViewHostAction::SubmitPrompt {
                                        extension_id,
                                        callback: cb,
                                        value: self.prompt_input.clone(),
                                    });
                                }
                                self.clear_ui_request();
                                ctx.consume();
                                ctx.redraw();
                                return;
                            }
                        }
                    }
                }
            }
            InputEvent::Text(text) if self.prompt_focused => {
                self.prompt_input.push_str(text);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key {
                key: Key::Backspace,
                down: true,
                ..
            } if self.prompt_focused => {
                self.prompt_input.pop();
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key {
                key: Key::Enter,
                down: true,
                ..
            } if self.prompt_focused => {
                if let Some(ExtensionUiRequest::Prompt {
                    extension_id,
                    callback: Some(cb),
                    ..
                }) = self.active_ui_request.clone()
                {
                    self.actions.push(ViewHostAction::SubmitPrompt {
                        extension_id,
                        callback: cb,
                        value: self.prompt_input.clone(),
                    });
                }
                self.clear_ui_request();
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key {
                key: Key::Escape,
                down: true,
                ..
            } if self.active_ui_request.is_some() => {
                self.clear_ui_request();
                self.actions.push(ViewHostAction::CancelPrompt);
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}
