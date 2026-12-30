//! Reads, writes and edits the polygon file of a BlockMesh3D.

use std::io::Write as _;
use std::path::{Component, Path};

use glam::Vec3;
use horizon::build3d::{PolygonMesh, Selection};
use sha2::{Digest, Sha256};

use super::document::{self, Document, Write};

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
        let file = self.root.join(&self.relative);
        let folder = file.parent().ok_or("The shape needs a folder.")?;
        std::fs::create_dir_all(folder).map_err(|why| why.to_string())?;
        let folder = folder.canonicalize().map_err(|why| why.to_string())?;
        if !folder.starts_with(&self.root) {
            return Err("The shape folder must be inside the project.".into());
        }
        if !file.is_file() {
            let mut temp =
                tempfile::NamedTempFile::new_in(&folder).map_err(|why| why.to_string())?;
            temp.write_all(&self.data).map_err(|why| why.to_string())?;
            temp.as_file().sync_all().map_err(|why| why.to_string())?;
            match temp.persist_noclobber(&file) {
                Ok(_) => {}
                Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        if std::fs::read(&file).map_err(|why| why.to_string())? != self.data {
            return Err("The shape file already exists with different contents.".into());
        }
        Ok(())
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
    let mesh = PolygonMesh::from_triangles(&mesh).map_err(|why| why.to_string())?;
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
    use horizon::blockout3d::BlockSpec;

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
