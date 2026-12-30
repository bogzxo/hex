//! Presets of the environment: the ready ones that Hex brings along, and those in the files of the project. The engine's reader
//! says what a preset sets, so one that Hex shows is one that a game goes over to.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use glam::Vec2;
use horizon::components3d::{FieldSet3D, sun_height};
use horizon::hidl::{TokenKind, Value, documents::{PresetKind, read_preset}, lex_lenient};
use horizon_core::{Color, Rect};
use horizon_graphics::Canvas;

use super::document::{Document, block_text, entries_of, measure};

/// How the file of a preset ends. What stands before it is the name that scripts have for it.
pub(super) const ENDING: &str = ".environment.hor";

/// The folder of the project that new ones go to.
pub(super) const FOLDER: &str = "environments";

macro_rules! ready {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("../../assets/environments/", $name, ".environment.hor")))),*]
    };
}

/// The ready ones, in the order in which they are shown.
const READY: [(&str, &str); 8] =
    ready!["clear_morning", "noon", "golden_hour", "overcast", "thick_fog", "storm", "snowfall", "moonlit_night"];

#[derive(Clone, Debug)]
pub(super) struct Preset {
    /// `golden_hour`, which scripts have behind `environments.`.
    pub name: String,
    /// What its file says of it at the top.
    pub about: String,
    /// Where it is in the project. A ready one that the project doesn't have has no place there.
    pub path: Option<PathBuf>,
    pub text: String,
    /// What it sets, as files have it, with the presets that it builds on.
    pub fields: Vec<(String, String)>,
    pub values: FieldSet3D,
    /// Why it can't be read.
    pub wrong: Option<String>,
}

impl Preset {
    /// `Golden hour` for `golden_hour`.
    pub fn title(&self) -> String {
        let words = self.name.replace('_', " ");
        let mut letters = words.chars();
        letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
    }

    pub fn sky(&self) -> Sky {
        let number = |name: &str, plain: f32| match self.values.get(name) {
            Some(Value::Number(number) | Value::Measure(number, _)) => *number as f32,
            _ => plain,
        };
        Sky {
            hours: number("time_of_day", 13.0),
            clouds: number("weather.clouds", 0.2).clamp(0.0, 1.0),
            rain: number("weather.rain", 0.0).clamp(0.0, 1.0),
            snow: number("weather.snow", 0.0).clamp(0.0, 1.0),
            thunder: number("weather.thunder", 0.0).clamp(0.0, 1.0),
            fog: number("fog.density", 0.0).max(0.0),
        }
    }

    /// Whether an environment that has these values already looks like it.
    pub fn is_worn(&self, now: impl Fn(&str) -> Option<String>) -> bool {
        let is_same = |a: &str, b: &str| match (measure(a), measure(b)) {
            (Some((a, unit)), Some((b, other))) => unit == other && (a - b).abs() <= b.abs().max(1.0) * 0.001,
            _ => a.split_whitespace().eq(b.split_whitespace()),
        };
        !self.fields.is_empty() && self.fields.iter().all(|(name, value)| now(name).is_some_and(|now| is_same(&now, value)))
    }
}

/// The presets of a project, the ready ones first.
#[derive(Clone, Debug)]
pub(super) struct Presets(Arc<[Preset]>);

impl Default for Presets {
    fn default() -> Self {
        static ALL: LazyLock<Presets> = LazyLock::new(|| {
            Presets(read_all(READY.iter().map(|(name, text)| ((*name).to_owned(), None, (*text).to_owned())).collect()).into())
        });
        ALL.clone()
    }
}

impl Deref for Presets {
    type Target = [Preset];

    fn deref(&self) -> &[Preset] {
        &self.0
    }
}

impl Presets {
    /// Those in the files of a project. One that is called like a ready one takes its place.
    pub fn of_files(files: Vec<(PathBuf, String)>) -> Self {
        let ready = Self::default();
        if files.is_empty() {
            return ready;
        }
        let named = |(path, text): (PathBuf, String)| Some((name_of(&path)?, Some(path), text));
        let mut own = read_all(files.into_iter().filter_map(named).collect());
        own.sort_by(|a, b| a.name.cmp(&b.name));
        let mut all = Vec::with_capacity(ready.len() + own.len());
        for one in ready.iter() {
            let at = own.iter().position(|own| own.name == one.name);
            all.push(at.map_or_else(|| one.clone(), |at| own.remove(at)));
        }
        all.extend(own);
        Self(all.into())
    }

    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Whether they were read from the same files with the same texts.
    pub fn is_like(&self, other: &Self) -> bool {
        self.is(other) || self.iter().map(|one| (&one.path, &one.text)).eq(other.iter().map(|one| (&one.path, &one.text)))
    }
}

/// `golden_hour` for `environments/golden_hour.environment.hor`.
pub(super) fn name_of(path: &Path) -> Option<String> {
    let file = path.file_name()?.to_str()?;
    let at = file.len().checked_sub(ENDING.len()).filter(|at| file.is_char_boundary(*at))?;
    (at > 0 && file[at..].eq_ignore_ascii_case(ENDING)).then(|| file[..at].to_owned())
}

/// Reads presets that may build on each other.
fn read_all(files: Vec<(String, Option<PathBuf>, String)>) -> Vec<Preset> {
    let text_of = |name: &str| files.iter().find(|file| file.0 == name).map(|file| &*file.2);
    let load = |name: &str| {
        let file = |path: &str| {
            let text = path.strip_suffix(ENDING).and_then(text_of);
            text.map(str::to_owned).ok_or_else(|| format!("File not found: {path}"))
        };
        let named = |name: &str| text_of(name).map(|_| format!("{name}{ENDING}"));
        FieldSet3D::load(PresetKind::Environment, &format!("{name}{ENDING}"), file, named)
    };
    let read = |(name, path, text): &(String, Option<PathBuf>, String)| {
        let (values, wrong) = match load(name) {
            Ok(values) => (values, None),
            Err(why) => (FieldSet3D::default(), Some(why)),
        };
        let mut fields: Vec<(String, String)> = vec![];
        // It can be read, so the presets that it builds on come to an end.
        let mut next = Some(text.as_str()).filter(|_| wrong.is_none());
        while let Some(text) = next {
            for (field, value) in texts_of(text) {
                if fields.iter().all(|(known, _)| *known != field) {
                    fields.push((field, value));
                }
            }
            next = read_preset(PresetKind::Environment, text).ok().and_then(|preset| text_of(&preset.base?));
        }
        let about = text.trim_start_matches('\u{feff}').lines().map_while(|line| line.trim().strip_prefix("//"));
        let about = about.map(str::trim).collect::<Vec<_>>().join(" ");
        Preset { name: name.clone(), about, path: path.clone(), text: text.clone(), fields, values, wrong }
    };
    files.iter().map(read).collect()
}

/// The fields that a preset has itself, with their values as they stand there. Its block is that of the component in a scene.
fn texts_of(text: &str) -> Vec<(String, String)> {
    let text = text.trim_start_matches('\u{feff}');
    let Some(open) = lex_lenient(text).into_iter().find(|token| token.kind == TokenKind::OpenCurly) else { return vec![] };
    let scene = format!("scene 3d\nentity Preset {{\n    Environment3D environment {}\n}}\n", &text[open.index..]);
    let Ok(doc) = Document::parse_alone(PathBuf::new(), scene) else { return vec![] };
    let part = doc.entities.first().and_then(|entity| entity.components.first());
    let fields = part.map_or(&[][..], |part| &part.fields);
    fields.iter().map(|field| (field.name.clone(), doc.source[field.value.clone()].to_owned())).collect()
}

/// Whether a preset can have a field of the environment. The others belong to a scene, as `quality` does.
pub(super) fn can_have(field: &str) -> bool {
    field.contains('.') || matches!(field, "time_of_day" | "day_length")
}

/// The fields that every preset has that Hex writes. One that leaves the rain out would let it rain on after a storm.
pub(super) fn always() -> impl Iterator<Item = String> {
    Presets::default().iter().take(1).flat_map(|preset| preset.fields.clone()).map(|(name, _)| name).collect::<Vec<_>>().into_iter()
}

/// The name of the file for what somebody typed: `after_the_rain` for `After the rain`.
pub(super) fn file_name(typed: &str) -> String {
    let words = typed.split(|letter: char| letter.is_whitespace() || letter == '-').filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect::<Vec<_>>().join("_")
}

/// The file of a preset with these fields.
pub(super) fn text_of(name: &str, fields: Vec<(&str, String)>) -> String {
    let mut letters = String::new();
    for word in name.split('_') {
        let mut word = word.chars();
        letters.extend(word.next().into_iter().flat_map(char::to_uppercase).chain(word));
    }
    let mut text = block_text(&format!("environment {letters}"), &entries_of(fields, true));
    text.push('\n');
    text
}

/// What of the weather and the light can be seen in the small picture of a preset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sky {
    pub hours: f32,
    pub clouds: f32,
    pub rain: f32,
    pub snow: f32,
    pub thunder: f32,
    pub fog: f32,
}

fn mixed(a: [f32; 3], b: [f32; 3], share: f32) -> [f32; 3] {
    std::array::from_fn(|at| a[at] + (b[at] - a[at]) * share.clamp(0.0, 1.0))
}

fn ink([r, g, b]: [f32; 3]) -> Color {
    Color { r, g, b, a: 1.0 }
}

/// The color near the horizon at an hour of a clear day.
fn horizon(hours: f32) -> [f32; 3] {
    let (night, low, day) = ([0.08, 0.10, 0.22], [0.86, 0.48, 0.28], [0.42, 0.66, 0.92]);
    let up = sun_height(hours);
    if up < 0.0 { mixed(night, low, up / 10.0 + 1.0) } else { mixed(low, day, up / 14.0) }
}

/// How the bar of the time looks at an hour, as the sky does then.
pub(super) fn sky_at(hours: f32) -> Color {
    ink(horizon(hours))
}

/// Draws a sky over some land, small enough for a button. `around` is the color that it lies on.
pub(super) fn paint_sky(canvas: &mut Canvas, area: Rect, sky: Sky, around: Color) {
    let up = sun_height(sky.hours);
    let light = ((up + 8.0) / 20.0).clamp(0.0, 1.0);
    let at = |x: f32, y: f32| Vec2::new(area.x + area.width * x, area.y + area.height * y);
    // Clouds take the color out of the light.
    let gray = mixed([0.09, 0.10, 0.14], [0.66, 0.69, 0.73], light * (1.0 - 0.45 * sky.rain));
    let cover = sky.clouds * sky.clouds * 0.92;
    let low = mixed(horizon(sky.hours), gray, cover);
    let high = mixed(mixed([0.03, 0.04, 0.12], [0.20, 0.42, 0.76], light), mixed(gray, [0.0; 3], 0.22), cover);
    let land = mixed(mixed([0.05, 0.07, 0.08], [0.30, 0.38, 0.22], light), [0.86, 0.89, 0.94], (sky.snow * 2.0).min(0.9) * (0.3 + light * 0.7));
    canvas.gradient(area, 4.0, ink(high), ink(low), false);
    canvas.clipped(area, |canvas| {
        let is_night = up < -4.0;
        if is_night && cover < 0.5 {
            for (x, y) in [(0.12, 0.18), (0.27, 0.42), (0.38, 0.14), (0.55, 0.32), (0.86, 0.48), (0.93, 0.16)] {
                canvas.circle(at(x, y), 0.8, Color::WHITE.with_alpha(0.75 * (1.0 - cover)));
            }
        }
        if cover < 0.75 {
            let share = if is_night { 0.72 } else { ((sky.hours - 5.0) / 14.0).clamp(0.12, 0.88) };
            let height = if is_night { 0.3 } else { 0.66 - (up / 60.0).clamp(0.0, 0.42) };
            let disc = if is_night { [0.90, 0.92, 0.98] } else { mixed([1.0, 0.72, 0.42], [1.0, 0.97, 0.86], up / 20.0) };
            canvas.circle(at(share, height), 8.0, ink(disc).with_alpha(0.22 * (1.0 - cover)));
            canvas.circle(at(share, height), 4.5, ink(disc).with_alpha(1.0 - cover));
        }
        let puffs = [(0.18, 0.30, 7.0), (0.32, 0.24, 9.0), (0.47, 0.32, 7.0), (0.70, 0.20, 8.0), (0.84, 0.28, 9.0), (0.98, 0.22, 7.0)];
        let shown = (sky.clouds * puffs.len() as f32).ceil() as usize;
        let cloud = mixed(mixed(low, [1.0; 3], 0.45 * light), gray, sky.rain);
        for (x, y, size) in puffs.into_iter().take(if sky.clouds < 0.05 { 0 } else { shown }) {
            canvas.circle(at(x, y), size, ink(cloud).with_alpha(0.35 + 0.4 * sky.clouds));
        }
        if sky.thunder > 0.0 {
            let bolt = [at(0.62, 0.22), at(0.55, 0.46), at(0.63, 0.48), at(0.56, 0.78)];
            canvas.polyline(&bolt, 1.5, Color { r: 1.0, g: 0.95, b: 0.72, a: 0.5 + sky.thunder * 0.5 });
        }
        canvas.fill_rect(Rect::new(area.x, at(0.0, 0.78).y, area.width, area.height * 0.22), ink(land));
        canvas.circle(at(0.24, 1.34), area.height * 0.62, ink(mixed(land, low, 0.18)));
        if sky.fog > 0.0 {
            let share = 1.0 - (-sky.fog * 45.0).exp();
            let haze = ink(mixed(low, gray, 0.35)).with_alpha(share * 0.95);
            canvas.gradient(area, 4.0, haze.with_alpha(haze.a * 0.45), haze, false);
        }
        for drop in 0..(sky.rain * 16.0).round() as usize {
            let (x, y) = ((drop as f32 * 0.618).fract(), (drop as f32 * 0.383).fract());
            canvas.line(at(x + 0.03, y), at(x, y + 0.2), 0.9, Color { r: 0.80, g: 0.86, b: 0.95, a: 0.6 });
        }
        for flake in 0..(sky.snow * 28.0).round() as usize {
            let (x, y) = ((flake as f32 * 0.618).fract(), (flake as f32 * 0.271).fract());
            canvas.circle(at(x, y), 1.0, Color::WHITE.with_alpha(0.9));
        }
    });
    // What is cut off at the edges of the sky has square corners.
    canvas.stroke_rect(area.expand(2.0), 6.0, 2.0, around);
}

#[cfg(test)]
mod tests {
    use super::super::schema3d;
    use super::*;

    fn read(files: &[(&str, &str)]) -> Presets {
        Presets::of_files(files.iter().map(|(name, text)| (format!("a/{name}{ENDING}").into(), (*text).to_owned())).collect())
    }

    #[test]
    fn the_ready_ones_set_fields_that_the_engine_has_and_all_the_same_ones() {
        let ready = Presets::default();
        let names = |preset: &Preset| {
            let mut names: Vec<_> = preset.fields.iter().map(|(name, _)| name.clone()).collect();
            names.sort();
            names
        };
        for (preset, (name, _)) in ready.iter().zip(READY) {
            assert_eq!((preset.name.as_str(), &preset.wrong), (name, &None));
            assert!(!preset.about.is_empty() && preset.path.is_none(), "{name}");
            // From a storm to any other of them no rain is left.
            assert_eq!(names(preset), names(&ready[0]), "{name}");
            assert_eq!(preset.fields.len(), preset.values.fields.len(), "{name}");
            for (field, _) in &preset.fields {
                assert!(schema3d::field("Environment3D", field, |_| ()).is_some() && can_have(field), "{name}: {field}");
            }
        }
        assert_eq!(ready[2].title(), "Golden hour");
        assert_eq!(ready[5].sky(), Sky { hours: 15.5, clouds: 1.0, rain: 0.95, snow: 0.0, thunder: 0.8, fog: 0.006 });
        let storm = |name: &str| ready[5].fields.iter().find(|(field, _)| field == name).map(|(_, value)| value.clone());
        assert!(ready[5].is_worn(storm));
        assert!(!ready[4].is_worn(storm));
        // How the numbers are written doesn't matter.
        assert!(ready[5].is_worn(|name| storm(name).map(|value| if name == "weather.clouds" { "1.0".into() } else { value })));
    }

    #[test]
    fn a_preset_of_the_project_stands_where_the_ready_one_of_its_name_stood() {
        let all = read(&[
            ("dusk_rain", "// Rain.\n// At dusk.\nenvironment DuskRain: environments.storm { time_of_day: 19, wind: { direction: 90deg } }"),
            ("storm", "environment Storm { weather: { rain: 0.5, clouds: 1 }, grading: { lut: \"looks/cold.cube\" } }"),
            ("alone", "environment Alone: environments.noon { }"),
        ]);
        let names: Vec<_> = all.iter().map(|preset| preset.name.as_str()).collect();
        assert_eq!((names.len(), &names[5..]), (10, &["storm", "snowfall", "moonlit_night", "alone", "dusk_rain"][..]));
        assert_eq!(all[5].path.as_deref(), Some(Path::new("a/storm.environment.hor")));
        let rain = &all[9];
        assert_eq!((rain.about.as_str(), rain.title().as_str()), ("Rain. At dusk.", "Dusk rain"));
        let field = |name: &str| rain.fields.iter().find(|(field, _)| field == name).map(|(_, value)| value.as_str());
        assert_eq!((field("time_of_day"), field("wind.direction")), (Some("19"), Some("90deg")));
        assert_eq!((field("weather.rain"), field("grading.lut")), (Some("0.5"), Some("\"looks/cold.cube\"")));
        // A game has the files of its project and no others.
        assert!(all[8].wrong.as_ref().is_some_and(|why| why.contains("`environments.noon`")), "{:?}", all[8].wrong);
        assert!(all[8].fields.is_empty());
    }

    #[test]
    fn what_is_written_is_read_again() {
        assert_eq!(file_name("  After the-Rain "), "after_the_rain");
        assert_eq!(name_of(Path::new("x/a.Environment.hor")).as_deref(), Some("a"));
        assert_eq!((name_of(Path::new(".environment.hor")), name_of(Path::new("a.scene.hor"))), (None, None));
        let fields = vec![("time_of_day", "7.5".to_owned()), ("weather.rain", "0.2".to_owned()), ("fog.color", "(1, 0.5, 0, 1)".to_owned())];
        let text = text_of("after_the_rain", fields.clone());
        assert!(text.starts_with("environment AfterTheRain {\n    time_of_day: 7.5,\n    weather: {"), "{text}");
        let all = read(&[("after_the_rain", &text)]);
        let own = all.last().unwrap();
        assert_eq!(own.wrong, None, "{text}");
        let own: Vec<_> = own.fields.iter().map(|(name, value)| (name.as_str(), value.clone())).collect();
        assert_eq!(own, fields);
    }
}
