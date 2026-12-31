//! Building and shape operations for scene edits.

use std::path::Path;

use glam::{Vec2, Vec3};
use horizon::build3d::{Opening, PolygonMesh, Selection};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::super::super::block_mesh::{self, Operation};
use super::super::super::building_art;
use super::super::super::document::{Art, Fit, With, stem_of};
use super::super::super::floor_plan::{self, PLAN};
use super::super::super::viewport3d::kit;
use super::super::super::world3d::DocumentWorld3D;
use super::super::super::Category;
use super::super::Scene;
use super::{Step, three};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewOpening {
    #[serde(default)]
    name: String,
    wall: u32,
    along: f32,
    size: [f32; 2],
    #[serde(default)]
    sill: f32,
    #[serde(default)]
    floor: u32,
    #[serde(default)]
    model: String,
}

impl Scene {
    fn building_world(&self) -> DocumentWorld3D {
        let mut world = DocumentWorld3D::new(&self.root);
        world.read(&self.document);
        world
    }

    pub(super) fn house(&mut self, step: &Step) -> Result<String, String> {
        if !self.is_3d() {
            return Err("Floor plans belong in 3D scenes.".into());
        }
        let mut fields = step.fields.clone();
        let points = take::<Vec<[f32; 2]>>(&mut fields, "points")?;
        let walls = take::<Vec<[f32; 4]>>(&mut fields, "walls")?;
        let doors = take::<Vec<NewOpening>>(&mut fields, "openings")?.unwrap_or_default();
        let mut fields = self.fields_of(PLAN, &fields)?;
        if let Some(walls) = walls {
            let walls = walls
                .into_iter()
                .map(|[x, z, xx, zz]| [Vec2::new(x, z), Vec2::new(xx, zz)])
                .collect::<Vec<_>>();
            fields.retain(|(name, _)| name != "inner_walls");
            fields.push(("inner_walls".into(), floor_plan::walls_text(&walls)));
        }
        let name = if let Some(name) = step.entity.as_deref() {
            let index = self.at(name)?;
            self.document.write_all(
                vec![(index, super::Write::Component(PLAN.into(), fields.clone()))],
                false,
            )?;
            let part = floor_plan::component(&self.document, index, PLAN)
                .ok_or("The floor plan could not be added.")?;
            self.document.write_fields(index, Some(part), fields)?;
            if let Some(points) = points {
                let path = floor_plan::path_fields(
                    &points.into_iter().map(Vec2::from_array).collect::<Vec<_>>(),
                );
                let edit = match floor_plan::component(&self.document, index, "Path3D") {
                    Some(part) => super::Write::Fields(Some(part), path),
                    None => super::Write::Component("Path3D".into(), path),
                };
                self.document.write_all(vec![(index, edit)], false)?;
            }
            self.path_of(index)
        } else {
            let points = points
                .map(|points| points.into_iter().map(Vec2::from_array).collect::<Vec<_>>())
                .unwrap_or_else(|| floor_plan::rectangle().to_vec());
            let path = floor_plan::path_fields(&points);
            let parent = step
                .parent
                .as_deref()
                .map(|name| self.at(name))
                .transpose()?;
            let place = Step {
                fields: Map::new(),
                component: None,
                ..step.clone()
            };
            self.make(
                step.name.as_deref().unwrap_or("House"),
                parent,
                &place,
                None,
                vec![("Path3D".into(), path), (PLAN.into(), fields)],
            )?
        };
        let index = self.at(&name)?;
        let world = self.building_world();
        let id = world
            .id_of(index)
            .ok_or("The floor plan isn't valid in the scene.")?;
        let plan = horizon::components3d::floor_plan(&world.world, id)
            .ok_or("Give a closed outline with sharp corners.")?;
        plan.rooms().map_err(|why| why.to_string())?;
        for opening in doors {
            let place = Opening {
                wall: opening.wall,
                along: opening.along,
                size: Vec2::from_array(opening.size),
                sill: opening.sill,
                floor: opening.floor,
            };
            plan.place_opening(place).map_err(|why| why.to_string())?;
            let model = if opening.model.is_empty() {
                String::new()
            } else {
                self.thing(&opening.model)?
            };
            if model.ends_with(".prefab.hor") {
                return Err("Use a model file for a door or window.".into());
            }
            let name = if opening.name.is_empty() {
                if opening.sill == 0.0 {
                    "Door"
                } else {
                    "Window"
                }
            } else {
                &opening.name
            };
            floor_plan::create_opening(&mut self.document, index, place, name, &model)?;
        }
        Ok(name)
    }

    pub(super) fn polygon(&mut self, index: usize, step: &Step) -> Result<String, String> {
        if !self.is_3d() {
            return Err("Edit Shape belongs in 3D scenes.".into());
        }
        let mut fields = step.fields.clone();
        let action = take::<String>(&mut fields, "operation")?.unwrap_or_else(|| "convert".into());
        let selected = match (
            take::<usize>(&mut fields, "face")?,
            take::<[u32; 2]>(&mut fields, "edge")?,
            take::<u32>(&mut fields, "corner")?,
        ) {
            (Some(face), None, None) => Some(Selection::Face(face)),
            (None, Some([a, b]), None) => Some(Selection::Edge(a, b)),
            (None, None, Some(corner)) => Some(Selection::Corner(corner)),
            (None, None, None) if action == "convert" || action == "cut" => None,
            _ => return Err("Give one face, edge or corner for the operation.".into()),
        };
        let size = take::<f32>(&mut fields, "distance")?;
        let distance = || size.ok_or("Give distance in metres.".to_owned());
        let op = match action.as_str() {
            "convert" => None,
            "move" => Some(Operation::Move(Vec3::from_array(need::<[f32; 3]>(
                &mut fields,
                "delta",
            )?))),
            "extrude" => Some(Operation::Extrude(distance()?)),
            "inset" => Some(Operation::Inset(distance()?)),
            "bevel" => Some(Operation::Bevel(distance()?)),
            "cut" => Some(Operation::Cut(
                Vec3::from_array(need::<[f32; 3]>(&mut fields, "point")?),
                Vec3::from_array(need::<[f32; 3]>(&mut fields, "normal")?),
                take(&mut fields, "material")?.unwrap_or(0),
            )),
            "delete" => Some(Operation::Delete),
            "material" => Some(Operation::Material(
                need(&mut fields, "material")?,
                Vec2::from_array(take(&mut fields, "uv_size")?.unwrap_or([1.0; 2])),
                take(&mut fields, "uv_turn")?.unwrap_or(0.0),
            )),
            _ => {
                return Err(
                    "Choose convert, move, extrude, inset, bevel, cut, delete or material.".into(),
                );
            }
        };
        no_fields(fields)?;
        let index = block_mesh::converted_child(&self.document, index).unwrap_or(index);
        let file = block_mesh::file(&self.document, index).filter(|file| !file.is_empty());
        let (index, file) = match file {
            Some(file) => (index, file),
            None => {
                let scene = self.building_world();
                let id = scene.id_of(index).ok_or("The entity has no shape.")?;
                let (root, path, drafts) =
                    (&self.root, self.document.path.clone(), &mut self.shapes);
                let index = block_mesh::convert_with(&mut self.document, index, &scene.world, id, |mesh| {
                    stage_shape(root, &path, drafts, mesh)
                })?;
                let file = block_mesh::file(&self.document, index).ok_or("The block could not be converted.")?;
                (index, file)
            }
        };
        let mut mesh = match self.shapes.get(&file) {
            Some((_, mesh)) => mesh.clone(),
            None => block_mesh::read(&self.root, &file)?,
        };
        if let Some(op) = op {
            block_mesh::apply(&mut mesh, selected.unwrap_or(Selection::Face(0)), op)?;
        }
        let said = describe_faces(&mesh);
        if action != "convert" {
            let file = stage_shape(&self.root, &self.document.path, &mut self.shapes, mesh)?;
            block_mesh::set_file(&mut self.document, index, &file)?;
        }
        Ok(format!("Edited the shape of {}. {said}", self.path_of(index)))
    }

    pub(super) fn replace(
        &mut self,
        targets: &[usize],
        step: &Step,
    ) -> Result<(Vec<String>, Vec<String>), String> {
        let mut fields = step.fields.clone();
        let restore = take::<bool>(&mut fields, "restore")?.unwrap_or(false);
        if restore {
            no_fields(fields)?;
            let swapped = self.document.swap_all(targets, With::RestoreBlocks)?;
            return Ok((swapped.entities.iter().map(|&i| self.path_of(i)).collect(), swapped.lost));
        }
        let keep = take::<bool>(&mut fields, "keep_block")?.unwrap_or(step.fit.is_some());
        let given = take::<String>(&mut fields, "model")?;
        let file = match (step.prefab.as_deref(), given) {
            (Some(prefab), None) => self.prefab(prefab)?,
            (None, Some(model)) => {
                let model = model.trim().replace('\\', "/");
                if !super::stays_inside(&model) {
                    return Err("Give a model of this project.".into());
                }
                let file = self.thing(&model)?;
                let path = Path::new(file.split_once('#').map_or(file.as_str(), |(model, _)| model));
                if Category::path(path) != Some(Category::Models)
                    || !horizon_agent::place::real(&self.root.join(path)).is_some_and(|path| path.starts_with(&self.root))
                {
                    return Err("Give a model of this project.".into());
                }
                file
            }
            _ => return Err("Give either prefab or a model name in fields.model.".into()),
        };
        no_fields(fields)?;
        let prefab = file.ends_with(".prefab.hor");
        let fit = step.fit.unwrap_or(Fit::None);
        let placed = if keep || fit != Fit::None {
            let scene = self.building_world();
            let bounds = if fit == Fit::None {
                None
            } else {
                Some(building_art::asset_bounds(&self.root, &file, None)?)
            };
            let targets_bounds = targets
                .iter()
                .map(|&index| {
                    let drafted = block_mesh::file(&self.document, index)
                        .and_then(|file| self.shapes.get(&file));
                    if let Some((_, mesh)) = drafted {
                        building_art::bounds(mesh.vertices.iter().copied())
                    } else {
                        building_art::block_bounds(&self.root, &scene.world, scene.id_of(index)?)
                    }
                })
                .collect::<Vec<_>>();
            self.document.swap_all(
                targets,
                With::Art(Art {
                    file: &file,
                    prefab,
                    fit,
                    bounds,
                    targets: &targets_bounds,
                }),
            )
        } else {
            self.document.swap_all(
                targets,
                if prefab {
                    With::Prefab(&file)
                } else {
                    With::Model(&file)
                },
            )
        }?;
        Ok((placed.entities.iter().map(|&id| self.path_of(id)).collect(), placed.lost))
    }

    pub(super) fn kit(&mut self, step: &Step) -> Result<usize, String> {
        if !self.is_3d() {
            return Err("Kit pieces belong in 3D scenes.".into());
        }
        let mut fields = step.fields.clone();
        let piece = need::<String>(&mut fields, "piece")?;
        let asset = self.prefab(&piece)?;
        let piece = kit::piece(&self.root, &asset)?;
        let layout = take::<kit::Layout>(&mut fields, "layout")?.unwrap_or_default();
        let start = step
            .position
            .as_deref()
            .ok_or("Give a position for the first kit piece.")
            .and_then(|values| {
                three(values, "position").map_err(|_| "Give a position as [x, y, z].")
            })?;
        let end = match layout {
            kit::Layout::Piece => start,
            _ => Vec3::from_array(need(&mut fields, "end")?),
        };
        let turn = take::<u8>(&mut fields, "turn")?.unwrap_or(0);
        let snap = take::<bool>(&mut fields, "snap")?.unwrap_or(true);
        no_fields(fields)?;
        let start = if snap {
            let scene = self.building_world();
            kit::snap(&scene.world, None, &piece, turn, start, 0.5).unwrap_or(start)
        } else {
            start
        };
        let poses = kit::placements(&piece, turn, layout, start, end)?;
        let parent = step
            .parent
            .as_deref()
            .map(|parent| self.at(parent))
            .transpose()?;
        self.document.place_prefabs(
            parent,
            &asset,
            step.name.as_deref().unwrap_or_else(|| stem_of(&asset)),
            &poses,
        )?;
        Ok(poses.len())
    }
}

fn stage_shape(
    root: &std::path::Path,
    path: &std::path::Path,
    drafts: &mut std::collections::BTreeMap<String, (block_mesh::ShapeFile, PolygonMesh)>,
    mesh: PolygonMesh,
) -> Result<String, String> {
    let file = block_mesh::ShapeFile::prepare(root, path, &mesh)?;
    let reference = file.reference().to_owned();
    drafts.insert(reference.clone(), (file, mesh));
    Ok(reference)
}

fn take<T: serde::de::DeserializeOwned>(
    fields: &mut Map<String, Value>,
    name: &str,
) -> Result<Option<T>, String> {
    fields
        .remove(name)
        .map(|value| serde_json::from_value(value).map_err(|why| format!("{name}: {why}")))
        .transpose()
}

fn need<T: serde::de::DeserializeOwned>(
    fields: &mut Map<String, Value>,
    name: &str,
) -> Result<T, String> {
    take(fields, name)?.ok_or_else(|| format!("Give {name}."))
}

fn no_fields(fields: Map<String, Value>) -> Result<(), String> {
    if let Some((key, _)) = fields.into_iter().next() {
        Err(format!("Unknown field {key}."))
    } else {
        Ok(())
    }
}

fn describe_faces(mesh: &PolygonMesh) -> String {
    const MOST: usize = 16;
    let xyz = |at: Vec3| format!("({:.2}, {:.2}, {:.2})", at.x, at.y, at.z);
    let mut descriptions = mesh.faces.iter().take(MOST).enumerate().filter_map(|(index, face)| {
        let normal = mesh.face_normal(index)?;
        let points = face.corners.iter().map(|&corner| mesh.vertices[corner as usize]).collect::<Vec<_>>();
        let middle = points.iter().copied().sum::<Vec3>() / points.len() as f32;
        let twice_area = points.iter().zip(points.iter().cycle().skip(1))
            .map(|(&a, &b)| (a - middle).cross(b - middle).dot(normal))
            .sum::<f32>();
        let material = &mesh.materials[face.material as usize];
        Some(format!(
            "Face {index}, normal {}, centre {}, {:.2} m², material {material}, corners {:?}.",
            xyz(normal), xyz(middle), twice_area.abs() * 0.5, face.corners
        ))
    }).collect::<Vec<_>>();
    if mesh.faces.len() > MOST {
        descriptions.push(format!("{} more faces.", mesh.faces.len() - MOST));
    }
    descriptions.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{asked::edit::Step, document::Document};
    use serde_json::json;

    #[test]
    fn scene_edit_makes_an_l_shaped_house_with_rooms_and_openings() {
        let project = tempfile::tempdir().unwrap();
        let path = project.path().join("House.scene.hor");
        let mut scene = Scene::read(project.path(), &path, "scene 3d\n").unwrap();
        let steps = serde_json::from_value::<Vec<Step>>(json!([{
            "do": "floor_plan", "name": "Cottage", "position": [0, 0, 0],
            "fields": {
                "points": [[0, 0], [8, 0], [8, 4], [5, 4], [5, 7], [0, 7]],
                "walls": [[3, 0, 3, 7]], "floors": 2, "roof": "gable",
                "openings": [
                    {"name": "Entry", "wall": 0, "along": 2, "size": [0.9, 2.1]},
                    {"name": "Inside", "wall": 6, "along": 2, "size": [0.9, 2.1]}
                ]
            }
        }]))
        .unwrap();
        scene.change(&steps).unwrap();
        let doc = Document::parse(path, scene.text().into()).unwrap();
        assert_eq!(doc.entities.len(), 3);
        let opened = scene.building_world();
        let id = opened.id_of(0).unwrap();
        let plan = horizon::components3d::floor_plan(&opened.world, id).unwrap();
        assert_eq!(plan.rooms().unwrap().len(), 4);
        assert!(horizon::components3d::invalid_openings(&opened.world, id).is_empty());
    }


    #[test]
    fn agents_get_new_face_numbers_and_can_place_a_row_of_kit_pieces() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let path = root.join("Room.scene.hor");
        std::fs::create_dir(root.join("prefabs")).unwrap();
        std::fs::write(root.join("project.hor"), "project { name: \"Kit Test\", namespace: Kits.Test }").unwrap();
        std::fs::write(root.join("prefabs/wall.prefab.hor"), "prefab 3d\nentity Wall { KitPiece3D kit { size: (2, 3, 0.25) }, PrototypeBlock3D block {} }\n").unwrap();
        let source = "scene 3d\nentity Block { PrototypeBlock3D block { size: (2, 2, 2) } }\n";
        let mut scene = Scene::read(root, &path, source).unwrap();
        let steps = serde_json::from_value::<Vec<Step>>(json!([
            {"do": "block", "entity": "Block", "fields": {"operation": "convert"}},
            {"do": "block", "entity": "Block", "fields": {"operation": "extrude", "face": 0, "distance": 0.2}},
            {"do": "replace", "entity": "Block", "prefab": "prefabs/wall.prefab.hor", "fit": "uniform"},
            {"do": "kit", "position": [5, 0, 0], "fields": {"piece": "prefabs/wall.prefab.hor", "layout": "row", "end": [11, 0, 0], "snap": false}}
        ])).unwrap();
        let result = scene.change(&steps).unwrap();
        assert!(result.done[0].contains("Face 0, normal"));
        assert!(result.done[1].contains("corners ["));
        assert!(result.done[2].contains("replaced Block"));
        assert!(result.done[3].contains("placed 4 kit pieces"));
        assert!(result.written.iter().any(|file| file.is_file() && file.to_string_lossy().ends_with(".block.json")));
        assert!(scene.text().contains("enabled: false"));
        assert!(scene.text().contains("BlockMesh3D"));
    }
}
