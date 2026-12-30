//! Passwords of servers in the credential store of the system: the Credential Manager of Windows, the Keychain of macOS, or the
//! Secret Service of a Linux desktop. Nothing else of Hex keeps one.
//!
//! One belongs to a server with its port, user and database. A project that names another server gets no password of this one.
//! The store can ask the person something, so it is asked on a thread of its own.

use super::address::{Secret, Server};

#[cfg(not(test))]
const SERVICE: &str = "Hex databases";
/// How the store is called here, on a button.
pub const STORE: &str = if cfg!(windows) {
    "Credential Manager"
} else if cfg!(target_os = "macos") {
    "Keychain"
} else {
    "the Keyring"
};

/// The password that was kept for a server. None also if the store doesn't open, as the person can type it.
#[cfg(not(test))]
pub fn kept(server: &Server) -> Option<Secret> {
    keyring::Entry::new(SERVICE, &server.url()).ok()?.get_password().ok().and_then(Secret::new)
}

#[cfg(not(test))]
pub fn keep(server: &Server, password: &Secret) -> Result<(), String> {
    let entry = keyring::Entry::new(SERVICE, &server.url());
    entry.and_then(|entry| entry.set_password(password.text())).map_err(|wrong| wrong.to_string())
}

/// Removes the password of a server, if there is one.
#[cfg(not(test))]
pub fn forget(server: &Server) {
    if let Ok(entry) = keyring::Entry::new(SERVICE, &server.url()) {
        let _ = entry.delete_credential();
    }
}

/// Tests never touch the store of whoever runs them.
#[cfg(test)]
mod in_memory {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::{Secret, Server};

    static KEPT: Mutex<Option<HashMap<String, Secret>>> = Mutex::new(None);

    fn all<T>(does: impl FnOnce(&mut HashMap<String, Secret>) -> T) -> T {
        does(KEPT.lock().expect("the passwords").get_or_insert_default())
    }

    pub fn kept(server: &Server) -> Option<Secret> {
        all(|kept| kept.get(&server.url()).cloned())
    }

    pub fn keep(server: &Server, password: &Secret) -> Result<(), String> {
        all(|kept| kept.insert(server.url(), password.clone()));
        Ok(())
    }

    pub fn forget(server: &Server) {
        all(|kept| kept.remove(&server.url()));
    }
}
#[cfg(test)]
pub use in_memory::{forget, keep, kept};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_belongs_to_one_server_user_and_database() {
        let server = |url: &str| Server::from_url(url).expect("a server").0;
        let shop = server("postgres://me@one.example.com/only_here");
        keep(&shop, &Secret::new("word").expect("a password")).expect("kept");
        for other in ["postgres://me@two.example.com/only_here", "postgres://me@one.example.com:6000/only_here", "postgres://you@one.example.com/only_here", "postgres://me@one.example.com/other"] {
            assert_eq!(kept(&server(other)), None, "{other}");
        }
        assert_eq!(kept(&shop), Secret::new("word"));
        forget(&shop);
        assert_eq!(kept(&shop), None);
    }
}
