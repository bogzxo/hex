//! The "Sprite & Anim" tab of the dock: slices a sprite sheet into a grid of frames, plays a run
//! of them, and writes the run down as a clip of a `.hor` sprite sheet the engine loads.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Instant;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Filter, Image};
use horizon_ui::Paint;

use super::{Hit, Region, thumbs};
use horizon_ui::look::parts::{self, Face, Variant};
use horizon_ui::look::{Icon, OFF, State as Touch, corner, line, space, text};
use crate::words::counted;

/// How much of the width the playing frame takes at most, and the least that it and the sheet have.
const PREVIEW_SHARE: f32 = 0.24;
const PREVIEW: f32 = 48.0;
const SHEET: f32 = 120.0;
/// A number with its name, and how much of that is the name.
const NUMBER: f32 = 190.0;
const NAME_SHARE: f32 = 0.45;
/// How many numbers stand below each other.
const IN_A_COLUMN: usize = 4;
/// How strongly the frames of the clip are colored, and the one that is shown.
const IN_CLIP: f32 = OFF * 0.35;
const NOW: f32 = OFF;

/// The first line of a sheet this editor wrote; only such a file is written over.
const HEADER: &str = "// Written by the HexRS clip editor.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    CellW,
    CellH,
    Columns,
    Rows,
    First,
    Count,
    Fps,
}

impl Control {
    const ALL: [(Self, &str); 7] = [
        (Self::CellW, "Cell width"),
        (Self::CellH, "Cell height"),
        (Self::Columns, "Columns"),
        (Self::Rows, "Rows"),
        (Self::First, "First frame"),
        (Self::Count, "Frames"),
        (Self::Fps, "FPS"),
    ];
}

#[derive(Default)]
struct State {
    path: Option<PathBuf>,
    image: Option<Image>,
    cell: (u32, u32),
    first: u32,
    count: u32,
    fps: u32,
    looped: bool,
    paused: bool,
    /// The frame a paused preview holds.
    held: u32,
    started: Option<Instant>,
    /// The shown number of each control, made when one changes.
    values: [String; 7],
    size: String,
}

impl State {
    fn image_size(&self) -> (u32, u32) {
        self.image
            .as_ref()
            .map_or((1, 1), |image| (image.width(), image.height()))
    }

    fn grid(&self) -> (u32, u32) {
        let (width, height) = self.image_size();
        (
            (width / self.cell.0.max(1)).max(1),
            (height / self.cell.1.max(1)).max(1),
        )
    }

    fn value(&self, control: Control) -> u32 {
        match control {
            Control::CellW => self.cell.0,
            Control::CellH => self.cell.1,
            Control::Columns => self.grid().0,
            Control::Rows => self.grid().1,
            Control::First => self.first,
            Control::Count => self.count,
            Control::Fps => self.fps,
        }
    }

    /// Brings every number inside what the picture allows and makes the shown text again.
    fn settle(&mut self) {
        let (width, height) = self.image_size();
        self.cell = (self.cell.0.clamp(1, width), self.cell.1.clamp(1, height));
        let (columns, rows) = self.grid();
        let total = columns * rows;
        self.first = self.first.min(total.saturating_sub(1));
        self.count = self.count.clamp(1, total - self.first);
        self.fps = self.fps.clamp(1, 60);
        for (slot, (control, _)) in Control::ALL.iter().enumerate() {
            let value = self.value(*control).to_string();
            self.values[slot] = value;
        }
        self.size = format!("{width} \u{d7} {height} px \u{b7} {}", counted(total as usize, "cell"));
    }

    /// Where frame `index` of the sheet starts, in texels.
    fn origin(&self, index: u32) -> (u32, u32) {
        let columns = self.grid().0;
        (index % columns * self.cell.0, index / columns * self.cell.1)
    }

    fn frame(&self) -> u32 {
        if self.paused {
            return self.held.min(self.count.saturating_sub(1));
        }
        let steps = self.started.map_or(0, |at| {
            (at.elapsed().as_secs_f32() * self.fps as f32) as u32
        });
        if self.looped {
            steps % self.count.max(1)
        } else {
            steps.min(self.count.saturating_sub(1))
        }
    }
}

/// A name as a `.hor` object key can have it.
fn identifier(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    if !out.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        out.insert(0, '_');
    }
    out
}

#[derive(Default)]
pub(super) struct AnimEditor {
    state: RefCell<State>,
}

impl AnimEditor {
    /// Shows `path`, sliced into square frames when it is a strip of them.
    fn open(&self, path: &Path) {
        let mut state = self.state.borrow_mut();
        if state.path.as_deref() == Some(path) {
            return;
        }
        let image = std::fs::metadata(path)
            .ok()
            .filter(|file| file.len() <= 32 * 1024 * 1024)
            .and_then(|_| Image::load(path, Filter::Nearest).ok());
        let (width, height) = image
            .as_ref()
            .map_or((1, 1), |image| (image.width(), image.height()));
        // A strip of square frames is the usual sheet.
        let strip = width >= height * 2 && width % height == 0;
        let cell = (if strip { height } else { width }, height);
        state.path = Some(path.to_owned());
        state.image = image;
        state.cell = cell;
        state.first = 0;
        state.count = u32::MAX;
        state.fps = 8;
        state.looped = true;
        state.paused = false;
        state.held = 0;
        state.started = Some(Instant::now());
        state.settle();
    }

    /// Changes a number by `by` steps.
    pub fn step(&self, control: Control, by: i32) {
        let mut state = self.state.borrow_mut();
        let next = |value: u32| value.saturating_add_signed(by);
        let (width, height) = state.image_size();
        match control {
            Control::CellW => state.cell.0 = next(state.cell.0),
            Control::CellH => state.cell.1 = next(state.cell.1),
            Control::Columns => {
                let columns = next(state.grid().0).clamp(1, width);
                state.cell.0 = width / columns;
            }
            Control::Rows => {
                let rows = next(state.grid().1).clamp(1, height);
                state.cell.1 = height / rows;
            }
            Control::First => state.first = next(state.first),
            Control::Count => state.count = next(state.count),
            Control::Fps => state.fps = next(state.fps),
        }
        state.started = Some(Instant::now());
        state.settle();
    }

    pub fn toggle_loop(&self) {
        let mut state = self.state.borrow_mut();
        state.looped = !state.looped;
        state.started = Some(Instant::now());
    }

    pub fn toggle_play(&self) {
        let mut state = self.state.borrow_mut();
        if state.paused {
            state.paused = false;
            state.started = Some(Instant::now());
        } else {
            state.held = state.frame();
            state.paused = true;
        }
    }

    /// The clip as a sprite sheet, with the name its sprite has.
    fn sheet(&self) -> Option<(String, String)> {
        let state = self.state.borrow();
        let path = state.path.as_deref()?;
        state.image.as_ref()?;
        let file = path.file_name()?.to_str()?;
        let stem = identifier(path.file_stem()?.to_str()?);
        let clip = format!("{stem}_clip");
        let (width, height) = state.cell;
        let (columns, _) = state.grid();
        let (column, row) = (state.first % columns, state.first / columns);
        // Frames of one row are a step apart; others are listed one by one.
        let steps = if column + state.count <= columns {
            format!("step: ({width}, 0), frames: {}", state.count)
        } else {
            let listed: Vec<String> = (state.first + 1..state.first + state.count)
                .map(|index| {
                    let (x, y) = state.origin(index);
                    format!("({x}, {y})")
                })
                .collect();
            format!("frames: [{}]", listed.join(", "))
        };
        let source = format!(
            "{HEADER}\nlet sheet = {{\n    images: {{\n        {stem}: {{\n            file: {},\n            cell: ({width}, {height}),\n            sprites: {{\n                {clip}: {{ cell: ({column}, {row}), {steps}, time: {}, repeat: {} }},\n            }},\n        }},\n    }},\n}};\n",
            super::document::quoted(file),
            1.0 / state.fps as f32,
            u8::from(!state.looped),
        );
        Some((clip, source))
    }

    /// The text to copy: the sheet with this clip.
    pub fn snippet(&self) -> Option<String> {
        self.sheet().map(|(_, source)| source)
    }

    /// Writes `<picture>.sheet.hor` beside the picture, and says where and what the sprite is
    /// called. A file someone else wrote is left alone.
    pub fn save_sheet(&self) -> Result<(PathBuf, String), String> {
        let (clip, source) = self.sheet().ok_or("Select a sprite in Assets first")?;
        let picture = self.state.borrow().path.clone().ok_or("No image")?;
        let path = picture.with_extension("sheet.hor");
        match std::fs::read_to_string(&path) {
            Ok(existing) if !existing.starts_with(HEADER) => {
                return Err(format!(
                    "{} was not written by this editor; copy the clip into it instead",
                    path.display()
                ));
            }
            _ => {}
        }
        std::fs::write(&path, source).map_err(|error| error.to_string())?;
        Ok((path, clip))
    }

    /// `line` is what the tabs leave of their line.
    pub fn paint(
        &self,
        ctx: &mut Paint<'_>,
        (line, body): (Rect, Rect),
        path: Option<&Path>,
        pointer: Option<Vec2>,
        hits: &mut Vec<Region>,
    ) {
        let t = ctx.theme;
        let says = |ctx: &mut Paint<'_>, said: &str| {
            let row = Rect::new(body.x, body.y, body.width, t.rows().list);
            parts::word(ctx.canvas, ctx.font, row, said, text::NAME, t.quiet());
        };
        let Some(path) = path else { return says(ctx, "Select a sprite in Assets") };
        self.open(path);
        let state = self.state.borrow();
        let Some(image) = &state.image else { return says(ctx, "This file can't be shown as frames") };
        paint_tools(ctx, line, &state, pointer, hits);

        let cell = Vec2::new(state.cell.0 as f32, state.cell.1 as f32);
        // The playing frame.
        let side = body.height.min(body.width * PREVIEW_SHARE).max(PREVIEW);
        let preview = Rect::new(body.x, body.y, side, side);
        thumbs::checkerboard(ctx.canvas, t, preview);
        let frame = state.frame();
        let (x, y) = state.origin(state.first + frame);
        let source = Rect::from_min_size(Vec2::new(x as f32, y as f32), cell);
        ctx.canvas.sprite(image, source, thumbs::fit(preview, cell), Color::WHITE);
        ctx.canvas.stroke_rect(preview, 0.0, line::THIN, t.line());

        // The whole sheet with its grid. The frames of the clip are colored.
        let numbers = NUMBER * 2.0 + space::STEP;
        let room = Rect::new(
            preview.right() + space::STEP,
            body.y,
            (body.width - side - numbers - space::STEP * 2.0).max(SHEET),
            body.height,
        );
        let size = image.size();
        let scale = (room.width / size.x).min(room.height / size.y);
        let sheet = Rect::from_min_size(room.min(), size * scale);
        thumbs::checkerboard(ctx.canvas, t, sheet);
        ctx.canvas.image(image, sheet, Color::WHITE);
        let (columns, rows) = state.grid();
        let shown = cell * scale;
        ctx.canvas.clipped(sheet, |canvas| {
            for index in state.first..state.first + state.count.min(512) {
                let (x, y) = state.origin(index);
                let min = sheet.min() + Vec2::new(x as f32, y as f32) * scale;
                let strength = if index == state.first + frame { NOW } else { IN_CLIP };
                canvas.fill_rect(Rect::from_min_size(min, shown), t.accent.with_alpha(strength));
            }
            if shown.min_element() >= space::TIGHT {
                for column in 1..=columns.min(128) {
                    let x = sheet.x + column as f32 * shown.x;
                    canvas.line(Vec2::new(x, sheet.y), Vec2::new(x, sheet.bottom()), line::THIN, t.line());
                }
                for row in 1..=rows.min(128) {
                    let y = sheet.y + row as f32 * shown.y;
                    canvas.line(Vec2::new(sheet.x, y), Vec2::new(sheet.right(), y), line::THIN, t.line());
                }
            }
        });
        ctx.canvas.stroke_rect(sheet, 0.0, line::THIN, t.line());

        // The numbers, in two columns.
        let rows = t.rows();
        let left = (body.right() - numbers).max(room.x + SHEET + space::STEP);
        for (slot, (control, title)) in Control::ALL.into_iter().enumerate() {
            let [column, row] = [slot / IN_A_COLUMN, slot % IN_A_COLUMN].map(|at| at as f32);
            let place = Rect::new(left + column * (NUMBER + space::STEP), body.y + row * rows.line, NUMBER, rows.line);
            paint_number(ctx, place, (control, title, &state.values[slot]), pointer, hits);
        }
        let below = Rect::new(left, body.y + IN_A_COLUMN as f32 * rows.line, numbers, rows.line);
        parts::word(ctx.canvas, ctx.font, below, &state.size, text::SIDE, t.quiet());
        if !state.paused && state.count > 1 {
            let elapsed =
                state.started.map_or(0.0, |at| at.elapsed().as_secs_f32()) * state.fps as f32;
            // A clip that plays once stops asking at its last frame.
            if state.looped || (elapsed as u32) < state.count {
                ctx.redraw_after((1.0 - elapsed.fract()) / state.fps as f32);
            }
        }
    }
}

/// Play and Loop for the preview, and what is done with the clip.
fn paint_tools(ctx: &mut Paint<'_>, mut line: Rect, state: &State, pointer: Option<Vec2>, hits: &mut Vec<Region>) {
    let play = if state.paused { ("Play", Icon::PLAY) } else { ("Pause", Icon::PAUSE) };
    let looped = if state.looped { Variant::Chosen } else { Variant::Ghost };
    for (hit, face, weight, hint) in [
        (Hit::ClipApply, Face::text("Apply to Entity"), Variant::Secondary, "Save the sheet and give it to the selected entity's Sprite2D"),
        (Hit::ClipSave, Face::text("Save Sheet"), Variant::Secondary, "Write <image>.sheet.hor beside the image"),
        (Hit::ClipCopy, Face::text("Copy"), Variant::Ghost, "Copy the sprite sheet with this clip"),
        (Hit::ClipLoop, Face::text("Loop"), looped, "Repeat the clip"),
        (Hit::ClipPlay, Face::text(play.0).with_icon(play.1), Variant::Ghost, "Play or pause the preview"),
    ] {
        let wide = parts::button_width(ctx.font, face, weight);
        if wide > line.width {
            return;
        }
        let place = parts::at_end(&mut line, wide);
        let state = Touch::over(pointer.is_some_and(|point| place.contains(point)));
        parts::button(ctx.canvas, ctx.font, ctx.theme, place, face, weight, state);
        hits.push(Region::new(place, hit, hint));
    }
}

/// A number with its name before it, and a button at each end of its field.
fn paint_number(
    ctx: &mut Paint<'_>,
    row: Rect,
    (control, title, value): (Control, &str, &str),
    pointer: Option<Vec2>,
    hits: &mut Vec<Region>,
) {
    let (t, font) = (ctx.theme, ctx.font);
    let high = t.rows().field;
    let names = Rect::new(row.x, row.y, row.width * NAME_SHARE, row.height);
    parts::word(ctx.canvas, font, names, title, text::NAME, t.quiet());
    let field = Rect::new(names.right(), row.center().y - high * 0.5, row.width - names.width, high);
    parts::field(ctx.canvas, t, field, true, Touch::Rest);
    parts::word_in_middle(ctx.canvas, font, field, value, text::NAME, t.ink());
    for (x, sign, by, hint) in [
        (field.x, "\u{2212}", -1, "Less (Shift: by 8)"),
        (field.right() - high, "+", 1, "More (Shift: by 8)"),
    ] {
        let place = Rect::new(x, field.y, high, high);
        let is_over = pointer.is_some_and(|point| place.contains(point));
        if is_over {
            ctx.canvas.rounded_rect(place, corner::FIELD, t.filled());
        }
        parts::word_in_middle(ctx.canvas, font, place, sign, text::NAME, if is_over { t.ink() } else { t.quiet() });
        hits.push(Region::new(place, Hit::ClipStep(control, by), hint));
    }
}
