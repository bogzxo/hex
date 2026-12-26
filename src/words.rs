//! Small helpers for the sentences that Hex says.

/// `1 file`, `3 files`.
pub(crate) fn counted(count: usize, what: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {what}{s}")
}
