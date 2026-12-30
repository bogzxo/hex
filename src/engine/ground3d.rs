//! Paints the layers of a ground: where the gravel lies, and where the grass. The brush is the one of [`grass3d`], and
//! what it paints is the mask of the chosen `Terrain3D`, see [`masks`](super::masks).

use std::path::Path;
use std::sync::Arc;

use glam::{Vec2, Vec3};
use horizon::components3d::{Terrain3D, GroundFrame, GroundPaint, GroundPart3D, PixelRect};
use horizon::scene::Entity;

use super::document::{self, Document, Stroke as Step, next_revision};
use super::grass3d::{Paints, Tab};
use super::masks::Painted;

pub(super) const GROUND: &str = "Terrain3D";
/// What that component is called in a new terrain.
pub(super) const GROUND_FIELD: &str = "ground";

/// How fine a new mask is, in pixels to a metre, and how small and large it gets.
const FINE: f32 = 16.0;
const PIXELS: (f32, f32) = (256.0, 2048.0);

/// The layers one can paint, with the name of the picture each of them has.
pub(super) fn tabs(entity: &Entity, named: impl Fn(GroundPart3D) -> Option<String>) -> Vec<Tab> {
    if entity.components::<Terrain3D>().next().is_none_or(|ground| ground.vertex_colors) {
        return vec![];
    }
    const NAMES: [(&str, GroundPart3D); 4] = [
        ("Base", GroundPart3D::Base),
        ("Red", GroundPart3D::Red),
        ("Green", GroundPart3D::Green),
        ("Blue", GroundPart3D::Blue),
    ];
    let layers = NAMES.into_iter().zip(Terrain3D::layers(entity));
    let tabs = layers.filter_map(|((color, part), layer)| {
        let picture = layer?.base_color_map.as_str();
        let picture = Path::new(picture).file_stem().map(|name| spoken(&name.to_string_lossy()));
        let picture = picture.or_else(|| named(part).filter(|name| !says_nothing(name)).map(|name| spoken(&name)));
        let says = match (&picture, part) {
            (Some(picture), GroundPart3D::Base) => format!("Paint {picture} (base layer)"),
            (Some(picture), _) => format!("Paint {picture} (mask channel: {})", color.to_lowercase()),
            (None, GroundPart3D::Base) => "Paint the base layer".into(),
            (None, _) => format!("Paint the layer of mask channel {}", color.to_lowercase()),
        };
        Some(Tab { paints: Paints::Layer(part), name: picture.unwrap_or_else(|| color.into()), says })
    });
    tabs.collect()
}

/// `terrain_layer` and `terrain_layer_2`, which Hex calls one that it adds.
fn says_nothing(name: &str) -> bool {
    name.is_empty() || name.starts_with("terrain_layer") || name.starts_with("layer")
}

/// The name of a picture as one would say it, `cobblestone floor` for `cobblestone_floor_08_diffuse`.
fn spoken(stem: &str) -> String {
    const NOT_SAID: [&str; 12] = ["diffuse", "diff", "albedo", "basecolor", "base", "color", "col", "1k", "2k", "4k", "jpg", "png"];
    let mut words: Vec<_> = stem.split(['_', '-', ' ']).filter(|word| !word.is_empty()).collect();
    let says_little = |word: &str| {
        NOT_SAID.iter().any(|not| word.eq_ignore_ascii_case(not)) || word.bytes().all(|byte| byte.is_ascii_digit())
    };
    while words.len() > 1 && words.last().is_some_and(|word| says_little(word)) {
        words.pop();
    }
    words.join(" ")
}

/// What is painted of a mask while the button is held.
pub(super) struct Stroke {
    path: String,
    frame: GroundFrame,
    layer: GroundPart3D,
    old: Arc<GroundPaint>,
    changed: Option<PixelRect>,
}

/// Finds the mask of a ground and gets it ready to be painted. One that has none yet gets a file of its own. Answers with its path.
pub(super) fn mask(document: &mut Document, (index, component): (usize, usize), root: &Path, ground: &Terrain3D) -> Result<String, String> {
    let fields = &document.entities[index].components[component].fields;
    let named = document::field_value(fields, &document.source, &["mask"]).map(document::unquote).unwrap_or_default();
    let metres = ground.size.abs().max(Vec2::splat(0.01));
    let known = document.masks.get(&named).is_some_and(|mask| !mask.is_outdated());
    let mut path = named.clone();
    if !known {
        let file = root.join(&named);
        let there = !named.is_empty() && file.is_file();
        let paint = if there {
            let bytes = std::fs::read(&file).map_err(|error| format!("Can't read {named}: {error}"))?;
            GroundPaint::read(&bytes, metres).map_err(|error| format!("Can't paint {named}: {error}"))?
        } else {
            let pixels = (metres * FINE).round().clamp(Vec2::splat(PIXELS.0), Vec2::splat(PIXELS.1));
            GroundPaint::new(pixels.as_uvec2().to_array(), metres)
        };
        // What is written is a PNG.
        let own = named.to_ascii_lowercase().ends_with(".png");
        if !own {
            path = free_path(document, Kept::Mask, &document.entities[index].name, root);
        }
        document.masks.open(&path, root.join(&path), paint, next_revision(), !(there && own));
    }
    document.masks.set_metres(&path, metres);
    if path != named {
        document.preview_field(index, Some(component), "mask", document::quoted(&path))?;
    }
    Ok(path)
}

/// Begins to paint on a ground.
pub(super) fn begin(
    document: &mut Document,
    (index, component): (usize, usize),
    root: &Path,
    ground: &Terrain3D,
    frame: GroundFrame,
    layer: GroundPart3D,
) -> Result<Stroke, String> {
    let path = mask(document, (index, component), root, ground)?;
    let old = document.masks.get(&path).ok_or("The terrain has no mask")?.paint.clone();
    Ok(Stroke { path, frame, layer, old, changed: None })
}

/// What a ground keeps beside the text of its scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kept {
    Mask,
    /// The heights of a terrain, in a folder.
    Land,
    Growth,
}

/// `paint/Main_Yard.png` or `terrain/Main_Yard`, or with a number where that is taken.
pub(super) fn free_path(document: &Document, kept: Kept, ground: &str, root: &Path) -> String {
    let scene = document.path.file_name().unwrap_or_default().to_string_lossy();
    let name = format!("{}_{}", scene.split('.').next().unwrap_or_default(), ground);
    let name: String = name.chars().map(|letter| if letter.is_alphanumeric() { letter } else { '_' }).collect();
    let (folder, ending) = match kept {
        Kept::Mask => ("paint", ".png"),
        Kept::Land => ("terrain", ""),
        Kept::Growth => ("growth", ".growth"),
    };
    let numbers = std::iter::once(String::new()).chain((2..).map(|number| format!("_{number}")));
    let mut paths = numbers.map(|number| format!("{folder}/{name}{number}{ending}"));
    let is_free = |path: &String| !document.source.contains(&**path) && !root.join(path).exists()
        && (!matches!(kept, Kept::Land) || document.lands.get(path).is_none() && !document.kept_path_in_history(path));
    paths.find(is_free).unwrap_or_default()
}

impl Stroke {
    /// Paints a spot at each of `places`. `erase` brings the base back.
    pub fn dab(&mut self, document: &mut Document, places: &[Vec3], radius: f32, amount: f32, flow: f32, erase: bool) {
        let (layer, amount) = if erase { (GroundPart3D::Base, 1.0) } else { (self.layer, amount) };
        let rect = document.masks.change(&self.path, next_revision(), |paint| {
            let dabs = places.iter().filter_map(|place| paint.dab(self.frame.place(*place), radius, layer, amount, flow));
            dabs.reduce(PixelRect::union)
        });
        self.changed = self.changed.into_iter().chain(rect).reduce(PixelRect::union);
    }

    /// Lays the ground of a whole place around each of `places`. `lies` says how much of it there is at a part of the way from the middle
    /// to the edge, and at an x and z of the world. Going over a place again brings no more than that, so the edge stays soft. The parts of
    /// the mask that are `kept`, red, green and blue, stay as they were when the stroke began. So a path goes on through a wood.
    pub fn lay_around(
        &mut self,
        document: &mut Document,
        places: &[Vec3],
        (radius, flow): (f32, f32),
        lies: impl Fn(f32, Vec2) -> f32,
        erase: bool,
        kept: [bool; 3],
    ) {
        let part_of_mask = match if erase { GroundPart3D::Base } else { self.layer } {
            GroundPart3D::Base => None,
            GroundPart3D::Red => Some(0),
            GroundPart3D::Green => Some(1),
            GroundPart3D::Blue => Some(2),
        };
        // Much of it means much of one part, or little of all of them where it is the base.
        let much = |pixel: [f32; 3]| part_of_mask.map_or_else(|| -pixel.iter().sum::<f32>(), |part| pixel[part]);
        let full: [f32; 3] = std::array::from_fn(|part| if part_of_mask == Some(part) { 255.0 } else { 0.0 });
        let (frame, old) = (&self.frame, &self.old);
        let rect = document.masks.change(&self.path, next_revision(), |paint| {
            let size = glam::UVec2::from(paint.pixels()).as_vec2();
            let scale = size / paint.metres();
            let dabs = places.iter().filter_map(|place| {
                let (middle, reach) = (frame.place(*place) * scale + size * 0.5, radius.max(0.01) * scale);
                let (low, high) = ((middle - reach).clamp(Vec2::ZERO, size), (middle + reach).ceil().clamp(Vec2::ZERO, size));
                let rect = PixelRect { x0: low.x as u32, y0: low.y as u32, x1: high.x as u32, y1: high.y as u32 };
                if rect.width() == 0 || rect.height() == 0 {
                    return None;
                }
                let mut pixels = paint.copy(rect);
                let mut changed = false;
                for (at, (pixel, was)) in pixels.iter_mut().zip(old.copy(rect)).enumerate() {
                    let at = Vec2::new((rect.x0 as usize + at % rect.width()) as f32, (rect.y0 as usize + at / rect.width()) as f32);
                    let far = ((at + 0.5 - middle) / reach).length();
                    if far >= 1.0 {
                        continue;
                    }
                    let lay = (0..3).filter(|part| kept[*part]).map(|part| f32::from(was[part])).sum::<f32>() / 255.0;
                    // Between an eighth of it and a half the two run into each other.
                    let place = frame.world((at + 0.5 - size * 0.5) / scale);
                    let share = lies(far, place).clamp(0.0, 1.0) * (1.0 - ((lay - 0.125) / 0.375).clamp(0.0, 1.0));
                    let now: [f32; 3] = std::array::from_fn(|part| f32::from(pixel[part]));
                    let wanted: [f32; 3] = std::array::from_fn(|part| f32::from(was[part]) + (full[part] - f32::from(was[part])) * share);
                    if much(wanted) <= much(now) {
                        continue;
                    }
                    for part in 0..3 {
                        let step = (wanted[part] - now[part]) * flow.clamp(0.0, 1.0);
                        // The last steps would be too small to be seen, and it never got there.
                        let new = if step.abs() < 1.0 { wanted[part] } else { now[part] + step }.round() as u8;
                        changed |= new != pixel[part];
                        pixel[part] = new;
                    }
                }
                paint.put(rect, &pixels);
                changed.then_some(rect)
            });
            dabs.reduce(PixelRect::union)
        });
        self.changed = self.changed.into_iter().chain(rect).reduce(PixelRect::union);
    }

    /// How much of base, red, green and blue lay at a place of the world when the stroke began.
    pub fn lay(&self, place: Vec3) -> [f32; 4] {
        self.old.at(self.frame.place(place))
    }

    pub fn has_changed(&self) -> bool {
        self.changed.is_some()
    }

    pub fn end(self, document: &mut Document, before: String, keep: bool) {
        let new = document.masks.get(&self.path).map(|mask| mask.paint.clone());
        let Some((rect, new)) = self.changed.zip(new) else { return document.cancel_edit(before) };
        let painted = Painted { before: self.old.copy(rect), after: new.copy(rect), rect, path: self.path };
        // Otherwise the next dab copies all of it.
        drop((self.old, new));
        if keep {
            document.finish_stroke(before, Step::Painted(Arc::new(painted)));
        } else {
            document.masks.step(&painted, true, next_revision());
            document.cancel_edit(before);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_layer_is_called_what_its_picture_shows() {
        let names = ["cobblestone_floor_08_diffuse", "Grass004_1K-JPG_Color", "mud", "08", "forrest_ground_01_diff_2k"];
        let said = ["cobblestone floor", "Grass004", "mud", "08", "forrest ground"];
        assert_eq!(names.map(super::spoken), said);
    }
}
