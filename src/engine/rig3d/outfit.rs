//! The page Outfit of the Character Editor: the garments of the project, which of them the model wears, and what the file of one says.
//! What is worn here is only tried on. The files are written with Save.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};

use horizon::assets3d::{AssetPath, CookService};
use horizon::components3d::{Garment3D, GarmentFile, GarmentSlot, Garments3D, Support3D};
use horizon::render3d::nanite::mesh3d::rig::BodyZones;
use horizon::scene::{ComponentId, EntityId, World};
use horizon_core::Color;
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, DetailsEvent, Holds, PageRow};
use horizon_ui::lists::{LineSign, LineSource, LineTool, ListLine, Taken};
use horizon_ui::look::files::kind_of;
use horizon_ui::look::parts::Variant;
use horizon_ui::look::{Icon, Ink};
use horizon_ui::theme::Tone;
use horizon_ui::units::Unit;
use horizon_ui::view::{Parts, Rows, Said};

use super::super::clips::write_beside;
use super::super::project_names::{Index, Looks};
use super::page::{PageModel, Side};
use super::wearer::as_written;
use super::{Swap, Wearer};
use crate::words::counted;

const LIST: &str = "garments";
const PAGE: &str = "garment";
const HELP: &str = "help";
const SCENE: &str = "scene";

const APPLY: &str = "apply";
const WEAR: &str = "wear";
const SLOT: &str = "slot";
const FABRIC: &str = "fabric";
const BONE: &str = "bone";
const TINT: &str = "tint";
const DENIER: &str = "denier";
const COVERS: &str = "covers";

const MATERIALS: &str = ".material.hor";
const GARMENTS: &str = ".garment.hor";
/// Steps back that are kept.
const MOST_STEPS: usize = 200;

/// What a step changes.
#[derive(Clone, Default, PartialEq)]
struct State {
    files: BTreeMap<AssetPath, Rc<GarmentFile>>,
    worn: Vec<Garment3D>,
}

#[derive(Default)]
pub(super) struct Outfit {
    root: PathBuf,
    /// What reads the models, and the one that wears the garments.
    body: Option<(Arc<Mutex<CookService>>, AssetPath)>,
    /// The garment that is compared with the body on a thread.
    finds: Option<(AssetPath, Receiver<Result<BodyZones, String>>)>,
    looks: Option<Looks>,
    /// The material files of the project.
    materials: Vec<String>,
    /// The garments that can't be read, each with what is wrong.
    wrong: Vec<(String, String)>,
    now: State,
    /// As the files are on the disk.
    saved: BTreeMap<AssetPath, Rc<GarmentFile>>,
    back: Vec<State>,
    forth: Vec<State>,
    /// What the last step was about. The next one about the same is one with it, as a slider that is dragged.
    about: Option<(AssetPath, String)>,
    chosen: Option<AssetPath>,
    asks: Vec<AssetPath>,
    /// The entity of the scene, and what it wears there. The last one stays known while another one is selected.
    wearer: Option<(Wearer, Vec<Garment3D>)>,
    is_selected: bool,
    applies: bool,
    said: Option<(String, bool)>,
    revision: u64,
    /// The components of the figure, one for each garment that was ever worn at once.
    parts: Vec<ComponentId>,
}

/// `leather_jacket` for `clothes/leather_jacket.garment.hor`.
fn short<'a>(path: &'a str, end: &str) -> &'a str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(end).unwrap_or(name)
}

fn percent(share: f32) -> Holds {
    Holds::Number { value: f64::from(share), range: [0.0, 1.0], step: 0.05, unit: Unit::PERCENT, has_slider: true, is_whole: false }
}

impl Outfit {
    pub fn new(root: PathBuf, cooks: Arc<Mutex<CookService>>, body: AssetPath) -> Self {
        Self { root, body: Some((cooks, body)), ..Self::default() }
    }

    /// Starts to find out what a garment covers. [`poll`](PageModel::poll) takes the answer.
    fn find_covers(&mut self, garment: &AssetPath) {
        let (Some((cooks, body)), Some(file), None) = (&self.body, self.now.files.get(garment), &self.finds) else { return };
        let work = cooks.lock().unwrap_or_else(PoisonError::into_inner).covered_by(body, &file.model);
        let (send, receive) = channel();
        self.changed();
        match std::thread::Builder::new().name("covers".into()).spawn(move || drop(send.send(work()))) {
            Ok(_) => self.finds = Some((garment.clone(), receive)),
            Err(error) => self.said = Some((format!("Can't start a thread: {error}"), true)),
        }
    }

    fn take_covers(&mut self, garment: &AssetPath, found: Result<BodyZones, String>) {
        self.changed();
        let name = short(garment.as_str(), GARMENTS).to_owned();
        self.said = Some(match found {
            Err(why) => (format!("Can't detect what {name} covers: {why}"), true),
            Ok(zones) => {
                let Some(mut now) = self.now.files.get(garment).map(|file| (**file).clone()) else { return };
                let before = now.covers;
                now.set_covers(zones);
                let words = now.covered().join(", ");
                if now.covers != before {
                    self.change(garment, COVERS, |file| *file = now);
                }
                (if words.is_empty() { format!("{name} covers no part of the body completely") } else { format!("{name} covers: {words}") }, false)
            }
        });
    }

    /// The garments that are changed here and not in their files.
    fn changes(&self) -> impl Iterator<Item = &AssetPath> {
        self.now.files.iter().filter(|(path, file)| self.saved.get(*path) != Some(*file)).map(|(path, _)| path)
    }

    /// What the file of one says at this moment, `None` if there is none that can be read.
    fn on_disk(&self, garment: &AssetPath) -> Option<GarmentFile> {
        GarmentFile::read(&std::fs::read_to_string(self.root.join(garment.as_str())).ok()?).ok()
    }

    fn write(&mut self, garment: &AssetPath) -> Result<(), String> {
        let file = self.now.files[garment].clone();
        write_beside(&self.root, garment.as_str(), &file.write()?)?;
        self.saved.insert(garment.clone(), file);
        Ok(())
    }

    fn garment_in(&self, file: &Path) -> Result<AssetPath, String> {
        self.now.files.keys().find(|path| self.root.join(path.as_str()) == file).cloned().ok_or_else(|| format!("{} is no garment of the project", file.display()))
    }

    fn is_worn(&self, garment: &AssetPath) -> bool {
        self.now.worn.iter().any(|own| own.garment == *garment)
    }

    /// The garments in the order of the list: first what is worn, from the outside to the inside, then the others.
    fn listed(&self) -> (Vec<&AssetPath>, Vec<&AssetPath>) {
        let by_slot = |path: &&AssetPath| (self.now.files.get(*path).map(|file| file.slot), path.as_str().to_owned());
        let (mut worn, mut others): (Vec<_>, Vec<_>) = self.now.files.keys().partition(|path| self.is_worn(path));
        worn.sort_by_key(by_slot);
        others.sort_by_key(by_slot);
        (worn, others)
    }

    /// The garment of each line. A head has none.
    fn lines(&self) -> (Vec<Option<&AssetPath>>, Vec<ListLine>) {
        let (worn, others) = self.listed();
        let head = |name: &str, count: usize| ListLine { name: name.to_owned(), note: count.to_string(), is_label: true, ..ListLine::default() };
        let (mut paths, mut lines) = (vec![], vec![]);
        for (name, group, is_worn) in [("Worn", worn, true), ("Garments", others, false)] {
            paths.push(None);
            lines.push(head(name, group.len()));
            for path in group {
                let file = &self.now.files[path];
                let is_changed = self.saved.get(path) != Some(file);
                let tool = if is_worn { LineTool::new(Icon::EYE, "Take off") } else { LineTool::new(Icon::ADD, "Wear") };
                lines.push(ListLine {
                    sign: Some(LineSign::File(kind_of(path.file().as_ref()).0)),
                    name: short(path.as_str(), GARMENTS).to_owned(),
                    note: if is_changed { format!("{}, changed", file.slot.name()) } else { file.slot.name().to_owned() },
                    tools: vec![tool.on(is_worn)],
                    ..ListLine::default()
                });
                paths.push(Some(path));
            }
        }
        for (path, why) in &self.wrong {
            paths.push(None);
            lines.push(ListLine {
                sign: Some(LineSign::Icon(Icon::WARNING, Ink::Tone(Tone::Warning))),
                name: short(path, GARMENTS).to_owned(),
                note: why.clone(),
                tone: Some(Tone::Warning),
                ..ListLine::default()
            });
        }
        (paths, lines)
    }

    fn changed(&mut self) {
        self.revision += 1;
        self.said = None;
    }

    /// Keeps how it is for a step back. `about` says what the step changes.
    fn step(&mut self, about: Option<(AssetPath, String)>) {
        if about.is_none() || self.about != about {
            self.back.push(self.now.clone());
            if self.back.len() > MOST_STEPS {
                self.back.remove(0);
            }
        }
        self.forth.clear();
        self.about = about;
        self.changed();
    }

    /// Puts a garment on in place of those that can't be worn with it, or takes it off.
    fn toggle(&mut self, garment: &AssetPath) {
        let Some(slot) = self.now.files.get(garment).map(|file| file.slot) else { return };
        self.step(None);
        let was_worn = self.is_worn(garment);
        let files = &self.now.files;
        let stays = |own: &Garment3D| {
            let other = files.get(&own.garment).map(|file| file.slot);
            own.garment != *garment && (was_worn || !other.is_some_and(|other| slot.replaces(other)))
        };
        self.now.worn.retain(stays);
        if !was_worn {
            self.now.worn.push(Garment3D { garment: garment.clone(), ..Garment3D::default() });
        }
    }

    fn change(&mut self, garment: &AssetPath, row: &str, change: impl FnOnce(&mut GarmentFile)) {
        let Some(mut file) = self.now.files.get(garment).cloned() else { return };
        change(Rc::make_mut(&mut file));
        self.step(Some((garment.clone(), row.to_owned())));
        self.now.files.insert(garment.clone(), file);
    }

    /// Something about how it is worn, which no file says.
    fn dye(&mut self, garment: &AssetPath, row: &str, change: impl FnOnce(&mut Garment3D)) {
        self.step(Some((garment.clone(), row.to_owned())));
        if let Some(own) = self.now.worn.iter_mut().find(|own| own.garment == *garment) {
            change(own);
        }
    }

    fn page(&self, garment: &AssetPath, file: &GarmentFile) -> horizon_ui::details::Page {
        let worn = self.now.worn.iter().find(|own| own.garment == *garment);
        let tool = match worn {
            Some(_) => Tool::new(WEAR, "Take Off").with_variant(Variant::Secondary),
            None => Tool::new(WEAR, "Wear").with_variant(Variant::Primary),
        };
        let known = self.saved.get(garment);
        let is_new = |of: fn(&GarmentFile) -> String| known.is_some_and(|known| of(known) != of(file));

        let mut blocks = vec![Block::Tools(vec![tool]), Block::section("Garment")];
        let names = GarmentSlot::NAMES.map(str::to_owned).to_vec();
        let slot = Holds::Choice { names, chosen: GarmentSlot::ALL.iter().position(|slot| *slot == file.slot).unwrap_or(0) };
        let tip = "Only one garment is worn in each slot. full replaces top and legs.";
        blocks.push(Block::Row(PageRow::new(SLOT, "Slot", slot).tipped(tip).changed(is_new(|file| file.slot.name().to_owned()))));
        blocks.push(Block::Row(PageRow::value("Model", file.model.as_str())));
        let bone = Holds::Text { text: file.bone.clone(), hint: "none".to_owned(), is_code: false, is_wrong: false };
        let tip = "The bone that a model without bones follows, for example head";
        blocks.push(Block::Row(PageRow::new(BONE, "Bone", bone).tipped(tip).changed(is_new(|file| file.bone.clone()))));
        let covers = if file.covers.is_empty() { "nothing".to_owned() } else { file.covered().join(", ") };
        let tip = "Parts of the body that aren't drawn while the garment is worn";
        blocks.push(Block::Row(PageRow::value("Covers", covers).tipped(tip).changed(is_new(|file| file.covered().join(", ")))));
        let finds = if self.finds.is_some() { "Comparing the garment with the body" } else { "" };
        let detect = Tool::new(COVERS, "Detect Covers").with_variant(Variant::Secondary).off_because(finds);
        blocks.push(Block::Tools(vec![detect.with_tip("Finds the parts of the body that are completely hidden by the garment")]));

        blocks.push(Block::section("Fabric"));
        let mut names = vec!["From the model".to_owned()];
        names.extend(self.materials.iter().map(|path| short(path, MATERIALS).to_owned()));
        let chosen = self.materials.iter().position(|path| path == file.fabric.as_str()).map_or(0, |at| at + 1);
        let fabric = PageRow::new(FABRIC, "Material", Holds::Choice { names, chosen });
        blocks.push(Block::Row(fabric.changed(is_new(|file| file.fabric.as_str().to_owned()))));
        if let Some(worn) = worn {
            let tint = Holds::Color { color: worn.tint, usual: String::new(), has_opacity: false, offers: vec![], title: "Tint".to_owned() };
            blocks.push(Block::Row(PageRow::new(TINT, "Tint", tint).tipped("Set in Garment3D, not in the file").changed(worn.tint != Color::WHITE)));
            let denier = Holds::Number { value: f64::from(worn.denier), range: [0.0, 100.0], step: 5.0, unit: Unit::NONE, has_slider: true, is_whole: true };
            let tip = "Density of a sheer fabric, set in Garment3D. 0 uses the value of the material.";
            blocks.push(Block::Row(PageRow::new(DENIER, "Denier", denier).tipped(tip).changed(worn.denier > 0.0)));
        }

        blocks.push(Block::noted("Support", "less soft motion"));
        let (mut support, mut before) = (file.support, known.map_or(file.support, |known| known.support));
        for ((name, share), before) in Support3D::NAMES.into_iter().zip(support.shares()).zip(before.shares()) {
            let mut title = name.to_owned();
            title[..1].make_ascii_uppercase();
            blocks.push(Block::Row(PageRow::new(format!("support {name}"), title, percent(*share)).changed(*share != *before)));
        }
        horizon_ui::details::Page {
            blocks,
            is_small: true,
            ..horizon_ui::details::Page::new(garment.as_str(), short(garment.as_str(), GARMENTS), garment.as_str())
        }
    }

    fn wants(&mut self, of: DetailsEvent) {
        let Some(garment) = self.chosen.clone() else { return };
        match of {
            DetailsEvent::Pressed(id) if id == WEAR => self.toggle(&garment),
            DetailsEvent::Pressed(id) if id == COVERS => self.find_covers(&garment),
            DetailsEvent::Chose(id, at) if id == SLOT => {
                if let Some(slot) = GarmentSlot::ALL.get(at).copied() {
                    self.change(&garment, SLOT, |file| file.slot = slot);
                    // It may lie where something else is worn now.
                    let files = &self.now.files;
                    let is_free = |own: &Garment3D| own.garment == garment || files.get(&own.garment).is_none_or(|other| !slot.replaces(other.slot));
                    if self.now.worn.iter().any(|own| own.garment == garment) {
                        self.now.worn.retain(is_free);
                    }
                }
            }
            DetailsEvent::Chose(id, at) if id == FABRIC => {
                let fabric = at.checked_sub(1).and_then(|at| self.materials.get(at)).map_or(AssetPath::default(), |path| AssetPath::new(path));
                self.change(&garment, FABRIC, |file| file.fabric = fabric);
            }
            DetailsEvent::Typed(id, text) if id == BONE => self.change(&garment, BONE, |file| file.bone = text.trim().to_owned()),
            DetailsEvent::Colored(id, color) if id == TINT => self.dye(&garment, TINT, |own| own.tint = as_written(color)),
            // The next color is a step of its own.
            DetailsEvent::Picked(_) | DetailsEvent::Left(_) | DetailsEvent::Entered(_) => self.about = None,
            DetailsEvent::Number(id, value) if id == DENIER => self.dye(&garment, DENIER, |own| own.denier = value as f32),
            DetailsEvent::Number(id, value) => {
                let at = Support3D::NAMES.iter().position(|name| id.strip_prefix("support ") == Some(*name));
                if let Some(at) = at {
                    // 0.15 and not 0.1500034.
                    let share = (value.clamp(0.0, 1.0) * 100.0).round() as f32 / 100.0;
                    self.change(&garment, &id, |file| *file.support.shares()[at] = share);
                }
            }
            _ => {}
        }
    }
}

impl PageModel for Outfit {
    fn build(&self, side: Side, parts: &mut Parts<'_>) {
        match (side, self.chosen.as_ref().and_then(|path| Some((path, self.now.files.get(path)?)))) {
            (Side::Left, _) => {
                if let Some((wearer, there)) = self.wearer.as_ref().filter(|_| self.is_selected) {
                    let is_there = *there == self.now.worn;
                    let apply = Tool::new(APPLY, format!("Apply to {}", wearer.name)).with_tip("Writes the Garment3D components of the entity");
                    let apply = apply.with_variant(if is_there { Variant::Secondary } else { Variant::Primary });
                    parts.buttons(SCENE, vec![apply.off_because(if is_there { "The entity already wears this outfit" } else { "" })]);
                } else {
                    parts.words(SCENE, "Select an entity with this model in the scene to apply the outfit to it.", Tone::Neutral);
                }
                let (paths, lines) = self.lines();
                let chosen = self.chosen.as_ref().and_then(|chosen| paths.iter().position(|path| *path == Some(chosen)));
                let lines: Rc<dyn LineSource> = Rc::new(lines);
                parts.list(LIST, Rows::new(lines).chosen(chosen));
            }
            (Side::Right, Some((garment, file))) => parts.details(PAGE, self.page(garment, file)),
            (Side::Right, None) if self.now.files.is_empty() => {
                parts.words(HELP, "No garments in the project. A garment is a model with a .garment.hor file.", Tone::Neutral);
            }
            (Side::Right, None) => parts.words(HELP, "Select a garment to edit it.", Tone::Neutral),
        }
    }

    fn tip(&self, list: &'static str, line: usize) -> Option<String> {
        let garment = self.lines().0.get(line).copied().flatten().filter(|_| list == LIST)?.clone();
        let twice = if self.is_worn(&garment) { "take it off" } else { "wear it" };
        Some(format!("{}\nClick to edit, double-click to {twice}", garment.as_str()))
    }

    fn heard(&mut self, _: Side, _: &'static str, said: Said) {
        let at = |line: usize| self.lines().0.get(line).copied().flatten().cloned();
        match said {
            Said::Chose(line) => {
                if let Some(garment) = line.and_then(at) {
                    self.chosen = Some(garment);
                    self.changed();
                }
            }
            Said::Took(line, taken) => {
                let Some(garment) = at(line) else { return };
                self.chosen = Some(garment.clone());
                self.changed();
                if matches!(taken, Taken::Twice | Taken::Entered) {
                    self.toggle(&garment);
                }
            }
            Said::Tool(line, _) => {
                if let Some(garment) = at(line) {
                    self.toggle(&garment);
                }
            }
            Said::Details(of) => self.wants(of),
            Said::Pressed(id) if id == APPLY => self.applies = true,
            _ => {}
        }
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn learn(&mut self, names: &Index) {
        if self.looks.as_ref().is_some_and(|known| known.is(&names.looks)) {
            return;
        }
        let texts = names.looks.texts();
        self.materials = texts.keys().filter(|path| path.ends_with(MATERIALS)).cloned().collect();
        let mut files = BTreeMap::new();
        self.wrong.clear();
        for (path, text) in texts.iter().filter(|(path, _)| path.ends_with(GARMENTS)) {
            match GarmentFile::read(text) {
                Ok(file) => drop(files.insert(AssetPath::new(path), Rc::new(file))),
                Err(why) => self.wrong.push((path.clone(), why)),
            }
        }
        self.looks = Some(names.looks.clone());
        self.revision += 1;
        if files == self.saved {
            return;
        }
        // What was changed here and isn't saved stays, and is still known by what the file had before. If that is something else now, it
        // is asked about with the next try to save.
        let mut now = files.clone();
        for (path, file) in &self.now.files {
            if let Some(before) = self.saved.get(path).filter(|before| *before != file && files.get(path) != Some(file)) {
                now.insert(path.clone(), file.clone());
                files.insert(path.clone(), before.clone());
            }
        }
        (self.now.files, self.saved) = (now, files);
        // The steps before know the old files.
        (self.back, self.forth, self.about) = (vec![], vec![], None);
    }

    fn stands_for(&mut self, wearer: Option<&Wearer>) {
        if std::mem::replace(&mut self.is_selected, wearer.is_some()) != wearer.is_some() {
            self.revision += 1;
        }
        let Some(new) = wearer.filter(|new| self.wearer.as_ref().is_none_or(|(known, _)| known != *new)) else { return };
        let worn = new.worn();
        let before = self.wearer.replace((new.clone(), worn.clone()));
        self.revision += 1;
        // What is tried on stays, as long as it is still about the same entity.
        let is_other = before.as_ref().is_none_or(|(known, _)| known.name != new.name);
        let is_as_there = before.as_ref().map_or(self.now.worn.is_empty(), |(_, worn)| *worn == self.now.worn);
        if (is_other || is_as_there) && worn != self.now.worn {
            if !is_as_there {
                self.step(None);
            }
            self.now.worn = worn;
        }
    }

    fn take_swap(&mut self) -> Option<Swap> {
        if !std::mem::take(&mut self.applies) {
            return None;
        }
        let (wearer, there) = self.wearer.as_ref().filter(|_| self.is_selected)?;
        let slot = |own: &Garment3D| self.now.files.get(&own.garment).map_or("garment", |file| file.slot.name());
        let swap = wearer.dress(self.now.worn.iter().map(|own| (own, slot(own))));
        (*there != self.now.worn).then_some(swap)
    }

    fn show(&mut self, world: &mut World, figure: EntityId, is_in_front: bool) {
        if is_in_front {
            if let Some(looks) = &self.looks {
                looks.provide(world);
            }
            // As they are here, which no file says yet.
            Garments3D::new(self.now.files.iter().map(|(path, file)| (path.clone(), (**file).clone()))).provide(world);
        }
        self.parts.retain(|part| world.component::<Garment3D>(*part).is_some());
        let worn = if is_in_front { &self.now.worn[..] } else { &[] };
        for (at, own) in worn.iter().enumerate() {
            match self.parts.get(at) {
                Some(part) => {
                    world.set_enabled(*part, true);
                    if let Some(there) = world.component_mut::<Garment3D>(*part) {
                        *there = own.clone();
                    }
                }
                None => self.parts.extend(world.add(figure, own.clone())),
            }
        }
        for part in self.parts.iter().skip(worn.len()) {
            world.set_enabled(*part, false);
        }
    }

    fn poll(&mut self) -> bool {
        let Some((garment, answer)) = self.finds.take() else { return false };
        match answer.try_recv() {
            Err(TryRecvError::Empty) => self.finds = Some((garment, answer)),
            Ok(found) => self.take_covers(&garment, found),
            Err(TryRecvError::Disconnected) => self.take_covers(&garment, Err("the comparison stopped unexpectedly".into())),
        }
        self.finds.is_some()
    }

    fn status(&self) -> (String, bool) {
        if let Some(said) = &self.said {
            return said.clone();
        }
        let count = counted(self.now.files.len(), "garment");
        (format!("{count}, {} worn. Double-click a garment to wear it or to take it off.", self.now.worn.len()), false)
    }

    fn title(&self) -> String {
        self.chosen.as_ref().map(|path| path.as_str().rsplit('/').next().unwrap_or_default().to_owned()).unwrap_or_default()
    }

    fn unsaved(&self) -> Vec<PathBuf> {
        self.changes().map(|path| self.root.join(path.as_str())).collect()
    }

    fn steps(&self) -> [bool; 2] {
        [!self.back.is_empty(), !self.forth.is_empty()]
    }

    fn history(&mut self, redo: bool) {
        let (from, to) = if redo { (&mut self.forth, &mut self.back) } else { (&mut self.back, &mut self.forth) };
        let Some(state) = from.pop() else { return };
        to.push(std::mem::replace(&mut self.now, state));
        self.about = None;
        self.changed();
        self.said = Some((if redo { "Redo" } else { "Undo" }.to_owned(), false));
    }

    fn save(&mut self) -> Result<(), String> {
        let changes: Vec<_> = self.changes().cloned().collect();
        let (clash, changes): (Vec<_>, Vec<_>) = changes.into_iter().partition(|path| self.on_disk(path).as_ref() != self.saved.get(path).map(|file| &**file));
        for path in &changes {
            self.write(path)?;
        }
        if !changes.is_empty() {
            self.changed();
            self.about = None;
            self.said = Some((format!("Saved {}", counted(changes.len(), "garment")), false));
        }
        self.asks = clash;
        Ok(())
    }

    fn asks(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.asks).iter().map(|path| self.root.join(path.as_str())).collect()
    }

    fn keep_mine(&mut self, file: &Path) -> Result<(), String> {
        let path = self.garment_in(file)?;
        self.write(&path)?;
        self.changed();
        Ok(())
    }

    fn take_other(&mut self, file: &Path) -> Result<(), String> {
        let path = self.garment_in(file)?;
        let text = std::fs::read_to_string(file).map_err(|why| format!("Can't read {}: {why}", path.as_str()))?;
        let other = Rc::new(GarmentFile::read(&text).map_err(|why| format!("{}: {why}", path.as_str()))?);
        self.step(None);
        self.now.files.insert(path.clone(), other.clone());
        self.saved.insert(path, other);
        Ok(())
    }

    fn save_as(&mut self, file: &Path, target: &Path) -> Result<(), String> {
        let path = self.garment_in(file)?;
        let text = self.now.files[&path].write()?;
        crate::editor::write_note(target, text.as_bytes()).map_err(|why| format!("Can't write {}: {}", target.display(), std::io::Error::from(why)))?;
        self.take_other(file)
    }
}

#[cfg(test)]
mod tests {
    use super::super::wearer::Written3D;
    use super::*;

    fn outfit(slots: &[(&str, &str)]) -> Outfit {
        let mut own = Outfit::default();
        for (name, slot) in slots {
            let text = format!("let garment = {{ slot: \"{slot}\", model: \"clothes/{name}.glb\" }};");
            own.now.files.insert(path(name), Rc::new(GarmentFile::read(&text).unwrap()));
        }
        own.saved = own.now.files.clone();
        own
    }

    fn path(name: &str) -> AssetPath {
        AssetPath::new(&format!("clothes/{name}.garment.hor"))
    }

    fn worn(own: &Outfit) -> Vec<&str> {
        own.now.worn.iter().map(|own| short(own.garment.as_str(), GARMENTS)).collect()
    }

    #[test]
    fn what_a_garment_covers_is_a_step_of_its_own_and_only_if_it_is_new() {
        let mut own = outfit(&[("shirt", "top")]);
        let zones = |name| BodyZones::named(name).unwrap();
        for _ in 0..2 {
            own.take_covers(&path("shirt"), Ok(zones("belly") | zones("arms")));
            assert_eq!(own.status(), ("shirt covers: arms, belly".to_owned(), false));
        }
        assert_eq!(own.back.len(), 1);
        own.take_covers(&path("shirt"), Err("no bones".into()));
        assert!(own.status().1 && own.is_changed());
        own.history(false);
        assert!(!own.is_changed());
    }

    #[test]
    fn a_garment_replaces_what_lies_in_its_slot_and_a_step_back_puts_that_on_again() {
        let mut own = outfit(&[("shirt", "top"), ("jeans", "legs"), ("dress", "full"), ("coat", "outer")]);
        for name in ["shirt", "jeans", "coat", "dress"] {
            own.toggle(&path(name));
        }
        assert_eq!(worn(&own), ["coat", "dress"]);
        own.history(false);
        assert_eq!(worn(&own), ["shirt", "jeans", "coat"]);
        own.history(true);
        own.toggle(&path("coat"));
        assert_eq!((worn(&own), own.steps()), (vec!["dress"], [true, false]));
        assert!(!own.is_changed(), "what is tried on is in no file");
    }

    #[test]
    fn it_begins_with_what_the_entity_wears_and_keeps_what_is_tried_on() {
        let mut own = outfit(&[("shirt", "top"), ("coat", "outer")]);
        let ada = |garments: &[&str]| {
            let fields = |name: &str| vec![("garment".to_owned(), format!("\"clothes/{name}.garment.hor\""))];
            let parts = garments.iter().map(|name| Written3D { kind: "Garment3D".into(), name: (*name).to_owned(), fields: fields(name) });
            Wearer { name: "Ada".into(), parts: parts.collect() }
        };
        own.stands_for(Some(&ada(&["shirt"])));
        assert_eq!(worn(&own), ["shirt"]);
        own.toggle(&path("coat"));
        assert_eq!(own.take_swap(), None, "nobody wants it yet");
        own.heard(Side::Left, SCENE, Said::Pressed(APPLY.into()));
        let swap = own.take_swap().unwrap();
        assert!(swap.gone.is_empty() && swap.parts.len() == 1 && swap.parts[0].starts_with("Garment3D outer {"), "{swap:?}");
        own.stands_for(None);
        own.stands_for(Some(&ada(&["shirt"])));
        assert_eq!(worn(&own), ["shirt", "coat"], "it is still tried on");
        own.stands_for(Some(&ada(&["shirt", "coat"])));
        assert_eq!(worn(&own), ["shirt", "coat"]);
        own.stands_for(Some(&ada(&[])));
        assert!(worn(&own).is_empty(), "undo in the scene is seen here");
    }

    #[test]
    fn a_slider_that_is_dragged_is_one_step() {
        let mut own = outfit(&[("shirt", "top")]);
        own.chosen = Some(path("shirt"));
        for value in [0.1, 0.2, 0.3] {
            own.wants(DetailsEvent::Number("support chest".into(), value));
        }
        assert_eq!(own.now.files[&path("shirt")].support.chest, 0.3);
        own.wants(DetailsEvent::Number("support arms".into(), 0.5));
        assert!(own.is_changed() && own.back.len() == 2);
        own.history(false);
        own.history(false);
        assert!(!own.is_changed() && own.steps() == [false, true]);
    }

    #[test]
    fn a_file_that_another_program_changed_is_asked_about() {
        let root = std::env::temp_dir().join(format!("hex-garment-clash-{}", std::process::id()));
        std::fs::create_dir_all(root.join("clothes")).unwrap();
        let mut own = outfit(&[("shirt", "top"), ("coat", "outer")]);
        own.root = root.clone();
        let [shirt, coat] = ["shirt", "coat"].map(|name| root.join(path(name).as_str()));
        for (name, file) in [("shirt", &shirt), ("coat", &coat)] {
            std::fs::write(file, own.now.files[&path(name)].write().unwrap()).unwrap();
        }
        for name in ["shirt", "coat"] {
            own.change(&path(name), "support arms", |file| file.support.arms = 0.5);
        }
        assert_eq!(own.unsaved().len(), 2);
        let theirs = "let garment = { slot: \"top\", model: \"clothes/other.glb\" };";
        std::fs::write(&shirt, theirs).unwrap();
        own.save().unwrap();
        assert_eq!((own.asks(), own.asks()), (vec![shirt.clone()], vec![]));
        assert_eq!(own.unsaved(), [shirt.clone()], "the other one is written");
        assert_eq!(std::fs::read_to_string(&shirt).unwrap(), theirs);
        own.take_other(&shirt).unwrap();
        assert!(!own.is_changed() && own.now.files[&path("shirt")].model.as_str() == "clothes/other.glb");
        own.history(false);
        assert_eq!(own.unsaved(), [shirt.clone()], "a step back brings it again");
        own.keep_mine(&shirt).unwrap();
        assert!(!own.is_changed() && std::fs::read_to_string(&shirt).unwrap().contains("arms: 0.5"));
        _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_list_has_what_is_worn_first() {
        let mut own = outfit(&[("shirt", "top"), ("coat", "outer"), ("hat", "hat")]);
        own.toggle(&path("coat"));
        let names: Vec<_> = own.lines().1.into_iter().map(|line| line.name).collect();
        assert_eq!(names, ["Worn", "coat", "Garments", "hat", "shirt"]);
        own.heard(Side::Left, LIST, Said::Took(4, Taken::Twice));
        assert_eq!((worn(&own), own.title()), (vec!["coat", "shirt"], "shirt.garment.hor".to_owned()));
    }
}
