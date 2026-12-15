// SPDX-License-Identifier: Apache-2.0

//! What the Gallery tests share: a temporary folder, generated pictures (PNG through
//! the png crate, JPEG from the fixture with an EXIF block written by kamadak-exif) and
//! an icon loader that reads nothing of the machine's.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use exif::{Field, In, Rational, Tag, Value, experimental::Writer};

pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sash-gallery-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A PNG of `w` x `h`: a gradient between two colours with a band across it, so the
/// thumbnails tell each other apart.
pub fn png(path: &Path, w: u32, h: u32, from: [u8; 3], to: [u8; 3]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut data = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let t = (x + y) as f32 / (w + h) as f32;
            let band = (y * 5 / h.max(1)) == 2;
            for c in 0..3 {
                let v = f32::from(from[c]) * (1.0 - t) + f32::from(to[c]) * t;
                data.push(if band { (v * 0.6) as u8 } else { v as u8 });
            }
        }
    }
    let file = std::fs::File::create(path).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&data).unwrap();
}

fn field(tag: Tag, value: Value) -> Field {
    Field {
        tag,
        ifd_num: In::PRIMARY,
        value,
    }
}

fn rational(num: u32, denom: u32) -> Value {
    Value::Rational(vec![Rational { num, denom }])
}

/// The fixture JPEG (96 x 64) with an EXIF block: taken `when` ("2026:11:07
/// 01:12:33"), turned by `orientation`, 14 mm, f/2.8, 20 s, ISO 3200.
pub fn jpeg(path: &Path, when: &str, orientation: u16) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let fields = [
        field(
            Tag::DateTimeOriginal,
            Value::Ascii(vec![when.as_bytes().to_vec()]),
        ),
        field(Tag::Orientation, Value::Short(vec![orientation])),
        field(Tag::FocalLength, rational(14, 1)),
        field(Tag::FNumber, rational(28, 10)),
        field(Tag::ExposureTime, rational(20, 1)),
        field(Tag::PhotographicSensitivity, Value::Short(vec![3200])),
    ];
    let mut writer = Writer::new();
    for f in &fields {
        writer.push_field(f);
    }
    let mut tiff = std::io::Cursor::new(Vec::new());
    writer.write(&mut tiff, false).unwrap();
    let tiff = tiff.into_inner();
    let base = include_bytes!("../fixtures/bars.jpg");
    let mut out = base[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&tiff);
    out.extend_from_slice(&base[2..]);
    std::fs::write(path, out).unwrap();
}

/// Sets a file's modification time (seconds since the epoch).
pub fn touch(path: &Path, secs: u64) {
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap();
}

pub fn icons(root: &Path) -> sash_ui::icon::IconLoader {
    let theme = root.join("theme/hicolor");
    std::fs::create_dir_all(&theme).unwrap();
    std::fs::write(
        theme.join("index.theme"),
        "[Icon Theme]\nName=hicolor\nDirectories=\n",
    )
    .unwrap();
    sash_ui::icon::IconLoader::new(vec![root.join("theme")], Vec::new(), "hicolor", false)
}
