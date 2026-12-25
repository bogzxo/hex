//! The window of "Configure Build and Run" for a folder that has no `tasks.hor` yet. It writes one for the kind of
//! project that was chosen. A folder that has one gets that file opened, and nothing is ever written over it.

use std::cell::RefCell;
use std::path::Path;

use glam::Vec2;
use horizon::core::Rect;
use horizon::graphics::Font;
use horizon::input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon::ui::{Action, Cursor, EventCtx, FloatingWindow, Paint, Widget, WidgetId, WindowSize};
use horizon_ui::controls::ButtonVariant;

use crate::app::windows::{Mounted, mount_window};
use crate::tools::TaskManager;
use crate::tools::catalog::ProjectKind;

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

    /// The tasks of it: the name, the command line and the task that runs before.
    const fn tasks(self) -> &'static [(&'static str, &'static str, &'static str)] {
        match self {
            Self::Cargo => &[
                ("build", "cargo build", ""),
                ("test", "cargo test", ""),
                ("run", "cargo run", "build"),
            ],
            Self::DotNet => &[
                ("build", "dotnet build", ""),
                ("test", "dotnet test", ""),
                ("run", "dotnet run", "build"),
            ],
            Self::Python => &[("test", "python -m pytest", ""), ("run", "python main.py", "")],
            Self::Dlang => &[("build", "dub build", ""), ("test", "dub test", ""), ("run", "dub run", "build")],
            Self::Cpp => &[
                ("configure", "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON", ""),
                ("build", "cmake --build build", "configure"),
                ("test", "ctest --test-dir build", "build"),
            ],
            Self::TypeScript => &[
                ("build", "npm run build", ""),
                ("test", "npm test", ""),
                ("run", "npm start", ""),
            ],
            Self::Go => &[("build", "go build ./...", ""), ("test", "go test ./...", ""), ("run", "go run .", "build")],
            Self::Hidl => &[("build", "hidl check", ""), ("test", "hidl test", ""), ("run", "hidl run", "")],
        }
    }

    /// Its commands in one line, without what CMake is told to define.
    fn subtitle(self) -> String {
        let commands: Vec<&str> = self.tasks().iter().filter_map(|task| task.1.split(" -D").next()).collect();
        commands.join(", ")
    }

    /// The card that fits the project, the first one if nothing says.
    fn for_project(kinds: &[ProjectKind]) -> Self {
        kinds.first().map_or(Self::Cargo, |kind| match kind {
            ProjectKind::Cargo => Self::Cargo,
            ProjectKind::DotNet => Self::DotNet,
            ProjectKind::Python => Self::Python,
            ProjectKind::NodeTypeScript => Self::TypeScript,
            ProjectKind::CMake => Self::Cpp,
            ProjectKind::Go => Self::Go,
            ProjectKind::Dub => Self::Dlang,
            ProjectKind::Hidl => Self::Hidl,
        })
    }

    /// The text of its `tasks.hor`.
    fn tasks_hor(self) -> String {
        let mut out = String::from(
            "// The tasks of this folder, each a command line that runs in a terminal tab. Run Task in the Run menu picks one.\n\
             // Ctrl+Shift+B runs the one of the group build, and Run Without Debugging the one of the group run.\n\
             // A task waits for the one that depends_on names, and doesn't run if that one fails.\n\n\
             let tasks = {\n",
        );
        for (name, command, before) in self.tasks() {
            out.push_str(&format!("    {name}: {{\n        command: \"{command}\",\n"));
            if matches!(*name, "build" | "test" | "run") {
                out.push_str(&format!("        group: \"{name}\",\n        default: true,\n"));
            }
            if !before.is_empty() {
                out.push_str(&format!("        depends_on: \"{before}\",\n"));
            }
            out.push_str("    },\n");
        }
        out.push_str("};\n");
        out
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
            "What kind of project is it? The commands can be changed in the file afterwards.",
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
                &tpl.subtitle(),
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
            InputEvent::Key { key: Key::Down, down: true, .. } => {
                self.selected = (self.selected + 1).min(F5Template::ALL.len() - 1);
                true
            }
            InputEvent::Key { key: Key::Up, down: true, .. } => {
                self.selected = self.selected.saturating_sub(1);
                true
            }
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
    /// "Configure Build and Run": the file with the tasks, or the window that writes one.
    pub(in crate::app) fn tools_configure_tasks(&mut self) {
        let Some(root) = self.primary_root() else {
            self.set_status("Open a folder first, its tasks are saved in it.", true);
            return;
        };
        if let Some(file) = TaskManager::tasks_file_in(&root) {
            self.queue.push(crate::bridge::AppAction::OpenFileAt { path: file, line: 0, column: 0 });
            return;
        }
        let window = match self.tools_state.setup_f5.window {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("Configure Build and Run")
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
        self.tools_refresh_launch_summary();
        let kinds = self.tools_state.project_summary.as_ref().map_or(&[][..], |project| project.project_kinds.as_slice());
        let fitting = F5Template::for_project(kinds);
        if let Some(body) = self.ui.get_mut::<SetupF5Window>(window.body) {
            body.selected = F5Template::ALL.iter().position(|card| *card == fitting).unwrap_or_default();
        }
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
            self.set_status("Open a folder first, its tasks are saved in it.", true);
            return;
        };
        // It may have come while the window was open.
        if TaskManager::tasks_file_in(&root).is_some() {
            self.tools_configure_tasks();
            return;
        }
        let dir = root.join(".hex");
        let path: &Path = &dir.join("tasks.hor");
        match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(path, tpl.tasks_hor())) {
            Ok(()) => {
                let active = self.editor.active_path().map(Path::to_path_buf);
                let _ = self.tools.refresh_tasks(active.as_deref(), None);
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

#[cfg(test)]
mod tests {
    use super::F5Template;
    use crate::tools::{TaskGroup, TaskManager, parse_tasks_hor};
    use std::path::Path;

    /// The files used to have a form that Hex reads as no tasks at all.
    #[test]
    fn what_a_card_writes_is_read_with_all_its_tasks() {
        let folder = std::env::temp_dir().join(format!("hex-f5-cards-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a temporary folder");
        for card in F5Template::ALL {
            let text = card.tasks_hor();
            let file = folder.join("tasks.hor");
            std::fs::write(&file, &text).expect("a file");
            crate::hidl_project::model::play_tests::is_in_order(&file);
            let read = parse_tasks_hor(&text, Path::new("root")).expect("a file that reads");
            let said: Vec<(&str, &str, &str)> = read
                .iter()
                .map(|task| (task.name.as_str(), task.command.as_str(), task.depends_on.as_str()))
                .collect();
            assert_eq!(said, card.tasks(), "{text}");
            for group in [TaskGroup::Build, TaskGroup::Test, TaskGroup::Run] {
                assert!(read.iter().filter(|task| task.group == group && task.is_default).count() <= 1, "{text}");
            }
            for task in &read {
                TaskManager::new().resolve_chain(&read, task).expect("every task it waits for is there");
            }
        }
        std::fs::remove_dir_all(&folder).expect("own folder");
    }
}
