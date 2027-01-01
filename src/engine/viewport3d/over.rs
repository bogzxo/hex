//! What stands over a 3D scene: the two plates with the menus that open from them, and what the overlay of Horizon draws over it, such
//! as how much is drawn, the axes, the icons and the handles.

use glam::Affine3A;
use horizon_graphics::Font;
use horizon_ui::Theme;
use horizon_ui::look::Icon;
use horizon_ui::look::parts::Face;
use horizon_ui::overlay::{Form, OnScene, Shape};
use horizon_ui::view_axes;

use super::super::plates::{Item, Works, tool_item};
use super::super::{DETAIL_HINT, Popup, heading};
use super::*;

const LIGHTS: [(Light, &str); 3] = [(Light::Scene, "Scene Lighting"), (Light::Day, "Day"), (Light::Evening, "Evening")];
pub(in crate::engine) const QUALITIES: [(Quality3D, &str); 4] = [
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

struct ToolbarTool {
    name: &'static str,
    group: &'static str,
    hit: Hit,
    hint: &'static str,
    face: for<'a> fn(&Viewport3D, &'a str) -> Face<'a>,
    shown: fn(&EngineWorkspaceView, &Viewport3D) -> Option<bool>,
}

const TOOLS: &[ToolbarTool] = &[
    ToolbarTool {
        name: "Place Markers", group: "Tools", hit: Hit::PlaceMarks,
        hint: "Place markers (M). Press M again to select the type.",
        face: |_, _| Face::icon(Icon::MARKER), shown: |editor, _| Some(editor.places_marks()),
    },
    ToolbarTool {
        name: "Grid Snap", group: "Arrange", hit: Hit::View3D(Chip::Grid), hint: STEPS_HINT,
        face: |_, snap| Face::text(snap).with_icon(Icon::SNAP), shown: |_, view| Some(view.grid.is_some()),
    },
    ToolbarTool {
        name: "Local Gizmo Axes", group: "Arrange", hit: Hit::View3D(Chip::Axes),
        hint: "Gizmo space: local or world (X)",
        face: |view, _| Face::text(if view.own_axes { "Local" } else { "World" }), shown: |_, view| Some(view.own_axes),
    },
    ToolbarTool {
        name: "Growth", group: "Tools", hit: Hit::View3D(Chip::Growth),
        hint: "Grow and paint moss, ivy, lichen or grass on the selected model",
        face: |_, _| Face::text("Growth"), shown: |editor, view| editor.can_grow().then_some(view.growing.is_some()),
    },
    ToolbarTool {
        name: "Ruler", group: "Measure", hit: Hit::View3D(Chip::Ruler), hint: "Ruler: measure between points",
        face: |_, _| Face::icon(Icon::MEASURE), shown: |_, view| Some(view.ruler.active),
    },
    ToolbarTool {
        name: "Arrange", group: "Arrange", hit: Hit::Arrange(Arrange::Menu),
        hint: "Align, distribute or group what is selected",
        face: |_, _| Face::text("Arrange").that_opens(), shown: |editor, _| (editor.chosen().len() > 1).then_some(false),
    },
    ToolbarTool {
        name: "Isolate", group: "View", hit: Hit::Arrange(Arrange::Isolate), hint: "Isolate selection (Shift+H)",
        face: |_, _| Face::icon(Icon::EYE),
        shown: |editor, view| {
            (!editor.running && (editor.selected().is_some() || view.scene.isolation_counts().is_some())).then_some(view.scene.isolation_counts().is_some())
        },
    },
];

pub(in crate::engine) fn quality_name(quality: Quality3D) -> &'static str {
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

/// How much is drawn, and all that the renderer counts while that is on.
fn numbers(view: &Viewport3D) -> Plate {
    let (stats, plate) = (&view.stats, Plate::new(PlateCorner::BottomLeft));
    let mut plate = plate;
    if view.lighting[1..].contains(&true) {
        use horizon::render3d::RayStatus3D;
        let rays = &stats.rays;
        let state = match rays.status {
            RayStatus3D::Off => "Waiting for the renderer".to_owned(),
            RayStatus3D::Unsupported => "Ray tracing unavailable on this device".to_owned(),
            RayStatus3D::Loading => format!("{}   Loading ray geometry   {} pending", rays.backend, rays.pending),
            RayStatus3D::NoGeometry => format!("{}   No opaque ray casters in range", rays.backend),
            RayStatus3D::Ready | RayStatus3D::Limited => {
                let effects = [(rays.sun_shadows, "Sun shadows"), (rays.rtxgi, "RTXGI"), (rays.reflections, "Reflections")];
                let active = effects.into_iter().filter_map(|(on, name)| on.then_some(name)).collect::<Vec<_>>();
                let effect = if active.is_empty() { "No active ray effects".to_owned() } else { active.join(" + ") };
                let limited = if rays.skipped > 0 { format!("   {} skipped", rays.skipped) } else { String::new() };
                format!("{}   {effect}{limited}", rays.backend)
            }
        };
        plate = plate.line(state);
        if let Some(why) = rays.gi_fallback { plate = plate.line(why.to_owned()); }
        if let Some(why) = rays.reflection_fallback { plate = plate.line(why.to_owned()); }
        if view.counts && rays.meshes > 0 {
            plate = plate.line(format!("Ray scene   {} meshes   {} instances   {} triangles   {:.1} MiB",
                rays.meshes, rays.instances, short(rays.triangles.min(u32::MAX as u64) as u32), (rays.bytes + rays.hit_bytes) as f64 / 1048576.0));
            plate = plate.line(format!("{} scene builds   {} refits", rays.rebuilds, rays.refits));
            if rays.rtxgi {
                plate = plate.line(format!("RTXGI   {} cells   {} samples   {:.1} MiB", short(rays.gi_entries),
                    short(rays.gi_queries.min(u32::MAX as u64) as u32), rays.gi_bytes as f64 / 1048576.0));
            }
        }
    }
    let taken: f32 = stats.gpu_ms.iter().map(|(_, ms)| ms).sum();
    let time = if taken > 0.0 { format!("    {taken:.1} ms") } else { String::new() };
    if !view.counts {
        return if stats.triangles > 0 { plate.line(format!("{} triangles{time}", short(stats.triangles))) } else { plate };
    }
    let mut lines = stats.left_out.as_ref().map_or(vec![], culling_lines);
    if !lines.is_empty() && !stats.gpu_ms.is_empty() {
        lines.push(format!("Culling: {:.2} ms GPU", stats.culling_ms()));
    }
    lines.push(format!(
        "{} meshes    {} triangles    {} clusters    {:.1} px error    {} pages{time}",
        stats.instances,
        short(stats.triangles),
        short(stats.clusters_hardware + stats.clusters_software),
        stats.error_px,
        stats.pages_resident
    ));
    lines.into_iter().fold(plate, Plate::line)
}

/// Why the viewport doesn't show the scene, or not all of it.
fn notice(view: &Viewport3D) -> Option<Notice> {
    if let Some(why) = &view.scene.unreadable {
        return Some(unreadable(&view.path, why, view.scene.is_empty()));
    }
    let [why, others @ ..] = &*view.scene.without else { return None };
    let more = if others.is_empty() { String::new() } else { format!(" {} more can't be read.", others.len()) };
    let title = "Unreadable prefab. Entities that use it are missing here.".to_owned();
    // Low, so that the rest of the scene can be seen and worked in.
    Some(Notice { title, reason: format!("{why}.{more}"), is_low: true })
}

fn fit_bar<'a>(
    mut items: Vec<Item<'a>>,
    names: &[Option<(Option<&str>, &str)>],
    font: &Font,
    wide: f32,
    menu: Chip,
    hint: &'static str,
) -> (Vec<Item<'a>>, Vec<(String, Hit)>) {
    let room = wide - plates::AWAY * 2.0;
    if plates::width(&items, font) <= room {
        return (items, vec![]);
    }
    let more = Item::Button {
        face: Face::icon(Icon::MORE).that_opens(), is_on: false, hit: Hit::View3D(menu), hint,
    };
    let fit = plates::fitting(&items, font, room - more.width(font));
    let (mut menu, mut group) = (Vec::new(), None);
    for (item, name) in items[fit..].iter().zip(&names[fit..]) {
        let (Item::Button { hit, .. }, Some((next, name))) = (item, name) else { continue };
        if group != *next {
            menu.extend(next.map(heading));
            group = *next;
        }
        menu.push(((*name).to_owned(), hit.clone()));
    }
    items.truncate(fit);
    items.push(more);
    (items, menu)
}

impl EngineWorkspaceView {
    /// What one works with. `snap` is what the step of the grid says.
    pub(super) fn tools_3d<'a>(&self, view: &Viewport3D, snap: &'a str, font: &Font, wide: f32) -> (Vec<Item<'a>>, Vec<(String, Hit)>) {
        let works = if self.paintable().is_some() || view.has_area() { Works::Painted } else { Works::Solid };
        let transforms = Tool::ALL.into_iter().map(|(tool, _, name)| -> (&'static str, &'static str, Item<'a>) {
            let name = if tool == Tool::Rect { "Paint and Block Faces" } else { name };
            ("Tools", name, tool_item(tool, self.viewport.tool, works))
        });
        let actions = TOOLS.iter().filter_map(|tool| {
            let is_on = (tool.shown)(self, view)?;
            let item = Item::Button { face: (tool.face)(view, snap), is_on, hit: tool.hit.clone(), hint: tool.hint };
            Some((tool.group, tool.name, item))
        });
        let (mut items, mut names, mut group) = (Vec::new(), Vec::new(), None);
        for (next, name, item) in transforms.chain(actions) {
            if group.is_some_and(|before| before != next) {
                items.push(Item::Line);
                names.push(None);
            }
            group = Some(next);
            items.push(item);
            names.push(Some((Some(next), name)));
        }
        fit_bar(items, &names, font, wide, Chip::MoreTools, "More tools")
    }

    pub(in crate::engine) fn more_tools_3d(&self) -> Vec<(String, Hit)> {
        self.view3d.borrow().as_ref().map_or_else(Vec::new, |view| view.more_tools.clone())
    }

    pub(in crate::engine) fn more_looks_3d(&self) -> Vec<(String, Hit)> {
        self.view3d.borrow().as_ref().map_or_else(Vec::new, |view| view.more_looks.clone())
    }

    pub(in crate::engine) fn overflow_anchor_3d(&self, hit: &Hit) -> Option<Hit> {
        let held = self.view3d.borrow();
        let view = held.as_ref()?;
        [(&view.more_tools, Chip::MoreTools), (&view.more_looks, Chip::MoreLooks)].into_iter()
            .find(|(rows, _)| rows.iter().any(|(_, hidden)| hidden == hit))
            .map(|(_, chip)| Hit::View3D(chip))
    }

    pub(super) fn isolation_plate<'a>(&self, status: &'a str) -> [Item<'a>; 2] {
        [
            Item::Label(Face::text(status).with_icon(Icon::EYE)),
            Item::Button { face: Face::text("Exit").with_keys("Shift+H"), is_on: false, hit: Hit::Arrange(Arrange::Isolate), hint: "Exit Isolate (Shift+H)" },
        ]
    }

    /// How the scene is looked at.
    pub(super) fn looks_3d(&self, view: &Viewport3D, font: &Font, wide: f32) -> (Vec<Item<'static>>, Vec<(String, Hit)>) {
        let stage = &view.stage;
        let shown = VIEWS.iter().find(|(shown, _)| *shown == stage.debug).map_or("Lit", |(_, name)| name);
        let is_own = stage.quality != Quality3D::Auto || view.own_detail;
        let is_lit = view.scene.light() != Light::Scene;
        let button = |chip| Hit::View3D(chip);
        let items = vec![
            Item::menu(
                shown,
                view.shows_another(),
                button(Chip::Views),
                "View mode",
            ),
            Item::menu(
                quality_name(view.quality(stage.quality)),
                is_own,
                button(Chip::Qualities),
                "Quality of this viewport. The game uses the quality of the scene",
            ),
            Item::Line,
            Item::sign(
                Icon::SUN,
                is_lit,
                button(Chip::Lights),
                "Viewport lighting: scene, day or evening. Doesn't affect the game.",
            ),
            Item::sign(Icon::CHART, view.counts, button(Chip::Counts), "Rendering statistics"),
            Item::sign(Icon::CAMERA, stage.camera.is_orthographic, button(Chip::Cameras), "Camera and projection of the viewport"),
        ];
        let names = [
            Some((None, "View Mode")), Some((None, "Quality")), None,
            Some((None, "Viewport Lighting")), Some((None, "Rendering Statistics")), Some((None, "Camera")),
        ];
        fit_bar(items, &names, font, wide, Chip::MoreLooks, "More viewport options")
    }

    pub(in crate::engine) fn view_menu(&self) -> Vec<(String, Hit)> {
        let entry = |name: &str, chip| (name.to_owned(), Hit::View3D(chip));
        let views = VIEWS.iter().map(|(shown, name)| entry(name, Chip::View(*shown)));
        let culls = CULLS.iter().enumerate().map(|(which, name)| entry(name, Chip::Culls(which)));
        let culls = [heading("Culling"), entry("Freeze Culling", Chip::Freeze)].into_iter().chain(culls);
        let mut entries: Vec<_> = views.chain(culls).chain([heading("Motion"), entry("Realtime", Chip::Wind)]).collect();
        if !self.running {
            entries.extend([heading("Show"), entry("Navigation Mesh", Chip::Navigation)]);
            if self.view3d.borrow().as_ref().is_some_and(|view| view.navigation.shows) {
                entries.push(entry("Test Navigation Path", Chip::NavigationPath));
            }
        }
        entries
    }

    pub(in crate::engine) fn quality_menu(&self) -> Vec<(String, Hit)> {
        let entry = |name: &str, chip| (name.to_owned(), Hit::View3D(chip));
        let own = QUALITIES.map(|(quality, name)| entry(name, Chip::Quality(quality)));
        let first = [entry("Use Scene Quality", Chip::AsTheScene), heading("This Viewport Only")];
        first.into_iter().chain(own).chain([
            entry("Viewport Renderer...", Chip::GraphicsSettings),
            entry("Level of Detail...", Chip::Detail),
        ]).collect()
    }

    pub(in crate::engine) fn light_menu(&self) -> Vec<(String, Hit)> {
        let mut entries = LIGHTS.map(|(light, name)| (name.to_owned(), Hit::View3D(Chip::Light(light)))).to_vec();
        entries.push(heading("This Viewport Only"));
        for (name, chip) in [
            ("Contact Shadows", Chip::ContactShadows),
            ("Ray-Traced Sun Shadows", Chip::RayShadows),
            ("Ray-Traced Reflections", Chip::RayReflections),
            ("RTXGI", Chip::RtxGi),
            ("Use Scene Effects", Chip::SceneEffects),
        ] {
            entries.push((name.to_owned(), Hit::View3D(chip)));
        }
        entries
    }

    pub(in crate::engine) fn camera_menu(&self) -> Vec<(String, Hit)> {
        let entry = |name: &str, chip| (name.to_owned(), Hit::View3D(chip));
        let mut entries = vec![entry("Frame All", Chip::Frame(true))];
        if self.selected().is_some() {
            entries.insert(0, entry("Frame Selected", Chip::Frame(false)));
            entries.push(("Align View to Selection".to_owned(), Hit::Arrange(Arrange::FromView)));
            entries.push(("Align with View".to_owned(), Hit::Arrange(Arrange::ToView)));
        }
        if !self.running && let Some(view) = self.view3d.borrow().as_ref() {
            entries.extend(view.saved_view_menu());
        }
        entries.push(heading("View"));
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
            Chip::SavedView(slot) => saved_views::NUMBERS.get(slot).copied().unwrap_or(""),
            Chip::ManageViews(ViewMenu::Slot(slot)) => saved_views::NUMBERS.get(slot).copied().unwrap_or(""),
            Chip::SaveView(slot) => saved_views::SAVE_KEYS.get(slot).copied().unwrap_or(""),
            Chip::AsTheScene => self.view3d.borrow().as_ref().map_or("", |view| quality_name(view.quality(Quality3D::Auto))),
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
            Chip::Grid => Some(view.grid.is_some()),
            Chip::Axes => Some(view.own_axes),
            Chip::Growth => self.can_grow().then_some(view.growing.is_some()),
            Chip::Ruler => Some(view.ruler.active),
            Chip::Navigation => Some(view.navigation.shows),
            Chip::NavigationPath => Some(view.navigation.tests_path),
            Chip::Light(light) => Some(view.scene.light() == light),
            Chip::ContactShadows => Some(view.lighting[0]),
            Chip::RayShadows => Some(view.lighting[1]),
            Chip::RtxGi => Some(view.lighting[2]),
            Chip::RayReflections => Some(view.lighting[3]),
            Chip::SceneEffects => {
                use horizon::components3d::Switch3D::Auto;
                let own = &stage.by_hand;
                Some([own.contact_shadows, own.ray_shadows, own.rtxgi, own.ray_reflections] == [Auto; 4])
            }
            Chip::Flat => Some(stage.camera.is_orthographic),
            _ => None,
        }
    }

    /// Fills what lies over the scene. `rows` is what the brush can paint, and `pointer` is where the pointer is while nothing covers
    /// the scene there.
    pub(super) fn lay_over_scene(
        &self,
        over: &mut OverScene,
        theme: &Theme,
        view: &Viewport3D,
        sight: &CameraSight,
        rows: &[Vec<Tab>],
        pointer: Option<Vec2>,
    ) {
        over.clear();
        over.plates.extend([numbers(view), legend(view.stage.debug, &view.stats)]);
        view.ruler.draw(over, theme);
        if !self.running {
            view.navigation.draw(over, theme);
        }
        if let Some(outline) = view.brush.height_import.as_ref().and_then(super::sculpt3d::height_maps::Import::outline) {
            over.shapes.push(Shape::new(Form::Line { places: outline.to_vec(), is_closed: true }).lined(2.0, theme.accent));
        }
        over.axes = Some(view.stage.camera.rotation());
        let cut_open = view.breaking.as_ref().is_some_and(breaking::Breaking::region_is_open);
        self.lay_marks(over, sight, &view.sight(), pointer, self.resized_audio_area(view), cut_open);
        over.spot = view.carried.as_ref().and_then(|carried| carried.spot);
        // A cut is only the hole it makes and a water no mesh, so the renderer has nothing to put an outline around.
        for cut in self.chosen_cuts(view) {
            over.shapes.push(gizmos3d::edges(cut, theme));
        }
        if let Some(growth) = &view.growing {
            if let Some(ring) = pointer.and_then(|point| growth.ring(sight.ray(point), theme)) {
                over.shapes.push(ring);
            }
            over.plates.push(Plate::new(PlateCorner::BottomLeft).line(growth.hint()));
        } else if !cut_open {
            self.lay_handles(over, theme, view, sight);
            self.lay_brush(over, theme, view, sight, rows, pointer);
        }
        if let (Some(document), Some(index)) = (&self.document, self.selected()) {
            view.draw_plan(over, document, index, theme);
            for shape in view.shape_outlines(document.world3(index).into(), theme) { over.shapes.push(shape); }
            if let Some(distance) = view.shape_handles(over, document, index, sight, theme).or_else(|| view.plan_distance()) {
                over.plates.push(Plate::new(PlateCorner::BottomLeft).line(distance));
            }
        }
        for shape in view.kit_shapes(theme) { over.shapes.push(shape); }
        over.notices.extend(notice(view));
        if let (Some(open), Some(document)) = (&view.scattering, &self.document) {
            for shape in open.shapes(theme) {
                over.shapes.push(shape);
            }
            if self.viewport.tool == Tool::Rect && view.has_area() {
                if let Some(ring) = pointer.and_then(|point| view.area_ring(document, point, sight.area(), theme)) {
                    over.shapes.push(ring);
                }
                over.plates.push(Plate::new(PlateCorner::BottomLeft).line("[ and ] change the brush size. Ctrl erases."));
            }
        }
        if let (Some(open), Some(index)) = (&view.breaking, self.selected())
            && let Some(place) = view.scene.id_of(index).and_then(|id| view.scene.world.world_matrix(id))
        {
            open.lay_region_handles(over, place.into(), sight, theme);
            for shape in open.shapes(place.into(), theme) {
                over.shapes.push(shape);
            }
        }
        if let Some((Hold::Frame(from), to)) = view.hold {
            over.frame = Some(selection::frame(from, to));
        }
    }

    /// The handles of what is chosen, and what a drag of one shows.
    fn lay_handles(&self, over: &mut OverScene, theme: &Theme, view: &Viewport3D, sight: &CameraSight) {
        let (Some(document), Some(index)) = (&self.document, self.selected()) else { return };
        if view.shape_edit.is_some() {
            return;
        }
        let is_held_otherwise = view.stage.is_held() && !matches!(view.hold, Some((Hold::Grip, _)));
        if document.entities[index].locked(&document.source) || is_held_otherwise {
            return;
        }
        let (tool, stand) = (self.viewport.tool, view.stand(document, index));
        for shape in gizmos3d::outlines(tool, &stand, theme) {
            over.shapes.push(shape);
        }
        gizmos3d::handles(tool, sight, &stand, theme, &mut over.handles, Grasp::Tool);
        // What it has met is shown, so that one sees why it stops there.
        let met = view.dragged.iter().flat_map(|dragged| dragged.met.iter().filter_map(|met| dragged.neighbours.other(*met)));
        for (low, high) in met {
            let place = Affine3A::from_translation((low + high) * 0.5);
            over.shapes.push(gizmos3d::edges((place, (high - low) * 0.5), theme));
        }
        let corner = match &view.dragged {
            Some(dragged) => dragged.corner,
            None if view.by_corner => self.hover.and_then(|point| view.own_corner(&self.chosen(), point, sight)),
            None => None,
        };
        if let Some(at) = corner {
            over.shapes.push(Shape::new(Form::Dot { at, size: 5.0 }).filled(theme.accent));
        }
        let path = match &view.plan {
            Some(panel) => panel.corner_height().and_then(|height| {
                super::super::path3d::Path::of(document, index).map(|path| path.on_plan_edge(height))
            }),
            None => self.chosen_path().map(|(_, path)| path),
        };
        if let Some(path) = path {
            if view.plan.is_none() {
                for shape in path.shapes(theme) { over.shapes.push(shape); }
            }
            path.handles(sight, theme, &mut over.handles, Grasp::Path);
            if view.wayside.is_some() {
                over.plates.push(Plate::new(PlateCorner::BottomLeft).line("Drag a point to change the path or a side handle to change its width."));
            }
        }
        let (dragged, bend) = (view.dragged.as_ref(), view.bend.as_ref());
        if dragged.is_none() && bend.is_none() && !view.ruler.active {
            self.lay_ranges(view, sight, over);
        }
        over.held = dragged.map(|dragged| Grasp::Tool(dragged.pull.grip)).or(bend.map(|bend| Grasp::Path(bend.held)))
            .or(view.range_drag.as_ref().and_then(|drag| drag.grip()).map(Grasp::Range));
        let says = dragged.map(|dragged| &dragged.says).or(bend.map(|bend| &bend.says))
            .or(view.range_drag.as_ref().map(|drag| &drag.says));
        over.note = self.hover.zip(says.cloned());
    }

    /// The ring of the brush, and what there is to say about painting.
    fn lay_brush(&self, over: &mut OverScene, theme: &Theme, view: &Viewport3D, sight: &CameraSight, rows: &[Vec<Tab>], pointer: Option<Vec2>) {
        let paints = view.brush.active(rows);
        if matches!(paints, Some(Paints::Streamed(_)))
            && self.document.as_ref().is_some_and(|document| view.landscape_owner(document).is_some())
        {
            return;
        }
        let mut say = |says: String| over.plates.push(Plate::new(PlateCorner::BottomLeft).line(says));
        if paints.is_none() && !rows.is_empty() && self.hover.is_some_and(|point| sight.area().contains(point)) {
            say("Select a biome to paint the terrain".into());
        }
        let (Some(point), Some(paints), Some(index)) = (pointer, paints, self.chosen_to_paint()) else { return };
        let ring = grass3d::ring(theme, sight.ray(point), &view.scene, &view.brush, paints);
        if !view.brush.is_painting() {
            let fault = || {
                let entity = view.scene.world.entity(view.scene.id_of(index)?)?;
                matches!(paints, Paints::Layer(_)).then(|| Terrain3D::fault(entity)).flatten()
            };
            let layers = rows.iter().flatten().filter(|tab| matches!(tab.paints, Paints::Layer(_)));
            let only_base = layers.count() == 1;
            say(match fault() {
                Some(fault) => format!("{fault}."),
                None if paints == Paints::Layer(GroundPart3D::Base) && only_base => {
                    "The base layer covers the whole terrain. Add another TerrainLayer3D to paint.".into()
                }
                None if ring.is_none() && !paints.is_ground() => {
                    "Plants require a collider, and there is none here".into()
                }
                None => format!("[ and ] change the brush size. Ctrl {}.", Brush::undoes(paints)),
            });
        }
        if let Some((at, ring)) = ring {
            over.shapes.push(ring);
            if let Some(says) = grass3d::says_at(&view.scene, index, &view.brush, paints, at) {
                over.note = Some((point, says.to_owned()));
            }
        }
    }

    /// What of the scene is under a point: an end of the axes, or an icon. A handle over an icon hides it only from a press.
    pub(in crate::engine) fn on_scene(&self, point: Vec2) -> Option<Hit> {
        let over = self.over_scene.borrow();
        let on = over.at(point)?;
        if let OnScene::Axis(number) = on {
            return Some(Hit::View3D(Chip::Look(number / 2, number % 2 == 0)));
        }
        let marks = self.marks.borrow();
        over.signs.at(point).and_then(|id| marks.of_sign(id)).map(|mark| Hit::Mark(mark.index))
    }

    /// The hint for what is under a point of the scene.
    pub(in crate::engine) fn hint_on_scene(&self, point: Vec2) -> Option<String> {
        let over = self.over_scene.borrow();
        match over.at(point)? {
            OnScene::Axis(number) => {
                let side = view_axes::SIDES[number];
                let key = SIDES.iter().find(|((axis, is_ahead), ..)| axis * 2 + usize::from(!is_ahead) == number).map_or("", |(.., key)| key);
                Some(if key.is_empty() { format!("{side} view") } else { format!("{side} view ({key})") })
            }
            OnScene::Sign(id) => self.marks.borrow().of_sign(id).map(|mark| mark.hint()),
            OnScene::Handle(_) => None,
        }
    }

    /// Opens a menu of the plates, or closes it again.
    pub(super) fn turn_menu(&mut self, menu: Popup) {
        let is_open = self.popup.as_ref().is_some_and(|open| open.opened_by() == menu.opened_by());
        self.popup = (!is_open).then_some(menu);
    }
}

#[cfg(test)]
mod tests {
    use horizon::components3d::{AssetPath, LookFiles3D};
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

    /// Nothing else in the scene needs a file, no land, no fence and nothing in a hand.
    #[test]
    fn the_viewport_reads_the_strands_of_hair() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("figure.groom"), include_bytes!("../character/figure.groom")).unwrap();
        let mut shown = Shown::new("scene 3d\nentity A {\n    Hair3D hair { groom: \"figure.groom\" },\n}\n");
        shown.view_mut().project = Some(folder.path().to_path_buf());
        let began = std::time::Instant::now();
        loop {
            settings(&shown);
            shown.frame();
            let view = shown.view().view3d.borrow();
            let files = view.as_ref().unwrap().scene.world.resources.get::<LookFiles3D>();
            if let Some(groom) = files.and_then(|files| files.groom(&AssetPath::new("figure.groom"))) {
                assert!(groom.strands() > 1000, "{} strands", groom.strands());
                break;
            }
            assert!(began.elapsed().as_secs() < 20, "nobody has read the file");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn hair_of_an_older_version_is_a_problem_that_says_what_to_do() {
        let folder = tempfile::tempdir().unwrap();
        let mut old = include_bytes!("../character/figure.groom").to_vec();
        old[7] = 1;
        std::fs::write(folder.path().join("figure.groom"), &old).unwrap();
        let mut shown = Shown::new("scene 3d\nentity A {\n    Hair3D hair { groom: \"figure.groom\" },\n}\n");
        shown.view_mut().project = Some(folder.path().to_path_buf());
        let began = std::time::Instant::now();
        let problem = loop {
            settings(&shown);
            shown.frame();
            if let [problem] = &shown.view().unreadable_places()[..] {
                break problem.clone();
            }
            assert!(began.elapsed().as_secs() < 20, "nobody says that the file can't be read");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!((problem.line, problem.column, problem.length, problem.is_error()), (2, 25, 14, true));
        assert!(problem.message.contains("figure.groom: ") && problem.message.contains("version 1") && problem.message.contains("a new 3D project"), "{}", problem.message);
        assert!(std::fs::read(folder.path().join("figure.groom")).unwrap() == old, "the file was changed");
    }

    #[test]
    fn light_effects_preview_together_and_restore_the_scene_values() {
        let mut shown = shown();
        let original = settings(&shown);
        for option in [Chip::ContactShadows, Chip::RayShadows, Chip::RtxGi, Chip::RayReflections] {
            click(&mut shown, Chip::Lights);
            click(&mut shown, option);
            // The UI-only test frame does not extract a render world. Draw
            // the next view just as the editor does before reading its state.
            settings(&shown);
            assert_eq!(shown.view().is_ticked_3d(option), Some(true), "{option:?}");
        }
        let chosen = settings(&shown);
        assert!(chosen.contact_shadows && chosen.rays.sun_shadows && chosen.rays.rtxgi && chosen.rays.reflections && chosen.reflections);
        click(&mut shown, Chip::Lights);
        click(&mut shown, Chip::SceneEffects);
        assert_eq!(settings(&shown), original);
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
    fn the_quality_plate_accepts_a_click_while_the_scene_is_loading() {
        let mut shown = shown();
        let quality = shown.area(|hit| *hit == Hit::View3D(Chip::Qualities));
        // There is no GPU in Shown, so another draw still has no rendered scene.
        std::thread::sleep(std::time::Duration::from_millis(350));
        settings(&shown);
        {
            let mut held = shown.view().view3d.borrow_mut();
            let view = held.as_deref_mut().unwrap();
            assert!(view.stage.shows_loading(&view.path), "the loading screen is up");
        }
        shown.frame();
        shown.send(InputEvent::moved(quality.center()));
        shown.click(quality.center());
        assert!(matches!(shown.view().popup, Some(Popup::Qualities)));
        let mut held = shown.view().view3d.borrow_mut();
        let view = held.as_deref_mut().unwrap();
        assert!(view.stage.shows_loading(&view.path), "the menu opened during loading");
    }

    #[test]
    fn graphics_window_previews_a_preset_without_editing_the_open_scene() {
        use horizon_input::Key;
        let mut shown = shown();
        let before = shown.source();
        let initial = settings(&shown);
        shown.view_mut().view3d.get_mut().as_mut().unwrap().graphics =
            Some(Box::new(GraphicsWindow3D::default().in_editor()));
        click(&mut shown, Chip::Qualities);
        click(&mut shown, Chip::GraphicsSettings);
        assert!(shown.view().view3d.borrow().as_ref().unwrap().graphics.as_ref().unwrap().is_open());
        let press = |shown: &mut Shown, key| {
            shown.send(InputEvent::key(key, true));
            shown.send(InputEvent::key(key, false));
        };
        press(&mut shown, Key::Right);
        assert_eq!(settings(&shown).threshold_px, Quality3D::Performance.settings().unwrap().threshold_px);
        press(&mut shown, Key::PageUp);
        press(&mut shown, Key::Down);
        press(&mut shown, Key::Down);
        press(&mut shown, Key::Right);
        assert_eq!(settings(&shown).render_scale, 0.25);
        press(&mut shown, Key::Down);
        press(&mut shown, Key::Down);
        press(&mut shown, Key::Right);
        #[cfg(any(windows, target_os = "macos"))]
        assert_eq!(
            shown.view().view3d.borrow().as_ref().unwrap().graphics.as_ref().unwrap().preview().current().warp,
            Some(horizon::video::WarpMode::Horizon)
        );
        press(&mut shown, Key::Escape);
        assert!(!shown.view().view3d.borrow().as_ref().unwrap().graphics.as_ref().unwrap().is_open());
        assert_eq!(settings(&shown).threshold_px, initial.threshold_px);
        assert_eq!(settings(&shown).render_scale, initial.render_scale);
        assert_eq!(shown.source(), before);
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

    /// Presses the end of an axis in the corner.
    fn press_end(shown: &mut Shown, number: usize) {
        let end = shown.view().over_scene.borrow().bounds(OnScene::Axis(number)).expect("the axes are there");
        shown.send(InputEvent::moved(end.center()));
        shown.click(end.center());
    }

    #[test]
    fn the_axes_in_the_corner_look_from_their_ends() {
        let mut shown = shown();
        press_end(&mut shown, 0);
        assert!(camera(&shown).ahead().dot(Vec3::X) < -0.99);
        // The pointer is over them now, and the ends behind are there too.
        press_end(&mut shown, 5);
        assert!(camera(&shown).ahead().dot(Vec3::Z) > 0.99);
    }

    #[test]
    fn the_pointer_says_that_a_handle_can_be_pulled_and_that_it_is() {
        let mut shown = shown();
        let handle = |shown: &Shown| {
            let nodes = shown.view().over_scene.borrow().access();
            nodes.iter().find(|node| node.name == "Move Along X").expect("the arrow is there").bounds.center()
        };
        let cursor = |shown: &Shown, at: Vec2| horizon_ui::Widget::cursor(shown.view(), Shown::BOUNDS, at);
        let press = |down, at| InputEvent::mouse(horizon_input::MouseButton::Left, down, at);
        let from = handle(&shown);
        shown.send(InputEvent::moved(from));
        assert_eq!(cursor(&shown, from), Some(horizon_ui::Cursor::Grab));
        shown.send(press(true, from));
        let to = from + Vec2::X * 80.0;
        shown.send(InputEvent::moved(to));
        assert_eq!(cursor(&shown, to), Some(horizon_ui::Cursor::Grabbing));
        shown.send(press(false, to));
        let after = handle(&shown);
        assert!(after != from, "it went with what was pulled");
        assert_eq!(cursor(&shown, after), Some(horizon_ui::Cursor::Grab));
    }

    #[test]
    fn panels_open_below_the_plates_however_narrow_the_view_is() {
        let shown = shown();
        let view = shown.view();
        let held = view.view3d.borrow();
        let held = held.as_ref().unwrap();
        let font = Font::ui();
        for (wide, rows) in [(1200.0, 1.0), (460.0, 2.0)] {
            let area = Rect::new(250.0, 90.0, wide, 600.0);
            let (tools, _) = view.tools_3d(held, "0.25 m", &font, wide);
            let (looks, _) = view.looks_3d(held, &font, wide);
            let below = Plates::new(&font, area, &tools, &looks).below;
            assert!(below > area.y + 36.0 * rows && below < area.y + 60.0 * rows, "{wide}: {below}");
        }
        let looks = shown.area(|hit| *hit == Hit::View3D(Chip::Views));
        let panel = panel(held.under_the_plates(view.view_area.get()));
        assert!(panel.y >= looks.bottom() && panel.y < looks.bottom() + 24.0, "{panel:?} below {looks:?}");
    }

    #[test]
    fn tools_that_do_not_fit_go_into_one_menu() {
        let shown = shown();
        let editor = shown.view();
        let view = editor.view3d.borrow();
        let view = view.as_ref().unwrap();
        let font = Font::ui();
        let (_, wide) = editor.tools_3d(view, "0.25 m", &font, 1200.0);
        assert!(wide.is_empty());
        let (shown, hidden) = editor.tools_3d(view, "0.25 m", &font, 145.0);
        let hits: Vec<_> = shown.iter().filter_map(|item| match item { Item::Button { hit, .. } => Some(hit), _ => None }).collect();
        assert_eq!(hits.last().copied(), Some(&Hit::View3D(Chip::MoreTools)));
        assert!(hidden.iter().any(|(name, hit)| name == "Grid Snap" && *hit == Hit::View3D(Chip::Grid)));
        assert!(hidden.iter().all(|(_, hit)| !hits.contains(&hit)));
    }

    #[test]
    fn camera_opens_from_the_look_overflow_in_a_narrow_window() {
        let mut shown = shown();
        shown.view_mut().view3d.get_mut().as_mut().unwrap().stage.quality = Quality3D::Cinematic;
        shown.ui.style_mut(shown.id).unwrap().size = Vec2::new(880.0, Shown::BOUNDS.height);
        shown.frame();
        assert_eq!(shown.view().overflow_anchor_3d(&Hit::View3D(Chip::Cameras)), Some(Hit::View3D(Chip::MoreLooks)));
        click(&mut shown, Chip::MoreLooks);
        assert!(matches!(shown.view().popup, Some(Popup::MoreLooks)));
        click(&mut shown, Chip::Cameras);
        assert!(matches!(shown.view().popup, Some(Popup::Cameras)));
        click(&mut shown, Chip::Flat);
        assert!(camera(&shown).is_orthographic);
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
    fn a_narrow_viewport_keeps_the_exit_button_below_the_toolbar() {
        let mut shown = shown();
        shown.ui.style_mut(shown.id).unwrap().size = Vec2::new(880.0, Shown::BOUNDS.height);
        shown.view_mut().toggle_isolate();
        shown.frame();
        let exit = shown.area(|hit| *hit == Hit::Arrange(Arrange::Isolate));
        let view = shown.view().view_area.get();
        let menu = shown.area(|hit| *hit == Hit::View3D(Chip::Views));
        assert!(exit.y > menu.bottom() && exit.right() <= view.right(), "{exit:?} outside {view:?}");
        shown.click(exit.center());
        assert!(shown.view().view3d.borrow().as_ref().unwrap().scene.isolation_counts().is_none());
    }

    #[test]
    fn a_screen_reader_hears_every_button_of_the_plates() {
        let shown = shown();
        let bars = shown.view().toolbars.borrow();
        assert_eq!(bars.iter().map(|bar| bar.name.as_str()).collect::<Vec<_>>(), ["Tools", "View"]);
        let over = shown.view().over_scene.borrow().access();
        assert!(over.iter().any(|node| node.role == Role::Toolbar && node.name == "Look from"));
        assert!(over.iter().any(|node| node.role == Role::Slider && node.name == "Move Along X"), "the handles of what is chosen");
        assert!(bars.iter().all(|bar| bar.nameless().is_empty()));
        let find = |name| bars.iter().find_map(|bar| bar.find(Role::Button, name)).expect(name);
        assert_eq!(find("Rotate").keys, "E");
        assert_eq!(find("Viewport lighting").is_checked, Some(false));
        assert_eq!(find("Lit").is_expanded, Some(false));
    }
}
