//! The names and the texts of material files.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use horizon::assets3d::AssetPath;
use horizon::components3d::Materials3D;

/// How the file of a material ends.
pub(in super::super) const ENDING: &str = ".material.hor";

/// The texts of the material files of a project.
pub(in super::super) type Texts = BTreeMap<AssetPath, Rc<str>>;

/// The files as the engine reads them, and what is wrong in them.
pub(in super::super) fn read(texts: &Texts) -> (Arc<Materials3D>, Vec<String>) {
    let places: Vec<_> = texts.keys().map(|path| path.as_str().to_owned()).collect();
    let text = |path: &str| texts.get(&AssetPath::new(path)).map(|text| text.to_string()).ok_or_else(|| format!("File not found: {path}"));
    let (read, wrong) = Materials3D::load(&places, text);
    (Arc::new(read), wrong)
}
