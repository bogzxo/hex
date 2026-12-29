//! What this computer offers the settings that name a font or a shell.
//!
//! The font and the shell are picked from what there is, as a name that was typed wrong was no font at all or a tab of nothing.
//!
//! * Fonts are the ones that come with Hex first and then every family that is installed, the monospaced ones before the others
//!   where it is for code. A terminal gets no others, as its cells are all equally wide.
//! * Profiles are `horizon_terminal::profiles` discovery: PowerShell, Windows PowerShell, cmd,
//!   Git Bash and every WSL distribution on Windows (`wsl -l -q` is asked),
//!   `$SHELL`, bash, zsh and fish elsewhere.
//!
//! Nothing here runs until [`host_choices`] is called, which a shown Settings window does (never a
//! `Default` impl or a constructor); [`known_choices`] only reports what was found.
//! Read only: no font or shell is opened, started or changed.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use horizon_graphics::Font;
use horizon_terminal::profiles::{ProfileCache, ProfileKind, WslAnswer, machine};

use crate::theme::CodeFont;

/// The fonts for code that come with Hex, the usual one first.
pub const BUNDLED_FONTS: [CodeFont; 3] = [CodeFont::Hack, CodeFont::CascadiaMono, CodeFont::Inter];

/// A font that is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFont {
    /// The family name the file says (`Consolas`), what a settings file keeps.
    pub family: String,
    /// The regular file of the family.
    pub path: PathBuf,
    /// Every letter is as wide as the others.
    pub is_monospaced: bool,
}

/// A shell a new terminal tab can open with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellChoice {
    /// What a settings file keeps (`pwsh`, `wsl:Ubuntu`).
    pub id: String,
    /// What the dropdown says (`PowerShell`, `Ubuntu`).
    pub name: String,
}

/// What was found so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostChoices {
    pub system_fonts: Vec<SystemFont>,
    pub shells: Vec<ShellChoice>,
    /// Nothing more comes in.
    pub is_complete: bool,
}

static FOUND: OnceLock<Arc<Mutex<HostChoices>>> = OnceLock::new();

/// What the machine offers, as far as it is known. The first call looks for the fonts and the shells on a thread, as the disk and
/// `wsl.exe` take their time, and answers with nothing. Later calls have what came in meanwhile.
pub fn host_choices() -> HostChoices {
    let found = FOUND.get_or_init(|| {
        let found = Arc::new(Mutex::new(HostChoices::default()));
        let slot = Arc::clone(&found);
        std::thread::spawn(move || {
            let wsl = cfg!(windows).then(machine::WslPrefetch::start);
            let mut cache = ProfileCache::new();
            let shells = shells_of(&machine::discover(&mut cache, wsl.as_ref()));
            tell(&slot, |found| found.shells = shells);
            let system_fonts = scan_system_fonts(&font_folders());
            tell(&slot, |found| found.system_fonts = system_fonts);
            // It is asked with a time limit, so this ends.
            while wsl.as_ref().is_some_and(|wsl| wsl.answer() == WslAnswer::Pending) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let shells = shells_of(&machine::discover(&mut cache, wsl.as_ref()));
            tell(&slot, |found| {
                found.shells = shells;
                found.is_complete = true;
            });
        });
        found
    });
    found.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn tell(slot: &Mutex<HostChoices>, change: impl FnOnce(&mut HostChoices)) {
    change(&mut slot.lock().unwrap_or_else(PoisonError::into_inner));
}

/// What was found so far, without looking: nothing before [`host_choices`] was first called. Never
/// reads the disk, asks the environment or starts a thread, so building a window with it is as
/// inert as building one without.
pub fn known_choices() -> HostChoices {
    FOUND.get().map(|found| found.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap_or_default()
}

/// A font that is installed, by the name of its family in any case: as it is, and with the usual font for code behind it, which
/// has the signs it lacks. `None` for a family that isn't there. It is read the first time somebody asks for it.
pub fn installed_font(family: &str) -> Option<InstalledFont> {
    static READ: Mutex<Vec<(String, Option<InstalledFont>)>> = Mutex::new(Vec::new());
    let family = family.trim();
    if family.is_empty() {
        return None;
    }
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, font)) = read.iter().find(|(of, _)| of.eq_ignore_ascii_case(family)) {
        return font.clone();
    }
    let known = known_choices().system_fonts.into_iter().find(|font| font.family.eq_ignore_ascii_case(family));
    let file = known.map(|font| font.path).or_else(|| font_file(family, &font_folders()));
    let font = file.and_then(|file| Font::from_bytes(std::fs::read(file).ok()?).ok()).map(|own| {
        let for_code = own.with_fallback(&Font::mono());
        InstalledFont { own, for_code }
    });
    read.push((family.to_owned(), font.clone()));
    font
}

/// See [`installed_font`].
#[derive(Clone)]
pub struct InstalledFont {
    pub own: Font,
    pub for_code: Font,
}

/// The regular file of a family, without reading what all the others are: a file is nearly always called like its family, so those
/// come first.
fn font_file(family: &str, folders: &[PathBuf]) -> Option<PathBuf> {
    let letters = |name: &str| name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect::<String>();
    let wanted = letters(family);
    let mut files = Vec::new();
    folders.iter().for_each(|folder| collect_font_files(folder, 0, &mut files));
    let likeness = |file: &Path| {
        let name = letters(&file.file_stem().unwrap_or_default().to_string_lossy());
        wanted.bytes().zip(name.bytes()).take_while(|(a, b)| a == b).count()
    };
    files.sort_by_cached_key(|file| (std::cmp::Reverse(likeness(file)), file_len(file)));
    let mut best: Option<(u32, PathBuf)> = None;
    for path in files {
        // The other weights of a family are called like it too, so none is among files with other names.
        if best.is_some() && likeness(&path) < wanted.len().min(3) {
            break;
        }
        let Some(facts) = std::fs::File::open(&path).ok().and_then(|mut file| read_font_facts(&mut file)) else { continue };
        if !facts.family.eq_ignore_ascii_case(family) {
            continue;
        }
        let far = facts.far_from_regular;
        if best.as_ref().is_none_or(|(least, _)| far < *least) {
            best = Some((far, path));
        }
        if far == 0 {
            break;
        }
    }
    best.map(|(_, path)| path)
}

/// The shells as the dropdown lists them, none twice.
fn shells_of(profiles: &[horizon_terminal::profiles::TerminalProfile]) -> Vec<ShellChoice> {
    let mut seen = BTreeSet::new();
    let mut shells = Vec::new();
    for profile in profiles {
        if profile.kind != ProfileKind::Shell
            || profile.id.is_empty()
            || !seen.insert(profile.id.to_ascii_lowercase())
        {
            continue;
        }
        shells.push(ShellChoice {
            id: profile.id.clone(),
            name: if profile.name.is_empty() {
                profile.id.clone()
            } else {
                profile.name.clone()
            },
        });
    }
    shells
}

/// The values and the words of the `font` row: empty for the skin's font, the bundled families,
/// the installed fixed pitch ones, and the one set now on the end when it is none of them (a
/// font that was uninstalled still shows as what the file says).
#[must_use]
pub fn font_choices(current: &str, choices: &HostChoices) -> (Vec<String>, Vec<String>) {
    let mut values = vec![String::new()];
    let mut labels = vec!["As Code".to_owned()];
    for font in BUNDLED_FONTS {
        values.push(font.key().to_owned());
        labels.push(font.display_name().to_owned());
    }
    add_installed(&mut values, &mut labels, choices.system_fonts.iter().filter(|font| font.is_monospaced));
    add_current(&mut values, &mut labels, current);
    (values, labels)
}

fn add_installed<'a>(values: &mut Vec<String>, labels: &mut Vec<String>, fonts: impl Iterator<Item = &'a SystemFont>) {
    // A family that comes with Hex is there already.
    for font in fonts.filter(|font| CodeFont::shipped(&font.family).is_none()) {
        values.push(font.family.clone());
        labels.push(font.family.clone());
    }
}

/// What is set now stays in the list, also when it isn't there any more.
fn add_current(values: &mut Vec<String>, labels: &mut Vec<String>, current: &str) {
    if !current.is_empty() && !values.iter().any(|value| value.eq_ignore_ascii_case(current)) {
        values.push(current.to_owned());
        labels.push(format!("{current} (not installed)"));
    }
}

/// The values and the words of the `profile` row: empty for the first shell found, then the
/// shells there are, each by its name, and the one set now on the end when it is none of them (a
/// WSL distribution that is gone).
#[must_use]
pub fn profile_choices(current: &str, choices: &HostChoices) -> (Vec<String>, Vec<String>) {
    let mut values = vec![String::new()];
    let mut labels = vec!["Automatic".to_owned()];
    for shell in &choices.shells {
        values.push(shell.id.clone());
        labels.push(shell.name.clone());
    }
    if !current.is_empty() && !values.iter().any(|v| v == current) {
        values.push(current.to_owned());
        labels.push(current.to_owned());
    }
    (values, labels)
}

/// The values and the words of the font for code: those that come with Hex, then what is installed, the monospaced ones first.
#[must_use]
pub fn code_font_choices(current: &str, choices: &HostChoices) -> (Vec<String>, Vec<String>) {
    let mut values: Vec<_> = BUNDLED_FONTS.iter().map(|font| font.key().to_owned()).collect();
    let mut labels: Vec<_> = BUNDLED_FONTS.iter().map(|font| font.display_name().to_owned()).collect();
    for is_monospaced in [true, false] {
        add_installed(&mut values, &mut labels, choices.system_fonts.iter().filter(|font| font.is_monospaced == is_monospaced));
    }
    // A name in a file is written in more than one way.
    if CodeFont::shipped(current).is_none() {
        add_current(&mut values, &mut labels, current);
    }
    (values, labels)
}

/// The same of the font for everything else. The one that comes with Hex has no name in the file.
#[must_use]
pub fn interface_font_choices(current: &str, choices: &HostChoices) -> (Vec<String>, Vec<String>) {
    let (mut values, mut labels) = (vec![String::new()], vec!["Inter".to_owned()]);
    let installed = choices.system_fonts.iter().filter(|font| !font.is_monospaced && font.family != "Inter");
    for font in installed {
        values.push(font.family.clone());
        labels.push(font.family.clone());
    }
    add_current(&mut values, &mut labels, current);
    (values, labels)
}

// ---- Installed fonts ---------------------------------------------------------------------------

/// The folders the operating system keeps its fonts in.
fn font_folders() -> Vec<PathBuf> {
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let mut folders = Vec::new();
    if cfg!(windows) {
        let windows = env("SystemRoot")
            .or_else(|| env("windir"))
            .unwrap_or_else(|| r"C:\Windows".to_owned());
        folders.push(PathBuf::from(windows).join("Fonts"));
        if let Some(local) = env("LOCALAPPDATA") {
            folders.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
        }
    } else if cfg!(target_os = "macos") {
        folders.push(PathBuf::from("/System/Library/Fonts"));
        folders.push(PathBuf::from("/Library/Fonts"));
        if let Some(home) = env("HOME") {
            folders.push(PathBuf::from(home).join("Library/Fonts"));
        }
    } else {
        folders.push(PathBuf::from("/usr/share/fonts"));
        folders.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = env("HOME") {
            folders.push(PathBuf::from(&home).join(".fonts"));
            folders.push(PathBuf::from(home).join(".local/share/fonts"));
        }
    }
    folders
}

/// The most font files looked at, so a machine with a font collection is not read for long.
const MOST_FILES: usize = 6000;
/// How deep the folders are walked (Linux keeps families in `truetype/<family>/`).
const MOST_DEPTH: usize = 4;

/// Every family of the `.ttf` and `.otf` files under `folders` that can write English, by name.
#[must_use]
pub fn scan_system_fonts(folders: &[PathBuf]) -> Vec<SystemFont> {
    let mut files = Vec::new();
    for folder in folders {
        collect_font_files(folder, 0, &mut files);
        if files.len() >= MOST_FILES {
            break;
        }
    }

    let mut found: BTreeMap<String, ((u32, usize), SystemFont)> = BTreeMap::new();
    for path in files {
        let Some(facts) = std::fs::File::open(&path).ok().and_then(|mut file| read_font_facts(&mut file)) else {
            continue;
        };
        if !facts.has_latin || facts.family.is_empty() || facts.family.starts_with('@') {
            continue;
        }
        // Of files that are equally regular the one with the shortest name (`consola.ttf` over `consolab.ttf`).
        let rank = (facts.far_from_regular, file_len(&path));
        let key = facts.family.to_lowercase();
        if found.get(&key).is_none_or(|(best, _)| rank < *best) {
            found.insert(key, (rank, SystemFont { family: facts.family, path, is_monospaced: facts.fixed_pitch }));
        }
    }
    found.into_values().map(|(_, font)| font).collect()
}

fn file_len(path: &Path) -> usize {
    path.file_name().map_or(usize::MAX, |n| n.len())
}

fn collect_font_files(folder: &Path, depth: usize, into: &mut Vec<PathBuf>) {
    if depth > MOST_DEPTH || into.len() >= MOST_FILES {
        return;
    }
    let Ok(read) = std::fs::read_dir(folder) else {
        return;
    };
    for item in read.flatten() {
        let path = item.path();
        let Ok(kind) = item.file_type() else {
            continue;
        };
        // A link is not followed: a folder of fonts never leads out of itself.
        if kind.is_dir() {
            collect_font_files(&path, depth + 1, into);
        } else if kind.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"))
        {
            into.push(path);
            if into.len() >= MOST_FILES {
                return;
            }
        }
    }
}

/// What a font file says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFacts {
    pub family: String,
    pub fixed_pitch: bool,
    /// It has the letters of English, which a font of signs has not.
    pub has_latin: bool,
    /// 0 for the regular one of a family, and more the bolder, lighter or more slanted it is.
    pub far_from_regular: u32,
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The family name (`name` table, typographic family before the plain one) and whether the font is
/// fixed pitch (`post.isFixedPitch`) of a TrueType or OpenType file. `None` for anything else
/// (a collection, a damaged file). Reads the table directory and two tables, never the glyphs.
pub fn read_font_facts<R: Read + Seek>(source: &mut R) -> Option<FontFacts> {
    let mut head = [0u8; 12];
    source.read_exact(&mut head).ok()?;
    let magic = be32(&head, 0)?;
    // 0x00010000 TrueType, `OTTO` CFF, `true` Apple.
    if !matches!(magic, 0x0001_0000 | 0x4F54_544F | 0x7472_7565) {
        return None;
    }
    let tables = usize::from(be16(&head, 4)?);
    if tables == 0 || tables > 128 {
        return None;
    }
    let mut directory = vec![0u8; tables * 16];
    source.read_exact(&mut directory).ok()?;

    let find = |tag: &[u8; 4]| -> Option<(u64, usize)> {
        (0..tables).find_map(|i| {
            let at = i * 16;
            (directory.get(at..at + 4)? == tag)
                .then(|| Some((u64::from(be32(&directory, at + 8)?), be32(&directory, at + 12)? as usize)))
                .flatten()
        })
    };

    let (post_at, post_len) = find(b"post")?;
    if post_len < 16 {
        return None;
    }
    source.seek(SeekFrom::Start(post_at + 12)).ok()?;
    let mut pitch = [0u8; 4];
    source.read_exact(&mut pitch).ok()?;
    let fixed_pitch = u32::from_be_bytes(pitch) != 0;

    let (name_at, name_len) = find(b"name")?;
    let name_len = name_len.min(64 * 1024);
    source.seek(SeekFrom::Start(name_at)).ok()?;
    let mut name = vec![0u8; name_len];
    source.read_exact(&mut name).ok()?;
    let family = family_name(&name)?;

    // What isn't said there counts as usual.
    let (mut has_latin, mut far_from_regular) = (true, 0);
    if let Some((at, len)) = find(b"OS/2") {
        let mut about = vec![0u8; len.min(96)];
        source.seek(SeekFrom::Start(at)).ok()?;
        source.read_exact(&mut about).ok()?;
        const REGULAR: u16 = 400;
        const SLANTED: u32 = 1000;
        let weight = be16(&about, 4).filter(|weight| *weight > 0).unwrap_or(REGULAR);
        let is_slanted = be16(&about, 62).is_some_and(|style| style & 1 != 0);
        far_from_regular = u32::from(weight.abs_diff(REGULAR)) + if is_slanted { SLANTED } else { 0 };
        has_latin = be16(&about, 0) == Some(0) || be32(&about, 78).is_none_or(|pages| pages & 1 != 0);
    }

    Some(FontFacts { family, fixed_pitch, has_latin, far_from_regular })
}

/// The best family name of a `name` table: the typographic family (id 16) over the plain one
/// (id 1), a Windows or Unicode entry over a Macintosh one, English over the rest.
fn family_name(table: &[u8]) -> Option<String> {
    let count = usize::from(be16(table, 2)?);
    let strings = usize::from(be16(table, 4)?);
    let mut best: Option<(u32, String)> = None;
    for i in 0..count {
        let at = 6 + i * 12;
        let platform = be16(table, at)?;
        let language = be16(table, at + 4)?;
        let id = be16(table, at + 6)?;
        let length = usize::from(be16(table, at + 8)?);
        let offset = usize::from(be16(table, at + 10)?);
        if id != 1 && id != 16 {
            continue;
        }
        let raw = table.get(strings + offset..strings + offset + length)?;
        let text = match platform {
            0 | 3 => {
                let units: Vec<u16> = raw
                    .chunks_exact(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            }
            1 => raw.iter().map(|b| char::from(*b)).collect(),
            _ => continue,
        };
        let text = text.trim().to_owned();
        if text.is_empty() {
            continue;
        }
        let score = u32::from(id == 16) * 4
            + u32::from(platform == 3 || platform == 0) * 2
            + u32::from(platform == 1 || language == 0x0409);
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, text));
        }
    }
    best.map(|(_, text)| text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A tiny TrueType file with a `post`, a `name` and an `OS/2` table.
    fn font(family: &str, fixed: bool) -> Vec<u8> {
        font_of(family, fixed, 400, false)
    }

    fn font_of(family: &str, fixed: bool, weight: u16, is_slanted: bool) -> Vec<u8> {
        let utf16: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let mut name = Vec::new();
        name.extend([0, 0]); // format
        name.extend(1u16.to_be_bytes()); // count
        name.extend(18u16.to_be_bytes()); // string offset (6 + 12)
        for v in [3u16, 1, 0x0409, 1, utf16.len() as u16, 0] {
            name.extend(v.to_be_bytes());
        }
        name.extend(&utf16);

        let post = {
            let mut p = vec![0u8; 32];
            p[12..16].copy_from_slice(&u32::from(fixed).to_be_bytes());
            p
        };

        let about = {
            let mut about = vec![0u8; 96];
            about[1] = 4;
            about[4..6].copy_from_slice(&weight.to_be_bytes());
            about[63] = u8::from(is_slanted);
            about[81] = 1;
            about
        };

        let directory_end = 12 + 3 * 16;
        let post_at = directory_end;
        let name_at = post_at + post.len();
        let about_at = name_at + name.len();
        let mut out = Vec::new();
        out.extend(0x0001_0000u32.to_be_bytes());
        out.extend(3u16.to_be_bytes());
        out.extend([0u8; 6]);
        for (tag, at, len) in [(b"post", post_at, post.len()), (b"name", name_at, name.len()), (b"OS/2", about_at, about.len())] {
            out.extend(tag);
            out.extend(0u32.to_be_bytes());
            out.extend((at as u32).to_be_bytes());
            out.extend((len as u32).to_be_bytes());
        }
        out.extend(&post);
        out.extend(&name);
        out.extend(&about);
        out
    }

    #[test]
    fn a_family_is_found_by_its_regular_file_whatever_the_files_are_called() {
        let folder = std::env::temp_dir().join(format!("hex_fonts_{}", std::process::id()));
        std::fs::create_dir_all(folder.join("more")).expect("a folder");
        for (file, family, weight, is_slanted) in [
            ("Fine-Bold.ttf", "Fine Mono", 700, false),
            ("Fine-Italic.ttf", "Fine Mono", 400, true),
            ("Fine-Regular.ttf", "Fine Mono", 400, false),
            ("more/x17.ttf", "Oddly Named", 300, false),
            ("Fineprint.ttf", "Fineprint", 400, false),
        ] {
            std::fs::write(folder.join(file), font_of(family, true, weight, is_slanted)).expect("a font");
        }
        let folders = [folder.clone()];
        let name = |found: Option<PathBuf>| found.and_then(|file| Some(file.file_name()?.to_string_lossy().into_owned()));
        assert_eq!(name(font_file("fine mono", &folders)).as_deref(), Some("Fine-Regular.ttf"));
        assert_eq!(name(font_file("Oddly Named", &folders)).as_deref(), Some("x17.ttf"));
        assert_eq!(font_file("Gone Mono", &folders), None);
        let all: Vec<_> = scan_system_fonts(&folders).into_iter().map(|font| (font.family.clone(), name(Some(font.path)))).collect();
        let named = |family: &str, file: &str| (family.to_owned(), Some(file.to_owned()));
        assert_eq!(all, [named("Fine Mono", "Fine-Regular.ttf"), named("Fineprint", "Fineprint.ttf"), named("Oddly Named", "x17.ttf")]);
        std::fs::remove_dir_all(folder).expect("the folder of this test");
    }

    #[test]
    fn reads_the_family_and_the_pitch_of_a_font() {
        let facts = read_font_facts(&mut Cursor::new(font("Consolas", true))).expect("font");
        assert_eq!(facts.family, "Consolas");
        assert!(facts.fixed_pitch);
        let facts = read_font_facts(&mut Cursor::new(font("Arial", false))).expect("font");
        assert!(!facts.fixed_pitch);
    }

    #[test]
    fn a_file_that_is_no_font_says_nothing() {
        assert!(read_font_facts(&mut Cursor::new(b"not a font at all".to_vec())).is_none());
        assert!(read_font_facts(&mut Cursor::new(Vec::new())).is_none());
    }

    #[test]
    fn a_font_is_picked_from_what_there_is_and_the_one_that_is_set_stays() {
        let installed = |family: &str, is_monospaced| SystemFont { family: family.into(), path: PathBuf::new(), is_monospaced };
        let system_fonts = vec![installed("Arial", false), installed("Cascadia Mono", true), installed("Consolas", true)];
        let choices = HostChoices { system_fonts, ..HostChoices::default() };
        let (values, labels) = font_choices("Gone Mono", &choices);
        assert_eq!(values, ["", "hack", "cascadia_mono", "inter", "Consolas", "Gone Mono"], "a terminal has cells");
        assert_eq!(labels.last().map(String::as_str), Some("Gone Mono (not installed)"));
        let (values, labels) = code_font_choices("Hack", &choices);
        assert_eq!(values, ["hack", "cascadia_mono", "inter", "Consolas", "Arial"], "the monospaced ones come first");
        assert_eq!(values.len(), labels.len());
        let (values, labels) = interface_font_choices("", &choices);
        assert_eq!((values, labels), (vec![String::new(), "Arial".to_owned()], vec!["Inter".to_owned(), "Arial".to_owned()]));
    }

    #[test]
    fn profile_choices_start_with_the_first_found_and_keep_the_one_set() {
        let choices = HostChoices {
            shells: vec![ShellChoice {
                id: "pwsh".into(),
                name: "PowerShell".into(),
            }],
            ..HostChoices::default()
        };
        let (values, labels) = profile_choices("wsl:Gone", &choices);
        assert_eq!(values[0], "");
        assert_eq!(labels[0], "Automatic");
        assert_eq!(values[1], "pwsh");
        assert_eq!(values.len(), 3, "nothing is offered that is no shell of this computer: {values:?}");
        assert_eq!(values.last().map(String::as_str), Some("wsl:Gone"));
        assert_eq!(values.len(), labels.len());
    }
}
