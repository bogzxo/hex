use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glam::{Affine3A, Quat, Vec2, Vec3, vec3};
use horizon::graphics::{Canvas, Font};
use horizon::motion::{Finger, Side};
use horizon::render3d::nanite::mesh3d::rig::{Bone, Joint, Placement};
use horizon::Frame;
use horizon::components3d::{Garment3D, Mesh3D, Ragdoll3D, RagdollState3D};
use horizon_input::{Event, InputEvent, MouseButton};
use horizon_ui::{EventCtx, Paint, Theme};

use horizon::scene_view::{CameraSight, ViewCamera};
use horizon_ui::overlay::{Form, Shape, Shapes};
use super::super::character::plain_figure;
use super::super::file_editor::FileEditor;
use super::super::library3d::Library3D;
use super::super::project_names::ProjectNames;
use super::super::{EngineWorkspaceView, Hit, SaveNews};
use super::page::{Look, PageModel, Paged};
use super::desk::{Facing, Want};
use super::page::Page;
use super::panel::{Needs, layout};
use super::tab::RigTab;
use super::*;

const MODEL: &str = "models/giant.glb";
const WINDOW: Rect = Rect::new(40.0, 60.0, 1280.0, 760.0);

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-rig-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("models")).unwrap();
        // Its joints are only read for the hash of the skeleton.
        std::fs::write(folder.join(MODEL), plain_figure()).unwrap();
        Self(folder)
    }

    fn file(&self) -> PathBuf {
        self.0.join("models/giant.rig.hor")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Somebody of 1.75 m with the arms to the sides, whose bones have the names of Mixamo, or another one where `called` says so.
fn person(called: &[(&str, &str)]) -> Arc<Rig> {
    let mut rig = Rig::default();
    let mut points: Vec<Vec3> = vec![];
    let mut add = |name: &str, parent: Option<u32>, at: [f32; 3], low: [f32; 3], high: [f32; 3]| {
        let at = Vec3::from(at);
        let from = parent.map_or(Vec3::ZERO, |parent| points[parent as usize]);
        let name = called.iter().find(|(own, _)| *own == name).map_or(name, |(_, other)| other);
        let rest = Placement { translation: at - from, rotation: Quat::IDENTITY, scale: Vec3::ONE };
        rig.joints.push(Joint { name: name.into(), parent, rest });
        points.push(at);
        let joint = rig.joints.len() as u32 - 1;
        rig.bones.push(Bone { joint, bind: Affine3A::from_translation(-at), low: at + Vec3::from(low), high: at + Vec3::from(high) });
        Some(joint)
    };
    let hips = add("Hips", None, [0.0, 0.95, 0.0], [-0.17, -0.1, -0.1], [0.17, 0.1, 0.12]);
    let spine = add("Spine", hips, [0.0, 1.07, 0.0], [-0.15, -0.05, -0.1], [0.15, 0.15, 0.1]);
    let chest = add("Spine2", spine, [0.0, 1.25, 0.0], [-0.17, -0.05, -0.12], [0.17, 0.22, 0.12]);
    let neck = add("Neck", chest, [0.0, 1.48, 0.0], [-0.05, -0.03, -0.05], [0.05, 0.1, 0.05]);
    add("Head", neck, [0.0, 1.57, 0.0], [-0.08, 0.0, -0.1], [0.08, 0.18, 0.1]);
    for (side, x) in [("Left", -1.0f32), ("Right", 1.0)] {
        let lies = |to: f32, thick: f32| {
            let (a, b) = ((x * to).min(0.0), (x * to).max(0.0));
            ([a, -thick, -thick], [b, thick, thick])
        };
        let up = |to: f32, thick: f32| ([-thick, -to, -thick], [thick, 0.02, thick]);
        let mut bone = |name: &str, parent: Option<u32>, at: [f32; 3], (low, high): ([f32; 3], [f32; 3])| {
            add(&format!("{side}{name}"), parent, [at[0] * x, at[1], at[2]], low, high)
        };
        let arm = bone("Arm", chest, [0.19, 1.43, 0.0], lies(0.28, 0.05));
        let forearm = bone("ForeArm", arm, [0.47, 1.43, 0.0], lies(0.25, 0.04));
        let hand = bone("Hand", forearm, [0.72, 1.43, 0.0], lies(0.1, 0.03));
        bone("HandIndex1", hand, [0.82, 1.43, 0.0], lies(0.08, 0.01));
        let thigh = bone("UpLeg", hips, [0.1, 0.9, 0.0], up(0.42, 0.08));
        let shin = bone("Leg", thigh, [0.1, 0.49, -0.01], up(0.42, 0.06));
        let foot = bone("Foot", shin, [0.1, 0.08, 0.0], ([-0.04, -0.08, -0.12], [0.04, 0.03, 0.06]));
        bone("ToeBase", foot, [0.1, 0.02, -0.12], ([-0.04, -0.02, -0.07], [0.04, 0.02, 0.0]));
    }
    assert!(rig.is_sound());
    Arc::new(rig)
}

/// Something like a horse, 0.8 m high at the back, that looks along Z.
fn horse() -> Arc<Rig> {
    let mut rig = Rig::default();
    let mut points: Vec<Vec3> = vec![];
    let mut add = |name: &str, parent: Option<u32>, at: Vec3| {
        let from = parent.map_or(Vec3::ZERO, |parent| points[parent as usize]);
        let rest = Placement { translation: at - from, rotation: Quat::IDENTITY, scale: Vec3::ONE };
        rig.joints.push(Joint { name: name.into(), parent, rest });
        points.push(at);
        let joint = rig.joints.len() as u32 - 1;
        rig.bones.push(Bone { joint, bind: Affine3A::from_translation(-at), low: at - 0.06, high: at + 0.06 });
        Some(joint)
    };
    let hips = add("Hips", None, vec3(0.0, 0.8, -0.4));
    let spine = add("Spine", hips, vec3(0.0, 0.8, 0.0));
    let chest = add("Spine2", spine, vec3(0.0, 0.8, 0.35));
    let neck = add("Neck", chest, vec3(0.0, 0.9, 0.5));
    add("Head", neck, vec3(0.0, 1.1, 0.7));
    for (side, x) in [("Left", 0.12), ("Right", -0.12)] {
        for (names, above, z, bent) in [(["Arm", "ForeArm", "Hand"], chest, 0.4, -0.05), (["UpLeg", "Leg", "Foot"], hips, -0.4, 0.08)] {
            let upper = add(&format!("{side}{}", names[0]), above, vec3(x, 0.7, z));
            let lower = add(&format!("{side}{}", names[1]), upper, vec3(x, 0.42, z + bent));
            add(&format!("{side}{}", names[2]), lower, vec3(x, 0.1, z));
        }
    }
    assert!(rig.is_sound());
    Arc::new(rig)
}

fn open(folder: &Folder, rig: &Arc<Rig>) -> RigEditor {
    let mut editor = RigEditor::new(&folder.0, MODEL);
    wait(&mut editor, rig);
    editor
}

fn wait(editor: &mut RigEditor, rig: &Arc<Rig>) {
    let begun = Instant::now();
    while editor.poll(Some(Some(rig))) {
        assert!(begun.elapsed() < Duration::from_secs(30), "it takes for ever");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A click that isn't on a slider.
fn press(editor: &mut RigEditor, press: Press) {
    editor.press(press, Rect::default(), 0.0);
}

const CTRL: Modifiers = Modifiers { shift: false, control: true, alt: false, super_key: true };

fn plain(editor: &mut RigEditor, key: Key) -> bool {
    editor.key(key, Modifiers::default())
}

fn spots(editor: &RigEditor, area: Rect) -> Vec<Spot> {
    let (mut canvas, font, theme, mut spots) = (Canvas::new(), Font::default(), Theme::default(), vec![]);
    let mut ctx = Paint {
        canvas: &mut canvas,
        font: &font,
        theme: &theme,
        bounds: area,
        viewport: area,
        scale: 1.0,
        focused: false,
        hovered: false,
        pressed: false,
        enabled: true,
    };
    editor.paint(&mut ctx, area, &mut spots);
    spots
}

/// Clicks where that is on show.
fn click(editor: &mut RigEditor, wanted: Press) {
    let spots = spots(editor, WINDOW);
    let spot = spots.iter().rfind(|spot| spot.press == wanted).unwrap_or_else(|| panic!("{wanted:?} isn't on show"));
    let middle = spot.area.center();
    let top = spots.iter().rfind(|spot| spot.area.contains(middle)).unwrap();
    assert_eq!(top.press, wanted, "something else lies over it");
    editor.press(top.press, top.area, middle.x);
}

const FOREARMS: [Role; 2] = [Role::LowerArm(Side::Left), Role::LowerArm(Side::Right)];

#[test]
fn a_model_whose_bones_have_names_needs_no_file() {
    let folder = Folder::new("known");
    let mut editor = open(&folder, &person(&[]));
    let [mapped, review, missing, optional] = editor.counts();
    assert_eq!((review, missing), (0, 0), "{:?}", editor.rows());
    assert!(mapped >= 17 && optional == 2, "{mapped} and {optional}, only the collarbones aren't there");
    assert_eq!(editor.status().0, "All humanoid bones are mapped. Select a bone to change its mapping.");
    assert!(plain(&mut editor, Key::Tab));
    assert_eq!((editor.part, editor.status().0), (None, "No bones need review".into()));
    assert!(!editor.is_changed());
    assert_eq!(editor.save(), Ok(vec![]));
    assert!(!folder.file().exists());
}

/// Many models have a bone between the chest and the shoulders that moves hardly any skin, so the collider is on the one below.
#[test]
fn a_quadruped_is_told_that_there_is_nothing_to_map() {
    let folder = Folder::new("horse");
    let mut editor = open(&folder, &horse());
    assert!(editor.edit().unwrap().anatomy().four_legs);
    assert_eq!(editor.status().0, "Generic rig, no bone mapping. The Ragdoll tab shows the colliders.");
    press(&mut editor, Press::Stage(Stage::Ragdoll));
    assert_eq!(editor.status().0, "Select a collider to edit it");
}

#[test]
fn the_diagram_shows_the_bone_of_the_chest_that_has_the_collider() {
    let mut rig = Rig::clone(&person(&[]));
    let neck = rig.joints.iter().position(|joint| joint.name == "Neck").unwrap();
    let (chest, added) = (neck as u32 - 1, neck as u32);
    for joint in &mut rig.joints {
        joint.parent = joint.parent.map(|parent| if parent == chest { added } else { parent + u32::from(parent >= added) });
    }
    rig.bones.iter_mut().for_each(|bone| bone.joint += u32::from(bone.joint >= added));
    rig.joints.insert(neck, Joint { name: "Spine3".into(), parent: Some(chest), rest: Placement::IDENTITY });
    assert!(rig.is_sound());
    let folder = Folder::new("chest");
    let mut editor = open(&folder, &Arc::new(rig));
    let shown = |editor: &RigEditor| {
        let is_spine = |part: &Part| matches!(part, Part::Role(Role::Spine(number)) if *number > 0);
        // Only a part of the diagram says its title and its bone in one.
        let spots = spots(editor, WINDOW).into_iter().filter(|spot| spot.hint.starts_with("Spine") && spot.hint.contains(": "));
        let parts = spots.filter_map(|spot| if let Press::Part(part) = spot.press { Some((part, spot.area)) } else { None });
        // Those of the list are wide and flat.
        parts.filter(|(part, area)| is_spine(part) && area.width < area.height * 3.0).map(|(part, _)| part).collect::<Vec<_>>()
    };
    assert_eq!(shown(&editor), [Part::Role(Role::Spine(2))], "the highest one is mapped to the chest");
    press(&mut editor, Press::Stage(Stage::Ragdoll));
    let edit = editor.edit().unwrap();
    let body = &edit.mapping().body;
    let has = |role: Role| edit.shapes().iter().any(|shape| Some(shape.joint as usize) == body.get(role));
    assert_eq!([1, 2].map(|number| has(Role::Spine(number))), [true, false]);
    assert_eq!(shown(&editor), [Part::Role(Role::Spine(1))]);
}

#[test]
fn bones_that_need_review_are_confirmed_one_after_the_other() {
    let folder = Folder::new("review");
    let rig = person(&[("LeftForeArm", "Lever"), ("RightForeArm", "Crank")]);
    let mut editor = open(&folder, &rig);
    assert_eq!(editor.counts()[1..3], [2, 0]);
    let first: Vec<Part> = editor.rows().iter().take(2).map(|row| row.part).collect();
    assert_eq!(first, FOREARMS.map(Part::Role), "what needs a look comes first");
    plain(&mut editor, Key::Tab);
    assert_eq!(editor.part, Some(Part::Role(FOREARMS[0])));
    assert!(plain(&mut editor, Key::Enter));
    assert_eq!((editor.part, editor.status().0), (Some(Part::Role(FOREARMS[1])), "Left Forearm confirmed".into()));
    click(&mut editor, Press::Confirm);
    assert_eq!((editor.part, editor.counts()[1]), (None, 0));
    assert!(editor.key(Key::Z, CTRL) && editor.key(Key::Z, CTRL));
    assert_eq!((editor.counts()[1], editor.is_changed()), (2, false), "each was a step");

    editor.select(None);
    click(&mut editor, Press::ConfirmAll);
    assert_eq!((editor.counts()[1], editor.status().0), (0, "All bones confirmed".into()));
    let files = editor.save().unwrap();
    assert_eq!(files, [folder.file(), folder.0.join(MODEL)]);
    let text = std::fs::read_to_string(folder.file()).unwrap();
    let file = RigFile::read(&text).unwrap();
    assert_eq!((file.bones.len(), &*file.bones[&FOREARMS[0]], file.skeleton_hash.len()), (2, "Lever", 16), "{text}");
    assert!(!editor.is_changed());
    // Whoever opens it again has nothing to look at.
    let again = open(&folder, &rig);
    assert_eq!((again.counts()[1], again.is_changed(), again.said.clone()), (0, false, None));
}

#[test]
fn a_bone_is_mapped_by_a_click_on_both_sides() {
    let folder = Folder::new("mapped");
    let rig = person(&[("LeftForeArm", "Lever"), ("RightForeArm", "Crank")]);
    let joint = |name: &str| rig.joints.iter().position(|joint| joint.name == name).unwrap() as u32;
    let mut editor = open(&folder, &rig);
    // Nothing is selected yet, so the click selects, and so does the next one.
    editor.click(Some(joint("Hips")));
    editor.click(Some(joint("Lever")));
    assert_eq!((editor.part, editor.is_changed(), editor.maps_a_click()), (Some(Part::Role(FOREARMS[0])), false, false));
    editor.click(Some(joint("LeftHandIndex1")));
    assert_eq!((editor.part, editor.is_changed()), (Some(Part::Role(Role::Finger(Side::Left, Finger::Index, 0))), false));
    // On the left it is chosen to be mapped, and a second click there clears it.
    click(&mut editor, Press::Part(Part::Role(FOREARMS[0])));
    click(&mut editor, Press::Part(Part::Role(FOREARMS[0])));
    assert_eq!(editor.part, None);
    click(&mut editor, Press::Part(Part::Role(FOREARMS[0])));
    assert!(editor.maps_a_click());
    click(&mut editor, Press::Bone(None));
    assert_eq!(editor.counts()[2], 2, "both forearms are missing now");
    assert!(editor.status().0.starts_with("Mapping of Left Forearm removed. Next: Right Forearm"), "{}", editor.status().0);
    editor.select(Some(Part::Role(FOREARMS[0])));
    editor.click(Some(joint("Lever")));
    assert_eq!((editor.status().0, editor.counts()[1..3].to_vec()), ("Lever mapped to Left Forearm".into(), vec![0, 0]));
    let bones = &editor.edit().unwrap().file().bones;
    assert_eq!((&*bones[&FOREARMS[0]], &*bones[&FOREARMS[1]]), ("Lever", "Crank"));

    // One side alone, and a bone that is taken away from another one.
    press(&mut editor, Press::Mirror);
    editor.click(Some(joint("LeftUpLeg")));
    assert!(editor.status().0.contains("its bone was reassigned"), "{}", editor.status().0);
    assert_eq!(editor.part, Some(Part::Role(Role::UpperLeg(Side::Left))));
    editor.key(Key::Z, CTRL);
    press(&mut editor, Press::AutoMap);
    assert_eq!((editor.counts()[1], editor.part), (2, None));
    editor.click(None);
    assert_eq!(editor.part, None);
}

#[test]
fn a_slider_is_one_step_and_goes_to_the_other_side() {
    let folder = Folder::new("sliders");
    let rig = person(&[]);
    let mut editor = open(&folder, &rig);
    press(&mut editor, Press::Stage(Stage::Ragdoll));
    let shin = Part::Role(Role::LowerLeg(Side::Left));
    click(&mut editor, Press::Part(shin));
    let radius = |editor: &RigEditor| editor.shape().unwrap().radius;
    let before = radius(&editor);
    click(&mut editor, Press::Slide(Slider::Radius));
    let (_, track) = editor.slides.unwrap();
    for x in 0..40 {
        editor.slide(track.x + track.width * x as f32 / 39.0);
    }
    assert!(editor.is_sliding() && radius(&editor) > before * 2.0, "{} after {before}", radius(&editor));
    // Beyond its end it stays there.
    let most = radius(&editor);
    editor.slide(track.right() + 500.0);
    assert_eq!(radius(&editor), most);
    editor.let_go();
    let colliders = &editor.edit().unwrap().file().colliders;
    assert_eq!((colliders.len(), colliders["left_lower_leg"]), (2, colliders["right_lower_leg"]));
    editor.key(Key::Z, CTRL);
    assert_eq!((radius(&editor), editor.is_changed()), (before, false), "the whole drag was one step");

    // Esc in the middle of it.
    click(&mut editor, Press::Slide(Slider::Max));
    editor.slide(0.0);
    assert!(editor.is_changed() && plain(&mut editor, Key::Escape));
    assert!(!editor.is_changed() && !editor.is_sliding() && editor.part == Some(shin));

    click(&mut editor, Press::Slide(Slider::Height));
    editor.let_go();
    click(&mut editor, Press::Slide(Slider::Max));
    editor.let_go();
    let limit = editor.edit().unwrap().file().limits["left_lower_leg"];
    assert_eq!(limit, LimitEdit { min: None, max: Some(85.0), swing: None }, "the middle of 0 to 170 degrees");
    click(&mut editor, Press::Reset);
    assert!(!editor.is_changed() && editor.said.as_ref().is_some_and(|(_, is_bad)| !is_bad));

    // A thigh hangs on a ball joint, and the hips on none.
    for (role, has) in [(Role::UpperLeg(Side::Left), true), (Role::Hips, false)] {
        editor.select(Some(Part::Role(role)));
        assert_eq!(editor.value(Slider::Swing).is_some(), has, "{role:?}");
        assert!(editor.value(Slider::Min).is_none() && editor.value(Slider::Radius).is_some());
    }
}

#[test]
fn a_click_on_a_finger_selects_the_collider_of_the_hand() {
    let folder = Folder::new("finger");
    let rig = person(&[]);
    let mut editor = open(&folder, &rig);
    press(&mut editor, Press::Stage(Stage::Ragdoll));
    let finger = rig.joints.iter().position(|joint| joint.name == "LeftHandIndex1").unwrap() as u32;
    editor.click(Some(finger));
    assert_eq!(editor.part, Some(Part::Role(Role::Hand(Side::Left))));
    assert!(!plain(&mut editor, Key::Tab), "nothing is reviewed here, so the key is free for others");
}

#[test]
fn the_file_goes_when_nothing_is_changed_any_more() {
    let folder = Folder::new("gone");
    let rig = person(&[("LeftForeArm", "Lever")]);
    let mut editor = open(&folder, &rig);
    press(&mut editor, Press::ConfirmAll);
    editor.save().unwrap();
    assert!(folder.file().is_file());
    editor.key(Key::Z, CTRL);
    assert!(editor.is_changed());
    editor.save().unwrap();
    assert!(!folder.file().exists() && !editor.is_changed());
    // Its own files are no news to it.
    editor.changed(&[]);
    assert!(!editor.is_changed() && editor.counts()[1] == 1);
}

#[test]
fn a_file_from_another_program_is_a_step_too() {
    let folder = Folder::new("other");
    let rig = person(&[("LeftForeArm", "Lever")]);
    let mut editor = open(&folder, &rig);
    std::fs::write(folder.file(), "let rig = { bones: { left_lower_arm: \"Lever\" } };").unwrap();
    editor.changed(&[folder.0.join("models/other.glb")]);
    assert_eq!(editor.counts()[1], 1, "that was about something else");
    editor.changed(&[folder.file()]);
    assert_eq!((editor.counts()[1], editor.is_changed()), (0, false));
    editor.key(Key::Z, CTRL);
    assert_eq!((editor.counts()[1], editor.is_changed()), (1, true));
    std::fs::write(folder.file(), "let rig = {").unwrap();
    editor.changed(&[]);
    assert!(editor.status().1 && editor.edit().is_some(), "{:?}", editor.status());
}

const THEIRS: &str = "let rig = { ragdoll: { colliders: { head: { radius: 0.2 } } } };";

/// The Rig Editor with two bones confirmed and not saved.
fn changed_editor(folder: &Folder, rig: &Arc<Rig>) -> RigEditor {
    let mut editor = open(folder, rig);
    press(&mut editor, Press::ConfirmAll);
    assert!(editor.is_changed());
    editor
}

fn has_mine(editor: &RigEditor) -> bool {
    editor.is_changed() && editor.edit().unwrap().file().bones.len() == 1
}

fn on_disk(folder: &Folder) -> RigFile {
    RigFile::read(&std::fs::read_to_string(folder.file()).unwrap()).unwrap()
}

#[test]
fn the_rig_saves_the_latest_queued_version_and_keeps_later_edits() {
    let folder = Folder::new("queued");
    let rig = person(&[("LeftForeArm", "Lever"), ("RightForeArm", "Crank")]);
    let mut editor = open(&folder, &rig);
    editor.select(Some(Part::Role(FOREARMS[0])));
    press(&mut editor, Press::Confirm);
    let disk = EngineWorkspaceView::hold_project_writer();
    editor.save_in_background(false).unwrap();
    editor.save_in_background(false).unwrap();
    assert!(!folder.file().exists());
    editor.select(Some(Part::Role(FOREARMS[1])));
    press(&mut editor, Press::Confirm);
    editor.save_in_background(false).unwrap();
    editor.key(Key::Z, CTRL);
    drop(disk);
    let done = editor.finished_saves(None);
    assert_eq!(done.len(), 2, "the duplicate snapshot never writes");
    assert!(done.iter().all(Result::is_ok));
    assert_eq!(on_disk(&folder).bones.len(), 2);
    assert!(editor.is_changed() && !editor.asks());
    assert_eq!(editor.edit().unwrap().file().bones.len(), 1);
}

#[test]
fn a_queued_rig_copy_is_written_when_the_original_conflicts() {
    let folder = Folder::new("rig-copy-clash");
    let mut editor = changed_editor(&folder, &person(&[("LeftForeArm", "Lever")]));
    std::fs::write(folder.file(), THEIRS).unwrap();
    let copy = folder.0.join("models/Copy.rig.hor");
    let disk = EngineWorkspaceView::hold_project_writer();
    editor.save_in_background(false).unwrap();
    editor.save_copy_in_background(&copy).unwrap();
    drop(disk);
    assert_eq!(editor.finished_saves(None), [Ok(vec![]), Ok(vec![copy.clone()])]);
    assert!(editor.asks() && !editor.asks());
    assert_eq!(std::fs::read_to_string(folder.file()).unwrap(), THEIRS);
    assert_eq!(RigFile::read(&std::fs::read_to_string(copy).unwrap()).unwrap().bones.len(), 1);
    assert!(editor.is_changed());
}

#[test]
fn closing_a_rig_tab_waits_for_a_save_queued_after_undo() {
    let folder = Folder::new("close-queued");
    let mut view = EngineWorkspaceView::new();
    view.project = Some(folder.0.clone());
    let file = view.open_changed_rig(&folder.0);
    let model = folder.0.join(MODEL);
    let (locked, ready) = std::sync::mpsc::channel();
    let disk = std::thread::spawn(move || {
        let _hold = EngineWorkspaceView::hold_project_writer();
        locked.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
    });
    ready.recv().unwrap();
    assert!(view.save_aside());
    view.history(false);
    assert!(view.save_aside());
    view.close_file(model.clone());
    assert!(!view.editors.is_open(&model));
    assert!(!file.exists());
    disk.join().unwrap();
}

#[test]
fn a_file_that_another_program_changed_is_only_written_over_by_who_says_so() {
    let folder = Folder::new("mine");
    let rig = person(&[("LeftForeArm", "Lever")]);
    let mut editor = changed_editor(&folder, &rig);
    // Nobody has told it yet.
    std::fs::write(folder.file(), THEIRS).unwrap();
    assert_eq!(editor.save(), Ok(vec![]));
    assert!(editor.asks() && !editor.asks(), "it is said once");
    assert!(has_mine(&editor) && std::fs::read_to_string(folder.file()).unwrap() == THEIRS);
    // The same news again is none, and each try to save asks again.
    editor.changed(&[folder.file()]);
    assert!(!editor.asks());
    assert!(editor.save().unwrap().is_empty() && editor.asks());
    // A third text that came before the answer is asked about as well.
    let third = "let rig = { skeleton_hash: \"0\" };";
    std::fs::write(folder.file(), third).unwrap();
    assert!(editor.keep_mine().unwrap().is_empty() && editor.asks() && has_mine(&editor));
    assert_eq!(std::fs::read_to_string(folder.file()).unwrap(), third);
    assert_eq!(editor.keep_mine().unwrap().len(), 2);
    assert!(!editor.asks() && !editor.is_changed());
    assert_eq!((on_disk(&folder).bones.len(), on_disk(&folder).colliders.len()), (1, 0));
    // That was its own text, so nothing is asked after that.
    editor.changed(&[]);
    editor.key(Key::Z, CTRL);
    assert!(editor.save().is_ok() && !editor.asks() && !folder.file().exists());
}

#[test]
fn a_change_from_outside_takes_nothing_away_that_is_not_saved() {
    let folder = Folder::new("theirs");
    let rig = person(&[("LeftForeArm", "Lever")]);
    let mut editor = changed_editor(&folder, &rig);
    std::fs::write(folder.file(), THEIRS).unwrap();
    editor.changed(&[folder.file()]);
    assert!(editor.asks() && has_mine(&editor) && editor.status().1, "{:?}", editor.status());
    // With the other one in it, a step back brings the own changes, and then it is known what the file has.
    editor.take_other().unwrap();
    assert!(!editor.is_changed() && editor.edit().unwrap().file().colliders.contains_key("head") && !editor.asks());
    editor.key(Key::Z, CTRL);
    assert!(has_mine(&editor));
    assert_eq!(editor.save().unwrap().len(), 2);
    assert_eq!((on_disk(&folder).bones.len(), on_disk(&folder).colliders.len()), (1, 0));

    // One that can't be read is no reason to throw anything away either.
    press(&mut editor, Press::AutoMap);
    std::fs::write(folder.file(), "let rig = {").unwrap();
    editor.changed(&[]);
    assert!(editor.is_changed() && editor.asks());
    assert!(editor.take_other().is_err() && editor.is_changed());
    // The same text with other line ends, as Git writes it, is no other one. Nor is one with the same changes.
    let mut editor = {
        std::fs::remove_file(folder.file()).unwrap();
        changed_editor(&folder, &rig)
    };
    editor.save().unwrap();
    let text = std::fs::read_to_string(folder.file()).unwrap();
    std::fs::write(folder.file(), text.replace('\n', "\r\n")).unwrap();
    editor.key(Key::Z, CTRL);
    editor.changed(&[]);
    assert!(editor.is_changed() && !editor.asks());
    editor.key(Key::Y, CTRL);
    std::fs::write(folder.file(), "let rig = { skeleton_hash: \"0\" };").unwrap();
    editor.changed(&[]);
    assert!(!editor.asks() && editor.edit().unwrap().file().is_empty(), "nothing was unsaved");
    press(&mut editor, Press::ConfirmAll);
    std::fs::write(folder.file(), &text).unwrap();
    assert!(editor.save().is_ok() && !editor.asks() && !editor.is_changed(), "both did the same");
}

#[test]
fn a_file_that_gets_its_old_text_back_is_cooked_with_its_old_bones() {
    let folder = Folder::new("back");
    let rig = person(&[("LeftForeArm", "Lever")]);
    let mut editor = changed_editor(&folder, &rig);
    editor.save().unwrap();
    let (mine, cooked) = (std::fs::read_to_string(folder.file()).unwrap(), editor.cooked.clone());
    assert_eq!(cooked.len(), 1);
    press(&mut editor, Press::AutoMap);
    editor.key(Key::Z, CTRL);
    editor.key(Key::Z, CTRL);
    assert!(editor.is_changed());
    for (text, bones) in [(THEIRS, &ByHand::new()), (&mine, &cooked)] {
        std::fs::write(folder.file(), text).unwrap();
        editor.changed(&[]);
        assert_eq!((&editor.cooked, editor.is_changed()), (bones, true));
    }
    assert!(!editor.asks(), "there is nothing left to ask");
}

#[test]
fn a_file_that_was_deleted_outside_is_asked_about_and_written_again() {
    let folder = Folder::new("deleted");
    std::fs::write(folder.file(), THEIRS).unwrap();
    let rig = person(&[("LeftForeArm", "Lever")]);
    let mut editor = changed_editor(&folder, &rig);
    std::fs::remove_file(folder.file()).unwrap();
    assert!(editor.save().unwrap().is_empty() && editor.asks() && has_mine(&editor));
    assert!(!folder.file().exists() && editor.status().0.contains("was deleted"), "{:?}", editor.status());
    assert_eq!(editor.keep_mine().unwrap().len(), 2);
    assert_eq!((on_disk(&folder).bones.len(), on_disk(&folder).colliders.len()), (1, 1));
    // Without changes it goes along, and a step back is there.
    std::fs::remove_file(folder.file()).unwrap();
    editor.changed(&[folder.file()]);
    assert!(!editor.asks() && !editor.is_changed() && editor.edit().unwrap().file().is_empty());
    editor.key(Key::Z, CTRL);
    assert!(has_mine(&editor));
}

impl EngineWorkspaceView {
    /// Opens the rig of a model that is put into this project, with a change that isn't saved. Gives back the file for it.
    pub(crate) fn open_changed_rig(&mut self, root: &Path) -> PathBuf {
        std::fs::create_dir_all(root.join("models")).unwrap();
        std::fs::write(root.join(MODEL), plain_figure()).unwrap();
        let mut tab = RigTab::new(Library3D::new(root), &root.join(MODEL)).unwrap();
        let mut editor = RigEditor::new(root, MODEL);
        wait(&mut editor, &person(&[("LeftForeArm", "Lever")]));
        press(&mut editor, Press::ConfirmAll);
        tab.editor = editor;
        let file = tab.files().swap_remove(0);
        self.open_editor(&root.join(MODEL), |_| Ok(Box::new(tab)));
        file
    }
}

#[test]
fn hex_asks_about_a_rig_file_as_it_does_about_a_scene() {
    let folder = Folder::new("asks");
    let mut view = EngineWorkspaceView::new();
    view.project = Some(folder.0.clone());
    let file = view.open_changed_rig(&folder.0);
    assert_eq!(file, folder.file());
    let asked = |view: &mut EngineWorkspaceView| {
        let _ = view.finish_saves();
        view.saves_tick().0.into_iter().filter(|news| *news == SaveNews::Changed(folder.file())).count()
    };
    let is_theirs = || std::fs::read_to_string(folder.file()).unwrap() == THEIRS;
    std::fs::write(&file, THEIRS).unwrap();
    // Ctrl+S, Save All and closing Hex with "Save" all stop at the question, also behind a scene.
    assert!(!view.save() && asked(&mut view) == 1 && is_theirs());
    view.save_aside();
    assert!(asked(&mut view) == 1 && is_theirs());
    view.editors.go_behind();
    view.save_all_aside();
    assert!(asked(&mut view) == 1 && is_theirs());
    assert!(view.save_unsaved_documents().is_err() && asked(&mut view) == 1 && is_theirs());
    assert!(view.is_unsaved(&file) && !view.unsaved_documents().is_empty());
    assert_eq!(asked(&mut view), 0, "once for each");

    // News from outside asks by itself.
    let other = THEIRS.replace("0.2", "0.3");
    std::fs::write(&file, &other).unwrap();
    view.editors.files_changed(&[file.clone()]);
    assert_eq!(asked(&mut view), 1);

    // Under another name the own changes lie beside it, and the editor has the other file.
    let copy = folder.0.join("models/Mine.rig.hor");
    assert!(view.save_as(&file, &folder.0.join("models/Mine")));
    view.finish_saves();
    assert_eq!(RigFile::read(&std::fs::read_to_string(&copy).unwrap()).unwrap().bones.len(), 1);
    assert!(!view.is_unsaved(&file) && std::fs::read_to_string(&file).unwrap() == other);
    // The three answers go to the editor that has the file.
    view.open_editor(&folder.0.join(MODEL), |_| Err("it is open".into()));
    view.history(false);
    assert!(view.is_unsaved(&file) && !view.save_as(&file, &folder.0.join("models/Mine")), "a copy is there already");
    std::fs::write(&file, THEIRS).unwrap();
    assert!(!view.save() && view.take_other(&file) && !view.is_unsaved(&file) && is_theirs());
    view.history(false);
    std::fs::remove_file(&file).unwrap();
    assert!(!view.save() && !file.exists() && view.keep_mine(&file));
    view.finish_saves();
    assert!(!view.is_unsaved(&file) && on_disk(&folder).bones.len() == 1);
}

#[test]
fn save_as_from_outfit_writes_the_copy_and_retains_the_original() {
    use horizon_ui::details::DetailsEvent;
    use horizon_ui::view::Said;
    let folder = Folder::new("copy-outfit");
    let path = folder.0.join("models/coat.garment.hor");
    let original = r#"let garment = { slot: "outer", model: "models/giant.glb" };"#;
    std::fs::write(&path, original).unwrap();
    let mut names = ProjectNames::default();
    names.read_now(&folder.0, std::slice::from_ref(&path));
    let model = folder.0.join(MODEL);
    let mut view = EngineWorkspaceView::new();
    view.project = Some(folder.0.clone());
    view.open_editor(&model, |library| {
        let mut tab = RigTab::new(library, &model)?;
        tab.learn(&names.index);
        let mut outfit = tab.pages.iter().find(|(page, _)| *page == Page::Outfit).unwrap().1.page.borrow_mut();
        outfit.heard(super::page::Side::Cards, "cards", Said::Chose(Some(0)));
        outfit.heard(super::page::Side::Right, "garment", Said::Details(DetailsEvent::Number("support arms".into(), 0.5)));
        drop(outfit);
        Ok(Box::new(tab))
    });
    assert!(view.is_unsaved(&path));
    let copy = folder.0.join("models/coat_copy.garment.hor");
    assert!(view.save_as(&path, &copy));
    view.finish_saves();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    let text = std::fs::read_to_string(copy).unwrap();
    assert_eq!(horizon::components3d::GarmentFile::read(&text).unwrap().support.arms, 0.5);
    assert!(!view.is_unsaved(&path));
}

#[test]
fn a_file_with_a_mistake_is_never_written_over() {
    let folder = Folder::new("mistake");
    let text = "let rig = { bones: { tail: \"a\" } };";
    std::fs::write(folder.file(), text).unwrap();
    let rig = person(&[]);
    let mut editor = open(&folder, &rig);
    let why = editor.wrong.clone().unwrap();
    assert!(why.contains("giant.rig.hor") && why.contains("unknown humanoid bone tail"), "{why}");
    press(&mut editor, Press::ConfirmAll);
    assert_eq!(editor.save(), Ok(vec![]));
    assert_eq!(std::fs::read_to_string(folder.file()).unwrap(), text);
    spots(&editor, WINDOW);
    // Repaired in the text editor it opens, and also when it is gone.
    std::fs::write(folder.file(), "let rig = { bones: { head: \"Head\" } };").unwrap();
    editor.changed(&[folder.file()]);
    wait(&mut editor, &rig);
    assert!(editor.wrong.is_none() && editor.edit().is_some());

    std::fs::write(folder.file(), text).unwrap();
    let mut editor = open(&folder, &rig);
    std::fs::remove_file(folder.file()).unwrap();
    editor.changed(&[folder.file()]);
    wait(&mut editor, &rig);
    assert!(editor.wrong.is_none() && editor.edit().is_some());
}

#[test]
fn a_model_without_a_skeleton_says_so() {
    let folder = Folder::new("house");
    let mut editor = RigEditor::new(&folder.0, MODEL);
    assert!(editor.poll(None), "the model isn't there yet");
    editor.poll(Some(None));
    assert!(editor.wrong.as_ref().is_some_and(|why| why.contains("has no skeleton")), "{:?}", editor.wrong);
    assert!(editor.edit().is_none());
    // As the text says, somebody gives it one, while Hex is open.
    wait(&mut editor, &person(&[]));
    assert!(editor.wrong.is_none() && editor.edit().is_some(), "{:?}", editor.wrong);
}

#[test]
fn the_panels_fit_every_window() {
    let folder = Folder::new("panels");
    let rig = person(&[("LeftForeArm", "A bone whose name is much longer than the row that it is shown in, and longer")]);
    let mut editor = open(&folder, &rig);
    for stage in Stage::ALL {
        press(&mut editor, Press::Stage(stage));
        for part in [None, Some(Part::Role(FOREARMS[0])), Some(Part::Role(Role::Hips)), Some(Part::Role(Role::Clavicle(Side::Left)))] {
            editor.select(part);
            for size in [Vec2::new(1920.0, 1040.0), WINDOW.size(), Vec2::new(700.0, 400.0), Vec2::new(300.0, 90.0), Vec2::ONE] {
                let area = Rect::from_min_size(Vec2::new(40.0, 60.0), size);
                let parts = layout(area, Needs::Panels);
                for spot in spots(&editor, area) {
                    let inside = spot.area.x >= area.x - 3.0 && spot.area.right() <= area.right() + 3.0 && spot.area.bottom() <= area.bottom() + 0.6;
                    let is_bar = parts.bar.contains(spot.area.center());
                    assert!(inside || is_bar || size.x < 400.0 || size.y < 420.0, "{:?} at {:?} in {size}", spot.press, spot.area);
                    assert!(!spot.hint.is_empty(), "{:?} says nothing", spot.press);
                    assert!(is_bar || !parts.view.contains(spot.area.center()), "{:?} lies over the viewport", spot.press);
                }
            }
        }
    }
}

#[test]
fn a_long_list_goes_to_what_is_selected_and_scrolls() {
    let folder = Folder::new("long");
    let mut rig = (*person(&[("LeftForeArm", "Lever")])).clone();
    for number in 0..200 {
        rig.joints.push(Joint { name: format!("Strand {number}"), parent: Some(4), rest: Placement::IDENTITY });
    }
    let mut editor = open(&folder, &Arc::new(rig));
    editor.select(Some(Part::Role(Role::Toes(Side::Right))));
    let seen = |editor: &RigEditor| {
        let mut bones: Vec<u32> = spots(editor, WINDOW).iter().filter_map(|spot| if let Press::Bone(bone) = spot.press { bone } else { None }).collect();
        bones.sort_unstable();
        bones
    };
    let toes = editor.joint().unwrap();
    assert!(seen(&editor).contains(&toes), "{:?} without {toes}", seen(&editor));
    let list = layout(WINDOW, Needs::Panels).right.center();
    assert!(editor.wheel(WINDOW, list, 100_000.0));
    assert_eq!(seen(&editor).last(), Some(&220), "the end of the list");
    editor.wheel(WINDOW, list, -100_000.0);
    assert_eq!(seen(&editor).first(), Some(&0));
    assert!(!editor.wheel(WINDOW, layout(WINDOW, Needs::Panels).view.center(), 10.0), "that is for the viewport");
}

#[test]
fn words_are_those_of_the_industry() {
    let folder = Folder::new("words");
    let mut editor = open(&folder, &person(&[("LeftForeArm", "Lever")]));
    let mut said: Vec<String> = vec![];
    for stage in Stage::ALL {
        press(&mut editor, Press::Stage(stage));
        for part in [None, Some(Part::Role(FOREARMS[0]))] {
            editor.select(part);
            said.push(editor.status().0);
            said.extend(spots(&editor, WINDOW).into_iter().map(|spot| spot.hint));
        }
    }
    for wrong in ["picture", "figure", "handle", "falling", "shape", "joint of"] {
        assert!(!said.iter().any(|says| says.to_lowercase().contains(wrong)), "{wrong} in {said:?}");
    }
    assert_eq!([panel::metres(1.234), panel::metres(0.42), panel::metres(0.085)], ["1.23 m", "42 cm", "8.5 cm"]);
}

const SIZE: Vec2 = Vec2::new(1600.0, 1200.0);

/// Where the model stands in the editor of these tests, turned and twice as large.
fn place() -> Affine3A {
    Affine3A::from_scale_rotation_translation(Vec3::splat(2.0), Quat::from_rotation_y(0.7), vec3(3.0, 0.5, -2.0))
}

/// A camera at a place that is seen from the model, which looks at a point of it.
fn eye(from: Vec3, to: Vec3) -> CameraSight {
    ViewCamera::towards(place().transform_point3(from), place().transform_point3(to)).sight(Rect::from_min_size(Vec2::ZERO, SIZE))
}

fn on_screen(eye: &CameraSight, at: Vec3) -> Vec2 {
    eye.on_screen(place().transform_point3(at)).unwrap()
}

fn under(forms: impl IntoIterator<Item = (u32, Form)>, eye: &CameraSight, point: Vec2) -> Vec<u32> {
    forms.into_iter().map(|(joint, form)| Shape::new(form).of(joint)).collect::<Shapes>().under(eye, point)
}

const FROM_AHEAD: Vec3 = vec3(1.1, 1.6, -3.0);
const MIDDLE: Vec3 = vec3(0.0, 0.9, 0.0);

#[test]
fn every_bone_is_found_where_it_is_drawn() {
    let rig = person(&[]);
    let lines = bones::lines(&rig, Some(0));
    let eye = eye(FROM_AHEAD, MIDDLE);
    let bones = || lines.iter().map(|line| (line.joint, line.form(&place())));
    for line in &lines {
        let name = &rig.joints[line.joint as usize].name;
        let middle = on_screen(&eye, (line.from + line.to) * 0.5);
        let found = under(bones(), &eye, middle);
        assert!(found.contains(&line.joint), "{name}: {found:?}");
        if ["Arm", "ForeArm", "UpLeg", "Leg", "Head"].iter().any(|end| name.trim_start_matches("Left").trim_start_matches("Right") == *end) {
            assert_eq!(found[0], line.joint, "{name}: {found:?}");
        }
    }
    // Every joint has a line, the last ones to the end of their skin.
    let with_lines = (0..rig.joints.len() as u32).filter(|joint| lines.iter().any(|line| line.joint == *joint)).count();
    assert_eq!(with_lines, rig.joints.len());
    let head = lines.iter().find(|line| rig.joints[line.joint as usize].name == "Head").unwrap();
    assert!((head.to.y - 1.75).abs() < 0.01, "{head:?}");
    // At a knee the shin comes before the thigh that ends there.
    let knee = rig.joints.iter().position(|joint| joint.name == "LeftLeg").unwrap();
    let at = rig.joints_of(&rig.rest())[knee].translation.into();
    assert_eq!(under(bones(), &eye, on_screen(&eye, at))[0], knee as u32);
    assert!(under(bones(), &eye, Vec2::splat(5.0)).is_empty());
}

#[test]
fn what_holds_the_hips_or_only_marks_something_has_no_line() {
    let mut rig = (*person(&[])).clone();
    // An armature above it all, a target for IK beside the body, and the end of the head.
    rig.joints.iter_mut().for_each(|joint| joint.parent = joint.parent.map_or(Some(0), |parent| Some(parent + 1)));
    rig.bones.iter_mut().for_each(|bone| bone.joint += 1);
    let one = |name: &str, parent, y| Joint { name: name.into(), parent, rest: Placement { translation: vec3(0.0, y, 0.0), ..Placement::IDENTITY } };
    rig.joints.insert(0, one("Armature", None, 0.0));
    let head = rig.joints.iter().position(|joint| joint.name == "Head").unwrap() as u32;
    let first = rig.joints.len() as u32;
    rig.joints.extend([one("IK", Some(0), 0.0), one("Target", Some(first), 1.0), one("HeadEnd", Some(head), 0.3)]);
    let lines = bones::lines(&rig, Some(1));
    assert!(lines.iter().all(|line| (1..first).contains(&line.joint)), "{lines:?}");
    let head = lines.iter().find(|line| line.joint == head).unwrap();
    assert!((head.to.y - 1.87).abs() < 1.0e-3, "it goes to the end that the model says, {head:?}");
}

#[test]
fn the_same_spot_again_goes_to_what_lies_behind() {
    let folder = Folder::new("behind");
    let rig = person(&[]);
    let mut editor = open(&folder, &rig);
    let thigh = |side| Some(Part::Role(Role::UpperLeg(side)));
    // From its left, so that one leg hides the other.
    let eye = eye(vec3(-4.0, 0.7, 0.0), vec3(0.0, 0.7, 0.0));
    let at = on_screen(&eye, vec3(-0.1, 0.7, 0.0));
    for wanted in [Side::Left, Side::Right, Side::Left] {
        editor.click_at(at, &eye, &place());
        assert_eq!(editor.part, thigh(wanted));
    }
    editor.click_at(at + Vec2::Y * 9.0, &eye, &place());
    assert_eq!(editor.part, thigh(Side::Left), "that is another spot");
    assert_eq!(editor.hint_at(at, &eye, &place()).unwrap(), "LeftUpLeg, mapped to Left Thigh");
    // The same with colliders, and beside the model there is nothing.
    press(&mut editor, Press::Stage(Stage::Ragdoll));
    editor.select(None);
    for wanted in [Side::Left, Side::Right] {
        editor.click_at(at, &eye, &place());
        assert_eq!(editor.part, thigh(wanted));
    }
    editor.click_at(Vec2::splat(3.0), &eye, &place());
    assert_eq!((editor.part, editor.is_changed()), (None, false));
}

#[test]
fn a_collider_is_drawn_as_large_as_it_is() {
    let folder = Folder::new("outline");
    let rig = person(&[]);
    let mut editor = open(&folder, &rig);
    press(&mut editor, Press::Stage(Stage::Ragdoll));
    editor.select(Some(Part::Role(Role::LowerLeg(Side::Left))));
    let shape = *editor.shape().unwrap();
    let ahead = eye(vec3(-0.1, 0.3, -3.0), vec3(-0.1, 0.3, 0.0));
    let is_under = |eye: &CameraSight, at: Vec3| under([(shape.joint, colliders::form(&shape, &place()))], eye, on_screen(eye, at)) == [shape.joint];
    let middle = (shape.ends[0] + shape.ends[1]) * 0.5;
    let cap = shape.ends[0] + Vec3::Y * shape.radius;
    for (at, way) in [(middle, Vec3::X), (cap, Vec3::Y)] {
        let edge = if way == Vec3::X { at + Vec3::X * shape.radius } else { at };
        assert!(is_under(&ahead, edge - way * 0.01) && !is_under(&ahead, edge + way * 0.01), "{way}");
    }
    // Along its axis only one circle is left.
    let above = eye(shape.ends[0] + vec3(0.0, 3.0, 0.01), shape.ends[0]);
    assert!(is_under(&above, shape.ends[0]) && !is_under(&above, shape.ends[0] + Vec3::X * shape.radius * 1.3));
    // The room of the selected one, for the camera.
    let (low, high) = editor.bounds(&Affine3A::IDENTITY).unwrap();
    assert!(low.cmple(shape.ends[1]).all() && (high.y - cap.y).abs() < 1.0e-4, "{low} {high}");
}

#[test]
fn joint_limits_are_drawn_where_the_joint_bends() {
    let folder = Folder::new("limits");
    let rig = person(&[]);
    let mut editor = open(&folder, &rig);
    let at = |name: &str| {
        let joint = rig.joints.iter().position(|joint| joint.name == name).unwrap();
        Vec3::from(rig.joints_of(&rig.rest())[joint].translation)
    };
    // The front is -Z. A knee bends to the back, an elbow to the front.
    for (role, name, way) in [(Role::LowerLeg(Side::Left), "LeftLeg", 1.0), (FOREARMS[0], "LeftForeArm", -1.0)] {
        editor.select(Some(Part::Role(role)));
        let lines = colliders::limit(editor.shape().unwrap(), at(name));
        let half = lines[0][lines[0].len() / 2];
        assert!((half.z - at(name).z) * way > 0.05, "{name}: {half}");
    }
    editor.select(Some(Part::Role(Role::Head)));
    let lines = colliders::limit(editor.shape().unwrap(), at("Head"));
    assert!(lines.len() == 5 && lines[0].iter().all(|point| point.y > at("Head").y), "a cone round the way of the neck");
    editor.select(Some(Part::Role(Role::Hips)));
    assert!(colliders::limit(editor.shape().unwrap(), at("Hips")).is_empty());
}

#[test]
fn both_stages_are_drawn_over_the_model() {
    let folder = Folder::new("drawn");
    let mut editor = open(&folder, &person(&[]));
    let view = layout(WINDOW, Needs::Panels).view;
    // One of them is inside the model, with most of it behind the camera.
    let inside = eye(MIDDLE, MIDDLE + Vec3::Y);
    let eye = eye(FROM_AHEAD, MIDDLE);
    for stage in Stage::ALL {
        press(&mut editor, Press::Stage(stage));
        for part in [None, Some(Part::Role(FOREARMS[0])), Some(Part::Role(Role::Head))] {
            editor.select(part);
            for eye in [&eye, &inside] {
                paint(view, |ctx| {
                    // Without any room nothing is drawn, so nothing gets past the edge of the viewport.
                    editor.paint_view(ctx, Rect { width: 0.0, ..view }, eye, &place(), Some(view.center()));
                    assert_eq!(ctx.canvas.batch_count(), 0);
                    editor.paint_view(ctx, view, eye, &place(), Some(view.center()));
                    assert_ne!(ctx.canvas.batch_count(), 0);
                });
            }
        }
    }
}

fn paint(area: Rect, draw: impl FnOnce(&mut Paint<'_>)) {
    let (mut canvas, font, theme) = (Canvas::new(), Font::default(), Theme::default());
    draw(&mut Paint {
        canvas: &mut canvas,
        font: &font,
        theme: &theme,
        bounds: area,
        viewport: area,
        scale: 1.0,
        focused: false,
        hovered: false,
        pressed: false,
        enabled: true,
    });
}

/// The tab as Hex has it, until the model stands there and somebody walks in the corner.
fn tab(folder: &Folder) -> (RigTab, Frame) {
    let mut tab = RigTab::new(Library3D::new(&folder.0), &folder.0.join(MODEL)).unwrap();
    paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    let mut frame = Frame { scale_factor: 1.0, ..Frame::default() };
    let until = Instant::now() + Duration::from_secs(50);
    while frame.world3d.as_ref().is_none_or(|shown| shown.views.len() < 2) {
        assert!(Instant::now() < until, "nobody walks: {:?}", tab.editor.status());
        go_on(&mut tab);
        tab.draw(WINDOW, None, &mut frame);
        std::thread::sleep(Duration::from_millis(10));
    }
    (tab, frame)
}

fn go_on(tab: &mut RigTab) {
    tab.library.models.borrow_mut().poll(&mut vec![]);
    tab.tick(&mut event_ctx(), 1.0 / 60.0);
}

fn event_ctx() -> EventCtx {
    EventCtx::new(WINDOW, WINDOW, true, true, false, true, Font::default())
}

fn send(tab: &mut RigTab, event: InputEvent, mouse: Vec2) {
    tab.event(&mut event_ctx(), &Event { time: 0.0, event, modifiers: Modifiers::default(), mouse }, WINDOW);
}

#[test]
fn a_model_is_seen_from_the_front_and_walks_in_the_corner() {
    let folder = Folder::new("tab");
    let (mut tab, frame) = tab(&folder);
    let views = &frame.world3d.as_ref().unwrap().views;
    assert_ne!(views[0].layer, views[1].layer);
    let front = tab.editor.edit().unwrap().mapping().body.front(tab.editor.rig.as_ref().unwrap()).unwrap();
    assert!(tab.stage.camera.ahead().dot(front) < -0.5, "it is seen from behind");
    let light = tab.world.world_matrix(tab.sun).unwrap().transform_vector3(Vec3::NEG_Z);
    assert!(light.dot(front) < -0.4 && light.y < -0.4, "it is lit from behind");

    // A click on the head selects it, and one on the preview only stops the walk.
    let view = layout(WINDOW, Needs::Panels).view;
    let head = tab.editor.edit().unwrap().mapping().body.get(Role::Head).unwrap() as u32;
    let line = tab.editor.lines().into_iter().find(|line| line.joint == head).unwrap();
    let sight = tab.stage.sight(view);
    let at = sight.on_screen((line.from + line.to) * 0.5).unwrap();
    // The bones of the face are in front of it, and another click on the same spot goes on to what lies behind.
    let bones = tab.editor.under(at, &sight, &Affine3A::IDENTITY);
    let clicks = 1 + bones.iter().position(|bone| *bone == head).expect("the head is under the pointer");
    for down in [true, false].repeat(clicks) {
        send(&mut tab, InputEvent::mouse(MouseButton::Left, down, at), at);
    }
    assert_eq!(tab.editor.part, Some(Part::Role(Role::Head)), "after {clicks} clicks");
    let corner = tab.preview.area(view).expect("the preview").center();
    assert!(tab.preview.plays());
    for down in [true, false] {
        send(&mut tab, InputEvent::mouse(MouseButton::Left, down, corner), corner);
    }
    assert!(!tab.preview.plays() && tab.editor.part == Some(Part::Role(Role::Head)));

    // Whatever can be clicked in the panels says what it does, and the viewport has no tooltip.
    paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    let save = tab.desk.button(Want::Save);
    let over = horizon_input::Pointer::mouse(horizon_input::Phase::Move, save, MouseButton::Left);
    send(&mut tab, InputEvent::Pointer(over), save);
    let tooltip = tab.tooltip_at(WINDOW, save).expect("Save explains why it is disabled");
    assert_eq!(horizon_ui::tip::Said::of(&tooltip).why, "No changes");
    send(&mut tab, InputEvent::MouseMotion(view.center()), view.center());
    assert_eq!(tab.tooltip_at(WINDOW, view.center()), None);

    // Without a foot nobody walks, and undo brings the walk back. Nothing is saved for that.
    tab.editor.press(Press::Part(Part::Role(Role::Foot(Side::Left))), Rect::default(), 0.0);
    tab.editor.press(Press::Bone(None), Rect::default(), 0.0);
    assert!(tab.is_unsaved());
    let walks = |tab: &mut RigTab, wanted: bool| {
        let until = Instant::now() + Duration::from_secs(20);
        go_on(tab);
        while tab.preview.is_busy() || tab.preview.area(view).is_some() != wanted {
            assert!(Instant::now() < until, "the walk doesn't follow the mapping");
            std::thread::sleep(Duration::from_millis(5));
            go_on(tab);
        }
    };
    walks(&mut tab, false);
    tab.history(false);
    assert!(!tab.is_unsaved() && !folder.file().exists());
    walks(&mut tab, true);
}

#[test]
fn the_hair_tab_brush_uses_a_viewport_pick_and_can_undo_it() {
    use horizon::render3d::StrandAt;
    use super::super::character::BESIDE;
    use super::page::StrandLook;

    let folder = Folder::new("hair");
    let (_, groom) = BESIDE.iter().find(|(name, _)| *name == "models/figure.groom").unwrap();
    std::fs::write(folder.0.join("models/giant.groom"), groom).unwrap();
    let (mut tab, _) = tab(&folder);
    paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    // The next tick places the toolbar in the painted window before it receives a click.
    go_on(&mut tab);
    paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    let [rig, hair, outfit] = [Page::Rig, Page::Hair, Page::Outfit].map(|page| tab.desk.button(Want::Page(page)));
    assert!(rig.x < hair.x && hair.x < outfit.x);
    for down in [true, false] {
        send(&mut tab, InputEvent::mouse(MouseButton::Left, down, hair), hair);
    }
    go_on(&mut tab);
    assert_eq!(tab.page, Page::Hair);
    let ready = |tab: &RigTab| tab.seen_page().unwrap().page.borrow().bounds().is_some();
    let until = Instant::now() + Duration::from_secs(30);
    while !ready(&tab) {
        assert!(Instant::now() < until, "the groom is still loading");
        go_on(&mut tab);
        std::thread::sleep(Duration::from_millis(5));
    }
    paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    let view = tab.room(WINDOW).view;
    let at = view.center();
    send(&mut tab, InputEvent::key(Key::Number2, true), at);
    send(&mut tab, InputEvent::mouse(MouseButton::Left, true, at), at);
    send(&mut tab, InputEvent::mouse(MouseButton::Left, false, at), at);
    // This is the answer that the renderer sends after the quick click has already ended.
    let strand = StrandLook { at: StrandAt { number: 0, along: 0.5 }, position: Vec3::Y, pose: Affine3A::IDENTITY, root_pose: Affine3A::IDENTITY };
    tab.supply_strand_pick(&mut event_ctx(), view, Some(strand));
    assert!(tab.is_unsaved(), "the viewport did not cut the selected strand");
    let undo = Event { time: 0.0, event: InputEvent::key(Key::Z, true), modifiers: Modifiers { control: true, ..Modifiers::default() }, mouse: at };
    tab.event(&mut event_ctx(), &undo, WINDOW);
    assert!(!tab.is_unsaved(), "Undo did not restore the groom");

    // Alt over hair edits the region; an Alt drag that starts beside it still steers the camera.
    let alt = |event, mouse| Event { time: 0.0, event, modifiers: Modifiers { alt: true, ..Modifiers::default() }, mouse };
    let there = at + Vec2::new(42.0, 12.0);
    let camera = tab.stage.camera.clone();
    let start = alt(InputEvent::mouse(MouseButton::Left, true, at), at);
    let drag = alt(InputEvent::Pointer(horizon_input::Pointer::mouse(horizon_input::Phase::Move, there, MouseButton::Left)), there);
    let release = alt(InputEvent::mouse(MouseButton::Left, false, there), there);
    tab.event(&mut event_ctx(), &start, WINDOW);
    tab.supply_strand_pick(&mut event_ctx(), view, Some(strand));
    assert_eq!(tab.stage.camera, camera);
    tab.event(&mut event_ctx(), &release, WINDOW);
    tab.supply_strand_pick(&mut event_ctx(), view, Some(strand));
    assert_eq!(tab.stage.camera, camera);
    tab.event(&mut event_ctx(), &start, WINDOW);
    tab.event(&mut event_ctx(), &drag, WINDOW);
    tab.event(&mut event_ctx(), &release, WINDOW);
    tab.supply_strand_pick(&mut event_ctx(), view, None);
    assert_ne!(tab.stage.camera.angles, camera.angles);
    assert!(!tab.stage.is_held());
}

#[test]
fn the_figure_has_the_same_hair_on_every_page() {
    use horizon::components3d::Hair3D;
    use super::super::character::BESIDE;

    let folder = Folder::new("hair-on-every-page");
    let (_, groom) = BESIDE.iter().find(|(name, _)| *name == "models/figure.groom").unwrap();
    std::fs::write(folder.0.join("models/giant.groom"), groom).unwrap();
    let (mut tab, _) = tab(&folder);
    let hair_on = |tab: &mut RigTab| {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            go_on(tab);
            let hair = tab.world.entity(tab.figure).unwrap().enabled_components::<Hair3D>().next().cloned();
            if let Some(hair) = hair {
                return hair;
            }
            assert!(Instant::now() < until, "the figure has no strands on the page {:?}", tab.page);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    // The hair was never opened before the first two of them.
    let shown = hair_on(&mut tab);
    assert_eq!(shown.groom.as_str(), "models/giant.groom");
    for page in [Page::Outfit, Page::Hair, Page::Outfit, Page::Rig] {
        tab.turn_to(&mut event_ctx(), page);
        go_on(&mut tab);
        let now = tab.world.entity(tab.figure).unwrap().enabled_components::<Hair3D>().next().cloned();
        assert_eq!(now.as_ref(), Some(&shown), "{page:?}");
    }
    assert!(!tab.is_unsaved());
}

#[test]
fn the_first_outfit_frame_presents_the_controls_before_recording_a_new_viewport() {
    let folder = Folder::new("first-outfit-frame");
    let (mut tab, _) = tab(&folder);
    tab.turn_to(&mut event_ctx(), Page::Outfit);
    go_on(&mut tab);
    paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    let mut frame = Frame { scale_factor: 1.0, ..Frame::default() };
    tab.draw(WINDOW, None, &mut frame);
    assert!(frame.world3d.is_none());
    assert!(tab.room(WINDOW).cards.width > 0.0 && tab.desk.button(Want::Save).x > 0.0);
    go_on(&mut tab);
    tab.draw(WINDOW, None, &mut frame);
    assert!(frame.world3d.is_some());

    tab.turn_to(&mut event_ctx(), Page::Rig);
    go_on(&mut tab);
    tab.turn_to(&mut event_ctx(), Page::Outfit);
    go_on(&mut tab);
    let mut frame = Frame { scale_factor: 1.0, ..Frame::default() };
    tab.draw(WINDOW, None, &mut frame);
    assert!(frame.world3d.is_some(), "returning to Outfit keeps its viewport from the first frame");
}

#[test]
fn opening_hair_before_outfit_draws_does_not_defer_the_next_outfit_frame() {
    let folder = Folder::new("first-outfit-interrupted");
    let (mut tab, _) = tab(&folder);
    let mut ctx = event_ctx();
    tab.turn_to(&mut ctx, Page::Outfit);
    tab.turn_to(&mut ctx, Page::Hair);
    tab.turn_to(&mut ctx, Page::Outfit);
    go_on(&mut tab);
    let mut frame = Frame { scale_factor: 1.0, ..Frame::default() };
    tab.draw(WINDOW, None, &mut frame);
    assert!(frame.world3d.is_some());
}

#[test]
fn the_character_controls_are_centered_in_their_bars() {
    let folder = Folder::new("centered-bars");
    let (mut tab, _) = tab(&folder);
    tab.turn_to(&mut event_ctx(), Page::Outfit);
    go_on(&mut tab);
    paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    let room = tab.room(WINDOW);
    for (button, bar) in [(Want::Save, room.bar), (Want::Play, room.motion)] {
        let difference = tab.desk.button(button).y - bar.center().y;
        assert!(difference.abs() <= 1.0, "{button:?} is {difference:.1} px from the center");
    }
}

#[test]
fn a_garment_is_worn_on_its_page_and_saved_with_the_rig() {
    let folder = Folder::new("outfit");
    let coat = "let garment = {\n  slot: \"outer\",\n  model: \"models/coat.glb\",\n};\n";
    let file = folder.0.join("models/coat.garment.hor");
    std::fs::write(&file, coat).unwrap();
    let mut names = ProjectNames::default();
    names.read_now(&folder.0, std::slice::from_ref(&file));
    let (mut tab, _) = tab(&folder);
    tab.learn(&names.index);
    let show = |tab: &mut RigTab| {
        paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
        go_on(tab);
        paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    };
    let press = |tab: &mut RigTab, at: Vec2| {
        send(tab, InputEvent::MouseMotion(at), at);
        for down in [true, false] {
            send(tab, InputEvent::mouse(MouseButton::Left, down, at), at);
        }
    };
    show(&mut tab);
    let to_page = tab.desk.button(Want::Page(Page::Outfit));
    press(&mut tab, to_page);
    show(&mut tab);
    assert_eq!(tab.page, Page::Outfit);
    let worn = |tab: &RigTab| tab.world.iter().map(|(_, entity)| entity.enabled_components::<Garment3D>().count()).sum::<usize>();
    assert_eq!(worn(&tab), 0);

    // The second press right after the first puts it on. Its card is below the search and the slots.
    let room = tab.room(WINDOW);
    let places: Vec<_> = (0..30).map(|step| room.cards.min() + Vec2::new(70.0, 8.0 + 12.0 * step as f32)).collect();
    let mut card = Vec2::ZERO;
    for at in places {
        if worn(&tab) == 0 {
            press(&mut tab, at);
            press(&mut tab, at);
            show(&mut tab);
            card = at;
        }
    }
    assert_eq!(worn(&tab), 1, "no card puts the coat on");
    assert!(!tab.is_unsaved(), "what is tried on is in no file");
    let undo = tab.desk.button(Want::Undo);
    press(&mut tab, undo);
    show(&mut tab);
    assert_eq!(worn(&tab), 0);

    // It is worn when its card is let go over the figure, and stays off beside it.
    for (target, wanted) in [(room.right.center(), 0), (room.view.center(), 1)] {
        send(&mut tab, InputEvent::mouse(MouseButton::Left, true, card), card);
        for at in [card + Vec2::splat(12.0), target] {
            let InputEvent::Pointer(mut pointer) = InputEvent::mouse(MouseButton::Left, true, at) else { unreachable!() };
            pointer.phase = horizon_input::Phase::Move;
            send(&mut tab, InputEvent::Pointer(pointer), at);
        }
        assert!(tab.seen_page().unwrap().held().is_some_and(|(at, ghost)| at == target && ghost.name == "Coat"));
        paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
        send(&mut tab, InputEvent::mouse(MouseButton::Left, false, target), target);
        show(&mut tab);
        assert_eq!(worn(&tab), wanted, "let go at {target}");
    }
    tab.history(false);
    show(&mut tab);
    assert_eq!(worn(&tab), 0);

    // The figure is bare of it on the page of the rig, where the bones can be clicked again.
    tab.history(true);
    show(&mut tab);
    assert_eq!(worn(&tab), 1);
    let to_rig = tab.desk.button(Want::Page(Page::Rig));
    press(&mut tab, to_rig);
    show(&mut tab);
    assert_eq!((worn(&tab), tab.page), (0, Page::Rig));
}

#[test]
fn a_figure_is_seen_from_each_side_and_moves_as_the_bars_say() {
    let folder = Folder::new("sides");
    let (mut tab, _) = tab(&folder);
    let rig_eye = tab.stage.camera.clone();
    let front = tab.editor.edit().unwrap().mapping().body.front(tab.editor.rig.as_ref().unwrap()).unwrap();
    tab.turn_to(&mut event_ctx(), Page::Outfit);
    go_on(&mut tab);
    paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    go_on(&mut tab);
    let press = |tab: &mut RigTab, want: Want| {
        let at = tab.desk.button(want);
        for down in [true, false] {
            send(tab, InputEvent::mouse(MouseButton::Left, down, at), at);
        }
        go_on(tab);
    };
    assert!(tab.stage.camera.ahead().dot(front) < -0.99);
    for (side, wanted) in [(Facing::Back, 1.0), (Facing::Side, 0.0), (Facing::Front, -1.0)] {
        press(&mut tab, Want::Look(side));
        assert!((tab.stage.camera.ahead().dot(front) - wanted).abs() < 0.01, "{side:?}");
    }
    // It turns as long as that is on, and stands to the front again after it.
    let stands = |tab: &RigTab| tab.world.query::<Mesh3D>().filter_map(|(id, _)| tab.world.world_matrix(id)).map(|at| at.x_axis.x).fold(1.0_f32, f32::min);
    press(&mut tab, Want::Turn);
    (0..30).for_each(|_| go_on(&mut tab));
    assert!(stands(&tab) < 0.99);
    press(&mut tab, Want::Turn);
    assert!(stands(&tab) > 0.999);
    let light = tab.world.world_matrix(tab.sun).unwrap().transform_vector3(Vec3::NEG_Z);
    assert!(light.dot(front) < -0.4, "it is lit from behind");

    // The page of the rig has its own camera.
    let other = tab.stage.camera.clone();
    tab.turn_to(&mut event_ctx(), Page::Rig);
    assert_eq!(tab.stage.camera, rig_eye);
    tab.turn_to(&mut event_ctx(), Page::Outfit);
    assert_eq!(tab.stage.camera, other);
}

/// A page that takes every drag, and notes what it is told.
#[derive(Default)]
struct Combs {
    said: Vec<String>,
    refuses: bool,
}

impl PageModel for Combs {
    fn build(&self, _: page::Side, _: &mut horizon_ui::view::Parts<'_>) {}
    fn heard(&mut self, _: page::Side, _: &'static str, _: horizon_ui::view::Said) {}
    fn revision(&self) -> u64 {
        0
    }
    fn show(&mut self, _: &mut horizon::scene::World, _: horizon::scene::EntityId, _: bool) {}
    fn status(&self) -> (String, bool) {
        Default::default()
    }
    fn title(&self) -> String {
        String::new()
    }
    fn unsaved(&self) -> Vec<PathBuf> {
        vec![]
    }
    fn steps(&self) -> [bool; 2] {
        [true; 2]
    }
    fn history(&mut self, _: bool) {
        self.said.push("undo".into());
    }
    fn save(&mut self) -> Result<(), String> {
        self.said.push("save".into());
        Ok(())
    }
    fn hover(&mut self, look: Option<&Look>) {
        self.said.push(if look.is_some() { "hover" } else { "away" }.into());
    }
    fn grab(&mut self, _: &Look, _: Modifiers) -> bool {
        self.said.push("grab".into());
        !self.refuses
    }
    fn drag(&mut self, _: &Look) {
        self.said.push("drag".into());
    }
    fn let_go(&mut self, keeps: bool) {
        self.said.push(format!("let go {keeps}"));
    }
    fn key(&mut self, key: Key, _: Modifiers) -> bool {
        self.said.push(format!("{key:?}"));
        true
    }
}

#[test]
fn a_page_has_the_drags_in_the_viewport() {
    let folder = Folder::new("combs");
    let (mut tab, _) = tab(&folder);
    let combs = Rc::new(RefCell::new(Combs::default()));
    tab.pages = vec![(Page::Outfit, Paged::new(combs.clone()))];
    let button = |down, at| InputEvent::mouse(MouseButton::Left, down, at);
    let goes = |at: Vec2| {
        let InputEvent::Pointer(mut pointer) = button(true, at) else { unreachable!() };
        pointer.phase = horizon_input::Phase::Move;
        InputEvent::Pointer(pointer)
    };
    let said = || combs.borrow_mut().said.drain(..).filter(|said| said != "hover" && said != "away").collect::<Vec<_>>();
    let (middle, outside) = (layout(WINDOW, Needs::Panels).view.center(), tab.room(WINDOW).right.center());
    send(&mut tab, button(true, middle), middle);
    send(&mut tab, button(false, middle), middle);
    assert!(said().is_empty(), "the page of the rig is in front");

    tab.turn_to(&mut event_ctx(), Page::Outfit);
    combs.borrow_mut().said.clear();
    send(&mut tab, goes(middle), middle);
    send(&mut tab, goes(outside), outside);
    assert_eq!(std::mem::take(&mut combs.borrow_mut().said), ["hover", "away"]);

    send(&mut tab, button(true, middle), middle);
    send(&mut tab, goes(outside), outside);
    send(&mut tab, button(false, outside), outside);
    assert_eq!(said(), ["grab", "drag", "let go true"]);
    // Escape takes it back, and the button that goes up after it is no news.
    send(&mut tab, button(true, middle), middle);
    send(&mut tab, InputEvent::key(Key::Escape, true), middle);
    send(&mut tab, button(false, middle), middle);
    assert_eq!(said(), ["grab", "let go false"]);
    for ends in [InputEvent::Focus(false), InputEvent::key(Key::B, true)] {
        send(&mut tab, button(true, middle), middle);
        send(&mut tab, ends, middle);
        tab.save().unwrap();
        send(&mut tab, button(false, middle), middle);
    }
    assert_eq!(said(), ["grab", "let go false", "save", "grab", "B", "let go true", "save"]);
    // The camera has it with Alt, and where the page doesn't want it.
    let with_alt = Event { time: 0.0, event: button(true, middle), modifiers: Modifiers { alt: true, ..Modifiers::default() }, mouse: middle };
    tab.event(&mut event_ctx(), &with_alt, WINDOW);
    send(&mut tab, button(false, middle), middle);
    assert!(said().is_empty() && !tab.stage.is_held());
    combs.borrow_mut().refuses = true;
    send(&mut tab, button(true, middle), middle);
    send(&mut tab, goes(outside), outside);
    send(&mut tab, button(false, outside), outside);
    assert_eq!(said(), ["grab"]);
}

#[test]
fn the_model_falls_as_a_ragdoll_and_stands_up_again() {
    let folder = Folder::new("falls");
    let (mut tab, _) = tab(&folder);
    tab.editor.press(Press::Stage(Stage::Ragdoll), Rect::default(), 0.0);
    let key = |down| InputEvent::key(Key::Space, down);
    let middle = layout(WINDOW, Needs::Panels).view.center();
    for down in [true, false] {
        send(&mut tab, key(down), middle);
    }
    assert!(tab.editor.is_simulating());
    let state = |tab: &RigTab| tab.falls.and_then(|(doll, _)| Some(tab.world.get::<Ragdoll3D>(doll)?.state()));
    // Ten seconds are enough for anybody to lie still.
    let falls = (0..600).take_while(|_| {
        go_on(&mut tab);
        state(&tab) != Some(RagdollState3D::Lying)
    });
    let ticks = falls.count();
    assert!((20..600).contains(&ticks), "it lay after {ticks} ticks");
    // A bone can't be clicked where the model stood.
    for down in [true, false] {
        send(&mut tab, InputEvent::mouse(MouseButton::Left, down, middle), middle);
    }
    assert_eq!(tab.editor.part, None);
    send(&mut tab, InputEvent::key(Key::Escape, true), middle);
    go_on(&mut tab);
    assert!(tab.falls.is_none() && !tab.editor.is_simulating());
}

#[test]
fn whoever_saves_with_a_slider_in_the_hand_lets_go_of_it() {
    let folder = Folder::new("hand");
    let (mut tab, _) = tab(&folder);
    tab.editor.press(Press::Stage(Stage::Ragdoll), Rect::default(), 0.0);
    tab.editor.select(Some(Part::Role(FOREARMS[0])));
    tab.draw(WINDOW, None, &mut Frame { scale_factor: 1.0, ..Frame::default() });
    // The panels are painted after the viewport, and only that says where a slider is.
    paint(WINDOW, |ctx| tab.paint(ctx, WINDOW));
    let track = tab.spots.iter().find(|spot| spot.press == Press::Slide(Slider::Radius)).unwrap().area.center();
    send(&mut tab, InputEvent::mouse(MouseButton::Left, true, track), track);
    assert!(tab.editor.is_sliding() && tab.stage.is_held());
    let event = Event { time: 0.0, event: InputEvent::key(Key::S, true), modifiers: CTRL, mouse: track };
    tab.event(&mut event_ctx(), &event, WINDOW);
    assert!(!tab.editor.is_sliding() && !tab.stage.is_held(), "the viewport doesn't answer any more");
}

#[test]
fn the_inspector_opens_the_rig_in_place_of_the_scene() {
    let folder = Folder::new("opens");
    let mut view = EngineWorkspaceView::new();
    view.project = Some(folder.0.clone());
    for _ in 0..2 {
        view.activate(Hit::EditRig(MODEL.into()), Vec2::ZERO, WINDOW, &mut event_ctx(), 0.0);
        assert_eq!(view.editors.open(), [(folder.0.join(MODEL), false)]);
    }
    view.editors.close(&folder.0.join(MODEL));
    assert!(!view.editors.is_in_front(), "it was opened twice");
}
