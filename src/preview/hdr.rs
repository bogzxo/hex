//! The HDR side of the picture viewer: linear floating point pictures with an exposure and a tone
//! map, and a probe for the pixel under the pointer.
//!
//! Translates `Hex.Shell/Pictures/HexHdrInspector*.cs` (`HdrImageBuffer`, `HdrPixelProbe`,
//! `ExposureGain`, `ProbePixel`, `FormatProbeTelemetry`). Radiance `.hdr` and OpenEXR files are
//! decoded by the engine's own pure Rust readers (`FloatImage`); PFM is read here. Nothing is
//! drawn here: [`HdrBuffer::render`] gives the 8-bit pixels the viewer shows.
//!
//! Not ported: false colour, the out-of-gamut zebras and the split comparison with SDR.

use std::path::Path;

use horizon_graphics::{FloatImage, Image};

/// The least and most exposure, in stops (`HexHdrInspector.MIN_EV` / `MAX_EV`).
pub const MIN_EV: f32 = -6.0;
pub const MAX_EV: f32 = 6.0;
/// One press of the fine step key, in stops (`EV_STEP`).
pub const EV_STEP: f32 = 0.25;
/// One press of the coarse step key, a whole stop.
pub const EV_STOP: f32 = 1.0;
/// The brightness of white in nits (`DEFAULT_SDR_WHITE_NITS`).
pub const SDR_WHITE_NITS: f32 = 203.0;
/// The biggest PFM read, in pixels.
const MAX_PFM_PIXELS: u64 = 64_000_000;

/// How bright values are brought into what a screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tonemap {
    /// Values above one are cut off.
    Linear,
    /// `x / (1 + x)`, the engine's own tone map.
    #[default]
    Reinhard,
    /// The filmic fit by Krzysztof Narkowicz.
    Aces,
}

impl Tonemap {
    /// The next one in the order Linear, Reinhard, ACES.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Linear => Self::Reinhard,
            Self::Reinhard => Self::Aces,
            Self::Aces => Self::Linear,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Reinhard => "Reinhard",
            Self::Aces => "ACES",
        }
    }

    /// One exposed linear channel to display light in `0..=1` (before the sRGB curve).
    #[must_use]
    pub fn map(self, value: f32) -> f32 {
        if !value.is_finite() || value <= 0.0 {
            return 0.0;
        }
        match self {
            Self::Linear => value.min(1.0),
            Self::Reinhard => value / (1.0 + value),
            Self::Aces => {
                let (a, b, c, d, e) = (2.51, 0.03, 2.43, 0.59, 0.14);
                ((value * (a * value + b)) / (value * (c * value + d) + e)).clamp(0.0, 1.0)
            }
        }
    }
}

/// How a picture is shown: the exposure and tone map, and the overlays of `HexHdrInspector`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub ev: f32,
    pub tonemap: Tonemap,
    /// Colours standing for how bright each part is (`FalseColorRgb`).
    pub false_color: bool,
    /// Diagonal stripes over what a normal screen cannot show.
    pub zebras: bool,
    /// The left part as an ordinary (clipped) screen shows it, the right part as the tone map does.
    pub split: bool,
    /// Horizontal fraction (`0.05..=0.95`) where the vertical `SDR | HDR` split wipe sits.
    pub split_ratio: f32,
    /// Animation phase for 45° out-of-gamut zebras (`phase = (phase + dt * 16.0) % 64.0`).
    pub zebra_phase: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            ev: 0.0,
            tonemap: Tonemap::default(),
            false_color: false,
            zebras: false,
            split: false,
            split_ratio: 0.5,
            zebra_phase: 0.0,
        }
    }
}

/// False colour for an exposed luminance (`FalseColorRgb`), components `0..=1` in display space.
#[must_use]
pub fn false_color(lum: f32) -> [f32; 3] {
    let lerp = |a: [f32; 3], b: [f32; 3], t: f32| {
        let t = t.clamp(0.0, 1.0);
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
    };
    if !lum.is_finite() || lum >= 4.0 {
        [1.0, 1.0, 1.0]
    } else if lum < 0.05 {
        lerp([0.16, 0.09, 0.48], [0.28, 0.19, 0.72], lum / 0.05)
    } else if lum < 0.18 {
        lerp([0.10, 0.46, 0.90], [0.12, 0.80, 0.92], (lum - 0.05) / 0.13)
    } else if lum < 0.75 {
        let grey = 0.28 + (lum - 0.18) / 0.57 * 0.48;
        [grey; 3]
    } else if lum < 1.0 {
        lerp([0.10, 0.72, 0.40], [0.20, 0.88, 0.52], (lum - 0.75) / 0.25)
    } else if lum < 2.0 {
        lerp([0.96, 0.76, 0.14], [0.99, 0.52, 0.10], lum - 1.0)
    } else {
        lerp([0.96, 0.26, 0.54], [1.0, 0.44, 0.72], (lum - 2.0) / 2.0)
    }
}

/// The multiplier of an exposure in stops (`ExposureGain`).
#[must_use]
pub fn exposure_gain(ev: f32) -> f32 {
    let ev = if ev.is_finite() { ev } else { 0.0 };
    2.0_f32.powf(ev.clamp(MIN_EV, MAX_EV))
}

/// `Rec. 709` luminance of a linear colour (`Luminance`).
#[must_use]
pub fn luminance(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Linear light to the sRGB curve, both in `0..=1` (`LinearToSrgb`).
#[must_use]
pub fn linear_to_srgb(linear: f32) -> f32 {
    let v = linear.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Where a value lies against sRGB: the colour is outside what a normal screen shows.
#[must_use]
pub fn out_of_srgb(r: f32, g: f32, b: f32) -> bool {
    r < -1e-4 || g < -1e-4 || b < -1e-4 || r.max(g).max(b) > 1.0 + 1e-4
}

/// A decoded picture: linear light, four floats a pixel, the top row first.
#[derive(Debug, Clone, PartialEq)]
pub struct HdrBuffer {
    width: u32,
    height: u32,
    rgba: Vec<f32>,
    format: &'static str,
    detail: &'static str,
    peak: f32,
}

/// What is under the pointer (`HdrPixelProbe`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HdrProbe {
    pub x: u32,
    pub y: u32,
    /// The pixel as stored.
    pub linear: [f32; 3],
    /// The pixel after the exposure.
    pub exposed: [f32; 3],
    pub luminance: f32,
    /// `log2` of the exposed luminance, `None` for black.
    pub stops: Option<f32>,
    pub nits: f32,
    /// What the viewer shows, 8 bits a channel.
    pub shown: [u8; 3],
    pub out_of_gamut: bool,
}

impl HdrProbe {
    /// `(12, 40) | Linear (1.20, 0.80, 0.30) | +0.25 EV | 244 nits | 24 24 24 #F8C04D` style line
    /// (`FormatProbeTelemetry`).
    #[must_use]
    pub fn line(&self) -> String {
        let stops = match self.stops {
            Some(s) => format!("{}{s:.2} EV", if s >= 0.0 { "+" } else { "" }),
            None => "-∞ EV".to_owned(),
        };
        let [r, g, b] = self.exposed;
        let [sr, sg, sb] = self.shown;
        let mut line = format!(
            "({}, {}) | Linear ({r:.2}, {g:.2}, {b:.2}) | {stops} | {:.0} nits | #{sr:02X}{sg:02X}{sb:02X}",
            self.x, self.y, self.nits
        );
        if self.out_of_gamut {
            line.push_str(" | outside sRGB");
        }
        line
    }
}

impl HdrBuffer {
    /// Reads `.hdr`, `.exr` and `.pfm` files. `None` when `path` is none of them, `Some(Err)`
    /// when it is one that cannot be read.
    #[must_use]
    pub fn open(path: &Path) -> Option<Result<Self, String>> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "hdr" | "exr" => Image::load_float(path)
                .map(|f| Self::from_float(&f, &ext))
                .map_err(|e| e.to_string()),
            "pfm" => std::fs::read(path)
                .map_err(|e| e.to_string())
                .and_then(|bytes| Self::from_pfm(&bytes)),
            _ => return None,
        })
    }

    fn from_float(image: &FloatImage, ext: &str) -> Self {
        let (format, detail) = if ext == "exr" {
            ("EXR", "OpenEXR, 32-bit float")
        } else {
            ("HDR", "Radiance RGBE, 8-bit shared exponent")
        };
        Self::build(
            image.width(),
            image.height(),
            image.rgba().to_vec(),
            format,
            detail,
        )
    }

    fn build(
        width: u32,
        height: u32,
        rgba: Vec<f32>,
        format: &'static str,
        detail: &'static str,
    ) -> Self {
        let peak = rgba
            .chunks_exact(4)
            .map(|p| luminance(p[0], p[1], p[2]))
            .filter(|v| v.is_finite())
            .fold(0.0_f32, f32::max);
        Self {
            width,
            height,
            rgba,
            format,
            detail,
            peak,
        }
    }

    /// Parses a Portable Float Map: `PF` (colour) or `Pf` (grey), a size, a scale whose sign is
    /// the byte order, then rows from the bottom up.
    pub fn from_pfm(bytes: &[u8]) -> Result<Self, String> {
        let mut at = 0;
        let word = |at: &mut usize| -> Option<String> {
            while *at < bytes.len() && bytes[*at].is_ascii_whitespace() {
                *at += 1;
            }
            let start = *at;
            while *at < bytes.len() && !bytes[*at].is_ascii_whitespace() {
                *at += 1;
            }
            (start < *at).then(|| String::from_utf8_lossy(&bytes[start..*at]).into_owned())
        };
        let magic = word(&mut at).ok_or("empty file")?;
        let channels = match magic.as_str() {
            "PF" => 3,
            "Pf" => 1,
            _ => return Err("not a PFM file".to_owned()),
        };
        let number = |s: Option<String>| s.and_then(|s| s.parse::<f64>().ok());
        let width = number(word(&mut at)).ok_or("bad width")?;
        let height = number(word(&mut at)).ok_or("bad height")?;
        let scale = number(word(&mut at)).ok_or("bad scale")?;
        if !(1.0..=16384.0).contains(&width) || !(1.0..=16384.0).contains(&height) {
            return Err("size out of range".to_owned());
        }
        let (w, h) = (width as usize, height as usize);
        if (w as u64) * (h as u64) > MAX_PFM_PIXELS {
            return Err("picture too large".to_owned());
        }
        // One whitespace byte follows the scale and then the pixels begin
        let data = bytes.get(at + 1..).ok_or("no pixel data")?;
        if data.len() < w * h * channels * 4 {
            return Err("pixel data is cut short".to_owned());
        }
        let little = scale < 0.0;
        let read = |i: usize| -> f32 {
            let b = [data[i * 4], data[i * 4 + 1], data[i * 4 + 2], data[i * 4 + 3]];
            if little {
                f32::from_le_bytes(b)
            } else {
                f32::from_be_bytes(b)
            }
        };
        let mut rgba = vec![1.0_f32; w * h * 4];
        for row in 0..h {
            // Rows are stored bottom first
            let y = h - 1 - row;
            for x in 0..w {
                let src = (row * w + x) * channels;
                let to = (y * w + x) * 4;
                if channels == 3 {
                    rgba[to] = read(src);
                    rgba[to + 1] = read(src + 1);
                    rgba[to + 2] = read(src + 2);
                } else {
                    let v = read(src);
                    rgba[to..to + 3].fill(v);
                }
            }
        }
        Ok(Self::build(
            w as u32,
            h as u32,
            rgba,
            "PFM",
            "Portable float map, 32-bit float",
        ))
    }

    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// `HDR`, `EXR` or `PFM`.
    #[must_use]
    pub const fn format(&self) -> &'static str {
        self.format
    }

    /// The brightest luminance in the picture, linear (`PeakLuminance`).
    #[must_use]
    pub const fn peak(&self) -> f32 {
        self.peak
    }

    /// The status text: format, how it is stored, and the peak in stops and nits.
    #[must_use]
    pub fn status(&self) -> String {
        let stops = if self.peak > 1e-6 {
            format!("{:+.1} EV", self.peak.log2())
        } else {
            "-∞ EV".to_owned()
        };
        format!(
            "{} · {} · RGBA32F · peak {stops} ({:.0} nits)",
            self.format,
            self.detail,
            self.peak * SDR_WHITE_NITS
        )
    }

    /// The pixels as shown at an exposure and tone map: 8 bit RGBA, the top row first.
    #[must_use]
    pub fn render(&self, ev: f32, tonemap: Tonemap) -> Vec<u8> {
        self.render_look(&Look { ev, tonemap, ..Look::default() })
    }

    /// The pixels as shown with the overlays of a [`Look`].
    #[must_use]
    pub fn render_look(&self, look: &Look) -> Vec<u8> {
        let gain = exposure_gain(look.ev);
        let width = self.width as usize;
        let split_at = if look.split {
            ((width as f32) * look.split_ratio.clamp(0.05, 0.95)).round() as usize
        } else {
            0
        };
        let phase = look.zebra_phase.rem_euclid(64.0);
        let mut out = Vec::with_capacity(self.rgba.len());
        for (i, p) in self.rgba.chunks_exact(4).enumerate() {
            let (x, y) = (i % width.max(1), i / width.max(1));
            let exposed = [p[0] * gain, p[1] * gain, p[2] * gain];
            let tonemap = if x < split_at { Tonemap::Linear } else { look.tonemap };
            let mut shown = exposed.map(|v| linear_to_srgb(tonemap.map(v)));
            if look.false_color {
                shown = false_color(luminance(exposed[0], exposed[1], exposed[2]).max(0.0));
            }
            if look.zebras
                && out_of_srgb(exposed[0], exposed[1], exposed[2])
                && (((x + y) as f32 + phase) / 4.0).floor() as i32 % 2 == 0
            {
                shown = [1.0, 0.0, 1.0];
            }
            out.extend(shown.map(to_byte));
            out.push(to_byte(if p[3].is_finite() { p[3] } else { 1.0 }));
        }
        out
    }

    /// The picture as an image to show, with the overlays of a [`Look`].
    pub fn image_look(
        &self,
        look: &Look,
        filter: horizon_graphics::Filter,
    ) -> Result<Image, horizon_graphics::ImageError> {
        Image::from_rgba(self.width, self.height, self.render_look(look), filter)
    }

    /// The picture as an image to show.
    pub fn image(
        &self,
        ev: f32,
        tonemap: Tonemap,
        filter: horizon_graphics::Filter,
    ) -> Result<Image, horizon_graphics::ImageError> {
        Image::from_rgba(self.width, self.height, self.render(ev, tonemap), filter)
    }

    /// The pixel at `(x, y)` (clamped into the picture), `None` for an empty picture.
    #[must_use]
    pub fn probe(&self, x: u32, y: u32, ev: f32, tonemap: Tonemap) -> Option<HdrProbe> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let (x, y) = (x.min(self.width - 1), y.min(self.height - 1));
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        let linear = [clean(self.rgba[i]), clean(self.rgba[i + 1]), clean(self.rgba[i + 2])];
        let gain = exposure_gain(ev);
        let exposed = linear.map(|v| v * gain);
        let lum = luminance(exposed[0], exposed[1], exposed[2]).max(0.0);
        let shown = exposed.map(|v| to_byte(linear_to_srgb(tonemap.map(v))));
        Some(HdrProbe {
            x,
            y,
            linear,
            exposed,
            luminance: lum,
            stops: (lum > 1e-6).then(|| lum.log2()),
            nits: lum * SDR_WHITE_NITS,
            shown,
            out_of_gamut: out_of_srgb(exposed[0], exposed[1], exposed[2]),
        })
    }
}

fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pfm(little: bool, rows: &[[f32; 3]], w: u32, h: u32) -> Vec<u8> {
        let mut out = format!("PF\n{w} {h}\n{}\n", if little { "-1.0" } else { "1.0" }).into_bytes();
        for px in rows {
            for v in px {
                out.extend_from_slice(&if little { v.to_le_bytes() } else { v.to_be_bytes() });
            }
        }
        out
    }

    #[test]
    fn exposure_is_a_power_of_two() {
        assert!((exposure_gain(0.0) - 1.0).abs() < 1e-6);
        assert!((exposure_gain(2.0) - 4.0).abs() < 1e-6);
        assert!((exposure_gain(99.0) - 64.0).abs() < 1e-4);
        assert!((exposure_gain(f32::NAN) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn tonemaps_keep_black_and_stay_in_range() {
        for t in [Tonemap::Linear, Tonemap::Reinhard, Tonemap::Aces] {
            assert_eq!(t.map(0.0), 0.0);
            assert_eq!(t.map(f32::NAN), 0.0);
            assert!(t.map(1000.0) <= 1.0);
        }
        assert_eq!(Tonemap::Linear.map(3.0), 1.0);
        assert!((Tonemap::Reinhard.map(1.0) - 0.5).abs() < 1e-6);
        assert_eq!(Tonemap::Linear.next().next().next(), Tonemap::Linear);
    }

    #[test]
    fn pfm_rows_come_bottom_first() {
        // Bottom row first: red then blue, so blue ends on top
        let bytes = pfm(true, &[[1.0, 0.0, 0.0], [0.0, 0.0, 4.0]], 1, 2);
        let buf = HdrBuffer::from_pfm(&bytes).expect("reads");
        assert_eq!((buf.width(), buf.height()), (1, 2));
        assert_eq!(buf.rgba[2], 4.0);
        assert_eq!(buf.rgba[4], 1.0);
        assert!((buf.peak() - 0.0722 * 4.0).abs() < 1e-5);
    }

    #[test]
    fn pfm_big_endian_and_errors() {
        let bytes = pfm(false, &[[0.5, 0.5, 0.5]], 1, 1);
        assert_eq!(HdrBuffer::from_pfm(&bytes).expect("reads").rgba[0], 0.5);
        assert!(HdrBuffer::from_pfm(b"P6\n1 1\n255\n").is_err());
        assert!(HdrBuffer::from_pfm(b"PF\n1 1\n-1.0\n\0\0").is_err());
    }

    #[test]
    fn probe_reports_exposed_values() {
        let bytes = pfm(true, &[[1.0, 1.0, 1.0]], 1, 1);
        let buf = HdrBuffer::from_pfm(&bytes).expect("reads");
        let p = buf.probe(5, 5, 1.0, Tonemap::Linear).expect("probe");
        assert_eq!((p.x, p.y), (0, 0));
        assert!((p.exposed[0] - 2.0).abs() < 1e-6);
        assert_eq!(p.shown, [255, 255, 255]);
        assert!(p.out_of_gamut);
        assert!((p.stops.expect("stops") - 1.0).abs() < 1e-5);
        assert!(p.line().contains("+1.00 EV"));
    }

    #[test]
    fn overlays_change_the_picture() {
        let bytes = pfm(true, &[[3.0, 3.0, 3.0], [0.1, 0.1, 0.1]], 2, 1);
        let buf = HdrBuffer::from_pfm(&bytes).expect("reads");
        let plain = buf.render_look(&Look::default());
        let colored = buf.render_look(&Look { false_color: true, ..Look::default() });
        assert_ne!(plain, colored);
        let split = buf.render_look(&Look { split: true, tonemap: Tonemap::Aces, ..Look::default() });
        // The left pixel is clipped to white, the right one is not
        assert_eq!(&split[..3], &[255, 255, 255]);
        assert_eq!(false_color(9.0), [1.0, 1.0, 1.0]);
    }

    #[test]
    fn render_applies_exposure() {
        let bytes = pfm(true, &[[0.1, 0.1, 0.1]], 1, 1);
        let buf = HdrBuffer::from_pfm(&bytes).expect("reads");
        let dim = buf.render(0.0, Tonemap::Linear)[0];
        let bright = buf.render(2.0, Tonemap::Linear)[0];
        assert!(bright > dim);
    }
}
