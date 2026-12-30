use super::*;
use hidl_compiler::gameplay::schema::{self, D2, D3, Member};

/// The tables that the checker and the completions use are the measure: nothing in them is missing here.
#[test]
fn every_name_of_the_engine_and_the_library_can_be_looked_up() {
    let all = Reference::get();
    let mut missing = Vec::new();
    let mut look = |name: String, is_3d: bool, doc: &str| {
        let world = if is_3d { "3D" } else { "2D" };
        // Two things can have one name, such as the tags of a project and those of an entity.
        let mut there = all.entries.iter().filter(|entry| entry.name == name && (entry.worlds.is_empty() || entry.worlds.contains(&world)));
        if !there.any(|entry| doc.is_empty() || entry.says.contains(doc.lines().next().unwrap_or_default().trim())) {
            missing.push(format!("{world} {name}"));
        }
    };
    fn of(owner: &str, members: &[Member], is_3d: bool, look: &mut dyn FnMut(String, bool, &str)) {
        for member in members {
            look(format!("{owner}.{}", member.name), is_3d, member.doc);
            of(&format!("{owner}.{}", member.name), member.members, is_3d, look);
        }
    }
    for (is_3d, engine) in [(false, &D2), (true, &D3)] {
        for component in engine.usable() {
            look(component.name.to_owned(), is_3d, component.doc);
            of(component.name, component.members, is_3d, &mut look);
        }
        for root in engine.roots {
            look(root.name.to_owned(), is_3d, root.doc);
            let is_component = engine.components.iter().any(|component| std::ptr::eq(component.members, root.members));
            if !is_component {
                of(root.name, root.members, is_3d, &mut look);
            }
        }
        for key in schema::settings(is_3d).iter().chain(schema::entity_keys(is_3d).concat().iter()) {
            look(key.name.to_owned(), is_3d, key.doc);
        }
        for (action, _) in schema::actions(is_3d) {
            look(format!("actions.{action}"), is_3d, "");
        }
    }
    for function in hidl_std::catalog() {
        let short = function.name.strip_prefix("core.").unwrap_or(function.name);
        if all.find(short, false).is_none() {
            missing.push(function.name.to_owned());
        }
    }
    for made in &hidl_compiler::library::MADE {
        for part in made.parts {
            if all.find(&format!("{}.{}", made.name, part.name), false).is_none() {
                missing.push(format!("{}.{}", made.name, part.name));
            }
        }
    }
    assert!(missing.is_empty(), "{} aren't there: {:#?}", missing.len(), &missing[..missing.len().min(30)]);
}

#[test]
fn a_components_list_has_the_fields_of_its_items() {
    let mut reference = Reference::default();
    reference.read(0, ENGINE, "# Reference
## 2D: names in a script
### `Stripe`
| | Type | |
| --- | --- | --- |
| `width` | float | How wide a stripe is. |
## 3D: names in a script
### `Stripe`
| | Type | |
| --- | --- | --- |
| `width` | float | How wide a stripe is. |
## 3D: components
### `Panel`
| | Type | |
| --- | --- | --- |
| `stripes` | list<Stripe> | The patterns on the panel. |
");
    let stripes = &reference.entries[reference.find("Panel.stripes", true).unwrap()];
    let parts: Vec<_> = reference.parts_of(stripes).map(|(_, part)| part).collect();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].name, "Panel.stripes.width");
    assert_eq!(parts[0].says, "How wide a stripe is.");
    assert_eq!(parts[0].worlds, ["3D"]);
    assert_eq!(parts[0].place(), "3D, components");
}

#[test]
fn a_name_says_what_it_is_where_it_is_and_how_it_is_used() {
    let all = Reference::get();
    let query = &all.entries[all.find("world.query", true).expect("world.query")];
    assert!(query.declared.starts_with("query(") && query.declared.contains("list<"), "{query:?}");
    assert_eq!(query.place(), "2D and 3D, names in a script");
    assert_eq!(query.owner.as_deref(), Some("world"));
    let example = all.example_of(query).expect("the guide uses it");
    assert!(example.iter().any(|line| line.contains("world.query(")), "{example:?}");

    let math = &all.entries[all.find("math", false).expect("a part of the library")];
    let parts: Vec<_> = all.parts_of(math).map(|(_, part)| part.name.as_str()).collect();
    assert!(parts.contains(&"math.pow") && parts.contains(&"math.hypot") && !parts.contains(&"math"), "{parts:?}");
    let pow = &all.entries[all.find("math.pow", false).expect("a function")];
    assert_eq!((&*pow.declared, &*pow.place()), ("math.pow(x: float, y: float): float", "library"));
    assert!(all.find("text.trim", false).is_some(), "the short name of core.text.trim");
    assert!(all.find("on fixed_tick", false).is_some() && all.find("on change", false).is_some());
    assert!(all.find("hex.version", false).is_some() && all.find("hex.Position", false).is_some());
    // Its fields stand in the section of another group.
    let thighs = &all.entries[all.find("SoftMotion3D.thighs.stiffness", true).expect("a field of a group")];
    assert_eq!(thighs.owner.as_deref(), Some("SoftMotion3D.thighs"));
    // What a document needn't say.
    let gravity = &all.entries[all.find("gravity", false).expect("a setting of a scene")];
    assert!(gravity.usual.contains("-980") && gravity.place().contains("2D, the settings of a scene"), "{gravity:?}");
}

#[test]
fn examples_are_whole_and_begin_at_the_left() {
    let all = Reference::get();
    let mut with_one = 0;
    for entry in &all.entries {
        let Some(example) = all.example_of(entry) else { continue };
        with_one += 1;
        let depth: i32 = example.iter().map(|line| depth_of(line)).sum();
        assert!(example.len() == 1 || depth == 0, "{} has {example:#?}", entry.name);
        assert!(example.len() <= *EXAMPLE.end() && !example[0].starts_with(' '), "{} has {example:#?}", entry.name);
    }
    assert!(with_one > 100, "only {with_one} have an example");
}

#[test]
fn a_search_finds_names_before_texts_and_texts_before_chapters() {
    let all = Reference::get();
    let hits = all.search("tag");
    let names: Vec<_> = hits.names.iter().map(|at| all.entries[*at].name.as_str()).collect();
    assert!(names.contains(&"tags") && names.contains(&"me.tags"), "{names:?}");
    assert!(hits.in_text.iter().any(|at| all.entries[*at].name == "world.query"), "its text says tag");
    assert!(!hits.sections.is_empty(), "and the guide does too");
    assert_eq!(all.search("math.pow").names.first().map(|at| all.entries[*at].name.as_str()), Some("math.pow"));
    assert_eq!(all.search("Sprite2D").names.first().map(|at| all.entries[*at].name.as_str()), Some("Sprite2D"));
    assert_eq!(all.search("  "), Hits::default());
    assert_eq!(all.search("qqqq"), Hits::default());
}

/// `at` is the word that has the cursor in it.
#[track_caller]
fn found(text: &str, word: &str) -> Option<String> {
    let all = Reference::get();
    let at = text.find(word).expect("the word");
    let line = text[..at].matches('\n').count();
    let column = text[..at].rsplit('\n').next().unwrap_or_default().chars().count() + 1;
    all.at(text, line, column).map(|found| match found {
        Found::Entry(at) => all.entries[at].name.clone(),
        Found::Word(word) => format!("the word {word}"),
    })
}

#[test]
fn the_name_at_the_cursor_is_found_in_scripts_and_in_scenes() {
    let script = "behaviour Door {\n    on fixed_tick(dt) {\n        let left = world.query(pickup).length;\n        let far = math.hypot(1.0, 2.0);\n        this.position = vec2(0.0, 1.0);\n        println(\"h\u{e4}\"); let q = qqqq;\n    }\n}\n";
    assert_eq!(found(script, "fixed_tick").as_deref(), Some("on fixed_tick"));
    assert_eq!(found(script, "query").as_deref(), Some("world.query"));
    assert_eq!(found(script, "world").as_deref(), Some("world"), "the word under the cursor, not the whole path");
    assert_eq!(found(script, "hypot").as_deref(), Some("math.hypot"));
    assert_eq!(found(script, "position").as_deref(), Some("me.position"));
    assert_eq!(found(script, "vec2").as_deref(), Some("vec2"));
    assert_eq!(found(script, "qqqq"), None);
    assert_eq!(found(script, "Door"), None);
    let scene = "scene 2d\n\nentity Door {\n    position: (0, 0),\n    Sprite2D look {\n        asset: \"door.png\",\n    },\n}\n";
    assert_eq!(found(scene, "asset").as_deref(), Some("Sprite2D.asset"));
    assert_eq!(found(scene, "Sprite2D").as_deref(), Some("Sprite2D"));
    assert_eq!(found(scene, "position").as_deref(), Some("position"), "what an entity has besides its components");
    let layout = "layout\n\nstack hud {\n    anchor: top,\n    label coins {\n        text_scale: 2,\n        pos: (0, 0),\n    },\n}\n";
    assert_eq!(found(layout, "stack").as_deref(), Some("layout.stack"));
    assert_eq!(found(layout, "anchor").as_deref(), Some("layout.anchor"), "every part has it");
    assert_eq!(found(layout, "text_scale").as_deref(), Some("layout.label.text_scale"));
    let all = Reference::get();
    assert_eq!(all.at("", 0, 0), None);
    assert_eq!(all.at("let", 7, 3), None);
}

#[test]
fn the_signs_of_markdown_go() {
    assert_eq!(plain("A [link](#here) to `code` and **much** of 2 * 3"), "A link to code and much of 2 * 3");
    assert_eq!(plain("`list[0]` and [two](a.md) [three](b.md)"), "list[0] and two three");
    assert_eq!(cells_of("| `a \\| b` | c |"), ["`a | b`", "c"]);
    assert!(cells_of("| --- | --- |").is_empty());
}
