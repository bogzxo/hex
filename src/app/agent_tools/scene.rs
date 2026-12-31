//! `scene_read`, `scene_measure` and `scene_edit`: a scene as a tree of names, its ground and sizes, and changes by the names.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use horizon_agent::answer::Lines;
use horizon_agent::{Answer, Cancel, NewText, Project as _, code};
use serde::Deserialize;
use serde_json::Value;

use super::desk::Desk;
use crate::engine::{CHANGED_MEANWHILE, LANDSCAPE_PAINTING};
use crate::engine::ruining::AppliedRuin;
use crate::engine::asked::{Ask, Assets, Lent, Scene, Shaping, Step, Wanted, find_assets, import_asset, scenes, shape, show_asset};

/// The most steps of one call that are repeated in its answer.
const MOST_DONE: usize = 40;
/// How many other scenes are named.
const MOST_SCENES: usize = 8;
const PAINT_WAIT: Duration = Duration::from_secs(10);

fn wait_for_brush(until: &mut Option<Instant>, cancel: &Cancel) -> Result<(), String> {
    if cancel.is_stopped() {
        return Err("Stopped. Nothing was changed.".into());
    }
    let left = until.get_or_insert_with(|| Instant::now() + PAINT_WAIT).saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(LANDSCAPE_PAINTING.into());
    }
    std::thread::sleep(left.min(Duration::from_millis(25)));
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Read {
    scene: Option<String>,
    entity: Option<String>,
    find: Option<String>,
    depth: usize,
    running: bool,
    limit: usize,
}

impl Default for Read {
    fn default() -> Self {
        Self { scene: None, entity: None, find: None, depth: 2, running: false, limit: 80 }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    scene: Option<String>,
    steps: Vec<Step>,
}

fn is_scene(path: &Path) -> bool {
    let name = path.to_string_lossy();
    name.ends_with(".scene.hor") || name.ends_with(".prefab.hor")
}

impl Desk {
    /// The folder of the game that a file belongs to, or the first one that is open.
    pub(super) fn game(&self, path: Option<&Path>) -> PathBuf {
        let folders = self.folders();
        let is_game = |folder: &&Path| folder.join("project.hor").is_file();
        let above = path.into_iter().flat_map(Path::ancestors).skip(1).take_while(|folder| folders.contain(folder)).find(is_game);
        above.or_else(|| folders.all().iter().map(PathBuf::as_path).find(is_game)).unwrap_or(folders.main()).to_path_buf()
    }

    /// The scene or prefab currently open in a workspace folder.
    pub(super) fn open_scene(&self) -> Result<Option<PathBuf>, String> {
        let folders = self.folders();
        let path = self.host.in_window(|hex| hex.engine_open_document())?;
        Ok(path.map(|path| horizon_agent::place::real(&path).unwrap_or(path)).filter(|path| folders.contain(path)))
    }

    /// The file of a scene or prefab by its path or its name, or the one in front of the person, or the first of the game.
    pub(super) fn scene_path(&self, name: Option<&str>) -> Result<PathBuf, String> {
        let folders = self.folders();
        let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
            let open = self.open_scene()?;
            let root = self.game(None);
            return open.or_else(|| scenes(&root).into_iter().next()).ok_or_else(|| self.no_scene(&root));
        };
        if let Ok(path) = folders.resolve(name)
            && path.is_file()
        {
            return if is_scene(&path) { Ok(path) } else { Err(format!("{} is no scene and no prefab.", folders.show(&path))) };
        }
        let wanted = name.trim_start_matches("prefabs.").trim_start_matches("scenes.").to_lowercase();
        let all: Vec<PathBuf> = horizon_agent::files::below(&self.game(None)).into_iter().filter(|path| is_scene(path)).collect();
        let stem = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().to_lowercase().trim_end_matches(".scene.hor").trim_end_matches(".prefab.hor").to_owned();
        let found: Vec<&PathBuf> = all.iter().filter(|path| stem(path) == wanted).collect();
        match found.as_slice() {
            [one] => Ok((*one).clone()),
            [] => {
                let names: Vec<String> = all.iter().take(MOST_SCENES * 2).map(|path| folders.show(path)).collect();
                Err(format!("There is no scene or prefab {name}. {}", if names.is_empty() { "The project has none.".to_owned() } else { format!("There are {}.", names.join(", ")) }))
            }
            several => Err(format!("{name} is there {} times: {}.", several.len(), several.iter().map(|path| folders.show(path)).collect::<Vec<_>>().join(", "))),
        }
    }

    /// Why there is no scene. A program for a terminal, a server and a library never have one, and are looked into another way.
    fn no_scene(&self, root: &Path) -> String {
        match self.script_with_main(root) {
            Some(script) => format!(
                "This project has no scene. It is a program that begins in {}: debug with start runs it, types input into it, says what it writes and shows its values, and run_tests plays its tests.",
                self.folders().show(&script)
            ),
            None => "There is no scene in this project. edit_file makes one, a file that ends in .scene.hor and begins with scene 2d or scene 3d. The tests of a library go with run_tests.".to_owned(),
        }
    }

    /// Answers `scene_read`.
    pub(super) fn scene_read(&self, asked: Value) -> Result<String, String> {
        let asked: Read = code::arguments(asked)?;
        if asked.running {
            return self.read_running(asked.entity.as_deref(), asked.find.as_deref(), asked.depth, asked.limit);
        }
        let path = self.scene_path(asked.scene.as_deref())?;
        let game = self.game(Some(&path));
        let scene = Scene::read(&game, &path, &self.text(&path)?)?;
        let folders = self.folders();
        let at = format!("{}\n", folders.show(&path));
        if let Some(words) = asked.find.as_deref().map(str::trim).filter(|words| !words.is_empty()) {
            return Ok(at + &scene.find(words, asked.limit));
        }
        if let Some(entity) = asked.entity.as_deref().filter(|entity| !entity.trim().is_empty()) {
            return Ok(at + &scene.entity(entity, asked.depth.max(1), asked.limit)?);
        }
        let mut said = at + &scene.tree(None, asked.depth, asked.limit)?;
        // Whoever didn't say which one hears of the others once.
        if asked.scene.is_none() {
            let others: Vec<String> = scenes(&game).iter().filter(|other| **other != path).map(|other| folders.show(other)).collect();
            if !others.is_empty() {
                let more = others.len().saturating_sub(MOST_SCENES);
                let more = if more > 0 { format!(" and {more} more") } else { String::new() };
                said.push_str(&format!("\nOther scenes: {}{more}.", others[..others.len().min(MOST_SCENES)].join(", ")));
            }
        }
        Ok(said)
    }

    /// Answers `scene_measure`.
    pub(super) fn scene_measure(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Ask = code::arguments(asked)?;
        let path = self.scene_path(asked.scene.as_deref())?;
        self.host.measuring.ask(&self.game(Some(&path)), &path, self.text(&path)?, asked, cancel)
    }

    /// Answers `terrain`. The scene is changed outside of the window with everything that is open of it, and goes back as one step.
    pub(super) fn terrain(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Shaping = code::arguments(asked)?;
        let path = self.scene_path(asked.scene.as_deref())?;
        let folders = self.folders();
        folders.resolve_to_write(&path.to_string_lossy())?;
        let game = self.game(Some(&path));
        let shown = folders.show(&path);
        let mut again = true;
        let mut paint_wait = None;
        loop {
            if cancel.is_stopped() {
                return Err("Stopped. Nothing was changed.".into());
            }
            let at = path.clone();
            let paints = asked.paints();
            let lent = match self.host.in_window(move |hex| hex.engine_lend(&at, paints))? {
                Ok(lent) => lent,
                Err(why) if why == LANDSCAPE_PAINTING => {
                    wait_for_brush(&mut paint_wait, cancel)?;
                    continue;
                }
                Err(why) => return Err(why),
            };
            let mut lent = lent.map_or_else(|| Lent::from_file(&path), Ok)?;
            if lent.is_saved() && self.text(&path)? != lent.text() {
                return Err(format!("{shown} has changes in its tab that aren't saved. Terrain is changed in the Engine workspace, so save the tab first."));
            }
            let is_saved = lent.is_saved();
            let request = self.host.request_of(self.chat);
            lent.works_for(Some(request));
            let said = match shape(&game, &mut lent, &asked, &|| !cancel.is_stopped()) {
                Ok(said) => said,
                Err(why) if why == LANDSCAPE_PAINTING => {
                    wait_for_brush(&mut paint_wait, cancel)?;
                    continue;
                }
                Err(why) => return Err(why),
            };
            if cancel.is_stopped() {
                return Err("Stopped. Nothing was changed.".to_owned());
            }
            let whole = if lent.has_landscape_stroke() {
                "this stroke"
            } else if self.chat.is_some() {
                "all changes of this request"
            } else {
                "this"
            };
            let cancel_on_return: Cancel = cancel.clone();
            match self.host.in_window(move |hex| {
                if cancel_on_return.is_stopped() {
                    return Err("Stopped. Nothing was changed.".into());
                }
                hex.engine_take_lent(lent)
            })? {
                Ok(save) => {
                    if let Some(save) = save {
                        loop {
                            match save.recv_timeout(Duration::from_millis(100)) {
                                Ok(answer) => {
                                    answer.map_err(|why| format!("{shown}: It was painted, but saving failed. {why}"))?;
                                    break;
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                    if cancel.is_stopped() {
                                        return Ok(format!("{shown}: {said} Saving is still in progress."));
                                    }
                                    self.host.in_window(|hex| hex.engine_saves_tick())?;
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                    return Err(format!("{shown}: It was painted, but the save did not finish."));
                                }
                            }
                        }
                    }
                    let rest = if is_saved { "" } else { " The scene had unsaved changes, so this isn't saved either." };
                    return Ok(format!("{shown}: {said} One Undo in the Engine workspace takes back {whole}.{rest}"));
                }
                // The person did something in the same second.
                Err(why) if again && why == CHANGED_MEANWHILE => again = false,
                Err(why) if why == LANDSCAPE_PAINTING => wait_for_brush(&mut paint_wait, cancel)?,
                Err(why) => return Err(format!("{shown}: {why}")),
            }
        }
    }

    /// Answers `assets`.
    pub(super) fn assets(&self, asked: Value) -> Answer {
        let answer = || -> Result<Answer, String> {
            let wanted: Wanted = code::arguments(asked)?;
            let game = self.game(None);
            if wanted.what == Assets::Find {
                return Ok(Answer::text(find_assets(&game, &wanted)?));
            }
            let path = wanted.path.as_deref().or(wanted.query.as_deref()).ok_or("Which file? Give path.")?;
            if wanted.what == Assets::Import {
                return Ok(Answer::text(import_asset(&game, Path::new(path))?));
            }
            let folders = self.folders();
            // Scenes name their files from the folder of the game on.
            let file = folders.resolve(path).ok().filter(|file| file.is_file()).map_or_else(|| folders.resolve(&game.join(path).to_string_lossy()), Ok)?;
            let (png, said) = show_asset(&self.game(Some(&file)), &file)?;
            Ok(Answer::text(said).with_image("image/png", &png))
        };
        answer().unwrap_or_else(Answer::error)
    }

    /// Answers `scene_edit`.
    pub(super) fn scene_edit(&self, asked: Value, cancel: &Cancel) -> Result<String, String> {
        let asked: Edit = code::arguments(asked)?;
        if asked.steps.is_empty() {
            return Err("There are no steps. Nothing was changed.".to_owned());
        }
        let path = self.scene_path(asked.scene.as_deref())?;
        let folders = self.folders();
        folders.resolve_to_write(&path.to_string_lossy())?;
        let game = self.game(Some(&path));
        let before = self.text(&path)?;
        let mut scene = Scene::read(&game, &path, &before)?;
        let mut edited = scene.change(&asked.steps)?;
        if !edited.on_ground.is_empty() {
            let lifts = self.host.measuring.set_down(&game, &path, scene.text().to_owned(), edited.on_ground, edited.placed, cancel);
            let lifts = lifts.map_err(|why| format!("{why} Nothing was changed."))?;
            scene.lift(&lifts)?;
            let heights: Vec<String> = lifts.iter().filter_map(|(name, _)| Some(format!("{name} at {}", scene.position(name).ok()?))).collect();
            edited.done.push(format!("on the ground: {}", heights.join(", ")));
        }
        if !edited.scattered.is_empty() {
            let placed = self.host.measuring.scatter(&game, &path, scene.text().to_owned(), edited.scattered, cancel);
            let (text, said) = placed.map_err(|why| format!("{why} Nothing was changed."))?;
            scene = Scene::read(&game, &path, &text)?;
            edited.done.extend(said);
        }
        let mut cut_files = vec![];
        if !edited.cut.is_empty() {
            let cooked = self.host.measuring.cut_regions(&game, &path, scene.text().to_owned(), edited.cut, cancel);
            let (text, said, files) = cooked.map_err(|why| format!("{why} The scene wasn't changed."))?;
            scene = Scene::read(&game, &path, &text)?;
            edited.done.extend(said);
            cut_files = files;
        }
        let mut ruin_files = vec![];
        if !edited.ruin.is_empty() {
            let cooked = self.host.measuring.ruin_entities(&game, &path, scene.text().to_owned(), edited.ruin, cancel);
            let (text, said, files) = cooked.map_err(|why| format!("{why} The scene wasn't changed."))?;
            scene = Scene::read(&game, &path, &text)?;
            edited.done.extend(said);
            ruin_files = files;
        }
        let mut broken_files = vec![];
        if !edited.broken.is_empty() {
            let broken = self.host.measuring.break_things(&game, &path, scene.text().to_owned(), edited.broken, cancel);
            let (text, said, files) = broken.map_err(|why| format!("{why} The scene wasn't changed."))?;
            scene = Scene::read(&game, &path, &text)?;
            edited.done.extend(said);
            broken_files = files;
        }
        for things in edited.dropped {
            let dropped = self.host.measuring.drop_things(&game, &path, scene.text().to_owned(), things, cancel);
            let (text, said) = dropped.map_err(|why| format!("{why} Nothing was changed."))?;
            scene = Scene::read(&game, &path, &text)?;
            edited.done.extend(said);
        }
        let mut lines = Lines::new(MOST_DONE);
        lines.note(&format!("Changed {}:", folders.show(&path)));
        for done in &edited.done {
            lines.push(done);
        }
        let said = lines.finish("scene_read shows them.");
        if scene.text() == before {
            return Ok(format!("{said}\nIt was like that already."));
        }
        let mut baked: Vec<PathBuf> = cut_files.iter().filter_map(|file| file.path().map(Path::to_path_buf)).collect();
        baked.extend(ruin_files.iter().flat_map(AppliedRuin::paths));
        let mut created = edited.written;
        created.extend(baked.iter().cloned());
        created.extend(broken_files);
        if !created.is_empty() {
            let _ = self.host.in_window(move |hex| hex.agent_files_created(created));
        }
        let code = self.host.code_of(self.chat).ok_or("Hex was closed.")?;
        let answer = match code.write(NewText { path, before: Some(before), text: scene.text().to_owned() }, said, cancel) {
            Ok(answer) => answer,
            Err(why) => {
                drop((cut_files, ruin_files));
                if !baked.is_empty() {
                    let _ = self.host.in_window(move |hex| hex.agent_files_deleted(baked));
                }
                return Err(why);
            }
        };
        for file in cut_files {
            file.keep();
        }
        for file in ruin_files {
            file.keep();
        }
        Ok(answer)
    }
}
