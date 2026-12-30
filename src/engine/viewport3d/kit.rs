//! Places matching prefab pieces singly, in rows or in areas.

use std::path::Path;

use glam::{Affine3A, Quat, Vec2, Vec3};
use horizon::components3d::KitPiece3D;
use horizon::scene::{EntityId, Spatial, Transform3D, World};
use horizon_core::Rect;
use horizon_ui::{Theme, overlay::Shape};

use super::super::document::{Document, Place3, stem_of};
use super::super::{EngineWorkspaceView, gizmos3d};
use super::scattering::Offers;
use super::tool_panel::{Line, Part};
use super::{Hold, Viewport3D, plane_meets};

pub(super) const PALETTE: u8 = 130;
const MODE: u8 = 131;
const TURN: u8 = 132;
const CLOSE: u8 = 133;
const SIDES: [Vec3; 6] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Y,
    Vec3::NEG_Y,
    Vec3::Z,
    Vec3::NEG_Z,
];
const MOST: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::engine) enum Layout {
    #[default]
    Piece,
    Row,
    Area,
}

#[derive(Default)]
pub(super) struct Kit {
    file: String,
    piece: Option<KitPiece3D>,
    ghost: Option<EntityId>,
    turn: u8,
    layout: Layout,
    first: Option<Vec3>,
    last: Option<Vec3>,
    snapped: Option<Vec3>,
}

impl Kit {
    fn lines(&self, loading: bool, empty: bool) -> Vec<Line> {
        let name = if self.file.is_empty() {
            "Choose a piece"
        } else {
            stem_of(&self.file)
        };
        let layout = match self.layout {
            Layout::Piece => 0,
            Layout::Row => 1,
            Layout::Area => 2,
        };
        let mut lines = vec![
            Line::Title("Building Kit"),
            Line::Menu(
                PALETTE,
                "Piece",
                name.into(),
                "Choose a prefab with KitPiece3D",
            ),
            Line::Pick(
                MODE,
                &["Piece", "Row", "Area"],
                layout,
                "How dragging places pieces",
            ),
            Line::Buttons(vec![
                (CLOSE, "Done".into(), "Put away the kit"),
                (TURN, "Turn 90°".into(), "Rotate the piece (R)"),
            ]),
        ];
        if loading {
            lines.push(Line::Note("Reading project kit pieces…".into()));
        } else if empty {
            lines.push(Line::Note("Add KitPiece3D to the root of a 3D prefab to use it here.".into()));
        } else if self.snapped.is_some() {
            lines.push(Line::Note("Matching kit connection".into()));
        }
        lines
    }
}

/// The dimensions and connection names of a prefab, without requiring any cooked geometry.
pub(in crate::engine) fn piece(root: &Path, file: &str) -> Result<KitPiece3D, String> {
    use horizon::render3d::nanite::mesh3d::import::FolderFiles;
    let path = FolderFiles::in_project(root, file)
        .and_then(|files| files.resolve(file))
        .map_err(|why| why.to_string())?;
    let document = Document::load_alone(&path)?;
    if !document.is_3d() || !document.format.prefab() {
        return Err("A kit piece is a 3D prefab.".into());
    }
    let index = document
        .root_of_prefab()
        .ok_or("The prefab has no root entity.")?;
    let mut scene = super::super::world3d::DocumentWorld3D::new(root);
    scene.read(&document);
    let selected = scene
        .id_of(index)
        .and_then(|id| scene.world.get::<KitPiece3D>(id))
        .ok_or("The root of the prefab needs KitPiece3D.")?;
    valid_piece(selected)?;
    Ok(selected.clone())
}

fn valid_piece(piece: &KitPiece3D) -> Result<(), String> {
    if !piece.size.is_finite() || piece.size.min_element() < 0.01 || piece.sides.len() > 6 {
        return Err("A kit piece needs positive dimensions and up to six connection names.".into());
    }
    Ok(())
}

pub(in crate::engine) fn placements(
    piece: &KitPiece3D,
    turn: u8,
    layout: Layout,
    first: Vec3,
    last: Vec3,
) -> Result<Vec<Place3>, String> {
    valid_piece(piece)?;
    if !first.is_finite() || !last.is_finite() {
        return Err("Give finite positions for the kit.".into());
    }
    let yaw = f32::from(turn % 4) * 90.0;
    let rotation = Quat::from_rotation_y(yaw.to_radians());
    let by = rotation.inverse() * (last - first);
    let mut length = (by.x / piece.size.x).round();
    let mut depth = (by.z / piece.size.z).round();
    match layout {
        Layout::Piece => {
            length = 0.0;
            depth = 0.0;
        }
        Layout::Row if depth.abs() > length.abs() => length = 0.0,
        Layout::Row => depth = 0.0,
        Layout::Area => {}
    }
    if (length.abs() + 1.0) * (depth.abs() + 1.0) > MOST as f32 {
        return Err("Place up to 256 pieces in one row or area.".into());
    }
    let sign = |delta: f32| if delta < 0.0 { -1.0 } else { 1.0 };
    let mut poses = Vec::new();
    for row in 0..=depth.abs() as usize {
        for col in 0..=length.abs() as usize {
            let offset = Vec3::new(
                col as f32 * piece.size.x * sign(length),
                0.0,
                row as f32 * piece.size.z * sign(depth),
            );
            poses.push(Place3 {
                position: first + rotation * offset,
                rotation: Vec3::new(0.0, yaw, 0.0),
                scale: Vec3::ONE,
            });
        }
    }
    Ok(poses)
}

/// A socket is at the centre of a side. The origin in the kit prefab is centred in X/Z and at its base in Y.
fn socket(piece: &KitPiece3D, side: usize) -> Vec3 {
    Vec3::Y * piece.size.y * 0.5 + SIDES[side] * piece.size * 0.5
}

pub(in crate::engine) fn snap(
    world: &World,
    ignore: Option<EntityId>,
    piece: &KitPiece3D,
    turn: u8,
    point: Vec3,
    reach: f32,
) -> Option<Vec3> {
    snap_by(world, ignore, piece, turn, |_, place| {
        let distance = point.distance_squared(place);
        (distance <= reach * reach).then_some(distance)
    })
}

fn snap_by(
    world: &World,
    ignore: Option<EntityId>,
    piece: &KitPiece3D,
    turn: u8,
    score: impl Fn(Vec3, Vec3) -> Option<f32>,
) -> Option<Vec3> {
    let turn = Quat::from_rotation_y((f32::from(turn % 4) * 90.0).to_radians());
    let mut best: Option<(f32, Vec3)> = None;
    for (id, other) in world.query::<KitPiece3D>() {
        if ignore == Some(id) || !world.hierarchy_enabled(id) || valid_piece(other).is_err() {
            continue;
        }
        let Some(place) = world.world_matrix(id) else {
            continue;
        };
        for (other_side, name) in other
            .sides
            .iter()
            .take(6)
            .enumerate()
            .filter(|(_, name)| !name.is_empty())
        {
            let direction = place
                .transform_vector3(SIDES[other_side])
                .normalize_or_zero();
            let socket_at = place.transform_point3(socket(other, other_side));
            for (side, same) in piece.sides.iter().take(6).enumerate() {
                if same != name || (turn * SIDES[side]).dot(direction) > -0.99 {
                    continue;
                }
                let to = socket_at - turn * socket(piece, side);
                if let Some(distance) = score(socket_at, to)
                    && best.is_none_or(|(best, _)| distance < best)
                {
                    best = Some((distance, to));
                }
            }
        }
    }
    best.map(|(_, at)| at)
}

impl EngineWorkspaceView {
    pub(in super::super) fn begin_kit(&mut self) {
        let Some(view) = self.view3d.get_mut() else {
            return;
        };
        if self.running {
            return;
        }
        view.keep_scene_tool(super::SceneTool::Kit);
        view.kit.get_or_insert_default();
        view.art = None;
        self.offer(Offers::Kit);
    }

    pub(super) fn kit_offers(&self) -> Vec<(String, String)> {
        let held = self.view3d.borrow();
        let Some(view) = held.as_ref() else { return Vec::new() };
        let folder = view
            .kit.as_ref()
            .map(|kit| &kit.file)
            .filter(|asset| !asset.is_empty())
            .and_then(|asset| Path::new(asset).parent());
        let mut files: Vec<_> = view.kit_catalogue.entries().iter().filter(|(_, piece)| piece.is_some()).map(|(file, _)| file.clone()).collect();
        files.sort_by_key(|file| {
            (
                folder.is_some_and(|folder| Path::new(file).parent() != Some(folder)),
                file.clone(),
            )
        });
        files.into_iter().map(|file| (file.clone(), file)).collect()
    }

    pub(super) fn take_kit(&mut self, file: &str) {
        let Some(view) = self.view3d.get_mut() else { return };
        let result = view.kit_catalogue.get(file).cloned()
            .ok_or_else(|| "This prefab is no longer in the kit list.".to_owned())
            .and_then(|piece| {
            let ghost = view.scene.preview_prefab(file)?;
            let kit = view.kit.get_or_insert_default();
            if let Some(old) = kit.ghost.replace(ghost) {
                view.scene.world.destroy(old);
            }
            kit.file = file.into();
            kit.piece = Some(piece);
            view.scene.world.set_entity_enabled(ghost, false);
            Ok(())
        });
        self.result(result);
    }

    pub(super) fn press_kit(&mut self, action: Part) {
        if action == Part::Press(PALETTE) {
            return self.offer(Offers::Kit);
        }
        let Some(view) = self.view3d.get_mut() else {
            return;
        };
        let Some(kit) = &mut view.kit else { return };
        match action {
            Part::Pick(MODE, mode) => {
                kit.layout = [Layout::Piece, Layout::Row, Layout::Area][usize::from(mode)]
            }
            Part::Press(TURN) => kit.turn = (kit.turn + 1) % 4,
            Part::Press(CLOSE) => view.clear_kit(),
            _ => {}
        }
    }

    pub(super) fn kit_key(&mut self, key: super::Key, point: Option<Vec2>, area: Rect) -> bool {
        if self
            .view3d
            .get_mut()
            .as_ref()
            .is_none_or(|view| view.kit.is_none() || view.drags())
        {
            return false;
        }
        match key {
            super::Key::R => {
                self.press_kit(Part::Press(TURN));
                if let Some(point) = point {
                    self.move_kit(point, area);
                }
            }
            super::Key::Escape => self.press_kit(Part::Press(CLOSE)),
            _ => return false,
        }
        true
    }

    pub(super) fn begin_kit_place(&mut self, pointer: Vec2, area: Rect) -> bool {
        if !self.move_kit(pointer, area) {
            return false;
        }
        let Some(view) = self.view3d.get_mut() else {
            return false;
        };
        let Some(kit) = &mut view.kit else {
            return false;
        };
        kit.first = kit.last;
        view.take_hold(Hold::Kit, pointer);
        true
    }

    pub(super) fn move_kit(&mut self, pointer: Vec2, area: Rect) -> bool {
        let Some(view) = self.view3d.get_mut() else {
            return false;
        };
        let Some(kit) = view.kit.as_ref().filter(|kit| kit.piece.is_some()) else {
            return false;
        };
        let sight = view.stage.sight(area);
        let world = &view.scene.world;
        let without = kit.ghost.into_iter().flat_map(|ghost| world.subtree(ghost, true)).collect();
        let at = if let Some(first) = kit.first {
            plane_meets(sight.ray(pointer), first, Vec3::Y)
        } else {
            view.place_under(pointer, area, &without)
        };
        let Some(at) = at else {
            return false;
        };
        let grid = view.grid.unwrap_or(0.05);
        let mut here = Vec3::new((at.x / grid).round() * grid, at.y, (at.z / grid).round() * grid);
        if kit.first.is_none() {
            here.y = view.ground_near(here, &without).unwrap_or(at.y);
        }
        let kit = view.kit.as_mut().unwrap();
        kit.snapped = if kit.first.is_none() {
            let piece = kit.piece.as_ref().unwrap();
            snap_by(world, kit.ghost, piece, kit.turn, |socket, _| {
                let distance = sight.on_screen(socket)?.distance_squared(pointer);
                let nearby = socket.distance(at) <= piece.size.length().max(1.0);
                (nearby && distance <= 24.0 * 24.0).then_some(distance)
            })
        } else {
            kit.snapped
        };
        let place = match (kit.layout, kit.first) {
            (Layout::Piece, Some(first)) => first,
            (_, Some(_)) => here,
            (_, None) => kit.snapped.unwrap_or(here),
        };
        kit.last = Some(place);
        if let Some(ghost) = kit.ghost {
            let rotation = Quat::from_rotation_y((kit.turn as f32 * 90.0).to_radians());
            let pose = Transform3D {
                position: place,
                rotation,
                ..Default::default()
            };
            view.scene.world.set_spatial(ghost, Spatial::D3(pose));
            view.scene.world.set_entity_enabled(ghost, true);
            view.scene.world.snap(ghost);
        }
        true
    }

    pub(super) fn end_kit(&mut self, keep: bool) {
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else {
            return;
        };
        let Some(kit) = &mut view.kit else { return };
        let (Some(piece), Some(first), Some(last)) = (&kit.piece, kit.first.take(), kit.last)
        else {
            return;
        };
        if !keep {
            return;
        }
        let result = placements(piece, kit.turn, kit.layout, first, last)
            .and_then(|poses| document.place_prefabs(None, &kit.file, stem_of(&kit.file), &poses));
        self.result(result);
    }
}

impl Viewport3D {
    pub(super) fn kit_lines(&self) -> Option<Vec<Line>> {
        self.kit.as_ref().map(|kit| kit.lines(self.kit_catalogue.busy(), !self.kit_catalogue.entries().values().any(Option::is_some)))
    }

    pub(super) fn clear_kit(&mut self) {
        if let Some(ghost) = self.kit.take().and_then(|kit| kit.ghost) {
            self.scene.world.destroy(ghost);
        }
    }

    pub(super) fn kit_shapes(&self, theme: &Theme) -> Vec<Shape> {
        let Some(kit) = &self.kit else {
            return Vec::new();
        };
        let (Some(piece), Some(first), Some(last)) = (&kit.piece, kit.first, kit.last) else {
            return Vec::new();
        };
        let Ok(poses) = placements(piece, kit.turn, kit.layout, first, last) else {
            return Vec::new();
        };
        let key = piece.size * 0.5;
        poses
            .into_iter()
            .map(|pose| {
                let matrix = pose.matrix() * Affine3A::from_translation(Vec3::Y * key.y);
                gizmos3d::edges((matrix, key), theme)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_twenty_rotated_pieces_uses_the_local_length() {
        let piece = KitPiece3D::default();
        let result = placements(&piece, 1, Layout::Row, Vec3::ZERO, Vec3::NEG_Z * 38.0).unwrap();
        assert_eq!(result.len(), 20);
        assert!(result[19].position.distance(Vec3::NEG_Z * 38.0) < 0.001);
    }

    #[test]
    fn a_piece_follows_the_pointer_to_a_raised_surface() {
        use crate::engine::script_saved_tests::Shown;
        use horizon::scene_view::ViewCamera;

        let root = tempfile::tempdir().unwrap();
        let scene = "scene 3d\nentity Ground { position: (0, 2, 0), PrototypeBlock3D block { size: (20, 1, 20) } }\n";
        let mut shown = Shown::new(scene);
        shown.view_mut().project = Some(root.path().to_path_buf());
        shown.look();
        let area = Rect::new(0.0, 0.0, 800.0, 600.0);
        let view = shown.view_mut();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        viewport.stage.camera = ViewCamera::towards(Vec3::new(5.0, 7.0, 8.0), Vec3::Y * 2.5);
        viewport.kit = Some(Kit { piece: Some(KitPiece3D::default()), ..Kit::default() });

        assert!(view.move_kit(area.center(), area));
        let position = view.view3d.get_mut().as_ref().unwrap().kit.as_ref().unwrap().last.unwrap();
        assert!(position.distance(Vec3::Y * 2.5) < 0.01, "{position}");
    }

    #[test]
    fn matching_top_socket_places_a_second_storey() {
        let mut world = World::new();
        let wall = world.spawn("First storey");
        let part = KitPiece3D {
            size: Vec3::new(2.0, 2.7, 0.25),
            sides: ["", "", "wall", "wall"].map(str::to_owned).to_vec(),
        };
        world.add(wall, part.clone());
        world.set_spatial(wall, Spatial::D3(Transform3D::at(Vec3::Y * 1.5)));
        let top = Vec3::Y * 4.2;
        let snapped = snap_by(&world, None, &part, 0, |socket, _| {
            let distance = socket.distance_squared(top);
            (distance < 0.01).then_some(distance)
        });
        assert!(snapped.unwrap().distance(top) < 0.001);
    }

    #[test]
    fn rotated_right_side_matches_the_neighbours_front_and_keeps_the_base_height() {
        let mut world = World::new();
        let id = world.spawn("Existing");
        let piece = KitPiece3D {
            sides: ["", "", "", "", "", "wall"].map(str::to_owned).to_vec(),
            ..KitPiece3D::default()
        };
        world.add(id, piece.clone());
        world.set_spatial(id, Spatial::D3(Transform3D::at(Vec3::Y * 2.0)));
        let part = KitPiece3D {
            sides: ["", "wall"].map(str::to_owned).to_vec(),
            ..piece
        };
        let target = Vec3::new(0.0, 2.0, -1.125);
        assert!(
            snap(&world, None, &part, 1, target, 0.2)
                .unwrap()
                .distance(target)
                < 0.001
        );
    }


    #[test]
    fn opening_the_palette_starts_a_background_read_of_five_hundred_prefabs() {
        use crate::engine::script_saved_tests::Shown;

        let root = tempfile::tempdir().unwrap();
        let mut files = Vec::new();
        for number in 0..500 {
            let file = root.path().join(format!("Wall{number:03}.prefab.hor"));
            std::fs::write(&file, "prefab 3d\nentity Wall { KitPiece3D piece {} }\n").unwrap();
            files.push(file);
        }
        let mut shown = Shown::new("scene 3d\n");
        shown.view_mut().project = Some(root.path().to_path_buf());
        shown.look();
        let view = shown.view_mut();
        view.dock_mut().set_files(Some(root.path()), files);
        let began = std::time::Instant::now();
        view.begin_kit();
        let open_ms = began.elapsed().as_secs_f64() * 1000.0;
        eprintln!("Opening the palette of 500 prefabs took {open_ms:.2} ms");
        assert!(open_ms < 16.0);
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while viewport.kit_catalogue.busy() {
            viewport.kit_catalogue.poll();
            assert!(std::time::Instant::now() < deadline, "the kit did not index its prefabs");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        eprintln!("Reading the 500 kit pieces finished in {:.2} ms", began.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(viewport.kit_catalogue.entries().values().flatten().count(), 500);
    }


    #[test]
    fn a_pointer_can_start_a_row_on_the_second_storey_and_undo_the_whole_row() {
        use crate::engine::script_saved_tests::Shown;
        use horizon::scene_view::ViewCamera;

        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("project.hor"), "project { name: \"Kit Test\", namespace: Kit.Test }").unwrap();
        std::fs::create_dir(root.path().join("prefabs")).unwrap();
        std::fs::write(root.path().join("prefabs/wall.prefab.hor"), "prefab 3d\nentity Wall { KitPiece3D kit { size: (2, 2.7, 0.25), sides: [\"\", \"\", \"wall\", \"wall\"] } }\n").unwrap();
        let source = "scene 3d\nentity Base {\n    position: (0, 1, 0),\n    KitPiece3D kit { size: (2, 2.7, 0.25), sides: [\"\", \"\", \"wall\", \"wall\"] },\n    entity Solid { position: (0, 1.35, 0), PrototypeBlock3D block { size: (2, 2.7, 0.25) } },\n}\n";
        let mut shown = Shown::new(source);
        let view = shown.view_mut();
        view.project = Some(root.path().to_path_buf());
        view.document = Some(Document::parse(root.path().join("Wall.scene.hor"), source.into()).unwrap());
        shown.look();
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let view = shown.view_mut();
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        let top = Vec3::Y * 3.7;
        let eye = ViewCamera::towards(Vec3::new(6.0, 10.0, 10.0), top);
        let sight = eye.sight(area);
        viewport.stage.camera = eye;
        let file = "prefabs/wall.prefab.hor";
        viewport.kit = Some(Kit {
            file: file.into(),
            piece: Some(piece(root.path(), file).unwrap()),
            layout: Layout::Row,
            ..Default::default()
        });
        assert!(view.begin_kit_place(sight.on_screen(top).unwrap(), area));
        let kit = view.view3d.get_mut().as_ref().unwrap().kit.as_ref().unwrap();
        assert!(kit.first.unwrap().distance(top) < 0.01);
        assert!(kit.snapped.unwrap().distance(top) < 0.01);
        assert!(view.move_kit(sight.on_screen(top + Vec3::X * 6.0).unwrap(), area));
        view.end_kit(true);
        let document = view.document.as_mut().unwrap();
        assert_eq!(document.source.matches(": prefabs.wall").count(), 4);
        document.undo();
        assert_eq!(document.source, source);
    }
}
