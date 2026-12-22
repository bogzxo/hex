//! Floating `Set Up F5` wizard subwindow (C# `HexTasks.Setup.cs`).
//!
//! Opens from `debug.setup_f5` (or when F5 has no launch config in a multi-target folder) and
//! writes a starter `.hex/tasks.hor` launch/build configuration for Cargo, .NET, Python, or HIDL.

use std::cell::RefCell;
use std::path::Path;

use glam::Vec2;
use horizon::core::Rect;
use horizon::graphics::Font;
use horizon::input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon::ui::{Action, Cursor, EventCtx, FloatingWindow, Paint, Widget, WidgetId, WindowSize};
use horizon_ui::controls::ButtonVariant;

use crate::app::windows::{Mounted, mount_window};

const HEIGHT: f32 = 590.0;
/// The window's primary footer button.
const CREATE_COMMAND: u64 = 0x4845_5804;
const PAD: f32 = 18.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum F5Template {
    Cargo,
    DotNet,
    Python,
    Dlang,
    Cpp,
    TypeScript,
    Go,
    Hidl,
}

impl F5Template {
    const ALL: [Self; 8] = [
        Self::Cargo,
        Self::DotNet,
        Self::Python,
        Self::Dlang,
        Self::Cpp,
        Self::TypeScript,
        Self::Go,
        Self::Hidl,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Cargo => "Cargo (Rust)",
            Self::DotNet => ".NET (C#)",
            Self::Python => "Python",
            Self::Dlang => "D (DUB / DMD)",
            Self::Cpp => "C / C++ (Clang / CMake)",
            Self::TypeScript => "TypeScript / Node.js",
            Self::Go => "Go",
            Self::Hidl => "HIDL",
        }
    }

    const fn subtitle(self) -> &'static str {
        match self {
            Self::Cargo => "cargo build + cargo run / lldb debugger",
            Self::DotNet => "dotnet build + dotnet run / netcoredbg",
            Self::Python => "python main.py / debugpy",
            Self::Dlang => "dub build + dub run / dmd",
            Self::Cpp => "cmake / clang++ build + lldb-dap",
            Self::TypeScript => "tsc build + node run",
            Self::Go => "go build + go run",
            Self::Hidl => "hidl build + preview runner",
        }
    }

    pub(in crate::app) const fn tasks_hor(self) -> &'static str {
        match self {
            Self::Cargo => {
                "{\n    version: \"1\",\n    tasks: [\n        { label: \"Build\", command: \"cargo\", args: [\"build\"], group: \"build\", default: true },\n        { label: \"Test\", command: \"cargo\", args: [\"test\"], group: \"test\" }\n    ],\n    launch: [\n        { name: \"Cargo Run\", type: \"lldb\", program: \"cargo\", args: [\"run\"], buildTask: \"Build\" }\n    ]\n}\n"
            }
            Self::DotNet => {
                "{\n    version: \"1\",\n    tasks: [\n        { label: \"Build\", command: \"dotnet\", args: [\"build\"], group: \"build\", default: true },\n        { label: \"Test\", command: \"dotnet\", args: [\"test\"], group: \"test\" }\n    ],\n    launch: [\n        { name: \".NET Run\", type: \"coreclr\", program: \"dotnet\", args: [\"run\"], buildTask: \"Build\" }\n    ]\n}\n"
            }
            Self::Python => {
                "{\n    version: \"1\",\n    tasks: [\n        { label: \"Test\", command: \"pytest\", args: [], group: \"test\", default: true }\n    ],\n    launch: [\n        { name: \"Python File\", type: \"python\", program: \"python\", args: [\"${file}\"] }\n    ]\n}\n"
            }
            Self::Dlang => {
                "{\n    version: \"1\",\n    tasks: [\n        { label: \"Build\", command: \"dub\", args: [\"build\"], group: \"build\", default: true },\n        { label: \"Test\", command: \"dub\", args: [\"test\"], group: \"test\" },\n        { label: \"Compile File\", command: \"dmd\", args: [\"-run\", \"${file}\"], group: \"build\" }\n    ],\n    launch: [\n        { name: \"DUB Run\", type: \"lldb\", program: \"dub\", args: [\"run\"], buildTask: \"Build\" }\n    ]\n}\n"
            }
            Self::Cpp => {
                "{\n    version: \"1\",\n    tasks: [\n        { label: \"Configure CMake\", command: \"cmake\", args: [\"-B\", \"build\", \"-DCMAKE_EXPORT_COMPILE_COMMANDS=ON\"], group: \"build\" },\n        { label: \"Build\", command: \"cmake\", args: [\"--build\", \"build\"], group: \"build\", default: true },\n        { label: \"Compile File\", command: \"clang++\", args: [\"-std=c++20\", \"-g\", \"${file}\", \"-o\", \"${fileDirname}/app\"], group: \"build\" }\n    ],\n    launch: [\n        { name: \"C++ Debug\", type: \"lldb\", program: \"${workspaceFolder}/build/app\", args: [], buildTask: \"Build\" }\n    ]\n}\n"
            }
            Self::TypeScript => {
                "{\n    version: \"1\",\n    tasks: [\n        { label: \"Type Check\", command: \"tsc\", args: [\"--noEmit\"], group: \"build\", default: true },\n        { label: \"Build\", command: \"tsc\", args: [], group: \"build\" }\n    ],\n    launch: [\n        { name: \"Node Run\", type: \"node\", program: \"node\", args: [\"${file}\"], buildTask: \"Build\" }\n    ]\n}\n"
            }
            Self::Go => {
                "{\n    version: \"1\",\n    tasks: [\n        { label: \"Build\", command: \"go\", args: [\"build\", \"./...\"], group: \"build\", default: true },\n        { label: \"Test\", command: \"go\", args: [\"test\", \"./...\"], group: \"test\" }\n    ],\n    launch: [\n        { name: \"Go Run\", type: \"go\", program: \"go\", args: [\"run\", \".\"], buildTask: \"Build\" }\n    ]\n}\n"
            }
            Self::Hidl => {
                "{\n    version: \"1\",\n    tasks: [\n        { label: \"Check\", command: \"hidl\", args: [\"check\", \"${file}\"], group: \"build\", default: true }\n    ],\n    launch: [\n        { name: \"HIDL Preview\", type: \"hidl\", program: \"hidl\", args: [\"run\", \"${file}\"] }\n    ]\n}\n"
            }
        }
    }
}

#[derive(Default)]
struct SetupF5Window {
    selected: usize,
    hover: Option<usize>,
    cards: RefCell<Vec<Rect>>,
    /// The template `Enter` chose, until the host takes it.
    picked: Option<F5Template>,
}

impl SetupF5Window {
    fn selected_template(&self) -> Option<F5Template> {
        F5Template::ALL.get(self.selected).copied()
    }

    fn card_at(&self, point: Vec2) -> Option<usize> {
        self.cards
            .borrow()
            .iter()
            .position(|card| card.contains(point))
    }
}

impl Widget for SetupF5Window {
    fn focusable(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let theme = ctx.theme;
        let ui_font = Font::ui();
        let ui_semi = ui_font.semibold();
        let border = theme.hairline();
        let x = ctx.bounds.x + PAD;
        let inner_w = ctx.bounds.width - PAD * 2.0;
        let mut y = ctx.bounds.y + 16.0;
        ctx.canvas.text(
            &ui_font,
            "Pick a launch template to write .hex/tasks.hor for F5 debugging:",
            Vec2::new(x, y),
            12.5,
            theme.muted,
        );
        y += 26.0;
        let mut cards = self.cards.borrow_mut();
        cards.clear();
        for (i, tpl) in F5Template::ALL.iter().enumerate() {
            let card = Rect::new(x, y, inner_w, 46.0);
            let is_sel = self.selected == i;
            let bg = if is_sel {
                theme.accent.with_alpha(0.16)
            } else if self.hover == Some(i) {
                theme.hover
            } else {
                theme.elevated
            };
            ctx.canvas.rounded_rect(card, 7.0, bg);
            ctx.canvas.stroke_rect(
                card,
                7.0,
                if is_sel { 1.5 } else { 1.0 },
                if is_sel { theme.accent } else { border },
            );
            ctx.canvas.text(
                &ui_semi,
                tpl.label(),
                Vec2::new(card.x + 14.0, card.y + 7.0),
                12.5,
                theme.text,
            );
            ctx.canvas.text(
                &ui_font,
                tpl.subtitle(),
                Vec2::new(card.x + 14.0, card.y + 25.0),
                11.0,
                theme.muted,
            );
            cards.push(card);
            y += 52.0;
        }
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.card_at(point).map(|_| Cursor::Pointer)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let consumed = match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                let hover = self.card_at(p.position);
                std::mem::replace(&mut self.hover, hover) != hover
            }
            InputEvent::Pointer(p) if p.button == MouseButton::Left && p.phase == Phase::Down => {
                if let Some(card) = self.card_at(p.position) {
                    self.selected = card;
                }
                true
            }
            InputEvent::Scroll(_) => true,
            InputEvent::Key {
                key: Key::Enter | Key::KeypadEnter,
                down: true,
                ..
            } => {
                self.picked = self.selected_template();
                true
            }
            _ => false,
        };
        if consumed {
            ctx.consume();
            ctx.redraw();
        }
    }
}

#[derive(Debug, Default)]
pub(in crate::app) struct SetupF5State {
    window: Option<Mounted>,
}

impl super::super::HexApp {
    /// Opens the floating `Set Up F5` wizard subwindow (`debug.setup_f5`).
    pub(in crate::app) fn tools_open_setup_f5(&mut self) {
        let window = match self.tools_state.setup_f5.window {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("Configure Run & Debug")
                    .with_icon("debug-alt")
                    .with_size(WindowSize::Small)
                    .with_fixed_height(HEIGHT)
                    .with_body_padding(0.0)
                    .with_footer_button(
                        "Create .hex/tasks.hor",
                        ButtonVariant::Primary,
                        CREATE_COMMAND,
                    );
                let window = mount_window(&mut self.ui, frame, SetupF5Window::default());
                self.tools_state.setup_f5.window = Some(window);
                window
            }
        };
        self.window_show(window);
    }

    /// The window's footer. Returns `true` when the action was its.
    pub(in crate::app) fn tools_handle_setup_f5_ui_action(
        &mut self,
        widget: WidgetId,
        action: &Action,
    ) -> bool {
        let Some(window) = self.tools_state.setup_f5.window else {
            return false;
        };
        if widget != window.frame || *action != Action::Command(CREATE_COMMAND) {
            return false;
        }
        if let Some(template) = self
            .ui
            .get::<SetupF5Window>(window.body)
            .and_then(SetupF5Window::selected_template)
        {
            self.tools_pick_f5_template(window, template);
        }
        true
    }

    pub(super) fn tools_poll_setup_f5(&mut self) {
        let Some(window) = self.tools_state.setup_f5.window else {
            return;
        };
        let picked = self
            .ui
            .get_mut::<SetupF5Window>(window.body)
            .and_then(|body| body.picked.take());
        if let Some(template) = picked {
            self.tools_pick_f5_template(window, template);
        }
    }

    fn tools_pick_f5_template(&mut self, window: Mounted, template: F5Template) {
        self.window_hide(window);
        self.tools_write_f5_template(template);
    }

    fn tools_write_f5_template(&mut self, tpl: F5Template) {
        let Some(root) = self.primary_root() else {
            self.set_status("Open a folder first to create .hex/tasks.hor", true);
            return;
        };
        let dir = root.join(".hex");
        let path: &Path = &dir.join("tasks.hor");
        match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(path, tpl.tasks_hor())) {
            Ok(()) => {
                self.set_status(
                    format!("Created {} for {}", path.display(), tpl.label()),
                    false,
                );
                self.queue.push(crate::bridge::AppAction::OpenFileAt {
                    path: path.to_path_buf(),
                    line: 0,
                    column: 0,
                });
            }
            Err(err) => {
                self.set_status(format!("Failed to write .hex/tasks.hor: {err}"), true);
            }
        }
    }
}
