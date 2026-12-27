//! Which click on a tab is the second of two.

/// Seconds between the two clicks that keep a tab opened for looking.
const TAB_DOUBLE_CLICK_SECONDS: f64 = 0.45;

/// Knows whether a click on a tab follows one on the same tab.
#[derive(Clone, Debug, Default)]
pub(super) struct TabClickTracker {
    last_key: Option<String>,
    last_time_s: f64,
}

impl TabClickTracker {
    /// Notes a click on `key` at `now_s` and says whether it was the second of a double click.
    pub(super) fn record_click(&mut self, key: &str, now_s: f64) -> bool {
        let after = now_s - self.last_time_s;
        let is_second = self.last_key.as_deref() == Some(key) && (0.0..TAB_DOUBLE_CLICK_SECONDS).contains(&after);
        self.last_key = Some(key.to_owned());
        self.last_time_s = now_s;
        is_second
    }
}
