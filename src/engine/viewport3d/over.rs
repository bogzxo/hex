//! What stands over a 3D scene: the two plates with the menus that open from them, how much is drawn at the lower left, and the axes at
//! the lower right.

use horizon_ui::Widget;
use horizon_ui::look::Icon;
use horizon_ui::look::parts::Face;
use horizon_ui::view_axes::{self, ViewAxes};

use super::super::plates::{self, Item, Works, tool_item};
use super::super::{DETAIL_HINT, Popup, heading};
use super::*;

const LIGHTS: [(Light, &str); 3] = [(Light::Scene, "The Scene's Own"), (Light::Day, "Day"), (Light::Evening, "Evening")];
const QUALITIES: [(Quality3D, &str); 4] = [
    (Quality3D::Performance, "Performance"),
    (Quality3D::Balanced, "Balanced"),
    (Quality3D::Quality, "Quality"),
    (Quality3D::Cinematic, "Cinematic"),
];
/// The sides of the menu, each an axis with the end that one looks from, its name and its key.
const SIDES: [((usize, bool), &str, &str); 6] = [
    ((2, true), "Front", "Num 1"),
    ((2, false), "Back", ""),
    ((0, true), "Right", "Num 3"),
    ((0, false), "Left", ""),
    ((1, true), "Top", "Num 7"),
    ((1, false), "Bottom", ""),
];

fn name_of(quality: Quality3D) -> &'static str {
    QUALITIES.iter().find(|(own, _)| *own == quality).map_or("Auto", |(_, name)| name)
}

/// What an entry of a menu does, where its name doesn't say it all.
pub(in crate::engine) const fn says_of(hit: &Hit) -> Option<&'static str> {
    match hit {
        Hit::View3D(Chip::Wind) => Some(WIND_HINT),
        Hit::View3D(Chip::Detail) => Some(DETAIL_HINT),
        _ => None,
    }
}

impl Viewport3D {
    /// The quality that the scene is drawn with, which `own` one goes before.
    fn quality(&self, own: Quality3D) -> Quality3D {
        let scene = self.lit.0.first().map_or(Quality3D::Auto, |environment| environment.quality);
        let known = [own, scene, self.stage.for_card].into_iter().find(|quality| *quality != Quality3D::Auto);
        known.unwrap_or_default()
    }

    /// Whether something else is shown than the lit scene as the game has it.
    fn shows_another(&self) -> bool {
        self.stage.debug != DebugView::Lit || self.stage.frozen || self.stage.culls != [true; 2]
    }

    /// The part of the viewport below the plates.
    pub(super) fn under_the_plates(&self, area: Rect) -> Rect {
        Rect::new(area.x, area.y + self.top, area.width, (area.height - self.top).max(0.0))
    }
}

impl EngineWorkspaceView {
    /// What one works with. `snap` is what the step of the grid says.
    pub(super) fn tools_3d<'a>(&self, view: &Viewport3D, snap: &'a str) -> Vec<Item<'a>> {
        let works = if self.paintable().is_some() { Works::Painted } else { Works::Solid };
        let mut items: Vec<_> = Tool::ALL.into_iter().map(|(tool, ..)| tool_item(tool, self.viewport.tool, works)).collect();
        let marks = "Put down markers (M). M again chooses the kind";
        items.push(Item::sign(Icon::MARKER, self.places_marks(), Hit::PlaceMarks, marks));
        items.push(Item::Line);
        let face = Face::text(snap).with_icon(Icon::SNAP);
        items.push(Item::Button { face, is_on: view.grid.is_some(), hit: Hit::View3D(Chip::Grid), hint: STEPS_HINT });
        let axes = if view.own_axes { "Local" } else { "World" };
        items.push(Item::word(axes, view.own_axes, Hit::View3D(Chip::Axes), "Gizmo orientation, local or world (X)"));
        if self.chosen().len() > 1 {
            let hint = "Align, distribute or group what is selected";
            items.push(Item::menu("Arrange", false, Hit::Arrange(Arrange::Menu), hint));
        }
        items
    }

    /// How the scene is looked at.
    pub(super) fn looks_3d(&self, view: &Viewport3D) -> [Item<'static>; 6] {
        let stage = &view.stage;
        let shown = VIEWS.iter().find(|(shown, _)| *shown == stage.debug).map_or("Lit", |(_, name)| name);
        let is_own = stage.quality != Quality3D::Auto || view.own_detail;
        let is_lit = view.scene.light() != Light::Scene;
        let button = |chip| Hit::View3D(chip);
        [
            Item::menu(
                shown,
                view.shows_another(),
                button(Chip::Views),
                "View mode, what the viewport shows in place of the lit scene",
            ),
            Item::menu(
                name_of(view.quality(stage.quality)),
                is_own,
                button(Chip::Qualities),
                "Quality of this viewport. The game keeps that of the scene",
            ),
            Item::Line,
            Item::sign(
                Icon::SUN,
                is_lit,
                button(Chip::Lights),
                "Viewport lighting: the scene's own, a day or an evening to work in",
            ),
            Item::sign(Icon::CHART, view.counts, button(Chip::Counts), "Rendering statistics"),
            Item::sign(Icon::CAMERA, stage.camera.is_orthographic, button(Chip::Cameras), "Where the viewport looks from"),
        ]
    }

    pub(in crate::engine) fn view_menu(&self) -> Vec<(String, Hit)> {
        let entry = |name: &str, chip| (name.to_owned(), Hit::View3D(chip));
        let views = VIEWS.iter().map(|(shown, name)| entry(name, Chip::View(*shown)));
        let culls = CULLS.iter().enumerate().map(|(which, name)| entry(name, Chip::Culls(which)));
        let culls = [heading("Culling"), entry("Freeze Culling", Chip::Freeze)].into_iter().chain(culls);
        views.chain(culls).chain([heading("Motion"), entry("Realtime", Chip::Wind)]).collect()
    }

    pub(in crate::engine) fn quality_menu(&self) -> Vec<(String, Hit)> {
        let entry = |name: &str, chip| (name.to_owned(), Hit::View3D(chip));
        let own = QUALITIES.map(|(quality, name)| entry(name, Chip::Quality(quality)));
        let first = [entry("As the Scene Has It", Chip::AsTheScene), heading("Only in This Viewport")];
        first.into_iter().chain(own).chain([entry("Level of Detail...", Chip::Detail)]).collect()
    }

    pub(in crate::engine) fn light_menu(&self) -> Vec<(String, Hit)> {
        LIGHTS.map(|(light, name)| (name.to_owned(), Hit::View3D(Chip::Light(light)))).into()
    }

    pub(in crate::engine) fn camera_menu(&self) -> Vec<(String, Hit)> {
        let entry = |name: &str, chip| (name.to_owned(), Hit::View3D(chip));
        let mut entries = vec![entry("Frame All", Chip::Frame(true))];
        if self.selected().is_some() {
            entries.insert(0, entry("Frame Selected", Chip::Frame(false)));
            entries.push(("Align View to Selection".to_owned(), Hit::Arrange(Arrange::FromView)));
            entries.push(("Align with View".to_owned(), Hit::Arrange(Arrange::ToView)));
        }
        entries.push(heading("Look From"));
        entries.extend(SIDES.map(|((axis, is_ahead), name, _)| entry(name, Chip::Look(axis, is_ahead))));
        entries.push(heading("Projection"));
        entries.push(entry("Orthographic", Chip::Flat));
        entries
    }

    /// What stands at the end of an entry: its keys, or what it comes to.
    pub(in crate::engine) fn end_3d(&self, chip: Chip) -> &'static str {
        match chip {
            Chip::Frame(false) => "F",
            Chip::Frame(true) => "Shift+F",
            Chip::Flat => "Num 5",
            Chip::Look(axis, is_ahead) => SIDES.iter().find(|(side, ..)| *side == (axis, is_ahead)).map_or("", |(.., key)| key),
            Chip::AsTheScene => self.view3d.borrow().as_ref().map_or("", |view| name_of(view.quality(Quality3D::Auto))),
            _ => "",
        }
    }

    /// Whether an entry of these menus has a check, and room for one if it can have it.
    pub(in crate::engine) fn is_ticked_3d(&self, chip: Chip) -> Option<bool> {
        let view = self.view3d.borrow();
        let view = view.as_ref()?;
        let stage = &view.stage;
        match chip {
            Chip::View(shown) => Some(stage.debug == shown),
            Chip::Freeze => Some(stage.frozen),
            Chip::Culls(which) => Some(stage.culls[which]),
            Chip::Wind => Some(stage.wind.on),
            Chip::AsTheScene => Some(stage.quality == Quality3D::Auto && !view.own_detail),
            Chip::Quality(quality) => Some(stage.quality == quality),
            Chip::Detail => Some(view.sliders),
            Chip::Light(light) => Some(view.scene.light() == light),
            Chip::Flat => Some(stage.camera.is_orthographic),
            _ => None,
        }
    }

    /// How much is drawn, at the lower left, and all that the renderer counts while that is on. Above it is room from the height that
    /// comes back.
    pub(super) fn paint_numbers(&self, ctx: &mut Paint<'_>, area: Rect, view: &mut Viewport3D) -> f32 {
        view.stage.extractor.read_stats(&mut view.stats);
        let stats = &view.stats;
        let taken: f32 = stats.gpu_ms.iter().map(|(_, ms)| ms).sum();
        let time = if taken > 0.0 { format!("    {taken:.1} ms") } else { String::new() };
        let mut lines = vec![];
        if view.counts {
            let clusters = stats.clusters_hardware + stats.clusters_software;
            if let Some(left_out) = &stats.left_out {
                lines.extend(culling_lines(left_out));
                if !stats.gpu_ms.is_empty() {
                    lines.push(format!("Culling takes {:.2} ms of the GPU", stats.culling_ms()));
                }
            }
            lines.push(format!(
                "{} meshes    {} triangles    {} clusters    {:.1} px error    {} pages{time}",
                stats.instances,
                short(stats.triangles),
                short(clusters),
                stats.error_px,
                stats.pages_resident
            ));
        } else if stats.triangles > 0 {
            lines.push(format!("{} triangles{time}", short(stats.triangles)));
        }
        let size = plates::size_of_words(ctx.font, &lines);
        let top = area.bottom() - plates::AWAY - size.y;
        if lines.is_empty() || size.x > area.width || top < area.y {
            return area.bottom() - plates::AWAY;
        }
        plates::paint_words(ctx, Vec2::new(area.x + plates::AWAY, top), &lines);
        top - plates::APART
    }

    /// The axes as the view has them. Their ends look from there. Above them is room from the height that comes back.
    pub(super) fn paint_axes(&self, ctx: &mut Paint<'_>, area: Rect, view: &Viewport3D, hits: &mut Vec<Region>) -> f32 {
        let side = view_axes::SIDE;
        let corner = area.max() - Vec2::splat(plates::AWAY + side);
        let place = Rect::from_min_size(corner, Vec2::splat(side));
        // In a small viewport they would stand before the scene.
        if area.size().min_element() < side * 4.0 {
            return area.bottom() - plates::AWAY;
        }
        let mut axes = ViewAxes::new(view.stage.camera.rotation());
        axes.over = self.hover.filter(|point| place.contains(*point) && !view.stage.is_held());
        for end in view_axes::ends(place, axes.turn) {
            // Those behind are only there while the pointer is.
            if end.is_ahead || axes.over.is_some() {
                let key = SIDES.iter().find(|(own, ..)| *own == (end.axis, end.is_ahead)).map_or("", |(.., key)| key);
                let key = if key.is_empty() { String::new() } else { format!(" ({key})") };
                let hint = format!("{} view{key}", end.side());
                hits.push(Region::new(end.area(), Hit::View3D(Chip::Look(end.axis, end.is_ahead)), hint));
            }
        }
        self.toolbars.borrow_mut().extend(axes.access_node(place));
        axes.paint(&mut Paint { canvas: &mut *ctx.canvas, bounds: place, focused: false, ..*ctx });
        place.y - plates::APART
    }

    /// Opens a menu of the plates, or closes it again.
    pub(super) fn turn_menu(&mut self, menu: Popup) {
        let is_open = self.popup.as_ref().is_some_and(|open| open.opened_by() == menu.opened_by());
        self.popup = (!is_open).then_some(menu);
    }
}

#[cfg(test)]
mod tests {
    use horizon::scene_view::ViewCamera;
    use horizon_input::InputEvent;
    use horizon_ui::accessibility::Role;

    use super::*;
    use crate::engine::script_saved_tests::Shown;

    /// A scene that was drawn once, so that its viewport is there.
    fn shown() -> Shown {
        let mut shown = Shown::new("scene 3d\nentity A {\n}\nentity B {\n    position: (2, 0, 0),\n}\n");
        settings(&shown);
        shown.frame();
        shown
    }

    /// What the next frame is drawn with.
    fn settings(shown: &Shown) -> Settings3D {
        let mut frame = Frame::default();
        shown.view().draw_3d(None, &mut frame);
        frame.world3d.expect("a 3D scene is open").views[0].settings.clone()
    }

    fn click(shown: &mut Shown, chip: Chip) {
        let area = shown.area(|hit| *hit == Hit::View3D(chip));
        // A pointer is somewhere before it presses, and some parts are only there while it is over them.
        shown.send(InputEvent::moved(area.center()));
        shown.click(area.center());
    }

    fn camera(shown: &Shown) -> ViewCamera {
        shown.view().view3d.borrow().as_ref().unwrap().stage.camera.clone()
    }

    #[test]
    fn a_menu_of_the_plates_opens_and_an_entry_closes_it() {
        let mut shown = shown();
        let light = |shown: &Shown| shown.view().view3d.borrow().as_ref().unwrap().scene.light();
        click(&mut shown, Chip::Lights);
        assert!(shown.view().popup.is_some());
        assert_eq!(shown.view().is_ticked_3d(Chip::Light(Light::Scene)), Some(true));
        click(&mut shown, Chip::Light(Light::Evening));
        assert!(shown.view().popup.is_none() && light(&shown) == Light::Evening);
        // What opened a menu closes it too.
        click(&mut shown, Chip::Cameras);
        assert!(shown.view().popup.is_some());
        click(&mut shown, Chip::Cameras);
        assert!(shown.view().popup.is_none() && light(&shown) == Light::Evening);
    }

    #[test]
    fn a_viewport_is_drawn_with_a_quality_of_its_own() {
        let mut shown = shown();
        let before = shown.source();
        let usual = settings(&shown).threshold_px;
        for (quality, name) in QUALITIES {
            click(&mut shown, Chip::Qualities);
            click(&mut shown, Chip::Quality(quality));
            assert_eq!(settings(&shown).threshold_px, quality.settings().unwrap().threshold_px, "{name}");
            let shows = shown.area(|hit| *hit == Hit::View3D(Chip::Qualities));
            let bars = shown.view().toolbars.borrow();
            let button = bars.iter().find_map(|bar| bar.find(Role::Button, name)).expect("the plate names it");
            assert_eq!(button.bounds, shows);
        }
        click(&mut shown, Chip::Qualities);
        click(&mut shown, Chip::AsTheScene);
        assert_eq!(settings(&shown).threshold_px, usual);
        assert_eq!(shown.source(), before, "the scene and the game keep theirs");
    }

    #[test]
    fn the_view_looks_from_each_side() {
        let mut shown = shown();
        for ((axis, is_ahead), name, _) in SIDES {
            click(&mut shown, Chip::Cameras);
            // The end of the axes is there too, and the menu lies over it.
            click(&mut shown, Chip::Look(axis, is_ahead));
            let side = if is_ahead { Vec3::AXES[axis] } else { -Vec3::AXES[axis] };
            assert!(camera(&shown).ahead().dot(side) < -0.99, "{name}: {:?}", camera(&shown).ahead());
        }
        click(&mut shown, Chip::Cameras);
        click(&mut shown, Chip::Flat);
        assert!(camera(&shown).is_orthographic && shown.view().is_ticked_3d(Chip::Flat) == Some(true));
    }

    #[test]
    fn the_axes_in_the_corner_look_from_their_ends() {
        let mut shown = shown();
        click(&mut shown, Chip::Look(0, true));
        assert!(camera(&shown).ahead().dot(Vec3::X) < -0.99);
        // The pointer is over them now, and the ends behind are there too.
        click(&mut shown, Chip::Look(2, false));
        assert!(camera(&shown).ahead().dot(Vec3::Z) > 0.99);
    }

    #[test]
    fn panels_open_below_the_plates_however_narrow_the_view_is() {
        let shown = shown();
        let view = shown.view();
        let held = view.view3d.borrow();
        let held = held.as_ref().unwrap();
        let (tools, looks) = (view.tools_3d(held, "0.25 m"), view.looks_3d(held));
        for (wide, rows) in [(1200.0, 1.0), (460.0, 2.0)] {
            let area = Rect::new(250.0, 90.0, wide, 600.0);
            let below = Plates::new(&horizon_graphics::Font::ui(), area, &tools, &looks).below;
            assert!(below > area.y + 36.0 * rows && below < area.y + 60.0 * rows, "{wide}: {below}");
        }
        let looks = shown.area(|hit| *hit == Hit::View3D(Chip::Views));
        let panel = panel(held.under_the_plates(view.view_area.get()));
        assert!(panel.y >= looks.bottom() && panel.y < looks.bottom() + 24.0, "{panel:?} below {looks:?}");
    }

    #[test]
    fn arrange_is_there_once_several_are_selected() {
        let mut shown = shown();
        let is_there = |shown: &Shown| shown.view().hits.borrow().iter().any(|region| region.hit == Hit::Arrange(Arrange::Menu));
        assert!(!is_there(&shown));
        shown.view_mut().choose(vec![0, 1]);
        shown.frame();
        assert!(is_there(&shown));
    }

    #[test]
    fn a_screen_reader_hears_every_button_of_the_plates() {
        let shown = shown();
        let bars = shown.view().toolbars.borrow();
        assert_eq!(bars.iter().map(|bar| bar.name.as_str()).collect::<Vec<_>>(), ["Look from", "Tools", "View"]);
        assert!(bars.iter().all(|bar| bar.nameless().is_empty()));
        let find = |name| bars.iter().find_map(|bar| bar.find(Role::Button, name)).expect(name);
        assert_eq!(find("Rotate").keys, "E");
        assert_eq!(find("Viewport lighting").is_checked, Some(false));
        assert_eq!(find("Lit").is_expanded, Some(false));
    }
}
