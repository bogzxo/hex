//! The color of a field while somebody picks another one for it. The card with the colors is the program's, since it stands over the
//! workspace; here is what it is about, and how the file writes a color.

use horizon_core::{Color, Rect};
use horizon_ui::dialogs::ColorPicker;

use super::EngineWorkspaceView;
use super::document::Document;
use super::inspector::{Kind, Property};
use super::prefabs::parse_tint;

pub(super) fn byte(value: f32) -> u32 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u32
}

/// How the file writes a color. It keeps the form it had.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    /// `0x6f6a62`, or the same in quotes.
    Number { is_quoted: bool },
    /// `"#6f6a62"`
    Hash,
    /// `(0.13, 0.25, 0.21)`
    Channels,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Written {
    form: Form,
    /// Whether the file gave it an opacity.
    has_alpha: bool,
}

impl Written {
    pub(super) fn of(raw: &str) -> Self {
        let raw = raw.trim();
        let plain = raw.trim_matches('"');
        let form = match plain.as_bytes().first() {
            Some(b'(') => Form::Channels,
            Some(b'#') => Form::Hash,
            _ => Form::Number { is_quoted: raw.starts_with('"') },
        };
        let digits = plain.trim_start_matches('#').trim_start_matches("0x").trim_start_matches("0X");
        let has_alpha = if form == Form::Channels { plain.matches(',').count() == 3 } else { digits.len() == 8 };
        Self { form, has_alpha }
    }

    pub(super) fn write(self, color: Color) -> String {
        let has_alpha = self.has_alpha || byte(color.a) != 255;
        // Two digits can't say that something is brighter than white.
        if self.form == Form::Channels || color.r.max(color.g).max(color.b) > 1.001 {
            let [r, g, b, a] = color.to_array().map(|value| (value * 1000.0).round() / 1000.0);
            return if has_alpha { format!("({r}, {g}, {b}, {a})") } else { format!("({r}, {g}, {b})") };
        }
        let mut hex = format!("{:02x}{:02x}{:02x}", byte(color.r), byte(color.g), byte(color.b));
        if has_alpha {
            hex.push_str(&format!("{:02x}", byte(color.a)));
        }
        match self.form {
            Form::Number { is_quoted: true } => format!("\"0x{hex}\""),
            Form::Hash => format!("\"#{hex}\""),
            _ => format!("0x{hex}"),
        }
    }
}

/// The colors that a scene has, those it has most often first.
fn colors_of(doc: &Document) -> Vec<Color> {
    let fields = doc.entities.iter().flat_map(|entity| entity.fields.iter().chain(entity.components.iter().flat_map(|part| &part.fields)));
    let colors = fields.filter_map(|field| {
        let value = &doc.source[field.value.clone()];
        (Property::new(None, &field.name, value).kind == Kind::Color).then(|| parse_tint(value)).flatten()
    });
    ColorPicker::most_used(colors)
}

/// A field whose color is being picked.
pub(super) struct Picking {
    id: usize,
    property: Property,
    written: Written,
    /// The text of the document before, for the step of undo.
    before: String,
    /// The document as this left it. Something else that changes it ends the pick.
    revision: u64,
    /// The card, until the program has opened it.
    card: Option<(ColorPicker, Rect)>,
}

impl EngineWorkspaceView {
    /// Picks another color for a field, in a card beside `field`.
    pub(super) fn begin_pick(&mut self, id: usize, property: Property, raw: &str, field: Rect) {
        self.end_pick(true);
        let Some(doc) = &self.document else { return };
        let color = parse_tint(raw).unwrap_or(Color::WHITE);
        let picker = ColorPicker::new(color).with_original(Some(color)).with_swatches("Colors in This Scene", colors_of(doc));
        self.picking = Some(Picking {
            id,
            property,
            written: Written::of(raw),
            before: doc.source.clone(),
            revision: doc.revision(),
            card: Some((picker, field)),
        });
    }

    /// The card that is to open, and where the field is that it belongs beside.
    pub(crate) fn take_color_card(&mut self) -> Option<(ColorPicker, Rect)> {
        self.picking.as_mut()?.card.take()
    }

    pub(crate) fn wants_color_card(&self) -> bool {
        self.picking.as_ref().is_some_and(|picking| picking.card.is_some())
    }

    /// Whether the card is still about something.
    pub(crate) fn is_picking(&self) -> bool {
        self.picking.as_ref().zip(self.document.as_ref()).is_some_and(|(picking, doc)| picking.revision == doc.revision())
    }

    /// Shows the color in the scene while it is being picked.
    pub(crate) fn pick(&mut self, color: Color) {
        if !self.is_picking() {
            return;
        }
        let Some(picking) = &self.picking else { return };
        let (id, property, value) = (picking.id, picking.property.clone(), picking.written.write(color));
        let result = self.write_everywhere(id, &property, &value, false);
        if let (Some(picking), Some(doc)) = (&mut self.picking, &self.document) {
            picking.revision = doc.revision();
        }
        self.result(result);
    }

    /// The pick is done: all of it is one step of undo, or the field has again what it had.
    pub(crate) fn end_pick(&mut self, is_kept: bool) {
        let goes_on = self.is_picking();
        let Some(picking) = self.picking.take().filter(|_| goes_on) else { return };
        let Some(doc) = &mut self.document else { return };
        if is_kept {
            doc.finish_edit(picking.before);
        } else {
            doc.cancel_edit(picking.before);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_keeps_the_form_it_has_in_the_file() {
        // A river has its color as three numbers. It was shown as white and written back as a number of another kind.
        for raw in ["(0.13, 0.25, 0.21)", "(0.13, 0.25, 0.21, 0.5)", "0x6f6a62", "0x6f6a6280", "\"#6f6a62\"", "\"0x6f6a62\""] {
            let picker = ColorPicker::new(parse_tint(raw).expect("a color"));
            assert_eq!(Written::of(raw).write(picker.color()), raw);
        }
        assert_eq!(Written::of("(0.13, 0.25, 0.21)").write(Color::WHITE), "(1, 1, 1)");
        assert_eq!(Written::of("0x6f6a62").write(Color::rgb(2.0, 1.0, 0.5)), "(2, 1, 0.5)");
    }

    const SCENE: &str = "scene 2d\n\nentity Lamp {\n    Sprite2D look { texture: \"lamp.png\", color: 0xffcc88 },\n}\n";

    fn view() -> EngineWorkspaceView {
        let mut view = EngineWorkspaceView::new();
        view.document = Some(Document::parse("Main.scene.hor".into(), SCENE.into()).expect("a scene"));
        view
    }

    fn begin(view: &mut EngineWorkspaceView) {
        let doc = view.document.as_ref().expect("a scene");
        let id = doc.entities.iter().position(|entity| entity.name == "Lamp").expect("the lamp");
        let part = doc.entities[id].components.iter().position(|component| component.kind == "Sprite2D");
        let property = Property::new(part, "color", "0xffcc88");
        view.begin_pick(id, property, "0xffcc88", Rect::ZERO);
        assert!(view.is_picking() && view.wants_color_card() && view.take_color_card().is_some() && !view.wants_color_card());
    }

    fn source(view: &EngineWorkspaceView) -> &str {
        &view.document.as_ref().expect("a scene").source
    }

    #[test]
    fn a_pick_is_one_step_of_undo() {
        let mut view = view();
        begin(&mut view);
        view.pick(Color::rgb8(0x11, 0x22, 0x33));
        view.pick(Color::rgb8(0x44, 0x55, 0x66));
        assert!(source(&view).contains("0x445566"), "it is seen at once");
        view.end_pick(true);
        assert!(!view.is_picking());
        view.document.as_mut().expect("a scene").undo();
        assert_eq!(source(&view), SCENE);
    }

    #[test]
    fn a_pick_that_is_taken_back_leaves_the_text_as_it_was() {
        let mut view = view();
        begin(&mut view);
        view.pick(Color::BLACK);
        view.end_pick(false);
        assert_eq!(source(&view), SCENE);
        assert!(!view.document.as_ref().expect("a scene").dirty());
    }

    #[test]
    fn a_change_from_elsewhere_ends_the_pick_and_stays() {
        let mut view = view();
        begin(&mut view);
        let news = SCENE.replace("Lamp", "Lantern");
        view.document.as_mut().expect("a scene").follow_file(news.clone()).expect("nothing is unsaved");
        assert!(!view.is_picking());
        view.pick(Color::BLACK);
        view.end_pick(false);
        assert_eq!(source(&view), news);
    }

    #[test]
    fn the_colors_of_the_scene_are_offered() {
        let lamp = |name: &str, color: &str| format!("entity {name} {{\n    Sprite2D look {{ color: {color}, size: (1, 2, 3) }},\n}}\n");
        let source = format!("scene 2d\n\n{}{}{}", lamp("A", "(0.5, 0.5, 0.5)"), lamp("B", "0x102030"), lamp("C", "0x102030"));
        let doc = Document::parse("Main.scene.hor".into(), source).expect("a scene");
        assert_eq!(colors_of(&doc), [Color::rgb8(0x10, 0x20, 0x30), Color::rgb(0.5, 0.5, 0.5)]);
    }
}
