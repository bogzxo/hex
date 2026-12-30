//! The page Hair of the Character Editor: brushes over the hair of the model. What a brush does to the hair is in [`HairEdit`], and
//! here is which one is out, what the pointer and the keys do, and the file.

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use glam::{Affine3A, Vec3};
use horizon::assets3d::AssetPath;
use horizon::assets3d::thumbnails::shrink;
use horizon::components3d::{GarmentFile, Hair3D};
use horizon::graphics::{Filter, Image};
use horizon::hair3d::{HairEdit, HairHint, HairHintMark, HairRegionPoint, HairTool};
use horizon::render3d::StrandAt;
use horizon::render3d::hair::{Brush, DENSE, GuideMap, HairRegion, HairRing, HairStyle, HeadField, LONGEST, MOST_PARTINGS, MOST_RINGS};
use horizon::render3d::nanite::mesh3d::import::{FolderFiles, ImportFiles};
use horizon::scene::{ComponentId, EntityId, World};
use horizon::scene3d::HairStyles3D;
use horizon_input::{Key, Modifiers};
use horizon_ui::Theme;
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, DetailsEvent, Holds, PageRow};
use horizon_ui::lists::{LineSign, ListLine};
use horizon_ui::look::{Icon, Ink};
use horizon_ui::overlay::{Form, Shape, plane_meets};
use horizon_ui::theme::Tone;
use horizon_ui::units::Unit;
use horizon_ui::view::{Parts, Rows, Said};

use super::super::document::{number, unquote};
use super::super::file_editor::{ProjectSave, ProjectTask, save_confirmed_project_copy, save_project_file};
use super::super::prefabs::parse_tint;
use super::Wearer;
use super::desk::{HairButtons, HairOverlay, is_plain};
use super::page::{GuideHandle, HandleKind, HintGuide, Look, PageModel, Side};

const TOOL: &str = "tool";
const HISTORY: &str = "history";
const TIP: &str = "tip";
const PAGE: &str = "brush";

const RADIUS: &str = "radius";
const STRENGTH: &str = "strength";
const FALLOFF: &str = "falloff";
const KEEP_LENGTH: &str = "keep-length";
const UNEVEN_ENDS: &str = "uneven-ends";
const DEFAULT_UNEVEN_ENDS: f32 = 0.2;
const REGION_PICK: [&str; 5] = ["region-fringe", "region-crown", "region-sides", "region-nape", "region-tail"];
const CLEAR_REFERENCE: &str = "clear-reference";
const REFERENCE_OPACITY: &str = "reference-opacity";
const DEFAULT_REFERENCE_OPACITY: f32 = 0.6;
const HINTS: [(HairHint, &str, &str); 3] = [
    (HairHint::Skin, "show-skin", "fix-skin"),
    (HairHint::Clothes, "show-clothes", "fix-clothes"),
    (HairHint::Hairline, "show-hairline", "fix-hairline"),
];
const LENGTH: &str = "region-length";
const DENSITY: &str = "region-density";
const REGION_MAPS: [(&str, &str, GuideMap); 3] = [("region-clump", "Clumping", GuideMap::Clump), ("region-wave", "Wave", GuideMap::Wave), ("region-frizz", "Frizz", GuideMap::Frizz)];
const REGION_FIELDS: [[&str; 2]; 5] = [
    ["fringe-length", "fringe-density"],
    ["crown-length", "crown-density"],
    ["sides-length", "sides-density"],
    ["nape-length", "nape-density"],
    ["tail-length", "tail-density"],
];
const REGION_NAMES: [&str; 5] = ["Fringe", "Crown", "Sides", "Nape", "Tail"];

fn grouped(number: usize) -> String {
    let mut text = number.to_string();
    let mut at = text.len();
    while at > 3 {
        at -= 3;
        text.insert(at, ',');
    }
    text
}
/// The least and the most of each. The radius is in meters, the others are shares.
const RADII: [f64; 2] = [0.005, 0.1];
const STRENGTHS: [f64; 2] = [0.05, 1.0];
const FALLOFFS: [f64; 2] = [0.0, 1.0];
/// How much one press of a bracket changes the radius.
const LARGER: f32 = 1.2;

const TOOLS: [(HairTool, &str, &str, Icon); 9] = [
    (HairTool::Comb, "Comb", "Turns hair along the drag. Keep length locks the guide lengths.", Icon::HAIR_COMB),
    (HairTool::Cut, "Cut", "Cuts through the hair inside the brush.", Icon::HAIR_CUT),
    (HairTool::Grow, "Grow", "Lengthens the hair along its guide. Hold Ctrl to shorten it gradually.", Icon::HAIR_GROW),
    (HairTool::Thicken, "Thicken", "Increases the density of hair at the roots. Hold Ctrl to thin it.", Icon::HAIR_THICKEN),
    (HairTool::ThinOut, "Thin Out", "Reduces density at the roots. Hold Ctrl to thicken it.", Icon::HAIR_THIN),
    (HairTool::Clump, "Clump", "Paint how strongly the strands gather together. Hold Ctrl to reduce the painted amount.", Icon::HAIR_CLUMP),
    (HairTool::Wave, "Wave", "Paint longer bends into the strands. Hold Ctrl to reduce the painted amount.", Icon::HAIR_WAVE),
    (HairTool::Frizz, "Frizz", "Paint small irregular bends. Hold Ctrl to reduce the painted amount.", Icon::HAIR_FRIZZ),
    (HairTool::Smooth, "Smooth", "Smooths guide bends. Hold Shift to smooth with any brush.", Icon::HAIR_SMOOTH),
];

/// A stroke that is being made, on the plane that goes through its first place and faces the camera. Places are those of the model.
struct Held {
    tool: HairTool,
    reverse: bool,
    root: Option<u32>,
    last: Vec3,
    ahead: Vec3,
    pose: Affine3A,
    direction: Vec3,
}

#[derive(Clone, Copy)]
struct Over {
    place: Vec3,
    root: Option<u32>,
    ahead: Vec3,
    pose: Affine3A,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ControlTool {
    Guide,
    Parting,
    Tie,
}

impl ControlTool {
    fn icon(self) -> Icon {
        match self {
            Self::Guide => Icon::HAIR_HANDLES,
            Self::Parting => Icon::HAIR_PART,
            Self::Tie => Icon::HAIR_TIE,
        }
    }
}

const CONTROLS: [(ControlTool, &str, &str); 3] = [
    (ControlTool::Guide, "Handles", "H"),
    (ControlTool::Parting, "Parting Line", "P"),
    (ControlTool::Tie, "Hair Tie", "T"),
];

enum PartingDrag {
    Draw { line: usize, path: Vec<Vec3> },
    Move { line: usize, point: usize },
}

struct TieDrag {
    index: usize,
    strand: StrandAt,
    pose: Affine3A,
    ring: HairRing,
    offset: Vec3,
}

struct HandleDrag {
    chosen: GuideHandle,
    pose: Affine3A,
    offset: Vec3,
}

struct RegionDrag {
    region: HairRegion,
    plane: Vec3,
    ahead: Vec3,
    length: f32,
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

enum Write {
    Here { disk: Option<u64>, other: Option<Option<u64>> },
    Copy(PathBuf),
}

enum Written {
    Here(u64),
    Changed(Option<u64>),
    Copy(PathBuf),
}

struct Saving {
    task: ProjectTask<(Open, Result<Written, String>)>,
    style: Arc<HairStyle>,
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
    /// The notice belongs to the file being read and is shown only when the read succeeds.
    read_notice: Option<String>,
    /// A watcher notification came in while the read was still under way.
    check_again: bool,
    checking: Option<Receiver<Result<Option<u64>, String>>>,
    saving: Option<Saving>,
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
    region: Option<HairRegion>,
    hides_regions: bool,
    shows_guides: bool,
    region_drag: Option<RegionDrag>,
    region_number: Option<(HairRegion, &'static str)>,
    control: Option<ControlTool>,
    parting_drag: Option<PartingDrag>,
    selected_parting: Option<usize>,
    tie_drag: Option<TieDrag>,
    selected_tie: Option<usize>,
    handle_strand: Option<u32>,
    handle_index: Option<usize>,
    handle_drag: Option<HandleDrag>,
    view_stats: (u32, Option<u32>),
    timing: Option<f32>,
    stats_at: Option<Instant>,
    hint_style: Option<Arc<HairStyle>>,
    hints: [Vec<HairHintMark>; 3],
    shown_hint: Option<usize>,
    worn: Vec<Arc<GarmentFile>>,
    checked_clothing: bool,
    clothing: Option<HeadField>,
    checks_clothing: Option<Receiver<Result<HeadField, String>>>,
    reference: Option<(String, Image)>,
    reference_opacity: f32,
    reads_reference: Option<Receiver<Result<(String, Image), String>>>,
    /// Where the pointer is on the hair, and the way the camera looks there.
    over: Option<Over>,
    /// How the hair of the selected entity looks, without what makes it longer or thinner than its file says.
    look: Hair3D,
    /// The selected entity's hair. It waits while the current file has edits to keep.
    wanted: Option<Hair3D>,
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
fn fingerprint(root: &Path, file: &str) -> Result<Option<u64>, String> {
    match FolderFiles::in_project(root, file).and_then(|files| files.read(file)) {
        Ok(bytes) => Ok(Some(of_bytes(&bytes))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Can't read {file}: {error}")),
    }
}
fn of_bytes(bytes: &[u8]) -> u64 {
    BuildHasherDefault::<DefaultHasher>::default().hash_one(bytes)
}

impl HairPage {
    pub fn new(root: PathBuf, model: &str) -> Self {
        let brush = Brush { uneven_ends: DEFAULT_UNEVEN_ENDS, ..Brush::default() };
        let mut own = Self { root, model: model.to_owned(), brush, reference_opacity: DEFAULT_REFERENCE_OPACITY, ..Self::default() };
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
            let read = HairEdit::open_with_source(&folder, &model, &file)
                .map(|(edit, source)| (edit, Some(of_bytes(&source))));
            drop(send.send(read));
        };
        if let Err(error) = std::thread::Builder::new().name("hair".into()).spawn(read) {
            drop(failed.send(Err(format!("Can't start a thread to read {}: {error}", self.file))));
        }
        (self.reads, self.is_read) = (Some(receive), true);
        (self.open, self.held, self.over, self.other, self.wrong) = (None, None, None, None, None);
        self.read_notice = None;
        self.reset_clothing_check();
        self.hints = Default::default();
        self.shown_hint = None;
        self.region_drag = None;
        self.region_number = None;
        self.handle_drag = None;
        self.parting_drag = None;
        self.selected_parting = None;
        self.tie_drag = None;
        self.selected_tie = None;
        self.handle_strand = None;
        self.handle_index = None;
        self.check_again = false;
        self.checking = None;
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
        }).or_else(|| self.saving.as_ref().map(|saving| &saving.style))
    }

    fn has_changes(&self) -> bool {
        self.saving.is_some() || self.open.as_ref().is_some_and(Open::is_changed)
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
        let brush = CONTROLS.iter().find_map(|&(tool, name, _)| (self.control == Some(tool)).then_some(name))
            .unwrap_or_else(|| self.tool.name());
        let mut blocks = vec![
            Block::section(brush),
            row(RADIUS, "Radius", self.brush.radius, usual.radius, RADII, 0.005, Unit::CENTIMETRES),
        ];
        if self.control.is_none() || self.control == Some(ControlTool::Guide) {
            blocks.extend([
                row(STRENGTH, "Strength", self.brush.strength, usual.strength, STRENGTHS, 0.05, Unit::PERCENT),
                row(FALLOFF, "Falloff", self.brush.falloff, usual.falloff, FALLOFFS, 0.05, Unit::PERCENT),
            ]);
        }
        if self.control.is_none() && matches!(self.tool, HairTool::Comb | HairTool::Smooth) {
            blocks.push(Block::Row(PageRow::new(KEEP_LENGTH, "Keep length", Holds::Switch(self.brush.keeps_length))));
        }
        if self.control.is_none() && self.tool == HairTool::Cut {
            blocks.push(row(UNEVEN_ENDS, "Uneven Ends", self.brush.uneven_ends, DEFAULT_UNEVEN_ENDS, [0.0, 1.0], 0.01, Unit::PERCENT));
        }
        if let Some(open) = &self.open {
            let field = |id, name: String, value, high, unit, has_slider| PageRow::new(id, name, Holds::Number {
                value: f64::from(value),
                range: [0.0, high],
                step: 0.05,
                unit,
                has_slider,
                is_whole: false,
            });
            let multiple = Unit::times("\u{d7}", 1.0);
            let columns = ["Length", "Density"];
            let highs = [f64::from(LONGEST), f64::from(u8::MAX) / f64::from(DENSE)];
            let rows = HairRegion::ALL.into_iter().map(|region| {
                let at = region as usize;
                let amounts = open.edit.region_amounts(region);
                let pick = Tool::choice(REGION_PICK[at], region.name(), self.region == Some(region))
                    .with_swatch(Theme::preview_group(at).0).off(amounts.is_none());
                let fields = std::array::from_fn(|col| {
                    let name = format!("{} {}", region.name(), columns[col].to_lowercase());
                    if let Some((length, density)) = amounts {
                        field(REGION_FIELDS[at][col], name, [length, density][col], highs[col], multiple, false)
                    } else {
                        PageRow::value(name, "\u{2013}")
                    }
                });
                (pick, fields)
            }).collect();
            blocks.push(Block::Fields { title: "Regions".into(), columns, rows });
            if let Some((region, (length, density))) = self.region.and_then(|region| Some((region, open.edit.region_amounts(region)?))) {
                blocks.push(Block::section(region.name()));
                blocks.push(Block::Row(field(LENGTH, "Length".into(), length, highs[0], multiple, true)));
                blocks.push(Block::Row(field(DENSITY, "Density".into(), density, highs[1], multiple, true)));
                for (id, name, map) in REGION_MAPS {
                    if let Some(value) = open.edit.region_map(region, map) {
                        blocks.push(Block::Row(field(id, name.into(), value, 1.0, Unit::times("", 1.0), true)));
                    }
                }
            }
        }
        if self.hints.iter().any(|marks| !marks.is_empty()) {
            blocks.push(Block::section("Hints"));
            for (index, ((kind, show, fix), marks)) in HINTS.into_iter().zip(&self.hints).enumerate() {
                if marks.is_empty() {
                    continue;
                }
                let count = marks.len();
                let guides = if count == 1 { "guide" } else { "guides" };
                let count = grouped(count);
                let name = match kind {
                    HairHint::Skin => format!("Inside scalp · {count} {guides}"),
                    HairHint::Clothes => format!("Inside clothing · {count} {guides}"),
                    HairHint::Hairline => format!("Sparse hairline · {count} {guides}"),
                };
                blocks.push(Block::words(name));
                let visibility = if self.shown_hint == Some(index) { "Hide" } else { "Show" };
                blocks.push(Block::Tools(vec![Tool::new(show, visibility), Tool::new(fix, "Fix")]));
            }
        }
        if let Some(open) = &self.open {
            let groom = open.edit.groom();
            blocks.push(Block::section("Hair"));
            blocks.push(Block::Row(PageRow::value("Strands", grouped(groom.strands() as usize))
                .tipped("Count in the groom file. Distant views draw fewer strands.")));
            blocks.push(Block::Row(PageRow::value("Guides", grouped(open.edit.style().marks.len()))));
            blocks.push(Block::Row(PageRow::value("Material", groom.slot.as_str())));
        }
        blocks.push(Block::section("Reference"));
        if self.reads_reference.is_some() {
            blocks.push(Block::Row(PageRow::value("Image", "Loading…")));
        } else if let Some((name, _)) = &self.reference {
            blocks.push(Block::Row(PageRow::value("Image", name.as_str())));
            blocks.push(Block::Row(PageRow::new(REFERENCE_OPACITY, "Opacity", Holds::Number {
                value: f64::from(self.reference_opacity),
                range: [0.0, 1.0],
                step: 0.01,
                unit: Unit::PERCENT,
                has_slider: true,
                is_whole: false,
            })));
            blocks.push(Block::Tools(vec![Tool::new(CLEAR_REFERENCE, "Remove")]));
        } else {
            blocks.push(Block::quiet("Drop an image onto the viewport"));
        }
        horizon_ui::details::Page { blocks, is_small: true, ..horizon_ui::details::Page::new(self.file.as_str(), self.title(), self.file.as_str()) }
    }

    fn reset_clothing_check(&mut self) {
        self.clothing = None;
        self.checks_clothing = None;
        self.checked_clothing = false;
        self.hint_style = None;
        self.hints[1].clear();
        if self.shown_hint == Some(1) {
            self.shown_hint = None;
        }
        self.revision += 1;
    }

    fn poll_hints(&mut self) {
        if let Some(result) = self.checks_clothing.as_ref().map(Receiver::try_recv)
            && !matches!(result, Err(TryRecvError::Empty))
        {
            self.checks_clothing = None;
            self.hint_style = None;
            match result {
                Ok(Ok(clothes)) => self.clothing = Some(clothes),
                Ok(Err(error)) => self.say(error, true),
                Err(_) => self.say("The clothing check stopped before it finished", true),
            }
        }
        if self.held.is_some() || self.region_drag.is_some() || self.handle_drag.is_some()
            || self.region_number.is_some() || self.parting_drag.is_some() || self.tie_drag.is_some()
        {
            return;
        }
        let Some(open) = &self.open else { return };
        if !self.checked_clothing && !self.worn.is_empty() {
            let (send, results) = channel();
            let root = self.root.clone();
            let groom = open.edit.groom().clone();
            let worn: Vec<_> = self.worn.iter().map(|file| (**file).clone()).collect();
            let worker = std::thread::Builder::new().name("hair and clothing".into()).spawn(move || {
                let _ = send.send(HairEdit::clothing_field(&root, &groom, &worn));
            });
            self.checked_clothing = true;
            match worker {
                Ok(_) => self.checks_clothing = Some(results),
                Err(error) => self.say(format!("Can't check hair against clothing: {error}"), true),
            }
            return;
        }
        let style = open.edit.style();
        if self.hint_style.as_ref().is_some_and(|before| Arc::ptr_eq(before, style)) {
            return;
        }
        self.hint_style = Some(style.clone());
        self.hints = HINTS.map(|(hint, ..)| open.edit.hints(hint, self.clothing.as_ref()));
        self.shown_hint = self.shown_hint.filter(|&index| !self.hints[index].is_empty());
        self.revision += 1;
    }

    fn use_hint(&mut self, id: &str) {
        let Some((index, (hint, show, _))) = HINTS.into_iter().enumerate()
            .find(|(_, (_, show, fix))| id == *show || id == *fix)
        else { return };
        if self.hints[index].is_empty() {
            return;
        }
        self.let_go(false);
        self.shows_saved = false;
        if id == show {
            self.shown_hint = (self.shown_hint != Some(index)).then_some(index);
            self.revision += 1;
        } else if let Some(open) = &mut self.open {
            let changed = open.edit.fix_hint(hint, self.clothing.as_ref());
            self.shown_hint = Some(index);
            if changed {
                if self.is_back && !open.edit.can_redo() {
                    (self.aside, self.is_back) = (None, false);
                }
                self.poll_hints();
            }
            if self.hints[index].is_empty() {
                self.said = None;
            } else {
                self.say("Adjust the highlighted guides by hand", false);
            }
        }
    }

    fn set(&mut self, id: &str, value: f64) {
        let (own, [low, high]) = match id {
            RADIUS => (&mut self.brush.radius, RADII),
            STRENGTH => (&mut self.brush.strength, STRENGTHS),
            FALLOFF => (&mut self.brush.falloff, FALLOFFS),
            UNEVEN_ENDS => (&mut self.brush.uneven_ends, [0.0, 1.0]),
            _ => return,
        };
        if !value.is_nan() {
            *own = value.clamp(low, high) as f32;
            self.revision += 1;
        }
    }

    fn choose_region(&mut self, region: HairRegion) {
        if self.region != Some(region) {
            self.finish_number(true);
            self.region = Some(region);
            self.revision += 1;
        }
    }

    fn begin_region_number(&mut self, id: &'static str, name: &str) -> Option<HairRegion> {
        let region = self.region?;
        let number = (region, id);
        if self.region_number != Some(number) {
            self.let_go(true);
            self.region_number = Some(number);
        }
        if let Some(open) = &mut self.open {
            open.edit.begin_named_stroke(format!("{name} in {}", region.name()));
        }
        Some(region)
    }

    fn adjust_region(&mut self, length: Option<f32>, density: Option<f32>) {
        let (id, name) = if length.is_some() { (LENGTH, "Length") } else { (DENSITY, "Density") };
        if let Some(region) = self.begin_region_number(id, name) && let Some(open) = &mut self.open {
            self.revision += u64::from(open.edit.set_region(region, length, density));
        }
    }

    fn view_stats_text(&self) -> Option<String> {
        let all = self.open.as_ref()?.edit.groom().strands();
        let (strands, time) = self.view_stats;
        let mut text = if strands == all {
            format!("{} strands drawn", grouped(strands as usize))
        } else {
            format!("{} of {} strands drawn", grouped(strands as usize), grouped(all as usize))
        };
        if let Some(tenths) = time {
            text.push_str(&format!(" \u{b7} {:.1} ms GPU", tenths as f32 / 10.0));
        }
        Some(text)
    }

    fn visible_guides(&self, region: Option<HairRegion>) -> Vec<HairRegionPoint> {
        let Some(open) = &self.open else { return Vec::new() };
        if self.shows_saved {
            open.edit.region_points_in(open.edit.saved_style(), region)
        } else {
            open.edit.region_points(region)
        }
    }

    fn choose_tool(&mut self, index: usize) -> bool {
        if self.open.is_none() || index >= TOOLS.len() + CONTROLS.len() {
            return false;
        }
        self.control = index.checked_sub(TOOLS.len()).and_then(|index| CONTROLS.get(index)).map(|(control, ..)| *control);
        if let Some((tool, ..)) = TOOLS.get(index) {
            self.tool = *tool;
        }
        self.said = None;
        self.revision += 1;
        true
    }

    fn handle_options(&self, strand: u32) -> Vec<GuideHandle> {
        let Some((guide, handles)) = self.open.as_ref().and_then(|open| open.edit.strand_handles(strand)) else { return vec![] };
        handles.map(|(index, strand, place)| GuideHandle { kind: HandleKind::Guide(guide), index, strand, place, selected: self.handle_index == Some(index) }).collect()
    }

    fn grab_handle(&mut self, look: &Look) -> bool {
        let handle = look.handle.or_else(|| {
            let hit = look.strand?;
            let chosen = self.handle_options(hit.at.number).into_iter().min_by(|a, b| {
                (a.strand.along - hit.at.along).abs().total_cmp(&(b.strand.along - hit.at.along).abs())
            })?;
            Some((chosen, hit.pose))
        });
        let Some((chosen, pose)) = handle else { return false };
        let anchor = pose.transform_point3(chosen.place);
        let Some(at) = plane_meets(look.ray, anchor, look.ahead) else { return false };
        let offset = pose.inverse().transform_point3(at) - chosen.place;
        self.handle_strand = Some(chosen.strand.number);
        self.handle_index = Some(chosen.index);
        self.handle_drag = Some(HandleDrag { chosen, pose, offset });
        self.over = None;
        self.said = None;
        self.revision += 1;
        true
    }

    fn parting_handles(&self) -> Vec<GuideHandle> {
        let Some(open) = &self.open else { return vec![] };
        let lines = &open.edit.style().partings;
        let Some(line) = self.selected_parting.or_else(|| lines.len().checked_sub(1)) else { return vec![] };
        let Some(controls) = lines.get(line) else { return vec![] };
        controls.points.iter().copied().enumerate().filter_map(|(index, place)| {
            let strand = open.edit.scalp_strand(place)?;
            let selected = matches!(self.parting_drag, Some(PartingDrag::Move { line: current, point }) if current == line && point == index);
            Some(GuideHandle { kind: HandleKind::Parting(line), index, strand, place, selected })
        }).collect()
    }

    fn grab_parting(&mut self, look: &Look) -> bool {
        let Some(open) = &mut self.open else { return false };
        if let Some((GuideHandle { kind: HandleKind::Parting(line), index, .. }, _)) = look.handle {
            self.selected_parting = Some(line);
            self.parting_drag = Some(PartingDrag::Move { line, point: index });
        } else {
            let Some(root) = look.strand.and_then(|hit| open.edit.strand_root(hit.at.number)) else { return false };
            let line = open.edit.style().partings.len();
            if line >= MOST_PARTINGS {
                self.say("Select one of the existing parting points to move it", false);
                return false;
            }
            self.selected_parting = Some(line);
            self.parting_drag = Some(PartingDrag::Draw { line, path: vec![root] });
        }
        self.over = None;
        self.said = None;
        open.edit.begin_named_stroke("Parting Line");
        self.revision += 1;
        true
    }

    fn drag_parting(&mut self, look: &Look) {
        let Some((open, drag)) = self.open.as_mut().zip(self.parting_drag.as_mut()) else { return };
        let Some(root) = look.strand.and_then(|hit| open.edit.strand_root(hit.at.number)) else { return };
        let (line, controls, reach) = match drag {
            PartingDrag::Draw { line, path } => {
                if path.len() >= 96 || path.last().is_some_and(|last| last.distance(root) < 0.004) {
                    return;
                }
                path.push(root);
                (*line, parting_controls(path), 0.06)
            }
            PartingDrag::Move { line, point } => {
                let Some(old) = open.edit.style().partings.get(*line) else { return };
                let mut controls = old.points.clone();
                controls[*point] = root;
                (*line, controls, old.reach)
            }
        };
        self.revision += u64::from(open.edit.set_parting(line, controls, reach));
    }

    fn tie_number(&self) -> Option<usize> {
        let open = self.open.as_ref()?;
        self.selected_tie.or_else(|| open.edit.style().rings.len().checked_sub(1))
    }

    fn grab_tie(&mut self, look: &Look) -> bool {
        let Some(open) = &mut self.open else { return false };
        let (index, strand, pose, ring, is_new) = if let Some((handle, pose)) = look.handle
            && let HandleKind::Tie(index) = handle.kind
        {
            let Some(&ring) = open.edit.style().rings.get(index) else { return false };
            (index, handle.strand, pose, ring, false)
        } else {
            let Some(hit) = look.strand else { return false };
            let index = open.edit.style().rings.len();
            if index >= MOST_RINGS {
                self.say("Drag an existing hair tie to tighten it", false);
                return false;
            }
            let Some(ring) = open.edit.ring_at_strand(hit.at) else { return false };
            (index, hit.at, hit.pose, ring, true)
        };
        let center = pose.transform_point3(ring.middle);
        let Some(at) = plane_meets(look.ray, center, look.ahead) else { return false };
        let offset = pose.inverse().transform_vector3(at - center);
        open.edit.begin_named_stroke("Hair Tie");
        if is_new && !open.edit.set_ring(index, ring) {
            open.edit.cancel_stroke();
            self.say("Choose a section of hair with room for the tie", false);
            return false;
        }
        self.selected_tie = Some(index);
        let strand = open.edit.ring_strand(index).unwrap_or(strand);
        self.tie_drag = Some(TieDrag { index, strand, pose, ring, offset });
        self.over = None;
        self.said = None;
        self.revision += 1;
        true
    }

    fn drag_tie(&mut self, look: &Look) {
        let Some((open, drag)) = self.open.as_mut().zip(self.tie_drag.as_ref()) else { return };
        let pose = look.held_pose.unwrap_or(drag.pose);
        let center = pose.transform_point3(drag.ring.middle);
        let Some(at) = plane_meets(look.ray, center, look.ahead) else { return };
        let shift = at - center - pose.transform_vector3(drag.offset);
        let right = look.ahead.cross(Vec3::Y).normalize_or(Vec3::X);
        let radius = (drag.ring.radius + 0.75 * shift.dot(right)).clamp(0.008, 0.055);
        let ring = HairRing { radius, ..drag.ring };
        self.revision += u64::from(open.edit.set_ring(drag.index, ring));
    }

    // ---- Strokes

    fn see(&mut self, look: Option<&Look>) {
        self.over = look.and_then(|look| self.over_at(look, self.tool));
    }

    fn over_at(&self, look: &Look, tool: HairTool) -> Option<Over> {
        let open = self.open.as_ref()?;
        let (place, pose, root) = if look.pick_strands {
            let hit = look.strand?;
            if matches!(tool, HairTool::Thicken | HairTool::ThinOut) {
                let (guide, place) = open.edit.strand_root_of(hit.at.number)?;
                (place, hit.root_pose, Some(guide))
            } else {
                let place = open.edit.guide_at_strand(hit.at.number, hit.at.along)?.place;
                // The visible strand can be offset from its guide by clumping or its pose.
                let mut pose = hit.pose;
                pose.translation = (hit.position - pose.transform_vector3(place)).into();
                (place, pose, None)
            }
        } else {
            let back = look.model.inverse();
            let picked = open.edit.pick(back.transform_point3(look.ray.0), back.transform_vector3(look.ray.1))?;
            if matches!(tool, HairTool::Thicken | HairTool::ThinOut) {
                let place = open.edit.style().places[picked.guide as usize * open.edit.groom().points as usize];
                (place, look.model, Some(picked.guide))
            } else {
                (picked.place, look.model, None)
            }
        };
        let ahead = pose.inverse().transform_vector3(look.ahead).normalize_or(Vec3::NEG_Z);
        Some(Over { place, ahead, pose, root })
    }

    fn go_to(&mut self, over: Over) {
        let (Some(held), Some(open)) = (&mut self.held, &mut self.open) else { return };
        let jumps = over.root.is_some() && over.root != held.root && held.last.distance(over.place) > self.brush.radius * 0.5;
        if jumps {
            held.direction = Vec3::ZERO;
        } else {
            let moved = over.place - held.last;
            let across = moved - over.ahead * moved.dot(over.ahead);
            if across.length_squared() > 1.0e-8 {
                held.direction = across.normalize();
            }
            let changed = if held.tool == HairTool::Cut {
                open.edit.cut_through(&self.brush, held.last, over.place, held.ahead)
            } else {
                open.edit.stroke_with_reverse(held.tool, &self.brush, held.last, over.place, held.reverse)
            };
            self.revision += u64::from(changed);
        }
        (held.last, held.root) = (over.place, over.root);
    }

    /// The ring of the brush in the world, facing the camera.
    fn rings(&self, theme: &Theme) -> Vec<Shape> {
        let Some(Over { place: middle, ahead, pose, .. }) = self.over else { return vec![] };
        let (x, y) = ahead.any_orthonormal_pair();
        let ink = if self.held.as_ref().map_or(self.tool, |held| held.tool) == HairTool::Cut { theme.danger } else { theme.accent };
        let at = |place: Vec3, is_mirrored| pose.transform_point3(if is_mirrored { place.with_x(-place.x) } else { place });
        let ring_point = |step: usize, mirrored| {
            let (sin, cos) = (step as f32 * std::f32::consts::TAU / 48.0).sin_cos();
            let ring = middle + (x * cos + y * sin) * self.brush.radius;
            // Both rings face the viewport. Only the cursor's center is reflected.
            let center = if mirrored { middle.with_x(-middle.x) } else { middle };
            pose.transform_point3(center + ring - middle)
        };
        let mirrored_middle = middle.with_x(-middle.x);
        let mirrors = self.brush.is_mirrored && (mirrored_middle - middle).cross(ahead).length() > self.brush.radius * 0.3;
        let places = (0..48).map(|step| ring_point(step, false)).collect();
        let mut shapes = vec![Shape::new(Form::Line { places, is_closed: true }).lined(2.0, ink)];
        if mirrors {
            for start in (0..48).step_by(6) {
                let places = (start..=start + 3).map(|step| ring_point(step, true)).collect();
                shapes.push(Shape::new(Form::Line { places, is_closed: false }).lined(1.3, ink));
            }
        }
        let direction = self.held.as_ref().map(|held| held.direction).filter(|way| *way != Vec3::ZERO);
        for mirrored in [false, true].into_iter().take(if mirrors { 2 } else { 1 }) {
            if let Some(way) = direction {
                let radius = self.brush.radius;
                let from = middle - way * (radius * 0.16);
                let to = middle + way * (radius * 0.8);
                let across = ahead.cross(way).normalize_or_zero() * (radius * 0.18);
                let side = at(to + across, mirrored) - at(to, mirrored);
                shapes.push(Shape::new(Form::Arrow { from: at(from, mirrored), to: at(to, mirrored), side })
                    .lined(if mirrored { 1.0 } else { 2.0 }, ink));
            }
        }
        shapes
    }

    // ---- The file

    fn write(&mut self, action: Write) -> Result<(), String> {
        if self.saving.is_some() {
            return Ok(());
        }
        let Some(open) = self.open.take() else {
            return Err("There is no groom to save".into());
        };
        let style = open.edit.style().clone();
        let (root, file) = (self.root.clone(), self.file.clone());
        let mut task = ProjectTask::default();
        let started = task.start_with(open, move |mut open| {
            let bytes = open.edit.file();
            let result = match action {
                Write::Here { disk, other } => save_project_file(&root, Path::new(&file), &bytes, |source| {
                    let now = source.map(of_bytes);
                    now == disk || other == Some(now)
                }).map(|saved| match saved {
                    ProjectSave::Written => Written::Here(of_bytes(&bytes)),
                    ProjectSave::Changed(source) => Written::Changed(source.as_deref().map(of_bytes)),
                }),
                Write::Copy(target) => save_confirmed_project_copy(&root, &target, &bytes).map(|()| Written::Copy(target)),
            };
            (open, result)
        });
        if let Err((open, why)) = started {
            self.open = Some(open);
            return Err(why);
        }
        self.check_again |= self.checking.take().is_some();
        self.saving = Some(Saving { task, style });
        self.shows_saved = false;
        self.say(format!("Saving {}\u{2026}", self.title()), false);
        Ok(())
    }

    fn finish_write(&mut self, until: Option<Instant>) -> Option<Result<PathBuf, String>> {
        let result = self.saving.as_mut()?.task.finish(until)?;
        let (open, result) = match result {
            Ok(result) => result,
            Err(why) => {
                self.saving = None;
                self.say(why.clone(), true);
                return Some(Err(why));
            }
        };
        self.saving = None;
        self.open = Some(open);
        let completed = match result {
            Ok(Written::Here(disk)) => {
                if let Some(open) = &mut self.open {
                    open.edit.was_saved();
                    open.is_apart = false;
                }
                if let Some(aside) = &mut self.aside {
                    aside.is_apart = true;
                }
                (self.disk, self.other, self.asks) = (Some(disk), None, false);
                self.say(format!("Saved {}", self.file), false);
                Some(Ok(self.path()))
            }
            Ok(Written::Changed(now)) => {
                self.ask(now);
                None
            },
            Ok(Written::Copy(target)) => {
                if let Some(open) = &mut self.open {
                    open.edit.was_saved();
                }
                self.take_other_file();
                self.read_notice = Some(format!("Saved {}", target.display()));
                Some(Ok(target))
            }
            Err(why) => {
                self.say(why.clone(), true);
                Some(Err(why))
            }
        };
        if std::mem::take(&mut self.check_again) {
            self.files_changed(&[]);
        }
        completed
    }

    fn check_disk(&mut self) {
        if self.reads.is_some() || self.saving.is_some() || self.checking.is_some() {
            self.check_again = true;
            return;
        }
        let (send, receive) = channel();
        let (root, file) = (self.root.clone(), self.file.clone());
        match std::thread::Builder::new().name("hair-check".into()).spawn(move || drop(send.send(fingerprint(&root, &file)))) {
            Ok(_) => self.checking = Some(receive),
            Err(error) => self.say(format!("Can't check {}: {error}", self.file), true),
        }
    }

    fn finish_check(&mut self) {
        let Some(result) = self.checking.as_ref().map(Receiver::try_recv) else { return };
        let result = match result {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(format!("Can't check {}", self.file)),
        };
        self.checking = None;
        match result {
            Ok(now) if self.open.is_some() && now == self.disk => (self.other, self.asks) = (None, false),
            Ok(None) if self.wrong.is_some() => {}
            Ok(_) if !self.has_changes() => self.reload(),
            Ok(now) if self.other == Some(now) => {}
            Ok(now) => self.ask(now),
            Err(why) => self.say(why, true),
        }
        if std::mem::take(&mut self.check_again) {
            self.check_disk();
        }
    }

    fn take_other_file(&mut self) {
        let mine = self.open.take();
        self.reload();
        (self.aside, self.is_back) = (mine.map(|open| Open { is_apart: true, ..open }), false);
    }

    fn ask(&mut self, now: Option<u64>) {
        let what = if now.is_none() { "deleted" } else { "changed" };
        self.say(format!("{} was {what} by another program. Choose which version to keep before saving.", self.file), true);
        (self.other, self.asks) = (Some(now), true);
    }

    fn reload(&mut self) {
        self.read();
        self.read_notice = Some(format!("Reloaded {}, changed by another program", self.file));
    }

    fn follow_wearer(&mut self) {
        let Some(look) = &self.wanted else { return };
        let file = look.groom.as_str();
        let changes_file = !file.is_empty() && file != self.file;
        if changes_file && (self.held.is_some() || self.region_drag.is_some() || self.handle_drag.is_some() || self.has_changes() || self.aside.as_ref().is_some_and(|aside| aside.edit.is_changed())) {
            return;
        }
        if changes_file {
            self.file = file.to_owned();
            (self.aside, self.is_back, self.said) = (None, false, None);
            self.region = None;
            if self.is_read {
                self.read();
            }
        }
        if let Some(look) = self.wanted.take().filter(|look| *look != self.look) {
            self.look = look;
            self.revision += 1;
        }
    }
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
                let mut lines: Vec<_> = TOOLS.iter().enumerate().map(|(index, (_, name, _, icon))| ListLine {
                    sign: Some(LineSign::Icon(*icon, Ink::Tone(Tone::Neutral))),
                    name: (*name).to_owned(),
                    says: (index < 8).then(|| ((index + 1).to_string(), Tone::Neutral)).into_iter().collect(),
                    is_quiet: self.open.is_none(),
                    ..ListLine::default()
                }).collect();
                lines.extend(CONTROLS.iter().map(|(control, name, key)| ListLine {
                    sign: Some(LineSign::Icon(control.icon(), Ink::Tone(Tone::Neutral))),
                    name: (*name).into(),
                    says: vec![((*key).into(), Tone::Neutral)],
                    is_quiet: self.open.is_none(),
                    ..ListLine::default()
                }));
                let selected = self.control.and_then(|chosen| CONTROLS.iter().position(|(control, ..)| *control == chosen))
                    .map(|index| TOOLS.len() + index).or_else(|| TOOLS.iter().position(|(tool, ..)| *tool == self.tool));
                parts.list(TOOL, Rows::new(Rc::new(lines)).chosen(selected).compact());
                if let Some(open) = &self.open {
                    parts.head("history_head", "History", vec![]);
                    let lines: Vec<_> = std::iter::once(("Start of history", None)).chain(open.edit.history_entries())
                        .map(|(name, amount)| ListLine {
                            name: name.to_owned(),
                            says: amount.into_iter().map(|amount| (amount.to_owned(), Tone::Neutral)).collect(),
                            ..ListLine::default()
                        }).collect();
                    parts.list(HISTORY, Rows::new(Rc::new(lines)).chosen(Some(open.edit.history_position())));
                }
            }
            Side::Cards => {}
            Side::Right => parts.details(PAGE, self.page()),
        }
    }

    fn tip(&self, list: &'static str, line: usize) -> Option<String> {
        if list != TOOL { return None; }
        if line == TOOLS.len() {
            return Some("Drag a point on a guide. The segment lengths stay fixed.".into());
        }
        if line == TOOLS.len() + 1 {
            return Some("Draw a line along the scalp. Drag any of its five points to move it.".into());
        }
        if line == TOOLS.len() + 2 {
            return Some("Click a section of hair to place a tie. Drag left to tighten it.".into());
        }
        TOOLS.get(line).map(|(_, _, tip, _)| (*tip).to_owned())
    }

    fn heard(&mut self, _: Side, part: &'static str, said: Said) {
        match said {
            Said::Chose(Some(index)) if part == TOOL => {
                self.choose_tool(index);
            }
            Said::Chose(Some(step)) if part == HISTORY => {
                self.finish_number(true);
                self.let_go(false);
                if self.open.as_mut().is_some_and(|open| open.edit.go_to_history(step)) {
                    self.shows_saved = false;
                    self.over = None;
                    self.said = None;
                    self.revision += 1;
                }
            }
            Said::Details(DetailsEvent::Pressed(id)) if id == CLEAR_REFERENCE => {
                self.reference = None;
                self.reads_reference = None;
                self.reference_opacity = DEFAULT_REFERENCE_OPACITY;
                self.revision += 1;
            }
            Said::Details(DetailsEvent::Number(id, value))
                if id == REFERENCE_OPACITY && value.is_finite() && self.reference.is_some() =>
            {
                self.reference_opacity = value.clamp(0.0, 1.0) as f32;
                self.revision += 1;
            }
            Said::Details(DetailsEvent::Pressed(id)) => {
                if let Some(index) = REGION_PICK.iter().position(|known| *known == id) {
                    self.choose_region(HairRegion::ALL[index]);
                } else {
                    self.use_hint(&id);
                }
            }
            Said::Details(DetailsEvent::Entered(id) | DetailsEvent::Left(id))
                if id == LENGTH || id == DENSITY || REGION_FIELDS.iter().flatten().any(|known| *known == id)
                    || REGION_MAPS.iter().any(|(known, ..)| *known == id) =>
            {
                self.finish_number(true);
            }
            Said::Details(DetailsEvent::Number(id, value)) if id == LENGTH => self.adjust_region(Some(value as f32), None),
            Said::Details(DetailsEvent::Number(id, value)) if id == DENSITY => self.adjust_region(None, Some(value as f32)),
            Said::Details(DetailsEvent::Number(id, value)) => {
                let field = REGION_FIELDS.iter().enumerate().find_map(|(region, fields)| {
                    fields.iter().position(|known| *known == id).map(|column| (HairRegion::ALL[region], column))
                });
                if let Some((region, column)) = field {
                    self.choose_region(region);
                    self.adjust_region((column == 0).then_some(value as f32), (column == 1).then_some(value as f32));
                } else if let Some((id, name, map)) = REGION_MAPS.into_iter().find(|(known, ..)| *known == id) {
                    if let Some(region) = self.begin_region_number(id, name) && let Some(open) = &mut self.open {
                        self.revision += u64::from(open.edit.set_region_map(region, map, value as f32));
                    }
                } else {
                    self.set(&id, value);
                }
            }
            Said::Details(DetailsEvent::Switched(id, is_on)) if id == KEEP_LENGTH => {
                self.brush.keeps_length = is_on;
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
        if let Some(look) = wearer.and_then(look_of) {
            self.wanted = Some(look);
        }
        self.follow_wearer();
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
        if self.open.is_none() && self.saving.is_none() {
            if let Some(hair) = self.part {
                world.set_enabled(hair, false);
            }
            world.resources.remove::<HairStyles3D>();
            return;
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
        if self.open.is_some() && let Some(control) = self.control {
            let text = match control {
                ControlTool::Guide => "Click the hair to choose a guide. Drag a handle to move it.",
                ControlTool::Parting => "Draw a line along the scalp. Drag a point to move the parting.",
                ControlTool::Tie => "Click a section of hair to place a tie. Drag its center left to tighten it.",
            };
            return (text.into(), false);
        }
        let says = match (&self.wrong, &self.open, self.tool) {
            (Some(_), ..) => return (String::new(), false),
            (_, None, _) => "Loading hair\u{2026}",
            (.., HairTool::Comb) => "Drag over the hair to comb it. Shift smooths, [ and ] change the radius.",
            (.., HairTool::Smooth) => "Drag over the hair to smooth it. [ and ] change the radius.",
            (.., HairTool::Cut) => "Drag across the hair to cut it. [ and ] change the radius.",
            (.., HairTool::Grow) => "Drag over the hair to grow it. [ and ] change the radius.",
            (.., HairTool::Thicken) => "Drag across the roots to thicken them. Ctrl thins them.",
            (.., HairTool::ThinOut) => "Drag across the roots to thin them. Ctrl thickens them.",
            (.., HairTool::Frizz) => "Paint small irregular bends. Hold Ctrl to reduce the painted amount.",
            (.., HairTool::Wave) => "Paint longer bends into the strands. Hold Ctrl to reduce the painted amount.",
            (.., HairTool::Clump) => "Paint how strongly the strands gather together. Hold Ctrl to reduce the painted amount.",
        };
        (says.into(), false)
    }

    fn wraps_status(&self) -> bool { true }

    fn title(&self) -> String {
        self.file.rsplit('/').next().unwrap_or_default().to_owned()
    }

    fn unsaved(&self) -> Vec<PathBuf> {
        if self.has_changes() { vec![self.path()] } else { vec![] }
    }

    fn steps(&self) -> [bool; 2] {
        if self.saving.is_some() {
            return [false; 2];
        }
        let own = self.open.as_ref().map_or([false; 2], |open| [open.edit.can_undo(), open.edit.can_redo()]);
        let aside = self.aside.is_some();
        [own[0] || aside && !self.is_back, own[1] || aside && self.is_back]
    }

    fn history(&mut self, redo: bool) {
        if self.saving.is_some() {
            return;
        }
        self.finish_number(true);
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
        self.said = None;
        self.revision += 1;
    }

    fn save(&mut self) -> Result<(), String> {
        self.let_go(true);
        if !self.has_changes() {
            return Ok(());
        }
        self.write(Write::Here { disk: self.disk, other: None })
    }

    fn saves_pending(&self) -> bool {
        self.saving.is_some()
    }

    fn finished_save(&mut self, until: Option<Instant>) -> Option<Result<PathBuf, String>> {
        self.finish_write(until)
    }

    fn asks(&mut self) -> Vec<PathBuf> {
        self.finish_check();
        if std::mem::take(&mut self.asks) { vec![self.path()] } else { vec![] }
    }

    fn keep_mine(&mut self, _: &Path) -> Result<(), String> {
        self.let_go(true);
        self.write(Write::Here { disk: self.disk, other: self.other })
    }

    fn take_other(&mut self, _: &Path) -> Result<(), String> {
        if self.saving.is_some() {
            return Err("Wait for the groom to finish saving".into());
        }
        self.let_go(true);
        self.take_other_file();
        Ok(())
    }

    fn save_as(&mut self, _: &Path, target: &Path) -> Result<(), String> {
        self.let_go(true);
        self.write(Write::Copy(target.to_owned()))
    }

    fn files_changed(&mut self, files: &[PathBuf]) {
        if self.is_read && (files.is_empty() || files.contains(&self.path())) {
            self.check_disk();
        }
    }

    fn poll(&mut self) -> bool {
        self.finish_check();
        if let Some(result) = self.reads_reference.as_ref().map(Receiver::try_recv)
            && !matches!(result, Err(TryRecvError::Empty))
        {
            self.reads_reference = None;
            match result {
                Ok(Ok(reference)) => self.reference = Some(reference),
                Ok(Err(why)) => self.say(why, true),
                Err(_) => self.say("The reference image could not be read", true),
            }
            self.revision += 1;
        }
        let read = self.reads.as_ref().map(Receiver::try_recv);
        match read {
            Some(Err(TryRecvError::Empty)) | None => {}
            Some(read) => {
                self.reads = None;
                let notice = self.read_notice.take();
                match read.unwrap_or_else(|_| Err(format!("Can't read {}", self.file))) {
                    Ok((edit, disk)) => {
                        (self.open, self.disk) = (Some(Open { edit, is_apart: false }), disk);
                        if let Some(notice) = notice {
                            self.say(notice, false);
                        }
                    }
                    Err(why) => (self.wrong, self.said) = (Some(why), None),
                }
                self.revision += 1;
                if std::mem::take(&mut self.check_again) {
                    self.files_changed(&[]);
                }
            }
        }
        if self.open.as_mut().is_some_and(|open| open.edit.poll()) {
            self.revision += 1;
        }
        self.follow_wearer();
        self.poll_hints();
        self.reads.is_some() || self.checking.is_some() || self.saving.is_some() || self.reads_reference.is_some()
            || self.checks_clothing.is_some() || self.open.as_ref().is_some_and(|open| open.edit.is_shading())
    }

    fn hover(&mut self, look: Option<&Look>) {
        self.see(look.filter(|_| !self.shows_saved && self.control.is_none()));
    }

    fn grab(&mut self, look: &Look, held: Modifiers) -> bool {
        if self.shows_saved { return false; }
        self.finish_number(true);
        if held.alt {
            let Some(hit) = look.strand else { return false };
            let Some(region) = self.open.as_ref().and_then(|open| open.edit.strand_region(hit.at.number)) else { return false };
            let Some((length, _)) = self.open.as_ref().and_then(|open| open.edit.region_amounts(region)) else { return false };
            self.choose_region(region);
            if let Some(open) = &mut self.open {
                open.edit.begin_named_stroke(format!("Length in {}", REGION_NAMES[region as usize]));
            }
            self.over = None;
            self.region_drag = Some(RegionDrag { region, plane: hit.position, ahead: look.ahead, length });
            return true;
        }
        if let Some(control) = self.control {
            return match control {
                ControlTool::Guide => self.grab_handle(look),
                ControlTool::Parting => self.grab_parting(look),
                ControlTool::Tie => self.grab_tie(look),
            };
        }
        let tool = if held.shift { HairTool::Smooth } else { self.tool };
        self.over = self.over_at(look, tool);
        let Some(over) = self.over else { return false };
        self.said = None;
        if let Some(open) = &mut self.open {
            open.edit.begin_region_stroke(tool);
        }
        let Over { place: last, ahead, pose, root } = over;
        self.held = Some(Held { tool, reverse: held.control, last, ahead, pose, root, direction: Vec3::ZERO });
        self.go_to(over);
        true
    }

    fn drag(&mut self, look: &Look) {
        if self.tie_drag.is_some() {
            return self.drag_tie(look);
        }
        if self.parting_drag.is_some() {
            return self.drag_parting(look);
        }
        if let Some(drag) = &self.handle_drag {
            let pose = look.held_pose.unwrap_or(drag.pose);
            if let Some(open) = &mut self.open
                && let Some(world) = plane_meets(look.ray, pose.transform_point3(drag.chosen.place), look.ahead)
            {
                let target = pose.inverse().transform_point3(world) - drag.offset;
                if let HandleKind::Guide(guide) = drag.chosen.kind {
                    self.revision += u64::from(open.edit.move_handle(&self.brush, guide, drag.chosen.index, target));
                }
            }
            return;
        }
        if let Some(drag) = &self.region_drag {
            if let Some(open) = &mut self.open
                && let Some(point) = plane_meets(look.ray, drag.plane, drag.ahead)
            {
                let length = drag.length + (point.y - drag.plane.y) * 4.0;
                self.revision += u64::from(open.edit.set_region(drag.region, Some(length), None));
            }
            return;
        }
        let Some(held) = &self.held else { return };
        let pose = held.pose;
        let back = pose.inverse();
        let ray = (back.transform_point3(look.ray.0), back.transform_vector3(look.ray.1));
        let over = if let Some(over) = self.over_at(look, held.tool) {
            over
        } else {
            if held.root.is_some() {
                self.over = None;
                return;
            }
            let Some(place) = plane_meets(ray, held.last, held.ahead) else { return };
            Over { place, ahead: held.ahead, pose, root: None }
        };
        self.go_to(over);
        if let Some(held) = &mut self.held {
            (held.pose, held.ahead) = (over.pose, over.ahead);
        }
        self.over = Some(over);
    }

    /// The stroke is one step of Undo.
    fn let_go(&mut self, keeps: bool) {
        let was_held = self.held.take().is_some() | self.region_drag.take().is_some() | self.handle_drag.take().is_some()
            | self.region_number.take().is_some() | self.parting_drag.take().is_some() | self.tie_drag.take().is_some();
        let Some(open) = self.open.as_mut().filter(|_| was_held) else { return };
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

    fn finish_number(&mut self, keeps: bool) {
        if self.region_number.is_some() {
            self.let_go(keeps);
        }
    }

    fn key(&mut self, key: Key, held: Modifiers) -> bool {
        if is_plain(held) {
            if let Some(index) = [Key::H, Key::P, Key::T].into_iter().position(|own| own == key) {
                return self.choose_tool(TOOLS.len() + index);
            }
            let keys = [Key::Number1, Key::Number2, Key::Number3, Key::Number4, Key::Number5, Key::Number6, Key::Number7, Key::Number8];
            if let Some(index) = keys.iter().position(|&tool| tool == key) {
                return self.choose_tool(index);
            }
        }
        let radius = match key {
            _ if held.primary() || held.alt => return false,
            Key::LeftBracket => self.brush.radius / LARGER,
            Key::RightBracket => self.brush.radius * LARGER,
            _ => return false,
        };
        self.set(RADIUS, f64::from(radius));
        true
    }

    fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let groom = self.open.as_ref()?.edit.groom();
        let roots = (0..groom.guide_places.len()).step_by(groom.points as usize).map(|point| groom.guide_place(point));
        let (low, high) = roots.fold((Vec3::MAX, Vec3::MIN), |(low, high), root| (low.min(root), high.max(root)));
        if low.cmpgt(high).any() { return None }
        let width = (high.x - low.x).max(0.12);
        let neck = Vec3::new(low.x, high.y - width * 1.7, low.z);
        let room = Vec3::splat(width * 0.14);
        Some((neck - room, high + room))
    }

    fn note(&self) -> Option<String> {
        if self.control.is_some() || self.shows_saved || self.over.is_none() {
            return None;
        }
        let tool = self.held.as_ref().map_or(self.tool, |held| held.tool);
        Some(format!("{} \u{b7} {:.1} cm \u{b7} {:.0}%", tool.name(), self.brush.radius * 100.0, self.brush.strength * 100.0))
    }

    fn hair_view_stats(&mut self, now: Instant, strands: u32, gpu_ms: Option<f32>) -> bool {
        let count_changed = self.view_stats.0 != strands;
        let sample = gpu_ms.filter(|ms| ms.is_finite() && *ms >= 0.0);
        self.timing = sample.map(|ms| self.timing.map_or(ms, |mean| mean + (ms - mean) * 0.2));
        let is_due = self.stats_at.is_none_or(|at| now.saturating_duration_since(at).as_millis() >= 500);
        if count_changed || is_due {
            let next = (strands, self.timing.map(|ms| (ms * 10.0).round() as u32));
            if next != self.view_stats {
                self.view_stats = next;
            }
            self.stats_at = Some(now);
        }
        count_changed
    }

    fn guide_handles(&self) -> Vec<GuideHandle> {
        match self.control.filter(|_| !self.shows_saved) {
            Some(ControlTool::Guide) => self.handle_strand.map_or_else(Vec::new, |strand| self.handle_options(strand)),
            Some(ControlTool::Parting) => self.parting_handles(),
            Some(ControlTool::Tie) => self.hair_tie().zip(self.tie_number()).into_iter().map(|((strand, ring), index)| GuideHandle {
                kind: HandleKind::Tie(index), index: 0, strand, place: ring.middle, selected: self.tie_drag.is_some(),
            }).collect(),
            None => vec![],
        }
    }

    fn parting_path(&self) -> Vec<GuideHandle> {
        if self.control == Some(ControlTool::Parting) && !self.shows_saved {
            self.parting_handles()
        } else {
            vec![]
        }
    }

    fn hair_tie(&self) -> Option<(StrandAt, HairRing)> {
        if self.control != Some(ControlTool::Tie) || self.shows_saved {
            return None;
        }
        let open = self.open.as_ref()?;
        let index = self.tie_number()?;
        Some((open.edit.ring_strand(index)?, *open.edit.style().rings.get(index)?))
    }

    fn held_strand(&self) -> Option<StrandAt> {
        self.handle_drag.as_ref().map(|drag| drag.chosen.strand).or_else(|| self.tie_drag.as_ref().map(|drag| drag.strand))
    }

    fn region_points(&self) -> Vec<HairRegionPoint> {
        self.region.map_or_else(Vec::new, |region| self.visible_guides(Some(region)))
    }

    fn shows_region_sample(&self, place: Vec3, towards: Vec3) -> bool {
        self.open.as_ref().is_some_and(|open| open.edit.shows_region_sample(place, towards))
    }

    fn selected_region(&self) -> Option<usize> { self.region.filter(|_| !self.hides_regions).map(|region| region as usize) }

    fn hair_buttons(&self) -> Option<HairButtons> {
        Some(HairButtons { mirror: self.control.is_none().then_some(self.brush.is_mirrored), regions: !self.hides_regions, guides: self.shows_guides })
    }

    fn toggle_hair_overlay(&mut self, overlay: HairOverlay) {
        match overlay {
            HairOverlay::Mirror => self.brush.is_mirrored = !self.brush.is_mirrored,
            HairOverlay::Regions => self.hides_regions = !self.hides_regions,
            HairOverlay::Guides => self.shows_guides = !self.shows_guides,
        }
        self.revision += 1;
    }

    fn guide_points(&self) -> Vec<HairRegionPoint> {
        if self.shows_guides { self.visible_guides(self.region) } else { Vec::new() }
    }

    fn viewport_stats(&self) -> Option<String> { self.view_stats_text() }

    fn hair_clothing(&mut self, worn: Vec<Arc<GarmentFile>>) {
        if self.worn != worn {
            self.worn = worn;
            self.reset_clothing_check();
        }
    }

    fn hint_guides(&self) -> Vec<HintGuide> {
        if self.shows_saved || self.held.is_some() || self.handle_drag.is_some() || self.region_drag.is_some()
            || self.region_number.is_some() || self.parting_drag.is_some() || self.tie_drag.is_some()
        {
            return vec![];
        }
        let (Some(index), Some(open)) = (self.shown_hint, &self.open) else { return vec![] };
        let marks = &self.hints[index];
        let points = open.edit.groom().points as usize;
        let style = open.edit.style();
        marks.iter().step_by(marks.len().div_ceil(96).max(1)).map(|mark| {
            let segment = (HINTS[index].0 != HairHint::Hairline).then(|| {
                let guide = mark.guide as usize;
                let places = &style.places[guide * points..(guide + 1) * points];
                let reach = (style.marks[guide].length * (points - 1) as f32).clamp(0.0, (points - 1) as f32);
                let last = reach.ceil() as usize;
                let point_at = |at: usize| {
                    if at == last && reach.fract() > 0.0 {
                        places[last - 1].lerp(places[last], reach.fract())
                    } else {
                        places[at]
                    }
                };
                let distance = |i| {
                    let from = point_at(i);
                    let line = point_at(i + 1) - from;
                    let offset = mark.place - from;
                    let along = (offset.dot(line) / line.length_squared().max(1.0e-12)).clamp(0.0, 1.0);
                    offset.distance_squared(line * along)
                };
                let nearest = (0..last).min_by(|&a, &b| distance(a).total_cmp(&distance(b))).unwrap_or(0);
                [point_at(nearest), mark.place, point_at((nearest + 1).min(last))]
            });
            HintGuide { strand: mark.strand, point: mark.place, segment }
        }).collect()
    }

    fn drop_reference(&mut self, file: &Path) -> bool {
        let extension = file.extension().and_then(|ext| ext.to_str()).unwrap_or_default().to_ascii_lowercase();
        if !matches!(extension.as_str(), "png" | "jpg" | "jpeg") {
            return false;
        }
        let file = file.to_owned();
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (send, results) = channel();
        let started = std::thread::Builder::new().name("hair reference".into()).spawn(move || {
            let result = Image::load(&file, Filter::Linear).map_err(|error| format!("Can't read {name}: {error}"))
                .map(|image| (name, shrink(&image, 480)));
            let _ = send.send(result);
        });
        match started {
            Ok(_) => {
                self.reads_reference = Some(results);
                self.said = None;
                self.revision += 1;
            }
            Err(error) => self.say(format!("Can't load the reference image: {error}"), true),
        }
        true
    }

    fn reference(&self) -> Option<(&str, &Image, f32)> {
        self.reference.as_ref().map(|(name, image)| (name.as_str(), image, self.reference_opacity))
    }

    fn shapes(&self, theme: &Theme, _: &Affine3A) -> Vec<Shape> {
        self.rings(theme)
    }
}

/// Five evenly spaced controls are easier to adjust than one point for every pointer event.
fn parting_controls(path: &[Vec3]) -> Vec<Vec3> {
    const CONTROLS: usize = 5;
    let lengths: Vec<_> = path.windows(2).map(|ends| ends[0].distance(ends[1])).collect();
    let length: f32 = lengths.iter().sum();
    let mut at = 0;
    let mut before = 0.0;
    (0..CONTROLS).map(|index| {
        let want = length * index as f32 / (CONTROLS - 1) as f32;
        while at + 1 < lengths.len() && before + lengths[at] < want {
            before += lengths[at];
            at += 1;
        }
        let share = ((want - before) / lengths[at]).clamp(0.0, 1.0);
        path[at].lerp(path[at + 1], share)
    }).collect()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use horizon::components3d::Animator3D;
    use horizon::render3d::hair::{Follows, Groom};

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
        let (_, groom) = BESIDE.iter().find(|(place, _)| *place == GROOM).unwrap();
        page_of(name, (FIGURE_PLACE, FIGURE), groom)
    }

    /// The page for a few strands behind a triangle, for tests that read and light the hair more than once. With the hair of
    /// the figure they went over a minute on macOS.
    fn small_page(name: &str) -> (Folder, HairPage, World, EntityId) {
        let mut groom = Groom {
            points: 8,
            low: Vec3::new(-0.1, -0.08, 0.0),
            high: Vec3::new(0.1, 0.08, 0.09),
            slot: "hair".into(),
            bones: vec!["Head".into()],
            pairs: vec![[0, 0]],
            ..Default::default()
        };
        // Guides side by side across the way of the brush, and a strand for each.
        for strand in 0..21u16 {
            for point in 0..8u16 {
                let place = Vec3::new(f32::from(strand) * 0.0075 - 0.075, 0.05 - f32::from(point) * 0.015, 0.05);
                let share = (place - groom.low) / (groom.high - groom.low);
                groom.places.push((share * 65_535.0).to_array().map(|part| part.round() as u16));
                groom.weights.push(0);
                groom.normals.push([128, 128]);
                groom.openness.push(128);
                groom.widths.push(255);
            }
            groom.follows.push(Follows { guides: [strand; 3], to: 255, ..Follows::default() });
        }
        groom.guide_places = groom.places.clone();
        let head = b"v -0.09 0.05 0\nv 0.09 0.05 0\nv 0.0 -0.07 0\nf 1 3 2\n";
        page_of(name, ("models/figure.obj", head), &groom.write())
    }

    fn page_of(name: &str, (model, bytes): (&str, &[u8]), groom: &[u8]) -> (Folder, HairPage, World, EntityId) {
        let folder = Folder(std::env::temp_dir().join(format!("hex-hair-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&folder.0);
        std::fs::create_dir_all(folder.0.join("models")).unwrap();
        std::fs::write(folder.0.join(model), bytes).unwrap();
        std::fs::write(folder.0.join(GROOM), groom).unwrap();
        let mut page = HairPage::new(folder.0.clone(), model);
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
        loop {
            if let Some(result) = page.finished_save(Some(Instant::now())) {
                result.unwrap();
            }
            if !page.poll() {
                break;
            }
            assert!(Instant::now() < end, "the hair doesn't come");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// From behind the figure to a place in the hair on the back of its head. It looks along -Z, so its back is at +Z.
    fn look(x: f32, y: f32) -> Look {
        Look {
            ray: (Vec3::new(x + 3.0, y, 2.0), Vec3::NEG_Z),
            ahead: Vec3::NEG_Z,
            model: Affine3A::from_translation(Vec3::X * 3.0),
            pick_strands: false,
            strand: None,
            handle: None,
            held_pose: None,
        }
    }

    fn comb(page: &mut HairPage, y: f32) {
        assert!(page.grab(&look(0.03, y), Modifiers::default()));
        page.drag(&look(0.06, y));
        page.let_go(true);
        assert!(page.is_changed() && page.steps() == [true, false]);
    }

    #[test]
    fn a_brush_finds_the_drawn_strand_in_the_idle_clip() {
        use horizon::components3d::Poses;
        use horizon::render3d::StrandAt;
        use horizon::render3d::nanite::mesh3d::import::import;
        use super::super::page::StrandLook;

        let (folder, mut page, ..) = page("posed-strand");
        let files = FolderFiles::in_project(&folder.0, FIGURE_PLACE).unwrap();
        let model = import(FIGURE_PLACE, FIGURE, &files).unwrap();
        let (mesh, _) = horizon::assets3d::flatten(&model).unwrap();
        let rig = mesh.rig.unwrap();
        let idle = rig.clips.iter().find(|clip| clip.name.to_lowercase().contains("idle")).unwrap();
        let mut animator = Animator3D::default();
        animator.try_on(Some(Arc::new(idle.clone())));
        animator.set_time(0.0);
        let (mut made, mut bones) = (Poses::default(), vec![]);
        animator.pose(&rig, 1.0, &mut made);
        animator.bones(&rig, 1.0, &made, &mut bones);

        let edit = &page.open.as_ref().unwrap().edit;
        let groom = edit.groom();
        let point = (groom.points / 2) as usize;
        let bone_of = |name: &str| rig.bones.iter().position(|bone| rig.joints[bone.joint as usize].name == name);
        let head = bone_of(&groom.bones[0]).unwrap();
        let (number, position, rest) = (0..groom.strands()).find_map(|number| {
            let point = number as usize * groom.points as usize + point;
            let (pair, share) = groom.bones_of(point);
            if share > 0.0 || bone_of(&groom.bones[usize::from(pair[0])]) != Some(head) {
                return None;
            }
            let rest = groom.place(point);
            let position = bones[head].transform_point3(rest);
            (rest.distance(position) > 0.05).then_some((number, position, rest))
        }).expect("the idle clip moves a strand more than the brush radius");
        let along = point as f32 / (groom.points - 1) as f32;
        let guide = edit.guide_at_strand(number, along).unwrap();
        let ray = (position + Vec3::Z, Vec3::NEG_Z);
        assert!(rest.distance(position) > page.brush.radius);
        let look = Look {
            ray, ahead: ray.1, model: Affine3A::IDENTITY, pick_strands: true,
            strand: Some(StrandLook { at: StrandAt { number, along }, position, pose: bones[head], root_pose: bones[head] }),
            handle: None,
            held_pose: None,
        };
        assert!(page.grab(&look, Modifiers::default()));
        let got = page.held.as_ref().unwrap().last;
        let ring = page.over.unwrap().pose.transform_point3(got);
        assert_eq!(got, guide.place);
        assert!(ring.distance(position) < 1.0e-6);
    }

    #[test]
    fn a_parting_uses_five_controls_even_when_picks_are_unevenly_spaced() {
        let points = [Vec3::ZERO, Vec3::Z * 0.01, Vec3::Z * 0.065, Vec3::Z * 0.1];
        let controls = parting_controls(&points);
        assert_eq!(controls.len(), 5);
        for (index, control) in controls.into_iter().enumerate() {
            assert!((control.z - index as f32 * 0.025).abs() < 1.0e-6);
        }
    }

    #[test]
    fn density_ring_follows_the_posed_root_and_a_jump_does_not_paint_between_roots() {
        use super::super::page::StrandLook;
        let (_, mut page, ..) = page("density-root");
        assert!(page.choose_tool(3));
        let edit = &page.open.as_ref().unwrap().edit;
        let rest = edit.strand_root(0).unwrap();
        let other = (1..edit.groom().strands()).find(|&strand| {
            edit.strand_root(strand).is_some_and(|root| root.distance(rest) > page.brush.radius)
        }).unwrap();
        let before = edit.style().marks.clone();
        let root_pose = Affine3A::from_translation(Vec3::new(0.17, 0.0, 0.10));
        let position = Vec3::new(0.4, 1.4, 0.2);
        let mut look = Look {
            ray: (position + Vec3::Z, Vec3::NEG_Z),
            ahead: Vec3::NEG_Z,
            model: Affine3A::IDENTITY,
            pick_strands: true,
            strand: Some(StrandLook { at: StrandAt { number: 0, along: 0.8 }, position, pose: Affine3A::IDENTITY, root_pose }),
            handle: None,
            held_pose: None,
        };
        assert!(page.grab(&look, Modifiers::default()));
        let over = page.over.unwrap();
        assert_eq!(over.pose.transform_point3(over.place), root_pose.transform_point3(rest));
        assert!(over.pose.transform_point3(over.place).distance(position) > page.brush.radius);
        look.strand.as_mut().unwrap().at.number = other;
        page.drag(&look);
        page.let_go(true);
        assert_eq!(page.style().unwrap().marks, before);
        assert_eq!(page.steps(), [false, false]);
    }

    #[test]
    fn dragging_a_posed_handle_moves_its_guide_and_undoes_as_one_step() {
        let (_, mut page, ..) = page("handle");
        let original = page.style().unwrap().places.clone();
        assert!(page.key(Key::H, Modifiers::default()));
        let handle = page.handle_options(0)[4];
        let pose = Affine3A::from_translation(Vec3::new(0.2, 0.06, 0.0));
        let position = pose.transform_point3(handle.place);
        let mut look = Look {
            ray: (position + Vec3::Z, Vec3::NEG_Z),
            ahead: Vec3::NEG_Z,
            model: Affine3A::IDENTITY,
            pick_strands: true,
            strand: None,
            handle: Some((handle, pose)),
            held_pose: Some(pose),
        };
        assert!(page.grab(&look, Modifiers::default()));
        assert!(page.guide_handles().iter().any(|point| point.index == handle.index && point.selected));
        let next = Affine3A::from_translation(Vec3::new(0.26, 0.06, 0.0));
        look.held_pose = Some(next);
        look.ray.0 = next.transform_point3(handle.place) + Vec3::Z + Vec3::X * 0.014;
        page.drag(&look);
        page.let_go(true);
        assert_eq!(page.steps(), [true, false]);
        assert_ne!(page.style().unwrap().places, original);
        page.history(false);
        assert_eq!(page.style().unwrap().places, original);
        assert!(!page.is_changed());
    }

    #[test]
    fn a_thinned_hairline_can_be_shown_fixed_and_undone() {
        let (_, mut page, ..) = page("hints");
        let edit = &mut page.open.as_mut().unwrap().edit;
        edit.set_region(HairRegion::Fringe, None, Some(0.25));
        edit.end_stroke();
        page.poll_hints();
        let hints = page.hints[2].len();
        assert!(hints > 0);
        page.heard(Side::Right, PAGE, Said::Details(DetailsEvent::Pressed("show-hairline".into())));
        assert!(!page.hint_guides().is_empty());
        page.heard(Side::Right, PAGE, Said::Details(DetailsEvent::Pressed("fix-hairline".into())));
        assert!(page.hints[2].is_empty());
        page.history(false);
        page.poll_hints();
        assert_eq!(page.hints[2].len(), hints);
    }

    #[test]
    fn a_dropped_reference_can_be_removed_without_changing_the_groom() {
        let (folder, mut page, ..) = page("reference");
        let picture = folder.0.join("reference.png");
        std::fs::write(&picture, include_bytes!("../../../assets/biomes/meadow.png")).unwrap();
        assert!(!page.drop_reference(&picture.with_extension("glb")));
        assert!(page.drop_reference(&picture));
        settle(&mut page);
        assert_eq!(page.reference().unwrap().2, DEFAULT_REFERENCE_OPACITY);
        page.heard(Side::Right, PAGE, Said::Details(DetailsEvent::Number(REFERENCE_OPACITY.into(), 0.35)));
        assert_eq!(page.reference().unwrap().2, 0.35);
        assert!(!page.is_changed());
        page.heard(Side::Right, PAGE, Said::Details(DetailsEvent::Pressed(CLEAR_REFERENCE.into())));
        assert!(page.reference().is_none());
        assert_eq!(page.steps(), [false, false]);
    }

    #[test]
    fn hair_stats_use_the_drawn_count_and_the_measured_gpu_time() {
        assert_eq!(grouped(30_000), "30,000");
        let (_, mut page, ..) = page("view-stats");
        let now = Instant::now();
        let revision = page.revision();
        assert!(page.hair_view_stats(now, 2480, Some(1.94)));
        assert!(!page.hair_view_stats(now, 2480, Some(2.04)));
        assert!(!page.hair_view_stats(now + Duration::from_millis(500), 2480, Some(1.94)));
        assert_eq!(page.revision(), revision);
        let all = grouped(page.open.as_ref().unwrap().edit.groom().strands() as usize);
        assert_eq!(page.view_stats_text().unwrap(), format!("2,480 of {all} strands drawn \u{b7} 2.0 ms GPU"));
        assert!(page.hair_view_stats(now, 2500, None));
        let expected = if all == "2,500" { "2,500 strands drawn".into() } else { format!("2,500 of {all} strands drawn") };
        assert_eq!(page.view_stats_text().unwrap(), expected);
    }

    #[test]
    fn selecting_a_history_row_jumps_to_its_groom() {
        let (_, mut page, ..) = page("history");
        let high = page.open.as_ref().unwrap().edit.groom().high.y - 0.08;
        let original = page.style().unwrap().places.clone();
        comb(&mut page, high);
        let changed = page.style().unwrap().places.clone();
        page.heard(Side::Left, HISTORY, Said::Chose(Some(0)));
        assert_eq!(page.style().unwrap().places, original);
        page.heard(Side::Left, HISTORY, Said::Chose(Some(1)));
        assert_eq!(page.style().unwrap().places, changed);
        assert_eq!(page.steps(), [true, false]);
    }

    #[test]
    fn region_number_changes_share_one_undo_step_and_recover_from_zero() {
        let (_, mut page, ..) = page("region-number");
        let region = page.open.as_ref().unwrap().edit.strand_region(0).unwrap();
        page.choose_region(region);
        let original = page.style().unwrap().marks.clone();
        let number = |page: &mut HairPage, value| page.heard(Side::Right, PAGE, Said::Details(DetailsEvent::Number(LENGTH.into(), value)));
        number(&mut page, 0.0);
        number(&mut page, 0.4);
        number(&mut page, 0.8);
        page.finish_number(true);
        assert_eq!(page.open.as_ref().unwrap().edit.history_position(), 1);
        page.history(false);
        assert_eq!(page.style().unwrap().marks, original);
        assert!(!page.is_changed());
    }

    #[test]
    fn a_drag_on_a_posed_strand_edits_its_whole_region_once() {
        use super::super::page::StrandLook;
        let (_, mut page, ..) = page("region");
        let region = page.open.as_ref().unwrap().edit.strand_region(0).unwrap();
        let before = page.open.as_ref().unwrap().edit.region_amounts(region).unwrap();
        let position = Vec3::new(0.4, 1.52, 0.2);
        let mut look = Look {
            ray: (position + Vec3::Z, Vec3::NEG_Z),
            ahead: Vec3::NEG_Z,
            model: Affine3A::IDENTITY,
            pick_strands: true,
            strand: Some(StrandLook { at: StrandAt { number: 0, along: 0.4 }, position, pose: Affine3A::IDENTITY, root_pose: Affine3A::IDENTITY }),
            handle: None,
            held_pose: None,
        };
        assert!(page.grab(&look, Modifiers { alt: true, ..Modifiers::default() }));
        assert_eq!(page.region, Some(region));
        let outline = |page: &HairPage| page.region_points().into_iter().map(|point| point.place).collect::<Vec<_>>();
        let original = outline(&page);
        assert!(!original.is_empty());
        look.ray.0 += Vec3::Y * 0.04;
        page.drag(&look);
        look.ray.0 += Vec3::Y * 0.04;
        page.drag(&look);
        page.let_go(true);
        assert_eq!(page.steps(), [true, false]);
        let after = page.open.as_ref().unwrap().edit.region_amounts(region).unwrap();
        assert!(after.0 > before.0 && after.1 == before.1);
        assert_ne!(outline(&page), original);
        page.compare(true);
        assert_eq!(outline(&page), original);
        page.compare(false);
        page.history(false);
        assert_eq!(page.open.as_ref().unwrap().edit.region_amounts(region), Some(before));
        assert!(!page.is_changed());
    }

    /// On the hair of the figure, a few strands would say nothing about it.
    #[test]
    fn combing_the_hair_of_the_figure_takes_under_16_ms_a_move() {
        let (_folder, mut page, ..) = page("comb-times");
        let high = page.open.as_ref().unwrap().edit.groom().high.y - 0.08;
        let within = |what: &str, began: Instant| {
            let took = began.elapsed();
            println!("{what} took {took:?}");
            assert!(took <= Duration::from_millis(16), "{what} took {took:?}");
        };
        let began = Instant::now();
        page.hover(Some(&look(0.03, high)));
        within("hover", began);
        assert!(page.grab(&look(0.03, high), Modifiers::default()));
        for step in 0..10 {
            let began = Instant::now();
            page.drag(&look(0.03 + step as f32 * 0.004, high));
            within("drag", began);
        }
        page.let_go(true);
        assert!(page.is_changed());
    }

    #[test]
    fn hair_is_combed_cut_undone_and_saved() {
        let (folder, mut page, mut world, figure) = small_page("strokes");
        let before = std::fs::read(folder.0.join(GROOM)).unwrap();
        let groom = Groom::read(&before).unwrap();
        let high = groom.high.y - 0.08;
        assert!(page.key(Key::Number2, Modifiers::default()) && page.tool == HairTool::Cut);
        assert!(!page.key(Key::Number3, Modifiers { shift: true, ..Modifiers::default() }));
        assert!(page.key(Key::Number3, Modifiers::default()) && page.tool == HairTool::Grow);
        assert!(page.key(Key::Number1, Modifiers::default()) && page.tool == HairTool::Comb);
        // The camera gets the click where there is no hair.
        assert!(!page.grab(&look(0.9, high), Modifiers::default()) && page.shapes(&Theme::default(), &Affine3A::IDENTITY).is_empty());
        page.hover(Some(&look(0.03, high)));
        assert_eq!(page.note().as_deref(), Some("Comb \u{b7} 3.0 cm \u{b7} 100%"));
        assert!(page.grab(&look(0.03, high), Modifiers::default()));
        for step in 0..10 {
            page.drag(&look(0.03 + step as f32 * 0.004, high));
        }
        let shapes = page.shapes(&Theme::default(), &Affine3A::IDENTITY);
        let arrows = shapes.iter().filter_map(|shape| match &shape.form {
            Form::Arrow { from, to, .. } => Some((from, to)),
            _ => None,
        }).collect::<Vec<_>>();
        let [(from, to), (mirror_from, mirror_to)] = arrows.as_slice() else {
            panic!("the moving brush and its mirror each show an arrow");
        };
        assert!((to.x - from.x) * (mirror_to.x - mirror_from.x) < 0.0);
        page.brush.is_mirrored = false;
        assert_eq!(page.shapes(&Theme::default(), &Affine3A::IDENTITY).len(), 2);
        page.brush.is_mirrored = true;
        page.let_go(true);
        let shapes = page.shapes(&Theme::default(), &Affine3A::IDENTITY);
        assert!(matches!(shapes.as_slice(), [Shape { form: Form::Line { is_closed: true, .. }, .. }, dashes @ ..]
            if !dashes.is_empty() && dashes.iter().all(|shape| matches!(shape.form, Form::Line { is_closed: false, .. }))));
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

        let began = Instant::now();
        page.save().unwrap();
        assert!(page.saves_pending() && began.elapsed() <= Duration::from_millis(100), "save blocked for {:?}", began.elapsed());
        settle(&mut page);
        assert!(!page.is_changed() && page.status().0.starts_with("Saved"));
        let saved = Groom::read(&std::fs::read(folder.0.join(GROOM)).unwrap()).unwrap();
        assert!(saved.places == groom.places && saved.style.is_some_and(|style| style.places == combed.places && style.shade.is_some()));
        page.history(false);
        assert!(page.is_changed());
        page.save().unwrap();
        settle(&mut page);
        assert!(Groom::read(&std::fs::read(folder.0.join(GROOM)).unwrap()).unwrap() == groom, "Undo and Save don't give the hair of the start");
    }

    #[test]
    fn another_program_changes_the_file() {
        let (folder, mut page, ..) = small_page("other");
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
        let began = Instant::now();
        page.files_changed(&[file.clone()]);
        assert!(began.elapsed() <= Duration::from_millis(16), "file notification blocked for {:?}", began.elapsed());
        settle(&mut page);
        assert_eq!((page.asks(), page.asks()), (vec![file.clone()], vec![]));
        page.save().unwrap();
        settle(&mut page);
        assert!(page.asks().len() == 1 && std::fs::read(&file).unwrap() == b"something else", "it wrote over the file of somebody else");
        std::fs::write(&file, b"a third version").unwrap();
        page.keep_mine(&file).unwrap();
        settle(&mut page);
        assert_eq!(page.asks(), [file.clone()]);
        assert_eq!(std::fs::read(&file).unwrap(), b"a third version");
        page.keep_mine(&file).unwrap();
        settle(&mut page);
        assert!(!page.is_changed() && Groom::read(&std::fs::read(&file).unwrap()).unwrap().style.is_some());
        // A file that is none says why, and hair can't be changed until there is another one.
        std::fs::write(&file, b"something else").unwrap();
        page.files_changed(&[]);
        settle(&mut page);
        assert!(page.wrong.as_ref().is_some_and(|why| why.contains(GROOM)), "missing groom error: {:?}", page.wrong);
        assert!(page.status().0.is_empty(), "the error is already shown on the page: {:?}", page.status());
        assert_eq!(page.steps(), [false; 2], "an unreadable groom has no available edit history");
        assert!(!page.grab(&look(0.03, high), Modifiers::default()));
        std::fs::write(&file, &other).unwrap();
        page.files_changed(&[]);
        settle(&mut page);
        assert_eq!(page.wrong, None);
        comb(&mut page, high);
    }

    #[test]
    fn a_step_back_brings_the_changes_again_after_the_other_file_was_taken() {
        let (folder, mut page, ..) = small_page("aside");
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
        settle(&mut page);
        assert!(!page.is_changed() && Groom::read(&std::fs::read(&file).unwrap()).unwrap().style.is_some_and(|style| style.places == mine));
        // Another stroke leaves no way to the file of the other program.
        comb(&mut page, high);
    }

    fn wearer_with_groom(file: &str, gloss: &str) -> Wearer {
        let fields = vec![("groom".into(), format!("\"{file}\"")), ("gloss".into(), gloss.into())];
        let part = Written3D { kind: "Hair3D".into(), name: "hair".into(), fields };
        Wearer { name: "Ada".into(), parts: vec![part] }
    }

    #[test]
    fn a_wearers_groom_waits_for_unsaved_hair_and_the_other_file_in_undo() {
        let (folder, mut page, ..) = small_page("wearer");
        let old = folder.0.join(GROOM);
        let new = "models/other.groom";
        std::fs::copy(&old, folder.0.join(new)).unwrap();
        let high = page.open.as_ref().unwrap().edit.groom().high.y - 0.08;
        page.stands_for(Some(&wearer_with_groom(GROOM, "0.3")));
        comb(&mut page, high);
        let mine = page.style().unwrap().places.clone();
        let other = wearer_with_groom(new, "0.8");
        page.stands_for(Some(&other));
        assert_eq!((page.file.as_str(), page.look.gloss), (GROOM, 0.3));

        page.take_other(&old).unwrap();
        settle(&mut page);
        page.stands_for(Some(&other));
        assert_eq!((page.file.as_str(), page.look.gloss), (GROOM, 0.3));
        page.history(false);
        assert_eq!(page.style().unwrap().places, mine);
        page.save().unwrap();
        settle(&mut page);
        assert_eq!((page.file.as_str(), page.look.gloss), (new, 0.8));
        assert!(!page.is_changed());
    }

    #[test]
    fn a_groom_notice_during_an_open_is_checked_again() {
        let (folder, mut page, ..) = small_page("changed-while-reading");
        let path = folder.0.join(GROOM);
        let mut newer = Groom::read(&std::fs::read(&path).unwrap()).unwrap();
        let disk = fingerprint(&page.root, &page.file).unwrap();
        let (send, receive) = channel();
        let opened = page.open.take().unwrap();
        page.reads = Some(receive);
        newer.slot = "newer".into();
        std::fs::write(&path, newer.write()).unwrap();
        page.files_changed(&[path]);
        send.send(Ok((opened.edit, disk))).ok().unwrap();
        settle(&mut page);
        assert_eq!(page.open.unwrap().edit.groom().slot, "newer");
    }

    #[test]
    fn a_groom_outside_the_project_is_refused() {
        let (folder, mut page, ..) = page("outside");
        let nested = folder.0.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        page.root = nested;
        page.stands_for(Some(&wearer_with_groom("../models/figure.groom", "0.4")));
        settle(&mut page);
        assert!(page.open.is_none());
        assert!(page.wrong.as_ref().is_some_and(|why| why.contains("outside the allowed folder")));
    }

    #[test]
    fn the_brush_keeps_its_range_and_the_entity_says_which_file() {
        let (_folder, mut page, ..) = page("range-and-missing-file");
        for _ in 0..40 {
            page.key(Key::RightBracket, Modifiers::default());
        }
        page.set(STRENGTH, -4.0);
        page.set(FALLOFF, f64::NAN);
        let usual = Brush::default();
        assert_eq!((page.brush.radius, page.brush.strength, page.brush.falloff), (0.1, 0.05, usual.falloff));
        page.toggle_hair_overlay(HairOverlay::Mirror);
        assert!(page.brush.is_mirrored != usual.is_mirrored);
        let fields = [("groom", "\"models/b.groom\""), ("gloss", "0.8"), ("length", "0.3")].map(|(name, value)| (name.to_owned(), value.to_owned()));
        let part = Written3D { kind: "Hair3D".into(), name: "hair".into(), fields: fields.to_vec() };
        page.stands_for(Some(&Wearer { name: "Ada".into(), parts: vec![part] }));
        page.stands_for(None);
        assert_eq!((page.file.as_str(), page.look.gloss, page.look.length), ("models/b.groom", 0.8, 1.0));
        settle(&mut page);
        assert!(page.wrong.as_ref().is_some_and(|why| why.contains("models/b.groom doesn't exist")), "{:?}", page.wrong);
        assert!(page.save().is_ok());
    }
}
