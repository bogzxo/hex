//! Gives a project a player of its own: a copy of the engine's default character with its script, which one can
//! then change. Nothing that is there already is overwritten.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use hidl_syntax::{ParseOptions, Token, TokenKind, lex};

use crate::hidl_project::model::{project_field, set_project_field};

mod model;
pub(super) mod woman;

const PREFAB: &str = include_str!("character/player.prefab.hor");
const SCRIPT: &str = include_str!("character/PlayerController.hor");
/// The body with its clips. `character/SOURCES.md` says where it comes from.
pub(crate) const FIGURE: &[u8] = include_bytes!("character/figure.glb");
/// The body without its pictures and with a sixth of its triangles, for tests that need its bones and clips. In a build without
/// optimisation decoding the pictures and cooking all the triangles takes longer than all the rest.
#[cfg(test)]
pub(crate) fn plain_figure() -> Vec<u8> {
    use serde_json::{Value, json};
    const KEPT: usize = 6;
    let end = 20 + u32::from_le_bytes(FIGURE[12..16].try_into().unwrap()) as usize;
    let mut text: Value = serde_json::from_slice(&FIGURE[20..end]).unwrap();
    let mut rest = FIGURE[end..].to_vec();
    let parts = text.as_object_mut().unwrap();
    // Every sixth triangle of each part moves to the front of its indices.
    let of = |value: &Value, name: &str| value[name].as_u64().unwrap_or(0) as usize;
    let drawn = parts["meshes"].as_array().unwrap().iter().flat_map(|mesh| mesh["primitives"].as_array().unwrap());
    let lists: HashSet<usize> = drawn.map(|part| of(part, "indices")).collect();
    for list in lists {
        let accessor = &parts["accessors"][list];
        let long = 3 * if of(accessor, "componentType") == 5125 { 4 } else { 2 };
        let from = 8 + of(accessor, "byteOffset") + of(&parts["bufferViews"][of(accessor, "bufferView")], "byteOffset");
        let kept = (of(accessor, "count") / 3).div_ceil(KEPT);
        for at in 0..kept {
            let triangle = from + at * KEPT * long;
            rest.copy_within(triangle..triangle + long, from + at * long);
        }
        parts["accessors"][list]["count"] = json!(kept * 3);
    }
    for part in ["images", "textures", "samplers"] {
        parts.remove(part);
    }
    for material in parts["materials"].as_array_mut().unwrap() {
        *material = json!({ "name": material["name"].take() });
    }
    let mut text = text.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let lengths = [20 + text.len() + rest.len(), text.len()].map(|length| (length as u32).to_le_bytes());
    [&FIGURE[..8], &lengths[0], &lengths[1], &FIGURE[16..20], &text, &rest].concat()
}
/// Where the prefab looks for it.
pub(crate) const FIGURE_PLACE: &str = "models/figure.glb";
/// What goes with it: the strands of its hair, the license, which has to be wherever the figure is, the clips it takes from other files, and the list
/// beside it that says so.
pub(crate) const BESIDE: [(&str, &[u8]); 8] = [
    ("models/figure.groom", include_bytes!("character/figure.groom")),
    ("models/figure.license.txt", include_bytes!("character/figure.license.txt")),
    ("models/figure.clips.hor", include_bytes!("character/figure.clips.hor")),
    ("animations/laytoidle.glb", include_bytes!("character/animations/laytoidle.glb")),
    ("animations/burpee.glb", include_bytes!("character/animations/burpee.glb")),
    ("animations/strafe_right.glb", include_bytes!("character/animations/strafe_right.glb")),
    ("animations/strafe_left.glb", include_bytes!("character/animations/strafe_left.glb")),
    ("animations/walk_backwards.glb", include_bytes!("character/animations/walk_backwards.glb")),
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
/// What the script asks a project for. The actions it reads are the engine's own, and those need no line in a project.
const NEEDS: [(&str, &[&str]); 2] = [("layers", &["world", "actors", "camera_blockers"]), ("tags", &["player"])];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Character {
    pub prefab: PathBuf,
    pub script: PathBuf,
}

/// The words of a text without its blanks and comments.
fn words(text: &str) -> impl Iterator<Item = (Token, &str)> {
    let tokens = lex(text, ParseOptions::default()).tokens.into_iter();
    let tokens = tokens.filter(|token| !token.kind.is_trivia() && token.kind != TokenKind::Eof);
    tokens.filter_map(move |token| token.span.text(text).map(|word| (token, word)))
}

/// The names in a list such as `[world, actors]`, and where the next one goes. `None` if it is no list.
fn listed(list: &str) -> Option<(Vec<&str>, usize)> {
    let mut words = words(list);
    let (open, _) = words.next().filter(|(_, word)| *word == "[")?;
    let mut end = open.span.end;
    let mut names = Vec::new();
    for (token, word) in words.filter(|(_, word)| !matches!(*word, "," | "]")) {
        names.push(word.trim_matches('"'));
        end = token.span.end;
    }
    Some((names, end))
}

/// The project file with every name in it that the character needs. The rest stays as it is.
fn completed(project: &str) -> Option<String> {
    let mut text = project.to_owned();
    for (list, names) in NEEDS {
        let value = project_field(&text, list).unwrap_or("[]");
        let (there, end) = listed(value)?;
        // Blocks stand on the first layer, whatever a project calls it.
        let has_first = list == "layers" && !there.is_empty();
        let wanted = names.iter().copied().skip(usize::from(has_first));
        let missing: Vec<_> = wanted.filter(|name| !there.contains(name)).collect();
        if missing.is_empty() {
            continue;
        }
        let comma = if there.is_empty() { "" } else { ", " };
        let value = format!("{}{comma}{}{}", &value[..end], missing.join(", "), &value[end..]);
        text = set_project_field(&text, list, &value)?;
    }
    Some(text)
}

/// The names that the scripts of a project give to something. All scripts of a namespace share theirs, so a new script
/// can't have one of them for something of its own.
fn given_names(root: &Path) -> HashSet<String> {
    let files = super::listing::Listing::of(root).paths().into_iter();
    let mut names = HashSet::new();
    for file in files.filter(|file| file.extension().is_some_and(|end| end == "hor")) {
        let Ok(text) = fs::read_to_string(file) else { continue };
        let mut declares = false;
        for (token, word) in words(&text) {
            if declares && token.kind == TokenKind::Word {
                names.insert(word.to_owned());
            }
            declares = matches!(word, "behaviour" | "component" | "struct" | "enum" | "func" | "let" | "var" | "const");
        }
    }
    names
}

/// What a copy of the character is called, and what is in it.
pub(crate) struct Names {
    pub prefab: String,
    pub entity: String,
    pub script: String,
    /// The choice of the two views, which the script declares beside its behaviour.
    pub view: String,
}

impl Names {
    /// Those of the first copy, the second one and so on.
    pub fn of(number: u32) -> Self {
        let (word, behind) = match number {
            1 => (String::new(), String::new()),
            _ => (format!("_{number}"), number.to_string()),
        };
        Self {
            prefab: format!("player{word}"),
            entity: format!("Player{behind}"),
            script: format!("PlayerController{behind}"),
            view: format!("CameraMode{behind}"),
        }
    }
}

/// The prefab and the script of a character, for a project whose blocks stand on the layer `solid`.
pub(crate) fn texts(namespace: &str, names: &Names, solid: &str) -> (String, String) {
    let fill = |text: &str| {
        text.replace("{{namespace}}", namespace)
            .replace("{{prefab}}", &names.prefab)
            .replace("{{solid}}", solid)
            .replace("{{script}}", &names.script)
            .replace("{{entity}}", &names.entity)
            .replace("{{view}}", &names.view)
    };
    (fill(PREFAB), fill(SCRIPT))
}

/// Copies the character into the project in `root`.
pub(super) fn duplicate(root: &Path) -> Result<Character, String> {
    duplicate_with(root, None)
}

pub(super) fn duplicate_woman(root: &Path, module: &Path) -> Result<Character, String> {
    duplicate_with(root, Some(module))
}

fn duplicate_with(root: &Path, woman: Option<&Path>) -> Result<Character, String> {
    let manifest = root.join("project.hor");
    let project = fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let project_after = completed(&project).ok_or("Can't read project.hor")?;
    let layers = project_field(&project_after, "layers").and_then(listed);
    let solid = layers.and_then(|(names, _)| names.first().copied()).ok_or("project.hor has no layers")?;
    let given = given_names(root);
    let prefab_of = |names: &Names| root.join(format!("prefabs/{}.prefab.hor", names.prefab));
    let script_of = |names: &Names| root.join(format!("scripts/{}.hor", names.script));
    let is_free = |names: &Names| {
        let files = [prefab_of(names), script_of(names)];
        files.iter().all(|file| !file.exists()) && [&names.script, &names.view].iter().all(|name| !given.contains(*name))
    };
    let mut names = (1..1000).map(Names::of).find(is_free).ok_or("Player limit reached")?;
    if woman.is_some() {
        names.entity = names.entity.replacen("Player", "Woman", 1);
    }
    let namespace = project_field(&project, "namespace").unwrap_or("Game");
    let (mut prefab, script) = texts(namespace, &names, solid);
    let made = Character { prefab: prefab_of(&names), script: script_of(&names) };
    let write = |path: &Path, text: &[u8]| {
        path.parent().map_or(Ok(()), fs::create_dir_all).map_err(|e| e.to_string())?;
        fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    };
    // Several players can share them, and one that somebody changed stays theirs.
    if let Some(module) = woman {
        let folder = woman::copy_into(module, root)?;
        prefab = woman::prefab(prefab, &folder);
    }
    let standard = woman.is_none().then_some((FIGURE_PLACE, FIGURE));
    for (place, file) in standard.into_iter().chain(STEPS) {
        let place = root.join(place);
        if !place.exists() {
            write(&place, file)?;
        }
    }
    // They are for this figure, and not for one of somebody's own that has its name.
    if woman.is_none() && fs::read(root.join(FIGURE_PLACE)).is_ok_and(|figure| figure == FIGURE) {
        for (place, file) in BESIDE {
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
        assert!(after.contains("tags: [player]"), "{after}");
        assert!(!after.contains("actions"), "the engine's own actions need no line: {after}");

        assert!(copied.contains(FIGURE_PLACE) && fs::read(root.join(FIGURE_PLACE)).unwrap() == FIGURE);
        for (place, file) in STEPS {
            assert!(copied.contains(&format!("audio: \"{place}\"")) && fs::read(root.join(place)).unwrap() == file, "{place}");
        }
        for (place, file) in BESIDE {
            assert!(fs::read(root.join(place)).unwrap() == file, "{place}");
            fs::remove_file(root.join(place)).unwrap();
        }
        fs::write(root.join(FIGURE_PLACE), "my own").unwrap();
        fs::write(&first.script, "mine now").unwrap();
        let second = duplicate(&root).unwrap();
        assert!(second.prefab.ends_with("player_2.prefab.hor"));
        assert!(second.script.ends_with("PlayerController2.hor"));
        assert_eq!(fs::read_to_string(&first.script).unwrap(), "mine now");
        let text = fs::read_to_string(&second.script).unwrap();
        assert!(text.contains("enum CameraMode2 {") && text.contains("camera_mode: CameraMode2 = third_person"), "two in a namespace are refused");
        assert_eq!(fs::read_to_string(root.join(FIGURE_PLACE)).unwrap(), "my own");
        assert!(BESIDE.iter().all(|(place, _)| !root.join(place).exists()), "another figure gets neither the license nor the clips of this one");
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

    /// Every point of every strand hangs on bones of the figure, and the cards that the strands replace are there.
    #[test]
    fn the_strands_of_the_figure_fit_it() {
        use horizon::render3d::hair::Groom;
        let (_, file) = BESIDE.iter().find(|(place, _)| place.ends_with(".groom")).unwrap();
        let groom = Groom::read(file).unwrap();
        assert_eq!((groom.strands(), groom.points), (30_000, 16));
        let end = 20 + u32::from_le_bytes(FIGURE[12..16].try_into().unwrap()) as usize;
        let model: serde_json::Value = serde_json::from_slice(&FIGURE[20..end]).unwrap();
        let names = |list: &str| model[list].as_array().unwrap().iter().filter_map(|one| one["name"].as_str()).map(str::to_owned).collect::<HashSet<_>>();
        let (joints, materials) = (names("nodes"), names("materials"));
        assert!(groom.bones.iter().all(|bone| joints.contains(bone)), "{:?}", groom.bones);
        assert!(materials.contains(&groom.slot), "{} of {materials:?}", groom.slot);
        for point in 0..groom.places.len() {
            let (bones, share) = groom.bones_of(point);
            assert!(bones.iter().all(|bone| usize::from(*bone) < groom.bones.len()) && (0.0..=1.0).contains(&share));
        }
        // All roots are on the head, and only the ponytail hangs below it.
        let roots = (0..30_000).map(|strand| groom.place(strand * 16).y);
        assert!(roots.fold(f32::MAX, f32::min) > 1.5, "a root below the neck");
        // Each region of the head has enough of them for its density and length to be seen.
        let regions = groom.regions();
        for region in horizon::render3d::hair::HairRegion::ALL {
            let count = regions.iter().filter(|(of, _)| *of == region).count();
            assert!(count > 2500, "{count} strands in {region:?}");
        }
        assert!(PREFAB.contains("Hair3D hair { groom: \"models/figure.groom\" }"));
    }

    #[test]
    fn the_figure_has_every_clip_it_walks_with() {
        use horizon::assets3d::{AssetPath, CookService, CookState, MeshSource};
        let root = std::env::temp_dir().join(format!("hex-character-figure-{}", std::process::id()));
        for (place, file) in BESIDE.into_iter().chain([(FIGURE_PLACE, &*plain_figure())]) {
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
                _ => assert!(started.elapsed().as_secs() < 60, "it never came"),
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let rig = cooked.mesh.rig().expect("it has bones");
        let has: Vec<&str> = rig.clips.iter().map(|clip| &*clip.name).collect();
        // `Locomotion3D` finds them by these names.
        for name in ["idle", "walk", "run", "sprint", "walk_back", "step_left", "step_right", "crouch", "crouch_walk", "jump", "fall"] {
            assert!(has.contains(&name), "{name} {has:?}");
        }
        // The script plays this one on her eyelids, over all the others.
        assert!(SCRIPT.contains(r#"play_layer("Eyelids", "blink""#) && has.contains(&"blink"), "{has:?}");
        // The guide says how she smiles.
        assert!(["smile", "mouth_open"].iter().all(|name| has.contains(name)), "{has:?}");
        assert!(["Face", "Eyelids", "Mouth"].iter().all(|bone| rig.joints.iter().any(|joint| &*joint.name == *bone)));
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
            assert!(script.contains(&format!("this.crouch_height, {first})")), "the ceiling is made of blocks too");
            let prefab = super::super::document::Document::load(&made.prefab).unwrap();
            let mut scene = super::super::world3d::DocumentWorld3D::new(&root);
            scene.read(&prefab);
            let arms: Vec<_> = scene.world.query::<horizon::components3d::SpringArm3D>().map(|(_, arm)| arm.layer).collect();
            assert!(arms.len() == 1 && arms[0] & 1 == 1 && arms[0].count_ones() == 2, "{arms:?} {:?}", scene.problems);
            fs::remove_dir_all(&root).unwrap();
        }
    }
}
