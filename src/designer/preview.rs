//! What a layout looks like, two ways.
//!
//! [`StaticPreview`] is the layout as data: every component placed on the screen the layout was made for from what its
//! properties say, nothing run. It is what an untrusted layout is shown as, and what the design surface falls back to
//! when a trusted layout does not build. It is an approximation of the engine's layout (anchors, pivots, positions,
//! sizes, stacks and grids, fill and padding), good for placing and picking, not a substitute for running the layout.
//!
//! [`LivePreview`] is the real thing: the layout with the values of its `@preview`, built and painted by the code a
//! running game shows it with, in the font and the colors of a game. It is only made for a layout that the host
//! [trusts](super::session::Trust), because it reads the files the layout names. It never gets input.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use glam::Vec2;
use horizon_core::Rect;
use horizon_hidl::Value as HidlValue;
use horizon_input::InputState;
use horizon_ui::layout_script::{Design, LayoutDocument, LayoutView, TreePart};
use horizon_ui::skin::AssetResolver;
use horizon_ui::Ui;

use super::catalog;
use super::shape::{LayoutPart, LayoutShape};
use super::values::{Literal, parse_literal};

/// The screen a layout is made for when it does not say, so a layout opens the same on every monitor.
pub const USUAL_DESIGN: (f32, f32) = (1600.0, 900.0);

/// The screen a layout says it is made for, `@design { size: (1600, 900) }`. Nothing of the layout is run for this.
/// An error is a layout that doesn't read, which is not one that says nothing.
pub fn made_for(text: &str) -> Result<Option<Design>, String> {
    LayoutDocument::parse(text).map(|document| document.design())
}

/// The room a layout has on a screen, in its own units. One that is made for a screen is scaled as a whole on others.
pub fn room_on(design: Option<Design>, screen: (f32, f32)) -> (f32, f32) {
    let Some(design) = design else {
        return screen;
    };
    let (_, room) = design.on(Rect::new(0.0, 0.0, screen.0, screen.1));
    (room.width, room.height)
}

/// Measures a text at a size in pixels: its width and height.
pub type Measure<'a> = &'a dyn Fn(&str, f32) -> (f32, f32);

/// One component placed on the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewNode {
    pub name: String,
    pub kind: String,
    pub parent: Option<String>,
    /// How many components are above it.
    pub depth: usize,
    /// Where it is on the screen of the layout, from its top left, y down.
    pub rect: Rect,
    /// What it says, if it says anything.
    pub text: Option<String>,
    pub fill: Option<[f32; 4]>,
    pub outline: Option<[f32; 4]>,
    /// Not shown by the layout (`visible: false`), drawn faint for the designer.
    pub hidden: bool,
    /// The properties that are code and were not evaluated.
    pub code: Vec<String>,
}

/// A layout placed from what it says, nothing run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StaticPreview {
    pub size: (f32, f32),
    /// Parents before what is inside of them, in the order they are drawn.
    pub nodes: Vec<PreviewNode>,
}

impl StaticPreview {
    pub fn node(&self, name: &str) -> Option<&PreviewNode> {
        self.nodes.iter().find(|node| node.name == name)
    }

    /// The component on top at a point of the screen of the layout, hidden ones passed over.
    pub fn name_at(&self, point: Vec2) -> Option<&str> {
        self.nodes
            .iter()
            .rev()
            .find(|node| !node.hidden && node.rect.contains(point))
            .map(|node| node.name.as_str())
    }
}

/// Places every component of a layout on a screen.
pub fn build_static(shape: &LayoutShape, design: (f32, f32), measure: Measure) -> StaticPreview {
    let design = if design.0 >= 1.0 && design.1 >= 1.0 { design } else { USUAL_DESIGN };
    let mut preview = StaticPreview {
        size: design,
        nodes: Vec::with_capacity(shape.parts.len()),
    };
    let screen = Rect::new(0.0, 0.0, design.0, design.1);
    place(shape, None, screen, Flow::Free, 0, measure, &mut preview.nodes);
    preview
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Flow {
    Free,
    Stack { horizontal: bool, spacing: f32 },
    Grid { columns: usize, spacing: f32 },
}

const MAX_DEPTH: usize = 48;

fn lit(part: &LayoutPart, key: &str) -> Option<Literal> {
    part.value(key).map(parse_literal)
}

fn pair(part: &LayoutPart, key: &str) -> Option<(f32, f32)> {
    lit(part, key).and_then(|value| value.as_pair())
}

fn number(part: &LayoutPart, key: &str) -> Option<f32> {
    lit(part, key).and_then(|value| value.as_f32())
}

/// Where a named point of a rectangle is, as a share of it across and down.
pub fn origin_factor(name: &str) -> (f32, f32) {
    match name {
        "top_left" => (0.0, 0.0),
        "top" => (0.5, 0.0),
        "top_right" => (1.0, 0.0),
        "left" => (0.0, 0.5),
        "right" => (1.0, 0.5),
        "bottom_left" => (0.0, 1.0),
        "bottom" => (0.5, 1.0),
        "bottom_right" => (1.0, 1.0),
        _ => (0.5, 0.5),
    }
}

fn origin_of(part: &LayoutPart, key: &str) -> Option<(f32, f32)> {
    lit(part, key)
        .and_then(|value| value.as_word().map(origin_factor))
}

fn is_hidden(part: &LayoutPart) -> bool {
    lit(part, "visible").and_then(|value| value.as_bool()) == Some(false)
}

fn says(part: &LayoutPart) -> Option<String> {
    ["text", "label", "title", "placeholder"]
        .iter()
        .find_map(|key| lit(part, key).and_then(|value| value.as_text().map(str::to_owned)))
}

fn text_px(part: &LayoutPart) -> f32 {
    number(part, "text_scale").map_or(14.0, |scale| (scale / 0.13 * 14.0).clamp(8.0, 60.0))
}

fn flow_of(part: &LayoutPart) -> Flow {
    let spacing = number(part, "spacing").unwrap_or(4.0).max(0.0);
    match part.kind.as_str() {
        "stack" | "collapsible" | "scroll" | "group" | "form" => Flow::Stack {
            horizontal: lit(part, "direction").and_then(|value| value.as_word().map(|text| text == "horizontal")) == Some(true),
            spacing,
        },
        "grid" => Flow::Grid {
            columns: number(part, "columns").map_or(2, |columns| columns.max(1.0) as usize),
            spacing,
        },
        _ => Flow::Free,
    }
}

fn padding_of(part: &LayoutPart) -> [f32; 4] {
    lit(part, "padding").and_then(|value| value.as_insets()).unwrap_or([0.0; 4])
}

fn children<'a>(shape: &'a LayoutShape, parent: Option<&'a str>) -> Vec<&'a LayoutPart> {
    match parent {
        Some(_) => shape.children_of(parent).collect(),
        // What is inside of a name that is not a component sits on the screen rather than nowhere
        None => shape
            .parts
            .iter()
            .filter(|part| part.parent().is_none_or(|parent| shape.find(parent).is_none()))
            .collect(),
    }
}

/// How big a component asks to be: what it says, else what its kind starts as, else (for a stack or a grid) what is
/// in it.
fn intrinsic(shape: &LayoutShape, part: &LayoutPart, measure: Measure, depth: usize) -> (f32, f32) {
    let (default_width, default_height) = catalog::default_size(&part.kind);
    let (mut width, mut height) = pair(part, "size").unwrap_or((0.0, 0.0));
    if width > 0.0 && height > 0.0 {
        return (width, height);
    }

    let pad = padding_of(part);
    let (auto_width, auto_height) = match part.kind.as_str() {
        "label" => {
            let (w, h) = measure(says(part).as_deref().unwrap_or(""), text_px(part));
            (w + pad[0] + pad[2], h + pad[1] + pad[3])
        }
        "button" | "toggle" => {
            let (w, h) = measure(says(part).as_deref().unwrap_or(""), text_px(part));
            (w + 24.0 + pad[0] + pad[2], (h + 14.0).max(28.0) + pad[1] + pad[3])
        }
        "stack" | "grid" | "collapsible" | "group" | "form" if depth < MAX_DEPTH => {
            let flow = flow_of(part);
            let inner: Vec<(f32, f32)> = children(shape, Some(part.name.as_str()))
                .into_iter()
                .filter(|child| !is_hidden(child))
                .map(|child| intrinsic(shape, child, measure, depth + 1))
                .collect();
            if inner.is_empty() {
                (default_width, default_height)
            } else {
                let (w, h) = match flow {
                    Flow::Stack { horizontal: true, spacing } => (
                        inner.iter().map(|size| size.0).sum::<f32>() + spacing * (inner.len() - 1) as f32,
                        inner.iter().map(|size| size.1).fold(0.0, f32::max),
                    ),
                    Flow::Grid { columns, spacing } => {
                        let rows = inner.len().div_ceil(columns);
                        let cell_w = inner.iter().map(|size| size.0).fold(0.0, f32::max);
                        let cell_h = inner.iter().map(|size| size.1).fold(0.0, f32::max);
                        (
                            cell_w * columns.min(inner.len()) as f32 + spacing * (columns.min(inner.len()) - 1) as f32,
                            cell_h * rows as f32 + spacing * (rows - 1) as f32,
                        )
                    }
                    Flow::Stack { spacing, .. } => (
                        inner.iter().map(|size| size.0).fold(0.0, f32::max),
                        inner.iter().map(|size| size.1).sum::<f32>() + spacing * (inner.len() - 1) as f32,
                    ),
                    Flow::Free => (default_width, default_height),
                };
                (w + pad[0] + pad[2], h + pad[1] + pad[3])
            }
        }
        _ => (default_width, default_height),
    };

    if width <= 0.0 {
        width = auto_width;
    }
    if height <= 0.0 {
        height = auto_height;
    }
    (width, height)
}

fn place(
    shape: &LayoutShape,
    parent: Option<&str>,
    content: Rect,
    flow: Flow,
    depth: usize,
    measure: Measure,
    out: &mut Vec<PreviewNode>,
) {
    if depth > MAX_DEPTH {
        return;
    }

    let mut cursor = 0.0f32;
    let mut column = 0usize;
    let mut row_top = 0.0f32;
    let mut row_height = 0.0f32;

    for part in children(shape, parent) {
        let hidden = is_hidden(part);
        let (mut width, mut height) = intrinsic(shape, part, measure, depth);
        let fill = lit(part, "fill").and_then(|value| value.as_word().map(str::to_owned)).unwrap_or_default();
        let fills_across = matches!(fill.as_str(), "horizontal" | "both");
        let fills_down = matches!(fill.as_str(), "vertical" | "both");

        let anchor = origin_of(part, "anchor");
        let (pos_x, pos_y) = pair(part, "pos").unwrap_or((0.0, 0.0));

        let (x, y) = match flow {
            Flow::Free => {
                if fills_across {
                    width = content.width;
                }
                if fills_down {
                    height = content.height;
                }
                let a = anchor.unwrap_or((0.5, 0.5));
                let p = origin_of(part, "pivot").unwrap_or(a);
                (
                    content.x + a.0 * content.width - p.0 * width + pos_x,
                    content.y + a.1 * content.height - p.1 * height - pos_y,
                )
            }
            Flow::Stack { horizontal, spacing } => {
                let a = anchor.unwrap_or((0.0, 0.0));
                if horizontal {
                    if fills_down {
                        height = content.height;
                    }
                    if fills_across {
                        width = (content.width - cursor).max(0.0);
                    }
                    let at = (content.x + cursor, content.y + a.1 * (content.height - height).max(0.0));
                    if !hidden {
                        cursor += width + spacing;
                    }
                    at
                } else {
                    if fills_across {
                        width = content.width;
                    }
                    if fills_down {
                        height = (content.height - cursor).max(0.0);
                    }
                    let at = (content.x + a.0 * (content.width - width).max(0.0), content.y + cursor);
                    if !hidden {
                        cursor += height + spacing;
                    }
                    at
                }
            }
            Flow::Grid { columns, spacing } => {
                let cell = ((content.width - spacing * (columns - 1) as f32) / columns as f32).max(0.0);
                if pair(part, "size").is_none_or(|size| size.0 <= 0.0) || fills_across {
                    width = cell;
                }
                let at = (content.x + column as f32 * (cell + spacing), content.y + row_top);
                if !hidden {
                    row_height = row_height.max(height);
                    column += 1;
                    if column >= columns {
                        column = 0;
                        row_top += row_height + spacing;
                        row_height = 0.0;
                    }
                }
                at
            }
        };

        let rect = Rect::new(x, y, width.max(0.0), height.max(0.0));
        let code: Vec<String> = part
            .properties
            .iter()
            .filter(|(_, value)| parse_literal(value).is_code())
            .map(|(key, _)| key.clone())
            .collect();
        out.push(PreviewNode {
            name: part.name.clone(),
            kind: part.kind.clone(),
            parent: parent.map(str::to_owned),
            depth,
            rect,
            text: says(part),
            fill: lit(part, "color").and_then(|value| value.as_color()),
            outline: lit(part, "outline").and_then(|value| value.as_color()),
            hidden,
            code,
        });

        let pad = padding_of(part);
        let inner = Rect::new(
            rect.x + pad[0],
            rect.y + pad[1],
            (rect.width - pad[0] - pad[2]).max(0.0),
            (rect.height - pad[1] - pad[3]).max(0.0),
        );
        place(shape, Some(part.name.as_str()), inner, flow_of(part), depth + 1, measure, out);
    }
}

/// Where a component sits in what it is inside of, for writing `pos` and `size` back after a handle moved it. `parent`
/// is the rectangle the parent has on the screen (`None` for a component on the screen itself).
pub fn placement_of(shape: &LayoutShape, name: &str, parent: Option<Rect>, design: (f32, f32)) -> Option<super::placing::Placement> {
    let part = shape.find(name)?;
    let holder = part.parent().and_then(|holder| shape.find(holder));
    let ordered = holder.is_some_and(|holder| !matches!(flow_of(holder), Flow::Free));
    let content = match (holder, parent) {
        (Some(holder), Some(rect)) => {
            let pad = padding_of(holder);
            Rect::new(
                rect.x + pad[0],
                rect.y + pad[1],
                (rect.width - pad[0] - pad[2]).max(0.0),
                (rect.height - pad[1] - pad[3]).max(0.0),
            )
        }
        _ => Rect::new(0.0, 0.0, design.0, design.1),
    };
    let anchor = origin_of(part, "anchor").unwrap_or((0.5, 0.5));
    let pivot = origin_of(part, "pivot").unwrap_or(anchor);
    Some(super::placing::Placement { anchor, pivot, content, ordered })
}

/// The content rectangle of a component: its rectangle inside of its padding.
pub fn content_of(part: &LayoutPart, rect: Rect) -> Rect {
    let pad = padding_of(part);
    Rect::new(
        rect.x + pad[0],
        rect.y + pad[1],
        (rect.width - pad[0] - pad[2]).max(0.0),
        (rect.height - pad[1] - pad[3]).max(0.0),
    )
}

/* The layout as the engine builds it */

/// A layout built by the engine into a [`Ui`] of its own, for a layout the host trusts. Read-only: it paints and is
/// asked where things are, and is given no input.
pub struct LivePreview {
    ui: Rc<RefCell<Ui>>,
    layout: LayoutView,
    size: (f32, f32),
    hidden: HashSet<(usize, usize)>,
    /// How solid the hidden ones were before.
    solid: HashMap<(usize, usize), f32>,
    /// Evaluated property values for each component, by its 1-based `(line, column)`.
    values: HashMap<(usize, usize), Vec<(String, String)>>,
}

fn collect_values(part: &TreePart, out: &mut HashMap<(usize, usize), Vec<(String, String)>>) {
    let entries: Vec<_> = part
        .properties
        .iter()
        .filter(|(key, _)| !part.unknown.contains(key))
        .map(|(key, value)| {
            let text = match value {
                HidlValue::String(text) => text.clone(),
                other => horizon::hidl::write_value(other),
            };
            (key.clone(), text)
        })
        .collect();
    if !entries.is_empty() {
        out.entry(part.at).or_insert(entries);
    }
    for child in &part.children {
        collect_values(child, out);
    }
}

impl LivePreview {
    /// Builds a layout. `path` is its file, if it is in one: other layouts are read from the folder of that, and
    /// pictures from the folder of the project.
    pub fn build(text: &str, path: Option<&Path>, design: (f32, f32)) -> Result<Self, String> {
        let base = path.and_then(Path::parent);
        let files = |name: &str| LayoutDocument::parse(&read_include(base, name)?).map(Arc::new);
        let tree = LayoutDocument::parse(text)?.preview(&files)?;
        let mut values = HashMap::new();
        collect_values(&tree.root, &mut values);
        let project = path.and_then(|path| path.ancestors().find(|folder| folder.join("project.hor").is_file()));
        let assets = project.or(base).map(|folder| Rc::new(Pictures(folder.to_path_buf())) as Rc<dyn AssetResolver>);

        let mut ui = Ui::new();
        let layout = LayoutView::build(&mut ui, tree, assets)?;
        let design = if design.0 >= 1.0 && design.1 >= 1.0 { design } else { USUAL_DESIGN };
        ui.update(&InputState::default(), Rect::new(0.0, 0.0, design.0, design.1), 0.0);

        Ok(Self {
            ui: Rc::new(RefCell::new(ui)),
            layout,
            size: design,
            hidden: HashSet::new(),
            solid: HashMap::new(),
            values,
        })
    }

    /// What a property evaluated to in the preview, for the component written at a line and a column (1-based).
    pub fn value_at(&self, place: (usize, usize), key: &str) -> Option<&str> {
        self.values.get(&place)?.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str())
    }

    /// The screen the layout is laid out on.
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// Where the component written at a line and a column (1-based) is on that screen.
    pub fn rect_at(&self, place: (usize, usize)) -> Option<Rect> {
        let (_, id) = self.layout.places().iter().find(|(at, _)| *at == place)?;
        self.ui.borrow().bounds(*id)
    }

    /// Where the component written at a line and a column is, and whether the program shows it.
    pub fn place_at(&self, place: (usize, usize)) -> Option<(Rect, bool)> {
        let (_, id) = self.layout.places().iter().find(|(at, _)| *at == place)?;
        let ui = self.ui.borrow();
        Some((ui.bounds(*id)?, ui.is_visible(*id)))
    }

    /// The layout as it was built, to draw it.
    pub fn ui(&self) -> Rc<RefCell<Ui>> {
        Rc::clone(&self.ui)
    }

    /// Leaves out the components that are written at these places, and shows all others again.
    pub fn hide(&mut self, places: HashSet<(usize, usize)>) {
        if places == self.hidden {
            return;
        }
        let mut ui = self.ui.borrow_mut();
        for (place, id) in self.layout.places() {
            if places.contains(place) && !self.hidden.contains(place) {
                self.solid.insert(*place, ui.opacity(*id));
                ui.set_opacity(*id, 0.0);
            } else if let Some(solid) = self.solid.remove(place).filter(|_| !places.contains(place)) {
                ui.set_opacity(*id, solid);
            }
        }
        drop(ui);
        self.hidden = places;
    }
}

/// The pictures of a project, by their paths from its folder.
struct Pictures(PathBuf);

impl AssetResolver for Pictures {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(inside(path)?)).ok()
    }
}

/// A path that doesn't lead out of the folder it is in.
fn inside(name: &str) -> Option<&Path> {
    let path = Path::new(name);
    let safe = path.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    (safe && !path.is_absolute()).then_some(path)
}

/// An include read from inside of the folder of the layout: a relative path with no way out of it.
fn read_include(base: Option<&Path>, name: &str) -> Result<String, String> {
    let Some(base) = base else {
        return Err(format!("'{name}' can't be included: the layout isn't saved to a file"));
    };
    let Some(relative) = inside(name) else {
        return Err(format!("'{name}' is outside the layout's folder"));
    };
    std::fs::read_to_string(base.join(relative)).map_err(|error| format!("'{name}' can't be read: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_is_what_a_game_lays_out_with_the_samples() {
        let text = "layout\n@preview { scene.Hero.coins: 7 }\nstack hud {\n    anchor: top_left,\n    padding: 10,\n    \
                    label coins { text: $\"COINS {scene.Hero.coins}\" },\n    spacer gap { size: 40x20 },\n}\n";
        let mut live = LivePreview::build(text, None, (800.0, 600.0)).unwrap();
        let (coins, gap) = (live.rect_at((6, 5)).unwrap(), live.rect_at((7, 5)).unwrap());
        assert_eq!((coins.x, coins.y, gap.width, gap.height), (10.0, 10.0, 40.0, 20.0));
        assert!(gap.y >= coins.y + coins.height);
        assert_eq!(live.place_at((6, 5)), Some((coins, true)));
        live.hide(HashSet::from([(6, 5)]));
        live.hide(HashSet::from([(7, 5)]));
        let shown = |live: &LivePreview, place| {
            let (_, id) = *live.layout.places().iter().find(|(at, _)| *at == place).unwrap();
            live.ui().borrow().opacity(id)
        };
        assert_eq!((shown(&live, (6, 5)), shown(&live, (7, 5))), (1.0, 0.0), "only what is hidden now is out of sight");
        let error = LivePreview::build("let a = compositor.stack({});", None, (0.0, 0.0)).err().unwrap();
        assert!(error.contains("layout"), "{error}");
    }

    #[test]
    fn a_layout_has_the_room_that_a_game_gives_it() {
        let made = |fit: &str| {
            let text = format!("layout\n@design {{ size: (1600, 900){fit} }}\npanel hud {{ fill: both }}\n");
            made_for(&text).unwrap()
        };
        assert_eq!(made_for("layout\npanel hud { fill: both }\n").unwrap(), None);
        assert_eq!(room_on(None, (800.0, 600.0)), (800.0, 600.0));
        // It keeps its proportions and stands in the middle, or it takes the whole screen.
        assert_eq!(room_on(made(""), (3200.0, 900.0)), (1600.0, 900.0));
        assert_eq!(room_on(made(", fit: stretch"), (3200.0, 900.0)), (3200.0, 900.0));
        assert_eq!(room_on(made(", fit: stretch"), (800.0, 600.0)), (1600.0, 1200.0));
        assert!(made_for("layout\npanel hud {").is_err());
    }

    #[test]
    fn nothing_is_read_from_outside() {
        assert!(inside("images/a.png").is_some());
        assert!(inside("../a.png").is_none() && inside("/etc/passwd").is_none());
    }
}
