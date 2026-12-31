//! `do: break`: a model or block that breaks into chunks. This writes its component. What it is cut into, how that falls and the
//! files come from whoever has the models, see [`Measuring`](super::super::measure::Measuring::break_things).

use glam::Vec3;
use horizon::components3d::Cause3D;
use serde::Deserialize;

use super::super::super::breaking::{BLAST, BREAKABLE, FALL, HIT, Order, REACH};
use super::super::Scene;
use super::{Step, three};

/// What happens to a copy in a physics world of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Cause {
    Hit,
    Drop,
    Blast,
}

/// A simulation, as a call has it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Simulate {
    cause: Cause,
    impulse: Option<f32>,
    height: Option<f32>,
    radius: Option<f32>,
    /// In the world.
    at: Option<Vec<f32>>,
    direction: Option<Vec<f32>>,
}

/// What is written to files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Bakes {
    Chunks,
    Rubble,
    Both,
}

impl Simulate {
    fn cause(&self) -> Result<Cause3D, String> {
        let place = |given: &Option<Vec<f32>>, what: &str| given.as_deref().map(|numbers| three(numbers, what)).transpose();
        let (at, direction) = (place(&self.at, "at")?, place(&self.direction, "direction")?);
        let more = |given: Option<f32>, usual: f32, what: &str| match given.unwrap_or(usual) {
            number if number.is_finite() && number > 0.0 => Ok(number),
            number => Err(format!("{what} is a number above 0, not {number}.")),
        };
        let unused = |is_given: bool, what: &str, of: &str| if is_given { Err(format!("{what} only counts for {of}.")) } else { Ok(()) };
        unused(self.height.is_some() && self.cause != Cause::Drop, "height", "cause drop")?;
        unused(self.radius.is_some() && self.cause != Cause::Blast, "radius", "cause blast")?;
        unused(direction.is_some() && self.cause != Cause::Hit, "direction", "cause hit")?;
        unused((at.is_some() || self.impulse.is_some()) && self.cause == Cause::Drop, "impulse and at", "hit and blast")?;
        if direction == Some(Vec3::ZERO) {
            return Err("direction can't be [0, 0, 0].".to_owned());
        }
        Ok(match self.cause {
            Cause::Hit => Cause3D::Hit { at, direction, impulse: more(self.impulse, HIT, "impulse")? },
            Cause::Drop => Cause3D::Drop { height: more(self.height, FALL, "height")? },
            Cause::Blast => Cause3D::Blast { at, radius: more(self.radius, REACH, "radius")?, impulse: more(self.impulse, BLAST, "impulse")? },
        })
    }
}

impl Scene {
    /// Lets an entity break with the fields of a step. Answers with its path and what else is wanted of it.
    pub(super) fn break_up(&mut self, id: usize, step: &Step) -> Result<(String, Order), String> {
        if !self.is_3d() {
            return Err("Only things in 3D scenes break into chunks.".to_owned());
        }
        let fields = self.fields_of(BREAKABLE, &step.fields)?;
        let fields: Vec<(&str, String)> = fields.iter().map(|(name, value)| (name.as_str(), value.clone())).collect();
        super::super::super::breaking::set_fields(&mut self.document, id, &fields)?;
        let simulate = step.simulate.as_ref().map(Simulate::cause).transpose()?;
        let bakes = |one: Bakes| step.bake.is_some_and(|bakes| bakes == one || bakes == Bakes::Both);
        Ok((self.path_of(id), Order { simulate, chunks: bakes(Bakes::Chunks), rubble: bakes(Bakes::Rubble) }))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use horizon_agent::Cancel;
    use serde_json::json;

    use super::super::super::measure::Measuring;
    use super::*;

    const WALL: &str = "scene 3d\n\nentity Wall {\n    PrototypeBlock3D block { size: (3, 2, 0.3), surface: brick },\n}\n\nentity Lamp {\n    OmniLight3D light {},\n}\n";

    fn broken(folder: &Path, steps: serde_json::Value) -> Result<(String, Vec<String>), String> {
        let path = folder.join("Test.scene.hor");
        let mut scene = Scene::read(folder, &path, WALL)?;
        let steps: Vec<Step> = serde_json::from_value(steps).map_err(|why| why.to_string())?;
        let edited = scene.change(&steps)?;
        Measuring::default()
            .break_things(folder, &path, scene.text().to_owned(), edited.broken, &Cancel::default())
            .map(|(text, said, _)| (text, said))
    }

    #[test]
    fn one_call_makes_breaks_simulates_and_bakes() {
        let folder = tempfile::tempdir().unwrap();
        let step = json!([{"do": "break", "entity": "Wall", "fields": {"chunks": 30, "pattern": "even"}, "simulate": {"cause": "hit", "impulse": 5000}, "bake": "both"}]);
        let (text, said) = broken(folder.path(), step).unwrap();
        for says in ["Breakable3D ", "chunks: 30", "pattern: even", "baked: \"assets/breakables/wall.chunks.glb\"", "entity \"Wall Rubble\"", "wall.rubble.glb"] {
            assert!(text.contains(says), "{says}\n{text}");
        }
        assert!(said[0].starts_with("Wall: breaks into ") && said[0].contains("% broken, at rest after"), "{said:?}");
        assert!(folder.path().join("assets/breakables/wall.chunks.glb").is_file() && folder.path().join("assets/breakables/wall.rubble.glb").is_file());
    }

    #[test]
    fn what_can_t_break_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let why = broken(folder.path(), json!([{"do": "break", "entity": "Lamp"}])).unwrap_err();
        assert!(why.contains("Lamp has no mesh, block or floor plan to break"), "{why}");
        let why = broken(folder.path(), json!([{"do": "break", "entity": "Wall", "simulate": {"cause": "drop", "impulse": 3}}])).unwrap_err();
        assert!(why.contains("only counts for hit and blast"), "{why}");
        assert!(!folder.path().join("assets").exists());
    }
}
