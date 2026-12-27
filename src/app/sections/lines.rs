//! A list of single lines, each with an icon, a name and what is said of it at the right: the outline and the Time Machine.

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase, ScrollUnit};
use horizon_syntax::SyntaxKind;
use horizon_ui::rich_text::syntax_color;
use horizon_ui::{Action, Cursor, EventCtx, Paint, Theme, Widget};

use crate::look::parts::{self, Face, Weight};
use crate::look::{Density, Look, State, Tone, height, icon, line, space, text};

/// One line of a [`LineList`].
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct Line {
    /// A Codicon by its name, in the color its kind has in the code.
    pub(in crate::app) sign: Option<(&'static str, SyntaxKind)>,
    pub(in crate::app) name: String,
    /// At the right, as it is read.
    pub(in crate::app) says: Vec<(String, Tone)>,
    pub(in crate::app) depth: usize,
}

pub(in crate::app) struct LineList {
    lines: Vec<Line>,
    /// What it says without a line.
    empty: &'static str,
    /// What the line under the pointer has a button for. Pressing it is [`Action::Custom`] with the number of the line.
    offers: Option<&'static str>,
    chosen: Option<usize>,
    pointer: Option<Vec2>,
    scroll_y: f32,
    scroll_ease: horizon_ui::motion::ScrollEase,
    /// Another line is chosen and comes into view with the next tick.
    follows: bool,
    high: f32,
}

impl LineList {
    pub(in crate::app) fn new(empty: &'static str, offers: Option<&'static str>) -> Self {
        Self {
            lines: Vec::new(),
            empty,
            offers,
            chosen: None,
            pointer: None,
            scroll_y: 0.0,
            scroll_ease: horizon_ui::motion::ScrollEase::new(),
            follows: false,
            high: Density::default().row() - line::THIN,
        }
    }

    /// How high it is with all its lines.
    pub(in crate::app) fn whole(&self) -> f32 {
        self.lines.len().max(1) as f32 * self.high + space::NEAR
    }

    fn max_scroll(&self, view: f32) -> f32 {
        (self.whole() - view).max(0.0)
    }

    pub(in crate::app) fn set_lines(&mut self, lines: Vec<Line>) {
        self.lines = lines;
        self.chosen = self.chosen.filter(|&at| at < self.lines.len());
    }

    pub(in crate::app) fn choose(&mut self, at: Option<usize>) {
        let at = at.filter(|&at| at < self.lines.len());
        self.follows |= at.is_some() && self.chosen != at;
        self.chosen = at;
    }

    pub(in crate::app) const fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    /// Chooses the line below or above.
    pub(in crate::app) fn step(&mut self, down: bool) {
        self.choose(Some(match self.chosen {
            None => 0,
            Some(at) if down => (at + 1).min(self.lines.len().saturating_sub(1)),
            Some(at) => at.saturating_sub(1),
        }));
    }

    fn at(&self, bounds: Rect, point: Vec2) -> Option<usize> {
        let at = ((point.y - bounds.y + self.scroll_y) / self.high).floor();
        (bounds.contains(point) && at >= 0.0 && (at as usize) < self.lines.len()).then_some(at as usize)
    }

    fn place(&self, bounds: Rect, at: usize) -> Rect {
        let y = (bounds.y + at as f32 * self.high - self.scroll_y).round();
        Rect::new(bounds.x + space::NEAR, y, (bounds.width - space::NEAR * 2.0).max(0.0), self.high)
    }

    /// Where the button of a line is.
    fn offer(&self, place: Rect) -> Option<Rect> {
        let wide = parts::button_width(&Font::ui(), Face::text(self.offers?), Weight::Filled);
        Some(Rect::new(place.right() - wide - line::MARK, place.center().y - height::CHIP * 0.5, wide, height::CHIP))
    }

    fn paint_line(&self, canvas: &mut Canvas, font: &Font, t: &Theme, bounds: Rect, at: usize, pointer: Option<Vec2>) {
        let line = &self.lines[at];
        let place = self.place(bounds, at);
        let is_over = pointer.is_some_and(|point| self.at(bounds, point) == Some(at));
        let is_chosen = self.chosen == Some(at);
        parts::row(canvas, t, place, is_chosen, if is_over { 1.0 } else { 0.0 });
        let ink = if is_chosen { t.chosen_ink() } else { t.ink() };
        let mut x = place.x + space::INNER + line.depth as f32 * space::STEP;
        if let Some((sign, kind)) = line.sign {
            if let Some(sign) = crate::theme::icon_char(sign) {
                let ink = if kind == SyntaxKind::Name { ink } else { syntax_color(t, kind) };
                let area = Rect::new(x, place.center().y - icon::USUAL * 0.5, icon::USUAL, icon::USUAL);
                horizon_ui::display::draw_codicon(canvas, sign, area, ink, 1.0);
            }
            x += icon::USUAL + space::INNER;
        }
        let mut room = Rect::new(x, place.y, (place.right() - space::INNER - x).max(0.0), place.height);
        if let Some(offer) = self.offer(place).filter(|_| is_over) {
            let state = State::over(pointer.is_some_and(|point| offer.contains(point)));
            parts::button(canvas, font, t, offer, Face::text(self.offers.unwrap_or_default()), Weight::Filled, state);
            room.width = (offer.x - space::INNER - x).max(0.0);
        } else {
            let wide: f32 = line.says.iter().map(|(said, _)| font.measure(said, text::SIDE).x + space::TIGHT).sum();
            // The name is worth more than what is said of it.
            if font.measure(&line.name, text::NAME).x + space::GAP + wide <= room.width {
                for (said, tone) in line.says.iter().rev() {
                    let ink = if is_chosen { t.chosen_ink() } else { t.of_tone(*tone) };
                    room.width = (parts::word_at_end(canvas, font, room, said, text::SIDE, ink) - space::TIGHT - x).max(0.0);
                }
            }
        }
        parts::word(canvas, font, room, &line.name, text::NAME, ink);
    }
}

impl Widget for LineList {
    fn theme_changed(&mut self, theme: &Theme) {
        self.high = theme.rows().list;
    }

    fn can_autoscroll_at(&self, bounds: Rect, point: Vec2) -> (bool, bool) {
        (false, bounds.contains(point) && self.max_scroll(bounds.height) > 0.0)
    }

    fn autoscroll_at(&mut self, bounds: Rect, anchor: Vec2, delta_px: Vec2) -> bool {
        if !bounds.contains(anchor) {
            return false;
        }
        self.scroll_ease.stop();
        let before = self.scroll_y;
        self.scroll_y = (before + delta_px.y).clamp(0.0, self.max_scroll(bounds.height));
        self.scroll_y != before
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        let most = self.max_scroll(ctx.bounds.height);
        if std::mem::take(&mut self.follows)
            && let Some(at) = self.chosen
        {
            let top = at as f32 * self.high;
            let lowest = (top + self.high - ctx.bounds.height).max(0.0);
            let shown = self.scroll_y.clamp(lowest.min(top), top);
            if shown != self.scroll_y {
                self.scroll_ease.stop();
                self.scroll_y = shown;
                ctx.redraw();
            }
        }
        if self.scroll_y > most {
            self.scroll_y = most;
            ctx.redraw();
        }
        if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
            self.scroll_ease.clamp(most);
            self.scroll_ease.take_needs_frame();
            let next = self.scroll_ease.step(self.scroll_y, dt, 1.0).clamp(0.0, most);
            if next != self.scroll_y {
                self.scroll_y = next;
                ctx.redraw();
            }
            if self.scroll_ease.needs_frame() || self.scroll_ease.goal.is_some() {
                ctx.request_smooth();
            }
        }
    }

    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(120.0), self.whole())
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        self.at(bounds, point).map(|_| Cursor::Pointer)
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn focusable(&self) -> bool {
        true
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let bounds = ctx.bounds;
        if self.lines.is_empty() {
            let x = bounds.x + space::EDGE + icon::ARROW + space::NEAR + line::THIN;
            let place = Rect::new(x, bounds.y, (bounds.right() - space::EDGE - x).max(0.0), self.high);
            parts::word(ctx.canvas, ctx.font, place, self.empty, text::SIDE, ctx.theme.quiet());
            return;
        }
        let first = (self.scroll_y / self.high).floor().max(0.0) as usize;
        let last = (first + (bounds.height / self.high).ceil() as usize + 1).min(self.lines.len());
        let (font, t, pointer) = (ctx.font, ctx.theme, self.pointer.filter(|_| ctx.hovered));
        ctx.canvas.clipped(bounds, |canvas| {
            for at in first..last {
                self.paint_line(canvas, font, t, bounds, at, pointer);
            }
        });
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        match &event.event {
            InputEvent::MouseMotion(point) => {
                if self.pointer != Some(*point) {
                    self.pointer = Some(*point);
                    ctx.redraw();
                }
            }
            InputEvent::Scroll(scroll) if ctx.bounds.contains(event.mouse) => {
                let most = self.max_scroll(ctx.bounds.height);
                if scroll.unit == ScrollUnit::Lines {
                    self.scroll_ease.wheel(self.scroll_y, -scroll.delta.y * 3.0 * self.high, most);
                    ctx.request_smooth();
                } else {
                    self.scroll_y = (self.scroll_y - scroll.pixels(ctx.bounds.size()).y).clamp(0.0, most);
                    self.scroll_ease.stop();
                    ctx.redraw();
                }
                ctx.consume();
            }
            InputEvent::Pointer(pointer) if pointer.phase == Phase::Down && pointer.button == MouseButton::Left => {
                let Some(at) = self.at(ctx.bounds, pointer.position) else { return };
                let offer = self.offer(self.place(ctx.bounds, at));
                if offer.is_some_and(|offer| offer.contains(pointer.position)) {
                    ctx.emit(Action::Custom(at.to_string()));
                } else {
                    self.chosen = Some(at);
                    ctx.emit(Action::Selected(at));
                }
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key { key: key @ (Key::Up | Key::Down), down: true, .. } if ctx.focused => {
                self.step(*key == Key::Down);
                ctx.consume();
                ctx.redraw();
            }
            InputEvent::Key { key: Key::Enter | Key::KeypadEnter, down: true, .. } if ctx.focused => {
                if let Some(at) = self.chosen {
                    ctx.emit(Action::Selected(at));
                    ctx.consume();
                }
            }
            _ => {}
        }
    }
}
