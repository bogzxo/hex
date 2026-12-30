//! A scene from above as a drawing: its ground with light and shade, water, ways, what stands there, the names that the text beside it
//! has, and a grid with the numbers of x and z. Nothing is rendered for it, so parts that aren't loaded are on it too.

use std::collections::HashMap;

use glam::{IVec2, Vec2, Vec3};
use horizon::desktop::encode_png_rgba;
use horizon_graphics::{Font, GlyphStyle};

use super::super::super::viewport3d::measure::{Land, Placed, Thing, Water, Way};
use super::overview::m;

/// Pixels along the longer side of the scene, and beside it for the numbers.
const WIDE: f32 = 960.0;
const LEFT: i32 = 46;
const TOP: i32 = 20;
/// Pixels from the top of a letter to the lowest one.
const LETTERS: f32 = 15.0;
/// So many lines of the grid at least along the longer side.
const LINES: f32 = 6.0;
/// The most names.
const NAMES: usize = 60;

type Paint = [u8; 3];
const PAPER: Paint = [236, 234, 226];
const INK: Paint = [24, 24, 24];
const WATER: Paint = [74, 134, 178];
const ROAD: Paint = [198, 160, 104];
const PATH_MESH: Paint = [110, 78, 52];
const TUBE: Paint = [48, 116, 99];
const PATH: Paint = [150, 90, 160];
const THING: Paint = [176, 62, 48];
const MARK: Paint = [150, 20, 130];

#[derive(Debug)]
pub(crate) struct Map {
    size: [i32; 2],
    pixels: Vec<u8>,
    /// The corner with the least x and z, and how many pixels a metre has.
    low: Vec2,
    scale: f32,
    /// Metres between two lines of the grid.
    pub step: f32,
    /// Boxes of pixels in which a name stands.
    taken: Vec<[IVec2; 2]>,
    /// How many names had no room.
    pub nameless: usize,
}

/// The nearest of 1, 2, 5, 10, 20 and so on that isn't smaller.
pub(super) fn round_step(least: f32) -> f32 {
    let power = 10.0_f32.powf(least.max(1e-3).log10().floor());
    [1.0, 2.0, 5.0, 10.0].map(|many| many * power).into_iter().find(|step| *step >= least * 0.999).unwrap_or(power * 10.0)
}

fn flat(at: Vec3) -> Vec2 {
    Vec2::new(at.x, at.z)
}

impl Map {
    pub(super) fn of((low, high): (Vec3, Vec3), land: &Option<Land>, (things, waters, ways, placed): (&[Thing], &[Water], &[Way], &[Placed])) -> Self {
        let (low, wide) = (flat(low), (flat(high) - flat(low)).max(Vec2::ONE));
        let scale = WIDE / wide.max_element();
        let inner = (wide * scale).ceil().as_ivec2().max(IVec2::splat(120));
        let size = [inner.x + LEFT, inner.y + TOP];
        let pixels = (0..size[0] * size[1]).flat_map(|_| [PAPER[0], PAPER[1], PAPER[2], 255]).collect();
        let step = round_step(wide.max_element() / LINES / 1.5);
        let mut map = Self { size, pixels, low, scale, step, taken: vec![], nameless: 0 };

        if let Some(land) = land {
            map.ground(land);
        }
        // Without a terrain a water still has its place.
        for water in waters.iter().filter(|water| land.is_none() && !water.is_river) {
            map.rectangle(water.span, WATER, 0.7, false);
        }
        for way in ways {
            let has = |kind: &str| way.kinds.iter().any(|own| own == kind);
            let (paint, wide) = match () {
                () if has("River3D") => (WATER, way.width[1]),
                () if has("Road3D") => (ROAD, way.width[1]),
                () if has("PathMesh3D") => (PATH_MESH, 0.0),
                () if has("Tube3D") => (TUBE, 0.0),
                () => (PATH, 0.0),
            };
            for pair in way.line.windows(2) {
                map.line(map.pixel(pair[0]), map.pixel(pair[1]), (wide * scale).max(2.0), paint);
            }
        }
        // The large ones first, so that a chair is seen in its house.
        let mut things: Vec<&Thing> = things.iter().collect();
        things.sort_by(|a, b| b.ground().total_cmp(&a.ground()));
        for thing in &things {
            map.rectangle(thing.span, THING, 0.45, true);
        }
        map.grid();

        // Names: the few that say where one is come first.
        let middle = |(low, high): (Vec3, Vec3)| (low + high) * 0.5;
        let mut names: Vec<(Vec3, &str, Paint)> = Vec::new();
        names.extend(waters.iter().filter(|water| !water.is_river).map(|water| (middle(water.span), water.name.as_str(), WATER)));
        names.extend(ways.iter().filter_map(|way| Some((*way.line.get(way.line.len() / 2)?, way.name.as_str(), INK))));
        for one in placed.iter().filter(|one| one.kinds.iter().any(|kind| kind == "PlayerStart") || !one.tags.is_empty()) {
            map.dot(one.at, MARK);
            names.push((one.at, &one.name, MARK));
        }
        // Of many that are alike the drawing is enough.
        let mut alike: HashMap<(&str, String), usize> = HashMap::new();
        things.iter().for_each(|thing| *alike.entry((&thing.within, thing.kind())).or_default() += 1);
        let is_single = |thing: &&&Thing| alike.get(&(thing.within.as_str(), thing.kind())).is_none_or(|count| *count < 4);
        names.extend(things.iter().filter(is_single).map(|thing| (middle(thing.span), thing.name.as_str(), THING)));
        let font = Font::inter();
        let mut written: Vec<&str> = Vec::new();
        for (at, name, paint) in names {
            if written.contains(&name) {
                continue;
            }
            written.push(name);
            let short = name.rsplit('/').next().unwrap_or(name);
            if written.len() > NAMES || !map.name(&font, at, short, paint) {
                map.nameless += 1;
            }
        }
        map.numbers(&font);
        map
    }

    pub(crate) fn png(&self) -> Result<Vec<u8>, String> {
        encode_png_rgba(self.size[0] as u32, self.size[1] as u32, &self.pixels).map_err(|why| why.to_string())
    }

    /// What the image shows, for the text beside it.
    pub(crate) fn says(&self) -> String {
        format!("The map is seen from above, x goes to the right and z down, with a line every {} m.", m(self.step))
    }

    /// Marks a found place with its number.
    pub(super) fn ring(&mut self, at: Vec3, radius: f32, name: &str) {
        let (middle, wide) = (self.pixel(at), (radius * self.scale).max(6.0));
        let corner = |number: usize| middle + Vec2::from_angle(number as f32 / 32.0 * std::f32::consts::TAU) * wide;
        (0..32).for_each(|number| self.line(corner(number), corner(number + 1), 3.0, MARK));
        self.name(&Font::inter(), at, name, MARK);
    }

    fn pixel(&self, at: Vec3) -> Vec2 {
        (flat(at) - self.low) * self.scale + Vec2::new(LEFT as f32, TOP as f32)
    }

    /// Lays a color over a pixel, `much` from 0 to 1.
    fn dab(&mut self, x: i32, y: i32, paint: Paint, much: f32) {
        if x < 0 || y < 0 || x >= self.size[0] || y >= self.size[1] || much <= 0.0 {
            return;
        }
        let at = ((y * self.size[0] + x) * 4) as usize;
        for (own, new) in self.pixels[at..at + 3].iter_mut().zip(paint) {
            *own = (f32::from(*own) + (f32::from(new) - f32::from(*own)) * much.min(1.0)).round() as u8;
        }
    }

    fn ground(&mut self, land: &Land) {
        let survey = &land.survey;
        let [wide, deep] = [survey.size().x as usize, survey.size().y as usize];
        let height = |x: usize, z: usize| survey.spots()[z.min(deep - 1) * wide + x.min(wide - 1)].map(|spot| spot.height);
        for y in TOP..self.size[1] {
            for x in LEFT..self.size[0] {
                let at = self.low + (Vec2::new((x - LEFT) as f32, (y - TOP) as f32) + 0.5) / self.scale;
                let Some(number) = survey.number_of(at) else { continue };
                let Some(spot) = survey.spots()[number] else { continue };
                let (column, row) = (number % wide, number / wide);
                // Light from the upper left, as maps have it, and more of it than there is, so that low hills are seen.
                let rise = |a: Option<f32>, b: Option<f32>| a.zip(b).map_or(0.0, |(a, b)| (b - a) / survey.step());
                let along = Vec2::new(
                    rise(height(column.saturating_sub(1), row), height(column + 1, row)),
                    rise(height(column, row.saturating_sub(1)), height(column, row + 1)),
                );
                let light = 0.8 + (along.x + along.y) * 0.45 / (1.0 + along.length());
                let shares = spot.shares.unwrap_or([1.0, 0.0, 0.0, 0.0]);
                const LAYERS: [[f32; 3]; 4] = [[168.0, 186.0, 136.0], [186.0, 164.0, 130.0], [160.0, 160.0, 160.0], [222.0, 210.0, 168.0]];
                let paint = [0, 1, 2].map(|part| {
                    let own: f32 = shares.iter().zip(LAYERS).map(|(share, color)| share * color[part]).sum();
                    (own * light.clamp(0.35, 1.25)).clamp(0.0, 255.0) as u8
                });
                self.dab(x, y, paint, 1.0);
                let depth = land.water[number];
                if depth > 0.0 {
                    self.dab(x, y, WATER, (0.6 + depth * 0.1_f32).min(0.95));
                }
            }
        }
    }

    fn line(&mut self, from: Vec2, to: Vec2, wide: f32, paint: Paint) {
        let half = wide * 0.5;
        let (low, high) = ((from.min(to) - half - 1.0).floor().as_ivec2(), (from.max(to) + half + 1.0).ceil().as_ivec2());
        let (low, high) = (low.max(IVec2::new(LEFT, TOP)), high.min(IVec2::from(self.size)));
        let way = to - from;
        for y in low.y..high.y {
            for x in low.x..high.x {
                let at = Vec2::new(x as f32, y as f32) + 0.5;
                let part = ((at - from).dot(way) / way.length_squared().max(1e-6)).clamp(0.0, 1.0);
                let away = (from + way * part).distance(at);
                // Neighbouring pieces lie over each other, so nothing here is half transparent but the edge.
                if away < half + 0.5 {
                    self.dab(x, y, paint, half + 0.5 - away);
                }
            }
        }
    }

    fn rectangle(&mut self, (low, high): (Vec3, Vec3), paint: Paint, much: f32, edge: bool) {
        let (low, high) = (self.pixel(low).floor().as_ivec2(), self.pixel(high).ceil().as_ivec2());
        // What is smaller than a pixel is seen all the same.
        let high = high.max(low + 3);
        for y in low.y.max(TOP)..high.y.min(self.size[1]) {
            for x in low.x.max(LEFT)..high.x.min(self.size[0]) {
                let is_edge = edge && (x == low.x || y == low.y || x == high.x - 1 || y == high.y - 1);
                self.dab(x, y, paint, if is_edge { 1.0 } else { much });
            }
        }
    }

    fn dot(&mut self, at: Vec3, paint: Paint) {
        let at = self.pixel(at);
        self.line(at, at, 9.0, [255; 3]);
        self.line(at, at, 6.0, paint);
    }

    fn lines(&self, along: usize) -> impl Iterator<Item = (f32, i32)> + use<> {
        let (low, scale, step) = (self.low[along], self.scale, self.step);
        let (from, end) = ([LEFT, TOP][along], self.size[along]);
        let first = (low / step).ceil() as i32;
        (first..).map(move |number| number as f32 * step).map(move |at| (at, ((at - low) * scale) as i32 + from)).take_while(move |(_, pixel)| *pixel < end)
    }

    fn grid(&mut self) {
        for along in [0, 1] {
            for (at, pixel) in self.lines(along) {
                let much = if at == 0.0 { 0.6 } else { 0.25 };
                for other in [TOP, LEFT][along]..self.size[1 - along] {
                    let [x, y] = if along == 0 { [pixel, other] } else { [other, pixel] };
                    self.dab(x, y, INK, much);
                }
            }
        }
    }

    fn numbers(&mut self, font: &Font) {
        for along in [0, 1] {
            for (at, pixel) in self.lines(along) {
                let text = m(at);
                let wide = font_width(font, &text);
                let corner = if along == 0 { IVec2::new(pixel - wide / 2, 2) } else { IVec2::new(LEFT - 4 - wide, pixel - LETTERS as i32 / 2) };
                let corner = corner.max(IVec2::ZERO).min(IVec2::new(self.size[0] - wide, self.size[1] - LETTERS as i32 - 1));
                self.write(font, corner, &text, INK);
            }
        }
    }

    /// Writes a name beside its place, wherever there is room. Whether there was any.
    fn name(&mut self, font: &Font, at: Vec3, name: &str, paint: Paint) -> bool {
        let (at, wide) = (self.pixel(at).as_ivec2(), font_width(font, name) + 6);
        let high = LETTERS as i32 + 3;
        let corners = [
            IVec2::new(-wide / 2, -high / 2),
            IVec2::new(8, -high / 2),
            IVec2::new(-wide - 8, -high / 2),
            IVec2::new(-wide / 2, 8),
            IVec2::new(-wide / 2, -high - 8),
            IVec2::new(8, 8),
            IVec2::new(-wide - 8, -high - 8),
        ];
        let (least, most) = (IVec2::new(LEFT, TOP), IVec2::from(self.size));
        let free = corners.into_iter().map(|by| at + by).map(|corner| [corner, corner + IVec2::new(wide, high)]).find(|[low, high]| {
            let is_inside = low.cmpge(least).all() && high.cmple(most).all();
            is_inside && !self.taken.iter().any(|[from, to]| low.cmplt(*to).all() && high.cmpgt(*from).all())
        });
        let Some([low, high]) = free else { return false };
        self.taken.push([low, high]);
        for y in low.y..high.y {
            for x in low.x..high.x {
                self.dab(x, y, [255; 3], 0.8);
            }
        }
        self.write(font, low + IVec2::new(3, 1), name, paint.map(|part| (f32::from(part) * 0.6) as u8));
        true
    }

    /// Writes from the upper left corner of a line. Glyphs are placed from the line that letters stand on.
    fn write(&mut self, font: &Font, corner: IVec2, text: &str, paint: Paint) {
        let base = corner.y + (font.ascent(1.0) * letter_scale(font)).round() as i32;
        let mut pen = corner.x as f32;
        for letter in text.chars() {
            if let Some(glyph) = font.glyph_coverage(letter, LETTERS, GlyphStyle::default(), None) {
                for (at, much) in glyph.pixels.iter().enumerate() {
                    let (x, y) = (at as i32 % glyph.width as i32, at as i32 / glyph.width as i32);
                    self.dab(pen as i32 + glyph.left + x, base + glyph.top + y, paint, f32::from(*much) / 255.0);
                }
            }
            pen += advance(font, letter);
        }
    }
}

/// How far the next letter is. The height of the letters is that of the line, as `glyph_coverage` has it.
fn advance(font: &Font, letter: char) -> f32 {
    let mut own = [0; 4];
    font.measure(letter.encode_utf8(&mut own), letter_scale(font)).x
}

fn letter_scale(font: &Font) -> f32 {
    LETTERS / (font.ascent(1.0) + font.descent(1.0)).max(0.01)
}

fn font_width(font: &Font, text: &str) -> i32 {
    text.chars().map(|letter| advance(font, letter)).sum::<f32>().ceil() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tube_has_its_own_map_color() {
        let way = Way {
            name: "Cable".into(),
            kinds: vec!["Path3D".into(), "Tube3D".into()],
            line: vec![Vec3::new(3.0, 5.0, 7.0), Vec3::new(16.0, 5.0, 13.0)],
            width: [4.0; 2],
            length: 14.3,
        };
        let map = Map::of((Vec3::ZERO, Vec3::splat(20.0)), &None, (&[], &[], &[way], &[]));
        assert!(map.pixels.chunks_exact(4).any(|pixel| pixel[..3] == TUBE));
    }
}
