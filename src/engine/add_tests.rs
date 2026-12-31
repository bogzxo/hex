//! What the menu for new entities, the Inspector and "Player with its own script" write into a project is read by the
//! engine and by `hidl check`, in every kind of project that the wizard makes. A starter that is refused is the first
//! thing somebody sees of the language.

use std::path::Path;
use std::sync::Arc;

use horizon::assets2d::Assets2D;
use horizon::content::{ContentStore, DiskSource};

use horizon_ui::theme::Tone;

use super::*;
use crate::hidl_project::model::play_tests::{Made, run, said};
use crate::hidl_project::{ProjectTemplate, TypingMode};
use crate::test_parts::{Part, in_parts};

/// A map with one place to stand on and no picture.
const MAP: &str = r#"<map orientation="orthogonal" width="1" height="1" tilewidth="8" tileheight="8">
<objectgroup name="floor"><object id="1" x="0" y="0" width="8" height="8"/></objectgroup>
</map>
"#;

fn with_a_map(root: &Path) {
    std::fs::create_dir_all(root.join("assets/maps")).unwrap();
    std::fs::write(root.join("assets/maps/room.tmx"), MAP).unwrap();
}

/// What the menu makes, by the names it shows.
fn entries(view: &EngineWorkspaceView) -> Vec<(String, Option<String>)> {
    let all = view.options(&Popup::Create).into_iter();
    all.filter_map(|(name, hit)| match hit {
        Hit::Create(kind) if !matches!(kind.as_deref(), Some(character::woman::ENTRY | viewport3d::KIT_ENTRY)) => Some((name, kind)),
        _ => None,
    }).collect()
}

/// Does one thing to the open document. It has to change, and nothing may be said against it.
#[track_caller]
fn adds(view: &mut EngineWorkspaceView, what: &str, add: impl FnOnce(&mut EngineWorkspaceView)) {
    let before = view.document.as_ref().expect("a document").source.clone();
    let lines = view.dock().log().len();
    add(view);
    let against: Vec<_> = {
        let dock = view.dock();
        let log = dock.log();
        log.lines().skip(lines).filter(|line| line.tone != Tone::Neutral).map(|line| line.says.clone()).collect()
    };
    assert!(against.is_empty(), "{what}: {against:?}");
    assert!(view.document.as_ref().expect("a document").source != before, "{what} adds nothing");
}

/// The entity that came last.
fn newest(view: &EngineWorkspaceView) -> Option<usize> {
    view.document.as_ref().and_then(|document| document.entities.len().checked_sub(1))
}

/// Makes scenes or prefabs in the project with everything that can be added to one.
fn add_everything(root: &Path, prefab: bool, solid: bool) {
    let mut view = EngineWorkspaceView::new();
    view.set_workspace_data(Some(root.to_path_buf()), None);
    let new_file = |view: &mut EngineWorkspaceView| {
        assert!(view.document.is_none() || view.save(), "what was there is saved");
        view.create_document(prefab, solid);
        let document = view.document.as_ref().expect("the new file");
        assert!(document.is_3d() == solid && document.format.prefab() == prefab);
    };

    // With nothing chosen, and then with everything in one entity.
    for inside in [false, true] {
        new_file(&mut view);
        for (name, kind) in entries(&view) {
            // A scene has one weather, so each of them gets its own.
            if kind.as_ref().is_some_and(|kind| kind.starts_with(&format!("{}: ", environment3d::WEATHER_MENU))) {
                new_file(&mut view);
            }
            let parent = inside.then(|| view.document.as_ref()?.entities.iter().position(|node| node.parent.is_none()));
            view.select(parent.flatten());
            adds(&mut view, &name, |view| view.create_beside(kind.as_deref()));
        }
    }

    // The list of the Inspector, each on an entity of its own.
    new_file(&mut view);
    // One that expects others beside it brings them along. A script for the other kind of game has nothing to do here.
    let kinds = view.component_kinds();
    let fits = |script: &document::Script| {
        let is_known = |kind: &String| kinds.contains(kind) || view.scripts.iter().any(|(other, _)| other.name == *kind);
        script.expects.iter().all(|(_, kind)| is_known(kind))
    };
    let scripts: Vec<_> = view.scripts.iter().filter(|(script, _)| fits(script)).map(|(script, _)| script.name.clone()).collect();
    for kind in view.component_kinds().into_iter().chain(scripts) {
        view.select(None);
        adds(&mut view, "Empty entity", |view| view.create_beside(None));
        let new = newest(&view);
        view.select(new);
        adds(&mut view, &kind, |view| view.add_component(&kind));
    }
    assert!(view.save());
    view.finish_saves();
    assert!(view.unsaved_documents().is_empty());
}

/// Every document is one that the game can load.
#[track_caller]
fn the_engine_reads(root: &Path) {
    let assets = Assets2D::new(Arc::new(ContentStore::new(Arc::new(DiskSource::with_root(root)))));
    let listing = listing::Listing::of(root);
    let mut count = 0;
    for path in listing.paths() {
        let name = path.strip_prefix(root).expect("a file of the project").to_string_lossy().replace('\\', "/");
        let read = if name.ends_with(".scene.hor") {
            assets.scene_spec(&name, None).map(drop)
        } else if name.ends_with(".prefab.hor") {
            assets.prefab_spec(&name, None).map(drop)
        } else {
            continue;
        };
        count += 1;
        assert!(read.is_ok(), "{name}: {}", read.unwrap_err());
    }
    assert!(count >= 4, "only {count}");
}

fn in_projects_of(template: ProjectTemplate, part: Part) {
    for (_, typing) in TypingMode::ALL.into_iter().enumerate().filter(|(n, _)| part.has(*n)) {
        in_a_project_of(template, typing);
    }
}

fn in_a_project_of(template: ProjectTemplate, typing: TypingMode) {
    let made = Made::new(&format!("add-{template:?}-{}", typing.as_str()));
    let root = made.project(template, &format!("{template:?} {}", typing.as_str()), typing);
    with_a_map(&root);
    for (prefab, solid) in [(false, false), (false, true), (true, false), (true, true)] {
        add_everything(&root, prefab, solid);
    }
    // More than once, and in a 2D project as well, which the command palette offers.
    let mut view = EngineWorkspaceView::new();
    view.set_workspace_data(Some(root.clone()), None);
    for _ in 0..3 {
        view.add_character();
        assert!(view.is_3d() && view.save());
    }
    the_engine_reads(&root);
    // A component that stands alone waits for the one it belongs to, and the check says so with W020. Nothing else is wrong.
    let check = run("hidl", &["check", &root.display().to_string()]);
    let found = said(&check);
    let other = found.lines().find(|line| line.contains("warning[") && !line.contains("warning[W020]"));
    assert!(check.status.success() && other.is_none(), "{}\n{other:?}\n{found}", root.display());
}

#[test]
fn a_tilemap_starts_with_the_first_map_of_the_project() {
    let made = Made::new("add-map");
    let root = made.project(ProjectTemplate::Scene2d, "Maps", TypingMode::ALL[0]);
    let open = || {
        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), None);
        view.create_document(false, false);
        view
    };
    let written = |view: &EngineWorkspaceView| view.document.as_ref().unwrap().source.contains("asset: \"assets/maps/room.tmx\"");

    let mut view = open();
    adds(&mut view, "a map without a file", |view| view.create_beside(Some("Tilemap2D")));
    let last = view.said().pop().expect("a line that says what is missing");
    assert!(last.contains("No tilemap in this project"), "{last}");
    assert!(!written(&view));

    with_a_map(&root);
    let mut view = open();
    adds(&mut view, "the menu", |view| view.create_beside(Some("Tilemap2D")));
    assert!(written(&view), "the menu");

    let mut view = open();
    adds(&mut view, "an entity", |view| view.create_beside(None));
    let new = newest(&view);
    view.select(new);
    adds(&mut view, "the Inspector", |view| view.add_component("Tilemap2D"));
    assert!(written(&view), "the Inspector");
}

// Each part is a project of its own, which alone takes some seconds.
in_parts!(all_that_a_2d_game_can_be_given_is_in_order, |part| in_projects_of(ProjectTemplate::Scene2d, part), one two three);
in_parts!(all_that_a_3d_game_can_be_given_is_in_order, |part| in_projects_of(ProjectTemplate::Scene3d, part), one two three);
in_parts!(all_that_a_project_without_a_game_can_be_given_is_in_order, projects_without_a_game, one two three);

fn projects_without_a_game(part: Part) {
    let without = ProjectTemplate::ALL.into_iter().filter(|it| !matches!(it, ProjectTemplate::Scene2d | ProjectTemplate::Scene3d));
    let cases = without.flat_map(|template| TypingMode::ALL.map(|typing| (template, typing)));
    for (_, (template, typing)) in cases.enumerate().filter(|(n, _)| part.has(*n)) {
        in_a_project_of(template, typing);
    }
}
