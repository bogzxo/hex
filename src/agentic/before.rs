//! A project as it was before an agent began, and what differs from it afterwards. An agent changes files with commands of
//! its own too, and nobody says which ones.
//!
//! Where Git knows a file, only its number there is kept. The others are read, as far as they fit.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::vcs::process;

/// The largest file that is kept as it is.
pub const MOST_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// So much is kept of files that Git doesn't know.
const MOST_KEPT: u64 = 64 * 1024 * 1024;
/// A project with more files is only known in part.
const MOST_FILES: usize = 200_000;
/// Repositories within the project.
const MOST_REPOSITORIES: usize = 64;
const PATIENCE: Duration = Duration::from_secs(30);
/// Threads that open files. Each file waits for the virus scanner of the system much longer than for the disk, so there
/// may be more of them than the processor has cores.
const THREADS: usize = 8;
/// What programs make and nobody writes.
const MADE: [&str; 9] = [".git", ".hex", "target", "node_modules", "bin", "obj", ".vs", "__pycache__", ".gradle"];

/// What is in a file. Two are the same when nobody has to know more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// With `\n` at the end of each line, whatever the file has.
    Text(String),
    Raw(Vec<u8>),
    /// Too much to keep. It is known again by its size and its time.
    Large(Stamp),
}

impl Held {
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Only the size and the time of what is there now.
    pub(super) fn large(path: &Path) -> Option<Self> {
        fs::metadata(path).ok().map(|meta| Self::Large(Stamp::of(&meta)))
    }

    fn of(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => Self::Text(lf(&text)),
            Ok(text) => Self::Raw(text.into_bytes()),
            Err(not) => Self::Raw(not.into_bytes()),
        }
    }
}

impl From<&str> for Held {
    fn from(text: &str) -> Self {
        Self::Text(lf(text))
    }
}

/// How the lines of a text end: with `\r\n` or only with `\n`. `None` where no line ends or nobody knows.
pub type Crlf = Option<bool>;

fn crlf_of(bytes: &[u8]) -> Crlf {
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    Some(end > 0 && bytes[end - 1] == b'\r')
}

/// The size of a file and when it was written, in nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    pub at: u64,
}

impl Stamp {
    fn of(meta: &fs::Metadata) -> Self {
        Self { len: meta.len(), at: meta.modified().map_or(0, nanos) }
    }
}

fn nanos(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| u64::try_from(since.as_nanos()).unwrap_or(u64::MAX))
}

pub(super) fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// What is in a file now, and `None` when it isn't there.
pub fn read_held(path: &Path) -> std::io::Result<Option<Held>> {
    read_whole(path).map(|read| read.map(|(held, _)| held))
}

/// As [`read_held`], with how its lines end.
fn read_whole(path: &Path) -> std::io::Result<Option<(Held, Crlf)>> {
    let meta = match fs::metadata(path) {
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(None),
        meta => meta?,
    };
    if !meta.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    if meta.len() > MOST_FILE_BYTES {
        return Ok(Some((Held::Large(Stamp::of(&meta)), None)));
    }
    fs::read(path).map(|bytes| {
        let crlf = crlf_of(&bytes);
        Some((Held::of(bytes), crlf))
    })
}

/// A path as two of them are compared.
pub(super) fn key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { text.to_lowercase() } else { text }
}

/// Where Git has what is in a file: which repository, and the number there.
type Blob = (usize, String);

/// The files of a project. Those that are as Git knows them have a blob.
#[derive(Default)]
struct Listing {
    files: HashMap<String, (PathBuf, Option<Blob>)>,
    repositories: Vec<PathBuf>,
    in_part: bool,
}

impl Listing {
    fn of(folder: &Path) -> Self {
        let mut listing = Self::default();
        // Git also answers for a folder further down in its repository. One that lies there without belonging to it is
        // empty for Git.
        if !listing.git(folder) || listing.files.is_empty() {
            listing.walk(folder);
        }
        listing
    }

    fn put(&mut self, path: PathBuf, blob: Option<Blob>) {
        if self.files.len() < MOST_FILES {
            self.files.insert(key(&path), (path, blob));
        } else {
            self.in_part = true;
        }
    }

    /// What Git knows in `folder`. `false` when it knows nothing about it.
    fn git(&mut self, folder: &Path) -> bool {
        let ask = |arguments: &[&str]| process::run_bytes(folder, arguments, PATIENCE).ok().map(|said| String::from_utf8_lossy(&said).into_owned());
        if self.repositories.len() >= MOST_REPOSITORIES {
            self.in_part = true;
            return true;
        }
        let Some(known) = ask(&["ls-files", "-s", "-z"]) else { return false };
        let Some(others) = ask(&["ls-files", "-m", "-o", "-d", "-z", "--exclude-standard"]) else { return false };
        // A repository that lies in an ignored folder is one of the project all the same.
        let ignored = ask(&["ls-files", "-o", "-i", "-z", "--exclude-standard", "--directory"]).unwrap_or_default();
        let at = self.repositories.len();
        self.repositories.push(folder.to_path_buf());
        let mut inner: Vec<PathBuf> = Vec::new();
        for entry in known.split('\0') {
            let Some((about, name)) = entry.split_once('\t') else { continue };
            let mut about = about.split(' ');
            let (Some(kind), Some(id)) = (about.next(), about.next()) else { continue };
            match kind {
                "160000" => inner.push(folder.join(name)),
                "120000" => {}
                _ if is_made(Path::new(name)) => {}
                _ => self.put(folder.join(name), Some((at, id.to_owned()))),
            }
        }
        for name in others.split('\0').filter(|name| !name.is_empty() && !is_made(Path::new(name))) {
            let path = folder.join(name);
            if name.ends_with('/') {
                inner.push(path);
            } else if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
                self.put(path, None);
            } else {
                self.files.remove(&key(&path));
            }
        }
        inner.extend(ignored.split('\0').filter(|name| name.ends_with('/')).map(|name| folder.join(name)));
        for folder in inner {
            if folder.join(".git").exists() {
                self.git(&folder);
            }
        }
        true
    }

    fn walk(&mut self, folder: &Path) {
        let mut folders = vec![folder.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let Ok(kind) = entry.file_type() else { continue };
                let path = entry.path();
                if kind.is_file() {
                    self.put(path, None);
                } else if kind.is_dir() && !is_made(Path::new(&entry.file_name())) && !(path.join(".git").exists() && self.git(&path)) {
                    folders.push(path);
                }
            }
            if self.in_part {
                return;
            }
        }
    }
}

/// Whether a file lies where only programs write.
fn is_made(path: &Path) -> bool {
    path.components().any(|part| matches!(part, Component::Normal(name) if MADE.iter().any(|made| name.eq_ignore_ascii_case(made))))
}

#[derive(Debug, Clone)]
enum Was {
    /// With the size of the file, which says whether Git gave it other line ends.
    Blob(Blob, u64),
    /// `None` when there was no room for it.
    File(Stamp, Option<(Held, Crlf)>),
}

/// What a file was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Before {
    Absent,
    Held(Held),
    /// It was written before Hex could read it, or it was too large.
    Unknown,
}

/// A file that isn't as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Differs {
    pub path: PathBuf,
    pub before: Before,
    /// `None` when it is gone.
    pub now: Option<Held>,
    /// How its lines ended before.
    pub crlf: Crlf,
    /// They end in another way now.
    pub ends_differ: bool,
}

/// A project as it was at one moment.
#[derive(Debug)]
pub struct Project {
    folder: PathBuf,
    began: SystemTime,
    files: HashMap<String, (PathBuf, Was)>,
    repositories: Vec<PathBuf>,
    in_part: bool,
}

/// A project that a thread reads, for everybody who waits for it.
#[derive(Debug, Clone)]
pub struct Reading(Arc<OnceLock<Project>>);

impl Reading {
    pub fn of(folder: &Path) -> Self {
        let read = Arc::new(OnceLock::new());
        let (filled, folder) = (Arc::clone(&read), folder.to_path_buf());
        std::thread::spawn(move || filled.set(Project::read(&folder)));
        Self(read)
    }

    /// The project as it was, once it has been read. `None` when that takes longer than `within`.
    pub fn wait(&self, within: Duration) -> Option<&Project> {
        let until = Instant::now() + within;
        while self.0.get().is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.0.get()
    }
}

impl Project {
    /// Reads the project in `folder`. That takes a moment, so it isn't for the thread that draws.
    pub fn read(folder: &Path) -> Self {
        let began = SystemTime::now();
        let Listing { files: listed, repositories, in_part } = Listing::of(folder);
        let mut files = HashMap::with_capacity(listed.len());
        let mut to_read = Vec::new();
        let mut known = Vec::new();
        for (key, (path, blob)) in listed {
            match blob {
                Some(blob) => known.push((key, path, blob)),
                None => to_read.push((key, path)),
            }
        }
        let sizes = sizes_of(&known.iter().map(|(_, path, _)| path.as_path()).collect::<Vec<_>>());
        files.extend(known.into_iter().zip(sizes).map(|((key, path, blob), size)| (key, (path, Was::Blob(blob, size)))));
        let stamps = on_threads(&to_read, |(_, path)| fs::metadata(path).ok().map(|meta| Stamp::of(&meta)));
        let mut to_read: Vec<_> = to_read.into_iter().zip(stamps).filter_map(|((key, path), stamp)| Some((key, path, stamp?))).collect();
        // Many small files are worth more than a large one.
        to_read.sort_unstable_by_key(|(.., stamp)| stamp.len);
        let mut kept = 0;
        let fit = to_read.iter().take_while(|(.., stamp)| {
            kept += stamp.len;
            stamp.len <= MOST_FILE_BYTES && kept <= MOST_KEPT
        });
        let fit = fit.count();
        let mut held = on_threads(&to_read[..fit], |(_, path, _)| read_whole(path).ok().flatten()).into_iter();
        files.extend(to_read.into_iter().map(|(key, path, stamp)| (key, (path, Was::File(stamp, held.next().flatten())))));
        Self { folder: folder.to_path_buf(), began, files, repositories, in_part }
    }

    /// When it was read.
    pub const fn began(&self) -> SystemTime {
        self.began
    }

    /// The files that aren't as they were.
    pub fn differs(&self) -> Vec<Differs> {
        let now = Listing::of(&self.folder);
        let mut maybe: Vec<(&PathBuf, Option<&Was>)> = Vec::new();
        for (key, (path, was)) in &self.files {
            let is_same = match was {
                Was::Blob((_, id), _) => now.files.get(key).is_some_and(|(_, blob)| blob.as_ref().is_some_and(|(_, now)| now == id)),
                Was::File(stamp, _) => fs::metadata(path).is_ok_and(|meta| Stamp::of(&meta) == *stamp),
            };
            if !is_same {
                maybe.push((path, Some(was)));
            }
        }
        maybe.extend(now.files.iter().filter(|(key, _)| !self.files.contains_key(*key)).map(|(_, (path, _))| (path, None)));
        maybe.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
        let blobs = self.blobs(maybe.iter().filter_map(|(_, was)| match was {
            Some(Was::Blob(blob, _)) => Some(blob),
            _ => None,
        }));
        // What was ignored and isn't any more looks like something new.
        let ignores_others = maybe.iter().any(|(path, _)| path.file_name().is_some_and(|name| name == ".gitignore"));
        let is_older = |path: &Path| fs::metadata(path).is_ok_and(|meta| [meta.created(), meta.modified()].into_iter().flatten().all(|at| at < self.began));
        let mut all = Vec::new();
        for (path, was) in maybe {
            let Ok(now) = read_whole(path) else { continue };
            let (now, ends) = now.map_or((None, None), |(held, ends)| (Some(held), ends));
            let known = |found: Option<(Held, Crlf)>| found.map_or((Before::Unknown, None), |(held, crlf)| (Before::Held(held), crlf));
            let (before, crlf) = match was {
                None if ignores_others && is_older(path) => continue,
                None if self.in_part => (Before::Unknown, None),
                None => (Before::Absent, None),
                Some(Was::File(_, held)) => known(held.clone()),
                Some(Was::Blob(blob, size)) => known(blobs.get(blob).map(|(held, bytes, crlf)| (held.clone(), ends_on_disk(held, *bytes, *crlf, *size)))),
            };
            let ends_differ = crlf.zip(ends).is_some_and(|(before, now)| before != now);
            let is_same = match (&before, &now) {
                (Before::Held(before), Some(now)) => before == now && !ends_differ,
                (Before::Absent, None) => true,
                _ => false,
            };
            if !is_same {
                all.push(Differs { path: path.clone(), before, now, crlf, ends_differ });
            }
        }
        all
    }

    /// Whether it was there. `None` for one that this project doesn't say anything about.
    pub fn had(&self, path: &Path) -> Option<bool> {
        let is_there = self.files.contains_key(&key(path));
        (is_there || !self.in_part && path.starts_with(&self.folder) && path.strip_prefix(&self.folder).is_ok_and(|path| !is_made(path))).then_some(is_there)
    }

    /// What Git has under these numbers. One program answers for all files of a repository.
    fn blobs<'a>(&self, asked: impl Iterator<Item = &'a Blob>) -> HashMap<Blob, Read> {
        let mut by_repository: HashMap<usize, Vec<&str>> = HashMap::new();
        asked.for_each(|(at, id)| by_repository.entry(*at).or_default().push(id));
        let mut found = HashMap::new();
        for (at, ids) in by_repository {
            let asks = ids.join("\n") + "\n";
            let Ok(said) = process::run_bytes_on(&self.repositories[at], &["cat-file", "--batch"], asks.as_bytes(), PATIENCE) else { continue };
            found.extend(read_batch(&said).into_iter().map(|(id, read)| ((at, id), read)));
        }
        found
    }
}

/// What Git has of a file, how many bytes that is and how its lines end there.
type Read = (Held, u64, Crlf);

/// How the lines of a file ended that had `size` bytes, when Git has `held` of it with `bytes`. Git can write `\r\n` into the
/// folder where it keeps `\n`, and then the file is larger by one byte for each line.
fn ends_on_disk(held: &Held, bytes: u64, crlf: Crlf, size: u64) -> Crlf {
    let lines = held.text().map_or(0, |text| text.bytes().filter(|byte| *byte == b'\n').count()) as u64;
    match crlf {
        _ if size == bytes => crlf,
        Some(false) if size == bytes + lines => Some(true),
        _ => None,
    }
}

/// How large each of these files is, 0 for one that is gone.
fn sizes_of(paths: &[&Path]) -> Vec<u64> {
    on_threads(paths, |path| fs::metadata(path).map_or(0, |meta| meta.len()))
}

/// Does the same with each of `all` on several threads, whoever is done takes the next one. The answers have the order of
/// `all`.
fn on_threads<T: Sync, R: Send>(all: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let works = || {
        let taken = std::iter::from_fn(|| {
            let at = next.fetch_add(1, Ordering::Relaxed);
            all.get(at).map(|one| (at, work(one)))
        });
        taken.collect::<Vec<_>>()
    };
    let threads = THREADS.min(all.len());
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(works)).collect();
        threads.into_iter().flat_map(|thread| thread.join().unwrap_or_else(|why| std::panic::resume_unwind(why))).collect()
    });
    done.sort_unstable_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, answer)| answer).collect()
}

/// Reads `<id> blob <size>`, that many bytes and a line end, again and again. One that Git doesn't have is `<id> missing`.
fn read_batch(mut said: &[u8]) -> Vec<(String, Read)> {
    let mut found = Vec::new();
    while let Some(end) = said.iter().position(|byte| *byte == b'\n') {
        let head = String::from_utf8_lossy(&said[..end]).into_owned();
        said = &said[end + 1..];
        let mut words = head.split(' ');
        let (Some(id), Some("blob"), Some(size)) = (words.next(), words.next(), words.next().and_then(|size| size.parse::<usize>().ok())) else { continue };
        let Some((bytes, rest)) = said.split_at_checked(size) else { break };
        // Of a file in Git LFS only a note is here, and the rest is in no repository.
        if !bytes.starts_with(b"version https://git-lfs") && size as u64 <= MOST_FILE_BYTES {
            found.push((id.to_owned(), (Held::of(bytes.to_vec()), size as u64, crlf_of(bytes))));
        }
        said = rest.get(1..).unwrap_or_default();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::test_repository;

    fn text(said: &str) -> Before {
        Before::Held(Held::from(said))
    }

    fn told(project: &Project, folder: &Path) -> Vec<(String, Before, Option<Held>)> {
        let name = |path: &Path| path.strip_prefix(folder).expect("a file of the project").to_string_lossy().replace('\\', "/");
        project.differs().into_iter().map(|it| (name(&it.path), it.before, it.now)).collect()
    }

    /// The same is done in a project with Git and in one without.
    fn change(folder: &Path) {
        fs::write(folder.join("kept.txt"), "one\nTWO\n").expect("written");
        fs::remove_file(folder.join("gone.txt")).expect("deleted");
        fs::rename(folder.join("deep/old.txt"), folder.join("deep/new.txt")).expect("moved");
        fs::write(folder.join("image.bin"), [0_u8, 159, 146, 151]).expect("written");
        fs::create_dir_all(folder.join(".hex")).expect("a folder");
        fs::write(folder.join(".hex/log.txt"), "nobody asks for it").expect("written");
        // Written again as it was.
        fs::write(folder.join("same.txt"), "same\n").expect("written");
    }

    fn all_of_it() -> Vec<(String, Before, Option<Held>)> {
        vec![
            ("deep/new.txt".to_owned(), Before::Absent, Some(Held::from("old\n"))),
            ("deep/old.txt".to_owned(), text("old\n"), None),
            ("gone.txt".to_owned(), text("gone\n"), None),
            ("image.bin".to_owned(), Before::Held(Held::Raw(vec![0, 1, 2])), Some(Held::Raw(vec![0, 159, 146, 151]))),
            ("kept.txt".to_owned(), text("one\ntwo\n"), Some(Held::from("one\nTWO\n"))),
        ]
    }

    fn fill(folder: &Path) {
        fs::create_dir_all(folder.join("deep")).expect("a folder");
        for (name, text) in [("kept.txt", "one\r\ntwo\r\n"), ("gone.txt", "gone\n"), ("deep/old.txt", "old\n"), ("same.txt", "same\n")] {
            fs::write(folder.join(name), text).expect("written");
        }
        fs::write(folder.join("image.bin"), [0_u8, 1, 2]).expect("written");
    }

    #[test]
    fn what_a_command_did_is_found_without_git() {
        let folder = tempfile::tempdir().expect("a folder");
        fill(folder.path());
        let before = Project::read(folder.path());
        assert!(told(&before, folder.path()).is_empty());
        change(folder.path());
        assert_eq!(told(&before, folder.path()), all_of_it());
    }

    #[test]
    fn many_files_are_read_side_by_side_and_none_is_mixed_up() {
        // Two that wait for each other are only done if they are at work at the same time.
        let meet = std::sync::Barrier::new(2);
        let all: Vec<usize> = (0..200).collect();
        let answers = on_threads(&all, |number| {
            if *number < 2 {
                meet.wait();
            }
            number * 2
        });
        assert_eq!(answers, all.iter().map(|number| number * 2).collect::<Vec<_>>());
        assert!(on_threads(&[] as &[usize], |number| *number).is_empty());

        let folder = tempfile::tempdir().expect("a folder");
        let text_of = |number: usize| format!("{number}\n").repeat(number + 1);
        for number in 0..300 {
            fs::write(folder.path().join(format!("{number}.txt")), text_of(number)).expect("written");
        }
        let before = Project::read(folder.path());
        for number in 0..300 {
            fs::remove_file(folder.path().join(format!("{number}.txt"))).expect("deleted");
        }
        let mut told = told(&before, folder.path());
        assert_eq!(told.len(), 300);
        for number in 0..300 {
            let at = told.iter().position(|(name, ..)| *name == format!("{number}.txt")).expect("it is known");
            assert_eq!(told.swap_remove(at).1, text(&text_of(number)));
        }
    }

    #[test]
    fn it_is_known_how_the_lines_of_a_file_ended() {
        // Without Git, with Git, and where Git keeps other line ends than the folder has.
        let with_lf: &[(&str, &str)] = &[("a.txt", "one\ntwo\n"), ("b.txt", "one\ntwo\n"), ("c.txt", "one\ntwo\n")];
        for (attributes, in_git) in [(None, None), (Some("* -text\n"), Some(&[][..])), (Some("*.txt text eol=crlf\n"), Some(with_lf))] {
            let folder = tempfile::tempdir().expect("a folder");
            let put = |name: &str, text: &str| fs::write(folder.path().join(name), text).expect("written");
            attributes.iter().for_each(|text| put(".gitattributes", text));
            ["a.txt", "b.txt", "c.txt"].iter().for_each(|name| put(name, "one\r\ntwo\r\n"));
            if let Some(files) = in_git {
                test_repository::make(folder.path(), &[("main", "first", files)]);
            }
            let before = Project::read(folder.path());
            assert!(before.differs().is_empty(), "{attributes:?}");
            assert_eq!(matches!(before.files[&key(&folder.path().join("a.txt"))].1, Was::Blob(..)), in_git.is_some());
            put("a.txt", "one\nTWO\n");
            put("b.txt", "one\ntwo\n");
            put("c.txt", "one\r\nTWO\r\n");
            let all: Vec<_> = before.differs().into_iter().map(|it| (it.before, it.crlf, it.ends_differ)).collect();
            let was = || text("one\ntwo\n");
            assert_eq!(all, [(was(), Some(true), true), (was(), Some(true), true), (was(), Some(true), false)], "{attributes:?}");
        }
    }

    #[test]
    fn what_a_command_did_is_found_with_git_also_when_it_was_committed() {
        let folder = tempfile::tempdir().expect("a folder");
        fill(folder.path());
        test_repository::make(folder.path(), &[("main", "first", &[])]);
        // This one the person had changed already, and that one Git has never seen.
        fs::write(folder.path().join("gone.txt"), "gone too far\n").expect("written");
        fs::write(folder.path().join("own.txt"), "own\n").expect("written");
        let before = Project::read(folder.path());
        assert!(matches!(before.files[&key(&folder.path().join("kept.txt"))].1, Was::Blob(..)));
        assert!(told(&before, folder.path()).is_empty());
        change(folder.path());
        fs::write(folder.path().join("own.txt"), "not own\n").expect("written");
        let mut all = all_of_it();
        all[2].1 = text("gone too far\n");
        all.push(("own.txt".to_owned(), text("own\n"), Some(Held::from("not own\n"))));
        assert_eq!(told(&before, folder.path()), all);
        for asked in [["add", "-A", "."].as_slice(), &["commit", "-q", "-m", "all"]] {
            let done = process::run(folder.path(), asked, None, PATIENCE);
            assert!(done.ok(), "{}", done.said());
        }
        assert_eq!(told(&before, folder.path()), all);
    }

    #[test]
    fn a_repository_within_the_project_is_looked_at_too() {
        let folder = tempfile::tempdir().expect("a folder");
        let (ignored, inner) = (folder.path().join("engine"), folder.path().join("deep"));
        for of in [&ignored, &inner] {
            fs::create_dir_all(of).expect("a folder");
            fs::write(of.join("a.txt"), "a\n").expect("written");
            test_repository::make(of, &[("main", "first", &[])]);
        }
        let of_it = |of: &Path| format!("{}/a.txt", of.file_name().expect("a name").to_string_lossy());
        let both = [&inner, &ignored].map(|of| (of_it(of), text("a\n"), Some(Held::from("b\n"))));
        let look = |is_git: bool| {
            let before = Project::read(folder.path());
            assert_eq!(before.repositories.len(), 2 + usize::from(is_git));
            for of in [&ignored, &inner] {
                fs::write(of.join("a.txt"), "b\n").expect("written");
            }
            assert_eq!(told(&before, folder.path()), both);
            for of in [&ignored, &inner] {
                fs::write(of.join("a.txt"), "a\n").expect("written");
            }
        };
        look(false);
        let git = process::run(folder.path(), &["init", "-q"], None, PATIENCE);
        assert!(git.ok(), "{}", git.said());
        fs::write(folder.path().join(".gitignore"), "/engine/\n").expect("written");
        look(true);
    }

    #[test]
    fn a_file_that_is_no_longer_ignored_is_nothing_new() {
        let folder = tempfile::tempdir().expect("a folder");
        for (name, text) in [(".gitignore", "secret.txt\n"), ("secret.txt", "mine\n"), ("a.txt", "a\n")] {
            fs::write(folder.path().join(name), text).expect("written");
        }
        test_repository::make(folder.path(), &[("main", "first", &[])]);
        let done = process::run(folder.path(), &["rm", "-q", "--cached", "secret.txt"], None, PATIENCE);
        assert!(done.ok(), "{}", done.said());
        std::thread::sleep(Duration::from_millis(20));
        let before = Project::read(folder.path());
        fs::write(folder.path().join(".gitignore"), "\n").expect("written");
        let named: Vec<String> = told(&before, folder.path()).into_iter().map(|it| it.0).collect();
        assert_eq!(named, [".gitignore"]);
    }

    #[test]
    fn many_answers_of_git_are_told_apart() {
        let said = b"aa blob 3\na\nb\nbb missing\ncc blob 0\n\ndd blob 9\nshort";
        assert_eq!(read_batch(said), [("aa".to_owned(), (Held::from("a\nb"), 3, Some(false))), ("cc".to_owned(), (Held::from(""), 0, None))]);
    }
}
