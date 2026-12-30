//! The Rig Editor: which bone of a model is which humanoid bone, and whether the colliders and joint limits of its ragdoll fit.
//! Whatever somebody does here is a step of a [`RigEdit`], and ends up in the rig file beside the model.
//!
//! The state, the actions, the keys, the panels and what is drawn over the model need no world, so they are tested without a
//! window. Only [`tab`] has the viewport, and lends them its camera.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use horizon::components3d::RagdollShape;
use horizon::motion::{ByHand, MappingState, Role};
use horizon::physics3d::Bend3D;
use horizon::render3d::nanite::mesh3d::import::{FolderFiles, import_motion};
use horizon::render3d::nanite::mesh3d::rig::Rig;
use horizon::rig3d::{ColliderEdit, LimitEdit, RigEdit, RigFile, file_of, skeleton_hash};
use horizon_core::Rect;
use horizon_input::{Key, Modifiers};
use horizon_ui::overlay::Clicks;

use super::clips::{rig_of_text, rig_text};
use super::file_editor::{ProjectSave, ProjectQueue, project_file, same_project_text, save_confirmed_project_copy, save_project_file};
pub(super) use wearer::{Swap, Wearer};

mod bones;
mod colliders;
mod desk;
// Nothing paints the page yet.
#[allow(dead_code)]
mod hair;
mod humanoid;
mod material_tab;
mod motion;
mod outfit;
mod page;
mod panel;
mod preview;
mod tab;
#[cfg(test)]
mod tests;
mod view;
mod wearer;

/// What one works on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Stage {
    #[default]
    BoneMapping,
    Ragdoll,
}

impl Stage {
    const ALL: [Self; 2] = [Self::BoneMapping, Self::Ragdoll];

    fn name(self) -> &'static str {
        match self {
            Self::BoneMapping => "Bone Mapping",
            Self::Ragdoll => "Ragdoll",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::BoneMapping => "Map model bones to humanoid bones",
            Self::Ragdoll => "Ragdoll colliders and joint limits",
        }
    }
}

/// What is selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Role(Role),
    /// A bone with a collider that is no humanoid bone, such as a tail.
    Joint(u32),
}

/// A value of a ragdoll that is dragged. Sizes are in metres and angles in degrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slider {
    Radius,
    Height,
    Min,
    Max,
    Swing,
}

/// What a click in a panel does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Press {
    Stage(Stage),
    Part(Part),
    Mirror,
    AutoMap,
    Undo,
    Redo,
    /// The selected humanoid bone is right as it is.
    Confirm,
    ConfirmAll,
    /// The selected humanoid bone is this one, or the model has none.
    Bone(Option<u32>),
    /// Begins a drag on the track that was clicked.
    Slide(Slider),
    Reset,
    /// Drops the model as a ragdoll, or puts it up again.
    Simulate,
}

/// Where something can be clicked, with its tooltip.
pub(super) struct Spot {
    pub area: Rect,
    pub press: Press,
    pub hint: String,
}

/// A line of the list of bones or colliders.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    part: Part,
    title: String,
    /// The name of the bone in the model.
    bone: String,
    state: MappingState,
    /// Somebody changed the collider or the joint limits.
    edited: bool,
}

/// What a thread reads of a model: the hash of its skeleton and the file beside it, with its text.
type Read = Result<(String, RigFile, Option<String>), String>;

/// The rig of one model while it is open.
pub(super) struct RigEditor {
    root: PathBuf,
    /// The path of the model in the project.
    model: String,
    reads: Option<Receiver<Read>>,
    /// What was read, until the model is there as well.
    read: Option<RigFile>,
    rig: Option<Arc<Rig>>,
    edit: Option<RigEdit>,
    /// The text of the file as it was read or written here last. `None` if there was none.
    disk: Option<String>,
    /// A snapshot saved in the background while newer edits were made.
    saved_async: Option<RigFile>,
    writes: ProjectQueue<RigSave, RigSaveResult>,
    reread_after_save: bool,
    /// The bones that the file on the disk maps by hand, which the model is cooked with.
    cooked: ByHand,
    /// The text that another program left there since then, while there are changes here that it doesn't have. Neither is
    /// thrown away before somebody decides.
    other: Option<Option<String>>,
    /// That hasn't been said yet, or somebody tried to save again.
    asks: bool,
    stage: Stage,
    part: Option<Part>,
    /// The next click in the viewport maps a bone to what is selected. Whoever selects a bone by clicking it there only wants to
    /// look at it.
    takes_click: bool,
    clicks: Clicks,
    /// Whatever is done to one side is done to the other one too.
    mirror: bool,
    /// The slider that is held, and its track.
    slides: Option<(Slider, Rect)>,
    /// The model falls as a ragdoll in the viewport.
    simulates: bool,
    /// How far the lists on the left and on the right are scrolled, in pixels.
    scrolled: [Cell<f32>; 2],
    /// The selection is another one, so the lists go to where it can be seen.
    reveals: [Cell<bool>; 2],
    /// What the last step did, and whether that is bad news.
    said: Option<(String, bool)>,
    /// Why nothing can be edited.
    wrong: Option<String>,
    /// The model came without a skeleton. It may get one while Hex is open.
    boneless: bool,
}

#[derive(Clone, PartialEq)]
enum RigSave {
    File { rig: RigFile, text: Option<String>, confirmed: Option<Option<String>> },
    Copy { rig: RigFile, target: PathBuf, text: String },
}

enum RigSaveResult {
    File { rig: RigFile, text: Option<String>, result: Result<ProjectSave, String> },
    Copy { rig: RigFile, target: PathBuf, result: Result<(), String> },
}

fn write_rig(
    root: &Path,
    relative: &Path,
    text: Option<&str>,
    accepts: impl FnOnce(Option<&[u8]>) -> bool,
) -> Result<ProjectSave, String> {
    if let Some(text) = text {
        return save_project_file(root, relative, text.as_bytes(), accepts);
    }
    let target = project_file(root, relative)?;
    let file = relative.display();
    let on_disk = match std::fs::read(&target) {
        Ok(bytes) => Some(bytes),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => None,
        Err(why) => return Err(format!("Can't read {file}: {why}")),
    };
    if !accepts(on_disk.as_deref()) {
        return Ok(ProjectSave::Changed(on_disk));
    }
    match std::fs::remove_file(&target) {
        Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(format!("Can't delete {file}: {why}")),
        _ => Ok(ProjectSave::Written),
    }
}

/// The name of a humanoid bone as a heading.
fn title(role: Role) -> String {
    let words = role.says();
    let word = |word: &str| {
        let mut letters = word.chars();
        letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
    };
    words.split(' ').map(word).collect::<Vec<String>>().join(" ")
}

fn read_model(root: &Path, model: &str) -> Read {
    let text = rig_text(&root.join(model))?;
    let file = rig_of_text(&root.join(model), text.as_deref())?;
    let cannot = |error: std::io::Error| format!("Can't read {model}: {error}");
    let bytes = std::fs::read(root.join(model)).map_err(cannot)?;
    let files = FolderFiles::in_project(root, model).map_err(cannot)?;
    let imported = import_motion(model, &bytes, &files).map_err(|error| error.to_string())?;
    Ok((skeleton_hash(&imported), file, text))
}

impl RigEditor {
    /// Reads the file beside a model of the project. The model itself comes with [`poll`](Self::poll).
    pub fn new(root: &Path, model: &str) -> Self {
        let (send, receive) = channel();
        let (folder, name, failed) = (root.to_owned(), model.to_owned(), send.clone());
        let read = move || drop(send.send(read_model(&folder, &name)));
        if let Err(error) = std::thread::Builder::new().name("rig".into()).spawn(read) {
            let _ = failed.send(Err(format!("Can't start a thread to read {model}: {error}")));
        }
        Self {
            root: root.to_owned(),
            model: model.to_owned(),
            reads: Some(receive),
            read: None,
            rig: None,
            edit: None,
            disk: None,
            cooked: ByHand::new(),
            other: None,
            saved_async: None,
            writes: ProjectQueue::default(),
            reread_after_save: false,
            asks: false,
            stage: Stage::default(),
            part: None,
            takes_click: false,
            clicks: Default::default(),
            mirror: true,
            slides: None,
            simulates: false,
            scrolled: Default::default(),
            reveals: Default::default(),
            said: None,
            wrong: None,
            boneless: false,
        }
    }

    /// Takes what is finished. `rig` is the rig of the model once it is cooked, with nothing in it for a model without a
    /// skeleton. Whether it still waits for something.
    pub fn poll(&mut self, rig: Option<Option<&Arc<Rig>>>) -> bool {
        if let Some(reads) = &self.reads {
            match reads.try_recv() {
                Ok(Ok((hash, mut file, text))) => {
                    (self.disk, self.cooked) = (text, file.bones.clone());
                    if !file.skeleton_hash.is_empty() && file.skeleton_hash != hash {
                        let says = "The model's skeleton has changed since the rig file was saved. Check the bone mapping.";
                        self.said = Some((says.into(), true));
                    }
                    file.skeleton_hash = hash;
                    (self.read, self.reads) = (Some(file), None);
                }
                Ok(Err(why)) => (self.wrong, self.reads) = (Some(why), None),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    (self.wrong, self.reads) = (Some(format!("Can't read {}", self.model)), None);
                }
            }
        }
        match rig {
            // Blender gave it a skeleton meanwhile.
            Some(Some(_)) if self.boneless => *self = Self::new(&self.root, &self.model),
            Some(Some(rig)) => {
                if self.rig.as_ref().is_none_or(|own| !Arc::ptr_eq(own, rig)) {
                    self.rig = Some(rig.clone());
                    if let Some(edit) = &mut self.edit {
                        edit.set_rig(rig.clone());
                        // The numbers of its joints may be others now.
                        self.part = self.part.filter(|part| matches!(part, Part::Role(_)));
                    }
                }
            }
            Some(None) if self.wrong.is_none() => {
                self.boneless = true;
                self.wrong = Some(format!("{} has no skeleton, so there are no bones to map. Add one in a 3D application, for example Blender.", self.model));
            }
            _ => {}
        }
        if self.wrong.is_none()
            && self.edit.is_none()
            && let Some(rig) = &self.rig
            && let Some(file) = self.read.take()
        {
            self.edit = Some(RigEdit::new(rig.clone(), file));
        }
        self.reads.is_some() || self.wrong.is_none() && self.edit.is_none()
    }

    /// The file that it is about, as a path in the project.
    pub fn file(&self) -> String {
        file_of(&self.model)
    }

    /// Where that is on the disk.
    pub fn path(&self) -> PathBuf {
        self.root.join(self.file())
    }

    pub fn edit(&self) -> Option<&RigEdit> {
        self.edit.as_ref()
    }

    pub fn is_changed(&self) -> bool {
        self.edit.as_ref().is_some_and(|edit| self.saved_async.as_ref().map_or_else(|| edit.is_changed(), |saved| edit.file() != saved))
    }

    // ---- What there is

    /// The bone of the model that is selected.
    pub fn joint(&self) -> Option<u32> {
        match self.part? {
            Part::Role(role) => self.edit.as_ref()?.mapping().body.get(role).map(|joint| joint as u32),
            Part::Joint(joint) => Some(joint),
        }
    }

    fn name_of(&self, joint: u32) -> &str {
        self.rig.as_ref().and_then(|rig| rig.joints.get(joint as usize)).map_or("", |joint| &joint.name)
    }

    fn title_of(&self, part: Part) -> String {
        match part {
            Part::Role(role) => title(role),
            Part::Joint(joint) => self.name_of(joint).to_owned(),
        }
    }

    fn part_of(&self, joint: u32) -> Part {
        let role = self.edit.as_ref().and_then(|edit| edit.mapping().role_of(joint as usize));
        role.map_or(Part::Joint(joint), Part::Role)
    }

    fn shape(&self) -> Option<&RagdollShape> {
        let joint = self.joint()?;
        self.edit.as_ref()?.shapes().iter().find(|shape| shape.joint == joint)
    }

    /// How many bones are mapped, need review, are missing, and are optional and not there.
    fn counts(&self) -> [usize; 4] {
        let mut counts = [0; 4];
        for row in self.bones() {
            counts[match row.state {
                MappingState::Mapped => 0,
                MappingState::NeedsReview => 1,
                MappingState::Missing => 2,
                MappingState::Optional => 3,
            }] += 1;
        }
        counts
    }

    /// The humanoid bones. What somebody has to look at comes first, and a fifth bone of the spine that isn't there is left out.
    fn bones(&self) -> Vec<Row> {
        let Some(edit) = &self.edit else { return vec![] };
        let mapping = edit.mapping();
        let is_usual = |role: &Role| match role {
            Role::Spine(number) => *number < 2,
            Role::Neck(number) => *number == 0,
            Role::Finger(..) => false,
            _ => true,
        };
        let row = |role: Role| {
            let state = mapping.state(role);
            let joint = mapping.body.get(role).map(|joint| joint as u32);
            let bone = match (joint, edit.file().bones.get(&role)) {
                (Some(joint), _) => self.name_of(joint).to_owned(),
                // One that the rig file names and the model doesn't have.
                (None, Some(name)) => name.clone(),
                (None, None) => String::new(),
            };
            (state != MappingState::Optional || is_usual(&role)).then(|| Row {
                part: Part::Role(role),
                title: title(role),
                bone,
                state,
                edited: joint.is_some_and(|joint| edit.is_edited(joint)),
            })
        };
        let mut rows: Vec<Row> = Role::all().filter_map(row).collect();
        rows.sort_by_key(|row| match row.state {
            MappingState::Missing => 0,
            MappingState::NeedsReview => 1,
            MappingState::Mapped if !matches!(row.part, Part::Role(Role::Finger(..))) => 2,
            MappingState::Mapped => 3,
            MappingState::Optional => 4,
        });
        rows
    }

    /// The colliders of the ragdoll, from the hips on.
    fn colliders(&self) -> Vec<Row> {
        let Some(edit) = &self.edit else { return vec![] };
        let row = |shape: &RagdollShape| {
            let part = self.part_of(shape.joint);
            let bone = self.name_of(shape.joint).to_owned();
            Row { part, title: self.title_of(part), bone, state: MappingState::Mapped, edited: edit.is_edited(shape.joint) }
        };
        edit.shapes().iter().map(row).collect()
    }

    fn rows(&self) -> Vec<Row> {
        match self.stage {
            Stage::BoneMapping => self.bones(),
            Stage::Ragdoll => self.colliders(),
        }
    }

    /// The value of a slider and how far it goes. `None` if the selected bone has no such value.
    fn value(&self, slider: Slider) -> Option<(f32, [f32; 2])> {
        let shape = self.shape()?;
        let fitted = self.edit.as_ref()?.fitted(shape.joint).unwrap_or(shape);
        let (value, [low, high]) = match (slider, shape.limit) {
            (Slider::Radius, _) => (shape.radius, [fitted.radius * 0.25, fitted.radius * 3.0]),
            // A capsule can't be shorter than its two caps.
            (Slider::Height, _) => (shape.height(), [shape.radius * 2.0, fitted.height() * 2.5]),
            (Slider::Min, Some(Bend3D::Hinge { from, .. })) => (from.to_degrees(), [-60.0, 60.0]),
            (Slider::Max, Some(Bend3D::Hinge { to, .. })) => (to.to_degrees(), [0.0, 170.0]),
            (Slider::Swing, Some(Bend3D::Ball { swing, .. })) => (swing.to_degrees(), [1.0, 170.0]),
            _ => return None,
        };
        Some((value, [low.min(value), high.max(value)]))
    }

    /// The line at the foot: what the last step did, or what can be done now.
    fn status(&self) -> (String, bool) {
        if let Some(said) = &self.said {
            return said.clone();
        }
        let Some(edit) = &self.edit else { return (String::new(), false) };
        let says = match (self.stage, self.part) {
            (Stage::BoneMapping, _) if edit.anatomy().four_legs => "Generic rig, no bone mapping. The Ragdoll tab shows the colliders.",
            (Stage::BoneMapping, None) if self.to_review().is_empty() => "All humanoid bones are mapped. Select a bone to change its mapping.",
            (Stage::BoneMapping, None) => "Select a bone that needs review, or press Tab",
            (Stage::BoneMapping, Some(part)) => {
                let title = self.title_of(part);
                let says = if self.maps_a_click() {
                    format!("Click the bone for {title} in the viewport or the list. Esc clears the selection.")
                } else {
                    format!("{title} selected. Click it on the left to map it to another bone.")
                };
                return (says, false);
            }
            (Stage::Ragdoll, _) if self.simulates => "Simulating the ragdoll with the current colliders. Esc resets the pose.",
            (Stage::Ragdoll, None) => "Select a collider to edit it",
            (Stage::Ragdoll, Some(_)) if self.is_changed() => "The next simulation uses these colliders. Ctrl+S saves them next to the model.",
            (Stage::Ragdoll, Some(_)) => "Drag a slider. Reset restores the values fitted to the skin weights.",
        };
        (says.into(), false)
    }

    /// The bones that somebody should look at. A quadruped is no humanoid, so nothing of it is.
    fn to_review(&self) -> Vec<Role> {
        self.edit.as_ref().filter(|edit| !edit.anatomy().four_legs).map_or(vec![], RigEdit::to_review)
    }

    // ---- What somebody does

    fn select(&mut self, part: Option<Part>) {
        self.takes_click = part.is_some();
        if self.part != part {
            self.part = part;
            self.reveals.iter().for_each(|reveals| reveals.set(true));
        }
    }

    /// The outcome of a step, as the line at the foot says it.
    fn say(&mut self, outcome: Result<String, String>) {
        self.said = Some(outcome.map_or_else(|why| (why, true), |done| (done, false)));
    }

    /// A click in a panel. `track` is the area of the spot, for a slider.
    pub fn press(&mut self, press: Press, track: Rect, x: f32) {
        self.said = None;
        match press {
            Press::Stage(stage) => {
                (self.stage, self.simulates) = (stage, false);
                self.scrolled.iter().for_each(|scrolled| scrolled.set(0.0));
                self.reveals.iter().for_each(|reveals| reveals.set(true));
                // A tail has no place among the humanoid bones.
                if stage == Stage::BoneMapping && matches!(self.part, Some(Part::Joint(_))) {
                    self.part = None;
                }
            }
            Press::Part(part) => {
                let is_again = self.part == Some(part) && self.takes_click;
                self.select(Some(part).filter(|_| !is_again));
            }
            Press::Mirror => self.mirror = !self.mirror,
            Press::AutoMap => {
                if let Some(edit) = &mut self.edit {
                    edit.map_again();
                    self.select(None);
                    self.say(Ok("Bones mapped again. Undo restores your mapping.".into()));
                }
            }
            Press::Undo | Press::Redo => self.go(press == Press::Undo),
            Press::Confirm => self.confirm(),
            Press::ConfirmAll => {
                let roles = self.to_review();
                if let Some(edit) = &mut self.edit {
                    let done = edit.confirm(&roles).map_err(|error| error.to_string());
                    let left = self.to_review().len();
                    let says = if left == 0 { "All bones confirmed".into() } else { format!("{left} bones need review") };
                    self.say(done.map(|()| says));
                }
            }
            Press::Bone(joint) => self.map(joint),
            Press::Slide(slider) => {
                if let Some(edit) = &mut self.edit {
                    edit.grab();
                    self.slides = Some((slider, track));
                    self.slide(x);
                }
            }
            Press::Reset => {
                if let (Some(joint), Some(edit)) = (self.joint(), &mut self.edit) {
                    let done = edit.reset(joint, self.mirror).map_err(|error| error.to_string());
                    self.say(done.map(|()| "Collider and joint limits fitted to the skin weights again".into()));
                }
            }
            Press::Simulate => self.simulates = !self.simulates && self.edit.is_some(),
        }
    }

    fn go(&mut self, back: bool) {
        let Some(edit) = &mut self.edit else { return };
        let can = if back { edit.can_undo() } else { edit.can_redo() };
        self.slides = None;
        if can {
            if back { edit.undo() } else { edit.redo() }
            self.say(Ok(if back { "Undo" } else { "Redo" }.into()));
        }
    }

    /// The selected humanoid bone is this one. The next that has lost its bone by that is selected.
    fn map(&mut self, joint: Option<u32>) {
        let (Some(Part::Role(role)), Some(edit)) = (self.part, &mut self.edit) else { return };
        let missing = |edit: &RigEdit| -> Vec<Role> {
            Role::all().filter(|role| edit.mapping().state(*role) == MappingState::Missing).collect()
        };
        let before = missing(edit);
        if let Err(error) = edit.map(role, joint.map(|joint| joint as usize), self.mirror) {
            return self.say(Err(error.to_string()));
        }
        let lost = missing(edit).into_iter().find(|other| *other != role && !before.contains(other));
        let done = match joint {
            Some(joint) => format!("{} mapped to {}", self.name_of(joint), title(role)),
            None => format!("Mapping of {} removed", title(role)),
        };
        match lost {
            Some(lost) => {
                self.select(Some(Part::Role(lost)));
                self.say(Ok(format!("{done}. Next: {}, its bone was reassigned.", title(lost))));
            }
            None => self.say(Ok(done)),
        }
    }

    fn confirm(&mut self) {
        let (Some(Part::Role(role)), Some(edit)) = (self.part, &mut self.edit) else { return };
        if edit.mapping().state(role) != MappingState::NeedsReview {
            return;
        }
        match edit.confirm(&[role]) {
            // A bone that the rig file only names isn't there to be confirmed.
            Ok(()) if edit.mapping().state(role) == MappingState::NeedsReview => {
                let says = edit.mapping().says(role);
                self.say(Err(says));
            }
            Ok(()) => {
                let done = format!("{} confirmed", title(role));
                self.next();
                self.say(Ok(done));
            }
            Err(error) => self.say(Err(error.to_string())),
        }
    }

    /// Selects the next bone that needs a look, in the order of the list.
    fn next(&mut self) {
        let wanted = self.to_review();
        let rows = self.bones();
        let parts: Vec<Part> = rows.iter().map(|row| row.part).filter(|part| matches!(part, Part::Role(role) if wanted.contains(role))).collect();
        let now = parts.iter().position(|part| Some(*part) == self.part);
        let next = now.map_or(0, |now| (now + 1) % parts.len());
        self.select(parts.get(next).copied());
        if parts.is_empty() {
            self.say(Ok("No bones need review".into()));
        }
    }

    /// A bone was clicked in the viewport, or nothing.
    pub fn click(&mut self, joint: Option<u32>) {
        self.said = None;
        let Some(joint) = joint else { return self.select(None) };
        match self.stage {
            Stage::BoneMapping if self.maps_a_click() => {
                if self.joint() != Some(joint) {
                    self.map(Some(joint));
                }
            }
            Stage::BoneMapping => {
                let part = self.part_of(joint);
                self.select(Some(part).filter(|part| matches!(part, Part::Role(_))));
                self.takes_click = false;
                if self.part.is_none() {
                    let says = format!("{} isn't a humanoid bone. It follows its parent.", self.name_of(joint));
                    self.say(Ok(says));
                }
            }
            Stage::Ragdoll => {
                let has_shape = |joint: u32| self.edit.as_ref().is_some_and(|edit| edit.shapes().iter().any(|shape| shape.joint == joint));
                // A finger goes along with the hand, so a click on it means the hand.
                let above = |joint: &u32| self.rig.as_ref()?.joints.get(*joint as usize)?.parent;
                let found = std::iter::successors(Some(joint), above).find(|joint| has_shape(*joint));
                self.select(found.map(|joint| self.part_of(joint)));
            }
        }
    }

    // ---- Sliders

    pub fn is_simulating(&self) -> bool {
        self.simulates
    }

    pub fn is_sliding(&self) -> bool {
        self.slides.is_some()
    }

    /// The pointer is at `x` while a slider is held.
    pub fn slide(&mut self, x: f32) {
        let Some((slider, track)) = self.slides else { return };
        let (Some((_, [low, high])), Some(joint)) = (self.value(slider), self.joint()) else { return };
        let share = ((x - track.x) / track.width.max(1.0)).clamp(0.0, 1.0);
        self.set(slider, joint, low + (high - low) * share, high);
    }

    fn set(&mut self, slider: Slider, joint: u32, value: f32, high: f32) {
        let Some(edit) = &mut self.edit else { return };
        // Whole degrees, and sizes to about a hundredth of the largest.
        let step = 10.0f32.powf(high.max(1.0e-4).log10().floor()) * 0.01;
        let size = Some((value / step).round() * step);
        let angle = Some(value.round());
        let (mirror, limit) = (self.mirror, LimitEdit::default());
        let done = match slider {
            Slider::Radius => edit.resize(joint, ColliderEdit { radius: size, height: None }, mirror),
            Slider::Height => edit.resize(joint, ColliderEdit { radius: None, height: size }, mirror),
            Slider::Min => edit.limit(joint, LimitEdit { min: angle, ..limit }, mirror),
            Slider::Max => edit.limit(joint, LimitEdit { max: angle, ..limit }, mirror),
            Slider::Swing => edit.limit(joint, LimitEdit { swing: angle, ..limit }, mirror),
        };
        if let Err(error) = done {
            self.say(Err(error.to_string()));
        }
    }

    pub fn let_go(&mut self) {
        if self.slides.take().is_some()
            && let Some(edit) = &mut self.edit
        {
            edit.let_go();
        }
    }

    // ---- Keys

    /// Whether the key meant something here.
    pub fn key(&mut self, key: Key, held: Modifiers) -> bool {
        self.said = None;
        match key {
            Key::Z if held.primary() => self.go(!held.shift),
            Key::Y if held.primary() => self.go(false),
            _ if held.primary() || held.alt => return false,
            Key::Tab if self.stage == Stage::BoneMapping => self.next(),
            Key::Enter if self.stage == Stage::BoneMapping => self.confirm(),
            Key::Escape if self.slides.take().is_some() => {
                if let Some(edit) = &mut self.edit {
                    edit.cancel();
                }
            }
            Key::Escape if self.simulates => self.simulates = false,
            Key::Escape if self.part.is_some() => self.select(None),
            _ => return false,
        }
        true
    }

    // ---- The file

    pub fn save_in_background(&mut self, confirmed: bool) -> Result<(), String> {
        self.let_go();
        if !confirmed && !self.is_changed() && !self.saves_pending() {
            return Ok(());
        }
        let Some(edit) = &self.edit else { return Ok(()) };
        self.writes.push(RigSave::File {
            rig: edit.file().clone(),
            text: edit.text()?,
            confirmed: self.other.clone().filter(|_| confirmed),
        });
        self.start_save()
    }

    pub fn save_copy_in_background(&mut self, target: &Path) -> Result<(), String> {
        self.let_go();
        let Some(edit) = &self.edit else { return Ok(()) };
        let rig = edit.file().clone();
        let text = rig.write()?;
        self.writes.push(RigSave::Copy { rig, target: target.to_owned(), text });
        self.start_save()
    }

    fn start_save(&mut self) -> Result<(), String> {
        let root = self.root.clone();
        let relative = PathBuf::from(self.file());
        let original = self.disk.clone();
        self.writes.start_next(move |save| match save {
            RigSave::File { rig, text, confirmed } => {
                let result = write_rig(&root, &relative, text.as_deref(), |on_disk| {
                    same_project_text(on_disk, original.as_deref().map(str::as_bytes))
                        || confirmed.as_ref().is_some_and(|text| same_project_text(on_disk, text.as_deref().map(str::as_bytes)))
                });
                RigSaveResult::File { rig, text, result }
            }
            RigSave::Copy { rig, target, text } => {
                let result = save_confirmed_project_copy(&root, &target, text.as_bytes());
                RigSaveResult::Copy { rig, target, result }
            }
        })
    }

    pub fn saves_pending(&self) -> bool { self.writes.is_pending() }

    pub fn finished_saves(&mut self, until: Option<Instant>) -> Vec<Result<Vec<PathBuf>, String>> {
        let mut results = Vec::new();
        while let Some(answer) = self.writes.finish(until) {
            let done = answer.and_then(|answer| match answer {
                RigSaveResult::File { rig, text, result } => self.finish_write(rig, text, result?),
                RigSaveResult::Copy { rig, target, result } => {
                    result?;
                    if self.edit.as_ref().is_some_and(|edit| edit.file() == &rig) {
                        self.take_other()?;
                    }
                    Ok(vec![target])
                }
            });
            let succeeded = matches!(&done, Ok(files) if !files.is_empty());
            results.push(done);
            if !succeeded {
                self.writes.discard_waiting();
                break;
            }
            if let Err(why) = self.start_save() {
                self.writes.discard_waiting();
                results.push(Err(why));
                break;
            }
        }
        if !self.saves_pending() && std::mem::take(&mut self.reread_after_save) {
            self.changed(&[]);
        }
        results
    }

    #[cfg(test)]
    pub fn save(&mut self) -> Result<Vec<PathBuf>, String> {
        self.save_in_background(false)?;
        self.finished_saves(None).into_iter().collect::<Result<Vec<_>, _>>().map(|files| files.into_iter().flatten().collect())
    }

    fn finish_write(&mut self, rig: RigFile, text: Option<String>, result: ProjectSave) -> Result<Vec<PathBuf>, String> {
        if let ProjectSave::Changed(disk) = result {
            let file = self.file();
            let now = disk.map(String::from_utf8).transpose().map_err(|why| format!("Can't read {file}: {why}"))?;
            return self.ask(now).map(|()| vec![]);
        }
        let path = self.path();
        if let Some(edit) = &mut self.edit {
            self.saved_async = if edit.file() == &rig {
                edit.was_saved();
                None
            } else {
                Some(rig.clone())
            };
        }
        self.cooked.clone_from(&rig.bones);
        let says = if text.is_none() { "No changes left, rig file removed" } else { "Saved next to the model" };
        (self.disk, self.other, self.asks) = (text, None, false);
        self.say(Ok(says.into()));
        Ok(vec![path, self.root.join(&self.model)])
    }

    /// Another program left this in the file while there are changes here. Only if it has them too there is nothing to decide.
    fn ask(&mut self, now: Option<String>) -> Result<(), String> {
        let theirs = rig_of_text(&self.root.join(&self.model), now.as_deref());
        // A model whose file can't be read is cooked without it.
        self.cooked = theirs.as_ref().map(|theirs| theirs.bones.clone()).unwrap_or_default();
        let is_all = |mine: &RigFile, theirs: RigFile| *mine == RigFile { skeleton_hash: mine.skeleton_hash.clone(), ..theirs };
        if theirs.is_ok_and(|theirs| self.edit.as_ref().is_some_and(|edit| is_all(edit.file(), theirs))) {
            return self.take_other();
        }
        let what = if now.is_none() { "deleted" } else { "changed" };
        self.say(Err(format!("{} was {what} by another program. Choose which version to keep before saving.", self.file())));
        (self.other, self.asks) = (Some(now), true);
        Ok(())
    }

    /// Whether somebody has to be asked now which file counts. It is said once, and again by each try to save.
    pub fn asks(&mut self) -> bool {
        std::mem::take(&mut self.asks)
    }

    #[cfg(test)]
    pub fn keep_mine(&mut self) -> Result<Vec<PathBuf>, String> {
        self.save_in_background(true)?;
        self.finished_saves(None).into_iter().collect::<Result<Vec<_>, _>>().map(|files| files.into_iter().flatten().collect())
    }

    /// Goes on with what is in the file now, as one step that can be undone.
    pub fn take_other(&mut self) -> Result<(), String> {
        let model = self.root.join(&self.model);
        let now = rig_text(&model)?;
        let mut file = rig_of_text(&model, now.as_deref())?;
        let Some(edit) = &mut self.edit else { return Ok(()) };
        file.skeleton_hash.clone_from(&edit.file().skeleton_hash);
        let is_news = file != *edit.file();
        self.cooked.clone_from(&file.bones);
        edit.take(file);
        (self.disk, self.other, self.asks, self.saved_async) = (now, None, false, None);
        if is_news {
            self.say(Ok(format!("Reloaded {}, changed by another program. Undo restores your version.", self.file())));
        }
        Ok(())
    }

    /// These files of the project are others now, or any of them if there are none.
    pub fn changed(&mut self, files: &[PathBuf]) {
        if !files.is_empty() && !files.contains(&self.path()) {
            return;
        }
        if self.saves_pending() {
            self.reread_after_save = true;
            return;
        }
        let model = self.root.join(&self.model);
        let now = rig_text(&model);
        if self.edit.is_none() {
            // It couldn't be read before, or isn't read yet.
            match now.and_then(|text| rig_of_text(&model, text.as_deref())) {
                Ok(_) => *self = Self::new(&self.root, &self.model),
                Err(why) => self.wrong = Some(why),
            }
            return;
        }
        let taken = match now {
            Ok(now) if is_same(&now, &self.disk) => {
                if self.other.is_some() {
                    self.cooked = rig_of_text(&model, now.as_deref()).map(|file| file.bones).unwrap_or_default();
                }
                (self.other, self.asks) = (None, false);
                Ok(())
            }
            Ok(_) if !self.is_changed() => self.take_other(),
            // Once is enough for the same text.
            Ok(now) if self.other.as_ref().is_some_and(|other| is_same(other, &now)) => Ok(()),
            Ok(now) => self.ask(now),
            Err(why) => Err(why),
        };
        if let Err(why) = taken {
            self.say(Err(why));
        }
    }
}

/// Whether two texts of a file say the same. Git may give it other line ends.
fn is_same(one: &Option<String>, other: &Option<String>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => one.lines().eq(other.lines()),
        (one, other) => one.is_none() && other.is_none(),
    }
}
