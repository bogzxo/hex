//! Whether the last start of Hex got done. Something in the folder that was open last can end Hex at once, and opening it again
//! would end every start after that, before anybody can choose another folder.

use std::fs;
use std::path::{Path, PathBuf};

/// How many milliseconds the window has to be there until a start is done. Whoever sees it for so long can close the folder.
pub const DONE_AFTER: u64 = 10_000;
/// A frame that comes so much later than it was wanted had to wait for work that still belongs to the start.
const LATE: u64 = 1_000;

/// While a start isn't done, a file in the settings folder says how many there were one after another.
#[derive(Debug, Default)]
pub struct Start {
    file: Option<PathBuf>,
    due: Option<u64>,
}

impl Start {
    /// Begins one. How many right before it never got done.
    pub fn begin(&mut self, file: &Path) -> u32 {
        let failed: u32 = fs::read_to_string(file).map_or(0, |text| text.trim().parse().unwrap_or(1));
        // Where it can't be written each start counts as done, as they all did before there was this file.
        self.file = fs::write(file, failed.saturating_add(1).to_string()).is_ok().then(|| file.to_path_buf());
        self.due = None;
        failed
    }

    /// Once in every frame, with the time in milliseconds. After how long it wants one, `None` when the start is done.
    pub fn tick(&mut self, now: u64) -> Option<u64> {
        self.file.as_ref()?;
        let due = *self.due.get_or_insert(now + DONE_AFTER);
        if now < due {
            return Some(due - now);
        }
        if now < due + LATE {
            self.done();
            return None;
        }
        self.due = Some(now + LATE);
        Some(LATE)
    }

    /// Also when Hex ends without a crash.
    pub fn done(&mut self) {
        if let Some(file) = self.file.take() {
            let _ = fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_is_done_once_the_window_is_there_for_a_while() {
        let file = std::env::temp_dir().join(format!("hex-start-{}.txt", std::process::id()));
        let _ = fs::remove_file(&file);
        let mut start = Start::default();
        assert_eq!(start.begin(&file), 0);
        assert_eq!(start.tick(5_000), Some(DONE_AFTER));
        assert_eq!(start.tick(9_000), Some(6_000));
        // Four seconds without a frame are work. If that ended Hex, it would still have ended at its start.
        assert_eq!(start.tick(19_000), Some(LATE));
        assert!(file.exists());
        assert_eq!(start.tick(20_010), None);
        assert!(!file.exists());
        assert_eq!(start.tick(40_000), None);

        // Two in a row that a crash or a kill ended, and one that somebody closed early.
        assert_eq!(Start::default().begin(&file), 0);
        assert_eq!(Start::default().begin(&file), 1);
        let mut start = Start::default();
        assert_eq!(start.begin(&file), 2);
        start.done();
        assert_eq!(Start::default().begin(&file), 0);
        // What can't be read was written by a start that didn't get done either.
        fs::write(&file, "").expect("written");
        assert_eq!(Start::default().begin(&file), 1);
        let _ = fs::remove_file(&file);
    }
}
