//! The box for a new name, at the name itself, and every place the name is used beneath it, as it
//! will read afterwards.

use std::ops::Range;
use std::path::Path;

use glam::{Vec2, vec2};
use horizon::layout::Style;
use horizon::ui::controls::TextBox;
use horizon::ui::editor::{CodeEditor, CodeLensItem, RangeHighlight};
use horizon_core::{Origin, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, Key, MouseButton, Phase};
use horizon_tooling::{Place, PositionEncodingKind};
use horizon_ui::theme::TextRole;
use horizon_ui::{Action, Elevation, EventCtx, Paint, Widget, WidgetId, paint_elevation};

use super::HexApp;
use super::rooms::{Reference, ReferenceLines};

const WIDTH: f32 = 460.0;
const LIST_WIDTH: f32 = 640.0;
const PAD: f32 = 8.0;
const BOX_HEIGHT: f32 = 30.0;
const HINT_HEIGHT: f32 = 24.0;
/// The most of the list that is in view, and one line of it.
const LIST_ROWS: usize = 10;
const ROW_HEIGHT: f32 = 23.0;
/// Between the card and the line of the name.
const GAP: f32 = 4.0;

/// The card behind the text box and the list.
pub(super) struct RenameCard {
    hint: String,
    /// Over the name instead of beneath it, with the text box at its foot.
    above: bool,
}

impl RenameCard {
    fn hint_rect(&self, bounds: Rect) -> Rect {
        let y = if self.above {
            bounds.bottom() - PAD - BOX_HEIGHT - HINT_HEIGHT
        } else {
            bounds.y + PAD + BOX_HEIGHT
        };
        Rect::new(bounds.x + PAD, y, bounds.width - PAD * 2.0, HINT_HEIGHT)
    }
}

impl Widget for RenameCard {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn paint(&self, ctx: &mut Paint<'_>) {
        let theme = ctx.theme;
        paint_elevation(
            ctx.canvas,
            ctx.bounds,
            10.0,
            theme.elevated,
            Elevation::E3,
            theme,
        );
        let px = theme.text_size_for(ctx.font, 12.0, TextRole::Caption);
        let hint = self.hint_rect(ctx.bounds);
        let y = hint.y + (hint.height - ctx.font.line_height(px)) * 0.5;
        ctx.canvas
            .text(ctx.font, &self.hint, vec2(hint.x + 4.0, y), px, theme.muted);
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) {
        let gives_up = match &event.event {
            InputEvent::Key {
                key: Key::Escape,
                down: true,
                ..
            } => true,
            InputEvent::Pointer(p) if p.phase == Phase::Down && p.button == MouseButton::Left => {
                !ctx.bounds.contains(p.position)
            }
            InputEvent::Key {
                key: key @ (Key::Up | Key::Down),
                down: true,
                ..
            } => {
                ctx.emit(Action::Custom(
                    if *key == Key::Up { "up" } else { "down" }.to_owned(),
                ));
                ctx.consume();
                false
            }
            _ => false,
        };
        if gives_up {
            ctx.emit(Action::Custom("dismiss".to_owned()));
            ctx.consume();
        }
    }
}

/// The places of a name with the lines they are on, a line once however often it has the name.
pub(super) struct RenameList {
    rows: Vec<(String, Vec<Range<usize>>)>,
    numbers: Vec<u32>,
    files: Vec<(usize, String)>,
    places: usize,
}

impl RenameList {
    fn new(lines: ReferenceLines) -> Self {
        let mut list = Self {
            rows: Vec::new(),
            numbers: Vec::new(),
            files: Vec::new(),
            places: lines.names.len(),
        };
        let mut files = lines.files.into_iter().peekable();
        let of = lines.text.split('\n').zip(lines.numbers).zip(lines.names);
        for ((text, number), (row, start, length)) in of {
            let name = start..start + length;
            if let Some((_, title)) = files.next_if(|(at, _)| *at == row) {
                list.files.push((list.rows.len(), title));
            } else if list.numbers.last() == Some(&number)
                && let Some((_, names)) = list.rows.last_mut()
            {
                names.push(name);
                continue;
            }
            list.rows.push((text.to_owned(), vec![name]));
            list.numbers.push(number);
        }
        list
    }

    /// The lines with `name` in every place, and where it is in them.
    fn with_name(&self, name: &str) -> (String, Vec<(usize, usize)>) {
        let mut text = String::new();
        let mut names = Vec::new();
        for (row, (line, places)) in self.rows.iter().enumerate() {
            if row > 0 {
                text.push('\n');
            }
            let start = text.len();
            let mut from = 0;
            for place in places {
                text.push_str(&line[from..place.start]);
                names.push((row, text.len() - start));
                text.push_str(name);
                from = place.end;
            }
            text.push_str(&line[from..]);
        }
        (text, names)
    }

    fn hint(&self) -> String {
        let count = |count: usize, what: &str| {
            let s = if count == 1 { "" } else { "s" };
            format!("{count} {what}{s}")
        };
        let places = count(self.places, "place");
        let files = count(self.files.len(), "file");
        format!("{places} in {files} \u{b7} Enter renames \u{b7} Escape cancels")
    }

    fn height(&self) -> f32 {
        (self.rows.len() + self.files.len()).min(LIST_ROWS) as f32 * ROW_HEIGHT + PAD
    }
}

/// What is on the screen while a new name is typed.
pub(super) struct RenamePrompt {
    pub(super) card: WidgetId,
    pub(super) input: WidgetId,
    list: Option<(WidgetId, RenameList)>,
    /// The name on the screen, from which the card hangs.
    name_at: Rect,
    pub(super) previous_focus: Option<WidgetId>,
    /// The name as it is now.
    pub(super) original: String,
}

impl HexApp {
    /// Opens the box over the name `original` at `name_at`, all of it selected.
    pub(super) fn rename_open(&mut self, original: String, name_at: Rect) -> RenamePrompt {
        let previous_focus = self.ui.focused();
        let viewport = self.ui.viewport();
        // Where all of the list would fit, whether there will be one or not: the card must not jump.
        let most = PAD * 3.0 + BOX_HEIGHT + HINT_HEIGHT + LIST_ROWS as f32 * ROW_HEIGHT;
        let beneath = viewport.bottom() - name_at.bottom() - GAP;
        let card = self.ui.add(RenameCard {
            hint: "Looking for the places\u{2026}".to_owned(),
            above: beneath < most && name_at.y > beneath,
        });
        let mut input = TextBox::new(original.clone());
        input.set_max_length(512);
        input.select(0, usize::MAX);
        let input = self.ui.add_child(card, input);
        let z = self.popup_next_z();
        self.ui.set_z(card, z);
        self.ui.set_modal(card, true);
        self.ui.set_keyboard_focus(Some(input));
        let prompt = RenamePrompt {
            card,
            input,
            list: None,
            name_at,
            previous_focus,
            original,
        };
        self.rename_place(&prompt);
        prompt
    }

    /// What the card says beneath the box.
    pub(super) fn rename_set_hint(&mut self, prompt: &RenamePrompt, hint: &str) {
        if let Some(card) = self.ui.get_mut::<RenameCard>(prompt.card) {
            hint.clone_into(&mut card.hint);
        }
    }

    /// Hangs the card from the name and puts its parts where they belong.
    pub(super) fn rename_place(&mut self, prompt: &RenamePrompt) {
        let viewport = self.ui.viewport();
        let above = self
            .ui
            .get::<RenameCard>(prompt.card)
            .is_some_and(|card| card.above);
        let at = prompt.name_at;
        let list = prompt.list.as_ref().map_or(0.0, |(_, list)| list.height());
        let room = if above {
            at.y - viewport.y
        } else {
            viewport.bottom() - at.bottom()
        };
        let fixed = PAD + BOX_HEIGHT + HINT_HEIGHT;
        let height = (fixed + list + if list > 0.0 { PAD } else { 0.0 })
            .min(room - GAP * 2.0)
            .max(fixed);
        let width = if list > 0.0 { LIST_WIDTH } else { WIDTH };
        let width = width.min(viewport.width - GAP * 2.0);
        // The new name stands right beneath the old one.
        let x = (at.x - PAD - 10.0)
            .min(viewport.right() - width - GAP)
            .max(viewport.x + GAP);
        let y = if above {
            at.y - GAP - height
        } else {
            at.bottom() + GAP
        };
        self.rename_put(prompt.card, vec2(x, y), vec2(width, height));
        let foot = height - PAD - BOX_HEIGHT;
        let input = vec2(PAD, if above { foot } else { PAD });
        self.rename_put(prompt.input, input, vec2(width - PAD * 2.0, BOX_HEIGHT));
        if let Some((editor, _)) = &prompt.list {
            let top = if above { PAD } else { fixed };
            let size = vec2(width - PAD * 2.0, height - fixed - PAD);
            self.rename_put(*editor, vec2(PAD, top), size);
        }
    }

    fn rename_put(&mut self, id: WidgetId, position: Vec2, size: Vec2) {
        let there = |style: &Style| style.position == position && style.size == size;
        if self.ui.style(id).is_some_and(there) {
            return;
        }
        let style = Style {
            anchor: Origin::TopLeft,
            pivot: Some(Origin::TopLeft),
            position,
            size,
            min: size,
            max: size,
            ..Style::default()
        };
        self.ui.set_style(id, style);
    }

    /// Shows the places a server found, or that it did not say.
    pub(super) fn rename_take_places(
        &mut self,
        prompt: &mut RenamePrompt,
        places: &[Place],
        encoding: PositionEncodingKind,
        from: &Path,
    ) {
        let mut references: Vec<Reference> = places
            .iter()
            .filter(|place| place.range.start.line == place.range.end.line)
            .map(|place| Reference {
                path: place.path.clone().into(),
                line: place.range.start.line as usize,
                columns: place.range.start.character as usize..place.range.end.character as usize,
            })
            .collect();
        let hint;
        if references.is_empty() {
            hint = "Enter renames \u{b7} Escape cancels".to_owned();
        } else {
            let lines = self.rooms_reference_lines(&mut references, encoding, from);
            let list = RenameList::new(lines);
            hint = list.hint();
            let mut editor = self.rooms_text("");
            editor.set_file_path(&from.to_string_lossy());
            editor.set_word_wrap(false);
            editor.sticky_scroll = false;
            editor.line_numbers = true;
            let editor = self.ui.add_child(prompt.card, editor);
            let face = self.theme.code_font_face();
            self.ui.set_font(editor, Some(face));
            prompt.list = Some((editor, list));
            self.rename_show_name(prompt);
        }
        if let Some(card) = self.ui.get_mut::<RenameCard>(prompt.card) {
            card.hint = hint;
        }
        self.rename_place(prompt);
    }

    /// Writes the name typed so far into the list.
    pub(super) fn rename_show_name(&mut self, prompt: &RenamePrompt) {
        let Some((editor, list)) = &prompt.list else {
            return;
        };
        let typed = self.ui.get::<TextBox>(prompt.input).map(TextBox::text);
        let typed = typed.map(str::trim).filter(|typed| !typed.is_empty());
        let name = typed.unwrap_or(&prompt.original).to_owned();
        let (text, names) = list.with_name(&name);
        let color = self.theme.colors().accent.with_alpha(0.28);
        let Some(editor) = self.ui.get_mut::<CodeEditor>(*editor) else {
            return;
        };
        let scroll = editor.scroll_offset();
        editor.set_text(text);
        editor.set_diff_line_numbers(Some((Vec::new(), list.numbers.clone())));
        let highlights = names.into_iter().map(|(line, column)| RangeHighlight {
            line,
            column,
            length: name.len(),
            color,
        });
        editor.set_range_highlights(highlights.collect());
        let files = list.files.iter().map(|(line, title)| CodeLensItem {
            line: *line,
            title: title.clone(),
            above: true,
            command: String::new(),
        });
        editor.set_lenses(files.collect());
        editor.set_scroll_offset(scroll);
    }

    #[cfg(test)]
    pub(super) fn rename_list_text(&self, prompt: &RenamePrompt) -> String {
        let (editor, _) = prompt.list.as_ref().expect("the list");
        let editor = self.ui.get::<CodeEditor>(*editor);
        editor.expect("its editor").document().text()
    }

    /// Moves the list by a line, the keys stay with the name.
    pub(super) fn rename_scroll(&mut self, prompt: &RenamePrompt, down: bool) {
        let Some((editor, _)) = &prompt.list else {
            return;
        };
        if let Some(editor) = self.ui.get_mut::<CodeEditor>(*editor) {
            let by = vec2(0.0, if down { ROW_HEIGHT } else { -ROW_HEIGHT });
            let at = (editor.scroll_offset() + by).max(Vec2::ZERO);
            editor.set_scroll_offset(at.min(editor.max_scroll_offset()));
        }
    }
}
