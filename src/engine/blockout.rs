//! The starting points of a level made of prototype blocks. Each is some lines of a scene, so that what it
//! makes is edited like everything else.

use glam::Vec3;
use horizon::components3d::BlockKind3D;

use super::document::block_text;

/// A block of a seed: its name, place, turn about the upright, shape and size, and further fields.
type Block = (&'static str, [f32; 3], f32, &'static str, [f32; 3], &'static str);

pub(super) struct Seed {
    pub name: &'static str,
    blocks: &'static [Block],
}

/// How far the floors of the starting points reach below their origin, which is on top of them.
pub(super) const FLOOR: f32 = 0.2;

pub(super) const SEEDS: &[Seed] = &[
    Seed {
        name: "Room with Separate Walls",
        blocks: &[
            ("Floor", [0.0, -0.1, 0.0], 0.0, "box", [8.0, 0.2, 6.0], "material: \"slate\""),
            ("Back", [0.0, 1.5, -2.9], 0.0, "window_wall", [8.0, 3.0, 0.2], "opening: (0, 1, 2.5, 1.2)"),
            ("Front", [0.0, 1.5, 2.9], 0.0, "doorway_wall", [8.0, 3.0, 0.2], "opening: (0, 0, 1.2, 2.2)"),
            ("Left", [-3.9, 1.5, 0.0], 90.0, "box", [5.6, 3.0, 0.2], ""),
            ("Right", [3.9, 1.5, 0.0], 90.0, "box", [5.6, 3.0, 0.2], ""),
        ],
    },
    Seed {
        name: "Corridor with corner",
        blocks: &[
            ("Floor", [0.0, -0.1, 0.0], 0.0, "box", [2.4, 0.2, 8.0], "material: \"slate\""),
            ("Corridor with Corner", [-1.1, 1.5, 0.0], 90.0, "box", [8.0, 3.0, 0.2], ""),
            ("Inner", [1.1, 1.5, 1.2], 90.0, "box", [5.6, 3.0, 0.2], ""),
            ("End", [2.5, 1.5, -3.9], 0.0, "box", [7.0, 3.0, 0.2], ""),
            ("FloorTurn", [3.6, -0.1, -2.8], 0.0, "box", [4.8, 0.2, 2.4], "material: \"slate\""),
            ("InnerTurn", [3.6, 1.5, -1.7], 0.0, "box", [4.8, 3.0, 0.2], ""),
        ],
    },
    Seed {
        name: "Two Floors with Stairs",
        blocks: &[
            ("Ground", [0.0, -0.1, 0.0], 0.0, "box", [10.0, 0.2, 8.0], "material: \"slate\""),
            ("Upper", [-2.5, 2.9, 0.0], 0.0, "box", [5.0, 0.2, 8.0], ""),
            ("Stairs", [4.0, 0.0, 0.0], 90.0, "linear_stairs", [2.0, 3.0, 4.0], "steps: 16"),
            ("Pillar1", [-0.3, 1.4, -3.6], 0.0, "pillar", [0.4, 2.8, 0.4], ""),
            ("Pillar2", [-0.3, 1.4, 3.6], 0.0, "pillar", [0.4, 2.8, 0.4], ""),
            ("Back", [0.0, 2.9, -4.1], 0.0, "box", [10.0, 6.0, 0.2], ""),
        ],
    },
    Seed {
        name: "Courtyard",
        blocks: &[
            ("Ground", [0.0, -0.1, 0.0], 0.0, "box", [16.0, 0.2, 16.0], "material: \"slate\""),
            ("North", [0.0, 2.0, -7.8], 0.0, "doorway_wall", [16.0, 4.0, 0.4], "opening: (0, 0, 3, 3)"),
            ("South", [0.0, 2.0, 7.8], 0.0, "box", [16.0, 4.0, 0.4], ""),
            ("West", [-7.8, 2.0, 0.0], 90.0, "box", [15.2, 4.0, 0.4], ""),
            ("East", [7.8, 2.0, 0.0], 90.0, "box", [15.2, 4.0, 0.4], ""),
            ("Pillar1", [-4.0, 2.0, -4.0], 0.0, "pillar", [0.7, 4.0, 0.7], ""),
            ("Pillar2", [4.0, 2.0, -4.0], 0.0, "pillar", [0.7, 4.0, 0.7], ""),
            ("Pillar3", [-4.0, 2.0, 4.0], 0.0, "pillar", [0.7, 4.0, 0.7], ""),
            ("Pillar4", [4.0, 2.0, 4.0], 0.0, "pillar", [0.7, 4.0, 0.7], ""),
            ("Basin", [0.0, 0.3, 0.0], 0.0, "cylinder", [2.4, 0.6, 2.4], ""),
        ],
    },
];

/// The blocks that are offered by themselves: name, shape as a scene calls it, size, further fields, and by how many
/// degrees it is tipped over.
pub(super) const SHAPES: &[(&str, &str, [f32; 3], &str, f32)] = &[
    ("Box", "box", [1.0, 1.0, 1.0], "", 0.0),
    ("Wedge", "wedge", [2.0, 1.0, 2.0], "", 0.0),
    ("Cylinder", "cylinder", [1.0, 2.0, 1.0], "", 0.0),
    ("Capsule", "capsule", [1.0, 2.0, 1.0], "", 0.0),
    ("Sphere", "sphere", [1.0, 1.0, 1.0], "", 0.0),
    ("Stairs", "linear_stairs", [2.0, 2.0, 3.0], "steps: 12", 0.0),
    ("Curved Stairs", "curved_stairs", [1.5, 3.0, 1.5], "steps: 16\nangle: 180deg\nradius: 0.6", 0.0),
    ("Doorway", "doorway_wall", [4.0, 3.0, 0.2], "", 0.0),
    ("Window", "window_wall", [4.0, 3.0, 0.2], "opening: (0, 1, 1.6, 1.2)", 0.0),
    // A wall that lies on its back.
    ("Floor with Hole", "window_wall", [6.0, 6.0, 0.2], "opening: (0, 1.5, 3, 3)", 90.0),
    ("Arch", "archway", [3.0, 3.0, 0.4], "", 0.0),
    ("Pillar", "pillar", [0.6, 3.0, 0.6], "", 0.0),
    ("Room", "hollow_room", [6.0, 3.0, 5.0], "thickness: 0.2\nopening: (0, 0, 1.2, 2.2)", 0.0),
    ("Corridor", "corridor", [2.4, 3.0, 6.0], "thickness: 0.2", 0.0),
    // Takes its shape out of the blocks it stands in.
    ("Cut", "box", [1.2, 2.2, 1.0], "csg: subtract", 0.0),
];

/// Where the middle of a block is, seen from its origin and in halves of its size. Walls and boxes have
/// their origin in the middle. Stairs begin at it and go up along -Z.
pub(super) fn middle(shape: &str) -> Vec3 {
    match shape {
        "curved_stairs" => Vec3::Y,
        "linear_stairs" => Vec3::new(0.0, 1.0, -1.0),
        _ => Vec3::ZERO,
    }
}

/// The same for a block of the world.
pub(super) fn middle_of(kind: BlockKind3D) -> Vec3 {
    middle(match kind {
        BlockKind3D::CurvedStairs => "curved_stairs",
        BlockKind3D::LinearStairs => "linear_stairs",
        _ => "",
    })
}

impl Seed {
    /// The children of the entity it makes, as a scene has them.
    pub fn children(&self) -> Vec<String> {
        let tuple = |[x, y, z]: [f32; 3]| format!("({x}, {y}, {z})");
        let child = |(name, at, turn, shape, size, more): &Block| {
            let mut block = vec![format!("shape: {shape}"), format!("size: {}", tuple(*size))];
            block.extend(more.lines().map(str::to_owned));
            let mut entries = vec![format!("position: {}", tuple(*at))];
            if *turn != 0.0 {
                entries.push(format!("rotation: (0, {turn}, 0)"));
            }
            entries.push(block_text("PrototypeBlock3D block", &block));
            block_text(&format!("entity {name}"), &entries)
        };
        self.blocks.iter().map(child).collect()
    }
}
