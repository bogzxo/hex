//! Reads the values of a `project.hor`, and puts the changes of its page into its text. Everything else in the file stays as it is.

use std::collections::BTreeMap;

use hidl_compiler::Module;
use hidl_compiler::build::{Data, OptionSpec};
use hidl_compiler::packages::{self, Block, ManifestError, UnknownField};
use hidl_syntax::Diagnostic;
use hidl_syntax::data::{with_project_entry, without_project_entry};
use horizon_hidl::Value;

use super::{Change, Help, Kind, Makes, Place, ProjectOption, Row, Trouble, usual};
use crate::hidl_project::model::project_field;

const NAME: &str = "project.hor";

const fn module(source: &str) -> Module<'_> {
    Module { path: NAME, source }
}

/// What the project is made into, as far as its file can be read.
pub fn makes(source: &str) -> Makes {
    let has = |name: &str| project_field(source, name).is_some_and(|value| !matches!(value.trim(), "" | "\"\""));
    match () {
        () if has("extension") => Makes::Code,
        () if has("entry_scene") => Makes::Game,
        () if has("entry") => Makes::Program,
        () => Makes::Code,
    }
}

/// The values as the file has them, and what is wrong with it. `scenes` are the files a game can begin with.
pub fn read(source: &str, scenes: &[String]) -> (Vec<Row>, Option<Trouble>) {
    let trouble = trouble(source);
    let makes = makes(source);
    let (blocks, options) = match packages::blocks(module(source)) {
        Ok(read) => read,
        Err(error) => return (usual(makes, &[], scenes), Some(Trouble { is_locked: true, ..told(source, &error) })),
    };
    let mut rows = usual(makes, &project_options(options), scenes);
    let mut without_row = None;
    for (place, block) in Place::HALVES.into_iter().zip(&blocks) {
        for row in rows.iter_mut().filter(|row| row.place == place) {
            fill(row, block, source);
        }
        // What is wrong with a value that has no row can only be mended in the file.
        let is_known = |field: &str| rows.iter().any(|row| row.place == place && *row.name == *field);
        let other = block.wrong.iter().find(|(field, _)| !is_known(field));
        without_row = without_row.or(other.map(|(field, error)| (field.is_empty() || field == "options", error)));
    }
    for row in rows.iter_mut().filter(|row| row.place == Place::Project) {
        if let Some(text) = project_field(source, &row.name) {
            (row.value, row.is_written) = (shown(&row.kind, text), true);
        }
    }
    let trouble = match (trouble, without_row) {
        // Fields that aren't known have buttons that mend them, whatever else there is.
        (Some(trouble), _) if !trouble.unknown.is_empty() => Some(trouble),
        (_, Some((is_locked, error))) => Some(Trouble { is_locked, ..told(source, error) }),
        (trouble, None) => trouble,
    };
    (rows, trouble)
}

fn fill(row: &mut Row, block: &Block, source: &str) {
    if let Some(text) = block.written.get(&*row.name).and_then(|span| span.text(source)) {
        (row.value, row.is_written) = (shown(&row.kind, text), true);
    }
    let wrong = block.wrong.iter().find(|(field, _)| *field == *row.name);
    row.wrong = wrong.map(|(_, error)| error.message.as_str().into());
}

/// A value that isn't one of its kind is shown as the file has it.
fn shown(kind: &Kind, text: &str) -> Value {
    kind.read(text).unwrap_or_else(|| Value::String(text.to_owned()))
}

fn project_options(options: BTreeMap<String, OptionSpec>) -> Vec<ProjectOption> {
    let one = |(name, spec): (String, OptionSpec)| {
        let (kind, value) = match &spec.default {
            Data::Bool(on) => (Kind::Switch, Value::Bool(*on)),
            Data::Int(number) if u32::try_from(*number).is_ok() => (Kind::Number, Value::Number(*number as f64)),
            Data::Text(text) => (Kind::Text, Value::String(text.to_string())),
            other => (Kind::Other, Value::String(other.literal())),
        };
        ProjectOption { name, kind, value, what: spec.doc.split_whitespace().collect::<Vec<_>>().join(" ") }
    };
    options.into_iter().map(one).collect()
}

/// Why the project can't be run or built as `project.hor` is now.
pub fn trouble(source: &str) -> Option<Trouble> {
    let unknown = packages::unknown_fields(module(source));
    let Some(first) = unknown.first() else {
        return packages::parse_manifest(module(source)).err().map(|error| told(source, &error));
    };
    let fields = match unknown.len() {
        1 => first.error.message.clone(),
        _ => format!("it has fields that no project has, {}", unknown.iter().map(name_of).collect::<Vec<_>>().join(", ")),
    };
    // Only where the right name is free, or the field would stand there twice.
    let better = unknown.iter().find_map(|field| {
        let near = field.near?;
        let mended = renamed(source, field)?;
        packages::blocks(module(&mended)).is_ok().then(|| (name_of(field), near.to_owned()))
    });
    let place = Trouble { unknown: unknown.iter().map(name_of).collect(), better, ..told(source, &first.error) };
    Some(Trouble { what: fields, ..place })
}

/// Its name behind that of its block, as `run.histroy`.
fn name_of(field: &UnknownField) -> String {
    field.path.join(".")
}

fn renamed(source: &str, field: &UnknownField) -> Option<String> {
    let (before, after) = (source.get(..field.error.start)?, source.get(field.error.end..)?);
    Some(format!("{before}{}{after}", field.near?))
}

/// What to say to somebody who publishes a project without a name. A file with a mistake says nothing here, the check
/// has more to say about it.
pub fn nameless(source: &str) -> Option<String> {
    let error = packages::parse_manifest(module(source)).ok()?.missing("name")?;
    Some(format!("{NAME}: {}", error.message))
}

fn told(source: &str, error: &ManifestError) -> Trouble {
    let before = source.get(..error.start).unwrap_or_default();
    let line = before.rfind('\n').map_or(0, |at| at + 1);
    Trouble {
        what: error.message.clone(),
        unknown: vec![],
        better: None,
        is_locked: false,
        line: before.matches('\n').count(),
        column: before[line..].chars().count(),
    }
}

/// The file with what was changed on the page. A change that the project could not be run with is refused, with the reason.
pub fn put(source: &str, changes: &[Change]) -> Result<String, String> {
    let text = changed(source, changes)?;
    match trouble(&text) {
        // What was wrong before isn't the fault of this change, which may well be the one that mends it.
        Some(new) if trouble(source).is_none() => Err(new.what),
        _ => Ok(text),
    }
}

/// The file with what was changed.
fn changed(source: &str, changes: &[Change]) -> Result<String, String> {
    let mut text = source.to_owned();
    for change in changes {
        let block = match change.place {
            Place::Run => Some("run"),
            Place::Build => Some("build"),
            Place::Project => None,
        };
        let path: Vec<_> = block.into_iter().chain(change.name.split('.')).collect();
        let new = match &change.text {
            Some(value) => with_project_entry(&text, &path, value),
            None => without_project_entry(&text, &path),
        };
        text = new.map_err(first)?;
    }
    Ok(text)
}

/// The file with its unknown fields mended, and what was done in one sentence.
pub fn mended(source: &str, help: Help) -> Result<(String, String), String> {
    let unknown = packages::unknown_fields(module(source));
    let better = trouble(source).and_then(|trouble| trouble.better);
    match help {
        Help::OpenFile => Err("Nothing was changed".to_owned()),
        Help::Rename => {
            let (name, near) = better.ok_or("There is nothing left to rename in project.hor")?;
            let field = unknown.iter().find(|field| name_of(field) == name);
            let text = field.and_then(|field| renamed(source, field)).ok_or("project.hor has changed meanwhile")?;
            Ok((text, format!("{name} is {near} now in project.hor")))
        }
        Help::TakeUnknownOut => {
            if unknown.is_empty() {
                return Err("There is nothing left to take out of project.hor".to_owned());
            }
            let mut text = source.to_owned();
            for field in &unknown {
                let path: Vec<_> = field.path.iter().map(String::as_str).collect();
                text = without_project_entry(&text, &path).map_err(first)?;
            }
            // With their values, for whoever wants one of them back.
            let lines = unknown.iter().map(|field| {
                let line = source.get(field.error.start..).and_then(|rest| rest.lines().next()).unwrap_or_default();
                line.trim().trim_end_matches(',').to_owned()
            });
            Ok((text, format!("Taken out of project.hor: {}", lines.collect::<Vec<_>>().join(", "))))
        }
    }
}

fn first(wrong: Vec<Diagnostic>) -> String {
    wrong.into_iter().next().map_or_else(|| "The file can't be read".to_owned(), |wrong| wrong.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: &str = "project {\n    name: \"Coins\",\n    namespace: Coins,\n    version: 0.1.0,\n    entry: Coins.main,\n\n    options: {\n        /// Opens every door.\n        cheats: false,\n    },\n\n    // Long, for the boss.\n    run: { history: 90s, options: { cheats: true } },\n}\n";

    fn value(source: &str, place: Place, name: &str) -> Value {
        let (rows, _) = read(source, &[]);
        rows.iter().find(|row| row.place == place && *row.name == *name).expect(name).value.clone()
    }

    fn change(place: Place, name: &str, text: Option<&str>) -> Change {
        Change { place, name: name.into(), text: text.map(str::to_owned) }
    }

    #[test]
    fn the_page_shows_what_the_file_says_and_the_usual_values_for_the_rest() {
        let (rows, trouble) = read(PROJECT, &[]);
        assert_eq!(trouble, None);
        assert_eq!(value(PROJECT, Place::Run, "history"), Value::Number(90.0));
        assert_eq!(value(PROJECT, Place::Run, "options.cheats"), Value::Bool(true));
        assert_eq!(value(PROJECT, Place::Build, "options.cheats"), Value::Bool(false));
        assert_eq!(value(PROJECT, Place::Build, "debug"), Value::Bool(false));
        assert_eq!(value(PROJECT, Place::Project, "typing"), Value::String("checked".into()));
        assert!(rows.iter().any(|row| *row.what == *"Opens every door."), "what the project says of its option");
        for row in &rows {
            let known = rows.iter().filter(|other| other.place == row.place && other.name == row.name);
            assert_eq!(known.count(), 1, "{}", row.name);
        }
    }

    #[test]
    fn only_what_was_changed_is_written() {
        let text = changed(PROJECT, &[change(Place::Build, "debug", Some("true")), change(Place::Run, "history", None)]);
        let text = text.expect("written");
        assert_eq!(value(&text, Place::Build, "debug"), Value::Bool(true));
        assert_eq!(value(&text, Place::Run, "history"), Value::Number(30.0));
        assert!(text.contains("// Long, for the boss.") && text.contains("run: { options: { cheats: true } }"), "{text}");
        assert!(!text.contains("deny_warnings") && !text.contains("history_memory"), "{text}");
        let back = changed(&text, &[change(Place::Build, "debug", None), change(Place::Run, "history", Some("90s"))]);
        let back = back.expect("written");
        assert!(!back.contains("build"), "an empty block goes with its last value: {back}");
        assert_eq!(value(&back, Place::Run, "history"), Value::Number(90.0));
        assert_eq!(changed(&back, &[change(Place::Build, "deny_warnings", None)]).as_ref(), Ok(&back), "it wasn't there");
    }

    #[test]
    fn a_value_that_means_nothing_is_shown_with_its_message_and_can_be_changed() {
        let source = PROJECT.replace("90s", "90");
        let (rows, trouble) = read(&source, &[]);
        let row = rows.iter().find(|row| row.place == Place::Run && *row.name == *"history").expect("the row");
        assert_eq!(row.value, Value::String("90".into()));
        assert!(row.wrong.as_deref().is_some_and(|wrong| wrong.contains("30s")), "{:?}", row.wrong);
        let trouble = trouble.expect("it can't be played");
        assert!(!trouble.is_locked && trouble.unknown.is_empty());
        assert_eq!((trouble.line, source.lines().nth(trouble.line)), (12, Some("    run: { history: 90, options: { cheats: true } },")));
        let mended = changed(&source, &[change(Place::Run, "history", Some("60s"))]).expect("written");
        assert_eq!(read(&mended, &[]).1, None);
    }

    #[test]
    fn unknown_fields_are_named_and_mended_only_when_asked() {
        let source = PROJECT.replace("history: 90s", "histroy: 90s").replace("    entry:", "    digest: 5,\n    entry:");
        let trouble = trouble(&source).expect("it can't be played");
        assert_eq!(trouble.unknown, ["digest", "run.histroy"]);
        assert_eq!(trouble.better, Some(("run.histroy".into(), "history".into())));
        assert!(trouble.what.contains("digest, run.histroy"), "{}", trouble.what);

        let (text, said) = mended(&source, Help::Rename).expect("renamed");
        assert_eq!(said, "run.histroy is history now in project.hor");
        assert_eq!(value(&text, Place::Run, "history"), Value::Number(90.0));
        let (text, said) = mended(&text, Help::TakeUnknownOut).expect("taken out");
        assert_eq!((text.as_str(), said.as_str()), (PROJECT, "Taken out of project.hor: digest: 5"));
        assert!(mended(&text, Help::TakeUnknownOut).is_err() && mended(&text, Help::Rename).is_err());
    }

    /// The right name stands there already, so the field is only offered to be taken out.
    #[test]
    fn a_field_is_not_renamed_to_one_that_is_there() {
        let source = PROJECT.replace("history: 90s", "history: 90s, histroy: 10s");
        let trouble = trouble(&source).expect("it can't be played");
        assert_eq!((trouble.better, trouble.unknown.len()), (None, 1));
    }

    #[test]
    fn a_file_with_broken_syntax_shows_the_usual_values_and_nothing_can_be_changed() {
        let source = PROJECT.replace("name: \"Coins\",", "name: ");
        let (rows, trouble) = read(&source, &[]);
        assert!(rows.iter().all(|row| row.is_usual() && !row.is_written));
        assert!(trouble.is_some_and(|trouble| trouble.is_locked && trouble.unknown.is_empty()));
        assert!(changed(&source, &[change(Place::Run, "history", Some("60s"))]).is_err());
    }

    /// Nobody finds out by a build that fails that the page has written nonsense.
    #[test]
    fn a_change_that_breaks_the_project_is_refused_and_one_that_mends_it_is_not() {
        let folder = change(Place::Project, "save_folder", Some("\"a/b\""));
        assert!(put(PROJECT, std::slice::from_ref(&folder)).is_err_and(|why| why.contains("folder")));
        assert!(put(PROJECT, &[change(Place::Project, "save_folder", Some("\"coins\""))]).is_ok());
        let broken = PROJECT.replace("version: 0.1.0", "version: 0.1").replace("90s", "90");
        assert!(put(&broken, &[change(Place::Run, "history", Some("60s"))]).is_ok(), "the version is still to be mended");
    }

    #[test]
    fn a_project_is_what_its_file_says_it_begins_with() {
        assert_eq!(makes(PROJECT), Makes::Program);
        assert_eq!(makes(&PROJECT.replace("entry: Coins.main", "entry_scene: \"scenes/Main.scene.hor\"")), Makes::Game);
        assert_eq!(makes(&PROJECT.replace("    entry: Coins.main,\n", "")), Makes::Code);
        assert_eq!(makes(""), Makes::Code);
    }

    /// The fields that only the old window of Hex has read are neither shown nor touched.
    #[test]
    fn nothing_else_in_the_file_changes() {
        let source = "// Mine.\r\nproject {\r\n    name: \"Yard\", // the name\r\n    namespace: Yard,\r\n    version: 1.0.0,\r\n    typing: checked,\r\n    \
            lints: { unused: deny },\r\n    uses: [fs],\r\n    dependencies: { Shapes: 1.2.0 },\r\n}\r\n\r\nfunc build() { let project = 1; }\r\n";
        assert_eq!(value(source, Place::Project, "uses"), Value::Array(vec![Value::String("fs".into())]));
        assert_eq!(value(source, Place::Project, "dependencies"), Value::Object(vec![("Shapes".into(), Value::String("1.2.0".into()))]));
        let text = put(source, &[change(Place::Project, "typing", Some("strict")), change(Place::Project, "uses", Some("[fs, net]"))]);
        assert_eq!(text.as_deref(), Ok(source.replace("typing: checked", "typing: strict").replace("[fs]", "[fs, net]").as_str()));
    }
}
