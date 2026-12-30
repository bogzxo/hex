//! The Hair page: brushes over the hair of the model. What a brush does to the hair is in [`HairEdit`], and here is which one is out,
//! what the pointer and the keys do, and the file. The page needs no window, so whoever paints it asks for the values and hands over
//! rays and clicks.

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::{Affine3A, Vec3};
use horizon::hair3d::{HairEdit, HairTool};
use horizon::render3d::hair::{Brush, HairStyle};
use horizon::scene::{EntityId, World};
use horizon::scene3d::HairStyles3D;
use horizon_input::{Key, Modifiers};
use horizon_ui::Theme;
use horizon_ui::overlay::{Form, Shape, plane_meets};

/// How much one press of a bracket changes the radius.
const LARGER: f32 = 1.2;

/// A value of the brush that is dragged. The radius is in centimeters, the others in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slider {
    Radius,
    Strength,
    Falloff,
}

impl Slider {
    pub const ALL: [Self; 3] = [Self::Radius, Self::Strength, Self::Falloff];

    pub fn name(self) -> &'static str {
        match self {
            Self::Radius => "Radius",
            Self::Strength => "Strength",
            Self::Falloff => "Falloff",
        }
    }

    pub fn range(self) -> [f32; 2] {
        match self {
            Self::Radius => [0.5, 10.0],
            Self::Strength => [5.0, 100.0],
            Self::Falloff => [0.0, 100.0],
        }
    }
}

/// What a click in a panel does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Press {
    Tool(HairTool),
    /// The other side of the head gets the same strokes.
    Mirror,
    Undo,
    Redo,
}

pub(super) const TOOLS: [(HairTool, &str, &str); 3] = [
    (HairTool::Comb, "Comb", "Turn hair in the direction of the drag. Its length and its roots stay."),
    (HairTool::Smooth, "Smooth", "Take bends out of hair. Hold Shift to smooth with any brush."),
    (HairTool::Cut, "Cut", "Cut hair where the brush crosses it"),
];

/// A stroke that is being made, on the plane that goes through its first place and faces the camera. Places are those of the model.
struct Held {
    tool: HairTool,
    last: Vec3,
    ahead: Vec3,
}

/// What a thread reads: the hair, and the fingerprint of its file.
type Read = Result<(HairEdit, Option<u64>), String>;

pub(super) struct HairPage {
    root: PathBuf,
    /// The paths of the model and of its `.groom` file in the project.
    model: String,
    file: String,
    reads: Option<Receiver<Read>>,
    edit: Option<HairEdit>,
    /// The fingerprint of the file as it was read or written here last. `None` if it isn't there.
    disk: Option<u64>,
    /// What another program left there since then, while there are changes here that it doesn't have.
    other: Option<Option<u64>>,
    /// That hasn't been said yet, or somebody tried to save again.
    asks: bool,
    tool: HairTool,
    brush: Brush,
    held: Option<Held>,
    /// Where the pointer is on the hair, and the way the camera looks there.
    over: Option<(Vec3, Vec3)>,
    /// The hair that the world shows.
    shown: Option<Arc<HairStyle>>,
    /// What the last step did, and whether that is bad news.
    said: Option<(String, bool)>,
    /// Why nothing can be edited.
    wrong: Option<String>,
}

/// Tells one state of a file from another. `None` if there is none.
fn fingerprint(path: &Path) -> Result<Option<u64>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(of_bytes(&bytes))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Can't read {}: {error}", path.display())),
    }
}
fn of_bytes(bytes: &[u8]) -> u64 {
    BuildHasherDefault::<DefaultHasher>::default().hash_one(bytes)
}

impl HairPage {
    /// Reads the hair and the model it is for on a thread. [`poll`](Self::poll) takes it over.
    pub fn new(root: &Path, model: &str, file: &str) -> Self {
        let (send, receive) = channel();
        let (folder, of, groom, failed) = (root.to_owned(), model.to_owned(), file.to_owned(), send.clone());
        let read = move || {
            let read = fingerprint(&folder.join(&groom)).and_then(|disk| Ok((HairEdit::open(&folder, &of, &groom)?, disk)));
            drop(send.send(read));
        };
        if let Err(error) = std::thread::Builder::new().name("hair".into()).spawn(read) {
            let _ = failed.send(Err(format!("Can't start a thread to read {file}: {error}")));
        }
        Self {
            root: root.to_owned(),
            model: model.to_owned(),
            file: file.to_owned(),
            reads: Some(receive),
            edit: None,
            disk: None,
            other: None,
            asks: false,
            tool: HairTool::default(),
            brush: Brush::default(),
            held: None,
            over: None,
            shown: None,
            said: None,
            wrong: None,
        }
    }

    /// Takes what is finished. Whether it still waits for something, so that the page is painted again soon.
    pub fn poll(&mut self) -> bool {
        if let Some(reads) = &self.reads {
            match reads.try_recv() {
                Ok(Ok((edit, disk))) => (self.edit, self.disk, self.reads) = (Some(edit), disk, None),
                Ok(Err(why)) => (self.wrong, self.reads) = (Some(why), None),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => (self.wrong, self.reads) = (Some(format!("Can't read {}", self.file)), None),
            }
        }
        if let Some(edit) = &mut self.edit {
            edit.poll();
        }
        self.reads.is_some() || self.edit.as_ref().is_some_and(HairEdit::is_shading)
    }

    /// Shows the hair on a figure of the world. Whether it is another one than before.
    pub fn show(&mut self, world: &mut World, figure: EntityId) -> bool {
        let Some(style) = self.edit.as_ref().map(HairEdit::style) else { return false };
        if self.shown.as_ref().is_some_and(|shown| Arc::ptr_eq(shown, style)) {
            return false;
        }
        self.shown = Some(style.clone());
        world.resources.insert(HairStyles3D([(figure, style.clone())].into()));
        true
    }

    // ---- What there is

    pub fn path(&self) -> PathBuf {
        self.root.join(&self.file)
    }

    pub fn wrong(&self) -> Option<&str> {
        self.wrong.as_deref()
    }

    pub fn tool(&self) -> HairTool {
        self.tool
    }

    pub fn is_mirrored(&self) -> bool {
        self.brush.is_mirrored
    }

    pub fn can(&self, press: Press) -> bool {
        match (press, &self.edit) {
            (_, None) => false,
            (Press::Undo, Some(edit)) => edit.can_undo(),
            (Press::Redo, Some(edit)) => edit.can_redo(),
            _ => true,
        }
    }

    pub fn value(&self, slider: Slider) -> f32 {
        match slider {
            Slider::Radius => self.brush.radius * 100.0,
            Slider::Strength => self.brush.strength * 100.0,
            Slider::Falloff => self.brush.falloff * 100.0,
        }
    }

    pub fn is_changed(&self) -> bool {
        self.edit.as_ref().is_some_and(HairEdit::is_changed)
    }

    /// The line at the foot: what the last step did, or what can be done now.
    pub fn status(&self) -> (String, bool) {
        if let Some(said) = &self.said {
            return said.clone();
        }
        let says = match (&self.wrong, &self.edit, self.tool) {
            (Some(why), ..) => return (why.clone(), true),
            (_, None, _) => "Loading the hair…",
            (.., HairTool::Comb) => "Drag over the hair to comb it. Shift smooths, [ and ] change the radius.",
            (.., HairTool::Smooth) => "Drag over the hair to smooth it. [ and ] change the radius.",
            (.., HairTool::Cut) => "Drag across the hair to cut it. [ and ] change the radius.",
        };
        (says.into(), false)
    }

    fn say(&mut self, says: impl Into<String>, is_bad: bool) {
        self.said = Some((says.into(), is_bad));
    }

    // ---- What somebody does

    pub fn press(&mut self, press: Press) {
        self.said = None;
        match press {
            Press::Tool(tool) => self.tool = tool,
            Press::Mirror => self.brush.is_mirrored = !self.brush.is_mirrored,
            Press::Undo | Press::Redo => {
                self.held = None;
                let is_undo = press == Press::Undo;
                let is_done = self.edit.as_mut().is_some_and(|edit| if is_undo { edit.undo() } else { edit.redo() });
                if is_done {
                    self.say(if is_undo { "Undo" } else { "Redo" }, false);
                }
            }
        }
    }

    pub fn set(&mut self, slider: Slider, value: f32) {
        let [low, high] = slider.range();
        if value.is_nan() {
            return;
        }
        let share = value.clamp(low, high) / 100.0;
        match slider {
            Slider::Radius => self.brush.radius = share,
            Slider::Strength => self.brush.strength = share,
            Slider::Falloff => self.brush.falloff = share,
        }
    }

    pub fn key(&mut self, key: Key, held: Modifiers) -> bool {
        match key {
            Key::Z if held.primary() => self.press(if held.shift { Press::Redo } else { Press::Undo }),
            Key::Y if held.primary() => self.press(Press::Redo),
            _ if held.primary() || held.alt => return false,
            Key::LeftBracket => self.set(Slider::Radius, self.value(Slider::Radius) / LARGER),
            Key::RightBracket => self.set(Slider::Radius, self.value(Slider::Radius) * LARGER),
            Key::Escape if self.held.is_some() => self.cancel(),
            _ => return false,
        }
        true
    }

    /// The pointer looks along `ray` with no button held. `model` is where the model stands and `ahead` the way the camera looks. Whether
    /// the ring of the brush is somewhere else now.
    pub fn hover(&mut self, ray: Option<(Vec3, Vec3)>, ahead: Vec3, model: &Affine3A) -> bool {
        let back = model.inverse();
        let picked = ray.zip(self.edit.as_ref()).and_then(|((from, way), edit)| edit.pick(back.transform_point3(from), back.transform_vector3(way)));
        let over = picked.map(|picked| (picked.place, back.transform_vector3(ahead).normalize_or(Vec3::NEG_Z)));
        std::mem::replace(&mut self.over, over) != over
    }

    /// The left button goes down. Whether there is hair, or the click is for the camera.
    pub fn down(&mut self, ray: (Vec3, Vec3), ahead: Vec3, model: &Affine3A, smooths: bool) -> bool {
        self.hover(Some(ray), ahead, model);
        let Some((last, ahead)) = self.over else { return false };
        self.said = None;
        self.held = Some(Held { tool: if smooths { HairTool::Smooth } else { self.tool }, last, ahead });
        // Combing needs a way to go, and the others begin at once.
        self.go_to(last);
        true
    }

    /// The pointer moves while the button is held.
    pub fn drag(&mut self, (from, way): (Vec3, Vec3), model: &Affine3A) {
        let Some(held) = &self.held else { return };
        let back = model.inverse();
        let ray = (back.transform_point3(from), back.transform_vector3(way));
        let Some(place) = plane_meets(ray, held.last, held.ahead) else { return };
        // The head is round, so the brush goes nearer or further away with the hair. Half of the way is enough for that, and evens out
        // that the next strand can lie behind the last one.
        let picked = self.edit.as_ref().and_then(|edit| edit.pick(ray.0, ray.1));
        let near = picked.filter(|picked| picked.place.distance(place) < self.brush.radius * 2.0);
        self.go_to(near.map_or(place, |picked| place.lerp(picked.place, 0.5)));
    }

    fn go_to(&mut self, place: Vec3) {
        let (Some(held), Some(edit)) = (&mut self.held, &mut self.edit) else { return };
        edit.stroke(held.tool, &self.brush, held.last, place);
        held.last = place;
        self.over = Some((place, held.ahead));
    }

    /// The button is let go. The stroke is one step of Undo.
    pub fn up(&mut self) {
        if let (Some(_), Some(edit)) = (self.held.take(), &mut self.edit) {
            edit.end_stroke();
        }
    }

    pub fn cancel(&mut self) {
        if let (Some(_), Some(edit)) = (self.held.take(), &mut self.edit) {
            edit.cancel_stroke();
        }
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// The ring of the brush in the world, facing the camera.
    pub fn ring(&self, theme: &Theme, model: &Affine3A) -> Option<Shape> {
        let (middle, ahead) = self.over?;
        let (x, y) = ahead.any_orthonormal_pair();
        let places = (0..48).map(|step| {
            let (sin, cos) = (step as f32 * std::f32::consts::TAU / 48.0).sin_cos();
            model.transform_point3(middle + (x * cos + y * sin) * self.brush.radius)
        });
        let ink = if self.held.as_ref().map_or(self.tool, |held| held.tool) == HairTool::Cut { theme.danger } else { theme.accent };
        Some(Shape::new(Form::Line { places: places.collect(), is_closed: true }).lined(2.0, ink))
    }

    // ---- The file

    /// Writes the `.groom` file. It keeps the hair as it was made next to the changes. If another program changed the file meanwhile,
    /// nothing is written, and it [`asks`](Self::asks).
    pub fn save(&mut self) -> Result<(), String> {
        self.up();
        if !self.is_changed() {
            return Ok(());
        }
        let now = fingerprint(&self.path())?;
        if now == self.disk {
            return self.write();
        }
        self.ask(now);
        Ok(())
    }

    fn write(&mut self) -> Result<(), String> {
        let path = self.path();
        let Some(edit) = &mut self.edit else { return Ok(()) };
        let bytes = edit.file();
        crate::editor::write_note(&path, &bytes).map_err(|error| format!("Can't write {}: {}", self.file, std::io::Error::from(error)))?;
        edit.was_saved();
        (self.disk, self.other, self.asks) = (Some(of_bytes(&bytes)), None, false);
        self.say(format!("Saved {}", self.file), false);
        Ok(())
    }

    fn ask(&mut self, now: Option<u64>) {
        let what = if now.is_none() { "deleted" } else { "changed" };
        self.say(format!("{} was {what} by another program. Choose which version to keep before saving.", self.file), true);
        (self.other, self.asks) = (Some(now), true);
    }

    /// Whether somebody has to be asked now which file counts. It is said once, and again by each try to save.
    pub fn asks(&mut self) -> bool {
        std::mem::take(&mut self.asks)
    }

    /// Writes the hair of this page over what another program left.
    pub fn keep_mine(&mut self) -> Result<(), String> {
        self.up();
        let now = fingerprint(&self.path())?;
        if self.other == Some(now) || now == self.disk {
            return self.write();
        }
        self.ask(now);
        Ok(())
    }

    /// Reads the file again. The changes made here are gone.
    pub fn take_other(&mut self) {
        let (tool, brush) = (self.tool, self.brush);
        *self = Self { tool, brush, ..Self::new(&self.root, &self.model, &self.file) };
        self.say(format!("Reloaded {}, changed by another program", self.file), false);
    }

    /// Files of the project were written, came or went, or any of them if there are none.
    pub fn changed(&mut self, files: &[PathBuf]) {
        let is_own = files.is_empty() || files.contains(&self.path());
        // What is still being read is new enough, unless it couldn't be read.
        if !is_own || self.edit.is_none() && self.wrong.is_none() {
            return;
        }
        match fingerprint(&self.path()) {
            Ok(now) if self.edit.is_some() && now == self.disk => (self.other, self.asks) = (None, false),
            Ok(_) if !self.is_changed() => self.take_other(),
            // Once is enough for the same file.
            Ok(now) if self.other == Some(now) => {}
            Ok(now) => self.ask(now),
            Err(why) => self.say(why, true),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use horizon::render3d::hair::Groom;

    use super::super::super::character::{BESIDE, FIGURE, FIGURE_PLACE};
    use super::*;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const GROOM: &str = "models/figure.groom";

    /// The page for the character that a new project has.
    fn page(name: &str) -> (Folder, HairPage) {
        let folder = Folder(std::env::temp_dir().join(format!("hex-hair-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&folder.0);
        std::fs::create_dir_all(folder.0.join("models")).unwrap();
        std::fs::write(folder.0.join(FIGURE_PLACE), FIGURE).unwrap();
        let (_, groom) = BESIDE.iter().find(|(place, _)| *place == GROOM).unwrap();
        std::fs::write(folder.0.join(GROOM), groom).unwrap();
        let mut page = HairPage::new(&folder.0, FIGURE_PLACE, GROOM);
        assert_eq!(page.status().0, "Loading the hair…");
        settle(&mut page);
        assert_eq!(page.wrong(), None);
        (folder, page)
    }

    fn settle(page: &mut HairPage) {
        let end = Instant::now() + Duration::from_secs(120);
        while page.poll() {
            assert!(Instant::now() < end, "the hair doesn't come");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A ray from behind the figure to a place in the hair on the back of its head. It looks along -Z, so its back is at +Z.
    fn ray(x: f32, y: f32) -> (Vec3, Vec3) {
        (Vec3::new(x, y, 2.0), Vec3::NEG_Z)
    }

    #[test]
    fn hair_is_combed_cut_undone_and_saved() {
        let (folder, mut page) = page("strokes");
        let before = std::fs::read(folder.0.join(GROOM)).unwrap();
        let place = Affine3A::from_translation(Vec3::X * 3.0);
        let at = |x: f32, y: f32| (ray(x, y).0 + Vec3::X * 3.0, Vec3::NEG_Z);
        let groom = Groom::read(&before).unwrap();
        let high = groom.high.y - 0.08;
        // The camera gets the click where there is no hair.
        assert!(!page.down(at(0.9, high), Vec3::NEG_Z, &place, false) && page.ring(&Theme::default(), &place).is_none());
        let began = Instant::now();
        assert!(page.down(at(0.03, high), Vec3::NEG_Z, &place, false) && page.is_held());
        for step in 0..10 {
            page.drag(at(0.03 + step as f32 * 0.004, high), &place);
        }
        println!("11 moves of a brush take {:.1} ms", began.elapsed().as_secs_f32() * 1000.0);
        assert!(page.ring(&Theme::default(), &place).is_some());
        page.up();
        assert!(page.is_changed() && page.can(Press::Undo) && !page.can(Press::Redo));
        let combed = page.edit.as_ref().unwrap().style().clone();
        let began = Instant::now();
        settle(&mut page);
        println!("normals and light take {:.0} ms", began.elapsed().as_secs_f32() * 1000.0);
        // Escape takes back a stroke that isn't finished.
        page.press(Press::Tool(HairTool::Cut));
        assert!(page.down(at(0.0, high), Vec3::NEG_Z, &place, false));
        page.drag(at(0.05, high), &place);
        assert!(page.key(Key::Escape, Modifiers::default()) && !page.is_held());
        assert_eq!(page.edit.as_ref().unwrap().style().places, combed.places);
        assert_eq!(page.edit.as_ref().unwrap().style().marks, combed.marks);

        page.save().unwrap();
        assert!(!page.is_changed() && page.status().0.starts_with("Saved"));
        let saved = Groom::read(&std::fs::read(folder.0.join(GROOM)).unwrap()).unwrap();
        assert!(saved.places == groom.places && saved.style.is_some_and(|style| style.places == combed.places && style.shade.is_some()));
        page.press(Press::Undo);
        assert!(page.is_changed());
        page.save().unwrap();
        assert!(Groom::read(&std::fs::read(folder.0.join(GROOM)).unwrap()).unwrap() == groom, "Undo and Save don't give the hair of the start");
    }

    #[test]
    fn another_program_changes_the_file() {
        let (folder, mut page) = page("other");
        let file = folder.0.join(GROOM);
        let mut other = Groom::read(&std::fs::read(&file).unwrap()).unwrap();
        other.slot = "strands".into();
        let other = other.write();
        // Without changes here the other file counts.
        std::fs::write(&file, &other).unwrap();
        page.changed(&[]);
        settle(&mut page);
        assert_eq!(page.edit.as_ref().unwrap().groom().slot, "strands");
        let high = page.edit.as_ref().unwrap().groom().high.y - 0.08;
        let mut comb = |page: &mut HairPage| {
            assert!(page.down(ray(0.03, high), Vec3::NEG_Z, &Affine3A::IDENTITY, false));
            page.drag(ray(0.06, high), &Affine3A::IDENTITY);
            page.up();
            assert!(page.is_changed());
        };
        comb(&mut page);
        std::fs::write(&file, b"something else").unwrap();
        page.changed(&[file.clone()]);
        assert!(page.asks() && !page.asks());
        page.save().unwrap();
        assert!(page.asks() && std::fs::read(&file).unwrap() == b"something else", "it wrote over the file of somebody else");
        page.keep_mine().unwrap();
        assert!(!page.is_changed() && Groom::read(&std::fs::read(&file).unwrap()).unwrap().style.is_some());
        // A file that is none says why, and hair can't be changed until there is another one.
        std::fs::write(&file, b"something else").unwrap();
        page.changed(&[]);
        settle(&mut page);
        assert!(page.wrong().is_some_and(|why| why.contains(GROOM)) && page.status().1 && !page.can(Press::Undo));
        assert!(!page.down(ray(0.03, high), Vec3::NEG_Z, &Affine3A::IDENTITY, false));
        std::fs::write(&file, &other).unwrap();
        page.changed(&[]);
        settle(&mut page);
        assert_eq!(page.wrong(), None);
        comb(&mut page);
    }

    #[test]
    fn the_brush_keeps_its_range() {
        let folder = Folder(std::env::temp_dir().join("hex-hair-nowhere"));
        let mut page = HairPage::new(&folder.0, "a.glb", "a.groom");
        for _ in 0..40 {
            page.key(Key::RightBracket, Modifiers::default());
        }
        assert_eq!(page.value(Slider::Radius), 10.0);
        page.set(Slider::Strength, -4.0);
        page.set(Slider::Falloff, f32::NAN);
        assert_eq!((page.value(Slider::Strength).round(), page.value(Slider::Falloff).round()), (5.0, 60.0));
        assert!(Slider::ALL.iter().all(|slider| !slider.name().is_empty() && slider.range()[0] < slider.range()[1]));
        page.press(Press::Mirror);
        assert!(!page.is_mirrored() && page.tool() == HairTool::Comb && TOOLS.len() == 3);
        settle(&mut page);
        assert!(page.wrong().is_some() && page.save().is_ok());
    }
}
