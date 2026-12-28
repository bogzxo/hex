//! The "Sprite & Anim" tab of the dock: slices a sprite sheet into a grid of frames, plays a run
//! of them, and writes the run down as a clip of a `.hor` sprite sheet the engine loads.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use horizon_graphics::{Filter, Image};
use horizon_ui::EventCtx;
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, Holds, Page, PageRow};
use horizon_ui::look::Icon;
use horizon_ui::look::parts::Variant;
use horizon_ui::sprite_sheet::{SheetClip, SpriteSheetView};
use horizon_ui::units::Unit;
use horizon_ui::view::Parts;

use crate::words::counted;

pub(super) const TOOLS: &str = "clip tools";
pub(super) const SHEET: &str = "sheet";
/// The numbers at the left and at the right of the sheet.
pub(super) const GRID: &str = "grid";
pub(super) const RUN: &str = "run";
/// The buttons.
pub(super) const PLAY: &str = "play";
pub(super) const LOOP: &str = "loop";
pub(super) const COPY: &str = "copy";
pub(super) const SAVE: &str = "save";
pub(super) const APPLY: &str = "apply";

/// How wide the numbers are at each side.
const NUMBERS: f32 = 216.0;
/// The largest file that is opened, and the most frames in a second.
const LARGEST: u64 = 32 * 1024 * 1024;
const FASTEST: u32 = 60;
/// How soon to look again whether an image was read, in seconds.
const LOOKS: f32 = 0.02;

/// The first line of a sheet this editor wrote; only such a file is written over.
const HEADER: &str = "// Written by the Hex clip editor.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    CellWidth,
    CellHeight,
    Columns,
    Rows,
    First,
    Count,
    Speed,
}

impl Control {
    /// What the page calls it, which is its name there as well.
    const ALL: [(Self, &str); 7] = [
        (Self::CellWidth, "Cell width"),
        (Self::CellHeight, "Cell height"),
        (Self::Columns, "Columns"),
        (Self::Rows, "Rows"),
        (Self::First, "First frame"),
        (Self::Count, "Frames"),
        (Self::Speed, "FPS"),
    ];
    /// So many of them are about the grid, and the others about the frames that play.
    const OF_GRID: usize = 4;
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

/// An image that is read beside the interface. `None` comes back for one that can't be shown.
type Reading = Receiver<Option<Image>>;

fn read(path: PathBuf) -> Option<Reading> {
    let (tell, image) = channel();
    let work = move || {
        let is_small = std::fs::metadata(&path).is_ok_and(|file| file.len() <= LARGEST);
        // Nobody listens any more when another one was chosen meanwhile.
        let _ = tell.send(is_small.then(|| Image::load(&path, Filter::Nearest).ok()).flatten());
    };
    std::thread::Builder::new().name("sprite sheet".into()).spawn(work).ok().map(|_| image)
}

#[derive(Default)]
pub(super) struct AnimEditor {
    path: Option<PathBuf>,
    image: Option<Image>,
    reading: Option<Reading>,
    clip: SheetClip,
    is_paused: bool,
}

impl AnimEditor {
    /// Follows the sprite that is chosen, and takes its image once it is read. Whether there is something else to show.
    pub fn follow(&mut self, sprite: Option<&Path>, ctx: &mut EventCtx) -> bool {
        let is_other = self.path.as_deref() != sprite;
        if is_other {
            *self = Self { path: sprite.map(Path::to_owned), reading: sprite.and_then(|path| read(path.to_owned())), ..Self::default() };
        }
        let Some(reading) = &self.reading else { return is_other };
        match reading.try_recv() {
            Err(TryRecvError::Empty) => {
                ctx.redraw_after(LOOKS);
                return is_other;
            }
            image => {
                self.reading = None;
                self.show(image.ok().flatten());
            }
        }
        true
    }

    /// Slices an image into square frames when it is a strip of them, which is the usual sheet.
    fn show(&mut self, image: Option<Image>) {
        self.image = image;
        let [width, height] = self.size();
        let is_strip = width >= height * 2 && width % height == 0;
        let cell = [if is_strip { height } else { width }, height];
        self.clip = SheetClip { cell, count: u32::MAX, ..SheetClip::default() };
        self.settle();
    }

    fn size(&self) -> [u32; 2] {
        self.image.as_ref().map_or([1, 1], |image| [image.width(), image.height()])
    }

    fn cells(&self) -> u32 {
        let [columns, rows] = self.clip.grid(self.size());
        columns * rows
    }

    /// Brings every number inside what the image allows.
    fn settle(&mut self) {
        let size = self.size();
        for (cell, most) in self.clip.cell.iter_mut().zip(size) {
            *cell = (*cell).clamp(1, most);
        }
        let cells = self.cells();
        self.clip.first = self.clip.first.min(cells.saturating_sub(1));
        self.clip.count = self.clip.count.clamp(1, cells - self.clip.first);
        self.clip.speed = self.clip.speed.clamp(1.0, FASTEST as f32);
    }

    /// What a number is, and what it is at the least and at the most.
    fn number(&self, control: Control) -> [u32; 3] {
        let ([width, height], cells) = (self.size(), self.cells());
        let [columns, rows] = self.clip.grid([width, height]);
        match control {
            Control::CellWidth => [self.clip.cell[0], 1, width],
            Control::CellHeight => [self.clip.cell[1], 1, height],
            Control::Columns => [columns, 1, width],
            Control::Rows => [rows, 1, height],
            Control::First => [self.clip.first, 0, cells - 1],
            Control::Count => [self.clip.count, 1, cells - self.clip.first],
            Control::Speed => [self.clip.speed as u32, 1, FASTEST],
        }
    }

    /// Somebody wrote another number.
    pub fn set(&mut self, name: &str, value: f64) {
        let Some((control, _)) = Control::ALL.iter().find(|(_, own)| *own == name) else { return };
        let [_, least, most] = self.number(*control);
        let value = (value.max(0.0) as u32).clamp(least, most);
        let [width, height] = self.size();
        match control {
            Control::CellWidth => self.clip.cell[0] = value,
            Control::CellHeight => self.clip.cell[1] = value,
            Control::Columns => self.clip.cell[0] = width / value,
            Control::Rows => self.clip.cell[1] = height / value,
            Control::First => self.clip.first = value,
            Control::Count => self.clip.count = value,
            Control::Speed => self.clip.speed = value as f32,
        }
        self.settle();
    }

    /// The clip begins with this cell of the sheet.
    pub fn begin_at(&mut self, cell: usize) {
        self.clip.first = cell as u32;
        self.settle();
    }

    /// It ends with this one.
    pub fn end_at(&mut self, cell: usize) {
        self.clip.count = (cell as u32 + 1).saturating_sub(self.clip.first);
        self.settle();
    }

    pub fn toggle_loop(&mut self) {
        self.clip.repeats = !self.clip.repeats;
    }

    pub fn toggle_play(&mut self) {
        self.is_paused = !self.is_paused;
    }

    /// The clip as a sprite sheet, with the name its sprite has.
    fn sheet(&self) -> Option<(String, String)> {
        let path = self.path.as_deref()?;
        self.image.as_ref()?;
        let file = path.file_name()?.to_str()?;
        let stem = identifier(path.file_stem()?.to_str()?);
        let name = format!("{stem}_clip");
        let (clip, size) = (&self.clip, self.size());
        let ([width, height], [columns, _]) = (clip.cell, clip.grid(size));
        let (column, row) = (clip.first % columns, clip.first / columns);
        // Frames of one row are a step apart; others are listed one by one.
        let steps = if column + clip.count <= columns {
            format!("step: ({width}, 0), frames: {}", clip.count)
        } else {
            let listed: Vec<String> = (clip.first + 1..clip.first + clip.count)
                .map(|frame| {
                    let [x, y] = clip.origin(frame, size);
                    format!("({x}, {y})")
                })
                .collect();
            format!("frames: [{}]", listed.join(", "))
        };
        let source = format!(
            "{HEADER}\nlet sheet = {{\n    images: {{\n        {stem}: {{\n            file: {},\n            cell: ({width}, {height}),\n            sprites: {{\n                {name}: {{ cell: ({column}, {row}), {steps}, time: {}, repeat: {} }},\n            }},\n        }},\n    }},\n}};\n",
            super::document::quoted(file),
            1.0 / clip.speed,
            u8::from(!clip.repeats),
        );
        Some((name, source))
    }

    /// The text to copy: the sheet with this clip.
    pub fn snippet(&self) -> Option<String> {
        self.sheet().map(|(_, source)| source)
    }

    /// Writes `<image>.sheet.hor` beside the image, and says where and what the sprite is
    /// called. A file someone else wrote is left alone.
    pub fn save_sheet(&self) -> Result<(PathBuf, String), String> {
        let (name, source) = self.sheet().ok_or("No sprite selected in Assets")?;
        let path = self.path.as_ref().ok_or("No image")?.with_extension("sheet.hor");
        match std::fs::read_to_string(&path) {
            Ok(existing) if !existing.starts_with(HEADER) => {
                return Err(format!(
                    "Can't overwrite {}: not written by the clip editor. Copy the clip into it instead.",
                    path.display()
                ));
            }
            _ => {}
        }
        std::fs::write(&path, source).map_err(|error| error.to_string())?;
        Ok((path, name))
    }

    /// Some of the numbers as a small page.
    fn page(&self, id: &str, controls: &[(Control, &str)]) -> Page {
        let row = |(control, name): &(Control, &str)| {
            let [value, least, most] = self.number(*control).map(f64::from);
            let holds = Holds::Number { value, range: [least, most], step: 1.0, unit: Unit::NONE, has_slider: false, is_whole: true };
            Block::Row(PageRow::new(*name, *name, holds))
        };
        Page { is_small: true, blocks: controls.iter().map(row).collect(), ..Page::new(id, "", "") }
    }

    pub fn build(&self, parts: &mut Parts<'_>) {
        let has_image = self.image.is_some();
        if has_image {
            let play = if self.is_paused { ("Play", Icon::PLAY) } else { ("Pause", Icon::PAUSE) };
            parts.along();
            parts.tools(
                TOOLS,
                vec![
                    Tool::new(PLAY, play.0).with_icon(Some(play.1)).among(&["Play", "Pause"]),
                    Tool::new(LOOP, "Loop").chosen(self.clip.repeats).with_tip("Repeat the clip"),
                    Tool::new(COPY, "Copy").with_tip("Copy the source of the sprite sheet").apart(),
                    Tool::new(SAVE, "Save Sheet").with_variant(Variant::Secondary).with_tip("Write <image>.sheet.hor next to the image"),
                    Tool::new(APPLY, "Apply to Entity")
                        .with_variant(Variant::Secondary)
                        .with_tip("Save the sheet and assign it to the Sprite2D of the selected entity"),
                ],
            );
        }
        parts.below();
        if has_image {
            parts.details(GRID, self.page(GRID, &Control::ALL[..Control::OF_GRID]));
            parts.beside(NUMBERS);
        }
        let empty = match (&self.path, &self.reading) {
            (None, _) => "Select a sprite in Assets",
            (_, Some(_)) => "",
            _ => "Can't read this image",
        };
        parts.own(SHEET, None, SpriteSheetView::new, |view| {
            view.set_empty(empty);
            view.show(self.image.as_ref(), self.clip, self.is_paused);
        });
        if has_image {
            let [width, height] = self.size();
            let mut page = self.page(RUN, &Control::ALL[Control::OF_GRID..]);
            page.blocks.push(Block::quiet(format!("{width} \u{d7} {height} px, {}", counted(self.cells() as usize, "cell"))));
            parts.aside(NUMBERS);
            parts.details(RUN, page);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(width: u32, height: u32) -> AnimEditor {
        let mut editor = AnimEditor { path: Some("art/walk cycle.png".into()), ..AnimEditor::default() };
        editor.show(Image::from_rgba(width, height, vec![255; (width * height * 4) as usize], Filter::Nearest).ok());
        editor
    }

    #[test]
    fn a_strip_is_sliced_into_squares_and_numbers_stay_inside_the_image() {
        let mut editor = editor(64, 16);
        assert_eq!((editor.clip.cell, editor.clip.count), ([16, 16], 4));
        editor.set("Columns", 8.0);
        assert_eq!((editor.clip.cell, editor.clip.count), ([8, 16], 4));
        editor.set("First frame", 6.0);
        assert_eq!((editor.clip.first, editor.clip.count), (6, 2), "there are only two after it");
        editor.set("Frames", 90.0);
        editor.set("FPS", 0.0);
        assert_eq!((editor.clip.count, editor.clip.speed), (2, 1.0));
        editor.begin_at(1);
        editor.end_at(3);
        assert_eq!((editor.clip.first, editor.clip.count), (1, 3));
    }

    #[test]
    fn the_sheet_says_where_each_frame_is() {
        let mut editor = editor(64, 32);
        editor.set("Cell width", 16.0);
        editor.set("Cell height", 16.0);
        editor.begin_at(1);
        editor.end_at(2);
        let source = editor.snippet().unwrap();
        assert!(source.contains("walk_cycle_clip: { cell: (1, 0), step: (16, 0), frames: 2, time: 0.125, repeat: 0 }"), "{source}");
        editor.end_at(4);
        assert!(editor.snippet().unwrap().contains("frames: [(32, 0), (48, 0), (0, 16)]"));
    }
}
