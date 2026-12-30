//! This Hex takes the place of the earlier one, up to 4.0.9. Its updater, its Setup and somebody who starts our installer by hand all end the
//! same way, and until this one has run the earlier one is whole.
#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use common::*;
use hexrs_setup::earlier::{ARCHIVE, ARCHIVE_PROGRAM, INSTALLER, RECORD};
use hexrs_setup::make::{may_be_published, package};
use hexrs_setup::testing::{LIST, SLOW};

const NUMBER: &str = "fedcba9876543210fedcba9876543210";

/// What the updater of 4.0.9 does with the package before it starts what is in it.
fn as_the_updater(person: &Person, zip: &Path) -> std::path::PathBuf {
    let folder = person.place.path().join("temp").join(format!("hex-setup-{NUMBER}"));
    fs::create_dir_all(&folder).unwrap();
    unpack(zip, "Hex/installer/", &folder);
    fs::write(folder.join(".hex-setup-copy"), format!("hex-setup-{NUMBER}")).unwrap();
    fs::copy(zip, folder.join("hex-update-package.zip")).unwrap();
    folder.join(INSTALLER)
}

fn unpack(zip: &Path, below: &str, to: &Path) {
    let mut zip = zip::ZipArchive::new(fs::File::open(zip).unwrap()).unwrap();
    for at in 0..zip.len() {
        let mut file = zip.by_index(at).unwrap();
        let name = file.name().unwrap().into_owned();
        if let Some(name) = name.strip_prefix(below) {
            let path = to.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::io::copy(&mut file, &mut fs::File::create(&path).unwrap()).unwrap();
            runnable(&path);
        }
    }
}

#[test]
fn the_updater_of_the_earlier_hex_brings_this_one_and_then_the_earlier_one_goes() {
    let mut world = World::new();
    world.real_setup = true;
    world.bistro = true;
    world.release("5.0.0");
    let zip = package(&world.offline(), Path::new(START), &world.published()).unwrap();
    may_be_published(&world.published()).unwrap();
    let person = Person::new(&world);
    person.has_earlier(EARLIER);
    fs::File::options().write(true).open(person.earlier(EARLIER).join("Assets/themes/dark.hor")).unwrap().set_modified(SystemTime::now() + Duration::from_secs(3600)).unwrap();
    let installer = as_the_updater(&person, &zip);
    // It still asks about unsaved files.
    let runs = person.stays(person.earlier(EARLIER).join(PROGRAM));
    let update = person.update_of_earlier(&installer).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!person.root.join("versions").exists(), "it didn't wait");
    runs.ends();
    Said::from(update.wait_with_output().unwrap()).well();
    until("Hex starts with the folder that was open", || person.started().contains(&format!("hex 5.0.0 {}", person.project().display())));
    person.earlier_is_whole(EARLIER);
    person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
    let entries = person.entries().unwrap();
    assert!(entries.desktop && !entries.start_menu && entries.explorer && entries.search_path && entries.files && !entries.images, "{entries:?}");
    assert_eq!(entries.endings, [".cs", ".rs"]);
    assert!(!installer.with_file_name("hex-update-package.zip").exists(), "the package takes its room twice");
    let said = person.start("bin/hex").well();
    assert!(said.out.contains(&format!("earlier {}", person.earlier(EARLIER).display())), "the first start knows where the settings are: {said:?}");
    // Everything else happens by itself.
    person.runs_well_by_itself();
    until("the earlier Hex is removed", || person.state().earlier.is_empty());
    person.earlier_is_gone(EARLIER);
    person.kept_all(EARLIER);
    assert!(!installer.parent().unwrap().exists(), "our installer is still in the folder for temporary files");
    assert_eq!(person.recycled(), ["0-dark.hor", "0-photos"], "what somebody has changed can be taken back");
    assert!(person.entries().is_some());
    assert!(!person.start("bin/hex").well().out.contains("earlier"));
    // And from then on it is a Hex like any other.
    let from = person.from.clone();
    world.release("5.0.1");
    assert_eq!(from, world.list_file().display().to_string());
    person.setup("--update").well();
    person.starts("5.0.1");
}

#[test]
fn an_earlier_hex_stays_until_this_one_has_run() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.has_earlier(EARLIER);
    // Somebody starts our installer by hand and finds the earlier one replaced as well.
    person.setup("--modules engine").well();
    assert_eq!(person.state().earlier, [person.earlier(EARLIER)]);
    for _ in 0..4 {
        // It doesn't get so far.
        Said::from(person.command(person.starter("bin/hex")).args(["--version", "--exit=1"]).output().unwrap()).badly_or_quietly(1);
        person.setup("--finish").well();
        person.setup("--modules engine").well();
        person.earlier_is_whole(EARLIER);
    }
    person.runs_well_by_itself();
    person.setup("--finish").well();
    person.earlier_is_gone(EARLIER);
    person.setup("--finish").well();
    person.kept_all(EARLIER);
}

/// This Hex is installed beside the earlier one, with the real installer, and hasn't run yet.
fn installed_beside_the_earlier_one() -> (World, Server, Person) {
    let mut world = World::new();
    world.real_setup = true;
    world.release("5.0.0");
    let server = Server::new(world.published());
    let person = Person::new(&world);
    person.has_earlier(EARLIER);
    person.setup("--modules engine").well();
    person.earlier_is_whole(EARLIER);
    (world, server, person)
}

#[test]
fn the_earlier_one_goes_at_the_first_start_also_if_the_answer_about_updates_is_late() {
    let (_world, server, person) = installed_beside_the_earlier_one();
    server.plays("stable.json", Trick::Late(1500));
    let told = person.tells_that_it_runs(&server.address, &[]);
    assert!(told["error"].is_null(), "{told}");
    until("the earlier Hex is removed at the first start", || person.state().earlier.is_empty());
    person.earlier_is_gone(EARLIER);
    person.kept_all(EARLIER);
    assert!(person.state().looked.is_some(), "it didn't look for an update");
}

#[test]
fn the_earlier_one_goes_at_the_first_start_also_on_a_slow_disk() {
    let (_world, server, person) = installed_beside_the_earlier_one();
    let told = person.tells_that_it_runs(&server.address, &[(SLOW, "150".into())]);
    assert!(told["error"].is_null(), "looking for an update didn't wait for the disk: {told}");
    until("the earlier Hex is removed at the first start", || person.state().earlier.is_empty());
    person.earlier_is_gone(EARLIER);
    person.kept_all(EARLIER);
    assert!(person.state().looked.is_some(), "it didn't look for an update");
}

#[test]
fn the_earlier_one_goes_also_if_another_window_looks_for_an_update() {
    let (_world, server, person) = installed_beside_the_earlier_one();
    person.runs_well_here();
    server.plays("stable.json", Trick::Late(1500));
    let mut other = person.command(person.starter("HexRS-Setup"));
    let mut other = other.args(["--quiet", "--status", "--daily"]).env(LIST, &server.address).stdout(std::process::Stdio::null()).spawn().unwrap();
    until("the other one asks", || !server.requests.lock().unwrap().is_empty());
    person.setup("--finish").well();
    person.earlier_is_gone(EARLIER);
    assert!(other.wait().unwrap().success());
}

#[test]
fn if_this_one_can_t_be_installed_the_earlier_one_starts_again() {
    let world = World::with(&["5.0.0"]);
    let good = world.offline();
    let (cut, strange) = (world.folder.path().join("cut.exe"), World::with(&["5.0.0"]));
    let mut bytes = fs::read(&good).unwrap();
    // In the middle of the first download. As soon as the module Hex is in its place, this one is installed and starts, whatever comes after.
    let first = fs::read(world.published().join(&world.version("5.0.0").list.packs[0].address)).unwrap();
    let at = bytes.windows(first.len()).position(|part| part == first).expect("the downloads lie behind the program");
    bytes[at + first.len() / 2] ^= 1;
    fs::write(&cut, bytes).unwrap();
    runnable(&cut);
    let signed_by_somebody_else = strange.offline();
    use hexrs_setup::testing::{FREE, ROOM};
    for (installer, code, variable) in [(&good, 21, Some((FREE, "1000"))), (&good, 21, Some((ROOM, "500000"))), (&cut, 20, None), (&signed_by_somebody_else, 20, None)] {
        let person = Person::new(&world);
        person.has_earlier(EARLIER);
        let mut command = person.update_of_earlier(installer);
        command.envs(variable);
        Said::from(command.output().unwrap()).badly(code);
        let again = format!("earlier 4.0.9 --window --resume-update --folder {}", person.project().display());
        until("the earlier Hex starts again", || person.started().contains(&again));
        assert_eq!(person.started().len(), 1, "{:?}", person.started());
        person.earlier_is_whole(EARLIER);
        person.kept_all(EARLIER);
        assert!(!person.root.exists() || !person.state_is_there());
        assert!(person.entries().is_none() && person.recycled().is_empty());
        // The next try is as good as the first.
        Said::from(person.update_of_earlier(&good).output().unwrap()).well();
        person.starts("5.0.0");
    }
}

#[test]
fn without_a_good_record_nothing_is_removed() {
    let world = World::with(&["5.0.0"]);
    let good = |root: &Path| fs::read_to_string(root.join(RECORD)).unwrap();
    let outside = |root: &Path| good(root).replace("\"readme.txt\"", "\"../mine.txt\"");
    let another = |root: &Path| good(root).replace("bogzxo.Hex", "another.Hex");
    let half = |root: &Path| good(root)[..100].to_owned();
    for change in [&outside as &dyn Fn(&Path) -> String, &another, &half] {
        let person = Person::new(&world);
        fs::write(person.place.path().join("mine.txt"), "mine").unwrap();
        // It is good when this one is installed, and damaged when the earlier one should go.
        person.has_earlier(EARLIER);
        person.setup("--modules engine").well();
        let root = person.earlier(EARLIER);
        fs::write(root.join(RECORD), change(&root)).unwrap();
        person.runs_well_by_itself();
        let said = person.setup("--finish").well();
        assert!(said.out.contains("was kept"), "{said:?}");
        person.earlier_is_whole(EARLIER);
        person.kept_all(EARLIER);
        assert_eq!(fs::read_to_string(person.place.path().join("mine.txt")).unwrap(), "mine");
        assert!(person.state().earlier.is_empty(), "it tries that at each start");
    }
    // A portable copy has no record at all.
    let person = Person::new(&world);
    person.has_earlier(EARLIER);
    fs::remove_file(person.earlier(EARLIER).join(RECORD)).unwrap();
    person.setup("--modules engine").well();
    assert!(person.state().earlier.is_empty());
}

/// `install.sh` has used the folder that this Hex is installed into.
#[test]
fn a_hex_from_an_archive_is_replaced_in_its_own_folder() {
    let mut world = World::with(&["5.2.0"]);
    let person = Person::new(&world);
    person.has_archive(&person.root);
    let line = format!("--take-over {} --modules engine", person.root.display());
    person.setup(&line).well();
    assert_eq!(person.state().earlier, [person.root.clone()]);
    person.archive_is_whole(&person.root);
    // Both can be used until the new one has shown that it runs.
    person.starts("5.2.0");
    person.setup("--finish").well();
    person.archive_is_whole(&person.root);
    let runs = person.stays(person.root.join(ARCHIVE_PROGRAM));
    person.runs_well_by_itself();
    let said = person.setup("--finish").well();
    assert!(said.out.contains("is running"), "{said:?}");
    runs.ends();
    person.setup("--finish").well();
    person.archive_is_gone(&person.root);
    assert!(person.state().earlier.is_empty());
    person.is_exactly(&world, "5.2.0", "5.2.0", &["hexrs", "hidl", "engine"]);
    // And from then on it is a Hex like any other.
    world.release("5.2.1");
    person.setup("--update").well();
    person.starts("5.2.1");
    person.setup("--uninstall").well();
    assert_eq!(files(&person.root), [std::path::PathBuf::from("my notes.txt")]);
    assert!(person.settings().join("settings.hor").is_file());
}

#[test]
fn a_hex_from_an_archive_in_another_folder_goes_as_well() {
    let world = World::with(&["5.2.0"]);
    let person = Person::new(&world);
    let archive = person.place.path().join("Downloads/HexRS-5.1.1-linux-x64");
    person.has_archive(&archive);
    let mut command = person.setup_command("--modules engine");
    command.arg("--take-over").arg(&archive);
    person.here(&command, &[]).well();
    person.archive_is_whole(&archive);
    person.runs_well_by_itself();
    person.setup("--finish").well();
    person.archive_is_gone(&archive);
    person.starts("5.2.0");
}

#[test]
fn a_folder_that_only_looks_like_an_archive_is_never_touched() {
    let world = World::with(&["5.2.0"]);
    for (names, more) in [("hidl\nLICENSE\n", None), ("hex-ide\n../settings.hor\n", None), ("hex-ide\nbin/hex\n", None), ("hex-ide\n", Some("versions/mine.txt"))] {
        let person = Person::new(&world);
        person.has_archive(&person.root);
        fs::write(person.root.join(ARCHIVE), names).unwrap();
        if let Some(more) = more {
            fs::create_dir_all(person.root.join(more).parent().unwrap()).unwrap();
            fs::write(person.root.join(more), "mine").unwrap();
        }
        let before = files(&person.root);
        person.setup(&format!("--take-over {} --modules engine", person.root.display())).badly(24);
        assert_eq!(files(&person.root), before, "{names}");
    }
}

#[cfg(windows)]
#[test]
fn nothing_is_removed_through_a_link() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.has_earlier(EARLIER);
    person.setup("--modules engine").well();
    let (assets, elsewhere) = (person.earlier(EARLIER).join("Assets"), person.place.path().join("elsewhere"));
    fs::rename(&assets, &elsewhere).unwrap();
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&assets).arg(&elsewhere).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    person.runs_well_by_itself();
    person.setup("--finish").well();
    assert_eq!(files(&elsewhere).len(), 3, "{:?}", files(&elsewhere));
    assert!(!person.earlier(EARLIER).join(PROGRAM).exists());
    fs::remove_dir(&assets).unwrap();
}

#[test]
fn what_is_in_use_goes_the_next_time() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.has_earlier(EARLIER);
    person.setup("--modules engine").well();
    person.runs_well_by_itself();
    let runs = person.stays(person.earlier(EARLIER).join(PROGRAM));
    let said = person.setup("--finish").well();
    assert!(said.out.contains("is running"), "{said:?}");
    person.earlier_is_whole(EARLIER);
    runs.ends();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let icon = person.earlier(EARLIER).join("Assets/icon.png");
        let held = fs::File::options().read(true).share_mode(1).open(&icon).unwrap();
        let said = person.setup("--finish").well();
        assert!(said.out.contains("1 files") && said.out.contains("icon.png"), "{said:?}");
        assert!(icon.is_file() && person.earlier(EARLIER).join(RECORD).is_file());
        assert_eq!(person.state().earlier.len(), 1);
        drop(held);
    }
    person.setup("--finish").well();
    person.earlier_is_gone(EARLIER);
    person.kept_all(EARLIER);
}

#[test]
fn the_earlier_setup_puts_ours_in_the_place_of_the_program() {
    let world = World::with(&["5.0.0"]);
    let zip = package(&world.offline(), Path::new(START), &world.published()).unwrap();
    let person = Person::new(&world);
    person.has_earlier(EARLIER);
    let root = person.earlier(EARLIER);
    // It deletes the files of its record and writes down ours.
    fs::remove_dir_all(root.join("x64")).unwrap();
    for name in ["Assets/themes/dark.hor", "Assets/icon.png", "readme.txt"] {
        fs::remove_file(root.join(name)).unwrap();
    }
    unpack(&zip, "Hex/", &root);
    let installer = format!("installer/{INSTALLER}");
    fs::write(root.join(RECORD), serde_json::json!({ "product": "bogzxo.Hex", "schema": 1, "files": [PROGRAM, installer] }).to_string()).unwrap();
    let start = |arguments: &[&str]| Said::from(person.command(root.join(PROGRAM)).args(arguments).output().unwrap());
    for quiet in [&["--background"][..], &["-Embedding"], &["--mcp-server", "x"]] {
        let said = start(quiet).well();
        assert!(said.out.is_empty() && said.faults.is_empty() && !person.root.exists(), "{said:?}");
    }
    // Without room nothing starts over and over.
    let said = Said::from(person.command(root.join(PROGRAM)).env(hexrs_setup::testing::FREE, "1000").output().unwrap());
    assert!(said.faults.contains("required"), "{said:?}");
    assert!(person.started().is_empty(), "{:?}", person.started());
    start(&[person.project().to_str().unwrap()]).well();
    until("Hex starts", || person.started().contains(&format!("hex 5.0.0 {}", person.project().display())));
    person.runs_well_by_itself();
    until("the installer has ended", || person.setup("--finish").code == 0 && person.state().earlier.is_empty());
    person.earlier_is_gone(EARLIER);
    person.kept_all(EARLIER);
}

#[test]
fn the_stable_one_and_the_one_for_developers_both_go() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.has_earlier(EARLIER);
    person.has_earlier("Hex Dev");
    person.earlier_is_listed(&[EARLIER, "Hex Dev"]);
    person.setup("--modules engine --desktop").well();
    person.runs_well_by_itself();
    person.setup("--finish").well();
    for folder in [EARLIER, "Hex Dev"] {
        person.earlier_is_gone(folder);
        person.kept_all(folder);
    }
}

#[test]
fn a_newer_hex_that_is_there_stays_and_the_earlier_one_goes_at_once() {
    let world = World::with(&["5.0.0", "5.0.1"]);
    world.publish(&world.versions[0].list);
    let old = world.offline();
    world.publish(&world.versions[1].list);
    // In a folder that somebody chose.
    let person = Person::with(&world, "Tools/HexRS", world.list_file().display().to_string());
    person.setup("--modules engine --no-start-menu").well();
    person.runs_well_by_itself();
    person.has_earlier(EARLIER);
    Said::from(person.update_of_earlier(&old).output().unwrap()).well();
    until("Hex starts", || person.started().iter().any(|line| line.starts_with("hex 5.0.1 ") && line.contains("my project")));
    person.is_exactly(&world, "5.0.1", "5.0.1", &["hexrs", "hidl", "engine"]);
    assert!(!person.place.path().join("HexRS").exists(), "there are two of them now");
    person.earlier_is_gone(EARLIER);
    let entries = person.entries().unwrap();
    assert!(!entries.start_menu && !entries.desktop && entries.endings.is_empty(), "what somebody chose for this one counts: {entries:?}");
}

#[test]
fn the_earlier_one_can_be_uninstalled_without_this_one() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.has_earlier(EARLIER);
    let root = person.earlier(EARLIER);
    let uninstall = |program: &Path| person.command(program).args(["--uninstall", "--target"]).arg(&root).output().unwrap().into();
    let runs = person.stays(root.join(PROGRAM));
    let said: Said = uninstall(Path::new(SETUP));
    said.badly(23);
    person.earlier_is_whole(EARLIER);
    runs.ends();
    // From the folder that it is in, as the list of apps does it when ours was put there.
    fs::copy(SETUP, root.join("installer").join(INSTALLER)).unwrap();
    let said: Said = uninstall(&root.join("installer").join(INSTALLER));
    said.well();
    until("it is uninstalled", || !root.join(RECORD).exists());
    person.earlier_is_gone(EARLIER);
    person.kept_all(EARLIER);
    assert!(!person.root.exists() && person.entries().is_none());
}
