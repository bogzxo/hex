//! What is known about this copy of Hex and the computer it runs on, for the window About Hex and for the report of a problem.

use horizon::graphics::Card;
use horizon_ui::EventCtx;
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, DetailsEvent, Page, PageImage, PageRow};
use horizon_ui::view::{Asks, Parts, Said, View, ViewModel};

use crate::look::mark;
use horizon_ui::look::icon;

const PAGE: &str = "page";
const FOOT: &str = "foot";
const LICENSES: &str = "licenses";
const COPY: &str = "copy";
const NEW: &str = "new";
const UNKNOWN: &str = "Detecting...";

/// What a button of the window wants, for the program to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wants {
    Copy(String),
    Licenses,
    New,
}

/// What a report of a problem needs. Nothing in it says who somebody is or what they work on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub version: String,
    pub system: String,
    pub graphics: String,
}

impl Facts {
    /// Read once, when the window opens. The graphics card is only known where a frame is made.
    pub fn read() -> Self {
        Self { version: version(), system: system(), graphics: UNKNOWN.to_owned() }
    }

    pub fn knows_card(&self) -> bool {
        self.graphics != UNKNOWN
    }

    pub fn take_card(&mut self, card: &Card) {
        self.graphics = graphics(card);
    }

    /// The same as text, a line for each.
    pub fn report(&self) -> String {
        format!("HexRS {}\nSystem: {}\nGraphics: {}\n", self.version, self.system, self.graphics)
    }
}

/// `5.0.0, release 18`. The change log says which release it is.
fn version() -> String {
    let release = include_str!("../CHANGELOG.md").lines().find_map(|line| line.strip_prefix("## ")?.split_once(", ")).map(|(_, release)| release);
    let build = if cfg!(debug_assertions) { ", debug build" } else { "" };
    release.map_or_else(|| format!("{}{build}", crate::VERSION), |release| format!("{}, {}{build}", crate::VERSION, release.trim()))
}

/// `Windows 11, build 26300, x64`.
fn system() -> String {
    let kind = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "ARM64",
        other => other,
    };
    format!("{}, {kind}", system_name())
}

/// Windows 11 still calls itself Windows 10 where the name stands, so the number of the build decides.
#[cfg(windows)]
fn system_name() -> String {
    use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};
    let current = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let build = current.and_then(|key| key.get_value::<String, _>("CurrentBuild")).ok();
    windows_name(build.as_deref())
}

#[cfg(not(windows))]
fn system_name() -> String {
    if cfg!(target_os = "macos") {
        return "macOS".to_owned();
    }
    let about = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = about.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="));
    name.map_or_else(|| "Linux".to_owned(), |name| name.trim_matches('"').to_owned())
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_name(build: Option<&str>) -> String {
    const ELEVEN: u32 = 22_000;
    let Some(number) = build.and_then(|build| build.trim().parse::<u32>().ok()) else {
        return "Windows".to_owned();
    };
    format!("Windows {}, build {number}", if number >= ELEVEN { 11 } else { 10 })
}

/// `GeForce RTX 3060, DirectX 12, 12 GB`.
fn graphics(card: &Card) -> String {
    let with = match card.backend.to_str() {
        "dx12" => "DirectX 12",
        "vulkan" => "Vulkan",
        "metal" => "Metal",
        "gl" => "OpenGL",
        other => other,
    };
    let memory = card.memory.map(|bytes| format!(", {:.0} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))).unwrap_or_default();
    let shared = card.unified.map(|budget| format!(", {:.1} GiB unified working set", budget.recommended as f64 / 1073741824.0)).unwrap_or_default();
    format!("{}, {with}{memory}{shared}", card.name)
}

/// The window. The program gives it the facts when it opens.
#[derive(Default)]
pub struct About {
    pub facts: Facts,
    /// The size of a pixel of the interface on the display, for a mark with sharp lines.
    pub scale: f32,
    wants: Vec<Wants>,
    asks: Asks,
}

pub type AboutView = View<About>;

impl About {
    pub fn of(facts: Facts) -> Self {
        Self { facts, ..Self::default() }
    }

    pub const fn has_wants(&self) -> bool {
        !self.wants.is_empty()
    }

    pub fn take_wants(&mut self) -> Vec<Wants> {
        std::mem::take(&mut self.wants)
    }

    fn page(&self) -> Page {
        let mut page = Page::new("about", format!("HexRS {}", crate::SHORT_VERSION), "IDE for all languages, with the Horizon game engine");
        let pixels = (icon::MARK * self.scale.max(1.0)).round() as u32;
        page.image = mark::ICON.drawing(pixels).map(|image| PageImage { image, side: icon::MARK });
        let row = |name: &str, says: &str| Block::Row(PageRow::value(name, says));
        page.blocks = vec![
            row("Version", &self.facts.version),
            row("System", &self.facts.system),
            row("Graphics", &self.facts.graphics),
            Block::Row(PageRow::value("License", "MIT").with_tool(Tool::new(LICENSES, "Third-Party Licenses"))),
        ];
        page
    }
}

impl ViewModel for About {
    type Pick = ();

    fn build(&self, parts: &mut Parts) {
        // The window has the ground, with round corners.
        parts.without_ground();
        parts.details(PAGE, self.page());
        let tools = vec![
            Tool::new(COPY, "Copy System Info").with_tip("Copies version, system and graphics card as text"),
            Tool::new(NEW, format!("What's New in {}", crate::SHORT_VERSION)),
        ];
        parts.foot(FOOT, "", tools);
    }

    fn heard(&mut self, _part: &'static str, said: Said, _ctx: &mut EventCtx) {
        let (Said::Pressed(button) | Said::Details(DetailsEvent::Pressed(button))) = said else {
            return;
        };
        self.wants.extend(match &*button {
            COPY => Some(Wants::Copy(self.facts.report())),
            LICENSES => Some(Wants::Licenses),
            NEW => Some(Wants::New),
            _ => None,
        });
    }

    fn asks(&mut self) -> &mut Asks {
        &mut self.asks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_has_the_release_of_the_change_log() {
        let version = version();
        assert!(version.starts_with(&format!("{}, release ", crate::VERSION)), "{version}");
    }

    #[test]
    fn windows_is_told_by_its_build() {
        assert_eq!(windows_name(Some("26300")), "Windows 11, build 26300");
        assert_eq!(windows_name(Some("19045")), "Windows 10, build 19045");
        assert_eq!(windows_name(Some("what")), "Windows");
        assert_eq!(windows_name(None), "Windows");
    }

    #[test]
    fn a_report_has_the_three_facts_and_nothing_else() {
        let facts = Facts { version: "5.0.0, release 18".to_owned(), system: "Windows 11".to_owned(), graphics: "A card, Vulkan".to_owned() };
        assert_eq!(facts.report(), "HexRS 5.0.0, release 18\nSystem: Windows 11\nGraphics: A card, Vulkan\n");
        // The name of who is signed in stands in many paths and settings.
        let real = Facts::read().report();
        for name in ["USERNAME", "USER", "COMPUTERNAME"].iter().filter_map(|name| std::env::var(name).ok()).filter(|name| name.len() > 3) {
            assert!(!real.contains(&name), "{real}");
        }
    }
}
