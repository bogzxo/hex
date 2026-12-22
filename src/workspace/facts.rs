//! File properties inspection without opening files in an editor.
//! Ported from `Hex.Core.HexFileFacts`.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

const TEXT_READ_LIMIT: u64 = 256 * 1024;
const LOOKS_LIKE_TEXT_LIMIT: u64 = 8_000;
const IMAGE_READ_LIMIT: u64 = 64 * 1024;

/// Encoding, line endings, indentation, and line count of the beginning of a text file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFacts {
    pub encoding: String,
    pub line_endings: String,
    pub indentation: String,
    pub lines: usize,
}

/// Dimensions and container format read from an image file header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageFacts {
    pub width: u32,
    pub height: u32,
    pub format: String,
}

/// Combined metadata summary for a file or directory on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFacts {
    pub size_bytes: u64,
    pub size_label: String,
    pub size_exact_label: String,
    pub is_directory: bool,
    pub is_text: bool,
    pub text: Option<TextFacts>,
    pub image: Option<ImageFacts>,
}

/// Format a byte count as human-readable text (`812 bytes`, `14.2 KB`, `3.1 MB`, `1.25 GB`).
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        if bytes == 1 {
            "1 byte".to_string()
        } else {
            format!("{bytes} bytes")
        }
    } else if bytes < 1024 * 1024 {
        trim_decimal(format!("{:.1}", bytes as f64 / 1024.0), " KB")
    } else if bytes < 1024 * 1024 * 1024 {
        trim_decimal(format!("{:.1}", bytes as f64 / (1024.0 * 1024.0)), " MB")
    } else {
        trim_decimal(
            format!("{:.2}", bytes as f64 / (1024.0 * 1024.0 * 1024.0)),
            " GB",
        )
    }
}

/// Format a byte count with the exact grouped count after it for larger files.
pub fn format_size_exact(bytes: u64) -> String {
    if bytes < 1024 {
        format_size(bytes)
    } else {
        format!("{} ({} bytes)", format_size(bytes), format_grouped(bytes))
    }
}

fn trim_decimal(mut formatted: String, suffix: &str) -> String {
    if formatted.contains('.') {
        while formatted.ends_with('0') {
            formatted.pop();
        }
        if formatted.ends_with('.') {
            formatted.pop();
        }
    }
    formatted.push_str(suffix);
    formatted
}

fn format_grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Read facts for a file or folder on disk.
pub fn read_file_facts(path: &Path) -> io::Result<FileFacts> {
    let meta = std::fs::metadata(path)?;
    if meta.is_dir() {
        return Ok(FileFacts {
            size_bytes: 0,
            size_label: "0 bytes".to_string(),
            size_exact_label: "0 bytes".to_string(),
            is_directory: true,
            is_text: false,
            text: None,
            image: None,
        });
    }

    let size_bytes = meta.len();
    let is_text = looks_like_text(path);
    let text = if is_text {
        read_text_facts(path).ok()
    } else {
        None
    };
    let image = read_image_facts(path);

    Ok(FileFacts {
        size_bytes,
        size_label: format_size(size_bytes),
        size_exact_label: format_size_exact(size_bytes),
        is_directory: false,
        is_text,
        text,
        image,
    })
}

/// Read encoding, line endings, and indentation facts from the start of a file.
pub fn read_text_facts(path: &Path) -> io::Result<TextFacts> {
    let bytes = read_prefix(path, TEXT_READ_LIMIT)?;
    Ok(analyze_text_bytes(&bytes))
}

/// Analyze text encoding, line endings, and indentation from raw bytes.
pub fn analyze_text_bytes(bytes: &[u8]) -> TextFacts {
    let (encoding, text): (&str, String) =
        if bytes.len() >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF {
            (
                "UTF-8 with BOM",
                String::from_utf8_lossy(&bytes[3..]).into_owned(),
            )
        } else if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
            ("UTF-16 LE", decode_utf16(&bytes[2..], false))
        } else if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
            ("UTF-16 BE", decode_utf16(&bytes[2..], true))
        } else if is_utf8_prefix(bytes) {
            let enc = if bytes.iter().any(|&b| b > 0x7F) {
                "UTF-8"
            } else {
                "UTF-8 (ASCII)"
            };
            (enc, String::from_utf8_lossy(bytes).into_owned())
        } else {
            (
                "Windows-1252",
                bytes.iter().map(|&b| b as char).collect::<String>(),
            )
        };

    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut cr = 0usize;
    let mut lines = usize::from(!text.is_empty());

    let chars = text.as_bytes();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == b'\r' {
            if i + 1 < chars.len() && chars[i + 1] == b'\n' {
                crlf += 1;
                i += 1;
            } else {
                cr += 1;
            }
            lines += 1;
        } else if chars[i] == b'\n' {
            lf += 1;
            lines += 1;
        }
        i += 1;
    }

    let line_endings = match (crlf, lf, cr) {
        (0, 0, 0) => "None",
        (_, 0, 0) => "CRLF",
        (0, _, 0) => "LF",
        (0, 0, _) => "CR",
        _ if crlf >= lf => "Mixed, mostly CRLF",
        _ => "Mixed, mostly LF",
    };

    TextFacts {
        encoding: encoding.to_string(),
        line_endings: line_endings.to_string(),
        indentation: detect_indentation(&text),
        lines,
    }
}

fn decode_utf16(bytes: &[u8], big_endian: bool) -> String {
    let even = bytes.len() & !1;
    let units: Vec<u16> = bytes[..even]
        .chunks_exact(2)
        .map(|pair| {
            if big_endian {
                u16::from_be_bytes([pair[0], pair[1]])
            } else {
                u16::from_le_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

fn detect_indentation(text: &str) -> String {
    let mut tabs = 0usize;
    let mut spaced = 0usize;
    let mut steps: HashMap<usize, usize> = HashMap::new();
    let mut previous = 0usize;

    for line in text.split('\n') {
        if line.chars().all(char::is_whitespace) {
            continue;
        }
        if line.starts_with('\t') {
            tabs += 1;
            continue;
        }
        let spaces = line.bytes().take_while(|&b| b == b' ').count();
        if spaces > 0 {
            spaced += 1;
        }
        let step = spaces.abs_diff(previous);
        if (1..=8).contains(&step) {
            *steps.entry(step).or_insert(0) += 1;
        }
        previous = spaces;
    }

    if tabs == 0 && spaced == 0 {
        return "None".to_string();
    }
    if tabs > spaced {
        return "Tabs".to_string();
    }
    let usual = steps
        .into_iter()
        .max_by(|(step_a, count_a), (step_b, count_b)| {
            count_a.cmp(count_b).then_with(|| step_b.cmp(step_a))
        })
        .map(|(step, _)| step)
        .unwrap_or(4);
    if usual == 1 {
        "1 space".to_string()
    } else {
        format!("{usual} spaces")
    }
}

/// Checks whether bytes read as valid UTF-8, tolerating a truncated multi-byte sequence at the end.
fn is_utf8_prefix(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let more = if b < 0x80 {
            0
        } else if (b & 0xE0) == 0xC0 {
            1
        } else if (b & 0xF0) == 0xE0 {
            2
        } else if (b & 0xF8) == 0xF0 {
            3
        } else {
            return false;
        };
        for j in 1..=more {
            if i + j >= bytes.len() {
                return true;
            }
            if (bytes[i + j] & 0xC0) != 0x80 {
                return false;
            }
        }
        i += more + 1;
    }
    true
}

/// True when a file looks like text (no NUL in first 8000 bytes, or UTF-16 BOM present).
pub fn looks_like_text(path: &Path) -> bool {
    let Ok(head) = read_prefix(path, LOOKS_LIKE_TEXT_LIMIT) else {
        return false;
    };
    let utf16 = head.len() >= 2
        && ((head[0] == 0xFF && head[1] == 0xFE) || (head[0] == 0xFE && head[1] == 0xFF));
    utf16 || !head.contains(&0)
}

/// Read image dimensions and format from the header of a file (`PNG`, `GIF`, `BMP`, `ICO`, `WebP`, `JPEG`).
pub fn read_image_facts(path: &Path) -> Option<ImageFacts> {
    let head = read_prefix(path, IMAGE_READ_LIMIT).ok()?;
    parse_image_header(&head)
}

/// Parse image dimensions and format from the leading bytes of a file.
pub fn parse_image_header(head: &[u8]) -> Option<ImageFacts> {
    if head.len() >= 24 && head[..8] == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some(ImageFacts {
            width: u32::from_be_bytes([head[16], head[17], head[18], head[19]]),
            height: u32::from_be_bytes([head[20], head[21], head[22], head[23]]),
            format: "PNG".to_string(),
        });
    }
    if head.len() >= 10 && &head[..3] == b"GIF" {
        return Some(ImageFacts {
            width: u32::from(u16::from_le_bytes([head[6], head[7]])),
            height: u32::from(u16::from_le_bytes([head[8], head[9]])),
            format: "GIF".to_string(),
        });
    }
    if head.len() >= 26 && &head[..2] == b"BM" {
        let width = i32::from_le_bytes([head[18], head[19], head[20], head[21]]);
        let height = i32::from_le_bytes([head[22], head[23], head[24], head[25]]);
        return Some(ImageFacts {
            width: width.unsigned_abs(),
            height: height.unsigned_abs(),
            format: "BMP".to_string(),
        });
    }
    if head.len() >= 8 && head[..4] == [0, 0, 1, 0] {
        return Some(ImageFacts {
            width: if head[6] == 0 {
                256
            } else {
                u32::from(head[6])
            },
            height: if head[7] == 0 {
                256
            } else {
                u32::from(head[7])
            },
            format: "ICO".to_string(),
        });
    }
    if head.len() >= 30 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return parse_webp(head);
    }
    if head.len() >= 4 && head[0] == 0xFF && head[1] == 0xD8 {
        return parse_jpeg(head);
    }
    None
}

fn parse_webp(head: &[u8]) -> Option<ImageFacts> {
    let chunk = &head[12..16];
    if chunk == b"VP8X" && head.len() >= 30 {
        let width =
            1 + (u32::from(head[24]) | (u32::from(head[25]) << 8) | (u32::from(head[26]) << 16));
        let height =
            1 + (u32::from(head[27]) | (u32::from(head[28]) << 8) | (u32::from(head[29]) << 16));
        return Some(ImageFacts {
            width,
            height,
            format: "WebP".to_string(),
        });
    }
    if chunk == b"VP8L" && head.len() >= 25 {
        let bits = u32::from_le_bytes([head[21], head[22], head[23], head[24]]);
        return Some(ImageFacts {
            width: (bits & 0x3FFF) + 1,
            height: ((bits >> 14) & 0x3FFF) + 1,
            format: "WebP".to_string(),
        });
    }
    if chunk == b"VP8 " && head.len() >= 30 {
        let width = u32::from(u16::from_le_bytes([head[26], head[27]]) & 0x3FFF);
        let height = u32::from(u16::from_le_bytes([head[28], head[29]]) & 0x3FFF);
        return Some(ImageFacts {
            width,
            height,
            format: "WebP".to_string(),
        });
    }
    None
}

fn parse_jpeg(head: &[u8]) -> Option<ImageFacts> {
    let mut at = 2usize;
    while at + 9 < head.len() {
        if head[at] != 0xFF {
            return None;
        }
        let marker = head[at + 1];
        let length = usize::from(u16::from_be_bytes([head[at + 2], head[at + 3]]));
        if length < 2 {
            return None;
        }
        let is_sof = (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            return Some(ImageFacts {
                height: u32::from(u16::from_be_bytes([head[at + 5], head[at + 6]])),
                width: u32::from(u16::from_be_bytes([head[at + 7], head[at + 8]])),
                format: "JPEG".to_string(),
            });
        }
        at = at.checked_add(2 + length)?;
    }
    None
}

fn read_prefix(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut buf = Vec::new();
    file.by_ref().take(limit).read_to_end(&mut buf)?;
    Ok(buf)
}
