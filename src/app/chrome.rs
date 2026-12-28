//! The window chrome of Hex 3 that `HexApp` keeps beside the workbench and the shell owner's
//! top bar (mark, menus, title, mode pills and notice cards are `shell/`'s):
//!
//! * the slim `Problems` / `Output` / `Terminal` strip above the status bar while the panel is closed;
//! * the work indicator (C# `HasRunningTask`): a status item and the taskbar's busy bar while a
//!   task of the host runs;
//! * what the engine knows about the window (maximized, bounds) mirrored onto the title bar, the
//!   operating system's title and the bounds file;
//! * the place of the start screen;
//! * the start-up requests of the command line that need the workbench (`--diff`, `--face`).

use std::path::Path;

use glam::Vec2;
use horizon::desktop::{
    AttentionProgress, BackdropKind, DesktopCommandQueue, DesktopSnapshot, FrameAppearance,
    WindowBounds,
};
use horizon::prelude::*;
use horizon_graphics::Font;
use horizon_layout::{Fill, Style};
use horizon_ui::panels::{StatusBar, TitleBar};
use horizon_ui::{Action, Ui, Widget, WidgetId};

use super::file_views::{FileViews, show_views};
use super::{HexApp, STATUS_BAR_H};
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::dock::DockWorkbenchHost;
use crate::dusk_mode::DuskFace;
use horizon_ui::look::files::kind_of;
use horizon_ui::look::parts::{Joins, Variant};
use horizon_ui::choices::SegmentedControl;
use horizon_ui::controls::{Button, Rail, Shape, Tool, Toolbar};
use horizon_ui::lists::TabStripView;
use horizon_ui::look::{Icon, height, line, space, text};
use horizon_ui::theme::Tone;
use crate::settings::{GO_BACK, GO_FORWARD, keys_shown};
use crate::tools::time_travel::TimeTravel;

/// The slim panel strip above the status bar, in the UI's units.
pub(super) const STRIP_H: f32 = crate::dock::COLLAPSED_BOTTOM_STRIP_HEIGHT;
/// How long the window may stay still before its bounds are written down.
const BOUNDS_SETTLE: f32 = 0.75;

/// Per-instance chrome state held by [`HexApp`]. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct ChromeState {
    built: bool,
    strip: Vec<(StripWord, WidgetId)>,
    strip_expand: Option<WidgetId>,
    strip_shown: bool,
    /// What the words of the strip were last written for.
    strip_says: Option<([usize; 7], &'static str)>,
    work_slot: Option<usize>,
    work_text: String,
    taskbar_busy: bool,
    steps_poll: f32,
    /// What the taskbar and Alt+Tab say, and the same while it is put together, so that no frame needs new memory for it.
    title_sent: String,
    title_next: String,
    maximized: bool,
    pub(super) full_screen: bool,
    /// What the window is to be told.
    full_screen_wanted: Option<bool>,
    bounds_seen: Option<(WindowBounds, bool)>,
    bounds_wait: f32,
    bounds_dirty: bool,
    /// Whether the right dock was last shown for the layout designer (`None`: never decided).
    props_for_designer: Option<bool>,
    /// The Command Center and the tab toolbar: their buttons, and whether they are on show.
    bars: Bars,
    center_key: Option<[u32; 8]>,
    toolbar_key: Option<([u32; 4], [bool; 5], Option<(FileViews, usize)>)>,
    /// Paint-only ground layer behind all four modes (`Dawn`, `Engine`, `Agentic`, `Dusk`), so that nothing is left unpainted.
    body_ground: Option<WidgetId>,
    /// The Windows backdrop and the frame's dark mode last asked of the window: `(kind, dark)`.
    backdrop_sent: Option<(BackdropKind, bool)>,
}

/// A tab of the panel below, and a word of the strip that is left of it while it is closed. Tests are in the side bar, but
/// how they went belongs here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StripWord {
    Panel(BottomTab),
    Tests,
}

/// All of them, from the left.
pub(super) const STRIP: [StripWord; 5] = [
    StripWord::Panel(BottomTab::Terminal),
    StripWord::Panel(BottomTab::Problems),
    StripWord::Panel(BottomTab::Output),
    StripWord::Panel(BottomTab::DebugConsole),
    StripWord::Tests,
];

impl StripWord {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Panel(tab) => tab.label(),
            Self::Tests => "Tests",
        }
    }

    /// What a press on it does.
    pub(super) fn action(self) -> AppAction {
        match self {
            Self::Panel(tab) => AppAction::ShowBottomTab(tab),
            Self::Tests => AppAction::RunCommand("test.explorer".to_owned()),
        }
    }
}

/// The Command Center's buttons on the title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CenterItem {
    Back,
    Forward,
    Search,
}

/// Paint-only workspace ground filling the body region behind all four modes (`Dawn`, `Engine`,
/// `Agentic`, `Dusk`). Uses translucent alpha only when a live native compositor backdrop is
/// active; otherwise stays 100% opaque so no Win32 white client rect ever bleeds through margins.
struct BodyGround {
    backdrop_translucent: bool,
    /// How high the strip of the closed panel is at its end, which has a line above it.
    strip: f32,
}

impl horizon_ui::Widget for BodyGround {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut horizon_ui::Paint<'_>) {
        let base = ctx.theme.panel();
        let fill = if self.backdrop_translucent {
            let alpha = if ctx.theme.is_dark() { 0.42 } else { 0.52 };
            base.with_alpha(alpha)
        } else {
            base.with_alpha(1.0)
        };
        ctx.canvas.fill_rect(ctx.bounds, fill);
        if self.strip > 0.0 {
            let line = Rect::new(ctx.bounds.x, ctx.bounds.bottom() - self.strip, ctx.bounds.width, line::THIN);
            ctx.canvas.fill_rect(line, ctx.theme.line());
        }
    }
}

/// The buttons at the right end of the tab row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolItem {
    Split,
    /// Whether a scene or prefab is seen beside its text.
    Preview,
    /// Shown for an open scene or prefab, beside Run.
    OpenInEngine,
    Run,
    RunMenu,
}

impl ToolItem {
    /// The word on a button that is only there for the text of a scene or prefab. In a narrow row it has only its icon.
    const fn for_scenes(self) -> Option<&'static str> {
        match self {
            Self::Preview => Some("Preview"),
            Self::OpenInEngine => Some("Open in Engine"),
            Self::Split | Self::Run | Self::RunMenu => None,
        }
    }
}

/// The Command Center and the tab toolbar: their buttons, and whether they are on show.
#[derive(Default)]
struct Bars {
    center: Vec<(CenterItem, WidgetId)>,
    center_shown: bool,
    toolbar: Vec<(ToolItem, WidgetId)>,
    /// The tools for a program that is debugged. While there are any they take the place of the others.
    debug: Option<WidgetId>,
    /// The tools for a comparison. While there are any they take the place of the usual ones, to the left of the debugger's.
    compare: Option<WidgetId>,
    /// The ways to look at the file, for one that has more than its text.
    views: Option<WidgetId>,
    toolbar_shown: bool,
    /// The row has no room for more than their icons.
    is_narrow: bool,
    /// The row has room for the tools of a comparison beside those of the debugger, both with their words.
    is_wide: bool,
}

/// The field that opens Quick Open is as wide as this, or as there is room for.
const SEARCH_MAX: f32 = 420.0;
const SEARCH_MIN: f32 = 160.0;
/// The same in a window that is narrower than [`NARROW`].
const SEARCH_NARROW: f32 = 280.0;
const NARROW: f32 = 1100.0;
const SEARCH_ALL: &str = "Search files, symbols and commands";
/// A row of tabs without room for the buttons beside them, and without room for the tools of the debugger, which are needed
/// more. In a row narrower than the last one these are only icons.
const ROW_MIN: f32 = 420.0;
const ROW_MIN_DEBUGGING: f32 = 330.0;
const ROW_NARROW: f32 = 760.0;
const ROW_WIDE: f32 = 1150.0;
/// Where the Command Center and the tab toolbar stand among the widgets of the window.
const BARS_Z: i32 = 10;

/// Sets what a widget is placed at when it isn't already, so a steady chrome does not ask for a
/// layout every frame.
fn place(ui: &mut Ui, id: WidgetId, position: Vec2, size: Vec2) {
    if let Some(style) = ui.style(id) {
        if style.position == position
            && style.size == size
            && style.fill == Fill::None
            && style.anchor == Origin::TopLeft
        {
            return;
        }
    }
    ui.set_style(
        id,
        Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            position,
            size,
            ..Style::default()
        },
    );
}

impl HexApp {
    /// True when any full-window mode (Agentic, Dusk, Engine) covers the Dawn workbench.
    pub(super) fn mode_covers_workbench(&self) -> bool {
        self.agentic_is_active() || self.dusk_covers_workbench() || self.engine_covers_workbench()
    }

    /// The room the panel strip takes above the status bar: nothing while the panel is open.
    pub(super) fn chrome_strip_height(&self) -> f32 {
        if self.bottom_visible || self.dawn_chrome_hidden() || self.mode_covers_workbench() {
            0.0
        } else {
            STRIP_H
        }
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Build                                                                                    */
    /* ---------------------------------------------------------------------------------------- */

    /// Makes the widgets of the top bar and the panel strip. Called once by `build_ui`, after the
    /// title bar and the menu bar exist and before the status bar is made.
    pub(super) fn chrome_build(&mut self) {
        if self.chrome.built {
            return;
        }
        self.chrome.built = true;

        // The panel strip.
        self.chrome.strip.clear();
        for word in STRIP {
            let id = self.ui.add(Button::tool(word.label()).shaped(Shape::Word));
            self.chrome.strip.push((word, id));
        }
        let expand = self.ui.add(Button::icon_tool(Icon::ARROW_UP));
        self.ui.set_tooltip(expand, Some("Open Panel"));
        self.chrome.strip_expand = Some(expand);
        self.chrome.strip_shown = true;
        self.chrome_build_bars();
    }

    /// The Command Center on the title bar and the toolbar of the tab row, hidden until laid out.
    fn chrome_build_bars(&mut self) {
        let center = [
            (CenterItem::Back, Button::icon_tool(Icon::ARROW_LEFT), format!("Go Back ({GO_BACK})")),
            (CenterItem::Forward, Button::icon_tool(Icon::ARROW_RIGHT), format!("Go Forward ({GO_FORWARD})")),
            (
                CenterItem::Search,
                Button::tool(SEARCH_ALL).shaped(Shape::Field),
                "Quick Open".to_owned(),
            ),
        ];
        for (item, button, tip) in center {
            let id = self.chrome_add_button(button, &tip);
            self.chrome.bars.center.push((item, id));
        }
        let run = Button::tool("Run").with_sign(Icon::PLAY).with_variant(Variant::Go).joined(Joins::Right);
        let tools = [
            (ToolItem::Split, Button::icon_tool(Icon::SPLIT), "Split Editor"),
            (
                ToolItem::Preview,
                Button::tool("Preview").with_sign(Icon::EYE),
                "Show what this text looks like beside it",
            ),
            (
                ToolItem::OpenInEngine,
                Button::tool("Open in Engine").with_sign(Icon::PACKAGE),
                "Edit this scene or prefab in the Engine",
            ),
            (ToolItem::Run, run, "Run"),
            (
                ToolItem::RunMenu,
                Button::default().that_opens().with_variant(Variant::Go).joined(Joins::Left),
                "Run and Debug options",
            ),
        ];
        for (item, button, tip) in tools {
            let id = self.chrome_add_button(button, tip);
            self.chrome.bars.toolbar.push((item, id));
        }
        let [debug, compare] = [(); 2].map(|()| self.ui.add(Toolbar::default()));
        self.chrome.bars.debug = Some(debug);
        self.chrome.bars.compare = Some(compare);
        let views = self.ui.add(SegmentedControl::new(Vec::new()).with_name("View of the file"));
        self.chrome.bars.views = Some(views);
        let time_travel = self.ui.add(TimeTravel::new());
        self.tools_state.panel_ids.time_travel = Some(time_travel);
        for id in [debug, compare, views, time_travel] {
            self.ui.set_z(id, BARS_Z);
            place(&mut self.ui, id, Vec2::ZERO, Vec2::ZERO);
            self.ui.set_visible(id, false);
        }
        self.chrome_show_keys();
    }

    #[cfg(test)]
    pub(super) fn chrome_search_button(&self) -> WidgetId {
        self.chrome.bars.center.iter().find(|(item, _)| *item == CenterItem::Search).expect("the search").1
    }

    /// Writes the keys that these buttons have now on them and into their tooltips.
    pub(super) fn chrome_show_keys(&mut self) {
        let center = |item| self.chrome.bars.center.iter().find(|(known, _)| *known == item).map(|(_, id)| *id);
        let tool = |item| self.chrome.bars.toolbar.iter().find(|(known, _)| *known == item).map(|(_, id)| *id);
        let buttons = [
            (center(CenterItem::Search), "Quick Open ({keys})", "view.quick_open", true),
            (tool(ToolItem::Run), "Run ({keys})", "debug.continue", true),
            (tool(ToolItem::Split), "Split Editor ({keys})", "editor.split", false),
        ];
        for (id, tip, command, on_it) in buttons {
            let Some(id) = id else { continue };
            self.ui.set_tooltip(id, Some(&self.with_keys(tip, command)));
            let keys = if on_it { self.with_keys("{keys}", command) } else { String::new() };
            if let Some(button) = self.ui.get_mut::<Button>(id) {
                button.set_keys(keys);
            }
        }
        (self.chrome.center_key, self.chrome.toolbar_key) = (None, None);
        self.layout_dirty = true;
    }

    /// Gives the row of tabs the tools for the program that is debugged. With none of them the usual buttons are back.
    pub(super) fn chrome_show_debug_tools(&mut self, tools: Vec<Tool>) {
        self.chrome_show_tools(self.chrome.bars.debug, tools);
    }

    /// The same for the comparison in the window.
    pub(super) fn chrome_show_compare_tools(&mut self, tools: Vec<Tool>) {
        self.chrome_show_tools(self.chrome.bars.compare, tools);
    }

    fn chrome_show_tools(&mut self, bar: Option<WidgetId>, tools: Vec<Tool>) {
        let Some(id) = bar else {
            return;
        };
        if self.ui.get::<Toolbar>(id).is_none_or(|bar| bar.tools() == tools) {
            return;
        }
        if let Some(bar) = self.ui.get_mut::<Toolbar>(id) {
            bar.set_tools(tools);
        }
        self.chrome.toolbar_key = None;
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    /// Where the tools of the debugger are, nowhere without a program that is debugged.
    #[cfg(test)]
    pub(super) fn chrome_debug_tools_place(&self) -> Rect {
        let bar = self.chrome.bars.debug.filter(|id| self.ui.is_visible(*id));
        bar.and_then(|id| self.ui.bounds(id)).unwrap_or(Rect::ZERO)
    }

    /// Where the tools of the comparison are, nowhere without one in the window.
    pub(super) fn chrome_compare_tools_place(&self) -> Rect {
        let bar = self.chrome.bars.compare.filter(|id| self.ui.is_visible(*id));
        bar.and_then(|id| self.ui.bounds(id)).unwrap_or(Rect::ZERO)
    }

    /// What they are, as long as they are on show.
    #[cfg(test)]
    pub(super) fn chrome_compare_tools(&self) -> &[Tool] {
        let bar = self.chrome.bars.compare.filter(|id| self.ui.is_visible(*id));
        bar.and_then(|id| self.ui.get::<Toolbar>(id)).map_or(&[], Toolbar::tools)
    }

    /// Whether the row of tabs has only room for the icons of a comparison's tools.
    pub(super) fn chrome_compare_is_narrow(&self) -> bool {
        self.chrome.bars.is_narrow || (self.chrome_has_tools(self.chrome.bars.debug) && !self.chrome.bars.is_wide)
    }

    fn chrome_has_tools(&self, bar: Option<WidgetId>) -> bool {
        bar.and_then(|id| self.ui.get::<Toolbar>(id)).is_some_and(|bar| !bar.tools().is_empty())
    }

    /// Whether the row of tabs has only room for the icons of the debugger's tools.
    pub(super) const fn chrome_row_is_narrow(&self) -> bool {
        self.chrome.bars.is_narrow
    }

    fn chrome_add_button(&mut self, button: Button, tip: &str) -> WidgetId {
        let id = self.ui.add(button);
        self.ui.set_z(id, BARS_Z);
        self.ui.set_tooltip(id, Some(&keys_shown(tip)));
        self.ui.set_visible(id, false);
        id
    }

    fn chrome_show_bar(&mut self, ids: Vec<WidgetId>, shown: bool) {
        for id in ids {
            self.ui.set_visible(id, shown);
        }
    }

    /// Places the Command Center on the title bar between the menu and the mode pills, and the
    /// tab toolbar at the right end of the tab row `tab_rect` (nothing while the tab row is away).
    pub(super) fn chrome_layout_bars(&mut self, size: Vec2, tab_rect: Rect) {
        if self.chrome.bars.center.is_empty() {
            return;
        }
        self.chrome_layout_center(size);
        self.chrome_layout_toolbar(tab_rect);
    }

    fn chrome_center_ids(&self) -> Vec<WidgetId> {
        self.chrome.bars.center.iter().map(|&(_, id)| id).collect()
    }

    fn chrome_layout_center(&mut self, size: Vec2) {
        let (Some(bar_id), Some(menu_id)) = (self.title_bar, self.menu_bar) else {
            return;
        };
        let metrics = self
            .ui
            .get::<TitleBar>(bar_id)
            .map(|bar| (bar.buttons_room(), bar.bar_height()));
        // The menu stands on the title bar when the shell put it there (the plain frame).
        let menu_end = self
            .ui
            .style(menu_id)
            .filter(|style| style.size.x > 0.0 && style.position.y == 0.0)
            .map(|style| style.position.x + style.size.x);
        let (Some((room, height)), Some(menu_end)) = (metrics, menu_end) else {
            if self.chrome.bars.center_shown {
                self.chrome.bars.center_shown = false;
                let ids = self.chrome_center_ids();
                self.chrome_show_bar(ids, false);
            }
            return;
        };

        let ws_name = self
            .primary_root()
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty());
        let ws_hash: u32 = ws_name
            .as_deref()
            .unwrap_or("")
            .bytes()
            .fold(2166136261u32, |h, b| {
                h.wrapping_mul(16777619) ^ u32::from(b)
            });
        let pills_w = self.shell_mode_pills_width();
        // Back and Forward go through places in the code.
        let has_arrows = !self.mode_covers_workbench();
        let key = [
            size.x.round().to_bits(),
            size.y.round().to_bits(),
            room.round().to_bits(),
            height.round().to_bits(),
            menu_end.round().to_bits(),
            pills_w.round().to_bits(),
            ws_hash,
            u32::from(has_arrows),
        ];
        if self.chrome.center_key == Some(key) {
            return;
        }
        self.chrome.center_key = Some(key);

        let left_limit = menu_end + space::STEP;
        let right_limit = size.x - (room + pills_w + space::STEP);
        let arrows = if has_arrows { height::BUTTON * 2.0 + space::TIGHT + space::GAP } else { 0.0 };
        let avail = right_limit - left_limit - arrows;
        if avail < SEARCH_MIN {
            if self.chrome.bars.center_shown {
                self.chrome.bars.center_shown = false;
                let ids = self.chrome_center_ids();
                self.chrome_show_bar(ids, false);
            }
            return;
        }
        let most = if size.x < NARROW { SEARCH_NARROW } else { SEARCH_MAX };
        let wide = avail.clamp(SEARCH_MIN, most);
        // The field is in the middle of the window, where it stays in every workspace, unless the menus or the tabs of the
        // workspaces need the room.
        let search_x = ((size.x - wide) * 0.5).min(right_limit - wide).max(left_limit + arrows).round();
        let y = ((height - height::BUTTON) * 0.5).max(0.0).round();
        let long = ws_name.map_or_else(|| SEARCH_ALL.to_owned(), |name| format!("Search {name}"));
        let has_room = self.ui.font.measure(&long, text::NAME).x + space::GAP * 2.0 <= wide;
        let said = if has_room { long.as_str() } else { "Search" };
        for (item, id) in self.chrome.bars.center.clone() {
            let (x, width, shown) = match item {
                CenterItem::Back => (search_x - arrows, height::BUTTON, has_arrows),
                CenterItem::Forward => (search_x - space::GAP - height::BUTTON, height::BUTTON, has_arrows),
                CenterItem::Search => (search_x, wide, true),
            };
            if item == CenterItem::Search
                && self.ui.get::<Button>(id).is_some_and(|button| button.label != said)
                && let Some(button) = self.ui.get_mut::<Button>(id)
            {
                said.clone_into(&mut button.label);
            }
            place(&mut self.ui, id, vec2(x, y), vec2(width, height::BUTTON));
            self.ui.set_visible(id, shown);
        }
        self.chrome.bars.center_shown = true;
    }

    fn chrome_layout_toolbar(&mut self, tab_rect: Rect) {
        let tab_bar_on = self
            .workbench_host
            .and_then(|id| self.ui.get::<DockWorkbenchHost>(id))
            .is_some_and(|wb| wb.show_tab_bar);
        self.chrome.bars.is_narrow = tab_rect.width < ROW_NARROW;
        self.chrome.bars.is_wide = tab_rect.width >= ROW_WIDE;
        let debug = self.chrome.bars.debug;
        let is_debugging = self.chrome_has_tools(debug);
        let compare = self.chrome.bars.compare;
        let is_comparing = self.chrome_has_tools(compare);
        // The debugger's tools are needed more.
        let has_compare = is_comparing && !(is_debugging && self.chrome.bars.is_narrow);
        let least = if is_debugging { ROW_MIN_DEBUGGING } else { ROW_MIN };
        let shown = tab_bar_on
            && !self.dawn_chrome_hidden()
            && !self.mode_covers_workbench()
            && !self.designer_covers_editor()
            && tab_rect.height > 8.0
            && tab_rect.width >= least;
        let entity_open = self.module_enabled(crate::modules::ModuleId::Engine)
            && self
                .editor
                .active_tab()
                .filter(|tab| !tab.is_diff())
                .and_then(|tab| tab.path())
                .is_some_and(|path| kind_of(path).0.is_scene());
        let tkey = (
            [
                tab_rect.x.round().to_bits(),
                tab_rect.y.round().to_bits(),
                tab_rect.width.round().to_bits(),
                tab_rect.height.round().to_bits(),
            ],
            [shown, entity_open, is_debugging, is_comparing, self.engine_side_is_on()],
            // In a narrow row the debugger needs the room more.
            self.file_views().filter(|_| shown && !is_comparing && !(is_debugging && self.chrome.bars.is_narrow)),
        );
        let views = self.chrome.bars.views.zip(tkey.2);
        if self.chrome.toolbar_key == Some(tkey) {
            return;
        }
        self.chrome.toolbar_key = Some(tkey);
        if !shown {
            if self.chrome.bars.toolbar_shown {
                self.chrome.bars.toolbar_shown = false;
                let ids = self.chrome.bars.toolbar.iter().map(|&(_, id)| id).chain(debug).chain(compare).chain(self.chrome.bars.views).collect();
                self.chrome_show_bar(ids, false);
            }
            if let Some(wb_id) = self.workbench_host
                && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
            {
                let _ = wb.set_tab_trailing_reserve(0.0);
            }
            return;
        }
        let font = self.ui.font.clone();
        let y = (tab_rect.y + (tab_rect.height - height::BUTTON) * 0.5).round();
        let mut right = tab_rect.right() - space::GAP;
        for id in debug.filter(|_| is_debugging).into_iter().chain(compare.filter(|_| has_compare)) {
            let size = self.ui.get::<Toolbar>(id).map_or(Vec2::ZERO, |bar| bar.measure(&font, Vec2::INFINITY));
            right -= size.x;
            place(&mut self.ui, id, vec2(right.round(), y), size);
            right -= space::EDGE;
        }
        for (item, id) in self.chrome.bars.toolbar.clone().into_iter().rev() {
            if is_debugging || is_comparing || (item.for_scenes().is_some() && !entity_open) {
                continue;
            }
            if item == ToolItem::Preview {
                let is_on = self.engine_side_is_on();
                Button::select(&mut self.ui, id, is_on);
            }
            if let Some(word) = item.for_scenes() {
                let word = if self.chrome.bars.is_narrow { "" } else { word };
                if self.ui.get::<Button>(id).is_some_and(|button| button.label != word)
                    && let Some(button) = self.ui.get_mut::<Button>(id)
                {
                    word.clone_into(&mut button.label);
                }
            }
            let width = self.ui.get::<Button>(id).map_or(0.0, |button| button.width(&font));
            right -= width;
            place(&mut self.ui, id, vec2(right.round(), y), vec2(width, height::BUTTON));
            // Run and its arrow are one piece.
            right -= if item == ToolItem::RunMenu { space::HAIR } else { space::TIGHT };
        }
        if let Some((id, (kind, chosen))) = views {
            let is_narrow = self.chrome.bars.is_narrow;
            let mut width = 0.0;
            let items = self.file_view_items(kind, is_narrow);
            if let Some(control) = self.ui.get_mut::<SegmentedControl>(id) {
                show_views(control, items, chosen, is_narrow);
                width = control.measure(&font, Vec2::INFINITY).x;
            }
            right -= width + space::TIGHT;
            place(&mut self.ui, id, vec2(right.round(), y), vec2(width, height::BUTTON));
            right -= space::NEAR;
        }
        if let Some(id) = self.chrome.bars.views {
            self.ui.set_visible(id, views.is_some());
        }
        let reserve = (tab_rect.right() - right + space::INNER).max(0.0);
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
        {
            let _ = wb.set_tab_trailing_reserve(reserve);
        }
        self.chrome.bars.toolbar_shown = true;
        for &(item, id) in &self.chrome.bars.toolbar {
            let has_room = !is_debugging && !is_comparing;
            self.ui.set_visible(id, has_room && (item.for_scenes().is_none() || entity_open));
        }
        for (bar, is_shown) in [(debug, is_debugging), (compare, has_compare)] {
            if let Some(id) = bar {
                self.ui.set_visible(id, is_shown);
            }
        }
    }

    /// Adds the work indicator to the status bar being built (left cluster, hidden until a task
    /// runs) and remembers its slot.
    pub(super) fn chrome_add_work_item(&mut self, bar: &mut StatusBar) {
        let slot = bar.add_item("", false, false, "Hex works on this in the background");
        if let Some(item) = bar.item_mut(slot) {
            item.visible = false;
        }
        self.chrome.work_slot = Some(slot);
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Layout                                                                                   */
    /* ---------------------------------------------------------------------------------------- */

    /// Puts the panel strip above the status bar. `left` is where the workbench starts (the
    /// frame's inset plus the activity bar), `bottom` the room the frame keeps under the status bar.
    pub(super) fn chrome_layout(&mut self, size: Vec2, left: f32, bottom: f32) {
        if !self.chrome.built {
            return;
        }
        let font = self.ui.font.clone();
        let shown =
            !self.bottom_visible && !self.dawn_chrome_hidden() && !self.mode_covers_workbench();
        let y = size.y - STATUS_BAR_H - bottom - STRIP_H + ((STRIP_H - height::BUTTON) * 0.5).round();
        let mut x = left + space::EDGE - space::GAP;
        for &(_, id) in &self.chrome.strip.clone() {
            self.ui.set_visible(id, shown);
            let wide = self.ui.get::<Button>(id).map_or(0.0, |button| button.width(&font));
            place(&mut self.ui, id, vec2(x, y), vec2(wide, height::BUTTON));
            x += wide;
        }
        if let Some(expand) = self.chrome.strip_expand {
            self.ui.set_visible(expand, shown);
            let at = (size.x - space::NEAR - height::BUTTON).max(x);
            place(&mut self.ui, expand, vec2(at, y), Vec2::splat(height::BUTTON));
        }
        self.chrome.strip_shown = shown;
    }

    /// How far above the window's bottom edge a floating card ends, so it clears the status bar
    /// and the strip the closed bottom panel leaves.
    pub(super) fn chrome_float_floor(&self) -> f32 {
        let strip = if self.chrome.strip_shown {
            STRIP_H
        } else {
            0.0
        };
        self.shell_frame_insets().bottom + STATUS_BAR_H + strip
    }

    /// Puts the start screen where the editor would be.
    pub(super) fn chrome_layout_welcome(&mut self, body: Rect) {
        // Show it again after a mode that covered it: leaving the mode mounts nothing itself.
        let show = !self.mode_covers_workbench() && self.welcome_belongs_in_center() && !self.dock.bottom_maximized();
        self.welcome.set_visible(&mut self.ui, show);
        if show && !body.is_empty() && let Some(root) = self.welcome.root() {
            place(&mut self.ui, root, vec2(body.x, body.y), vec2(body.width, body.height));
        }
        self.start_comes_or_goes(show);
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Per frame                                                                                */
    /* ---------------------------------------------------------------------------------------- */

    /// Places the full-body ground layer behind `workbench_host`, `activity_bar`, `Engine`,
    /// `Agentic`, and `Dusk` so zero unpainted `alpha = 0` margins exist in any mode.
    pub(super) fn chrome_layout_body_ground(
        &mut self,
        size: Vec2,
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    ) {
        let ground = match self.chrome.body_ground {
            Some(id) => id,
            None => {
                let id = self.ui.add(BodyGround {
                    backdrop_translucent: self.theme.backdrop_translucent(),
                    strip: 0.0,
                });
                // Above the frame of the theme Windows Aero (-100), below all mode widgets and activity rail (0).
                self.ui.set_z(id, -50);
                self.chrome.body_ground = Some(id);
                id
            }
        };
        let translucent = self.theme.backdrop_translucent();
        let strip = self.chrome_strip_height();
        if let Some(widget) = self.ui.get_mut::<BodyGround>(ground) {
            widget.backdrop_translucent = translucent;
            widget.strip = strip;
        }
        let width = (size.x - left - right).max(0.0);
        let height = (size.y - top - STATUS_BAR_H - bottom).max(0.0);
        let show = width > 0.0 && height > 0.0;
        self.ui.set_visible(ground, show);
        if show {
            place(
                &mut self.ui,
                ground,
                vec2(left.round(), top.round()),
                vec2(width.ceil(), height.ceil()),
            );
        }
    }

    /// The title bar, the activity bar and the line of status have one color, which lets the desktop through where the theme
    /// does.
    pub(super) fn chrome_sync_activity_surface(&mut self) {
        let translucent = self.theme.backdrop_translucent();
        if let Some(widget) = self
            .chrome
            .body_ground
            .and_then(|id| self.ui.get_mut::<BodyGround>(id))
        {
            widget.backdrop_translucent = translucent;
        }
        let color = self.ui.theme.bar();
        // Keep bottom status bar crisp and legible over bright wallpapers on Windows Acrylic.
        let status_color = translucent.then(|| color.with_alpha(if self.ui.theme.is_dark() { 0.80 } else { 0.82 }));
        if let Some(bar) = self
            .status_bar
            .and_then(|id| self.ui.get_mut::<StatusBar>(id))
        {
            bar.color = status_color;
            bar.hairline = false;
        }
        // The decorated frame paints behind the title bar itself.
        if !self.shell_frame_decorated()
            && let Some(bar) = self.title_bar.and_then(|id| self.ui.get_mut::<TitleBar>(id))
        {
            bar.color = Some(color);
            bar.hairline = false;
        }
    }

    /// What the engine says about the window, mirrored onto the title bar, the operating
    /// system's title and the bounds file.
    pub(super) fn chrome_sync_window(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        self.shell_share_title_bar(c);
        if let Some(on) = self.chrome.full_screen_wanted.take() {
            c.commands.set_fullscreen(on);
        }
        let snapshot = c.resources.get::<DesktopSnapshot>();
        if let Some(snap) = snapshot {
            self.chrome.full_screen = snap.fullscreen;
            if snap.maximized != self.chrome.maximized {
                self.chrome.maximized = snap.maximized;
                if let Some(bar) = self
                    .title_bar
                    .and_then(|id| self.ui.get_mut::<TitleBar>(id))
                {
                    bar.set_maximized(snap.maximized);
                }
                self.layout_dirty = true;
            }
            // The normal bounds and the maximized flag, written once they stop changing.
            let now = (snap.bounds, snap.maximized);
            if self.chrome.bounds_seen != Some(now) {
                if self.chrome.bounds_seen.is_some() {
                    self.chrome.bounds_dirty = true;
                }
                self.chrome.bounds_seen = Some(now);
                self.chrome.bounds_wait = 0.0;
            } else if self.chrome.bounds_dirty {
                self.chrome.bounds_wait += dt;
                if self.chrome.bounds_wait >= BOUNDS_SETTLE {
                    self.chrome.bounds_dirty = false;
                    if let Some(queue) = c.resources.get::<DesktopCommandQueue>() {
                        queue.save_bounds();
                    }
                }
            }
        }

        // The Appearance material (C# `Material`): on Windows, `acrylic` / `mica` (or selecting
        // the `Windows Acrylic` / `Windows Acrylic Light` theme) ask DWM for the native system
        // backdrop unless Reduce Transparency is on.
        let effective = {
            let s = self.settings.borrow();
            crate::settings::appearance::effective_material_for_theme(&s.material, &s.theme)
        };
        let backdrop = if self.preferences_reduce_transparency() {
            BackdropKind::None
        } else {
            match effective {
                "acrylic" => BackdropKind::Acrylic,
                "mica" => BackdropKind::Mica,
                _ => BackdropKind::None,
            }
        };
        let wanted = (backdrop, self.ui.theme.is_dark());
        if self.chrome.backdrop_sent != Some(wanted) {
            if let Some(queue) = c.resources.get::<DesktopCommandQueue>() {
                queue.request_backdrop(wanted.0);
                queue.set_frame_appearance(FrameAppearance::from_dark(wanted.1));
                self.chrome.backdrop_sent = Some(wanted);
            }
        }

        // Apply runtime backdrop translucency ONLY when the window swapchain reports a live DWM
        // backdrop; otherwise keep all theme surfaces rich, crisp, and 100% opaque.
        let backdrop_active = snapshot.is_some_and(|snap| snap.backdrop_active);
        if self.theme.is_backdrop_active() != backdrop_active {
            let material = self.settings.borrow().material.clone();
            let reduce = self.preferences_reduce_transparency();
            let before_translucent = self.theme.backdrop_translucent();
            self.theme.set_backdrop_active(backdrop_active);
            self.theme
                .apply_backdrop_alphas(&material, self.window_focused, reduce);
            if self.theme.backdrop_translucent() != before_translucent {
                self.theme.apply_to_ui(&mut self.ui);
                self.engine_window_dress();
                self.chrome_sync_activity_surface();
                self.ui.request_redraw();
            }
        }

        self.chrome_sync_window_title(c);
    }

    pub(super) fn chrome_toggle_full_screen(&mut self) {
        let on = !self.chrome.full_screen_wanted.unwrap_or(self.chrome.full_screen);
        self.chrome.full_screen_wanted = Some(on);
        if on {
            let keys = self.keybindings.borrow().shortcut_of("view.full_screen").unwrap_or_default().to_owned();
            if !keys.is_empty() {
                self.set_status(format!("{keys} leaves full screen"), false);
            }
        }
        self.ui.request_redraw();
    }

    /// What the taskbar and Alt+Tab call this window: the document in front with a dot while it isn't saved, the folder,
    /// and Hex. The bar in the window has no title, its middle belongs to the search field.
    fn chrome_sync_window_title(&mut self, c: &mut SceneContext<'_>) {
        let mut title = std::mem::take(&mut self.chrome.title_next);
        title.clear();
        if self.status_shows_document_fields()
            && !self.dusk_active()
            && let Some(tab) = self.editor.active_tab()
        {
            if self.documents_is_unsaved(tab) {
                title.push_str("● ");
            }
            title.push_str(&tab.long_name());
            title.push_str(" - ");
        }
        self.read_workspace_folders(|folders| {
            if let Some(name) = folders.first().and_then(|folder| folder.file_name()) {
                title.push_str(&name.to_string_lossy());
                title.push_str(" - ");
            }
        });
        title.push_str("HexRS");
        if title != self.chrome.title_sent {
            c.commands.set_title(title.as_str());
            self.chrome.title_sent.clone_from(&title);
        }
        self.chrome.title_next = title;
    }

    #[cfg(test)]
    pub(super) fn chrome_window_title(&self) -> &str {
        &self.chrome.title_sent
    }

    /// The outer right dock (Properties) stays closed in both Code and Designer modes (Designer
    /// renders its own internal INSPECTOR column).
    fn chrome_tick_properties(&mut self) {
        if self.dawn_chrome_hidden() {
            return;
        }
        let wanted = false;
        if self.chrome.props_for_designer == Some(wanted) {
            return;
        }
        self.chrome.props_for_designer = Some(wanted);
        if self.dock.properties_visible() {
            self.dock.show_properties(false);
            self.sync_sidebar_visibility();
            self.layout_dirty = true;
        }
    }

    /// Selection of the rail, the strip's counts, the work indicator and the start screen's
    /// checklist.
    pub(super) fn chrome_tick(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        let is_tests = self.testing_sidebar_active();
        let open = crate::theme::ACTIVITY_ENTRIES.iter().position(|entry| match entry.view {
            Some(view) => self.sidebar_shows(view),
            None => is_tests,
        });
        let open = open.filter(|_| !self.agentic_is_active());
        if let Some(bar) = self.activity_bar {
            Rail::choose(&mut self.ui, bar, open);
        }

        self.chrome_say_what_holds();
        if self.chrome.strip_shown
            != (!self.bottom_visible && !self.dawn_chrome_hidden() && !self.mode_covers_workbench())
        {
            self.layout_dirty = true;
        }

        self.chrome_tick_work(c);
        self.chrome_tick_properties();

        // The first steps are looked at a few times a second.
        self.chrome.steps_poll -= dt;
        if self.chrome.steps_poll <= 0.0 {
            self.chrome.steps_poll = 0.5;
            self.start_feed();
        }
    }

    /// Behind the words of the strip and the tabs of the panel stands how things are: the problems, how the last task went, and
    /// how the tests did.
    fn chrome_say_what_holds(&mut self) {
        let (errors, warnings) = (self.status.errors, self.status.warnings);
        let (passed, failed) = self.testing_ran();
        let changes = self.vcs_changes();
        let is_mounted = usize::from(self.bottom_mounted);
        let holds = [errors, warnings, passed, failed, self.terminal_state.tasks_ended, changes, is_mounted];
        let checked = self.checked().word();
        if self.chrome.strip_says == Some((holds, checked)) {
            return;
        }
        self.chrome.strip_says = Some((holds, checked));
        let git = crate::theme::ACTIVITY_ENTRIES.iter().position(|entry| entry.view == Some(SidebarView::SourceControl));
        if let Some((bar, git)) = self.activity_bar.zip(git) {
            let says = if changes == 0 { String::new() } else { changes.to_string() };
            Rail::say(&mut self.ui, bar, git, &says);
        }
        let says = STRIP.map(|word| match word {
            StripWord::Panel(BottomTab::Problems) if errors > 0 => ((errors + warnings).to_string(), Tone::Danger),
            StripWord::Panel(BottomTab::Problems) if warnings > 0 => (warnings.to_string(), Tone::Warning),
            StripWord::Panel(BottomTab::Problems) => (checked.to_owned(), Tone::Neutral),
            StripWord::Panel(BottomTab::Output) => self.terminal_state.last_task.clone().unwrap_or_default(),
            StripWord::Tests if failed > 0 => (format!("{failed} failed"), Tone::Danger),
            StripWord::Tests if passed > 0 => (format!("{passed} passed"), Tone::Success),
            _ => Default::default(),
        });
        for (&(_, id), (says, tone)) in self.chrome.strip.iter().zip(&says) {
            self.layout_dirty |= Button::say(&mut self.ui, id, says, *tone);
        }
        if let Some(tabs) = self.bottom_tabs {
            self.with_bottom_ui(|ui| {
                for (at, (says, tone)) in says.iter().enumerate() {
                    TabStripView::say(ui, tabs, at, says, *tone);
                }
            });
        }
    }

    /// C# `HasRunningTask`: the status bar and the taskbar say that a task of the host runs.
    fn chrome_tick_work(&mut self, c: &mut SceneContext<'_>) {
        let running = self.terminal_state.running_tasks.len();
        let cloning = self.vcs_cloning();
        let busy = running > 0 || cloning.is_some();
        let text = match (cloning, running) {
            (Some(cloning), _) => cloning,
            (None, 0) => String::new(),
            (None, 1) => "Task running".to_owned(),
            (None, n) => format!("{n} tasks running"),
        };
        if text != self.chrome.work_text {
            if let (Some(slot), Some(bar)) = (
                self.chrome.work_slot,
                self.status_bar
                    .and_then(|id| self.ui.get_mut::<StatusBar>(id)),
            ) {
                if let Some(item) = bar.item_mut(slot) {
                    item.visible = busy;
                    item.text = text.clone();
                }
            }
            self.chrome.work_text = text;
        }

        if busy != self.chrome.taskbar_busy {
            self.chrome.taskbar_busy = busy;
            if let Some(queue) = c.resources.get::<DesktopCommandQueue>() {
                queue.set_progress(
                    if busy {
                        AttentionProgress::Indeterminate
                    } else {
                        AttentionProgress::None
                    },
                    0.0,
                );
            }
        }
    }

    /// Routes what the chrome's own buttons emit. True when the widget was one of them.
    pub(super) fn chrome_handle_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let is_strip = self
            .chrome
            .strip
            .iter()
            .find(|&&(_, id)| id == widget)
            .map(|&(word, _)| word);
        if let Some(word) = is_strip {
            if matches!(action, Action::Pressed) {
                self.queue.push(word.action());
            }
            return true;
        }
        if self.chrome.strip_expand == Some(widget) {
            if matches!(action, Action::Pressed) {
                self.queue.push(AppAction::ShowBottomTab(self.bottom_tab));
            }
            return true;
        }
        if let Some(&(item, _)) = self
            .chrome
            .bars
            .center
            .iter()
            .find(|&&(_, id)| id == widget)
        {
            if matches!(action, Action::Pressed) {
                self.queue.push(match item {
                    CenterItem::Back => AppAction::RunCommand("places.back".to_owned()),
                    CenterItem::Forward => AppAction::RunCommand("places.forward".to_owned()),
                    CenterItem::Search => AppAction::OpenQuickOpen,
                });
            }
            return true;
        }
        if self.chrome.bars.debug == Some(widget) {
            if let Action::Custom(id) = action {
                self.debug_use_tool(id);
            }
            return true;
        }
        if self.chrome.bars.views == Some(widget) {
            let chosen = self.ui.get::<SegmentedControl>(widget).map(SegmentedControl::selected);
            if let Some(chosen) = chosen.filter(|_| matches!(action, Action::Changed)) {
                self.file_views_choose(chosen);
            }
            return true;
        }
        if self.chrome.bars.compare == Some(widget) {
            if let Action::Custom(id) = action {
                self.compare_use_tool(id);
            }
            return true;
        }
        if let Some(&(item, _)) = self
            .chrome
            .bars
            .toolbar
            .iter()
            .find(|&&(_, id)| id == widget)
        {
            if matches!(action, Action::Pressed) {
                self.queue.push(match item {
                    ToolItem::Split => AppAction::RunCommand("editor.split".to_owned()),
                    ToolItem::Preview => AppAction::RunCommand("engine.side_preview".to_owned()),
                    ToolItem::OpenInEngine => {
                        AppAction::RunCommand("engine.open_in_engine".to_owned())
                    }
                    ToolItem::Run => AppAction::RunCommand("debug.continue".to_owned()),
                    ToolItem::RunMenu => AppAction::RevealSidebarView(SidebarView::Tools),
                });
            }
            return true;
        }
        false
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Command line                                                                             */
    /* ---------------------------------------------------------------------------------------- */

    /// What the command line asked for that needs the workbench to exist: `--diff left right`,
    /// `--face`, and `--view design`.
    pub(super) fn chrome_apply_launch(&mut self) {
        if let Some((left, right)) = self.options.diff.clone() {
            self.chrome_open_diff(&left, &right);
        }
        if let Some(view) = self.options.view.clone() {
            if view.trim().eq_ignore_ascii_case("design") {
                self.designer_open_for_active();
            }
        }
        if let Some(face) = self.options.face.clone() {
            match DuskFace::from_argument(&face) {
                Some(DuskFace::Dawn) => {}
                Some(DuskFace::Engine) => {
                    if self.module_enabled(crate::modules::ModuleId::Engine) {
                        self.engine_enter();
                    } else {
                        self.set_status("Engine module is disabled.", true);
                    }
                }
                Some(DuskFace::Dusk) => {
                    if self.module_enabled(crate::modules::ModuleId::Dusk) {
                        self.dusk_enter();
                    } else {
                        self.set_status("Terminal module is disabled.", true);
                    }
                }
                Some(DuskFace::Agentic) => {
                    if self.module_enabled(crate::modules::ModuleId::Agentic) {
                        self.shell_run_mode_command("shell.mode.agentic");
                    } else {
                        self.set_status(self.module_off_says(crate::modules::ModuleId::Agentic), true);
                    }
                }
                None => self.set_status(format!("--face knows no '{face}', it takes code, engine, agentic or terminal"), true),
            }
        }
    }

    fn chrome_open_diff(&mut self, left: &Path, right: &Path) {
        let read = |path: &Path| -> Result<String, String> {
            std::fs::read(path)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .map_err(|err| format!("{}: {err}", path.display()))
        };
        let name = |path: &Path| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        };
        match (read(left), read(right)) {
            (Ok(before), Ok(after)) => {
                let title = format!("{} \u{2194} {}", name(left), name(right));
                let right = right.to_path_buf();
                self.with_editor(|ed| {
                    ed.open_side_by_side_diff(&right, title, &before, &after);
                });
                self.sync_editor_visibility();
                self.mount_active_editor();
                self.tabs_dirty = true;
                self.layout_dirty = true;
            }
            (Err(err), _) | (_, Err(err)) => {
                self.set_status(format!("Cannot compare: {err}"), true);
            }
        }
    }
}
