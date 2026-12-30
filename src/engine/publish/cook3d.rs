//! Puts the cooked models and pictures of a game's 3D scenes into its pack, in place of the files they were made from,
//! so that it starts without cooking anything on the player's computer.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use horizon::assets3d::CookService;
use horizon::core::threading::WorkScheduler;
use horizon::scene3d::{cook_game, finish_light};

use super::package::{Entries, Files, is_3d_document};
use super::reach::{self, Plan};
use super::Event;

/// What a pack doesn't need once the game is cooked.
#[derive(Default)]
pub(super) struct Cooked {
    /// The models and pictures that have cooked files.
    pub replaced: BTreeSet<String>,
    /// The files that nobody reads any more.
    pub home: BTreeSet<String>,
}

/// Adds the cooked files to `files`, and their list to `entries`, which has the documents of the `plan`.
/// Does nothing for a game without 3D scenes. What can't be cooked goes into the pack as it is. With `light` the light
/// of the scenes with light probes is finished first, which takes minutes for a large one that nobody has looked at for
/// long.
pub(super) fn cook(
    root: &Path,
    entries: &mut Entries,
    files: &mut Files,
    plan: &Plan,
    light: bool,
    cancel: Option<&AtomicBool>,
    emit: &mut dyn FnMut(Event),
) -> Result<Cooked, String> {
    let mut documents: Vec<String> =
        entries.iter().filter(|(path, bytes)| path.ends_with(".hor") && is_3d_document(bytes)).map(|(path, _)| path.clone()).collect();
    if documents.is_empty() {
        return Ok(Cooked::default());
    }
    // Their tables of colors come along, the textures of materials, and the models of clothes.
    let is_named = |path: &&String| horizon::hidl::documents::PresetKind::of(path).is_some() || path.ends_with(".garment.hor");
    documents.extend(entries.keys().filter(is_named).cloned());
    let workers = std::thread::available_parallelism().map_or(4, |count| (count.get() / 2).clamp(2, 6));
    let mut service = CookService::new(root, WorkScheduler::new(workers));
    let mut said = Instant::now();
    let stopped = || cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed));
    let game = cook_game(&documents, &mut service, &mut |done, all| {
        if said.elapsed() > Duration::from_secs(2) {
            said = Instant::now();
            emit(Event::Log(format!("Cooking models and textures: {done} of {all}")));
        }
        !stopped()
    });
    let mut game = game.ok_or("Canceled")?;
    for problem in game.problems.iter().take(20) {
        emit(Event::Log(format!("Not cooked, the source file is included instead: {problem}")));
    }
    if light {
        let mut said: Option<Instant> = None;
        let found = finish_light(&documents, service, &mut |at| {
            if said.is_none_or(|said| said.elapsed() > Duration::from_secs(5)) {
                said = Some(Instant::now());
                emit(Event::Log(format!("Baking lighting of {}, scene {} of {}: {}", at.scene, at.number + 1, at.scenes, how_far(at.share, at.left))));
            }
            !stopped()
        });
        if stopped() {
            return Err("Canceled".into());
        }
        for (scene, why) in &found.unlit {
            emit(Event::Log(format!("Lighting of {scene} isn't baked and converges at run time after the first launch: {why}")));
        }
        game.take_light(&found);
    }
    let size: u64 = game.files.values().filter_map(|file| std::fs::metadata(file).ok()).map(|file| file.len()).sum();
    let home = plan.at_home(&game.replaced);
    let saved = home.iter().filter_map(|path| std::fs::metadata(root.join(path)).ok()).map(|file| file.len()).sum();
    let (path, index) = game.index;
    entries.insert(path, index);
    emit(Event::Log(format!(
        "Cooked {} 3D file(s), {}. {} of source models and textures excluded.",
        game.files.len(),
        reach::bytes(size),
        reach::bytes(saved)
    )));
    files.extend(game.files);
    Ok(Cooked { replaced: game.replaced, home })
}

/// `share` is 0 as long as the models of the scene load.
fn how_far(share: f32, left: Option<Duration>) -> String {
    let percent = format!("{:.0} %", (share * 100.0).floor());
    match left.map(|left| left.as_secs()) {
        _ if share <= 0.0 => "loading".into(),
        None => percent,
        Some(0..=59) => format!("{percent}, less than 1 min left"),
        Some(60..=119) => format!("{percent}, about 1 min left"),
        Some(seconds) => format!("{percent}, about {} min left", seconds / 60),
    }
}

/// A browser can't cook, so nobody could show a model there that isn't cooked. What a script names itself may be another
/// part of one that is.
pub(super) fn can_run_in_a_browser(entries: &Entries, assets: &[&str], plan: &Plan, cooked: &Cooked) -> Result<(), String> {
    if !entries.iter().any(|(path, bytes)| path.ends_with(".hor") && is_3d_document(bytes)) {
        return Ok(());
    }
    let is_model = |path: &str| [".glb", ".gltf", ".obj"].iter().any(|end| path.to_lowercase().ends_with(end));
    let is_cooked = |path: &str| cooked.replaced.contains(path) && !plan.is_read(path);
    let raw: Vec<_> = assets.iter().copied().filter(|path| is_model(path) && !is_cooked(path)).collect();
    if raw.is_empty() {
        return Ok(());
    }
    Err(format!(
        "These models aren't cooked, and web builds can't cook at run time: {}. Reference each one from an entity in a scene or prefab",
        raw.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_says_how_long_the_light_still_takes() {
        assert_eq!(how_far(0.0, None), "loading");
        assert_eq!(how_far(0.015, None), "1 %");
        assert_eq!(how_far(0.4, Some(Duration::from_secs(20))), "40 %, less than 1 min left");
        assert_eq!(how_far(0.4, Some(Duration::from_secs(90))), "40 %, about 1 min left");
        assert_eq!(how_far(0.999, Some(Duration::from_secs(185))), "99 %, about 3 min left");
    }
}
