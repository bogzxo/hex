//! Puts a release together and signs it. It sends nothing, see `packaging/RELEASE.md`.

use std::path::PathBuf;

#[cfg(windows)]
use hexrs_setup::keys;
use hexrs_setup::list::PLATFORM;
use hexrs_setup::names::Name;
use hexrs_setup::release::{Order, RELEASES, check_credits, finish, list, published};

const HELP: &str = "\
hexrs-pack list --plan packaging/modules.json --changes CHANGELOG.md --version 5.0.0 --date 2027-01-03
           --files FOLDER [--files FOLDER]... --kept FOLDER --to FOLDER [--platform linux-x64] [--level 19] [--trial yes]
    packs the files and writes the list, which then has to be signed. A trial has its downloads beside the list.
    Each system has folders of its own for --kept and --to

hexrs-pack credits --files FOLDER
    checks the asset credits in one unpacked module

hexrs-pack sign --to FOLDER --kept FOLDER --keys FOLDER [--name spare]
    looks for private keys in everything that was packed and signs the list. A release for the public takes only a key that is
    built in, and a trial only one that was made for tests

hexrs-pack sign-file --files FILE [--files FILE]... --keys FOLDER [--name spare] [--trial yes]
    signs downloads that no installer reads, such as the archive for Linux, each into a file beside it

hexrs-pack finish --plan packaging/modules.json --to FOLDER --installer hexrs-setup-window.exe [--starter hexrs-start-window.exe]
    checks the signature and makes the installers. For Windows it makes the package for Hex up to 4.0.9 too and needs the starter for it,
    for macOS and Linux the file with the version, which has to be signed with sign-file

hexrs-pack keys --to FOLDER --copy FOLDER [--trial yes]
    makes the two pairs of keys and prints the public ones, which belong into KEYS in setup/src/list.rs

hexrs-pack check --keys FOLDER [--keys FOLDER]
    reads both private keys in every folder, signs a text with each and prints the public ones that accept it

hexrs-pack password --keys FOLDER [--keys FOLDER]
    asks for a password for both keys, in every folder that has them, and deletes the random ones

hexrs-pack change --keys FOLDER --to FOLDER --kept FOLDER [--name spare]
    lets the keys in --to count from the next release on. It prints what has to be added to setup/src/key_changes.txt

hexrs-pack search --files FOLDER [--files FOLDER]... --keys FOLDER
    looks for these keys and their passwords in every file of the other folders";

fn main() {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    if let Err(why) = run(&arguments) {
        eprintln!("{why}");
        std::process::exit(1);
    }
}

fn run(arguments: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let (what, rest) = arguments.split_first().ok_or(HELP)?;
    if rest.len() % 2 != 0 {
        return Err(HELP.into());
    }
    let known = ["--plan", "--changes", "--version", "--date", "--files", "--kept", "--to", "--level", "--installer", "--starter", "--trial", "--keys", "--copy", "--name", "--platform"];
    let given: Vec<_> = rest.as_chunks::<2>().0.iter().map(|pair| (pair[0].as_str(), pair[1].as_str())).collect();
    if let Some((name, _)) = given.iter().find(|(name, _)| !known.contains(name)) {
        return Err(format!("{name} isn't known\n\n{HELP}").into());
    }
    let all = |name: &str| given.iter().filter(|(own, _)| *own == name).map(|(_, value)| *value).collect::<Vec<_>>();
    let one = |name: &str| all(name).pop().ok_or_else(|| format!("{name} is missing\n\n{HELP}"));
    let path = |name: &str| one(name).map(PathBuf::from);
    #[cfg(windows)]
    let name = all("--name").pop().unwrap_or(keys::NAMES[0]);
    match what.as_str() {
        "credits" => {
            let folder = path("--files")?;
            check_credits(&folder)?;
            println!("The credits in {} cover its files", folder.display());
        }
        "list" => {
            let is_trial = !all("--trial").is_empty();
            let platform = all("--platform").pop().unwrap_or(PLATFORM);
            let order = Order {
                platform: platform.into(),
                address: (!is_trial).then(|| one("--version").map(|version| format!("{RELEASES}/v{version}"))).transpose()?,
                plan: path("--plan")?,
                changes: path("--changes")?,
                version: Name::new(one("--version")?)?,
                date: one("--date")?.into(),
                files: all("--files").into_iter().map(PathBuf::from).collect(),
                kept: path("--kept")?,
                to: path("--to")?,
                level: all("--level").pop().map_or(Ok(19), str::parse)?,
            };
            let list = list(&order)?;
            println!("Hex {}, number {}", list.version, list.serial);
            for module in &list.modules {
                let disk: u64 = module.files.iter().map(|entry| entry.size).sum();
                let load: u64 = list.packs.iter().filter(|pack| pack.from.is_none() && pack.files.iter().any(|file| module.files.iter().any(|entry| entry.sha256 == *file))).map(|pack| pack.size).sum();
                println!("  {:<26} {:>4} files, {:>6.1} MB, {:>6.1} MB to load", module.name, module.files.len(), disk as f64 / 1e6, load as f64 / 1e6);
            }
            let changes: Vec<_> = list.packs.iter().filter(|pack| pack.from.is_some()).map(|pack| pack.size).collect();
            println!("  {} downloads with only what changed, {:.1} MB", changes.len(), changes.iter().sum::<u64>() as f64 / 1e6);
            println!("Now {} has to be signed", order.to.join(published(platform)).display());
        }
        "finish" => {
            let plan = path("--plan")?;
            let to = path("--to")?;
            let signed = finish(&plan, &to, &path("--installer")?, all("--starter").pop().map(PathBuf::from).as_deref(), &hexrs_setup::world()?.0)?;
            println!("Hex {} is ready in {}. Its tag is v{}", signed.list().version, to.display(), signed.list().version);
        }
        #[cfg(windows)]
        "sign" => {
            let list = keys::sign(&path("--to")?, &path("--kept")?, &path("--keys")?, name)?;
            println!("Hex {}, number {} is signed", list.version, list.serial);
        }
        #[cfg(windows)]
        "sign-file" => {
            let files = all("--files");
            if files.is_empty() {
                return Err(HELP.into());
            }
            for file in files {
                keys::sign_file(file.as_ref(), &path("--keys")?, name, !all("--trial").is_empty())?;
                println!("{file} is signed");
            }
        }
        #[cfg(windows)]
        "keys" => {
            print_keys(&keys::make(&path("--to")?, &path("--copy")?, !all("--trial").is_empty())?);
            println!("Each key was read from both folders again and signed a text that its public key accepts");
        }
        #[cfg(windows)]
        "check" => {
            let public = keys::check(&path("--keys")?)?;
            for more in all("--keys") {
                if keys::check(more.as_ref())? != public {
                    return Err("The folders have different keys".into());
                }
            }
            print_keys(&public);
            println!("Each key signed a text that its public key accepts");
        }
        #[cfg(windows)]
        "password" => {
            let places: Vec<_> = all("--keys").into_iter().map(PathBuf::from).collect();
            if places.is_empty() {
                return Err(HELP.into());
            }
            let password = rpassword::prompt_password("New password for both keys: ")?;
            if password != rpassword::prompt_password("Once more: ")? {
                return Err("These were two different ones. Nothing was changed".into());
            }
            keys::own_password(&places, &password)?;
            println!("Both keys use the new password. It can't be recovered, so store it safely");
        }
        #[cfg(windows)]
        "change" => print!("{}", keys::next(&path("--keys")?, name, &path("--to")?, &path("--kept")?)?),
        #[cfg(windows)]
        "search" => {
            let keys = path("--keys")?;
            for folder in all("--files") {
                keys::nothing_secret(folder.as_ref(), Some(&keys))?;
            }
            println!("Nothing of the keys is in there");
        }
        _ => return Err(HELP.into()),
    }
    Ok(())
}

#[cfg(windows)]
fn print_keys(public: &[String; 2]) {
    keys::NAMES.iter().zip(public).for_each(|(name, key)| println!("{name:<6} {key}"));
}

#[cfg(test)]
mod tests {
    #[test]
    fn finishing_requires_the_plan() {
        let arguments = ["finish", "--to", "publish", "--installer", "setup"].map(str::to_owned);
        assert!(super::run(&arguments).unwrap_err().to_string().starts_with("--plan is missing"));
    }
}
