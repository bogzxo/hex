//! What takes a moment to end when Hex closes: language servers, the debug adapter, agent
//! programs. Each ends on a thread of its own, all at the same time, so
//! closing waits for the slowest one and not for the sum. The threads are waited for when this is
//! dropped, with the app, which is after the window has left the screen.
//!
//! Nothing is cut short here: every one of these ends by killing its own child process when it
//! does not go by itself, and leaving before that would leave the child running.

use std::thread::{self, JoinHandle};

/// The threads that end things. Empty until Hex closes.
#[derive(Default)]
pub(super) struct Farewell {
    threads: Vec<JoinHandle<()>>,
}

impl Farewell {
    /// Runs `work` on its own thread. What `work` owns is dropped here and now if no thread can be
    /// started, so give it values that end what they stand for when they are dropped.
    pub(super) fn run(&mut self, name: &str, work: impl FnOnce() + Send + 'static) {
        self.threads.retain(|thread| !thread.is_finished());
        if let Ok(thread) = thread::Builder::new().name(name.to_owned()).spawn(work) {
            self.threads.push(thread);
        }
    }

    /// Whether everything given to [`Self::run`] so far has ended.
    #[cfg(test)]
    pub(super) fn is_done(&self) -> bool {
        self.threads.iter().all(JoinHandle::is_finished)
    }

    /// Waits until everything given to [`Self::run`] has ended.
    pub(super) fn finish(&mut self) {
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for Farewell {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::Farewell;

    #[test]
    fn everything_runs_at_the_same_time_and_is_waited_for() {
        const JOBS: usize = 4;
        let ended = Arc::new(AtomicUsize::new(0));
        // Every job waits for all the others, which only works when they run side by side.
        let together = Arc::new(Barrier::new(JOBS));
        let mut farewell = Farewell::default();
        for _ in 0..JOBS {
            let (ended, together) = (Arc::clone(&ended), Arc::clone(&together));
            farewell.run("test-farewell", move || {
                together.wait();
                ended.fetch_add(1, Ordering::SeqCst);
            });
        }
        drop(farewell);
        assert_eq!(ended.load(Ordering::SeqCst), JOBS);
    }
}
