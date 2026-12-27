//! The tab Assets: the folder it is in, the search and the kinds in the line of the tabs, and below it a card or a row for each
//! file. The thumbnail is the largest part of a card, the name stands below it without the ending that says what it is.

use std::rc::Rc;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_ui::Paint;
use horizon_ui::lists::middle_cut;

use super::super::thumbs::{self, Shot, Thumb, ThumbCache, kind_of};
use super::super::{Hint, Hit, Region};
use super::{Around, AssetsDock, Card, Category, Clips, MAP_ENDINGS};
use horizon_ui::look::files::Kind;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, OFF, State, card, corner, height, icon, line, space, text};
use crate::words::counted;

/// How large cards are at both ends of the slider, and up to where of it they are the rows of a list.
const SIZES: [f32; 2] = [0.6, 1.4];
const AS_LIST: f32 = 0.06;
/// The size in the middle, at which a card is as large as the table says.
pub(super) const USUAL: f32 = 0.5;
const SLIDER: f32 = 84.0;
/// How much larger than chosen cards get at most where there are only a few.
const FEW: f32 = 1.4;
/// How many models that aren't on show get their thumbnails at a time.
const AHEAD: usize = 8;
/// The search takes no more room than this, and gives way down to that.
const SEARCH: [f32; 2] = [120.0, 300.0];
/// The least that is left for the names of the folders.
const FOLDERS: f32 = 90.0;

/// How the files stand in a body: beside and below each other, or as the rows of a list.
#[derive(Clone, Copy, Debug)]
pub(super) struct Grid {
    pub columns: usize,
    /// From the corner of one to those of the next beside it and below it.
    step: Vec2,
    size: Vec2,
    pub is_list: bool,
}

impl Grid {
    /// For `count` files in a body as large as `room`, where a row of the list is `row` high.
    pub fn new(size: f32, count: usize, room: Vec2, row: f32) -> Self {
        let width = room.x;
        if size < AS_LIST {
            let one = Vec2::new(width, row);
            return Self { columns: 1, step: one, size: one, is_list: true };
        }
        let chosen = SIZES[0] + (SIZES[1] - SIZES[0]) * size.min(1.0);
        // A few of them take some of the room that would stay empty beside and below them.
        let beside = ((width + space::GAP) / count.max(1) as f32 - space::GAP) / card::WIDTH;
        let below = (room.y - card::WORDS - space::INNER) / card::PICTURE;
        let grown = (chosen * FEW).min(beside).min(below).max(chosen);
        let wide = (card::WIDTH * grown).round().min(width.max(1.0));
        let high = (card::PICTURE * grown).round() + card::WORDS;
        let columns = ((width + space::GAP) / (wide + space::GAP)).floor().max(1.0) as usize;
        // What is left over goes between them, so that the last one ends where the line of the tabs does.
        let beside = if columns > 1 { (width - wide) / (columns - 1) as f32 } else { wide };
        Self { columns, step: Vec2::new(beside, high + space::INNER), size: Vec2::new(wide, high), is_list: false }
    }

    fn place(&self, body: Rect, at: usize, offset: f32) -> Rect {
        let corner = Vec2::new((at % self.columns) as f32, (at / self.columns) as f32) * self.step;
        Rect::from_min_size(body.min() + corner - Vec2::new(0.0, offset), self.size)
    }

    /// How far it goes on below a body of this height.
    pub fn overflow(&self, count: usize, body: f32) -> f32 {
        (count.div_ceil(self.columns) as f32 * self.step.y - body).max(0.0)
    }

    /// The first of those that can be seen.
    fn first(&self, offset: f32) -> usize {
        (offset / self.step.y) as usize * self.columns
    }
}

/// What a file says of itself below its name.
fn says(dock: &AssetsDock, file: usize, thumb: &Thumb) -> String {
    let (row, path) = (&dock.rows[file], &dock.files[file]);
    if let Some(clips) = dock.clips.of(path) {
        return Clips::says(clips);
    }
    if let Some(note) = dock.notes.get(path) {
        return note.to_string();
    }
    let word = row.kind.word;
    match thumb {
        Thumb::Ready(Shot { of: Some([wide, high]), .. }) => format!("{word}, {wide} \u{d7} {high}"),
        _ => word.to_owned(),
    }
}

/// The names of the folders on the way to one, each with its path, from the folder of the project on.
fn way_to<'a>(project: &'a str, folder: &'a str) -> Vec<(&'a str, &'a str)> {
    let ends = folder.match_indices('/').map(|(at, _)| at).chain((!folder.is_empty()).then_some(folder.len()));
    let mut way = vec![("", project)];
    way.extend(ends.map(|end| (&folder[..end], folder[..end].rsplit('/').next().unwrap_or_default())));
    way
}

impl AssetsDock {
    /// The folders, the search, the kinds and the slider, in what the tabs leave of their line.
    pub(super) fn paint_asset_tools(&self, ctx: &mut Paint<'_>, mut area: Rect, around: &Around<'_>, hits: &mut Vec<Region>) {
        let (t, font) = (ctx.theme, ctx.font);
        let over = |place: Rect| State::over(around.is_over(place));
        if area.width > SLIDER + SEARCH[0] + FOLDERS * 2.0 {
            let slider = parts::at_end(&mut area, SLIDER);
            parts::slider(ctx.canvas, t, slider, Some(self.size), over(slider));
            hits.push(Region::new(slider, Hit::AssetSize, "The size of the cards. At its left end they are a list"));
        }
        let kinds = Face::text(self.category.title()).that_opens();
        let weight = if self.category == Category::All { Variant::Ghost } else { Variant::Chosen };
        let button = parts::at_end(&mut area, parts::button_width(font, kinds, weight));
        parts::button(ctx.canvas, font, t, button, kinds, weight, over(button));
        hits.push(Region::new(button, Hit::AssetKinds, "Which kind of files is shown"));

        let wide = (area.width - FOLDERS).clamp(SEARCH[0], SEARCH[1]);
        let field = parts::at_end(&mut area, wide);
        let folder = self.folder.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or("assets");
        let hint = format!("Search {folder}");
        let (typed, close) = parts::search(ctx.canvas, font, t, field, (&self.search, &hint, false), around.pointer);
        hits.push(Region::new(typed, Hit::AssetSearch, "Search this folder and all below it"));
        if let Some(close) = close {
            hits.push(Region::new(close, Hit::EndAssetSearch, "End the search"));
        }
        self.paint_way(ctx, area, around, hits);
    }

    /// The folders above the one that is shown, from the project on. Without room the first ones are left out.
    fn paint_way(&self, ctx: &mut Paint<'_>, area: Rect, around: &Around<'_>, hits: &mut Vec<Region>) {
        let (t, font) = (ctx.theme, ctx.font);
        let edge = Rect::new(area.x, area.center().y - space::INNER, line::THIN, space::INNER * 2.0);
        ctx.canvas.fill_rect(edge, t.line());
        let from = edge.right() + space::STEP;
        let room = area.right() - from;
        let way = way_to(&self.project, &self.folder);
        let wide = |name: &str| font.measure(name, text::NAME).x;
        let apart = wide("/") + space::NEAR * 2.0;
        let mut left_out = 0;
        while left_out + 1 < way.len() && way[left_out..].iter().map(|(_, name)| wide(name) + apart).sum::<f32>() - apart > room {
            left_out += 1;
        }
        let mut x = from;
        for (at, (path, name)) in way.iter().enumerate().skip(left_out) {
            if at > left_out {
                parts::word_in_middle(ctx.canvas, font, Rect::new(x, area.y, apart, area.height), "/", text::NAME, t.quiet());
                x += apart;
            }
            let place = Rect::new(x, area.y, wide(name).min((area.right() - x).max(0.0)), area.height);
            let is_last = at + 1 == way.len();
            let ink = if is_last || around.is_over(place) { t.ink() } else { t.quiet() };
            x = parts::word(ctx.canvas, font, place, name, text::NAME, ink);
            if !is_last {
                hits.push(Region::new(place, Hit::AssetWay((*path).into()), format!("Go to {name}")));
            }
        }
    }

    pub(super) fn paint_assets(&self, ctx: &mut Paint<'_>, body: Rect, around: &Around<'_>, hits: &mut Vec<Region>) {
        let (t, font) = (ctx.theme, ctx.font);
        let shown = self.shown();
        let grid = Grid::new(self.size, shown.len(), body.size(), t.rows().list);
        if shown.is_empty() {
            let said = if self.files.is_empty() { "The project has no files yet" } else { "Nothing here has that name or is of that kind" };
            parts::word(ctx.canvas, font, Rect::new(body.x, body.y, body.width, height::BUTTON), said, text::NAME, t.quiet());
            return;
        }
        let offset = self.offset.min(grid.overflow(shown.len(), body.height));
        let mut again = false;
        self.bare.borrow_mut().clear();
        // A line around a chosen card reaches over it.
        let inside = Rect::new(body.x - line::MARK, body.y, body.width + line::MARK * 2.0, body.height);
        ctx.canvas.clipped(inside, |canvas| {
            for (at, card) in shown.iter().enumerate().skip(grid.first(offset)) {
                let place = grid.place(body, at, offset);
                if place.y > body.bottom() {
                    break;
                }
                let Some(visible) = place.intersection(body) else { continue };
                let mut brush = Brush { canvas, font, t, body, visible, is_over: around.is_over(visible), around };
                match card {
                    Card::Folder { path, count } => {
                        let is_chosen = self.chosen_folder.as_ref() == Some(path);
                        let name = path.rsplit('/').next().unwrap_or_default();
                        let said = counted(*count, "file");
                        if grid.is_list {
                            brush.row(place, is_chosen, name, "", &said, |brush, spot| {
                                parts::sign(brush.canvas, spot, Icon::GROUP, icon::USUAL, brush.t.quiet());
                            });
                        } else {
                            let picture = brush.card(place, is_chosen, name, &said, false);
                            let px = (picture.height * card::SIGN).round();
                            parts::sign(brush.canvas, picture, Icon::GROUP, px, brush.t.quiet());
                            brush.edge(picture, is_chosen);
                        }
                        let hint = format!("{path}, {said}. Twice opens it");
                        hits.push(Region::new(visible, Hit::AssetFolder(Rc::clone(path)), hint));
                    }
                    Card::File { file, is_below } => {
                        again |= self.paint_file(&mut brush, place, grid.is_list, *file, *is_below, hits);
                    }
                }
            }
        });
        self.look_ahead(around.thumbs, &shown);
        if again || !self.bare.borrow().is_empty() {
            ctx.redraw_after(0.05);
        }
        // Frames are asked for only while a card acts.
        if let Some(acting) = &self.performer {
            ctx.redraw_after(acting.wait());
        }
    }

    /// When all models on show have their thumbnails, the others of the folder get theirs, a few at a time.
    fn look_ahead(&self, thumbs: &ThumbCache, shown: &[Card]) {
        let (mut bare, list) = (self.bare.borrow_mut(), self.shown.borrow());
        let Some(list) = list.as_ref().filter(|list| !list.is_full.get() && bare.is_empty() && !self.clips.is_looking()) else { return };
        let files = shown.iter().filter_map(|card| match card {
            Card::File { file, .. } if self.rows[*file].category == Some(Category::Models) => Some(&self.files[*file]),
            _ => None,
        });
        let without = files.filter(|path| !self.notes.contains_key(*path) && matches!(thumbs.of(path), Thumb::Icon));
        bare.extend(without.take(AHEAD).cloned());
        list.is_full.set(bare.is_empty());
    }

    /// The card or the row of a file. Answers whether another frame is wanted, for a model whose thumbnail is still to be made.
    fn paint_file(&self, brush: &mut Brush<'_, '_>, place: Rect, is_list: bool, file: usize, is_below: bool, hits: &mut Vec<Region>) -> bool {
        let (row, path) = (&self.rows[file], &self.files[file]);
        let thumb = brush.around.thumbs.of(path);
        let mut again = false;
        if matches!(thumb, Thumb::Icon) && row.category == Some(Category::Models) && !self.notes.contains_key(path) {
            again = true;
            // One of animations has no thumbnail, and would be read for nothing.
            if !self.clips.is_looking() {
                self.bare.borrow_mut().push(path.clone());
            }
        }
        let is_chosen = self.selected == Some(file);
        let said = says(self, file, &thumb);
        let is_wrong = self.reasons.contains_key(path) || matches!(thumb, Thumb::Missing(_));
        let acting = self.performer.as_ref().filter(|acting| acting.path == *path);
        let maps = self.badge(file);
        let chip = if is_list {
            let mut place = place;
            if is_below {
                (place.x, place.width) = (place.x + space::STEP, (place.width - space::STEP).max(0.0));
            }
            // The whole way to it is only said where files of several folders stand together.
            let folder = if self.is_flat() { row.relative.rsplit_once('/').map_or("", |(folder, _)| folder) } else { "" };
            let end = brush.row(place, is_chosen, &row.short, folder, &said, |brush, spot| match acting {
                Some(acting) => acting.paint(brush.canvas, spot),
                None => thumbs::paint(brush.canvas, brush.t, spot, &thumb, path, false, 1.0),
            });
            maps.map(|(said, is_open)| (parts::badge(brush.canvas, brush.font, brush.t, end - space::GAP, place.center().y - height::BADGE * 0.5, &said), is_open))
        } else {
            let picture = brush.card(place, is_chosen, &row.short, &said, is_below);
            let room = picture.expand(-space::INNER);
            match (&thumb, acting) {
                (_, Some(acting)) => acting.paint(brush.canvas, room),
                // A surface fills its card, as it fills whatever has it.
                (Thumb::Ready(shot), _) if row.category == Some(Category::Textures) => brush.fill(picture, shot),
                (Thumb::Ready(shot), _) => thumbs::paint_shot(brush.canvas, room, shot, 1.0),
                (thumb, _) => {
                    let ink = row.kind.color(brush.t);
                    let ink = if matches!(thumb, Thumb::Loading) { ink.with_alpha(OFF) } else { ink };
                    row.kind.paint(brush.canvas, picture, (picture.height * card::SIGN).round(), ink);
                }
            }
            brush.edge(picture, is_chosen);
            if is_wrong {
                let spot = Rect::new(picture.x + space::NEAR, picture.y + space::NEAR, icon::USUAL, icon::USUAL);
                parts::sign(brush.canvas, spot, Icon::WARNING, icon::USUAL, brush.t.held());
            }
            maps.map(|(said, is_open)| {
                (parts::badge(brush.canvas, brush.font, brush.t, picture.right() - space::NEAR, picture.y + space::NEAR, &said), is_open)
            })
        };
        let hint: Hint = match thumb {
            Thumb::Missing(reason) => reason.into(),
            _ => Rc::clone(self.reasons.get(path).unwrap_or(&row.relative)).into(),
        };
        hits.push(Region::new(brush.visible, Hit::Asset(file), hint));
        if let Some((area, Some(is_open))) = chip
            && let Some(area) = area.intersection(brush.body)
        {
            let does = if is_open { "Hide" } else { "Show" };
            let textures = counted(row.textures.len(), "texture");
            hits.push(Region::new(area, Hit::AssetFold(file), format!("{does} the {textures} of this model")));
        }
        again
    }

    /// What stands on the thumbnail: how many textures a model has, and whether they are on show, or the maps of a sprite.
    fn badge(&self, file: usize) -> Option<(String, Option<bool>)> {
        let row = &self.rows[file];
        if !row.textures.is_empty() && self.category != Category::Textures {
            let is_open = self.unfolded.contains(&self.files[file]);
            return Some((counted(row.textures.len(), "map"), Some(is_open)));
        }
        let maps = MAP_ENDINGS.iter().enumerate().filter(|(bit, _)| row.maps & (1 << bit) != 0);
        let maps = maps.map(|(_, (_, badge))| *badge).collect::<Vec<_>>().join("  ");
        (!maps.is_empty()).then_some((maps, None))
    }
}

/// What a card or a row is drawn with.
struct Brush<'c, 'a> {
    canvas: &'c mut Canvas,
    font: &'c Font,
    t: &'c horizon_ui::Theme,
    body: Rect,
    /// The part of it that is in sight.
    visible: Rect,
    is_over: bool,
    around: &'c Around<'a>,
}

impl Brush<'_, '_> {
    /// The ground of the thumbnail and the two lines below it. Answers with where the thumbnail is.
    fn card(&mut self, place: Rect, is_chosen: bool, name: &str, said: &str, is_below: bool) -> Rect {
        let t = self.t;
        let picture = Rect::new(place.x, place.y, place.width, place.height - card::WORDS);
        let ground = if self.is_over {
            t.filled()
        } else if is_below {
            t.field()
        } else {
            t.card()
        };
        self.canvas.rounded_rect(picture, corner::BUTTON, ground);
        let words = Rect::new(place.x + space::HAIR, picture.bottom() + space::TIGHT, place.width - space::HAIR * 2.0, card::WORDS - space::TIGHT);
        let first = Rect::new(words.x, words.y, words.width, (words.height * 0.5).round());
        let second = Rect::new(words.x, first.bottom(), words.width, words.height - first.height);
        // Its end says as much as its beginning, `rock_diffuse` and `rock_normal`.
        let name = middle_cut(self.font, name, text::NAME, first.width);
        parts::word(self.canvas, self.font, first, &name, text::NAME, if is_chosen { t.chosen_ink() } else { t.ink() });
        parts::word(self.canvas, self.font, second, said, text::SMALL, t.quiet());
        picture
    }

    /// The line around the thumbnail of the chosen one, over whatever is on it.
    fn edge(&mut self, picture: Rect, is_chosen: bool) {
        if is_chosen {
            self.canvas.stroke_rect(picture.expand(line::THIN), corner::BUTTON + line::THIN, line::MARK, self.t.accent);
        }
    }

    /// An image over all of the thumbnail, with what is too much of it left out on both sides.
    fn fill(&mut self, picture: Rect, shot: &Shot) {
        let image = shot.over(picture.width.max(picture.height) * self.canvas.pixel_scale());
        let size = image.size();
        let shown = picture.size() * (size.x / picture.width).min(size.y / picture.height);
        self.canvas.sprite(image, Rect::from_min_size((size - shown) * 0.5, shown), picture, horizon_core::Color::WHITE);
        parts::round_off(self.canvas, picture, corner::BUTTON, self.t.panel().with_alpha(1.0));
    }

    /// A line of the list: a small thumbnail, the name, the folder behind it, and at the right what it says of itself. Answers
    /// with where that begins.
    fn row(&mut self, place: Rect, is_chosen: bool, name: &str, folder: &str, said: &str, picture: impl FnOnce(&mut Self, Rect)) -> f32 {
        let t = self.t;
        parts::row(self.canvas, t, place, is_chosen, if self.is_over { 1.0 } else { 0.0 });
        let side = icon::USUAL + space::TIGHT;
        let spot = Rect::new(place.x + space::INNER, place.center().y - side * 0.5, side, side);
        picture(self, spot);
        let words = Rect::new(spot.right() + space::INNER, place.y, (place.right() - spot.right() - space::INNER * 2.0).max(0.0), place.height);
        let begins = parts::word_at_end(self.canvas, self.font, words, said, text::SIDE, t.quiet());
        let room = Rect::new(words.x, words.y, (begins - space::GAP - words.x).max(0.0), words.height);
        let name = middle_cut(self.font, name, text::NAME, room.width);
        let end = parts::word(self.canvas, self.font, room, &name, text::NAME, if is_chosen { t.chosen_ink() } else { t.ink() });
        let rest = Rect::new(end + space::GAP, room.y, (room.right() - end - space::GAP).max(0.0), room.height);
        if !folder.is_empty() && rest.width > space::APART {
            parts::word(self.canvas, self.font, rest, folder, text::SIDE, t.quiet());
        }
        begins
    }
}

/// What a file is and how a card names it.
pub(super) fn named(path: &std::path::Path) -> (Kind, Rc<str>) {
    let (kind, short) = kind_of(path);
    (kind, short.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fill_their_line_and_the_smallest_are_a_list() {
        for width in [300.0, 1252.0, 1892.0, 3812.0] {
            for size in [0.1, 0.3, USUAL, 0.8, 1.0] {
                let body = Rect::new(14.0, 40.0, width, 200.0);
                let grid = Grid::new(size, 60, body.size(), 27.0);
                let first = grid.place(body, 0, 0.0);
                let last = grid.place(body, grid.columns - 1, 0.0);
                assert_eq!(first.x, body.x);
                assert!(grid.columns == 1 || (last.right() - body.right()).abs() < 0.1, "{last:?} in {body:?}");
                assert!(grid.columns == 1 || grid.step.x - grid.size.x >= space::GAP - 0.1, "{grid:?}");
                assert!(grid.place(body, grid.columns, 0.0).y > first.bottom());
                assert!(grid.overflow(grid.columns * 9, body.height) > grid.overflow(grid.columns * 8, body.height));
            }
        }
        let room = Vec2::new(1892.0, 200.0);
        let usual = Grid::new(USUAL, 13, room, 27.0);
        assert_eq!((usual.columns, usual.size), (13, Vec2::new(card::WIDTH, card::PICTURE + card::WORDS)));
        // Six of them had half of the line for themselves and stayed small.
        let few = Grid::new(USUAL, 6, room, 27.0);
        assert!(few.size.x > usual.size.x * 1.3 && few.size.y <= room.y && few.overflow(6, room.y) == 0.0, "{few:?}");
        let list = Grid::new(0.0, 10, Vec2::new(500.0, 200.0), 27.0);
        assert!(list.is_list && list.overflow(10, 200.0) == 70.0);
        assert_eq!(list.first(54.0), 2);
    }

    #[test]
    fn the_way_to_a_folder_begins_at_the_project() {
        assert_eq!(way_to("places", ""), [("", "places")]);
        let way = [("", "places"), ("models", "models"), ("models/fern", "fern")];
        assert_eq!(way_to("places", "models/fern"), way);
    }
}
