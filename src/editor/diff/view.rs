//! The comparison on the screen: the strip with its buttons, the editors, what can be done with each change, and the rows that
//! stand for lines that are folded away.

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_text::TextPosition;
use horizon_ui::Theme;
use horizon_ui::editor::CodeEditor;
use horizon_ui::widget::{Cursor, EventCtx, Paint, Widget};
use horizon_ui::{Elevation, paint_elevation};

use super::{ChangeAction, DiffMode, DiffViewAction, HIDDEN, LABEL_PX, LEVEL, SideBySideDiff};

const STRIP_H: f32 = 38.0;
const HEADER_H: f32 = 22.0;
/// The solid bar at the left edge of a changed line.
const EDGE_BAR: f32 = 3.0;
/// The buttons of a change, and what is around them.
const ACTION: f32 = 20.0;
const LANE_PAD: f32 = 3.0;
/// How far the lines of an empty row are apart.
const HATCH: f32 = 8.0;

/// A button of the strip.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    SideBySide,
    Unified,
    Meaning,
    IgnoreSpace,
    HideUnchanged,
    Previous,
    Next,
    Save,
}

impl Button {
    const ALL: [Self; 8] = [
        Self::SideBySide,
        Self::Unified,
        Self::Meaning,
        Self::IgnoreSpace,
        Self::HideUnchanged,
        Self::Previous,
        Self::Next,
        Self::Save,
    ];

    const fn icon(self) -> Option<&'static str> {
        match self {
            Self::IgnoreSpace => Some("whitespace"),
            Self::HideUnchanged => Some("fold"),
            Self::Previous => Some("arrow_up"),
            Self::Next => Some("arrow_down"),
            _ => None,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::SideBySide => "Side-by-Side",
            Self::Unified => "Unified",
            Self::Meaning => "Meaning",
            Self::IgnoreSpace => "Ignore Whitespace at Line Ends",
            Self::HideUnchanged => "Collapse Unchanged Lines",
            Self::Previous => "Previous Change",
            Self::Next => "Next Change",
            Self::Save => "Save",
        }
    }
}

impl ChangeAction {
    const fn icon(self) -> &'static str {
        match self {
            Self::Stage => "add",
            Self::Unstage => "remove",
            Self::Revert => "discard",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Stage => "Stage Change",
            Self::Unstage => "Unstage Change",
            Self::Revert => "Revert Change",
        }
    }
}

/// Where everything is.
pub(super) struct Places {
    strip: Rect,
    /// The frame around the two or three views to choose from.
    track: Rect,
    headers: [Rect; 2],
    left: Rect,
    right: Rect,
    unified: Rect,
    /// Where the buttons of the changes are, between the sides or beside the one text.
    lane: Rect,
}

impl Places {
    fn of(bounds: Rect, actions: usize, mode: DiffMode) -> Self {
        let strip = Rect::new(bounds.x, bounds.y, bounds.width, STRIP_H);
        let lane_w = if actions == 0 { 1.0 } else { actions as f32 * ACTION + 2.0 * LANE_PAD };
        let body = Rect::new(bounds.x, strip.bottom(), bounds.width, (bounds.height - STRIP_H).max(0.0));
        let half = ((body.width - lane_w) * 0.5).max(0.0).floor();
        let right_x = body.x + half + lane_w;
        let right_w = (body.right() - right_x).max(0.0);
        let text_y = body.y + HEADER_H;
        let text_h = (body.height - HEADER_H).max(0.0);
        let lane = match mode {
            DiffMode::SideBySide => Rect::new(body.x + half, text_y, lane_w, text_h),
            DiffMode::Unified if actions == 0 => Rect::new(body.right(), body.y, 0.0, body.height),
            DiffMode::Unified => Rect::new(body.right() - lane_w, body.y, lane_w, body.height),
        };
        Self {
            strip,
            track: Rect::new(bounds.x + 10.0, bounds.y + 4.0, 174.0, 30.0),
            headers: [Rect::new(body.x, body.y, half, HEADER_H), Rect::new(right_x, body.y, right_w, HEADER_H)],
            left: Rect::new(body.x, text_y, half, text_h),
            right: Rect::new(right_x, text_y, right_w, text_h),
            unified: Rect::new(body.x, body.y, (body.width - lane.width).max(0.0), body.height),
            lane,
        }
    }

    fn body(&self) -> Rect {
        let bottom = self.right.bottom().max(self.unified.bottom());
        Rect::new(self.strip.x, self.strip.bottom(), self.strip.width, (bottom - self.strip.bottom()).max(0.0))
    }

    pub(super) fn button(&self, button: Button) -> Rect {
        let side = 28.0;
        let y = self.strip.y + (STRIP_H - side) * 0.5;
        let from_right = |right: f32, width: f32| Rect::new(self.strip.right() - right - width, y, width, side);
        let in_track = |x: f32, width: f32| Rect::new(self.track.x + x, self.track.y + 3.0, width, 24.0);
        match button {
            Button::SideBySide => in_track(3.0, 96.0),
            Button::Unified => in_track(101.0, 70.0),
            Button::Meaning => in_track(self.track.width + 8.0, 74.0),
            Button::Next => from_right(10.0, side),
            Button::Previous => from_right(42.0, side),
            Button::HideUnchanged => from_right(82.0, side),
            Button::IgnoreSpace => from_right(114.0, side),
            Button::Save => from_right(154.0, 58.0),
        }
    }
}

fn icon(canvas: &mut Canvas, name: &str, place: Rect, px: f32, ink: Color) {
    let Some(glyph) = crate::theme::Theme::codicon(name) else { return };
    let mut buffer = [0; 4];
    let glyph: &str = glyph.encode_utf8(&mut buffer);
    let icons = Font::icons();
    let size = Vec2::new(icons.measure(glyph, px).x, icons.line_height(px));
    let at = Vec2::new(place.x + (place.width - size.x) * 0.5, place.y + (place.height - size.y) * 0.5);
    canvas.text(&icons, glyph, at.round(), px, ink);
}

fn centered(canvas: &mut Canvas, font: &Font, text: &str, place: Rect, ink: Color) {
    let size = Vec2::new(font.measure(text, LABEL_PX).x, font.line_height(LABEL_PX));
    let at = Vec2::new(place.x + (place.width - size.x) * 0.5, place.y + (place.height - size.y) * 0.5);
    canvas.text(font, text, at.round(), LABEL_PX, ink);
}

/// Diagonal lines, which say that this side has nothing here. They are fast to the text and not to the window.
fn hatch(canvas: &mut Canvas, place: Rect, view: Rect, ink: Color) {
    let Some(shown) = place.intersection(view) else { return };
    if shown.width <= 0.0 || shown.height <= 0.0 {
        return;
    }
    canvas.clipped(shown, |canvas| {
        // Every line goes up to the right. Its foot is at the bottom of what is shown.
        let bottom = shown.bottom();
        let offset = (bottom - place.y).rem_euclid(HATCH);
        let mut x = shown.x - shown.height - offset;
        while x < shown.right() {
            canvas.line(Vec2::new(x, bottom), Vec2::new(x + shown.height, shown.y), 1.0, ink);
            x += HATCH;
        }
    });
}

impl SideBySideDiff {
    pub(super) fn places(&self, bounds: Rect) -> Places {
        Places::of(bounds, self.change_actions().count(), self.mode())
    }

    fn has_button(&self, button: Button) -> bool {
        match button {
            Button::Meaning => !self.meaning.changes.is_empty(),
            Button::Save => self.is_right_dirty(),
            _ => true,
        }
    }

    fn button_at(&self, places: &Places, point: Vec2) -> Option<Button> {
        let over = |button: &Button| places.button(*button).contains(point) && self.has_button(*button);
        Button::ALL.into_iter().find(over)
    }

    fn press(&mut self, button: Button) {
        match button {
            Button::SideBySide => self.set_mode(DiffMode::SideBySide),
            Button::Unified => self.set_mode(DiffMode::Unified),
            Button::Meaning => drop(self.toggle_meaning()),
            Button::IgnoreSpace => drop(self.toggle_ignore_space()),
            Button::HideUnchanged => drop(self.toggle_hide_unchanged()),
            Button::Previous => drop(self.prev_hunk()),
            Button::Next => drop(self.next_hunk()),
            Button::Save => self.actions.push(DiffViewAction::SaveWorkingCopy),
        }
    }

    /// The changes that are in view, each with the rows it takes, across the editors.
    fn changes_shown(&self, places: &Places) -> Vec<(usize, Rect)> {
        let unified = self.unified.as_ref().filter(|_| self.look.unified);
        let (editor, view) = match unified {
            Some(_) => (&self.unified_editor, places.unified),
            None => (&self.right_editor, places.right),
        };
        let Some(row) = editor.row_height() else { return Vec::new() };
        let hunks = &self.compared.hunks;
        // The first line of each change and the one after it, in that editor.
        let span = |at: usize| match unified {
            Some(text) => (text.changes[at], text.changes[at] + hunks[at].old_count + hunks[at].new_count),
            None => (hunks[at].new_start, hunks[at].new_start + hunks[at].new_count),
        };
        let first = editor.first_visible_line();
        let last = first + editor.visible_line_count();
        let (mut from, mut to) = (0, hunks.len());
        while from < to {
            let middle = (from + to) / 2;
            if span(middle).1 < first { from = middle + 1 } else { to = middle }
        }
        let shown = (from..hunks.len()).take_while(|&at| span(at).0 <= last + 1).filter_map(|at| {
            let hunk = hunks[at];
            let (top, rows) = match unified {
                Some(_) => (editor.line_top(span(at).0)?, hunk.old_count + hunk.new_count),
                // The side that has lines knows where it begins.
                None if hunk.new_count > 0 => (editor.line_top(hunk.new_start)?, hunk.old_count.max(hunk.new_count)),
                None => (self.left_editor.line_top(hunk.old_start)?, hunk.old_count),
            };
            let place = Rect::new(view.x, top, view.width, rows as f32 * row);
            (place.bottom() > view.y && place.y < view.bottom()).then_some((at, place))
        });
        shown.collect()
    }

    /// The buttons of the changes in view: which change, what the button does, and where it is.
    pub(super) fn action_buttons(&self, places: &Places) -> Vec<(usize, ChangeAction, Rect)> {
        let lane = places.lane;
        let mut buttons = Vec::new();
        for (at, rows) in self.changes_shown(places) {
            // They stay in view for as long as there are rows of the change.
            let height = self.right_editor.row_height().unwrap_or(ACTION).max(ACTION);
            let y = rows.y.max(lane.y).min((rows.bottom() - height).max(rows.y));
            let y = y + (height - ACTION) * 0.5;
            for (nth, action) in self.change_actions().enumerate() {
                let x = lane.x + LANE_PAD + nth as f32 * ACTION;
                buttons.push((at, action, Rect::new(x, y.round(), ACTION, ACTION)));
            }
        }
        buttons
    }

    fn action_at(&self, places: &Places, point: Vec2) -> Option<(usize, ChangeAction)> {
        if self.showing_meaning() || !places.lane.contains(point) {
            return None;
        }
        let mut buttons = self.action_buttons(places).into_iter();
        buttons.find(|(_, _, place)| place.contains(point)).map(|(at, action, _)| (at, action))
    }

    /// The editors on screen, each with its place and its number: left, right, unified.
    pub(super) fn panes(&self, places: &Places) -> Vec<(usize, Rect, &CodeEditor)> {
        match self.mode() {
            DiffMode::Unified => vec![(2, places.unified, &self.unified_editor)],
            DiffMode::SideBySide => vec![(0, places.left, &self.left_editor), (1, places.right, &self.right_editor)],
        }
    }

    /// The rows that stand for folded lines, over the whole width of an editor.
    pub(super) fn hidden_rows(&self, pane: usize, view: Rect, editor: &CodeEditor) -> Vec<(usize, Rect)> {
        let shown = editor.blank_rows_shown(HIDDEN).into_iter();
        let rows = shown.filter_map(|(blank, place)| {
            let at = self.hidden.iter().position(|same| self.header(same)[pane] == blank.line)?;
            Some((at, Rect::new(view.x, place.y, view.width, place.height)))
        });
        rows.collect()
    }

    fn hidden_at(&self, places: &Places, point: Vec2) -> Option<usize> {
        if self.hidden.is_empty() || self.showing_meaning() {
            return None;
        }
        let over = self.panes(places).into_iter().find(|(_, view, _)| view.contains(point));
        let (pane, view, editor) = over?;
        self.hidden_rows(pane, view, editor).into_iter().find(|(_, place)| place.contains(point)).map(|(at, _)| at)
    }

    /// A right click at `point`. The caret goes there, unless it is on what is selected, and a change there is the one that the
    /// commands of the menu mean. `None` where there is no text.
    pub(crate) fn right_click(&mut self, bounds: Rect, point: Vec2) -> Option<()> {
        if self.showing_meaning() {
            return None;
        }
        let places = self.places(bounds);
        let shown = self.changes_shown(&places);
        let over = shown.iter().find(|(_, rows)| (rows.y..rows.bottom()).contains(&point.y)).map(|(at, _)| *at);
        let pane = self.panes(&places).into_iter().find(|(_, view, _)| view.contains(point)).map(|(pane, _, _)| pane);
        if let Some(pane) = pane {
            self.focus_right = pane != 0;
            let editor = self.focused_editor_mut();
            let at = editor.text_position_at(point);
            let document = editor.document_mut();
            let is_on = |at: &TextPosition| (document.selection_start()..=document.selection_end()).contains(at);
            if let Some(at) = at.filter(|at| !document.has_selection() || !is_on(at)) {
                let at = document.clamp(at);
                document.move_to(at, false);
            }
        } else if !places.lane.contains(point) {
            return None;
        }
        self.follow_caret();
        if let Some(at) = over {
            self.choose(at);
        }
        Some(())
    }

    fn paint_strip(&self, ctx: &mut Paint<'_>, places: &Places) {
        let theme = ctx.theme;
        let (font, semi) = (Font::ui(), Font::ui().semibold());
        let over = if ctx.hovered { self.button_at(places, self.pointer) } else { None };
        ctx.canvas.fill_rect(places.strip, theme.elevated);
        ctx.canvas.fill_rect(Rect::new(places.strip.x, places.strip.bottom() - 1.0, places.strip.width, 1.0), theme.border);
        ctx.canvas.rounded_rect(places.track, 7.0, theme.sunken());
        ctx.canvas.stroke_rect(places.track, 7.0, 1.0, theme.hairline());

        let meaning = self.showing_meaning();
        for button in Button::ALL.into_iter().filter(|button| self.has_button(*button)) {
            let place = places.button(button);
            let on = match button {
                Button::SideBySide => !meaning && !self.look.unified,
                Button::Unified => !meaning && self.look.unified,
                Button::Meaning => meaning,
                Button::IgnoreSpace => self.look.ignore_space,
                Button::HideUnchanged => self.look.hide_unchanged,
                Button::Save => true,
                Button::Previous | Button::Next => false,
            };
            let lit = over == Some(button);
            if let Some(name) = button.icon() {
                let (fill, edge, ink) = if on {
                    (theme.accent_tint(), theme.accent.with_alpha(0.45), theme.accent_text())
                } else {
                    (theme.sunken(), theme.hairline_strong(), theme.text)
                };
                ctx.canvas.rounded_rect(place, 6.0, fill);
                ctx.canvas.stroke_rect(place, 6.0, 1.0, edge);
                icon(ctx.canvas, name, place, 14.0, ink);
            } else if button == Button::Save {
                ctx.canvas.rounded_rect(place, 6.0, theme.accent_tint());
                ctx.canvas.stroke_rect(place, 6.0, 1.0, theme.accent.with_alpha(0.45));
                centered(ctx.canvas, &semi, button.label(), place, theme.accent_text());
            } else {
                if on {
                    paint_elevation(ctx.canvas, place, 5.0, theme.raised(), Elevation::E1, theme);
                }
                let ink = if on || lit { theme.text } else { theme.muted };
                centered(ctx.canvas, if on { &semi } else { &font }, button.label(), place, ink);
            }
            if lit && button.icon().is_some() {
                ctx.canvas.rounded_rect(place, 6.0, theme.text.with_alpha(0.07));
            }
        }

        let summary = self.summary();
        let before = if self.has_button(Button::Meaning) { places.button(Button::Meaning) } else { places.track };
        let after = if self.is_right_dirty() { Button::Save } else { Button::IgnoreSpace };
        let x = before.right() + 12.0;
        if x + font.measure(&summary, LABEL_PX).x < places.button(after).x - 8.0 {
            let y = places.strip.y + (STRIP_H - font.line_height(LABEL_PX)) * 0.5;
            ctx.canvas.text(&font, &summary, Vec2::new(x, y.round()), LABEL_PX, theme.muted);
        }
    }

    fn paint_headers(&self, ctx: &mut Paint<'_>, places: &Places) {
        let labels = [(self.kind.left_label(), !self.focus_right), (self.kind.right_label(), self.focus_right)];
        for (place, (label, active)) in places.headers.into_iter().zip(labels) {
            let active = active && ctx.focused;
            ctx.canvas.fill_rect(place, ctx.theme.surface);
            let edge = if active { ctx.theme.accent } else { ctx.theme.border };
            ctx.canvas.fill_rect(Rect::new(place.x, place.bottom() - 1.0, place.width, 1.0), edge);
            let font = if active { Font::ui().semibold() } else { Font::ui() };
            let y = (place.y + (place.height - font.line_height(LABEL_PX)) * 0.5).round();
            let ink = if active { ctx.theme.text } else { ctx.theme.muted };
            ctx.canvas.text(&font, label, Vec2::new(place.x + 10.0, y), LABEL_PX, ink);
        }
        // The headers go on over the buttons of the changes.
        let between = Rect::new(places.headers[0].right(), places.headers[0].y, places.lane.width, HEADER_H);
        ctx.canvas.fill_rect(between, ctx.theme.surface);
        ctx.canvas.fill_rect(Rect::new(between.x, between.bottom() - 1.0, between.width, 1.0), ctx.theme.border);
    }

    fn paint_editor(&self, ctx: &mut Paint<'_>, pane: usize, view: Rect, editor: &CodeEditor, fraction: f32) {
        let focused = ctx.focused && (pane == 2 || (pane == 1) == self.focus_right);
        ctx.canvas.clipped(view, |canvas| {
            let mut child = Paint {
                canvas,
                font: ctx.font,
                theme: ctx.theme,
                bounds: view,
                viewport: ctx.viewport,
                scale: ctx.scale,
                focused,
                hovered: ctx.hovered,
                pressed: ctx.pressed,
                enabled: ctx.enabled,
            };
            editor.paint_between(&mut child, fraction);
        });
    }

    /// What lies over an editor: the bars of the changes, the rows without a line, and the rows that stand for folded lines.
    fn paint_rows(&self, ctx: &mut Paint<'_>, pane: usize, view: Rect, editor: &CodeEditor, changes: &[(usize, Rect)]) {
        let theme = ctx.theme;
        let row = editor.row_height().unwrap_or(1.0);
        let blank = theme.border.with_alpha(0.55);
        let over = ctx.hovered.then_some(self.pointer);
        ctx.canvas.clipped(view, |canvas| {
            for (_, place) in editor.blank_rows_shown(LEVEL) {
                hatch(canvas, Rect::new(view.x, place.y, view.width, place.height), view, blank);
            }
            for &(at, rows) in changes {
                let hunk = self.compared.hunks[at];
                let (old, new) = (hunk.old_count as f32 * row, hunk.new_count as f32 * row);
                let bars = match pane {
                    0 => [(0.0, old, theme.danger), (0.0, 0.0, theme.danger)],
                    1 => [(0.0, new, theme.success), (0.0, 0.0, theme.success)],
                    _ => [(0.0, old, theme.danger), (old, new, theme.success)],
                };
                for (from, height, color) in bars {
                    canvas.fill_rect(Rect::new(view.x, rows.y + from, EDGE_BAR, height), color);
                }
            }
            for (at, place) in self.hidden_rows(pane, view, editor) {
                let lit = over.is_some_and(|point| place.contains(point));
                let ink = if lit { theme.text } else { theme.muted };
                canvas.fill_rect(place, if lit { theme.raised() } else { theme.sunken() });
                for y in [place.y, place.bottom() - 1.0] {
                    canvas.fill_rect(Rect::new(place.x, y, place.width, 1.0), theme.hairline());
                }
                let lines = self.hidden[at].lines;
                let text = format!("{lines} unchanged lines");
                let font = Font::ui();
                icon(canvas, "unfold", Rect::new(place.x + 8.0, place.y, 16.0, place.height), 13.0, ink);
                let y = place.y + (place.height - font.line_height(LABEL_PX)) * 0.5;
                canvas.text(&font, &text, Vec2::new(place.x + 32.0, y.round()), LABEL_PX, ink);
            }
        });
    }

    fn paint_lane(&self, ctx: &mut Paint<'_>, places: &Places) {
        let (lane, theme) = (places.lane, ctx.theme);
        if lane.width <= 1.0 {
            ctx.canvas.fill_rect(lane, theme.border);
            return;
        }
        ctx.canvas.fill_rect(lane, theme.surface);
        for x in [lane.x, lane.right() - 1.0] {
            ctx.canvas.fill_rect(Rect::new(x, lane.y, 1.0, lane.height), theme.border);
        }
        let over = ctx.hovered.then_some(self.pointer).filter(|point| lane.contains(*point));
        let buttons = self.action_buttons(places);
        ctx.canvas.clipped(lane, |canvas| {
            for (at, action, place) in buttons {
                let lit = over.is_some_and(|point| place.contains(point));
                if lit {
                    canvas.rounded_rect(place, 4.0, theme.text.with_alpha(0.10));
                }
                let ink = if lit || at == self.current { theme.text } else { theme.muted };
                icon(canvas, action.icon(), place, 14.0, ink);
            }
        });
    }

    fn route_to_pane(&mut self, ctx: &mut EventCtx, event: &Event, right: bool, places: &Places) {
        let focused = ctx.focused && self.focus_right == right;
        let (view, editor) = if right {
            (places.right, &mut self.right_editor)
        } else {
            (places.left, &mut self.left_editor)
        };
        ctx.forward(view, |child| {
            child.focused = focused;
            editor.event(child, event);
        });
        self.settle();
        ctx.redraw();
    }
}

impl Widget for SideBySideDiff {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        Vec2::new(available.x.max(320.0), available.y.max(160.0))
    }

    fn theme_changed(&mut self, theme: &Theme) {
        for editor in [&mut self.left_editor, &mut self.right_editor, &mut self.unified_editor] {
            editor.theme_changed(theme);
        }
        self.take_colors(theme);
    }

    fn scale_changed(&mut self, ui_scale: f32, display_scale: f32) {
        for editor in [&mut self.left_editor, &mut self.right_editor, &mut self.unified_editor] {
            editor.scale_changed(ui_scale, display_scale);
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn accepts_text(&self) -> bool {
        !self.showing_meaning() && self.focused_editor().accepts_text()
    }

    fn wants_tab(&self) -> bool {
        !self.showing_meaning() && self.focused_editor().wants_tab()
    }

    fn accepts_scroll(&self) -> bool {
        true
    }

    fn prepare_measure(&mut self, font: &Font) -> bool {
        if self.look.unified {
            return self.unified_editor.prepare_measure(font);
        }
        let left = self.left_editor.prepare_measure(font);
        self.right_editor.prepare_measure(font) || left
    }

    fn interpolating(&self) -> bool {
        if self.look.unified {
            return self.unified_editor.interpolating();
        }
        self.left_editor.interpolating() || self.right_editor.interpolating()
    }

    fn cursor(&self, bounds: Rect, point: Vec2) -> Option<Cursor> {
        let places = self.places(bounds);
        if self.button_at(&places, point).is_some()
            || self.action_at(&places, point).is_some()
            || self.hidden_at(&places, point).is_some()
        {
            return Some(Cursor::Pointer);
        }
        if self.showing_meaning() {
            return None;
        }
        let over = self.panes(&places).into_iter().find(|(_, view, _)| view.contains(point));
        over.and_then(|(_, view, editor)| editor.cursor(view, point))
    }

    fn tooltip_at(&self, bounds: Rect, point: Vec2) -> Option<String> {
        let places = self.places(bounds);
        if let Some(button) = self.button_at(&places, point) {
            return button.icon().map(|_| button.label().to_owned());
        }
        if self.showing_meaning() {
            let y = point.y - places.body().y;
            return (y >= 0.0).then(|| self.meaning.tooltip_at(y)).flatten();
        }
        if let Some((_, action)) = self.action_at(&places, point) {
            return Some(action.label().to_owned());
        }
        self.hidden_at(&places, point).map(|_| "Show Unchanged Lines".to_owned())
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        self.paint_between(ctx, 1.0);
    }

    fn paint_between(&self, ctx: &mut Paint<'_>, fraction: f32) {
        let places = self.places(ctx.bounds);
        self.paint_strip(ctx, &places);
        if self.showing_meaning() {
            self.meaning.paint(ctx, places.body());
            return;
        }
        let panes = self.panes(&places);
        for &(pane, view, editor) in &panes {
            self.paint_editor(ctx, pane, view, editor, fraction);
        }
        // Where the rows are is known once the editors are painted.
        let changes = self.changes_shown(&places);
        for (pane, view, editor) in panes {
            self.paint_rows(ctx, pane, view, editor, &changes);
        }
        self.paint_lane(ctx, &places);
        if !self.look.unified {
            self.paint_headers(ctx, &places);
        }
    }

    fn tick(&mut self, ctx: &mut EventCtx, dt: f32) {
        if self.showing_meaning() {
            return;
        }
        let places = self.places(ctx.bounds);
        let (focused, right) = (ctx.focused, self.focus_right);
        if self.look.unified {
            ctx.forward(places.unified, |child| {
                child.focused = focused;
                self.unified_editor.tick(child, dt);
            });
        } else {
            ctx.forward(places.left, |child| {
                child.focused = focused && !right;
                self.left_editor.tick(child, dt);
            });
            ctx.forward(places.right, |child| {
                child.focused = focused && right;
                self.right_editor.tick(child, dt);
            });
        }
        self.settle();
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let places = self.places(ctx.bounds);
        if let InputEvent::MouseMotion(point) = &event.event {
            let buttons = Rect::new(places.lane.x, places.strip.y, places.lane.width, places.lane.bottom() - places.strip.y);
            let near = |point: Vec2| places.strip.contains(point) || buttons.contains(point);
            if near(*point) || near(self.pointer) || !self.hidden.is_empty() {
                ctx.redraw();
            }
            self.pointer = *point;
        }
        if let InputEvent::Pointer(pointer) = &event.event
            && pointer.button == MouseButton::Left
            && pointer.phase == Phase::Down
        {
            let point = pointer.position;
            let pressed = if let Some(button) = self.button_at(&places, point) {
                self.press(button);
                true
            } else if let Some((at, action)) = self.action_at(&places, point) {
                self.act(action, at)
            } else if let Some(at) = self.hidden_at(&places, point) {
                self.open_hidden(at);
                true
            } else {
                false
            };
            if pressed {
                ctx.consume();
                ctx.redraw();
                return;
            }
        }

        if let InputEvent::Key { key, down: true, .. } = &event.event {
            let did = match key {
                Key::F5 if event.modifiers.alt => {
                    self.press(if event.modifiers.shift { Button::Previous } else { Button::Next });
                    true
                }
                Key::F4 => self.toggle_meaning(),
                _ => false,
            };
            if did {
                ctx.consume();
                ctx.redraw();
                return;
            }
        }
        if self.showing_meaning() {
            if let InputEvent::Scroll(scroll) = &event.event {
                let body = places.body();
                self.meaning.scroll_by(scroll.pixels(body.size()).y, body.height);
                ctx.consume();
                ctx.redraw();
            }
            return;
        }

        // Every editor hears of the focus, so that each can drop its caret, popups and drags.
        if matches!(event.event, InputEvent::Focus(_)) {
            let focused = ctx.focused;
            for (view, editor) in [
                (places.left, &mut self.left_editor),
                (places.right, &mut self.right_editor),
                (places.unified, &mut self.unified_editor),
            ] {
                ctx.forward(view, |child| {
                    child.focused = focused;
                    editor.event(child, event);
                });
            }
            self.drag_pane = None;
            ctx.redraw();
            return;
        }

        if self.look.unified {
            let focused = ctx.focused;
            ctx.forward(places.unified, |child| {
                child.focused = focused;
                self.unified_editor.event(child, event);
            });
            self.settle();
            ctx.redraw();
            return;
        }

        if let InputEvent::Pointer(pointer) = &event.event
            // A middle press starts autoscroll, not a drag: the pane never sees its release.
            && pointer.phase == Phase::Down
            && pointer.button != MouseButton::Middle
        {
            if places.left.contains(pointer.position) {
                self.focus_right = false;
                self.drag_pane = Some(false);
            } else if places.right.contains(pointer.position) {
                self.focus_right = true;
                self.drag_pane = Some(true);
            }
        }

        // A drag that started in one pane keeps going to it, even once the pointer leaves it.
        let to_right = |point: Vec2| self.drag_pane.unwrap_or_else(|| point.x >= places.right.x);
        let right = match &event.event {
            InputEvent::Pointer(pointer) => to_right(pointer.position),
            InputEvent::MouseMotion(point) => to_right(*point),
            InputEvent::Scroll(_) => event.mouse.x >= places.right.x,
            _ => self.focus_right,
        };
        self.route_to_pane(ctx, event, right, &places);
        if let InputEvent::Pointer(pointer) = &event.event
            && matches!(pointer.phase, Phase::Up | Phase::Cancel)
        {
            self.drag_pane = None;
        }
    }
}
