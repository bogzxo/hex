//! What was said and done in a chat, from its beginning to the question or the dots at its end.
//!
//! A message is broken into lines once, and again only when it, the width or a font has changed. So a long chat costs as much to
//! draw as the part of it that is in sight.

use std::borrow::Cow;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Canvas, Font};
use horizon_syntax::{Highlighter, SyntaxSpan};
use horizon_ui::look::{Icon, State, control, corner, files, height, icon, line, parts, space, text};
use horizon_ui::theme::Elevation;
use horizon_ui::{Paint, Theme};

use super::steps::{self, StepPaint, StepRow};
use super::{AgenticView, COLUMN, Hit, LINE, MenuTarget, ViewMessage, ask, behind, wrap};
use crate::agentic::markdown::{InlineSpan, MdBlock, parse_markdown};
use crate::agentic::mentions::{self, Mention};
use crate::agentic::model::Role;
use crate::agentic::steps::Step;

/// How much of the column a message of the person takes at most.
const OWN_SHARE: f32 = 0.78;
const CODE_LINE: f32 = height::BADGE;

struct Fonts {
    ui: Font,
    bold: Font,
    mono: Font,
}

/// What the lines of a message depend on, but for the message itself.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    wide: u32,
    fonts: [usize; 2],
    is_turned: bool,
    /// How many messages the row stands for. Files that are read one after the other are one row, that of the first, and the
    /// others have 0.
    together: usize,
}

/// A message in lines, and what it was made from.
pub(super) struct Laid {
    key: Key,
    message: ViewMessage,
    entry: Entry,
    /// The fonts of `key`, which are told apart by a number that is only theirs while they live.
    _fonts: [Font; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Usual,
    Bold,
    Italic,
    Code,
}

/// Some words of a line that look the same.
struct Piece {
    text: String,
    x: f32,
    look: Look,
}

type Rows = Vec<Vec<Piece>>;

/// A part of an answer.
enum Block {
    Words { rows: Rows, px: f32, indent: f32, mark: String, is_quote: bool, is_title: bool },
    Code { language: String, lines: Vec<(String, Vec<SyntaxSpan>)> },
    Table { head: Vec<String>, rows: Vec<Vec<String>> },
    Rule,
}

impl Block {
    /// With the room below it, which is smaller between the entries of a list.
    fn high(&self, next: Option<&Self>) -> f32 {
        let is_entry = |block: &Self| matches!(block, Self::Words { mark, .. } if !mark.is_empty());
        match self {
            Self::Words { rows, .. } => rows.len() as f32 * LINE + if is_entry(self) && next.is_some_and(is_entry) { space::TIGHT } else { space::GAP },
            Self::Code { lines, .. } => Self::code_high(lines.len()) + space::GAP,
            Self::Table { rows, .. } => (rows.len() + 1) as f32 * height::BUTTON + space::GAP,
            Self::Rule => space::EDGE + space::GAP,
        }
    }

    fn code_high(lines: usize) -> f32 {
        height::BUTTON + lines as f32 * CODE_LINE + space::INNER
    }
}

enum Entry {
    /// What the person said, and above it what that names, each in its place on the column. Over all of it may be said who said it.
    Own { rows: Rows, wide: f32, named: Vec<(Mention, Rect)>, above: String },
    Error(Vec<String>),
    Notice(Vec<String>),
    /// A call of a tool, of Hex or of the program itself.
    Step(StepRow),
    /// An agent that was started here.
    Agent(StepRow, u64),
    /// It is in the row above.
    Within,
    Answer(Vec<Block>),
}

impl Entry {
    fn high(&self) -> f32 {
        match self {
            Self::Own { rows, named, above, .. } => above_high(above) + named_high(named) + rows.len() as f32 * LINE + space::GAP * 2.0,
            Self::Error(lines) => lines.len() as f32 * LINE + space::GAP * 3.0 + height::BUTTON,
            Self::Notice(lines) => lines.len() as f32 * LINE,
            Self::Step(row) | Self::Agent(row, _) => row.h,
            Self::Within => 0.0,
            // The last part needs no room below it.
            Self::Answer(blocks) => (blocks.iter().enumerate().map(|(at, block)| block.high(blocks.get(at + 1))).sum::<f32>() - space::GAP).max(LINE),
        }
    }

    /// The room between this and the next. Steps stand close together.
    fn gap_to(&self, next: Option<&Self>) -> f32 {
        let is_step = |entry: &Self| matches!(entry, Self::Step(_) | Self::Agent(..) | Self::Within);
        if is_step(self) && next.is_some_and(is_step) { 0.0 } else { space::EDGE }
    }
}

/// How high the line above a message is.
fn above_high(above: &str) -> f32 {
    if above.is_empty() { 0.0 } else { LINE }
}

/// How high the rows with what a message names are, with the room below them.
fn named_high(named: &[(Mention, Rect)]) -> f32 {
    named.last().map_or(0.0, |(_, place)| place.bottom() + space::NEAR)
}

/// Gives each its place in rows that end at the right, as the message below them does.
fn places_of(font: &Font, named: Vec<Mention>, wide: f32) -> Vec<(Mention, Rect)> {
    let mut placed: Vec<(Mention, Rect)> = Vec::new();
    let (mut x, mut row) = (0.0, 0);
    let mut begins = 0;
    let to_the_right = |row: &mut [(Mention, Rect)]| {
        let free = wide - row.last().map_or(wide, |(_, place)| place.right());
        row.iter_mut().for_each(|(_, place)| place.x += free);
    };
    for one in named {
        let own = (space::INNER * 2.0 + icon::USUAL + space::TIGHT + font.measure(&one.name, text::SIDE).x).ceil().min(wide * 0.5);
        if x > 0.0 && x + own > wide {
            to_the_right(&mut placed[begins..]);
            (x, row, begins) = (0.0, row + 1, placed.len());
        }
        placed.push((one, Rect::new(x, row as f32 * (height::STATUS + space::NEAR), own, height::STATUS)));
        x += own + space::NEAR;
    }
    to_the_right(&mut placed[begins..]);
    placed
}

/// Breaks spans into lines. A piece of code stays in one, if it fits there at all.
fn rows_of(fonts: &Fonts, spans: &[InlineSpan], px: f32, wide: f32) -> Rows {
    let mut rows: Rows = vec![Vec::new()];
    let mut x = 0.0;
    for span in spans {
        let look = match span {
            InlineSpan::Text(_) => Look::Usual,
            InlineSpan::Bold(_) => Look::Bold,
            InlineSpan::Italic(_) => Look::Italic,
            InlineSpan::Code(_) => Look::Code,
        };
        let (font, px) = font_of(fonts, look, px);
        let said = span.as_str();
        let is_whole = look == Look::Code && font.measure(said, px).x <= wide;
        let words: Vec<&str> = if is_whole { vec![said] } else { said.split_inclusive(' ').collect() };
        // A single word that is wider than a line, such as an address, is cut.
        let cut = |word: &str| if font.measure(word, px).x > wide { wrap(font, word, px, wide) } else { vec![word.to_owned()] };
        for word in words.into_iter().flat_map(cut) {
            if x > 0.0 && x + font.measure(word.trim_end(), px).x > wide {
                rows.push(Vec::new());
                x = 0.0;
            }
            let word = if x == 0.0 { word.trim_start().to_owned() } else { word };
            if word.is_empty() {
                continue;
            }
            let end = x + font.measure(&word, px).x + behind(font, &word, px);
            let row = rows.last_mut().expect("there is one from the start");
            match row.last_mut() {
                Some(last) if last.look == look => last.text.push_str(&word),
                _ => row.push(Piece { text: word, x, look }),
            }
            x = end;
        }
    }
    rows
}

fn font_of(fonts: &Fonts, look: Look, px: f32) -> (&Font, f32) {
    match look {
        Look::Usual | Look::Italic => (&fonts.ui, px),
        Look::Bold => (&fonts.bold, px),
        // Letters of one width look larger than others of the same size.
        Look::Code => (&fonts.mono, px - 1.0),
    }
}

fn plain(cells: &[Vec<InlineSpan>]) -> Vec<String> {
    cells.iter().map(|cell| cell.iter().map(InlineSpan::as_str).collect()).collect()
}

fn blocks_of(fonts: &Fonts, said: &str, wide: f32) -> Vec<Block> {
    let words = |spans: &[InlineSpan], px: f32, indent: f32| Block::Words {
        rows: rows_of(fonts, spans, px, (wide - indent).max(60.0)),
        px,
        indent,
        mark: String::new(),
        is_quote: false,
        is_title: false,
    };
    let block = |part: MdBlock| match part {
        MdBlock::Heading { level, spans } => {
            let px = if level <= 2 { text::HEAD } else { text::NAME };
            let bold: Vec<InlineSpan> = spans.into_iter().map(|span| if let InlineSpan::Text(said) = span { InlineSpan::Bold(said) } else { span }).collect();
            match words(&bold, px, 0.0) {
                Block::Words { rows, px, indent, mark, is_quote, .. } => Block::Words { rows, px, indent, mark, is_quote, is_title: true },
                other => other,
            }
        }
        MdBlock::Paragraph(spans) => words(&spans, text::NAME, 0.0),
        MdBlock::ListItem { marker, depth, spans, .. } => match words(&spans, text::NAME, space::STEP * (depth as f32 + 1.0)) {
            Block::Words { rows, px, indent, is_quote, is_title, .. } => Block::Words { rows, px, indent, mark: marker, is_quote, is_title },
            other => other,
        },
        MdBlock::Blockquote(spans) => match words(&spans, text::NAME, space::EDGE) {
            Block::Words { rows, px, indent, mark, is_title, .. } => Block::Words { rows, px, indent, mark, is_quote: true, is_title },
            other => other,
        },
        MdBlock::CodeBlock { lang, code } => {
            let lines: Vec<String> = if code.is_empty() { vec![String::new()] } else { code.lines().map(|line| line.replace('\t', "    ")).collect() };
            let reader = Highlighter::for_language_id(&lang).or_else(|| Highlighter::for_extension(&lang));
            let mut spans = reader.map(|reader| reader.highlight_lines(&lines).lines).unwrap_or_default();
            spans.resize(lines.len(), Vec::new());
            Block::Code { language: lang, lines: lines.into_iter().zip(spans).collect() }
        }
        MdBlock::Table { headers, rows } => Block::Table { head: plain(&headers), rows: rows.iter().map(|row| plain(row)).collect() },
        MdBlock::Rule => Block::Rule,
    };
    parse_markdown(said).into_iter().map(block).collect()
}

/// The call that a message is about, if it is about one.
fn step_of(message: &ViewMessage) -> Option<Cow<'_, Step>> {
    match &message.step {
        _ if message.error => None,
        Some(step) => Some(Cow::Borrowed(step)),
        None => (message.role == Role::Tool).then(|| Cow::Owned(Step::of_own(&message.text))),
    }
}

/// Whether a message only says that a file was read. That is asked of all of them in every frame.
fn is_reading(message: &ViewMessage) -> bool {
    let own = || message.role == Role::Tool && message.text.starts_with("Read ");
    !message.error && message.step.as_ref().map_or_else(own, Step::is_reading)
}

/// How many messages the row of each stands for.
fn together(messages: &[ViewMessage]) -> Vec<usize> {
    let mut all = vec![1; messages.len()];
    let mut first = None;
    for (at, message) in messages.iter().enumerate() {
        if is_reading(message) {
            match first {
                None => first = Some(at),
                Some(first) => (all[first], all[at]) = (all[first] + 1, 0),
            }
        } else {
            first = None;
        }
    }
    all
}

/// What the person typed is shown as it is, but for the marks around a piece of code.
fn typed(line: &str) -> Option<Vec<InlineSpan>> {
    let parts: Vec<&str> = line.split('`').collect();
    let has_code = parts.len() > 2 && parts.len() % 2 == 1 && parts.iter().skip(1).step_by(2).all(|code| !code.trim().is_empty());
    let span = |(at, part): (usize, &&str)| if at % 2 == 1 { InlineSpan::Code((*part).to_owned()) } else { InlineSpan::Text((*part).to_owned()) };
    has_code.then(|| parts.iter().enumerate().map(span).filter(|span| !span.as_str().is_empty()).collect())
}

/// `messages` begins with the one that is laid out, and has the others that are in its row.
fn lay_out(fonts: &Fonts, messages: &[ViewMessage], is_turned: bool, wide: f32) -> Entry {
    let message = &messages[0];
    let broken = |said: &str, px: f32, wide: f32| said.split('\n').flat_map(|line| wrap(&fonts.ui, line, px, wide)).collect::<Vec<_>>();
    let lines = |px: f32, wide: f32| broken(&message.text, px, wide);
    if message.error {
        return Entry::Error(lines(text::NAME, wide - space::EDGE * 2.0));
    }
    if messages.len() > 1 {
        let steps: Vec<Step> = messages.iter().filter_map(step_of).map(Cow::into_owned).collect();
        return Entry::Step(StepRow::new(&Step::together(&steps), is_turned, wide));
    }
    if let Some(step) = step_of(message) {
        return match message.agent {
            Some(agent) => Entry::Agent(StepRow::new(&step, false, wide), agent),
            None => Entry::Step(StepRow::new(&step, is_turned, wide)),
        };
    }
    match message.role {
        Role::User => {
            let (said, named) = mentions::read(&message.text);
            let most = wide * OWN_SHARE - space::EDGE * 2.0;
            let plain = |text: String| vec![Piece { text, x: 0.0, look: Look::Usual }];
            let rows: Rows = said
                .split('\n')
                .flat_map(|line| match typed(line) {
                    Some(spans) => rows_of(fonts, &spans, text::NAME, most),
                    None => wrap(&fonts.ui, line, text::NAME, most).into_iter().map(plain).collect(),
                })
                .collect();
            let end = |piece: &Piece| {
                let (font, px) = font_of(fonts, piece.look, text::NAME);
                piece.x + font.measure(&piece.text, px).x
            };
            let longest = rows.iter().filter_map(|row| row.last()).map(end).fold(0.0, f32::max);
            Entry::Own { rows, wide: (longest + space::EDGE * 2.0).ceil(), named: places_of(&fonts.ui, named, wide), above: message.above.clone() }
        }
        Role::Notice => Entry::Notice(lines(text::SIDE, wide)),
        // It has a step, so it is through already.
        Role::Tool => Entry::Within,
        Role::Agent => Entry::Answer(blocks_of(fonts, &message.text, wide)),
    }
}

/// Lines of one look below each other.
fn paint_lines(c: &mut Canvas, font: &Font, lines: &[String], area: Rect, px: f32, ink: Color) {
    for (at, said) in lines.iter().enumerate() {
        parts::word(c, font, Rect::new(area.x, area.y + at as f32 * LINE, area.width, LINE), said, px, ink);
    }
}

fn paint_rows(c: &mut Canvas, fonts: &Fonts, t: &Theme, rows: &Rows, at: Vec2, px: f32, ink: Color) {
    for (number, row) in rows.iter().enumerate() {
        for piece in row {
            // All of them stand on the line of the usual letters.
            let y = at.y + number as f32 * LINE + (LINE - fonts.ui.line_height(px)) * 0.5 + fonts.ui.ascent(px);
            let (font, px) = font_of(fonts, piece.look, px);
            let ink = match piece.look {
                Look::Code => t.info(),
                Look::Italic => t.quiet(),
                Look::Usual | Look::Bold => ink,
            };
            c.text(font, &piece.text, Vec2::new((at.x + piece.x).round(), (y - font.ascent(px)).round()), px, ink);
        }
    }
}

/// What can be pressed, and what the menu of the right button is for.
#[derive(Default)]
struct Found {
    hits: Vec<(Rect, Hit)>,
    regions: Vec<(Rect, MenuTarget)>,
}

/// What a message is painted with.
struct Brush<'a> {
    view: &'a AgenticView,
    fonts: &'a Fonts,
    t: &'a Theme,
    /// What is in sight.
    content: Rect,
    chat: Option<u64>,
}

impl Brush<'_> {
    fn state(&self, hit: Hit) -> State {
        self.view.state(hit)
    }

    fn entry(&self, c: &mut Canvas, index: usize, entry: &Entry, area: Rect, found: &mut Found) {
        let (t, fonts) = (self.t, self.fonts);
        let mut whole = area;
        match entry {
            Entry::Own { rows, wide, named, above } => {
                if !above.is_empty() {
                    parts::word_at_end(c, &fonts.ui, Rect { height: LINE, ..area }, above, text::SIDE, t.quiet());
                }
                let area = Rect::new(area.x, area.y + above_high(above), area.width, area.height - above_high(above));
                for (number, (one, place)) in named.iter().enumerate() {
                    let place = Rect::new(area.x + place.x, area.y + place.y, place.width, place.height);
                    let hit = Hit::Named(index, number);
                    let is_over = self.state(hit) != State::Rest;
                    parts::lifted(c, t, place, t.radius(corner::FIELD), if is_over { t.filled() } else { t.card() }, Elevation::Flat);
                    let sign = Rect::new(place.x + space::INNER, place.y, icon::USUAL, place.height);
                    match one.line {
                        None => files::sign(c, t, sign, &one.name, false),
                        Some(_) => parts::codicon(c, sign, if one.is_entity { "symbol-object" } else { "symbol-method" }, icon::USUAL, t.quiet()),
                    }
                    let words = Rect::new(sign.right() + space::TIGHT, place.y, place.right() - sign.right() - space::TIGHT - space::INNER, place.height);
                    parts::word(c, &fonts.ui, words, &one.name, text::SIDE, t.ink());
                    found.hits.push((place, hit));
                }
                let above = named_high(named);
                whole = Rect::new(area.right() - wide, area.y + above, *wide, area.height - above);
                parts::lifted(c, t, whole, t.popup_radius(corner::FLOAT), t.filled(), Elevation::Flat);
                let words = Rect::new(whole.x + space::EDGE, whole.y + space::GAP, whole.width - space::EDGE, whole.height);
                paint_rows(c, fonts, t, rows, words.min(), text::NAME, t.ink());
            }
            Entry::Within => return,
            Entry::Error(lines) => {
                parts::lifted(c, t, area, t.radius(corner::BUTTON), t.diff_remove(), Elevation::Flat);
                let words = Rect::new(area.x + space::EDGE, area.y + space::GAP, area.width - space::EDGE * 2.0, area.height);
                paint_lines(c, &fonts.ui, lines, words, text::NAME, t.ink());
                let face = parts::Face::text("Try Again");
                let wide = parts::button_width(&fonts.ui, face, parts::Variant::Secondary);
                let place = Rect::new(words.x, area.bottom() - space::GAP - height::BUTTON, wide, height::BUTTON);
                parts::button(c, &fonts.ui, t, place, face, parts::Variant::Secondary, self.state(Hit::Retry));
                found.hits.push((place, Hit::Retry));
            }
            Entry::Notice(lines) => paint_lines(c, &fonts.ui, lines, area, text::SIDE, t.quiet()),
            Entry::Step(row) => {
                self.step(c, row, Hit::ToggleTool(index), index, area);
                if let Some(head) = row.head(area.min(), area.width) {
                    found.hits.push((head, Hit::ToggleTool(index)));
                }
                if let Some(button) = row.look_button(&fonts.ui, area.min()) {
                    found.hits.push((button, Hit::LookFrom(index)));
                }
            }
            Entry::Agent(row, agent) => {
                self.step(c, row, Hit::Agent(*agent), index, area);
                found.hits.push((Rect { height: steps::ROW, ..area }, Hit::Agent(*agent)));
            }
            Entry::Answer(blocks) => {
                let mut y = area.y;
                for (number, block) in blocks.iter().enumerate() {
                    let place = Rect::new(area.x, y, area.width, block.high(blocks.get(number + 1)));
                    y = place.bottom();
                    if y >= self.content.y && place.y <= self.content.bottom() {
                        self.block(c, block, place, (index, number), found);
                    }
                }
            }
        }
        if let Some(chat) = self.chat {
            // What is found last counts, and a block of code has a menu of its own.
            found.regions.insert(0, (whole, MenuTarget::Message { chat, index }));
        }
    }

    /// The row of a call, which glows while the pointer is on what `hit` stands for.
    fn step(&self, c: &mut Canvas, row: &StepRow, hit: Hit, index: usize, area: Rect) {
        let (view, fonts) = (self.view, self.fonts);
        let paint = StepPaint { ui: &fonts.ui, mono: &fonts.mono, theme: self.t, shots: &view.shots, glow: view.interaction(hit), look: self.state(Hit::LookFrom(index)), time: view.anim_time };
        paint.paint(c, row, area.min(), area.width);
    }

    fn block(&self, c: &mut Canvas, block: &Block, area: Rect, (index, number): (usize, usize), found: &mut Found) {
        let (t, fonts) = (self.t, self.fonts);
        match block {
            Block::Words { rows, px, indent, mark, is_quote, is_title } => {
                if *is_quote {
                    c.fill_rect(Rect::new(area.x, area.y, line::MARK, rows.len() as f32 * LINE), t.accent);
                }
                if !mark.is_empty() {
                    let place = Rect::new(area.x, area.y, indent - space::NEAR, LINE);
                    parts::word_at_end(c, &fonts.ui, place, mark, text::NAME, t.quiet());
                }
                let ink = if *is_quote && !is_title { t.quiet() } else { t.ink() };
                paint_rows(c, fonts, t, rows, Vec2::new(area.x + indent, area.y), *px, ink);
            }
            Block::Code { language, lines } => {
                let ground = Rect::new(area.x, area.y, area.width, Block::code_high(lines.len()));
                parts::lifted(c, t, ground, t.radius(corner::BUTTON), t.field(), Elevation::Flat);
                let mut head = Rect::new(ground.x + space::EDGE, ground.y, ground.width - space::EDGE - space::TIGHT, height::BUTTON);
                let copy = Hit::CopyCode(index, number);
                let place = parts::at_end(&mut head, height::BUTTON);
                parts::button(c, &fonts.ui, t, place, parts::Face::icon(Icon::COPY), parts::Variant::Ghost, self.state(copy));
                found.hits.push((place, copy));
                parts::word(c, &fonts.ui, head, if language.is_empty() { "code" } else { language }, text::SMALL, t.quiet());
                for (at, (said, spans)) in lines.iter().enumerate() {
                    let row = Rect::new(ground.x + space::EDGE, ground.y + height::BUTTON + at as f32 * CODE_LINE, ground.width - space::EDGE * 2.0, CODE_LINE);
                    if row.bottom() >= self.content.y && row.y <= self.content.bottom() {
                        parts::code(c, &fonts.mono, t, row, said, spans, text::SIDE);
                    }
                }
                if let Some(chat) = self.chat {
                    found.regions.push((ground, MenuTarget::Code { chat, index, block: number }));
                }
            }
            Block::Table { head, rows } => {
                let wide = area.width / head.len().max(1) as f32;
                let all = std::iter::once((head, &fonts.bold)).chain(rows.iter().map(|row| (row, &fonts.ui)));
                for (at, (cells, font)) in all.enumerate() {
                    let y = area.y + at as f32 * height::BUTTON;
                    for (column, said) in cells.iter().take(head.len().max(1)).enumerate() {
                        let cell = Rect::new(area.x + column as f32 * wide, y, wide - space::GAP, height::BUTTON);
                        parts::word(c, font, cell, said, text::SIDE, t.ink());
                    }
                    parts::rule(c, t, area.x, y + height::BUTTON - line::THIN, area.width);
                }
            }
            Block::Rule => parts::rule(c, t, area.x, area.y + space::EDGE * 0.5, area.width),
        }
    }
}

impl AgenticView {
    /// Breaks the messages into lines that have changed since the last time.
    fn lay_out_transcript(&self, fonts: &Fonts, wide: f32) {
        let mut laid = self.transcript.borrow_mut();
        laid.truncate(self.snap.messages.len());
        let together = together(&self.snap.messages);
        for (index, message) in self.snap.messages.iter().enumerate() {
            let key = Key { wide: wide.to_bits(), fonts: [fonts.ui.id(), fonts.mono.id()], is_turned: self.expanded_tools.contains(&index), together: together[index] };
            if laid.get(index).is_some_and(|there| there.key == key && there.message == *message) {
                continue;
            }
            let new = Laid {
                key,
                message: message.clone(),
                entry: if key.together == 0 { Entry::Within } else { lay_out(fonts, &self.snap.messages[index..index + key.together], key.is_turned, wide) },
                _fonts: [fonts.ui.clone(), fonts.mono.clone()],
            };
            match laid.get_mut(index) {
                Some(there) => *there = new,
                None => laid.push(new),
            }
        }
    }

    pub(super) fn paint_transcript(&self, ctx: &mut Paint<'_>, content: Rect) {
        let t = *ctx.theme;
        let fonts = Fonts { ui: ctx.font.clone(), bold: ctx.font.semibold(), mono: Font::mono() };
        // As wide as the composer below it.
        let wide = COLUMN.min((content.width - space::EDGE * 2.0).max(height::FOOT * 2.0));
        let x = (content.x + (content.width - wide) * 0.5).round();
        self.lay_out_transcript(&fonts, wide);
        let laid = self.transcript.borrow();
        let below = |index: usize| laid[index].entry.gap_to(laid.get(index + 1).map(|next| &next.entry));

        let works = self.snap.running && self.snap.asks.is_empty();
        let asks: Vec<f32> = self.snap.asks.iter().map(|ask| ask::AskCard::new(ask, &fonts.ui, &fonts.mono, wide).high).collect();
        let tail = if works { height::BUTTON } else { asks.iter().map(|high| high + space::EDGE).sum() };
        let all: f32 = laid.iter().enumerate().map(|(index, there)| there.entry.high() + below(index)).sum();
        let most = (all + space::EDGE * 2.0 + tail - content.height).max(0.0);
        let scroll = self.scroll.get().min(most);
        self.max_scroll.set(most);
        self.scroll.set(scroll);

        let mut found = Found::default();
        let brush = Brush { view: self, fonts: &fonts, t: &t, content, chat: self.snap.selected_chat };
        ctx.canvas.clipped(content, |c| {
            let mut y = content.y + space::EDGE - scroll;
            for (index, there) in laid.iter().enumerate() {
                let area = Rect::new(x, y, wide, there.entry.high());
                y = area.bottom() + below(index);
                if area.bottom() >= content.y && area.y <= content.bottom() {
                    let mut of_it = Found::default();
                    brush.entry(c, index, &there.entry, area, &mut of_it);
                    found.hits.append(&mut of_it.hits);
                    found.regions.append(&mut of_it.regions);
                }
            }
            if works && y <= content.bottom() {
                // Three dots, one after the other, as long as it works.
                for at in 0..3 {
                    let beat = (self.anim_time * 4.5 - at as f32 * 0.7).sin() * 0.5 + 0.5;
                    let place = Vec2::new(x + space::GAP + at as f32 * icon::ARROW, y + space::GAP);
                    c.circle(place, control::DOT + beat, t.info().lerp(t.quiet(), 1.0 - beat));
                }
            }
            for (at, high) in asks.iter().enumerate() {
                let area = Rect::new(x, y, wide, *high);
                y += high + space::EDGE;
                self.paint_ask(c, (&fonts.ui, &fonts.mono), &t, area, at, &mut found.hits);
            }
        });
        // What is half above the edge is only pressed where it is seen.
        for (place, hit) in found.hits {
            if let Some(place) = place.intersection(content) {
                self.push_hit(place, hit);
            }
        }
        let seen = found.regions.into_iter().filter_map(|(place, target)| Some((place.intersection(content)?, target)));
        self.message_regions.borrow_mut().extend(seen);
        self.paint_thumb(ctx, content, scroll, most);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Fonts {
        Fonts { ui: Font::ui(), bold: Font::ui().semibold(), mono: Font::mono() }
    }

    fn said(rows: &Rows) -> Vec<String> {
        rows.iter().map(|row| row.iter().map(|piece| piece.text.as_str()).collect::<String>().trim_end().to_owned()).collect()
    }

    #[test]
    fn what_a_message_names_stands_above_it() {
        let (_, named) = mentions::read("See @a/one.hor @a/two.hor @a/three.hor and @a/four.hor");
        let high = |wide: f32| {
            let placed = places_of(&Font::ui(), named.clone(), wide);
            for (at, (_, place)) in placed.iter().enumerate() {
                assert!(place.x >= 0.0 && place.right() <= wide + 0.5);
                assert!(placed[..at].iter().all(|(_, other)| place.intersection(*other).is_none()));
            }
            assert!((placed.last().expect("there are four").1.right() - wide).abs() < 0.5);
            named_high(&placed)
        };
        assert_eq!(high(800.0), height::STATUS + space::NEAR);
        assert_eq!(high(220.0), (height::STATUS + space::NEAR) * 2.0);
        assert_eq!(named_high(&[]), 0.0);
    }

    fn message(role: Role, said: &str) -> ViewMessage {
        ViewMessage { role, text: said.into(), error: false, step: None, agent: None, above: String::new() }
    }

    #[test]
    fn files_that_are_read_in_a_row_are_one_row() {
        let all = [message(Role::Agent, "I look."), message(Role::Tool, "Read a/One.hor"), message(Role::Tool, "Read a/Two.hor"), message(Role::Tool, "Run ls"), message(Role::Tool, "Read a/One.hor")];
        assert_eq!(together(&all), [1, 2, 0, 1, 1]);
        let row = Step::together(&[Step::of_own("Read a/One.hor"), Step::of_own("Read a/Two.hor"), Step::of_own("Read b/Three.hor")]);
        assert_eq!((row.says.as_str(), row.answer.as_str(), row.took.as_str()), ("Read `One.hor` and 2 more", "One.hor\nTwo.hor\nThree.hor", ""));
        assert_eq!(Step::together(&[Step::of_own("Read a/One.hor"), Step::of_own("Read a/One.hor")]).says, "Read `One.hor` in 2 parts");
        // The row takes no more room than another one.
        let high = |messages: &[ViewMessage]| lay_out(&fonts(), messages, false, 600.0).high();
        assert_eq!(high(&all[1..3]), high(&all[1..2]));
    }

    #[test]
    fn what_was_typed_is_shown_as_it_is_and_code_as_code() {
        assert_eq!(typed("Rename `a` to `b`."), Some(vec![InlineSpan::Text("Rename ".into()), InlineSpan::Code("a".into()), InlineSpan::Text(" to ".into()), InlineSpan::Code("b".into()), InlineSpan::Text(".".into())]));
        for plain in ["# a list", "```rust", "a ` alone", "two `` and two ``", ""] {
            assert_eq!(typed(plain), None, "{plain}");
        }
    }

    #[test]
    fn lines_break_between_words_and_code_stays_whole() {
        let fonts = fonts();
        let spans = [InlineSpan::Text("The speed comes from ".into()), InlineSpan::Code("this.sprint_speed now".into()), InlineSpan::Text(" and wins.".into())];
        // As wide as the code and not wide enough for another word beside it.
        let wide = fonts.ui.measure("The speed comes from", text::NAME).x.max(fonts.mono.measure("this.sprint_speed now", text::NAME).x) + 8.0;
        let rows = rows_of(&fonts, &spans, text::NAME, wide);
        assert_eq!(said(&rows), ["The speed comes from", "this.sprint_speed now", "and wins."]);
        assert!(rows[1][0].look == Look::Code && rows.iter().all(|row| row[0].x == 0.0));
        // The space between two that look different is as wide as any other.
        let rows = rows_of(&fonts, &spans, text::NAME, 2000.0);
        let before = fonts.ui.measure("The speed comes from", text::NAME).x;
        assert!(rows.len() == 1 && rows[0][1].x > before + 2.0 && rows[0][2].text == " and wins.", "{} {before}", rows[0][1].x);
        // An address without a space is cut and nothing of it is lost.
        let long = "https://example.org/a/very/long/address/that/has/no/space/in/it";
        let rows = rows_of(&fonts, &[InlineSpan::Text(long.into())], text::NAME, 120.0);
        assert!(rows.len() > 2 && said(&rows).concat() == long);
    }

    #[test]
    fn code_has_the_colors_of_its_language() {
        let blocks = blocks_of(&fonts(), "Look:\n\n```hidl\nlet a = 1;\n```\n\n```rs\nfn a() {}\n```\n\n```\nplain\n```", 600.0);
        let colored: Vec<bool> = blocks.iter().filter_map(|block| if let Block::Code { lines, .. } = block { Some(!lines[0].1.is_empty()) } else { None }).collect();
        assert_eq!(colored, [true, true, false]);
    }

    #[test]
    fn an_answer_is_as_high_as_its_parts() {
        let entry = |said: &str| lay_out(&fonts(), &[message(Role::Agent, said)], false, 600.0).high();
        assert_eq!(entry("One line."), LINE);
        assert_eq!(entry("One.\n\nTwo."), LINE * 2.0 + space::GAP);
        assert_eq!(entry(""), LINE, "one that has said nothing yet takes a line");
    }
}
