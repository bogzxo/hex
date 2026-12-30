//! Everything that changes a file goes through here. That gives the tests one place where they can end the program, take the power away
//! or fill the disk, and it gives virus scanners, which hold a new file for a moment, the time they need.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::Digest as _;

use crate::fault::{Fault, Result};
use crate::names::{Digest, Name};

/// Milliseconds between the tries for a file that another program holds, five seconds together.
const WAITS: [u64; 9] = [10, 20, 40, 80, 160, 320, 640, 1280, 2560];
const PIECE: usize = 256 * 1024;

/// Whether Windows says that somebody else has the file open. It says 5, access denied, also for a file that runs.
fn held(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

fn patient<T>(mut act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for wait in WAITS {
        match act() {
            Err(error) if held(&error) => std::thread::sleep(Duration::from_millis(wait)),
            other => return other,
        }
    }
    act()
}

/// Says in our words what the system said about this path.
pub(crate) fn fault(path: &Path, error: io::Error) -> Fault {
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Fault::Full { needs: 0, free: 0 },
        _ if held(&error) => Fault::Held(path.to_path_buf()),
        _ => Fault::File(path.to_path_buf(), error),
    }
}

trait Said<T> {
    fn said(self, path: &Path) -> Result<T>;
}

impl<T> Said<T> for io::Result<T> {
    fn said(self, path: &Path) -> Result<T> {
        self.map_err(|error| fault(path, error))
    }
}

/// Called before each change. In a test it may never come back.
fn step() {
    #[cfg(feature = "testing")]
    crate::testing::step();
}

/// A file that is being written. What it has is only safe after [`Writing::finish`].
pub(crate) struct Writing {
    file: File,
    path: PathBuf,
}

impl Writing {
    /// Begins an empty file, also where there was one.
    pub(crate) fn new(path: &Path) -> Result<Self> {
        step();
        let file = patient(|| OpenOptions::new().write(true).create(true).truncate(true).open(path)).said(path)?;
        Ok(Self::begun(file, path))
    }

    /// Goes on at the end of a file.
    pub(crate) fn go_on(path: &Path) -> Result<Self> {
        step();
        let file = patient(|| OpenOptions::new().append(true).open(path)).said(path)?;
        Ok(Self::begun(file, path))
    }

    fn begun(file: File, path: &Path) -> Self {
        #[cfg(feature = "testing")]
        crate::testing::unsafe_yet(path);
        Self { file, path: path.to_path_buf() }
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<()> {
        for piece in bytes.chunks(PIECE) {
            #[cfg(feature = "testing")]
            crate::testing::write(&mut self.file, piece).said(&self.path)?;
            #[cfg(not(feature = "testing"))]
            io::Write::write_all(&mut self.file, piece).said(&self.path)?;
        }
        Ok(())
    }

    /// Comes back when the bytes are on the disk and not only in a cache.
    pub(crate) fn finish(self) -> Result<()> {
        step();
        #[cfg(feature = "testing")]
        if crate::testing::own().is_some() {
            // The power goes only in the mind of the test, and it knows what would be safe.
            crate::testing::safe_now(&self.path);
            return Ok(());
        }
        self.file.sync_all().said(&self.path)?;
        #[cfg(feature = "testing")]
        crate::testing::safe_now(&self.path);
        Ok(())
    }
}

/// Writes a small file so that there is either the old one or the new one, whatever happens.
pub(crate) fn replace_with(path: &Path, bytes: &[u8]) -> Result<()> {
    let new = beside(path, "new");
    let mut file = Writing::new(&new)?;
    file.write(bytes)?;
    file.finish()?;
    rename(&new, path)
}

/// The same path with one more ending.
pub(crate) fn beside(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(ending);
    path.with_file_name(name)
}

/// Gives a file another name in one go, also over one that is there.
pub(crate) fn rename(from: &Path, to: &Path) -> Result<()> {
    step();
    patient(|| fs::rename(from, to)).said(to)?;
    #[cfg(feature = "testing")]
    crate::testing::renamed(from, to);
    sync_folder(to)
}

/// Linux and macOS write a new name to the disk only when the folder is told to. NTFS does it in the order in which it happened.
fn sync_folder(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if let Some(folder) = path.parent() {
        File::open(folder).and_then(|folder| folder.sync_all()).said(folder)?;
    }
    let _ = path;
    Ok(())
}

/// Puts the same file at a second place. It takes no room where the disk has hard links, and is a copy elsewhere.
pub(crate) fn link(from: &Path, to: &Path) -> Result<()> {
    step();
    match patient(|| fs::hard_link(from, to)) {
        Ok(()) => {
            #[cfg(feature = "testing")]
            crate::testing::linked(from, to);
            sync_folder(to)
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(fault(to, error)),
        Err(_) => copy(from, to),
    }
}

/// The same as [`link`], but over a file that is there. Until the last moment the old one stays.
pub(crate) fn link_over(from: &Path, to: &Path) -> Result<()> {
    let new = beside(to, "new");
    remove(&new)?;
    link(from, &new)?;
    let done = rename(&new, to);
    if done.is_err() {
        remove(&new)?;
    }
    done
}

/// Copies a file so that the new place has the whole of it or nothing.
pub(crate) fn copy(from: &Path, to: &Path) -> Result<()> {
    let new = beside(to, "new");
    let mut source = patient(|| File::open(from)).said(from)?;
    let mut target = Writing::new(&new)?;
    let mut piece = vec![0; PIECE];
    loop {
        match source.read(&mut piece).said(from)? {
            0 => break,
            read => target.write(&piece[..read])?,
        }
    }
    target.finish()?;
    #[cfg(unix)]
    fs::set_permissions(&new, source.metadata().said(from)?.permissions()).said(&new)?;
    rename(&new, to)
}

/// Deletes one file. That it isn't there is fine too.
pub(crate) fn remove(path: &Path) -> Result<()> {
    step();
    #[cfg(feature = "testing")]
    let bytes = fs::symlink_metadata(path).map_or(0, |about| about.len());
    match patient(|| fs::remove_file(path)) {
        Ok(()) => {
            #[cfg(feature = "testing")]
            crate::testing::freed(path, bytes);
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(fault(path, error)),
    }
}

/// Deletes a folder if nothing is in it, and says whether it is gone. There is no function here that deletes a folder with what it has.
pub(crate) fn remove_empty(folder: &Path) -> bool {
    match fs::symlink_metadata(folder) {
        Err(error) => error.kind() == io::ErrorKind::NotFound,
        Ok(about) if !about.is_dir() || about.file_type().is_symlink() => false,
        Ok(_) if fs::read_dir(folder).is_ok_and(|mut inside| inside.next().is_some()) => false,
        Ok(_) => {
            step();
            patient(|| fs::remove_dir(folder)).is_ok()
        }
    }
}

/// Makes a folder and those above it.
pub(crate) fn make(folder: &Path) -> Result<()> {
    if !folder.is_dir() {
        step();
        patient(|| fs::create_dir_all(folder)).said(folder)?;
        sync_folder(folder)?;
    }
    Ok(())
}

/// Where a file of the list is below this folder. It refuses if the folder or one on the way is a link, also a junction, because the file
/// would then be somewhere else.
pub(crate) fn inside(folder: &Path, name: &Name) -> Result<PathBuf> {
    refuse_link(folder)?;
    for above in name.folders() {
        refuse_link(&Name::new(above).expect("a part of a good name").under(folder))?;
    }
    let path = name.under(folder);
    refuse_link(&path)?;
    Ok(path)
}

fn refuse_link(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(about) if about.file_type().is_symlink() => Err(Fault::Link(path.to_path_buf())),
        _ => Ok(()),
    }
}

/// The same as [`inside`], and the folders on the way are there afterwards.
pub(crate) fn place(folder: &Path, name: &Name) -> Result<PathBuf> {
    let path = inside(folder, name)?;
    make(path.parent().unwrap_or(folder))?;
    inside(folder, name)
}

/// What is at a place where the list wants a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum There {
    /// Exactly that file.
    Same,
    /// Nothing.
    Nothing,
    /// Something else, or the file is damaged.
    Other,
}

/// Compares what is there with size and checksum of the list.
pub(crate) fn compare(path: &Path, size: u64, digest: Digest) -> Result<There> {
    match fs::symlink_metadata(path) {
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(There::Nothing),
        Err(error) => Err(fault(path, error)),
        Ok(about) if !about.is_file() || about.len() != size => Ok(There::Other),
        Ok(_) if checksum(path)? == digest => Ok(There::Same),
        Ok(_) => Ok(There::Other),
    }
}

/// The checksum of a whole file.
pub(crate) fn checksum(path: &Path) -> Result<Digest> {
    let mut file = patient(|| File::open(path)).said(path)?;
    let mut sum = sha2::Sha256::new();
    let mut piece = vec![0; PIECE];
    loop {
        match file.read(&mut piece).said(path)? {
            0 => return Ok(Digest(sum.finalize().into())),
            read => sum.update(&piece[..read]),
        }
    }
}

/// Reads a file that has to be small.
pub(crate) fn read_small(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    patient(|| File::open(path))?.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, "the file is too large"));
    }
    Ok(bytes)
}

/// Whether this program runs. macOS lets everybody write into one that does, so there the programs of this user are asked where they come from.
/// The same file under another name counts as well, as on the other systems.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub(crate) fn runs(program: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let file = |path: &Path| fs::metadata(path).ok().map(|about| (about.dev(), about.ino()));
    let Some(wanted) = file(program) else { return false };
    let mut running = vec![0_i32; 8192];
    // SAFETY: The size is that of the list in bytes, and nothing is written behind it.
    let count = unsafe { libc::proc_listallpids(running.as_mut_ptr().cast(), (running.len() * size_of::<i32>()) as i32) };
    running.truncate(usize::try_from(count).unwrap_or(0));
    let mut path = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    running.into_iter().filter(|number| *number > 0).any(|number| {
        // SAFETY: The size is that of the text, and the call gives back how much of it was written.
        let length = unsafe { libc::proc_pidpath(number, path.as_mut_ptr().cast(), path.len() as u32) };
        usize::try_from(length).is_ok_and(|length| length > 0 && file(Path::new(std::ffi::OsStr::from_bytes(&path[..length]))) == Some(wanted))
    })
}

/// Whether this program runs. Windows and Linux let nobody write into one that does. A scanner looks the same for a moment.
#[cfg(not(target_os = "macos"))]
pub(crate) fn runs(program: &Path) -> bool {
    // Windows says 32 here. With 5 it means that this user may not write there at all.
    let busy = |error: &io::Error| error.raw_os_error() == Some(32) && cfg!(windows) || error.kind() == io::ErrorKind::ExecutableFileBusy;
    // Only the right to write anywhere in it is refused, the right to add at its end isn't.
    let open = || OpenOptions::new().write(true).open(program);
    for wait in [30, 100, 300] {
        match open() {
            Err(error) if busy(&error) => std::thread::sleep(Duration::from_millis(wait)),
            _ => return false,
        }
    }
    open().is_err_and(|error| busy(&error))
}

/// Makes a file a program on Linux and macOS.
pub(crate) fn executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).said(path)?;
    }
    let _ = path;
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_file_that_a_scanner_holds_for_a_moment_is_waited_for() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("a"), folder.path().join("b"));
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        for path in [&from, &to] {
            let holds = OpenOptions::new().read(true).share_mode(0).open(path).unwrap();
            let lets_go = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(400));
                drop(holds);
            });
            rename(&from, &to).unwrap();
            lets_go.join().unwrap();
            fs::copy(&to, &from).unwrap();
        }
        assert_eq!(fs::read(&to).unwrap(), b"new");
    }

    #[test]
    fn a_program_that_runs_is_seen_also_through_another_name() {
        let folder = tempfile::tempdir().unwrap();
        let (program, other) = (folder.path().join("waits.exe"), folder.path().join("other.exe"));
        fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        fs::hard_link(&program, &other).unwrap();
        assert!(!runs(&program));
        // The program of these tests, asked for a test that waits for the end of its input.
        let mut child = std::process::Command::new(&program).args(["--ignored", "--exact", "disk::tests::waits"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        assert!(runs(&program) && runs(&other));
        drop(child.stdin.take());
        child.wait().unwrap();
        assert!(!runs(&program) && !runs(&other));
        let mut rights = fs::metadata(&program).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&program, rights.clone()).unwrap();
        assert!(!runs(&program), "a file that nobody may write isn't one that runs");
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(false);
        fs::set_permissions(&program, rights).unwrap();
    }

    #[test]
    #[ignore = "it is started by the test before it"]
    fn waits() {
        io::stdin().read_to_end(&mut Vec::new()).unwrap();
    }

    #[test]
    fn a_junction_on_the_way_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let (root, elsewhere) = (folder.path().join("root"), folder.path().join("elsewhere"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(elsewhere.join("web")).unwrap();
        fs::write(elsewhere.join("web/player.js"), "theirs").unwrap();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join("targets")).arg(&elsewhere).output().unwrap();
        assert!(made.status.success(), "{made:?}");
        let name = Name::new("targets/web/player.js").unwrap();
        assert!(matches!(inside(&root, &name), Err(Fault::Link(_))));
        assert!(matches!(place(&root, &name), Err(Fault::Link(_))));
        assert!(!remove_empty(&root.join("targets")));
        assert_eq!(fs::read(elsewhere.join("web/player.js")).unwrap(), b"theirs");
    }
}
