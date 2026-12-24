//! Puts the cooked models and pictures of a game's 3D scenes into its pack, in place of the files they were made from,
//! so that it starts without cooking anything on the player's computer.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use horizon::assets3d::CookService;
use horizon::core::threading::WorkScheduler;
use horizon::scene3d::{cook_game, finish_light};

use super::package::{Entries, is_3d_document};
use super::{Event, MOST_BYTES, reach};

/// The fields of 3D components whose files are cooked. Whatever is named anywhere else is read as it is.
const COOKED_FIELDS: [&str; 5] = ["asset", "base_color_map", "normal_map", "orm_map", "emissive_map"];
/// Files that name other files of a model.
const NAMING: [&str; 3] = [".gltf", ".obj", ".mtl"];

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether `text` names the file in some other place than a field whose files are cooked: a script that loads it,
/// a sprite, a list.
fn named_otherwise(text: &str, file: &str) -> bool {
    text.match_indices(name_of(file)).any(|(at, _)| {
        let Some(quote) = text[..at].rfind('"') else { return true };
        let before = text[..quote].trim_end();
        let Some(field) = before.strip_suffix(':') else { return true };
        !COOKED_FIELDS.iter().any(|name| {
            let rest = field.trim_end().strip_suffix(name);
            rest.is_some_and(|rest| !rest.ends_with(|c: char| c.is_alphanumeric() || c == '_'))
        })
    })
}

/// The files that nobody asks for once `replaced` are cooked: these themselves, and what only they name, such as the
/// buffers of a glTF file. Of the entries only documents and files that name others are read.
fn left_out(entries: &Entries, replaced: &BTreeSet<String>) -> BTreeSet<String> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let documents: Vec<String> =
        entries.iter().filter(|(path, _)| path.ends_with(".hor")).map(|(_, bytes)| text(bytes)).collect();
    let is_needed = |path: &str| documents.iter().any(|document| named_otherwise(document, path));
    let mut out: BTreeSet<String> =
        replaced.iter().filter(|path| entries.contains_key(*path) && !is_needed(path)).cloned().collect();
    loop {
        let naming = |gone: bool| {
            let out = &out;
            let files = entries.iter().filter(|(path, _)| NAMING.iter().any(|end| path.to_lowercase().ends_with(end)));
            files.filter(move |(path, _)| out.contains(*path) == gone).map(|(_, bytes)| text(bytes)).collect::<Vec<_>>()
        };
        let (gone, stay) = (naming(true), naming(false));
        let names = |files: &[String], path: &str| files.iter().any(|file| file.contains(name_of(path)));
        let more: Vec<String> = entries
            .keys()
            .filter(|path| !path.ends_with(".hor") && !out.contains(*path))
            .filter(|path| names(&gone, path) && !names(&stay, path) && !names(&documents, path))
            .cloned()
            .collect();
        if more.is_empty() {
            break;
        }
        out.extend(more);
    }
    out
}

/// Adds the cooked files to `entries`, which has the documents, and says which of the `assets` the pack doesn't need
/// then. So these needn't be read, and a scene may have more of them than a pack can hold. Does nothing for a game
/// without 3D scenes. What can't be cooked goes into the pack as it is. With `light` the light of the scenes with light
/// probes is finished first, which takes minutes for a large one that nobody has looked at for long.
pub(super) fn cook(
    root: &Path,
    entries: &mut Entries,
    assets: &[&str],
    light: bool,
    cancel: Option<&AtomicBool>,
    emit: &mut dyn FnMut(Event),
) -> Result<BTreeSet<String>, String> {
    let documents: Vec<String> =
        entries.iter().filter(|(path, bytes)| path.ends_with(".hor") && is_3d_document(bytes)).map(|(path, _)| path.clone()).collect();
    if documents.is_empty() {
        return Ok(BTreeSet::new());
    }
    let workers = std::thread::available_parallelism().map_or(4, |count| (count.get() / 2).clamp(2, 6));
    let mut service = CookService::new(root, WorkScheduler::new(workers));
    let mut said = Instant::now();
    let stopped = || cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed));
    let game = cook_game(&documents, &mut service, &mut |done, all| {
        if said.elapsed() > Duration::from_secs(2) {
            said = Instant::now();
            emit(Event::Log(format!("Cooking models and pictures: {done} of {all}")));
        }
        !stopped()
    });
    let mut game = game.ok_or("Cancelled")?;
    for problem in game.problems.iter().take(20) {
        emit(Event::Log(format!("Not cooked, the game gets the file itself: {problem}")));
    }
    if light {
        let mut said: Option<Instant> = None;
        let found = finish_light(&documents, service, &mut |at| {
            if said.is_none_or(|said| said.elapsed() > Duration::from_secs(5)) {
                said = Some(Instant::now());
                emit(Event::Log(format!("Light of {}, scene {} of {}: {}", at.scene, at.number + 1, at.scenes, how_far(at.share, at.left))));
            }
            !stopped()
        });
        if stopped() {
            return Err("Cancelled".into());
        }
        for (scene, why) in &found.unlit {
            emit(Event::Log(format!("The light of {scene} isn't finished, so its first players see it come: {why}")));
        }
        game.take_light(&found);
    }
    let size: u64 = game.files.values().filter_map(|file| std::fs::metadata(file).ok()).map(|file| file.len()).sum();
    if size > MOST_BYTES {
        emit(Event::Log(format!(
            "The cooked models have {}, more than a pack can hold. The game gets the models themselves and cooks them at its first start",
            reach::bytes(size)
        )));
        return Ok(BTreeSet::new());
    }
    let mut named = entries.clone();
    for path in assets {
        let names = NAMING.iter().any(|end| path.to_lowercase().ends_with(end));
        let text = if names { std::fs::read(root.join(path)).map_err(|error| format!("{path}: {error}"))? } else { Vec::new() };
        named.insert((*path).to_owned(), text);
    }
    let left = left_out(&named, &game.replaced);
    let home = left.iter().filter_map(|path| std::fs::metadata(root.join(path)).ok()).map(|file| file.len()).sum();
    for (path, file) in &game.files {
        let bytes = std::fs::read(file).map_err(|error| format!("{}: {error}", file.display()))?;
        entries.insert(path.clone(), bytes);
    }
    let (path, index) = game.index;
    entries.insert(path, index);
    emit(Event::Log(format!(
        "Cooked {} file(s) for 3D, {}. {} of models and pictures stay at home",
        game.files.len(),
        reach::bytes(size),
        reach::bytes(home)
    )));
    Ok(left)
}

/// `share` is 0 as long as the models of the scene load.
fn how_far(share: f32, left: Option<Duration>) -> String {
    let percent = format!("{:.0} %", (share * 100.0).floor());
    match left.map(|left| left.as_secs()) {
        _ if share <= 0.0 => "loading".into(),
        None => percent,
        Some(0..=59) => format!("{percent}, less than a minute left"),
        Some(60..=119) => format!("{percent}, about a minute left"),
        Some(seconds) => format!("{percent}, about {} minutes left", seconds / 60),
    }
}

/// A browser can't cook, so a model that is still a file of its own has nobody who could show it. `left` stay at home.
pub(super) fn can_run_in_a_browser(entries: &Entries, assets: &[&str], left: &BTreeSet<String>) -> Result<(), String> {
    if !entries.iter().any(|(path, bytes)| path.ends_with(".hor") && is_3d_document(bytes)) {
        return Ok(());
    }
    let is_model = |path: &str| [".glb", ".gltf", ".obj"].iter().any(|end| path.to_lowercase().ends_with(end));
    let raw: Vec<_> = assets.iter().copied().filter(|path| is_model(path) && !left.contains(*path)).collect();
    if raw.is_empty() {
        return Ok(());
    }
    Err(format!(
        "A browser can't cook models, and these are not cooked: {}. Give each of them an entity in a scene or a prefab. A script can show a model that one of these has",
        raw.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_stays_when_something_else_than_a_3d_field_names_it() {
        let scene = "NaniteMesh3D mesh { asset: \"models/room.gltf#Chair\" }\nMaterial3D m { base_color_map : \"models/wood.png\" }";
        assert!(!named_otherwise(scene, "models/room.gltf") && !named_otherwise(scene, "models/wood.png"));
        assert!(named_otherwise("mesh.asset = \"models/room.gltf#Table\";", "models/room.gltf"));
        assert!(named_otherwise("Sprite2D s { my_asset: \"models/wood.png\" }", "models/wood.png"));
        assert!(named_otherwise("sprite { asset: models.wood.png }", "models/wood.png"));
    }

    #[test]
    fn the_log_says_how_long_the_light_still_takes() {
        assert_eq!(how_far(0.0, None), "loading");
        assert_eq!(how_far(0.015, None), "1 %");
        assert_eq!(how_far(0.4, Some(Duration::from_secs(20))), "40 %, less than a minute left");
        assert_eq!(how_far(0.4, Some(Duration::from_secs(90))), "40 %, about a minute left");
        assert_eq!(how_far(0.999, Some(Duration::from_secs(185))), "99 %, about 3 minutes left");
    }

    #[test]
    fn what_only_a_cooked_model_names_is_left_out_as_well() {
        let mut entries = Entries::new();
        for (path, text) in [
            ("A.scene.hor", "scene 3d\nentity A { NaniteMesh3D m { asset: \"m/room.gltf\" }, AudioSource3D hum { audio: \"m/hum.ogg\" } }"),
            ("m/room.gltf", r#"{"buffers":[{"uri":"room.bin"}],"images":[{"uri":"both.png"}]}"#),
            ("m/other.gltf", r#"{"images":[{"uri":"both.png"}]}"#),
            ("m/room.bin", "12345"),
            ("m/both.png", "x"),
            ("m/hum.ogg", "x"),
        ] {
            entries.insert(path.into(), text.into());
        }
        let replaced = BTreeSet::from(["m/room.gltf".to_owned()]);
        assert_eq!(left_out(&entries, &replaced).iter().collect::<Vec<_>>(), ["m/room.bin", "m/room.gltf"]);
    }
}
