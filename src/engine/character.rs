//! Gives a project a player of its own: a copy of the engine's default character with its script, which one can
//! then change. Nothing that is there already is overwritten.

use std::fs;
use std::path::{Path, PathBuf};

const PREFAB: &str = include_str!("character/player.prefab.hor");
const SCRIPT: &str = include_str!("character/PlayerController.hor");
/// The body with its clips. `character/SOURCES.md` says where it comes from.
pub(crate) const FIGURE: &[u8] = include_bytes!("character/figure.glb");
/// Where the prefab looks for it.
pub(crate) const FIGURE_PLACE: &str = "models/figure.glb";
/// The clips it takes from other files, and the list beside it that says so.
pub(crate) const CLIPS: [(&str, &[u8]); 3] = [
    ("models/figure.clips.hor", include_bytes!("character/figure.clips.hor")),
    ("animations/laytoidle.glb", include_bytes!("character/animations/laytoidle.glb")),
    ("animations/burpee.glb", include_bytes!("character/animations/burpee.glb")),
];
/// The sounds of its steps with their places, made by `character/make_steps.py`.
pub(crate) const STEPS: [(&str, &[u8]); 8] = [
    ("audio/steps/step1.wav", include_bytes!("character/steps/step1.wav")),
    ("audio/steps/step2.wav", include_bytes!("character/steps/step2.wav")),
    ("audio/steps/grass1.wav", include_bytes!("character/steps/grass1.wav")),
    ("audio/steps/grass2.wav", include_bytes!("character/steps/grass2.wav")),
    ("audio/steps/gravel1.wav", include_bytes!("character/steps/gravel1.wav")),
    ("audio/steps/gravel2.wav", include_bytes!("character/steps/gravel2.wav")),
    ("audio/steps/wood1.wav", include_bytes!("character/steps/wood1.wav")),
    ("audio/steps/wood2.wav", include_bytes!("character/steps/wood2.wav")),
];
/// What the script asks a project for.
const NEEDS: [(&str, &[&str]); 3] = [
    ("layers", &["world", "actors", "camera_blockers"]),
    ("tags", &["player"]),
    ("actions", &["move_x", "move_y", "look_x", "look_y", "sprint", "jump", "crouch", "toggle_view"]),
];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Character {
    pub prefab: PathBuf,
    pub script: PathBuf,
}

/// The value behind `name:` in a project file, as a place in the text.
fn value_at(text: &str, name: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find(name).map(|at| at + from) {
        let free = !text[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        let rest = &text[at + name.len()..];
        if free && rest.trim_start().starts_with(':') {
            return Some(at + name.len() + rest.find(':')? + 1);
        }
        from = at + name.len();
    }
    None
}

fn namespace(project: &str) -> &str {
    let word = value_at(project, "namespace").map_or("", |at| project[at..].trim_start());
    let end = word.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).unwrap_or(word.len());
    if end == 0 { "Game" } else { &word[..end] }
}

/// The project file with every name in it that the character needs. The rest stays as it is.
fn completed(project: &str) -> Option<String> {
    let mut text = project.to_owned();
    for (list, names) in NEEDS {
        if let Some(at) = value_at(&text, list) {
            let open = at + text[at..].find('[')? + 1;
            let close = open + text[open..].find(']')?;
            let there: Vec<_> = text[open..close].split(',').map(|name| name.trim().trim_matches('"')).collect();
            // Blocks stand on the first layer, whatever a project calls it.
            let has_first = list == "layers" && !there[0].is_empty();
            let wanted = names.iter().copied().skip(usize::from(has_first));
            let missing: Vec<_> = wanted.filter(|name| !there.contains(name)).collect();
            if missing.is_empty() {
                continue;
            }
            let end = open + text[open..close].trim_end().trim_end_matches(',').len();
            let empty = text[open..end].trim().is_empty();
            text.replace_range(end..close, &format!("{}{}", if empty { "" } else { ", " }, missing.join(", ")));
        } else {
            let end = text.rfind('}')?;
            let end = text[..end].trim_end().len();
            let comma = if text[..end].ends_with([',', '{']) { "" } else { "," };
            text.insert_str(end, &format!("{comma}\n    {list}: [{}],", names.join(", ")));
        }
    }
    Some(text)
}

/// The prefab and the script of a character, for a project whose blocks stand on the layer `solid`.
pub(crate) fn texts(namespace: &str, prefab: &str, script: &str, entity: &str, solid: &str) -> (String, String) {
    let fill = |text: &str| {
        text.replace("{{namespace}}", namespace)
            .replace("{{prefab}}", prefab)
            .replace("{{solid}}", solid)
            .replace("{{script}}", script)
            .replace("{{entity}}", entity)
    };
    (fill(PREFAB), fill(SCRIPT))
}

/// Copies the character into the project in `root`.
pub(super) fn duplicate(root: &Path) -> Result<Character, String> {
    let manifest = root.join("project.hor");
    let project = fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let project_after = completed(&project).ok_or("project.hor could not be read")?;
    let layers = value_at(&project_after, "layers").map_or("", |at| project_after[at..].trim_start());
    let first = layers.trim_start_matches('[').split([',', ']']).next().unwrap_or_default();
    let solid = first.trim().trim_matches('"').to_owned();
    let names = |number: u32| match number {
        1 => ("player".to_owned(), "PlayerController".to_owned(), "Player".to_owned()),
        _ => (format!("player_{number}"), format!("PlayerController{number}"), format!("Player{number}")),
    };
    let (prefab_name, script_name, entity) = (1..1000)
        .map(names)
        .find(|(prefab, script, _)| {
            !root.join(format!("prefabs/{prefab}.prefab.hor")).exists()
                && !root.join(format!("scripts/{script}.hor")).exists()
        })
        .ok_or("There are too many players")?;
    let (prefab, script) = texts(namespace(&project), &prefab_name, &script_name, &entity, &solid);
    let made = Character {
        prefab: root.join(format!("prefabs/{prefab_name}.prefab.hor")),
        script: root.join(format!("scripts/{script_name}.hor")),
    };
    let write = |path: &Path, text: &[u8]| {
        path.parent().map_or(Ok(()), fs::create_dir_all).map_err(|e| e.to_string())?;
        fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    };
    // Several players can share them, and one that somebody changed stays theirs.
    for (place, file) in std::iter::once((FIGURE_PLACE, FIGURE)).chain(STEPS) {
        let place = root.join(place);
        if !place.exists() {
            write(&place, file)?;
        }
    }
    // The list is for this figure, and not for one of somebody's own that has its name.
    if fs::read(root.join(FIGURE_PLACE)).is_ok_and(|figure| figure == FIGURE) {
        for (place, file) in CLIPS {
            let place = root.join(place);
            if !place.exists() {
                write(&place, file)?;
            }
        }
    }
    write(&made.prefab, prefab.as_bytes())?;
    write(&made.script, script.as_bytes())?;
    if project_after != project {
        write(&manifest, project_after.as_bytes())?;
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_gets_new_names() {
        let root = std::env::temp_dir().join(format!("hex-character-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let project = "project {\n    name: \"Mine\",\n    namespace: Mine.Game,\n    layers: [world, props],\n}\n";
        fs::write(root.join("project.hor"), project).unwrap();
        let first = duplicate(&root).unwrap();
        let text = fs::read_to_string(&first.script).unwrap();
        assert!(text.contains("namespace Mine.Game;") && text.contains("behaviour PlayerController("));
        assert!(text.contains("for prefabs.player {") && !text.contains("{{"));
        let copied = fs::read_to_string(&first.prefab).unwrap();
        for name in NEEDS.iter().flat_map(|(_, names)| names.iter()) {
            let quoted = format!("\"{name}\"");
            assert!(!text.contains(&format!("({quoted}")) && !copied.contains(&quoted), "HIDL refuses {quoted}, a known name, in quotes");
        }
        let after = fs::read_to_string(root.join("project.hor")).unwrap();
        assert!(after.contains("layers: [world, props, actors, camera_blockers]"), "{after}");
        assert!(after.contains("tags: [player]") && after.contains("toggle_view]"), "{after}");

        assert!(copied.contains(FIGURE_PLACE) && fs::read(root.join(FIGURE_PLACE)).unwrap() == FIGURE);
        for (place, file) in STEPS {
            assert!(copied.contains(&format!("audio: \"{place}\"")) && fs::read(root.join(place)).unwrap() == file, "{place}");
        }
        for (place, file) in CLIPS {
            assert!(fs::read(root.join(place)).unwrap() == file, "{place}");
            fs::remove_file(root.join(place)).unwrap();
        }
        fs::write(root.join(FIGURE_PLACE), "my own").unwrap();
        fs::write(&first.script, "mine now").unwrap();
        let second = duplicate(&root).unwrap();
        assert!(second.prefab.ends_with("player_2.prefab.hor"));
        assert!(second.script.ends_with("PlayerController2.hor"));
        assert_eq!(fs::read_to_string(&first.script).unwrap(), "mine now");
        assert_eq!(fs::read_to_string(root.join(FIGURE_PLACE)).unwrap(), "my own");
        assert!(CLIPS.iter().all(|(place, _)| !root.join(place).exists()), "another figure doesn't get the clips of this one");
        assert_eq!(fs::read_to_string(root.join("project.hor")).unwrap(), after);
        let prefab = super::super::document::Document::load(&second.prefab).unwrap();
        assert!(prefab.is_3d() && prefab.entities[0].name == "Player2");
        assert!(prefab.entities[0].component("PlayerController2").is_some());
        // Ordinary blocks stand on the first layer, and they stop the camera as well.
        let mut scene = super::super::world3d::DocumentWorld3D::new(&root);
        scene.read(&prefab);
        let arms: Vec<_> = scene.world.query::<horizon::components3d::SpringArm3D>().map(|(_, arm)| arm.layer).collect();
        assert_eq!(arms, [0b1001], "{:?}", scene.problems);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_figure_has_every_clip_the_script_plays() {
        use horizon::assets3d::{AssetPath, CookService, CookState, MeshSource};
        let root = std::env::temp_dir().join(format!("hex-character-figure-{}", std::process::id()));
        for (place, file) in CLIPS.into_iter().chain([(FIGURE_PLACE, FIGURE)]) {
            fs::create_dir_all(root.join(place).parent().unwrap()).unwrap();
            fs::write(root.join(place), file).unwrap();
        }
        let mut library = CookService::new(&root, horizon::core::threading::WorkScheduler::new(2));
        let ticket = library.request(MeshSource::File(AssetPath::new(FIGURE_PLACE)), Default::default());
        let started = std::time::Instant::now();
        let cooked = loop {
            match library.state(ticket) {
                Some(CookState::Ready(cooked)) => break cooked,
                Some(CookState::Failed(why)) => panic!("{why}"),
                _ => assert!(started.elapsed().as_secs() < 180, "it never came"),
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let rig = cooked.mesh.rig().expect("it has bones");
        let has: Vec<&str> = rig.clips.iter().map(|clip| &*clip.name).collect();
        // The words of the script that name a clip are its only text, beside the one that says there is no second clip.
        let words: std::collections::BTreeSet<&str> = SCRIPT.split('"').skip(1).step_by(2).filter(|word| !word.is_empty()).collect();
        assert!(words.len() == 8 && words.iter().all(|word| has.contains(word)), "{words:?} {has:?}");
        for name in ["up_from_back", "up_from_front"] {
            assert!(PREFAB.contains(&format!("{name}: \"{name}\"")) && has.contains(&name), "{name} {has:?}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_camera_is_stopped_by_the_first_layer_whatever_its_name() {
        for (layers, after) in [
            ("layers: [ground, actors, pickups]", "layers: [ground, actors, pickups, camera_blockers]"),
            ("layers: []", "layers: [world, actors, camera_blockers]"),
            ("version: 1.0.0", "layers: [world, actors, camera_blockers]"),
        ] {
            let root = std::env::temp_dir().join(format!("hex-character-layers-{}", std::process::id()));
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("project.hor"), format!("project {{\n    name: \"Mine\",\n    {layers},\n}}\n")).unwrap();
            let made = duplicate(&root).unwrap();
            let project = fs::read_to_string(root.join("project.hor")).unwrap();
            assert!(project.contains(after), "{project}");
            let script = fs::read_to_string(&made.script).unwrap();
            let first = if layers.contains("ground") { "ground" } else { "world" };
            assert!(script.contains(&format!("this.crouch_height, {first});")), "the ceiling is made of blocks too");
            let prefab = super::super::document::Document::load(&made.prefab).unwrap();
            let mut scene = super::super::world3d::DocumentWorld3D::new(&root);
            scene.read(&prefab);
            let arms: Vec<_> = scene.world.query::<horizon::components3d::SpringArm3D>().map(|(_, arm)| arm.layer).collect();
            assert!(arms.len() == 1 && arms[0] & 1 == 1 && arms[0].count_ones() == 2, "{arms:?} {:?}", scene.problems);
            fs::remove_dir_all(&root).unwrap();
        }
    }
}
