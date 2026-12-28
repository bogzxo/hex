//! A picture of a surface that is let go over a thing in the 3D view covers that thing with the surface, with all the
//! maps that lie beside the picture.

use std::path::{Path, PathBuf};

use horizon::render3d::PickAnswer;

use super::super::EngineWorkspaceView;
use super::super::document;
use super::{BLOCK, Category, Dropped, Viewport3D};

/// What a map says about a surface, by the field of a `Material3D` that takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Map {
    Color,
    Normal,
    /// Occlusion, roughness and metal in one picture.
    Orm,
    Emissive,
    /// A map that a material has no field for, because it wants it in the ORM map or not at all.
    Alone,
}

/// The endings that exporters and collections of surfaces give their files. What is longer stands before what it ends
/// with.
const ENDINGS: [(&str, Map); 35] = [
    ("occlusionroughnessmetallic", Map::Orm),
    ("orm", Map::Orm),
    ("arm", Map::Orm),
    ("basecolor", Map::Color),
    ("base_color", Map::Color),
    ("albedo", Map::Color),
    ("diffuse", Map::Color),
    ("diff", Map::Color),
    ("color", Map::Color),
    ("col", Map::Color),
    ("normal_dx", Map::Alone),
    ("normaldx", Map::Alone),
    ("nor_dx", Map::Alone),
    ("normal_gl", Map::Normal),
    ("normalgl", Map::Normal),
    ("nor_gl", Map::Normal),
    ("normal", Map::Normal),
    ("nrm", Map::Normal),
    ("nor", Map::Normal),
    ("n", Map::Normal),
    ("emissive", Map::Emissive),
    ("emission", Map::Emissive),
    ("e", Map::Emissive),
    ("ambientocclusion", Map::Alone),
    ("occlusion", Map::Alone),
    ("ao", Map::Alone),
    ("roughness", Map::Alone),
    ("rough", Map::Alone),
    ("metalness", Map::Alone),
    ("metallic", Map::Alone),
    ("metal", Map::Alone),
    ("displacement", Map::Alone),
    ("height", Map::Alone),
    ("disp", Map::Alone),
    ("specular", Map::Alone),
];

/// The name of the surface that a picture belongs to, and what it says about it. A picture whose name says nothing is
/// the colour of a surface with its own name.
fn part_of(path: &Path) -> Option<(String, Map)> {
    let stem = path.file_stem()?.to_str()?.to_ascii_lowercase();
    // Collections write the size of the picture behind everything: `mud_diff_2k`.
    let size = |part: &str| part.strip_suffix('k').is_some_and(|number| !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit()));
    let cut = stem.rsplit_once(['_', '-']).filter(|(_, last)| size(last));
    let (name, size) = cut.map_or((&*stem, ""), |(name, size)| (name, size));
    let found = ENDINGS.iter().find_map(|(ending, map)| {
        let surface = name.strip_suffix(ending)?;
        let surface = surface.strip_suffix(['_', '-', '.'])?;
        (!surface.is_empty()).then_some((surface, *map))
    });
    let (surface, map) = found.unwrap_or((name, Map::Color));
    Some((format!("{surface} {size}"), map))
}

/// The pictures of the surface that `dropped` belongs to, each with its field, and the maps that no field takes.
pub(in crate::engine) fn maps_of(dropped: &Path, files: &[PathBuf]) -> (Vec<(&'static str, PathBuf)>, Vec<PathBuf>) {
    let Some((surface, _)) = part_of(dropped) else { return (vec![], vec![]) };
    let is_picture = |path: &Path| {
        let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or_default().to_ascii_lowercase();
        matches!(&*ending, "png" | "jpg" | "jpeg")
    };
    let beside = files.iter().filter(|path| path.parent() == dropped.parent() && is_picture(path));
    let mut parts: Vec<_> = beside
        .filter_map(|path| part_of(path).filter(|(of, _)| *of == surface).map(|(_, map)| (map, path.clone())))
        .collect();
    // The one that was dropped counts before another of the same kind.
    parts.sort_by_key(|(_, path)| path != dropped);
    let first = |map: Map| parts.iter().find(|(is, _)| *is == map).map(|(_, path)| path.clone());
    let fields = [
        ("base_color_map", Map::Color),
        ("normal_map", Map::Normal),
        ("orm_map", Map::Orm),
        ("emissive_map", Map::Emissive),
    ];
    let taken = fields.iter().filter_map(|(field, map)| Some((*field, first(*map)?))).collect();
    let left = parts.iter().filter(|(map, _)| *map == Map::Alone).map(|(_, path)| path.clone()).collect();
    (taken, left)
}

/// What a surface was let go on.
pub(super) enum Below {
    /// An entity of the document that shows something itself.
    Thing(usize),
    /// A part of the prefab that this entity is an instance of.
    Part(usize),
    Nothing,
}

impl Viewport3D {
    /// What is under something that was let go, once the renderer has said it.
    pub(super) fn below(&self, dropped: &Dropped) -> Option<Below> {
        Some(match self.stage.extractor.picked(dropped.ticket) {
            PickAnswer::Pending => return None,
            PickAnswer::Nothing => Below::Nothing,
            PickAnswer::Hit(hit) => match self.stage.extractor.entity_at(&hit) {
                Some(id) => match self.scene.index_of(id) {
                    Some(index) if self.scene.id_of(index) == Some(id) => Below::Thing(index),
                    Some(index) => Below::Part(index),
                    None => Below::Nothing,
                },
                None => Below::Nothing,
            },
        })
    }
}

impl EngineWorkspaceView {
    /// Whether a file is something that a thing can be covered with.
    pub(super) fn is_surface(path: &Path) -> bool {
        let picture = Category::path(path) == Some(Category::Sprites);
        picture && !path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("ase") || ending.eq_ignore_ascii_case("aseprite"))
    }

    /// Covers a thing with the surface of a picture. One step of undo.
    pub(super) fn cover(&mut self, path: &Path, below: &Below) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let index = match below {
            Below::Thing(index) => *index,
            Below::Part(index) => {
                let of = self.document.as_ref().map_or("a prefab", |document| &document.entities[*index].name);
                let says = format!("{of} comes from a prefab. Open the prefab to assign {name} to a part of it");
                self.push_console(says, true);
                return;
            }
            Below::Nothing => {
                self.push_console(format!("There is nothing below the pointer that {name} could be assigned to"), true);
                return;
            }
        };
        let (maps, left) = maps_of(path, &self.dock.files);
        let fields: Vec<_> = maps.iter().map(|(field, path)| (*field, document::quoted(&self.reference(path)))).collect();
        let Some(document) = &mut self.document else { return };
        if document.entities.get(index).is_none_or(|node| node.locked(&document.source)) {
            return;
        }
        let result = document.cover(index, &fields, document.entities[index].component(BLOCK).is_some());
        let is_done = result.is_ok();
        self.result(result);
        if is_done {
            self.select(Some(index));
            if !left.is_empty() && !fields.iter().any(|(field, _)| *field == "orm_map") {
                let names: Vec<_> = left.iter().map(|path| path.file_name().unwrap_or_default().to_string_lossy()).collect();
                let says = "A material takes occlusion, roughness and metallic from one texture, in red, green and blue. These are left out";
                self.push_console(format!("{says}: {}", names.join(", ")), false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|name| Path::new("textures").join(name)).collect()
    }

    #[test]
    fn a_picture_brings_the_maps_beside_it() {
        let files = paths(&[
            "mud_diff_2k.jpg",
            "mud_nor_gl_2k.jpg",
            "mud_nor_dx_2k.jpg",
            "mud_arm_2k.jpg",
            "mud_diff_1k.jpg",
            "mud_disp_2k.png",
            "stone_diff_2k.jpg",
        ]);
        // Whichever of them is dropped.
        for dropped in [0, 1, 3] {
            let (maps, left) = maps_of(&files[dropped], &files);
            let of = |at: usize| files[at].clone();
            assert_eq!(maps, [("base_color_map", of(0)), ("normal_map", of(1)), ("orm_map", of(3))]);
            assert_eq!(left, [of(2), of(5)]);
        }
    }

    #[test]
    fn the_endings_of_the_engine_are_known_and_a_plain_name_is_a_colour() {
        let files = paths(&["wall.png", "wall_n.png", "wall_orm.png", "wall_e.png", "warm.png", "knight.png", "wall.hor"]);
        let (maps, left) = maps_of(&files[0], &files);
        let names: Vec<_> = maps.iter().map(|(field, _)| *field).collect();
        assert_eq!(names, ["base_color_map", "normal_map", "orm_map", "emissive_map"]);
        assert!(left.is_empty());
        // `warm` doesn't end in an `arm` of its own.
        assert_eq!(maps_of(&files[4], &files).0, [("base_color_map", files[4].clone())]);
    }

    #[test]
    fn maps_that_a_material_has_no_field_for_are_named() {
        let files = paths(&["Tiles-BaseColor.png", "Tiles-Roughness.png", "Tiles-AO.png"]);
        let (maps, left) = maps_of(&files[0], &files);
        assert_eq!(maps, [("base_color_map", files[0].clone())]);
        assert_eq!(left, [files[1].clone(), files[2].clone()]);
    }
}
