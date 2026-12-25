//! What somebody has said yes to, each with the checksum of what they were shown. Such a record lies in Hex's own folder,
//! where no extension and no project can write it.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use hidl_syntax::data;
use horizon_ui::settings::{DiskStorage, SettingsStorage};

/// What stands at the head of such a file.
#[derive(Clone, Copy)]
pub struct Kind {
    pub word: &'static str,
    pub about: &'static str,
}

pub struct Record {
    kind: Kind,
    /// `None` keeps it for this run only.
    file: Option<PathBuf>,
    /// How the file looked when it was read.
    stamp: Option<(SystemTime, u64)>,
    sums: BTreeMap<String, String>,
}

impl Record {
    pub const fn empty(kind: Kind) -> Self {
        Self { kind, file: None, stamp: None, sums: BTreeMap::new() }
    }

    /// Reads the record. Also says why nothing is trusted if it is there and can't be read.
    pub fn read(kind: Kind, file: PathBuf) -> (Self, Option<String>) {
        // Taken first, so that a change while it is read counts as one.
        let stamp = stamp_of(&file);
        let (sums, wrong) = match read(kind, &file) {
            Ok(sums) => (sums, None),
            Err(why) => (BTreeMap::new(), Some(why)),
        };
        (Self { kind, file: Some(file), stamp, sums }, wrong)
    }

    /// Reads the record again if another window of Hex has written it. Whether it has, and why the record can't be read.
    pub fn read_again(&mut self) -> (bool, Option<String>) {
        let Some(file) = &self.file else { return (false, None) };
        if stamp_of(file) == self.stamp {
            return (false, None);
        }
        let (now, wrong) = Self::read(self.kind, file.clone());
        *self = now;
        (true, wrong)
    }

    pub fn sum_of(&self, key: &str) -> Option<&str> {
        self.sums.get(key).map(String::as_str)
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.sums.keys()
    }

    /// From now on it is trusted. An error says that this isn't kept for the next start.
    pub fn give(&mut self, key: String, sum: String) -> Result<(), String> {
        self.sums.insert(key.clone(), sum.clone());
        self.keep(|sums| {
            sums.insert(key, sum);
        })
    }

    /// An error says that it is trusted again at the next start.
    pub fn take_back(&mut self, key: &str) -> Result<(), String> {
        self.sums.remove(key);
        self.keep(|sums| {
            sums.remove(key);
        })
    }

    /// Forgets what isn't there any more, so that what stands in the record can also be shown.
    pub fn forget(&mut self, is_gone: impl Fn(&String) -> bool) {
        if self.sums.keys().any(&is_gone) {
            self.sums.retain(|key, _| !is_gone(key));
            // They are left out again at the next start if this can't be written.
            let _ = self.keep(|sums| sums.retain(|key, _| !is_gone(key)));
        }
    }

    /// Puts one change into the file, whatever another Hex has written there since. Without the lock a Hex that gives
    /// trust could bring back what this one takes away.
    fn keep(&self, change: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<(), String> {
        let Some(file) = &self.file else { return Ok(()) };
        let told = |error: std::io::Error| format!("{}: {error}", file.display());
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(told)?;
        }
        let lock = File::create(file.with_extension("lock")).map_err(told)?;
        lock.lock().map_err(told)?;
        let mut sums = read(self.kind, file).unwrap_or_default();
        change(&mut sums);
        let mut text = format!("{}{} {{\n", self.kind.about, self.kind.word);
        for (key, sum) in &sums {
            text += &format!("    {}: \"{sum}\",\n", quoted(key));
        }
        text += "}\n";
        DiskStorage.write(file, &text).map_err(told)
    }
}

fn stamp_of(file: &Path) -> Option<(SystemTime, u64)> {
    let about = std::fs::metadata(file).ok()?;
    Some((about.modified().ok()?, about.len()))
}

/// All or nothing: a record with one mistake in it could have others that nobody sees.
fn read(kind: Kind, file: &Path) -> Result<BTreeMap<String, String>, String> {
    let text = match DiskStorage.read(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error.to_string()),
    };
    let data = data::read(&text).map_err(|wrong| wrong.first().map_or_else(String::new, |one| one.message.clone()))?;
    if data.kind != kind.word {
        return Err(format!("it begins with '{}' and not with '{}'", data.kind, kind.word));
    }
    let mut sums = BTreeMap::new();
    for entry in &data.entries {
        let sum = match &entry.item.value {
            data::Value::Text(sum) if sum.len() == 64 && sum.bytes().all(|byte| byte.is_ascii_hexdigit()) => sum,
            _ => return Err(format!("what stands behind {} is no checksum", entry.key)),
        };
        sums.insert(entry.key.to_string(), sum.clone());
    }
    Ok(sums)
}

/// A folder has no control characters in its name, so these two are all that could end the text early.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}
