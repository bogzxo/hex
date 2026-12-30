//! The panels of the Rig Editor: the bar at the top, the humanoid with the list below it, and the inspector.

use glam::Vec2;
use horizon::motion::{MappedBy, MappingState, Role};
use horizon::physics3d::Bend3D;
use horizon_core::{Color, Rect};
use horizon_ui::{Paint, Theme};

use horizon_ui::dialogs::wrap_lines as wrap;
use super::super::{Button, icon, label, pill, tool_button};
use super::humanoid::{self, Shape};
use super::page::{Page, PageModel};
use super::{Part, Press, RigEditor, Row, Slider, Spot, Stage, title};
use horizon_ui::look::parts::fit;

const BAR: f32 = 38.0;
const FOOT: f32 = 26.0;
/// The panel on the left and the one on the right.
const SIDES: [f32; 2] = [268.0, 288.0];
/// The least that is left for the viewport.
const LEAST: f32 = 240.0;
const FIGURE: f32 = 236.0;
/// A row of a list, a line of text and a button.
const ROW: f32 = 24.0;
const LINE: f32 = 18.0;
const BUTTON: f32 = 26.0;
/// A slider with its name above the track.
const SLIDE: f32 = 42.0;
/// How far a bone in the hierarchy is moved in for each one above it, and how often at most.
const STEP: f32 = 9.0;
const DEEPEST: usize = 9;
const PAD: f32 = 12.0;

pub(in super::super) struct Layout {
    pub bar: Rect,
    pub left: Rect,
    /// What is left for the viewport.
    pub view: Rect,
    pub right: Rect,
    pub foot: Rect,
}

pub(in super::super) fn layout(area: Rect) -> Layout {
    let height = (area.height - BAR - FOOT).max(0.0);
    let share = ((area.width - LEAST) / (SIDES[0] + SIDES[1])).clamp(0.0, 1.0);
    let [left, right] = SIDES.map(|width| width * share);
    let top = area.y + BAR;
    Layout {
        bar: Rect::new(area.x, area.y, area.width, BAR.min(area.height)),
        left: Rect::new(area.x, top, left, height),
        view: Rect::new(area.x + left, top, area.width - left - right, height),
        right: Rect::new(area.right() - right, top, right, height),
        foot: Rect::new(area.x, top + height, area.width, FOOT.min((area.height - BAR).max(0.0))),
    }
}

/// The color of a state, and the sign that says the same without color.
pub(super) fn sign(state: MappingState, theme: &Theme) -> (Color, &'static str, &'static str) {
    match state {
        MappingState::Mapped => (theme.success, "check", "\u{2713}"),
        MappingState::NeedsReview => (theme.warning(), "question", "?"),
        MappingState::Missing => (theme.danger, "error", "!"),
        MappingState::Optional => (theme.quiet(), "dash", "\u{2013}"),
    }
}

fn word(state: MappingState) -> &'static str {
    match state {
        MappingState::Mapped => "mapped",
        MappingState::NeedsReview => "needs review",
        MappingState::Missing => "missing",
        MappingState::Optional => "optional",
    }
}

/// A size as one reads it.
pub(super) fn metres(size: f32) -> String {
    match size {
        size if size >= 1.0 => format!("{size:.2} m"),
        size if size >= 0.1 => format!("{:.0} cm", size * 100.0),
        size => format!("{:.1} cm", size * 100.0),
    }
}

/// The line below the panels, with what there is to know.
fn foot(ctx: &mut Paint<'_>, area: Rect, (says, is_bad): (String, bool)) {
    let ink = if is_bad { ctx.theme.danger } else { ctx.theme.quiet() };
    ctx.canvas.fill_rect(area, ctx.theme.surface);
    let says = fit(ctx.font, &says, 13.0, area.width - PAD * 2.0);
    label(ctx.canvas, ctx.font, &says, area.x + PAD, area.y + 5.0, ink);
}

/// Paints everything beside the viewport and the panels of a page, and notes what can be clicked.
pub(super) fn paint_page(ctx: &mut Paint<'_>, area: Rect, page: Page, model: &dyn PageModel, spots: &mut Vec<Spot>) {
    let parts = layout(area);
    for side in [parts.left, parts.right] {
        ctx.canvas.fill_rect(side, ctx.theme.surface);
    }
    foot(ctx, parts.foot, model.status());
    let mut bar = Bar::new(ctx, spots, parts.bar, page);
    let [undo, redo] = model.steps();
    if bar.tool("Undo", look(undo), Press::Undo, "Ctrl+Z") && bar.tool("Redo", look(redo), Press::Redo, "Ctrl+Y") {
        bar.save(&model.title(), model.is_changed(), "Save the changed files (Ctrl+S)".into());
    }
}

fn look(can: bool) -> Button {
    if can { Button::Plain } else { Button::Off }
}

/// Paints one button beside the other, from the left.
struct Bar<'a, 'b, 'c> {
    ctx: &'a mut Paint<'b>,
    spots: &'c mut Vec<Spot>,
    area: Rect,
    x: f32,
}

impl<'a, 'b, 'c> Bar<'a, 'b, 'c> {
    /// Begins with the pages of the editor.
    fn new(ctx: &'a mut Paint<'b>, spots: &'c mut Vec<Spot>, area: Rect, page: Page) -> Self {
        ctx.canvas.fill_rect(area, ctx.theme.surface);
        let mut bar = Self { ctx, spots, area, x: area.x + PAD };
        for own in Page::ALL {
            bar.pill(own.name(), own == page, Press::Page(own), own.hint());
        }
        bar.ctx.canvas.fill_rect(Rect::new(bar.x + 4.0, area.y + 11.0, 1.0, area.height - 22.0), bar.ctx.theme.line());
        bar.x += 13.0;
        bar
    }

    fn place(&mut self, text: &str) -> Rect {
        let rect = Rect::new(self.x, self.area.y + 6.0, self.ctx.font.measure(text, 13.0).x + 20.0, BUTTON);
        self.x += rect.width + 4.0;
        rect
    }

    fn pill(&mut self, text: &str, is_chosen: bool, press: Press, hint: &str) {
        let rect = self.place(text);
        if is_chosen {
            pill(self.ctx, rect, text, true);
        } else {
            tool_button(self.ctx, rect, text, Button::Plain, false);
        }
        self.spots.push(Spot { area: rect, press, hint: hint.into() });
    }

    /// Whether there was room for it.
    fn tool(&mut self, text: &str, look: Button, press: Press, hint: &str) -> bool {
        let rect = self.place(text);
        if rect.right() > self.area.right() - PAD {
            return false;
        }
        tool_button(self.ctx, rect, text, look, false);
        self.spots.push(Spot { area: rect, press, hint: hint.into() });
        true
    }

    /// The button at the right, with the name of the file before it.
    fn save(&mut self, file: &str, is_changed: bool, hint: String) {
        let save = Rect::new(self.area.right() - PAD - 60.0, self.area.y + 6.0, 60.0, BUTTON);
        if save.x < self.x {
            return;
        }
        let Paint { font, theme, .. } = *self.ctx;
        tool_button(self.ctx, save, "Save", look(is_changed), false);
        self.spots.push(Spot { area: save, press: Press::Save, hint });
        let name = fit(font, file.rsplit('/').next().unwrap_or(file), 13.0, (save.x - self.x - 16.0).max(0.0));
        let wide = font.measure(&name, 13.0).x;
        label(self.ctx.canvas, font, &name, save.x - wide - 8.0, self.area.y + 11.0, theme.quiet());
    }
}

/// Paints one thing below the other.
struct Column<'a, 'b, 'c> {
    ctx: &'a mut Paint<'b>,
    spots: &'c mut Vec<Spot>,
    area: Rect,
    y: f32,
}

impl Column<'_, '_, '_> {
    fn width(&self) -> f32 {
        self.area.width - PAD * 2.0
    }

    fn left(&self) -> f32 {
        self.area.x + PAD
    }

    fn row(&mut self, height: f32) -> Rect {
        let rect = Rect::new(self.left(), self.y, self.width(), height);
        self.y += height;
        rect
    }

    fn room(&self) -> f32 {
        (self.area.bottom() - self.y - PAD).max(0.0)
    }

    fn heading(&mut self, text: &str) {
        self.y += 8.0;
        let rect = self.row(LINE + 6.0);
        let text = fit(self.ctx.font, text, 13.0, rect.width);
        label(self.ctx.canvas, self.ctx.font, &text, rect.x, rect.y, self.ctx.theme.text);
        self.ctx.canvas.fill_rect(Rect::new(rect.x, rect.bottom() - 4.0, rect.width, 1.0), self.ctx.theme.line());
    }

    fn text(&mut self, text: &str, ink: Color) {
        for line in wrap(self.ctx.font, text, 13.0, self.width()) {
            let rect = self.row(LINE);
            label(self.ctx.canvas, self.ctx.font, &line, rect.x, rect.y, ink);
        }
        self.y += 4.0;
    }

    fn button(&mut self, text: &str, look: Button, press: Press, hint: &str) {
        let rect = self.row(BUTTON);
        self.y += 6.0;
        tool_button(self.ctx, rect, &fit(self.ctx.font, text, 13.0, rect.width - 12.0), look, false);
        self.spots.push(Spot { area: rect, press, hint: hint.into() });
    }

    fn slider(&mut self, name: &str, slider: Slider, says: &str, share: f32, hint: &str) {
        let rect = self.row(SLIDE);
        let (font, theme) = (self.ctx.font, self.ctx.theme);
        label(self.ctx.canvas, font, name, rect.x, rect.y, theme.quiet());
        let wide = font.measure(says, 13.0).x;
        label(self.ctx.canvas, font, says, rect.right() - wide, rect.y, theme.text);
        let track = Rect::new(rect.x, rect.y + 24.0, rect.width, 4.0);
        self.ctx.canvas.rounded_rect(track, 2.0, theme.filled());
        let filled = Rect::new(track.x, track.y, track.width * share, track.height);
        self.ctx.canvas.rounded_rect(filled, 2.0, theme.accent);
        self.ctx.canvas.circle(Vec2::new(filled.right(), track.center().y), 6.0, theme.text);
        // It is easier to take hold of than it is thick.
        let area = Rect::new(track.x, track.y - 8.0, track.width, 20.0);
        self.spots.push(Spot { area, press: Press::Slide(slider), hint: hint.into() });
    }
}

impl RigEditor {
    /// Paints everything beside the viewport, and notes what can be clicked. Later spots lie above earlier ones.
    pub fn paint(&self, ctx: &mut Paint<'_>, area: Rect, spots: &mut Vec<Spot>) {
        let parts = layout(area);
        self.paint_bar(ctx, parts.bar, spots);
        for side in [parts.left, parts.right] {
            ctx.canvas.fill_rect(side, ctx.theme.surface);
        }
        foot(ctx, parts.foot, self.wrong.as_ref().map_or_else(|| self.status(), |why| (format!("{why}."), true)));
        if self.edit.is_none() || parts.left.width < SIDES[0] * 0.5 {
            return;
        }
        self.paint_left(ctx, parts.left, spots);
        self.paint_right(ctx, parts.right, spots);
    }

    fn paint_bar(&self, ctx: &mut Paint<'_>, bar: Rect, spots: &mut Vec<Spot>) {
        let mut bar = Bar::new(ctx, spots, bar, Page::Rig);
        for stage in Stage::ALL {
            bar.pill(stage.name(), self.stage == stage, Press::Stage(stage), stage.hint());
        }
        let Some(edit) = &self.edit else { return };
        for (text, button, press, hint) in [
            ("Undo", look(edit.can_undo()), Press::Undo, "Ctrl+Z"),
            ("Redo", look(edit.can_redo()), Press::Redo, "Ctrl+Y"),
            ("Mirror", if self.mirror { Button::On } else { Button::Plain }, Press::Mirror, "Applies each edit to the opposite side as well"),
            ("Auto-Map", look(!edit.file().bones.is_empty()), Press::AutoMap, "Discards manual mappings and maps all bones again"),
        ] {
            if !bar.tool(text, button, press, hint) {
                return;
            }
        }
        let file = self.file();
        bar.save(&file, edit.is_changed(), format!("Save the differences from auto-mapping to {file} (Ctrl+S)"));
    }

    fn is_generic(&self) -> bool {
        self.edit.as_ref().is_some_and(|edit| edit.anatomy().four_legs)
    }

    fn paint_left(&self, ctx: &mut Paint<'_>, area: Rect, spots: &mut Vec<Spot>) {
        let (dim, theme) = (ctx.theme.quiet(), *ctx.theme);
        let mut column = Column { ctx, spots, area, y: area.y };
        let generic = self.is_generic();
        column.heading(match self.stage {
            Stage::BoneMapping if generic => "Generic Rig",
            Stage::BoneMapping => "Humanoid Bones",
            Stage::Ragdoll => "Colliders",
        });
        if generic && self.stage == Stage::BoneMapping {
            let says = "Quadruped model: humanoid clips can't be retargeted. Its own clips and the ragdoll work.";
            return column.text(says, theme.text);
        }
        if !generic && column.room() > FIGURE + ROW * 6.0 {
            let room = column.row(FIGURE);
            self.paint_humanoid(column.ctx, room, column.spots);
        }
        if self.stage == Stage::BoneMapping {
            let [mapped, review, missing, _] = self.counts();
            let rect = column.row(LINE + 4.0);
            let mut x = rect.x;
            for (count, state) in [(missing, MappingState::Missing), (review, MappingState::NeedsReview), (mapped, MappingState::Mapped)] {
                if count > 0 {
                    let (color, name, glyph) = sign(state, &theme);
                    let text = format!("{count} {}", if state == MappingState::NeedsReview { "to review" } else { word(state) });
                    icon(column.ctx.canvas, column.ctx.font, Rect::new(x, rect.y - 1.0, 16.0, LINE), name, glyph, color);
                    label(column.ctx.canvas, column.ctx.font, &text, x + 19.0, rect.y, dim);
                    x += column.ctx.font.measure(&text, 13.0).x + 29.0;
                }
            }
        }
        let rows = self.rows();
        let list = Rect::new(area.x, column.y, area.width, (area.bottom() - column.y).max(0.0));
        let chosen = rows.iter().position(|row| Some(row.part) == self.part);
        self.paint_list(column.ctx, list, 0, rows.len(), chosen, |ctx, at, rect| {
            self.paint_row(ctx, &rows[at], rect, column.spots);
        });
    }

    fn paint_row(&self, ctx: &mut Paint<'_>, row: &Row, rect: Rect, spots: &mut Vec<Spot>) {
        let (color, name, glyph) = sign(row.state, ctx.theme);
        let mut x = rect.x + 6.0;
        if self.stage == Stage::BoneMapping {
            icon(ctx.canvas, ctx.font, Rect::new(x, rect.y, 16.0, rect.height), name, glyph, color);
            x += 21.0;
        }
        let half = (rect.right() - x) * 0.55;
        let text = if row.edited && self.stage == Stage::Ragdoll { format!("{} *", row.title) } else { row.title.clone() };
        label(ctx.canvas, ctx.font, &fit(ctx.font, &text, 13.0, half - 6.0), x, rect.y + 4.0, ctx.theme.text);
        let is_named = matches!(row.part, Part::Role(_));
        if is_named {
            let bone = fit(ctx.font, &row.bone, 13.0, rect.right() - x - half - 6.0);
            label(ctx.canvas, ctx.font, &bone, x + half, rect.y + 4.0, ctx.theme.quiet());
        }
        let hint = match (self.stage, row.bone.is_empty()) {
            (Stage::BoneMapping, true) => format!("{}, {}", row.title, word(row.state)),
            (Stage::BoneMapping, false) => format!("{}, {}: {}", row.title, word(row.state), row.bone),
            (Stage::Ragdoll, _) if row.edited => format!("{}, edited", row.bone),
            (Stage::Ragdoll, _) => row.bone.clone(),
        };
        spots.push(Spot { area: rect, press: Press::Part(row.part), hint });
    }

    fn paint_humanoid(&self, ctx: &mut Paint<'_>, room: Rect, spots: &mut Vec<Spot>) {
        let Some(edit) = &self.edit else { return };
        let mapping = edit.mapping();
        for (text, x) in [("right", room.x), ("left", room.right() - ctx.font.measure("left", 13.0).x)] {
            label(ctx.canvas, ctx.font, text, x, room.y, ctx.theme.quiet());
        }
        let has_collider =
            |role: Role| mapping.body.get(role).is_some_and(|joint| edit.shapes().iter().any(|shape| shape.joint as usize == joint));
        for role in humanoid::parts(&mapping.body, |role| self.stage == Stage::Ragdoll && has_collider(role)) {
            let Some((shape, area)) = humanoid::placed(role, room) else { continue };
            let state = mapping.state(role);
            let has_shape = has_collider(role);
            let color = match self.stage {
                Stage::BoneMapping => sign(state, ctx.theme).0,
                Stage::Ragdoll if has_shape => ctx.theme.accent,
                Stage::Ragdoll => ctx.theme.quiet(),
            };
            let is_faint = state == MappingState::Optional || self.stage == Stage::Ragdoll && !has_shape;
            let chosen = self.part == Some(Part::Role(role));
            let fill = if chosen { ctx.theme.text } else { color.with_alpha(if is_faint { 0.3 } else { 0.85 }) };
            match shape {
                Shape::Circle(at, radius) => ctx.canvas.circle(at, radius, fill),
                Shape::Area(points) => ctx.canvas.fill_convex_polygon(&points, fill),
            }
            // A finger is thinner than a pointer, and so are some of these.
            let area = area.expand(2.0);
            let bone = mapping.body.get(role).map_or("no bone", |joint| self.name_of(joint as u32));
            if self.stage == Stage::BoneMapping || has_shape {
                spots.push(Spot { area, press: Press::Part(Part::Role(role)), hint: format!("{}, {}: {bone}", title(role), word(state)) });
            }
        }
    }

    /// A list that scrolls, of which only the rows that can be seen are painted.
    fn paint_list(&self, ctx: &mut Paint<'_>, area: Rect, which: usize, count: usize, chosen: Option<usize>, mut row: impl FnMut(&mut Paint<'_>, usize, Rect)) {
        let most = (count as f32 * ROW - area.height).max(0.0);
        let mut scrolled = self.scrolled[which].get().clamp(0.0, most);
        if self.reveals[which].replace(false)
            && let Some(chosen) = chosen
        {
            let top = chosen as f32 * ROW;
            if top < scrolled || top + ROW > scrolled + area.height {
                scrolled = (top - (area.height - ROW) * 0.5).clamp(0.0, most);
            }
        }
        self.scrolled[which].set(scrolled);
        let first = (scrolled / ROW).ceil() as usize;
        for at in first..count {
            let rect = Rect::new(area.x + PAD * 0.5, area.y + at as f32 * ROW - scrolled, area.width - PAD, ROW);
            if rect.bottom() > area.bottom() + 0.5 {
                break;
            }
            if Some(at) == chosen {
                ctx.canvas.rounded_rect(rect, 4.0, ctx.theme.selection);
            }
            row(ctx, at, rect);
        }
    }

    /// The wheel turned over one of the lists. Whether there is one.
    pub fn wheel(&self, area: Rect, at: Vec2, pixels: f32) -> bool {
        let parts = layout(area);
        let Some(which) = [parts.left, parts.right].iter().position(|side| side.contains(at)) else { return false };
        // How far it can go is known when it is painted.
        self.scrolled[which].set((self.scrolled[which].get() + pixels).max(0.0));
        true
    }

    fn paint_right(&self, ctx: &mut Paint<'_>, area: Rect, spots: &mut Vec<Spot>) {
        let Some(edit) = &self.edit else { return };
        let theme = *ctx.theme;
        let mut column = Column { ctx, spots, area, y: area.y };
        column.heading(&self.part.map_or_else(|| self.stage.name().to_owned(), |part| self.title_of(part)));
        match (self.stage, self.part) {
            (Stage::BoneMapping, None) if !self.is_generic() => {
                column.text("Bones are mapped automatically. Yellow and red bones need review.", theme.quiet());
                let review = self.to_review().iter().filter(|role| edit.mapping().state(**role) == MappingState::NeedsReview).count();
                if review > 0 {
                    let text = if review == 1 { "Confirm 1 Bone".into() } else { format!("Confirm All {review} Bones") };
                    column.button(&text, Button::Secondary, Press::ConfirmAll, "Confirm the detected mapping");
                }
            }
            (Stage::BoneMapping, Some(Part::Role(role))) => self.paint_mapping(&mut column, role),
            (Stage::BoneMapping, _) => {}
            (Stage::Ragdoll, None) => {
                let says = "Colliders are fitted to the skin weights. Edit those that don't match.";
                column.text(says, theme.quiet());
            }
            (Stage::Ragdoll, Some(_)) => self.paint_ragdoll(&mut column),
        }
        if self.stage == Stage::Ragdoll {
            column.heading("Simulation");
            let (text, look, hint) = if self.is_simulating() {
                ("Stop", Button::On, "Stop and reset the pose (Space or Esc)")
            } else {
                ("Simulate", Button::Secondary, "Drop the model as a ragdoll with the current settings (Space)")
            };
            column.button(text, look, Press::Simulate, hint);
        }
    }

    fn paint_mapping(&self, column: &mut Column<'_, '_, '_>, role: Role) {
        let (Some(edit), Some(rig)) = (&self.edit, &self.rig) else { return };
        let mapping = edit.mapping();
        let state = mapping.state(role);
        let theme = *column.ctx.theme;
        let (color, ..) = sign(state, &theme);
        column.text(&mapping.says(role), if state == MappingState::Mapped || state == MappingState::Optional { theme.quiet() } else { color });
        if state == MappingState::NeedsReview && mapping.body.get(role).is_some() {
            column.button("Confirm", Button::Secondary, Press::Confirm, "Confirm and go to the next bone that needs review (Enter)");
        }
        column.heading("Bone");
        // The first is for a model that has no such bone.
        let now = mapping.body.get(role);
        let is_none = now.is_none() && edit.file().bones.get(&role).is_some_and(String::is_empty);
        let chosen = now.map(|joint| joint + 1).or(is_none.then_some(0));
        let list = Rect::new(column.area.x, column.y, column.area.width, (column.area.bottom() - column.y).max(0.0));
        let spots = &mut *column.spots;
        self.paint_list(column.ctx, list, 1, rig.joints.len() + 1, chosen, |ctx, at, rect| {
            let Some(joint) = at.checked_sub(1) else {
                label(ctx.canvas, ctx.font, "None", rect.x + 6.0, rect.y + 4.0, ctx.theme.quiet());
                return spots.push(Spot { area: rect, press: Press::Bone(None), hint: "The model doesn't have this bone".into() });
            };
            let above = |at: &u32| rig.joints[*at as usize].parent;
            let deep = std::iter::successors(rig.joints[joint].parent, above).take(DEEPEST).count();
            let x = rect.x + 6.0 + deep as f32 * STEP;
            let other = mapping.role_of(joint);
            let ink = if other.is_some_and(|other| other != role) { ctx.theme.quiet() } else { ctx.theme.text };
            let name = fit(ctx.font, &rig.joints[joint].name, 13.0, rect.right() - x - 6.0);
            label(ctx.canvas, ctx.font, &name, x, rect.y + 4.0, ink);
            let hint = match (other, other.and_then(|other| mapping.by.get(&other))) {
                (Some(other), Some(MappedBy::Hand)) => format!("{}, manually mapped to {}", rig.joints[joint].name, title(other)),
                (Some(other), _) => format!("{}, mapped to {}", rig.joints[joint].name, title(other)),
                (None, _) => rig.joints[joint].name.clone(),
            };
            spots.push(Spot { area: rect, press: Press::Bone(Some(joint as u32)), hint });
        });
    }

    fn paint_ragdoll(&self, column: &mut Column<'_, '_, '_>) {
        let theme = *column.ctx.theme;
        let Some(shape) = self.shape().copied() else {
            return column.text("This bone has no collider. It moves with its parent.", theme.quiet());
        };
        let slider = |column: &mut Column<'_, '_, '_>, name: &str, slider: Slider, hint: &str| {
            let Some((value, [low, high])) = self.value(slider) else { return };
            let says = match slider {
                Slider::Radius | Slider::Height => metres(value),
                _ => format!("{value:.0}\u{b0}"),
            };
            column.slider(name, slider, &says, ((value - low) / (high - low).max(1.0e-6)).clamp(0.0, 1.0), hint);
        };
        column.heading("Collider (Capsule)");
        slider(column, "Radius", Slider::Radius, "Radius of the capsule");
        slider(column, "Height", Slider::Height, "Total length including both caps");
        match shape.limit {
            Some(Bend3D::Hinge { .. }) => {
                column.heading("Joint Limits (Hinge)");
                slider(column, "Min", Slider::Min, "Limit against the bend direction");
                slider(column, "Max", Slider::Max, "Limit in the bend direction");
            }
            Some(Bend3D::Ball { .. }) => {
                column.heading("Joint Limits (Ball)");
                slider(column, "Swing", Slider::Swing, "Maximum swing to each side");
            }
            None => {
                column.heading("Joint Limits");
                column.text("The ragdoll starts at this bone, so it has no joint", theme.quiet());
            }
        }
        if self.edit.as_ref().is_some_and(|edit| edit.is_edited(shape.joint)) {
            column.y += 6.0;
            column.button("Reset to Auto", Button::Plain, Press::Reset, "Restore the fitted collider and joint limits");
        }
    }
}
