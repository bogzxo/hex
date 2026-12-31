//! The cards of the garments, each with its thumbnail.

use std::rc::Rc;
use std::sync::Arc;

use horizon::assets3d::AssetPath;
use horizon::components3d::{GarmentFile, Materials3D};
use horizon_ui::lists::{Card, CardSource};
use horizon_ui::look::files::kind_of;
use horizon_ui::theme::Tone;

use super::super::super::material3d::shots::{Shots, Shown};
use super::installed::FITS;

/// What a card is about.
pub(super) struct Stand {
    pub garment: AssetPath,
    pub name: String,
    pub says: String,
    pub file: Rc<GarmentFile>,
    pub is_worn: bool,
    pub is_changed: bool,
    /// It is in the Clothes module and not in the project.
    pub is_installed: bool,
}

/// The thumbnails are only asked for when a card comes into sight, so three hundred garments cost as much as twenty.
pub(super) struct Shelf {
    pub stands: Rc<[Stand]>,
    /// Of the project, and of the module.
    pub shots: [Option<Rc<Shots>>; 2],
    pub materials: [Arc<Materials3D>; 2],
}

impl Shelf {
    pub fn garment(&self, at: usize) -> Option<&AssetPath> {
        self.stands.get(at).filter(|stand| !stand.is_installed).map(|stand| &stand.garment)
    }

    /// The same for one of the module.
    pub fn offer(&self, at: usize) -> Option<&AssetPath> {
        self.stands.get(at).filter(|stand| stand.is_installed).map(|stand| &stand.garment)
    }

    pub fn place(&self, garment: &AssetPath) -> Option<usize> {
        self.stands.iter().position(|stand| !stand.is_installed && stand.garment == *garment)
    }

    pub fn place_of_offer(&self, garment: &AssetPath) -> Option<usize> {
        self.stands.iter().position(|stand| stand.is_installed && stand.garment == *garment)
    }

    fn shown(&self, stand: &Stand) -> Shown {
        let of = usize::from(stand.is_installed);
        self.shots[of].as_ref().map_or_else(Shown::default, |shots| shots.garment(&stand.garment, &stand.file, &self.materials[of]))
    }
}

impl CardSource for Shelf {
    fn count(&self) -> usize {
        self.stands.len()
    }

    fn card(&self, at: usize, pixels: f32) -> Card {
        let Some(stand) = self.stands.get(at) else { return Card::new("") };
        let shown = self.shown(stand);
        let says = if stand.is_changed { format!("{} \u{b7} changed", stand.says) } else { stand.says.clone() };
        let mut card = Card::new(stand.name.as_str()).that_says(says).with_kind(kind_of(stand.garment.file().as_ref()).0);
        card.is_faint = shown.shot.is_none() && shown.wrong.is_none();
        card.is_wrong = shown.wrong.is_some();
        if card.is_wrong {
            card = card.with_badge("Can't read", "").with_badge_tone(Tone::Danger);
        } else if stand.is_worn {
            card = card.with_badge("Worn", "");
        } else if stand.is_installed {
            card = card.with_badge("Module", "");
        }
        match shown.shot {
            Some(shot) => card.with_image(shot.over(pixels).clone()),
            None => card,
        }
    }

    fn tip(&self, at: usize) -> Option<String> {
        let stand = self.stands.get(at)?;
        let does = if stand.is_worn { "Double-click to take it off" } else { "Double-click or drag onto the figure to wear it" };
        if stand.is_installed {
            return Some(format!("In the Clothes module. {FITS}\nDouble-click or drag onto the figure to copy it into the project and wear it"));
        }
        let wrong = self.shown(stand).wrong.map_or_else(String::new, |why| format!("\nCan't read {}: {why}", stand.file.model.as_str()));
        Some(format!("{}\n{does}{wrong}", stand.garment.as_str()))
    }
}
