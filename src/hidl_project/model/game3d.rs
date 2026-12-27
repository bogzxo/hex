//! The 3D game of the wizard: a walled yard with steps, a player to walk around as, coins to collect, and a gate that
//! opens with the last one. It is made of prototype blocks and the engine's default character, so nothing has to be
//! modelled before it can be played.

use std::fs;
use std::path::{Path, PathBuf};

use super::{TypingMode, game2d::put};
use crate::engine::character;

const ENTRY_SCENE: &str = "scenes/Main.scene.hor";

/// The first layer is the one that blocks stand on.
const GAME_FIELDS: &str = r#"    entry_scene: "scenes/Main.scene.hor",
    layers: [world, actors, camera_blockers, pickups],
    tags: [player, pickup],
"#;

const COIN_PREFAB: &str = "\
prefab 3d
entity Coin {
    position: (0, 0, 0),
    tags: [pickup],
    layer: pickups,
    // Nothing bumps into a sensor. It only says who is in it.
    Collider3D zone {
        shape: sphere,
        radius: 0.6,
        sensor: true,
        layer: pickups,
        mask: [actors],
    },
    Coin coin {},
    entity Disc {
        rotation: (90, 0, 0),
        PrototypeBlock3D block {
            shape: cylinder,
            size: (0.6, 0.1, 0.6),
            material: \"orange\",
            collision: false,
        },
    },
}
";

const MAIN_SCENE: &str = "\
scene 3d

entity Sun {
    position: (0, 10, 0),
    rotation: (-48, 38, 0),
    DirectionalLight3D light {},
}

entity Sky {
    Environment3D environment {},
}

// Gives the yard the light that its walls and its ground throw back.
entity Light {
    position: (0, 1.5, 0),
    LightProbeVolume3D probes {
        size: (25, 5, 25),
        spacing: 2,
    },
}

entity Yard {
    entity Ground {
        position: (0, -0.1, 0),
        PrototypeBlock3D block {
            size: (24, 0.2, 24),
            material: \"slate\",
        },
    },
    entity South {
        position: (0, 1.5, 11.8),
        PrototypeBlock3D block {
            size: (24, 3, 0.4),
        },
    },
    entity West {
        position: (-11.8, 1.5, 0),
        PrototypeBlock3D block {
            size: (0.4, 3, 23.2),
        },
    },
    entity East {
        position: (11.8, 1.5, 0),
        PrototypeBlock3D block {
            size: (0.4, 3, 23.2),
        },
    },
    entity North {
        position: (0, 1.5, -11.8),
        PrototypeBlock3D block {
            shape: doorway_wall,
            size: (24, 3, 0.4),
            opening: (0, 0, 3, 2.6),
        },
    },
    entity Steps {
        position: (-6, 0, 0),
        PrototypeBlock3D block {
            shape: linear_stairs,
            size: (3, 2, 3),
            steps: 10,
        },
    },
    entity Platform {
        position: (-6, 1, -5.5),
        PrototypeBlock3D block {
            size: (5, 2, 5),
        },
    },
    entity Low {
        position: (4, 0.5, -3),
        PrototypeBlock3D block {
            size: (2, 1, 2),
        },
    },
    entity High {
        position: (7, 1, -5),
        PrototypeBlock3D block {
            size: (2, 2, 2),
        },
    },
}

// Sinks into the ground when the last coin is taken.
entity Gate {
    position: (0, 1.3, -11.8),
    PrototypeBlock3D block {
        size: (2.9, 2.6, 0.2),
        material: \"orange\",
    },
    Gate gate {},
}

entity Outside {
    position: (0, -0.1, -20),
    PrototypeBlock3D block {
        size: (10, 0.2, 16),
        material: \"slate\",
    },
}

entity Player: prefabs.player {
    position: (0, 0.05, 7),
}

entity CoinAhead: prefabs.coin {
    position: (0, 0.6, 2),
}

entity CoinCorner: prefabs.coin {
    position: (9, 0.6, 8),
}

entity CoinUpstairs: prefabs.coin {
    position: (-6, 2.6, -6),
}

entity CoinLow: prefabs.coin {
    position: (4, 1.6, -3),
}

entity CoinHigh: prefabs.coin {
    position: (7, 2.6, -5),
}
";

const COIN_SCRIPT: &str = "\
namespace {{namespace}};

/// Turns, and is gone as soon as the player touches it.
behaviour Coin(@range(0, 720) turn_speed: f32 = 120.0) for prefabs.coin {
    on fixed_tick(dt) {
        me.transform.rotation = me.transform.rotation + vec3(0.0, this.turn_speed * dt, 0.0);
    }

    func on_contact(contact: dynamic) {
        if (contact.began && player in contact.entity.tags) destroy(me);
    }
}
";

const GATE_SCRIPT: &str = "\
namespace {{namespace}};

/// Closed while there are coins left.
behaviour Gate(@range(0.1, 10) speed: f32 = 1.5, depth: f32 = 2.7) {
    var sunk: f32 = 0.0;

    on fixed_tick(dt) {
        var left: int = 0;
        for (coin in world.query(pickup)) left += 1;
        if (left == 0 && this.sunk < this.depth) {
            this.sunk += this.speed * dt;
            me.position = me.position - vec3(0.0, this.speed * dt, 0.0);
        }
    }
}
";

const TESTS: &str = "\
namespace {{namespace}};

// Run All Tests in the Run menu starts the scene without a window and plays it.
@scene(scenes.Main)
func test_the_player_takes_the_coin_ahead(): bool {
    let before = world.query(pickup).length;
    input.press(move_y);
    await 3s;
    let taken = before - world.query(pickup).length;
    if (taken != 1) throw $\"{taken} coins are gone, not 1\";
    return true;
}

@scene(scenes.Main)
func test_the_last_coin_opens_the_gate(): bool {
    for (coin in world.query(pickup)) destroy(coin);
    await 3s;
    return scene.Gate.position.y < 0;
}
";

fn project_source(name: &str, namespace: &str, typing: TypingMode) -> String {
    let typing = match typing {
        TypingMode::Loose => "loose",
        TypingMode::Gradual => "checked",
        TypingMode::Strict => "strict",
    };
    format!(
        "// HIDL v1 Project Manifest (managed by Hex)\nproject {{\n    name: \"{name}\",\n    namespace: {namespace},\n    version: 0.1.0,\n    typing: {typing},\n{GAME_FIELDS}}}\n"
    )
}

/// Writes the whole project into `root` and returns it with the scene to begin with.
pub(super) fn scaffold(
    root: &Path,
    name: &str,
    namespace: &str,
    typing: TypingMode,
) -> Result<(PathBuf, PathBuf), String> {
    let own = |text: &str| text.replace("{{namespace}}", namespace);
    let (prefab, script) = character::texts(namespace, &character::Names::of(1), "world");
    put(root, "project.hor", project_source(name, namespace, typing))?;
    put(root, "prefabs/player.prefab.hor", prefab)?;
    put(root, "scripts/PlayerController.hor", script)?;
    put(root, character::FIGURE_PLACE, character::FIGURE)?;
    for (place, file) in character::BESIDE.into_iter().chain(character::STEPS) {
        put(root, place, file)?;
    }
    put(root, "prefabs/coin.prefab.hor", COIN_PREFAB)?;
    put(root, "scripts/Coin.hor", own(COIN_SCRIPT))?;
    put(root, "scripts/Gate.hor", own(GATE_SCRIPT))?;
    put(root, "scripts/Tests.hor", own(TESTS))?;
    put(root, ENTRY_SCENE, MAIN_SCENE)?;
    // Where models and sounds of one's own go.
    for folder in ["models", "audio"] {
        fs::create_dir_all(root.join(folder)).map_err(|e| format!("Failed to create {folder}: {e}"))?;
    }
    Ok((root.to_path_buf(), root.join(ENTRY_SCENE)))
}
