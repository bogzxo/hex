use std::path::Path;

use horizon::components3d::{AssetPath, MAX_TERRAIN_EDIT_LAYERS};
use horizon::terrain::Heights;

use crate::engine::EngineWorkspaceView;

use super::super::document::{Document, block_text, field_value, next_revision, quoted, unquote};
use super::super::ground3d::{GROUND, Kept, free_path};
use super::super::lands::read_over;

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
    Menu(usize),
    Duplicate(usize),
    Remove(usize),
}

pub(in crate::engine) struct StrengthDrag {
    index: usize,
    pub component: usize,
    state: u64,
    original: f32,
    pub value: f32,
}

impl StrengthDrag {
    fn begin(document: &Document, index: usize, row: &Row, value: f32) -> Self {
        Self { index, component: row.component, state: document.state(), original: row.strength, value }
    }

    fn finish(self, document: &mut Document, keep: bool) -> Result<(), String> {
        let value = (self.value * 100.0).round() / 100.0;
        if !keep || document.state() != self.state || (self.original - value).abs() < 1e-6 {
            return Ok(());
        }
        field(document, self.index, self.component, "strength", format!("{value:.2}"))
    }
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
        let name = if let Some(number) = part.name.strip_prefix("layer_").filter(|value| value.parse::<usize>().is_ok()) {
            format!("Layer {number}")
        } else if part.name.is_empty() {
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
            visible: field(component, "enabled") != Some("false"),
            is_base: false,
        });
    }
    Some(rows)
}

pub(super) fn add(document: &mut Document, index: usize, root: &Path) -> Result<AssetPath, String> {
    let before = document.source.clone();
    insert(document, index, root, None, before)
}

pub(in crate::engine) fn import(document: &mut Document, index: usize, root: &Path, expected: &AssetPath, heights: Heights, before: String) -> Result<AssetPath, String> {
    if &import_path(document, index, root)? != expected { return Err("The height folder was taken while the import ran. Try the import again.".into()); }
    insert(document, index, root, Some((heights, 1.0, false, true)), before)
}

pub(in crate::engine) fn import_path(document: &Document, index: usize, root: &Path) -> Result<AssetPath, String> {
    let rows = rows(document, index).ok_or("Select a sculpted terrain first.")?;
    if rows.len() > MAX_TERRAIN_EDIT_LAYERS {
        return Err("A terrain can have up to eight edit layers.".into());
    }
    let stem = format!("{} Edit Layer", document.entities[index].name);
    Ok(AssetPath::new(&free_path(document, Kept::Land, &stem, root)))
}

fn insert(document: &mut Document, index: usize, root: &Path, contents: Option<(Heights, f32, bool, bool)>, before: String) -> Result<AssetPath, String> {
    let asset = import_path(document, index, root)?;
    let path = asset.as_str();
    let name = (1..).map(|number| format!("layer_{number}")).find(|name| !document.part_name_taken(index, name)).unwrap();
    let mut fields = vec![format!("heights: {}", quoted(path))];
    if let Some((_, strength, locked, enabled)) = &contents {
        fields.extend([format!("strength: {strength}"), format!("locked: {locked}"), format!("enabled: {enabled}")]);
    }
    document.preview_parts(index, &[block_text(&format!("{KIND} {name}"), &fields)])?;
    if let Some((heights, ..)) = contents {
        let on_disk = Heights::new(heights.cell());
        document.lands.open(path, root.join(path), on_disk, Some(heights), next_revision());
    }
    document.finish_edit(before);
    Ok(asset)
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
            view.brush.layer_menu = None;
            return;
        }
        if let Press::Menu(part) = press {
            view.brush.layer_menu = (view.brush.layer_menu != Some(part)).then_some(part);
            return;
        }
        view.brush.layer_menu = None;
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
                    field(document, index, part, "enabled", (!row.visible).to_string())
                }),
            Press::Duplicate(part) => picked(part).filter(|row| !row.is_base).map_or(Ok(()), |row| {
                let asset = row.asset.as_ref().ok_or("The edit layer needs a height folder.")?;
                let own = Path::new(asset.as_str());
                if !own.components().all(|part| matches!(part, std::path::Component::Normal(_))) {
                    return Err("Choose a height folder inside the project.".into());
                }
                let mut grid = Heights::default();
                if let Some(land) = document.lands.get(asset.as_str()).filter(|land| !land.is_outdated()) {
                    grid = land.heights.clone();
                } else {
                    read_over(&mut grid, &view.library.root.join(own))?;
                }
                let before = document.source.clone();
                insert(document, index, &view.library.root, Some((grid, row.strength, row.locked, row.visible)), before).map(|path| view.brush.edit_layer = Some(path))
            }),
            Press::Remove(part) => picked(part)
                .filter(|row| !row.is_base)
                .map_or(Ok(()), |row| {
                    document.remove_component(index, part)?;
                    if view.brush.edit_layer == row.asset {
                        view.brush.edit_layer = None;
                    }
                    Ok(())
                }),
            Press::Toggle | Press::Menu(_) => Ok(()),
        };
        self.result(result);
    }

    pub(in crate::engine) fn begin_layer_strength(&mut self, component: usize, value: f32) -> bool {
        let Some(index) = self.chosen_to_paint() else { return false };
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return false };
        let Some(row) = rows(document, index).and_then(|rows| rows.into_iter().find(|row| row.component == component && !row.is_base)) else { return false };
        let Some(asset) = &row.asset else { return false };
        view.brush.edit_layer = Some(asset.clone());
        view.brush.layer_menu = None;
        view.brush.layer_strength = Some(StrengthDrag::begin(document, index, &row, value));
        true
    }

    pub(in crate::engine) fn finish_layer_strength(&mut self, keep: bool) {
        let Some(drag) = self.view3d.get_mut().as_mut().and_then(|view| view.brush.layer_strength.take()) else { return };
        let Some(document) = self.document.as_mut() else { return };
        let result = drag.finish(document, keep);
        self.result(result);
    }
}

#[cfg(test)]
mod tests {
    use glam::IVec2;
    use horizon::terrain::{Area, Heights};

    use super::*;

    const LAYERED: &str = r#"scene 3d
entity Yard {
    Terrain3D ground { heights: "terrain/Base" },
    TerrainEditLayer3D crater { heights: "terrain/Crater", strength: 0.5, locked: true, enabled: false },
}
"#;

    #[test]
    fn releasing_strength_commits_one_edit_and_escape_leaves_the_source_unchanged() {
        let mut document = Document::parse("Yard.scene.hor".into(), LAYERED.into()).unwrap();
        let original = document.source.clone();
        let state = document.state();
        let row = rows(&document, 0).unwrap().remove(1);
        let mut drag = StrengthDrag::begin(&document, 0, &row, 0.1);
        for value in [0.3, 0.65, 0.8] {
            drag.value = value;
            assert_eq!(document.state(), state);
        }
        drag.finish(&mut document, true).unwrap();
        assert_eq!(rows(&document, 0).unwrap()[1].strength, 0.8);
        document.undo();
        assert_eq!(document.source, original);
        assert_eq!(rows(&document, 0).unwrap()[1].strength, 0.5);

        let mut drag = StrengthDrag::begin(&document, 0, &row, 0.3);
        drag.value = 0.1;
        let state = document.state();
        drag.finish(&mut document, false).unwrap();
        assert_eq!(document.source, original);
        assert_eq!(document.state(), state);
    }

    #[test]
    fn duplicate_copies_the_layer_and_undo_keeps_its_folder_out_of_the_save() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let mut document = Document::parse(root.join("Yard.scene.hor"), LAYERED.into()).unwrap();
        let original = rows(&document, 0).unwrap().remove(1);
        let path = original.asset.as_ref().unwrap().as_str();
        let corner = Area::new(IVec2::ZERO, IVec2::ONE);
        let mut heights = Heights::default();
        heights.write(corner, &[-3.0]);
        document.lands.open(path, root.join(path), heights.clone(), None, next_revision());
        let before = document.source.clone();
        let copied = insert(&mut document, 0, root, Some((heights, original.strength, original.locked, original.visible)), before).unwrap();
        let copy_path = copied.as_str();
        assert_ne!(copy_path, path);
        let copied_row = rows(&document, 0).unwrap().pop().unwrap();
        assert_eq!(copied_row.asset.as_ref(), Some(&copied));
        assert_eq!((copied_row.strength, copied_row.locked, copied_row.visible), (0.5, true, false));
        assert_eq!(document.lands.get(copy_path).unwrap().heights.at(IVec2::ZERO), -3.0);
        document.lands.change(copy_path, next_revision(), |grid| {
            grid.write(corner, &[5.0]);
            corner
        });
        assert_eq!(document.lands.get(copy_path).unwrap().heights.at(IVec2::ZERO), 5.0);
        assert_eq!(document.lands.get(path).unwrap().heights.at(IVec2::ZERO), -3.0);
        assert!(document.unsaved_lands().any(|(path, _)| path == copy_path));

        document.undo();
        assert_eq!(rows(&document, 0).unwrap().len(), 2);
        assert!(!document.unsaved_lands().any(|(path, _)| path == copy_path));
    }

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
