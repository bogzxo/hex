//! The lists that open at a button or a field of the Engine workspace, with the field above them when they can be searched.
//!
//! [`EngineWorkspaceView::options`] says what is in a list. Here is how it looks, and how the keys go through it.

use std::path::PathBuf;

use horizon_core::Rect;
use horizon_input::Key;
use horizon_ui::{EventCtx, Paint};

use super::states::StateDo;
use super::tags::Has;
use super::{EngineWorkspaceView, Hit, Popup, Region, environment3d, markers3d, scene_tree, thumbs};
use crate::look::parts::{self, Face, Weight};
use crate::look::{Icon, Look, State, corner, height, icon, line, space, text};

/// How wide a list is that has only short entries, and how wide one with long ones may get.
const NARROW: f32 = 200.0;
const WIDE: f32 = 560.0;
const COLUMNS: usize = 3;

/// What stands before the name of an entry.
enum Sign {
    Icon(Icon),
    /// It has a check when it holds, or a line when it holds for some.
    Check(Has),
    /// The thumbnail of a file.
    File(PathBuf),
    /// The kind of a marker with this icon and color.
    Marker(usize),
}

impl EngineWorkspaceView {
    fn sign_of(&self, hit: &Hit) -> Option<Sign> {
        if let Some(file) = self.option_file(hit) {
            return Some(Sign::File(file));
        }
        if let Some(is_on) = self.is_ticked(hit) {
            return Some(Sign::Check(if is_on { Has::All } else { Has::None }));
        }
        let icon = match hit {
            Hit::Tag(_, has) => return Some(Sign::Check(*has)),
            Hit::PlaceKind(name) => {
                return self.names.index.kinds.iter().position(|kind| kind.kind.name == *name).map(Sign::Marker);
            }
            Hit::NewTag(_) | Hit::NewKind | Hit::NewFile { .. } => Icon::Add,
            Hit::ManageTags => Icon::List,
            Hit::OpenSample(_) => Icon::Scene,
            Hit::Create(None) => Icon::Entity,
            Hit::Create(Some(what)) => match what.split_once(": ") {
                Some(("Block" | "Blockout", _)) => Icon::Block,
                Some(("Particles", _)) => Icon::Particles,
                Some(("Water", _)) => Icon::Water,
                Some(("Terrain", _)) => Icon::Terrain,
                Some((environment3d::WEATHER_MENU | environment3d::VOLUME_MENU, _)) => Icon::Cloud,
                // No component has a space in its name, the player that comes with its script has.
                _ if what.contains(' ') => Icon::Person,
                _ => scene_tree::sign_of_kind(what).unwrap_or(Icon::Entity),
            },
            Hit::Component(kind) if self.scripts.iter().any(|(script, _)| script.name == *kind) => Icon::Script,
            Hit::Component(kind) => scene_tree::sign_of_kind(kind).unwrap_or(Icon::Entity),
            Hit::Toolbar("engine:save_state") => Icon::Save,
            Hit::Toolbar("engine:run_game") => Icon::Play,
            Hit::Toolbar("engine:script_runs") => Icon::Script,
            Hit::Toolbar("keep") => Icon::Edit,
            Hit::StatesMenu => Icon::List,
            _ => return None,
        };
        Some(Sign::Icon(icon))
    }

    /// The entry that Enter takes: the one the keys are at, or the first that fits what is typed.
    fn entry_of_enter(&self, options: &[(String, Hit)]) -> Option<usize> {
        self.menu_at.get().or_else(|| {
            let typed = self.edit.as_ref().is_some_and(|editor| editor.searches() && !editor.text().trim().is_empty());
            options.iter().position(|(_, hit)| *hit != Hit::Note).filter(|_| typed)
        })
    }

    /// Up, Down and Enter in a list that is open. `true` when the key was for it.
    pub(super) fn steer_menu(&mut self, ctx: &mut EventCtx, key: Key, time: f64) -> bool {
        let Some(popup) = &self.popup else { return false };
        let options = self.options(popup);
        let end = self.menu_shown.get().min(options.len());
        let is_entry = |at: &usize| options.get(*at).is_some_and(|(_, hit)| *hit != Hit::Note);
        let at = self.entry_of_enter(&options);
        match key {
            Key::Down => self.menu_at.set((at.map_or(0, |at| at + 1)..end).chain(0..end).find(is_entry)),
            Key::Up => self.menu_at.set((0..at.unwrap_or(0)).rev().chain((0..end).rev()).find(is_entry)),
            // Without a place of the keys a field takes what is typed in it.
            Key::Enter | Key::KeypadEnter if self.menu_at.get().is_none() && self.edit.is_some() => return false,
            Key::Enter | Key::KeypadEnter => {
                if let Some((_, hit)) = at.and_then(|at| options.into_iter().nth(at)) {
                    let spot = self.popup_area.get().map_or(ctx.bounds, |area| area).center();
                    self.leave_edit();
                    self.activate(hit, spot, ctx.bounds, ctx, time);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn paint_popup(&self, ctx: &mut Paint<'_>, area: Rect, hits: &mut Vec<Region>) {
        self.popup_area.set(None);
        if self.popup.is_none() {
            self.menu_at.set(None);
        }
        if let Some(editor) = &self.edit
            && let Some(field) = self.edit_spot(editor, hits)
        {
            self.paint_typed(ctx, editor, field);
            if let Some(fault) = &editor.fault {
                Self::paint_fault(ctx, field, area, fault);
            }
            return;
        }
        if self.popup.is_none() && self.edit.is_none() {
            return;
        }
        let mut options = self.popup.as_ref().map(|popup| self.options(popup)).unwrap_or_default();
        if options.is_empty() && self.popup.is_some() {
            let said = if self.edit.is_some() { "Nothing has that name" } else { "There are none yet" };
            options.push((said.to_owned(), Hit::Note));
        }
        let t = ctx.theme;
        let row = t.rows().list;
        let edge = space::INNER;
        // A field above, and a line that says what it is for when a name stands in it from the beginning.
        let head = self.edit.as_ref().map_or(0.0, |editor| {
            let title = if editor.searches() { 0.0 } else { row };
            title + height::BUTTON + space::INNER * 2.0 + if options.is_empty() { 0.0 } else { line::THIN }
        });

        // It opens at what was pressed, below it, or above when there is more room.
        let button = self.popup.as_ref().and_then(Popup::opened_by).or_else(|| self.edit.as_ref()?.opened_by());
        let button = button.and_then(|hit| hits.iter().rfind(|region| region.hit == hit)).map(|region| region.area);
        let anchor = button.unwrap_or(Rect::new(area.x + edge, area.y, 0.0, height::BAR));
        let around = head + space::TIGHT * 2.0;
        let below = area.bottom() - edge - anchor.bottom() - space::TIGHT - around;
        let above = anchor.y - space::TIGHT - area.y - edge - around;
        let up = below < above && options.len() as f32 * row > below;
        let most = (if up { above } else { below } / row).floor().max(1.0) as usize;
        let columns = options.len().div_ceil(most).clamp(1, COLUMNS);
        // What there is no room for is found by a part of its name.
        let room = most * columns;
        let left_out = options.len().saturating_sub(room);
        if left_out > 0 {
            options.truncate(room - 1);
            options.push((format!("{} more, type a part of the name", left_out + 1), Hit::Note));
        }
        self.menu_shown.set(options.len());

        let signs: Vec<_> = options.iter().map(|(_, hit)| self.sign_of(hit)).collect();
        let indent = if signs.iter().any(Option::is_some) { icon::USUAL + space::INNER } else { 0.0 };
        let width_of = |(text, hit): &(String, Hit)| {
            let buttons = if matches!(hit, Hit::State(..)) { row * 2.0 } else { 0.0 };
            let before = if *hit == Hit::Note { 0.0 } else { indent };
            ctx.font.measure(text, text::NAME).x + before + buttons + (space::INNER + space::TIGHT) * 2.0
        };
        let wanted = options.iter().map(width_of).fold(NARROW.max(anchor.width), f32::max);
        let wide = wanted.min(WIDE).min((area.width - edge * 2.0) / columns as f32).ceil();
        let lines = options.len().min(most);
        let list = if lines == 0 { 0.0 } else { space::TIGHT * 2.0 + lines as f32 * row };
        let [full, high] = [wide * columns as f32, head + list];
        let x = anchor.x.min(area.right() - edge - full).max(area.x + edge);
        let y = if up { anchor.y - space::TIGHT - high } else { anchor.bottom() + space::TIGHT };
        let plate = Rect::new(x, y, full, high);
        self.popup_area.set(Some(plate));
        parts::plate(ctx.canvas, t, plate);
        // What is below it isn't pressed through it.
        hits.push(Region::new(plate, Hit::Note, ""));

        if let Some(editor) = &self.edit {
            let mut top = plate.y + space::INNER;
            let inside = plate.width - space::INNER * 2.0;
            if !editor.searches() {
                let title = Rect::new(plate.x + space::INNER, top - space::TIGHT, inside, row);
                parts::word(ctx.canvas, parts::bold(), title, editor.asks(), text::NAME, t.ink());
                top += row;
            }
            let field = Rect::new(plate.x + space::INNER, top, inside, height::BUTTON);
            self.paint_typed(ctx, editor, field);
            if !options.is_empty() {
                parts::rule(ctx.canvas, t, plate.x, plate.y + head - line::THIN, plate.width);
            }
        }

        let chosen = self.entry_of_enter(&options);
        for (at, ((said, hit), sign)) in options.into_iter().zip(signs).enumerate() {
            let place = Rect::new(
                plate.x + space::TIGHT + (at / most) as f32 * wide,
                plate.y + head + space::TIGHT + (at % most) as f32 * row,
                wide - space::TIGHT * 2.0,
                row,
            );
            let inside = Rect::new(place.x + space::INNER, place.y, (place.width - space::INNER * 2.0).max(0.0), row);
            if hit == Hit::Note {
                // At the top it is what the list is about.
                let (px, ink) = if at == 0 { (text::NAME, t.ink()) } else { (text::SIDE, t.quiet()) };
                parts::word(ctx.canvas, ctx.font, inside, &said, px, ink);
                hits.push(Region::new(place, hit, said));
                continue;
            }
            if chosen == Some(at) || self.hover.is_some_and(|point| place.contains(point)) {
                ctx.canvas.rounded_rect(place, corner::FIELD, t.filled());
            }
            if let Some(sign) = sign {
                self.paint_sign(ctx, Rect::new(inside.x, place.y, icon::USUAL, row), sign);
            }
            let buttons = if matches!(hit, Hit::State(..)) { row * 2.0 } else { 0.0 };
            let names = Rect::new(inside.x + indent, place.y, (inside.width - indent - buttons).max(0.0), row);
            // The file name first, so that it is never the part cut off.
            let (folder, name) = if self.option_file(&hit).is_some() { said.rsplit_once('/').unwrap_or(("", &said)) } else { ("", &*said) };
            let end = parts::word(ctx.canvas, ctx.font, names, name, text::NAME, t.ink()) + space::INNER;
            if !folder.is_empty() && end < names.right() {
                let rest = Rect::new(end, names.y, names.right() - end, row);
                parts::word(ctx.canvas, ctx.font, rest, folder, text::SIDE, t.quiet());
            }
            let state = if let Hit::State(at, _) = &hit { Some(*at) } else { None };
            hits.push(Region::new(place, hit, said));
            if let Some(at) = state {
                self.paint_state_buttons(ctx, place, at, hits);
            }
        }
        if let Some((typed, fault)) = self.typed.get().zip(self.edit.as_ref().and_then(|editor| editor.fault.as_ref())) {
            Self::paint_fault(ctx, typed.field, area, fault);
        }
    }

    fn paint_sign(&self, ctx: &mut Paint<'_>, area: Rect, sign: Sign) {
        let t = ctx.theme;
        match sign {
            Sign::Icon(icon) => parts::sign(ctx.canvas, area, icon, icon::USUAL, t.quiet()),
            Sign::Check(Has::None) => {}
            Sign::Check(has) => {
                let icon = if has == Has::All { Icon::Check } else { Icon::Dash };
                parts::sign(ctx.canvas, area, icon, icon::USUAL, t.chosen_ink());
            }
            Sign::File(file) => {
                let side = icon::USUAL + space::TIGHT;
                let picture = Rect::new(area.center().x - side * 0.5, area.center().y - side * 0.5, side, side);
                thumbs::paint(ctx.canvas, t, ctx.font, picture, &self.thumbs.of(&file), &file, false, 1.0);
            }
            Sign::Marker(at) => {
                let Some(kind) = self.names.index.kinds.get(at) else { return };
                let marker = &kind.kind.marker;
                let disc = Rect::new(area.x, area.center().y - icon::USUAL * 0.5, icon::USUAL, icon::USUAL);
                markers3d::paint_disc(ctx.canvas, ctx.font, disc, Some(marker.icon), markers3d::color_of(marker.color), false);
            }
        }
    }

    /// Delete and Rename at the end of the line of a snapshot.
    fn paint_state_buttons(&self, ctx: &mut Paint<'_>, row: Rect, at: usize, hits: &mut Vec<Region>) {
        let Some(state) = self.play.states.get(at) else { return };
        if let Some(why) = &state.why {
            hits.push(Region::new(row, Hit::State(at, StateDo::Load), format!("It can't be loaded now: {why}")));
        }
        for (place, (what, icon, hint)) in
            [(StateDo::Delete, Icon::Trash, "Delete"), (StateDo::Rename, Icon::Edit, "Rename")].into_iter().enumerate()
        {
            let area = Rect::new(row.right() - row.height * (place + 1) as f32, row.y, row.height, row.height);
            let state = State::over(self.hover.is_some_and(|point| area.contains(point)));
            parts::button(ctx.canvas, ctx.font, ctx.theme, area, Face::icon(icon), Weight::Plain, state);
            hits.push(Region::new(area, Hit::State(at, what), hint));
        }
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::InputEvent;

    use super::*;
    use crate::engine::script_saved_tests::Shown;

    fn entry(shown: &Shown) -> Hit {
        let view = shown.view();
        let options = view.options(view.popup.as_ref().expect("a list is open"));
        let at = view.entry_of_enter(&options).expect("the keys are at an entry");
        options[at].1.clone()
    }

    #[test]
    fn the_keys_go_through_a_list_and_past_its_headings() {
        let mut shown = Shown::new("scene 2d\nentity A {\n}\n");
        shown.view_mut().popup = Some(Popup::Scenes);
        shown.frame();
        let press = |shown: &mut Shown, key| shown.send(InputEvent::key(key, true));
        for _ in 0..4 {
            press(&mut shown, Key::Down);
        }
        assert_eq!(entry(&shown), Hit::NewFile { prefab: true, solid: true });
        press(&mut shown, Key::Down);
        assert!(matches!(entry(&shown), Hit::OpenSample(_)), "the heading can't be chosen");
        press(&mut shown, Key::Up);
        assert_eq!(entry(&shown), Hit::NewFile { prefab: true, solid: true });
        press(&mut shown, Key::Down);
        press(&mut shown, Key::Enter);
        assert!(shown.view().popup.is_none(), "Enter does what a press does");
    }

    #[test]
    fn a_list_marks_what_enter_takes() {
        let mut shown = Shown::new("scene 3d\nentity A {\n}\n");
        let add = shown.area(|hit| *hit == Hit::AddEntity);
        shown.click(add.center());
        let view = shown.view();
        assert_eq!(view.entry_of_enter(&view.options(&Popup::Create)), None, "nothing is typed yet");
        shown.type_in("omnil");
        assert_eq!(entry(&shown), Hit::Create(Some("OmniLight3D".into())));
        shown.send(InputEvent::key(Key::Enter, true));
        assert!(shown.source().contains("OmniLight3D"), "{}", shown.source());
    }

    /// Those without room weren't in the list at all, and nothing said so.
    #[test]
    fn a_list_says_how_many_more_there_are() {
        let mut shown = Shown::new("scene 3d\nentity A {\n}\n");
        let view = shown.view_mut();
        let property = |region: &Region| if let Hit::Property(property) = &region.hit { Some(property.clone()) } else { None };
        let property = view.hits.borrow().iter().find_map(property);
        let files: Vec<_> = (0..500).map(|at| (format!("textures/{at}.png"), format!("\"textures/{at}.png\""))).collect();
        view.popup = Some(Popup::Options(property.expect("an entity has a position"), files));
        shown.frame();
        let view = shown.view();
        let hits = view.hits.borrow();
        let there = hits.iter().filter(|region| matches!(region.hit, Hit::Choice(..))).count();
        let all = view.options(view.popup.as_ref().unwrap()).len();
        assert!(there < all, "{there} of {all}");
        let said = format!("{} more, type a part of the name", all - there);
        assert!(hits.iter().any(|region| region.hit == Hit::Note && region.hint.as_str() == said), "{said}");
    }
}
