//! The screen in the middle: the layout as the program draws it, or as its text says it, and what somebody does with a part there.

use std::collections::HashMap;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Font, Image};
use horizon_ui::board::{BoardEvent, BoardPage, BoardPart};
use horizon_ui::layout_script::Design;
use horizon_ui::view::Side;

use super::{Change, Designer, PAGE, placing, preview, values};
use crate::designer::catalog;
use crate::designer::preview::{LivePreview, PreviewNode, StaticPreview, USUAL_DESIGN};
use crate::designer::shape::LayoutPart;
use crate::designer::thumb::ThumbState;

/// Where the code can't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Fault {
    /// Counted from 0, the column in characters.
    pub line: usize,
    pub column: usize,
    pub says: String,
}

impl Fault {
    /// Reads what the parser says, `14:20: a comma is missing`.
    pub fn read(says: &str) -> Option<Self> {
        let mut parts = says.splitn(3, ':');
        let mut number = || parts.next()?.trim().parse::<usize>().ok()?.checked_sub(1);
        let (line, column) = (number()?, number()?);
        Some(Self { line, column, says: parts.next()?.trim().to_owned() })
    }
}

/// What is shown of the layout, which is worked out again when the layout is another one.
#[derive(Default)]
pub(super) struct Shown {
    revision: Option<u64>,
    /// The room the layout has on the screen it is looked at on, in its own units.
    pub design: (f32, f32),
    /// The screen the layout says it is made for, as of a state of the code.
    pub made_for: Option<Design>,
    code: Option<u64>,
    pub fault: Option<Fault>,
    /// Whether it says what its values are in a preview.
    pub has_samples: bool,
    text: StaticPreview,
    /// The code and the room that the live preview was built from.
    live_for: Option<(u64, (f32, f32))>,
    pub live: Option<LivePreview>,
    pub live_error: Option<String>,
    /// Where each part is, and whether the program would show it. After a drag the parts are where they were let go, before the
    /// server has written that.
    places: HashMap<String, (Rect, bool)>,
    placed_for: Option<(u64, bool, Option<u64>)>,
}

impl Shown {
    /// Forgets where the parts are, for a change that was refused.
    pub fn place_again(&mut self) {
        self.placed_for = None;
    }

    fn node(&self, name: &str) -> Option<&PreviewNode> {
        self.text.node(name)
    }
}

impl Designer {
    /// Works out what there is to see, if the layout is another one than the last time.
    pub(super) fn refresh(&self) {
        self.refresh_text();
        self.refresh_live();
        self.refresh_places();
    }

    fn refresh_text(&self) {
        let revision = self.session.revision();
        let mut shown = self.shown.borrow_mut();
        if shown.revision == Some(revision) {
            return;
        }
        let code = self.session.code_revision();
        if shown.code != Some(code) {
            shown.code = Some(code);
            // While somebody types and the layout can't be read, the last screen stays.
            match preview::made_for(self.session.text()) {
                Ok(design) => (shown.made_for, shown.fault) = (design, None),
                Err(says) => shown.fault = Fault::read(&says),
            }
            shown.has_samples = self.session.text().lines().any(|line| line.trim_start().starts_with("@preview"));
        }
        let design = preview::room_on(shown.made_for, self.screen_of(shown.made_for));
        let font = Font::ui();
        let measure = |text: &str, px: f32| {
            let size = font.measure(text, px);
            (size.x, size.y)
        };
        shown.text = preview::build_static(self.session.shape(), design, &measure);
        shown.design = design;
        shown.revision = Some(revision);
    }

    /// The layout as the engine builds it, for one that is trusted and can be read.
    fn refresh_live(&self) {
        let mut shown = self.shown.borrow_mut();
        let is_read = shown.fault.is_none() && !self.session.is_broken();
        if !self.runs() || !is_read || !self.session.is_layout() {
            (shown.live, shown.live_error, shown.live_for) = (None, None, None);
            return;
        }
        let key = (self.session.code_revision(), shown.design);
        if shown.live_for != Some(key) {
            let built = LivePreview::build(self.session.text(), self.session.path(), shown.design);
            (shown.live, shown.live_error) = match built {
                Ok(live) => (Some(live), None),
                Err(why) => (None, Some(why)),
            };
            shown.live_for = Some(key);
        }
        // Before the server has read the text again it isn't known where they are written.
        if let Some(live) = &mut shown.live
            && self.wire.tree_is_current(key.0)
        {
            live.hide(self.hidden.iter().filter_map(|name| self.written_at(name)).collect());
        }
    }

    fn refresh_places(&self) {
        let code = self.session.code_revision();
        let mut shown = self.shown.borrow_mut();
        let is_current = self.wire.tree_is_current(code);
        let key = (self.session.revision(), is_current, shown.live_for.map(|(code, _)| code));
        // The engine knows a part by its place in the code. That is the one of the text before as long as the server hasn't read
        // the new one, and until then every part stays where it was last.
        if shown.placed_for == Some(key) || shown.live.is_some() && !is_current && !shown.places.is_empty() {
            return;
        }
        let place = |part: &LayoutPart| {
            let live = shown.live.as_ref().zip(self.written_at(&part.name));
            let place = live.and_then(|(live, at)| live.place_at(at));
            let place = place.or_else(|| shown.node(&part.name).map(|node| (node.rect, !node.hidden)));
            Some((part.name.clone(), place?))
        };
        let places = self.session.shape().parts.iter().filter_map(place).collect();
        (shown.places, shown.placed_for) = (places, Some(key));
    }

    /// The line and the column of a component in the code, both counted from 1.
    pub(super) fn written_at(&self, name: &str) -> Option<(usize, usize)> {
        let at = self.wire.position_of(name)?;
        Some((at.line as usize + 1, at.character as usize + 1))
    }

    /// The screen the layout is looked at on: the one somebody chose, or the one it is made for.
    pub(super) fn screen_of(&self, made_for: Option<Design>) -> (f32, f32) {
        let own = made_for.map_or(USUAL_DESIGN, |design| design.size.into());
        self.session.screen().unwrap_or(own)
    }

    pub(super) fn design(&self) -> (f32, f32) {
        let design = self.shown.borrow().design;
        if design.0 >= 1.0 { design } else { USUAL_DESIGN }
    }

    /// Where a component is on the screen of the layout.
    pub(super) fn rect_of(&self, name: &str) -> Option<Rect> {
        self.shown.borrow().places.get(name).map(|(rect, _)| *rect)
    }

    /// Where the one is that a component is in, if it is in one.
    pub(super) fn rect_around(&self, name: &str) -> Option<Rect> {
        let part = self.session.shape().find(name)?;
        self.rect_of(part.parent()?)
    }

    pub(super) fn placement_of(&self, name: &str) -> Option<placing::Placement> {
        preview::placement_of(self.session.shape(), name, self.rect_around(name), self.design())
    }

    /* What the canvas shows */

    pub(super) fn board_page(&self) -> BoardPage {
        let shown = self.shown.borrow();
        let drawn = shown.live.as_ref().map(LivePreview::ui);
        let is_drawn = drawn.is_some();
        let parts = self.session.shape().parts.iter();
        BoardPage {
            id: self.session.path().map_or_else(String::new, |path| path.display().to_string()),
            size: shown.design.into(),
            parts: parts.filter_map(|part| self.board_part(&shown, part, is_drawn)).collect(),
            chosen: self.session.selection().to_vec(),
            drawn,
            ground: self.backdrop.ground(),
            grid: self.grid,
            snaps: self.smart_guides,
            rests: if self.is_broken() { "Syntax error. Editing is disabled until it is fixed.".to_owned() } else { String::new() },
        }
    }

    fn board_part(&self, shown: &Shown, part: &LayoutPart, is_drawn: bool) -> Option<BoardPart> {
        let name = &part.name;
        let (area, is_seen) = *shown.places.get(name)?;
        let node = shown.node(name);
        let color = |of: fn(&PreviewNode) -> Option<[f32; 4]>| node.and_then(of).map(|[r, g, b, a]| Color::rgba(r, g, b, a));
        Some(BoardPart {
            id: name.clone(),
            area,
            within: part.parent().map(str::to_owned),
            kind: part.kind.clone(),
            text: self.localized_text(name).or_else(|| node?.text.clone()).unwrap_or_default(),
            fill: color(|node| node.fill),
            outline: color(|node| node.outline),
            picture: if is_drawn { None } else { self.picture_of(part) },
            is_faint: !is_seen,
            // What the program doesn't show can only be chosen in the Hierarchy.
            is_hidden: self.hidden.contains(name) || is_drawn && !is_seen,
            is_locked: self.locked.contains(name),
            stays: self.why_it_stays(part),
            keeps_its_size: self.why_it_keeps_its_size(part),
        })
    }

    /// Why a component can't be moved.
    fn why_it_stays(&self, part: &LayoutPart) -> String {
        let is_placed = self.placement_of(&part.name).is_none_or(|placement| placement.ordered);
        match part.parent() {
            Some(around) if is_placed => format!("Positioned by {around}. Reorder it in the Hierarchy."),
            _ if self.is_code(&part.name, "pos") => "pos is an expression. Edit it in code.".to_owned(),
            _ if self.fills(part) == [true, true] => FILLS.to_owned(),
            _ => String::new(),
        }
    }

    fn why_it_keeps_its_size(&self, part: &LayoutPart) -> String {
        if !catalog::accepts(&part.kind, "size") {
            format!("{}: sized to content", part.kind)
        } else if self.is_code(&part.name, "size") {
            "size is an expression. Edit it in code.".to_owned()
        } else if self.fills(part) == [true, true] {
            FILLS.to_owned()
        } else {
            String::new()
        }
    }

    /// Whether it is as wide and as high as what it is in.
    fn fills(&self, part: &LayoutPart) -> [bool; 2] {
        let fill = part.value("fill").map(values::parse_literal);
        match fill.as_ref().and_then(|fill| fill.as_name().or_else(|| fill.as_text())) {
            Some("both") => [true, true],
            Some("horizontal") => [true, false],
            Some("vertical") => [false, true],
            _ => [false, false],
        }
    }

    /// The image of a component that shows one, for the canvas of a trusted layout that couldn't be built.
    fn picture_of(&self, part: &LayoutPart) -> Option<Image> {
        if !self.runs() || part.kind != "image" {
            return None;
        }
        let keys = ["image", "texture", "sprite", "source", "file"].into_iter();
        let path = keys.filter(|key| part.value(key).is_some()).find_map(|key| self.asset_path(&part.name, key))?;
        self.want_thumb(&path);
        match self.thumbs.borrow().get(&path) {
            Some(ThumbState::Ready(thumb)) => Some(thumb.image.clone()),
            _ => None,
        }
    }

    /* What somebody does there */

    pub(super) fn board_says(&mut self) {
        for event in self.link.take() {
            self.board_did(event);
        }
    }

    pub(super) fn board_did(&mut self, event: BoardEvent) {
        match event {
            BoardEvent::Chose(names) => self.choose(names),
            BoardEvent::Opened(name) => {
                self.choose(vec![name]);
                self.open_values();
            }
            BoardEvent::Moved { ids, by } => {
                // The steps of an arrow key belong together, two drags don't.
                let is_step = by.x.abs() + by.y.abs() == by.x.abs().max(by.y.abs()) && [1.0, 10.0].contains(&by.length());
                if !is_step {
                    self.step = None;
                }
                let gesture = self.gesture(&format!("move {}", ids.join(" ")), false);
                let label = if let [name] = &*ids { format!("move {name}") } else { "move the selection".to_owned() };
                self.move_each(&ids, &vec![by; ids.len()], &label, Some(gesture));
            }
            BoardEvent::Sized { id, area } => self.size_to(&id, area),
            BoardEvent::Refused(why) => self.say(&why, false),
        }
    }

    /// Puts the keyboard on the values of the selected component.
    pub(super) fn open_values(&mut self) {
        if self.is_narrow {
            self.open = Some(Side::Right);
        }
        self.asks.keyboard(PAGE);
    }

    /// Shows a component elsewhere with all that is in it, before the server has written that.
    pub(super) fn shift(&mut self, name: &str, by: Vec2) {
        let names = self.session.shape().subtree(name);
        let places = &mut self.shown.get_mut().places;
        for name in names {
            if let Some((rect, _)) = places.get_mut(&name) {
                *rect = rect.translate(by);
            }
        }
    }

    pub(super) fn stretch(&mut self, name: &str, area: Rect) {
        if let Some((rect, _)) = self.shown.get_mut().places.get_mut(name) {
            *rect = area;
        }
    }

    /// Gives a component this place and size.
    fn size_to(&mut self, name: &str, area: Rect) {
        let Some((was, placement)) = self.rect_of(name).zip(self.placement_of(name)) else {
            return;
        };
        let (pos, size) = placing::pos_size_for(area, &placement);
        let (stood, had) = placing::pos_size_for(was, &placement);
        let is_code = self.is_code(name, "pos");
        let mut new: Vec<(String, _)> = Vec::new();
        if size != had {
            new.push(("size".to_owned(), super::moving::pair_value(self.typed(name, "size"), size.0, size.1, true)));
        }
        // It only gets a pos if it moved with that, such as when its left edge was pulled at.
        let moves = pos.filter(|_| pos != stood);
        if let Some((x, y)) = moves.filter(|_| !is_code) {
            new.push(("pos".to_owned(), super::moving::pair_value(self.typed(name, "pos"), x, y, false)));
        }
        if new.is_empty() {
            return;
        }
        self.stretch(name, area);
        self.step = None;
        let change = Change::SetMany { owner: name.to_owned(), values: new, label: format!("resize {name}"), gesture: None };
        self.change(change);
        if is_code && moves.is_some() {
            self.say(&format!("Resized {name}. pos is an expression and wasn't changed."), false);
        }
    }

    /// The error in the code, if the parser found it.
    pub(super) fn fault(&self) -> Option<Fault> {
        self.shown.borrow().fault.clone()
    }

    pub(super) fn is_broken(&self) -> bool {
        self.session.is_broken() || self.shown.borrow().fault.is_some()
    }

    /// Where it is in the code, the column in bytes.
    pub(super) fn fault_at(&self) -> Option<(usize, usize)> {
        let fault = self.fault()?;
        let line = self.session.text().lines().nth(fault.line).unwrap_or_default();
        Some((fault.line, line.chars().take(fault.column).map(char::len_utf8).sum()))
    }

    pub(super) fn fault_in_words(&self) -> String {
        match self.fault() {
            Some(fault) => {
                let says = fault.says.trim_end_matches('.');
                let mut letters = says.chars();
                let first = letters.next().map(|first| first.to_lowercase().to_string()).unwrap_or_default();
                // A word in capitals or in quotes stays as it is.
                let is_word = letters.clone().next().is_none_or(|next| !next.is_uppercase());
                let says = if is_word { format!("{first}{}", letters.as_str()) } else { says.to_owned() };
                format!("Line {}, {says}.", fault.line + 1)
            }
            None => "Syntax error".to_owned(),
        }
    }
}

const FILLS: &str = "Fills its container. Remove fill to set position and size.";
