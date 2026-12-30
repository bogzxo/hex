//! The names and the texts of material files.

use std::collections::BTreeMap;
use std::path::Path;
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

/// `leather` for `materials/leather.material.hor`.
pub(in super::super) fn name_of(path: &AssetPath) -> &str {
    let file = path.as_str().rsplit('/').next().unwrap_or_default();
    file.strip_suffix(ENDING).unwrap_or(file)
}

/// The text of a new file that builds on `base` and sets nothing yet.
pub(super) fn variant_of(base: &AssetPath, name: &str) -> String {
    let word = |word: &str| word.chars().take(1).flat_map(char::to_uppercase).chain(word.chars().skip(1)).collect::<String>();
    let title: String = name.split('_').map(word).collect();
    format!("material {title}: materials.{} {{\n}}\n", name_of(base))
}

/// Whether the file of a new material can be called like this.
pub(super) fn is_name(name: &str) -> bool {
    let mut letters = name.chars();
    letters.next().is_some_and(|first| first.is_ascii_lowercase()) && letters.all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '_')
}

/// The path of a new material in the folder of this one.
pub(super) fn beside(path: &AssetPath, name: &str) -> AssetPath {
    let folder = Path::new(path.as_str()).parent().map_or_else(String::new, |folder| folder.to_string_lossy().replace('\\', "/"));
    AssetPath::new(&if folder.is_empty() { format!("{name}{ENDING}") } else { format!("{folder}/{name}{ENDING}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_variant_stands_beside_its_base() {
        let worn = AssetPath::new("materials/worn.material.hor");
        assert_eq!(name_of(&worn), "worn");
        assert_eq!(variant_of(&worn, "old_red"), "material OldRed: materials.worn {\n}\n");
        assert_eq!(beside(&worn, "old_red").as_str(), "materials/old_red.material.hor");
        assert_eq!(beside(&AssetPath::new("worn.material.hor"), "red").as_str(), "red.material.hor");
        assert!(is_name("old_red") && !is_name("Old") && !is_name("2nd") && !is_name(""));
    }
}
