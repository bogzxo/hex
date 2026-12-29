use std::path::Path;

use horizon_agent::Cancel;

use super::super::measure::Measuring;
use super::*;

fn block(name: &str, at: [f32; 3], size: [f32; 3], more: &str) -> String {
    let [x, y, z] = at;
    let [wide, high, deep] = size;
    format!("entity {name} {{\n    position: ({x}, {y}, {z}),\n{more}    PrototypeBlock3D block {{ size: ({wide}, {high}, {deep}) }},\n}}\n")
}

/// A floor with what is right and what is wrong on it. The floor is at 0.
fn yard() -> String {
    let mut yard = "scene 3d\n".to_owned();
    yard += &block("Floor", [0.0, -0.5, 0.0], [40.0, 1.0, 40.0], "");
    yard += &block("Table", [5.0, 0.5, 0.0], [2.0, 1.0, 2.0], "");
    yard += &block("Vase", [5.0, 1.2, 0.0], [0.2, 0.4, 0.2], "    tags: [loot],\n");
    yard += &block("Cloud", [-5.0, 4.0, 0.0], [2.0, 1.0, 2.0], "");
    yard += &block("Post", [5.8, 1.0, 0.0], [0.3, 2.0, 0.3], "");
    yard += &block("Rock", [-10.0, 0.5, 10.0], [2.0, 1.0, 2.0], "");
    yard += "entity Way {\n    position: (-15, 0, 10),\n    Path3D path {\n        points: [(0, 0, 0), (30, 0, 0)],\n        width: 3,\n    },\n}\n";
    yard += "entity Begin {\n    position: (0, 0, 5),\n    PlayerStart start {},\n}\n";
    yard
}

fn asked(whole: Whole) -> Result<(String, Option<Map>), String> {
    Measuring::default().world(Path::new("."), Path::new("Yard.scene.hor"), yard(), whole, &Cancel::default())
}

#[test]
fn an_overview_names_what_is_there_and_what_is_odd() {
    let (said, map) = asked(Whole::Overview).expect("a yard");
    for part in ["Yard.scene.hor: 40 x 40 m, x from -20 to 20", "Rock, box, 2 x 1 x 2 m at (-10, 10)", "Way, a path that draws nothing of 30 m from (-15, 10)", "loot: Vase (5, 0)", "Left out: 1 name on the map, for want of room."] {
        assert!(said.contains(part), "{part} is missing in\n{said}");
    }
    let png = map.expect("a map").png().expect("an image");
    assert!(png.starts_with(b"\x89PNG"));
}

#[test]
fn only_what_has_the_same_name_is_one_line() {
    let mut scene = yard();
    (1..=5).for_each(|number| scene += &block(&format!("Pole_{number}"), [number as f32, 1.0, -8.0], [0.2, 2.0, 0.2], ""));
    let ask = |whole| Measuring::default().world(Path::new("."), Path::new("Yard.scene.hor"), scene.clone(), whole, &Cancel::default()).expect("a yard").0;
    let said = ask(Whole::Overview);
    assert!(said.contains("5 Pole, box, between (1, -8) and (5, -8)") && said.contains("Vase, box") && said.contains("Cloud, box"), "{said}");
    let said = ask(Whole::Area { at: Spot::At(vec![3.0, -8.0]), radius: Some(4.0) });
    assert!(said.contains("5 Pole, box, the nearest (3, -8)"), "{said}");
}

#[test]
fn a_check_finds_what_is_wrong_and_nothing_else() {
    let (said, _) = asked(Whole::Check { at: None, radius: None }).expect("a yard");
    assert!(said.contains("Cloud at (-5, 0) floats 3.5 m over the ground"), "{said}");
    assert!(said.contains("Post goes through Table"), "{said}");
    assert!(said.contains("Rock stands on Way"), "{said}");
    assert!(said.contains("1 floating") && said.contains("1 through each other") && said.contains("1 on a road"), "{said}");
    // Only what is asked for.
    let (said, _) = asked(Whole::Check { at: Some(Spot::At(vec![-5.0, 0.0])), radius: Some(3.0) }).expect("a part");
    assert!(said.contains("Cloud") && !said.contains("Post") && !said.contains("Rock"), "{said}");
}

#[test]
fn a_part_has_what_is_in_it_and_a_way_says_where_it_is_empty() {
    let (said, map) = asked(Whole::Area { at: Spot::Name("Table".to_owned()), radius: Some(2.0) }).expect("a table");
    assert!(map.is_some() && said.contains("Vase") && said.contains("Post") && !said.contains("Rock"), "{said}");
    let (said, _) = asked(Whole::Area { at: Spot::Name("Way".to_owned()), radius: Some(3.0) }).expect("a way");
    assert!(said.contains("Rock") && said.contains("5 m along it"), "{said}");
    assert!(said.contains("Empty: nothing stands beside it from 6 to 30 m."), "{said}");
    assert!(asked(Whole::Area { at: Spot::Name("Castle".to_owned()), radius: None }).is_err());
}

#[test]
fn a_selection_says_what_is_in_the_middle_of_the_viewport() {
    let look = [Vec3::new(5.0, 9.0, 0.6), Vec3::new(5.0, 0.0, 0.6)];
    let (said, _) = asked(Whole::Selection { selected: vec!["Rock".to_owned()], look: Some(look) }).expect("a yard");
    assert!(said.contains("Selected: Rock at (-10, 0.5, 10)") && said.contains("at Table, in the middle of the viewport is (5, 1, 0.6), 8 m away"), "{said}");
    let (said, _) = asked(Whole::Selection { selected: vec![], look: None }).expect("a yard");
    assert_eq!(said, "Selected: nothing.");
}

const YARD: &str = "scene 3d\nentity Floor {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (40, 1, 20) },\n}\n\
    entity Roof {\n    position: (0, 5, 0),\n    PrototypeBlock3D block { size: (4, 1, 4) },\n}\n";

/// A flat land with a lake that a brook flows into, a hut that has a door, and a box that is in the ground.
const LAND: &str = "scene 3d\nentity Land {\n    Terrain3D ground { size: (80, 80), heights: \"terrain/Land\" },\n}\n\
    entity Lake {\n    position: (-20, 0.5, 0),\n    Water3D water { size: (16, 2, 16), shape: disc },\n}\n\
    entity Brook {\n    position: (-20, 0, 30),\n    Path3D path { points: [(0, 0, 0), (0, 0, -26)], width: 3 },\n    River3D river { depth: 0.6 },\n}\n\
    entity Begin {\n    position: (4, 0, 2),\n    PlayerStart start {},\n}\n\
    entity Hut {\n    position: (14, 1.5, -20),\n    PrototypeBlock3D block { shape: hollow_room, size: (6, 3, 5), thickness: 0.2, opening: (0, 0, WIDE, 2.2) },\n\
    entity Door {\n        position: (0, -0.4, 2.5),\n        PrototypeBlock3D block { size: (WIDE, 2.2, 1), csg: subtract },\n    }\n}\n\
    entity Crate {\n    position: (0, 0.5, -10),\n    PrototypeBlock3D block { size: (2, 2, 2) },\n}\n";

fn on_land(door: &str, whole: Whole) -> String {
    use horizon::terrain::{TILE, tile_name, write_tile};
    let (scene, folder) = (LAND.replace("WIDE", door), tempfile::tempdir().expect("a folder"));
    let land = folder.path().join("terrain/Land");
    std::fs::create_dir_all(&land).expect("a folder");
    let flat = write_tile(&vec![0.0; (TILE * TILE) as usize]).expect("a tile");
    std::fs::write(land.join(tile_name(glam::IVec2::ZERO)), flat).expect("a file");
    Measuring::default().world(folder.path(), Path::new("Land.scene.hor"), scene, whole, &Cancel::default()).expect("a land").0
}

#[test]
fn a_door_is_a_way_in_and_a_gap_is_none() {
    let check = |door: &str| on_land(door, Whole::Check { at: None, radius: None });
    let said = check("1.2");
    assert!(said.contains("0 of 1 rooms, markers and tags not reached on foot"), "{said}");
    assert!(said.contains("Crate at (0, -10) is 0.5 m in the ground, 25 % of its height") && !said.contains("through the floor"), "{said}");
    let said = check("0.4");
    assert!(said.contains("the inside of Hut at (14, -20) isn't reached on foot from Begin") && said.contains("On foot is somebody 0.6 m wide"), "{said}");
}

#[test]
fn a_box_ends_where_its_walls_do_and_a_lake_at_its_edge() {
    // The door that is cut out reaches 0.5 m farther than the wall.
    let said = on_land("1.2", Whole::Selection { selected: vec!["Hut".to_owned()], look: None });
    assert!(said.contains("(6, 3, 5) m large"), "{said}");
    let lake = || Spot::Name("Lake".to_owned());
    let find = Wish { size: 6.0, near: Some(lake()), on_foot: true, count: Some(1), ..Wish::default() };
    let said = on_land("1.2", Whole::Find(Box::new(find)));
    assert_eq!(said.matches("from the edge of Lake").count(), 1, "{said}");
    assert!(!said.contains(" 0 m from the edge"), "what is beside the lake isn't in it: {said}");
    // The whole lake is in the part around it, and nothing that is farther from its edge.
    let said = on_land("1.2", Whole::Area { at: lake(), radius: Some(5.0) });
    assert!(said.contains("Water: Lake itself, its surface at 0.5 m.") && said.contains("Stands there: nothing."), "{said}");
}

fn stand(scene: &str, stand: Stand) -> Result<(Look, String), String> {
    Measuring::default().stand(Path::new("."), Path::new("Yard.scene.hor"), scene.to_owned(), stand, &Cancel::default())
}

#[test]
fn all_of_a_scene_is_in_the_view_from_above() {
    let (look, said) = stand(YARD, Stand::Above { on: None, metres: None, wide: 2.0 }).expect("a floor");
    assert_eq!(look.height, Some(21.0), "{said}");
    assert_eq!(look.from.as_deref(), Some(&[0.0, 35.5, 0.0][..]));
    let (look, said) = stand(YARD, Stand::Above { on: Some([5.0, 0.0, 3.0]), metres: Some(8.0), wide: 2.0 }).expect("a part");
    assert!(look.height == Some(8.0) && said.contains("16 m from left to right"), "{said}");
}

/// Millimetres are as fine as it matters.
fn rounded(place: &[f32]) -> Vec<f32> {
    place.iter().map(|number| (number * 1000.0).round() / 1000.0).collect()
}

#[test]
fn a_player_looks_from_the_ground_that_they_stand_on() {
    let eyes = |scene: &str, from: Option<Vec<f32>>| stand(scene, Stand::Player { from, to: None }).map(|(look, _)| rounded(&look.from.expect("a place")));
    assert_eq!(eyes(YARD, Some(vec![10.0, 0.0])), Ok(vec![10.0, 1.65, 0.0]));
    assert_eq!(eyes(YARD, Some(vec![0.0, 0.0, 0.0])), Ok(vec![0.0, 1.65, 0.0]), "below the roof");
    assert!(eyes(YARD, None).expect_err("nobody begins here").contains("no player start"));
    assert!(eyes(YARD, Some(vec![90.0, 0.0])).expect_err("beside the floor").contains("no ground"));
    let begins = format!("{YARD}entity Begin {{\n    position: (3, 0.2, 1),\n    rotation: (0, 90, 0),\n    PlayerStart start {{}},\n}}\n");
    let (look, _) = stand(&begins, Stand::Player { from: None, to: None }).expect("a start");
    assert_eq!(look.from.as_deref().map(rounded), Some(vec![3.0, 1.65, 1.0]));
    assert!(look.at.is_some_and(|at| (at[0] + 7.0).abs() < 1e-3), "turned to the left: {look:?}");
}
