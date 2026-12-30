//! The thumbnails of the garments, each in its fabric, and of the materials, each on a ball. One thread makes them, those that were asked
//! for last first, and keeps them for the next time. What looks different now shows its old one until the new one is there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use horizon::assets3d::AssetPath;
use horizon::assets3d::thumbnails::{ThumbnailScene, ThumbnailStore};
use horizon::components3d::{GarmentFile, GarmentSlot, Material3D, Materials3D, Support3D};
use horizon::render3d::nanite::mesh3d::rig::BodyZones;
use horizon_core::diagnostics::SlowRender;
use horizon_graphics::Image;

use super::super::thumbs::{self, Shot};

/// What a thumbnail is made of.
#[derive(Clone, PartialEq)]
enum MadeOf {
    /// What counts of a garment, and what its fabric is like.
    Garment(Box<GarmentFile>, Option<Arc<Material3D>>),
    Ball(Arc<Material3D>, bool),
    /// It has to be made again.
    Old,
}

struct Entry {
    of: MadeOf,
    /// It is still to come.
    waits: bool,
    shot: Option<Shot>,
    /// Why there is none.
    wrong: Option<Arc<str>>,
}

/// One to make, with all materials of the project.
type Wanted = (String, MadeOf, Arc<Materials3D>);
type Answer = (String, MadeOf, Result<Image, String>);

pub(in super::super) struct Shots {
    root: PathBuf,
    store: ThumbnailStore,
    all: RefCell<HashMap<String, Entry>>,
    asks: RefCell<Option<Sender<Wanted>>>,
    answers: (Sender<Answer>, Receiver<Answer>),
}

/// What there is to show right now.
#[derive(Default)]
pub(in super::super) struct Shown {
    pub shot: Option<Shot>,
    pub wrong: Option<Arc<str>>,
}

/// A garment with nothing in it that a thumbnail doesn't show, so that a change of its slot makes no other one.
fn as_seen(model: AssetPath, fabric: AssetPath) -> GarmentFile {
    GarmentFile {
        slot: GarmentSlot::Top, layer: None, model, fabric, bone: String::new(), covers: BodyZones::NONE,
        covers_garments: Default::default(), support: Support3D::default(),
    }
}

/// Under which name a thumbnail is kept. Another material gives another one, so that one step back finds the one before.
fn name_of(root: &Path, name: &str, of: &MadeOf) -> PathBuf {
    let mut hash = DefaultHasher::new();
    let (file, looks) = match of {
        MadeOf::Garment(garment, fabric) => (garment.model.file().to_owned(), format!("{fabric:?}")),
        MadeOf::Ball(material, rain) => (name.to_owned(), format!("{material:?} {rain}")),
        MadeOf::Old => Default::default(),
    };
    looks.hash(&mut hash);
    let mut name = root.join(file).into_os_string();
    name.push(format!("#{:016x}", hash.finish()));
    name.into()
}

fn make(root: &Path, store: &ThumbnailStore, (name, of, materials): &Wanted) -> Result<Image, String> {
    let name = name_of(root, name, of);
    if let Some((image, _)) = store.get(&name) {
        return Ok(image);
    }
    let draw = || {
        let (scene, files) = match of {
            MadeOf::Garment(garment, _) => ThumbnailScene::of_garment(thumbs::LARGE, root, garment, materials)?,
            MadeOf::Ball(material, rain) => {
                let (scene, files) = ThumbnailScene::of_material(thumbs::LARGE, root, material)?;
                (if *rain { scene.in_rain() } else { scene }, files)
            }
            MadeOf::Old => return Err("the file changed".to_owned()),
        };
        Ok((scene.draw().ok_or("the model has no surface")?, files))
    };
    // A damaged file must not end the thread that makes the others.
    let (image, files) = catch_unwind(AssertUnwindSafe(draw)).map_err(|_| "the file can't be read".to_owned())??;
    store.keep(&name, files, "", &image);
    Ok(image)
}

impl Shots {
    /// Whether a project change can invalidate a thumbnail even if its material and garment fields are unchanged.
    pub fn affected_by(files: &[PathBuf]) -> bool {
        files.is_empty() || files.iter().any(|file| {
            let end = file.extension().and_then(|end| end.to_str()).unwrap_or_default().to_ascii_lowercase();
            matches!(&*end, "glb" | "gltf" | "bin" | "obj" | "mtl" | "png" | "jpg" | "jpeg")
        })
    }

    pub fn new(root: PathBuf, store: ThumbnailStore) -> Self {
        Self { root, store, all: RefCell::default(), asks: RefCell::default(), answers: channel() }
    }

    /// The thumbnail of a garment, and asks for it if there is none yet.
    pub fn garment(&self, garment: &AssetPath, file: &GarmentFile, materials: &Arc<Materials3D>) -> Shown {
        let seen = as_seen(file.model.clone(), file.fabric.clone());
        self.of(garment.as_str(), MadeOf::Garment(Box::new(seen), materials.get(&file.fabric).cloned()), materials)
    }

    /// The same for a material. `name` is its file, or what else there is only one of.
    pub fn ball(&self, name: &str, material: &Arc<Material3D>, materials: &Arc<Materials3D>) -> Shown {
        self.ball_in(name, material, materials, false)
    }

    pub fn ball_in(&self, name: &str, material: &Arc<Material3D>, materials: &Arc<Materials3D>, rain: bool) -> Shown {
        self.of(name, MadeOf::Ball(material.clone(), rain), materials)
    }

    fn of(&self, name: &str, of: MadeOf, materials: &Arc<Materials3D>) -> Shown {
        let mut all = self.all.borrow_mut();
        if all.get(name).is_none_or(|entry| entry.of != of) {
            let waits = self.ask((name.to_owned(), of.clone(), materials.clone()));
            let shot = all.remove(name).and_then(|entry| entry.shot);
            all.insert(name.to_owned(), Entry { of, waits, shot, wrong: None });
        }
        all.get(name).map_or_else(Shown::default, |entry| Shown { shot: entry.shot.clone(), wrong: entry.wrong.clone() })
    }

    fn ask(&self, wanted: Wanted) -> bool {
        let mut asks = self.asks.borrow_mut();
        if asks.is_none() {
            let (send, asked) = channel::<Wanted>();
            let (root, store, answers) = (self.root.clone(), self.store.clone(), self.answers.0.clone());
            let work = move || {
                let mut waits: Vec<Wanted> = vec![];
                while let Some(next) = waits.pop().or_else(|| asked.recv().ok()) {
                    waits.push(next);
                    waits.extend(asked.try_iter());
                    let Some(next) = waits.pop() else { continue };
                    // Somebody who drags a slider asks for many, and only the last one of them is wanted.
                    waits.retain(|(other, ..)| *other != next.0);
                    let made = make(&root, &store, &next);
                    let (name, of, _) = next;
                    if answers.send((name, of, made)).is_err() {
                        return;
                    }
                }
            };
            *asks = std::thread::Builder::new().name("look thumbnails".into()).spawn(work).is_ok().then_some(send);
        }
        asks.as_ref().is_some_and(|asks| asks.send(wanted).is_ok())
    }

    /// Takes those that are done. Whether there are any.
    pub fn poll(&self) -> bool {
        let _slow = SlowRender::scope("the material and garment thumbnails", "collect finished images");
        let mut scaling = std::time::Duration::ZERO;
        let mut is_new = false;
        while let Ok((name, of, made)) = self.answers.1.try_recv() {
            // It may look different again meanwhile.
            if let Some(entry) = self.all.borrow_mut().get_mut(&name).filter(|entry| entry.of == of) {
                (entry.shot, entry.wrong) = match made {
                    Ok(image) => {
                        let started = SlowRender::start();
                        let shot = Shot::new(image);
                        if let Some(started) = started {
                            scaling += started.elapsed();
                        }
                        (Some(shot), None)
                    }
                    Err(why) => (None, Some(why.into())),
                };
                (entry.waits, is_new) = (false, true);
            }
        }
        if !scaling.is_zero() {
            SlowRender::stop(std::time::Instant::now().checked_sub(scaling), "the material and garment thumbnails", "scale finished images");
        }
        is_new
    }

    /// Whether some are still to come.
    pub fn is_busy(&self) -> bool {
        self.all.borrow().values().any(|entry| entry.waits)
    }

    /// Makes those again whose files are others now. What is on show stays until the new one is there.
    pub fn forget(&self) {
        self.all.borrow_mut().values_mut().for_each(|entry| (entry.of, entry.waits) = (MadeOf::Old, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square with a hem, as a model of one material.
    const CLOTH: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3\nf 1 3 4\n";

    #[test]
    fn a_garment_with_another_fabric_gets_another_thumbnail_and_keeps_the_old_one_until_then() {
        let root = std::env::temp_dir().join(format!("hex-garment-shots-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("cloth.obj"), CLOTH).unwrap();
        let shots = Shots::new(root.clone(), ThumbnailStore::new(Some(root.join("kept"))));
        let garment = AssetPath::new("cloth.garment.hor");
        let of = |color: &str| {
            let text = format!("material Red {{\n    base_color: {color},\n}}\n");
            let (materials, wrong) = Materials3D::load(&["red.material.hor".into()], |_| Ok(text.clone()));
            assert!(wrong.is_empty(), "{wrong:?}");
            Arc::new(materials)
        };
        let file = |model: &str| as_seen(AssetPath::new(model), AssetPath::new("red.material.hor"));
        let (cloth, gone) = (file("cloth.obj"), file("gone.obj"));
        let wait = || {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while shots.is_busy() {
                assert!(std::time::Instant::now() < until, "no thumbnail comes");
                shots.poll();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        let middle = |shown: &Shown| {
            let image = shown.shot.as_ref().unwrap().over(1000.0).clone();
            let at = ((image.height() / 2 * image.width() + image.width() / 2) * 4) as usize;
            image.rgba()[at..at + 3].to_vec()
        };
        let (red, blue) = (of("0xcc1919"), of("0x1919cc"));
        assert!(shots.garment(&garment, &cloth, &red).shot.is_none());
        wait();
        let seen = middle(&shots.garment(&garment, &cloth, &red));
        assert!(seen[0] > seen[2] * 2, "{seen:?}");
        let old = shots.garment(&garment, &cloth, &blue);
        assert_eq!(middle(&old), seen);
        wait();
        let seen = middle(&shots.garment(&garment, &cloth, &blue));
        assert!(seen[2] > seen[0] * 2, "{seen:?}");
        let shown = shots.garment(&garment, &gone, &red);
        assert!(shown.wrong.is_none());
        wait();
        let shown = shots.garment(&garment, &gone, &red);
        assert!(shown.shot.is_none() && shown.wrong.is_some());
        drop(shots);
        _ = std::fs::remove_dir_all(root);
    }
}
