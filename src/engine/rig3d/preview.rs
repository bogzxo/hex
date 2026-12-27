//! The player character's walk on the model of the Rig Editor, in a corner of the viewport. It goes by the bone mapping as it is
//! right now, so a knee that bends to the side is seen before anything is saved.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use glam::Vec2;
use horizon::graphics::GpuLayer;
use horizon::motion::{self, ByHand, Carry, Mapping, MotionError, carry_over};
use horizon::render3d::nanite::mesh3d::import::{FolderFiles, NoFiles};
use horizon::render3d::nanite::mesh3d::rig::Clip;
use horizon_core::Rect;
use horizon_ui::Paint;

use super::super::character::FIGURE;
use super::super::label;
use super::super::stage3d::paint_layer;
use horizon_ui::look::parts::fit;

pub(super) const LAYER: GpuLayer = GpuLayer(3);
/// The clip of the player character that is shown.
const WALK: &str = "walk";
const SIZE: Vec2 = Vec2::new(190.0, 240.0);
const EDGE: f32 = 12.0;
/// Without that much room for the viewport it would cover the model.
const ROOM: Vec2 = Vec2::new(520.0, 400.0);

/// What a clip is made of: the bones that the file on the disk maps, which the model is cooked with, and those that are mapped now.
type Bones = [ByHand; 2];

#[derive(Default)]
pub(super) struct Preview {
    makes: Option<Receiver<Result<Clip, String>>>,
    made_of: Option<Bones>,
    clip: Option<Arc<Clip>>,
    /// Why there is none.
    wrong: Option<String>,
    is_paused: bool,
    seconds: f64,
    last: Option<Instant>,
}

/// The walk as the model would do it.
fn make(root: &Path, model: &str, [cooked, now]: &Bones) -> Result<Clip, String> {
    let says = |error: MotionError| match error {
        MotionError::FourLegs => "No walk preview for quadrupeds".into(),
        MotionError::Unknown { .. } => "A walk preview needs all bones".into(),
        error => error.to_string(),
    };
    let from = motion::read("figure.glb", FIGURE, &NoFiles, &ByHand::default()).map_err(says)?;
    let clip = from.rig.clips.iter().find(|clip| clip.name == WALK).or(from.rig.clips.first()).ok_or("There is no walk")?;
    let cannot = |error: std::io::Error| format!("{model} can't be read: {error}");
    let bytes = std::fs::read(root.join(model)).map_err(cannot)?;
    let files = FolderFiles::in_project(root, model).map_err(cannot)?;
    // The joints have to come in the order that they have in the model as it is cooked.
    let to = motion::read(model, &bytes, &files, cooked).map_err(says)?;
    let [theirs, own] = [Mapping::of(&from.rig, &ByHand::default()).body, Mapping::of(&to.rig, now).body];
    carry_over(&from, &theirs, clip, &to, &own, &Carry::default()).map_err(says)
}

impl Preview {
    /// Goes on, and makes the clip anew when other bones are mapped. Whether there is something new to see.
    pub fn tick(&mut self, root: &Path, model: &str, cooked: &ByHand, now: &ByHand, is_seen: bool) -> bool {
        let before = self.last.replace(Instant::now());
        if is_seen && !self.is_paused && self.clip.is_some() {
            self.seconds += before.map_or(0.0, |before| before.elapsed().as_secs_f64().min(0.25));
        }
        let mut is_new = false;
        if let Some(makes) = &self.makes {
            let made = match makes.try_recv() {
                Err(TryRecvError::Empty) => return false,
                Ok(made) => made,
                Err(TryRecvError::Disconnected) => Err("The walk could not be made".into()),
            };
            (self.makes, is_new) = (None, true);
            (self.clip, self.wrong) = match made {
                Ok(clip) => (Some(Arc::new(clip)), None),
                Err(why) => (None, Some(why)),
            };
        }
        let is_same = self.made_of.as_ref().is_some_and(|[before, then]| before == cooked && then == now);
        if !is_same {
            let bones = [cooked.clone(), now.clone()];
            self.made_of = Some(bones.clone());
            let (send, receive) = channel();
            let (root, model, failed): (PathBuf, _, _) = (root.to_owned(), model.to_owned(), send.clone());
            let work = move || drop(send.send(make(&root, &model, &bones)));
            if let Err(error) = std::thread::Builder::new().name("walk".into()).spawn(work) {
                let _ = failed.send(Err(format!("There is no thread for it: {error}")));
            }
            self.makes = Some(receive);
        }
        is_new
    }

    pub fn is_busy(&self) -> bool {
        self.makes.is_some()
    }

    /// The clip and how far it is.
    pub fn clip(&self) -> Option<(&Arc<Clip>, f32)> {
        Some((self.clip.as_ref()?, self.seconds as f32))
    }

    pub fn plays(&self) -> bool {
        self.clip.is_some() && !self.is_paused
    }

    /// A click on it stops it or lets it go on.
    pub fn press(&mut self) {
        self.is_paused = !self.is_paused;
    }

    /// Where it is shown in the viewport, if that is large enough.
    pub fn area(&self, view: Rect) -> Option<Rect> {
        let fits = view.width >= ROOM.x && view.height >= ROOM.y && self.clip.is_some();
        fits.then(|| Rect::new(view.right() - SIZE.x - EDGE, view.bottom() - SIZE.y - EDGE, SIZE.x, SIZE.y))
    }

    pub fn paint(&self, ctx: &mut Paint<'_>, view: Rect) {
        let theme = *ctx.theme;
        let Some(area) = self.area(view) else {
            if let Some(why) = self.wrong.as_ref().filter(|_| view.width >= ROOM.x) {
                let text = fit(ctx.font, why, 13.0, SIZE.x * 1.6);
                let size = ctx.font.measure(&text, 13.0);
                let at = Vec2::new(view.right() - size.x - EDGE - 8.0, view.bottom() - size.y - EDGE - 5.0);
                // On a floor in the sun nobody could read it without that.
                ctx.canvas.fill_rect(Rect::new(at.x - 8.0, at.y - 5.0, size.x + 16.0, size.y + 10.0), theme.surface);
                label(ctx.canvas, ctx.font, &text, at.x, at.y, theme.quiet());
            }
            return;
        };
        paint_layer(ctx, LAYER, area);
        ctx.canvas.stroke_rect(area, 0.0, 1.0, theme.border);
        label(ctx.canvas, ctx.font, if self.is_paused { "Walk, paused" } else { "Walk" }, area.x + 8.0, area.y + 6.0, theme.text);
    }
}
