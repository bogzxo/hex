//! The column at the right of a chat: what it has changed, its plan, and the chats that belong to it.

use horizon_graphics::{Canvas, Font};
use horizon_ui::look::{Icon, State, control, corner, files, height, icon, line, parts, space, text};

use super::{AgenticEvent, AgenticView, Hit, Paint, Rect, Theme, Vec2, wrap};
use crate::agentic::changed::Changed;
use crate::agentic::model::{EntityChange, How, PlanState, Side};
use crate::agentic::rows::Dot;
use crate::words::counted;

/// The line of a file that changed.
const FILE: f32 = 36.0;
/// A line of code.
const CODE: f32 = 20.0;
/// A file with more lines than this is folded until somebody opens it.
const FOLDED_FROM: usize = 14;
/// How many entities of a scene are shown. Its lines have them all.
const ENTITIES: usize = 60;
/// How many lines an open file shows at once.
const LINES: usize = 400;

/// One thing that Hex saw itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSaw {
    pub good: Option<bool>,
    /// Hex is still looking.
    pub runs: bool,
    pub says: String,
    pub when: String,
}

/// How long a frame takes, before and now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewFrames {
    /// What it is, and when each of the two was measured. Below that the passes, and at the end the whole frame.
    pub rows: Vec<(String, [String; 2])>,
    /// The whole frame takes longer than before.
    pub is_slower: bool,
}

/// Another chat that belongs to this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewHelper {
    pub chat: u64,
    pub title: String,
    pub note: String,
    pub dot: Dot,
}

/// What stands in the column, from the top.
#[derive(Debug, Clone, PartialEq)]
enum Block {
    /// The image of a scene.
    Preview,
    /// Reject All and Accept All.
    Answers,
    File(usize),
    /// The lines of a file.
    Lines(usize),
    /// An entity of a scene or prefab.
    Entity(usize, usize),
    /// Turns from the entities to the lines and back.
    AsLines(usize),
    /// The name of a part, with a line above it if something is there.
    Head(&'static str),
    Saw(usize),
    /// A row of the times of a frame.
    Frame(usize),
    Repairs,
    Plan(usize, Vec<String>),
    Helper(usize),
    Words(Vec<String>),
    /// Free room.
    Room(f32),
}

impl AgenticView {
    /// Whether a file shows its lines or entities.
    fn is_unfolded(&self, file: &Changed) -> bool {
        let rows = match self.entities_of(&file.path).len() {
            0 => file.lines.len(),
            _ if self.as_lines.contains(&file.path) => file.lines.len(),
            entities => entities,
        };
        (rows <= FOLDED_FROM) != self.turned_files.contains(&file.path)
    }

    /// The entities that differ in a scene or prefab. Other files have none.
    pub(super) fn entities_of(&self, path: &str) -> &[EntityChange] {
        self.snap.scenes.iter().find(|(scene, _)| scene == path).map(|(_, entities)| entities.as_slice()).unwrap_or_default()
    }

    /// The tabs at the top with their places.
    fn side_tabs(side: Rect, counts: [String; 3], font: &Font) -> [(Rect, Side, String); 3] {
        let mut x = side.x + space::EDGE;
        let mut counts = counts.into_iter();
        Side::ALL.map(|tab| {
            let count = counts.next().unwrap_or_default();
            let behind = if count.is_empty() { 0.0 } else { font.measure(&count, text::NAME).x + space::TIGHT };
            let place = Rect::new(x, side.y, parts::tab_width(tab.name()) + behind, height::HEAD);
            x = place.right() + space::STEP;
            (place, tab, count)
        })
    }

    fn side_counts(&self) -> [String; 3] {
        let done = self.snap.plan.iter().filter(|item| item.state == PlanState::Done).count();
        let plan = if self.snap.plan.is_empty() { String::new() } else { format!("{done} of {}", self.snap.plan.len()) };
        let files = if self.files.is_empty() { String::new() } else { counted(self.files.len(), "file") };
        let helpers = if self.snap.helpers.is_empty() { String::new() } else { self.snap.helpers.len().to_string() };
        [files, plan, helpers]
    }

    fn side_blocks(&self, font: &Font, wide: f32) -> Vec<Block> {
        let room = (wide - space::EDGE * 2.0).max(1.0);
        let words = |said: &str| Block::Words(wrap(font, said, text::SIDE, room));
        let mut blocks = Vec::new();
        match self.snap.side {
            Side::Changes => {
                if self.snap.preview.is_some() {
                    blocks.push(Block::Preview);
                }
                if self.files.is_empty() {
                    blocks.extend([Block::Room(space::GAP), words("Nothing has changed. Files that the agent changes stand here, with what was taken out and what was put in.")]);
                } else {
                    blocks.push(Block::Answers);
                    for (at, file) in self.files.iter().enumerate() {
                        blocks.push(Block::File(at));
                        if !self.is_unfolded(file) {
                            continue;
                        }
                        let entities = self.entities_of(&file.path).len();
                        if entities == 0 || self.as_lines.contains(&file.path) {
                            blocks.push(Block::Lines(at));
                        } else {
                            blocks.extend((0..entities.min(ENTITIES)).map(|row| Block::Entity(at, row)));
                        }
                        if entities > 0 {
                            blocks.push(Block::AsLines(at));
                        }
                    }
                }
                let times = self.snap.frames.as_ref().map_or(0, |frames| frames.rows.len());
                if !self.snap.saw.is_empty() || times > 0 {
                    blocks.push(Block::Head("What Hex saw itself"));
                    blocks.extend((0..self.snap.saw.len()).map(Block::Saw));
                    blocks.extend((0..times).map(Block::Frame));
                }
                if self.snap.repairs.is_some() {
                    blocks.extend([
                        Block::Head("When the game stops"),
                        Block::Repairs,
                        words("In this project, at most three tries for each crash. Off means that Hex asks first."),
                    ]);
                }
            }
            Side::Plan => {
                blocks.push(Block::Room(space::GAP));
                if self.snap.plan.is_empty() {
                    blocks.push(words("No plan yet. When the agent makes one, its steps stand here and are ticked off as it goes."));
                }
                let mark = icon::USUAL + space::INNER;
                let steps = self.snap.plan.iter().enumerate();
                blocks.extend(steps.map(|(at, item)| Block::Plan(at, wrap(font, &item.text, text::NAME, (room - mark).max(1.0)))));
            }
            Side::Agents => {
                blocks.push(Block::Room(space::GAP));
                if self.snap.helpers.is_empty() {
                    blocks.push(words("No other chat belongs to this one. A copy of it and a new try of a message stand here."));
                }
                blocks.extend((0..self.snap.helpers.len()).map(Block::Helper));
            }
        }
        blocks.push(Block::Room(space::EDGE));
        blocks
    }

    fn high_of(&self, t: &Theme, block: &Block, wide: f32) -> f32 {
        match block {
            Block::Preview => self.preview_high(wide),
            Block::Answers => height::FOOT - space::TIGHT,
            Block::File(_) => FILE,
            Block::Lines(at) => {
                let lines = self.files[*at].lines.len();
                (lines.min(LINES) + usize::from(lines > LINES)) as f32 * CODE + space::INNER
            }
            Block::Head(_) => height::HEAD + space::INNER,
            Block::Saw(_) => t.rows().line + line::MARK,
            Block::Repairs | Block::Frame(_) | Block::Entity(..) => t.rows().line,
            Block::AsLines(_) => t.rows().line + space::NEAR,
            Block::Plan(_, lines) => lines.len() as f32 * CODE + space::INNER,
            Block::Helper(_) => height::HEAD + space::INNER,
            Block::Words(lines) => lines.len() as f32 * height::BADGE + space::INNER,
            Block::Room(high) => *high,
        }
    }

    /// Below the tabs, where the column scrolls.
    pub(super) fn side_body(side: Rect) -> Rect {
        Rect::new(side.x, side.y + height::HEAD, side.width, (side.height - height::HEAD).max(0.0))
    }

    pub(super) fn paint_side(&self, ctx: &mut Paint<'_>, side: Rect) {
        self.side_most.set(0.0);
        if side.is_empty() {
            return;
        }
        let (t, font) = (*ctx.theme, ctx.font.clone());
        ctx.canvas.fill_rect(side, t.panel());
        parts::rule(ctx.canvas, &t, side.x, side.y + height::HEAD - line::THIN, side.width);
        for (place, tab, count) in Self::side_tabs(side, self.side_counts(), &font) {
            let hit = Hit::Side(tab);
            let is_it = self.snap.side == tab;
            // The count belongs to the tab, but only the name is bold.
            parts::tab(ctx.canvas, &font, &t, place, "", is_it, true, self.state(hit));
            let ink = if is_it || self.hover == Some(hit) { t.ink() } else { t.quiet() };
            let end = parts::word(ctx.canvas, if is_it { parts::bold() } else { &font }, place, tab.name(), text::NAME, ink);
            let rest = Rect::new(end + space::TIGHT, place.y, (place.right() - end - space::TIGHT + line::THIN).max(0.0), place.height);
            parts::word(ctx.canvas, &font, rest, &count, text::NAME, t.quiet());
            self.push_hit(place, hit);
        }
        let body = Self::side_body(side);
        let blocks = self.side_blocks(&font, side.width);
        let all: f32 = blocks.iter().map(|block| self.high_of(&t, block, side.width)).sum();
        let most = (all - body.height).max(0.0);
        self.side_most.set(most);
        self.side_scroll.set(self.side_scroll.get().min(most));
        let mono = self.mono.clone();
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        ctx.canvas.clipped(body, |canvas| {
            let mut y = body.y - self.side_scroll.get();
            for block in &blocks {
                let area = Rect::new(side.x, y, side.width, self.high_of(&t, block, side.width));
                y = area.bottom();
                if area.bottom() >= body.y && area.y <= body.bottom() {
                    self.paint_block(canvas, (&font, &mono), &t, (area, body), block, &mut hits);
                }
            }
        });
        // What is scrolled out of sight can't be pressed.
        hits.into_iter().filter_map(|(place, hit)| Some((place.intersection(body)?, hit))).for_each(|(place, hit)| self.push_hit(place, hit));
        self.paint_thumb(ctx, body, self.side_scroll.get(), most);
    }

    fn paint_block(&self, canvas: &mut Canvas, (font, mono): (&Font, &Font), t: &Theme, (area, body): (Rect, Rect), block: &Block, hits: &mut Vec<(Rect, Hit)>) {
        let room = Rect::new(area.x + space::EDGE, area.y, (area.width - space::EDGE * 2.0).max(0.0), area.height);
        match block {
            Block::Preview => self.paint_preview(canvas, font, t, area, hits),
            Block::Answers => {
                let mut rest = room;
                for (said, hit, variant) in [("Accept All", Hit::AcceptAll, parts::Variant::Primary), ("Reject All", Hit::RejectAll, parts::Variant::Secondary)] {
                    let face = parts::Face::text(said);
                    let place = parts::at_end(&mut rest, parts::button_width(font, face, variant));
                    parts::button(canvas, font, t, place, face, variant, self.state(hit));
                    hits.push((place, hit));
                }
                parts::word(canvas, font, rest, "Your files have them already", text::SIDE, t.quiet());
                parts::rule(canvas, t, area.x, area.bottom() - line::THIN, area.width);
            }
            Block::File(at) => self.paint_file(canvas, font, t, area, *at, hits),
            Block::Lines(at) => {
                let file = &self.files[*at];
                let ground = Rect::new(room.x, room.y, room.width, room.height - space::INNER);
                parts::lifted(canvas, t, ground, t.radius(corner::FIELD), t.background, horizon_ui::theme::Elevation::Flat);
                let digits = file.lines.iter().filter_map(|line| line.number).max().unwrap_or(0).to_string().len().max(3);
                let numbers = mono.measure(&"0".repeat(digits), text::SIDE).x + space::EDGE;
                let first = ((body.y - ground.y) / CODE).floor().max(0.0) as usize;
                for (index, line) in file.lines.iter().take(LINES).enumerate().skip(first) {
                    let row = Rect::new(ground.x, ground.y + index as f32 * CODE, ground.width, CODE);
                    if row.y > body.bottom() {
                        break;
                    }
                    canvas.fill_rect(row, if line.is_new { t.diff_add() } else { t.diff_remove() });
                    let ink = if line.is_new { t.success } else { t.danger };
                    let sign = line.number.map_or_else(|| if line.is_new { "+" } else { "\u{2212}" }.to_owned(), |number| number.to_string());
                    parts::word_at_end(canvas, mono, Rect { width: numbers, ..row }, &sign, text::SIDE, ink);
                    let x = row.x + numbers + space::EDGE;
                    parts::code(canvas, mono, t, Rect::new(x, row.y, (row.right() - x - space::TIGHT).max(0.0), CODE), &line.text, &line.spans, text::SIDE);
                }
                if file.lines.len() > LINES {
                    let row = Rect::new(ground.x + space::EDGE, ground.bottom() - CODE, ground.width - space::EDGE, CODE);
                    parts::word(canvas, font, row, &format!("{} more, the file has them", counted(file.lines.len() - LINES, "line")), text::SIDE, t.quiet());
                }
            }
            Block::Entity(file, row) => {
                let entity = &self.entities_of(&self.files[*file].path)[*row];
                let hit = Hit::Entity(*file, *row);
                let is_there = entity.line.is_some();
                if is_there {
                    canvas.fill_rect(area, if self.hover == Some(hit) { t.card() } else { t.panel() });
                    hits.push((area, hit));
                }
                let x = room.x + icon::ARROW + space::INNER + (entity.depth as f32 * space::STEP).min(room.width * 0.4);
                let sign = Rect::new(x, room.y, icon::USUAL, room.height);
                let inside = self.entities_of(&self.files[*file].path).get(row + 1).is_some_and(|next| next.depth > entity.depth);
                parts::codicon(canvas, sign, if inside { "symbol-namespace" } else { "symbol-object" }, icon::USUAL, t.quiet());
                let ink = match entity.how {
                    How::Same => t.quiet(),
                    How::New => t.success,
                    How::Changed => t.ink(),
                    How::Gone => t.danger,
                };
                let x = sign.right() + space::INNER;
                let end = parts::word(canvas, font, Rect::new(x, room.y, (room.right() - x).max(0.0), room.height), &entity.name, text::NAME, ink) + space::GAP;
                parts::word_at_end(canvas, font, Rect::new(end, room.y, (room.right() - end).max(0.0), room.height), &entity.says, text::SIDE, t.quiet());
            }
            Block::AsLines(at) => {
                let hit = Hit::AsLines(*at);
                let path = &self.files[*at].path;
                let more = self.entities_of(path).len().saturating_sub(ENTITIES);
                let says = match (self.as_lines.contains(path), more) {
                    (true, _) => "Show the entities".to_owned(),
                    (false, 0) => "Show the lines".to_owned(),
                    (false, more) => format!("Show the lines, they have {more} more"),
                };
                let ink = if self.hover == Some(hit) { t.ink() } else { t.quiet() };
                let x = room.x + icon::ARROW + space::INNER;
                let words = Rect::new(x, room.y, (room.right() - x).max(0.0), t.rows().line);
                let end = parts::word(canvas, font, words, &says, text::SIDE, ink);
                hits.push((Rect { width: end - x, ..words }, hit));
            }
            Block::Head(name) => {
                parts::rule(canvas, t, area.x, area.y, area.width);
                parts::word(canvas, parts::bold(), Rect::new(room.x, room.y + space::INNER, room.width, room.height - space::INNER), name, text::NAME, t.ink());
            }
            Block::Saw(at) => {
                let saw = &self.snap.saw[*at];
                let mark = Rect::new(room.x, room.y, icon::USUAL, room.height);
                match saw.good {
                    Some(true) => parts::sign(canvas, mark, Icon::CHECK, icon::USUAL, t.success),
                    Some(false) => parts::sign(canvas, mark, Icon::CLOSE, icon::USUAL, t.danger),
                    None => canvas.circle(mark.center(), control::POINT, if saw.runs { t.info() } else { t.quiet() }),
                }
                let end = parts::word_at_end(canvas, font, room, &saw.when, text::SIDE, t.quiet());
                let x = mark.right() + space::GAP;
                parts::word(canvas, font, Rect::new(x, room.y, (end - x - space::GAP).max(0.0), room.height), &saw.says, text::NAME, t.ink());
            }
            Block::Frame(at) => {
                let Some(frames) = &self.snap.frames else { return };
                let (name, times) = &frames.rows[*at];
                let is_head = *at == 0;
                let is_whole = at + 1 == frames.rows.len();
                let (px, ink) = if is_head { (text::SIDE, t.quiet()) } else { (text::NAME, t.ink()) };
                let now = if is_whole && frames.is_slower { t.warning() } else { ink };
                parts::word_at_end(canvas, font, room, &times[1], px, now);
                let before = Rect { width: (room.width - height::FOOT - space::GAP).max(0.0), ..room };
                parts::word_at_end(canvas, font, before, &times[0], px, ink);
                parts::word(canvas, font, Rect { width: (before.width - height::FOOT - space::GAP).max(0.0), ..room }, name, px, ink);
            }
            Block::Repairs => {
                let switch = parts::switch(canvas, t, room, self.snap.repairs, self.state(Hit::Repairs));
                parts::word(canvas, font, Rect { width: (switch.x - room.x - space::GAP).max(0.0), ..room }, "Repair it by itself", text::NAME, t.ink());
                hits.push((area, Hit::Repairs));
            }
            Block::Plan(at, lines) => {
                let item = &self.snap.plan[*at];
                let mark = Rect::new(room.x, room.y, icon::USUAL, CODE);
                let ink = match item.state {
                    PlanState::Done => {
                        parts::sign(canvas, mark, Icon::CHECK, icon::USUAL, t.success);
                        t.quiet()
                    }
                    PlanState::Active => {
                        super::fleet::dot(canvas, t, mark.center(), Dot::Works, t.panel());
                        t.ink()
                    }
                    PlanState::Pending => {
                        super::fleet::dot(canvas, t, mark.center(), Dot::Said, t.panel());
                        t.ink()
                    }
                };
                let x = mark.right() + space::INNER;
                for (index, said) in lines.iter().enumerate() {
                    parts::word(canvas, font, Rect::new(x, room.y + index as f32 * CODE, (room.right() - x + line::THIN).max(0.0), CODE), said, text::NAME, ink);
                }
            }
            Block::Helper(at) => {
                let helper = &self.snap.helpers[*at];
                let hit = Hit::Chat(helper.chat);
                let ground = if self.hover == Some(hit) { t.card() } else { t.panel() };
                canvas.fill_rect(area, ground);
                let half = area.height * 0.5 - space::TIGHT;
                let x = room.x + control::POINT * 2.0 + space::INNER;
                let first = Rect::new(x, area.y + space::TIGHT, (room.right() - x).max(0.0), half);
                super::fleet::dot(canvas, t, Vec2::new(room.x + control::POINT, first.center().y), helper.dot, ground);
                parts::word(canvas, font, first, &helper.title, text::NAME, t.ink());
                parts::word(canvas, font, Rect { y: first.bottom(), ..first }, &helper.note, text::SIDE, t.quiet());
                hits.push((area, hit));
            }
            Block::Words(lines) => {
                for (index, said) in lines.iter().enumerate() {
                    let row = Rect::new(room.x, room.y + index as f32 * height::BADGE, room.width + line::THIN, height::BADGE);
                    parts::word(canvas, font, row, said, text::SIDE, t.quiet());
                }
            }
            Block::Room(_) => {}
        }
    }

    /// A file that changed: it folds, opens, and is accepted or taken back at its end.
    fn paint_file(&self, canvas: &mut Canvas, font: &Font, t: &Theme, area: Rect, at: usize, hits: &mut Vec<(Rect, Hit)>) {
        let file = &self.files[at];
        if at > 0 {
            parts::rule(canvas, t, area.x, area.y, area.width);
        }
        let room = Rect::new(area.x + space::EDGE, area.y, (area.width - space::EDGE * 2.0).max(0.0), area.height);
        hits.push((area, Hit::FoldFile(at)));
        parts::fold(canvas, t, Rect { width: icon::ARROW, ..room }, self.is_unfolded(file));
        let mut end = room.right() + space::NEAR;
        for (hit, sign) in [(Hit::RejectChange(at), Icon::CLOSE), (Hit::AcceptChange(at), Icon::CHECK)] {
            end -= height::BUTTON;
            let place = Rect::new(end, area.center().y - height::BUTTON * 0.5, height::BUTTON, height::BUTTON);
            parts::button(canvas, font, t, place, parts::Face::icon(sign), parts::Variant::Ghost, self.state(hit));
            hits.push((place, hit));
            end -= space::TIGHT;
        }
        for (count, sign, ink) in [(file.removed, '\u{2212}', t.danger), (file.added, '+', t.success)] {
            if count > 0 {
                end = parts::word_at_end(canvas, font, Rect::new(room.x, room.y, end - room.x, room.height), &format!("{sign}{count}"), text::SIDE, ink) - space::NEAR;
            }
        }
        let kind = Rect::new(room.x + icon::ARROW + space::INNER, room.y, icon::USUAL, room.height);
        let (of, _) = files::kind_of(std::path::Path::new(&file.path));
        of.paint(canvas, kind, icon::USUAL, of.color(t));
        let x = kind.right() + space::INNER;
        let hit = Hit::OpenChange(at);
        let name = Rect::new(x, room.y, (end - x - space::GAP).max(0.0), room.height);
        let to = parts::word(canvas, font, name, &file.name, text::NAME, if self.state(hit) == State::Rest { t.ink() } else { t.chosen_ink() });
        hits.push((Rect::new(x, room.y, (to - x).max(0.0), room.height), hit));
    }

    /// Shows a tab of the column, and the column with it.
    pub fn show_side(&mut self, side: Side) {
        self.side_open = true;
        self.events.push(AgenticEvent::Side(side));
    }
}
