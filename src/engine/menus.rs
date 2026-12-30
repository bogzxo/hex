//! The lists that open at a button or a field of the Engine workspace, with the field above them when they can be searched.
//!
//! [`EngineWorkspaceView::options`] says what is in a list, and [`PickList`] of Horizon UI is the list. Here is what stands before
//! and behind the names, and what the keys do.

use horizon_core::Rect;
use horizon_graphics::{Color, Filter, Image};
use horizon_input::Key;
use horizon_ui::accessibility::{AccessNode, Role};
use horizon_ui::look::{Icon, height, icon, parts, space};
use horizon_ui::menus::{PickList, PickPart, PickRow, PickSign};
use horizon_ui::{EventCtx, Paint, Widget};

use super::character::woman;
use super::states::StateDo;
use super::tags::Has;
use super::viewport3d::{self, Arrange};
use super::{EngineWorkspaceView, Hit, Popup, Region, environment3d, markers3d, scene_tree, thumbs};

/// The buttons at the end of the line of a snapshot, from the right.
const STATE_BUTTONS: [(StateDo, Icon, &str); 2] = [(StateDo::Delete, Icon::TRASH, "Delete"), (StateDo::Rename, Icon::EDIT, "Rename")];
const AXES: [&str; 3] = ["X axis", "Y axis", "Z axis"];

impl EngineWorkspaceView {
    fn sign_of(&self, hit: &Hit) -> PickSign {
        if self.option_file(hit).is_some() {
            return PickSign::Own;
        }
        if let Some(is_on) = self.is_ticked(hit) {
            return PickSign::Check(Some(is_on));
        }
        let icon = match hit {
            Hit::Tag(_, Has::All) => return PickSign::Check(Some(true)),
            Hit::Tag(_, Has::None) => return PickSign::Check(Some(false)),
            Hit::Tag(..) => return PickSign::Check(None),
            Hit::PlaceKind(_) => return PickSign::Own,
            Hit::NewTag(_) | Hit::NewKind | Hit::NewFile { .. } => Icon::ADD,
            Hit::ManageTags => Icon::LIST,
            Hit::OpenSample(_) => Icon::SCENE,
            Hit::Create(None) => Icon::ENTITY,
            Hit::Create(Some(entry)) if entry == woman::ENTRY => return PickSign::Own,
            Hit::Create(Some(what)) => match what.split_once(": ") {
                Some(("Block" | "Blockout", _)) => Icon::BLOCK,
                Some(("Particles", _)) => Icon::PARTICLES,
                Some(("Water", _)) => Icon::WATER,
                Some(("Terrain", _)) => Icon::TERRAIN,
                Some(("Tube", _)) => Icon::PATH,
                Some((environment3d::WEATHER_MENU | environment3d::VOLUME_MENU | environment3d::FOG_MENU, _)) => Icon::CLOUD,
                // No component has a space in its name, the player that comes with its script has.
                _ if what.contains(' ') => Icon::PERSON,
                _ => scene_tree::sign_of_kind(what).unwrap_or(Icon::ENTITY),
            },
            Hit::Component(kind) if self.scripts.iter().any(|(script, _)| script.name == *kind) => Icon::SCRIPT,
            Hit::Component(kind) => scene_tree::sign_of_kind(kind).unwrap_or(Icon::ENTITY),
            Hit::Toolbar("engine:save_state") => Icon::SAVE,
            Hit::Toolbar("engine:run_game") => Icon::PLAY,
            Hit::Toolbar("engine:script_runs") => Icon::SCRIPT,
            Hit::Toolbar("keep") => Icon::EDIT,
            Hit::StatesMenu => Icon::LIST,
            Hit::Arrange(Arrange::Replace) => Icon::PACKAGE,
            Hit::Arrange(Arrange::Drop) => Icon::DOWN,
            Hit::Arrange(Arrange::Isolate) => Icon::EYE,
            Hit::Arrange(Arrange::SaveSelection) => Icon::SAVE,
            _ => return PickSign::None,
        };
        PickSign::Icon(icon)
    }

    /// Draws the thumbnail of a file, or the icon of a kind of marker in its color.
    fn paint_sign(&self, ctx: &mut Paint<'_>, area: Rect, hit: &Hit) {
        if matches!(hit, Hit::Create(Some(entry)) if entry == woman::ENTRY) {
            thread_local! {
                static THUMBNAIL: Option<Image> = Image::decode(include_bytes!("character/woman.png"), Filter::Linear).ok();
            }
            THUMBNAIL.with(|image| {
                if let Some(image) = image {
                    ctx.canvas.image(image, thumbs::fit(area, image.size()), Color::WHITE);
                }
            });
        } else if let Hit::PlaceKind(name) = hit {
            let Some(kind) = self.names.index.kinds.iter().find(|kind| kind.kind.name == *name) else { return };
            let marker = &kind.kind.marker;
            let disc = Rect::new(area.x, area.center().y - icon::USUAL * 0.5, icon::USUAL, icon::USUAL);
            let icon = Icon::named(markers3d::icon_of(marker.icon)).unwrap_or(Icon::MARKER);
            parts::disc(ctx.canvas, disc, icon, markers3d::color_of(marker.color));
        } else if let Some(file) = self.option_file(hit) {
            let side = icon::USUAL + space::TIGHT;
            let picture = Rect::new(area.center().x - side * 0.5, area.center().y - side * 0.5, side, side);
            thumbs::paint(ctx.canvas, ctx.theme, picture, &self.thumbs.of(&file), &file, false, 1.0);
        }
    }

    /// The lines of the list with these entries.
    fn pick_rows(&self, options: &[(String, Hit)]) -> Vec<PickRow> {
        let row = |(at, (said, hit)): (usize, &(String, Hit))| {
            if *hit == Hit::Note {
                // It is over something, or it only says something.
                let is_over = options.get(at + 1).is_some_and(|(_, next)| *next != Hit::Note);
                return if is_over { PickRow::heading(said) } else { PickRow::note(said) };
            }
            // The file name first, so that it is never the part cut off.
            let (folder, name) = if self.option_file(hit).is_some() { said.rsplit_once('/').unwrap_or(("", said)) } else { ("", &**said) };
            let row = PickRow::new(name).with_place(folder).with_sign(self.sign_of(hit));
            match hit {
                Hit::Create(Some(entry)) if entry == woman::ENTRY && !self.woman_is_installed_for_menu() => row.with_end("Module not installed"),
                Hit::Arrange(Arrange::SetDown) => row.with_end("End"),
                Hit::Arrange(Arrange::Isolate) => row.with_end("Shift+H"),
                Hit::Arrange(Arrange::Low(axis) | Arrange::Middle(axis) | Arrange::High(axis) | Arrange::Spread(axis) | Arrange::Mirror(axis)) => {
                    row.with_end(AXES[*axis])
                }
                Hit::View3D(chip) => row.with_end(self.end_3d(*chip)),
                Hit::State(at, _) => {
                    let why = self.play.states.get(*at).and_then(|state| state.why.as_ref());
                    let buttons = STATE_BUTTONS.iter().map(|(_, icon, what)| (*icon, *what)).collect();
                    row.with_buttons(buttons).unless(why.map(|why| format!("Can't load it now: {why}")))
                }
                _ => row,
            }
        };
        options.iter().enumerate().map(row).collect()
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
        let at = self.entry_of_enter(&options);
        let step = |down| {
            let list = self.menu_list.borrow();
            let shown = list.as_ref().zip(self.popup_area.get()).map_or(0, |(list, area)| list.places(area).rows.len());
            PickList::new(self.pick_rows(&options), 0.0).step(at, down, shown)
        };
        match key {
            Key::Down => self.menu_at.set(step(true)),
            Key::Up => self.menu_at.set(step(false)),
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
            let said = if self.edit.is_some() { "No matches" } else { "Empty" };
            options.push((said.to_owned(), Hit::Note));
        }
        let mut list = PickList::new(self.pick_rows(&options), ctx.theme.rows().list);
        list.at = self.entry_of_enter(&options);
        list.over = self.hover;
        if let Some(editor) = &self.edit {
            list.has_field = true;
            // What is written has its name over it, since a text may stand in the field from the beginning.
            list.title = if editor.searches() { String::new() } else { editor.asks().to_owned() };
        }

        let button = self.popup.as_ref().and_then(Popup::opened_by).or_else(|| self.edit.as_ref()?.opened_by());
        let region_of = |hit: &Hit| hits.iter().rfind(|region| &region.hit == hit);
        let button = button.and_then(|hit| {
            region_of(&hit).or_else(|| self.overflow_anchor_3d(&hit).as_ref().and_then(region_of))
        }).map(|region| region.area);
        let button = button.unwrap_or(Rect::new(area.x + space::INNER, area.y, 0.0, height::BAR));
        let plate = list.beside(ctx.font, button, area);
        let bounds = std::mem::replace(&mut ctx.bounds, plate);
        list.paint_with(ctx, |ctx, at, area| self.paint_sign(ctx, area, &options[at].1));
        ctx.bounds = bounds;

        // What is below it isn't pressed through it.
        hits.push(Region::new(plate, Hit::Note, ""));
        let places = list.places(plate);
        for (part, area) in list.parts(&places) {
            hits.push(match part {
                PickPart::Row(at) => {
                    let (said, hit) = &options[at];
                    let says = || viewport3d::says_of(hit).map_or_else(|| said.clone(), str::to_owned);
                    Region::new(area, hit.clone(), list.rows[at].why.clone().unwrap_or_else(says))
                }
                PickPart::Button(at, nth) => {
                    let Hit::State(state, _) = options[at].1 else { continue };
                    let (what, _, hint) = STATE_BUTTONS[nth];
                    Region::new(area, Hit::State(state, what), hint)
                }
            });
        }
        if let Some((area, count)) = places.rest {
            hits.push(Region::new(area, Hit::Note, list.said_of_rest(count)));
        }
        if let Some((editor, field)) = self.edit.as_ref().zip(places.field) {
            self.paint_typed(ctx, editor, field);
            if let Some(fault) = &editor.fault {
                Self::paint_fault(ctx, field, area, fault);
            }
        }
        self.popup_area.set(Some(plate));
        *self.menu_list.borrow_mut() = Some(list);
    }

    /// The list that is open, for a screen reader.
    pub(super) fn menu_node(&self) -> Option<AccessNode> {
        let (list, area) = (self.menu_list.borrow(), self.popup_area.get()?);
        let mut node = list.as_ref()?.access_node(area)?;
        if let Some((editor, field)) = self.edit.as_ref().zip(list.as_ref()?.places(area).field) {
            node.children.insert(0, AccessNode::new(Role::TextInput, editor.asks(), field).with_value(editor.text()));
        }
        Some(node)
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::InputEvent;

    use super::*;
    use crate::engine::Edit;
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
        view.begin_edit(Edit::File, String::new());
        shown.frame();
        let view = shown.view();
        let hits = view.hits.borrow();
        let there = hits.iter().filter(|region| matches!(region.hit, Hit::Choice(..))).count();
        let all = view.options(view.popup.as_ref().unwrap()).len();
        assert!(there < all, "{there} of {all}");
        let said = format!("{} more. Type to filter", all - there);
        assert!(hits.iter().any(|region| region.hit == Hit::Note && region.hint.as_str() == said), "{said}");
    }

    #[test]
    fn a_screen_reader_hears_the_list_that_is_open() {
        let mut shown = Shown::new("scene 3d\nentity A {\n}\n");
        assert_eq!(shown.view().menu_node(), None);
        shown.view_mut().popup = Some(Popup::Overlays);
        shown.frame();
        let node = shown.view().menu_node().expect("the list");
        let grid = node.children.iter().find(|entry| entry.name == "Grid").expect("an entry for the grid");
        assert_eq!((grid.role, grid.is_checked), (Role::MenuItemCheckBox, Some(shown.view().viewport.grid)));

        let add = shown.area(|hit| *hit == Hit::AddEntity);
        shown.click(add.center());
        shown.type_in("omnil");
        shown.frame();
        let node = shown.view().menu_node().expect("the list to add from");
        assert_eq!((node.children[0].role, node.children[0].value.as_str()), (Role::TextInput, "omnil"));
        assert!(node.children[1].is_selected && node.nameless().is_empty(), "Enter takes the first: {node:?}");
        shown.view_mut().leave_edit();
        shown.view_mut().popup = None;
        shown.frame();
        assert_eq!(shown.view().menu_node(), None);
    }
}
