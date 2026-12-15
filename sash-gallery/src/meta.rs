// SPDX-License-Identifier: Apache-2.0

//! What a picture's file says about it without decoding it: its size (from the PNG or
//! JPEG header) and the camera's details (EXIF through kamadak-exif: when it was
//! taken, the orientation, focal length, aperture, shutter and ISO). Both read at most
//! a capped prefix of the file. Everything here is the user's data: never logged.

use std::{io::Read, path::Path};

use exif::{In, Tag, Value};

use crate::dates::{self, Civil};

/// A header is looked for in at most this many bytes (a JPEG's EXIF segment, which
/// comes before the size, is at most 64 KiB; a camera may write two).
pub const MAX_HEADER: u64 = 256 * 1024;

/// The picture formats Gallery decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
}

impl Format {
    /// Told apart by the first bytes, never by the name.
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Format::Jpeg)
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Format::Png)
        } else {
            None
        }
    }

    /// "JPEG image", "PNG image" (the info pane).
    pub fn describe(self) -> &'static str {
        match self {
            Format::Jpeg => "JPEG image",
            Format::Png => "PNG image",
        }
    }
}

/// The camera's details; anything missing is None.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Camera {
    pub taken: Option<Civil>,
    /// EXIF orientation, 1 (as stored) to 8.
    pub orientation: u16,
    pub focal_length: Option<String>,
    pub aperture: Option<String>,
    pub shutter: Option<String>,
    pub iso: Option<String>,
}

/// The size in pixels a PNG's or JPEG's header gives, as stored (before the EXIF
/// orientation).
pub fn header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    match Format::sniff(bytes)? {
        Format::Png => {
            // The IHDR chunk is first: length, "IHDR", width, height.
            if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
                return None;
            }
            let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
            let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
            (w > 0 && h > 0).then_some((w, h))
        }
        Format::Jpeg => jpeg_size(bytes),
    }
}

/// Walks a JPEG's segments to the first start-of-frame marker.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2usize;
    loop {
        // Fill bytes before a marker are allowed.
        while bytes.get(at) == Some(&0xFF) && bytes.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        // Markers with no length.
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            at += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([
            *bytes.get(at + 2)?,
            *bytes.get(at + 3)?,
        ]));
        if len < 2 {
            return None;
        }
        let is_frame = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_frame {
            let h = u16::from_be_bytes([*bytes.get(at + 5)?, *bytes.get(at + 6)?]);
            let w = u16::from_be_bytes([*bytes.get(at + 7)?, *bytes.get(at + 8)?]);
            return (w > 0 && h > 0).then_some((u32::from(w), u32::from(h)));
        }
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        at = at.checked_add(2 + len)?;
    }
}

/// The first `MAX_HEADER` bytes of `path` (a regular file only).
pub fn head(path: &Path) -> Option<Vec<u8>> {
    let file = crate::picture::open_regular(path)?;
    let mut out = Vec::new();
    file.take(MAX_HEADER).read_to_end(&mut out).ok()?;
    Some(out)
}

/// The camera's details in `path`'s EXIF (JPEG and PNG); default when there are none
/// or they cannot be read. Only the file's first `MAX_HEADER` bytes are read.
pub fn camera(path: &Path) -> Camera {
    head(path).map(|h| camera_in(&h)).unwrap_or_default()
}

/// The camera's details in the first bytes of a file (`head`): kamadak-exif walks the
/// container's segments within them, so an EXIF block claiming more than is there
/// ends the reading (a length in the file never makes it read past the bytes given).
pub fn camera_in(head: &[u8]) -> Camera {
    let mut reader = std::io::Cursor::new(head);
    exif::Reader::new()
        .read_from_container(&mut reader)
        .map(|e| from_exif(&e))
        .unwrap_or_default()
}

/// The camera's details from a raw EXIF block (a TIFF structure: tests, and what
/// `camera` read).
pub fn camera_from_tiff(tiff: Vec<u8>) -> Camera {
    exif::Reader::new()
        .read_raw(tiff)
        .map(|e| from_exif(&e))
        .unwrap_or_default()
}

fn from_exif(e: &exif::Exif) -> Camera {
    let field = |tag| e.get_field(tag, In::PRIMARY).map(|f| &f.value);
    let rational = |tag| match field(tag) {
        Some(Value::Rational(v)) => v
            .first()
            .filter(|r| r.denom != 0)
            .map(|r| f64::from(r.num) / f64::from(r.denom)),
        _ => None,
    };
    let taken = [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime]
        .into_iter()
        .find_map(|tag| match field(tag) {
            Some(Value::Ascii(v)) => v.first().and_then(|t| dates::from_exif(t)),
            _ => None,
        });
    let orientation = field(Tag::Orientation)
        .and_then(|v| v.get_uint(0))
        .and_then(|o| u16::try_from(o).ok())
        .filter(|o| (1..=8).contains(o))
        .unwrap_or(1);
    let focal_length = rational(Tag::FocalLength)
        .filter(|f| *f > 0.0 && *f < 10_000.0)
        .map(|f| format!("{} mm", trim(f)));
    let aperture = rational(Tag::FNumber)
        .filter(|f| *f > 0.0 && *f < 1000.0)
        .map(|f| format!("f/{}", trim((f * 10.0).round() / 10.0)));
    let shutter = rational(Tag::ExposureTime)
        .filter(|t| *t > 0.0 && *t < 100_000.0)
        .map(shutter_text);
    let iso = field(Tag::PhotographicSensitivity)
        .and_then(|v| v.get_uint(0))
        .filter(|i| *i > 0)
        .map(|i| i.to_string());
    Camera {
        taken,
        orientation,
        focal_length,
        aperture,
        shutter,
        iso,
    }
}

/// "14", "2.8": at most one decimal, none when whole.
fn trim(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-9 {
        format!("{}", r.round() as i64)
    } else {
        format!("{r:.1}")
    }
}

/// "1/250 s" under a second, "20 s" or "2.5 s" from one.
fn shutter_text(t: f64) -> String {
    if t < 1.0 {
        format!("1/{} s", (1.0 / t).round() as i64)
    } else {
        format!("{} s", trim(t))
    }
}

/// The size shown, after the orientation (5 to 8 turn the picture a quarter).
pub fn oriented(size: (u32, u32), orientation: u16) -> (u32, u32) {
    if (5..=8).contains(&orientation) {
        (size.1, size.0)
    } else {
        size
    }
}

/// The file's size in the info pane's words ("8.4 MB", "640 KB").
pub fn file_size(bytes: u64) -> String {
    const KB: f64 = 1000.0;
    let b = bytes as f64;
    if b >= KB * KB * KB {
        format!("{:.1} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{} KB", (b / KB).round() as u64)
    } else {
        format!("{bytes} bytes")
    }
}

#[cfg(test)]
mod tests;
