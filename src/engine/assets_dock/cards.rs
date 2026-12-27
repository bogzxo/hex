//! The tab Assets: the folder it is in, the search and the kinds in the line of the tabs, and below it a card or a row for each
//! file. The thumbnail is the largest part of a card, the name stands below it without the ending that says what it is.

use std::rc::Rc;

use glam::Vec2;
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_ui::Paint;
use horizon_ui::controls::{crumbs, paint_crumbs};
use horizon_ui::lists::{CardFace, CardLayout, paint_cover};

use super::super::thumbs::{self, Shot, Thumb, ThumbCache, kind_of};
use super::super::{Hint, Hit, Region};
use super::{Around, AssetsDock, Card, Category, Clips, MAP_ENDINGS};
use horizon_ui::look::files::Kind;
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, OFF, State, card, height, icon, line, space, text};
use crate::words::counted;

const SLIDER: f32 = 84.0;
/// How many models that aren't on show get their thumbnails at a time.
const AHEAD: usize = 8;
/// The search takes no more room than this, and gives way down to that.
const SEARCH: [f32; 2] = [120.0, 300.0];
/// The least that is left for the names of the folders.
const FOLDERS: f32 = 90.0;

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
        let from = edge.right() + space::STEP - space::TIGHT;
        let room = Rect::new(from, area.y, (area.right() - from).max(0.0), area.height);
        let (paths, names): (Vec<_>, Vec<_>) = way_to(&self.project, &self.folder).into_iter().unzip();
        let shown = crumbs(font, text::NAME, &names, room);
        let over = shown.iter().find(|crumb| around.is_over(crumb.place)).and_then(|crumb| crumb.index);
        let last = names.len() - 1;
        paint_crumbs(ctx.canvas, font, t, text::NAME, &names, &shown, over.filter(|at| *at != last));
        for (at, place) in shown.iter().filter_map(|crumb| Some((crumb.index?, crumb.place))).filter(|(at, _)| *at != last) {
            hits.push(Region::new(place, Hit::AssetWay(paths[at].into()), format!("Go to {}", names[at])));
        }
    }

    pub(super) fn paint_assets(&self, ctx: &mut Paint<'_>, body: Rect, around: &Around<'_>, hits: &mut Vec<Region>) {
        let (t, font) = (ctx.theme, ctx.font);
        let shown = self.shown();
        let grid = CardLayout::new(self.size, shown.len(), body.size(), t.rows().list);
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
                let mut brush = Brush { canvas, font, t, body, visible, around };
                let is_over = around.is_over(visible);
                match card {
                    Card::Folder { path, count } => {
                        let is_chosen = self.chosen_folder.as_ref() == Some(path);
                        let name = path.rsplit('/').next().unwrap_or_default();
                        let said = counted(*count, "file");
                        let face = CardFace { name, says: &said, is_chosen, is_over, is_part: false };
                        if grid.is_list() {
                            face.paint_row(brush.canvas, font, t, place, "", |canvas, spot| {
                                parts::sign(canvas, spot, Icon::GROUP, icon::USUAL, t.quiet());
                            });
                        } else {
                            let picture = face.paint(brush.canvas, font, t, place);
                            let px = (picture.height * card::SIGN).round();
                            parts::sign(brush.canvas, picture, Icon::GROUP, px, t.quiet());
                            face.paint_edge(brush.canvas, t, picture);
                        }
                        let hint = format!("{path}, {said}. Twice opens it");
                        hits.push(Region::new(visible, Hit::AssetFolder(Rc::clone(path)), hint));
                    }
                    Card::File { file, is_below } => {
                        again |= self.paint_file(&mut brush, place, grid.is_list(), *file, *is_below, hits);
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
        let (font, t) = (brush.font, brush.t);
        let is_over = brush.around.is_over(brush.visible);
        let face = CardFace { name: &row.short, says: &said, is_chosen, is_over, is_part: is_below };
        let chip = if is_list {
            let mut place = place;
            if is_below {
                (place.x, place.width) = (place.x + space::STEP, (place.width - space::STEP).max(0.0));
            }
            // The whole way to it is only said where files of several folders stand together.
            let folder = if self.is_flat() { row.relative.rsplit_once('/').map_or("", |(folder, _)| folder) } else { "" };
            let end = face.paint_row(brush.canvas, font, t, place, folder, |canvas, spot| match acting {
                Some(acting) => acting.paint(canvas, spot),
                None => thumbs::paint(canvas, t, spot, &thumb, path, false, 1.0),
            });
            maps.map(|(said, is_open)| (parts::badge(brush.canvas, font, t, end - space::GAP, place.center().y - height::BADGE * 0.5, &said), is_open))
        } else {
            let picture = face.paint(brush.canvas, font, t, place);
            let room = picture.expand(-space::INNER);
            match (&thumb, acting) {
                (_, Some(acting)) => acting.paint(brush.canvas, room),
                // A surface fills its card, as it fills whatever has it.
                (Thumb::Ready(shot), _) if row.category == Some(Category::Textures) => {
                    let image = shot.over(picture.width.max(picture.height) * brush.canvas.pixel_scale());
                    paint_cover(brush.canvas, t, picture, image, t.panel());
                }
                (Thumb::Ready(shot), _) => thumbs::paint_shot(brush.canvas, room, shot, 1.0),
                (thumb, _) => {
                    let ink = row.kind.color(t);
                    let ink = if matches!(thumb, Thumb::Loading) { ink.with_alpha(OFF) } else { ink };
                    row.kind.paint(brush.canvas, picture, (picture.height * card::SIGN).round(), ink);
                }
            }
            face.paint_edge(brush.canvas, t, picture);
            if is_wrong {
                let spot = Rect::new(picture.x + space::NEAR, picture.y + space::NEAR, icon::USUAL, icon::USUAL);
                parts::sign(brush.canvas, spot, Icon::WARNING, icon::USUAL, t.held());
            }
            maps.map(|(said, is_open)| {
                (parts::badge(brush.canvas, font, t, picture.right() - space::NEAR, picture.y + space::NEAR, &said), is_open)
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
    around: &'c Around<'a>,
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
    fn the_way_to_a_folder_begins_at_the_project() {
        assert_eq!(way_to("places", ""), [("", "places")]);
        let way = [("", "places"), ("models", "models"), ("models/fern", "fern")];
        assert_eq!(way_to("places", "models/fern"), way);
    }
}
