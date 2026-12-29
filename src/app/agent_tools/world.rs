//! `world`: what a scene is like as a whole and in parts, where there is room, what the person has in front of them, what has changed
//! and what is wrong. Only reads.

use std::path::Path;
use std::time::Duration;

use glam::Vec3;
use horizon::bridge::drive::{Film as Frames, Look, Run};
use horizon_agent::{Answer, Cancel, Project as _, code};
use serde::Deserialize;
use serde_json::Value;

use super::desk::Desk;
use super::history::committed;
use crate::engine::PersonAt;
use crate::engine::asked::{Scene, Spot, Whole, Wish};

/// Pixels of a frame before and after a change.
const SIZE: [u32; 2] = [960, 540];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Overview,
    Area,
    Find,
    Selection,
    Changed,
    Check,
}

/// Since when something has changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Since {
    /// Since the request of the person began.
    #[default]
    Request,
    /// By the last step of the person.
    Person,
    Commit,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    scene: Option<String>,
    what: What,
    at: Option<Spot>,
    radius: Option<f32>,
    size: Option<f32>,
    #[serde(default)]
    away_from: Vec<Spot>,
    distance: Option<f32>,
    seen_from: Option<Spot>,
    hidden_from: Option<Spot>,
    slope: Option<f32>,
    #[serde(default)]
    on_foot: bool,
    count: Option<usize>,
    #[serde(default)]
    since: Since,
    camera: Option<String>,
}

impl Asked {
    /// The question, for all that needs nothing but the scene.
    fn whole(&self) -> Result<Whole, String> {
        let (at, radius) = (self.at.clone(), self.radius);
        Ok(match self.what {
            What::Area => Whole::Area { at: at.ok_or("Which area? Give at, a point [x, z] or the name of an entity.")?, radius },
            What::Find => Whole::Find(Box::new(Wish {
                size: self.size.ok_or("Room for what? Give size, the metres across.")?,
                near: at,
                within: radius,
                away_from: self.away_from.clone(),
                distance: self.distance,
                seen_from: self.seen_from.clone(),
                hidden_from: self.hidden_from.clone(),
                slope: self.slope,
                on_foot: self.on_foot,
                count: self.count,
            })),
            What::Check => Whole::Check { at, radius },
            What::Overview | What::Selection | What::Changed => Whole::Overview,
        })
    }
}

impl Desk {
    /// Answers `world`.
    pub(super) fn world(&self, asked: Value, cancel: &Cancel) -> Answer {
        let answer = || -> Result<Answer, String> {
            let asked: Asked = code::arguments(asked)?;
            let path = self.scene_path(asked.scene.as_deref())?;
            match asked.what {
                What::Changed => self.changed(&asked, &path, cancel),
                What::Selection => {
                    let person = self.person_at(&path)?.ok_or_else(|| format!("{} isn't open in the Engine workspace, so nothing in it is selected. Ask the person what they mean.", self.folders().show(&path)))?;
                    let selected = person.selected.clone();
                    let look = person.look.as_ref().and_then(|look| Some([place(look.from.as_deref()?)?, Vec3::from(look.at?)]));
                    let (text, _) = self.host.measuring.world(&self.game(Some(&path)), &path, self.text(&path)?, Whole::Selection { selected, look }, cancel)?;
                    Ok(Answer::text(format!("{text}\n{}", self.last_step(&person, &path)?)))
                }
                _ => {
                    let (text, map) = self.host.measuring.world(&self.game(Some(&path)), &path, self.text(&path)?, asked.whole()?, cancel)?;
                    let answer = Answer::text(text);
                    Ok(match map {
                        Some(map) => answer.with_image("image/png", &map.png()?),
                        None => answer,
                    })
                }
            }
        };
        answer().unwrap_or_else(Answer::error)
    }

    /// What the person has in front of them, if it is this scene.
    fn person_at(&self, path: &Path) -> Result<Option<PersonAt>, String> {
        let requests = self.host.requests_of(self.chat);
        let person = self.host.in_window(move |hex| hex.engine_person_at(&requests))?;
        Ok(person.filter(|person| horizon_agent::place::real(&person.scene).is_some_and(|scene| scene == path)))
    }

    fn last_step(&self, person: &PersonAt, path: &Path) -> Result<String, String> {
        let Some((before, after, ground)) = person.last_step() else {
            return Ok("Last change by the person: none since the scene was opened.".to_owned());
        };
        let mut lines = self.differences(path, before, after)?;
        lines.extend_from_slice(ground);
        Ok(match lines.as_slice() {
            [] => "Last change by the person: nothing that an entity says.".to_owned(),
            lines => format!("Last change by the person:\n  {}", lines.join("\n  ")),
        })
    }

    fn differences(&self, path: &Path, before: &str, after: &str) -> Result<Vec<String>, String> {
        let folder = self.game(Some(path));
        Ok(Scene::read(&folder, path, after)?.changes_since(&Scene::read(&folder, path, before)?))
    }

    /// What is different, as lines and as two frames from the same camera.
    fn changed(&self, asked: &Asked, path: &Path, cancel: &Cancel) -> Result<Answer, String> {
        let now = self.text(path)?;
        let shown = self.folders().show(path);
        let (before, after, since, ground) = match asked.since {
            Since::Commit => (committed(path)?, now, "the last commit", vec![]),
            Since::Request | Since::Person => {
                let mut person = self.person_at(path)?;
                // A file that is saved from a tab right now reaches the workspace a moment later.
                for _ in 0..10 {
                    if cancel.is_stopped() || person.as_ref().is_none_or(|person| person.text.lines().eq(now.lines())) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                    person = self.person_at(path)?;
                }
                let person = person.ok_or_else(|| format!("{shown} isn't open in the Engine workspace, which keeps its steps. Ask with since: commit."))?;
                match asked.since {
                    Since::Person => match person.last_step() {
                        Some((before, after, ground)) => (before.to_owned(), after.to_owned(), "the last step of the person", ground.to_vec()),
                        None => return Ok(Answer::text("The person has changed nothing since the scene was opened.")),
                    },
                    _ => match person.before {
                        Some(before) => (before, now, if self.chat.is_some() { "your request began" } else { "the first change by a program outside of Hex" }, person.ground),
                        None => {
                            let who = if self.chat.is_some() { "this request" } else { "a program outside of Hex" };
                            return Ok(Answer::text(format!("The Engine workspace has no change to {shown} by {who} since the scene was opened. since: commit compares with the last commit.")));
                        }
                    },
                }
            }
        };
        let mut lines = self.differences(path, &before, &after)?;
        let is_only_ground = lines.is_empty();
        lines.extend(ground);
        // A commit has the ground in other files than the scene.
        let left_out = if asked.since == Since::Commit { "\nSculpted and painted ground isn't compared with a commit." } else { "" };
        let of = if asked.since == Since::Person { "with" } else { "since" };
        if lines.is_empty() {
            return Ok(Answer::text(format!("No entity of {shown} is different {of} {since}.{left_out}")));
        }
        let text = format!("Different in {shown} {of} {since}:\n  {}{left_out}", lines.join("\n  "));
        if is_only_ground {
            return Ok(Answer::text(format!("{text}\nNo frames, because the ground before isn't kept as a file. Use `screenshot`.")));
        }
        let look = match self.look(asked.camera.as_deref())? {
            Some(look) => look,
            None => Look::default(),
        };
        let shoot = |game: &mut super::game::Game| -> Result<Vec<Vec<u8>>, String> {
            let frame = |game: &mut super::game::Game| {
                let film = Frames { size: SIZE, look: Some(look.clone()).filter(|look| *look != Look::default()), quick: true, ..Frames::default() };
                game.run(Run::default(), Some(film), cancel)?.1.into_iter().next().ok_or_else(|| "No frame came.".to_owned())
            };
            // The state after it isn't always the present one.
            let mut frames = Vec::new();
            for state in [&before, &after] {
                if !game.show_text(state, cancel) {
                    return Ok(vec![]);
                }
                frames.push(frame(game)?);
            }
            Ok(frames)
        };
        Ok(match self.with_scene(asked.scene.as_deref(), cancel, shoot) {
            Ok((frames, _)) if frames.len() == 2 => {
                let answer = Answer::text(format!("{text}\nTwo frames from the same camera, before and after. Sculpted ground is the present one in both."));
                frames.iter().fold(answer, |answer, frame| answer.with_image("image/png", frame))
            }
            Ok(_) => Answer::text(format!("{text}\nNo frames, because the scene before can't be shown without starting it anew. Use `screenshot`.")),
            Err(why) => Answer::text(format!("{text}\nNo frames: {why}")),
        })
    }
}

fn place(numbers: &[f32]) -> Option<Vec3> {
    <[f32; 3]>::try_from(numbers).ok().map(Vec3::from)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_question_says_what_it_lacks() {
        let whole = |asked: Value| code::arguments::<Asked>(asked).and_then(|asked| asked.whole());
        assert!(matches!(whole(json!({ "what": "overview" })), Ok(Whole::Overview)));
        assert!(whole(json!({ "what": "area" })).expect_err("where?").contains("Give at"));
        assert!(whole(json!({ "what": "find", "at": [3, 4] })).expect_err("how large?").contains("Give size"));
        let Ok(Whole::Find(wish)) = whole(json!({ "what": "find", "size": 12, "at": "Lake", "away_from": ["Road", [3, 4]], "on_foot": true })) else { panic!("a wish") };
        assert!(matches!(wish.near, Some(Spot::Name(_))) && wish.away_from.len() == 2 && wish.on_foot);
        assert!(whole(json!({ "what": "check", "what_else": 3 })).is_err());
    }
}
