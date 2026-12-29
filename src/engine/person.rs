//! What the person has in front of them in the Engine workspace, for an agent that is asked about "this" or "here".

use std::path::PathBuf;

use horizon::bridge::drive::Look;

use super::document::OwnStep;
use super::{EngineWorkspaceView, pipeline};

pub(crate) struct PersonAt {
    pub scene: PathBuf,
    pub look: Option<Look>,
    /// The paths of what is selected, the one with the handles last.
    pub selected: Vec<String>,
    pub(in crate::engine) last: Option<OwnStep>,
    /// The text before the request that somebody asked about.
    pub before: Option<String>,
}

impl PersonAt {
    /// The texts before and after the last step of the person, and whether it was a stroke of a brush.
    pub(crate) fn last_step(&self) -> Option<(&str, &str, bool)> {
        self.last.as_ref().map(|step| (step.before.as_str(), step.after.as_str(), step.is_stroke))
    }
}

impl EngineWorkspaceView {
    pub(crate) fn person_at(&self, request: Option<u64>) -> Option<PersonAt> {
        let document = self.document.as_ref()?;
        let paths = pipeline::numbered_paths(document);
        Some(PersonAt {
            scene: document.path.clone(),
            look: self.person_looks(),
            selected: self.chosen().into_iter().filter_map(|index| Some(paths.get(index)?.join("/"))).collect(),
            last: document.last_own_step(),
            before: request.and_then(|request| document.before_request(request)).map(str::to_owned),
        })
    }
}
