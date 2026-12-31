//! The garments of the optional Clothes module, beside those of the project. One that is worn is copied into the project first, with the
//! rest of its folder and its credits, so that the project and an exported game don't need the module.

use horizon::components3d::Materials3D;
use horizon::desktop::PlatformPaths;
use serde_json::Value;

use super::super::super::file_editor::same_project_text;
use super::super::super::incoming;
use super::*;

/// The folder of the module, and where its garments go in a project. Their files name each other by it.
const HOME: &str = "clothes";
/// The credits of the module. Publishing looks for a file with this ending beside each model.
const CREDITS: &str = "credits.json";

pub(super) const INSTALL: &str = "install clothes";
const MISSING: &str = "Clothes module not installed";
/// The garments of the module are made for one body.
pub(super) const FITS: &str = "Fits the Woman character.";

/// What the module has, and which of its garments is in front.
#[derive(Default)]
pub(super) struct Installed {
    /// The folder that has the module in it, or none without the module.
    program: Option<PathBuf>,
    garments: BTreeMap<AssetPath, Rc<GarmentFile>>,
    /// The credits of each folder, as they go beside its models.
    credits: BTreeMap<String, String>,
    pub materials: Arc<Materials3D>,
    pub shots: Option<Rc<Shots>>,
    /// The garments that can't be offered, each with the reason.
    pub wrong: Vec<(String, String)>,
    /// Those that the project doesn't have yet.
    pub offered: BTreeMap<AssetPath, Rc<GarmentFile>>,
    /// The copies in the project that belong together, such as boots and their shafts.
    sets: Vec<Vec<AssetPath>>,
    pub chosen: Option<AssetPath>,
    pub lifts: Option<AssetPath>,
    pub menu_of: RefCell<Option<AssetPath>>,
    pub wants_modules: bool,
}

/// What a copy wrote, or found in the project already.
pub(super) struct Copied {
    /// The garment that somebody chose, and the others of its folder.
    pub garments: Vec<(PathBuf, GarmentFile, String)>,
    pub materials: Vec<(PathBuf, String)>,
    pub added: Vec<PathBuf>,
}

/// `flats` for `clothes/flats/flats.garment.hor`.
fn folder_of(garment: &AssetPath) -> &str {
    garment.as_str().split('/').nth(1).unwrap_or_default()
}

fn file_name(path: &AssetPath) -> &str {
    path.as_str().rsplit('/').next().unwrap_or_default()
}

fn credits_beside(model: &AssetPath) -> PathBuf {
    Path::new(model.file()).with_extension(CREDITS)
}

/// The names of the files in a folder, in order.
fn names_in(folder: &Path, are_folders: bool) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() == are_folders && let Ok(name) = entry.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// The entries of the module's credits that are about one of its folders, with the files named from there.
fn credits_of(credits: &str, folder: &str) -> Result<String, String> {
    let mut all: Value = serde_json::from_str(credits).map_err(|why| format!("Can't read {CREDITS}: {why}"))?;
    let works = all.get_mut("works").and_then(Value::as_array_mut).ok_or_else(|| format!("{CREDITS} has no works"))?;
    works.retain_mut(|work| {
        let Some(files) = work.get_mut("files").and_then(Value::as_array_mut) else { return false };
        *files = files.iter().filter_map(|file| {
            file.as_str()?.strip_prefix(folder)?.strip_prefix('/').map(Value::from)
        }).collect();
        !files.is_empty()
    });
    if works.is_empty() {
        return Err(format!("{CREDITS} doesn't name {folder}"));
    }
    serde_json::to_string_pretty(&all).map(|text| text + "\n").map_err(|why| why.to_string())
}

/// The files of a garment's folder as they are in the project folder `to`, those that name others last.
fn contents(program: &Path, folder: &str, to: &str, credits: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    let from = program.join(HOME).join(folder);
    let names = names_in(&from, false).map_err(|why| format!("Can't open {}: {why}", from.display()))?;
    let mut files = Vec::new();
    for name in names {
        let mut bytes = std::fs::read(from.join(&name)).map_err(|why| format!("Can't read {name}: {why}"))?;
        if name.ends_with(".hor") {
            let text = String::from_utf8(bytes).map_err(|why| format!("Can't read {name}: {why}"))?;
            bytes = text.replace(&format!("\"{HOME}/{folder}/"), &format!("\"{HOME}/{to}/")).into_bytes();
        }
        if incoming::is_model(Path::new(&name)) {
            let beside = Path::new(&name).with_extension(CREDITS).to_string_lossy().into_owned();
            files.push((beside, credits.as_bytes().to_vec()));
        }
        files.push((name, bytes));
    }
    files.sort_by_key(|(name, _)| (name.ends_with(GARMENTS), name.ends_with(MATERIALS)));
    Ok(files)
}

/// Copies the folder of a garment into the project. What is there already stays as it is: if a file there has the same name and other
/// contents, the garment gets a folder of its own.
fn copy_into(root: &Path, program: &Path, garment: &AssetPath, credits: &str) -> Result<Copied, String> {
    let folder = folder_of(garment);
    for number in 1..1000 {
        let to = if number == 1 { folder.to_owned() } else { format!("{folder}_{number}") };
        let files = contents(program, folder, &to, credits)?;
        let place = |name: &str| Path::new(HOME).join(&to).join(name);
        let mut missing = Vec::new();
        let mut is_free = true;
        for (name, bytes) in &files {
            let relative = place(name);
            match std::fs::read(project_file(root, &relative)?) {
                Ok(there) => is_free &= same_project_text(Some(&there), Some(bytes)),
                Err(why) if why.kind() == std::io::ErrorKind::NotFound => missing.push((relative, bytes.clone())),
                Err(why) => return Err(format!("Can't read {}: {why}", relative.display())),
            }
        }
        if !is_free {
            continue;
        }
        let (mut garments, mut materials) = (Vec::new(), Vec::new());
        for (name, bytes) in &files {
            let text = || String::from_utf8(bytes.clone()).map_err(|why| format!("Can't read {name}: {why}"));
            if name.ends_with(GARMENTS) {
                let text = text()?;
                let file = GarmentFile::read(&text).map_err(|why| format!("Can't read {name}: {why}"))?;
                garments.push((place(name), file, text));
            } else if name.ends_with(MATERIALS) {
                materials.push((place(name), text()?));
            }
        }
        // The one that was chosen comes first, since the others may not take its place.
        garments.sort_by_key(|(path, ..)| path.file_name() != Some(file_name(garment).as_ref()));
        let added = incoming::create_files(root, missing)?;
        return Ok(Copied { garments, materials, added });
    }
    Err(format!("Can't copy {}: the project has no free folder for it", spoken(garment)))
}

/// The garments for the same slot in one folder that came with the same credits. Only a copy from a module has them, so garments that somebody
/// made or imported are in no set.
fn sets_in(root: &Path, files: &BTreeMap<AssetPath, Rc<GarmentFile>>) -> Vec<Vec<AssetPath>> {
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (path, file) in files {
        let folder = path.as_str().rsplit_once('/').map_or("", |(folder, _)| folder);
        groups.entry((folder, file.slot)).or_default().push((path, file));
    }
    let credits = |file: &GarmentFile| std::fs::read(root.join(credits_beside(&file.model))).ok();
    groups.into_values().filter(|group| group.len() > 1).filter_map(|group| {
        let first = credits(group[0].1)?;
        let is_set = group[1..].iter().all(|(_, file)| credits(file).as_ref() == Some(&first));
        is_set.then(|| group.into_iter().map(|(path, _)| path.clone()).collect())
    }).collect()
}

impl Installed {
    /// The module of this Hex.
    pub fn of_this_program() -> Self {
        PlatformPaths::program().map_or_else(|_| Self::default(), |program| Self::read(&program))
    }

    pub fn read(program: &Path) -> Self {
        let home = program.join(HOME);
        let Ok(credits) = std::fs::read_to_string(home.join(CREDITS)) else { return Self::default() };
        let mut own = Self {
            program: Some(program.to_owned()),
            shots: Some(Rc::new(Shots::new(program.to_owned(), kept()))),
            ..Self::default()
        };
        let folders = match names_in(&home, true) {
            Ok(folders) => folders,
            Err(why) => {
                own.wrong.push((HOME.to_owned(), why.to_string()));
                return own;
            }
        };
        let mut materials = Vec::new();
        for folder in folders {
            match own.read_folder(&home, &folder, &credits) {
                Ok(found) => materials.extend(found),
                Err((name, why)) => own.wrong.push((name, why)),
            }
        }
        let read = |path: &str| std::fs::read_to_string(program.join(path)).map_err(|why| why.to_string());
        let (read, wrong) = Materials3D::load(&materials, read);
        own.materials = Arc::new(read);
        own.wrong.extend(wrong.into_iter().map(|why| (HOME.to_owned(), why)));
        own.offered = own.garments.clone();
        own
    }

    /// Takes the garments of a folder and gives its materials. A folder with a garment that can't be worn is left out as a whole.
    fn read_folder(&mut self, home: &Path, folder: &str, credits: &str) -> Result<Vec<String>, (String, String)> {
        let of = |why: String| (folder.to_owned(), why);
        let names = names_in(&home.join(folder), false).map_err(|why| of(why.to_string()))?;
        let mut garments = Vec::new();
        for name in names.iter().filter(|name| name.ends_with(GARMENTS)) {
            let wrong = |why: String| (name.clone(), why);
            let text = std::fs::read_to_string(home.join(folder).join(name)).map_err(|why| wrong(why.to_string()))?;
            let file = GarmentFile::read(&text).map_err(wrong)?;
            for named in [&file.model, &file.fabric].into_iter().filter(|path| !path.is_empty()) {
                let is_there = named.file().strip_prefix(&format!("{HOME}/{folder}/")).is_some_and(|name| names.iter().any(|own| own == name));
                if !is_there {
                    return Err(wrong(format!("{} not found", named.as_str())));
                }
            }
            garments.push((AssetPath::new(&format!("{HOME}/{folder}/{name}")), Rc::new(file)));
        }
        if garments.is_empty() {
            return Ok(vec![]);
        }
        self.credits.insert(folder.to_owned(), credits_of(credits, folder).map_err(of)?);
        self.garments.extend(garments);
        Ok(names.iter().filter(|name| name.ends_with(MATERIALS)).map(|name| format!("{HOME}/{folder}/{name}")).collect())
    }

    /// The other garments in the project that belong to a copy.
    pub fn mates(&self, garment: &AssetPath) -> impl Iterator<Item = AssetPath> {
        self.sets.iter().filter(|set| set.contains(garment)).flatten().filter(move |mate| *mate != garment).cloned()
    }

    /// The garments that come with one: those of its folder for the same slot.
    pub fn set_of(&self, garment: &AssetPath) -> impl Iterator<Item = &GarmentFile> {
        let slot = self.garments.get(garment).map(|file| file.slot);
        let is_mate = move |path: &AssetPath, file: &GarmentFile| folder_of(path) == folder_of(garment) && Some(file.slot) == slot;
        self.garments.iter().filter(move |(path, file)| is_mate(path, file)).map(|(_, file)| &**file)
    }

    pub const fn is_there(&self) -> bool {
        self.program.is_some()
    }

    /// Offers what the project doesn't have. A copy is known by the credits beside its model, also after the garment was edited.
    pub fn compare_with(&mut self, root: &Path, files: &BTreeMap<AssetPath, Rc<GarmentFile>>) {
        self.sets = sets_in(root, files);
        let has_copy = |garment: &AssetPath| {
            let credits = self.credits.get(folder_of(garment)).map(String::as_bytes);
            files.iter().filter(|(path, _)| file_name(path) == file_name(garment)).any(|(_, file)| {
                same_project_text(std::fs::read(root.join(credits_beside(&file.model))).ok().as_deref(), credits)
            })
        };
        self.offered = self.garments.iter().filter(|(path, _)| !has_copy(path)).map(|(path, file)| (path.clone(), file.clone())).collect();
        self.chosen.take_if(|chosen| !self.offered.contains_key(chosen));
    }
}

impl Outfit {
    /// The line that leads to the module while it isn't installed.
    pub(super) fn build_installed(&self, parts: &mut Parts<'_>) {
        if !self.installed.is_there() {
            parts.actions(INSTALL, vec![Tool::words(MISSING), Tool::new(INSTALL, "Install…").with_variant(Variant::Secondary)]);
        }
    }

    /// The garment of the module on a card.
    pub(super) fn offer_at(&self, list: &str, line: usize) -> Option<AssetPath> {
        (list == CARDS).then(|| self.shelf().offer(line).cloned()).flatten()
    }

    /// Copies a garment of the module into the project. It is worn as soon as it is there.
    pub(super) fn take_offer(&mut self, garment: &AssetPath) {
        let (Some(program), Some(credits)) = (self.installed.program.clone(), self.installed.credits.get(folder_of(garment)).cloned()) else { return };
        let state = (self.root.clone(), program, garment.clone(), credits);
        self.changed();
        if let Err((_, why)) = self.wardrobe_task.start_with(state, |(root, program, garment, credits)| {
            copy_into(&root, &program, &garment, &credits).map(presets::WardrobeWritten::Copied)
        }) {
            self.said = Some((why, true));
        }
    }

    /// Whether what was said is about the module.
    pub(super) fn installed_heard(&mut self, part: &str, said: &Said) -> bool {
        if part == INSTALL {
            self.installed.wants_modules |= matches!(said, Said::Pressed(_));
            return true;
        }
        let line = match said {
            Said::Chose(Some(line)) | Said::Took(line, _) | Said::Lifted(line) => *line,
            _ => return false,
        };
        let Some(garment) = self.offer_at(part, line) else {
            self.installed.chosen = None;
            return false;
        };
        if matches!(said, Said::Lifted(_)) {
            self.installed.lifts = Some(garment);
            self.revision += 1;
            return true;
        }
        self.chosen = None;
        self.installed.chosen = Some(garment.clone());
        self.changed();
        if matches!(said, Said::Took(_, Taken::Twice | Taken::Entered)) {
            self.take_offer(&garment);
        }
        true
    }

    pub(super) fn offer_shot(&self, garment: &AssetPath, file: &GarmentFile) -> Shown {
        self.installed.shots.as_ref().map_or_else(Shown::default, |shots| shots.garment(garment, file, &self.installed.materials))
    }

    /// Takes what a copy brought into the project, and puts it on in one step.
    pub(super) fn take_copy(&mut self, copied: Copied) -> Vec<Result<PathBuf, String>> {
        let place = |path: &Path| AssetPath::new(&path.to_string_lossy());
        let materials: Texts = copied.materials.iter().map(|(path, text)| (place(path), Rc::from(text.as_str()))).collect();
        // A material of the project that was changed here and isn't saved stays.
        for state in self.back.iter_mut().chain(&mut self.forth) {
            for (path, text) in &materials {
                state.materials.entry(path.clone()).or_insert_with(|| text.clone());
            }
        }
        self.bench.take_files(materials, &mut self.now.materials);
        let mut garments = Vec::new();
        for (path, file, text) in copied.garments {
            let (path, file) = (place(&path), Rc::new(file));
            for state in std::iter::once(&mut self.now).chain(&mut self.back).chain(&mut self.forth) {
                state.files.entry(path.clone()).or_insert_with(|| file.clone());
            }
            self.saved.insert(path.clone(), file);
            self.saved_texts.insert(path.clone(), text.into());
            garments.push(path);
        }
        self.installed.compare_with(&self.root, &self.saved);
        self.wear_together(&garments);
        self.chosen = garments.first().cloned();
        let name = self.chosen.as_ref().map(spoken).unwrap_or_default();
        self.said = Some((format!("Wearing {name}, copied into the project"), false));
        copied.added.into_iter().map(|path| Ok(self.root.join(path))).collect()
    }

    /// A garment of the project with those that belong to it, itself first.
    pub(super) fn set_with(&self, garment: &AssetPath) -> Vec<AssetPath> {
        let mates = self.installed.mates(garment).filter(|mate| self.now.files.contains_key(mate));
        std::iter::once(garment.clone()).chain(mates).collect()
    }

    /// What has to come off for a garment, with what belongs to it. `set` are the garments that are put on together.
    pub(super) fn replaced_by(&self, file: &GarmentFile, set: &[AssetPath]) -> Vec<AssetPath> {
        let mut gone: Vec<_> = self.worn_files().filter(|(_, other)| file.replaces(other)).map(|(path, _)| path.clone()).collect();
        let mates: Vec<_> = gone.iter().flat_map(|path| self.installed.mates(path)).filter(|mate| self.is_worn(mate) && !set.contains(mate)).collect();
        gone.extend(mates);
        gone
    }

    /// Puts on garments that belong together, in one step. The first one counts if two take the same place.
    pub(super) fn wear_together(&mut self, set: &[AssetPath]) {
        if set.iter().all(|garment| self.is_worn(garment)) {
            return;
        }
        self.step(None);
        for (at, garment) in set.iter().enumerate() {
            let file = self.now.files[garment].clone();
            let is_taken = set[..at].iter().any(|before| file.replaces(&self.now.files[before]));
            if !is_taken && !self.is_worn(garment) {
                let gone = self.replaced_by(&file, set);
                self.now.worn.retain(|own| !gone.contains(&own.garment));
                self.put_on(garment);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINEN: &str = "material Linen { base_color: 0xffffff, maps: { base_color: \"clothes/flats/linen.png\" } }\n";

    /// A module with flats and with boots that are two garments.
    fn module() -> tempfile::TempDir {
        let program = tempfile::tempdir().unwrap();
        let garment = |slot: &str, layer: u8, model: &str| {
            let folder = model.split('/').next().unwrap();
            format!("let garment = {{ slot: \"{slot}\", layer: {layer}, model: \"clothes/{model}\", fabric: \"clothes/{folder}/linen.material.hor\" }};\n")
        };
        let files = [
            ("flats/flats.garment.hor", garment("shoes", 4, "flats/flats.glb")),
            ("flats/flats.glb", "model of the flats".into()),
            ("flats/linen.material.hor", LINEN.into()),
            ("flats/linen.png", "image".into()),
            ("boots/boots.garment.hor", garment("shoes", 4, "boots/boots.glb")),
            ("boots/boots.glb", "model of the boots".into()),
            ("boots/boot_shafts.garment.hor", garment("shoes", 3, "boots/boot_shafts.glb")),
            ("boots/boot_shafts.glb", "model of the shafts".into()),
            ("boots/linen.material.hor", LINEN.replace("flats", "boots")),
            ("credits.json", r#"{ "about": "Sources", "works": [
                { "name": "Flats", "files": ["flats/flats.glb", "flats/linen.png"], "by": "Ada", "license": "CC0-1.0" },
                { "name": "Boots", "files": ["boots/boots.glb", "boots/boot_shafts.glb"], "by": "Grace", "license": "CC0-1.0" },
                { "name": "Fitting", "files": ["README.md", "flats/flats.glb", "boots/boots.glb"], "by": "Hex", "license": "CC0-1.0" }
            ] }"#.into()),
        ];
        for (name, text) in files {
            let path = program.path().join(HOME).join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        program
    }

    fn page(root: &Path, program: &Path) -> Outfit {
        Outfit { root: root.to_owned(), installed: Installed::read(program), ..Outfit::default() }
    }

    fn cards(own: &Outfit) -> Vec<(String, bool)> {
        own.shelf().stands.iter().map(|stand| (stand.name.clone(), stand.is_installed)).collect()
    }

    fn worn(own: &Outfit) -> Vec<&str> {
        own.now.worn.iter().map(|own| own.garment.as_str()).collect()
    }

    fn card(own: &Outfit, name: &str) -> usize {
        cards(own).iter().position(|(card, is_installed)| card == name && *is_installed).unwrap()
    }

    fn wear(own: &mut Outfit, name: &str) -> Vec<PathBuf> {
        let line = card(own, name);
        own.heard(Side::Cards, CARDS, Said::Took(line, Taken::Twice));
        own.finished_saves(None).into_iter().map(Result::unwrap).collect()
    }

    #[test]
    fn a_garment_of_the_module_is_copied_with_its_credits_and_worn() {
        let (root, program) = (tempfile::tempdir().unwrap(), module());
        let mut own = page(root.path(), program.path());
        let text = "let garment = { slot: \"hat\", model: \"clothes/hat.glb\" };";
        own.now.files.insert(AssetPath::new("clothes/hat.garment.hor"), Rc::new(GarmentFile::read(text).unwrap()));
        own.saved = own.now.files.clone();
        assert!(own.installed.wrong.is_empty(), "{:?}", own.installed.wrong);
        assert_eq!(cards(&own), [("Hat".into(), false), ("Boot Shafts".into(), true), ("Boots".into(), true), ("Flats".into(), true)]);

        // To look at it copies nothing.
        let line = card(&own, "Flats");
        own.heard(Side::Cards, CARDS, Said::Took(line, Taken::Pressed));
        assert!(own.wardrobe_task.finish(None).is_none() && !root.path().join(HOME).exists());

        let added = wear(&mut own, "Flats");
        let copy = root.path().join("clothes/flats");
        assert_eq!(added.len(), 5);
        assert!(added.iter().all(|file| file.starts_with(root.path()) && file.is_file()), "{added:?}");
        for name in ["flats.garment.hor", "flats.glb", "linen.material.hor", "linen.png"] {
            assert_eq!(std::fs::read(copy.join(name)).unwrap(), std::fs::read(program.path().join("clothes/flats").join(name)).unwrap(), "{name}");
        }
        let credits: Value = serde_json::from_slice(&std::fs::read(copy.join("flats.credits.json")).unwrap()).unwrap();
        let works: Vec<_> = credits["works"].as_array().unwrap().iter().map(|work| (work["by"].as_str().unwrap(), work["files"].to_string())).collect();
        assert_eq!(works, [("Ada", r#"["flats.glb","linen.png"]"#.to_owned()), ("Hex", r#"["flats.glb"]"#.to_owned())]);

        assert_eq!(worn(&own), ["clothes/flats/flats.garment.hor"]);
        assert_eq!(own.title(), "flats.garment.hor");
        assert!(!own.is_changed() && own.bench.materials(false).get(&AssetPath::new("clothes/flats/linen.material.hor")).is_some());
        assert!(cards(&own).contains(&("Flats".into(), false)) && !cards(&own).contains(&("Flats".into(), true)));
        own.history(false);
        assert!(worn(&own).is_empty() && own.now.files.len() == 2 && own.now.materials.len() == 1, "the files stay in the project");
        own.history(true);
        assert_eq!(worn(&own).len(), 1);
    }

    #[test]
    fn without_the_module_a_line_leads_to_the_installer() {
        let (root, program) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut own = page(root.path(), program.path());
        assert!(!own.installed.is_there() && cards(&own).is_empty());
        assert!(!own.take_modules_request());
        own.heard(Side::Cards, INSTALL, Said::Pressed(INSTALL.into()));
        assert_eq!([own.take_modules_request(), own.take_modules_request()], [true, false]);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_garment_that_is_used_twice_is_copied_once() {
        let (root, program) = (tempfile::tempdir().unwrap(), module());
        let mut own = page(root.path(), program.path());
        assert_eq!(wear(&mut own, "Flats").len(), 5);
        own.toggle(&AssetPath::new("clothes/flats/flats.garment.hor"));
        assert!(worn(&own).is_empty());

        // The window of another figure still offers it, and takes what is there.
        let mut other = page(root.path(), program.path());
        assert!(wear(&mut other, "Flats").is_empty());
        assert_eq!(worn(&other), ["clothes/flats/flats.garment.hor"]);
        assert_eq!(std::fs::read_dir(root.path().join(HOME)).unwrap().count(), 1);

        // It is known as a copy after an edit, too.
        let text = "let garment = { slot: \"shoes\", layer: 6, model: \"clothes/flats/flats.glb\" };";
        let edited = BTreeMap::from([(AssetPath::new("clothes/flats/flats.garment.hor"), Rc::new(GarmentFile::read(text).unwrap()))]);
        own.installed.compare_with(root.path(), &edited);
        assert!(!own.installed.offered.keys().any(|path| path.as_str().contains("flats")) && own.installed.offered.len() == 2);
    }

    #[test]
    fn a_file_of_the_project_with_the_same_name_is_never_overwritten() {
        let (root, program) = (tempfile::tempdir().unwrap(), module());
        let mine = root.path().join("clothes/flats");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("flats.glb"), "my own model").unwrap();
        let text = "let garment = { slot: \"shoes\", model: \"clothes/flats/flats.glb\" };";
        std::fs::write(mine.join("flats.garment.hor"), text).unwrap();
        let mut own = page(root.path(), program.path());
        own.now.files.insert(AssetPath::new("clothes/flats/flats.garment.hor"), Rc::new(GarmentFile::read(text).unwrap()));
        own.saved = own.now.files.clone();
        own.installed.compare_with(root.path(), &own.saved);
        assert_eq!(cards(&own).iter().filter(|(name, _)| name == "Flats").count(), 2);

        assert_eq!(wear(&mut own, "Flats").len(), 5);
        assert_eq!(std::fs::read_to_string(mine.join("flats.glb")).unwrap(), "my own model");
        assert_eq!(std::fs::read_to_string(mine.join("flats.garment.hor")).unwrap(), text);
        assert_eq!(std::fs::read_dir(&mine).unwrap().count(), 2);
        assert_eq!(worn(&own), ["clothes/flats_2/flats.garment.hor"]);
        let copy = &own.now.files[&AssetPath::new("clothes/flats_2/flats.garment.hor")];
        assert_eq!((copy.model.as_str(), copy.fabric.as_str()), ("clothes/flats_2/flats.glb", "clothes/flats_2/linen.material.hor"));
        let fabric = std::fs::read_to_string(root.path().join("clothes/flats_2/linen.material.hor")).unwrap();
        assert!(fabric.contains("\"clothes/flats_2/linen.png\""), "{fabric}");
        assert!(root.path().join("clothes/flats_2/flats.credits.json").is_file());
        assert!(!cards(&own).contains(&("Flats".into(), true)));
    }

    #[test]
    fn boots_and_their_shafts_are_worn_together_by_drag_or_menu() {
        for by_menu in [false, true] {
            let (root, program) = (tempfile::tempdir().unwrap(), module());
            let mut own = page(root.path(), program.path());
            let line = card(&own, "Boots");
            if by_menu {
                assert!(!own.menu(CARDS, line).is_empty());
                own.picked(MENU_WEAR);
            } else {
                assert_eq!(own.carries(CARDS, line).as_deref(), Some("Boots"));
                own.heard(Side::Cards, CARDS, Said::Lifted(line));
                assert_eq!(own.held().unwrap().name, "Boots");
                own.dropped(true);
            }
            assert_eq!(own.finished_saves(None).len(), 7);
            assert_eq!(worn(&own), ["clothes/boots/boots.garment.hor", "clothes/boots/boot_shafts.garment.hor"]);
            assert_eq!(own.title(), "boots.garment.hor");
            own.history(false);
            assert!(worn(&own).is_empty(), "both are one step");
        }
    }

    #[test]
    fn the_shafts_come_off_with_the_boots() {
        let (root, program) = (tempfile::tempdir().unwrap(), module());
        let mut own = page(root.path(), program.path());
        let both = ["clothes/boots/boots.garment.hor", "clothes/boots/boot_shafts.garment.hor"];
        let [boots, flats] = [both[0], "clothes/flats/flats.garment.hor"].map(AssetPath::new);
        wear(&mut own, "Boots");
        let line = card(&own, "Flats");
        own.heard(Side::Cards, CARDS, Said::Lifted(line));
        assert_eq!(own.held().unwrap().does[1..], ["Replaces Boots and Boot Shafts"]);
        own.dropped(true);
        own.finished_saves(None);
        assert_eq!(worn(&own), [flats.as_str()]);

        // The same with the copies in the project, and each time in one step.
        own.toggle(&boots);
        assert_eq!(worn(&own), both);
        own.toggle(&flats);
        assert_eq!(worn(&own), [flats.as_str()]);
        own.history(false);
        assert_eq!(worn(&own), both);
        own.toggle(&boots);
        assert!(worn(&own).is_empty());
        own.history(false);
        assert_eq!(worn(&own), both);

        // A page that was just opened knows it from the files, also without the module.
        let mut other = page(root.path(), root.path());
        (other.now.files, other.saved) = (own.now.files.clone(), own.now.files.clone());
        other.installed.compare_with(root.path(), &other.saved);
        assert!(!other.installed.is_there());
        other.toggle(&boots);
        other.toggle(&flats);
        assert_eq!(worn(&other), [flats.as_str()]);

        // Two layers that somebody made in one folder are no set.
        for name in ["boots", "boot_shafts"] {
            std::fs::remove_file(root.path().join(format!("clothes/boots/{name}.credits.json"))).unwrap();
        }
        other.installed.compare_with(root.path(), &other.saved);
        other.toggle(&boots);
        assert_eq!(worn(&other), [boots.as_str()]);
    }

    #[test]
    fn a_garment_without_credits_or_model_is_not_offered() {
        let (root, program) = (tempfile::tempdir().unwrap(), module());
        let home = program.path().join(HOME);
        std::fs::remove_file(home.join("boots/boot_shafts.glb")).unwrap();
        let credits = std::fs::read_to_string(home.join(CREDITS)).unwrap();
        std::fs::write(home.join(CREDITS), credits.replace("flats/", "sandals/")).unwrap();
        let own = page(root.path(), program.path());
        assert!(own.installed.is_there() && cards(&own).is_empty());
        let wrong: Vec<_> = own.installed.wrong.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(wrong, ["boot_shafts.garment.hor", "flats"]);

        let program = module();
        std::fs::write(program.path().join("clothes/flats/linen.material.hor"), "material Linen { roughness: }").unwrap();
        let own = page(root.path(), program.path());
        assert!(own.installed.wrong.len() == 1 && own.installed.wrong[0].1.contains("linen"), "{:?}", own.installed.wrong);
    }
}
