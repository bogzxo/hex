//! The small picture of a 3D prefab or scene on its card among the assets: its blocks and models, drawn by the processor like
//! the picture of a model. Making it may wait for a model that is prepared first, so it is done on a thread of its own.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use horizon::assets2d::{Assets2D, PrefabOverrides, Registry, SceneAssets, project_layers};
use horizon::assets3d::thumbnails::{ThumbnailScene, shown};
use horizon::assets3d::{CookService, CookState, MeshSource};
use horizon::components3d::{BlockCsg3D, Material3D, Mesh3D, PrototypeBlock3D};
use horizon::content::{ContentStore, DiskSource};
use horizon::core::threading::WorkScheduler;
use horizon::render3d::material::PrototypePreset;
use horizon::render3d::nanite::CookOptions;
use horizon::scene::World;
use horizon_graphics::Image;

use super::thumbs;

/// A picture without the models that take longer is better than none.
const PATIENCE: Duration = Duration::from_secs(60);

/// A scene with more models than this keeps its icon, because preparing them all would only be for this picture.
const MOST_MODELS: usize = 48;
/// Triangles after which nothing more is added. At this size nobody sees what is missing.
const MOST_TRIANGLES: usize = 2_000_000;

/// The renderer shows a name it doesn't know as putty.
fn preset(name: &str) -> PrototypePreset {
    PrototypePreset::from_name(name).unwrap_or(PrototypePreset::Putty)
}

/// Whether the text of a prefab is one of 3D.
pub(super) fn is_3d(text: &str) -> bool {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with("//"));
    line.is_some_and(|line| {
        let mut words = line.split_whitespace();
        matches!(words.next(), Some("prefab" | "scene")) && words.next() == Some("3d")
    })
}

/// `Ok(None)` when nothing of it can be seen. `made_from` gets the files that change the picture when they change.
pub(super) fn draw(root: &Path, file: &Path, made_from: &mut Vec<PathBuf>) -> Result<Option<Image>, String> {
    let name = file.strip_prefix(root).map_err(|_| "The prefab isn't in its project")?;
    let name = name.to_string_lossy().replace('\\', "/");
    let assets = Assets2D::new(Arc::new(ContentStore::new(Arc::new(DiskSource::with_root(root)))));
    let mut registry = Registry::standard();
    registry.set_layers(project_layers(&assets.text("project.hor").unwrap_or_default()));
    let scope = SceneAssets::new(&assets, &*name);
    let mut world = World::new();
    let is_scene = name.to_ascii_lowercase().ends_with(".scene.hor");
    // Scripts and whatever else the editor doesn't know show nothing.
    if is_scene {
        let scene = scope.scene_spec(&name).map_err(|error| error.to_string())?;
        _ = scene.apply_with(&mut world, &registry, Some(&scope));
    } else {
        let prefab = scope.prefab_spec(&name).map_err(|error| error.to_string())?;
        _ = prefab.instantiate_with(&mut world, None, &registry, &PrefabOverrides::default(), Some(&scope));
    }

    let mut shape = ThumbnailScene::new(thumbs::LARGE);
    let mut models = Vec::new();
    for (id, entity) in world.iter().filter(|(id, _)| world.hierarchy_enabled(*id)) {
        let Some(place) = world.world_matrix(id) else { continue };
        let own = entity.components::<Material3D>().next().map(|material| shown(material.base_color.to_array()));
        // What is cut out of a block is not to be seen. The hole isn't either, which is fine at this size.
        for block in entity.components::<PrototypeBlock3D>().filter(|block| block.csg != BlockCsg3D::Subtract) {
            let mesh = block.spec().mesh();
            let color = own.unwrap_or_else(|| shown(preset(&block.material).material().base_color));
            shape.add(place, mesh.positions.iter().copied(), &mesh.indices, color);
        }
        for mesh in entity.components::<Mesh3D>().filter(|mesh| !mesh.asset.is_empty()) {
            models.push((mesh.asset.clone(), place, own));
        }
    }
    if is_scene {
        let different: HashSet<_> = models.iter().map(|(asset, ..)| asset.file().to_owned()).collect();
        if different.len() > MOST_MODELS {
            return Ok(None);
        }
    }
    if !models.is_empty() {
        let mut service = CookService::new(root, WorkScheduler::new(1));
        let until = Instant::now() + PATIENCE;
        for (asset, place, color) in models {
            if shape.triangle_count() > MOST_TRIANGLES {
                break;
            }
            made_from.push(root.join(asset.file()));
            let ticket = service.request(MeshSource::File(asset), CookOptions::default());
            while Instant::now() < until {
                match service.state(ticket) {
                    Some(CookState::Ready(cooked)) => {
                        shape.add_model(place, &cooked, color);
                        break;
                    }
                    Some(CookState::Failed(_)) | None => break,
                    _ => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        }
    }
    Ok(shape.draw())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefab_of_blocks_has_a_picture_in_the_colours_of_its_blocks() {
        let root = std::env::temp_dir().join(format!("hex-prefab-picture-{}", std::process::id()));
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        let file = root.join("prefabs/Post.prefab.hor");
        let text = "prefab 3d\nentity Post {\n  PrototypeBlock3D block { size: (1, 1, 1), material: \"orange\" },\n  entity Top {\n    \
                    position: (0, 1, 0),\n    PrototypeBlock3D block { size: (1, 1, 1), material: \"blue\" }\n  }\n}\n";
        assert!(is_3d(text) && !is_3d("prefab 2d\nentity A {}") && !is_3d(""));
        std::fs::write(&file, text).unwrap();
        let picture = draw(&root, &file, &mut Vec::new());
        let yard = root.join("Yard.scene.hor");
        std::fs::write(&yard, text.replace("prefab 3d", "scene 3d")).unwrap();
        let scene = draw(&root, &yard, &mut Vec::new());
        std::fs::write(&file, "prefab 3d\nentity Post { }\n").unwrap();
        let empty = draw(&root, &file, &mut Vec::new());
        std::fs::remove_dir_all(&root).unwrap();
        let picture = picture.unwrap().unwrap();
        assert_eq!(scene.unwrap().unwrap().rgba(), picture.rgba(), "a scene with the same things looks the same");
        let pixels: Vec<[u8; 4]> = picture.rgba().as_chunks::<4>().0.iter().copied().filter(|p| p[3] == 255).collect();
        let (upper, lower) = (pixels[pixels.len() / 4], pixels[pixels.len() * 3 / 4]);
        assert!(upper[2] > upper[0], "blue above: {upper:?}");
        assert!(lower[0] > lower[2], "orange below: {lower:?}");
        assert!(empty.unwrap().is_none());
    }

    /// It used to be grey, since only the colour of the material counted and the texture has the colours.
    #[test]
    fn a_model_has_the_colours_of_its_texture() {
        let root = std::env::temp_dir().join(format!("hex-textured-picture-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        let half = |x: usize| if x < 32 { [230, 20, 20, 255] } else { [20, 20, 230, 255] };
        let pixels: Vec<[u8; 4]> = (0..64 * 64).map(|at| half(at % 64)).collect();
        std::fs::write(root.join("models/paint.png"), super::super::thumbs::tests::png(64, 64, &pixels)).unwrap();
        std::fs::write(root.join("models/board.mtl"), "newmtl paint\nKd 1 1 1\nmap_Kd paint.png\n").unwrap();
        let board = "mtllib board.mtl\nusemtl paint\nv -1 0 0\nv 1 0 0\nv 1 2 0\nv -1 2 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
                     f 1/1 2/2 3/3\nf 1/1 3/3 4/4\n";
        std::fs::write(root.join("models/board.obj"), board).unwrap();
        let file = root.join("Board.prefab.hor");
        std::fs::write(&file, "prefab 3d\nentity Board {\n  Mesh3D mesh { asset: \"models/board.obj\" }\n}\n").unwrap();
        let picture = draw(&root, &file, &mut Vec::new());
        std::fs::remove_dir_all(&root).unwrap();
        let picture = picture.unwrap().unwrap();
        let (texels, width) = (picture.rgba(), picture.width() as usize);
        let mut rows = texels.as_chunks::<4>().0.chunks(width);
        let middle = rows.nth(picture.height() as usize / 2).unwrap();
        let row: Vec<[u8; 4]> = middle.iter().copied().filter(|texel| texel[3] == 255).collect();
        let (left, right) = (row[row.len() / 4], row[row.len() * 3 / 4]);
        assert!(left[0] > left[2].saturating_add(60), "red on the left: {left:?}");
        assert!(right[2] > right[0].saturating_add(60), "blue on the right: {right:?}");
    }
}
