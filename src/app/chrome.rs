//! The window chrome of Hex 3 that `HexApp` keeps beside the workbench and the shell owner's
//! top bar (mark, menus, title, mode pills and notice cards are `shell/`'s):
//!
//! * the slim `Problems` / `Output` / `Terminal` strip above the status bar while the panel is closed;
//! * the work indicator (C# `HasRunningTask`): a status item and the taskbar's busy bar while a
//!   task of the host runs;
//! * what the engine knows about the window (maximized, bounds) mirrored onto the title bar, the
//!   operating system's title and the bounds file;
//! * the welcome page's layout, release line and *Getting started* list;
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
use horizon_ui::controls::Button;
use horizon_ui::panels::{StatusBar, TitleBar};
use horizon_ui::{Action, Ui, WidgetId};

use super::reveal::Feature;
use super::shell::{RELEASE_NAME, RELEASE_VERSION};
use super::{HexApp, STATUS_BAR_H};
use crate::bridge::{AppAction, BottomTab, SidebarView};
use crate::dock::DockWorkbenchHost;
use crate::dusk_mode::DuskFace;
use crate::settings::{GO_BACK, GO_FORWARD, keys_shown};
use crate::theme::{WelcomeStep, bottom_tab_icon_name};

/// The slim panel strip above the status bar, in the UI's units.
pub(super) const STRIP_H: f32 = crate::dock::COLLAPSED_BOTTOM_STRIP_HEIGHT;
/// How long the window may stay still before its bounds are written down.
const BOUNDS_SETTLE: f32 = 0.75;

/// Per-instance chrome state held by [`HexApp`]. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct ChromeState {
    built: bool,
    strip: Vec<(BottomTab, WidgetId)>,
    strip_expand: Option<WidgetId>,
    strip_shown: bool,
    strip_labels: [String; 3],
    strip_problems: Option<usize>,
    work_slot: Option<usize>,
    work_text: String,
    taskbar_busy: bool,
    welcome_laid: Option<[u32; 4]>,
    welcome_fed: bool,
    steps_poll: f32,
    /// What the taskbar and Alt+Tab say, and the same while it is put together, so that no frame needs new memory for it.
    title_sent: String,
    title_next: String,
    maximized: bool,
    full_screen: bool,
    /// What the window is to be told.
    full_screen_wanted: Option<bool>,
    bounds_seen: Option<(WindowBounds, bool)>,
    bounds_wait: f32,
    bounds_dirty: bool,
    /// Whether the right dock was last shown for the layout designer (`None`: never decided).
    props_for_designer: Option<bool>,
    /// The Command Center and the tab toolbar: their buttons, and whether they are on show.
    bars: Bars,
    center_key: Option<[u32; 7]>,
    center_search_label: String,
    toolbar_key: Option<([u32; 4], bool, bool)>,
    /// The 10px rounded card border around the centre workspace; paint only, never hit.
    card: Option<WidgetId>,
    /// The 3x18 accent pill at the left of the active rail button.
    rail_accent: Option<WidgetId>,
    /// Paint-only 1px seam overlay along the bottom of the title bar so rounded-island themes
    /// cleanly separate the top bar from islands and flush themes draw one continuous hairline.
    top_seam: Option<WidgetId>,
    /// Paint-only ground layer behind all four modes (`Dawn`, `Engine`, `Agentic`, `Dusk`) so
    /// island insets and side margins never leave unpainted `alpha = 0` gaps.
    body_ground: Option<WidgetId>,
    /// The Windows backdrop and the frame's dark mode last asked of the window: `(kind, dark)`.
    backdrop_sent: Option<(BackdropKind, bool)>,
}

/// The Command Center's buttons on the title bar (C# `CommandCenter`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CenterItem {
    Back,
    Forward,
    Search,
    Profile,
}

/// C#'s inner rounded keycap pill (`Ctrl+P`) drawn inside the Command Center's search box
/// using Horizon.UI's root `paint_keycap` (`20px` tall, `radius 4`).
struct KeycapPill(String);

impl horizon_ui::Widget for KeycapPill {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut horizon_ui::Paint<'_>) {
        let r = ctx.bounds;
        // Against the box's end, as wide as the keys of this system are written.
        let px = ctx.theme.type_scale().caption.size;
        let width = (ctx.font.measure(&self.0, px).x + 12.0).max(20.0);
        let _ = horizon_ui::paint_keycap(
            ctx.canvas,
            ctx.font,
            &self.0,
            Vec2::new(r.right() - width, r.y + (r.height - 20.0).max(0.0) * 0.5),
            ctx.theme,
        );
    }
}

/// The active rail button's accent: a 3px wide, 18px tall pill in the theme accent at the rail's edge.
struct RailAccent;

impl horizon_ui::Widget for RailAccent {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut horizon_ui::Paint<'_>) {
        ctx.canvas.rounded_rect(ctx.bounds, 1.5, ctx.theme.accent);
    }
}

/// The 1px `rgba(255,255,255,0.06)` rounded card border C# draws around the centre workspace.
/// It only paints: the pointer passes through to what is under it.
struct CardFrame;

impl horizon_ui::Widget for CardFrame {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut horizon_ui::Paint<'_>) {
        ctx.canvas
            .stroke_rect(ctx.bounds, 10.0, 1.0, ctx.theme.hairline());
    }
}

/// Paint-only 1px strip at `y = TITLE_BAR_H - 1.0` neutralizing `TitleBar`'s built-in bottom border
/// in rounded-island themes (`theme.canvas()`) or drawing one continuous `1px` `theme.hairline()`
/// across the full window width in flush themes.
struct TopBarSeam {
    flush: bool,
}

impl horizon_ui::Widget for TopBarSeam {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut horizon_ui::Paint<'_>) {
        if self.flush {
            ctx.canvas.fill_rect(ctx.bounds, ctx.theme.surface);
            ctx.canvas.fill_rect(ctx.bounds, ctx.theme.hairline());
        } else {
            ctx.canvas.fill_rect(ctx.bounds, ctx.theme.canvas());
        }
    }
}

/// Paint-only workspace ground filling the body region behind all four modes (`Dawn`, `Engine`,
/// `Agentic`, `Dusk`). Uses translucent alpha only when a live native compositor backdrop is
/// active; otherwise stays 100% opaque so no Win32 white client rect ever bleeds through margins.
struct BodyGround {
    backdrop_translucent: bool,
}

impl horizon_ui::Widget for BodyGround {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut horizon_ui::Paint<'_>) {
        let base = ctx.theme.ground();
        let fill = if self.backdrop_translucent {
            let alpha = if ctx.theme.is_dark() { 0.42 } else { 0.52 };
            base.with_alpha(alpha)
        } else {
            base.with_alpha(1.0)
        };
        ctx.canvas.fill_rect(ctx.bounds, fill);
    }
}

/// The buttons at the right end of the tab row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolItem {
    Split,
    /// Shown for an open scene or prefab, beside Run.
    OpenInEngine,
    Run,
    RunMenu,
    Config,
}

/// The Command Center and the tab toolbar: their buttons, and whether they are on show.
#[derive(Default)]
struct Bars {
    center: Vec<(CenterItem, WidgetId)>,
    center_shown: bool,
    /// The `Ctrl+P` keycap inside the right end of the search box.
    keycap: Option<WidgetId>,
    toolbar: Vec<(ToolItem, WidgetId)>,
    toolbar_shown: bool,
}

/// Width of the Command Center's icon buttons and of the gap between its parts.
const CENTER_ICON_W: f32 = 26.0;
/// Back and Forward sit 4 apart; the nav arrows, the search pill and the profile pill 8 apart.
const CENTER_NAV_GAP: f32 = 4.0;
const CENTER_SECTION_GAP: f32 = 8.0;
const CENTER_H: f32 = 30.0;
const CENTER_GAP: f32 = 4.0;
const CENTER_SEARCH_MAX: f32 = 420.0;
const CENTER_SEARCH_MIN: f32 = 160.0;
/// The search box's width the profile pill makes way for.
const CENTER_SEARCH_KEEP: f32 = 240.0;
const CENTER_PROFILE_W: f32 = 96.0;
/// The room the mode pills take at the right of the title bar, which `shell/` places: four pills
/// of their text plus 44, `PILL_GAP` apart, 14 from the window buttons.
const PILL_LABELS: [&str; 4] = ["Code", "Engine", "Agentic", "Terminal"];
const PILL_EXTRA_W: f32 = 44.0;
const PILL_GAP: f32 = 4.0;
const PILLS_TO_BUTTONS: f32 = 14.0;
/// Where the Command Center and the tab toolbar stand among the widgets of the window.
const BARS_Z: i32 = 10;
/// Height of the buttons of the tab toolbar.
const TOOL_H: f32 = 24.0;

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
        for tab in [BottomTab::Problems, BottomTab::Output, BottomTab::Terminal] {
            let mut button = Button::new(tab.label());
            button.set_flat(true);
            let _ = button.set_icon(bottom_tab_icon_name(tab));
            let id = self.ui.add(button);
            self.ui.set_tooltip(id, Some(tab.label()));
            self.chrome.strip.push((tab, id));
        }
        let expand = Button::new("")
            .with_flat(true)
            .with_focusable(false)
            .with_padding(horizon_core::Insets::ZERO)
            .with_icon_size(14.0)
            .with_icon("chevron_up");
        let expand_id = self.ui.add(expand);
        self.ui.set_tooltip(expand_id, Some("Open Panel"));
        self.chrome.strip_expand = Some(expand_id);
        self.chrome.strip_shown = true;
        self.chrome_build_bars();
    }

    /// One flat icon-only button using native `horizon_ui::controls::Button`.
    fn chrome_icon_button(&mut self, icon: &'static str, icon_px: f32, tip: &str) -> WidgetId {
        let mut button = Button::new("")
            .with_flat(true)
            .with_focusable(false)
            .with_padding(horizon_core::Insets::ZERO)
            .with_icon_size(icon_px)
            .with_icon(icon);
        button.set_animated(false);
        let id = self.ui.add(button);
        self.ui.set_z(id, BARS_Z);
        self.ui.set_tooltip(id, Some(&keys_shown(tip)));
        self.ui.set_visible(id, false);
        id
    }

    /// One flat button of the bars.
    fn chrome_bar_button(&mut self, label: &str, icon: &str, tip: &str) -> WidgetId {
        let mut button = Button::new(label);
        button.set_flat(true);
        button.set_animated(false);
        if !icon.is_empty() {
            let _ = button.set_icon(icon);
        }
        let id = self.ui.add(button);
        self.ui.set_z(id, BARS_Z);
        self.ui.set_tooltip(id, Some(&keys_shown(tip)));
        self.ui.set_visible(id, false);
        id
    }

    /// The Command Center on the title bar and the toolbar of the tab row, hidden until laid out.
    fn chrome_build_bars(&mut self) {
        let back = format!("Go Back ({GO_BACK})");
        let forward = format!("Go Forward ({GO_FORWARD})");
        let center: [(CenterItem, &str, &'static str, &str); 4] = [
            (CenterItem::Back, "", "arrow_left", &back),
            (CenterItem::Forward, "", "arrow_right", &forward),
            (
                CenterItem::Search,
                "Search files, symbols & commands...",
                "search",
                "Quick Open (Ctrl+P)",
            ),
            (
                CenterItem::Profile,
                "Default",
                "account",
                "Settings profile",
            ),
        ];
        for (item, label, icon, tip) in center {
            let id = match item {
                CenterItem::Back | CenterItem::Forward => self.chrome_icon_button(icon, 14.0, tip),
                _ => self.chrome_bar_button(label, icon, tip),
            };
            if item == CenterItem::Search {
                if let Some(button) = self.ui.get_mut::<Button>(id) {
                    button.set_flat(false);
                    button.set_align_origin(Origin::Left);
                }
            } else if item == CenterItem::Profile {
                // The Default pill keeps its 1px border like C#'s.
                if let Some(button) = self.ui.get_mut::<Button>(id) {
                    button.set_flat(false);
                }
            }
            self.chrome.bars.center.push((item, id));
        }
        let keycap = self.ui.add(KeycapPill(keys_shown("Ctrl+P")));
        // Above the Search button it sits inside, or the button paints over it.
        self.ui.set_z(keycap, BARS_Z + 1);
        self.chrome.bars.keycap = Some(keycap);
        let tools: [(ToolItem, &str, &'static str, &str); 5] = [
            (
                ToolItem::Split,
                "",
                "split_horizontal",
                "Split Editor (Ctrl+\\)",
            ),
            (
                ToolItem::OpenInEngine,
                "Open in Engine",
                "open_preview",
                "Edit this scene or prefab in the Engine",
            ),
            (ToolItem::Run, "Run", "play", "Run (F5)"),
            (
                ToolItem::RunMenu,
                "",
                "chevron_down",
                "Run and Debug options",
            ),
            (ToolItem::Config, "Config: Debug", "", "Run configuration"),
        ];
        for (item, label, icon, tip) in tools {
            let id = match item {
                ToolItem::Split => self.chrome_icon_button(icon, 15.0, tip),
                ToolItem::RunMenu => self.chrome_icon_button(icon, 13.0, tip),
                _ => self.chrome_bar_button(label, icon, tip),
            };
            if item == ToolItem::Run {
                if let Some(button) = self.ui.get_mut::<Button>(id) {
                    button.set_flat(false);
                    let _ = button.set_tone_name("success");
                }
            }
            self.chrome.bars.toolbar.push((item, id));
        }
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
        self.chrome_layout_top_seam(size);
        self.chrome_layout_center(size);
        self.chrome_layout_toolbar(tab_rect);
    }

    /// Synchronizes the 1px top-bar bottom seam widget so rounded-island themes have no stub or
    /// double hairline beneath the title bar, while flush themes get one continuous `1px` rule.
    fn chrome_layout_top_seam(&mut self, size: Vec2) {
        let seam = match self.chrome.top_seam {
            Some(id) => id,
            None => {
                let id = self.ui.add(TopBarSeam {
                    flush: self.theme.is_flush(),
                });
                self.ui.set_z(id, BARS_Z - 1);
                self.chrome.top_seam = Some(id);
                id
            }
        };
        let show = !self.shell_frame_decorated() && size.x > 0.0;
        self.ui.set_visible(seam, show);
        if !show {
            return;
        }
        let flush = self.theme.is_flush();
        if let Some(widget) = self.ui.get_mut::<TopBarSeam>(seam) {
            widget.flush = flush;
        }
        let bar_h = self
            .title_bar
            .and_then(|id| self.ui.get::<TitleBar>(id))
            .map_or(super::TITLE_BAR_H, TitleBar::bar_height);
        place(
            &mut self.ui,
            seam,
            vec2(0.0, (bar_h - 1.0).max(0.0).round()),
            vec2(size.x.ceil(), 1.0),
        );
    }

    /// The widgets of the center group on the title bar.
    fn chrome_center_ids(&self) -> Vec<WidgetId> {
        let mut ids: Vec<WidgetId> = self.chrome.bars.center.iter().map(|&(_, id)| id).collect();
        ids.extend(self.chrome.bars.keycap);
        ids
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
        let key = [
            size.x.round().to_bits(),
            size.y.round().to_bits(),
            room.round().to_bits(),
            height.round().to_bits(),
            menu_end.round().to_bits(),
            pills_w.round().to_bits(),
            ws_hash,
        ];
        if self.chrome.center_key == Some(key) {
            return;
        }
        self.chrome.center_key = Some(key);

        let pills = if pills_w > 0.0 {
            pills_w
        } else {
            let font = self.ui.font.clone();
            let px = self
                .theme
                .typography()
                .ui_px(&font, horizon_ui::theme::TextRole::Body);
            PILL_LABELS
                .iter()
                .map(|label| (font.measure(label, px).x + PILL_EXTRA_W).ceil())
                .sum::<f32>()
                + PILL_GAP * (PILL_LABELS.len() as f32 - 1.0)
                + PILLS_TO_BUTTONS
        };
        let right_limit = size.x - (room + pills + 16.0);
        let left_limit = menu_end + 16.0;
        let avail = right_limit - left_limit;

        let nav = CENTER_ICON_W * 2.0 + CENTER_NAV_GAP + CENTER_SECTION_GAP;
        let tail = CENTER_SECTION_GAP + CENTER_PROFILE_W;
        let with_tail = avail >= nav + CENTER_SEARCH_KEEP + tail;
        let tail_w = if with_tail { tail } else { 0.0 };
        let fits = avail >= nav + CENTER_SEARCH_MIN;
        if !fits {
            if self.chrome.bars.center_shown {
                self.chrome.bars.center_shown = false;
                let ids = self.chrome_center_ids();
                self.chrome_show_bar(ids, false);
            }
            return;
        }
        let search_cap = if size.x < 1100.0 {
            280.0
        } else {
            CENTER_SEARCH_MAX
        };
        let search_w = (avail - nav - tail_w).clamp(CENTER_SEARCH_MIN, search_cap);
        let group_w = nav + search_w + tail_w;
        let x0 = (size.x * 0.5 - group_w * 0.5)
            .max(left_limit)
            .min((right_limit - group_w).max(left_limit));
        let y = ((height - CENTER_H) * 0.5).max(0.0).round();

        let mut x = x0;
        let mut visible: Vec<(WidgetId, bool)> = Vec::new();
        let show_keycap = search_w >= 210.0;
        let long_label = match ws_name.as_deref() {
            Some(name) => format!("Search {name}..."),
            None => "Search files, symbols & commands...".to_owned(),
        };
        let keycap_reserve = if show_keycap { 62.0 } else { 10.0 };
        let font = self.ui.font.clone();
        let px = self
            .theme
            .typography()
            .ui_px(&font, horizon_ui::theme::TextRole::Body);
        let search_long = font.measure(&long_label, px).x + 44.0 + keycap_reserve <= search_w;
        let wanted_label = if search_long {
            long_label.as_str()
        } else {
            "Search..."
        };
        for (item, id) in self.chrome.bars.center.clone() {
            let width = match item {
                CenterItem::Back | CenterItem::Forward => CENTER_ICON_W,
                CenterItem::Search => {
                    if self.chrome.center_search_label != wanted_label {
                        if let Some(btn) = self.ui.get_mut::<Button>(id) {
                            btn.label = wanted_label.to_owned();
                        }
                        self.chrome.center_search_label = wanted_label.to_owned();
                    }
                    search_w
                }
                CenterItem::Profile => CENTER_PROFILE_W,
            };
            let tail_item = matches!(item, CenterItem::Profile);
            if tail_item && !with_tail {
                visible.push((id, false));
                continue;
            }
            place(&mut self.ui, id, vec2(x.round(), y), vec2(width, CENTER_H));
            visible.push((id, true));
            if item == CenterItem::Search
                && let Some(keycap) = self.chrome.bars.keycap
            {
                let kw = 48.0;
                place(
                    &mut self.ui,
                    keycap,
                    vec2((x + width - kw - 6.0).round(), y + 4.0),
                    vec2(kw, CENTER_H - 8.0),
                );
                visible.push((keycap, show_keycap));
            }
            x += width
                + match item {
                    CenterItem::Back => CENTER_NAV_GAP,
                    CenterItem::Forward | CenterItem::Search => CENTER_SECTION_GAP,
                    _ => CENTER_GAP,
                };
        }
        for (id, shown) in visible {
            self.ui.set_visible(id, shown);
        }
        self.chrome.bars.center_shown = true;
    }

    fn chrome_layout_toolbar(&mut self, tab_rect: Rect) {
        let tab_bar_on = self
            .workbench_host
            .and_then(|id| self.ui.get::<DockWorkbenchHost>(id))
            .is_some_and(|wb| wb.show_tab_bar);
        let shown = tab_bar_on
            && !self.dawn_chrome_hidden()
            && !self.mode_covers_workbench()
            && !self.designer_covers_editor()
            && tab_rect.height > 8.0
            && tab_rect.width >= 420.0;
        let entity_open = self.module_enabled(crate::modules::ModuleId::Engine)
            && matches!(
                self.editor
                    .active_tab()
                    .filter(|tab| !tab.is_diff())
                    .and_then(|tab| tab.path())
                    .and_then(crate::workspace::hor_kind_icon),
                Some("layers" | "package")
            );
        let tkey = (
            [
                tab_rect.x.round().to_bits(),
                tab_rect.y.round().to_bits(),
                tab_rect.width.round().to_bits(),
                tab_rect.height.round().to_bits(),
            ],
            shown,
            entity_open,
        );
        if self.chrome.toolbar_key == Some(tkey) {
            return;
        }
        self.chrome.toolbar_key = Some(tkey);
        if !shown {
            if self.chrome.bars.toolbar_shown {
                self.chrome.bars.toolbar_shown = false;
                let ids = self.chrome.bars.toolbar.iter().map(|&(_, id)| id).collect();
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
        let px = self
            .theme
            .typography()
            .ui_px(&font, horizon_ui::theme::TextRole::Body);
        let y = (tab_rect.y + (tab_rect.height - TOOL_H) * 0.5).round();
        let mut right = tab_rect.right() - 8.0;
        for (item, id) in self.chrome.bars.toolbar.clone().into_iter().rev() {
            let width = match item {
                ToolItem::Split => 28.0,
                ToolItem::OpenInEngine if !entity_open => continue,
                ToolItem::OpenInEngine => (font.measure("Open in Engine", px).x + 44.0).ceil(),
                ToolItem::Run => (font.measure("Run", px).x + 44.0).ceil(),
                ToolItem::RunMenu => 22.0,
                ToolItem::Config => (font.measure("Config: Debug", px).x + 24.0).ceil(),
            };
            right -= width;
            place(
                &mut self.ui,
                id,
                vec2(right.round(), y),
                vec2(width, TOOL_H),
            );
            // The run button and its arrow are one piece.
            right -= if item == ToolItem::RunMenu {
                1.0
            } else {
                CENTER_GAP
            };
        }
        let reserve = (tab_rect.right() - right + 8.0).max(0.0);
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
        {
            let _ = wb.set_tab_trailing_reserve(reserve);
        }
        if !self.chrome.bars.toolbar_shown {
            self.chrome.bars.toolbar_shown = true;
            let ids = self.chrome.bars.toolbar.iter().map(|&(_, id)| id).collect();
            self.chrome_show_bar(ids, true);
        }
        for &(item, id) in &self.chrome.bars.toolbar {
            if item == ToolItem::OpenInEngine {
                self.ui.set_visible(id, entity_open);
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
        let strip_y = size.y - STATUS_BAR_H - bottom - STRIP_H;
        let mut sx = left + 10.0;
        for &(tab, id) in &self.chrome.strip.clone() {
            let used = match tab {
                BottomTab::Problems => self.guidance_is_visible(Feature::Problems),
                BottomTab::Terminal => self.guidance_is_visible(Feature::Terminal),
                _ => true,
            };
            self.ui.set_visible(id, shown && used);
            if !used {
                continue;
            }
            let w = (font.measure(tab.label(), 12.0).x + 56.0).ceil();
            place(
                &mut self.ui,
                id,
                vec2(sx, strip_y + 1.0),
                vec2(w, STRIP_H - 2.0),
            );
            sx += w + 2.0;
        }
        if let Some(expand_id) = self.chrome.strip_expand {
            self.ui.set_visible(expand_id, shown);
            let ex = (size.x - 32.0).max(sx);
            place(
                &mut self.ui,
                expand_id,
                vec2(ex, strip_y + 1.0),
                vec2(26.0, STRIP_H - 2.0),
            );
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

    /// Lays the welcome page out in the centre body: `WelcomeView::layout` sizes the mark and
    /// places every label and button relative to its root, which then goes where the body is.
    pub(super) fn chrome_layout_welcome(&mut self, body: Rect) {
        if self.mode_covers_workbench() {
            self.welcome.set_visible(&mut self.ui, false);
            return;
        }
        let Some(root) = self.welcome.root() else {
            return;
        };
        // Show it again after a mode that covered it: leaving the mode mounts nothing itself.
        let show = self.welcome_belongs_in_center();
        self.welcome.set_visible(&mut self.ui, show);
        if body.is_empty() {
            return;
        }
        // `WelcomeView::layout` keeps the root where `bounds` says (its own position when `bounds`
        // sits at the origin), and `set_*` lay out again in the same `last_bounds`.
        let key = [
            body.x.round().to_bits(),
            body.y.round().to_bits(),
            body.width.round().to_bits(),
            body.height.round().to_bits(),
        ];
        if self.chrome.welcome_laid != Some(key) {
            self.welcome.layout(&mut self.ui, body, &self.theme);
            self.chrome.welcome_laid = Some(key);
        }
        place(
            &mut self.ui,
            root,
            vec2(body.x, body.y),
            vec2(body.width, body.height),
        );
    }

    /// Puts the 3x18 accent pill 2px in from the rail's left edge, centred on the selected rail
    /// button (36x36, so 9px of the button above and below it); hidden with no selection or rail.
    fn chrome_place_rail_accent(&mut self) {
        let selected = self
            .activity_buttons
            .iter()
            .map(|&(_, id)| id)
            .chain(self.activity_extra.iter().map(|&(_, id)| id))
            .find(|&id| self.ui.get::<Button>(id).is_some_and(Button::selected));
        let rect = selected.and_then(|id| {
            let style = self.ui.style(id)?;
            (style.size.y > 0.0 && self.ui.is_visible(id)).then_some((style.position, style.size))
        });
        let accent = match self.chrome.rail_accent {
            Some(id) => id,
            None => {
                let id = self.ui.add(RailAccent);
                self.ui.set_z(id, BARS_Z);
                self.chrome.rail_accent = Some(id);
                id
            }
        };
        match rect {
            Some((position, size)) => {
                self.ui.set_visible(accent, true);
                place(
                    &mut self.ui,
                    accent,
                    vec2(
                        position.x - 4.0,
                        (position.y + (size.y - 18.0) * 0.5).round(),
                    ),
                    vec2(3.0, 18.0),
                );
            }
            None => self.ui.set_visible(accent, false),
        }
    }

    /// Frames the centre workspace (tab row and body) in the 10px rounded card of C#; hidden while a
    /// full-window mode owns the screen or the centre has no room.
    pub(super) fn chrome_layout_card(&mut self, tab_rect: Rect, body: Rect, show: bool) {
        let card = match self.chrome.card {
            Some(id) => id,
            None => {
                let id = self.ui.add(CardFrame);
                self.ui.set_z(id, BARS_Z - 1);
                self.chrome.card = Some(id);
                id
            }
        };
        let rect = if tab_rect.is_empty() {
            body
        } else {
            tab_rect.union(body)
        };
        let show = show && !rect.is_empty();
        self.ui.set_visible(card, show);
        if show {
            place(
                &mut self.ui,
                card,
                vec2(rect.x, rect.y),
                vec2(rect.width, rect.height),
            );
        }
    }

    /// Forgets the welcome page's size so it is laid out again (theme, scale or text changed).
    pub(super) fn chrome_welcome_dirty(&mut self) {
        self.chrome.welcome_laid = None;
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Per frame                                                                                */
    /* ---------------------------------------------------------------------------------------- */

    /// Places the full-body ground layer behind `workbench_host`, `activity_panel`, `Engine`,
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
                });
                // Above Aero FrameDecoration (-100), below all mode widgets and activity rail (0).
                self.ui.set_z(id, -50);
                self.chrome.body_ground = Some(id);
                id
            }
        };
        let translucent = self.theme.backdrop_translucent();
        if let Some(widget) = self.ui.get_mut::<BodyGround>(ground) {
            widget.backdrop_translucent = translucent;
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

    /// Keeps the Activity Bar rail panel aligned with the active surface polarity/translucency.
    /// In rounded-island themes (`!is_flush`), rail icons sit cleanly on `theme.canvas()` beside
    /// the rounded workspace island with no protruding sharp box seam.
    pub(super) fn chrome_sync_activity_surface(&mut self) {
        let translucent = self.theme.backdrop_translucent();
        if let Some(widget) = self
            .chrome
            .body_ground
            .and_then(|id| self.ui.get_mut::<BodyGround>(id))
        {
            widget.backdrop_translucent = translucent;
        }
        let color = if translucent && self.theme.is_flush() {
            self.ui.theme.surface
        } else {
            self.ui.theme.canvas()
        };
        if let Some(panel) = self
            .activity_panel
            .and_then(|id| self.ui.get_mut::<horizon_ui::panels::Panel>(id))
        {
            panel.color = Some(color);
        }
        // Keep bottom status bar crisp and legible over bright wallpapers on Windows Acrylic.
        let status_color = if translucent {
            let alpha = if self.ui.theme.is_dark() { 0.80 } else { 0.82 };
            Some(self.ui.theme.surface.with_alpha(alpha))
        } else {
            None
        };
        if let Some(bar) = self
            .status_bar
            .and_then(|id| self.ui.get_mut::<StatusBar>(id))
        {
            bar.color = status_color;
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
            title.push_str(tab.name());
            title.push_str(" - ");
        }
        self.read_workspace_folders(|folders| {
            if let Some(name) = folders.first().and_then(|folder| folder.file_name()) {
                title.push_str(&name.to_string_lossy());
                title.push_str(" - ");
            }
        });
        title.push_str("Hex");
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

    /// Selection of the rail, the strip's counts, the work indicator and the welcome page's
    /// checklist.
    pub(super) fn chrome_tick(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        // The rail highlight is mutually exclusive across all Activity Bar buttons.
        let agents_on = self.agentic_is_active();
        let testing_on = !agents_on && self.sidebar_visible && self.testing_sidebar_active();
        let outline_on = !agents_on && !testing_on && self.outline_covers_sidebar();
        for &(view, id) in &self.activity_buttons {
            let selected = !outline_on
                && !testing_on
                && !agents_on
                && self.sidebar_visible
                && self.sidebar_view == view;
            if let Some(button) = self.ui.get_mut::<Button>(id) {
                if button.selected() != selected {
                    button.set_selected(selected);
                }
            }
        }
        for &(entry_id, id) in &self.activity_extra {
            let selected = match entry_id {
                "structure" => outline_on,
                "testing" => testing_on,
                "agents" => agents_on,
                _ => false,
            };
            if let Some(button) = self.ui.get_mut::<Button>(id) {
                if button.selected() != selected {
                    button.set_selected(selected);
                }
            }
        }

        self.chrome_place_rail_accent();

        // The strip says how many problems there are, and is there only while the panel is shut.
        let problems = self.status.errors + self.status.warnings;
        if self.chrome.strip_problems != Some(problems) {
            self.chrome.strip_problems = Some(problems);
            let wanted = [
                format!("Problems {problems}"),
                "Output".to_owned(),
                "Terminal".to_owned(),
            ];
            for (i, &(_, id)) in self.chrome.strip.iter().enumerate() {
                if self.chrome.strip_labels[i] != wanted[i] {
                    if let Some(button) = self.ui.get_mut::<Button>(id) {
                        button.label = wanted[i].clone();
                    }
                    self.chrome.strip_labels[i] = wanted[i].clone();
                    self.layout_dirty = true;
                }
            }
        }
        if self.chrome.strip_shown
            != (!self.bottom_visible && !self.dawn_chrome_hidden() && !self.mode_covers_workbench())
        {
            self.layout_dirty = true;
        }

        self.chrome_tick_work(c);
        self.chrome_tick_properties();

        // Getting started is checked a few times a second, it is only laid out when it changed.
        self.chrome.steps_poll -= dt;
        if self.chrome.steps_poll <= 0.0 {
            self.chrome.steps_poll = 0.5;
            self.chrome_feed_welcome();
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
            .map(|&(tab, _)| tab);
        if let Some(tab) = is_strip {
            if matches!(action, Action::Pressed) {
                self.queue.push(AppAction::ShowBottomTab(tab));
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
                    CenterItem::Profile => AppAction::RunCommand("settings.appearance".to_owned()),
                });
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
                    ToolItem::OpenInEngine => {
                        AppAction::RunCommand("engine.open_in_engine".to_owned())
                    }
                    ToolItem::Run => AppAction::RunCommand("debug.continue".to_owned()),
                    ToolItem::RunMenu | ToolItem::Config => {
                        AppAction::RevealSidebarView(SidebarView::Tools)
                    }
                });
            }
            return true;
        }
        false
    }

    /* ---------------------------------------------------------------------------------------- */
    /* Welcome page                                                                             */
    /* ---------------------------------------------------------------------------------------- */

    /// C# `GettingSteps`: what is worth setting up, each ticked by the thing itself or by having
    /// been seen to from the list (`welcome_done` in the settings).
    fn chrome_welcome_steps(&self) -> Vec<WelcomeStep> {
        let settings = self.settings.borrow();
        let marked = |step: &str| settings.welcome_done.split(',').any(|s| s == step);
        let look_chosen =
            !settings.preset.is_empty() && settings.preset != crate::theme::USUAL_LOOK;
        let run = |id: &str| AppAction::RunCommand(format!("welcome.step.{id}"));
        let on_off = |on: bool| if on { "On" } else { "Off" };
        let mut steps = vec![
            WelcomeStep::new(
                "look",
                "Choose an appearance preset",
                if look_chosen {
                    format!("Using {}", settings.preset)
                } else {
                    "Theme, mode and material, each on its own".to_owned()
                },
                marked("look") || look_chosen,
                "Open Appearance",
                run("look"),
            ),
            WelcomeStep::new(
                "size",
                "Choose the interface size",
                format!("{:.0}% now", settings.interface_size * 100.0),
                marked("size") || (settings.interface_size - 1.0).abs() > f32::EPSILON,
                "Open Settings",
                run("size"),
            ),
        ];
        if !self.options.no_ai && self.module_enabled(crate::modules::ModuleId::Agentic) {
            steps.push(WelcomeStep::new(
                "agents",
                "Meet the agents",
                "Start a chat with an agent, or leave them off",
                marked("agents"),
                "New Chat",
                run("agents"),
            ));
        }
        steps.push(WelcomeStep::new(
            "vs_keys",
            "Keys from Visual Studio",
            format!(
                "{} - coming from VS Code? Run Preferences: Import VS Code Settings",
                on_off(settings.visual_studio_keys)
            ),
            marked("vs_keys") || settings.visual_studio_keys_chosen,
            if settings.visual_studio_keys {
                "Turn Off"
            } else {
                "Turn On"
            },
            run("vs_keys"),
        ));
        steps.push(WelcomeStep::new(
            "persistent",
            "Keep the background process",
            format!(
                "{} - keeps language servers warm between windows",
                on_off(settings.persistent_process)
            ),
            marked("persistent") || settings.persistent_process,
            if settings.persistent_process {
                "Turn Off"
            } else {
                "Turn On"
            },
            run("persistent"),
        ));
        steps.push(WelcomeStep::new(
            "servers",
            "Set up language servers",
            "See which servers are ready for your languages",
            marked("servers"),
            "Open Tools",
            run("servers"),
        ));
        steps
    }

    /// Feeds the welcome page its release line once and its checklist whenever it changed.
    pub(super) fn chrome_feed_welcome(&mut self) {
        if self.welcome.root().is_none() {
            return;
        }
        if !self.chrome.welcome_fed {
            self.chrome.welcome_fed = true;
            self.welcome
                .set_release_info(&mut self.ui, RELEASE_NAME, RELEASE_VERSION);
            // Hide or Show on the page is the person's, the setting only says where it started.
            let hidden = self.settings.borrow().welcome_checklist_hidden;
            self.welcome
                .set_checklist_hidden(&mut self.ui, hidden, &self.theme);
            self.chrome.welcome_laid = None;
        }
        let steps = self.chrome_welcome_steps();
        let agents_visible =
            !self.options.no_ai && self.module_enabled(crate::modules::ModuleId::Agentic);
        self.welcome
            .set_agents_visible(&mut self.ui, agents_visible, &self.theme);
        self.welcome.set_checklist(&mut self.ui, steps, &self.theme);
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
                        self.set_status("Agentic module is disabled.", true);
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
