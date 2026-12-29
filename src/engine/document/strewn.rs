//! A group of scattered things in a document: the recipe on its entity, and what was placed by it as ordinary entities below. What
//! somebody has changed among them since is known by its text and stays.

use std::collections::HashSet;
use std::fmt::Write;

use glam::Vec3;
use horizon::components3d::{Scatter3D, ScatterCollision3D, ScatterShape3D, ScatterSide3D};
use horizon::scatter::Placed;

use super::{Document, Place3, block_text, entity_head, quoted, triple};

pub const SCATTER: &str = "Scatter3D";

/// Whether a reference is a prefab and not a model.
pub fn is_prefab(model: &str) -> bool {
    model.ends_with(".hor") || !model.contains('.')
}

/// The name of a model or prefab without its folder and ending.
pub fn stem_of(model: &str) -> &str {
    let part = model.rsplit_once('#').map_or(model, |(_, part)| part);
    let file = part.rsplit('/').next().unwrap_or(part);
    let file = file.strip_prefix("prefabs.").unwrap_or(file);
    file.split('.').next().unwrap_or(file)
}

/// FNV-1a over what an entity says, without its name and however its lines are broken, so that it is the same after a formatter.
fn mark(text: &str) -> u32 {
    let body = text.split_once('{').map_or(text, |(head, body)| if head.contains(':') { text.split_once(':').map_or(body, |(_, rest)| rest) } else { body });
    let letters = body.bytes().filter(|letter| !letter.is_ascii_whitespace() && *letter != b',');
    letters.fold(0x811c_9dc5, |mark, letter| (mark ^ u32::from(letter)).wrapping_mul(0x0100_0193))
}

/// The fields of a recipe that aren't as usual, in the words of a scene.
pub fn recipe_fields(recipe: &Scatter3D) -> Vec<(&'static str, String)> {
    let usual = Scatter3D::default();
    let list = |all: Vec<String>| format!("[{}]", all.join(", "));
    let number = |value: f32| ((f64::from(value) * 1000.0).round() / 1000.0).to_string();
    let mut fields: Vec<(&'static str, String)> = Vec::new();
    let mut put = |is_other: bool, name: &'static str, value: String| {
        if is_other {
            fields.push((name, value));
        }
    };
    put(!recipe.models.is_empty(), "models", list(recipe.models.iter().map(|model| quoted(model)).collect()));
    put(recipe.weights.iter().any(|weight| *weight != 1.0), "weights", list(recipe.weights.iter().map(|weight| number(*weight)).collect()));
    let shape = match recipe.shape {
        ScatterShape3D::Area => "area",
        ScatterShape3D::Along => "along",
        ScatterShape3D::Around => "around",
    };
    put(recipe.shape != usual.shape, "shape", shape.into());
    put(!recipe.target.is_empty(), "target", quoted(&recipe.target));
    put(!recipe.area.is_empty(), "area", list(recipe.area.iter().map(|disc| triple((*disc * 100.0).round() / 100.0)).collect()));
    let side = match recipe.side {
        ScatterSide3D::Both => "both",
        ScatterSide3D::Left => "left",
        ScatterSide3D::Right => "right",
    };
    put(recipe.side != usual.side, "side", side.into());
    put(recipe.from_edge != usual.from_edge, "from_edge", recipe.from_edge.to_string());
    put(recipe.count != usual.count, "count", recipe.count.to_string());
    for (name, value, usual, unit) in [
        ("min_distance", recipe.min_distance, usual.min_distance, ""),
        ("max_distance", recipe.max_distance, usual.max_distance, ""),
        ("spacing", recipe.spacing, usual.spacing, ""),
        ("clumping", recipe.clumping, usual.clumping, ""),
        ("scale", recipe.scale, usual.scale, ""),
        ("scale_spread", recipe.scale_spread, usual.scale_spread, ""),
        ("random_rotation", recipe.random_rotation, usual.random_rotation, "deg"),
        ("random_tilt", recipe.random_tilt, usual.random_tilt, "deg"),
        ("follow_slope", recipe.follow_slope, usual.follow_slope, ""),
        ("slope_limit", recipe.slope_limit, usual.slope_limit, "deg"),
        ("ground_offset", recipe.ground_offset, usual.ground_offset, ""),
        ("max_water_depth", recipe.max_water_depth, usual.max_water_depth, ""),
    ] {
        put(value != usual, name, format!("{}{unit}", number(value)));
    }
    put(!recipe.avoid.is_empty(), "avoid", list(recipe.avoid.iter().map(|name| quoted(name)).collect()));
    let collision = match recipe.collision {
        ScatterCollision3D::Auto => "auto",
        ScatterCollision3D::None => "none",
        ScatterCollision3D::All => "all",
    };
    put(recipe.collision != usual.collision, "collision", collision.into());
    put(recipe.seed != usual.seed, "seed", recipe.seed.to_string());
    put(!recipe.placed.is_empty(), "placed", quoted(&recipe.placed));
    fields
}

impl Document {
    /// A model or a prefab as the text of an entity.
    pub fn thing_text(name: &str, model: &str, place: &[String], collides: bool) -> String {
        let mut entries = place.to_vec();
        if is_prefab(model) {
            return block_text(&entity_head(name, Some(model)), &entries);
        }
        entries.push(block_text("Mesh3D mesh", &[format!("asset: {}", quoted(model))]));
        if collides {
            entries.push(block_text("Collider3D collider", &["shape: convex".to_owned()]));
        }
        block_text(&entity_head(name, None), &entries)
    }

    /// The things below a group that are still as its recipe has placed them. The others were changed or added by somebody.
    pub fn placed_by(&self, group: usize, recipe: &Scatter3D) -> Vec<usize> {
        let mut marks: HashSet<u32> = HashSet::new();
        let letters = recipe.placed.as_bytes().chunks_exact(8).filter_map(|mark| std::str::from_utf8(mark).ok());
        marks.extend(letters.filter_map(|mark| u32::from_str_radix(mark, 16).ok()));
        let below: Vec<usize> = self.children_of(group).collect();
        below.into_iter().filter(|child| marks.contains(&mark(self.text_of(*child)))).collect()
    }

    /// The things of a recipe as the texts of entities below `group`, and the checksums of them all.
    fn strewn_texts(&self, group: usize, recipe: &Scatter3D, placed: &[Placed], heights: &[f32]) -> Result<(Vec<String>, String), String> {
        let above = self.world3(group);
        if above.matrix3.determinant().abs() < super::copies::FLAT {
            return Err("Can't scatter below an entity with zero scale".into());
        }
        let above = above.inverse();
        let mut taken: HashSet<String> = self.children_of(group).map(|child| self.entities[child].name.clone()).collect();
        let (mut texts, mut marks) = (Vec::with_capacity(placed.len()), String::new());
        let mut numbers = vec![1_usize; recipe.models.len()];
        for one in placed {
            let Some(model) = recipe.models.get(one.thing) else { continue };
            let stem = stem_of(model);
            let name = loop {
                let number = numbers[one.thing];
                numbers[one.thing] += 1;
                let name = if number == 1 { stem.to_owned() } else { format!("{stem}{number}") };
                if taken.insert(name.clone()) {
                    break name;
                }
            };
            let collides = recipe.collides(heights.get(one.thing).copied().unwrap_or(0.0) * one.scale);
            let text = Self::thing_text(&name, model, &place_entries(Place3::of(above * one.matrix())), collides);
            let _ = write!(marks, "{:08x}", mark(&text));
            texts.push(text);
        }
        Ok((texts, marks))
    }

    /// Whether a recipe would still place what it has placed, without what somebody has changed among it.
    pub fn is_as_strewn(&self, group: usize, recipe: &Scatter3D, placed: &[Placed], heights: &[f32]) -> bool {
        self.strewn_texts(group, recipe, placed, heights).is_ok_and(|(_, marks)| marks == recipe.placed)
    }

    /// Writes a recipe and what was placed by it, in place of what it had placed before, and gives the recipe the new checksums. It is
    /// no step of undo yet.
    pub fn put_strewn(&mut self, group: usize, recipe: &mut Scatter3D, placed: &[Placed], heights: &[f32]) -> Result<(), String> {
        let path = crate::engine::pipeline::path(self, group);
        let lost = || "Can't find the group".to_owned();
        let old = self.placed_by(group, recipe);
        if !old.is_empty() {
            let gone = self.removals(&self.entities[group].block, old.iter().map(|child| self.entities[*child].range.clone()).collect());
            self.patch(gone.into_iter().map(|range| (range, String::new())).collect(), false)?;
        }
        let group = self.at_path(&path).ok_or_else(lost)?;
        let texts;
        (texts, recipe.placed) = self.strewn_texts(group, recipe, placed, heights)?;
        self.write_recipe(group, recipe)?;
        if texts.is_empty() {
            return Ok(());
        }
        let group = self.at_path(&path).ok_or_else(lost)?;
        self.patch(self.append(&self.entities[group].block, &texts), false)
    }

    /// Writes a recipe into the component of a group, or into a new one.
    pub fn write_recipe(&mut self, group: usize, recipe: &Scatter3D) -> Result<(), String> {
        let entries: Vec<String> = recipe_fields(recipe).into_iter().map(|(name, value)| format!("{name}: {value}")).collect();
        let node = &self.entities[group];
        let edits = match node.component(SCATTER) {
            Some(component) => {
                let indentation = self.indentation(component.range.start);
                let text = laid_out(&block_text(&format!("{SCATTER} {}", component.name), &entries), indentation.len() / 4);
                vec![(component.range.clone(), super::indented(&text, indentation))]
            }
            None => {
                let level = self.indentation(node.range.start).len() / 4 + 1;
                self.append(&node.block, &[laid_out(&block_text(&format!("{SCATTER} scatter"), &entries), level)])
            }
        };
        self.patch(edits, false)
    }
}

/// A component as the formatter breaks its long lists, so many entities deep.
fn laid_out(block: &str, level: usize) -> String {
    const WIDE: usize = 100;
    if level == 0 || block.lines().all(|line| line.len() + level * 4 < WIDE) {
        return block.to_owned();
    }
    let inner = " ".repeat(level * 4);
    let mut text = "scene 3d\n".to_owned();
    for depth in 0..level {
        text += &format!("{}entity X {{\n", " ".repeat(depth * 4));
    }
    text += &format!("{inner}{},\n", super::indented(block, &inner));
    for depth in (0..level).rev() {
        text += &format!("{}}}\n", " ".repeat(depth * 4));
    }
    let parsed = hidl_syntax::parse(&text, hidl_syntax::ParseOptions { retain_trivia: true });
    if !parsed.errors.is_empty() {
        return block.to_owned();
    }
    let text = hidl_syntax::format(&parsed.ast);
    let head = format!("{inner}{}", block.lines().next().unwrap_or_default());
    let end = format!("\n{inner}}}");
    let found = text.find(&head).and_then(|from| Some(from + inner.len()..from + text[from..].find(&end)? + end.len()));
    found.map_or_else(|| block.to_owned(), |range| super::outdented(&text[range], &inner))
}

/// Where something stands, in whole millimetres and tenths of a degree, and nothing of it that is as usual.
fn place_entries(place: Place3) -> Vec<String> {
    let round = |value: Vec3, parts: f32| (value * parts).round() / parts;
    let mut entries = vec![format!("position: {}", triple(round(place.position, 1000.0)))];
    let turn = round(place.rotation, 10.0);
    if turn != Vec3::ZERO {
        entries.push(format!("rotation: {}", triple(turn)));
    }
    let scale = round(place.scale, 1000.0);
    if scale != Vec3::ONE {
        entries.push(format!("scale: {}", triple(scale)));
    }
    entries
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;

    const SCENE: &str = "scene 3d\n\nentity Rocks {\n    position: (10, 2, 0),\n    Scatter3D scatter { models: [\"assets/rock.glb\"] },\n}\n";

    fn placed(all: &[f32]) -> Vec<Placed> {
        all.iter().map(|x| Placed { thing: 0, at: Vec3::new(*x, 2.0, 0.0), rotation: Quat::IDENTITY, scale: 1.0 }).collect()
    }

    fn recipe() -> Scatter3D {
        Scatter3D { models: vec!["assets/rock.glb".into()], count: 3, ..Scatter3D::default() }
    }

    #[test]
    fn what_was_placed_is_replaced_and_what_somebody_changed_stays() {
        let mut document = Document::parse("A.scene.hor".into(), SCENE.into()).unwrap();
        let mut recipe = recipe();
        document.put_strewn(0, &mut recipe, &placed(&[11.0, 12.0, 13.0]), &[1.0]).unwrap();
        assert_eq!(document.entities.len(), 4, "{}", document.source);
        assert_eq!(recipe.placed.len(), 24);
        assert!(document.source.contains("position: (1, 0, 0)") && document.source.contains("Collider3D"), "{}", document.source);
        assert!(document.is_as_strewn(0, &recipe, &placed(&[11.0, 12.0, 13.0]), &[1.0]));
        assert!(!document.is_as_strewn(0, &recipe, &placed(&[11.0, 12.0]), &[1.0]));
        // Somebody moves one of them, and then there are only two others.
        let place = Place3 { position: Vec3::new(5.0, 0.0, 0.0), ..document.entities[2].place(&document.source) };
        document.set_place(2, place, true).unwrap();
        assert_eq!(document.placed_by(0, &recipe).len(), 2);
        document.put_strewn(0, &mut recipe, &placed(&[14.0]), &[0.2]).unwrap();
        assert_eq!(document.entities.len(), 3, "{}", document.source);
        assert!(document.source.contains("(5, 0, 0)") && document.source.contains("(4, 0, 0)") && !document.source.contains("(1, 0, 0)"));
        // None at all is an empty group, and the recipe stays.
        document.put_strewn(0, &mut recipe, &[], &[1.0]).unwrap();
        assert_eq!(document.entities.len(), 2, "{}", document.source);
        assert!(document.source.contains("Scatter3D scatter"));
    }

    #[test]
    fn a_long_recipe_is_written_as_the_formatter_does() {
        let mut document = Document::parse("A.scene.hor".into(), SCENE.into()).unwrap();
        let before = document.source.clone();
        let area = (0..40).map(|number| Vec3::new(number as f32 * 1.37, -3.2, 4.0)).collect();
        let mut recipe = Scatter3D { area, ..recipe() };
        document.put_strewn(0, &mut recipe, &placed(&[11.0, 12.5]), &[1.0]).unwrap();
        // It compares with the formatter itself.
        document.finish_edit(before.clone());
        assert!(document.source.lines().filter(|line| !line.contains("placed")).all(|line| line.len() <= 120), "{}", document.source);
        document.undo();
        assert_eq!(document.source, before);
    }

    #[test]
    fn every_field_of_a_recipe_is_read_back() {
        let whole = Scatter3D {
            weights: vec![0.5],
            shape: ScatterShape3D::Along,
            target: "Valley/Brook".into(),
            side: ScatterSide3D::Left,
            from_edge: false,
            avoid: vec!["Path".into()],
            collision: ScatterCollision3D::None,
            random_tilt: 12.0,
            seed: 9,
            ..recipe()
        };
        let mut document = Document::parse("A.scene.hor".into(), SCENE.into()).unwrap();
        document.write_recipe(0, &whole).unwrap();
        let mut world = crate::engine::world3d::DocumentWorld3D::new(std::path::Path::new("."));
        world.read(&document);
        let read = world.world.query::<Scatter3D>().next().map(|(_, recipe)| recipe.clone());
        assert_eq!(read, Some(whole), "{}", document.source);
    }
}
