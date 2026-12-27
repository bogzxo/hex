//! Production AOT & Zero-Tool App Packaging Build Center (`HidlBuildCenterWindow`, `880×660`).
//!
//! Pure UI + model module driving embedded `<hex-ide> hidl build ...` pipelines with zero external
//! compilers or linkers required. Does not edit any existing module or Cargo manifest.

use std::cell::{Cell, RefCell};

use glam::Vec2;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, State};
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_ui::motion::ScrollEase;
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

pub const DEFAULT_W: f32 = 880.0;
pub const DEFAULT_H: f32 = 660.0;
const PAD: f32 = 18.0;
const FONT_PX: f32 = 13.0;
const SMALL_PX: f32 = 12.0;

/// The compiler's own names behind a plain label, shown while the pointer rests on it.
fn expert_lines(hit: Hit) -> Option<&'static [&'static str]> {
    Some(match hit {
        Hit::GateCheck => &["Static check: hidl check"],
        Hit::GateTests => &["Project tests: hidl test"],
        _ => return None,
    })
}

fn hairline(theme: &horizon_ui::Theme) -> Color {
    theme.line()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreFlightGates {
    pub static_check: bool,
    pub run_tests: bool,
}

impl Default for PreFlightGates {
    fn default() -> Self {
        Self {
            static_check: true,
            run_tests: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageStatus {
    Pending,
    Running,
    Passed(u64),
    Skipped,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildStageRow {
    pub label: String,
    pub status: StageStatus,
}

impl BuildStageRow {
    pub fn default_stages() -> Vec<Self> {
        let one = |label: &str| Self { label: label.to_owned(), status: StageStatus::Pending };
        vec![one("Check the scripts"), one("Run the tests"), one("Build the program")]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildArtifact {
    pub output_path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildCenterEvent {
    /// Opens the values for finished builds.
    OpenSettings,
    ToggleGate(&'static str),
    BrowseTarget,
    StartBuild,
    RunArtifact,
    DebugArtifact,
    RevealArtifact,
    CopyArtifactInfo,
}

#[derive(Debug, Clone)]
pub struct BuildCenterSnapshot {
    pub input_path: String,
    pub output_path: String,
    pub runner_label: String,
    /// How the scripts of the build run, in a few words.
    pub scripts: String,
    pub gates: PreFlightGates,
    pub building: bool,
    pub stages: Vec<BuildStageRow>,
    pub log_lines: Vec<String>,
    pub artifact: Option<BuildArtifact>,
}

impl Default for BuildCenterSnapshot {
    fn default() -> Self {
        Self {
            input_path: String::new(),
            output_path: String::new(),
            runner_label: "Self-contained hex-ide.exe runner".to_owned(),
            scripts: String::new(),
            gates: PreFlightGates::default(),
            building: false,
            stages: BuildStageRow::default_stages(),
            log_lines: Vec::new(),
            artifact: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    Settings,
    BrowseTarget,
    GateCheck,
    GateTests,
    BuildBtn,
    ToggleLog,
    RunBtn,
    DebugBtn,
    RevealBtn,
    CopyBtn,
}

/// Draggable, resizable `880×660` floating Build Center for HIDL standalone `.exe` packaging.
pub struct HidlBuildCenterWindow {
    snap: BuildCenterSnapshot,
    icon_font: Option<Font>,
    log_expanded: bool,
    log_scroll: f32,
    log_scroll_ease: ScrollEase,
    hover: Option<Hit>,
    hits: RefCell<Vec<(Rect, Hit)>>,
    last_bounds: Cell<Rect>,
    events: Vec<BuildCenterEvent>,
}

impl Default for HidlBuildCenterWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl HidlBuildCenterWindow {
    pub fn new() -> Self {
        Self {
            snap: BuildCenterSnapshot::default(),
            icon_font: None,
            log_expanded: false,
            log_scroll: 0.0,
            log_scroll_ease: ScrollEase::new(),
            hover: None,
            hits: RefCell::new(Vec::new()),
            last_bounds: Cell::new(Rect::ZERO),
            events: Vec::new(),
        }
    }

    pub fn set_icon_font(&mut self, font: Font) {
        self.icon_font = Some(font);
    }

    pub fn set_snapshot(&mut self, snap: BuildCenterSnapshot) {
        self.snap = snap;
    }

    pub fn take_events(&mut self) -> Vec<BuildCenterEvent> {
        std::mem::take(&mut self.events)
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
        let mut face = Face::text(label).at(SMALL_PX);
        face.icon = icon.and_then(Icon::named);
        let variant = if primary { Variant::Primary } else { Variant::Secondary };
        parts::button(ctx.canvas, &Font::ui(), ctx.theme, rect, face, variant, State::over(self.hover == Some(hit)));
        hits.push((rect, hit));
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

impl HidlBuildCenterWindow {
    /// The open spring; the host plays it as it shows the window.
    fn paint_window(&self, ctx: &mut Paint<'_>) {
        let win = ctx.bounds;
        self.last_bounds.set(win);
        let theme = ctx.theme;
        let line = hairline(theme);
        let ui_font = Font::ui();
        let ui_semi = ui_font.semibold();
        let mono_font = Font::mono();
        let mut hits = Vec::new();

        let x = win.x + PAD;
        let inner_w = win.width - PAD * 2.0;
        let mut y = win.y + 16.0;

        // How the scripts run, with the way to change it.
        let card = Rect::new(x, y, inner_w, 72.0);
        ctx.canvas.rounded_rect(card, 8.0, theme.elevated);
        ctx.canvas.stroke_rect(card, 8.0, 1.0, line);
        let words = Rect::new(card.x + 16.0, card.y, (card.width - 16.0 - 130.0).max(0.0), card.height);
        ctx.canvas.clipped(words, |c| {
            c.text(&ui_semi, "How its scripts run", Vec2::new(words.x, card.y + 14.0), FONT_PX, theme.text);
            c.text(&ui_font, &self.snap.scripts, Vec2::new(words.x, card.y + 42.0), SMALL_PX, theme.muted);
        });
        let change = Rect::new(card.right() - 110.0, card.y + 22.0, 94.0, 28.0);
        self.draw_button(ctx, change, "Change...", Some("settings-gear"), false, Hit::Settings, &mut hits);
        y += 86.0;

        // Target & Output card
        let io_card = Rect::new(x, y, inner_w, 74.0);
        ctx.canvas.rounded_rect(io_card, 8.0, theme.elevated);
        ctx.canvas.stroke_rect(io_card, 8.0, 1.0, line);
        let inp = if self.snap.input_path.is_empty() {
            "(no target yet: click Browse... to pick a .hor file or project.hor)"
        } else {
            self.snap.input_path.as_str()
        };
        let outp = if self.snap.output_path.is_empty() {
            "(derived beside input)"
        } else {
            self.snap.output_path.as_str()
        };
        // the paths stop short of the Browse button instead of running under it
        let io_clip = Rect::new(
            io_card.x + 16.0,
            io_card.y,
            (io_card.width - 16.0 - 130.0).max(0.0),
            io_card.height,
        );
        ctx.canvas.clipped(io_clip, |c| {
            c.text(
                &ui_font,
                &format!("Input:  {inp}"),
                Vec2::new(io_card.x + 16.0, io_card.y + 12.0),
                SMALL_PX + 0.5,
                theme.text,
            );
            c.text(
                &ui_font,
                &format!("Output: {outp}   ·   {}", self.snap.runner_label),
                Vec2::new(io_card.x + 16.0, io_card.y + 38.0),
                SMALL_PX,
                theme.muted,
            );
        });
        self.draw_button(
            ctx,
            Rect::new(
                io_card.x + io_card.width - 110.0,
                io_card.y + 22.0,
                94.0,
                28.0,
            ),
            "Browse...",
            Some("folder"),
            false,
            Hit::BrowseTarget,
            &mut hits,
        );
        y += io_card.height + 14.0;

        // What is done before the build.
        let gate_rows = [
            (
                "Check for errors first",
                self.snap.gates.static_check,
                Hit::GateCheck,
            ),
            (
                "Run project tests",
                self.snap.gates.run_tests,
                Hit::GateTests,
            ),
        ];
        let gw = (inner_w - 24.0) * 0.5;
        for (i, (label, on, hit)) in gate_rows.into_iter().enumerate() {
            let gr = Rect::new(x + i as f32 * (gw + 24.0), y, gw, 22.0);
            let box_r = Rect::new(gr.x, gr.y + 3.0, 16.0, 16.0);
            ctx.canvas
                .rounded_rect(box_r, 4.0, if on { theme.accent } else { theme.elevated });
            ctx.canvas
                .stroke_rect(box_r, 4.0, 1.0, if on { theme.accent } else { line });
            if on {
                let (cx, cy) = if let (Some(font), Some(ch)) = (
                    self.icon_font.as_ref(),
                    crate::theme::Theme::codicon("check"),
                ) {
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    let mw = font.measure(s, 12.0).x;
                    (
                        (box_r.x + (box_r.width - mw) * 0.5).round(),
                        (box_r.y + (box_r.height - font.line_height(12.0)) * 0.5).round(),
                    )
                } else {
                    (box_r.x + 2.0, box_r.y + 2.0)
                };
                self.draw_icon(ctx, "check", Vec2::new(cx, cy), 12.0, theme.on_accent);
            }
            ctx.canvas.text(
                &ui_font,
                label,
                Vec2::new(box_r.x + 24.0, gr.y + 3.0),
                SMALL_PX + 0.5,
                theme.text,
            );
            hits.push((gr, hit));
        }
        y += 36.0;

        // Build CTA row + Stage pipeline
        let build_btn = Rect::new(x + inner_w - 196.0, y, 196.0, 32.0);
        self.draw_button(
            ctx,
            build_btn,
            if self.snap.building {
                "Building…"
            } else {
                "Build Standalone .exe"
            },
            Some("play"),
            true,
            Hit::BuildBtn,
            &mut hits,
        );
        ctx.canvas.text(
            &ui_semi,
            "Steps",
            Vec2::new(x, y + 7.0),
            FONT_PX,
            theme.text,
        );
        y += 40.0;

        let stage_card = Rect::new(x, y, inner_w, 14.0 + self.snap.stages.len() as f32 * 23.0);
        ctx.canvas.rounded_rect(stage_card, 8.0, theme.elevated);
        ctx.canvas.stroke_rect(stage_card, 8.0, 1.0, line);
        for (i, stage) in self.snap.stages.iter().enumerate() {
            let ry = stage_card.y + 10.0 + i as f32 * 23.0;
            let (badge, col) = match &stage.status {
                StageStatus::Pending => ("Pending".to_owned(), theme.muted),
                StageStatus::Running => ("Running…".to_owned(), theme.accent),
                StageStatus::Passed(ms) => (format!("Passed · {ms} ms"), theme.success),
                StageStatus::Skipped => ("Skipped".to_owned(), theme.muted),
                StageStatus::Failed(why) => (format!("Failed · {why}"), theme.danger),
            };
            ctx.canvas
                .circle(Vec2::new(stage_card.x + 18.0, ry + 7.5), 4.0, col);
            ctx.canvas.text(
                &ui_font,
                &stage.label,
                Vec2::new(stage_card.x + 30.0, ry),
                SMALL_PX + 0.5,
                theme.text,
            );
            let bw = ui_font.measure(&badge, SMALL_PX).x;
            ctx.canvas.text(
                &ui_font,
                &badge,
                Vec2::new(stage_card.x + stage_card.width - bw - 14.0, ry),
                SMALL_PX,
                col,
            );
        }
        y += stage_card.height + 12.0;

        // Artifact Card
        if let Some(art) = &self.snap.artifact {
            let card = Rect::new(x, y, inner_w, 86.0);
            ctx.canvas
                .rounded_rect(card, 8.0, theme.success.with_alpha(0.10));
            ctx.canvas
                .stroke_rect(card, 8.0, 1.0, theme.success.with_alpha(0.45));
            let kb = art.size_bytes as f64 / 1024.0;
            let size_label = if kb >= 1024.0 {
                format!("{:.2} MB", kb / 1024.0)
            } else {
                format!("{kb:.1} KB")
            };
            ctx.canvas.text(
                &ui_font,
                &format!(
                    "Built {}  ({size_label} · {} ms)",
                    art.output_path, art.elapsed_ms
                ),
                Vec2::new(card.x + 14.0, card.y + 12.0),
                FONT_PX,
                theme.text,
            );
            let short_sha = if art.sha256.len() > 24 {
                format!("SHA256: {}…", &art.sha256[..24])
            } else {
                format!("SHA256: {}", art.sha256)
            };
            ctx.canvas.text(
                &mono_font,
                &short_sha,
                Vec2::new(card.x + 14.0, card.y + 34.0),
                SMALL_PX,
                theme.muted,
            );
            let by = card.y + 52.0;
            let gap = 8.0;
            let bw = ((card.width - 28.0 - gap * 3.0) * 0.25).max(96.0);
            self.draw_button(
                ctx,
                Rect::new(card.x + 14.0, by, bw, 26.0),
                "Run .exe",
                Some("play"),
                true,
                Hit::RunBtn,
                &mut hits,
            );
            self.draw_button(
                ctx,
                Rect::new(card.x + 14.0 + (bw + gap), by, bw, 26.0),
                "Debug Time-Travel",
                Some("debug-alt"),
                false,
                Hit::DebugBtn,
                &mut hits,
            );
            self.draw_button(
                ctx,
                Rect::new(card.x + 14.0 + (bw + gap) * 2.0, by, bw, 26.0),
                "Reveal in File Explorer",
                Some("folder-opened"),
                false,
                Hit::RevealBtn,
                &mut hits,
            );
            self.draw_button(
                ctx,
                Rect::new(card.x + 14.0 + (bw + gap) * 3.0, by, bw, 26.0),
                "Copy Path / SHA256",
                Some("copy"),
                false,
                Hit::CopyBtn,
                &mut hits,
            );
            y += card.height + 10.0;
        }

        // Collapsible compiler/CLIF output log (real Codicon chevron, zero tofu)
        let log_hdr = Rect::new(x, y, 180.0, 22.0);
        self.draw_icon(
            ctx,
            if self.log_expanded {
                "chevron-down"
            } else {
                "chevron-right"
            },
            Vec2::new(log_hdr.x.round(), (log_hdr.y + 4.0).round()),
            13.0,
            theme.muted,
        );
        ctx.canvas.text(
            &ui_font,
            "Compiler / CLIF log",
            Vec2::new((log_hdr.x + 18.0).round(), (log_hdr.y + 3.0).round()),
            SMALL_PX,
            theme.muted,
        );
        hits.push((log_hdr, Hit::ToggleLog));
        if self.log_expanded && y + 32.0 < win.y + win.height - 14.0 {
            let log_r = Rect::new(
                x,
                y + 24.0,
                inner_w,
                (win.y + win.height - y - 38.0).max(40.0),
            );
            ctx.canvas.rounded_rect(log_r, 6.0, theme.background);
            ctx.canvas.stroke_rect(log_r, 6.0, 1.0, line);
            ctx.canvas.clipped(log_r, |c| {
                let mut ly = log_r.y + 8.0 - self.log_scroll;
                for line_text in &self.snap.log_lines {
                    if ly > log_r.bottom() - 4.0 {
                        break;
                    }
                    if ly + 15.0 >= log_r.y {
                        c.text(
                            &mono_font,
                            line_text,
                            Vec2::new(log_r.x + 10.0, ly),
                            SMALL_PX,
                            theme.text,
                        );
                    }
                    ly += 15.0;
                }
            });
        }

        // The exact names, for those who want them.
        if let Some(hit) = self.hover
            && let Some(lines) = expert_lines(hit)
            && let Some(&(over, _)) = hits.iter().find(|(_, of)| *of == hit)
        {
            let text_w = lines
                .iter()
                .map(|line| ui_font.measure(line, SMALL_PX).x)
                .fold(0.0_f32, f32::max);
            let width = text_w + 20.0;
            let height = lines.len() as f32 * 17.0 + 12.0;
            let tip = Rect::new(
                over.x.min(win.x + win.width - width - 8.0).max(win.x + 8.0),
                over.y + over.height + 6.0,
                width,
                height,
            );
            ctx.canvas.rounded_rect(tip, 6.0, theme.elevated);
            ctx.canvas.stroke_rect(tip, 6.0, 1.0, line);
            for (index, text) in lines.iter().enumerate() {
                ctx.canvas.text(
                    &ui_font,
                    text,
                    Vec2::new(tip.x + 10.0, tip.y + 6.0 + index as f32 * 17.0),
                    SMALL_PX,
                    theme.text,
                );
            }
        }

        *self.hits.borrow_mut() = hits;
    }
}

impl Widget for HidlBuildCenterWindow {
    fn focusable(&self) -> bool {
        true
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.hit_at(point).map(|_| Cursor::Pointer)
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let mut redraw = false;
        let next = self.log_scroll_ease.step(self.log_scroll, dt, 1.0);
        if (next - self.log_scroll).abs() > 0.01 {
            self.log_scroll = next;
            redraw = true;
        }
        if self.log_scroll_ease.take_needs_frame() {
            redraw = true;
        }
        if redraw {
            ctx.redraw();
        }
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_window(ctx);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let win = self.last_bounds.get();
        match &event.event {
            InputEvent::MouseMotion(pos) => {
                let next = self.hit_at(*pos);
                if next != self.hover {
                    self.hover = next;
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(ptr) if ptr.button == MouseButton::Left => match ptr.phase {
                Phase::Down if win.contains(ptr.position) => {
                    ctx.consume();
                    match self.hit_at(ptr.position) {
                        Some(Hit::Settings) => self.events.push(BuildCenterEvent::OpenSettings),
                        Some(Hit::BrowseTarget) => self.events.push(BuildCenterEvent::BrowseTarget),
                        Some(Hit::GateCheck) => {
                            self.events.push(BuildCenterEvent::ToggleGate("check"))
                        }
                        Some(Hit::GateTests) => {
                            self.events.push(BuildCenterEvent::ToggleGate("tests"))
                        }
                        Some(Hit::BuildBtn) => self.events.push(BuildCenterEvent::StartBuild),
                        Some(Hit::ToggleLog) => self.log_expanded = !self.log_expanded,
                        Some(Hit::RunBtn) => self.events.push(BuildCenterEvent::RunArtifact),
                        Some(Hit::DebugBtn) => self.events.push(BuildCenterEvent::DebugArtifact),
                        Some(Hit::RevealBtn) => self.events.push(BuildCenterEvent::RevealArtifact),
                        Some(Hit::CopyBtn) => self.events.push(BuildCenterEvent::CopyArtifactInfo),
                        None => {}
                    }
                    ctx.redraw();
                }
                _ => {}
            },
            InputEvent::Scroll(scroll) if win.contains(event.mouse) => {
                if self.log_expanded {
                    let delta = scroll.pixels(Vec2::new(win.width, win.height));
                    let content_h = self.snap.log_lines.len() as f32 * 15.0 + 16.0;
                    let max_scroll = (content_h - 100.0).max(0.0);
                    if scroll.unit == horizon_input::ScrollUnit::Lines {
                        self.log_scroll_ease
                            .wheel(self.log_scroll, -delta.y, max_scroll);
                        ctx.request_smooth();
                    } else {
                        self.log_scroll = (self.log_scroll - delta.y).clamp(0.0, max_scroll);
                        self.log_scroll_ease.stop();
                    }
                    ctx.redraw();
                }
                ctx.consume();
            }
            _ => {}
        }
    }
}
