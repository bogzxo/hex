//! Hex's own floating windows: Settings (`Ctrl+,`), which has the keyboard shortcuts (`Ctrl+K Ctrl+S`) too, About,
//! What's Changed and the HIDL Reference. Each is a [`FloatingWindow`] frame holding one of the
//! widgets below, mounted on first use and ordered by the window stack (`windows.rs`).

use std::path::Path;
use std::rc::Rc;

use glam::{Vec2, vec2};
use horizon_core::{Color, Rect};
use horizon_graphics::{Font, Image};
use horizon_input::{Event, InputEvent, Key};
use horizon_ui::controls::ButtonVariant;
use horizon_ui::settings::{DiskStorage, SettingsStorage};
use horizon_ui::{Action, EventCtx, FloatingWindow, Paint, Widget, WidgetId, WindowSize};

use super::HexApp;
use super::shell::{RELEASE_NAME, RELEASE_VERSION};
use super::windows::{Mounted, mount_window};
use crate::bridge::AppAction;
use crate::settings::{SettingsPanel, SettingsPanelTab, save_to, write_keys_hor};
use crate::theme::AppIconVariant;

const SETTINGS_MIN_W: f32 = 640.0;
const SETTINGS_MIN_H: f32 = 420.0;
const SETTINGS_MAX_W: f32 = 1500.0;
const SETTINGS_MAX_H: f32 = 1000.0;
const ABOUT_H: f32 = 296.0;
const RELEASE_H: f32 = 460.0;
const HIDL_REF_H: f32 = 520.0;

/// The footer buttons of the Settings window.
pub(in crate::app) const SETTINGS_FILE_COMMAND: u64 = 0x4845_5801;
pub(in crate::app) const SETTINGS_KEYS_COMMAND: u64 = 0x4845_5802;

/// The windows this module holds, each mounted when it is first opened.
#[derive(Default)]
pub(in crate::app) struct SubwindowsState {
    settings: Option<Mounted>,
    about: Option<Mounted>,
    whats_changed: Option<Mounted>,
    hidl_ref: Option<Mounted>,
}

// ---- About Hex (440×296 fixed size) -------------------------------------------------------------

struct AboutWindow {
    icon: Option<Image>,
}

impl AboutWindow {
    fn new() -> Self {
        Self {
            icon: AppIconVariant::Stable.decode().ok(),
        }
    }
}

impl Widget for AboutWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        {
            let cx = b.x + b.width * 0.5;
            if let Some(img) = &self.icon {
                let side = 72.0;
                c.image(
                    img,
                    Rect::new(cx - side * 0.5, b.y + 26.0, side, side),
                    Color::WHITE,
                );
            }
            let title = format!("Hex 3  ·  {RELEASE_VERSION} {RELEASE_NAME}");
            let tw = ctx.font.measure(&title, 18.0).x;
            c.text(
                ctx.font,
                &title,
                Vec2::new(cx - tw * 0.5, b.y + 112.0),
                18.0,
                t.text,
            );
            let sub = "Built on Rust Horizon Engine  ·  HIDL v1";
            let sw = ctx.font.measure(sub, 12.5).x;
            c.text(
                ctx.font,
                sub,
                Vec2::new(cx - sw * 0.5, b.y + 144.0),
                12.5,
                t.accent,
            );
            let build = format!(
                "Target: {} / {}  ·  {}",
                std::env::consts::OS,
                std::env::consts::ARCH,
                if cfg!(debug_assertions) {
                    "Debug build"
                } else {
                    "Release build"
                }
            );
            let bw = ctx.font.measure(&build, 11.5).x;
            c.text(
                ctx.font,
                &build,
                Vec2::new(cx - bw * 0.5, b.y + 178.0),
                11.5,
                t.muted,
            );
            let note = "Code editor, visual layout designer, terminal & agent workspace.";
            let nw = ctx.font.measure(note, 11.0).x;
            c.text(
                ctx.font,
                note,
                Vec2::new(cx - nw * 0.5, b.y + 206.0),
                11.0,
                t.muted.with_alpha(0.85),
            );
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if matches!(event.event, InputEvent::Scroll(_)) {
            ctx.consume();
        }
    }
}

// ---- What's Changed / Release Notes -------------------------------------------------------------

const WHATS_CHANGED_NOTES: &[(&str, &str)] = &[
    (
        "Horizon Aero Blue Chrome",
        "Active mode pills, toggles, primary buttons, and Activity Bar indicators align with 4.0.9 Adderall while keeping the orange H brand icon.",
    ),
    (
        "Floating Settings & Tool Windows",
        "Settings (Ctrl+,), Keyboard Shortcuts (Ctrl+K Ctrl+S), About Hex, Release Notes, and HIDL Reference open in draggable, resizable floating windows.",
    ),
    (
        "Appearance Presets & OS Overrides",
        "Save custom Theme + Mode + Material presets, undo the last preset change in one click, and see system accessibility overrides.",
    ),
    (
        "Bottom-Right Liquid Glass Quick Note",
        "Cite the active file and line with clickable jump-back chips, saved globally to quick_note.md.",
    ),
    (
        "In-Compositor Sheets & Animated Toasts",
        "Unsaved close prompts drop smoothly beneath the title bar; toasts slide in, pause on hover, and swipe right to dismiss.",
    ),
];

struct WhatsChangedWindow {}

impl WhatsChangedWindow {
    fn new() -> Self {
        Self {}
    }
}

impl Widget for WhatsChangedWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        {
            let mut y = b.y + 18.0;
            let w = b.width - 40.0;
            for (heading, body) in WHATS_CHANGED_NOTES {
                c.text(ctx.font, heading, Vec2::new(b.x + 20.0, y), 13.5, t.accent);
                y += ctx.font.line_height(13.5) + 4.0;
                for range in ctx.font.wrap(body, 12.0, w) {
                    let line = &body[range];
                    c.text(
                        ctx.font,
                        line,
                        Vec2::new(b.x + 20.0, y),
                        12.0,
                        t.text.with_alpha(0.92),
                    );
                    y += ctx.font.line_height(12.0) + 2.0;
                }
                y += 12.0;
            }
            c.text(
                ctx.font,
                "Esc to close",
                Vec2::new(b.x + 20.0, b.bottom() - 24.0),
                11.0,
                t.muted,
            );
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        if matches!(event.event, InputEvent::Scroll(_)) {
            ctx.consume();
        }
    }
}

// ---- HIDL Reference floating subwindow ----------------------------------------------------------

const HIDL_TOPICS: &[(&str, &str)] = &[
    (
        "let name = expr;",
        "Bind a value or configuration table inside a .hor layout or theme file.",
    ),
    (
        "vec(r, g, b, a)",
        "4-component float vector used for colors, sizes, and positions.",
    ),
    (
        "#define NAME",
        "Preprocessor macro guard for conditional layout or shader blocks.",
    ),
    (
        "panel { ... }",
        "Container node with layout direction, padding, gap, and surface fill.",
    ),
    (
        "button { label, action }",
        "Interactive control bound to a command or scene handler.",
    ),
    (
        "syntax { keyword, text, ... }",
        "Editor token color table for shipped and custom themes.",
    ),
    (
        "metrics { corner_radius, row_height }",
        "Chrome geometry tokens applied to Horizon UI widgets.",
    ),
    (
        "anchor / pivot",
        "Normalized placement rules inside a parent layout container.",
    ),
    (
        "include \"path.hor\"",
        "Reuse shared definitions across layouts and themes.",
    ),
];

struct HidlRefWindow {
    query: String,
}

impl HidlRefWindow {
    fn new() -> Self {
        Self {
            query: String::new(),
        }
    }
}

impl Widget for HidlRefWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        {
            let search = Rect::new(b.x + 16.0, b.y + 12.0, b.width - 32.0, 28.0);
            c.rounded_rect(search, 6.0, t.background);
            c.stroke_rect(search, 6.0, 1.0, t.accent.with_alpha(0.7));
            let st = if self.query.is_empty() {
                "Filter HIDL directives, layout nodes, and tokens..."
            } else {
                &self.query
            };
            c.text(
                ctx.font,
                st,
                Vec2::new(
                    search.x + 10.0,
                    search.y + (search.height - ctx.font.line_height(12.0)) * 0.5,
                ),
                12.0,
                if self.query.is_empty() {
                    t.muted
                } else {
                    t.text
                },
            );
            let q = self.query.trim().to_ascii_lowercase();
            let mut y = search.bottom() + 14.0;
            for (syntax, desc) in HIDL_TOPICS {
                if !q.is_empty()
                    && !syntax.to_ascii_lowercase().contains(&q)
                    && !desc.to_ascii_lowercase().contains(&q)
                {
                    continue;
                }
                if y > b.bottom() - 40.0 {
                    break;
                }
                c.text(ctx.font, syntax, Vec2::new(b.x + 18.0, y), 12.5, t.accent);
                y += ctx.font.line_height(12.5) + 2.0;
                c.text(
                    ctx.font,
                    desc,
                    Vec2::new(b.x + 18.0, y),
                    11.5,
                    t.text.with_alpha(0.88),
                );
                y += ctx.font.line_height(11.5) + 12.0;
            }
            c.text(
                ctx.font,
                "Type to filter  ·  Esc to close",
                Vec2::new(b.x + 18.0, b.bottom() - 22.0),
                11.0,
                t.muted,
            );
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::Scroll(_) => ctx.consume(),
            InputEvent::Text(text) => {
                self.query.push_str(text);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key {
                key: Key::Backspace,
                down: true,
                ..
            } => {
                self.query.pop();
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}

fn centered_rect(viewport: Vec2, w: f32, h: f32) -> Rect {
    let x = ((viewport.x - w) * 0.5).max(16.0).round();
    let y = ((viewport.y - h) * 0.5).max(40.0).round();
    Rect::new(
        x,
        y,
        w.min(viewport.x - 32.0).max(200.0),
        h.min(viewport.y - 64.0).max(160.0),
    )
}

fn settings_default_rect(viewport: Vec2) -> Rect {
    let w = (viewport.x * 0.72)
        .clamp(SETTINGS_MIN_W, SETTINGS_MAX_W)
        .min((viewport.x - 32.0).max(SETTINGS_MIN_W));
    let h = (viewport.y * 0.78)
        .clamp(SETTINGS_MIN_H, SETTINGS_MAX_H)
        .min((viewport.y - 64.0).max(SETTINGS_MIN_H));
    centered_rect(viewport, w, h)
}

impl HexApp {
    /// Returns the floating [`SettingsPanel`] widget ID if mounted.
    #[cfg(test)]
    pub(in crate::app) fn subwindows_settings_frame(&self) -> Option<WidgetId> {
        self.subwindows_state.settings.map(|window| window.frame)
    }

    pub(in crate::app) fn subwindows_settings_widget(&self) -> Option<WidgetId> {
        self.subwindows_state.settings.map(|window| window.body)
    }

    /// Closes the Settings window. `false` when it isn't open.
    pub(in crate::app) fn subwindows_close_settings(&mut self) -> bool {
        let Some(window) = self.subwindows_state.settings else {
            return false;
        };
        if !self.window_is_open(window) {
            return false;
        }
        self.window_hide(window);
        true
    }

    /// Opens the floating Settings subwindow at the setting `key`.
    pub(in crate::app) fn subwindows_open_setting(&mut self, key: &str) {
        self.subwindows_open_settings();
        if let Some(panel) = self
            .subwindows_settings_widget()
            .and_then(|id| self.ui.get_mut::<SettingsPanel>(id))
        {
            panel.set_tab(SettingsPanelTab::Preferences);
            panel.settings_page_mut().reveal(key);
        }
    }

    /// Opens the floating Settings subwindow (`Ctrl+,` / gear icon).
    pub(in crate::app) fn subwindows_open_settings(&mut self) {
        let window = match self.subwindows_state.settings {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("Settings")
                    .with_icon("settings_gear")
                    .with_size(WindowSize::Large)
                    .with_body_padding(0.0)
                    .with_resizable(vec2(SETTINGS_MIN_W, SETTINGS_MIN_H))
                    .with_footer_button(
                        "Open settings.hor",
                        ButtonVariant::Ghost,
                        SETTINGS_FILE_COMMAND,
                    )
                    .with_footer_button(
                        "Keyboard Shortcuts",
                        ButtonVariant::Ghost,
                        SETTINGS_KEYS_COMMAND,
                    );
                let mut panel =
                    SettingsPanel::new(Rc::clone(&self.settings), Rc::clone(&self.keybindings));
                self.session_state.controller.connect(&mut panel);
                let window = mount_window(&mut self.ui, frame, panel);
                // The first time it takes its share of the screen; after that it is where the
                // reader left it.
                let viewport = self.subwindows_viewport();
                if let Some(frame) = self.ui.get_mut::<FloatingWindow>(window.frame) {
                    frame.place(settings_default_rect(viewport));
                }
                self.subwindows_state.settings = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    fn subwindows_viewport(&self) -> Vec2 {
        if self.last_viewport.x > 0.0 {
            self.last_viewport
        } else {
            vec2(1440.0, 900.0)
        }
    }

    /// Opens the About Hex window.
    pub(in crate::app) fn subwindows_open_about(&mut self) {
        let window = match self.subwindows_state.about {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("About Hex")
                    .with_icon("info")
                    .with_size(WindowSize::Small)
                    .with_height(ABOUT_H)
                    .with_body_padding(0.0);
                let window = mount_window(&mut self.ui, frame, AboutWindow::new());
                self.subwindows_state.about = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    /// Opens the 4.0.9 Adderall Release Notes / What's Changed subwindow.
    pub(in crate::app) fn subwindows_open_whats_changed(&mut self) {
        let window = match self.subwindows_state.whats_changed {
            Some(window) => window,
            None => {
                let title = format!("What's New in Hex {RELEASE_VERSION} {RELEASE_NAME}");
                let frame = FloatingWindow::new(title)
                    .with_icon("history")
                    .with_size(WindowSize::Small)
                    .with_height(RELEASE_H)
                    .with_body_padding(0.0)
                    .with_resizable(vec2(420.0, 300.0));
                let window = mount_window(&mut self.ui, frame, WhatsChangedWindow::new());
                self.subwindows_state.whats_changed = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    /// Opens the searchable HIDL v1 Reference subwindow.
    pub(in crate::app) fn subwindows_open_hidl_reference(&mut self) {
        let window = match self.subwindows_state.hidl_ref {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("HIDL v1 Reference")
                    .with_icon("book")
                    .with_size(WindowSize::Medium)
                    .with_height(HIDL_REF_H)
                    .with_body_padding(0.0)
                    .with_resizable(vec2(460.0, 320.0));
                let window = mount_window(&mut self.ui, frame, HidlRefWindow::new());
                self.subwindows_state.hidl_ref = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    /// The footer buttons of the Settings window.
    pub(in crate::app) fn subwindows_handle_ui_action(
        &mut self,
        widget: WidgetId,
        action: &Action,
    ) -> bool {
        if self.subwindows_state.settings.map(|window| window.frame) != Some(widget) {
            return false;
        }
        match action {
            Action::Command(SETTINGS_FILE_COMMAND) => {
                self.queue
                    .push(AppAction::RunCommand("settings.open_file".to_owned()));
                true
            }
            Action::Command(SETTINGS_KEYS_COMMAND) => {
                self.shell_open_settings_at(SettingsPanelTab::KeyboardShortcuts, None);
                true
            }
            _ => false,
        }
    }

    /// Opens the user's settings as text. Without a file there is nothing in it yet that differs from the usual.
    fn subwindows_open_settings_file(&mut self) {
        let Some(path) = self.settings.borrow().file_path().map(Path::to_path_buf) else {
            return;
        };
        if !path.exists() {
            let saved = self.session_state.storage.clone().map(|storage| save_to(storage.as_ref(), &path, &self.settings.borrow()));
            if let Some(Err(error)) = saved {
                self.set_status(format!("The settings can't be opened: {error}"), true);
                return;
            }
        }
        self.queue.push(AppAction::OpenFile(path));
    }

    /// Opens the keyboard shortcuts as text, in a file without any if none was changed yet.
    fn subwindows_open_keys_file(&mut self) {
        let Some(path) = self.session_state.controller.paths().map(|paths| paths.keys_file.clone()) else {
            return;
        };
        if !path.exists() {
            let empty = write_keys_hor(&[]).map_err(|error| error.to_string());
            if let Err(error) = empty.and_then(|text| DiskStorage.write(&path, &text).map_err(|error| error.to_string())) {
                self.set_status(format!("The keyboard shortcuts can't be opened: {error}"), true);
                return;
            }
        }
        self.queue.push(AppAction::OpenFile(path));
    }

    /// Handles subwindow commands from menus, palette, or Welcome footer links.
    pub(in crate::app) fn subwindows_run_command(&mut self, id: &str) -> bool {
        match id {
            "settings.open" | "workbench.action.openSettings" => {
                self.subwindows_open_settings();
            }
            "settings.open_file" => self.subwindows_open_settings_file(),
            "keybindings.open_file" => self.subwindows_open_keys_file(),
            "help.about" => self.subwindows_open_about(),
            "help.whats_changed" | "help.release_notes" => self.subwindows_open_whats_changed(),
            // `help.hidl` is what the Help menu and the Welcome footer send.
            "help.hidl" | "help.hidl_reference" | "help.language_reference" => {
                self.subwindows_open_hidl_reference();
            }
            _ => return false,
        }
        true
    }
}
