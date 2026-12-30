//! What the pages call things on this system.

/// A switch: its name for the command line, its label, and what there is to know about it.
pub type Switch = (&'static str, &'static str, &'static str);

pub struct Texts {
    /// The switches that this system has a use for.
    pub switches: &'static [Switch],
    /// What is behind "Options".
    pub options: &'static str,
    /// Somebody can choose the folder. On macOS the app only knows the usual one.
    pub chooses_folder: bool,
    /// What finds Hex, and whether it is there without its switch.
    pub start: (&'static str, bool),
    /// An uninstall has removed this.
    pub removed: &'static str,
    /// Where deleted files go.
    pub trash: (&'static str, &'static str),
    /// An installed Hex without this installer.
    pub earlier: Earlier,
    /// What isn't needed after the installation.
    pub leftover: &'static str,
}

pub struct Earlier {
    pub replaced: &'static str,
    pub removed_later: &'static str,
    pub unchanged: &'static str,
}

const WINDOWS: Texts = Texts {
    switches: &[
        ("start-menu", "Start menu shortcut", ""),
        ("desktop", "Desktop shortcut", ""),
        ("command", "Add hex and hidl to PATH", "Open terminals need a restart"),
        ("files", "Open .hor files with Hex", ""),
        ("images", "Add Hex to \"Open with\" for images", "The default app for images is unchanged"),
        ("explorer", "Add \"Open in Hex\" to the context menu", "For files and folders in File Explorer"),
    ],
    options: "Shortcuts, PATH, updates",
    chooses_folder: true,
    start: ("Start menu", false),
    removed: "Shortcuts and PATH",
    trash: ("Move to Recycle Bin", "In Recycle Bin"),
    earlier: Earlier {
        replaced: "Replaces the installed Hex 4. Its settings are imported, and projects aren't changed.",
        removed_later: "Hex 4 is removed after the first successful start of this version. Its settings and history are kept.",
        unchanged: "The installed Hex 4 isn't changed and can still be used.",
    },
    leftover: "HexRS-Setup.exe can be deleted.",
};

/// On macOS and Linux it is a Hex up to 5.1 with the same settings.
const SAME_SETTINGS: Earlier = Earlier {
    replaced: "Replaces the installed copy of Hex. Settings and projects aren't changed.",
    removed_later: "The previous copy of Hex is removed after the first successful start of this version. Settings and history are kept.",
    unchanged: "The installed copy of Hex isn't changed and can still be used.",
};

const LINUX: Texts = Texts {
    switches: &[
        ("start-menu", "Application menu entry", ""),
        ("command", "Add the commands hex and hidl", "Links in ~/.local/bin"),
        ("files", "Open .hor files with Hex", ""),
    ],
    options: "Menu entry, commands, updates",
    chooses_folder: true,
    start: ("Application menu", false),
    removed: "Menu entry and commands",
    trash: ("Move to Trash", "In Trash"),
    earlier: SAME_SETTINGS,
    leftover: "The downloaded installer can be deleted.",
};

const MACOS: Texts = Texts {
    switches: &[("command", "Add the commands hex and hidl", "Links in ~/.local/bin")],
    options: "Commands, updates",
    chooses_folder: false,
    start: ("Applications", true),
    removed: "App and commands",
    trash: ("Move to Trash", "In Trash"),
    earlier: SAME_SETTINGS,
    leftover: "The disk image can be ejected and deleted.",
};

pub const HERE: Texts = if cfg!(windows) {
    WINDOWS
} else if cfg!(target_os = "macos") {
    MACOS
} else {
    LINUX
};

/// The folder of the commands, if terminals don't look there.
pub fn commands_need_path() -> bool {
    let is_commands = |folder: std::path::PathBuf| std::env::home_dir().is_some_and(|home| folder == home.join(".local/bin"));
    cfg!(unix) && !std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(is_commands))
}
