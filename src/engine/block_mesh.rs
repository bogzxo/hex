//! Reads, writes and edits the polygon file of a BlockMesh3D.

use std::path::{Component, Path};

use glam::Vec3;
use horizon::build3d::{EditError, PolygonMesh, Selection};
use sha2::{Digest, Sha256};

use super::document::{self, Document, Write};
use super::file_editor::{ProjectSave, project_file, save_project_file};

pub(super) const BLOCK_MESH: &str = "BlockMesh3D";

pub(super) enum Operation {
    Move(Vec3),
    Extrude(f32),
    Inset(f32),
    Bevel(f32),
    Cut(Vec3, Vec3, u8),
    Delete,
    Material(u8, glam::Vec2, f32),
}

pub(super) fn apply(
    mesh: &mut PolygonMesh,
    selected: Selection,
    op: Operation,
) -> Result<(), String> {
    use Operation as Op;
    let result = match (op, selected) {
        (Op::Move(delta), selected) => mesh.move_selection(selected, delta),
        (Op::Extrude(metres), Selection::Face(face)) => mesh.extrude(face, metres),
        (Op::Inset(metres), Selection::Face(face)) => mesh.inset(face, metres),
        (Op::Bevel(metres), Selection::Edge(a, b)) => mesh.bevel(a, b, metres),
        (Op::Cut(point, normal, material), _) => mesh.cut(point, normal, material),
        (Op::Delete, selected) => mesh.delete(selected),
        (Op::Material(material, size, turn), Selection::Face(face)) => {
            mesh.material(face, material, size, turn)
        }
        _ => return Err("Select a face or edge that this tool can edit.".into()),
    };
    result.map_err(|why| why.to_string())
}

pub(super) fn read(root: &Path, file: &str) -> Result<PolygonMesh, String> {
    let path = Path::new(file);
    if !path
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err("The block file must be inside the project.".into());
    }
    let root = root.canonicalize().map_err(|why| why.to_string())?;
    let file = root
        .join(path)
        .canonicalize()
        .map_err(|why| why.to_string())?;
    if !file.starts_with(&root) {
        return Err("The block file must be inside the project.".into());
    }
    let file = std::fs::File::open(file).map_err(|why| why.to_string())?;
    let mesh: PolygonMesh = serde_json::from_reader(file).map_err(|why| why.to_string())?;
    mesh.validate().map_err(|why| why.to_string())?;
    Ok(mesh)
}

/// A shape has a content-addressed name. Older versions still belong to Undo and to other entities.
pub(super) struct ShapeFile {
    root: std::path::PathBuf,
    relative: String,
    data: Vec<u8>,
}

impl ShapeFile {
    pub fn prepare(root: &Path, scene: &Path, mesh: &PolygonMesh) -> Result<Self, String> {
        let root = root.canonicalize().map_err(|why| why.to_string())?;
        let name = scene
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("The scene needs a file name.")?;
        let scene = if scene.is_absolute() {
            scene.to_path_buf()
        } else {
            root.join(scene)
        };
        let beside = scene
            .parent()
            .ok_or("The scene needs a folder.")?
            .canonicalize()
            .map_err(|why| why.to_string())?;
        let beside = beside
            .strip_prefix(&root)
            .map_err(|_| "The scene must be inside the project.")?;
        let data = serde_json::to_vec_pretty(mesh).map_err(|why| why.to_string())?;
        let file = format!("{:x}.block.json", Sha256::digest(&data));
        let relative = beside
            .join(format!("{name}.shapes"))
            .join(file)
            .to_string_lossy()
            .replace('\\', "/");
        Ok(Self {
            root,
            relative,
            data,
        })
    }

    pub fn reference(&self) -> &str {
        &self.relative
    }

    pub fn write(&self) -> Result<(), String> {
        let relative = Path::new(&self.relative);
        let target = project_file(&self.root, relative)?;
        let same = |bytes: &[u8]| bytes == self.data.as_slice();
        let occupied = || "The shape file already exists with different contents.".to_owned();
        match std::fs::read(target) {
            Ok(bytes) => return if same(&bytes) { Ok(()) } else { Err(occupied()) },
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => {}
            Err(why) => return Err(why.to_string()),
        }
        match save_project_file(&self.root, relative, &self.data, |before| before.is_none())? {
            ProjectSave::Written => Ok(()),
            ProjectSave::Changed(Some(bytes)) if same(&bytes) => Ok(()),
            ProjectSave::Changed(_) => Err(occupied()),
        }
    }
}

fn store(root: &Path, scene: &Path, mesh: &PolygonMesh) -> Result<String, String> {
    let file = ShapeFile::prepare(root, scene, mesh)?;
    file.write()?;
    Ok(file.relative)
}

pub(super) fn file(document: &Document, index: usize) -> Option<String> {
    use super::floor_plan::component;
    let part = component(document, index, BLOCK_MESH)?;
    let fields = &document.entities[index].components[part].fields;
    let value = document::field_value(fields, &document.source, &["mesh"])?;
    Some(document::unquote(value))
}

pub(super) fn save(
    root: &Path,
    document: &mut Document,
    index: usize,
    mesh: &PolygonMesh,
) -> Result<(), String> {
    let file = store(root, &document.path, mesh)?;
    set_file(document, index, &file)
}

pub(super) fn paint_face(
    root: &Path,
    document: &mut Document,
    index: usize,
    mesh: &PolygonMesh,
    materials: &[String],
) -> Result<(), String> {
    let part = super::floor_plan::component(document, index, BLOCK_MESH)
        .ok_or("This entity has no edited block.")?;
    let file = store(root, &document.path, mesh)?;
    let materials = materials.iter().map(|asset| document::quoted(asset)).collect::<Vec<_>>().join(", ");
    document.write_all(vec![(index, Write::Fields(Some(part), vec![
        ("mesh".into(), document::quoted(&file)),
        ("materials".into(), format!("[{materials}]")),
    ]))], true)
}

pub(super) fn set_file(document: &mut Document, index: usize, file: &str) -> Result<(), String> {
    let part = super::floor_plan::component(document, index, BLOCK_MESH)
        .ok_or("This entity has no edited block.")?;
    document.write_field(index, Some(part), "mesh", document::quoted(file))
}

pub(super) fn convert(
    root: &Path,
    document: &mut Document,
    index: usize,
    world: &horizon::scene::World,
    id: horizon::scene::EntityId,
) -> Result<(), String> {
    let path = document.path.clone();
    convert_with(document, index, world, id, |mesh| store(root, &path, &mesh))
}

pub(super) fn convert_with(
    document: &mut Document,
    index: usize,
    world: &horizon::scene::World,
    id: horizon::scene::EntityId,
    file_of: impl FnOnce(PolygonMesh) -> Result<String, String>,
) -> Result<(), String> {
    use super::floor_plan::{PLAN, component};
    use horizon::components3d::{FloorPlan3D, PrototypeBlock3D, block_tree, floor_plan};
    let plan = world.get::<FloorPlan3D>(id);
    let block = world.get::<PrototypeBlock3D>(id);
    let (mesh, source, collision, materials) =
        if let (Some(plan), Some(geometry)) = (plan, floor_plan(world, id)) {
            let mesh = geometry.solid().map_err(|why| why.to_string())?;
            let materials = mesh
                .slots
                .iter()
                .map(|slot| {
                    match slot.name.as_str() {
                        "Outer" => plan.outer_material.as_str(),
                        "Inner" => plan.inner_material.as_str(),
                        "Floor" => plan.floor_material.as_str(),
                        "Roof" => plan.roof_material.as_str(),
                        "Trim" => plan.roof_trim().as_str(),
                        _ => "",
                    }
                    .to_owned()
                })
                .collect::<Vec<_>>();
            (mesh, PLAN, plan.collision, materials)
        } else if let (Some(block), Some(tree)) = (block, block_tree(world, id)) {
            (
                tree.mesh().map_err(|why| why.to_string())?,
                "PrototypeBlock3D",
                block.collision,
                Vec::new(),
            )
        } else {
            return Err("Select a block or a floor plan to edit its shape.".into());
        };
    let mesh = PolygonMesh::from_triangles(&mesh).map_err(|why| {
        match (source, why) {
            (PLAN, EditError::Intersection) => {
                "This floor plan can't be converted to an editable shape because some faces overlap.".into()
            }
            (PLAN, EditError::Face) => {
                "This floor plan can't be converted to an editable shape because some faces don't form flat polygons.".into()
            }
            (_, why) => why.to_string(),
        }
    })?;
    let file = file_of(mesh)?;
    let source = component(document, index, source).ok_or("Can't find the original shape.")?;
    let materials = format!(
        "[{}]",
        materials
            .iter()
            .map(|path| document::quoted(path))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let options = vec![
        ("mesh".into(), document::quoted(&file)),
        ("collision".into(), collision.to_string()),
        ("materials".into(), materials),
    ];
    let disabled = |part| Write::Fields(Some(part), vec![("enabled".into(), "false".into())]);
    let mut writes = vec![
        (index, disabled(source)),
        (index, Write::Component(BLOCK_MESH.into(), options)),
    ];
    if block.is_some() && plan.is_none() {
        writes.extend(document.children_of(index).filter_map(|child| {
            let part = component(document, child, "PrototypeBlock3D")?;
            let fields = &document.entities[child].components[part].fields;
            let value = document::field_value(fields, &document.source, &["csg"])?;
            matches!(value.trim(), "subtract" | "union").then(|| (child, disabled(part)))
        }));
    }
    document.write_all(writes, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::world3d::DocumentWorld3D;
    use glam::Vec2;
    use horizon::blockout3d::BlockSpec;

    fn house(points_turn: f32, entity_turn: f32, offset: f32) -> String {
        let turn = Vec2::from_angle(points_turn.to_radians());
        let outline = [[0., 0.], [8., 0.], [8., 4.], [5., 4.], [5., 7.], [0., 7.]]
            .map(|point| turn.rotate(Vec2::from_array(point)))
            .map(|point| format!("({:.8}, 0, {:.8})", point.x, point.y))
            .join(", ");
        let [a, b] = [Vec2::new(3., 0.), Vec2::new(3., 7.)].map(|point| turn.rotate(point));
        format!(
            "scene 3d\nentity House {{
                position: ({offset}, 0, {offset}), rotation: (0, {entity_turn}, 0),
                Path3D outline {{ points: [{outline}], closed: true, corners: sharp }},
                FloorPlan3D plan {{ height: 3, thickness: 0.2, floors: 2,
                    roof: gable, roof_pitch: 35deg, roof_overhang: 0.4,
                    inner_walls: [({:.8}, {:.8}, {:.8}, {:.8})] }},
                entity Door {{ Opening3D opening {{ wall: 0, along: 2, size: (1, 2), sill: 0, floor: 0 }} }},
                entity Window {{ Opening3D opening {{ wall: 0, along: 4.5, size: (1, 0.9), sill: 0.8, floor: 0 }} }},
                entity UpperWindow {{ Opening3D opening {{ wall: 2, along: 1.5, size: (1, 0.9), sill: 0.8, floor: 1 }} }},
            }}\n",
            a.x, a.y, b.x, b.y,
        )
    }

    #[test]
    fn refusing_a_turned_plan_leaves_the_house_and_scene_untouched() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("House.scene.hor");
        let source = house(17.0, 0.0, 0.0);
        std::fs::write(&path, &source).unwrap();
        let mut document = Document::parse(path.clone(), source.clone()).unwrap();
        let mut scene = DocumentWorld3D::new(root.path());
        assert!(scene.read(&document), "{:?}", scene.problems);
        let house = scene.id_of(0).unwrap();
        let plan = horizon::components3d::floor_plan(&scene.world, house).unwrap();
        assert_eq!(plan.openings.len(), 3);
        assert_eq!(plan.inner_walls.len(), 1);

        assert_eq!(
            convert(root.path(), &mut document, 0, &scene.world, house).unwrap_err(),
            "This floor plan can't be converted to an editable shape because some faces overlap."
        );
        assert_eq!(document.source, source);
        assert_eq!(std::fs::read(&path).unwrap(), source.as_bytes());
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn moving_and_turning_a_house_entity_keeps_its_editable_faces() {
        let mut original = None;
        for offset in [0.0, 2_000.0] {
            for turn in [17.0, 30.0, 45.0] {
                let root = tempfile::tempdir().unwrap();
                let path = root.path().join("House.scene.hor");
                let mut document = Document::parse(path, house(0.0, turn, offset)).unwrap();
                let mut scene = DocumentWorld3D::new(root.path());
                assert!(scene.read(&document), "{:?}", scene.problems);
                let house = scene.id_of(0).unwrap();
                let pose = scene.world.world_matrix(house).unwrap();
                assert_eq!(Vec3::from(pose.translation), Vec3::new(offset, 0.0, offset));
                assert!(pose.transform_vector3(Vec3::X).abs_diff_eq(
                    glam::Quat::from_rotation_y(turn.to_radians()) * Vec3::X, 1.0e-5,
                ));
                convert(root.path(), &mut document, 0, &scene.world, house)
                    .unwrap_or_else(|why| panic!("house at {offset} m, turned {turn} degrees: {why}"));
                let shape = read(root.path(), &file(&document, 0).unwrap()).unwrap();
                assert_eq!(&*original.get_or_insert_with(|| shape.clone()), &shape);
                assert!(scene.read(&document), "{:?}", scene.problems);
                assert_eq!(scene.world.world_matrix(scene.id_of(0).unwrap()).unwrap(), pose);
            }
        }
    }

    #[test]
    fn painting_a_face_saves_its_slot_and_shape_as_one_undo_step() {
        let root = tempfile::tempdir().unwrap();
        let source = "scene 3d\nentity Block { BlockMesh3D shape { mesh: \"old.block.json\" } }\n";
        let mut document = Document::parse(root.path().join("Blocks.scene.hor"), source.into()).unwrap();
        let mut mesh = PolygonMesh::from_triangles(&BlockSpec::default().mesh()).unwrap();
        let original_other_face = mesh.faces[1].clone();
        let slot = mesh.materials.len();
        mesh.materials.push("Paint".into());
        mesh.material(0, slot as u8, glam::Vec2::splat(0.5), 90.0).unwrap();
        let mut materials = vec![String::new(); slot];
        materials.push("materials/paint.material.hor".into());

        paint_face(root.path(), &mut document, 0, &mesh, &materials).unwrap();
        let written = read(root.path(), &file(&document, 0).unwrap()).unwrap();
        assert_eq!(written.faces[0].material, slot as u8);
        assert_eq!(written.faces[1], original_other_face);
        assert!(document.source.contains("materials/paint.material.hor"));
        document.undo();
        assert_eq!(document.source, source);
    }
}
