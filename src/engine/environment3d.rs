//! The tab Environment beside the Inspector: weather, wind, fog, sun, sky, exposure, color grading and the lens of a 3D scene in one
//! place, whatever is chosen in it. Each of its lines is a field of a component, as in the Inspector, so typing, dragging, undo and
//! the running game know nothing of the tab.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use horizon_core::Rect;
use horizon_graphics::{Canvas, Font};
use horizon_ui::{Paint, Theme};

use super::document::{self, Document, FileChange, Write, entries_of, field_value, measure, quoted};
use super::inspector::{self, Inspector, Item, Property};
use super::presets3d::{self, Preset, Presets, Sky, sky_at};
use super::project_names::why_no_name;
use super::{Drag, Edit, EngineWorkspaceView, Hit, Region, schema3d};
use crate::look::parts::{self, Face, Weight};
use crate::look::{Icon, Look, State, corner, height, icon, line, space, text};

/// The component that has all of it but the sun and the lens.
pub(super) const ENVIRONMENT: &str = "Environment3D";
/// The component of a place with fog and colors of its own.
pub(super) const VOLUME: &str = "EnvironmentVolume3D";
const SUN: &str = "DirectionalLight3D";
const CAMERA: &str = "Camera3D";

/// Who presses the title of a group in the tab folds the number of that group behind this one.
pub(super) const FOLDS: usize = 20_000;

/// Metres a second in which the strongest wind of the engine blows, which a scene has as 1.
const GALE: f32 = 17.0;

/// How many of a unit are a 1 in the scene. A share is shown in percent and the wind in metres a second, and the file keeps the
/// numbers that the engine wants.
fn per_one(unit: &str) -> f32 {
    match unit {
        "%" => 100.0,
        "m/s" => GALE,
        _ => 1.0,
    }
}

/// A number of a scene as it is shown in `unit`, or `None` where it stands there as it is in the scene.
pub(super) fn in_unit(raw: &str, unit: &str) -> Option<String> {
    let by = per_one(unit);
    let shown = document::number(raw).filter(|_| by != 1.0)? * by;
    let said = format!("{shown:.1}");
    Some(said.strip_suffix(".0").unwrap_or(&said).to_owned())
}

/// What the scene has for a number in `unit`, which may stand behind it. Anything else stays as it was typed.
pub(super) fn from_unit(typed: &str, unit: &str) -> String {
    let by = per_one(unit);
    let number = if by == 1.0 { None } else { document::number(typed.trim().trim_end_matches(unit)) };
    number.map_or_else(|| typed.to_owned(), |shown| rounded(shown / by).to_string())
}

/// With no more digits than anybody sees.
fn rounded(raw: f32) -> f32 {
    (raw * 1e4).round() / 1e4
}

/// `value` of a scene as the slider of a field with `unit` gives it.
pub(super) fn even(value: f32, range: (f32, f32), unit: &str, whole: bool) -> f32 {
    let by = per_one(unit);
    if by == 1.0 {
        return inspector::even(value, range, whole);
    }
    rounded(inspector::even(value * by, (range.0 * by, range.1 * by), whole || unit == "%") / by)
}

/// How far the slider of a field goes, and what its number counts. Whoever types can go further.
const SLIDERS: &[(&str, &[(&str, f32, f32, &str)])] = &[
    (
        ENVIRONMENT,
        &[
            ("time_of_day", 0.0, 24.0, "h"),
            ("day_length", 0.0, 3_600.0, "s"),
            ("weather.clouds", 0.0, 1.0, "%"),
            ("weather.rain", 0.0, 1.0, "%"),
            ("weather.snow", 0.0, 1.0, "%"),
            ("weather.thunder", 0.0, 1.0, "%"),
            ("weather.temperature", -20.0, 40.0, "\u{b0}C"),
            ("weather.dry_time", 10.0, 600.0, "s"),
            ("weather.volume", 0.0, 1.0, "%"),
            ("wind.strength", 0.0, 1.0, "m/s"),
            ("wind.direction", 0.0, 360.0, "\u{b0}"),
            ("wind.gusts", 0.0, 1.0, "%"),
            ("fog.density", 0.0, 0.08, ""),
            ("fog.height", -5.0, 40.0, "m"),
            ("fog.falloff", 0.0, 1.0, ""),
            ("fog.anisotropy", -1.0, 1.0, ""),
            ("sky.intensity", 0.0, 3.0, "\u{d7}"),
            ("sky.sun_intensity", 0.0, 130_000.0, "lux"),
            ("gi.intensity", 0.0, 3.0, "\u{d7}"),
            ("gi.ambient_intensity", 0.0, 20_000.0, "lux"),
            ("exposure.ev100", -4.0, 18.0, "EV"),
            ("exposure.bias", -4.0, 4.0, "EV"),
            ("exposure.speed_up", 0.0, 10.0, ""),
            ("exposure.speed_down", 0.0, 10.0, ""),
            ("exposure.histogram_clip", 0.0, 0.4, "%"),
            ("bloom.intensity", 0.0, 1.0, "%"),
            ("bloom.threshold", 0.0, 4.0, ""),
            ("grading.white_temperature", 2_500.0, 12_000.0, "K"),
            ("grading.white_tint", -1.0, 1.0, ""),
            ("grading.saturation", 0.0, 2.0, "%"),
            ("grading.contrast", 0.5, 1.6, "%"),
            ("grading.lut_intensity", 0.0, 1.0, "%"),
            ("grading.storm_response", 0.0, 1.0, "%"),
            ("foliage_amount", 0.0, 1.0, "%"),
        ],
    ),
    (SUN, &[("illuminance", 0.0, 130_000.0, "lux")]),
    (
        CAMERA,
        &[
            ("focal_length", 12.0, 200.0, "mm"),
            ("focus_distance", 0.3, 80.0, "m"),
            ("motion_blur", 0.0, 1.0, "%"),
            ("vignette", 0.0, 1.0, "%"),
            ("chromatic_aberration", 0.0, 1.0, "%"),
            ("lens_dirt_intensity", 0.0, 1.0, "%"),
        ],
    ),
    ("River3D", &[("turbulence", 0.0, 3.0, ""), ("foam", 0.0, 1.0, "")]),
];

pub(super) fn shown(kind: &str, field: &str) -> Option<((f32, f32), &'static str)> {
    let (_, fields) = SLIDERS.iter().find(|(known, _)| *known == kind)?;
    let (_, from, to, unit) = fields.iter().find(|(name, ..)| *name == field)?;
    Some(((*from, *to), *unit))
}

/// What a group of fields is called above them.
pub(super) fn title(group: &str) -> &str {
    match group {
        "sky" => "Sky",
        "gi" => "Global illumination",
        "fog" => "Fog",
        "wind" => "Wind",
        "weather" => "Weather",
        "exposure" => "Exposure",
        "bloom" => "Bloom",
        "grading" => GRADING,
        other => other,
    }
}

/// Which fields of a component are below a title.
enum Of {
    /// Those of a group of the environment, in the order the engine has them.
    Group(&'static str),
    /// These, some of which are the entity's own.
    Named(&'static [&'static str]),
    /// Those of the environment that are in no group and in no other section.
    Rest,
}

struct Section {
    title: &'static str,
    kind: &'static str,
    of: Of,
    /// Whether it is folded until somebody opens it.
    folded: bool,
}

const fn group(name: &'static str, title: &'static str, folded: bool) -> Section {
    Section { title, kind: ENVIRONMENT, of: Of::Group(name), folded }
}

/// The field with the time, and how long a day takes. The first has a control of its own at the top.
const TIME: &str = "time_of_day";
const DAY: [&str; 2] = [TIME, "day_length"];

const GRADING: &str = "Color grading";

const SECTIONS: &[Section] = &[
    Section { title: "Time of day", kind: ENVIRONMENT, of: Of::Named(&DAY), folded: true },
    Section {
        title: "Clouds and wind",
        kind: ENVIRONMENT,
        of: Of::Named(&["weather.clouds", "wind.strength", "wind.direction", "wind.gusts"]),
        folded: false,
    },
    Section {
        title: "Rain and snow",
        kind: ENVIRONMENT,
        of: Of::Named(&[
            "weather.rain",
            "weather.snow",
            "weather.thunder",
            "weather.temperature",
            "weather.dry_time",
            "weather.volume",
        ]),
        folded: true,
    },
    group("fog", "Fog", true),
    Section { title: "Sun", kind: SUN, of: Of::Named(&["rotation", "color", "illuminance"]), folded: true },
    group("sky", "Sky", true),
    group("gi", "Global illumination", true),
    group("exposure", "Exposure", true),
    group("bloom", "Bloom", true),
    group("grading", GRADING, true),
    Section {
        title: "Camera lens",
        kind: CAMERA,
        of: Of::Named(&[
            "focal_length",
            "aperture",
            "focus_distance",
            "bokeh_blades",
            "motion_blur",
            "vignette",
            "chromatic_aberration",
            "lens_dirt_intensity",
            "lens_dirt_texture",
        ]),
        folded: true,
    },
    Section { title: "Quality", kind: ENVIRONMENT, of: Of::Rest, folded: true },
];

/// What the large weather control goes through, evenly spread: wind, clouds, rain or snow, and thunder.
const STATIONS: [(&str, [f32; 4]); 4] = [
    ("Clear", [0.1, 0.1, 0.0, 0.0]),
    ("Cloudy", [0.25, 0.75, 0.0, 0.0]),
    ("Rain", [0.35, 0.9, 0.5, 0.0]),
    ("Storm", [0.95, 1.0, 0.95, 0.8]),
];

/// The fields that it changes. Below 0 degrees what falls is snow, and there is no thunder.
const WEATHER: [&str; 5] = ["wind.strength", "weather.clouds", "weather.rain", "weather.snow", "weather.thunder"];

fn weather_at(share: f32, freezes: bool) -> [f32; 5] {
    let along = share.clamp(0.0, 1.0) * (STATIONS.len() - 1) as f32;
    let first = (along as usize).min(STATIONS.len() - 2);
    let (from, to) = (STATIONS[first].1, STATIONS[first + 1].1);
    let [wind, clouds, falls, thunder] = std::array::from_fn(|at| {
        let value = from[at] + (to[at] - from[at]) * (along - first as f32);
        (value * 100.0).round() / 100.0
    });
    if freezes { [wind, clouds, 0.0, falls, 0.0] } else { [wind, clouds, falls, 0.0, thunder] }
}

/// Where the control stands for a weather, and whether that weather is one it gives.
fn share_of(weather: [f32; 5], freezes: bool) -> (f32, bool) {
    let off = |share: f32| {
        let there = weather_at(share, freezes);
        weather.iter().zip(there).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    };
    let shares = (0..=100).map(|percent| percent as f32 / 100.0);
    let (share, off) = shares.map(|share| (share, off(share))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or_default();
    (share, off <= 0.02)
}

/// The heading of the weathers in the menu for new entities.
pub(super) const WEATHER_MENU: &str = "Weather";

/// Weathers to begin with, by name and with their fields. Rain and snow fall around whoever looks, so none has a place.
pub(super) const WEATHERS: &[(&str, &[(&str, &str)])] = &[
    ("Wind", &[("wind.strength", "0.3"), ("weather.clouds", "0.3")]),
    ("Rain", &[("wind.strength", "0.3"), ("weather.clouds", "0.9"), ("weather.rain", "0.6")]),
    // Above 0 degrees it would melt.
    (
        "Snow",
        &[("wind.strength", "0.15"), ("weather.clouds", "0.8"), ("weather.snow", "0.5"), ("weather.temperature", "-4")],
    ),
];

/// The heading of the volumes in the menu for new entities.
pub(super) const VOLUME_MENU: &str = "Environment volume";

/// A place with fog and colors of its own to begin with.
pub(super) struct ReadyVolume {
    pub name: &'static str,
    /// What its preset is called in a project.
    preset: &'static str,
    text: &'static str,
    /// In metres. It stands on the ground.
    size: Vec3,
    /// So many metres around it the fog and the colors fade in.
    blend: f32,
}

macro_rules! volume {
    ($name:literal, $preset:literal, $size:expr, $blend:literal) => {
        ReadyVolume {
            name: $name,
            preset: $preset,
            text: include_str!(concat!("../../assets/environments/places/", $preset, ".environment.hor")),
            size: Vec3::from_array($size),
            blend: $blend,
        }
    };
}

pub(super) const VOLUMES: [ReadyVolume; 4] = [
    volume!("Dark cellar", "dark_cellar", [10.0, 4.0, 10.0], 1.5),
    volume!("Misty hollow", "misty_hollow", [24.0, 4.0, 24.0], 6.0),
    volume!("Warm hall", "warm_hall", [14.0, 6.0, 10.0], 2.0),
    volume!("Ice cave", "ice_cave", [16.0, 8.0, 16.0], 3.0),
];

/// What a look sets, in the order of the numbers in [`LOOKS`].
const LOOK: [&str; 4] = ["grading.saturation", "grading.contrast", "grading.white_temperature", "grading.white_tint"];

/// Ways to grade the colors, to begin with one. A look of one's own is a LUT.
const LOOKS: [(&str, [f32; 4]); 5] = [
    ("Neutral", [1.0, 1.0, 6_500.0, 0.0]),
    ("Warm", [1.05, 1.04, 7_400.0, 0.02]),
    ("Cool", [0.95, 1.06, 5_600.0, 0.0]),
    ("Bleached", [0.6, 1.15, 6_200.0, 0.0]),
    ("Faded", [0.7, 0.9, 7_000.0, 0.05]),
];

/// Hours as a clock shows them.
fn clock(hours: f32) -> String {
    let minutes = (hours * 60.0).round() as u32 % (24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// A preset as the tab shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chip {
    title: String,
    hint: Rc<str>,
    /// None for one that can't be read.
    sky: Option<Sky>,
}

/// The large controls at the top of the tab.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Control {
    /// The presets, and which of them the scene looks like.
    Presets(Rc<[Chip]>, Option<usize>),
    /// The time of day, if the scene has one.
    Time(Option<f32>),
    /// How far the weather is from clear to a storm, and whether it is one that the control gives.
    Weather(f32, bool),
    /// Which of the looks the scene has.
    Looks(Option<usize>),
    /// What there is to do when the scene has no environment.
    Add,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Press {
    /// Brings the tab to the front, or the Inspector.
    Show(bool),
    Time,
    /// Takes the time of day out.
    NoTime,
    Weather,
    Look(usize),
    Preset(usize),
    /// Asks for the name of a new preset.
    SavePreset,
    Add,
    /// Copies the line below the controls.
    Copy,
}

const PRESETS_IN_A_ROW: usize = 4;
/// From a row of presets to the next one, and how high the sky of one is.
const PRESET: (f32, f32) = (72.0, 48.0);
/// How high the time of day, the weather and the looks are.
const TIME_HIGH: f32 = 110.0;
const WEATHER_HIGH: f32 = 80.0;
/// The bar with the hours.
const HOURS: f32 = 26.0;
/// The field with the time.
const CLOCK: f32 = 62.0;

/// So long the pointer rests on a preset before the viewport shows it. Who goes past them sees no flicker.
const REST: Duration = Duration::from_millis(140);

impl Control {
    pub fn height(&self) -> f32 {
        match self {
            // The last card makes a new one.
            Self::Presets(chips, _) => space::GAP + (chips.len() + 1).div_ceil(PRESETS_IN_A_ROW) as f32 * PRESET.0 + space::TIGHT,
            Self::Time(_) => TIME_HIGH,
            Self::Weather(..) => WEATHER_HIGH,
            Self::Looks(_) => height::BUTTON + space::INNER,
            Self::Add => height::HEAD + height::BUTTON + space::EDGE,
        }
    }

    /// Where the pointer pulls, of what is pressed: from the first to the last place of a control.
    fn bar(press: Press, region: Rect) -> Rect {
        match press {
            Press::Weather => {
                let half = region.width / STATIONS.len() as f32 * 0.5;
                Rect::new(region.x + half, region.y, region.width - half * 2.0, region.height)
            }
            _ => region,
        }
    }

    pub fn paint(
        &self,
        (canvas, font, t): (&mut Canvas, &Font, &Theme),
        area: Rect,
        clip: Rect,
        pointer: Option<Vec2>,
        hits: &mut Vec<Region>,
    ) {
        let mut press = |rect: Rect, press: Press, hint: &'static str| {
            if let Some(rect) = rect.intersection(clip) {
                hits.push(Region::new(rect, Hit::Environment(press), hint));
            }
        };
        let over = |rect: Rect| State::over(pointer.is_some_and(|point| rect.contains(point) && clip.contains(point)));
        // Its name at the left of a line, and what holds at the right.
        let head = Rect::new(area.x, area.y + space::GAP, area.width, height::BUTTON);
        match *self {
            Self::Presets(ref chips, now) => {
                let step = (area.width + space::NEAR) / PRESETS_IN_A_ROW as f32;
                let card = |at: usize| {
                    let (x, y) = ((at % PRESETS_IN_A_ROW) as f32 * step, (at / PRESETS_IN_A_ROW) as f32 * PRESET.0);
                    Rect::new(area.x + x, area.y + space::GAP + y, step - space::NEAR, PRESET.1)
                };
                let below = |sky: Rect| Rect::new(sky.x, sky.bottom(), sky.width, height::BADGE);
                let new = card(chips.len());
                let state = over(new);
                if state == State::Over {
                    canvas.rounded_rect(new, corner::BUTTON, t.card());
                }
                canvas.stroke_rect(new, corner::BUTTON, line::THIN, t.line());
                parts::sign(canvas, new, Icon::Add, icon::USUAL, if state == State::Over { t.ink() } else { t.quiet() });
                parts::word_in_middle(canvas, font, below(new), "Save", text::SMALL, t.quiet());
                press(new, Press::SavePreset, "Makes a preset of the environment that the scene has now. Scripts can go over to it");
                for (at, chip) in chips.iter().enumerate() {
                    let sky = card(at);
                    let whole = Rect { height: PRESET.1 + height::BADGE, ..sky };
                    // A long list is painted in every frame that is drawn.
                    let Some(seen) = whole.intersection(clip) else { continue };
                    match chip.sky {
                        Some(look) => presets3d::paint_sky(canvas, sky, look, t.panel()),
                        None => {
                            canvas.rounded_rect(sky, corner::BUTTON, t.field());
                            canvas.stroke_rect(sky, corner::BUTTON, line::THIN, t.wrong());
                            parts::sign(canvas, sky, Icon::Warning, icon::USUAL, t.wrong());
                        }
                    }
                    let is_now = now == Some(at);
                    if is_now {
                        canvas.stroke_rect(sky, corner::BUTTON, line::MARK, t.accent);
                    }
                    let ink = if is_now { t.chosen_ink() } else if over(whole) == State::Over { t.ink() } else { t.quiet() };
                    parts::word_in_middle(canvas, font, below(sky), &chip.title, text::SMALL, ink);
                    hits.push(Region::new(seen, Hit::Environment(Press::Preset(at)), Rc::clone(&chip.hint)));
                }
            }
            Self::Time(hours) => {
                parts::rule(canvas, t, clip.x, area.y, clip.width);
                let end = parts::word(canvas, font, head, "Time of day", text::NAME, t.ink());
                let time = Rect::new(head.right() - CLOCK, head.center().y - height::CHIP * 0.5, CLOCK, height::CHIP);
                if let Some(hours) = hours {
                    parts::field(canvas, t, time, true, State::Rest);
                    parts::word_in_middle(canvas, font, time, &clock(hours), text::NAME, t.ink());
                    let none = Rect::new(time.x - height::BUTTON, head.y, height::BUTTON, height::BUTTON);
                    parts::sign(canvas, none, Icon::Close, icon::USUAL, if over(none) == State::Over { t.ink() } else { t.quiet() });
                    press(none, Press::NoTime, "Takes the time of day out. The scene's DirectionalLight3D is its sun again");
                } else {
                    parts::word_at_end(canvas, font, Rect::new(end, head.y, head.right() - end, head.height), "Not set", text::SIDE, t.quiet());
                }
                let bar = Rect::new(area.x, head.bottom() + space::NEAR, area.width, HOURS);
                const PARTS: usize = 48;
                let wide = bar.width / PARTS as f32;
                canvas.clipped(bar, |canvas| {
                    for at in 0..PARTS {
                        let ink = |at: usize| sky_at(at as f32 * 24.0 / PARTS as f32).with_alpha(if hours.is_some() { 1.0 } else { 0.35 });
                        canvas.gradient(Rect::new(bar.x + at as f32 * wide, bar.y, wide, bar.height), 0.0, ink(at), ink(at + 1), true);
                    }
                });
                if let Some(hours) = hours {
                    let x = bar.x + bar.width * (hours / 24.0).clamp(0.0, 1.0);
                    let knob = Rect::new(x - line::MARK, bar.y - line::MARK, line::MARK * 2.0, bar.height + line::MARK * 2.0);
                    canvas.rounded_rect(knob.expand(line::THIN), line::MARK, t.shade());
                    canvas.rounded_rect(knob, line::MARK, t.knob());
                }
                for hour in [0, 6, 12, 18, 24] {
                    let name = hour.to_string();
                    let x = bar.x + (bar.width - font.measure(&name, text::SMALL).x) * hour as f32 / 24.0;
                    canvas.text(font, &name, Vec2::new(x, bar.bottom() + space::NEAR), text::SMALL, t.quiet());
                }
                press(bar, Press::Time, "Puts sun, moon and stars where they are at that hour");
            }
            Self::Weather(share, is_one_of_it) => {
                parts::rule(canvas, t, clip.x, area.y, clip.width);
                let head = Rect::new(head.x, area.y + space::TIGHT, head.width, height::BUTTON);
                let end = parts::word(canvas, font, head, "Weather", text::NAME, t.ink());
                let along = share * (STATIONS.len() - 1) as f32;
                let is_between = (along - along.round()).abs() > 0.08;
                let says = match (is_one_of_it, is_between) {
                    (false, _) => "Custom".to_owned(),
                    (true, true) => format!("{} to {}", STATIONS[along as usize].0, STATIONS[along as usize + 1].0),
                    (true, false) => String::new(),
                };
                parts::word_at_end(canvas, font, Rect::new(end, head.y, head.right() - end, head.height), &says, text::SIDE, t.quiet());
                let track = Rect::new(area.x, head.bottom() + space::TIGHT, area.width, height::BUTTON - line::MARK);
                let names = STATIONS.map(|(name, _)| name);
                parts::segments(canvas, font, t, track, &names, is_one_of_it.then_some(along), pointer);
                let hint = "From a clear day to a storm: wind, clouds, rain and thunder together. Pull for what is in between. Below 0 \u{b0}C it snows";
                press(track, Press::Weather, hint);
            }
            Self::Looks(now) => {
                let track = Rect::new(area.x, area.y, area.width, height::BUTTON - line::MARK);
                parts::segments(canvas, font, t, track, &LOOKS.map(|(name, _)| name), now.map(|at| at as f32), pointer);
                let wide = track.width / LOOKS.len() as f32;
                for at in 0..LOOKS.len() {
                    let one = Rect::new(track.x + at as f32 * wide, track.y, wide, track.height);
                    press(one, Press::Look(at), "Sets saturation, contrast and white balance of the color grading");
                }
            }
            Self::Add => {
                parts::word(canvas, font, head, "This scene has no environment", text::NAME, t.quiet());
                let button = Rect::new(area.x, area.y + height::HEAD, area.width, height::BUTTON);
                parts::button(canvas, font, t, button, Face::text("Add Environment"), Weight::Main, over(button));
                press(button, Press::Add, "Adds an entity with an Environment3D");
            }
        }
    }
}

/// What was changed last in the tab, whose line for a script stands below it.
#[derive(Clone, Debug, PartialEq)]
enum Changed {
    Field(Rc<str>, Property),
    Time,
    Weather,
    Look,
    /// The name of a preset that the scene got.
    Preset(String),
}

/// The preset that the pointer rests on, and since when.
#[derive(Clone, Copy, Debug)]
struct Resting {
    at: usize,
    since: Instant,
    /// It was pressed, so the scene has it. An undo is seen, though the pointer is still there.
    is_taken: bool,
}

struct Built {
    revision: u64,
    presets: Presets,
    folded: HashSet<usize>,
    filter: String,
    items: Rc<[Item]>,
}

pub(super) struct EnvironmentTab {
    /// Whether it is shown in place of the Inspector.
    pub is_in_front: bool,
    folded: HashSet<usize>,
    pub scroll: f32,
    pub overflow: Cell<f32>,
    changed: Option<Changed>,
    resting: Option<Resting>,
    built: RefCell<Option<Built>>,
}

impl Default for EnvironmentTab {
    fn default() -> Self {
        Self {
            is_in_front: false,
            folded: (0..SECTIONS.len()).filter(|at| SECTIONS[*at].folded).collect(),
            scroll: 0.0,
            overflow: Cell::default(),
            changed: None,
            resting: None,
            built: RefCell::default(),
        }
    }
}

/// The entity whose component of a kind counts in the scene, and which of its components that is. One that is switched off counts
/// only when there is no other.
fn find(doc: &Document, kind: &str) -> Option<(usize, usize)> {
    let mut found = doc.entities.iter().enumerate().filter_map(|(id, node)| {
        Some((id, node.components.iter().position(|component| component.kind == kind)?))
    });
    let first = found.next()?;
    let is_on = |id: usize| doc.entities[id].visible(&doc.source);
    if is_on(first.0) { Some(first) } else { found.find(|(id, _)| is_on(*id)).or(Some(first)) }
}

/// The entity that has the environment of the scene.
pub(super) fn entity(doc: &Document) -> Option<usize> {
    find(doc, ENVIRONMENT).map(|(id, _)| id)
}

/// Gives the scene one of [`WEATHERS`]. It goes into the environment that is there, or else into a new one. Nothing if there is
/// no weather of that name.
pub(super) fn add_weather(doc: &mut Document, name: &str) -> Option<Result<(), String>> {
    let (_, fields) = WEATHERS.iter().find(|(known, _)| *known == name)?;
    let Some(place) = find(doc, ENVIRONMENT) else {
        let fields = entries_of(fields.iter().map(|(key, value)| (*key, (*value).to_owned())).collect(), true);
        return Some(doc.create_with("Environment", Vec3::ZERO, None, &[(ENVIRONMENT, fields)]));
    };
    // Snow that lies where it is to rain now would be of the weather before.
    let gone = ["weather.rain", "weather.snow", "weather.thunder", "weather.temperature"].into_iter().filter_map(|key| {
        let plain = schema3d::field(ENVIRONMENT, key, |field| field.value.clone())?;
        let is_other = !fields.iter().any(|(known, _)| *known == key) && raw(doc, place, key)? != plain;
        is_other.then(|| (key.to_owned(), plain))
    });
    let values = fields.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).chain(gone).collect();
    Some(doc.write_fields(place.0, Some(place.1), values))
}

/// What a field of a component is, in the file or by itself.
fn raw(doc: &Document, (id, component): (usize, usize), key: &str) -> Option<String> {
    let part = &doc.entities[id].components[component];
    let written = field_value(&part.fields, &doc.source, &[key]).map(str::to_owned);
    written.or_else(|| schema3d::field(&part.kind, key, |field| field.value.clone()))
}

fn numbers<const N: usize>(doc: &Document, place: (usize, usize), keys: [&str; N]) -> [f32; N] {
    keys.map(|key| raw(doc, place, key).and_then(|raw| measure(&raw).map(|(value, _)| value)).unwrap_or(f32::NAN))
}

fn freezes(doc: &Document, place: (usize, usize)) -> bool {
    numbers(doc, place, ["weather.temperature"])[0] < 0.0
}

/// How a script sets a field of a component of the tab. Nothing for one that has no name there.
fn script_line(kind: &str, key: &str, raw: &str) -> Option<String> {
    let root = match kind {
        ENVIRONMENT => "environment",
        CAMERA => "camera",
        _ => return None,
    };
    Some(format!("{root}.{key} = {raw};"))
}

/// The same line in the component of a scene.
fn scene_line(key: &str, raw: &str) -> String {
    match key.split_once('.') {
        Some((group, name)) => format!("{group}: {{ {name}: {raw} }},"),
        None => format!("{key}: {raw},"),
    }
}

impl EnvironmentTab {
    pub fn fold(&mut self, at: usize) {
        if !self.folded.remove(&at) {
            self.folded.insert(at);
        }
    }

    /// Goes along with the pointer, which is over a preset or over none. When to look again, if it has only just come there.
    pub fn rest_on(&mut self, preset: Option<usize>) -> Option<f32> {
        if self.resting.map(|resting| resting.at) != preset {
            self.resting = preset.map(|at| Resting { at, since: Instant::now(), is_taken: false });
        }
        let resting = self.resting.filter(|resting| !resting.is_taken)?;
        REST.checked_sub(resting.since.elapsed()).map(|left| left.as_secs_f32().max(0.01))
    }

    /// The preset that the viewport shows in place of the scene's own environment.
    fn tried(&self) -> Option<usize> {
        self.resting.filter(|resting| !resting.is_taken && resting.since.elapsed() >= REST).map(|resting| resting.at)
    }

    fn items(&self, inspector: &Inspector, doc: &Document, root: Option<&Path>, presets: &Presets) -> Rc<[Item]> {
        if let Some(built) = &*self.built.borrow()
            && (built.revision, &built.folded, &built.filter) == (doc.revision(), &self.folded, &inspector.filter)
            && built.presets.is(presets)
        {
            return Rc::clone(&built.items);
        }
        let mut items = self.build(inspector, doc, root, presets);
        if !inspector.filter.trim().is_empty() {
            inspector::leave_found(&mut items, &inspector.filter);
        }
        let items: Rc<[Item]> = items.into();
        *self.built.borrow_mut() = Some(Built {
            revision: doc.revision(),
            presets: presets.clone(),
            folded: self.folded.clone(),
            filter: inspector.filter.clone(),
            items: Rc::clone(&items),
        });
        items
    }

    fn build(&self, inspector: &Inspector, doc: &Document, root: Option<&Path>, presets: &Presets) -> Vec<Item> {
        let Some(place) = find(doc, ENVIRONMENT) else { return vec![Item::Control(Control::Add)] };
        let (share, is_one_of_it) = share_of(numbers(doc, place, WEATHER), freezes(doc, place));
        let look = numbers(doc, place, LOOK);
        let is_near = |(a, b): (&f32, &f32)| (a - b).abs() <= b.abs().max(1.0) * 0.001;
        let now = LOOKS.iter().position(|(_, values)| look.iter().zip(values).all(is_near));
        let time = numbers(doc, place, [TIME])[0];
        let has_time = !time.is_nan();
        let chip = |preset: &Preset| {
            let title = preset.title();
            let hint = match (&preset.wrong, &preset.path) {
                (Some(why), _) => why.clone(),
                (None, Some(_)) => format!("{title}. {}\n\nOf this project. Click to give it to the scene.", preset.about),
                (None, None) => format!("{title}. {}\n\nClick to give it to the scene.", preset.about),
            };
            Chip { title, hint: hint.into(), sky: preset.wrong.is_none().then(|| preset.sky()) }
        };
        let worn = presets.iter().position(|preset| preset.is_worn(|field| raw(doc, place, field)));
        let controls = [
            Control::Presets(presets.iter().map(chip).collect(), worn),
            Control::Time(has_time.then_some(time)),
            Control::Weather(share, is_one_of_it),
        ];
        let mut items: Vec<_> = controls.into_iter().map(Item::Control).collect();
        for (at, section) in SECTIONS.iter().enumerate() {
            let Some((id, component)) = find(doc, section.kind) else { continue };
            // With a time of day the sun is that of the sky, and the light in the scene doesn't shine.
            if section.kind == SUN && has_time {
                continue;
            }
            let mut lines = Vec::new();
            if section.title == GRADING {
                lines.push(Item::Control(Control::Looks(now)));
            }
            let fields = schema3d::fields(section.kind);
            let all = || fields.iter().flat_map(|fields| fields.iter());
            let line = |property: Property, raw: &str| {
                inspector.field((doc, id, root), section.kind, Property { entity: Some(id), ..property }, raw)
            };
            let known = |field: &schema3d::Field| {
                let raw = raw(doc, (id, component), &field.name).unwrap_or_default();
                line(inspector::known_property(component, section.kind, field, &raw), &raw)
            };
            match section.of {
                Of::Group(group) => {
                    let is_in = |name: &str| name.strip_prefix(group).is_some_and(|rest| rest.starts_with('.'));
                    let counts = |name: &str| has_time || !name.starts_with("sky.sun_");
                    lines.extend(all().filter(|field| is_in(&field.name) && counts(&field.name)).map(known));
                }
                Of::Rest => {
                    let is_rest = |name: &str| !name.contains('.') && !DAY.contains(&name);
                    lines.extend(all().filter(|field| is_rest(&field.name)).map(known));
                }
                Of::Named(names) => lines.extend(names.iter().map(|name| match all().find(|field| field.name == *name) {
                    Some(field) => known(field),
                    // One of the entity itself, which is where the sun stands in the sky.
                    None => {
                        let raw = inspector::value(doc, id, &Property::new(None, name, "(0, 0, 0)"));
                        line(Property::new(None, name, &raw), &raw)
                    }
                })),
            }
            // What is folded can be found as well.
            let is_open = !inspector.filter.trim().is_empty() || !self.folded.contains(&at);
            let says = match section.title {
                _ if is_open => "".into(),
                GRADING if let Some(now) = now => LOOKS[now].0.into(),
                "Fog" if numbers(doc, place, ["fog.density"]) == [0.0] => "Off".into(),
                _ => inspector::summary(&lines).into(),
            };
            items.push(Item::Section { fold: FOLDS + at, title: section.title.into(), says, more: section.kind.into(), is_open, remove: None });
            if is_open {
                items.append(&mut lines);
            }
        }
        items
    }

    /// The lines that make a script do what was changed last.
    fn lines(&self, doc: &Document) -> Vec<String> {
        let all = |keys: &[&str]| {
            let place = find(doc, ENVIRONMENT);
            let line = |key: &&str| script_line(ENVIRONMENT, key, &raw(doc, place?, key)?);
            keys.iter().filter_map(line).collect()
        };
        match &self.changed {
            None => vec![],
            Some(Changed::Field(kind, property)) => {
                let is_there = property.entity.is_some_and(|id| {
                    let node = doc.entities.get(id);
                    node.zip(property.component).is_some_and(|(node, at)| node.components.get(at).is_some_and(|part| part.kind == **kind))
                });
                let raw = is_there.then(|| inspector::value(doc, property.entity.unwrap_or_default(), property));
                raw.and_then(|raw| script_line(kind, &property.key, &raw)).into_iter().collect()
            }
            Some(Changed::Time) => all(&[TIME]),
            Some(Changed::Look) => all(&LOOK),
            Some(Changed::Preset(name)) => vec![format!("environment.blend_to(environments.{name}, 20s);")],
            // All of it at once, over a time.
            Some(Changed::Weather) => {
                let Some(place) = find(doc, ENVIRONMENT) else { return vec![] };
                let [wind, clouds, rain, snow, thunder] = numbers(doc, place, WEATHER);
                let falls = if freezes(doc, place) { format!("snow: {snow}") } else { format!("rain: {rain}, thunder: {thunder}") };
                vec![format!("weather.change(wind: {wind}, clouds: {clouds}, {falls}, time: 20s);")]
            }
        }
    }
}

impl EngineWorkspaceView {
    /// Whether the tab is what stands at the right.
    pub(super) fn shows_environment(&self) -> bool {
        self.environment.is_in_front && self.is_3d() && self.document.is_some()
    }

    /// Whose field a property is: that of the entity it names, or else that of the chosen one.
    pub(super) fn owner(&self, property: &Property) -> Option<usize> {
        match property.entity {
            Some(id) => self.document.as_ref()?.entities.get(id).map(|_| id),
            None => self.selected(),
        }
    }

    /// How far the pane at the right is scrolled, and how far that can go.
    pub(super) fn side_scroll(&mut self) -> (&mut f32, f32) {
        if self.shows_environment() {
            let most = self.environment.overflow.get();
            (&mut self.environment.scroll, most)
        } else {
            let most = self.inspector.overflow.get();
            (&mut self.inspector.scroll, most)
        }
    }

    pub(super) fn paint_environment(&self, ctx: &mut Paint<'_>, bounds: Rect, hits: &mut Vec<Region>) {
        let t = ctx.theme;
        ctx.canvas.fill_rect(bounds, t.panel());
        let Some(doc) = &self.document else { return };
        let items = self.environment.items(&self.inspector, doc, self.project.as_deref(), &self.names.index.presets);
        let foot = height::BUTTON + space::EDGE * 2.0;
        let room = self.side_room(bounds);
        let clip = Rect { height: (room.height - foot).max(0.0), ..room };
        let end = inspector::paint_items(ctx, clip, self.environment.scroll, &items, &self.thumbs, self.pointer(), hits);
        self.environment.overflow.set((end + self.environment.scroll - clip.bottom()).max(0.0));
        // What a script writes for what was changed last.
        parts::rule(ctx.canvas, t, bounds.x, clip.bottom(), bounds.width);
        let row = Rect::new(bounds.x + space::EDGE, clip.bottom() + space::EDGE, bounds.width - space::EDGE * 2.0, height::BUTTON);
        let lines = self.environment.lines(doc);
        let (text, ink) = match &*lines {
            [] => ("Change something to see its line for a script".to_owned(), t.quiet()),
            [line] => (line.clone(), t.ink()),
            [line, more @ ..] => (format!("{line} (+{})", more.len()), t.ink()),
        };
        let state = State::over(!lines.is_empty() && self.pointer().is_some_and(|point| row.contains(point)));
        parts::field(ctx.canvas, t, row, true, state);
        let inside = Rect::new(row.x + space::INNER, row.y, row.width - space::INNER * 2.0, row.height);
        parts::word(ctx.canvas, ctx.font, inside, &text, text::SIDE, ink);
        if !lines.is_empty() {
            let is_missing = self.preset_to_bring().is_some();
            let more = if is_missing { "Click to copy. The preset goes into the project with it." } else { "Click to copy." };
            hits.push(Region::new(row, Hit::Environment(Press::Copy), format!("{}\n\n{more}", lines.join("\n"))));
        }
    }

    /// Whether there is a line to search the values in.
    fn finds_values(&self) -> bool {
        !self.inspector.filter.is_empty() || self.edit.as_ref().is_some_and(|editor| matches!(editor.kind, Edit::Values))
    }

    /// Where the lines of the pane at the right stand, below its titles and the search.
    pub(super) fn side_room(&self, bounds: Rect) -> Rect {
        let above = height::HEAD + if self.finds_values() { height::BUTTON + space::INNER * 2.0 } else { 0.0 };
        Rect::new(bounds.x, bounds.y + above, bounds.width, (bounds.height - above).max(0.0))
    }

    /// The button at the right of the titles, and the search below them while there is one.
    fn paint_find(&self, ctx: &mut Paint<'_>, head: Rect, hits: &mut Vec<Region>) {
        const HINT: &str = "Search the values by their names";
        if !self.shows_environment() && self.selected().is_none() && !self.finds_values() {
            return;
        }
        let t = ctx.theme;
        if self.finds_values() {
            let field = Rect::new(head.x + space::EDGE, head.bottom() + space::INNER, head.width - space::EDGE * 2.0, height::BUTTON);
            let said = (&*self.inspector.filter, "Search properties", true);
            let (typed, close) = parts::search(ctx.canvas, ctx.font, t, field, said, self.pointer());
            hits.push(Region::new(typed, Hit::FindValues, HINT));
            hits.extend(close.map(|close| Region::new(close, Hit::EndFindValues, "End the search")));
            return;
        }
        let find = Rect::new(head.right() - height::BUTTON - space::NEAR, head.center().y - height::BUTTON * 0.5, height::BUTTON, height::BUTTON);
        let state = State::over(self.pointer().is_some_and(|point| find.contains(point)));
        parts::button(ctx.canvas, ctx.font, t, find, Face::icon(Icon::Search), Weight::Plain, state);
        hits.push(Region::new(find, Hit::FindValues, HINT));
    }

    /// The titles above the pane at the right, of which one is in front. A 2D scene has no environment, so it has only one.
    pub(super) fn paint_side_tabs(&self, ctx: &mut Paint<'_>, bounds: Rect, hits: &mut Vec<Region>) {
        let t = ctx.theme;
        let head = Rect::new(bounds.x, bounds.y, bounds.width, height::HEAD);
        let mut x = head.x + space::EDGE;
        self.paint_find(ctx, head, hits);
        if !self.is_3d() || self.document.is_none() {
            let title = Rect::new(x, head.y, head.width - space::EDGE * 2.0, head.height);
            parts::word(ctx.canvas, parts::bold(), title, "Inspector", text::NAME, t.ink());
            return;
        }
        parts::rule(ctx.canvas, t, head.x, head.bottom() - line::THIN, head.width);
        let in_front = self.shows_environment();
        for (name, is_environment, hint) in [
            ("Inspector", false, "What is selected"),
            ("Environment", true, "Weather, light, wind, fog, exposure and the look of the camera of the whole scene"),
        ] {
            let tab = Rect::new(x, head.y, parts::tab_width(name), head.height);
            let state = State::over(self.pointer().is_some_and(|point| tab.contains(point)));
            ctx.canvas.clipped(head, |canvas| parts::tab(canvas, ctx.font, t, tab, name, in_front == is_environment, true, state));
            if let Some(area) = tab.expand(space::NEAR).intersection(head) {
                hits.push(Region::new(area, Hit::Environment(Press::Show(is_environment)), hint));
            }
            x = tab.right() + space::STEP;
        }
    }

    /// Handles a press in the tab. Answers with what goes to the clipboard.
    pub(super) fn press_environment(&mut self, press: Press, x: f32) -> Option<String> {
        match press {
            Press::Show(is_in_front) => {
                self.environment.is_in_front = is_in_front;
                (self.popup, self.edit, self.popover) = (None, None, None);
            }
            Press::NoTime => {
                let place = find(self.document.as_ref()?, ENVIRONMENT)?;
                let result = self.document.as_mut()?.reset_field(place.0, Some(place.1), TIME);
                self.result(result);
            }
            Press::Time | Press::Weather => {
                let bar = self.hits.borrow().iter().rfind(|region| region.hit == Hit::Environment(press)).map(|region| region.area)?;
                let before = self.document.as_ref()?.source.clone();
                self.drag = Some(Drag::Environment { control: press, bar: Control::bar(press, bar), before });
                self.slide_environment(x);
            }
            Press::Look(at) => {
                let values = LOOK.iter().zip(LOOKS[at].1).map(|(key, value)| (*key, value));
                let result = self.write_environment(values.collect(), true);
                self.result(result);
                self.environment.changed = Some(Changed::Look);
            }
            Press::Preset(at) => {
                let result = self.give_preset(at);
                self.result(result);
            }
            Press::SavePreset => self.begin_edit(Edit::Preset, String::new()),
            Press::Add => {
                let result = self.document.as_mut()?.create_3d(None, "Environment", Some((ENVIRONMENT, "")), Vec3::ZERO, None);
                self.result(result);
            }
            Press::Copy => {
                if let Some(preset) = self.preset_to_bring().cloned() {
                    let result = self.write_preset(&preset.name, preset.text);
                    self.result(result);
                }
                return Some(self.environment.lines(self.document.as_ref()?).join("\n"));
            }
        }
        None
    }

    /// Goes along with the pointer while it is over a preset. When to come back.
    pub(super) fn rest_on_preset(&mut self, over: Option<Hit>) -> Option<f32> {
        let over = over.filter(|_| self.drag.is_none() && self.edit.is_none());
        self.environment.rest_on(over.and_then(|hit| if let Hit::Environment(Press::Preset(at)) = hit { Some(at) } else { None }))
    }

    /// The preset that the viewport shows for as long as the pointer rests on it, and the entity that would get it.
    pub(super) fn preset_to_try(&self) -> Option<(usize, &Preset)> {
        let preset = self.names.index.presets.get(self.environment.tried().filter(|_| self.shows_environment())?)?;
        Some((entity(self.document.as_ref()?)?, preset)).filter(|_| preset.wrong.is_none())
    }

    /// Gives the scene the fields of a preset, as one step.
    fn give_preset(&mut self, at: usize) -> Result<(), String> {
        let Some(preset) = self.names.index.presets.get(at).cloned() else { return Ok(()) };
        if let Some(why) = preset.wrong {
            return Err(why);
        }
        let Some(doc) = &mut self.document else { return Ok(()) };
        let place = find(doc, ENVIRONMENT).ok_or("This scene has no environment")?;
        let is_new = |(name, value): &(String, String)| raw(doc, place, name).is_none_or(|now| now != *value);
        let fields: Vec<_> = preset.fields.into_iter().filter(is_new).collect();
        if !fields.is_empty() {
            doc.write_fields(place.0, Some(place.1), fields)?;
        }
        self.environment.changed = Some(Changed::Preset(preset.name));
        if let Some(resting) = &mut self.environment.resting {
            resting.is_taken = true;
        }
        Ok(())
    }

    /// The ready preset that the line below the tab names, when the project doesn't have it yet.
    fn preset_to_bring(&self) -> Option<&Preset> {
        let Some(Changed::Preset(name)) = &self.environment.changed else { return None };
        self.names.index.presets.iter().find(|preset| preset.name == *name && preset.path.is_none())
    }

    /// Makes a preset out of the environment of the scene. One of the project that is called like that gets the new values.
    pub(super) fn save_preset(&mut self, typed: &str) -> Result<(), String> {
        let name = presets3d::file_name(typed);
        if let Some(why) = why_no_name(&name) {
            return Err(why);
        }
        let doc = self.document.as_ref().ok_or("There is no scene.")?;
        let place = find(doc, ENVIRONMENT).ok_or("This scene has no environment.")?;
        let written = doc.entities[place.0].components[place.1].fields.iter().map(|field| field.name.clone());
        let mut keys: Vec<_> = presets3d::always().collect();
        for key in written.filter(|key| presets3d::can_have(key)) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        // The time of a scene without one is no time.
        let value = |key: &String| raw(doc, place, key).filter(|value| value != "none" && value != "null");
        let fields = keys.iter().filter_map(|key| Some((key.as_str(), value(key)?))).collect();
        let text = presets3d::text_of(&name, fields);
        self.write_preset(&name, text)?;
        self.environment.changed = Some(Changed::Preset(name));
        Ok(())
    }

    /// Makes one of [`VOLUMES`] with its foot at `at`. `false` when there is none of that name.
    pub(super) fn add_volume(&mut self, name: &str, at: Vec3) -> bool {
        let Some(ready) = VOLUMES.iter().find(|ready| ready.name == name) else { return false };
        let made = self.make_volume(ready, at);
        let new = made.as_ref().ok().copied();
        self.result(made.map(|_| ()));
        if new.is_some() {
            self.select(new);
        }
        true
    }

    /// Its preset comes into the project in the same step. One that the project has already stays as it is.
    fn make_volume(&mut self, ready: &ReadyVolume, at: Vec3) -> Result<usize, String> {
        let root = self.root.as_ref().ok_or("The fog and the colors of a volume are a file of a project, and none is open.")?;
        let there = self.names.index.presets.iter().find(|preset| preset.name == ready.preset).and_then(|preset| preset.path.clone());
        let path = there.unwrap_or_else(|| root.join(presets3d::FOLDER).join(format!("{}{}", ready.preset, presets3d::ENDING)));
        let file = quoted(&self.reference(&path));
        let is_new = !path.exists();
        let changes = is_new.then(|| FileChange { path, before: String::new(), after: ready.text.replace("\r\n", "\n") });
        let document = self.document.as_ref().ok_or("There is no scene.")?;
        // In a prefab it is below the root.
        let under = document.place_for(None);
        let name = document.free_name(under, ready.name);
        let Vec3 { x, y, z } = ready.size;
        let shape = vec!["shape: box".to_owned(), format!("size: ({x}, {y}, {z})"), format!("offset: (0, {}, 0)", y * 0.5), "sensor: true".to_owned()];
        let fields = vec![format!("preset: {file}"), format!("blend: {}", ready.blend)];
        self.write_with_files(changes.into_iter().collect(), |document| document.create_with(&name, at, None, &[(VOLUME, fields), ("Collider3D", shape)]))?;
        if is_new {
            self.refresh_files();
        }
        let entities = self.document.iter().flat_map(|document| document.entities.iter());
        entities.into_iter().position(|node| node.parent == under && node.name == name).ok_or_else(|| "The volume isn't there.".to_owned())
    }

    /// Writes the file of a preset, as a step that can be undone.
    fn write_preset(&mut self, name: &str, after: String) -> Result<(), String> {
        let root = self.root.clone().ok_or("A preset is a file of a project, and none is open.")?;
        let there = self.names.index.presets.iter().find(|preset| preset.name == name).and_then(|preset| preset.path.clone());
        let path = there.unwrap_or_else(|| root.join(presets3d::FOLDER).join(format!("{name}{}", presets3d::ENDING)));
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        if before != after {
            self.write_with_files(vec![FileChange { path, before, after }], |_| Ok(()))?;
            self.refresh_files();
        }
        Ok(())
    }

    /// Sets the time or the weather to where `x` is on its large control, as part of a drag.
    pub(super) fn slide_environment(&mut self, x: f32) {
        let Some(Drag::Environment { control, bar, .. }) = &self.drag else { return };
        let share = ((x - bar.x) / bar.width.max(1.0)).clamp(0.0, 1.0);
        let there = self.document.as_ref().and_then(|doc| Some((doc, find(doc, ENVIRONMENT)?)));
        let Some((doc, place)) = there else { return };
        let (values, changed) = if *control == Press::Time {
            // In steps of six minutes. At 24 it is midnight again, and the knob would be at the other end.
            (vec![(TIME, ((share * 240.0).round() / 10.0).min(23.9))], Changed::Time)
        } else {
            let values = weather_at((share * 100.0).round() / 100.0, freezes(doc, place));
            (WEATHER.into_iter().zip(values).collect(), Changed::Weather)
        };
        // It can't fail for numbers in a component that is there.
        _ = self.write_environment(values, false);
        self.environment.changed = Some(changed);
    }

    /// Gives fields of the environment numbers. One that has its number already isn't written.
    fn write_environment(&mut self, values: Vec<(&str, f32)>, record: bool) -> Result<(), String> {
        let Some(doc) = &mut self.document else { return Ok(()) };
        let place = find(doc, ENVIRONMENT).ok_or("This scene has no environment")?;
        let is_new = |(key, value): &(&str, f32)| numbers(doc, place, [*key])[0] != *value;
        let fields: Vec<_> = values.into_iter().filter(is_new).map(|(key, value)| (key.to_owned(), value.to_string())).collect();
        if fields.is_empty() {
            return Ok(());
        }
        doc.write_all(vec![(place.0, Write::Fields(Some(place.1), fields))], record)
    }

    /// Remembers whose line stands below the tab.
    pub(super) fn environment_changes(&mut self, property: &Property) {
        let kind = |id: usize| -> Option<Rc<str>> {
            Some(self.document.as_ref()?.entities.get(id)?.components.get(property.component?)?.kind.as_str().into())
        };
        if let Some(kind) = property.entity.and_then(kind) {
            self.environment.changed = Some(Changed::Field(kind, property.clone()));
        }
    }

    /// The line of a field for a script or for a scene, for what the environment has.
    pub(super) fn line_of(&self, property: &Property, for_script: bool) -> Option<String> {
        let (id, doc) = (self.owner(property)?, self.document.as_ref()?);
        let kind = &doc.entities[id].components.get(property.component?)?.kind;
        let raw = inspector::value(doc, id, property);
        let line = script_line(kind, &property.key, &raw);
        if for_script { line } else { line.map(|_| scene_line(&property.key, &raw)) }
    }

    /// Whether the file has a value for a field, so that it can go back to the one it has by itself.
    pub(super) fn is_written(&self, property: &Property) -> bool {
        let (Some(id), Some(doc), Some(at)) = (self.owner(property), &self.document, property.component) else { return false };
        field_value(&doc.entities[id].components[at].fields, &doc.source, &[&*property.key]).is_some()
    }

    pub(super) fn reset_field(&mut self, property: &Property) {
        let Some(id) = self.owner(property) else { return };
        let Some(doc) = &mut self.document else { return };
        let result = doc.reset_field(id, property.component, &property.key);
        self.result(result);
    }

    /// Whether the engine leaves this number open where a scene doesn't have it.
    pub(super) fn may_be_open(&self, id: usize, property: &Property) -> bool {
        let component = property.component.and_then(|at| self.document.as_ref()?.entities.get(id)?.components.get(at));
        let plain = component.and_then(|component| schema3d::field(&component.kind, &property.key, |field| field.value.clone()));
        plain.is_some_and(|plain| inspector::is_open(property, &plain))
    }
}

#[cfg(test)]
mod tests {
    use horizon::components3d::{AssetPath, EnvironmentPresets3D, EnvironmentVolume3D};
    use horizon::hidl::Value;
    use horizon_input::{InputEvent, MouseButton};

    use super::super::inspector::Kind;
    use super::super::script_saved_tests::Shown;
    use super::*;

    const SCENE: &str = "scene 3d\n\nentity Block {\n    position: (0, 0, 0),\n    PrototypeBlock3D block {},\n}\n\n\
        entity Sky {\n    position: (0, 0, 0),\n    Environment3D environment {\n        fog: { density: 0.01 },\n    },\n}\n\n\
        entity Sun {\n    position: (0, 0, 0),\n    rotation: (-48, 38, 0),\n    DirectionalLight3D light {},\n}\n\n\
        entity Eye {\n    position: (0, 2, 8),\n    Camera3D camera {},\n}\n";

    fn open() -> Shown {
        let mut shown = Shown::new(SCENE);
        let tab = shown.area(|hit| *hit == Hit::Environment(Press::Show(true))).center();
        shown.click(tab);
        assert!(shown.view().shows_environment());
        shown
    }

    fn drag(shown: &mut Shown, from: Vec2, to: Vec2) {
        shown.send(InputEvent::mouse(MouseButton::Left, true, from));
        shown.send(InputEvent::moved(to));
        shown.send(InputEvent::mouse(MouseButton::Left, false, to));
    }

    fn value(shown: &Shown, key: &str) -> f32 {
        let doc = shown.view().document.as_ref().unwrap();
        numbers(doc, find(doc, ENVIRONMENT).unwrap(), [key])[0]
    }

    #[test]
    fn the_weather_control_knows_where_it_stands() {
        for freezes in [false, true] {
            for percent in 0..=100 {
                let share = percent as f32 / 100.0;
                let (found, is_one_of_it) = share_of(weather_at(share, freezes), freezes);
                assert!(is_one_of_it && (found - share).abs() < 0.02, "{share} is taken for {found}");
            }
        }
        assert_eq!(weather_at(1.0, false), [0.95, 1.0, 0.95, 0.0, 0.8]);
        assert_eq!(weather_at(1.0, true), [0.95, 1.0, 0.0, 0.95, 0.0]);
        assert!(!share_of([0.0, 1.0, 0.0, 0.0, 1.0], false).1);
        // The ready storm is the one at its end.
        let storm = Presets::default().iter().find(|preset| preset.name == "storm").unwrap().clone();
        let of = |field: &str| storm.fields.iter().find(|(name, _)| name == field).unwrap().1.parse().unwrap();
        assert_eq!(share_of(WEATHER.map(of), false), (1.0, true));
    }

    #[test]
    fn every_slider_is_that_of_a_number_the_engine_has() {
        for (kind, fields) in SLIDERS {
            for (name, from, to, _) in *fields {
                let kind_of = schema3d::field(kind, name, |field| schema3d::editor(field.kind));
                assert_eq!(kind_of, Some(Kind::Number), "{kind}.{name}");
                assert!(from < to);
                let plain = schema3d::field(kind, name, |field| field.value.clone()).unwrap();
                // One that the engine leaves open has no place on a slider until it is set.
                let Some((plain, _)) = measure(&plain) else { continue };
                assert!((*from..=*to).contains(&plain), "{kind}.{name} is {plain} by itself");
            }
        }
        for section in SECTIONS {
            let fields = schema3d::fields(section.kind).unwrap();
            let has = |name: &str| fields.iter().any(|field| field.name == name);
            match section.of {
                Of::Group(group) => assert!(fields.iter().any(|field| field.name.starts_with(&format!("{group}."))), "{group}"),
                Of::Named(names) => names.iter().for_each(|name| assert!(*name == "rotation" || has(name), "{name}")),
                Of::Rest => {}
            }
        }
        assert!(WEATHER.iter().chain(&LOOK).all(|key| shown(ENVIRONMENT, key).is_some()));
    }

    #[test]
    fn a_share_is_shown_in_percent_and_the_wind_in_metres_a_second() {
        use horizon::render3d::wind::Wind;

        assert!((Wind::new(1.0, 0.0, 0.0).speed().length() - GALE).abs() < 1e-3, "the engine has another gale by now");
        let said = |raw: &str, unit: &str| in_unit(raw, unit).unwrap_or_default();
        assert_eq!([said("0.25", "%"), said("0.005", "%"), said("1.2", "%")], ["25", "0.5", "120"]);
        assert_eq!([said("0.1294", "m/s"), said("1", "m/s"), said("12", "h")], ["2.2", "17", ""]);
        for (typed, unit, wanted) in
            [("25", "%", "0.25"), ("7 %", "%", "0.07"), ("0.5%", "%", "0.005"), ("2.2 m/s", "m/s", "0.1294"), ("many", "%", "many"), ("12", "h", "12")]
        {
            assert_eq!(from_unit(typed, unit), wanted, "{typed} in {unit}");
        }
        assert_eq!(even(0.254, (0.0, 1.0), "%", false), 0.25);
        // What is shown is what is typed, and the scene has the number of the engine.
        let mut shown = open();
        let clouds = shown.field("weather.clouds");
        shown.click(Vec2::new(clouds.right() - 8.0, clouds.center().y));
        shown.type_in("40");
        shown.send(InputEvent::key(horizon_input::Key::Enter, true));
        assert!(shown.source().contains("clouds: 0.4"), "{}", shown.source());
    }

    #[test]
    fn a_search_leaves_the_values_that_have_the_words_also_in_folded_parts() {
        let mut shown = open();
        let keys = |shown: &Shown| -> Vec<String> {
            let hits = shown.view().hits.borrow();
            hits.iter().filter_map(|region| if let Hit::Property(property) = &region.hit { Some(property.key.to_string()) } else { None }).collect()
        };
        assert!(!keys(&shown).iter().any(|key| key.starts_with("bloom.")), "that part is folded");
        shown.click(shown.area(|hit| *hit == Hit::FindValues).center());
        shown.type_in("bloom");
        assert!(!keys(&shown).is_empty() && keys(&shown).iter().all(|key| key.starts_with("bloom.")), "{:?}", keys(&shown));
        shown.type_in(" thresh");
        assert_eq!(keys(&shown), ["bloom.threshold"]);
        shown.type_in("x");
        assert!(keys(&shown).is_empty());
        shown.click(shown.area(|hit| *hit == Hit::EndFindValues).center());
        assert!(shown.view().edit.is_none() && shown.view().inspector.filter.is_empty());
        assert!(keys(&shown).iter().any(|key| key == "weather.clouds"));
    }

    #[test]
    fn a_pull_at_the_weather_makes_a_storm_and_undo_takes_all_of_it_back() {
        let mut shown = open();
        let bar = Control::bar(Press::Weather, shown.area(|hit| *hit == Hit::Environment(Press::Weather)));
        drag(&mut shown, Vec2::new(bar.x, bar.center().y), Vec2::new(bar.right() + 40.0, bar.center().y));
        let source = shown.source();
        assert!(source.contains("fog: { density: 0.01 },"), "{source}");
        assert_eq!(WEATHER.map(|key| value(&shown, key)), weather_at(1.0, false), "{source}");
        assert_eq!(shown.view().selected(), Some(0), "the block is still what is chosen");
        let doc = shown.view().document.as_ref().unwrap();
        let line = shown.view().environment.lines(doc);
        assert_eq!(line, ["weather.change(wind: 0.95, clouds: 1, rain: 0.95, thunder: 0.8, time: 20s);"]);
        shown.view_mut().document.as_mut().unwrap().undo();
        assert_eq!(shown.source(), SCENE);
    }

    #[test]
    fn a_pull_at_the_time_moves_the_sun_of_the_sky_and_the_cross_gives_the_scene_its_own_back() {
        let mut shown = open();
        let has_sun = |shown: &mut Shown| {
            let (doc, view) = (shown.view().document.as_ref().unwrap().clone(), shown.view());
            let items = view.environment.items(&view.inspector, &doc, None, &Presets::default());
            items.iter().any(|item| matches!(item, Item::Section { title, .. } if title.contains("Sun")))
        };
        assert!(has_sun(&mut shown));
        let bar = shown.area(|hit| *hit == Hit::Environment(Press::Time));
        drag(&mut shown, bar.center(), Vec2::new(bar.x + bar.width * 0.775, bar.center().y));
        assert_eq!(value(&shown, TIME), 18.6, "{}", shown.source());
        let doc = shown.view().document.as_ref().unwrap();
        assert_eq!(shown.view().environment.lines(doc), ["environment.time_of_day = 18.6;"]);
        assert!(!has_sun(&mut shown), "that light doesn't shine now");
        let cross = shown.area(|hit| *hit == Hit::Environment(Press::NoTime)).center();
        shown.click(cross);
        assert_eq!(shown.source(), SCENE);
        assert_eq!([0.0, 6.55, 18.6, 23.999].map(clock), ["00:00", "06:33", "18:36", "00:00"]);
    }

    #[test]
    fn a_field_of_the_tab_is_that_of_the_environment_whatever_is_chosen() {
        let mut shown = open();
        let is_density = |hit: &Hit| matches!(hit, Hit::Property(property) if &*property.key == "fog.density");
        // It is further down than the tab reaches.
        while !shown.view().hits.borrow().iter().any(|region| is_density(&region.hit) && region.area.height > 20.0) {
            let (scroll, most) = shown.view_mut().side_scroll();
            assert!(*scroll < most, "it isn't in the tab");
            *scroll = (*scroll + 40.0).min(most);
            shown.frame();
        }
        let bar = inspector::slider(shown.area(is_density));
        let middle = Vec2::new(bar.center().x, bar.center().y);
        drag(&mut shown, middle, middle);
        assert_eq!(value(&shown, "fog.density"), 0.04, "{}", shown.source());
        assert!(shown.source().contains("fog: { density: 0.04 },"), "{}", shown.source());
        let view = shown.view();
        let Some(Hit::Property(property)) = view.hit(middle) else { panic!("no field there") };
        assert_eq!(view.line_of(&property, true).as_deref(), Some("environment.fog.density = 0.04;"));
        assert_eq!(view.line_of(&property, false).as_deref(), Some("fog: { density: 0.04 },"));
        assert_eq!(view.environment.lines(view.document.as_ref().unwrap()), ["environment.fog.density = 0.04;"]);
        assert!(view.is_written(&property));
        // The component stays when its last field goes back.
        shown.view_mut().reset_field(&property);
        shown.frame();
        let source = shown.source();
        assert!(source.contains("Environment3D environment {") && !source.contains("fog"), "{source}");
        assert_eq!(value(&shown, "fog.density"), 0.0);
    }

    #[test]
    fn looks_fold_and_the_menu_of_weathers_work_on_the_one_environment() {
        let mut shown = open();
        // The looks stand with the fields that they set.
        let grading = SECTIONS.iter().position(|section| section.title == GRADING).unwrap();
        shown.view_mut().environment.folded = (0..SECTIONS.len()).filter(|at| *at != grading).collect();
        shown.frame();
        let look = shown.area(|hit| *hit == Hit::Environment(Press::Look(3))).center();
        shown.click(look);
        assert_eq!(LOOK.map(|key| value(&shown, key)), LOOKS[3].1);
        let is_field = |hit: &Hit| matches!(hit, Hit::Property(property) if &*property.key == "sky.mode");
        let count = |shown: &Shown| shown.view().hits.borrow().iter().filter(|region| is_field(&region.hit)).count();
        assert_eq!(count(&shown), 0);
        let sky = SECTIONS.iter().position(|section| section.title == "Sky").unwrap();
        shown.view_mut().environment.fold(sky);
        // There is no room for all of it in this window.
        shown.view_mut().environment.folded.extend(0..sky);
        shown.frame();
        assert_eq!(count(&shown), 1);
        assert!(shown.view_mut().create_blocks("Weather: Snow"));
        assert_eq!((value(&shown, "weather.snow"), value(&shown, "weather.temperature")), (0.5, -4.0));
        assert!(shown.view_mut().create_blocks("Weather: Rain"));
        assert_eq!((value(&shown, "weather.snow"), value(&shown, "weather.temperature")), (0.0, 15.0));
        assert_eq!(shown.source().matches("Environment3D").count(), 1);
    }

    fn preset(shown: &Shown, name: &str) -> usize {
        shown.view().names.index.presets.iter().position(|preset| preset.name == name).expect("there is one")
    }

    #[test]
    fn a_preset_is_one_step_and_its_line_goes_over_to_it() {
        let mut shown = open();
        let storm = preset(&shown, "storm");
        let chip = shown.area(|hit| *hit == Hit::Environment(Press::Preset(storm))).center();
        shown.click(chip);
        assert_eq!((value(&shown, "weather.rain"), value(&shown, TIME)), (0.95, 15.5), "{}", shown.source());
        let source = shown.source();
        assert_eq!((source.matches("fog:").count(), value(&shown, "fog.density")), (1, 0.006), "{source}");
        let worn = |shown: &Shown| {
            let (view, doc) = (shown.view(), shown.view().document.as_ref().unwrap());
            let items = view.environment.items(&view.inspector, doc, None, &view.names.index.presets);
            items.iter().find_map(|item| if let Item::Control(Control::Presets(_, worn)) = item { Some(*worn) } else { None }).unwrap()
        };
        assert_eq!(worn(&shown), Some(storm));
        let doc = shown.view().document.as_ref().unwrap();
        assert_eq!(shown.view().environment.lines(doc), ["environment.blend_to(environments.storm, 20s);"]);
        // The same once more is no step.
        shown.click(chip);
        shown.view_mut().document.as_mut().unwrap().undo();
        shown.frame();
        assert_eq!((shown.source().as_str(), worn(&shown)), (SCENE, None));
        // From the storm to the noon no rain is left.
        shown.click(chip);
        let noon = preset(&shown, "noon");
        let chip = shown.area(|hit| *hit == Hit::Environment(Press::Preset(noon))).center();
        shown.click(chip);
        assert_eq!(WEATHER.map(|key| value(&shown, key)), [0.18, 0.25, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_preset_is_tried_while_the_pointer_rests_on_it() {
        let mut shown = open();
        let storm = preset(&shown, "storm");
        let chip = shown.area(|hit| *hit == Hit::Environment(Press::Preset(storm))).center();
        let tried = |shown: &Shown| shown.view().preset_to_try().map(|(entity, preset)| (entity, preset.name.clone()));
        shown.send(InputEvent::moved(chip));
        shown.frame();
        assert_eq!(tried(&shown), None, "it has only just come there");
        std::thread::sleep(REST);
        shown.frame();
        assert_eq!(tried(&shown), Some((1, "storm".into())));
        assert_eq!(shown.source(), SCENE);
        // The view shows it, and has the scene's own again after the frame.
        let doc = shown.view().document.as_ref().unwrap().clone();
        let mut world = super::super::world3d::DocumentWorld3D::new(Path::new("."));
        world.read(&doc);
        let own = |world: &super::super::world3d::DocumentWorld3D| {
            let (id, world) = (world.id_of(1).unwrap(), &world.world);
            let environment = world.get::<horizon::components3d::Environment3D>(id).unwrap();
            let rain = world.get::<horizon::nature::Weather>(id).map_or(0.0, |weather| weather.rain);
            (rain, environment.time_of_day, environment.fog.density)
        };
        assert_eq!(own(&world), (0.0, None, 0.01));
        let held = world.put_on(1, &shown.view().names.index.presets[storm].values).unwrap();
        assert_eq!(own(&world), (0.95, Some(15.5), 0.006));
        world.take_off(held);
        assert_eq!(own(&world), (0.0, None, 0.01));
        // Once it is pressed the scene has it, and an undo is seen though the pointer is still there.
        shown.click(chip);
        assert_eq!(tried(&shown), None);
        shown.send(InputEvent::moved(Vec2::new(600.0, 300.0)));
        shown.send(InputEvent::moved(chip));
        // The rest begins in the frame after the one that brings the pointer.
        shown.frame();
        std::thread::sleep(REST);
        shown.frame();
        assert_eq!(tried(&shown), Some((1, "storm".into())));
        shown.send(InputEvent::moved(Vec2::new(600.0, 300.0)));
        shown.frame();
        assert_eq!(tried(&shown), None);
    }

    #[test]
    fn an_environment_becomes_a_preset_of_the_project() {
        let root = std::env::temp_dir().join(format!("hex-presets-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut shown = open();
        (shown.view_mut().root, shown.view_mut().project) = (Some(root.clone()), Some(root.clone()));
        let read = |shown: &mut Shown| {
            let files = shown.view().dock.files.clone();
            shown.view_mut().names.read_now(&root, &files);
            shown.frame();
        };
        let save = shown.area(|hit| *hit == Hit::Environment(Press::SavePreset)).center();
        shown.click(save);
        shown.type_in("1st");
        shown.send(InputEvent::key(horizon_input::Key::Enter, true));
        assert!(shown.view().edit.as_ref().is_some_and(|edit| edit.fault.is_some()), "a name begins with a letter");
        shown.send(InputEvent::key(horizon_input::Key::Escape, true));
        shown.click(save);
        shown.type_in("Thin mist");
        shown.send(InputEvent::key(horizon_input::Key::Enter, true));
        assert!(shown.view().edit.is_none());
        let path = root.join("environments/thin_mist.environment.hor");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("environment ThinMist {") && text.contains("density: 0.01,"), "{text}");
        assert!(text.contains("rain: 0,") && !text.contains("time_of_day") && !text.contains("quality"), "{text}");
        read(&mut shown);
        let mist = preset(&shown, "thin_mist");
        assert_eq!(shown.view().names.index.presets[mist].wrong, None, "{text}");
        let doc = shown.view().document.as_ref().unwrap();
        assert_eq!(shown.view().environment.lines(doc), ["environment.blend_to(environments.thin_mist, 20s);"]);
        assert_eq!(shown.source(), SCENE);

        // The line of a ready one brings its file along, or a script would name something that isn't there.
        let storm = preset(&shown, "storm");
        let chip = shown.area(|hit| *hit == Hit::Environment(Press::Preset(storm))).center();
        shown.click(chip);
        let bring = root.join("environments/storm.environment.hor");
        assert!(!bring.exists());
        let line = shown.view_mut().press_environment(Press::Copy, 0.0);
        assert_eq!(line.as_deref(), Some("environment.blend_to(environments.storm, 20s);"));
        assert!(bring.exists());
        read(&mut shown);
        assert!(shown.view().names.index.presets[storm].path.is_some());
        shown.view_mut().history(false);
        assert!(!bring.exists() && value(&shown, "weather.rain") == 0.95, "the scene keeps it, the file was the last step");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_volume_brings_its_preset_into_the_project_and_the_viewport_knows_it() {
        let root = std::env::temp_dir().join(format!("hex-volumes-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut shown = open();
        (shown.view_mut().root, shown.view_mut().project) = (Some(root.clone()), Some(root.clone()));
        let read = |shown: &mut Shown| {
            let files = shown.view().dock.files.clone();
            shown.view_mut().names.read_now(&root, &files);
            shown.frame();
        };
        assert!(shown.view_mut().create_blocks("Environment volume: Dark cellar"));
        let path = root.join("environments/dark_cellar.environment.hor");
        assert!(path.exists());
        let source = shown.source().to_owned();
        assert!(source.contains("preset: \"environments/dark_cellar.environment.hor\","), "{source}");
        assert!(source.contains("sensor: true,") && source.contains("EnvironmentVolume3D"), "{source}");
        read(&mut shown);
        // What somebody has changed about the preset counts for the next volume too.
        let own = std::fs::read_to_string(&path).unwrap().replace("density: 0.02", "density: 0.05");
        std::fs::write(&path, &own).unwrap();
        read(&mut shown);
        assert!(shown.view_mut().create_blocks("Environment volume: Dark cellar"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), own);
        assert_eq!(shown.source().matches("EnvironmentVolume3D").count(), 2);

        shown.view().draw_3d(None, &mut horizon::Frame::default());
        let known = |shown: &Shown| {
            let held = shown.view().view3d.borrow();
            let presets = held.as_ref().unwrap().scene.world.resources.get::<EnvironmentPresets3D>().unwrap().clone();
            let preset = presets.get(&AssetPath::new("environments/dark_cellar.environment.hor")).map(|preset| preset.get("fog.density").cloned());
            preset.flatten()
        };
        assert_eq!(known(&shown), Some(Value::Number(0.05)));
        shown.view_mut().history(false);
        assert_eq!(shown.source(), source);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn every_ready_volume_sets_only_what_counts_in_a_volume() {
        for ready in &VOLUMES {
            let file = format!("environments/{}.environment.hor", ready.preset);
            let read = Presets::of_files(vec![(file.into(), ready.text.to_owned())]);
            let preset = read.iter().find(|preset| preset.name == ready.preset).unwrap();
            assert_eq!(preset.wrong, None, "{}", ready.name);
            assert!(!preset.fields.is_empty());
            for (field, _) in &preset.values.fields {
                assert!(EnvironmentVolume3D::can_set(field), "{}: {field}", ready.name);
                assert!(schema3d::field(ENVIRONMENT, field, |_| ()).is_some(), "{}: {field}", ready.name);
            }
        }
    }

    #[test]
    fn a_scene_without_an_environment_gets_one_by_a_button() {
        let mut shown = Shown::new("scene 3d\n\nentity Block {\n    position: (0, 0, 0),\n    PrototypeBlock3D block {},\n}\n");
        let tab = shown.area(|hit| *hit == Hit::Environment(Press::Show(true))).center();
        shown.click(tab);
        let add = shown.area(|hit| *hit == Hit::Environment(Press::Add)).center();
        shown.click(add);
        assert!(entity(shown.view().document.as_ref().unwrap()).is_some(), "{}", shown.source());
        shown.area(|hit| *hit == Hit::Environment(Press::Weather));
        // A flat scene has no such tab.
        let flat = Shown::new("scene 2d\nentity A {\n    position: (0, 0),\n}\n");
        assert!(!flat.view().hits.borrow().iter().any(|region| matches!(region.hit, Hit::Environment(_))));
    }
}
