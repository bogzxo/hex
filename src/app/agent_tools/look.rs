//! What Hex looks at itself with the tools, for the person who watches an agent.

use std::path::Path;
use std::sync::mpsc::Receiver;

use horizon_agent::{Cancel, Project as _};
use serde_json::json;

use super::images;
use crate::agentic::steps::{LookFrom, Shot, keep_image};
use crate::app::HexApp;

/// How wide the image is. The column that shows it is narrower on most screens.
const WIDE: u32 = 960;

impl HexApp {
    /// Makes a screenshot of a scene as it is now, with `entity` in the middle, or from the camera of the scene. It is made
    /// with the game that the chat has for its own screenshots, so there is no second one. Nothing comes when it can't be shown.
    pub(in crate::app) fn agent_tools_look_at(&self, chat: u64, scene: &Path, entity: Option<String>) -> Option<Receiver<Option<(Shot, LookFrom)>>> {
        let (scene, folder) = (scene.to_path_buf(), images()?);
        self.agent_tools_do_in(Some(chat), move |desk| {
            let shot = |entity: Option<&str>| {
                let answer = desk.screenshot(json!({ "scene": scene, "entity": entity, "width": WIDE }), &Cancel::default());
                let (mime, bytes) = answer.images().next().filter(|_| !answer.failed)?;
                keep_image(&folder, mime, &bytes)
            };
            let look = |entity: Option<String>| LookFrom { scene: desk.folders().show(&scene), entity, from: None, at: None, view: None };
            let of_entity = entity.as_deref().and_then(|entity| shot(Some(entity)));
            match of_entity {
                Some(image) => Some((image, look(entity))),
                // Not everything has a place that can be looked at.
                None => Some((shot(None)?, look(None))),
            }
        })
    }
}
