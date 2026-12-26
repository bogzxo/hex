//! The tab Markers: the kinds and tags of the project on the left, and on the right every place of the scene or of the
//! whole project that has one, with what is wrong with it. A tag gets another name here, in every file that says it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use glam::Vec2;
use horizon::hidl::{Value, write_value};
use horizon::scene::EntityId;
use horizon_core::{Color, Rect};
use horizon_ui::Paint;

use super::assets_dock::{AssetsDock, Category};
use super::document::{Document, FileChange, unquote};
use super::markers3d::{color_of, paint_disc};
use super::project_names::{Listed, Renaming, What, why_no_name, with_tag, without_tag};
use super::{Button, Edit, EngineWorkspaceView, Hit, Region, icon, icon_button, label, pill, same_file, tags};

const ROW: f32 = 23.0;
const LEFT: f32 = 244.0;
const HEAD: f32 = 28.0;
const TITLES: f32 = 20.0;

/// Which places the list has.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Show {
    #[default]
    All,
    /// Those with something wrong.
    Wrong,
    Kind(String),
    Tag(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Press {
    Show(Show),
    /// Shows a kind in the view, or no longer.
    Eye(String),
    /// Lets clicks through a kind, or no longer.
    Lock(String),
    EditKind(String),
    RenameTag(String),
    DropTag(String),
    DeclareTag,
    Search,
    OfProject(bool),
    ChooseAll,
    MendAll,
    /// A line of the table, by its number among all rows.
    Row(usize),
    Mend(usize),
    /// Does what the bar with a new name asks about.
    Rename,
    Dismiss,
}

/// A place that has a kind or a tag.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    /// Itself, in the open 3D scene.
    pub id: Option<EntityId>,
    /// Its number in the open document, or that of the copy it comes with.
    pub index: Option<usize>,
    pub name: String,
    pub kind: Option<String>,
    pub tags: Vec<String>,
    pub fields: Vec<(String, String)>,
    /// Where it is when that isn't the open document: the file, and the names from the top.
    pub place: Option<(PathBuf, Vec<String>)>,
}

/// All of them, with what is counted.
#[derive(Default)]
pub(super) struct Listing {
    pub rows: Vec<Row>,
    of_kind: HashMap<String, usize>,
    of_tag: HashMap<String, usize>,
    /// What `@needs` asks for and the scene doesn't have, as a sentence.
    lacks: HashMap<String, String>,
}

/// Whether it is of the whole project, and the revisions of the document and of the names.
type Key = (bool, u64, u64);

/// Which rows are on show, and for what they were picked.
type Picked = Option<((Key, Show, String, u64), Rc<[usize]>)>;

#[derive(Default)]
pub(super) struct MarkerList {
    pub show: Show,
    pub of_project: bool,
    pub search: String,
    /// How far the left side is scrolled, and how far it can be.
    pub left: f32,
    pub left_over: Cell<f32>,
    listing: RefCell<(Option<Key>, Rc<Listing>)>,
    picked: RefCell<Picked>,
    /// A new name that was looked for, and waits for somebody to say yes.
    pub asked: Option<Renaming>,
    pub is_looking: bool,
    /// Where a choice with Shift begins.
    from: Option<usize>,
}

fn shown_value(value: &Value) -> String {
    match value {
        // The word of an enum is a text here.
        Value::String(text) if !text.is_empty() && !text.contains(' ') => text.clone(),
        value => write_value(value),
    }
}

impl EngineWorkspaceView {
    pub(super) fn listing(&self) -> Rc<Listing> {
        let key = (self.list.of_project, self.document.as_ref().map_or(0, Document::revision), self.names.revision);
        let mut held = self.list.listing.borrow_mut();
        if held.0 != Some(key) {
            let rows = if key.0 { Some(self.rows_of_project()) } else { self.rows_of_scene() };
            // The scene of the view is a moment behind the text.
            if let Some(rows) = rows {
                *held = (Some(key), Rc::new(self.counted(rows, !key.0)));
            }
        }
        Rc::clone(&held.1)
    }

    fn rows_of_scene(&self) -> Option<Vec<Row>> {
        let Some(document) = &self.document else { return Some(vec![]) };
        if !document.is_3d() {
            let listed = self.names.index.listed(document);
            return Some(listed.into_iter().flat_map(|(index, listed)| self.rows_of(listed, Some(index), None)).collect());
        }
        let held = self.view3d.borrow();
        let scene = held.as_ref()?.sight().scene;
        if !scene.is_up_to_date(document) {
            return None;
        }
        let mut rows = vec![];
        scene.each(&mut |node| {
            let Some(index) = scene.index_of(node.id) else { return };
            let kinds: Vec<_> = node.kinds().filter(|kind| self.names.index.kind(kind).is_some()).collect();
            if kinds.is_empty() && node.tags().is_empty() {
                return;
            }
            let is_own = scene.is_of_the_document(node.id);
            let row = |kind: Option<&str>| {
                let fields = kind.and_then(|kind| node.fields(kind)).into_iter();
                Row {
                    id: Some(node.id),
                    index: Some(index),
                    name: if is_own { node.name.into() } else { format!("{} / {}", document.entities[index].name, node.name) },
                    kind: kind.map(str::to_owned),
                    tags: node.tags().to_vec(),
                    fields: fields
                        .flat_map(|spec| &spec.properties)
                        .map(|(name, value)| (name.clone(), shown_value(value)))
                        .collect(),
                    place: None,
                }
            };
            if kinds.is_empty() {
                rows.push(row(None));
            }
            rows.extend(kinds.into_iter().map(|kind| row(Some(kind))));
        });
        Some(rows)
    }

    fn rows_of_project(&self) -> Vec<Row> {
        let index = &self.names.index;
        let open = self.document.as_ref().filter(|document| index.files.contains_key(&document.path));
        let mut rows = vec![];
        for (path, file) in &index.files {
            // What isn't saved yet counts as well.
            if let Some(document) = open.filter(|document| document.path == *path) {
                for (at, listed) in index.listed(document) {
                    rows.extend(self.rows_of(listed, Some(at), Some(path)));
                }
                continue;
            }
            for listed in &file.entities {
                rows.extend(self.rows_of(listed.clone(), None, Some(path)));
            }
        }
        rows
    }

    /// A row for each kind that an entity of a file has, or one if it only has tags.
    fn rows_of(&self, listed: Listed, index: Option<usize>, file: Option<&PathBuf>) -> Vec<Row> {
        let Listed { path, tags, kinds, .. } = listed;
        let place = file.map(|file| (file.clone(), path.clone()));
        let name = path.last().cloned().unwrap_or_default();
        let row = |kind: Option<String>, fields: Vec<(String, String)>| Row {
            id: None,
            index,
            name: name.clone(),
            kind,
            tags: tags.clone(),
            fields: fields.into_iter().map(|(name, value)| (name, unquote(&value))).collect(),
            place: place.clone(),
        };
        let marked: Vec<_> = kinds.into_iter().filter(|mark| self.names.index.kind(&mark.kind).is_some()).collect();
        match marked.is_empty() {
            true if tags.is_empty() => vec![],
            true => vec![row(None, vec![])],
            false => marked.into_iter().map(|mark| row(Some(mark.kind), mark.fields)).collect(),
        }
    }

    fn counted(&self, rows: Vec<Row>, of_scene: bool) -> Listing {
        let mut listing = Listing { rows, ..Listing::default() };
        for row in &listing.rows {
            if let Some(kind) = &row.kind {
                *listing.of_kind.entry(kind.clone()).or_default() += 1;
            }
            for tag in &row.tags {
                *listing.of_tag.entry(tag.clone()).or_default() += 1;
            }
        }
        for kind in self.names.index.kinds.iter().map(|kind| &kind.kind).filter(|_| of_scene) {
            let Some(needs) = &kind.needs else { continue };
            let there = listing.rows.iter().filter(|row| row.kind.as_ref() == Some(&kind.name));
            let there = there.map(|row| row.fields.iter().find(|(name, _)| *name == needs.field).map(|(_, value)| &**value));
            if let Some(says) = kind.lacking(there) {
                listing.lacks.insert(kind.name.clone(), says);
            }
        }
        listing
    }

    /// The rows that the choice on the left and the search leave.
    pub(super) fn picked_rows(&self, listing: &Listing) -> Rc<[usize]> {
        let key = self.list.listing.borrow().0.unwrap_or_default();
        let key = (key, self.list.show.clone(), self.list.search.to_lowercase(), self.checks.revision);
        let mut held = self.list.picked.borrow_mut();
        if let Some((_, picked)) = held.as_ref().filter(|(of, _)| *of == key) {
            return Rc::clone(picked);
        }
        let has = |text: &str| text.to_lowercase().contains(&key.2);
        let is_found = |row: &Row| {
            key.2.is_empty()
                || has(&row.name)
                || row.kind.as_deref().is_some_and(has)
                || row.tags.iter().any(|tag| has(tag))
                || row.fields.iter().any(|(name, value)| has(name) || has(value))
                || row.place.as_ref().is_some_and(|(path, _)| has(&self.short_path(path)))
        };
        let is_shown = |row: &Row| match &self.list.show {
            Show::All => true,
            Show::Wrong => row.id.is_some_and(|id| !self.checks.of(id).is_empty()),
            Show::Kind(kind) => row.kind.as_ref() == Some(kind),
            Show::Tag(tag) => row.tags.contains(tag),
        };
        let rows = listing.rows.iter().enumerate();
        let picked: Rc<[usize]> = rows.filter(|(_, row)| is_shown(row) && is_found(row)).map(|(at, _)| at).collect();
        *held = Some((key, Rc::clone(&picked)));
        picked
    }

    pub(super) fn paint_markers(&self, ctx: &mut Paint<'_>, dock: Rect, hits: &mut Vec<Region>) {
        let body = AssetsDock::body(dock).expand(-4.0);
        let left = Rect::new(body.x + 4.0, body.y, LEFT.min(body.width * 0.4), body.height);
        let right = Rect::new(left.right() + 12.0, body.y, (body.right() - left.right() - 16.0).max(0.0), body.height);
        let listing = self.listing();
        self.paint_kinds(ctx, left, &listing, hits);
        ctx.canvas.fill_rect(Rect::new(left.right() + 5.0, body.y, 1.0, body.height), ctx.theme.hairline());
        if self.list.asked.is_some() || self.list.is_looking {
            self.paint_new_name(ctx, right, hits);
        } else {
            self.paint_places(ctx, right, &listing, hits);
        }
    }

    /// The left side: everything, what is wrong, the kinds and the tags.
    fn paint_kinds(&self, ctx: &mut Paint<'_>, area: Rect, listing: &Listing, hits: &mut Vec<Region>) {
        let t = ctx.theme;
        let index = &self.names.index;
        let keeps = &self.marks.borrow().keeps;
        let wrong = if self.list.of_project { 0 } else { self.checks.count() };
        let tall = (6 + index.kinds.len() + index.tags.len()) as f32 * ROW;
        self.list.left_over.set((tall - area.height).max(0.0));
        let top = area.y - self.list.left.min(self.list.left_over.get());
        let small = |ctx: &mut Paint<'_>, rect: Rect, seen: Rect, at: f32, name: &str, ink: Color, press: Press, hint: String, hits: &mut Vec<Region>| {
            let spot = Rect::new(rect.right() - 20.0 * (at + 1.0), rect.y, 20.0, rect.height - 1.0);
            let Some(seen) = spot.intersection(seen) else { return };
            let over = self.hover.is_some_and(|point| seen.contains(point));
            ctx.canvas.clipped(seen, |canvas| {
                icon(canvas, ctx.font, spot, name, "?", if over { t.text } else { ink });
            });
            hits.push(Region::new(seen, Hit::Listed(press), hint));
        };
        let (ink, hint) = match (wrong, self.checks.is_done()) {
            _ if self.list.of_project => (t.readable_muted(), "Only the open scene is checked"),
            (_, false) => (t.readable_muted(), "The scene is being looked through"),
            (0, _) => (t.readable_muted(), "Nothing is wrong with the markers of this scene"),
            _ => (t.warning(), "What is in a wall, below the ground, in the air or there twice"),
        };
        for (at, show, name, count, ink, hint) in [
            (0.0, Show::All, "Everything", listing.rows.len(), t.text, "Every place with a kind or a tag"),
            (1.0, Show::Wrong, "Something is wrong", wrong, ink, hint),
        ] {
            let rect = Rect::new(area.x, top + at * ROW, area.width, ROW);
            if let Some(seen) = rect.intersection(area) {
                self.paint_line(ctx, (rect, seen), show, name, count, ink, hint.into(), 0.0, 8.0, hits);
            }
        }
        let muted = t.readable_muted();
        let heading = |ctx: &mut Paint<'_>, (rect, seen): (Rect, Option<Rect>), text: &str, hit: Hit, hint: &'static str, hits: &mut Vec<Region>| {
            let Some(seen) = seen else { return };
            ctx.canvas.clipped(seen, |canvas| {
                label(canvas, ctx.font, text, rect.x + 8.0, rect.y + 4.0, muted);
            });
            let plus = Rect::new(rect.right() - 20.0, rect.y, 20.0, rect.height - 1.0);
            let Some(seen) = plus.intersection(seen) else { return };
            let over = self.hover.is_some_and(|point| seen.contains(point));
            ctx.canvas.clipped(seen, |canvas| {
                icon(canvas, ctx.font, plus, "add", "+", if over { t.text } else { muted });
            });
            hits.push(Region::new(seen, hit, hint));
        };
        let first = Rect::new(area.x, top + 2.0 * ROW, area.width, ROW);
        heading(ctx, (first, first.intersection(area)), "Kinds", Hit::NewKind, "Make a new kind of marker", hits);
        let mut at = first.y + ROW;
        for kind in &index.kinds {
            let rect = Rect::new(area.x, at, area.width, ROW);
            at += ROW;
            let Some(seen) = rect.intersection(area) else { continue };
            let name = &kind.kind.name;
            let marker = &kind.kind.marker;
            let count = listing.of_kind.get(name).copied().unwrap_or(0);
            let lacks = listing.lacks.get(name);
            let is_asked = index.asks_kind(name);
            let (is_hidden, is_locked) = (keeps.hidden.contains(name), keeps.locked.contains(name));
            let ink = if lacks.is_some() { t.warning() } else if is_hidden || !is_asked { muted } else { t.text };
            let hint = match lacks {
                Some(lacks) => format!("{lacks}. Twice opens the kind"),
                None if !is_asked => format!("No script asks for {name}. Twice opens the kind"),
                None => format!("{name}. Twice opens the kind"),
            };
            self.paint_line(ctx, (rect, seen), Show::Kind(name.clone()), name, count, ink, hint, 60.0, 28.0, hits);
            ctx.canvas.clipped(seen, |canvas| {
                let disc = Rect::new(rect.x + 7.0, rect.y + 3.0, 16.0, 16.0);
                paint_disc(canvas, ctx.font, disc, Some(marker.icon), color_of(marker.color), false);
            });
            let soft = muted.with_alpha(0.55);
            let eye = if is_hidden { "eye-closed" } else { "eye" };
            let hint = if is_hidden { "Show them in the viewport" } else { "Hide them in the viewport" };
            let ink = if is_hidden { t.text } else { soft };
            small(ctx, rect, seen, 1.0, eye, ink, Press::Eye(name.clone()), hint.into(), hits);
            let hint = if is_locked { "Let clicks choose them" } else { "Let clicks go through them" };
            let ink = if is_locked { t.text } else { soft };
            let lock = if is_locked { "lock" } else { "unlock" };
            small(ctx, rect, seen, 0.0, lock, ink, Press::Lock(name.clone()), hint.into(), hits);
            small(ctx, rect, seen, 2.0, "edit", soft, Press::EditKind(name.clone()), format!("Change {name}"), hits);
        }
        let head = Rect::new(area.x, at, area.width, ROW);
        heading(ctx, (head, head.intersection(area)), "Tags", Hit::Listed(Press::DeclareTag), "Make a new tag", hits);
        at += ROW;
        for tag in &index.tags {
            let rect = Rect::new(area.x, at, area.width, ROW);
            at += ROW;
            let Some(seen) = rect.intersection(area) else { continue };
            let (places, scripts) = index.uses(tag);
            let count = listing.of_tag.get(tag).copied().unwrap_or(0);
            let is_asked = index.asks_tag(tag);
            let hint = if is_asked {
                format!("{tag}: {places} in scenes and prefabs, {scripts} in scripts")
            } else {
                format!("No script asks for {tag}. {places} in scenes and prefabs")
            };
            let ink = if is_asked { t.text } else { muted };
            self.paint_line(ctx, (rect, seen), Show::Tag(tag.clone()), tag, count, ink, hint, 40.0, 8.0, hits);
            let soft = muted.with_alpha(0.55);
            let hint = format!("Rename {tag} in every file");
            small(ctx, rect, seen, 1.0, "edit", soft, Press::RenameTag(tag.clone()), hint, hits);
            if places + scripts + count == 0 {
                let hint = format!("Take {tag} out of the project. Nothing has it");
                small(ctx, rect, seen, 0.0, "trash", soft, Press::DropTag(tag.clone()), hint, hits);
            }
        }
    }

    /// A line of the left side with its count. `room` is kept free at its end.
    #[allow(clippy::too_many_arguments)]
    fn paint_line(
        &self,
        ctx: &mut Paint<'_>,
        (rect, seen): (Rect, Rect),
        show: Show,
        name: &str,
        count: usize,
        ink: Color,
        hint: String,
        room: f32,
        indent: f32,
        hits: &mut Vec<Region>,
    ) {
        let t = ctx.theme;
        let over = self.hover.is_some_and(|point| seen.contains(point));
        ctx.canvas.clipped(seen, |canvas| {
            let back = Rect::new(rect.x, rect.y, rect.width, rect.height - 1.0);
            if self.list.show == show {
                canvas.rounded_rect(back, 4.0, t.accent_tint());
            } else if over {
                canvas.rounded_rect(back, 4.0, t.hover);
            }
            let count = count.to_string();
            let end = rect.right() - room - ctx.font.measure(&count, 13.0).x - 6.0;
            label(canvas, ctx.font, &count, end, rect.y + 3.0, t.readable_muted());
            let name_area = Rect::new(rect.x + indent, rect.y, (end - rect.x - indent - 6.0).max(0.0), rect.height);
            canvas.clipped(name_area, |canvas| label(canvas, ctx.font, name, name_area.x, rect.y + 3.0, ink));
        });
        hits.push(Region::new(seen, Hit::Listed(Press::Show(show)), hint));
    }

    /// The table with its search and buttons.
    fn paint_places(&self, ctx: &mut Paint<'_>, area: Rect, listing: &Listing, hits: &mut Vec<Region>) {
        let t = ctx.theme;
        let picked = self.picked_rows(listing);
        let muted = t.readable_muted();
        let search = Rect::new(area.x, area.y, (area.width * 0.28).clamp(80.0, 260.0), 23.0);
        ctx.canvas.rounded_rect(search, 4.0, t.sunken());
        ctx.canvas.clipped(search, |canvas| {
            let (text, ink) =
                if self.list.search.is_empty() { ("Search places", muted) } else { (&*self.list.search, t.text) };
            label(canvas, ctx.font, text, search.x + 7.0, search.y + 3.0, ink);
        });
        hits.push(Region::new(search, Hit::Listed(Press::Search), "Search names, kinds, tags and values"));
        let mut x = search.right() + 8.0;
        for (of_project, title, hint) in [
            (false, "This scene", "The places of the open scene, with those that its prefabs bring"),
            (true, "Whole project", "The places of every scene and prefab"),
        ] {
            let rect = Rect::new(x, area.y, ctx.font.measure(title, 13.0).x + 16.0, 23.0);
            pill(ctx, rect, title, self.list.of_project == of_project);
            hits.push(Region::new(rect, Hit::Listed(Press::OfProject(of_project)), hint));
            x = rect.right() + 3.0;
        }
        x += 6.0;
        let fixable = |row: &Row| row.id.is_some_and(|id| self.checks.of(id).iter().any(|fault| fault.fix().is_some()));
        let wrong = picked.iter().filter(|at| self.checks.count() > 0 && fixable(&listing.rows[**at])).count();
        let choose = format!("Choose all {}", picked.len());
        let buttons = [
            (Press::ChooseAll, choose, "Choose every place on show, to change them together", !self.list.of_project && !picked.is_empty()),
            (Press::MendAll, format!("Fix {wrong}"), "Set them on the ground, move them out of walls and apart", wrong > 0),
        ];
        for (press, title, hint, _) in buttons.into_iter().filter(|button| button.3) {
            let rect = Rect::new(x, area.y, ctx.font.measure(&title, 13.0).x + 18.0, 23.0);
            let over = self.hover.is_some_and(|point| rect.contains(point));
            icon_button(ctx, rect, None, &title, Button::Secondary, over);
            hits.push(Region::new(rect, Hit::Listed(press), hint));
            x = rect.right() + 5.0;
        }
        if self.is_3d() {
            let title = "Place";
            let rect = Rect::new(x, area.y, ctx.font.measure(title, 13.0).x + 37.0, 23.0);
            let over = self.hover.is_some_and(|point| rect.contains(point));
            let look = if self.places_marks() { Button::On } else { Button::Secondary };
            icon_button(ctx, rect, Some(("location", "M")), title, look, over);
            hits.push(Region::new(rect, Hit::PlaceMarks, "Put down markers in the viewport (M)"));
        }

        let widths = [0.24, 0.2, 0.15, 0.17, 0.24].map(|share| share * area.width);
        let titles = ["Name", if self.list.of_project { "File" } else { "Check" }, "Kind", "Tags", "Values"];
        let mut x = area.x;
        for (title, width) in titles.into_iter().zip(widths) {
            label(ctx.canvas, ctx.font, title, x + 7.0, area.y + HEAD, muted);
            x += width;
        }
        let table = Rect::new(area.x, area.y + HEAD + TITLES, area.width, (area.height - HEAD - TITLES).max(0.0));
        self.dock.over.set((picked.len() as f32 * ROW - table.height).max(0.0));
        if picked.is_empty() {
            let says = match &self.list.show {
                _ if !self.list.search.is_empty() => "Nothing has that name, kind, tag or value",
                Show::Wrong => "Nothing is wrong here",
                _ if self.names.index.kinds.is_empty() => {
                    "There is no kind of marker yet. The plus beside Kinds makes one, with an icon, a color and values"
                }
                _ => "Nothing here yet. Press M in the viewport and click where one belongs",
            };
            ctx.canvas.clipped(table, |canvas| label(canvas, ctx.font, says, table.x + 7.0, table.y + 8.0, muted));
            return;
        }
        let offset = self.dock.offset.min(self.dock.over.get());
        let chosen: std::collections::HashSet<usize> = self.chosen().into_iter().collect();
        let first = (offset / ROW) as usize;
        for (line, &at) in picked.iter().enumerate().skip(first) {
            let rect = Rect::new(table.x, table.y + line as f32 * ROW - offset, table.width, ROW);
            if rect.y > table.bottom() {
                break;
            }
            let Some(seen) = rect.intersection(table) else { continue };
            let row = &listing.rows[at];
            let over = self.hover.is_some_and(|point| seen.contains(point));
            let is_chosen = row.index.is_some_and(|index| chosen.contains(&index));
            let faults = row.id.map(|id| self.checks.of(id)).unwrap_or_default();
            hits.push(Region::new(seen, Hit::Listed(Press::Row(at)), "Twice goes there"));
            ctx.canvas.clipped(seen, |canvas| {
                let back = Rect::new(rect.x, rect.y, rect.width, rect.height - 1.0);
                if is_chosen {
                    canvas.rounded_rect(back, 4.0, t.accent.with_alpha(0.28));
                } else if over {
                    canvas.rounded_rect(back, 4.0, t.hover);
                }
                let kind = row.kind.as_ref().and_then(|kind| self.names.index.kind(kind));
                let mut x = rect.x;
                let mut text = |canvas: &mut horizon_graphics::Canvas, column: usize, indent: f32, text: &str, ink: Color| {
                    let cell = Rect::new(x, rect.y, widths[column] - 6.0, rect.height);
                    canvas.clipped(cell, |canvas| label(canvas, ctx.font, text, cell.x + 7.0 + indent, rect.y + 3.0, ink));
                    x += widths[column];
                };
                if let Some(kind) = kind {
                    let disc = Rect::new(rect.x + 5.0, rect.y + 3.0, 16.0, 16.0);
                    paint_disc(canvas, ctx.font, disc, Some(kind.kind.marker.icon), color_of(kind.kind.marker.color), false);
                }
                text(canvas, 0, 20.0, &row.name, t.text);
                match (&row.place, faults) {
                    (Some((path, _)), _) => text(canvas, 1, 0.0, &self.short_path(path), muted),
                    (None, []) => text(canvas, 1, 0.0, "", muted),
                    (None, [fault]) => text(canvas, 1, 0.0, &fault.short(), t.warning()),
                    (None, [fault, rest @ ..]) => {
                        text(canvas, 1, 0.0, &format!("{}, and {} more", fault.short(), rest.len()), t.warning());
                    }
                }
                text(canvas, 2, 0.0, row.kind.as_deref().unwrap_or_default(), t.text);
                let mut at = Vec2::new(rect.x + widths[0] + widths[1] + widths[2] + 5.0, rect.y + 1.0);
                let end = at.x + widths[3] - 8.0;
                let cell = Rect::new(at.x, rect.y, (end - at.x).max(0.0), rect.height);
                canvas.clipped(cell, |canvas| {
                    for tag in &row.tags {
                        at.x += tags::chip(canvas, ctx.font, t, at, tag) + 3.0;
                    }
                });
                text(canvas, 3, 0.0, "", muted);
                let values: Vec<_> = row.fields.iter().map(|(name, value)| format!("{name} {value}")).collect();
                text(canvas, 4, 0.0, &values.join(",  "), muted);
            });
            if let Some(fault) = faults.first() {
                let cell = Rect::new(rect.x + widths[0], rect.y, widths[1], rect.height);
                if let Some(seen) = cell.intersection(table) {
                    let press = if fault.fix().is_some() { Press::Mend(at) } else { Press::Row(at) };
                    hits.push(Region::new(seen, Hit::Listed(press), fault.says()));
                }
            }
        }
    }

    /// What a new name would change, before anything is written.
    fn paint_new_name(&self, ctx: &mut Paint<'_>, area: Rect, hits: &mut Vec<Region>) {
        let t = ctx.theme;
        let muted = t.readable_muted();
        let Some(asked) = &self.list.asked else {
            label(ctx.canvas, ctx.font, "The files of the project are being looked through\u{2026}", area.x + 7.0, area.y + 4.0, muted);
            return;
        };
        let title = asked.title();
        label(ctx.canvas, ctx.font, &title, area.x + 7.0, area.y + 4.0, t.text);
        let mut x = area.x + ctx.font.measure(&title, 13.0).x + 20.0;
        let says = asked.says();
        label(ctx.canvas, ctx.font, &says, x, area.y + 4.0, muted);
        x += ctx.font.measure(&says, 13.0).x + 16.0;
        for (press, title, look, hint) in [
            (Press::Rename, "Rename", Button::Go, "Writes all these files. One undo takes it back"),
            (Press::Dismiss, "Leave it", Button::Secondary, "Nothing is changed"),
        ] {
            let rect = Rect::new(x, area.y, ctx.font.measure(title, 13.0).x + 22.0, 24.0);
            let over = self.hover.is_some_and(|point| rect.contains(point));
            icon_button(ctx, rect, None, title, look, over);
            hits.push(Region::new(rect, Hit::Listed(press), hint));
            x = rect.right() + 6.0;
        }
        let table = Rect::new(area.x, area.y + HEAD + 4.0, area.width, (area.height - HEAD - 4.0).max(0.0));
        let places = asked.places.iter().map(|(path, count)| {
            (self.short_path(path), format!("{count} place{}", if *count == 1 { "" } else { "s" }), t.text)
        });
        let left = asked.left.iter().map(|path| {
            (self.short_path(path), "stays as it is, since it may mean something else there".to_owned(), t.warning())
        });
        let lines: Vec<_> = left.chain(places).collect();
        self.dock.over.set((lines.len() as f32 * ROW - table.height).max(0.0));
        let offset = self.dock.offset.min(self.dock.over.get());
        ctx.canvas.clipped(table, |canvas| {
            for (line, (path, says, ink)) in lines.iter().enumerate() {
                let y = table.y + line as f32 * ROW - offset;
                if y + ROW < table.y || y > table.bottom() {
                    continue;
                }
                label(canvas, ctx.font, path, table.x + 7.0, y + 3.0, *ink);
                label(canvas, ctx.font, says, table.x + 7.0 + (table.width * 0.45).min(360.0), y + 3.0, muted);
            }
        });
    }

    /// Something in the tab was pressed.
    pub(super) fn press_listed(&mut self, press: Press, double: bool) {
        match press {
            Press::Show(Show::Kind(kind)) if double => self.edit_kind(&kind),
            Press::Show(Show::Tag(tag)) if double => self.rename_tag(tag),
            Press::Show(show) => {
                self.list.show = show;
                self.dock.offset = 0.0;
            }
            Press::Eye(kind) => self.keep_kind(kind, |keeps| &mut keeps.hidden),
            Press::Lock(kind) => self.keep_kind(kind, |keeps| &mut keeps.locked),
            Press::EditKind(kind) => self.edit_kind(&kind),
            Press::RenameTag(tag) => self.rename_tag(tag),
            Press::DropTag(tag) => {
                let result = self.drop_tag(&tag);
                self.result(result);
            }
            Press::DeclareTag => self.begin_edit(Edit::DeclareTag, String::new()),
            Press::Search => self.begin_edit(Edit::Find, self.list.search.clone()),
            Press::OfProject(of_project) => {
                self.list.of_project = of_project;
                self.dock.offset = 0.0;
            }
            Press::ChooseAll => {
                let listing = self.listing();
                let mut chosen: Vec<_> = self.picked_rows(&listing).iter().filter_map(|at| listing.rows[*at].index).collect();
                chosen.dedup();
                self.choose(chosen);
            }
            Press::MendAll => {
                let listing = self.listing();
                let ids: Vec<_> = self.picked_rows(&listing).iter().filter_map(|at| listing.rows[*at].id).collect();
                self.mend_marks(&ids);
            }
            Press::Mend(at) => {
                let id = self.listing().rows.get(at).and_then(|row| row.id);
                self.mend_marks(&id.into_iter().collect::<Vec<_>>());
            }
            Press::Row(at) => self.press_row(at, double),
            Press::Rename => {
                if let Some(asked) = self.list.asked.take() {
                    let result = self.apply_new_name(asked);
                    self.result(result);
                }
            }
            Press::Dismiss => self.list.asked = None,
        }
    }

    fn keep_kind(&mut self, kind: String, of: impl Fn(&mut super::markers3d::Keeps) -> &mut std::collections::HashSet<String>) {
        let set = of(&mut self.marks.get_mut().keeps);
        if !set.remove(&kind) {
            set.insert(kind);
        }
        self.keep_marks();
    }

    fn press_row(&mut self, at: usize, double: bool) {
        let listing = self.listing();
        let Some(row) = listing.rows.get(at) else { return };
        let Some(index) = row.index else {
            if double && let Some((path, names)) = row.place.clone() {
                self.go_to_place(path, &names);
            }
            return;
        };
        if self.shift
            && let Some(from) = self.list.from
        {
            let picked = self.picked_rows(&listing);
            let of = |wanted: usize| picked.iter().position(|at| *at == wanted);
            if let (Some(a), Some(b)) = (of(from), of(at)) {
                let mut chosen: Vec<_> =
                    picked[a.min(b)..=a.max(b)].iter().filter_map(|at| listing.rows[*at].index).filter(|one| *one != index).collect();
                chosen.push(index);
                self.choose(chosen);
            }
            return;
        }
        self.list.from = Some(at);
        if self.primary {
            self.choose_also(index);
        } else {
            self.select(Some(index));
        }
        self.reveal(index);
        if double {
            self.fly_to(row.id, index);
        }
    }

    /// Opens another document and shows one of its entities.
    fn go_to_place(&mut self, path: PathBuf, names: &[String]) {
        self.load(path.clone());
        let Some(document) = self.document.as_ref().filter(|document| document.path == path) else { return };
        let Some(index) = document.at_path(names) else { return };
        self.select(Some(index));
        self.reveal(index);
        self.goes_to = Some(index);
    }

    /// Moves the view to a place.
    pub(super) fn fly_to(&mut self, id: Option<EntityId>, index: usize) {
        let area = self.view_area.get();
        let Some(document) = &self.document else { return };
        if !document.is_3d() {
            self.viewport.frame(area, document, Some(index));
            return;
        }
        let of_mark = id.and_then(|id| self.marks.get_mut().all().find(|(mark, _)| mark.id == id).map(|(_, place)| place.translation));
        let Some(view) = self.view3d.get_mut() else { return };
        match of_mark {
            // A figure is seen as a whole, and a bit of what is around it.
            Some(at) => {
                let middle = glam::Vec3::from(at) + glam::Vec3::Y * 0.9;
                view.stage.eye.frame(middle - glam::Vec3::splat(1.6), middle + glam::Vec3::splat(1.6), area.size());
            }
            None => view.frame(Some(index), area.size()),
        }
    }

    pub(super) fn rename_tag(&mut self, tag: String) {
        self.begin_edit(Edit::Rename(What::Tag, tag.clone()), tag);
    }

    /// Starts to look for all that has to change for a new name.
    pub(super) fn look_for_name(&mut self, what: What, from: &str, to: &str) -> Result<(), String> {
        if from == to {
            return Ok(());
        }
        if let Some(why) = why_no_name(to) {
            return Err(why);
        }
        if self.is_preview() {
            return Err("Keep Changes or stop the preview first.".into());
        }
        let Some(root) = self.project.clone().or_else(|| self.root.clone()) else { return Err("Open a project first.".into()) };
        let shown = self.document.as_ref().map(|document| (document.path.clone(), document.source.clone()));
        self.names.look_for(&root, &self.dock.files, shown, None, vec![(what, from.to_owned(), to.to_owned())]);
        (self.list.is_looking, self.list.asked) = (true, None);
        Ok(())
    }

    /// Writes a new name into every file, as one step back.
    pub(super) fn apply_new_name(&mut self, asked: Renaming) -> Result<(), String> {
        let is_shown = |change: &&FileChange| self.document.as_ref().is_some_and(|document| same_file(&document.path, &change.path));
        let shown = asked.changes.iter().find(is_shown).cloned();
        let others: Vec<_> = asked.changes.iter().filter(|change| Some(*change) != shown.as_ref()).cloned().collect();
        let was_clean = self.document.as_ref().is_some_and(|document| !document.dirty());
        self.write_with_files(others, |document| match &shown {
            Some(change) if change.before != document.source => Err("The open scene has changed in the meantime. Try it again.".into()),
            Some(change) => document.change_text(change.after.clone()),
            None => Ok(()),
        })?;
        // The other files are on the disk by now, so a scene that was saved goes along.
        if shown.is_some() && was_clean {
            self.save_aside();
        }
        for (what, from, to) in &asked.names {
            let keeps = &mut self.marks.get_mut().keeps;
            if *what == What::Kind {
                for set in [&mut keeps.hidden, &mut keeps.locked] {
                    if set.remove(from) {
                        set.insert(to.clone());
                    }
                }
                if keeps.last.as_ref() == Some(from) {
                    keeps.last = Some(to.clone());
                }
                self.keep_marks();
            }
            let was = [Show::Kind(from.clone()), Show::Tag(from.clone())];
            match (&self.list.show, what) {
                (show, What::Kind) if *show == was[0] => self.list.show = Show::Kind(to.clone()),
                (show, What::Tag) if *show == was[1] => self.list.show = Show::Tag(to.clone()),
                _ => {}
            }
        }
        self.names.forget();
        Ok(())
    }

    /// Declares a tag that nobody has yet.
    pub(super) fn declare_tag(&mut self, tag: &str) -> Result<(), String> {
        if let Some(why) = why_no_name(tag) {
            return Err(why);
        }
        let Some((path, before)) = self.project_manifest() else { return Err("There is no project.hor here.".into()) };
        let after = with_tag(&before, tag)?;
        if after == before {
            return Err(format!("There is a tag {tag} already."));
        }
        self.write_with_files(vec![FileChange { path, before, after }], |_| Ok(()))?;
        // It is the last one, and a low panel doesn't reach that far.
        self.list.left = f32::MAX;
        Ok(())
    }

    /// Takes a tag that nobody has out of the project.
    fn drop_tag(&mut self, tag: &str) -> Result<(), String> {
        let is_open = self.document.as_ref().is_some_and(|document| {
            document.entities.iter().any(|entity| tags::of(entity, &document.source).any(|one| one == tag))
        });
        if is_open || self.names.index.uses(tag) != (0, 0) {
            return Err(format!("{tag} is still in use."));
        }
        let Some((path, before)) = self.project_manifest() else { return Ok(()) };
        let after = without_tag(&before, tag);
        self.write_with_files(vec![FileChange { path, before, after }], |_| Ok(()))?;
        if self.list.show == Show::Tag(tag.into()) {
            self.list.show = Show::All;
        }
        Ok(())
    }

    /// Takes what the threads found, and looks through the scene as long as the tab is open. When to come back.
    pub(super) fn tick_names(&mut self) -> Option<f32> {
        let root = self.project.clone().or_else(|| self.root.clone());
        let is_new = self.names.poll(root.as_deref(), &self.dock.files);
        self.put_waiting();
        if let Some(found) = self.names.found() {
            self.list.is_looking = false;
            match found {
                Ok(renaming) if renaming.is_asked => self.list.asked = Some(renaming),
                Ok(renaming) => {
                    let result = self.apply_new_name(renaming);
                    self.result(result);
                }
                Err(why) => self.result(Err(why)),
            }
        }
        // The new scene has to be painted once before it can be shown.
        if let Some(index) = self.goes_to.take() {
            let is_ready = self.view3d.get_mut().as_ref().zip(self.document.as_ref()).is_none_or(|(view, document)| {
                !document.is_3d() || view.sight().scene.is_up_to_date(document)
            });
            if is_ready { self.fly_to(None, index) } else { self.goes_to = Some(index) }
        }
        let is_open = self.dock.tab == super::Tab::Markers && !self.list.of_project;
        let checks = is_open && self.is_3d() && self.check_marks();
        if is_new || self.names.is_busy() || checks || self.goes_to.is_some() { Some(0.03) } else { None }
    }

    /// The scroll wheel over the left side of the tab. Whether it was there.
    pub(super) fn scroll_kinds(&mut self, dock: Rect, at: Vec2, delta: f32) -> bool {
        if self.dock.tab != super::Tab::Markers || at.x > dock.x + LEFT.min(dock.width * 0.4) + 8.0 {
            return false;
        }
        let over = self.list.left_over.get();
        self.list.left = (self.list.left.min(over) - delta).clamp(0.0, over);
        true
    }

    /// Whether a file belongs to what the names are read from.
    pub(super) fn has_names(path: &std::path::Path) -> bool {
        matches!(Category::path(path), Some(Category::Scenes | Category::Prefabs | Category::Scripts | Category::Environments))
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use horizon_input::{InputEvent, Key};

    use super::super::marker_checks::Fault;
    use super::super::script_saved_tests::Shown;
    use super::*;

    const KINDS: &str = "enum Team { red, blue }\n\n/// Where a team begins.\n@marker(icon: person, color: 0x5AA9E6, shape: figure) \
        @needs(each: team)\ncomponent SpawnPoint {\n    team: Team = red,\n}\n";
    const RULES: &str = "// At night they come.\nbehaviour Rules {\n    on fixed_tick(dt) {\n        for point in world.all(SpawnPoint) {\n            \
        if night in point.entity.tags { print(point.entity.name); }\n        }\n    }\n}\n";
    const MAIN: &str = "scene 3d\n\nentity Floor {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (40, 1, 40) },\n}\n\n\
        entity North {\n    position: (0, 0, -8), // by the gate, at night\n    tags: [night, player],\n    SpawnPoint spawn {},\n}\n\n\
        entity High {\n    position: (4, 3, 0),\n    SpawnPoint spawn {},\n}\n\nentity Post: prefabs.post {\n    position: (-6, 0, 0),\n}\n\n\
        entity Lamp {\n    position: (1, 0, 1),\n    tags: [night],\n}\n";
    const POST: &str = "prefab 3d\n\nentity Post {\n    entity Stand {\n        position: (0, 0, 2),\n        tags: [night],\n        \
        SpawnPoint spawn {},\n    },\n}\n";
    const OTHER: &str = "scene 3d\n\nentity Far {\n    position: (9, 0, 9),\n    tags: [player],\n    SpawnPoint spawn {\n        \
        team: blue,\n    },\n}\n";
    const MANIFEST: &str = "project {\n    name: \"Night\",\n    tags: [player, night],\n}\n";
    const FILES: [(&str, &str); 6] = [
        ("project.hor", MANIFEST),
        ("scripts/Markers.hor", KINDS),
        ("scripts/Rules.hor", RULES),
        ("prefabs/post.prefab.hor", POST),
        ("scenes/Main.scene.hor", MAIN),
        ("scenes/Other.scene.hor", OTHER),
    ];

    /// A project on the disk with its first scene in a window that nobody sees.
    struct Project {
        root: PathBuf,
        shown: Shown,
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl Project {
        fn new(name: &str) -> Self {
            Self::with(name, MAIN)
        }

        fn with(name: &str, main: &str) -> Self {
            let root = std::env::temp_dir().join(format!("hex-marker-list-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for (file, text) in FILES {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, if file.contains("Main") { main } else { text }).unwrap();
            }
            let mut shown = Shown::new("scene 2d\nentity A {}\n");
            let view = shown.view_mut();
            view.set_workspace_data(Some(root.clone()), Some(root.join("scenes/Main.scene.hor")));
            view.dock.tab = super::super::Tab::Markers;
            let mut project = Self { root, shown };
            project.settle();
            project
        }

        /// Goes on until the names are read, the scene is looked through and everything is written.
        fn settle(&mut self) {
            let from = Instant::now();
            loop {
                self.shown.frame();
                self.shown.view().draw_3d(None, &mut horizon::Frame::default());
                let view = self.shown.view();
                let is_waiting = view.names.is_busy() || view.goes_to.is_some();
                if !is_waiting && (view.checks.is_done() || view.list.of_project) {
                    break;
                }
                assert!(from.elapsed() < Duration::from_secs(60), "it never comes to an end");
                std::thread::sleep(Duration::from_millis(5));
            }
            self.shown.view_mut().finish_saves();
            self.shown.frame();
        }

        fn view(&mut self) -> &mut EngineWorkspaceView {
            self.shown.view_mut()
        }

        fn press(&mut self, press: Press) {
            let area = self.shown.area(|hit| *hit == Hit::Listed(press.clone()));
            self.shown.click(area.center());
            self.shown.frame();
        }

        fn on_disk(&self) -> Vec<String> {
            FILES.iter().map(|(file, _)| std::fs::read_to_string(self.root.join(file)).unwrap()).collect()
        }

        /// The names of the rows on show.
        fn rows(&self) -> Vec<String> {
            let view = self.shown.view();
            let listing = view.listing();
            view.picked_rows(&listing).iter().map(|at| listing.rows[*at].name.clone()).collect()
        }

        fn at(&self, name: &str) -> usize {
            self.shown.view().listing().rows.iter().position(|row| row.name == name).unwrap()
        }

        fn faults(&self, name: &str) -> Vec<Fault> {
            let view = self.shown.view();
            view.checks.of(view.listing().rows[self.at(name)].id.unwrap()).to_vec()
        }
    }

    fn with_new_name(from: &str, to: &str) -> Vec<String> {
        // What only is said in a comment stays.
        let comments = [("At night", "At \0"), ("at night", "at \0")];
        let text = |text: &str| {
            let kept = comments.iter().fold(text.to_owned(), |text, (is, kept)| text.replace(is, kept));
            kept.replace(from, to).replace('\0', "night")
        };
        FILES.iter().map(|(_, all)| text(all)).collect()
    }

    #[test]
    fn the_list_has_every_place_and_what_is_wrong_with_it() {
        let mut project = Project::new("rows");
        assert_eq!(project.rows(), ["North", "High", "Post / Stand", "Lamp"]);
        assert!(matches!(project.faults("High")[..], [Fault::InAir(high)] if (high - 3.0).abs() < 0.01));
        assert!(project.faults("North").is_empty() && project.faults("Post / Stand").is_empty());
        let lacks = project.view().listing().lacks.clone();
        assert_eq!(lacks["SpawnPoint"], "No SpawnPoint here has team blue");

        for (search, wanted) in [("NIGHT", &["North", "Post / Stand", "Lamp"][..]), ("spawnp", &["North", "High", "Post / Stand"]), ("x", &[])] {
            project.view().list.search = search.into();
            assert_eq!(project.rows(), wanted, "{search}");
        }
        project.view().list.search.clear();
        project.press(Press::Show(Show::Wrong));
        assert_eq!(project.rows(), ["High"]);
        project.press(Press::Show(Show::Tag("player".into())));
        assert_eq!(project.rows(), ["North"]);
        project.press(Press::Show(Show::Kind("SpawnPoint".into())));
        assert_eq!(project.rows(), ["North", "High", "Post / Stand"]);

        // All of them are changed together, and what a prefab brings is chosen with its copy.
        project.press(Press::ChooseAll);
        let mut chosen = project.view().chosen();
        chosen.sort_unstable();
        assert_eq!(chosen, [1, 2, 3]);

        project.press(Press::Show(Show::All));
        project.press(Press::OfProject(true));
        assert_eq!(project.rows(), ["Stand", "North", "High", "Lamp", "Far"]);
        let far = project.at("Far");
        project.view().press_row(far, true);
        project.settle();
        let view = project.view();
        assert!(view.document.as_ref().unwrap().path.ends_with("Other.scene.hor"));
        assert_eq!(view.selected(), Some(0));
    }

    #[test]
    fn a_tag_gets_another_name_in_every_file_and_one_undo_takes_it_back() {
        let mut project = Project::new("rename");
        let before = project.on_disk();
        project.press(Press::Show(Show::Tag("night".into())));
        project.press(Press::RenameTag("night".into()));
        project.shown.type_in("dark");
        project.shown.send(InputEvent::key(Key::Enter, true));
        project.settle();
        // Nothing is written before somebody says so.
        assert_eq!(project.on_disk(), before);
        let asked = project.view().list.asked.as_ref().expect("a question");
        assert_eq!(asked.places.iter().map(|(_, count)| count).sum::<usize>(), 5, "{:?}", asked.places);
        project.press(Press::Dismiss);
        assert!(project.view().list.asked.is_none());

        project.view().look_for_name(What::Tag, "night", "dark").unwrap();
        project.settle();
        project.press(Press::Rename);
        project.settle();
        let renamed = with_new_name("night", "dark");
        assert_eq!(project.on_disk(), renamed);
        assert_eq!(project.view().list.show, Show::Tag("dark".into()));
        assert_eq!(project.rows(), ["North", "Post / Stand", "Lamp"]);
        assert!(!project.view().document.as_ref().unwrap().dirty(), "a scene that was saved is saved again");

        project.view().history(false);
        project.settle();
        assert_eq!(project.on_disk(), before);
        project.view().history(true);
        project.settle();
        assert_eq!(project.on_disk(), renamed);

        // Somebody has written into one of the files. Then nothing goes back, rather than a part of it.
        let rules = project.root.join("scripts/Rules.hor");
        std::fs::write(&rules, "// Mine.\n").unwrap();
        project.view().history(false);
        project.settle();
        let now = project.on_disk();
        assert_eq!((&*now[2], &now[0], &now[4]), ("// Mine.\n", &renamed[0], &renamed[4]));
    }

    #[test]
    fn a_kind_gets_another_name_where_it_is_declared_and_used() {
        let mut project = Project::new("kind");
        let before = project.on_disk();
        project.press(Press::Eye("SpawnPoint".into()));
        project.view().look_for_name(What::Kind, "SpawnPoint", "TeamStart").unwrap();
        project.settle();
        project.press(Press::Rename);
        project.settle();
        assert_eq!(project.on_disk(), with_new_name("SpawnPoint", "TeamStart"));
        assert!(project.view().marks.get_mut().keeps.hidden.contains("TeamStart"), "it stays hidden");
        project.view().history(false);
        project.settle();
        assert_eq!(project.on_disk(), before);
    }

    #[test]
    fn a_name_that_cannot_be_is_refused_and_an_unsaved_script_is_left_alone() {
        let mut project = Project::new("refused");
        let before = project.on_disk();
        for name in ["", "two words", "2nd", "entity"] {
            assert!(project.view().look_for_name(What::Tag, "night", name).is_err(), "{name}");
        }
        let rules = project.root.join("scripts/Rules.hor");
        project.view().unsaved_tabs = vec![rules];
        project.view().look_for_name(What::Tag, "night", "dark").unwrap();
        project.settle();
        project.press(Press::Rename);
        project.settle();
        assert_eq!(project.on_disk(), before, "none is written if one can't be");
        assert_eq!(project.shown.source(), MAIN);
    }

    #[test]
    fn a_ready_kind_comes_with_what_it_does() {
        use glam::Vec3;

        use super::super::marker_kinds::Press as Kinds;
        let mut project = Project::new("ready");
        let script = project.root.join("scripts/Markers.hor");
        // The project has no tag for who plays yet, and the behaviour asks for it.
        std::fs::write(project.root.join("project.hor"), MANIFEST.replace("player, ", "")).unwrap();
        let files = project.on_disk();
        project.view().new_kind();
        project.view().press_kind(Kinds::Ready(1));
        project.view().press_kind(Kinds::Write);
        assert!(project.view().kind_dialog.is_none(), "it is written");
        project.settle();
        assert!(std::fs::read_to_string(&script).unwrap().contains("behaviour KillZoneRule()"));
        assert!(project.on_disk()[0].contains("night, player]"));
        // It goes along with one that is placed, and with no other kind.
        let end = |project: &Project| project.shown.source().split("entity ").last().unwrap().to_owned();
        project.view().put_mark("KillZone", Vec3::new(4.0, 0.0, 9.0), None);
        let placed = end(&project);
        for part in ["KillZone killZone", "Collider3D collider3D", "KillZoneRule killZoneRule"] {
            assert!(placed.contains(part), "{placed}");
        }
        project.view().put_mark("SpawnPoint", Vec3::new(-4.0, 0.0, 9.0), None);
        assert!(!end(&project).contains("Rule"), "{}", end(&project));
        for _ in 0..3 {
            project.view().history(false);
        }
        project.settle();
        assert_eq!(project.on_disk(), files, "each step goes back");
        assert_eq!(project.shown.source(), MAIN);
    }

    #[test]
    fn a_marker_right_after_its_kind_was_made_has_all_that_belongs_to_it() {
        use super::super::marker_kinds::Press as Kinds;
        let mut project = Project::new("at-once");
        project.view().new_kind();
        project.view().press_kind(Kinds::Ready(1));
        project.view().press_kind(Kinds::Write);
        project.view().put_mark("KillZone", glam::Vec3::new(4.0, 0.0, 9.0), None);
        project.settle();
        let placed = project.shown.source().split("entity ").last().unwrap().to_owned();
        for part in ["KillZone killZone", "Collider3D collider3D", "KillZoneRule killZoneRule"] {
            assert!(placed.contains(part), "{placed}");
        }
        project.settle();
        assert_eq!(project.shown.source().matches("KillZone killZone").count(), 1, "it is put down once");
    }

    #[test]
    fn a_marker_in_a_prefab_is_below_its_root() {
        let mut project = Project::new("prefab");
        let post = project.root.join("prefabs/post.prefab.hor");
        let before = POST.replacen("{\n", "{\n    position: (10, 0, 0),\n", 1);
        std::fs::write(&post, &before).unwrap();
        project.view().go_to_place(post, &["Post".to_owned()]);
        project.settle();
        assert_eq!(project.shown.source(), before);
        for (x, name) in [(12.0, "SpawnPoint"), (7.0, "SpawnPoint2")] {
            project.view().put_mark("SpawnPoint", glam::Vec3::new(x, 0.0, 3.0), None);
            let view = project.view();
            let document = view.document.as_ref().unwrap();
            let chosen = &document.entities[view.selected().expect("it is chosen")];
            assert_eq!((&*chosen.name, chosen.parent), (name, Some(0)));
        }
        let source = project.shown.source().to_owned();
        assert_eq!(source.matches("\nentity ").count(), 1, "nothing stands beside the root: {source}");
        assert!(source.contains("position: (2, 0, 3)") && source.contains("position: (-3, 0, 3)"), "{source}");
        project.view().history(false);
        project.view().history(false);
        assert_eq!(project.shown.source(), before);
    }

    #[test]
    fn tags_come_and_go_with_one_undo_each() {
        let mut project = Project::new("declared");
        project.press(Press::DeclareTag);
        project.shown.type_in("wet");
        project.shown.send(InputEvent::key(Key::Enter, true));
        project.settle();
        assert_eq!(project.on_disk()[0], MANIFEST.replace("night]", "night, wet]"));
        assert!(project.view().declare_tag("wet").is_err());
        // One that is in use has no button to throw it away.
        let has = |project: &Project, tag: &str| {
            let wanted = Hit::Listed(Press::DropTag(tag.into()));
            project.shown.view().hits.borrow().iter().any(|region| region.hit == wanted)
        };
        assert!(has(&project, "wet") && !has(&project, "night"));
        project.press(Press::DropTag("wet".into()));
        project.settle();
        assert_eq!(project.on_disk()[0], MANIFEST);
        project.view().history(false);
        assert_eq!(project.on_disk()[0], MANIFEST.replace("night]", "night, wet]"));
        project.view().history(false);
        assert_eq!(project.on_disk()[0], MANIFEST);
        assert_eq!(project.shown.source(), MAIN);
    }

    #[test]
    fn what_is_wrong_is_put_right_in_one_step_and_stays_so_after_loading() {
        // In a wall, in the air, below the ground, and two in one place.
        let main = MAIN.replace(
            "entity Lamp",
            "entity Wall {\n    position: (10, 1.5, 0),\n    PrototypeBlock3D block { size: (2, 3, 6) },\n}\n\n\
             entity Stuck {\n    position: (10, 0, 0),\n    SpawnPoint spawn {},\n}\n\n\
             entity Deep {\n    position: (-3, -0.4, 3),\n    SpawnPoint spawn {},\n}\n\n\
             entity Double {\n    position: (0, 0, -8),\n    SpawnPoint spawn {},\n}\n\nentity Lamp",
        );
        let mut project = Project::with("mended", &main);
        assert_eq!(project.faults("Stuck"), [Fault::InWall]);
        assert_eq!(project.faults("Deep"), [Fault::BelowGround]);
        assert_eq!(project.faults("Double"), [Fault::Twice("North".into())]);
        assert_eq!(project.shown.view().checks.count(), 4);
        project.press(Press::MendAll);
        project.settle();
        assert_eq!(project.shown.view().checks.count(), 0, "{}", project.shown.source());
        let mended = project.shown.source();
        assert!(mended.contains("// by the gate, at night") && mended != main);
        project.view().history(false);
        project.settle();
        assert_eq!(project.shown.source(), main, "one step back");
        project.view().history(true);
        project.settle();

        assert!(project.view().save_aside());
        project.settle();
        let path = project.root.join("scenes/Main.scene.hor");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mended);
        let mut again = EngineWorkspaceView::new();
        again.set_workspace_data(Some(project.root.clone()), Some(path));
        assert_eq!(again.document.as_ref().unwrap().source, mended);
    }

    #[test]
    fn a_game_begins_at_the_chosen_marker_also_inside_another() {
        let main = MAIN.replace("entity Lamp", "entity Yard {\n    entity Gate {\n        SpawnPoint spawn {},\n    },\n}\n\nentity Lamp");
        let mut project = Project::with("begin", &main);
        let mut from = |name: &str| {
            let view = project.view();
            let index = view.document.as_ref().unwrap().entities.iter().position(|entity| entity.name == name);
            view.select(index);
            view.place_to_play()
        };
        assert_eq!(from("North").as_deref(), Some("North"));
        assert_eq!(from("Gate").as_deref(), Some("Yard.Gate"));
        assert_eq!(from("Floor"), None);
        // It has a tag and no kind, so it is no place to begin.
        assert_eq!(from("Lamp"), None);
    }

    /// The whole window with a scene of ten thousand markers: the view, the list, the search and the checks.
    #[test]
    fn ten_thousand_markers_leave_the_window_quick() {
        let markers: String = (0..10_000)
            .map(|i| format!("entity P{i} {{\n    position: ({}, 0, {}),\n    tags: [night],\n    SpawnPoint spawn {{}},\n}}\n\n", i % 100, -(i / 100)))
            .collect();
        let floor = "scene 3d\n\nentity Floor {\n    position: (50, -0.5, -50),\n    PrototypeBlock3D block { size: (120, 1, 120) },\n}\n\n";
        let from = Instant::now();
        let mut project = Project::with("many", &format!("{floor}{markers}"));
        let ready = from.elapsed();
        assert_eq!(project.rows().len(), 10_000);
        assert_eq!(project.shown.view().checks.count(), 0);
        let mut quickest = |act: &dyn Fn(&mut Project, usize)| {
            let times = (0..6).map(|turn| {
                let from = Instant::now();
                act(&mut project, turn);
                project.shown.frame();
                project.shown.view().draw_3d(None, &mut horizon::Frame::default());
                from.elapsed()
            });
            times.min().unwrap().as_secs_f64() * 1000.0
        };
        let still = quickest(&|_, _| {});
        let turned = quickest(&|project, turn| project.view().view3d.get_mut().as_mut().unwrap().stage.eye.at.y += turn as f32 * 0.1);
        let searched = quickest(&|project, turn| project.view().list.search = format!("p{turn}"));
        let moved = quickest(&|project, turn| {
            let document = project.view().document.as_mut().unwrap();
            document.write_field(1 + turn, None, "position", format!("({turn}, 0, 0.5)")).unwrap();
        });
        println!(
            "10,000 markers: ready after {ready:?}, a frame {still:.1} ms, with a moving camera {turned:.1} ms, \
             with another search {searched:.1} ms, after a change {moved:.1} ms"
        );
        // A build without optimising is far slower than what anybody uses.
        let most = if cfg!(debug_assertions) { 400.0 } else { 12.0 };
        assert!(still < most && turned < most && searched < most, "{still} {turned} {searched}");
    }
}
