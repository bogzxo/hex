//! `docs`: the guide and the library of the HIDL and the engine that this Hex comes with, looked up by a name.

use std::sync::LazyLock;

use horizon_agent::code;
use horizon_agent::docs::Docs;
use serde::Deserialize;
use serde_json::Value;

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

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Asked {
    name: String,
    search: String,
}

/// Answers `docs`.
pub(super) fn docs(asked: Value) -> Result<String, String> {
    let asked: Asked = code::arguments(asked)?;
    match asked.search.trim() {
        "" => DOCS.find(asked.name.trim()),
        words => Ok(DOCS.search(words, MOST_FOUND)),
    }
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
    }
}
