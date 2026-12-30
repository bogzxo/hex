//! The pages of the Character Editor beside the rig, such as [`Outfit`](super::outfit::Outfit). A page has its state, says with the
//! parts of Horizon UI what stands at both sides of the viewport, and hears what somebody does there. The editor has the world, the
//! camera, the bar and the file.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use glam::{Affine3A, Vec2, Vec3};
use horizon::assets3d::AssetPath;
use horizon::components3d::{GarmentFile, Material3D};
use horizon::graphics::Image;
use horizon::hair3d::HairRegionPoint;
use horizon::scene::{ComponentId, EntityId, World};
use horizon_core::Rect;
use horizon_input::{Key, Modifiers};
use horizon_ui::lists::{CarriedCard, Landing};
use horizon_ui::look::line;
use horizon_ui::menus::MenuEntries;
use horizon_ui::overlay::Shape;
use horizon_ui::pane::{Pane, UiPane};
use horizon_ui::theme::Tone;
use horizon_ui::view::{Asks, Parts, Said, View, ViewModel};
use horizon_ui::{EventCtx, Theme};

use super::super::material3d::PreviewOn;
use super::super::project_names::Index;
use super::desk::{HairButtons, HairOverlay};
use super::panel::Layout;
use super::{Swap, Wearer};

/// What one works on in the Character Editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in super::super) enum Page {
    #[default]
    Rig,
    Hair,
    Outfit,
}

impl Page {
    pub const ALL: [Self; 3] = [Self::Rig, Self::Hair, Self::Outfit];

    pub fn name(self) -> &'static str {
        match self {
            Self::Rig => "Rig",
            Self::Hair => "Hair",
            Self::Outfit => "Outfit",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Rig => "Bones and ragdoll",
            Self::Hair => "Brushes that comb and cut",
            Self::Outfit => "Garments and how they are worn",
        }
    }
}

/// The panels beside the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    /// Between the viewport and the right panel, on a page with [cards](PageModel::has_cards).
    Cards,
    Right,
}

/// How the pointer looks at the scene.
pub(super) struct Look {
    /// From where, and the direction.
    pub ray: (Vec3, Vec3),
    /// The direction of the camera.
    pub ahead: Vec3,
    /// Where the figure stands.
    pub model: Affine3A,
    /// Whether this viewport is picking the strands it drew.
    pub pick_strands: bool,
    pub strand: Option<StrandLook>,
    pub handle: Option<(GuideHandle, Affine3A)>,
    pub held_pose: Option<Affine3A>,
}

#[derive(Clone, Copy)]
pub(super) struct StrandLook {
    pub at: horizon::render3d::StrandAt,
    pub position: Vec3,
    pub pose: Affine3A,
    pub root_pose: Affine3A,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HandleKind {
    Guide(u32),
    Parting(usize),
    Tie(usize),
}

#[derive(Clone, Copy)]
pub(super) struct GuideHandle {
    pub kind: HandleKind,
    pub index: usize,
    pub strand: horizon::render3d::StrandAt,
    pub place: Vec3,
    pub selected: bool,
}

pub(super) struct HintGuide {
    pub strand: Option<horizon::render3d::StrandAt>,
    pub point: Vec3,
    pub segment: Option<[Vec3; 3]>,
}

pub(super) trait PageModel {
    /// Names what stands at one side, as a [`ViewModel`] does.
    fn build(&self, side: Side, parts: &mut Parts<'_>);
    /// Somebody did something with one of these parts.
    fn heard(&mut self, side: Side, part: &'static str, said: Said);
    /// The tooltip of a line in one of its lists.
    fn tip(&self, _list: &'static str, _line: usize) -> Option<String> {
        None
    }
    /// Whether it has something to choose from beside the viewport.
    fn has_cards(&self) -> bool {
        false
    }
    /// What a right click on a line offers. [`picked`](Self::picked) gets the number of the entry.
    fn menu(&self, _list: &'static str, _line: usize) -> MenuEntries<u32> {
        MenuEntries::new()
    }
    fn picked(&mut self, _entry: u32) {}
    /// What goes with the pointer when a line is dragged, in a few words. `None` for one that stays where it is.
    fn carries(&self, _list: &'static str, _line: usize) -> Option<String> {
        None
    }
    /// Where that lands over a line and how far down in it, or below the last one.
    fn lands(&self, _list: &'static str, _over: Option<(usize, f32)>) -> Option<Landing> {
        None
    }
    /// The page that this one was opened from, for the button that goes back to it.
    fn back(&self) -> Option<&'static str> {
        None
    }
    fn go_back(&mut self) {}
    /// What is dragged now.
    fn held(&self) -> Option<CarriedCard> {
        None
    }
    /// It was let go, over the viewport or elsewhere.
    fn dropped(&mut self, _is_in_view: bool) {}
    /// Whether the last saved state is shown in place of the changes. `None` for a page that has no such state.
    fn compares(&self) -> Option<bool> {
        None
    }
    fn compare(&mut self, _shows_saved: bool) {}
    fn preview_problem(&self) -> Option<&'static str> {
        None
    }

    fn preview_on(&self) -> Option<(PreviewOn, bool)> {
        None
    }

    fn set_preview_on(&mut self, _: PreviewOn) {}

    fn preview_object(&self) -> Option<Material3D> {
        None
    }

    fn preview_asset(&self) -> Option<AssetPath> {
        None
    }

    fn take_preview_rain(&mut self) -> Option<bool> {
        None
    }
    /// Another number whenever something is different, for the panels and for the model.
    fn revision(&self) -> u64;
    /// What the files of the project say now. It is told again and again.
    fn learn(&mut self, _names: &Index) {}
    /// The entity in the scene that the page can write to, with every tick.
    fn stands_for(&mut self, _wearer: Option<&Wearer>) {}
    /// What it writes there, once for each time that somebody wants it. It is asked right after [`Self::stands_for`].
    fn take_swap(&mut self) -> Option<Swap> {
        None
    }
    /// Puts what the page is about on the figure, or takes it off when another page comes in front.
    fn show(&mut self, world: &mut World, figure: EntityId, is_in_front: bool);
    /// Bounds of garments that have been drawn in the character view.
    fn preview_garment_bounds(&mut self, _bounds: &dyn Fn(ComponentId) -> Option<(Vec3, Vec3)>) -> bool { false }
    /// The line at the bottom of its left panel, and whether that is bad news.
    fn status(&self) -> (String, bool);
    fn wraps_status(&self) -> bool { false }
    /// The name of what is being edited, for the bar.
    fn title(&self) -> String;
    /// The files that it has changes for which they don't have.
    fn unsaved(&self) -> Vec<PathBuf>;
    fn is_changed(&self) -> bool {
        !self.unsaved().is_empty()
    }
    /// Whether there is a step back, and one forth.
    fn steps(&self) -> [bool; 2];
    fn history(&mut self, redo: bool);
    /// Opens a project file in the text editor when a panel requests it.
    fn take_source_request(&mut self) -> Option<PathBuf> {
        None
    }
    fn take_wardrobe_dialog(&mut self) -> Option<(horizon_ui::file_browser::FileDialogRequest, super::outfit::WardrobeDialog)> {
        None
    }
    fn picked_wardrobe_path(&mut self, _dialog: super::outfit::WardrobeDialog, _path: &Path) {}
    /// Writes what is different, but none of what it [`asks`](Self::asks) about.
    fn save(&mut self) -> Result<(), String>;
    fn saves_pending(&self) -> bool { false }
    fn finished_save(&mut self, _until: Option<Instant>) -> Option<Result<PathBuf, String>> { None }
    fn finished_saves(&mut self, until: Option<Instant>) -> Vec<Result<PathBuf, String>> {
        self.finished_save(until).into_iter().collect()
    }
    /// The files that another program changed as well, so that somebody has to decide which one counts. It is said once, and again by
    /// each try to save.
    fn asks(&mut self) -> Vec<PathBuf> {
        vec![]
    }
    /// Writes what is here over what another program left in the file.
    fn keep_mine(&mut self, _file: &Path) -> Result<(), String> {
        self.save()
    }
    /// Goes on with what the file has now. One step back brings the changes made here again.
    fn take_other(&mut self, _file: &Path) -> Result<(), String> {
        Err("This page can't read the file again".into())
    }
    /// Writes what is here into another file, and goes on with what its own has now.
    fn save_as(&mut self, _file: &Path, _target: &Path) -> Result<(), String> {
        Err("This page only writes its own file".into())
    }
    /// These files of the project were written, came or went, or any of them if there are none.
    fn files_changed(&mut self, _files: &[PathBuf]) {}
    /// With every tick, also while another page is in front. `true` while it waits for a thread, so that the next tick comes soon.
    fn poll(&mut self) -> bool {
        false
    }

    /// The pointer is over the viewport with no button held, or has left it.
    fn hover(&mut self, _look: Option<&Look>) {}
    /// The left button goes down in the viewport. `true` takes the drag, otherwise it is for the camera.
    fn grab(&mut self, _look: &Look, _held: Modifiers) -> bool {
        false
    }
    fn drag(&mut self, _look: &Look) {}
    /// The end of a drag. Without `keeps` it is taken back.
    fn let_go(&mut self, _keeps: bool) {}
    fn finish_number(&mut self, _keeps: bool) {}
    /// Whether it wants to know which component of the figure is under the pointer.
    fn has_picks(&self) -> bool {
        false
    }
    /// The renderer found this component under the pointer, or something else. It says so a few frames after the pointer was there.
    fn found(&mut self, _part: Option<ComponentId>, _is_clicked: bool) {}
    /// What stands beside the pointer over the viewport.
    fn note(&self) -> Option<String> {
        None
    }
    /// A key that neither the panels nor the bar took.
    fn key(&mut self, _key: Key, _held: Modifiers) -> bool {
        false
    }
    /// The part of the model this page frames, in the model's space.
    fn bounds(&self) -> Option<(Vec3, Vec3)> { None }
    fn guide_handles(&self) -> Vec<GuideHandle> { vec![] }
    fn parting_path(&self) -> Vec<GuideHandle> { vec![] }
    fn hair_tie(&self) -> Option<(horizon::render3d::StrandAt, horizon::render3d::hair::HairRing)> { None }
    fn held_strand(&self) -> Option<horizon::render3d::StrandAt> { None }
    fn hair_view_stats(&mut self, _now: Instant, _strands: u32, _gpu_ms: Option<f32>) -> bool { false }
    fn panel_revision(&self) -> u64 { 0 }
    /// Scalp points of the selected hair region, with their strands for the preview pose.
    fn region_points(&self) -> Vec<HairRegionPoint> { vec![] }
    fn shows_region_sample(&self, _place: Vec3, _towards: Vec3) -> bool { false }
    fn selected_region(&self) -> Option<usize> { None }
    fn hair_buttons(&self) -> Option<HairButtons> { None }
    fn toggle_hair_overlay(&mut self, _overlay: HairOverlay) {}
    fn guide_points(&self) -> Vec<HairRegionPoint> { vec![] }
    fn viewport_stats(&self) -> Option<String> { None }
    fn hair_clothing(&mut self, _worn: Vec<Arc<GarmentFile>>) {}
    fn hint_guides(&self) -> Vec<HintGuide> { vec![] }
    fn drop_reference(&mut self, _file: &Path) -> bool { false }
    fn reference(&self) -> Option<(&str, &Image, f32)> { None }
    /// What is drawn over the viewport.
    fn shapes(&self, _theme: &Theme, _model: &Affine3A) -> Vec<Shape> {
        vec![]
    }
}

/// The line at the bottom of the left panel.
const STATUS: &str = "status";

/// One panel of a page as a view of Horizon UI.
struct Half {
    page: Rc<RefCell<dyn PageModel>>,
    side: Side,
    asks: Asks,
    /// Where the viewport is, for what is let go there.
    view: Rc<Cell<Rect>>,
}

impl Half {
    /// The page is another one. A [`View`] asks its model again after it was borrowed to be changed.
    fn touch(&mut self) {}
}

impl ViewModel for Half {
    type Pick = u32;

    fn build(&self, parts: &mut Parts) {
        let page = self.page.borrow();
        page.build(self.side, parts);
        if self.side == Side::Left {
            let (says, is_bad) = page.status();
            if page.wraps_status() && !is_bad {
                parts.message(STATUS, says, 2);
            } else {
                parts.status(STATUS, says, if is_bad { Tone::Danger } else { Tone::Neutral }, vec![]);
            }
        }
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        let mut page = self.page.borrow_mut();
        match said {
            Said::DroppedOutside(at, _) => page.dropped(self.view.get().contains(at)),
            Said::Dropped { .. } => {
                page.heard(self.side, part, said);
                page.dropped(false);
            }
            said => page.heard(self.side, part, said),
        }
        ctx.redraw();
    }

    fn menu(&self, part: &'static str, at: Option<usize>) -> MenuEntries<u32> {
        at.map_or_else(MenuEntries::new, |line| self.page.borrow().menu(part, line))
    }

    fn picked(&mut self, entry: u32, ctx: &mut EventCtx) {
        self.page.borrow_mut().picked(entry);
        ctx.redraw();
    }

    fn carries(&self, list: &'static str, line: usize) -> Option<String> {
        self.page.borrow().carries(list, line)
    }

    fn lands_at(&self, list: &'static str, over: Option<(usize, f32)>, _: bool) -> Option<Landing> {
        self.page.borrow().lands(list, over)
    }

    fn tip(&self, list: &'static str, line: usize) -> Option<String> {
        self.page.borrow().tip(list, line)
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }
}

/// Below this width a panel has no room for what stands in it.
const LEAST: f32 = 134.0;

/// A page with its panels.
pub(super) struct Paged {
    pub page: Rc<RefCell<dyn PageModel>>,
    left: UiPane<View<Half>>,
    cards: UiPane<View<Half>>,
    right: UiPane<View<Half>>,
    view: Rc<Cell<Rect>>,
    /// The revision that the panels show, and the one that the figure does.
    seen: Option<(u64, u64)>,
    shown: Option<u64>,
}

impl Paged {
    pub fn new(page: Rc<RefCell<dyn PageModel>>) -> Self {
        let view = Rc::new(Cell::new(Rect::default()));
        let half = |side| UiPane::new(View::of(Half { page: page.clone(), side, asks: Asks::default(), view: view.clone() }));
        let [left, cards, right] = [Side::Left, Side::Cards, Side::Right].map(half);
        Self { left, cards, right, view, page, seen: None, shown: None }
    }

    /// In the order in which Tab goes through them.
    pub fn panes(&mut self) -> [&mut Pane; 3] {
        [&mut self.left, &mut self.cards, &mut self.right]
    }

    pub fn all(&self) -> [&Pane; 3] {
        [&self.left, &self.cards, &self.right]
    }

    /// Asks the page again if something in it is different.
    pub fn refresh(&mut self) {
        let page = self.page.borrow();
        let now = (page.revision(), page.panel_revision());
        if self.seen.replace(now) != Some(now) {
            for pane in [&mut self.left, &mut self.cards, &mut self.right] {
                pane.get_mut().touch();
            }
        }
    }

    pub fn place(&mut self, room: &Layout) {
        self.view.set(room.view);
        // The line at the edge to the viewport is beside the panel.
        let left = Rect { width: room.left.width - line::THIN, ..room.left };
        let [cards, right] = [room.cards, room.right].map(|side| Rect { x: side.x + line::THIN, width: side.width - line::THIN, ..side });
        for (pane, side) in [(&mut self.left, left), (&mut self.cards, cards), (&mut self.right, right)] {
            pane.place(side);
            pane.show(side.width >= LEAST);
        }
    }

    /// Puts on the figure what is different, and says whether there was something.
    pub fn show(&mut self, ctx: &mut EventCtx, world: &mut World, figure: EntityId) -> bool {
        let now = self.page.borrow().revision();
        let is_new = self.shown.replace(now) != Some(now);
        if is_new {
            self.page.borrow_mut().show(world, figure, true);
            ctx.redraw();
        }
        is_new
    }

    /// Another page comes in front.
    pub fn leave(&mut self, world: &mut World, figure: EntityId) {
        self.shown = None;
        self.page.borrow_mut().show(world, figure, false);
    }

    /// Where the card is that somebody drags, with what the page says about it.
    pub fn held(&self) -> Option<(Vec2, CarriedCard)> {
        let held = [&self.left, &self.cards].into_iter().find_map(|pane| pane.get().held())?;
        Some((held.at, self.page.borrow().held()?))
    }
}
