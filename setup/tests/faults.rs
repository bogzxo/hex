//! What goes wrong around the installer, bad lists, bad downloads, bad folders, a full disk and other programs.
#![cfg(feature = "testing")]

mod common;

use std::fs;
#[cfg(windows)]
use std::fs::OpenOptions;
use std::net::TcpListener;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::Duration;

use common::*;
use hexrs_setup::testing::{FREE, ROOM};

/// Everything in the chosen folder but the number of the list that was seen, to compare it with later.
fn picture(person: &Person) -> Vec<(std::path::PathBuf, u64)> {
    let notes = |file: &Path| file.starts_with("setup");
    files(&person.root).into_iter().filter(|file| !notes(file)).map(|file| (file.clone(), fs::metadata(person.root.join(&file)).unwrap().len())).collect()
}

#[test]
fn a_list_that_is_signed_right_but_older_is_refused() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    let old = world.versions[0].list.clone();
    world.release("5.0.1");
    // It was only looked at, and that is enough.
    person.setup("--check").well();
    world.publish(&old);
    for line in ["--check", "--update", "--modules hidl"] {
        person.setup(line).badly(20);
    }
    world.publish(&world.versions[1].list);
    person.setup("--update").well();
    person.starts("5.0.1");
    world.publish(&old);
    let before = picture(&person);
    person.setup("--update").badly(20);
    assert_eq!(picture(&person), before);
    person.starts("5.0.1");
}

#[test]
fn two_lists_with_the_same_number_are_refused() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    world.release("5.0.1");
    let mut other = world.versions[1].list.clone();
    person.setup("--check").well();
    other.notes[0].lines[0] = "Something else.".into();
    world.publish(&other);
    person.setup("--update").badly(20);
    person.starts("5.0.0");
}

#[test]
fn a_list_that_isn_t_signed_by_us_leaves_no_trace() {
    let world = World::with(&["5.0.0"]);
    let (list, signature) = (world.list_file(), format!("{}.minisig", world.list_file().display()));
    let (good_list, good_signature) = (fs::read(&list).unwrap(), fs::read_to_string(&signature).unwrap());
    let other = Key::new();
    let changed = String::from_utf8(good_list.clone()).unwrap().replace("5.0.0", "5.0.9").into_bytes();
    let mut bent = good_signature.clone();
    bent = bent.replace("HexRS", "HexRZ");
    let cases: [(&str, &[u8], String); 7] = [
        ("another key", &good_list, other.sign(&good_list)),
        ("another list", &changed, good_signature.clone()),
        ("another comment", &good_list, bent),
        ("one byte more", &[&good_list[..], b" "].concat(), good_signature.clone()),
        ("no signature", &good_list, String::new()),
        ("something else as signature", &good_list, "<html>404</html>".into()),
        ("half a signature", &good_list, good_signature[..good_signature.len() / 2].into()),
    ];
    for (what, bytes, signed) in cases {
        fs::write(&list, bytes).unwrap();
        fs::write(&signature, signed).unwrap();
        let person = Person::new(&world);
        let said = person.setup("--everything");
        assert_eq!(said.code, 20, "{what}: {said:?}");
        assert!(!person.root.exists() && person.entries().is_none(), "{what} left something");
    }
    fs::remove_file(&signature).unwrap();
    let person = Person::new(&world);
    person.setup("--everything").badly(22);
    assert!(!person.root.exists());
    // Without a key nothing is right, not even a good list.
    fs::write(&list, &good_list).unwrap();
    fs::write(&signature, good_signature).unwrap();
    person.setup_with("--everything", &[(hexrs_setup::testing::KEY, String::new())]).badly(20);
    assert!(!person.root.exists());
    person.setup("--everything").well();
}

#[test]
fn a_name_that_leads_out_of_the_folder_is_refused_although_it_is_signed() {
    let world = World::with(&["5.0.0"]);
    let good = fs::read_to_string(world.list_file()).unwrap();
    for bad in ["../../grass.jpg", "..\\\\..\\\\grass.jpg", "/grass.jpg", "C:/grass.jpg", "C:grass.jpg", "\\\\\\\\server\\\\share\\\\grass.jpg", "grounds/../../../grass.jpg", "grounds/grass.jpg:hidden", "NUL", "grounds/con.jpg", "grounds/grass.jpg.", "grounds//grass.jpg", "data/grass.jpg", "hexrs-files.json", ""] {
        let list = good.replace("\"grounds/grass.jpg\"", &format!("\"{bad}\""));
        assert_ne!(list, good);
        world.publish_bytes(list.as_bytes());
        let person = Person::new(&world);
        let said = person.setup("--everything");
        assert_eq!(said.code, 20, "{bad}: {said:?}");
        assert!(!person.root.exists(), "{bad} left something");
        assert!(files(person.place.path()).iter().all(|file| !file.ends_with("grass.jpg")), "{bad} got out");
    }
}

#[cfg(windows)]
fn junction(at: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[cfg(windows)]
#[test]
fn nothing_is_written_or_deleted_through_a_link() {
    let world = World::with(&["5.0.0"]);
    let grass = noise(9, 300_000);
    // A folder of a module, the folder of all versions and the folder of the installer, each a junction to somebody else's folder.
    let person = Person::new(&world);
    person.setup("--modules hidl").well();
    let theirs = person.place.path().join("theirs");
    fs::create_dir_all(&theirs).unwrap();
    // It is even the same file, so that only the link can be the reason to leave it.
    fs::write(theirs.join("grass.jpg"), &grass).unwrap();
    junction(&person.current().join("grounds"), &theirs);
    let said = person.setup("--add grounds").badly(1);
    assert!(said.faults.contains("link"), "{said:?}");
    person.setup("--uninstall");
    assert_eq!(fs::read(theirs.join("grass.jpg")).unwrap(), grass);
    assert_eq!(files(&theirs).len(), 1);

    let person = Person::new(&world);
    let theirs = person.place.path().join("theirs");
    fs::create_dir_all(&person.root).unwrap();
    junction(&person.root.join("versions"), &theirs);
    let said = person.setup("--modules hidl");
    assert_ne!(said.code, 0, "{said:?}");
    assert!(files(&theirs).is_empty(), "{:?}", files(&theirs));

    let person = Person::new(&world);
    let theirs = person.place.path().join("theirs");
    fs::create_dir_all(&person.root).unwrap();
    junction(&person.root.join("setup"), &theirs);
    let said = person.setup("--modules hidl");
    assert_ne!(said.code, 0, "{said:?}");
    assert!(files(&theirs).is_empty(), "{:?}", files(&theirs));
}

#[test]
fn a_changed_download_is_deleted_and_never_unpacked() {
    let mut world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    for trick in [Trick::Changed, Trick::TooLong] {
        server.plays("", trick);
        let said = person.setup("--modules hidl").badly(20);
        assert!(said.faults.contains("doesn't match the signed list"), "{said:?}");
        assert!(!person.root.exists(), "{trick:?} left {:?}", files(&person.root));
        server.behaves();
    }
    person.setup("--modules engine").well();
    world.release("5.0.1");
    server.plays("", Trick::Changed);
    person.setup("--update").badly(20);
    person.starts("5.0.0");
    assert!(files(&person.root.join("setup/parts")).is_empty());
    server.behaves();
    person.setup("--update").well();
    person.starts("5.0.1");
    person.is_exactly(&world, "5.0.1", "5.0.1", &["hexrs", "hidl", "engine"]);
}

#[test]
fn a_download_goes_on_where_it_broke() {
    let world = World::with(&["5.0.0"]);
    let whole: u64 = world.versions[0].list.packs.iter().map(|pack| pack.size).sum();
    let server = Server::new(world.published());
    // In one run, with some errors of the server in between.
    let person = Person::with(&world, "HexRS", server.address.clone());
    server.plays("", Trick::Status(503, 2)).plays("", Trick::Cut { after: 200_000, times: 1_000_000 });
    let said = person.setup("--everything");
    server.behaves();
    assert_eq!(said.code, 0, "{said:?}");
    assert!(said.out.contains("no connection: the server answers 503"), "{said:?}");
    // What was on its way when the connection broke is sent again, at most one piece each time.
    let (sent, breaks) = (server.sent.swap(0, Ordering::Relaxed), server.downloads().iter().filter(|(_, from)| from.is_some()).count() as u64);
    assert!(breaks > 8 && sent <= whole + 100_000 + breaks * 64 * 1024, "{sent} bytes were sent for {whole}, with {breaks} breaks");
    person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
    // Over several runs, because the network is gone for good each time.
    let person = Person::with(&world, "HexRS", server.address.clone());
    let largest = &world.versions[0].list.packs.iter().max_by_key(|pack| pack.size).unwrap().address;
    server.plays(largest, Trick::Cut { after: 100_000, times: 1 }).plays(largest, Trick::Status(503, 6));
    person.setup("--everything").badly(22);
    let parts = files(&person.root.join("setup/parts"));
    assert_eq!(parts.len(), 1, "{parts:?}");
    let have = fs::metadata(person.root.join("setup/parts").join(&parts[0])).unwrap().len();
    assert!(have > 30_000 && have <= 100_000, "{have} bytes are kept");
    server.behaves();
    person.setup("--everything").well();
    assert!(server.downloads().iter().any(|(file, from)| file == largest && *from == Some(have)), "{:?}", server.downloads());
    person.starts("5.0.0");
    person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
}

#[test]
fn a_server_that_can_t_go_on_begins_again() {
    let world = World::with(&["5.0.0"]);
    for trick in [Trick::NoRanges, Trick::WrongRange] {
        let server = Server::new(world.published());
        let person = Person::with(&world, "HexRS", server.address.clone());
        server.plays("", Trick::Cut { after: 100_000, times: 3 });
        let largest = &world.versions[0].list.packs.iter().max_by_key(|pack| pack.size).unwrap().address;
        server.plays(largest, trick);
        // The first rule that fits counts, so the largest file is cut by hand.
        let part = person.root.join("setup/parts").join(format!("{}.part", world.versions[0].list.packs.iter().max_by_key(|pack| pack.size).unwrap().sha256));
        person.setup("--modules hidl").well();
        fs::write(&part, &fs::read(world.published().join(largest)).unwrap()[..50_000]).unwrap();
        server.behaves();
        server.plays(largest, trick);
        person.setup("--everything").well();
        person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
    }
}

#[test]
fn half_a_download_with_wrong_bytes_is_loaded_again_from_the_start() {
    let world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--modules hidl").well();
    let grounds = world.versions[0].list.packs.iter().find(|pack| pack.files.contains(&hexrs_setup::names::Digest::of(&noise(9, 300_000)))).unwrap();
    let part = person.root.join("setup/parts").join(format!("{}.part", grounds.sha256));
    // As after a power cut, zeros where bytes should be, and once longer than the whole file.
    for length in [grounds.size as usize / 2, grounds.size as usize, grounds.size as usize + 5000] {
        fs::write(&part, vec![0; length]).unwrap();
        person.setup("--add grounds").well();
        person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl", "grounds"]);
        person.setup("--remove grounds").well();
    }
}

#[test]
fn without_a_connection_nothing_changes() {
    let mut world = World::with(&["5.0.0"]);
    let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let person = Person::with(&world, "HexRS", format!("http://{nobody}/stable.json"));
    person.setup("--everything").badly(22);
    assert!(!person.root.exists());
    // Other addresses need TLS, whatever is behind them.
    for from in ["http://example.com/stable.json", "ftp://127.0.0.1/stable.json", "http://127.0.0.1.example.com:80/stable.json", "nothing.json"] {
        let person = Person::with(&world, "HexRS", from.into());
        person.setup("--everything").badly(22);
        assert!(!person.root.exists());
    }
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    person.setup("--modules hidl").well();
    world.release("5.0.1");
    server.plays("", Trick::Status(404, 100));
    person.setup("--update").badly(22);
    person.starts("5.0.0");
}

#[test]
fn a_disk_that_is_too_small_is_seen_before_anything_is_written() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    let said = person.setup_with("--everything", &[(FREE, "17000000".into())]).badly(21);
    assert!(said.faults.contains("Nothing was written"), "{said:?}");
    assert!(!person.root.exists(), "{:?}", files(&person.root));
    person.setup("--everything").well();
    world.release("5.0.1");
    let before = picture(&person);
    person.setup_with("--update", &[(FREE, "16800000".into())]).badly(21);
    assert_eq!(picture(&person), before);
    person.starts("5.0.0");
}

/// Runs something with more and more room on the disk until it is enough, and says how often it wasn't.
fn with_more_and_more_room(line: &str, prepare: impl Fn() -> Person + Sync, after: impl Fn(&Person, bool) + Sync) {
    let (next, short, enough) = (std::sync::atomic::AtomicU64::new(0), std::sync::atomic::AtomicU64::new(0), AtomicBool::new(false));
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while !enough.load(Ordering::Relaxed) {
                    let turn = next.fetch_add(1, Ordering::Relaxed);
                    // Close together at first, where the notes of the installer are written.
                    let room = if turn < 20 { turn * 211 } else { (turn - 19) * 150_000 };
                    let person = prepare();
                    let said = person.setup_with(line, &[(ROOM, room.to_string())]);
                    assert!([0, 21].contains(&said.code), "with {room} bytes: {said:?}");
                    if said.code == 0 { enough.store(true, Ordering::Relaxed) } else { short.fetch_add(1, Ordering::Relaxed); }
                    let told = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| after(&person, said.code == 0)));
                    assert!(told.is_ok(), "with {room} bytes: {said:?}");
                }
            });
        }
    });
    println!("{} times too small", short.load(Ordering::Relaxed));
    assert!(short.load(Ordering::Relaxed) > 15);
}

#[test]
fn a_disk_that_gets_full_while_installing_is_empty_again() {
    let world = World::with(&["5.0.0"]);
    with_more_and_more_room("--modules engine", || Person::new(&world), |person, enough| {
        if !enough && person.state_is_there() {
            // The first part was whole before the disk was full, and it can be used.
            person.starts_here("5.0.0");
        } else if !enough {
            assert!(!person.root.exists(), "{:?}", files(&person.root));
        }
        person.setup("--modules engine").well();
        person.starts_here("5.0.0");
        person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl", "engine"]);
    });
}

#[test]
fn a_disk_that_gets_full_while_updating_has_the_old_version_and_its_room_back() {
    let world = World::with(&["5.0.0", "5.0.1"]);
    let first = world.versions[0].list.clone();
    let lists = tempfile::tempdir().unwrap();
    // The old list has a place of its own, as many people are at work at the same time here.
    let old = lists.path().join("stable.json");
    for pack in fs::read_dir(world.published()).unwrap().flatten() {
        fs::copy(pack.path(), lists.path().join(pack.file_name())).unwrap();
    }
    let bytes = serde_json::to_vec(&first).unwrap();
    fs::write(&old, &bytes).unwrap();
    fs::write(lists.path().join("stable.json.minisig"), world.key.sign(&bytes)).unwrap();
    let prepare = || {
        let mut person = Person::with(&world, "HexRS", old.display().to_string());
        person.setup("--modules engine").well();
        person.from = world.list_file().display().to_string();
        person
    };
    with_more_and_more_room("--update", prepare, |person, enough| {
        if !enough {
            let left: Vec<_> = files(&person.root).into_iter().filter(|file| file.starts_with("versions/5.0.1") || file.starts_with("setup/parts")).collect();
            assert!(left.is_empty(), "{left:?}");
            person.starts_here("5.0.0");
        }
        person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl", "engine"]);
        person.setup("--update").well();
        person.starts_here("5.0.1");
        person.is_exactly(&world, "5.0.1", "5.0.1", &["hexrs", "hidl", "engine"]);
    });
}

/// Opens every new file below a folder for a moment, as a virus scanner does. Nobody can rename or delete it meanwhile.
#[cfg(windows)]
fn scanner(folder: std::path::PathBuf, holds: Duration) -> (Arc<AtomicBool>, std::thread::JoinHandle<usize>) {
    use std::os::windows::fs::OpenOptionsExt;
    let ends = Arc::new(AtomicBool::new(false));
    let stops = ends.clone();
    let works = std::thread::spawn(move || {
        let (mut seen, mut open) = (std::collections::HashSet::new(), Vec::new());
        while !stops.load(Ordering::Relaxed) {
            for file in files(&folder) {
                if !seen.contains(&file)
                    // It lets others read and write, but not delete or rename.
                    && let Ok(held) = OpenOptions::new().read(true).share_mode(3).open(folder.join(&file))
                {
                    seen.insert(file);
                    open.push((held, std::time::Instant::now()));
                }
            }
            open.retain(|(_, since)| since.elapsed() < holds);
            std::thread::sleep(Duration::from_millis(1));
        }
        seen.len()
    });
    (ends, works)
}

#[cfg(windows)]
#[test]
fn a_virus_scanner_that_looks_at_every_new_file_only_costs_time() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    let (ends, works) = scanner(person.root.clone(), Duration::from_millis(120));
    person.setup("--modules engine").well();
    person.starts("5.0.0");
    world.release("5.0.1");
    person.setup("--update").well();
    person.starts("5.0.1");
    person.setup("--uninstall").well();
    ends.store(true, Ordering::Relaxed);
    let seen = works.join().unwrap();
    assert!(seen > 20, "the scanner saw only {seen} files");
    assert!(!person.root.exists(), "{:?}", files(&person.root));
}

#[cfg(windows)]
#[test]
fn a_file_that_is_held_for_ever_stops_the_work_and_harms_nothing() {
    use std::os::windows::fs::OpenOptionsExt;
    let hold = |path: std::path::PathBuf| OpenOptions::new().read(true).share_mode(1).open(path).unwrap();
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules engine").well();
    world.release("5.0.1");
    // The notes of the installer can't be changed, so there is no update.
    let held = hold(person.root.join("setup/state"));
    let said = person.setup("--update").badly(1);
    assert!(said.faults.contains("in use by another program"), "{said:?}");
    person.starts("5.0.0");
    drop(held);
    // A starter that somebody holds keeps its old bytes, and that is no reason to stop.
    let held = hold(person.starter("bin/hidl"));
    person.setup("--update").well();
    person.starts("5.0.1");
    person.start("bin/hidl").well();
    drop(held);
    // Uninstalling names the file and finishes the next time.
    let held = hold(person.current().join("horizon-player.dat"));
    let said = person.setup("--uninstall").badly(1);
    assert!(said.faults.contains("horizon-player.dat"), "{said:?}");
    drop(held);
    person.setup("--uninstall").well();
    assert!(!person.root.exists(), "{:?}", files(&person.root));
}

#[test]
fn of_several_installers_one_works_and_the_others_say_so() {
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    let at_once = |line: &str| {
        let running: Vec<_> = (0..5).map(|_| person.setup_command(line).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()).collect();
        let mut codes: Vec<_> = running.into_iter().map(|child| Said::from(child.wait_with_output().unwrap()).code).collect();
        codes.sort();
        assert!(codes[0] == 0 && codes.iter().all(|code| [0, 25].contains(code)), "{codes:?}");
    };
    at_once("--modules engine");
    person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl", "engine"]);
    world.release("5.0.1");
    at_once("--update");
    person.is_exactly(&world, "5.0.1", "5.0.1", &["hexrs", "hidl", "engine"]);
    // One that is certainly at work.
    let (trust, system, home) = (person.trust(), hexrs_setup::testing::StandIn::new(person.home()), person.installed());
    let mut silent = hexrs_setup::source::Silent;
    let works = hexrs_setup::install::Work::begin(&home, false, &trust, &system, &mut silent).unwrap();
    for line in ["--update", "--modules hidl", "--add grounds", "--repair", "--go-back", "--uninstall"] {
        person.setup(line).badly(25);
    }
    // Starting HexRS doesn't wait for it, neither does the change to the new version.
    person.starts("5.0.1");
    drop(works);
    person.setup("--uninstall").well();
}

#[test]
fn a_folder_that_isn_t_ours_is_never_touched() {
    let world = World::with(&["5.0.0"]);
    let cases: [&[&str]; 6] = [&["notes.txt"], &["versions/5.0.0/hex-ide.exe"], &["setup/state"], &["setup/parts/film.mp4"], &["bin/tool.exe"], &["hexrs-files.json"]];
    for foreign in cases {
        let person = Person::new(&world);
        for file in foreign {
            fs::create_dir_all(person.root.join(file).parent().unwrap()).unwrap();
            fs::write(person.root.join(file), "somebody else's").unwrap();
        }
        for line in ["--everything", "--update", "--repair", "--add hidl", "--go-back", "--uninstall", "--uninstall --settings recycle"] {
            let said = person.setup(line);
            // A lone file with the name of our notes is allowed to be taken for the rest of a broken installation.
            if foreign == ["setup/state"] {
                continue;
            }
            assert_eq!(said.code, 24, "{line} in a folder with {foreign:?}: {said:?}");
        }
        if foreign != ["setup/state"] {
            assert_eq!(files(&person.root), foreign.iter().map(std::path::PathBuf::from).collect::<Vec<_>>());
            assert_eq!(fs::read_to_string(person.root.join(foreign[0])).unwrap(), "somebody else's");
        }
        assert!(person.settings().join("settings.hor").is_file());
    }
    // An empty folder is fine, a file isn't, and neither is the folder of the settings or a whole drive.
    let person = Person::new(&world);
    fs::create_dir_all(&person.root).unwrap();
    person.setup("--modules hidl").well();
    let person = Person::with(&world, "a file", world.list_file().display().to_string());
    fs::write(&person.root, "text").unwrap();
    person.setup("--modules hidl").badly(2);
    assert_eq!(fs::read_to_string(&person.root).unwrap(), "text");
    for folder in [format!("profile/Local/{SETTINGS}/program").as_str(), "profile/Local"] {
        let person = Person::with(&world, folder, world.list_file().display().to_string());
        let code = person.setup("--modules hidl").code;
        assert!([2, 24].contains(&code), "{folder} gave {code}");
        assert!(!person.root.join("versions").exists());
        assert!(person.settings().join("settings.hor").is_file());
    }
}

#[test]
fn a_folder_with_spaces_umlauts_and_a_very_long_name_works() {
    let mut world = World::with(&["5.0.0"]);
    let length = |path: &Path| path.to_string_lossy().encode_utf16().count();
    // The longest program lies 34 characters below the chosen folder, and Windows starts none with more than 259.
    let most = 259 - "\\versions\\5.0.0-99\\HexRS-Setup.exe".len();
    let long = |person: &Person, characters: usize| {
        let folder = person.place.path().join("Programme für Übung & Spaß (größte)/日本語 проба").join("ein langer Name ".repeat(4).trim());
        let missing = characters - length(&folder) - 1;
        folder.join("ä".repeat(missing))
    };
    for is_long in [false, true] {
        let mut person = Person::with(&world, "Programme für Übung & Spaß 100%", world.list_file().display().to_string());
        if is_long && cfg!(windows) {
            person.root = long(&person, most + 1);
            let said = person.setup("--modules engine").badly(2);
            assert!(said.faults.contains("too long a path"), "{said:?}");
            assert!(!person.root.exists() && person.entries().is_none());
            person.root = long(&person, most);
            assert!(length(&person.root.join("versions/5.0.0/Assets/hex/extensions/changes.json")) > 260);
        }
        person.setup("--modules engine").well();
        person.starts("5.0.0");
        person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl", "engine"]);
        fs::write(person.current().join("horizon-player.dat"), "damaged").unwrap();
        person.setup("--repair").well();
        person.starts("5.0.0");
        if world.versions.len() == 1 {
            world.release("5.0.1");
        }
        world.publish(&world.versions[1].list.clone());
        person.from = world.list_file().display().to_string();
        person.setup("--update").well();
        person.starts("5.0.1");
        person.setup("--uninstall").well();
        assert!(!person.root.exists(), "{:?}", files(&person.root));
        world.publish(&world.versions[0].list.clone());
    }
}

#[test]
fn cancel_leaves_what_was_installed_and_goes_on_later() {
    use hexrs_setup::source::{Event, Source, Talk};
    struct Cancels(u32, std::cell::Cell<u32>);
    impl Talk for Cancels {
        fn say(&mut self, _: Event<'_>) {}
        fn stopped(&self) -> bool {
            self.1.set(self.1.get() + 1);
            self.1.get() > self.0
        }
    }
    let mut world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    person.setup("--modules engine").well();
    world.release("5.0.1");
    let (trust, system, home) = (person.trust(), hexrs_setup::testing::StandIn::new(person.home()), person.installed());
    let source = Source::read(&person.from).unwrap();
    let mut cancelled = 0;
    for after in 0.. {
        let mut talk = Cancels(after, 0.into());
        let mut work = hexrs_setup::install::Work::begin(&home, false, &trust, &system, &mut talk).unwrap();
        let signed = work.look(&source).unwrap();
        match work.update(&source, &signed) {
            Err(hexrs_setup::Fault::Stopped) => cancelled += 1,
            other => {
                other.unwrap();
                break;
            }
        }
        drop(work);
        person.is_exactly(&world, "5.0.0", "5.0.0", &["hexrs", "hidl", "engine"]);
        assert_eq!(person.state().next, None);
    }
    assert!(cancelled > 0);
    person.starts("5.0.1");
    person.is_exactly(&world, "5.0.1", "5.0.1", &["hexrs", "hidl", "engine"]);
}

#[test]
fn a_wrong_command_line_changes_nothing() {
    let world = World::with(&["5.0.0"]);
    let person = Person::new(&world);
    for line in ["--unistall", "--modules nature", "--modules engine --everything", "--settings delete"] {
        person.setup(line).badly(2);
        assert!(!person.root.exists(), "{line} left {:?}", files(&person.root));
    }
    let help = person.command(SETUP).arg("--help").output().map(Said::from).unwrap().well();
    assert!(help.out.contains("--uninstall"));
}

#[test]
fn a_download_that_lies_elsewhere_goes_on_there_too() {
    let world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    let largest = world.versions[0].list.packs.iter().max_by_key(|pack| pack.size).unwrap();
    // The first connection breaks, and after that everything is somewhere else.
    server.plays(&largest.address, Trick::Cut { after: 100_000, times: 1 }).plays("", Trick::Moved).plays("stable.json", Trick::Moved).plays(".minisig", Trick::Moved);
    person.setup("--everything").well();
    person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
    let asked = server.requests.lock().unwrap().clone();
    assert!(asked.iter().any(|(file, from)| file.starts_with(&format!("elsewhere/{}", largest.address)) && from.is_some()), "the place in the file got lost on the way, {asked:?}");
}

#[test]
fn a_server_that_falls_silent_is_asked_again() {
    let world = World::with(&["5.0.0"]);
    let server = Server::new(world.published());
    let person = Person::with(&world, "HexRS", server.address.clone());
    let largest = world.versions[0].list.packs.iter().max_by_key(|pack| pack.size).unwrap();
    server.plays(&largest.address, Trick::Silent { after: 150_000, times: 1 });
    let said = person.setup("--everything").well();
    assert!(said.out.contains("no connection"), "{said:?}");
    let asked = server.downloads();
    assert!(asked.iter().any(|(file, from)| *file == largest.address && from.is_some()), "{asked:?}");
    person.is_exactly(&world, "5.0.0", "5.0.0", &ALL);
}
