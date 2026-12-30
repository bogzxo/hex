//! What an installer changes outside of its folder. It is behind one trait, so that no test ever touches a real profile.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[cfg(all(windows, not(feature = "testing")))]
mod windows;
#[cfg(all(windows, not(feature = "testing")))]
pub use self::windows::Windows;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::Linux;

/// What Windows, macOS or Linux should know about HexRS.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entries {
    /// The chosen folder.
    pub root: PathBuf,
    /// The version for the list of apps.
    pub version: String,
    /// The size for the list of apps, in KB.
    pub kilobytes: u64,
    /// A shortcut in the Start menu.
    pub start_menu: bool,
    /// A shortcut on the desktop.
    pub desktop: bool,
    /// The folder of the commands is in the search path.
    pub search_path: bool,
    /// HexRS opens `.hor` files.
    pub files: bool,
    /// HexRS is offered under "Open with" for images. It never becomes the standard program for them by itself.
    pub images: bool,
    /// "Open in Hex" is in the menu of files and folders.
    pub explorer: bool,
    /// More endings for which it is offered under "Open with".
    pub endings: Vec<String>,
}

/// What HexRS is started with before the path of an image, so that it shows only that image in a window of its own. It is empty until that
/// window is there, and as long as it is empty HexRS isn't offered for images.
pub const IMAGE_ARGUMENT: &str = "";

/// Shortcuts, the search path, the list of apps, the kinds of files and the Recycle Bin.
pub trait System {
    /// The bytes that this user can still write there.
    fn free(&self, folder: &Path) -> io::Result<u64>;

    /// Puts a file or a folder where the user can take it back from.
    fn recycle(&self, path: &Path) -> Result<(), String>;

    /// Makes everything as these entries say, however it was before.
    fn enter(&self, entries: &Entries) -> Result<(), String>;

    /// Takes away what [`System::enter`] did for this folder, and nothing that belongs to somebody else.
    fn withdraw(&self, root: &Path) -> Result<(), String>;

    /// Where HexRS is installed, as [`System::enter`] has said it.
    fn installed(&self) -> Option<PathBuf>;

    /// The folders in which an earlier Hex may be installed, the stable one before the one for developers.
    fn earlier(&self) -> Vec<PathBuf>;

    /// The endings for which the earlier Hex in this folder is offered under "Open with".
    fn earlier_endings(&self, root: &Path) -> Vec<String>;

    /// Takes away the shortcuts and all entries of the earlier Hex in this folder, and nothing that leads to another program.
    fn withdraw_earlier(&self, root: &Path) -> Result<(), String>;
}

/// The search path with this folder at its front. It is there once, whatever was written before, and the rest stays letter by letter.
pub fn path_with(path: &str, folder: &str) -> String {
    let rest = path_without(path, folder);
    if rest.is_empty() { folder.into() } else { format!("{folder};{rest}") }
}

/// The search path without this folder.
pub fn path_without(path: &str, folder: &str) -> String {
    let plain = |entry: &str| entry.trim().trim_matches('"').trim_end_matches(['\\', '/']).to_lowercase();
    if !path.split(';').any(|entry| plain(entry) == plain(folder)) {
        return path.into();
    }
    path.split(';').filter(|entry| plain(entry) != plain(folder)).collect::<Vec<_>>().join(";")
}

/// Where the settings of HexRS are, by the same rules as in HexRS itself.
pub fn settings_folder(root: &Path) -> Option<PathBuf> {
    let named = |name: &str| crate::process::variable(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if let Some(folder) = named("HEX_RUST_DATA_DIR") {
        return Some(folder);
    }
    if let Some(home) = named("HEX_HOME") {
        let data = home.join("data");
        return Some(if data.is_dir() { data } else { home });
    }
    if root.join("data").is_dir() {
        return Some(root.join("data"));
    }
    user_folder().map(|folder| folder.join(if cfg!(target_os = "linux") { "hexrs" } else { "HexRS" }))
}

/// Where programs of this user are put if nobody says otherwise.
pub fn usual_root() -> Option<PathBuf> {
    match std::env::consts::OS {
        "windows" => user_folder().map(|folder| folder.join("Programs").join("HexRS")),
        // Not beside the settings, as an uninstall clears this folder.
        "macos" => user_folder().map(|folder| folder.join("HexRS Versions")),
        _ => home().map(|home| home.join(".local/opt/hexrs")),
    }
}

fn home() -> Option<PathBuf> {
    #[cfg(feature = "testing")]
    return Some(crate::process::variable(crate::testing::HOME).expect("a program for tests runs only in a folder of a test").into());
    #[cfg(not(feature = "testing"))]
    std::env::home_dir()
}

fn user_folder() -> Option<PathBuf> {
    if cfg!(feature = "testing") {
        return home().map(|home| home.join("Local"));
    }
    match std::env::consts::OS {
        "windows" => std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        "macos" => home().map(|home| home.join("Library/Application Support")),
        _ => std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home().map(|home| home.join(".local/share"))),
    }
}

/// macOS, where the starters are all there is so far.
#[cfg(all(target_os = "macos", not(feature = "testing")))]
pub struct Plain;

#[cfg(all(target_os = "macos", not(feature = "testing")))]
impl System for Plain {
    fn free(&self, folder: &Path) -> io::Result<u64> {
        fs4::available_space(folder)
    }

    fn recycle(&self, path: &Path) -> Result<(), String> {
        Err(format!("{} can't be put into the trash yet", path.display()))
    }

    fn enter(&self, _: &Entries) -> Result<(), String> {
        Ok(())
    }

    fn withdraw(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }

    fn installed(&self) -> Option<PathBuf> {
        None
    }

    fn earlier(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn earlier_endings(&self, _: &Path) -> Vec<String> {
        Vec::new()
    }

    fn withdraw_earlier(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_path_keeps_everything_that_isn_t_ours() {
        let ours = r"C:\Users\kim\AppData\Local\Programs\HexRS\bin";
        for path in ["", r"%USERPROFILE%\bin;C:\Tools\;;D:\a b", r"C:\x;", r#""C:\with;semicolon";C:\y"#] {
            let with = path_with(path, ours);
            assert!(with.starts_with(ours));
            assert_eq!(path_with(&with, ours), with, "it is there twice");
            assert_eq!(path_without(&with, ours), path, "it isn't as it was");
            assert_eq!(path_without(path, ours), path);
        }
        let old = r"C:\Users\kim\AppData\Local\Programs\Hex";
        let both = path_with(old, ours);
        assert_eq!(both, format!("{ours};{old}"));
        assert_eq!(path_without(&both, ours), old, "the earlier Hex has its command again");
        assert_eq!(path_without(&format!("{old};{}\\", ours.to_uppercase()), ours), old);
    }
}
