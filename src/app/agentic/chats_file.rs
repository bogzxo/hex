//! The file with the chats. It is written on a thread of its own, also while agents work, so that little of a chat is lost
//! when the computer ends in the middle of one, and nobody waits for a slow disk.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::agentic::model::Chat;
use crate::editor::write_atomic;
use crate::settings::shared::{Entries, merged};

type ChatEntries = Entries<Value>;

/// The chats as they are to be written.
pub(super) struct Job {
    pub(super) path: PathBuf,
    pub(super) chats: Vec<Chat>,
    pub(super) selected: Option<u64>,
}

#[derive(Default)]
struct Waits {
    /// Only the last one counts.
    next: Option<Job>,
    is_busy: bool,
}

#[derive(Default)]
struct Shared {
    waits: Mutex<Waits>,
    rests: Condvar,
    /// The chats as this Hex last read or wrote them.
    synced: Mutex<ChatEntries>,
    trouble: Mutex<Option<String>>,
}

/// Writes the chats, one job after the other.
#[derive(Clone, Default)]
pub(super) struct ChatsFile(Arc<Shared>);

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ChatsFile {
    /// Writes them as soon as the thread comes to it.
    pub(super) fn keep(&self, job: Job) {
        {
            let mut waits = held(&self.0.waits);
            waits.next = Some(job);
            if std::mem::replace(&mut waits.is_busy, true) {
                return;
            }
        }
        let theirs = self.clone();
        if std::thread::Builder::new().name("agent-chats".to_owned()).spawn(move || theirs.work()).is_err() {
            self.work();
        }
    }

    fn work(&self) {
        loop {
            let job = {
                let mut waits = held(&self.0.waits);
                waits.is_busy = waits.next.is_some();
                waits.next.take()
            };
            let Some(job) = job else {
                self.0.rests.notify_all();
                return;
            };
            self.save(&job);
        }
    }

    /// Waits until everything is written, but not for ever.
    pub(super) fn finish(&self, within: Duration) {
        let waits = held(&self.0.waits);
        drop(self.0.rests.wait_timeout_while(waits, within, |waits| waits.is_busy));
    }

    /// What went wrong since somebody asked last.
    pub(super) fn trouble(&self) -> Option<String> {
        held(&self.0.trouble).take()
    }

    /// Writes the chats that changed here. Those of another Hex in the same file stay.
    pub(super) fn save(&self, job: &Job) {
        let path = &job.path;
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut synced = held(&self.0.synced);
        // Two that save at once go one after the other. Without the lock it is still saved.
        let lock = std::fs::File::create(path.with_extension("lock")).ok();
        let _held = lock.as_ref().map(std::fs::File::lock);
        let ours = chat_entries(&job.chats);
        let now = match read_chats(path) {
            Ok(now) => now.map(|(chats, _)| chats),
            Err(()) => {
                // Not ours to throw away.
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_nanos());
                let _ = std::fs::rename(path, path.with_extension(format!("broken-{now}.json")));
                None
            }
        };
        // Without a file nobody else has deleted anything.
        let chats = now.map_or_else(|| ours.clone(), |now| merged(&ours, &synced, &now));
        let chats: Vec<_> = chats.into_iter().map(|(_, chat)| chat).collect();
        let payload = serde_json::json!({ "selected": job.selected, "chats": chats });
        let Ok(bytes) = serde_json::to_vec(&payload) else { return };
        match write_atomic(path, &bytes) {
            Ok(()) => *synced = ours,
            Err(error) => *held(&self.0.trouble) = Some(format!("[agentic] can't save the chats: {error}")),
        }
    }

    /// The chats in the file and the selected one. One that this Hex can't read stays in the file.
    pub(super) fn load(path: &Path) -> Option<(Vec<Chat>, Option<u64>)> {
        let (entries, selected) = read_chats(path).ok()??;
        let chats: Vec<Chat> = entries.into_iter().filter_map(|(_, chat)| serde_json::from_value(chat).ok()).collect();
        (!chats.is_empty()).then_some((chats, selected))
    }

    /// These chats are what this Hex has read.
    pub(super) fn has_read(&self, chats: &[Chat]) {
        *held(&self.0.synced) = chat_entries(chats);
    }
}

fn chat_entries(chats: &[Chat]) -> ChatEntries {
    chats.iter().filter_map(|chat| Some((chat.id.to_string(), serde_json::to_value(chat).ok()?))).collect()
}

/// The chats in the file by their number, and the selected one. `None` without a file, an error when it is none of chats.
fn read_chats(path: &Path) -> Result<Option<(ChatEntries, Option<u64>)>, ()> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let mut file: Value = serde_json::from_slice(&bytes).map_err(|_| ())?;
    let selected = file["selected"].as_u64();
    let Some(Value::Array(chats)) = file.get_mut("chats").map(Value::take) else {
        return Err(());
    };
    Ok(Some((chats.into_iter().map(|chat| (chat["id"].to_string(), chat)).collect(), selected)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentic::model::{Fleet, Message, ProviderKind, Role};

    #[test]
    fn the_last_state_of_the_chats_is_the_one_in_the_file() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("agents/chats.json");
        let mut fleet = Fleet::default();
        let id = fleet.new_chat(ProviderKind::Codex, 1);
        let file = ChatsFile::default();
        for at in 0..60 {
            fleet.chat_mut(id).expect("a chat").messages.push(Message::new(Role::Agent, format!("word {at}"), at));
            file.keep(Job { path: path.clone(), chats: fleet.chats.clone(), selected: Some(id) });
        }
        file.finish(Duration::from_secs(20));
        let (chats, selected) = ChatsFile::load(&path).expect("chats");
        assert_eq!((chats[0].messages.len(), selected, file.trouble()), (60, Some(id), None));
        // A folder can't be written as a file, and whoever asks hears of it once.
        file.keep(Job { path: path.join("chats.json"), chats: fleet.chats, selected: None });
        file.finish(Duration::from_secs(20));
        assert!(file.trouble().is_some_and(|why| why.contains("can't save the chats")) && file.trouble().is_none());
    }
}
