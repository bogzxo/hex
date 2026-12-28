//! The authoring tools of the workspace: the color and curve popover, the slider of a bounded
//! field, dropping an asset into the scene or its tree, and the clip editor's commands.

use std::path::{Path, PathBuf};

use glam::Vec2;
use horizon_core::Rect;
use horizon_ui::EventCtx;

use super::assets_dock::Category;
use super::curve_popover::Popover;
use super::document::{self, quoted};
use super::inspector::{self, Kind, Property};
use super::scene_tree::SceneTree;
use super::{Drag, EngineWorkspaceView, Hit};

impl EngineWorkspaceView {
    /// Where the box of `property` was last painted.
    pub(super) fn property_area(&self, property: &Property, bounds: Rect) -> Rect {
        self.hits
            .borrow()
            .iter()
            .rfind(|region| matches!(&region.hit, Hit::Property(painted) if painted == property))
            .map_or_else(
                || {
                    let inspect = self.layout(bounds).inspect;
                    Rect::new(
                        inspect.x + 8.0,
                        inspect.y + 60.0,
                        inspect.width - 16.0,
                        24.0,
                    )
                },
                |region| region.area,
            )
    }

    /// Opens the picker or the curve editor beside a field.
    pub(super) fn open_popover(&mut self, property: Property, bounds: Rect) {
        let Some(id) = self.owner(&property) else { return };
        let anchor = self.property_area(&property, bounds);
        let Some(doc) = &self.document else { return };
        let raw = inspector::value(doc, id, &property);
        self.popup = None;
        self.edit = None;
        if property.kind == Kind::Curve {
            self.popover = Some(Popover::curve(id, property, &raw, anchor));
        } else {
            self.popover = None;
            self.begin_pick(id, property, &raw, anchor);
        }
    }

    /// `F9`: shapes the first easing of the selection. Whether it has one.
    pub(crate) fn edit_curve(&mut self) -> bool {
        let found = self
            .hits
            .borrow()
            .iter()
            .find_map(|region| match &region.hit {
                Hit::Property(property) if property.kind == Kind::Curve => {
                    Some((property.clone(), region.area))
                }
                _ => None,
            });
        let Some((property, area)) = found else { return false };
        let (Some(id), Some(doc)) = (self.owner(&property), &self.document) else { return false };
        let raw = inspector::value(doc, id, &property);
        self.popup = None;
        self.edit = None;
        self.popover = Some(Popover::curve(id, property, &raw, area));
        true
    }

    /// Writes what the popover holds, as part of a drag or as a step of its own.
    pub(super) fn write_popover(&mut self, record: bool) {
        let Some(popover) = &self.popover else { return };
        let (id, property, value) = (popover.id, popover.property.clone(), popover.value());
        let result = self.write_everywhere(id, &property, &value, record);
        self.result(result);
    }

    /// Sets a bounded field to where `x` is on its slider.
    pub(super) fn slide(&mut self, x: f32) {
        let Some(Drag::Range {
            id, property, bar, ..
        }) = &self.drag
        else {
            return;
        };
        let (id, bar, property) = (*id, *bar, property.clone());
        let Some((minimum, maximum)) = property.range else {
            return;
        };
        let at = ((x - bar.x) / bar.width.max(1.0)).clamp(0.0, 1.0);
        let value = f64::from(minimum + at * (maximum - minimum));
        let value = property.unit.even(value, [minimum, maximum].map(f64::from), inspector::whole(&property.key)) as f32;
        // An angle stays one.
        let now = self.shown_value(id, &property).unwrap_or_default();
        let unit = document::measure(&now).map_or("", |(_, unit)| unit);
        let _ = self.write_everywhere(id, &property, &format!("{value}{unit}"), false);
    }

    /// The name of a dropped asset's entity: its file's, with a number if that is taken.
    fn free_name(&self, path: &std::path::Path) -> String {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let stem = file
            .strip_suffix(".prefab.hor")
            .unwrap_or_else(|| file.split('.').next().unwrap_or("Entity"));
        let stem = if stem.is_empty() { "Entity" } else { stem };
        let taken = |name: &str| {
            self.document
                .as_ref()
                .is_some_and(|doc| doc.entities.iter().any(|node| node.name == name))
        };
        if !taken(stem) {
            return stem.to_owned();
        }
        (2..10_000)
            .map(|number| format!("{stem}{number}"))
            .find(|name| !taken(name))
            .unwrap_or_else(|| stem.to_owned())
    }

    /// Adds the picture or prefab at `path` as a child of `parent`, and selects it.
    pub(super) fn spawn_asset(&mut self, path: PathBuf, parent: Option<usize>, at: Vec2) {
        let relative = self.reference(&path);
        let (kind, reference) = match Category::path(&path) {
            Some(Category::Sprites) => (Some("Sprite2D"), ("asset", &*relative)),
            Some(Category::Prefabs) => (None, ("prefab", &*relative)),
            Some(Category::Models) if self.is_3d() => (None, ("asset", &*relative)),
            _ => return,
        };
        if self.is_3d() {
            self.spawn_3d(&path, parent, None);
            return;
        }
        let name = self.free_name(&path);
        let Some(doc) = &mut self.document else {
            return;
        };
        let before = doc.entities.len();
        let under = doc.place_for(parent);
        let result = doc.create(parent, &name, kind.map(|kind| (kind, "")), at, Some(reference));
        let added = (doc.entities.len() > before)
            .then(|| doc.entities.iter().rposition(|node| node.parent == under))
            .flatten();
        self.result(result);
        if added.is_some() {
            self.select(added);
        }
    }

    /// An asset let go over the view lands where it is; over the tree, under the row it is on.
    pub(super) fn drop_asset(&mut self, index: usize, at: Vec2, bounds: Rect, held: horizon_input::Modifiers) {
        let layout = self.layout(bounds);
        let Some(path) = self.dock.files.get(index).cloned() else {
            return;
        };
        if self.editors.is_in_front() && !layout.dock.contains(at) {
            // The scene is behind another editor.
        } else if layout.view.contains(at) && self.is_3d() {
            self.drop_3d(path, at, layout.view, held);
        } else if layout.view.contains(at) {
            let world = self
                .viewport
                .snapped(self.viewport.to_world(layout.view, at));
            self.spawn_asset(path, None, world);
        } else if SceneTree::list(layout.tree).contains(at) && !self.tree.remote {
            let parent = match self.hit(at) {
                Some(Hit::Entity(id) | Hit::Visibility(id) | Hit::Lock(id) | Hit::Fold(id)) => {
                    Some(id)
                }
                // Beside the members of a group.
                Some(Hit::Group(key)) => self
                    .document
                    .as_ref()
                    .and_then(|doc| self.tree.group_parent(doc, key)),
                _ => None,
            };
            self.spawn_asset(path, parent, Vec2::ZERO);
        } else if layout.inspect.contains(at)
            && let Some(Hit::Property(property)) = self.hit(at)
            && property.kind == Kind::Reference
        {
            self.name_file(&property, &path);
        }
    }

    /// Writes a file that was let go over a field of the inspector into it, if it is one the field can name.
    pub(super) fn name_file(&mut self, property: &Property, path: &Path) {
        let (Some(id), Some(document)) = (self.selected(), &self.document) else { return };
        let now = inspector::value(document, id, property);
        let file = self.reference(path);
        match self.files_for(id, property, &now) {
            Some((wanted, what)) if Category::path(path) != Some(wanted) || self.dock.is_animation(path) => {
                self.push_console(format!("{file} is no file for this field, which takes {what}"), true);
            }
            _ => {
                self.write_property(id, property, &quoted(&file));
            }
        }
    }

    /// Opens the folds that hide `id` in the tree and scrolls to it.
    pub(super) fn reveal(&mut self, id: usize) {
        let Some(doc) = &self.document else {
            return;
        };
        self.tree.filter.clear();
        self.tree.remote = false;
        let height = SceneTree::list(self.tree_area.get()).height;
        self.tree.reveal(doc, id, height);
    }

    /// Writes the clip editor's sheet beside its picture.
    pub(super) fn save_clip(&mut self) -> Option<(PathBuf, String)> {
        match self.dock.anim.save_sheet() {
            Ok((path, clip)) => {
                self.refresh_files();
                self.push_console(format!("Saved {}", path.display()), false);
                Some((path, clip))
            }
            Err(error) => {
                self.push_console(error, true);
                None
            }
        }
    }

    /// Gives the clip to the `Sprite2D` of the selection.
    pub(super) fn apply_clip(&mut self) {
        let Some(id) = self.selected() else {
            self.push_console("Select an entity to give the clip to.".into(), true);
            return;
        };
        let Some((path, clip)) = self.save_clip() else {
            return;
        };
        let sheet = quoted(&self.reference(&path));
        let clip = quoted(&clip);
        let Some(doc) = &mut self.document else {
            return;
        };
        let sprite = doc.entities[id]
            .components
            .iter()
            .position(|component| component.kind.rsplit('.').next() == Some("Sprite2D"));
        let result = match sprite {
            Some(component) => doc.write_fields(
                id,
                Some(component),
                vec![("asset".into(), sheet), ("sprite_name".into(), clip)],
            ),
            None => doc.add_component_with_fields(
                id,
                "Sprite2D",
                &[("asset", &sheet), ("sprite_name", &clip)],
            ),
        };
        self.result(result);
    }

    /// Closes the popover once a click lands outside of it.
    pub(super) fn close_popover_for(&mut self, hit: &Hit) {
        if !matches!(
            hit,
            Hit::Popover(_)
                | Hit::PopoverBody
                | Hit::PopoverClose
                | Hit::PopoverPreset(_)
                | Hit::PopoverText
        ) {
            self.popover = None;
        }
    }

    /// The popover's buttons.
    pub(super) fn popover_hit(&mut self, hit: &Hit, ctx: &mut EventCtx) {
        match *hit {
            Hit::PopoverClose => self.popover = None,
            Hit::PopoverPreset(index) => {
                if let Some(popover) = &mut self.popover {
                    popover.preset(index);
                }
                self.write_popover(true);
            }
            Hit::PopoverText => {
                if let Some(popover) = self.popover.take() {
                    let value = popover.value();
                    ctx.copy_text(value.clone());
                    self.edit_field(popover.id, popover.property, &value, None);
                }
            }
            _ => {}
        }
    }
}
