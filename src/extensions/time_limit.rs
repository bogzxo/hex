//! Stops a script that takes too long. The thread that draws waits for every function of an extension, so none of them
//! may run on for ever.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// One thread that sleeps until a function has had its time. It is started with the first of them.
#[derive(Default)]
pub struct TimeLimit {
    shared: Arc<Shared>,
    runs: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// When the function that runs has to be done, and what stops it.
    running: Option<(Instant, Arc<AtomicBool>)>,
    /// Until when the thread sleeps. `None` while it waits for the next function.
    sleeps_until: Option<Instant>,
    is_over: bool,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn watch(&self) {
        let mut state = self.state();
        while !state.is_over {
            let now = Instant::now();
            if let Some((_, stop)) = state.running.take_if(|(until, _)| *until <= now) {
                stop.store(true, Ordering::Relaxed);
            }
            state.sleeps_until = state.running.as_ref().map(|(until, _)| *until);
            state = match state.sleeps_until {
                Some(until) => {
                    let (state, _) = self
                        .changed
                        .wait_timeout(state, until.saturating_duration_since(now))
                        .unwrap_or_else(PoisonError::into_inner);
                    state
                }
                None => self.changed.wait(state).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }
}

impl TimeLimit {
    /// Runs `run`, and sets `stop` if it takes longer than `most`.
    pub fn within<R>(&mut self, most: Duration, stop: &Arc<AtomicBool>, run: impl FnOnce() -> R) -> R {
        if !self.runs {
            let shared = self.shared.clone();
            let thread = std::thread::Builder::new().name("hex-extension-limit".to_owned());
            self.runs = thread.spawn(move || shared.watch()).is_ok();
        }
        let until = Instant::now() + most;
        {
            let mut state = self.shared.state();
            stop.store(false, Ordering::Relaxed);
            state.running = Some((until, stop.clone()));
            // The thread wakes by itself early enough for most of them, so that a key costs no change of threads.
            if state.sleeps_until.is_none_or(|at| at > until) {
                self.shared.changed.notify_one();
            }
        }
        let result = run();
        self.shared.state().running = None;
        result
    }
}

impl Drop for TimeLimit {
    fn drop(&mut self) {
        self.shared.state().is_over = true;
        self.shared.changed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs_until_stopped(limit: &mut TimeLimit, most: Duration) -> Duration {
        let stop = Arc::new(AtomicBool::new(true));
        let began = Instant::now();
        limit.within(most, &stop, || {
            while !stop.load(Ordering::Relaxed) && began.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        began.elapsed()
    }

    #[test]
    fn a_function_is_stopped_when_its_time_is_over_and_not_before() {
        let mut limit = TimeLimit::default();
        for most in [30, 10, 60].map(Duration::from_millis) {
            let took = runs_until_stopped(&mut limit, most);
            assert!(took >= most && took < Duration::from_secs(10), "{most:?} {took:?}");
        }
    }

    /// A short limit counts also while the thread sleeps for a function with a long one that was done early.
    #[test]
    fn a_short_limit_after_a_long_one_is_kept() {
        let mut limit = TimeLimit::default();
        let stop = Arc::new(AtomicBool::new(false));
        limit.within(Duration::from_secs(60), &stop, || std::thread::sleep(Duration::from_millis(20)));
        assert!(!stop.load(Ordering::Relaxed));
        assert!(runs_until_stopped(&mut limit, Duration::from_millis(20)) < Duration::from_secs(10));
        assert!(!stop.load(Ordering::Relaxed), "the one before isn't stopped any more");
    }
}
