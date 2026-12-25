//! Clips from other files for a figure of the scene. A dropped one plays on the figure at once, and nothing is written until
//! somebody takes it. Then the file goes beside the project's other animations, and the list beside the model says that the
//! model has one clip more. The model itself stays as it was made.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::Vec2;

use horizon::assets3d::clips::{ClipList, TakenClip, list_of};
use horizon::motion::{self, Carry, Motion, MotionError, MotionFormat, Way, carry_over};
use horizon::render3d::nanite::mesh3d::import::FolderFiles;
use horizon::render3d::nanite::mesh3d::rig::Clip;
use horizon_core::Rect;
use horizon_ui::Paint;

use super::publish::dialog::{fit, wrap};
use super::viewport3d::Chip;
use super::{Button, Hit, Region, label, pill, tool_button};

/// Bones that a message names. The rest are counted.
const NAMED: usize = 4;
/// The panel over the view without what it says at its foot, and the lines of that.
const PANEL: Vec2 = Vec2::new(300.0, 148.0);
const LINE: f32 = 19.0;

/// The buttons of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Press {
    /// The next clip of the file, or the one before.
    Step(bool),
    Way,
    Feet,
    Take,
    Close,
}

/// What a file with clips and a figure have to do with each other, once both are read.
pub(super) struct Pair {
    from: Motion,
    to: Motion,
    list: ClipList,
}

fn name_of(file: &Path) -> String {
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Reads the clips of a file, wherever it lies.
fn read_motion(file: &Path) -> Result<Motion, String> {
    let name = name_of(file);
    let cannot = |error: std::io::Error| format!("{name} can't be read: {error}");
    let folder = file.parent().unwrap_or(Path::new(""));
    let bytes = std::fs::read(file).map_err(cannot)?;
    let files = FolderFiles::new(folder).map_err(cannot)?;
    motion::read(&name, &bytes, &files).map_err(|error| error.to_string())
}

/// Whether a dropped file is there for its clips and shows nothing by itself. A `.glb` may be either, so it is looked into.
pub(super) fn is_for_its_clips(file: &Path) -> bool {
    match MotionFormat::of(&name_of(file)) {
        Some(MotionFormat::Fbx | MotionFormat::Bvh) => true,
        Some(MotionFormat::Gltf) => {
            read_motion(file).is_ok_and(|motion| !motion.has_mesh && !motion.rig.clips.is_empty())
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

fn read_pair(root: &Path, file: &Path, model: &str) -> Result<Pair, String> {
    let from = read_motion(file)?;
    if from.rig.clips.is_empty() {
        return Err(format!("{} has no clip in it", name_of(file)));
    }
    let cannot = |error: std::io::Error| format!("{model} can't be read: {error}");
    let bytes = std::fs::read(root.join(model)).map_err(cannot)?;
    let files = FolderFiles::in_project(root, model).map_err(cannot)?;
    let to = motion::read(model, &bytes, &files).map_err(|error| error.to_string())?;
    if to.rig.joints.is_empty() {
        return Err(format!("{model} has no bones that a clip could move"));
    }
    Ok(Pair { from, to, list: read_list(root, model)? })
}

/// One clip of the file, as the figure would move by it.
fn make(pair: &Pair, which: usize, how: &Carry) -> Result<Clip, String> {
    let clip = pair.from.rig.clips.get(which).ok_or("there is no such clip")?;
    let (body, own) = (pair.list.body_of(&pair.from.rig), pair.list.body_of(&pair.to.rig));
    carry_over(&pair.from, &body, clip, &pair.to, &own, how).map_err(|error| match error {
        MotionError::Unknown { missing } => {
            let whose = if own.missing().is_empty() { "the file" } else { "the figure" };
            let named: Vec<_> = missing.iter().take(NAMED).map(|role| role.says()).collect();
            let more = missing.len().saturating_sub(NAMED);
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            format!("The bones of {whose} have names that say nothing. Not found: {}{more}", named.join(", "))
        }
        error => error.to_string(),
    })
}

/// Where the project keeps files with clips.
fn home(root: &Path) -> PathBuf {
    let assets = root.join("assets");
    if assets.is_dir() { assets.join("animations") } else { root.join("animations") }
}

/// A name for a clip that no other of the list has. One from the same place in the same file is taken anew.
fn free_name(list: &ClipList, wanted: &str, file: &str, from: &str) -> String {
    let taken = |name: &str| list.clips.iter().any(|clip| clip.name == name && (clip.file != file || clip.from != from));
    let mut names = std::iter::once(wanted.to_owned()).chain((2..).map(|number| format!("{wanted}_{number}")));
    names.find(|name| !taken(name)).unwrap_or_else(|| wanted.to_owned())
}

/// What was taken: the name the clip has now, and the files that are new or others.
#[derive(Debug, PartialEq)]
pub(super) struct Taken {
    pub name: String,
    pub files: Vec<PathBuf>,
}

/// Brings the file into the project and writes the clip into the list of the model.
fn take(root: &Path, file: &Path, model: &str, from: &str, how: Carry) -> Result<Taken, String> {
    // It is read before anything is copied, so that a list with a mistake in it leaves everything as it was.
    let mut list = read_list(root, model)?;
    let there = if file.starts_with(root) { file.to_owned() } else { super::incoming::take_in(&home(root), file)? };
    let inside = there.strip_prefix(root).map_err(|_| "the file is outside of the project".to_owned())?;
    let inside = inside.to_string_lossy().replace('\\', "/");
    let name = free_name(&list, from, &inside, from);
    let clip = TakenClip { name: name.clone(), file: inside, from: from.to_owned(), how };
    match list.clips.iter_mut().find(|other| other.name == name) {
        Some(other) => *other = clip,
        None => list.clips.push(clip),
    }
    let path = root.join(list_of(model));
    let cannot = |error: std::io::Error| format!("{} can't be written: {error}", list_of(model));
    // A list that is half written would take all clips from the model.
    let part = path.with_added_extension("part");
    let written = std::fs::write(&part, list.write()?).and_then(|()| std::fs::rename(&part, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written.map_err(cannot)?;
    // The model comes too: it is made anew, although its own file is the same.
    Ok(Taken { name, files: vec![there, path, root.join(model)] })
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
    makes: Option<Work<Clip>>,
    takes: Option<Work<Taken>>,
    pair: Option<Arc<Pair>>,
    which: usize,
    how: Carry,
    /// The clip on the figure. The one before stays until the next is made.
    shown: Option<Arc<Clip>>,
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
            shown: None,
            wrong: None,
        }
    }

    /// Takes what is finished. Something is said once the clip belongs to the model.
    pub fn poll(&mut self) -> Option<Taken> {
        match finished(&mut self.reads) {
            Some(Ok(pair)) => {
                self.pair = Some(Arc::new(pair));
                self.make();
            }
            Some(Err(why)) => self.wrong = Some(why),
            None => {}
        }
        match finished(&mut self.makes) {
            Some(Ok(clip)) => (self.shown, self.wrong) = (Some(Arc::new(clip)), None),
            Some(Err(why)) => (self.shown, self.wrong) = (None, Some(why)),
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

    fn make(&mut self) {
        let Some(pair) = self.pair.clone() else { return };
        let (which, how) = (self.which, self.how);
        // One that is still being made for the choice before is not waited for.
        self.makes = Some(work(move || make(&pair, which, &how)));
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
            Press::Take => self.take(),
            Press::Close => return !self.is_being_taken(),
        }
        false
    }

    /// What the foot of the panel says, and whether that is bad news.
    fn says(&self) -> (String, bool) {
        if let Some(why) = &self.wrong {
            return (format!("{why}."), true);
        }
        if self.is_being_taken() {
            return ("Goes into the project…".into(), false);
        }
        match &self.shown {
            Some(clip) => (format!("{:.1} s, from {}", clip.seconds, name_of(&self.file)), false),
            None => (format!("Reads {}…", name_of(&self.file)), false),
        }
    }

    /// Writes it, on a thread, since the file may be large.
    pub fn take(&mut self) {
        let (which, clips) = self.clips();
        let Some(from) = clips.get(which).map(|clip| clip.name.clone()).filter(|_| self.can_be_taken()) else { return };
        let (root, file, model, how) = (self.root.clone(), self.file.clone(), self.model.clone(), self.how);
        self.takes = Some(work(move || take(&root, &file, &model, &from, how)));
    }
}

/// The panel of a trial, in the corner of the view.
pub(super) fn paint(ctx: &mut Paint<'_>, area: Rect, trial: &Trial, hits: &mut Vec<Region>) {
    let (says, is_bad) = trial.says();
    let lines = wrap(ctx.font, &says, 13.0, PANEL.x - 24.0);
    let height = PANEL.y + lines.len() as f32 * LINE;
    let panel = Rect::new(area.x + 8.0, area.y + 68.0, PANEL.x, height);
    if panel.right() > area.right() || panel.bottom() > area.bottom() {
        return;
    }
    ctx.canvas.rounded_rect(panel, 6.0, ctx.theme.floating());
    ctx.canvas.stroke_rect(panel, 6.0, 1.0, ctx.theme.hairline());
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
            [(left, "‹", false, "The clip before"), (left + width - 28.0, "›", true, "The next clip")]
        {
            let rect = Rect::new(x, row, 28.0, 26.0);
            pill(ctx, rect, sign, false);
            hits.push(Region::new(rect, hit(Press::Step(forward)), hint));
        }
    }

    let half = (width - 6.0) * 0.5;
    let row = row + 34.0;
    let way = Rect::new(left, row, half, 26.0);
    pill(ctx, way, "Goes its way", trial.goes_its_way());
    let hint = "On, the clip carries the figure over the ground, for Animator3D's root_motion. Off, the figure stays on its spot, as for a walk that a script moves";
    hits.push(Region::new(way, hit(Press::Way), hint));
    let feet = Rect::new(left + half + 6.0, row, half, 26.0);
    pill(ctx, feet, "Feet hold still", trial.holds_feet());
    hits.push(Region::new(feet, hit(Press::Feet), "Keeps a foot that stands on its place, although this figure has other legs"));

    let row = row + 34.0;
    for (number, line) in lines.iter().enumerate() {
        let ink = if is_bad { ctx.theme.danger } else { ctx.theme.text_dim() };
        label(ctx.canvas, ctx.font, line, left, row + number as f32 * LINE, ink);
    }

    let row = panel.bottom() - 36.0;
    let take = Rect::new(left, row, half, 26.0);
    let look = if trial.can_be_taken() { Button::Go } else { Button::Off };
    tool_button(ctx, take, "Take it", look, false);
    hits.push(Region::new(take, hit(Press::Take), "Brings the file into the project and gives the model this clip"));
    let close = Rect::new(left + half + 6.0, row, half, 26.0);
    tool_button(ctx, close, "Close", Button::Plain, false);
    hits.push(Region::new(close, hit(Press::Close), "Leaves the project as it is"));
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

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
        std::fs::write(project.0.join("assets/models/figure.glb"), include_bytes!("character/figure.glb")).unwrap();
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
    fn a_clip_that_is_taken_twice_is_there_once_and_another_one_gets_its_own_name() {
        let (outside, project) = project("twice");
        let (file, model) = (outside.0.join("wave.bvh"), "assets/models/figure.glb");
        let names = |how| take(&project.0, &file, model, "wave", how).unwrap().name;
        assert_eq!([names(Carry::default()), names(Carry { feet: false, ..Carry::default() })], ["wave", "wave"]);
        let list = read_list(&project.0, model).unwrap();
        assert_eq!((list.clips.len(), list.clips[0].how.feet), (1, false));
        // Another file of the same name.
        std::fs::write(&file, wave().replace("Frames: 31", "Frames: 31 ")).unwrap();
        assert_eq!(names(Carry::default()), "wave_2");
        assert_eq!(read_list(&project.0, model).unwrap().clips.len(), 2);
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
        let error = take(&project.0, &outside.0.join("wave.bvh"), model, "wave", Carry::default()).unwrap_err();
        assert!(error.contains("figure.clips.hor"), "{error}");
        assert_eq!(std::fs::read_to_string(&list).unwrap(), "let clips = { clips: [ };");
        assert!(!project.0.join("assets/animations").exists());
    }
}
