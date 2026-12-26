//! The field for the commit message. It is a small code editor, so the caret, selecting, Undo and several lines are those of a
//! file. It grows with its text and scrolls from [`MOST_ROWS`] rows on.

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, Modifiers, Phase};
use horizon_text::TextPosition;
use horizon_ui::editor::CodeEditor;
use horizon_ui::theme::TextRole;
use horizon_ui::{ContextMenuEntry, EventCtx, Paint, Theme, Widget};

const MOST_ROWS: usize = 10;
const PAD_X: f32 = 9.0;
const PAD_Y: f32 = 6.0;
const LEAST_HEIGHT: f32 = 32.0;

pub(super) struct MessageBox {
    code: CodeEditor,
    /// Code is written in it too, and how long a line is can be seen.
    font: Font,
    fill: Color,
    /// The text that the field and the draft of the repository both had last.
    known: String,
    /// Whether a button that was pressed in it is still down.
    pub(super) is_dragged: bool,
}

impl MessageBox {
    pub(super) fn new() -> Self {
        let mut code = CodeEditor::new("");
        code.highlight = false;
        code.check_syntax = false;
        code.line_numbers = false;
        code.scroll_past_end = false;
        code.sticky_scroll = false;
        code.set_word_wrap(true);
        code.set_minimap(false);
        code.set_ligatures(false);
        code.set_indent_guides(false);
        code.set_bracket_scope_guides(false);
        code.set_highlight_todos(false);
        code.set_gutter_interactive(false);
        // Tab goes on to the next field, a message has no indents.
        code.set_tab_moves_focus(true);
        code.document_mut().set_close_pairs(false);
        code.set_font_size(12.5);
        Self { code, font: Font::mono(), fill: Color::TRANSPARENT, known: String::new(), is_dragged: false }
    }

    pub(super) fn set_font(&mut self, font: Font) {
        self.font = font;
    }

    pub(super) fn theme_changed(&mut self, theme: &Theme) {
        self.fill = theme.field();
        self.code.background = Some(self.fill);
        self.code.set_font_size(theme.text_size(12.5, TextRole::Body));
        self.code.theme_changed(theme);
    }

    pub(super) fn scale_changed(&mut self, ui_scale: f32, display_scale: f32) {
        self.code.scale_changed(ui_scale, display_scale);
    }

    pub(super) fn prepare_measure(&mut self) -> bool {
        self.code.prepare_measure(&self.font)
    }

    pub(super) fn interpolating(&self) -> bool {
        self.code.interpolating()
    }

    fn row_height(&self) -> f32 {
        self.code.effective_line_height(&self.font)
    }

    fn rows(&self, width: f32) -> usize {
        let inner = Rect::new(0.0, 0.0, (width - PAD_X * 2.0).max(0.0), LEAST_HEIGHT);
        self.code.rows_in(inner, &self.font).max(1)
    }

    /// As high as the text needs, but no higher than `most`.
    pub(super) fn height(&self, width: f32, most: f32) -> f32 {
        let height = self.rows(width).min(MOST_ROWS) as f32 * self.row_height() + PAD_Y * 2.0;
        height.min(most).max(LEAST_HEIGHT)
    }

    fn rows_shown(&self, field: Rect) -> usize {
        let fitting = ((field.height - PAD_Y * 2.0) / self.row_height() + 0.01).floor().max(1.0) as usize;
        self.rows(field.width).min(fitting)
    }

    /// What is seen of the text, and the room the editor thinks it has. An editor scrolls until two rows are free below the text, so
    /// one that has all its rows on show gets those two on top, and has nothing to scroll.
    fn rooms(&self, field: Rect) -> (Rect, Rect) {
        let shown = self.rows_shown(field) as f32 * self.row_height();
        let top = field.y + ((field.height - shown) * 0.5).max(0.0);
        let seen = Rect::new(field.x + PAD_X, top, (field.width - PAD_X * 2.0).max(0.0), shown);
        let height = if self.scrolls(field) { shown } else { shown + self.row_height() * 2.0 };
        (seen, Rect { height, ..seen })
    }

    pub(super) fn scrolls(&self, field: Rect) -> bool {
        self.rows(field.width) > self.rows_shown(field)
    }

    /// Shows the draft of the repository. One of another repository is a new text, any other change can be undone.
    pub(super) fn show(&mut self, draft: &str, is_other: bool, can_write: bool) {
        self.code.read_only = !can_write;
        if is_other {
            self.code.set_text(draft);
            self.code.document_mut().set_close_pairs(false);
        } else if self.known != draft {
            self.code.document_mut().replace(draft);
        } else {
            return;
        }
        draft.clone_into(&mut self.known);
        self.go_to_end();
    }

    /// The text, if it was changed in the field since it was shown or asked for.
    pub(super) fn take_changed(&mut self) -> Option<&str> {
        let text = self.code.document().text();
        if text == self.known {
            return None;
        }
        self.known = text;
        Some(&self.known)
    }

    fn end(&self) -> TextPosition {
        let document = self.code.document();
        let line = document.line_count().saturating_sub(1);
        TextPosition::new(line, document.line_at(line).len())
    }

    fn go_to_end(&mut self) {
        let end = self.end();
        self.code.document_mut().move_to(end, false);
    }

    /// After an older message its beginning has the caret, after a newer one its end, so that the same key goes on.
    pub(super) fn show_recalled(&mut self, draft: &str, older: bool) {
        self.show(draft, false, true);
        if older {
            self.code.document_mut().move_to(TextPosition::new(0, 0), false);
        }
    }

    /// Whether Up or Down leaves the text here, and so walks through the messages before.
    pub(super) fn leaves_with(&self, key: Key, modifiers: Modifiers) -> bool {
        if modifiers.shift || modifiers.alt || modifiers.primary() || self.code.document().has_selection() {
            return false;
        }
        let caret = self.code.document().caret();
        match key {
            Key::Up => caret == TextPosition::new(0, 0),
            Key::Down => caret == self.end(),
            _ => false,
        }
    }

    /// Whether the field does something with this key. The rest are shortcuts of the window.
    pub(super) fn takes(key: Key, modifiers: Modifiers) -> bool {
        let edits = matches!(key, Key::Left | Key::Right | Key::Home | Key::End | Key::Backspace | Key::Delete);
        if modifiers.primary() {
            return edits || matches!(key, Key::A | Key::C | Key::V | Key::X | Key::Z | Key::Y | Key::Insert);
        }
        let moves = matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown);
        edits || (!modifiers.alt && (moves || matches!(key, Key::Enter | Key::KeypadEnter | Key::Insert)))
    }

    /// What is wrong with the length of the line that has the caret, for a first line and for the others.
    pub(super) fn too_long(&self, [subject, line]: [usize; 2]) -> Option<String> {
        let document = self.code.document();
        let at = document.caret().line;
        let most = if at == 0 { subject } else { line };
        let over = document.line_at(at).trim_end().chars().count().checked_sub(most).filter(|&over| over > 0)?;
        let characters = if over == 1 { "character" } else { "characters" };
        Some(format!("{over} {characters} over {most} in this line"))
    }

    fn with<R>(&mut self, field: Rect, ctx: &mut EventCtx, holds: bool, act: impl FnOnce(&mut CodeEditor, &mut EventCtx) -> R) -> R {
        let (_, room) = self.rooms(field);
        let (code, font) = (&mut self.code, self.font.clone());
        let focused = ctx.focused && holds;
        let act = |ctx: &mut EventCtx| {
            ctx.font = font;
            ctx.focused = focused;
            act(code, ctx)
        };
        ctx.forward(room, act).0
    }

    pub(super) fn tick(&mut self, field: Rect, ctx: &mut EventCtx, holds: bool, dt: f32) {
        self.with(field, ctx, holds, |code, ctx| code.tick(ctx, dt));
        if !self.scrolls(field) && self.code.scroll_pixels() != 0.0 {
            self.code.set_scroll_pixels(0.0);
        }
    }

    pub(super) fn event(&mut self, field: Rect, ctx: &mut EventCtx, holds: bool, event: &Event) {
        let (seen, _) = self.rooms(field);
        let mut event = event.clone();
        // A press on the edge of the field is one on the letter beside it.
        if let InputEvent::Pointer(pointer) = &mut event.event
            && pointer.phase == Phase::Down
        {
            pointer.position = pointer.position.clamp(seen.min(), (seen.max() - Vec2::ONE).max(seen.min()));
        }
        self.with(field, ctx, holds, |code, ctx| code.event(ctx, &event));
    }

    pub(super) fn menu(&self, field: Rect, point: Vec2) -> Vec<ContextMenuEntry> {
        self.code.context_menu_at(self.rooms(field).1, point)
    }

    pub(super) fn menu_action(&mut self, field: Rect, ctx: &mut EventCtx, id: &str) -> bool {
        self.with(field, ctx, true, |code, ctx| code.on_context_menu_action(id, ctx))
    }

    pub(super) fn paint(&self, field: Rect, ctx: &mut Paint<'_>, holds: bool, placeholder: &str, fraction: f32) {
        let theme = ctx.theme;
        let radius = theme.radius(8.0);
        ctx.canvas.rounded_rect(field, radius, self.fill);
        ctx.canvas.stroke_rect(field, radius, 1.0, if holds { theme.accent } else { theme.border });
        let (seen, room) = self.rooms(field);
        let focused = ctx.focused && holds;
        ctx.canvas.clipped(seen, |canvas| {
            let mut child = Paint {
                canvas,
                font: &self.font,
                theme,
                bounds: room,
                viewport: ctx.viewport,
                scale: ctx.scale,
                focused,
                hovered: ctx.hovered,
                pressed: ctx.pressed,
                enabled: ctx.enabled,
            };
            self.code.paint_between(&mut child, fraction);
        });
        if self.known.is_empty() && self.code.document().text().is_empty() {
            let px = theme.text_size(12.5, TextRole::Body);
            let text = super::widget::fit_text(ctx.font, placeholder, px, seen.width - 4.0);
            super::widget::draw_text_centered_y(ctx.canvas, ctx.font, &text, seen.x + 1.0, seen.center().y, px, theme.muted);
        }
    }
}
