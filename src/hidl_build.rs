//! Production AOT & Zero-Tool App Packaging Build Center (`HidlBuildCenterWindow`, `880×660`).
//!
//! Pure UI + model module driving embedded `<hex-ide> hidl build ...` pipelines with zero external
//! compilers or linkers required. Does not edit any existing module or Cargo manifest.

use std::cell::{Cell, RefCell};

use glam::Vec2;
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
        Hit::ProfileInstant => &[
            "HIDLBUN1 zero-tool bundle (~25 ms)",
            "Cranelift JIT + VM + Horizon.UI",
        ],
        Hit::ProfileAot => &[
            "Cranelift AOT release (--release)",
            "SCCP + inline + GuardType elim + native object + SHA256 manifest",
        ],
        Hit::GateCheck => &["Static check: hidl check"],
        Hit::GateTests => &["Project tests: hidl test"],
        Hit::GateJit => &["Verify JIT==VM (I1)"],
        Hit::GateSpans => &["Embed crash replay spans"],
        _ => return None,
    })
}

fn hairline(theme: &horizon_ui::Theme) -> Color {
    theme.hairline()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuildProfile {
    /// Zero-tool `HIDLBUN1` standalone `.exe` (~25 ms).
    #[default]
    InstantBundle,
    /// Full MIR optimization + Cranelift native AOT release (`--release`).
    ProductionAot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreFlightGates {
    pub static_check: bool,
    pub run_tests: bool,
    pub verify_jit_vm: bool,
    pub embed_spans: bool,
}

impl Default for PreFlightGates {
    fn default() -> Self {
        Self {
            static_check: true,
            run_tests: false,
            verify_jit_vm: false,
            embed_spans: true,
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
        vec![
            Self {
                label: "Check & Types".to_owned(),
                status: StageStatus::Pending,
            },
            Self {
                label: "MIR Optimize".to_owned(),
                status: StageStatus::Pending,
            },
            Self {
                label: "Cranelift Native Tier".to_owned(),
                status: StageStatus::Pending,
            },
            Self {
                label: "Bundle & Stamp .exe".to_owned(),
                status: StageStatus::Pending,
            },
        ]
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
    SetProfile(BuildProfile),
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
    pub profile: BuildProfile,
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
            profile: BuildProfile::InstantBundle,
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
    ProfileInstant,
    ProfileAot,
    BrowseTarget,
    GateCheck,
    GateTests,
    GateJit,
    GateSpans,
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
        let theme = ctx.theme;
        let line = hairline(theme);
        let hovered = self.hover == Some(hit);
        let bg = if primary {
            if hovered {
                theme.accent.with_alpha(0.88)
            } else {
                theme.accent
            }
        } else if hovered {
            theme.hover
        } else {
            theme.elevated
        };
        ctx.canvas.rounded_rect(rect, 6.0, bg);
        ctx.canvas.stroke_rect(
            rect,
            6.0,
            1.0,
            if primary {
                theme.accent.with_alpha(0.55)
            } else {
                line
            },
        );
        let fg = if primary { theme.on_accent } else { theme.text };
        let ui_font = Font::ui();
        let icon_px = 13.0;
        let icon_gap = 6.0;
        let measured_icon_w = icon.and_then(|name| {
            let font = self.icon_font.as_ref()?;
            let ch = crate::theme::Theme::codicon(name)?;
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            Some(font.measure(s, icon_px).x)
        });
        let icon_slot = if measured_icon_w.is_some() {
            measured_icon_w.unwrap_or(icon_px) + icon_gap
        } else {
            0.0
        };
        let tw = ui_font.measure(label, SMALL_PX).x;
        let sx = (rect.x + (rect.width - (icon_slot + tw)) * 0.5).round();
        if let (Some(name), Some(font)) = (icon, self.icon_font.as_ref()) {
            let iy = (rect.y + (rect.height - font.line_height(icon_px)) * 0.5).round();
            self.draw_icon(ctx, name, Vec2::new(sx, iy), icon_px, fg);
        }
        let ty = (rect.y + (rect.height - ui_font.line_height(SMALL_PX)) * 0.5).round();
        ctx.canvas.text(
            &ui_font,
            label,
            Vec2::new((sx + icon_slot).round(), ty),
            SMALL_PX,
            fg,
        );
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

        // Build Profile cards (2-column)
        let card_w = (inner_w - 14.0) * 0.5;
        let profiles = [
            (
                BuildProfile::InstantBundle,
                Hit::ProfileInstant,
                "zap",
                "Fast build",
                "One file, starts in a moment",
            ),
            (
                BuildProfile::ProductionAot,
                Hit::ProfileAot,
                "rocket",
                "Optimised build",
                "Slower to make, fastest to run",
            ),
        ];
        for (i, (prof, hit, icon, title, sub)) in profiles.into_iter().enumerate() {
            let r = Rect::new(x + i as f32 * (card_w + 14.0), y, card_w, 72.0);
            let sel = self.snap.profile == prof;
            ctx.canvas.rounded_rect(
                r,
                8.0,
                if sel {
                    theme.accent.with_alpha(0.14)
                } else if self.hover == Some(hit) {
                    theme.hover
                } else {
                    theme.elevated
                },
            );
            ctx.canvas.stroke_rect(
                r,
                8.0,
                if sel { 1.5 } else { 1.0 },
                if sel { theme.accent } else { line },
            );
            self.draw_icon(
                ctx,
                icon,
                Vec2::new(r.x + 16.0, r.y + 15.0),
                16.0,
                if sel { theme.accent } else { theme.muted },
            );
            let text_clip = Rect::new(r.x + 16.0, r.y, (r.width - 32.0).max(0.0), r.height);
            ctx.canvas.clipped(text_clip, |c| {
                c.text(
                    &ui_semi,
                    title,
                    Vec2::new(r.x + 40.0, r.y + 14.0),
                    FONT_PX,
                    theme.text,
                );
                c.text(
                    &ui_font,
                    sub,
                    Vec2::new(r.x + 16.0, r.y + 42.0),
                    SMALL_PX,
                    theme.muted,
                );
            });
            hits.push((r, hit));
        }
        y += 86.0;

        // Target & Output card
        let io_card = Rect::new(x, y, inner_w, 74.0);
        ctx.canvas.rounded_rect(io_card, 8.0, theme.elevated);
        ctx.canvas.stroke_rect(io_card, 8.0, 1.0, line);
        let inp = if self.snap.input_path.is_empty() {
            "(no target yet: click Browse… to pick a .hor file or project.hor)"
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
            "Browse…",
            Some("folder"),
            false,
            Hit::BrowseTarget,
            &mut hits,
        );
        y += io_card.height + 14.0;

        // Pre-Flight Gates: the everyday three, then the one under Advanced.
        let gate_rows = [
            (
                "Check for mistakes first",
                self.snap.gates.static_check,
                Hit::GateCheck,
            ),
            (
                "Run project tests",
                self.snap.gates.run_tests,
                Hit::GateTests,
            ),
            (
                "Keep crash details",
                self.snap.gates.embed_spans,
                Hit::GateSpans,
            ),
            (
                "Check compiler output",
                self.snap.gates.verify_jit_vm,
                Hit::GateJit,
            ),
        ];
        const ADVANCED_GAP: f32 = 24.0;
        ctx.canvas.text(
            &ui_font,
            "Advanced",
            Vec2::new(x, y + 2.0 * 26.0 + 6.0),
            SMALL_PX,
            theme.muted,
        );
        let gw = (inner_w - 24.0) * 0.5;
        for (i, (label, on, hit)) in gate_rows.into_iter().enumerate() {
            let col = if i < 3 { i % 2 } else { 0 };
            let row = if i < 3 { i / 2 } else { 2 };
            let extra = if i < 3 { 0.0 } else { ADVANCED_GAP };
            let gr = Rect::new(
                x + col as f32 * (gw + 24.0),
                y + row as f32 * 26.0 + extra,
                gw,
                22.0,
            );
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
        y += 62.0 + ADVANCED_GAP;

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
            "Pipeline stages",
            Vec2::new(x, y + 7.0),
            FONT_PX,
            theme.text,
        );
        y += 40.0;

        let stage_card = Rect::new(x, y, inner_w, 108.0);
        ctx.canvas.rounded_rect(stage_card, 8.0, theme.elevated);
        ctx.canvas.stroke_rect(stage_card, 8.0, 1.0, line);
        for (i, stage) in self.snap.stages.iter().take(4).enumerate() {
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
                "Reveal in Explorer",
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
                        Some(Hit::ProfileInstant) => {
                            self.events
                                .push(BuildCenterEvent::SetProfile(BuildProfile::InstantBundle));
                        }
                        Some(Hit::ProfileAot) => {
                            self.events
                                .push(BuildCenterEvent::SetProfile(BuildProfile::ProductionAot));
                        }
                        Some(Hit::BrowseTarget) => self.events.push(BuildCenterEvent::BrowseTarget),
                        Some(Hit::GateCheck) => {
                            self.events.push(BuildCenterEvent::ToggleGate("check"))
                        }
                        Some(Hit::GateTests) => {
                            self.events.push(BuildCenterEvent::ToggleGate("tests"))
                        }
                        Some(Hit::GateJit) => self.events.push(BuildCenterEvent::ToggleGate("jit")),
                        Some(Hit::GateSpans) => {
                            self.events.push(BuildCenterEvent::ToggleGate("spans"))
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

/// Computes a lowercase hex SHA-256 digest in pure Rust (zero external crate deps).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}
