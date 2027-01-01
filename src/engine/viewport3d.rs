//! The view of a 3D document: a world made from its text, drawn by the engine's own renderer into a layer that
//! the canvas shows. Nothing of it exists until such a document is on show.

mod arrange;
mod art;
mod breaking;
mod drag_edit;
mod drop;
mod ground;
mod growing;
pub(super) mod kit;
pub(super) mod measure;
mod navigation;
mod over;
pub(super) use over::{QUALITIES, quality_name};
mod plan;
mod ranges;
mod repeat;
mod ruining;
mod ruler;
mod saved_views;
pub(super) mod scatter;
mod scattering;
mod shape_edit;
pub(super) mod surface;
pub(super) mod tool_panel;
mod tool_lines;
mod wayside;
pub(super) use breaking::{CutTrashResult, region::SAVED_FIRST as CUT_ROWS};
pub(super) use saved_views::{SelectionSet, SetMenu, ViewMenu};

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use glam::{Quat, Vec2, Vec3, Vec3Swizzles};
use horizon::components3d::{Animator3D, AssetPath, BoneAttachment3D, Collider3D, Environment3D, FieldSet3D, EnvironmentPresets3D, GroundPart3D, Growths3D, Hair3D, Plants3D, Terrain3D, TerrainHeights3D, attach_to_bone};
use horizon::components3d::{BlockCsg3D, BlockKind3D, BlockMesh3D, FloorPlan3D, Mesh3D, MotionTrial3D, PrototypeBlock3D, Quality3D, SoftMotion3D, TerrainHole3D, Water3D, block_tree, has_path_geometry, show_path_geometry, show_path_meshes};
use horizon::core::diagnostics::SlowRender;
use horizon::scene3d::streaming::authored::height_grids;
use horizon::scene3d::streaming::landscape;
use horizon::graphics::{Card, Filter, Image};
use horizon::graphics_menu::quality::{GraphicsSupport3D, GraphicsWindow3D};
use horizon::Frame;
use horizon::render3d::nanite::CollisionMesh;
use horizon::render3d::{Culled3D, CullingCounts, DebugDraw3D, DebugGeometry3D, DebugView, PickAnswer, PickTicket, Settings3D, Stats3D};
use horizon::scene::{EntityId, Transform3D, World};
use horizon::scene_view::{CLICK, CameraInput, CameraSight, LOADING, SceneView, join, paint_layer, wake};
use horizon::scene3d::{Detail3D, HairFault};
use horizon_core::{Color, Rect};
use horizon_input::{Event, InputEvent, Key, Modifiers, MouseButton, Phase};
use horizon_ui::overlay::{Notice, Plate, PlateCorner, PlateSign, SceneOverlay, Snap, Span, corner_at, corners_of, plane_meets, stepped};
use horizon_ui::{EventCtx, Paint};

use super::EngineWorkspaceView;
use super::assets_dock::Category;
use super::cells::parts::PartWish;
use super::{biomes3d, blockout, clips, environment3d, grounds3d, particles3d};
use super::document::{self, Document, Place3};
use super::gizmos::Tool;
use super::library3d::{Library3D, show_growth};
use super::markers3d::Sight;
use super::models::News;
use super::nature_set::Offer;
use super::gizmos3d::{self, Grip, Pull, Stand};
use super::grass3d::{self, Brush, MapAsked, Mode, Paints, Tab};
use super::play::LivePoses;
use super::path3d::{self, Bend};
use super::presets3d::Presets;
use super::project_names::Looks;
use horizon_ui::look::{height, parts, space, text, tool_rows};
use super::sculpt3d;
use super::sculpt3d::height_maps;
use super::sculpt3d::layers::{self as edit_layers, Press as EditLayerPress};
use super::plates::Plates;
use super::selection::{self, Along};
use super::snap3d::{self, NEAR_CORNER, NEAR_SIDE, REACH};
use super::world3d::{DocumentWorld3D, Light};
use super::{Hit, Popup, Region, label, pill, plates};
use self::drag_edit::{DragEdit, FieldPreview, FieldValue};
pub(super) use arrange::{Arrange, shifted};
pub(super) use over::says_of;
pub(super) use scattering::Offers;

/// Seconds from one frame to the next while the chosen figure plays its clip.
const ACTING: f32 = 1.0 / 60.0;
/// How long a light that has just changed is new to the view. What bounces of it needs some frames to be there.
const GETS_USED: Duration = Duration::from_millis(500);
/// The panel with the sliders, and each of its rows.
const PANEL: Vec2 = Vec2::new(236.0, 126.0);
const SLIDE: f32 = 38.0;
/// The row of the brush's panel where one chooses what it paints.
const TABS: f32 = 32.0;
/// What stays free below a panel of the brush, for what is said at the lower left.
const FOOT: f32 = 92.0;
/// The row with its modes, and one with tiles for the kinds of places.
const MODES: f32 = 34.0;
const TILES: f32 = 82.0;
/// How far from the sides of the panel a note below them stands, and how high each of its lines is.
const NOTE: f32 = 12.0;
const NOTE_LINE: f32 = 16.0;

/// What the view can show, as its menu has it.
pub(super) const VIEWS: &[(DebugView, &str)] = &[
    (DebugView::Lit, "Lit"),
    (DebugView::Triangles, "Wireframe"),
    (DebugView::Clusters, "Clusters"),
    (DebugView::Culling, "Culling"),
    (DebugView::Lod, "LOD"),
    (DebugView::Overdraw, "Overdraw"),
    (DebugView::Normals, "Normals"),
    (DebugView::RoughnessMetallic, "Roughness and Metallic"),
    (DebugView::Lighting, "Lighting Only"),
];

/// The ways of culling that can be turned off, in the order of `SceneView::culls`.
const CULLS: [&str; 2] = ["Frustum Culling", "Occlusion Culling"];

/// The buttons over the picture, and the entries of their menus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Chip {
    /// The menu of the light to work in, and one entry of it.
    Lights,
    Light(Light),
    ContactShadows,
    RayShadows,
    RayReflections,
    RtxGi,
    SceneEffects,
    /// The menu of what to show in place of the finished picture, and one entry of it.
    Views,
    View(DebugView),
    /// The menu of the quality of this view, and one entry of it.
    Qualities,
    Quality(Quality3D),
    GraphicsSettings,
    /// The menu of where the view looks from.
    Cameras,
    /// The tools that don't fit on the toolbar.
    MoreTools,
    Growth,
    MoreLooks,
    Ruler,
    Navigation,
    NavigationPath,
    SavedView(usize),
    SaveView(usize),
    ManageViews(ViewMenu),
    RenameView(usize),
    DeleteView(usize),
    /// Goes to where what is selected fills the view, or everything.
    Frame(bool),
    /// Looks from an end of an axis: which one, and whether it is the end that the axis points to.
    Look(usize, bool),
    Flat,
    /// What is culled stays as it is while the camera moves on.
    Freeze,
    /// Turns frustum culling or occlusion culling, the first or second of [`CULLS`], off and on.
    Culls(usize),
    Counts,
    Wind,
    /// The sliders of the detail.
    Detail,
    /// The steps that things are moved in, and whose axes they are moved along.
    Grid,
    Axes,
    /// One of the three sliders of the detail.
    Slide(usize),
    /// Gives quality and detail back to the scene.
    AsTheScene,
    /// One of the three sliders of the brush, and what it paints.
    Brush(usize),
    EditLayer(EditLayerPress),
    LayerStrength(usize, Rect),
    Paints(Paints),
    SaveLandscapeOwner,
    /// A mode of the brush, and a page of the single plants that it can paint. `None` closes them.
    Mode(Mode),
    Kinds(Option<usize>),
    /// Does what the brush is set to on the whole terrain.
    WholeLand,
    CancelErosion,
    /// Asks for a height map to stamp, or writes the terrain into one.
    HeightMap(MapAsked),
    HeightImport(height_maps::Press),
    /// Copies the models of the forest sample for the biomes.
    CopyModels,
    /// Between the sliders, where a click is not meant for the scene.
    Panel,
    /// The panel of a clip that is tried on.
    Clip(clips::Press),
    /// The panel of copies in a row.
    Tool(tool_panel::Part),
}

/// How fine the picture is, as the sliders have it. They follow [`Settings3D`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Detail([f32; 3]);

impl Default for Detail {
    fn default() -> Self {
        Self::of(&Settings3D::default())
    }
}

/// The ends of each slider. The ends that switch a budget or the distance off lie on the side of more detail.
const ERROR: (f32, f32) = (0.5, 16.0);
const BUDGET: (f32, f32) = (100_000.0, 20_000_000.0);
const DISTANCE: (f32, f32) = (2.0, 1000.0);
/// From here on a slider says there is no limit.
const OFF: f32 = 0.98;

impl Detail {
    fn of(settings: &Settings3D) -> Self {
        let share = |(low, high): (f32, f32), value: f32| (value / low).ln() / (high / low).ln();
        let or_off = |ends, value: f32| if value > 0.0 { share(ends, value) } else { 1.0 };
        Self([
            1.0 - share(ERROR, settings.threshold_px),
            or_off(BUDGET, settings.triangle_budget as f32),
            or_off(DISTANCE, settings.lod_distance),
        ])
    }

    fn value((low, high): (f32, f32), share: f32) -> f32 {
        low * (high / low).powf(share.clamp(0.0, 1.0))
    }

    fn chosen(self) -> Detail3D {
        let or_off = |ends, share: f32| if share < OFF { Self::value(ends, share) } else { 0.0 };
        Detail3D {
            threshold_px: Self::value(ERROR, 1.0 - self.0[0]),
            triangle_budget: or_off(BUDGET, self.0[1]) as u32,
            lod_distance: or_off(DISTANCE, self.0[2]),
        }
    }

    fn says(self, which: usize) -> String {
        let settings = self.chosen();
        match which {
            0 => format!("Pixel error  {:.1} px", settings.threshold_px),
            1 if settings.triangle_budget == 0 => "Triangle budget  none".into(),
            1 => format!("Triangle budget  {}", short(settings.triangle_budget)),
            _ if settings.lod_distance == 0.0 => "Full detail  unlimited".into(),
            _ => format!("Full detail up to  {:.0} m", settings.lod_distance),
        }
    }
}

/// A count in three digits: 12.3 M.
fn short(count: u32) -> String {
    match count as f32 {
        n if n >= 1e6 => format!("{:.1} M", n / 1e6),
        n if n >= 1e4 => format!("{:.0} k", n / 1e3),
        _ => count.to_string(),
    }
}

/// What culling did with the objects and with their clusters, in words.
fn culling_lines(left_out: &Culled3D) -> Vec<String> {
    let line = |name: &str, counts: &CullingCounts| {
        format!(
            "{name}    {} tested    {} drawn    {} outside frustum    {} occluded    {} backfacing    {} too small",
            short(counts.tested()),
            short(counts.drawn),
            short(counts.outside),
            short(counts.occluded),
            short(counts.backfacing),
            short(counts.too_small)
        )
    };
    let objects = &left_out.objects;
    let objects = format!(
        "Objects    {} tested    {} drawn    {} outside frustum    {} occluded",
        short(objects.tested()),
        short(objects.drawn),
        short(objects.outside),
        short(objects.occluded)
    );
    let shadows = &left_out.shadows;
    let shadows = format!(
        "Shadows    {} objects drawn    {} clusters tested    {} clusters drawn",
        short(shadows.objects_drawn),
        short(shadows.clusters_tested),
        short(shadows.clusters_drawn)
    );
    vec![objects, line("Clusters", &left_out.clusters), shadows]
}

/// What the colors of a view mean. The reasons of culling come with how many clusters each one left out.
fn legend(shown: DebugView, stats: &Stats3D) -> Plate {
    let left_out = stats.left_out.filter(|_| shown == DebugView::Culling).map(|left_out| left_out.clusters);
    let numbers = left_out.map(|of| [of.outside, of.occluded, of.backfacing, of.too_small]);
    let text = |at: usize, words: &str| match numbers.and_then(|numbers| numbers.get(at).copied()) {
        Some(number) => format!("{words}, {} clusters", short(number)),
        None => words.to_owned(),
    };
    let lines = shown.legend().iter().enumerate();
    lines.fold(Plate::new(PlateCorner::BottomRight), |plate, (at, ([r, g, b], words))| {
        plate.with(PlateSign::Color(Color::rgba(*r, *g, *b, 1.0)), text(at, words))
    })
}

/// The panel of the detail, in the part of the view `below` the plates.
fn panel(below: Rect) -> Rect {
    Rect::new(below.right() - PANEL.x - plates::AWAY, below.y, PANEL.x, PANEL.y)
}

/// The panel of the brush, `below` the plates too. It has its sliders above the choice of what it paints, so that they stay
/// where they are. `more` is how much higher it is than those.
fn brush_panel(below: Rect, more: f32) -> Rect {
    Rect::new(below.x + plates::AWAY, below.y, PANEL.x, PANEL.y + more)
}

/// The pictures on the tiles of the biomes.
fn biome_looks() -> &'static [Option<Image>] {
    static LOOKS: LazyLock<Vec<Option<Image>>> =
        LazyLock::new(|| biomes3d::BIOMES.iter().map(|biome| Image::decode(biome.looks, Filter::Linear).ok()).collect());
    &LOOKS
}

/// A choice in the panel of the brush. Whoever paints has to see at a glance with what.
fn paint_choice(ctx: &mut Paint<'_>, rect: Rect, name: &str, active: bool) {
    let name = parts::fit(ctx.font, name, 13.0, rect.width - 12.0);
    if !active {
        return pill(ctx, rect, &name, false);
    }
    ctx.canvas.rounded_rect(rect, 5.0, ctx.theme.chosen());
    ctx.canvas.stroke_rect(rect, 5.0, 1.5, ctx.theme.accent);
    let left = (rect.width - ctx.font.measure(&name, 13.0).x) * 0.5;
    label(ctx.canvas, ctx.font, &name, rect.x + left.max(4.0), rect.center().y - 8.0, ctx.theme.text);
}

/// The panel of the brush: its modes, the sliders for what it paints, and what else there is in this mode.
fn paint_brush(ctx: &mut Paint<'_>, below: Rect, rows: &[Vec<Tab>], brush: &Brush, owner: Option<&Path>, layers: Option<&[edit_layers::Row]>, hits: &mut Vec<Region>) {
    if let Some(job) = &brush.erosion {
        let panel = Rect::new(below.x + plates::AWAY, below.y, PANEL.x, 100.0);
        paint_panel(ctx, panel, hits);
        let share = job.progress();
        let heading = format!("Eroding terrain · {:.0}%", share * 100.0);
        tool_rows::progress_row(ctx, Rect::new(panel.x + NOTE, panel.y + 8.0, panel.width - NOTE * 2.0, 40.0), &heading, Some(share), 0.0);
        let cancel = Rect::new(panel.right() - 82.0, panel.bottom() - 36.0, 70.0, 26.0);
        paint_choice(ctx, cancel, "Cancel", false);
        hits.push(Region::new(cancel, Hit::View3D(Chip::CancelErosion), "Cancel without changing the terrain"));
        return;
    }
    let Some(mode) = brush.mode(rows) else { return };
    let active = brush.active(rows);
    if let Some(owner) = owner && matches!(active, Some(Paints::Streamed(_))) {
        let name = owner.file_name().unwrap_or_default().to_string_lossy();
        let hint = format!("This landscape has unsaved edits in {name}. Save or discard them there first.");
        let lines = parts::wrap(ctx.font, &hint, text::SMALL, PANEL.x - NOTE * 2.0);
        let panel = brush_panel(below, lines.len() as f32 * NOTE_LINE + 2.0 * NOTE + TABS);
        paint_panel(ctx, panel, hits);
        for (at, line) in lines.iter().enumerate() {
            let row = Rect::new(panel.x + NOTE, panel.y + NOTE + at as f32 * NOTE_LINE, panel.width - NOTE * 2.0, NOTE_LINE);
            horizon_ui::look::tool_rows::progress_label(ctx, row, line);
        }
        let button = Rect::new(panel.x + NOTE, panel.bottom() - TABS, panel.width - NOTE * 2.0, 24.0);
        paint_choice(ctx, button, "Save", false);
        hits.push(Region::new(button, Hit::View3D(Chip::SaveLandscapeOwner), "Save the landscape edits in the other scene"));
        return;
    }
    let mut below = below;
    if mode == Mode::Sculpt && let Some(layers) = layers {
        let header = Rect::new(below.x + plates::AWAY, below.y, PANEL.x, 26.0);
        let chosen = layers.iter().find(|row| row.asset.is_some() && row.asset == brush.edit_layer).unwrap_or(&layers[0]);
        let title = format!("Edit Layers · {}", chosen.name);
        paint_choice(ctx, header, &title, brush.shows_edit_layers);
        hits.push(Region::new(header, Hit::View3D(Chip::EditLayer(EditLayerPress::Toggle)), "Choose the base or an edit layer to sculpt"));
        let room_for_two = below.width > (PANEL.x + plates::AWAY) * 2.0;
        if brush.shows_edit_layers {
            let x = if room_for_two { header.right() + plates::AWAY } else { header.x };
            paint_edit_layers(ctx, Vec2::new(x, header.bottom() + 4.0), brush, layers, hits);
            if !room_for_two { return; }
        }
        below.y += TABS;
        below.height = (below.height - TABS).max(0.0);
    }
    let is_in = |row: &[Tab], mode: Mode| row.iter().any(|tab| tab.paints.mode() == mode);
    let modes: Vec<_> = Mode::ALL.into_iter().filter(|(mode, ..)| rows.iter().any(|row| is_in(row, *mode))).collect();
    let top = if modes.len() > 1 { MODES } else { 0.0 };
    let own = rows.iter().filter(|row| is_in(row, mode));
    let (kinds, others): (Vec<_>, Vec<_>) = own.partition(|row| matches!(row[0].paints, Paints::Kind(_)));
    // The single plants are closed at first, and a page has as many as there is room for.
    let left = below.height - FOOT - top - PANEL.y;
    let fit = ((left / TABS) as usize).saturating_sub(others.len() + 2).max(2);
    let is_painted = |row: &&Vec<Tab>| row.iter().any(|tab| Some(tab.paints) == active);
    let page = brush.kinds.or_else(|| kinds.iter().position(is_painted).map(|row| row / fit)).map(|page| page.min(kinds.len().saturating_sub(1) / fit));
    let pages = kinds.len().div_ceil(fit);
    let open: Vec<_> = page.map_or(vec![], |page| kinds.iter().skip(page * fit).take(fit).collect());
    let mut high = if mode == Mode::Biomes { TILES * others.len() as f32 } else { TABS * others.len() as f32 };
    if !kinds.is_empty() {
        high += TABS * (1 + open.len() + usize::from(page.is_some() && pages > 1)) as f32;
    }
    let ends = if mode == Mode::Sculpt && rows.iter().flatten().any(|tab| matches!(tab.paints, Paints::Stamp(_))) { ends_of_sculpting(brush, active) } else { vec![] };
    high += TABS * ends.len() as f32;
    let is_biome = mode == Mode::Biomes && matches!(active, Some(Paints::Biome(_)));
    let (lacks, offer) = if is_biome { (&*brush.lacks, brush.offer.says()) } else { (&[][..], None) };
    let wrap = |ctx: &Paint<'_>, says: &str| parts::wrap(ctx.font, says, text::SMALL, PANEL.x - NOTE * 2.0);
    let mut lines: Vec<_> = lacks.iter().flat_map(|lack| wrap(ctx, lack)).map(|line| (line, ctx.theme.warning())).collect();
    lines.extend(offer.iter().flat_map(|says| wrap(ctx, says)).map(|line| (line, ctx.theme.quiet())));
    let can_copy = is_biome && matches!(brush.offer, Offer::Copy(_));
    let button = if can_copy { TABS } else { 0.0 };
    let note = if lines.is_empty() { 0.0 } else { lines.len() as f32 * NOTE_LINE + NOTE } + button;
    let panel = brush_panel(below, top + high + note);
    paint_panel(ctx, panel, hits);
    if modes.len() > 1 {
        let width = (panel.width - 12.0) / modes.len() as f32;
        for (number, (one, name, says)) in modes.into_iter().enumerate() {
            let rect = Rect::new(panel.x + 6.0 + number as f32 * width, panel.y + 4.0, width, 26.0);
            let color = if one == mode { ctx.theme.text } else { ctx.theme.quiet() };
            let middle = (rect.width - ctx.font.measure(name, 13.0).x) * 0.5;
            label(ctx.canvas, ctx.font, name, rect.x + middle, rect.y + 5.0, color);
            if one == mode {
                ctx.canvas.rounded_rect(Rect::new(rect.x + 6.0, rect.bottom() - 2.0, rect.width - 12.0, 2.0), 1.0, ctx.theme.accent);
            }
            hits.push(Region::new(rect, Hit::View3D(Chip::Mode(one)), says));
        }
    }
    let sliders = Rect::new(panel.x, panel.y + top, panel.width, PANEL.y);
    // As long as no biome is chosen they are those for all of them.
    let slider_hits = hits.len();
    paint_sliders(ctx, sliders, &brush.sliders(active.unwrap_or(Paints::Biome(0))), hits, Chip::Brush);
    if active == Some(Paints::Land(horizon::terrain::Tool::Thermal)) {
        hits[slider_hits + 2].hint = "Slopes steeper than this slide down.".into();
    }
    let mut y = sliders.bottom();
    let place = |tabs: usize, number: usize, y: f32, height: f32| {
        let width = (panel.width - 12.0) / tabs as f32;
        Rect::new(panel.x + 8.0 + number as f32 * width, y, width - 4.0, height)
    };
    if mode == Mode::Biomes {
        for (at, tab) in others.into_iter().flatten().enumerate() {
            let rect = place(3, at % 3, y + (at / 3) as f32 * TILES, TILES - 6.0);
            let is_active = active == Some(tab.paints);
            if is_active {
                ctx.canvas.rounded_rect(rect, 5.0, ctx.theme.chosen());
            }
            let looks = Rect::new(rect.x + 2.0, rect.y + 2.0, rect.width - 4.0, (rect.width - 4.0) / 1.5);
            if let Paints::Biome(which) = tab.paints
                && let Some(Some(image)) = biome_looks().get(which)
            {
                ctx.canvas.image(image, looks, Color::WHITE);
            }
            let (width, color) = if is_active { (2.0, ctx.theme.accent) } else { (1.0, ctx.theme.line()) };
            ctx.canvas.stroke_rect(rect, 5.0, width, color);
            let name = parts::fit(ctx.font, &tab.name, 13.0, rect.width - 4.0);
            let middle = (rect.width - ctx.font.measure(&name, 13.0).x) * 0.5;
            label(ctx.canvas, ctx.font, &name, rect.x + middle.max(2.0), looks.bottom() + 5.0, ctx.theme.text);
            hits.push(Region::new(rect, Hit::View3D(Chip::Paints(tab.paints)), tab.says.clone()));
        }
        if can_copy {
            let rect = Rect::new(panel.x + NOTE, panel.bottom() - button, panel.width - NOTE * 2.0, 24.0);
            paint_choice(ctx, rect, "Copy Models to Project", false);
            hits.push(Region::new(rect, Hit::View3D(Chip::CopyModels), "Copy the models of the Forest Sample into this project for all biomes"));
        }
        for (at, (line, color)) in lines.iter().enumerate() {
            let row = Rect::new(panel.x + NOTE, panel.bottom() - note + at as f32 * NOTE_LINE, panel.width - NOTE * 2.0, NOTE_LINE);
            parts::word(ctx.canvas, ctx.font, row, line, text::SMALL, *color);
        }
        return;
    }
    let mut row = |ctx: &mut Paint<'_>, tabs: Vec<(&str, &str, bool, Chip)>, hits: &mut Vec<Region>| {
        let count = tabs.len();
        for (number, (name, says, active, chip)) in tabs.into_iter().enumerate() {
            let rect = place(count, number, y, 24.0);
            paint_choice(ctx, rect, name, active);
            hits.push(Region::new(rect, Hit::View3D(chip), says.to_owned()));
        }
        y += TABS;
    };
    fn choices(tabs: &[Tab], active: Option<Paints>) -> Vec<(&str, &str, bool, Chip)> {
        tabs.iter().map(|tab| (&*tab.name, &*tab.says, active == Some(tab.paints), Chip::Paints(tab.paints))).collect()
    }
    for tabs in others {
        row(ctx, choices(tabs, active), hits);
    }
    for tabs in &ends {
        row(ctx, tabs.iter().map(|(name, says, chip)| (&**name, *says, false, *chip)).collect(), hits);
    }
    if kinds.is_empty() {
        return;
    }
    let count = kinds.iter().map(|row| row.len()).sum::<usize>();
    let name = match page {
        Some(page) if pages > 1 => format!("Plant types, page {} of {pages}", page + 1),
        _ => format!("Plant types ({count})"),
    };
    let (says, then) = if page.is_some() { ("Close the list", None) } else { ("Paint a single plant type", Some(0)) };
    row(ctx, vec![(&name, says, false, Chip::Kinds(then))], hits);
    for tabs in open {
        row(ctx, choices(tabs, active), hits);
    }
    if let Some(page) = page.filter(|_| pages > 1) {
        let turn = |name, to: usize| (name, "More plant types", false, Chip::Kinds(Some(to % pages)));
        row(ctx, vec![turn("Previous", page + pages - 1), turn("Next", page + 1)], hits);
    }
}

fn paint_edit_layers(ctx: &mut Paint<'_>, at: Vec2, brush: &Brush, rows: &[edit_layers::Row], hits: &mut Vec<Region>) {
    use EditLayerPress::*;
    use horizon_ui::look::{Icon, State};
    let chosen = rows.iter().find(|row| !row.is_base && row.asset.is_some() && row.asset == brush.edit_layer).unwrap_or(&rows[0]);
    let menu = brush.layer_menu.and_then(|part| rows.iter().find(|row| row.component == part && !row.is_base));
    let panel = Rect::new(at.x, at.y, PANEL.x, (rows.len() as f32 + 1.0) * 28.0 + 8.0);
    paint_panel(ctx, panel, hits);
    let button = |ctx: &mut Paint<'_>, hits: &mut Vec<Region>, x, y, width, name: &str, press, selected, hint: &str| {
        let rect = Rect::new(panel.x + x, panel.y + y, width, 24.0);
        paint_choice(ctx, rect, name, selected);
        hits.push(Region::new(rect, Hit::View3D(Chip::EditLayer(press)), hint.to_owned()));
    };
    let icon = |ctx: &mut Paint<'_>, hits: &mut Vec<Region>, x, y, symbol: Icon, lit: bool, press, hint: &'static str| {
        let rect = Rect::new(panel.x + x, panel.y + y, 24.0, 24.0);
        if symbol == Icon::MORE {
            tool_rows::more_button(ctx, rect, if lit { State::Over } else { State::Rest });
        } else {
            tool_rows::icon_toggle(ctx, rect, symbol, lit, State::Rest);
        }
        hits.push(Region::new(rect, Hit::View3D(Chip::EditLayer(press)), hint));
    };
    for (number, row) in rows.iter().enumerate() {
        let y = 4.0 + number as f32 * 28.0;
        let id = row.component;
        if row.is_base {
            button(ctx, hits, 4.0, y, 144.0, &row.name, Choose(id), chosen.component == id, "Sculpt the base");
        } else {
            let eye = if row.visible { Icon::EYE } else { Icon::EYE_OFF };
            icon(ctx, hits, 4.0, y, eye, row.visible, Show(id), if row.visible { "Hide this layer" } else { "Show this layer" });
            button(ctx, hits, 32.0, y, 84.0, &row.name, Choose(id), chosen.component == id, &row.name);
            let drag = brush.layer_strength.as_ref().filter(|drag| drag.component == id);
            let share = drag.map_or(row.strength, |drag| drag.value);
            let value = format!("{:.0}%", share * 100.0);
            let state = if drag.is_some() { State::Pressed } else { State::Rest };
            let area = Rect::new(panel.x + 118.0, panel.y + y, 60.0, 24.0);
            let track = tool_rows::compact_slider(ctx, area, &value, share, state);
            hits.push(Region::new(area, Hit::View3D(Chip::LayerStrength(id, track)), "Drag to adjust layer strength"));
            icon(ctx, hits, 208.0, y, Icon::MORE, menu.is_some_and(|row| row.component == id), Menu(id), "Layer actions");
        }
        icon(ctx, hits, 180.0, y, Icon::LOCK, row.locked, Lock(id), if row.locked { "Unlock for sculpting" } else { "Lock against sculpting" });
    }
    let y = 4.0 + rows.len() as f32 * 28.0;
    let has_room = rows.len() <= horizon::components3d::MAX_TERRAIN_EDIT_LAYERS;
    if let Some(row) = menu {
        if has_room && row.asset.is_some() {
            button(ctx, hits, 82.0, y, 72.0, "Duplicate", Duplicate(row.component), false, "Copy this layer and its height differences");
        }
        button(ctx, hits, 160.0, y, 72.0, "Remove", Remove(row.component), false, "Remove this layer from the terrain");
    }
    if has_room {
        button(ctx, hits, 4.0, y, if menu.is_some() { 72.0 } else { 228.0 }, "Add Layer", Add, false, "Add an empty height difference to this terrain");
    }
}

fn paint_height_import(ctx: &mut Paint<'_>, below: Rect, job: &mut height_maps::Import, hits: &mut Vec<Region>) {
    use height_maps::{Field, Press};
    use horizon::terrain::HeightImport;
    const RATIO_WARNING: &str = "The map will stretch to fit this coverage because the aspect ratios differ.";
    let available = (below.width - 2.0 * plates::AWAY).max(0.0);
    let width = available.min(340.0);
    if width < 40.0 || below.height < 40.0 {
        job.set_scroll_bounds(None, 0.0);
        return;
    }
    let x = below.x + plates::AWAY;
    let (left, inner) = (x + 10.0, (width - 20.0).max(0.0));
    let header_h = 53.0;
    let footer_h = 40.0;
    let Some(preview) = job.preview() else {
        let high = 106.0_f32.min(below.height);
        let panel = Rect::new(x, below.y, width, high);
        job.set_scroll_bounds(Some(panel), 0.0);
        paint_panel(ctx, panel, hits);
        tool_rows::title(ctx, Rect::new(left, panel.y + 8.0, inner, height::BADGE), "Import Height Map as Layer");
        let split = ((inner - 4.0) * 0.5).max(0.0);
        let cancel_w = 70.0_f32.min(split);
        let cancel = Rect::new(panel.right() - 10.0 - cancel_w, panel.bottom() - 34.0, cancel_w, 24.0);
        paint_choice(ctx, cancel, "Cancel", false);
        hits.push(Region::new(cancel, Hit::View3D(Chip::HeightImport(Press::Cancel)), "Close without adding a layer"));
        tool_rows::quiet_line(ctx, Rect::new(left, panel.y + 38.0, inner, height::BADGE), &job.status());
        return;
    };
    let custom = !preview.whole;
    let warns = preview.ratio_warning();
    let base_warn_h = if warns { tool_rows::warning_height(ctx.font, inner, RATIO_WARNING) } else { 0.0 };
    let base_rows = 87.0 + if custom { 58.0 } else { 0.0 } + if warns { base_warn_h + 6.0 } else { 0.0 };
    let picture_h = (below.height - header_h - footer_h - base_rows - 14.0).clamp(0.0, 122.0);
    let picture_part = if picture_h >= 12.0 { picture_h + 7.0 } else { 0.0 };
    let preliminary_body = picture_part + base_rows;
    let max_body_h = (below.height - header_h - footer_h).max(0.0);
    let scrolls = preliminary_body > max_body_h;
    let content_w = if scrolls { (inner - space::INNER).max(0.0) } else { inner };
    let warn_height = if warns { tool_rows::warning_height(ctx.font, content_w, RATIO_WARNING) } else { 0.0 };
    let total_body = picture_part + 87.0 + if custom { 58.0 } else { 0.0 } + if warns { warn_height + 6.0 } else { 0.0 };
    let body_h = total_body.min(max_body_h);
    let panel = Rect::new(x, below.y, width, (header_h + body_h + footer_h).min(below.height));
    job.set_scroll_bounds(Some(panel), total_body - body_h);
    let scroll = job.scroll;
    let Some(preview) = job.preview() else { return };

    paint_panel(ctx, panel, hits);
    tool_rows::title(ctx, Rect::new(left, panel.y + 8.0, inner, height::BADGE), "Import Height Map as Layer");
    let [wide, deep] = preview.pixels();
    tool_rows::quiet_line(ctx, Rect::new(left, panel.y + 31.0, inner, height::BADGE), &format!("{} · {wide} × {deep} pixels", job.name));

    let split = ((content_w - 4.0) * 0.5).max(0.0);
    let right = left + split + 4.0;
    let footer_split = ((inner - 4.0) * 0.5).max(0.0);
    let apply_w = 74.0_f32.min(footer_split);
    let cancel_w = 70.0_f32.min(footer_split);
    let apply_rect = Rect::new(panel.right() - 10.0 - apply_w, panel.bottom() - 34.0, apply_w, 24.0);
    let cancel_rect = Rect::new(apply_rect.x - 4.0 - cancel_w, apply_rect.y, cancel_w, 24.0);
    let body = Rect::new(left, panel.y + header_h, inner, (apply_rect.y - 6.0 - (panel.y + header_h)).max(0.0));

    let clipped_button = |ctx: &mut Paint<'_>, hits: &mut Vec<Region>, rect: Rect, name: &str, action: Press, active, hint: &'static str| {
        let Some(visible) = rect.intersection(body) else { return };
        if visible.height <= 0.0 || visible.width <= 0.0 {
            return;
        }
        tool_rows::clip_row(ctx, visible, |ctx| paint_choice(ctx, rect, name, active));
        hits.push(Region::new(visible, Hit::View3D(Chip::HeightImport(action)), hint));
    };
    let field = |ctx: &mut Paint<'_>, hits: &mut Vec<Region>, x, y, field: Field| {
        let name = format!("{}  {:.2} m", field.label(), preview.value(field));
        clipped_button(ctx, hits, Rect::new(x, y, split, 24.0), &name, Press::Edit(field), false, "Edit meters");
    };

    let mut y = body.y - scroll;
    if picture_h >= 12.0 {
        let picture = Rect::new(left, y, content_w, picture_h);
        if let Some(visible) = picture.intersection(body) && visible.height > 0.0 && let Some(image) = &preview.picture {
            tool_rows::clip_row(ctx, visible, |ctx| tool_rows::preview(ctx, picture, image));
        }
        y += picture_h + 7.0;
    }
    field(ctx, hits, left, y, Field::Low);
    field(ctx, hits, right, y, Field::High);
    y += 29.0;
    clipped_button(ctx, hits, Rect::new(left, y, split, 24.0), "Add to Terrain", Press::Add, preview.blend == HeightImport::Add, "Add the map heights to the terrain");
    clipped_button(ctx, hits, Rect::new(right, y, split, 24.0), "Replace Terrain", Press::Replace, preview.blend == HeightImport::Replace, "Make the terrain match the map within the selected coverage");
    y += 29.0;
    clipped_button(ctx, hits, Rect::new(left, y, split, 24.0), "Whole Terrain", Press::Whole, preview.whole, "Fit the map over the whole terrain");
    clipped_button(ctx, hits, Rect::new(right, y, split, 24.0), "Size and Position", Press::Sized, !preview.whole, "Set the map's coverage along the terrain axes");
    y += 29.0;
    if custom {
        field(ctx, hits, left, y, Field::Width);
        field(ctx, hits, right, y, Field::Depth);
        field(ctx, hits, left, y + 29.0, Field::X);
        field(ctx, hits, right, y + 29.0, Field::Z);
        y += 58.0;
    }
    if warns {
        let warn_rect = Rect::new(left, y, content_w, warn_height);
        if let Some(visible) = warn_rect.intersection(body) && visible.height > 0.0 {
            tool_rows::clip_row(ctx, visible, |ctx| {
                tool_rows::warning_lines(ctx, warn_rect, RATIO_WARNING);
            });
        }
    }
    tool_rows::scroll_thumb(ctx, body, total_body, scroll);
    paint_choice(ctx, cancel_rect, "Cancel", false);
    hits.push(Region::new(cancel_rect, Hit::View3D(Chip::HeightImport(Press::Cancel)), "Close without adding a layer"));
    paint_choice(ctx, apply_rect, "Add Layer", true);
    hits.push(Region::new(apply_rect, Hit::View3D(Chip::HeightImport(Press::Apply)), "Import as a new terrain edit layer"));
}

/// What there is to press below the tools for the land, row after row.
fn ends_of_sculpting(brush: &Brush, active: Option<Paints>) -> Vec<Vec<(String, &'static str, Chip)>> {
    let mut rows = vec![];
    if let Some(name) = brush.map_name(active) {
        rows.push(vec![(name.to_owned(), "Choose another height map", Chip::HeightMap(MapAsked::Take))]);
    }
    if active.is_some_and(EngineWorkspaceView::works_everywhere) {
        rows.push(vec![("Apply to Whole Terrain".to_owned(), "Apply the tool with these settings to the whole terrain", Chip::WholeLand)]);
    }
    rows.push(vec![("Export Height Map...".to_owned(), "Write elevation in meters to EXR, or export a 16-bit PNG or RAW", Chip::HeightMap(MapAsked::Give))]);
    rows.push(vec![("Import Height Map as Layer...".to_owned(), "Preview a PNG, RAW or EXR height map and add it as an edit layer", Chip::HeightMap(MapAsked::Layer))]);
    rows
}

/// The track of a slider in a panel.
fn track(panel: Rect, which: usize) -> Rect {
    Rect::new(panel.x + 12.0, panel.y + 28.0 + which as f32 * SLIDE, panel.width - 24.0, 4.0)
}

/// Where on a track a point of the window is, from 0 to 1.
fn share_at(track: Rect, x: f32) -> f32 {
    ((x - track.x) / track.width).clamp(0.0, 1.0)
}

/// Why the viewport doesn't show the document at `path`.
fn unreadable(path: &Path, why: &str, empty: bool) -> Notice {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // The name is enough, the folders before it would fill the line.
    let whole = path.to_string_lossy();
    let reason = if whole.is_empty() { why.to_owned() } else { why.replace(&*whole, &name) };
    let shown = if empty { "nothing is rendered" } else { "the viewport shows the previous version" };
    Notice { title: format!("Can't read {name}, {shown}"), reason, is_low: false }
}

/// The ground of a panel over the picture, where a click is not meant for the scene.
pub(super) fn paint_panel(ctx: &mut Paint<'_>, panel: Rect, hits: &mut Vec<Region>) {
    parts::plate(ctx.canvas, ctx.theme, panel);
    hits.push(Region::new(panel, Hit::View3D(Chip::Panel), ""));
}

/// Three sliders in a panel, which stand at these places from 0 to 1.
fn paint_sliders(ctx: &mut Paint<'_>, panel: Rect, sliders: &[(f32, String); 3], hits: &mut Vec<Region>, chip: fn(usize) -> Chip) {
    for (which, (share, says)) in sliders.iter().enumerate() {
        let track = track(panel, which);
        label(ctx.canvas, ctx.font, says, track.x, track.y - 20.0, ctx.theme.text);
        ctx.canvas.rounded_rect(track, 2.0, ctx.theme.filled());
        let filled = Rect::new(track.x, track.y, track.width * share, track.height);
        ctx.canvas.rounded_rect(filled, 2.0, ctx.theme.accent);
        ctx.canvas.circle(Vec2::new(filled.right(), track.center().y), 6.0, ctx.theme.accent);
        let grip = Rect::new(track.x - 8.0, track.y - 9.0, track.width + 16.0, 22.0);
        hits.push(Region::new(grip, Hit::View3D(chip(which)), "Drag to adjust"));
    }
}

/// What the pointer does while a button is held in the view, beside steering the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    /// Drags a handle of the selection.
    Grip,
    /// Draws a frame round what is to be chosen, from this point of the window.
    Frame(Vec2),
    /// Moves a slider of the detail.
    Slide(usize),
    /// Moves a slider of the brush, for what it paints.
    SlideBrush(usize, Paints),
    LayerStrength(Rect),
    /// Moves a slider of the panel for copies.
    SlideTool(u8),
    /// Places a regional cut on the selected model.
    CutRegion,
    ResizeCut,
    /// Moves that panel, which was so far from the pointer.
    MoveTool(Vec2),
    Plan,
    ShapeEdit,
    Kit,
    /// Paints grass.
    Brush,
    Growth,
    /// A marker that is being put down, which turns to the pointer.
    Mark,
}

/// What the pointer can pull at over a 3D scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Grasp {
    Tool(Grip),
    Path(path3d::Held),
    Shape(usize),
    CutSize(u8),
    Range(ranges::Grip),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SceneTool {
    Art,
    Cut,
    Ruin,
    Growth,
    Ruler,
    Route,
    Kit,
    Shape,
    Plan,
}

enum SolidKind<'a> {
    Building { collision: bool },
    Block(&'a PrototypeBlock3D),
    Model(&'a Mesh3D),
}

/// What lies over a 3D scene, but for the plates with buttons and the panels.
pub(super) type OverScene = SceneOverlay<Grasp>;

/// Whether a part of the workspace lies over the viewport at a point.
fn is_covered(hits: &[Region], point: Vec2) -> bool {
    hits.iter().any(|region| region.area.contains(point))
}

/// A handle that is dragged, and what for.
struct Dragged {
    index: usize,
    /// Which component of the entity is the block, for its faces.
    block: Option<usize>,
    pull: Pull,
    along: Along,
    edit: DragEdit,
    says: String,
    neighbours: Snap,
    /// What it could take hold of with one of its corners.
    corners: Vec<Vec3>,
    /// The neighbours that it touches now, and the corner it has.
    met: Vec<usize>,
    corner: Option<Vec3>,
    /// It is a copy, and the original stays.
    copy: bool,
    /// A number that was typed meanwhile, which counts and not the pointer.
    typed: String,
    /// Where all that moves is by now, as long as the text doesn't say so.
    ahead: Vec<(usize, Place3)>,
    field: Option<FieldPreview>,
}

impl Dragged {
    fn place(&self, index: usize) -> Option<Place3> {
        let at = self.ahead.binary_search_by_key(&index, |(index, _)| *index).ok()?;
        Some(self.ahead[at].1)
    }
}

/// What a key writes into a number.
fn figure(key: Key) -> Option<char> {
    const ROW: [Key; 10] = [Key::Number0, Key::Number1, Key::Number2, Key::Number3, Key::Number4, Key::Number5, Key::Number6, Key::Number7, Key::Number8, Key::Number9];
    const PAD: [Key; 10] = [
        Key::Keypad0, Key::Keypad1, Key::Keypad2, Key::Keypad3, Key::Keypad4, Key::Keypad5, Key::Keypad6, Key::Keypad7, Key::Keypad8, Key::Keypad9,
    ];
    if let Some(digit) = ROW.iter().chain(&PAD).position(|known| *known == key) {
        return char::from_digit(digit as u32 % 10, 10);
    }
    match key {
        Key::Minus | Key::KeypadSubtract => Some('-'),
        Key::Period | Key::Comma | Key::KeypadDecimal => Some('.'),
        _ => None,
    }
}

/// Something let go over the picture, until it is known what is under it.
pub(super) struct Dropped {
    path: PathBuf,
    ticket: PickTicket,
    /// Where it looked from there.
    ray: (Vec3, Vec3),
    /// Shift was held, so its up is the surface's normal.
    aligned: bool,
    /// Ctrl was held, so it stays where the pointer was and not on the grid.
    free: bool,
}

/// Something from the assets while it is held over the picture.
#[derive(Default)]
struct Carried {
    /// What is asked about right now, and where the pointer went since. One question at a time, as the answer
    /// takes some frames.
    asked: Option<Dropped>,
    next: Option<(Vec2, Modifiers)>,
    /// Where it would stand if it was let go now, and how it would be turned.
    spot: Option<(Vec3, Quat)>,
}

/// A model that was let go, until its mesh is there and says how far below its origin it reaches.
struct Landing {
    index: usize,
    name: String,
    /// Where it was put.
    at: Vec3,
    /// How the surface there turns it.
    turn: Quat,
}

impl Landing {
    /// It is where `document` has it now.
    fn of(document: &Document, index: usize, turn: Quat) -> Self {
        let node = &document.entities[index];
        Self { index, name: node.name.clone(), at: node.place(&document.source).position, turn }
    }
}

/// What to say about a model that was hardly made in metres.
fn oddly_sized(name: &str, size: Vec3) -> Option<String> {
    let most = size.max_element();
    if most > 50.0 {
        Some(format!("{name} is {most:.0} m in size. If it was modeled in centimeters, set Scale to 0.01."))
    } else if most > 0.0 && most < 0.05 {
        Some(format!("{name} is only {:.1} cm in size. Increase Scale if it should be larger.", most * 100.0))
    } else {
        None
    }
}

/// How something stands on a surface: upright, or with its up along the normal.
fn standing(normal: Vec3, aligned: bool) -> Quat {
    if aligned && normal.is_normalized() { Quat::from_rotation_arc(Vec3::Y, normal) } else { Quat::IDENTITY }
}

const BLOCK: &str = "PrototypeBlock3D";
const WATER: &str = "Water3D";
/// Metres of the box that shows where an opening in the terrain is.
const HOLE_HIGH: f32 = 1.0;
/// Metres above the ground at which a new water has its surface, so that it can be seen before there is a hollow for it.
pub(super) const ABOVE_GROUND: f32 = 0.2;
/// Metres above the ground at which a new lamp hangs. On it, it lights next to nothing.
const LAMP: f32 = 2.5;
/// The entry of the menu for new entities that makes a player.
const PLAYER: &str = "Player with Own Script";
pub(super) const KIT_ENTRY: &str = "Building: Kit";
const WIND_HINT: &str = "Realtime preview: animation of the selected character, particles, wind. Wind requires an Environment3D with wind.strength above 0.";
const STEPS_HINT: &str = if cfg!(target_os = "macos") {
    "Grid snapping (G). Objects also snap to the sides of adjacent objects. Hold Cmd to disable."
} else {
    "Grid snapping (G). Objects also snap to the sides of adjacent objects. Hold Ctrl to disable."
};

/// What a document was seen as when another one took its place.
struct Kept {
    scene: DocumentWorld3D,
    stage: SceneView,
}

/// The camera moves while a scene loads, and then others are the nearest.
const SORTED_EVERY: Duration = Duration::from_millis(500);

pub(super) struct Viewport3D {
    /// The models of the project, which others show too.
    pub(super) library: Rc<Library3D>,
    pub(super) brush: Brush,
    /// Copies that are on show while their panel is open.
    copies: Option<repeat::Copies>,
    /// The group that is chosen, if it is one that was scattered.
    scattering: Option<scattering::Scattering>,
    undone_scatter: Option<scattering::Undone>,
    wayside: Option<wayside::Wayside>,
    pub(super) plan: Option<plan::PlanPanel>,
    shape_edit: Option<shape_edit::ShapeEdit>,
    shape_target: Option<shape_edit::ShapeTarget>,
    shape_writing: bool,
    shape_cancel_open: bool,
    shape_draft: Option<(horizon::build3d::PolygonMesh, Vec3)>,
    art: Option<art::ArtPanel>,
    kit: Option<kit::Kit>,
    art_catalogue: super::building_art::Catalogue<super::building_art::MeasuredArt>,
    kit_catalogue: super::building_art::Catalogue<horizon::components3d::KitPiece3D>,
    breaking: Option<breaking::Breaking>,
    ruining: Option<ruining::Ruining>,
    /// Last draft recipe submitted to the extractor, so tools never clash and tests can verify it stays intact.
    pub(super) cut_draft: Option<(horizon::scene::ComponentId, Arc<horizon::assets3d::MadeMesh>)>,
    growing: Option<growing::Growing>,
    falling: Option<drop::Falling>,
    ruler: ruler::Ruler,
    navigation: navigation::Navigation,
    tool_warning: Color,
    range_drag: Option<ranges::Drag>,
    saved_views: saved_views::SavedViews,
    view_save_problem: Option<String>,
    view_saves: saved_views::ViewSaves,
    /// Chunks or rubble that are being written.
    baking: Option<breaking::Baking>,
    /// Where the panel of these two is.
    tool_stands: tool_panel::Stands,
    /// Physics knows the colliders of the scene as they are, with the shapes of all models.
    ground_known: bool,
    /// Whether the scene was read since the last frame, by somebody who couldn't wait for the next one.
    was_read: bool,
    /// Land is another one since then. What stands on it follows when the brush is let go.
    sculpted: bool,
    path: PathBuf,
    pub(super) scene: DocumentWorld3D,
    pub(super) stage: SceneView,
    /// The last documents, so that going back to one shows it at once.
    kept: HashMap<PathBuf, Kept>,
    /// The presets that the shown scene knows.
    presets: Option<Presets>,
    /// The material files that the scene knows.
    looks: Option<Looks>,
    /// Whatever is held here, the stage knows that something is.
    hold: Option<(Hold, Vec2)>,
    pick: Option<PickTicket>,
    /// What is clicked is added to the selection, or taken out of it.
    picks_also: bool,
    /// Where the menu opens once it is known what is there, after a right click.
    menu_at: Option<Vec2>,
    /// The poses of the running game that are on show, by their version, and what was held then.
    followed: Option<(u64, Vec<usize>)>,
    dragged: Option<Dragged>,
    /// When the models that are still cooked were last put in the order of their distance.
    sorted: Option<Instant>,
    /// The path whose handle is held.
    pub(super) bend: Option<Bend>,
    dropped: Option<Dropped>,
    carried: Option<Carried>,
    landing: Option<Landing>,
    /// The blocks that were added since the camera moved.
    row: ground::Row,
    /// How far the last copy that was dragged went, for another one.
    copied: Option<Vec3>,
    /// What there is to say about the size of the model that landed last.
    odd: Option<String>,
    /// What the console and the list of problems have been told about strands of hair that can't be drawn.
    hair_faults: Vec<HairFault>,
    /// V is held, and what is dragged goes with one of its corners.
    by_corner: bool,
    /// Metres.
    pub(super) grid: Option<f32>,
    /// Whether handles follow the axes of the entity and not the world's.
    own_axes: bool,
    /// The selection that has its line, the text it was found in, and whether it has none while somebody sculpts it.
    marked: Option<(Vec<usize>, (u64, bool))>,
    /// The environments of the last frame, and until when their light is new to the view.
    lit: (Vec<Environment3D>, Option<Instant>),
    /// What the picture is drawn with, and whether that was chosen here. Otherwise it is what the scene asks for, and the
    /// game shows the same.
    detail: Detail,
    own_detail: bool,
    /// Resolved values, including the overrides chosen in the light menu.
    lighting: [bool; 4],
    graphics: Option<Box<GraphicsWindow3D>>,
    correcting_view: bool,
    /// How far down the plates reach, whose menus and panels are below them.
    top: f32,
    more_tools: Vec<(String, Hit)>,
    more_looks: Vec<(String, Hit)>,
    /// Where the panels were in the last frame. The brush paints nothing below them.
    panels: Vec<Rect>,
    /// Whether the sliders are open, and whether the counts are shown.
    sliders: bool,
    counts: bool,
    stats: Stats3D,
    /// The chosen figures that play their clips, and for how long they have.
    acting: (Vec<EntityId>, f64, Instant),
    /// Those of them whose soft motion somebody tunes. They run, stop, turn and jump on the spot, so that each value can be seen.
    tuned: Vec<(EntityId, MotionTrial3D)>,
    /// The clip a model that landed stands with, and the entity.
    idle: Option<(usize, String)>,
    /// A clip from another file that is looked at on a figure.
    trial: Option<clips::Trial>,
    /// Who shows it, and since when.
    tries: Option<(EntityId, Instant)>,
}

/// Documents beside the one on show whose worlds are kept.
const MOST_KEPT: usize = 4;

impl Viewport3D {
    /// Read the active preset before the first scene draw. Loading preferences
    /// here keeps offscreen thumbnails and asset imports independent of them.
    fn renderer_settings(&mut self) -> &mut GraphicsWindow3D {
        self.graphics.get_or_insert_with(|| {
            let mut menu = GraphicsWindow3D::for_game("Hex").unwrap_or_else(|why| {
                eprintln!("Viewport graphics settings apply to this session only. {why}");
                GraphicsWindow3D::default()
            }).in_editor();
            if self.stage.quality == Quality3D::Auto && self.stage.by_hand == Default::default() {
                self.stage.quality = menu.applied().selected;
                self.stage.by_hand = menu.applied().current().graphics;
            } else {
                menu.sync_view(self.stage.quality, self.stage.by_hand);
            }
            Box::new(menu)
        })
    }

    pub(super) fn landscape_owner(&self, document: &Document) -> Option<PathBuf> {
        self.scene.landscape_edits.as_ref()?.owner().filter(|owner| owner != &document.path)
    }

    pub(super) fn scene_path(&self) -> &Path {
        &self.path
    }

    pub(super) fn new(library: Rc<Library3D>, path: &Path) -> Self {
        let (saved_views, view_save_problem) = match saved_views::SavedViews::read(&library.root) {
            Ok(saved) => (saved, None),
            Err(why) => (saved_views::SavedViews::default(), Some(why)),
        };
        Self {
            path: path.to_owned(),
            scene: DocumentWorld3D::new(&library.root),
            stage: library.viewport(),
            library,
            brush: Brush::default(),
            ground_known: false,
            was_read: false,
            sculpted: false,
            kept: HashMap::new(),
            presets: None,
            looks: None,
            hold: None,
            pick: None,
            picks_also: false,
            menu_at: None,
            followed: None,
            dragged: None,
            sorted: None,
            bend: None,
            dropped: None,
            carried: None,
            landing: None,
            row: ground::Row::default(),
            copied: None,
            odd: None,
            hair_faults: vec![],
            by_corner: false,
            grid: Some(0.25),
            own_axes: false,
            marked: None,
            lit: (vec![], None),
            detail: Detail::default(),
            own_detail: false,
            lighting: [false; 4],
            graphics: None,
            correcting_view: false,
            top: plates::BELOW,
            more_tools: Vec::new(),
            more_looks: Vec::new(),
            panels: Vec::new(),
            sliders: false,
            counts: false,
            stats: Stats3D::default(),
            acting: (vec![], 0.0, Instant::now()),
            tuned: vec![],
            idle: None,
            trial: None,
            tries: None,
            copies: None,
            scattering: None,
            undone_scatter: None,
            wayside: None,
            plan: None,
            shape_edit: None,
            shape_target: None,
            shape_writing: false,
            shape_cancel_open: false,
            shape_draft: None,
            art: None,
            kit: None,
            art_catalogue: Default::default(),
            kit_catalogue: Default::default(),
            breaking: None,
            ruining: None,
            cut_draft: None,
            growing: None,
            falling: None,
            ruler: ruler::Ruler::default(),
            navigation: navigation::Navigation::default(),
            tool_warning: horizon_ui::Theme::default().warning(),
            range_drag: None,
            saved_views,
            view_save_problem,
            view_saves: saved_views::ViewSaves::default(),
            baking: None,
            tool_stands: tool_panel::Stands::default(),
        }
    }

    /// The figure of a trial in the world as it is now, which is made anew with each change of the text. It may stand in a
    /// prefab below the entity.
    fn figure_of(&self, index: usize, model: &str) -> Option<EntityId> {
        let has = |id: &EntityId| self.scene.world.get::<Mesh3D>(*id).is_some_and(|mesh| mesh.asset.as_str() == model);
        self.scene.family(index).into_iter().find(has)
    }

    /// Whom a dropped clip is for: a figure that is chosen, or the only kind there is in the scene. The entity of the document
    /// and the model.
    fn whom_to_try(&self, chosen: &[usize], count: usize) -> Option<(usize, String)> {
        let world = &self.scene.world;
        let model = |id: EntityId| world.get::<Mesh3D>(id).map(|mesh| mesh.asset.as_str().to_owned());
        let moves = |id: &EntityId| world.get::<Animator3D>(*id).is_some();
        let of = |index: usize| {
            let family = self.scene.family(index);
            let figure = family.iter().copied().filter(moves).find_map(model);
            figure.or_else(|| family.into_iter().find_map(model)).map(|model| (index, model))
        };
        if let Some(found) = chosen.iter().copied().find_map(of) {
            return Some(found);
        }
        let mut figures = (0..count).filter_map(|index| {
            let figure = self.scene.family(index).into_iter().filter(moves).find_map(model);
            figure.map(|model| (index, model))
        });
        let first = figures.next()?;
        figures.all(|(_, model)| model == first.1).then_some(first)
    }

    /// Shows the clip of the trial on its figure, and takes it off again from whoever had one before.
    fn try_on(&mut self, chosen: &[usize]) {
        // Whoever goes on to something else is through with it.
        self.trial.take_if(|trial| !trial.is_being_taken() && !chosen.is_empty() && !chosen.contains(&trial.index));
        let figure = self.trial.as_ref().and_then(|trial| Some((self.figure_of(trial.index, &trial.model)?, trial.shown()?.clone())));
        let world = &mut self.scene.world;
        if let Some((before, _)) = self.tries.take_if(|(id, _)| figure.as_ref().is_none_or(|(now, _)| now != id))
            && let Some(animator) = world.get_mut::<Animator3D>(before)
        {
            animator.try_on(None);
            animator.set_time(0.0);
        }
        let Some((id, clip)) = figure else { return };
        if world.get::<Animator3D>(id).is_none() {
            // Only the view has it. The document gets one when the clip is taken.
            world.add(id, Animator3D::default());
        }
        let (_, since) = self.tries.get_or_insert_with(|| (id, Instant::now()));
        if let Some(animator) = world.get_mut::<Animator3D>(id) {
            animator.try_on(Some(clip));
            animator.set_time(since.elapsed().as_secs_f32());
        }
    }

    /// Lets the chosen figures play their clips, and those with a [`SoftMotion3D`] go through all that it is there for. An editor has
    /// no ticks, so it tells them the time itself. All others stand at the first moment.
    fn act(&mut self, chosen: &[usize]) {
        let world = &self.scene.world;
        let plays = |id: &EntityId| world.get::<Animator3D>(*id).is_some_and(|animator| animator.playing);
        let family = chosen.iter().flat_map(|index| self.scene.family(*index));
        let now: Vec<_> = if self.stage.wind.blows() { family.filter(plays).collect() } else { vec![] };
        let (before, seconds, last) = &mut self.acting;
        let gone = last.elapsed().as_secs_f64().min(0.25);
        *last = Instant::now();
        *seconds = if *before == now { *seconds + gone } else { 0.0 };
        let is_tuned = |id: &EntityId| now.contains(id) && self.scene.world.get::<SoftMotion3D>(*id).is_some();
        let through: Vec<_> = self.tuned.extract_if(.., |(id, _)| !is_tuned(id)).collect();
        let new = now.iter().filter(|id| is_tuned(id) && !self.tuned.iter().any(|(tuned, _)| tuned == *id));
        let new: Vec<_> = new.map(|id| (*id, MotionTrial3D::default())).collect();
        self.tuned.extend(new);
        through.into_iter().for_each(|(id, trial)| trial.end(&mut self.scene.world, id));
        if !self.tuned.is_empty() {
            // It brings the bones of the models that are there.
            self.library.provide(&mut self.scene.world);
        }
        let mut moved = vec![];
        for (id, trial) in &mut self.tuned {
            if trial.go_on(&mut self.scene.world, *id, gone as f32, true) {
                moved.push(*id);
            }
        }
        for id in before.iter().filter(|id| !now.contains(id)) {
            if let Some(animator) = self.scene.world.get_mut::<Animator3D>(*id) {
                animator.set_time(0.0);
            }
        }
        for id in now.iter().filter(|id| !moved.contains(id)) {
            if let Some(animator) = self.scene.world.get_mut::<Animator3D>(*id) {
                animator.set_time(*seconds as f32 * animator.speed);
            }
        }
        *before = now;
        let held: Vec<_> = self.scene.world.query::<BoneAttachment3D>().map(|(id, _)| id).collect();
        if !held.is_empty() {
            self.library.provide(&mut self.scene.world);
            held.into_iter().for_each(|id| attach_to_bone(&mut self.scene.world, id));
        }
    }

    /// Lets the scene know the presets of the project, which its volumes name.
    fn give_presets(&mut self, presets: &Presets, place: impl Fn(&Path) -> String) {
        if self.presets.as_ref().is_some_and(|known| known.is(presets)) {
            return;
        }
        let own = presets.iter().filter(|preset| preset.wrong.is_none());
        let own = own.filter_map(|preset| Some((AssetPath::new(&place(preset.path.as_deref()?)), preset.values.clone())));
        self.scene.world.resources.insert(EnvironmentPresets3D::new(own));
        self.scene.world.note_given();
        self.presets = Some(presets.clone());
    }

    /// Lets the scene know the material files and the garments of the project.
    fn give_looks(&mut self, looks: &Looks) {
        if self.looks.as_ref().is_some_and(|known| known.is(looks)) {
            return;
        }
        looks.provide(&mut self.scene.world);
        self.looks = Some(looks.clone());
    }

    /// Goes to another document of the same project, and keeps what there is of the one before.
    fn turn_to(&mut self, path: &Path) {
        if self.path == path {
            return;
        }
        self.leave_chunks();
        self.clear_kit();
        self.clear_shape_tools();
        self.shape_writing = false;
        self.art = None;
        self.plan = None;
        horizon::components3d::end_building_preview(&mut self.scene.world);
        self.discard_growth();
        self.forget_fall();
        self.scene.clear_isolation();
        self.more_tools.clear();
        self.more_looks.clear();
        self.ruler = ruler::Ruler::default();
        self.navigation = navigation::Navigation::default();
        self.range_drag = None;
        (self.presets, self.looks) = (None, None);
        // The game may be over by the time somebody comes back.
        self.followed = None;
        self.scene.follow(&BTreeMap::new(), &[]);
        let next = self.kept.remove(path);
        let next = next.unwrap_or_else(|| Kept {
            scene: DocumentWorld3D::new(&self.library.root),
            stage: self.library.viewport(),
        });
        let mut before = Kept {
            scene: std::mem::replace(&mut self.scene, next.scene),
            stage: std::mem::replace(&mut self.stage, next.stage),
        };
        let light = before.scene.light();
        self.scene.set_light(light);
        self.stage.take_over(&mut before.stage);
        let before_path = std::mem::replace(&mut self.path, path.to_owned());
        if self.kept.len() >= MOST_KEPT
            && let Some(any) = self.kept.keys().next().cloned()
        {
            self.kept.remove(&any);
        }
        self.kept.insert(before_path, before);
        (self.pick, self.marked) = (None, None);
        (self.dragged, self.dropped, self.landing, self.carried) = (None, None, None, None);
        self.bend = None;
        self.copied = None;
        self.trial = None;
        self.stage.extractor.mark([]);
        self.let_go();
    }

    /// Lets the scene show the document as it is now.
    pub(super) fn read_now(&mut self, document: &Document) {
        self.was_read |= self.scene.read(document);
        // It has the text of the last stroke then.
        if let Some(plants) = self.scene.world.resources.get_mut::<Plants3D>().filter(|_| !self.brush.is_painting()) {
            plants.let_go();
        }
    }

    fn follow_game(&mut self, document: &Document, game: Option<&LivePoses>, read: bool) {
        let followed = game.map(|game| {
            let held = self.dragged.as_ref().filter(|drag| drag.edit.matches(document)).map_or_else(Vec::new, |drag| {
                if drag.ahead.is_empty() { vec![drag.index] } else { drag.ahead.iter().map(|(index, _)| *index).collect() }
            });
            (game.solid_version, held)
        });
        if self.followed != followed || read && followed.is_some() {
            let held = followed.as_ref().map_or(&[][..], |(_, held)| held.as_slice());
            self.scene.follow(game.map_or(&BTreeMap::new(), |game| &game.solid), held);
            self.followed = followed;
            self.ground_known = false;
        }
    }

    fn draw(
        &mut self,
        document: &Document,
        game: Option<&LivePoses>,
        chosen: Vec<usize>,
        painting: bool,
        tried: Option<(usize, &FieldSet3D)>,
        area: Rect,
        card: Option<&Card>,
        frame: &mut Frame,
    ) {
        self.read_now(document);
        let read = std::mem::take(&mut self.was_read);
        document.masks.show(&mut self.scene.world);
        self.sculpted |= document.lands.show(&mut self.scene.world);
        self.follow_game(document, game, read);
        self.ground_known &= !read;
        if self.sculpted && !self.brush.is_painting() {
            (self.sculpted, self.ground_known) = (false, false);
        }
        self.library.models.borrow_mut().read(self.library.scene.get(), document);
        // A line around the whole terrain, and around all that stands before it, says nothing to somebody who sculpts it.
        let is_plain = painting && self.brush.canvas.land.is_some();
        let known = (document.revision(), is_plain);
        if self.marked.as_ref().is_none_or(|(old, was)| *old != chosen || *was != known) {
            self.stage.extractor.mark(chosen.iter().filter(|_| !is_plain).flat_map(|index| self.scene.family(*index)));
            self.marked = Some((chosen, known));
        }
        let chosen = self.marked.as_ref().map_or(vec![], |(chosen, _)| chosen.clone());
        self.act(&chosen);
        self.try_on(&chosen);
        self.stage.detail = self.own_detail.then(|| self.detail.chosen());
        let own = tried.and_then(|(index, preset)| self.scene.put_on(index, preset));
        self.get_used_to_the_light(Instant::now());
        if let Some(again) = self.scene.show_landscape(&self.library.meshes, document) {
            wake(frame, again);
        }
        // Nothing ticks here, so somebody has to say when path models follow their paths and the ground.
        show_path_geometry(&mut self.scene.world);
        horizon::components3d::show_buildings(&mut self.scene.world);
        let waits_for_path_models = show_path_meshes(&mut self.scene.world);
        // Hair and growth need assets before the scene is drawn.
        if self.growing.is_some() || self.scene.world.resources.contains::<Growths3D>() || self.scene.world.query::<Hair3D>().next().is_some() {
            self.library.provide(&mut self.scene.world);
        }
        self.prune_growth(document, &chosen);
        document.growth.show(&mut self.scene.world, self.growing.as_ref().and_then(growing::Growing::held));
        show_growth(&mut self.scene.world, frame);
        self.update_growth(document, &chosen, frame);
        let waits_for_growth = self.scene.world.resources.get::<Growths3D>().is_some_and(Growths3D::awaits_models)
            || self.growing.as_ref().is_some_and(growing::Growing::awaits_model);
        if game.is_none() {
            self.scene.world.resources.get_or_default::<DebugDraw3D>().prepare_pipelines();
        }
        if self.navigation.present(&mut self.scene.world, game.is_none()) {
            wake(frame, 0.0);
        }
        let mut guides = DebugGeometry3D::default();
        if game.is_none() {
            self.ruler.lines(&mut guides, self.tool_warning);
            self.navigation.lines(&mut guides, self.tool_warning);
        }
        tool_lines::present(&mut self.scene.world, guides);
        let field = self.field_preview(document).and_then(|field| field.take(self, document));
        self.stage.draw(&self.scene.world, area, &[], card, frame);
        self.correcting_view = false;
        #[cfg(any(windows, target_os = "macos"))]
        if game.is_none() && self.stage.looks_around()
            && let Some(window) = self.graphics.as_ref().filter(|w| !w.is_open())
            && let profile = window.applied().current()
            && profile.warp == Some(horizon::video::WarpMode::Horizon)
        {
            let limit = profile.warp_limit_mdeg.map_or_else(
                || horizon::video::LateLook::default().maximum_degrees,
                |mdeg| mdeg as f32 * 0.001,
            );
            self.stage.late_look(frame, limit);
            self.correcting_view = frame.late_view.is_some();
        }
        if let Some(field) = field {
            field.restore(&mut self.scene.world);
        }
        if let Some(own) = own {
            self.scene.take_off(own);
        }
        let shown = frame.world3d.as_ref().and_then(|world| world.views.first());
        if let Some(shown) = shown
            && self.stage.extractor.is_loading()
            && self.sorted.is_none_or(|at| at.elapsed() > SORTED_EVERY)
        {
            self.sorted = Some(Instant::now());
            self.library.meshes.nearest_first(&self.scene.world, shown.camera.position);
        }
        if let Some(view) = shown {
            let settings = &view.settings;
            self.lighting = [settings.contact_shadows, settings.rays.sun_shadows, settings.rays.rtxgi, settings.rays.reflections];
            if let Some(window) = &mut self.graphics {
                window.observe(settings);
            }
        }
        if let (false, Some(shown)) = (self.own_detail, shown) {
            self.detail = Detail::of(&shown.settings);
        }
        if waits_for_growth {
            self.library.provide(&mut self.scene.world);
            show_growth(&mut self.scene.world, frame);
            self.update_growth(document, &chosen, frame);
            let arrived = !self.scene.world.resources.get::<Growths3D>().is_some_and(Growths3D::awaits_models);
            if arrived {
                wake(frame, 0.0);
            }
        }
        let library = &self.library;
        let provide = |world: &mut World| library.provide(world);
        // The heights of land come from files, which may be others at any time.
        let has_land = self.scene.world.resources.get::<TerrainHeights3D>().is_some_and(|heights| !heights.is_empty());
        if self.stage.extractor.waits_for_heights() || has_land || waits_for_path_models || has_path_geometry(&self.scene.world) {
            provide(&mut self.scene.world);
        }
        if waits_for_path_models && !show_path_meshes(&mut self.scene.world) {
            // The model has a size now, and the rest of the path models are still to be seen.
            frame.wake_after = Some(0.0);
        }
        let grows = !self.stage.extractor.grass().is_empty()
            || self.stage.extractor.needs_ground()
            || self.scene.world.resources.contains::<Plants3D>();
        // A point of a path goes over the ground.
        if grows || painting || self.bend.is_some() {
            let changed = !self.ground_known;
            if painting {
                let one = chosen.first().filter(|_| chosen.len() == 1).and_then(|index| self.scene.id_of(*index));
                if changed || self.brush.canvas.is_of_another(&self.scene.world, one) {
                    self.brush.canvas.take(&self.scene.world, one, provide);
                }
            }
            // The shape of a model is there with its mesh.
            self.ground_known = !self.stage.extractor.is_loading();
            if grass3d::grow(&mut self.scene, self.stage.extractor.grass(), changed, provide) {
                frame.wake_after = Some(0.0);
            }
        }
        if let Some(next) = self.next_picture() {
            wake(frame, next);
        }
    }

    /// The exposure follows a new light over some seconds, as it should in a game. Whoever tries presets would look into the
    /// dark after a bright one, and at a white screen after the night. So it is right at once when the environment changes.
    fn get_used_to_the_light(&mut self, now: Instant) {
        let there = || self.scene.world.query::<Environment3D>().map(|(_, environment)| environment);
        if !there().eq(&self.lit.0) {
            self.lit = (there().cloned().collect(), Some(now + GETS_USED));
        }
        self.stage.extractor.cover(self.lit.1.is_some_and(|until| now < until));
    }

    /// In how many seconds another picture is due although nobody does anything.
    fn next_picture(&self) -> Option<f32> {
        let acts = (!self.acting.0.is_empty() || self.tries.is_some()).then_some(ACTING);
        acts.or(self.stage.next_frame())
    }

    /// Where a ground over the mesh of an entity lies, its size and its middle seen from the entity in metres.
    pub(super) fn lies(&self, index: usize) -> Option<(Vec2, Vec2)> {
        let id = self.scene.id_of(index)?;
        let (low, high) = self.stage.extractor.bounds(id)?;
        let frame = Terrain3D::default().frame(&self.scene.world.world_matrix(id)?);
        let corners = [low, Vec3::new(low.x, 0.0, high.z), Vec3::new(high.x, 0.0, low.z), high].map(|at| frame.place(at));
        let (from, to) = corners.iter().fold((corners[0], corners[0]), |(from, to), at| (from.min(*at), to.max(*at)));
        let round = |value: Vec2| (value * 100.0).round() / 100.0;
        Some((round(to - from), round((from + to) * 0.5)))
    }

    /// Glides to where an entity of the document fills the view, or everything without one.
    pub fn frame(&mut self, index: Option<usize>, size: Vec2) {
        let entity = index.and_then(|index| self.scene.id_of(index));
        // Its cell isn't loaded, and all of the scene isn't what somebody asked for.
        if index.is_some() && entity.is_none() {
            return;
        }
        self.stage.frame(&self.scene.world, entity, size);
    }

    /// Where a model or a prefab that was let go belongs, so that it stands on the surface and isn't half inside it.
    /// Nothing while its meshes aren't ready, and nothing any more once somebody moved it.
    fn landed(&mut self, document: &Document) -> Option<(usize, Place3)> {
        let landing = self.landing.as_ref()?;
        let node = document.entities.get(landing.index).filter(|node| node.name == landing.name);
        let place = node.map(|node| node.place(&document.source));
        let Some(place) = place.filter(|place| place.position.distance(landing.at) < 1e-3 && self.dragged.is_none()) else {
            self.landing = None;
            return None;
        };
        if !self.scene.is_up_to_date(document) {
            return None;
        }
        let is_prefab = document.entities[landing.index].base.is_some();
        if is_prefab && (self.stage.extractor.is_loading() || !self.has_its_models()) {
            // The part of it that is still missing may be the lowest one.
            return None;
        }
        let family = self.scene.family(landing.index);
        let span = join(family.into_iter().filter_map(|id| self.box_of(id)));
        let mesh = document.entities[landing.index].component("Mesh3D");
        // Of a prefab with nothing to be seen, a lamp or a sound, the origin is all there is.
        let own = document.world3(landing.index);
        let (low, high) = span.or(is_prefab.then_some((own.translation.into(), own.translation.into())))?;
        let landing = self.landing.take()?;
        self.odd = oddly_sized(&landing.name, high - low).filter(|_| !is_prefab);
        let asset = mesh.and_then(|mesh| document::field_value(&mesh.fields, &document.source, &["asset"]));
        let rig = asset.and_then(|asset| self.library.models.borrow().rig(&document::unquote(asset)));
        let idle = rig.and_then(|rig| {
            rig.clips.iter().map(|clip| clip.name.clone()).find(|name| name.to_ascii_lowercase().contains("idle"))
        });
        self.idle = idle.map(|clip| (landing.index, clip));
        // It still stands upright, so this is how far it reaches down along its own up.
        let lift = own.translation.y - low.y;
        let turned = !landing.turn.abs_diff_eq(Quat::IDENTITY, 1e-4);
        let parent = document.entities[landing.index].parent;
        let above = parent.map_or(glam::Affine3A::IDENTITY, |parent| document.world3(parent));
        if above.matrix3.determinant().abs() < 1e-9 {
            return None;
        }
        let position = landing.at + above.inverse().transform_vector3(landing.turn * Vec3::Y * lift);
        let rotation = if turned { Place3::angles(landing.turn * place.turn()) } else { place.rotation };
        // Less than that is what the cooked mesh is off by, and 0 is nicer to read than 0.0016.
        (turned || lift.abs() > 3e-3).then_some((landing.index, Place3 { position, rotation, ..place }))
    }

    /// Where the handles of an entity stand.
    fn stand(&self, document: &Document, index: usize) -> Stand {
        let ahead = self.dragged.as_ref().filter(|dragged| dragged.edit.matches(document)).and_then(|dragged| dragged.place(index));
        let world = self.falling.as_ref().and_then(|falling| falling.world_of(index)).unwrap_or_else(|| match ahead {
            Some(place) => {
                let parent = document.entities[index].parent;
                parent.map_or(glam::Affine3A::IDENTITY, |parent| document.world3(parent)) * place.matrix()
            }
            None => document.world3(index),
        });
        let (_, own, _) = world.to_scale_rotation_translation();
        let own_block = document.entities[index].component(BLOCK);
        let shape = own_block.and_then(|block| document::field_value(&block.fields, &document.source, &["shape"]));
        let shape = shape.map_or("box", str::trim);
        // A water has faces to pull at like a block, and lies below its entity.
        let water = document.entities[index].component(WATER).filter(|_| own_block.is_none());
        let (middle, usual) = match water {
            Some(_) => (Vec3::NEG_Y, Water3D::default().size),
            None => (blockout::middle(shape), Vec3::ONE),
        };
        let preview = self.field_preview(document).filter(|field| field.entity == index).map(|field| field.value);
        // Curved stairs have no box to pull at, their size is that of a step.
        let block = own_block.filter(|_| shape != "curved_stairs").or(water).map(|block| {
            let size = match preview {
                Some(FieldValue::Size(size)) => Some(size),
                _ => document::field_value(&block.fields, &document.source, &["size"]).and_then(document::vector3),
            };
            let half = size.unwrap_or(usual) * 0.5;
            (world * glam::Affine3A::from_translation(middle * half), half)
        });
        let hole = own_block.and_then(|block| {
            let value = |key| document::field_value(&block.fields, &document.source, &[key]);
            let sill = match value("shape")?.trim() {
                "doorway_wall" => false,
                "window_wall" => true,
                _ => return None,
            };
            let opening = match preview {
                Some(FieldValue::Opening(opening)) => opening,
                _ => value("opening").map_or(Some(PrototypeBlock3D::default().opening), document::vector4)?,
            };
            Some(gizmos3d::Hole { opening, sill })
        });
        let axes = if self.own_axes { own } else { glam::Quat::IDENTITY };
        let origin = world.translation.into();
        // Many paths have their entity in the middle of the world, far from where they go.
        let at = path3d::Path::of(document, index).and_then(|path| path.at(world).grip()).unwrap_or(origin);
        Stand { at, origin, own, axes, block, middle, hole }
    }

    /// Whether a button is held in it.
    /// Whether something is moved, turned or resized with its handles now.
    pub(super) const fn is_pulled(&self) -> bool {
        self.dragged.is_some()
    }

    pub(super) const fn is_held(&self) -> bool {
        self.stage.is_held()
    }

    /// What the icons of the markers need of it.
    pub(super) fn sight(&self) -> Sight<'_> {
        let moves = self.dragged.is_some() || self.followed.is_some();
        let SceneView { camera: eye, extractor, extent, .. } = &self.stage;
        Sight { eye, scene: &self.scene, extractor, extent: *extent, moves }
    }

    /// Everything solid that somebody can stand on or be inside of.
    pub(super) fn grounds(&self) -> Vec<EntityId> {
        let mut solids = self.solids();
        solids.retain(|id| self.carries(*id));
        solids
    }

    pub(super) fn has_grounds(&self) -> bool {
        self.solids().into_iter().any(|id| self.carries(id))
    }

    /// Whether every model of the scene is there, or known to be broken.
    pub(super) fn has_its_models(&self) -> bool {
        !self.library.models.borrow().is_busy()
    }

    /// Asks what is under the pointer, for something that is let go there.
    fn ask_place(&self, path: PathBuf, at: Vec2, area: Rect, held: Modifiers) -> Dropped {
        let (ticket, ray) = (self.stage.pick(at, area), self.stage.ray(at, area));
        Dropped { path, ticket, ray, aligned: held.shift, free: held.primary() }
    }

    /// Where it stands and how it is turned, once it is known what is under it.
    pub(super) fn answer(&self, dropped: &Dropped) -> Option<(Vec3, Quat)> {
        let (at, normal) = match self.stage.extractor.picked(dropped.ticket) {
            PickAnswer::Pending => return None,
            PickAnswer::Hit(hit) => (hit.position, hit.normal),
            PickAnswer::Nothing => {
                let grid = plane_meets(dropped.ray, Vec3::ZERO, Vec3::Y);
                let near = |place: &Vec3| place.distance(self.stage.camera.position) < ground::FAR;
                let ahead = || self.stage.camera.position + dropped.ray.1.normalize_or_zero() * ground::AHEAD;
                (grid.filter(near).unwrap_or_else(|| self.put_down(ahead(), ground::AHEAD, &HashSet::new()).at), Vec3::Y)
            }
        };
        // The height is the surface's own. On a slope it is another one a step of the grid further.
        let grid = self.grid.filter(|_| !dropped.free && (normal.y > 0.999 || !dropped.aligned));
        let at = Vec3::new(stepped(at.x, grid), at.y, stepped(at.z, grid));
        Some((at, standing(normal, dropped.aligned)))
    }

    /// Follows something that is held over the picture. Whether an answer is still to come.
    fn follow(&mut self, area: Rect) -> bool {
        let Some(mut carried) = self.carried.take() else { return false };
        if let Some(asked) = &carried.asked
            && let Some(spot) = self.answer(asked)
        {
            (carried.spot, carried.asked) = (Some(spot), None);
        }
        if carried.asked.is_none()
            && let Some((at, held)) = carried.next.take()
        {
            carried.asked = Some(self.ask_place(PathBuf::new(), at, area, held));
        }
        let open = carried.asked.is_some();
        self.carried = Some(carried);
        open
    }

    /// The active authored geometry of an entity, in the same order as building rendering.
    fn solid_kind(&self, id: EntityId) -> Option<SolidKind<'_>> {
        let entity = self.scene.world.entity(id)?;
        if let Some(block) = entity.enabled_components::<BlockMesh3D>().find(|block| !block.mesh.is_empty()) {
            return Some(SolidKind::Building { collision: block.collision });
        }
        if let Some(plan) = entity.enabled_components::<FloorPlan3D>().next() {
            return Some(SolidKind::Building { collision: plan.collision });
        }
        if horizon::components3d::cut_replaces_block(entity) {
            return entity.enabled_components::<Mesh3D>().find(|mesh| !mesh.asset.is_empty()).map(SolidKind::Model);
        }
        if let Some(block) = entity.enabled_components::<PrototypeBlock3D>().next() {
            return Some(SolidKind::Block(block));
        }
        entity.enabled_components::<Mesh3D>().next().map(SolidKind::Model)
    }

    fn building_mesh(&self, id: EntityId) -> Option<Arc<CollisionMesh>> {
        self.library.cooks().lock().ok()?.building_mesh(&self.scene.world, id)
    }

    fn solid_loading(&self, id: EntityId) -> bool {
        match self.solid_kind(id) {
            Some(SolidKind::Building { .. }) => self.building_mesh(id).is_none(),
            Some(SolidKind::Model(model)) => self.library.models.borrow().mesh(model.asset.as_str()).is_none(),
            _ => false,
        }
    }

    /// The box around the active solid, along the world's axes.
    pub(super) fn box_of(&self, id: EntityId) -> Option<Span> {
        match self.solid_kind(id) {
            Some(SolidKind::Building { .. }) => {
                let place = self.scene.world.world_matrix(id)?;
                let [low, high] = self.library.cooks().lock().ok()?.building_bounds(&self.scene.world, id)?;
                let half = (high - low) * 0.5;
                let middle = place.transform_point3((low + high) * 0.5);
                let turned = place.matrix3;
                let reach = turned.x_axis.abs() * half.x + turned.y_axis.abs() * half.y + turned.z_axis.abs() * half.z;
                Some((middle - reach, middle + reach))
            }
            Some(SolidKind::Block(block)) => {
                let place = self.scene.world.world_matrix(id)?;
                let half = Vec3::from(block.spec().size) * 0.5;
                let middle = place.transform_point3(blockout::middle_of(block.shape) * half);
                let turned = place.matrix3;
                let reach = turned.x_axis.abs() * half.x + turned.y_axis.abs() * half.y + turned.z_axis.abs() * half.z;
                Some((middle - reach, middle + reach))
            }
            Some(SolidKind::Model(_)) | None => self.stage.extractor.bounds(id),
        }
    }

    /// The corners of a solid in the world. For very large meshes use the corners of the box.
    fn corners(&self, id: EntityId) -> Vec<Vec3> {
        const MOST: usize = 4096;
        let Some(place) = self.scene.world.world_matrix(id) else { return vec![] };
        let positions = match self.solid_kind(id) {
            Some(SolidKind::Building { .. }) => self.building_mesh(id)
                .filter(|mesh| mesh.positions.len() <= MOST)
                .map(|mesh| mesh.positions.iter().copied().map(Vec3::from).collect()),
            Some(SolidKind::Block(block)) => Some(block.spec().mesh().positions),
            Some(SolidKind::Model(mesh)) => self.library.models.borrow().mesh(mesh.asset.as_str())
                .filter(|mesh| mesh.positions.len() <= MOST)
                .map(|mesh| mesh.positions.iter().copied().map(Vec3::from).collect()),
            None => None,
        };
        match positions {
            Some(positions) => positions.into_iter().map(|at| place.transform_point3(at)).collect(),
            None => self.box_of(id).map_or(vec![], |span| corners_of(span).to_vec()),
        }
    }

    /// Every active solid that is visible in the scene.
    fn solids(&self) -> Vec<EntityId> {
        let world = &self.scene.world;
        let mut seen = HashSet::new();
        world.query::<BlockMesh3D>().map(|(id, _)| id)
            .chain(world.query::<FloorPlan3D>().map(|(id, _)| id))
            .chain(world.query::<PrototypeBlock3D>().map(|(id, _)| id))
            .chain(world.query::<Mesh3D>().map(|(id, _)| id))
            .filter(|&id| seen.insert(id) && world.hierarchy_enabled(id) && !landscape::is_template(world, id))
            .filter(|&id| match self.solid_kind(id) {
                Some(SolidKind::Building { .. }) => horizon::components3d::building_section(world, id)
                    .is_some_and(|part| world.entity(id).is_some_and(|entity| entity.component_infos().any(|info| info.id == part && info.enabled))),
                Some(SolidKind::Block(block)) => block.csg == BlockCsg3D::None,
                Some(SolidKind::Model(_)) => true,
                None => false,
            })
            .collect()
    }

    /// Whether something can stand on the active solid.
    fn carries(&self, id: EntityId) -> bool {
        let world = &self.scene.world;
        let use_collider = match self.solid_kind(id) {
            None => return false,
            Some(SolidKind::Building { collision: true }) => return true,
            Some(SolidKind::Block(block)) if block.collision => return true,
            Some(SolidKind::Building { collision: false } | SolidKind::Block(_)) => false,
            Some(SolidKind::Model(_)) => true,
        };
        let above = std::iter::successors(Some(id), |id| world.parent_of(*id).flatten());
        above.filter_map(|id| world.entity(id))
            .find_map(|entity| entity.enabled_components::<Collider3D>().next())
            .map_or(use_collider, |collider| !collider.sensor)
    }

    /// Everything that is chosen, with all that is below it.
    fn families(&self, chosen: &[usize]) -> HashSet<EntityId> {
        chosen.iter().flat_map(|index| self.scene.family(*index)).collect()
    }

    /// What is chosen, which stands `at`, and what else is there.
    fn neighbours(&self, chosen: &HashSet<EntityId>, copy: bool, at: Vec3) -> Snap {
        let own = join(chosen.iter().filter_map(|id| self.box_of(*id))).unwrap_or((at, at));
        // A copy may stand right beside what it was copied from.
        let others = self.solids().into_iter().filter(|id| copy || !chosen.contains(id));
        Snap::new(own, others.filter_map(|id| self.box_of(id)).collect()).within(REACH)
    }

    /// How far each of `chosen` goes up so that it stands on what is below it, or on the ground of an empty scene.
    /// The lowest one goes first, so that what stands on it comes along.
    fn set_down(&self, document: &Document, chosen: &[usize]) -> Result<Vec<(usize, f32)>, String> {
        let mut own = Vec::new();
        for index in chosen {
            let family = self.families(&[*index]);
            let span = join(family.iter().filter_map(|id| self.box_of(*id)));
            if span.is_none() && family.iter().any(|&id| self.solid_loading(id)) {
                return Err(format!("{} is still loading", document.entities[*index].name));
            }
            // A lamp or a mark has no size.
            let at = Vec3::from(document.world3(*index).translation);
            own.push((*index, family, span.unwrap_or((at, at))));
        }
        own.sort_by(|a, b| a.2.0.y.total_cmp(&b.2.0.y));
        let mut solids = self.solids();
        solids.retain(|id| self.carries(*id));
        let mut moved: Vec<(usize, f32)> = vec![];
        for (number, (index, family, span)) in own.iter().enumerate() {
            let below = solids.iter().filter(|id| !family.contains(id)).filter_map(|id| {
                let by = match own.iter().position(|(_, family, _)| family.contains(id)) {
                    // It is above and still has to come down itself.
                    Some(other) if other > number => return None,
                    Some(other) => moved[other].1,
                    None => 0.0,
                };
                let (low, high) = self.box_of(*id)?;
                let over = low.x < span.1.x && high.x > span.0.x && low.z < span.1.z && high.z > span.0.z;
                (over && low.y + by <= span.1.y).then(|| self.triangles(*id, Vec3::Y * by))
            });
            let ground = snap3d::ground_under(*span, below.flatten());
            let ground = ground.or((span.0.y > 0.0).then_some(0.0));
            let ground = ground.ok_or_else(|| format!("No surface below {}", document.entities[*index].name))?;
            moved.push((*index, ground - span.0.y));
        }
        Ok(moved)
    }

    /// The triangles of a block, without what is cut out of it, or of a model, `by` further on in the world.
    pub(super) fn triangles(&self, id: EntityId, by: Vec3) -> Vec<[Vec3; 3]> {
        let world = &self.scene.world;
        let Some(place) = world.world_matrix(id) else { return vec![] };
        let of = |positions: &dyn Fn(u32) -> Vec3, indices: &[[u32; 3]]| {
            indices.iter().map(|corners| corners.map(|at| place.transform_point3(positions(at)) + by)).collect()
        };
        match self.solid_kind(id) {
            Some(SolidKind::Building { .. }) => {
                self.building_mesh(id).map_or(vec![], |mesh| of(&|at| Vec3::from(mesh.positions[at as usize]), &mesh.indices))
            }
            Some(SolidKind::Block(block)) => {
                let mesh = block_tree(world, id).and_then(|tree| tree.mesh().ok()).unwrap_or_else(|| block.spec().mesh());
                of(&|at| mesh.positions[at as usize], &mesh.indices)
            }
            Some(SolidKind::Model(mesh)) => {
                self.library.models.borrow().mesh(mesh.asset.as_str())
                    .map_or(vec![], |mesh| of(&|at| Vec3::from(mesh.positions[at as usize]), &mesh.indices))
            }
            None => vec![],
        }
    }

    /// The corner of what is chosen that is nearest to a point of the window.
    fn own_corner(&self, chosen: &[usize], point: Vec2, sight: &CameraSight) -> Option<Vec3> {
        let corners = self.families(chosen).into_iter().flat_map(|id| self.corners(id));
        corner_at(sight, corners, point, f32::MAX)
    }

    /// How far a new block that would go to `low` and `high` has to be moved so that it stands beside the blocks that
    /// are there, not in them. A floor below it and a hall that has room for it are no reason to move.
    fn beside(&self, low: Vec3, high: Vec3) -> Vec3 {
        const APART: f32 = 0.5;
        const FLOOR: f32 = 0.25;
        let there: Vec<(Vec3, Vec3)> = (self.scene.world.query::<PrototypeBlock3D>())
            .filter(|(_, block)| block.csg == BlockCsg3D::None)
            .filter_map(|(id, block)| {
                let (from, to) = self.box_of(id)?;
                let hall = matches!(block.shape, BlockKind3D::HollowRoom | BlockKind3D::Corridor);
                let holds = from.x < low.x && from.z < low.z && to.x > high.x && to.z > high.z;
                (!(hall && holds) && to.y > low.y + FLOOR).then_some((from, to))
            })
            .collect();
        // Along the axis that goes to the right in the picture, so that the row can be seen.
        let right = self.stage.camera.ahead().cross(Vec3::Y);
        let way = if right.x.abs() >= right.z.abs() { Vec3::X * right.x.signum() } else { Vec3::Z * right.z.signum() };
        let mut moved = Vec3::ZERO;
        // Each step leaves one block behind, so it ends.
        for _ in 0..=there.len() {
            let (low, high) = (low + moved, high + moved);
            let meets = |(from, to): &&(Vec3, Vec3)| (low + 1e-3).cmplt(*to).all() && (high - 1e-3).cmpgt(*from).all();
            let in_the_way = there.iter().find(meets);
            let Some((from, to)) = in_the_way else { break };
            let on = (*to - low).max(Vec3::ZERO) * way.max(Vec3::ZERO) + (high - *from) * (-way).max(Vec3::ZERO);
            // Half a metre is as fine as one wants to see in the text.
            moved += way * (((on.x + on.z + APART) * 2.0).ceil() * 0.5);
        }
        moved
    }

    /// What was clicked, once the renderer has said it: an entity of the document, or nothing.
    fn picked(&mut self) -> Option<Option<usize>> {
        let answer = self.stage.extractor.picked(self.pick?);
        let found = match answer {
            PickAnswer::Pending => return None,
            PickAnswer::Nothing => None,
            PickAnswer::Hit(hit) => self.stage.extractor.entity_at(&hit).and_then(|id| self.scene.index_of(id)),
        };
        self.pick = None;
        Some(found)
    }

    /// The entities of the document whose middle is seen in a frame, which is counted from the corner of the view.
    /// What only holds others together isn't one of them, because its parts are.
    fn within(&self, document: &Document, frame: Rect, size: Vec2) -> Vec<usize> {
        let world = &self.scene.world;
        let own = |id: EntityId| {
            // What comes from a prefab belongs to its instance.
            let parts = world.children_of(id).unwrap_or_default().iter();
            let parts = parts.filter(|part| !self.scene.is_of_the_document(**part));
            let parts = parts.filter_map(|part| self.stage.bounds(world, *part));
            join(self.stage.extractor.bounds(id).into_iter().chain(parts))
        };
        let middle = |index: usize, id: EntityId| match own(id) {
            Some((low, high)) => Some((low + high) * 0.5),
            // A lamp or a camera has a place only.
            None if !document.entities[index].components.is_empty() => Some(world.world_matrix(id)?.translation),
            None => None,
        };
        let is_in = |index: &usize| {
            let node = &document.entities[*index];
            !node.locked(&document.source)
                && self.scene.id_of(*index).filter(|id| world.hierarchy_enabled(*id)).is_some_and(|id| {
                    let at = middle(*index, id).and_then(|at| self.stage.camera.on_screen(at, size));
                    at.is_some_and(|at| frame.contains(at))
                })
        };
        (0..document.entities.len()).filter(is_in).collect()
    }

    fn slide(&mut self, which: usize, x: f32, area: Rect) {
        self.detail.0[which] = share_at(track(panel(self.under_the_plates(area)), which), x);
        self.own_detail = true;
    }

    fn slide_brush(&mut self, paints: Paints, which: usize, x: f32, area: Rect) {
        self.brush.slide(paints, which, share_at(track(brush_panel(self.under_the_plates(area), 0.0), which), x));
    }

    /// Leaves the text as it is, because it isn't the one any more that the drag began with.
    fn forget_drag(&mut self) {
        if self.dragged.take().is_some_and(|dragged| !dragged.ahead.is_empty()) {
            self.scene.read_again();
        }
    }

    pub(super) fn set_cut_draft(&mut self, draft: Option<(horizon::scene::ComponentId, Arc<horizon::assets3d::MadeMesh>)>) {
        self.cut_draft = draft.clone();
        self.stage.extractor.set_cut_draft(draft);
    }

    fn keep_scene_tool(&mut self, tool: SceneTool) {
        if self.ruining.take().is_some() {
            self.set_cut_draft(None);
        }
        if tool != SceneTool::Art {
            self.art = None;
        }
        if tool != SceneTool::Cut {
            self.leave_chunks();
        }
        if tool != SceneTool::Growth {
            self.discard_growth();
        }
        if tool != SceneTool::Ruler {
            self.ruler.active = false;
            self.ruler.clear();
        }
        if tool != SceneTool::Route {
            self.navigation.tests_path = false;
            self.navigation.clear_path();
        }
        if tool != SceneTool::Kit {
            self.clear_kit();
        }
        if tool != SceneTool::Shape {
            self.clear_shape_tools();
        }
        if tool != SceneTool::Plan
            && let Some(plan) = &mut self.plan
        {
            plan.stop_drawing();
        }
    }

    /// Whether a handle is held.
    const fn drags(&self) -> bool {
        self.dragged.is_some() || self.bend.is_some() || self.range_drag.is_some()
            || matches!(self.hold, Some((Hold::Plan | Hold::ShapeEdit | Hold::Kit | Hold::ResizeCut | Hold::LayerStrength(_), _)))
    }

    fn field_preview(&self, document: &Document) -> Option<FieldPreview> {
        self.range_drag.as_ref().and_then(|range| range.preview(document)).or_else(|| {
            let drag = self.dragged.as_ref().filter(|drag| drag.edit.matches(document))?;
            drag.field
        })
    }

    /// Something other than the camera is held from here on.
    fn take_hold(&mut self, hold: Hold, at: Vec2) {
        self.hold = Some((hold, at));
        self.stage.hold();
    }

    fn let_go(&mut self) {
        self.hold = None;
        self.stage.let_go();
    }
}

/// The middle of an entity of the document, for whoever turns about it.
fn middle_of(scene: &DocumentWorld3D, stage: &SceneView, index: Option<usize>) -> Option<Vec3> {
    let id = scene.id_of(index?)?;
    let boxed = stage.bounds(&scene.world, id).map(|(low, high)| (low + high) * 0.5);
    boxed.or_else(|| scene.world.world_matrix(id).map(|place| place.translation))
}

impl EngineWorkspaceView {
    pub(super) fn viewport_drag_value(&self, document: &Document, index: usize, component: Option<usize>, field: &str) -> Option<String> {
        let held = self.view3d.try_borrow().ok()?;
        let view = held.as_ref()?;
        if let Some(value) = view.field_preview(document).filter(|value| value.matches(index, component, field)) {
            return Some(value.value.text());
        }
        let drag = view.dragged.as_ref().filter(|drag| component.is_none() && drag.edit.matches(document))?;
        let place = drag.place(index)?;
        let value = match field {
            "position" => place.position,
            "rotation" => place.rotation,
            "scale" => place.scale,
            _ => return None,
        };
        Some(document::triple(value))
    }

    /// About where an entity of a 3D document is in the view, as far as it is in sight.
    pub(super) fn place_3d(&self, view: Rect, document: &Document, index: usize) -> Option<Rect> {
        let held = self.view3d.borrow();
        let at = held.as_ref()?.stage.camera.on_screen(document.world3(index).translation.into(), view.size())?;
        Some(Rect::from_min_size(view.min() + at - Vec2::splat(32.0), Vec2::splat(64.0)))
    }

    /// Whether a 3D document is on show. Behind the editor of another file it isn't.
    pub(super) fn is_3d(&self) -> bool {
        !self.editors.is_in_front() && self.document.as_ref().is_some_and(Document::is_3d)
    }

    /// Whether a 3D scene is open that isn't on show yet.
    pub(crate) fn is_preparing_3d(&self) -> bool {
        self.is_3d() && !self.view3d.borrow().as_ref().is_some_and(|view| view.stage.extractor.was_drawn())
    }

    /// Whether a frame had the open 3D scene in it. From then on the view asks for its next frames itself.
    #[cfg(test)]
    pub(crate) fn has_begun_3d(&self) -> bool {
        let path = self.document_path();
        self.is_3d() && self.view3d.borrow().as_ref().is_some_and(|view| Some(view.path.as_path()) == path)
    }

    /// Whether the 3D view still waits for a part of its scene. It then shows models as coarse as they are at first.
    pub(crate) fn is_loading_3d(&self) -> bool {
        self.is_preparing_3d() || self.is_3d() && self.view3d.borrow().as_ref().is_some_and(|view| view.stage.is_loading() || view.scene.waits_for_landscape())
    }

    /// Whether proxies of a large scene are cooked for the viewport.
    pub(crate) fn is_cooking_cells(&self) -> bool {
        self.is_3d() && self.cells.is_cooking()
    }

    /// Shows the layer that [`draw_3d`](Self::draw_3d) has filled by the time the canvas is drawn.
    pub(super) fn paint_3d(&self, ctx: &mut Paint<'_>, area: Rect, hits: &mut Vec<Region>) {
        // What the renderer did comes over the link that drawing uses too, so it is read here and not in a tick.
        let mut held = self.view3d.borrow_mut();
        let Some(view) = &mut *held else {
            // The last frame of the scene before, or the plain ground while there was none.
            return match self.library3d.there() {
                Some(library) => paint_layer(ctx, library.scene.get(), area),
                None => ctx.canvas.fill_rect(area, ctx.theme.field()),
            };
        };
        view.stage.paint_in(ctx, area);
        if let Some(window) = view.graphics.as_mut().filter(|w| w.is_open()) {
            view.stage.extractor.read_stats(&mut view.stats);
            window.draw(ctx.canvas, area, 0., Some(&view.stats), None);
            view.panels.clear();
            return;
        }
        view.navigation.set_ink(ctx.theme.info());
        view.tool_warning = ctx.theme.warning();
        let snap = view.grid.map_or("No snap".to_owned(), |step| format!("{step} m"));
        let (tools, more_tools) = self.tools_3d(view, &snap, ctx.font, area.width);
        view.more_tools = more_tools;
        let (looks, more_looks) = self.looks_3d(view, ctx.font, area.width);
        view.more_looks = more_looks;
        let plates = Plates::new(ctx.font, area, &tools, &looks);
        // The viewport's controls stay available while the scene is on its way.
        if view.stage.shows_loading(&view.path) {
            view.panels.clear();
            self.paint_plates(ctx, &plates, hits);
            return;
        }
        plates.cover(hits);
        view.top = plates.below - area.y;
        let status = view.scene.isolation_counts().map(|(shown, total)| format!("Isolated: {shown} of {total} entities"));
        let isolation = status.as_deref().map(|status| self.isolation_plate(status));
        let isolation = isolation.as_ref().and_then(|items| {
            let plate = plates.underneath(area, ctx.font, items);
            (plate.bottom() <= area.bottom()).then_some((plate, items))
        });
        if let Some((plate, _)) = isolation {
            hits.push(Region::new(plate, Hit::Note, ""));
            view.top = plate.bottom() - area.y + super::plates::APART;
        }
        view.stage.extractor.read_stats(&mut view.stats);
        let chosen = self.document.as_ref().zip(self.chosen_to_paint());
        let rows = chosen.map_or(vec![], |(document, index)| grass3d::rows(document, index, &view.scene));
        let pointer = self.hover.filter(|point| {
            area.contains(*point) && !is_covered(hits, *point) && !view.panels.iter().any(|panel| panel.contains(*point))
        });
        // The cursor moves independently of the scene during late look.
        // Avoid drawing handles anchored to the uncorrected camera.
        if !view.correcting_view {
            let (sight, mut over) = (view.stage.sight(area), self.over_scene.borrow_mut());
            self.lay_over_scene(&mut over, ctx.theme, view, &sight, &rows, pointer);
            over.lay(ctx.font, area);
            self.foot.set(area.bottom() - over.foot(PlateCorner::BottomLeft));
            over.paint(ctx, &sight, pointer.filter(|_| !view.stage.is_held()));
        }
        // Over the handles, which would lie across the buttons.
        self.paint_plates(ctx, &plates, hits);
        if let Some((plate, items)) = isolation {
            self.paint_status_plate(ctx, "Isolation", plate, items, hits);
        }
        let first = hits.len();
        let below = view.under_the_plates(area);
        if let Some(import) = &mut view.brush.height_import {
            paint_height_import(ctx, below, import, hits);
        } else if let Some(lines) = view.tool_lines() {
            let root = self.project.as_deref().unwrap_or(Path::new("."));
            let picture = |ctx: &mut Paint<'_>, area: Rect, file: &Path| {
                // One of several models of a file has the picture of all.
                let file = root.join(file.to_string_lossy().split('#').next().unwrap_or_default());
                super::thumbs::paint(ctx.canvas, ctx.theme, area, &self.thumbs.of(&file), &file, false, 1.0);
            };
            let title = lines.first();
            let busy = view.shape_writing && matches!(title, Some(tool_panel::Line::Title("Edit Shape")))
                || self.growth_preset_saving() && matches!(title, Some(tool_panel::Line::Title("Growth")))
                || matches!(title, Some(tool_panel::Line::Title("Break")))
                    && view.breaking.as_ref().is_some_and(breaking::Breaking::region_is_writing)
                || matches!(title, Some(tool_panel::Line::Title("Ruin"))) && view.ruin_is_writing();
            let tracks = tool_panel::paint(ctx, below, &lines, &mut view.tool_stands, self.pointer(), busy, &picture, hits);
            view.keep_tracks(tracks);
        } else if brush_panel(below, 0.0).right() < area.right() {
            let owner = self.document.as_ref().and_then(|document| view.landscape_owner(document));
            let layers = chosen.and_then(|(document, index)| edit_layers::rows(document, index));
            let below = if view.sliders { Rect::new(below.x, below.y, below.width - PANEL.x, below.height) } else { below };
            paint_brush(ctx, below, &rows, &view.brush, owner.as_deref(), layers.as_deref(), hits);
        }
        if let Some(trial) = &view.trial {
            clips::paint(ctx, below, trial, hits);
        }
        if view.sliders && panel(below).x > area.x {
            let panel = panel(below);
            let sliders = std::array::from_fn(|which| (view.detail.0[which], view.detail.says(which)));
            paint_panel(ctx, panel, hits);
            paint_sliders(ctx, panel, &sliders, hits, Chip::Slide);
        }
        if let Some(hint) = view.breaking.as_ref().and_then(breaking::Breaking::region_hint).or_else(|| view.ruin_hint()) {
            horizon_ui::look::tool_rows::viewport_hint(ctx, area, hint);
        }
        view.panels.clear();
        view.panels.extend(hits[first..].iter().filter(|region| region.hit == Hit::View3D(Chip::Panel)).map(|region| region.area));
    }

    /// Each window uses the capabilities of the device it actually draws on.
    pub(crate) fn graphics_support(&self, support: Option<&GraphicsSupport3D>) {
        if let Some(support) = support
            && let Some(view) = self.view3d.borrow_mut().as_mut()
            && let window = view.renderer_settings()
            && window.support() != support
        {
            window.set_support(support.clone());
        }
    }

    pub(super) fn graphics_event(&mut self, ctx: &mut EventCtx, event: &Event) -> bool {
        let Some(view) = self.view3d.get_mut() else { return false };
        let Some(window) = view.graphics.as_mut().filter(|w| w.is_open()) else { return false };
        let area = self.view_area.get();
        if let InputEvent::Pointer(p) = &event.event {
            if p.phase == Phase::Down {
                if !area.contains(p.position) { return false; }
                ctx.focus();
                ctx.capture();
            } else if matches!(p.phase, Phase::Up | Phase::Cancel) {
                ctx.release();
            }
        }
        window.event(area, event);
        if !window.is_open() { ctx.release(); }
        let profile = window.preview();
        let quality = profile.selected;
        let by_hand = profile.current().graphics;
        if view.stage.quality != quality || view.stage.by_hand != by_hand {
            if view.stage.quality != quality || view.stage.by_hand.detail != by_hand.detail {
                view.own_detail = false;
            }
            (view.stage.quality, view.stage.by_hand) = (quality, by_hand);
            view.stage.extractor.cut();
        }
        ctx.request_smooth();
        ctx.redraw();
        ctx.consume();
        true
    }

    /// Whether the rendering statistics are open.
    pub(crate) fn shows_counts_3d(&self) -> bool {
        self.is_3d() && self.view3d.borrow().as_ref().is_some_and(|view| view.counts)
    }

    /// A button over the picture was clicked.
    pub(super) fn press_3d(&mut self, chip: Chip) {
        match chip {
            Chip::Views => return self.turn_menu(Popup::Views),
            Chip::Qualities => return self.turn_menu(Popup::Qualities),
            Chip::Lights => return self.turn_menu(Popup::Lights),
            Chip::Cameras => return self.turn_menu(Popup::Cameras),
            Chip::MoreTools => return self.turn_menu(Popup::MoreTools),
            Chip::Growth if !self.running => {
                self.end_ruin(true);
                return self.open_growth();
            }
            Chip::EditLayer(press) if !self.running => return self.edit_terrain_layers(press),
            Chip::HeightImport(press) if !self.running => return self.edit_height_map(press),
            Chip::MoreLooks => return self.turn_menu(Popup::MoreLooks),
            Chip::ManageViews(menu) if !self.running => {
                self.popup = Some(Popup::ManageViews(menu));
                return;
            }
            Chip::RenameView(slot) => {
                self.popup = None;
                return self.begin_rename_view(slot);
            }
            Chip::DeleteView(slot) => {
                self.popup = None;
                return self.delete_view(slot);
            }
            Chip::SaveLandscapeOwner => {
                let owner = self.document.as_ref().zip(self.view3d.get_mut().as_ref())
                    .and_then(|(document, view)| view.landscape_owner(document));
                if let Some(owner) = owner { self.save_landscape_owner(&owner); }
                return;
            }
            // An entry of an open menu closes it, and for the others there is none.
            _ => self.popup = None,
        }
        let selected = self.selected();
        let Some(view) = self.view3d.get_mut() else { return };
        match chip {
            Chip::Views | Chip::Qualities | Chip::Lights | Chip::Cameras | Chip::MoreTools | Chip::MoreLooks | Chip::Growth | Chip::ManageViews(_) | Chip::RenameView(_) | Chip::DeleteView(_) => {}
            Chip::Ruler => {
                view.ruler.active = !view.ruler.active;
                view.ruler.clear();
                if view.ruler.active {
                    view.keep_scene_tool(SceneTool::Ruler);
                }
            }
            Chip::Navigation if !self.running => view.navigation.toggle(),
            Chip::NavigationPath if !self.running && view.navigation.shows => {
                view.navigation.tests_path = !view.navigation.tests_path;
                view.navigation.clear_path();
                if view.navigation.tests_path {
                    view.keep_scene_tool(SceneTool::Route);
                }
            }
            Chip::Navigation | Chip::NavigationPath => {}
            Chip::SavedView(slot) if !self.running => view.recall_saved_view(slot),
            Chip::SaveView(slot) if !self.running => {
                let name = selected.and_then(|index| self.document.as_ref()?.entities.get(index)).map(|entity| entity.name.as_str());
                if let Err(why) = view.save_view(slot, name) {
                    self.result(Err(why));
                }
            }
            Chip::SavedView(_) | Chip::SaveView(_) => {}
            Chip::Light(light) => view.scene.set_light(light),
            Chip::ContactShadows | Chip::RayShadows | Chip::RayReflections | Chip::RtxGi | Chip::SceneEffects => {
                use horizon::components3d::Switch3D::{Auto, Off, On};
                let switch = |enabled| if enabled { Off } else { On };
                let settings = &mut view.stage.by_hand;
                match chip {
                    Chip::ContactShadows => settings.contact_shadows = switch(view.lighting[0]),
                    Chip::RayShadows => settings.ray_shadows = switch(view.lighting[1]),
                    Chip::RtxGi => settings.rtxgi = switch(view.lighting[2]),
                    Chip::RayReflections => settings.ray_reflections = switch(view.lighting[3]),
                    _ => (settings.contact_shadows, settings.ray_shadows, settings.rtxgi, settings.ray_reflections) = (Auto, Auto, Auto, Auto),
                }
                view.stage.extractor.cut();
            }
            Chip::View(shown) => view.stage.debug = shown,
            Chip::Freeze => view.stage.frozen = !view.stage.frozen,
            Chip::Culls(which) => view.stage.culls[which] = !view.stage.culls[which],
            Chip::GraphicsSettings => {
                view.renderer_settings();
                let window = view.graphics.as_mut().unwrap();
                window.sync_view(view.stage.quality, view.stage.by_hand);
                window.open();
            }
            Chip::Quality(quality) => {
                (view.stage.quality, view.own_detail) = (quality, false);
                if let Some(window) = &mut view.graphics {
                    window.choose(quality);
                    view.stage.by_hand = window.preview().current().graphics;
                }
            }
            Chip::Frame(is_all) => view.frame(selected.filter(|_| !is_all), self.view_area.get().size()),
            Chip::Look(axis, is_ahead) => view.stage.camera.look_from(axis, is_ahead),
            Chip::Flat => view.stage.camera.is_orthographic = !view.stage.camera.is_orthographic,
            Chip::Counts => {
                view.counts = !view.counts;
                view.stage.counts = view.counts;
            }
            Chip::Wind => view.stage.wind.on = !view.stage.wind.on,
            Chip::Detail => view.sliders = !view.sliders,
            Chip::AsTheScene => {
                (view.stage.quality, view.own_detail) = (Quality3D::Auto, false);
                if let Some(window) = &mut view.graphics {
                    window.choose(Quality3D::Auto);
                    view.stage.by_hand = window.preview().current().graphics;
                }
            }
            Chip::Grid => {
                view.grid = match view.grid {
                    Some(1.0) => Some(0.5),
                    Some(0.5) => Some(0.25),
                    Some(_) => None,
                    None => Some(1.0),
                }
            }
            Chip::Axes => view.own_axes = !view.own_axes,
            Chip::Paints(paints) => {
                view.brush.choose(paints);
                let lacks_map = view.brush.lacks_map(paints);
                if let Paints::Biome(which) = paints {
                    self.prepare_biome(which, true);
                }
                if lacks_map {
                    self.ask_for_map(MapAsked::Take);
                }
            }
            Chip::Mode(mode) => view.brush.turn_to(mode),
            Chip::Kinds(page) => view.brush.show_kinds(page),
            Chip::WholeLand => self.work_everywhere(),
            Chip::CancelErosion => self.cancel_erosion(),
            Chip::HeightMap(asked) => self.ask_for_map(asked),
            Chip::CopyModels => self.bring_models(),
            Chip::Slide(_) | Chip::Brush(_) | Chip::EditLayer(_) | Chip::LayerStrength(..) | Chip::HeightImport(_) | Chip::Panel | Chip::SaveLandscapeOwner => {}
            Chip::Tool(part) => self.press_tool(part),
            Chip::Clip(press) => {
                if let Some(trial) = &mut view.trial
                    && trial.press(press)
                {
                    view.trial = None;
                }
            }
        }
    }

    /// The models of the project in this folder, which all 3D viewports share. They are made when the first one asks, and
    /// those of another project go.
    pub(super) fn library_3d(&self, root: &Path) -> Rc<Library3D> {
        self.library3d.library(root)
    }

    /// Has the models of the project cooked that aren't yet, those of the open scene first. For a project with models, since one in 2D
    /// has none, and a block is cooked in a moment.
    pub(super) fn cook_ahead(&self) {
        let Some(root) = self.root.as_ref().filter(|_| self.is_trusted) else { return };
        let place = |path: &PathBuf| Some(path.strip_prefix(root).ok()?.to_str()?.replace('\\', "/"));
        let models: Vec<_> = self.files().iter().filter(|path| Category::path(path) == Some(Category::Models)).filter_map(place).collect();
        if models.is_empty() {
            return;
        }
        let open = self.document.as_ref().map(|document| &document.path);
        let first = open.into_iter().chain(&self.first_scene);
        let mut documents: Vec<String> = Vec::new();
        for path in first.chain(&self.scenes).filter_map(place) {
            if !documents.contains(&path) {
                documents.push(path);
            }
        }
        self.library_3d(root).ahead.look(root, documents, models);
    }

    /// How many assets are still cooked ahead.
    pub(super) fn left_to_cook(&self) -> usize {
        self.library3d.there().map_or(0, |library| library.ahead.left())
    }

    /// Goes on with the models of the scene, tells their cards what is new about them, and returns why some can't be shown.
    /// Whichever editor is in front calls it in its tick.
    pub(super) fn tick_models(&mut self, ctx: &mut EventCtx) -> Vec<String> {
        let mut problems = Vec::new();
        let Some(library) = self.library3d.there() else { return problems };
        let mut news = Vec::new();
        let mut models = library.models.borrow_mut();
        if models.poll(&mut news) {
            ctx.redraw_after(LOADING);
        }
        for news in news {
            match news {
                News::Says(file, text) => self.children.dock.get_mut().say(file, &text),
                News::CannotShow(file, why) => self.children.dock.get_mut().cannot_show(file, &why),
                News::Picture(file, picture) => self.thumbs.give(file, picture),
                News::Problem(problem) => problems.push(problem),
            }
            ctx.redraw();
        }
        problems
    }

    /// Puts the open document's world into the frame, for the renderer. Does nothing for a 2D one. A scene that names no
    /// quality is drawn as the game draws it on this `card`.
    pub(crate) fn draw_3d(&self, card: Option<&Card>, frame: &mut Frame) {
        if self.editors.draw(card, frame) {
            return;
        }
        let Some(document) = self.document.as_ref().filter(|document| document.is_3d()) else { return };
        let area = self.view_area.get();
        if area.width < 1.0 || area.height < 1.0 {
            return;
        }
        let library = self.library_3d(self.project.as_deref().or(document.path.parent()).unwrap_or(Path::new(".")));
        let mut held = self.view3d.borrow_mut();
        let view = match &mut *held {
            Some(view) if Rc::ptr_eq(&view.library, &library) => view,
            other => other.insert(Box::new(Viewport3D::new(library, &document.path))),
        };
        view.turn_to(&document.path);
        if !document.format.prefab() {
            view.scene.wait_for_part();
        }
        // Another scene than the one that is played may have the same names in it.
        let plays = self.running && self.live.as_ref().is_some_and(|live| live.path == document.path);
        view.give_presets(&self.names.index.presets, |path| self.reference(path));
        view.give_looks(&self.names.index.looks);
        let painting = self.chosen_to_paint().is_some();
        let tried = self.preset_to_try().map(|(index, preset)| (index, &preset.values));
        view.draw(document, plays.then_some(&self.play.live), self.chosen(), painting, tried, area, card, frame);
    }

    /// Chooses what was clicked, and opens the menu for it after a right click.
    pub(super) fn found_3d(&mut self, ctx: &mut EventCtx, found: Option<usize>, also: bool) {
        ctx.redraw();
        let menu = self.view3d.get_mut().as_mut().and_then(|view| view.menu_at.take());
        if let Some(point) = menu {
            self.choose_for_menu(found);
            ctx.open_context_menu(point);
            return;
        }
        let placing_cut = self.view3d.get_mut().as_ref().and_then(|view| view.breaking.as_ref())
            .is_some_and(breaking::Breaking::places_region);
        match found {
            Some(id) if also => self.choose_also(id),
            // Empty space keeps the selection while extending it or placing a cut.
            None if also || placing_cut => {}
            found => self.select(found),
        }
        if let Some(id) = found {
            self.reveal(id);
        }
    }

    /// The names of the entities at the root of the scene that are chosen, or that something chosen is below.
    fn chosen_roots(&self) -> Vec<String> {
        let Some(document) = &self.document else { return vec![] };
        let name = |mut id: usize| {
            while let Some(parent) = document.entities[id].parent {
                id = parent;
            }
            document.entities[id].name.clone()
        };
        self.chosen().into_iter().filter(|id| *id < document.entities.len()).map(name).collect()
    }

    /// Loads another part of a large scene.
    pub(super) fn load_part(&mut self, wish: PartWish) {
        if let Some(view) = self.view3d.get_mut() {
            self.cells.load(wish, view.stage.camera.position.xz());
        }
    }

    /// Goes on with what is loaded of a large scene, with the map of it and with what the Inspector says of that.
    fn tick_cells(&mut self, ctx: &mut EventCtx) {
        let _slow = SlowRender::scope("the cells of a scene", "follow");
        let is_scene = self.document.as_ref().is_some_and(|document| !document.format.prefab());
        let path = self.document.as_ref().map(|document| document.path.clone()).unwrap_or_default();
        // Until the next frame the view has the document before this one.
        let shows_it = self.view3d.get_mut().as_ref().is_some_and(|view| view.path == path);
        let spec = self.view3d.get_mut().as_ref().filter(|_| is_scene && shows_it).and_then(|view| view.scene.spec.clone());
        let mut cells = std::mem::take(&mut self.cells);
        let (news, wait) = cells.tick(&path, spec.as_ref(), || {
            let scripts = self.files().iter().filter(|path| Category::path(path) == Some(Category::Scripts)).cloned().collect();
            (self.root.clone().unwrap_or_default(), scripts)
        });
        let chosen = self.chosen_roots();
        if let Some(view) = self.view3d.get_mut() {
            let eye = view.stage.camera.position.xz();
            let heights = view.scene.world.resources.get::<TerrainHeights3D>();
            let grids = |scene: &_| heights.map(|heights| height_grids(scene, heights)).unwrap_or_default();
            let ground = (heights.map_or(0, TerrainHeights3D::version), !view.stage.extractor.waits_for_heights(), &grids as &dyn Fn(&_) -> _);
            cells.tend(news, eye, chosen, ground, view.library.cooks());
            let is_saved = shows_it && self.document.as_ref().is_some_and(|document| !document.dirty());
            cells.keep_for_game(is_saved, eye, view.library.cooks());
            // A scene that wasn't read yet waits for what is said here.
            if cells.is_other_part() && shows_it && (spec.is_some() || !is_scene) {
                let map = cells.show(&mut view.scene);
                self.children.dock.get().tell_cells(map);
                ctx.redraw();
            } else if !shows_it {
                self.children.dock.get().tell_cells(None);
            }
            let ahead = view.stage.camera.ahead().xz();
            if self.children.dock.get().tell_eye(eye, ahead) {
                ctx.redraw();
            }
        }
        self.cells = cells;
        if news {
            self.inspector.cells = self.cells.planned().cloned();
            self.inspector.invalidate();
            ctx.redraw();
        }
        if let Some(wait) = wait {
            ctx.redraw_after(wait.as_secs_f32());
        }
    }

    pub(super) fn tick_3d(&mut self, ctx: &mut EventCtx, dt: f32) {
        self.tick_marks(ctx);
        self.tick_cells(ctx);
        self.tick_erosion(ctx);
        self.tick_height_maps(ctx);
        let selected = self.selected();
        let Some(view) = self.view3d.get_mut() else { return };
        let mut problems = std::mem::take(&mut view.scene.problems);
        problems.extend(self.tick_models(ctx));
        let Some(view) = self.view3d.get_mut() else { return };
        let taken = view.trial.as_mut().and_then(clips::Trial::poll);
        if view.trial.as_ref().is_some_and(clips::Trial::is_busy) {
            ctx.redraw_after(LOADING);
        }
        if let Some(taken) = taken {
            let trial = view.trial.take();
            view.library.models.borrow_mut().changed(&taken.files);
            self.took_clip(trial, &taken);
            ctx.redraw();
            return;
        }
        if view.stage.step(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        if view.read_ruler() {
            ctx.redraw();
        }
        if !self.running
            && let Some(document) = &self.document
            && let Some(changed) = view.follow_navigation(document, selected)
        {
            if changed { ctx.redraw(); } else { ctx.redraw_after(LOADING); }
        }
        if self.finish_shape_change() {
            ctx.redraw();
        }
        if self.follow_shape() {
            ctx.redraw();
        }
        if self.view3d.get_mut().as_ref().is_some_and(|view| view.shape_busy()) || self.growth_preset_saving() {
            ctx.redraw_after(LOADING);
        }
        self.follow_plan();
        self.follow_way();
        self.tick_building_assets(ctx);
        match self.follow_break(dt) {
            Some(0.0) => {
                ctx.redraw();
                ctx.request_smooth();
            }
            Some(again) => ctx.redraw_after(again),
            None => {}
        }
        match self.follow_ruin() {
            Some(0.0) => {
                ctx.redraw();
                ctx.request_smooth();
            }
            Some(again) => ctx.redraw_after(again),
            None => {}
        }
        if self.follow_fall(dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        if self.tend_scatter() {
            ctx.redraw_after(LOADING);
        }
        if self.sculpt(self.view_area.get(), dt) {
            ctx.redraw();
            ctx.request_smooth();
        }
        let Some(view) = self.view3d.get_mut() else { return };
        let mut saved = Vec::new();
        saved.extend(view.view_save_problem.take().map(|why| (why, true)));
        while let Some(result) = view.view_saves.poll() {
            saved.push(match result {
                Ok((views, notice)) => {
                    view.saved_views = views;
                    (notice, false)
                }
                Err(why) => (why, true),
            });
        }
        for (notice, failed) in saved {
            self.push_console(notice, failed);
            ctx.redraw();
        }
        let Some(view) = self.view3d.get_mut() else { return };
        let (picked, also) = (view.picked(), view.picks_also);
        if view.pick.is_some() {
            // The answer comes a few frames after the question.
            ctx.redraw();
        }
        if let Some(found) = picked {
            self.found_3d(ctx, found, also);
        }
        let area = self.view_area.get();
        if self.view3d.get_mut().as_mut().is_some_and(|view| view.follow(area)) {
            ctx.redraw();
        }
        let covered = self.view3d.get_mut().as_mut().and_then(|view| {
            let dropped = view.dropped.as_ref().filter(|dropped| Self::is_surface(&dropped.path))?;
            let below = view.below(dropped)?;
            Some((view.dropped.take()?.path, below))
        });
        if let Some((path, below)) = covered {
            self.cover(&path, &below);
            ctx.redraw();
        }
        let landed = self.view3d.get_mut().as_mut().and_then(|view| {
            let dropped = view.dropped.as_ref().filter(|dropped| !Self::is_surface(&dropped.path))?;
            let (at, turn) = view.answer(dropped)?;
            Some((view.dropped.take()?.path, at, turn))
        });
        if let Some((path, at, turn)) = landed {
            let before = self.selected();
            self.spawn_3d(&path, None, Some(at));
            if let Some(index) = self.selected().filter(|index| before != Some(*index))
                && let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut())
            {
                view.landing = Some(Landing::of(document, index, turn));
            }
            ctx.redraw();
        } else if self.view3d.get_mut().as_ref().is_some_and(|view| view.dropped.is_some()) {
            ctx.redraw();
        }
        if let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut())
            && let Some((index, place)) = view.landed(document)
        {
            // It belongs to the drop, so one undo takes back both.
            let result = document.set_place(index, place, false);
            self.result(result);
            ctx.redraw();
        }
        problems.extend(self.view3d.get_mut().as_mut().and_then(|view| view.odd.take()));
        if let Some(view) = self.view3d.get_mut() {
            let now = view.stage.extractor.hair_faults(&view.scene.world);
            if now != view.hair_faults {
                problems.extend(now.iter().filter(|fault| !view.hair_faults.contains(fault)).map(|fault| fault.message.clone()));
                view.hair_faults = now;
            }
        }
        if let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut())
            && let Some((index, clip)) = view.idle.take()
        {
            // A figure that stands with its arms out looks broken, so it breathes from the start.
            let clip = document::quoted(&clip);
            let result = document.bring_component(index, "Animator3D", &[("clip", &clip)], false);
            self.result(result);
            ctx.redraw();
        }
        if self.view3d.get_mut().as_ref().is_some_and(|view| view.landing.is_some()) {
            ctx.redraw_after(LOADING);
        }
        for problem in problems {
            self.push_console(problem, true);
            ctx.redraw();
        }
    }

    /// What of the open 3D document can't be read, for the list of problems and the count in the status bar.
    pub(crate) fn unreadable_places(&self) -> Vec<crate::bridge::DiagnosticItem> {
        let text = self.document.as_ref().map_or("", |document| document.source.as_str());
        self.view3d.borrow().as_ref().map_or_else(Vec::new, |view| {
            let hair = view.hair_faults.iter().map(|fault| hair_problem(&view.path, text, fault));
            view.scene.faults(&view.path).into_iter().chain(hair).collect()
        })
    }

    /// A 3D game without a camera shows nothing and one without a light is black, which looks like a fault.
    pub(crate) fn warn_before_play(&mut self) {
        let Some(document) = self.document.as_ref().filter(|document| document.is_3d()) else { return };
        let on = |field: Option<&str>| field != Some("false");
        let active = document.entities.iter().any(|node| {
            node.component("Camera3D").is_some_and(|camera| {
                on(document::field_value(&camera.fields, &document.source, &["active"]))
            })
        });
        // A prefab in the scene may bring one along.
        if !active && !document.entities.iter().any(|node| node.base.is_some()) {
            self.push_console("No Camera3D in this scene, the game renders nothing".into(), true);
        }
        // Of a scene that can't be read, or not all of it, nobody knows.
        let knows = |scene: &DocumentWorld3D| scene.unreadable.is_none() && scene.without.is_empty();
        if self.view3d.get_mut().as_ref().is_some_and(|view| knows(&view.scene) && !view.scene.has_light()) {
            let why = "No light in this scene, the game renders black. The viewport uses its own lighting. Add a light.";
            self.push_console(why.into(), true);
        }
    }

    /// Whether the window of Hex is the one that has the keyboard. `true` when that is news.
    pub(crate) fn window_in_front(&mut self, yes: bool) -> bool {
        let view = self.view3d.get_mut().as_mut();
        let news = view.is_some_and(|view| std::mem::replace(&mut view.stage.wind.in_front, yes) != yes);
        let news = self.editors.window_in_front(yes) || news;
        self.is_behind |= news;
        news
    }

    /// Shows the clips of a file on a figure of the scene.
    pub(super) fn try_clips(&mut self, file: PathBuf) {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else {
            return self.push_console(format!("{name} contains animation clips. Open a 3D scene with a character and drop the file on it."), true);
        };
        match view.whom_to_try(&chosen, document.entities.len()).filter(|_| document.is_3d()) {
            Some((index, model)) => {
                let entity = document.entities[index].name.clone();
                view.trial = Some(clips::Trial::new(&view.library.root, file, model, index, entity));
            }
            None => self.push_console(format!("{name} contains animation clips. Select the target character, then drop the file again."), true),
        }
    }

    /// The clip belongs to the model now. A figure that had none before plays it.
    fn took_clip(&mut self, trial: Option<clips::Trial>, taken: &clips::Taken) {
        let Some(trial) = trial else { return };
        if taken.is_gone {
            return self.push_console(format!("Removed clip {1} from {0}", trial.model, taken.name), false);
        }
        self.push_console(format!("Clip {1} added to {0}", trial.model, taken.name), false);
        let Some(document) = &mut self.document else { return };
        let is_it = |node: &document::Entity| node.name == trial.entity && node.component("Mesh3D").is_some();
        if document.entities.get(trial.index).is_some_and(|node| is_it(node) && node.component("Animator3D").is_none()) {
            let clip = document::quoted(&taken.name);
            let result = document.bring_component(trial.index, "Animator3D", &[("clip", &clip)], true);
            self.result(result);
        }
    }

    /// These files of the project are others now, or any of them if there are none.
    pub(super) fn models_changed(&mut self, files: &[PathBuf]) {
        // A new list of files has looked at all of them already.
        if !files.is_empty() {
            self.dock_mut().look_for_clips();
        }
        self.dock_mut().models_changed(files);
        let names = files.iter().map(|file| self.reference(file)).collect::<Vec<_>>();
        if let Some(view) = self.view3d.get_mut() {
            view.art_catalogue.invalidate(&names, |asset, file| asset.sources.contains(file));
        }
        if let Some(library) = self.library3d.there() {
            library.models.borrow_mut().changed(files);
        }
        if let Some(view) = self.view3d.get_mut() {
            view.navigation.models_changed();
        }
    }

    /// Prefabs, areas or the names of the project's layers are others now, and the scenes are read again with them.
    pub(super) fn scene_files_changed_3d(&mut self, prefabs: &[PathBuf], layers: bool) {
        if prefabs.is_empty() && !layers {
            return;
        }
        let names = prefabs.iter().map(|file| self.reference(file)).collect::<Vec<_>>();
        if let Some(view) = self.view3d.get_mut() {
            if !names.is_empty() {
                view.kit_catalogue.invalidate(&names, |_, _| false);
                view.art_catalogue.invalidate(&names, |asset, file| asset.sources.contains(file));
            }
            for scene in view.kept.values_mut().map(|kept| &mut kept.scene).chain([&mut view.scene]) {
                scene.files_changed(prefabs, layers);
            }
            view.navigation.invalidate();
        }
    }

    /// The boxes of the chosen entities that are cut out of a block.
    fn chosen_cuts(&self, view: &Viewport3D) -> Vec<(glam::Affine3A, Vec3)> {
        let Some(document) = &self.document else { return Vec::new() };
        let cut = |index: &usize| {
            let Some(node) = document.entities.get(*index) else { return false };
            let Some(block) = node.component(BLOCK) else { return node.component(WATER).is_some() };
            document::field_value(&block.fields, &document.source, &["csg"]).is_some_and(|csg| csg.trim() == "subtract")
        };
        let holes = self.chosen().into_iter().filter_map(|index| {
            let id = view.scene.id_of(index)?;
            let size = view.scene.world.get::<TerrainHole3D>(id)?.size.abs();
            Some((view.scene.world.world_matrix(id)?.into(), Vec3::new(size.x, HOLE_HIGH, size.y) * 0.5))
        });
        self.chosen().into_iter().filter(cut).filter_map(|index| view.stand(document, index).block).chain(holes).collect()
    }

    /// What the model of an entity is made of, as the fields of a component. An entity that has a material for one slot gets the next.
    /// `None` without a model that is ready, and an error where each slot has one: the last one for a slot counts, so another would hide it.
    pub(super) fn material_of(&self, id: usize) -> Result<Option<Vec<(String, String)>>, String> {
        let Some(material) = self.next_material(id) else { return Ok(None) };
        let material = material.ok_or("Each material of this model already has a Material3D")?;
        Ok(Some(super::schema3d::changed("Material3D", material)))
    }

    /// See [`Models::material`](super::models::Models::material).
    fn next_material(&self, id: usize) -> Option<Option<horizon::components3d::Material3D>> {
        let document = self.document.as_ref()?;
        let node = document.entities.get(id)?;
        let mesh = node.component("Mesh3D")?;
        let own = node.components.iter().filter(|component| component.kind == "Material3D");
        let slots = own.map(|own| document::field_value(&own.fields, &document.source, &["slot"]).map(document::unquote));
        let taken: Vec<_> = slots.map(Option::unwrap_or_default).collect();
        let asset = document::unquote(document::field_value(&mesh.fields, &document.source, &["asset"])?);
        self.library3d.there()?.models.borrow().material(&asset, &taken)
    }

    /// Whether a handle is held, or a brush is painting.
    pub(super) fn drags_3d(&self) -> bool {
        self.view3d.borrow().as_ref().is_some_and(|view| view.drags() || view.brush.is_painting() || matches!(view.hold, Some((Hold::Growth, _))))
    }

    /// What the menu for new entities offers in a 3D document: blocks, and starting points made of them.
    pub(super) fn block_menu(&self) -> Vec<(String, Hit)> {
        if !self.is_3d() {
            return Vec::new();
        }
        let makes = |what: &str, name: &str| (name.to_owned(), Hit::Create(Some(format!("{what}: {name}"))));
        let shapes = blockout::SHAPES.iter().map(|(name, ..)| makes("Block", name));
        let seeds = blockout::SEEDS.iter().map(|seed| makes("Blockout", seed.name));
        let effects = particles3d::EFFECTS.iter().map(|effect| makes("Particles", effect.name));
        let waters = particles3d::WATERS.iter().map(|(name, _)| makes("Water", name));
        let weathers = environment3d::WEATHERS.iter().map(|(name, _)| makes(environment3d::WEATHER_MENU, name));
        let lands = sculpt3d::LANDS.iter().map(|(name, _)| makes("Terrain", name));
        let volumes = environment3d::VOLUMES.iter().map(|ready| makes(environment3d::VOLUME_MENU, ready.name));
        let fogs = environment3d::FOGS.iter().map(|(name, ..)| makes(environment3d::FOG_MENU, name));
        let characters = if self.woman_is_installed_for_menu() {
            std::iter::once(super::heading("Player Templates")).chain(Self::character_choices()).collect()
        } else {
            vec![(PLAYER.to_owned(), Hit::Create(Some(PLAYER.to_owned())))]
        };
        let blocks = characters.into_iter().chain([super::heading("Terrain")]).chain(lands);
        let blocks = blocks.chain([super::heading("Block")]).chain(shapes);
        let blocks = blocks.chain([super::heading("Block Presets")]).chain(seeds);
        let effects = blocks.chain([super::heading("Fire and Smoke")]).chain(effects);
        let everywhere = effects.chain([super::heading("Weather and Water")]).chain(weathers).chain(waters);
        let tubes = super::ways::TubePreset::ALL.into_iter().map(|preset| makes("Tube", preset.name()));
        let kit = ("Kit".to_owned(), Hit::Create(Some(KIT_ENTRY.to_owned())));
        everywhere.chain([super::heading("Local Fog and Color")]).chain(fogs).chain(volumes)
            .chain([super::heading("Path Tubes")]).chain(tubes)
            .chain([super::heading("Buildings"), makes("Building", "Floor Plan"), kit]).collect()
    }

    /// Makes what an entry of [`block_menu`](Self::block_menu) stands for. `false` when it is none.
    pub(super) fn create_blocks(&mut self, entry: &str) -> bool {
        if entry == KIT_ENTRY { self.begin_kit(); return true; }
        let Some((what, name)) = entry.split_once(": ") else { return false };
        if what == "Building" && name == "Floor Plan" {
            let at = self.new_spot(false).at;
            let Some(document) = &mut self.document else { return true };
            let parent = document.root_of_prefab();
            let name = document.free_name(parent, "House");
            let outline = super::floor_plan::outline_fields(&super::floor_plan::rectangle());
            let result = document.create_with(&name, at, None, &[("Path3D", outline), (super::floor_plan::PLAN, vec![])]);
            if result.is_ok() {
                let added = document.entities.iter().position(|entity| entity.parent == parent && entity.name == name);
                self.select(added);
                self.follow_plan();
            }
            self.result(result);
            return true;
        }
        if what == "Tube" {
            let Some(preset) = super::ways::TubePreset::ALL.into_iter().find(|preset| preset.name() == name) else { return false };
            self.create_tube(preset);
            return true;
        }
        let spot = self.new_spot(what == "Block");
        let place = spot.at;
        if what == environment3d::VOLUME_MENU {
            return self.add_volume(name, place);
        }
        let root = self.project.clone().or(self.root.clone()).unwrap_or_default();
        let Some(document) = &mut self.document else { return false };
        let made = document.entities.len();
        // Why a new terrain has no textures.
        let mut plain = None;
        // In a prefab it is below the root.
        let top = document.place_for(None);
        let result = if what == "Block" {
            let Some((name, shape, size, more, tilt)) = blockout::SHAPES.iter().find(|(known, ..)| *known == name) else {
                return false;
            };
            let [x, y, z] = size;
            let middle = blockout::middle(shape);
            let stands = if *tilt == 0.0 { [*x, *y, *z] } else { [*x, *z, *y] };
            let half = Vec3::from(stands) * 0.5;
            let on_the_ground = place + Vec3::new(0.0, 1.0 - middle.y, -middle.z) * half;
            let fields = format!("shape: {shape}\nsize: ({x}, {y}, {z})\n{more}");
            if more.contains("csg: subtract") {
                return self.create_cut(name, &fields, Vec3::from(*size), on_the_ground);
            }
            let centre = on_the_ground + middle * half;
            let aside = |view: &mut Box<Viewport3D>| {
                let row = view.row(document);
                view.aside(spot, (centre - half, centre + half), &row)
            };
            let at = on_the_ground + self.view3d.get_mut().as_mut().map_or(Vec3::ZERO, aside);
            match *tilt {
                0.0 => document.create_3d(None, name, Some((BLOCK, &fields)), at, None),
                tilt => document.create_turned(name, (BLOCK, &fields), at, Vec3::X * tilt),
            }
        } else if what == "Particles" {
            let Some(effect) = particles3d::EFFECTS.iter().find(|effect| effect.name == name) else { return false };
            let at = place + Vec3::Y * effect.above;
            match effect.alone() {
                Some(emitter) => document.create_3d(None, name, Some(emitter), at, None),
                None => document.create_group(name, at, effect.children()),
            }
        } else if what == environment3d::FOG_MENU {
            let Some((_, fields, above)) = environment3d::FOGS.iter().find(|(known, ..)| *known == name) else { return false };
            document.create_3d(None, name, Some((environment3d::FOG, fields)), place + Vec3::Y * *above, None)
        } else if what == "Water" {
            let Some((_, parts)) = particles3d::WATERS.iter().find(|(known, _)| *known == name) else { return false };
            document.create_group(name, place + Vec3::Y * ABOVE_GROUND, particles3d::components(parts))
        } else if what == "Terrain" {
            let Some((_, side)) = sculpt3d::LANDS.iter().find(|(known, _)| *known == name) else { return false };
            let name = document.free_name(top, "Terrain");
            // A scene without a project has no folder to copy them to.
            let has_textures = !root.as_os_str().is_empty()
                && grounds3d::bring(&grounds3d::folder(), &root).map_err(|why| plain = Some(why)).is_ok();
            let parts = sculpt3d::components(document, &root, &name, *side, has_textures);
            // The brush is what one wants next.
            self.viewport.tool = super::Tool::Rect;
            document.create_group(&name, Vec3::ZERO, parts)
        } else if what == environment3d::WEATHER_MENU {
            // A scene has one environment, so the one that is there gets this weather.
            let there = environment3d::entity(document);
            let Some(result) = environment3d::add_weather(document, name) else { return false };
            self.environment.is_in_front = true;
            if there.is_some() {
                self.result(result);
                self.select(there);
                return true;
            }
            result
        } else {
            let Some(seed) = blockout::SEEDS.iter().find(|seed| seed.name == name) else { return false };
            // On the grid its floor is even with it. On anything else the two would lie in each other.
            let floor = if spot.on == ground::On::Grid { 0.0 } else { blockout::FLOOR };
            document.create_group(name, place + Vec3::Y * floor, seed.children())
        };
        let added = (document.entities.len() > made)
            .then(|| document.entities.iter().rposition(|node| node.parent == top))
            .flatten();
        let name = added.map(|index| document.entities[index].name.clone());
        if let (Some(name), "Block", Some(view)) = (name, what, self.view3d.get_mut()) {
            view.go_on_with_row(&name);
        }
        self.result(result);
        if let Some(why) = plain {
            self.push_console(why, true);
        }
        if let Some(index) = added {
            self.lay_path(index, spot);
            self.select(added);
        }
        true
    }

    fn create_tube(&mut self, preset: super::ways::TubePreset) {
        let selected = self.selected();
        let at = self.new_spot(false).at;
        let Some(document) = &mut self.document else { return };
        let fields = preset.fields();
        let before = document.source.clone();
        let mut added = None;
        let result = if let Some(index) = selected.filter(|index| document.entities[*index].component(path3d::PATH).is_some()) {
            let fields: Vec<_> = fields.iter().map(|(field, value)| (*field, value.as_str())).collect();
            (|| {
                if matches!(preset, super::ways::TubePreset::Pipe) {
                    let path = document.entities[index].components.iter().position(|component| component.kind == path3d::PATH).unwrap();
                    document.preview_field(index, Some(path), "corners", "sharp".into())?;
                }
                document.bring_component(index, super::ways::TUBE, &fields, false)
            })()
        } else {
            let path = matches!(preset, super::ways::TubePreset::Pipe).then(|| "corners: sharp".to_owned()).into_iter().collect();
            let fields = fields.into_iter().map(|(field, value)| format!("{field}: {value}")).collect();
            let under = document.place_for(None);
            let name = document.free_name(under, preset.name());
            let result = document.preview_with(&name, at, None, &[(path3d::PATH, path), (super::ways::TUBE, fields)]);
            if result.is_ok() {
                added = document.entities.iter().position(|node| node.parent == under && node.name == name);
            }
            result
        };
        if result.is_ok() {
            document.finish_edit(before);
        } else {
            document.cancel_edit(before);
        }
        self.result(result);
        if added.is_some() {
            self.select(added);
        }
    }

    /// A cut works on the block that is its parent, so it goes into the chosen one, through its wall and down to its
    /// floor like a door.
    fn create_cut(&mut self, name: &str, fields: &str, size: Vec3, alone: Vec3) -> bool {
        let Some(document) = &mut self.document else { return false };
        let value = |index: usize, key: &str| {
            let block = document.entities[index].component(BLOCK)?;
            document::field_value(&block.fields, &document.source, &[key]).map(str::trim)
        };
        let whole = |index: &usize| {
            document.entities[*index].component(BLOCK).is_some() && !matches!(value(*index, "csg"), Some("subtract"))
        };
        // What stands in the chosen block, another cut above all, is there to be cut around.
        let mut block = self.selected.filter(|index| *index < document.entities.len());
        while let Some(index) = block.filter(|index| !whole(index)) {
            block = document.entities[index].parent;
        }
        let (at, hint) = match block {
            Some(index) => {
                let shape = value(index, "shape").unwrap_or("box");
                let half = value(index, "size").and_then(document::vector3).unwrap_or(Vec3::ONE) * 0.5;
                let wall = match shape {
                    "hollow_room" => Vec3::Z * half.z,
                    "corridor" => Vec3::X * half.x,
                    _ => Vec3::ZERO,
                };
                let floor = Vec3::Y * (size.y * 0.5 - half.y);
                (blockout::middle(shape) * half + wall + floor, false)
            }
            None => (alone, true),
        };
        let under = document.place_for(block);
        let name = document.free_name(under, name);
        let result = document.create_3d(block, &name, Some((BLOCK, fields)), at, None);
        let added = document.entities.iter().rposition(|node| node.parent == under && node.name == name);
        self.result(result);
        if hint {
            let text = "A subtractive block cuts its shape out of its parent. Drag it onto a block in the scene tree.";
            self.push_console(text.into(), false);
        }
        if added.is_some() {
            self.select(added);
        }
        true
    }

    pub(super) fn character_choices() -> [(String, Hit); 2] {
        let entry = |label: &str, id: &str| (label.to_owned(), Hit::Create(Some(id.to_owned())));
        let woman = super::character::woman::ENTRY;
        [entry("Player", PLAYER), entry(woman, woman)]
    }

    /// Adds the player, or asks which character it is to be if the module has another one.
    pub(crate) fn choose_character(&mut self) {
        self.leave_edit();
        self.woman_installed_for_menu.set(None);
        if !self.woman_is_installed_for_menu() {
            return self.add_character();
        }
        self.popup = Some(super::Popup::Characters);
        self.menu_at.set(Some(0));
        self.is_behind = true;
    }

    pub(crate) fn take_character_install_request(&mut self) -> bool {
        std::mem::take(&mut self.install_characters)
    }

    fn woman_is_installed(&self) -> bool {
        self.woman_module.as_deref().is_some_and(super::character::woman::installed)
    }

    pub(super) fn woman_is_installed_for_menu(&self) -> bool {
        self.woman_installed_for_menu.get().unwrap_or_else(|| {
            let installed = self.woman_is_installed();
            self.woman_installed_for_menu.set(Some(installed));
            installed
        })
    }

    pub(super) fn create_character(&mut self, entry: &str) -> bool {
        match entry {
            PLAYER => self.add_character(),
            super::character::woman::ENTRY => self.add_woman(),
            _ => return false,
        }
        true
    }

    pub(super) fn add_character(&mut self) {
        self.add_character_from(None);
    }

    fn add_woman(&mut self) {
        let module = self.woman_module.clone().filter(|folder| super::character::woman::installed(folder));
        if let Some(module) = module {
            self.add_character_from(Some(&module));
        } else {
            self.install_characters = true;
        }
    }

    /// Copies the chosen character and puts it in the open 3D scene, or in a new one.
    fn add_character_from(&mut self, woman: Option<&Path>) {
        self.is_behind = true;
        if self.running {
            self.push_console("Stop the preview before adding a player".into(), true);
            return;
        }
        let Some(root) = self.project.clone().or_else(|| self.root.clone()) else {
            self.push_console("Open a project first".into(), true);
            return;
        };
        let made = match woman {
            Some(module) => super::character::duplicate_woman(&root, module),
            None => super::character::duplicate(&root),
        };
        let made = match made {
            Ok(made) => made,
            Err(error) => return self.push_console(error, true),
        };
        let mut at = None;
        if !self.is_3d() {
            self.create_document(false, true);
            if !self.is_3d() {
                return;
            }
            self.create_blocks("Blockout: Courtyard");
            at = Some(Vec3::new(0.0, 0.05, 5.0));
        }
        self.refresh_files();
        // The player brings a camera, and the first active one of a scene counts.
        if let Some(document) = &mut self.document {
            for index in 0..document.entities.len() {
                let camera = document.entities[index].components.iter().position(|part| part.kind == "Camera3D");
                if let Some(camera) = camera {
                    let _ = document.write_field(index, Some(camera), "active", "false".into());
                }
            }
        }
        // The scene stays in front, since it is what has changed and is to be saved.
        let script = self.reference(&made.script);
        self.push_console(format!("Player script: {script}. Double-click it in Assets to open it."), false);
        let area = self.view_area.get();
        match at {
            None if self.view3d.get_mut().is_some() => self.drop_3d(made.prefab, area.center(), area, Modifiers::default()),
            _ => self.spawn_3d(&made.prefab, None, Some(at.unwrap_or(Vec3::Y * 0.05))),
        }
    }

    /// Something from the assets was let go over the picture. It lands on the surface there, on the grid. Shift
    /// aligns it to the surface, Ctrl leaves the grid.
    pub(super) fn drop_3d(&mut self, path: PathBuf, at: Vec2, area: Rect, held: Modifiers) {
        if self.dock().is_animation(&path) {
            return self.try_clips(path);
        }
        if let Some(view) = self.view3d.get_mut() {
            view.dropped = Some(view.ask_place(path, at, area, held));
        }
    }

    /// Shows where something from the assets would stand if it was let go there. Nothing once it is no longer held
    /// over the picture, or is nothing a scene can show.
    pub(super) fn carry_3d(&mut self, path: Option<&Path>, at: Vec2, area: Rect, held: Modifiers) {
        let shows = path.is_some_and(|path| {
            matches!(Category::path(path), Some(Category::Models | Category::Prefabs)) && !self.dock().is_animation(path)
        });
        let Some(view) = self.view3d.get_mut() else { return };
        if shows && area.contains(at) {
            view.carried.get_or_insert_default().next = Some((at, held));
        } else {
            view.carried = None;
        }
    }

    /// Adds what a file holds, as far as it is something for a 3D scene.
    pub(super) fn spawn_3d(&mut self, path: &Path, parent: Option<usize>, at: Option<Vec3>) {
        if self.dock().is_animation(path) {
            return self.try_clips(path.to_owned());
        }
        let relative = self.reference(path);
        match Category::path(path) {
            Some(Category::Prefabs) => self.create_3d(parent, None, Some(("prefab", &relative)), at),
            // While the brush is out over a field, a model is one more kind of plant for it.
            Some(Category::Models) if at.is_some() && self.field_to_paint().is_some() => {
                let field = self.field_to_paint().expect("just seen");
                self.add_plants(field, Some(&relative));
            }
            Some(Category::Models) => self.create_3d(parent, Some("Mesh3D"), Some(("asset", &relative)), at),
            // A picture or a sound is nothing by itself there.
            _ => self.push_console(format!("{relative} can't be placed in a 3D scene"), true),
        }
    }

    /// Takes hold of a handle of the selection, if one is under the pointer. With `copy` a copy goes with it and
    /// the entity stays.
    fn grab_3d(&mut self, point: Vec2, area: Rect, copy: bool) -> bool {
        if !copy && (self.grab_range(point, area) || self.grab_path(point, area)) {
            return true;
        }
        let Some(mut index) = self.selected() else { return false };
        let mut chosen = self.chosen();
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return false };
        let node = &document.entities[index];
        if node.locked(&document.source) {
            return false;
        }
        if view.shape_edit.is_some() || view.breaking.as_ref().is_some_and(breaking::Breaking::region_is_open) {
            return false;
        }
        let (stand, sight) = (view.stand(document, index), view.stage.sight(area));
        let grip = if view.by_corner {
            view.own_corner(&chosen, point, &sight).map(Grip::Corner)
        } else {
            gizmos3d::pick(self.viewport.tool, &sight, &stand, point)
        };
        let Some(grip) = grip else {
            return false;
        };
        let family = view.families(&chosen);
        let neighbours = view.neighbours(&family, copy, stand.at);
        let corners = match grip {
            Grip::Corner(_) => {
                let others = view.solids().into_iter().filter(|id| copy || !family.contains(id));
                others.flat_map(|id| view.corners(id)).collect()
            }
            _ => vec![],
        };
        let parent = node.parent.map_or(glam::Affine3A::IDENTITY, |parent| document.world3(parent));
        if parent.matrix3.determinant().abs() < 1e-9 {
            return false;
        }
        let place = node.place(&document.source);
        let before = document.source.clone();
        if copy {
            // Only what is moved leaves something behind. The other handles let the view turn.
            if !matches!(grip, Grip::Move(_) | Grip::Plane(_) | Grip::Corner(_)) {
                return false;
            }
            // One of a group that is copied as a whole has no copy of its own that could be moved.
            let whole = document.copy_all(&chosen).and_then(|copies| {
                let last = copies.last().copied().ok_or("Nothing to copy")?;
                Ok((copies, last))
            });
            match whole {
                Ok((copies, last)) => (chosen, index) = (copies, last),
                Err(error) => {
                    document.cancel_edit(before);
                    self.push_console(error, true);
                    return true;
                }
            }
        }
        let node = &document.entities[index];
        view.dragged = Some(Dragged {
            index,
            along: Along::new(document, index, &chosen),
            block: [BLOCK, WATER].iter().find_map(|kind| node.components.iter().position(|component| component.kind == *kind)),
            pull: Pull {
                grip,
                stand,
                ray: view.stage.ray(point, area),
                view: view.stage.camera.rotation(),
                arrow: gizmos3d::arrow(&sight, stand.at),
                place,
                parent,
                size: stand.block.map_or(Vec3::ONE, |(_, half)| half * 2.0),
            },
            edit: DragEdit::new(document, before),
            says: String::new(),
            neighbours,
            corners,
            met: vec![],
            corner: None,
            copy,
            typed: String::new(),
            ahead: vec![],
            field: None,
        });
        if copy {
            self.choose(chosen);
        }
        true
    }

    fn pull_3d(&mut self, point: Vec2, area: Rect, free: bool, both: bool) {
        if self.pull_range(point, area, free) || self.bend_path(point, area, free, both) {
            return;
        }
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        if view.dragged.as_ref().is_some_and(|dragged| !dragged.edit.matches(document)) {
            view.forget_drag();
            return;
        }
        let sight = view.stage.sight(area);
        let ray = sight.ray(point);
        let grid = if free { view.grid.is_none().then_some(0.25) } else { view.grid };
        let Some(dragged) = &mut view.dragged else { return };
        let typed = dragged.typed.parse::<f32>().ok().and_then(|amount| dragged.pull.by(amount, both));
        let pulled = if !dragged.typed.is_empty() {
            // A minus alone is no number yet, and until then everything stays.
            typed
        } else if let Grip::Corner(from) = dragged.pull.grip {
            // On a corner under the pointer, or else over the picture as far away as it was.
            dragged.corner = corner_at(&sight, dragged.corners.iter().copied(), point, NEAR_CORNER).filter(|_| !free);
            let over = || plane_meets(ray, from, sight.camera().ahead());
            dragged.corner.or_else(over).map(|to| dragged.pull.carried(to - from))
        } else {
            let within = sight.per_pixel(dragged.pull.stand.at) * NEAR_SIDE;
            dragged.pull.to(ray, grid, (!free).then_some((&dragged.neighbours, within)), both)
        };
        let Some(pulled) = pulled else {
            if !dragged.typed.is_empty() {
                dragged.says.clone_from(&dragged.typed);
            }
            return;
        };
        let now = dragged.pull.parent * pulled.place.matrix();
        let mut places = vec![(dragged.index, pulled.place)];
        places.extend(dragged.along.places(dragged.pull.grip, now));
        places.sort_unstable_by_key(|(index, _)| *index);
        dragged.says = pulled.says;
        dragged.met = pulled.met;
        self.hover = Some(point);
        dragged.field = dragged.block.and_then(|component| {
            let (field, value) = match dragged.pull.grip {
                Grip::Face(..) => ("size", FieldValue::Size(pulled.size)),
                Grip::Hole(_) => ("opening", FieldValue::Opening(pulled.opening?)),
                _ => return None,
            };
            Some(FieldPreview { entity: dragged.index, component, field, value })
        });
        if self.running {
            let field = dragged.field.map(FieldPreview::authored);
            let result = dragged.edit.write_live(document, |doc| doc.set_places_and_field(&places, field, false));
            if result.is_err() {
                self.result(result);
                return;
            }
        }
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let pose = |place: Place3| Transform3D { position: place.position, rotation: place.turn(), scale: place.scale };
        view.scene.show_at(places.iter().map(|(index, place)| (*index, pose(*place))));
        dragged.ahead = places;
    }

    /// Puts everything that is chosen on what is below it, each one by itself. One step of undo.
    pub(super) fn set_down_3d(&mut self) {
        let chosen = self.chosen();
        let (Some(document), Some(view)) = (&mut self.document, self.view3d.get_mut()) else { return };
        if view.drags() {
            return;
        }
        if !view.scene.is_up_to_date(document) {
            view.scene.read(document);
        }
        let goes = selection::tops(document, &chosen);
        let result = view.set_down(document, &goes).and_then(|moved| {
            // Less than that is what the cooked mesh is off by.
            let moved = moved.into_iter().filter(|(_, by)| by.abs() > 3e-3);
            let places: Vec<_> = moved
                .filter_map(|(index, by)| shifted(document, index, Vec3::Y * by))
                .collect();
            if places.is_empty() { Ok(()) } else { document.set_places(&places, true) }
        });
        self.result(result);
    }

    /// The frame that was drawn is done, and what is in it is chosen too. One without a size is a click.
    fn choose_within(&mut self, to: Vec2, area: Rect) {
        let (Some(document), Some(view)) = (&self.document, self.view3d.get_mut()) else { return };
        let Some((Hold::Frame(from), _)) = view.hold else { return };
        if from.distance(to) < CLICK {
            view.picks_also = true;
            view.menu_at = None;
            view.pick = Some(view.stage.pick(from, area));
            return;
        }
        let frame = selection::frame(from - area.min(), to - area.min());
        let found = view.within(document, frame, area.size());
        let mut chosen = self.chosen();
        chosen.retain(|id| !found.contains(id));
        chosen.extend(found);
        self.choose(chosen);
    }

    /// Lets go of a handle. The whole drag is one step of undo, or nothing if it is not kept.
    pub(super) fn release_3d(&mut self, keep: bool) {
        self.end_region_size(keep);
        self.finish_layer_strength(keep);
        let Some(view) = self.view3d.get_mut() else { return };
        view.let_go();
        self.end_plan(keep);
        self.end_shape(keep);
        self.end_kit(keep);
        if self.end_growth(keep) || self.end_area(keep) || self.end_stroke(keep) || self.end_range(keep) || self.end_bend(keep) {
            return;
        }
        let Some(view) = self.view3d.get_mut() else { return };
        if let (Some(dragged), Some(document)) = (&view.dragged, &self.document)
            && !dragged.edit.matches(document)
        {
            return view.forget_drag();
        }
        if let (Some(dragged), Some(document)) = (view.dragged.take(), &mut self.document) {
            let has_preview = !dragged.ahead.is_empty();
            let written = dragged.edit.finish(document, keep, |doc| {
                let field = dragged.field.map(FieldPreview::authored);
                if has_preview { doc.set_places_and_field(&dragged.ahead, field, false) } else { Ok(()) }
            });
            if has_preview {
                view.scene.read_again();
            }
            if keep && written.is_ok() && dragged.copy && dragged.index < document.entities.len() {
                view.copied = Some(Vec3::from(document.world3(dragged.index).translation) - dragged.pull.stand.origin);
            }
            self.result(written);
        }
    }

    /// Adds an entity at a place, or on what is in the middle of the viewport, and picks it. Right on its parent only when
    /// that has no body it would be lost in.
    pub(super) fn create_3d(
        &mut self,
        parent: Option<usize>,
        kind: Option<&str>,
        reference: Option<(&str, &str)>,
        at: Option<Vec3>,
    ) {
        let spot = self.new_spot(false);
        let above = match kind {
            Some("OmniLight3D" | "SpotLight3D") => LAMP,
            Some(kind) if kind == WATER || kind == path3d::PATH || !path3d::beside(kind).is_empty() => ABOVE_GROUND,
            // Its origin is in the middle of the metre that it is large.
            Some(BLOCK) => 0.5,
            _ => 0.0,
        };
        let free = spot.at + Vec3::Y * above;
        let fields = kind.filter(|_| reference.is_none()).map(|kind| super::lines_of(&self.first_fields(kind))).unwrap_or_default();
        let Some(document) = &mut self.document else { return };
        let body = |index: usize| {
            let node = document.entities.get(index)?;
            let has_one = [BLOCK, "BlockMesh3D", "FloorPlan3D", "Mesh3D", "Terrain3D"].iter().any(|kind| node.component(kind).is_some());
            has_one.then(|| document.world3(index))
        };
        let (place, stands) = match (at, parent) {
            (Some(at), _) => (at, false),
            (None, None) => (free, true),
            (None, Some(parent)) => match body(parent).filter(|world| world.matrix3.determinant().abs() > 1e-9) {
                Some(world) => (((world.inverse().transform_point3(free)) * 1000.0).round() / 1000.0, true),
                None => (Vec3::ZERO, false),
            },
        };
        let name = match (kind, reference) {
            (Some(BLOCK), _) => "Block".to_owned(),
            (_, Some((_, path))) => {
                let file = path.rsplit('/').next().unwrap_or(path);
                file.split('.').next().unwrap_or(file).to_owned()
            }
            (Some(kind), None) => kind.trim_end_matches("3D").to_owned(),
            (None, None) => "Entity".to_owned(),
        };
        let under = document.place_for(parent);
        let name = document.free_name(under, &name);
        let result = document.create_3d(parent, &name, kind.map(|kind| (kind, &*fields)), place, reference);
        let added = document.entities.iter().position(|node| node.parent == under && node.name == name);
        if let (Some(index), true, Some(_), Some(view)) = (added, stands, reference, self.view3d.get_mut()) {
            view.landing = Some(Landing::of(document, index, Quat::IDENTITY));
        }
        self.result(result);
        if let Some(index) = added {
            if stands {
                self.lay_path(index, spot);
                if kind == Some(super::ways::ROAD) {
                    self.pave_new(index);
                }
            }
            self.select(added);
            if matches!(kind, Some(path3d::PATH | super::ways::ROAD)) {
                self.viewport.tool = Tool::Rect;
            }
        }
    }

    pub(super) fn rig_of(&self, asset: &str) -> Option<Arc<horizon::render3d::nanite::mesh3d::rig::Rig>> {
        self.library3d.there()?.models.borrow().rig(asset)
    }

    /// The part of an event that is for the 3D view. `true` when nothing else may have it.
    pub(super) fn event_3d(&mut self, ctx: &mut EventCtx, event: &Event, area: Rect) -> bool {
        let selected = self.selected();
        let tool = self.viewport.tool;
        let open = self.popup.is_some() || self.edit.is_some();
        // The icon of a marker is a part of the scene. Only a plain click is for it alone.
        let is_mark = |hit: &Hit| matches!(hit, Hit::Mark(_));
        let bare = |view: &Self, point: Vec2| {
            area.contains(point) && view.hit(point).is_none_or(|hit| is_mark(&hit)) && !open
        };
        let taken = match &event.event {
            InputEvent::Pointer(p) if p.phase == Phase::Down => {
                let (bare, hit) = (bare(self, p.position), self.hit(p.position));
                let free = self.view3d.get_mut().as_ref().is_some_and(|view| !view.stage.is_held());
                if let (true, false, MouseButton::Left, Some(Hit::View3D(Chip::Tool(tool_panel::Part::RowMenu(CUT_ROWS, _))))) = (free, open, p.button, &hit) {
                    ctx.open_context_menu(p.position);
                    ctx.focus();
                    ctx.consume();
                    return true;
                }
                if let (true, false, MouseButton::Left, Some(Hit::View3D(Chip::LayerStrength(part, track)))) = (free, open, p.button, &hit)
                    && self.begin_layer_strength(*part, parts::share_at(*track, p.position.x))
                {
                    if let Some(view) = self.view3d.get_mut() { view.take_hold(Hold::LayerStrength(*track), p.position); }
                    ctx.focus();
                    ctx.capture();
                    ctx.redraw();
                    return true;
                }
                if let (true, false, MouseButton::Left, Some(Hit::View3D(Chip::Tool(tool_panel::Part::Slide(which))))) = (free, open, p.button, &hit) {
                    self.slide_tool(*which, p.position.x);
                    if let Some(view) = self.view3d.get_mut() {
                        view.take_hold(Hold::SlideTool(*which), p.position);
                    }
                    ctx.focus();
                    ctx.capture();
                    ctx.redraw();
                    return true;
                }
                if let (true, false, MouseButton::Left, Some(Hit::View3D(Chip::Tool(tool_panel::Part::Grip)))) = (free, open, p.button, &hit) {
                    if let Some(view) = self.view3d.get_mut() {
                        let from = view.tool_stands.away - p.position;
                        view.take_hold(Hold::MoveTool(from), p.position);
                    }
                    ctx.focus();
                    ctx.capture();
                    return true;
                }
                // Alt goes round what is chosen, whatever is under the pointer. After F that is a handle more often
                // than not.
                let Modifiers { alt, shift, .. } = event.modifiers;
                if bare && free && !alt && !self.space && p.button == MouseButton::Left
                    && self.view3d.get_mut().as_mut().is_some_and(|view| {
                        view.ask_ruler(p.position, area, shift) || !self.running && view.ask_route(p.position, area)
                    })
                {
                    self.popover = None;
                    ctx.focus();
                    ctx.consume();
                    ctx.redraw();
                    return true;
                }
                if bare && free && !alt && !self.space && p.button == MouseButton::Left && !self.running
                    && self.view3d.get_mut().as_ref().is_some_and(|view| view.growing.is_some())
                {
                    if self.begin_growth(p.position, area, event.modifiers.primary(), shift) {
                        if let Some(view) = self.view3d.get_mut() {
                            view.take_hold(Hold::Growth, p.position);
                        }
                        ctx.focus();
                        ctx.capture();
                        ctx.request_smooth();
                    }
                    ctx.consume();
                    return true;
                }
                if bare && free && !alt && !self.space && p.button == MouseButton::Left {
                    if self.begin_region_size(p.position, area) {
                        ctx.focus();
                        ctx.capture();
                        ctx.consume();
                        ctx.redraw();
                        return true;
                    }
                    let region = self.picking_region();
                    if region {
                        self.begin_region_drag();
                    }
                    if self.picks_of_break(p.position, area) {
                        if region && let Some(view) = self.view3d.get_mut() {
                            view.take_hold(Hold::CutRegion, p.position);
                            ctx.capture();
                        }
                        self.popover = None;
                        ctx.focus();
                        ctx.consume();
                        ctx.redraw();
                        return true;
                    }
                }
                let placing = bare && free && !alt && !self.space && p.button == MouseButton::Left && self.places_marks();
                let editing_plan = bare && free && !alt && !self.space && p.button == MouseButton::Left && !placing;
                if editing_plan && self.begin_kit_place(p.position, area) {
                    ctx.focus();
                    ctx.capture();
                    ctx.redraw();
                    return true;
                }
                if editing_plan && self.begin_shape(p.position, area) {
                    if self.view3d.get_mut().as_ref().is_some_and(|view| matches!(view.hold, Some((Hold::ShapeEdit, _)))) {
                        ctx.capture();
                    }
                    ctx.focus();
                    ctx.consume();
                    ctx.redraw();
                    return true;
                }
                if editing_plan && self.begin_plan(p.position, area, true) {
                    ctx.focus();
                    ctx.consume();
                    ctx.redraw();
                    return true;
                }
                let grabbed = bare
                    && free
                    && !placing
                    && (!alt || shift)
                    && p.button == MouseButton::Left
                    && !self.space
                    && self.grab_3d(p.position, area, alt && shift);
                if editing_plan && !grabbed && self.begin_plan(p.position, area, false) {
                    if self.view3d.get_mut().as_ref().is_some_and(|view| matches!(view.hold, Some((Hold::Plan, _)))) {
                        ctx.capture();
                    }
                    ctx.focus();
                    ctx.consume();
                    ctx.redraw();
                    return true;
                }
                let painting = bare
                    && free
                    && !grabbed
                    && !placing
                    && p.button == MouseButton::Left
                    && !self.space
                    && !event.modifiers.alt
                    && (!event.modifiers.shift || self.sculpts())
                    && (self.begin_area(p.position, area, event.modifiers.primary())
                        || self.begin_stroke(p.position, area, event.modifiers.primary(), event.modifiers.shift));
                let slides = !open && matches!(hit, Some(Hit::View3D(Chip::Brush(_))));
                let paints = slides.then(|| self.paints().unwrap_or(Paints::Biome(0)));
                let hand = self.space || tool == super::Tool::Hand;
                if placing {
                    let Some(view) = self.view3d.get_mut() else { return false };
                    let asked = view.ask_place(PathBuf::new(), p.position, area, event.modifiers);
                    view.take_hold(Hold::Mark, p.position);
                    self.begin_mark(asked, p.position);
                    self.popover = None;
                    ctx.focus();
                    ctx.capture();
                    ctx.consume();
                    ctx.redraw();
                    return true;
                }
                if p.button == MouseButton::Left
                    && !(grabbed || painting || alt || shift || hand)
                    && hit.as_ref().is_some_and(is_mark)
                {
                    return false;
                }
                let Some(view) = self.view3d.get_mut() else { return false };
                if view.stage.is_held() {
                    return true;
                }
                let hold = match p.button {
                    MouseButton::Left if let (false, Some(Hit::View3D(Chip::Slide(which)))) = (open, &hit) => {
                        view.slide(*which, p.position.x, area);
                        Hold::Slide(*which)
                    }
                    MouseButton::Left if let (Some(paints), Some(Hit::View3D(Chip::Brush(which)))) = (paints, &hit) => {
                        view.slide_brush(paints, *which, p.position.x, area);
                        Hold::SlideBrush(*which, paints)
                    }
                    _ if !bare => return false,
                    _ if grabbed => Hold::Grip,
                    _ if painting => Hold::Brush,
                    button => {
                        view.stage.hand = hand;
                        let scene = &view.scene;
                        if view.stage.event_in(ctx, event, area, |stage| middle_of(scene, stage, selected)) != CameraInput::Nothing {
                            self.popover = None;
                            return true;
                        }
                        match button {
                            // What it is depends on whether the pointer moves before it is let go.
                            MouseButton::Left if event.modifiers.shift => Hold::Frame(p.position),
                            MouseButton::Left => {
                                view.picks_also = event.modifiers.primary();
                                view.menu_at = None;
                                view.pick = Some(view.stage.pick(p.position, area));
                                self.popover = None;
                                ctx.focus();
                                ctx.consume();
                                ctx.redraw();
                                return true;
                            }
                            _ => return false,
                        }
                    }
                };
                view.take_hold(hold, p.position);
                self.popover = None;
                ctx.focus();
                ctx.capture();
                true
            }
            InputEvent::Pointer(p) if p.phase == Phase::Move => {
                let kit = self.view3d.get_mut().as_ref().is_some_and(|view| view.kit.is_some()
                    && (view.hold.is_none() || matches!(view.hold, Some((Hold::Kit, _)))) && !view.stage.looks_around());
                if kit && !open && area.contains(p.position) && self.move_kit(p.position, area) {
                    ctx.request_smooth();
                    return true;
                }
                let Some(view) = self.view3d.get_mut() else { return false };
                let Some((hold, last)) = &mut view.hold else {
                    return view.stage.event_in(ctx, event, area, |_| None) != CameraInput::Nothing;
                };
                *last = p.position;
                let hold = *hold;
                match hold {
                    Hold::Slide(which) => view.slide(which, p.position.x, area),
                    Hold::SlideBrush(which, paints) => view.slide_brush(paints, which, p.position.x, area),
                    Hold::LayerStrength(track) => {
                        if let Some(drag) = &mut view.brush.layer_strength {
                            drag.value = parts::share_at(track, p.position.x);
                        }
                    }
                    Hold::SlideTool(which) => self.slide_tool(which, p.position.x),
                    Hold::CutRegion => { self.pick_region(p.position, area); }
                    Hold::ResizeCut => self.drag_region_size(p.position),
                    Hold::MoveTool(from) => view.tool_stands.away = p.position + from,
                    Hold::Plan => self.drag_plan(p.position, area, event.modifiers.primary(), None),
                    Hold::ShapeEdit => self.drag_shape(p.position, area, event.modifiers.primary(), None),
                    Hold::Kit => _ = self.move_kit(p.position, area),
                    Hold::Frame(_) => {}
                    Hold::Mark => {
                        let ray = view.stage.ray(p.position, area);
                        self.turn_mark(p.position, ray);
                    }
                    Hold::Brush if view.has_area() => self.draw_area(p.position, area),
                    Hold::Brush => self.stroke(p.position, area),
                    Hold::Growth => self.paint_growth(p.position, area),
                    Hold::Grip => self.pull_3d(p.position, area, event.modifiers.primary(), event.modifiers.shift),
                }
                ctx.request_smooth();
                true
            }
            InputEvent::Pointer(p) if matches!(p.phase, Phase::Up | Phase::Cancel) => {
                let mark = self.hit(p.position).and_then(|hit| if let Hit::Mark(index) = hit { Some(index) } else { None });
                let Some(view) = self.view3d.get_mut().as_mut().filter(|view| view.stage.is_held()) else { return false };
                let cut = matches!(view.hold, Some((Hold::CutRegion, _)));
                // What the right button was let go on gets its menu.
                if let CameraInput::Clicked(at) = view.stage.event_in(ctx, event, area, |_| None) {
                    view.menu_at = Some(at);
                    if mark.is_some() {
                        self.found_3d(ctx, mark, false);
                    } else {
                        view.pick = Some(view.stage.pick(at, area));
                    }
                }
                if p.phase == Phase::Up {
                    self.choose_within(p.position, area);
                }
                if cut {
                    self.end_region_drag();
                }
                self.let_mark_go(p.phase == Phase::Up);
                self.end_way(p.phase == Phase::Up);
                self.end_plan(p.phase == Phase::Up);
                self.end_shape(p.phase == Phase::Up);
                self.end_kit(p.phase == Phase::Up);
                self.end_break(p.phase == Phase::Up);
                self.release_3d(p.phase == Phase::Up);
                ctx.release();
                ctx.request_smooth();
                true
            }
            InputEvent::Scroll(scroll)
                if matches!(self.hit(event.mouse), Some(Hit::View3D(Chip::Panel | Chip::Tool(_) | Chip::HeightImport(_)))) =>
            {
                let delta = if scroll.unit == horizon_input::ScrollUnit::Lines {
                    scroll.delta.y * 36.0
                } else {
                    scroll.pixels(area.size()).y
                };
                let rows = if scroll.unit == horizon_input::ScrollUnit::Lines {
                    -scroll.delta.y
                } else {
                    -delta / horizon_ui::look::height::BUTTON
                };
                if !open && self.cut_list_at(event.mouse) && self.scroll_cut_list(rows) {
                    ctx.focus();
                } else if let Some(view) = self.view3d.get_mut() {
                    if !view.brush.height_import.as_mut().is_some_and(|import| import.scroll_at(event.mouse, delta)) {
                        view.tool_stands.scroll_at(event.mouse, delta);
                    }
                }
                ctx.consume();
                ctx.redraw();
                true
            }
            InputEvent::Scroll(_) | InputEvent::Magnify(_) => {
                let Some(view) = self.view3d.get_mut() else { return false };
                if open && (matches!(event.event, InputEvent::Magnify(_)) || !view.stage.is_held()) {
                    return false;
                }
                let scene = &view.scene;
                view.stage.event_in(ctx, event, area, |stage| middle_of(scene, stage, selected)) != CameraInput::Nothing
            }
            InputEvent::Key { key, down: true, .. } if !open && self.cut_list_key(*key, event.modifiers) =>
            {
                ctx.consume();
                ctx.redraw();
                true
            }
            InputEvent::Key { key, down: true, .. }
                if let Some((hold @ (Hold::Plan | Hold::ShapeEdit), at)) = self.view3d.get_mut().as_ref().and_then(|view| view.hold)
                    && !event.modifiers.primary() && (figure(*key).is_some() || *key == Key::Backspace) =>
            {
                let key = figure(*key).or(Some('\u{8}'));
                if matches!(hold, Hold::Plan) { self.drag_plan(at, area, false, key); }
                else { self.drag_shape(at, area, false, key); }
                ctx.redraw();
                true
            }
            InputEvent::Key { key, down: true, .. }
                if !open && !event.modifiers.primary() && self.kit_key(*key, self.hover, area) =>
            {
                ctx.redraw();
                true
            }
            InputEvent::Key { key: Key::Escape, down: true, .. }
                if !open && self.view3d.get_mut().as_ref().is_some_and(|view| view.brush.height_import.is_some()) =>
            {
                self.edit_height_map(height_maps::Press::Cancel);
                ctx.redraw();
                true
            }
            InputEvent::Key { key: Key::Escape, down: true, .. }
                if !open && self.view3d.get_mut().as_ref().is_some_and(|view| !view.drags() && !view.brush.is_painting())
                    && (self.cancel_ruin() || self.cancel_region()) =>
            {
                self.release_3d(false);
                ctx.release();
                ctx.redraw();
                true
            }
            InputEvent::Key { key, down: true, .. } if self.mark_key(*key, event.modifiers.primary(), open) => true,
            InputEvent::Key { key: Key::Enter | Key::KeypadEnter, down: true, .. }
                if !open && self.view3d.get_mut().as_ref().is_some_and(|view| !view.drags()) && self.finish_plan_outline() =>
            {
                ctx.redraw();
                true
            }
            InputEvent::Key { key, down, .. } => {
                let Some(view) = self.view3d.get_mut() else { return false };
                // V only means something while a thing is chosen, and letting go of it always counts.
                if *key == Key::V && (!*down || (!open && !event.modifiers.primary() && selected.is_some())) {
                    view.by_corner = *down;
                    ctx.redraw();
                    *down
                } else if view.stage.looks_around() {
                    view.stage.event_in(ctx, event, area, |_| None) != CameraInput::Nothing
                } else if *down
                    && !event.modifiers.primary()
                    && let Some(dragged) = &mut view.dragged
                    && (figure(*key).is_some() || *key == Key::Backspace)
                    && dragged.pull.by(1.0, false).is_some()
                {
                    match figure(*key) {
                        Some('-') if dragged.typed.starts_with('-') => drop(dragged.typed.remove(0)),
                        Some('-') => dragged.typed.insert(0, '-'),
                        Some('.') if dragged.typed.contains('.') => {}
                        // More digits than that are no place in a scene.
                        Some(_) if dragged.typed.len() > 9 => {}
                        Some(figure) => dragged.typed.push(figure),
                        None => _ = dragged.typed.pop(),
                    }
                    self.pull_3d(event.mouse, area, false, event.modifiers.shift);
                    true
                } else if *down && matches!(key, Key::Enter | Key::KeypadEnter) && view.drags() {
                    self.release_3d(true);
                    ctx.release();
                    true
                } else if *down
                    && *key == Key::D
                    && event.modifiers.primary()
                    && event.modifiers.shift
                    && !open
                    && !view.drags()
                {
                    self.copy_again();
                    true
                } else if *down && matches!(view.hold, Some((Hold::Growth, _)))
                    && (*key == Key::Escape || *key == Key::Z && event.modifiers.primary())
                {
                    self.release_3d(false);
                    ctx.release();
                    ctx.redraw();
                    true
                } else if *key == Key::Escape && *down && (view.drags() || view.brush.is_painting()) {
                    self.release_3d(false);
                    ctx.release();
                    true
                } else if *down && view.drags() && *key == Key::Z && event.modifiers.primary() {
                    // What it would take back is the drag, which is no step yet.
                    self.release_3d(false);
                    ctx.release();
                    true
                } else if *down
                    && view.drags()
                    && (matches!(key, Key::Delete | Key::F2) || event.modifiers.primary() && !matches!(key, Key::S))
                {
                    // Whatever makes entities, takes them away or chooses others waits until the handle is let go.
                    true
                } else if *down && !open && !self.running && !view.drags() && !view.stage.is_held()
                    && !event.modifiers.primary() && !event.modifiers.alt
                    && let Some(slot) = saved_views::slot(*key)
                    && (event.modifiers.shift || view.has_saved_view(slot))
                {
                    let chip = if event.modifiers.shift { Chip::SaveView(slot) } else { Chip::SavedView(slot) };
                    self.press_3d(chip);
                    ctx.redraw();
                    true
                } else if *key == Key::H && *down && !open && !self.running && !view.drags()
                    && event.modifiers.shift && !event.modifiers.primary() && !event.modifiers.alt
                {
                    self.arrange(Arrange::Isolate);
                    ctx.redraw();
                    true
                } else if *key == Key::Escape && *down && !open && view.is_falling() {
                    view.forget_fall();
                    ctx.redraw();
                    true
                } else if *key == Key::Escape && *down && !open && view.ruler.active {
                    if !view.ruler.clear() {
                        view.ruler.active = false;
                    }
                    ctx.redraw();
                    true
                } else if *key == Key::Escape && *down && !open && view.navigation.tests_path {
                    if !view.navigation.clear_path() {
                        view.navigation.tests_path = false;
                    }
                    ctx.redraw();
                    true
                } else if *key == Key::Escape && *down && !open && view.trial.is_some() {
                    view.trial = None;
                    true
                } else if *key == Key::Escape && *down && !open && view.sliders {
                    view.sliders = false;
                    true
                } else if !open && view.stage.event_in(ctx, event, area, |_| None) != CameraInput::Nothing {
                    true
                } else if *down && !open && !event.modifiers.primary() && matches!(key, Key::G | Key::X) {
                    self.press_3d(if *key == Key::G { Chip::Grid } else { Chip::Axes });
                    true
                } else if *key == Key::End && *down && !open && !event.modifiers.primary() && selected.is_some() {
                    self.set_down_3d();
                    true
                } else if *key == Key::F && *down && !open && !event.modifiers.primary() {
                    view.frame(selected.filter(|_| !event.modifiers.shift), area.size());
                    ctx.request_smooth();
                    true
                } else if *down && !open && !event.modifiers.primary() && self.growth_key(*key) {
                    ctx.redraw();
                    true
                } else if !open && (self.area_key(&event.event) || self.brush_key(&event.event)) {
                    true
                } else {
                    false
                }
            }
            InputEvent::Focus(false) => {
                if let Some(view) = self.view3d.get_mut() {
                    view.by_corner = false;
                }
                self.release_3d(false);
                false
            }
            _ => false,
        };
        if taken {
            ctx.consume();
            ctx.redraw();
        }
        taken
    }
}

/// The place of a [`Viewport3D`] in the view, empty until it is needed. Drawing has only a shared hold of the view.
pub(super) type Held = RefCell<Option<Box<Viewport3D>>>;

/// A fault of hair as the list of problems has it, at the first place in the scene that names the file. A figure from a prefab has none
/// there, and the fault then stands at the beginning.
fn hair_problem(path: &Path, text: &str, fault: &HairFault) -> crate::bridge::DiagnosticItem {
    use crate::bridge::{DiagnosticItem, Severity};
    let named = format!("\"{}\"", fault.path.as_str());
    let place = text.lines().enumerate().find_map(|(line, text)| Some((line, text[..text.find(&named)?].chars().count(), named.chars().count())));
    let (line, column, length) = place.unwrap_or_default();
    let severity = if fault.is_unreadable { Severity::Error } else { Severity::Warning };
    DiagnosticItem { path: path.to_owned(), line, column, length, message: fault.message.clone(), severity, source: String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon::components3d::TrialPart3D;
    use horizon::scene_view::ViewCamera;
    use horizon::scene_view::SWAYING;
    use horizon::scene3d::ViewRequest3D;
    use horizon_graphics::Font;
    use horizon_input::ScrollUnit;
    use horizon_ui::Widget;
    use horizon_ui::overlay::Shapes;

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 1600.0, 900.0);

    /// The renderer has a test that draws each of its views, so none in the menu may be missing there.
    #[test]
    fn the_menu_has_each_view_of_the_renderer_once() {
        assert_eq!(VIEWS.len(), DebugView::ALL.len());
        assert!(DebugView::ALL.iter().all(|view| VIEWS.iter().any(|(shown, _)| shown == view)));
    }

    /// The view with a 3D document open, as it is once it was drawn. No GPU is needed for it.
    fn view() -> EngineWorkspaceView {
        let mut view = EngineWorkspaceView::new();
        let source = "scene 3d\nentity Box {\n  position: (0, 0, -5)\n}\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        open_3d(&mut view, Path::new("."));
        view
    }

    /// Gives it the viewport and the models of a project, as the first frame does.
    fn open_3d(view: &mut EngineWorkspaceView, root: &Path) {
        let library = view.library_3d(root);
        *view.view3d.get_mut() = Some(Box::new(Viewport3D::new(library, Path::new("Test.scene.hor"))));
    }

    fn context() -> EventCtx {
        EventCtx::new(BOUNDS, BOUNDS, true, true, false, true, Font::default())
    }

    fn send(view: &mut EngineWorkspaceView, event: InputEvent, mouse: Vec2) {
        let event = Event { time: 0.0, event, modifiers: Modifiers::default(), mouse };
        Widget::event(view, &mut context(), &event);
    }

    #[test]
    fn every_view_of_the_renderer_is_in_the_menu() {
        for shown in DebugView::ALL {
            assert_eq!(VIEWS.iter().filter(|(view, _)| *view == shown).count(), 1, "{shown:?}");
        }
        assert_eq!(VIEWS.len(), DebugView::ALL.len());
    }

    #[test]
    fn culling_is_turned_off_and_on_in_the_menu() {
        let mut view = view();
        for (which, name) in CULLS.into_iter().enumerate() {
            let chip = Chip::Culls(which);
            assert!(view.view_menu().contains(&(name.to_owned(), Hit::View3D(chip))));
            assert_eq!(view.is_ticked_3d(chip), Some(true));
            view.press_3d(chip);
            assert_eq!(view.is_ticked_3d(chip), Some(false));
            view.press_3d(chip);
            assert_eq!(view.is_ticked_3d(chip), Some(true));
        }
        assert_eq!(view.is_ticked_3d(Chip::View(DebugView::Lit)), Some(true), "it says which view is on");
    }

    #[test]
    fn what_culling_did_is_said_in_words() {
        let clusters = CullingCounts { drawn: 1200, outside: 5, occluded: 6, backfacing: 7, too_small: 8 };
        let left_out = Culled3D { objects: CullingCounts { drawn: 3, outside: 4, ..CullingCounts::default() }, clusters, ..Culled3D::default() };
        let lines = culling_lines(&left_out);
        assert!(lines[0].contains("7 tested") && lines[0].contains("4 outside frustum"), "{lines:?}");
        assert!(["5 outside frustum", "6 occluded", "7 backfacing", "8 too small"].iter().all(|words| lines[1].contains(words)), "{lines:?}");
        assert!(lines[2].starts_with("Shadows"));
    }

    #[test]
    fn fly_keys_do_not_switch_tools() {
        let mut view = view();
        let middle = view.layout(BOUNDS).view.center();
        let tool = view.viewport.tool;
        send(&mut view, InputEvent::mouse(MouseButton::Right, true, middle), middle);
        for key in [Key::W, Key::E, Key::Q, Key::D] {
            send(&mut view, InputEvent::key(key, true), middle);
        }
        assert!(view.viewport.tool == tool);
        let from = view.view3d.get_mut().as_ref().unwrap().stage.camera.position;
        let mut ctx = context();
        for _ in 0..30 {
            view.tick_3d(&mut ctx, 1.0 / 60.0);
        }
        let held = view.view3d.get_mut().as_ref().unwrap();
        assert!(held.stage.camera.position.distance(from) > 0.1);
        // Up and down were both held, so it goes ahead and to the right.
        assert!((held.stage.camera.position - from).dot(held.stage.camera.ahead()) > 0.0);
        send(&mut view, InputEvent::mouse(MouseButton::Right, false, middle), middle);
        assert!(!view.view3d.get_mut().as_ref().unwrap().stage.is_held());
    }

    /// Two fingers move the scene along and turn it with Alt, and a pinch and a wheel go towards the pointer.
    #[test]
    fn fingers_move_the_scene_and_a_wheel_zooms() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        let at = area.center();
        let fingers = |x, y| {
            let phase = horizon_input::ScrollPhase::Touching;
            InputEvent::Scroll(horizon_input::Scroll { delta: Vec2::new(x, y), unit: ScrollUnit::Pixels, phase })
        };
        let eye = |view: &mut EngineWorkspaceView| view.view3d.get_mut().as_ref().unwrap().stage.camera.clone();
        let before = eye(&mut view);
        let place = before.position + before.ahead() * before.distance;
        send(&mut view, fingers(40.0, -25.0), at);
        let moved = eye(&mut view).on_screen(place, area.size()).unwrap();
        assert!(moved.distance(area.size() * 0.5 + Vec2::new(40.0, -25.0)) < 0.1, "{moved}");
        assert_eq!(eye(&mut view).distance, before.distance);

        let turned = Event {
            time: 0.0,
            event: fingers(30.0, 0.0),
            modifiers: Modifiers { alt: true, ..Modifiers::default() },
            mouse: at,
        };
        let ahead = eye(&mut view).ahead();
        Widget::event(&mut view, &mut context(), &turned);
        assert!(eye(&mut view).ahead().distance(ahead) > 0.01);

        for event in [InputEvent::Magnify(0.3), InputEvent::Scroll(horizon_input::Scroll::lines(Vec2::new(0.0, 2.0)))] {
            let reach = eye(&mut view).distance;
            send(&mut view, event, at);
            let mut ctx = context();
            for _ in 0..120 {
                view.tick_3d(&mut ctx, 1.0 / 60.0);
            }
            let share = eye(&mut view).distance / reach;
            assert!((0.70..0.76).contains(&share), "{share}");
        }
    }

    /// A right click that looks at nothing chooses what is there and opens its menu, one that looks around doesn't.
    #[test]
    fn a_right_click_opens_the_menu_of_the_scene() {
        let mut view = view();
        let at = view.layout(BOUNDS).view.center();
        let menu = |view: &mut EngineWorkspaceView| view.view3d.get_mut().as_ref().unwrap().menu_at;
        send(&mut view, InputEvent::mouse(MouseButton::Right, true, at), at);
        let away = at + Vec2::new(60.0, 0.0);
        send(&mut view, InputEvent::moved(away), away);
        send(&mut view, InputEvent::mouse(MouseButton::Right, false, away), away);
        assert_eq!(menu(&mut view), None);
        for down in [true, false] {
            send(&mut view, InputEvent::mouse(MouseButton::Right, down, at), at);
        }
        assert_eq!(menu(&mut view), Some(at));
        let mut ctx = context();
        view.found_3d(&mut ctx, Some(0), false);
        assert_eq!((view.selected(), ctx.take_context_menu()), (Some(0), Some(at)));
        let entries = Widget::context_menu_at(&view, BOUNDS, at);
        assert!(entries.iter().any(|entry| entry.id == "duplicate" && entry.enabled));
        view.found_3d(&mut ctx, None, false);
        assert_eq!((view.selected(), ctx.take_context_menu()), (None, None));
    }

    #[test]
    fn one_drag_is_one_undo_step() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Move;
        let before = view.document.as_ref().unwrap().source.clone();
        let on = |view: &mut EngineWorkspaceView, x: f32| {
            let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
            area.min() + eye.on_screen(Vec3::new(x, 0.0, -5.0), area.size()).unwrap()
        };
        let (from, to) = (on(&mut view, 0.8), on(&mut view, 2.8));
        send(&mut view, InputEvent::mouse(MouseButton::Left, true, from), from);
        for step in 1..=10 {
            let at = from.lerp(to, step as f32 / 10.0);
            let moved = horizon_input::Pointer::mouse(Phase::Move, at, MouseButton::Left);
            send(&mut view, InputEvent::Pointer(moved), at);
        }
        send(&mut view, InputEvent::mouse(MouseButton::Left, false, to), to);
        let document = view.document.as_mut().unwrap();
        let place = document.entities[0].place(&document.source).position;
        assert!(place.distance(Vec3::new(2.0, 0.0, -5.0)) < 1e-3, "{place}");
        document.undo();
        assert_eq!(document.source, before);
    }

    #[test]
    fn a_marker_turns_by_a_pull_that_was_quicker_than_the_answer() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        view.marks.get_mut().placing = Some("SpawnPoint".into());
        let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
        let on = |at: Vec3| area.min() + eye.on_screen(at, area.size()).unwrap();
        let (spot, away) = (Vec3::new(-1.5, 0.0, -5.0), Vec3::new(1.5, 0.0, -5.0));
        let (from, to) = (on(spot), on(away));
        let left = |phase, at| InputEvent::Pointer(horizon_input::Pointer::mouse(phase, at, MouseButton::Left));
        for (phase, at) in [(Phase::Down, from), (Phase::Move, to), (Phase::Up, to)] {
            send(&mut view, left(phase, at), at);
        }
        let turn = view.turn_at(spot).expect("it was pulled");
        assert!((turn * Vec3::NEG_Z).distance(Vec3::X) < 1e-2, "{}", turn * Vec3::NEG_Z);
    }

    /// Two blocks of one metre on odd places. V takes the left one by its upper right corner and puts that on the
    /// upper left one of the other.
    #[test]
    fn a_corner_goes_on_the_corner_of_another() {
        let mut view = view();
        let text = "scene 3d\nentity A {\n    position: (-1.3, 0.5, -5),\n    PrototypeBlock3D block { size: (1, 1, 1) },\n}\n\
                    entity B {\n    position: (1.21, 0.87, -5.4),\n    PrototypeBlock3D block { size: (1, 1, 1) },\n}\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), text.into()).unwrap());
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Move;
        let (document, seen) = (view.document.as_ref().unwrap(), view.view3d.get_mut().as_mut().unwrap());
        seen.read_now(document);
        seen.stage.camera = ViewCamera::towards(Vec3::new(0.0, 1.5, 2.0), Vec3::new(0.0, 0.5, -5.0));
        let on = |at: Vec3| area.min() + seen.stage.camera.on_screen(at, area.size()).unwrap();
        let (from, to) = (on(Vec3::new(-0.8, 1.0, -4.5)), on(Vec3::new(0.71, 1.37, -4.9)) + Vec2::new(4.0, -3.0));
        send(&mut view, InputEvent::key(Key::V, true), from);
        let left = |phase, at| InputEvent::Pointer(horizon_input::Pointer::mouse(phase, at, MouseButton::Left));
        send(&mut view, left(Phase::Down, from), from);
        send(&mut view, left(Phase::Move, to), to);
        send(&mut view, left(Phase::Up, to), to);
        send(&mut view, InputEvent::key(Key::V, false), to);
        let place = |view: &EngineWorkspaceView, index: usize| {
            let document = view.document.as_ref().unwrap();
            document.entities[index].place(&document.source).position
        };
        let there = place(&view, 0);
        assert!(there.distance(Vec3::new(0.21, 0.87, -5.4)) < 2e-3, "{there}");
        view.document.as_mut().unwrap().undo();
        assert_eq!(place(&view, 0), Vec3::new(-1.3, 0.5, -5.0));
        assert!(!view.view3d.get_mut().as_ref().unwrap().by_corner);
    }

    /// A crate over a floor with a hole, a lid on the crate, a post over the hole that is a child of something turned,
    /// and a lamp over nothing.
    #[test]
    fn end_sets_things_down_on_what_is_below_them() {
        let mut view = view();
        let text = "scene 3d\nentity Floor {\n    position: (0, 1, 0),\n    PrototypeBlock3D block { size: (8, 0.5, 8) },\n    \
                    entity Hole { position: (2, 0, 0), PrototypeBlock3D block { size: (2, 2, 2), csg: subtract } },\n}\n\
                    entity Crate { position: (-2, 3, 0), PrototypeBlock3D block { size: (1, 1, 1) } }\n\
                    entity Lid { position: (-2, 5, 0), PrototypeBlock3D block { size: (1, 0.2, 1) } }\n\
                    entity Turned {\n    rotation: (0, 0, 90),\n    entity Post { position: (4, -2, 0), PrototypeBlock3D block { size: (1, 1, 1) } },\n}\n\
                    entity Lamp { position: (30, 4, 0), PointLight3D light {} }\n\
                    entity Low { position: (30, -4, 0), PointLight3D light {} }\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), text.into()).unwrap());
        let middle = view.layout(BOUNDS).view.center();
        let index = |view: &EngineWorkspaceView, name: &str| {
            view.document.as_ref().unwrap().entities.iter().position(|node| node.name == name).unwrap()
        };
        let chosen = ["Lid", "Crate", "Post", "Lamp"].map(|name| index(&view, name)).to_vec();
        view.choose(chosen);
        send(&mut view, InputEvent::key(Key::End, true), middle);
        let at = |view: &EngineWorkspaceView, name: &str| {
            Vec3::from(view.document.as_ref().unwrap().world3(index(view, name)).translation)
        };
        for (name, there) in [
            ("Crate", Vec3::new(-2.0, 1.75, 0.0)),
            ("Lid", Vec3::new(-2.0, 2.35, 0.0)),
            ("Post", Vec3::new(2.0, 0.5, 0.0)),
            ("Lamp", Vec3::new(30.0, 0.0, 0.0)),
        ] {
            assert!(at(&view, name).distance(there) < 2e-3, "{name} is at {}", at(&view, name));
        }
        view.document.as_mut().unwrap().undo();
        assert_eq!(view.document.as_ref().unwrap().source, text, "one step of undo");

        view.select(Some(index(&view, "Low")));
        assert!(view.context_action("set-down"));
        assert_eq!(view.document.as_ref().unwrap().source, text, "there is nothing below it");
    }

    /// A coin over a floor: a sensor with a disc that nothing bumps into. The shelf has no colliding block either, but a
    /// collider of its own.
    #[test]
    fn end_goes_through_what_nothing_bumps_into() {
        let mut view = view();
        let text = "scene 3d\nentity Floor { PrototypeBlock3D block { size: (20, 1, 20) } }\n\
                    entity Coin {\n    position: (0, 1.5, 0),\n    Collider3D zone { shape: sphere, radius: 0.6, sensor: true },\n    \
                    entity Disc { PrototypeBlock3D block { size: (0.6, 0.6, 0.1), collision: false } },\n}\n\
                    entity Shelf {\n    position: (5, 1.5, 0),\n    Collider3D body { size: (1, 1, 1) },\n    \
                    PrototypeBlock3D block { size: (1, 1, 1), collision: false },\n}\n\
                    entity Low { position: (0, 4, 0), PrototypeBlock3D block { size: (1, 1, 1) } }\n\
                    entity High { position: (5, 4, 0), PrototypeBlock3D block { size: (1, 1, 1) } }\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), text.into()).unwrap());
        for (name, height) in [("Low", 1.0), ("High", 2.5)] {
            let index = view.document.as_ref().unwrap().entities.iter().position(|node| node.name == name).unwrap();
            view.select(Some(index));
            assert!(view.context_action("set-down"));
            let at = view.document.as_ref().unwrap().world3(index).translation;
            assert!((at.y - height).abs() < 2e-3, "{name} is at {at}");
        }
    }

    #[test]
    fn a_window_is_made_wider_in_the_view() {
        let mut view = view();
        let source = "scene 3d\nentity Wall {\n  position: (0, 0, -5),\n  PrototypeBlock3D block {\n    shape: window_wall,\n    size: (4, 3, 0.2),\n    opening: (0, 1, 1, 1)\n  }\n}\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Rect;
        let on = |view: &mut EngineWorkspaceView, x: f32| {
            let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
            area.min() + eye.on_screen(Vec3::new(x, 0.0, -5.0), area.size()).unwrap()
        };
        let (from, to) = (on(&mut view, 0.5), on(&mut view, 1.0));
        assert!(view.grab_3d(from, area, false));
        view.pull_3d(to, area, false, false);
        {
            let document = view.document.as_ref().unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            let id = viewport.scene.id_of(0).unwrap();
            let preview = viewport.field_preview(document).unwrap().take(viewport, document).unwrap();
            let opening = viewport.scene.world.get::<PrototypeBlock3D>(id).unwrap().opening;
            assert!(opening.distance(glam::Vec4::new(0.25, 1.0, 1.5, 1.0)) < 0.001, "{opening}");
            preview.restore(&mut viewport.scene.world);
            assert_eq!(viewport.scene.world.get::<PrototypeBlock3D>(id).unwrap().opening, glam::Vec4::new(0.0, 1.0, 1.0, 1.0));
        }
        view.release_3d(true);
        let document = view.document.as_mut().unwrap();
        assert!(document.source.contains("opening: (0.25, 1, 1.5, 1)"), "{}", document.source);
        assert!(document.source.contains("size: (4, 3, 0.2)"));
        let viewport = view.view3d.get_mut().as_mut().unwrap();
        viewport.read_now(document);
        let id = viewport.scene.id_of(0).unwrap();
        assert_eq!(viewport.scene.world.get::<PrototypeBlock3D>(id).unwrap().opening, glam::Vec4::new(0.25, 1.0, 1.5, 1.0));
        document.undo();
        assert_eq!(document.source, source);
    }

    #[test]
    fn block_and_water_faces_reach_the_renderer_on_the_first_drag_step() {
        for (kind, height) in [(BLOCK, 0.0), (WATER, -1.0)] {
            let mut view = view();
            let source = format!("scene 3d\nentity Pool {{ position: (0, 0, -5), {kind} shape {{ size: (4, 2, 4) }} }}");
            view.document.as_mut().unwrap().change_text(source.clone()).unwrap();
            view.select(Some(0));
            view.viewport.tool = Tool::Rect;
            let area = view.layout(BOUNDS).view;
            let rendered = |view: &mut EngineWorkspaceView| {
                let document = view.document.as_ref().unwrap();
                let viewport = view.view3d.get_mut().as_mut().unwrap();
                let mut frame = Frame { scale_factor: 1.0, ..Frame::default() };
                viewport.draw(document, None, vec![0], false, None, area, None, &mut frame);
                let world = frame.world3d.unwrap();
                if kind == WATER { world.waters.first().map(|water| water.size.x) }
                else { world.instances.first().filter(|instance| instance.flags != 0).map(|instance| instance.world[0][0]) }
            };
            let started = Instant::now();
            loop {
                if let Some(width) = rendered(&mut view) {
                    assert!((width - 4.0).abs() < 0.001, "{kind}: {width}");
                    break;
                }
                assert!(started.elapsed() < Duration::from_secs(10), "{kind} did not reach the renderer");
                std::thread::sleep(Duration::from_millis(5));
            }
            let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
            let on = |x| area.min() + eye.on_screen(Vec3::new(x, height, -5.0), area.size()).unwrap();
            let (from, to) = (on(2.0), on(3.0));
            assert!(view.grab_3d(from, area, false), "{kind}");
            view.pull_3d(to, area, true, false);
            assert_eq!(view.document.as_ref().unwrap().source, source);
            let held = rendered(&mut view).expect("the preview reached the renderer");
            assert!((held - 5.0).abs() < 0.001, "{kind}: {held}");
            view.release_3d(true);
            let released = rendered(&mut view).expect("the committed size reached the renderer");
            assert!((released - held).abs() < 0.001, "{kind}: {held} became {released}");
        }
    }

    /// The text of a scene with thousands of things takes long to write and to read, so a drag in it writes only where it
    /// ends. Until then everybody sees it move all the same.
    #[test]
    fn a_drag_in_a_large_scene_writes_the_text_once() {
        let mut view = view();
        let document = view.document.as_mut().unwrap();
        let mut source = document.source.clone();
        for index in 0..2300 {
            source.push_str(&format!("entity Block{index} {{ position: ({}, 0, -30) }}\n", index + 10));
        }
        document.change_text(source).unwrap();
        let area = view.layout(BOUNDS).view;
        view.choose((1..2301).rev().chain(std::iter::once(0)).collect());
        view.viewport.tool = Tool::Move;
        let before = view.document.as_ref().unwrap().source.clone();
        let on = |view: &mut EngineWorkspaceView, x: f32| {
            let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
            area.min() + eye.on_screen(Vec3::new(x, 0.0, -5.0), area.size()).unwrap()
        };
        let (from, to) = (on(&mut view, 0.8), on(&mut view, 2.8));
        let drag = |view: &mut EngineWorkspaceView| {
            let before = view.document.as_ref().unwrap().revision();
            send(view, InputEvent::mouse(MouseButton::Left, true, from), from);
            let moved = horizon_input::Pointer::mouse(Phase::Move, to, MouseButton::Left);
            send(view, InputEvent::Pointer(moved), to);
            assert_eq!(view.document.as_ref().unwrap().revision(), before);
        };
        let shown = |view: &mut EngineWorkspaceView| {
            let (document, held) = (view.document.as_ref().unwrap(), view.view3d.get_mut().as_mut().unwrap());
            held.read_now(document);
            let at = Vec3::from(held.scene.world.world_matrix(held.scene.id_of(0).unwrap()).unwrap().translation);
            assert!(held.stand(document, 0).at.distance(at) < 1e-3, "the handles go along");
            at.x
        };
        drag(&mut view);
        assert_eq!(view.document.as_ref().unwrap().source, before);
        assert!((shown(&mut view) - 2.0).abs() < 0.01, "{}", shown(&mut view));
        let document = view.document.as_ref().unwrap();
        for index in 1..2301 {
            let position = view.viewport_drag_value(document, index, None, "position").unwrap();
            assert_eq!(position, format!("({}, 0, -30)", index + 11));
        }
        send(&mut view, InputEvent::key(Key::Escape, true), to);
        assert_eq!(shown(&mut view), 0.0, "it goes back");

        send(&mut view, InputEvent::mouse(MouseButton::Left, false, to), to);
        drag(&mut view);
        send(&mut view, InputEvent::mouse(MouseButton::Left, false, to), to);
        let document = view.document.as_ref().unwrap();
        let last = document.entities.last().unwrap();
        assert_eq!(last.place(&document.source).position, Vec3::new(2311.0, 0.0, -30.0));
        assert!((shown(&mut view) - 2.0).abs() < 0.01);
        view.document.as_mut().unwrap().undo();
        assert_eq!(view.document.as_ref().unwrap().source, before, "it is one step");
        assert_eq!(shown(&mut view), 0.0);
    }

    #[test]
    fn a_running_scene_hears_a_drag_before_release() {
        let mut view = view();
        view.select(Some(0));
        view.viewport.tool = Tool::Move;
        let before = view.document.as_ref().unwrap().source.clone();
        view.set_runtime(true, false);
        view.follow_scene(Path::new("Test.scene.hor"));
        let area = view.layout(BOUNDS).view;
        let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
        let on = |x| area.min() + eye.on_screen(Vec3::new(x, 0.0, -5.0), area.size()).unwrap();
        let (from, to) = (on(0.8), on(2.8));
        assert!(view.grab_3d(from, area, false));
        view.pull_3d(to, area, false, false);
        let receives = |view: &mut EngineWorkspaceView, x: i32| {
            let edits = view.live_edits();
            let wanted = format!("position: ({x}, 0, -5)");
            assert!(edits.iter().any(|edit| matches!(edit, horizon::bridge::BridgeMessage::SetComponent { entity, component, fields }
                if entity.iter().map(String::as_str).eq(["Box"]) && component == "Transform3D" && fields == &wanted)), "{edits:?}");
        };
        receives(&mut view, 2);
        send(&mut view, InputEvent::key(Key::Escape, true), to);
        receives(&mut view, 0);
        assert_eq!(view.document.as_ref().unwrap().source, before);

        assert!(view.grab_3d(from, area, false));
        view.pull_3d(to, area, false, false);
        receives(&mut view, 2);
        view.release_3d(true);
        assert!(view.live_edits().is_empty(), "release does not send the position twice");
        view.document.as_mut().unwrap().undo();
        assert_eq!(view.document.as_ref().unwrap().source, before);
    }

    #[test]
    fn game_updates_keep_the_pose_of_every_dragged_entity() {
        let mut view = view();
        let document = view.document.as_mut().unwrap();
        let source = format!("{}entity Other {{ position: (5, 0, -5) }}\nentity Free {{ position: (9, 0, -5) }}\n", document.source);
        document.change_text(source).unwrap();
        view.choose(vec![1, 0]);
        view.viewport.tool = Tool::Move;
        view.set_runtime(true, false);
        let pose = |x| super::super::world3d::Shown { pose: Some(Transform3D::at(Vec3::new(x, 0.0, -5.0))), enabled: None };
        let mut game = LivePoses::default();
        game.solid = BTreeMap::from([("Box".into(), pose(0.0)), ("Other".into(), pose(5.0)), ("Free".into(), pose(19.0))]);
        game.solid_version = 1;
        let track = |view: &mut EngineWorkspaceView, game: &LivePoses| {
            let document = view.document.as_ref().unwrap();
            let viewport = view.view3d.get_mut().as_mut().unwrap();
            viewport.read_now(document);
            let read = std::mem::take(&mut viewport.was_read);
            viewport.follow_game(document, Some(game), read);
            [0, 1, 2].map(|index| viewport.scene.world.world_matrix(viewport.scene.id_of(index).unwrap()).unwrap().translation.x)
        };
        assert_eq!(track(&mut view, &game), [0.0, 5.0, 19.0]);
        let area = view.layout(BOUNDS).view;
        let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
        let on = |x| area.min() + eye.on_screen(Vec3::new(x, 0.0, -5.0), area.size()).unwrap();
        let (from, to) = (on(0.8), on(2.8));
        assert!(view.grab_3d(from, area, false));
        view.pull_3d(to, area, false, false);
        game.solid = BTreeMap::from([("Box".into(), pose(20.0)), ("Other".into(), pose(25.0)), ("Free".into(), pose(30.0))]);
        game.solid_version = 2;
        let at = track(&mut view, &game);
        assert!((at[0] - 2.0).abs() < 0.01 && (at[1] - 7.0).abs() < 0.01, "{at:?}");
        assert_eq!(at[2], 30.0);
        view.release_3d(true);
        assert_eq!(track(&mut view, &game), [20.0, 25.0, 30.0]);
    }

    /// A number that is typed while a handle is held counts and not the pointer, and Enter lets go.
    #[test]
    fn a_number_is_typed_during_a_drag() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Move;
        let before = view.document.as_ref().unwrap().source.clone();
        let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
        let from = area.min() + eye.on_screen(Vec3::new(0.8, 0.0, -5.0), area.size()).unwrap();
        send(&mut view, InputEvent::mouse(MouseButton::Left, true, from), from);
        for key in [Key::Number3, Key::Period, Key::Number1, Key::Number7, Key::Number9, Key::Backspace, Key::Minus] {
            send(&mut view, InputEvent::key(key, true), from);
        }
        let away = from + Vec2::new(90.0, 5.0);
        let moved = horizon_input::Pointer::mouse(Phase::Move, away, MouseButton::Left);
        send(&mut view, InputEvent::Pointer(moved), away);
        send(&mut view, InputEvent::key(Key::Enter, true), away);
        assert_eq!(view.document.as_ref().unwrap().source, before.replace("(0, 0, -5)", "(-3.17, 0, -5)"));
        send(&mut view, InputEvent::mouse(MouseButton::Left, false, away), away);
        view.document.as_mut().unwrap().undo();
        assert_eq!(view.document.as_ref().unwrap().source, before);
    }

    #[test]
    fn a_drag_ends_when_the_text_is_changed_by_somebody_else() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Move;
        let before = view.document.as_ref().unwrap().source.clone();
        let from = area.min() + view.view3d.get_mut().as_ref().unwrap().stage.camera.on_screen(Vec3::new(0.8, 0.0, -5.0), area.size()).unwrap();
        let to = from + Vec2::X * 80.0;
        let press = |view: &mut EngineWorkspaceView, key, primary| {
            let modifiers = Modifiers { control: primary, super_key: primary, ..Modifiers::default() };
            let event = Event { time: 0.0, event: InputEvent::key(key, true), modifiers, mouse: to };
            Widget::event(view, &mut context(), &event);
        };
        let moved = || InputEvent::Pointer(horizon_input::Pointer::mouse(Phase::Move, to, MouseButton::Left));
        let source = |view: &EngineWorkspaceView| view.document.as_ref().unwrap().source.clone();
        let shown_x = |view: &mut EngineWorkspaceView| {
            let document = view.document.as_ref().unwrap();
            view.view3d.get_mut().as_ref().unwrap().stand(document, 0).at.x
        };

        send(&mut view, InputEvent::mouse(MouseButton::Left, true, from), from);
        send(&mut view, moved(), to);
        assert!(shown_x(&mut view) > 0.0, "the handles follow the preview");
        assert_eq!(source(&view), before);
        press(&mut view, Key::Delete, false);
        press(&mut view, Key::D, true);
        assert_eq!(view.document.as_ref().unwrap().entities.len(), 1);
        press(&mut view, Key::Z, true);
        assert_eq!(shown_x(&mut view), 0.0, "Undo cancels the preview");
        send(&mut view, InputEvent::mouse(MouseButton::Left, false, to), to);
        assert_eq!(source(&view), before);

        send(&mut view, InputEvent::mouse(MouseButton::Left, true, from), from);
        send(&mut view, moved(), to);
        let changed = before.replace("(0, 0, -5)", "(4, 0, -5)");
        view.document.as_mut().unwrap().change_text(changed).unwrap();
        assert_eq!(shown_x(&mut view), 4.0, "the handles follow the document as soon as it changes");
        let empty = "scene 3d\n".to_owned();
        view.document.as_mut().unwrap().change_text(empty.clone()).unwrap();
        send(&mut view, moved(), to);
        send(&mut view, InputEvent::mouse(MouseButton::Left, false, to), to);
        assert_eq!(source(&view), empty);
    }

    #[test]
    fn alt_turns_the_view_also_from_a_handle() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Move;
        let source = view.document.as_ref().unwrap().source.clone();
        let eye = |view: &mut EngineWorkspaceView| view.view3d.get_mut().as_ref().unwrap().stage.camera.position;
        let left = |phase, at| InputEvent::Pointer(horizon_input::Pointer::mouse(phase, at, MouseButton::Left));
        let mut drag = |shift: bool| {
            let before = eye(&mut view);
            // Where the handle is now, because the drag before this one may have turned the view.
            let handle = view.view3d.get_mut().as_ref().unwrap().stage.camera.on_screen(Vec3::new(0.8, 0.0, -5.0), area.size());
            let from = area.min() + handle.unwrap();
            let to = from + Vec2::X * 60.0;
            for (phase, mouse) in [(Phase::Down, from), (Phase::Move, to), (Phase::Up, to)] {
                let modifiers = Modifiers { alt: true, shift, ..Modifiers::default() };
                let event = Event { time: 0.0, event: left(phase, mouse), modifiers, mouse };
                Widget::event(&mut view, &mut context(), &event);
            }
            (eye(&mut view) != before, view.document.as_ref().unwrap().source != source)
        };
        assert_eq!(drag(false), (true, false), "the view turns and nothing is copied");
        assert_eq!(drag(true), (false, true), "with Shift a copy goes along");
    }

    #[test]
    fn a_drag_with_alt_leaves_the_original() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        view.select(Some(0));
        view.viewport.tool = Tool::Move;
        let (before, count) = (view.document.as_ref().unwrap().source.clone(), view.document.as_ref().unwrap().entities.len());
        let handle = {
            let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
            area.min() + eye.on_screen(Vec3::new(0.8, 0.0, -5.0), area.size()).unwrap()
        };
        let to = {
            let eye = &view.view3d.get_mut().as_ref().unwrap().stage.camera;
            area.min() + eye.on_screen(Vec3::new(2.8, 0.0, -5.0), area.size()).unwrap()
        };
        assert!(view.grab_3d(handle, area, true));
        view.pull_3d(to, area, false, false);
        view.release_3d(true);
        let copy = view.selected().unwrap();
        let document = view.document.as_mut().unwrap();
        assert_eq!(document.entities.len(), count + 1);
        assert_ne!(copy, 0);
        let place = |index: usize| document.entities[index].place(&document.source).position;
        assert!(place(0).distance(Vec3::new(0.0, 0.0, -5.0)) < 1e-3, "{}", place(0));
        assert!(place(copy).distance(Vec3::new(2.0, 0.0, -5.0)) < 1e-3, "{}", place(copy));
        document.undo();
        assert_eq!(document.source, before);
    }

    #[test]
    fn a_dropped_model_appears_without_setup() {
        let root = std::env::temp_dir().join(format!("hex-model-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        // One triangle, written by hand.
        let bytes: Vec<u8> = [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 0.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(root.join("models/leaf.bin"), bytes).unwrap();
        let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"byteLength":36,"uri":"leaf.bin"}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,2,0]}]}"#;
        let file = root.join("models/leaf.gltf");
        std::fs::write(&file, text).unwrap();

        let mut view = view();
        view.project = Some(root.clone());
        view.spawn_3d(&file, None, Some(Vec3::X));
        let document = view.document.as_ref().unwrap();
        let index = view.selected().unwrap();
        assert_eq!(document.entities[index].name, "leaf");
        let mut seen = Viewport3D::new(Library3D::new(&root), Path::new("Test.scene.hor"));
        seen.read_now(document);
        assert!(seen.scene.problems.is_empty(), "{:?}", seen.scene.problems);
        let id = seen.scene.id_of(index).unwrap();
        let look = ViewRequest3D { camera: Some(seen.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
        let started = std::time::Instant::now();
        let (low, high) = loop {
            seen.stage.extractor.extract(&seen.scene.world, 1.0, std::slice::from_ref(&look));
            if let Some(bounds) = seen.stage.extractor.bounds(id) {
                break bounds;
            }
            assert!(started.elapsed().as_secs() < 20, "the model never came");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(low.distance(Vec3::X) < 0.05 && high.distance(Vec3::new(2.0, 2.0, 0.0)) < 0.05, "{low} {high}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_card_of_a_large_model_has_its_thumbnail_from_the_scene() {
        let root = std::env::temp_dir().join(format!("hex-cards-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        let bytes: Vec<u8> = [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 0.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(root.join("models/leaf.bin"), bytes).unwrap();
        let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"byteLength":36,"uri":"leaf.bin"}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,2,0]}]}"#;
        std::fs::write(root.join("models/leaf.gltf"), text).unwrap();
        std::fs::write(root.join("models/broken.gltf"), "nothing").unwrap();
        let large = root.join("models/large.gltf");
        std::fs::write(&large, text).unwrap();
        std::fs::File::create(root.join("models/large.bin")).unwrap().set_len(40 << 20).unwrap();

        let seen = Viewport3D::new(Library3D::new(&root), Path::new("Test.scene.hor"));
        let entity = |name: &str| format!("entity {name} {{ Mesh3D mesh {{ asset: \"models/{name}.gltf\" }} }}\n");
        let source = format!("scene 3d\n{}{}{}", entity("leaf"), entity("broken"), entity("large"));
        let document = Document::parse(root.join("Test.scene.hor"), source).unwrap();
        let mut news = Vec::new();
        let started = std::time::Instant::now();
        seen.library.models.borrow_mut().read(seen.library.scene.get(), &document);
        while seen.library.models.borrow_mut().poll(&mut news) {
            assert!(started.elapsed().as_secs() < 20, "{news:?}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // That of a small one has its thumbnail from the file, without a scene.
        let drawn: Vec<_> = news.iter().filter_map(|news| if let News::Picture(file, _) = news { Some(file) } else { None }).collect();
        assert_eq!(drawn, [&large], "{news:?}");
        assert!(news.iter().any(|news| matches!(news, News::Says(file, said) if *file == large && said == "1 triangle")), "{news:?}");
        let broken = root.join("models/broken.gltf");
        assert!(news.iter().any(|news| matches!(news, News::CannotShow(file, why) if *file == broken && why.contains("broken.gltf"))));
        assert!(news.iter().any(|news| matches!(news, News::Problem(why) if why.contains("models/broken.gltf"))), "{news:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_animation_is_for_a_character_and_no_entity_by_itself() {
        let root = std::env::temp_dir().join(format!("hex-animation-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("wave.gltf");
        std::fs::write(&file, r#"{"asset":{"version":"2.0"},"animations":[{}]}"#).unwrap();
        let mut view = view();
        view.project = Some(root.clone());
        view.dock_mut().set_files(Some(&root), vec![file.clone()]);
        let started = Instant::now();
        while view.dock_mut().poll_clips().1 {
            assert!(started.elapsed().as_secs() < 20, "the file is never read");
            std::thread::sleep(Duration::from_millis(2));
        }
        let before = view.document.as_ref().unwrap().source.clone();
        view.spawn_3d(&file, None, Some(Vec3::ZERO));
        view.drop_3d(file, Vec2::ZERO, Rect::new(0.0, 0.0, 100.0, 100.0), Modifiers::default());
        assert_eq!(view.document.as_ref().unwrap().source, before);
        let said = view.said().iter().filter(|line| line.contains("wave.gltf contains animation clips")).count();
        assert_eq!(said, 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_model_in_centimetres_is_noticed() {
        assert!(oddly_sized("Fox", Vec3::new(25.0, 79.0, 155.0)).unwrap().contains("Fox is 155 m in size"));
        assert!(oddly_sized("Bolt", Vec3::splat(0.018)).unwrap().contains("1.8 cm"));
        assert_eq!(oddly_sized("Figure", Vec3::new(0.6, 1.8, 0.4)), None);
        assert_eq!(oddly_sized("Nothing", Vec3::ZERO), None);
    }

    #[test]
    fn a_clip_from_another_file_is_seen_on_the_figure_and_leaves_no_trace() {
        let root = std::env::temp_dir().join(format!("hex-trial-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        let file = root.join(super::super::character::FIGURE_PLACE);
        std::fs::write(&file, super::super::character::plain_figure()).unwrap();
        // Its own clips serve as those of another file.
        let other = root.join("other.glb");
        std::fs::write(&other, super::super::character::plain_figure()).unwrap();
        let mut view = view();
        view.project = Some(root.clone());
        view.spawn_3d(&file, None, Some(Vec3::ZERO));
        let index = view.selected().unwrap();
        let mut seen = Viewport3D::new(Library3D::new(&root), Path::new("Test.scene.hor"));
        let document = view.document.as_mut().unwrap();
        let before = document.source.clone();
        seen.read_now(document);
        // Nobody is chosen, and there is only one figure. It has no animator yet, so it isn't known as one.
        assert_eq!(seen.whom_to_try(&[], document.entities.len()), None);
        let (whom, model) = seen.whom_to_try(&[index], document.entities.len()).unwrap();
        assert_eq!((whom, &*model), (index, super::super::character::FIGURE_PLACE));
        seen.trial = Some(clips::Trial::new(&root, other, model.clone(), index, "Figure".into()));
        let started = Instant::now();
        while seen.trial.as_mut().is_some_and(|trial| trial.poll().is_none() && trial.is_busy()) {
            assert!(started.elapsed().as_secs() < 60, "it takes for ever");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(seen.trial.as_ref().unwrap().wrong, None);
        seen.try_on(&[index]);
        let id = seen.figure_of(index, &model).unwrap();
        assert!(seen.scene.world.get::<Animator3D>(id).is_some() && seen.next_picture() == Some(ACTING));
        // Another entity is chosen, and the clip is gone.
        seen.try_on(&[index + 1]);
        assert!(seen.trial.is_none() && seen.tries.is_none());
        assert_eq!(document.source, before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_figure_plays_its_clip_while_it_is_chosen() {
        let root = std::env::temp_dir().join(format!("hex-figure-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        let file = root.join(super::super::character::FIGURE_PLACE);
        std::fs::write(&file, super::super::character::plain_figure()).unwrap();
        let mut view = view();
        view.project = Some(root.clone());
        view.spawn_3d(&file, None, Some(Vec3::ZERO));
        let index = view.selected().unwrap();
        let mut seen = Viewport3D::new(view.library_3d(&root), Path::new("Test.scene.hor"));
        let look = ViewRequest3D { camera: Some(seen.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
        let document = view.document.as_mut().unwrap();
        let name = document.entities[index].name.clone();
        seen.landing = Some(Landing { index, name, at: Vec3::ZERO, turn: Quat::IDENTITY });
        seen.read_now(document);
        seen.library.models.borrow_mut().read(seen.library.scene.get(), document);
        let started = Instant::now();
        while seen.landing.is_some() {
            seen.stage.extractor.extract(&seen.scene.world, 1.0, std::slice::from_ref(&look));
            let _ = seen.landed(document);
            assert!(started.elapsed().as_secs() < 60, "the figure never came");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // It breathes from the start, and one step back takes away both.
        let (whose, clip) = seen.idle.take().unwrap();
        assert_eq!((whose, &*clip), (index, "idle"));
        document.bring_component(index, "Animator3D", &[("clip", &document::quoted(&clip))], false).unwrap();
        seen.read_now(document);
        assert!(seen.scene.problems.is_empty(), "{:?}", seen.scene.problems);
        let id = seen.scene.id_of(index).unwrap();
        let time = |seen: &Viewport3D| seen.scene.world.get::<Animator3D>(id).unwrap().time();
        seen.act(&[index]);
        seen.acting.1 = 0.5;
        seen.act(&[index]);
        assert!(time(&seen) >= 0.5 && seen.next_picture() == Some(ACTING), "{}", time(&seen));
        seen.act(&[]);
        assert!(time(&seen) == 0.0 && seen.next_picture() != Some(ACTING));
        // With soft motion to tune it goes through what that is for, on the spot, and stands as before when somebody is through.
        document.bring_component(index, "SoftMotion3D", &[("amount", "1")], false).unwrap();
        seen.read_now(document);
        let place = seen.scene.world.spatial(id);
        for _ in 0..40 {
            seen.acting.2 = Instant::now() - Duration::from_millis(80);
            seen.act(&[index]);
        }
        assert!(seen.tuned.len() == 1 && seen.tuned[0].1.part() == TrialPart3D::Walk && seen.next_picture() == Some(ACTING));
        // A value that somebody pulls doesn't begin it anew.
        let soft = document.entities[index].components.iter().position(|part| part.kind == "SoftMotion3D");
        document.write_field(index, soft, "chest.amount", "2".into()).unwrap();
        seen.read_now(document);
        assert_eq!(seen.scene.world.get::<SoftMotion3D>(id).unwrap().chest.amount, 2.0);
        seen.act(&[index]);
        assert!(seen.tuned[0].1.part() == TrialPart3D::Walk);
        seen.act(&[]);
        assert!(seen.tuned.is_empty() && seen.scene.world.spatial(id) == place && time(&seen) == 0.0);
        seen.stage.wind.on = false;
        seen.act(&[index]);
        assert!(seen.acting.0.is_empty());

        // The inspector has the names of its clips, and of its bones for what hangs on one.
        document.create_3d(Some(index), "Hat", Some(("BoneAttachment3D", "")), Vec3::ZERO, None).unwrap();
        let hat = document.entities.iter().position(|node| node.name == "Hat").unwrap();
        let index = document.entities.iter().position(|node| node.component("Animator3D").is_some()).unwrap();
        let property = |id: usize, kind: &str, key: &str| super::super::inspector::Property {
            component: document.entities[id].components.iter().position(|part| part.kind == kind),
            kind: super::super::inspector::Kind::Text,
            ..super::super::inspector::Property::new(None, key, "")
        };
        let (clip, bone) = (property(index, "Animator3D", "clip"), property(hat, "BoneAttachment3D", "bone"));
        *view.view3d.borrow_mut() = Some(Box::new(seen));
        assert!(view.names_of_model(index, &clip).contains(&"crouch_walk".to_owned()));
        assert!(view.names_of_model(hat, &bone).contains(&"Head".to_owned()));
        assert!(view.names_of_model(hat, &clip).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_dropped_model_stands_on_the_surface() {
        let root = std::env::temp_dir().join(format!("hex-landing-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        // One triangle that reaches a metre below its origin.
        let bytes: Vec<u8> = [0.0_f32, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(root.join("models/low.bin"), bytes).unwrap();
        let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"byteLength":36,"uri":"low.bin"}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,-1,0],"max":[1,1,0]}]}"#;
        let file = root.join("models/low.gltf");
        std::fs::write(&file, text).unwrap();

        let mut view = view();
        view.project = Some(root.clone());
        view.spawn_3d(&file, None, Some(Vec3::Y * 2.0));
        let index = view.selected().unwrap();
        let document = view.document.as_ref().unwrap();
        let mut seen = Viewport3D::new(Library3D::new(&root), Path::new("Test.scene.hor"));
        seen.landing = Some(Landing { index, name: "low".into(), at: Vec3::Y * 2.0, turn: Quat::IDENTITY });
        seen.read_now(document);
        let look = ViewRequest3D { camera: Some(seen.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
        let started = std::time::Instant::now();
        let at = loop {
            seen.stage.extractor.extract(&seen.scene.world, 1.0, std::slice::from_ref(&look));
            if let Some((_, at)) = seen.landed(document) {
                break at;
            }
            assert!(started.elapsed().as_secs() < 20, "the model never came");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(at.position.distance(Vec3::Y * 3.0) < 0.05, "{}", at.position);
        assert!(seen.landing.is_none());

        // On a wall that looks along x it stands out from it, and reaches it with its lower end.
        let turn = standing(Vec3::X, true);
        assert!(standing(Vec3::X, false) == Quat::IDENTITY);
        seen.landing = Some(Landing { index, name: "low".into(), at: Vec3::Y * 2.0, turn });
        let (_, wall) = seen.landed(document).unwrap();
        assert!(wall.position.distance(Vec3::new(1.0, 2.0, 0.0)) < 0.05, "{}", wall.position);
        assert!((wall.turn() * Vec3::Y).distance(Vec3::X) < 1e-3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_is_held_over_the_view_shows_its_spot() {
        let mut view = view();
        let area = view.layout(BOUNDS).view;
        let (at, held) = (area.center(), Modifiers::default());
        let asks = |view: &mut EngineWorkspaceView| {
            let view = view.view3d.get_mut().as_mut().unwrap();
            view.follow(area);
            view.carried.as_ref().map(|carried| (carried.asked.is_some(), carried.next.is_some()))
        };
        view.carry_3d(Some(Path::new("models/chair.glb")), at, area, held);
        assert_eq!(asks(&mut view), Some((true, false)));
        // The next place waits until there is an answer about the last one.
        view.carry_3d(Some(Path::new("models/chair.glb")), at + Vec2::ONE, area, held);
        assert_eq!(asks(&mut view), Some((true, true)));
        view.carry_3d(Some(Path::new("models/chair.glb")), area.min() - Vec2::ONE, area, held);
        assert_eq!(asks(&mut view), None);
        view.carry_3d(Some(Path::new("sounds/step.wav")), at, area, held);
        assert_eq!(asks(&mut view), None);
    }

    #[test]
    fn every_starting_point_can_be_read() {
        let mut view = view();
        for (_, hit) in view.block_menu() {
            let Hit::Create(Some(name)) = hit else { continue };
            if name == KIT_ENTRY { continue; }
            if name.starts_with("Tube: ") {
                view.select(None);
            }
            assert!(matches!(name.as_str(), PLAYER | super::super::character::woman::ENTRY) || view.create_blocks(&name), "{name}");
        }
        let document = view.document.as_ref().unwrap();
        let mut world = DocumentWorld3D::new(Path::new("."));
        world.read(document);
        assert!(world.problems.is_empty(), "{:?}", world.problems);
        // A scene has one weather. The floor plan adds one house.
        assert_eq!(document.entities.iter().filter(|node| node.parent.is_none()).count(), 37);
        assert!(document.entities.iter().any(|node| node.component("FloorPlan3D").is_some()));
    }

    /// The entity stands on the surface, and one pulls at what lies below it.
    #[test]
    fn a_lake_is_pulled_larger_like_a_block() {
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), "scene 3d\n".into()).unwrap());
        assert!(view.create_blocks("Water: Pool"));
        let (index, document) = (view.selected.unwrap(), view.document.as_ref().unwrap());
        let view3d = view.view3d.borrow();
        let (middle, half) = view3d.as_ref().unwrap().stand(document, index).block.unwrap();
        assert_eq!(half, Vec3::new(4.0, 0.75, 2.0));
        let surface = document.world3(index).translation.y;
        assert!((middle.translation.y - (surface - 0.75)).abs() < 1e-5);
        assert_eq!(view.chosen_cuts(view3d.as_ref().unwrap()).len(), 1, "it has an outline");
    }

    #[test]
    fn a_new_player_leaves_the_scene_in_front() {
        let root = std::env::temp_dir().join(format!("hex-player-in-scene-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let project = "project {\n  name: \"Mine\",\n  namespace: Mine.Game,\n  layers: [world],\n}\n";
        std::fs::write(root.join("project.hor"), project).unwrap();
        let mut view = view();
        view.project = Some(root.clone());
        view.document = Some(Document::parse(root.join("Test.scene.hor"), "scene 3d\n".into()).unwrap());
        view.add_character();
        assert!(view.files_to_open.is_empty(), "Ctrl+S would mean the script and the scene would stay unsaved");
        let said = view.said().iter().any(|line| line.contains("Player script: scripts/PlayerController.hor."));
        assert!(said && root.join("scripts/PlayerController.hor").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_new_room_stands_on_the_ground_when_the_view_looks_straight_on() {
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), "scene 3d\n".into()).unwrap());
        view.view3d.get_mut().as_mut().unwrap().stage.camera = ViewCamera::towards(Vec3::new(0.0, 1.7, 8.0), Vec3::new(0.0, 1.7, 0.0));
        assert!(view.create_blocks("Block: Room"));
        let document = view.document.as_ref().unwrap();
        assert_eq!(document.world3(view.selected.unwrap()).translation.y, 1.5, "half of its height");
    }

    #[test]
    fn a_new_block_stands_beside_the_one_before() {
        // The floor is thick enough to reach into them all, and moves none of them.
        let source = "scene 3d\nentity Floor {\n  PrototypeBlock3D block {\n    size: (80, 0.2, 80)\n  }\n}\n";
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        view.view3d.get_mut().as_mut().unwrap().scene.read(view.document.as_ref().unwrap());
        let free = view.new_spot(true).at;
        let mut places = Vec::new();
        for name in ["Block: Box", "Block: Box", "Block: Pillar", "Block: Stairs"] {
            assert!(view.create_blocks(name), "{name}");
            let document = view.document.as_ref().unwrap();
            view.view3d.get_mut().as_mut().unwrap().scene.read(document);
            places.push(document.world3(view.selected.unwrap()).translation);
        }
        let view3d = view.view3d.get_mut().as_ref().unwrap();
        assert_eq!((places[0].x, places[0].z), (free.x, free.z), "{places:?}");
        let boxes: Vec<(Vec3, Vec3)> = (view3d.scene.world.query::<PrototypeBlock3D>())
            .filter(|(_, block)| block.size.x < 80.0)
            .map(|(id, block)| {
                let place = view3d.scene.world.world_matrix(id).unwrap();
                let points = block.spec().mesh().positions.into_iter().map(|point| place.transform_point3(point));
                join(points.map(|point| (point, point))).unwrap()
            })
            .collect();
        assert_eq!(boxes.len(), 4);
        for (index, one) in boxes.iter().enumerate() {
            for other in &boxes[..index] {
                let meets = (one.0 + 1e-3).cmplt(other.1).all() && (one.1 - 1e-3).cmpgt(other.0).all();
                assert!(!meets, "{one:?} {other:?}");
            }
        }
    }

    #[test]
    fn a_cut_goes_into_the_chosen_block() {
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), "scene 3d\n".into()).unwrap());
        assert!(view.create_blocks("Block: Room"));
        let room = view.selected;
        assert!(view.create_blocks("Block: Cut"));
        // With the first cut chosen the second one goes into the room as well.
        assert!(view.create_blocks("Block: Cut"));
        let document = view.document.as_ref().unwrap();
        let cuts: Vec<_> = document.entities.iter().filter(|node| node.name.starts_with("Cut")).collect();
        assert_eq!(cuts.iter().map(|cut| (&*cut.name, cut.parent)).collect::<Vec<_>>(), [("Cut", room), ("Cut2", room)]);
        assert_eq!(view.selected.map(|index| &*document.entities[index].name), Some("Cut2"));

        // It really takes something away, in the wall and not in the air of the room.
        let mut scene = DocumentWorld3D::new(Path::new("."));
        scene.read(document);
        assert!(scene.problems.is_empty(), "{:?}", scene.problems);
        let place = scene.world.get::<PrototypeBlock3D>(scene.id_of(room.unwrap()).unwrap()).unwrap().spec().size;
        let cut = document.world3(document.entities.iter().position(|node| node.name == "Cut").unwrap()).translation;
        let home = document.world3(room.unwrap()).translation;
        assert_eq!((cut - home).z, place[2] * 0.5);

        // It is chosen and can be seen, which the room isn't by these lines.
        let view3d = view.view3d.borrow();
        let boxes = view.chosen_cuts(view3d.as_ref().unwrap());
        assert_eq!(boxes.iter().map(|cut| cut.1 * 2.0).collect::<Vec<_>>(), [Vec3::new(1.2, 2.2, 1.0)]);
        let sight = ViewCamera::towards(Vec3::ONE * 30.0, Vec3::ZERO).sight(Rect::new(0.0, 0.0, 1280.0, 720.0));
        let edges: Shapes = [gizmos3d::edges(boxes[0], &horizon_ui::Theme::default()).of(1)].into_iter().collect();
        assert_eq!(edges.under(&sight, sight.on_screen(boxes[0].0.translation.into()).unwrap()), [1]);
        drop(view3d);
        view.select(room);
        assert!(view.chosen_cuts(view.view3d.borrow().as_ref().unwrap()).is_empty());

        // Without a block to cut it stands alone and says what is missing.
        view.document = Some(Document::parse("Test.scene.hor".into(), "scene 3d\n".into()).unwrap());
        view.selected = None;
        assert!(view.create_blocks("Block: Cut"));
        assert_eq!(view.document.as_ref().unwrap().entities[0].parent, None);
        assert!(view.said().last().is_some_and(|line| line.contains("Drag it onto a block")));
    }

    #[test]
    fn adding_a_path_or_road_selects_its_point_tool() {
        for kind in [path3d::PATH, super::super::ways::ROAD] {
            let mut view = view();
            view.document = Some(Document::parse("Test.scene.hor".into(), "scene 3d\n".into()).unwrap());
            view.viewport.tool = Tool::Move;
            view.create_3d(None, Some(kind), None, Some(Vec3::ZERO));
            assert!(view.chosen_path().is_some(), "{kind}: {:?}", view.selected());

            if kind == path3d::PATH {
                view.viewport.tool = Tool::Move;
                view.add_component(super::super::ways::ROAD);
                assert!(view.chosen_path().is_some());
            }
        }
    }

    #[test]
    fn a_lamp_added_to_a_block_is_not_inside_it() {
        let mut view = view();
        let source = "scene 3d\nentity Floor {\n    position: (4, -1, 0),\n    PrototypeBlock3D block { size: (30, 2, 30) },\n}\n\
                      entity Group {\n    position: (4, 1, 0),\n}\n";
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        // A lamp 2.5 m above the floor is clear of heads and doors, which one at 2 m wasn't.
        let above = view.new_spot(false).at + Vec3::Y * 2.5;
        let on_the_group = Vec3::new(4.0, 1.0, 0.0);
        for (parent, kind, wanted) in [(Some("Floor"), "OmniLight3D", above), (None, "SpotLight3D", above), (Some("Group"), "OmniLight3D", on_the_group)] {
            let entities = &view.document.as_ref().unwrap().entities;
            let had = entities.len();
            let parent = parent.and_then(|name| entities.iter().position(|node| node.name == name));
            view.create_3d(parent, Some(kind), None, None);
            let document = view.document.as_ref().unwrap();
            assert_eq!(document.entities.len(), had + 1);
            let made = view.selected.expect("the lamp is picked");
            let at = document.world3(made).translation;
            assert!((Vec3::from(at) - wanted).length() < 0.02, "{kind} {at} instead of {wanted}");
        }
    }

    #[test]
    fn every_block_is_whole_and_stands_on_the_ground() {
        let shapes = blockout::SHAPES.iter().map(|(name, ..)| format!("Block: {name}"));
        let seeds = blockout::SEEDS.iter().map(|seed| format!("Blockout: {}", seed.name));
        for name in shapes.chain(seeds) {
            let mut view = view();
            view.document = Some(Document::parse("Test.scene.hor".into(), "scene 3d\n".into()).unwrap());
            let ground = view.new_spot(false).at.y;
            assert!(view.create_blocks(&name), "{name}");
            let mut scene = DocumentWorld3D::new(Path::new("."));
            scene.read(view.document.as_ref().unwrap());
            let mut lowest = f32::MAX;
            for (id, block) in scene.world.query::<PrototypeBlock3D>() {
                let spec = block.spec();
                horizon::blockout3d::shape::check(&spec).unwrap_or_else(|error| panic!("{name}: {error}"));
                let place = scene.world.world_matrix(id).unwrap();
                let points = spec.mesh().positions.into_iter().map(|point| place.transform_point3(point).y - ground);
                let low = points.fold(f32::MAX, f32::min);
                // The top of a floor is the ground of a starting point.
                let floats = matches!(block.shape, BlockKind3D::Pillar | BlockKind3D::LinearStairs | BlockKind3D::WindowWall);
                let floats = floats && low.abs() > 1e-3;
                assert!(!floats, "{name}: {low}");
                lowest = lowest.min(low);
            }
            let foot = if name.starts_with("Block:") { 0.0 } else { -0.2 };
            assert!((lowest - foot).abs() < 1e-3, "{name}: {lowest}");
        }
    }

    #[test]
    fn a_scene_opens_where_its_game_looks_from() {
        let source = "scene 3d\nentity Player {\n  position: (0, 1, 0),\n  SpringArm3D arm {\n    length: 4\n  },\n  entity Eyes {\n    Camera3D camera {\n      active: true\n    }\n  }\n}\n";
        let document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        let mut view = Viewport3D::new(Library3D::new(Path::new(".")), Path::new("Test.scene.hor"));
        view.scene.read(&document);
        assert!(view.scene.problems.is_empty(), "{:?}", view.scene.problems);
        // No mesh was asked for yet.
        view.stage.look_as_the_game(&view.scene.world);
        assert!(view.stage.camera.position.distance(Vec3::new(0.0, 1.0, 4.0)) < 1e-3, "{}", view.stage.camera.position);
        assert!(view.stage.camera.ahead().distance(Vec3::NEG_Z) < 1e-3);

        // Whoever has flown on meanwhile stays there.
        view.stage.camera.position = Vec3::splat(9.0);
        view.stage.look_as_the_game(&view.scene.world);
        assert!(!view.stage.look_at_all(&view.scene.world, BOUNDS.size()));
        assert_eq!(view.stage.camera.position, Vec3::splat(9.0));
    }

    #[test]
    fn a_new_light_is_right_at_once_and_then_the_exposure_takes_its_time_again() {
        let source = |hours: f32| format!("scene 3d\nentity Sky {{\n  Environment3D environment {{\n    time_of_day: {hours},\n  }},\n}}\n");
        let mut view = Viewport3D::new(Library3D::new(Path::new(".")), Path::new("Test.scene.hor"));
        let look = ViewRequest3D { camera: Some(view.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
        let mut is_covered = |hours: f32, now: Instant| {
            view.scene.read(&Document::parse("Test.scene.hor".into(), source(hours)).unwrap());
            assert!(view.scene.problems.is_empty(), "{:?}", view.scene.problems);
            view.get_used_to_the_light(now);
            view.stage.extractor.extract(&view.scene.world, 1.0, std::slice::from_ref(&look)).views[0].covered
        };
        let start = Instant::now();
        let later = |seconds: f32| start + Duration::from_secs_f32(seconds);
        assert!(is_covered(12.0, start) && is_covered(12.0, later(0.4)));
        assert!(!is_covered(12.0, later(0.6)) && !is_covered(12.0, later(9.0)));
        assert!(is_covered(1.0, later(9.1)) && is_covered(1.0, later(9.5)) && !is_covered(1.0, later(9.7)));
    }

    #[test]
    fn the_view_goes_on_as_long_as_something_sways() {
        let root = std::env::temp_dir().join(format!("hex-wind-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("tree.obj"), "v 0 0 0\nv 1 0 0\nv 0 2 0\nv 1 2 0\nf 1 2 3\nf 2 4 3\n").unwrap();
        for (wind, strength, goes_on) in [("tree", 0.5, true), ("tree", 0.0, false), ("none", 0.5, false)] {
            let source = format!("scene 3d\nentity Sky {{\n  Environment3D environment {{\n    wind: {{ strength: {strength} }},\n  }},\n}}\nentity Tree {{\n  Mesh3D mesh {{\n    asset: \"tree.obj\",\n    wind: {wind}\n  }}\n}}\n");
            let document = Document::parse("Test.scene.hor".into(), source).unwrap();
            let mut view = Viewport3D::new(Library3D::new(&root), Path::new("Test.scene.hor"));
            view.scene.read(&document);
            assert!(view.scene.problems.is_empty(), "{:?}", view.scene.problems);
            let look = ViewRequest3D { camera: Some(view.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
            let until = Instant::now() + std::time::Duration::from_secs(20);
            loop {
                view.stage.extractor.extract(&view.scene.world, 1.0, std::slice::from_ref(&look));
                if !view.stage.extractor.is_loading() {
                    break;
                }
                assert!(Instant::now() < until, "the tree never comes");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(view.next_picture(), goes_on.then_some(SWAYING), "{wind} {strength}");
            // Without the switch, and behind another window, it rests.
            for (on, in_front) in [(false, true), (true, false)] {
                (view.stage.wind.on, view.stage.wind.in_front) = (on, in_front);
                assert_eq!(view.next_picture(), None, "{wind} {strength}");
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_scene_without_a_camera_is_seen_whole_unless_somebody_moved() {
        let source = "scene 3d\nentity Wall {\n  position: (50, 0, 0),\n  PrototypeBlock3D block {\n    size: (4, 3, 0.2)\n  }\n}\n";
        let document = Document::parse("Test.scene.hor".into(), source.into()).unwrap();
        for moved in [false, true] {
            let mut view = Viewport3D::new(Library3D::new(Path::new(".")), Path::new("Test.scene.hor"));
            view.scene.read(&document);
            let look = ViewRequest3D { camera: Some(view.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
            // The wall is cooked on another thread.
            let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                view.stage.extractor.extract(&view.scene.world, 1.0, std::slice::from_ref(&look));
                if !view.stage.extractor.is_loading() {
                    break;
                }
                assert!(std::time::Instant::now() < until, "the wall never comes");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            view.stage.look_as_the_game(&view.scene.world);
            assert_eq!(view.stage.camera, ViewCamera::default());
            if moved {
                view.stage.camera.look(Vec2::ONE);
            }
            assert_eq!(view.stage.look_at_all(&view.scene.world, BOUNDS.size()), !moved);
            assert_eq!(view.stage.camera.position.distance(Vec3::X * 50.0) < 10.0, !moved, "{}", view.stage.camera.position);
        }
    }

    #[test]
    fn grass_grows_in_the_view_and_a_stroke_is_one_step() {
        let source = "scene 3d\nentity Ground {\n  position: (0, -0.5, 0),\n  PrototypeBlock3D block {\n    size: (20, 1, 20)\n  }\n}\nentity Meadow {\n  PlantField3D grass {\n    size: (16, 4, 16)\n  }\n}\n";
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        view.viewport.tool = Tool::Rect;
        view.select(Some(1));
        // What the view does with each picture, without a window.
        let show = |view: &mut EngineWorkspaceView| {
            let document = view.document.as_ref().unwrap();
            let held = view.view3d.get_mut().as_mut().unwrap();
            held.read_now(document);
            let look = ViewRequest3D { camera: Some(held.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
            let mut changed = true;
            for _ in 0..50 {
                let grass = held.stage.extractor.extract(&held.scene.world, 1.0, std::slice::from_ref(&look)).grass.clone();
                if !grass3d::grow(&mut held.scene, held.stage.extractor.grass(), changed, |_| {}) {
                    return grass;
                }
                changed = false;
            }
            panic!("it never ends");
        };
        let full = |grass: &[horizon::render3d::grass::GrassField]| {
            assert_eq!(grass.len(), 1);
            grass[0].samples.iter().filter(|sample| *sample >> 16 & 255 == 255).count()
        };
        let before = full(&show(&mut view));
        assert_eq!(before, 33 * 33);

        let area = view.layout(BOUNDS).view;
        let held = view.view3d.get_mut().as_mut().unwrap();
        held.stage.camera = ViewCamera::towards(Vec3::new(0.0, 12.0, 8.0), Vec3::ZERO);
        let (from, to) = (area.center(), area.center() + Vec2::new(90.0, 0.0));
        let ctrl = Modifiers { control: true, super_key: true, ..Modifiers::default() };
        for event in [
            InputEvent::mouse(MouseButton::Left, true, from),
            InputEvent::Pointer(horizon_input::Pointer::mouse(Phase::Move, to, MouseButton::Left)),
            InputEvent::mouse(MouseButton::Left, false, to),
        ] {
            let event = Event { time: 0.0, event, modifiers: ctrl, mouse: to };
            Widget::event(&mut view, &mut context(), &event);
        }
        assert!(view.document.as_ref().unwrap().source.contains("painted: \""));
        let after = full(&show(&mut view));
        assert!(after < before - 20, "{after} of {before}");
        view.document.as_mut().unwrap().undo();
        assert_eq!(view.document.as_ref().unwrap().source, source);
        assert_eq!(full(&show(&mut view)), before);
    }

    /// The files of a terrain are read on another thread, and the viewport is there before them. Nobody has to change anything
    /// for the grass to come, also when the scene was left before it was all there and is opened again.
    #[test]
    fn grass_is_there_after_a_scene_with_land_is_opened() {
        let root = std::env::temp_dir().join(format!("hex-meadow-{}", std::process::id()));
        std::fs::create_dir_all(root.join("terrain/Meadow")).unwrap();
        let tile = horizon::terrain::write_tile(&[1.0; (horizon::terrain::TILE * horizon::terrain::TILE) as usize]).unwrap();
        for name in ["-1_-1", "-1_0", "0_-1", "0_0"] {
            std::fs::write(root.join(format!("terrain/Meadow/{name}.exr")), &tile).unwrap();
        }
        let grass = "PlantField3D grass { size: (16, 4, 16) },\n}\n";
        let land = format!("scene 3d\n\nentity Land {{\n    Terrain3D ground {{ size: (64, 64), heights: \"terrain/Meadow\" }},\n    {grass}");
        let yard = format!("scene 3d\n\nentity Yard {{\n    PrototypeBlock3D block {{ size: (8, 1, 8) }},\n    {grass}");
        let mut view = view();
        let read = |name: &str, source: &str| Document::parse(name.into(), source.into()).unwrap();
        let draw = |view: &mut EngineWorkspaceView| {
            let mut frame = Frame::default();
            view.draw_3d(None, &mut frame);
            let grass = &frame.world3d.as_ref().expect("a viewport is drawn").grass;
            grass.iter().flat_map(|field| field.samples.iter()).filter(|sample| *sample >> 16 & 255 == 255).count()
        };
        // It is given a moment once nothing is on its way any more, because the last thing to come may need another frame.
        let grown = |view: &mut EngineWorkspaceView| {
            let (started, mut after, mut grown) = (Instant::now(), 0, 0);
            while after < 20 {
                grown = draw(view);
                after += i32::from(!view.view3d.borrow().as_ref().unwrap().stage.extractor.is_loading());
                assert!(started.elapsed().as_secs() < 20, "the heights never came");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            grown
        };
        view.document = Some(read("Land.scene.hor", &land));
        open_3d(&mut view, &root);
        view.view_area.set(BOUNDS);
        draw(&mut view);
        // A tab keeps its document while another one is on show.
        let left = view.document.replace(read("Yard.scene.hor", &yard));
        assert!(grown(&mut view) > 0, "there is a lawn in the yard");
        view.document = left;
        assert_eq!(grown(&mut view), 33 * 33, "opened again");
        view.document = Some(read("Meadow.scene.hor", &land));
        assert_eq!(grown(&mut view), 33 * 33, "opened for the first time");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn building_kit_and_cut_leave_each_others_tools() {
        switches_cut(EngineWorkspaceView::begin_kit, |view| view.kit.is_some(), false);
    }

    #[test]
    fn replace_with_art_and_cut_leave_each_others_tools() {
        switches_cut(EngineWorkspaceView::begin_art, |view| view.art.is_some(), false);
    }

    #[test]
    fn edit_shape_and_cut_leave_each_others_tools() {
        switches_cut(EngineWorkspaceView::edit_shape, |view| view.shape_lines().is_some(), false);
    }

    #[test]
    fn floor_plan_and_cut_leave_each_others_tools() {
        switches_cut(
            |view| {
                view.follow_plan();
                view.press_plan(tool_panel::Part::Pick(plan::MODE, 0));
            },
            |view| view.plan.as_ref().is_some_and(|panel| panel.corner_height().is_none()),
            true,
        );
    }

    fn switches_cut(open: fn(&mut EngineWorkspaceView), active: fn(&Viewport3D) -> bool, plan: bool) {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let extra = if plan { ", FloorPlan3D plan {}" } else { "" };
        let scene = root.join("Wall.scene.hor");
        let text = format!("scene 3d\nentity Wall {{ PrototypeBlock3D block {{ size: (2, 2, 2) }}{extra} }}\n");
        std::fs::write(&scene, &text).unwrap();
        let mut view = view();
        view.project = Some(root.to_owned());
        view.document = Some(Document::parse(scene, text).unwrap());
        open_3d(&mut view, root);
        view.select(Some(0));
        let cut = |view: &Viewport3D| view.breaking.as_ref().is_some_and(breaking::Breaking::region_is_open);

        open(&mut view);
        assert!(active(view.view3d.get_mut().as_deref().unwrap()));
        view.begin_region();
        view.finish_saves().unwrap();
        let shown = view.view3d.get_mut().as_deref().unwrap();
        assert!(cut(shown));
        assert!(!active(shown));

        open(&mut view);
        let shown = view.view3d.get_mut().as_deref().unwrap();
        assert!(!cut(shown));
        assert!(active(shown));
        view.finish_saves().unwrap();
    }

    #[test]
    fn the_view_draws_and_paints_growth_on_an_imported_model() {
        save_growth_strokes(true);
    }

    #[test]
    fn a_new_growth_file_keeps_both_strokes_and_recovers_unsaved_paint() {
        save_growth_strokes(false);
    }

    fn save_growth_strokes(existing: bool) {
        use horizon::components3d::{GrowthFile3D, LookFiles3D};
        use horizon::surface::{Brush as SurfaceBrush, Cells, Paint as SurfacePaint, Patch};

        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let side = |z| [Vec3::new(-2.0, 0.0, z), Vec3::new(2.0, 0.0, z), Vec3::new(0.0, 4.0, z)];
        let [a, b] = [side(0.2), side(-0.2)];
        let points = a.into_iter().chain(b.into_iter().rev()).collect::<Vec<_>>();
        let mesh: Vec<_> = points.iter().flat_map(|p| p.to_array()).flat_map(f32::to_le_bytes).collect();
        std::fs::write(root.join("wall.bin"), &mesh).unwrap();
        std::fs::write(root.join("wall.gltf"), r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
            "nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "buffers":[{"byteLength":72,"uri":"wall.bin"}],"bufferViews":[{"buffer":0,"byteLength":72}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":6,"type":"VEC3","min":[-2,0,-0.2],"max":[2,4,0.2]}]}"#).unwrap();

        let at = Vec3::new(0.05, 1.05, 0.2);
        let cells = Cells::new(&points, &[[0, 1, 2], [3, 4, 5]], 0.125);
        let mut moss = SurfacePaint::default();
        let brush = SurfaceBrush { radius: 0.6, strength: 1.0, ..SurfaceBrush::default() };
        assert!(moss.dab(&cells.reach(at, Vec3::Z, brush.radius), &brush, &mut Patch::default()));
        let paint = GrowthFile3D { size: cells.size(), kinds: BTreeMap::from([("moss".into(), Arc::new(moss))]) };
        let sidecar = root.join("wall.growth");
        if existing {
            std::fs::write(&sidecar, paint.bytes()).unwrap();
        }

        let source = r#"scene 3d
entity Wall {
    Mesh3D wall { asset: "wall.gltf" },
    Growth3D moss { amount: 0, painted: "wall.growth#moss" },
}
"#;
        let mut view = view();
        let scene = root.join("Wall.scene.hor");
        std::fs::write(&scene, source).unwrap();
        view.set_workspace_data(Some(root.to_owned()), None);
        view.document = Some(Document::parse(scene.clone(), source.into()).unwrap());
        if existing {
            let document = view.document.as_mut().unwrap();
            document.preview_field(0, None, "position", "(0, 0, 0)".into()).unwrap();
            assert!(document.source.contains("position:"));
            document.finish_edit(source.into());
        }
        open_3d(&mut view, root);
        view.view_area.set(BOUNDS);
        let draw = |view: &EngineWorkspaceView| {
            let mut frame = Frame { scale_factor: 1.0, ..Frame::default() };
            view.draw_3d(None, &mut frame);
            frame
        };
        let cover = |frame: &Frame, at| {
            let picture = frame.world3d.as_ref().expect("the edited scene is drawn");
            picture.growths.iter().flat_map(|set| set.kinds.iter().map(move |kind| kind.cover.at(at, set.size))).fold(0.0, f32::max)
        };
        let wait_for = |view: &EngineWorkspaceView, at, there: bool| {
            let until = Instant::now() + Duration::from_secs(20);
            loop {
                let frame = draw(view);
                if (cover(&frame, at) > 0.3) == there {
                    break;
                }
                assert!(frame.wake_after.is_some(), "growth still needs a frame");
                assert!(Instant::now() < until, "the surface cover did not update");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for(&view, at, existing);

        let front = Vec3::new(-0.85, 1.0, 0.2);
        let back = Vec3::new(front.x, front.y, -0.2);
        let other = Vec3::new(0.95, 1.0, 0.2);
        view.select(Some(0));
        view.press_3d(Chip::Growth);
        let point = BOUNDS.center();
        let begin = |view: &mut EngineWorkspaceView, hit: Vec3| {
            view.view3d.get_mut().as_mut().unwrap().stage.camera = ViewCamera::towards(hit + Vec3::Z * 4.0, hit);
            let until = Instant::now() + Duration::from_secs(20);
            loop {
                draw(view);
                if view.begin_growth(point, BOUNDS, false, false) {
                    break;
                }
                assert!(Instant::now() < until, "the brush never came to the model");
                std::thread::sleep(Duration::from_millis(5));
            }
            view.paint_growth(point + Vec2::X * 12.0, BOUNDS);
        };

        if existing {
            begin(&mut view, front);
            assert!(view.end_growth(false));
            assert!(view.document.as_ref().unwrap().growth.get("wall.growth").is_none());
            let externally_cleared = crate::engine::growth_paint::empty(cells.size()).bytes();
            std::fs::write(&sidecar, externally_cleared).unwrap();
            assert!(!view.begin_growth(point, BOUNDS, false, false), "the first stroke must never start on the library's earlier version");
            wait_for(&view, at, false);
            std::fs::write(&sidecar, paint.bytes()).unwrap();
            view.growth_files_changed(std::slice::from_ref(&sidecar));
            wait_for(&view, at, true);
        }
        begin(&mut view, front);
        assert_eq!(view.document.as_ref().unwrap().steps(), [existing, false]);
        assert!(view.end_growth(true));
        wait_for(&view, front, true);
        assert_eq!(cover(&draw(&view), back), 0.0, "the back of the wall stays bare");
        assert!(view.document.as_ref().unwrap().dirty());
        assert_eq!(
            view.document.as_ref().unwrap().last_own_step().unwrap().ground,
            ["changed: Wall, painted or erased growth in wall.growth"],
        );

        let document = view.document.as_mut().unwrap();
        document.undo();
        assert_eq!(document.steps(), [existing, true]);
        wait_for(&view, front, false);
        view.document.as_mut().unwrap().redo();
        wait_for(&view, front, true);

        assert!(view.save_unsaved_documents().is_ok());
        assert!(!view.document.as_ref().unwrap().dirty());
        let after_first = GrowthFile3D::read(&std::fs::read(&sidecar).unwrap()).unwrap();
        assert_ne!(after_first, paint);
        assert!(cover(&draw(&view), front) > 0.3, "the first stroke shows immediately after save");

        if !existing {
            begin(&mut view, other);
            view.view3d.get_mut().as_mut().unwrap().take_hold(Hold::Growth, point);
            send(&mut view, InputEvent::key(Key::Escape, true), point);
            assert!(!view.drags_3d());
            assert!(!view.document.as_ref().unwrap().dirty());
            wait_for(&view, other, false);
        }

        begin(&mut view, other);
        assert!(view.end_growth(true));
        wait_for(&view, other, true);
        assert!(cover(&draw(&view), front) > 0.3);

        if !existing {
            // A new Hex recovers the second, unsaved stroke together with the one already on disk.
            let until = Instant::now() + Duration::from_secs(20);
            while view.copy_strokes() {
                assert!(Instant::now() < until, "the recovery copy never arrived");
                std::thread::sleep(Duration::from_millis(5));
            }
            let (scene, _, copy) = view.unsaved_texts().next().map(|(path, state, text)| (path.to_owned(), state, text.into_owned())).unwrap();
            let mut next = view_for_growth_recovery(root);
            assert_eq!(next.take_back(&scene, &copy), Ok(true));
            wait_for(&next, other, true);
            assert!(cover(&draw(&next), front) > 0.3);
            assert!(next.document.as_ref().unwrap().dirty());
        }

        assert!(view.save_unsaved_documents().is_ok());
        let reopened = GrowthFile3D::read(&std::fs::read(&sidecar).unwrap()).unwrap();
        let value = |file: &GrowthFile3D, at: Vec3| {
            file.kinds["moss"].more((at.with_z(at.z - 0.001) / file.size).floor().as_ivec3())
        };
        assert!(value(&reopened, front) > 0.3 && value(&reopened, other) > 0.3);
        assert!(cover(&draw(&view), front) > 0.3 && cover(&draw(&view), other) > 0.3);
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            draw(&view);
            let shown = view.view3d.borrow();
            let look = shown.as_ref().unwrap().scene.world.resources.get::<LookFiles3D>();
            if look.and_then(|files| files.growth(&AssetPath::new("wall.growth"))).is_some_and(|loaded| **loaded == reopened) {
                break;
            }
            assert!(Instant::now() < until, "the library did not reload the saved growth file");
            std::thread::sleep(Duration::from_millis(5));
        }
        if existing {
            let saved = std::fs::read(&sidecar).unwrap();
            let before = cover(&draw(&view), front);
            let modified = |view: &mut EngineWorkspaceView, hit: Vec3, modifiers| {
                view.view3d.get_mut().as_mut().unwrap().stage.camera = ViewCamera::towards(hit + Vec3::Z * 4.0, hit);
                draw(view);
                let from = view.layout(BOUNDS).view.center();
                let to = from + Vec2::X * 12.0;
                for event in [
                    InputEvent::mouse(MouseButton::Left, true, from),
                    InputEvent::Pointer(horizon_input::Pointer::mouse(Phase::Move, to, MouseButton::Left)),
                    InputEvent::mouse(MouseButton::Left, false, to),
                ] {
                    let event = Event { time: 0.0, event, modifiers, mouse: to };
                    Widget::event(view, &mut context(), &event);
                }
                assert!(view.document.as_ref().unwrap().dirty());
            };
            let ctrl = Modifiers { control: true, super_key: true, ..Modifiers::default() };
            modified(&mut view, front, ctrl);
            assert!(cover(&draw(&view), front) < before, "Ctrl removes paint");
            view.history(false);
            // Undo updates the document paint and asks Growths3D to recompute the cover on a worker thread.
            let until = Instant::now() + Duration::from_secs(20);
            loop {
                let frame = draw(&view);
                if cover(&frame, front) == before {
                    break;
                }
                assert!(frame.wake_after.is_some(), "undoing growth paint still needs a frame");
                assert!(Instant::now() < until, "undone growth cover stayed at {} instead of {before}", cover(&frame, front));
                std::thread::sleep(Duration::from_millis(5));
            }

            let shift = Modifiers { shift: true, ..Modifiers::default() };
            modified(&mut view, front + Vec3::X * 0.35, shift);
            assert_ne!(**view.document.as_ref().unwrap().growth.get("wall.growth").unwrap(), reopened);
            view.history(false);
            assert_eq!(**view.document.as_ref().unwrap().growth.get("wall.growth").unwrap(), reopened);

            view.press_growth(tool_panel::Part::Press(growing::CLEAR));
            wait_for(&view, front, false);
            wait_for(&view, other, false);
            view.history(false);
            wait_for(&view, front, true);
            wait_for(&view, other, true);
            assert!(view.save_unsaved_documents().is_ok());
            assert_eq!(std::fs::read(&sidecar).unwrap(), saved);

            // No unsaved strokes are left when the file watcher sees a replacement.
            view.lister.start(super::super::listing::Listing::of(root));
            let external = paint.bytes();
            assert_ne!(external, saved);
            std::fs::write(&sidecar, &external).unwrap();
            assert!(!view.begin_growth(point, BOUNDS, false, false), "wait for the external paint to be read");
            let until = Instant::now() + Duration::from_secs(20);
            loop {
                let news = view.follow_folder();
                if !news.assets.is_empty() {
                    assert_eq!(news.assets, ["wall.growth"]);
                    break;
                }
                assert!(Instant::now() < until, "the watcher missed the new growth file");
                std::thread::sleep(Duration::from_millis(5));
            }
            wait_for(&view, at, true);
            wait_for(&view, front, false);
            wait_for(&view, other, false);
            assert!(!view.document.as_ref().unwrap().dirty());
            let said = |news: Vec<super::super::saves::SaveNews>| news.into_iter()
                .filter(|item| matches!(item, super::super::saves::SaveNews::GrowthReloaded(message) if message.contains("wall.growth")))
                .count();
            // The watcher may ask for the file once more after its paint is on screen. The message comes when that has been read.
            let mut messages = 0;
            loop {
                let (news, busy) = view.saves_tick();
                messages += said(news);
                if !busy {
                    break;
                }
                assert!(Instant::now() < until, "the new growth file is still being read");
                draw(&view);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(messages, 1);
            assert_eq!(said(view.saves_tick().0), 0);
            assert_eq!(view.document.as_ref().unwrap().steps(), [true, false]);
            view.history(false);
            assert_eq!(view.document.as_ref().unwrap().source, source);
            assert_eq!(view.document.as_ref().unwrap().steps(), [false, true]);
            assert!(view.save_unsaved_documents().is_ok());
            assert_eq!(std::fs::read(&sidecar).unwrap(), external);
            assert!(view.follow_folder().assets.is_empty());

            // The step was made before anything was selected, so Undo selects nothing. The brush is still open until the next
            // draw, and pressing Growth once more would close it.
            view.select(Some(0));
            assert!(view.view3d.get_mut().as_ref().unwrap().growing.is_some(), "Undo closed the brush");
            begin(&mut view, other);
            assert!(view.end_growth(true));
            wait_for(&view, other, true);
            let target = root.join("AnotherWall.scene.hor");
            assert!(view.save_as(&scene, &target));
            let document = view.document.as_ref().unwrap();
            assert_eq!(document.path, target);
            let shown = document.source.lines().find(|line| line.contains("painted:")).unwrap();
            let selector = shown.split('"').nth(1).unwrap();
            let (new_path, _) = horizon::components3d::painted_parts(selector);
            assert_ne!(new_path, "wall.growth");
            let copied = GrowthFile3D::read(&std::fs::read(root.join(new_path)).unwrap()).unwrap();
            assert!(value(&copied, other) > 0.3 && value(&copied, at) > 0.3);
            assert_eq!(std::fs::read(&sidecar).unwrap(), external);
        }
        assert_eq!(std::fs::read(root.join("wall.bin")).unwrap(), mesh);
    }

    fn view_for_growth_recovery(root: &Path) -> EngineWorkspaceView {
        let mut next = view();
        next.project = Some(root.to_owned());
        open_3d(&mut next, root);
        next.view_area.set(BOUNDS);
        next
    }

    /// A landscape has no collider until somebody gives it one. Things stand on it and snap to it all the same. Grass
    /// doesn't grow there in the game, so nothing is painted either.
    #[test]
    fn things_stand_on_a_model_without_a_collider_and_grass_waits_for_one() {
        let root = std::env::temp_dir().join(format!("hex-hill-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        let bytes: Vec<u8> =
            [-4.0_f32, 1.0, -4.0, -4.0, 1.0, 4.0, 4.0, 1.0, -4.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(root.join("models/hill.bin"), bytes).unwrap();
        let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"byteLength":36,"uri":"hill.bin"}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-4,1,-4],"max":[4,1,4]}]}"#;
        std::fs::write(root.join("models/hill.gltf"), text).unwrap();
        let hill = "scene 3d\nentity Hill {\n    Mesh3D mesh { asset: \"models/hill.gltf\" },\n    Terrain3D ground {},\n    \
                    PlantField3D grass { size: (8, 8, 8) },\n";
        let rest = "}\nentity Crate { position: (-2, 5, -2), PrototypeBlock3D block { size: (1, 1, 1) } }\n";
        let mut view = view();
        open_3d(&mut view, &root);
        let area = view.layout(BOUNDS).view;
        // What the view does with each picture, until the model is there.
        let show = |view: &mut EngineWorkspaceView, text: String| {
            view.document = Some(Document::parse("Test.scene.hor".into(), text).unwrap());
            view.select(Some(0));
            let (document, seen) = (view.document.as_ref().unwrap(), view.view3d.get_mut().as_mut().unwrap());
            seen.read_now(document);
            assert!(seen.scene.problems.is_empty(), "{:?}", seen.scene.problems);
            seen.library.models.borrow_mut().read(seen.library.scene.get(), document);
            seen.stage.camera = ViewCamera::towards(Vec3::new(-2.0, 9.0, 4.0), Vec3::new(-2.0, 1.0, -2.0));
            let look = ViewRequest3D { camera: Some(seen.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
            let started = Instant::now();
            loop {
                seen.stage.extractor.extract(&seen.scene.world, 1.0, std::slice::from_ref(&look));
                if !seen.library.models.borrow_mut().poll(&mut vec![]) && !seen.stage.extractor.is_loading() {
                    break;
                }
                assert!(started.elapsed().as_secs() < 20, "the model never came");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let library = seen.library.clone();
            let provide = |world: &mut World| library.provide(world);
            seen.brush.canvas.take(&seen.scene.world, seen.scene.id_of(0), provide);
            for first in [true, false, false] {
                grass3d::grow(&mut seen.scene, seen.stage.extractor.grass(), first, provide);
            }
        };
        show(&mut view, format!("{hill}{rest}"));
        let (bare, seen) = (view.document.as_ref().unwrap().source.clone(), view.view3d.get_mut().as_mut().unwrap());
        let (hill_id, crate_id) = (seen.scene.id_of(0).unwrap(), seen.scene.id_of(1).unwrap());
        assert!(seen.corners(hill_id).iter().any(|at| at.distance(Vec3::new(-4.0, 1.0, 4.0)) < 1e-2));
        let beside = seen.neighbours(&HashSet::from([crate_id]), false, Vec3::ZERO);
        let beside: Vec<Span> = (0..).map_while(|number| beside.other(number)).collect();
        assert!(beside.iter().any(|(low, high)| low.distance(Vec3::new(-4.0, 1.0, -4.0)) < 1e-2 && high.x > 3.9), "{beside:?}");

        view.viewport.tool = Tool::Rect;
        let dab = |view: &mut EngineWorkspaceView| {
            view.view3d.get_mut().as_mut().unwrap().brush.choose(Paints::Density);
            assert_eq!(view.paints(), Some(Paints::Density));
            assert!(view.begin_stroke(area.center(), area, true, false));
            view.end_stroke(true);
            view.document.as_ref().unwrap().source.contains("painted")
        };
        assert!(!dab(&mut view) && view.document.as_ref().unwrap().source == bare, "grass where none would grow");

        view.select(Some(1));
        send(&mut view, InputEvent::key(Key::End, true), area.center());
        let at = Vec3::from(view.document.as_ref().unwrap().world3(1).translation);
        assert!(at.distance(Vec3::new(-2.0, 1.5, -2.0)) < 1e-2, "{at}");

        show(&mut view, format!("{hill}    Collider3D shape {{ shape: mesh }},\n{rest}"));
        assert!(dab(&mut view), "it has a collider now");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The sliders over the view change what the next stroke paints, and a click on them paints nothing.
    #[test]
    fn the_brush_has_sliders() {
        let source = "scene 3d\nentity Ground {\n  position: (0, -0.5, 0),\n  PrototypeBlock3D block { size: (20, 1, 20) },\n}\nentity Meadow {\n  PlantField3D grass { size: (16, 4, 16) },\n}\n";
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        view.viewport.tool = Tool::Rect;
        view.select(Some(1));
        let area = view.layout(BOUNDS).view;
        {
            let document = view.document.as_ref().unwrap();
            let held = view.view3d.get_mut().as_mut().unwrap();
            held.read_now(document);
            let look = ViewRequest3D { camera: Some(held.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
            held.stage.extractor.extract(&held.scene.world, 1.0, std::slice::from_ref(&look));
            grass3d::grow(&mut held.scene, held.stage.extractor.grass(), true, |_| {});
            held.stage.camera = ViewCamera::towards(Vec3::new(0.0, 12.0, 8.0), Vec3::ZERO);
        }
        let dab = |view: &mut EngineWorkspaceView, at: Vec2| {
            send(view, InputEvent::mouse(MouseButton::Left, true, at), at);
            send(view, InputEvent::mouse(MouseButton::Left, false, at), at);
        };
        // Full strength, and half as dense.
        for (which, share) in [(1, 1.0), (2, 0.5)] {
            let track = track(brush_panel(view.view3d.get_mut().as_ref().unwrap().under_the_plates(area), 0.0), which);
            let hit = Region::new(track.expand(4.0), Hit::View3D(Chip::Brush(which)), "");
            view.hits.borrow_mut().push(hit);
            dab(&mut view, Vec2::new(track.x + track.width * share, track.center().y));
        }
        assert_eq!(view.document.as_ref().unwrap().source, source, "nothing is painted yet");
        dab(&mut view, area.center());
        let paint = |view: &EngineWorkspaceView| {
            let document = view.document.as_ref().unwrap();
            let fields = &document.entities[1].component("PlantField3D").unwrap().fields;
            let text = document::unquote(document::field_value(fields, &document.source, &["painted"]).unwrap());
            horizon::components3d::PlantPaint::read(&text).unwrap()
        };
        let middle = paint(&view).at(Vec2::ZERO).unwrap();
        assert!((0.45..0.56).contains(&middle), "{middle}");
        assert_eq!(paint(&view).height(Vec2::ZERO), 1.0);

        // Mowed to a third of its height, and as dense as before.
        view.press_3d(Chip::Paints(Paints::Height));
        dab(&mut view, area.center());
        assert!((0.2..0.45).contains(&paint(&view).height(Vec2::ZERO)), "{}", paint(&view).height(Vec2::ZERO));
        assert_eq!(paint(&view).at(Vec2::ZERO), Some(middle));
    }

    /// Where a field of plants ends the brush says so, and a press there makes it as large as it takes. One step back takes
    /// both away, and what was painted before stays where it is.
    #[test]
    fn a_press_beside_a_field_makes_it_larger() {
        let source = "scene 3d\nentity Ground {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (60, 1, 60) },\n}\n\
                      entity Meadow {\n    PlantField3D grass { size: (6, 4, 6), density: 0 },\n}\n";
        let mut view = view();
        view.document = Some(Document::parse("Test.scene.hor".into(), source.into()).unwrap());
        view.viewport.tool = Tool::Rect;
        view.select(Some(1));
        let area = view.layout(BOUNDS).view;
        let look = |view: &mut EngineWorkspaceView| {
            let document = view.document.as_ref().unwrap();
            let held = view.view3d.get_mut().as_mut().unwrap();
            held.scene.read(document);
            let look = ViewRequest3D { camera: Some(held.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
            held.stage.extractor.extract(&held.scene.world, 1.0, std::slice::from_ref(&look));
            grass3d::grow(&mut held.scene, held.stage.extractor.grass(), true, |_| {});
            held.stage.camera = ViewCamera::towards(Vec3::new(0.0, 20.0, 8.0), Vec3::ZERO);
        };
        look(&mut view);
        let on_screen = |view: &EngineWorkspaceView, at: Vec3| {
            let seen = view.view3d.borrow();
            area.min() + seen.as_ref().unwrap().stage.camera.on_screen(at, area.size()).unwrap()
        };
        let says = |view: &EngineWorkspaceView, at: Vec3| {
            let seen = view.view3d.borrow();
            let seen = seen.as_ref().unwrap();
            grass3d::says_at(&seen.scene, 1, &seen.brush, Paints::Density, at)
        };
        let dab = |view: &mut EngineWorkspaceView, at: Vec2, erase: bool| {
            assert!(view.begin_stroke(at, area, erase, false));
            assert!(view.end_stroke(true));
        };
        let (inside, beside) = (Vec3::new(1.0, 0.0, 1.0), Vec3::new(7.0, 0.0, 0.0));
        assert_eq!(says(&view, inside), None);
        assert_eq!(says(&view, beside), Some("End of the plant field. Click to extend it."));

        // What is inside leaves it as large as it is, and there is nothing outside that could be taken away.
        let at = on_screen(&view, inside);
        dab(&mut view, at, false);
        let small = view.document.as_ref().unwrap().source.clone();
        assert!(small.contains("size: (6, 4, 6)") && small.contains("painted"), "{small}");
        look(&mut view);
        let at = on_screen(&view, beside);
        dab(&mut view, at, true);
        assert!(view.document.as_ref().unwrap().source.contains("size: (6, 4, 6)"), "Ctrl takes away");

        dab(&mut view, at, false);
        let large = view.document.as_ref().unwrap();
        // 7 m to the middle of the brush and 2 to its edge, on both sides.
        assert!(large.source.contains("size: (18, 4, 6)"), "{}", large.source);
        let fields = &large.entities[1].component("PlantField3D").unwrap().fields;
        let text = document::unquote(document::field_value(fields, &large.source, &["painted"]).unwrap());
        let paint = horizon::components3d::PlantPaint::read(&text).unwrap();
        assert!(paint.at(Vec2::new(7.0, 0.0)) > Some(0.2) && paint.at(Vec2::new(1.0, 1.0)) > Some(0.2));
        look(&mut view);
        assert_eq!(says(&view, beside), None);
        view.document.as_mut().unwrap().undo();
        assert_eq!(view.document.as_ref().unwrap().source, small, "one step back takes both away");
    }

    /// What one stroke paints on a ground is one step back, also in the text, and the file has it once it is saved.
    #[test]
    fn a_ground_is_painted_undone_saved_and_comes_back_after_a_crash() {
        let root = std::env::temp_dir().join(format!("hex-ground-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("Yard.scene.hor");
        let block = "scene 3d\nentity Floor {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (20, 1, 10) },\n}\n";
        std::fs::write(&path, block).unwrap();
        let open = || {
            let mut view = view();
            // That of another folder would put the paint there.
            *view.view3d.get_mut() = None;
            view.set_workspace_data(Some(root.clone()), None);
            view.load(path.clone());
            view.viewport.tool = Tool::Rect;
            view
        };
        let mut view = open();
        view.select(Some(0));
        view.document.as_mut().unwrap().add_ground(0, Some((Vec2::new(20.0, 10.0), Vec2::ZERO))).unwrap();
        let fresh = view.document.as_ref().unwrap().source.clone();
        assert!(fresh.contains("size: (20, 10)") && fresh.contains("paint: red"), "{fresh}");
        let look = |view: &mut EngineWorkspaceView| {
            view.view3d.get_mut().get_or_insert_with(|| Box::new(Viewport3D::new(Library3D::new(&root), &path)));
            let document = view.document.as_ref().unwrap();
            let held = view.view3d.get_mut().as_mut().unwrap();
            held.read_now(document);
            document.masks.show(&mut held.scene.world);
            grass3d::grow(&mut held.scene, &[], true, |_| {});
            held.stage.camera = ViewCamera::towards(Vec3::new(0.0, 12.0, 8.0), Vec3::ZERO);
        };
        look(&mut view);
        assert_eq!(view.paints(), Some(Paints::Layer(GroundPart3D::Red)));
        let said = |view: &EngineWorkspaceView| super::super::inspector::wrong_layers_of(view.document.as_ref().unwrap(), 0);
        assert_eq!(said(&view), None);
        view.document.as_mut().unwrap().add_component(0, "TerrainLayer3D").unwrap();
        assert!(said(&view).is_some_and(|text| text.starts_with("Two layers")));
        view.document.as_mut().unwrap().undo();
        view.view3d.get_mut().as_mut().unwrap().brush.slide(Paints::Density, 1, 1.0);
        let area = view.layout(BOUNDS).view;
        let stroke = |view: &mut EngineWorkspaceView| {
            assert!(view.begin_stroke(area.center(), area, false, false));
            view.stroke(area.center() + Vec2::new(60.0, 0.0), area);
            assert!(view.end_stroke(true));
            look(view);
        };
        stroke(&mut view);
        let mask = "paint/Yard_Floor.png";
        #[track_caller]
        fn red(view: &EngineWorkspaceView) -> f32 {
            let masks = &view.document.as_ref().unwrap().masks;
            let mask = masks.get("paint/Yard_Floor.png");
            mask.unwrap_or_else(|| panic!("{:?}", masks.iter().map(|(path, _)| path).collect::<Vec<_>>())).paint.at(Vec2::ZERO)[1]
        }
        let shown = |view: &mut EngineWorkspaceView| {
            let world = &view.view3d.get_mut().as_ref().unwrap().scene.world;
            let masks = world.resources.get::<horizon::components3d::GroundMasks3D>();
            masks.and_then(|masks| masks.painted(&horizon::components3d::AssetPath::new(mask))).map(|mask| mask.at(Vec2::ZERO)[1])
        };
        assert!(red(&view) > 0.9 && shown(&mut view) == Some(red(&view)), "{}", red(&view));
        let document = view.document.as_mut().unwrap();
        assert!(document.source.contains(&format!("mask: \"{mask}\"")) && document.dirty());
        document.undo();
        assert_eq!(document.source, fresh);
        look(&mut view);
        assert_eq!((red(&view), shown(&mut view)), (0.0, Some(0.0)));
        view.document.as_mut().unwrap().redo();
        assert!(red(&view) > 0.9);
        // Letting go with Escape leaves nothing.
        let source = view.document.as_ref().unwrap().source.clone();
        assert!(view.begin_stroke(area.center() + Vec2::new(0.0, 60.0), area, true, false));
        assert!(view.end_stroke(false));
        assert!(red(&view) > 0.9 && view.document.as_ref().unwrap().source == source);

        // Hex ends without a word, and the next one has the text and the paint.
        while view.copy_strokes() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (_, state, text) = view.unsaved_texts().next().map(|(path, state, text)| (path.to_owned(), state, text.into_owned())).unwrap();
        assert!(state > 0 && text.starts_with(&source), "{text}");
        let mut next = open();
        assert_eq!(next.take_back(&path, &text), Ok(true));
        assert!(next.document.as_ref().unwrap().source == source && red(&next) > 0.9);

        assert!(view.save());
        assert!(!view.document.as_ref().unwrap().dirty() && root.join(mask).is_file());
        look(&mut view);
        assert_eq!(shown(&mut view), None, "the file has it");
        assert!(!view.copy_strokes());
        assert_eq!(std::fs::read_dir(root.join(".hex/paint")).unwrap().count(), 0, "a copy is left");

        // Only the picture changes from now on, and that is unsaved work too.
        stroke(&mut view);
        view.view3d.get_mut().as_mut().unwrap().brush.slide(Paints::Layer(GroundPart3D::Red), 2, 0.5);
        stroke(&mut view);
        assert!(view.document.as_ref().unwrap().source == source && view.document.as_ref().unwrap().dirty());
        assert!((0.45..0.55).contains(&red(&view)), "{}", red(&view));
        view.document.as_mut().unwrap().undo();
        assert!(red(&view) > 0.9);
        assert!(view.save());
        let on_disk = horizon::components3d::GroundPaint::read(&std::fs::read(root.join(mask)).unwrap(), Vec2::new(20.0, 10.0)).unwrap();
        assert!(on_disk.at(Vec2::ZERO)[1] > 0.9);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Brings the view up to date with its scene, with the heights of the land, and looks down on the middle of it.
    fn see_land(view: &mut EngineWorkspaceView, root: &Path, path: &Path) {
        view.view3d.get_mut().get_or_insert_with(|| Box::new(Viewport3D::new(Library3D::new(root), path)));
        let (document, seen) = (view.document.as_ref().unwrap(), view.view3d.get_mut().as_mut().unwrap());
        seen.read_now(document);
        assert!(seen.scene.problems.is_empty(), "{:?}", seen.scene.problems);
        document.lands.show(&mut seen.scene.world);
        seen.stage.camera = ViewCamera::towards(Vec3::new(0.0, 40.0, 30.0), Vec3::ZERO);
        let camera = ViewRequest3D { camera: Some(seen.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
        let started = Instant::now();
        loop {
            seen.library.provide(&mut seen.scene.world);
            seen.stage.extractor.extract(&seen.scene.world, 1.0, std::slice::from_ref(&camera));
            if !seen.stage.extractor.waits_for_heights() {
                break;
            }
            assert!(started.elapsed().as_secs() < 20, "the heights never came");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let library = seen.library.clone();
        seen.brush.canvas.take(&seen.scene.world, seen.scene.id_of(0), |world| library.provide(world));
    }

    /// Path models follow the path in the viewport. Clicking one selects its path.
    #[test]
    fn a_fence_stands_along_its_path_and_follows_it() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("models")).unwrap();
        std::fs::write(root.path().join("models/post.obj"), "v 0 0 0\nv 2 0 0\nv 2 1 0\nv 0 1 0.1\nf 1 2 3\nf 1 3 4\n").unwrap();
        let text = |length: u32, model: &str| {
            format!("scene 3d\n\nentity Way {{\n    Path3D path {{ points: [(0, 0, 0), ({length}, 0, 0)] }},\n    PathMesh3D fence {{ model: \"{model}\" }},\n}}\n")
        };
        let mut seen = Viewport3D::new(Library3D::new(root.path()), Path::new("Way.scene.hor"));
        let mut sections = |text: String| {
            seen.read_now(&Document::parse("Way.scene.hor".into(), text).unwrap());
            assert!(seen.scene.problems.is_empty(), "{:?}", seen.scene.problems);
            let camera = ViewRequest3D { camera: Some(seen.stage.camera.render_camera()), extent: [64, 64], ..ViewRequest3D::default() };
            let started = Instant::now();
            while show_path_meshes(&mut seen.scene.world) {
                seen.stage.extractor.extract(&seen.scene.world, 1.0, std::slice::from_ref(&camera));
                seen.library.provide(&mut seen.scene.world);
                assert!(started.elapsed().as_secs() < 20, "the model never came");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let way = seen.scene.id_of(0).unwrap();
            let parts = seen.scene.world.children_of(way).unwrap().to_vec();
            assert!(parts.iter().all(|part| seen.scene.index_of(*part) == Some(0)));
            parts.iter().map(|part| seen.scene.world.world_matrix(*part).unwrap().translation.x.round() as i32).collect::<Vec<_>>()
        };
        assert_eq!(sections(text(20, "models/post.obj")), [0, 2, 4, 6, 8, 10, 12, 14, 16, 18]);
        assert_eq!(sections(text(8, "models/post.obj")), [0, 2, 4, 6]);
        assert!(sections(text(8, "")).is_empty());
    }

    /// A click on a kind of place brings what it needs, and one stroke paints all of it beside a path that stays free. One step back takes
    /// the stroke away, and the next one what the click brought.
    #[test]
    fn a_wood_is_painted_with_one_stroke_and_leaves_the_path_free() {
        let root = std::env::temp_dir().join(format!("hex-wood-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("models")).unwrap();
        for model in ["models/fir_sapling.glb", "models/fern.glb"] {
            std::fs::write(root.join(model), "").unwrap();
        }
        let path = root.join("Island.scene.hor");
        std::fs::write(&path, "scene 3d\n").unwrap();
        let mut view = view();
        *view.view3d.get_mut() = None;
        view.set_workspace_data(Some(root.clone()), None);
        view.load(path.clone());
        assert!(view.create_blocks("Terrain: Small Terrain, 128 m"));
        see_land(&mut view, &root, &path);
        assert_eq!(view.paints(), None, "nobody has chosen a place yet");
        let empty = view.document.as_ref().unwrap().source.clone();
        let middle = view.layout(BOUNDS).view.center();
        assert!(view.begin_stroke(middle, view.layout(BOUNDS).view, false, false) && !view.end_stroke(true), "and nothing else happens");
        assert_eq!((view.selected, &view.document.as_ref().unwrap().source), (Some(0), &empty));

        let area = view.layout(BOUNDS).view;
        let brush = |view: &mut EngineWorkspaceView, paints: Paints, radius: f32| {
            let brush = &mut view.view3d.get_mut().as_mut().unwrap().brush;
            brush.choose(paints);
            // From half a metre to a hundred times that.
            brush.slide(paints, 0, (radius / 0.5).ln() / 100.0_f32.ln());
            brush.slide(paints, 1, 1.0);
        };
        let stroke = |view: &mut EngineWorkspaceView, erase: bool| {
            assert!(view.begin_stroke(area.center(), area, erase, false) && view.end_stroke(true));
            see_land(view, &root, &path);
        };
        brush(&mut view, Paints::Layer(GroundPart3D::Red), 2.0);
        stroke(&mut view, false);
        let bare = view.document.as_ref().unwrap().source.clone();
        let wood = Paints::Biome(1);
        view.press_3d(Chip::Paints(wood));
        let ready = view.document.as_ref().unwrap().source.clone();
        for part in ["PlantField3D plants", "size: (128, 100, 128)", "TerrainLayer3D forest", "paint: blue", "PlantKind3D firs", "scale: 6.5", "PlantKind3D ferns"] {
            assert!(ready.contains(part), "no {part} in {ready}");
        }
        assert!(!ready.contains("shrubs"), "the project has none");
        view.press_3d(Chip::Paints(wood));
        assert_eq!(view.document.as_ref().unwrap().source, ready, "all of it is there");

        see_land(&mut view, &root, &path);
        brush(&mut view, wood, 8.0);
        stroke(&mut view, false);
        let laid = |view: &EngineWorkspaceView, x: f32| {
            let masks = &view.document.as_ref().unwrap().masks;
            masks.iter().next().unwrap().1.paint.at(Vec2::new(x, 0.0))
        };
        let grows = |view: &EngineWorkspaceView, name: &str, x: f32| {
            let document = view.document.as_ref().unwrap();
            let component = document.entities[0].components.iter().find(|component| component.name == name).unwrap();
            let painted = document::field_value(&component.fields, &document.source, &["painted"]).map(document::unquote);
            horizon::components3d::PlantPaint::read(&painted.unwrap_or_default()).unwrap().at(Vec2::new(x, 0.1)).unwrap_or(0.0)
        };
        assert!(laid(&view, 0.0)[1] > 0.9 && laid(&view, 3.0)[3] > 0.6, "{:?} {:?}", laid(&view, 0.0), laid(&view, 3.0));
        assert_eq!(laid(&view, 6.0)[3], 0.0, "the needles end below the trees, and not where the brush does");
        for plant in ["plants", "firs", "ferns"] {
            assert_eq!(grows(&view, plant, 0.1), 0.0, "{plant} on the path");
        }
        assert!(grows(&view, "firs", 4.1) > 0.6 && grows(&view, "ferns", 4.1) > 0.4 && grows(&view, "plants", 4.1) > 0.1);
        assert!(grows(&view, "ferns", 2.4) > 0.4 && grows(&view, "firs", 2.4) == 0.0, "a fir keeps further off the path than a fern");

        let document = view.document.as_mut().unwrap();
        document.undo();
        assert_eq!(document.source, ready);
        assert_eq!(laid(&view, 3.0)[3], 0.0);
        view.document.as_mut().unwrap().redo();
        see_land(&mut view, &root, &path);
        stroke(&mut view, true);
        assert!(grows(&view, "ferns", 2.4) < 0.1 && laid(&view, 0.0)[1] > 0.9 && laid(&view, 1.0)[3] < 0.1, "Ctrl clears all but the path");

        // More ferns grow at the trunks than elsewhere below the trees.
        assert!(view.begin_stroke(area.center(), area, false, false));
        let trees = {
            let (document, seen) = (view.document.as_ref().unwrap(), view.view3d.get_mut().as_mut().unwrap());
            let place = |kind: &str| document.entities[0].components.iter().position(|component| component.name == kind).unwrap();
            let known = seen.scene.components_of(document, 0);
            let [field, firs] = ["plants", "firs"].map(|kind| known[place(kind)].unwrap());
            let library = seen.library.clone();
            while grass3d::grow(&mut seen.scene, &[(field, Vec3::ZERO)], true, |world| library.provide(world)) {}
            seen.scene.world.resources.get::<Plants3D>().unwrap().sown(firs).unwrap().places.clone()
        };
        assert!(view.end_stroke(true) && trees.len() > 3, "{}", trees.len());
        let document = view.document.as_ref().unwrap();
        let ferns = document.entities[0].components.iter().find(|component| component.name == "ferns").unwrap();
        let painted = document::field_value(&ferns.fields, &document.source, &["painted"]).map(document::unquote).unwrap();
        let paint = horizon::components3d::PlantPaint::read(&painted).unwrap();
        let trunks: Vec<_> = trees.iter().map(|tree| Vec2::new(tree.at.x, tree.at.z)).filter(|trunk| trunk.length() < 5.0).collect();
        assert!(!trunks.is_empty() && trunks.iter().all(|trunk| paint.at(*trunk).is_some_and(|share| share > 0.9)), "{trunks:?}");
        let few = |place: Vec2| place.length() < 5.0 && paint.at(place).is_some_and(|share| share > 0.1 && share < 0.6);
        assert!((-10..10).any(|x| (-10..10).any(|z| few(Vec2::new(x as f32, z as f32) * 0.5 + 0.25))), "there are as many everywhere");

        let document = view.document.as_mut().unwrap();
        (0..4).for_each(|_| document.undo());
        assert_eq!(document.source, bare);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Land from the menu is sculpted while the button is held, one stroke is one step back, and its files have it once it is saved.
    #[test]
    fn land_is_sculpted_undone_saved_and_comes_back_after_a_crash() {
        let root = std::env::temp_dir().join(format!("hex-land-of-a-scene-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("Island.scene.hor");
        std::fs::write(&path, "scene 3d\n").unwrap();
        let open = || {
            let mut view = view();
            *view.view3d.get_mut() = None;
            view.set_workspace_data(Some(root.clone()), None);
            view.load(path.clone());
            view
        };
        let look = |view: &mut EngineWorkspaceView| see_land(view, &root, &path);
        let mut view = open();
        assert!(view.create_blocks("Terrain: Small Terrain, 128 m"));
        let fresh = view.document.as_ref().unwrap().source.clone();
        assert!(fresh.contains("heights: \"terrain/Island_Terrain\"") && fresh.contains("size: (128, 128)"), "{fresh}");
        assert!(fresh.contains("TerrainLayer3D earth") && !fresh.contains("Mesh3D"), "{fresh}");
        assert_eq!((view.selected, view.viewport.tool), (Some(0), Tool::Rect), "the brush is in the hand");
        look(&mut view);
        view.press_3d(Chip::Mode(Mode::Sculpt));
        assert_eq!(view.paints(), Some(Paints::Land(horizon::terrain::Tool::Raise)));

        let height = |view: &EngineWorkspaceView| {
            view.document.as_ref().unwrap().lands.get("terrain/Island_Terrain").map_or(0.0, |land| land.heights.height_at(Vec2::ZERO))
        };
        let area = view.layout(BOUNDS).view;
        let stroke = |view: &mut EngineWorkspaceView, erase: bool, smooth: bool, keep: bool| {
            assert!(view.begin_stroke(area.center(), area, erase, smooth));
            // The pointer rests, and it goes on.
            (0..30).for_each(|_| assert!(view.sculpt(area, 1.0 / 60.0)));
            assert!(view.end_stroke(keep));
            look(view);
        };
        stroke(&mut view, false, false, true);
        let hill = height(&view);
        assert!(hill > 0.5, "{hill}");
        let shown = |view: &mut EngineWorkspaceView| {
            let world = &view.view3d.get_mut().as_ref().unwrap().scene.world;
            let heights = world.resources.get::<TerrainHeights3D>().unwrap();
            heights.get(&AssetPath::new("terrain/Island_Terrain")).unwrap().height_at(Vec2::ZERO)
        };
        assert_eq!(shown(&mut view), hill);
        let document = view.document.as_mut().unwrap();
        assert!(document.source == fresh && document.dirty(), "only the land is another one");
        document.undo();
        assert_eq!(height(&view), 0.0);
        look(&mut view);
        assert_eq!(shown(&mut view), 0.0);
        view.document.as_mut().unwrap().redo();
        assert_eq!(height(&view), hill);
        look(&mut view);
        // Shift takes some of it away, Ctrl digs, and Escape leaves nothing of a stroke.
        stroke(&mut view, false, true, true);
        assert!(height(&view) < hill);
        view.document.as_mut().unwrap().undo();
        stroke(&mut view, true, false, true);
        assert!(height(&view) < hill * 0.5, "{}", height(&view));
        view.document.as_mut().unwrap().undo();
        stroke(&mut view, false, false, false);
        assert_eq!(height(&view), hill);

        // Hex ends without a word, and the next one has the land.
        while view.copy_strokes() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (_, state, text) = view.unsaved_texts().next().map(|(path, state, text)| (path.to_owned(), state, text.into_owned())).unwrap();
        assert!(state > 0 && text.starts_with(&fresh) && text.contains("terrain/Island_Terrain | "), "{text}");
        let mut next = open();
        assert_eq!(next.take_back(&path, &text), Ok(true));
        assert!(height(&next) == hill && next.document.as_ref().unwrap().dirty());

        assert!(view.save());
        assert!(!view.document.as_ref().unwrap().dirty());
        let mut on_disk = horizon::terrain::Heights::default();
        super::super::lands::read_over(&mut on_disk, &root.join("terrain/Island_Terrain")).unwrap();
        assert_eq!(on_disk.height_at(Vec2::ZERO), hill);
        look(&mut view);
        assert_eq!(shown(&mut view), hill);
        assert!(!view.copy_strokes());
        assert_eq!(std::fs::read_dir(root.join(".hex/terrain")).unwrap().count(), 0, "a copy is left");
        // Back to what it was before it was saved, and that is unsaved work again.
        view.document.as_mut().unwrap().undo();
        assert!(height(&view) == 0.0 && view.document.as_ref().unwrap().dirty());
        assert!(view.save());
        assert_eq!(std::fs::read_dir(root.join("terrain/Island_Terrain")).unwrap().count(), 0, "flat ground has no file");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A mountain and a ramp follow the pointer until the button is let go, and each is one step back. The whole terrain takes a tool at
    /// once, and what is exported can be stamped again.
    #[test]
    fn landforms_and_ramps_are_placed_and_a_height_map_goes_out_and_in() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().to_path_buf();
        let path = root.join("Island.scene.hor");
        std::fs::write(&path, "scene 3d\n").unwrap();
        let mut view = view();
        *view.view3d.get_mut() = None;
        view.set_workspace_data(Some(root.clone()), None);
        view.load(path.clone());
        assert!(view.create_blocks("Terrain: Small Terrain, 128 m"));
        see_land(&mut view, &root, &path);
        let height = |view: &EngineWorkspaceView, at: Vec2| {
            view.document.as_ref().unwrap().lands.get("terrain/Island_Terrain").map_or(0.0, |land| land.heights.height_at(at))
        };
        let area = view.layout(BOUNDS).view;
        let (middle, aside) = (area.center(), area.center() + Vec2::new(0.0, area.height * 0.2));

        view.press_3d(Chip::Paints(Paints::Stamp(2)));
        assert_eq!(view.paints(), Some(Paints::Stamp(2)));
        view.view3d.get_mut().as_mut().unwrap().brush.slide(Paints::Stamp(2), 0, 0.3);
        assert!(view.begin_stroke(middle, area, false, false));
        let first = height(&view, Vec2::ZERO);
        assert!(first > 10.0, "a plateau stands there while the button is held, {first}");
        view.stroke(middle + Vec2::X * area.width * 0.3, area);
        assert!(height(&view, Vec2::ZERO) < first, "it went along and left nothing behind");
        view.stroke(middle, area);
        assert!(view.end_stroke(true));
        see_land(&mut view, &root, &path);
        let plateau = height(&view, Vec2::ZERO);
        assert!((plateau - first).abs() < 0.5, "{plateau} and {first}");

        view.press_3d(Chip::Paints(Paints::Ramp));
        view.view3d.get_mut().as_mut().unwrap().brush.slide(Paints::Ramp, 0, 0.3);
        assert!(view.begin_stroke(middle, area, false, false));
        view.stroke(aside, area);
        assert!(view.end_stroke(false));
        assert_eq!(height(&view, Vec2::ZERO), plateau, "Escape leaves nothing of a ramp");

        view.press_3d(Chip::Paints(Paints::Land(horizon::terrain::Tool::Terrace)));
        view.press_3d(Chip::WholeLand);
        see_land(&mut view, &root, &path);
        let file = root.join("land.png");
        view.press_3d(Chip::HeightMap(MapAsked::Give));
        assert_eq!(view.take_asked_map(), Some(MapAsked::Give));
        view.with_map(MapAsked::Give, &file);
        // The file is written on a thread, and the view ticks until it is done.
        let until = Instant::now() + Duration::from_secs(20);
        while view.view3d.get_mut().as_ref().unwrap().brush.height_export.is_some() {
            view.tick_height_maps(&mut context());
            assert!(Instant::now() < until, "the height map export never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(file.is_file());
        let document = view.document.as_mut().unwrap();
        document.undo();
        document.undo();
        assert_eq!(height(&view, Vec2::ZERO), 0.0);
        see_land(&mut view, &root, &path);

        view.press_3d(Chip::Paints(Paints::Stamp(5)));
        assert_eq!(view.take_asked_map(), Some(MapAsked::Take), "there is none yet");
        view.with_map(MapAsked::Take, &file);
        view.press_3d(Chip::WholeLand);
        let high = height(&view, Vec2::ZERO);
        assert!(high > 10.0, "{high}");
        assert_eq!(view.take_asked_map(), None);
    }

    #[test]
    fn idle_viewport_requests_no_frames() {
        let mut view = view();
        let middle = view.layout(BOUNDS).view.center();
        let held = view.view3d.get_mut().as_mut().unwrap();
        assert!(!held.stage.step(1.0 / 60.0), "it moves on its own");
        send(&mut view, InputEvent::mouse(MouseButton::Right, true, middle), middle);
        send(&mut view, InputEvent::key(Key::W, true), middle);
        assert!(view.view3d.get_mut().as_mut().unwrap().stage.step(1.0 / 60.0));
        send(&mut view, InputEvent::mouse(MouseButton::Right, false, middle), middle);
        let held = view.view3d.get_mut().as_mut().unwrap();
        let frames = (0..240).take_while(|_| held.stage.step(1.0 / 60.0)).count();
        assert!(frames < 120, "it still moves after {frames} frames");
        let at = held.stage.camera.position;
        assert!(!held.stage.step(1.0 / 60.0));
        assert_eq!(held.stage.camera.position, at);
    }

    #[test]
    fn escape_closes_the_sliders() {
        let mut view = view();
        view.press_3d(Chip::Detail);
        let is_open = |view: &EngineWorkspaceView| view.view3d.borrow().as_ref().is_some_and(|view| view.sliders);
        assert!(is_open(&view));
        let middle = view.layout(BOUNDS).view.center();
        send(&mut view, InputEvent::key(Key::Escape, true), middle);
        assert!(!is_open(&view));
    }

    #[test]
    fn the_sliders_show_the_engines_settings_and_those_of_a_scene() {
        for settings in [Settings3D::default(), Settings3D::low(), Settings3D::balanced(), Settings3D::high()] {
            let shown = Detail::of(&settings).chosen();
            assert!((shown.threshold_px - settings.threshold_px).abs() < 1e-3);
            assert!(shown.triangle_budget.abs_diff(settings.triangle_budget) < 100, "{shown:?}");
            assert!((shown.lod_distance - settings.lod_distance).abs() < 0.1);
        }
    }

    #[test]
    fn paint_height_import_keeps_all_controls_inside_a_narrow_viewport() {
        let mut import = height_maps::test_preview_with_custom_coverage();
        let paint_in = |bounds: Rect, import: &mut height_maps::Import| {
            let mut canvas = horizon_graphics::Canvas::new();
            let font = horizon_graphics::Font::ui();
            let theme = horizon_ui::Theme::dark();
            let mut ctx = Paint {
                canvas: &mut canvas,
                font: &font,
                theme: &theme,
                bounds,
                viewport: bounds,
                scale: 1.0,
                focused: false,
                hovered: false,
                pressed: false,
                enabled: true,
            };
            let mut hits = Vec::new();
            paint_height_import(&mut ctx, bounds, import, &mut hits);
            hits.into_iter().filter(|region| matches!(region.hit, Hit::View3D(Chip::HeightImport(_)))).collect::<Vec<_>>()
        };
        let check_layout = |bounds: Rect, controls: &[Region]| {
            for region in controls {
                assert!(
                    region.area.x >= bounds.x
                        && region.area.right() <= bounds.right()
                        && region.area.y >= bounds.y
                        && region.area.bottom() <= bounds.bottom(),
                    "control {:?} ({:?}) outside viewport {bounds:?}",
                    region.hit,
                    region.area
                );
            }
            for (i, a) in controls.iter().enumerate() {
                for b in &controls[i + 1..] {
                    let overlap_x = a.area.x < b.area.right() && b.area.x < a.area.right();
                    let overlap_y = a.area.y < b.area.bottom() && b.area.y < a.area.bottom();
                    assert!(!(overlap_x && overlap_y), "controls {:?} ({:?}) and {:?} ({:?}) overlap in {bounds:?}", a.hit, a.area, b.hit, b.area);
                }
            }
        };

        let narrow = Rect::new(16.0, 24.0, 220.0, 420.0);
        let controls = paint_in(narrow, &mut import);
        assert_eq!(controls.len(), 12, "expected Cancel, Add Layer, 6 fields, 2 modes, 2 coverage toggles");
        check_layout(narrow, &controls);

        // In a low 220x240 viewport the body scrolls and rows never collide with Cancel or Add Layer.
        let low = Rect::new(16.0, 24.0, 220.0, 240.0);
        let top_controls = paint_in(low, &mut import);
        assert!(top_controls.iter().any(|r| r.hit == Hit::View3D(Chip::HeightImport(height_maps::Press::Cancel))));
        assert!(top_controls.iter().any(|r| r.hit == Hit::View3D(Chip::HeightImport(height_maps::Press::Apply))));
        check_layout(low, &top_controls);

        assert!(import.scroll_at(low.center(), -200.0), "low viewport should allow scrolling the import rows");
        let scrolled_controls = paint_in(low, &mut import);
        assert!(scrolled_controls.iter().any(|r| r.hit == Hit::View3D(Chip::HeightImport(height_maps::Press::Edit(height_maps::Field::Z)))));
        check_layout(low, &scrolled_controls);
    }

    #[test]
    fn wheel_over_height_import_button_scrolls_panel_without_zooming_camera() {
        let mut view = view();
        view.view3d.get_mut().as_mut().unwrap().brush.height_import = Some(height_maps::test_preview_with_custom_coverage());
        let low_bounds = Rect::new(0.0, 0.0, 1000.0, 460.0);
        let area = view.layout(low_bounds).view;
        view.view_area.set(area);
        let mut canvas = horizon_graphics::Canvas::new();
        let font = horizon_graphics::Font::ui();
        let theme = horizon_ui::Theme::dark();
        let mut ctx = Paint {
            canvas: &mut canvas,
            font: &font,
            theme: &theme,
            bounds: low_bounds,
            viewport: low_bounds,
            scale: 1.0,
            focused: false,
            hovered: false,
            pressed: false,
            enabled: true,
        };
        let mut hits = Vec::new();
        {
            let import = view.view3d.get_mut().as_mut().unwrap().brush.height_import.as_mut().unwrap();
            paint_height_import(&mut ctx, area, import, &mut hits);
        }
        let button = hits
            .iter()
            .find(|region| matches!(region.hit, Hit::View3D(Chip::HeightImport(_))))
            .expect("a height import button")
            .area
            .center();
        *view.hits.borrow_mut() = hits;

        let before_camera = view.view3d.get_mut().as_ref().unwrap().stage.camera.clone();
        let event = Event {
            time: 0.0,
            event: InputEvent::Scroll(horizon_input::Scroll::lines(Vec2::new(0.0, -2.0))),
            modifiers: Modifiers::default(),
            mouse: button,
        };
        let mut event_ctx = EventCtx::new(low_bounds, low_bounds, true, true, false, true, Font::default());
        Widget::event(&mut view, &mut event_ctx, &event);
        for _ in 0..30 {
            view.tick_3d(&mut event_ctx, 1.0 / 60.0);
        }
        let held = view.view3d.get_mut().as_ref().unwrap();
        assert!(held.brush.height_import.as_ref().unwrap().scroll > 0.0, "wheel over a height import button must scroll the panel");
        assert_eq!(held.stage.camera.distance, before_camera.distance, "wheel over a height import button must not zoom the camera");
        assert_eq!(held.stage.camera.position, before_camera.position);
    }
}
