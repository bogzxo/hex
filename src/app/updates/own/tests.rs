use super::*;

/// Signed with a key that was made for this test. Its private half is gone.
const KEY: &str = "RWRDGk/iNmBvd0UrKzh7dSpxfDJsC9ZaRDLc0yz2vV3Yk5fAsKDglqAb";
const LINUX: &str = "{\"program\":\"hexrs\",\"platform\":\"linux-x64\",\"version\":\"5.1.1\"}\n";
const LINUX_SIGNATURE: &str = "\
untrusted comment: signature of Hex
RURDGk/iNmBvdxQ6HPClpS8/swc5Wi/QI9OmezAbm0MG104U78iQEbwCmAtyTXV2VMU08JQlqx6KMtfsST+uetkPp9OH53X8Yg4=
trusted comment: file:hexrs-linux-x64.json
Jx/XDINyRB1KcnBu1SwPHbn26VFqiIGuyJa7p79SMqHBS6R4qWMUniLLA7hxVO0dNUL6lxZ+TWw+1ol7eSU/BA==
";
const MACOS_SIGNATURE: &str = "\
untrusted comment: signature of Hex
RURDGk/iNmBvd0i35TkTVSXsNBbfBKXenv+XRY+quO59fdlIl2R0Gqw2GRZXv5msDgyxPLLAPfw7TXqTX7hzFzkjyjHY++XiLgA=
trusted comment: file:hexrs-macos-arm64.json
x8BGQZ4g2/jvDla49Tft3q+n6kiGI7SSDD+afZDJNj4JASIoq15AEAi5PWKxcIdyJ9V71t3o0kLe2bxVFUy3Cw==
";

fn released(address: &str) -> Result<Option<Vec<u8>>, String> {
    let said = if address.ends_with("/hexrs-linux-x64.json") { LINUX } else { LINUX_SIGNATURE };
    assert!(address.starts_with("https://github.com/bogzxo/hex/releases/latest/download/hexrs-linux-x64.json"), "{address}");
    Ok(Some(said.into()))
}

fn nothing(_: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(None)
}

fn no_connection(_: &str) -> Result<Option<Vec<u8>>, String> {
    Err("no connection".to_owned())
}

fn not_asked(address: &str) -> Result<Option<Vec<u8>>, String> {
    panic!("{address} was loaded")
}

fn not_fetched(address: &str, _: &Path, _: u64) -> Result<(), String> {
    panic!("{address} was downloaded")
}

fn changed(address: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(released(address)?.map(|bytes| String::from_utf8(bytes).expect("text").replace("5.1.1", "5.1.2").into()))
}

fn without_signature(address: &str) -> Result<Option<Vec<u8>>, String> {
    if address.ends_with(".minisig") { Ok(None) } else { released(address) }
}

/// The right key and the right file, but the signature of the one for macOS.
fn of_another_system(address: &str) -> Result<Option<Vec<u8>>, String> {
    if address.ends_with(".minisig") { Ok(Some(MACOS_SIGNATURE.into())) } else { released(address) }
}

fn hex(folder: &tempfile::TempDir, loads: Loads) -> Own {
    let copy = folder.path().to_path_buf();
    Own { platform: "linux-x64", file: folder.path().join(FILE), keys: [KEY, ""], version: "5.1.0", loads, fetches: not_fetched, copy }
}

fn found(status: &Status) -> Option<&str> {
    status.newer.as_ref().map(|newer| newer.version.as_str())
}

#[test]
fn every_third_start_looks_and_what_was_found_stays_known() {
    let folder = tempfile::tempdir().expect("a folder");
    for _ in 0..2 {
        let status = hex(&folder, not_asked).status(Look::Ran, true);
        assert_eq!((found(&status), status.look), (None, Some(true)));
    }
    assert_eq!(found(&hex(&folder, released).status(Look::Ran, true)), Some("5.1.1"));
    assert_eq!(found(&hex(&folder, not_asked).status(Look::Ran, true)), Some("5.1.1"), "until it is installed");
    let updated = Own { version: "5.1.1", ..hex(&folder, not_asked) };
    assert_eq!(found(&updated.status(Look::Known, false)), None);
    // A second Hex isn't a start.
    for _ in 0..3 {
        hex(&folder, not_asked).status(Look::Ran, false);
    }
    assert_eq!(updated.read().starts, 1);
}

#[test]
fn a_look_that_failed_is_repeated_at_the_next_start() {
    let folder = tempfile::tempdir().expect("a folder");
    assert!(!hex(&folder, not_asked).counts_start() && !hex(&folder, not_asked).counts_start());
    for _ in 0..2 {
        assert_eq!(hex(&folder, no_connection).status(Look::Ran, true).error.as_deref(), Some("no connection"));
    }
    assert_eq!(found(&hex(&folder, released).status(Look::Ran, true)), Some("5.1.1"));
    // A release without a package for this system is no fault.
    let status = hex(&folder, nothing).status(Look::Now, false);
    assert_eq!((found(&status), status.error.as_deref()), (None, None));
}

#[test]
fn a_hex_that_stays_open_looks_once_a_day() {
    let folder = tempfile::tempdir().expect("a folder");
    let own = hex(&folder, released);
    assert_eq!(found(&own.status(Look::Again, false)), Some("5.1.1"));
    hex(&folder, not_asked).status(Look::Again, false);
    own.change(|kept| kept.looked = kept.looked.map(|looked| looked - DAILY - 60));
    assert!(hex(&folder, no_connection).status(Look::Again, false).error.is_some());
}

#[test]
fn it_looks_only_when_asked_once_it_is_switched_off() {
    let folder = tempfile::tempdir().expect("a folder");
    hex(&folder, not_asked).set_look(false);
    for _ in 0..5 {
        assert_eq!(hex(&folder, not_asked).status(Look::Ran, true).look, Some(false));
    }
    hex(&folder, not_asked).status(Look::Again, false);
    assert_eq!(found(&hex(&folder, released).status(Look::Now, false)), Some("5.1.1"));
}

#[test]
fn only_our_signature_for_this_system_counts() {
    let folder = tempfile::tempdir().expect("a folder");
    let bad: [(&str, Loads); 3] = [("changed", changed), ("without a signature", without_signature), ("of another system", of_another_system)];
    for (what, loads) in bad {
        let status = hex(&folder, loads).status(Look::Now, false);
        assert!(status.newer.is_none() && status.error.is_some_and(|why| why.contains("sign")), "{what} went through");
    }
    let of_us = Own { keys: KEYS, ..hex(&folder, released) };
    assert!(of_us.status(Look::Now, false).error.is_some(), "the key of the test is none of ours");
    assert!(KEYS.iter().all(|key| PublicKey::from_base64(key).is_ok()));
    let of_the_installer = include_str!("../../../../setup/src/list.rs");
    assert!(KEYS.iter().all(|key| of_the_installer.contains(key)), "the installer has other keys");
}

#[test]
fn versions_are_compared_as_numbers() {
    for (version, is_so) in [("5.1.1", true), ("5.10.0", true), ("6.0.0", true), ("5.1.0", false), ("5.0.9", false), ("5.2", false), ("next", false)] {
        assert_eq!(is_newer(version, "5.1.0"), is_so, "{version}");
    }
    assert!(!is_newer("5.9.9", "5.10.0"));
}

/// Somebody who builds Hex isn't sent to a release.
#[test]
fn a_hex_from_a_build_looks_for_nothing() {
    let folder = tempfile::tempdir().expect("a folder");
    assert!(Own::of(folder.path(), folder.path()).is_none());
    std::fs::write(folder.path().join("THIRD_PARTY.md"), "").expect("written");
    assert_eq!(Own::of(folder.path(), folder.path()).is_some(), PLATFORM.is_some());
}

/// Hex itself, from its first frame to its end, as somebody starts it: with the start screen, whose first frame asks for the installer
/// before Hex looks for its updates.
#[cfg(any(all(target_os = "linux", target_arch = "x86_64"), all(target_os = "macos", target_arch = "aarch64")))]
mod started {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use tempfile::TempDir;

    use super::*;
    use crate::HexApp;
    use crate::app::args::LaunchOptions;
    use crate::app::shortcut_tests::app;
    use crate::app::typing_tests::Window;
    use crate::app::updates::Package;
    use crate::bridge::AppAction;

    /// For each test how often Hex has looked, and whether it has no connection.
    static LOOKS: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];
    static IS_OFFLINE: [AtomicBool; 6] = [const { AtomicBool::new(false) }; 6];

    fn counted<const TEST: usize>(address: &str) -> Result<Option<Vec<u8>>, String> {
        LOOKS[TEST].fetch_add(usize::from(!address.ends_with(".minisig")), Ordering::Relaxed);
        if IS_OFFLINE[TEST].load(Ordering::Relaxed) { no_connection(address) } else { released(address) }
    }

    fn looks<const TEST: usize>() -> usize {
        LOOKS[TEST].load(Ordering::Relaxed)
    }

    /// Hex from a package, with its settings in this folder, after its first frame.
    fn starts<const TEST: usize>(folder: &TempDir) -> Window {
        starts_with(folder, |own| Own { platform: "linux-x64", keys: [KEY, ""], version: "5.1.0", loads: counted::<TEST>, fetches: not_fetched, ..own })
    }

    fn starts_with(folder: &TempDir, looks: fn(Own) -> Own) -> Window {
        std::fs::write(folder.path().join("THIRD_PARTY.md"), "").expect("written");
        let mut hex = HexApp::new(LaunchOptions::default());
        hex.test_data_dir = Some(folder.path().join("data"));
        hex.updates.package = Some(Package {
            program: folder.path().join("hex-ide"),
            suffix: "",
            looks,
        });
        let mut window = Window(horizon::GameEngine::new(Default::default()));
        window.0.set_scene(hex);
        window.frame();
        window
    }

    fn until(window: &mut Window, what: &str, is_so: impl Fn(&mut HexApp) -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !is_so(app(window)) {
            assert!(Instant::now() < end, "{what} never happens");
            std::thread::sleep(Duration::from_millis(5));
            window.frame();
        }
    }

    fn at(window: &mut Window, clock: u64) {
        app(window).test_clock = Some(clock);
        window.frame();
        until(window, "an answer", |hex| hex.updates.asked.is_none());
    }

    /// Until its start is done, and what the status bar says then.
    fn runs(window: &mut Window) -> String {
        for clock in [100_000, 101_000, 101_010] {
            at(window, clock);
        }
        app(window).updates.item().0
    }

    const FOUND: &str = "Update 5.1.1 Available";

    #[test]
    fn the_third_the_sixth_and_the_ninth_start_look() {
        let folder = tempfile::tempdir().expect("a folder");
        for number in 1..=9 {
            let mut window = starts::<0>(&folder);
            assert_eq!(runs(&mut window), if number < 3 { "" } else { FOUND }, "start {number}");
            assert_eq!(looks::<0>(), number / 3, "start {number}");
            drop(window);
        }
        assert!(folder.path().join("data").is_dir(), "it counts in its own folder");
    }

    #[test]
    fn a_failed_look_is_repeated_by_the_next_start() {
        let folder = tempfile::tempdir().expect("a folder");
        IS_OFFLINE[1].store(true, Ordering::Relaxed);
        for (number, so_far) in [(1, 0), (2, 0), (3, 1), (4, 2)] {
            assert_eq!(runs(&mut starts::<1>(&folder)), "");
            assert_eq!(looks::<1>(), so_far, "start {number}");
        }
        IS_OFFLINE[1].store(false, Ordering::Relaxed);
        for (number, so_far) in [(5, 3), (6, 3), (7, 3), (8, 4)] {
            assert_eq!(runs(&mut starts::<1>(&folder)), FOUND);
            assert_eq!(looks::<1>(), so_far, "start {number}");
        }
    }

    #[test]
    fn switched_off_in_the_settings_it_stays_off() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut window = starts::<2>(&folder);
        runs(&mut window);
        app(&mut window).dispatch(AppAction::RunCommand("settings.open".to_owned()));
        until(&mut window, "the switch", |hex| hex.settings_window().is_some_and(|settings| settings.page().value_of("updates.look").is_some()));
        assert!(app(&mut window).settings_window().expect("the settings").page_mut().enter("updates.look", horizon_hidl::Value::Bool(false)));
        window.frame();
        drop(window);
        for _ in 0..4 {
            assert_eq!(runs(&mut starts::<2>(&folder)), "");
        }
        let mut window = starts::<2>(&folder);
        runs(&mut window);
        at(&mut window, 25 * 3_600_000);
        assert_eq!(looks::<2>(), 0);
    }

    #[test]
    fn hex_looks_after_a_day_without_another_start() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut window = starts::<3>(&folder);
        runs(&mut window);
        let hour = 3_600_000;
        for (clock, so_far) in [(23 * hour, 0), (24 * hour + 200_000, 1), (31 * hour, 1)] {
            at(&mut window, clock);
            assert_eq!(looks::<3>(), so_far, "after {} hours", clock / hour);
        }
        assert_eq!(app(&mut window).updates.item().0, FOUND);
    }

    fn checks_now(window: &mut Window) -> String {
        app(window).dispatch(AppAction::RunCommand("help.check_updates".to_owned()));
        until(window, "an answer", |hex| hex.updates.asked.is_none());
        app(window).asked().expect("a question")
    }

    #[test]
    fn a_release_without_an_installer_leads_to_the_download_page() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut window = starts::<5>(&folder);
        let asked = checks_now(&mut window);
        assert!(asked.starts_with("Hex 5.1.1 is available\nThe new version is on the download page."), "{asked}");
        assert_eq!(app(&mut window).updates.item(), (FOUND.to_owned(), "Click to open the download page"));
        app(&mut window).answer("Not Now");
    }

    /// Nothing is downloaded before somebody has said so. Hex stays open while the installer is, and can open it once more after that.
    #[test]
    fn the_installer_of_a_release_is_opened_after_a_question() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut window = starts_with(&folder, |own| {
            let copy = own.file.with_file_name("copy");
            let (loads, fetches) = (installer_tests::released, installer_tests::fetched);
            Own { platform: "linux-x64", keys: [installer_tests::KEY, ""], version: "5.1.1", loads, fetches, copy, ..own }
        });
        let asked = checks_now(&mut window);
        let home = horizon::desktop::PlatformPaths::home().expect("an absolute home directory");
        let relative = if cfg!(target_os = "macos") { "Library/Application Support/HexRS Versions" } else { ".local/opt/hexrs" };
        let location = format!("Installation folder\n{}", home.join(relative).display());
        for part in ["Hex 5.2.0 is available", "Settings and projects are kept.", "Installer: 1 MB", "Update: 174 MB", &location] {
            assert!(asked.contains(part), "{part} isn't in {asked}");
        }
        let place = folder.path().join("data/installer");
        app(&mut window).answer("Not Now");
        window.frame();
        assert!(app(&mut window).updates.opening.is_none() && !place.exists());
        for _ in 0..2 {
            assert_eq!(app(&mut window).updates.item(), ("Update 5.2.0 Available".to_owned(), "Click to update"));
            app(&mut window).updates_press_item();
            app(&mut window).answer("Download Installer...");
            assert_eq!(app(&mut window).updates.item().0, "Downloading Installer...");
            until(&mut window, "the end of the installer", |hex| hex.updates.opening.is_none());
            let asked = std::fs::read_to_string(place.join("asked.txt")).expect("asked");
            assert_eq!(asked.trim(), format!("--take-over {}", place.with_file_name("copy").display()));
            assert!(!app(&mut window).status.message_is_error && !app(&mut window).should_quit);
            std::fs::remove_file(place.join("asked.txt")).expect("removed");
        }
    }

    /// Whoever closes Hex at once has started it, and whoever opens a second window hasn't.
    #[test]
    fn a_short_start_counts_and_a_second_window_doesn_t() {
        let folder = tempfile::tempdir().expect("a folder");
        let first = starts::<4>(&folder);
        for _ in 0..4 {
            runs(&mut starts::<4>(&folder));
        }
        drop(first);
        drop(starts::<4>(&folder));
        assert_eq!(looks::<4>(), 0);
        assert_eq!(runs(&mut starts::<4>(&folder)), FOUND);
        assert_eq!(looks::<4>(), 1);
    }
}
