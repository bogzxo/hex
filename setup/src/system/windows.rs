//! Shortcuts, the search path, the list of apps, `.hor` files and the Recycle Bin of the user who runs this. Nothing here needs an
//! administrator, and everything is in the part of the registry that belongs to that user.

use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHGetKnownFolderPath, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
use windows::core::{GUID, HSTRING, Interface, w};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS, REG_EXPAND_SZ, REG_SZ, RegType};
use winreg::types::{FromRegValue, ToRegValue};

use super::{Entries, IMAGE_ARGUMENT, System, path_with, path_without};
use crate::earlier;

const APPS: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const APP: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\HexRS";

/// The part of Windows that belongs to one user. A test has a branch of the registry and two folders of its own in it.
pub struct Windows {
    user: RegKey,
    menu: windows::core::Result<PathBuf>,
    desktop: windows::core::Result<PathBuf>,
    /// The programs that run hear of a change.
    tells: bool,
}

impl Windows {
    /// The user who runs this.
    pub fn new() -> Self {
        Self { user: RegKey::predef(HKEY_CURRENT_USER), menu: known_folder(&FOLDERID_Programs), desktop: known_folder(&FOLDERID_Desktop), tells: true }
    }

    fn explorer_hears(&self) {
        if self.tells {
            tell_explorer();
        }
    }

    /// Changes the search path of the user and tells the programs that run. What is in it that isn't ours keeps every letter and its kind.
    fn search_path(&self, root: &Path, on: bool) -> io::Result<()> {
        let folder = root.join("bin").to_string_lossy().into_owned();
        if change_search_path(&self.user, |path| if on { path_with(path, &folder) } else { path_without(path, &folder) })? && self.tells {
            tell_everybody();
        }
        Ok(())
    }

    /// Makes the shortcuts, or deletes those that lead to this Hex.
    fn shortcuts(&self, root: &Path, menu: bool, desktop: bool) -> Result<(), String> {
        let one = |folder: &windows::core::Result<PathBuf>, on| shortcut(folder.as_ref().map_err(ToString::to_string)?, root, on);
        // The second one is made also if the first one was refused.
        let (menu, desktop) = (one(&self.menu, menu), one(&self.desktop, desktop));
        menu.and(desktop)
    }
}

impl Default for Windows {
    fn default() -> Self {
        Self::new()
    }
}

impl System for Windows {
    fn free(&self, folder: &Path) -> io::Result<u64> {
        fs4::available_space(folder)
    }

    fn recycle(&self, path: &Path) -> Result<(), String> {
        trash::delete(path).map_err(|error| error.to_string())
    }

    fn enter(&self, entries: &Entries) -> Result<(), String> {
        let all = [
            self.shortcuts(&entries.root, entries.start_menu, entries.desktop),
            self.search_path(&entries.root, entries.search_path).map_err(|error| error.to_string()),
            list_app(&self.user, entries).map_err(|error| error.to_string()),
            SCRIPTS.set(&self.user, &entries.root, entries.files).map_err(|error| error.to_string()),
            images(&self.user, &entries.root, entries.images),
            explorer(&self.user, &entries.root, entries.explorer).map_err(|error| error.to_string()),
            others(&self.user, &entries.root, &entries.endings).map_err(|error| error.to_string()),
        ];
        self.explorer_hears();
        all.into_iter().collect()
    }

    fn withdraw(&self, root: &Path) -> Result<(), String> {
        let ours = text(&self.user, APP, "InstallLocation").is_some_and(|place| Path::new(&place) == root);
        let all = [
            self.shortcuts(root, false, false),
            self.search_path(root, false).map_err(|error| error.to_string()),
            SCRIPTS.set(&self.user, root, false).map_err(|error| error.to_string()),
            images(&self.user, root, false),
            explorer(&self.user, root, false).map_err(|error| error.to_string()),
            others(&self.user, root, &[]).map_err(|error| error.to_string()),
            if ours { self.user.delete_subkey_all(APP).map_err(|error| error.to_string()) } else { Ok(()) },
        ];
        self.explorer_hears();
        all.into_iter().collect()
    }

    fn installed(&self) -> Option<PathBuf> {
        text(&self.user, APP, "InstallLocation").map(PathBuf::from)
    }

    fn earlier(&self) -> Vec<PathBuf> {
        let usual = std::env::var_os("LOCALAPPDATA").map(|folder| PathBuf::from(folder).join("Programs"));
        let listed = |name: &str| text(&self.user, &format!(r"{APPS}\{name}"), "InstallLocation").map(PathBuf::from);
        // The list of apps first, and the usual folder for one that has lost its entry there.
        earlier::FOLDERS.iter().flat_map(|name| [listed(name), usual.as_ref().map(|folder| folder.join(name))]).flatten().collect()
    }

    fn earlier_endings(&self, root: &Path) -> Vec<String> {
        endings_of_earlier(&self.user, root)
    }

    fn withdraw_earlier(&self, root: &Path) -> Result<(), String> {
        let shortcuts = self.menu.as_ref().and_then(|menu| self.desktop.as_ref().map(|desktop| (menu, desktop))).map_err(ToString::to_string).and_then(|(menu, desktop)| shortcuts_of_earlier(menu, desktop, root));
        let (changed, entries) = entries_of_earlier(&self.user, root);
        if changed && self.tells {
            tell_explorer();
            tell_everybody();
        }
        // The entry in the list of apps goes last, so that somebody can try again there if anything before it was refused.
        shortcuts.and(entries.map_err(|error| error.to_string()))
    }
}

fn program(root: &Path) -> PathBuf {
    root.join("HexRS.exe")
}

/// Says whether it was changed.
fn change_search_path(user: &RegKey, change: impl FnOnce(&str) -> String) -> io::Result<bool> {
    let (key, _) = user.create_subkey("Environment")?;
    let (before, kind): (String, RegType) = match key.get_raw_value("Path") {
        Ok(value) if matches!(value.vtype, REG_SZ | REG_EXPAND_SZ) => (String::from_reg_value(&value)?, value.vtype),
        // It is there, but not as a text. That isn't ours to put right.
        Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidData, "the search path has an unusual kind")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (String::new(), REG_EXPAND_SZ),
        Err(error) => return Err(error),
    };
    let after = change(&before);
    if after != before {
        let mut value = after.to_reg_value();
        value.vtype = kind;
        key.set_raw_value("Path", &value)?;
    }
    Ok(after != before)
}

/// The entry in the list of apps, with Change and Uninstall.
fn list_app(user: &RegKey, entries: &Entries) -> io::Result<()> {
    let (key, _) = user.create_subkey(APP)?;
    let setup = entries.root.join("HexRS-Setup.exe");
    let root = entries.root.to_string_lossy();
    for (name, value) in [
        ("DisplayName", "HexRS".to_owned()),
        ("DisplayVersion", entries.version.clone()),
        ("Publisher", "bogzxo".to_owned()),
        ("InstallLocation", root.clone().into_owned()),
        ("DisplayIcon", program(&entries.root).to_string_lossy().into_owned()),
        ("ModifyPath", format!("\"{}\" --into \"{root}\"", setup.display())),
        ("UninstallString", format!("\"{}\" --uninstall --into \"{root}\"", setup.display())),
        ("QuietUninstallString", format!("\"{}\" --quiet --uninstall --into \"{root}\"", setup.display())),
    ] {
        key.set_value(name, &value)?;
    }
    key.set_value("EstimatedSize", &u32::try_from(entries.kilobytes).unwrap_or(u32::MAX))
}

/// One entry under "Open with".
struct Kind {
    id: &'static str,
    name: &'static str,
    /// Before the path of the file.
    argument: &'static str,
    endings: &'static [&'static str],
    /// It becomes the standard program if there is none.
    first: bool,
}

const SCRIPTS: Kind = Kind { id: "HexRS.hor", name: "HIDL", argument: "", endings: &[".hor"], first: true };
const IMAGES: Kind = Kind { id: "HexRS.image", name: "Image", argument: IMAGE_ARGUMENT, endings: &[".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp", ".tga", ".hdr", ".exr"], first: false };

impl Kind {
    fn set(&self, user: &RegKey, root: &Path, on: bool) -> io::Result<()> {
        let (classes, _) = user.create_subkey(r"Software\Classes")?;
        let space = if self.argument.is_empty() { "" } else { " " };
        let command = format!("\"{}\"{space}{} \"%1\"", program(root).display(), self.argument);
        if on {
            let (kind, _) = classes.create_subkey(self.id)?;
            kind.set_value("", &self.name)?;
            kind.create_subkey("DefaultIcon")?.0.set_value("", &format!("\"{}\",0", program(root).display()))?;
            kind.create_subkey(r"shell\open\command")?.0.set_value("", &command)?;
            for ending in self.endings {
                let (ending, _) = classes.create_subkey(ending)?;
                ending.create_subkey("OpenWithProgids")?.0.set_value(self.id, &"")?;
                if self.first && ending.get_value::<String, _>("").unwrap_or_default().is_empty() {
                    ending.set_value("", &self.id)?;
                }
            }
        } else if classes.open_subkey(format!(r"{}\shell\open\command", self.id)).and_then(|key| key.get_value::<String, _>("")).is_ok_and(|theirs| theirs == command) {
            classes.delete_subkey_all(self.id)?;
            for ending in self.endings {
                leave(&classes, ending, self.id)?;
            }
        }
        Ok(())
    }
}

/// Explorer reads the kinds of files again when it hears this.
#[allow(unsafe_code)]
fn tell_explorer() {
    // SAFETY: The two pointers are allowed to be null for this message, which has nothing to point to.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

/// Takes the name of a kind of file out of an ending. What others wrote there stays, and a key goes only if nothing is in it any more.
fn leave(classes: &RegKey, ending: &str, id: &str) -> io::Result<()> {
    let Ok(key) = classes.open_subkey_with_flags(ending, KEY_ALL_ACCESS) else { return Ok(()) };
    if let Ok(others) = key.open_subkey_with_flags("OpenWithProgids", KEY_ALL_ACCESS) {
        let _ = others.delete_value(id);
        if is_empty(&others) {
            key.delete_subkey("OpenWithProgids")?;
        }
    }
    if key.get_value::<String, _>("").is_ok_and(|kind| kind == id) {
        key.delete_value("")?;
    }
    if is_empty(&key) { classes.delete_subkey(ending) } else { Ok(()) }
}

/// The endings, written with the dot, for which a kind of file is offered.
fn endings_with(classes: &RegKey, id: &str) -> Vec<String> {
    let has = |ending: &String| classes.open_subkey(format!(r"{ending}\OpenWithProgids")).is_ok_and(|key| key.get_raw_value(id).is_ok());
    classes.enum_keys().flatten().filter(|name| name.starts_with('.')).filter(has).collect()
}

/// The kind of file for other endings that an earlier Hex was offered for.
const OTHERS: &str = "HexRS.file";

/// Offers HexRS under "Open with" for these endings and for no others.
fn others(user: &RegKey, root: &Path, endings: &[String]) -> io::Result<()> {
    let (classes, _) = user.create_subkey(r"Software\Classes")?;
    let command = format!("\"{}\" \"%1\"", program(root).display());
    let key = format!(r"{OTHERS}\shell\open\command");
    let ours = text(&classes, &key, "").is_some_and(|theirs| theirs == command);
    if !ours && endings.is_empty() {
        return Ok(());
    }
    // `.hor` has a kind of its own.
    let wanted = |ending: &&String| ending.starts_with('.') && !ending.contains(['\\', '/']) && !SCRIPTS.endings.contains(&ending.as_str());
    for ending in endings_with(&classes, OTHERS).iter().filter(|ending| !endings.contains(ending)) {
        leave(&classes, ending, OTHERS)?;
    }
    if endings.is_empty() {
        classes.delete_subkey_all(OTHERS)?;
    } else {
        let (kind, _) = classes.create_subkey(OTHERS)?;
        kind.set_value("", &"Text")?;
        kind.create_subkey("DefaultIcon")?.0.set_value("", &format!("\"{}\",0", program(root).display()))?;
        classes.create_subkey(&key)?.0.set_value("", &command)?;
        for ending in endings.iter().filter(wanted) {
            classes.create_subkey(format!(r"{ending}\OpenWithProgids"))?.0.set_value(OTHERS, &"")?;
        }
    }
    Ok(())
}

/// Where Explorer looks for more entries in the menu of a file, a folder and the inside of one, and what it calls the thing there.
const MENUS: [(&str, &str); 3] = [(r"*\shell", "%1"), (r"Directory\shell", "%1"), (r"Directory\Background\shell", "%V")];

/// Puts "Open in Hex" into the menus of Explorer.
fn explorer(user: &RegKey, root: &Path, on: bool) -> io::Result<()> {
    let (classes, _) = user.create_subkey(r"Software\Classes")?;
    for (menu, what) in MENUS {
        let path = format!(r"{menu}\HexRS");
        let command = format!("\"{}\" \"{what}\"", program(root).display());
        if on {
            let (entry, _) = classes.create_subkey(&path)?;
            entry.set_value("", &"Open in Hex")?;
            entry.set_value("Icon", &format!("\"{}\",0", program(root).display()))?;
            entry.create_subkey("command")?.0.set_value("", &command)?;
        } else if text(&classes, &format!(r"{path}\command"), "").is_some_and(|theirs| theirs == command) {
            classes.delete_subkey_all(&path)?;
        }
    }
    Ok(())
}

/// A text in the registry, or nothing if it isn't there or is something else.
fn text(key: &RegKey, path: &str, name: &str) -> Option<String> {
    key.open_subkey(path).ok()?.get_value(name).ok()
}

/// Paths and commands in the registry are the same however somebody wrote them.
fn same(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

/// The class under which the earlier Hex registered itself as the terminal of Windows.
const EARLIER_TERMINAL: &str = "{80CF73D7-0B2D-411E-8996-3E4D4921CA1D}";

fn endings_of_earlier(user: &RegKey, root: &Path) -> Vec<String> {
    let Ok(classes) = user.open_subkey(r"Software\Classes") else { return Vec::new() };
    let command = format!("\"{}\" \"%1\"", root.join(earlier::PROGRAM).display());
    let owned = |id: &&str| text(&classes, &format!(r"{id}\shell\open\command"), "").is_some_and(|theirs| same(&theirs, &command));
    let mut endings: Vec<_> = ["bogzxo.Hex.File", "bogzxo.Hex.File.Dev"].into_iter().filter(owned).flat_map(|id| endings_with(&classes, id)).collect();
    endings.sort();
    endings.dedup();
    endings
}

/// Takes the entries of the earlier Hex in this folder out of the registry, and says whether there were any. Each of them is looked at
/// first, as another installation can have the same names.
fn entries_of_earlier(user: &RegKey, root: &Path) -> (bool, io::Result<()>) {
    let changed = Cell::new(false);
    let done = withdraw_entries(user, root, &changed);
    (changed.get(), done)
}

fn withdraw_entries(user: &RegKey, root: &Path, changed: &Cell<bool>) -> io::Result<()> {
    const CLASSES: &str = r"Software\Classes";
    let exe = root.join(earlier::PROGRAM).to_string_lossy().into_owned();
    let folder = root.to_string_lossy().into_owned();
    let delete = |path: &str| -> io::Result<()> {
        changed.set(true);
        match user.delete_subkey_all(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    };
    let is = |path: &str, name: &str, value: &str| text(user, path, name).is_some_and(|theirs| same(&theirs, value));
    let open = format!("\"{exe}\" \"%1\"");
    for (dev, name) in [("", "Hex"), (".Dev", "Hex Dev")] {
        let photos = name.replace("Hex", "Hex Photos");
        let kinds = [
            (format!("bogzxo.Hex.File{dev}"), open.clone(), name.to_owned(), format!(r"{CLASSES}\bogzxo.Hex.File{dev}\Capabilities")),
            (format!("bogzxo.Hex.Photo{dev}"), format!("\"{exe}\" --photo \"%1\""), photos.clone(), format!(r"Software\bogzxo\{photos}\Capabilities")),
        ];
        for (id, command, registered, capabilities) in kinds {
            if !is(&format!(r"{CLASSES}\{id}\shell\open\command"), "", &command) {
                continue;
            }
            let classes = user.open_subkey_with_flags(CLASSES, KEY_ALL_ACCESS)?;
            // All names first, as Windows counts them anew when one of them goes.
            let endings: Vec<_> = classes.enum_keys().flatten().filter(|name| name.starts_with('.')).collect();
            for ending in endings {
                leave(&classes, &ending, &id)?;
            }
            if is(r"Software\RegisteredApplications", &registered, &capabilities) {
                user.open_subkey_with_flags(r"Software\RegisteredApplications", KEY_ALL_ACCESS)?.delete_value(&registered)?;
            }
            if let Some(above) = capabilities.strip_suffix(r"\Capabilities").filter(|above| !above.starts_with(CLASSES)) {
                delete(above)?;
            }
            // Its command goes last, as it is what shows whose all of this is.
            delete(&format!(r"{CLASSES}\{id}"))?;
        }
        for (menu, what) in MENUS {
            let verb = format!(r"{CLASSES}\{menu}\{}", name.replace(' ', ""));
            if is(&format!(r"{verb}\command"), "", &format!("\"{exe}\" \"{what}\"")) {
                delete(&verb)?;
            }
        }
        for app in ["Dawn", "Dusk", "Photos"] {
            let id = format!(r"{CLASSES}\AppUserModelId\bogzxo.Hex.{app}{dev}");
            // It is written as a path or as the address of a file.
            let icon = text(user, &id, "IconUri").map(|icon| icon.trim_start_matches("file:///").replace('/', r"\").replace("%20", " ").to_lowercase());
            if icon.is_some_and(|icon| icon.starts_with(&format!(r"{}\assets\", folder.to_lowercase()))) {
                delete(&id)?;
            }
        }
        let command = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{}.exe", name.replace(' ', ""));
        if is(&command, "", &exe) {
            delete(&command)?;
        }
        const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
        if text(user, RUN, name).is_some_and(|line| line.to_lowercase().starts_with(&format!("\"{}\"", exe.to_lowercase()))) {
            changed.set(true);
            user.open_subkey_with_flags(RUN, KEY_ALL_ACCESS)?.delete_value(name)?;
        }
    }
    if is(&format!(r"{CLASSES}\Applications\Hex.exe"), "HexExecutable", &exe) {
        delete(&format!(r"{CLASSES}\Applications\Hex.exe"))?;
    }
    if is(&format!(r"{CLASSES}\hex\shell\open\command"), "", &open) {
        delete(&format!(r"{CLASSES}\hex"))?;
    }
    let server = format!(r"{CLASSES}\CLSID\{EARLIER_TERMINAL}");
    if is(&format!(r"{server}\LocalServer32"), "", &format!("\"{exe}\" --dusk")) {
        give_back_terminal(user)?;
        delete(r"Software\Hex\DefaultTerminal")?;
        delete(&server)?;
    }
    if change_search_path(user, |path| path_without(path, &folder))? {
        changed.set(true);
    }
    for name in earlier::FOLDERS {
        let app = format!(r"{APPS}\{name}");
        if is(&app, "InstallLocation", &folder) {
            delete(&app)?;
        }
    }
    Ok(())
}

/// Makes the program the terminal of Windows again that was it before the earlier Hex, or lets Windows decide.
fn give_back_terminal(user: &RegKey) -> io::Result<()> {
    let Ok(startup) = user.open_subkey_with_flags(r"Console\%%Startup", KEY_ALL_ACCESS) else { return Ok(()) };
    let now: String = startup.get_value("DelegationTerminal").unwrap_or_default();
    if !same(&now, EARLIER_TERMINAL) {
        return Ok(());
    }
    for name in ["DelegationConsole", "DelegationTerminal"] {
        match text(user, r"Software\Hex\DefaultTerminal", name).filter(|before| !before.is_empty()) {
            Some(before) => startup.set_value(name, &before)?,
            None => match startup.delete_value(name) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            },
        }
    }
    Ok(())
}

/// Deletes the shortcuts to the earlier Hex in this folder.
fn shortcuts_of_earlier(start_menu: &Path, desktop: &Path, root: &Path) -> Result<(), String> {
    let targets = [root.join(earlier::PROGRAM), root.join("installer").join(earlier::INSTALLER)].map(|path| path.to_string_lossy().into_owned());
    with_com(|| {
        for (folder, dev) in earlier::FOLDERS.iter().zip(["", " Dev"]) {
            let menu = start_menu.join(folder);
            let named = |folder: &Path, name: &str| folder.join(format!("{name}{dev}.lnk"));
            for file in [named(&menu, "Hex"), named(&menu, "Dusk"), named(&menu, "Uninstall Hex"), named(desktop, "Hex"), named(desktop, "Dusk")] {
                if file.is_file() && read_shortcut(&file).is_ok_and(|target| targets.iter().any(|ours| same(ours, &target.to_string_lossy()))) {
                    std::fs::remove_file(&file)?;
                }
            }
            // It fails if anything is in it, and then that stays.
            let _ = std::fs::remove_dir(menu);
        }
        Ok(())
    })
}

fn is_empty(key: &RegKey) -> bool {
    key.enum_values().next().is_none() && key.enum_keys().next().is_none()
}

/// Offers HexRS for images, as soon as it has a window for them.
fn images(user: &RegKey, root: &Path, on: bool) -> Result<(), String> {
    if on && IMAGE_ARGUMENT.is_empty() {
        return Err("This version has no window of its own for images yet, so it isn't offered for them.".into());
    }
    IMAGES.set(user, root, on).map_err(|error| error.to_string())
}

/// New terminals read the search path again when they hear this.
#[allow(unsafe_code)]
fn tell_everybody() {
    let what = w!("Environment");
    // SAFETY: The text lives as long as the program, and nobody waits longer than a second for a window that hangs.
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, Default::default(), windows::Win32::Foundation::LPARAM(what.as_ptr() as isize), SMTO_ABORTIFHUNG, 1000, None);
    }
}

/// Makes the shortcut in this folder, or deletes it if it leads to this Hex.
fn shortcut(folder: &Path, root: &Path, on: bool) -> Result<(), String> {
    let (target, file) = (program(root), folder.join("HexRS.lnk"));
    with_com(|| {
        if on {
            write_shortcut(&file, &target, root)
        } else if file.is_file() && read_shortcut(&file)? == target {
            std::fs::remove_file(&file).map_err(Into::into)
        } else {
            Ok(())
        }
    })
}

/// Shortcuts are read and written with COM.
fn with_com(act: impl FnOnce() -> windows::core::Result<()>) -> Result<(), String> {
    // SAFETY: Each successful start of COM on this thread is ended once, after everything that uses it is gone.
    #[allow(unsafe_code)]
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let done = act();
        if started {
            CoUninitialize();
        }
        done.map_err(|error| error.to_string())
    }
}

#[allow(unsafe_code)]
fn known_folder(folder: &GUID) -> windows::core::Result<PathBuf> {
    // SAFETY: Windows gives a text that ends with a zero, and it is freed once after it was copied.
    unsafe {
        let text = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None)?;
        let path = text.to_hstring().to_os_string();
        CoTaskMemFree(Some(text.as_ptr().cast()));
        Ok(path.into())
    }
}

#[allow(unsafe_code)]
fn write_shortcut(file: &Path, target: &Path, folder: &Path) -> windows::core::Result<()> {
    // SAFETY: COM runs on this thread, and all texts live until the calls have ended.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target))?;
        link.SetWorkingDirectory(&HSTRING::from(folder))?;
        link.SetDescription(w!("A code editor with a game engine in it"))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(file), true)
    }
}

#[allow(unsafe_code)]
fn read_shortcut(file: &Path) -> windows::core::Result<PathBuf> {
    let mut text = [0; 1024];
    // SAFETY: COM runs on this thread, and Windows knows the length of the buffer.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&HSTRING::from(file), STGM_READ)?;
        link.GetPath(&mut text, std::ptr::null_mut(), 0)?;
    }
    let length = text.iter().position(|sign| *sign == 0).unwrap_or(text.len());
    Ok(String::from_utf16_lossy(&text[..length]).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABOVE: &str = r"Software\HexSetupTest";

    /// A branch of the registry that stands for a user. Everything of the test is below it, and it goes with the test.
    struct User(RegKey, String);

    impl User {
        fn new(name: &str) -> Self {
            let path = format!(r"{ABOVE}\{}-{name}", std::process::id());
            Self(RegKey::predef(HKEY_CURRENT_USER).create_subkey(&path).unwrap().0, path)
        }

        fn write(&self, path: &str, name: &str, value: &str) {
            self.0.create_subkey(path).unwrap().0.set_value(name, &value).unwrap();
        }

        /// Every value below it, one per line.
        fn all(&self) -> Vec<String> {
            fn walk(key: &RegKey, path: &str, all: &mut Vec<String>) {
                all.extend(key.enum_values().flatten().map(|(name, value)| format!("{path}|{name}|{value}")));
                for name in key.enum_keys().flatten() {
                    all.push(format!(r"{path}\{name}"));
                    walk(&key.open_subkey(&name).unwrap(), &format!(r"{path}\{name}"), all);
                }
            }
            let mut all = Vec::new();
            walk(&self.0, "", &mut all);
            all.sort();
            all
        }
    }

    impl Drop for User {
        fn drop(&mut self) {
            let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.1);
            // It stays as long as another test has something in it.
            let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey(ABOVE);
        }
    }

    /// Everything that the earlier installer and the earlier Hex write, for one in this folder.
    fn enter_earlier(user: &User, root: &str, dev: bool) {
        let (name, id, verb) = if dev { ("Hex Dev", ".Dev", "HexDev") } else { ("Hex", "", "Hex") };
        let photos = name.replace("Hex", "Hex Photos");
        let open = format!("\"{root}\\Hex.exe\" \"%1\"");
        user.write(&format!(r"{APPS}\{name}"), "InstallLocation", root);
        user.write(&format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{verb}.exe"), "", &format!(r"{root}\Hex.exe"));
        user.write(r"Software\Microsoft\Windows\CurrentVersion\Run", name, &format!("\"{root}\\Hex.exe\" --background"));
        user.write(&format!(r"Software\Classes\bogzxo.Hex.File{id}\shell\open\command"), "", &open);
        user.write(&format!(r"Software\Classes\bogzxo.Hex.File{id}\Capabilities"), "ApplicationName", name);
        user.write(r"Software\RegisteredApplications", name, &format!(r"Software\Classes\bogzxo.Hex.File{id}\Capabilities"));
        user.write(&format!(r"Software\Classes\bogzxo.Hex.Photo{id}\shell\open\command"), "", &format!("\"{root}\\Hex.exe\" --photo \"%1\""));
        user.write(&format!(r"Software\bogzxo\{photos}\Capabilities"), "ApplicationName", &photos);
        user.write(r"Software\RegisteredApplications", &photos, &format!(r"Software\bogzxo\{photos}\Capabilities"));
        for ending in [".rs", ".hor", ".json"] {
            user.write(&format!(r"Software\Classes\{ending}\OpenWithProgids"), &format!("bogzxo.Hex.File{id}"), "");
        }
        user.write(r"Software\Classes\.png\OpenWithProgids", &format!("bogzxo.Hex.Photo{id}"), "");
        for (menu, what) in MENUS {
            user.write(&format!(r"Software\Classes\{menu}\{verb}\command"), "", &format!("\"{root}\\Hex.exe\" \"{what}\""));
        }
        user.write(&format!(r"Software\Classes\AppUserModelId\bogzxo.Hex.Dawn{id}"), "IconUri", &format!(r"{root}\Assets\hex_icon.png"));
        if !dev {
            user.write(r"Software\Classes\hex\shell\open\command", "", &open);
            user.write(r"Software\Classes\Applications\Hex.exe", "HexExecutable", &format!(r"{root}\Hex.exe"));
            user.write(&format!(r"Software\Classes\CLSID\{EARLIER_TERMINAL}\LocalServer32"), "", &format!("\"{root}\\Hex.exe\" --dusk"));
            user.write(r"Software\Hex\DefaultTerminal", "DelegationConsole", "{before}");
            user.write(r"Software\Hex\DefaultTerminal", "DelegationTerminal", "");
            for name in ["DelegationConsole", "DelegationTerminal"] {
                user.write(r"Console\%%Startup", name, EARLIER_TERMINAL);
            }
        }
    }

    /// What others have in the same places.
    fn enter_others(user: &User) {
        user.write(r"Software\Classes\.rs", "", "Their.File");
        user.write(r"Software\Classes\.json\OpenWithProgids", "Their.File", "");
        user.write(r"Software\RegisteredApplications", "Theirs", r"Software\Theirs\Capabilities");
        user.write(r"Software\Microsoft\Windows\CurrentVersion\Run", "Theirs", "theirs.exe");
        user.write(r"Software\Classes\Directory\shell\Theirs\command", "", "theirs.exe");
        user.write(r"Console\%%Startup", "Theirs", "1");
    }

    /// Windows with a registry and folders that are only for this test.
    fn windows(user: &User, folder: &Path) -> Windows {
        let [menu, desktop] = ["menu", "desktop"].map(|name| folder.join(name));
        for folder in [&menu, &desktop] {
            std::fs::create_dir_all(folder).unwrap();
        }
        Windows { user: user.0.open_subkey_with_flags("", KEY_ALL_ACCESS).unwrap(), menu: Ok(menu), desktop: Ok(desktop), tells: false }
    }

    fn entries(root: &Path) -> Entries {
        Entries { root: root.into(), version: "5.0.0".into(), kilobytes: 337_000, start_menu: true, desktop: true, search_path: true, files: true, images: false, explorer: true, endings: vec![".rs".into(), ".json".into()] }
    }

    #[test]
    #[ignore = "it writes below a key of its own into the registry of whoever runs it"]
    fn everything_that_is_entered_is_there_and_goes_again() {
        let (user, folder) = (User::new("entered"), tempfile::tempdir().unwrap());
        let (system, root) = (windows(&user, folder.path()), folder.path().join("Hex with spaces"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(program(&root), "program").unwrap();
        enter_others(&user);
        let mut path = r"C:\Tools;%USERPROFILE%\bin".to_reg_value();
        path.vtype = REG_EXPAND_SZ;
        user.0.create_subkey("Environment").unwrap().0.set_raw_value("Path", &path).unwrap();
        let values = || -> Vec<String> { user.all().into_iter().filter(|line| line.contains('|')).collect() };
        let before = values();
        let links = [folder.path().join("menu/HexRS.lnk"), folder.path().join("desktop/HexRS.lnk")];
        let wanted = entries(&root);
        // Twice, as every update does it again.
        system.enter(&wanted).unwrap();
        let once = values();
        system.enter(&wanted).unwrap();
        assert_eq!(values(), once);
        for link in &links {
            with_com(|| Ok(assert_eq!(read_shortcut(link)?, program(&root)))).unwrap();
        }
        assert_eq!(system.installed(), Some(root.clone()));
        let is = |path: &str, name: &str, expected: &str| assert_eq!(text(&user.0, path, name).as_deref(), Some(expected), "{path} {name}");
        let program = program(&root).display().to_string();
        is(APP, "DisplayName", "HexRS");
        is(APP, "DisplayVersion", "5.0.0");
        is(APP, "UninstallString", &format!("\"{}\" --uninstall --into \"{}\"", root.join("HexRS-Setup.exe").display(), root.display()));
        is(r"Software\Classes\.hor", "", "HexRS.hor");
        is(r"Software\Classes\HexRS.hor\shell\open\command", "", &format!("\"{program}\" \"%1\""));
        is(r"Software\Classes\Directory\Background\shell\HexRS\command", "", &format!("\"{program}\" \"%V\""));
        is(r"Software\Classes\.rs", "", "Their.File");
        is("Environment", "Path", &format!(r"{}\bin;C:\Tools;%USERPROFILE%\bin", root.display()));
        assert_eq!(user.0.open_subkey("Environment").unwrap().get_raw_value("Path").unwrap().vtype, REG_EXPAND_SZ, "the names in it have to be filled in by Windows");

        // Somebody who switches a part off gets only that one taken away.
        system.enter(&Entries { desktop: false, explorer: false, endings: vec![".rs".into()], ..wanted.clone() }).unwrap();
        assert!(links[0].is_file() && !links[1].exists());
        let now = values();
        assert!(!now.iter().any(|line| line.contains("Open in Hex")) && !now.iter().any(|line| line.contains(r".json\OpenWithProgids|HexRS")), "{now:#?}");
        // Another installation isn't touched, and this one leaves nothing.
        system.withdraw(&folder.path().join("another")).unwrap();
        assert_eq!(values(), now);
        assert!(links[0].is_file());
        system.withdraw(&root).unwrap();
        assert_eq!(values(), before);
        assert!(!links[0].exists());
        system.withdraw(&root).unwrap();
    }

    #[test]
    #[ignore = "it writes below a key of its own into the registry of whoever runs it"]
    fn the_shortcuts_of_the_earlier_hex_go_and_those_of_others_stay() {
        let (user, folder) = (User::new("links"), tempfile::tempdir().unwrap());
        let (system, root) = (windows(&user, folder.path()), folder.path().join("Programs").join("Hex"));
        let (menu, desktop) = (folder.path().join("menu"), folder.path().join("desktop"));
        std::fs::create_dir_all(root.join("installer")).unwrap();
        std::fs::create_dir_all(menu.join("Hex")).unwrap();
        let (hex, setup, others) = (root.join(earlier::PROGRAM), root.join("installer").join(earlier::INSTALLER), folder.path().join("theirs.exe"));
        for file in [&hex, &setup, &others] {
            std::fs::write(file, "program").unwrap();
        }
        let link = |file: PathBuf, target: &Path| with_com(|| write_shortcut(&file, target, folder.path())).unwrap();
        link(menu.join("Hex/Hex.lnk"), &hex);
        link(menu.join("Hex/Uninstall Hex.lnk"), &setup);
        link(desktop.join("Hex.lnk"), &hex);
        link(desktop.join("Dusk.lnk"), &others);
        system.withdraw_earlier(&root).unwrap();
        assert!(!menu.join("Hex").exists() && !desktop.join("Hex.lnk").exists());
        assert!(desktop.join("Dusk.lnk").is_file(), "it has the name, but leads to another program");
    }

    const ROOT: &str = r"C:\Users\kim\AppData\Local\Programs\Hex";

    #[test]
    #[ignore = "it writes below a key of its own into the registry of whoever runs it"]
    fn the_entries_of_the_earlier_hex_go_and_those_of_others_stay() {
        let (user, expected) = (User::new("all"), User::new("expected"));
        enter_others(&user);
        enter_others(&expected);
        enter_earlier(&user, ROOT, false);
        enter_earlier(&user, &format!("{ROOT} Dev"), true);
        user.write("Environment", "Path", &format!(r"C:\Tools;{ROOT};%USERPROFILE%\bin"));
        assert_eq!(endings_of_earlier(&user.0, Path::new(ROOT)), [".hor", ".json", ".rs"]);
        // Windows takes no notice of how a path is written.
        assert!(entries_of_earlier(&user.0, Path::new(&ROOT.to_uppercase())).0);
        let left = user.all();
        assert!(!left.iter().any(|line| line.to_lowercase().contains(r"programs\hex\")), "{left:#?}");
        assert!(left.iter().any(|line| line.contains(r"Programs\Hex Dev\Hex.exe")), "the other one went too");
        entries_of_earlier(&user.0, Path::new(&format!("{ROOT} Dev"))).1.unwrap();
        expected.write("Environment", "Path", r"C:\Tools;%USERPROFILE%\bin");
        expected.write(r"Console\%%Startup", "DelegationConsole", "{before}");
        // Empty keys of nobody are no harm. Every value is as it was.
        let values = |user: &User| -> Vec<String> { user.all().into_iter().filter(|line| line.contains('|')).collect() };
        assert_eq!(values(&user), values(&expected));
        let (changed, done) = entries_of_earlier(&user.0, Path::new(ROOT));
        assert!(!changed && done.is_ok(), "it found something the second time");
    }

    #[test]
    #[ignore = "it writes below a key of its own into the registry of whoever runs it"]
    fn an_installation_in_another_folder_keeps_its_entries() {
        let user = User::new("other");
        enter_earlier(&user, r"D:\Tools\Hex", false);
        user.write("Environment", "Path", r"D:\Tools\Hex");
        let before = user.all();
        for root in [ROOT, r"D:\Tools", r"D:\Tools\Hex2", r"D:\Tools\He"] {
            entries_of_earlier(&user.0, Path::new(root)).1.unwrap();
            assert!(endings_of_earlier(&user.0, Path::new(root)).is_empty());
        }
        assert_eq!(user.all(), before);
    }
}
