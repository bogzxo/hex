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
    Own { platform: "linux-x64", file: folder.path().join(FILE), keys: [KEY, ""], version: "5.1.0", loads }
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
