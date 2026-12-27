//! The thumbnails of the models among the assets. One thread looks for those that are there from an earlier time, and another one
//! makes the rest from the files as they are, those on show first. Neither waits for a scene or for a model that is cooked.

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use horizon_graphics::Image;

use super::model_picture::Shape;
use super::thumb_store::ThumbStore;

/// A larger file isn't read for its card alone. It gets its thumbnail when a scene has the model.
const LARGEST: u64 = 32 << 20;
/// How many the second thread has at a time, so that it needn't wait for the next frame after each one.
const AHEAD: usize = 3;

/// Something new about a model among the assets.
#[derive(Clone, Debug)]
pub(super) enum About {
    /// What it looks like, and what its card says.
    Picture(Image, String),
    /// Its card says something and has no thumbnail.
    Says(String),
    /// It can't be shown, and why.
    Broken(String),
}

/// The size of a model that is too large to be read for its card. A `.gltf` has its triangles in a file beside it.
pub(super) fn is_large(file: &Path) -> Option<String> {
    let size = |file: &Path| std::fs::metadata(file).map_or(0, |about| about.len());
    let beside = file.extension().is_some_and(|end| end.eq_ignore_ascii_case("gltf"));
    let size = size(file) + if beside { size(&file.with_extension("bin")) } else { 0 };
    (size > LARGEST).then(|| format!("{} MB", size >> 20))
}

/// What the card of a model says, for example 1.24 M triangles. It has room for no more.
pub(super) fn triangles(count: u64) -> String {
    let short = match count as f64 {
        n if n >= 1e6 => format!("{:.2} M", n / 1e6),
        n if n >= 1e3 => format!("{:.1} K", n / 1e3),
        _ => count.to_string(),
    };
    format!("{short} triangle{}", if count == 1 { "" } else { "s" })
}

/// What is known about a file from an earlier time, `None` if its thumbnail has to be made.
fn known(store: &ThumbStore, file: &Path) -> Option<About> {
    let kept = store.get(file).map(|(picture, says)| About::Picture(picture, says));
    kept.or_else(|| is_large(file).map(About::Says))
}

fn made(store: &ThumbStore, root: &Path, file: &Path) -> About {
    let name = file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace('\\', "/");
    let (shape, sources) = match Shape::of_file(root, &name) {
        Ok(read) => read,
        Err(why) => return About::Broken(why),
    };
    let says = triangles(shape.triangle_count() as u64);
    let Some(picture) = shape.draw() else { return About::Says(says) };
    store.keep(file, sources, &says, &picture);
    About::Picture(picture, says)
}

/// A thread that answers for one file after the other, from the first question on. It ends with this.
struct Worker<T> {
    questions: Option<Sender<PathBuf>>,
    answers: (Sender<(PathBuf, T)>, Receiver<(PathBuf, T)>),
    /// How many of them are still to come.
    left: usize,
}

impl<T: Send + 'static> Worker<T> {
    fn new() -> Self {
        Self { questions: None, answers: channel(), left: 0 }
    }

    fn ask<W: Fn(&Path) -> T + Send + 'static>(&mut self, name: &str, file: PathBuf, work: impl FnOnce() -> W) {
        let questions = match self.questions.take() {
            Some(questions) => questions,
            None => {
                let (send, files) = channel::<PathBuf>();
                let (answers, work) = (self.answers.0.clone(), work());
                let run = move || files.into_iter().try_for_each(|file| answers.send((file.clone(), work(&file))).ok());
                if std::thread::Builder::new().name(name.into()).spawn(run).is_err() {
                    return;
                }
                send
            }
        };
        self.left += usize::from(questions.send(file).is_ok());
        self.questions = Some(questions);
    }

    fn next(&mut self) -> Option<(PathBuf, T)> {
        let answer = self.answers.1.try_recv().ok()?;
        self.left -= 1;
        Some(answer)
    }
}

pub(super) struct ModelThumbs {
    root: PathBuf,
    store: ThumbStore,
    /// The files that were asked for since the project was opened.
    asked: HashSet<PathBuf>,
    /// Those of them whose thumbnails have to be made, and those that have one.
    bare: Vec<PathBuf>,
    drawn: HashSet<PathBuf>,
    looks: Worker<Option<About>>,
    makes: Worker<About>,
}

impl ModelThumbs {
    pub fn new(root: &Path, store: ThumbStore) -> Self {
        let (looks, makes) = (Worker::new(), Worker::new());
        Self { root: root.to_owned(), store, asked: HashSet::new(), bare: Vec::new(), drawn: HashSet::new(), looks, makes }
    }

    fn look_for(&mut self, file: PathBuf) {
        let store = &self.store;
        self.looks.ask("kept thumbnails", file, || {
            let store = store.clone();
            move |file: &Path| known(&store, file)
        });
    }

    /// Goes on with the thumbnails, those of `wanted` first and in this order, and tells what is new. Whether more is on its way.
    pub fn show(&mut self, wanted: &[PathBuf], news: &mut Vec<(PathBuf, About)>) -> bool {
        for file in wanted {
            if !self.asked.contains(file) {
                self.asked.insert(file.clone());
                self.look_for(file.clone());
            }
        }
        while let Some((file, known)) = self.looks.next() {
            match known {
                // It was looked at again, and is the same.
                Some(About::Picture(..)) if self.drawn.contains(&file) => {}
                Some(about) => {
                    self.drawn.insert(file.clone());
                    news.push((file, about));
                }
                None if self.bare.contains(&file) => {}
                None => self.bare.push(file),
            }
        }
        while let Some((file, about)) = self.makes.next() {
            self.drawn.insert(file.clone());
            news.push((file, about));
        }
        // What stands before others among those that are known already is made before them too.
        while self.makes.left < AHEAD && !(self.bare.is_empty() || self.looks.left > 0) {
            let next = wanted.iter().find_map(|file| self.bare.iter().position(|bare| bare == file)).unwrap_or(0);
            let file = self.bare.remove(next);
            let (root, store) = (&self.root, &self.store);
            self.makes.ask("model thumbnails", file, || {
                let (root, store) = (root.clone(), store.clone());
                move |file: &Path| {
                    // A damaged file must not take the thread with it.
                    let made = catch_unwind(AssertUnwindSafe(|| made(&store, &root, file)));
                    made.unwrap_or_else(|_| About::Broken("it could not be drawn".into()))
                }
            });
        }
        self.looks.left + self.makes.left > 0
    }

    /// These files of the project are others now, or any of them if there are none. The models that were asked for are looked at again
    /// when one of the files can belong to a model, and those that it does belong to are drawn again.
    pub fn look_again(&mut self, files: &[PathBuf]) {
        let of_a_model = |file: &PathBuf| match file.extension() {
            Some(end) => ["glb", "gltf", "bin", "obj", "mtl", "png", "jpg", "jpeg"].iter().any(|own| end.eq_ignore_ascii_case(own)),
            // It can be a folder.
            None => true,
        };
        if files.is_empty() || files.iter().any(of_a_model) {
            for file in self.asked.clone() {
                self.look_for(file);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const LEAF: &str = "v 0 0 0\nv 1 0 0\nv 0 2 0\nf 1 2 3\n";

    fn all(thumbs: &mut ModelThumbs, wanted: &[PathBuf]) -> Vec<(PathBuf, About)> {
        let (mut news, started) = (Vec::new(), Instant::now());
        while thumbs.show(wanted, &mut news) {
            assert!(started.elapsed().as_secs() < 20, "{news:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
        news
    }

    #[test]
    fn those_on_show_come_first_and_all_are_there_the_next_time() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        let store = ThumbStore::at(&folder.path().join("kept"));
        let files: Vec<_> = (0..8).map(|number| root.join(format!("{number}.obj"))).collect();
        for file in &files {
            std::fs::write(file, LEAF).unwrap();
        }
        let broken = root.join("broken.gltf");
        std::fs::write(&broken, "nothing").unwrap();
        // One that takes long is left until a scene has it.
        let large = root.join("large.glb");
        std::fs::File::create(&large).unwrap().set_len(40 << 20).unwrap();

        let mut thumbs = ModelThumbs::new(&root, store.clone());
        let mut wanted = [files.as_slice(), &[broken.clone(), large.clone()]].concat();
        wanted[..8].reverse();
        let news = all(&mut thumbs, &wanted);
        let drawn: Vec<_> = news.iter().filter(|(_, about)| matches!(about, About::Picture(..))).map(|(file, _)| file).collect();
        assert_eq!(drawn, wanted[..8].iter().collect::<Vec<_>>());
        let of = |file: &Path| news.iter().find(|(of, _)| of == file).map(|(_, about)| about.clone());
        assert!(matches!(of(&files[0]), Some(About::Picture(_, says)) if says == "1 triangle"), "{news:?}");
        assert!(matches!(of(&broken), Some(About::Broken(why)) if why.contains("broken.gltf")), "{news:?}");
        assert!(matches!(of(&large), Some(About::Says(says)) if says == "40 MB"), "{news:?}");
        assert!(all(&mut thumbs, &wanted).is_empty(), "nothing is made twice");

        // Hex starts again. Only the thread that looks has something to do.
        let mut thumbs = ModelThumbs::new(&root, store);
        let news = all(&mut thumbs, &files);
        assert_eq!(news.len(), 8);
        assert!(thumbs.makes.questions.is_none(), "one was made again");

        std::fs::write(&files[3], format!("{LEAF}v 3 0 0\nf 1 2 4\n")).unwrap();
        thumbs.look_again(&[root.join("Play.hidl")]);
        assert!(all(&mut thumbs, &[]).is_empty(), "a script belongs to no model");
        thumbs.look_again(&files[3..4]);
        let news = all(&mut thumbs, &[]);
        let [(file, About::Picture(_, says))] = &*news else { panic!("{news:?}") };
        assert_eq!((file, &**says), (&files[3], "2 triangles"));
    }
}
