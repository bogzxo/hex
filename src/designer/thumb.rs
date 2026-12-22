//! Pictures for the designer: what an `asset("...")` value or an image component shows, as a thumbnail in the inspector
//! and on the canvas.
//!
//! A picture comes two ways. The HIDL server's `hidl/assetThumbnail` hands it over as base64 inside of the workspace's
//! asset roots ([`Thumbnails::accept`]); with no server the designer reads a safe workspace file itself
//! ([`read_workspace_asset`]): a relative path with no `..`, found under the layout's folder or a workspace folder,
//! that stays inside of that folder once links are resolved, and not bigger than [`MAX_BYTES`].
//!
//! PNG and JPEG are decoded by the engine, BMP and QOI here (the engine's decoder doesn't read them), anything else
//! shows its header's size and no picture. Nothing here draws: the view takes a [`horizon_graphics::Image`] and the
//! rectangle.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use horizon_graphics::{Filter, Image};

use super::wire::AssetInfo;

/// Biggest picture file the designer reads itself, the same as the server's inline limit.
pub const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Most pictures kept.
const MAX_ENTRIES: usize = 96;
/// Longest edge decoded.
const MAX_EDGE: u32 = 8192;

/// A decoded picture.
#[derive(Clone, Debug)]
pub struct Thumb {
    pub image: Image,
    pub width: u32,
    pub height: u32,
    pub format: String,
}

/// What is known of one asset.
#[derive(Clone, Debug)]
pub enum ThumbState {
    /// Asked for, no answer yet.
    Pending,
    /// A picture.
    Ready(Thumb),
    /// Found, but there is no picture to draw (a format that isn't read, too big): what it is, if it says.
    Described(String),
    /// Not found, or not allowed, with why.
    Missing(String),
}

/// The pictures of one layout.
#[derive(Debug, Default)]
pub struct Thumbnails {
    entries: HashMap<String, (String, ThumbState)>,
    order: Vec<String>,
}

impl Thumbnails {
    pub fn get(&self, path: &str) -> Option<&ThumbState> {
        self.entries.get(path).map(|(_, state)| state)
    }

    /// Whether the path has never been asked about.
    pub fn is_unknown(&self, path: &str) -> bool {
        !self.entries.contains_key(path)
    }

    pub fn mark_pending(&mut self, path: &str) {
        self.put(path, String::new(), ThumbState::Pending);
    }

    fn put(&mut self, path: &str, key: String, state: ThumbState) {
        if !self.entries.contains_key(path) {
            self.order.push(path.to_owned());
            while self.order.len() > MAX_ENTRIES {
                let gone = self.order.remove(0);
                self.entries.remove(&gone);
            }
        }
        self.entries.insert(path.to_owned(), (key, state));
    }

    pub fn set(&mut self, path: &str, state: ThumbState) {
        self.put(path, String::new(), state);
    }

    /// Takes the server's answer about a path. Pixels come from `data` when it was asked for inline; a file that fits
    /// but came without data is `Described` by its header.
    pub fn accept(&mut self, info: &AssetInfo) {
        let path = info.path.as_str();
        if let Some((key, state)) = self.entries.get(path) {
            if !info.cache_key.is_empty() && *key == info.cache_key && !matches!(state, ThumbState::Pending) {
                return;
            }
        }
        let state = if !info.exists {
            ThumbState::Missing(format!("{path} is not in the asset folders"))
        } else if info.too_large {
            ThumbState::Described(format!("{} bytes, too big to show", info.bytes))
        } else if let Some(data) = &info.data {
            match decode(data) {
                Ok(thumb) => ThumbState::Ready(thumb),
                Err(why) => ThumbState::Described(describe(info, Some(why.as_str()))),
            }
        } else {
            ThumbState::Described(describe(info, None))
        };
        self.put(path, info.cache_key.clone(), state);
    }

    /// Whether the server's answer had a header but no pixels: the view asks again with `inline: true`.
    pub fn wants_pixels(&self, path: &str, info: &AssetInfo) -> bool {
        info.exists
            && !info.too_large
            && info.data.is_none()
            && !info.inline_skipped
            && info.image.is_some()
            && !matches!(self.get(path), Some(ThumbState::Ready(_)))
    }
}

fn describe(info: &AssetInfo, why: Option<&str>) -> String {
    match (&info.image, why) {
        (Some((format, width, height)), Some(why)) => format!("{format} {width} \u{00d7} {height} ({why})"),
        (Some((format, width, height)), None) => format!("{format} {width} \u{00d7} {height}"),
        (None, Some(why)) => why.to_owned(),
        (None, None) => format!("{} ({} bytes)", info.kind, info.bytes),
    }
}

/// Decodes a picture file, whichever of the formats it is.
pub fn decode(bytes: &[u8]) -> Result<Thumb, String> {
    if bytes.starts_with(b"qoif") {
        let (width, height, rgba) = decode_qoi(bytes)?;
        return finish(width, height, rgba, "qoi");
    }
    if bytes.starts_with(b"BM") {
        let (width, height, rgba) = decode_bmp(bytes)?;
        return finish(width, height, rgba, "bmp");
    }
    let format = if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        "jpeg"
    } else {
        return Err("a format the designer doesn't draw".to_owned());
    };
    let image = Image::decode(bytes, Filter::Linear).map_err(|why| why.to_string())?;
    Ok(Thumb {
        width: image.width(),
        height: image.height(),
        image,
        format: format.to_owned(),
    })
}

fn finish(width: u32, height: u32, rgba: Vec<u8>, format: &str) -> Result<Thumb, String> {
    let image = Image::from_rgba(width, height, rgba, Filter::Linear).map_err(|why| why.to_string())?;
    Ok(Thumb {
        width,
        height,
        image,
        format: format.to_owned(),
    })
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// QOI: <https://qoiformat.org/qoi-specification.pdf>.
pub fn decode_qoi(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let bad = || "the QOI file is cut short".to_owned();
    if bytes.len() < 14 + 8 || !bytes.starts_with(b"qoif") {
        return Err(bad());
    }
    let width = be32(bytes, 4).ok_or_else(bad)?;
    let height = be32(bytes, 8).ok_or_else(bad)?;
    if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
        return Err(format!("{width} \u{00d7} {height} is not a size the designer reads"));
    }
    let pixels = width as usize * height as usize;
    let mut out = Vec::with_capacity(pixels * 4);
    let mut table = [[0u8; 4]; 64];
    let mut px = [0u8, 0, 0, 255];
    let mut at = 14usize;
    let end = bytes.len() - 8;
    let mut run = 0u32;
    for _ in 0..pixels {
        if run > 0 {
            run -= 1;
        } else if at < end {
            let tag = bytes[at];
            at += 1;
            if tag == 0xfe {
                let rgb = bytes.get(at..at + 3).ok_or_else(bad)?;
                px[0] = rgb[0];
                px[1] = rgb[1];
                px[2] = rgb[2];
                at += 3;
            } else if tag == 0xff {
                let rgba = bytes.get(at..at + 4).ok_or_else(bad)?;
                px.copy_from_slice(rgba);
                at += 4;
            } else {
                match tag >> 6 {
                    0 => px = table[(tag & 0x3f) as usize],
                    1 => {
                        px[0] = px[0].wrapping_add(((tag >> 4) & 3).wrapping_sub(2));
                        px[1] = px[1].wrapping_add(((tag >> 2) & 3).wrapping_sub(2));
                        px[2] = px[2].wrapping_add((tag & 3).wrapping_sub(2));
                    }
                    2 => {
                        let next = *bytes.get(at).ok_or_else(bad)?;
                        at += 1;
                        let green = (tag & 0x3f).wrapping_sub(32);
                        px[0] = px[0].wrapping_add(green.wrapping_sub(8).wrapping_add(next >> 4));
                        px[1] = px[1].wrapping_add(green);
                        px[2] = px[2].wrapping_add(green.wrapping_sub(8).wrapping_add(next & 0x0f));
                    }
                    _ => run = u32::from(tag & 0x3f),
                }
            }
            let hash = (usize::from(px[0]) * 3 + usize::from(px[1]) * 5 + usize::from(px[2]) * 7 + usize::from(px[3]) * 11) % 64;
            table[hash] = px;
        }
        out.extend_from_slice(&px);
    }
    Ok((width, height, out))
}

/// BMP, uncompressed 24 and 32 bits per pixel (what an editor writes), bottom up or top down.
pub fn decode_bmp(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let bad = || "the BMP file is cut short".to_owned();
    if !bytes.starts_with(b"BM") {
        return Err(bad());
    }
    let data_at = le32(bytes, 10).ok_or_else(bad)? as usize;
    let header = le32(bytes, 14).ok_or_else(bad)?;
    if header < 40 {
        return Err("an old BMP header the designer doesn't read".to_owned());
    }
    let width = le32(bytes, 18).ok_or_else(bad)? as i32;
    let raw_height = le32(bytes, 22).ok_or_else(bad)? as i32;
    let bits = le16(bytes, 28).ok_or_else(bad)?;
    let compression = le32(bytes, 30).ok_or_else(bad)?;
    if !(bits == 24 || bits == 32) || !(compression == 0 || compression == 3) {
        return Err(format!("a {bits}-bit BMP with compression {compression} isn't drawn"));
    }
    let top_down = raw_height < 0;
    let (width, height) = (width.unsigned_abs(), raw_height.unsigned_abs());
    if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
        return Err(format!("{width} \u{00d7} {height} is not a size the designer reads"));
    }
    let bytes_per_pixel = usize::from(bits / 8);
    let stride = (width as usize * bytes_per_pixel).div_ceil(4) * 4;
    let mut out = vec![0u8; width as usize * height as usize * 4];
    for row in 0..height as usize {
        let source_row = if top_down { row } else { height as usize - 1 - row };
        let start = data_at + source_row * stride;
        let line = bytes.get(start..start + width as usize * bytes_per_pixel).ok_or_else(bad)?;
        for column in 0..width as usize {
            let from = column * bytes_per_pixel;
            let to = (row * width as usize + column) * 4;
            out[to] = line[from + 2];
            out[to + 1] = line[from + 1];
            out[to + 2] = line[from];
            out[to + 3] = if bytes_per_pixel == 4 { line[from + 3] } else { 255 };
        }
    }
    // A 32-bit BMP with no alpha written at all is opaque
    if bytes_per_pixel == 4 && out.chunks_exact(4).all(|px| px[3] == 0) {
        for px in out.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    Ok((width, height, out))
}

/// Where a relative asset path is under the folders a layout may take assets from, or why not. The path may not be
/// absolute, hold `..` or a drive, and what it finds must stay inside of its folder once links are resolved.
pub fn resolve_workspace_asset(relative: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let normalized = relative.replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.contains(':')
        || normalized.split('/').any(|part| part == ".." || part.is_empty())
    {
        return Err(format!("{relative} has to be a relative path inside of the asset folders"));
    }
    for root in roots {
        let Ok(base) = std::fs::canonicalize(root) else {
            continue;
        };
        let Ok(real) = std::fs::canonicalize(base.join(Path::new(&normalized))) else {
            continue;
        };
        if real.starts_with(&base) && std::fs::metadata(&real).is_ok_and(|meta| meta.is_file()) {
            return Ok(real);
        }
    }
    Err(format!("{relative} is not in the asset folders"))
}

/// Reads and decodes a workspace picture with no server: for the layout's folder and the workspace's.
pub fn read_workspace_asset(relative: &str, roots: &[PathBuf]) -> ThumbState {
    let file = match resolve_workspace_asset(relative, roots) {
        Ok(file) => file,
        Err(why) => return ThumbState::Missing(why),
    };
    let size = match std::fs::metadata(&file) {
        Ok(meta) => meta.len(),
        Err(why) => return ThumbState::Missing(why.to_string()),
    };
    if size > MAX_BYTES {
        return ThumbState::Described(format!("{size} bytes, too big to show"));
    }
    match std::fs::read(&file) {
        Ok(bytes) => match decode(&bytes) {
            Ok(thumb) => ThumbState::Ready(thumb),
            Err(why) => ThumbState::Described(why),
        },
        Err(why) => ThumbState::Missing(why.to_string()),
    }
}

/// The folders a layout takes assets from with no server: its own folder, then the workspace's.
pub fn asset_roots(layout: Option<&Path>, workspace: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(folder) = layout.and_then(Path::parent) {
        roots.push(folder.to_path_buf());
    }
    for root in workspace {
        if !roots.contains(root) {
            roots.push(root.clone());
        }
    }
    roots
}

/// A rectangle's worth of picture: the largest `(w, h)` of the picture's proportions that fits in `(max_w, max_h)`.
pub fn fit_within(picture: (u32, u32), max: (f32, f32)) -> (f32, f32) {
    if picture.0 == 0 || picture.1 == 0 || max.0 <= 0.0 || max.1 <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = (max.0 / picture.0 as f32).min(max.1 / picture.1 as f32);
    (picture.0 as f32 * scale, picture.1 as f32 * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_two_pixel_bmp_reads_bottom_up() {
        let mut file = Vec::new();
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(&54u32.to_le_bytes());
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(&1i32.to_le_bytes());
        file.extend_from_slice(&2i32.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&24u16.to_le_bytes());
        file.extend_from_slice(&[0; 24]);
        // Bottom row first: blue, then red (BGR), each padded to four bytes
        file.extend_from_slice(&[255, 0, 0, 0]);
        file.extend_from_slice(&[0, 0, 255, 0]);
        let (width, height, rgba) = decode_bmp(&file).unwrap();
        assert_eq!((width, height), (1, 2));
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[0, 0, 255, 255]);
    }

    #[test]
    fn qoi_runs_and_raw_pixels_read() {
        let mut file = Vec::new();
        file.extend_from_slice(b"qoif");
        file.extend_from_slice(&2u32.to_be_bytes());
        file.extend_from_slice(&1u32.to_be_bytes());
        file.extend_from_slice(&[4, 0]);
        // One RGB pixel, then a run of one more of it
        file.extend_from_slice(&[0xfe, 10, 20, 30, 0xc0]);
        file.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        let (width, height, rgba) = decode_qoi(&file).unwrap();
        assert_eq!((width, height), (2, 1));
        assert_eq!(rgba, vec![10, 20, 30, 255, 10, 20, 30, 255]);
    }

    #[test]
    fn paths_that_climb_out_are_refused() {
        let roots = vec![PathBuf::from(".")];
        assert!(resolve_workspace_asset("../secret.png", &roots).is_err());
        assert!(resolve_workspace_asset("/etc/passwd", &roots).is_err());
        assert!(resolve_workspace_asset("C:/x.png", &roots).is_err());
        assert!(resolve_workspace_asset("a//b.png", &roots).is_err());
    }

    #[test]
    fn pictures_fit_with_their_proportions() {
        assert_eq!(fit_within((200, 100), (50.0, 50.0)), (50.0, 25.0));
        assert_eq!(fit_within((0, 100), (50.0, 50.0)), (0.0, 0.0));
    }
}
