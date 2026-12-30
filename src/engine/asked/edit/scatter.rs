//! `do: scatter`: a group of rocks, plants or props with the recipe that it is placed by. This writes the recipe. The places come
//! from whoever knows the ground and the models, see [`Measurer`](super::super::super::viewport3d::measure::Measurer).

use glam::Vec3;
use serde_json::{Map, Value, json};

use super::super::super::document::{SCATTER, stem_of};
use super::super::super::{model_sets, path3d, pipeline};
use super::super::{Scene, near};
use super::{Do, Edited, Fields, Lands, Step, three};

impl Scene {
    /// Writes a new group or changes the recipe of one. Answers with its path and whether it still has to be put on the ground.
    pub(super) fn scatter(&mut self, step: &Step) -> Result<(String, bool), String> {
        if !self.is_3d() {
            return Err("Things are only scattered in 3D scenes.".to_owned());
        }
        let known = step.entity.as_deref().map(|name| self.at(name)).transpose()?;
        let known = known.filter(|id| self.document.entities[*id].component(SCATTER).is_some());
        if known.is_none() && step.entity.is_some() {
            return Err(format!("{} has no {SCATTER}. To scatter along or around it, give it as target in fields.", step.entity.as_deref().unwrap_or_default()));
        }
        let mut fields = step.fields.clone();
        if fields.contains_key("placed") {
            return Err("placed is written by the editor.".to_owned());
        }
        self.name_things(&mut fields)?;
        let target = self.name_places(&mut fields)?;
        if !fields.contains_key("shape") {
            let shape = match target {
                Some(id) if path3d::Path::of(&self.document, id).is_some() => Some("along"),
                Some(_) => Some("around"),
                None if fields.contains_key("area") => Some("area"),
                // It goes on as it is, or around the place of the step.
                None => known.is_none().then_some("around"),
            };
            if let Some(shape) = shape {
                fields.insert("shape".to_owned(), shape.into());
            }
        }
        let place = step.position.as_deref().map(|at| three(at, "position")).transpose()?;
        if let Some(group) = known {
            self.put(group, place, step.rotation.as_deref(), step.scale.as_deref())?;
            self.see_area(&mut fields, self.world_of(group))?;
            self.set_fields(group, Some(SCATTER), &fields)?;
            return Ok((self.path_of(group), false));
        }
        if !fields.contains_key("models") {
            return Err("What is to be scattered? Give models in fields, models and prefabs of the project. assets lists them.".to_owned());
        }
        let (at, is_known) = match (place, target, middle(&fields)?) {
            (Some(at), ..) => (at, true),
            (None, Some(target), _) => {
                let path = path3d::Path::of(&self.document, target);
                (path.and_then(|path| path.places().next()).unwrap_or_else(|| self.world_of(target)), true)
            }
            (None, None, Some(at)) => (at, false),
            _ => return Err("Where? Give target in fields, a path, river or entity, or area, or position.".to_owned()),
        };
        self.see_area(&mut fields, at)?;
        let recipe = self.fields_of(SCATTER, &fields)?;
        let name = step.name.clone().unwrap_or_else(|| {
            let first = fields.get("models").and_then(|models| models.get(0)).and_then(Value::as_str).map(|model| super::name_of(stem_of(model)));
            let target = target.map(|id| self.document.entities[id].name.to_string());
            [target, first].into_iter().flatten().collect::<Vec<_>>().join(" ")
        });
        let step = Step { what: Do::Add, position: Some(at.to_array().to_vec()), rotation: None, scale: None, fields: Map::new(), ..step.clone() };
        let parent = step.parent.as_deref().map(|parent| self.at(parent)).transpose()?;
        let parts: Vec<(String, Fields)> = vec![(SCATTER.to_owned(), recipe)];
        Ok((self.make(&name, parent, &step, None, parts)?, !is_known))
    }

    /// The models of a recipe by the files that they are. A share may stand beside each, `[["rock", 3], ["log", 1]]` or
    /// `{"rock": 3, "log": 1}`.
    fn name_things(&self, fields: &mut Map<String, Value>) -> Result<(), String> {
        const TAKES: &str = "models is a list of models and prefabs, or an object with a share for each.";
        let Some(given) = fields.get("models") else { return Ok(()) };
        let mut shares = Vec::new();
        let names: Vec<String> = match given {
            Value::String(one) => vec![one.clone()],
            Value::Array(all) => all.iter().map(|one| one.as_str().map(str::to_owned).ok_or(TAKES)).collect::<Result<_, _>>()?,
            Value::Object(all) => {
                shares = all.values().map(|share| share.as_f64().filter(|share| *share >= 0.0).ok_or(TAKES)).collect::<Result<_, _>>()?;
                all.keys().cloned().collect()
            }
            _ => return Err(TAKES.to_owned()),
        };
        if names.is_empty() {
            return Err(TAKES.to_owned());
        }
        // A file with several plants in a row is each of them, and they share its part.
        let sets = names.iter().map(|name| Ok(model_sets::apart(&self.root, &self.thing(name)?))).collect::<Result<Vec<_>, String>>()?;
        if shares.is_empty() && sets.len() > 1 && sets.iter().any(|set| set.len() > 1) {
            shares = vec![1.0; sets.len()];
        }
        let each = |(share, set): (f64, &Vec<String>)| std::iter::repeat_n((share / set.len() as f64 * 1000.0).round() / 1000.0, set.len());
        let shares: Vec<f64> = shares.into_iter().zip(&sets).flat_map(each).collect();
        fields.insert("models".to_owned(), json!(sets.concat()));
        if !shares.is_empty() {
            fields.insert("weights".to_owned(), json!(shares));
        }
        Ok(())
    }

    /// A model or a prefab by its path or by its name.
    pub(super) fn thing(&self, name: &str) -> Result<String, String> {
        let name = name.trim().replace('\\', "/");
        let (file, part) = name.split_once('#').map_or((name.as_str(), None), |(file, part)| (file, Some(part)));
        let is_model = |file: &str| ["glb", "gltf", "fbx", "obj"].iter().any(|end| file.rsplit_once('.').is_some_and(|(_, own)| own.eq_ignore_ascii_case(end)));
        if is_model(file) && self.root.join(file).is_file() {
            return Ok(name);
        }
        if !is_model(file)
            && let Ok(prefab) = self.prefab(file)
        {
            return Ok(prefab);
        }
        let files = horizon_agent::files::below(&self.root);
        let shown = |path: &std::path::PathBuf| path.strip_prefix(&self.root).unwrap_or(path).to_string_lossy().replace('\\', "/");
        let models: Vec<String> = files.iter().map(shown).filter(|path| is_model(path)).collect();
        let wanted = stem_of(file).to_lowercase();
        let found: Vec<&String> = models.iter().filter(|path| stem_of(path).to_lowercase() == wanted).collect();
        match found.as_slice() {
            [one] => Ok(part.map_or_else(|| (*one).clone(), |part| format!("{one}#{part}"))),
            [] => {
                let near = near(&wanted, models.iter().map(|path| stem_of(path)), 6);
                let there = if near.is_empty() { " assets lists those of the project.".to_owned() } else { format!(" Near it: {}.", near.join(", ")) };
                Err(format!("There is no model or prefab {name}.{there}"))
            }
            several => Err(format!("{name} is there {} times: {}.", several.len(), several.iter().map(|path| path.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }

    /// The entities that a recipe names, by their whole paths. Answers with the one that it goes along or around.
    fn name_places(&self, fields: &mut Map<String, Value>) -> Result<Option<usize>, String> {
        let path = |id: usize| pipeline::path(&self.document, id).join("/");
        let mut target = None;
        if let Some(name) = fields.get("target").and_then(Value::as_str).filter(|name| !name.trim().is_empty()) {
            let id = self.at(name)?;
            target = Some(id);
            fields.insert("target".to_owned(), path(id).into());
        }
        if let Some(Value::Array(names)) = fields.get("avoid") {
            let names = names.iter().map(|name| Ok(path(self.at(name.as_str().ok_or("avoid is a list of names of entities.")?)?))).collect::<Result<Vec<_>, String>>()?;
            fields.insert("avoid".to_owned(), json!(names));
        }
        Ok(target)
    }

    /// An area of a call is of the world, `[x, z, radius]`, and one of a file is seen from its group.
    fn see_area(&self, fields: &mut Map<String, Value>, from: Vec3) -> Result<(), String> {
        let Some(discs) = discs(fields)? else { return Ok(()) };
        let round = |value: f32| (f64::from(value) * 100.0).round() / 100.0;
        let own: Vec<[f64; 3]> = discs.into_iter().map(|disc| [round(disc.x - from.x), round(disc.y - from.z), round(disc.z)]).collect();
        fields.insert("area".to_owned(), json!(own));
        Ok(())
    }
}

impl Edited {
    /// Notes a group that things are placed for when all steps are done.
    pub(super) fn strews(&mut self, group: String, is_low: bool) {
        if is_low {
            self.on_ground.push(Lands { path: group.clone(), on: vec![] });
        }
        if !self.scattered.contains(&group) {
            self.scattered.push(group);
        }
    }
}

fn discs(fields: &Map<String, Value>) -> Result<Option<Vec<Vec3>>, String> {
    let Some(area) = fields.get("area") else { return Ok(None) };
    let wrong = || "area is a list of circles of the world, [x, z, radius]. One with a negative radius takes away.".to_owned();
    let discs: Vec<[f32; 3]> = serde_json::from_value(area.clone()).map_err(|_| wrong())?;
    if discs.is_empty() || discs.iter().flatten().any(|number| !number.is_finite()) {
        return Err(wrong());
    }
    Ok(Some(discs.into_iter().map(Vec3::from).collect()))
}

/// The middle of the box around an area.
fn middle(fields: &Map<String, Value>) -> Result<Option<Vec3>, String> {
    let Some(discs) = discs(fields)? else { return Ok(None) };
    let around = discs.iter().filter(|disc| disc.z > 0.0).map(|disc| (disc.truncate() - disc.z, disc.truncate() + disc.z));
    let around = around.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).ok_or("area needs a circle with a radius above 0.")?;
    let middle = (around.0 + around.1) * 0.5;
    Ok(Some(Vec3::new(middle.x, 0.0, middle.y)))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use horizon_agent::Cancel;

    use super::super::super::Measuring;
    use super::super::super::tests::project;
    use super::*;

    const BANK: &str = "scene 3d\n\nentity Ground {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block {\n        size: (80, 1, 80),\n    },\n}\n\n\
        entity Brook {\n    position: (0, 0, 30),\n    Path3D path {\n        points: [(0, 0, 0), (0, 0, -60)],\n        width: 4,\n    },\n}\n\n\
        entity House {\n    position: (6, 2, 0),\n    PrototypeBlock3D block {\n        size: (6, 4, 6),\n    },\n}\n";
    const STONE: &str = "prefab 3d\nentity Stone {\n    PrototypeBlock3D block {\n        size: (0.6, 0.6, 0.6),\n    },\n}\n";

    fn bank() -> (tempfile::TempDir, Scene) {
        let (folder, scene) = project(BANK);
        std::fs::write(folder.path().join("prefabs/stone.prefab.hor"), STONE).unwrap();
        (folder, scene)
    }

    fn steps(value: Value) -> Vec<Step> {
        serde_json::from_value(value).expect("steps")
    }

    fn placed(folder: &Path, scene: &Scene, groups: Vec<String>) -> (String, Vec<String>) {
        let folder = horizon_agent::place::real(folder).unwrap();
        Measuring::default().scatter(&folder, &folder.join("Yard.scene.hor"), scene.text().to_owned(), groups, &Cancel::default()).unwrap_or_else(|why| panic!("{why}"))
    }

    #[test]
    fn stones_lie_along_a_path_beside_what_stands_there() {
        let (folder, mut scene) = bank();
        let edited = scene.change(&steps(json!([{ "do": "scatter", "fields": { "models": ["stone"], "target": "Brook", "count": 40, "max_distance": 6 } }]))).unwrap();
        assert_eq!((edited.done.as_slice(), edited.scattered.as_slice()), (["wrote the recipe of Brook Stone".to_owned()].as_slice(), ["Brook Stone".to_owned()].as_slice()));
        assert!(edited.on_ground.is_empty() && scene.text().contains("models: [\"prefabs/stone.prefab.hor\"]") && scene.text().contains("shape: along"), "{}", scene.text());

        let (text, said) = placed(folder.path(), &scene, edited.scattered);
        assert!(said[0].starts_with("placed ") && said[0].contains(" of 40 below Brook Stone: stone "), "{said:?}");
        let there = Scene::read(&scene.root, &scene.document.path, &text).unwrap();
        let group = there.at("Brook Stone").unwrap();
        let stones: Vec<Vec3> = there.document.children_of(group).map(|child| there.world_of(child)).collect();
        assert!(stones.len() > 25, "{said:?}");
        for at in &stones {
            assert!(at.x.abs() > 2.0 && at.y.abs() < 0.5, "a stone lies in the brook or in the air, {at}");
            assert!((at.x - 6.0).abs() > 3.0 || at.z.abs() > 3.0, "a stone lies in the house, {at}");
        }

        // Another recipe for the same group takes the place of what was there.
        let mut scene = there;
        let edited = scene.change(&steps(json!([{ "do": "scatter", "entity": "Brook Stone", "fields": { "count": 5, "side": "left" } }]))).unwrap();
        let (text, said) = placed(folder.path(), &scene, edited.scattered);
        let there = Scene::read(&scene.root, &scene.document.path, &text).unwrap();
        let stones: Vec<Vec3> = there.document.children_of(there.at("Brook Stone").unwrap()).map(|child| there.world_of(child)).collect();
        assert!(stones.len() == 5 && stones.iter().all(|at| at.x < -2.0), "{said:?} {stones:?}");
    }

    #[test]
    fn stones_lie_around_a_lake_and_reeds_stand_in_it() {
        let (folder, mut scene) = bank();
        let lake = json!([{ "do": "add", "name": "Lake", "components": { "Water3D": { "size": [20, 1, 20], "shape": "disc" } }, "position": [-20, 0.2, 0] }]);
        scene.change(&steps(lake)).unwrap();
        for (name, near, far, deep) in [("Stones", 0.5, 3.0, 0.0), ("Reeds", -3.0, 0.0, 0.5)] {
            let fields = json!({ "models": ["stone"], "target": "Lake", "count": 30, "min_distance": near, "max_distance": far, "max_water_depth": deep });
            let edited = scene.change(&steps(json!([{ "do": "scatter", "name": name, "fields": fields }]))).unwrap();
            let (text, said) = placed(folder.path(), &scene, edited.scattered);
            let there = Scene::read(&scene.root, &scene.document.path, &text).unwrap();
            let group = there.at(name).unwrap();
            let away: Vec<f32> = there.document.children_of(group).map(|child| there.world_of(child).with_y(0.0).distance(Vec3::X * -20.0) - 10.0).collect();
            assert!(away.len() > 20 && away.iter().all(|away| (near - 0.2..=far + 0.2).contains(away)), "{said:?} {away:?}");
        }
    }

    #[test]
    fn an_area_is_of_the_world_and_its_group_goes_on_the_ground() {
        let (folder, mut scene) = bank();
        let edited = scene.change(&steps(json!([{ "do": "scatter", "name": "Pile", "fields": { "models": { "stone": 2 }, "area": [[-20, 10, 4]], "count": 6 } }]))).unwrap();
        assert_eq!(edited.on_ground, [Lands { path: "Pile".to_owned(), on: vec![] }]);
        assert!(scene.text().contains("area: [(0, 0, 4)]") && scene.text().contains("position: (-20, 0, 10)") && scene.text().contains("weights: [2]"), "{}", scene.text());
        let (text, _) = placed(folder.path(), &scene, edited.scattered);
        let there = Scene::read(&scene.root, &scene.document.path, &text).unwrap();
        let group = there.at("Pile").unwrap();
        assert!(there.document.children_of(group).count() > 0);
        assert!(there.document.children_of(group).all(|child| there.world_of(child).with_y(0.0).distance(Vec3::new(-20.0, 0.0, 10.0)) <= 4.0), "{text}");
    }

    #[test]
    fn a_file_with_several_plants_is_each_of_them() {
        let (folder, mut scene) = bank();
        std::fs::create_dir_all(folder.path().join("models")).unwrap();
        std::fs::write(folder.path().join("models/reed.gltf"), model_sets::tests::row(&[0.0, 1.5])).unwrap();
        scene.change(&steps(json!([{ "do": "scatter", "fields": { "models": { "reed": 3, "stone": 1 }, "target": "Brook" } }]))).unwrap();
        let text = scene.text();
        assert!(text.contains("\"models/reed.gltf#Reed1\"") && text.contains("\"models/reed.gltf#Reed2\"") && text.contains("weights: [1.5, 1.5, 1]"), "{text}");
    }

    #[test]
    fn what_cant_be_scattered_is_said() {
        let (_folder, mut scene) = bank();
        let mut why = |step: Value| scene.change(&steps(json!([step]))).expect_err("it can't be done");
        assert!(why(json!({ "do": "scatter", "fields": { "target": "Brook" } })).contains("Give models"));
        assert!(why(json!({ "do": "scatter", "fields": { "models": ["stones"], "target": "Brook" } })).contains("no model or prefab stones"));
        assert!(why(json!({ "do": "scatter", "fields": { "models": ["stone"] } })).contains("Where?"));
        assert!(why(json!({ "do": "scatter", "entity": "Brook", "fields": { "count": 3 } })).contains("give it as target"));
        assert!(why(json!({ "do": "scatter", "fields": { "models": ["stone"], "area": [[1, 2]] } })).contains("[x, z, radius]"));
    }
}
