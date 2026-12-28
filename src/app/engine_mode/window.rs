//! The Engine workspace in a window of its own, so that the code and the game are on two displays at once.
//!
//! There is one Hex, with one project and one history of each file. What moves is the view of the workspace, from the
//! [`Ui`] of the first window into the one of the other and back, with all it has loaded. The renderer of the 3D view goes
//! with it, on the same device.
//!
//! Each window draws when it has something to draw. While one of them handles its input, [`Windows::at_work`] says which.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use glam::{Vec2, vec2};
use horizon::Frame;
use horizon::WakeHandle;
use horizon::desktop::{DesktopCommandQueue, DesktopEvent, DesktopSnapshot};
use horizon::graphics::Card;
use horizon::prelude::{Scene, SceneContext};
use horizon::scene3d::Pipeline3D;
use horizon::secondary::{SecondaryWindowBounds, SecondaryWindowEvent, SecondaryWindowId, SecondaryWindowQueue, SecondaryWindowRequest};
use horizon_core::{Origin, Rect};
use horizon_input::InputState;
use horizon_layout::{Fill, Style};
use horizon_ui::app_icon::AppIconView;
use horizon_ui::controls::{Button, Shape};
use horizon_ui::floating_window::FloatingWindow;
use horizon_ui::menus::MenuBar;
use horizon_ui::look::parts::Variant;
use horizon_ui::look::{height, space};
use horizon_ui::panels::{StatusBar, TitleBar, window_action};
use horizon_ui::publish::PublishForm;
use horizon_ui::theme::Tone;
use horizon_ui::{Action, Ui, Widget as _, WidgetId, WindowStack};

use crate::app::HexApp;
use crate::app::commands::{canonical_command_id, shortcut_for_command_id};
use crate::app::navigation::NavPicker;
use crate::app::shell::WorkspaceMode;
use crate::app::typed_ahead::TypedAhead;
use crate::app::windows::{Mounted, mount_window};
use crate::bridge::{AppAction, BottomTab};
use crate::engine::bar::Told;
use crate::menus::MainMenu;
use crate::engine::EngineWorkspaceView;
use crate::settings::{EngineWindowPlace, WindowBounds, keys_shown};
use crate::look::mark;
use crate::theme::Theme;

/// The Ui that has the Engine workspace.
macro_rules! engine_ui {
    (ref $app:expr) => {
        match &$app.engine_state.out {
            Some(out) => &out.ui,
            None => &$app.ui,
        }
    };
    ($app:expr) => {
        match &mut $app.engine_state.out {
            Some(out) => &mut out.ui,
            None => &mut $app.ui,
        }
    };
}
/// The view of the Engine workspace, wherever it is. `None` until somebody has gone there.
macro_rules! workspace {
    ($app:expr) => {
        match &$app.engine_state.out {
            Some(out) => out.ui.get::<$crate::engine::EngineWorkspaceView>(out.view),
            None => $app.engine_state.widget.and_then(|id| $app.ui.get::<$crate::engine::EngineWorkspaceView>(id)),
        }
    };
}
macro_rules! workspace_mut {
    ($app:expr) => {
        match &mut $app.engine_state.out {
            Some(out) => out.ui.get_mut::<$crate::engine::EngineWorkspaceView>(out.view),
            None => $app.engine_state.widget.and_then(|id| $app.ui.get_mut::<$crate::engine::EngineWorkspaceView>(id)),
        }
    };
}
/// The Ui of the window whose input is handled now.
macro_rules! front_ui {
    ($app:expr) => {
        match &mut $app.engine_state.out {
            Some(out) if $app.engine_state.windows.at_work => &mut out.ui,
            _ => &mut $app.ui,
        }
    };
}
/// The Ui with the list to choose from, such as the command palette.
macro_rules! picker_ui {
    (ref $app:expr) => {
        match &$app.engine_state.out {
            Some(out) if out.has_picker => &out.ui,
            _ => &$app.ui,
        }
    };
    ($app:expr) => {
        match &mut $app.engine_state.out {
            Some(out) if out.has_picker => &mut out.ui,
            _ => &mut $app.ui,
        }
    };
}
pub(in crate::app) use {engine_ui, front_ui, picker_ui, workspace, workspace_mut};

/// The only window that Hex opens beside its first one.
const TAG: u64 = 1;
/// The title bar, as high as that of the first window.
const BAR: f32 = crate::app::TITLE_BAR_H;
const STATUS: f32 = height::STATUS;
const MARK: f32 = 24.0;
/// How wide the field is that opens the search, as far as there is room.
const SEARCH: [f32; 2] = [130.0, 420.0];
/// Below this it isn't a workspace any more.
const LEAST: [u32; 2] = [900, 560];
/// A window that wasn't drawn for so long, although a game runs, isn't seen by anybody.
const UNSEEN: Duration = Duration::from_secs(1);

/// The window with the Engine workspace.
pub(in crate::app) struct Out {
    pub(in crate::app) ui: Ui,
    pub(in crate::app) view: WidgetId,
    /// Whether the list to choose from, such as the command palette, is open here.
    pub(in crate::app) has_picker: bool,
    bar: WidgetId,
    /// The menus on the title bar, which are about the scene here.
    pub(in crate::app) menus: MainMenu,
    /// The field that opens the search, and the button that puts the workspace back into the first window.
    search: WidgetId,
    dock: WidgetId,
    /// The size, the room of the window's buttons and the words that the title bar was laid out for.
    pub(in crate::app) bar_shown: (Vec2, f32, String, [String; 2]),
    status: StatusRow,
    dialogs: WindowStack,
    typed_ahead: TypedAhead,
    id: Option<SecondaryWindowId>,
    place: Option<SecondaryWindowBounds>,
    minimized: bool,
    pub(in crate::app) full_screen: bool,
    /// It was told to close and does at its next event.
    closes: bool,
    drawn_at: Instant,
    title: String,
}

struct StatusRow {
    bar: WidgetId,
    problems: usize,
    message: usize,
    /// What is chosen, and how many entities there are.
    scene: [usize; 2],
    says: [String; 2],
    game: usize,
    /// What the problems, the message and the game say now.
    problems_shown: (String, Tone),
    message_shown: String,
    game_shown: &'static str,
}

/// A display as the first window knows it, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct Display {
    /// The number the system gives it.
    pub(in crate::app) number: usize,
    pub(in crate::app) at: [i32; 2],
    pub(in crate::app) size: [u32; 2],
}

/// Where the workspace shall go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum Wanted {
    /// Where it was the last time, or else on a display that doesn't have the code.
    AsBefore,
    /// The same, and the code keeps the keyboard, as when Hex starts.
    Quietly,
    /// Under this point of the desktop.
    At([i32; 2]),
}

/// What Hex knows of its windows.
#[derive(Default)]
pub(in crate::app) struct Windows {
    /// Whether the window with the Engine workspace is the one whose input is handled now.
    pub(in crate::app) at_work: bool,
    /// Whether that window has the keyboard.
    pub(in crate::app) has_keyboard: bool,
    pub(in crate::app) displays: Vec<Display>,
    /// Where the first window is.
    code_at: Option<Display>,
    /// Asks the program for windows. Without it there is only the first one.
    queue: Option<SecondaryWindowQueue>,
    /// Of the first window.
    desktop: Option<DesktopCommandQueue>,
    wake: Option<WakeHandle>,
    wanted: Option<Wanted>,
    /// Where the window opens that was asked for last.
    opens_at: Option<SecondaryWindowBounds>,
    /// The project whose window was looked for.
    project: Option<PathBuf>,
    /// Whether the workspace is shown in the first window when it comes back.
    shows_on_return: bool,
    code_drawn_at: Option<Instant>,
}

/// Hex in its first window. What it opens beside that has a part of the same Hex.
pub struct CodeWindow {
    app: Rc<RefCell<HexApp>>,
    by_hand: bool,
}

impl CodeWindow {
    #[must_use]
    pub fn new(app: HexApp) -> Self {
        Self { app: Rc::new(RefCell::new(app)), by_hand: false }
    }

    /// For a program without windows, which draws them itself: it asks for them with [`Self::take_wanted`].
    #[doc(hidden)]
    #[must_use]
    pub fn by_hand(app: HexApp) -> Self {
        app_can_have_windows(Self { by_hand: true, ..Self::new(app) })
    }

    /// The window that Hex wants to open now, for a program that draws them itself.
    #[doc(hidden)]
    pub fn take_wanted(&self) -> Option<(SecondaryWindowRequest, EngineWindow)> {
        let request = self.app.borrow_mut().engine_window_request()?;
        Some((request, EngineWindow::take_over(Rc::downgrade(&self.app))))
    }

    #[doc(hidden)]
    #[must_use]
    pub fn app(&self) -> std::cell::RefMut<'_, HexApp> {
        self.app.borrow_mut()
    }

    fn open_wanted(&self) {
        let mut app = self.app.borrow_mut();
        let Some(queue) = app.engine_state.windows.queue.clone() else { return };
        if let Some(request) = app.engine_window_request() {
            let app = Rc::downgrade(&self.app);
            queue.open_tagged(TAG, request, move || EngineWindow::take_over(app));
        }
    }
}

/// The theme for a window that nothing shines through, as only the first one has the system's material behind it.
fn opaque(theme: &Theme) -> Theme {
    let mut theme = theme.clone();
    theme.set_backdrop_active(false);
    theme.apply_backdrop_alphas("solid", false, true);
    theme
}

fn app_can_have_windows(window: CodeWindow) -> CodeWindow {
    window.app.borrow_mut().engine_state.windows.queue = Some(SecondaryWindowQueue::new());
    window
}

impl Scene for CodeWindow {
    fn desktop_event(&mut self, c: &mut SceneContext<'_>, event: &DesktopEvent) {
        self.app.borrow_mut().desktop_event(c, event);
    }
    fn initialize(&mut self, c: &mut SceneContext<'_>) {
        self.app.borrow_mut().initialize(c);
    }
    fn update(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        {
            let mut app = self.app.borrow_mut();
            app.engine_know_the_windows(c);
            app.update(c, dt);
        }
        self.app.borrow().engine_window_follow();
        if !self.by_hand {
            self.open_wanted();
        }
    }
    fn draw(&mut self, c: &mut SceneContext<'_>, frame: &mut Frame) {
        self.app.borrow_mut().draw(c, frame);
    }
    fn files_opened(&mut self, c: &mut SceneContext<'_>, paths: Vec<PathBuf>) {
        self.app.borrow_mut().files_opened(c, paths);
    }
    fn file_hovered(&mut self, c: &mut SceneContext<'_>, path: Option<PathBuf>) {
        self.app.borrow_mut().file_hovered(c, path);
    }
    fn file_dropped(&mut self, c: &mut SceneContext<'_>, path: PathBuf) {
        self.app.borrow_mut().file_dropped(c, path);
    }
    fn close_requested(&mut self, c: &mut SceneContext<'_>) -> bool {
        let mut app = self.app.borrow_mut();
        // Where the other window is now goes into the session that is written next.
        app.engine_window_news();
        app.close_requested(c)
    }
}

/// The window with the Engine workspace. When it goes, however that comes, the workspace is in the first window again.
pub struct EngineWindow {
    app: Weak<RefCell<HexApp>>,
}

impl EngineWindow {
    fn take_over(app: Weak<RefCell<HexApp>>) -> Self {
        if let Some(app) = app.upgrade() {
            app.borrow_mut().engine_goes_out();
        }
        Self { app }
    }

    fn with(&self, f: impl FnOnce(&mut HexApp)) {
        if let Some(app) = self.app.upgrade()
            && let Ok(mut app) = app.try_borrow_mut()
        {
            f(&mut app);
        }
    }
}

impl Drop for EngineWindow {
    fn drop(&mut self) {
        self.with(HexApp::engine_comes_back);
    }
}

impl Scene for EngineWindow {
    fn initialize(&mut self, c: &mut SceneContext<'_>) {
        c.commands.request_redraw();
    }
    fn update(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        self.with(|app| app.engine_window_update(c, dt));
    }
    fn draw(&mut self, c: &mut SceneContext<'_>, frame: &mut Frame) {
        self.with(|app| app.engine_window_draw(c, frame));
    }
    fn file_dropped(&mut self, c: &mut SceneContext<'_>, path: PathBuf) {
        self.with(|app| app.engine_window_dropped(path));
        c.commands.request_redraw();
    }
}

impl Display {
    fn has(&self, [x, y]: [i32; 2]) -> bool {
        let at = [x - self.at[0], y - self.at[1]];
        (0..self.size[0] as i32).contains(&at[0]) && (0..self.size[1] as i32).contains(&at[1])
    }

    fn middle(&self) -> [i32; 2] {
        [0, 1].map(|axis| self.at[axis] + self.size[axis] as i32 / 2)
    }

    /// A window over the whole display, that has four fifths of it when somebody makes it smaller.
    fn filled(&self) -> SecondaryWindowBounds {
        let size = self.size.map(|side| side * 4 / 5);
        let [x, y] = [0, 1].map(|axis| self.at[axis] + (self.size[axis] - size[axis]) as i32 / 2);
        SecondaryWindowBounds { x, y, width: size[0], height: size[1], maximized: true }
    }
}

/// The number at the end of the name Windows has for a display.
fn number_of(name: &str) -> Option<usize> {
    let start = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    name.get(start..)?.parse().ok().filter(|number| *number > 0)
}

/// Where the window comes up the first time: over a whole display that doesn't have the code, or with one display in its lower
/// right corner. Let go at a point, it is there: over the display of that point, or on the one of the code with its top row
/// under the pointer.
fn first_place(displays: &[Display], code: [i32; 2], under: Option<[i32; 2]>) -> Option<SecondaryWindowBounds> {
    let free = |display: &&Display| !display.has(code) && under.is_none_or(|point| display.has(point));
    if let Some(display) = displays.iter().find(free) {
        return Some(display.filled());
    }
    let display = displays.iter().find(|display| display.has(under.unwrap_or(code))).or(displays.first())?;
    let full = display.filled();
    let size = [full.width, full.height].map(|side| side as i32);
    let corner = [0, 1].map(|axis| display.at[axis] + display.size[axis] as i32 - size[axis]);
    let [x, y] = under.map_or(corner, |[x, y]| [x - size[0] / 2, y - BAR as i32 / 2]);
    Some(SecondaryWindowBounds { x, y, maximized: false, ..full })
}

fn kept_place(window: &EngineWindowPlace) -> SecondaryWindowBounds {
    let bounds = &window.bounds;
    SecondaryWindowBounds {
        x: bounds.x as i32,
        y: bounds.y as i32,
        width: bounds.width as u32,
        height: bounds.height as u32,
        maximized: bounds.maximized,
    }
}

/// Whether an action of the Engine's window is seen there. Everything else is about the code, whose window comes to the front.
fn stays_with_the_engine(action: &AppAction) -> bool {
    match action {
        AppAction::ToggleCommandPalette
        | AppAction::OpenQuickOpen
        | AppAction::GoToAll
        | AppAction::SaveAll
        | AppAction::StatusMessage { .. }
        | AppAction::AnswerServer { .. }
        | AppAction::AnswerAgent { .. }
        | AppAction::ZoomIn
        | AppAction::ZoomOut
        | AppAction::ZoomReset
        | AppAction::Quit => true,
        AppAction::RunCommand(id) => {
            let id = canonical_command_id(id);
            let starts = ["engine.", "debug.", "run.", "theme.", "appearance.", "view.interface", "view.command_palette", "script_runs."];
            starts.iter().any(|start| id.starts_with(start)) || matches!(id, "view.full_screen" | "dawn.next_problem" | "shell.mode.engine")
        }
        _ => false,
    }
}

impl HexApp {
    /// Each time the first window is drawn: what it takes to open another, and what became of that.
    fn engine_know_the_windows(&mut self, c: &SceneContext<'_>) {
        let windows = &mut self.engine_state.windows;
        if windows.queue.is_none() {
            windows.queue = c.resources.get::<SecondaryWindowQueue>().cloned();
        }
        if windows.desktop.is_none() {
            windows.desktop = c.resources.get::<DesktopCommandQueue>().cloned();
        }
        if windows.wake.is_none() {
            windows.wake = c.resources.get::<WakeHandle>().cloned();
        }
        if let Some(snapshot) = c.resources.get::<DesktopSnapshot>() {
            let there = snapshot.monitors.iter().enumerate().map(|(index, monitor)| Display {
                number: monitor.name.as_deref().and_then(number_of).unwrap_or(index + 1),
                at: monitor.position,
                size: monitor.size,
            });
            if !there.clone().eq(windows.displays.iter().copied()) {
                windows.displays = there.collect();
            }
            let bounds = &snapshot.bounds;
            windows.code_at = bounds.position.map(|at| Display { number: 0, at, size: bounds.size });
        }
        windows.code_drawn_at = Some(Instant::now());
        self.engine_window_news();
        self.engine_window_of_the_project();
    }

    fn engine_window_news(&mut self) {
        let Some(events) = self.engine_state.windows.queue.as_ref().map(SecondaryWindowQueue::drain_events) else { return };
        for event in events {
            if let SecondaryWindowEvent::OpenFailed { error, .. } = &event {
                self.set_status(format!("The Engine couldn't get a window of its own: {error}"), true);
            }
            let Some(out) = &mut self.engine_state.out else { continue };
            match event {
                SecondaryWindowEvent::Opened { id, .. } => out.id = Some(id),
                SecondaryWindowEvent::FocusChanged { focused, .. } => self.engine_state.windows.has_keyboard = focused,
                SecondaryWindowEvent::MinimizedChanged { minimized, .. } => out.minimized = minimized,
                SecondaryWindowEvent::BoundsChanged { bounds, .. } => {
                    if let Some(bar) = out.ui.get_mut::<TitleBar>(out.bar)
                        && bar.is_maximized() != bounds.maximized
                    {
                        bar.set_maximized(bounds.maximized);
                        out.ui.request_redraw();
                    }
                    out.place = Some(bounds);
                    self.engine_note_place();
                }
                _ => {}
            }
        }
    }

    /// The project remembers whether the workspace is out, and where.
    fn engine_note_place(&mut self) {
        let before = self.session_engine_window().map(kept_place);
        let place = self.engine_state.out.as_ref().and_then(|out| out.place).or(before);
        if let Some(place) = place {
            let bounds = WindowBounds {
                x: place.x as f32,
                y: place.y as f32,
                width: place.width as f32,
                height: place.height as f32,
                maximized: place.maximized,
            };
            self.session_keep_engine_window(self.engine_state.out.is_some(), bounds);
        }
    }

    /// A project whose workspace was out has it out again. Hex shows itself first.
    fn engine_window_of_the_project(&mut self) {
        let project = self.primary_root();
        if !self.deferred_startup_done || self.engine_state.windows.project == project {
            return;
        }
        self.engine_state.windows.project = project;
        if self.engine_state.out.is_some() {
            self.engine_note_place();
        } else if self.session_engine_window().is_some_and(|window| window.is_out)
            && self.module_enabled(crate::modules::ModuleId::Engine)
        {
            self.engine_pop_out_to(Wanted::Quietly);
        }
    }

    /// Whether the list to choose from is in the window whose input is handled now.
    pub(in crate::app) fn list_is_here(&self) -> bool {
        self.engine_state.out.as_ref().is_none_or(|out| out.has_picker == self.engine_state.windows.at_work)
    }

    /// From now on it is.
    pub(in crate::app) fn engine_list_is_here(&mut self) {
        if let Some(out) = &mut self.engine_state.out {
            out.has_picker = self.engine_state.windows.at_work;
        }
    }

    /// The window that somebody has asked for, once.
    fn engine_window_request(&mut self) -> Option<SecondaryWindowRequest> {
        let wanted = self.engine_state.windows.wanted.take()?;
        if self.engine_state.out.is_some() {
            return None;
        }
        let code = self.engine_state.windows.code_at.map_or([0, 0], |window| window.middle());
        let displays = &self.engine_state.windows.displays;
        let place = match wanted {
            Wanted::At(point) => first_place(displays, code, Some(point)),
            _ => self.session_engine_window().map(kept_place).or_else(|| first_place(displays, code, None)),
        };
        self.engine_state.windows.opens_at = place;
        let mut request = SecondaryWindowRequest::new(self.engine_window_title(), 1440, 900).with_bounds(place).with_renderer_3d();
        // On the Mac the system draws the frame.
        request.decorations = cfg!(target_os = "macos");
        request.min_size = Some(LEAST);
        request.takes_keyboard = wanted != Wanted::Quietly;
        Some(request)
    }

    fn engine_window_title(&self) -> String {
        let project = self.primary_root();
        let project = project.as_deref().and_then(|root| root.file_name()).map(|name| format!("{} - ", name.to_string_lossy()));
        format!("Engine - {}HexRS", project.unwrap_or_default())
    }

    /// `engine.pop_out`: the Engine workspace gets a window of its own.
    pub(in crate::app) fn engine_pop_out(&mut self) {
        self.engine_pop_out_to(Wanted::AsBefore);
    }

    pub(in crate::app) fn engine_pop_out_to(&mut self, wanted: Wanted) {
        if !self.module_enabled(crate::modules::ModuleId::Engine) {
            self.set_status("Engine module is disabled.", true);
        } else if self.engine_state.windows.queue.is_none() {
            self.set_status("There is only one window here.", true);
        } else {
            self.engine_state.windows.wanted = Some(wanted);
            self.ui.request_redraw();
        }
    }

    /// Engine was let go at this point, in the units of the first window, but outside of it.
    pub(in crate::app) fn engine_pop_out_under(&mut self, at: Vec2) {
        let Some(code) = self.engine_state.windows.code_at else {
            return self.engine_pop_out();
        };
        let dense = code.size[0] as f32 / self.ui.viewport().width.max(1.0);
        let at = at * dense;
        self.engine_pop_out_to(Wanted::At([code.at[0] + at.x as i32, code.at[1] + at.y as i32]));
    }

    /// The displays by their numbers, and whether each has the workspace already: in its own window, or in the first one.
    pub(in crate::app) fn engine_displays(&self) -> Vec<(usize, bool)> {
        let windows = &self.engine_state.windows;
        let place = match &self.engine_state.out {
            Some(out) => out.place.map(|place| Display { number: 0, at: [place.x, place.y], size: [place.width, place.height] }),
            None => windows.code_at,
        };
        windows.displays.iter().map(|display| (display.number, place.is_some_and(|place| display.has(place.middle())))).collect()
    }

    /// The workspace goes to that display, out of the first window if it is still there.
    pub(in crate::app) fn engine_window_to_display(&mut self, number: usize) {
        let Some(display) = self.engine_state.windows.displays.iter().find(|display| display.number == number).copied() else { return };
        let windows = &self.engine_state.windows;
        match (&windows.queue, self.engine_state.out.as_ref().map(|out| out.id)) {
            (Some(queue), Some(Some(id))) => queue.set_bounds(id, display.filled()),
            (_, None) => self.engine_pop_out_to(Wanted::At(display.middle())),
            _ => {}
        }
    }

    /// The same key again, or Dock in the window: the workspace is shown in the first window.
    pub(in crate::app) fn engine_dock(&mut self) {
        self.engine_state.windows.shows_on_return = true;
        self.engine_close_window();
    }

    fn engine_close_window(&mut self) {
        let windows = &self.engine_state.windows;
        if let (Some(queue), Some(id)) = (&windows.queue, self.engine_state.out.as_ref().and_then(|out| out.id)) {
            queue.close(id);
        }
        if let Some(out) = &mut self.engine_state.out {
            out.closes = true;
        }
    }

    /// Whether the window of the Engine is to be closed, for a program that draws its windows itself.
    #[doc(hidden)]
    #[must_use]
    pub fn engine_window_closes(&self) -> bool {
        self.engine_state.out.as_ref().is_some_and(|out| out.closes)
    }

    /// The window comes to the front and gets the keyboard.
    pub(in crate::app) fn engine_window_to_front(&mut self) {
        let windows = &self.engine_state.windows;
        if let (Some(queue), Some(id)) = (&windows.queue, self.engine_state.out.as_ref().and_then(|out| out.id)) {
            queue.bring_to_front(id);
        }
    }

    /// The workspace is wanted, as when a game starts: its window comes up if it is down in the taskbar.
    pub(super) fn engine_window_up(&mut self) {
        if self.engine_state.out.as_ref().is_some_and(|out| out.minimized) {
            self.engine_window_to_front();
        }
        engine_ui!(self).request_redraw();
    }

    /// What was asked for in the Engine's window is about the code, so that window gets the keyboard.
    pub(in crate::app) fn engine_code_to_front(&mut self) {
        if self.engine_state.windows.at_work {
            self.engine_code_window_to_front();
        }
    }

    pub(super) fn engine_code_window_to_front(&mut self) {
        if let Some(desktop) = &self.engine_state.windows.desktop {
            desktop.bring_to_front();
        }
    }

    /// Whether the Engine's window looks after the workspace itself. One that nobody sees draws nothing.
    pub(super) fn engine_window_draws(&self) -> bool {
        self.engine_state.out.as_ref().is_some_and(|out| !out.minimized && out.drawn_at.elapsed() < UNSEEN)
    }

    pub(super) fn engine_workspace_bounds(&self) -> Option<Rect> {
        match &self.engine_state.out {
            Some(out) => out.ui.bounds(out.view),
            None => self.engine_state.widget.and_then(|id| self.ui.bounds(id)),
        }
    }

    /// The keyboard goes to the view of the workspace.
    pub(in crate::app) fn engine_take_keyboard(&mut self) {
        let widget = self.engine_state.out.as_ref().map(|out| out.view).or(self.engine_state.widget);
        let ui = engine_ui!(self);
        ui.set_focus(widget);
        ui.request_redraw();
    }

    pub(in crate::app) fn engine_dialog_show(&mut self, window: Mounted) {
        let Some(out) = &mut self.engine_state.out else {
            return self.window_show(window);
        };
        out.dialogs.open(&mut out.ui, window.frame);
        out.ui.set_focus(Some(window.body));
        out.ui.request_redraw();
        if !self.engine_state.windows.at_work {
            self.engine_window_to_front();
        }
    }

    pub(in crate::app) fn engine_dialog_hide(&mut self, window: Mounted) {
        let Some(out) = &mut self.engine_state.out else {
            return self.window_hide(window);
        };
        if out.dialogs.close(&mut out.ui, window.frame) {
            out.ui.request_redraw();
        }
    }

    /// The view of the workspace, and what belongs to it, goes into a Ui for the other window.
    fn engine_goes_out(&mut self) {
        if self.engine_state.out.is_some() {
            return;
        }
        self.engine_color_close();
        self.engine_kind_put_back();
        let id = self.engine_mount();
        let had_shown = self.engine_state.active;
        if !had_shown {
            self.engine_track_dawn_focus();
        }
        self.nav_close_picker();
        let mut ui = Ui::new();
        ui.set_appearance(self.ui.appearance());
        opaque(&self.theme).apply_to_ui_with_fonts(&mut ui);
        let mut out = Box::new(Out::new(ui));
        out.place = self.engine_state.windows.opens_at;
        move_view(&mut self.ui, id, &mut out.ui, out.view);
        self.engine_carry_dialogs(&mut out, false);
        out.ui.set_focus(Some(out.view));
        self.engine_state.out = Some(out);
        self.engine_state.windows.shows_on_return = false;
        self.engine_state.windows.has_keyboard = true;
        if had_shown {
            self.engine_state.active = false;
            self.ui.set_visible(id, false);
            self.shell_set_workspace_mode(WorkspaceMode::Dawn);
            if self.status.message.starts_with("Engine workspace:") {
                self.set_status("", false);
            }
        } else {
            // As when somebody goes there from the code.
            self.engine_apply_dawn_focus();
        }
        self.layout_dirty = true;
        self.ui.request_redraw();
        self.engine_note_place();
    }

    /// The window is gone, and the view of the workspace with all it has goes back into the first one.
    fn engine_comes_back(&mut self) {
        self.engine_color_close();
        self.engine_kind_put_back();
        let Some(mut out) = self.engine_state.out.take() else { return };
        let id = self.engine_mount();
        move_view(&mut out.ui, out.view, &mut self.ui, id);
        if out.has_picker {
            self.nav_forget_picker();
        }
        self.engine_carry_dialogs(&mut out, true);
        let windows = &mut self.engine_state.windows;
        windows.has_keyboard = false;
        windows.at_work = false;
        let shows = std::mem::take(&mut windows.shows_on_return);
        if let Some(wake) = &windows.wake {
            wake.wake();
        }
        if shows && !self.engine_state.active {
            // What was open there stays open, whatever the code shows.
            self.engine_state.dawn_focus = None;
            self.engine_state.active = true;
            if self.dusk_active() {
                self.dusk_leave();
            }
            if self.agentic_is_active() {
                self.agentic_set_active(false);
            }
            self.ui.set_visible(id, true);
            self.ui.set_focus(Some(id));
            self.shell_set_workspace_mode(WorkspaceMode::Engine);
            if let Some(desktop) = &self.engine_state.windows.desktop {
                desktop.bring_to_front();
            }
        } else if !self.should_quit {
            self.set_status("The Engine workspace is back in this window", false);
        }
        self.layout_dirty = true;
        self.ui.request_redraw();
        self.engine_note_place();
    }

    /// The dialogs of the workspace go with it, with all that was chosen and written in them.
    fn engine_carry_dialogs(&mut self, out: &mut Out, back: bool) {
        let (from, to) = if back { (&mut out.ui, &mut self.ui) } else { (&mut self.ui, &mut out.ui) };
        let Some(old) = self.engine_state.publish.take() else { return };
        let is_open = from.get::<FloatingWindow>(old.frame).is_some_and(FloatingWindow::is_open);
        let new = mount_window(to, Self::engine_publish_frame(), PublishForm::new());
        if let (Some(old), Some(new)) = (from.get_mut::<PublishForm>(old.body), to.get_mut::<PublishForm>(new.body)) {
            std::mem::swap(old, new);
        }
        from.remove(old.frame);
        self.engine_state.publish = Some(new);
        if is_open {
            let stack = if back { &mut self.windows } else { &mut out.dialogs };
            stack.open(to, new.frame);
        }
    }

    /// The theme changed, or the system asks for less motion.
    pub(in crate::app) fn engine_window_dress(&mut self) {
        if let Some(out) = &mut self.engine_state.out {
            out.ui.set_appearance(self.ui.appearance());
            opaque(&self.theme).apply_to_ui_with_fonts(&mut out.ui);
            // Another font takes other room.
            out.bar_shown = Default::default();
            out.ui.request_redraw();
        }
    }

    fn engine_window_dropped(&mut self, path: PathBuf) {
        if !path.is_dir() && crate::engine::incoming::is_for_the_project(&path) {
            self.engine_drop_file(path);
        } else {
            self.queue.push(AppAction::OpenFile(path));
        }
    }

    /// A frame of the window, with the keys that come before what they lead to.
    fn engine_window_update(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        self.engine_window_news();
        if self.engine_state.out.is_none() {
            return;
        }
        // From here on it is this window that is asked, also whether its list is open.
        self.engine_state.windows.at_work = true;
        let box_open = self.nav_picker_open();
        let list_due = self.nav_list_due();
        let Some(out) = &mut self.engine_state.out else { return };
        out.drawn_at = Instant::now();
        let own = out.typed_ahead.frame(c.input, box_open, list_due);
        let more = !out.typed_ahead.is_empty();
        // What the other window has still to do is done there.
        let waiting: Vec<_> = self.queue.drain().collect();
        let said = self.status.message.clone();
        match own {
            Some(own) => self.engine_window_frame(&mut with_input(c, &own), dt),
            None => self.engine_window_frame(c, dt),
        }
        let size = vec2(c.viewport.width, c.viewport.height);
        if let Some(wait) = self.start_watch_scene(c, size) {
            c.commands.request_redraw_after(wait);
        }
        let left: Vec<_> = self.queue.drain().collect();
        self.queue.extend(waiting.into_iter().chain(left));
        self.engine_state.windows.at_work = false;
        if more {
            c.commands.request_redraw();
        }
        let is_news = self.ui.needs_redraw()
            || self.layout_dirty
            || self.tabs_dirty
            || self.diagnostics_dirty
            || self.should_quit
            || !self.queue.is_empty()
            || self.status.message != said;
        if is_news && let Some(wake) = &self.engine_state.windows.wake {
            wake.wake();
        }
        if self.should_quit
            && let Some(desktop) = &self.engine_state.windows.desktop
        {
            // One that is down in the taskbar draws no frame, and the program ends with one of them.
            desktop.bring_to_front();
        }
    }

    /// Tells the row at the top of the workspace its keys and where the debugger holds the game.
    pub(super) fn engine_tell_bar(&mut self) {
        let keys = |command: &str| shortcut_for_command_id(command, &self.keybindings.borrow()).map(keys_shown).unwrap_or_default();
        let stop = self.tools.debug.is_game().then(|| self.tools.debug.active_location()).flatten();
        let stopped = stop.filter(|_| self.tools.debug.is_stopped()).and_then(|place| {
            Some(format!("{}, line {}", place.path.file_name()?.to_string_lossy(), place.line + 1))
        });
        let told = Told {
            stopped,
            play: keys("engine.run"),
            pause: keys("engine.pause_resume"),
            save: keys("file.save"),
        };
        if workspace_mut!(self).is_some_and(|view| view.tell(told)) {
            engine_ui!(self).request_redraw();
        }
    }

    fn engine_window_frame(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        self.shell_poll_shortcuts(c.input);
        self.engine_refresh_workspace_data();
        c.commands.set_interface_scale(self.interface_scale);
        let title = self.engine_window_title();
        let project = self.primary_root().as_deref().and_then(|root| root.file_name()).map(|name| name.to_string_lossy().into_owned());
        let problems = self.status_problems();
        let bar_keys = ["view.quick_open", "engine.pop_out"]
            .map(|command| shortcut_for_command_id(command, &self.keybindings.borrow()).map(keys_shown).unwrap_or_default());
        let game = match (self.engine_has_child(), self.engine_state.paused) {
            (false, _) => "Not running",
            (true, true) => "Paused",
            (true, false) => "Playing",
        };
        let Some(out) = &mut self.engine_state.out else { return };
        if out.title != title {
            c.commands.set_title(title.as_str());
            out.title = title;
        }
        out.lay_out(c.viewport.size(), project.unwrap_or_default(), bar_keys);
        out.say(problems, &self.status.message, game);
        self.engine_tell_bar();
        let Some(out) = &mut self.engine_state.out else { return };
        c.update_ui(&mut out.ui, dt);
        self.engine_sync_menus();
        let Some(out) = &mut self.engine_state.out else { return };
        let emitted: Vec<_> = out.ui.drain_actions().collect();
        for (widget, action) in emitted {
            self.engine_window_action(c, widget, &action);
        }
        self.engine_color_tick();
        self.engine_kind_tick();
        if let Some(out) = &mut self.engine_state.out
            && !out.dialogs.is_empty()
        {
            out.dialogs.update(&mut out.ui);
        }
        if self.engine_saves_tick() {
            c.commands.request_redraw_after(Duration::from_millis(100));
        }
        self.engine_take_dropped(c.input.mouse);
        self.engine_tick_workspace();
        let actions: Vec<_> = self.queue.drain().collect();
        for action in actions {
            if matches!(&action, AppAction::RunCommand(id) if canonical_command_id(id) == "view.full_screen") {
                self.engine_window_full_screen(c);
                continue;
            }
            let stays = stays_with_the_engine(&action);
            self.dispatch(action);
            // A list that it opened is in this window, and what is chosen from it comes back here.
            if !stays && !self.nav_picker_open() {
                self.engine_code_to_front();
            }
        }
        self.engine_window_pickers(dt);
        self.ask_tick();
        // A first window that is down in the taskbar hears nothing of the debugger.
        let windows = &self.engine_state.windows;
        if self.engine_state.child.is_some() && windows.code_drawn_at.is_none_or(|at| at.elapsed() > UNSEEN) {
            self.tools_poll(c);
        }
        if let Some(out) = &self.engine_state.out
            && out.ui.needs_redraw()
        {
            c.request_redraw();
        }
        if let Some(after) = self.engine_poll_delay() {
            c.commands.request_redraw_after(after);
        }
    }

    /// The first window looks after the lists as long as it draws.
    fn engine_window_pickers(&mut self, dt: f32) {
        if self.engine_state.out.as_ref().is_some_and(|out| out.has_picker) {
            self.nav_tick(dt);
        }
    }

    fn engine_window_action(&mut self, c: &mut SceneContext<'_>, widget: WidgetId, action: &Action) {
        let Some(out) = &self.engine_state.out else { return };
        if widget == out.bar {
            match action {
                Action::Custom(name) if name == window_action::DRAG => c.commands.drag_window(),
                Action::Custom(name) if name == window_action::MINIMIZE => c.commands.set_minimized(true),
                Action::Custom(name) if name == window_action::MAXIMIZE => c.commands.set_maximized(true),
                Action::Custom(name) if name == window_action::RESTORE => c.commands.set_maximized(false),
                Action::Custom(name) if name == window_action::CLOSE => self.engine_close_window(),
                _ => {}
            }
        } else if widget == out.status.bar {
            if matches!(action, Action::Selected(item) if *item == out.status.problems) {
                self.queue.push(AppAction::ShowBottomTab(BottomTab::Problems));
            }
        } else if widget == out.search {
            self.nav_open_picker(NavPicker::Files);
        } else if widget == out.dock {
            self.engine_dock();
        } else if widget == out.view {
            self.engine_workspace_action(action);
        } else if let Some(picked) = out.menus.picked(widget, action) {
            self.queue.push(picked);
        } else {
            let _ = self.engine_publish_action(widget, action)
                || self.engine_color_action(widget, action)
                || self.engine_kind_action(widget, action)
                || self.ask_answered(widget, action)
                || self.nav_handle_ui_action(widget, action);
        }
    }

    fn engine_window_full_screen(&mut self, c: &mut SceneContext<'_>) {
        if let Some(out) = &mut self.engine_state.out {
            out.full_screen = !out.full_screen;
            c.commands.set_fullscreen(out.full_screen);
        }
    }

    fn engine_window_draw(&mut self, c: &mut SceneContext<'_>, frame: &mut Frame) {
        let Some(out) = &mut self.engine_state.out else { return };
        frame.clear_color = out.ui.theme.window();
        frame.draw_ui(&mut out.ui);
        let Some(view) = out.ui.get::<EngineWorkspaceView>(out.view) else { return };
        view.draw_3d(c.resources.get::<Card>(), frame);
        let timed = view.shows_counts_3d();
        if c.resources.get::<Pipeline3D>().is_some_and(|pipeline| pipeline.time_steps) != timed {
            c.resources.insert(Pipeline3D { time_steps: timed, ..Pipeline3D::default() });
        }
    }

    /// At the end of a frame of the first window: the other one draws if something in it has changed.
    fn engine_window_follow(&self) {
        let Some(out) = &self.engine_state.out else { return };
        let says_else = out.status.message_shown != self.status.message || out.status.problems_shown != self.status_problems();
        if (out.ui.needs_redraw() || says_else)
            && let (Some(queue), Some(id)) = (&self.engine_state.windows.queue, out.id)
        {
            queue.request_redraw(id);
        }
    }

}

/// The view with everything it holds changes places with the empty one that is there.
fn move_view(from: &mut Ui, old: WidgetId, to: &mut Ui, new: WidgetId) {
    if let (Some(old), Some(new)) = (from.get_mut::<EngineWorkspaceView>(old), to.get_mut::<EngineWorkspaceView>(new)) {
        std::mem::swap(old, new);
    }
}

fn with_input<'a>(c: &'a mut SceneContext<'_>, input: &'a InputState) -> SceneContext<'a> {
    SceneContext {
        world: &mut *c.world,
        resources: &mut *c.resources,
        input,
        commands: &mut *c.commands,
        viewport: c.viewport,
        scale_factor: c.scale_factor,
        time: c.time,
        runtime: c.runtime,
        suspended: c.suspended,
        can_return: c.can_return,
    }
}

/// Puts a button of the title bar there.
fn put(ui: &mut Ui, id: WidgetId, position: Vec2, wide: f32) {
    let size = vec2(wide, height::BUTTON);
    ui.set_style(id, Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), position, size, ..Style::default() });
}

impl Out {
    fn new(mut ui: Ui) -> Self {
        let mut bar = TitleBar::new("");
        bar.height = BAR;
        bar.pixel_sized = false;
        bar.window_buttons = !cfg!(target_os = "macos");
        let bar = ui.add(bar);
        ui.set_style(
            bar,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                fill: Fill::Horizontal,
                size: vec2(0.0, BAR),
                ..Style::default()
            },
        );
        let view = ui.add(EngineWorkspaceView::new());
        ui.set_z(view, 1);
        let icon = ui.add(AppIconView::new(mark::ICON.clone(), "Hex"));
        ui.set_z(icon, 2);
        ui.set_style(
            icon,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                position: vec2(space::EDGE, ((BAR - MARK) * 0.5).round()),
                size: Vec2::splat(MARK),
                ..Style::default()
            },
        );
        let search = ui.add(Button::tool("Search").shaped(Shape::Field));
        ui.set_tooltip(search, Some("Search for a file or a scene"));
        let dock = ui.add(Button::tool("Dock Back into Hex").with_variant(Variant::Secondary));
        ui.set_tooltip(dock, Some("Put the Engine back into the window with the code. Closing this window does the same"));
        let mut menus = MainMenu::default();
        for id in [menus.mount(&mut ui), search, dock] {
            ui.set_z(id, 2);
        }
        let mut row = StatusBar::new();
        let problems = row.add_item("", false, true, "Show the problems in the window with the code");
        let message = row.add("", false);
        let scene = [row.add("", true), row.add("", true)];
        let game = row.add("", true);
        let row = ui.add(row);
        ui.set_z(row, 2);
        ui.set_style(
            row,
            Style {
                anchor: Origin::BottomLeft,
                pivot: Some(Origin::BottomLeft),
                fill: Fill::Horizontal,
                size: vec2(0.0, STATUS),
                ..Style::default()
            },
        );
        Self {
            ui,
            view,
            has_picker: false,
            bar,
            menus,
            search,
            dock,
            bar_shown: Default::default(),
            status: StatusRow { bar: row, problems, message, scene, game, problems_shown: (String::new(), Tone::Neutral), message_shown: String::new(), game_shown: "", says: Default::default() },
            dialogs: WindowStack::new(),
            typed_ahead: TypedAhead::default(),
            id: None,
            place: None,
            minimized: false,
            full_screen: false,
            closes: false,
            drawn_at: Instant::now(),
            title: String::new(),
        }
    }

    fn lay_out(&mut self, size: Vec2, project: String, keys: [String; 2]) {
        let wanted = vec2(size.x, (size.y - BAR - STATUS).max(1.0));
        if self.ui.style(self.view).is_some_and(|style| style.size != wanted)
            && let Some(style) = self.ui.style_mut(self.view)
        {
            style.anchor = Origin::TopLeft;
            style.pivot = Some(Origin::TopLeft);
            style.position = vec2(0.0, BAR);
            style.size = wanted;
        }
        let room = self.ui.get::<TitleBar>(self.bar).map_or(0.0, TitleBar::buttons_room);
        let bar = (size, room, project, keys);
        if self.bar_shown != bar {
            self.lay_out_bar(&bar);
            self.bar_shown = bar;
        }
    }

    /// The search in the middle, where it is in the first window too, and the way back beside the buttons of the window.
    fn lay_out_bar(&mut self, (size, room, project, [search_keys, dock_keys]): &(Vec2, f32, String, [String; 2])) {
        let says = if project.is_empty() { "Search".to_owned() } else { format!("Search {project}") };
        for (id, label, keys) in [(self.search, Some(says), search_keys), (self.dock, None, dock_keys)] {
            if let Some(button) = self.ui.get_mut::<Button>(id) {
                if let Some(label) = label {
                    button.label = label;
                }
                button.set_keys(keys.as_str());
            }
        }
        let y = ((BAR - height::BUTTON) * 0.5).round();
        let font = self.ui.font.clone();
        let wide = self.ui.get::<Button>(self.dock).map_or(0.0, |button| button.measure(&font, *size).x).ceil();
        let right = size.x - room - space::GAP - wide;
        put(&mut self.ui, self.dock, vec2(right, y), wide);
        let [least, most] = SEARCH;
        let mut left = space::EDGE + MARK + space::NEAR;
        // The menus that have no room beside the search are in one behind the others.
        let for_menus = right - space::STEP * 2.0 - least - left;
        if let Some(id) = self.menus.widget_id() {
            let wide = self.ui.get::<MenuBar>(id).map_or(0.0, |menus| menus.width_in(&font, for_menus)).ceil();
            let size = vec2(wide, BAR);
            let style = Style { anchor: Origin::TopLeft, pivot: Some(Origin::TopLeft), position: vec2(left, 0.0), size, ..Style::default() };
            self.ui.set_style(id, style);
            left += wide + space::STEP;
        }
        let free = right - space::STEP - left;
        let wide = free.clamp(0.0, most).round();
        let x = ((size.x - wide) * 0.5).min(right - space::STEP - wide).max(left).round();
        put(&mut self.ui, self.search, vec2(x, y), wide);
        self.ui.set_visible(self.search, free >= least);
        self.ui.request_redraw();
    }

    fn say(&mut self, problems: (String, Tone), message: &str, game: &'static str) {
        let says = self.ui.get::<EngineWorkspaceView>(self.view).map(EngineWorkspaceView::says).unwrap_or_default();
        if says != self.status.says {
            if let Some(row) = self.ui.get_mut::<StatusBar>(self.status.bar) {
                for (item, text) in self.status.scene.into_iter().zip(&says) {
                    row.set_text(item, text);
                }
            }
            self.status.says = says;
        }
        let shown = &self.status;
        if (&shown.problems_shown, shown.message_shown.as_str(), shown.game_shown) == (&problems, message, game) {
            return;
        }
        let ink = self.ui.theme.ink_of(problems.1);
        if let Some(row) = self.ui.get_mut::<StatusBar>(self.status.bar) {
            row.set_text(self.status.problems, &problems.0);
            if let Some(item) = row.item_mut(self.status.problems) {
                item.color = Some(ink);
            }
            row.set_text(self.status.message, message);
            row.set_text(self.status.game, game);
        }
        message.clone_into(&mut self.status.message_shown);
        (self.status.problems_shown, self.status.game_shown) = (problems, game);
        self.ui.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::{BAR, Display, first_place, number_of};

    const FIRST: Display = Display { number: 1, at: [0, 0], size: [1920, 1080] };
    const SECOND: Display = Display { number: 2, at: [-3840, -248], size: [3840, 2160] };
    const CODE: [i32; 2] = [900, 500];

    #[test]
    fn the_window_comes_up_where_the_code_isnt() {
        let place = first_place(&[FIRST, SECOND], CODE, None).expect("a place");
        assert!(place.maximized && SECOND.has([place.x, place.y]));
        let other = first_place(&[FIRST, SECOND], [-2000, 300], None).expect("a place");
        assert!(other.maximized && FIRST.has([other.x, other.y]));
        // With one display both have to be seen.
        let alone = first_place(&[FIRST], CODE, None).expect("a place");
        assert!(!alone.maximized);
        assert_eq!((alone.x + alone.width as i32, alone.y + alone.height as i32), (1920, 1080));
        assert_eq!(first_place(&[], CODE, None), None);
    }

    #[test]
    fn it_comes_up_where_it_was_let_go() {
        let there = first_place(&[FIRST, SECOND], CODE, Some([-1000, 700])).expect("a place");
        assert!(there.maximized && SECOND.has([there.x, there.y]));
        let beside = first_place(&[FIRST, SECOND], CODE, Some([1700, 300])).expect("a place");
        assert!(!beside.maximized);
        assert_eq!((beside.x + beside.width as i32 / 2, beside.y + BAR as i32 / 2), (1700, 300));
    }

    #[test]
    fn a_display_has_the_number_of_its_name() {
        assert_eq!(number_of(r"\\.\DISPLAY12"), Some(12));
        assert_eq!(number_of("Built-in"), None);
        assert_eq!(number_of(""), None);
    }
}
