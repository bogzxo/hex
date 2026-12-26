//! Files from before Unicode, written in the code page of a Windows or in one of an older system.
//!
//! A text is only taken for one in such an encoding when writing it again gives the same bytes, so opening and saving a file
//! never changes what nobody touched.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, WINDOWS_1252};

/// The encodings to choose from, as people know them and as the standard calls them.
const KNOWN: [(&str, &str); 23] = [
    ("Western (Windows 1252)", "windows-1252"),
    ("Western (ISO 8859-15)", "iso-8859-15"),
    ("Central European (Windows 1250)", "windows-1250"),
    ("Central European (ISO 8859-2)", "iso-8859-2"),
    ("Cyrillic (Windows 1251)", "windows-1251"),
    ("Cyrillic (KOI8-R)", "koi8-r"),
    ("Cyrillic (KOI8-U)", "koi8-u"),
    ("Cyrillic (CP 866)", "ibm866"),
    ("Greek (Windows 1253)", "windows-1253"),
    ("Greek (ISO 8859-7)", "iso-8859-7"),
    ("Turkish (Windows 1254)", "windows-1254"),
    ("Hebrew (Windows 1255)", "windows-1255"),
    ("Arabic (Windows 1256)", "windows-1256"),
    ("Baltic (Windows 1257)", "windows-1257"),
    ("Vietnamese (Windows 1258)", "windows-1258"),
    ("Thai (Windows 874)", "windows-874"),
    ("Japanese (Shift JIS)", "shift_jis"),
    ("Japanese (EUC-JP)", "euc-jp"),
    ("Korean (EUC-KR)", "euc-kr"),
    ("Simplified Chinese (GBK)", "gbk"),
    ("Simplified Chinese (GB 18030)", "gb18030"),
    ("Traditional Chinese (Big5)", "big5"),
    ("Western (Mac Roman)", "macintosh"),
];

pub fn all() -> impl Iterator<Item = &'static Encoding> {
    KNOWN.iter().filter_map(|(_, name)| Encoding::for_label(name.as_bytes()))
}

/// The name for people.
pub fn label(encoding: &'static Encoding) -> &'static str {
    let known = KNOWN.iter().find(|(_, name)| Encoding::for_label(name.as_bytes()) == Some(encoding));
    known.map_or(encoding.name(), |(label, _)| label)
}

/// The encodings of the files that were open, picked by hand or guessed from what was in them then. Whatever else reads such a
/// file has to read it like its tab, or a comparison shows changes that nobody made.
static OPENED: LazyLock<Mutex<HashMap<PathBuf, &'static Encoding>>> = LazyLock::new(Mutex::default);

fn key(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Keeps the encoding a file is open in. `None` for one of Unicode, which its bytes tell.
pub fn remember(path: &Path, encoding: Option<&'static Encoding>) {
    let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
    match encoding {
        Some(encoding) => _ = opened.insert(key(path), encoding),
        None if !opened.is_empty() => _ = opened.remove(&key(path)),
        None => {}
    }
}

/// Reads the bytes of `path`, which are no UTF-8, in the encoding the file is open in or in the one that fits them best. `None` when
/// they are no text.
pub fn read(bytes: &[u8], path: &Path) -> Option<(String, &'static Encoding)> {
    let opened = {
        let opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
        (!opened.is_empty()).then(|| opened.get(&key(path)).copied()).flatten()
    };
    opened.and_then(|encoding| Some((decode(bytes, encoding)?, encoding))).or_else(|| guess(bytes))
}

fn guess(bytes: &[u8]) -> Option<(String, &'static Encoding)> {
    if bytes.iter().any(|byte| byte.is_ascii_control() && !matches!(byte, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b)) {
        return None;
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let best = detector.guess(None, Utf8Detection::Deny);
    // Every byte is a character of the last one.
    [best, WINDOWS_1252].into_iter().find_map(|encoding| Some((decode(bytes, encoding)?, encoding)))
}

/// The text of `bytes`, or `None` when it wouldn't become the same bytes again.
pub fn decode(bytes: &[u8], encoding: &'static Encoding) -> Option<String> {
    let text = encoding.decode_without_bom_handling_and_without_replacement(bytes)?;
    encode(&text, encoding).is_ok_and(|same| same == bytes).then(|| text.into_owned())
}

/// The text of `bytes` with a sign for each one that has no character there.
pub fn decode_lossy(bytes: &[u8], encoding: &'static Encoding) -> String {
    encoding.decode_without_bom_handling(bytes).0.into_owned()
}

/// The bytes of `text`, or the first character that `encoding` doesn't have.
pub fn encode(text: &str, encoding: &'static Encoding) -> Result<Vec<u8>, char> {
    let (bytes, _, failed) = encoding.encode(text);
    if failed {
        let missing = |ch: &char| encoding.encode(ch.encode_utf8(&mut [0; 4])).2;
        return Err(text.chars().find(missing).unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    Ok(bytes.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_encoding_in_the_list_is_known_once() {
        let known: Vec<_> = all().collect();
        assert_eq!(known.len(), KNOWN.len());
        for (at, encoding) in known.iter().enumerate() {
            assert_eq!(label(encoding), KNOWN[at].0);
        }
    }

    #[test]
    fn a_text_from_before_unicode_is_read_in_its_encoding() {
        for (text, name) in [
            ("// Gr\u{f6}\u{df}e des Fensters in Punkten, f\u{fc}r \u{c4}nderungen siehe unten\nint x;\n", "windows-1252"),
            ("// \u{440}\u{430}\u{437}\u{43c}\u{435}\u{440} \u{43e}\u{43a}\u{43d}\u{430} \u{432} \u{442}\u{43e}\u{447}\u{43a}\u{430}\u{445}\nint x;\n", "windows-1251"),
            ("// \u{30a6}\u{30a3}\u{30f3}\u{30c9}\u{30a6}\u{306e}\u{5927}\u{304d}\u{3055}\u{3067}\u{3059}\nint x;\n", "shift_jis"),
        ] {
            let encoding = Encoding::for_label(name.as_bytes()).expect("an encoding");
            let bytes = encode(text, encoding).expect("it has all of them");
            let (read, found) = guess(&bytes).expect("a text");
            assert_eq!((read.as_str(), found.name()), (text, encoding.name()));
        }
        assert!(guess(b"\x01\x02\xff").is_none());
    }

    #[test]
    fn a_character_that_an_encoding_does_not_have_is_named() {
        assert_eq!(encode("a \u{2192} b", WINDOWS_1252), Err('\u{2192}'));
        assert_eq!(encode("\u{20ac}", WINDOWS_1252), Ok(vec![0x80]));
    }
}
