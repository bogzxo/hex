//! Installing, updating, changing modules, repairing and going back.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use crate::disk::{self, There};
use crate::fault::{Fault, Result};
use crate::list::{COMMAND, Entry, LIST, List, Pack, SIGNATURE, Signed, Trust};
use crate::names::{Digest, Name};
use crate::pack::{self, part, unpacked};
use crate::source::{Event, Source, Talk};
use crate::state::{Home, Kind, Lock, Options, Set, State, Trial};
use crate::system::{self, Entries, System};

/// What stays free on the disk beside what is written.
const SPARE: u64 = 16 << 20;
/// Downloads that nobody asked for again are deleted after a week.
const OLD: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

/// How a piece of work ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    /// There was nothing to do.
    Nothing,
    /// It is there and can be used.
    Now,
    /// It is there, and the next start of HexRS uses it.
    NextStart,
}

/// What a list has that isn't installed.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// The version.
    pub version: String,
    /// The bytes that would be loaded.
    pub load: u64,
    /// Somebody chose to skip it.
    pub skipped: bool,
    /// It is on this computer already and waits for the next start.
    pub ready: bool,
}

/// One installer at work in one folder. There is only one at a time.
pub struct Work<'a> {
    pub(crate) home: Home,
    pub(crate) trust: &'a Trust,
    pub(crate) system: &'a dyn System,
    pub(crate) talk: &'a mut dyn Talk,
    pub(crate) lock: Lock,
    /// Where somebody said that downloads are, before the place that an installed version came from.
    source: Option<Source>,
    progress: Progress,
}

/// How a file gets to its place.
enum Way<'a> {
    /// A whole pack.
    Whole(&'a Pack),
    /// A patch, and the file that it starts from.
    Patch(&'a Pack, PathBuf),
}

impl<'a> Work<'a> {
    /// How long somebody who sees the installer waits for another one before it says so.
    pub(crate) const WAITS: std::time::Duration = std::time::Duration::from_millis(300);

    /// Begins in a folder that has HexRS, or in a free one to install it there.
    pub fn begin(home: &Home, fresh: bool, trust: &'a Trust, system: &'a dyn System, talk: &'a mut dyn Talk) -> Result<Self> {
        Self::begin_within(Self::WAITS, home, fresh, trust, system, talk)
    }

    /// The same, and waits this long for another installer in the same folder.
    pub(crate) fn begin_within(patience: std::time::Duration, home: &Home, fresh: bool, trust: &'a Trust, system: &'a dyn System, talk: &'a mut dyn Talk) -> Result<Self> {
        let allowed = |kind: Kind| match (kind, fresh) {
            (Kind::Ours, _) | (Kind::Free, true) => Ok(()),
            (Kind::Free, false) => Err(Fault::NotInstalled(home.root().into())),
            (Kind::Foreign, _) => Err(Fault::NotOurFolder(home.root().into())),
        };
        allowed(home.kind(trust)?)?;
        if fresh {
            refuse_bad_place(home.root())?;
        }
        disk::make(&home.setup())?;
        disk::inside(&home.setup(), &Name::new("parts").expect("a good name"))?;
        let lock = home.work(patience)?;
        // Somebody may have been quicker.
        allowed(home.kind(trust)?)?;
        disk::make(&home.parts())?;
        disk::make(&home.versions())?;
        Ok(Self { home: home.clone(), trust, system, talk, lock, source: None, progress: Progress::default() })
    }

    /// Loads from here also what belongs to a version that is installed already.
    pub fn from(mut self, source: Option<Source>) -> Self {
        self.source = source;
        self
    }

    /// Where the downloads of an installed version are. A file or a folder that it came from may be gone by now.
    fn source_of(&self, set: &Set) -> Result<Source> {
        self.source.clone().map_or_else(|| Source::read(&set.from).or_else(|_| Source::usual()), Ok)
    }

    pub(crate) fn change<T>(&self, act: impl FnOnce(&mut State) -> T) -> Result<State> {
        Ok(self.home.change(self.trust, act)?.0)
    }

    fn change_set(&self, name: &Name, act: impl FnOnce(&mut Set)) -> Result<State> {
        self.change(|state| {
            if let Some(set) = state.sets.get_mut(name) {
                act(set);
            }
        })
    }

    fn state(&self) -> State {
        self.home.load(self.trust).unwrap_or_default()
    }

    /// Loads the list and remembers its number. An older one than was ever seen here is refused, also with a good signature, because it
    /// could bring back a mistake that was repaired since.
    pub fn look(&mut self, source: &Source) -> Result<Signed> {
        let signed = source.list(self.trust)?;
        accept(&self.state(), &signed)?;
        let seen = (signed.list().serial, Digest::of(signed.bytes()));
        self.change(|state| state.seen = Some(seen))?;
        Ok(signed)
    }

    /// Puts a version into an empty folder. The modules that are always there come first, so HexRS can be started while the rest loads. If
    /// it was stopped before, it goes on. If HexRS is there already, it gets the version and the modules too.
    pub fn install(&mut self, source: &Source, signed: &Signed, modules: &[String], options: Options) -> Result<Done> {
        let list = signed.list();
        refuse_long_paths(self.home.root(), list)?;
        let wanted = list.with_needs(modules)?;
        self.progress = Progress { done: 0, all: self.to_load(list, &wanted)? };
        self.refuse_without_room(list, &wanted)?;
        let state = self.change(|state| {
            state.wanted = wanted.clone();
            state.options = options;
            state.removing = false;
        })?;
        let Some(current) = state.current.clone() else {
            let first = list.with_needs(&[])?;
            let set = self.build(source, signed, &first, None)?;
            self.change(|state| {
                state.building = None;
                state.current = Some(set.clone());
                // The earlier Hex goes only when this one has shown that it runs.
                state.trial = (!state.earlier.is_empty()).then(|| Trial { set: set.clone(), starts: 0 });
            })?;
            self.raise_starters(&set)?;
            self.enter();
            self.fill_up(&set)?;
            self.raise_starters(&set)?;
            self.enter();
            return Ok(Done::Now);
        };
        if self.home.whole(&state, &current, self.trust).is_none() {
            // It is damaged, or somebody began to uninstall it and changed their mind.
            self.source = Some(source.clone());
            return self.repair();
        }
        let updated = self.update(source, signed)?;
        let gone: Vec<_> = state.sets.get(&current).map(|set| set.modules.clone()).unwrap_or_default().into_iter().filter(|id| !wanted.contains(id)).collect();
        let changed = self.modules(&wanted, &gone)?;
        self.enter();
        Ok(if updated == Done::Nothing { changed } else { updated })
    }

    /// Puts a newer version beside the one that is there. It has the same modules, and the next start of HexRS takes it.
    pub fn update(&mut self, source: &Source, signed: &Signed) -> Result<Done> {
        let state = self.state();
        let current = state.current.clone().ok_or_else(|| Fault::NotInstalled(self.home.root().into()))?;
        self.refuse_portable(&current)?;
        let list = signed.list();
        refuse_long_paths(self.home.root(), list)?;
        let here = |set: &Option<Name>| set.as_ref().and_then(|name| state.sets.get(name)).is_some_and(|set| set.serial == list.serial);
        if here(&state.next) {
            return Ok(Done::NextStart);
        }
        if here(&state.current) {
            // Whoever wanted to go back and now wants this version again stays with it.
            self.change(|state| {
                state.skipped.retain(|version| *version != list.version.as_str());
                state.next = state.next.take().filter(|next| state.sets.get(next).is_some_and(|set| set.serial > list.serial));
            })?;
            self.tidy()?;
            return Ok(Done::Nothing);
        }
        let modules: Vec<_> = state.wanted.iter().filter(|id| list.module(id).is_some()).cloned().collect();
        let modules = list.with_needs(&modules)?;
        let set = self.build(source, signed, &modules, None)?;
        self.for_next_start(&set, &modules)
    }

    fn for_next_start(&mut self, set: &Name, modules: &[String]) -> Result<Done> {
        self.change(|state| {
            state.building = None;
            state.next = Some(set.clone());
            state.wanted = modules.to_vec();
            let version = state.sets.get(set).map(|set| set.version.clone());
            state.skipped.retain(|skipped| Some(skipped) != version.as_ref());
        })?;
        self.raise_starters(set)?;
        self.enter();
        self.tidy()?;
        Ok(Done::NextStart)
    }

    /// Adds modules to the installed version and takes others away. Both happen in the folder of the version, so what is there goes on
    /// running. Files are only added or deleted, none is replaced.
    pub fn modules(&mut self, add: &[String], remove: &[String]) -> Result<Done> {
        let state = self.state();
        let current = state.current.clone().ok_or_else(|| Fault::NotInstalled(self.home.root().into()))?;
        let signed = self.home.stored(&current, self.trust)?;
        let list = signed.list();
        let before = state.sets.get(&current).map(|set| set.modules.clone()).unwrap_or_default();
        let both: Vec<_> = state.wanted.iter().chain(add).cloned().collect();
        let wanted = list.without(&list.with_needs(&both)?, remove)?;
        self.change(|state| state.wanted = wanted.clone())?;
        for set in [state.current, state.next].into_iter().flatten() {
            self.fill_up(&set)?;
        }
        let runs = self.home.hex_runs(&current, &signed);
        self.raise_starters(&current)?;
        self.enter();
        self.tidy()?;
        let new = |module: &&crate::list::Module| wanted.contains(&module.id) && !before.contains(&module.id);
        Ok(if wanted == before {
            Done::Nothing
        } else if runs && list.modules.iter().filter(new).any(|module| module.restart) {
            Done::NextStart
        } else {
            Done::Now
        })
    }

    /// Brings one version to the modules that are wanted.
    fn fill_up(&mut self, name: &Name) -> Result<()> {
        let signed = self.home.stored(name, self.trust)?;
        let state = self.state();
        let Some(set) = state.sets.get(name) else { return Ok(()) };
        let known: Vec<_> = state.wanted.iter().filter(|id| signed.list().module(id).is_some()).cloned().collect();
        let wanted = signed.list().with_needs(&known)?;
        let source = self.source_of(set);
        let (gone, new): (Vec<_>, Vec<_>) = (set.modules.iter().filter(|id| !wanted.contains(id)).collect(), wanted.iter().filter(|id| !set.modules.contains(id)).collect());
        if !gone.is_empty() {
            // First nobody counts on them any more, then they go.
            self.change_set(name, |set| set.modules.retain(|id| wanted.contains(id)))?;
            self.sweep(name, &signed)?;
            gone.iter().for_each(|id| self.talk.say(Event::Gone(id)));
        }
        if new.is_empty() {
            return Ok(());
        }
        let source = source?;
        self.expect(signed.list(), &wanted)?;
        for id in new {
            let filled = self.fill(name, &signed, &source, std::slice::from_ref(id), false);
            if matches!(filled, Err(Fault::Full { .. })) {
                self.forget_downloads(true);
                self.sweep(name, &signed)?;
                self.change(|state| state.wanted = state.sets.get(name).map(|set| set.modules.clone()).unwrap_or_default())?;
            }
            filled?;
            self.change_set(name, |set| set.modules = signed.list().in_list_order(&set.modules, id))?;
            self.talk.say(Event::InPlace(id));
        }
        Ok(())
    }

    /// Compares every file with the list and loads what is missing or damaged. The good files and the new ones become a version of their
    /// own, because a file that somebody uses can't be replaced.
    pub fn repair(&mut self) -> Result<Done> {
        let state = self.state();
        let current = state.current.clone().ok_or_else(|| Fault::NotInstalled(self.home.root().into()))?;
        let set = state.sets.get(&current).cloned().unwrap_or_default();
        let from = self.source_of(&set);
        let signed = match self.home.stored(&current, self.trust) {
            Ok(signed) => signed,
            // The list itself is damaged. The address may have a newer one by now, and then this is an update.
            Err(_) => {
                let signed = self.look(from.as_ref().map_err(|_| Fault::NotWhole("The list of files".into()))?)?;
                if signed.list().serial != set.serial {
                    return self.update(&from?, &signed);
                }
                signed
            }
        };
        let wanted: Vec<_> = state.wanted.iter().filter(|id| signed.list().module(id).is_some()).cloned().collect();
        let wanted = signed.list().with_needs(&wanted)?;
        let list_is_good = self.home.stored(&current, self.trust).is_ok();
        if list_is_good && self.home.damaged(&current, &signed, &wanted)?.is_empty() {
            self.change_set(&current, |set| set.modules = wanted.clone())?;
            self.raise_starters(&current)?;
            self.enter();
            self.tidy()?;
            return Ok(Done::Nothing);
        }
        let set = self.build(&from?, &signed, &wanted, Some(current))?;
        self.for_next_start(&set, &wanted)
    }

    /// Lets the next start take the version before this one. This version isn't offered as an update any more.
    pub fn go_back(&mut self) -> Result<Done> {
        let state = self.state();
        let (Some(current), Some(before)) = (state.current.clone(), state.before.clone()) else { return Err(Fault::NothingBefore) };
        let set = state.sets.get(&before).cloned().unwrap_or_default();
        let signed = self.home.stored(&before, self.trust)?;
        let mut goal = before.clone();
        if !self.home.damaged(&before, &signed, &set.modules)?.is_empty() {
            goal = self.build(&self.source_of(&set)?, &signed, &set.modules, Some(before))?;
        }
        let leaves = state.sets.get(&current).map(|set| set.version.clone());
        self.change(|state| {
            state.building = None;
            state.next = Some(goal);
            state.wanted = set.modules.clone();
            state.skipped.extend(leaves);
            state.skipped.dedup();
        })?;
        Ok(Done::NextStart)
    }

    /// Doesn't offer this version any more, the one after it again. If it is loaded already, the next start doesn't use it.
    pub fn skip(&mut self, version: &str) -> Result<()> {
        self.change(|state| {
            if !state.skipped.iter().any(|skipped| skipped == version) {
                state.skipped.push(version.into());
            }
            state.next = state.next.take().filter(|next| state.sets.get(next).is_none_or(|set| set.version != version));
        })?;
        self.tidy()
    }

    /// Changes shortcuts, the command and the like.
    pub fn options(&mut self, options: Options) -> Result<()> {
        let state = self.change(|state| state.options = options)?;
        if let Some(current) = &state.current {
            self.raise_starters(current)?;
        }
        self.enter();
        Ok(())
    }

    /// Makes a new folder of a version and fills it. It isn't used before the state names it as the next one.
    fn build(&mut self, source: &Source, signed: &Signed, modules: &[String], repairs: Option<Name>) -> Result<Name> {
        let list = signed.list();
        let state = self.state();
        let same = |name: &&Name| state.sets.get(name).is_some_and(|set| set.repairs == repairs) && self.home.stored(name, self.trust).is_ok_and(|stored| stored.bytes() == signed.bytes());
        let name = match state.building.as_ref().filter(same) {
            Some(name) => name.clone(),
            None => {
                self.change(|state| state.building = None)?;
                self.tidy()?;
                let state = self.state();
                let free = |name: &Name| !state.sets.contains_key(name) && fs::symlink_metadata(name.under(&self.home.versions())).is_err();
                let numbered = (2..).map(|number| Name::new(format!("{}-{number}", list.version)).expect("a version and a number"));
                std::iter::once(list.version.clone()).chain(numbered).find(free).expect("there are enough numbers")
            }
        };
        let set = Set { version: list.version.to_string(), serial: list.serial, from: source.text(), repairs, ..Set::default() };
        self.change(|state| {
            state.building = Some(name.clone());
            state.sets.insert(name.clone(), set);
        })?;
        let filled = self.fill_new(&name, signed, source, modules);
        if filled.as_ref().is_err_and(|fault| !fault.can_go_on()) {
            // Whoever has a full disk needs the room more than half an update. The files go first, as writing the state needs some of it.
            self.forget_downloads(true);
            let gone = self.remove_set(&name, &mut Vec::new());
            self.change(|state| {
                state.building = None;
                if gone {
                    state.sets.remove(&name);
                }
            })?;
        }
        filled?;
        self.change_set(&name, |set| set.modules = modules.to_vec())?;
        modules.iter().for_each(|id| self.talk.say(Event::InPlace(id)));
        Ok(name)
    }

    fn fill_new(&mut self, name: &Name, signed: &Signed, source: &Source, modules: &[String]) -> Result<()> {
        let folder = self.home.set(name)?;
        disk::make(&folder)?;
        // The list comes first, so that whatever is in the folder has its name there and can be deleted again.
        disk::replace_with(&folder.join(SIGNATURE), signed.signature())?;
        disk::replace_with(&folder.join(LIST), signed.bytes())?;
        self.expect(signed.list(), modules)?;
        self.fill(name, signed, source, modules, true)
    }

    /// Puts every file of these modules into the folder of a version, from another version where it is the same, and otherwise from a
    /// download. All of them are checked and on the disk afterwards.
    fn fill(&mut self, name: &Name, signed: &Signed, source: &Source, modules: &[String], building: bool) -> Result<()> {
        let folder = self.home.set(name)?;
        let mut missing: BTreeMap<Digest, Vec<&Entry>> = BTreeMap::new();
        for entry in signed.list().entries(modules) {
            let path = disk::inside(&folder, &entry.kept())?;
            match disk::compare(&path, entry.size, entry.sha256)? {
                There::Same => continue,
                There::Nothing => {}
                // Before the version counts nobody but us was here. In one that is used it is somebody's own file, so it keeps its bytes.
                There::Other if building => disk::remove(&path)?,
                There::Other => self.set_aside(&path)?,
            }
            missing.entry(entry.sha256).or_default().push(entry);
        }
        let others = self.others();
        let good = |digest: &Digest| {
            let (path, size) = others.get(digest)?;
            matches!(disk::compare(path, *size, *digest), Ok(There::Same)).then(|| path.clone())
        };
        let mut left = BTreeMap::new();
        for (digest, entries) in missing {
            match good(&digest) {
                Some(path) => self.put(&path, &folder, &entries)?,
                None => drop(left.insert(digest, entries)),
            }
        }
        // Bundles have whole downloads. A smaller patch from the network would leave an offline update waiting.
        let may_patch = !matches!(source, Source::Bundle(_));
        let old = |digest: &Digest| if may_patch { good(digest) } else { None };
        let ways = ways(signed.list(), &left.keys().copied().collect(), &old)?;
        let parts = self.home.parts();
        let largest = ways.iter().map(|way| way.pack().size.saturating_sub(fs::metadata(part(&parts, way.pack().sha256)).map_or(0, |about| about.len()))).max();
        self.refuse_less_than(left.values().map(|entries| entries[0].size).sum::<u64>() + largest.unwrap_or(0))?;
        let bundled = if ways.is_empty() { None } else { source.bundle_packs()? };
        for way in &ways {
            let pack = way.pack();
            let to = part(&parts, pack.sha256);
            let outside_bundle = bundled.as_ref().is_some_and(|rows| !rows.contains_key(crate::source::last(&pack.address)));
            if outside_bundle {
                let names: Vec<_> = signed.list().modules.iter().filter(|module| {
                    modules.contains(&module.id) && module.files.iter().any(|file| left.contains_key(&file.sha256) && pack.files.contains(&file.sha256))
                }).map(|module| module.name.as_str()).collect();
                self.talk.say(Event::BundleDownload(&names));
            }
            let (done, all) = (self.progress.done, self.progress.all);
            source.load(pack, &to, self.talk, &mut |talk, here| talk.say(Event::Loaded { done: done + here, all: all.max(done + here) }))?;
            if outside_bundle {
                self.talk.say(Event::BundleDownload(&[]));
            }
            self.progress.done += pack.size;
            let old = if let Way::Patch(_, old) = way { Some(old.as_path()) } else { None };
            pack::unpack(&to, pack, old, &parts, |digest| (signed.list().size_of(digest), left.contains_key(&digest)))?;
            for digest in &pack.files {
                if let Some(entries) = left.get(digest) {
                    let file = unpacked(&parts, *digest);
                    if entries.iter().any(|entry| entry.run) {
                        disk::executable(&file)?;
                    }
                    self.put(&file, &folder, entries)?;
                    disk::remove(&file)?;
                }
            }
            disk::remove(&to)?;
            if self.talk.stopped() {
                return Err(Fault::Stopped);
            }
        }
        // What was loaded went through checksums. This only shows a mistake of ours, before it could count.
        match signed.list().entries(modules).find(|entry| !self.home.has(name, entry)) {
            Some(entry) => return Err(Fault::NotWhole(entry.name.to_string())),
            None => self.forget_unpacked(signed.list(), modules),
        }
        Ok(())
    }

    /// Deletes what was unpacked, and the downloads whose files are all in their place. A try that ended right after it had put a file into
    /// its place leaves both behind.
    fn forget_unpacked(&self, list: &List, modules: &[String]) {
        self.forget_downloads(false);
        let there: BTreeSet<_> = list.entries(modules).map(|entry| entry.sha256).collect();
        for pack in list.packs.iter().filter(|pack| pack.files.iter().all(|file| there.contains(file))) {
            let download = part(&self.home.parts(), pack.sha256);
            if download.exists() {
                let _ = disk::remove(&download);
            }
        }
    }

    fn put(&self, file: &Path, folder: &Path, entries: &[&Entry]) -> Result<()> {
        entries.iter().try_for_each(|entry| disk::link(file, &disk::place(folder, &entry.kept())?))
    }

    /// Gives a file that isn't ours another name beside its place.
    fn set_aside(&mut self, path: &Path) -> Result<()> {
        let free = (1..).map(|number| disk::beside(path, &format!("kept-{number}"))).find(|path| fs::symlink_metadata(path).is_err());
        let free = free.expect("there are enough numbers");
        self.talk.say(Event::Note(&format!("{} was modified and is now {}", path.display(), free.display())));
        disk::rename(path, &free)
    }

    /// The files of all versions by their checksums, as their lists say it. Whether they are still like that is seen when one is used.
    fn others(&self) -> HashMap<Digest, (PathBuf, u64)> {
        let mut files = HashMap::new();
        for (name, set) in &self.state().sets {
            let (Ok(folder), Ok(signed)) = (self.home.set(name), self.home.stored(name, self.trust)) else { continue };
            for entry in signed.list().entries(&set.modules) {
                files.entry(entry.sha256).or_insert_with(|| (entry.kept().under(&folder), entry.size));
            }
        }
        files
    }

    /// The packs for these modules, as far as the lists know what is here. Nothing is read for it.
    fn plan<'l>(&self, list: &'l List, modules: &[String]) -> Result<(Vec<Way<'l>>, BTreeSet<Digest>)> {
        let others = self.others();
        let there = |digest: &Digest| others.get(digest).filter(|(path, size)| fs::metadata(path).is_ok_and(|about| about.len() == *size)).map(|(path, _)| path.clone());
        let missing = list.entries(modules).map(|entry| entry.sha256).filter(|digest| there(digest).is_none()).collect();
        Ok((ways(list, &missing, &there)?, missing))
    }

    fn to_load(&self, list: &List, modules: &[String]) -> Result<u64> {
        Ok(self.plan(list, modules)?.0.iter().map(|way| way.pack().size).sum())
    }

    /// Sets the goal of the progress, unless a larger piece of work has set it already.
    fn expect(&mut self, list: &List, modules: &[String]) -> Result<()> {
        if self.progress.all == 0 {
            self.progress = Progress { done: 0, all: self.to_load(list, modules)? };
        }
        Ok(())
    }

    /// Says before anything is written that the disk is too small for all of it.
    fn refuse_without_room(&self, list: &List, modules: &[String]) -> Result<()> {
        let (ways, missing) = self.plan(list, modules)?;
        // A download is deleted when it is unpacked, so only the largest one takes its room beside the files.
        let needs = missing.iter().map(|digest| list.size_of(*digest)).sum::<u64>() + ways.iter().map(|way| way.pack().size).max().unwrap_or(0);
        self.refuse_less_than(needs)
    }

    fn refuse_less_than(&self, needs: u64) -> Result<()> {
        let folder = self.home.versions();
        let free = self.system.free(&folder).map_err(|error| disk::fault(&folder, error))?;
        if needs > 0 && free < needs + SPARE { Err(Fault::Full { needs: needs + SPARE, free }) } else { Ok(()) }
    }

    /// What this list would bring, for the quiet mark in HexRS. It changes nothing but the number that was seen.
    pub fn offer(&mut self, source: &Source) -> Result<Option<Offer>> {
        let signed = self.look(source)?;
        let state = self.state();
        let list = signed.list();
        let serial = |name: &Option<Name>| name.as_ref().and_then(|name| state.sets.get(name)).map_or(0, |set| set.serial);
        if serial(&state.current) >= list.serial {
            return Ok(None);
        }
        let modules: Vec<_> = state.wanted.iter().filter(|id| list.module(id).is_some()).cloned().collect();
        let ready = serial(&state.next) == list.serial;
        let load = if ready { 0 } else { self.to_load(list, &list.with_needs(&modules)?)? };
        Ok(Some(Offer { version: list.version.to_string(), load, skipped: state.skipped.iter().any(|version| *version == list.version.as_str()), ready }))
    }

    /// Puts the small starters where shortcuts and the search path expect them. One that runs right now can only be replaced where the
    /// disk has hard links. Elsewhere it stays until the next time, as the old ones know how to start newer versions.
    pub(crate) fn raise_starters(&mut self, set: &Name) -> Result<()> {
        let state = self.state();
        let signed = self.home.stored(set, self.trust)?;
        let folder = self.home.set(set)?;
        let modules = state.sets.get(set).map(|set| set.modules.clone()).unwrap_or_default();
        for module in &signed.list().modules {
            for entry in module.files.iter().filter(|entry| entry.top) {
                let to = disk::inside(self.home.root(), &entry.name)?;
                let there = disk::compare(&to, entry.size, entry.sha256)?;
                let left_out = to == self.home.starter(COMMAND) && !state.options.command;
                let raised = match there {
                    There::Same if left_out || !modules.contains(&module.id) => disk::remove(&to),
                    There::Nothing | There::Other if !left_out && modules.contains(&module.id) => disk::place(self.home.root(), &entry.name).and_then(|to| disk::link_over(&entry.kept().under(&folder), &to)),
                    _ => Ok(()),
                };
                match raised {
                    Err(Fault::Held(path)) => self.talk.say(Event::Note(&format!("{} is in use and is updated next time", path.display()))),
                    other => other?,
                }
            }
        }
        disk::remove_empty(&self.home.root().join("bin"));
        Ok(())
    }

    /// Tells the system. If it refuses, HexRS works all the same, so that is only a note.
    pub(crate) fn enter(&mut self) {
        let state = self.state();
        let Some((name, set)) = state.current.as_ref().and_then(|name| Some((name, state.sets.get(name)?))) else { return };
        let bytes: u64 = self.home.stored(name, self.trust).map_or(0, |signed| signed.list().entries(&set.modules).map(|entry| entry.size).sum());
        let options = &state.options;
        let entries = Entries {
            root: self.home.root().into(),
            version: set.version.clone(),
            kilobytes: bytes.div_ceil(1024),
            start_menu: options.start_menu,
            desktop: options.desktop,
            search_path: self.home.root().join("bin").is_dir(),
            files: options.files,
            images: options.images,
            explorer: options.explorer,
            endings: options.endings.clone(),
        };
        if let Err(why) = self.system.enter(&entries) {
            self.talk.say(Event::Note(&format!("Hex is installed, but a shortcut or registry entry couldn't be created: {why}")));
        }
    }

    /// Deletes what a broken try or an old version has left. Whatever is held or isn't ours stays, and none of that is a fault.
    pub(crate) fn tidy(&mut self) -> Result<()> {
        self.forget_downloads(false);
        let state = self.state();
        let kept: BTreeSet<_> = state.kept().chain(&state.building).cloned().collect();
        for name in state.sets.keys() {
            if !kept.contains(name) {
                self.remove_old_starters(name, &kept);
                if self.remove_set(name, &mut Vec::new()) {
                    self.change(|state| state.sets.remove(name))?;
                }
            } else if state.building.as_ref() != Some(name)
                && let Ok(signed) = self.home.stored(name, self.trust)
            {
                self.sweep(name, &signed)?;
            }
        }
        Ok(())
    }

    /// Deletes the starters that only this version knew.
    fn remove_old_starters(&self, set: &Name, kept: &BTreeSet<Name>) {
        let tops = |name: &Name| -> Vec<Entry> {
            let signed = self.home.stored(name, self.trust);
            signed.iter().flat_map(|signed| &signed.list().modules).flat_map(|module| &module.files).filter(|entry| entry.top).cloned().collect()
        };
        let known: BTreeSet<_> = kept.iter().flat_map(tops).map(|entry| entry.name).collect();
        for entry in tops(set).into_iter().filter(|entry| !known.contains(&entry.name)) {
            if let Ok(path) = disk::inside(self.home.root(), &entry.name)
                && matches!(disk::compare(&path, entry.size, entry.sha256), Ok(There::Same))
            {
                let _ = disk::remove(&path);
            }
        }
    }

    /// Deletes the files of modules that a version doesn't have any more.
    fn sweep(&mut self, name: &Name, signed: &Signed) -> Result<()> {
        let state = self.state();
        let Some(set) = state.sets.get(name) else { return Ok(()) };
        let folder = self.home.set(name)?;
        let gone: Vec<_> = signed.list().modules.iter().map(|module| module.id.clone()).filter(|id| !set.modules.contains(id)).collect();
        for entry in signed.list().entries(&gone) {
            let Ok(path) = disk::inside(&folder, &entry.kept()) else { continue };
            if matches!(disk::compare(&path, entry.size, entry.sha256), Ok(There::Same)) && disk::remove(&path).is_err() {
                self.talk.say(Event::Note(&format!("{} is in use and is deleted next time", path.display())));
            }
        }
        remove_empty_folders(&folder, signed.list().entries(&gone));
        Ok(())
    }

    /// Deletes downloads and unpacked files. Half a download is worth keeping for a while.
    pub(crate) fn forget_downloads(&self, all: bool) {
        for entry in fs::read_dir(self.home.parts()).into_iter().flatten().flatten() {
            let old = || entry.metadata().and_then(|about| about.modified()).is_ok_and(|time| time.elapsed().is_ok_and(|age| age > OLD));
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| pack::is_ours(name)) else { continue };
            if all || !name.ends_with(".part") || old() {
                let _ = disk::remove(&entry.path());
            }
        }
    }

    /// Hex takes `data` or `settings` beside its program as a sign that it is portable. In the folder of one version an update would lose them.
    fn refuse_portable(&self, current: &Name) -> Result<()> {
        let folder = self.home.set(current)?;
        match ["data", "settings"].map(|name| folder.join(name)).into_iter().find(|path| path.is_dir()) {
            Some(path) => Err(Fault::PortableData(path)),
            None => Ok(()),
        }
    }
}

/// Bytes that are loaded, over several modules.
#[derive(Default)]
struct Progress {
    done: u64,
    all: u64,
}

impl Way<'_> {
    fn pack(&self) -> &Pack {
        match self {
            Self::Whole(pack) | Self::Patch(pack, _) => pack,
        }
    }
}

/// The packs for these files, a patch where the file that it starts from is there.
fn ways<'a>(list: &'a List, missing: &BTreeSet<Digest>, there: &dyn Fn(&Digest) -> Option<PathBuf>) -> Result<Vec<Way<'a>>> {
    let (mut ways, mut open) = (Vec::new(), missing.clone());
    let mut patches: Vec<_> = list.packs.iter().filter(|pack| pack.from.is_some() && missing.contains(&pack.files[0])).collect();
    patches.sort_by_key(|pack| pack.size);
    for pack in patches {
        if open.contains(&pack.files[0])
            && let Some(old) = pack.from.as_ref().and_then(there)
        {
            open.remove(&pack.files[0]);
            ways.push(Way::Patch(pack, old));
        }
    }
    for pack in list.packs.iter().filter(|pack| pack.from.is_none()) {
        if pack.files.iter().any(|file| open.contains(file)) {
            open.retain(|file| !pack.files.contains(file));
            ways.push(Way::Whole(pack));
        }
    }
    match open.first() {
        Some(file) => Err(Fault::BadList(format!("{file} has no download"))),
        None => Ok(ways),
    }
}

/// Whether a list may follow what was seen here before.
fn accept(state: &State, signed: &Signed) -> Result<()> {
    let list = signed.list();
    let (serial, digest) = state.seen.unwrap_or((crate::list::LEAST_SERIAL, Digest::of(signed.bytes())));
    match list.serial.cmp(&serial) {
        std::cmp::Ordering::Less => Err(Fault::Older { theirs: list.version.to_string(), ours: serial }),
        std::cmp::Ordering::Equal if Digest::of(signed.bytes()) != digest => Err(Fault::TwoLists(serial)),
        _ => Ok(()),
    }
}

/// Deletes the folders of these files if they are empty, the innermost first.
pub(crate) fn remove_empty_folders<'e>(folder: &Path, entries: impl Iterator<Item = &'e Entry>) {
    let names: Vec<_> = entries.map(Entry::kept).collect();
    remove_folders_of(folder, names.iter());
}

/// The same for files by their names.
pub(crate) fn remove_folders_of<'n>(folder: &Path, names: impl Iterator<Item = &'n Name>) {
    let folders: BTreeSet<&str> = names.flat_map(Name::folders).collect();
    for above in folders.into_iter().rev() {
        if let Ok(path) = disk::inside(folder, &Name::new(above).expect("a part of a good name")) {
            disk::remove_empty(&path);
        }
    }
}

/// Windows starts no program and loads no library whose path has more than 259 characters. Other files may lie deeper.
fn refuse_long_paths(root: &Path, list: &List) -> Result<()> {
    const MOST: usize = 259;
    // A version that was repaired has a number behind it.
    let versions = root.join("versions").join(format!("{}-99", list.version));
    let is_code = |entry: &&Entry| entry.run || [".exe", ".dll"].iter().any(|ending| entry.name.as_str().ends_with(ending));
    let length = |entry: &Entry| entry.name.under(if entry.top { root } else { &versions }).to_string_lossy().encode_utf16().count();
    let too_long = cfg!(windows) && list.modules.iter().flat_map(|module| &module.files).filter(is_code).any(|entry| length(entry) > MOST);
    if too_long { Err(Fault::BadFolder(root.into(), "is too long a path for Windows. Choose a shorter one")) } else { Ok(()) }
}

/// Folders in which an installation would harm itself or something else.
fn refuse_bad_place(root: &Path) -> Result<()> {
    let bad = |why| Err(Fault::BadFolder(root.into(), why));
    if root.parent().is_none() {
        return bad("is a whole drive. Choose a folder on it");
    }
    // The app lies among the other apps and has to find the versions from there.
    if cfg!(all(target_os = "macos", not(feature = "testing"))) && system::usual_root().is_some_and(|usual| usual != root) {
        return bad("can't be chosen. On macOS Hex is installed in Library/Application Support/HexRS Versions");
    }
    let plain = |path: &Path| path.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    let within = |inner: &str, outer: &str| inner == outer || inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with(['\\', '/']));
    if let Some(settings) = system::settings_folder(root).and_then(|folder| std::path::absolute(folder).ok()) {
        let (root_text, settings) = (plain(root), plain(&settings));
        // Portable, with the settings beside the versions, is fine.
        if within(&root_text, &settings) || (within(&settings, &root_text) && settings != plain(&root.join("data"))) {
            return bad("is where Hex keeps its settings. Programs and settings need folders of their own");
        }
    }
    Ok(())
}
