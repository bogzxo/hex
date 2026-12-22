//! What this machine offers the Terminal rows `font` and `profile`.
//!
//! Port of `TerminalSettingsSource.FontChoices` and `ProfileChoices`: the font and the shell are
//! picked from what there is, a name typed wrong was no font at all or a tab of nothing.
//!
//! * Fonts are the bundled families first (`hack` first) and then every fixed pitch family the
//!   operating system has installed (`post.isFixedPitch` of the `.ttf` / `.otf` files in the
//!   usual font folders), found on a thread of its own.
//! * Profiles are `horizon_terminal::profiles` discovery: PowerShell, Windows PowerShell, cmd,
//!   Git Bash and every WSL distribution on Windows (`wsl -l -q` is asked on its own thread),
//!   `$SHELL`, bash, zsh and fish elsewhere.
//!
//! Nothing here runs until [`host_choices`] is called, which a shown Settings window does (never a
//! `Default` impl or a constructor); [`known_choices`] only reports what was found.
//! Read only: no font or shell is opened, started or changed.

use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use horizon_terminal::profiles::{HIDL_PROFILE, ProfileCache, ProfileKind, machine};

use crate::theme::CodeFont;

/// The bundled font families the terminal and the editor can write in, `hack` first (the keys of
/// [`CodeFont`] a settings file knows them by).
pub const BUNDLED_FONTS: [CodeFont; 4] = [
    CodeFont::Hack,
    CodeFont::CascadiaMono,
    CodeFont::Inter,
    CodeFont::SystemDefault,
];

/// A fixed pitch font installed on the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFont {
    /// The family name the file says (`Consolas`), what a settings file keeps.
    pub family: String,
    /// The regular file of the family.
    pub path: PathBuf,
}

/// A shell a new terminal tab can open with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellChoice {
    /// What a settings file keeps (`pwsh`, `wsl:Ubuntu`).
    pub id: String,
    /// What the dropdown says (`PowerShell`, `Ubuntu`).
    pub name: String,
}

/// What was found so far. `version` goes up whenever it changed, so a window showing it knows
/// to build its rows again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostChoices {
    pub system_fonts: Vec<SystemFont>,
    pub shells: Vec<ShellChoice>,
    pub version: u32,
}

struct Discovery {
    cache: ProfileCache,
    prefetch: Option<machine::WslPrefetch>,
    fonts: Arc<Mutex<Option<Vec<SystemFont>>>>,
    last: HostChoices,
}

static DISCOVERY: Mutex<Option<Discovery>> = Mutex::new(None);

/// What the machine offers now. The first call starts the font scan and, on Windows, the WSL
/// question, each on a thread of its own, and answers with what needs no waiting; later calls
/// pick up what came in meanwhile (the `version` of the answer goes up when something did).
pub fn host_choices() -> HostChoices {
    let Ok(mut guard) = DISCOVERY.lock() else {
        return HostChoices::default();
    };
    let discovery = guard.get_or_insert_with(|| {
        let fonts = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&fonts);
        std::thread::spawn(move || {
            let found = scan_system_fonts(&font_folders());
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(found);
            }
        });
        Discovery {
            cache: ProfileCache::new(),
            prefetch: cfg!(windows).then(machine::WslPrefetch::start),
            fonts,
            last: HostChoices::default(),
        }
    });

    let shells = shells_of(&machine::discover(&mut discovery.cache, discovery.prefetch.as_ref()));
    let system_fonts = discovery
        .fonts
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .unwrap_or_default();
    if shells != discovery.last.shells || system_fonts != discovery.last.system_fonts {
        discovery.last = HostChoices {
            system_fonts,
            shells,
            version: discovery.last.version.wrapping_add(1),
        };
    }
    discovery.last.clone()
}

/// What was found so far, without looking: nothing before [`host_choices`] was first called. Never
/// reads the disk, asks the environment or starts a thread, so building a window with it is as
/// inert as building one without.
pub fn known_choices() -> HostChoices {
    DISCOVERY
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|d| d.last.clone()))
        .unwrap_or_default()
}

/// The file of an installed fixed pitch family (`family` in any case), for the host that loads
/// the terminal's font from bytes. `None` for a bundled family or one not installed.
pub fn system_font_file(family: &str) -> Option<PathBuf> {
    host_choices()
        .system_fonts
        .into_iter()
        .find(|font| font.family.eq_ignore_ascii_case(family))
        .map(|font| font.path)
}

/// The shells as the dropdown lists them: only real shells (the embedded HIDL console has its own
/// entry added by [`profile_choices`]), none twice.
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
    let mut labels = vec!["The skin's font".to_owned()];
    for font in BUNDLED_FONTS {
        values.push(font.key().to_owned());
        labels.push(font.display_name().to_owned());
    }
    for font in &choices.system_fonts {
        // A family the app bundles is already above (`Cascadia Mono`).
        if CodeFont::from_name(&font.family).is_some() {
            continue;
        }
        values.push(font.family.clone());
        labels.push(font.family.clone());
    }
    if !current.is_empty() && !values.iter().any(|v| v.eq_ignore_ascii_case(current)) {
        values.push(current.to_owned());
        labels.push(current.to_owned());
    }
    (values, labels)
}

/// The values and the words of the `profile` row: empty for the first shell found, then the
/// shells there are, each by its name, the HIDL console, and the one set now on the end when it
/// is none of them (a WSL distribution that is gone).
#[must_use]
pub fn profile_choices(current: &str, choices: &HostChoices) -> (Vec<String>, Vec<String>) {
    let mut values = vec![String::new()];
    let mut labels = vec!["The first one found".to_owned()];
    for shell in &choices.shells {
        values.push(shell.id.clone());
        labels.push(shell.name.clone());
    }
    if !values.iter().any(|v| v == HIDL_PROFILE) {
        values.push(HIDL_PROFILE.to_owned());
        labels.push("HIDL".to_owned());
    }
    if !current.is_empty() && !values.iter().any(|v| v == current) {
        values.push(current.to_owned());
        labels.push(current.to_owned());
    }
    (values, labels)
}

/// The values and the words of the editor's `code_font` row: the bundled families, `hack` first.
#[must_use]
pub fn code_font_choices(current: &str) -> (Vec<String>, Vec<String>) {
    let mut values: Vec<String> = BUNDLED_FONTS.iter().map(|f| f.key().to_owned()).collect();
    let mut labels: Vec<String> = BUNDLED_FONTS
        .iter()
        .map(|f| f.display_name().to_owned())
        .collect();
    if !current.is_empty() && !values.iter().any(|v| v.eq_ignore_ascii_case(current)) {
        values.push(current.to_owned());
        labels.push(current.to_owned());
    }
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

/// Every fixed pitch family of the `.ttf` / `.otf` files under `folders`, by name.
#[must_use]
pub fn scan_system_fonts(folders: &[PathBuf]) -> Vec<SystemFont> {
    let mut files = Vec::new();
    for folder in folders {
        collect_font_files(folder, 0, &mut files);
        if files.len() >= MOST_FILES {
            break;
        }
    }

    let mut found: Vec<SystemFont> = Vec::new();
    for path in files {
        let Ok(mut file) = std::fs::File::open(&path) else {
            continue;
        };
        let Some(facts) = read_font_facts(&mut file) else {
            continue;
        };
        if !facts.fixed_pitch || facts.family.is_empty() || facts.family.starts_with('@') {
            continue;
        }
        match found
            .iter_mut()
            .find(|f| f.family.eq_ignore_ascii_case(&facts.family))
        {
            // The shortest file name of a family is its regular one (`consola.ttf` over `consolab.ttf`).
            Some(known) => {
                if file_len(&path) < file_len(&known.path) {
                    known.path = path;
                }
            }
            None => found.push(SystemFont {
                family: facts.family,
                path,
            }),
        }
    }
    found.sort_by_key(|f| f.family.to_lowercase());
    found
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

    Some(FontFacts {
        family,
        fixed_pitch,
    })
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

    /// A tiny TrueType file with a `post` and a `name` table.
    fn font(family: &str, fixed: bool) -> Vec<u8> {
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

        let directory_end = 12 + 2 * 16;
        let post_at = directory_end;
        let name_at = post_at + post.len();
        let mut out = Vec::new();
        out.extend(0x0001_0000u32.to_be_bytes());
        out.extend(2u16.to_be_bytes());
        out.extend([0u8; 6]);
        for (tag, at, len) in [(b"post", post_at, post.len()), (b"name", name_at, name.len())] {
            out.extend(tag);
            out.extend(0u32.to_be_bytes());
            out.extend((at as u32).to_be_bytes());
            out.extend((len as u32).to_be_bytes());
        }
        out.extend(&post);
        out.extend(&name);
        out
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
    fn font_choices_keep_the_one_set_and_skip_bundled_families() {
        let choices = HostChoices {
            system_fonts: vec![
                SystemFont {
                    family: "Consolas".into(),
                    path: PathBuf::from("consola.ttf"),
                },
                SystemFont {
                    family: "Cascadia Mono".into(),
                    path: PathBuf::from("cascadia.ttf"),
                },
            ],
            ..HostChoices::default()
        };
        let (values, labels) = font_choices("Gone Mono", &choices);
        assert_eq!(values.first().map(String::as_str), Some(""));
        assert_eq!(values.len(), labels.len());
        assert!(values.iter().any(|v| v == "Consolas"));
        assert_eq!(values.iter().filter(|v| v.as_str() == "cascadia_mono").count(), 1);
        assert!(!values.iter().any(|v| v == "Cascadia Mono"));
        assert_eq!(values.last().map(String::as_str), Some("Gone Mono"));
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
        assert_eq!(labels[0], "The first one found");
        assert_eq!(values[1], "pwsh");
        assert!(values.iter().any(|v| v == HIDL_PROFILE));
        assert_eq!(values.last().map(String::as_str), Some("wsl:Gone"));
        assert_eq!(values.len(), labels.len());
    }

    #[test]
    fn code_font_choices_are_the_bundled_ones_hack_first() {
        let (values, _) = code_font_choices("hack");
        assert_eq!(values[0], "hack");
        assert_eq!(values.len(), BUNDLED_FONTS.len());
    }
}
