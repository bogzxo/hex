//! Puts a release together, for `hexrs-pack`. It finds the files of each module, reads the change log and writes the list. After somebody
//! has signed that, it makes the installers and the package for an earlier Hex. It sends nothing.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::list::{LIST, List, Module, Notes, PLATFORM, Signed, Trust};
use crate::make::{Item, Recipe, make, may_be_the_latest, package, tag};
use crate::names::{Digest, Name};
use crate::overview::load_of;
use crate::source::{Source, bundle_modules, last};


/// The folder with the releases. Each has its downloads below its tag.
pub const RELEASES: &str = "https://github.com/bogzxo/hex/releases/download";

/// The systems that a release is made for. All of them are packed and signed on one computer.
pub const PLATFORMS: [&str; 3] = [WINDOWS, MACOS, LINUX];
const WINDOWS: &str = "windows-x64";
const MACOS: &str = "macos-arm64";
const LINUX: &str = "linux-x64";

/// The name of the list for a system as it is published. Its signature has `.minisig` behind the name.
pub fn published(platform: &str) -> String {
    if platform == WINDOWS { format!("hexrs-{platform}.json") } else { format!("hexrs-files-{platform}.json") }
}

/// The name of the small file in which a Hex without an installer looks for its update, see `updates/own.rs` of Hex.
pub fn version_file(platform: &str) -> String {
    format!("hexrs-{platform}.json")
}

/// The list in a folder that is published. There is only one in each.
pub(crate) fn list_in(to: &Path) -> io::Result<PathBuf> {
    let mut there = PLATFORMS.iter().map(|platform| to.join(published(platform))).filter(|path| path.is_file());
    match (there.next(), there.next()) {
        (Some(path), None) => Ok(path),
        _ => refused(format!("{} needs exactly one list", to.display())),
    }
}

/// For so many versions before only what changed is packed too.
const PATCHES: usize = 2;

/// `packaging/modules.json`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    #[serde(rename = "about")]
    _about: String,
    starts: BTreeMap<String, Name>,
    modules: Vec<Part>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    id: String,
    name: String,
    about: String,
    #[serde(default)]
    needs: Vec<String>,
    #[serde(default)]
    always: bool,
    #[serde(default)]
    restart: bool,
    #[serde(default)]
    download_only: bool,
    credits: Option<Name>,
    files: Vec<Wanted>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    from: Name,
    to: Option<Name>,
    #[serde(default)]
    top: bool,
    /// Only for these systems, or for all if it isn't there.
    #[serde(default)]
    on: Vec<String>,
}

impl Plan {
    fn read(path: &Path) -> io::Result<Self> {
        let text = at(path, fs::read_to_string(path))?;
        at(path, serde_json::from_str(&text).map_err(io::Error::from))
    }

    fn included<'a>(&self, modules: impl IntoIterator<Item = (&'a str, bool, &'a [String])>) -> io::Result<Vec<String>> {
        let downloads: HashSet<_> = self.modules.iter().filter(|part| part.download_only).map(|part| part.id.as_str()).collect();
        let mut included = Vec::new();
        for (id, always, needs) in modules {
            if downloads.contains(id) {
                if always {
                    return refused(format!("{id} is always installed and cannot be download only"));
                }
            } else {
                if let Some(need) = needs.iter().find(|need| downloads.contains(need.as_str())) {
                    return refused(format!("{id} needs {need}, which cannot be download only"));
                }
                included.push(id.to_owned());
            }
        }
        Ok(included)
    }

    /// What it says for one system. Programs have the names that they have on Windows, and elsewhere no `.exe`.
    fn on(mut self, platform: &str) -> io::Result<Self> {
        let system = match platform {
            WINDOWS => "Windows",
            MACOS => "macOS",
            _ => "Linux",
        };
        let name = |name: &mut Name| -> io::Result<()> {
            if let Some(short) = name.as_str().strip_suffix(".exe").filter(|_| platform != WINDOWS) {
                *name = Name::new(short).or_else(refused)?;
            }
            Ok(())
        };
        self.starts.values_mut().try_for_each(name)?;
        for part in &mut self.modules {
            part.about = part.about.replace("{system}", system);
            if let Some(unknown) = part.files.iter().flat_map(|wanted| &wanted.on).find(|on| !PLATFORMS.contains(&on.as_str())) {
                return refused(format!("{unknown} isn't a system that a release is made for"));
            }
            part.files.retain(|wanted| wanted.on.is_empty() || wanted.on.iter().any(|on| on == platform));
            for wanted in &mut part.files {
                name(&mut wanted.from)?;
                wanted.to.iter_mut().try_for_each(name)?;
            }
        }
        Ok(self)
    }
}

/// What `hexrs-pack list` is told.
pub struct Order {
    /// The system, one of [`PLATFORMS`].
    pub platform: String,
    /// `packaging/modules.json`.
    pub plan: PathBuf,
    /// `CHANGELOG.md`.
    pub changes: PathBuf,
    /// Where the downloads will be, such as [`RELEASES`] with the tag behind it. Without it they are beside the list.
    pub address: Option<String>,
    /// The version.
    pub version: Name,
    /// The day, such as 2027-01-03.
    pub date: String,
    /// The folders in which the files are. The first that has one counts.
    pub files: Vec<PathBuf>,
    /// Here the files of each version are kept, from which the next one packs only what changed.
    pub kept: PathBuf,
    /// The folder that is published, empty until now.
    pub to: PathBuf,
    /// 1 to 19. More is smaller and slower.
    pub level: i32,
}

pub(crate) fn refused<T>(why: impl Into<String>) -> io::Result<T> {
    Err(io::Error::new(io::ErrorKind::InvalidInput, why.into()))
}

/// Says which file it was.
pub(crate) fn at<T>(path: &Path, result: io::Result<T>) -> io::Result<T> {
    result.map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
}

/// Packs everything and writes the list without its signature.
pub fn list(order: &Order) -> io::Result<List> {
    if !PLATFORMS.contains(&order.platform.as_str()) {
        return refused(format!("{} isn't one of {}", order.platform, PLATFORMS.join(", ")));
    }
    if tag(&order.version).is_none() {
        return refused(format!("{} isn't three plain numbers", order.version));
    }
    if !is_day(&order.date) {
        return refused(format!("{} isn't a day such as 2027-01-03", order.date));
    }
    if fs::read_dir(&order.to).is_ok_and(|mut inside| inside.next().is_some()) {
        return refused(format!("{} isn't empty", order.to.display()));
    }
    let kept = order.kept.join(order.version.as_str());
    if kept.exists() {
        return refused(format!("{} is there already. If this version was never published, delete that folder", kept.display()));
    }
    let mut older = older(&order.kept)?;
    let serial = older.first().map_or(1, |(list, _)| list.serial + 1);
    if let Some((other, _)) = older.iter().find(|(list, _)| list.platform != order.platform) {
        return refused(format!("{} has versions for {}", order.kept.display(), other.platform));
    }
    older.truncate(PATCHES);
    let plan = Plan::read(&order.plan)?.on(&order.platform)?;
    plan.included(plan.modules.iter().map(|part| (part.id.as_str(), part.always, part.needs.as_slice())))?;
    let mut modules = Vec::new();
    let mut credit_files = Vec::new();
    let mut taken = HashSet::new();
    for part in plan.modules {
        let mut items = Vec::new();
        for wanted in &part.files {
            for item in find(wanted, &order.files, order.platform == WINDOWS)? {
                if !taken.insert((item.top, item.name.key())) {
                    return refused(format!("{} is in the release twice", item.name));
                }
                items.push(item);
            }
        }
        let Part { id, name, about, needs, always, restart, credits, .. } = part;
        credit_files.push(credits);
        modules.push((Module { id, name, about, needs, always, restart, files: vec![] }, items));
    }
    if credit_files.iter().any(Option::is_some) {
        let notice = modules.iter().flat_map(|(_, items)| items).find(|item| {
            !item.top && item.name.as_str() == "THIRD_PARTY.md"
        }).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "THIRD_PARTY.md is needed for module credits"))?;
        let notices = at(&notice.from, fs::read_to_string(&notice.from))?;
        for ((_, items), credits) in modules.iter().zip(credit_files) {
            if let Some(credits) = credits {
                crate::credits::check(&credits, items, Some(&notices))?;
            }
        }
    }
    if order.platform == WINDOWS {
        has_compiler(&modules)?;
    }
    let notes = notes(&at(&order.changes, fs::read_to_string(&order.changes))?, order.version.as_str())?;
    let files: Vec<_> = modules.iter().flat_map(|(_, items)| items).map(|item| (item.name.clone(), item.top, item.from.clone())).collect();
    let recipe = Recipe { platform: order.platform.clone(), serial, version: order.version.clone(), date: order.date.clone(), notes, starts: plan.starts, modules, level: order.level };
    let mut list = make(recipe, &older, &order.to)?;
    if let Some(address) = &order.address {
        list.packs.iter_mut().for_each(|pack| pack.address = format!("{}/{}", address.trim_end_matches('/'), pack.address));
    }
    list.is_sound().or_else(refused)?;
    let bytes = serde_json::to_vec(&list)?;
    #[cfg(windows)]
    for (_, _, from) in &files {
        crate::keys::nothing_secret(from, None)?;
    }
    // What was packed is kept as it is installed. The list goes last, so that half a folder doesn't count.
    for (name, top, from) in files {
        let place = if top { Name::new(format!("top/{name}")).or_else(refused)? } else { name }.under(&kept);
        fs::create_dir_all(place.parent().expect("a folder"))?;
        at(&place, fs::copy(from, &place))?;
    }
    fs::write(kept.join(LIST), &bytes)?;
    fs::write(order.to.join(published(&order.platform)), bytes)?;
    Ok(list)
}

/// Whether the downloads of a list have an address that everybody can reach.
pub(crate) fn is_public(list: &List) -> bool {
    list.packs.iter().any(|pack| pack.address.contains("://"))
}

/// What stands in the signature of a list and is signed as well, so that the signature of a trial can't pass for one of a release.
pub(crate) fn comment(list: &List) -> String {
    format!("Hex {}, list {}{}", list.version, list.serial, if is_public(list) { "" } else { ", trial" })
}

/// The number of the newest list that is kept.
#[cfg(windows)]
pub(crate) fn newest(kept: &Path) -> io::Result<Option<u64>> {
    Ok(older(kept)?.first().map(|(list, _)| list.serial))
}

/// The DirectX shader compiler with the terms that it may be passed on under. Hex puts all three beside a 3D game that it publishes, from
/// beside the player.
const COMPILER: [&str; 3] = ["dxcompiler.dll", "LICENSE.rtf", "ThirdPartyNotices.rtf"];
/// The programs that draw in 3D. A new one is found by the name of the compiler in it.
const DRAW: [&str; 2] = ["hex-ide.exe", "horizon-player.exe"];

/// Refuses a release in which a program that draws in 3D hasn't got the shader compiler beside itself. It would start without it, but then
/// it compiles its shaders for minutes. The compiler has to come with every choice of modules that has the program.
fn has_compiler(modules: &[(Module, Vec<Item>)]) -> io::Result<()> {
    let part = |id: &str| modules.iter().find(|(module, _)| module.id == id);
    for (module, items) in modules {
        for item in items.iter().filter(|item| item.run) {
            let name = item.name.as_str().rsplit('/').next().unwrap_or_default();
            // The installer draws only in 2D, and that never asks for the compiler.
            let draws = DRAW.contains(&name) || (name != "HexRS-Setup.exe" && at(&item.from, fs::read(&item.from))?.windows(COMPILER[0].len()).any(|part| part == COMPILER[0].as_bytes()));
            if !draws {
                continue;
            }
            let mut there = HashSet::new();
            let mut open: Vec<_> = modules.iter().filter(|(other, _)| other.always || other.id == module.id).collect();
            while let Some((module, items)) = open.pop() {
                there.extend(items.iter().filter(|item| !item.top).map(|item| item.name.key()));
                open.extend(module.needs.iter().filter_map(|need| part(need)));
            }
            let folder = &item.name.as_str()[..item.name.as_str().len() - name.len()];
            if let Some(missing) = COMPILER.iter().find(|file| item.top || !there.contains(&format!("{folder}{file}").to_lowercase())) {
                return refused(format!("{missing} isn't beside {} in every installation that has it", item.name));
            }
        }
    }
    Ok(())
}

/// The versions that are kept, the newest first.
fn older(kept: &Path) -> io::Result<Vec<(List, PathBuf)>> {
    let mut older = Vec::new();
    if kept.is_dir() {
        for entry in fs::read_dir(kept)? {
            let folder = entry?.path();
            let path = folder.join(LIST);
            if path.is_file() {
                older.push((serde_json::from_slice::<List>(&fs::read(&path)?).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {error}", path.display())))?, folder));
            }
        }
    }
    older.sort_by_key(|(list, _)| std::cmp::Reverse(list.serial));
    Ok(older)
}

/// The file, or every file of the folder, in the first of these folders that has it.
fn find(wanted: &Wanted, folders: &[PathBuf], is_windows: bool) -> io::Result<Vec<Item>> {
    let Some(from) = folders.iter().map(|folder| wanted.from.under(folder)).find(|path| path.exists()) else {
        return refused(format!("{} is in none of the folders", wanted.from));
    };
    let to = wanted.to.as_ref().unwrap_or(&wanted.from);
    items_at(from, to, wanted.top, is_windows)
}

/// Checks the credits of a single unpacked module before it is staged for a release.
pub fn check_credits(folder: &Path) -> io::Result<()> {
    if !folder.is_dir() {
        return refused(format!("{} isn't a module folder", folder.display()));
    }
    let root = Name::new("module").or_else(refused)?;
    let credits = Name::new(format!("{root}/{}", crate::credits::CREDITS)).or_else(refused)?;
    let items = items_at(folder.to_path_buf(), &root, false, cfg!(windows))?;
    crate::credits::check(&credits, &items, None)
}

fn items_at(from: PathBuf, to: &Name, top: bool, is_windows: bool) -> io::Result<Vec<Item>> {
    let item = |name: Name, from: PathBuf| -> io::Result<Item> {
        let run = if is_windows { name.key().ends_with(".exe") } else { is_program(&from)? };
        Ok(Item { run, name, from, top })
    };
    if from.is_file() {
        return Ok(vec![item(to.clone(), from)?]);
    }
    let (mut items, mut open) = (Vec::new(), vec![(to.to_string(), from.clone())]);
    while let Some((name, folder)) = open.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let (kind, name) = (entry.file_type()?, format!("{name}/{}", entry.file_name().to_string_lossy()));
            // A game that was played in the source tree has its cache and its settings there.
            if entry.file_name().to_string_lossy().starts_with('.') {
                return refused(format!("{} doesn't belong into a release", entry.path().display()));
            }
            if kind.is_dir() {
                open.push((name, entry.path()));
            } else if kind.is_file() {
                items.push(item(Name::new(name).or_else(refused)?, entry.path())?);
            } else {
                return refused(format!("{} is a link", entry.path().display()));
            }
        }
    }
    if items.is_empty() {
        return refused(format!("{} is empty", from.display()));
    }
    // The same release is the same list, whatever order the disk has.
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(items)
}

/// Whether macOS or Linux can run this file, by how it begins. This computer may be another one, where the file has lost its rights.
fn is_program(path: &Path) -> io::Result<bool> {
    let mut start = Vec::new();
    at(path, fs::File::open(path).and_then(|file| file.take(4).read_to_end(&mut start)))?;
    Ok(start.starts_with(b"#!") || start == *b"\x7fELF" || start == [0xcf, 0xfa, 0xed, 0xfe])
}

pub(crate) fn is_day(text: &str) -> bool {
    let parts: Vec<_> = text.split('-').map(|part| (part.len(), part.parse::<u32>().unwrap_or(0))).collect();
    matches!(parts[..], [(4, 2026..), (2, 1..=12), (2, 1..=31)])
}

/// What is new in this version. Its heading is `## HexRS 5.0, release 18`, where the last number may be left out if it is 0, and below it
/// each `###` is a part with one line for each change.
fn notes(changes: &str, version: &str) -> io::Result<Vec<Notes>> {
    let short = version.strip_suffix(".0").unwrap_or(version);
    let is_it = |line: &str| line.strip_prefix("## HexRS ").and_then(|rest| rest.split([',', ' ']).next()).is_some_and(|named| named == version || named == short);
    let mut notes: Vec<Notes> = Vec::new();
    for line in changes.lines().skip_while(|line| !is_it(line)).skip(1).take_while(|line| !line.starts_with("## ")) {
        if let Some(title) = line.strip_prefix("### ") {
            notes.push(Notes { title: title.trim().into(), lines: vec![] });
        } else if let Some(change) = line.strip_prefix("- ") {
            // The window shows plain text.
            let Some(part) = notes.last_mut() else { return refused(format!("a change of {version} stands before the first heading")) };
            part.lines.push(change.replace("**", "").replace('`', "").trim().into());
        }
    }
    notes.retain(|part| !part.lines.is_empty());
    if notes.is_empty() { refused(format!("the change log says nothing about {version}")) } else { Ok(notes) }
}

/// Refuses an installer that takes a key from a test, or that doesn't know ours. Neither may ever be published.
fn is_for_the_public(installer: &Path) -> io::Result<()> {
    let bytes = at(installer, fs::read(installer))?;
    let has = |text: &str| bytes.windows(text.len()).any(|part| part == text.as_bytes());
    // It is put together here, so that this program doesn't have it in it.
    if has(&["HEXRS", "TEST", "KEY"].join("_")) {
        return refused(format!("{} was built for tests and takes any key", installer.display()));
    }
    let keys: Vec<_> = crate::list::KEYS.iter().filter(|key| !key.is_empty()).collect();
    if keys.is_empty() || !keys.iter().all(|key| has(key)) {
        return refused(format!("{} doesn't have our key in it, see packaging/RELEASE.md", installer.display()));
    }
    Ok(())
}

/// The small file with the version for a Hex without an installer. It names our installer, which that Hex can load and open.
#[derive(Serialize)]
struct Version<'a> {
    program: &'a str,
    platform: &'a str,
    version: &'a Name,
    installer: Loads,
}

#[derive(Serialize)]
struct Loads {
    name: String,
    size: u64,
    sha256: Digest,
    /// What it loads for a whole Hex.
    load: u64,
}

/// Checks the signature and every download and makes what somebody loads by hand: the installer, the one for installing without a network,
/// and on Windows the package for an earlier Hex. Everything in the folder can be published then. On macOS and Linux the file with the version
/// still has to be signed. The image for a Mac is made on a Mac, see `packaging/macos_app.sh`.
pub fn finish(plan: &Path, to: &Path, installer: &Path, starter: Option<&Path>, trust: &Trust) -> io::Result<Signed> {
    let plan = Plan::read(plan)?;
    let path = list_in(to)?;
    let platform = PLATFORMS.into_iter().find(|platform| path.ends_with(published(platform))).unwrap_or(PLATFORM);
    let signed = Source::Folder(path).list(&trust.on(platform)).or_else(|fault| refused(fault.to_string()))?;
    let list = signed.list();
    let included = plan.included(list.modules.iter().map(|module| (module.id.as_str(), module.always, module.needs.as_slice())))?;
    let version = &list.version;
    for pack in &list.packs {
        let path = to.join(last(&pack.address));
        if Digest::of(&at(&path, fs::read(&path))?) != pack.sha256 {
            return refused(format!("{} isn't what was packed", path.display()));
        }
    }
    // The installer that is loaded is the one that is installed, or it would replace itself at once.
    let program = list.starts.get("HexRS-Setup").and_then(|name| list.modules.iter().flat_map(|module| &module.files).find(|entry| !entry.top && entry.name == *name));
    let Some(program) = program.filter(|entry| fs::read(installer).is_ok_and(|bytes| Digest::of(&bytes) == entry.sha256)) else {
        return refused(format!("{} isn't the installer of {version}", installer.display()));
    };
    if is_public(list) {
        is_for_the_public(installer)?;
        let read = std::str::from_utf8(signed.signature()).ok().and_then(|text| minisign_verify::Signature::decode(text).ok());
        if read.is_none_or(|read| read.trusted_comment() != comment(list)) {
            return refused("the list wasn't signed for a release, see packaging/RELEASE.md");
        }
    }
    let name = if platform == WINDOWS { "HexRS-Setup.exe".into() } else { format!("HexRS-Setup-{platform}") };
    fs::copy(installer, to.join(&name))?;
    if platform == WINDOWS {
        let offline = offline(&signed, installer, to, &format!("HexRS-{version}-offline.exe"), &included)?;
        package(&offline, starter.map_or_else(|| refused("the starter is missing"), Ok)?, to)?;
        may_be_the_latest(version, to)?;
        return Ok(signed);
    }
    // Something behind the end of a program for macOS makes its signature invalid, and then it doesn't start.
    if platform == LINUX {
        offline(&signed, installer, to, &format!("HexRS-{version}-offline-{platform}"), &included)?;
        archive(installer, &to.join(format!("HexRS-{version}-{platform}.tar.gz")))?;
    }
    let installer = Loads { name, size: program.size, sha256: program.sha256, load: load_of(list, &included) };
    fs::write(to.join(version_file(platform)), serde_json::to_vec(&Version { program: "hexrs", platform, version, installer })?)?;
    Ok(signed)
}

/// The installer with the downloads of the modules that are included.
fn offline(signed: &Signed, installer: &Path, to: &Path, name: &str, included: &[String]) -> io::Result<PathBuf> {
    let offline = to.join(name);
    let _ = fs::remove_file(&offline);
    fs::copy(installer, &offline)?;
    bundle_modules(signed, to, &offline, included)?;
    Ok(offline)
}

/// The installer in an archive that keeps its right to be run, which a download by a browser loses.
fn archive(installer: &Path, to: &Path) -> io::Result<()> {
    let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(fs::File::create(to)?, flate2::Compression::best()));
    let mut about = tar::Header::new_gnu();
    about.set_size(fs::metadata(installer)?.len());
    about.set_mode(0o755);
    about.set_cksum();
    archive.append_data(&mut about, "HexRS-Setup", fs::File::open(installer)?)?;
    archive.into_inner()?.finish()?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_change_log_is_read_for_one_version() {
        let log = "# Change log\n\n## HexRS 5.0.1\n\n### Repaired\n\n- One.\n\n## HexRS 5.0, release 18\n\n### First\n\n- **Hex has `hex`,** and more.\n- Two.\n\n### Empty\n\n## Release 17\n\n### New\n\n- Old.\n";
        let part = |title: &str, lines: &[&str]| Notes { title: title.into(), lines: lines.iter().map(|line| (*line).into()).collect() };
        assert_eq!(notes(log, "5.0.0").unwrap(), [part("First", &["Hex has hex, and more.", "Two."])]);
        assert_eq!(notes(log, "5.0.1").unwrap(), [part("Repaired", &["One."])]);
        for missing in ["5.0", "5.0.2", "17", "5"] {
            assert!(missing == "5.0" || notes(log, missing).is_err(), "{missing}");
        }
    }

    #[test]
    fn a_day_is_a_day() {
        assert!(is_day("2027-01-03"));
        for bad in ["", "2027-1-3", "03.01.2027", "2027-13-01", "2027-00-10", "2027-01-32", "2027-01-03-1"] {
            assert!(!is_day(bad), "{bad}");
        }
    }

    const PACKAGING: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../packaging");

    fn write(build: &Path, name: &str) {
        let path = build.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, name).unwrap();
    }

    /// The files that are the same on every system.
    const PLAIN: [&str; 13] = ["Assets/hex/extensions/todo/extension.json", "licences/HexRS.txt", "LICENSE", "THIRD_PARTY.md", "skills/hidl/SKILL.md", "skills/horizon-games/SKILL.md", "grounds/grass.jpg", "targets/web/horizon-page.js", "samples/super_solstice/project.hor", "forest_sample/project.hor", "bistro/project.hor", "clothes/scarf/shape.glb", "characters/woman/models/body.glb"];

    fn module_credits(build: &Path) {
        let works = [("packaging/credits/bistro.json", "project.hor", "MIT", Some("LICENSE")), ("clothes/credits.json", "scarf", "CC0-1.0", None), ("characters/credits.json", "woman", "CC0-1.0", None)];
        for (name, covers, license, text) in works {
            write(build, name);
            let credits = serde_json::json!({
                "about": "Sample release test",
                "works": [{ "name": covers, "files": [covers], "by": "Hex", "license": license, "text": text, "ours": true }],
            });
            fs::write(build.join(name), serde_json::to_vec(&credits).unwrap()).unwrap();
        }
    }

    /// A small file for each that a build makes.
    fn build(folder: &Path) -> PathBuf {
        let build = folder.join("build");
        let files = ["hex-ide.exe", "hexrs-setup-window.exe", "hexrs-start.exe", "hexrs-start-window.exe", "hidl.exe", "horizon-app.exe", "horizon-player.exe", "dxcompiler.dll", "LICENSE.rtf", "ThirdPartyNotices.rtf", "shaders.dxil"];
        files.iter().chain(&PLAIN).for_each(|name| write(&build, name));
        module_credits(&build);
        build
    }

    /// The same plan makes the lists for macOS and Linux, on any computer.
    #[test]
    fn a_release_is_packed_for_the_other_systems_too() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join(name);
        fs::write(place("changes.md"), "## HexRS 5.2\n### New\n- One.\n").unwrap();
        for (platform, start, app) in [(LINUX, &b"\x7fELF"[..], false), (MACOS, &[0xcf, 0xfa, 0xed, 0xfe], true)] {
            let build = place(platform);
            let program = |name: &str| {
                write(&build, name);
                fs::write(build.join(name), [start, name.as_bytes()].concat()).unwrap();
            };
            ["hex-ide", "hexrs-setup-window", "hexrs-start-window", "hexrs-start", "hidl", "horizon-app", "horizon-player"].map(program);
            if app {
                program("HexRS.app/Contents/MacOS/HexRS");
                write(&build, "HexRS.app/Contents/Info.plist");
            }
            PLAIN.iter().for_each(|name| write(&build, name));
            module_credits(&build);
            let order = |kept: &str, to: &str, platform: &str, version: &str| Order {
                platform: platform.into(),
                plan: Path::new(PACKAGING).join("modules.json"),
                changes: place("changes.md"),
                version: Name::new(version).unwrap(),
                date: "2027-01-20".into(),
                address: None,
                files: vec![build.clone()],
                kept: build.join("..").join(kept),
                to: place(to),
                level: 1,
            };
            let to = format!("{platform}-to");
            let made = list(&order(&format!("{platform}-kept"), &to, platform, "5.2.0")).unwrap();
            assert_eq!((made.platform.as_str(), made.starts["HexRS"].as_str(), made.modules.len()), (platform, "hex-ide", 10));
            check_sample_modules(&made);
            assert!(place(&to).join(format!("hexrs-files-{platform}.json")).is_file());
            let mut programs: Vec<_> = made.modules.iter().flat_map(|module| &module.files).filter(|entry| entry.run).map(|entry| entry.kept().to_string()).collect();
            programs.sort();
            let starter = if app { "top/HexRS.app/Contents/MacOS/HexRS" } else { "top/HexRS" };
            let mut wanted = ["HexRS-Setup", "hex-ide", "hidl", "horizon-app", "horizon-player", starter, "top/HexRS-Setup", "top/bin/hex", "top/bin/hidl"];
            wanted.sort_unstable();
            assert_eq!(programs, wanted);
            assert!(made.modules.iter().any(|module| module.about.ends_with(if app { "for macOS" } else { "for Linux" })));
            let mixed = list(&order(&format!("{platform}-kept"), "mixed", if app { LINUX } else { MACOS }, "5.2.1"));
            assert!(mixed.unwrap_err().to_string().contains("has versions for"));
            assert!(list(&order("new", "new", "amiga", "5.2.0")).is_err());
        }
    }

    /// What the repository says about the modules.
    #[test]
    fn the_modules_of_the_repository_make_a_release() {
        let folder = tempfile::tempdir().unwrap();
        let build = build(folder.path());
        let order = |version: &str, to: &str| Order {
            platform: WINDOWS.into(),
            plan: Path::new(PACKAGING).join("modules.json"),
            changes: folder.path().join("changes.md"),
            version: Name::new(version).unwrap(),
            date: "2027-01-03".into(),
            address: None,
            files: vec![folder.path().join("nowhere"), build.clone()],
            kept: folder.path().join("kept"),
            to: folder.path().join(to),
            level: 1,
        };
        fs::write(folder.path().join("changes.md"), "## HexRS 5.0.2\n### New\n- Three.\n## HexRS 5.0.1\n### New\n- Two.\n## HexRS 5.0\n### New\n- One.\n").unwrap();
        let first = list(&order("5.0.0", "a")).unwrap();
        assert_eq!((first.serial, first.modules.len()), (1, 10));
        check_sample_modules(&first);
        has_only_what_5_0_0_reads(&folder.path().join("a").join(published(WINDOWS)));
        assert!(folder.path().join("kept/5.0.0/top/bin/hex.exe").is_file() && folder.path().join("a").join(published(WINDOWS)).is_file());
        assert!(list(&order("5.0.0", "b")).unwrap_err().to_string().contains("there already"));
        assert!(list(&order("5.0.1", "a")).unwrap_err().to_string().contains("isn't empty"));
        assert!(list(&order("5.0", "b")).is_err());
        assert_eq!(list(&order("5.0.1", "b")).unwrap().serial, 2);
        write(&build, "samples/super_solstice/.hex/settings.hor");
        assert!(list(&order("5.0.2", "c")).unwrap_err().to_string().contains(".hex doesn't belong"));
        fs::remove_dir_all(build.join("samples/super_solstice/.hex")).unwrap();
        fs::remove_file(build.join("dxcompiler.dll")).unwrap();
        assert!(list(&order("5.0.2", "c")).unwrap_err().to_string().contains("dxcompiler.dll is in none"));
        write(&build, "dxcompiler.dll");
        fs::remove_file(build.join("horizon-app.exe")).unwrap();
        assert!(list(&order("5.0.2", "c")).unwrap_err().to_string().contains("horizon-app.exe is in none"));
    }

    /// The installers from 5.0.0 to 5.1.1 refuse a list with a field that they don't know, and then nobody gets an update any more. A new
    /// module is fine, a new field in one isn't.
    fn has_only_what_5_0_0_reads(list: &Path) {
        let list: serde_json::Value = serde_json::from_slice(&fs::read(list).unwrap()).unwrap();
        let only = |value: &serde_json::Value, known: &[&str]| {
            let unknown: Vec<_> = value.as_object().unwrap().keys().filter(|key| !known.contains(&key.as_str())).collect();
            assert!(unknown.is_empty(), "{unknown:?} is new in {value}");
        };
        only(&list, &["format", "program", "platform", "serial", "version", "date", "notes", "starts", "modules", "packs"]);
        assert_eq!(list["format"], 1);
        list["notes"].as_array().unwrap().iter().for_each(|notes| only(notes, &["title", "lines"]));
        for module in list["modules"].as_array().unwrap() {
            only(module, &["id", "name", "about", "needs", "always", "restart", "files"]);
            module["files"].as_array().unwrap().iter().for_each(|file| only(file, &["name", "size", "sha256", "top", "run"]));
        }
        list["packs"].as_array().unwrap().iter().for_each(|pack| only(pack, &["address", "size", "sha256", "files", "from"]));
    }

    fn check_sample_modules(list: &List) {
        let expected: [(&str, &[&str]); 3] = [
            ("bistro", &["samples/bistro/project.hor", "samples/bistro/credits.json", "samples/bistro/LICENSE"]),
            ("clothes", &["clothes/scarf/shape.glb", "clothes/credits.json"]),
            ("characters", &["characters/woman/models/body.glb", "characters/credits.json"]),
        ];
        for (id, files) in expected {
            let module = list.modules.iter().find(|module| module.id == id).unwrap();
            assert!(!module.always && module.needs.iter().any(|need| need == "engine"));
            assert!(files.iter().all(|name| module.files.iter().any(|file| !file.top && file.name.as_str() == *name)));
        }
    }

    #[test]
    fn only_optional_modules_can_require_a_download() {
        let plan = Plan::read(&Path::new(PACKAGING).join("modules.json")).unwrap();
        let need = ["bistro".into()];
        assert_eq!(plan.included([("hexrs", true, &[][..]), ("bistro", false, &[][..])]).unwrap(), ["hexrs"]);
        assert!(plan.included([("bistro", true, &[][..])]).unwrap_err().to_string().contains("always installed"));
        assert!(plan.included([("hexrs", true, &need[..]), ("bistro", false, &[][..])]).unwrap_err().to_string().contains("hexrs needs bistro"));
    }

    /// A file that the plan doesn't name is missing from an installation without anybody being told, as the skills once were.
    #[test]
    fn every_skill_and_the_licences_of_the_repository_are_installed() {
        let plan: Plan = serde_json::from_str(&fs::read_to_string(Path::new(PACKAGING).join("modules.json")).unwrap()).unwrap();
        let module_of = |file: &str| {
            let has = |part: &&Part| part.files.iter().any(|wanted| wanted.from.as_str() == file && wanted.to.is_none() && !wanted.top);
            plan.modules.iter().find(has).map(|part| part.id.as_str())
        };
        assert_eq!((module_of("LICENSE"), module_of("THIRD_PARTY.md"), module_of("licences")), (Some("hexrs"), Some("hexrs"), Some("hexrs")));
        assert_eq!((module_of("skills/hidl"), module_of("skills/horizon-games")), (Some("hidl"), Some("engine")));
        let skills = fs::read_dir(Path::new(PACKAGING).with_file_name("skills")).unwrap().map(|entry| entry.unwrap().path());
        let folders: Vec<_> = skills.filter(|path| path.join("SKILL.md").is_file()).collect();
        assert!(folders.len() >= 2, "{folders:?}");
        for folder in folders {
            let name = format!("skills/{}", folder.file_name().unwrap().to_str().unwrap());
            assert!(module_of(&name).is_some(), "no module has {name}");
        }
    }

    #[test]
    fn whatever_draws_in_3d_has_the_shader_compiler_beside_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str, text: &str| {
            fs::write(folder.path().join(name), text).unwrap();
            folder.path().join(name)
        };
        let (plain, draws) = (path("plain", "a program"), path("draws", "looks for dxcompiler.dll beside itself"));
        let item = |name: &str, from: &Path| Item { name: Name::new(name).unwrap(), from: from.into(), top: false, run: name.ends_with(".exe") };
        let part = |id: &str, needs: &[&str], items: Vec<Item>| {
            let module = Module { id: id.into(), name: id.into(), about: String::new(), needs: needs.iter().map(|need| (*need).into()).collect(), always: id == "hexrs", restart: false, files: vec![] };
            (module, items)
        };
        let compiler = |folder: &str| COMPILER.map(|file| item(&format!("{folder}{file}"), &plain));
        let hex = || item("hex-ide.exe", &plain);
        let player = || item("horizon-player.exe", &plain);
        has_compiler(&[part("hexrs", &[], [hex()].into_iter().chain(compiler("")).collect()), part("engine", &[], vec![player()])]).unwrap();
        has_compiler(&[part("hexrs", &[], vec![item("hidl.exe", &plain)])]).unwrap();
        for (missing, modules) in [
            ("dxcompiler.dll", vec![part("hexrs", &[], vec![hex()])]),
            ("dxcompiler.dll", vec![part("hexrs", &[], vec![hex()]), part("engine", &[], [player()].into_iter().chain(compiler("")).collect())]),
            ("LICENSE.rtf", vec![part("hexrs", &[], vec![hex(), item(COMPILER[0], &plain)])]),
            ("dxcompiler.dll", vec![part("hexrs", &[], [hex()].into_iter().chain(compiler("")).collect()), part("samples", &[], vec![item("samples/game/game.exe", &draws)])]),
        ] {
            let why = has_compiler(&modules).unwrap_err().to_string();
            assert!(why.starts_with(missing), "{why}");
        }
        has_compiler(&[part("hexrs", &[], vec![]), part("sdk", &[], compiler("tools/").into()), part("engine", &["sdk"], vec![item("tools/new.exe", &draws)])]).unwrap();
    }

    /// From the packed files to the installers, with keys that are made here and go with the folder of the test.
    #[test]
    #[cfg(all(windows, feature = "testing"))]
    fn a_release_is_signed_and_made_only_with_the_right_key() {
        let folder = tempfile::tempdir().unwrap();
        let build = build(folder.path());
        let place = |name: &str| folder.path().join(name);
        let plan = place("modules.json");
        let mut plan_with_shared_file: serde_json::Value = serde_json::from_str(&fs::read_to_string(Path::new(PACKAGING).join("modules.json")).unwrap()).unwrap();
        let modules = plan_with_shared_file["modules"].as_array_mut().unwrap();
        let bistro = modules.iter().position(|module| module["id"] == "bistro").unwrap();
        let bistro = modules.remove(bistro);
        let grounds = modules.iter().position(|module| module["id"] == "grounds").unwrap();
        modules.insert(grounds, bistro);
        fs::write(&plan, serde_json::to_vec(&plan_with_shared_file).unwrap()).unwrap();
        let share_with_bistro = |build: &Path| {
            fs::copy(build.join("bistro/project.hor"), build.join("grounds/grass.jpg")).unwrap();
            // The shared file is packed first, with Bistro. The unique file gets its own pack.
            let file = "bistro/unique.png";
            fs::write(build.join(file), vec![1; 1_000_000]).unwrap();
            let credits = build.join("packaging/credits/bistro.json");
            let mut text: serde_json::Value = serde_json::from_slice(&fs::read(&credits).unwrap()).unwrap();
            text["works"][0]["files"].as_array_mut().unwrap().push("unique.png".into());
            fs::write(credits, serde_json::to_vec(&text).unwrap()).unwrap();
        };
        share_with_bistro(&build);
        let keys = place("keys-of-a-test");
        let public = crate::keys::make(&keys, &place("keys-of-a-test-copy"), true).unwrap();
        fs::write(place("changes.md"), "## HexRS 5.0\n### New\n- One.\n").unwrap();
        let order = |to: &str, address: Option<&str>| Order {
            platform: WINDOWS.into(),
            plan: plan.clone(),
            changes: place("changes.md"),
            version: Name::new("5.0.0").unwrap(),
            date: "2027-01-03".into(),
            address: address.map(Into::into),
            files: vec![build.clone()],
            kept: place(&format!("kept-{to}")),
            to: place(to),
            level: 1,
        };
        let trust = Trust::of_the_test(&public[0]);
        let (installer, starter) = (build.join("hexrs-setup-window.exe"), build.join("hexrs-start-window.exe"));

        let trial = order("trial", None);
        list(&trial).unwrap();
        assert!(finish(&trial.plan, &trial.to, &installer, Some(&starter), &trust).is_err(), "nobody signed it");
        crate::keys::sign(&place("trial"), &place("kept-trial"), &keys, "main").unwrap();
        let signed = finish(&trial.plan, &trial.to, &installer, Some(&starter), &trust).unwrap();
        for made in ["HexRS-Setup.exe", "HexRS-5.0.0-offline.exe"] {
            assert!(place("trial").join(made).is_file(), "{made}");
        }
        let offline = trial.to.join("HexRS-5.0.0-offline.exe");
        assert_eq!(Source::read(offline.to_str().unwrap()).unwrap().missing_modules(signed.list()).unwrap(), ["bistro"]);
        let mut zip = zip::ZipArchive::new(fs::File::open(trial.to.join("Hex-win-x64.zip")).unwrap()).unwrap();
        let mut packaged = zip.by_name(&format!("Hex/installer/{}", crate::earlier::INSTALLER)).unwrap();
        let mut bytes = Vec::new();
        packaged.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, fs::read(offline).unwrap());
        let list_text = fs::read_to_string(trial.to.join(published(WINDOWS))).unwrap();
        assert!(list_text.contains("\"bistro\"") && !list_text.contains("download_only"));

        // The same for the public. The key of a test doesn't sign it, and if somebody signs it by hand, nothing is made of it.
        list(&order("public", Some("https://example.com/v5.0.0"))).unwrap();
        let refused = crate::keys::sign(&place("public"), &place("kept-public"), &keys, "main").unwrap_err().to_string();
        assert!(refused.contains("made for a test"), "{refused}");
        fs::copy(place("trial").join(published(WINDOWS)).with_extension("json.minisig"), place("public").join(published(WINDOWS)).with_extension("json.minisig")).unwrap();
        assert!(finish(&trial.plan, &place("public"), &installer, Some(&starter), &trust).is_err());

        // For Linux it is made on the same computer, with the file that a Hex without an installer reads.
        let order_linux = Order { platform: LINUX.into(), files: vec![place("linux")], ..order("trial-linux", None) };
        fs::create_dir_all(place("linux")).unwrap();
        for name in ["hex-ide", "hexrs-setup-window", "hexrs-start-window", "hexrs-start", "hidl", "horizon-app", "horizon-player"] {
            fs::write(place("linux").join(name), format!("\x7fELF {name}")).unwrap();
        }
        PLAIN.iter().for_each(|name| write(&place("linux"), name));
        module_credits(&place("linux"));
        share_with_bistro(&place("linux"));
        let made = list(&order_linux).unwrap();
        crate::keys::sign(&order_linux.to, &order_linux.kept, &keys, "main").unwrap();
        let installer_linux = place("linux").join("hexrs-setup-window");
        assert!(finish(&order_linux.plan, &order_linux.to, &installer, None, &trust).is_err(), "it is the installer for Windows");
        finish(&order_linux.plan, &order_linux.to, &installer_linux, None, &trust).unwrap();
        for made in ["HexRS-Setup-linux-x64", "HexRS-5.0.0-linux-x64.tar.gz", "HexRS-5.0.0-offline-linux-x64"] {
            assert!(order_linux.to.join(made).is_file(), "{made}");
        }
        assert!(!order_linux.to.join("Hex-win-x64.zip").exists());
        let offline = order_linux.to.join("HexRS-5.0.0-offline-linux-x64");
        assert_eq!(Source::read(offline.to_str().unwrap()).unwrap().missing_modules(&made).unwrap(), ["bistro"]);
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(order_linux.to.join("HexRS-5.0.0-linux-x64.tar.gz")).unwrap()));
        let inside: Vec<_> = archive.entries().unwrap().map(|entry| entry.map(|entry| (entry.path().unwrap().into_owned(), entry.header().mode().unwrap()))).collect::<Result<_, _>>().unwrap();
        assert_eq!(inside, [(PathBuf::from("HexRS-Setup"), 0o755)]);
        let said: serde_json::Value = serde_json::from_slice(&fs::read(order_linux.to.join("hexrs-linux-x64.json")).unwrap()).unwrap();
        assert_eq!((&said["program"], &said["platform"], &said["version"]), (&"hexrs".into(), &LINUX.into(), &"5.0.0".into()));
        assert_eq!((&said["installer"]["name"], &said["installer"]["size"]), (&"HexRS-Setup-linux-x64".into(), &fs::metadata(&installer_linux).unwrap().len().into()));
        let included: Vec<_> = made.modules.iter().filter(|module| module.id != "bistro").map(|module| module.id.clone()).collect();
        let load = load_of(&made, &included);
        assert_eq!(said["installer"]["load"], load);
        assert!(load < made.packs.iter().map(|pack| pack.size).sum::<u64>());

        // A private key among the files stops it already while packing.
        fs::copy(keys.join("spare.key"), build.join("licences/notes.txt")).unwrap();
        let refused = list(&order("leaks", None)).unwrap_err().to_string();
        assert!(refused.contains("private key") && refused.contains("notes.txt"), "{refused}");
    }
}
