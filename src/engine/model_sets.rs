//! Model files that hold several plants or stones side by side. Who scatters or repeats such a file wants each of them alone, not
//! the whole row.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use glam::Vec2;
use serde_json::Value;

/// The most that a file is taken apart into.
const MOST: usize = 40;
/// The description of a model with thousands of nodes is a building and no set.
const LARGEST: u64 = 16 << 20;

/// The JSON part of a glTF file, without its buffers.
fn description(file: &Path) -> Option<Value> {
    let mut read = File::open(file).ok()?;
    let is_packed = file.extension().is_some_and(|end| end.eq_ignore_ascii_case("glb"));
    let long = if is_packed {
        let mut head = [0; 20];
        read.read_exact(&mut head).ok()?;
        (head.starts_with(b"glTF") && head[16..20] == *b"JSON").then(|| u64::from(u32::from_le_bytes([head[12], head[13], head[14], head[15]])))?
    } else {
        read.metadata().ok()?.len()
    };
    if long > LARGEST {
        return None;
    }
    let mut text = Vec::new();
    read.take(long).read_to_end(&mut text).ok()?;
    serde_json::from_slice(&text).ok()
}

/// The names of the models in a file if they stand beside each other, as `Reed1` and `Reed2`, or if a single one stands beside its
/// origin, as when it was taken from such a row. `None` for a file that is one model, whose parts touch, lie in each other or are
/// turned.
fn names_in(gltf: &Value) -> Option<Vec<String>> {
    let nodes = gltf.get("nodes")?.as_array()?;
    let scene = gltf.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
    let roots = gltf.get("scenes")?.get(scene)?.get("nodes")?.as_array()?;
    if !(1..=MOST).contains(&roots.len()) || gltf.get("skins").is_some() || gltf.get("animations").is_some() {
        return None;
    }
    let number = |value: &Value, at: usize| value.get(at).and_then(Value::as_f64).map(|number| number as f32);
    let flat = |value: &Value| Some(Vec2::new(number(value, 0)?, number(value, 2)?));
    let mut all: Vec<(String, Vec2, Vec2)> = Vec::new();
    for root in roots {
        let node = nodes.get(root.as_u64()? as usize)?;
        if ["children", "matrix", "rotation", "scale"].iter().any(|field| node.get(field).is_some()) {
            return None;
        }
        let mesh = gltf.get("meshes")?.get(node.get("mesh")?.as_u64()? as usize)?;
        let name = mesh.get("name")?.as_str().filter(|name| !name.is_empty() && !name.contains(['#', '\\']))?;
        let at = node.get("translation").map_or(Some(Vec2::ZERO), flat)?;
        let mut span: Option<(Vec2, Vec2)> = None;
        for primitive in mesh.get("primitives")?.as_array()? {
            let place = gltf.get("accessors")?.get(primitive.get("attributes")?.get("POSITION")?.as_u64()? as usize)?;
            let (low, high) = (flat(place.get("min")?)?, flat(place.get("max")?)?);
            span = Some(span.map_or((low, high), |(a, b)| (a.min(low), b.max(high))));
        }
        let (low, high) = span?;
        if roots.len() == 1 && at == Vec2::ZERO {
            return None;
        }
        let is_apart = |(_, a, b): &(String, Vec2, Vec2)| (at + low).cmpgt(*b).any() || (at + high).cmplt(*a).any();
        if !all.iter().all(is_apart) {
            return None;
        }
        all.push((name.to_owned(), at + low, at + high));
    }
    let names: Vec<String> = all.into_iter().map(|(name, ..)| name).collect();
    (names.iter().collect::<HashSet<_>>().len() == names.len()).then_some(names)
}

/// What a model of a project stands for: each model of a file that has several, or the model itself.
pub(super) fn apart(root: &Path, model: &str) -> Vec<String> {
    let end = model.rsplit_once('.').map_or("", |(_, end)| end).to_ascii_lowercase();
    let names = matches!(&*end, "gltf" | "glb").then(|| description(&root.join(model))).flatten().and_then(|gltf| names_in(&gltf));
    names.map_or_else(|| vec![model.to_owned()], |names| names.into_iter().map(|name| format!("{model}#{name}")).collect())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A file with models of a square metre that begin at these places along x.
    pub(in crate::engine) fn row(places: &[f32]) -> String {
        let nodes: Vec<Value> = places.iter().enumerate().map(|(at, x)| serde_json::json!({ "mesh": at, "translation": [x, 0, 0] })).collect();
        let meshes: Vec<Value> = (1..=places.len()).map(|at| serde_json::json!({ "name": format!("Reed{at}"), "primitives": [{ "attributes": { "POSITION": 0 } }] })).collect();
        let roots: Vec<usize> = (0..places.len()).collect();
        serde_json::json!({ "scenes": [{ "nodes": roots }], "nodes": nodes, "meshes": meshes, "accessors": [{ "min": [0, 0, 0], "max": [1, 2, 1] }] }).to_string()
    }

    #[test]
    fn a_file_with_a_row_of_plants_is_each_of_them_and_a_house_stays_whole() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| std::fs::write(folder.path().join(name), bytes).unwrap();
        write("reed.gltf", row(&[0.0, 1.5, 3.0]).as_bytes());
        assert_eq!(apart(folder.path(), "reed.gltf"), ["reed.gltf#Reed1", "reed.gltf#Reed2", "reed.gltf#Reed3"]);
        let text = row(&[0.0, 4.0]);
        let mut packed = b"glTF\x02\0\0\0".to_vec();
        packed.extend((20 + text.len() as u32).to_le_bytes());
        packed.extend((text.len() as u32).to_le_bytes());
        packed.extend(b"JSON");
        packed.extend(text.as_bytes());
        write("reed.glb", &packed);
        assert_eq!(apart(folder.path(), "reed.glb").len(), 2);
        write("tree.gltf", row(&[5.3]).as_bytes());
        assert_eq!(apart(folder.path(), "tree.gltf"), ["tree.gltf#Reed1"], "it would stand 5 m beside its place");
        // Walls that touch, one mesh, one that is named already, and nothing that can be read.
        write("house.gltf", row(&[0.0, 1.0]).as_bytes());
        write("rock.gltf", row(&[0.0]).as_bytes());
        write("broken.glb", b"glTF");
        for whole in ["house.gltf", "rock.gltf", "broken.glb", "reed.gltf#Reed2", "gone.gltf", "prefabs/reed.prefab.hor"] {
            assert_eq!(apart(folder.path(), whole), [whole]);
        }
    }
}
