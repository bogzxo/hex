use super::*;
use horizon_ui::lists::Taken;

const BRICK: &str = "materials/brick.material.hor";
const WET: &str = "materials/brick_wet.material.hor";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-materials-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("materials")).unwrap();
        std::fs::write(folder.join(BRICK), "material Brick {\n    roughness: 0.8,\n}\n").unwrap();
        std::fs::write(folder.join(WET), "material BrickWet: materials.brick {\n    roughness: 0.2,\n}\n").unwrap();
        Self(folder)
    }

    fn texts(&self) -> Texts {
        let text = |path: &str| (AssetPath::new(path), Rc::from(std::fs::read_to_string(self.0.join(path)).unwrap()));
        [BRICK, WET].into_iter().map(text).collect()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(folder: &Folder) -> (Bench, Texts) {
    let mut bench = Bench { root: folder.0.clone(), ..Bench::default() };
    let mut now = Texts::new();
    bench.learn(folder.texts(), &mut now);
    bench.choose(AssetPath::new(WET));
    (bench, now)
}

fn roughness(bench: &Bench, path: &str) -> f32 {
    bench.materials(false).get(&AssetPath::new(path)).unwrap().roughness
}

#[test]
fn worn_and_rain_change_the_preview_without_editing_a_material() {
    let folder = Folder::new("comparison");
    let (mut bench, mut now) = open(&folder);
    let path = AssetPath::new(WET);
    let before = now.clone();
    let wear = bench.materials(false).get(&path).unwrap().wear.amount;
    assert_eq!(bench.sampled_material(false).unwrap().wear.amount, wear);

    bench.heard(&mut now, SAMPLES, Said::Took(2, Taken::Pressed));
    assert_eq!(bench.take_preview_rain(), Some(false));
    assert_eq!(bench.sampled_material(false).unwrap().wear.amount, 0.6);
    assert_eq!(bench.sampled_materials(false).get(&path).unwrap().wear.amount, 0.6);
    assert_eq!(bench.materials(false).get(&path).unwrap().wear.amount, wear);

    bench.heard(&mut now, SAMPLES, Said::Took(1, Taken::Pressed));
    assert_eq!(bench.take_preview_rain(), Some(true));
    assert_eq!(bench.sampled_material(false).unwrap().wear.amount, wear);
    assert_eq!(now, before);

    bench.heard(&mut now, SAMPLES, Said::Took(0, Taken::Pressed));
    bench.edit(&mut now, "wear.amount", "wear.amount", Some("0.42"));
    assert_eq!(bench.sampled_material(false).unwrap().wear.amount, 0.42);
}

#[test]
fn a_variant_cannot_be_created_from_a_broken_material() {
    let folder = Folder::new("broken-variant");
    let (mut bench, mut now) = open(&folder);
    now.insert(AssetPath::new(WET), "material Broken {".into());
    bench.read_again(&now);
    let before = now.clone();
    assert!(bench.preview_problem().is_some());

    assert_eq!(bench.heard(&mut now, MAKES, Said::Pressed(NEW.into())), Done::Looked);
    assert!(bench.naming.is_none());
    bench.heard(&mut now, NAME, Said::Typed("brick_blue".into()));
    assert_eq!(bench.heard(&mut now, NAME, Said::Entered), Done::Looked);
    assert_eq!(now, before);
}

#[test]
fn a_value_that_is_reset_is_that_of_the_base_again() {
    let folder = Folder::new("reset");
    let (mut bench, mut now) = open(&folder);
    assert_eq!(bench.wrong, Vec::<String>::new());
    assert_eq!(roughness(&bench, WET), 0.2);
    assert_eq!(bench.edit(&mut now, "roughness", "roughness", Some("0.5")), Done::Changed(Some("roughness".into())));
    assert_eq!((roughness(&bench, WET), roughness(&bench, BRICK)), (0.5, 0.8));
    bench.edit(&mut now, "roughness", "roughness", None);
    assert_eq!(roughness(&bench, WET), 0.8);
    // The same once more changes nothing, so it's no step.
    assert_eq!(bench.edit(&mut now, "roughness", "roughness", None), Done::Looked);
}

#[test]
fn a_variant_is_in_the_family_and_its_name_is_checked() {
    let folder = Folder::new("variant");
    let (mut bench, mut now) = open(&folder);
    let press = |id: &'static str| Said::Pressed(id.into());
    bench.heard(&mut now, MAKES, press(NEW));
    for wrong in ["Red Brick", "brick"] {
        bench.heard(&mut now, NAME, Said::Typed(wrong.into()));
        assert_eq!(bench.heard(&mut now, MAKES, press(CREATE)), Done::Looked);
        assert!(!bench.naming.as_ref().unwrap().wrong.is_empty(), "{wrong}");
    }
    bench.heard(&mut now, NAME, Said::Typed("brick_red".into()));
    let made = AssetPath::new("materials/brick_red.material.hor");
    assert_eq!(bench.heard(&mut now, NAME, Said::Entered), Done::Made(made.clone()));
    assert_eq!(bench.chosen(), Some(&made));
    assert_eq!(roughness(&bench, made.as_str()), 0.2);
    assert_eq!(bench.family(&now), [AssetPath::new(BRICK), made.clone(), AssetPath::new(WET)]);
    // The file comes with the save, and a step back takes the material away.
    assert!(!folder.0.join(made.as_str()).exists());
    now.remove(&made);
    bench.read_again(&now);
    assert_eq!(bench.chosen(), None);
}

#[test]
fn a_file_that_another_program_changed_is_only_written_over_by_who_says_so() {
    let folder = Folder::new("clash");
    let (mut bench, mut now) = open(&folder);
    bench.edit(&mut now, "roughness", "roughness", Some("0.5"));
    let theirs = "material BrickWet: materials.brick {\n    roughness: 0.1,\n}\n";
    std::fs::write(folder.0.join(WET), theirs).unwrap();
    // What is changed here stays when the file is read again.
    bench.learn(folder.texts(), &mut now);
    assert_eq!(roughness(&bench, WET), 0.5);
    assert_eq!(bench.unsaved(&now), [folder.0.join(WET)]);
    assert_eq!(bench.save(&now), Ok(0));
    assert_eq!(bench.asks(), [folder.0.join(WET)]);
    assert_eq!(std::fs::read_to_string(folder.0.join(WET)).unwrap(), theirs);

    let third = theirs.replace("0.1", "0.15");
    std::fs::write(folder.0.join(WET), &third).unwrap();
    bench.keep_mine(&now, &AssetPath::new(WET)).unwrap();
    assert_eq!(bench.asks(), [folder.0.join(WET)]);
    assert_eq!(std::fs::read_to_string(folder.0.join(WET)).unwrap(), third);
    bench.take_other(&mut now, &AssetPath::new(WET)).unwrap();
    assert_eq!(roughness(&bench, WET), 0.15);
    assert!(bench.unsaved(&now).is_empty());
    bench.edit(&mut now, "roughness", "roughness", Some("0.5"));
    assert_eq!(bench.save(&now), Ok(1));
    assert!(std::fs::read_to_string(folder.0.join(WET)).unwrap().contains("roughness: 0.5"));
}

#[test]
fn wear_is_there_two_clicks_after_the_material_is_open() {
    let folder = Folder::new("wear");
    let (mut bench, mut now) = open(&folder);
    let done = bench.heard(&mut now, wear::KINDS, Said::Took(0, Taken::Twice));
    assert!(matches!(done, Done::Changed(_)), "{done:?}");
    let look = bench.look().unwrap();
    assert_eq!(look.wear.effects.len(), 1);
    assert!(look.wear.amount > 0.0 && look.wear.effects[0].look(look.surface).amount > 0.0);
    // The base has none of it.
    assert!(bench.materials(false).get(&AssetPath::new(BRICK)).unwrap().wear.effects.is_empty());
}

#[test]
fn a_material_diagnostic_is_matched_to_its_whole_path() {
    let brick = AssetPath::new("brick.material.hor");
    let mut bench = Bench {
        chosen: Some(brick),
        wrong: vec!["materials/red_brick.material.hor:1:1: Broken".into()],
        ..Bench::default()
    };
    assert_eq!(bench.problem(), None);
    bench.wrong.push("brick.material.hor:1:1: Broken".into());
    assert_eq!(bench.problem(), Some("brick.material.hor:1:1: Broken"));
}
