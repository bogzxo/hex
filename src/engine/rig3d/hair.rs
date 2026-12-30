//! The page Hair of the Character Editor: brushes over the hair of the model. What a brush does to the hair is in [`HairEdit`], and
//! here is which one is out, what the pointer and the keys do, and the file.

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use glam::{Affine3A, Vec3};
use horizon::assets3d::AssetPath;
use horizon::components3d::Hair3D;
use horizon::hair3d::{HairEdit, HairTool};
use horizon::render3d::hair::{Brush, HairStyle};
use horizon::scene::{ComponentId, EntityId, World};
use horizon::scene3d::HairStyles3D;
use horizon_input::{Key, Modifiers};
use horizon_ui::Theme;
use horizon_ui::details::{Block, DetailsEvent, Holds, PageRow};
use horizon_ui::lists::ListLine;
use horizon_ui::overlay::{Form, Shape, plane_meets};
use horizon_ui::theme::Tone;
use horizon_ui::units::Unit;
use horizon_ui::view::{Parts, Rows, Said};

use super::super::document::{number, unquote};
use super::super::prefabs::parse_tint;
use super::Wearer;
use super::page::{Look, PageModel, Side};

const TOOL: &str = "tool";
const TIP: &str = "tip";
const PAGE: &str = "brush";

const RADIUS: &str = "radius";
const STRENGTH: &str = "strength";
const FALLOFF: &str = "falloff";
const MIRROR: &str = "mirror";
/// The least and the most of each. The radius is in meters, the others are shares.
const RADII: [f64; 2] = [0.005, 0.1];
const STRENGTHS: [f64; 2] = [0.05, 1.0];
const FALLOFFS: [f64; 2] = [0.0, 1.0];
/// How much one press of a bracket changes the radius.
const LARGER: f32 = 1.2;

const TOOLS: [(HairTool, &str, &str); 3] = [
    (HairTool::Comb, "Comb", "Turns hair along the drag and preserves guide length."),
    (HairTool::Cut, "Cut", "Shortens the guides that cross the brush."),
    (HairTool::Smooth, "Smooth", "Smooths guide bends. Hold Shift to smooth with any brush."),
];

/// A stroke that is being made, on the plane that goes through its first place and faces the camera. Places are those of the model.
struct Held {
    tool: HairTool,
    last: Vec3,
    ahead: Vec3,
}

/// What a thread reads: the hair, and the fingerprint of its file.
type Read = Result<(HairEdit, Option<u64>), String>;

/// Hair that can be edited.
struct Open {
    edit: HairEdit,
    /// The file has something else than this hair had when it was read or saved last.
    is_apart: bool,
}

impl Open {
    fn is_changed(&self) -> bool {
        self.is_apart || self.edit.is_changed()
    }
}

#[derive(Default)]
pub(super) struct HairPage {
    root: PathBuf,
    /// The paths of the model and of its `.groom` file in the project.
    model: String,
    file: String,
    /// Whether the file was asked for. That is when the page comes in front for the first time.
    is_read: bool,
    reads: Option<Receiver<Read>>,
    open: Option<Open>,
    /// The hair with the changes that were made here before the file of another program was read, or that file after a step back. The
    /// last is told by `is_back`.
    aside: Option<Open>,
    is_back: bool,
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
    /// How the hair of the selected entity looks, without what makes it longer or thinner than its file says.
    look: Hair3D,
    /// The Hair3D that the page puts on the figure.
    part: Option<ComponentId>,
    shows_saved: bool,
    /// What the last step did, and whether that is bad news.
    said: Option<(String, bool)>,
    /// Why nothing can be edited.
    wrong: Option<String>,
    revision: u64,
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
    pub fn new(root: PathBuf, model: &str) -> Self {
        let mut own = Self { root, model: model.to_owned(), ..Self::default() };
        own.file = own.usual();
        own
    }

    /// The file for a model that nobody wears in the scene.
    fn usual(&self) -> String {
        Path::new(&self.model).with_extension("groom").to_string_lossy().replace('\\', "/")
    }

    /// Reads the hair and the model it is for on a thread. [`poll`](PageModel::poll) takes it over.
    fn read(&mut self) {
        let (send, receive) = channel();
        let (folder, model, file, failed) = (self.root.clone(), self.model.clone(), self.file.clone(), send.clone());
        let read = move || {
            let read = fingerprint(&folder.join(&file)).and_then(|disk| match disk {
                Some(_) => Ok((HairEdit::open(&folder, &model, &file)?, disk)),
                None => Err(format!("{file} doesn't exist. This page edits the .groom file that a Hair3D names.")),
            });
            drop(send.send(read));
        };
        if let Err(error) = std::thread::Builder::new().name("hair".into()).spawn(read) {
            drop(failed.send(Err(format!("Can't start a thread to read {}: {error}", self.file))));
        }
        (self.reads, self.is_read) = (Some(receive), true);
        (self.open, self.held, self.over, self.other, self.wrong) = (None, None, None, None, None);
        self.shows_saved = false;
        self.asks = false;
        self.revision += 1;
    }

    fn path(&self) -> PathBuf {
        self.root.join(&self.file)
    }

    fn style(&self) -> Option<&Arc<HairStyle>> {
        self.open.as_ref().map(|open| {
            if self.shows_saved { open.edit.saved_style() } else { open.edit.style() }
        })
    }

    fn has_changes(&self) -> bool {
        self.open.as_ref().is_some_and(Open::is_changed)
    }

    fn say(&mut self, says: impl Into<String>, is_bad: bool) {
        self.said = Some((says.into(), is_bad));
        self.revision += 1;
    }

    fn page(&self) -> horizon_ui::details::Page {
        let usual = Brush::default();
        let row = |id: &str, name: &str, now: f32, usual: f32, range, step, unit| {
            let holds = Holds::Number { value: f64::from(now), range, step, unit, has_slider: true, is_whole: false };
            Block::Row(PageRow::new(id, name, holds).changed(now != usual))
        };
        let mirror = PageRow::new(MIRROR, "Mirror", Holds::Switch(self.brush.is_mirrored)).tipped("The other side of the head gets the same strokes");
        let brush = TOOLS.iter().find(|(tool, ..)| *tool == self.tool).map_or("Brush", |(_, name, _)| *name);
        let mut blocks = vec![
            Block::section(brush),
            row(RADIUS, "Radius", self.brush.radius, usual.radius, RADII, 0.005, Unit::CENTIMETRES),
            row(STRENGTH, "Strength", self.brush.strength, usual.strength, STRENGTHS, 0.05, Unit::PERCENT),
            row(FALLOFF, "Falloff", self.brush.falloff, usual.falloff, FALLOFFS, 0.05, Unit::PERCENT),
            Block::Row(mirror.changed(self.brush.is_mirrored != usual.is_mirrored)),
        ];
        if let Some(open) = &self.open {
            let groom = open.edit.groom();
            blocks.push(Block::section("Hair"));
            blocks.push(Block::Row(PageRow::value("Strands", groom.strands().to_string())));
            blocks.push(Block::Row(PageRow::value("Guides", open.edit.style().marks.len().to_string())));
            blocks.push(Block::Row(PageRow::value("Material", groom.slot.as_str())));
        }
        horizon_ui::details::Page { blocks, is_small: true, ..horizon_ui::details::Page::new(self.file.as_str(), self.title(), self.file.as_str()) }
    }

    fn set(&mut self, id: &str, value: f64) {
        let (own, [low, high]) = match id {
            RADIUS => (&mut self.brush.radius, RADII),
            STRENGTH => (&mut self.brush.strength, STRENGTHS),
            FALLOFF => (&mut self.brush.falloff, FALLOFFS),
            _ => return,
        };
        if !value.is_nan() {
            *own = value.clamp(low, high) as f32;
            self.revision += 1;
        }
    }

    // ---- Strokes

    fn see(&mut self, look: Option<&Look>) {
        self.over = look.zip(self.open.as_ref()).and_then(|(look, open)| {
            let back = look.model.inverse();
            let picked = open.edit.pick(back.transform_point3(look.ray.0), back.transform_vector3(look.ray.1))?;
            Some((picked.place, back.transform_vector3(look.ahead).normalize_or(Vec3::NEG_Z)))
        });
    }

    fn go_to(&mut self, place: Vec3) {
        let (Some(held), Some(open)) = (&mut self.held, &mut self.open) else { return };
        open.edit.stroke(held.tool, &self.brush, held.last, place);
        held.last = place;
        self.over = Some((place, held.ahead));
        self.revision += 1;
    }

    /// The ring of the brush in the world, facing the camera.
    fn ring(&self, theme: &Theme, model: &Affine3A) -> Option<Shape> {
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

    fn write(&mut self) -> Result<(), String> {
        let path = self.path();
        let Some(open) = &mut self.open else { return Ok(()) };
        let bytes = open.edit.file();
        write_to(&path, &bytes)?;
        open.edit.was_saved();
        open.is_apart = false;
        if let Some(aside) = &mut self.aside {
            aside.is_apart = true;
        }
        (self.disk, self.other, self.asks) = (Some(of_bytes(&bytes)), None, false);
        self.say(format!("Saved {}", self.file), false);
        Ok(())
    }

    fn ask(&mut self, now: Option<u64>) {
        let what = if now.is_none() { "deleted" } else { "changed" };
        self.say(format!("{} was {what} by another program. Choose which version to keep before saving.", self.file), true);
        (self.other, self.asks) = (Some(now), true);
    }

    fn reload(&mut self) {
        self.read();
        self.say(format!("Reloaded {}, changed by another program", self.file), false);
    }
}

fn write_to(path: &Path, bytes: &[u8]) -> Result<(), String> {
    crate::editor::write_note(path, bytes).map_err(|error| format!("Can't write {}: {}", path.display(), std::io::Error::from(error)))
}

/// How the hair of an entity looks. Its length and density stay as in the file, or a brush would not meet what it changes.
fn look_of(wearer: &Wearer) -> Option<Hair3D> {
    let own = wearer.parts.iter().find(|part| part.kind == "Hair3D")?;
    let field = |name: &str| own.fields.iter().find(|(field, _)| field == name).map(|(_, value)| value.trim());
    let color = |name: &str, usual| field(name).and_then(parse_tint).unwrap_or(usual);
    let value = |name: &str, usual| field(name).and_then(number).unwrap_or(usual);
    let usual = Hair3D::default();
    Some(Hair3D {
        groom: AssetPath::new(&unquote(field("groom")?)),
        color: color("color", usual.color),
        tip_color: color("tip_color", usual.tip_color),
        root_darkness: value("root_darkness", usual.root_darkness),
        variation: value("variation", usual.variation),
        gloss: value("gloss", usual.gloss),
        thickness: value("thickness", usual.thickness),
        tip_thickness: value("tip_thickness", usual.tip_thickness),
        ..usual
    })
}

impl PageModel for HairPage {
    fn build(&self, side: Side, parts: &mut Parts<'_>) {
        if let Some(why) = &self.wrong {
            if side == Side::Left {
                parts.words(TIP, why.as_str(), Tone::Warning);
            }
            return;
        }
        match side {
            Side::Left => {
                parts.head("tools", "Tools", vec![]);
                let lines: Vec<_> = TOOLS.iter().map(|(_, name, _)| ListLine {
                    name: (*name).to_owned(),
                    is_quiet: self.open.is_none(),
                    ..ListLine::default()
                }).collect();
                let selected = TOOLS.iter().position(|(tool, ..)| *tool == self.tool);
                parts.list(TOOL, Rows::new(Rc::new(lines)).chosen(selected));
            }
            Side::Cards => {}
            Side::Right => parts.details(PAGE, self.page()),
        }
    }

    fn tip(&self, list: &'static str, line: usize) -> Option<String> {
        if list != TOOL { return None; }
        TOOLS.get(line).map(|(_, _, tip)| (*tip).to_owned())
    }

    fn heard(&mut self, _: Side, part: &'static str, said: Said) {
        match said {
            Said::Chose(Some(index)) if part == TOOL && self.open.is_some() => {
                if let Some((tool, ..)) = TOOLS.get(index) {
                    (self.tool, self.said) = (*tool, None);
                    self.revision += 1;
                }
            }
            Said::Details(DetailsEvent::Number(id, value)) => self.set(&id, value),
            Said::Details(DetailsEvent::Switched(id, is_on)) if id == MIRROR => {
                self.brush.is_mirrored = is_on;
                self.revision += 1;
            }
            _ => {}
        }
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn compares(&self) -> Option<bool> {
        self.open.as_ref().filter(|open| !open.is_apart).map(|_| self.shows_saved)
    }

    fn compare(&mut self, shows_saved: bool) {
        if self.compares().is_none() || self.shows_saved == shows_saved { return; }
        self.let_go(false);
        self.shows_saved = shows_saved;
        self.over = None;
        self.revision += 1;
    }

    fn stands_for(&mut self, wearer: Option<&Wearer>) {
        // The last one stays while something else is selected.
        let Some(look) = wearer.and_then(look_of).filter(|look| *look != self.look) else { return };
        let file = look.groom.as_str().to_owned();
        self.look = look;
        self.revision += 1;
        if !file.is_empty() && file != self.file && !self.has_changes() {
            (self.file, self.aside, self.said) = (file, None, None);
            if self.is_read {
                self.read();
            }
        }
    }

    fn show(&mut self, world: &mut World, figure: EntityId, is_in_front: bool) {
        if !is_in_front {
            self.over = None;
            self.shows_saved = false;
            world.resources.remove::<HairStyles3D>();
            if let Some(hair) = self.part {
                world.set_enabled(hair, false);
            }
            return;
        }
        if !self.is_read {
            self.read();
        }
        let hair = Hair3D { groom: AssetPath::new(&self.file), ..self.look.clone() };
        match self.part {
            Some(own) => {
                world.set_enabled(own, true);
                if let Some(there) = world.component_mut::<Hair3D>(own).filter(|there| **there != hair) {
                    *there = hair;
                }
            }
            None => self.part = world.add(figure, hair),
        }
        match self.style() {
            Some(style) => world.resources.insert(HairStyles3D([(figure, style.clone())].into())),
            None => world.resources.remove::<HairStyles3D>(),
        };
    }

    fn status(&self) -> (String, bool) {
        if let Some(said) = &self.said {
            return said.clone();
        }
        let says = match (&self.wrong, &self.open, self.tool) {
            (Some(why), ..) => return (why.clone(), true),
            (_, None, _) => "Loading hair\u{2026}",
            (.., HairTool::Comb) => "Drag over the hair to comb it. Shift smooths, [ and ] change the radius.",
            (.., HairTool::Smooth) => "Drag over the hair to smooth it. [ and ] change the radius.",
            (.., HairTool::Cut) => "Drag across the hair to cut it. [ and ] change the radius.",
        };
        (says.into(), false)
    }

    fn title(&self) -> String {
        self.file.rsplit('/').next().unwrap_or_default().to_owned()
    }

    fn unsaved(&self) -> Vec<PathBuf> {
        if self.has_changes() { vec![self.path()] } else { vec![] }
    }

    fn steps(&self) -> [bool; 2] {
        let own = self.open.as_ref().map_or([false; 2], |open| [open.edit.can_undo(), open.edit.can_redo()]);
        let aside = self.aside.is_some();
        [own[0] || aside && !self.is_back, own[1] || aside && self.is_back]
    }

    fn history(&mut self, redo: bool) {
        self.let_go(false);
        let is_done = self.open.as_mut().is_some_and(|open| if redo { open.edit.redo() } else { open.edit.undo() });
        if !is_done {
            if self.aside.is_none() || self.is_back != redo {
                return;
            }
            // The step that read the file of another program.
            std::mem::swap(&mut self.open, &mut self.aside);
            (self.is_back, self.reads, self.wrong, self.over) = (!redo && self.aside.is_some(), None, None, None);
            self.shows_saved = false;
        }
        self.say(if redo { "Redo" } else { "Undo" }, false);
    }

    fn save(&mut self) -> Result<(), String> {
        self.let_go(true);
        if !self.has_changes() {
            return Ok(());
        }
        let now = fingerprint(&self.path())?;
        if now == self.disk {
            return self.write();
        }
        self.ask(now);
        Ok(())
    }

    fn asks(&mut self) -> Vec<PathBuf> {
        if std::mem::take(&mut self.asks) { vec![self.path()] } else { vec![] }
    }

    fn keep_mine(&mut self, _: &Path) -> Result<(), String> {
        self.let_go(true);
        let now = fingerprint(&self.path())?;
        if self.other == Some(now) || now == self.disk {
            return self.write();
        }
        self.ask(now);
        Ok(())
    }

    fn take_other(&mut self, _: &Path) -> Result<(), String> {
        self.let_go(true);
        let mine = self.open.take();
        self.reload();
        (self.aside, self.is_back) = (mine.map(|open| Open { is_apart: true, ..open }), false);
        Ok(())
    }

    fn save_as(&mut self, file: &Path, target: &Path) -> Result<(), String> {
        self.let_go(true);
        if let Some(open) = &mut self.open {
            write_to(target, &open.edit.file())?;
        }
        self.take_other(file)
    }

    fn files_changed(&mut self, files: &[PathBuf]) {
        let is_own = files.is_empty() || files.contains(&self.path());
        // What is still being read is new enough, unless it couldn't be read.
        if !is_own || !self.is_read || self.open.is_none() && self.wrong.is_none() {
            return;
        }
        match fingerprint(&self.path()) {
            Ok(now) if self.open.is_some() && now == self.disk => (self.other, self.asks) = (None, false),
            // A file that is still missing says nothing new.
            Ok(None) if self.wrong.is_some() => {}
            Ok(_) if !self.has_changes() => self.reload(),
            // Once is enough for the same file.
            Ok(now) if self.other == Some(now) => {}
            Ok(now) => self.ask(now),
            Err(why) => self.say(why, true),
        }
    }

    fn poll(&mut self) -> bool {
        let read = self.reads.as_ref().map(Receiver::try_recv);
        match read {
            Some(Err(TryRecvError::Empty)) | None => {}
            Some(read) => {
                match read.unwrap_or_else(|_| Err(format!("Can't read {}", self.file))) {
                    Ok((edit, disk)) => (self.open, self.disk) = (Some(Open { edit, is_apart: false }), disk),
                    Err(why) => (self.wrong, self.said) = (Some(why), None),
                }
                self.reads = None;
                self.revision += 1;
            }
        }
        if let Some(open) = &mut self.open {
            let before = open.edit.style().clone();
            open.edit.poll();
            if !Arc::ptr_eq(&before, open.edit.style()) {
                self.revision += 1;
            }
        }
        self.reads.is_some() || self.open.as_ref().is_some_and(|open| open.edit.is_shading())
    }

    fn hover(&mut self, look: Option<&Look>) {
        self.see(look.filter(|_| !self.shows_saved));
    }

    fn grab(&mut self, look: &Look, held: Modifiers) -> bool {
        if self.shows_saved { return false; }
        self.see(Some(look));
        let Some((last, ahead)) = self.over else { return false };
        self.said = None;
        self.held = Some(Held { tool: if held.shift { HairTool::Smooth } else { self.tool }, last, ahead });
        // Combing needs a way to go, and the others begin at once.
        self.go_to(last);
        true
    }

    fn drag(&mut self, look: &Look) {
        let Some(held) = &self.held else { return };
        let back = look.model.inverse();
        let ray = (back.transform_point3(look.ray.0), back.transform_vector3(look.ray.1));
        let Some(place) = plane_meets(ray, held.last, held.ahead) else { return };
        // The head is round, so the brush goes nearer or further away with the hair. Half of the way is enough for that, and evens out
        // that the next strand can lie behind the last one.
        let picked = self.open.as_ref().and_then(|open| open.edit.pick(ray.0, ray.1));
        let near = picked.filter(|picked| picked.place.distance(place) < self.brush.radius * 2.0);
        self.go_to(near.map_or(place, |picked| place.lerp(picked.place, 0.5)));
    }

    /// The stroke is one step of Undo.
    fn let_go(&mut self, keeps: bool) {
        let (Some(_), Some(open)) = (self.held.take(), &mut self.open) else { return };
        if keeps {
            open.edit.end_stroke();
            // There is another way to go now.
            if self.is_back && !open.edit.can_redo() {
                (self.aside, self.is_back) = (None, false);
            }
        } else {
            open.edit.cancel_stroke();
        }
        self.revision += 1;
    }

    fn key(&mut self, key: Key, held: Modifiers) -> bool {
        let radius = match key {
            _ if held.primary() || held.alt => return false,
            Key::LeftBracket => self.brush.radius / LARGER,
            Key::RightBracket => self.brush.radius * LARGER,
            _ => return false,
        };
        self.set(RADIUS, f64::from(radius));
        true
    }

    fn shapes(&self, theme: &Theme, model: &Affine3A) -> Vec<Shape> {
        self.ring(theme, model).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use horizon::components3d::Animator3D;
    use horizon::render3d::hair::Groom;

    use super::super::super::character::{BESIDE, FIGURE, FIGURE_PLACE};
    use super::super::wearer::Written3D;
    use super::*;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const GROOM: &str = "models/figure.groom";

    /// The page for the character that a new project has, in front.
    fn page(name: &str) -> (Folder, HairPage, World, EntityId) {
        let folder = Folder(std::env::temp_dir().join(format!("hex-hair-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&folder.0);
        std::fs::create_dir_all(folder.0.join("models")).unwrap();
        std::fs::write(folder.0.join(FIGURE_PLACE), FIGURE).unwrap();
        let (_, groom) = BESIDE.iter().find(|(place, _)| *place == GROOM).unwrap();
        std::fs::write(folder.0.join(GROOM), groom).unwrap();
        let mut page = HairPage::new(folder.0.clone(), FIGURE_PLACE);
        assert_eq!((page.file.as_str(), page.title().as_str()), (GROOM, "figure.groom"));
        let mut world = World::new();
        let figure = world.spawn("Model");
        page.show(&mut world, figure, true);
        assert!(world.get::<Animator3D>(figure).is_none());
        world.add(figure, Animator3D::default());
        assert!(page.status().0.starts_with("Loading"));
        settle(&mut page);
        assert_eq!(page.wrong, None);
        (folder, page, world, figure)
    }

    fn settle(page: &mut HairPage) {
        let end = Instant::now() + Duration::from_secs(120);
        while page.poll() {
            assert!(Instant::now() < end, "the hair doesn't come");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// From behind the figure to a place in the hair on the back of its head. It looks along -Z, so its back is at +Z.
    fn look(x: f32, y: f32) -> Look {
        Look { ray: (Vec3::new(x + 3.0, y, 2.0), Vec3::NEG_Z), ahead: Vec3::NEG_Z, model: Affine3A::from_translation(Vec3::X * 3.0) }
    }

    fn comb(page: &mut HairPage, y: f32) {
        assert!(page.grab(&look(0.03, y), Modifiers::default()));
        page.drag(&look(0.06, y));
        page.let_go(true);
        assert!(page.is_changed() && page.steps() == [true, false]);
    }

    #[test]
    fn hair_is_combed_cut_undone_and_saved() {
        let (folder, mut page, mut world, figure) = page("strokes");
        let before = std::fs::read(folder.0.join(GROOM)).unwrap();
        let groom = Groom::read(&before).unwrap();
        let high = groom.high.y - 0.08;
        // The camera gets the click where there is no hair.
        assert!(!page.grab(&look(0.9, high), Modifiers::default()) && page.shapes(&Theme::default(), &Affine3A::IDENTITY).is_empty());
        let began = Instant::now();
        assert!(page.grab(&look(0.03, high), Modifiers::default()));
        for step in 0..10 {
            page.drag(&look(0.03 + step as f32 * 0.004, high));
        }
        println!("11 moves of a brush take {:.1} ms", began.elapsed().as_secs_f32() * 1000.0);
        assert_eq!(page.shapes(&Theme::default(), &Affine3A::IDENTITY).len(), 1);
        page.let_go(true);
        assert!(page.is_changed() && page.steps() == [true, false]);
        let combed = page.style().unwrap().clone();
        page.show(&mut world, figure, true);
        let shown = |world: &World| world.resources.get::<HairStyles3D>().map(|styles| styles.0[&figure].clone());
        assert!(shown(&world).is_some_and(|style| Arc::ptr_eq(&style, &combed)));
        let saved_style = page.open.as_ref().unwrap().edit.saved_style().clone();
        page.compare(true);
        page.show(&mut world, figure, true);
        assert!(shown(&world).is_some_and(|style| Arc::ptr_eq(&style, &saved_style)));
        assert!(page.is_changed());
        page.compare(false);
        page.show(&mut world, figure, true);
        assert!(shown(&world).is_some_and(|style| Arc::ptr_eq(&style, &combed)));
        assert!(world.get::<Hair3D>(figure).is_some() && world.get::<Animator3D>(figure).is_some());
        page.show(&mut world, figure, false);
        assert!(shown(&world).is_none() && world.get::<Hair3D>(figure).is_some_and(|_| world.entity(figure).unwrap().enabled_components::<Hair3D>().next().is_none()));
        let (began, revision) = (Instant::now(), page.revision());
        settle(&mut page);
        println!("normals and openness take {:.0} ms", began.elapsed().as_secs_f32() * 1000.0);
        assert!(page.revision() > revision, "nobody shows the new light");
        // Escape takes back a stroke that isn't finished.
        page.heard(Side::Left, TOOL, Said::Chose(Some(1)));
        assert!(page.grab(&look(0.0, high), Modifiers::default()));
        page.drag(&look(0.05, high));
        page.let_go(false);
        let now = page.style().unwrap();
        assert!(now.places == combed.places && now.marks == combed.marks);

        page.save().unwrap();
        assert!(!page.is_changed() && page.status().0.starts_with("Saved"));
        let saved = Groom::read(&std::fs::read(folder.0.join(GROOM)).unwrap()).unwrap();
        assert!(saved.places == groom.places && saved.style.is_some_and(|style| style.places == combed.places && style.shade.is_some()));
        page.history(false);
        assert!(page.is_changed());
        page.save().unwrap();
        assert!(Groom::read(&std::fs::read(folder.0.join(GROOM)).unwrap()).unwrap() == groom, "Undo and Save don't give the hair of the start");
    }

    #[test]
    fn another_program_changes_the_file() {
        let (folder, mut page, ..) = page("other");
        let file = folder.0.join(GROOM);
        let mut other = Groom::read(&std::fs::read(&file).unwrap()).unwrap();
        other.slot = "strands".into();
        let other = other.write();
        let slot = |page: &HairPage| page.open.as_ref().unwrap().edit.groom().slot.clone();
        // Without changes here the other file counts.
        std::fs::write(&file, &other).unwrap();
        page.files_changed(&[]);
        settle(&mut page);
        assert_eq!(slot(&page), "strands");
        let high = page.open.as_ref().unwrap().edit.groom().high.y - 0.08;
        comb(&mut page, high);
        std::fs::write(&file, b"something else").unwrap();
        page.files_changed(&[file.clone()]);
        assert_eq!((page.asks(), page.asks()), (vec![file.clone()], vec![]));
        page.save().unwrap();
        assert!(page.asks().len() == 1 && std::fs::read(&file).unwrap() == b"something else", "it wrote over the file of somebody else");
        page.keep_mine(&file).unwrap();
        assert!(!page.is_changed() && Groom::read(&std::fs::read(&file).unwrap()).unwrap().style.is_some());
        // A file that is none says why, and hair can't be changed until there is another one.
        std::fs::write(&file, b"something else").unwrap();
        page.files_changed(&[]);
        settle(&mut page);
        assert!(page.wrong.as_ref().is_some_and(|why| why.contains(GROOM)) && page.status().1 && page.steps() == [false; 2]);
        assert!(!page.grab(&look(0.03, high), Modifiers::default()));
        std::fs::write(&file, &other).unwrap();
        page.files_changed(&[]);
        settle(&mut page);
        assert_eq!(page.wrong, None);
        comb(&mut page, high);
    }

    #[test]
    fn a_step_back_brings_the_changes_again_after_the_other_file_was_taken() {
        let (folder, mut page, ..) = page("aside");
        let file = folder.0.join(GROOM);
        let mut other = Groom::read(&std::fs::read(&file).unwrap()).unwrap();
        let high = other.high.y - 0.08;
        comb(&mut page, high);
        settle(&mut page);
        let mine = page.style().unwrap().places.clone();
        other.slot = "strands".into();
        std::fs::write(&file, other.write()).unwrap();
        // Somebody wants both: their own in another file, and the other one here.
        let copy = folder.0.join("models/mine.groom");
        page.save_as(&file, &copy).unwrap();
        settle(&mut page);
        assert!(Groom::read(&std::fs::read(&copy).unwrap()).unwrap().style.is_some_and(|style| style.places == mine));
        assert!(!page.is_changed() && page.steps() == [true, false] && page.style().unwrap().places != mine);
        page.compare(true);
        page.history(false);
        assert!(page.is_changed() && page.steps() == [true, true] && page.style().unwrap().places == mine && !page.shows_saved);
        page.history(true);
        assert!(!page.is_changed() && page.steps() == [true, false]);
        page.history(false);
        page.save().unwrap();
        assert!(!page.is_changed() && Groom::read(&std::fs::read(&file).unwrap()).unwrap().style.is_some_and(|style| style.places == mine));
        // Another stroke leaves no way to the file of the other program.
        comb(&mut page, high);
    }

    #[test]
    fn the_brush_keeps_its_range_and_the_entity_says_which_file() {
        let mut page = HairPage::new(std::env::temp_dir().join("hex-hair-nowhere"), "a.glb");
        for _ in 0..40 {
            page.key(Key::RightBracket, Modifiers::default());
        }
        page.set(STRENGTH, -4.0);
        page.set(FALLOFF, f64::NAN);
        let usual = Brush::default();
        assert_eq!((page.brush.radius, page.brush.strength, page.brush.falloff), (0.1, 0.05, usual.falloff));
        page.heard(Side::Right, PAGE, Said::Details(DetailsEvent::Switched(MIRROR.into(), !usual.is_mirrored)));
        assert!(page.brush.is_mirrored != usual.is_mirrored);
        let fields = [("groom", "\"models/b.groom\""), ("gloss", "0.8"), ("length", "0.3")].map(|(name, value)| (name.to_owned(), value.to_owned()));
        let part = Written3D { kind: "Hair3D".into(), name: "hair".into(), fields: fields.to_vec() };
        page.stands_for(Some(&Wearer { name: "Ada".into(), parts: vec![part] }));
        page.stands_for(None);
        assert_eq!((page.file.as_str(), page.look.gloss, page.look.length), ("models/b.groom", 0.8, 1.0));
        page.read();
        settle(&mut page);
        assert!(page.wrong.as_ref().is_some_and(|why| why.contains("models/b.groom doesn't exist")) && page.save().is_ok());
    }
}
