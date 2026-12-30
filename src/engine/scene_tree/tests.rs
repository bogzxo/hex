use super::*;

fn document(source: &str) -> Document {
    Document::parse("Test.scene.hor".into(), source.into()).unwrap()
}

/// A tree that knows this document, where the first entity is chosen.
fn tree_of(document: &Document) -> SceneTree {
    let mut tree = SceneTree::new(Rc::default());
    learn(&mut tree, document, Some(0), &[]);
    tree
}

fn learn(tree: &mut SceneTree, document: &Document, selected: Option<usize>, also: &[usize]) {
    let pictures: Rc<[Option<Rc<Path>>]> = Rc::from([]);
    tree.learn(&Now { doc: Some(document), pictures: &pictures, selected, also, running: false, isolated_out: None, sets: &[] });
}

/// The names from the top down, each with a dash for how far in it stands.
fn names(tree: &SceneTree) -> Vec<String> {
    tree.rows.iter().map(|row| format!("{}{}", "-".repeat(row.depth), row.name)).collect()
}

const YARD: &str = "scene 3d\nentity Yard {\n    entity Wall {\n    },\n    entity Gate {\n    },\n}\nentity Lamp {\n}\n";

#[test]
fn a_copy_is_marked_only_when_it_says_something_else_than_its_prefab() {
    let document = document(
        "scene 3d\nentity Moved: prefabs.coin {\n    position: (1, 2, 3),\n    locked: true,\n}\n\
        entity Turned: prefabs.coin {\n    position: (1, 2, 3),\n    rotation: (0, 90, 0),\n}\n\
        entity Bigger: prefabs.coin {\n    zone.radius: 2,\n}\nentity Plain {\n    scale: (2, 2, 2),\n}\n",
    );
    let marked: Vec<_> = document.entities.iter().map(differs).collect();
    assert_eq!(marked, [false, true, true, false]);
}

#[test]
fn the_filter_finds_an_entity_by_each_of_its_tags() {
    let document = document(
        "scene 3d\nentity Hero {\n    tags: [player, Night],\n}\nentity Coin {\n    tags: [pickup],\n}\nentity Night {\n}\n",
    );
    for (filter, wanted) in [("tag:player", vec!["Hero"]), ("tag:night", vec!["Hero"]), ("tag:pickup", vec!["Coin"]), ("tag:play", vec![])] {
        let mut tree = tree_of(&document);
        tree.filter = filter.into();
        tree.forget();
        learn(&mut tree, &document, Some(0), &[]);
        assert_eq!(names(&tree), wanted, "{filter}");
    }
}

#[test]
fn the_filter_finds_assets_that_entities_use() {
    let document = document(
        "scene 3d\nentity Cargo {\n    tags: [props],\n    Mesh3D mesh { asset: \"models/Crate Box.glb\" },\n}\n\
        entity Room: prefabs.hall {\n}\nentity Crate {\n}\n",
    );
    for (filter, wanted) in [
        ("uses:crate", vec!["Cargo"]),
        ("uses:models/crate tag:props", vec!["Cargo"]),
        ("uses:\"models/Crate Box.glb\" tag:props", vec!["Cargo"]),
        ("uses:prefabs/hall", vec!["Room"]),
        ("Crate uses:crate", vec![]),
    ] {
        let mut tree = tree_of(&document);
        tree.filter = filter.into();
        tree.forget();
        learn(&mut tree, &document, Some(0), &[]);
        assert_eq!(names(&tree), wanted, "{filter}");
    }
}

#[test]
fn an_entity_shows_what_it_is() {
    let document = document(
        "scene 3d\nentity Yard {\n    entity Wall {\n        PrototypeBlock3D block {},\n    },\n}\n\
        entity Lantern {\n    PrototypeBlock3D case {},\n    OmniLight3D light {},\n}\n\
        entity Spot {\n}\nentity Coin: prefabs.coin {\n}\n",
    );
    let tree = tree_of(&document);
    let signs: Vec<_> = (0..tree.lines.count()).map(|at| tree.lines.line(at)).map(|line| (line.name, line.sign)).collect();
    let wanted = [("Yard", Icon::GROUP), ("Wall", Icon::BLOCK), ("Lantern", Icon::LIGHT), ("Spot", Icon::ENTITY), ("Coin", Icon::PREFAB)];
    let wanted = wanted.map(|(name, icon)| (name.to_owned(), Some(LineSign::Icon(icon, Ink::Tone(Tone::Neutral)))));
    assert_eq!(signs, wanted);
}

#[test]
fn many_numbered_siblings_are_one_line_until_it_is_opened() {
    let mut source = "scene 3d\nentity Hill {\n}\n".to_owned();
    (0..5).for_each(|at| source.push_str(&format!("entity Post_{at} {{\n}}\n")));
    let document = document(&source);
    let mut tree = tree_of(&document);
    assert_eq!(names(&tree), ["Hill", "Post"]);
    assert_eq!(tree.lines.line(1).note, "5");
    assert_eq!(tree.parent_for(Some(1)), Ok(None), "an asset lands beside them");

    // The closed one says that something in it is chosen.
    learn(&mut tree, &document, Some(3), &[]);
    assert_eq!(tree.lines.line(1).tone, Some(Tone::Accent));

    tree.switch(1);
    learn(&mut tree, &document, Some(3), &[]);
    assert_eq!(names(&tree), ["Hill", "Post", "-Post_0", "-Post_1", "-Post_2", "-Post_3", "-Post_4"]);
    assert_eq!(tree.lines.line(1).tone, None);
    assert!(tree.lines.line(4).is_selected);
    assert_eq!(tree.lines.parent(4), Some(1), "the left arrow key leads to the head of them");
}

#[test]
fn what_is_dragged_goes_before_behind_or_into_a_line() {
    let document = document(YARD);
    let tree = tree_of(&document);
    assert_eq!(names(&tree), ["Yard", "-Wall", "-Gate", "Lamp"]);
    let lamp = 3;
    let goes = |from: usize, over: Option<(usize, f32)>| {
        let lands = tree.lands_over(from, over)?;
        let (parent, before) = tree.place_of(lands)?;
        Some((lands, parent, before))
    };
    assert_eq!(goes(lamp, Some((1, 0.5))), Some((Landing::Line(1), Some(1), None)));
    assert_eq!(goes(lamp, Some((2, 0.1))), Some((Landing::Before(2), Some(0), Some(2))));
    assert_eq!(goes(lamp, Some((1, 0.9))), Some((Landing::After(1), Some(0), Some(2))));
    assert_eq!(goes(lamp, Some((2, 0.9))), Some((Landing::After(2), Some(0), None)), "behind the last one");
    assert_eq!(goes(lamp, Some((0, 0.9))), Some((Landing::Before(1), Some(0), Some(1))), "before the first one in it");
    assert_eq!(goes(2, None), Some((Landing::All, None, None)), "out of everything");
    for line in 0..3 {
        assert_eq!(tree.lands_over(0, Some((line, 0.5))), None, "not into itself");
    }
}

#[test]
fn a_line_is_brought_into_view_wherever_it_is_hidden() {
    let document = document(YARD);
    let mut tree = tree_of(&document);
    tree.switch(0);
    learn(&mut tree, &document, Some(0), &[]);
    assert_eq!(names(&tree), ["Yard", "Lamp"]);
    tree.filter = "lamp".into();
    tree.reveal(&document, 2);
    learn(&mut tree, &document, Some(2), &[]);
    assert_eq!(names(&tree), ["Yard", "-Wall", "-Gate", "Lamp"]);
    assert_eq!(tree.at, Some(At::Entity(2)));
}

#[test]
fn nothing_is_listed_again_while_nothing_changes() {
    let document = document(YARD);
    let mut tree = tree_of(&document);
    let pictures: Rc<[Option<Rc<Path>>]> = Rc::from([]);
    let now = |selected, also| Now { doc: Some(&document), pictures: &pictures, selected, also, running: false, isolated_out: None, sets: &[] };
    tree.learn(&now(Some(1), &[]));
    let rows = Rc::clone(&tree.rows);
    assert!(!tree.is_behind(&now(Some(1), &[])));
    assert!(tree.is_behind(&now(Some(1), &[2])), "one more is chosen");
    tree.learn(&now(Some(1), &[2]));
    assert!(Rc::ptr_eq(&rows, &tree.rows), "only who is chosen is new");
    assert!(!tree.is_behind(&now(Some(1), &[2])));
}

#[test]
fn the_isolated_tree_dims_hidden_entities_and_their_eye_exits_isolation() {
    let document = document(YARD);
    let mut tree = tree_of(&document);
    let pictures = Rc::from([]);
    let hidden = Rc::new(HashSet::from([3]));
    let now = Now { doc: Some(&document), pictures: &pictures, selected: Some(0), also: &[], running: false, isolated_out: Some(&hidden), sets: &[] };
    assert!(tree.is_behind(&now));
    tree.learn(&now);
    let lamp = tree.lines.line(3);
    assert!(matches!(lamp.strength, LineInk::Off));
    assert_eq!(lamp.tools[0].icon, Some(Icon::EYE_OFF));
    let mut ctx = EventCtx::new(horizon_core::Rect::ZERO, horizon_core::Rect::ZERO, true, true, false, true, horizon_graphics::Font::ui());
    tree.heard(TREE, Said::Tool(3, 0), &mut ctx);
    assert_eq!(tree.take_wishes(), [Wish::ExitIsolate]);
}

#[test]
fn selection_sets_show_their_names_and_counts_and_can_be_recalled() {
    let document = document(YARD);
    let mut tree = tree_of(&document);
    let pictures = Rc::from([]);
    let sets = [SelectionSet { name: "Fixtures".into(), paths: vec![vec!["Lamp".into()], vec!["Yard".into(), "Gate".into()]] }];
    tree.learn(&Now { doc: Some(&document), pictures: &pictures, selected: Some(0), also: &[], running: false, isolated_out: None, sets: &sets });
    let row = SetLines(tree.sets.clone()).line(0);
    assert_eq!((row.name.as_str(), row.note.as_str()), ("Fixtures", "2"));
    let mut ctx = EventCtx::new(horizon_core::Rect::ZERO, horizon_core::Rect::ZERO, true, true, false, true, horizon_graphics::Font::ui());
    tree.heard(SET_ROWS, Said::Took(0, Taken::Pressed), &mut ctx);
    assert_eq!(tree.take_wishes(), [Wish::RecallSet(0)]);
}
