//! The right end of the unified top bar (C# `DawnScene.Modes.cs`, `DawnScene.CompactTitleBar.cs`):
//! the four workspace mode pills `[</> Code] [Engine] [Agentic] [>_ Terminal]` before the window buttons,
//! the centered title ("Welcome  -  folder") and the quiet build line after it.

use glam::vec2;
use horizon::SceneContext;
use horizon::desktop::{DesktopSnapshot, FrameInsets};
use horizon_core::{Insets, Origin, Rect};
use horizon_layout::{Fill, Style};
use horizon_ui::controls::Button;
use horizon_ui::display::{ImageFit, ImageView};
use horizon_ui::menus::MenuBar;
use horizon_ui::motion::{MotionTokens, ease_enter};
use horizon_ui::panels::TitleBar;
use horizon_ui::theme::Tone;
use horizon_ui::{Action, Paint, Widget, WidgetId};

use super::super::HexApp;
use super::engine_pill;
use crate::theme::{AppIconVariant, MainMenuController};

/// The release the build line and the welcome page name (C# `HexIdentity`).
pub(in crate::app) const RELEASE_NAME: &str = "Adderall";
/// The version of that release.
pub(in crate::app) const RELEASE_VERSION: &str = "4.0.9";

/// The height of a mode segment, the outer capsule track (`32px` with `3px` inset), and gap.
pub(super) const PILL_H: f32 = 26.0;
const CAPSULE_PAD: f32 = 3.0;
const PILL_GAP: f32 = 2.0;
const ICON_ONLY_W: f32 = 36.0;
const ICON_ONLY_BREAKPOINT: f32 = 1280.0;
/// Room between the capsule and the window buttons.
const PILLS_TO_BUTTONS: f32 = 14.0;
/// In front of the title bar and the menu on it.
pub(super) const PILL_Z: i32 = 10;

/// The workspace modes of the pills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::app) enum WorkspaceMode {
    /// The code and designer workspace.
    #[default]
    Dawn,
    /// The game engine workspace.
    Engine,
    /// The agents' workspace.
    Agentic,
    /// The terminal workspace.
    Dusk,
}

impl WorkspaceMode {
    const ALL: [Self; 4] = [Self::Dawn, Self::Engine, Self::Agentic, Self::Dusk];

    const fn label(self) -> &'static str {
        match self {
            Self::Dawn => "Code",
            Self::Engine => "Engine",
            Self::Agentic => "Agentic",
            Self::Dusk => "Terminal",
        }
    }

    const fn icon(self) -> &'static str {
        match self {
            Self::Dawn => "code",
            Self::Engine => "package",
            Self::Agentic => "robot",
            Self::Dusk => "terminal",
        }
    }

    pub(super) const fn tooltip(self) -> &'static str {
        match self {
            Self::Dawn => "Code and layouts",
            Self::Engine => "The game engine workspace",
            Self::Agentic => "Work with agents",
            Self::Dusk => "The terminal workspace",
        }
    }
}

/// Per-instance mode pill state held in [`super::ShellState`]. [`Default`] is cheap and does no I/O.
#[derive(Default)]
pub(super) struct ModeState {
    pills: Vec<(WorkspaceMode, WidgetId)>,
    /// Bitmask of enabled optional modes (`1 = Engine`, `2 = Agentic`, `4 = Dusk`).
    enabled_mask: u8,
    pills_built: bool,
    active: WorkspaceMode,
    /// What the pills were placed for: the room of the window's buttons, the active mode, the width of the window, and whether
    /// the Engine workspace is in a window of its own.
    placed_for: Option<(f32, u32, u32, bool)>,
    /// Segmented mode switcher track (`theme.sunken()`, `radius 8`, `theme.hairline()`).
    track_widget: Option<WidgetId>,
    /// Active thumb widget (`theme.raised()`, `Elevation::E1`).
    thumb_widget: Option<WidgetId>,
    /// Gliding thumb position/width animated on `MotionTokens::spring_snappy()`.
    thumb_right: f32,
    thumb_vel_r: f32,
    thumb_width: f32,
    thumb_vel_w: f32,
    thumb_target: Option<(f32, f32)>,
    thumb_y: f32,
    /// Smooth `160ms` incoming mode surface fade state (`Ui::set_opacity`).
    transition_mode: Option<WorkspaceMode>,
    transition_t: f32,
    /// The title and build line last written, so they are only written when they change.
    shown_title: Option<(String, String, bool)>,
    /// The width the menu was last fitted to on the title bar, and the room left of it.
    pub(super) menu_placed_for: Option<(f32, f32)>,
    /// Whether the title bar has the Hex mark.
    icon_set: bool,
    /// The room the system's own window buttons take at the left.
    system_buttons: f32,
    /// The `22×22` top-left `H` brand mark rendered left of `File`.
    icon_widget: Option<WidgetId>,
    /// The menu bar is Dusk's `Terminal  View  Help` (see `MainMenuController::set_dusk`).
    dusk_bar: bool,
    /// Compact Title Bar mode: every menu lives under the `...` hamburger (C# `CompactTitleBar`).
    compact: bool,
    /// The width the pills take on the right, from the last placement.
    pills_width: f32,
}

/// The least the Command Center takes before a menu is hidden: Back, Forward and a 240px search box
/// with their gaps. The profile pill goes and the box shrinks to this first.
const CENTER_GROUP_MIN_W: f32 = 26.0 * 2.0 + 4.0 + 8.0 + 240.0;
/// The same room on narrow windows.
const CENTER_GROUP_NARROW_W: f32 = 344.0;
const NARROW_BREAKPOINT: f32 = 1100.0;
/// Incoming mode surface fade duration (seconds).
const MODE_FADE_SECS: f32 = 0.16;
const CAPTION_RESERVE_FALLBACK: f32 = 144.0;
/// Segmented mode switcher track (`theme.sunken()`, `radius 8`, `1px theme.hairline()`).
struct SegmentedTrack;

impl Widget for SegmentedTrack {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &horizon_graphics::Font, available: glam::Vec2) -> glam::Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let r: Rect = ctx.bounds;
        ctx.canvas.rounded_rect(r, 8.0, ctx.theme.sunken());
        ctx.canvas.stroke_rect(r, 8.0, 1.0, ctx.theme.hairline());
    }
}

/// Active mode switcher thumb with C#-style accent-tinted fill and subtle `1px` accent rim.
struct SegmentedThumb;

impl Widget for SegmentedThumb {
    fn hit_test_visible(&self) -> bool {
        false
    }

    fn measure(&self, _font: &horizon_graphics::Font, available: glam::Vec2) -> glam::Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let fill = ctx
            .theme
            .accent
            .with_alpha(if ctx.theme.is_dark() { 0.22 } else { 0.15 });
        let rim = ctx.theme.accent.with_alpha(0.40);
        ctx.canvas.rounded_rect(ctx.bounds, 6.0, fill);
        ctx.canvas.stroke_rect(ctx.bounds, 6.0, 1.0, rim);
    }
}

/// Width of an icon + label `horizon_ui::Button` with the theme's horizontal padding (`12 * 2`),
/// the Codicon room (`round(line * 1.34)`), the icon-to-label gap (`7`), and a small safety pad.
fn pill_button_width(font: &horizon_graphics::Font, label: &str, px: f32) -> f32 {
    let line = font.line_height(px);
    let icon_room = (line * (0.9 + 0.22 * 2.0)).round();
    (font.measure(label, px).x + 24.0 + icon_room + 7.0 + 4.0).ceil()
}

/// The width a menu title takes in `MenuBar`: its text at 14px scaled to `px`, 13px of padding
/// a side at the same scale, and never under 40.
fn menu_title_width(font: &horizon_graphics::Font, title: &str, px: f32) -> f32 {
    let scale = (px / 14.0).clamp(0.75, 1.5);
    (font.measure(title, 14.0 * scale).x + 26.0 * scale).max(40.0)
}

/// Advances one critically/under-damped spring coordinate using `MotionTokens::spring_snappy()`.
fn step_spring(pos: &mut f32, vel: &mut f32, target: f32, dt: f32) -> bool {
    let preset = MotionTokens::spring_snappy();
    let omega = std::f32::consts::TAU / preset.response.max(0.05);
    let zeta = preset.damping_ratio.max(0.1);
    // The whole frame time (up to 0.25s), so the glide keeps pace at 10 frames a second, taken in
    // steps of at most 1/60s so the spring stays stable.
    let mut left = dt.clamp(0.0, 0.25);
    while left > 0.0 {
        let step_dt = left.min(1.0 / 60.0);
        left -= step_dt;
        let x = *pos - target;
        let accel = -omega * omega * x - 2.0 * zeta * omega * *vel;
        *vel += accel * step_dt;
        *pos += *vel * step_dt;
        if (target - *pos).abs() < 0.25 && vel.abs() < 2.0 {
            *pos = target;
            *vel = 0.0;
            return false;
        }
    }
    true
}

impl HexApp {
    /// Width reserved by the mode pills on the right of the title bar (excluding window buttons).
    pub(in crate::app) fn shell_mode_pills_width(&self) -> f32 {
        self.shell_state.modes.pills_width
    }

    /// The pill of a mode, while its module is there.
    pub(super) fn shell_mode_pill(&self, mode: WorkspaceMode) -> Option<WidgetId> {
        self.shell_state.modes.pills.iter().find(|(of, _)| *of == mode).map(|(_, id)| *id)
    }

    /// The workspace mode the pills show as active.
    #[allow(dead_code)] // for the host once Agentic and Dusk are workspaces of their own
    pub(in crate::app) fn shell_workspace_mode(&self) -> WorkspaceMode {
        self.shell_state.modes.active
    }

    /// Makes `mode` the active pill (the host calls this when it switches workspace).
    #[allow(dead_code)] // for the host once Agentic and Dusk are workspaces of their own
    pub(in crate::app) fn shell_set_workspace_mode(&mut self, mode: WorkspaceMode) {
        if self.shell_state.modes.active != mode {
            self.shell_state.modes.active = mode;
            self.shell_state.modes.placed_for = None;
        }
    }

    /// Makes the pills the first time, keeps them where the window buttons end, and keeps the
    /// title bar's title and build line in step with the document and folder. Called by
    /// [`HexApp::shell_frame`] every frame; cheap while nothing changed.
    pub(super) fn shell_sync_chrome(&mut self, dt: f32) {
        // Agents can be switched by their own commands: the pill follows.
        let agentic = self.agentic_is_active();
        let shown = self.shell_state.modes.active;
        if agentic && shown == WorkspaceMode::Dawn {
            self.shell_set_workspace_mode(WorkspaceMode::Agentic);
        } else if !agentic && shown == WorkspaceMode::Agentic {
            self.shell_set_workspace_mode(WorkspaceMode::Dawn);
        }
        let dusk = self.dusk_active();
        if self.shell_state.modes.dusk_bar != dusk {
            self.shell_state.modes.dusk_bar = dusk;
            self.shell_state.menus.set_dusk(dusk);
            self.shell_state.menu_dirty = true;
            self.shell_state.modes.menu_placed_for = None;
            self.shell_state.modes.placed_for = None;
            self.shell_state.modes.shown_title = None;
        }
        self.shell_step_mode_motion(dt);
        self.shell_sync_title();
        let Some(bar_id) = self.title_bar else {
            return;
        };
        self.shell_set_title_icon(bar_id);
        self.shell_place_menu_in_title_bar(bar_id);
        self.shell_sync_mode_pills();
        if self.shell_state.modes.enabled_mask == 0 {
            if let Some(track) = self.shell_state.modes.track_widget {
                self.ui.set_visible(track, false);
            }
            if let Some(thumb) = self.shell_state.modes.thumb_widget {
                self.ui.set_visible(thumb, false);
            }
            for &(_, id) in &self.shell_state.modes.pills {
                self.ui.set_visible(id, false);
            }
            self.shell_hide_engine_pill();
            if self.shell_state.modes.pills_width != 0.0 {
                self.shell_state.modes.pills_width = 0.0;
                self.shell_state.modes.menu_placed_for = None;
                self.ui.request_redraw();
            }
            return;
        }
        let Some((room, height)) = self
            .ui
            .get::<TitleBar>(bar_id)
            .map(|bar| (bar.buttons_room(), bar.bar_height()))
        else {
            return;
        };
        let active = self.shell_state.modes.active;
        let is_out = self.engine_state.out.is_some();
        let key = (room, active as u32, self.last_viewport.x.to_bits(), is_out);
        if self.shell_state.modes.placed_for == Some(key) {
            return;
        }
        self.shell_state.modes.placed_for = Some(key);

        let font = self.ui.font.clone();
        let px = self
            .theme
            .typography()
            .ui_px(&font, horizon_ui::theme::TextRole::Body);
        let pills = self.shell_state.modes.pills.clone();
        let icon_only = self.last_viewport.x > 0.0 && self.last_viewport.x < ICON_ONLY_BREAKPOINT;
        // Short of room for every menu: the pills that are not active drop their words first.
        let compact = !icon_only && !self.shell_menus_fit(bar_id, room, &font, px);
        let y = ((height - PILL_H) * 0.5).max(0.0).round();
        let mut from_right = room + PILLS_TO_BUTTONS + CAPSULE_PAD;
        let mut thumb_at: Option<(f32, f32)> = None;
        self.shell_hide_engine_pill();
        let mut engine_at = None;
        for (mode, id) in pills.into_iter().rev() {
            self.ui.set_visible(id, true);
            let icon_only = icon_only || (compact && mode != active);
            let width = if icon_only {
                ICON_ONLY_W
            } else {
                pill_button_width(&font, mode.label(), px)
            };
            if mode == WorkspaceMode::Engine {
                engine_at = Some((id, from_right, width));
                from_right += engine_pill::WIDTH;
            }
            self.ui.set_style(
                id,
                Style {
                    anchor: Origin::TopRight,
                    pivot: Some(Origin::TopRight),
                    position: vec2(-from_right, y),
                    size: vec2(width, PILL_H),
                    ..Style::default()
                },
            );
            if let Some(button) = self.ui.get_mut::<Button>(id) {
                button.primary = false;
                button.set_flat(true);
                button.set_suppress_selected_fill(true);
                button.set_selected(mode == active);
                // The active pill keeps the accent under the pointer, not the neutral hover grey
                // over its thumb.
                button.set_tone(if mode == active {
                    Tone::Accent
                } else {
                    Tone::Neutral
                });
                button.label = if icon_only {
                    String::new()
                } else {
                    mode.label().to_owned()
                };
                if icon_only {
                    button.set_padding(Insets::ZERO);
                    button.set_icon_size(Some(16.0));
                } else {
                    button.set_padding(Insets::new(12.0, 4.0, 12.0, 4.0));
                    button.set_icon_size(None);
                }
            }
            if mode == active {
                thumb_at = Some((width, from_right));
            }
            from_right += width + PILL_GAP;
        }
        if let Some((id, from_right, width)) = engine_at {
            self.shell_place_engine_pill(id, from_right, width, y);
        }
        let capsule_right = room + PILLS_TO_BUTTONS;
        let capsule_w = (from_right - PILL_GAP + CAPSULE_PAD - capsule_right).max(0.0);
        let capsule_h = PILL_H + CAPSULE_PAD * 2.0;
        let capsule_y = (y - CAPSULE_PAD).max(0.0);
        let track = match self.shell_state.modes.track_widget {
            Some(id) => id,
            None => {
                let id = self.ui.add(SegmentedTrack);
                self.ui.set_z(id, PILL_Z - 2);
                self.shell_state.modes.track_widget = Some(id);
                id
            }
        };
        self.ui.set_visible(track, true);
        self.ui.set_style(
            track,
            Style {
                anchor: Origin::TopRight,
                pivot: Some(Origin::TopRight),
                position: vec2(-capsule_right, capsule_y),
                size: vec2(capsule_w, capsule_h),
                ..Style::default()
            },
        );
        if let Some((tw, tr)) = thumb_at {
            let created = self.shell_state.modes.thumb_widget.is_none();
            let thumb = match self.shell_state.modes.thumb_widget {
                Some(id) => id,
                None => {
                    let id = self.ui.add(SegmentedThumb);
                    self.ui.set_z(id, PILL_Z - 1);
                    self.shell_state.modes.thumb_widget = Some(id);
                    id
                }
            };
            self.ui.set_visible(thumb, true);
            self.shell_state.modes.thumb_target = Some((tw, tr));
            self.shell_state.modes.thumb_y = y;
            let reduce = self.ui.appearance().reduce_motion;
            if created || reduce {
                self.shell_state.modes.thumb_width = tw;
                self.shell_state.modes.thumb_right = tr;
                self.shell_state.modes.thumb_vel_w = 0.0;
                self.shell_state.modes.thumb_vel_r = 0.0;
            }
            self.ui.set_style(
                thumb,
                Style {
                    anchor: Origin::TopRight,
                    pivot: Some(Origin::TopRight),
                    position: vec2(-self.shell_state.modes.thumb_right, y),
                    size: vec2(self.shell_state.modes.thumb_width, PILL_H),
                    ..Style::default()
                },
            );
        }
        self.shell_state.modes.pills_width = capsule_w + PILLS_TO_BUTTONS;
        self.shell_state.modes.menu_placed_for = None;
        self.ui.request_redraw();
    }

    /// Drives the `160ms` incoming mode surface opacity fade and the `SegmentedThumb` snappy
    /// spring glide. Zero-cost when settled.
    fn shell_step_mode_motion(&mut self, dt: f32) {
        let reduce = self.ui.appearance().reduce_motion;
        let active = self.shell_state.modes.active;
        if self.shell_state.modes.transition_mode != Some(active) {
            let first = self.shell_state.modes.transition_mode.is_none();
            self.shell_state.modes.transition_mode = Some(active);
            self.shell_state.modes.transition_t = if first || reduce { 1.0 } else { 0.0 };
        }
        let mut moving = false;
        if self.shell_state.modes.transition_t < 1.0 {
            self.shell_state.modes.transition_t =
                (self.shell_state.modes.transition_t + dt.max(0.0) / MODE_FADE_SECS).min(1.0);
            let opacity = ease_enter(self.shell_state.modes.transition_t);
            let wb = self.workbench_host;
            let agentic = self.agentic_state_widget();
            let engine = self.engine_state_widget();
            let target = match active {
                WorkspaceMode::Dawn | WorkspaceMode::Dusk => wb,
                WorkspaceMode::Agentic => agentic,
                WorkspaceMode::Engine => engine,
            };
            for id in [wb, agentic, engine].into_iter().flatten() {
                let value = if Some(id) == target { opacity } else { 1.0 };
                self.ui.set_opacity(id, value);
            }
            moving = true;
        }
        if let (Some(thumb), Some((tw, tr))) = (
            self.shell_state.modes.thumb_widget,
            self.shell_state.modes.thumb_target,
        ) {
            let settled = (self.shell_state.modes.thumb_right - tr).abs() < 0.25
                && (self.shell_state.modes.thumb_width - tw).abs() < 0.25
                && self.shell_state.modes.thumb_vel_r.abs() < 2.0
                && self.shell_state.modes.thumb_vel_w.abs() < 2.0;
            if !settled {
                if reduce {
                    self.shell_state.modes.thumb_right = tr;
                    self.shell_state.modes.thumb_width = tw;
                    self.shell_state.modes.thumb_vel_r = 0.0;
                    self.shell_state.modes.thumb_vel_w = 0.0;
                } else {
                    let _ = step_spring(
                        &mut self.shell_state.modes.thumb_right,
                        &mut self.shell_state.modes.thumb_vel_r,
                        tr,
                        dt,
                    );
                    let _ = step_spring(
                        &mut self.shell_state.modes.thumb_width,
                        &mut self.shell_state.modes.thumb_vel_w,
                        tw,
                        dt,
                    );
                    moving = true;
                }
                let y = self.shell_state.modes.thumb_y;
                self.ui.set_style(
                    thumb,
                    Style {
                        anchor: Origin::TopRight,
                        pivot: Some(Origin::TopRight),
                        position: vec2(-self.shell_state.modes.thumb_right, y),
                        size: vec2(self.shell_state.modes.thumb_width, PILL_H),
                        ..Style::default()
                    },
                );
            }
        }
        moving |= self.engine_morph_step(dt);
        if moving {
            self.ui.request_redraw();
        }
    }

    /// The orange Hex mark at the left end of the title bar (C# `HexIdentity.ICON`), once.
    /// Rendered as its own `20×20` `ImageView` so the full-color orange PNG is never tinted by
    /// the Aero Blue theme accent or skipped when `TitleBar::icon_file` is empty.
    fn shell_set_title_icon(&mut self, bar_id: WidgetId) {
        let start = 14.0 + self.shell_state.modes.system_buttons;
        if self.shell_state.modes.icon_set {
            let icon = self.shell_state.modes.icon_widget;
            // Asking for the style to change it wakes the window, so it is looked at first.
            let moved = icon
                .and_then(|id| self.ui.style(id))
                .is_some_and(|style| style.position.x != start);
            if let Some(style) = icon.filter(|_| moved).and_then(|id| self.ui.style_mut(id)) {
                style.position.x = start;
                let at = style.position;
                self.guidance_mount_mark(at, 0.0, 0);
                if let Some(bar) = self.ui.get_mut::<TitleBar>(bar_id) {
                    bar.leading_inset = start + 28.0;
                }
                self.layout_dirty = true;
            }
            return;
        }
        self.shell_state.modes.icon_set = true;
        let Some(height) = self.ui.get::<TitleBar>(bar_id).map(TitleBar::bar_height) else {
            return;
        };
        if let Some(bar) = self.ui.get_mut::<TitleBar>(bar_id) {
            bar.set_icon_image(None);
            bar.leading_inset = start + 28.0;
        }
        let image = AppIconVariant::Stable.decode().ok();
        let mut view = ImageView::new(image);
        view.fit = ImageFit::Contain;
        view.align = Origin::Center;
        let side = 22.0;
        let y = ((height - side) * 0.5).max(0.0).round();
        self.guidance_mount_mark(vec2(start, y), side, PILL_Z + 1);
        let id = self.ui.add(view);
        self.ui.set_style(
            id,
            Style {
                anchor: Origin::TopLeft,
                pivot: Some(Origin::TopLeft),
                position: vec2(start, y),
                size: vec2(side, side),
                ..Style::default()
            },
        );
        self.ui.set_z(id, PILL_Z);
        self.shell_state.modes.icon_widget = Some(id);
    }

    /// Leaves room for the three buttons macOS puts in the bar. They keep their size whatever Hex's is, and are gone in
    /// full screen. Its bar moves the window where Hex has nothing to press.
    pub(in crate::app) fn shell_share_title_bar(&mut self, c: &mut SceneContext<'_>) {
        if !cfg!(target_os = "macos") {
            return;
        }
        let full = c
            .resources
            .get::<DesktopSnapshot>()
            .is_some_and(|window| window.fullscreen);
        self.shell_state.modes.system_buttons = if full {
            0.0
        } else {
            FrameInsets::MACOS_TRAFFIC_LIGHTS.leading / self.interface_scale.max(0.1)
        };
        let under = self.ui.hovered();
        let empty = under.is_none() || under == self.title_bar;
        let below = c.input.mouse.y > self.shell_frame_insets().top;
        let menu = self.shell_state.menus.is_open(&self.ui);
        c.commands.set_window_movable(below || (empty && !menu));
    }

    /// Puts the menu on the title bar, right of the mark, as wide as its titles are, and keeps
    /// the title clear of it (the plain frame; the decorated one has a command strip).
    fn shell_place_menu_in_title_bar(&mut self, bar_id: WidgetId) {
        let Some(menu_id) = self.menu_bar else {
            return;
        };
        if self.shell_frame_decorated() {
            return;
        }
        let font = self.ui.font.clone();
        let Some((left, height)) = self
            .ui
            .get::<TitleBar>(bar_id)
            .map(|bar| (bar.leading_inset + bar.icon_room(), bar.bar_height()))
        else {
            return;
        };
        self.shell_fit_menu_titles(left);
        let Some(width) = self
            .ui
            .get::<MenuBar>(menu_id)
            .map(|bar| bar.ideal_width(&font).ceil())
        else {
            return;
        };
        if self.shell_state.modes.menu_placed_for == Some((width, left)) {
            return;
        }
        self.shell_state.modes.menu_placed_for = Some((width, left));
        if let Some(style) = self.ui.style_mut(menu_id) {
            style.anchor = Origin::TopLeft;
            style.pivot = Some(Origin::TopLeft);
            style.fill = Fill::None;
            style.position = vec2(left, 0.0);
            style.size = vec2(width, height);
            style.margin = Insets::ZERO;
        }
        self.ui.set_z(menu_id, PILL_Z);
        if let Some(bar) = self.ui.get_mut::<TitleBar>(bar_id) {
            bar.content_width = width;
        }
        self.layout_dirty = true;
        self.ui.request_redraw();
    }

    /// Whether every menu fits on the title bar with all four pills spelled out.
    fn shell_menus_fit(
        &self,
        bar_id: WidgetId,
        buttons_room: f32,
        font: &horizon_graphics::Font,
        px: f32,
    ) -> bool {
        let modes = &self.shell_state.modes;
        if modes.compact || modes.dusk_bar || self.shell_frame_decorated() {
            return true;
        }
        if self.last_viewport.x < NARROW_BREAKPOINT {
            return true;
        }
        let Some(left) = self
            .ui
            .get::<TitleBar>(bar_id)
            .map(|bar| bar.leading_inset + bar.icon_room())
        else {
            return true;
        };
        let menus: f32 = self
            .shell_state
            .menus
            .current_titles()
            .into_iter()
            .map(|title| menu_title_width(font, title, px))
            .sum();
        let pills: f32 = modes
            .pills
            .iter()
            .map(|(mode, _)| pill_button_width(font, mode.label(), px) + PILL_GAP)
            .sum::<f32>()
            + engine_pill::WIDTH
            + CAPSULE_PAD * 2.0
            + PILLS_TO_BUTTONS;
        menus <= self.last_viewport.x - left - pills - buttons_room - CENTER_GROUP_MIN_W - 32.0
    }

    /// Folds the menus that do not fit left of the title into `...` (C# `DawnScene.CompactTitleBar`
    /// `BuildCompactAppMenu`), or all of them in Compact Title Bar mode. Rebuilds the bar when the
    /// fold changes: [`MainMenuController::sync_state`] sees the new shape on the next frame.
    fn shell_fit_menu_titles(&mut self, left: f32) {
        let fold = if self.shell_state.modes.dusk_bar {
            None
        } else if self.shell_state.modes.compact {
            Some(0)
        } else {
            let font = self.ui.font.clone();
            let px = self
                .theme
                .typography()
                .ui_px(&font, horizon_ui::theme::TextRole::Body);
            let widths: Vec<f32> = self
                .shell_state
                .menus
                .current_titles()
                .into_iter()
                .map(|title| menu_title_width(&font, title, px))
                .collect();
            let more = menu_title_width(&font, "...", px);
            let caption_room = self
                .title_bar
                .and_then(|id| self.ui.get::<TitleBar>(id))
                .map_or(CAPTION_RESERVE_FALLBACK, TitleBar::buttons_room);
            let center = if self.last_viewport.x < NARROW_BREAKPOINT {
                CENTER_GROUP_NARROW_W
            } else {
                CENTER_GROUP_MIN_W
            };
            // Computed with no latch, so widening from 1024×720 back to 1440×900 / 1920×1080
            // unfolds the menus at once. The Command Center moves right of them when it has to.
            let room = self.last_viewport.x
                - left
                - self.shell_state.modes.pills_width
                - caption_room
                - center
                - 32.0;
            if self.last_viewport.x <= 0.0 {
                None
            } else {
                MainMenuController::fold_for_width(&widths, room, more)
            }
        };
        if self.shell_state.menus.fold() != fold {
            self.shell_state.menus.set_fold(fold);
            self.shell_state.menu_dirty = true;
            self.shell_state.modes.menu_placed_for = None;
            self.ui.request_redraw();
        }
    }

    /// Whether Compact Title Bar mode is on.
    #[allow(dead_code)] // for the settings panel
    pub(in crate::app) fn shell_compact_title_bar(&self) -> bool {
        self.shell_state.modes.compact
    }

    /// Turns Compact Title Bar mode on or off (`view.toggle_compact_title_bar`).
    pub(in crate::app) fn shell_set_compact_title_bar(&mut self, on: bool) {
        if self.shell_state.modes.compact == on {
            return;
        }
        self.shell_state.modes.compact = on;
        self.shell_state.modes.menu_placed_for = None;
        self.set_status(
            if on {
                "Compact title bar enabled."
            } else {
                "Classic menu bar restored."
            },
            false,
        );
        self.ui.request_redraw();
    }

    /// The commands of this file by id: returns `true` when `id` was one of them.
    ///
    /// **Called by** `HexApp::run_command` (`view.toggle_compact_title_bar`, `shell.mode.*`).
    #[allow(dead_code)] // for `app/commands.rs`
    pub(in crate::app) fn shell_run_mode_command(&mut self, id: &str) -> bool {
        match id {
            "view.toggle_compact_title_bar" => {
                let on = !self.shell_state.modes.compact;
                self.shell_set_compact_title_bar(on);
            }
            "shell.mode.dawn" => self.shell_switch_mode(WorkspaceMode::Dawn),
            "shell.mode.engine" => self.shell_switch_mode(WorkspaceMode::Engine),
            "shell.mode.agentic" => self.shell_switch_mode(WorkspaceMode::Agentic),
            "shell.mode.dusk" => self.shell_switch_mode(WorkspaceMode::Dusk),
            _ => return false,
        }
        true
    }

    /// What a pill does: each workspace leaves the others cleanly (Engine, Agentic and Dusk are
    /// one at a time), then the pill's own workspace is entered.
    pub(in crate::app) fn shell_switch_mode(&mut self, mode: WorkspaceMode) {
        if mode == WorkspaceMode::Engine && !self.module_enabled(crate::modules::ModuleId::Engine) {
            self.set_status("Engine module is disabled.", true);
            return;
        }
        if mode == WorkspaceMode::Engine && self.engine_state.out.is_some() {
            // It is beside this window, whatever this one shows.
            self.engine_window_to_front();
            return;
        }
        if mode == WorkspaceMode::Agentic && !self.module_enabled(crate::modules::ModuleId::Agentic)
        {
            self.set_status("Agentic module is disabled.", true);
            return;
        }
        if mode == WorkspaceMode::Dusk && !self.module_enabled(crate::modules::ModuleId::Dusk) {
            self.set_status("Terminal module is disabled.", true);
            return;
        }
        if mode != WorkspaceMode::Dusk && self.dusk_active() {
            self.dusk_leave();
        }
        if mode != WorkspaceMode::Engine && self.engine_active() {
            if mode == WorkspaceMode::Dawn {
                self.engine_morph_start(false);
            }
            self.engine_leave();
        }
        if mode != WorkspaceMode::Agentic && self.agentic_is_active() {
            self.agentic_set_active(false);
        }
        match mode {
            WorkspaceMode::Dawn => self.shell_set_workspace_mode(WorkspaceMode::Dawn),
            WorkspaceMode::Engine => self.engine_enter(),
            WorkspaceMode::Agentic => {
                self.agentic_set_active(true);
                if self.agentic_is_active() {
                    self.shell_set_workspace_mode(WorkspaceMode::Agentic);
                }
            }
            WorkspaceMode::Dusk => {
                if self.engine_active() {
                    self.engine_leave();
                }
                self.dusk_enter();
            }
        }
    }

    fn mode_enabled_mask(&self) -> u8 {
        let mut mask = 0u8;
        if self.module_enabled(crate::modules::ModuleId::Engine) {
            mask |= 1;
        }
        if self.module_enabled(crate::modules::ModuleId::Agentic) {
            mask |= 2;
        }
        if self.module_enabled(crate::modules::ModuleId::Dusk) {
            mask |= 4;
        }
        mask
    }

    fn mode_allowed(mode: WorkspaceMode, mask: u8) -> bool {
        match mode {
            WorkspaceMode::Dawn => true,
            WorkspaceMode::Engine => mask & 1 != 0,
            WorkspaceMode::Agentic => mask & 2 != 0,
            WorkspaceMode::Dusk => mask & 4 != 0,
        }
    }

    /// Reconciles the titlebar mode pills with enabled modules. When all 3 optional modes are
    /// disabled (`--no-module`), allocates zero optional pill widgets and hides the capsule.
    pub(in crate::app) fn shell_sync_mode_pills(&mut self) {
        let mask = self.mode_enabled_mask();
        if self.shell_state.modes.pills_built && self.shell_state.modes.enabled_mask == mask {
            return;
        }
        self.shell_state.modes.pills_built = true;
        self.shell_state.modes.enabled_mask = mask;
        self.shell_state.modes.placed_for = None;
        self.shell_state.modes.menu_placed_for = None;

        // If the active mode was just disabled, leave it cleanly for Dawn.
        if !Self::mode_allowed(self.shell_state.modes.active, mask) {
            self.shell_switch_mode(WorkspaceMode::Dawn);
        }

        if mask == 0 {
            for &(_, id) in &self.shell_state.modes.pills {
                self.ui.set_visible(id, false);
            }
            if let Some(track) = self.shell_state.modes.track_widget {
                self.ui.set_visible(track, false);
            }
            if let Some(thumb) = self.shell_state.modes.thumb_widget {
                self.ui.set_visible(thumb, false);
            }
            self.shell_state.modes.pills_width = 0.0;
            self.ui.request_redraw();
            return;
        }

        // Reuse existing widgets for enabled modes, hide disabled ones, and only allocate
        // widgets for modes that are actually enabled.
        let existing = std::mem::take(&mut self.shell_state.modes.pills);
        let mut hidden: Vec<(WorkspaceMode, WidgetId)> = Vec::new();
        let mut next: Vec<(WorkspaceMode, WidgetId)> = Vec::new();
        for mode in WorkspaceMode::ALL {
            let found = existing.iter().find(|(m, _)| *m == mode).map(|(_, id)| *id);
            if Self::mode_allowed(mode, mask) {
                let id = match found {
                    Some(id) => {
                        self.ui.set_visible(id, true);
                        id
                    }
                    None => {
                        let mut button = Button::new(mode.label())
                            .with_flat(true)
                            .with_focusable(false)
                            .with_icon(mode.icon());
                        button.set_animated(false);
                        let id = self.ui.add(button);
                        self.ui.set_z(id, PILL_Z);
                        self.ui.set_tooltip(id, Some(mode.tooltip()));
                        id
                    }
                };
                next.push((mode, id));
            } else if let Some(id) = found {
                self.ui.set_visible(id, false);
                hidden.push((mode, id));
            }
        }
        next.extend(hidden);
        self.shell_state.modes.pills = next;
        self.ui.request_redraw();
    }

    /// Keep the top bar free of centered title/caption text across all modes and widths so it
    /// never collides with the Command Center or mode pills.
    fn shell_sync_title(&mut self) {
        let Some(bar_id) = self.title_bar else {
            return;
        };
        let needs_write = self.ui.get::<TitleBar>(bar_id).is_some_and(|bar| {
            !bar.title.is_empty() || !bar.caption.is_empty() || bar.document_modified
        });
        if !needs_write {
            return;
        }
        if let Some(bar) = self.ui.get_mut::<TitleBar>(bar_id) {
            bar.title.clear();
            bar.caption.clear();
            bar.document_modified = false;
        }
        self.shell_state.modes.shown_title = Some((String::new(), String::new(), false));
        self.ui.request_redraw();
    }

    /// What a pressed pill does. Returns `true` when `widget` is a pill (its action is consumed).
    ///
    /// **Called by** [`HexApp::shell_route_menu_action`], so `drain_ui_actions` needs no new hook.
    pub(super) fn shell_route_mode_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        if self.shell_route_engine_pill(widget, action) {
            return true;
        }
        let Some(&(mode, _)) = self
            .shell_state
            .modes
            .pills
            .iter()
            .find(|(_, id)| *id == widget)
        else {
            return false;
        };
        if !matches!(action, Action::Pressed) {
            return true;
        }
        self.shell_switch_mode(mode);
        true
    }
}
