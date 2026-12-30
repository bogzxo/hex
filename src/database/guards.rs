//! What keeps a database from being changed, keeps agents out of everything else, and keeps a password with its server.
//!
//! In the program all of it always holds. In a program of tests one guard can be left out, to see that a test fails without it: a
//! guard that no test misses may be broken without anybody hearing of it.

/// One of the guards. Two of them can stop the same thing, so each has a test that it alone lets pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    /// A file is opened for reading.
    FileReads,
    /// A statement opens or writes no other file.
    FileAttach,
    /// Nobody writes into the schema of a file.
    FileSchema,
    /// What the views and triggers of a file call has to be harmless.
    FileTrust,
    /// Only a call that begins encrypted and checked goes to another computer.
    Encryption,
    /// The certificate of a server is checked.
    Certificate,
    /// A statement on a server runs in a transaction that only reads.
    ServerReads,
    /// So does a transaction that anything else begins there.
    ServerSetting,
    /// That transaction has read before the statement comes, and can't be told to write any more.
    ServerFirstRead,
    /// It ends without anything staying.
    ServerRollback,
    /// Only statements that read come into it.
    ServerStatements,
    /// What removes or changes a whole table is asked about.
    Dangers,
    /// A typed password goes only to the server beside which it was typed.
    PasswordRow,
    /// An agent reads after somebody allowed it.
    AgentAsks,
    /// What may be allowed only once is asked again.
    AgentOnce,
    /// An address with a password isn't taken from an agent.
    AgentPassword,
    AgentOneStatement,
    AgentStatements,
    /// A query to another computer is allowed once.
    AgentElsewhere,
    /// So is one of a user who may do more than read tables.
    AgentUser,
    /// So is one with a function that may do more than calculate.
    AgentFunctions,
    AgentTime,
    AgentRows,
    AgentCell,
    AgentSize,
}

#[cfg(not(test))]
#[inline]
pub const fn holds(_: Guard) -> bool {
    true
}

#[cfg(test)]
pub use tests::holds;

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::Guard::{self, *};

    const WITHOUT: &str = "HEX_TEST_WITHOUT";

    /// Whether a guard is there. All are, but for the one that the program of the tests was started without.
    pub fn holds(guard: Guard) -> bool {
        static WITHOUT_ONE: LazyLock<Option<String>> = LazyLock::new(|| std::env::var(WITHOUT).ok());
        WITHOUT_ONE.as_ref().is_none_or(|without| *without != format!("{guard:?}"))
    }

    const AGENTS: &str = "app::agent_tools::databases::tests::";
    const ALONE: [(Guard, &str); 20] = [
        (FileReads, "database::connection::tests::nothing_is_written_until_changes_are_allowed"),
        (FileAttach, "app::agent_tools::databases::tests::an_agent_reaches_no_other_file_through_a_database"),
        (FileSchema, "database::sqlite::tests::what_a_file_brings_along_is_not_trusted"),
        (FileTrust, "database::sqlite::tests::what_a_file_brings_along_is_not_trusted"),
        (Encryption, "database::address::tests::a_server_elsewhere_is_encrypted_and_checked_whatever_its_address_says"),
        (Dangers, "app::database::tests::nothing_changes_before_somebody_allows_it_and_what_takes_everything_is_asked_about"),
        (PasswordRow, "app::database::tests::a_password_is_typed_beside_its_server_and_goes_to_no_other"),
        (AgentAsks, "a_server_elsewhere_is_allowed_only_once"),
        (AgentOnce, "a_server_elsewhere_is_allowed_only_once"),
        (AgentPassword, "a_password_is_not_taken_from_an_agent"),
        (AgentOneStatement, "only_statements_that_read_reach_a_server"),
        (AgentStatements, "only_statements_that_read_reach_a_server"),
        (AgentElsewhere, "what_a_reading_transaction_does_not_stop_is_asked_about_each_time"),
        (AgentUser, "what_a_reading_transaction_does_not_stop_is_asked_about_each_time"),
        (AgentFunctions, "what_a_reading_transaction_does_not_stop_is_asked_about_each_time"),
        (AgentTime, "an_agent_reads_tables_and_rows_and_changes_nothing"),
        (AgentRows, "an_agent_reads_tables_and_rows_and_changes_nothing"),
        (AgentCell, "long_cells_and_many_rows_are_cut"),
        (AgentSize, "long_cells_and_many_rows_are_cut"),
        (AgentSize, "many_tables_are_cut"),
    ];
    /// These need the server of the tests in `postgres`, and there one that also answers encrypted.
    const WITH_A_SERVER: [(Guard, &str); 6] = [
        (Certificate, "database::postgres::tests::a_refusal_says_what_can_be_done"),
        (ServerReads, "database::postgres::tests::nothing_makes_a_reading_connection_write"),
        (ServerSetting, "database::postgres::tests::nothing_makes_a_reading_connection_write"),
        (ServerFirstRead, "database::postgres::tests::nothing_makes_a_reading_connection_write"),
        (ServerRollback, "database::postgres::tests::nothing_makes_a_reading_connection_write"),
        (ServerStatements, "database::postgres::tests::nothing_makes_a_reading_connection_write"),
    ];

    /// Runs a test in a program of its own that has all guards but one. Nothing if it fails there, as it should.
    fn missed(&(guard, test): &(Guard, &str)) -> Option<String> {
        let test = if test.contains("::") { test.to_owned() } else { format!("{AGENTS}{test}") };
        let exe = std::env::current_exe().expect("this program");
        let ran = horizon_tooling::process::hidden(exe).args(["--exact", &test, "--test-threads=1"]).env(WITHOUT, format!("{guard:?}")).output().expect("the tests");
        let said = String::from_utf8_lossy(&ran.stdout);
        let is_red = !ran.status.success() && said.contains("0 passed; 1 failed");
        println!("without {guard:?}: {test} {}", if is_red { "fails" } else { "does NOT fail" });
        (!is_red).then(|| format!("{guard:?}: {test}"))
    }

    fn all_missed(guards: &[(Guard, &str)], at_once: usize) -> Vec<String> {
        let next = AtomicUsize::new(0);
        let take = || std::iter::from_fn(|| guards.get(next.fetch_add(1, Ordering::Relaxed))).filter_map(missed).collect::<Vec<_>>();
        std::thread::scope(|scope| {
            let all: Vec<_> = (0..at_once).map(|_| scope.spawn(take)).collect();
            all.into_iter().flat_map(|one| one.join().expect("no panic")).collect()
        })
    }

    #[test]
    fn each_guard_has_a_test_that_fails_without_it() {
        for guard in 0..=AgentSize as usize {
            assert!(ALONE.iter().chain(&WITH_A_SERVER).any(|(tested, _)| *tested as usize == guard), "guard {guard} has no test");
        }
        assert_eq!(all_missed(&ALONE, 4), [""; 0], "these don't fail without their guard");
    }

    /// One after the other, as they work with the same tables.
    #[test]
    fn each_guard_of_a_server_has_a_test_that_fails_without_it() {
        if std::env::var_os("HEX_TEST_POSTGRES").is_none() {
            eprintln!("HEX_TEST_POSTGRES isn't set, so this isn't tried");
            return;
        }
        assert_eq!(all_missed(&WITH_A_SERVER, 1), [""; 0], "these don't fail without their guard");
    }
}
