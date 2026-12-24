//! The small picture of a model on its card among the assets, drawn by the processor. It is made from the mesh
//! that physics uses, which is in memory anyway and coarse, so it needs no renderer and no window.

use glam::{Vec2, Vec3};
use horizon::render3d::nanite::CollisionMesh;
use horizon::render3d::nanite::mesh3d::import::ImportedMaterial;
use horizon_graphics::{Filter, Image};

/// The side of the picture, and how many samples a pixel has along each axis.
const SIDE: usize = 64;
const SAMPLES: usize = 3;
/// The empty rim, in pixels.
const RIM: f32 = 3.0;

/// What a model without a colour gets.
pub(super) const GREY: [f32; 3] = [0.86, 0.87, 0.9];

/// From the light that a material sends back to what a screen shows.
pub(super) fn shown(color: [f32; 4]) -> [f32; 3] {
    [color[0], color[1], color[2]].map(|part| part.clamp(0.0, 1.0).powf(1.0 / 2.2))
}

/// The colour of a triangle by its number, from the materials a model came with and the slot of each triangle.
pub(super) fn colors_of(materials: &[Option<ImportedMaterial>], mesh: &CollisionMesh) -> impl Fn(usize) -> [f32; 3] + use<> {
    let one = |material: &Option<ImportedMaterial>| {
        material.as_ref().map_or(Vec3::from(GREY), |material| {
            // One with a map is white here, which is the grey of the others.
            Vec3::from(shown(material.base_color.to_array())) * Vec3::from(GREY)
        })
    };
    let colors: Vec<[f32; 3]> = materials.iter().map(|material| one(material).to_array()).collect();
    let slots = mesh.slots.clone();
    move |triangle| {
        let slot = slots.get(triangle).copied().unwrap_or(0);
        colors.get(usize::from(slot)).copied().unwrap_or(GREY)
    }
}

/// A model from above and from one side, as large as fits, with a colour for each triangle, by its number. Nothing
/// when it has no surface.
pub(super) fn draw_colored(
    positions: &[[f32; 3]],
    triangles: &[[u32; 3]],
    color: impl Fn(usize) -> [f32; 3],
) -> Option<Image> {
    let back = Vec3::new(0.6, 0.5, 1.0).normalize();
    let right = Vec3::Y.cross(back).normalize();
    let up = back.cross(right);
    let light = (up * 0.8 + back * 0.6 - right * 0.4).normalize();
    // Right, down, and towards the eye.
    let seen: Vec<Vec3> = positions
        .iter()
        .map(|at| Vec3::from(*at))
        .map(|at| Vec3::new(at.dot(right), -at.dot(up), at.dot(back)))
        .collect();
    let used = || triangles.iter().flatten().filter_map(|at| seen.get(*at as usize)).filter(|at| at.is_finite());
    let low = used().copied().reduce(Vec3::min)?;
    let high = used().copied().reduce(Vec3::max)?;
    let size = (high - low).truncate();
    let wide = SIDE * SAMPLES;
    let room = wide as f32 - RIM * 2.0 * SAMPLES as f32;
    let scale = room / size.max_element().max(1e-6);
    let from = Vec2::splat(wide as f32 * 0.5) - (low + high).truncate() * 0.5 * scale;

    let mut depth = vec![f32::MIN; wide * wide];
    let mut shade = vec![Vec3::ZERO; wide * wide];
    for (number, triangle) in triangles.iter().enumerate() {
        let [Some(a), Some(b), Some(c)] = triangle.map(|at| seen.get(at as usize).filter(|at| at.is_finite())) else {
            continue;
        };
        let normal = {
            let [a, b, c] = triangle.map(|at| Vec3::from(positions[at as usize]));
            let normal = (b - a).cross(c - a).normalize_or_zero();
            // Both sides of a sheet are to be seen.
            if normal.dot(back) < 0.0 { -normal } else { normal }
        };
        let bright = Vec3::from(color(number)) * (0.3 + 0.7 * normal.dot(light).max(0.0));
        let [p, q, r] = [a, b, c].map(|at| at.truncate() * scale + from);
        let area = (q - p).perp_dot(r - p);
        if area.abs() < 1e-9 {
            continue;
        }
        let least = p.min(q).min(r).floor().max(Vec2::ZERO).as_uvec2();
        let most = p.max(q).max(r).ceil().min(Vec2::splat(wide as f32)).max(Vec2::ZERO).as_uvec2();
        for y in least.y..most.y {
            for x in least.x..most.x {
                let at = Vec2::new(x as f32, y as f32) + 0.5;
                let (u, v, w) = ((q - at).perp_dot(r - at) / area, (r - at).perp_dot(p - at) / area, (p - at).perp_dot(q - at) / area);
                let place = y as usize * wide + x as usize;
                let near = u * a.z + v * b.z + w * c.z;
                if u >= 0.0 && v >= 0.0 && w >= 0.0 && near > depth[place] {
                    (depth[place], shade[place]) = (near, bright);
                }
            }
        }
    }

    let mut out = Vec::with_capacity(SIDE * SIDE * 4);
    for place in 0..SIDE * SIDE {
        let (x, y) = (place % SIDE * SAMPLES, place / SIDE * SAMPLES);
        let samples = (0..SAMPLES * SAMPLES).map(|i| (y + i / SAMPLES) * wide + x + i % SAMPLES);
        let (sum, count) = samples.filter(|at| depth[*at] > f32::MIN).fold((Vec3::ZERO, 0), |(sum, count), at| (sum + shade[at], count + 1));
        let shown = if count == 0 { Vec3::ZERO } else { sum / count as f32 };
        out.extend(shown.to_array().map(|part| (part * 255.0) as u8));
        out.push((count * 255 / (SAMPLES * SAMPLES)) as u8);
    }
    out.iter().skip(3).step_by(4).any(|alpha| *alpha > 0).then_some(())?;
    Image::from_rgba(SIDE as u32, SIDE as u32, out, Filter::Linear).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_triangle_has_the_colour_of_its_material() {
        let of = |red, green, blue| {
            let base_color = glam::Vec4::new(red, green, blue, 1.0);
            Some(ImportedMaterial { base_color, ..ImportedMaterial::default() })
        };
        let plain = CollisionMesh::default();
        let [red, green, blue] = colors_of(&[of(0.95, 0.4, 0.2)], &plain)(0);
        assert!(red > green + 0.15 && green > blue + 0.1, "copper: {red} {green} {blue}");
        let two = CollisionMesh { slots: [1, 0].into(), ..CollisionMesh::default() };
        let color = colors_of(&[of(1.0, 0.0, 0.0), of(0.0, 1.0, 0.0)], &two);
        assert!(color(0)[1] > 0.5 && color(0)[0] < 0.1, "{:?}", color(0));
        assert!(color(1)[0] > 0.5 && color(1)[1] < 0.1, "{:?}", color(1));
        for none in [&[][..], &[None], &[of(1.0, 1.0, 1.0)]] {
            assert_eq!(colors_of(none, &plain)(0), GREY);
        }
    }

    #[test]
    fn a_box_fills_its_picture_and_has_three_shades() {
        let corners: Vec<[f32; 3]> = (0..8).map(|i| [i & 1, i >> 1 & 1, i >> 2 & 1].map(|x| x as f32 * 2.0)).collect();
        let sides = [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]];
        let triangles: Vec<[u32; 3]> = sides.iter().flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]]).collect();
        let draw = |triangles: &[[u32; 3]]| draw_colored(&corners, triangles, |_| GREY);
        let picture = draw(&triangles).unwrap();
        let pixels: Vec<[u8; 4]> = picture.rgba().as_chunks::<4>().0.to_vec();
        assert_eq!(pixels.len(), SIDE * SIDE);
        assert_eq!(pixels[0][3], 0);
        assert_eq!(pixels[SIDE * SIDE / 2 + SIDE / 2][3], 255);
        let whole = pixels.iter().filter(|pixel| pixel[3] == 255);
        let mut shades: Vec<u8> = whole.map(|pixel| pixel[0]).collect();
        shades.sort_unstable();
        shades.dedup();
        assert!(shades.len() >= 3, "{shades:?}");
        assert!(draw(&[]).is_none());
        // Numbers of vertices that don't exist are left out.
        assert!(draw(&[[0, 1, 99]]).is_none());
    }
}
