//! The thread that writes files, so that the window doesn't wait for the disk.
//!
//! One thread writes everything in the order it was handed over, for the tabs of the editor and for the scenes of the
//! Engine workspace, so the last save of a file is the one that stays. Hex ends when all of it is written.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::file_io::{EditorError, FileStamp, write_atomic};

/// How long the window waits for a save before it goes on without it.
pub(crate) const NOT_NOTICED: Duration = Duration::from_millis(50);

/// What became of a file that was handed over.
pub(crate) type Answer = Result<Option<FileStamp>, EditorError>;

struct Job {
    target: PathBuf,
    bytes: Option<Vec<u8>>,
    /// The texts the file may have now. Another program wrote anything else, and that stays.
    known: Option<Vec<String>>,
    beside: Option<Box<dyn FnOnce() -> std::io::Result<()> + Send>>,
    tell: Sender<Answer>,
}

impl Job {
    fn write(&mut self) -> Answer {
        let failed = |source| EditorError::Io { path: self.target.clone(), source };
        if let Some(known) = &self.known {
            match std::fs::read_to_string(&self.target) {
                Ok(text) if known.contains(&text) => {}
                Err(source) if source.kind() != std::io::ErrorKind::NotFound => return Err(failed(source)),
                // Another text, or somebody deleted it.
                _ => return Err(EditorError::Changed(self.target.clone())),
            }
        }
        if let Some(beside) = self.beside.take() {
            beside().map_err(failed)?;
        }
        if let Some(bytes) = &self.bytes {
            write_atomic(&self.target, bytes)?;
        }
        Ok(FileStamp::from_path(&self.target))
    }
}

struct Writer {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The writing thread, shared by all clones. It starts with the first save, and the last clone waits for its end.
#[derive(Clone, Default)]
pub(crate) struct Disk {
    writer: Rc<RefCell<Option<Writer>>>,
    /// Held by a test that wants a disk that doesn't answer.
    #[cfg(test)]
    hold: std::sync::Arc<std::sync::Mutex<()>>,
}

impl Disk {
    fn start(&self) -> std::io::Result<Writer> {
        let (jobs, todo) = channel::<Job>();
        #[cfg(test)]
        let hold = self.hold.clone();
        let thread = std::thread::Builder::new().name("hex-save".to_owned()).spawn(move || {
            for mut job in todo {
                #[cfg(test)]
                let _held = hold.lock();
                // Nobody listens any more when Hex closes. The file still has to be written.
                let written = job.write();
                let _ = job.tell.send(written);
            }
        })?;
        Ok(Writer { jobs: Some(jobs), thread: Some(thread) })
    }

    fn hand_over(&self, job: Job) -> std::io::Result<()> {
        let mut writer = self.writer.borrow_mut();
        if writer.is_none() {
            *writer = Some(self.start()?);
        }
        let jobs = writer.as_ref().and_then(|writer| writer.jobs.as_ref());
        if jobs.is_none_or(|jobs| jobs.send(job).is_err()) {
            // The next save gets a thread of its own.
            *writer = None;
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }

    /// While the lock is held no save reaches the disk.
    #[cfg(test)]
    pub fn hold(&self) -> std::sync::Arc<std::sync::Mutex<()>> {
        self.hold.clone()
    }
}

/// The saves of one owner that are on their way, in the order the disk has them.
pub(crate) struct OnTheirWay<T> {
    pub disk: Disk,
    waiting: VecDeque<(T, PathBuf, Receiver<Answer>)>,
}

impl<T> Default for OnTheirWay<T> {
    fn default() -> Self {
        Self { disk: Disk::default(), waiting: VecDeque::new() }
    }
}

impl<T> OnTheirWay<T> {
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> {
        self.waiting.iter().map(|(save, ..)| save)
    }

    pub fn last_mut(&mut self) -> Option<&mut T> {
        self.waiting.back_mut().map(|(save, ..)| save)
    }

    /// `known` are the texts the file may have when its turn comes, without it the file is written in any case.
    pub fn hand_over(
        &mut self,
        save: T,
        target: PathBuf,
        bytes: Vec<u8>,
        known: Option<Vec<String>>,
    ) -> Result<(), EditorError> {
        self.hand_over_with(save, target, Some(bytes), known, None)
    }

    /// Runs additional writes on the same worker after checking the text and before writing it.
    pub fn hand_over_with(
        &mut self,
        save: T,
        target: PathBuf,
        bytes: Option<Vec<u8>>,
        known: Option<Vec<String>>,
        beside: Option<Box<dyn FnOnce() -> std::io::Result<()> + Send>>,
    ) -> Result<(), EditorError> {
        let (tell, answer) = channel();
        let job = Job { target: target.clone(), bytes, known, beside, tell };
        match self.disk.hand_over(job) {
            Ok(()) => {
                self.waiting.push_back((save, target, answer));
                Ok(())
            }
            Err(source) => Err(EditorError::Io { path: target, source }),
        }
    }

    /// The next save that has ended. Without `until` it waits for as long as it takes.
    pub fn next(&mut self, until: Option<Instant>) -> Option<(T, Answer)> {
        let (_, target, answer) = self.waiting.front()?;
        let answer = match until {
            None => answer.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(until) => answer.recv_timeout(until.saturating_duration_since(Instant::now())),
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Timeout) => return None,
            Err(RecvTimeoutError::Disconnected) => {
                Err(EditorError::Io { path: target.clone(), source: std::io::ErrorKind::BrokenPipe.into() })
            }
        };
        self.waiting.pop_front().map(|(save, ..)| (save, answer))
    }
}
