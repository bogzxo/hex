//! What there is to see and to change of the materials of a project: the family of one with those that wear it, its wear, and all of
//! its values. Both the Character Editor and the tab of a material file show it. They have the texts of the files and the steps back,
//! and a [`Bench`] changes the texts.

pub(super) mod file;
mod samples;
pub(super) mod shots;
mod values;
mod wear;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use horizon::assets3d::AssetPath;
use horizon::components3d::{Material3D, Materials3D};
use horizon::hidl::Value;
use horizon::hidl::documents::{PresetKind, set_preset_field};
use horizon_ui::controls::Tool;
use horizon_ui::lists::{LineSign, LineSource, ListLine, Taken};
use horizon_ui::look::parts::Variant;
use horizon_ui::theme::Tone;
use horizon_ui::view::{Field, Parts, Rows, Said};

use super::file_editor::{ProjectSave, TextWrite, TextWritten, project_file};
use super::schema3d;
use super::thumbs::Shot;
use crate::words::counted;
use file::{Texts, beside, is_name, name_of, read, variant_of};
pub(super) use samples::PreviewOn;
use samples::{SAMPLES, Sample};
use shots::{Shots, Shown};

/// The component with the fields of a material.
const KIND: &str = "Material3D";

/// The parts of the panels.
const FAMILY: &str = "family";
const VARIANTS: &str = "variants";
const MAKES: &str = "makes";
const NAME: &str = "name";
const NAME_WRONG: &str = "name wrong";
const RULE: &str = "rule";
const USED: &str = "used by";
const USERS: &str = "users";
const PAGE: &str = "material";
const NOTHING: &str = "nothing";
const SOURCE_ACTIONS: &str = "material source";
const OPEN_SOURCE: &str = "open source";
/// The buttons below the variants.
const NEW: &str = "new";
const CREATE: &str = "create";
const CANCEL: &str = "cancel";

/// Something that has the material.
pub(super) struct User {
    pub name: String,
    pub says: String,
    pub shot: Option<Shot>,
    pub is_scene: bool,
}

impl User {
    pub fn scene(path: &Path) -> Self {
        let says = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let name = says.strip_suffix(".scene.hor").unwrap_or(&says).to_owned();
        Self { name, says, shot: None, is_scene: true }
    }
}

/// What came of something that somebody did in the panels.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Done {
    /// No file is another one now.
    Looked,
    /// The texts are others. Two after each other with the same word belong to one step.
    Changed(Option<String>),
    /// The same with a new file, which is in front now.
    Made(AssetPath),
    /// Somebody wants to see one of those that have the material.
    Shows(usize, Taken),
    OpenSource(AssetPath),
}

/// The name of a new variant while somebody types it.
#[derive(Default)]
struct Naming {
    name: String,
    /// Said once somebody tried to use it.
    wrong: String,
}

#[derive(Default)]
pub(super) struct Bench {
    root: PathBuf,
    shots: Option<Rc<Shots>>,
    /// As the files are on the disk.
    saved: Texts,
    /// What the engine reads in the texts as they are here, and in the files.
    read: Arc<Materials3D>,
    read_saved: Arc<Materials3D>,
    wrong: Vec<String>,
    chosen: Option<AssetPath>,
    /// The groups that somebody opened or closed. The others are open if they have something in them.
    open: BTreeMap<&'static str, bool>,
    /// The images of the project, and the thread that looks for them.
    images: Option<Rc<[String]>>,
    map_images: super::thumbs::ThumbCache,
    finds: Option<Receiver<Vec<String>>>,
    naming: Option<Naming>,
    asks: Vec<AssetPath>,
    conflicts: BTreeMap<AssetPath, Option<Vec<u8>>>,
    /// The effect of the wear that is open, by its number in the file.
    effect: Option<usize>,
    lifts: Option<usize>,
    preview_on: PreviewOn,
    sample: Sample,
    preview_rain: Option<bool>,
}

/// The images below a folder, by their places in the project.
fn images_in(root: &Path) -> Vec<String> {
    let (mut found, mut folders) = (vec![], vec![root.to_owned()]);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            let name = name.to_string_lossy();
            if name.starts_with('.') || matches!(&*name, "target" | "dist" | "node_modules") {
                continue;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(path);
            } else if is_image(&path)
                && let Ok(inside) = path.strip_prefix(root)
            {
                found.push(inside.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

fn is_image(path: &Path) -> bool {
    let end = path.extension().and_then(|end| end.to_str()).unwrap_or_default();
    ["png", "jpg", "jpeg"].iter().any(|own| end.eq_ignore_ascii_case(own))
}

impl Bench {
    pub fn new(root: PathBuf, shots: Rc<Shots>) -> Self {
        Self { root, shots: Some(shots), ..Self::default() }
    }

    /// The materials as they are here, or as their files have them.
    pub fn materials(&self, are_saved: bool) -> &Arc<Materials3D> {
        if are_saved { &self.read_saved } else { &self.read }
    }

    pub fn chosen(&self) -> Option<&AssetPath> {
        self.chosen.as_ref()
    }

    pub fn choose(&mut self, material: AssetPath) {
        if self.chosen.as_ref() != Some(&material) {
            (self.effect, self.naming) = (None, None);
            self.reset_sample();
        }
        self.chosen = Some(material);
        if self.images.is_none() {
            self.find_images();
        }
    }

    fn find_images(&mut self) {
        let (send, receive) = channel();
        let root = self.root.clone();
        let work = move || drop(send.send(images_in(&root)));
        self.finds = std::thread::Builder::new().name("images".into()).spawn(work).is_ok().then_some(receive);
    }

    /// The images of the project may be others now.
    pub fn files_changed(&mut self, files: &[PathBuf]) {
        if self.images.is_some() && (files.is_empty() || files.iter().any(|file| is_image(file))) {
            self.map_images.clear();
            self.find_images();
        }
    }

    /// Takes the images once they are found. Whether they are there now, and whether they are still to come.
    pub fn poll(&mut self) -> (bool, bool) {
        let turn = self.map_images.turn();
        self.map_images.poll();
        let drawn = self.map_images.turn() != turn;
        let pending = self.map_images.pending();
        let Some(finds) = &self.finds else { return (drawn, pending) };
        let found = match finds.try_recv() {
            Err(TryRecvError::Empty) => return (drawn, true),
            Ok(found) => found,
            Err(TryRecvError::Disconnected) => vec![],
        };
        (self.finds, self.images) = (None, Some(found.into()));
        (true, pending)
    }

    /// Whether the files say what they did.
    pub fn knows(&self, files: &Texts) -> bool {
        self.saved == *files
    }

    /// What the files say now. What was changed here and isn't saved stays, and is still known by what the file had before.
    pub fn learn(&mut self, files: Texts, now: &mut Texts) {
        let mut files = files;
        let mut new = files.clone();
        for (path, text) in now.iter() {
            let before = self.saved.get(path);
            if before != Some(text) && files.get(path) != Some(text) {
                new.insert(path.clone(), text.clone());
                match before {
                    Some(before) => drop(files.insert(path.clone(), before.clone())),
                    None => drop(files.remove(path)),
                }
            }
        }
        (*now, self.saved) = (new, files);
        self.read_saved = read(&self.saved).0;
        self.read_again(now);
    }

    /// Takes files that were just written into the project.
    pub fn take_files(&mut self, files: Texts, now: &mut Texts) {
        let mut saved = self.saved.clone();
        saved.extend(files);
        self.learn(saved, now);
    }

    /// The texts are others now, by a step back for example.
    pub fn read_again(&mut self, now: &Texts) {
        (self.read, self.wrong) = read(now);
        if self.chosen.as_ref().is_some_and(|chosen| !now.contains_key(chosen)) {
            self.chosen = None;
        }
        let count = self.look().map_or(0, |look| look.wear.effects.len());
        self.effect = self.effect.filter(|at| *at < count);
    }

    /// The material in front with all of its values.
    fn look(&self) -> Option<&Arc<Material3D>> {
        self.read.get(self.chosen.as_ref()?)
    }

    pub fn shot(&self, material: &AssetPath) -> Shown {
        let Some((look, shots)) = self.read.get(material).zip(self.shots.as_ref()) else { return Shown::default() };
        shots.ball(material.as_str(), look, &self.read)
    }

    fn put(&mut self, now: &mut Texts, material: AssetPath, text: &str) {
        now.insert(material, Rc::from(text));
        self.read_again(now);
    }

    /// Gives a field of the material in front another value, or that of its base. `about` says which changes belong together.
    fn edit(&mut self, now: &mut Texts, about: &str, field: &str, value: Option<&str>) -> Done {
        self.edit_text(now, about, |text| set_preset_field(PresetKind::Material, text, field, value).ok())
    }

    fn edit_text(&mut self, now: &mut Texts, about: &str, edit: impl FnOnce(&str) -> Option<String>) -> Done {
        let Some((path, text)) = self.chosen.as_ref().and_then(|path| now.get_key_value(path)) else { return Done::Looked };
        let Some(new) = edit(text) else { return Done::Looked };
        if new == **text {
            return Done::Looked;
        }
        self.put(now, path.clone(), &new);
        Done::Changed(Some(about.to_owned()))
    }

    fn set(&mut self, now: &mut Texts, field: &str, value: &Value) -> Done {
        let Some(kind) = schema3d::field(KIND, field, |field| field.kind) else { return Done::Looked };
        self.edit(now, field, field, Some(&schema3d::written(value, kind)))
    }
}

/// The files with changes.
impl Bench {
    fn changes<'a>(&'a self, now: &'a Texts) -> impl Iterator<Item = &'a AssetPath> {
        now.iter().filter(|(path, text)| self.saved.get(*path) != Some(*text)).map(|(path, _)| path)
    }

    pub fn unsaved(&self, now: &Texts) -> Vec<PathBuf> {
        self.changes(now).map(|path| self.root.join(path.as_str())).collect()
    }

    /// The material that has this file.
    pub fn material_in(&self, now: &Texts, file: &Path) -> Option<AssetPath> {
        now.keys().find(|path| self.root.join(path.as_str()) == file).cloned()
    }

    pub fn plan(&self, now: &Texts, material: &AssetPath, confirmed: bool) -> TextWrite {
        TextWrite {
            path: PathBuf::from(material.as_str()),
            text: now[material].to_string(),
            original: self.saved.get(material).map(|text| text.as_bytes().to_vec()),
            confirmed: self.conflicts.get(material).filter(|_| confirmed).cloned(),
        }
    }

    pub fn saved_bytes(&self, path: &Path) -> Option<Vec<u8>> {
        self.saved.get(&AssetPath::new(&path.to_string_lossy())).map(|text| text.as_bytes().to_vec())
    }

    pub fn save_plans(&mut self, now: &Texts, writing: impl Fn(&Path) -> bool) -> Vec<TextWrite> {
        self.asks.clear();
        now.iter().filter_map(|(path, text)| {
            (self.saved.get(path) != Some(text) || writing(Path::new(path.as_str()))).then(|| self.plan(now, path, false))
        }).collect()
    }

    pub fn finish_write(&mut self, saved: TextWritten) -> Result<Option<PathBuf>, String> {
        let TextWritten { path, text, result } = saved;
        let material = AssetPath::new(&path.to_string_lossy());
        if let ProjectSave::Changed(disk) = result? {
            self.conflicts.insert(material.clone(), disk);
            if !self.asks.contains(&material) {
                self.asks.push(material);
            }
            return Ok(None);
        }
        self.conflicts.remove(&material);
        self.asks.retain(|path| path != &material);
        self.saved.insert(material, text.into());
        self.read_saved = read(&self.saved).0;
        Ok(Some(self.root.join(path)))
    }

    #[cfg(test)]
    pub fn save(&mut self, now: &Texts) -> Result<usize, String> {
        let mut count = 0;
        for plan in self.save_plans(now, |_| false) {
            let written = plan.run(&self.root);
            count += usize::from(self.finish_write(written)?.is_some());
        }
        Ok(count)
    }

    pub fn asks(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.asks).iter().map(|path| self.root.join(path.as_str())).collect()
    }

    #[cfg(test)]
    pub fn keep_mine(&mut self, now: &Texts, material: &AssetPath) -> Result<(), String> {
        let written = self.plan(now, material, true).run(&self.root);
        self.finish_write(written).map(drop)
    }

    pub fn take_other(&mut self, now: &mut Texts, material: &AssetPath) -> Result<(), String> {
        let file = project_file(&self.root, Path::new(material.as_str()))?;
        match std::fs::read_to_string(&file) {
            Ok(text) => {
                let text: Rc<str> = text.into();
                self.saved.insert(material.clone(), text.clone());
                now.insert(material.clone(), text);
            }
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => {
                self.saved.remove(material);
                now.remove(material);
            }
            Err(why) => return Err(format!("Can't read {}: {why}", material.as_str())),
        }
        self.conflicts.remove(material);
        self.asks.retain(|path| path != material);
        self.read_saved = read(&self.saved).0;
        self.read_again(now);
        Ok(())
    }
}

/// The left panel: the family of the material, and who has it.
impl Bench {
    /// The material that all of a family build on, and after it those that do.
    fn family(&self, now: &Texts) -> Vec<AssetPath> {
        let Some(chosen) = &self.chosen else { return vec![] };
        let Some(root) = self.read.family(chosen).last().cloned() else { return vec![chosen.clone()] };
        let others = now.keys().filter(|path| **path != root && self.read.family(path).last() == Some(&root)).cloned();
        let others: Vec<_> = others.collect();
        std::iter::once(root).chain(others).collect()
    }

    pub fn build_family(&self, now: &Texts, users: &[User], uses: impl Fn(&AssetPath) -> usize, parts: &mut Parts<'_>) {
        let all = self.family(now);
        let root = all.first().map_or("", name_of);
        parts.head(FAMILY, "Variants", vec![Tool::words(format!("of {root}"))]);
        let line = |(at, path): (usize, &AssetPath)| {
            let mut says = match at {
                _ if self.read.get(path).is_none() => "can't be read".to_owned(),
                0 => "base".to_owned(),
                _ => counted(self.read.fields(path).iter().filter(|field| field.is_set).count(), "value"),
            };
            match uses(path) {
                0 => {}
                count => says.push_str(&format!(", {}", counted(count, "use"))),
            }
            if self.saved.get(path) != now.get(path) {
                says.push_str(" \u{b7} changed");
            }
            ListLine {
                picture: self.shot(path).shot.map(|shot| shot.over(f32::MAX).clone()),
                is_pictured: true,
                name: name_of(path).to_owned(),
                second: Some(says),
                ..ListLine::default()
            }
        };
        let lines: Vec<_> = all.iter().enumerate().map(line).collect();
        let chosen = all.iter().position(|path| Some(path) == self.chosen.as_ref());
        parts.list(VARIANTS, Rows::new(Rc::new(lines) as Rc<dyn LineSource>).chosen(chosen));
        match self.naming.as_ref().filter(|_| self.look().is_some()) {
            None => {
                let base = self.chosen.as_ref().map_or("", name_of);
                let tip = format!("A new material file that takes each value from {base} until it is changed");
                let unavailable = if self.look().is_none() { "The base material can't be read" } else { "" };
                parts.actions(MAKES, vec![Tool::new(NEW, "Create Variant").with_variant(Variant::Secondary).with_tip(tip).off_because(unavailable)]);
            }
            Some(naming) => {
                parts.field(NAME, Field { hint: "Name, for example leather_red", is_code: true, is_wrong: !naming.wrong.is_empty(), ..Field::new(&naming.name) });
                if !naming.wrong.is_empty() {
                    parts.words(NAME_WRONG, naming.wrong.as_str(), Tone::Danger);
                }
                let create = Tool::new(CREATE, "Create").with_variant(Variant::Primary);
                let create = create.off_because(if naming.name.is_empty() { "Enter a name first" } else { "" });
                parts.actions(MAKES, vec![create, Tool::new(CANCEL, "Cancel").with_variant(Variant::Secondary)]);
            }
        }
        parts.rule(RULE);
        let scenes = users.iter().filter(|user| user.is_scene).count();
        let used = [counted(users.len() - scenes, "garment"), counted(scenes, "scene")];
        parts.head(USED, "Used By", vec![Tool::words(used.join(" · "))]);
        let line = |user: &User| ListLine {
            sign: user.is_scene.then(|| LineSign::File(horizon_ui::look::files::kind_of(Path::new(&user.says)).0)),
            picture: user.shot.as_ref().map(|shot| shot.over(f32::MAX).clone()),
            is_pictured: true,
            name: user.name.clone(),
            second: Some(user.says.clone()),
            ..ListLine::default()
        };
        let lines: Vec<_> = users.iter().map(line).collect();
        parts.list(USERS, Rows::new(Rc::new(lines) as Rc<dyn LineSource>).empty("No scenes or garments use this material."));
    }

    /// Makes the file that somebody has typed a name for.
    fn create(&mut self, now: &mut Texts) -> Done {
        if self.look().is_none() {
            return Done::Looked;
        }
        let (Some(chosen), Some(naming)) = (self.chosen.clone(), &mut self.naming) else { return Done::Looked };
        let name = naming.name.trim().to_owned();
        let is_taken = now.keys().any(|path| name_of(path) == name);
        naming.wrong = match () {
            () if !is_name(&name) => "Use lowercase letters, digits and _, and begin with a letter.".to_owned(),
            () if is_taken => format!("A material named {name} exists already."),
            () => String::new(),
        };
        if !naming.wrong.is_empty() {
            return Done::Looked;
        }
        let path = beside(&chosen, &name);
        self.put(now, path.clone(), &variant_of(&chosen, &name));
        self.choose(path.clone());
        Done::Made(path)
    }
}

impl Bench {
    /// Somebody did something with a part of a panel.
    pub fn heard(&mut self, now: &mut Texts, part: &'static str, said: Said) -> Done {
        match (part, said) {
            (SAMPLES, Said::Chose(Some(at)) | Said::Took(at, Taken::Pressed | Taken::Twice | Taken::Entered)) => {
                if let Some(sample) = Sample::ALL.get(at).copied() {
                    self.sample = sample;
                    self.preview_rain = Some(sample == Sample::Rain);
                }
            }
            (VARIANTS, Said::Chose(Some(line)) | Said::Took(line, _)) => {
                if let Some(path) = self.family(now).get(line) {
                    self.choose(path.clone());
                }
            }
            (USERS, Said::Took(line, taken)) => return Done::Shows(line, taken),
            (SOURCE_ACTIONS, Said::Pressed(id)) if id == OPEN_SOURCE => {
                return self.chosen.as_ref().filter(|path| self.saved.contains_key(*path)).cloned().map_or(Done::Looked, Done::OpenSource);
            }
            (MAKES, Said::Pressed(id)) => match &*id {
                NEW if self.look().is_some() => self.naming = Some(Naming::default()),
                CREATE => return self.create(now),
                _ => self.naming = None,
            },
            (NAME, Said::Typed(name)) => self.naming = Some(Naming { name, wrong: String::new() }),
            (NAME, Said::Entered) => return self.create(now),
            (PAGE, Said::Details(of)) => return self.value_wanted(now, of),
            (part, said) => return self.wear_heard(now, part, said),
        }
        Done::Looked
    }

    pub fn build_values(&self, now: &Texts, parts: &mut Parts<'_>) {
        match &self.chosen {
            Some(path) if self.read.get(path).is_some() => parts.details(PAGE, self.values_page(now, path)),
            Some(path) => {
                let problem = self.problem().map_or_else(|| format!("Can't read {}", path.as_str()), str::to_owned);
                parts.words(NOTHING, problem, Tone::Danger);
                if self.saved.contains_key(path) {
                    parts.actions(SOURCE_ACTIONS, vec![Tool::new(OPEN_SOURCE, "Open as Text").with_variant(Variant::Secondary)]);
                }
            }
            None => parts.words(NOTHING, "Select a material to edit its values.", Tone::Neutral),
        }
    }

    pub fn tip(&self, now: &Texts, list: &str, line: usize, user_tip: &str) -> Option<String> {
        match list {
            VARIANTS => self.family(now).get(line).map(|path| path.as_str().to_owned()),
            USERS => Some(user_tip.to_owned()),
            _ => self.wear_tip(list, line),
        }
    }

    /// The first thing that the engine says is wrong with the material in front.
    pub fn problem(&self) -> Option<&str> {
        let path = self.chosen.as_ref()?.as_str();
        self.wrong.iter().find(|why| why.strip_prefix(path).is_some_and(|rest| rest.starts_with(':'))).map(String::as_str)
    }

    pub fn preview_problem(&self) -> Option<&'static str> {
        (self.chosen.is_some() && self.look().is_none()).then_some("This material can't be shown.")
    }
}

#[cfg(test)]
mod tests;
