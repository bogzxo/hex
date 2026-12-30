//! Who made what in a module with works of others, for `hexrs-pack`. The module has a file `credits.json`, and a release is refused as
//! long as one of its files has no entry there, or one whose license isn't clear.
//!
//! ```json
//! {
//!   "about": "Who made the files in this folder",
//!   "works": [
//!     { "name": "Wool sweater", "files": ["wool_sweater"], "by": "Somebody", "license": "CC0-1.0",
//!       "source": "https://example.org/wool_sweater", "read": "2026-12-30", "changes": "New material, 3 LODs" },
//!     { "name": "Scarf", "files": ["scarf"], "by": "Horizon", "license": "CC0-1.0", "ours": true }
//!   ]
//! }
//! ```
//!
//! `files` names files and folders from the folder of `credits.json` on. The most exact name counts, so that one file in a folder can
//! have another author. A file that was made from two works stands in both entries.

use std::fs;
use std::io;
use std::path::Path;

use serde::Deserialize;

use crate::make::Item;
use crate::names::Name;
use crate::release::{at, is_day, refused};

/// The name of the file.
pub const CREDITS: &str = "credits.json";

/// The licenses that a module may have, and whether each asks for the author's name and for its text beside the work.
const LICENSES: [(&str, bool); 4] = [("CC0-1.0", false), ("CC-BY-4.0", true), ("CC-BY-3.0", true), ("MIT", true)];

/// So many files without an entry are named, and the rest is counted.
const NAMED: usize = 8;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credits {
    #[serde(rename = "about")]
    _about: String,
    works: Vec<Work>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Work {
    name: String,
    files: Vec<Name>,
    by: String,
    license: String,
    /// The file with the text of the license.
    text: Option<Name>,
    /// The page with the license.
    source: Option<String>,
    /// The day on which somebody read that page.
    read: Option<String>,
    /// What was changed.
    #[serde(default)]
    changes: String,
    /// Made for Horizon and Hex, so that there is no page.
    #[serde(default)]
    ours: bool,
}

impl Work {
    /// What is wrong with it. `has` knows the files of the module and `notices` is `THIRD_PARTY.md`.
    fn fault(&self, has: impl Fn(&str) -> bool, notices: Option<&str>) -> Option<String> {
        let Some((_, asks)) = LICENSES.iter().find(|(license, _)| *license == self.license) else {
            return Some(format!("has the license {:?}, which a module can't have", self.license));
        };
        if self.name.trim().is_empty() || self.by.trim().is_empty() || self.files.is_empty() {
            return Some("needs a name, an author and files".into());
        }
        if let Some(text) = self.text.as_ref().filter(|text| !has(text.as_str())) {
            return Some(format!("names {text} for its license, which isn't there"));
        }
        if *asks && self.text.is_none() {
            return Some(format!("is under {} and needs the file with its text", self.license));
        }
        let source = match (&self.source, &self.read) {
            (None, None) if self.ours => return None,
            (Some(source), Some(read)) if !self.ours && source.starts_with("https://") && is_day(read) => source,
            _ if self.ours => return Some("is ours and can't have a source".into()),
            _ => return Some("needs the https page with its license and the day on which that was read".into()),
        };
        if *asks && self.changes.trim().is_empty() {
            return Some(format!("is under {} and has to say what was changed, or that nothing was", self.license));
        }
        let is_named = |notices: &str| notices.contains(&self.by) && notices.contains(source.as_str());
        (*asks && !notices.is_none_or(is_named)).then(|| format!("is under {} and its author and page aren't in THIRD_PARTY.md", self.license))
    }

    fn names(&self, file: &str) -> bool {
        self.files.iter().any(|own| file.strip_prefix(own.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
    }
}

/// Looks for an entry for every file of a module. `credits` is the place of the file in the module, and `notices` is what
/// `THIRD_PARTY.md` says, if somebody wants to know whether the authors stand there too.
pub(crate) fn check(credits: &Name, items: &[Item], notices: Option<&str>) -> io::Result<()> {
    let Some(file) = items.iter().find(|item| item.name == *credits) else {
        return refused(format!("{credits} isn't in its module"));
    };
    let folder = credits.as_str().rsplit_once('/').map_or("", |(folder, _)| folder);
    let inside = |name: &'_ str| -> Option<String> { if folder.is_empty() { Some(name.into()) } else { name.strip_prefix(folder)?.strip_prefix('/').map(Into::into) } };
    let bad = |why: String| refused(format!("{credits}: {why}"));
    let mut files = Vec::new();
    for item in items {
        match inside(item.name.as_str()) {
            Some(name) => files.push(name),
            None => return bad(format!("{} lies outside of its folder", item.name)),
        }
    }
    let Credits { works, .. } = serde_json::from_slice(&at(&file.from, fs::read(&file.from))?).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{credits}: {error}")))?;
    for work in &works {
        if let Some(fault) = work.fault(|text| files.iter().any(|file| file == text), notices) {
            return bad(format!("{:?} {fault}", work.name));
        }
        // An entry for something that is gone, or a name with a mistake in it.
        for name in &work.files {
            if !files.iter().any(|file| file == name.as_str() || file.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with('/'))) {
                return bad(format!("{:?} names {name}, which isn't there", work.name));
            }
        }
    }
    let speaks_for_itself = |file: &str| file == CREDITS || works.iter().any(|work| work.text.as_ref().is_some_and(|text| text.as_str() == file));
    let without: Vec<_> = files.iter().filter(|file| !speaks_for_itself(file) && !works.iter().any(|work| work.names(file))).map(String::as_str).collect();
    if without.is_empty() {
        return Ok(());
    }
    let more = without.len().saturating_sub(NAMED);
    let more = if more == 0 { String::new() } else { format!(" and {more} more") };
    bad(format!("no entry for {}{more}", without[..without.len().min(NAMED)].join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn check_work(work: Value, files: &[&str], notices: Option<&str>) -> io::Result<()> {
        let folder = tempfile::tempdir()?;
        let part = Name::new(CREDITS).or_else(refused)?;
        let item = |file: &str| -> io::Result<Item> {
            let name = Name::new(file).or_else(refused)?;
            let from = name.under(folder.path());
            fs::create_dir_all(from.parent().unwrap())?;
            fs::write(&from, "")?;
            Ok(Item { name, from, top: false, run: false })
        };
        let items = std::iter::once(CREDITS).chain(files.iter().copied()).map(item).collect::<io::Result<Vec<_>>>()?;
        fs::write(part.under(folder.path()), serde_json::to_vec(&json!({ "about": "Example", "works": [work] }))?)?;
        check(&part, &items, notices)
    }

    fn scarf() -> Value {
        json!({ "name": "Scarf", "files": ["scarf"], "by": "Hex", "license": "CC0-1.0", "ours": true })
    }

    #[test]
    fn credits_cover_files_below_the_named_garment() {
        check_work(scarf(), &["scarf/shape.glb", "scarf/thumbnail.png"], None).unwrap();
        let error = check_work(scarf(), &["scarf/shape.glb", "hat/shape.glb"], None).unwrap_err();
        assert!(error.to_string().contains("no entry for hat/shape.glb"));
    }

    #[test]
    fn an_unversioned_attribution_license_is_refused() {
        let mut work = scarf();
        work["license"] = json!("CC-BY");
        let error = check_work(work, &["scarf/shape.glb"], None).unwrap_err();
        assert!(error.to_string().contains("which a module can't have"));
    }

    #[test]
    fn attribution_needs_its_terms_and_the_author_in_the_release_notices() {
        let mut work = json!({
            "name": "Scarf", "files": ["scarf"], "by": "A. Maker", "license": "CC-BY-4.0",
            "text": "scarf/license.txt", "source": "https://example.org/scarf", "read": "2026-12-30", "changes": "A new material",
        });
        let files = &["scarf/shape.glb", "scarf/license.txt"];
        let notices = Some("A. Maker https://example.org/scarf");
        check_work(work.clone(), files, notices).unwrap();
        let error = check_work(work.clone(), files, Some("Another author")).unwrap_err();
        assert!(error.to_string().contains("aren't in THIRD_PARTY.md"));
        work.as_object_mut().unwrap().remove("text");
        let error = check_work(work, files, notices).unwrap_err();
        assert!(error.to_string().contains("needs the file with its text"));
    }

    #[test]
    fn credits_cannot_name_a_file_that_left_the_module() {
        let mut work = scarf();
        work["files"] = json!(["scarf", "coat"]);
        let error = check_work(work, &["scarf/shape.glb"], None).unwrap_err();
        assert!(error.to_string().contains("names coat, which isn't there"));
    }
}
