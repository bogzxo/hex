//! Fire, smoke, sparks, dust, weather and water to begin with. Each is some lines of a scene, so that what it makes is edited like
//! everything else.

use super::document::block_text;

const EMITTER: &str = "ParticleEmitter3D";

/// An emitter: its name, how far above the place it stands, and its fields.
type Part = (&'static str, f32, &'static str);

pub(super) struct Effect {
    pub name: &'static str,
    /// How far above the place it stands.
    pub above: f32,
    parts: &'static [Part],
}

pub(super) const EFFECTS: &[Effect] = &[
    Effect {
        name: "Fire",
        above: 0.05,
        parts: &[
            (
                "Flames",
                0.0,
                // Smoke that is drawn out along its way becomes tongues. They hide what is behind them, because light that is only
                // added gets pale before a ground in the sun.
                "rate: 46\nlifetime: 0.6\nlifetime_spread: 0.5\nshape: disc\nsize: (0.42, 0, 0.42)\nspread: 20deg\nspeed: 0.9\n\
                 gravity: (0, 1.3, 0)\nturbulence: 0.5\nturbulence_size: 0.8\nsprite: smoke\nstart_size: 0.28\nend_size: 0.08\n\
                 size_spread: 0.35\nstretch: 0.18\nstart_color: (1, 0.69, 0.25, 0.8)\nend_color: (0.94, 0.25, 0.03, 0.4)\n\
                 start_emissive_strength: 30000\nend_emissive_strength: 8000\nfade_in: 0.1\nfade_out: 0.5\nlit: 0",
            ),
            (
                "Sparks",
                0.1,
                "rate: 6\nlifetime: 1.6\nspread: 60deg\nspeed: 2.5\ngravity: (0, -2, 0)\ndrag: 0.6\nturbulence: 0.8\n\
                 sprite: spark\nstart_size: 0.02\nend_size: 0.01\nstretch: 0.04\nstart_color: 0xffc070\nend_color: 0xff5010\n\
                 start_emissive_strength: 20000\nend_emissive_strength: 2000\nlit: 0\nblend_mode: additive\ncollision: bounces",
            ),
            (
                "Smoke",
                0.7,
                "rate: 8\nlifetime: 6\nprewarm: true\nspeed: 0.6\ngravity: (0, 0.15, 0)\ndrag: 0.4\nwind: 1\nturbulence: 0.3\n\
                 sprite: smoke\nstart_size: 0.3\nend_size: 1.8\nmax_spin_speed: 20deg\nstart_color: (0.25, 0.25, 0.25, 0.5)\nend_color: (0.44, 0.44, 0.44, 0)",
            ),
        ],
    },
    Effect {
        name: "Smoke",
        above: 0.1,
        parts: &[(
            "Smoke",
            0.0,
            "rate: 14\nlifetime: 7\nprewarm: true\nshape: disc\nsize: (0.4, 0, 0.4)\nspeed: 0.8\ngravity: (0, 0.12, 0)\ndrag: 0.35\n\
             wind: 1\nturbulence: 0.35\nturbulence_size: 1.5\nsprite: smoke\nstart_size: 0.4\nend_size: 2.6\nmax_spin_speed: 25deg\n\
             start_color: (0.38, 0.38, 0.38, 0.63)\nend_color: (0.56, 0.56, 0.56, 0)\nfade_in: 0.1\nsoftness: 0.5",
        )],
    },
    Effect {
        name: "Sparks",
        above: 0.5,
        parts: &[(
            "Sparks",
            0.0,
            "rate: 90\nlifetime: 1.2\nlifetime_spread: 0.5\nspread: 80deg\nspeed: 4\nspeed_spread: 0.6\ngravity: (0, -9.81, 0)\n\
             drag: 0.3\nsprite: spark\nstart_size: 0.02\nend_size: 0.008\nstretch: 0.03\nstart_color: 0xffd090\nend_color: 0xff5010\n\
             start_emissive_strength: 30000\nend_emissive_strength: 2000\nlit: 0\nblend_mode: additive\ncollision: bounces\nbounce: 0.35",
        )],
    },
    Effect {
        name: "Dust",
        above: 1.5,
        parts: &[
            // What is seen of dust by day are the clouds. Grains alone only show in a beam of light before something dark.
            (
                "Clouds",
                -1.1,
                "rate: 6\nlifetime: 8\nprewarm: true\nshape: box\nsize: (5, 0.6, 5)\nspread: 180deg\nspeed: 0.15\ndrag: 0.4\nwind: 0.4\n\
                 turbulence: 0.2\nturbulence_size: 2\nsprite: smoke\nstart_size: 0.7\nend_size: 2.2\nsize_spread: 0.4\nmax_spin_speed: 12deg\n\
                 start_color: (0.56, 0.46, 0.34, 0.3)\nend_color: (0.6, 0.51, 0.4, 0)\nfade_in: 0.25\nsoftness: 0.6",
            ),
            (
                "Grains",
                0.0,
                "rate: 60\nlifetime: 10\nprewarm: true\nshape: box\nsize: (6, 3, 6)\nspread: 360deg\nspeed: 0.03\ndrag: 0.5\nwind: 0.05\n\
                 turbulence: 0.06\nturbulence_size: 0.8\nstart_size: 0.012\nend_size: 0.012\nsize_spread: 0.6\n\
                 start_color: (1, 0.96, 0.88, 0.7)\nend_color: (1, 0.96, 0.88, 0.7)\nfade_in: 0.2",
            ),
        ],
    },
];

/// The component of the one weather that a scene has.
pub(super) const WEATHER: &str = "Weather";

/// Weathers to begin with, by name and with their fields. Rain and snow fall around whoever looks, so none has a place.
pub(super) const WEATHERS: &[(&str, &str)] = &[
    ("Wind", "wind: 0.3\nclouds: 0.3"),
    ("Rain", "wind: 0.3\nrain: 0.6\nclouds: 0.9"),
    // Above 0 degrees it would melt.
    ("Snow", "wind: 0.15\nsnow: 0.5\nclouds: 0.8\ntemperature: -4"),
];

/// Waters to begin with, by name, each with its components and their fields.
pub(super) const WATERS: &[(&str, &[(&str, &str)])] = &[
    ("Lake", &[("Water3D water", "size: (40, 4, 30)\nshape: disc")]),
    ("Pool", &[("Water3D water", "size: (8, 1.5, 4)\nvisibility: 20\ncolor: (0.25, 0.54, 0.58)\nfoam: 0")]),
    (
        "Brook",
        &[
            ("Path3D path", "points: [(-12, 0.3, 0), (-4, 0.2, 2), (4, 0.1, -2), (12, 0, 0)]\nwidth: 3"),
            ("River3D river", "depth: 0.6\nspeed: 1.2\nrise: 0.2"),
        ],
    ),
];

/// Components as a scene has them.
pub(super) fn components(parts: &[(&str, &str)]) -> Vec<String> {
    let one = |(head, fields): &(&str, &str)| block_text(head, &fields.lines().map(str::to_owned).collect::<Vec<_>>());
    parts.iter().map(one).collect()
}

impl Effect {
    /// The fields of its emitter, when it is one alone.
    pub fn alone(&self) -> Option<(&'static str, &'static str)> {
        match self.parts {
            [(_, _, fields)] => Some((EMITTER, fields)),
            _ => None,
        }
    }

    /// The children of the entity it makes, as a scene has them.
    pub fn children(&self) -> Vec<String> {
        let child = |(name, up, fields): &Part| {
            let fields: Vec<_> = fields.lines().map(str::to_owned).collect();
            let emitter = block_text(&format!("{EMITTER} {}", name.to_lowercase()), &fields);
            block_text(&format!("entity {name}"), &[format!("position: (0, {up}, 0)"), emitter])
        };
        self.parts.iter().map(child).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What an emitter makes in the life of a particle has room in it, or the oldest would vanish in the air.
    #[test]
    fn every_effect_has_room_for_its_particles() {
        for effect in EFFECTS {
            for (name, _, fields) in effect.parts {
                let field = |key: &str, default: f32| {
                    let mut lines = fields.lines().filter_map(|line| line.split_once(": "));
                    lines.find(|(known, _)| *known == key).map_or(default, |(_, value)| value.parse().unwrap())
                };
                let alive = field("rate", 20.0) * field("lifetime", 2.0) * (1.0 + field("lifetime_spread", 0.2));
                assert!(alive <= field("max_particles", 1024.0), "{} {name} has {alive} at once", effect.name);
            }
        }
    }
}
