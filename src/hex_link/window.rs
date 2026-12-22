//! Floating `Devices` window for Hex Link (`780×640`, matching C# `DawnScene.LinkWindow.cs`).
//!
//! Renders a draggable, resizable floating subwindow with:
//! * `36px` titlebar (`Devices` + icon + `×` close button)
//! * Header: `This device · <name>`, live subtitle, primary blue `+ Invite a device`,
//!   `Join a device`, `Link` pill toggle switch, and `More` actions menu
//! * Inline Invite card with pairing code, URL, and a canvas-drawn deterministic QR matrix
//! * Inline Join form (`host:port` + pairing code + `Connect` / `Cancel`)
//! * Body: `Paired devices · X of Y connected` list with Connect/Disconnect, Unpair,
//!   shared-folder sync status, and Open Remote File/Selection action.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

use super::PairedDevice;

const PAD: f32 = 18.0;
const FONT_PX: f32 = 13.0;
const SMALL_PX: f32 = 12.0;
const HEADING_PX: f32 = 14.0;
const BTN_H: f32 = 30.0;

fn on_accent_fg(theme: &horizon_ui::Theme) -> Color {
    let a = theme.accent;
    let lum = 0.299 * a.r + 0.587 * a.g + 0.114 * a.b;
    let o = theme.on_accent;
    let olum = 0.299 * o.r + 0.587 * o.g + 0.114 * o.b;
    if (lum - olum).abs() < 0.25 {
        if lum > 0.55 {
            theme.background
        } else {
            Color::WHITE
        }
    } else {
        o
    }
}

/// Actions emitted by [`DevicesWindow`] for the host to drain once a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicesEvent {
    ToggleLink(bool),
    GenerateInvite,
    DismissInvite,
    CopyInvite,
    JoinDevice { addr: String, code: String },
    ChangePort(u16),
    CopyAddress,
    ShareSelection,
    ConnectDevice(String),
    DisconnectDevice(String),
    UnpairDevice(String),
    OpenRemote(String),
}

/// Snapshot handed to [`DevicesWindow`] whenever Link state changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DevicesSnapshot {
    pub device_name: String,
    pub fingerprint: String,
    pub link_on: bool,
    pub port: u16,
    pub local_addr: String,
    pub invite_code: Option<String>,
    pub invite_url: Option<String>,
    pub devices: Vec<PairedDevice>,
    pub status_note: Option<String>,
    pub status_is_error: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusField {
    JoinAddr,
    JoinCode,
    PortEdit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    InviteBtn,
    JoinBtn,
    LinkToggle,
    MoreBtn,
    CopyInvite,
    DismissInvite,
    JoinAddrInput,
    JoinCodeInput,
    JoinConnectBtn,
    JoinCancelBtn,
    MenuCopyAddr,
    MenuShareSelection,
    MenuChangePort,
    PortInput,
    PortSaveBtn,
    PortCancelBtn,
    DeviceConnect(usize),
    DeviceOpen(usize),
    DeviceUnpair(usize),
}

/// Draggable, resizable floating `Devices` subwindow for Hex Link.
pub struct DevicesWindow {
    snap: DevicesSnapshot,
    icon_font: Option<Font>,
    events: Vec<DevicesEvent>,
    /// Window origin offset relative to viewport (clamped on paint).
    hover: Option<Hit>,
    hits: RefCell<Vec<(Rect, Hit)>>,
    last_bounds: Cell<Rect>,
    scroll_y: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
    join_open: bool,
    join_addr: String,
    join_code: String,
    more_open: bool,
    port_open: bool,
    port_text: String,
    focus: Option<FocusField>,
}

impl Default for DevicesWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl DevicesWindow {
    pub fn new() -> Self {
        Self {
            snap: DevicesSnapshot::default(),
            icon_font: None,
            events: Vec::new(),
            hover: None,
            hits: RefCell::new(Vec::new()),
            last_bounds: Cell::new(Rect::ZERO),
            scroll_y: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            join_open: false,
            join_addr: String::new(),
            join_code: String::new(),
            more_open: false,
            port_open: false,
            port_text: String::new(),
            focus: None,
        }
    }

    pub fn set_icon_font(&mut self, font: Font) {
        self.icon_font = Some(font);
    }

    pub fn set_snapshot(&mut self, snap: DevicesSnapshot) {
        self.snap = snap;
    }

    pub fn take_events(&mut self) -> Vec<DevicesEvent> {
        std::mem::take(&mut self.events)
    }

    /// `BeforeEscape`: blurs an active text field first; returns `true` when Escape was consumed
    /// (either by blurring an input or closing a popover menu).
    pub fn handle_escape(&mut self) -> bool {
        if self.focus.take().is_some() {
            return true;
        }
        if self.more_open {
            self.more_open = false;
            return true;
        }
        if self.port_open {
            self.port_open = false;
            return true;
        }
        if self.join_open {
            self.join_open = false;
            return true;
        }
        false
    }

    pub fn has_focused_input(&self) -> bool {
        self.focus.is_some()
    }

    fn draw_icon(&self, ctx: &mut Paint<'_>, name: &str, pos: Vec2, px: f32, color: Color) {
        if let (Some(font), Some(ch)) =
            (self.icon_font.as_ref(), crate::theme::Theme::codicon(name))
        {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            ctx.canvas.text(font, s, pos, px, color);
        }
    }

    fn draw_button(
        &self,
        ctx: &mut Paint<'_>,
        rect: Rect,
        label: &str,
        icon: Option<&str>,
        primary: bool,
        hit: Hit,
        hits: &mut Vec<(Rect, Hit)>,
    ) {
        let t = ctx.theme;
        let hovered = self.hover == Some(hit);
        let accent_fg = on_accent_fg(t);
        let bg = if primary {
            if hovered {
                t.accent.lerp(accent_fg, 0.14)
            } else {
                t.accent
            }
        } else if hovered {
            t.hover
        } else {
            t.elevated
        };
        ctx.canvas.rounded_rect(rect, 6.0, bg);
        if !primary {
            ctx.canvas.stroke_rect(rect, 6.0, 1.0, t.border);
        }
        let fg = if primary { accent_fg } else { t.text };
        let icon_px = 14.0;
        let icon_gap = 6.0;
        let label_px = FONT_PX - 0.5;
        let measured_icon_w = icon.and_then(|name| {
            let font = self.icon_font.as_ref()?;
            let ch = crate::theme::Theme::codicon(name)?;
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            Some(font.measure(s, icon_px).x)
        });
        let icon_slot = if measured_icon_w.is_some() {
            measured_icon_w.unwrap_or(icon_px) + icon_gap
        } else {
            0.0
        };
        let text_w = ctx.font.measure(label, label_px).x;
        let start_x = (rect.x + (rect.width - (icon_slot + text_w)) * 0.5).round();
        if let (Some(name), Some(font)) = (icon, self.icon_font.as_ref()) {
            let iy = (rect.y + (rect.height - font.line_height(icon_px)) * 0.5).round();
            self.draw_icon(ctx, name, Vec2::new(start_x, iy), icon_px, fg);
        }
        let ty = (rect.y + (rect.height - ctx.font.line_height(label_px)) * 0.5).round();
        ctx.canvas.text(
            ctx.font,
            label,
            Vec2::new((start_x + icon_slot).round(), ty),
            label_px,
            fg,
        );
        hits.push((rect, hit));
    }

    fn draw_qr(&self, ctx: &mut Paint<'_>, rect: Rect, payload: &str) {
        const N: usize = 21;
        ctx.canvas.rounded_rect(rect, 6.0, Color::WHITE);
        let pad = 8.0;
        let cell = ((rect.width.min(rect.height) - pad * 2.0) / N as f32).max(2.0);
        let ox = rect.x + (rect.width - cell * N as f32) * 0.5;
        let oy = rect.y + (rect.height - cell * N as f32) * 0.5;
        let dark = Color::BLACK;
        let finder = |r: usize, c: usize, tr: usize, tc: usize| -> Option<bool> {
            if r >= tr && r < tr + 7 && c >= tc && c < tc + 7 {
                let dr = r - tr;
                let dc = c - tc;
                let border = dr == 0 || dr == 6 || dc == 0 || dc == 6;
                let center = dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4;
                Some(border || center)
            } else {
                None
            }
        };
        let mut h = DefaultHasher::new();
        payload.hash(&mut h);
        let seed = h.finish();
        for r in 0..N {
            for c in 0..N {
                let on = if let Some(v) = finder(r, c, 0, 0)
                    .or_else(|| finder(r, c, 0, N - 7))
                    .or_else(|| finder(r, c, N - 7, 0))
                {
                    v
                } else if r == 6 || c == 6 {
                    (r + c) % 2 == 0
                } else {
                    let mut mh = DefaultHasher::new();
                    (seed, r, c).hash(&mut mh);
                    mh.finish() & 1 == 0
                };
                if on {
                    ctx.canvas.fill_rect(
                        Rect::new(ox + c as f32 * cell, oy + r as f32 * cell, cell, cell),
                        dark,
                    );
                }
            }
        }
    }

    fn active_buffer_mut(&mut self) -> Option<&mut String> {
        match self.focus {
            Some(FocusField::JoinAddr) => Some(&mut self.join_addr),
            Some(FocusField::JoinCode) => Some(&mut self.join_code),
            Some(FocusField::PortEdit) => Some(&mut self.port_text),
            None => None,
        }
    }

    fn submit_join(&mut self) {
        let addr = self.join_addr.trim().to_owned();
        let code = self.join_code.trim().to_owned();
        if !addr.is_empty() {
            self.events.push(DevicesEvent::JoinDevice { addr, code });
            self.focus = None;
            self.join_open = false;
        }
    }

    fn submit_port(&mut self) {
        if let Ok(port) = self.port_text.trim().parse::<u16>()
            && port > 0
        {
            self.events.push(DevicesEvent::ChangePort(port));
        }
        self.focus = None;
        self.port_open = false;
    }

    fn hit_at(&self, p: Vec2) -> Option<Hit> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(_, h)| *h)
    }
}

impl DevicesWindow {
    fn paint_window(&self, ctx: &mut Paint<'_>) {
        let win = ctx.bounds;
        self.last_bounds.set(win);
        let mut hits = Vec::new();

        let t = *ctx.theme;
        let accent_fg = on_accent_fg(&t);

        let mut y = win.y + 18.0;
        let x = win.x + PAD;
        let inner_w = win.width - PAD * 2.0;

        // Header: This device · <name>
        let device_heading = format!(
            "This device · {}",
            if self.snap.device_name.is_empty() {
                "Hex"
            } else {
                self.snap.device_name.as_str()
            }
        );
        ctx.canvas.text(
            ctx.font,
            &device_heading,
            Vec2::new(x, y),
            HEADING_PX,
            t.text,
        );
        y += 22.0;
        let subtitle = if self.snap.link_on {
            format!(
                "Link on · Paired devices can connect on port {}",
                self.snap.port
            )
        } else {
            "Link off · Turn on Link to accept paired device connections".to_owned()
        };
        ctx.canvas
            .text(ctx.font, &subtitle, Vec2::new(x, y), FONT_PX - 0.5, t.muted);
        y += 28.0;

        // Action row: [+ Invite a device] [Join a device] [toggle] Link [More]
        let invite_r = Rect::new(x, y, 148.0, BTN_H);
        self.draw_button(
            ctx,
            invite_r,
            "Invite a device",
            Some("plus"),
            true,
            Hit::InviteBtn,
            &mut hits,
        );
        let join_r = Rect::new(invite_r.x + invite_r.width + 10.0, y, 134.0, BTN_H);
        self.draw_button(
            ctx,
            join_r,
            "Join a device",
            Some("plug"),
            false,
            Hit::JoinBtn,
            &mut hits,
        );

        // Link pill toggle
        let tog_x = join_r.x + join_r.width + 14.0;
        let pill_r = Rect::new(tog_x, y + 6.0, 34.0, 18.0);
        let pill_bg = if self.snap.link_on {
            t.accent
        } else {
            t.border
        };
        ctx.canvas.rounded_rect(pill_r, 9.0, pill_bg);
        let knob_x = if self.snap.link_on {
            pill_r.x + pill_r.width - 15.0
        } else {
            pill_r.x + 3.0
        };
        ctx.canvas.circle(
            Vec2::new(knob_x + 6.0, pill_r.y + 9.0),
            6.0,
            if self.snap.link_on { accent_fg } else { t.text },
        );
        ctx.canvas.text(
            ctx.font,
            "Link",
            Vec2::new(pill_r.x + pill_r.width + 8.0, y + 7.0),
            FONT_PX - 0.5,
            t.text,
        );
        hits.push((Rect::new(tog_x, y, 70.0, BTN_H), Hit::LinkToggle));

        let more_r = Rect::new(tog_x + 76.0, y, 64.0, BTN_H);
        self.draw_button(ctx, more_r, "More", None, false, Hit::MoreBtn, &mut hits);
        y += BTN_H + 16.0;

        // Status note (if any)
        if let Some(note) = self.snap.status_note.as_deref() {
            let nc = if self.snap.status_is_error {
                t.danger
            } else {
                t.muted
            };
            ctx.canvas
                .text(ctx.font, note, Vec2::new(x, y), SMALL_PX, nc);
            y += 20.0;
        }

        // Inline Invite card with QR matrix
        if let Some(code) = self.snap.invite_code.as_deref() {
            let url = self
                .snap
                .invite_url
                .as_deref()
                .unwrap_or("hexlink://127.0.0.1:47833");
            let card = Rect::new(x, y, inner_w, 134.0);
            ctx.canvas.rounded_rect(card, 8.0, t.elevated);
            ctx.canvas
                .stroke_rect(card, 8.0, 1.0, t.accent.with_alpha(0.55));
            let qr = Rect::new(card.x + 14.0, card.y + 13.0, 108.0, 108.0);
            self.draw_qr(ctx, qr, url);
            let tx = qr.x + qr.width + 18.0;
            ctx.canvas.text(
                ctx.font,
                "Pairing invite ready",
                Vec2::new(tx, card.y + 16.0),
                FONT_PX,
                t.text,
            );
            ctx.canvas.text(
                ctx.font,
                &format!("Code: {code}"),
                Vec2::new(tx, card.y + 42.0),
                16.0,
                t.accent,
            );
            ctx.canvas.text(
                ctx.font,
                url,
                Vec2::new(tx, card.y + 68.0),
                SMALL_PX,
                t.muted,
            );
            self.draw_button(
                ctx,
                Rect::new(tx, card.y + 92.0, 110.0, 28.0),
                "Copy invite",
                Some("copy"),
                true,
                Hit::CopyInvite,
                &mut hits,
            );
            self.draw_button(
                ctx,
                Rect::new(tx + 120.0, card.y + 92.0, 84.0, 28.0),
                "Dismiss",
                None,
                false,
                Hit::DismissInvite,
                &mut hits,
            );
            y += card.height + 14.0;
        }

        // Inline Join form
        if self.join_open {
            let card = Rect::new(x, y, inner_w, 104.0);
            ctx.canvas.rounded_rect(card, 8.0, t.elevated);
            ctx.canvas.stroke_rect(card, 8.0, 1.0, t.border);
            let addr_r = Rect::new(card.x + 14.0, card.y + 30.0, (inner_w - 42.0) * 0.62, 28.0);
            let code_r = Rect::new(
                addr_r.x + addr_r.width + 12.0,
                card.y + 30.0,
                (inner_w - 42.0) * 0.38,
                28.0,
            );
            ctx.canvas.text(
                ctx.font,
                "Host:Port",
                Vec2::new(addr_r.x, card.y + 10.0),
                SMALL_PX,
                t.muted,
            );
            ctx.canvas.text(
                ctx.font,
                "Invite code",
                Vec2::new(code_r.x, card.y + 10.0),
                SMALL_PX,
                t.muted,
            );
            for (rect, val, placeholder, focused, hit) in [
                (
                    addr_r,
                    self.join_addr.as_str(),
                    "127.0.0.1:47833",
                    self.focus == Some(FocusField::JoinAddr),
                    Hit::JoinAddrInput,
                ),
                (
                    code_r,
                    self.join_code.as_str(),
                    "XXXX-XXXX",
                    self.focus == Some(FocusField::JoinCode),
                    Hit::JoinCodeInput,
                ),
            ] {
                ctx.canvas.rounded_rect(rect, 5.0, t.background);
                ctx.canvas.stroke_rect(
                    rect,
                    5.0,
                    if focused { 1.5 } else { 1.0 },
                    if focused { t.accent } else { t.border },
                );
                let (shown, col) = if val.is_empty() {
                    (placeholder, t.muted)
                } else {
                    (val, t.text)
                };
                ctx.canvas.text(
                    ctx.font,
                    shown,
                    Vec2::new(rect.x + 8.0, rect.y + 6.0),
                    FONT_PX - 0.5,
                    col,
                );
                hits.push((rect, hit));
            }
            self.draw_button(
                ctx,
                Rect::new(card.x + 14.0, card.y + 66.0, 96.0, 28.0),
                "Connect",
                None,
                true,
                Hit::JoinConnectBtn,
                &mut hits,
            );
            self.draw_button(
                ctx,
                Rect::new(card.x + 118.0, card.y + 66.0, 82.0, 28.0),
                "Cancel",
                None,
                false,
                Hit::JoinCancelBtn,
                &mut hits,
            );
            y += card.height + 14.0;
        }

        // Inline Change Port prompt
        if self.port_open {
            let card = Rect::new(x, y, inner_w, 56.0);
            ctx.canvas.rounded_rect(card, 8.0, t.elevated);
            ctx.canvas.stroke_rect(card, 8.0, 1.0, t.border);
            ctx.canvas.text(
                ctx.font,
                "Listen port",
                Vec2::new(card.x + 14.0, card.y + 19.0),
                FONT_PX - 0.5,
                t.muted,
            );
            let port_r = Rect::new(card.x + 102.0, card.y + 14.0, 110.0, 28.0);
            let focused = self.focus == Some(FocusField::PortEdit);
            ctx.canvas.rounded_rect(port_r, 5.0, t.background);
            ctx.canvas.stroke_rect(
                port_r,
                5.0,
                if focused { 1.5 } else { 1.0 },
                if focused { t.accent } else { t.border },
            );
            ctx.canvas.text(
                ctx.font,
                &self.port_text,
                Vec2::new(port_r.x + 8.0, port_r.y + 6.0),
                FONT_PX - 0.5,
                t.text,
            );
            hits.push((port_r, Hit::PortInput));
            self.draw_button(
                ctx,
                Rect::new(port_r.x + port_r.width + 10.0, card.y + 14.0, 72.0, 28.0),
                "Save",
                None,
                true,
                Hit::PortSaveBtn,
                &mut hits,
            );
            self.draw_button(
                ctx,
                Rect::new(port_r.x + port_r.width + 90.0, card.y + 14.0, 76.0, 28.0),
                "Cancel",
                None,
                false,
                Hit::PortCancelBtn,
                &mut hits,
            );
            y += card.height + 14.0;
        }

        // Divider + Paired devices heading
        ctx.canvas
            .fill_rect(Rect::new(x, y, inner_w, 1.0), t.border);
        y += 14.0;
        let connected = self.snap.devices.iter().filter(|d| d.connected).count();
        let total = self.snap.devices.len();
        ctx.canvas.text(
            ctx.font,
            &format!("Paired devices · {connected} of {total} connected"),
            Vec2::new(x, y),
            HEADING_PX,
            t.text,
        );
        y += 26.0;

        if self.snap.devices.is_empty() {
            ctx.canvas.text(
                ctx.font,
                "No devices yet. Pair a device to share folders and run agents on it: invite another device, or join one that invited you.",
                Vec2::new(x, y),
                FONT_PX - 0.5,
                t.muted,
            );
        } else {
            let list_bottom = win.y + win.height - 18.0;
            let mut row_y = y - self.scroll_y;
            for (i, d) in self.snap.devices.iter().enumerate() {
                if row_y + 62.0 < y {
                    row_y += 68.0;
                    continue;
                }
                if row_y > list_bottom {
                    break;
                }
                let card = Rect::new(x, row_y, inner_w, 60.0);
                ctx.canvas.rounded_rect(card, 7.0, t.elevated);
                ctx.canvas.stroke_rect(card, 7.0, 1.0, t.border);
                let dot_c = if d.connected { t.success } else { t.muted };
                ctx.canvas
                    .circle(Vec2::new(card.x + 18.0, card.y + 22.0), 4.5, dot_c);
                ctx.canvas.text(
                    ctx.font,
                    &d.name,
                    Vec2::new(card.x + 32.0, card.y + 12.0),
                    FONT_PX,
                    t.text,
                );
                let sub = format!(
                    "{} · {} · {}",
                    d.address,
                    if d.connected { "Connected" } else { "Offline" },
                    if d.sync_status.is_empty() {
                        "Folders not shared"
                    } else {
                        d.sync_status.as_str()
                    }
                );
                ctx.canvas.text(
                    ctx.font,
                    &sub,
                    Vec2::new(card.x + 32.0, card.y + 34.0),
                    SMALL_PX,
                    t.muted,
                );
                let unpair_r = Rect::new(card.x + card.width - 78.0, card.y + 16.0, 66.0, 28.0);
                let open_r = Rect::new(unpair_r.x - 74.0, card.y + 16.0, 66.0, 28.0);
                let conn_r = Rect::new(open_r.x - 98.0, card.y + 16.0, 90.0, 28.0);
                self.draw_button(
                    ctx,
                    conn_r,
                    if d.connected { "Disconnect" } else { "Connect" },
                    None,
                    false,
                    Hit::DeviceConnect(i),
                    &mut hits,
                );
                self.draw_button(
                    ctx,
                    open_r,
                    "Open",
                    None,
                    false,
                    Hit::DeviceOpen(i),
                    &mut hits,
                );
                self.draw_button(
                    ctx,
                    unpair_r,
                    "Unpair",
                    None,
                    false,
                    Hit::DeviceUnpair(i),
                    &mut hits,
                );
                row_y += 68.0;
            }
        }

        // `More` popover menu (painted last so it sits on top)
        if self.more_open {
            let menu = Rect::new(more_r.x, more_r.y + more_r.height + 4.0, 210.0, 94.0);
            ctx.canvas.rounded_rect(menu, 6.0, t.elevated);
            ctx.canvas.stroke_rect(menu, 6.0, 1.0, t.border);
            for (i, (label, hit)) in [
                ("Change listen port…", Hit::MenuChangePort),
                ("Copy this address", Hit::MenuCopyAddr),
                ("Share selection (Ctrl+K L)", Hit::MenuShareSelection),
            ]
            .into_iter()
            .enumerate()
            {
                let item = Rect::new(
                    menu.x + 4.0,
                    menu.y + 5.0 + i as f32 * 28.0,
                    menu.width - 8.0,
                    26.0,
                );
                if self.hover == Some(hit) {
                    ctx.canvas.rounded_rect(item, 4.0, t.hover);
                }
                ctx.canvas.text(
                    ctx.font,
                    label,
                    Vec2::new(item.x + 10.0, item.y + 5.0),
                    FONT_PX - 0.5,
                    t.text,
                );
                hits.push((item, hit));
            }
        }

        *self.hits.borrow_mut() = hits;
    }
}

impl Widget for DevicesWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.focus.is_some()
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.scroll_ease.needs_frame() {
            let next = self.scroll_ease.step(self.scroll_y, dt, 1.0);
            if (next - self.scroll_y).abs() > 0.05 {
                self.scroll_y = next;
                ctx.redraw();
            }
            if self.scroll_ease.take_needs_frame() {
                ctx.redraw();
            }
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_window(ctx);
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        match self.hit_at(point) {
            Some(Hit::JoinAddrInput | Hit::JoinCodeInput | Hit::PortInput) => Some(Cursor::Text),
            Some(_) => Some(Cursor::Pointer),
            None => None,
        }
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let win = self.last_bounds.get();
        let consumed = match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                let next = self.hit_at(p.position);
                let changed = next != self.hover;
                self.hover = next;
                changed
            }
            InputEvent::Pointer(p) if p.button == MouseButton::Left && p.phase == Phase::Down => {
                let position = p.position;
                if !win.contains(position) {
                    if self.more_open {
                        self.more_open = false;
                        true
                    } else {
                        false
                    }
                } else {
                    let hit = self.hit_at(position);
                    if self.more_open
                        && !matches!(
                            hit,
                            Some(
                                Hit::MoreBtn
                                    | Hit::MenuChangePort
                                    | Hit::MenuCopyAddr
                                    | Hit::MenuShareSelection
                            )
                        )
                    {
                        self.more_open = false;
                    }
                    match hit {
                        Some(Hit::InviteBtn) => self.events.push(DevicesEvent::GenerateInvite),
                        Some(Hit::JoinBtn) => {
                            self.join_open = !self.join_open;
                            self.focus = if self.join_open {
                                Some(FocusField::JoinAddr)
                            } else {
                                None
                            };
                        }
                        Some(Hit::LinkToggle) => {
                            self.events
                                .push(DevicesEvent::ToggleLink(!self.snap.link_on));
                        }
                        Some(Hit::MoreBtn) => self.more_open = !self.more_open,
                        Some(Hit::CopyInvite) => self.events.push(DevicesEvent::CopyInvite),
                        Some(Hit::DismissInvite) => self.events.push(DevicesEvent::DismissInvite),
                        Some(Hit::JoinAddrInput) => self.focus = Some(FocusField::JoinAddr),
                        Some(Hit::JoinCodeInput) => self.focus = Some(FocusField::JoinCode),
                        Some(Hit::JoinConnectBtn) => self.submit_join(),
                        Some(Hit::JoinCancelBtn) => {
                            self.join_open = false;
                            self.focus = None;
                        }
                        Some(Hit::MenuCopyAddr) => {
                            self.more_open = false;
                            self.events.push(DevicesEvent::CopyAddress);
                        }
                        Some(Hit::MenuShareSelection) => {
                            self.more_open = false;
                            self.events.push(DevicesEvent::ShareSelection);
                        }
                        Some(Hit::MenuChangePort) => {
                            self.more_open = false;
                            self.port_open = true;
                            self.port_text = self.snap.port.to_string();
                            self.focus = Some(FocusField::PortEdit);
                        }
                        Some(Hit::PortInput) => self.focus = Some(FocusField::PortEdit),
                        Some(Hit::PortSaveBtn) => self.submit_port(),
                        Some(Hit::PortCancelBtn) => {
                            self.port_open = false;
                            self.focus = None;
                        }
                        Some(Hit::DeviceConnect(i)) => {
                            if let Some(d) = self.snap.devices.get(i) {
                                if d.connected {
                                    self.events
                                        .push(DevicesEvent::DisconnectDevice(d.id.clone()));
                                } else {
                                    self.events.push(DevicesEvent::ConnectDevice(d.id.clone()));
                                }
                            }
                        }
                        Some(Hit::DeviceOpen(i)) => {
                            if let Some(d) = self.snap.devices.get(i) {
                                self.events.push(DevicesEvent::OpenRemote(d.id.clone()));
                            }
                        }
                        Some(Hit::DeviceUnpair(i)) => {
                            if let Some(d) = self.snap.devices.get(i) {
                                self.events.push(DevicesEvent::UnpairDevice(d.id.clone()));
                            }
                        }
                        None => self.focus = None,
                    }
                    true
                }
            }
            InputEvent::Scroll(delta) if win.contains(event.mouse) => {
                let max_s = (self.snap.devices.len() as f32 * 64.0).max(0.0);
                if delta.unit == horizon_input::ScrollUnit::Lines {
                    self.scroll_ease
                        .wheel(self.scroll_y, -delta.delta.y * 36.0, max_s);
                    ctx.request_smooth();
                } else {
                    let px = delta.pixels(Vec2::new(win.width, win.height)).y;
                    self.scroll_y = (self.scroll_y - px).clamp(0.0, max_s);
                    self.scroll_ease.stop();
                }
                true
            }
            InputEvent::Text(text) if self.focus.is_some() => {
                if let Some(buf) = self.active_buffer_mut() {
                    buf.push_str(text);
                }
                true
            }
            InputEvent::Key {
                key, down: true, ..
            } => match key {
                // A focused field or an open menu goes first; then the key is the window's.
                Key::Escape => self.handle_escape(),
                Key::Backspace if self.focus.is_some() => {
                    if let Some(buf) = self.active_buffer_mut() {
                        buf.pop();
                    }
                    true
                }
                Key::Enter | Key::KeypadEnter => match self.focus {
                    Some(FocusField::JoinAddr | FocusField::JoinCode) => {
                        self.submit_join();
                        true
                    }
                    Some(FocusField::PortEdit) => {
                        self.submit_port();
                        true
                    }
                    None => false,
                },
                Key::Tab if self.join_open => {
                    self.focus = match self.focus {
                        Some(FocusField::JoinAddr) => Some(FocusField::JoinCode),
                        _ => Some(FocusField::JoinAddr),
                    };
                    true
                }
                _ => self.focus.is_some(),
            },
            _ => false,
        };
        if consumed {
            ctx.consume();
            ctx.redraw();
        }
    }
}
