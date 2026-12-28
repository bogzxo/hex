//! What another thread reads for the view, so that a slow disk or a long scene never holds the window.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

/// So long the window waits for what is read. With a quick disk nothing appears a frame later than the rest then.
const SOON: Duration = Duration::from_millis(4);

/// Something that is being read, or nothing.
pub(super) struct Reading<T>(Option<Receiver<T>>);

impl<T> Default for Reading<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Send + 'static> Reading<T> {
    /// Has something read, in place of what is still being read. Gives it back when it is there at once, else `take` gives it
    /// later and `wake` tells the window.
    pub(super) fn begin(&mut self, name: &str, wake: Option<Arc<dyn Fn() + Send + Sync>>, read: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (send, there) = channel();
        let thread = std::thread::Builder::new().name(name.to_owned()).spawn(move || {
            // Nobody waits any more when something newer is read by now.
            if send.send(read()).is_ok()
                && let Some(wake) = wake
            {
                wake();
            }
        });
        self.0 = None;
        thread.ok()?;
        let soon = there.recv_timeout(SOON).ok();
        if soon.is_none() {
            self.0 = Some(there);
        }
        soon
    }

    /// What was read, once it is there.
    pub(super) fn take(&mut self) -> Option<T> {
        let read = match self.0.as_ref()?.try_recv() {
            Ok(read) => Some(read),
            Err(TryRecvError::Disconnected) => None,
            Err(TryRecvError::Empty) => return None,
        };
        self.0 = None;
        read
    }

    /// Lets go of what is still being read.
    pub(super) fn stop(&mut self) {
        self.0 = None;
    }

    pub(super) fn is_going(&self) -> bool {
        self.0.is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn what_takes_long_comes_later_and_wakes_the_window() {
        let woken = Arc::new(AtomicUsize::new(0));
        let wakes = Arc::clone(&woken);
        let (go, waits) = channel::<()>();
        let mut reading = Reading::default();
        let read = move || {
            let _ = waits.recv();
            3
        };
        assert_eq!(reading.begin("reads", Some(Arc::new(move || drop(wakes.fetch_add(1, Ordering::SeqCst)))), read), None);
        assert!(reading.is_going() && reading.take().is_none() && woken.load(Ordering::SeqCst) == 0);
        go.send(()).unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while woken.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!((reading.take(), reading.is_going(), reading.take()), (Some(3), false, None));
    }

    #[test]
    fn a_reader_that_breaks_off_leaves_nothing_behind() {
        let mut reading = Reading::<u8>::default();
        let (go, waits) = channel::<()>();
        assert_eq!(
            reading.begin("breaks", None, move || {
                let _ = waits.recv();
                std::panic::resume_unwind(Box::new("broken off"))
            }),
            None
        );
        drop(go);
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while reading.is_going() && std::time::Instant::now() < end {
            assert_eq!(reading.take(), None);
        }
        assert!(!reading.is_going());
    }
}
