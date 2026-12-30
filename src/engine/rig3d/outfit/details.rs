//! The right panel of the page Outfit: what the file of the selected garment says, and how it is worn.

use horizon::assets3d::AssetPath;
use horizon::components3d::{GarmentFile, GarmentSlot, Support3D};
use horizon_core::Color;
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, DetailsEvent, Holds, Page, PagePicture, PageRow};
use horizon_ui::look::Icon;
use horizon_ui::look::parts::Variant;
use horizon_ui::units::Unit;

use super::super::wearer::as_written;
use super::{MATERIALS, Outfit, capital, short, spoken};
use crate::words::counted;

const WEAR: &str = "wear";
pub(super) const SLOT: &str = "slot";
pub(super) const LAYER: &str = "layer";
const FABRIC: &str = "fabric";
const BONE: &str = "bone";
const TINT: &str = "tint";
const DENIER: &str = "denier";
/// How worn it is.
const WEARS: &str = "wear amount";
const EDIT: &str = "edit material";
pub(super) const COVERS: &str = "covers";
const COVERED_GARMENTS: &str = "covered garments";
/// Before the name of a part of the body.
const SUPPORT: &str = "support ";
/// Before the id of a row, for the button that takes back its change.
const RESET: &str = "reset ";
/// The groups. The rare ones are closed until somebody opens them.
const GROUPS: [(&str, &str, bool); 4] =
    [("group garment", "Garment", true), ("group fabric", "Fabric", true), ("group support", "Support", false), ("group model", "Model", false)];
const PICTURE: f32 = 172.0;

fn percent(share: f32) -> Holds {
    Holds::Number { value: f64::from(share), range: [0.0, 1.0], step: 0.05, unit: Unit::PERCENT, has_slider: true, is_whole: false }
}

/// A row with the mark of a change, and the button that takes it back.
fn row(row: PageRow, is_changed: bool, usual: &str) -> Block {
    let id = format!("{RESET}{}", row.id);
    let row = row.changed(is_changed);
    let reset = || Tool::new(id, "").with_icon(Some(Icon::RESET)).with_tip(format!("Reset to {usual}"));
    Block::Row(if is_changed { row.with_tool(reset()) } else { row })
}

/// What a group with shares says while it is closed.
fn held(support: &mut Support3D) -> String {
    let all = Support3D::NAMES.into_iter().zip(support.shares()).filter(|(_, share)| **share > 0.0);
    let all: Vec<_> = all.map(|(name, share)| format!("{name} {:.0} %", *share * 100.0)).collect();
    match all.len() {
        0 => "none".into(),
        1 | 2 => all.join(", "),
        count => format!("{count} parts"),
    }
}

impl Outfit {
    fn is_open(&self, group: &str) -> bool {
        let usual = GROUPS.iter().find(|(id, ..)| *id == group).is_none_or(|(.., is_open)| *is_open);
        usual != self.turned.contains(group)
    }

    pub(super) fn page(&self, garment: &AssetPath, file: &GarmentFile) -> Page {
        let worn = self.now.worn.iter().find(|own| own.garment == *garment);
        let known = self.saved.get(garment).map_or(file, |known| &**known);
        let covers = file.covered().join(", ");

        let picture = PagePicture {
            image: self.shot(garment, file).shot.map(|shot| shot.over(f32::MAX).clone()),
            high: PICTURE,
            name: capital(file.slot.name()),
            says: if covers.is_empty() { "Covers no part of the body".into() } else { format!("Covers {covers}") },
        };
        let wear = match worn {
            Some(_) => Tool::new(WEAR, "Take Off").with_variant(Variant::Secondary),
            None => Tool::new(WEAR, "Wear").with_variant(Variant::Primary),
        };
        let mut blocks = vec![Block::Picture(picture), Block::Tools(vec![wear])];
        for (id, title, _) in GROUPS {
            let is_open = self.is_open(id);
            let mut support = file.support;
            let note = match id {
                "group support" if !is_open => held(&mut support),
                "group fabric" if !is_open => short(file.fabric.as_str(), MATERIALS).to_owned(),
                _ => String::new(),
            };
            blocks.push(Block::Fold { id: id.into(), title: title.into(), note, is_open });
            if !is_open {
                continue;
            }
            match id {
                "group garment" => self.garment_rows(file, known, &covers, &mut blocks),
                "group fabric" => self.fabric_rows(garment, file, known, &mut blocks),
                "group support" => {
                    let mut before = known.support;
                    for ((name, share), before) in Support3D::NAMES.into_iter().zip(support.shares()).zip(before.shares()) {
                        let of = PageRow::new(format!("{SUPPORT}{name}"), capital(name), percent(*share)).tipped("How firmly the garment holds this part. It moves less.");
                        blocks.push(row(of, *share != *before, &format!("{:.0} %", *before * 100.0)));
                    }
                }
                _ => {
                    blocks.push(Block::Row(PageRow::value("Model", file.model.as_str())));
                    let bone = Holds::Text { text: file.bone.clone(), hint: "none".to_owned(), is_code: false, is_wrong: false };
                    let tip = "The bone that a model without bones follows, for example head";
                    let usual = if known.bone.is_empty() { "none" } else { &known.bone };
                    blocks.push(row(PageRow::new(BONE, "Bone", bone).tipped(tip), known.bone != file.bone, usual));
                }
            }
        }
        Page { blocks, is_small: true, ..Page::new(garment.as_str(), spoken(garment), garment.as_str()) }
    }

    fn garment_rows(&self, file: &GarmentFile, known: &GarmentFile, covers: &str, blocks: &mut Vec<Block>) {
        let names = GarmentSlot::NAMES.map(str::to_owned).to_vec();
        let slot = Holds::Choice { names, chosen: GarmentSlot::ALL.iter().position(|slot| *slot == file.slot).unwrap_or(0) };
        let tip = "A new garment replaces another in the same slot and layer. Full replaces top and legs.";
        blocks.push(row(PageRow::new(SLOT, "Slot", slot).tipped(tip), known.slot != file.slot, known.slot.name()));
        let default = file.slot.default_layer();
        let names = std::iter::once("Default".to_owned()).chain((0..=GarmentFile::MAX_LAYER).map(|value| value.to_string())).collect();
        let layer = Holds::Choice { names, chosen: file.layer.map_or(0, |value| usize::from(value) + 1) };
        let usual = known.layer.map_or_else(|| "slot default".to_owned(), |value| value.to_string());
        let of = PageRow::new(LAYER, "Layer", layer).helped(format!("Slot default {default}"))
            .tipped("Higher layers are worn further out.");
        blocks.push(row(of, known.layer != file.layer, &usual));

        let says = if file.covers.is_none() { "unmeasured" } else if covers.is_empty() { "nothing" } else { covers };
        let of = PageRow { id: COVERS.into(), ..PageRow::value("Covers skin", says) };
        let usual = match known.covers {
            None => "unmeasured".to_owned(),
            Some(zones) if zones.is_empty() => "nothing".to_owned(),
            Some(_) => known.covered().join(", "),
        };
        blocks.push(row(of.tipped("Parts of the body that aren't drawn while the garment is worn"), known.covers != file.covers, &usual));
        if !file.covers_garments.is_empty() || file.covers_garments != known.covers_garments {
            let label = |file: &GarmentFile| counted(file.covers_garments.len(), "measured garment");
            let note = file.covers_garments.iter().map(|(model, zones)| {
                let bands = zones.bands().map(|band| band.name()).collect::<Vec<_>>();
                let coverage = if bands.is_empty() { "nothing".into() } else { bands.join(", ") };
                format!("{}: {coverage}", model.as_str())
            }).collect::<Vec<_>>().join("\n");
            let layers = PageRow { id: COVERED_GARMENTS.into(), ..PageRow::value("Covers garments", &label(file)) }.tipped(note);
            blocks.push(row(layers, file.covers_garments != known.covers_garments, &label(known)));
        }
        let finds = if self.finds.is_some() { "Measuring outfit coverage" } else { "" };
        let detect = Tool::new(COVERS, "Detect Covers").with_variant(Variant::Secondary).off_because(finds);
        blocks.push(Block::Tools(vec![detect.with_tip("Measures which skin and clothing zones each garment hides")]));
    }

    fn fabric_rows(&self, garment: &AssetPath, file: &GarmentFile, known: &GarmentFile, blocks: &mut Vec<Block>) {
        const NONE: &str = "From the model";
        let mut names = vec![NONE.to_owned()];
        names.extend(self.now.materials.keys().map(|path| short(path.as_str(), MATERIALS).to_owned()));
        let chosen = self.now.materials.keys().position(|path| *path == file.fabric).map_or(0, |at| at + 1);
        let before = Some(short(known.fabric.as_str(), MATERIALS)).filter(|name| !name.is_empty()).unwrap_or(NONE);
        blocks.push(row(PageRow::new(FABRIC, "Material", Holds::Choice { names, chosen }), known.fabric != file.fabric, before));
        let why = if chosen == 0 { "Choose a material first" } else { "" };
        let edit = Tool::new(EDIT, "Edit Material").with_variant(Variant::Secondary).off_because(why);
        blocks.push(Block::Tools(vec![edit.with_tip("Color, maps, weave and wear of the material")]));
        let Some(worn) = self.now.worn.iter().find(|own| own.garment == *garment) else { return };
        let tint = Holds::Color { color: worn.tint, usual: String::new(), has_opacity: false, offers: vec![], title: "Tint".to_owned() };
        blocks.push(row(PageRow::new(TINT, "Tint", tint).tipped("Multiplies the color of the fabric. Belongs to the entity, not to the garment file."), worn.tint != Color::WHITE, "white"));
        if self.fabric(file).is_some_and(|fabric| !fabric.wear.effects.is_empty()) {
            let tip = "How much of the wear of the material shows. Belongs to the entity, not to the garment file.";
            blocks.push(row(PageRow::new(WEARS, "Wear", percent(worn.wear)).tipped(tip), worn.wear != 1.0, "100 %"));
        }
        let is_sheer = self.fabric(file).is_some_and(|fabric| fabric.sheer.denier > 0.0 || fabric.sheer.coverage < 1.0);
        if is_sheer || worn.denier > 0.0 {
            let denier = Holds::Number { value: f64::from(worn.denier), range: [0.0, 100.0], step: 5.0, unit: Unit::NONE, has_slider: true, is_whole: true };
            let tip = "Density of a sheer fabric. 0 uses the value of the material. Belongs to the entity, not to the garment file.";
            blocks.push(row(PageRow::new(DENIER, "Denier", denier).tipped(tip), worn.denier > 0.0, "the material"));
        }
    }

    /// Takes the change of a row back.
    fn reset(&mut self, garment: &AssetPath, id: &str) {
        match id {
            TINT => return self.dye(garment, id, |own| own.tint = Color::WHITE),
            DENIER => return self.dye(garment, id, |own| own.denier = 0.0),
            WEARS => return self.dye(garment, id, |own| own.wear = 1.0),
            _ => {}
        }
        let Some(known) = self.saved.get(garment).cloned() else { return };
        self.about = None;
        self.change(garment, id, |file| match id {
            SLOT => file.slot = known.slot,
            LAYER => file.layer = known.layer,
            FABRIC => file.fabric = known.fabric.clone(),
            BONE => file.bone = known.bone.clone(),
            COVERS => file.covers = known.covers,
            COVERED_GARMENTS => file.covers_garments = known.covers_garments.clone(),
            _ => {
                let mut before = known.support;
                if let Some(at) = part_of(id) {
                    *file.support.shares()[at] = *before.shares()[at];
                }
            }
        });
        self.about = None;
    }

    pub(super) fn wants(&mut self, of: DetailsEvent) {
        let Some(garment) = self.chosen.clone() else { return };
        match of {
            DetailsEvent::Pressed(id) if id == WEAR => self.toggle(&garment),
            DetailsEvent::Pressed(id) if id == COVERS => self.find_covers(Some(&garment)),
            DetailsEvent::Pressed(id) if id == EDIT => self.edit_fabric(&garment),
            DetailsEvent::Pressed(id) => {
                if let Some(id) = id.strip_prefix(RESET) {
                    self.reset(&garment, id);
                } else if !self.turned.remove(&id) {
                    self.turned.insert(id);
                    self.revision += 1;
                } else {
                    self.revision += 1;
                }
            }
            DetailsEvent::Chose(id, at) if id == SLOT => {
                if let Some(slot) = GarmentSlot::ALL.get(at).copied() {
                    self.change(&garment, SLOT, |file| file.slot = slot);
                }
            }
            DetailsEvent::Chose(id, at) if id == LAYER && at <= usize::from(GarmentFile::MAX_LAYER) + 1 => {
                let layer = at.checked_sub(1).map(|value| value as u8);
                self.change(&garment, LAYER, |file| file.layer = layer);
            }
            DetailsEvent::Chose(id, at) if id == FABRIC => {
                let fabric = at.checked_sub(1).and_then(|at| self.now.materials.keys().nth(at)).cloned().unwrap_or_default();
                self.change(&garment, FABRIC, |file| file.fabric = fabric);
            }
            DetailsEvent::Typed(id, text) if id == BONE => self.change(&garment, BONE, |file| file.bone = text.trim().to_owned()),
            DetailsEvent::Colored(id, color) if id == TINT => self.dye(&garment, TINT, |own| own.tint = as_written(color)),
            // The next color is a step of its own.
            DetailsEvent::Picked(_) | DetailsEvent::Left(_) | DetailsEvent::Entered(_) => self.about = None,
            DetailsEvent::Number(id, value) if id == WEARS => self.dye(&garment, WEARS, |own| own.wear = (value * 100.0).round() as f32 / 100.0),
            DetailsEvent::Number(id, value) if id == DENIER => self.dye(&garment, DENIER, |own| own.denier = value as f32),
            DetailsEvent::Number(id, value) => {
                if let Some(at) = part_of(&id) {
                    // 0.15 and not 0.1500034.
                    let share = (value.clamp(0.0, 1.0) * 100.0).round() as f32 / 100.0;
                    self.change(&garment, &id, |file| *file.support.shares()[at] = share);
                }
            }
            _ => {}
        }
    }
}

/// The number of the part of the body that a row is about.
fn part_of(id: &str) -> Option<usize> {
    let name = id.strip_prefix(SUPPORT)?;
    Support3D::NAMES.iter().position(|known| *known == name)
}
