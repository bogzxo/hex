//! The plants and stones of the forest sample for the biomes of a project that has none. The sample is a module of Hex and lies on
//! this computer once it is installed, so nothing is downloaded here. A copy goes into the project, and the sources go with it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;

use super::{EngineWorkspaceView, biomes3d, incoming};
use crate::hidl_project::samples;

const SAMPLE: &str = "forest";
const SOURCES: &str = "SOURCES.md";
/// Everything in the sample has this license. `SOURCES.md` says so for each file.
const LICENSE: &str = "CC0 1.0";

/// What the panel of the brush says about models below the biomes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Offer {
    /// The project has its models.
    #[default]
    Nothing,
    /// The sample isn't installed.
    Module,
    Copy(Copying),
    /// They are on their way into this folder of the project.
    Copies(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Copying {
    from: PathBuf,
    to: PathBuf,
    /// The folder in the project, as a scene names it.
    place: String,
    /// By their paths in both folders. The models come last.
    files: Vec<String>,
    models: usize,
    bytes: u64,
}

impl Offer {
    pub fn of(root: &Path) -> Self {
        Self::from_sample(&samples::folder().join(SAMPLE), root)
    }

    pub(super) fn from_sample(sample: &Path, root: &Path) -> Self {
        if biomes3d::nature_set(root).is_some() {
            return Self::Nothing;
        }
        let from = sample.join("models");
        if !biomes3d::is_nature_set(&from) {
            return Self::Module;
        }
        let place = if root.join("assets").is_dir() { "assets/models/forest" } else { "models/forest" };
        let to = root.join(place);
        let models: BTreeSet<&str> = biomes3d::files_of_set().filter(|model| from.join(model).is_file()).collect();
        let beside = models.iter().flat_map(|model| incoming::named_by(&from.join(model), incoming::TOP));
        let grounds = biomes3d::maps_not_in(root).map(|map| format!("textures/{map}"));
        let beside: BTreeSet<String> = beside.chain(grounds).filter(|file| from.join(file).is_file()).collect();
        let count = models.len();
        // Whoever stops halfway has no set yet and is offered the rest.
        let last = models.into_iter().map(str::to_owned);
        let files: Vec<String> = beside.into_iter().chain(last).filter(|file| !to.join(file).is_file()).collect();
        let size = |file: &String| std::fs::metadata(from.join(file)).map_or(0, |file| file.len());
        let bytes = files.iter().map(size).sum();
        Self::Copy(Copying { place: place.to_owned(), to, files, models: count, bytes, from })
    }

    /// What it says in the panel.
    pub fn says(&self) -> Option<String> {
        match self {
            Self::Nothing => None,
            Self::Module if cfg!(windows) => Some("The module Forest Sample contains models for all biomes. Install it from Help > Modules and Updates.".to_owned()),
            Self::Module => Some("The module Forest Sample contains models for all biomes. It is only available in Hex for Windows.".to_owned()),
            Self::Copy(copy) => Some(format!("Forest Sample: {}, license {LICENSE}.", copy.size())),
            Self::Copies(place) => Some(format!("Copying models to {place}...")),
        }
    }

    /// The same for an agent, which has a call and no button.
    pub fn tells(&self) -> String {
        match self {
            Self::Copy(copy) => format!(" do add_models copies {}, license {LICENSE}, from the installed Forest Sample to {}.", copy.size(), copy.place),
            Self::Module => self.says().map(|says| format!(" {says}")).unwrap_or_default(),
            Self::Nothing | Self::Copies(_) => String::new(),
        }
    }
}

impl Copying {
    fn size(&self) -> String {
        format!("{} models, {} MB", self.models, self.bytes.div_ceil(1 << 20))
    }

    /// Copies what isn't there yet and leaves every file of the project as it is. Says what was done.
    pub fn run(&self) -> Result<String, String> {
        let sources = self.from.with_file_name(SOURCES);
        let place = self.to.join(SOURCES);
        let sources = (sources.is_file() && !place.exists()).then_some((sources, place));
        let files = self.files.iter().map(|file| (self.from.join(file), self.to.join(file)));
        let mut all = sources.into_iter().chain(files);
        all.try_for_each(|(from, to)| incoming::copy(&from, &to)).map_err(|error| format!("Can't copy the models to {}: {error}", self.place))?;
        Ok(format!("{} added to {}. License {LICENSE}, sources in {SOURCES}.", self.size(), self.place))
    }
}

/// The models for an agent, in its own call.
pub(super) fn add(root: &Path) -> Result<String, String> {
    match Offer::of(root) {
        Offer::Copy(copy) => copy.run(),
        Offer::Nothing | Offer::Copies(_) => Err("The project has the models of the Forest Sample already.".to_owned()),
        module @ Offer::Module => Err(module.says().unwrap_or_default()),
    }
}

impl EngineWorkspaceView {
    /// Copies the models that the panel offers, beside the window.
    pub(super) fn bring_models(&mut self) {
        let Some(view) = self.view3d.get_mut() else { return };
        let Offer::Copy(copy) = &view.brush.offer else { return };
        let (copy, (send, results)) = (copy.clone(), channel());
        view.brush.offer = Offer::Copies(copy.place.clone());
        let work = move || _ = send.send(copy.run().map(incoming::Arrived::Set));
        match std::thread::Builder::new().name("models into the project".into()).spawn(work) {
            Ok(_) => self.incoming.push(incoming::Incoming { results, place: None }),
            Err(error) => {
                self.push_console(format!("Can't copy the models: {error}"), true);
                self.renew_biome();
            }
        }
    }

    /// Gives the terrain the plants of the chosen biome once their models are there, and otherwise offers them again.
    pub(super) fn renew_biome(&mut self) {
        let Some(view) = self.view3d.get_mut() else { return };
        view.brush.offer = Offer::default();
        if let Some(which) = view.brush.biome() {
            self.prepare_biome(which, false);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A sample with a few models that are small enough for a test.
    pub(in crate::engine) fn sample(folder: &Path) -> PathBuf {
        let sample = folder.join("samples/forest");
        let write = |name: &str, text: &str| {
            let file = sample.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        for name in ["fir_young", "undergrowth", "reed"] {
            write(&format!("models/{name}.gltf"), &format!(r#"{{"buffers":[{{"uri":"{name}.bin"}}],"images":[{{"uri":"textures/{name}_color.png"}}]}}"#));
            write(&format!("models/{name}.bin"), "1234");
            write(&format!("models/textures/{name}_color.png"), name);
        }
        write("models/textures/forest_floor_color.jpg", "floor");
        write("models/MidTall.gltf", "{}");
        write("SOURCES.md", "sources");
        sample
    }

    #[test]
    fn a_project_gets_the_models_with_all_that_they_need_and_keeps_its_own() {
        let home = tempfile::tempdir().unwrap();
        let (sample, root) = (sample(home.path()), home.path().join("project"));
        std::fs::create_dir_all(root.join("models/forest")).unwrap();
        std::fs::write(root.join("models/forest/reed.bin"), "mine").unwrap();
        assert_eq!(Offer::from_sample(&home.path().join("nowhere"), &root), Offer::Module);

        let offer = Offer::from_sample(&sample, &root);
        assert_eq!(offer.says().unwrap(), "Forest Sample: 3 models, 1 MB, license CC0 1.0.");
        let Offer::Copy(copy) = &offer else { panic!("{offer:?}") };
        assert_eq!(copy.files.last().map(String::as_str), Some("undergrowth.gltf"), "the set is known by it");
        assert_eq!(copy.run().unwrap(), "3 models, 1 MB added to models/forest. License CC0 1.0, sources in SOURCES.md.");
        for file in ["fir_young.gltf", "fir_young.bin", "textures/undergrowth_color.png", "textures/forest_floor_color.jpg", "SOURCES.md"] {
            assert!(root.join("models/forest").join(file).is_file(), "{file}");
        }
        assert_eq!(std::fs::read_to_string(root.join("models/forest/reed.bin")).unwrap(), "mine");
        assert!(!root.join("models/forest/MidTall.gltf").exists(), "no biome has it");
        assert_eq!(Offer::from_sample(&sample, &root), Offer::Nothing);
    }
}
