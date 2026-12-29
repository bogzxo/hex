//! What a document was before some of its steps, for whoever asks what has changed.

use super::Document;

/// A step that no request of an agent made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::engine) struct OwnStep {
    pub before: String,
    pub after: String,
    /// Whether ground was painted or sculpted with it, which the text doesn't say.
    pub is_stroke: bool,
}

impl Document {
    /// The text before the first step of a request, if there is one that can be undone.
    pub(in crate::engine) fn before_request(&self, request: u64) -> Option<&str> {
        self.undo.iter().find(|step| step.request == Some(request)).map(|step| step.source.as_str())
    }

    /// The newest step of the person.
    pub(in crate::engine) fn last_own_step(&self) -> Option<OwnStep> {
        let at = self.undo.iter().rposition(|step| step.request.is_none())?;
        let after = self.undo.get(at + 1).map_or(&self.source, |next| &next.source);
        Some(OwnStep { before: self.undo[at].source.clone(), after: after.clone(), is_stroke: self.undo[at].stroke.is_some() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_of_a_request_and_of_the_person_are_told_apart() {
        let text = |x: u32| format!("scene 3d\nentity Box {{\n    position: ({x}, 0, 0),\n}}\n");
        let mut document = Document::parse("Yard.scene.hor".into(), text(0)).expect("a scene");
        let mut change = |to: u32, request: Option<u64>| {
            document.works_for(request);
            let before = document.source.clone();
            let changed = Document::parse("Yard.scene.hor".into(), text(to)).expect("a scene");
            document.source = changed.source;
            document.finish_edit(before);
        };
        change(1, None);
        change(2, Some(7));
        change(3, Some(7));
        assert_eq!(document.before_request(7), Some(text(1).as_str()));
        assert_eq!(document.before_request(8), None);
        assert_eq!(document.last_own_step(), Some(OwnStep { before: text(0), after: text(1), is_stroke: false }));
    }
}
