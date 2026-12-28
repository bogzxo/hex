//! The floating windows of Hex itself: Settings (`Ctrl+,`), which has the keyboard shortcuts (`Ctrl+K Ctrl+S`) too, About
//! and the HIDL Reference. Each is a [`FloatingWindow`] frame holding one of the
//! widgets below, mounted on first use and ordered by the window stack (`windows.rs`).

use std::path::Path;
use std::rc::Rc;

use glam::{Vec2, vec2};
use horizon_core::Rect;
use horizon_core::diagnostics::SlowRender;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key};
use horizon_ui::settings::{DiskStorage, SettingsStorage};
use horizon_ui::{EventCtx, FloatingWindow, Paint, Widget, WidgetId, WindowSize};

use super::HexApp;
use super::windows::{Mounted, mount_window};
use crate::bridge::AppAction;
use crate::settings::{SettingsPanel, SettingsPanelTab, save_to, write_keys_hor};
use crate::look::mark;
use horizon_ui::look::{icon, space, text};

const SETTINGS_MIN_W: f32 = 640.0;
const SETTINGS_MIN_H: f32 = 420.0;
const SETTINGS_W: f32 = 1220.0;
const SETTINGS_H: f32 = 800.0;
const ABOUT_H: f32 = 296.0;
const HIDL_REF_H: f32 = 520.0;

/// The windows this module holds, each mounted when it is first opened.
#[derive(Default)]
pub(in crate::app) struct SubwindowsState {
    settings: Option<Mounted>,
    about: Option<Mounted>,
    hidl_ref: Option<Mounted>,
}

// ---- About ---------------------------------------------------------------------------------------

struct AboutWindow;

impl Widget for AboutWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let (t, middle) = (ctx.theme, ctx.bounds.center().x);
        let side = icon::MARK;
        let mut at = ctx.bounds.y + space::APART;
        mark::paint(ctx.canvas, Rect::new(middle - side * 0.5, at, side, side), 1.0);
        at += side + space::EDGE;
        let system = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            _ => "Linux",
        };
        let build = if cfg!(debug_assertions) { ", debug build" } else { "" };
        for (said, size, color) in [
            (format!("HexRS {}", crate::SHORT_VERSION), text::PAGE, t.ink()),
            ("A code editor and the editor of the Horizon engine".to_owned(), text::NAME, t.ink()),
            (format!("Version {}, {system} {}{build}", crate::VERSION, std::env::consts::ARCH), text::SIDE, t.quiet()),
            ("Free and open source, MIT license".to_owned(), text::SIDE, t.quiet()),
        ] {
            let wide = ctx.font.measure(&said, size).x;
            ctx.canvas.text(ctx.font, &said, Vec2::new((middle - wide * 0.5).round(), at), size, color);
            at += ctx.font.line_height(size) + space::NEAR;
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

impl HexApp {
    /// The contents of the Settings window, once it was opened.
    pub(in crate::app) fn settings_window(&mut self) -> Option<&mut SettingsPanel> {
        self.ui.get_mut::<SettingsPanel>(self.subwindows_settings_widget()?)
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

    /// Opens the Settings window at the setting `key`.
    pub(in crate::app) fn subwindows_open_setting(&mut self, key: &str) {
        self.subwindows_open_settings(SettingsPanelTab::Preferences);
        if let Some(panel) = self.settings_window() {
            panel.page_mut().reveal(key);
        }
    }

    /// Opens the Settings window (`Ctrl+,` / gear icon) with one of its pages.
    pub(in crate::app) fn subwindows_open_settings(&mut self, tab: SettingsPanelTab) {
        let window = match self.subwindows_state.settings {
            Some(window) => window,
            None => {
                let _slow = SlowRender::scope("the Settings window", "make");
                let frame = FloatingWindow::new("Settings")
                    .with_resizable(vec2(SETTINGS_MIN_W, SETTINGS_MIN_H))
                    .with_own_head();
                let files = self.session_state.controller.files();
                let (settings, keys) = (Rc::clone(&self.settings), Rc::clone(&self.keybindings));
                let mut panel = SettingsPanel::new(settings, keys, files, self.modules.clone());
                panel.set_system(self.preferences_system());
                let window = mount_window(&mut self.ui, frame, panel);
                // After the first time it is where the reader left it.
                let place = self.subwindows_place(vec2(SETTINGS_W, SETTINGS_H));
                if let Some(frame) = self.ui.get_mut::<FloatingWindow>(window.frame) {
                    frame.place(place);
                }
                self.subwindows_state.settings = Some(window);
                window
            }
        };
        if let Some(panel) = self.settings_window() {
            panel.set_tab(tab);
        }
        self.window_show(window);
    }

    /// Where a window of this size opens the first time.
    pub(in crate::app) fn subwindows_place(&self, size: Vec2) -> Rect {
        centered_rect(self.subwindows_viewport(), size.x, size.y)
    }

    fn subwindows_viewport(&self) -> Vec2 {
        if self.last_viewport.x > 0.0 {
            self.last_viewport
        } else {
            vec2(1440.0, 900.0)
        }
    }

    pub(in crate::app) fn subwindows_open_about(&mut self) {
        let window = match self.subwindows_state.about {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("About Hex")
                    .with_icon("info")
                    .with_size(WindowSize::Small)
                    .with_height(ABOUT_H)
                    .with_body_padding(0.0);
                let window = mount_window(&mut self.ui, frame, AboutWindow);
                self.subwindows_state.about = Some(window);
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

    /// Opens the settings of the project as text.
    fn subwindows_open_project_settings_file(&mut self) {
        let Some(path) = self.settings.borrow().workspace_path().map(Path::to_path_buf) else {
            self.set_status("Open a folder first. Its settings are in the folder", true);
            return;
        };
        if !path.exists() {
            let empty = "// The settings of this project, in place of those of whoever opens it.\nlet settings = {\n};\n";
            if let Err(error) = DiskStorage.write(&path, empty) {
                self.set_status(format!("The settings of the project can't be opened: {error}"), true);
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
                self.subwindows_open_settings(SettingsPanelTab::Preferences);
            }
            "settings.open_file" => self.subwindows_open_settings_file(),
            "settings.open_project_file" => self.subwindows_open_project_settings_file(),
            "settings.take_back" => {
                if let Some(panel) = self.settings_window() {
                    panel.take_back();
                    self.ui.request_redraw();
                }
            }
            "keybindings.open_file" => self.subwindows_open_keys_file(),
            "settings.export" => self.profile_export(),
            "settings.import" => self.profile_import(),
            "help.about" => self.subwindows_open_about(),
            // `help.hidl` is what the Help menu and the Welcome footer send.
            "help.hidl" | "help.hidl_reference" | "help.language_reference" => {
                self.subwindows_open_hidl_reference();
            }
            _ => return self.updates_run_command(id),
        }
        true
    }
}
