//! What can be added to a scene, in groups: as the list with a search behind the button in the scene tree, and as the menus of a right
//! click. Both are made of the same entries, so that nothing is in only one of them.

use horizon_ui::ContextMenuEntry;

use super::viewport3d::Arrange;
use super::{EngineWorkspaceView, Hit, heading};

/// The components of a 3D scene by what they are for. One that isn't here is in the last group.
const GROUPS: [(&str, &[&str]); 9] = [
    ("Models", &["PrototypeBlock3D", "Mesh3D", "Material3D", "ParticleEmitter3D", "Breakable3D"]),
    ("Lights", &["OmniLight3D", "SpotLight3D", "DirectionalLight3D", "LightProbeVolume3D", "ReflectionProbe3D"]),
    ("Terrain and Plants", &["Terrain3D", "TerrainLayer3D", "TerrainHole3D", "PlantField3D", "PlantKind3D", "GroundCover3D", "TreeStand3D", "Landscape3D", "Scatter3D", "Streaming3D"]),
    ("Paths and Water", &["Path3D", "River3D", "Water3D", "Road3D", "PathMesh3D"]),
    ("Environment Settings", &["Environment3D", "EnvironmentVolume3D"]),
    ("Physics", &["Collider3D", "RigidBody3D", "Area3D", "Joint3D", "Ray3D", "Ragdoll3D"]),
    (
        "Characters",
        &["CharacterBody3D", "Animator3D", "SoftMotion3D", "Locomotion3D", "FootPlacement3D", "Footsteps3D", "Hair3D", "Garment3D", "Outfit3D", "BoneAttachment3D", "NavMeshAgent3D", "NavMesh3D"],
    ),
    ("Camera", &["Camera3D", "SpringArm3D"]),
    ("Audio", &["AudioSource3D", "AudioArea3D", "AudioListener3D", "FootstepSound3D"]),
];
const OTHERS: &str = "Other Components";
/// What stands above components that aren't in groups.
const FLAT: &str = "With Component";

/// The entry of a menu that makes something has its kind behind this.
pub(super) const CREATE: &str = "create:";
pub(super) const SEARCH: &str = "create-search";

impl EngineWorkspaceView {
    /// The components as entries below their headings.
    fn component_menu(&self) -> Vec<(String, Hit)> {
        let kinds: Vec<_> = self.component_kinds().into_iter().filter(|kind| kind != super::ways::TUBE).collect();
        let entry = |kind: &String| (kind.clone(), Hit::Create(Some(kind.clone())));
        if !self.is_3d() {
            return std::iter::once(heading(FLAT)).chain(kinds.iter().map(entry)).collect();
        }
        let mut all = Vec::new();
        for (name, own) in GROUPS {
            let there: Vec<_> = own.iter().filter_map(|kind| kinds.iter().find(|known| known == kind)).collect();
            if !there.is_empty() {
                all.push(heading(name));
                all.extend(there.into_iter().map(entry));
            }
        }
        let rest: Vec<_> = kinds.iter().filter(|kind| GROUPS.iter().all(|(_, own)| !own.contains(&kind.as_str()))).collect();
        if !rest.is_empty() {
            all.push(heading(OTHERS));
            all.extend(rest.into_iter().map(entry));
        }
        all
    }

    #[cfg(test)]
    pub(crate) fn creatable_components(&self) -> impl Iterator<Item = String> {
        self.component_menu().into_iter().filter_map(|(_, hit)| match hit {
            Hit::Create(kind) => kind,
            _ => None,
        })
    }

    /// Everything that can be added, with a heading above each group.
    pub(super) fn all_to_add(&self) -> impl Iterator<Item = (String, Hit)> {
        std::iter::once(("Empty Entity".to_owned(), Hit::Create(None))).chain(self.block_menu()).chain(self.component_menu())
    }

    /// The same as a menu with a menu for each group, those of the components together in one.
    fn create_menu(&self) -> ContextMenuEntry {
        self.woman_installed_for_menu.set(None);
        let entry = |(name, hit): (String, Hit)| match hit {
            Hit::Create(None) => ContextMenuEntry::new("empty", name),
            Hit::Create(Some(kind)) => ContextMenuEntry::new(format!("{CREATE}{kind}"), name),
            _ => ContextMenuEntry::new("", name).with_enabled(false),
        };
        let grouped = |entries: Vec<(String, Hit)>| {
            let mut menu: Vec<ContextMenuEntry> = Vec::new();
            let mut open: Option<(String, Vec<ContextMenuEntry>)> = None;
            for one in entries {
                if one.1 == Hit::Note {
                    menu.extend(open.replace((one.0, vec![])).map(|(name, inside)| ContextMenuEntry::menu(name, inside)));
                } else if let Some((_, inside)) = &mut open {
                    inside.push(entry(one));
                } else {
                    menu.push(entry(one));
                }
            }
            menu.extend(open.map(|(name, inside)| ContextMenuEntry::menu(name, inside)));
            menu
        };
        let mut menu = vec![entry(("Empty Entity".to_owned(), Hit::Create(None)))];
        menu.extend(grouped(self.block_menu()));
        if self.is_3d() {
            menu.push(ContextMenuEntry::menu("Components", grouped(self.component_menu())).with_separator_before(true));
        } else {
            menu.extend(grouped(self.component_menu()));
        }
        menu.push(ContextMenuEntry::new(SEARCH, "Search\u{2026}").with_icon("search").with_separator_before(true));
        ContextMenuEntry::menu(if self.is_3d() { "Create 3D" } else { "Create 2D" }, menu).with_icon("add")
    }

    /// The menu of an entity, or of the empty scene without one: first what is done with it, then what can be added.
    pub(super) fn entity_menu(&self, id: Option<usize>) -> Vec<ContextMenuEntry> {
        let Some(document) = &self.document else { return vec![] };
        let is_there = id.is_some();
        let is_copy = id.is_some_and(|id| document.entities[id].base.is_some());
        let key = |keys: &str| if cfg!(target_os = "macos") { keys.replace("Ctrl", "Cmd") } else { keys.to_owned() };
        let one = |id: &str, name: &str| ContextMenuEntry::new(id, name).with_enabled(is_there);
        let mut menu = Vec::new();
        // What one opens the menu of a marker for comes first.
        if is_there && self.place_to_play().is_some() {
            menu.push(ContextMenuEntry::new("play-from", "Play from Here").with_icon("play").with_shortcut(key("Ctrl+F5")));
        }
        let begins = !menu.is_empty();
        menu.extend([
            one("cut", "Cut").with_shortcut(key("Ctrl+X")).with_separator_before(begins),
            one("copy", "Copy").with_icon("copy").with_shortcut(key("Ctrl+C")),
            ContextMenuEntry::new("paste", "Paste").with_shortcut(key("Ctrl+V")),
            one("duplicate", "Duplicate").with_shortcut(key("Ctrl+D")),
            one("rename", "Rename").with_shortcut("F2"),
            one("delete", "Delete").with_danger(true),
            self.create_menu().with_separator_before(true),
        ]);
        if self.is_3d() {
            menu.push(ContextMenuEntry::new("place-marker", "Place Markers").with_icon("location").with_shortcut("M"));
            menu.push(ContextMenuEntry::new("scatter", "Scatter\u{2026}"));
            let can_break = id.is_some_and(|id| super::breaking::has_solid(document, id));
            menu.push(ContextMenuEntry::new("break", "Break\u{2026}").with_enabled(can_break));
            menu.push(ContextMenuEntry::new("cut-region", "Cut Region\u{2026}").with_enabled(can_break));
            menu.push(ContextMenuEntry::new("ruin", "Ruin\u{2026}").with_enabled(can_break));
            if id.is_some_and(|id| ["PrototypeBlock3D", "FloorPlan3D", "BlockMesh3D"].iter().any(|kind| document.entities[id].component(kind).is_some())) {
                menu.push(ContextMenuEntry::new("edit-shape", "Edit Shape"));
                if id.is_some_and(|id| document.art_replacement(id).is_some()) {
                    menu.push(ContextMenuEntry::new("restore-blocks", "Restore Blocks"));
                } else {
                    menu.push(ContextMenuEntry::new("replace-art", "Replace with Art…"));
                }
            }
            let is_group = id.is_some_and(|id| document.is_group(id));
            let isolated = self.view3d.borrow().as_ref().is_some_and(|view| view.scene.isolation_counts().is_some());
            let arrange = vec![
                one("set-down", "Snap to Ground").with_shortcut("End"),
                one("replace", "Replace\u{2026}"),
                one("drop", "Drop"),
                one("isolate", if isolated { "Exit Isolate" } else { "Isolate" }).with_shortcut("Shift+H"),
                one("save-selection", "Save Selection\u{2026}"),
                one("array", "Array\u{2026}"),
                one("mirror-0", "Mirror Horizontally").with_separator_before(true),
                one("mirror-1", "Mirror Vertically"),
                one("mirror-2", "Mirror in Depth"),
                one("group", "Group").with_separator_before(true),
                ContextMenuEntry::new("ungroup", "Ungroup").with_enabled(is_group),
                one("to-view", "Align with View").with_separator_before(true),
                one("from-view", "Align View to Selection"),
            ];
            menu.push(ContextMenuEntry::menu("Arrange", arrange).with_enabled(is_there));
        }
        let of_copy = |id: &str, name: &str| ContextMenuEntry::new(id, name).with_enabled(is_copy);
        let prefab = vec![
            ContextMenuEntry::new("instantiate", "Instantiate Prefab\u{2026}"),
            one("save-prefab", "Save as Prefab"),
            of_copy("open", "Open Prefab").with_separator_before(true),
            of_copy("apply", "Apply Overrides"),
            of_copy("revert", "Revert Overrides"),
            of_copy("unpack", "Unpack Prefab"),
        ];
        menu.push(ContextMenuEntry::menu("Prefab", prefab));
        menu
    }

    /// Does what an entry of the menu "Arrange" says. `false` for any other.
    pub(super) fn arrange_action(&mut self, id: &str) -> bool {
        if id == "building-kit" { self.begin_kit(); return true; }
        if id == "replace-art" { self.begin_art(); return true; }
        if id == "restore-blocks" { self.restore_art(); return true; }
        if id == "edit-shape" {
            self.edit_shape();
            return true;
        }
        let entry = match id {
            "group" => Arrange::Group,
            "ungroup" => Arrange::Ungroup,
            "to-view" => Arrange::ToView,
            "from-view" => Arrange::FromView,
            "set-down" => Arrange::SetDown,
            "replace" => Arrange::Replace,
            "drop" => Arrange::Drop,
            "isolate" => Arrange::Isolate,
            "save-selection" => Arrange::SaveSelection,
            "array" => Arrange::Array,
            "scatter" => Arrange::Scatter,
            "break" => Arrange::Break,
            "cut-region" => Arrange::CutRegion,
            "ruin" => Arrange::Ruin,
            "mirror-0" => Arrange::Mirror(0),
            "mirror-1" => Arrange::Mirror(1),
            "mirror-2" => Arrange::Mirror(2),
            _ => return false,
        };
        self.arrange(entry);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::character::woman;
    use super::super::script_saved_tests::Shown;
    use super::super::Popup;
    use super::*;

    fn ids(menu: &[ContextMenuEntry]) -> Vec<String> {
        menu.iter().flat_map(|entry| if entry.entries.is_empty() { vec![entry.id.clone()] } else { ids(&entry.entries) }).collect()
    }

    #[test]
    fn the_menu_begins_with_commands_and_is_short() {
        let shown = Shown::new("scene 3d\nentity Thing {\n    position: (0, 0, 0),\n}\n");
        let menu = shown.view().entity_menu(Some(0));
        let names: Vec<_> = menu.iter().map(|entry| entry.label.as_str()).collect();
        assert_eq!(names, ["Cut", "Copy", "Paste", "Duplicate", "Rename", "Delete", "Create 3D", "Place Markers", "Scatter\u{2026}", "Break\u{2026}", "Cut Region\u{2026}", "Ruin\u{2026}", "Arrange", "Prefab"]);
        let longest = |menu: &[ContextMenuEntry]| menu.iter().map(|entry| entry.entries.len()).max().unwrap_or(0);
        let create = &menu[6].entries;
        assert!(create.len() <= 14 && longest(create) <= 16, "{} entries, up to {} in one of them", create.len(), longest(create));
        assert_eq!(create.last().map(|entry| entry.id.as_str()), Some(SEARCH));
        let arrange = ids(&menu.iter().find(|entry| entry.label == "Arrange").unwrap().entries);
        for command in ["replace", "drop", "isolate", "save-selection"] {
            assert!(arrange.iter().any(|id| id == command), "{command}");
        }
        assert!(shown.view().entity_menu(None).iter().find(|entry| entry.id == "paste").is_some_and(|entry| entry.enabled));
    }

    #[test]
    fn the_add_component_menu_offers_regional_cuts_in_a_3d_scene() {
        let mut shown = Shown::new("scene 3d\nentity Wall { PrototypeBlock3D block { size: (3, 2, 0.3) } }\n");
        let menu = shown.view().options(&Popup::Components);
        assert!(menu.iter().any(|(name, hit)| name == "Cut3D" && matches!(hit, Hit::Component(kind) if kind == "Cut3D")));
        shown.view_mut().add_component("Cut3D");
        assert!(shown.source().contains("Cut3D "));
    }

    /// What the list with the search has is in the menus as well, each only once.
    #[test]
    fn both_menus_have_the_same_entries() {
        for scene in ["scene 3d\nentity A {}\n", "scene 2d\nentity A {}\n"] {
            let shown = Shown::new(scene);
            let list = shown.view().options(&Popup::Create).into_iter().filter_map(|(_, hit)| match hit {
                Hit::Create(None) => Some("empty".to_owned()),
                Hit::Create(Some(kind)) => Some(format!("{CREATE}{kind}")),
                _ => None,
            });
            let mut list: Vec<_> = list.collect();
            let mut menu = ids(std::slice::from_ref(&shown.view().create_menu()));
            menu.retain(|id| id != SEARCH);
            list.sort();
            menu.sort();
            assert_eq!(list, menu);
        }
    }

    #[test]
    fn an_entry_of_a_menu_makes_what_it_says() {
        let mut shown = Shown::new("scene 3d\n\nentity Thing {\n    position: (0, 0, 0),\n}\n");
        shown.view_mut().select(None);
        for (id, has) in [("create:OmniLight3D", "OmniLight3D"), ("create:Block: Wedge", "shape: wedge"), ("empty", "entity Entity")] {
            shown.view_mut().context.set(None);
            assert!(shown.view_mut().context_action(id), "{id}");
            assert!(shown.source().contains(has), "{id}: {}", shown.source());
        }
        assert!(shown.view_mut().context_action(SEARCH));
        assert!(matches!(shown.view().popup, Some(Popup::Create)));
    }

    /// Everything that Add and the menu of an entity say.
    fn labels(menu: &[ContextMenuEntry]) -> Vec<String> {
        menu.iter().flat_map(|entry| std::iter::once(entry.label.clone()).chain(labels(&entry.entries))).collect()
    }

    #[test]
    fn without_the_module_add_offers_the_player_alone() {
        let mut shown = Shown::new("scene 3d\nentity Existing {}\n");
        let temp = tempfile::tempdir().unwrap();
        let view = shown.view_mut();
        view.woman_module = Some(temp.path().join("missing"));
        view.toggle_create();
        let list: Vec<_> = view.options(&Popup::Create).into_iter().map(|(name, _)| name).collect();
        assert_eq!(list[..3], ["Empty Entity", "Player with Own Script", "Terrain"]);
        let menu = view.create_menu();
        assert_eq!(menu.entries[1].id, format!("{CREATE}Player with Own Script"));
        for name in list.into_iter().chain(labels(&menu.entries)) {
            assert!(!["Woman", "Player Templates", "Player"].contains(&&*name), "{name}");
        }
    }

    #[test]
    fn with_the_module_add_offers_both_characters() {
        let mut shown = Shown::new("scene 3d\nentity Existing {}\n");
        let temp = tempfile::tempdir().unwrap();
        let module = temp.path().join("module");
        woman::write_test_module(&module);
        let view = shown.view_mut();
        view.woman_module = Some(module);
        view.toggle_create();
        let list: Vec<_> = view.options(&Popup::Create).into_iter().map(|(name, _)| name).collect();
        assert_eq!(list[..5], ["Empty Entity", "Player Templates", "Player", "Woman", "Terrain"]);
        let menu = view.create_menu();
        assert_eq!((menu.entries[1].label.as_str(), labels(&menu.entries[1].entries)), ("Player Templates", vec!["Player".into(), "Woman".into()]));

        view.choose_character();
        assert!(matches!(view.popup, Some(Popup::Characters)));
        assert_eq!(view.menu_at.get(), Some(0));
        assert!(horizon_ui::Widget::wants_drawing(view), "the list comes with the next frame");
        // The module can go while the list is open.
        view.woman_module = Some(temp.path().join("missing"));
        view.create_beside(Some(woman::ENTRY));
        assert!(view.take_character_install_request());
        assert!(!view.take_character_install_request());
        assert_eq!(shown.source(), "scene 3d\nentity Existing {}\n");
    }

    #[test]
    fn installed_woman_adds_a_clothed_player_and_project_local_assets() {
        use horizon::assets3d::clips::ClipList;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let module = temp.path().join("module");
        woman::write_test_module(&module);
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("project.hor"), "project { name: \"Character Test\", namespace: CharacterTest }\n").unwrap();
        let scene = root.join("Test.scene.hor");
        std::fs::write(&scene, "scene 3d\nentity Existing {}\n").unwrap();

        let mut view = EngineWorkspaceView::new();
        view.set_workspace_data(Some(root.clone()), Some(scene));
        view.woman_module = Some(module);
        view.choose_character();
        let choices = view.options(&Popup::Characters);
        let Hit::Create(Some(variant)) = &choices[1].1 else { panic!("Woman entry"); };
        view.create_beside(Some(variant));
        assert!(!view.take_character_install_request());
        let selected = view.selected().expect("select the new player");
        let document = view.document.as_ref().unwrap();
        assert_ne!(document.entities[selected].name, "Existing");
        assert!(document.source.contains(": prefabs.player {"), "{}", document.source);

        let prefab = std::fs::read_to_string(root.join("prefabs/player.prefab.hor")).unwrap();
        for entry in ["entity Woman", "PlayerController", "Hair3D hair", "Garment3D one_piece", "Material3D skin"] {
            assert!(prefab.contains(entry), "{entry} in {prefab}");
        }
        let copied = root.join("characters/woman");
        let clips = ClipList::read(&std::fs::read_to_string(copied.join("models/body.clips.hor")).unwrap()).unwrap();
        for name in ["idle", "walk", "run", "jump", "up_from_back"] {
            assert!(clips.clips.iter().any(|clip| clip.name == name && root.join(&clip.file).is_file()), "{name}");
        }
        let outfit = std::fs::read_to_string(copied.join("clothes/one_piece.garment.hor")).unwrap();
        assert!(outfit.contains("characters/woman/models/one_piece.glb"));
        assert!(outfit.contains("characters/woman/materials/one_piece.material.hor"));
        for path in ["models/body.glb", "models/bob.groom", "models/one_piece.glb", "textures/one_piece_knit.png",
            "models/body.credits.json", "models/body.license.txt", "licenses/Sources.md", "licenses/Rocketbox-MIT.txt"]
        {
            assert!(copied.join(path).is_file(), "{path}");
        }
        assert!(root.join("scripts/PlayerController.hor").is_file());
    }

    #[test]
    fn the_character_picker_works_without_a_3d_scene() {
        for had_scene in [false, true] {
            for (choice, installed) in [(None, false), (Some(0), true), (Some(1), true)] {
                let temp = tempfile::tempdir().unwrap();
                let module = temp.path().join("module");
                if installed {
                    woman::write_test_module(&module);
                }
                let root = temp.path().join("project");
                std::fs::create_dir(&root).unwrap();
                std::fs::write(root.join("project.hor"), "project { name: \"Choice Test\", namespace: ChoiceTest }\n").unwrap();
                let scene = root.join("Old.scene.hor");
                if had_scene {
                    std::fs::write(&scene, "scene 2d\nentity Existing {}\n").unwrap();
                }

                let mut view = EngineWorkspaceView::new();
                view.set_workspace_data(Some(root.clone()), had_scene.then_some(scene));
                view.woman_module = Some(module);
                let before = view.document.as_ref().map(|doc| doc.source.clone());
                view.choose_character();
                if let Some(choice) = choice {
                    assert_eq!(view.document.as_ref().map(|doc| &doc.source), before.as_ref());
                    let choices = view.options(&Popup::Characters);
                    let Hit::Create(Some(entry)) = &choices[choice].1 else { panic!("character entry"); };
                    view.create_beside(Some(entry));
                } else {
                    assert!(view.popup.is_none(), "there is nothing to choose from");
                }
                assert!(!view.take_character_install_request());
                assert!(view.is_3d());
                assert!(view.document.as_ref().unwrap().source.contains(": prefabs.player {"));
            }
        }
    }

    #[test]
    fn successive_2d_creations_are_siblings() {
        let mut shown = Shown::new("scene 2d\n");
        for kind in ["Camera2D", "Sprite2D", "Camera2D"] {
            assert!(shown.view_mut().context_action(&format!("{CREATE}{kind}")));
        }
        let view = shown.view();
        let document = view.document.as_ref().unwrap();
        assert_eq!(document.entities.len(), 3);
        assert!(document.entities.iter().all(|entity| entity.parent.is_none()), "{}", document.source);
        assert_eq!(view.selected(), Some(2));
    }

    #[test]
    fn kit_opens_placement_in_3d_without_changing_the_scene() {
        use super::super::viewport3d::{KIT_ENTRY, Offers};

        let entry = format!("{CREATE}{KIT_ENTRY}");
        let has_kit = |shown: &Shown| ids(&shown.view().entity_menu(None)).contains(&entry);
        let flat = Shown::new("scene 2d\nentity Existing {}\n");
        assert!(!has_kit(&flat));

        let source = "scene 3d\nentity Existing {}\n";
        let mut shown = Shown::new(source);
        shown.look();
        assert!(has_kit(&shown));
        assert!(shown.view_mut().context_action(&entry));
        assert!(matches!(shown.view().popup, Some(Popup::Scatter(Offers::Kit, _))));
        assert_eq!(shown.source(), source);
    }

    #[test]
    fn every_create_entry_selects_what_it_adds() {
        for source in ["scene 3d\nentity Existing {}\n", "scene 2d\nentity Existing {}\n"] {
            let first = Shown::new(source);
            let entries: Vec<_> = first.view().all_to_add().filter_map(|(label, hit)| match hit {
                Hit::Create(None) => Some((label, "empty".to_owned())),
                Hit::Create(Some(kind)) if kind != woman::ENTRY && kind != super::super::viewport3d::KIT_ENTRY => Some((label, format!("{CREATE}{kind}"))),
                _ => None,
            }).collect();
            for (label, id) in entries {
                let folder = tempfile::tempdir().unwrap();
                let root = folder.path();
                std::fs::write(root.join("project.hor"), "project { name: \"Create Test\", namespace: CreateTest }\n").unwrap();
                let path = root.join("Test.scene.hor");
                std::fs::write(&path, source).unwrap();
                let mut view = EngineWorkspaceView::new();
                view.set_workspace_data(Some(root.to_path_buf()), Some(path));
                view.select(Some(0));
                view.context.set(Some(0));
                assert!(view.context_action(&id), "{label}");
                let selected = view.selected().unwrap_or_else(|| panic!("{label} did not select the created entity"));
                let document = view.document.as_ref().unwrap();
                assert_ne!(document.entities[selected].name, "Existing", "{label}: {}", document.source);
            }
        }
    }
}
