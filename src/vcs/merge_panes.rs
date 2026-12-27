//! The texts of the merge editor. Both sides and what they had in common are read, the result between them is written in
//! like any other text. Each is a code editor, so the caret, selecting, line numbers and colours are those of a file.

use std::ops::Range;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::Font;
use horizon_input::{Event, InputEvent, MouseButton, Phase};
use horizon_text::TextDocument;
use horizon_ui::editor::{CodeEditor, CodeLensItem, LineHighlight};
use horizon_ui::theme::TextRole;
use horizon_ui::{ContextMenuEntry, Cursor, EventCtx, Paint, Theme, Widget};

use super::merge::{MergeBlock, MergeModel, MergeRegion};

pub(super) const TITLE_HEIGHT: f32 = 24.0;
const GAP: f32 = 6.0;
/// From here on the three texts stand beside each other, below it the sides are over the result. Each has room for a line of
/// usual length then, and the result for the row that answers a conflict.
const THREE_BESIDE: f32 = 1800.0;
/// Below this there is only room for the result.
const TWO_BESIDE: f32 = 480.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pane {
    Current,
    Result,
    Incoming,
    Base,
}

const PANES: [Pane; 4] = [Pane::Current, Pane::Result, Pane::Incoming, Pane::Base];

/// What a click on a row over a conflict asks for, `vcs:merge:<block>:<word>`. The app leaves it to the merge editor.
const LENS: &str = "vcs:merge:";

/// The colours of a side and of the state a conflict is in.
#[derive(Clone, Copy, Debug, Default)]
struct Colors {
    current: Color,
    incoming: Color,
    base: Color,
    open: Color,
}

pub(super) struct MergePanes {
    codes: [CodeEditor; 4],
    /// The lines of every block in each text.
    lines: [Vec<Range<usize>>; 4],
    /// The row at which every block begins in each text, with the rows of buttons before it.
    rows: [Vec<usize>; 4],
    /// The text that has the keyboard.
    pub(super) holds: Pane,
    /// The text a button was pressed in, until it is let go.
    drag: Option<Pane>,
    /// The text whose scrolling the others follow.
    leads: Pane,
    colors: Colors,
}

fn reader() -> CodeEditor {
    let mut code = CodeEditor::new("");
    code.read_only = true;
    code.check_syntax = false;
    // The texts stay level with each other while one of them is searched.
    code.set_find_over_text(true);
    code
}

impl MergePanes {
    pub(super) fn new() -> Self {
        let mut codes = [reader(), reader(), reader(), reader()];
        codes[Pane::Result as usize].read_only = false;
        Self {
            codes,
            lines: Default::default(),
            rows: Default::default(),
            holds: Pane::Result,
            drag: None,
            leads: Pane::Result,
            colors: Colors::default(),
        }
    }

    pub(super) fn result(&self) -> &CodeEditor {
        &self.codes[Pane::Result as usize]
    }

    pub(super) fn result_mut(&mut self) -> &mut CodeEditor {
        &mut self.codes[Pane::Result as usize]
    }

    #[cfg(test)]
    pub(super) fn code(&self, pane: Pane) -> &CodeEditor {
        &self.codes[pane as usize]
    }

    /// Gives every text the look of the other editors.
    pub(super) fn dress(&mut self, look: impl Fn(&mut CodeEditor)) {
        for code in &mut self.codes {
            look(code);
            // The texts go along with each other row by row, which lines of several rows and a map of the file would
            // take the room for.
            code.set_word_wrap(false);
            code.set_minimap(false);
            code.sticky_scroll = false;
        }
    }

    pub(super) fn take_zoomed_font_size(&mut self) -> Option<f32> {
        self.codes.iter_mut().find_map(CodeEditor::take_zoomed_font_size)
    }

    pub(super) fn open(&mut self, path: &str, model: &MergeModel, result: &str) {
        for (pane, given) in
            [(Pane::Current, &model.mine_text), (Pane::Incoming, &model.theirs_text), (Pane::Base, &model.base_text)]
        {
            let text = given.clone().unwrap_or_else(|| text_of(&model.regions, pane));
            self.lines[pane as usize] = places(&text, &model.regions, pane);
            self.codes[pane as usize].set_text(text);
        }
        self.result_mut().set_text(result);
        for code in &mut self.codes {
            code.set_file_path(path);
        }
        self.holds = Pane::Result;
        self.leads = Pane::Result;
        self.drag = None;
    }

    pub(super) fn close(&mut self) {
        for code in &mut self.codes {
            code.set_text("");
            code.set_lenses(Vec::new());
            code.set_line_highlights(Vec::new());
        }
        self.lines = Default::default();
        self.rows = Default::default();
    }

    /// Puts a result back that was laid aside, with its way back.
    pub(super) fn put_back(&mut self, path: &str, document: TextDocument) {
        let code = self.result_mut();
        *code.document_mut() = document;
        // The colours belong to the text that was here, and are only read again for another file.
        code.set_file_path("");
        code.set_file_path(path);
    }

    /// Goes to `at` in the result, and shows it if it isn't seen.
    pub(super) fn go_to(&mut self, at: usize) {
        let code = self.result_mut();
        let to = code.document().position_of(at);
        code.document_mut().move_to(to, false);
        code.reveal_caret();
        self.leads = Pane::Result;
    }

    /// Colours the conflicts and puts the buttons over them.
    pub(super) fn mark(&mut self, blocks: &[MergeBlock], selected: usize) {
        self.lines[Pane::Result as usize] = lines_of(blocks);
        let conflicts: Vec<usize> = (0..blocks.len()).filter(|&at| blocks[at].is_conflict()).collect();
        for pane in PANES {
            let last_line = self.codes[pane as usize].document().line_count() - 1;
            let mut marks = Vec::new();
            let mut lenses = Vec::new();
            for (count, &at) in conflicts.iter().enumerate() {
                let Some(lines) = self.lines[pane as usize].get(at) else { continue };
                let resolved = blocks[at].resolved;
                let color = match pane {
                    Pane::Current => self.colors.current,
                    Pane::Incoming => self.colors.incoming,
                    Pane::Base => self.colors.base,
                    Pane::Result if resolved => self.colors.current,
                    Pane::Result => self.colors.open,
                };
                if !lines.is_empty() {
                    let strong = if at == selected { 0.24 } else { 0.12 };
                    marks.push(LineHighlight { line: lines.start, count: lines.len(), color: color.with_alpha(strong) });
                }
                let mut offer = |title: String, word: &str| {
                    let line = lines.start.min(last_line);
                    lenses.push(CodeLensItem { line, title, above: true, command: format!("{LENS}{at}:{word}") });
                };
                match pane {
                    Pane::Current => offer("Accept Current".to_owned(), "current"),
                    Pane::Incoming => offer("Accept Incoming".to_owned(), "incoming"),
                    Pane::Base => {}
                    Pane::Result => {
                        offer(format!("Conflict {} of {}", count + 1, conflicts.len()), "select");
                        offer("Accept Current".to_owned(), "current");
                        offer("Accept Incoming".to_owned(), "incoming");
                        offer("Accept Both".to_owned(), "both");
                        if resolved {
                            offer("Reset".to_owned(), "reset");
                        }
                    }
                }
            }
            let with_buttons = |at: usize| !lenses.is_empty() && blocks[at].is_conflict();
            self.rows[pane as usize] = rows_of(&self.lines[pane as usize], last_line, with_buttons);
            let code = &mut self.codes[pane as usize];
            code.set_line_highlights(marks);
            code.set_lenses(lenses);
        }
    }

    pub(super) fn theme_changed(&mut self, theme: &Theme) {
        self.colors =
            Colors { current: theme.success, incoming: theme.info(), base: theme.muted, open: theme.warning() };
        for code in &mut self.codes {
            code.theme_changed(theme);
        }
    }

    pub(super) fn scale_changed(&mut self, ui_scale: f32, display_scale: f32) {
        for code in &mut self.codes {
            code.scale_changed(ui_scale, display_scale);
        }
    }

    pub(super) fn prepare_measure(&mut self, font: &Font) -> bool {
        self.codes.iter_mut().fold(false, |repaint, code| code.prepare_measure(font) | repaint)
    }

    pub(super) fn interpolating(&self) -> bool {
        self.codes.iter().any(CodeEditor::interpolating)
    }

    pub(super) fn holder(&self) -> &CodeEditor {
        &self.codes[self.holds as usize]
    }

    /// The result has the keyboard when the text that had it isn't on show any more.
    pub(super) fn keep_holder(&mut self, body: Rect, base: bool) {
        if !layout(body, base).iter().any(|(pane, _)| *pane == self.holds) {
            self.holds = Pane::Result;
        }
    }

    fn at(body: Rect, base: bool, point: Vec2) -> Option<(Pane, Rect)> {
        layout(body, base).into_iter().find(|(_, room)| room.contains(point))
    }

    /// The text at `point` and the room it has, without its title.
    pub(super) fn text_at(&self, body: Rect, base: bool, point: Vec2) -> Option<(&CodeEditor, Rect)> {
        let (pane, room) = Self::at(body, base, point)?;
        let room = below_title(room);
        room.contains(point).then(|| (&self.codes[pane as usize], room))
    }

    pub(super) fn cursor(&self, body: Rect, base: bool, point: Vec2) -> Option<Cursor> {
        let (code, room) = self.text_at(body, base, point)?;
        code.cursor(room, point)
    }

    pub(super) fn menu(&self, body: Rect, base: bool, point: Vec2) -> Vec<ContextMenuEntry> {
        self.text_at(body, base, point).map_or_else(Vec::new, |(code, room)| code.context_menu_at(room, point))
    }

    pub(super) fn menu_action(&mut self, body: Rect, base: bool, id: &str, ctx: &mut EventCtx) -> bool {
        let Some((pane, room)) = layout(body, base).into_iter().find(|(pane, _)| *pane == self.holds) else {
            return false;
        };
        let code = &mut self.codes[pane as usize];
        ctx.forward(below_title(room), |ctx| code.on_context_menu_action(id, ctx)).0
    }

    pub(super) fn tick(&mut self, body: Rect, base: bool, ctx: &mut EventCtx, dt: f32) {
        let focused = ctx.focused;
        for (pane, room) in layout(body, base) {
            let code = &mut self.codes[pane as usize];
            ctx.forward(below_title(room), |ctx| {
                ctx.focused = focused && pane == self.holds;
                code.tick(ctx, dt);
            });
        }
        self.go_along(&ctx.font);
    }

    /// Scrolls the other texts to where the one is that was scrolled.
    fn go_along(&mut self, font: &Font) {
        let leader = &self.codes[self.leads as usize];
        let row = leader.effective_line_height(font);
        let top = leader.scroll_pixels() / row;
        for pane in PANES {
            if pane == self.leads {
                continue;
            }
            let to = beside(&self.rows[self.leads as usize], &self.rows[pane as usize], top) * row;
            let code = &mut self.codes[pane as usize];
            if (code.scroll_pixels() - to).abs() > 0.5 {
                code.set_scroll_pixels(to);
            }
        }
    }

    /// Gives an event to the text it is for. The command of a row of buttons that was clicked comes back.
    pub(super) fn event(&mut self, body: Rect, base: bool, ctx: &mut EventCtx, event: &Event) -> Option<(usize, String)> {
        let rooms = layout(body, base);
        let focused = ctx.focused;
        let one = |panes: &mut Self, pane: Pane, ctx: &mut EventCtx| {
            let Some((_, room)) = rooms.iter().find(|(at, _)| *at == pane) else { return };
            let holds = panes.holds == pane;
            let code = &mut panes.codes[pane as usize];
            ctx.forward(below_title(*room), |ctx| {
                ctx.focused = focused && holds;
                code.event(ctx, event);
            });
        };
        // Every text lets go of its caret, its popups and what lights up under the pointer.
        let moves = matches!(&event.event, InputEvent::Pointer(pointer) if pointer.phase == Phase::Move);
        if matches!(event.event, InputEvent::Focus(_)) || (moves && self.drag.is_none()) {
            for pane in PANES {
                one(self, pane, ctx);
            }
            return None;
        }
        let under = |point: Vec2| Self::at(body, base, point);
        let pane = match &event.event {
            InputEvent::Pointer(pointer) => {
                // A press of the middle button begins autoscroll, whose release never comes here.
                if pointer.phase == Phase::Down && pointer.button != MouseButton::Middle {
                    let (pane, room) = under(pointer.position)?;
                    self.holds = pane;
                    self.leads = pane;
                    ctx.focus();
                    if !below_title(room).contains(pointer.position) {
                        ctx.redraw();
                        ctx.consume();
                        return None;
                    }
                    if pointer.button == MouseButton::Left {
                        self.drag = Some(pane);
                    }
                }
                self.drag.or_else(|| under(pointer.position).map(|(pane, _)| pane))
            }
            InputEvent::MouseMotion(point) => self.drag.or_else(|| under(*point).map(|(pane, _)| pane)),
            InputEvent::Scroll(_) => {
                let pane = under(event.mouse).map(|(pane, _)| pane);
                self.leads = pane.unwrap_or(self.leads);
                pane
            }
            _ => {
                self.leads = self.holds;
                Some(self.holds)
            }
        }?;
        one(self, pane, ctx);
        if matches!(&event.event, InputEvent::Pointer(pointer) if matches!(pointer.phase, Phase::Up | Phase::Cancel)) {
            self.drag = None;
        }
        ctx.redraw();
        let clicked = self.codes[pane as usize].take_clicked_lens()?;
        let (block, word) = clicked.command.strip_prefix(LENS)?.split_once(':')?;
        Some((block.parse().ok()?, word.to_owned()))
    }

    pub(super) fn paint(&self, body: Rect, base: bool, titles: [&str; 4], ctx: &mut Paint<'_>, fraction: f32) {
        let theme = ctx.theme;
        let ui_font = Font::ui();
        let px = theme.text_size(11.5, TextRole::Caption);
        ctx.canvas.fill_rect(body, theme.surface);
        for (pane, room) in layout(body, base) {
            let holds = pane == self.holds;
            let title = Rect::new(room.x, room.y, room.width, TITLE_HEIGHT);
            let at = Vec2::new(title.x + 8.0, title.center().y - ui_font.line_height(px) * 0.5);
            let color = if holds { theme.text } else { theme.muted };
            ctx.canvas.clipped(title, |canvas| {
                canvas.text(&ui_font, titles[pane as usize], at, px, color);
            });
            let room = below_title(room);
            ctx.canvas.clipped(room, |canvas| {
                let mut child = Paint {
                    canvas,
                    font: ctx.font,
                    theme,
                    bounds: room,
                    viewport: ctx.viewport,
                    scale: ctx.scale,
                    focused: ctx.focused && holds,
                    hovered: ctx.hovered,
                    pressed: ctx.pressed,
                    enabled: ctx.enabled,
                };
                self.codes[pane as usize].paint_between(&mut child, fraction);
            });
        }
    }
}

fn below_title(room: Rect) -> Rect {
    Rect::new(room.x, room.y + TITLE_HEIGHT, room.width, (room.height - TITLE_HEIGHT).max(0.0))
}

/// The texts on show and the room each has.
pub(super) fn layout(body: Rect, base: bool) -> Vec<(Pane, Rect)> {
    let row = |y: f32, height: f32, panes: &[Pane]| -> Vec<(Pane, Rect)> {
        let width = ((body.width - GAP * (panes.len() - 1) as f32) / panes.len() as f32).max(0.0);
        let at = |(place, pane): (usize, &Pane)| (*pane, Rect::new(body.x + (width + GAP) * place as f32, y, width, height));
        panes.iter().enumerate().map(at).collect()
    };
    let sides: &[Pane] = if base { &[Pane::Base] } else { &[Pane::Current, Pane::Incoming] };
    if body.width >= THREE_BESIDE {
        let all: &[Pane] =
            if base { &[Pane::Base, Pane::Result] } else { &[Pane::Current, Pane::Result, Pane::Incoming] };
        row(body.y, body.height, all)
    } else if base || body.width >= TWO_BESIDE {
        let above = ((body.height - GAP) * 0.42).max(0.0);
        let mut rooms = row(body.y, above, sides);
        rooms.extend(row(body.y + above + GAP, (body.height - above - GAP).max(0.0), &[Pane::Result]));
        rooms
    } else {
        row(body.y, body.height, &[Pane::Result])
    }
}

/// The lines `pane` has in a region. A clean one may have those that both had before.
fn of_side(region: &MergeRegion, pane: Pane) -> [&[String]; 2] {
    match region {
        MergeRegion::Clean { lines, base_lines } => {
            let before = base_lines.as_deref().unwrap_or(lines);
            if pane == Pane::Base { [before, before] } else { [lines, before] }
        }
        MergeRegion::Conflict { base_lines, mine_lines, theirs_lines, .. } => {
            let lines = match pane {
                Pane::Current | Pane::Result => mine_lines,
                Pane::Incoming => theirs_lines,
                Pane::Base => base_lines.as_deref().unwrap_or(&[]),
            };
            [lines, lines]
        }
    }
}

/// The text of a side that is only known from the markers in the file.
fn text_of(regions: &[MergeRegion], pane: Pane) -> String {
    regions.iter().map(|region| MergeBlock::join_lines(of_side(region, pane)[0])).collect()
}

/// The lines each region has in the text of a side.
fn places(text: &str, regions: &[MergeRegion], pane: Pane) -> Vec<Range<usize>> {
    /// How far from its place a conflict is looked for, when lines that are there twice led past it.
    const NEAR: usize = 400;
    let lines: Vec<&str> = text.lines().collect();
    let is_at = |at: usize, wanted: &[String]| {
        let there = at.checked_add(wanted.len()).and_then(|end| lines.get(at..end));
        there.is_some_and(|there| there.iter().zip(wanted).all(|(line, wanted)| line == wanted))
    };
    let mut at = 0;
    let mut place = |region: &MergeRegion| {
        let ways = of_side(region, pane);
        if region.is_conflict() && !is_at(at, ways[0]) {
            let from = at;
            let mut near = (1..NEAR).flat_map(|by| [from.checked_sub(by), Some(from + by)]).flatten();
            at = near.find(|&near| is_at(near, ways[0])).unwrap_or(from);
        }
        let fitting = ways.iter().filter(|way| is_at(at, way)).map(|way| way.len()).max();
        let start = at.min(lines.len());
        at = (start + fitting.unwrap_or(ways[0].len())).min(lines.len());
        start..at
    };
    regions.iter().map(&mut place).collect()
}

/// The lines of every block in the result.
fn lines_of(blocks: &[MergeBlock]) -> Vec<Range<usize>> {
    let mut at = 0;
    let of_one = |block: &MergeBlock| {
        let start = at;
        at += block.text.matches('\n').count();
        let open = !block.text.is_empty() && !block.text.ends_with('\n');
        start..at + usize::from(open)
    };
    blocks.iter().map(of_one).collect()
}

/// The row every block begins at, when the buttons of a block have a row of their own over its first line.
fn rows_of(lines: &[Range<usize>], last_line: usize, with_buttons: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut buttons = 0;
    let mut under = None;
    let of_one = |(at, lines): (usize, &Range<usize>)| {
        let row = lines.start + buttons;
        // Two that stand at the same line have one row together.
        let line = Some(lines.start.min(last_line));
        if with_buttons(at) && under != line {
            under = line;
            buttons += 1;
        }
        row
    };
    lines.iter().enumerate().map(of_one).collect()
}

/// The row in one text that belongs to `row` of another. A block that is shorter there waits at its end.
fn beside(from: &[usize], to: &[usize], row: f32) -> f32 {
    let block = from.partition_point(|&start| start as f32 <= row).saturating_sub(1);
    let (Some(&start), Some(&there)) = (from.get(block), to.get(block)) else { return row };
    let room = to.get(block + 1).map_or(f32::MAX, |next| (next - there) as f32);
    there as f32 + (row - start as f32).min(room)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "a\nb\nc\nd\ne\nf\ng\n";
    /// Changes `b` alone, and `e` as the other side does.
    const MINE: &str = "a\nb1\nb2\nc\nd\nmine\nmine too\nf\ng\n";
    /// Takes `g` away.
    const THEIRS: &str = "a\nb\nc\nd\ntheirs\nf\n";

    fn model() -> MergeModel {
        MergeModel::from_three_bytes(BASE.as_bytes(), MINE.as_bytes(), THEIRS.as_bytes(), "Mine", "Base", "Theirs")
    }

    #[test]
    fn a_conflict_is_found_in_both_sides_and_in_what_they_had_in_common() {
        let model = model();
        let at = model.regions.iter().position(MergeRegion::is_conflict).expect("a conflict");
        for (pane, text, wanted) in [
            (Pane::Current, MINE, vec!["mine", "mine too"]),
            (Pane::Incoming, THEIRS, vec!["theirs"]),
            (Pane::Base, BASE, vec!["e"]),
        ] {
            let places = places(text, &model.regions, pane);
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines[places[at].clone()], wanted, "{pane:?}");
            assert_eq!(places.first().map(|first| first.start), Some(0));
            assert!(places.windows(2).all(|two| two[0].end == two[1].start), "{pane:?} {places:?}");
            assert_eq!(places.last().map(|last| last.end), Some(lines.len()), "{pane:?}");
        }
    }

    #[test]
    fn a_side_known_only_from_markers_has_its_lines() {
        let marked = "a\n<<<<<<< HEAD\nmine\n=======\ntheirs\ntoo\n>>>>>>> other\nb\n";
        let model = MergeModel::from_markers(marked, crate::editor::TextEncoding::Utf8);
        assert_eq!(text_of(&model.regions, Pane::Current), "a\nmine\nb\n");
        assert_eq!(text_of(&model.regions, Pane::Incoming), "a\ntheirs\ntoo\nb\n");
    }

    #[test]
    fn the_texts_go_along_with_each_other() {
        // Three blocks: three lines, a conflict of four rows here and two there, and the rest.
        let (here, there) = ([0, 3, 7], [0, 3, 5]);
        for (row, wanted) in [(0.0, 0.0), (2.5, 2.5), (4.0, 4.0), (6.5, 5.0), (7.0, 5.0), (20.0, 18.0)] {
            assert_eq!(beside(&here, &there, row), wanted, "row {row}");
        }
        assert_eq!(beside(&there, &here, 18.0), 20.0);
        assert_eq!(beside(&[], &[], 4.0), 4.0);
        // The second block has buttons over it in both texts, and no line of its own in the other one.
        let with_buttons = |at: usize| at == 1;
        assert_eq!(rows_of(&[0..3, 3..5, 5..9], 9, with_buttons), [0, 3, 6]);
        assert_eq!(rows_of(&[0..3, 3..3, 3..7], 7, with_buttons), [0, 3, 4]);
    }

    #[test]
    fn there_is_room_for_the_result_at_every_width() {
        for (width, base, wanted) in [
            (1900.0, false, vec![Pane::Current, Pane::Result, Pane::Incoming]),
            (1900.0, true, vec![Pane::Base, Pane::Result]),
            (1470.0, false, vec![Pane::Current, Pane::Incoming, Pane::Result]),
            (700.0, false, vec![Pane::Current, Pane::Incoming, Pane::Result]),
            (700.0, true, vec![Pane::Base, Pane::Result]),
            (300.0, false, vec![Pane::Result]),
            (300.0, true, vec![Pane::Base, Pane::Result]),
        ] {
            let body = Rect::new(10.0, 60.0, width, 500.0);
            let rooms = layout(body, base);
            assert_eq!(rooms.iter().map(|(pane, _)| *pane).collect::<Vec<_>>(), wanted);
            for (at, (pane, room)) in rooms.iter().enumerate() {
                assert!(room.x >= body.x && room.right() <= body.right() + 0.1, "{pane:?} {room:?}");
                assert!(room.y >= body.y && room.bottom() <= body.bottom() + 0.1, "{pane:?} {room:?}");
                let over = |other: &Rect| other.x < room.right() && room.x < other.right() && other.y < room.bottom() && room.y < other.bottom();
                assert!(!rooms[at + 1..].iter().any(|(_, other)| over(other)), "{pane:?} lies over another");
            }
        }
    }
}
