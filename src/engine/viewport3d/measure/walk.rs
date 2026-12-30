//! Where somebody gets to on foot in a scene that nobody plays, over its terrain, what stands there and through shallow water.

use glam::{Vec2, Vec3};
use horizon::components3d::{NavMesh3D, Shores3D};
use horizon::walk::{Figure, Finder, Ground, Way};

use super::*;

/// The longest side of a box in which the ground is made as it is, in metres. In a larger one only a part around the question counts.
const MOST: f32 = 600.0;
/// Metres above and below everything in it.
const ABOVE: f32 = 4.0;
/// Nobody needs more room to each side, in metres. A person goes through a door that is too narrow for larger figures of a game.
const SLIM: f32 = 0.3;

/// The ground of a scene for whoever walks, as an engine makes it for the figures of a game.
pub(in crate::engine) struct OnFoot {
    ground: Ground,
}

/// The way to a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) enum Reached {
    /// After so many metres.
    After(f32),
    /// There is ground, but no way leads to it. This is the nearest place that can be reached.
    UpTo(Vec3),
    /// Nobody can stand there.
    NoGround,
    /// It is outside of the box in which the ground was looked at.
    Unknown,
}

impl Measurer {
    /// Makes the ground between two corners, or of all of the scene. `None` where it is too large or nothing is there.
    pub fn on_foot(&self, corners: Option<[Vec2; 2]>, shores: &Shores3D, goes_on: &dyn Fn() -> bool) -> Option<OnFoot> {
        let (low, high) = self.reaches()?;
        let [from, to] = corners.unwrap_or([Vec2::new(low.x, low.z), Vec2::new(high.x, high.z)]);
        let low = Vec3::new(from.x.max(low.x), low.y - ABOVE, from.y.max(low.z));
        let high = Vec3::new(to.x.min(high.x), high.y + ABOVE, to.y.min(high.z));
        // A scene that has figures of its own says how large they are.
        let mut own = self.all::<NavMesh3D>().next().map(|(_, own)| own.clone()).unwrap_or_default();
        own.radius = own.radius.min(SLIM);
        self.make_ground(low, high, &own, shores, goes_on)
    }

    /// Preview an authored navigation area with its configured agent dimensions.
    pub fn navigation(&self, area: Option<&(NavMesh3D, Vec3)>, goes_on: &dyn Fn() -> bool) -> Result<OnFoot, String> {
        let shores = self.shores();
        let default = NavMesh3D::default();
        let (low, high, own) = if let Some((own, middle)) = area {
            let half = own.size * 0.5;
            (*middle - half, *middle + half, own)
        } else {
            let (low, high) = self.reaches().ok_or("There is no walkable geometry in this scene.")?;
            (low - Vec3::Y * ABOVE, high + Vec3::Y * ABOVE, &default)
        };
        if (high - low).with_y(0.0).max_element() > MOST {
            let advice = if area.is_some() { "Select a smaller NavMesh3D." } else { "Add a NavMesh3D around the part to preview." };
            return Err(format!("The navigation preview covers up to {MOST:.0} m on either horizontal side. {advice}"));
        }
        self.make_ground(low, high, own, &shores, goes_on).ok_or_else(|| "The navigation mesh could not be built in this area.".to_owned())
    }

    fn make_ground(&self, low: Vec3, high: Vec3, own: &NavMesh3D, shores: &Shores3D, goes_on: &dyn Fn() -> bool) -> Option<OnFoot> {
        if (high - low).with_y(0.0).max_element() > MOST {
            return None;
        }
        let figure = Figure { radius: own.radius, height: own.height, step_height: own.step_height, slope_limit: own.slope_limit };
        let mut ground = Ground::new(low, high, figure).ok()?;
        let has_water = !shores.waters().is_empty();
        let is_deep = |at: Vec3| has_water && shores.at(at).is_some_and(|water| water.surface - at.y > own.wade_depth);
        let mut triangles: Vec<[Vec3; 3]> = Vec::new();
        let tiles: Vec<_> = ground.tiles().collect();
        for tile in tiles {
            if !goes_on() {
                return None;
            }
            triangles.clear();
            let (low, high) = ground.around(tile);
            self.land_triangles(low, high, &mut triangles);
            let there = self.solids.iter().filter(|solid| solid.carries && solid.span.0.cmple(high).all() && solid.span.1.cmpge(low).all());
            for solid in there {
                let is_in = |triangle: &&[Vec3; 3]| {
                    let [a, b, c] = **triangle;
                    a.min(b).min(c).cmple(high).all() && a.max(b).max(c).cmpge(low).all()
                };
                triangles.extend(self.triangles(solid).iter().filter(is_in));
            }
            // What lies under deep water is no ground, and a bridge over it is.
            triangles.retain(|[a, b, c]| !is_deep((*a + *b + *c) / 3.0));
            ground.make(tile, &triangles, &[]).ok()?;
        }
        Some(OnFoot { ground })
    }

    /// The triangles of the terrains in a box.
    fn land_triangles(&self, low: Vec3, high: Vec3, into: &mut Vec<[Vec3; 3]>) {
        let world = self.world();
        for (_, land) in &self.lands {
            land.triangles(world, low, high, into);
        }
    }
}

impl OnFoot {
    pub fn surface(&self, each: impl FnMut(horizon::walk::Tile, [Vec3; 3])) {
        self.ground.surface(each);
    }

    /// Corners of the route and whether it reaches the goal. For a disconnected route, the last corner is the closest it got.
    pub fn route(&self, from: Vec3, to: Vec3) -> Option<(Vec<Vec3>, bool)> {
        let mut finder = Finder::new(&self.ground)?;
        let within = self.ground.figure().radius * 3.0;
        let (from, to) = finder.stand(from, within).zip(finder.stand(to, within))?;
        let mut way = Way::default();
        finder.search(from, to, &mut way);
        if way.is_empty() {
            return Some((vec![from.place], false));
        }
        // Finder gives the turns and destination. A drawn route needs the first point too.
        let route = std::iter::once(from.place).chain(finder.corners(&way)).collect();
        Some((route, way.is_whole()))
    }

    /// How somebody gets from one place to another.
    pub fn reach(&self, from: Vec3, to: Vec3) -> Reached {
        let within = self.ground.figure().radius * 3.0;
        if !self.ground.holds(to) || !self.ground.holds(from) {
            return Reached::Unknown;
        }
        let straight = from.distance(to);
        let Some(mut finder) = Finder::new(&self.ground) else { return Reached::Unknown };
        let Some((from, to)) = finder.stand(from, within).zip(finder.stand(to, within)) else { return Reached::NoGround };
        let mut way = Way::default();
        finder.search(from, to, &mut way);
        if way.is_empty() {
            return Reached::UpTo(from.place);
        }
        if !way.is_whole() {
            return Reached::UpTo(way.end());
        }
        let mut last = from.place;
        let metres: f32 = finder.corners(&way).into_iter().map(|corner| std::mem::replace(&mut last, corner).distance(corner)).sum();
        // The ground is made of cells, so its ends lie a little beside both places.
        Reached::After(metres.max(straight))
    }

    /// Who walks, in words.
    pub fn says(&self) -> String {
        let Figure { radius, height, step_height, .. } = self.ground.figure();
        format!("{} m wide and {height} m high, steps up to {step_height} m", radius * 2.0)
    }

    /// The ground that is nearest to a place.
    pub fn stand(&self, at: Vec3, within: f32) -> Option<Vec3> {
        Finder::new(&self.ground)?.stand(at, within).map(|spot| spot.place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_has_a_route_and_uses_the_authored_agent_size() {
        let folder = tempfile::tempdir().unwrap();
        let document = Document::parse(
            folder.path().join("Nav.scene.hor"),
            "scene 3d\nentity Floor {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D floor { size: (16, 1, 16) },\n}\n".to_owned(),
        ).unwrap();
        let measured = Measurer::new(Library3D::new(folder.path()), &document, &|| true);
        let agent = |radius| {
            let mesh = NavMesh3D { radius, size: Vec3::new(20.0, 8.0, 20.0), ..Default::default() };
            measured.navigation(Some(&(mesh, Vec3::ZERO)), &|| true).unwrap()
        };
        let narrow = agent(0.25);
        let wide = agent(1.0);
        let width = |ground: &OnFoot| {
            let mut furthest = 0.0_f32;
            ground.surface(|_, triangle| {
                for at in triangle {
                    furthest = furthest.max(at.x.abs());
                }
            });
            furthest
        };
        assert!(width(&wide) > 2.0 && width(&wide) + 0.25 < width(&narrow));
        let (path, whole) = wide.route(-Vec3::X * 3.0, Vec3::X * 3.0).unwrap();
        assert!(whole && path.len() >= 2, "{path:?}");
        assert!((path[0].x + 3.0).abs() < 0.1 && (path.last().unwrap().x - 3.0).abs() < 0.1, "{path:?}");
    }

    #[test]
    fn navigation_names_the_limit_before_trying_an_oversize_area() {
        let folder = tempfile::tempdir().unwrap();
        let document = Document::parse(folder.path().join("Nav.scene.hor"), "scene 3d\nentity Floor { PrototypeBlock3D floor {} }\n".into()).unwrap();
        let measured = Measurer::new(Library3D::new(folder.path()), &document, &|| true);
        let area = NavMesh3D { size: Vec3::new(MOST + 1.0, 8.0, 20.0), ..Default::default() };
        let why = measured.navigation(Some(&(area, Vec3::ZERO)), &|| true).err().unwrap();
        assert!(why.contains("600 m") && why.contains("smaller NavMesh3D"), "{why}");
    }
}
