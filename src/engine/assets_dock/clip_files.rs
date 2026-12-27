//! Which model files of a project hold nothing but animations, and which textures the others name. A `.glb` may be
//! either, and its header says so without the rest being read. The headers are read on a thread, and one again only once
//! its file is another.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::engine::incoming::{TOP, json_of, named_by, plain};
use crate::engine::listing::{Stamp, stamp};
use crate::words::counted;

/// A `.gltf` has its numbers in the same text if it was written that way, and a larger one is no file of animations.
const LARGEST: u64 = 64 << 20;

/// The animations of a file without a mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::engine) struct Clips {
    count: usize,
    /// How long the longest of them takes.
    seconds: f32,
}

impl Clips {
    /// What a card says, which has no room for more.
    pub fn says(self) -> String {
        match self.count {
            1 if self.seconds > 0.0 => format!("animation, {:.1} s", self.seconds),
            count => counted(count, "animation"),
        }
    }
}

#[derive(Deserialize)]
struct Header {
    #[serde(default)]
    meshes: Vec<IgnoredAny>,
    #[serde(default)]
    animations: Vec<Animation>,
    #[serde(default)]
    accessors: Vec<Accessor>,
    #[serde(default)]
    images: Vec<Image>,
}

#[derive(Deserialize)]
struct Image {
    /// One inside the file has none, or one that begins with `data:`.
    uri: Option<String>,
}

#[derive(Deserialize)]
struct Animation {
    #[serde(default)]
    samplers: Vec<Sampler>,
}

#[derive(Deserialize)]
struct Sampler {
    /// The accessor with the times of its keys.
    input: usize,
}

#[derive(Deserialize)]
struct Accessor {
    /// A file has to say it for the times of keys.
    #[serde(default)]
    max: Vec<f32>,
}

/// What the header of a file says about it.
#[derive(Clone, Debug, Default, PartialEq)]
struct About {
    /// `None` for a model.
    clips: Option<Clips>,
    /// The files with its textures.
    textures: Vec<PathBuf>,
}

/// Of a header that can't be read it is nothing, which is said by who shows the model.
fn about(json: &[u8], folder: &Path) -> About {
    let Ok(header) = serde_json::from_slice::<Header>(json) else { return About::default() };
    let names = header.images.iter().filter_map(|image| image.uri.as_deref()).filter(|uri| !uri.starts_with("data:"));
    About { textures: names.map(|uri| beside(folder, &plain(uri))).collect(), clips: clips_in(&header) }
}

/// The file with a name that is written from a folder on, as the list of files has it.
fn beside(folder: &Path, name: &str) -> PathBuf {
    let mut path = folder.to_owned();
    for part in Path::new(name).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                path.pop();
            }
            part => path.push(part),
        }
    }
    path
}

fn clips_in(header: &Header) -> Option<Clips> {
    if !header.meshes.is_empty() || header.animations.is_empty() {
        return None;
    }
    let samplers = header.animations.iter().flat_map(|animation| &animation.samplers);
    let ends = samplers.filter_map(|sampler| header.accessors.get(sampler.input)?.max.first().copied());
    let seconds = ends.filter(|end| end.is_finite()).fold(0.0, f32::max);
    Some(Clips { count: header.animations.len(), seconds })
}

fn ends_with(file: &Path, ending: &str) -> bool {
    file.extension().is_some_and(|end| end.eq_ignore_ascii_case(ending))
}

/// Whether a file says what it holds and which others belong to it.
fn has_header(file: &Path) -> bool {
    ["glb", "gltf", "obj"].iter().any(|ending| ends_with(file, ending))
}

/// What was read of each file, and which file that was.
type Known = HashMap<PathBuf, (Stamp, About)>;

fn read(files: Vec<PathBuf>, known: &Known) -> Known {
    let of = |file: PathBuf| {
        let now = std::fs::metadata(&file).map_or((None, 0), |about| stamp(&about));
        let folder = file.parent().unwrap_or(Path::new(""));
        let about = match known.get(&file) {
            Some((then, about)) if *then == now => about.clone(),
            // An `.obj` names its libraries at the beginning, and only they are read whole.
            _ if ends_with(&file, "obj") => {
                let textures = named_by(&file, TOP).iter().map(|name| beside(folder, name)).collect();
                About { clips: None, textures }
            }
            _ if now.1 > LARGEST => About::default(),
            _ => json_of(&file).map(|json| about(&json, folder)).unwrap_or_default(),
        };
        (file, (now, about))
    };
    files.into_iter().map(of).collect()
}

#[derive(Default)]
pub(in crate::engine) struct ClipFiles {
    known: Known,
    looking: Option<Receiver<Known>>,
    /// Files came or were written while the headers were read.
    again: bool,
}

impl ClipFiles {
    /// The animations of a file that has nothing else.
    pub fn of(&self, file: &Path) -> Option<Clips> {
        self.known.get(file)?.1.clips
    }

    /// The files with the textures of a model, also those that are not there.
    pub fn textures(&self, file: &Path) -> &[PathBuf] {
        self.known.get(file).map_or(&[], |(_, about)| &about.textures)
    }

    /// Whether a file can still turn out to be one of animations.
    pub fn is_looking(&self) -> bool {
        self.looking.is_some()
    }

    /// Reads the headers of those among `files` that are new or were written.
    pub fn look(&mut self, files: &[PathBuf]) {
        if self.looking.is_some() {
            self.again = true;
            return;
        }
        let files: Vec<PathBuf> = files.iter().filter(|file| has_header(file)).cloned().collect();
        if files.is_empty() {
            self.known.clear();
            return;
        }
        let known = self.known.clone();
        let (send, answer) = channel();
        let work = move || {
            // Nobody waits for it any more when the project was closed.
            let _ = send.send(read(files, &known));
        };
        if std::thread::Builder::new().name("animation files".into()).spawn(work).is_ok() {
            self.looking = Some(answer);
        }
    }

    /// Takes what was read. Whether it is something new.
    pub fn poll(&mut self, files: &[PathBuf]) -> bool {
        let Some(answer) = &self.looking else { return false };
        let read = match answer.try_recv() {
            Ok(read) => read,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.looking = None;
                return false;
            }
        };
        self.looking = None;
        let is_new = read != self.known;
        self.known = read;
        if std::mem::take(&mut self.again) {
            self.look(files);
        }
        is_new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_says_whether_a_file_has_only_animations() {
        let says = |json: &str| about(json.as_bytes(), Path::new("")).clips.map(Clips::says);
        let one = r#"{"animations":[{"samplers":[{"input":0,"output":2},{"input":1,"output":2}]}],
            "accessors":[{"max":[1.5]},{"max":[3.2999]},{}]}"#;
        assert_eq!(says(one).as_deref(), Some("animation, 3.3 s"));
        let four = r#"{"animations":[{"samplers":[]},{},{},{}],"meshes":[]}"#;
        assert_eq!(says(four).as_deref(), Some("4 animations"));
        // One that doesn't say how long it takes, or names something that isn't there.
        let unsaid = r#"{"animations":[{"samplers":[{"input":7}]}]}"#;
        assert_eq!(says(unsaid).as_deref(), Some("1 animation"));

        let model = r#"{"animations":[{"samplers":[]}],"meshes":[{"primitives":[]}]}"#;
        for other in [model, "{}", "nothing", r#"{"animations":7}"#, ""] {
            assert_eq!(says(other), None, "{other}");
        }
    }
}
