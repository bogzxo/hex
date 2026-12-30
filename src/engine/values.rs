//! The values at the right of the workspace: what a press on one does, how it is written, and what it can be.

use horizon::assets2d::Loading;

use super::*;

impl EngineWorkspaceView {
    /// Does what a place among the values is for. Gives back what is none.
    pub(super) fn press_value(&mut self, hit: Hit, point: Vec2, bounds: Rect, double: bool, ctx: &mut EventCtx) -> Option<Hit> {
        match hit {
            Hit::Tag(tag, has) => self.press_tag(&tag, has),
            Hit::NewTag(tag) => self.make_tag(&tag),
            Hit::Scatter(offers, name) => self.take_offer(offers, &name),
            Hit::Replace(file) => self.replace_chosen(&file),
            Hit::TakeTag(tag) => self.press_tag(&tag, tags::Has::All),
            Hit::ManageTags => {
                (self.popup, self.edit) = (None, None);
                self.dock_mut().tab = Tab::Markers;
            }
            Hit::FindValues => self.begin_edit(Edit::Values, self.inspector.filter.clone()),
            Hit::EndFindValues => {
                self.inspector.filter.clear();
                (self.edit, self.inspector.scroll, self.environment.scroll) = (None, 0.0, 0.0);
            }
            Hit::OpenPrefab => self.prefab_command("open"),
            Hit::ApplyPrefab => self.prefab_command("apply"),
            Hit::RevertPrefab => self.prefab_command("revert"),
            Hit::EditRig(model) => {
                if let Some(root) = self.project.clone().or_else(|| self.root.clone()) {
                    self.open_rig(&root.join(horizon::assets3d::AssetPath::new(&model).file()));
                }
            }
            Hit::OpenArea(scene) => {
                if let Some(root) = self.project.clone().or_else(|| self.root.clone()) {
                    self.load(root.join(scene));
                }
            }
            Hit::Source(file, line) => {
                if let Some(root) = &self.root {
                    self.files_to_open.push((root.join(file), Some((line.saturating_sub(1) as usize, 0))));
                }
            }
            Hit::AddComponent if matches!(self.popup, Some(Popup::Components)) => (self.popup, self.edit) = (None, None),
            Hit::AddComponent => {
                self.popup = Some(Popup::Components);
                self.begin_edit(Edit::Component, String::new());
            }
            Hit::Component(kind) => {
                self.add_component(&kind);
                self.popup = None;
                self.edit = None;
            }
            Hit::FoldComponent(i) if i >= environment3d::FOLDS => self.environment.fold(i - environment3d::FOLDS),
            Hit::FoldComponent(i) => {
                let source = self
                    .selected()
                    .and_then(|id| self.document.as_ref()?.entities[id].components.get(i))
                    .and_then(|component| self.behaviours.get(component.kind.rsplit('.').next()?))
                    .cloned();
                if double && let Some((path, location)) = source {
                    self.files_to_open.push((path, Some(location)));
                } else if !self.inspector.collapsed.remove(&i) {
                    self.inspector.collapsed.insert(i);
                }
            }
            Hit::FoldGroup(key) => {
                if !self.inspector.flipped.remove(&key) {
                    self.inspector.flipped.insert(key);
                }
            }
            Hit::RemoveComponent(i) => self.remove_everywhere(i),
            Hit::Property(property) => self.edit_property(property, point, bounds, double),
            Hit::Environment(press) => {
                if let Some(text) = self.press_environment(press, point.x) {
                    ctx.copy_text(text);
                }
            }
            Hit::Choice(property, value) => {
                if let Some(id) = self.owner(&property) {
                    self.write_property(id, &property, &value);
                }
                (self.popup, self.edit) = (None, None);
            }
            Hit::Popover(part) => {
                if let Some(doc) = &self.document {
                    self.drag = Some(Drag::Popover {
                        part,
                        before: doc.source.clone(),
                    });
                    if self
                        .popover
                        .as_mut()
                        .is_some_and(|popover| popover.drag(part, point))
                    {
                        self.write_popover(false);
                    }
                }
            }
            Hit::PopoverClose | Hit::PopoverPreset(_) | Hit::PopoverText => {
                self.popover_hit(&hit, ctx);
            }
            Hit::PopoverBody => {}
            other => return Some(other),
        }
        None
    }

    /// Types a field of the inspector, or the one number of it that `axis` names.
    pub(super) fn edit_field(&mut self, id: usize, property: Property, value: &str, axis: Option<usize>) {
        self.popup = None;
        let part = axis.and_then(|axis| inspector::parts(value).nth(axis)).map(str::to_owned);
        let axis = axis.filter(|_| property.kind.axes().is_some());
        let differs = self.differs(id, &property) & axis.map_or(u8::MAX, |axis| 1 << axis) != 0;
        let text = part.filter(|_| axis.is_some()).unwrap_or_else(|| unquote(value));
        let is_empty = differs || inspector::is_open(&property, value);
        let text = property.unit.show(&text).unwrap_or(text);
        self.begin_edit(Edit::Field(id, property), if is_empty { String::new() } else { text });
        if let Some(editor) = &mut self.edit {
            editor.differs = differs;
            editor.axis = axis.map(|axis| (axis, value.to_owned()));
        }
    }

    /// Takes what was typed for one of several numbers and goes on to the next, or `back` to the one before. Behind the last
    /// one nothing is typed any more.
    pub(super) fn next_number(&mut self, back: bool) {
        let Some(editor) = &self.edit else { return };
        let (Edit::Field(id, property), Some((axis, _))) = (&editor.kind, &editor.axis) else { return };
        let (id, property) = (*id, property.clone());
        let next = if back { axis.checked_sub(1) } else { Some(axis + 1) };
        self.take_typed();
        let next = next.filter(|next| property.kind.axes().is_some_and(|count| *next < count));
        // What is no number stays in its box.
        if self.edit.is_none()
            && let Some(value) = next.and_then(|_| self.shown_value(id, &property))
        {
            self.edit_field(id, property, &value, next);
        }
    }

    /// What a field has, or would have if nothing is written.
    pub(super) fn shown_value(&self, id: usize, property: &Property) -> Option<String> {
        self.value_of(id, property, &mut Bases::default())
    }

    /// Writes a field. Returns why it can't be written.
    pub(super) fn write_property(&mut self, id: usize, property: &Property, raw: &str) -> Option<String> {
        self.write_part(id, property, raw, None)
    }

    /// The same, when only the number `part` of it was typed. The others that are chosen keep the rest of theirs.
    pub(super) fn write_part(&mut self, id: usize, property: &Property, raw: &str, part: Option<usize>) -> Option<String> {
        if &*property.key == "preset"
            && self
                .document
                .as_ref()
                .is_some_and(|doc| pipeline::is_component(doc, id, property.component))
        {
            self.set_preset(&unquote(raw));
            return None;
        }
        if hair3d::is_preset(property) {
            return self.write_hair_preset(id, property, raw);
        }
        if property.component.is_none() && &*property.key == "name" {
            let result = self.document.as_mut()?.rename(id, &unquote(raw));
            let fault = result.as_ref().err().cloned();
            self.result(result);
            return fault;
        }
        self.write_typed(id, property, raw, part)
    }

    pub(super) fn add_component(&mut self, kind: &str) {
        let Some(id) = self.selected() else { return };
        let also = self.also();
        // A model doesn't turn white by it: its own material is what one goes on from.
        let own = if kind == "Material3D" { self.material_of(id) } else { Ok(None) };
        let own = match own {
            Err(why) if also.is_empty() => return self.result(Err(why)),
            own => own.ok().flatten(),
        };
        let script = self.places_for_script(kind);
        match (&mut self.document, script) {
            (Some(document), Some(places)) => {
                let mut came: Vec<_> = places.iter().flat_map(|(_, parts)| parts).map(|(_, kind)| kind.as_str()).collect();
                came.sort_unstable();
                came.dedup();
                let said = format!("{kind} requires {}, added as well", came.join(", "));
                let result = document.add_script(kind, &places);
                if result.is_ok() {
                    self.push_console(said, false);
                }
                self.result(result);
            }
            (Some(document), _) if kind == "Terrain3D" => {
                let lies = self.view3d.get_mut().as_ref().and_then(|view| view.lies(id));
                let result = document.add_ground(id, lies);
                self.result(result);
            }
            _ if !also.is_empty() => self.add_everywhere(kind),
            _ => self.write_component(id, kind, own),
        }
        // It comes after all the others, which is often below what there is room for.
        if let Some(doc) = &self.document
            && let Some(node) = doc.entities.get(id)
            && let Some(added) = node.components.iter().rposition(|component| component.kind == kind)
        {
            self.inspector.show_component(doc, id, &also, added, self.project.as_deref());
            if doc.is_3d()
                && matches!(kind, super::path3d::PATH | super::ways::ROAD)
                && node.component(super::path3d::PATH).is_some()
            {
                self.viewport.tool = super::Tool::Rect;
            }
        }
    }

    pub(super) fn write_component(&mut self, id: usize, kind: &str, own: Option<Vec<(String, String)>>) {
        let Some(doc) = &mut self.document else {
            return;
        };
        if let Some(fields) = own {
            let fields: Vec<_> = fields.iter().map(|(name, value)| (&**name, &**value)).collect();
            let result = doc.add_component_with_fields(id, kind, &fields);
            self.result(result);
            return;
        }
        if kind == grass3d::KIND {
            return self.add_plants(id, None);
        }
        // The inspector shows what a script declares, so the document holds only what somebody changes.
        let fields = self.first_fields(kind);
        let fields: Vec<_> = fields.iter().map(|(name, value)| (&**name, &**value)).collect();
        let Some(doc) = &mut self.document else { return };
        let result = doc.add_component_with_fields(id, kind, &fields);
        self.result(result);
    }

    /// What a new component can't do without. Plants on a terrain grow all over it. Beside one they keep to its base too, and so off
    /// painted paths and the bed of a brook. Without a terrain nothing would grow by that.
    /// A map has no usual file, and a scene with a map of none is refused, so it starts with the
    /// first one of the project. Without any the console says what is missing.
    pub(super) fn first_fields(&mut self, kind: &str) -> Vec<(String, String)> {
        if kind == grass3d::GRASS {
            let own = self.field_on_land();
            if !own.is_empty() {
                return own;
            }
            let all = self.document.iter().flat_map(|document| &document.entities);
            let is_on_terrain = all.into_iter().any(|node| node.component("Terrain3D").is_some());
            return is_on_terrain.then(|| ("grows_on".to_owned(), "base".to_owned())).into_iter().collect();
        }
        if kind != "Tilemap2D" {
            return vec![];
        }
        let is_map = |path: &&PathBuf| {
            let name = path.to_string_lossy().to_ascii_lowercase();
            name.ends_with(".tmx") || name.ends_with(".tiles.hor")
        };
        let inside = |path: &PathBuf| Some(path.strip_prefix(self.root.as_ref()?).ok()?.to_string_lossy().replace('\\', "/"));
        let map = self.files().iter().filter(is_map).find_map(inside);
        let Some(map) = map else {
            self.push_console("No tilemap in this project. Add a .tmx or .tiles.hor file and select it in the Inspector.".to_owned(), false);
            return vec![];
        };
        vec![("asset".to_owned(), document::quoted(&map))]
    }

    pub(super) fn edit_property(&mut self, property: Property, point: Vec2, bounds: Rect, double: bool) {
        let Some(id) = self.owner(&property) else { return };
        self.environment_changes(&property);
        if property.kind == Kind::Tags {
            let is_open = matches!(self.popup, Some(Popup::Tags(..)));
            if is_open { (self.popup, self.edit) = (None, None) } else { self.open_tags() }
            return;
        }
        // A click picks a colour or shapes a curve; a second one types it.
        if matches!(property.kind, Kind::Color | Kind::Curve) && !double {
            self.open_popover(property, bounds);
            return;
        }
        let arc = self.predicted_arc();
        let Some(value) = self.shown_value(id, &property) else { return };
        // There is nothing to drag yet.
        let double = double || inspector::is_open(&property, &value);
        let Some(doc) = &self.document else { return };
        // The slider of a bounded field follows the pointer itself.
        if property.kind == Kind::Bounded && property.range.is_some() && !double {
            let area = self
                .hits
                .borrow()
                .iter()
                .rfind(|region| matches!(&region.hit, Hit::Property(p) if *p == property))
                .map(|region| region.area);
            if let Some(bar) = area.map(inspector::slider)
                && (bar.x - 6.0..=bar.right() + 6.0).contains(&point.x)
            {
                self.drag = Some(Drag::Range {
                    id,
                    property,
                    bar,
                    before: doc.source.clone(),
                });
                self.play.arc_before = arc;
                self.slide(point.x);
                return;
            }
        }
        let options = match property.kind {
            Kind::Choice if let Some(words) = &property.words => {
                words.iter().map(|word| (word.clone(), word.clone())).collect()
            }
            Kind::Toggle => {
                let on = value == "true" && self.differs(id, &property) == 0;
                self.write_property(id, &property, if on { "false" } else { "true" });
                return;
            }
            Kind::Choice if let Some(words) = self.words_of(id, &property) => words
                .iter()
                .map(|word| ((*word).to_owned(), (*word).to_owned()))
                .collect(),
            Kind::Choice if property.component.is_none() && &*property.key == inspector::LOADING => {
                Loading::NAMES.iter().map(|(name, _)| ((*name).to_owned(), (*name).to_owned())).collect()
            }
            Kind::Choice if &*property.key == "origin" => {
                document::ORIGINS.iter().map(|(name, _)| ((*name).to_owned(), (*name).to_owned())).collect()
            }
            Kind::Choice if matches!(property.key.rsplit('.').next(), Some("layer" | "sorting_layer")) => {
                let manifest = self.project.as_ref().map(|root| std::fs::read_to_string(root.join("project.hor")));
                let layers = horizon::assets2d::project_layers(&manifest.and_then(Result::ok).unwrap_or_default());
                layers.into_iter().map(|name| (name.clone(), name)).collect()
            }
            Kind::Choice if pipeline::choices(&property.key).is_some() => {
                pipeline::choices(&property.key).unwrap_or_default()
            }
            Kind::Choice => self
                .document
                .as_ref()
                .into_iter()
                .flat_map(|doc| {
                    doc.entities.iter().filter_map(|entity| {
                        document::field_value(&entity.fields, &doc.source, &[&*property.key])
                    })
                })
                .map(|raw| (unquote(raw), raw.to_owned()))
                .collect(),
            Kind::Reference if double => {
                let path = PathBuf::from(unquote(&value));
                if !path.as_os_str().is_empty() {
                    let full = if path.is_absolute() {
                        path
                    } else {
                        self.project
                            .as_ref()
                            .map_or(path.clone(), |root| root.join(&path))
                    };
                    if Category::path(&full) == Some(Category::Materials) {
                        self.open_material(&full);
                    } else {
                        self.files_to_open.push((full, None));
                    }
                }
                (self.popup, self.edit) = (None, None);
                return;
            }
            Kind::Text if property.component.is_some() && &*property.key == inspector::PAINTED => {
                // One click too many would otherwise put its text into a box to write in.
                if value.trim_matches('"').is_empty() {
                    return;
                }
                let options = vec![("Clear Painted Data".to_owned(), quoted(""))];
                self.popup = Some(Popup::Options(property, options));
                return;
            }
            Kind::Text if !self.names_for(id, &property).is_empty() => {
                let is_entity = matches!(&*property.key, "follow" | "to");
                let shown = |name: &String| {
                    let same = |doc: &Document| doc.entities.iter().filter(|node| node.name == *name).count();
                    match self.document.as_ref().filter(|_| is_entity).map_or(1, same) {
                        0 | 1 => name.clone(),
                        // The game takes the first it finds, which may be another one than is meant.
                        same => format!("{name} ({same} with this name)"),
                    }
                };
                let names = self.names_for(id, &property);
                // The game takes a name that isn't there without a word, so it is said here.
                let now = Some(unquote(&value)).filter(|now| !now.is_empty() && !names.contains(now));
                let place = if is_entity { "in this scene" } else { "in the file" };
                let missing = now.map(|now| (format!("{now} (not {place})"), quoted(&now)));
                let none = if self.is_field_of(id, &property, "Animator2D") { "Current sprite clip" } else { "None" };
                let names = names.into_iter().map(|name| (shown(&name), quoted(&name)));
                std::iter::once((none.to_owned(), quoted(""))).chain(missing).chain(names).collect()
            }
            Kind::Reference => {
                let wanted = self.files_for(id, &property, &value).map(|(wanted, _)| wanted);
                let dock = self.dock();
                let is_wanted = |path: &&PathBuf| Category::path(path) == wanted && !dock.is_animation(path);
                let files = dock.files.iter().filter(|path| wanted.is_none() || is_wanted(path));
                // Only a surface map can be left empty again from the menu.
                let none = inspector::is_map(&property.key).then(String::new);
                let files = none.into_iter().chain(files.map(|path| self.reference(path)));
                let shown = |path: String| (if path.is_empty() { "None".into() } else { path.clone() }, quoted(&path));
                files.map(shown).collect()
            }
            Kind::Number | Kind::Pair | Kind::Triple | Kind::Rect | Kind::Bounded if !double => {
                let axis = self.axis_at(&property, point, bounds).unwrap_or(0);
                self.drag = Some(Drag::Scrub {
                    id,
                    axis,
                    point,
                    raw: value,
                    others: self.others_have(id, &property),
                    property,
                    before: doc.source.clone(),
                });
                self.play.arc_before = arc;
                return;
            }
            _ => Vec::new(),
        };
        if !options.is_empty() && !double {
            let files = property.kind == Kind::Reference;
            self.popup = Some(Popup::Options(property, options));
            if files {
                self.begin_edit(Edit::File, String::new());
            }
        } else {
            let axis = self.axis_at(&property, point, bounds);
            self.edit_field(id, property, &value, axis);
        }
    }

    /// Which number of a field is at `point`. `None` for one with a single value.
    pub(super) fn axis_at(&self, property: &Property, point: Vec2, bounds: Rect) -> Option<usize> {
        let count = property.kind.axes()?;
        let area = self.property_area(property, bounds);
        Some((((point.x - area.x) / area.width * count as f32).floor() as usize).min(count - 1))
    }

    /// The files a field takes, and what one of them is called. `None` for one that may name any.
    pub(super) fn files_for(&self, id: usize, property: &Property, value: &str) -> Option<(Category, &'static str)> {
        if inspector::is_picture(&property.key, value) {
            return Some((Category::Sprites, "an image"));
        }
        if self.is_field_of(id, property, "Mesh3D")
            || &*property.key == "asset" && self.is_field_of(id, property, grass3d::KIND)
        {
            return Some((Category::Models, "a model"));
        }
        if &*property.key == "preset" && self.is_field_of(id, property, environment3d::VOLUME) {
            return Some((Category::Environments, "an environment preset"));
        }
        if matches!(&*property.key, "material" | "layer.material") && self.is_field_of(id, property, "Material3D") {
            return Some((Category::Materials, "a material"));
        }
        if &*property.key == "garment" && self.is_field_of(id, property, "Garment3D") {
            return Some((Category::Garments, "a garment"));
        }
        if &*property.key == "scene" && self.is_field_of(id, property, cells::AREA) {
            return Some((Category::Scenes, "a scene"));
        }
        match property.key.rsplit('.').next()? {
            "clip" | "audio" | "sound" => Some((Category::Audio, "an audio file")),
            "prefab" => Some((Category::Prefabs, "a prefab")),
            _ => None,
        }
    }

    /// Whether it is a field of such a component.
    pub(super) fn is_field_of(&self, id: usize, property: &Property, kind: &str) -> bool {
        let component = |doc: &Document| Some(doc.entities.get(id)?.components.get(property.component?)?.kind == kind);
        self.document.as_ref().and_then(component) == Some(true)
    }

    /// The names a text field can have: clips and bones of a model, clips of a sprite sheet, or other entities. Empty
    /// for any other field.
    pub(super) fn names_for(&self, id: usize, property: &Property) -> Vec<String> {
        match &*property.key {
            "clip" if self.is_field_of(id, property, "Animator2D") => self.clips_of_sheet(id),
            "follow" if self.is_field_of(id, property, "Camera2D") => self.other_entities(id),
            "to" if self.is_field_of(id, property, "Joint3D") => self.other_entities(id),
            _ => self.names_of_model(id, property),
        }
    }

    /// The clips of the sheet that the sprite beside an animator shows.
    pub(super) fn clips_of_sheet(&self, id: usize) -> Vec<String> {
        let sheet = || {
            let doc = self.document.as_ref()?;
            let sprite = doc.entities[id].component("Sprite2D")?;
            let file = unquote(document::field_value(&sprite.fields, &doc.source, &["asset"])?);
            horizon::atlas::SpriteSheetDefinition::open(self.project.as_ref()?.join(file)).ok()
        };
        let Some(sheet) = sheet() else { return vec![] };
        let mut names: Vec<String> = sheet.animations.keys().cloned().collect();
        // Every picture of a sheet is a clip too. Those that move come first.
        names.sort_by_key(|name| !sheet.get(name).is_some_and(|sprite| sprite.is_animated()));
        names
    }

    /// The names of all entities but this one, each once, as the tree has them.
    pub(super) fn other_entities(&self, id: usize) -> Vec<String> {
        let mut seen = HashSet::new();
        let entities = self.document.iter().flat_map(|doc| doc.entities.iter().enumerate());
        let others = entities.filter(|(at, node)| *at != id && !node.name.is_empty() && seen.insert(node.name.clone()));
        others.map(|(_, node)| node.name.clone()).collect()
    }

    /// The clips or bones a field can name, from the model it is about. Empty for any other field, and until the model
    /// is ready.
    pub(super) fn names_of_model(&self, id: usize, property: &Property) -> Vec<String> {
        let names = || {
            let doc = self.document.as_ref()?;
            let (clips, owner) = match &*property.key {
                "clip" | "blend" if self.is_field_of(id, property, "Animator3D") => (true, id),
                "left" | "right" if self.is_field_of(id, property, "FootPlacement3D") => (false, id),
                // What hangs on a bone is a child of the one that has the bones.
                "bone" if self.is_field_of(id, property, "BoneAttachment3D") => (false, doc.entities[id].parent?),
                _ => return None,
            };
            let mesh = doc.entities[owner].component("Mesh3D")?;
            let rig = self.rig_of(&unquote(document::field_value(&mesh.fields, &doc.source, &["asset"])?))?;
            let mut names: Vec<String> = match clips {
                true => rig.clips.iter().map(|clip| clip.name.clone()).collect(),
                false => rig.joints.iter().map(|joint| joint.name.clone()).collect(),
            };
            let mut seen = HashSet::new();
            names.retain(|name| !name.is_empty() && seen.insert(name.clone()));
            Some(names)
        };
        names().unwrap_or_default()
    }

    /// The words a field of a 3D component takes.
    pub(super) fn words_of(&self, id: usize, property: &Property) -> Option<&'static [&'static str]> {
        let doc = self.document.as_ref()?;
        let component = doc.entities[id].components.get(property.component?)?;
        schema3d::choices(&component.kind, &property.key)
            .or_else(|| inspector::choices(&component.kind, &property.key))
    }

    /// The components that an entity of the open document can have.
    pub(super) fn component_kinds(&self) -> Vec<String> {
        if self.is_3d() {
            // A prefab can't have the contents of a scene in it.
            let is_prefab = self.document.as_ref().is_some_and(|document| document.format.prefab());
            schema3d::components().iter().filter(|kind| !is_prefab || *kind != cells::AREA).cloned().collect()
        } else {
            COMPONENTS.iter().map(|kind| (*kind).to_owned()).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::script_saved_tests::Shown;
    use super::*;

    #[test]
    fn double_clicking_the_material_reference_opens_its_editor() {
        let root = tempfile::tempdir().unwrap();
        let relative = "brick.material.hor";
        let path = root.path().join(relative);
        std::fs::write(&path, "material Brick {}").unwrap();
        let scene = format!("scene 3d\nentity Sample {{ Material3D look {{ material: \"{relative}\" }}, }}\n");
        let mut shown = Shown::new(&scene);
        let view = shown.view_mut();
        view.root = Some(root.path().to_owned());
        view.project = Some(root.path().to_owned());
        let property = Property { kind: Kind::Reference, ..Property::new(Some(0), "material", relative) };
        view.edit_property(property, Vec2::ZERO, Shown::BOUNDS, true);
        assert_eq!(view.editors.front_path(), Some(path));
        assert!(view.files_to_open.is_empty());
    }
}
