use std::cell::Cell;

use super::installer::copy_of;
use super::*;

/// Signed with a key that was made for this test. Its private half is gone.
pub(super) const KEY: &str = "RWSfKigChRs32RlWAzNPyHN/eo2M7la5ijcnhyu2IrE6G7EK11EFEZ3/";
/// Stands for the installer. It writes down what it was started with.
const SCRIPT: &str = "#!/bin/sh\necho \"$@\" > \"${0%/*}/asked.new\"\nmv \"${0%/*}/asked.new\" \"${0%/*}/asked.txt\"\n";
const RELEASE: &str = concat!(
    r#"{"program":"hexrs","platform":"linux-x64","version":"5.2.0","installer":{"name":"hexrs-setup-linux-x64","size":85,"#,
    r#""sha256":"d83e696934afa58e9cc43611fae45c304a5642d947544fada438f4fbde3045a9","load":174000000}}"#,
    "\n"
);
const SIGNATURE: &str = "\
untrusted comment: signature of Hex
RUSfKigChRs32fVui2OzconqO20Uk36JjcqkQahR6Ez0LeVMtVo+Qctlvfr62mfBmg/ps9RCT9QQX2Ut2IyR7aZlOuchmVxndwg=
trusted comment: file:hexrs-linux-x64.json
H/MVTLi56nJkpcrJmiz64BNLO395OYFsAwcjli/6CoTF9qEvzUVgrfNlGVjjc4gbBiy3HukUmozPHf+N6Tk4Bw==
";

pub(super) fn released(address: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(if address.ends_with(".minisig") { SIGNATURE } else { RELEASE }.into()))
}

fn changed(address: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(released(address)?.map(|bytes| String::from_utf8(bytes).expect("text").replace("d83e", "d83f").into()))
}

thread_local! {
    static FETCHED: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn fetched(address: &str, to: &Path, size: u64) -> Result<(), String> {
    assert_eq!((address, size), ("https://github.com/bogzxo/hex/releases/download/v5.2.0/hexrs-setup-linux-x64", 85));
    FETCHED.set(FETCHED.get() + 1);
    std::fs::write(to, SCRIPT).map_err(|error| error.to_string())
}

fn cut_off(_: &str, to: &Path, _: u64) -> Result<(), String> {
    std::fs::write(to, &SCRIPT[..40]).map_err(|error| error.to_string())
}

fn no_connection(_: &str, to: &Path, _: u64) -> Result<(), String> {
    std::fs::write(to, &SCRIPT[..40]).expect("written");
    Err("no connection".to_owned())
}

fn not_fetched(address: &str, _: &Path, _: u64) -> Result<(), String> {
    panic!("{address} was downloaded")
}

fn hex(folder: &tempfile::TempDir, loads: Loads, fetches: Fetches) -> Own {
    Own { platform: "linux-x64", file: folder.path().join(FILE), keys: [KEY, ""], version: "5.1.1", loads, fetches, copy: folder.path().join("a copy") }
}

#[test]
fn a_release_with_an_installer_offers_it_until_it_is_installed() {
    let folder = tempfile::tempdir().expect("a folder");
    let offered = |status: Status| status.newer.and_then(|newer| newer.installer).map(|installer| (installer.size, installer.load));
    assert_eq!(offered(hex(&folder, released, not_fetched).status(Look::Now, false)), Some((85, 174_000_000)));
    assert_eq!(offered(hex(&folder, released, not_fetched).status(Look::Known, false)), Some((85, 174_000_000)), "it isn't kept");
    let updated = Own { version: "5.2.0", ..hex(&folder, released, not_fetched) };
    assert_eq!(updated.status(Look::Known, false).newer, None);
    assert_eq!(updated.installer().unwrap_err(), "there is no newer version");
}

#[test]
fn the_installer_is_downloaded_once_and_again_if_it_was_changed() {
    let folder = tempfile::tempdir().expect("a folder");
    let file = hex(&folder, released, fetched).installer().expect("an installer");
    assert!(file.starts_with(folder.path()));
    assert_eq!(std::fs::read_to_string(&file).expect("text"), SCRIPT);
    assert_eq!(hex(&folder, released, not_fetched).installer().as_ref(), Ok(&file));
    std::fs::write(&file, SCRIPT.replace("echo", "exec")).expect("written");
    hex(&folder, released, fetched).installer().expect("an installer");
    assert_eq!((FETCHED.get(), std::fs::read_to_string(&file).expect("text").as_str()), (2, SCRIPT));
}

#[test]
fn a_bad_download_leaves_nothing_behind() {
    let folder = tempfile::tempdir().expect("a folder");
    let bad: [(Loads, Fetches, &str); 4] = [
        (released, cut_off, "the download is damaged"),
        (released, no_connection, "no connection"),
        (changed, not_fetched, "the signature of the version file is invalid"),
        (|_| Err("no connection".to_owned()), not_fetched, "no connection"),
    ];
    for (loads, fetches, why) in bad {
        assert_eq!(hex(&folder, loads, fetches).installer().unwrap_err(), why);
        assert_eq!(std::fs::read_dir(folder.path().join("installer")).map_or(0, Iterator::count), 0, "{why}");
    }
}

/// What a later release may say. This Hex then leads to the download page, as without an installer.
#[test]
fn an_installer_that_this_version_does_not_understand_is_none() {
    let good: serde_json::Value = serde_json::from_str::<serde_json::Value>(RELEASE).expect("JSON")["installer"].clone();
    assert!(Installer::read(good.clone()).is_some());
    for (key, value) in [
        ("name", "../hex".into()),
        ("name", "a/b".into()),
        ("name", ".hex".into()),
        ("name", "-o".into()),
        ("name", "".into()),
        ("size", 0.into()),
        ("size", 3_000_000_000_u64.into()),
        ("size", "85".into()),
        ("sha256", "d83e".into()),
        ("load", serde_json::Value::Null),
    ] {
        let mut bad = good.clone();
        bad[key] = value;
        assert_eq!(Installer::read(bad.clone()), None, "{bad}");
    }
    assert_eq!(Installer::read(serde_json::Value::Null), None);
}

#[test]
fn the_app_or_the_folder_is_what_is_replaced() {
    let of = |program: &str| copy_of(Path::new(program)).and_then(Path::to_str).map(str::to_owned);
    assert_eq!(of("/Users/kim/My Apps/HexRS.app/Contents/MacOS/hex-ide").as_deref(), Some("/Users/kim/My Apps/HexRS.app"));
    assert_eq!(of("/home/kim/.local/opt/hexrs/hex-ide").as_deref(), Some("/home/kim/.local/opt/hexrs"));
}

#[cfg(unix)]
#[test]
fn the_installer_is_told_which_copy_it_takes_over() {
    let folder = tempfile::tempdir().expect("a folder");
    assert!(hex(&folder, released, fetched).open_installer().expect("it starts").wait().expect("it ends").success());
    let asked = std::fs::read_to_string(folder.path().join("installer/asked.txt")).expect("asked");
    assert_eq!(asked.trim(), format!("--take-over {}", folder.path().join("a copy").display()));
}
