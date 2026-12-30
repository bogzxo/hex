//! What is in a scene as a whole, in lines that each say where it is.

use std::collections::BTreeMap;

use glam::{Vec2, Vec3};
use hidl_compiler::markers;
use horizon::components3d::{
    DirectionalLight3D, Environment3D, EnvironmentVolume3D, LightProbeVolume3D, OmniLight3D, ReflectionProbe3D, SpotLight3D, Streaming3D, Survey3D,
};
use horizon::scene::EntityId;
use horizon::nature::Weather;
use horizon::scene_view::join;

use super::super::super::document::{field_value, unquote};
use super::super::super::viewport3d::measure::{Field, Growth, Land, Placed, Thing, Water, Way};
use super::map::Map;
use super::{Known, last_word};

/// Ground that is flatter carries a house as it is, and steeper than the second one nobody walks up, in degrees.
const FLAT: f32 = 10.0;
const STEEP: f32 = 40.0;
/// So many things that are the same are said in one line.
const ALIKE: usize = 4;
/// The most lines of things, and of places with a kind or a tag.
const MOST_THINGS: usize = 30;
const MOST_PLACES: usize = 24;
/// A longer scene is told by its regions, in metres.
const LARGE: f32 = 600.0;
/// As many regions along its longer side.
const REGIONS: f32 = 8.0;

/// Whole metres, or one digit more for short ones.
pub(super) fn m(value: f32) -> String {
    let digit = if value.abs() < 100.0 { 10.0 } else { 1.0 };
    let value = (f64::from(value) * digit).round() / digit;
    if value == 0.0 { "0".to_owned() } else { value.to_string() }
}

/// A place on the ground as x and z.
pub(super) fn xz(at: Vec3) -> String {
    format!("({}, {})", m(at.x), m(at.z))
}

/// `6 x 3 x 5 m`, along x, y and z.
fn size(size: Vec3) -> String {
    format!("{} x {} x {} m", m(size.x), m(size.y), m(size.z))
}

fn percent(share: f32) -> String {
    match share * 100.0 {
        0.0 => "0 %".to_owned(),
        few if few < 1.0 => "under 1 %".to_owned(),
        many if many > 99.0 && many < 100.0 => "over 99 %".to_owned(),
        share => format!("{share:.0} %"),
    }
}

pub(super) fn number(value: u64) -> String {
    match value {
        0..10_000 => value.to_string(),
        10_000..1_000_000 => format!("{} k", value / 1_000),
        _ => format!("{:.1} M", value as f64 / 1e6),
    }
}

/// Lines that begin with what they are about, and what had no room.
#[derive(Default)]
struct Told {
    lines: Vec<String>,
    odd: Vec<String>,
    left: Vec<String>,
}

impl Told {
    fn say(&mut self, about: &str, what: String) {
        if !what.is_empty() {
            self.lines.push(format!("{about}: {what}"));
        }
    }

    /// Several of a kind, each in a line of its own below the first one.
    fn list(&mut self, about: &str, all: Vec<String>, most: usize, what: &str) {
        let more = all.len().saturating_sub(most);
        match all.as_slice() {
            [] => {}
            [one] => self.say(about, one.clone()),
            all => {
                self.lines.push(format!("{about}:"));
                self.lines.extend(all.iter().take(most).map(|line| format!("  {line}")));
            }
        }
        if more > 0 {
            self.left.push(format!("{more} more {what}"));
        }
    }
}

impl Known {
    /// Everything that somebody has to know who comes into this scene for the first time, with a map that has the same names.
    pub(super) fn overview(&self) -> (String, Option<Map>) {
        let (measurer, document) = (&self.measurer, &self.scene.document);
        let shores = measurer.shores();
        let land = measurer.land(None, &shores);
        let (waters, ways, things) = (measurer.waters(&shores), measurer.ways(), measurer.things(document));
        let (placed, fields) = (measurer.placed(), measurer.fields());
        let mut told = Told::default();

        let reach = measurer.reaches();
        let wide = reach.map_or(0.0, |(low, high)| (high - low).with_y(0.0).max_element());
        match reach {
            Some((low, high)) => told.say(
                &self.scene.name(),
                format!("{} x {} m, x from {} to {}, z from {} to {}{}.", m(high.x - low.x), m(high.z - low.z), m(low.x), m(high.x), m(low.z), m(high.z), self.cells()),
            ),
            None => told.say(&self.scene.name(), "nothing solid is in it.".to_owned()),
        }
        if let Some(land) = &land {
            self.terrain(land, &mut told);
        }
        told.list("Water", waters.iter().map(|water| self.water(water, &ways, &waters)).collect(), MOST_PLACES, "waters");
        let lines = ways.iter().filter(|way| !has(way, "River3D")).map(|way| way_line(way, self.painted_along(way), &mut told.odd)).collect();
        told.list("Ways", lines, MOST_PLACES, "ways");
        let buildings = measurer.all::<horizon::components3d::FloorPlan3D>().filter_map(|(id, _)| {
            let world = measurer.world();
            let name = measurer.path_of(id);
            if let Some(fault) = horizon::components3d::invalid_plan(world, id) {
                told.odd.push(format!("{name}, {fault}"));
            }
            for (child, fault) in horizon::components3d::invalid_openings(world, id) {
                told.odd.push(format!("{} has an opening fault, {fault}", measurer.path_of(child)));
            }
            let plan = horizon::components3d::floor_plan(world, id)?;
            let rooms = plan.rooms().ok()?;
            let area = rooms.iter().map(|room| room.area).sum::<f32>();
            let names = rooms.iter().take(8).map(|room| format!("{} on floor {} ({} m2)", room.name, room.floor + 1, m(room.area)))
                .collect::<Vec<_>>().join(", ");
            Some(format!("{name}, {} rooms and {} m2 total. {names}", rooms.len(), m(area)))
        }).collect();
        told.list("Buildings", buildings, MOST_PLACES, "buildings");
        self.plants(&fields, &placed, &mut told);
        if wide > LARGE {
            regions(reach.unwrap_or_default(), &land, (&things, &waters, &ways, &placed), &mut told);
        }
        self.stands(&things, wide > LARGE, &mut told);
        self.places(&placed, &mut told);
        self.light(&mut told);
        self.cost(&things, &mut told);

        if !measurer.missing.is_empty() {
            told.odd.push(format!("these files can't be read or are still being prepared, and nothing above counts them: {}", measurer.missing.join(", ")));
        }
        let map = reach.map(|reach| Map::of(reach, &land, (&things, &waters, &ways, &placed)));
        if let Some(count) = map.as_ref().map(|map| map.nameless).filter(|count| *count > 0) {
            told.left.push(format!("{count} {} on the map, for want of room", if count == 1 { "name" } else { "names" }));
        }
        told.odd.retain(|line| !line.is_empty());
        let odd = std::mem::take(&mut told.odd);
        if !odd.is_empty() {
            told.lines.push("Odd:".to_owned());
            told.lines.extend(odd.iter().map(|line| format!("  {line}.")));
        }
        let left = if told.left.is_empty() { "nothing".to_owned() } else { told.left.join(", ") };
        told.lines.push(format!("Left out: {left}."));
        (told.lines.join("\n"), map)
    }

    /// How the scene is loaded, if not as a whole.
    fn cells(&self) -> String {
        let Some(spec) = self.measurer.spec() else { return String::new() };
        let plan = horizon::scene3d::streaming::authored::plan(&spec, &Default::default());
        if !plan.streamed {
            return String::new();
        }
        let own = self.measurer.all::<Streaming3D>().map(|(_, streaming)| streaming.distance).find(|distance| *distance > 0.0);
        let distance = own.map_or("the distance of the quality".to_owned(), |distance| format!("{} m", m(distance)));
        format!(". The game loads it in {} cells, up to {distance} around the camera. All of them count here", plan.cells.len())
    }

    fn terrain(&self, land: &Land, told: &mut Told) {
        let survey = &land.survey;
        if let Some([lowest, highest]) = survey.range() {
            let [flat, steep] = [survey.share(|spot| spot.slope < FLAT), survey.share(|spot| spot.slope > STEEP)];
            let wet = land.wet();
            let wet = if wet > 0.0 { format!(" {} is under water.", percent(wet)) } else { String::new() };
            told.say(
                "Terrain",
                format!(
                    "from {} m high at {} to {} m at {}. {} is flat (under {FLAT}°), {} too steep to walk (over {STEEP}°).{wet}",
                    m(lowest.y),
                    xz(lowest),
                    m(highest.y),
                    xz(highest),
                    percent(flat),
                    percent(steep)
                ),
            );
        }
        // What lies on it, by the names of the layers.
        let mut parts: BTreeMap<String, usize> = BTreeMap::new();
        let mut unread = 0;
        let mut names = BTreeMap::new();
        for spot in survey.spots().iter().flatten() {
            let Some(shares) = spot.shares else {
                unread += 1;
                continue;
            };
            let most = (0..4).max_by(|a, b| shares[*a].total_cmp(&shares[*b])).unwrap_or(0);
            let name = names.entry((spot.land, most)).or_insert_with(|| self.layer_name(spot.land, most));
            *parts.entry(name.clone()).or_default() += 1;
        }
        let all: usize = parts.values().sum();
        let mut parts: Vec<(String, usize)> = parts.into_iter().collect();
        parts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let shares: Vec<String> = parts.iter().map(|(name, count)| format!("{name} {}", percent(*count as f32 / all.max(1) as f32))).collect();
        told.say("Ground", if shares.is_empty() { String::new() } else { format!("{}.", shares.join(", ")) });
        if unread > 0 {
            told.odd.push(format!("the mask of the terrain can't be read on {} of it", percent(unread as f32 / (all + unread) as f32)));
        }
    }

    /// The layer that lies along a way and not beside it, and on how much of its length. What a road is when nobody has built one.
    fn painted_along(&self, way: &Way) -> Option<(String, f32)> {
        /// So many places of it are looked at.
        const LOOKS: usize = 48;
        /// Metres beside it where the ground is that of the land again.
        const BESIDE: f32 = 1.5;
        let half = way.width[1] * 0.5;
        let flat = |at: Vec3| Vec2::new(at.x, at.z);
        let (mut on, mut all) = (BTreeMap::<String, usize>::new(), 0);
        let step = (way.line.len() / LOOKS).max(1);
        for pair in way.line.windows(2).step_by(step) {
            let (at, along) = (flat(pair[0]), (flat(pair[1]) - flat(pair[0])).normalize_or_zero());
            let reach = Vec2::splat(half + BESIDE * 2.0);
            let Some(land) = Survey3D::of(self.measurer.world(), Some([at - reach, at + reach]), 0.5) else { continue };
            let [mut inside, mut outside] = [[0.0_f32; 4]; 2];
            let mut ground = None;
            for (number, spot) in land.spots().iter().enumerate().filter_map(|(number, spot)| Some((number, spot.as_ref()?))) {
                let Some(shares) = spot.shares else { continue };
                let away = (land.place_of(number) - at).perp_dot(along).abs();
                let sum = if away <= half * 0.6 { &mut inside } else if away >= half + BESIDE { &mut outside } else { continue };
                ground = Some(spot.land);
                sum.iter_mut().zip(shares).for_each(|(sum, share)| *sum += share);
            }
            let Some(ground) = ground else { continue };
            let most = |sum: [f32; 4]| (0..4).max_by(|a, b| sum[*a].total_cmp(&sum[*b])).filter(|most| sum[*most] > 0.0);
            all += 1;
            if let Some(own) = most(inside).filter(|own| Some(*own) != most(outside)) {
                *on.entry(self.layer_name(ground, own)).or_default() += 1;
            }
        }
        let (layer, count) = on.into_iter().max_by_key(|(_, count)| *count)?;
        // A stretch of another ground that it goes over isn't painted for it.
        let share = count as f32 / all as f32;
        (share >= 0.4).then_some((layer, share))
    }

    /// The name that the scene has for a layer of a terrain, or else its color in the mask.
    pub(super) fn layer_name(&self, land: EntityId, part: usize) -> String {
        const COLORS: [&str; 4] = ["base", "red", "green", "blue"];
        let document = &self.scene.document;
        let index = self.measurer.index_of(land);
        let own = index.and_then(|index| {
            let layers = document.entities[index].components.iter().filter(|component| last_word(&component.kind) == "TerrainLayer3D");
            let color = |fields| field_value(fields, &document.source, &["paint"]).map_or("base", |paint| paint.rsplit('.').next().unwrap_or(paint));
            layers.filter(|layer| color(&layer.fields) == COLORS[part]).map(|layer| layer.name.clone()).find(|name| !name.is_empty())
        });
        own.unwrap_or_else(|| if part == 0 { "base".to_owned() } else { format!("layer {}", COLORS[part]) })
    }

    fn water(&self, water: &Water, ways: &[Way], waters: &[Water]) -> String {
        let (low, high) = water.span;
        if let Some(way) = ways.iter().find(|way| water.is_river && way.name == water.name) {
            let (from, to) = (way.line.first().copied().unwrap_or_default(), way.line.last().copied().unwrap_or_default());
            let is_in = |other: &&Water| !other.is_river && to.cmpge(other.span.0 - 1.0).all() && to.cmple(other.span.1.with_y(f32::MAX)).all();
            let into = waters.iter().find(is_in).map_or(String::new(), |lake| format!(" in {}", lake.name));
            let falls = if from.y - to.y > 0.1 { format!(", goes down {} m", m(from.y - to.y)) } else { String::new() };
            return format!("{}, a river of {} m from {} to {}{into}, {} wide, up to {} m deep{falls}", water.name, m(way.length), xz(from), xz(to), between(way.width), m(water.depth));
        }
        let middle = (low + high) * 0.5;
        format!("{}, {} x {} m around {}, its surface at {} m, up to {} m deep, {} m² of water", water.name, m(high.x - low.x), m(high.z - low.z), xz(middle), m(low.y), m(water.depth), m(water.area))
    }

    fn plants(&self, fields: &[Field], placed: &[Placed], told: &mut Told) {
        let grows = |growth: &Growth| match (growth.usual > 0.0, growth.painted > 0.0) {
            (true, true) => format!("everywhere, density {}, and changed by hand on {} m²", m(growth.usual), m(growth.painted)),
            (true, false) => format!("everywhere, density {}", (growth.usual * 100.0).round() / 100.0),
            (false, true) => format!("where it is painted, {} m²", m(growth.painted)),
            (false, false) => "nowhere, its density is 0".to_owned(),
        };
        let line = |field: &Field| {
            let mut kinds: Vec<String> = field.kinds.iter().map(|(name, growth)| format!("{name} {}", grows(growth))).collect();
            kinds.insert(0, format!("grass {}", grows(&field.blades)));
            format!("{}, {} x {} m around {}: {}", field.name, m(field.size.x), m(field.size.z), xz(field.at), kinds.join("; "))
        };
        told.list("Plants", fields.iter().map(line).collect(), MOST_PLACES, "plant fields");
        let has_ground = placed.iter().any(|one| one.kinds.iter().any(|kind| kind == "Terrain3D"));
        if fields.is_empty() && has_ground {
            told.say("Plants", "none, no PlantField3D.".to_owned());
        }
    }

    /// What stands there: things that are alike in one line, others each in its own, the largest first.
    fn stands(&self, things: &[Thing], is_large: bool, told: &mut Told) {
        let mut groups: BTreeMap<(&str, String), Vec<&Thing>> = BTreeMap::new();
        for thing in things {
            groups.entry((&thing.within, thing.kind())).or_default().push(thing);
        }
        let mut lines: Vec<(f32, String)> = Vec::new();
        for ((within, kind), all) in groups {
            if all.len() < ALIKE {
                lines.extend(all.iter().map(|thing| {
                    let (low, high) = thing.span;
                    let what = if thing.what.is_empty() { String::new() } else { format!(", {}", thing.what) };
                    (thing.ground(), format!("{}{what}, {} at {}, from {} m up", thing.name, size(high - low), xz((low + high) * 0.5), m(low.y)))
                }));
                continue;
            }
            let middles = all.iter().map(|thing| (thing.span.0 + thing.span.1) * 0.5);
            let Some((low, high)) = join(middles.map(|at| (at, at))) else { continue };
            let within = if within.is_empty() { String::new() } else { format!(" in {within}") };
            let area = ((high.x - low.x) * (high.z - low.z)).max(1.0);
            let dense = all.len() as f32 / area * 10_000.0;
            let most = all.iter().map(|thing| thing.ground()).sum();
            lines.push((most, format!("{} {kind}{within}, between {} and {}, {} on a hectare", all.len(), xz(low), xz(high), m(dense))));
        }
        lines.sort_by(|a, b| b.0.total_cmp(&a.0));
        let most = if is_large { MOST_THINGS / 2 } else { MOST_THINGS };
        told.list("Stands there", lines.into_iter().map(|(_, line)| line).collect(), most, "lines of smaller things (area lists them)");
    }

    /// Markers, tags, scripts, cameras and who plays.
    fn places(&self, placed: &[Placed], told: &mut Told) {
        let project = self.scene.project();
        let kinds: Vec<String> = project.texts.iter().flat_map(|text| markers::kinds(&hidl_syntax::parse(text, Default::default()).ast, &project.enums)).map(|kind| kind.name).collect();
        let list = |all: &[&Placed]| {
            let some: Vec<String> = all.iter().take(ALIKE).map(|one| format!("{} {}", one.name, xz(one.at))).collect();
            let more = if all.len() > some.len() { format!(" and {} more", all.len() - some.len()) } else { String::new() };
            format!("{}{more}", some.join(", "))
        };
        let mut lines = Vec::new();
        for kind in &kinds {
            let all: Vec<&Placed> = placed.iter().filter(|one| one.kinds.contains(kind)).collect();
            if !all.is_empty() {
                lines.push(format!("{kind}: {}", list(&all)));
            }
        }
        told.list("Markers", lines, MOST_PLACES, "kinds of markers");
        let mut tags: BTreeMap<&str, Vec<&Placed>> = BTreeMap::new();
        for one in placed {
            one.tags.iter().for_each(|tag| tags.entry(tag).or_default().push(one));
        }
        told.list("Tags", tags.iter().map(|(tag, all)| format!("{tag}: {}", list(all))).collect(), MOST_PLACES, "tags");
        let scripts: Vec<&str> = project.scripts.iter().map(|script| script.name.as_str()).filter(|name| !kinds.iter().any(|kind| kind == name)).collect();
        let used = scripts.iter().filter_map(|name| {
            let count = placed.iter().filter(|one| one.kinds.iter().any(|kind| kind == name)).count();
            (count > 0).then(|| if count == 1 { (*name).to_owned() } else { format!("{name} on {count}") })
        });
        let used: Vec<String> = used.collect();
        told.say("Scripts", if used.is_empty() { String::new() } else { format!("{}.", used.join(", ")) });
        let cameras: Vec<&Placed> = placed.iter().filter(|one| one.kinds.iter().any(|kind| kind == "Camera3D")).collect();
        let is_player = |one: &&Placed| one.tags.iter().any(|tag| tag.eq_ignore_ascii_case("player")) || one.kinds.iter().any(|kind| kind == "CharacterBody3D");
        let players: Vec<&Placed> = placed.iter().filter(is_player).collect();
        let player = if players.is_empty() { "Nobody to play is in the scene itself".to_owned() } else { format!("Player {}", list(&players)) };
        let camera = if cameras.is_empty() { "no camera".to_owned() } else { format!("camera {}", list(&cameras)) };
        told.say("Players", format!("{player}, {camera}."));
        self.empty_starts(&players, told);
    }

    /// A start that begins nobody, while nobody else plays.
    fn empty_starts(&self, players: &[&Placed], told: &mut Told) {
        if !players.is_empty() {
            return;
        }
        let (document, paths) = (&self.scene.document, self.scene.paths());
        for (index, entity) in document.entities.iter().enumerate() {
            let starts = entity.components.iter().filter(|component| last_word(&component.kind) == "PlayerStart");
            if starts.map(|start| field_value(&start.fields, &document.source, &["who"])).any(|who| who.is_none_or(|who| unquote(who).is_empty())) {
                told.odd.push(format!("{} has no `who`, so nobody starts there unless a script does it", paths[index]));
            }
        }
    }

    fn light(&self, told: &mut Told) {
        let measurer = &self.measurer;
        let environment = measurer.all::<Environment3D>().next().map(|(_, environment)| environment);
        let time = environment.and_then(|environment| environment.time_of_day);
        let mut said = Vec::new();
        match (time, measurer.all::<DirectionalLight3D>().next()) {
            (Some(hours), _) => {
                let runs = environment.filter(|environment| environment.day_length > 0.0).map(|environment| format!(", a day takes {} s", m(environment.day_length)));
                said.push(format!("{:02}:{:02} o'clock{}", hours as u32 % 24, (hours.fract() * 60.0) as u32, runs.unwrap_or_default()));
            }
            (None, Some((id, sun))) => {
                let to = -(measurer.place_of(id).matrix3 * Vec3::NEG_Z).normalize_or_zero();
                let toward = xz(Vec3::new(to.x, 0.0, to.z).normalize_or_zero());
                said.push(format!("{} {}° high in the direction {toward}, {} lux", measurer.path_of(id), to.y.asin().to_degrees().round(), number(sun.illuminance as u64)));
            }
            (None, None) => said.push("no sun and no time of day".to_owned()),
        }
        match environment {
            Some(environment) => {
                let fog = environment.fog.density;
                said.push(if fog > 0.0 { format!("fog density {fog}") } else { "no fog".to_owned() });
            }
            None => said.push("no Environment3D, so no sky of its own".to_owned()),
        }
        let weather = measurer.all::<Weather>().next().map(|(_, weather)| weather);
        let parts = weather.map(|w| [("wind", w.wind), ("rain", w.rain), ("snow", w.snow), ("clouds", w.clouds), ("mist", w.fog), ("thunder", w.thunder)]);
        let parts: Vec<String> = parts.into_iter().flatten().filter(|(_, much)| *much > 0.0).map(|(name, much)| format!("{name} {}", (much * 100.0).round() / 100.0)).collect();
        said.push(if parts.is_empty() { "clear and still weather".to_owned() } else { format!("weather with {}", parts.join(", ")) });
        let zones: Vec<String> = measurer.all::<EnvironmentVolume3D>().map(|(id, _)| measurer.path_of(id)).collect();
        if !zones.is_empty() {
            said.push(format!("zones with another environment {}", zones.join(", ")));
        }
        told.say("Light", format!("{}.", said.join(", ")));
    }

    /// What costs time in each frame, as far as a scene says it.
    fn cost(&self, things: &[Thing], told: &mut Told) {
        let mut said = Vec::new();
        let mut models: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
        for thing in things.iter().filter(|thing| thing.triangles > 0) {
            let model = models.entry(&thing.what).or_default();
            *model = (model.0 + 1, model.1 + thing.triangles);
        }
        let all: u64 = models.values().map(|(_, triangles)| triangles).sum();
        if let Some((name, (count, triangles))) = models.iter().max_by_key(|(_, (_, triangles))| *triangles) {
            said.push(format!("{} triangles in models before LOD, {} of them in {count} {name}", number(all), number(*triangles)));
        }
        let lamps = self.measurer.all::<OmniLight3D>().map(|(id, lamp)| (id, lamp.cast_shadows, lamp.range)).chain(self.measurer.all::<SpotLight3D>().map(|(id, lamp)| (id, lamp.cast_shadows, lamp.range)));
        let lamps: Vec<_> = lamps.collect();
        if !lamps.is_empty() {
            said.push(format!("{} lamps, {} with shadows", lamps.len(), lamps.iter().filter(|(_, shadows, _)| *shadows).count()));
        }
        let probes: Vec<_> = self.measurer.all::<LightProbeVolume3D>().collect();
        if !probes.is_empty() {
            // Beside them there is no bounced light, so it is said where they are.
            let place = |(id, volume): &(EntityId, &LightProbeVolume3D)| {
                format!("{} x {} m around {}", m(volume.size.x), m(volume.size.z), xz(self.measurer.place_of(*id).translation.into()))
            };
            let some: Vec<String> = probes.iter().take(ALIKE).map(place).collect();
            let more = if probes.len() > some.len() { format!(" and {} more volumes", probes.len() - some.len()) } else { String::new() };
            let all = self.measurer.reaches().map_or(String::new(), |(low, high)| format!(" of the {} x {} m", m(high.x - low.x), m(high.z - low.z)));
            said.push(format!("{} light probes on {}{more}{all}", number(probes.iter().map(|(_, volume)| volume.count()).sum()), some.join(", ")));
        }
        let mirrors = self.measurer.all::<ReflectionProbe3D>().count();
        if mirrors > 0 {
            said.push(format!("{mirrors} reflection probes"));
        }
        told.say("Cost", if said.is_empty() { String::new() } else { format!("{}.", said.join(", ")) });
    }
}

fn has(way: &Way, kind: &str) -> bool {
    way.kinds.iter().any(|own| own == kind)
}

fn between([least, most]: [f32; 2]) -> String {
    if most - least < 0.05 { format!("{} m", m(most)) } else { format!("{} to {} m", m(least), m(most)) }
}

fn way_line(way: &Way, painted: Option<(String, f32)>, odd: &mut Vec<String>) -> String {
    let (from, to) = (way.line.first().copied().unwrap_or_default(), way.line.last().copied().unwrap_or_default());
    let what = if has(way, "Road3D") {
        "a road".to_owned()
    } else if has(way, "PathMesh3D") {
        "a path with models".to_owned()
    } else if has(way, "Tube3D") {
        "a path with a cable, rope or pipe".to_owned()
    } else if let Some((layer, share)) = painted {
        format!("a path with {layer} painted on the ground along {} of it,", percent(share))
    } else {
        // Whoever only walks along it needs no more.
        if way.name.to_lowercase().contains("road") {
            odd.push(format!("{} is only a Path3D and nothing is painted along it, so no road is to be seen", way.name));
        }
        "a path that draws nothing".to_owned()
    };
    // Where it goes in between, so that nobody has to ask for a line that is nearly straight.
    let middle = way.line.get(way.line.len() / 2).copied().unwrap_or(from);
    format!("{}, {what} of {} m from {} over {} to {}, {} wide", way.name, m(way.length), xz(from), xz(middle), xz(to), between(way.width))
}

/// A square of a large scene in one line each.
fn regions((low, high): (Vec3, Vec3), land: &Option<Land>, (things, waters, ways, placed): (&[Thing], &[Water], &[Way], &[Placed]), told: &mut Told) {
    let step = super::map::round_step((high - low).with_y(0.0).max_element() / REGIONS);
    let from = (Vec2::new(low.x, low.z) / step).floor().as_ivec2();
    let to = (Vec2::new(high.x, high.z) / step).ceil().as_ivec2();
    let mut lines = Vec::new();
    let mut empty = 0;
    for z in from.y..to.y {
        for x in from.x..to.x {
            let corner = Vec2::new(x as f32, z as f32) * step;
            let is_in = |at: Vec3| at.x >= corner.x && at.x < corner.x + step && at.z >= corner.y && at.z < corner.y + step;
            let mut said = Vec::new();
            let mut count: BTreeMap<String, usize> = BTreeMap::new();
            for thing in things.iter().filter(|thing| is_in((thing.span.0 + thing.span.1) * 0.5)) {
                *count.entry(thing.kind()).or_default() += 1;
            }
            let mut count: Vec<(String, usize)> = count.into_iter().collect();
            count.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
            said.extend(count.iter().take(4).map(|(what, count)| format!("{count} {what}")));
            if count.len() > 4 {
                said.push(format!("{} other kinds", count.len() - 4));
            }
            let touches = |(low, high): (Vec3, Vec3)| low.x < corner.x + step && high.x > corner.x && low.z < corner.y + step && high.z > corner.y;
            said.extend(waters.iter().filter(|water| touches(water.span)).map(|water| water.name.clone()));
            said.extend(ways.iter().filter(|way| !has(way, "River3D") && way.line.iter().any(|at| is_in(*at))).map(|way| way.name.clone()));
            let marks = placed.iter().filter(|one| is_in(one.at) && !one.tags.is_empty()).count();
            if marks > 0 {
                said.push(format!("{marks} with tags"));
            }
            if said.is_empty() {
                empty += 1;
                continue;
            }
            let heights = land.iter().flat_map(|land| {
                let spots = land.survey.spots().iter().enumerate();
                spots.filter_map(|(number, spot)| Some((land.survey.place_of(number), spot.as_ref()?.height)))
            });
            let inside = heights.filter(|(at, _)| is_in(Vec3::new(at.x, 0.0, at.y))).map(|(_, height)| height);
            let [least, most] = inside.fold([f32::MAX, f32::MIN], |[least, most], height| [least.min(height), most.max(height)]);
            let high = if least <= most { format!(", {} to {} m high", m(least), m(most)) } else { String::new() };
            lines.push(format!("x {} z {}{high}: {}", m(corner.x), m(corner.y), said.join(", ")));
        }
    }
    let empty = if empty > 0 { format!(", {empty} others have only ground") } else { String::new() };
    told.list(&format!("Regions of {} x {0} m by their corner with the least x and z{empty}", m(step)), lines, 64, "regions");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_with_cables_or_models_are_named_by_what_they_have() {
        let mut way = Way {
            name: "Road to the ridge".into(),
            kinds: vec!["Path3D".into(), "Tube3D".into()],
            line: vec![Vec3::ZERO, Vec3::X * 20.0],
            width: [4.0; 2],
            length: 20.0,
        };
        let mut odd = Vec::new();
        assert!(way_line(&way, None, &mut odd).contains("a path with a cable, rope or pipe"));
        way.kinds[1] = "PathMesh3D".into();
        assert!(way_line(&way, None, &mut odd).contains("a path with models"));
        assert!(odd.is_empty());
    }
}
