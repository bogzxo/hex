use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path};

const MAGIC: &[u8; 8] = b"HZPAK001";
/// The folder of a pack that holds what the cook adds: its manifest, program and native objects.
pub(super) const META: &str = "__hpak__/";
const ENTRY_FIELDS: usize = 2 + 8 + 8 + 32;

pub(super) type Entries = BTreeMap<String, Vec<u8>>;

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

/// Little-endian header and sorted index entries (name length, absolute offset, byte
/// length, SHA-256 and UTF-8 name), followed by the adjacent entry payloads.
pub(super) fn write_pack(mut out: impl Write, entries: &Entries) -> io::Result<()> {
    let mut offset = 12u64;
    for name in entries.keys() {
        if !relative_path(name) || name.len() > u16::MAX as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid pack entry name",
            ));
        }
        offset += (ENTRY_FIELDS + name.len()) as u64;
    }
    let count = u32::try_from(entries.len()).map_err(io::Error::other)?;
    out.write_all(MAGIC)?;
    out.write_all(&count.to_le_bytes())?;
    for (name, bytes) in entries {
        out.write_all(&(name.len() as u16).to_le_bytes())?;
        out.write_all(&offset.to_le_bytes())?;
        out.write_all(&(bytes.len() as u64).to_le_bytes())?;
        out.write_all(&digest(bytes))?;
        out.write_all(name.as_bytes())?;
        offset += bytes.len() as u64;
    }
    for bytes in entries.values() {
        out.write_all(bytes)?;
    }
    Ok(())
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
        entries.insert(name.to_owned(), data.to_vec());
    }
    if end != bytes.len() {
        return Err(invalid());
    }
    Ok(entries)
}

pub(super) fn materialize(root: &Path, entries: &Entries) -> io::Result<()> {
    for (name, bytes) in entries {
        if !relative_path(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid project path",
            ));
        }
        if name.starts_with(META) {
            continue;
        }
        let path = root.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, bytes)?;
    }
    Ok(())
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

pub(super) fn bundle_mac(
    bundle: &Path,
    name: &str,
    version: &str,
    player: &Path,
    scene: &str,
    pack: &Path,
    project: &Entries,
    from_pack: bool,
) -> io::Result<()> {
    let bin = bundle.join("Contents/MacOS");
    let resources = bundle.join("Contents/Resources");
    fs::create_dir_all(&bin)?;
    fs::create_dir_all(&resources)?;
    let player_destination = bin.join("horizon-player");
    fs::copy(player, &player_destination)?;
    executable(&player_destination)?;
    let launcher = bin.join(name);
    let source = if from_pack {
        "--pack \"$base/../Resources/game.hpak\""
    } else {
        "--project \"$base/../Resources/project\""
    };
    fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nset -eu\nbase=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\nexec \"$base/horizon-player\" {source} --scene {} \"$@\"\n",
            shell_arg(scene)
        ),
    )?;
    executable(&launcher)?;
    fs::copy(pack, resources.join("game.hpak"))?;
    materialize(&resources.join("project"), project)?;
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

/// The shader compiler that DX12 needs for mesh shaders, with its licence.
const COMPILER: [&str; 3] = ["dxcompiler.dll", "LICENSE.rtf", "ThirdPartyNotices.rtf"];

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
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, "The player is no Windows program")),
    }
}

/// The folder of a game for Windows: a program with the game's name that finds the pack beside it, which knows the
/// scene the game starts with.
pub(super) fn bundle_windows(folder: &Path, name: &str, player: &Path, pack: &Path) -> io::Result<()> {
    let mut program = fs::read(player)?;
    without_console(&mut program)?;
    fs::create_dir_all(folder)?;
    fs::write(folder.join(format!("{name}.exe")), program)?;
    fs::copy(pack, folder.join("game.hpak"))?;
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
pub(super) fn bundle_web(folder: &Path, title: &str, page: &Path, pack: &Path, cooked: &Entries) -> io::Result<()> {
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
    fs::copy(pack, folder.join("game.hpak"))?;
    if !cooked.is_empty() {
        fs::create_dir_all(folder.join(COOKED_BESIDE))?;
    }
    for (path, bytes) in cooked {
        // Their names are made from what is in them, so they can all lie beside each other.
        let name = path.rsplit('/').next().unwrap_or(path);
        fs::write(folder.join(COOKED_BESIDE).join(name), bytes)?;
    }
    Ok(())
}

pub(super) fn bundle_native(
    folder: &Path,
    name: &str,
    player: &Path,
    scene: &str,
    pack: &Path,
    project: &Entries,
    from_pack: bool,
) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let engine = "horizon-player";
    fs::copy(player, folder.join(engine))?;
    executable(&folder.join(engine))?;
    fs::copy(pack, folder.join("game.hpak"))?;
    materialize(&folder.join("project"), project)?;
    let launcher = folder.join(name);
    let source = if from_pack {
        "--pack \"$base/game.hpak\""
    } else {
        "--project \"$base/project\""
    };
    fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nset -eu\nbase=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\nexec \"$base/{engine}\" {source} --scene {} \"$@\"\n",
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
