use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use horizon::content::squeezed;
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"HZPAK001";
/// The folder of a pack that holds what the cook adds: its manifest, program and native objects.
pub(super) const META: &str = "__hpak__/";
const ENTRY_FIELDS: usize = 2 + 8 + 8 + 32;

pub(super) type Entries = BTreeMap<String, Vec<u8>>;
/// Files of a game that stay on the disk until they are written into its pack, by their place in it.
pub(super) type Files = BTreeMap<String, PathBuf>;

#[cfg(test)]
fn digest(bytes: &[u8]) -> [u8; 32] {
    crate::modules::sha256_bytes(bytes)
}

pub(super) fn relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '\0'])
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// Counts and sums up what goes through it.
struct Summed<'a, W> {
    out: &'a mut W,
    sum: Sha256,
    length: u64,
}

impl<W: Write> Write for Summed<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.out.write(bytes)?;
        self.sum.update(&bytes[..written]);
        self.length += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Shorter files stay as they are. Whoever reads one gets a whole piece of the disk in any case.
const SHORT: u64 = 4096;

/// Writes the pack of a game: its `entries`, and `files` that are read from the disk one after the other, because a game
/// may have more of them than anybody has memory. With `squeezed` those that get smaller by it are
/// [squeezed](horizon::content::squeezed). A player reads single pages of a mesh out of them all the same.
pub(super) fn write_pack(out: &mut (impl Write + Seek), entries: &Entries, files: &Files, squeezed: bool) -> io::Result<()> {
    let mut names: Vec<&String> = entries.keys().chain(files.keys()).collect();
    names.sort_unstable();
    names.dedup();
    let mut offset = 12u64;
    for name in &names {
        if !relative_path(name) || name.len() > u16::MAX as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid pack entry name",
            ));
        }
        offset += (ENTRY_FIELDS + name.len()) as u64;
    }
    let count = u32::try_from(names.len()).map_err(io::Error::other)?;
    let mut index = Vec::with_capacity(offset as usize);
    index.extend_from_slice(MAGIC);
    index.extend_from_slice(&count.to_le_bytes());
    out.seek(SeekFrom::Start(offset))?;
    for name in names {
        let (mut from, length): (Box<dyn ReadAgain>, u64) = match (entries.get(name), files.get(name)) {
            (Some(bytes), _) => (Box::new(io::Cursor::new(bytes.as_slice())), bytes.len() as u64),
            (None, Some(path)) => {
                let named = |why: io::Error| io::Error::new(why.kind(), format!("{}: {why}", path.display()));
                let file = fs::File::open(path).map_err(named)?;
                let length = file.metadata()?.len();
                (Box::new(file), length)
            }
            (None, None) => continue,
        };
        let mut to = Summed { out: &mut *out, sum: Sha256::new(), length: 0 };
        if !squeezed || length < SHORT || squeezed::squeeze(&mut from, &mut to)?.is_none() {
            // What there is of the smaller one is shorter, so nothing of it is left.
            from.seek(SeekFrom::Start(0))?;
            to.out.seek(SeekFrom::Start(offset))?;
            (to.sum, to.length) = (Sha256::new(), 0);
            io::copy(&mut from, &mut to)?;
        }
        index.extend_from_slice(&(name.len() as u16).to_le_bytes());
        index.extend_from_slice(&offset.to_le_bytes());
        index.extend_from_slice(&to.length.to_le_bytes());
        index.extend_from_slice(&to.sum.finalize());
        index.extend_from_slice(name.as_bytes());
        offset += to.length;
    }
    out.seek(SeekFrom::Start(0))?;
    out.write_all(&index)?;
    out.flush()
}

trait ReadAgain: Read + Seek {}
impl<T: Read + Seek> ReadAgain for T {}

/// The SHA-256 of a file in hexadecimal digits.
pub(super) fn sum_of(path: &Path) -> io::Result<String> {
    let mut to = Summed { out: &mut io::sink(), sum: Sha256::new(), length: 0 };
    io::copy(&mut fs::File::open(path)?, &mut to)?;
    Ok(to.sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Moves the finished pack to where it stays. It may be gigabytes, so it is copied only to another disk.
pub(super) fn put_pack(pack: &Path, to: &Path) -> io::Result<()> {
    fs::rename(pack, to).or_else(|_| fs::copy(pack, to).map(drop))
}

#[cfg(test)]
pub(super) fn read_pack(bytes: &[u8]) -> io::Result<Entries> {
    fn read<const N: usize>(input: &mut &[u8]) -> io::Result<[u8; N]> {
        let mut field = [0; N];
        input.read_exact(&mut field)?;
        Ok(field)
    }
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid HPAK index or checksum");
    let mut index = bytes;
    if &read::<8>(&mut index)? != MAGIC {
        return Err(invalid());
    }
    let count = u32::from_le_bytes(read(&mut index)?) as usize;
    if count > index.len() / ENTRY_FIELDS {
        return Err(invalid());
    }
    let mut names = Vec::with_capacity(count);
    for _ in 0..count {
        let name_len = u16::from_le_bytes(read(&mut index)?) as usize;
        let offset =
            usize::try_from(u64::from_le_bytes(read(&mut index)?)).map_err(|_| invalid())?;
        let length =
            usize::try_from(u64::from_le_bytes(read(&mut index)?)).map_err(|_| invalid())?;
        let hash = read::<32>(&mut index)?;
        let (name, remaining) = index.split_at_checked(name_len).ok_or_else(invalid)?;
        index = remaining;
        let name = std::str::from_utf8(name).map_err(|_| invalid())?;
        if !relative_path(name) {
            return Err(invalid());
        }
        names.push((name, offset, length, hash));
    }
    let mut entries = BTreeMap::new();
    let mut end = bytes.len() - index.len();
    for (name, offset, length, hash) in names {
        if offset != end
            || entries
                .last_key_value()
                .is_some_and(|(previous, _): (&String, _)| name <= previous.as_str())
        {
            return Err(invalid());
        }
        end = offset.checked_add(length).ok_or_else(invalid)?;
        let data = bytes.get(offset..end).ok_or_else(invalid)?;
        if digest(data) != hash {
            return Err(invalid());
        }
        entries.insert(name.to_owned(), squeezed::expand(data.to_vec())?);
    }
    if end != bytes.len() {
        return Err(invalid());
    }
    Ok(entries)
}

#[cfg(unix)]
fn executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn executable(_: &Path) -> io::Result<()> {
    Ok(())
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn shell_arg(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// The player has the name of the game and finds `game.hpak` in `Contents/Resources` itself. A script in its place would
/// make a Mac ask for Rosetta, and has no signature that survives a copy.
pub(super) fn bundle_mac(
    bundle: &Path,
    name: &str,
    version: &str,
    player: &Path,
    pack: &Path,
) -> io::Result<()> {
    let bin = bundle.join("Contents/MacOS");
    let resources = bundle.join("Contents/Resources");
    fs::create_dir_all(&bin)?;
    fs::create_dir_all(&resources)?;
    let program = bin.join(name);
    // Only what is in it. A copy would also take along that Hex was downloaded.
    io::copy(&mut fs::File::open(player)?, &mut fs::File::create(&program)?)?;
    executable(&program)?;
    put_pack(pack, &resources.join("game.hpak"))?;
    let id: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let name = xml(name);
    let version = xml(version);
    fs::write(
        bundle.join("Contents/Info.plist"),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>{name}</string>
<key>CFBundleDisplayName</key><string>{name}</string>
<key>CFBundleExecutable</key><string>{name}</string>
<key>CFBundleIdentifier</key><string>games.horizon.{id}</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>{version}</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
"#
        ),
    )
}

/// Seals the finished app with a signature that names nobody. Without one a Mac that has downloaded the app calls it damaged.
/// `codesign` belongs to macOS.
pub(super) fn sign_mac(bundle: &Path) -> Result<(), String> {
    let output = std::process::Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(bundle).output();
    let output = output.map_err(|error| format!("codesign: {error}"))?;
    if output.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()) }
}

/// The shader compiler that DX12 needs for mesh shaders, with its licence.
pub(super) const COMPILER: [&str; 3] = ["dxcompiler.dll", "LICENSE.rtf", "ThirdPartyNotices.rtf"];

/// Whether a document is a 3D scene or prefab.
pub(super) fn is_3d_document(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
    let line = text.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with("//"));
    line.is_some_and(|line| matches!(line.split_whitespace().collect::<Vec<_>>()[..], ["scene" | "prefab", "3d", ..]))
}

/// Whether something in the pack is a 3D scene or prefab.
pub(super) fn is_3d(project: &Entries) -> bool {
    project.iter().any(|(path, bytes)| path.ends_with(".hor") && is_3d_document(bytes))
}

/// Puts the shader compiler beside a 3D game, from beside the player. `false` when there is none: the game
/// then draws without mesh shaders.
pub(super) fn add_compiler(folder: &Path, player: &Path) -> io::Result<bool> {
    let beside = player.parent().unwrap_or(Path::new("."));
    if !beside.join(COMPILER[0]).is_file() {
        return Ok(false);
    }
    for file in COMPILER {
        let from = beside.join(file);
        if from.is_file() {
            // The licences say whose they are, because they lie beside the game.
            let to = if file == COMPILER[0] { file.to_owned() } else { format!("dxcompiler-{file}") };
            fs::copy(from, folder.join(to))?;
        }
    }
    Ok(true)
}

/// Copies the license texts and credits beside kept assets into the game's `licenses` folder.
/// Returns the number of files copied.
pub(super) fn add_licenses(folder: &Path, root: &Path, kept: &BTreeSet<String>) -> io::Result<usize> {
    let texts: BTreeSet<_> = kept.iter().flat_map(|path| {
        ["license.txt", "credits.json"].map(|extension| Path::new(path).with_extension(extension))
    }).collect();
    let mut count = 0;
    for text in texts.iter().filter(|text| root.join(text).is_file()) {
        let to = folder.join("licenses").join(text);
        fs::create_dir_all(to.parent().unwrap_or(folder))?;
        fs::copy(root.join(text), to)?;
        count += 1;
    }
    Ok(count)
}

/// Makes a Windows program one that has no console: two bytes in its header say so. Hex plays with the same player as
/// it was built, which has one.
fn without_console(program: &mut [u8]) -> io::Result<()> {
    const WINDOW: u16 = 2;
    const CONSOLE: u16 = 3;
    let number = |at: usize| program.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let header = number(0x3c).filter(|&at| program.starts_with(b"MZ") && number(at) == Some(0x4550));
    // Behind the signature and the file header, at the same place for 32 and 64 bits.
    let field = header.and_then(|at| program.get_mut(at + 24 + 68..at + 24 + 70));
    match field {
        Some(field) if [WINDOW, CONSOLE].contains(&u16::from_le_bytes([field[0], field[1]])) => {
            field.copy_from_slice(&WINDOW.to_le_bytes());
            Ok(())
        }
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, "The player isn't a Windows executable")),
    }
}

/// The folder of a game for Windows: a program with the game's name that finds the pack beside it, which knows the
/// scene the game starts with.
pub(super) fn bundle_windows(folder: &Path, name: &str, player: &Path, pack: &Path) -> io::Result<()> {
    let mut program = fs::read(player)?;
    without_console(&mut program)?;
    fs::create_dir_all(folder)?;
    fs::write(folder.join(format!("{name}.exe")), program)?;
    put_pack(pack, &folder.join("game.hpak"))?;
    Ok(())
}

fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// The folder beside a page with the cooked files of a 3D game.
pub(super) const COOKED_BESIDE: &str = "cooked";

/// A folder for a web server. `page` is the program of the engine's page, with what belongs to it beside it.
pub(super) fn bundle_web(folder: &Path, title: &str, page: &Path, pack: &Path, cooked: &Entries, files: &Files) -> io::Result<()> {
    let from = page.parent().unwrap_or(Path::new(""));
    let html = fs::read_to_string(from.join("game.html"))?;
    let title = title.replace('&', "&amp;").replace('<', "&lt;");
    fs::create_dir_all(folder)?;
    fs::write(folder.join("index.html"), html.replace("<title>Horizon Game</title>", &format!("<title>{title}</title>")))?;
    for file in ["horizon-page.js", "horizon-page_bg.wasm"] {
        fs::copy(from.join(file), folder.join(file))?;
    }
    // Parts of the engine that are written in JavaScript, which the program loads by these names.
    let snippets = from.join("snippets");
    if snippets.is_dir() {
        copy_folder(&snippets, &folder.join("snippets"))?;
    }
    put_pack(pack, &folder.join("game.hpak"))?;
    if !cooked.is_empty() || !files.is_empty() {
        fs::create_dir_all(folder.join(COOKED_BESIDE))?;
    }
    for (path, bytes) in cooked {
        // Their names are made from what is in them, so they can all lie beside each other.
        let name = path.rsplit('/').next().unwrap_or(path);
        fs::write(folder.join(COOKED_BESIDE).join(name), bytes)?;
    }
    for (path, file) in files {
        let name = path.rsplit('/').next().unwrap_or(path);
        fs::copy(file, folder.join(COOKED_BESIDE).join(name))?;
    }
    Ok(())
}

pub(super) fn bundle_native(
    folder: &Path,
    name: &str,
    player: &Path,
    scene: &str,
    pack: &Path,
) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let engine = "horizon-player";
    fs::copy(player, folder.join(engine))?;
    executable(&folder.join(engine))?;
    put_pack(pack, &folder.join("game.hpak"))?;
    let launcher = folder.join(name);
    fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nset -eu\nbase=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\nexec \"$base/{engine}\" --pack \"$base/game.hpak\" --scene {} \"$@\"\n",
            shell_arg(scene)
        ),
    )?;
    executable(&launcher)
}

pub(super) fn executable_magic(path: &Path) -> io::Result<[u8; 4]> {
    let mut bytes = [0; 4];
    fs::File::open(path)?.read_exact(&mut bytes)?;
    Ok(bytes)
}
