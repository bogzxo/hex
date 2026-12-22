//! `NewHidlProjectWindow` (`780×560` draggable/resizable floating subwindow) — New HIDL Project
//! Wizard with 4 visual template cards, project configuration fields, Typing Mode pills, Default
//! Theme picker, and `Create & Open Project` action.

use std::cell::Cell;
use std::path::PathBuf;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_ui::{Cursor, EventCtx, Paint, Widget};

use super::model::{ProjectTemplate, TypingMode};

pub const WIZARD_WIDTH: f32 = 780.0;
pub const WIZARD_HEIGHT: f32 = 648.0;
const THEMES: &[&str] = &["Aero Dark", "Solstice", "Light"];

/// Events emitted by [`NewHidlProjectWindow`] to `crate::app::hidl_project`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WizardEvent {
    Close,
    BrowseParent,
    Create {
        template: ProjectTemplate,
        name: String,
        parent_dir: PathBuf,
        namespace: String,
        typing: TypingMode,
        theme: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveField {
    None,
    Name,
    ParentDir,
    Namespace,
}

/// Visual New HIDL Project wizard widget.
pub struct NewHidlProjectWindow {
    pub template: ProjectTemplate,
    pub name: String,
    pub parent_dir: String,
    pub namespace: String,
    pub typing: TypingMode,
    pub theme_idx: usize,
    pub error: Option<String>,
    active_field: ActiveField,
    hover: Option<Vec2>,
    last_bounds: Cell<Rect>,
    events: Vec<WizardEvent>,
}

impl Default for NewHidlProjectWindow {
    fn default() -> Self {
        Self::new("")
    }
}

impl NewHidlProjectWindow {
    #[must_use]
    pub fn new(default_parent: impl Into<String>) -> Self {
        Self {
            template: ProjectTemplate::DesktopApp,
            name: "my_hidl_app".to_owned(),
            parent_dir: default_parent.into(),
            namespace: "MyApp".to_owned(),
            typing: TypingMode::Gradual,
            theme_idx: 0,
            error: None,
            active_field: ActiveField::Name,
            hover: None,
            last_bounds: Cell::new(Rect::ZERO),
            events: Vec::new(),
        }
    }

    pub fn set_parent_dir(&mut self, dir: impl Into<String>) {
        self.parent_dir = dir.into();
    }

    pub fn take_events(&mut self) -> Vec<WizardEvent> {
        std::mem::take(&mut self.events)
    }

    fn card_rects(b: Rect) -> [Rect; 4] {
        let pad = 20.0;
        let gap = 14.0;
        let w = (b.width - pad * 2.0 - gap) * 0.5;
        let h = 92.0;
        let y0 = b.y + 34.0;
        [
            Rect::new(b.x + pad, y0, w, h),
            Rect::new(b.x + pad + w + gap, y0, w, h),
            Rect::new(b.x + pad, y0 + h + gap, w, h),
            Rect::new(b.x + pad + w + gap, y0 + h + gap, w, h),
        ]
    }

    fn sample_rects(b: Rect) -> [Rect; 3] {
        let pad = 20.0;
        let gap = 12.0;
        let w = (b.width - pad * 2.0 - gap * 2.0) / 3.0;
        let h = 86.0;
        let y = b.y + 266.0;
        [
            Rect::new(b.x + pad, y, w, h),
            Rect::new(b.x + pad + w + gap, y, w, h),
            Rect::new(b.x + pad + (w + gap) * 2.0, y, w, h),
        ]
    }

    fn field_rects(b: Rect) -> (Rect, Rect, Rect, Rect) {
        let pad = 20.0;
        let half_w = (b.width - pad * 2.0 - 16.0) * 0.5;
        let y1 = b.y + 382.0;
        let name = Rect::new(b.x + pad, y1, half_w, 32.0);
        let ns = Rect::new(b.x + pad + half_w + 16.0, y1, half_w, 32.0);
        let y2 = y1 + 56.0;
        let parent = Rect::new(b.x + pad, y2, b.width - pad * 2.0 - 96.0, 32.0);
        let browse = Rect::new(parent.right() + 8.0, y2, 88.0, 32.0);
        (name, ns, parent, browse)
    }

    fn typing_pills(b: Rect) -> [Rect; 3] {
        let y = b.y + 498.0;
        let mut out = [Rect::ZERO; 3];
        let mut x = b.x + 20.0;
        for slot in &mut out {
            *slot = Rect::new(x, y, 88.0, 28.0);
            x += 96.0;
        }
        out
    }

    fn theme_pills(b: Rect) -> [Rect; 3] {
        let y = b.y + 498.0;
        let mut out = [Rect::ZERO; 3];
        let mut x = b.x + 360.0;
        for slot in &mut out {
            *slot = Rect::new(x, y, 100.0, 28.0);
            x += 108.0;
        }
        out
    }

    fn footer_buttons(b: Rect) -> (Rect, Rect) {
        let y = b.bottom() - 50.0;
        let create = Rect::new(b.right() - 20.0 - 186.0, y, 186.0, 34.0);
        let cancel = Rect::new(create.x - 10.0 - 86.0, y, 86.0, 34.0);
        (cancel, create)
    }

    fn active_buffer(&mut self) -> Option<&mut String> {
        match self.active_field {
            ActiveField::Name => Some(&mut self.name),
            ActiveField::ParentDir => Some(&mut self.parent_dir),
            ActiveField::Namespace => Some(&mut self.namespace),
            ActiveField::None => None,
        }
    }
}

impl NewHidlProjectWindow {
    fn paint_body(&self, ctx: &mut Paint<'_>) {
        let b = ctx.bounds;
        let t = ctx.theme;
        let c = &mut *ctx.canvas;
        let f = Font::ui();
        let fs = f.semibold();
        let hairline = t.hairline();

        c.text(
            &fs,
            "Choose a template",
            Vec2::new(b.x + 20.0, b.y + 12.0),
            12.0,
            t.muted,
        );

        // 4 visual template cards (minimum 8px icon-to-label gap, generous 16px padding)
        let cards = Self::card_rects(b);
        for (i, tpl) in ProjectTemplate::ALL.into_iter().enumerate() {
            let r = cards[i];
            let sel = self.template == tpl;
            let hov = self.hover.is_some_and(|p| r.contains(p));
            c.rounded_rect(
                r,
                8.0,
                if sel {
                    t.accent.with_alpha(0.14)
                } else if hov {
                    t.hover
                } else {
                    t.background.with_alpha(0.75)
                },
            );
            c.stroke_rect(
                r,
                8.0,
                if sel { 1.5 } else { 1.0 },
                if sel { t.accent } else { hairline },
            );
            c.text(
                &f,
                tpl.icon(),
                Vec2::new(r.x + 16.0, r.y + 16.0),
                15.0,
                if sel { t.accent } else { t.muted },
            );
            c.text(
                &fs,
                tpl.title(),
                Vec2::new(r.x + 42.0, r.y + 16.0),
                13.0,
                t.text,
            );
            let badge = tpl.badge();
            let bw = f.measure(badge, 10.5).x + 12.0;
            let br = Rect::new(r.right() - 14.0 - bw, r.y + 14.0, bw, 20.0);
            c.rounded_rect(br, 10.0, t.elevated);
            c.text(&f, badge, Vec2::new(br.x + 6.0, br.y + 3.0), 10.5, t.muted);

            let mut sy = r.y + 42.0;
            for line in tpl.summary().lines() {
                c.text(&f, line, Vec2::new(r.x + 16.0, sy), 11.5, t.muted);
                sy += f.line_height(11.5) + 3.0;
            }
        }

        // Bundled Sample Games strip (clone into parent_dir/name)
        c.text(
            &fs,
            "Or clone a bundled sample game",
            Vec2::new(b.x + 20.0, b.y + 244.0),
            12.0,
            t.muted,
        );
        let sample_cards = Self::sample_rects(b);
        for (i, tpl) in ProjectTemplate::SAMPLES.into_iter().enumerate() {
            let r = sample_cards[i];
            let sel = self.template == tpl;
            let hov = self.hover.is_some_and(|p| r.contains(p));
            c.rounded_rect(
                r,
                8.0,
                if sel {
                    t.accent.with_alpha(0.14)
                } else if hov {
                    t.hover
                } else {
                    t.background.with_alpha(0.75)
                },
            );
            c.stroke_rect(
                r,
                8.0,
                if sel { 1.5 } else { 1.0 },
                if sel { t.accent } else { hairline },
            );
            c.text(
                &f,
                tpl.icon(),
                Vec2::new(r.x + 12.0, r.y + 12.0),
                13.5,
                if sel { t.accent } else { t.info() },
            );
            c.text(
                &fs,
                tpl.title(),
                Vec2::new(r.x + 32.0, r.y + 12.0),
                12.0,
                t.text,
            );
            let mut sy = r.y + 38.0;
            for line in tpl.summary().lines() {
                c.text(&f, line, Vec2::new(r.x + 12.0, sy), 10.5, t.muted);
                sy += f.line_height(10.5) + 2.0;
            }
        }

        // Fields
        let (name_r, ns_r, parent_r, browse_r) = Self::field_rects(b);
        let draw_field = |c: &mut horizon_graphics::Canvas,
                          rect: Rect,
                          label: &str,
                          value: &str,
                          focused: bool| {
            c.text(&f, label, Vec2::new(rect.x, rect.y - 18.0), 11.5, t.muted);
            c.rounded_rect(rect, 6.0, t.background);
            c.stroke_rect(rect, 6.0, 1.0, if focused { t.accent } else { hairline });
            let vy = rect.y + (rect.height - f.line_height(12.0)) * 0.5;
            c.text(&f, value, Vec2::new(rect.x + 10.0, vy), 12.0, t.text);
        };
        draw_field(
            c,
            name_r,
            "Project Name",
            &self.name,
            self.active_field == ActiveField::Name,
        );
        draw_field(
            c,
            ns_r,
            "Root Namespace",
            &self.namespace,
            self.active_field == ActiveField::Namespace,
        );
        draw_field(
            c,
            parent_r,
            "Parent Folder",
            &self.parent_dir,
            self.active_field == ActiveField::ParentDir,
        );

        c.rounded_rect(browse_r, 6.0, t.elevated);
        c.stroke_rect(browse_r, 6.0, 1.0, hairline);
        let brw = f.measure("Browse...", 12.0).x;
        c.text(
            &f,
            "Browse...",
            Vec2::new(
                (browse_r.x + (browse_r.width - brw) * 0.5).round(),
                (browse_r.y + (browse_r.height - f.line_height(12.0)) * 0.5).round(),
            ),
            12.0,
            t.text,
        );

        // Typing Mode pills
        c.text(
            &fs,
            "Typing Mode",
            Vec2::new(b.x + 20.0, b.y + 478.0),
            11.5,
            t.muted,
        );
        let t_pills = Self::typing_pills(b);
        for (i, mode) in TypingMode::ALL.into_iter().enumerate() {
            let r = t_pills[i];
            let on = self.typing == mode;
            // Outlined when on: the one filled button of the wizard is Create.
            c.rounded_rect(r, 6.0, t.elevated);
            if on {
                c.stroke_rect(r, 6.0, 1.5, t.accent);
            }
            let lw = f.measure(mode.label(), 12.0).x;
            c.text(
                &f,
                mode.label(),
                Vec2::new(
                    (r.x + (r.width - lw) * 0.5).round(),
                    (r.y + (r.height - f.line_height(12.0)) * 0.5).round(),
                ),
                12.0,
                if on { t.accent } else { t.text },
            );
        }

        // Default Theme pills
        c.text(
            &fs,
            "Default Theme",
            Vec2::new(b.x + 360.0, b.y + 478.0),
            11.5,
            t.muted,
        );
        let th_pills = Self::theme_pills(b);
        for (i, &label) in THEMES.iter().enumerate() {
            let r = th_pills[i];
            let on = self.theme_idx == i;
            // Outlined when on: the one filled button of the wizard is Create.
            c.rounded_rect(r, 6.0, t.elevated);
            if on {
                c.stroke_rect(r, 6.0, 1.5, t.accent);
            }
            let lw = f.measure(label, 12.0).x;
            c.text(
                &f,
                label,
                Vec2::new(
                    (r.x + (r.width - lw) * 0.5).round(),
                    (r.y + (r.height - f.line_height(12.0)) * 0.5).round(),
                ),
                12.0,
                if on { t.accent } else { t.text },
            );
        }

        if let Some(err) = &self.error {
            c.text(
                &f,
                err,
                Vec2::new(b.x + 20.0, b.bottom() - 42.0),
                11.5,
                t.danger,
            );
        }

        // Footer
        let (cancel_r, create_r) = Self::footer_buttons(b);
        c.fill_rect(Rect::new(b.x, b.bottom() - 62.0, b.width, 1.0), hairline);
        c.rounded_rect(cancel_r, 6.0, t.elevated);
        c.stroke_rect(cancel_r, 6.0, 1.0, hairline);
        let cw = f.measure("Cancel", 12.0).x;
        c.text(
            &f,
            "Cancel",
            Vec2::new(
                (cancel_r.x + (cancel_r.width - cw) * 0.5).round(),
                (cancel_r.y + (cancel_r.height - f.line_height(12.0)) * 0.5).round(),
            ),
            12.0,
            t.text,
        );

        c.rounded_rect(create_r, 6.0, t.accent);
        let crw = f.measure("Create & Open Project", 12.5).x;
        c.text(
            &f,
            "Create & Open Project",
            Vec2::new(
                (create_r.x + (create_r.width - crw) * 0.5).round(),
                (create_r.y + (create_r.height - f.line_height(12.5)) * 0.5).round(),
            ),
            12.5,
            t.on_accent,
        );
    }
}

impl Widget for NewHidlProjectWindow {
    fn cursor(&self, _bounds: Rect, point: Vec2) -> Option<Cursor> {
        let bounds = self.last_bounds.get();
        if !bounds.contains(point) {
            return None;
        }
        let (name_r, ns_r, parent_r, browse_r) = Self::field_rects(bounds);
        if name_r.contains(point) || ns_r.contains(point) || parent_r.contains(point) {
            return Some(Cursor::Text);
        }
        let (cancel_r, create_r) = Self::footer_buttons(bounds);
        let clickable = cancel_r.contains(point)
            || create_r.contains(point)
            || browse_r.contains(point)
            || Self::card_rects(bounds).iter().any(|r| r.contains(point))
            || Self::sample_rects(bounds).iter().any(|r| r.contains(point))
            || Self::typing_pills(bounds).iter().any(|r| r.contains(point))
            || Self::theme_pills(bounds).iter().any(|r| r.contains(point));
        clickable.then_some(Cursor::Pointer)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        true
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.last_bounds.set(ctx.bounds);
        self.paint_body(ctx);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let b = self.last_bounds.get();
        match &event.event {
            InputEvent::Pointer(ptr) => match ptr.phase {
                Phase::Move => {
                    // Redraw when moving inside the window or when leaving it so hover fills clear
                    // without causing per-pixel redraws while idle outside the window.
                    let prev_in = self.hover.is_some_and(|p| b.contains(p));
                    let next_in = b.contains(ptr.position);
                    self.hover = Some(ptr.position);
                    if prev_in || next_in {
                        ctx.redraw();
                    }
                }
                Phase::Down if ptr.button == MouseButton::Left => {
                    let position = ptr.position;
                    if !b.contains(position) {
                        return;
                    }
                    let (cancel_r, create_r) = Self::footer_buttons(b);
                    if cancel_r.contains(position) {
                        self.events.push(WizardEvent::Close);
                    } else if create_r.contains(position) {
                        if self.name.trim().is_empty() {
                            self.error = Some("Enter a project name.".to_owned());
                        } else if self.parent_dir.trim().is_empty() {
                            self.error = Some("Choose a parent folder.".to_owned());
                        } else {
                            self.error = None;
                            self.events.push(WizardEvent::Create {
                                template: self.template,
                                name: self.name.trim().to_owned(),
                                parent_dir: PathBuf::from(self.parent_dir.trim()),
                                namespace: self.namespace.trim().to_owned(),
                                typing: self.typing,
                                theme: THEMES[self.theme_idx].to_owned(),
                            });
                        }
                    } else {
                        for (i, r) in Self::card_rects(b).into_iter().enumerate() {
                            if r.contains(position) {
                                self.template = ProjectTemplate::ALL[i];
                            }
                        }
                        for (i, r) in Self::sample_rects(b).into_iter().enumerate() {
                            if r.contains(position) {
                                let tpl = ProjectTemplate::SAMPLES[i];
                                self.template = tpl;
                                if let Some(slug) = tpl.sample_slug()
                                    && let Some(sample) = super::model::samples::find_sample(slug)
                                {
                                    self.name = sample.default_name.to_owned();
                                    self.namespace = sample.default_namespace.to_owned();
                                }
                            }
                        }
                        let (name_r, ns_r, parent_r, browse_r) = Self::field_rects(b);
                        if name_r.contains(position) {
                            self.active_field = ActiveField::Name;
                        } else if ns_r.contains(position) {
                            self.active_field = ActiveField::Namespace;
                        } else if parent_r.contains(position) {
                            self.active_field = ActiveField::ParentDir;
                        } else if browse_r.contains(position) {
                            self.events.push(WizardEvent::BrowseParent);
                        }
                        for (i, r) in Self::typing_pills(b).into_iter().enumerate() {
                            if r.contains(position) {
                                self.typing = TypingMode::ALL[i];
                            }
                        }
                        for (i, r) in Self::theme_pills(b).into_iter().enumerate() {
                            if r.contains(position) {
                                self.theme_idx = i;
                            }
                        }
                    }
                    ctx.consume();
                    ctx.redraw();
                }
                _ => {}
            },
            InputEvent::Scroll(_) if b.contains(event.mouse) => {
                ctx.consume();
            }
            InputEvent::Text(text) => {
                if let Some(buf) = self.active_buffer() {
                    buf.push_str(text);
                    ctx.consume();
                    ctx.redraw();
                }
            }
            InputEvent::Key {
                key: Key::Backspace,
                down: true,
                ..
            } => {
                if let Some(buf) = self.active_buffer() {
                    buf.pop();
                    ctx.consume();
                    ctx.redraw();
                }
            }
            _ => {}
        }
    }
}
