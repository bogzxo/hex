//! The Publish Game dialog: platform, code tier, output folder, a pre-flight manifest with a
//! NativeAOT and performance readiness pane, the six stages and their log.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use glam::Vec2;
use horizon::ui::controls::ButtonFace;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Action, Cursor, EventCtx, Paint, Widget};

use crate::testing::format_duration;
use super::reach::bytes;
use super::{Event as Progress, Manifest, Options, Readiness, Report, STAGES, Stage, Target, Tier};

const PAD: f32 = 20.0;
const PX: f32 = 13.0;
const SMALL: f32 = 12.0;
const LOG_LINES: usize = 600;
/// The action the host answers by hiding the dialog.
pub(crate) const CLOSE: &str = "engine:publish_close";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Close,
    Target(Target),
    Tier(Tier),
    Light,
    Output,
    Reset,
    Refresh,
    /// The manifest tab, or with `true` the performance one.
    Pane(bool),
    Publish,
    Cancel,
    Reveal,
    /// Plays what was published for the browser.
    Play,
}

enum Preview {
    Loading,
    Ready(Manifest),
    Failed(String),
}

pub(crate) struct PublishDialog {
    options: Options,
    output: String,
    editing: bool,
    preview: Preview,
    preview_rx: Option<Receiver<Progress>>,
    readiness: Option<Readiness>,
    performance_pane: bool,
    stages: [Option<Stage>; 6],
    log: Vec<String>,
    worker: Option<Receiver<Progress>>,
    cancel: Arc<AtomicBool>,
    result: Option<Result<Report, String>>,
    hover: Option<Hit>,
    hits: RefCell<Vec<(Rect, Hit)>>,
    icons: Option<Font>,
    spin: f32,
}

/// `text` in lines that fit `width`.
pub(crate) fn wrap(font: &Font, text: &str, px: f32, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let next = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && font.measure(&next, px).x > width {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        } else {
            line = next;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// `text` cut with an ellipsis so it fits `width`.
pub(crate) fn fit(font: &Font, text: &str, px: f32, width: f32) -> String {
    if font.measure(text, px).x <= width {
        return text.to_owned();
    }
    let mut out: String = text.to_owned();
    while !out.is_empty() && font.measure(&format!("{out}…"), px).x > width {
        out.pop();
    }
    format!("{out}…")
}

impl PublishDialog {
    pub(crate) fn new(root: &Path, scene: Option<String>) -> Self {
        let mut options = Options::for_project(root);
        options.scene = scene;
        let mut dialog = Self {
            output: options.output.display().to_string(),
            options,
            editing: false,
            preview: Preview::Loading,
            preview_rx: None,
            readiness: None,
            performance_pane: false,
            stages: Default::default(),
            log: Vec::new(),
            worker: None,
            cancel: Arc::new(AtomicBool::new(false)),
            result: None,
            hover: None,
            hits: RefCell::new(Vec::new()),
            icons: None,
            spin: 0.0,
        };
        dialog.refresh();
        dialog
    }

    pub(crate) fn set_icon_font(&mut self, font: Font) {
        self.icons = Some(font);
    }

    /// Shows the dialog again for `root`; a run that is still going keeps its progress.
    pub(crate) fn reopen(&mut self, root: &Path, scene: Option<String>) {
        if self.worker.is_none() {
            let (target, tier, light) = (self.options.target, self.options.tier, self.options.light);
            if self.options.root != root {
                self.options = Options::for_project(root);
                self.output = self.options.output.display().to_string();
            }
            self.options.target = target;
            self.options.tier = tier;
            self.options.light = light;
            self.options.scene = scene;
            self.stages = Default::default();
            self.log.clear();
            self.result = None;
            self.refresh();
        }
        self.editing = false;
    }

    /// The project's name and version, for the window's subtitle.
    pub(crate) fn project(&self) -> String {
        format!("{} {}", self.options.name, self.options.version)
    }

    fn running(&self) -> bool {
        self.worker.is_some()
    }

    fn refresh(&mut self) {
        let (tx, rx) = channel();
        let (root, scene) = (self.options.root.clone(), self.options.scene.clone());
        let hidl = self.options.hidl.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Progress::Preview(super::preview(&root, scene.as_deref())));
            if let Some(readiness) = hidl.and_then(|exe| super::analyse(&root, &exe)) {
                let _ = tx.send(Progress::Readiness(Box::new(readiness)));
            }
        });
        self.readiness = None;
        self.preview = Preview::Loading;
        self.preview_rx = Some(rx);
    }

    fn start(&mut self) {
        if self.running() {
            return;
        }
        let text = self.output.trim();
        if text.is_empty() {
            self.result = Some(Err("Choose an output folder".into()));
            return;
        }
        let mut options = self.options.clone();
        options.output = if Path::new(text).is_absolute() {
            PathBuf::from(text)
        } else {
            options.root.join(text)
        };
        self.cancel = Arc::new(AtomicBool::new(false));
        options.cancel = Some(self.cancel.clone());
        self.stages = Default::default();
        self.log.clear();
        self.result = None;
        self.readiness = None;
        let (tx, rx) = channel();
        super::spawn(options, tx);
        self.worker = Some(rx);
    }

    /// The window is closing: a run that is still going is cancelled.
    pub(crate) fn closed(&mut self) {
        if self.running() {
            self.cancel.store(true, Ordering::Relaxed);
        }
        self.editing = false;
    }

    /// The folder of the game that was published for the browser.
    fn page(&self) -> Option<PathBuf> {
        let Some(Ok(report)) = &self.result else { return None };
        report.output.join("horizon-page.js").is_file().then(|| report.output.clone())
    }

    fn play(&mut self) {
        let Some(folder) = self.page() else { return };
        let played = super::serve::serve(&folder).and_then(|address| crate::app::open_external_url(&address).map(|()| address));
        self.log.push(match played {
            Ok(address) => format!("The game is at {address} as long as Hex is open"),
            Err(error) => format!("The game can't be opened in the browser: {error}"),
        });
    }

    fn reveal(&self) {
        let Some(Ok(report)) = &self.result else {
            return;
        };
        let path = &report.output;
        let _ = if cfg!(target_os = "macos") {
            Command::new("open").arg("-R").arg(path).spawn()
        } else if cfg!(windows) {
            Command::new("explorer")
                .arg(format!("/select,{}", path.display()))
                .spawn()
        } else {
            Command::new("xdg-open")
                .arg(path.parent().unwrap_or(path))
                .spawn()
        };
    }

    /// Takes what the workers sent. `true` when something changed.
    fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = self.preview_rx.take() {
            let mut keep = true;
            loop {
                match rx.try_recv() {
                    Ok(Progress::Preview(result)) => {
                        self.preview = match result {
                            Ok(manifest) => Preview::Ready(manifest),
                            Err(error) => Preview::Failed(error),
                        };
                        changed = true;
                    }
                    // What a publish run found is newer than the scan
                    Ok(Progress::Readiness(readiness))
                        if self.worker.is_none() && self.readiness.is_none() =>
                    {
                        self.readiness = Some(*readiness);
                        changed = true;
                    }
                    Ok(_) => {}
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        keep = false;
                        break;
                    }
                }
            }
            if keep {
                self.preview_rx = Some(rx);
            }
        }
        if let Some(rx) = self.worker.take() {
            let mut keep = true;
            loop {
                match rx.try_recv() {
                    Ok(Progress::Stage(index, stage)) => {
                        if let Some(slot) = self.stages.get_mut(index) {
                            *slot = Some(stage);
                        }
                        changed = true;
                    }
                    Ok(Progress::Readiness(readiness)) => {
                        self.readiness = Some(*readiness);
                        self.performance_pane = true;
                        changed = true;
                    }
                    Ok(Progress::Log(line)) => {
                        self.log.push(line);
                        if self.log.len() > LOG_LINES {
                            self.log.remove(0);
                        }
                        changed = true;
                    }
                    Ok(Progress::Done(result)) => {
                        if let Err(error) = &result {
                            self.log.push(format!("Failed: {error}"));
                        }
                        self.result = Some(result);
                        keep = false;
                        changed = true;
                        break;
                    }
                    Ok(Progress::Preview(_)) => {}
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        keep = false;
                        changed = true;
                        break;
                    }
                }
            }
            if keep {
                self.worker = Some(rx);
            }
        }
        changed
    }

    /// The middle of the button for the browser and of the one that plays there, if they are to be seen.
    #[cfg(test)]
    pub(crate) fn browser_buttons(&self) -> [Option<Vec2>; 2] {
        [Hit::Target(Target::Web), Hit::Play].map(|wanted| {
            let hits = self.hits.borrow();
            hits.iter().find(|(_, hit)| *hit == wanted).map(|(rect, _)| rect.center())
        })
    }

    fn hit_at(&self, point: Vec2) -> Option<Hit> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(point))
            .map(|(_, hit)| *hit)
    }

    fn icon(&self, ctx: &mut Paint<'_>, name: &str, at: Vec2, px: f32, color: Color) {
        if let (Some(font), Some(ch)) = (&self.icons, crate::theme::Theme::codicon(name)) {
            let mut buffer = [0u8; 4];
            ctx.canvas
                .text(font, ch.encode_utf8(&mut buffer), at, px, color);
        }
    }

    fn button(
        &self,
        ctx: &mut Paint<'_>,
        rect: Rect,
        label: &str,
        primary: bool,
        enabled: bool,
        hit: Hit,
        hits: &mut Vec<(Rect, Hit)>,
    ) {
        ButtonFace::primary_if(label, primary)
            .hovered(self.hover == Some(hit))
            .enabled(enabled)
            .px(PX)
            .paint(ctx.canvas, &Font::ui(), ctx.theme, rect);
        if enabled {
            hits.push((rect, hit));
        }
    }

    fn section(&self, ctx: &mut Paint<'_>, x: f32, y: f32, title: &str) -> f32 {
        let font = Font::ui().semibold();
        ctx.canvas.text(
            &font,
            title,
            Vec2::new(x, y),
            SMALL,
            ctx.theme.readable_muted(),
        );
        y + 20.0
    }

    /// How much runs as machine code, what is slow, and first of all where it is asked for most.
    fn paint_readiness(&self, ctx: &mut Paint<'_>, panel: Rect) {
        let t = ctx.theme;
        let ui = Font::ui();
        let muted = t.readable_muted();
        let mut lines: Vec<(String, Color)> = Vec::new();
        match &self.readiness {
            None if self.preview_rx.is_some() || self.running() => {
                lines.push(("Checking the modules\u{2026}".into(), muted));
            }
            None => lines.push((
                "Nothing to say: this needs the hidl module and a project.hor".into(),
                muted,
            )),
            Some(r) => {
                match &r.failure {
                    Some(failure) => lines.push((format!("Check failed: {failure}"), t.danger)),
                    None => lines.push((r.coverage(), t.text)),
                }
                let tone = if r.performance == 0 {
                    muted
                } else {
                    t.warning()
                };
                lines.push((r.summary(), tone));
                lines.extend(
                    r.sites
                        .iter()
                        .chain(&r.fallbacks)
                        .map(|line| (line.clone(), muted)),
                );
            }
        }
        for (n, (line, ink)) in lines.into_iter().take(4).enumerate() {
            ctx.canvas.text(
                &ui,
                &fit(&ui, &line, SMALL, panel.width - 28.0),
                Vec2::new(panel.x + 14.0, panel.y + 10.0 + n as f32 * 19.0),
                SMALL,
                ink,
            );
        }
    }

    fn stage_dot(&self, ctx: &mut Paint<'_>, center: Vec2, stage: &Option<Stage>) {
        let t = ctx.theme;
        let r = 6.5;
        let rect = Rect::new(center.x - r, center.y - r, r * 2.0, r * 2.0);
        match stage {
            None => ctx.canvas.stroke_rect(rect, r, 1.5, t.hairline_strong()),
            Some(Stage::Running) => {
                let pulse = 0.55 + 0.45 * (self.spin * 6.0).sin().abs();
                ctx.canvas.rounded_rect(rect, r, t.accent.with_alpha(pulse));
            }
            Some(Stage::Passed(_)) => {
                ctx.canvas.rounded_rect(rect, r, t.success);
                self.icon(
                    ctx,
                    "check",
                    Vec2::new(center.x - 5.0, center.y - 6.0),
                    10.0,
                    t.on_accent,
                );
            }
            Some(Stage::Skipped) => {
                ctx.canvas.stroke_rect(rect, r, 1.5, t.hairline_strong());
                ctx.canvas.fill_rect(
                    Rect::new(center.x - 3.0, center.y - 0.5, 6.0, 1.0),
                    t.readable_muted(),
                );
            }
            Some(Stage::Failed(_)) => {
                ctx.canvas.rounded_rect(rect, r, t.danger);
                self.icon(
                    ctx,
                    "close",
                    Vec2::new(center.x - 4.5, center.y - 5.5),
                    9.0,
                    t.on_accent,
                );
            }
        }
    }

    fn paint_window(&self, ctx: &mut Paint<'_>) {
        let win = ctx.bounds;
        let t = ctx.theme;
        let ui = Font::ui();
        let semi = ui.semibold();
        let mono = Font::mono();
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        let running = self.running();

        let x = win.x + PAD;
        let width = win.width - PAD * 2.0;
        let mut y = win.y + 14.0;

        // Target platform.
        y = self.section(ctx, x, y, "Target platform");
        let (mut px, mut py) = (x, y);
        for target in Target::ALL {
            let label = target.label();
            let w = ui.measure(label, PX).x + 24.0;
            if px + w > x + width && px > x {
                px = x;
                py += 32.0;
            }
            let rect = Rect::new(px, py, w, 28.0);
            let selected = self.options.target == target;
            let hit = Hit::Target(target);
            let fill = if selected {
                t.accent_tint()
            } else if self.hover == Some(hit) && !running {
                t.hover
            } else {
                t.raised()
            };
            ctx.canvas.rounded_rect(rect, 6.0, fill);
            ctx.canvas.stroke_rect(
                rect,
                6.0,
                if selected { 1.5 } else { 1.0 },
                if selected { t.accent } else { t.hairline() },
            );
            ctx.canvas.text(
                &ui,
                label,
                Vec2::new(
                    rect.x + 12.0,
                    (rect.y + (28.0 - ui.line_height(PX)) * 0.5).round(),
                ),
                PX,
                if selected { t.accent_text() } else { t.text },
            );
            if !running {
                hits.push((rect, hit));
            }
            px += w + 6.0;
        }
        y = py + 32.0;
        ctx.canvas.text(
            &ui,
            &fit(&ui, self.options.target.detail(), SMALL, width),
            Vec2::new(x, y),
            SMALL,
            t.readable_muted(),
        );
        y += 24.0;

        // How the scripts go along.
        y = self.section(ctx, x, y, "Scripts");
        let card_w = (width - 12.0) * 0.5;
        let tiers = [
            (
                Tier::Bytecode,
                "As they are \u{2014} the game starts and runs well with them (recommended)",
                "Runs on every computer and in a browser".to_owned(),
                t.success,
            ),
            (
                Tier::AotImage,
                "Also as machine code \u{2014} faster where scripts calculate a lot",
                "Only for computers like this one".to_owned(),
                t.warning(),
            ),
        ];
        let mut tier_h: f32 = 0.0;
        for (i, (tier, title, badge, tone)) in tiers.into_iter().enumerate() {
            let rect = Rect::new(x + i as f32 * (card_w + 12.0), y, card_w, 74.0);
            tier_h = tier_h.max(rect.height);
            let selected = self.options.tier == tier;
            let hit = Hit::Tier(tier);
            let fill = if selected {
                t.accent_tint()
            } else if self.hover == Some(hit) && !running {
                t.hover
            } else {
                t.raised()
            };
            ctx.canvas.rounded_rect(rect, 8.0, fill);
            ctx.canvas.stroke_rect(
                rect,
                8.0,
                if selected { 1.5 } else { 1.0 },
                if selected { t.accent } else { t.hairline() },
            );
            let lines = wrap(&semi, title, PX, card_w - 28.0);
            for (n, line) in lines.iter().take(2).enumerate() {
                ctx.canvas.text(
                    &semi,
                    line,
                    Vec2::new(rect.x + 14.0, rect.y + 9.0 + n as f32 * 17.0),
                    PX,
                    t.text,
                );
            }
            ctx.canvas.rounded_rect(
                Rect::new(rect.x + 14.0, rect.bottom() - 22.0, 6.0, 6.0),
                3.0,
                tone,
            );
            ctx.canvas.text(
                &ui,
                &fit(&ui, &badge, SMALL, card_w - 40.0),
                Vec2::new(rect.x + 26.0, rect.bottom() - 26.0),
                SMALL,
                t.readable_muted(),
            );
            if !running {
                hits.push((rect, hit));
            }
        }
        y += tier_h + 12.0;

        // Output folder.
        y = self.section(ctx, x, y, "Output folder");
        let reset = Rect::new(x + width - 64.0, y, 64.0, 30.0);
        let field = Rect::new(x, y, width - 72.0, 30.0);
        ctx.canvas.rounded_rect(field, 6.0, t.field());
        ctx.canvas.stroke_rect(
            field,
            6.0,
            if self.editing { 1.5 } else { 1.0 },
            if self.editing {
                t.accent
            } else {
                t.hairline_strong()
            },
        );
        let shown = if self.output.is_empty() {
            "Folder to write the game into".to_owned()
        } else {
            self.output.clone()
        };
        let start = {
            let w = ui.measure(&shown, PX).x;
            (field.width - 24.0 - w).min(0.0)
        };
        ctx.canvas
            .clipped(field.inset(horizon_core::Insets::all(1.0)), |canvas| {
                canvas.text(
                    &ui,
                    &shown,
                    Vec2::new(
                        field.x + 12.0 + if self.editing { start } else { 0.0 },
                        (field.y + (30.0 - ui.line_height(PX)) * 0.5).round(),
                    ),
                    PX,
                    if self.output.is_empty() {
                        t.text_faint()
                    } else {
                        t.text
                    },
                );
            });
        if self.editing {
            let w = ui.measure(&self.output, PX).x;
            let cx = (field.x + 12.0 + w + start).min(field.right() - 8.0);
            ctx.canvas
                .fill_rect(Rect::new(cx, field.y + 7.0, 1.5, 16.0), t.accent);
        }
        if !running {
            hits.push((field, Hit::Output));
        }
        self.button(ctx, reset, "Reset", false, !running, Hit::Reset, &mut hits);
        y += 40.0;

        // The light of 3D scenes, for a game that has light probes.
        if let Preview::Ready(Manifest { lit: 1.., .. }) = &self.preview {
            let on = self.options.light;
            let square = Rect::new(x, y + 2.0, 16.0, 16.0);
            ctx.canvas.rounded_rect(square, 4.0, if on { t.accent } else { t.field() });
            if on {
                self.icon(ctx, "check", Vec2::new(square.x + 2.5, square.y + 2.0), 11.0, t.on_accent);
            } else {
                let line = if self.hover == Some(Hit::Light) && !running { t.accent } else { t.hairline_strong() };
                ctx.canvas.stroke_rect(square, 4.0, 1.0, line);
            }
            let label = "Finish the light of the scenes first. It can take minutes, and without it players see the light come";
            let label = fit(&ui, label, PX, width - 24.0);
            ctx.canvas.text(&ui, &label, Vec2::new(x + 24.0, y + 1.0), PX, t.text);
            if !running {
                hits.push((Rect::new(x, y - 3.0, 24.0 + ui.measure(&label, PX).x, 26.0), Hit::Light));
            }
            y += 32.0;
        }

        // What goes along and what is slow, one panel with two tabs.
        let performance = match &self.readiness {
            Some(r) if r.performance > 0 => format!("Performance ({})", r.performance),
            _ => "Performance".to_owned(),
        };
        let mut tab_x = x;
        for (label, pane) in [("What goes along", false), (performance.as_str(), true)] {
            let selected = self.performance_pane == pane;
            let width = semi.measure(label, SMALL).x;
            ctx.canvas.text(
                &semi,
                label,
                Vec2::new(tab_x, y),
                SMALL,
                if selected || self.hover == Some(Hit::Pane(pane)) {
                    t.text
                } else {
                    t.readable_muted()
                },
            );
            if selected {
                ctx.canvas
                    .fill_rect(Rect::new(tab_x, y + 17.0, width, 2.0), t.accent);
            }
            hits.push((Rect::new(tab_x, y - 4.0, width, 24.0), Hit::Pane(pane)));
            tab_x += width + 18.0;
        }
        let refresh = Rect::new(x + width - 70.0, y - 5.0, 70.0, 24.0);
        self.button(
            ctx,
            refresh,
            "Rescan",
            false,
            !running,
            Hit::Refresh,
            &mut hits,
        );
        y += 24.0;
        let panel = Rect::new(x, y, width, 92.0);
        ctx.canvas.rounded_rect(panel, 8.0, t.sunken());
        ctx.canvas.stroke_rect(panel, 8.0, 1.0, t.hairline());
        match &self.preview {
            _ if self.performance_pane => self.paint_readiness(ctx, panel),
            Preview::Loading => {
                ctx.canvas.text(
                    &ui,
                    "Scanning the project\u{2026}",
                    Vec2::new(panel.x + 14.0, panel.y + 14.0),
                    PX,
                    t.readable_muted(),
                );
            }
            Preview::Failed(error) => {
                for (n, line) in wrap(&ui, error, PX, panel.width - 28.0)
                    .iter()
                    .take(3)
                    .enumerate()
                {
                    ctx.canvas.text(
                        &ui,
                        line,
                        Vec2::new(panel.x + 14.0, panel.y + 12.0 + n as f32 * 18.0),
                        PX,
                        t.danger,
                    );
                }
            }
            Preview::Ready(m) => {
                let tiles = [
                    (m.scenes.to_string(), "Scenes".to_owned(), t.text),
                    (m.prefabs.to_string(), "Prefabs".to_owned(), t.text),
                    (m.scripts.to_string(), "Scripts".to_owned(), t.text),
                    (
                        m.assets.to_string(),
                        format!("Files in use \u{b7} {}", bytes(m.asset_bytes)),
                        t.text,
                    ),
                    (
                        m.stripped.to_string(),
                        format!("Left out \u{b7} {} saved", bytes(m.stripped_bytes)),
                        t.accent_text(),
                    ),
                ];
                let widths = [0.15, 0.15, 0.15, 0.275, 0.275];
                let mut tx = panel.x + 14.0;
                for ((value, caption, ink), share) in tiles.into_iter().zip(widths) {
                    let w = (panel.width - 28.0) * share;
                    ctx.canvas
                        .text(&semi, &value, Vec2::new(tx, panel.y + 10.0), 20.0, ink);
                    ctx.canvas.text(
                        &ui,
                        &fit(&ui, &caption, SMALL, w - 8.0),
                        Vec2::new(tx, panel.y + 38.0),
                        SMALL,
                        t.readable_muted(),
                    );
                    tx += w;
                }
                let stripped: Vec<&str> = m
                    .stripped_paths
                    .iter()
                    .take(3)
                    .map(String::as_str)
                    .collect();
                let more = m.stripped.saturating_sub(stripped.len());
                let missing = m.missing.first();
                let note = if let Some((model, file)) = missing {
                    let more = m.missing.len() - 1;
                    let more = if more > 0 { format!(" \u{b7} +{more} more") } else { String::new() };
                    format!("{model} names {file}, which is not there{more}")
                } else if m.stripped == 0 {
                    format!(
                        "Starts with {} \u{b7} every file is used",
                        m.entry_scene
                    )
                } else {
                    format!(
                        "Starts with {} \u{b7} left out: {}{}",
                        m.entry_scene,
                        stripped.join(", "),
                        if more > 0 {
                            format!(" +{more} more")
                        } else {
                            String::new()
                        }
                    )
                };
                ctx.canvas.text(
                    &ui,
                    &fit(&ui, &note, SMALL, panel.width - 28.0),
                    Vec2::new(panel.x + 14.0, panel.y + 66.0),
                    SMALL,
                    if missing.is_some() { t.danger } else { t.readable_muted() },
                );
            }
        }
        y = panel.bottom() + 14.0;

        // Footer first, so the log takes what is left.
        let footer_y = win.bottom() - 52.0;
        ctx.canvas
            .fill_rect(Rect::new(win.x, footer_y, win.width, 1.0), t.hairline());
        let by = footer_y + 11.0;
        let mut bx = win.right() - PAD;
        let mut place = |w: f32| {
            bx -= w;
            let rect = Rect::new(bx, by, w, 30.0);
            bx -= 8.0;
            rect
        };
        if running {
            let rect = place(96.0);
            self.button(ctx, rect, "Cancel", false, true, Hit::Cancel, &mut hits);
        } else {
            let rect = place(96.0);
            self.button(ctx, rect, "Publish", true, true, Hit::Publish, &mut hits);
            let rect = place(72.0);
            self.button(ctx, rect, "Close", false, true, Hit::Close, &mut hits);
            if matches!(self.result, Some(Ok(_))) {
                let rect = place(84.0);
                self.button(ctx, rect, "Reveal", false, true, Hit::Reveal, &mut hits);
            }
            if self.page().is_some() {
                let rect = place(132.0);
                self.button(ctx, rect, "Play in Browser", false, true, Hit::Play, &mut hits);
            }
        }
        let status_w = (bx - x).max(0.0);
        let (status, tone) = match &self.result {
            _ if running => ("Publishing\u{2026}".to_owned(), t.readable_muted()),
            Some(Ok(report)) => (
                format!(
                    "Published {} \u{b7} {} \u{b7} {}",
                    report
                        .output
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                    bytes(report.bytes),
                    format_duration(Duration::from_millis(report.millis))
                ),
                t.success,
            ),
            Some(Err(error)) => (error.clone(), t.danger),
            None => (
                "Puts all that the game needs into one folder"
                    .to_owned(),
                t.readable_muted(),
            ),
        };
        ctx.canvas.text(
            &ui,
            &fit(&ui, &status, PX, status_w),
            Vec2::new(x, footer_y + 18.0),
            PX,
            tone,
        );

        // Stages.
        y = self.section(ctx, x, y, "Progress");
        let column = width * 0.5;
        for (i, name) in STAGES.iter().enumerate() {
            let cx = x + (i / 3) as f32 * column;
            let cy = y + (i % 3) as f32 * 22.0;
            self.stage_dot(ctx, Vec2::new(cx + 7.0, cy + 9.0), &self.stages[i]);
            ctx.canvas.text(
                &ui,
                &format!("{} {name}", i + 1),
                Vec2::new(cx + 22.0, cy + 1.0),
                PX,
                if self.stages[i].is_some() {
                    t.text
                } else {
                    t.readable_muted()
                },
            );
            if let Some(Stage::Passed(ms)) = &self.stages[i] {
                let text = format_duration(Duration::from_millis(*ms));
                let w = ui.measure(&text, SMALL).x;
                ctx.canvas.text(
                    &ui,
                    &text,
                    Vec2::new(cx + column - 24.0 - w, cy + 2.0),
                    SMALL,
                    t.readable_muted(),
                );
            }
        }
        y += 3.0 * 22.0 + 4.0;
        let bar = Rect::new(x, y, width, 4.0);
        ctx.canvas.rounded_rect(bar, 2.0, t.track());
        let done: f32 = self
            .stages
            .iter()
            .map(|stage| match stage {
                Some(Stage::Passed(_) | Stage::Skipped) => 1.0,
                Some(Stage::Running) => 0.5,
                _ => 0.0,
            })
            .sum::<f32>()
            / STAGES.len() as f32;
        let failed = self
            .stages
            .iter()
            .any(|s| matches!(s, Some(Stage::Failed(_))));
        if done > 0.0 || failed {
            ctx.canvas.rounded_rect(
                Rect::new(bar.x, bar.y, (bar.width * done).max(4.0), bar.height),
                2.0,
                if failed { t.danger } else { t.accent },
            );
        }
        y += 14.0;

        // Log.
        let log = Rect::new(x, y, width, (footer_y - y - 12.0).max(0.0));
        if log.height >= 30.0 {
            ctx.canvas.rounded_rect(log, 6.0, t.sunken());
            ctx.canvas.stroke_rect(log, 6.0, 1.0, t.hairline());
            let rows = ((log.height - 12.0) / 16.0).floor().max(1.0) as usize;
            let first = self.log.len().saturating_sub(rows);
            ctx.canvas.clipped(log, |canvas| {
                for (n, line) in self.log[first..].iter().enumerate() {
                    let ink = if line.starts_with("Failed") {
                        t.danger
                    } else {
                        t.text
                    };
                    canvas.text(
                        &mono,
                        &fit(&mono, line, SMALL, log.width - 20.0),
                        Vec2::new(log.x + 10.0, log.y + 7.0 + n as f32 * 16.0),
                        SMALL,
                        ink,
                    );
                }
            });
        }
        *self.hits.borrow_mut() = hits;
    }
}

impl Widget for PublishDialog {
    fn measure(&self, _: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        self.editing
    }

    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        match self.hit_at(point) {
            Some(Hit::Output) => Some(Cursor::Text),
            None => None,
            Some(_) => Some(Cursor::Pointer),
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let mut redraw = self.poll();
        if self.running() {
            self.spin += dt;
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
        match &event.event {
            InputEvent::MouseMotion(point) => {
                let hover = self.hit_at(*point);
                if hover != self.hover {
                    self.hover = hover;
                    ctx.redraw();
                }
            }
            InputEvent::Pointer(pointer) if pointer.button == MouseButton::Left => {
                if pointer.phase != Phase::Down {
                    return;
                }
                ctx.consume();
                let hit = self.hit_at(pointer.position);
                if hit != Some(Hit::Output) {
                    self.editing = false;
                }
                match hit {
                    Some(Hit::Close) => ctx.emit(Action::Custom(CLOSE.into())),
                    Some(Hit::Target(target)) if !self.running() => self.options.target = target,
                    Some(Hit::Tier(tier)) if !self.running() => self.options.tier = tier,
                    Some(Hit::Light) if !self.running() => self.options.light = !self.options.light,
                    Some(Hit::Output) if !self.running() => self.editing = true,
                    Some(Hit::Reset) if !self.running() => {
                        self.output = self.options.root.join("dist").display().to_string();
                    }
                    Some(Hit::Refresh) if !self.running() => self.refresh(),
                    Some(Hit::Pane(performance)) => self.performance_pane = performance,
                    Some(Hit::Publish) => self.start(),
                    Some(Hit::Cancel) => {
                        self.cancel.store(true, Ordering::Relaxed);
                        self.log.push("Cancelling after the current stage".into());
                    }
                    Some(Hit::Reveal) => self.reveal(),
                    Some(Hit::Play) => self.play(),
                    _ => {}
                }
                ctx.redraw();
            }
            InputEvent::Scroll(_) => ctx.consume(),
            InputEvent::Text(text) | InputEvent::Paste(text) if self.editing => {
                self.output.extend(text.chars().filter(|c| !c.is_control()));
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key {
                key: Key::Backspace,
                down: true,
                ..
            } if self.editing => {
                self.output.pop();
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key {
                key: Key::Enter,
                down: true,
                ..
            } => {
                if self.editing {
                    self.editing = false;
                } else {
                    self.start();
                }
                ctx.consume();
                ctx.redraw();
            }
            // Escape leaves the folder field first; otherwise the window's frame takes it.
            InputEvent::Key {
                key: Key::Escape,
                down: true,
                ..
            } if self.editing => {
                self.editing = false;
                ctx.consume();
                ctx.redraw();
            }
            _ => {}
        }
    }
}
