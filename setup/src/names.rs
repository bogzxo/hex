//! Names of files and checksums, as they stand in the signed list.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The name of a file below a folder, with forward slashes. It can't lead out of that folder, and Windows, macOS and Linux all
/// take it for the same file. There is no other way to get one than [`Name::new`], also when a list is read.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Name(String);

impl Name {
    /// Takes letters, digits and `._+-()@` and spaces, and nothing that Windows reads as something else than a plain file.
    pub fn new(text: impl Into<String>) -> Result<Self, String> {
        let text = text.into();
        let bad = |why: &str| Err(format!("the name \"{}\" {why}", text.escape_debug()));
        if text.is_empty() || text.len() > 300 {
            return bad("is empty or too long");
        }
        for part in text.split('/') {
            if part.is_empty() || part == "." || part == ".." {
                return bad("leads somewhere else");
            }
            if part.len() > 120 {
                return bad("has a part that is too long");
            }
            // A colon would be a drive or a hidden stream, a backslash a folder on Windows only.
            if let Some(sign) = part.chars().find(|sign| !(sign.is_ascii_alphanumeric() || "._+-()@ ".contains(*sign))) {
                return bad(&format!("has the character {sign:?}"));
            }
            // Windows drops these, so that two names would be one file.
            if part.ends_with(['.', ' ']) || part.starts_with(' ') {
                return bad("begins or ends with a space or ends with a dot");
            }
            let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
            let numbered = |device: &str| stem.strip_prefix(device).is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit());
            if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
                return bad("is a device on Windows");
            }
        }
        Ok(Self(text))
    }

    /// The text with forward slashes.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Where the file is below this folder.
    pub fn under(&self, folder: &Path) -> PathBuf {
        let mut path = folder.to_path_buf();
        path.extend(self.0.split('/'));
        path
    }

    /// The folders above the file, the outermost first.
    pub fn folders(&self) -> impl Iterator<Item = &str> {
        self.0.match_indices('/').map(|(at, _)| &self.0[..at])
    }

    /// The first part, which is a folder or the file itself.
    pub fn first(&self) -> &str {
        self.0.split('/').next().unwrap_or_default()
    }

    /// What is the same for two names that are one file on Windows and macOS.
    pub fn key(&self) -> String {
        self.0.to_ascii_lowercase()
    }
}

impl TryFrom<String> for Name {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        Self::new(text)
    }
}

impl From<Name> for String {
    fn from(name: Name) -> Self {
        name.0
    }
}

impl fmt::Display for Name {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

/// A SHA-256 checksum, written as 64 small hexadecimal digits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Digest(pub [u8; 32]);

impl Digest {
    /// The checksum of these bytes.
    pub fn of(bytes: &[u8]) -> Self {
        use sha2::Digest as _;
        Self(sha2::Sha256::digest(bytes).into())
    }

    /// Reads 64 small hexadecimal digits.
    pub fn read(text: &str) -> Option<Self> {
        let digits = text.as_bytes();
        if digits.len() != 64 || !digits.iter().all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let mut bytes = [0; 32];
        for (at, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).ok()?;
        }
        Some(Self(bytes))
    }
}

impl TryFrom<String> for Digest {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        Self::read(&text).ok_or_else(|| "a checksum isn't 64 hexadecimal digits".into())
    }
}

impl From<Digest> for String {
    fn from(digest: Digest) -> Self {
        digest.to_string()
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(out, "{byte:02x}"))
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{self}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_never_leads_out_of_its_folder() {
        for bad in [
            "", ".", "..", "../a", "a/../b", "a/..", "/a", "a//b", "a/", "\\a", "a\\..\\b", "C:/a", "C:a", "a:stream", "//server/share/a", "\\\\?\\C:\\a", "a/./b",
            "NUL", "nul.txt", "a/CON", "com1", "LPT9.dll", "aux .txt", "a.", "a ", " a", "a/b./c", "a\0b", "a\nb", "a*", "a?", "a|b", "a<b", "ä", "COM¹", "%TEMP%", "~", "$x",
        ] {
            assert!(Name::new(bad).is_err(), "{bad:?} went through");
            assert!(serde_json::from_value::<Name>(bad.into()).is_err(), "{bad:?} went through in a list");
        }
        assert!(Name::new("a/".repeat(149) + &"b".repeat(5)).is_err());
        for good in ["hex-ide.exe", "targets/web/player.wasm", "Assets/hex/extensions/a b (1).json", "common.txt", "console", "COM10", "a..b", ".hex"] {
            let name = Name::new(good).unwrap();
            assert!(name.under(Path::new("root")).starts_with("root"));
        }
    }

    #[test]
    fn folders_come_from_the_outside_in() {
        let name = Name::new("a/b/c.txt").unwrap();
        assert_eq!(name.folders().collect::<Vec<_>>(), ["a", "a/b"]);
        assert_eq!((name.first(), Name::new("x").unwrap().folders().count()), ("a", 0));
    }

    #[test]
    fn a_checksum_is_read_as_it_is_written() {
        let digest = Digest::of(b"");
        assert_eq!(digest.to_string(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(Digest::read(&digest.to_string()), Some(digest));
        assert_eq!(Digest::read(&digest.to_string().to_uppercase()), None);
        assert_eq!(Digest::read("+1"), None);
    }
}
