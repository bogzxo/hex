//! What people do with it, installing, updating, changing modules, going back, repairing and uninstalling.
#![cfg(feature = "testing")]

mod common;

use std::fs;

use common::*;

#[test]
fn a_fresh_installation_has_exactly_the_chosen_files_and_starts() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    // The real program. Most tests run its code inside of themselves.
    let said = Said::from(person.setup_command("--modules engine --desktop").output().unwrap()).well();
    assert!(said.out.contains("engine installed"), "{said:?}");
    person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl", "engine"]);
    person.starts("5.0.0");
    let hidl = person.command(person.starter("bin/hidl")).args(["check", "--exit=5"]).output().unwrap();
    assert_eq!((hidl.status.code(), &hidl.stdout[..20]), (Some(5), &b"hidl 5.0.0 check --e"[..]), "a starter hands on arguments and the exit code");
    let entries = person.entries().unwrap();
    assert!(entries.start_menu && entries.desktop && entries.search_path && entries.files && !entries.images && entries.root == person.root && entries.version == "5.0.0");
    assert!(files(&person.root.join("setup/parts")).is_empty(), "downloads are left");
    let again = person.setup("--modules engine").well();
    assert!(again.out.contains("no changes"), "{again:?}");
    // Images only if somebody asks for it, and what was chosen before stays.
    person.setup("--modules engine --images").well();
    let entries = person.entries().unwrap();
    assert!(entries.images && entries.desktop);
}

#[test]
fn everything_comes_from_one_file_without_a_network() {
    let world = World::with(&["5.0.0"]);
    let bundle = world.folder.path().join("HexRS-offline");
    // Behind a program, as it will be published.
    fs::copy(SETUP, &bundle).unwrap();
    let person = Person::with(&world, "HexRS", bundle.display().to_string());
    let signed = hexrs_setup::source::Source::Folder(world.list_file()).list(&person.trust()).unwrap();
    hexrs_setup::source::bundle(&signed, &world.published(), &bundle).unwrap();
    fs::remove_dir_all(world.published()).unwrap();
    person.setup("--everything").well();
    person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
    person.starts("5.0.0");
}

#[test]
fn online_bistro_is_opt_in_and_stays_selected_for_updates() {
    let mut world = World { bistro: true, ..World::new() };
    world.release("5.0.0");
    let server = Server::new(world.published());
    let fresh = Person::with(&world, "HexRS", server.address.clone());
    fresh.setup("").well();
    fresh.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
    let pack = bistro_pack(&world, "5.0.0");
    assert!(server.downloads().iter().all(|(file, _)| file != pack));

    let everything = Person::with(&world, "HexRS", server.address.clone());
    everything.setup("--everything").well();
    let modules = [ALL.as_slice(), &["bistro"]].concat();
    everything.is_exactly(&world, "5.0.0", "5.0.0", &modules);
    assert!(server.downloads().iter().any(|(file, _)| file == pack));
    world.release("5.0.1");
    everything.setup("--update").well();
    everything.starts("5.0.1");
    everything.is_exactly(&world, "5.0.1", "5.0.1", &modules);
    fs::remove_file(everything.current().join("samples/bistro/project.hor")).unwrap();
    everything.setup("--repair").well();
    everything.starts("5.0.1");
    everything.is_exactly(&world, "5.0.1-2", "5.0.1", &modules);
}

#[test]
fn an_offline_install_offers_bistro_afterwards_even_if_the_bundle_is_removed() {
    use hexrs_setup::testing::LIST;

    let mut world = World { bistro: true, ..World::new() };
    let server = Server::new(world.published());
    let base = server.address.strip_suffix("stable.json").unwrap();
    world.release_with("5.0.0", |list| {
        for pack in &mut list.packs {
            pack.address.insert_str(0, base);
        }
    });

    let modules = [ALL.as_slice(), &["bistro"]].concat();
    for remove_bundle in [false, true] {
        let bundle = world.offline();
        let person = Person::with(&world, "HexRS", bundle.display().to_string());
        let before = server.downloads().len();
        person.setup("--everything").well();
        person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
        let status: serde_json::Value = serde_json::from_str(&person.setup("--status").well().out).unwrap();
        assert_eq!(status["modules"][0]["id"], "bistro");
        assert!(status["modules"][0]["load"].as_u64().unwrap() > 0);
        assert_eq!(server.downloads().len(), before);
        if remove_bundle {
            fs::remove_file(&bundle).unwrap();
        }
        let mut command = person.command(SETUP);
        command.args(["--quiet", "--add", "bistro", "--into"]).arg(&person.root);
        person.here(&command, &[(LIST, server.address.clone())]).well();
        person.is_exactly(&world, "5.0.0", "5.0.0", &modules);
        assert_eq!(&server.downloads()[before..], &[(bistro_pack(&world, "5.0.0").to_owned(), None)]);
    }
}

#[test]
fn an_offline_update_waits_if_the_installed_bistro_cannot_be_downloaded() {
    let mut world = World { bistro: true, ..World::new() };
    world.release("5.0.0");
    let person = Person::new(&world);
    person.setup("--everything").well();
    let before = person.state();

    let server = Server::new(world.published());
    let base = server.address.strip_suffix("stable.json").unwrap();
    world.release_with("5.0.1", |list| {
        for pack in &mut list.packs {
            pack.address.insert_str(0, base);
        }
    });
    let bistro = bistro_pack(&world, "5.0.1");
    server.plays(bistro, Trick::Status(503, 100));
    let mut command = person.command(SETUP);
    command.args(["--quiet", "--update", "--into"]).arg(&person.root).arg("--from").arg(world.offline());
    let said = person.here(&command, &[]);
    assert!(said.faults.contains("No connection"), "{said:?}");
    said.badly(22);
    let after = person.state();
    assert_eq!((after.current, after.next, after.wanted), (before.current, None, before.wanted));
    assert!(server.downloads().iter().any(|(file, _)| file == bistro));
    assert!(server.downloads().iter().all(|(file, _)| file == bistro));
    person.starts("5.0.0");
}

fn bistro_pack<'a>(world: &'a World, version: &str) -> &'a str {
    let list = &world.version(version).list;
    let module = list.module("bistro").unwrap();
    let entry = module.files.iter().find(|entry| entry.name.as_str() == "samples/bistro/project.hor").unwrap();
    list.packs.iter().find(|pack| pack.from.is_none() && pack.files.contains(&entry.sha256)).unwrap().address.rsplit('/').next().unwrap()
}

#[test]
fn an_update_waits_beside_the_running_version_and_loads_only_changes() {
    let mut world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--everything").well();
    let first = server.sent.swap(0, std::sync::atomic::Ordering::Relaxed);
    let running = person.stays(person.current().join(format!("hex-ide{EXE}")));
    world.release("5.0.1");
    let check = person.setup("--check").well();
    assert!(check.out.contains("available: 5.0.1"), "{check:?}");
    person.setup("--update").well();
    let second = server.sent.load(std::sync::atomic::Ordering::Relaxed);
    assert!(second * 5 < first, "{second} of {first} bytes were loaded again");
    person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
    person.is_exactly(&world, "5.0.1", "5.0.1", &ALL);
    // While the old one runs nothing takes its place, so that two versions never write the same settings.
    person.starts("5.0.0");
    running.ends();
    person.starts("5.0.1");
    let state = person.state();
    assert_eq!((state.before.unwrap().as_str(), state.next), ("5.0.0", None));
    assert_eq!(person.setup("--check").code, 3, "it is the newest version now");
}

/// The programs of this test know only the first key, as somebody does who has left out the versions in between.
#[test]
fn new_keys_come_with_an_ordinary_update() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    world.changes_its_key();
    world.release("5.0.1");
    world.changes_its_key();
    world.release("5.0.2");
    person.setup("--update").well();
    person.starts("5.0.2");
    // Its list is checked with the new key at every start, and the old version with the old one.
    person.setup("--repair").well();
    person.setup("--add engine").well();
    person.setup("--go-back").well();
    person.starts("5.0.0");
    // Somebody who says nothing about new keys, or has them named by a key that doesn't count, gets nothing.
    let changes = std::mem::take(&mut world.changes);
    world.release("5.0.3");
    assert_eq!(person.setup("--check").code, 20);
    world.changes = changes.split_inclusive("hexrs-keys 2").nth(1).map(|rest| format!("hexrs-keys 1{rest}")).unwrap();
    world.release("5.0.4");
    assert_eq!(person.setup("--check").code, 20);
}

#[test]
fn a_file_that_did_not_change_is_there_only_once() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--everything").well();
    world.release("5.0.1");
    person.setup("--update").well();
    let path = |version: &str| person.root.join("versions").join(version).join("grounds/grass.jpg");
    // A hard link shows what is written through the other name. Nothing of ours ever does that.
    fs::write(path("5.0.0"), "x").unwrap();
    assert_eq!(fs::read(path("5.0.1")).unwrap(), b"x");
}

#[test]
fn only_the_last_two_versions_stay() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    for version in ["5.0.1", "5.0.2", "5.0.3"] {
        world.release(version);
        person.setup("--update").well();
        person.starts(version);
        person.runs_well();
    }
    person.setup("--repair").well();
    world.release("5.0.4");
    person.setup("--update").well();
    let mut there: Vec<_> = fs::read_dir(person.root.join("versions")).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    there.sort();
    assert_eq!(there, ["5.0.2", "5.0.3", "5.0.4"], "the one before, the current one and the next one");
}

#[test]
fn modules_come_and_go_with_what_they_need() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules=hidl").well();
    person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl"]);
    let said = person.setup("--add browser").well();
    assert!(said.out.contains("engine installed") && said.out.contains("browser installed"), "{said:?}");
    person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl", "engine", "browser"]);
    let said = person.setup("--remove hidl").well();
    assert!(said.out.contains("engine removed") && said.out.contains("browser removed"), "{said:?}");
    person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs"]);
    assert!(!person.starter("bin/hidl").exists() && person.starter("bin/hex").exists());
    person.starts("5.0.0");
    person.setup("--remove hexrs").badly(2);
    person.setup("--add nature").badly(2);
}

#[test]
fn an_update_that_waits_gets_the_same_modules() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules browser").well();
    world.release("5.0.1");
    person.setup("--update").well();
    person.setup("--add grounds").well();
    person.setup("--remove browser").well();
    let modules = ["hexrs", "hidl", "engine", "grounds"];
    person.is_exactly(&world, "5.0.0", "5.0.0", &modules);
    person.is_exactly(&world, "5.0.1", "5.0.1", &modules);
    person.starts("5.0.1");
}

#[test]
fn a_file_of_somebody_else_at_the_place_of_a_module_keeps_its_bytes() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    fs::create_dir_all(person.current().join("grounds")).unwrap();
    fs::write(person.current().join("grounds/grass.jpg"), "my own grass").unwrap();
    let said = person.setup("--add grounds").well();
    assert!(said.out.contains("kept-1"), "{said:?}");
    assert_eq!(fs::read(person.current().join("grounds/grass.jpg.kept-1")).unwrap(), b"my own grass");
    person.setup("--remove grounds").well();
    assert_eq!(files(&person.current().join("grounds")), [std::path::PathBuf::from("grass.jpg.kept-1")]);
}

#[test]
fn going_back_takes_the_version_before_and_its_settings_stay() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    person.setup("--go-back").badly(26);
    world.release("5.0.1");
    person.setup("--update").well();
    person.starts("5.0.1");
    person.runs_well();
    fs::write(person.settings().join("settings.hor"), "changed in 5.0.1").unwrap();
    person.setup("--go-back").well();
    person.starts("5.0.0");
    assert_eq!(fs::read_to_string(person.settings().join("settings.hor")).unwrap(), "changed in 5.0.1", "nobody loses a setting by going back");
    assert_eq!(fs::read_to_string(person.settings().join("before-update/5.0.0/settings.hor")).unwrap(), "of the user");
    assert_eq!(person.state().skipped, ["5.0.1"]);
    // Whoever asks for it gets it again, without loading anything.
    fs::rename(world.published(), world.folder.path().join("gone")).unwrap();
    person.setup("--go-back").well();
    person.starts("5.0.1");
}

#[test]
fn a_version_that_ends_at_once_twice_gives_way_to_the_one_before() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    person.starts("5.0.0");
    world.release("5.0.1");
    person.setup("--update").well();
    person.starts("5.0.1");
    fs::write(person.settings().join("settings.hor"), "spoiled by 5.0.1").unwrap();
    person.starts("5.0.1");
    // Commands of HIDL end soon as well, and that says nothing.
    person.start("bin/hidl").well();
    person.starts("5.0.0");
    assert_eq!(fs::read_to_string(person.settings().join("settings.hor")).unwrap(), "of the user");
    assert_eq!(fs::read_to_string(person.settings().join("before-update/5.0.1-did-not-start/settings.hor")).unwrap(), "spoiled by 5.0.1");
    let told = |person: &Person| hexrs_setup::start::returned(&person.installed(), &person.trust()).unwrap();
    let returned = told(&person).unwrap();
    assert_eq!((returned.from.as_str(), returned.to.as_str()), ("5.0.1", "5.0.0"));
    assert_eq!(told(&person), None, "it is told once");
    person.starts("5.0.0");
    // It isn't offered again, the one after it is.
    let offer = |person: &Person| {
        let (trust, system) = (person.trust(), hexrs_setup::testing::StandIn::new(person.home()));
        let source = hexrs_setup::source::Source::read(&person.from).unwrap();
        hexrs_setup::install::Work::begin(&person.installed(), false, &trust, &system, &mut hexrs_setup::source::Silent).unwrap().offer(&source).unwrap().unwrap()
    };
    assert!(offer(&person).skipped);
    world.release("5.0.2");
    assert!(!offer(&person).skipped);
}

#[test]
fn a_version_that_runs_for_a_while_stays() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    world.release("5.0.1");
    person.setup("--update").well();
    person.starts("5.0.1");
    person.runs_well();
    for _ in 0..4 {
        person.starts("5.0.1");
    }
}

#[test]
fn repair_loads_only_what_is_missing_or_damaged() {
    let world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--everything").well();
    assert!(person.setup("--repair").well().out.contains("no changes"));
    let before = server.downloads().len();
    let mut grass = fs::read(person.current().join("grounds/grass.jpg")).unwrap();
    grass[1000] ^= 1;
    fs::write(person.current().join("grounds/grass.jpg"), grass).unwrap();
    fs::write(person.current().join("mine.txt"), "a note").unwrap();
    person.setup("--repair").well();
    assert_eq!(server.downloads().len() - before, 1);
    person.starts("5.0.0");
    person.is_exactly(&world, "5.0.0-2", "5.0.0", &ALL);
    assert!(person.state().before.is_none(), "the damaged one is nothing to go back to");
    person.setup("--repair").well();
    assert_eq!(files(&person.root.join("versions/5.0.0")), [std::path::PathBuf::from("mine.txt")], "only files of the list are deleted");
}

#[test]
fn repair_brings_back_a_missing_program_list_or_state() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--everything").well();
    fs::remove_file(person.current().join(format!("hex-ide{EXE}"))).unwrap();
    person.start("bin/hex").badly(26);
    person.setup("--repair").well();
    person.starts("5.0.0");
    person.runs_well();
    fs::write(person.current().join("hexrs-files.json"), "{}").unwrap();
    person.start("bin/hex").badly(26);
    person.setup("--repair").well();
    person.starts("5.0.0");
    person.runs_well();
    // Without its notes it finds the version by its signed list.
    fs::write(person.root.join("setup/state"), "torn").unwrap();
    person.starts("5.0.0");
    assert_eq!(person.state().wanted, ALL);
    person.setup("--remove browser").well();
    person.starts("5.0.0");
}

#[test]
fn uninstalling_leaves_nothing_but_the_settings_and_foreign_files() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--everything").well();
    world.release("5.0.1");
    person.setup("--update").well();
    let said = person.setup("--uninstall").well();
    assert!(said.out.contains("settings kept in"), "{said:?}");
    assert!(!person.root.exists(), "{:?}", files(&person.root));
    assert!(person.entries().is_none() && person.recycled().is_empty());
    assert_eq!(fs::read_to_string(person.settings().join("settings.hor")).unwrap(), "of the user");
    person.setup("--uninstall").badly(24);
    // Again, with something in it that isn't ours or that somebody has changed.
    person.setup("--modules hidl").well();
    fs::create_dir_all(person.root.join("my games")).unwrap();
    fs::write(person.root.join("my games/game.hor"), "mine").unwrap();
    fs::write(person.current().join("Assets/hex/extensions/notes.txt"), "mine too").unwrap();
    fs::write(person.current().join("Assets/hex/extensions/changes.json"), "changed by hand").unwrap();
    let said = person.setup("--uninstall --settings recycle").well();
    assert!(said.out.contains("game.hor") && said.out.contains("notes.txt"), "{said:?}");
    assert_eq!(files(&person.root).len(), 2, "{:?}", files(&person.root));
    let mut recycled = [format!("0-{SETTINGS}"), "0-changes.json".to_owned()];
    recycled.sort();
    assert_eq!(person.recycled(), recycled, "the settings and the changed file can be taken back");
    assert!(!person.settings().exists());
}

#[test]
fn uninstalling_removes_empty_folders_of_the_starter_app() {
    let mut world = World::new();
    world.release_with("5.0.0", |list| {
        let files = &mut list.modules.iter_mut().find(|module| module.id == "hexrs").unwrap().files;
        let mut bundle_starter = files.iter().find(|entry| entry.top && entry.name.as_str() == format!("HexRS{EXE}")).unwrap().clone();
        bundle_starter.name = name("HexRS.app/Contents/MacOS/HexRS");
        files.push(bundle_starter);
    });
    let person = Person::new(&world);
    person.setup("").well();
    let app = person.root.join("HexRS.app");
    assert!(app.join("Contents/MacOS/HexRS").is_file());
    person.setup("--uninstall").well();
    assert!(!app.exists());
    person.setup("").well();

    let note = app.join("Contents/MacOS/user.txt");
    fs::write(&note, "a note").unwrap();
    person.setup("--uninstall").well();
    assert_eq!(fs::read_to_string(&note).unwrap(), "a note");
    assert!(!app.join("Contents/MacOS/HexRS").exists());
}

/// The shortcut on the desktop didn't come back.
#[test]
fn installing_again_starts_with_what_was_chosen_before() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl --desktop --explorer --no-files").well();
    person.setup("--uninstall").well();
    assert!(person.entries().is_none());
    person.setup("--modules hidl").well();
    let entries = person.entries().unwrap();
    assert!(entries.desktop && entries.explorer && !entries.files && entries.start_menu, "{entries:?}");
    // What is said now counts, and is what the next one starts with.
    person.setup("--uninstall").well();
    person.setup("--modules hidl --no-desktop").well();
    person.setup("--uninstall").well();
    person.setup("--modules hidl").well();
    let entries = person.entries().unwrap();
    assert!(!entries.desktop && entries.explorer, "{entries:?}");
    // Without the settings nothing is left of it.
    person.setup("--uninstall --settings recycle").well();
    person.setup("--modules hidl").well();
    let entries = person.entries().unwrap();
    assert!(!entries.explorer && entries.files, "{entries:?}");
}

#[test]
fn uninstalling_from_inside_removes_the_program_that_does_it() {
    let mut world = World::new();
    world.real_setup = true;
    world.release("5.0.0");
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    // As the list of apps does it.
    person.command(person.starter("HexRS-Setup")).args(["--quiet", "--uninstall", "--into"]).arg(&person.root).status().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let temp = person.place.path().join("temp");
    while (person.root.exists() || !files(&temp).is_empty()) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(!person.root.exists(), "{:?}", files(&person.root));
    assert!(files(&temp).is_empty(), "the copy is still there: {:?}", files(&temp));
}

#[test]
fn nothing_is_uninstalled_while_it_runs() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    let running = person.stays(person.current().join(format!("hex-ide{EXE}")));
    person.setup("--uninstall").badly(23);
    person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl"]);
    running.ends();
    person.setup("--uninstall").well();
    assert!(!person.root.exists());
}

#[test]
fn a_portable_installation_keeps_its_settings_beside_the_versions() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    // Somebody put them into the folder of one version. An update would leave them behind.
    fs::create_dir_all(person.current().join("data")).unwrap();
    fs::write(person.current().join("data/settings.hor"), "portable").unwrap();
    world.release("5.0.1");
    person.setup("--update").badly(23);
    fs::rename(person.current().join("data"), person.root.join("data")).unwrap();
    person.setup("--update").well();
    let said = person.start("bin/hex").well();
    assert!(said.out.starts_with("hex 5.0.1") && said.out.contains(&format!("settings {}", person.root.join("data").display())), "{said:?}");
    person.setup("--uninstall").well();
    assert_eq!(fs::read_to_string(person.root.join("data/settings.hor")).unwrap(), "portable");
}

#[test]
fn hex_in_a_terminal_can_stay_with_an_earlier_hex() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl --no-command").well();
    assert!(!person.starter("bin/hex").exists() && person.starter("bin/hidl").exists());
    person.setup("--modules hidl --command").well();
    person.starts("5.0.0");
    person.setup("--modules hidl --no-command").well();
    assert!(!person.starter("bin/hex").exists());
}

#[test]
fn restart_now_waits_until_the_old_version_has_closed() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    world.release("5.0.1");
    person.setup("--update").well();
    let running = person.stays(person.current().join(format!("hex-ide{EXE}")));
    let until = running.until().to_path_buf();
    let closes = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        fs::remove_file(until).unwrap();
    });
    let said = person.command(person.starter("bin/hex")).arg("--version").env(hexrs_setup::start::RESTART, "1").output().map(Said::from).unwrap().well();
    closes.join().unwrap();
    assert!(said.out.starts_with("hex 5.0.1 "), "{said:?}");
}

#[test]
fn modules_are_added_while_hexrs_runs() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    let running = person.stays(person.current().join(format!("hex-ide{EXE}")));
    let said = person.setup("--add grounds").well();
    assert!(said.out.contains("Hex 5.0.0 installed in"), "{said:?}");
    // The shader compiler is chosen when HexRS starts.
    let said = person.setup("--add engine").well();
    assert!(said.out.contains("from the next start on"), "{said:?}");
    let said = person.setup("--remove grounds").well();
    assert!(said.out.contains("Hex 5.0.0 installed in"), "{said:?}");
    running.ends();
    person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl", "engine"]);
}

#[test]
fn a_starter_is_renewed_while_it_runs() {
    renews_starters(true);
}

#[test]
fn without_hard_links_a_starter_is_renewed_as_soon_as_nobody_uses_it() {
    renews_starters(false);
}

fn renews_starters(linked: bool) {
    let mut world = World::new();
    world.new_starters = true;
    world.release("5.0.0");
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    if !linked {
        // As it is on a disk that has none.
        let starter = person.starter("bin/hidl");
        let bytes = fs::read(&starter).unwrap();
        fs::remove_file(&starter).unwrap();
        fs::write(&starter, bytes).unwrap();
        #[cfg(unix)]
        fs::set_permissions(&starter, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    let ends_with = |name: &str| String::from_utf8_lossy(&fs::read(person.starter(name)).unwrap()[fs::metadata(START).unwrap().len() as usize..]).into_owned();
    // A script runs in a terminal, and with it the starter that waits for its end.
    let running = person.stays(person.starter("bin/hidl"));
    world.release("5.0.1");
    let said = person.setup("--update").well();
    // Linux and macOS replace any program that runs.
    let at_once = linked || cfg!(unix);
    assert_eq!(said.out.contains("is in use and is updated next time"), !at_once, "{said:?}");
    assert_eq!((ends_with("bin/hex").as_str(), ends_with("bin/hidl").as_str()), ("5.0.1", if at_once { "5.0.1" } else { "5.0.0" }));
    running.ends();
    // An old one knows how to start the new version too.
    person.starts("5.0.1");
    assert!(person.start("bin/hidl").well().out.starts_with("hidl 5.0.1 "));
    person.setup("--repair").well();
    assert_eq!(ends_with("bin/hidl"), "5.0.1");
    let left: Vec<_> = files(&person.root).into_iter().filter(|file| file.extension().is_some_and(|ending| ending == "new")).collect();
    assert!(left.is_empty(), "{left:?}");
    person.setup("--uninstall").well();
    assert!(!person.root.exists(), "{:?}", files(&person.root));
}

#[test]
fn whoever_skipped_a_version_or_has_a_damaged_file_loads_the_whole_one() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules engine").well();
    world.release("5.0.1");
    let spoil = |world: &World, of: &str| {
        let list = &world.versions.last().unwrap().list;
        let wanted: Vec<_> = list.modules.iter().flat_map(|module| &module.files).filter(|entry| entry.name.as_str().starts_with(of)).map(|entry| entry.sha256).collect();
        let patches: Vec<_> = list.packs.iter().filter(|pack| pack.from.is_some() && wanted.contains(&pack.files[0])).collect();
        assert!(!patches.is_empty(), "there is no patch for {of}");
        patches.iter().for_each(|pack| fs::write(world.published().join(&pack.address), "nobody should ask for this").unwrap());
    };
    // The patch starts from the file as it was in 5.0.0, and here it isn't like that any more.
    fs::write(person.current().join("horizon-player.dat"), noise(3, 700_000)).unwrap();
    spoil(&world, "horizon-player.dat");
    person.setup("--update").well();
    person.is_exactly(&world, "5.0.1", "5.0.1", &["hexrs", "hidl", "engine"]);
    // 5.0.2 is never loaded here, and 5.0.3 has patches only for it.
    person.starts("5.0.1");
    world.release("5.0.2");
    world.release("5.0.3");
    spoil(&world, "");
    person.setup("--update").well();
    person.starts("5.0.3");
    person.is_exactly(&world, "5.0.3", "5.0.3", &["hexrs", "hidl", "engine"]);
}

#[test]
fn the_list_says_what_is_installed_and_what_there_is() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--list").badly(24);
    person.setup("--modules hidl").well();
    world.release("5.0.1");
    person.setup("--update").well();
    let said = person.setup("--list").well();
    let line = |start: &str| said.out.lines().any(|line| line.starts_with(start));
    assert!(line("Hex 5.0.0 in ") && line("+ hidl ") && line("- engine ") && line("from the next start on: 5.0.1"), "{said:?}");
}

/// What Hex is told when it asks how things stand.
fn status(person: &Person, line: &str) -> serde_json::Value {
    let said = person.setup(&format!("--status {line}")).well();
    serde_json::from_str(said.out.lines().last().unwrap()).unwrap_or_else(|error| panic!("{error}: {said:?}"))
}

#[test]
fn hex_asks_once_a_day_and_an_update_is_loaded_by_itself() {
    let mut world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--status").badly(24);
    person.setup("--modules hidl").well();
    let lists = || server.requests.lock().unwrap().iter().filter(|(file, _)| file == "stable.json").count();
    let before = lists();
    let plain = status(&person, "");
    assert_eq!((plain["version"].as_str(), lists()), (Some("5.0.0"), before), "nobody wanted to know what there is");
    assert!(["ready", "newer", "returned", "updated_from", "error"].iter().all(|name| plain[name].is_null()), "{plain}");
    status(&person, "--daily");
    status(&person, "--daily");
    assert_eq!(lists(), before + 1, "once is enough for a day");
    world.release("5.0.1");
    assert!(status(&person, "--daily")["ready"].is_null());
    person.has_looked(21);
    assert_eq!(status(&person, "--daily")["ready"], "5.0.1");
    person.is_exactly(&world, "5.0.1", "5.0.1", &["hexrs", "hidl"]);
    let (asked, loaded) = (lists(), server.downloads().len());
    assert_eq!(status(&person, "")["ready"], "5.0.1", "it is still ready");
    assert_eq!((lists(), server.downloads().len()), (asked, loaded));
    // A clock that was set back.
    person.has_looked(-100);
    status(&person, "--daily");
    assert!(lists() > asked);
}

#[test]
fn every_third_start_looks_for_an_update() {
    let mut world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--modules hidl").well();
    let lists = || server.requests.lock().unwrap().iter().filter(|(file, _)| file == "stable.json").count();
    let start = || status(&person, "--ran --started --third");
    let mut before = lists();
    for round in 0..3 {
        for number in 1..=3 {
            start();
            assert_eq!(lists() - before, usize::from(number == 3), "start {number} of round {round}");
        }
        before = lists();
    }
    // Neither the restart after an update nor another Hex beside it is a start. One that ends at once is.
    for _ in 0..4 {
        status(&person, "--ran --third");
    }
    status(&person, "--ran --started");
    assert_eq!((lists(), person.state().starts), (before, 1));
    world.release("5.0.1");
    assert!(start()["ready"].is_null());
    assert_eq!(start()["ready"], "5.0.1", "it is loaded without a click");
    person.is_exactly(&world, "5.0.1", "5.0.1", &["hexrs", "hidl"]);
}

#[test]
fn a_look_that_failed_is_repeated_at_the_next_start() {
    let mut world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let mut person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--modules hidl").well();
    world.release("5.0.1");
    let start = |person: &Person| status(person, "--ran --started --third");
    assert!(start(&person)["error"].is_null() && start(&person)["error"].is_null());
    let there = std::mem::replace(&mut person.from, world.published().join("nothing.json").display().to_string());
    for _ in 0..2 {
        let told = start(&person);
        assert!(told["error"].is_string() && told["ready"].is_null(), "{told}");
    }
    person.from = there;
    assert_eq!(start(&person)["ready"], "5.0.1");
    assert_eq!(person.state().starts, 0);
}

#[test]
fn whoever_switched_the_look_off_is_left_alone() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl --no-look").well();
    world.release("5.0.1");
    for _ in 0..7 {
        let told = status(&person, "--ran --started --third");
        assert!(told["ready"].is_null() && told["newer"].is_null() && told["look"] == false && told["load"] == true, "{told}");
    }
    // Hex switches it on in its settings, and that installs nothing.
    person.setup("--set --look --no-load").well();
    assert_eq!(person.state().options, hexrs_setup::state::Options { load: false, ..person.state().options });
    assert!(person.state().options.look && person.state().next.is_none());
    assert_eq!(status(&person, "--ran --started --third")["newer"]["version"], "5.0.1", "enough starts have gone by");
}

/// Hex 5.0.1 counted nothing.
#[test]
fn a_state_without_the_count_of_starts_is_read() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    let file = person.root.join("setup/state");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()[65..]).unwrap();
    assert!(state.as_object_mut().unwrap().remove("starts").is_some());
    let body = serde_json::to_vec_pretty(&state).unwrap();
    fs::write(&file, [hexrs_setup::names::Digest::of(&body).to_string().as_bytes(), b"\n", &body].concat()).unwrap();
    assert_eq!((person.state().starts, person.state().current.is_some()), (0, true));
    status(&person, "--ran --started --third");
    assert_eq!(person.state().starts, 1);
}

#[test]
fn hex_is_told_which_modules_its_list_has_beside_the_installed_ones() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    let offered = || {
        let told = status(&person, "");
        told["modules"].as_array().unwrap().iter().map(|module| (module["id"].as_str().unwrap().to_owned(), module["load"].as_u64().unwrap())).collect::<Vec<_>>()
    };
    let before = offered();
    assert_eq!(before.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["engine", "grounds", "browser"]);
    assert!(before.iter().all(|(_, load)| *load > 0), "{before:?}");
    assert!(before[2].1 > before[0].1, "the browser target needs the engine: {before:?}");
    person.setup("--add engine").well();
    let after = offered();
    assert_eq!(after.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["grounds", "browser"]);
    assert_eq!(after[1].1, before[2].1 - before[0].1, "the engine is there now");
}

#[test]
fn whoever_loads_updates_by_hand_is_only_told_of_them() {
    let mut world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--modules hidl --no-load").well();
    world.release("5.0.1");
    server.requests.lock().unwrap().clear();
    for _ in 0..2 {
        // Also at the next start of the same day.
        let told = status(&person, "--daily");
        assert_eq!(told["newer"]["version"], "5.0.1", "{told}");
        assert!(told["newer"]["load"].as_u64().unwrap() > 0 && told["ready"].is_null());
    }
    assert!(server.downloads().is_empty());
    person.setup("--update --no-look").well();
    world.release("5.0.2");
    assert_eq!(status(&person, "--daily")["newer"], serde_json::Value::Null, "it should not look by itself");
    assert_eq!(status(&person, "--now")["newer"]["version"], "5.0.2");
    drop(server);
    let told = status(&person, "--now");
    assert!(told["error"].as_str().is_some_and(|error| !error.is_empty()) && told["ready"] == "5.0.1", "{told}");
}

#[test]
fn hex_is_told_once_that_it_was_updated_or_went_back() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    person.starts_here("5.0.0");
    assert!(status(&person, "--ran")["updated_from"].is_null(), "the first one comes from nowhere");
    world.release("5.0.1");
    person.setup("--update").well();
    person.starts_here("5.0.1");
    assert_eq!(status(&person, "--ran")["updated_from"], "5.0.0");
    assert!(status(&person, "--ran")["updated_from"].is_null());
    world.release("5.0.2");
    person.setup("--update").well();
    for version in ["5.0.2", "5.0.2", "5.0.1"] {
        person.starts_here(version);
    }
    let told = status(&person, "--ran --daily");
    assert_eq!((told["returned"]["from"].as_str(), told["returned"]["to"].as_str()), (Some("5.0.2"), Some("5.0.1")), "{told}");
    assert!(told["ready"].is_null() && told["newer"].is_null(), "what didn't start isn't offered again: {told}");
    assert!(status(&person, "--ran")["returned"].is_null());
    assert_eq!(status(&person, "--now")["newer"]["version"], "5.0.2", "somebody asked");
}

#[test]
fn windows_lists_the_new_version_after_its_first_start() {
    let mut world = World::new();
    world.real_setup = true;
    world.release("5.0.0");
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--modules hidl --desktop").well();
    person.starts("5.0.0");
    person.tells_that_it_runs(&server.address, &[]);
    world.release("5.0.1");
    person.setup("--update").well();
    assert_eq!(person.entries().unwrap().version, "5.0.0", "the new one hasn't run yet");
    person.starts("5.0.1");
    person.tells_that_it_runs(&server.address, &[]);
    until("the new version is listed", || person.entries().unwrap().version == "5.0.1");
    assert!(person.entries().unwrap().desktop, "the shortcut stays");
}

/// The usual address is that of the newest release on GitHub. One that came without a list must not look like a fault.
#[test]
fn a_release_without_a_list_is_no_update() {
    let world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--modules hidl").well();
    let nothing = [(hexrs_setup::testing::LIST, server.address.replace("stable.json", "hexrs-windows-x64.json"))];
    let ask = |line: &str| {
        let mut command = person.command(person.starter("HexRS-Setup"));
        command.arg("--quiet").args(line.split_whitespace());
        person.here(&command, &nothing)
    };
    assert_eq!(ask("--check").code, 3);
    let told: serde_json::Value = serde_json::from_str(&ask("--status --now").well().out).unwrap();
    assert!(told["error"].is_null() && told["newer"].is_null(), "{told}");
    // Adding a module and repairing need the address of their own release and not this one.
    ask("--add grounds").well();
    fs::remove_file(person.current().join("hidl.exe")).ok();
    ask("--repair").well();
    person.starts_here("5.0.0");
    let current = person.state().current.unwrap();
    person.is_exactly(&world, current.as_str(), "5.0.0", &["hexrs", "hidl", "grounds"]);
}
