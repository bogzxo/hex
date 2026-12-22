//! The "Sprite & Anim" tab of the dock: slices a sprite sheet into a grid of frames, plays a run
//! of them, and writes the run down as a clip of a `.hor` sprite sheet the engine loads.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Instant;

use glam::Vec2;
use horizon_core::{Color, Rect};
use horizon_graphics::{Filter, Image};
use horizon_ui::Paint;

use super::{Hit, Region, label, thumbs};

/// The first line of a sheet this editor wrote; only such a file is written over.
const HEADER: &str = "// Written by the Hex clip editor.";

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
        self.size = format!("{width} \u{d7} {height} px \u{b7} {total} cells");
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
    /// Shows `path`, sliced as `hint` says when an entity gives a frame size.
    fn open(&self, path: &Path, hint: Option<Vec2>) {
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
        let cell = hint
            .filter(|cell| cell.x >= 1.0 && cell.y >= 1.0)
            .map(|cell| (cell.x as u32, cell.y as u32))
            // A strip of square frames is the usual sheet.
            .unwrap_or(if width >= height * 2 && width % height == 0 {
                (height, height)
            } else {
                (width, height)
            });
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
            format!("step: vec({width}, 0), frames: {}", state.count)
        } else {
            let listed: Vec<String> = (state.first + 1..state.first + state.count)
                .map(|index| {
                    let (x, y) = state.origin(index);
                    format!("vec({x}, {y})")
                })
                .collect();
            format!("frames: [{}]", listed.join(", "))
        };
        let source = format!(
            "{HEADER}\nlet sheet = {{\n    images: {{\n        {stem}: {{\n            file: {},\n            cell: vec({width}, {height}),\n            sprites: {{\n                {clip}: {{ cell: vec({column}, {row}), {steps}, time: {}, repeat: {} }}\n            }}\n        }}\n    }}\n}};\n",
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

    /// The frame size of the slicer.
    pub fn cell(&self) -> Option<Vec2> {
        let state = self.state.borrow();
        state.image.as_ref()?;
        Some(Vec2::new(state.cell.0 as f32, state.cell.1 as f32))
    }

    /// Writes `<picture>.sheet.hor` beside the picture, and says where and what the sprite is
    /// called. A file someone else wrote is left alone.
    pub fn save_sheet(&self) -> Result<(PathBuf, String), String> {
        let (clip, source) = self.sheet().ok_or("Select a sprite in Assets first")?;
        let picture = self.state.borrow().path.clone().ok_or("No picture")?;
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

    pub fn paint(
        &self,
        ctx: &mut Paint<'_>,
        body: Rect,
        path: Option<&Path>,
        hint: Option<Vec2>,
        hits: &mut Vec<Region>,
    ) {
        let t = ctx.theme;
        let font = ctx.font;
        let Some(path) = path else {
            label(
                ctx.canvas,
                font,
                "Select a sprite in Assets",
                body.x,
                body.y,
                t.readable_muted(),
            );
            return;
        };
        self.open(path, hint);
        let state = self.state.borrow();
        let Some(image) = &state.image else {
            label(
                ctx.canvas,
                font,
                "No raster preview for this sprite",
                body.x,
                body.y,
                t.readable_muted(),
            );
            return;
        };
        let cell = Vec2::new(state.cell.0 as f32, state.cell.1 as f32);
        // The playing frame.
        let side = body.height.min(body.width * 0.24).max(48.0);
        let preview = Rect::new(body.x, body.y, side, side);
        thumbs::checkerboard(ctx.canvas, t, preview);
        let frame = state.frame();
        let (x, y) = state.origin(state.first + frame);
        ctx.canvas.sprite(
            image,
            Rect::from_min_size(Vec2::new(x as f32, y as f32), cell),
            thumbs::fit(preview, cell),
            Color::WHITE,
        );
        ctx.canvas.stroke_rect(preview, 0.0, 1.0, t.hairline());

        // The whole sheet with its grid; the frames of the clip are tinted.
        let room = Rect::new(
            preview.right() + 12.0,
            body.y,
            (body.width - side - 12.0 - 440.0).max(120.0),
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
                let playing = index == state.first + frame;
                canvas.fill_rect(
                    Rect::from_min_size(min, shown),
                    t.accent.with_alpha(if playing { 0.35 } else { 0.14 }),
                );
            }
            if shown.x >= 4.0 && shown.y >= 4.0 {
                for column in 1..=columns.min(128) {
                    let x = sheet.x + column as f32 * shown.x;
                    canvas.line(
                        Vec2::new(x, sheet.y),
                        Vec2::new(x, sheet.bottom()),
                        1.0,
                        t.hairline_strong(),
                    );
                }
                for row in 1..=rows.min(128) {
                    let y = sheet.y + row as f32 * shown.y;
                    canvas.line(
                        Vec2::new(sheet.x, y),
                        Vec2::new(sheet.right(), y),
                        1.0,
                        t.hairline_strong(),
                    );
                }
            }
        });
        ctx.canvas.stroke_rect(sheet, 0.0, 1.0, t.accent);

        // The numbers, in two columns.
        let left = body.right() - 420.0;
        for (slot, (control, title)) in Control::ALL.into_iter().enumerate() {
            let origin = Vec2::new(
                left + (slot / 4) as f32 * 210.0,
                body.y + (slot % 4) as f32 * 26.0,
            );
            label(ctx.canvas, font, title, origin.x, origin.y + 4.0, t.text);
            let less = Rect::new(origin.x + 92.0, origin.y, 24.0, 23.0);
            let value = Rect::new(less.right() + 2.0, origin.y, 46.0, 23.0);
            let more = Rect::new(value.right() + 2.0, origin.y, 24.0, 23.0);
            for (rect, sign, by, hint) in [
                (less, "\u{2212}", -1, "Less (Shift: by 8)"),
                (more, "+", 1, "More (Shift: by 8)"),
            ] {
                ctx.canvas.rounded_rect(rect, 4.0, t.raised());
                label(ctx.canvas, font, sign, rect.x + 8.0, rect.y + 3.0, t.text);
                hits.push(Region::new(rect, Hit::ClipStep(control, by), hint));
            }
            ctx.canvas.rounded_rect(value, 4.0, t.sunken());
            label(
                ctx.canvas,
                font,
                &state.values[slot],
                value.x + 6.0,
                value.y + 3.0,
                t.text,
            );
        }
        let origin = Vec2::new(left + 210.0, body.y + 3.0 * 26.0);
        let mut x = origin.x;
        for (hit, text, hint, width) in [
            (
                Hit::ClipPlay,
                if state.paused { "Play" } else { "Pause" },
                "Play or hold the preview",
                58.0,
            ),
            (
                Hit::ClipLoop,
                if state.looped {
                    "Loop \u{2713}"
                } else {
                    "Loop"
                },
                "Repeat the clip",
                66.0,
            ),
        ] {
            let rect = Rect::new(x, origin.y, width, 23.0);
            ctx.canvas.rounded_rect(rect, 4.0, t.raised());
            label(ctx.canvas, font, text, rect.x + 8.0, rect.y + 3.0, t.text);
            hits.push(Region::new(rect, hit, hint));
            x += width + 4.0;
        }
        let mut x = left;
        for (hit, text, hint, width) in [
            (
                Hit::ClipCopy,
                "Copy .hor clip",
                "Copy the sprite sheet with this clip",
                112.0,
            ),
            (
                Hit::ClipSave,
                "Save sheet",
                "Write <picture>.sheet.hor beside the picture",
                92.0,
            ),
            (
                Hit::ClipApply,
                "Apply to entity",
                "Save the sheet and give it to the selected entity's Sprite2D",
                116.0,
            ),
        ] {
            let rect = Rect::new(x, body.y + 4.0 * 26.0 + 2.0, width, 23.0);
            ctx.canvas.rounded_rect(rect, 4.0, t.raised());
            ctx.canvas.stroke_rect(rect, 4.0, 1.0, t.hairline_strong());
            label(ctx.canvas, font, text, rect.x + 8.0, rect.y + 3.0, t.text);
            hits.push(Region::new(rect, hit, hint));
            x += width + 4.0;
        }
        label(
            ctx.canvas,
            font,
            &state.size,
            left,
            body.y + 5.0 * 26.0 + 4.0,
            t.readable_muted(),
        );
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
