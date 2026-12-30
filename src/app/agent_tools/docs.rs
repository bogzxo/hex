//! `docs`: the guide and the library of the HIDL and the engine that this Hex comes with, looked up by a name, and its skills.

use std::{fmt::Write, sync::LazyLock};

use horizon_agent::code;
use horizon_agent::docs::Docs;
use hidl_compiler::gameplay::schema::{D2, D3, Member, MemberKind};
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
    let chapters = chapters! {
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
    };
    let guide = Docs::read(&chapters);
    // The written guide may have been generated before a component reached the shipped schema.
    let mut components = String::new();
    for component in D2.usable().chain(D3.usable()).filter(|component| guide.find(component.name).is_err()) {
        let _ = writeln!(components, "\n## `{}`\n\n{}\n", component.name, component.doc);
        components.push_str("| Field | Type | Default | Description |\n| --- | --- | --- | --- |\n");
        field_rows(&mut components, "", component.members);
    }
    if components.is_empty() {
        guide
    } else {
        let chapters: Vec<_> = chapters.into_iter().chain([("Engine Components", components.as_str())]).collect();
        Docs::read(&chapters)
    }
});

fn field_rows(out: &mut String, prefix: &str, members: &[Member]) {
    for member in members.iter().filter(|member| member.kind == MemberKind::Field) {
        let name = format!("{prefix}{}", member.name);
        let ty = if member.values.is_empty() { member.ty.to_owned() } else { member.values.join(", ") };
        let _ = writeln!(out, "| `{name}` | `{ty}` | `{}` | {} |", member.default, member.doc.replace('|', "\\|"));
        if !member.members.is_empty() {
            field_rows(out, &format!("{name}."), member.members);
        }
    }
}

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
    fn every_component_in_create_has_agent_docs() {
        for dimension in ["2d", "3d"] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("Test.scene.hor");
            std::fs::write(&path, format!("scene {dimension}\n")).unwrap();
            let mut view = crate::engine::EngineWorkspaceView::new();
            view.set_workspace_data(Some(folder.path().to_path_buf()), Some(path));
            let components: Vec<_> = view.creatable_components().collect();
            let probe = if dimension == "3d" { "AudioArea3D" } else { "Sprite2D" };
            assert!(components.iter().any(|name| name == probe), "the {dimension} Create menu was opened");
            for component in components {
                assert!(docs(json!({ "name": component })).is_ok(), "no docs for {component}");
            }
        }
        let area = docs(json!({ "name": "AudioArea3D" })).unwrap();
        for field in ["fade", "sound", "reverb", "size", "preset", "decay"] {
            assert!(area.contains(field), "{field} is missing in {area}");
        }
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
