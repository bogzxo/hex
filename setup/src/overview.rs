//! What the window shows before anything is done: the installation, its modules and what each of them costs.

use std::fs;
use std::path::{Path, PathBuf};

use crate::fault::{Fault, Result};
use crate::list::{List, Trust};
use crate::order::{self, Order, version_of};
use crate::source::Source;
use crate::start;
use crate::state::{Home, Kind, Options};
use crate::system::{self, System};

/// Everything about one folder.
#[derive(Clone, Debug)]
pub struct Overview {
    /// The folder.
    pub root: PathBuf,
    /// What it is to us.
    pub kind: Kind,
    /// The bytes that are free there.
    pub free: u64,
    /// What is installed in it.
    pub installed: Option<Installed>,
    /// An earlier Hex that this one will replace.
    pub earlier: Option<PathBuf>,
    /// The switches as they are, or as they would be chosen.
    pub options: Options,
    /// Hex runs from this folder.
    pub runs: bool,
    /// This program lies in the folder.
    pub is_inside: bool,
    /// This program has the downloads attached.
    pub is_offline: bool,
}

/// An installation.
#[derive(Clone, Debug)]
pub struct Installed {
    /// The version that starts now.
    pub version: String,
    /// The list that it was installed with.
    pub list: List,
    /// The modules that are there.
    pub modules: Vec<String>,
    /// The modules that were chosen. It is more if a download was stopped.
    pub wanted: Vec<String>,
    /// What they take on the disk.
    pub bytes: u64,
    /// The version that the next start uses.
    pub next: Option<String>,
    /// The version to go back to, and what it takes on the disk beside this one.
    pub before: Option<(String, u64)>,
    /// When the address was asked for an update, in seconds since 1970.
    pub looked: Option<u64>,
}

/// One line in the list of modules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleRow {
    /// Its name for the command line.
    pub id: String,
    /// What it is called.
    pub name: String,
    /// What it is for.
    pub about: String,
    /// The bytes to load.
    pub load: u64,
    /// The bytes on the disk.
    pub disk: u64,
    /// It can't be left out.
    pub always: bool,
}

/// The modules of a list with their sizes.
pub fn modules(list: &List) -> Vec<ModuleRow> {
    let row = |module: &crate::list::Module| ModuleRow {
        id: module.id.clone(),
        name: module.name.clone(),
        about: module.about.clone(),
        load: list.packs.iter().filter(|pack| pack.from.is_none() && pack.files.iter().any(|file| module.files.iter().any(|entry| entry.sha256 == *file))).map(|pack| pack.size).sum(),
        disk: module.files.iter().map(|entry| entry.size).sum(),
        always: module.always,
    };
    list.modules.iter().map(row).collect()
}

/// What these modules load together. A pack that two of them need counts once.
pub fn load_of(list: &List, modules: &[String]) -> u64 {
    let files: std::collections::BTreeSet<_> = list.entries(modules).map(|entry| entry.sha256).collect();
    list.packs.iter().filter(|pack| pack.from.is_none() && pack.files.iter().any(|file| files.contains(file))).map(|pack| pack.size).sum()
}

/// Each full download belongs to the first selected module in display order that needs one of its files.
pub fn download_shares<'a>(list: &'a List, selected: &[String]) -> Vec<(&'a str, u64)> {
    let modules: Vec<_> = list.modules.iter().filter(|module| selected.contains(&module.id)).collect();
    let mut owners = std::collections::BTreeMap::new();
    for (at, module) in modules.iter().enumerate() {
        for file in &module.files {
            owners.entry(file.sha256).or_insert(at);
        }
    }
    let mut shares: Vec<_> = modules.iter().map(|module| (module.id.as_str(), 0)).collect();
    for pack in list.packs.iter().filter(|pack| pack.from.is_none()) {
        if let Some(&at) = pack.files.iter().filter_map(|file| owners.get(file)).min() {
            shares[at].1 += pack.size;
        }
    }
    shares
}

/// Looks at the folder that an order is about. It changes nothing.
pub fn look(order: &Order, trust: &Trust, system: &dyn System) -> Result<Overview> {
    let own = order::this_program()?;
    let inside = start::root_of(&own).map(Path::to_path_buf);
    // Somebody who starts the installer again means the Hex that is there.
    let ours = |root: &PathBuf| Home::new(root).and_then(|home| home.kind(trust)).is_ok_and(|kind| kind == Kind::Ours);
    let chosen = order.into.clone().or_else(|| inside.clone()).or_else(|| system.installed().filter(ours));
    let home = match chosen {
        Some(root) => Home::new(&root)?,
        None => order::home_of(order)?,
    };
    let kind = home.kind(trust)?;
    let state = home.state(trust).unwrap_or_default();
    let installed = state.current.as_ref().and_then(|name| {
        let (signed, set) = (home.stored(name, trust).ok()?, state.sets.get(name)?);
        let list = signed.list().clone();
        let before = state.before.as_ref().filter(|before| *before != name).and_then(|before| {
            let (old, set) = (home.stored(before, trust).ok()?, state.sets.get(before)?);
            // Files that didn't change are there only once.
            let alone = old.list().entries(&set.modules).filter(|entry| list.size_of(entry.sha256) == 0).map(|entry| entry.size).sum();
            Some((set.version.clone(), alone))
        });
        Some(Installed {
            version: set.version.clone(),
            bytes: list.entries(&set.modules).map(|entry| entry.size).sum(),
            modules: set.modules.clone(),
            wanted: state.wanted.clone(),
            next: version_of(&state, state.next.as_ref()),
            before,
            looked: state.looked,
            list,
        })
    });
    let kept = if installed.is_some() { None } else { crate::settings::choices(home.root()) };
    let earlier = system.earlier().into_iter().find(|root| *root != home.root() && matches!(crate::earlier::Earlier::read(root), Ok(Some(_))));
    // The folder itself may not be there yet.
    let there = home.root().ancestors().find(|folder| folder.is_dir()).unwrap_or(home.root());
    let free = system.free(there).map_err(|error| Fault::File(there.into(), error))?;
    let runs = state.sets.keys().any(|name| home.stored(name, trust).is_ok_and(|signed| home.hex_runs(name, &signed)));
    Ok(Overview {
        runs,
        root: home.root().into(),
        kind,
        free,
        installed,
        earlier,
        options: kept.unwrap_or(state.options),
        is_inside: inside.is_some_and(|inside| inside == home.root()),
        is_offline: Source::attached_to(&own).is_some(),
    })
}

/// The folder with the settings of an installation and how much is in it. There is nothing before the first start.
pub fn settings(root: &Path) -> Option<(PathBuf, u64)> {
    let folder = system::settings_folder(root).filter(|folder| folder.is_dir())?;
    let bytes = bytes_in(&folder);
    Some((folder, bytes))
}

fn bytes_in(folder: &Path) -> u64 {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.metadata() {
            // Links aren't followed, what they lead to stays as well.
            Ok(about) if about.is_dir() => bytes_in(&entry.path()),
            Ok(about) if about.is_file() => about.len(),
            _ => 0,
        })
        .sum()
}
