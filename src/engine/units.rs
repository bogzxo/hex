//! What the numbers of a scene count, and how far the slider of each goes.
//!
//! The scene keeps the numbers that the engine wants. Somebody who edits them sees a share in percent, the wind in metres a second
//! and the blade of a grass in millimetres, and types them the same way.

use super::document;
use super::inspector;

/// What a number counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Unit {
    pub name: &'static str,
    /// How many of it a 1 in the scene is.
    per_one: f32,
    /// Hours after midnight, which are shown as on a clock.
    is_clock: bool,
}

/// Metres a second in which the strongest wind of the engine blows, which a scene has as 1.
const GALE: f32 = 17.0;

const fn plain(name: &'static str) -> Unit {
    times(name, 1.0)
}

const fn times(name: &'static str, per_one: f32) -> Unit {
    Unit { name, per_one, is_clock: false }
}

pub(super) const NONE: Unit = plain("");
const PERCENT: Unit = times("%", 100.0);
const TIMES: Unit = plain("\u{d7}");
const M: Unit = plain("m");
const CM: Unit = times("cm", 100.0);
const MM: Unit = times("mm", 1000.0);
/// The focal length of a camera. The scene has it in millimetres too.
const FOCAL: Unit = plain("mm");
const DEGREES: Unit = plain("\u{b0}");
const DEGREES_A_SECOND: Unit = plain("\u{b0}/s");
const RADIANS_A_SECOND: Unit = plain("rad/s");
const S: Unit = plain("s");
const CLOCK: Unit = Unit { is_clock: true, ..plain("") };
const A_SECOND: Unit = plain("/s");
const SPEED: Unit = plain("m/s");
const WIND: Unit = times("m/s", GALE);
const ACCELERATION: Unit = plain("m/s\u{b2}");
const KG: Unit = plain("kg");
const NEWTONS: Unit = plain("N");
const LUX: Unit = plain("lux");
const CANDELA: Unit = plain("cd");
const EV: Unit = plain("EV");
const KELVIN: Unit = plain("K");
const CELSIUS: Unit = plain("\u{b0}C");
const A_SQUARE_METRE: Unit = plain("/m\u{b2}");

impl Unit {
    /// A number of a scene as it is shown, or `None` where it stands there as it is in the scene.
    pub fn show(self, raw: &str) -> Option<String> {
        if self.is_clock {
            return document::number(raw).map(clock);
        }
        let shown = document::number(raw).filter(|_| self.per_one != 1.0)? * self.per_one;
        let said = format!("{shown:.1}");
        Some(said.strip_suffix(".0").unwrap_or(&said).to_owned())
    }

    /// What the scene has for a number that was typed, which may have its unit behind it. Anything else stays as it was typed.
    pub fn read(self, typed: &str) -> String {
        /// A length can be typed in any of these, whichever of them the field shows. How many of it are a metre.
        const LENGTHS: [(&str, f32); 3] = [("mm", 1000.0), ("cm", 100.0), ("m", 1.0)];
        let text = typed.trim();
        if self.is_clock
            && let Some((hours, minutes)) = text.split_once(':')
            && let (Some(hours), Some(minutes)) = (document::number(hours), document::number(minutes))
        {
            return rounded(hours + minutes / 60.0).to_string();
        }
        let is_length = [M, CM, MM].contains(&self);
        let others = LENGTHS.iter().filter(|_| is_length).copied();
        let own = Some((self.name, self.per_one)).filter(|(name, _)| !name.is_empty());
        let found = own.into_iter().chain(others).find_map(|(name, per_one)| Some((document::number(text.strip_suffix(name)?)?, per_one)));
        let number = found.or_else(|| document::number(text).map(|number| (number, self.per_one)));
        match number {
            Some((number, per_one)) if per_one != 1.0 => rounded(number / per_one).to_string(),
            // Its digits stay as somebody typed them.
            Some(_) if found.is_some() => text.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.').to_owned(),
            _ => typed.to_owned(),
        }
    }

    /// `value` of a scene as the slider of a field with this unit gives it.
    pub fn even(self, value: f32, range: (f32, f32), whole: bool) -> f32 {
        if self.is_clock {
            // To five minutes.
            return rounded((value * 12.0).round() / 12.0);
        }
        let by = self.per_one;
        if by == 1.0 {
            return inspector::even(value, range, whole);
        }
        rounded(inspector::even(value * by, (range.0 * by, range.1 * by), whole || self == PERCENT) / by)
    }
}

/// Hours as a clock shows them.
pub(super) fn clock(hours: f32) -> String {
    let minutes = (hours * 60.0).round().rem_euclid(24.0 * 60.0) as u32;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// With no more digits than anybody sees.
fn rounded(raw: f32) -> f32 {
    (raw * 1e4).round() / 1e4
}

/// A field with its unit, and how far its slider goes. Whoever types can go further.
type Measure = (&'static str, Option<(f32, f32)>, Unit);

const fn slider(field: &'static str, from: f32, to: f32, unit: Unit) -> Measure {
    (field, Some((from, to)), unit)
}

/// A share of something, from none to all.
const fn share(field: &'static str) -> Measure {
    slider(field, 0.0, 1.0, PERCENT)
}

/// Several numbers, or one that has no end somebody would drag it to.
const fn only(field: &'static str, unit: Unit) -> Measure {
    (field, None, unit)
}

const MEASURES: &[(&str, &[Measure])] = &[
    (
        "PrototypeBlock3D",
        &[
            only("size", M),
            slider("steps", 1.0, 32.0, NONE),
            slider("sides", 3.0, 64.0, NONE),
            slider("thickness", 0.05, 1.0, M),
            only("opening", M),
            only("opening_back", M),
            only("opening_left", M),
            only("opening_right", M),
            only("opening_floor", M),
            only("opening_ceiling", M),
            slider("angle", 10.0, 360.0, DEGREES),
            slider("radius", 0.0, 10.0, M),
        ],
    ),
    ("Mesh3D", &[slider("lod_bias", -4.0, 4.0, NONE), slider("sway", 0.0, 4.0, TIMES)]),
    (
        "Material3D",
        &[
            slider("metallic", 0.0, 1.0, NONE),
            slider("roughness", 0.0, 1.0, NONE),
            slider("normal_strength", 0.0, 2.0, NONE),
            share("occlusion"),
            share("clearcoat"),
            slider("clearcoat_roughness", 0.0, 1.0, NONE),
            share("opacity"),
            slider("ior", 1.0, 2.5, NONE),
            share("alpha_cutout"),
            share("translucency"),
            only("uv_scale", TIMES),
        ],
    ),
    ("DirectionalLight3D", &[slider("illuminance", 0.0, 130_000.0, LUX), slider("angular_size", 0.0, 5.0, DEGREES)]),
    ("OmniLight3D", &[slider("intensity", 0.0, 5_000.0, CANDELA), slider("range", 0.5, 50.0, M), slider("source_radius", 0.0, 1.0, M)]),
    (
        "SpotLight3D",
        &[
            slider("intensity", 0.0, 20_000.0, CANDELA),
            slider("range", 0.5, 100.0, M),
            slider("source_radius", 0.0, 1.0, M),
            slider("inner_angle", 0.0, 85.0, DEGREES),
            slider("outer_angle", 1.0, 85.0, DEGREES),
        ],
    ),
    ("ReflectionProbe3D", &[only("size", M), slider("blend", 0.0, 5.0, M)]),
    ("LightProbeVolume3D", &[only("size", M), slider("spacing", 0.25, 8.0, M), slider("blend", 0.0, 10.0, M)]),
    (
        "Camera3D",
        &[
            slider("fov", 10.0, 120.0, DEGREES),
            slider("near", 0.01, 1.0, M),
            slider("height", 1.0, 100.0, M),
            slider("focal_length", 12.0, 200.0, FOCAL),
            slider("focus_distance", 0.3, 80.0, M),
            share("motion_blur"),
            share("vignette"),
            share("chromatic_aberration"),
            share("lens_dirt_intensity"),
        ],
    ),
    (
        "AudioSource3D",
        &[
            slider("volume", 0.0, 2.0, PERCENT),
            slider("pitch", 0.25, 4.0, TIMES),
            slider("min_distance", 0.0, 50.0, M),
            slider("max_distance", 1.0, 300.0, M),
            slider("fade_in", 0.0, 10.0, S),
            slider("cone_angle", 0.0, 360.0, DEGREES),
            share("occlusion"),
            share("reverb"),
        ],
    ),
    ("Animator3D", &[slider("speed", 0.0, 3.0, TIMES), share("blend_weight")]),
    ("Breakable3D", &[slider("chunks", 2.0, 256.0, NONE), slider("strength", 0.1, 10.0, TIMES)]),
    (
        "Environment3D",
        &[
            slider("time_of_day", 0.0, 24.0, CLOCK),
            slider("day_length", 0.0, 3_600.0, S),
            share("weather.clouds"),
            share("weather.rain"),
            share("weather.snow"),
            share("weather.thunder"),
            slider("weather.temperature", -20.0, 40.0, CELSIUS),
            slider("weather.dry_time", 10.0, 600.0, S),
            share("weather.volume"),
            slider("wind.strength", 0.0, 1.0, WIND),
            slider("wind.direction", 0.0, 360.0, DEGREES),
            share("wind.gusts"),
            slider("fog.density", 0.0, 0.08, NONE),
            slider("fog.height", -5.0, 40.0, M),
            slider("fog.falloff", 0.0, 1.0, NONE),
            slider("fog.anisotropy", -1.0, 1.0, NONE),
            slider("sky.intensity", 0.0, 3.0, TIMES),
            slider("sky.sun_intensity", 0.0, 130_000.0, LUX),
            slider("gi.intensity", 0.0, 3.0, TIMES),
            slider("gi.ambient_intensity", 0.0, 20_000.0, LUX),
            slider("exposure.ev100", -4.0, 18.0, EV),
            slider("exposure.bias", -4.0, 4.0, EV),
            slider("exposure.speed_up", 0.0, 10.0, NONE),
            slider("exposure.speed_down", 0.0, 10.0, NONE),
            slider("exposure.histogram_clip", 0.0, 0.4, PERCENT),
            share("bloom.intensity"),
            slider("bloom.threshold", 0.0, 4.0, NONE),
            slider("grading.white_temperature", 2_500.0, 12_000.0, KELVIN),
            slider("grading.white_tint", -1.0, 1.0, NONE),
            slider("grading.saturation", 0.0, 2.0, PERCENT),
            slider("grading.contrast", 0.5, 1.6, PERCENT),
            share("grading.lut_intensity"),
            share("grading.storm_response"),
            only("lod_distance", M),
            share("foliage_amount"),
        ],
    ),
    ("EnvironmentVolume3D", &[slider("blend", 0.0, 50.0, M), share("intensity")]),
    ("Terrain3D", &[only("size", M), only("center", M), share("sharpness"), slider("cell", 0.25, 4.0, M)]),
    (
        "TerrainLayer3D",
        &[
            slider("roughness", 0.0, 1.0, NONE),
            slider("normal_strength", 0.0, 2.0, NONE),
            slider("tile_size", 0.25, 20.0, M),
            slider("height", 0.0, 2.0, NONE),
            share("variation"),
            slider("slope_min", 0.0, 90.0, DEGREES),
        ],
    ),
    (
        "PlantField3D",
        &[
            only("size", M),
            slider("spacing", 0.1, 4.0, M),
            slider("slope_limit", 0.0, 90.0, DEGREES),
            share("density"),
            slider("blades", 0.0, 3_000.0, A_SQUARE_METRE),
            share("leaf_share"),
            slider("blade_height", 0.05, 2.0, CM),
            slider("blade_width", 0.002, 0.05, MM),
            slider("full_density_distance", 1.0, 50.0, M),
            slider("draw_distance", 10.0, 300.0, M),
            share("ground_color"),
            slider("patch_size", 0.0, 30.0, M),
            share("patch_height"),
            share("patch_color"),
        ],
    ),
    (
        "PlantKind3D",
        &[
            share("density"),
            slider("spacing", 0.1, 20.0, M),
            share("weight"),
            slider("scale", 0.1, 4.0, TIMES),
            share("scale_spread"),
            slider("slope_limit", 0.0, 90.0, DEGREES),
            slider("slope_min", 0.0, 90.0, DEGREES),
            slider("random_tilt", 0.0, 45.0, DEGREES),
            slider("ground_offset", -1.0, 1.0, CM),
            slider("patch_size", 0.0, 50.0, M),
            share("patch_cover"),
            slider("draw_distance", 10.0, 500.0, M),
        ],
    ),
    ("Path3D", &[slider("width", 0.2, 30.0, M)]),
    (
        "River3D",
        &[
            slider("depth", 0.1, 5.0, M),
            slider("speed", 0.0, 6.0, SPEED),
            slider("turbulence", 0.0, 3.0, TIMES),
            slider("rise", 0.0, 3.0, M),
            slider("visibility", 0.1, 20.0, M),
            share("foam"),
            slider("bank_width", 0.0, 10.0, M),
        ],
    ),
    ("Water3D", &[only("size", M), slider("waves", 0.0, 3.0, TIMES), slider("visibility", 0.1, 30.0, M), share("foam")]),
    (
        "ParticleEmitter3D",
        &[
            slider("rate", 0.0, 1_000.0, A_SECOND),
            slider("duration", 0.0, 30.0, S),
            slider("lifetime", 0.1, 20.0, S),
            share("lifetime_spread"),
            only("size", M),
            slider("spread", 0.0, 360.0, DEGREES),
            slider("speed", 0.0, 30.0, SPEED),
            share("speed_spread"),
            only("gravity", ACCELERATION),
            slider("drag", 0.0, 5.0, NONE),
            share("wind"),
            slider("turbulence", 0.0, 10.0, SPEED),
            slider("turbulence_size", 0.1, 10.0, M),
            slider("start_size", 0.0, 5.0, M),
            slider("end_size", 0.0, 5.0, M),
            share("size_spread"),
            slider("stretch", 0.0, 0.5, S),
            slider("max_spin_speed", 0.0, 720.0, DEGREES_A_SECOND),
            share("fade_in"),
            share("fade_out"),
            share("lit"),
            slider("softness", 0.0, 2.0, M),
            share("bounce"),
        ],
    ),
    (
        "RigidBody3D",
        &[
            only("mass", KG),
            share("hollow"),
            only("velocity", SPEED),
            only("angular_velocity", RADIANS_A_SECOND),
            slider("friction", 0.0, 2.0, NONE),
            slider("restitution", 0.0, 1.0, NONE),
            slider("linear_damping", 0.0, 10.0, NONE),
            slider("angular_damping", 0.0, 10.0, NONE),
            slider("gravity_scale", -1.0, 3.0, TIMES),
            share("wind"),
        ],
    ),
    ("Collider3D", &[only("size", M), slider("radius", 0.05, 5.0, M), slider("height", 0.1, 10.0, M), only("offset", M)]),
    ("TerrainCollider3D", &[only("offset", M)]),
    (
        "CharacterBody3D",
        &[
            slider("slope_limit", 0.0, 89.0, DEGREES),
            slider("step_height", 0.0, 1.0, CM),
            slider("snap_distance", 0.0, 1.0, CM),
            slider("skin_width", 0.005, 0.1, CM),
            slider("push_force", 0.0, 3_000.0, NEWTONS),
            only("velocity", SPEED),
        ],
    ),
    ("SpringArm3D", &[slider("length", 0.0, 15.0, M), slider("radius", 0.0, 1.0, M), slider("return_speed", 0.5, 30.0, SPEED)]),
    // The ends of what a joint allows are degrees for a hinge and metres for a slider, so they have no unit here.
    ("Joint3D", &[only("anchor", M)]),
    ("FootPlacement3D", &[slider("max_offset", 0.0, 1.0, CM), slider("speed", 1.0, 30.0, NONE), share("slope_weight")]),
    (
        "Locomotion3D",
        &[
            slider("walk_speed", 0.5, 5.0, SPEED),
            slider("run_speed", 1.0, 12.0, SPEED),
            slider("acceleration", 1.0, 50.0, ACCELERATION),
            slider("turn_speed", 0.0, 1_080.0, DEGREES_A_SECOND),
            share("balance"),
        ],
    ),
    (
        "NavMesh3D",
        &[
            only("size", M),
            slider("radius", 0.1, 2.0, M),
            slider("height", 0.5, 4.0, M),
            slider("step_height", 0.0, 1.0, CM),
            slider("slope_limit", 0.0, 80.0, DEGREES),
            slider("wade_depth", 0.0, 2.0, M),
        ],
    ),
    (
        "NavMeshAgent3D",
        &[slider("speed", 0.0, 15.0, SPEED), slider("acceleration", 1.0, 50.0, ACCELERATION), slider("turn_speed", 0.0, 1_080.0, DEGREES_A_SECOND)],
    ),
    (
        "Ragdoll3D",
        &[
            slider("fade", 0.0, 3.0, S),
            slider("mass", 10.0, 200.0, KG),
            share("motor_strength"),
            share("settle_strength"),
            slider("settle_time", 0.0, 3.0, S),
            share("brace_strength"),
            share("buckle_strength"),
            slider("damping", 0.0, 20.0, NONE),
            slider("max_angular_velocity", 0.0, 30.0, RADIANS_A_SECOND),
            slider("friction", 0.0, 2.0, NONE),
        ],
    ),
    (
        "Footsteps3D",
        &[
            share("volume"),
            slider("full_speed", 1.0, 15.0, SPEED),
            slider("variation", 0.0, 0.5, PERCENT),
            slider("stride", 0.5, 2.0, TIMES),
            slider("landing", 0.0, 3.0, TIMES),
            slider("max_distance", 5.0, 100.0, M),
        ],
    ),
];

/// How far the slider of a field goes, if it has one, and what its number counts.
pub(super) fn of(component: &str, field: &str) -> Option<(Option<(f32, f32)>, Unit)> {
    let (_, fields) = MEASURES.iter().find(|(known, _)| *known == component)?;
    fields.iter().find(|(name, ..)| *name == field).map(|(_, range, unit)| (*range, *unit))
}

#[cfg(test)]
mod tests {
    use horizon::components3d::field_help;

    use super::super::document::measure;
    use super::super::inspector::Kind;
    use super::super::schema3d;
    use super::*;

    #[test]
    fn every_slider_is_that_of_a_number_the_engine_has() {
        for (kind, fields) in MEASURES {
            for (name, range, unit) in *fields {
                let kind_of = schema3d::field(kind, name, |field| schema3d::editor(field.kind));
                let Some((from, to)) = range else {
                    let is_number = matches!(kind_of, Some(Kind::Number | Kind::Pair | Kind::Triple | Kind::Rect));
                    assert!(is_number, "{kind}.{name} is {kind_of:?}");
                    // Several numbers are typed as one text, which nobody converts.
                    assert_eq!(unit.per_one, 1.0, "{kind}.{name}");
                    continue;
                };
                assert_eq!(kind_of, Some(Kind::Number), "{kind}.{name}");
                assert!(from < to);
                let plain = schema3d::field(kind, name, |field| field.value.clone()).unwrap();
                // One that the engine leaves open has no place on a slider until it is set.
                let Some((plain, _)) = measure(&plain) else { continue };
                assert!((*from..=*to).contains(&plain), "{kind}.{name} is {plain} by itself");
            }
        }
    }

    #[test]
    fn a_field_whose_help_names_a_measure_shows_it() {
        // So that a new field of the engine doesn't come as a bare number.
        let begins = ["Metres", "Seconds", "Degrees", "Kilograms", "Newtons", "Hours", "Millimetres"];
        let inside = ["in metres", "in degrees", "in lux", "in candela", "in kelvin", "from 0 to 1"];
        let mut bare = Vec::new();
        for component in schema3d::components().iter() {
            for field in schema3d::fields(component).iter().flat_map(|fields| fields.iter()) {
                let is_number = matches!(schema3d::editor(field.kind), Kind::Number | Kind::Pair | Kind::Triple);
                let help = field_help(component, &field.name).unwrap_or_default();
                let names_one = begins.iter().any(|word| help.starts_with(word)) || inside.iter().any(|words| help.contains(words));
                if is_number && names_one && of(component, &field.name).is_none() {
                    bare.push(format!("{component}.{}", field.name));
                }
            }
        }
        assert!(bare.is_empty(), "{bare:#?}");
    }

    #[test]
    fn a_share_is_shown_in_percent_and_the_wind_in_metres_a_second() {
        use horizon::render3d::wind::Wind;

        assert!((Wind::new(1.0, 0.0, 0.0).speed().length() - GALE).abs() < 1e-3, "the engine has another gale by now");
        let said = |raw: &str, unit: Unit| unit.show(raw).unwrap_or_default();
        assert_eq!([said("0.25", PERCENT), said("0.005", PERCENT), said("1.2", PERCENT)], ["25", "0.5", "120"]);
        assert_eq!([said("0.1294", WIND), said("1", WIND), said("12", S)], ["2.2", "17", ""]);
        // The water of a river has the same letters behind its number and is a metre a second for each 1.
        assert_eq!([said("1.6", SPEED), said("0.01", MM)], ["", "10"]);
        for (typed, unit, wanted) in [
            ("25", PERCENT, "0.25"),
            ("7 %", PERCENT, "0.07"),
            ("0.5%", PERCENT, "0.005"),
            ("2.2 m/s", WIND, "0.1294"),
            ("many", PERCENT, "many"),
            ("12", S, "12"),
            ("12.50 s", S, "12.50"),
            ("1.6 m/s", SPEED, "1.6"),
            ("90deg", DEGREES, "90deg"),
            ("(1, 2, 3)", M, "(1, 2, 3)"),
        ] {
            assert_eq!(unit.read(typed), wanted, "{typed} in {unit:?}");
        }
        assert_eq!(PERCENT.even(0.254, (0.0, 1.0), false), 0.25);
    }

    #[test]
    fn a_time_of_day_is_that_of_a_clock() {
        // The inspector had 10.2 h where the tab beside it had 10:12.
        assert_eq!(["10.2", "0", "23.99"].map(|raw| CLOCK.show(raw).unwrap()), ["10:12", "00:00", "23:59"]);
        assert_eq!(["10:12", "7:30", "7.5", "7", "noon"].map(|typed| CLOCK.read(typed)), ["10.2", "7.5", "7.5", "7", "noon"]);
        assert_eq!(CLOCK.even(10.21, (0.0, 24.0), false), 10.25);
    }

    #[test]
    fn a_length_can_be_typed_in_any_unit() {
        assert_eq!([M.read("40 cm"), M.read("2.5m"), M.read("3")], ["0.4", "2.5", "3"]);
        assert_eq!([CM.read("35"), CM.read("0.35 m"), CM.read("8mm")], ["0.35", "0.35", "0.008"]);
        assert_eq!(MM.read("1 cm"), "0.01");
    }
}
