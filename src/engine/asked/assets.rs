//! What a game is made from, found by name with what somebody has to know to use it: how large a model is, which clips it has,
//! how many pixels a texture has.

use std::path::{Path, PathBuf};

use glam::Vec3;
use horizon::assets3d::thumbnails::{ThumbnailScene, shrink};
use horizon::desktop::encode_png_rgba;
use horizon_agent::answer::Lines;
use serde::Deserialize;

use super::super::assets_dock::{AssetsDock, Category};
use super::super::viewport3d::surface::maps_of;
use super::super::{incoming, prefab_picture, thumbs};

/// Models that together are larger than this aren't read whole for a list, in bytes.
const MOST_READ: u64 = 96 << 20;
/// How many files are looked into at once.
const TOGETHER: usize = 6;
/// The longer side of an image, in pixels.
const SIDE: u32 = 768;
const MOST_CLIPS: usize = 24;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Do {
    #[default]
    Find,
    Show,
    Import,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    #[default]
    Any,
    Model,
    Material,
    Texture,
    Sound,
    Clip,
    Prefab,
}

/// A question about the assets, as a call has it.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Wanted {
    #[serde(rename = "do")]
    pub what: Do,
    pub query: Option<String>,
    pub kind: Kind,
    pub path: Option<String>,
    pub limit: usize,
}

impl Default for Wanted {
    fn default() -> Self {
        Self { what: Do::Find, query: None, kind: Kind::Any, path: None, limit: 30 }
    }
}

/// What a glTF file says about its clips.
#[derive(Deserialize)]
struct Header {
    #[serde(default)]
    meshes: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    animations: Vec<Animation>,
}

#[derive(Deserialize)]
struct Animation {
    name: Option<String>,
}

fn header(file: &Path) -> Option<Header> {
    let is_gltf = file.extension().is_some_and(|end| end.eq_ignore_ascii_case("glb") || end.eq_ignore_ascii_case("gltf"));
    serde_json::from_slice(&incoming::json_of(file).ok().filter(|_| is_gltf)?).ok()
}

/// A path as a scene has it.
fn named(root: &Path, file: &Path) -> String {
    file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace('\\', "/")
}

fn metres(number: f32) -> String {
    format!("{}", (number * 100.0).round() / 100.0)
}

fn bytes(count: u64) -> String {
    match count {
        0..1024 => format!("{count} bytes"),
        1024..1_048_576 => format!("{} KB", count / 1024),
        _ => format!("{:.1} MB", count as f64 / 1_048_576.0),
    }
}

/// Whether all words are in a path, so that `oak tree` finds `trees/old_oak.glb` as well.
fn has_words(path: &str, words: &[String]) -> bool {
    let path = path.to_lowercase();
    words.iter().all(|word| path.contains(word.as_str()))
}

/// Finds files of a game and says what each of them is.
pub(crate) fn find(root: &Path, wanted: &Wanted) -> Result<String, String> {
    let words: Vec<String> = wanted.query.as_deref().unwrap_or_default().split_whitespace().map(|word| word.to_lowercase().trim_end_matches('s').to_owned()).filter(|word| !word.is_empty()).collect();
    let files: Vec<PathBuf> = AssetsDock::scan(root).into_iter().map(|(path, _)| path).collect();
    let is_picture = |path: &Path| Category::path(path) == Some(Category::Sprites);
    let fits = |path: &&PathBuf| match (wanted.kind, Category::path(path)) {
        (Kind::Any, Some(kind)) => kind != Category::Scripts && kind != Category::Scenes,
        (Kind::Model | Kind::Clip, Some(kind)) => kind == Category::Models,
        (Kind::Texture, _) => is_picture(path),
        // The colour of a surface stands for all of its maps.
        (Kind::Material, _) => is_picture(path) && maps_of(path, &files).0.iter().any(|(field, map)| *field == "maps.base_color" && map == *path),
        (Kind::Sound, Some(kind)) => kind == Category::Audio,
        (Kind::Prefab, Some(kind)) => kind == Category::Prefabs,
        (_, None) => false,
    };
    let mut found: Vec<&PathBuf> = files.iter().filter(fits).collect();
    if wanted.kind == Kind::Clip {
        found.retain(|path| header(path).is_some_and(|header| !header.animations.is_empty() && (has_words(&named(root, path), &words) || header.animations.iter().any(|clip| has_words(clip.name.as_deref().unwrap_or_default(), &words)))));
    } else {
        found.retain(|path| has_words(&named(root, path), &words));
    }
    if found.is_empty() {
        let kinds = [("models", Category::Models), ("textures", Category::Sprites), ("sounds", Category::Audio), ("prefabs", Category::Prefabs)];
        let count = |kind| files.iter().filter(|path| Category::path(path) == Some(kind)).count();
        let has: Vec<String> = kinds.iter().map(|(name, kind)| format!("{} {name}", count(*kind))).collect();
        return Ok(format!("Nothing like that. The project has {}.", has.join(", ")));
    }
    let shown = &found[..found.len().min(wanted.limit.max(1))];
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |file| file.len());
    // The ones that are listed first are read, as far as it stays quick.
    let mut left = MOST_READ;
    let read: Vec<bool> = shown.iter().map(|path| { let size = size(path); let fits = size <= left; left = left.saturating_sub(if fits { size } else { 0 }); fits }).collect();
    let mut said: Vec<String> = Vec::with_capacity(shown.len());
    for (part, read) in shown.chunks(TOGETHER).zip(read.chunks(TOGETHER)) {
        said.extend(std::thread::scope(|scope| {
            let all: Vec<_> = part.iter().zip(read).map(|(path, read)| scope.spawn(|| about(root, path, &files, *read))).collect();
            all.into_iter().map(|one| one.join().unwrap_or_default()).collect::<Vec<_>>()
        }));
    }
    let mut lines = Lines::new(wanted.limit.max(1));
    for (path, said) in found.iter().zip(said.iter().map(Some).chain(std::iter::repeat(None))) {
        lines.push(&match said {
            Some(said) if !said.is_empty() => format!("{} {said}", named(root, path)),
            _ => named(root, path),
        });
    }
    Ok(lines.finish("Say more in query, or give a larger limit."))
}

/// What a line says behind the name of a file.
fn about(root: &Path, file: &Path, files: &[PathBuf], reads: bool) -> String {
    let size = std::fs::metadata(file).map_or(0, |file| file.len());
    match Category::path(file) {
        Some(Category::Models) => {
            let mut said = Vec::new();
            let header = header(file);
            let has_mesh = header.as_ref().is_none_or(|header| !header.meshes.is_empty());
            if has_mesh && reads {
                match ThumbnailScene::of_file(SIDE, root, &named(root, file)) {
                    Ok((shape, _)) => said.push(measures(&shape)),
                    Err(why) => said.push(format!("can't be read: {why}")),
                }
            } else {
                said.push(bytes(size));
            }
            let clips: Vec<String> = header.map(|header| header.animations.into_iter().enumerate().map(|(number, clip)| clip.name.unwrap_or_else(|| format!("clip {number}"))).collect()).unwrap_or_default();
            if !clips.is_empty() {
                let more = clips.len().saturating_sub(MOST_CLIPS);
                let more = if more > 0 { format!(" and {more} more") } else { String::new() };
                said.push(format!("clips {}{more}", clips[..clips.len().min(MOST_CLIPS)].join(", ")));
            }
            said.join(", ")
        }
        Some(Category::Sprites) => {
            let maps = maps_of(file, files).0;
            let maps: Vec<&str> = maps.iter().filter(|(_, map)| map != file).map(|(field, _)| *field).collect();
            let pixels = if reads { thumbs::load_picture(file).ok().map(|image| format!("{} by {} pixels", image.width(), image.height())) } else { None };
            let said = pixels.unwrap_or_else(|| bytes(size));
            if maps.is_empty() { said } else { format!("{said}, with {}", maps.join(", ")) }
        }
        Some(Category::Audio) => bytes(size),
        _ => String::new(),
    }
}

/// `2 by 3.1 by 2 m, 1200 triangles, its lowest point 0 m from its origin`.
fn measures(shape: &ThumbnailScene) -> String {
    let triangles = shape.triangle_count();
    let Some([low, high]) = shape.span().filter(|_| triangles > 0) else { return "no triangles".to_owned() };
    let size: Vec3 = high - low;
    let foot = if low.y.abs() < 0.02 { "stands on its origin".to_owned() } else { format!("its lowest point is at {} m", metres(low.y)) };
    format!("{} by {} by {} m, {triangles} triangles, {foot}", metres(size.x), metres(size.y), metres(size.z))
}

/// An image of a file as a PNG, and what a line says about it.
pub(crate) fn show(root: &Path, file: &Path) -> Result<(Vec<u8>, String), String> {
    let name = named(root, file);
    let files: Vec<PathBuf> = AssetsDock::scan(root).into_iter().map(|(path, _)| path).collect();
    let image = match Category::path(file) {
        Some(Category::Models) => ThumbnailScene::of_file(SIDE, root, &name)?.0.draw().ok_or_else(|| format!("{name} has nothing that can be seen."))?,
        Some(Category::Sprites) => thumbs::load_picture(file)?,
        Some(Category::Prefabs | Category::Scenes) => {
            let text = std::fs::read_to_string(file).map_err(|why| format!("{name}: {why}"))?;
            if !prefab_picture::is_3d(&text) {
                return Err(format!("{name} is in 2D. screenshot shows it in the game."));
            }
            prefab_picture::draw(root, file, &mut vec![])?.ok_or_else(|| format!("{name} has nothing that can be seen."))?
        }
        _ => return Err(format!("{name} can't be shown. Models, textures and prefabs can.")),
    };
    let image = shrink(&image, SIDE);
    let png = encode_png_rgba(image.width(), image.height(), &image.rgba()).map_err(|why| why.to_string())?;
    Ok((png, format!("{name} {}", about(root, file, &files, true)).trim_end().to_owned()))
}

/// Copies a file of this computer into the folder of the game where others of its kind are, with what belongs to it.
pub(crate) fn import(root: &Path, file: &Path) -> Result<String, String> {
    if !file.is_file() {
        return Err(format!("There is no file {}.", file.display()));
    }
    if file.starts_with(root) {
        return Err(format!("{} is in the project already.", named(root, file)));
    }
    let files: Vec<PathBuf> = AssetsDock::scan(root).into_iter().map(|(path, _)| path).collect();
    let there = incoming::bring(root, &files, file)?;
    Ok(format!("Copied it to {} {}", named(root, &there), about(root, &there, &files, true)).trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A triangle that is 2 m wide and 3 m high and stands half a metre above its origin.
    const SAIL: &str = "v 0 0.5 0\nv 2 0.5 0\nv 0 3.5 0\nf 1 2 3\n";

    fn game() -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("a folder");
        for name in ["models/boats", "textures", "sounds"] {
            std::fs::create_dir_all(folder.path().join(name)).expect("a folder in it");
        }
        std::fs::write(folder.path().join("project.hor"), "").expect("a project");
        std::fs::write(folder.path().join("models/boats/red_sail.obj"), SAIL).expect("a model");
        std::fs::write(folder.path().join("sounds/waves.ogg"), [0; 2048]).expect("a sound");
        let png = encode_png_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255]).expect("a texture");
        for name in ["planks_color.png", "planks_normal.png"] {
            std::fs::write(folder.path().join("textures").join(name), &png).expect("a texture");
        }
        folder
    }

    #[test]
    fn a_model_is_found_by_words_and_says_how_large_it_is() {
        let game = game();
        let wanted = Wanted { query: Some("sails boat".into()), ..Default::default() };
        let said = find(game.path(), &wanted).expect("found");
        assert_eq!(said.trim_end(), "models/boats/red_sail.obj 2 by 3 by 0 m, 1 triangles, its lowest point is at 0.5 m");
        let said = find(game.path(), &Wanted { query: Some("submarine".into()), ..Default::default() }).expect("an answer");
        assert_eq!(said, "Nothing like that. The project has 1 models, 2 textures, 1 sounds, 0 prefabs.");
    }

    #[test]
    fn a_material_is_its_color_with_the_other_maps() {
        let game = game();
        let said = find(game.path(), &Wanted { kind: Kind::Material, ..Default::default() }).expect("found");
        assert_eq!(said.trim_end(), "textures/planks_color.png 2 by 1 pixels, with maps.normal");
    }

    #[test]
    fn a_model_is_shown_and_one_from_elsewhere_comes_to_the_others() {
        let game = game();
        let (png, said) = show(game.path(), &game.path().join("models/boats/red_sail.obj")).expect("an image");
        assert!(png.starts_with(b"\x89PNG") && said.contains("1 triangles"), "{said}");
        let other = tempfile::tempdir().expect("a folder");
        let file = other.path().join("blue_sail.obj");
        std::fs::write(&file, SAIL).expect("a model");
        let said = import(game.path(), &file).expect("copied");
        assert!(said.starts_with("Copied it to models/boats/blue_sail.obj 2 by 3"), "{said}");
        assert!(import(game.path(), &game.path().join("sounds/waves.ogg")).expect_err("it is there").contains("already"));
        assert!(import(game.path(), &other.path().join("gone.obj")).expect_err("it isn't there").starts_with("There is no file"));
    }
}
