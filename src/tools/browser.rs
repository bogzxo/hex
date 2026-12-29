//! The page of a web project in the debugger: the installed browser that shows it, and what js-debug is told.
//!
//! The browser runs with a profile that belongs to Hex, so the bookmarks, passwords and sessions of the person stay out of it.
//! js-debug talks to it through a pipe, so no port is open for others. js-debug knows Chrome, Edge and what is built from
//! Chromium. Firefox has another debugger.

use std::path::{Path, PathBuf};

use horizon_tooling::DebugSession;
use serde_json::{Value, json};

use super::addresses::Addresses;
use super::catalog::locate_on_path;

/// The variable from which WebView2, the browser in the window of a program on Windows, takes arguments.
pub const WEBVIEW2_ARGUMENTS: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";

/// What is said where none is installed.
pub const NONE_INSTALLED: &str = "Breakpoints in the page need Google Chrome, Microsoft Edge or Chromium, and none of them is installed.";

/// A web page that is debugged with its server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The folder that the server serves, for the way from an address to a file.
    pub root: PathBuf,
    /// Where the browser keeps its own things. `None` takes a new folder each time.
    pub profile: Option<PathBuf>,
    /// The program has a browser in its window, such as Electron, and that listens here for the debugger. Without one an installed
    /// browser is started.
    pub port: Option<u16>,
    /// Its address, where nothing has to be started before it. The browser is then what the debugger starts.
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    pub name: &'static str,
    /// What js-debug calls it.
    kind: &'static str,
    pub program: PathBuf,
}

/// Its name, what js-debug calls it, its place below a folder for programs on Windows, its place on macOS and its names on Linux.
type Known = (&'static str, &'static str, &'static str, &'static str, &'static [&'static str]);

const KNOWN: [Known; 3] = [
    ("Google Chrome", "pwa-chrome", "Google/Chrome/Application/chrome.exe", "Google Chrome.app/Contents/MacOS/Google Chrome", &["google-chrome", "google-chrome-stable"]),
    ("Microsoft Edge", "pwa-msedge", "Microsoft/Edge/Application/msedge.exe", "Microsoft Edge.app/Contents/MacOS/Microsoft Edge", &["microsoft-edge", "microsoft-edge-stable"]),
    ("Chromium", "pwa-chrome", "Chromium/Application/chrome.exe", "Chromium.app/Contents/MacOS/Chromium", &["chromium", "chromium-browser"]),
];

impl Browser {
    /// The first one that is installed.
    #[must_use]
    pub fn installed() -> Option<Self> {
        let folders: Vec<PathBuf> = if cfg!(windows) {
            ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].into_iter().filter_map(std::env::var_os).map(PathBuf::from).collect()
        } else if cfg!(target_os = "macos") {
            let own = std::env::var_os("HOME").map(|home| Path::new(&home).join("Applications"));
            std::iter::once(PathBuf::from("/Applications")).chain(own).collect()
        } else {
            Vec::new()
        };
        Self::among(&folders, &|name| locate_on_path(name))
    }

    fn among(folders: &[PathBuf], on_path: &dyn Fn(&str) -> Option<PathBuf>) -> Option<Self> {
        KNOWN.into_iter().find_map(|(name, kind, windows, macos, linux)| {
            let inside = if cfg!(target_os = "macos") { macos } else { windows };
            let program = folders.iter().map(|folder| folder.join(inside)).find(|program| program.is_file());
            let program = program.or_else(|| linux.iter().find_map(|name| on_path(name)))?;
            Some(Self { name, kind, program })
        })
    }
}

/// The code of packages is stepped over, as in the server.
const SKIPPED: [&str; 2] = ["<node_internals>/**", "**/node_modules/**"];

impl Page {
    /// Keeps the profile below `data`, the folder of Hex. Each project has one of its own, as one browser can't be debugged from two
    /// windows, and `whose` tells apart who debugs it.
    pub fn keep_in(&mut self, data: Option<PathBuf>, whose: &str) {
        let key = crate::settings::backup_key_of(Some(&self.root), whose);
        self.profile = data.map(|data| data.join("browser").join(key));
    }

    /// What js-debug is told to go into the window of a program that listens at `port`.
    #[must_use]
    pub fn attach(&self, port: u16) -> Value {
        json!({
            "type": "pwa-chrome",
            "name": "Window",
            "request": "attach",
            "address": "127.0.0.1",
            "port": port,
            "webRoot": self.root,
            // The program may be compiled first.
            "timeout": 120_000,
            "skipFiles": SKIPPED,
        })
    }

    /// What js-debug launches to show `url` in the browser with breakpoints in the code of the page.
    #[must_use]
    pub fn launch(&self, browser: &Browser, url: &str) -> Value {
        let profile = self.profile.as_ref().map_or(Value::Bool(true), |folder| folder.to_string_lossy().into());
        // No test opens a window on the screen of who runs it.
        let arguments: &[&str] = if cfg!(test) { &["--headless=new"] } else { &[] };
        json!({
            "type": browser.kind,
            "name": browser.name,
            "request": "launch",
            "url": url,
            "webRoot": self.root,
            "runtimeExecutable": browser.program,
            "runtimeArgs": arguments,
            "userDataDir": profile,
            "skipFiles": SKIPPED,
        })
    }
}

/// Shows the page of a program that is debugged, once it is known where that is.
#[derive(Debug, Default)]
pub struct Opener {
    page: Option<Page>,
    addresses: Addresses,
    /// The beginnings of the lines that other programs of the session write.
    others: Vec<String>,
}

impl Opener {
    #[must_use]
    pub fn new<'a>(page: Option<Page>, others: impl Iterator<Item = &'a str>) -> Self {
        Self { page, addresses: Addresses::default(), others: others.map(|name| format!("{name} | ")).collect() }
    }

    /// Looks for the address in what the session writes. Only the program with the page says where that is.
    pub fn read(&mut self, text: &str) {
        if self.page.is_some() && !self.others.iter().any(|start| text.starts_with(start)) {
            self.addresses.read(text);
        }
    }

    /// Adds the page to `session` when it can be reached. What comes is a line for the person.
    pub fn open(&mut self, session: &DebugSession) -> Option<String> {
        let port = self.page.as_ref()?.port;
        let url = self.addresses.all().first().cloned();
        if port.is_none() && url.is_none() {
            return None;
        }
        let page = self.page.take()?;
        let (launch, said) = match (port, url, Browser::installed()) {
            (Some(port), ..) => (page.attach(port), "Waiting for the window to debug its page".to_owned()),
            (None, Some(url), Some(browser)) => (page.launch(&browser, &url), format!("Opening {url} in {} with breakpoints in the page", browser.name)),
            (None, url, _) => return Some(format!("{NONE_INSTALLED} Open {} in any browser.", url.unwrap_or_default())),
        };
        drop(session.launch_beside(launch));
        Some(said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page of a server that starts first isn't the one that is meant.
    #[test]
    fn only_the_program_with_the_page_says_where_it_is() {
        let page = Page { root: "web".into(), profile: None, port: None, url: None };
        let mut opener = Opener::new(Some(page), ["api"].into_iter());
        opener.read("api | Uvicorn running on http://127.0.0.1:8000\n");
        assert!(opener.addresses.all().is_empty());
        opener.read("  Local: http://localhost:5173/\n");
        assert_eq!(opener.addresses.all(), ["http://localhost:5173/"]);
    }

    #[test]
    fn the_browser_that_is_installed_gets_a_profile_of_its_own() {
        let folder = tempfile::tempdir().expect("a folder");
        let nowhere = |_: &str| None;
        assert_eq!(Browser::among(&[folder.path().to_owned()], &nowhere), None);
        let inside = if cfg!(target_os = "macos") { KNOWN[1].3 } else { KNOWN[1].2 };
        let program = folder.path().join(inside);
        std::fs::create_dir_all(program.parent().expect("a folder")).expect("a folder");
        std::fs::write(&program, "").expect("a file");
        let edge = Browser::among(&[folder.path().to_owned()], &nowhere).expect("a browser");
        assert_eq!((edge.name, &edge.program), ("Microsoft Edge", &program));
        let page = Page { root: "shop".into(), profile: Some("hex/browser/shop".into()), port: None, url: None };
        let launch = page.launch(&edge, "http://localhost:5173/");
        assert_eq!((launch["type"].as_str(), launch["userDataDir"].as_str(), launch["webRoot"].as_str()), (Some("pwa-msedge"), Some("hex/browser/shop"), Some("shop")));
        assert!(launch.get("port").is_none(), "nothing listens for other programs");

        let attach = page.attach(9300);
        assert_eq!((attach["request"].as_str(), attach["address"].as_str(), attach["port"].as_u64()), (Some("attach"), Some("127.0.0.1"), Some(9300)));

        let linux = |name: &str| (name == "chromium").then(|| PathBuf::from("/usr/bin/chromium"));
        assert_eq!(Browser::among(&[], &linux).map(|browser| browser.name), Some("Chromium"));
    }
}
