//! Answers from other threads, which wake the window.
//!
//! A window at rest draws no frames, and a thread is only heard in one. So what a thread sends through [`channel`] wakes the
//! window by itself, and so does its end. Many answers before the next frame wake it once.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SendError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

type Wake = Arc<dyn Fn() + Send + Sync>;

static WINDOW: Mutex<Option<Wake>> = Mutex::new(None);
/// Something came since the last frame began, and the window knows.
static HAS_NEWS: AtomicBool = AtomicBool::new(false);

/// How often somebody wanted to wake a window, for a test whose window is asleep. All tests of a process share it.
#[cfg(test)]
pub static WAKES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What wakes the window from here on.
pub fn set_window(wake: impl Fn() + Send + Sync + 'static) {
    *WINDOW.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(wake));
}

/// The window draws a frame soon. From any thread.
pub fn wake() {
    #[cfg(test)]
    WAKES.fetch_add(1, Ordering::AcqRel);
    if !HAS_NEWS.swap(true, Ordering::AcqRel) {
        let window = WINDOW.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(window) = window {
            window();
        }
    }
}

/// Whether somebody woke the window since the last time. Asked where a frame begins, before anybody looks for answers.
pub fn take_news() -> bool {
    HAS_NEWS.swap(false, Ordering::AcqRel)
}

/// Like [`mpsc::channel`], and what is sent wakes the window.
pub fn channel<T>() -> (Teller<T>, Receiver<T>) {
    let (sender, receiver) = mpsc::channel();
    (Teller(Some(sender)), receiver)
}

#[derive(Debug)]
pub struct Teller<T>(Option<Sender<T>>);

impl<T> Clone for Teller<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Teller<T> {
    /// An error means that nobody listens any more.
    pub fn send(&self, answer: T) -> Result<(), SendError<T>> {
        let Some(sender) = &self.0 else { return Err(SendError(answer)) };
        sender.send(answer).inspect(|()| wake())
    }
}

impl<T> Drop for Teller<T> {
    fn drop(&mut self) {
        // A thread that ends without an answer is heard too, once this end is gone.
        drop(self.0.take());
        wake();
    }
}

/// So long after the last thing that happened the window comes back, each time after a longer pause, and then no more.
const COMES_BACK: [Duration; 5] =
    [Duration::from_millis(100), Duration::from_millis(300), Duration::from_millis(600), Duration::from_millis(1200), Duration::from_millis(2000)];
/// A timer may ring a little early.
const EARLY: Duration = Duration::from_millis(5);

/// Much waits until somebody stops typing, and counts the time between frames for that: the outline, the bars of changed lines, a
/// note that is saved. None of it waits longer than a second and a half, so these few frames are enough for all of it.
/// `since` is how long ago something happened.
#[must_use]
pub fn comes_back_in(since: Duration) -> Option<Duration> {
    COMES_BACK.into_iter().find(|at| *at > since + EARLY).map(|at| at - since)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::TryRecvError;

    use super::*;

    #[test]
    fn a_window_comes_back_a_few_times_and_then_rests() {
        let (mut since, mut frames) = (Duration::ZERO, 0);
        while let Some(wait) = comes_back_in(since) {
            since += wait;
            frames += 1;
        }
        assert_eq!((frames, since), (COMES_BACK.len(), Duration::from_secs(2)));
        assert_eq!(comes_back_in(Duration::from_millis(98)), Some(Duration::from_millis(202)), "a timer that rang early");
    }

    #[test]
    fn an_answer_and_the_end_of_a_thread_are_heard() {
        let (teller, answers) = channel();
        std::thread::spawn(move || teller.send(1)).join().expect("the thread").expect("somebody listens");
        assert_eq!(answers.recv(), Ok(1));
        assert_eq!(answers.try_recv(), Err(TryRecvError::Disconnected));
    }
}
