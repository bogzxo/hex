//! Real Horizon.UI Extensions Manager widget (`ExtensionsManagerView`).
//!
//! Direct Rust translation of `Hex.Dawn/Extensions/DawnScene.ExtensionsWindow.cs`:
//! list with filter tabs and live search, enabled/active/error badges,
//! enable/disable toggle, workspace-trust / opt-in activation gate, details pane,
//! settings schema controls, contributed commands & views, and edit-approval queue.

use std::path::PathBuf;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_hidl::Value;
use horizon_input::{InputEvent, Key, MouseButton, Phase};
use horizon_ui::theme::{READABLE_CONTRAST, composite, ensure_contrast};
use horizon_ui::widget::{Cursor, EventCtx, Paint, Widget};

use crate::extensions::Extensions;
use crate::extensions::manifest::{
    CURRENT_HOST_ABI, ExtensionCommandInfo, ExtensionManifestFormat, ExtensionSetting,
    ExtensionSettingKind, ExtensionSource, ExtensionViewContribution,
};
use crate::extensions::runtime::{ExtensionEditRequest, ExtensionNotice};
use crate::extensions::view_host::PendingExtensionEdit;

const HEADER_H: f32 = 38.0;
const FILTER_H: f32 = 28.0;
const SEARCH_H: f32 = 28.0;
const CARD_H: f32 = 72.0;
const CARD_GAP: f32 = 8.0;
const ROW_H: f32 = 28.0;
const PAD: f32 = 16.0;
/// Room inside a card between its border and its text.
const CARD_PAD: f32 = 14.0;
const LABEL_PX: f32 = 12.5;
const SMALL_PX: f32 = 11.0;

/// Filter tabs shown above the installed extensions list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ExtensionFilter {
    #[default]
    All,
    Enabled,
    Disabled,
    Errors,
    BuiltIn,
    User,
}

impl ExtensionFilter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Enabled,
        Self::Disabled,
        Self::Errors,
        Self::BuiltIn,
        Self::User,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Enabled => "On",
            Self::Disabled => "Off",
            Self::Errors => "Errors",
            Self::BuiltIn => "Built-in",
            Self::User => "User",
        }
    }
}

/// Read-only snapshot of one extension shown in [`ExtensionsManagerView`].
#[derive(Debug, Clone)]
pub struct ExtensionCardSnapshot {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub author: String,
    pub folder: PathBuf,
    pub source: ExtensionSource,
    pub format: ExtensionManifestFormat,
    pub enabled: bool,
    pub active: bool,
    pub failed: Option<String>,
    pub abi_compatible: bool,
    pub host_abi: Option<String>,
    pub settings: Vec<ExtensionSetting>,
    pub setting_values: Vec<(String, Value)>,
    pub commands: Vec<ExtensionCommandInfo>,
    pub views: Vec<ExtensionViewContribution>,
}

impl ExtensionCardSnapshot {
    fn matches_filter(&self, filter: ExtensionFilter) -> bool {
        match filter {
            ExtensionFilter::All => true,
            ExtensionFilter::Enabled => self.enabled,
            ExtensionFilter::Disabled => !self.enabled,
            ExtensionFilter::Errors => self.failed.is_some() || !self.abi_compatible,
            ExtensionFilter::BuiltIn => self.source == ExtensionSource::BuiltIn,
            ExtensionFilter::User => self.source == ExtensionSource::User,
        }
    }

    fn matches_query(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let q = query.to_ascii_lowercase();
        self.name.to_ascii_lowercase().contains(&q)
            || self.id.to_ascii_lowercase().contains(&q)
            || self.description.to_ascii_lowercase().contains(&q)
            || self.author.to_ascii_lowercase().contains(&q)
    }

    fn status_text(&self, workspace_trusted: bool) -> &'static str {
        if self.failed.is_some() {
            "Failed"
        } else if !self.abi_compatible {
            "ABI Mismatch"
        } else if !self.enabled {
            "Disabled"
        } else if self.source == ExtensionSource::User && !workspace_trusted {
            "Trust Required"
        } else if self.active {
            "Active"
        } else {
            "Enabled"
        }
    }

    fn value_for(&self, setting: &ExtensionSetting) -> Value {
        self.setting_values
            .iter()
            .find(|(k, _)| k == &setting.key)
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| setting.default.clone())
    }
}

/// Actions emitted by [`ExtensionsManagerView`] for caller-owned dispatch.
#[derive(Debug, Clone, PartialEq)]
pub enum ManagerAction {
    SetEnabled {
        extension_id: String,
        enabled: bool,
    },
    Activate {
        extension_id: String,
    },
    Deactivate {
        extension_id: String,
    },
    TrustAndActivate {
        extension_id: String,
    },
    SetWorkspaceTrusted(bool),
    SetSetting {
        extension_id: String,
        key: String,
        value: Value,
    },
    RunCommand {
        extension_id: String,
        command: String,
    },
    OpenView {
        extension_id: String,
        view_id: String,
    },
    ApproveEdit(u64),
    RejectEdit(u64),
    DismissNotice(usize),
}

/// Real Horizon.UI widget rendering Hex's extensions manager, details, settings,
/// commands, contributed views, and pending notices / edit approvals.
pub struct ExtensionsManagerView {
    cards: Vec<ExtensionCardSnapshot>,
    notices: Vec<ExtensionNotice>,
    pending_edits: Vec<PendingExtensionEdit>,
    workspace_trusted: bool,
    filter: ExtensionFilter,
    query: String,
    search_focused: bool,
    selected_id: Option<String>,
    list_scroll: f32,
    detail_scroll: f32,
    list_ease: horizon_ui::motion::ScrollEase,
    detail_ease: horizon_ui::motion::ScrollEase,
    actions: Vec<ManagerAction>,
}

impl Default for ExtensionsManagerView {
    fn default() -> Self {
        Self::new()
    }
}

impl ExtensionsManagerView {
    pub fn new() -> Self {
        Self {
            cards: Vec::new(),
            notices: Vec::new(),
            pending_edits: Vec::new(),
            workspace_trusted: false,
            filter: ExtensionFilter::All,
            query: String::new(),
            search_focused: false,
            selected_id: None,
            list_scroll: 0.0,
            detail_scroll: 0.0,
            list_ease: horizon_ui::motion::ScrollEase::new(),
            detail_ease: horizon_ui::motion::ScrollEase::new(),
            actions: Vec::new(),
        }
    }

    /// Builds a manager widget populated from the current [`Extensions`] registry snapshot.
    pub fn from_registry(registry: &Extensions) -> Self {
        let mut view = Self::new();
        view.sync_from(registry);
        view
    }

    /// Refreshes card snapshots, trust state, and notices from `registry`.
    pub fn sync_from(&mut self, registry: &Extensions) {
        self.workspace_trusted = registry.workspace_trusted();
        self.cards = registry
            .list()
            .iter()
            .map(|rec| {
                let m = &rec.manifest;
                let (abi_compatible, host_abi) = match &m.module {
                    Some(data) => (
                        data.is_host_abi_compatible(CURRENT_HOST_ABI),
                        Some(data.host_abi.clone()),
                    ),
                    None => (true, None),
                };
                let setting_values = m
                    .settings
                    .iter()
                    .filter_map(|s| {
                        registry
                            .setting_value(&m.id, &s.key)
                            .map(|v| (s.key.clone(), v))
                    })
                    .collect();
                ExtensionCardSnapshot {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    description: m.description.clone(),
                    version: m.version.clone(),
                    author: m.author.clone(),
                    folder: m.folder.clone(),
                    source: m.source,
                    format: m.format,
                    enabled: rec.enabled,
                    active: rec.is_active(),
                    failed: rec.failed.clone(),
                    abi_compatible,
                    host_abi,
                    settings: m.settings.clone(),
                    setting_values,
                    commands: rec.commands(),
                    views: rec.views(),
                }
            })
            .collect();

        if self
            .selected_id
            .as_deref()
            .is_none_or(|id| !self.cards.iter().any(|c| c.id == id))
        {
            self.selected_id = self.cards.first().map(|c| c.id.clone());
        }
    }

    pub fn set_notices(&mut self, notices: Vec<ExtensionNotice>) {
        self.notices = notices;
    }

    pub fn set_pending_edits(&mut self, edits: Vec<PendingExtensionEdit>) {
        self.pending_edits = edits;
    }

    pub fn filter(&self) -> ExtensionFilter {
        self.filter
    }

    pub fn set_filter(&mut self, filter: ExtensionFilter) {
        self.filter = filter;
        self.list_scroll = 0.0;
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.list_scroll = 0.0;
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.selected_id.as_deref()
    }

    pub fn select(&mut self, id: impl Into<String>) {
        self.selected_id = Some(id.into());
        self.detail_scroll = 0.0;
    }

    pub fn take_actions(&mut self) -> Vec<ManagerAction> {
        std::mem::take(&mut self.actions)
    }

    fn visible_cards(&self) -> Vec<&ExtensionCardSnapshot> {
        self.cards
            .iter()
            .filter(|c| c.matches_filter(self.filter) && c.matches_query(&self.query))
            .collect()
    }

    fn layout_parts(bounds: Rect) -> ManagerLayout {
        let header = Rect::new(bounds.x, bounds.y, bounds.width, HEADER_H);
        let filter_row = Rect::new(bounds.x, header.bottom(), bounds.width, FILTER_H);
        let search_row = Rect::new(bounds.x, filter_row.bottom(), bounds.width, SEARCH_H);
        let body_y = search_row.bottom();
        let body_h = (bounds.height - (body_y - bounds.y)).max(0.0);

        let split = bounds.width >= 560.0;
        let (list, details) = if split {
            let list_w = (bounds.width * 0.44).clamp(220.0, 380.0);
            (
                Rect::new(bounds.x, body_y, list_w, body_h),
                Rect::new(
                    bounds.x + list_w + 1.0,
                    body_y,
                    (bounds.width - list_w - 1.0).max(0.0),
                    body_h,
                ),
            )
        } else {
            let list_h = (body_h * 0.48).max(80.0);
            (
                Rect::new(bounds.x, body_y, bounds.width, list_h),
                Rect::new(
                    bounds.x,
                    body_y + list_h + 1.0,
                    bounds.width,
                    (body_h - list_h - 1.0).max(0.0),
                ),
            )
        };
        ManagerLayout {
            header,
            filter_row,
            search_row,
            list,
            details,
            split_horizontal: split,
        }
    }

    fn trust_button_rect(header: Rect) -> Rect {
        Rect::new(
            header.right() - PAD - 156.0,
            header.y + 6.0,
            156.0,
            HEADER_H - 12.0,
        )
    }

    fn filter_rect(filter_row: Rect, index: usize) -> Rect {
        let count = ExtensionFilter::ALL.len() as f32;
        let w = (filter_row.width - PAD * 2.0) / count;
        Rect::new(
            filter_row.x + PAD + w * index as f32,
            filter_row.y + 3.0,
            (w - 3.0).max(24.0),
            FILTER_H - 6.0,
        )
    }

    fn handle_details_click(&mut self, details: Rect, pos: Vec2) -> bool {
        let Some(selected_id) = self.selected_id.clone() else {
            return false;
        };
        let Some(card) = self.cards.iter().find(|c| c.id == selected_id).cloned() else {
            return false;
        };

        let mut y = details.y + PAD - self.detail_scroll;
        y += 22.0 + 18.0; // title + subtitle
        if !card.description.is_empty() {
            y += 22.0;
        }
        if card.failed.is_some() {
            y += 24.0;
        }
        if !card.abi_compatible {
            y += 22.0;
        }

        // Action row: Enable/Disable + Activate/Trust
        let action_y = y;
        let toggle_rect = Rect::new(details.x + PAD, action_y, 88.0, 24.0);
        if toggle_rect.contains(pos) {
            self.actions.push(ManagerAction::SetEnabled {
                extension_id: card.id,
                enabled: !card.enabled,
            });
            return true;
        }
        let act_rect = Rect::new(toggle_rect.right() + 8.0, action_y, 128.0, 24.0);
        if act_rect.contains(pos) {
            if card.source == ExtensionSource::User && !self.workspace_trusted {
                self.actions.push(ManagerAction::TrustAndActivate {
                    extension_id: card.id,
                });
            } else if card.active {
                self.actions.push(ManagerAction::Deactivate {
                    extension_id: card.id,
                });
            } else if card.enabled && card.format != ExtensionManifestFormat::ModuleJson {
                self.actions.push(ManagerAction::Activate {
                    extension_id: card.id,
                });
            }
            return true;
        }
        y += 34.0;

        // Settings rows
        if !card.settings.is_empty() {
            y += 20.0;
            for setting in &card.settings {
                let row_rect = Rect::new(
                    details.x + PAD,
                    y,
                    (details.width - PAD * 2.0).max(60.0),
                    ROW_H,
                );
                if row_rect.contains(pos) {
                    let current = card.value_for(setting);
                    match setting.kind {
                        ExtensionSettingKind::Flag => {
                            let next = !current.as_bool().unwrap_or(false);
                            self.actions.push(ManagerAction::SetSetting {
                                extension_id: card.id.clone(),
                                key: setting.key.clone(),
                                value: Value::Bool(next),
                            });
                            return true;
                        }
                        ExtensionSettingKind::Number => {
                            let cur = current.as_f64().unwrap_or(setting.least);
                            let step = if setting.step > 0.0 {
                                setting.step
                            } else {
                                1.0
                            };
                            let minus = Rect::new(
                                row_rect.right() - 62.0,
                                row_rect.y + 3.0,
                                26.0,
                                ROW_H - 6.0,
                            );
                            let plus = Rect::new(
                                row_rect.right() - 30.0,
                                row_rect.y + 3.0,
                                26.0,
                                ROW_H - 6.0,
                            );
                            if minus.contains(pos) || plus.contains(pos) {
                                let raw = if plus.contains(pos) {
                                    cur + step
                                } else {
                                    cur - step
                                };
                                let next = setting
                                    .fitted(&Value::Number(raw))
                                    .unwrap_or(Value::Number(raw));
                                self.actions.push(ManagerAction::SetSetting {
                                    extension_id: card.id.clone(),
                                    key: setting.key.clone(),
                                    value: next,
                                });
                                return true;
                            }
                        }
                        ExtensionSettingKind::Choice => {
                            if !setting.choices.is_empty() {
                                let cur = current.as_str().unwrap_or("");
                                let idx = setting
                                    .choices
                                    .iter()
                                    .position(|c| c == cur)
                                    .map(|i| (i + 1) % setting.choices.len())
                                    .unwrap_or(0);
                                self.actions.push(ManagerAction::SetSetting {
                                    extension_id: card.id.clone(),
                                    key: setting.key.clone(),
                                    value: Value::String(setting.choices[idx].clone()),
                                });
                                return true;
                            }
                        }
                        ExtensionSettingKind::Text | ExtensionSettingKind::Path => {}
                    }
                }
                y += ROW_H + 2.0;
            }
            y += 6.0;
        }

        // Commands
        if !card.commands.is_empty() {
            y += 20.0;
            for cmd in &card.commands {
                let run_rect = Rect::new(details.right() - PAD - 52.0, y + 2.0, 52.0, 20.0);
                if run_rect.contains(pos) {
                    self.actions.push(ManagerAction::RunCommand {
                        extension_id: card.id.clone(),
                        command: cmd.name.clone(),
                    });
                    return true;
                }
                y += 24.0;
            }
            y += 6.0;
        }

        // Views
        if !card.views.is_empty() {
            y += 20.0;
            for view in &card.views {
                let open_rect = Rect::new(details.right() - PAD - 60.0, y + 2.0, 60.0, 20.0);
                if open_rect.contains(pos) {
                    self.actions.push(ManagerAction::OpenView {
                        extension_id: card.id.clone(),
                        view_id: view.id.clone(),
                    });
                    return true;
                }
                y += 24.0;
            }
            y += 6.0;
        }

        // Pending edit approvals
        if !self.pending_edits.is_empty() {
            y += 20.0;
            for edit in &self.pending_edits {
                let reject_rect = Rect::new(details.right() - PAD - 56.0, y + 2.0, 56.0, 20.0);
                let approve_rect = Rect::new(reject_rect.x - 62.0, y + 2.0, 58.0, 20.0);
                if approve_rect.contains(pos) {
                    self.actions.push(ManagerAction::ApproveEdit(edit.id));
                    return true;
                }
                if reject_rect.contains(pos) {
                    self.actions.push(ManagerAction::RejectEdit(edit.id));
                    return true;
                }
                y += 24.0;
            }
        }

        false
    }
}

struct ManagerLayout {
    header: Rect,
    filter_row: Rect,
    search_row: Rect,
    list: Rect,
    details: Rect,
    split_horizontal: bool,
}

impl Widget for ExtensionsManagerView {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(260.0), available.y.max(220.0))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.search_focused
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let lay = Self::layout_parts(bounds);
        if lay.search_row.contains(point) {
            return Some(Cursor::Text);
        }
        if Self::trust_button_rect(lay.header).contains(point)
            || lay.filter_row.contains(point)
            || lay.list.contains(point)
        {
            return Some(Cursor::Pointer);
        }
        None
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let lay = Self::layout_parts(b);
        ctx.canvas.fill_rect(b, ctx.theme.background);

        // Header
        ctx.canvas.fill_rect(lay.header, ctx.theme.elevated);
        ctx.canvas.fill_rect(
            Rect::new(b.x, lay.header.bottom() - 1.0, b.width, 1.0),
            ctx.theme.border,
        );
        let enabled_count = self.cards.iter().filter(|c| c.enabled).count();
        let active_count = self.cards.iter().filter(|c| c.active).count();
        let title = format!(
            "Extensions ({}/{}, {} active)",
            enabled_count,
            self.cards.len(),
            active_count
        );
        ctx.canvas.text(
            &ctx.font.semibold(),
            &title,
            Vec2::new(
                lay.header.x + PAD,
                (lay.header.y + (lay.header.height - ctx.font.line_height(13.5)) * 0.5).round(),
            ),
            13.5,
            ctx.theme.text,
        );

        let trust_rect = Self::trust_button_rect(lay.header);
        let trust_bg = if self.workspace_trusted {
            ctx.theme.success.with_alpha(0.22)
        } else {
            ctx.theme.surface
        };
        let trust_label = if self.workspace_trusted {
            "Trusted"
        } else {
            "Trust User Extensions"
        };
        ctx.canvas.rounded_rect(trust_rect, 6.0, trust_bg);
        ctx.canvas
            .stroke_rect(trust_rect, 6.0, 1.0, ctx.theme.border);
        let tm = ctx.font.measure(trust_label, SMALL_PX);
        ctx.canvas.text(
            ctx.font,
            trust_label,
            Vec2::new(
                trust_rect.x + (trust_rect.width - tm.x) * 0.5,
                trust_rect.y + (trust_rect.height - tm.y) * 0.5,
            ),
            SMALL_PX,
            ctx.theme.text,
        );

        // Filter pill tabs (compact rounded 6px pills with 6px gap)
        let pill_gap = 6.0;
        let pill_h = 26.0;
        let mut pill_x = lay.filter_row.x + PAD;
        let pill_y = lay.filter_row.y + (lay.filter_row.height - pill_h) * 0.5;
        for filter in ExtensionFilter::ALL.iter() {
            let label = filter.label();
            let active = *filter == self.filter;
            let pill_font = if active {
                ctx.font.semibold()
            } else {
                ctx.font.clone()
            };
            let lm = pill_font.measure(label, 12.0);
            let pill_w = (lm.x + 22.0).max(46.0);
            let r = Rect::new(pill_x.round(), pill_y.round(), pill_w.round(), pill_h);
            if active {
                ctx.canvas
                    .rounded_rect(r, 6.0, ctx.theme.accent.with_alpha(0.18));
                ctx.canvas
                    .stroke_rect(r, 6.0, 1.0, ctx.theme.accent.with_alpha(0.55));
            } else {
                ctx.canvas
                    .rounded_rect(r, 6.0, ctx.theme.text.with_alpha(0.03));
                ctx.canvas
                    .stroke_rect(r, 6.0, 1.0, ctx.theme.border.with_alpha(0.55));
            }
            let fg = if active {
                ctx.theme.text
            } else {
                ctx.theme.muted
            };
            ctx.canvas.text(
                &pill_font,
                label,
                Vec2::new(
                    (r.x + (r.width - lm.x) * 0.5).round(),
                    (r.y + (r.height - pill_font.line_height(12.0)) * 0.5).round(),
                ),
                12.0,
                fg,
            );
            pill_x += pill_w + pill_gap;
        }

        // Search box
        let search_box = Rect::new(
            lay.search_row.x + PAD,
            lay.search_row.y + 3.0,
            (lay.search_row.width - PAD * 2.0).max(40.0),
            SEARCH_H - 6.0,
        );
        ctx.canvas.rounded_rect(search_box, 6.0, ctx.theme.surface);
        ctx.canvas.stroke_rect(
            search_box,
            6.0,
            1.0,
            if self.search_focused {
                ctx.theme.accent
            } else {
                ctx.theme.border
            },
        );
        let search_text = if self.query.is_empty() {
            "Filter extensions..."
        } else {
            &self.query
        };
        let search_color = if self.query.is_empty() {
            ctx.theme.muted
        } else {
            ctx.theme.text
        };
        ctx.canvas.text(
            ctx.font,
            search_text,
            Vec2::new(
                (search_box.x + 10.0).round(),
                (search_box.y + (search_box.height - ctx.font.line_height(SMALL_PX)) * 0.5).round(),
            ),
            SMALL_PX,
            search_color,
        );

        // Divider between list & details
        if lay.split_horizontal {
            ctx.canvas.fill_rect(
                Rect::new(lay.list.right(), lay.list.y, 1.0, lay.list.height),
                ctx.theme.border,
            );
        } else {
            ctx.canvas.fill_rect(
                Rect::new(lay.list.x, lay.list.bottom(), lay.list.width, 1.0),
                ctx.theme.border,
            );
        }

        // Card list
        let visible = self.visible_cards();
        ctx.canvas.clipped(lay.list, |canvas| {
            if visible.is_empty() {
                canvas.text(
                    ctx.font,
                    "No matching extensions",
                    Vec2::new(lay.list.x + PAD, lay.list.y + PAD),
                    LABEL_PX,
                    ctx.theme.muted,
                );
                return;
            }
            let mut y = lay.list.y + PAD - self.list_scroll;
            for card in &visible {
                let rect = Rect::new(
                    lay.list.x + PAD,
                    y,
                    (lay.list.width - PAD * 2.0).max(80.0),
                    CARD_H,
                );
                if rect.bottom() >= lay.list.y && rect.y <= lay.list.bottom() {
                    let selected = self.selected_id.as_deref() == Some(card.id.as_str());
                    canvas.rounded_rect(
                        rect,
                        6.0,
                        if selected {
                            ctx.theme.selection
                        } else {
                            ctx.theme.surface
                        },
                    );
                    canvas.stroke_rect(
                        rect,
                        6.0,
                        1.0,
                        if selected {
                            ctx.theme.accent
                        } else {
                            ctx.theme.border
                        },
                    );
                    // Muted text and status colours are made for a plain card. On the selection's
                    // tint the quiet text is the plain text, and a status colour is lifted to AA.
                    let quiet = if selected {
                        ctx.theme.text
                    } else {
                        ctx.theme.muted
                    };
                    let on_card = |color: Color| {
                        if selected {
                            let ground = composite(ctx.theme.selection, ctx.theme.surface);
                            ensure_contrast(color, ground, READABLE_CONTRAST)
                        } else {
                            color
                        }
                    };
                    let max_text_w = (rect.width - CARD_PAD - 62.0).max(40.0);
                    let raw_title = if card.version.is_empty() {
                        card.name.clone()
                    } else {
                        format!("{}  v{}", card.name, card.version)
                    };
                    let title_font = ctx.font.semibold();
                    let title = trim_to_width(&title_font, &raw_title, 13.0, max_text_w);
                    canvas.text(
                        &title_font,
                        &title,
                        Vec2::new((rect.x + CARD_PAD).round(), (rect.y + 10.0).round()),
                        13.0,
                        ctx.theme.text,
                    );
                    if !card.description.is_empty() {
                        let desc = trim_to_width(ctx.font, &card.description, 12.0, max_text_w);
                        canvas.text(
                            ctx.font,
                            &desc,
                            Vec2::new((rect.x + CARD_PAD).round(), (rect.y + 31.0).round()),
                            12.0,
                            quiet,
                        );
                    }
                    let status = card.status_text(self.workspace_trusted);
                    let status_color = if card.failed.is_some() || !card.abi_compatible {
                        on_card(ctx.theme.danger)
                    } else if card.active {
                        on_card(ctx.theme.success)
                    } else {
                        quiet
                    };
                    let origin = match card.source {
                        ExtensionSource::BuiltIn => "Built-in",
                        ExtensionSource::User => "User",
                    };
                    canvas.text(
                        ctx.font,
                        &format!("{status} · {origin}"),
                        Vec2::new(rect.x + CARD_PAD, rect.y + 51.0),
                        SMALL_PX,
                        status_color,
                    );
                    // Sleek 34×18 rounded pill toggle switch matching C# Settings / Extensions
                    let toggle_rect = Rect::new(
                        (rect.right() - CARD_PAD - 34.0).round(),
                        (rect.y + 12.0).round(),
                        34.0,
                        18.0,
                    );
                    let track_col = if card.enabled {
                        ctx.theme.accent
                    } else {
                        ctx.theme.border
                    };
                    canvas.rounded_rect(toggle_rect, 9.0, track_col);
                    let knob_x = if card.enabled {
                        toggle_rect.x + toggle_rect.width - 16.0
                    } else {
                        toggle_rect.x + 2.0
                    };
                    canvas.rounded_rect(
                        Rect::new(knob_x.round(), (toggle_rect.y + 2.0).round(), 14.0, 14.0),
                        7.0,
                        if card.enabled {
                            ctx.theme.on_accent
                        } else {
                            ctx.theme.text
                        },
                    );
                }
                y += CARD_H + CARD_GAP;
            }
        });

        // Details pane
        ctx.canvas.clipped(lay.details, |canvas| {
            let Some(card) = self
                .selected_id
                .as_deref()
                .and_then(|id| self.cards.iter().find(|c| c.id == id))
            else {
                canvas.text(
                    ctx.font,
                    "Select an extension to view details",
                    Vec2::new(lay.details.x + PAD, lay.details.y + PAD),
                    LABEL_PX,
                    ctx.theme.muted,
                );
                return;
            };

            let mut y = lay.details.y + PAD - self.detail_scroll;
            let x = lay.details.x + PAD;
            let w = (lay.details.width - PAD * 2.0).max(80.0);

            canvas.text(
                &ctx.font.semibold(),
                &card.name,
                Vec2::new(x, y),
                15.0,
                ctx.theme.text,
            );
            y += 22.0;

            let format_label = match card.format {
                ExtensionManifestFormat::Project => "project.hor",
                ExtensionManifestFormat::Hidl => "extension.hor",
                ExtensionManifestFormat::ModuleJson => "module.json (no native load)",
            };
            let meta = format!(
                "{} · v{} · {} · {}",
                card.id,
                if card.version.is_empty() {
                    "0.0.0"
                } else {
                    &card.version
                },
                if card.author.is_empty() {
                    "unknown"
                } else {
                    &card.author
                },
                format_label
            );
            canvas.text(ctx.font, &meta, Vec2::new(x, y), SMALL_PX, ctx.theme.muted);
            y += 18.0;

            if !card.description.is_empty() {
                let max_w = (lay.details.width - 2.0 * PAD - 8.0).max(120.0);
                let mut line = String::new();
                for word in card.description.split_whitespace() {
                    let candidate = if line.is_empty() {
                        word.to_owned()
                    } else {
                        format!("{line} {word}")
                    };
                    if ctx.font.measure(&candidate, 13.0).x > max_w && !line.is_empty() {
                        canvas.text(
                            ctx.font,
                            &line,
                            Vec2::new(x.round(), y.round()),
                            13.0,
                            ctx.theme.text.with_alpha(0.86),
                        );
                        y += 19.0;
                        line = word.to_owned();
                    } else {
                        line = candidate;
                    }
                }
                if !line.is_empty() {
                    canvas.text(
                        ctx.font,
                        &line,
                        Vec2::new(x.round(), y.round()),
                        13.0,
                        ctx.theme.text.with_alpha(0.86),
                    );
                    y += 24.0;
                }
            }

            if let Some(err) = &card.failed {
                let err_clip = Rect::new(x, y, (lay.details.width - 2.0 * PAD).max(120.0), 22.0);
                canvas.clipped(err_clip, |c| {
                    c.text(
                        ctx.font,
                        &format!("Error: {err}"),
                        Vec2::new(x, y),
                        SMALL_PX,
                        ctx.theme.danger,
                    );
                });
                y += 24.0;
            }

            if !card.abi_compatible {
                let abi = card.host_abi.as_deref().unwrap_or("unknown");
                canvas.text(
                    ctx.font,
                    &format!("Incompatible ABI '{abi}' (expected '{CURRENT_HOST_ABI}')"),
                    Vec2::new(x, y),
                    SMALL_PX,
                    ctx.theme.danger,
                );
                y += 22.0;
            }

            // Actions row
            let tlabel = if card.enabled { "Disable" } else { "Enable" };
            let tw = ctx.font.measure(tlabel, SMALL_PX).x;
            let toggle_rect = Rect::new(x, y, (tw + 24.0).max(88.0), 26.0);
            canvas.rounded_rect(toggle_rect, 6.0, ctx.theme.elevated);
            canvas.stroke_rect(toggle_rect, 6.0, 1.0, ctx.theme.border);
            canvas.text(
                ctx.font,
                tlabel,
                Vec2::new(
                    (toggle_rect.x + (toggle_rect.width - tw) * 0.5).round(),
                    (toggle_rect.y + (toggle_rect.height - ctx.font.line_height(SMALL_PX)) * 0.5)
                        .round(),
                ),
                SMALL_PX,
                ctx.theme.text,
            );

            let act_label = if card.source == ExtensionSource::User && !self.workspace_trusted {
                "Trust & Activate"
            } else if card.active {
                "Deactivate"
            } else if card.format == ExtensionManifestFormat::ModuleJson {
                "Metadata Only"
            } else {
                "Activate"
            };
            let aw = ctx.font.measure(act_label, SMALL_PX).x;
            let act_rect = Rect::new(toggle_rect.right() + 8.0, y, (aw + 24.0).max(128.0), 26.0);
            canvas.rounded_rect(
                act_rect,
                6.0,
                if card.enabled && !card.active && card.format != ExtensionManifestFormat::ModuleJson {
                    ctx.theme.accent
                } else {
                    ctx.theme.surface
                },
            );
            canvas.stroke_rect(act_rect, 6.0, 1.0, ctx.theme.border);
            canvas.text(
                ctx.font,
                act_label,
                Vec2::new(
                    (act_rect.x + (act_rect.width - aw) * 0.5).round(),
                    (act_rect.y + (act_rect.height - ctx.font.line_height(SMALL_PX)) * 0.5).round(),
                ),
                SMALL_PX,
                if card.enabled && !card.active && card.format != ExtensionManifestFormat::ModuleJson {
                    ctx.theme.on_accent
                } else {
                    ctx.theme.text
                },
            );
            y += 36.0;

            // Settings schema
            if !card.settings.is_empty() {
                y += 12.0;
                canvas.text(
                    &ctx.font.semibold(),
                    "Settings",
                    Vec2::new(x.round(), y.round()),
                    13.0,
                    ctx.theme.text,
                );
                y += 24.0;
                for setting in &card.settings {
                    let row = Rect::new(x, y, w, ROW_H);
                    canvas.fill_rect(
                        Rect::new(row.x, row.bottom() - 1.0, row.width, 1.0),
                        ctx.theme.border.with_alpha(0.4),
                    );
                    canvas.text(
                        ctx.font,
                        &setting.title,
                        Vec2::new((row.x + 2.0).round(), (row.y + 6.0).round()),
                        12.5,
                        ctx.theme.text,
                    );
                    let val = card.value_for(setting);
                    let val_text = match setting.kind {
                        ExtensionSettingKind::Flag => {
                            if val.as_bool().unwrap_or(false) {
                                "ON".to_owned()
                            } else {
                                "OFF".to_owned()
                            }
                        }
                        ExtensionSettingKind::Number => {
                            format!("{:.2}", val.as_f64().unwrap_or(setting.least))
                        }
                        ExtensionSettingKind::Choice => val.as_str().unwrap_or("").to_owned(),
                        ExtensionSettingKind::Text | ExtensionSettingKind::Path => {
                            val.as_str().unwrap_or("").to_owned()
                        }
                    };
                    if setting.kind == ExtensionSettingKind::Number {
                        let minus = Rect::new(row.right() - 62.0, row.y + 3.0, 26.0, ROW_H - 6.0);
                        let plus = Rect::new(row.right() - 30.0, row.y + 3.0, 26.0, ROW_H - 6.0);
                        canvas.fill_rect(minus, ctx.theme.elevated);
                        canvas.fill_rect(plus, ctx.theme.elevated);
                        canvas.text(
                            ctx.font,
                            "-",
                            Vec2::new(minus.x + 9.0, minus.y + 3.0),
                            SMALL_PX,
                            ctx.theme.text,
                        );
                        canvas.text(
                            ctx.font,
                            "+",
                            Vec2::new(plus.x + 8.0, plus.y + 3.0),
                            SMALL_PX,
                            ctx.theme.text,
                        );
                        canvas.text(
                            ctx.font,
                            &val_text,
                            Vec2::new(minus.x - 52.0, row.y + 6.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                    } else {
                        let vm = ctx.font.measure(&val_text, SMALL_PX);
                        canvas.text(
                            ctx.font,
                            &val_text,
                            Vec2::new(row.right() - vm.x - 8.0, row.y + 6.0),
                            SMALL_PX,
                            ctx.theme.muted,
                        );
                    }
                    y += ROW_H + 2.0;
                }
                y += 6.0;
            }

            // Commands
            if !card.commands.is_empty() {
                canvas.text(
                    &ctx.font.semibold(),
                    "Commands",
                    Vec2::new(x, y),
                    LABEL_PX,
                    ctx.theme.text,
                );
                y += 20.0;
                for cmd in &card.commands {
                    canvas.text(
                        ctx.font,
                        &cmd.name,
                        Vec2::new(x + 4.0, y + 4.0),
                        SMALL_PX,
                        ctx.theme.muted,
                    );
                    let run = Rect::new(lay.details.right() - PAD - 52.0, y + 2.0, 52.0, 20.0);
                    canvas.fill_rect(run, ctx.theme.elevated);
                    canvas.text(
                        ctx.font,
                        "Run",
                        Vec2::new(run.x + 14.0, run.y + 3.0),
                        SMALL_PX,
                        ctx.theme.text,
                    );
                    y += 24.0;
                }
                y += 6.0;
            }

            // Contributed Views
            if !card.views.is_empty() {
                canvas.text(
                    &ctx.font.semibold(),
                    "Views",
                    Vec2::new(x, y),
                    LABEL_PX,
                    ctx.theme.text,
                );
                y += 20.0;
                for view in &card.views {
                    canvas.text(
                        ctx.font,
                        &format!("{} ({})", view.title, view.layout),
                        Vec2::new(x + 4.0, y + 4.0),
                        SMALL_PX,
                        ctx.theme.muted,
                    );
                    let open = Rect::new(lay.details.right() - PAD - 60.0, y + 2.0, 60.0, 20.0);
                    canvas.fill_rect(open, ctx.theme.elevated);
                    canvas.text(
                        ctx.font,
                        "Open",
                        Vec2::new(open.x + 14.0, open.y + 3.0),
                        SMALL_PX,
                        ctx.theme.text,
                    );
                    y += 24.0;
                }
                y += 6.0;
            }

            // Pending edit approvals
            if !self.pending_edits.is_empty() {
                canvas.text(
                    ctx.font,
                    &format!("Pending Edits ({})", self.pending_edits.len()),
                    Vec2::new(x, y),
                    LABEL_PX,
                    ctx.theme.text,
                );
                y += 20.0;
                for edit in &self.pending_edits {
                    let desc = match &edit.request {
                        ExtensionEditRequest::Select { from, .. } => {
                            format!("Select {}:{}", from.line, from.column)
                        }
                        ExtensionEditRequest::ReplaceText { from, to, text, .. } => format!(
                            "Replace {}:{}–{}:{} ({} chars)",
                            from.line,
                            from.column,
                            to.line,
                            to.column,
                            text.len()
                        ),
                    };
                    canvas.text(
                        ctx.font,
                        &desc,
                        Vec2::new(x + 4.0, y + 4.0),
                        SMALL_PX,
                        ctx.theme.muted,
                    );
                    let reject = Rect::new(lay.details.right() - PAD - 56.0, y + 2.0, 56.0, 20.0);
                    let approve = Rect::new(reject.x - 62.0, y + 2.0, 58.0, 20.0);
                    canvas.fill_rect(approve, ctx.theme.accent);
                    canvas.fill_rect(reject, ctx.theme.elevated);
                    canvas.text(
                        ctx.font,
                        "Apply",
                        Vec2::new(approve.x + 12.0, approve.y + 3.0),
                        SMALL_PX,
                        ctx.theme.on_accent,
                    );
                    canvas.text(
                        ctx.font,
                        "Drop",
                        Vec2::new(reject.x + 14.0, reject.y + 3.0),
                        SMALL_PX,
                        ctx.theme.text,
                    );
                    y += 24.0;
                }
            }
        });
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.list_ease.needs_frame() {
            let next = self.list_ease.step(self.list_scroll, dt, 1.0);
            if (next - self.list_scroll).abs() > 0.05 {
                self.list_scroll = next;
                ctx.redraw();
            }
            if self.list_ease.take_needs_frame() {
                ctx.redraw();
            }
        }
        if self.detail_ease.needs_frame() {
            let next = self.detail_ease.step(self.detail_scroll, dt, 1.0);
            if (next - self.detail_scroll).abs() > 0.05 {
                self.detail_scroll = next;
                ctx.redraw();
            }
            if self.detail_ease.take_needs_frame() {
                ctx.redraw();
            }
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &horizon_input::Event) {
        let lay = Self::layout_parts(ctx.bounds);
        match &event.event {
            InputEvent::Pointer(ptr)
                if ptr.button == MouseButton::Left && ptr.phase == Phase::Down =>
            {
                let pos = ptr.position;
                self.search_focused = lay.search_row.contains(pos);

                if Self::trust_button_rect(lay.header).contains(pos) {
                    self.actions
                        .push(ManagerAction::SetWorkspaceTrusted(!self.workspace_trusted));
                    ctx.consume();
                    ctx.redraw();
                    return;
                }

                if lay.filter_row.contains(pos) {
                    for (i, filter) in ExtensionFilter::ALL.iter().enumerate() {
                        if Self::filter_rect(lay.filter_row, i).contains(pos) {
                            self.set_filter(*filter);
                            ctx.consume();
                            ctx.redraw();
                            return;
                        }
                    }
                }

                if lay.list.contains(pos) {
                    let visible: Vec<ExtensionCardSnapshot> =
                        self.visible_cards().into_iter().cloned().collect();
                    let mut y = lay.list.y + PAD - self.list_scroll;
                    for card in visible {
                        let rect = Rect::new(
                            lay.list.x + PAD,
                            y,
                            (lay.list.width - PAD * 2.0).max(80.0),
                            CARD_H,
                        );
                        if rect.contains(pos) {
                            let toggle = Rect::new(rect.right() - 56.0, rect.y + 6.0, 48.0, 20.0);
                            if toggle.contains(pos) {
                                self.actions.push(ManagerAction::SetEnabled {
                                    extension_id: card.id,
                                    enabled: !card.enabled,
                                });
                            } else {
                                self.select(card.id);
                            }
                            ctx.consume();
                            ctx.redraw();
                            return;
                        }
                        y += CARD_H + CARD_GAP;
                    }
                }

                if lay.details.contains(pos) && self.handle_details_click(lay.details, pos) {
                    ctx.consume();
                    ctx.redraw();
                    return;
                }
                ctx.redraw();
            }
            InputEvent::Scroll(scroll) => {
                let delta = scroll.pixels(Vec2::new(lay.list.width, lay.list.height)).y;
                let immediate = scroll.unit != horizon_input::ScrollUnit::Lines;
                if lay.list.contains(event.mouse) {
                    let max_s = (self.visible_cards().len() as f32 * (CARD_H + CARD_GAP)
                        - lay.list.height
                        + 24.0)
                        .max(0.0);
                    if immediate {
                        self.list_scroll = (self.list_scroll - delta).clamp(0.0, max_s);
                        self.list_ease.stop();
                    } else {
                        self.list_ease.wheel(self.list_scroll, -delta, max_s);
                        ctx.request_smooth();
                    }
                    ctx.consume();
                    ctx.redraw();
                } else if lay.details.contains(event.mouse) {
                    if immediate {
                        self.detail_scroll = (self.detail_scroll - delta).clamp(0.0, 2000.0);
                        self.detail_ease.stop();
                    } else {
                        self.detail_ease.wheel(self.detail_scroll, -delta, 2000.0);
                        ctx.request_smooth();
                    }
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Text(text) if self.search_focused => {
                self.query.push_str(text);
                self.list_scroll = 0.0;
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key {
                key: Key::Backspace,
                down: true,
                ..
            } if self.search_focused => {
                self.query.pop();
                self.list_scroll = 0.0;
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key {
                key: Key::Escape,
                down: true,
                ..
            } if self.search_focused => {
                self.query.clear();
                self.search_focused = false;
                self.list_scroll = 0.0;
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

/// Trims `text` with a single `…` ellipsis so it fits cleanly inside `max_w` pixels.
fn trim_to_width(font: &Font, text: &str, px: f32, max_w: f32) -> String {
    if max_w <= 8.0 || font.measure(text, px).x <= max_w {
        return text.to_owned();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        candidate.push('…');
        if font.measure(&candidate, px).x > max_w {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}
