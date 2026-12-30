//! The command line without a window, for scripts and for the entry in the list of apps. The window uses the same functions.

use std::io::Write;

use crate::earlier::Handover;
use crate::fault::{Fault, Result, size};
use crate::install::Done;
use crate::list::Trust;
use crate::order::{self, Look, OPTIONS, Order, Outcome, What};
use crate::source::{Event, Talk};
use crate::state::Home;

const HELP: &str = "\
Usage: HexRS-Setup --quiet [action] [options]

Without an action it installs Hex, or updates it to the newest version.

Actions:
  --modules a,b      install exactly these modules and their dependencies
  --everything       install all modules
  --check            check for updates. Exit code 0 if there is one, 3 if not
  --update           download the newest version with the same modules. Applied at the next start of Hex
  --add a,b          add modules
  --remove a,b       remove modules and the modules that depend on them
  --repair           verify all files against the signed list and download missing or damaged ones
  --go-back          use the previous version from the next start on
  --uninstall        uninstall Hex. Settings and projects are kept
  --finish           list this version in the system and remove the earlier Hex, if this version has run since it was installed. Hex does this on its own
  --list             list the installed version and all modules
  --set              only change the integration options that are given
  --status           print the state as one line of JSON. --third, --daily or --now also checks for an update and downloads it.
                     --started counts a start of Hex, --third checks at every third one

Options:
  --into FOLDER      installation folder, on Windows and Linux
  --from SOURCE      URL, path of a signed list, or offline installer
  --take-over FOLDER replace the Hex in this folder, which came without an installer. It is removed after the new version has run once
  --settings recycle with --uninstall, also move settings and the Time Machine to the Recycle Bin or the trash

Integration, each with its opposite, such as --files and --no-files:
  --start-menu       Start menu shortcut, on Linux the application menu entry (default)
  --desktop          desktop shortcut, on Windows
  --command          hex and hidl commands in the terminal (default)
  --files            open .hor files with Hex, on Windows and Linux (default)
  --images           list Hex under Open With for images, on Windows
  --explorer         add Open in Hex to the context menu of files and folders, on Windows
  --look             check for updates at every third start (default)
  --load             download updates in the background (default)

An installed Hex 4, or one from an archive for Linux or a disk image for macOS, is replaced: it is removed after the new version has run once. Its settings are kept.

Exit codes:
  0  success                        23  Hex is running
  1  a file couldn't be changed     24  the folder doesn't contain Hex
  2  invalid command line           25  another installer is running
  3  no update available            26  no previous version, or files are missing
 20  signature or checksum invalid  27  canceled
 21  not enough disk space
 22  no connection
";

/// Reads a command line.
pub fn read(arguments: &[String]) -> std::result::Result<Order, String> {
    let mut order = Order::default();
    let mut chosen = Vec::new();
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let (name, mut value) = argument.split_once('=').map_or((argument.as_str(), None), |(name, value)| (name, Some(value.to_owned())));
        let mut next = || value.take().or_else(|| rest.next().cloned()).filter(|value| !value.is_empty()).ok_or_else(|| format!("{name} needs a value"));
        let several = |text: String| -> Vec<String> { text.split(',').map(|id| id.trim().to_owned()).filter(|id| !id.is_empty()).collect() };
        let mut what = |what: What| {
            chosen.push(name.to_owned());
            what
        };
        match name {
            "--quiet" => {}
            "--check" => order.what = what(What::Check),
            "--update" => order.what = what(What::Update),
            "--repair" => order.what = what(What::Repair),
            "--go-back" => order.what = what(What::GoBack),
            "--uninstall" => order.what = what(What::Uninstall),
            "--finish" => order.what = what(What::Finish),
            "--list" => order.what = what(What::List),
            "--status" => order.what = what(What::Status),
            "--set" => order.what = what(What::Options),
            "--third" => order.look = Look::Third,
            "--daily" => order.look = Look::Daily,
            "--now" => order.look = Look::Now,
            "--ran" => order.ran = true,
            "--started" => order.started = true,
            "--modules" => order.modules = Some(several(next()?)),
            "--everything" => order.everything = true,
            "--add" => (order.what, order.add) = (What::Change, several(next()?)),
            "--remove" => (order.what, order.remove) = (What::Change, several(next()?)),
            "--into" => order.into = Some(next()?.into()),
            "--from" => order.from = Some(next()?),
            "--take-over" => order.replaces = Some(next()?.into()),
            "--after" => order.after = Some(next()?.into()),
            "--settings" => {
                order.recycle_settings = match next()?.as_str() {
                    "keep" => false,
                    "recycle" => true,
                    other => return Err(format!("Invalid value for --settings: {other}. Use keep or recycle")),
                }
            }
            _ => match OPTIONS.iter().find(|option| name.strip_prefix("--").is_some_and(|name| name.strip_prefix("no-").unwrap_or(name) == **option)) {
                Some(option) => order.options.push((option, !name.starts_with("--no-"))),
                None => return Err(format!("Unknown option {name}")),
            },
        }
        if value.is_some() {
            return Err(format!("{name} takes no value"));
        }
    }
    let changes = !order.add.is_empty() || !order.remove.is_empty();
    if chosen.len() + usize::from(changes) + usize::from(order.modules.is_some()) + usize::from(order.everything) > 1 {
        return Err("Only one action is allowed".into());
    }
    Ok(order)
}

/// Writes what happens as plain lines.
struct Lines<'a>(&'a mut dyn Write);

impl Talk for Lines<'_> {
    fn say(&mut self, event: Event<'_>) {
        let _ = match event {
            // A script has no use for every byte.
            Event::Loaded { .. } | Event::BundleDownload(_) => Ok(()),
            Event::Waits { seconds, why } => writeln!(self.0, "no connection: {why}. Retrying in {seconds} s"),
            Event::InPlace(id) => writeln!(self.0, "{id} installed"),
            Event::Gone(id) => writeln!(self.0, "{id} removed"),
            Event::Note(text) => writeln!(self.0, "{text}"),
        };
    }
}

/// Runs a command line and gives back the exit code.
pub fn main(arguments: &[String], out: &mut dyn Write, faults: &mut dyn Write) -> i32 {
    if arguments.iter().any(|argument| ["--help", "-h", "/?"].contains(&argument.as_str())) {
        let _ = write!(out, "{HELP}");
        return 0;
    }
    let done = match Handover::read(arguments) {
        Some(handover) => crate::world().and_then(|(trust, system)| order::hand_over(&handover, arguments, &trust, &*system, &mut Lines(out)).map(|outcome| say(outcome, out))),
        None => {
            let order = match read(arguments) {
                Ok(order) => order,
                Err(why) => {
                    let _ = writeln!(faults, "{why}. See HexRS-Setup --help.");
                    return 2;
                }
            };
            crate::world().and_then(|(trust, system)| match order.what {
                What::List => list(&order::home_of(&order)?, &trust, out),
                _ => order::perform(&order, arguments, &trust, &*system, &mut Lines(out)).map(|outcome| say(outcome, out)),
            })
        }
    };
    done.unwrap_or_else(|fault| {
        let _ = writeln!(faults, "{fault}");
        fault.code()
    })
}

/// Says how it went, and gives back the exit code.
fn say(outcome: Outcome, out: &mut dyn Write) -> i32 {
    let _ = match outcome {
        Outcome::Newer(offer) => writeln!(out, "Update available: {} ({} to download)", offer.version, size(offer.load)),
        Outcome::Newest(version) => {
            let _ = writeln!(out, "{version} is up to date");
            return 3;
        }
        Outcome::Is(Done::Nothing, version, _) => writeln!(out, "Hex {version} is already installed, no changes"),
        Outcome::Is(Done::Now, version, root) => writeln!(out, "Hex {version} installed in {}", root.display()),
        Outcome::Is(Done::NextStart, version, _) => writeln!(out, "Hex {version} is ready and is used from the next start on"),
        Outcome::Uninstalled(left) => {
            let _ = writeln!(out, "Hex uninstalled");
            for file in &left.files {
                let _ = writeln!(out, "kept, not part of Hex: {}", file.display());
            }
            left.settings.map_or(Ok(()), |settings| writeln!(out, "settings kept in {}", settings.display()))
        }
        Outcome::EarlierGone(root) => writeln!(out, "Hex 4 uninstalled. Settings kept in {}", root.display()),
        Outcome::Status(status) => writeln!(out, "{}", serde_json::to_string(&status).expect("plain data")),
        Outcome::Outside => Ok(()),
    };
    0
}

fn list(home: &Home, trust: &Trust, out: &mut dyn Write) -> Result<i32> {
    let state = home.state(trust)?;
    let name = state.current.as_ref().ok_or_else(|| Fault::NotInstalled(home.root().into()))?;
    let (signed, set) = (home.stored(name, trust)?, state.sets.get(name).cloned().unwrap_or_default());
    let _ = writeln!(out, "Hex {} in {}", set.version, home.root().display());
    for module in &signed.list().modules {
        let bytes = module.files.iter().map(|entry| entry.size).sum();
        let _ = writeln!(out, "{} {:<12} {:>8}  {}", if set.modules.contains(&module.id) { "+" } else { "-" }, module.id, size(bytes), module.about);
    }
    let version = |name: &Option<crate::names::Name>| name.as_ref().and_then(|name| state.sets.get(name)).map(|set| set.version.clone());
    if let Some(next) = version(&state.next) {
        let _ = writeln!(out, "from the next start on: {next}");
    }
    if let Some(before) = version(&state.before) {
        let _ = writeln!(out, "previous version: {before}");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(line: &str) -> std::result::Result<Order, String> {
        read(&line.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
    }

    #[test]
    fn a_command_line_is_read() {
        let install = order("--quiet --modules engine,browser --into D:/Tools/HexRS --no-start-menu --desktop").unwrap();
        assert_eq!((install.what, install.modules.unwrap(), install.into), (What::Install, vec!["engine".to_owned(), "browser".into()], Some("D:/Tools/HexRS".into())));
        assert_eq!(install.options, [("start-menu", false), ("desktop", true)]);
        let change = order("--quiet --add=engine --remove hidl").unwrap();
        assert_eq!((change.what, change.add, change.remove), (What::Change, vec!["engine".to_owned()], vec!["hidl".to_owned()]));
        assert!(order("--uninstall --settings recycle").unwrap().recycle_settings);
        assert!(!order("--uninstall").unwrap().recycle_settings, "without being asked the settings stay");
    }

    #[test]
    fn a_wrong_command_line_does_nothing() {
        for bad in ["--unistall", "install", "--into", "--into=", "--uninstall --repair", "--update --add engine", "--settings delete", "--repair=yes", "--modules hidl --everything"] {
            assert!(order(bad).is_err(), "{bad} went through");
        }
        let (mut out, mut faults) = (Vec::new(), Vec::new());
        assert_eq!(main(&["--unistall".into()], &mut out, &mut faults), 2);
        assert!(out.is_empty() && !faults.is_empty());
    }
}
