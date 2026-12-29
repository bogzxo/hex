//! Plays a game that was published for the browser on this machine.

use std::path::Path;
use std::sync::Mutex;

use crate::tools::page_server::Served;

/// The game that is served. It goes on after its dialog is closed, because the page may still need more of it.
static SERVED: Mutex<Option<Served>> = Mutex::new(None);

/// Serves `folder` in place of the game before and returns its address.
pub(super) fn serve(folder: &Path) -> Result<String, String> {
    let served = Served::new(folder, false)?;
    let address = served.address.clone();
    *SERVED.lock().unwrap_or_else(|broken| broken.into_inner()) = Some(served);
    Ok(address)
}
