//! Guided compiler toolchain & language server setup UI (port of C# `HexServerSetup` &
//! `DawnScene.LanguageServersWindow`).
//!
//! Features:
//! - Status-bar `⚠ Set Up <Lang>` pill and spinner while servers start.
//! - Floating `GuidedSetupWindow` (`Overview` | `<Language>` | `All Languages`) with a 3-stage
//!   dependency pipeline (`1. Environment` -> `2. Language Server` -> `3. Project Readiness`),
//!   one-click `Set Up Everything`, per-step `Install` and `Copy`, sequential background runner
//!   (no console window), and expandable smooth-scrollable output log drawer.
//! - Automatic Windows Registry `PATH` refresh, re-probe, and live LSP attach once a server
//!   finishes installing (no restart or file reopen required).
//!
//! Nothing here installs or starts anything without user action (except probing `--version`
//! asynchronously when the guided window opens or after an install step completes).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use glam::Vec2;
use horizon::core::{Color, Rect};
use horizon::graphics::Font;
use horizon::input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon::ui::{Action, Cursor, EventCtx, FloatingWindow, Paint, Widget, WidgetId, WindowSize};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::State;

use crate::app::shell::{NoticeAction, NoticeSeverity};
use crate::app::windows::{Mounted, mount_window};
use crate::bridge::AppAction;
use crate::tools::catalog::{LanguageServerSpec, ServerCatalog};
use crate::tools::lifecycle::{MissingServerNotice, ServerSelection};
use crate::tools::programs;
use crate::tools::setup_flow::{
    ProjectFact, SetupFound, SetupProbeResult, SetupRunItem, SetupRunnerEvent,
    SetupState as StepState, SetupStep, SetupStepKind, runnable_in_order, spawn_probe,
    spawn_runner, steps_for,
};

/// Default status bar text for the setup item.
pub(in crate::app) const SET_UP_TEXT: &str = "\u{26a0} Set Up";
/// Maximum notices retained (one per server).
const MAX_NOTICES: usize = 16;
const MAX_LOG_LINES: usize = 500;

const HEIGHT: f32 = 620.0;
const MIN_W: f32 = 660.0;
const MIN_H: f32 = 420.0;
const NAV_W: f32 = 196.0;
const LOG_HEADER_H: f32 = 28.0;
const LOG_BODY_H: f32 = 148.0;
const LOG_LINE_H: f32 = 16.0;
const SCROLL_K: f32 = 32.0;
/// The window's footer button that probes the toolchains again.
const CHECK_AGAIN_COMMAND: u64 = 0x4845_5803;

/// Featured languages shown in the left navigation & Overview summary.
const FEATURED_LANGS: &[(&str, &str)] = &[
    ("python", "Python"),
    ("csharp", "C#"),
    ("d", "D"),
    ("cpp", "C / C++"),
    ("rust", "Rust"),
    ("typescript", "TypeScript"),
    ("go", "Go"),
    ("hidl", "HIDL"),
];

fn display_lang_name(server_name: &str) -> &str {
    for &(key, label) in FEATURED_LANGS {
        if key.eq_ignore_ascii_case(server_name) {
            return label;
        }
    }
    server_name
}

fn lang_for_extension(path: &Path) -> Option<(&'static str, &'static str)> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "py" | "pyi" => Some(("python", "Python")),
        "cs" => Some(("csharp", "C#")),
        "d" | "di" => Some(("d", "D")),
        "c" | "h" | "cpp" | "hpp" | "cc" | "cxx" | "hh" | "hxx" => Some(("cpp", "C / C++")),
        "rs" => Some(("rust", "Rust")),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => {
            Some(("typescript", "TypeScript"))
        }
        "go" => Some(("go", "Go")),
        "hor" => Some(("hidl", "HIDL")),
        _ => None,
    }
}

/// Active view inside [`GuidedSetupWindow`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum SetupTab {
    Overview,
    AllLanguages,
    Language(String),
}

/// One line in the expandable output log drawer.
#[derive(Debug, Clone)]
struct LogLine {
    text: String,
    is_stderr: bool,
    is_system: bool,
}

/// Snapshot of state pushed into [`GuidedSetupWindow`] by `HexApp`.
#[derive(Debug, Clone, Default)]
struct SetupSnapshot {
    catalog: Option<ServerCatalog>,
    tools_found: HashMap<String, SetupFound>,
    servers_found: HashMap<String, SetupFound>,
    project_facts: HashMap<String, Vec<ProjectFact>>,
    notices: Vec<MissingServerNotice>,
    running_step: Option<String>,
    queued_steps: Vec<String>,
    failed_steps: HashMap<String, String>,
    log_lines: Vec<LogLine>,
    probing: bool,
    workspace_label: String,
}

/// User actions emitted by [`GuidedSetupWindow`].
#[derive(Debug, Clone)]
enum WindowEvent {
    RunStep(SetupRunItem),
    RunAll(Vec<SetupRunItem>),
    Copy(String),
    Trust(String),
    HideNotice(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Hit {
    Nav(SetupTab),
    SetupAll,
    Trust(String),
    HideNotice(String),
    InstallStep(String),
    CopyCmd(String),
    ToggleLog,
    SearchBox,
    AllRow(String),
}

struct GuidedSetupWindow {
    tab: SetupTab,
    snap: SetupSnapshot,
    search: String,
    search_focused: bool,
    log_open: bool,
    body_scroll: f32,
    body_target: f32,
    body_max: Cell<f32>,
    log_scroll: f32,
    log_target: f32,
    log_max: Cell<f32>,
    log_pinned_bottom: bool,
    hover: Option<Hit>,
    hits: RefCell<Vec<(Rect, Hit)>>,
    last_bounds: Cell<Rect>,
    body_rect: Cell<Rect>,
    log_rect: Cell<Rect>,
    events: Vec<WindowEvent>,
    /// The tab changed, so the host has a new title to show.
    title_changed: bool,
}

impl GuidedSetupWindow {
    fn new() -> Self {
        Self {
            tab: SetupTab::Overview,
            snap: SetupSnapshot::default(),
            search: String::new(),
            search_focused: false,
            log_open: false,
            body_scroll: 0.0,
            body_target: 0.0,
            body_max: Cell::new(0.0),
            log_scroll: 0.0,
            log_target: 0.0,
            log_max: Cell::new(0.0),
            log_pinned_bottom: true,
            hover: None,
            hits: RefCell::new(Vec::new()),
            last_bounds: Cell::new(Rect::ZERO),
            body_rect: Cell::new(Rect::ZERO),
            log_rect: Cell::new(Rect::ZERO),
            events: Vec::new(),
            title_changed: true,
        }
    }

    /// Empties the search when it is being typed in and holds text. `true` when it did.
    fn clear_focused_search(&mut self) -> bool {
        let clears = self.search_focused && !self.search.is_empty();
        if clears {
            self.search.clear();
        }
        clears
    }

    /// The window's title, once after each change of tab.
    fn take_title(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.title_changed) {
            return None;
        }
        Some(match &self.tab {
            SetupTab::Overview => "Language Setup & Toolchains".to_owned(),
            SetupTab::AllLanguages => "All Language Servers".to_owned(),
            SetupTab::Language(name) => format!("Set Up {}", display_lang_name(name)),
        })
    }

    fn take_events(&mut self) -> Vec<WindowEvent> {
        std::mem::take(&mut self.events)
    }

    fn set_tab(&mut self, tab: SetupTab) {
        if self.tab != tab {
            self.tab = tab;
            self.body_scroll = 0.0;
            self.body_target = 0.0;
            self.title_changed = true;
        }
    }

    fn set_snapshot(&mut self, snap: SetupSnapshot) {
        let grew = snap.log_lines.len() > self.snap.log_lines.len();
        self.snap = snap;
        if grew && self.log_pinned_bottom {
            let content = self.snap.log_lines.len() as f32 * LOG_LINE_H + 12.0;
            let max_s = (content - LOG_BODY_H).max(0.0);
            self.log_target = max_s;
            self.log_scroll = max_s;
        }
    }

    fn hit_at(&self, p: Vec2) -> Option<Hit> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(_, h)| h.clone())
    }

    fn steps_for_lang(&self, name: &str) -> Option<(LanguageServerSpec, Vec<SetupStep>)> {
        let catalog = self.snap.catalog.as_ref()?;
        let spec = catalog.server(name)?.clone();
        let facts = self
            .snap
            .project_facts
            .get(&spec.name)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let steps = steps_for(
            &spec,
            catalog,
            &self.snap.tools_found,
            &self.snap.servers_found,
            facts,
            self.snap.running_step.as_deref(),
            &self.snap.queued_steps,
            &self.snap.failed_steps,
        );
        Some((spec, steps))
    }

    fn lang_status(&self, name: &str) -> (StepState, Option<String>) {
        let Some((_, steps)) = self.steps_for_lang(name) else {
            return (StepState::Checking, None);
        };
        let mut worst = StepState::Ready;
        let mut version = None;
        for s in &steps {
            if s.kind == SetupStepKind::Server {
                version = s.version.clone();
            }
            if matches!(s.state, StepState::Running) {
                return (StepState::Running, version);
            }
            if matches!(s.state, StepState::Failed) {
                worst = StepState::Failed;
            } else if matches!(s.state, StepState::Queued) && worst != StepState::Failed {
                worst = StepState::Queued;
            } else if matches!(s.state, StepState::Checking)
                && !matches!(worst, StepState::Failed | StepState::Queued)
            {
                worst = StepState::Checking;
            } else if matches!(
                s.state,
                StepState::Needed | StepState::Blocked | StepState::Manual
            ) && matches!(worst, StepState::Ready | StepState::Outdated)
            {
                worst = s.state;
            } else if s.state == StepState::Outdated && worst == StepState::Ready {
                worst = StepState::Outdated;
            }
        }
        (worst, version)
    }

    fn paint_state_color(state: StepState, theme: &horizon::ui::Theme) -> Color {
        match state {
            StepState::Ready => theme.success,
            StepState::Failed => theme.danger,
            StepState::Running | StepState::Queued => theme.accent,
            StepState::Needed | StepState::Outdated | StepState::Blocked | StepState::Manual => {
                theme.warning()
            }
            StepState::Checking | StepState::Optional => theme.muted,
        }
    }

    fn paint_button(
        canvas: &mut horizon::graphics::Canvas,
        rect: Rect,
        label: &str,
        font: &Font,
        primary: bool,
        hovered: bool,
        theme: &horizon::ui::Theme,
    ) {
        let variant = if primary { Variant::Primary } else { Variant::Secondary };
        let face = Face::text(label).at(11.5);
        parts::button(canvas, font, theme, rect, face, variant, State::over(hovered));
    }

    fn paint_pill(
        canvas: &mut horizon::graphics::Canvas,
        x: f32,
        y: f32,
        label: &str,
        color: Color,
        font: &Font,
    ) -> f32 {
        let px = 10.5;
        let w = (font.measure(label, px).x + 14.0).max(52.0);
        let h = 20.0;
        let r = Rect::new(x, y, w, h);
        canvas.rounded_rect(r, h * 0.5, color.with_alpha(0.16));
        canvas.stroke_rect(r, h * 0.5, 1.0, color.with_alpha(0.45));
        let tw = font.measure(label, px).x;
        canvas.text(
            font,
            label,
            Vec2::new(
                (r.x + (r.width - tw) * 0.5).round(),
                (r.y + (r.height - font.line_height(px)) * 0.5).round(),
            ),
            px,
            color,
        );
        w
    }

    fn paint_window(&self, ctx: &mut Paint<'_>) {
        let win = ctx.bounds;
        self.last_bounds.set(win);
        let theme = ctx.theme;
        let ui_font = Font::ui();
        let ui_semi = ui_font.semibold();
        let mono_font = Font::mono();
        let border = theme.line();
        let mut hits = Vec::new();

        // Left navigation rail
        let body_top = win.y;
        let body_h = win.height;
        let nav_r = Rect::new(win.x, body_top, NAV_W, body_h);
        ctx.canvas.fill_rect(
            Rect::new(nav_r.right() - 1.0, nav_r.y, 1.0, nav_r.height),
            border,
        );
        let mut ny = body_top + 12.0;
        for (label, tab) in [
            ("Overview", SetupTab::Overview),
            ("All Languages", SetupTab::AllLanguages),
        ] {
            let row = Rect::new(win.x + 10.0, ny, NAV_W - 20.0, 28.0);
            let active = self.tab == tab;
            let hit = Hit::Nav(tab);
            if active {
                ctx.canvas
                    .rounded_rect(row, 6.0, theme.accent.with_alpha(0.18));
            } else if self.hover.as_ref() == Some(&hit) {
                ctx.canvas.rounded_rect(row, 6.0, theme.hover);
            }
            ctx.canvas.text(
                if active { &ui_semi } else { &ui_font },
                label,
                Vec2::new(
                    row.x + 12.0,
                    (row.y + (row.height - ui_font.line_height(12.5)) * 0.5).round(),
                ),
                12.5,
                if active { theme.text } else { theme.muted },
            );
            hits.push((row, hit));
            ny += 32.0;
        }
        ny += 8.0;
        ctx.canvas
            .fill_rect(Rect::new(win.x + 16.0, ny, NAV_W - 32.0, 1.0), border);
        ny += 12.0;
        ctx.canvas.text(
            &ui_semi,
            "LANGUAGES",
            Vec2::new(win.x + 20.0, ny),
            10.0,
            theme.muted,
        );
        ny += 18.0;
        for &(key, label) in FEATURED_LANGS {
            let row = Rect::new(win.x + 10.0, ny, NAV_W - 20.0, 28.0);
            let tab = SetupTab::Language(key.to_owned());
            let active = self.tab == tab;
            let hit = Hit::Nav(tab);
            if active {
                ctx.canvas
                    .rounded_rect(row, 6.0, theme.accent.with_alpha(0.18));
            } else if self.hover.as_ref() == Some(&hit) {
                ctx.canvas.rounded_rect(row, 6.0, theme.hover);
            }
            let (st, _) = self.lang_status(key);
            let dot = Self::paint_state_color(st, theme);
            ctx.canvas
                .circle(Vec2::new(row.x + 14.0, row.y + row.height * 0.5), 4.0, dot);
            ctx.canvas.text(
                if active { &ui_semi } else { &ui_font },
                label,
                Vec2::new(
                    row.x + 26.0,
                    (row.y + (row.height - ui_font.line_height(12.5)) * 0.5).round(),
                ),
                12.5,
                if active { theme.text } else { theme.muted },
            );
            hits.push((row, hit));
            ny += 31.0;
        }

        // Right content pane + bottom log drawer
        let log_total_h = if self.log_open {
            LOG_HEADER_H + LOG_BODY_H
        } else {
            LOG_HEADER_H
        };
        let pane_x = win.x + NAV_W;
        let pane_w = (win.width - NAV_W).max(0.0);
        let pane_h = (body_h - log_total_h).max(0.0);
        let pane_r = Rect::new(pane_x, body_top, pane_w, pane_h);
        self.body_rect.set(pane_r);

        let mut content_h = 0.0f32;
        ctx.canvas.clipped(pane_r, |canvas| {
            let x = pane_r.x + 20.0;
            let w = (pane_r.width - 40.0).max(0.0);
            let y0 = pane_r.y + 16.0 - self.body_scroll;
            let mut y = y0;

            match &self.tab {
                SetupTab::Overview => {
                    canvas.text(
                        &ui_semi,
                        "Workspace Toolchains",
                        Vec2::new(x, y),
                        14.0,
                        theme.text,
                    );
                    y += 20.0;
                    canvas.text(
                        &ui_font,
                        &self.snap.workspace_label,
                        Vec2::new(x, y),
                        11.5,
                        theme.muted,
                    );
                    y += 24.0;
                    for &(key, label) in FEATURED_LANGS {
                        let (st, ver) = self.lang_status(key);
                        let card = Rect::new(x, y, w, 48.0);
                        canvas.rounded_rect(card, 7.0, theme.elevated);
                        canvas.stroke_rect(card, 7.0, 1.0, border);
                        let dot = Self::paint_state_color(st, theme);
                        canvas.circle(Vec2::new(card.x + 16.0, card.y + 24.0), 4.5, dot);
                        canvas.text(
                            &ui_semi,
                            label,
                            Vec2::new(card.x + 30.0, card.y + 8.0),
                            12.5,
                            theme.text,
                        );
                        let sub = match &ver {
                            Some(v) => format!("{}  ·  v{v}", st.label()),
                            None => st.label().to_owned(),
                        };
                        canvas.text(
                            &ui_font,
                            &sub,
                            Vec2::new(card.x + 30.0, card.y + 26.0),
                            11.0,
                            theme.muted,
                        );
                        let btn = Rect::new(card.right() - 88.0, card.y + 11.0, 74.0, 26.0);
                        let btn_label = if st == StepState::Ready {
                            "Inspect"
                        } else {
                            "Set Up"
                        };
                        let hit = Hit::Nav(SetupTab::Language(key.to_owned()));
                        Self::paint_button(
                            canvas,
                            btn,
                            btn_label,
                            &ui_font,
                            st != StepState::Ready,
                            self.hover.as_ref() == Some(&hit),
                            theme,
                        );
                        if btn.y >= pane_r.y - 26.0 && btn.y <= pane_r.bottom() {
                            hits.push((btn, hit));
                        }
                        y += 56.0;
                    }
                }
                SetupTab::AllLanguages => {
                    let search_r = Rect::new(x, y, w, 30.0);
                    canvas.rounded_rect(search_r, 6.0, theme.elevated);
                    canvas.stroke_rect(
                        search_r,
                        6.0,
                        1.0,
                        if self.search_focused {
                            theme.accent
                        } else {
                            border
                        },
                    );
                    let display = if self.search.is_empty() {
                        "Filter language servers..."
                    } else {
                        self.search.as_str()
                    };
                    canvas.text(
                        &ui_font,
                        display,
                        Vec2::new(
                            search_r.x + 10.0,
                            (search_r.y + (search_r.height - ui_font.line_height(12.0)) * 0.5)
                                .round(),
                        ),
                        12.0,
                        if self.search.is_empty() {
                            theme.muted
                        } else {
                            theme.text
                        },
                    );
                    hits.push((search_r, Hit::SearchBox));
                    y += 42.0;

                    if let Some(ref catalog) = self.snap.catalog {
                        let q = self.search.trim().to_ascii_lowercase();
                        for spec in catalog.servers() {
                            if !q.is_empty()
                                && !spec.name.to_ascii_lowercase().contains(&q)
                                && !spec.command.to_ascii_lowercase().contains(&q)
                                && !spec.language_id.to_ascii_lowercase().contains(&q)
                            {
                                continue;
                            }
                            let row = Rect::new(x, y, w, 40.0);
                            let hit = Hit::AllRow(spec.name.clone());
                            let hovered = self.hover.as_ref() == Some(&hit);
                            canvas.rounded_rect(
                                row,
                                6.0,
                                if hovered { theme.hover } else { theme.elevated },
                            );
                            canvas.stroke_rect(row, 6.0, 1.0, border);
                            let (st, ver) = self.lang_status(&spec.name);
                            canvas.circle(
                                Vec2::new(row.x + 14.0, row.y + 20.0),
                                4.0,
                                Self::paint_state_color(st, theme),
                            );
                            let exts = spec.extensions.join(", ");
                            canvas.text(
                                &ui_semi,
                                &format!("{}  ({})", spec.name, spec.command),
                                Vec2::new(row.x + 28.0, row.y + 6.0),
                                12.0,
                                theme.text,
                            );
                            canvas.text(
                                &ui_font,
                                &exts,
                                Vec2::new(row.x + 28.0, row.y + 22.0),
                                10.5,
                                theme.muted,
                            );
                            let pill_txt = ver.as_deref().unwrap_or(st.label());
                            let pw = ui_font.measure(pill_txt, 10.5).x + 14.0;
                            Self::paint_pill(
                                canvas,
                                row.right() - pw.max(52.0) - 10.0,
                                row.y + 10.0,
                                pill_txt,
                                Self::paint_state_color(st, theme),
                                &ui_font,
                            );
                            if row.y >= pane_r.y - 40.0 && row.y <= pane_r.bottom() {
                                hits.push((row, hit));
                            }
                            y += 46.0;
                        }
                    }
                }
                SetupTab::Language(name) => {
                    if let Some((spec, steps)) = self.steps_for_lang(name) {
                        let (overall, _) = self.lang_status(&spec.name);
                        canvas.text(
                            &ui_semi,
                            display_lang_name(&spec.name),
                            Vec2::new(x, y),
                            16.0,
                            theme.text,
                        );
                        let name_w = ui_semi.measure(display_lang_name(&spec.name), 16.0).x;
                        Self::paint_pill(
                            canvas,
                            x + name_w + 10.0,
                            y,
                            overall.label(),
                            Self::paint_state_color(overall, theme),
                            &ui_font,
                        );

                        let runnable = runnable_in_order(&steps);
                        if !runnable.is_empty() && self.snap.running_step.is_none() {
                            let all_btn = Rect::new(x + w - 146.0, y - 2.0, 146.0, 28.0);
                            Self::paint_button(
                                canvas,
                                all_btn,
                                "Set Up Everything",
                                &ui_semi,
                                true,
                                self.hover == Some(Hit::SetupAll),
                                theme,
                            );
                            if all_btn.y >= pane_r.y - 28.0 && all_btn.y <= pane_r.bottom() {
                                hits.push((all_btn, Hit::SetupAll));
                            }
                        }
                        y += 28.0;
                        canvas.text(&ui_font, &spec.about, Vec2::new(x, y), 11.5, theme.muted);
                        y += 22.0;

                        if let Some(notice) = self
                            .snap
                            .notices
                            .iter()
                            .find(|n| n.server_name.eq_ignore_ascii_case(&spec.name))
                        {
                            let banner_h = 34.0;
                            let banner = Rect::new(x, y, w, banner_h);
                            canvas.rounded_rect(banner, 6.0, theme.warning().with_alpha(0.12));
                            canvas.stroke_rect(banner, 6.0, 1.0, theme.warning().with_alpha(0.45));
                            let mut bx = banner.right() - 10.0;
                            if notice.can_quiet {
                                let hide_r = Rect::new(bx - 110.0, banner.y + 5.0, 110.0, 24.0);
                                let hit = Hit::HideNotice(notice.server_name.clone());
                                Self::paint_button(
                                    canvas,
                                    hide_r,
                                    "Don't Show Again",
                                    &ui_font,
                                    false,
                                    self.hover.as_ref() == Some(&hit),
                                    theme,
                                );
                                if banner.y >= pane_r.y - banner_h && banner.y <= pane_r.bottom() {
                                    hits.push((hide_r, hit));
                                }
                                bx = hide_r.x - 8.0;
                            }
                            if notice.needs_trust {
                                let opt_r = Rect::new(bx - 116.0, banner.y + 5.0, 116.0, 24.0);
                                let hit = Hit::Trust(notice.server_name.clone());
                                Self::paint_button(
                                    canvas,
                                    opt_r,
                                    "Trust and Start",
                                    &ui_semi,
                                    false,
                                    self.hover.as_ref() == Some(&hit),
                                    theme,
                                );
                                if banner.y >= pane_r.y - banner_h && banner.y <= pane_r.bottom() {
                                    hits.push((opt_r, hit));
                                }
                            }
                            let msg = if notice.needs_trust {
                                "This server can run code of the project, so its folder has to be trusted first."
                            } else if notice.failure.is_some() {
                                "This server is there but doesn't run."
                            } else {
                                "Server is missing or needs setup."
                            };
                            canvas.text(
                                &ui_font,
                                msg,
                                Vec2::new(banner.x + 12.0, banner.y + 9.0),
                                11.5,
                                theme.text,
                            );
                            y += banner_h + 12.0;
                        }

                        for stage in [
                            SetupStepKind::Environment,
                            SetupStepKind::Server,
                            SetupStepKind::Project,
                        ] {
                            let stage_steps: Vec<&SetupStep> =
                                steps.iter().filter(|s| s.kind == stage).collect();
                            if stage_steps.is_empty() {
                                continue;
                            }
                            canvas.text(
                                &ui_semi,
                                stage.stage_label(),
                                Vec2::new(x, y),
                                11.0,
                                theme.muted,
                            );
                            y += 18.0;
                            for step in stage_steps {
                                let has_cmd = step.command.is_some();
                                let card_h = if has_cmd { 76.0 } else { 54.0 };
                                let card = Rect::new(x, y, w, card_h);
                                canvas.rounded_rect(card, 7.0, theme.elevated);
                                canvas.stroke_rect(card, 7.0, 1.0, border);
                                let col = Self::paint_state_color(step.state, theme);
                                canvas.circle(Vec2::new(card.x + 16.0, card.y + 18.0), 4.0, col);
                                canvas.text(
                                    &ui_semi,
                                    &step.title,
                                    Vec2::new(card.x + 28.0, card.y + 9.0),
                                    12.5,
                                    theme.text,
                                );
                                let title_w = ui_semi.measure(&step.title, 12.5).x;
                                Self::paint_pill(
                                    canvas,
                                    card.x + 36.0 + title_w,
                                    card.y + 8.0,
                                    step.state.label(),
                                    col,
                                    &ui_font,
                                );
                                let detail_reserve = if step.command.is_some() {
                                    if step.state.is_runnable() && self.snap.running_step.is_none()
                                    {
                                        140.0
                                    } else {
                                        70.0
                                    }
                                } else {
                                    14.0
                                };
                                let detail_clip = Rect::new(
                                    card.x + 28.0,
                                    card.y + 28.0,
                                    (card.width - 28.0 - detail_reserve).max(0.0),
                                    18.0,
                                );
                                canvas.clipped(detail_clip, |c| {
                                    c.text(
                                        &ui_font,
                                        &step.detail,
                                        Vec2::new(card.x + 28.0, card.y + 30.0),
                                        11.0,
                                        theme.muted,
                                    );
                                });

                                // Action buttons on the right
                                let mut rx = card.right() - 10.0;
                                if let Some(ref cmd) = step.command {
                                    let copy_r = Rect::new(rx - 52.0, card.y + 10.0, 52.0, 24.0);
                                    let copy_hit = Hit::CopyCmd(cmd.clone());
                                    Self::paint_button(
                                        canvas,
                                        copy_r,
                                        "Copy",
                                        &ui_font,
                                        false,
                                        self.hover.as_ref() == Some(&copy_hit),
                                        theme,
                                    );
                                    if copy_r.y >= pane_r.y - 24.0 && copy_r.y <= pane_r.bottom() {
                                        hits.push((copy_r, copy_hit));
                                    }
                                    rx = copy_r.x - 6.0;
                                    if step.state.is_runnable() && self.snap.running_step.is_none()
                                    {
                                        let inst_r =
                                            Rect::new(rx - 64.0, card.y + 10.0, 64.0, 24.0);
                                        let inst_hit = Hit::InstallStep(step.id.clone());
                                        Self::paint_button(
                                            canvas,
                                            inst_r,
                                            "Install",
                                            &ui_semi,
                                            true,
                                            self.hover.as_ref() == Some(&inst_hit),
                                            theme,
                                        );
                                        if inst_r.y >= pane_r.y - 24.0
                                            && inst_r.y <= pane_r.bottom()
                                        {
                                            hits.push((inst_r, inst_hit));
                                        }
                                    }
                                    let cmd_box = Rect::new(
                                        card.x + 28.0,
                                        card.y + 49.0,
                                        card.width - 42.0,
                                        20.0,
                                    );
                                    canvas.rounded_rect(cmd_box, 4.0, theme.background);
                                    canvas.clipped(cmd_box, |c| {
                                        c.text(
                                            &mono_font,
                                            cmd,
                                            Vec2::new(cmd_box.x + 6.0, cmd_box.y + 3.0),
                                            10.5,
                                            theme.muted,
                                        );
                                    });
                                }
                                y += card_h + 8.0;
                            }
                            y += 8.0;
                        }
                    }
                }
            }
            content_h = (y - y0) + 24.0;
        });

        let max_body = (content_h - pane_r.height).max(0.0);
        self.body_max.set(max_body);

        // Expandable output log drawer
        let log_hdr = Rect::new(pane_x, pane_r.bottom(), pane_w, LOG_HEADER_H);
        ctx.canvas.fill_rect(log_hdr, theme.elevated);
        ctx.canvas
            .fill_rect(Rect::new(log_hdr.x, log_hdr.y, log_hdr.width, 1.0), border);
        let arrow = if self.log_open {
            "\u{25be}"
        } else {
            "\u{25b8}"
        };
        let log_label = if self.snap.log_lines.is_empty() {
            format!("{arrow}  Output Log")
        } else {
            format!("{arrow}  Output Log ({})", self.snap.log_lines.len())
        };
        ctx.canvas.text(
            &ui_semi,
            &log_label,
            Vec2::new(log_hdr.x + 14.0, log_hdr.y + 6.0),
            11.0,
            theme.muted,
        );
        hits.push((log_hdr, Hit::ToggleLog));

        if self.log_open {
            let log_r = Rect::new(pane_x, log_hdr.bottom(), pane_w, LOG_BODY_H);
            self.log_rect.set(log_r);
            ctx.canvas.fill_rect(log_r, theme.background);
            let total_log_h = self.snap.log_lines.len() as f32 * LOG_LINE_H + 12.0;
            self.log_max.set((total_log_h - log_r.height).max(0.0));
            ctx.canvas.clipped(log_r, |canvas| {
                let mut ly = log_r.y + 6.0 - self.log_scroll;
                for line in &self.snap.log_lines {
                    if ly + LOG_LINE_H >= log_r.y && ly <= log_r.bottom() {
                        let col = if line.is_stderr {
                            theme.danger
                        } else if line.is_system {
                            theme.accent
                        } else {
                            theme.text
                        };
                        canvas.text(
                            &mono_font,
                            &line.text,
                            Vec2::new(log_r.x + 12.0, ly),
                            10.5,
                            col,
                        );
                    }
                    ly += LOG_LINE_H;
                }
                if self.snap.log_lines.is_empty() {
                    canvas.text(
                        &ui_font,
                        "Installer output will stream here when you run a step.",
                        Vec2::new(log_r.x + 12.0, log_r.y + 8.0),
                        11.0,
                        theme.muted,
                    );
                }
            });
        } else {
            self.log_rect.set(Rect::ZERO);
        }

        *self.hits.borrow_mut() = hits;
    }
}

impl Widget for GuidedSetupWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.search_focused
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let mut animating = false;
        let alpha = 1.0 - (-SCROLL_K * dt.max(0.0)).exp();
        if (self.body_target - self.body_scroll).abs() > 0.25 {
            self.body_scroll += (self.body_target - self.body_scroll) * alpha;
            animating = true;
        } else {
            self.body_scroll = self.body_target;
        }
        if (self.log_target - self.log_scroll).abs() > 0.25 {
            self.log_scroll += (self.log_target - self.log_scroll) * alpha;
            animating = true;
        } else {
            self.log_scroll = self.log_target;
        }
        if animating {
            ctx.redraw();
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_window(ctx);
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        match self.hit_at(point) {
            Some(Hit::SearchBox) => Some(Cursor::Text),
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
                self.hover = self.hit_at(p.position);
                win.contains(p.position)
            }
            InputEvent::Pointer(p) if p.button == MouseButton::Left && p.phase == Phase::Down => {
                let position = p.position;
                if !win.contains(position) {
                    self.search_focused = false;
                    false
                } else {
                    let hit = self.hit_at(position);
                    self.search_focused = matches!(hit, Some(Hit::SearchBox));
                    match hit {
                        Some(Hit::Nav(tab)) => self.set_tab(tab),
                        Some(Hit::AllRow(name)) => self.set_tab(SetupTab::Language(name)),
                        Some(Hit::ToggleLog) => self.log_open = !self.log_open,
                        Some(Hit::CopyCmd(cmd)) => self.events.push(WindowEvent::Copy(cmd)),
                        Some(Hit::Trust(srv)) => self.events.push(WindowEvent::Trust(srv)),
                        Some(Hit::HideNotice(srv)) => {
                            self.events.push(WindowEvent::HideNotice(srv));
                        }
                        Some(Hit::SetupAll) => {
                            if let SetupTab::Language(ref name) = self.tab
                                && let Some((_, steps)) = self.steps_for_lang(name)
                            {
                                let queue = runnable_in_order(&steps);
                                if !queue.is_empty() {
                                    self.log_open = true;
                                    self.log_pinned_bottom = true;
                                    self.events.push(WindowEvent::RunAll(queue));
                                }
                            }
                        }
                        Some(Hit::InstallStep(step_id)) => {
                            if let SetupTab::Language(ref name) = self.tab
                                && let Some((_, steps)) = self.steps_for_lang(name)
                                && let Some(step) = steps.into_iter().find(|s| s.id == step_id)
                                && let Some(cmd) = step.command
                            {
                                self.log_open = true;
                                self.log_pinned_bottom = true;
                                self.events.push(WindowEvent::RunStep(SetupRunItem {
                                    step_id: step.id,
                                    title: step.title,
                                    command: cmd,
                                    cwd: step.cwd,
                                }));
                            }
                        }
                        Some(Hit::SearchBox) | None => {}
                    }
                    true
                }
            }
            InputEvent::Scroll(scroll) if win.contains(event.mouse) => {
                let log_r = self.log_rect.get();
                let body_r = self.body_rect.get();
                let immediate = scroll.unit == ScrollUnit::Pixels;
                if self.log_open && log_r.contains(event.mouse) {
                    let delta = scroll.pixels(log_r.size()).y;
                    let max_s = self.log_max.get();
                    self.log_target = (self.log_target - delta).clamp(0.0, max_s);
                    if immediate {
                        self.log_scroll = self.log_target;
                    }
                    self.log_pinned_bottom = (max_s - self.log_target) <= 8.0;
                } else {
                    let delta = scroll.pixels(body_r.size()).y;
                    let max_s = self.body_max.get();
                    self.body_target = (self.body_target - delta).clamp(0.0, max_s);
                    if immediate {
                        self.body_scroll = self.body_target;
                    }
                }
                true
            }
            InputEvent::Text(text) if self.search_focused => {
                self.search.push_str(text);
                true
            }
            InputEvent::Key {
                key: Key::Backspace,
                down: true,
                ..
            } if self.search_focused => {
                self.search.pop();
                true
            }
            // Escape empties the search first; otherwise the window's frame takes it.
            InputEvent::Key {
                key: Key::Escape,
                down: true,
                ..
            } => self.clear_focused_search(),
            _ => false,
        };
        if consumed {
            ctx.consume();
            ctx.redraw();
        }
    }
}

/// What the language servers still need, per server, and the guided setup window state.
#[derive(Debug, Default)]
pub(in crate::app) struct SetupState {
    notices: Vec<MissingServerNotice>,
    shown_once: HashSet<String>,
    /// The folders that the user was asked about since Hex started. Whoever closes the question isn't asked again.
    asked_folders: HashSet<PathBuf>,
    /// Tests of other things open files too, and a card would lie over what they click.
    #[cfg(test)]
    offers: bool,
    window: Option<Mounted>,
    tools_found: HashMap<String, SetupFound>,
    servers_found: HashMap<String, SetupFound>,
    project_facts: HashMap<String, Vec<ProjectFact>>,
    probe_rx: Option<Receiver<SetupProbeResult>>,
    runner_rx: Option<Receiver<SetupRunnerEvent>>,
    running_step: Option<String>,
    queued_steps: Vec<String>,
    failed_steps: HashMap<String, String>,
    log_lines: Vec<LogLine>,
    dirty: bool,
    needs_reprobe: bool,
    pending_attach_servers: Vec<String>,
}

impl SetupState {
    fn offers(&self) -> bool {
        #[cfg(test)]
        return self.offers;
        #[cfg(not(test))]
        true
    }

    fn keep(&mut self, notice: MissingServerNotice) {
        self.notices.retain(|n| n.server_name != notice.server_name);
        if self.notices.len() >= MAX_NOTICES {
            self.notices.remove(0);
        }
        self.notices.push(notice);
    }

    fn forget(&mut self, server_name: &str) {
        self.notices.retain(|n| n.server_name != server_name);
    }

    fn push_log(&mut self, text: impl Into<String>, is_stderr: bool, is_system: bool) {
        if self.log_lines.len() >= MAX_LOG_LINES {
            self.log_lines.remove(0);
        }
        self.log_lines.push(LogLine {
            text: text.into(),
            is_stderr,
            is_system,
        });
        self.dirty = true;
    }

    /// The notice that is about a file like `path` when the user has not muted it.
    fn notice_for(&self, path: &Path) -> Option<&MissingServerNotice> {
        let extension = |p: &Path| p.extension().map(|e| e.to_ascii_lowercase());
        self.notices
            .iter()
            .rev()
            .filter(|n| n.path == path)
            .chain(self.notices.iter().rev().filter(|n| {
                n.path != path && extension(&n.path) == extension(path) && extension(path).is_some()
            }))
            .next()
    }
}

/// The clickable `⚠ Set Up <Lang>` item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct SetUpItem {
    pub(in crate::app) text: String,
    pub(in crate::app) tooltip: String,
    pub(in crate::app) server: String,
}

/// What the status bar shows of the active file's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct LanguageStatusItem {
    /// `loading~spin` while the server starts, the language's icon otherwise.
    pub(in crate::app) icon: &'static str,
    pub(in crate::app) spinning: bool,
    /// The language, with the server in front of it when one runs (`rust, rust-analyzer`).
    pub(in crate::app) label: String,
    /// Present when the file's language still needs something.
    pub(in crate::app) set_up: Option<SetUpItem>,
}

impl LanguageStatusItem {
}

impl super::super::HexApp {
    /// A document's server is missing or waits for trust. The status bar keeps saying so (`⚠ Set Up <Lang>`), and once
    /// per session a card asks for the trust or offers the guided setup.
    pub(super) fn tools_note_missing_server(&mut self, notice: MissingServerNotice) {
        let label = display_lang_name(&notice.server_name);
        let first_time = self
            .tools_state
            .setup
            .shown_once
            .insert(format!("{}{}", notice.server_name.to_ascii_lowercase(), if notice.needs_trust { ", trust" } else { "" }));
        let short = if notice.needs_trust {
            format!(
                "{SET_UP_TEXT} {label}: {} waits until this folder is trusted",
                notice.server_name
            )
        } else if notice.failure.is_some() {
            format!("{SET_UP_TEXT} {label}: {} doesn't run", notice.command)
        } else {
            format!(
                "{SET_UP_TEXT} {label}: {} is not installed yet",
                notice.command
            )
        };
        self.tools.output.append_line(
            crate::tools::output::OutputChannelId::LanguageServers,
            notice.message.clone(),
            crate::tools::output::OutputStream::System,
            false,
        );
        self.tools_state.setup.keep(notice.clone());
        self.tools_state.setup.dirty = true;
        if first_time {
            self.set_status(short, false);
        }
        if !self.tools_state.setup.offers() {
            return;
        }
        if notice.needs_trust {
            self.tools_offer_trust(&notice);
        } else if first_time && let Some((_, language)) = lang_for_extension(&notice.path) {
            let why = if notice.failure.is_some() { "doesn't run" } else { "is not installed" };
            let text = format!(
                "{} {why}. Without it, {language} files have no completion, no errors while you type and no Go to Definition.",
                notice.command
            );
            let set_up = NoticeAction::new(format!("Set Up {language}"), AppAction::RunCommand("lsp.set_up".to_owned()));
            self.shell_notify(NoticeSeverity::Warning, text, vec![set_up]);
        }
    }

    /// Asks for the trust that the server of a file waits for. What waits for a yes already is left alone.
    fn tools_offer_trust(&mut self, notice: &MissingServerNotice) {
        let selection = self.tools.select_server_for_document(&notice.path, Some(&notice.language_id));
        let ServerSelection::Selected { root, trusted: false, .. } = selection else { return };
        let folder = self.tools.untrusted_folder_of(&root).unwrap_or_else(|| root.clone());
        if self.tools_state.after_trust.is_none() && self.tools_state.setup.asked_folders.insert(folder) {
            self.tools_ask_for_server(&notice.server_name, root);
        }
    }

    /// The server of `server_name` was installed: the open files it is for get it, also those that one which didn't
    /// run was started for.
    pub(in crate::app) fn tools_server_installed(&mut self, server_name: &str) {
        programs::forget();
        self.tools_state.setup.forget(server_name);
        self.tools_state.setup.pending_attach_servers.push(server_name.to_owned());
        self.tools_state.setup.dirty = true;
    }

    /// The server of `server_name` runs for a document: nothing is left to set up for it.
    pub(super) fn tools_note_server_started(&mut self, server_name: &str) {
        self.tools_state.setup.forget(server_name);
        self.tools_state.setup.dirty = true;
    }

    /// The language item of the status bar for the active file, `None` when no file is open.
    /// Cheap enough to ask every frame.
    pub(in crate::app) fn tools_status_language_item(&self) -> Option<LanguageStatusItem> {
        let path = self.editor.active_path()?;
        let starting = self.tools.lsp.is_starting(path);
        let server = self.tools.lsp.server_label(path).map(str::to_owned);
        let language = self
            .editor
            .active_tab()
            .map(|t| t.language_id())
            .unwrap_or_else(|| "plain text".to_owned());
        let label = match server {
            Some(server) => format!("{language}, {server}"),
            None => language,
        };
        let set_up = self.tools_state.setup.notice_for(path).map(|n| {
            let lang_label = lang_for_extension(path)
                .map(|(_, l)| l)
                .unwrap_or_else(|| display_lang_name(&n.server_name));
            SetUpItem {
                text: format!("{SET_UP_TEXT} {lang_label}"),
                tooltip: if n.needs_trust {
                    format!(
                        "{} can run code of this folder, so it starts when the folder is trusted. Click to open the guided setup.",
                        n.server_name
                    )
                } else if let Some(failure) = &n.failure {
                    // The first line says why, the rest is in the output.
                    let why = failure.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
                    format!("{} doesn't run, so there are no suggestions.\n{why}\nClick to set it up.", n.command)
                } else {
                    format!(
                        "{} is not installed, so there are no suggestions. Click to set it up.",
                        n.command
                    )
                },
                server: n.server_name.clone(),
            }
        });
        Some(LanguageStatusItem {
            icon: if starting {
                "loading~spin"
            } else {
                "file-code"
            },
            spinning: starting,
            label,
            set_up,
        })
    }

    /// The language of the active file as the status bar shows it, with what its server is at work on. Who sees no
    /// suggestions then knows that the server is still reading the project.
    pub(in crate::app) fn tools_language_text(&self, language: String) -> String {
        let Some(path) = self.editor.active_path().filter(|_| !language.is_empty()) else {
            return language;
        };
        if self.tools.lsp.is_starting(path) {
            return format!("{language} \u{b7} Starting language server");
        }
        match self.tools.lsp.work_of(path) {
            Some(work) => format!("{language} \u{b7} {work}"),
            None => language,
        }
    }

    /// Opens the floating `GuidedSetupWindow` (`Overview` | `<Language>` | `All Languages`).
    pub(in crate::app) fn tools_open_server_setup(&mut self) {
        let active = self.editor.active_path().map(Path::to_path_buf);
        self.tools_open_setup_of(active.as_deref());
    }

    /// The same at the language of a file, or with what there is about all of them.
    pub(in crate::app) fn tools_open_setup_of(&mut self, file: Option<&Path>) {
        self.shell_close_command_palette();
        let initial_tab = file
            .and_then(lang_for_extension)
            .map(|(key, _)| SetupTab::Language(key.to_owned()))
            .unwrap_or(SetupTab::Overview);

        let window = match self.tools_state.setup.window {
            Some(window) => window,
            None => {
                let body = GuidedSetupWindow::new();
                let frame = FloatingWindow::new("Language Setup & Toolchains")
                    .with_icon("tools")
                    .with_size(WindowSize::Large)
                    .with_fixed_height(HEIGHT)
                    .with_resizable(Vec2::new(MIN_W, MIN_H))
                    .with_body_padding(0.0)
                    .with_footer_button("Check Again", Variant::Ghost, CHECK_AGAIN_COMMAND);
                let window = mount_window(&mut self.ui, frame, body);
                self.tools_state.setup.window = Some(window);
                window
            }
        };
        self.tools_state.setup.dirty = true;
        if let Some(body) = self.ui.get_mut::<GuidedSetupWindow>(window.body) {
            body.set_tab(initial_tab);
        }
        self.window_show(window);

        if self.tools_state.setup.probe_rx.is_none() {
            self.tools_start_setup_probe();
        }
        self.tools_push_setup_snapshot();
    }

    fn tools_setup_is_open(&self) -> bool {
        self.tools_state
            .setup
            .window
            .is_some_and(|window| self.window_is_open(window))
    }

    fn tools_start_setup_probe(&mut self) {
        programs::forget();
        let root = self.primary_root();
        let rx = spawn_probe(&self.tools.catalog, &self.tools.policy, root);
        self.tools_state.setup.probe_rx = Some(rx);
        self.tools_state.setup.dirty = true;
    }

    fn tools_start_setup_runner(&mut self, items: Vec<SetupRunItem>) {
        if items.is_empty() || self.tools_state.setup.runner_rx.is_some() {
            return;
        }
        for item in &items {
            self.tools_state.setup.failed_steps.remove(&item.step_id);
        }
        self.tools_state.setup.queued_steps = items.iter().map(|i| i.step_id.clone()).collect();
        self.tools_state.setup.running_step = None;
        self.tools_state.setup.push_log(
            format!("Starting {}...", crate::words::counted(items.len(), "setup step")),
            false,
            true,
        );
        self.tools_state.setup.runner_rx = Some(spawn_runner(items));
        self.tools_state.setup.dirty = true;
    }

    fn tools_push_setup_snapshot(&mut self) {
        let Some(window) = self.tools_state.setup.window else {
            return;
        };
        let ws_label = self
            .primary_root()
            .map(|p| format!("Workspace: {}", p.display()))
            .unwrap_or_else(|| "No folder open — showing global toolchains.".to_owned());
        let snap = SetupSnapshot {
            catalog: Some(self.tools.catalog.clone()),
            tools_found: self.tools_state.setup.tools_found.clone(),
            servers_found: self.tools_state.setup.servers_found.clone(),
            project_facts: self.tools_state.setup.project_facts.clone(),
            notices: self.tools_state.setup.notices.clone(),
            running_step: self.tools_state.setup.running_step.clone(),
            queued_steps: self.tools_state.setup.queued_steps.clone(),
            failed_steps: self.tools_state.setup.failed_steps.clone(),
            log_lines: self.tools_state.setup.log_lines.clone(),
            probing: self.tools_state.setup.probe_rx.is_some(),
            workspace_label: ws_label,
        };
        if let Some(frame) = self.ui.get_mut::<FloatingWindow>(window.frame) {
            frame.set_footer_enabled(CHECK_AGAIN_COMMAND, !snap.probing);
        }
        if let Some(win) = self.ui.get_mut::<GuidedSetupWindow>(window.body) {
            win.set_snapshot(snap);
        }
        self.tools_state.setup.dirty = false;
    }

    /// The window's footer. Returns `true` when the action was its.
    pub(in crate::app) fn tools_handle_setup_ui_action(
        &mut self,
        widget: WidgetId,
        action: &Action,
    ) -> bool {
        let Some(window) = self.tools_state.setup.window else {
            return false;
        };
        if widget != window.frame || *action != Action::Command(CHECK_AGAIN_COMMAND) {
            return false;
        }
        self.tools_start_setup_probe();
        true
    }

    /// Per frame: drains background probe & installer events, refreshes `PATH` / re-probes on
    /// completion, pushes UI snapshots, and auto-attaches newly installed LSPs to open tabs.
    pub(super) fn tools_setup_frame(&mut self) {
        // 1. Drain window user actions
        if let Some(window) = self.tools_state.setup.window {
            let (events, title) = self
                .ui
                .get_mut::<GuidedSetupWindow>(window.body)
                .map(|body| (body.take_events(), body.take_title()))
                .unwrap_or_default();
            if let Some(title) = title
                && let Some(frame) = self.ui.get_mut::<FloatingWindow>(window.frame)
            {
                frame.set_title(title);
            }
            for ev in events {
                match ev {
                    WindowEvent::RunStep(item) => self.tools_start_setup_runner(vec![item]),
                    WindowEvent::RunAll(items) => self.tools_start_setup_runner(items),
                    WindowEvent::Copy(cmd) => {
                        self.tools_state.pending_clipboard = Some(cmd);
                        self.set_status("Install command copied to clipboard", false);
                    }
                    WindowEvent::Trust(server) => {
                        let notice = self.tools_state.setup.notices.iter().find(|notice| notice.server_name == server);
                        let Some(path) = notice.map(|notice| notice.path.clone()) else { continue };
                        self.tools_state.setup.forget(&server);
                        self.tools_state.setup.dirty = true;
                        if let ServerSelection::Selected { root, trusted: false, .. } =
                            self.tools.select_server_for_document(&path, None)
                        {
                            self.tools_ask_for_server(&server, root);
                            self.tools_trust_and_run();
                        }
                    }
                    WindowEvent::HideNotice(server) => {
                        self.tools.policy.quiet_missing_server(&server);
                        self.tools_state.setup.forget(&server);
                        self.set_status(format!("Won't mention {server} again"), false);
                        self.tools_state.setup.dirty = true;
                    }
                }
            }
        }

        // 2. Drain background installer events
        let mut runner_done = false;
        let mut runner_events = Vec::new();
        if let Some(ref rx) = self.tools_state.setup.runner_rx {
            while let Ok(ev) = rx.try_recv() {
                runner_events.push(ev);
            }
        }
        for ev in runner_events {
            match ev {
                SetupRunnerEvent::Started {
                    step_id,
                    title,
                    command,
                } => {
                    self.tools_state
                        .setup
                        .queued_steps
                        .retain(|q| q != &step_id);
                    self.tools_state.setup.running_step = Some(step_id);
                    self.tools_state
                        .setup
                        .push_log(format!("> {title}: {command}"), false, true);
                }
                SetupRunnerEvent::Output {
                    line, is_stderr, ..
                } => {
                    self.tools_state.setup.push_log(line, is_stderr, false);
                }
                SetupRunnerEvent::Finished {
                    step_id,
                    ok,
                    exit_code,
                } => {
                    self.tools_state.setup.running_step = None;
                    if ok {
                        self.tools_state.setup.failed_steps.remove(&step_id);
                        self.tools_state.setup.push_log(
                            format!("Completed {step_id}."),
                            false,
                            true,
                        );
                        self.tools_state.setup.needs_reprobe = true;
                    } else {
                        let msg = match exit_code {
                            Some(c) => format!("Exited with code {c}."),
                            None => "Command failed to run.".to_owned(),
                        };
                        self.tools_state
                            .setup
                            .failed_steps
                            .insert(step_id, msg.clone());
                        self.tools_state.setup.queued_steps.clear();
                        self.tools_state.setup.push_log(msg, true, true);
                    }
                    self.tools_state.setup.dirty = true;
                }
                SetupRunnerEvent::AllDone => {
                    runner_done = true;
                }
            }
        }
        if runner_done {
            self.tools_state.setup.runner_rx = None;
            self.tools_state.setup.running_step = None;
            self.tools_state.setup.queued_steps.clear();
            self.tools_state.setup.needs_reprobe = true;
            self.tools_state.setup.dirty = true;
        }

        // 3. Re-probe after finished install steps (picks up updated Windows Registry PATH).
        if self.tools_state.setup.needs_reprobe && self.tools_state.setup.probe_rx.is_none() {
            self.tools_state.setup.needs_reprobe = false;
            self.tools_start_setup_probe();
        }

        // 4. Drain background probe results & detect newly ready servers to auto-attach.
        let probe_res = self
            .tools_state
            .setup
            .probe_rx
            .as_ref()
            .and_then(|rx| rx.try_recv().ok());
        if let Some(res) = probe_res {
            self.tools_state.setup.probe_rx = None;
            let had_prior_probe = !self.tools_state.setup.servers_found.is_empty();
            for (srv, info) in &res.servers {
                let was_ready = self
                    .tools_state
                    .setup
                    .servers_found
                    .get(srv)
                    .is_some_and(|old| old.path.is_some());
                let had_notice = self
                    .tools_state
                    .setup
                    .notices
                    .iter()
                    .any(|n| n.server_name.eq_ignore_ascii_case(srv));
                // One that is there and says no version to those who ask is what rustup leaves in the place of a
                // component that isn't installed.
                let asked = (self.tools.catalog.servers().iter())
                    .any(|spec| spec.name.eq_ignore_ascii_case(srv) && spec.version_args.is_some());
                let now_ready = info.path.is_some() && (info.version.is_some() || !asked);
                if now_ready && ((had_prior_probe && !was_ready) || had_notice) {
                    self.tools_state.setup.forget(srv);
                    self.tools_state
                        .setup
                        .pending_attach_servers
                        .push(srv.clone());
                }
            }
            self.tools_state.setup.tools_found = res.tools;
            self.tools_state.setup.servers_found = res.servers;
            self.tools_state.setup.project_facts = res.project_facts;
            self.tools_state.setup.dirty = true;
        }

        // 5. Auto-attach LSP for open tabs matching newly installed servers.
        if !self.tools_state.setup.pending_attach_servers.is_empty() {
            let ready = std::mem::take(&mut self.tools_state.setup.pending_attach_servers);
            let open_paths: Vec<PathBuf> = self.editor.open_paths();
            for p in open_paths {
                let matches =
                    self.tools.catalog.for_path(&p).is_some_and(|spec| {
                        ready.iter().any(|r| r.eq_ignore_ascii_case(&spec.name))
                    });
                if !matches {
                    continue;
                }
                if self.tools.lsp.has_failed_server(&p)
                    && let Some(key) = self.tools.lsp.document_server_key(&p).map(str::to_owned)
                {
                    self.tools.lsp.stop_server(&key);
                }
                if self.tools.lsp.document_server_key(&p).is_none() {
                    self.tools_on_document_opened(&p);
                }
            }
        }

        // 6. Open the files again whose server waited for rustup.
        for path in self.tools.take_answered() {
            if self.tools.lsp.document_server_key(&path).is_none() {
                self.tools_on_document_opened(&path);
            }
        }

        // 7. Push updated snapshot to the floating window when dirty.
        if self.tools_state.setup.dirty && self.tools_setup_is_open() {
            self.tools_push_setup_snapshot();
        }
    }
}

#[cfg(test)]
mod failed_server_tests {
    use std::time::{Duration, Instant};

    use super::{GuidedSetupWindow, MissingServerNotice, WindowEvent};
    use crate::app::shell::NoticeSeverity;
    use crate::app::shortcut_tests::{app, with_a_file};

    #[test]
    fn the_setup_window_starts_a_server_only_with_the_trust_for_its_folder() {
        let (mut window, folder) = with_a_file("setup-trust");
        let project = folder.join("project");
        let file = project.join("main.rs");
        let hex = app(&mut window);
        let rustc = std::path::Path::new(env!("CARGO")).with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
        hex.tools.catalog.set_command_override("rust", &rustc.display().to_string());
        hex.tools_state.setup.notices.clear();
        hex.tools_on_document_opened(&file);
        let waits = |hex: &crate::HexApp| hex.tools_state.setup.notices.iter().any(|notice| notice.needs_trust);
        assert!(waits(hex));
        assert!(hex.tools.lsp.running_servers().is_empty() && !hex.tools.lsp.has_failed_server(&file));

        hex.tools_open_server_setup();
        let body = hex.tools_state.setup.window.expect("the window").body;
        hex.ui.get_mut::<GuidedSetupWindow>(body).expect("its body").events.push(WindowEvent::Trust("rust".to_owned()));
        hex.tools_setup_frame();
        assert!(hex.tools.policy.trusts(&project) && !hex.tools.policy.trusts(&folder));
        assert!(hex.tools_state.after_trust.is_none() && !waits(hex));
        // The server started. This one ends at once.
        let until = Instant::now() + Duration::from_secs(20);
        while !app(&mut window).tools.lsp.has_failed_server(&file) {
            assert!(Instant::now() < until, "no server started");
            window.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(window);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_folder_is_asked_about_once_and_a_missing_server_is_offered_once() {
        let (mut window, folder) = with_a_file("offers");
        let project = folder.join("project");
        let file = project.join("main.rs");
        let hex = app(&mut window);
        hex.shell_clear_cards_test();
        hex.tools_state.setup.offers = true;
        hex.tools_state.setup.shown_once.clear();
        hex.tools_state.after_trust = None;
        hex.tools.catalog.set_command_override("rust", "no-such-server-of-hex");
        let waits = |hex: &crate::HexApp| hex.tools_state.after_trust.as_ref().map(|it| it.said.clone());
        let mut notice = MissingServerNotice {
            path: file.clone(),
            server_name: "rust".into(),
            language_id: "rust".into(),
            command: "no-such-server-of-hex".into(),
            message: String::new(),
            install_hint: None,
            can_quiet: true,
            needs_trust: true,
            failure: None,
        };
        hex.tools_note_missing_server(notice.clone());
        let said = waits(hex).expect("a question");
        assert!(said.starts_with("The Rust language server (no-such-server-of-hex) can run code") && said.contains(&project.display().to_string()), "{said}");
        window.frame();
        assert_eq!(app(&mut window).shell_cards(), [said]);

        // Closed, it doesn't come again, and what waits for a yes of its own isn't replaced.
        let hex = app(&mut window);
        hex.shell_clear_cards_test();
        hex.tools_state.after_trust = None;
        hex.tools_note_missing_server(notice.clone());
        assert_eq!(waits(hex), None);
        hex.tools_state.setup.asked_folders.clear();
        assert!(!hex.tools_may_run("The program", &project, |_| {}));
        let program = waits(hex);
        hex.tools_note_missing_server(notice.clone());
        assert_eq!(waits(hex), program);

        hex.shell_clear_cards_test();
        notice.needs_trust = false;
        for _ in 0..2 {
            app(&mut window).tools_note_missing_server(notice.clone());
            window.frame();
            let cards = app(&mut window).shell_cards();
            assert!(cards.len() == 1 && cards[0].contains("no-such-server-of-hex is not installed"), "{cards:?}");
            assert_eq!(app(&mut window).shell_card_severity(), NoticeSeverity::Warning, "nothing went well, so no green check");
        }
        drop(window);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// rustup leaves a `rust-analyzer` that only says it isn't installed and ends. `rustc` without a file ends the same
    /// way, and it stands beside the `cargo` that built this test.
    #[test]
    fn a_server_that_ends_at_once_is_said_and_offered_but_never_installed_by_itself() {
        let (mut window, folder) = with_a_file("dead-server");
        let file = folder.join("project/main.rs");
        let hex = app(&mut window);
        hex.tools.lsp.stop_all();
        hex.tools.trust_workspace(true);
        let rustc = std::path::Path::new(env!("CARGO")).with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
        let rustc = rustc.display().to_string();
        hex.tools.catalog.set_command_override("rust", &rustc);
        hex.tools_state.setup.notices.clear();
        hex.tools_state.setup.shown_once.clear();
        hex.tools_on_document_opened(&file);
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            window.frame();
            let setup = &app(&mut window).tools_state.setup;
            if setup.notices.iter().any(|notice| notice.failure.is_some()) || Instant::now() > until {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let hex = app(&mut window);
        let setup = &hex.tools_state.setup;
        let notice = setup.notices.iter().find(|notice| notice.failure.is_some()).expect("a notice");
        assert_eq!((notice.server_name.as_str(), notice.command.as_str()), ("rust", rustc.as_str()));
        assert_eq!(notice.install_hint.as_deref(), Some("rustup component add rust-analyzer"));
        assert_eq!(notice.path, file);
        assert!(setup.running_step.is_none() && setup.queued_steps.is_empty(), "nothing is installed by itself");
        assert!(hex.tools.lsp.has_failed_server(&file));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
