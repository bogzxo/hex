//! Questions about places of a scene, asked by the names of its entities and answered in a few lines.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use glam::Vec3;
use horizon::bridge::drive::Look;
use horizon_agent::Cancel;
use horizon_agent::answer::Lines;
use serde::Deserialize;

use super::super::breaking::Order as Order3D;
use super::super::cutting::Applied;
use super::super::ruining::AppliedRuin;
use super::super::document::triple;
use super::super::library3d::Library3D;
use super::super::path3d;
use super::super::viewport3d::measure::{Level, Measurer};
use super::edit::Lands;
use super::world::{Map, Stand, Whole};
use super::{Scene, flat};

/// How long the models of a scene are kept after the last question.
const KEPT: Duration = Duration::from_secs(90);
/// The most points that one question has.
pub(super) const MOST_POINTS: usize = 200;
pub(super) const MOST_NEAR: usize = 40;
/// How far from a place something is near it, in metres.
const NEAR: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum What {
    Ground,
    Ray,
    Near,
    Size,
    Along,
    Distance,
}

/// A question, as a call has it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ask {
    pub scene: Option<String>,
    pub what: What,
    #[serde(default)]
    pub points: Vec<Vec<f32>>,
    pub radius: Option<f32>,
    pub entity: Option<String>,
    /// The entity to which a distance is measured.
    pub to: Option<String>,
    pub count: Option<usize>,
    /// Metres to the right of a path, or outwards from its edge when `side` says which one.
    #[serde(default)]
    pub offset: f32,
    pub side: Option<Edge>,
}

/// An edge of a path, as somebody sees it who goes along.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Edge {
    Left,
    Right,
    Both,
}

/// What came of it.
#[derive(Debug)]
pub(crate) enum Measured {
    Text(String),
    /// How far entities go up or down so that they stand on the ground.
    Lifts(Vec<(String, f32)>),
    /// A camera, and where it is in words.
    Stand(Box<(Look, String)>),
    /// What a scene is like, with a map of it.
    World(String, Option<Box<Map>>),
    /// The scene after the operation, and what came of it.
    Changed { text: String, said: Vec<String> },
    Broken { text: String, said: Vec<String>, files: Vec<PathBuf> },
    Cut { text: String, said: Vec<String>, files: Vec<Applied> },
    Ruin { text: String, said: Vec<String>, files: Vec<AppliedRuin> },
}

enum Work {
    Ask(Ask),
    Stand(Stand),
    World(Whole),
    /// What is to stand on something, and what else was placed with it.
    SetDown(Vec<Lands>, Vec<String>),
    Scatter(Vec<String>),
    Break(Vec<(String, Order3D)>),
    Cut(Vec<String>),
    Ruin(Vec<(String, String)>),
    Drop(Vec<String>),
}

/// A question on its way to the thread that knows the scene.
struct Order {
    folder: PathBuf,
    path: PathBuf,
    text: String,
    work: Work,
    cancel: Cancel,
    reply: Sender<Result<Measured, String>>,
}

/// Measures on a thread of its own, because the world of a scene can't go from one thread to another, and because the window
/// goes on meanwhile. It keeps the scene for the next question.
#[derive(Default)]
pub(crate) struct Measuring(Mutex<Option<Sender<Order>>>);

impl Measuring {
    /// Answers a question about the scene that has this text now. `folder` is the one that is open.
    pub(crate) fn ask(&self, folder: &Path, path: &Path, text: String, ask: Ask, cancel: &Cancel) -> Result<String, String> {
        match self.order(folder, path, text, Work::Ask(ask), cancel)? {
            Measured::Text(text) => Ok(text),
            _ => Err("Nothing was measured.".to_owned()),
        }
    }

    /// How far these entities go up or down until they stand on the terrain, or on what each of them names. Nothing stands on what
    /// was `placed` in the same call unless it names that.
    pub(crate) fn set_down(&self, folder: &Path, path: &Path, text: String, lands: Vec<Lands>, placed: Vec<String>, cancel: &Cancel) -> Result<Vec<(String, f32)>, String> {
        match self.order(folder, path, text, Work::SetDown(lands, placed), cancel)? {
            Measured::Lifts(lifts) => Ok(lifts),
            _ => Err("Nothing was measured.".to_owned()),
        }
    }

    /// The camera for a place that hangs on what the scene is like there.
    pub(crate) fn stand(&self, folder: &Path, path: &Path, text: String, stand: Stand, cancel: &Cancel) -> Result<(Look, String), String> {
        match self.order(folder, path, text, Work::Stand(stand), cancel)? {
            Measured::Stand(look) => Ok(*look),
            _ => Err("Nothing was measured.".to_owned()),
        }
    }

    /// Answers a question about the world of a scene, with a map where that says more.
    pub(crate) fn world(&self, folder: &Path, path: &Path, text: String, asked: Whole, cancel: &Cancel) -> Result<(String, Option<Map>), String> {
        match self.order(folder, path, text, Work::World(asked), cancel)? {
            Measured::World(text, map) => Ok((text, map.map(|map| *map))),
            _ => Err("Nothing was measured.".to_owned()),
        }
    }

    /// Places the things of these groups by their recipes. Answers with the text of the scene that has them, and with what was
    /// placed for each group and what wasn't.
    pub(crate) fn scatter(&self, folder: &Path, path: &Path, text: String, groups: Vec<String>, cancel: &Cancel) -> Result<(String, Vec<String>), String> {
        match self.order(folder, path, text, Work::Scatter(groups), cancel)? {
            Measured::Changed { text, said } => Ok((text, said)),
            _ => Err("Nothing was placed.".to_owned()),
        }
    }

    /// Cuts what breaks, simulates it and writes its files. Answers with the scene afterwards, what came of each and any written files.
    pub(crate) fn break_things(&self, folder: &Path, path: &Path, text: String, things: Vec<(String, Order3D)>, cancel: &Cancel) -> Result<(String, Vec<String>, Vec<PathBuf>), String> {
        match self.order(folder, path, text, Work::Break(things), cancel)? {
            Measured::Broken { text, said, files } => Ok((text, said, files)),
            _ => Err("Nothing was cut.".to_owned()),
        }
    }

    pub(crate) fn cut_regions(&self, folder: &Path, path: &Path, text: String, things: Vec<String>, cancel: &Cancel) -> Result<(String, Vec<String>, Vec<Applied>), String> {
        match self.order(folder, path, text, Work::Cut(things), cancel)? {
            Measured::Cut { text, said, files } => Ok((text, said, files)),
            _ => Err("Nothing was cut.".to_owned()),
        }
    }

    pub(crate) fn ruin_entities(&self, folder: &Path, path: &Path, text: String, things: Vec<(String, String)>, cancel: &Cancel) -> Result<(String, Vec<String>, Vec<AppliedRuin>), String> {
        match self.order(folder, path, text, Work::Ruin(things), cancel)? {
            Measured::Ruin { text, said, files } => Ok((text, said, files)),
            _ => Err("Nothing was ruined.".to_owned()),
        }
    }

    /// Lets one group fall together and answers with the scene after it comes to rest.
    pub(crate) fn drop_things(&self, folder: &Path, path: &Path, text: String, things: Vec<String>, cancel: &Cancel) -> Result<(String, Vec<String>), String> {
        match self.order(folder, path, text, Work::Drop(things), cancel)? {
            Measured::Changed { text, said } => Ok((text, said)),
            _ => Err("Nothing was dropped.".to_owned()),
        }
    }

    fn order(&self, folder: &Path, path: &Path, text: String, work: Work, cancel: &Cancel) -> Result<Measured, String> {
        const GONE: &str = "Measuring ended unexpectedly. Try it once more.";
        let (reply, answer) = channel();
        let mut order = Order { folder: folder.to_path_buf(), path: path.to_path_buf(), text, work, cancel: cancel.clone(), reply };
        {
            let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            // The thread ends when nobody has asked for a while.
            if let Some(thread) = &*held {
                match thread.send(order) {
                    Ok(()) => return answer.recv().map_err(|_| GONE.to_owned())?,
                    Err(back) => order = back.0,
                }
            }
            let (send, orders) = channel();
            send.send(order).map_err(|_| GONE.to_owned())?;
            std::thread::Builder::new().name("hex-measure".into()).spawn(move || serve(&orders)).map_err(|why| why.to_string())?;
            *held = Some(send);
        }
        answer.recv().map_err(|_| GONE.to_owned())?
    }
}

/// A scene that was read for a question.
pub(super) struct Known {
    pub(super) scene: Scene,
    pub(super) measurer: Measurer,
}

fn serve(orders: &Receiver<Order>) {
    let mut library: Option<Rc<Library3D>> = None;
    let mut known: Option<Known> = None;
    loop {
        let order = match orders.recv_timeout(KEPT) {
            Ok(order) => order,
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return,
        };
        let answer = (|| {
            let is_same = |known: &Known| known.scene.document.path == order.path && known.scene.text() == order.text && known.measurer.is_fresh() && known.measurer.missing.is_empty();
            if !known.as_ref().is_some_and(is_same) {
                let scene = Scene::read(&order.folder, &order.path, &order.text)?;
                if !scene.is_3d() {
                    // Nothing has to be loaded for a flat one.
                    return match &order.work {
                        Work::Ask(ask) => flat::answer(&scene, ask).map(Measured::Text),
                        Work::Break(_) => Err("Only things in 3D scenes break into chunks.".to_owned()),
                        Work::Drop(_) => Err("Only things in 3D scenes can be dropped.".to_owned()),
                        Work::Cut(_) => Err("Only things in 3D scenes can be cut.".to_owned()),
                        Work::Ruin(_) => Err("Only things in 3D scenes can be turned into ruins.".to_owned()),
                        Work::SetDown(..) | Work::Scatter(_) => Err("Only in a 3D scene are things put on the ground.".to_owned()),
                        Work::Stand(_) => Err("Only a 3D scene is seen from above or by a player.".to_owned()),
                        Work::World(..) => Err("The world is described for 3D scenes. For a flat one use `scene_read`.".to_owned()),
                    };
                }
                // Models that another program wrote anew are read anew.
                if known.take().is_some_and(|known| !known.measurer.is_fresh()) || library.as_ref().is_some_and(|library| library.root != scene.root) {
                    library = None;
                }
                let library = library.get_or_insert_with(|| Library3D::new(&scene.root));
                let measurer = Measurer::new(Rc::clone(library), &scene.document, &|| !order.cancel.is_stopped());
                if order.cancel.is_stopped() {
                    return Err("Stopped.".to_owned());
                }
                known = Some(Known { scene, measurer });
            }
            let goes_on = || !order.cancel.is_stopped();
            // Changed scenes are read again the next time. Their models stay in the library.
            if let Work::Scatter(groups) = &order.work {
                return known.take().ok_or("The scene can't be read.")?.scatter(groups, &goes_on);
            }
            if let Work::Break(things) = &order.work {
                return known.take().ok_or("The scene can't be read.")?.break_things(things, &goes_on);
            }
            if let Work::Drop(things) = &order.work {
                return known.take().ok_or("The scene can't be read.")?.drop_things(things, &goes_on);
            }
            if let Work::Cut(things) = &order.work {
                return known.take().ok_or("The scene can't be read.")?.cut_regions(things, &goes_on);
            }
            if let Work::Ruin(things) = &order.work {
                return known.take().ok_or("The scene can't be read.")?.ruin_entities(things, &goes_on);
            }
            let known = known.as_ref().ok_or("The scene can't be read.")?;
            match &order.work {
                Work::Ask(ask) => known.answer(ask).map(Measured::Text),
                Work::SetDown(lands, placed) => known.lifts(lands, placed).map(Measured::Lifts),
                Work::Scatter(_) | Work::Break(_) | Work::Drop(_) | Work::Cut(_) | Work::Ruin(_) => Err("Nothing was placed.".to_owned()),
                Work::Stand(stand) => known.stand(stand).map(|look| Measured::Stand(Box::new(look))),
                Work::World(asked) => known.world(asked, &goes_on).map(|(text, map)| Measured::World(text, map.map(Box::new))),
            }
        })();
        let _ = order.reply.send(answer);
    }
}

pub(super) fn metres(value: f32) -> String {
    let value = (f64::from(value) * 100.0).round() / 100.0;
    if value == 0.0 { "0".to_owned() } else { value.to_string() }
}

/// A place in whole centimetres.
pub(super) fn place(at: Vec3) -> String {
    triple((at * 100.0).round() / 100.0)
}

/// A point of a call. One of two numbers has no height.
pub(super) fn point(numbers: &[f32]) -> Result<(Vec3, bool), String> {
    match numbers {
        _ if numbers.iter().any(|number| !number.is_finite()) => Err("A point is made of numbers.".to_owned()),
        [x, z] => Ok((Vec3::new(*x, 0.0, *z), false)),
        [x, y, z] => Ok((Vec3::new(*x, *y, *z), true)),
        _ => Err("A point is [x, y, z], or [x, z] when its height isn't known.".to_owned()),
    }
}

/// Places at equal distances along a line, each with the way it goes there.
fn spread(points: &[Vec3], closed: bool, count: usize) -> Vec<(Vec3, Vec3)> {
    let mut points = points.to_vec();
    if closed {
        points.extend(points.first().copied());
    }
    let mut gone = vec![0.0_f32];
    for pair in points.windows(2) {
        gone.push(gone[gone.len() - 1] + pair[0].distance(pair[1]));
    }
    let whole = gone[gone.len() - 1];
    if points.len() < 2 || whole <= 0.0 {
        return points.first().map(|at| (*at, Vec3::NEG_Z)).into_iter().collect();
    }
    let step = match (closed, count) {
        (true, _) => whole / count as f32,
        (false, 1) => 0.0,
        _ => whole / (count - 1) as f32,
    };
    let at = |number: usize| if count == 1 && !closed { whole * 0.5 } else { step * number as f32 };
    (0..count)
        .map(|number| {
            let wanted = at(number).min(whole);
            let next = gone.partition_point(|gone| *gone < wanted).clamp(1, points.len() - 1);
            let (from, to) = (points[next - 1], points[next]);
            let share = (wanted - gone[next - 1]) / (gone[next] - gone[next - 1]).max(1e-6);
            (from.lerp(to, share), (to - from).normalize_or_zero())
        })
        .collect()
}

impl Known {
    fn cut_regions(mut self, things: &[String], goes_on: &dyn Fn() -> bool) -> Result<Measured, String> {
        let mut said = Vec::with_capacity(things.len());
        let mut files = Vec::with_capacity(things.len());
        for name in things {
            let index = self.scene.at(name)?;
            let done = self.measurer.apply_cuts(&mut self.scene.document, index, goes_on).map_err(|why| format!("{name}: {why}"))?;
            said.push(format!("{name}: {}", done.note));
            files.push(done);
        }
        Ok(Measured::Cut { text: self.scene.text().to_owned(), said, files })
    }

    fn ruin_entities(mut self, things: &[(String, String)], goes_on: &dyn Fn() -> bool) -> Result<Measured, String> {
        let mut said = Vec::with_capacity(things.len());
        let mut files = Vec::with_capacity(things.len());
        for (name, kinds) in things {
            let index = self.scene.at(name)?;
            let done = self.measurer.apply_ruin(&mut self.scene.document, index, kinds, goes_on).map_err(|why| format!("{name}: {why}"))?;
            said.push(format!("{name}: {}", done.note()));
            files.push(done);
        }
        Ok(Measured::Ruin { text: self.scene.text().to_owned(), said, files })
    }

    fn name(&self, paths: &[String], on: Option<usize>) -> String {
        on.and_then(|index| paths.get(index)).cloned().unwrap_or_else(|| "the scene".to_owned())
    }

    fn lifts(&self, lands: &[Lands], placed: &[String]) -> Result<Vec<(String, f32)>, String> {
        let at = |names: &[String]| names.iter().map(|name| self.scene.at(name)).collect::<Result<Vec<_>, _>>();
        let ids = lands.iter().map(|one| Ok((self.scene.at(&one.path)?, at(&one.on)?))).collect::<Result<Vec<_>, String>>()?;
        // A later step may have taken it away again.
        let placed: Vec<usize> = placed.iter().filter_map(|name| self.scene.at(name).ok()).collect();
        let moved = self.measurer.set_down(&self.scene.document, &ids, &placed)?;
        let paths = self.scene.paths();
        Ok(moved.into_iter().map(|(index, by)| (paths[index].clone(), by)).collect())
    }

    /// Places one group after the other, so that the second one keeps clear of the first.
    fn scatter(mut self, groups: &[String], goes_on: &dyn Fn() -> bool) -> Result<Measured, String> {
        let mut said = Vec::with_capacity(groups.len());
        for name in groups {
            let group = self.scene.at(name)?;
            let strewed = self.measurer.strew(&mut self.scene.document, group, goes_on).map_err(|why| format!("{name}: {why}."))?;
            said.push(strewed.says(name));
        }
        Ok(Measured::Changed { text: self.scene.text().to_owned(), said })
    }

    fn break_things(mut self, things: &[(String, Order3D)], goes_on: &dyn Fn() -> bool) -> Result<Measured, String> {
        let mut said = Vec::with_capacity(things.len());
        let mut files = Vec::new();
        for (name, order) in things {
            let index = self.scene.at(name)?;
            let done = self.measurer.break_up(&mut self.scene.document, index, order, goes_on);
            let (done, written) = done.map_err(|why| {
                let why = why.trim_end_matches('.');
                let hint = if why.contains("open edges") { " Give \"repair\": true in fields to close the model." } else { "" };
                format!("{name}: {why}.{hint}")
            })?;
            said.push(format!("{name}: {done}"));
            files.extend(written);
        }
        Ok(Measured::Broken { text: self.scene.text().to_owned(), said, files })
    }

    fn drop_things(mut self, things: &[String], goes_on: &dyn Fn() -> bool) -> Result<Measured, String> {
        let chosen = things.iter().map(|name| self.scene.at(name)).collect::<Result<Vec<_>, _>>()?;
        let lost = self.measurer.drop_all(&mut self.scene.document, &chosen, goes_on)?;
        let said = lost.into_iter().map(|index| format!("No surface below {}. It stayed in place.", self.scene.path_of(index))).collect();
        Ok(Measured::Changed { text: self.scene.text().to_owned(), said })
    }

    fn answer(&self, ask: &Ask) -> Result<String, String> {
        let paths = self.scene.paths();
        let mut lines = Lines::new(MOST_POINTS + 10);
        match ask.what {
            What::Ground => self.ground(ask, &paths, &mut lines)?,
            What::Ray => {
                let [from, to] = ask.points.as_slice() else { return Err("A ray has two points, from and to.".to_owned()) };
                let ((from, _), (to, _)) = (point(from)?, point(to)?);
                match self.measurer.ray(from, to) {
                    Some(hit) => lines.note(&format!(
                        "It meets {} at {}, after {} m. The surface there faces {}.",
                        self.name(&paths, hit.on),
                        place(hit.at),
                        metres(hit.away),
                        triple((hit.normal * 100.0).round() / 100.0)
                    )),
                    None => lines.note(&format!("Nothing is on the way, {} m.", metres(from.distance(to)))),
                }
            }
            What::Near => {
                let at = match (ask.points.as_slice(), &ask.entity) {
                    ([at], _) => match point(at)? {
                        (at, true) => at,
                        (at, false) => at.with_y(self.measurer.levels(at, None).first().map_or(0.0, |level| level.height)),
                    },
                    ([], Some(entity)) => self.scene.world_of(self.scene.at(entity)?),
                    _ => return Err("Near what? Give one point, or entity.".to_owned()),
                };
                let radius = ask.radius.unwrap_or(NEAR).max(0.0);
                let found = self.measurer.near(&self.scene.document, at, radius);
                lines.note(&format!("{} things are within {} m of {}:", found.len(), metres(radius), place(at)));
                for (index, away) in found.iter().take(MOST_NEAR) {
                    lines.push(&format!("  {} m {}", metres(*away), self.scene.line(*index, &paths[*index])));
                }
                if found.len() > MOST_NEAR {
                    lines.note(&format!("  and {} more. A smaller radius has fewer.", found.len() - MOST_NEAR));
                }
            }
            What::Size => {
                let entity = ask.entity.as_deref().ok_or("The size of what? Give entity.")?;
                let index = self.scene.at(entity)?;
                let at = self.scene.world_of(index);
                match self.measurer.span(index) {
                    Some((low, high)) => {
                        lines.note(&format!("{} is {} m large: from {} to {}.", paths[index], place(high - low), place(low), place(high)));
                        lines.note(&format!("Its position {} is {} m above its lowest point.", place(at), metres(at.y - low.y)));
                    }
                    None => lines.note(&format!("{} has no mesh, so it has no size. It is at {}.", paths[index], place(at))),
                }
            }
            What::Along => self.along(ask, &paths, &mut lines)?,
            What::Distance => self.distance(ask, &paths, &mut lines)?,
        }
        if !self.measurer.missing.is_empty() {
            lines.note(&format!("Not counted, because they can't be read or are still being prepared: {}.", self.measurer.missing.join(", ")));
        }
        Ok(lines.finish("Ask for fewer points."))
    }

    /// What is below a place, as one line behind its x and z.
    fn below(&self, paths: &[String], at: Vec3, has_height: bool, without: Option<usize>) -> (Option<f32>, String) {
        let levels = self.measurer.levels(at, without);
        // What one stands on from there, or else the highest.
        let below = |level: &&Level| has_height && level.height <= at.y + 0.01;
        let Some(level) = levels.iter().find(below).or(if has_height { levels.last() } else { levels.first() }) else {
            return (None, "nothing".to_owned());
        };
        let mut others: Vec<String> = Vec::new();
        for other in levels.iter().filter(|other| other.on != level.on) {
            let name = self.name(paths, other.on);
            if !others.iter().any(|known| known.ends_with(&name)) {
                others.push(format!("{} {name}", metres(other.height)));
            }
        }
        let also = if others.is_empty() { String::new() } else { format!(", also {}", others.join(", ")) };
        (Some(level.height), format!("{}{also}", self.name(paths, level.on)))
    }

    fn ground(&self, ask: &Ask, paths: &[String], lines: &mut Lines) -> Result<(), String> {
        let without = ask.entity.as_deref().map(|entity| self.scene.at(entity)).transpose()?;
        let mut points = ask.points.iter().map(|at| point(at)).collect::<Result<Vec<_>, _>>()?;
        if let (true, Some(index)) = (points.is_empty(), without) {
            points.push((self.scene.world_of(index), true));
        }
        if points.is_empty() || points.len() > MOST_POINTS {
            return Err(format!("Below what? Give 1 to {MOST_POINTS} points, or entity."));
        }
        for (at, has_height) in points {
            let (height, what) = self.below(paths, at, has_height, without);
            let line = match height {
                Some(height) => format!("{} {what}", place(at.with_y(height))),
                None => format!("({}, {}) nothing", metres(at.x), metres(at.z)),
            };
            lines.push(&line);
        }
        Ok(())
    }

    /// How far one entity is from another or from a point, and the free way between their boxes.
    fn distance(&self, ask: &Ask, paths: &[String], lines: &mut Lines) -> Result<(), String> {
        let one = self.scene.at(ask.entity.as_deref().ok_or("From what? Give entity.")?)?;
        let from = self.scene.world_of(one);
        let (to, name, other) = match (&ask.to, ask.points.as_slice()) {
            (Some(to), _) => {
                let index = self.scene.at(to)?;
                (self.scene.world_of(index), format!("{} at ", paths[index]), self.measurer.span(index))
            }
            (None, [to]) => match point(to)? {
                (to, true) => (to, String::new(), None),
                (_, false) => return Err("The point needs its height too, [x, y, z].".to_owned()),
            },
            _ => return Err("To where? Give to, or one point.".to_owned()),
        };
        let level = (to - from).with_y(0.0).length();
        lines.note(&format!("From {} at {} to {name}{}: {} m, by {}, {} m of it over the ground.", paths[one], place(from), place(to), metres(from.distance(to)), place(to - from), metres(level)));
        if let (Some((low, high)), Some((other_low, other_high))) = (self.measurer.span(one), other) {
            let gap = (other_low - high).max(low - other_high);
            lines.note(&format!("Between their boxes: {}. Below 0 they overlap along that axis.", place(gap)));
        }
        Ok(())
    }

    /// Points along a path or a river, or around the box of anything else.
    fn along(&self, ask: &Ask, paths: &[String], lines: &mut Lines) -> Result<(), String> {
        let entity = ask.entity.as_deref().ok_or("Along what? Give entity.")?;
        let index = self.scene.at(entity)?;
        let count = ask.count.unwrap_or(10).clamp(1, MOST_POINTS);
        let line = path3d::Path::of(&self.scene.document, index).and_then(|path| path.line());
        let length_of = |points: &[Vec3]| points.windows(2).map(|pair| pair[0].distance(pair[1])).sum::<f32>();
        let shore = if line.is_none() { self.measurer.shore(index) } else { None };
        let shore = shore.into_iter().flatten().map(|cuts| cuts.iter().map(|cut| cut.at).collect::<Vec<_>>());
        let shore = shore.max_by(|a, b| length_of(a).total_cmp(&length_of(b)));
        let is_shore = shore.is_some();
        let (points, closed, what) = match (&line, shore) {
            (Some(line), _) => (line.cuts().iter().map(|cut| cut.at).collect::<Vec<_>>(), line.is_closed(), "along"),
            (None, Some(mut shore)) => {
                // Its last place is its first one again.
                let is_closed = shore.len() > 3 && shore[0].distance(shore[shore.len() - 1]) < 1.0e-3;
                if is_closed {
                    shore.pop();
                }
                (shore, is_closed, "along the shore of")
            }
            (None, None) => {
                let (low, high) = self.measurer.span(index).ok_or_else(|| format!("{} has neither a Path3D nor a size.", paths[index]))?;
                let corner = |x: f32, z: f32| Vec3::new(x, low.y, z);
                (vec![corner(low.x, low.z), corner(low.x, high.z), corner(high.x, high.z), corner(high.x, low.z)], true, "around")
            }
        };
        // How wide it is differs along a river.
        let half = |at: Vec3| {
            let cuts = line.as_ref().map_or(&[][..], |line| line.cuts());
            cuts.iter().min_by(|a, b| a.at.distance_squared(at).total_cmp(&b.at.distance_squared(at))).map_or(0.0, |cut| cut.half)
        };
        if ask.side.is_some() && line.is_none() && !is_shore {
            return Err(format!("{} has no Path3D, so it has no left and right side.", paths[index]));
        }
        let ways: &[f32] = match ask.side {
            // The land is always to the left there.
            _ if is_shore => &[-1.0],
            None | Some(Edge::Right) => &[1.0],
            Some(Edge::Left) => &[-1.0],
            Some(Edge::Both) => &[-1.0, 1.0],
        };
        let length = length_of(&points);
        lines.note(&format!("{count} places {what} {}, {} m long. Position on the ground, then the rotation that looks along it:", paths[index], metres(length)));
        for (at, way) in spread(&points, closed, count) {
            let right = Vec3::new(-way.z, 0.0, way.x).normalize_or_zero();
            let edge = if ask.side.is_some() { half(at) } else { 0.0 };
            let turn = (-way.x).atan2(-way.z).to_degrees().round();
            let turn = if turn == 0.0 { 0.0 } else { turn };
            for way in ways {
                let at = at + right * (edge + ask.offset) * *way;
                let (height, what) = self.below(paths, at + Vec3::Y * 0.5, true, Some(index));
                lines.push(&format!("{} (0, {turn}, 0) {what}", place(at.with_y(height.unwrap_or(at.y)))));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const YARD: &str = "scene 3d\nentity Floor {\n    position: (0, -0.5, 0),\n    PrototypeBlock3D block { size: (40, 1, 40) },\n}\n\
        entity Table {\n    position: (5, 0.5, 0),\n    PrototypeBlock3D block { size: (2, 1, 2) },\n}\n\
        entity Way {\n    position: (0, 0, 10),\n    Path3D path {\n        points: [(0, 0, 0), (0, 0, -10)],\n    },\n}\n\
        entity Lamp {\n    position: (5, 9, 0),\n    OmniLight3D bulb {},\n}\n";

    fn asked(measuring: &Measuring, ask: Value) -> Result<String, String> {
        let ask = serde_json::from_value(ask).expect("a question");
        measuring.ask(Path::new("."), Path::new("Yard.scene.hor"), YARD.to_owned(), ask, &Cancel::default())
    }

    #[test]
    fn questions_are_answered_with_places_and_names() {
        let measuring = Measuring::default();
        let ask = |ask: Value| asked(&measuring, ask).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(ask(json!({ "what": "ground", "points": [[5, 0], [0, 3, 0], [90, 0]] })), "(5, 1, 0) Table, also 0 Floor\n(0, 0, 0) Floor\n(90, 0) nothing");
        assert_eq!(ask(json!({ "what": "ray", "points": [[0, 0.5, 0], [10, 0.5, 0]] })), "It meets Table at (4, 0.5, 0), after 4 m. The surface there faces (-1, 0, 0).");
        assert_eq!(ask(json!({ "what": "ray", "points": [[0, 2, 0], [10, 2, 0]] })), "Nothing is on the way, 10 m.");
        assert!(ask(json!({ "what": "size", "entity": "Table" })).starts_with("Table is (2, 1, 2) m large: from (4, 0, -1) to (6, 1, 1).\nIts position (5, 0.5, 0) is 0.5 m above"));
        assert!(ask(json!({ "what": "size", "entity": "Lamp" })).contains("no size"));
        assert_eq!(ask(json!({ "what": "distance", "entity": "Table", "to": "Lamp" })), "From Table at (5, 0.5, 0) to Lamp at (5, 9, 0): 8.5 m, by (0, 8.5, 0), 0 m of it over the ground.");
        let near = ask(json!({ "what": "near", "points": [[5, 2, 0]], "radius": 1.5 }));
        assert_eq!(near, "1 things are within 1.5 m of (5, 2, 0):\n  1 m Table [PrototypeBlock3D] (5, 0.5, 0)");
        let along = ask(json!({ "what": "along", "entity": "Way", "count": 3, "offset": 2 }));
        assert!(along.ends_with("(2, 0, 10) (0, 0, 0) Floor\n(2, 0, 5) (0, 0, 0) Floor\n(2, 0, 0) (0, 0, 0) Floor"), "{along}");
        assert!(ask(json!({ "what": "along", "entity": "Table", "count": 4 })).contains("4 places around Table"));
        let edges = ask(json!({ "what": "along", "entity": "Way", "count": 1, "side": "both", "offset": 1 }));
        let sides: Vec<&str> = edges.lines().skip(1).collect();
        assert!(sides.len() == 2 && sides[0].starts_with("(-") && sides[1] == sides[0].replacen("(-", "(", 1), "{edges}");
        assert!(asked(&measuring, json!({ "what": "along", "entity": "Table", "side": "left" })).is_err());
        for wrong in [json!({ "what": "ground" }), json!({ "what": "ray", "points": [[1, 2, 3]] }), json!({ "what": "size", "entity": "Tabel" })] {
            assert!(asked(&measuring, wrong.clone()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn things_are_put_on_the_ground_by_their_names() {
        let measuring = Measuring::default();
        let lands = |path: &str, on: &[&str]| vec![Lands { path: path.to_owned(), on: on.iter().map(|&name| name.to_owned()).collect() }];
        let lift = |on: &[&str], placed: &[&str]| {
            let placed = placed.iter().map(|&name| name.to_owned()).collect();
            let lifts = measuring.set_down(Path::new("."), Path::new("Yard.scene.hor"), YARD.to_owned(), lands("Lamp", on), placed, &Cancel::default());
            lifts.expect("something is below")
        };
        let near = |lifts: &[(String, f32)], far: f32| lifts.len() == 1 && lifts[0].0 == "Lamp" && (lifts[0].1 - far).abs() < 1e-3;
        assert!(near(&lift(&["Table"], &[]), -8.0), "{:?}", lift(&["Table"], &[]));
        // What came in the same call is no ground, unless it is asked for by its name.
        assert!(near(&lift(&["Floor"], &["Table", "Lamp"]), -9.0), "{:?}", lift(&["Floor"], &["Table", "Lamp"]));
        assert!(near(&lift(&["Table"], &["Table", "Lamp"]), -8.0), "{:?}", lift(&["Table"], &["Table", "Lamp"]));
        let flat = "scene 2d\nentity A {}\n".to_owned();
        assert!(measuring.set_down(Path::new("."), Path::new("A.scene.hor"), flat, lands("A", &[]), vec![], &Cancel::default()).expect_err("no heights").contains("3D"));
    }

    #[test]
    fn named_things_fall_to_the_floor() {
        let folder = Path::new(".");
        let path = Path::new("Yard.scene.hor");
        let text = format!("{YARD}\nentity Box {{\n    position: (0, 4, 0),\n    PrototypeBlock3D block {{}},\n}}\n");
        let mut scene = Scene::read(folder, path, &text).unwrap();
        let step = serde_json::from_value(json!({ "do": "drop", "entities": ["Box"] })).unwrap();
        let edited = scene.change(&[step]).unwrap();
        assert_eq!(edited.dropped.len(), 1);
        let group = edited.dropped.into_iter().next().unwrap();
        let (text, said) = Measuring::default().drop_things(folder, path, scene.text().to_owned(), group, &Cancel::default()).unwrap();
        let scene = Scene::read(folder, path, &text).unwrap();
        let y = scene.document.world3(scene.at("Box").unwrap()).translation.y;
        assert!((0.45..0.55).contains(&y), "the box rests on the floor at {y} m");
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn places_are_as_far_from_each_other_as_they_can() {
        let square = [Vec3::ZERO, Vec3::X * 4.0, Vec3::new(4.0, 0.0, 4.0), Vec3::Z * 4.0];
        let all = |closed: bool, count: usize| spread(&square, closed, count).into_iter().map(|(at, _)| at).collect::<Vec<_>>();
        assert_eq!(all(true, 4), square);
        assert_eq!(all(false, 4), square);
        assert_eq!(all(false, 1), [Vec3::new(4.0, 0.0, 2.0)]);
    }
}
