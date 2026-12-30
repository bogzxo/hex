//! The pages of the Character Editor beside the rig, such as [`Outfit`](super::outfit::Outfit). A page has its state, says with the
//! parts of Horizon UI what stands at both sides of the viewport, and hears what somebody does there. The editor has the world, the
//! camera, the bar and the file.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::{Affine3A, Vec2, Vec3};
use horizon::scene::{EntityId, World};
use horizon_core::Rect;
use horizon_input::{Event, Key, Modifiers};
use horizon_ui::overlay::Shape;
use horizon_ui::pane::{Pane, Panes, UiPane};
use horizon_ui::view::{Asks, Parts, Said, View, ViewModel};
use horizon_ui::{Cursor, EventCtx, Paint, Theme};

use super::super::project_names::Index;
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

/// Which side of the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Left,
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
    /// The line at the foot, and whether that is bad news.
    fn status(&self) -> (String, bool);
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
    /// Writes what is different, but none of what it [`asks`](Self::asks) about.
    fn save(&mut self) -> Result<(), String>;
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
    /// A key that neither the panels nor the bar took.
    fn key(&mut self, _key: Key, _held: Modifiers) -> bool {
        false
    }
    /// What is drawn over the viewport.
    fn shapes(&self, _theme: &Theme, _model: &Affine3A) -> Vec<Shape> {
        vec![]
    }
}

/// One side of a page as a view of Horizon UI.
struct Half {
    page: Rc<RefCell<dyn PageModel>>,
    side: Side,
    asks: Asks,
}

impl Half {
    /// The page is another one. A [`View`] asks its model again after it was borrowed to be changed.
    fn touch(&mut self) {}
}

impl ViewModel for Half {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        self.page.borrow().build(self.side, parts);
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        self.page.borrow_mut().heard(self.side, part, said);
        ctx.redraw();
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

/// A page with its two panels.
pub(super) struct Paged {
    pub page: Rc<RefCell<dyn PageModel>>,
    panes: [UiPane<View<Half>>; 2],
    keys: Panes,
    /// The revision that the panels show, and the one that the figure does.
    seen: Option<u64>,
    shown: Option<u64>,
}

impl Paged {
    pub fn new(page: Rc<RefCell<dyn PageModel>>) -> Self {
        let half = |side| UiPane::new(View::of(Half { page: page.clone(), side, asks: Asks::default() }));
        Self { panes: [half(Side::Left), half(Side::Right)], page, keys: Panes::new(), seen: None, shown: None }
    }

    fn all(&self) -> [&Pane; 2] {
        let [left, right] = &self.panes;
        [left, right]
    }

    fn with_keys(&mut self) -> (&mut Panes, [&mut Pane; 2]) {
        let [left, right] = &mut self.panes;
        (&mut self.keys, [left, right])
    }

    fn refresh(&mut self) {
        let now = self.page.borrow().revision();
        if self.seen.replace(now) != Some(now) {
            self.panes.iter_mut().for_each(|pane| pane.get_mut().touch());
        }
    }

    /// Lets time pass, and puts on the figure what is different.
    pub fn tick(&mut self, ctx: &mut EventCtx, dt: f32, (world, figure): (&mut World, EntityId), sides: [Rect; 2]) {
        self.refresh();
        for (pane, side) in self.panes.iter_mut().zip(sides) {
            pane.place(side);
            pane.show(side.width >= LEAST);
        }
        let (keys, mut all) = self.with_keys();
        keys.tick(ctx, dt, &mut all);
        let now = self.page.borrow().revision();
        if self.shown.replace(now) != Some(now) {
            self.page.borrow_mut().show(world, figure, true);
            ctx.redraw();
        }
    }

    /// Another page comes in front.
    pub fn leave(&mut self, ctx: &mut EventCtx, world: &mut World, figure: EntityId) {
        let (keys, mut all) = self.with_keys();
        keys.go(ctx, None, &mut all);
        self.shown = None;
        self.page.borrow_mut().show(world, figure, false);
    }

    /// Whether one of the panels had the event.
    pub fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        self.refresh();
        let (keys, mut all) = self.with_keys();
        let had = keys.event(ctx, event, &mut all).is_some();
        self.refresh();
        had
    }

    pub fn paint(&self, ctx: &mut Paint<'_>) {
        self.keys.paint(ctx, &self.all());
    }

    pub fn accepts_text(&self) -> bool {
        self.keys.accepts_text(&self.all())
    }

    /// Whether the pointer is over a panel, or over what one has opened above the viewport.
    pub fn is_under_pointer(&self) -> bool {
        self.keys.over().is_some()
    }

    pub fn has_keyboard(&self) -> bool {
        self.keys.keyboard().is_some()
    }

    pub fn cursor(&self) -> Option<Cursor> {
        self.keys.cursor(&self.all())
    }

    pub fn tooltip_at(&self, point: Vec2) -> Option<String> {
        self.keys.tooltip_at(point, &self.all())
    }
}
