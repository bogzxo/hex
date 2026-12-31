//! The page Outfit of the Character Editor: the garments of the project, which of them the model wears, and what the file of one says.
//! What is worn here is only tried on. The files are written with Save.

mod details;
mod installed;
mod presets;
mod shelf;

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use horizon::assets3d::{AssetPath, CookService, CoverProgress, CoverRequest};
use horizon::components3d::{Garment3D, GarmentCoverage, GarmentFile, GarmentSlot, Garments3D, Material3D, Materials3D, OutfitFile};
use horizon::scene::{ComponentId, EntityId, World};
use horizon_core::Color;
use horizon_input::{Key, Modifiers};
use horizon_ui::controls::Tool;
use horizon_ui::lists::{CardSource, CarriedCard, Landing, LineSign, LineSource, LineTool, ListLine, Taken};
use horizon_ui::look::files::kind_of;
use horizon_ui::look::parts::Variant;
use horizon_ui::look::Icon;
use horizon_ui::menus::MenuEntries;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Cards, Field, Parts, Rows, Said};

use super::super::file_editor::{ProjectSave, ProjectTask, TextSaveResult, TextSaves, TextWrite, TextWritten, project_file};
use super::super::material3d::file::{ENDING as MATERIALS, Texts, name_of};
use super::super::material3d::shots::{Shots, Shown};
use super::super::material3d::{Bench, Done, PreviewOn, User};
use super::super::project_names::{Index, Looks, MaterialScenes};
use super::super::thumbs::kept;
use super::page::{PageModel, Side};
use super::{Swap, Wearer};
use crate::words::counted;
pub(super) use presets::WardrobeDialog;
use shelf::Shelf;

/// The parts of the panels.
const WORN: &str = "worn";
const LIST: &str = "layers";
const HELP: &str = "help";
const SCENE: &str = "scene";
const APPLIES: &str = "applies";
const APPLY: &str = "apply";
const SEARCH: &str = "search";
const SLOTS: &str = "slots";
const CARDS: &str = "cards";
const WRONG: [&str; 3] = ["wrong 1", "wrong 2", "wrong 3"];
const PAGE: &str = "garment";
/// What the chip for all slots is called.
const ALL: &str = "All";

pub(super) const GARMENTS: &str = ".garment.hor";
/// Steps back that are kept.
const MOST_STEPS: usize = 200;

/// What a step changes.
#[derive(Clone, Default, PartialEq)]
struct State {
    files: BTreeMap<AssetPath, Rc<GarmentFile>>,
    worn: Vec<Garment3D>,
    materials: Texts,
}

#[derive(PartialEq, Eq)]
struct CoverModels {
    path: AssetPath,
    garment: AssetPath,
    under: Vec<AssetPath>,
    opaque_fabric: bool,
}

struct CoverCheck {
    focus: Option<AssetPath>,
    body: AssetPath,
    models: Vec<CoverModels>,
    progress: Arc<CoverProgress>,
    total: usize,
    reported: usize,
    answer: Receiver<Result<Vec<Result<GarmentCoverage, String>>, String>>,
}

impl Drop for CoverCheck {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[derive(Default)]
pub(super) struct Outfit {
    root: PathBuf,
    /// What reads the models, and the one that wears the garments.
    body: Option<(Arc<Mutex<CookService>>, AssetPath)>,
    /// The garment that is compared with the body on a thread.
    finds: Option<CoverCheck>,
    show_cover_warning: bool,
    looks: Option<Looks>,
    scenes: MaterialScenes,
    /// What edits the materials, and the garment that it was opened from while it is in front.
    bench: Bench,
    edits: Option<AssetPath>,
    open_source: Option<PathBuf>,
    /// The garments that can't be read, each with what is wrong.
    wrong: Vec<(String, String)>,
    now: State,
    /// As the files are on the disk.
    saved: BTreeMap<AssetPath, Rc<GarmentFile>>,
    saved_texts: Texts,
    back: Vec<State>,
    forth: Vec<State>,
    /// What the last step was about. The next one about the same is one with it, as a slider that is dragged.
    about: Option<(AssetPath, String)>,
    chosen: Option<AssetPath>,
    asks: Vec<AssetPath>,
    conflicts: BTreeMap<AssetPath, Option<Vec<u8>>>,
    writes: TextSaves,
    outfits: BTreeMap<AssetPath, Result<OutfitFile, String>>,
    wardrobe_dialog: Option<WardrobeDialog>,
    wardrobe_task: ProjectTask<Result<presets::WardrobeWritten, String>>,
    import: Option<presets::ImportDraft>,
    installed: installed::Installed,
    /// The entity of the scene, and what it wears there. The last one stays known while another one is selected.
    wearer: Option<(Wearer, Vec<Garment3D>)>,
    is_selected: bool,
    applies: bool,
    said: Option<(String, bool)>,
    revision: u64,
    /// The components of the figure, one for each garment that was ever worn at once.
    parts: Vec<ComponentId>,
    /// The garments that the first of them show, and the one under the pointer.
    shown: Vec<AssetPath>,
    over: Option<AssetPath>,
    shots: Option<Rc<Shots>>,
    /// Prepared card names and their order, reused when thumbnails arrive.
    shelf_stands: RefCell<Option<Rc<[shelf::Stand]>>>,
    /// What the cards are narrowed down to.
    search: String,
    slot: Option<GarmentSlot>,
    /// Worn, and not shown here.
    hidden: BTreeSet<AssetPath>,
    /// The groups of the right panel that were opened or closed.
    turned: BTreeSet<String>,
    /// The files as they are saved, and what the entity wears, in place of the changes.
    shows_saved: bool,
    /// The garment whose card is dragged.
    lifts: Option<AssetPath>,
    /// The garment whose menu is open.
    menu_of: RefCell<Option<AssetPath>>,
}

/// `leather_jacket` for `clothes/leather_jacket.garment.hor`.
fn short<'a>(path: &'a str, end: &str) -> &'a str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(end).unwrap_or(name)
}

/// `Leather Jacket` for `clothes/leather_jacket.garment.hor`.
pub(super) fn spoken(garment: &AssetPath) -> String {
    let words = short(garment.as_str(), GARMENTS).split(['_', '-', ' ']).filter(|word| !word.is_empty());
    let words = words.map(|word| word.chars().take(1).flat_map(char::to_uppercase).chain(word.chars().skip(1)).collect::<String>());
    words.collect::<Vec<_>>().join(" ")
}

/// The entries of the menu of a garment.
const MENU_WEAR: u32 = 0;
const MENU_HIDE: u32 = 1;
const MENU_COVERS: u32 = 2;
const MENU_RESET: u32 = 3;

type WornFile<'a> = (&'a AssetPath, &'a GarmentFile);

impl Outfit {
    pub fn new(root: PathBuf, cooks: Arc<Mutex<CookService>>, body: AssetPath) -> Self {
        let shots = Rc::new(Shots::new(root.clone(), kept()));
        let bench = Bench::new(root.clone(), shots.clone());
        Self { root, body: Some((cooks, body)), shots: Some(shots), bench, installed: installed::Installed::of_this_program(), ..Self::default() }
    }

    fn worn_files(&self) -> impl Iterator<Item = WornFile<'_>> {
        self.now.worn.iter().filter_map(move |worn| {
            self.now.files.get(&worn.garment).map(|file| (&worn.garment, &**file))
        })
    }

    fn same_layer_pairs(&self) -> impl Iterator<Item = (WornFile<'_>, WornFile<'_>)> {
        self.worn_files().enumerate().flat_map(move |(at, first)| {
            self.worn_files().skip(at + 1).filter(move |(_, other)| other.layer() == first.1.layer())
                .map(move |second| (first, second))
        })
    }

    fn layer_warning(&self) -> Option<(&AssetPath, &AssetPath)> {
        self.same_layer_pairs().find_map(|((first, file), (second, other))| {
            let (first_zones, second_zones) = file.covers.zip(other.covers)?;
            // Detect Covers records only whole zones with clearance from the hem. Touching seams alone share no such zone.
            (first_zones.0 & second_zones.0 != 0).then_some((first, second))
        })
    }

    fn cover_models(&self, focus: Option<&AssetPath>) -> Vec<CoverModels> {
        let worn: Vec<_> = self.worn_files().collect();
        let extra = focus.filter(|focus| worn.iter().all(|(path, _)| *path != *focus))
            .and_then(|path| self.now.files.get(path).map(|file| (path, &**file)));
        worn.iter().copied().chain(extra).map(|(path, file)| CoverModels {
            path: path.clone(),
            garment: file.model.clone(),
            under: worn.iter().filter(|(_, under)| under.is_under(file)).map(|(_, under)| under.model.clone()).collect(),
            opaque_fabric: self.fabric(file).is_none_or(|fabric| fabric.can_hide_underlayers()),
        }).collect()
    }

    fn unmeasured_pairs(&self) -> usize {
        let same_layer = self.same_layer_pairs().filter(|((_, first), (_, second))| first.covers.is_none() || second.covers.is_none()).count();
        let lower = self.cover_models(None).into_iter().map(|models| {
            let file = &self.now.files[&models.path];
            models.under.iter().filter(|under| !file.covers_garments.contains_key(*under)).count()
        }).sum::<usize>();
        same_layer + lower
    }

    /// Starts to find out what a garment covers. [`poll`](PageModel::poll) takes the answer.
    fn find_covers(&mut self, focus: Option<&AssetPath>) {
        let (Some((cooks, body)), None) = (&self.body, &self.finds) else { return };
        let body = body.clone();
        let models = self.cover_models(focus);
        if models.is_empty() {
            return;
        }
        let total = models.iter().map(|one| 1 + one.under.len()).sum();
        let requests = models.iter().map(|one| CoverRequest {
            garment: one.garment.clone(), under: one.under.clone(), opaque_fabric: one.opaque_fabric,
        }).collect();
        let progress = Arc::new(CoverProgress::default());
        let work = cooks.lock().unwrap_or_else(PoisonError::into_inner).outfit_coverage(&body, requests, progress.clone());
        let (send, receive) = channel();
        self.changed();
        match std::thread::Builder::new().name("covers".into()).spawn(move || drop(send.send(work()))) {
            Ok(_) => self.finds = Some(CoverCheck { focus: focus.cloned(), body, models, progress, total, reported: 0, answer: receive }),
            Err(error) => self.said = Some((format!("Can't start a thread: {error}"), true)),
        }
    }

    fn cancel_covers(&mut self) {
        if self.finds.take().is_some() {
            self.changed();
            self.said = Some(("Coverage detection canceled".into(), false));
        }
    }

    fn take_covers(&mut self, models: &[CoverModels], found: Vec<Result<GarmentCoverage, String>>, focus: Option<&AssetPath>) {
        self.changed();
        let mut updates = Vec::new();
        let mut problem = None;
        let mut selected = None;
        for (one, found) in models.iter().zip(found) {
            let name = short(one.path.as_str(), GARMENTS);
            match found {
                Ok(found) => {
                    let Some(before) = self.now.files.get(&one.path) else { continue };
                    let mut now = (**before).clone();
                    now.set_covers(found.skin);
                    now.covers_garments.extend(found.garments);
                    if focus == Some(&one.path) {
                        let words = now.covered().join(", ");
                        selected = Some(if words.is_empty() {
                            format!("{name} covers no part of the body completely")
                        } else {
                            format!("{name} covers: {words}")
                        });
                    }
                    if now != **before {
                        updates.push((one.path.clone(), Rc::new(now)));
                    }
                }
                Err(why) => {
                    problem.get_or_insert_with(|| format!("Can't detect what {name} covers: {why}"));
                }
            }
        }
        if !updates.is_empty() {
            self.step(None);
            self.now.files.extend(updates);
        }
        self.said = Some(match problem {
            Some(why) => (why, true),
            None => (selected.unwrap_or_else(|| "Measured outfit coverage".into()), false),
        });
    }

    /// The garments that are changed here and not in their files.
    fn changes(&self) -> impl Iterator<Item = &AssetPath> {
        self.now.files.iter().filter(|(path, file)| self.saved.get(*path) != Some(*file)).map(|(path, _)| path)
    }

    fn garment_text(&self, garment: &AssetPath) -> Result<String, String> {
        let file = &self.now.files[garment];
        match self.saved_texts.get(garment) {
            Some(text) => file.write_edits(text),
            None => file.write(),
        }
    }

    fn garment_plan(&self, garment: &AssetPath, confirmed: bool) -> Result<TextWrite, String> {
        Ok(TextWrite {
            path: PathBuf::from(garment.as_str()),
            text: self.garment_text(garment)?,
            original: self.saved_texts.get(garment).map(|text| text.as_bytes().to_vec()),
            confirmed: self.conflicts.get(garment).filter(|_| confirmed).cloned(),
        })
    }

    fn finish_write(&mut self, saved: TextWritten) -> Result<Option<PathBuf>, String> {
        if saved.path.to_string_lossy().ends_with(MATERIALS) {
            return self.bench.finish_write(saved);
        }
        let TextWritten { path, text, result } = saved;
        let garment = AssetPath::new(&path.to_string_lossy());
        if let ProjectSave::Changed(disk) = result? {
            self.conflicts.insert(garment.clone(), disk);
            if !self.asks.contains(&garment) {
                self.asks.push(garment);
            }
            return Ok(None);
        }
        let file = GarmentFile::read(&text).map_err(|why| format!("Can't read saved garment {}: {why}", garment.as_str()))?;
        self.conflicts.remove(&garment);
        self.asks.retain(|path| path != &garment);
        self.saved.insert(garment.clone(), Rc::new(file));
        self.saved_texts.insert(garment, text.into());
        Ok(Some(self.root.join(path)))
    }

    fn copy_text(&self, file: &Path) -> Result<String, String> {
        match self.bench.material_in(&self.now.materials, file) {
            Some(material) => Ok(self.now.materials[&material].to_string()),
            None => self.garment_text(&self.garment_in(file)?),
        }
    }

    fn garment_in(&self, file: &Path) -> Result<AssetPath, String> {
        self.now.files.keys().find(|path| self.root.join(path.as_str()) == file).cloned().ok_or_else(|| format!("{} is no garment of the project", file.display()))
    }

    fn is_worn(&self, garment: &AssetPath) -> bool {
        self.now.worn.iter().any(|own| own.garment == *garment)
    }

    /// What is worn, from the outside to the inside.
    fn layers(&self) -> Vec<&AssetPath> {
        let mut worn: Vec<_> = self.now.worn.iter().map(|own| &own.garment).collect();
        worn.sort_by(|a, b| (Reverse(self.now.files.get(*a).map(|file| file.layer())), *a).cmp(&(Reverse(self.now.files.get(*b).map(|file| file.layer())), *b)));
        worn
    }

    /// The material file that a garment has.
    fn fabric(&self, file: &GarmentFile) -> Option<&Arc<Material3D>> {
        self.bench.materials(false).get(&file.fabric)
    }

    /// `outer · leather`
    fn says(&self, file: &GarmentFile) -> String {
        let fabric = short(file.fabric.as_str(), MATERIALS);
        if fabric.is_empty() { file.slot.name().to_owned() } else { format!("{} \u{b7} {}", file.slot.name(), fabric.replace('_', " ")) }
    }

    fn shot(&self, garment: &AssetPath, file: &GarmentFile) -> Shown {
        self.shots.as_ref().map_or_else(Shown::default, |shots| shots.garment(garment, file, self.bench.materials(false)))
    }

    fn lines(&self) -> Vec<ListLine> {
        let layers = self.layers().into_iter();
        let line = |path: &AssetPath| {
            let file = self.now.files.get(path);
            let is_hidden = self.hidden.contains(path);
            let eye = if is_hidden { LineTool::new(Icon::EYE_OFF, "Show in the viewport") } else { LineTool::new(Icon::EYE, "Hide in the viewport") };
            let shown = file.map(|file| self.shot(path, file)).unwrap_or_default();
            let tint = self.now.worn.iter().find(|own| own.garment == *path).map_or(Color::WHITE, |own| own.tint);
            let color = file.and_then(|file| self.fabric(file)).map(|fabric| fabric.base_color);
            let color = color.map(|color| Color { r: color.x * tint.r, g: color.y * tint.g, b: color.z * tint.b, a: 1.0 });
            ListLine {
                sign: Some(LineSign::File(kind_of(path.file().as_ref()).0)),
                picture: shown.shot.map(|shot| shot.over(f32::MAX).clone()),
                is_pictured: true,
                name: spoken(path),
                second: Some(file.map_or_else(|| "garment file not found".to_owned(), |file| self.says(file))),
                swatch: color.map(|color| (color, "Color of the fabric")),
                tools: vec![LineTool::new(Icon::CLOSE, "Take off"), LineTool { is_kept: true, ..eye.on(is_hidden) }],
                is_quiet: is_hidden,
                ..ListLine::default()
            }
        };
        layers.map(line).collect()
    }

    /// The slots that have garments in the project and nothing on, in words.
    fn empty_slots(&self) -> String {
        let slot_of = |own: &Garment3D| self.now.files.get(&own.garment).map(|file| file.slot);
        let is_free = |slot: &GarmentSlot| {
            let has_some = self.now.files.values().any(|file| file.slot == *slot);
            has_some && !self.now.worn.iter().filter_map(slot_of).any(|worn| slot.replaces(worn))
        };
        GarmentSlot::ALL.into_iter().filter(is_free).map(GarmentSlot::name).collect::<Vec<_>>().join(", ")
    }

    /// The garment of a line or a card.
    fn at(&self, list: &str, line: usize) -> Option<AssetPath> {
        match list {
            LIST => self.layers().get(line).map(|path| (*path).clone()),
            CARDS => self.shelf().garment(line).cloned(),
            _ => None,
        }
    }

    fn changed(&mut self) {
        self.shelf_stands.get_mut().take();
        self.revision += 1;
        self.said = None;
    }

    /// Keeps how it is for a step back. `about` says what the step changes.
    fn step(&mut self, about: Option<(AssetPath, String)>) {
        self.keep(self.now.clone(), about);
    }

    fn keep(&mut self, before: State, about: Option<(AssetPath, String)>) {
        if about.is_none() || self.about != about {
            self.back.push(before);
            if self.back.len() > MOST_STEPS {
                self.back.remove(0);
            }
        }
        self.forth.clear();
        self.about = about;
        self.changed();
    }

    /// Puts a garment on in place of those that can't be worn with it, or takes it off. Garments that a module brought as a set go together.
    fn toggle(&mut self, garment: &AssetPath) {
        if !self.now.files.contains_key(garment) {
            return;
        }
        let set = self.set_with(garment);
        if self.is_worn(garment) {
            self.step(None);
            self.now.worn.retain(|own| !set.contains(&own.garment));
            self.hidden.retain(|path| !set.contains(path));
        } else {
            self.wear_together(&set);
        }
    }

    fn put_on(&mut self, garment: &AssetPath) {
        self.hidden.remove(garment);
        self.now.worn.push(Garment3D { garment: garment.clone(), ..Garment3D::default() });
    }

    fn change(&mut self, garment: &AssetPath, row: &str, change: impl FnOnce(&mut GarmentFile)) {
        let Some(mut file) = self.now.files.get(garment).cloned() else { return };
        change(Rc::make_mut(&mut file));
        self.step(Some((garment.clone(), row.to_owned())));
        if matches!(row, details::SLOT | details::LAYER) && self.is_worn(garment) {
            let files = &self.now.files;
            self.now.worn.retain(|own| own.garment == *garment || files.get(&own.garment).is_none_or(|other| !file.replaces(other)));
        }
        self.now.files.insert(garment.clone(), file);
    }

    /// Something about how it is worn, which no file says.
    fn dye(&mut self, garment: &AssetPath, row: &str, change: impl FnOnce(&mut Garment3D)) {
        self.step(Some((garment.clone(), row.to_owned())));
        if let Some(own) = self.now.worn.iter_mut().find(|own| own.garment == *garment) {
            change(own);
        }
    }
}

impl Outfit {
    /// Leaves a garment out of the viewport, or shows it again. It stays worn.
    fn hide(&mut self, garment: &AssetPath) {
        if !self.hidden.remove(garment) {
            self.hidden.insert(garment.clone());
        }
        self.changed();
    }

    fn build_worn(&self, parts: &mut Parts<'_>) {
        parts.head(WORN, "Worn", vec![Tool::words("outer to inner")]);
        let chosen = self.chosen.as_ref().and_then(|chosen| self.layers().iter().position(|path| *path == chosen));
        let lines: Rc<dyn LineSource> = Rc::new(self.lines());
        parts.list(LIST, Rows::new(lines).chosen(chosen).empty("Nothing worn. Double-click a garment or drag it onto the figure."));
        if let Some((first, second)) = self.layer_warning() {
            let message = format!("{} and {} are on the same layer, so one can show through the other. Change Layer in one of them.", spoken(first), spoken(second));
            parts.words("same layer", message, Tone::Warning);
        }
        let empty = self.empty_slots();
        if !empty.is_empty() && !self.now.worn.is_empty() {
            parts.words(HELP, format!("Empty slots: {empty}"), Tone::Neutral);
        }
        parts.rule("rule");
        self.build_outfits(parts);
        parts.rule("scene rule");
        let Some((wearer, there)) = self.wearer.as_ref().filter(|_| self.is_selected) else {
            return parts.words(APPLIES, "To dress an entity in this outfit, select one with this model in the scene.", Tone::Neutral);
        };
        let name = &wearer.name;
        let (says, why) = if *there == self.now.worn {
            (format!("{name} wears this outfit in the scene."), format!("{name} already wears this outfit"))
        } else {
            (format!("{name} wears something else in the scene. Apply replaces it with this outfit."), String::new())
        };
        parts.words(APPLIES, says, Tone::Neutral);
        let apply = Tool::new(APPLY, format!("Apply to {name}")).with_variant(Variant::Primary);
        parts.actions(SCENE, vec![apply.with_tip(format!("Writes the garments into the entity {name}. Ctrl+Z in the scene takes it back.")).off_because(why)]);
    }

    fn build_shelf(&self, parts: &mut Parts<'_>) {
        parts.field(SEARCH, Field { is_search: true, hint: "Search by name, slot or fabric", ..Field::new(&self.search) });
        self.build_import(parts);
        self.build_installed(parts);
        let chip = |id: &str, name: &str, is_chosen: bool| Tool::new(id, name).chosen(is_chosen);
        let mut chips = vec![chip(ALL, ALL, self.slot.is_none())];
        for slot in GarmentSlot::ALL {
            if self.now.files.values().chain(self.installed.offered.values()).any(|file| file.slot == slot) || self.slot == Some(slot) {
                chips.push(chip(slot.name(), &capital(slot.name()), self.slot == Some(slot)));
            }
        }
        parts.tools(SLOTS, chips);
        let shelf = self.shelf();
        let chosen = self.chosen.as_ref().and_then(|chosen| shelf.place(chosen))
            .or_else(|| self.installed.chosen.as_ref().and_then(|chosen| shelf.place_of_offer(chosen)));
        let empty = if self.now.files.is_empty() && self.installed.offered.is_empty() {
            "No garments in this project. A garment is a model with a .garment.hor file beside it."
        } else {
            "No garment matches the search."
        };
        parts.cards(CARDS, Cards::new(shelf).chosen(chosen).empty(empty));
        for (part, (path, why)) in WRONG.into_iter().zip(self.wrong.iter().chain(&self.installed.wrong)) {
            parts.words(part, format!("Can't read {}: {why}", path.rsplit('/').next().unwrap_or(path)), Tone::Danger);
        }
    }

    /// The cards that the search and the chosen slot leave.
    fn shelf(&self) -> Rc<Shelf> {
        let mut cached = self.shelf_stands.borrow_mut();
        let stands = cached.get_or_insert_with(|| {
            let words: Vec<_> = self.search.split_whitespace().map(str::to_lowercase).collect();
            let own = self.now.files.iter().map(|one| (one, false));
            let all = own.chain(self.installed.offered.iter().map(|one| (one, true)));
            let mut stands: Vec<_> = all.filter_map(|((path, file), is_installed)| {
                if self.slot.is_some_and(|slot| slot != file.slot) {
                    return None;
                }
                let name = spoken(path);
                let says = self.says(file);
                if !words.is_empty() {
                    let all = format!("{name} {} {says}", short(path.as_str(), GARMENTS)).to_lowercase();
                    if !words.iter().all(|word| all.contains(word)) {
                        return None;
                    }
                }
                Some(shelf::Stand {
                    garment: path.clone(),
                    name,
                    says,
                    file: file.clone(),
                    is_worn: !is_installed && self.is_worn(path),
                    is_changed: !is_installed && self.saved.get(path) != Some(file),
                    is_installed,
                })
            }).collect();
            stands.sort_by(|a, b| (a.file.slot, &a.name, a.is_installed).cmp(&(b.file.slot, &b.name, b.is_installed)));
            stands.into()
        });
        Rc::new(Shelf {
            stands: stands.clone(),
            shots: [self.shots.clone(), self.installed.shots.clone()],
            materials: [self.bench.materials(false).clone(), self.installed.materials.clone()],
        })
    }
}

/// The material of a garment, edited in the place of the page.
impl Outfit {
    fn edit_fabric(&mut self, garment: &AssetPath) {
        let Some(fabric) = self.now.files.get(garment).map(|file| file.fabric.clone()).filter(|fabric| self.now.materials.contains_key(fabric)) else { return };
        self.bench.choose(fabric);
        self.bench.set_preview_on(PreviewOn::Garment);
        (self.edits, self.about) = (Some(garment.clone()), None);
        self.changed();
    }

    /// The garments that have the material in front.
    fn users(&self) -> Vec<(&AssetPath, &GarmentFile)> {
        let of = self.bench.chosen();
        self.now.files.iter().filter(|(_, file)| of == Some(&file.fabric)).map(|(path, file)| (path, &**file)).collect()
    }

    fn scene_users(&self) -> &[PathBuf] {
        self.bench.chosen().and_then(|material| self.scenes.get(material)).map_or(&[], Vec::as_slice)
    }

    fn build_material(&self, side: Side, parts: &mut Parts<'_>) {
        let now = &self.now.materials;
        match side {
            Side::Left => {
                let user = |(path, file): (&AssetPath, &GarmentFile)| {
                    let worn = if self.is_worn(path) { " \u{b7} worn" } else { "" };
                    User { name: spoken(path), says: format!("{}{worn}", file.slot.name()), shot: self.shot(path, file).shot, is_scene: false }
                };
                let users: Vec<_> = self.users().into_iter().map(user).chain(self.scene_users().iter().map(|path| User::scene(path))).collect();
                let uses = |material: &AssetPath| self.now.files.values().filter(|file| file.fabric == *material).count()
                    + self.scenes.get(material).map_or(0, Vec::len);
                self.bench.build_family(now, &users, uses, parts);
            }
            Side::Cards => {
                self.bench.build_samples(parts);
                self.bench.build_wear(parts);
            }
            Side::Right => self.bench.build_values(now, parts),
        }
    }

    /// Takes what came of something in the panels of the material.
    fn material_done(&mut self, before: State, done: Done) {
        let is_other = before.materials != self.now.materials;
        let about = |of: &Self, word: String| of.bench.chosen().map(|material| (material.clone(), word));
        match done {
            Done::Changed(word) if is_other => {
                let about = word.and_then(|word| about(self, word));
                self.keep(before, about);
            }
            // The next change is a step of its own.
            Done::Changed(_) => self.about = None,
            Done::Made(material) => {
                self.keep(before, None);
                // A variant is made for the garment that somebody came from.
                if let Some(file) = self.edits.as_ref().and_then(|garment| self.now.files.get_mut(garment)) {
                    Rc::make_mut(file).fabric = material;
                }
            }
            Done::Shows(user, taken) => {
                let users = self.users();
                if let Some(garment) = users.get(user).map(|(path, _)| (*path).clone()) {
                    self.chosen = Some(garment);
                    self.edits = None;
                    self.bench.reset_sample();
                    self.changed();
                } else if matches!(taken, Taken::Twice | Taken::Entered) {
                    self.open_source = self.scene_users().get(user.saturating_sub(users.len())).cloned();
                }
            }
            Done::OpenSource(path) => self.open_source = Some(self.root.join(path.as_str())),
            Done::Looked => self.changed(),
        }
    }
}

/// `Outer` for `outer`.
fn capital(word: &str) -> String {
    let mut word = word.to_owned();
    if let Some(first) = word.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    word
}

impl PageModel for Outfit {
    fn build(&self, side: Side, parts: &mut Parts<'_>) {
        if self.edits.is_some() {
            return self.build_material(side, parts);
        }
        match side {
            Side::Left => self.build_worn(parts),
            Side::Cards => self.build_shelf(parts),
            Side::Right => match self.chosen.as_ref().and_then(|path| Some((path, self.now.files.get(path)?))) {
                Some((garment, file)) => parts.details(PAGE, self.page(garment, file)),
                None if self.installed.chosen.is_some() => {
                    parts.words(HELP, format!("This garment is in the Clothes module. Wear it to copy it into the project, then you can edit it. {}", installed::FITS), Tone::Neutral);
                }
                None => parts.words(HELP, "Select a garment to edit its slot, fabric and fit.", Tone::Neutral),
            },
        }
    }

    fn has_cards(&self) -> bool {
        true
    }

    fn tip(&self, list: &'static str, line: usize) -> Option<String> {
        if self.edits.is_some() {
            return self.bench.tip(&self.now.materials, list, line, "Open the garment in the Outfit page");
        }
        if list == CARDS {
            return CardSource::tip(&*self.shelf(), line);
        }
        if list == presets::OUTFITS {
            return self.outfit_tip(line);
        }
        let garment = self.at(list, line)?;
        Some(format!("{}\nClick to edit, double-click to take it off", garment.as_str()))
    }

    fn heard(&mut self, _: Side, part: &'static str, said: Said) {
        if self.edits.is_some() {
            let before = self.now.clone();
            let done = self.bench.heard(&mut self.now.materials, part, said);
            return self.material_done(before, done);
        }
        if self.wardrobe_heard(part, &said) || self.installed_heard(part, &said) {
            return;
        }
        match said {
            Said::Typed(text) => {
                self.search = text;
                self.changed();
            }
            Said::Chose(line) => {
                if let Some(garment) = line.and_then(|line| self.at(part, line)) {
                    self.chosen = Some(garment);
                    self.changed();
                }
            }
            Said::Took(line, taken) => {
                let Some(garment) = self.at(part, line) else { return };
                self.chosen = Some(garment.clone());
                self.changed();
                if matches!(taken, Taken::Twice | Taken::Entered) {
                    self.toggle(&garment);
                }
            }
            Said::Tool(line, tool) if part == LIST => {
                if let Some(garment) = self.at(part, line) {
                    if tool == 0 { self.toggle(&garment) } else { self.hide(&garment) }
                }
            }
            Said::Lifted(line) => {
                self.lifts = self.at(part, line);
                self.revision += 1;
            }
            Said::Details(of) => self.wants(of),
            Said::Pressed(id) if part == SLOTS => {
                self.slot = GarmentSlot::of_name(&id);
                self.changed();
            }
            Said::Pressed(id) if id == APPLY => self.applies = true,
            _ => {}
        }
    }

    fn menu(&self, list: &'static str, line: usize) -> MenuEntries<u32> {
        let mut menu = MenuEntries::new();
        let garment = self.at(list, line).filter(|_| self.edits.is_none());
        if let Some(garment) = &garment {
            let is_worn = self.is_worn(garment);
            menu.add(if is_worn { "Take Off" } else { "Wear" }, MENU_WEAR);
            if is_worn {
                menu.add(if self.hidden.contains(garment) { "Show" } else { "Hide" }, MENU_HIDE);
            }
            menu.add_separator();
            menu.add("Detect Covers", MENU_COVERS).enabled = self.finds.is_none();
            let is_changed = self.now.files.get(garment) != self.saved.get(garment);
            menu.add("Discard Changes", MENU_RESET).enabled = is_changed;
        }
        let offer = self.offer_at(list, line).filter(|_| self.edits.is_none());
        if offer.is_some() {
            menu.add("Wear", MENU_WEAR).enabled = !self.wardrobe_task.is_pending();
        }
        *self.installed.menu_of.borrow_mut() = offer;
        *self.menu_of.borrow_mut() = garment;
        menu
    }

    fn picked(&mut self, entry: u32) {
        if let Some(garment) = self.installed.menu_of.take() {
            return self.take_offer(&garment);
        }
        let Some(garment) = self.menu_of.take() else { return };
        self.chosen = Some(garment.clone());
        self.changed();
        match entry {
            MENU_WEAR => self.toggle(&garment),
            MENU_HIDE => self.hide(&garment),
            MENU_COVERS => self.find_covers(Some(&garment)),
            _ => {
                if let Some(saved) = self.saved.get(&garment).cloned() {
                    self.step(None);
                    self.now.files.insert(garment, saved);
                }
            }
        }
    }

    fn carries(&self, list: &'static str, line: usize) -> Option<String> {
        if self.edits.is_some() {
            return self.bench.carries(list, line);
        }
        self.at(list, line).filter(|_| list == CARDS).or_else(|| self.offer_at(list, line)).map(|garment| spoken(&garment))
    }

    fn lands(&self, list: &'static str, over: Option<(usize, f32)>) -> Option<Landing> {
        self.edits.as_ref().and_then(|_| self.bench.lands(list, over))
    }

    fn back(&self) -> Option<&'static str> {
        self.edits.as_ref().map(|_| "Outfit")
    }

    fn go_back(&mut self) {
        if let Some(garment) = self.edits.take() {
            self.bench.reset_sample();
            self.chosen = Some(garment);
            self.about = None;
            self.changed();
        }
    }

    fn held(&self) -> Option<CarriedCard> {
        let replaces = |gone: &mut dyn Iterator<Item = AssetPath>| {
            let gone: BTreeSet<_> = gone.collect();
            let names: Vec<_> = self.now.worn.iter().filter(|own| gone.contains(&own.garment)).map(|own| spoken(&own.garment)).collect();
            (!names.is_empty()).then(|| format!("Replaces {}", names.join(" and ")))
        };
        if let Some(garment) = &self.installed.lifts {
            let file = self.installed.offered.get(garment)?;
            let mut does = vec![format!("Drop to copy it into the project and wear it as {}", file.slot.name())];
            does.extend(replaces(&mut self.installed.set_of(garment).flat_map(|file| self.replaced_by(file, &[]))));
            let image = self.offer_shot(garment, file).shot.map(|shot| shot.over(f32::MAX).clone());
            return Some(CarriedCard { name: spoken(garment), says: self.says(file), image, does });
        }
        let garment = self.lifts.as_ref()?;
        let file = self.now.files.get(garment)?;
        let does = if self.is_worn(garment) {
            vec!["Already worn".to_owned()]
        } else {
            let set = self.set_with(garment);
            let mut gone = set.iter().flat_map(|own| self.replaced_by(&self.now.files[own], &set));
            std::iter::once(format!("Drop to wear as {}", file.slot.name())).chain(replaces(&mut gone)).collect()
        };
        let image = self.shot(garment, file).shot.map(|shot| shot.over(f32::MAX).clone());
        Some(CarriedCard { name: spoken(garment), says: self.says(file), image, does })
    }

    fn dropped(&mut self, is_in_view: bool) {
        if let Some(garment) = self.installed.lifts.take() {
            self.revision += 1;
            if is_in_view {
                self.take_offer(&garment);
            }
            return;
        }
        let Some(garment) = self.lifts.take() else { return };
        self.revision += 1;
        if is_in_view && !self.is_worn(&garment) {
            self.toggle(&garment);
            self.chosen = Some(garment);
        }
    }

    fn compares(&self) -> Option<bool> {
        self.preview_problem().is_none().then_some(self.shows_saved)
    }

    fn compare(&mut self, shows_saved: bool) {
        if std::mem::replace(&mut self.shows_saved, shows_saved) != shows_saved {
            self.revision += 1;
        }
    }

    fn preview_problem(&self) -> Option<&'static str> {
        self.edits.as_ref().and(self.bench.preview_problem())
    }

    fn preview_on(&self) -> Option<(PreviewOn, bool)> {
        self.edits.as_ref().map(|garment| self.bench.preview_on(self.now.files.contains_key(garment)))
    }

    fn set_preview_on(&mut self, on: PreviewOn) {
        self.bench.set_preview_on(on);
        self.revision += 1;
    }

    fn preview_object(&self) -> Option<Material3D> {
        let (on, _) = self.preview_on()?;
        (on == PreviewOn::Object).then(|| self.bench.sampled_material(self.shows_saved)).flatten()
    }

    fn take_preview_rain(&mut self) -> Option<bool> {
        self.bench.take_preview_rain()
    }

    fn has_picks(&self) -> bool {
        true
    }

    fn found(&mut self, part: Option<ComponentId>, is_clicked: bool) {
        self.over = part.and_then(|part| self.parts.iter().position(|own| *own == part)).and_then(|at| self.shown.get(at)).cloned();
        if !is_clicked {
            return;
        }
        match (self.over.clone(), self.edits.is_some()) {
            (Some(garment), true) => self.edit_fabric(&garment),
            // The material stays open, what is beside the clothes isn't about it.
            (None, true) => {}
            (over, false) => {
                self.chosen = over;
                self.installed.chosen = None;
                self.changed();
            }
        }
    }

    fn note(&self) -> Option<String> {
        self.over.as_ref().map(spoken)
    }

    fn key(&mut self, key: Key, held: Modifiers) -> bool {
        if self.edits.is_some() {
            match key {
                Key::Escape => self.go_back(),
                Key::Delete if held == Modifiers::default() => {
                    let before = self.now.clone();
                    let done = self.bench.remove_effect(&mut self.now.materials);
                    self.material_done(before, done);
                }
                _ => return false,
            }
            return true;
        }
        let Some(garment) = self.chosen.clone().filter(|garment| self.is_worn(garment)) else { return false };
        match key {
            Key::Delete if held == Modifiers::default() => self.toggle(&garment),
            Key::H if held == Modifiers::default() => self.hide(&garment),
            _ => return false,
        }
        true
    }

    fn files_changed(&mut self, files: &[PathBuf]) {
        self.bench.files_changed(files);
        if let Some(shots) = self.shots.as_ref().filter(|_| Shots::affected_by(files)) {
            shots.forget();
            self.revision += 1;
        }
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn learn(&mut self, names: &Index) {
        if !Arc::ptr_eq(&self.scenes, &names.material_scenes) {
            self.scenes = names.material_scenes.clone();
            self.revision += 1;
        }
        if self.saves_pending() || self.looks.as_ref().is_some_and(|known| known.is(&names.looks)) {
            return;
        }
        let texts = names.looks.texts();
        self.outfits = texts.iter().filter(|(path, _)| path.ends_with(OutfitFile::ENDING))
            .map(|(path, text)| (AssetPath::new(path), OutfitFile::read(text))).collect();
        let materials: Texts = texts.iter().filter(|(path, _)| path.ends_with(MATERIALS)).map(|(path, text)| (AssetPath::new(path), Rc::from(&**text))).collect();
        let mut files = BTreeMap::new();
        let mut saved_texts = Texts::new();
        self.wrong.clear();
        for (path, text) in texts.iter().filter(|(path, _)| path.ends_with(GARMENTS)) {
            match GarmentFile::read(text) {
                Ok(file) => {
                    let path = AssetPath::new(path);
                    saved_texts.insert(path.clone(), Rc::from(text.as_str()));
                    files.insert(path, Rc::new(file));
                }
                Err(why) => self.wrong.push((path.clone(), why)),
            }
        }
        self.looks = Some(names.looks.clone());
        self.installed.compare_with(&self.root, &files);
        self.shelf_stands.get_mut().take();
        self.revision += 1;
        let is_known = self.bench.knows(&materials);
        if !is_known {
            self.bench.learn(materials, &mut self.now.materials);
        }
        if is_known && files == self.saved {
            for (path, text) in saved_texts {
                if self.now.files.get(&path) == self.saved.get(&path) {
                    self.saved_texts.insert(path, text);
                }
            }
            return;
        }
        // What was changed here and isn't saved stays, and is still known by what the file had before. If that is something else now, it
        // is asked about with the next try to save.
        let mut now = files.clone();
        for (path, file) in &self.now.files {
            if let Some(before) = self.saved.get(path).filter(|before| *before != file && files.get(path) != Some(file)) {
                now.insert(path.clone(), file.clone());
                files.insert(path.clone(), before.clone());
                if let Some(text) = self.saved_texts.get(path) {
                    saved_texts.insert(path.clone(), text.clone());
                }
            }
        }
        (self.now.files, self.saved, self.saved_texts) = (now, files, saved_texts);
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
            self.shelf_stands.get_mut().take();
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
        let before = self.wearer.as_ref().filter(|_| self.shows_saved).map(|(_, worn)| worn);
        let mut worn = if is_in_front { before.unwrap_or(&self.now.worn).clone() } else { vec![] };
        worn.retain(|own| !self.hidden.contains(&own.garment));
        if is_in_front {
            let files = if self.shows_saved { &self.saved } else { &self.now.files };
            let editing = self.edits.as_ref().zip(self.bench.chosen());
            if let Some((garment, _)) = editing
                && let Some(file) = files.get(garment)
                && !worn.iter().any(|own| own.garment == *garment)
            {
                worn.retain(|own| files.get(&own.garment).is_none_or(|other| !file.replaces(other)));
                worn.push(Garment3D { garment: garment.clone(), ..Garment3D::default() });
            }
            if let Some((garment, _)) = editing
                && self.bench.shows_worn_sample()
                && let Some(own) = worn.iter_mut().find(|own| own.garment == *garment)
            {
                own.wear = 1.0;
            }
            if editing.is_some() {
                self.bench.sampled_materials(self.shows_saved).provide(world);
            } else {
                Materials3D::clone(self.bench.materials(self.shows_saved)).provide(world);
            }
            let worn_files = worn.iter().filter_map(|own| {
                let file = files.get(&own.garment)?;
                let mut file = (**file).clone();
                if let Some((_, material)) = editing.filter(|(garment, _)| **garment == own.garment) {
                    file.fabric = material.clone();
                }
                Some((own.garment.clone(), file))
            });
            Garments3D::new(worn_files).provide(world);
        }
        self.parts.retain(|part| world.component::<Garment3D>(*part).is_some());
        self.shown = worn.iter().map(|own| own.garment.clone()).collect();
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
        for shots in [&self.shots, &self.installed.shots].into_iter().flatten() {
            self.revision += u64::from(shots.poll());
        }
        let (has_images, finds_images) = self.bench.poll();
        self.revision += u64::from(has_images);
        let is_busy = [&self.shots, &self.installed.shots].into_iter().flatten().any(|shots| shots.is_busy());
        let draws = finds_images || is_busy || self.wardrobe_task.is_pending();
        let Some(mut check) = self.finds.take() else { return draws };
        let completed = check.progress.completed();
        if completed != check.reported {
            check.reported = completed;
            self.revision += 1;
        }
        match check.answer.try_recv() {
            Err(TryRecvError::Empty) => self.finds = Some(check),
            Ok(Ok(found)) if self.body.as_ref().is_some_and(|(_, body)| *body == check.body)
                && self.cover_models(check.focus.as_ref()) == check.models => {
                self.take_covers(&check.models, found, check.focus.as_ref());
            }
            Ok(Ok(_)) => {
                self.changed();
                self.said = Some(("The outfit changed during detection. Run Detect Covers again.".into(), true));
            }
            Ok(Err(why)) => {
                self.changed();
                self.said = Some((why, true));
            }
            Err(TryRecvError::Disconnected) => {
                self.changed();
                self.said = Some(("Coverage detection stopped unexpectedly".into(), true));
            }
        }
        draws || self.finds.is_some()
    }

    fn status(&self) -> (String, bool) {
        if let Some(said) = &self.said {
            return said.clone();
        }
        if self.edits.is_some() {
            let count = self.bench.unsaved(&self.now.materials).len();
            return (if count == 0 { "No changes".to_owned() } else { format!("{} changed", counted(count, "material")) }, false);
        }
        let count = counted(self.now.files.len(), "garment");
        (format!("{count}, {} worn", self.now.worn.len()), false)
    }

    fn title(&self) -> String {
        if let Some((garment, material)) = self.edits.as_ref().zip(self.bench.chosen()) {
            return format!("{}, opened from {}", name_of(material), spoken(garment));
        }
        self.chosen.as_ref().map(|path| path.as_str().rsplit('/').next().unwrap_or_default().to_owned()).unwrap_or_default()
    }

    fn unsaved(&self) -> Vec<PathBuf> {
        let garments = self.changes().map(|path| self.root.join(path.as_str()));
        garments.chain(self.bench.unsaved(&self.now.materials)).collect()
    }

    fn steps(&self) -> [bool; 2] {
        [!self.back.is_empty(), !self.forth.is_empty()]
    }

    fn history(&mut self, redo: bool) {
        let (from, to) = if redo { (&mut self.forth, &mut self.back) } else { (&mut self.back, &mut self.forth) };
        let Some(state) = from.pop() else { return };
        let before = std::mem::replace(&mut self.now, state);
        if before.materials != self.now.materials {
            self.bench.read_again(&self.now.materials);
            // The variant that was in front is gone, and what the garment has now takes its place.
            if self.bench.chosen().is_none() {
                match self.edits.as_ref().and_then(|garment| self.now.files.get(garment)).filter(|file| self.now.materials.contains_key(&file.fabric)) {
                    Some(file) => self.bench.choose(file.fabric.clone()),
                    None => {
                        self.edits = None;
                        self.bench.reset_sample();
                    }
                }
            }
        }
        to.push(before);
        self.about = None;
        self.changed();
        self.said = Some((if redo { "Redo" } else { "Undo" }.to_owned(), false));
    }

    fn take_source_request(&mut self) -> Option<PathBuf> {
        self.open_source.take()
    }

    fn take_modules_request(&mut self) -> bool {
        std::mem::take(&mut self.installed.wants_modules)
    }

    fn take_wardrobe_dialog(&mut self) -> Option<(horizon_ui::file_browser::FileDialogRequest, WardrobeDialog)> {
        self.wardrobe_request()
    }

    fn picked_wardrobe_path(&mut self, dialog: WardrobeDialog, path: &Path) {
        self.take_wardrobe_file(dialog, path);
    }

    fn save(&mut self) -> Result<(), String> {
        let writing = |path: &Path| self.writes.writing(path);
        let mut writes = self.now.files.iter()
            .filter(|(path, file)| self.saved.get(*path) != Some(*file) || writing(Path::new(path.as_str())))
            .map(|(path, _)| self.garment_plan(path, false))
            .collect::<Result<Vec<_>, _>>()?;
        self.asks.clear();
        writes.extend(self.bench.save_plans(&self.now.materials, writing));
        self.writes.writes(self.root.clone(), writes)?;
        self.about = None;
        Ok(())
    }

    fn saves_pending(&self) -> bool {
        self.writes.is_pending() || self.wardrobe_task.is_pending()
    }

    fn finished_saves(&mut self, until: Option<Instant>) -> Vec<Result<PathBuf, String>> {
        let mut results = Vec::new();
        while let Some(answer) = self.writes.finish(until) {
            let is_copy = matches!(&answer, Ok(TextSaveResult::Copy { .. }));
            let complete = match &answer {
                Ok(TextSaveResult::Update(writes)) => writes.iter().all(|write| matches!(write.result, Ok(ProjectSave::Written))),
                _ => false,
            };
            let done = match answer {
                Ok(TextSaveResult::Update(writes)) => {
                    let done: Vec<_> = writes.into_iter().filter_map(|write| self.finish_write(write).transpose()).collect();
                    let count = done.iter().filter(|result| result.is_ok()).count();
                    if count > 0 {
                        self.changed();
                        self.said = Some((format!("Saved {}", counted(count, "file")), false));
                    }
                    done
                }
                Ok(TextSaveResult::Copy { source, target, text, keep_source, result }) => {
                    let done = result.and_then(|()| {
                        if !keep_source && self.copy_text(&source).is_ok_and(|current| current == text) {
                            self.take_other(&source)?;
                        }
                        Ok(target)
                    });
                    vec![done]
                }
                Err(why) => vec![Err(why)],
            };
            let succeeded = complete && done.iter().all(Result::is_ok);
            results.extend(done);
            if !is_copy && !succeeded {
                self.writes.keep_copies();
            }
            if let Err(why) = self.writes.resume(self.root.clone(), |path| {
                if path.to_string_lossy().ends_with(MATERIALS) {
                    return self.bench.saved_bytes(path);
                }
                let garment = AssetPath::new(&path.to_string_lossy());
                self.saved_texts.get(&garment).map(|text| text.as_bytes().to_vec())
            }) {
                self.writes.discard_waiting();
                results.push(Err(why));
                break;
            }
        }
        results.extend(self.finish_wardrobe(until));
        results
    }

    fn asks(&mut self) -> Vec<PathBuf> {
        let garments: Vec<_> = std::mem::take(&mut self.asks).iter().map(|path| self.root.join(path.as_str())).collect();
        garments.into_iter().chain(self.bench.asks()).collect()
    }

    fn keep_mine(&mut self, file: &Path) -> Result<(), String> {
        let write = match self.bench.material_in(&self.now.materials, file) {
            Some(material) => self.bench.plan(&self.now.materials, &material, true),
            None => self.garment_plan(&self.garment_in(file)?, true)?,
        };
        self.writes.writes(self.root.clone(), vec![write])
    }

    fn take_other(&mut self, file: &Path) -> Result<(), String> {
        if let Some(material) = self.bench.material_in(&self.now.materials, file) {
            self.step(None);
            return self.bench.take_other(&mut self.now.materials, &material);
        }
        let path = self.garment_in(file)?;
        let resolved = project_file(&self.root, Path::new(path.as_str()))?;
        match std::fs::read_to_string(&resolved) {
            Ok(text) => {
                let other = Rc::new(GarmentFile::read(&text).map_err(|why| format!("{}: {why}", path.as_str()))?);
                self.step(None);
                self.now.files.insert(path.clone(), other.clone());
                self.saved.insert(path.clone(), other);
                self.saved_texts.insert(path.clone(), text.into());
            }
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => {
                self.step(None);
                self.now.files.remove(&path);
                self.saved.remove(&path);
                self.saved_texts.remove(&path);
            }
            Err(why) => return Err(format!("Can't read {}: {why}", path.as_str())),
        }
        self.conflicts.remove(&path);
        self.asks.retain(|asked| asked != &path);
        Ok(())
    }

    fn save_as(&mut self, file: &Path, target: &Path) -> Result<(), String> {
        let text = self.copy_text(file)?;
        self.writes.copy(self.root.clone(), file.to_owned(), target.to_owned(), text)
    }
}

#[cfg(test)]
mod tests {
    use super::super::wearer::Written3D;
    use super::*;
    use horizon_ui::details::DetailsEvent;
    use horizon::render3d::nanite::mesh3d::rig::BodyZones;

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

    #[test]
    fn same_layer_warnings_use_measured_skin_coverage() {
        let mut own = outfit(&[("trousers", "legs"), ("flats", "shoes"), ("boots", "shoes")]);
        let (trousers, flats, boots) = (path("trousers"), path("flats"), path("boots"));
        let calf = BodyZones::named("calves.left.4").unwrap();
        own.change(&trousers, "covers", |file| file.set_covers(calf));
        own.toggle(&trousers);
        own.toggle(&flats);
        assert_eq!((own.layer_warning(), own.unmeasured_pairs()), (None, 1));

        own.change(&flats, "covers", |file| file.set_covers(BodyZones::NONE));
        assert_eq!((own.layer_warning(), own.unmeasured_pairs()), (None, 0));

        own.toggle(&boots);
        assert_eq!((own.layer_warning(), own.unmeasured_pairs()), (None, 1));
        own.change(&boots, "covers", |file| file.set_covers(calf | BodyZones::named("feet").unwrap()));
        assert_eq!(own.layer_warning(), Some((&trousers, &boots)));
        assert_eq!(own.unmeasured_pairs(), 0);

        own.change(&boots, details::LAYER, |file| file.layer = Some(6));
        assert!(own.layer_warning().is_none());
    }

    #[test]
    fn a_saved_outfit_can_be_worn_again_with_its_tint_density_and_wear() {
        let root = tempfile::tempdir().unwrap();
        let mut own = outfit(&[("coat", "outer"), ("dress", "full")]);
        own.root = root.path().to_owned();
        own.toggle(&path("dress"));
        own.toggle(&path("coat"));
        own.now.worn[0].tint = Color::rgba(0.2, 0.3, 0.4, 1.0);
        own.now.worn[0].denier = 30.0;
        own.now.worn[1].wear = 0.45;
        let worn = own.now.worn.clone();

        own.heard(Side::Left, presets::SAVE_OUTFIT, Said::Pressed(presets::SAVE_OUTFIT.into()));
        let (dialog, save) = own.take_wardrobe_dialog().unwrap();
        assert_eq!(dialog.title, "Save as Outfit");
        let file = root.path().join("winter.outfit.hor");
        own.picked_wardrobe_path(save, &file);
        assert_eq!(own.finished_saves(None), [Ok(file.clone())]);
        assert_eq!(OutfitFile::read(&std::fs::read_to_string(&file).unwrap()).unwrap().garments, worn);

        own.toggle(&path("dress"));
        own.toggle(&path("coat"));
        own.heard(Side::Left, presets::OUTFITS, Said::Took(0, Taken::Pressed));
        assert_eq!(own.now.worn, worn);
        own.history(false);
        assert!(own.now.worn.is_empty());
    }

    #[test]
    fn importing_a_project_model_creates_its_garment_beside_it() {
        let root = tempfile::tempdir().unwrap();
        let mut own = outfit(&[("shirt", "top")]);
        own.root = root.path().to_owned();
        own.toggle(&path("shirt"));
        let folder = root.path().join("models");
        std::fs::create_dir(&folder).unwrap();
        let model = folder.join("coat.obj");
        let bytes = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        std::fs::write(&model, bytes).unwrap();
        own.heard(Side::Cards, presets::IMPORT, Said::Pressed(presets::IMPORT.into()));
        let (dialog, import) = own.take_wardrobe_dialog().unwrap();
        assert_eq!(dialog.title, "Import Garment");
        own.picked_wardrobe_path(import, &model);
        own.heard(Side::Cards, presets::IMPORT_SLOT, Said::Pressed("outer".into()));
        own.heard(Side::Cards, presets::MAKE, Said::Pressed(presets::MAKE.into()));
        let descriptor = folder.join("coat.garment.hor");
        assert_eq!(own.finished_saves(None), [Ok(descriptor.clone())]);
        assert_eq!(std::fs::read(model).unwrap(), bytes.as_slice());
        let file = GarmentFile::read(&std::fs::read_to_string(descriptor).unwrap()).unwrap();
        assert_eq!((file.model.as_str(), file.slot), ("models/coat.obj", GarmentSlot::Outer));
        assert_eq!(own.title(), "coat.garment.hor");
        let imported = AssetPath::new("models/coat.garment.hor");
        own.history(false);
        assert!(!own.is_worn(&path("shirt")));
        assert!(own.now.files.contains_key(&imported));
        own.history(true);
        assert!(own.is_worn(&path("shirt")));
        assert!(own.now.files.contains_key(&imported));
    }

    #[test]
    fn saving_an_outfit_edit_changes_only_the_garment_value() {
        let root = tempfile::tempdir().unwrap();
        let mut own = outfit(&[("coat", "outer")]);
        let garment = path("coat");
        own.root = root.path().to_owned();
        let target = own.root.join(garment.as_str());
        let copy = target.with_file_name("copy.garment.hor");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let text = "\u{feff}// winter coat\r\nlet garment = {\r\n\tmodel: \"clothes/coat.glb\",\r\n\tsupport: { arms: 0.250, /* measured */ chest: 0.20 },\r\n\r\n\tslot: \"outer\" // layers\r\n};\r\n";
        std::fs::write(&target, text).unwrap();
        let file = Rc::new(GarmentFile::read(text).unwrap());
        own.now.files.insert(garment.clone(), file.clone());
        own.saved.insert(garment.clone(), file);
        own.saved_texts.insert(garment.clone(), text.into());

        own.change(&garment, "support arms", |file| file.support.arms = 0.5);
        own.save().unwrap();
        assert_eq!(own.finished_saves(None), [Ok(target.clone())]);
        let after = text.replace("arms: 0.250", "arms: 0.5");
        assert_eq!(std::fs::read(&target).unwrap(), after.as_bytes());

        own.change(&garment, "support chest", |file| file.support.chest = 0.4);
        own.save_as(&target, &copy).unwrap();
        assert_eq!(own.finished_saves(None), [Ok(copy.clone())]);
        assert_eq!(std::fs::read(&target).unwrap(), after.as_bytes());
        assert_eq!(std::fs::read(copy).unwrap(), after.replace("chest: 0.20", "chest: 0.4").as_bytes());
    }

    #[test]
    fn saving_a_garment_keeps_an_external_edit_until_it_is_confirmed() {
        let folder = tempfile::tempdir().unwrap();
        let mut own = outfit(&[("coat", "outer")]);
        own.root = folder.path().to_owned();
        let garment = path("coat");
        let target = own.root.join(garment.as_str());
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let original = own.saved[&garment].write().unwrap();
        own.saved_texts.insert(garment.clone(), Rc::from(original.as_str()));
        Rc::make_mut(own.now.files.get_mut(&garment).unwrap()).model = AssetPath::new("another.glb");

        let other = format!("// Added outside Hex\n{original}");
        std::fs::write(&target, &other).unwrap();
        own.save().unwrap();
        assert!(own.finished_saves(None).iter().all(Result::is_ok));
        assert_eq!(own.asks(), [target.clone()]);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), other);

        let third = format!("// Another edit\n{original}");
        std::fs::write(&target, &third).unwrap();
        own.keep_mine(&target).unwrap();
        assert!(own.finished_saves(None).iter().all(Result::is_ok));
        assert_eq!(own.asks(), [target.clone()]);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), third);
        own.keep_mine(&target).unwrap();
        assert!(own.finished_saves(None).iter().all(Result::is_ok));
        assert!(own.asks().is_empty());
        assert!(std::fs::read_to_string(&target).unwrap().contains("another.glb"));
    }

    #[test]
    fn a_small_shelf_has_every_card_from_its_first_view() {
        let mut own = outfit(&[("coat", "outer"), ("shirt", "top"), ("hat", "hat")]);
        assert_eq!(own.shelf().count(), 3);
        let mut world = World::new();
        let figure = world.spawn("Preview");
        for _ in 0..2 {
            own.poll();
            own.show(&mut world, figure, true);
            assert_eq!(own.shelf().count(), 3);
        }
    }

    #[test]
    fn a_batch_save_preserves_outfit_history_and_queues_newer_edits() {
        use crate::engine::EngineWorkspaceView;
        use crate::engine::project_names::ProjectNames;

        let root = tempfile::tempdir().unwrap();
        let mut own = outfit(&[("coat", "outer"), ("shirt", "top")]);
        own.root = root.path().to_owned();
        let [coat, shirt] = [path("coat"), path("shirt")];
        let paths = [own.root.join(coat.as_str()), own.root.join(shirt.as_str())];
        std::fs::create_dir_all(paths[0].parent().unwrap()).unwrap();
        let mut names = ProjectNames::default();
        for (garment, file) in [&coat, &shirt].into_iter().zip(&paths) {
            std::fs::write(file, own.saved[garment].write().unwrap()).unwrap();
        }
        names.read_now(&own.root, &paths);
        own.learn(&names.index);
        own.change(&coat, "support arms", |file| file.support.arms = 0.3);
        own.change(&shirt, "support arms", |file| file.support.arms = 0.4);

        let disk = EngineWorkspaceView::hold_project_writer();
        own.save().unwrap();
        // Simulate the file index reporting only the first completed write in this batch.
        let before = std::fs::read_to_string(&paths[0]).unwrap();
        std::fs::write(&paths[0], own.garment_text(&coat).unwrap()).unwrap();
        names.read_now(&own.root, &paths);
        own.learn(&names.index);
        std::fs::write(&paths[0], before).unwrap();
        assert_eq!(own.back.len(), 2);
        own.change(&coat, "support arms", |file| file.support.arms = 0.6);
        own.save().unwrap();
        own.change(&coat, "support arms", |file| file.support.arms = 0.8);
        drop(disk);
        assert!(own.finished_saves(None).iter().all(Result::is_ok));
        assert!(own.asks().is_empty() && own.is_changed());
        let written = GarmentFile::read(&std::fs::read_to_string(&paths[0]).unwrap()).unwrap();
        assert_eq!(written.support.arms, 0.6);
        assert_eq!(own.now.files[&coat].support.arms, 0.8);
        names.read_now(&own.root, &paths);
        own.learn(&names.index);
        own.history(false);
        assert_eq!(own.now.files[&coat].support.arms, 0.6);
        assert!(!own.is_changed());
    }

    #[test]
    fn a_queued_copy_is_written_after_a_garment_conflict() {
        use crate::engine::EngineWorkspaceView;

        let folder = tempfile::tempdir().unwrap();
        let mut own = outfit(&[("coat", "outer")]);
        own.root = folder.path().to_owned();
        let garment = path("coat");
        let file = own.root.join(garment.as_str());
        let copy = file.with_file_name("copy.garment.hor");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let other = r#"let garment = { slot: "outer", model: "other.glb" };"#;
        std::fs::write(&file, other).unwrap();
        own.saved_texts.insert(garment.clone(), own.saved[&garment].write().unwrap().into());
        own.change(&garment, "support arms", |garment| garment.support.arms = 0.5);
        let disk = EngineWorkspaceView::hold_project_writer();
        own.save().unwrap();
        own.save_as(&file, &copy).unwrap();
        assert!(!copy.exists());
        drop(disk);
        assert_eq!(own.finished_saves(None), [Ok(copy.clone())]);
        assert_eq!(own.asks(), [file.clone()]);
        assert!(own.is_changed());
        assert_eq!(std::fs::read_to_string(file).unwrap(), other);
        let saved = GarmentFile::read(&std::fs::read_to_string(copy).unwrap()).unwrap();
        assert_eq!(saved.support.arms, 0.5);
    }

    #[test]
    fn an_update_queued_behind_a_failed_copy_still_saves() {
        use crate::engine::EngineWorkspaceView;

        let folder = tempfile::tempdir().unwrap();
        let mut own = outfit(&[("coat", "outer")]);
        own.root = folder.path().to_owned();
        let garment = path("coat");
        let file = own.root.join(garment.as_str());
        let target = file.with_file_name("directory.garment.hor");
        std::fs::create_dir_all(&target).unwrap();
        let original = own.saved[&garment].write().unwrap();
        std::fs::write(&file, &original).unwrap();
        own.saved_texts.insert(garment.clone(), original.into());
        let disk = EngineWorkspaceView::hold_project_writer();
        own.save_as(&file, &target).unwrap();
        own.change(&garment, "support arms", |garment| garment.support.arms = 0.5);
        own.save().unwrap();
        drop(disk);
        let results = own.finished_saves(None);
        assert!(matches!(results.as_slice(), [Err(_), Ok(saved)] if *saved == file), "{results:?}");
        assert_eq!(GarmentFile::read(&std::fs::read_to_string(file).unwrap()).unwrap().support.arms, 0.5);
    }

    #[test]
    fn undo_restores_a_garment_after_accepting_its_deletion() {
        let folder = tempfile::tempdir().unwrap();
        let mut own = outfit(&[("coat", "outer")]);
        own.root = folder.path().to_owned();
        let garment = path("coat");
        let target = own.root.join(garment.as_str());
        own.saved_texts.insert(garment.clone(), own.saved[&garment].write().unwrap().into());
        own.change(&garment, "support arms", |file| file.support.arms = 0.5);
        own.save().unwrap();
        assert!(own.finished_saves(None).is_empty());
        assert_eq!(own.asks(), [target.clone()]);
        own.take_other(&target).unwrap();
        assert!(!own.now.files.contains_key(&garment));
        own.history(false);
        own.save().unwrap();
        assert_eq!(own.finished_saves(None), [Ok(target.clone())]);
        assert_eq!(GarmentFile::read(&std::fs::read_to_string(target).unwrap()).unwrap().support.arms, 0.5);
    }

    fn worn(own: &Outfit) -> Vec<&str> {
        own.now.worn.iter().map(|own| short(own.garment.as_str(), GARMENTS)).collect()
    }

    #[test]
    fn what_a_garment_covers_is_a_step_of_its_own_and_only_if_it_is_new() {
        let mut own = outfit(&[("shirt", "top")]);
        let zones = |name| BodyZones::named(name).unwrap();
        let shirt = path("shirt");
        let models = own.cover_models(Some(&shirt));
        for _ in 0..2 {
            let found = GarmentCoverage { skin: zones("belly") | zones("arms"), ..Default::default() };
            own.take_covers(&models, vec![Ok(found)], Some(&shirt));
            assert_eq!(own.status(), ("shirt covers: arms, belly".to_owned(), false));
        }
        assert_eq!(own.back.len(), 1);
        own.take_covers(&models, vec![Err("no bones".into())], Some(&shirt));
        assert!(own.status().1 && own.is_changed());
        own.history(false);
        assert!(!own.is_changed());
    }

    #[test]
    fn saving_an_outfit_can_report_unmeasured_pairs() {
        let mut own = outfit(&[("briefs", "under"), ("tights", "skin"), ("pants", "legs")]);
        for name in ["briefs", "tights", "pants"] {
            own.toggle(&path(name));
        }
        own.heard(Side::Left, presets::SAVE_OUTFIT, Said::Pressed(presets::SAVE_OUTFIT.into()));
        assert!(own.show_cover_warning);
        assert_eq!(own.unmeasured_pairs(), 3);
        let models = own.cover_models(None);
        assert_eq!(models.iter().map(|own| own.under.len()).collect::<Vec<_>>(), [0, 1, 2]);
        let found = models.iter().map(|own| Ok(GarmentCoverage {
            skin: BodyZones::NONE,
            garments: own.under.iter().cloned().map(|under| (under, BodyZones::NONE)).collect(),
        })).collect();
        own.take_covers(&models, found, None);
        assert_eq!(own.unmeasured_pairs(), 0);
        own.history(false);
        assert_eq!(own.unmeasured_pairs(), 3);
    }

    #[test]
    fn detect_covers_from_details_can_be_canceled_without_editing() {
        let dir = tempfile::tempdir().unwrap();
        let mut own = outfit(&[("shirt", "top")]);
        let work = horizon::core::threading::WorkScheduler::new(1);
        let cooks = Arc::new(Mutex::new(CookService::new(dir.path(), work)));
        own.body = Some((cooks, AssetPath::new("body.glb")));
        let shirt = path("shirt");
        own.chosen = Some(shirt.clone());
        let before = own.now.files.clone();
        own.wants(DetailsEvent::Pressed("covers".into()));
        let check = own.finds.as_ref().expect("the details button starts detection");
        assert_eq!(check.models[0].path, shirt);
        let progress = check.progress.clone();
        own.heard(Side::Left, "cancel coverage", Said::Pressed("cancel coverage".into()));
        assert!(progress.is_cancelled() && own.finds.is_none());
        assert_eq!(own.now.files, before);
        assert!(own.back.is_empty() && own.forth.is_empty());

        own.wants(DetailsEvent::Pressed("covers".into()));
        let progress = own.finds.as_ref().unwrap().progress.clone();
        drop(own);
        assert!(progress.is_cancelled());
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
            let text = own.now.files[&path(name)].write().unwrap();
            std::fs::write(file, &text).unwrap();
            own.saved_texts.insert(path(name), text.into());
        }
        for name in ["shirt", "coat"] {
            own.change(&path(name), "support arms", |file| file.support.arms = 0.5);
        }
        assert_eq!(own.unsaved().len(), 2);
        let theirs = "let garment = { slot: \"top\", model: \"clothes/other.glb\" };";
        std::fs::write(&shirt, theirs).unwrap();
        own.save().unwrap();
        assert!(own.finished_saves(None).iter().all(Result::is_ok));
        assert_eq!((own.asks(), own.asks()), (vec![shirt.clone()], vec![]));
        assert_eq!(own.unsaved(), [shirt.clone()], "the other one is written");
        assert_eq!(std::fs::read_to_string(&shirt).unwrap(), theirs);
        own.take_other(&shirt).unwrap();
        assert!(!own.is_changed() && own.now.files[&path("shirt")].model.as_str() == "clothes/other.glb");
        own.history(false);
        assert_eq!(own.unsaved(), [shirt.clone()], "a step back brings it again");
        own.keep_mine(&shirt).unwrap();
        assert!(own.finished_saves(None).iter().all(Result::is_ok));
        assert!(!own.is_changed() && std::fs::read_to_string(&shirt).unwrap().contains("arms: 0.5"));
        _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn what_is_worn_goes_from_the_outside_to_the_inside_and_the_cards_have_all() {
        let mut own = outfit(&[("shirt", "top"), ("leather_coat", "outer"), ("hat", "hat"), ("vest", "under")]);
        for name in ["shirt", "vest", "leather_coat"] {
            own.toggle(&path(name));
        }
        let names: Vec<_> = own.lines().into_iter().map(|line| line.name).collect();
        assert_eq!(names, ["Leather Coat", "Shirt", "Vest"]);
        assert_eq!(own.empty_slots(), "hat");
        let cards = |own: &Outfit| own.shelf().stands.iter().map(|stand| stand.name.clone()).collect::<Vec<_>>();
        assert_eq!(cards(&own), ["Hat", "Vest", "Shirt", "Leather Coat"]);
        own.heard(Side::Cards, SEARCH, Said::Typed("coat outer".into()));
        assert_eq!(cards(&own), ["Leather Coat"]);
        own.heard(Side::Cards, SEARCH, Said::Typed(String::new()));
        own.heard(Side::Cards, SLOTS, Said::Pressed("hat".into()));
        assert_eq!(cards(&own), ["Hat"]);
        own.heard(Side::Cards, CARDS, Said::Took(0, Taken::Twice));
        assert!(own.is_worn(&path("hat")) && own.title() == "hat.garment.hor");
        own.heard(Side::Cards, SLOTS, Said::Pressed(ALL.into()));
        assert_eq!(cards(&own).len(), 4);
    }

    #[test]
    fn a_coat_on_another_layer_can_be_worn_over_the_current_coat() {
        let mut own = outfit(&[("jacket", "outer"), ("coat", "outer")]);
        let coat = path("coat");
        own.change(&coat, details::LAYER, |file| file.layer = Some(8));
        own.toggle(&path("jacket"));
        let source = own.shelf().place(&coat).unwrap();
        own.heard(Side::Cards, CARDS, Said::Lifted(source));
        assert_eq!(own.held().unwrap().does, ["Drop to wear as outer"]);
        own.dropped(true);
        assert_eq!(own.layers(), [&coat, &path("jacket")]);
        let pairs = own.cover_models(None);
        assert_eq!(pairs[1].under, [own.now.files[&path("jacket")].model.clone()]);
    }

    #[test]
    fn a_card_that_is_dropped_on_the_figure_is_worn_and_one_beside_it_is_not() {
        let mut own = outfit(&[("shirt", "top"), ("dress", "full"), ("jeans", "legs")]);
        own.toggle(&path("shirt"));
        own.toggle(&path("jeans"));
        let dress = own.shelf().place(&path("dress")).unwrap();
        assert!(own.carries(CARDS, dress).is_some() && own.carries(LIST, 0).is_none());
        own.heard(Side::Cards, CARDS, Said::Lifted(dress));
        assert_eq!(own.held().unwrap().does, ["Drop to wear as full", "Replaces Shirt and Jeans"]);
        own.dropped(false);
        assert!(own.held().is_none() && own.now.worn.len() == 2);
        own.heard(Side::Cards, CARDS, Said::Lifted(dress));
        own.dropped(true);
        assert_eq!((worn(&own), own.back.len()), (vec!["dress"], 3));
    }

    #[test]
    fn a_hidden_garment_stays_worn_and_a_value_goes_back_to_the_saved_one() {
        let mut own = outfit(&[("shirt", "top")]);
        own.toggle(&path("shirt"));
        own.heard(Side::Left, LIST, Said::Tool(0, 1));
        assert!(own.is_worn(&path("shirt")) && own.lines()[0].is_quiet && !own.is_changed());
        own.heard(Side::Left, LIST, Said::Tool(0, 0));
        assert!(!own.is_worn(&path("shirt")) && own.hidden.is_empty());
        own.chosen = Some(path("shirt"));
        own.wants(DetailsEvent::Number("support chest".into(), 0.4));
        own.wants(DetailsEvent::Chose("slot".into(), 1));
        own.wants(DetailsEvent::Pressed("reset slot".into()));
        assert!(own.is_changed() && own.now.files[&path("shirt")].slot == GarmentSlot::Top);
        own.wants(DetailsEvent::Pressed("reset support chest".into()));
        assert!(!own.is_changed());
        let (_, _) = (own.menu(LIST, 9), own.picked(MENU_WEAR));
        assert!(own.now.worn.is_empty(), "a menu beside the garments does nothing");
    }

    /// A shirt of linen, which is in front as the material of it.
    fn sewn() -> Outfit {
        let mut own = outfit(&[]);
        let text = "let garment = { slot: \"top\", model: \"clothes/shirt.glb\", fabric: \"materials/linen.material.hor\" };";
        own.now.files.insert(path("shirt"), Rc::new(GarmentFile::read(text).unwrap()));
        own.saved = own.now.files.clone();
        let linen = (AssetPath::new("materials/linen.material.hor"), Rc::from("material Linen {\n    roughness: 0.8,\n}\n"));
        own.bench.learn(Texts::from([linen]), &mut own.now.materials);
        own.toggle(&path("shirt"));
        own.chosen = Some(path("shirt"));
        own.edit_fabric(&path("shirt"));
        own
    }

    #[test]
    fn a_material_opens_on_its_garment_and_back_restores_the_outfit() {
        let mut own = sewn();
        own.now.worn.clear();
        let mut world = World::new();
        let figure = world.spawn("Figure");

        assert_eq!(own.preview_on(), Some((PreviewOn::Garment, true)));
        own.show(&mut world, figure, true);
        assert_eq!(own.shown, [path("shirt")]);
        assert!(own.now.worn.is_empty());

        own.set_preview_on(PreviewOn::Object);
        assert_eq!(own.preview_object().unwrap().roughness, 0.8);
        own.heard(Side::Cards, "material samples", Said::Took(1, Taken::Pressed));
        assert_eq!(own.take_preview_rain(), Some(true));
        own.go_back();
        own.show(&mut world, figure, true);
        assert_eq!(own.take_preview_rain(), Some(false));
        assert!(own.preview_object().is_none());
        assert!(own.shown.is_empty());
        assert_eq!(own.chosen, Some(path("shirt")));
    }

    #[test]
    fn a_material_and_the_garments_have_the_same_steps_back() {
        let mut own = sewn();
        assert_eq!((own.back(), own.title().as_str()), (Some("Outfit"), "linen, opened from Shirt"));
        let of_linen = |own: &Outfit| own.fabric(&own.now.files[&path("shirt")]).unwrap().roughness;
        for value in [0.7, 0.6, 0.5] {
            own.heard(Side::Right, "material", Said::Details(DetailsEvent::Number("roughness".into(), value)));
        }
        assert_eq!((of_linen(&own), own.steps(), own.back.len()), (0.5, [true, false], 2));
        assert_eq!(own.unsaved(), [PathBuf::from("materials/linen.material.hor")]);
        assert!(own.key(Key::Escape, Modifiers::default()) && own.back().is_none());
        assert_eq!(own.chosen, Some(path("shirt")));
        own.wants(DetailsEvent::Number("support chest".into(), 0.4));
        assert_eq!(own.unsaved().len(), 2);
        own.history(false);
        own.history(false);
        assert_eq!(of_linen(&own), 0.8);
        assert!(!own.is_changed() && own.is_worn(&path("shirt")));
        own.history(true);
        assert_eq!(of_linen(&own), 0.5);
    }

    #[test]
    fn a_variant_that_is_made_from_a_garment_becomes_its_fabric_in_one_step() {
        let mut own = sewn();
        own.heard(Side::Left, "makes", Said::Pressed("new".into()));
        own.heard(Side::Left, "name", Said::Typed("linen_red".into()));
        own.heard(Side::Left, "name", Said::Entered);
        assert_eq!(own.now.files[&path("shirt")].fabric.as_str(), "materials/linen_red.material.hor");
        assert_eq!((own.unsaved().len(), own.users().len()), (2, 1));
        own.history(false);
        assert!(!own.is_changed() && own.now.files[&path("shirt")].fabric.as_str() == "materials/linen.material.hor");
    }

    #[test]
    fn a_click_on_the_figure_selects_the_garment_that_was_hit() {
        let mut own = sewn();
        own.go_back();
        let mut world = World::new();
        let figure = world.spawn("Figure");
        own.show(&mut world, figure, true);
        let part = own.parts[0];
        own.found(Some(part), false);
        assert_eq!(own.note().as_deref(), Some("Shirt"));
        own.chosen = None;
        own.found(Some(part), true);
        assert_eq!(own.chosen, Some(path("shirt")));
        own.found(None, true);
        assert_eq!((own.note(), &own.chosen), (None, &None));
    }
}
