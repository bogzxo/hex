//! The entity that is selected in the scene behind the Character Editor, and what a page writes into it, such as what it wears.

use std::collections::BTreeSet;

use horizon::assets3d::AssetPath;
use horizon::components3d::Garment3D;

use super::super::EngineWorkspaceView;
use super::super::color_value::Written;
use super::super::document::{Component, Document, block_text, entries_of, field_value, quoted, unquote};
use super::super::prefabs::parse_tint;

/// A component of the entity as the scene has it.
#[derive(Clone, Debug, PartialEq)]
pub(in super::super) struct Written3D {
    pub kind: String,
    pub name: String,
    pub fields: Vec<(String, String)>,
}

/// An entity whose `Mesh3D` has the model that is edited.
#[derive(Clone, Debug, PartialEq)]
pub(in super::super) struct Wearer {
    pub name: String,
    pub parts: Vec<Written3D>,
}

/// Components that come in place of others on the entity.
#[derive(Clone, Debug, PartialEq)]
pub(in super::super) struct Swap {
    /// By their places among [`Wearer::parts`].
    pub gone: Vec<usize>,
    pub parts: Vec<String>,
}

const GARMENT: &str = "Garment3D";

impl Written3D {
    fn of(component: &Component, document: &Document) -> Self {
        let fields = component.fields.iter().map(|field| (field.name.clone(), document.source[field.value.clone()].to_owned()));
        Self { kind: component.kind.clone(), name: component.name.clone(), fields: fields.collect() }
    }

    fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|(own, _)| own == name).map(|(_, value)| value.trim())
    }

    /// What is worn with it, `None` for another component and for one that is switched off.
    fn garment(&self) -> Option<Garment3D> {
        if self.kind != GARMENT || self.field("enabled") == Some("false") {
            return None;
        }
        let usual = Garment3D::default();
        Some(Garment3D {
            garment: AssetPath::new(&unquote(self.field("garment")?)),
            tint: self.field("tint").and_then(parse_tint).unwrap_or(usual.tint),
            denier: self.field("denier").and_then(super::super::document::number).unwrap_or(usual.denier),
            wear: self.field("wear").and_then(super::super::document::number).unwrap_or(usual.wear),
        })
    }
}

/// A color as it is after a scene was written with it and read again.
pub(super) fn as_written(color: horizon_core::Color) -> horizon_core::Color {
    parse_tint(&Written::of("0xffffff").write(color)).unwrap_or(color)
}

impl Wearer {
    pub fn worn(&self) -> Vec<Garment3D> {
        self.parts.iter().filter_map(Written3D::garment).collect()
    }

    /// What has to be written for the entity to wear these. Each is given with a name for its component, and one that is worn already
    /// stays as it is written.
    pub fn dress<'a>(&self, worn: impl IntoIterator<Item = (&'a Garment3D, &'a str)>) -> Swap {
        let mut worn: Vec<_> = worn.into_iter().collect();
        let mut gone = vec![];
        let mut taken = BTreeSet::new();
        for (at, part) in self.parts.iter().enumerate() {
            match part.garment() {
                Some(own) => match worn.iter().position(|(other, _)| **other == own) {
                    Some(stays) => {
                        worn.remove(stays);
                        taken.insert(part.name.clone());
                    }
                    None => gone.push(at),
                },
                None => { taken.insert(part.name.clone()); }
            }
        }
        let mut parts = vec![];
        for (own, slot) in worn {
            // The one that goes for another tint leaves its name to it, which a script may know.
            let before = gone.iter().map(|at| &self.parts[*at]).find(|part| part.garment().is_some_and(|other| other.garment == own.garment));
            let name = before.map_or(slot, |part| part.name.as_str());
            let mut fields = vec![("garment", quoted(own.garment.as_str()))];
            let usual = Garment3D::default();
            if own.tint != usual.tint {
                fields.push(("tint", Written::of("0xffffff").write(own.tint)));
            }
            if own.denier != usual.denier {
                fields.push(("denier", own.denier.to_string()));
            }
            if own.wear != usual.wear {
                fields.push(("wear", own.wear.to_string()));
            }
            let is_free = |name: &str| !taken.contains(name);
            let name = (2..).map(|count| format!("{name}_{count}")).find(|other| is_free(other)).filter(|_| !is_free(name)).unwrap_or_else(|| name.to_owned());
            parts.push(block_text(&format!("{GARMENT} {name}"), &entries_of(fields, false)));
            taken.insert(name);
        }
        Swap { gone, parts }
    }
}

impl EngineWorkspaceView {
    /// The selected entity of the scene behind the editor in front, if it has the model that is edited there.
    pub(in super::super) fn wearer(&self) -> Option<(usize, Wearer)> {
        let (id, document) = (self.selected()?, self.document.as_ref()?);
        let root = self.project.as_ref().or(self.root.as_ref())?;
        let node = &document.entities[id];
        let mesh = node.components.iter().find(|part| part.kind == "Mesh3D")?;
        let model = unquote(field_value(&mesh.fields, &document.source, &["asset"])?);
        if self.editors.front_path()? != root.join(AssetPath::new(&model).file()) {
            return None;
        }
        let parts = node.components.iter().map(|part| Written3D::of(part, document)).collect();
        Some((id, Wearer { name: node.name.clone(), parts }))
    }

    pub(in super::super) fn write_wearer(&mut self, id: usize, swap: &Swap) {
        if let Some(document) = &mut self.document {
            let result = document.swap_parts(id, &swap.gone, &swap.parts);
            self.result(result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outfit_is_written_into_the_entity_and_read_back() {
        let source = "scene 3d\n\nentity Ada {\n    Mesh3D mesh { asset: \"ada.glb\" },\n    Garment3D shirt { garment: \"shirt.garment.hor\" }, // hers\n    Garment3D hat { garment: \"hat.garment.hor\", enabled: false },\n    \
                      Garment3D legs { garment: \"jeans.garment.hor\", tint: 0x203040 },\n}\n";
        let mut document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        let read = |document: &Document| {
            let node = &document.entities[0];
            Wearer { name: node.name.clone(), parts: node.components.iter().map(|part| Written3D::of(part, document)).collect() }
        };
        let ada = read(&document);
        let garment = |name: &str| Garment3D { garment: AssetPath::new(&format!("{name}.garment.hor")), ..Garment3D::default() };
        let jeans = Garment3D { tint: parse_tint("0x203040").unwrap(), ..garment("jeans") };
        assert_eq!(ada.worn(), [garment("shirt"), jeans.clone()]);
        let same = ada.dress([(&garment("shirt"), "top"), (&jeans, "legs")]);
        assert_eq!(same, Swap { gone: vec![], parts: vec![] });

        let darker = Garment3D { tint: as_written(horizon_core::Color::rgba(0.1, 0.1, 0.1, 1.0)), wear: 0.35, ..jeans };
        let tights = Garment3D { denier: 40.0, ..garment("tights") };
        let wears = [(&darker, "legs"), (&tights, "skin"), (&garment("cap"), "hat")];
        let swap = ada.dress(wears);
        document.swap_parts(0, &swap.gone, &swap.parts).unwrap();
        assert_eq!(read(&document).worn(), [darker.clone(), tights.clone(), garment("cap")], "{}", document.source);
        let names: Vec<_> = document.entities[0].components.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names, ["mesh", "hat", "legs", "skin", "hat_2"]);
        document.undo();
        assert_eq!(document.source, source, "it is one step");
    }
}
