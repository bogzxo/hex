//! Saved outfits and the files that bring a new garment into the wardrobe.

use horizon::components3d::OutfitFile;
use horizon::render3d::nanite::mesh3d::import::{FolderFiles, ImportFiles, import};
use horizon_ui::file_browser::{FileDialogRequest, FileFilter};

use super::super::super::file_editor::{copy_relative, remove_project_file, save_confirmed_project_copy, save_project_file};
use super::super::super::incoming;
use super::*;

pub(super) const OUTFITS: &str = "outfits";
pub(super) const SAVE_OUTFIT: &str = "save outfit";
pub(super) const IMPORT: &str = "import garment";
pub(super) const IMPORT_SLOT: &str = "import slot";
pub(super) const MAKE: &str = "make garment";
const CANCEL: &str = "cancel import";

pub(in super::super) enum WardrobeDialog {
    Save(OutfitFile),
    Import,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_external_garment_brings_the_files_its_model_used() {
        let project = tempfile::tempdir().unwrap();
        let origin = tempfile::tempdir().unwrap();
        let source = origin.path().join("coat.obj");
        let mesh = b"mtllib coat.mtl\nusemtl cloth\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        let material = b"newmtl cloth\nKd 0.3 0.5 0.4\n";
        std::fs::write(&source, mesh).unwrap();
        std::fs::write(origin.path().join("coat.mtl"), material).unwrap();
        let result = import_garment(project.path(), ImportDraft { source: source.clone(), slot: GarmentSlot::Outer }).unwrap();
        let WardrobeWritten::Garment { path, added, file, .. } = result else { panic!("expected an imported garment") };
        assert_eq!(path, Path::new("clothes/coat/coat.garment.hor"));
        assert_eq!(file.model.as_str(), "clothes/coat/coat.obj");
        assert!(added.contains(&PathBuf::from("clothes/coat/coat.mtl")));
        assert_eq!(std::fs::read(project.path().join("clothes/coat/coat.obj")).unwrap(), mesh.as_slice());
        assert_eq!(std::fs::read(project.path().join("clothes/coat/coat.mtl")).unwrap(), material.as_slice());
        assert_eq!(std::fs::read(source).unwrap(), mesh.as_slice());
    }
}

pub(super) enum WardrobeWritten {
    Outfit { path: PathBuf, outfit: OutfitFile },
    Garment { path: PathBuf, added: Vec<PathBuf>, file: GarmentFile, text: String },
}

pub(super) struct ImportDraft {
    source: PathBuf,
    slot: GarmentSlot,
}

fn asset(path: &Path) -> AssetPath {
    AssetPath::new(&path.to_string_lossy().replace('\\', "/"))
}

fn create(root: &Path, relative: &Path, bytes: &[u8]) -> Result<(), String> {
    match save_project_file(root, relative, bytes, |disk| disk.is_none())? {
        ProjectSave::Written => Ok(()),
        ProjectSave::Changed(_) => Err(format!("{} is already in this project.", relative.display())),
    }
}

/// The files that the model importer actually used, kept at the versions it read.
struct ModelFiles {
    folder: FolderFiles,
    used: RefCell<BTreeMap<PathBuf, Vec<u8>>>,
}

impl ImportFiles for ModelFiles {
    fn read(&self, path: &str) -> std::io::Result<Vec<u8>> {
        if let Some(bytes) = self.used.borrow().get(Path::new(path)) {
            return Ok(bytes.clone());
        }
        let bytes = self.folder.read(path)?;
        self.used.borrow_mut().insert(path.into(), bytes.clone());
        Ok(bytes)
    }
}

fn save_outfit(root: &Path, target: &Path, outfit: OutfitFile) -> Result<WardrobeWritten, String> {
    let mut path = copy_relative(root, target)?;
    let name = path.file_name().and_then(|name| name.to_str()).ok_or("Choose a name for the outfit.")?;
    let confirmed = name.ends_with(OutfitFile::ENDING);
    if !confirmed {
        path.set_file_name(format!("{name}{}", OutfitFile::ENDING));
    }
    let text = outfit.write()?;
    if confirmed {
        save_confirmed_project_copy(root, &path, text.as_bytes())?;
    } else {
        create(root, &path, text.as_bytes())?;
    }
    Ok(WardrobeWritten::Outfit { path, outfit })
}

fn import_garment(root: &Path, draft: ImportDraft) -> Result<WardrobeWritten, String> {
    let root = root.canonicalize().map_err(|why| format!("Can't open the project: {why}"))?;
    let source = draft.source.canonicalize().map_err(|why| format!("Can't open {}: {why}", draft.source.display()))?;
    let name = source.file_name().and_then(|file| file.to_str()).ok_or("The selected model must have a file name.")?;
    let stem = source.file_stem().and_then(|file| file.to_str()).ok_or("The selected model must have a file name.")?;
    if !incoming::is_model(&source) {
        return Err("Choose a GLB, glTF or OBJ model.".into());
    }
    let in_project = source.strip_prefix(&root).ok();
    let folder = source.parent().ok_or("The model has no folder.")?;
    let files = FolderFiles::new(folder).map_err(|why| format!("Can't open the model's folder: {why}"))?;
    let bytes = files.read(name).map_err(|why| format!("Can't read {name}: {why}"))?;
    let mut dependencies = BTreeMap::new();
    let model = if let Some(relative) = in_project {
        let relative = asset(relative);
        let linked = FolderFiles::in_project(&root, relative.as_str()).map_err(|why| format!("Can't open {name}: {why}"))?;
        import(relative.as_str(), &bytes, &linked)
    } else {
        let captured = ModelFiles { folder: files, used: RefCell::default() };
        let model = import(name, &bytes, &captured);
        dependencies = captured.used.into_inner();
        model
    }.map_err(|why| format!("Can't import {name}: {why}"))?;
    if !model.meshes.iter().any(|part| !part.mesh.indices.is_empty()) {
        return Err(format!("{name} has no surface to wear."));
    }
    drop(model);
    let external = in_project.is_none();
    let wardrobe = Path::new("clothes");
    let parent = in_project.and_then(Path::parent).unwrap_or(wardrobe);
    let ending = source.extension().unwrap_or_default();
    let (model, path, destination) = (1..).find_map(|at| {
        let label = if at == 1 { stem.to_owned() } else { format!("{stem}-{at}") };
        let nested = external && !dependencies.is_empty();
        let destination = if nested { parent.join(&label) } else { parent.to_owned() };
        let garment = destination.join(format!("{label}{GARMENTS}"));
        let model = in_project.map(Path::to_owned).unwrap_or_else(|| {
            if nested { destination.join(name) } else { destination.join(&label).with_added_extension(ending) }
        });
        if nested && root.join(&destination).exists() {
            return None;
        }
        (!root.join(&garment).exists() && (!external || !root.join(&model).exists())).then_some((model, garment, destination))
    }).ok_or("Choose another name for this garment.")?;
    let file = GarmentFile::read(&format!("let garment = {{ slot: \"{}\", model: {} }};",
        draft.slot.name(), horizon::hidl::write_value(&horizon::hidl::Value::String(asset(&model).as_str().to_owned())),
    ))?;
    let text = file.write()?;
    let copies = dependencies.into_iter().map(|(file, bytes)| (destination.join(file), bytes))
        .chain(external.then_some((model, bytes)));
    let mut written = vec![];
    let result = (|| {
        for (file, bytes) in copies {
            create(&root, &file, &bytes)?;
            written.push((file, bytes));
        }
        create(&root, &path, text.as_bytes())
    })();
    if let Err(mut why) = result {
        for (file, bytes) in written.into_iter().rev() {
            match remove_project_file(&root, &file, |disk| disk == Some(bytes.as_slice())) {
                Ok(ProjectSave::Written) => {}
                Ok(ProjectSave::Changed(_)) => why.push_str(&format!(" {} has since changed.", file.display())),
                Err(cleanup) => why.push_str(&format!(" {cleanup}")),
            }
        }
        return Err(why);
    }
    Ok(WardrobeWritten::Garment { path, added: written.into_iter().map(|(file, _)| file).collect(), file, text })
}

impl Outfit {
    pub(super) fn build_outfits(&self, parts: &mut Parts<'_>) {
        parts.head("outfits heading", "Outfits", vec![Tool::words(counted(self.outfits.len(), "preset"))]);
        let lines: Vec<_> = self.outfits.iter().map(|(path, outfit)| ListLine {
            name: short(path.as_str(), OutfitFile::ENDING).to_owned(),
            sign: Some(LineSign::File(kind_of(path.file().as_ref()).0)),
            second: Some(outfit.as_ref().map_or_else(|_| "Can't read".to_owned(), |outfit| counted(outfit.garments.len(), "garment"))),
            ..ListLine::default()
        }).collect();
        let chosen = self.outfits.values().position(|outfit| outfit.as_ref().is_ok_and(|outfit| outfit.garments == self.now.worn));
        parts.list(OUTFITS, Rows::new(Rc::new(lines) as Rc<dyn LineSource>).chosen(chosen).empty("No saved outfits."));
        let why = if self.wardrobe_task.is_pending() { "Wait for the file to be written" } else { "" };
        parts.actions(SAVE_OUTFIT, vec![Tool::new(SAVE_OUTFIT, "Save as Outfit…").with_variant(Variant::Secondary).off_because(why)]);
    }

    pub(super) fn build_import(&self, parts: &mut Parts<'_>) {
        let why = if self.wardrobe_task.is_pending() { "Wait for the file to be written" } else { "" };
        parts.actions(IMPORT, vec![Tool::new(IMPORT, "Import Garment…").with_variant(Variant::Secondary).off_because(why)]);
        let Some(import) = &self.import else { return };
        let name = import.source.file_name().unwrap_or_default().to_string_lossy();
        parts.head("import slot heading", "Garment slot", vec![Tool::words(name)]);
        parts.tools(IMPORT_SLOT, GarmentSlot::ALL.into_iter().map(|slot| {
            Tool::new(slot.name(), capital(slot.name())).chosen(import.slot == slot)
        }).collect());
        parts.actions(MAKE, vec![
            Tool::new(MAKE, "Import").with_variant(Variant::Primary).off_because(why),
            Tool::new(CANCEL, "Cancel").off_because(why),
        ]);
    }

    pub(super) fn outfit_tip(&self, at: usize) -> Option<String> {
        let (path, outfit) = self.outfits.iter().nth(at)?;
        Some(match outfit {
            Ok(_) => format!("{}\nClick to wear this outfit", path.as_str()),
            Err(why) => format!("{}\n{why}", path.as_str()),
        })
    }

    fn put_on_outfit(&mut self, at: usize) {
        let Some((path, outfit)) = self.outfits.iter().nth(at) else { return };
        let mut slots = Vec::new();
        let wears = outfit.clone().and_then(|outfit| {
            for own in &outfit.garments {
                let file = self.now.files.get(&own.garment).ok_or_else(|| format!("Missing garment {}", own.garment.as_str()))?;
                if slots.iter().any(|&slot| file.slot.replaces(slot)) {
                    return Err(format!("Two garments use the {} slot", file.slot.name()));
                }
                slots.push(file.slot);
            }
            Ok(outfit.garments)
        });
        let name = short(path.as_str(), OutfitFile::ENDING).to_owned();
        match wears {
            Ok(worn) => {
                if self.now.worn != worn {
                    self.step(None);
                    self.now.worn = worn;
                }
                self.hidden.clear();
                self.revision += 1;
                self.said = Some((format!("Wearing {name}"), false));
            }
            Err(why) => self.said = Some((format!("Can't wear {name}: {why}"), true)),
        }
    }

    pub(super) fn wardrobe_heard(&mut self, part: &str, said: &Said) -> bool {
        match (part, said) {
            (OUTFITS, Said::Took(at, Taken::Pressed | Taken::Twice | Taken::Entered)) => self.put_on_outfit(*at),
            (OUTFITS, _) => {}
            (SAVE_OUTFIT, Said::Pressed(_)) if !self.wardrobe_task.is_pending() => {
                self.wardrobe_dialog = Some(WardrobeDialog::Save(OutfitFile { garments: self.now.worn.clone() }));
            }
            (IMPORT, Said::Pressed(_)) if !self.wardrobe_task.is_pending() => self.wardrobe_dialog = Some(WardrobeDialog::Import),
            (IMPORT_SLOT, Said::Pressed(slot)) => {
                if let Some((draft, slot)) = self.import.as_mut().zip(GarmentSlot::of_name(slot)) {
                    draft.slot = slot;
                    self.revision += 1;
                }
            }
            (MAKE, Said::Pressed(id)) if !self.wardrobe_task.is_pending() => {
                if id == CANCEL {
                    self.import = None;
                } else if let Some(draft) = &self.import {
                    let state = (self.root.clone(), ImportDraft { source: draft.source.clone(), slot: draft.slot });
                    if let Err((_, why)) = self.wardrobe_task.start_with(state, |(root, draft)| import_garment(&root, draft)) {
                        self.said = Some((why, true));
                    }
                }
                self.revision += 1;
            }
            _ => return false,
        }
        true
    }

    pub(super) fn wardrobe_request(&mut self) -> Option<(FileDialogRequest, WardrobeDialog)> {
        let dialog = self.wardrobe_dialog.take()?;
        let folder = self.root.to_string_lossy().into_owned();
        let request = match &dialog {
            WardrobeDialog::Save(_) => FileDialogRequest::save("Save as Outfit", folder, "Outfit.outfit.hor"),
            WardrobeDialog::Import => FileDialogRequest::open("Import Garment", folder)
                .with_filters(vec![FileFilter::new("Garment models", "*.glb;*.gltf;*.obj"), FileFilter::all()]),
        };
        Some((request, dialog))
    }

    pub(super) fn take_wardrobe_file(&mut self, dialog: WardrobeDialog, path: &Path) {
        match dialog {
            WardrobeDialog::Save(outfit) => {
                let state = (self.root.clone(), path.to_owned(), outfit);
                if let Err((_, why)) = self.wardrobe_task.start_with(state, |(root, path, outfit)| save_outfit(&root, &path, outfit)) {
                    self.said = Some((why, true));
                }
            }
            WardrobeDialog::Import => self.import = Some(ImportDraft { source: path.to_owned(), slot: self.slot.unwrap_or(GarmentSlot::Top) }),
        }
        self.revision += 1;
    }

    pub(super) fn finish_wardrobe(&mut self, until: Option<Instant>) -> Vec<Result<PathBuf, String>> {
        let Some(result) = self.wardrobe_task.finish(until) else { return vec![] };
        self.changed();
        match result.and_then(|result| result) {
            Ok(WardrobeWritten::Outfit { path, outfit }) => {
                let name = asset(&path);
                self.said = Some((format!("Saved outfit {}", short(name.as_str(), OutfitFile::ENDING)), false));
                self.outfits.insert(name, Ok(outfit));
                vec![Ok(self.root.join(path))]
            }
            Ok(WardrobeWritten::Garment { path, added, file, text }) => {
                let name = asset(&path);
                let file = Rc::new(file);
                self.import = None;
                self.slot = None;
                self.search.clear();
                self.now.files.insert(name.clone(), file.clone());
                self.saved.insert(name.clone(), file);
                self.saved_texts.insert(name.clone(), text.into());
                self.said = Some((format!("Imported {}", spoken(&name)), false));
                self.chosen = Some(name);
                added.into_iter().chain([path]).map(|path| Ok(self.root.join(path))).collect()
            }
            Err(why) => {
                self.said = Some((why.clone(), true));
                vec![Err(why)]
            }
        }
    }
}
