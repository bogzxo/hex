//! What a control does, so that a page can be made anew and the keyboard stays where it was.

/// How much somebody wants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kit {
    #[default]
    Everything,
    Code,
    Own,
}

/// The parts of the window of an installation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Modules,
    Update,
    Shortcuts,
    Installation,
}

impl Tab {
    pub const ALL: [Self; 4] = [Self::Modules, Self::Update, Self::Shortcuts, Self::Installation];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Modules => "Modules",
            Self::Update => "Update",
            Self::Shortcuts => "Shortcuts",
            Self::Installation => "This Installation",
        }
    }
}

/// See the module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Kit(Kit),
    Module(String),
    Folder,
    More,
    /// One of the switches, by the name that the command line has for it.
    Switch(&'static str),
    Back,
    Install,
    /// Asks the address once more.
    Reload,
    Cancel,
    TryNow,
    WithoutRest,
    StartHex,
    OpenFolder(std::path::PathBuf),
    /// The strip with the tabs, and one of them.
    Tabs,
    Tab(Tab),
    Apply,
    Update,
    Skip,
    AskGoBack,
    Repair,
    AskUninstall,
    /// Whether the settings stay.
    Settings(bool),
    Uninstall,
    /// The careful answer to that.
    Keep,
    Copy,
    TryAgain,
    ChooseModules,
    Close,
}
