//! Three views of the same material. Selecting a view changes only the preview.

use std::rc::Rc;
use std::sync::Arc;

use horizon::components3d::{Material3D, Materials3D};
use horizon_ui::lists::{Card, CardSource};
use horizon_ui::view::{Cards, Parts};

use super::{Bench, Shots};

pub(super) const SAMPLES: &str = "material samples";
const WORN_AMOUNT: f32 = 0.6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in super::super) enum PreviewOn {
    #[default]
    Object,
    Garment,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Sample {
    #[default]
    Dry,
    Rain,
    Worn,
}

impl Sample {
    pub(super) const ALL: [Self; 3] = [Self::Dry, Self::Rain, Self::Worn];

    fn name(self) -> &'static str {
        match self {
            Self::Dry => "Dry",
            Self::Rain => "Rain",
            Self::Worn => "Worn 60 %",
        }
    }

    fn wear(self) -> Option<f32> {
        (self == Self::Worn).then_some(WORN_AMOUNT)
    }
}

struct Samples {
    path: String,
    material: Arc<Material3D>,
    materials: Arc<Materials3D>,
    shots: Rc<Shots>,
}

impl CardSource for Samples {
    fn count(&self) -> usize {
        Sample::ALL.len()
    }

    fn card(&self, at: usize, pixels: f32) -> Card {
        let Some(sample) = Sample::ALL.get(at).copied() else { return Card::new("") };
        let mut material = self.material.clone();
        if let Some(amount) = sample.wear().filter(|amount| *amount != material.wear.amount) {
            Arc::make_mut(&mut material).wear.amount = amount;
        }
        let name = format!("{}#{}", self.path, sample.name());
        let shown = self.shots.ball_in(&name, &material, &self.materials, sample == Sample::Rain);
        let mut card = Card::new(sample.name());
        card.is_faint = shown.shot.is_none() && shown.wrong.is_none();
        card.is_wrong = shown.wrong.is_some();
        match shown.shot {
            Some(shot) => card.with_image(shot.over(pixels).clone()),
            None => card,
        }
    }
}

impl Bench {
    pub fn build_samples(&self, parts: &mut Parts<'_>) {
        let (Some(path), Some(material), Some(shots)) = (&self.chosen, self.look(), &self.shots) else { return };
        let samples = Samples {
            path: path.as_str().to_owned(),
            material: material.clone(),
            materials: self.read.clone(),
            shots: shots.clone(),
        };
        let chosen = Sample::ALL.iter().position(|sample| *sample == self.sample);
        parts.head("material samples title", "Side by Side", vec![]);
        parts.cards(SAMPLES, Cards::new(Rc::new(samples)).chosen(chosen).sized(0.065));
    }

    pub fn preview_on(&self, has_garment: bool) -> (PreviewOn, bool) {
        (if has_garment { self.preview_on } else { PreviewOn::Object }, has_garment)
    }

    pub fn set_preview_on(&mut self, on: PreviewOn) {
        self.preview_on = on;
    }

    pub fn take_preview_rain(&mut self) -> Option<bool> {
        self.preview_rain.take()
    }

    pub fn reset_sample(&mut self) {
        if std::mem::take(&mut self.sample) == Sample::Rain {
            self.preview_rain = Some(false);
        }
    }

    pub fn sampled_material(&self, saved: bool) -> Option<Material3D> {
        let mut material = (**self.materials(saved).get(self.chosen.as_ref()?)?).clone();
        if let Some(amount) = self.sample.wear() {
            material.wear.amount = amount;
        }
        Some(material)
    }

    pub fn sampled_materials(&self, saved: bool) -> Materials3D {
        let mut materials = Materials3D::clone(self.materials(saved));
        if let Some((amount, path)) = self.sample.wear().zip(self.chosen.as_ref()) {
            materials.set_preview_wear(path, amount);
        }
        materials
    }

    pub fn shows_worn_sample(&self) -> bool {
        self.sample == Sample::Worn
    }
}
