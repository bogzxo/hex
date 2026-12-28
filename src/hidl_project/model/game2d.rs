//! The turnkey "2D Game (Horizon + HIDL v1)" project: a manifest with the game keys, a player
//! prefab with a script, a coin pickup, a playable scene and three procedural sprites.

pub(crate) mod png;

use std::fs;
use std::path::{Path, PathBuf};

use super::TypingMode;

pub(super) const ENTRY_SCENE: &str = "scenes/Main.scene.hor";
pub(super) const ENTRY_SCRIPT: &str = "scripts/PlayerController.hor";
const COIN_FILE: &str = "scripts/Coin.hor";
pub(super) const WORLD_GEN_SCRIPT: &str = "scripts/WorldGen.hor";

/// The game keys written into `project.hor`.
const GAME_FIELDS: &str = "\
entry_scene: \"scenes/Main.scene.hor\",
layers: [ground, actors, pickups],
tags: [player, pickup, hazard],";

const PLAYER_PREFAB: &str = "\
prefab 2d
entity Player {
    position: (0, 0),
    tags: [player],
    layer: actors,
    Sprite2D sprite {
        asset: \"assets/sprites/player_idle.png\",
    },
    CharacterBody2D body {},
    Collider2D feet {
        size: (20, 4),
        offset: (0, -14),
    },
    Hurtbox2D hurt {
        size: (20, 28),
    },
    Health health {
        max: 3,
    },
    PlayerController controller {
        speed: 180,
    },
    entity Muzzle {
        position: (18, 12),
    },
}
";

const COIN_PREFAB: &str = "\
prefab 2d
entity Coin {
    position: (0, 0),
    tags: [pickup],
    layer: pickups,
    Sprite2D sprite {
        asset: \"assets/sprites/coin.png\",
    },
    Coin coin {},
}
";

const MAIN_SCENE: &str = "\
scene 2d
settings {
    gravity: (0, -900),
    clear: 0x14131b,
    tick_rate: 60,
}
entity Camera {
    position: (0, 0),
    Camera2D view {},
}
entity Ground {
    position: (0, -96),
    size: (512, 32),
    layer: ground,
    Sprite2D sprite {
        asset: \"assets/sprites/tiles.png\",
        tiled: true,
    },
    Collider2D body {
        size: (512, 32),
    },
}
entity Hero: prefabs.player {
    position: (-96, -48),
}
entity CoinNear: prefabs.coin {
    position: (-16, -60),
}
entity CoinMid: prefabs.coin {
    position: (48, -8),
    sprite.tint: 0xffe08a,
}
entity CoinFar: prefabs.coin {
    position: (128, -40),
}
";

fn world_gen_script(ns: &str) -> String {
    format!(
        "\
namespace {ns};

// Dimensions and seed for a procedurally generated terrain chunk.
struct ChunkSpec {{
    chunk_x: int = 0,
    width: int = 16,
    height: int = 8,
    seed: int = 1337,
}}

// Packed tile heights computed off the simulation thread.
struct ChunkData {{
    chunk_x: int = 0,
    heights: Buffer<int>,
}}

// Makes a piece of the world while the game goes on. A script asks for one with
// `let chunk = await generate_chunk(ChunkSpec {{ seed: 7 }});`
thread func generate_chunk(spec: ChunkSpec): ChunkData {{
    let heights: Buffer<int> = Buffer<int>(spec.width);
    let start = spec.chunk_x * spec.width + spec.seed;
    let height = spec.height;
    for x in 0..heights.length {{
        heights[x] = (start + x) % height;
    }}
    ChunkData {{ chunk_x: spec.chunk_x, heights: heights }}
}}
"
    )
}

fn player_script(ns: &str) -> String {
    format!(
        "\
namespace {ns};

// Hit points carried by anything that can be hurt.
component Health {{
    @range(1, 99) max: int = 3,
    current: int = 3,
}}

// The hero walks with A and D or the arrows and jumps with Space. Escape ends the game. The scene can give every hero
// its own numbers.
behaviour PlayerController(
    @range(10, 600) speed: f32 = 180, // in pixels a second
    @range(10, 900) jump: f32 = 420, // how fast it leaves the ground
) for prefabs.player {{
    expects {{ body: CharacterBody2D, sprite: Sprite2D }}

    on fixed_tick(dt) {{
        let walk = input.axis(actions.move_x) * this.speed;
        let jumps = me.body.on_floor() && input.pressed(actions.jump);
        me.body.velocity = (walk, jumps ? this.jump : me.body.velocity.y);
        if (walk != 0) me.sprite.flip_x = walk < 0;
        if (input.pressed(actions.quit)) quit();
    }}
}}
"
    )
}

fn coin_script(ns: &str) -> String {
    format!(
        "\
namespace {ns};

// Turns around, and is gone as soon as the hero is there.
behaviour Coin(@range(8, 64) reach: f32 = 22) for prefabs.coin {{
    var time: f32 = 0;

    on fixed_tick(dt) {{
        this.time += dt;
        me.scale = vec2(cos(this.time * 4), 1);
        if (length(scene.Hero.world_position - me.world_position) < this.reach) destroy(me);
    }}
}}
"
    )
}

const TESTS: &str = "\
namespace {{namespace}};

// Run All Tests in the Run menu starts the scene without a window and plays it.
@scene(scenes.Main)
func test_the_hero_takes_a_coin(): bool {
    let before = world.query(pickup).length;
    input.press(move_x);
    await 1s;
    let taken = before - world.query(pickup).length;
    if (taken != 1) throw $\"{taken} coins are gone, not 1\";
    return true;
}
";

/// `project.hor` in the form the HIDL package reader accepts: a quoted `name`, a bare namespace
/// path, a bare version and a bare `entry` function. Comments avoid colons because the Hex
/// manifest form reads the file line by line.
fn project_source(name: &str, namespace: &str, typing: TypingMode) -> String {
    let typing = match typing {
        TypingMode::Loose => "loose",
        TypingMode::Gradual => "checked",
        TypingMode::Strict => "strict",
    };
    let mut out = format!(
        "// HIDL v1 Project Manifest (managed by Hex)\nproject {{\n    name: \"{name}\",\n    namespace: {namespace},\n    version: 0.1.0,\n    typing: {typing},\n"
    );
    for line in GAME_FIELDS.lines() {
        out.push_str("    ");
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("}\n");
    out
}

pub(super) fn put(root: &Path, relative: &str, bytes: impl AsRef<[u8]>) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
    }
    fs::write(&path, bytes).map_err(|e| format!("Failed to write {relative}: {e}"))
}

/// A 24x32 hero: a rounded body, a visor and two feet.
fn player_pixels() -> Vec<u8> {
    png::encode(24, 32, |x, y| {
        let (fx, fy) = (x as i32, y as i32);
        let body = (3..21).contains(&fx) && (4..28).contains(&fy);
        let corner = [(3, 4), (20, 4), (3, 27), (20, 27)].contains(&(fx, fy));
        let visor = (6..18).contains(&fx) && (9..15).contains(&fy);
        let eye = (fx == 9 || fx == 14) && (11..13).contains(&fy);
        let boots = (fy >= 28) && ((4..10).contains(&fx) || (14..20).contains(&fx));
        match () {
            () if corner => [0, 0, 0, 0],
            () if eye => [255, 255, 255, 255],
            () if visor => [34, 40, 72, 255],
            () if body => [110, 168, 254, 255],
            () if boots => [58, 70, 120, 255],
            () => [0, 0, 0, 0],
        }
    })
}

/// A 16x16 gold coin with a lighter rim and a shine.
fn coin_pixels() -> Vec<u8> {
    png::encode(16, 16, |x, y| {
        let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
        let distance = (dx * dx + dy * dy).sqrt();
        if distance > 7.5 {
            [0, 0, 0, 0]
        } else if distance > 5.5 {
            [255, 224, 138, 255]
        } else if x < 7 && y < 7 && distance > 2.0 {
            [255, 246, 200, 255]
        } else {
            [240, 180, 40, 255]
        }
    })
}

/// A 32x32 ground tile: soil with a grass lip and a few stones.
fn tiles_pixels() -> Vec<u8> {
    png::encode(32, 32, |x, y| {
        let stone = (x * 7 + y * 13) % 29 == 0;
        match y {
            0..=1 => [96, 190, 110, 255],
            2..=5 => [70, 150, 90, 255],
            _ if stone => [96, 78, 66, 255],
            _ => [120, 92, 74, 255],
        }
    })
}

/// Writes the whole project into `root` and returns `(root, entry script)`.
pub(super) fn scaffold(
    root: &Path,
    name: &str,
    namespace: &str,
    typing: TypingMode,
) -> Result<(PathBuf, PathBuf), String> {
    put(root, "project.hor", project_source(name, namespace, typing))?;
    put(root, "prefabs/player.prefab.hor", PLAYER_PREFAB)?;
    put(root, "prefabs/coin.prefab.hor", COIN_PREFAB)?;
    put(root, "scripts/Tests.hor", TESTS.replace("{{namespace}}", namespace))?;
    put(root, ENTRY_SCENE, MAIN_SCENE)?;
    put(root, ENTRY_SCRIPT, player_script(namespace))?;
    put(root, COIN_FILE, coin_script(namespace))?;
    put(root, WORLD_GEN_SCRIPT, world_gen_script(namespace))?;
    put(root, "assets/sprites/player_idle.png", player_pixels())?;
    put(root, "assets/sprites/coin.png", coin_pixels())?;
    put(root, "assets/sprites/tiles.png", tiles_pixels())?;
    Ok((root.to_path_buf(), root.join(ENTRY_SCENE)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon::assets2d::{DocumentKind, DocumentV2};

    fn scaffolded(tag: &str) -> PathBuf {
        let parent = std::env::temp_dir().join(format!("hex-game2d-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&parent);
        fs::create_dir_all(&parent).unwrap();
        let (root, entry) = super::super::scaffold_project(
            super::super::ProjectTemplate::Scene2d,
            &parent,
            "Starter",
            "Starter",
            TypingMode::Gradual,
            "Aero Dark",
        )
        .unwrap();
        assert_eq!(entry, root.join(ENTRY_SCENE));
        root
    }

    #[test]
    fn scaffold_writes_the_whole_game() {
        let root = scaffolded("files");
        for file in [
            "project.hor",
            "prefabs/player.prefab.hor",
            "prefabs/coin.prefab.hor",
            "scenes/Main.scene.hor",
            "scripts/PlayerController.hor",
            "scripts/Coin.hor",
            "scripts/WorldGen.hor",
            "assets/sprites/player_idle.png",
            "assets/sprites/coin.png",
            "assets/sprites/tiles.png",
        ] {
            assert!(root.join(file).is_file(), "{file} is written");
        }
        let project = fs::read_to_string(root.join("project.hor")).unwrap();
        assert!(project.contains("entry_scene: \"scenes/Main.scene.hor\""));
        assert!(project.contains("layers: [ground, actors, pickups]"));
        let manifest = super::super::parse_project_hor(&project);
        assert_eq!(manifest.name, "Starter");
        let script = fs::read_to_string(root.join(ENTRY_SCRIPT)).unwrap();
        assert!(script.contains("behaviour PlayerController("));
        assert!(script.contains("for prefabs.player"));
        assert!(script.contains("input.pressed(actions.jump)"));
        let world_gen = fs::read_to_string(root.join(WORLD_GEN_SCRIPT)).unwrap();
        assert!(world_gen.contains("thread func generate_chunk("));
        assert!(world_gen.contains("Buffer<int>"));
        let _ = fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn the_documents_parse_as_horizon_v2() {
        let root = scaffolded("docs");
        for (file, kind) in [
            ("scenes/Main.scene.hor", DocumentKind::Scene),
            ("prefabs/player.prefab.hor", DocumentKind::Prefab),
            ("prefabs/coin.prefab.hor", DocumentKind::Prefab),
        ] {
            let source = fs::read_to_string(root.join(file)).unwrap();
            let document = DocumentV2::parse(&source).unwrap_or_else(|e| panic!("{file}: {e}"));
            assert_eq!(document.kind(), kind, "{file}");
        }
        let _ = fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn the_sprites_are_real_pngs_of_the_expected_size() {
        let root = scaffolded("png");
        for (file, width, height) in [
            ("player_idle.png", 24u32, 32u32),
            ("coin.png", 16, 16),
            ("tiles.png", 32, 32),
        ] {
            let bytes = fs::read(root.join("assets/sprites").join(file)).unwrap();
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{file}");
            assert_eq!(&bytes[12..16], b"IHDR");
            assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), width);
            assert_eq!(
                u32::from_be_bytes(bytes[20..24].try_into().unwrap()),
                height
            );
        }
        let _ = fs::remove_dir_all(root.parent().unwrap());
    }
}
