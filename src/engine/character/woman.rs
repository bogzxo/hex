//! The second player template is installed by the optional Characters module.

use std::fs;
use std::path::{Path, PathBuf};

use horizon::desktop::PlatformPaths;

use super::{BESIDE, FIGURE, model};

pub(in crate::engine) const ENTRY: &str = "Woman";
const MISSING: &str = "Characters module is not installed";
const BODY: &str = "models/body.glb";
const CARDS: &str = "models/bob_cards.glb";
const FIGURE_SOURCE: &str = "models/player_clips.glb";
const CREDITS: &str = "credits.json";
const SOURCES: &str = "licenses/Sources.md";
const HEX_NOTICE: &str = "licenses/Hex-MIT.txt";
const BODY_NOTICE: &str = "models/body.license.txt";
const ON_DISK: [&str; 13] = [
    BODY, CARDS, "models/bob.groom", BODY_NOTICE, "models/one_piece.glb",
    "clothes/one_piece.garment.hor", "materials/body_skin.material.hor", "materials/one_piece.material.hor",
    "textures/one_piece_knit.png", "textures/one_piece_knit_normal.png",
    SOURCES, HEX_NOTICE, "licenses/Rocketbox-MIT.txt",
];

pub(in crate::engine) fn folder() -> Option<PathBuf> {
    PlatformPaths::program().ok().map(|program| program.join("characters/woman"))
}

pub(in crate::engine) fn installed(folder: &Path) -> bool {
    folder.parent().is_some_and(|parent| parent.join(CREDITS).is_file())
        && ON_DISK.iter().all(|name| folder.join(name).is_file())
}

/// Faces and vertex order stay as authored. The bundled player supplies movement clips.
pub(super) fn copy_into(module: &Path, root: &Path) -> Result<String, String> {
    let read = |file: &str| fs::read(module.join(file)).map_err(|error| format!("Characters: {file}: {error}"));
    if !installed(module) { return Err(MISSING.into()); }
    let body = model::with_cards(&read(BODY)?, &read(CARDS)?)?;
    let credits = fs::read(module.parent().ok_or(MISSING)?.join(CREDITS)).map_err(|error| format!("Characters: {error}"))?;
    let sources = read(SOURCES)?;
    let (motion, names) = model::motion(FIGURE)?;
    let original = read(BODY_NOTICE)?;
    let hex = read(HEX_NOTICE)?;
    let license = [sources.as_slice(), b"\n\n", original.as_slice(), b"\n\n", hex.as_slice()].concat();
    let materials = ["clothes/one_piece.garment.hor", "materials/one_piece.material.hor"];
    let still = ON_DISK.into_iter().filter(|file| ![BODY, CARDS, BODY_NOTICE].contains(file) && !materials.contains(file));
    let files: Vec<_> = still.map(|path| read(path).map(|data| (path, data))).collect::<Result<_, _>>()?;
    let mut fixed: Vec<_> = files.iter().map(|(path, data)| (*path, data.as_slice())).collect();
    fixed.extend([
        (BODY, body.as_slice()),
        (BODY_NOTICE, license.as_slice()),
        ("models/body.credits.json", credits.as_slice()),
        (FIGURE_SOURCE, motion.as_slice()),
        ("models/player_clips.license.txt", BESIDE[1].1),
    ]);
    fixed.extend(BESIDE.into_iter().skip(3));
    let definitions: Vec<_> = materials.into_iter().map(|path| {
        let text = String::from_utf8(read(path)?).map_err(|error| error.to_string())?;
        Ok((path, text))
    }).collect::<Result<_, String>>()?;
    let parent = root.join("characters");
    fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    for number in 1..1000 {
        let folder = if number == 1 { "woman".to_owned() } else { format!("woman_{number}") };
        let for_game = format!("characters/{folder}");
        let to = parent.join(folder);
        let clip_list = clips(&for_game, &names)?;
        let definitions: Vec<_> = definitions.iter().map(|(name, definition)| {
            let text = ["models/", "materials/", "textures/"].into_iter().fold(definition.clone(), |text, path| {
                text.replace(&format!("\"{path}"), &format!("\"{for_game}/{path}"))
            });
            (*name, text)
        }).collect();
        let chosen = || fixed.iter().copied()
            .chain([("models/body.clips.hor", clip_list.as_bytes())])
            .chain(definitions.iter().map(|(path, text)| (*path, text.as_bytes())));
        if to.exists() {
            if chosen().all(|(path, bytes)| fs::read(to.join(path)).is_ok_and(|stored| stored == bytes)) {
                return Ok(for_game);
            }
            continue;
        }
        let mut staging = tempfile::Builder::new();
        staging.prefix(".woman-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            staging.permissions(fs::Permissions::from_mode(0o777));
        }
        let stage = staging.tempdir_in(&parent).map_err(|error| error.to_string())?;
        for (path, data) in chosen() {
            let staged = stage.path().join(path);
            fs::create_dir_all(staged.parent().unwrap()).and_then(|()| fs::write(&staged, data))
                .map_err(|error| format!("{}: {error}", staged.display()))?;
        }
        fs::rename(stage.path(), &to).map_err(|error| format!("{}: {error}", to.display()))?;
        return Ok(for_game);
    }
    Err("The project has no free folder for the character".into())
}

fn clips(folder: &str, names: &[String]) -> Result<String, String> {
    let mut built_in = String::new();
    for name in names {
        let name = serde_json::to_string(name).map_err(|error| error.to_string())?;
        built_in.push_str(&format!("\n        {{ name: {name}, file: \"{folder}/{FIGURE_SOURCE}\", from: {name} }},"));
    }
    let added = include_str!("figure.clips.hor").replace("\"animations/", &format!("\"{folder}/animations/"));
    Ok(added.replacen("clips: [", &format!("clips: [{built_in}"), 1))
}

pub(super) fn prefab(source: String, folder: &str) -> String {
    let hair = format!(concat!(
        "Hair3D hair {{ groom: \"{0}/models/bob.groom\", color: 0x321f17, tip_color: 0x614337, ",
        "thickness: 0.060, tip_thickness: 0.29, root_darkness: 0.21, gloss: 0.16 }},\n",
        "        Garment3D one_piece {{ garment: \"{0}/clothes/one_piece.garment.hor\" }},\n",
        "        Material3D skin {{ slot: \"skin\", material: \"{0}/materials/body_skin.material.hor\", model_maps: true }}"
    ), folder);
    source.replace("models/figure.glb", &format!("{folder}/{BODY}"))
        .replace("Hair3D hair { groom: \"models/figure.groom\" }", &hair)
        .replace("1.75 m tall, and her file has the clips", "1.72 m tall, and the list beside her model supplies")
        .replace("models/figure.clips.hor", &format!("{folder}/models/body.clips.hor"))
}

#[cfg(test)]
pub(in crate::engine) fn write_test_module(folder: &Path) {
    let model = super::plain_figure();
    fs::write(folder.parent().unwrap().join(CREDITS), r#"{"works":[]}"#).unwrap();
    for path in ON_DISK {
        let data: &[u8] = match path {
            BODY | CARDS | "models/one_piece.glb" => &model,
            "clothes/one_piece.garment.hor" => br#"let garment = {
                slot: "under", model: "models/one_piece.glb", fabric: "materials/one_piece.material.hor"
            };"#,
            "materials/one_piece.material.hor" => br#"material OnePiece {
                maps: { base_color: "textures/one_piece_knit.png", normal: "textures/one_piece_knit_normal.png" }
            }"#,
            _ => b"fixture",
        };
        let path = folder.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
}
