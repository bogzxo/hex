//! What all pages of the Character Editor share: the bar at the top with the pages, undo and Save, the buttons over the viewport for the
//! side one looks from and for how it is drawn, and the bar below it for the motion, the light and the weather.
//!
//! They show what the [tab](super::tab) tells them, and what somebody asks for with them comes back as a [`Want`].

use std::cell::RefCell;
use std::rc::Rc;

use glam::Vec2;
use horizon::components3d::{BlockKind3D, Quality3D};
use horizon::render3d::DebugView;
use horizon_core::Rect;
use horizon_input::Modifiers;
use horizon_ui::EventCtx;
use horizon_ui::controls::Tool;
use horizon_ui::look::{Icon, line};
use horizon_ui::look::parts::Variant;
use horizon_ui::menus::MenuEntries;
use horizon_ui::pane::{Pane, UiPane};
use horizon_ui::view::{Asks, Parts, Said, View, ViewModel};

use super::super::material3d::PreviewOn;
use super::super::viewport3d::{QUALITIES, VIEWS, quality_name};
use super::motion::{LIGHTS, Light, RAINS, WINDS};
use super::page::Page;
use super::{Press, Stage};

/// The room between the viewport's edge and the buttons over it.
const AWAY: f32 = 12.0;
/// How far the figure is away in the menu for it, in metres.
const DISTANCES: [f32; 6] = [1.5, 3.0, 6.0, 12.0, 25.0, 50.0];
/// The same for a shape with a material.
const NEAR: [f32; 6] = [0.3, 0.6, 1.0, 2.0, 4.0, 10.0];
/// What a material can be seen on.
const SHAPES: [(BlockKind3D, &str); 3] = [(BlockKind3D::Sphere, "Sphere"), (BlockKind3D::Box, "Cube"), (BlockKind3D::Cylinder, "Cylinder")];
/// The width of the slider for the time of a clip.
const TIME: [f32; 2] = [72.0, 420.0];

const TOOLS: &str = "tools";
const PLAYS: &str = "plays";
const MOMENT: &str = "moment";
const AROUND: &str = "around";

/// The side of a figure that one sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Facing {
    Front,
    Side,
    Back,
    Top,
}

impl Facing {
    pub const ALL: [Self; 3] = [Self::Front, Self::Side, Self::Back];

    const fn name(self) -> &'static str {
        match self {
            Self::Front => "Front",
            Self::Side => "Side",
            Self::Back => "Back",
            Self::Top => "Top",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HairOverlay {
    Mirror,
    Regions,
    Guides,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HairButtons {
    pub mirror: Option<bool>,
    pub regions: bool,
    pub guides: bool,
}

/// What somebody asked for with one of the bars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Want {
    Page(Page),
    /// From something that was opened from the page to the page again.
    Back,
    /// A button that only the page of the rig has.
    Rig(Press),
    Undo,
    Redo,
    Compare,
    Save,
    Look(Facing),
    HairOverlay(HairOverlay),
    /// What a material is shown on.
    Shape(BlockKind3D),
    PreviewOn(PreviewOn),
    Turn,
    View(DebugView),
    Quality(Quality3D),
    Play,
    Clip(usize),
    /// How far a clip is, from 0 to 1.
    Moment(f32),
    Light(Light),
    /// Numbers in [`WINDS`] and [`RAINS`].
    Wind(usize),
    Rain(usize),
    /// Metres from the figure.
    Distance(f32),
}

/// What a button of a bar does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    Nothing,
    Wants(Want),
    Opens(List),
}

/// The menus of the bars.
#[derive(Clone, Copy, Debug, PartialEq)]
enum List {
    Views,
    Qualities,
    Clips,
    Lights,
    Winds,
    Rains,
    Distances,
}

/// What the page of the rig has in the bar beside the pages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RigTools {
    pub stage: Stage,
    pub is_mirrored: bool,
    /// Whether there are manual mappings to discard.
    pub is_mapped_by_hand: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct BarNow {
    pub page: Page,
    /// Without the pages, for a file that has only one.
    pub is_alone: bool,
    /// The page that this was opened from, which has its place in the bar.
    pub back: Option<&'static str>,
    /// What is edited, in a few words.
    pub title: String,
    pub steps: [bool; 2],
    /// Whether the last saved state is shown in place of the changes. `None` for a page that can't.
    pub compares: Option<bool>,
    pub is_changed: bool,
    pub rig: Option<RigTools>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ViewNow {
    /// Why there is no figure yet, in place of the buttons.
    pub says: String,
    pub facing: Option<Facing>,
    pub facing_tools: bool,
    /// What a material is on, in place of the sides of a figure.
    pub shape: Option<BlockKind3D>,
    pub preview: Option<(PreviewOn, bool)>,
    pub turns: bool,
    pub view: DebugView,
    pub quality: Quality3D,
    pub hair_buttons: Option<HairButtons>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct MotionNow {
    /// Without clips and wind, for something that has no use for them.
    pub is_still: bool,
    pub plays: bool,
    pub clips: Rc<[String]>,
    pub clip: usize,
    /// From 0 to 1, and in seconds.
    pub moment: f32,
    pub seconds: f32,
    pub light: Light,
    pub wind: usize,
    pub rain: usize,
    /// In tenths of a metre, so that it isn't another one with each frame.
    pub distance: u32,
}

impl Default for MotionNow {
    fn default() -> Self {
        Self { is_still: false, plays: false, clips: Rc::new([]), clip: 0, moment: 0.0, seconds: 0.0, light: Light::default(), wind: 0, rain: 0, distance: 0 }
    }
}

#[derive(Default)]
struct State {
    bar: BarNow,
    view: ViewNow,
    motion: MotionNow,
    wants: Vec<Want>,
    save_keys: String,
}

/// One of the bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strip {
    Bar,
    Sides,
    Looks,
    Motion,
}

struct Shown {
    state: Rc<RefCell<State>>,
    strip: Strip,
    asks: Asks,
}

/// Metres as a menu says them.
fn metres(distance: f32) -> String {
    if distance.fract() == 0.0 { format!("{distance:.0} m") } else { format!("{distance:.1} m") }
}

impl BarNow {
    fn tools(&self, save_keys: &str) -> Vec<(Tool, Does)> {
        let mut tools = vec![];
        if let Some(back) = self.back {
            let tool = Tool::new("", format!("Back to {back}")).with_variant(Variant::Secondary).with_keys("Escape");
            tools.push((tool, Does::Wants(Want::Back)));
        }
        for page in Page::ALL.into_iter().filter(|_| self.back.is_none() && !self.is_alone) {
            let tool = Tool::new("", page.name()).chosen(page == self.page).with_tip(page.hint());
            tools.push((tool, Does::Wants(Want::Page(page))));
        }
        if let Some(rig) = self.rig {
            for (at, stage) in Stage::ALL.into_iter().enumerate() {
                let tool = Tool::new("", stage.name()).chosen(stage == rig.stage).with_tip(stage.hint());
                tools.push((if at == 0 { tool.apart() } else { tool }, Does::Wants(Want::Rig(Press::Stage(stage)))));
            }
            let mirror = Tool::new("", "Mirror").chosen(rig.is_mirrored).with_tip("Applies each edit to the opposite side as well");
            tools.push((mirror.apart(), Does::Wants(Want::Rig(Press::Mirror))));
            let why = if rig.is_mapped_by_hand { "" } else { "All bones are mapped automatically" };
            let map = Tool::new("", "Auto-Map").with_tip("Discards manual mappings and maps all bones again").off_because(why);
            tools.push((map, Does::Wants(Want::Rig(Press::AutoMap))));
        }
        if !self.title.is_empty() {
            let title = Tool::words(self.title.as_str());
            tools.push((if tools.is_empty() { title } else { title.apart() }, Does::Nothing));
        }
        let [undo, redo] = self.steps;
        tools.push((Tool::new("", "Undo").with_keys("Ctrl+Z").off(!undo).at_end(), Does::Wants(Want::Undo)));
        tools.push((Tool::new("", "Redo").off(!redo).with_tip("Redo (Ctrl+Y)"), Does::Wants(Want::Redo)));
        if let Some(compares) = self.compares {
            let compare = Tool::new("", "Compare").with_keys("C").chosen(compares);
            tools.push((compare.with_tip("Shows the last saved state. Hold C to compare briefly."), Does::Wants(Want::Compare)));
        }
        let tip = if save_keys.is_empty() { "Save the changed files".into() } else { format!("Save the changed files ({save_keys})") };
        let save = Tool::new("", "Save").with_variant(Variant::Primary).with_tip(tip);
        tools.push((save.off_because(if self.is_changed { "" } else { "No changes" }), Does::Wants(Want::Save)));
        tools
    }
}

impl ViewNow {
    fn sides(&self) -> Vec<(Tool, Does)> {
        if !self.says.is_empty() {
            return vec![(Tool::words(self.says.as_str()).with_tip(self.says.as_str()), Does::Nothing)];
        }
        let side = |side: Facing| {
            let tool = Tool::new("", side.name()).chosen(self.facing == Some(side) && !self.turns);
            (tool, Does::Wants(Want::Look(side)))
        };
        let shape = |(shape, name): (BlockKind3D, &str)| (Tool::new("", name).chosen(self.shape == Some(shape)), Does::Wants(Want::Shape(shape)));
        let mut tools = vec![];
        if let Some((on, has_garment)) = self.preview {
            let garment = Tool::new("", "On Garment").chosen(on == PreviewOn::Garment)
                .off_because(if has_garment { "" } else { "Import a garment in Outfit first" });
            let object = Tool::new("", "On Object").chosen(on == PreviewOn::Object);
            tools.push((garment, Does::Wants(Want::PreviewOn(PreviewOn::Garment))));
            tools.push((object, Does::Wants(Want::PreviewOn(PreviewOn::Object))));
        }
        if self.shape.is_some() {
            tools.extend(SHAPES.map(shape));
        } else if self.facing_tools || self.preview.is_none() {
            tools.extend(Facing::ALL.map(side));
        }
        if let Some(hair) = self.hair_buttons {
            tools.push(side(Facing::Top));
            if let Some(mirror) = hair.mirror {
                tools.push((Tool::new("", "Mirror").chosen(mirror).apart().with_tip("Apply the brush to both sides"), Does::Wants(Want::HairOverlay(HairOverlay::Mirror))));
            }
        }
        let tip = if self.shape.is_some() { "Turns the shape around" } else { "Turns the model around" };
        let turn = Tool::new("", "Turn").chosen(self.turns).apart().with_tip(tip);
        tools.push((turn, Does::Wants(Want::Turn)));
        tools
    }

    fn looks(&self) -> Vec<(Tool, Does)> {
        let view = VIEWS.iter().find(|(view, _)| *view == self.view).map_or("Lit", |(_, name)| *name);
        let opens = |text: &str, tip: &str| Tool { opens: true, ..Tool::new("", text).with_tip(tip) };
        let mut tools = Vec::new();
        if let Some(hair) = self.hair_buttons {
            tools.extend([
                (Tool::new("", "Regions").chosen(hair.regions).with_tip("Show the selected Hair region"), Does::Wants(Want::HairOverlay(HairOverlay::Regions))),
                (Tool::new("", "Guides").chosen(hair.guides).with_tip("Draw the hair guides over the model"), Does::Wants(Want::HairOverlay(HairOverlay::Guides))),
            ]);
        }
        tools.extend([
            (opens(view, "View mode"), Does::Opens(List::Views)),
            (opens(quality_name(self.quality), "Quality of this viewport"), Does::Opens(List::Qualities)),
        ]);
        tools
    }
}

impl MotionNow {
    fn plays(&self) -> Vec<(Tool, Does)> {
        let is_still = self.clip == 0;
        let (icon, tip) = if self.plays { (Icon::PAUSE, "Pause") } else { (Icon::PLAY, "Play") };
        let play = Tool::new("", "").with_icon(Some(icon)).with_variant(Variant::Secondary).with_tip(tip);
        let clip = self.clips.get(self.clip).map_or("Bind Pose", String::as_str);
        vec![
            (play.off_because(if is_still { "Select a clip first" } else { "" }), Does::Wants(Want::Play)),
            (Tool::opens("", clip).with_tip("Clip"), Does::Opens(List::Clips)),
        ]
    }

    fn around(&self) -> Vec<(Tool, Does)> {
        let opens = |label: &str, text: &str, list| (Tool { opens: true, ..Tool::new("", text).labelled(label) }, Does::Opens(list));
        let mut tools = vec![opens("Light", self.light.name(), List::Lights)];
        if !self.is_still {
            tools.push(opens("Wind", WINDS.get(self.wind).map_or("", |(name, _)| name), List::Winds));
        }
        tools.push(opens("Rain", RAINS.get(self.rain).map_or("", |(name, _)| name), List::Rains));
        tools.push(opens("Distance", &format!("{:.1} m", self.distance as f32 / 10.0), List::Distances));
        tools
    }
}

impl State {
    /// The buttons of a part with what they do. Their ids are their numbers.
    fn tools(&self, strip: Strip, part: &str) -> Vec<(Tool, Does)> {
        let mut tools = match (strip, part) {
            (Strip::Bar, _) => self.bar.tools(&self.save_keys),
            (Strip::Sides, _) => self.view.sides(),
            (Strip::Looks, _) => self.view.looks(),
            (Strip::Motion, PLAYS) => self.motion.plays(),
            (Strip::Motion, _) => self.motion.around(),
        };
        for (at, (tool, does)) in tools.iter_mut().enumerate() {
            if *does != Does::Nothing {
                tool.id = at.to_string();
            }
        }
        tools
    }

    fn list(&self, list: List) -> MenuEntries<Want> {
        let mut menu = MenuEntries::new();
        let mut add = |name: &str, want, is_chosen| menu.add(name, want).checked = is_chosen;
        match list {
            List::Views => VIEWS.iter().for_each(|(view, name)| add(name, Want::View(*view), *view == self.view.view)),
            List::Qualities => {
                add("Auto", Want::Quality(Quality3D::Auto), self.view.quality == Quality3D::Auto);
                QUALITIES.iter().for_each(|(quality, name)| add(name, Want::Quality(*quality), *quality == self.view.quality));
            }
            List::Clips => self.motion.clips.iter().enumerate().for_each(|(at, name)| add(name, Want::Clip(at), at == self.motion.clip)),
            List::Lights => LIGHTS.into_iter().for_each(|light| add(light.name(), Want::Light(light), light == self.motion.light)),
            List::Winds => WINDS.iter().enumerate().for_each(|(at, (name, _))| add(name, Want::Wind(at), at == self.motion.wind)),
            List::Rains => RAINS.iter().enumerate().for_each(|(at, (name, _))| add(name, Want::Rain(at), at == self.motion.rain)),
            List::Distances => if self.motion.is_still { NEAR } else { DISTANCES }.into_iter().for_each(|far| add(&metres(far), Want::Distance(far), (far * 10.0).round() as u32 == self.motion.distance)),
        }
        menu
    }
}

impl Shown {
    fn tools(&self, part: &str) -> Vec<Tool> {
        self.state.borrow().tools(self.strip, part).into_iter().map(|(tool, _)| tool).collect()
    }

    /// The bar shows something else. A [`View`] asks its model again after it was borrowed to be changed.
    fn touch(&mut self) {}
}

impl ViewModel for Shown {
    type Pick = Want;

    fn build(&self, parts: &mut Parts) {
        if matches!(self.strip, Strip::Sides | Strip::Looks) {
            parts.on_a_plate();
        }
        if self.strip != Strip::Motion {
            return parts.tools(TOOLS, self.tools(TOOLS));
        }
        let (moment, says, is_still) = {
            let motion = &self.state.borrow().motion;
            (motion.moment, format!("Time in the clip: {:.2} s", motion.seconds), motion.is_still)
        };
        if is_still {
            return parts.tools(AROUND, self.tools(AROUND));
        }
        parts.tools(PLAYS, self.tools(PLAYS));
        parts.along_in(TIME[0], TIME[1]);
        parts.slider(MOMENT, moment, says);
        parts.along();
        parts.tools(AROUND, self.tools(AROUND));
    }

    fn heard(&mut self, part: &'static str, said: Said, ctx: &mut EventCtx) {
        match said {
            Said::Pressed(id) => {
                let Ok(at) = id.parse::<usize>() else { return };
                let does = self.state.borrow().tools(self.strip, part).get(at).map(|(_, does)| *does);
                match does {
                    Some(Does::Wants(want)) => self.state.borrow_mut().wants.push(want),
                    Some(Does::Opens(_)) => self.asks.menu(part, at),
                    _ => {}
                }
            }
            Said::Slid(moment) => self.state.borrow_mut().wants.push(Want::Moment(moment)),
            _ => return,
        }
        ctx.redraw();
    }

    fn menu(&self, part: &'static str, at: Option<usize>) -> MenuEntries<Want> {
        let state = self.state.borrow();
        let does = at.and_then(|at| state.tools(self.strip, part).get(at).map(|(_, does)| *does));
        if let Some(Does::Opens(list)) = does { state.list(list) } else { MenuEntries::new() }
    }

    fn picked(&mut self, want: Want, ctx: &mut EventCtx) {
        self.state.borrow_mut().wants.push(want);
        ctx.redraw();
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }
}

/// Where the bars are.
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    pub bar: Rect,
    pub view: Rect,
    /// Empty on a page without motion.
    pub motion: Rect,
}

pub(super) struct Desk {
    state: Rc<RefCell<State>>,
    bar: UiPane<View<Shown>>,
    sides: UiPane<View<Shown>>,
    looks: UiPane<View<Shown>>,
    motion: UiPane<View<Shown>>,
}

impl Default for Desk {
    fn default() -> Self {
        let state = Rc::new(RefCell::new(State::default()));
        let of = |strip| UiPane::new(View::of(Shown { state: state.clone(), strip, asks: Asks::default() }));
        let [bar, sides, looks, motion] = [Strip::Bar, Strip::Sides, Strip::Looks, Strip::Motion].map(of);
        Self { state, bar, sides, looks, motion }
    }
}

/// Whether it is another one now.
fn put<T: PartialEq>(there: &mut T, new: T) -> bool {
    let is_new = *there != new;
    *there = new;
    is_new
}

/// The controls of a strip use their own height. Center the first row in the room allotted to it.
fn place_strip(pane: &mut UiPane<View<Shown>>, area: Rect, parts: &[&'static str]) {
    let at = parts.iter().find_map(|part| pane.get().button_place(area, part, 0));
    let down = at.map_or(0.0, |button| (area.center().y - button.center().y).round().max(0.0));
    pane.place(Rect { y: area.y + down, height: (area.height - down).max(0.0), ..area });
}

impl Desk {
    pub fn set_save_shortcut(&mut self, keys: &str) {
        let mut state = self.state.borrow_mut();
        if state.save_keys != keys {
            state.save_keys = keys.to_owned();
            drop(state);
            self.bar.get_mut().touch();
        }
    }

    /// Shows how it stands now. Only a bar with something new is drawn again.
    pub fn tell(&mut self, bar: BarNow, view: ViewNow, motion: MotionNow) {
        let (is_bar, is_view, is_motion) = {
            let state = &mut *self.state.borrow_mut();
            (put(&mut state.bar, bar), put(&mut state.view, view), put(&mut state.motion, motion))
        };
        if is_bar {
            self.bar.get_mut().touch();
        }
        if is_view {
            self.sides.get_mut().touch();
            self.looks.get_mut().touch();
        }
        if is_motion {
            self.motion.get_mut().touch();
        }
    }

    pub fn place(&mut self, room: Room) {
        // The lines that part them from the rest are beside them.
        let bar = Rect { height: (room.bar.height - line::THIN).max(0.0), ..room.bar };
        let motion = Rect { y: room.motion.y + line::THIN, height: (room.motion.height - line::THIN).max(0.0), ..room.motion };
        place_strip(&mut self.bar, bar, &[TOOLS]);
        place_strip(&mut self.motion, motion, &[PLAYS, AROUND]);
        self.motion.show(room.motion.height > 0.0);
        let view = room.view;
        let most = (view.width - AWAY * 2.0).max(0.0);
        let [sides, looks] = [&self.sides, &self.looks].map(|plate| plate.get().plate_size(most));
        self.sides.place(Rect::from_min_size(view.min() + Vec2::splat(AWAY), sides.min(Vec2::new(most, f32::MAX))));
        // Without room for both in one row the second one stands below the first.
        let fits = sides.x + looks.x + AWAY <= most;
        let down = AWAY + if fits { 0.0 } else { sides.y + AWAY * 0.5 };
        let left = if fits { view.right() - AWAY - looks.x } else { view.x + AWAY };
        self.looks.place(Rect::from_min_size(Vec2::new(left, view.y + down), looks));
        let has_room = view.height > AWAY * 3.0 + sides.y + looks.y;
        let has_figure = self.state.borrow().view.says.is_empty();
        self.sides.show(has_room);
        self.looks.show(has_room && has_figure && looks.x <= most);
    }

    /// The bars in the order in which Tab goes through them. What a page has of its own comes after the first.
    pub fn panes(&mut self) -> [&mut Pane; 4] {
        [&mut self.bar, &mut self.sides, &mut self.looks, &mut self.motion]
    }

    pub fn all(&self) -> [&Pane; 4] {
        [&self.bar, &self.sides, &self.looks, &self.motion]
    }

    pub fn take(&mut self) -> Vec<Want> {
        std::mem::take(&mut self.state.borrow_mut().wants)
    }

    #[cfg(test)]
    pub fn button(&self, want: Want) -> Vec2 {
        for (strip, pane, part) in [
            (Strip::Bar, &self.bar, TOOLS),
            (Strip::Sides, &self.sides, TOOLS),
            (Strip::Looks, &self.looks, TOOLS),
            (Strip::Motion, &self.motion, PLAYS),
            (Strip::Motion, &self.motion, AROUND),
        ] {
            let at = self.state.borrow().tools(strip, part).iter().position(|(_, does)| *does == Does::Wants(want));
            if let Some(at) = at {
                return pane.get().button_place(pane.area(), part, at).expect("a place").center();
            }
        }
        panic!("no button for {want:?}");
    }
}

/// Whether a key alone is a shortcut, and no letter with another one held.
pub(super) fn is_plain(held: Modifiers) -> bool {
    !held.primary() && !held.alt && !held.shift
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_menu_has_what_is_chosen_ticked_and_every_button_says_what_it_does() {
        let state = State { motion: MotionNow { clips: Rc::new(["Bind Pose".into(), "idle".into()]), clip: 1, distance: 30, ..MotionNow::default() }, ..State::default() };
        for list in [List::Views, List::Qualities, List::Clips, List::Lights, List::Winds, List::Rains, List::Distances] {
            assert_eq!(state.list(list).items().filter(|entry| entry.checked).count(), 1, "{list:?}");
        }
        let bar = BarNow { steps: [true, false], compares: Some(false), ..BarNow::default() };
        let names: Vec<_> = bar.tools("").into_iter().map(|(tool, _)| (tool.text, tool.is_off)).collect();
        let last = &names[names.len() - 4..];
        assert_eq!(last, [("Undo", false), ("Redo", true), ("Compare", false), ("Save", true)].map(|(name, is_off)| (name.to_owned(), is_off)));
        assert!(BarNow::default().tools("").iter().all(|(tool, _)| tool.text != "Compare"), "a page that can't compare has no button for it");
    }
}
