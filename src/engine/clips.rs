//! Clips from other files for a figure of the scene. A dropped one plays on the figure at once, and nothing is written until
//! somebody takes it. Then the file goes beside the project's other animations, and the list beside the model says that the
//! model has one clip more. The model itself stays as it was made.
//!
//! Bones whose names say nothing are asked for, one after the other. The answers go into a rig file beside the model or the
//! file with the clips, whichever it is about, and a file with the same bones isn't asked about again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::Vec2;

use horizon::assets3d::clips::{ClipList, TakenClip, bones_of, list_of};
use horizon::motion::{self, Body, Carry, Mapping, Motion, MotionError, MotionFormat, Role, Way, carry_over, moved_bones};
use horizon::render3d::nanite::mesh3d::import::FolderFiles;
use horizon::render3d::nanite::mesh3d::rig::Clip;
use horizon::rig3d::{RigFile, file_of};
use horizon_core::Rect;
use horizon_ui::Paint;

use horizon_ui::dialogs::wrap_lines as wrap;
use horizon_ui::look::parts::fit;
use super::viewport3d::Chip;
use super::{Button, Hit, Region, label, pill, tool_button};

/// Bones that a message names. The rest are counted.
const NAMED: usize = 4;
/// The same for bones that a clip moves and the figure doesn't have. All of them are in the log.
const LOST: usize = 12;
/// The panel over the view without what it says at its foot, and the lines of that.
const PANEL: Vec2 = Vec2::new(300.0, 148.0);
const LINE: f32 = 19.0;
/// A row of buttons, and a bone that can be chosen.
const ROW: f32 = 34.0;
const OFFER: f32 = 24.0;
/// Bones that are offered at once.
const OFFERS: usize = 8;

/// The buttons of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Press {
    /// The next clip of the file, or the one before.
    Step(bool),
    Way,
    Feet,
    /// The bone that was asked for, as its number among those that can be it.
    Bone(usize),
    /// Shows the bones from this one on.
    Bones(usize),
    /// Takes the last answer back.
    Back,
    Take,
    /// Takes the clip away from the model again.
    Remove,
    Close,
}

/// What somebody said the joints of the file and those of the figure are.
type Hand = [BTreeMap<Role, String>; 2];
/// The rig files of both, in the same order.
type Rigs = [RigFile; 2];

/// Puts in what somebody said. What was known of the other bones stays.
fn put_in(rig: &mut RigFile, said: &BTreeMap<Role, String>) {
    rig.bones.retain(|role, name| !said.contains_key(role) && !said.values().any(|said| said == name));
    rig.bones.extend(said.clone());
}

/// What a trial adds to the rig files. They are read again when a clip is taken, as somebody may have changed them meanwhile.
#[derive(Clone, Default)]
struct Said {
    hand: Hand,
    /// What was known of the bones of the file from outside of the project, or from another file with the same bones. The file's
    /// own rig file in the project counts before it.
    brought: RigFile,
}

impl Said {
    /// What the rig file of a file with clips says with it.
    fn theirs(&self, now: RigFile) -> RigFile {
        let mut rig = if now.is_empty() { self.brought.clone() } else { now };
        if rig.bones.is_empty() {
            rig.bones = self.brought.bones.clone();
        }
        put_in(&mut rig, &self.hand[0]);
        rig
    }
}

/// A question for a bone that has to be known, and whose name says nothing.
struct Ask {
    /// 0 is the file and 1 the figure, as in [`Hand`].
    whose: usize,
    role: Role,
    /// The joints that can be it, with where they are.
    offers: Vec<(String, String)>,
    /// The first that is seen.
    first: usize,
}

/// What a file with clips and a figure have to do with each other, once both are read.
pub(super) struct Pair {
    from: Motion,
    to: Motion,
    /// What was mapped by hand before, for the file and for the figure.
    rigs: Rigs,
    /// See [`Said::brought`].
    brought: RigFile,
    list: ClipList,
    /// Where the file lies in the project, if it is in there already.
    place: Option<String>,
}

impl Pair {
    /// The names of the clips that the model has by itself.
    fn own(&self) -> Vec<String> {
        self.to.rig.clips.iter().map(|clip| clip.name.clone()).collect()
    }

    /// The rig files with what was said by hand.
    fn rigs_with(&self, hand: &Hand) -> Rigs {
        let mut rigs = self.rigs.clone();
        rigs.iter_mut().zip(hand).for_each(|(rig, said)| put_in(rig, said));
        rigs
    }

    /// Which bones the file and the figure have, as the engine will see it when it cooks the model.
    fn bodies(&self, [from, to]: &Rigs) -> [Body; 2] {
        [bones_of(&self.from, from, to), Mapping::of(&self.to.rig, &to.bones).body]
    }

    /// The next bone that has to be asked for.
    fn ask(&self, hand: &Hand) -> Option<Ask> {
        let rigs = self.rigs_with(hand);
        let bodies = self.bodies(&rigs);
        [&self.from, &self.to].into_iter().enumerate().find_map(|(whose, motion)| {
            let (body, joints) = (&bodies[whose], &motion.rig.joints);
            let role = *body.missing().first()?;
            let said: Vec<&str> = rigs[whose].bones.values().map(|name| &**name).collect();
            let hips = body.get(Role::Hips);
            let hangs = |joint: usize| {
                let above = |at: &usize| joints[*at].parent.map(|parent| parent as usize);
                hips.is_none_or(|hips| std::iter::successors(above(&joint), above).any(|at| at == hips))
            };
            let mut offers: Vec<(String, String)> = vec![];
            // Those that were taken for another bone by their name come last. The name can be wrong, and then that bone is asked
            // for next.
            let is_guessed =
                |number: usize| body.joints.iter().any(|(other, at)| *at as usize == number && Role::NEEDED.contains(other));
            let (guessed, free): (Vec<_>, Vec<_>) = joints.iter().enumerate().partition(|(number, _)| is_guessed(*number));
            for (number, joint) in free.into_iter().chain(guessed) {
                let is_said = said.contains(&&*joint.name);
                // Of two with the same name only the first can be meant.
                let is_first = joints.iter().position(|other| other.name == joint.name) == Some(number);
                if joint.name.is_empty() || is_said || !is_first || !hangs(number) {
                    continue;
                }
                let mut tried = body.clone();
                // What it was taken for by its name counts for less.
                tried.joints.retain(|_, at| *at as usize != number);
                tried.joints.insert(role, number as u32);
                if tried.is_sound(&motion.rig) {
                    let at = motion.stance.get(number).map_or(glam::Vec3::ZERO, |place| place.translation.into());
                    offers.push((joint.name.clone(), format!("{:.2} up, {:+.2} aside", at.y, at.x)));
                }
            }
            Some(Ask { whose, role, offers, first: 0 })
        })
    }
}

fn name_of(file: &Path) -> String {
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Reads the clips of a file, wherever it lies. Bones of `rig` that hang beside the body are hung on it.
fn read_motion(file: &Path, rig: &RigFile) -> Result<Motion, String> {
    let name = name_of(file);
    let cannot = |error: std::io::Error| format!("{name} can't be read: {error}");
    let folder = file.parent().unwrap_or(Path::new(""));
    let bytes = std::fs::read(file).map_err(cannot)?;
    let files = FolderFiles::new(folder).map_err(cannot)?;
    motion::read(&name, &bytes, &files, &rig.bones).map_err(|error| error.to_string())
}

/// Whether a dropped file is there for its clips and shows nothing by itself. A `.glb` may be either, so it is looked into.
pub(super) fn is_for_its_clips(file: &Path) -> bool {
    match MotionFormat::of(&name_of(file)) {
        Some(MotionFormat::Fbx | MotionFormat::Bvh) => true,
        Some(MotionFormat::Gltf) => {
            read_motion(file, &RigFile::default()).is_ok_and(|motion| !motion.has_mesh && !motion.rig.clips.is_empty())
        }
        None => false,
    }
}

/// The list beside a model. An empty one if there is none yet.
fn read_list(root: &Path, model: &str) -> Result<ClipList, String> {
    let list = list_of(model);
    match std::fs::read_to_string(root.join(&list)) {
        Ok(text) => ClipList::read(&text).map_err(|error| format!("{list} can't be read: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ClipList::default()),
        Err(error) => Err(format!("{list} can't be read: {error}")),
    }
}

fn rig_beside(file: &Path) -> PathBuf {
    PathBuf::from(file_of(&file.to_string_lossy().replace('\\', "/")))
}

/// The text of the rig file beside a model or a file with clips. `None` if there is none yet.
pub(super) fn rig_text(file: &Path) -> Result<Option<String>, String> {
    let beside = rig_beside(file);
    match std::fs::read_to_string(&beside) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{} can't be read: {error}", name_of(&beside))),
    }
}

/// What that text says. Nothing if there is none.
pub(super) fn rig_of_text(file: &Path, text: Option<&str>) -> Result<RigFile, String> {
    let read = |text| RigFile::read(text).map_err(|error| format!("{} can't be read: {error}", name_of(&rig_beside(file))));
    text.map_or(Ok(RigFile::default()), read)
}

/// The rig file beside a model or a file with clips. An empty one if there is none yet.
pub(super) fn read_rig(file: &Path) -> Result<RigFile, String> {
    rig_of_text(file, rig_text(file)?.as_deref())
}

/// What somebody mapped by hand for another file with the same bones, so that a whole pack is asked about only once.
fn mapped_alike(root: &Path, motion: &Motion) -> Option<RigFile> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(home(root)).ok()?.filter_map(|entry| Some(entry.ok()?.path())).collect();
    files.retain(|file| file.to_string_lossy().ends_with(".rig.hor"));
    files.sort();
    let has = |name: &String| name.is_empty() || motion.rig.joints.iter().any(|joint| joint.name == *name);
    let fits = |rig: &RigFile| {
        !rig.bones.is_empty() && rig.bones.values().all(has) && Mapping::of(&motion.rig, &rig.bones).body.missing().is_empty()
    };
    files.iter().find_map(|file| RigFile::read(&std::fs::read_to_string(file).ok()?).ok().filter(fits))
}

fn read_pair(root: &Path, file: &Path, model: &str) -> Result<Pair, String> {
    let place = place_of(root, file);
    // A copy that was taken before has a rig file of its own.
    let mut theirs = place.as_ref().map_or(Ok(RigFile::default()), |place| read_rig(&root.join(place)))?;
    let mut brought = RigFile::default();
    if theirs.is_empty() && !file.starts_with(root) {
        theirs = read_rig(file)?;
        brought = theirs.clone();
    }
    let mut from = read_motion(file, &theirs)?;
    if from.rig.clips.is_empty() {
        return Err(format!("{} has no clip in it", name_of(file)));
    }
    let own = read_rig(&root.join(model))?;
    if theirs.bones.is_empty()
        && !bones_of(&from, &theirs, &own).missing().is_empty()
        && let Some(alike) = mapped_alike(root, &from)
    {
        theirs.bones.clone_from(&alike.bones);
        brought.bones = alike.bones;
        from = read_motion(file, &theirs)?;
    }
    let cannot = |error: std::io::Error| format!("{model} can't be read: {error}");
    let bytes = std::fs::read(root.join(model)).map_err(cannot)?;
    let files = FolderFiles::in_project(root, model).map_err(cannot)?;
    let to = motion::read(model, &bytes, &files, &own.bones).map_err(|error| error.to_string())?;
    if to.rig.joints.is_empty() {
        return Err(format!("{model} has no bones that a clip could animate"));
    }
    let list = read_list(root, model)?;
    Ok(Pair { from, to, rigs: [theirs, own], brought, list, place })
}

/// Where a file lies in the project, itself or as a copy that was taken before.
fn place_of(root: &Path, file: &Path) -> Option<String> {
    let copy = home(root).join(file.file_name()?);
    let there = if file.starts_with(root) { file } else { Some(&*copy).filter(|copy| super::incoming::alike(file, copy))? };
    Some(there.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/"))
}

/// One clip of the file, as the figure would move by it, and which of the moved bones it can't take along.
fn make(pair: &Pair, which: usize, how: &Carry, hand: &Hand) -> Result<(Clip, Option<String>), String> {
    let clip = pair.from.rig.clips.get(which).ok_or("there is no such clip")?;
    let [body, own] = pair.bodies(&pair.rigs_with(hand));
    let made = carry_over(&pair.from, &body, clip, &pair.to, &own, how).map_err(|error| match error {
        MotionError::Unknown { missing } => {
            let whose = if own.missing().is_empty() { "the file" } else { "the character" };
            let named: Vec<_> = missing.iter().take(NAMED).map(|role| role.says()).collect();
            let more = missing.len().saturating_sub(NAMED);
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            format!("The bones of {whose} can't be mapped by their names. Missing: {}{more}", named.join(", "))
        }
        error => error.to_string(),
    })?;
    Ok((made, moved_bones(&pair.from, &body, clip, &pair.to, &own).says(LOST)))
}

/// Where the project keeps files with clips.
fn home(root: &Path) -> PathBuf {
    let assets = root.join("assets");
    if assets.is_dir() { assets.join("animations") } else { root.join("animations") }
}

/// What a clip is called that its file calls `from`. Programs put the skeleton in front of the name, or write one that is the
/// same for every clip. Then the file says more.
fn called(from: &str, file: &Path) -> String {
    let plain = |name: &str| {
        let words = name.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
        words.map(str::to_lowercase).collect::<Vec<_>>().join("_")
    };
    // `Armature|walk|BaseLayer` is a walk.
    let says = |name: &String| {
        let word = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        !["", "take", "layer", "baselayer", "base_layer", "animation", "anim", "action", "armatureaction", "armature_action", "armature",
            "scene", "unreal_take", "mixamo_com", "default"].contains(&word)
    };
    let named = from.rsplit('|').map(plain).find(says);
    let name = named.unwrap_or_else(|| plain(&file.file_stem().unwrap_or_default().to_string_lossy()));
    if name.is_empty() { "clip".into() } else { name }
}

/// A name for a clip that no other of the list has, and none of the model's `own`, which it would replace. One from the same
/// place in the same file is taken anew.
fn free_name(list: &ClipList, own: &[String], wanted: &str, file: &str, from: &str) -> String {
    if let Some(clip) = list.clips.iter().find(|clip| clip.file == file && clip.from == from) {
        return clip.name.clone();
    }
    let taken = |name: &str| list.clips.iter().any(|clip| clip.name == name) || own.iter().any(|own| own == name);
    let mut names = std::iter::once(wanted.to_owned()).chain((2..).map(|number| format!("{wanted}_{number}")));
    names.find(|name| !taken(name)).unwrap_or_else(|| wanted.to_owned())
}

/// What was taken: the name the clip has now, and the files that are new or others.
#[derive(Debug, PartialEq)]
pub(super) struct Taken {
    pub name: String,
    pub files: Vec<PathBuf>,
    /// The model had it until now.
    pub is_gone: bool,
}

/// Takes a clip out of the list of the model. Its file stays, another model may have clips from it.
fn remove(root: &Path, model: &str, name: &str) -> Result<Taken, String> {
    let mut list = read_list(root, model)?;
    list.clips.retain(|clip| clip.name != name);
    let path = write_list(root, model, &list)?;
    Ok(Taken { name: name.to_owned(), files: vec![path, root.join(model)], is_gone: true })
}

fn write_list(root: &Path, model: &str, list: &ClipList) -> Result<PathBuf, String> {
    write_beside(root, &list_of(model), &list.write()?)
}

/// Writes a file of the project as a whole or not at all. A list that is half written would take all clips from the model.
pub(super) fn write_beside(root: &Path, inside: &str, text: &str) -> Result<PathBuf, String> {
    let path = root.join(inside);
    let part = path.with_added_extension("part");
    let written = std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written.map_err(|error| format!("{inside} can't be written: {error}"))?;
    Ok(path)
}

/// Changes the rig file beside a model or a file with clips, which has its own, since another model may have clips from it. It is
/// read right before, so that nothing is lost that somebody wrote into it. Gives back the file if it is new or another one now.
fn change_rig(root: &Path, of: &str, change: impl FnOnce(RigFile) -> RigFile) -> Result<Option<PathBuf>, String> {
    let before = read_rig(&root.join(of))?;
    let rig = change(before.clone());
    if rig.is_empty() || rig == before {
        return Ok(None);
    }
    write_beside(root, &file_of(of), &rig.write()?).map(Some)
}

/// Brings the file into the project and writes the clip into the list of the model, and what was said of the bones beside both.
/// `own` are the clips that the model has by itself, and `which` is the number of the clip that the file calls `from`.
fn take(
    root: &Path,
    file: &Path,
    (model, own): (&str, &[String]),
    (which, from): (usize, &str),
    how: Carry,
    said: &Said,
) -> Result<Taken, String> {
    // They are read before anything is copied, so that a mistake in one of them leaves everything as it was.
    let mut list = read_list(root, model)?;
    read_rig(&root.join(model))?;
    let there = if file.starts_with(root) { file.to_owned() } else { super::incoming::take_in(&home(root), file)? };
    let inside = there.strip_prefix(root).map_err(|_| "the file is outside of the project".to_owned())?;
    let inside = inside.to_string_lossy().replace('\\', "/");
    // A clip whose name says nothing is called like its file, and the copy is called otherwise if there was such a file already.
    let there_from = if there.file_stem() == file.file_stem() {
        from.to_owned()
    } else {
        let copy = read_motion(&there, &said.theirs(read_rig(&there)?))?;
        copy.rig.clips.get(which).ok_or_else(|| format!("{} has no clip {from}", name_of(&there)))?.name.clone()
    };
    let name = free_name(&list, own, &called(from, file), &inside, &there_from);
    let clip = TakenClip { name: name.clone(), file: inside.clone(), from: there_from, how };
    match list.clips.iter_mut().find(|other| other.name == name) {
        Some(other) => *other = clip,
        None => list.clips.push(clip),
    }
    // The bones come first, so that whoever cooks the model in between doesn't make the clip without them.
    let theirs = change_rig(root, &inside, |rig| said.theirs(rig))?;
    let own_rig = change_rig(root, model, |mut rig| {
        put_in(&mut rig, &said.hand[1]);
        rig
    })?;
    let path = write_list(root, model, &list)?;
    // The model comes too: it is made anew, although its own file is the same.
    let files = [there, path, root.join(model)].into_iter().chain(theirs).chain(own_rig).collect();
    Ok(Taken { name, files, is_gone: false })
}

/// Work on a thread of its own, and what comes of it.
type Work<T> = Receiver<Result<T, String>>;

fn work<T: Send + 'static>(what: impl FnOnce() -> Result<T, String> + Send + 'static) -> Work<T> {
    let (send, receive) = channel();
    let failed = send.clone();
    let run = move || {
        let _ = send.send(what());
    };
    if let Err(error) = std::thread::Builder::new().name("clips".into()).spawn(run) {
        let _ = failed.send(Err(format!("There is no thread for it: {error}")));
    }
    receive
}

/// Takes the result once it is there.
fn finished<T>(work: &mut Option<Work<T>>) -> Option<Result<T, String>> {
    let result = match work.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("The file could not be worked through".into()),
    };
    *work = None;
    Some(result)
}

/// A clip that is looked at on a figure and not taken yet.
pub(super) struct Trial {
    root: PathBuf,
    pub file: PathBuf,
    /// The model of the figure, as the scene names it, and the entity that has it.
    pub model: String,
    pub index: usize,
    pub entity: String,
    reads: Option<Work<Pair>>,
    makes: Option<Work<(Clip, Option<String>)>>,
    takes: Option<Work<Taken>>,
    pair: Option<Arc<Pair>>,
    which: usize,
    how: Carry,
    hand: Hand,
    /// What was answered, the last one at the end.
    answers: Vec<(usize, Role)>,
    ask: Option<Ask>,
    /// The clip on the figure. The one before stays until the next is made.
    shown: Option<Arc<Clip>>,
    /// Which bones of the file it does without, see [`make`].
    lost: Option<String>,
    pub wrong: Option<String>,
}

impl Trial {
    pub fn new(root: &Path, file: PathBuf, model: String, index: usize, entity: String) -> Self {
        let (from, beside, whose) = (file.clone(), root.to_owned(), model.clone());
        Self {
            root: root.to_owned(),
            file,
            model,
            index,
            entity,
            reads: Some(work(move || read_pair(&beside, &from, &whose))),
            makes: None,
            takes: None,
            pair: None,
            which: 0,
            how: Carry::default(),
            hand: Hand::default(),
            answers: vec![],
            ask: None,
            shown: None,
            lost: None,
            wrong: None,
        }
    }

    /// Takes what is finished. Something is said once the clip belongs to the model.
    pub fn poll(&mut self) -> Option<Taken> {
        match finished(&mut self.reads) {
            Some(Ok(pair)) => {
                self.pair = Some(Arc::new(pair));
                self.go_on();
            }
            Some(Err(why)) => self.wrong = Some(why),
            None => {}
        }
        match finished(&mut self.makes) {
            Some(Ok((clip, lost))) => (self.shown, self.lost, self.wrong) = (Some(Arc::new(clip)), lost, None),
            Some(Err(why)) => (self.shown, self.lost, self.wrong) = (None, None, Some(why)),
            None => {}
        }
        match finished(&mut self.takes)? {
            Ok(taken) => Some(taken),
            Err(why) => {
                self.wrong = Some(why);
                None
            }
        }
    }

    /// Whether something is still on its way.
    pub fn is_busy(&self) -> bool {
        self.reads.is_some() || self.makes.is_some() || self.takes.is_some()
    }

    pub fn is_being_taken(&self) -> bool {
        self.takes.is_some()
    }

    pub fn shown(&self) -> Option<&Arc<Clip>> {
        self.shown.as_ref()
    }

    /// Whether what is seen is what one gets.
    pub fn can_be_taken(&self) -> bool {
        self.shown.is_some() && !self.is_busy() && self.wrong.is_none()
    }

    /// Asks for the next bone, or makes the clip once all are known.
    fn go_on(&mut self) {
        self.ask = self.pair.as_ref().and_then(|pair| pair.ask(&self.hand));
        self.make();
    }

    fn make(&mut self) {
        let Some(pair) = self.pair.clone() else { return };
        if self.ask.is_some() {
            (self.makes, self.shown, self.wrong) = (None, None, None);
            return;
        }
        let (which, how, hand) = (self.which, self.how, self.hand.clone());
        // One that is still being made for the choice before is not waited for.
        self.makes = Some(work(move || make(&pair, which, &how, &hand)));
    }

    /// The bone that was asked for is this one of those that can be it.
    fn answer(&mut self, number: usize) {
        if self.is_being_taken() {
            return;
        }
        let Some((name, _)) = self.ask.as_ref().and_then(|ask| ask.offers.get(number)).cloned() else { return };
        if let Some(ask) = self.ask.take() {
            self.hand[ask.whose].insert(ask.role, name);
            self.answers.push((ask.whose, ask.role));
            self.go_on();
        }
    }

    fn take_back(&mut self) {
        if !self.is_being_taken()
            && let Some((whose, role)) = self.answers.pop()
        {
            self.hand[whose].remove(&role);
            self.go_on();
        }
    }

    /// What the model calls the clip that is seen, if it has it already.
    pub fn owned(&self) -> Option<&str> {
        let (which, clips) = self.clips();
        let (pair, from) = (self.pair.as_ref()?, clips.get(which)?);
        let is_it = |clip: &&TakenClip| Some(&clip.file) == pair.place.as_ref() && clip.from == from.name;
        pair.list.clips.iter().find(is_it).map(|clip| &*clip.name)
    }

    /// The clips of the file, and which of them is seen.
    pub fn clips(&self) -> (usize, &[Clip]) {
        (self.which, self.pair.as_ref().map_or(&[], |pair| &pair.from.rig.clips))
    }

    /// Goes on to the next clip of the file or back to the one before, and round at its ends.
    pub fn step(&mut self, forward: bool) {
        let count = self.clips().1.len();
        if count > 1 && !self.is_being_taken() {
            self.which = (self.which + if forward { 1 } else { count - 1 }) % count;
            self.make();
        }
    }

    pub fn goes_its_way(&self) -> bool {
        self.how.way == Way::Root
    }

    pub fn turn_way(&mut self) {
        if !self.is_being_taken() {
            self.how.way = if self.goes_its_way() { Way::InPlace } else { Way::Root };
            self.make();
        }
    }

    pub fn holds_feet(&self) -> bool {
        self.how.feet
    }

    pub fn turn_feet(&mut self) {
        if !self.is_being_taken() {
            self.how.feet = !self.how.feet;
            self.make();
        }
    }

    /// A button of the panel was clicked. Whether that was the end of it.
    pub fn press(&mut self, press: Press) -> bool {
        match press {
            Press::Step(forward) => self.step(forward),
            Press::Way => self.turn_way(),
            Press::Feet => self.turn_feet(),
            Press::Bone(number) => self.answer(number),
            Press::Bones(first) => {
                if let Some(ask) = self.ask.as_mut().filter(|ask| first < ask.offers.len()) {
                    ask.first = first;
                }
            }
            Press::Back => self.take_back(),
            Press::Take => self.take(),
            Press::Remove => self.remove(),
            Press::Close => return !self.is_being_taken(),
        }
        false
    }

    /// What the model calls the clip, or will once it has it.
    fn name(&self, from: &str) -> String {
        let Some(pair) = &self.pair else { return from.to_owned() };
        free_name(&pair.list, &pair.own(), &called(from, &self.file), pair.place.as_deref().unwrap_or(""), from)
    }

    /// What the foot of the panel says, and whether that is bad news.
    fn says(&self) -> (String, bool) {
        if let Some(why) = &self.wrong {
            return (format!("{why}."), true);
        }
        if self.is_being_taken() {
            return ("The list of the model is written...".into(), false);
        }
        if let Some(ask) = &self.ask {
            let whose = if ask.whose == 0 { name_of(&self.file) } else { self.entity.clone() };
            let which = if ask.offers.is_empty() { "No bone can be" } else { "Which bone is" };
            return (format!("{which} the {} of {whose}?", ask.role.says()), ask.offers.is_empty());
        }
        match &self.shown {
            Some(clip) => {
                let from = format!("{:.1} s, from {}", clip.seconds, name_of(&self.file));
                let name = self.name(&clip.name);
                let from = if name == clip.name { from } else { format!("{from}. The model calls it {name}") };
                (self.lost.as_ref().map_or(from.clone(), |lost| format!("{from}. {lost}.")), false)
            }
            None => (format!("Reads {}...", name_of(&self.file)), false),
        }
    }

    /// Writes it, on a thread, since the file may be large.
    pub fn take(&mut self) {
        let (which, clips) = self.clips();
        let Some(from) = clips.get(which).map(|clip| clip.name.clone()).filter(|_| self.can_be_taken()) else { return };
        let (root, file, model, how) = (self.root.clone(), self.file.clone(), self.model.clone(), self.how);
        let (brought, own) = self.pair.as_ref().map(|pair| (pair.brought.clone(), pair.own())).unwrap_or_default();
        let said = Said { hand: self.hand.clone(), brought };
        self.takes = Some(work(move || take(&root, &file, (&model, &own), (which, &from), how, &said)));
    }

    fn remove(&mut self) {
        if self.is_being_taken() {
            return;
        }
        let Some(name) = self.owned().map(str::to_owned) else { return };
        let (root, model) = (self.root.clone(), self.model.clone());
        self.takes = Some(work(move || remove(&root, &model, &name)));
    }
}

/// The panel of a trial, in the corner of the view.
pub(super) fn paint(ctx: &mut Paint<'_>, area: Rect, trial: &Trial, hits: &mut Vec<Region>) {
    let (says, is_bad) = trial.says();
    let lines = wrap(ctx.font, &says, 13.0, PANEL.x - 24.0);
    let more = if trial.owned().is_some() { ROW } else { 0.0 } + if trial.answers.is_empty() { 0.0 } else { ROW };
    let height = PANEL.y + lines.len() as f32 * LINE + more;
    // As many bones as there is room for, with a row to go on to the others.
    let room = ((area.height - 76.0 - height - ROW) / OFFER).max(1.0) as usize;
    let count = trial.ask.as_ref().map_or(0, |ask| ask.offers.len());
    let seen = room.min(OFFERS);
    let bones = seen.min(count) as f32 * OFFER + if count > seen { ROW } else { 0.0 };
    let panel = Rect::new(area.x + 8.0, area.y + 68.0, PANEL.x, height + bones);
    if panel.right() > area.right() || panel.bottom() > area.bottom() {
        return;
    }
    ctx.canvas.rounded_rect(panel, 6.0, ctx.theme.popup());
    ctx.canvas.stroke_rect(panel, 6.0, 1.0, ctx.theme.line());
    let hit = |press| Hit::View3D(Chip::Clip(press));
    hits.push(Region::new(panel, Hit::View3D(Chip::Panel), ""));
    let (left, width) = (panel.x + 12.0, panel.width - 24.0);
    let title = fit(ctx.font, &format!("A clip for {}", trial.entity), 13.0, width);
    label(ctx.canvas, ctx.font, &title, left, panel.y + 10.0, ctx.theme.text);

    let (which, clips) = trial.clips();
    let row = panel.y + 36.0;
    let name = clips.get(which).map_or("", |clip| &*clip.name);
    let several = clips.len() > 1;
    let name = if several { format!("{name}  {} of {}", which + 1, clips.len()) } else { name.to_owned() };
    let room = if several { width - 72.0 } else { width };
    let name = fit(ctx.font, &name, 13.0, room);
    let middle = panel.center().x - ctx.font.measure(&name, 13.0).x * 0.5;
    label(ctx.canvas, ctx.font, &name, middle, row + 5.0, ctx.theme.text);
    if several {
        for (x, sign, forward, hint) in
            [(left, "‹", false, "Previous clip"), (left + width - 28.0, "›", true, "Next clip")]
        {
            let rect = Rect::new(x, row, 28.0, 26.0);
            pill(ctx, rect, sign, false);
            hits.push(Region::new(rect, hit(Press::Step(forward)), hint));
        }
    }

    let half = (width - 6.0) * 0.5;
    let row = row + 34.0;
    let way = Rect::new(left, row, half, 26.0);
    pill(ctx, way, "Root motion", trial.goes_its_way());
    let hint = "On, the clip moves the character over the ground, for Animator3D's root_motion. Off, it plays in place, as for a walk that a script moves";
    hits.push(Region::new(way, hit(Press::Way), hint));
    let feet = Rect::new(left + half + 6.0, row, half, 26.0);
    pill(ctx, feet, "Foot locking", trial.holds_feet());
    hits.push(Region::new(feet, hit(Press::Feet), "Keeps a planted foot in its place, although this character has other legs"));

    let row = row + 34.0;
    for (number, line) in lines.iter().enumerate() {
        let ink = if is_bad { ctx.theme.danger } else { ctx.theme.quiet() };
        label(ctx.canvas, ctx.font, line, left, row + number as f32 * LINE, ink);
    }
    let mut row = row + lines.len() as f32 * LINE;
    if let Some(ask) = &trial.ask {
        for (number, (name, place)) in ask.offers.iter().enumerate().skip(ask.first).take(seen) {
            let rect = Rect::new(left, row + (number - ask.first) as f32 * OFFER, width, OFFER - 2.0);
            ctx.canvas.rounded_rect(rect, 4.0, ctx.theme.filled());
            let wide = ctx.font.measure(place, 13.0).x;
            label(ctx.canvas, ctx.font, place, rect.right() - wide - 6.0, rect.y + 3.0, ctx.theme.quiet());
            let name = fit(ctx.font, name, 13.0, (width - wide - 20.0).max(40.0));
            label(ctx.canvas, ctx.font, &name, left + 6.0, rect.y + 3.0, ctx.theme.text);
            hits.push(Region::new(rect, hit(Press::Bone(number)), "This one. The numbers say where it is in its file"));
        }
        row += seen.min(count) as f32 * OFFER;
        if count > seen {
            let back = ask.first.saturating_sub(seen);
            let on = if ask.first + seen < count { ask.first + seen } else { ask.first };
            for (x, sign, first, hint) in
                [(left, "‹", back, "Previous bones"), (left + half + 6.0, "›", on, "More bones")]
            {
                let rect = Rect::new(x, row, half, 26.0);
                pill(ctx, rect, sign, false);
                hits.push(Region::new(rect, hit(Press::Bones(first)), hint));
            }
            row += ROW;
        }
    }
    if !trial.answers.is_empty() {
        let rect = Rect::new(left, row, width, 26.0);
        pill(ctx, rect, "Undo last bone", false);
        hits.push(Region::new(rect, hit(Press::Back), "Asks for the bone you chose last once more"));
        row += ROW;
    }
    if let Some(name) = trial.owned() {
        let rect = Rect::new(left, row, width, 26.0);
        pill(ctx, rect, &fit(ctx.font, &format!("Remove {name} from the character"), 13.0, width - 12.0), false);
        hits.push(Region::new(rect, hit(Press::Remove), "The model has this clip already. Its file stays in the project"));
    }

    let row = panel.bottom() - 36.0;
    let take = Rect::new(left, row, half, 26.0);
    let look = if trial.can_be_taken() { Button::Go } else { Button::Off };
    tool_button(ctx, take, "Import clip", look, false);
    hits.push(Region::new(take, hit(Press::Take), "Brings the file into the project and gives the model this clip"));
    let close = Rect::new(left + half + 6.0, row, half, 26.0);
    tool_button(ctx, close, "Close", Button::Plain, false);
    hits.push(Region::new(close, hit(Press::Close), "Leaves the project as it is"));
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::super::character::plain_figure;
    use super::*;
    use horizon::motion::Side;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("hex-clips-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A person of a few joints in the names of motion capture, who bends one arm within a second.
    fn wave() -> String {
        let end = "End Site\n{\nOFFSET 0 5 0\n}\n";
        let joint = |name: &str, at: &str, inside: &str| {
            format!("JOINT {name}\n{{\nOFFSET {at}\nCHANNELS 3 Zrotation Xrotation Yrotation\n{inside}}}\n")
        };
        let arm = |side: &str, x: i32| {
            let hand = joint(&format!("{side}Hand"), &format!("{} 0 0", x * 25), end);
            let forearm = joint(&format!("{side}ForeArm"), &format!("{} 0 0", x * 28), &hand);
            joint(&format!("{side}Arm"), &format!("{} 20 0", x * 18), &forearm)
        };
        let leg = |side: &str, x: i32| {
            let foot = joint(&format!("{side}Foot"), "0 -42 0", &joint(&format!("{side}ToeBase"), "0 -6 12", end));
            joint(&format!("{side}UpLeg"), &format!("{} -5 0", x * 9), &joint(&format!("{side}Leg"), "0 -42 0", &foot))
        };
        let neck = joint("Neck", "0 25 0", &joint("Head", "0 10 0", end));
        let chest = joint("Spine1", "0 15 0", &(neck + &arm("Left", 1) + &arm("Right", -1)));
        let body = joint("Spine", "0 10 0", &chest) + &leg("Left", 1) + &leg("Right", -1);
        let joints = 1 + body.matches("JOINT").count();
        let elbow = 1 + body.split("JOINT").skip(1).position(|joint| joint.trim_start().starts_with("LeftForeArm")).unwrap();
        let frame = |bend: f32| {
            let mut line = "0 95 0".to_owned();
            for joint in 0..joints {
                line += &format!(" 0 0 {}", if joint == elbow { bend } else { 0.0 });
            }
            line + "\n"
        };
        let frames: String = (0..=30).map(|at| frame(at as f32 * 3.0)).collect();
        format!(
            "HIERARCHY\nROOT Hips\n{{\nOFFSET 0 0 0\nCHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation\n{body}}}\n\
             MOTION\nFrames: 31\nFrame Time: 0.033333\n{frames}"
        )
    }

    fn project(name: &str) -> (Folder, Folder) {
        let (outside, project) = (Folder::new(&format!("{name}-from")), Folder::new(&format!("{name}-to")));
        std::fs::write(outside.0.join("wave.bvh"), wave()).unwrap();
        std::fs::create_dir_all(project.0.join("assets/models")).unwrap();
        std::fs::write(project.0.join("assets/models/figure.glb"), plain_figure()).unwrap();
        (outside, project)
    }

    fn wait(trial: &mut Trial) -> Option<Taken> {
        let begun = Instant::now();
        while trial.is_busy() {
            if let Some(taken) = trial.poll() {
                return Some(taken);
            }
            assert!(begun.elapsed() < Duration::from_secs(60), "it takes for ever");
            std::thread::sleep(Duration::from_millis(5));
        }
        trial.poll()
    }

    #[test]
    fn a_clip_is_seen_first_and_written_only_when_it_is_taken() {
        let (outside, project) = project("seen");
        let (file, model) = (outside.0.join("wave.bvh"), "assets/models/figure.glb".to_owned());
        assert!(is_for_its_clips(&file));
        assert!(!is_for_its_clips(&project.0.join(&model)), "a figure is a model, whatever clips it has");
        let mut trial = Trial::new(&project.0, file, model.clone(), 0, "Player".into());
        assert!(wait(&mut trial).is_none());
        assert_eq!(trial.wrong, None);
        let clip = trial.shown().unwrap().clone();
        assert_eq!((trial.clips().1.len(), &*clip.name), (1, "wave"));
        assert!((clip.seconds - 1.0).abs() < 0.01, "{}", clip.seconds);
        let list = project.0.join("assets/models/figure.clips.hor");
        assert!(!list.exists() && !project.0.join("assets/animations").exists(), "it is only looked at");
        trial.turn_way();
        assert!(!trial.can_be_taken(), "what is seen isn't what was chosen yet");
        wait(&mut trial);
        trial.take();
        let taken = wait(&mut trial).unwrap();
        assert_eq!(taken.name, "wave");
        assert!(project.0.join("assets/animations/wave.bvh").is_file());
        let read = ClipList::read(&std::fs::read_to_string(&list).unwrap()).unwrap();
        assert_eq!((read.clips.len(), &*read.clips[0].file), (1, "assets/animations/wave.bvh"));
        assert_eq!(read.clips[0].how.way, Way::Root);
        assert!(taken.files.contains(&project.0.join(&model)), "the model is to be made anew");
        assert!(!list.with_added_extension("part").exists());
    }

    #[test]
    fn a_face_comes_along_with_the_clip_of_another_file() {
        let (outside, project) = project("face");
        let file = outside.0.join("blinks.glb");
        std::fs::write(&file, plain_figure()).unwrap();
        let mut trial = Trial::new(&project.0, file, "assets/models/figure.glb".into(), 0, "Player".into());
        wait(&mut trial);
        while trial.shown().unwrap().name != "blink" {
            trial.step(true);
            wait(&mut trial);
        }
        let joints = &trial.pair.as_ref().unwrap().to.rig.joints;
        let moved: Vec<_> = trial.shown().unwrap().tracks.iter().map(|(joint, _)| &*joints[*joint as usize].name).collect();
        assert!(moved.contains(&"LeftUpperLid") && moved.contains(&"RightUpperLid"), "{moved:?}");
        assert_eq!(trial.lost, None);
    }

    #[test]
    fn a_clip_that_is_taken_twice_is_there_once_and_another_one_gets_its_own_name() {
        let (outside, project) = project("twice");
        let (file, model) = (outside.0.join("wave.bvh"), "assets/models/figure.glb");
        let names = |how| take(&project.0, &file, (model, &[]), (0, "wave"), how, &Said::default()).unwrap().name;
        assert_eq!([names(Carry::default()), names(Carry { feet: false, ..Carry::default() })], ["wave", "wave"]);
        let list = read_list(&project.0, model).unwrap();
        assert_eq!((list.clips.len(), list.clips[0].how.feet), (1, false));
        // Another file of the same name.
        std::fs::write(&file, wave().replace("Frames: 31", "Frames: 31 ")).unwrap();
        assert_eq!([names(Carry::default()), names(Carry::default())], ["wave_2", "wave_2"]);
        let list = read_list(&project.0, model).unwrap();
        assert_eq!(list.clips.len(), 2);
        // Whoever cooks the model finds each of them in its file.
        for clip in &list.clips {
            let motion = read_motion(&project.0.join(&clip.file), &RigFile::default()).unwrap();
            assert!(motion.rig.clips.iter().any(|there| there.name == clip.from), "{} has no clip {}", clip.file, clip.from);
        }
        // The clips that the model was made with stay.
        let file = outside.0.join("idle.bvh");
        std::fs::write(&file, wave()).unwrap();
        let own = ["idle".to_owned()];
        let taken = take(&project.0, &file, (model, &own), (0, "idle"), Carry::default(), &Said::default()).unwrap();
        assert_eq!(taken.name, "idle_2");
        assert!(!taken.files.iter().any(|file| file.to_string_lossy().ends_with(".rig.hor")), "nobody said anything about bones");
    }

    #[test]
    fn a_clip_whose_name_says_nothing_is_called_like_its_file() {
        let file = Path::new("downloads/Sword Slash (1).fbx");
        for (from, name) in [
            ("wave", "wave"),
            ("Walk_Loop", "walk_loop"),
            ("Armature|Run Fast|BaseLayer", "run_fast"),
            ("rig|Jump", "jump"),
            ("mixamo.com", "sword_slash_1"),
            ("Armature|mixamo.com|Layer0", "sword_slash_1"),
            ("Take 001", "sword_slash_1"),
            ("", "sword_slash_1"),
            ("take_off", "take_off"),
        ] {
            assert_eq!(called(from, file), name, "{from}");
        }
        assert_eq!(called("Take 001", Path::new("___.fbx")), "clip");
    }

    #[test]
    fn a_bone_that_nobody_knows_is_asked_for_once() {
        let (outside, project) = project("asked");
        let file = outside.0.join("wave.bvh");
        // Both hang lower than on the other side, so that where they lie says nothing either.
        let text = wave().replace("LeftArm\n{\nOFFSET 18 20 0", "Thing_1\n{\nOFFSET 18 8 0");
        let text = text.replace("RightUpLeg\n{\nOFFSET -9 -5 0", "Thing_2\n{\nOFFSET -9 -17 0");
        assert!(text.contains("Thing_1") && text.contains("Thing_2"));
        std::fs::write(&file, text).unwrap();
        let model = "assets/models/figure.glb";
        let mut trial = Trial::new(&project.0, file.clone(), model.into(), 0, "Player".into());
        wait(&mut trial);
        let asked = |trial: &Trial| trial.ask.as_ref().map(|ask| (ask.whose, ask.role));
        let first = asked(&trial).expect("it asks");
        assert!(!trial.can_be_taken() && trial.wrong.is_none() && trial.shown().is_none());
        assert!(trial.says().0.contains(&first.1.says()), "{}", trial.says().0);
        let bone_for = |role: Role| match role {
            Role::UpperArm(Side::Left) => "Thing_1",
            Role::UpperLeg(Side::Right) => "Thing_2",
            role => panic!("{role:?} has a name that says it"),
        };
        let mut roles = vec![];
        while let Some((whose, role)) = asked(&trial) {
            assert_eq!(whose, 0, "the figure's own bones are known");
            assert!(roles.len() < 11, "it asks for ever: {roles:?}");
            let ask = trial.ask.as_ref().unwrap();
            let names: Vec<_> = ask.offers.iter().map(|(name, _)| &**name).collect();
            let wanted = bone_for(role);
            assert!(!names.contains(&"Head"), "a head can't be the {}: {names:?}", role.says());
            let number = names.iter().position(|name| *name == wanted);
            trial.press(Press::Bone(number.unwrap_or_else(|| panic!("{wanted} isn't among {names:?}"))));
            roles.push(role);
        }
        wait(&mut trial);
        assert_eq!(trial.wrong, None);
        assert!(trial.can_be_taken() && roles.len() == 2, "{roles:?}");
        // The last answer can be taken back, and is asked for again.
        trial.press(Press::Back);
        assert_eq!(asked(&trial).map(|(_, role)| role), roles.last().copied());
        assert!(!trial.can_be_taken());
        let names = &trial.ask.as_ref().unwrap().offers;
        let number = names.iter().position(|(name, _)| name == bone_for(roles[1])).unwrap();
        trial.press(Press::Bone(number));
        wait(&mut trial);
        assert!(trial.can_be_taken(), "{:?}", trial.wrong);
        trial.take();
        assert_eq!(wait(&mut trial).unwrap().name, "wave");
        let rig = read_rig(&project.0.join("assets/animations/wave.bvh")).unwrap();
        assert!(rig.bones.values().any(|name| name.starts_with("Thing_")), "{rig:?}");
        assert!(read_rig(&project.0.join(model)).unwrap().is_empty(), "the figure's own bones were known");
        // Whoever comes with the same bones again isn't asked, whatever the file is called.
        let other = outside.0.join("salute.bvh");
        std::fs::copy(&file, &other).unwrap();
        for file in [file, other] {
            let mut trial = Trial::new(&project.0, file, model.into(), 0, "Player".into());
            wait(&mut trial);
            assert!(trial.ask.is_none() && trial.can_be_taken(), "{:?}", trial.wrong);
            trial.take();
            let taken = wait(&mut trial).unwrap();
            let motion = read_motion(&taken.files[0], &RigFile::default()).unwrap();
            let own = read_rig(&taken.files[0]).unwrap();
            assert!(bones_of(&motion, &own, &RigFile::default()).missing().is_empty(), "the engine finds them as well");
        }
    }

    #[test]
    fn what_somebody_wrote_into_the_rig_files_meanwhile_stays() {
        let (outside, project) = project("meanwhile");
        let text = wave().replace("LeftArm\n{\nOFFSET 18 20 0", "Thing_1\n{\nOFFSET 18 8 0");
        let (file, model) = (outside.0.join("wave.bvh"), "assets/models/figure.glb");
        let copy = project.0.join("assets/animations/wave.bvh");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(&file, &text).unwrap();
        std::fs::write(&copy, &text).unwrap();
        let sized = |of: &Path, radius: f32| {
            let mut rig = read_rig(of).unwrap();
            rig.colliders.insert("head".into(), horizon::rig3d::ColliderEdit { radius: Some(radius), height: None });
            let path = of.with_extension("rig.hor");
            std::fs::write(path, rig.write().unwrap()).unwrap();
        };
        let head = |of: &Path| read_rig(of).unwrap().colliders.get("head").and_then(|edit| edit.radius);
        let (arm, own_arm) = (Role::UpperArm(Side::Left), "somebody's arm");
        // Once from the project itself, then from where the file came from.
        for (file, radius) in [(&copy, 0.2), (&file, 0.3)] {
            let mut trial = Trial::new(&project.0, file.clone(), model.into(), 0, "Player".into());
            wait(&mut trial);
            while let Some(ask) = &trial.ask {
                let number = ask.offers.iter().position(|(name, _)| name == "Thing_1").expect("it is one of them");
                trial.press(Press::Bone(number));
            }
            wait(&mut trial);
            assert!(trial.can_be_taken(), "{:?}", trial.wrong);
            sized(&copy, radius);
            sized(&project.0.join(model), radius + 0.05);
            // The figure's names say everything, so nobody is asked for its bones.
            trial.hand[1].insert(arm, own_arm.into());
            trial.take();
            let taken = wait(&mut trial).unwrap();
            assert_eq!(head(&copy), Some(radius));
            assert_eq!(head(&project.0.join(model)), Some(radius + 0.05));
            assert_eq!(read_rig(&copy).unwrap().bones.get(&arm).map(String::as_str), Some("Thing_1"));
            assert_eq!(read_rig(&project.0.join(model)).unwrap().bones.get(&arm).map(String::as_str), Some(own_arm));
            assert_eq!(taken.name, "wave");
        }
        assert!(!outside.0.join("wave.rig.hor").exists(), "nothing is written outside of the project");
        // What somebody took back meanwhile doesn't come back.
        let mut trial = Trial::new(&project.0, copy.clone(), model.into(), 0, "Player".into());
        wait(&mut trial);
        let mut rig = read_rig(&project.0.join(model)).unwrap();
        rig.bones.clear();
        std::fs::write(project.0.join("assets/models/figure.rig.hor"), rig.write().unwrap()).unwrap();
        trial.take();
        wait(&mut trial).unwrap();
        assert!(read_rig(&project.0.join(model)).unwrap().bones.is_empty());
    }

    #[test]
    fn a_clip_can_be_taken_away_again_and_its_file_stays() {
        let (outside, project) = project("away");
        let (file, model) = (outside.0.join("wave.bvh"), "assets/models/figure.glb");
        let trial = || {
            let mut trial = Trial::new(&project.0, file.clone(), model.into(), 0, "Player".into());
            wait(&mut trial);
            trial
        };
        let mut first = trial();
        assert_eq!(first.owned(), None);
        first.press(Press::Remove);
        assert!(!first.is_busy(), "there is nothing to take away");
        first.take();
        wait(&mut first).unwrap();
        let mut second = trial();
        assert_eq!(second.owned(), Some("wave"));
        second.press(Press::Remove);
        let taken = wait(&mut second).unwrap();
        assert!(taken.is_gone && taken.files.contains(&project.0.join(model)), "{taken:?}");
        assert!(read_list(&project.0, model).unwrap().clips.is_empty());
        assert!(project.0.join("assets/animations/wave.bvh").is_file());
        assert_eq!(trial().owned(), None);
    }

    #[test]
    fn what_can_not_be_read_ends_in_a_message_and_leaves_the_project_alone() {
        let (outside, project) = project("broken");
        let model = "assets/models/figure.glb";
        for (name, text) in [("cut.bvh", &wave()[..400]), ("empty.fbx", ""), ("words.glb", "no model at all")] {
            let file = outside.0.join(name);
            std::fs::write(&file, text).unwrap();
            let mut trial = Trial::new(&project.0, file, model.into(), 0, "Player".into());
            wait(&mut trial);
            assert!(trial.wrong.as_ref().is_some_and(|why| why.contains(name)), "{name}: {:?}", trial.wrong);
            assert!(!trial.can_be_taken());
            trial.take();
            assert!(!trial.is_busy());
        }
        // Whoever made a mistake in the list doesn't lose it.
        let list = project.0.join("assets/models/figure.clips.hor");
        std::fs::write(&list, "let clips = { clips: [ };").unwrap();
        let wave = outside.0.join("wave.bvh");
        let error = take(&project.0, &wave, (model, &[]), (0, "wave"), Carry::default(), &Said::default()).unwrap_err();
        assert!(error.contains("figure.clips.hor"), "{error}");
        assert_eq!(std::fs::read_to_string(&list).unwrap(), "let clips = { clips: [ };");
        assert!(!project.0.join("assets/animations").exists());
    }
}
