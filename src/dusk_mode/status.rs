//! What the status bar says in the Terminal workspace.

use horizon_ui::terminal_tabs::TerminalStatusSnapshot;

use crate::words::counted;

/// The shell in front and its folder, for the left end of the bar, and its size and how many terminals there are, for the
/// right one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DuskStatus {
    pub shell: String,
    pub folder: String,
    /// Columns and rows, empty while there is no terminal.
    pub size: String,
    pub terminals: String,
}

impl DuskStatus {
    #[must_use]
    pub fn of(status: &TerminalStatusSnapshot) -> Self {
        let count = counted(status.tab_count, "terminal");
        Self {
            shell: status.shell.clone(),
            folder: status.active_cwd.clone().unwrap_or_default(),
            size: status.size.map(|(columns, rows)| format!("{columns} \u{d7} {rows}")).unwrap_or_default(),
            terminals: match status.running_tabs {
                0 => count,
                1 => format!("{count}, 1 running"),
                running => format!("{count}, {running} running"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_how_the_terminals_stand() {
        assert_eq!(DuskStatus::of(&TerminalStatusSnapshot::default()).size, "", "there is none");
        let mut status = TerminalStatusSnapshot {
            tab_count: 3,
            size: Some((148, 44)),
            shell: "PowerShell".into(),
            active_cwd: Some("E:\\yard".into()),
            ..Default::default()
        };
        let says = |status: &TerminalStatusSnapshot| {
            let says = DuskStatus::of(status);
            [says.shell, says.folder, says.size, says.terminals]
        };
        assert_eq!(says(&status), ["PowerShell", "E:\\yard", "148 \u{d7} 44", "3 terminals"]);
        status.running_tabs = 1;
        assert_eq!(says(&status)[3], "3 terminals, 1 running");
        status.running_tabs = 2;
        assert_eq!(says(&status)[3], "3 terminals, 2 running");
    }
}
