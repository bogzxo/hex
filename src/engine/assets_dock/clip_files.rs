//! Which model files of a project hold nothing but animations. A `.glb` may be either, and its header says so without
//! the rest being read. The headers are read on a thread, and one again only once its file is another.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::engine::incoming::json_of;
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
            1 if self.seconds > 0.0 => format!("Animation, {:.1} s", self.seconds),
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

/// `None` for a model, and for a header that can't be read, which is said by who shows the model.
fn clips_in(json: &[u8]) -> Option<Clips> {
    let header: Header = serde_json::from_slice(json).ok()?;
    if !header.meshes.is_empty() || header.animations.is_empty() {
        return None;
    }
    let samplers = header.animations.iter().flat_map(|animation| &animation.samplers);
    let ends = samplers.filter_map(|sampler| header.accessors.get(sampler.input)?.max.first().copied());
    let seconds = ends.filter(|end| end.is_finite()).fold(0.0, f32::max);
    Some(Clips { count: header.animations.len(), seconds })
}

fn has_header(file: &Path) -> bool {
    file.extension().is_some_and(|end| end.eq_ignore_ascii_case("glb") || end.eq_ignore_ascii_case("gltf"))
}

/// What was read of each file, and which file that was.
type Known = HashMap<PathBuf, (Stamp, Option<Clips>)>;

fn read(files: Vec<PathBuf>, known: &Known) -> Known {
    let of = |file: PathBuf| {
        let now = std::fs::metadata(&file).map_or((None, 0), |about| stamp(&about));
        let clips = match known.get(&file) {
            Some((then, clips)) if *then == now => *clips,
            _ if now.1 > LARGEST => None,
            _ => json_of(&file).ok().and_then(|json| clips_in(&json)),
        };
        (file, (now, clips))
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
        self.known.get(file)?.1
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
        let says = |json: &str| clips_in(json.as_bytes()).map(Clips::says);
        let one = r#"{"animations":[{"samplers":[{"input":0,"output":2},{"input":1,"output":2}]}],
            "accessors":[{"max":[1.5]},{"max":[3.2999]},{}]}"#;
        assert_eq!(says(one).as_deref(), Some("Animation, 3.3 s"));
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
