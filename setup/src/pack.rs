//! Unpacks a download that was checked, and checks each file once more while it is written.

use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use sha2::Digest as _;
use zstd::stream::read::Decoder;

use crate::disk::{self, Writing};
use crate::fault::{Fault, Result};
use crate::list::Pack;
use crate::names::Digest;

/// The far end of what zstd looks back. A patch of a program looks back over all of the old one.
const LOOK_BACK: u32 = 31;

/// Writes the files of a pack as `<checksum>.file` into a folder. `size` knows how large each has to be, and says nothing for those that
/// nobody wants. `old` is the file that a patch starts from.
pub(crate) fn unpack(part: &Path, pack: &Pack, old: Option<&Path>, folder: &Path, size: impl Fn(Digest) -> (u64, bool)) -> Result<()> {
    let bad = || Fault::NotOurs(pack.address.clone());
    let file = File::open(part).map_err(|error| disk::fault(part, error))?;
    let old = old.map(|old| fs::read(old).map_err(|error| disk::fault(old, error))).transpose()?.unwrap_or_default();
    let mut body = if pack.from.is_some() { Decoder::with_ref_prefix(BufReader::new(file), &old) } else { Decoder::with_buffer(BufReader::new(file)) }.map_err(|_| bad())?;
    body.window_log_max(LOOK_BACK).map_err(|_| bad())?;
    let mut piece = vec![0; 256 * 1024];
    for digest in &pack.files {
        let (size, wanted) = size(*digest);
        let to = unpacked(folder, *digest);
        let mut file = if wanted { Some(Writing::new(&to)?) } else { None };
        let (mut left, mut sum) = (size, sha2::Sha256::new());
        while left > 0 {
            let most = piece.len().min(left.try_into().unwrap_or(usize::MAX));
            let read = body.read(&mut piece[..most]).map_err(|_| bad())?;
            if read == 0 {
                return Err(bad());
            }
            sum.update(&piece[..read]);
            if let Some(file) = &mut file {
                file.write(&piece[..read])?;
            }
            left -= read as u64;
        }
        if Digest(sum.finalize().into()) != *digest {
            return Err(bad());
        }
        if let Some(file) = file {
            file.finish()?;
        }
    }
    match body.read(&mut piece[..1]) {
        Ok(0) => Ok(()),
        _ => Err(bad()),
    }
}

/// Where a file waits until it is put into its place.
pub(crate) fn unpacked(folder: &Path, digest: Digest) -> PathBuf {
    folder.join(format!("{digest}.file"))
}

/// Where a download is while it isn't finished.
pub(crate) fn part(folder: &Path, digest: Digest) -> PathBuf {
    folder.join(format!("{digest}.part"))
}

/// Whether a name in the folder of the downloads is one that we gave. `new` is what a copy is called before it is whole.
pub(crate) fn is_ours(name: &str) -> bool {
    let name = name.strip_suffix(".new").unwrap_or(name);
    name.strip_suffix(".part").or_else(|| name.strip_suffix(".file")).is_some_and(|stem| Digest::read(stem).is_some())
}
