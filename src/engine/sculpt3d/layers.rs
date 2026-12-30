use std::path::Path;

use horizon::components3d::{AssetPath, MAX_TERRAIN_EDIT_LAYERS};

use crate::engine::EngineWorkspaceView;

use super::super::document::{Document, field_value, quoted, unquote};
use super::super::ground3d::{GROUND, Kept, free_path};

pub(super) const KIND: &str = "TerrainEditLayer3D";

pub(in crate::engine) struct Row {
    pub component: usize,
    pub name: String,
    pub asset: Option<AssetPath>,
    pub strength: f32,
    pub locked: bool,
    pub visible: bool,
    pub is_base: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) enum Press {
    Toggle,
    Add,
    Choose(usize),
    Lock(usize),
    Show(usize),
    Strength(usize, bool),
    Remove(usize),
}

pub(in crate::engine) fn rows(document: &Document, index: usize) -> Option<Vec<Row>> {
    let entity = document.entities.get(index)?;
    let base = entity
        .components
        .iter()
        .position(|part| part.kind == GROUND)?;
    let field =
        |part: usize, key| field_value(&entity.components[part].fields, &document.source, &[key]);
    if field(base, "heights").is_none_or(|value| unquote(value).is_empty()) {
        return None;
    }
    let mut rows = vec![Row {
        component: base,
        name: "Base".into(),
        asset: None,
        strength: 1.0,
        locked: field(base, "base_locked") == Some("true"),
        visible: true,
        is_base: true,
    }];
    for (component, part) in entity
        .components
        .iter()
        .enumerate()
        .filter(|(_, part)| part.kind == KIND)
    {
        let path = field(component, "heights").map(unquote).unwrap_or_default();
        let strength = field(component, "strength")
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(1.0);
        let name = if part.name.is_empty() {
            format!("Edit Layer {}", rows.len())
        } else {
            part.name.clone()
        };
        rows.push(Row {
            component,
            name,
            strength: strength.clamp(0.0, 1.0),
            asset: (!path.is_empty()).then(|| AssetPath::new(&path)),
            locked: field(component, "locked") == Some("true"),
            visible: field(component, "visible") != Some("false"),
            is_base: false,
        });
    }
    Some(rows)
}

pub(super) fn add(document: &mut Document, index: usize, root: &Path) -> Result<AssetPath, String> {
    let rows = rows(document, index).ok_or("Select a sculpted terrain first.")?;
    if rows.len() > MAX_TERRAIN_EDIT_LAYERS {
        return Err("A terrain can have up to eight edit layers.".into());
    }
    let stem = format!("{} Edit Layer", document.entities[index].name);
    let path = free_path(document, Kept::Land, &stem, root);
    document.add_component_with_fields(index, KIND, &[("heights", &quoted(&path))])?;
    Ok(AssetPath::new(&path))
}

fn field(
    document: &mut Document,
    index: usize,
    part: usize,
    key: &str,
    value: String,
) -> Result<(), String> {
    let before = document.source.clone();
    document.preview_field(index, Some(part), key, value)?;
    document.finish_edit(before);
    Ok(())
}

impl EngineWorkspaceView {
    pub(in crate::engine) fn edit_terrain_layers(&mut self, press: Press) {
        let Some(index) = self.chosen_to_paint() else {
            return;
        };
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else {
            return;
        };
        if view.brush.is_painting() {
            return;
        }
        if press == Press::Toggle {
            view.brush.shows_edit_layers = !view.brush.shows_edit_layers;
            return;
        }
        let Some(rows) = rows(document, index) else {
            return;
        };
        let picked = |part| rows.iter().find(|row| row.component == part);
        let result = match press {
            Press::Add => add(document, index, &view.library.root)
                .map(|path| view.brush.edit_layer = Some(path)),
            Press::Choose(part) => {
                if let Some(row) = picked(part).filter(|row| row.is_base || row.asset.is_some()) {
                    view.brush.edit_layer = row.asset.clone();
                }
                Ok(())
            }
            Press::Lock(part) => picked(part).map_or(Ok(()), |row| {
                let key = if row.is_base { "base_locked" } else { "locked" };
                field(document, index, part, key, (!row.locked).to_string())
            }),
            Press::Show(part) => picked(part)
                .filter(|row| !row.is_base)
                .map_or(Ok(()), |row| {
                    field(document, index, part, "visible", (!row.visible).to_string())
                }),
            Press::Strength(part, up) => {
                picked(part)
                    .filter(|row| !row.is_base)
                    .map_or(Ok(()), |row| {
                        let value = (row.strength + if up { 0.1 } else { -0.1 }).clamp(0.0, 1.0);
                        field(document, index, part, "strength", format!("{value:.2}"))
                    })
            }
            Press::Remove(part) => picked(part)
                .filter(|row| !row.is_base)
                .map_or(Ok(()), |row| {
                    document.remove_component(index, part)?;
                    if view.brush.edit_layer == row.asset {
                        view.brush.edit_layer = None;
                    }
                    Ok(())
                }),
            Press::Toggle => Ok(()),
        };
        self.result(result);
    }
}

#[cfg(test)]
mod tests {
    use glam::IVec2;
    use horizon::terrain::{Area, Heights};

    use super::*;

    #[test]
    fn adding_after_an_unsaved_removal_does_not_inherit_the_removed_layer() {
        let folder = tempfile::tempdir().unwrap();
        let source = "scene 3d\nentity Yard {\n    Terrain3D ground { heights: \"terrain/Base\" },\n}\n";
        let mut document = Document::parse(folder.path().join("Yard.scene.hor"), source.into()).unwrap();
        let first = add(&mut document, 0, folder.path()).unwrap();
        let mut sculpted = Heights::default();
        sculpted.write(Area::new(IVec2::ZERO, IVec2::ONE), &[-4.0]);
        document.lands.open(first.as_str(), folder.path().join(first.as_str()), Heights::default(), Some(sculpted), 9);
        document.remove_component(0, 1).unwrap();
        let second = add(&mut document, 0, folder.path()).unwrap();
        assert_ne!(first, second);
        assert!(document.lands.get(second.as_str()).is_none());
        document.undo();
        document.undo();
        assert_eq!(rows(&document, 0).unwrap()[1].asset.as_ref(), Some(&first));
        assert_eq!(document.lands.get(first.as_str()).unwrap().heights.height_at(glam::Vec2::ZERO), -4.0);
    }
}
