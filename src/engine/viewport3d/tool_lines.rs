//! Guides that use the scene depth while their labels and controls stay on the canvas.

use glam::Vec3;
use horizon::render3d::{DebugDraw3D, DebugDrawing3D, DebugGeometry3D, DebugOcclusion3D, DebugVertex3D};
use horizon::scene::World;
use horizon_core::Color;

pub(super) fn path(drawing: &mut DebugGeometry3D, points: impl IntoIterator<Item = Vec3>, width: f32, color: Color) {
    let mut points = points.into_iter();
    let Some(mut from) = points.next() else { return };
    for to in points {
        if from != to {
            drawing.stroke([from, to].map(|position| DebugVertex3D { position, color }), width);
        }
        from = to;
    }
}

struct Drawing {
    geometry: DebugGeometry3D,
    handle: DebugDrawing3D,
}

pub(super) fn present(world: &mut World, geometry: DebugGeometry3D) {
    let current = world.resources.get::<Drawing>();
    if current.is_some_and(|drawing| drawing.geometry == geometry)
        && world.resources.get::<DebugDraw3D>().is_some()
    {
        return;
    }
    let old = world.resources.remove::<Drawing>();
    if geometry.is_empty() {
        if let Some(old) = old
            && let Some(drawings) = world.resources.get_mut::<DebugDraw3D>()
        {
            drawings.remove(old.handle);
        }
        return;
    }
    let drawings = world.resources.get_or_default::<DebugDraw3D>();
    let updated = old.filter(|old| drawings.replace(old.handle, geometry.clone(), DebugOcclusion3D::Dashed));
    let handle = updated.map_or_else(
        || drawings.keep(geometry.clone(), DebugOcclusion3D::Dashed),
        |old| old.handle,
    );
    world.resources.insert(Drawing { geometry, handle });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_tool_path_reuses_its_drawing_and_an_empty_path_removes_it() {
        let mut world = World::new();
        let mut drawing = DebugGeometry3D::default();
        path(&mut drawing, [Vec3::ZERO, Vec3::X, Vec3::ONE], 3.0, Color::WHITE);
        present(&mut world, drawing.clone());
        let first = world.resources.get::<DebugDraw3D>().unwrap().revision();
        assert_ne!(first, 0);
        present(&mut world, drawing);
        assert_eq!(world.resources.get::<DebugDraw3D>().unwrap().revision(), first);
        present(&mut world, DebugGeometry3D::default());
        assert!(world.resources.get::<DebugDraw3D>().unwrap().is_empty());
    }
}
