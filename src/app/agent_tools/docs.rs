//! `docs`: the guide and the library of the HIDL and the engine that this Hex comes with, looked up by a name, and its skills.

use std::sync::LazyLock;

use horizon_agent::code;
use horizon_agent::docs::Docs;
use serde::Deserialize;
use serde_json::Value;

use crate::skills;

/// How many places a search answers with.
const MOST_FOUND: usize = 12;

macro_rules! chapters {
    ($($name:literal: $file:literal,)*) => {
        [$(($name, include_str!(concat!("../../../../hidl/docs/", $file)))),*]
    };
}

static DOCS: LazyLock<Docs> = LazyLock::new(|| {
    Docs::read(&chapters! {
        "First script": "guide/1-first-script.md",
        "Types": "guide/2-types.md",
        "Time and files": "guide/3-time-and-files.md",
        "Games in 2D": "guide/4-game-2d.md",
        "Games in 3D": "guide/5-game-3d.md",
        "Debug and publish": "guide/6-debug-and-publish.md",
        "Programs": "guide/7-program.md",
        "Reference": "guide/reference.md",
        "Library": "spec/v1/library.md",
        "Error codes": "spec/v1/diagnostics.md",
        "Rules of types": "spec/v1/types.md",
        "Rules of evaluation": "spec/v1/evaluation.md",
        "Rules of games": "spec/v1/games.md",
        "Syntax": "spec/v1/syntax.md",
        "Projects and builds": "spec/v1/build.md",
        "Extensions of Hex": "spec/v1/extensions.md",
    })
});

/// The most characters of an answer to several questions. What has no room in it is named.
const MOST_SAID: usize = 22_000;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Asked {
    #[serde(alias = "name", deserialize_with = "code::one_or_more")]
    names: Vec<String>,
    #[serde(alias = "search", deserialize_with = "code::one_or_more")]
    searches: Vec<String>,
    #[serde(alias = "skill", deserialize_with = "code::one_or_more")]
    skills: Vec<String>,
}

/// Answers `docs`.
pub(super) fn docs(asked: Value) -> Result<String, String> {
    let asked: Asked = code::arguments(asked)?;
    let is_asked = |words: &&str| !words.is_empty();
    let names = asked.names.iter().map(|name| name.trim()).filter(is_asked).map(|name| (name, DOCS.find(name)));
    let searches = asked.searches.iter().map(|words| words.trim()).filter(is_asked).map(|words| (words, Ok(DOCS.search(words, MOST_FOUND))));
    let skills = asked.skills.iter().map(|name| name.trim()).filter(is_asked).map(|name| (name, skills::shipped().text(name)));
    let mut found: Vec<(&str, Result<String, String>)> = skills.chain(names).chain(searches).collect();
    if found.len() < 2 {
        return found.pop().map_or_else(|| Ok(DOCS.contents()), |(_, said)| said);
    }
    let is_nothing = found.iter().all(|(_, said)| said.is_err());
    let (mut out, mut left) = (String::new(), Vec::new());
    for (asked, said) in found {
        let said = said.unwrap_or_else(|why| why);
        if !out.is_empty() && out.len() + said.len() > MOST_SAID {
            left.push(asked);
        } else {
            out.push_str(&format!("== {asked}\n{}\n\n", said.trim_end()));
        }
    }
    if !left.is_empty() {
        out.push_str(&format!("No room for {}. Ask for them in another call.", left.join(", ")));
    }
    let out = out.trim_end().to_owned();
    if is_nothing { Err(out) } else { Ok(out) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_scripts_need_most_is_found_by_its_name() {
        let find = |name: &str| docs(json!({ "name": name })).unwrap_or_else(|why| panic!("{name}: {why}"));
        assert!(find("OmniLight3D").contains("intensity"));
        assert!(find("T019").contains("T019"));
        assert!(find("Extensions of Hex").len() > 500);
        assert!(find("").contains("Games in 3D"));
        assert!(docs(json!({ "name": "OmniLigth3D" })).expect_err("a slip").contains("OmniLight3D"));
        assert!(docs(json!({ "search": "wind plants" })).expect("something").lines().count() > 1);
        assert!(docs(json!({ "nam": "x" })).is_err());
        assert!(docs(json!({ "skill": "unity" })).is_err());
        let said = docs(json!({ "search": "whole number division int divide rounding" })).expect("something");
        assert!(said.contains("divides an `int` by an `int` into a whole number") && said.len() < 4_000, "{} characters\n{said}", said.len());
    }

    #[test]
    fn several_things_are_looked_up_at_once() {
        let said = docs(json!({ "names": ["OmniLight3D", "Nothing3D"], "searches": ["wind plants", "save a game"] })).expect("something");
        for part in ["== OmniLight3D\n", "intensity", "== Nothing3D\nThere is nothing about Nothing3D.", "== wind plants\n", "== save a game\n"] {
            assert!(said.contains(part), "{part} in {said}");
        }
        assert!(docs(json!({ "names": ["Nothing3D", "Never3D"] })).is_err());
        let chapters = ["Library", "Syntax", "Games in 3D", "Games in 2D", "Reference", "Rules of games"];
        let much = docs(json!({ "names": chapters })).expect("chapters");
        assert!(much.len() < 24_000 && (much.contains("\nNo room for ") || much.contains("== Rules of games")), "{} characters", much.len());
    }
}
