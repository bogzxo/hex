//! The signed list. It names every file of a version with its size and checksum, and where the downloads are.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};

use crate::fault::{Fault, Result};
use crate::names::{Digest, Name};

/// Our public keys, the usual one and the spare one, as `minisign` prints them. As long as both are empty this program takes no list
/// from anybody, and without a list it loads nothing.
pub const KEYS: [&str; 2] = [
    "RWToVy5lTKxW39KoDnUYi0fPvK2FNfZ+zUFCrgapYuMtD/JtlTX3CU24",
    "RWTo00VPSMm9SQlTFtnrEpjlxHP4BX9rXwqN8fsrT84WdUVSX8fW/9th",
];

/// How our keys changed since [`KEYS`], as `hexrs-pack change` writes it. It goes behind the signature of every list, so that also somebody
/// gets the new keys who has left out the version with the change. Nothing is ever taken out of it.
pub const CHANGES: &str = include_str!("key_changes.txt");

/// How a line begins that names new keys. Its number, the first list that they count for and the keys follow, and below it is its signature.
const CHANGE: &str = "hexrs-keys ";

/// A list with a lower number is refused also by a program that has never seen another one.
pub const LEAST_SERIAL: u64 = 1;

/// The system that this program is for, as the list calls it.
pub const PLATFORM: &str = if cfg!(windows) {
    "windows-x64"
} else if cfg!(target_os = "macos") {
    "macos-arm64"
} else {
    "linux-x64"
};

/// The file of the list in the folder of a version, and the name of its signature beside it.
pub(crate) const LIST: &str = "hexrs-files.json";
pub(crate) const SIGNATURE: &str = "hexrs-files.json.minisig";
/// Files that belong outside of the folder of a version are kept in this folder of it as well.
pub(crate) const TOP: &str = "top";
/// The command `hex`, which an earlier Hex may have too, so it can be left out.
pub(crate) const COMMAND: &str = "bin/hex";
const MOST: u64 = 8 << 30;

#[derive(Deserialize)]
struct ModuleChoices {
    modules: Vec<ModuleChoice>,
}

#[derive(Deserialize)]
struct ModuleChoice {
    id: String,
    #[serde(default)]
    download_only: bool,
}

/// Whether the installer offers this module as a separate download on first installation.
pub fn download_only(id: &str) -> bool {
    static CHOICES: LazyLock<HashSet<String>> = LazyLock::new(|| {
        let plan: ModuleChoices = serde_json::from_str(include_str!("../../packaging/modules.json")).expect("the installer module plan");
        plan.modules.into_iter().filter(|module| module.download_only).map(|module| module.id).collect()
    });
    CHOICES.contains(id)
}

/// One version of HexRS.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// 1. A list with another number is for a later installer.
    pub format: u32,
    /// Always `hexrs`, so that nothing else that is signed with the same key can pass for a list.
    pub program: String,
    /// The system, see [`PLATFORM`].
    pub platform: String,
    /// Goes up with every list, so that an older one is known as such.
    pub serial: u64,
    /// The version, such as 5.0.1. It is also the name of its folder.
    pub version: Name,
    /// The day it was made, such as 2027-01-03.
    pub date: String,
    /// The change log, in parts such as "Better" and "Repaired".
    pub notes: Vec<Notes>,
    /// Which program a starter starts, by the name of the starter without its ending.
    pub starts: BTreeMap<String, Name>,
    /// The modules in the order in which they are shown and loaded.
    pub modules: Vec<Module>,
    /// The downloads.
    pub packs: Vec<Pack>,
}

/// A part of the change log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notes {
    /// Such as "Better".
    pub title: String,
    /// One sentence each.
    pub lines: Vec<String>,
}

/// What can be chosen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    /// The name on the command line.
    pub id: String,
    /// The name in the window.
    pub name: String,
    /// What one can do with it.
    pub about: String,
    /// Modules without which this one is of no use.
    #[serde(default)]
    pub needs: Vec<String>,
    /// It can't be left out.
    #[serde(default)]
    pub always: bool,
    /// HexRS sees it only after a restart.
    #[serde(default)]
    pub restart: bool,
    /// Its files.
    pub files: Vec<Entry>,
}

/// A file of a module.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Its place below the folder of the version, or below the chosen folder if it is a [`top`](Self::top) file.
    pub name: Name,
    /// Its bytes.
    pub size: u64,
    /// Its checksum.
    pub sha256: Digest,
    /// A small starter that stays at the same place through all versions.
    #[serde(default)]
    pub top: bool,
    /// It is a program, which Linux and macOS want to know.
    #[serde(default)]
    pub run: bool,
}

impl Entry {
    /// Where the file is below the folder of its version.
    pub(crate) fn kept(&self) -> Name {
        if self.top { Name::new(format!("{TOP}/{}", self.name)).expect("the list was checked") } else { self.name.clone() }
    }
}

/// A download. It is one zstd stream with the files one after the other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    /// The address, or a name beside the list.
    pub address: String,
    /// The bytes to load.
    pub size: u64,
    /// The checksum of the download.
    pub sha256: Digest,
    /// The files in it, by their checksums.
    pub files: Vec<Digest>,
    /// Only what changed since the file with this checksum. Whoever has that one loads this pack, all others a whole one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Digest>,
}

impl List {
    /// The module with this name.
    pub fn module(&self, id: &str) -> Option<&Module> {
        self.modules.iter().find(|module| module.id == id)
    }

    /// The files of these modules.
    pub fn entries<'a>(&'a self, modules: &'a [String]) -> impl Iterator<Item = &'a Entry> {
        self.modules.iter().filter(|module| modules.contains(&module.id)).flat_map(|module| &module.files)
    }

    /// These modules, those that are always there and those that they need, in the order of the list.
    pub fn with_needs(&self, modules: &[String]) -> Result<Vec<String>> {
        let mut wanted: BTreeSet<&str> = self.modules.iter().filter(|module| module.always).map(|module| module.id.as_str()).collect();
        let mut open: Vec<&str> = modules.iter().map(String::as_str).chain(wanted.iter().copied()).collect();
        while let Some(id) = open.pop() {
            let module = self.module(id).ok_or_else(|| Fault::UnknownModule(id.into()))?;
            wanted.insert(&module.id);
            open.extend(module.needs.iter().map(String::as_str).filter(|need| !wanted.contains(need)));
        }
        Ok(self.in_order(|id| wanted.contains(id)))
    }

    /// What is left of these modules without some, and without those that need them.
    pub fn without(&self, modules: &[String], gone: &[String]) -> Result<Vec<String>> {
        let mut gone: BTreeSet<&str> = gone.iter().map(String::as_str).collect();
        for id in &gone {
            if self.module(id).ok_or_else(|| Fault::UnknownModule((*id).into()))?.always {
                return Err(Fault::Always((*id).into()));
            }
        }
        loop {
            let more = self.modules.iter().find(|module| !gone.contains(module.id.as_str()) && module.needs.iter().any(|need| gone.contains(need.as_str())));
            match more {
                Some(module) => gone.insert(&module.id),
                None => return Ok(self.in_order(|id| modules.iter().any(|has| has == id) && !gone.contains(id))),
            };
        }
    }

    /// These modules with one more.
    pub(crate) fn in_list_order(&self, modules: &[String], more: &str) -> Vec<String> {
        self.in_order(|id| id == more || modules.iter().any(|has| has == id))
    }

    /// The size of the file with this checksum.
    pub(crate) fn size_of(&self, digest: Digest) -> u64 {
        self.modules.iter().flat_map(|module| &module.files).find(|entry| entry.sha256 == digest).map_or(0, |entry| entry.size)
    }

    fn in_order(&self, wanted: impl Fn(&str) -> bool) -> Vec<String> {
        self.modules.iter().filter(|module| wanted(&module.id)).map(|module| module.id.clone()).collect()
    }

    /// Whether an installer would take this list, and why not.
    #[cfg(feature = "make")]
    pub(crate) fn is_sound(&self) -> std::result::Result<(), String> {
        self.check(&self.platform)
    }

    /// What everything else relies on. A signature says who made the list, not that it makes sense.
    fn check(&self, platform: &str) -> std::result::Result<(), String> {
        if self.format != 1 {
            return Err(format!("it has the format {} and is for a later installer", self.format));
        }
        if self.program != "hexrs" {
            return Err("it is for another program".into());
        }
        if self.platform != platform {
            return Err(format!("it is for {} and this is {platform}", self.platform));
        }
        if self.version.as_str().contains('/') {
            return Err("its version is a path".into());
        }
        let mut ids = HashSet::new();
        for module in &self.modules {
            if module.id.is_empty() || !module.id.bytes().all(|sign| sign.is_ascii_lowercase() || sign.is_ascii_digit() || sign == b'-') {
                return Err(format!("the module {:?} has an unusual name", module.id));
            }
            // A need stands before the module that has it, so there is no circle.
            if let Some(need) = module.needs.iter().find(|need| !ids.contains(need.as_str())) {
                return Err(format!("{} requires {need}, which isn't defined before it", module.id));
            }
            if module.always && module.needs.iter().any(|need| self.module(need).is_none_or(|need| !need.always)) {
                return Err(format!("{} is always there, but not what it needs", module.id));
            }
            if !ids.insert(module.id.as_str()) {
                return Err(format!("the module {} is there twice", module.id));
            }
        }
        let (mut places, mut sizes, mut whole) = (HashSet::new(), HashMap::new(), 0_u64);
        for entry in self.modules.iter().flat_map(|module| &module.files) {
            let first = entry.name.first().to_ascii_lowercase();
            let taken = if entry.top {
                ["versions", "setup", "data", "settings"].contains(&first.as_str())
            } else {
                // Hex takes `data` and `settings` beside itself for its own, see `PortableData`.
                [TOP, "data", "settings"].contains(&first.as_str()) || first.starts_with(LIST)
            };
            if taken || Name::new(format!("{TOP}/{}", entry.name)).is_err() {
                return Err(format!("{} is a name of its own", entry.name));
            }
            if !places.insert(entry.kept().key()) {
                return Err(format!("{} is there twice", entry.name));
            }
            if sizes.insert(entry.sha256, entry.size).is_some_and(|size| size != entry.size) {
                return Err(format!("{} has two sizes", entry.name));
            }
            whole = whole.saturating_add(entry.size);
        }
        for entry in self.modules.iter().flat_map(|module| &module.files) {
            if let Some(folder) = entry.kept().folders().find(|folder| places.contains(&folder.to_ascii_lowercase())) {
                return Err(format!("{folder} is a file and a folder"));
            }
        }
        if whole > MOST || self.packs.iter().any(|pack| pack.size > MOST) {
            return Err("it is too large".into());
        }
        let mut packed: HashSet<&Digest> = HashSet::new();
        for pack in &self.packs {
            if !good_address(&pack.address) {
                return Err(format!("{:?} is no address", pack.address));
            }
            if pack.files.is_empty() || pack.files.iter().any(|file| !sizes.contains_key(file)) || (pack.from.is_some() && pack.files.len() != 1) {
                return Err(format!("{} has other files than the list", pack.address));
            }
            if pack.from.is_none() {
                packed.extend(&pack.files);
            }
        }
        if let Some(entry) = self.modules.iter().flat_map(|module| &module.files).find(|entry| !packed.contains(&entry.sha256)) {
            return Err(format!("{} has no download", entry.name));
        }
        if let Some((starter, _)) = self.starts.iter().find(|(_, program)| !places.contains(&program.key())) {
            return Err(format!("{starter} points to a missing file"));
        }
        Ok(())
    }
}

/// An address with TLS, or a plain name beside the list.
fn good_address(address: &str) -> bool {
    if cfg!(feature = "testing") && crate::source::on_this_computer(address) {
        return Name::new(crate::source::last(address)).is_ok();
    }
    match address.strip_prefix("https://") {
        Some(rest) => rest.len() > 3 && rest.bytes().all(|sign| sign.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&sign)) && Name::new(crate::source::last(address)).is_ok(),
        None => Name::new(address).is_ok_and(|name| !name.as_str().contains('/')),
    }
}

/// Whose signature counts, by the number of the list. A change of the keys takes nothing away from the lists before it, which are needed for
/// going back and repairing.
#[derive(Clone)]
pub struct Trust {
    eras: Vec<Era>,
    /// A list for another system isn't taken.
    platform: String,
}

/// From this list on until the next change these keys count.
#[derive(Clone)]
struct Era {
    from: u64,
    keys: Vec<PublicKey>,
}

impl Era {
    fn signed(&self, bytes: &[u8], signature: &Signature) -> bool {
        self.keys.iter().any(|key| key.verify(bytes, signature, false).is_ok())
    }
}

impl Trust {
    /// The keys that are built in.
    pub fn ours() -> Result<Self> {
        Self::of(&KEYS)?.and(CHANGES)
    }

    fn with(eras: Vec<Era>) -> Self {
        Self { eras, platform: PLATFORM.into() }
    }

    /// The same keys for the lists of another system, for making a release.
    #[cfg(feature = "make")]
    #[must_use]
    pub fn on(&self, platform: &str) -> Self {
        Self { platform: platform.into(), ..self.clone() }
    }

    fn of(keys: &[&str]) -> Result<Self> {
        let keys: Vec<_> = keys.iter().filter(|key| !key.is_empty()).filter_map(|key| PublicKey::from_base64(key).ok()).collect();
        if keys.is_empty() { Err(Fault::NoKey) } else { Ok(Self::with(vec![Era { from: 0, keys }])) }
    }

    /// The key that a test has just made.
    #[cfg(feature = "testing")]
    pub fn of_the_test(key: &str) -> Self {
        Self::of(&[key]).unwrap_or(Self::with(Vec::new()))
    }

    /// Takes these changes of the keys too. Each is signed with a key that counted before it. What is known already isn't replaced.
    pub(crate) fn and(&self, changes: &str) -> Result<Self> {
        let mut trust = self.clone();
        for change in parts(changes).1 {
            let (line, signature) = change.split_once('\n').ok_or(Fault::NotSigned)?;
            let line = line.trim_end();
            let words: Vec<_> = line.split(' ').collect();
            let [_, number, from, keys @ ..] = &words[..] else { return Err(Fault::NotSigned) };
            let (Ok(number), Ok(from)) = (number.parse::<usize>(), from.parse::<u64>()) else { return Err(Fault::NotSigned) };
            if number < trust.eras.len() {
                continue;
            }
            let keys = keys.iter().map(|key| PublicKey::from_base64(key)).collect::<std::result::Result<Vec<_>, _>>().map_err(|_| Fault::NotSigned)?;
            let signature = Signature::decode(signature).map_err(|_| Fault::NotSigned)?;
            if number != trust.eras.len() || keys.is_empty() || !trust.eras.last().is_some_and(|era| era.from < from && era.signed(line.as_bytes(), &signature)) {
                return Err(Fault::NotSigned);
            }
            trust.eras.push(Era { from, keys });
        }
        Ok(trust)
    }

    /// The number of the next change.
    #[cfg(feature = "make")]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn next_change(&self) -> usize {
        self.eras.len()
    }

    /// Reads a list if one of the keys has signed exactly these bytes. Nothing in them is looked at before.
    pub fn open(&self, bytes: Vec<u8>, signature: Vec<u8>) -> Result<Signed> {
        let text = std::str::from_utf8(&signature).map_err(|_| Fault::NotSigned)?;
        let trust = self.and(text)?;
        let read = Signature::decode(parts(text).0).map_err(|_| Fault::NotSigned)?;
        let signers: Vec<_> = trust.eras.iter().map(|era| era.signed(&bytes, &read)).collect();
        if !signers.contains(&true) {
            return Err(Fault::NotSigned);
        }
        let list: List = serde_json::from_slice(&bytes).map_err(|error| Fault::BadList(error.to_string()))?;
        // An old key counts only for the lists of its own time.
        if !trust.eras.iter().rposition(|era| era.from <= list.serial).is_some_and(|era| signers[era]) {
            return Err(Fault::NotSigned);
        }
        list.check(&trust.platform).map_err(Fault::BadList)?;
        Ok(Signed { list, bytes, signature })
    }
}

/// The signature in the file of a signature, and the changes of the keys behind it.
fn parts(text: &str) -> (&str, Vec<&str>) {
    let mut starts: Vec<_> = text.match_indices(CHANGE).map(|(at, _)| at).filter(|at| *at == 0 || text.as_bytes()[at - 1] == b'\n').collect();
    let first = starts.first().copied().unwrap_or(text.len());
    starts.push(text.len());
    (&text[..first], starts.windows(2).map(|pair| &text[pair[0]..pair[1]]).collect())
}

/// The line that names new keys and has to be signed with an old one.
#[cfg(feature = "make")]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn change(number: usize, from: u64, keys: &[String]) -> String {
    format!("{CHANGE}{number} {from} {}", keys.join(" "))
}

/// A list whose signature was checked. Nothing is loaded, unpacked or deleted without one, and only [`Trust::open`] makes it.
#[derive(Clone, Debug)]
pub struct Signed {
    list: List,
    bytes: Vec<u8>,
    signature: Vec<u8>,
}

impl Signed {
    /// What it says.
    pub fn list(&self) -> &List {
        &self.list
    }

    /// The bytes that were signed.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The signature beside them.
    pub fn signature(&self) -> &[u8] {
        &self.signature
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> Entry {
        Entry { name: Name::new(name).unwrap(), size: 3, sha256: Digest::of(name.as_bytes()), top: false, run: false }
    }

    fn module(id: &str, needs: &[&str], files: &[&str]) -> Module {
        let needs = needs.iter().map(|need| (*need).to_owned()).collect();
        Module { id: id.into(), name: id.into(), about: String::new(), needs, always: id == "hexrs", restart: false, files: files.iter().map(|name| entry(name)).collect() }
    }

    fn list() -> List {
        let modules = vec![module("hexrs", &[], &["hex-ide.exe"]), module("hidl", &[], &["hidl.exe"]), module("engine", &["hidl"], &["player.exe", "a/b.dll"]), module("browser", &["engine"], &["web/x.js"])];
        let files = modules.iter().flat_map(|module| &module.files).map(|entry| entry.sha256).collect();
        let packs = vec![Pack { address: "all.zst".into(), size: 5, sha256: Digest::of(b"all"), files, from: None }];
        List { format: 1, program: "hexrs".into(), platform: PLATFORM.into(), serial: 4, version: Name::new("5.0.1").unwrap(), date: "2027-01-03".into(), notes: vec![], starts: BTreeMap::from([("hex".into(), Name::new("hex-ide.exe").unwrap())]), modules, packs }
    }

    fn ids(text: &[&str]) -> Vec<String> {
        text.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn a_module_brings_along_what_it_needs_and_takes_along_what_needs_it() {
        let list = list();
        assert_eq!(list.with_needs(&ids(&["browser"])).unwrap(), ids(&["hexrs", "hidl", "engine", "browser"]));
        assert_eq!(list.with_needs(&[]).unwrap(), ids(&["hexrs"]));
        let all = ids(&["hexrs", "hidl", "engine", "browser"]);
        assert_eq!(list.without(&all, &ids(&["hidl"])).unwrap(), ids(&["hexrs"]));
        assert_eq!(list.without(&all, &ids(&["browser"])).unwrap(), ids(&["hexrs", "hidl", "engine"]));
        assert!(matches!(list.without(&all, &ids(&["hexrs"])), Err(Fault::Always(_))));
        assert!(matches!(list.with_needs(&ids(&["nature"])), Err(Fault::UnknownModule(_))));
    }

    #[test]
    fn a_list_that_makes_no_sense_is_refused_although_it_may_be_signed() {
        list().check(PLATFORM).unwrap();
        type Bad = (&'static str, fn(&mut List));
        let bad: [Bad; 20] = [
            ("later format", |list| list.format = 2),
            ("other program", |list| list.program = "other".into()),
            ("other system", |list| list.platform = "amiga".into()),
            ("version is a path", |list| list.version = Name::new("a/b").unwrap()),
            ("module twice", |list| list.modules[1].id = "hexrs".into()),
            ("need that isn't there", |list| list.modules[1].needs = vec!["nature".into()]),
            ("need in a circle", |list| list.modules[1].needs = vec!["browser".into()]),
            ("always without its need", |list| list.modules[2].always = true),
            ("file twice", |list| list.modules[1].files[0].name = Name::new("HEX-IDE.exe").unwrap()),
            ("file is a folder", |list| list.modules[1].files[0].name = Name::new("A").unwrap()),
            ("name of the list", |list| list.modules[1].files[0].name = Name::new(SIGNATURE).unwrap()),
            ("folder of the settings", |list| list.modules[1].files[0].name = Name::new("data/settings.hor").unwrap()),
            ("folder of the versions", |list| (list.modules[1].files[0].top, list.modules[1].files[0].name) = (true, Name::new("Versions/x").unwrap())),
            ("two sizes", |list| (list.modules[1].files[0].sha256, list.modules[1].files[0].size) = (list.modules[0].files[0].sha256, 9)),
            ("no download", |list| list.packs[0].files.truncate(1)),
            ("only a change to load", |list| (list.packs[0].from, list.packs[0].files) = (Some(Digest::of(b"")), vec![list.modules[0].files[0].sha256])),
            ("address without TLS", |list| list.packs[0].address = "http://example.com/all.zst".into()),
            ("address leads out", |list| list.packs[0].address = "../all.zst".into()),
            ("too large", |list| list.modules[0].files[0].size = u64::MAX),
            ("starts nothing", |list| drop(list.starts.insert("hidl".into(), Name::new("nothing.exe").unwrap()))),
        ];
        for (what, spoil) in bad {
            let mut list = list();
            spoil(&mut list);
            assert!(list.check(PLATFORM).is_err(), "{what} went through");
        }
    }

    /// The keys of a time, and how one of them signs.
    #[cfg(feature = "make")]
    struct Pair(minisign::KeyPair);

    #[cfg(feature = "make")]
    impl Pair {
        fn new() -> Self {
            Self(minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap())
        }

        fn public(&self) -> String {
            self.0.pk.to_base64()
        }

        fn sign(&self, bytes: &[u8]) -> String {
            minisign::sign(None, &self.0.sk, bytes, Some("Hex"), None).unwrap().into_string()
        }

        fn names(&self, number: usize, from: u64, next: &Self) -> String {
            let line = change(number, from, &[next.public()]);
            let signature = self.sign(line.as_bytes());
            format!("{line}\n{signature}")
        }
    }

    #[test]
    #[cfg(feature = "make")]
    fn new_keys_come_with_an_ordinary_update() {
        let [first, spare, second, third, thief] = std::array::from_fn(|_| Pair::new());
        let trust = Trust::of(&[&first.public(), &spare.public()]).unwrap();
        let open = |trust: &Trust, serial: u64, by: &Pair, changes: &str| {
            let bytes = serde_json::to_vec(&List { serial, ..list() }).unwrap();
            let signature = by.sign(&bytes) + changes;
            trust.open(bytes, signature.into_bytes())
        };
        // The spare one is as good as the other for naming the next.
        let one = spare.names(1, 5, &second);
        let two = one.clone() + &second.names(2, 8, &third);
        for (serial, by, changes) in [(4, &first, ""), (4, &first, &*one), (5, &second, &*one), (7, &second, &*two), (8, &third, &*two), (900, &third, &*two)] {
            open(&trust, serial, by, changes).unwrap_or_else(|fault| panic!("{serial}: {fault}"));
        }
        for (what, serial, by, changes) in [
            ("a new key that nobody names", 5, &second, ""),
            ("an old key after the change", 5, &first, &*one),
            ("a new key before its time", 4, &second, &*one),
            ("a stranger who names a key", 5, &thief, &*thief.names(1, 5, &thief)),
            ("a stranger behind a real change", 9, &thief, &*(one.clone() + &thief.names(2, 8, &thief))),
            ("the second change alone", 8, &third, &*second.names(2, 8, &third)),
            ("a change that goes back", 5, &third, &*(one.clone() + &second.names(2, 5, &third))),
            ("a changed line", 5, &second, &*one.replace("hexrs-keys 1 5", "hexrs-keys 1 4")),
            ("half a line", 5, &second, "hexrs-keys 1 5"),
        ] {
            assert!(matches!(open(&trust, serial, by, changes), Err(Fault::NotSigned)), "{what} went through");
        }
        // Whoever has the change built in can't be talked out of it.
        let later = trust.and(&one).unwrap();
        assert_eq!(later.next_change(), 2);
        assert!(open(&later, 6, &first, "").is_err() && open(&later, 6, &thief, &first.names(1, 6, &thief)).is_err());
        open(&later, 4, &first, "").unwrap();
        open(&later, 6, &second, "").unwrap();
        // The file still is one that `minisign` can check.
        Signature::decode(&(first.sign(b"list") + &two)).unwrap();
    }

    #[test]
    fn without_a_key_no_list_is_taken() {
        assert!(matches!(Trust::of(&["", "no key"]), Err(Fault::NoKey)));
        // Either no key is built in yet, or both are and everything that changed them since is signed.
        match Trust::ours() {
            Ok(trust) => assert_eq!(trust.eras[0].keys.len(), KEYS.len()),
            Err(fault) => assert!(matches!(fault, Fault::NoKey) && KEYS == ["", ""] && CHANGES.is_empty()),
        }
    }
}
