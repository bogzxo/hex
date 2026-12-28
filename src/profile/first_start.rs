//! The first start of Hex takes along what an earlier Hex kept: settings, keys, open files, notes, extensions and tools.
//!
//! Everything is copied. The old folder stays as it was, so an earlier Hex goes on working beside this one, and whatever a disk
//! that is full or a file that is in use keeps from being copied is still there.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::settings::{SESSION_FILE, SETTINGS_FILE};

/// Says in the new folder where its files came from. While it isn't there, nothing has been taken along yet.
pub(super) const NOTE: &str = "copied_from_hex.txt";
/// The next start would find these, so they are copied last.
const LAST: [&str; 2] = [SESSION_FILE, SETTINGS_FILE];
/// They belong to a window that is open.
const NOT_TAKEN: [&str; 2] = ["instance.json", "hex_session.lock"];
/// Settings and lists are smaller. What is larger is copied as it is.
const LARGEST_LIST: u64 = 4 * 1024 * 1024;

/// What became of it.
#[derive(Debug, PartialEq)]
pub(super) enum Taken {
    /// There is no earlier folder, or this isn't the first start.
    Nothing,
    /// All but these files, each with the reason.
    AllBut(Vec<String>),
    /// The new folder can't hold it.
    Failed(String),
}

/// Copies `from`, the folder of an earlier Hex, to `to`, unless Hex has files of its own there.
pub(super) fn take_along(from: &Path, to: &Path) -> Taken {
    let has_begun = || to.join(NOTE).exists() || LAST.iter().any(|name| to.join(name).exists());
    if !from.is_dir() || has_begun() {
        return Taken::Nothing;
    }
    let mut left = Vec::new();
    let copied = fs::create_dir_all(to).and_then(|()| {
        // Two windows can be started at once. The second waits here, and then finds everything done.
        let turn = fs::File::create(to.join("first_start.lock"))?;
        turn.lock()?;
        if has_begun() {
            return Ok(false);
        }
        copy_folder(from, to, &mut |file, target| copy_list(file, target, from, to), &mut left)?;
        let note = format!(
            "The settings of an earlier Hex in {} were copied here when this one started for the first time.\nThat folder is as it was. Hex doesn't read it any more.\n",
            from.display()
        );
        fs::write(to.join(NOTE), note)?;
        Ok(true)
    });
    match copied {
        Ok(true) => Taken::AllBut(left),
        Ok(false) => Taken::Nothing,
        Err(why) => Taken::Failed(why.to_string()),
    }
}

/// Copies a folder. The files right in it go through `copy`, those further down are copied as they are.
fn copy_folder(
    from: &Path,
    to: &Path,
    copy: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
    left: &mut Vec<String>,
) -> io::Result<()> {
    fs::create_dir_all(to)?;
    let mut entries: Vec<PathBuf> = fs::read_dir(from)?.flatten().map(|entry| entry.path()).collect();
    let is_last = |path: &Path| LAST.iter().position(|name| path.file_name().is_some_and(|own| own == *name));
    entries.sort_by_key(|path| (is_last(path).map_or(0, |at| at + 1), path.clone()));
    for path in entries {
        let Some(name) = path.file_name() else { continue };
        let target = to.join(name);
        // A link leads somewhere else, which stays where it is.
        let kind = fs::symlink_metadata(&path).map(|about| about.file_type());
        let result = match kind {
            _ if NOT_TAKEN.iter().any(|own| name == *own) => Ok(()),
            Ok(kind) if kind.is_dir() => copy_folder(&path, &target, &mut |file, to| fs::copy(file, to).map(|_| ()), left),
            Ok(kind) if kind.is_file() && !target.exists() => copy(&path, &target),
            Ok(_) => Ok(()),
            Err(why) => Err(why),
        };
        match result {
            Err(why) if matches!(why.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded) => {
                let _ = fs::remove_file(&target);
                return Err(why);
            }
            Err(why) => left.push(format!("{}: {why}", path.display())),
            Ok(()) => {}
        }
    }
    Ok(())
}

/// Copies a file of the folder itself. The open files, the trusted extensions and the like can name others in the old folder,
/// and mean the new one from now on.
fn copy_list(file: &Path, target: &Path, from: &Path, to: &Path) -> io::Result<()> {
    let is_list = file.extension().is_some_and(|kind| ["hor", "json", "txt", "tsv"].iter().any(|own| kind == *own))
        && fs::metadata(file)?.len() <= LARGEST_LIST;
    match fs::read_to_string(file) {
        Ok(text) if is_list => fs::write(target, with_new_places(&text, from, to)),
        _ => fs::copy(file, target).map(|_| ()),
    }
}

fn with_new_places(text: &str, from: &Path, to: &Path) -> String {
    let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
    // As it is, as it is written in quotes, and with the slashes of the other systems.
    let spelled: [fn(&str) -> String; 3] = [str::to_owned, |path| path.replace('\\', "\\\\"), |path| path.replace('\\', "/")];
    let mut text = text.to_owned();
    for spell in spelled {
        let (old, new) = (spell(&from), spell(&to));
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some((before, after)) = rest.split_once(old.as_str()) {
            // A folder whose name only begins like it is another one.
            let is_whole = !after.starts_with(|next: char| next.is_alphanumeric() || matches!(next, '_' | '-' | '.' | ' '));
            out.push_str(before);
            out.push_str(if is_whole { &new } else { &old });
            rest = after;
        }
        out.push_str(rest);
        text = out;
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let folder = tempfile::tempdir().expect("a folder");
        let (from, to) = (folder.path().join("HexRust"), folder.path().join("HexRS"));
        fs::create_dir_all(from.join("backups")).expect("a folder");
        for (name, text) in [
            (SETTINGS_FILE, "let settings = { font_size: 15 };\n"),
            ("backups/1.txt", "// text that was never saved"),
            ("instance.json", "{}"),
            ("hex_session.lock", ""),
        ] {
            fs::write(from.join(name), text).expect("a file");
        }
        (folder, from, to)
    }

    fn read(folder: &Path, name: &str) -> Option<String> {
        fs::read_to_string(folder.join(name)).ok()
    }

    #[test]
    fn everything_is_in_the_new_folder_and_the_old_one_is_as_it_was() {
        let (_folder, from, to) = folders();
        assert_eq!(take_along(&from, &to), Taken::AllBut(Vec::new()));
        for name in [SETTINGS_FILE, "backups/1.txt"] {
            assert_eq!(read(&to, name), read(&from, name), "{name}");
            assert!(read(&from, name).is_some(), "{name}");
        }
        assert_eq!(read(&to, "instance.json"), None, "it belongs to a window that is open");
        assert!(read(&to, NOTE).expect("a note").contains(&*from.to_string_lossy()));
    }

    #[test]
    fn it_happens_once_and_never_over_files_of_the_new_one() {
        let (_folder, from, to) = folders();
        take_along(&from, &to);
        fs::write(to.join(SETTINGS_FILE), "let settings = { font_size: 20 };\n").expect("a file");
        fs::write(from.join("later.txt"), "").expect("a file");
        assert_eq!(take_along(&from, &to), Taken::Nothing);
        assert_eq!(read(&to, SETTINGS_FILE).as_deref(), Some("let settings = { font_size: 20 };\n"));
        assert_eq!(read(&to, "later.txt"), None);
    }

    #[test]
    fn somebody_who_never_had_hex_starts_with_an_empty_folder() {
        let (folder, _, to) = folders();
        assert_eq!(take_along(&folder.path().join("nowhere"), &to), Taken::Nothing);
        assert!(!to.exists());
    }

    /// An installer may have put modules there before.
    #[test]
    fn a_new_folder_without_settings_is_filled_up() {
        let (_folder, from, to) = folders();
        fs::create_dir_all(to.join("modules")).expect("a folder");
        fs::write(to.join("modules/list.txt"), "new").expect("a file");
        fs::create_dir_all(from.join("modules")).expect("a folder");
        fs::write(from.join("modules/list.txt"), "old").expect("a file");
        assert_eq!(take_along(&from, &to), Taken::AllBut(Vec::new()));
        assert_eq!(read(&to, "modules/list.txt").as_deref(), Some("new"));
        assert!(read(&to, SETTINGS_FILE).is_some());
    }

    #[test]
    fn a_path_into_the_old_folder_leads_into_the_new_one() {
        let (from, to) = (Path::new(r"C:\Users\a\HexRust"), Path::new(r"C:\Users\a\HexRS"));
        for (before, after) in [
            (r#"open: ["C:\\Users\\a\\HexRust\\notes\\quick_note.md"]"#, r#"open: ["C:\\Users\\a\\HexRS\\notes\\quick_note.md"]"#),
            (r"C:\Users\a\HexRust\guides", r"C:\Users\a\HexRS\guides"),
            ("C:/Users/a/HexRust/extensions/moves", "C:/Users/a/HexRS/extensions/moves"),
            (r"C:\Users\a\HexRust", r"C:\Users\a\HexRS"),
            (r"C:\Users\a\HexRust2\project", r"C:\Users\a\HexRust2\project"),
            (r"D:\HexRust\project", r"D:\HexRust\project"),
        ] {
            assert_eq!(with_new_places(before, from, to), after);
        }
    }
}
