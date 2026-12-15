// SPDX-License-Identifier: Apache-2.0

//! Headers and EXIF: sizes from PNG and JPEG headers, the camera's details from an
//! EXIF block written for the test, and nothing from garbage.

use exif::{Field, In, Rational, Tag, Value, experimental::Writer};

use super::*;

/// A TIFF block holding the given fields (kamadak-exif's writer).
pub fn tiff(fields: &[Field]) -> Vec<u8> {
    let mut writer = Writer::new();
    for f in fields {
        writer.push_field(f);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    writer.write(&mut out, false).unwrap();
    out.into_inner()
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

/// The mockup's picture: taken 7 Nov 2026 at 01:12, 14 mm, f/2.8, 20 s, ISO 3200.
#[test]
fn the_cameras_details() {
    let block = tiff(&[
        field(
            Tag::DateTimeOriginal,
            Value::Ascii(vec![b"2026:11:07 01:12:33".to_vec()]),
        ),
        field(Tag::FocalLength, rational(14, 1)),
        field(Tag::FNumber, rational(28, 10)),
        field(Tag::ExposureTime, rational(20, 1)),
        field(Tag::PhotographicSensitivity, Value::Short(vec![3200])),
        field(Tag::Orientation, Value::Short(vec![6])),
    ]);
    let camera = camera_from_tiff(block);
    assert_eq!(camera.taken, Civil::new(2026, 11, 7, 1, 12, 33));
    assert_eq!(camera.focal_length.as_deref(), Some("14 mm"));
    assert_eq!(camera.aperture.as_deref(), Some("f/2.8"));
    assert_eq!(camera.shutter.as_deref(), Some("20 s"));
    assert_eq!(camera.iso.as_deref(), Some("3200"));
    assert_eq!(camera.orientation, 6);
}

#[test]
fn shutter_and_odd_values() {
    let camera = camera_from_tiff(tiff(&[
        field(Tag::ExposureTime, rational(1, 250)),
        field(Tag::FNumber, rational(0, 0)),
        field(Tag::FocalLength, rational(235, 10)),
        field(Tag::Orientation, Value::Short(vec![42])),
    ]));
    assert_eq!(camera.shutter.as_deref(), Some("1/250 s"));
    assert_eq!(camera.aperture, None, "a zero denominator");
    assert_eq!(camera.focal_length.as_deref(), Some("23.5 mm"));
    assert_eq!(camera.orientation, 1, "out of range is as stored");
    assert_eq!(camera_from_tiff(b"garbage".to_vec()), Camera::default());
    assert_eq!(camera_from_tiff(Vec::new()), Camera::default());
}

/// The fixture (96 x 64, from GStreamer's jpegenc) and a PNG header.
#[test]
fn header_sizes() {
    let jpeg = include_bytes!("../../tests/fixtures/bars.jpg");
    assert_eq!(header_size(jpeg), Some((96, 64)));
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&640u32.to_be_bytes());
    png.extend_from_slice(&480u32.to_be_bytes());
    assert_eq!(header_size(&png), Some((640, 480)));
    for bad in [
        &b""[..],
        b"\xFF\xD8\xFF",
        b"\xFF\xD8\xFF\xE0\x00",
        &jpeg[..20],
        b"\x89PNG\r\n\x1a\n",
    ] {
        assert_eq!(header_size(bad), None);
    }
    assert_eq!(oriented((96, 64), 6), (64, 96));
    assert_eq!(oriented((96, 64), 3), (96, 64));
}

/// Truncated and random JPEG segments never panic.
#[test]
fn hostile_headers_never_panic() {
    let jpeg = include_bytes!("../../tests/fixtures/bars.jpg");
    for cut in 0..jpeg.len().min(700) {
        let _ = header_size(&jpeg[..cut]);
    }
    let mut seed = 0x1234_5678u32;
    for _ in 0..2000 {
        let mut bytes = vec![0xFF, 0xD8, 0xFF];
        for _ in 0..64 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            bytes.push((seed >> 16) as u8);
        }
        let _ = header_size(&bytes);
        let _ = camera_from_tiff(bytes);
    }
}

#[test]
fn file_sizes() {
    assert_eq!(file_size(8_400_000), "8.4 MB");
    assert_eq!(file_size(640_000), "640 KB");
    assert_eq!(file_size(12), "12 bytes");
}

/// A PNG whose eXIf chunk claims far more than the file holds, or holds more than is
/// read: no details, no panic, never more than `MAX_HEADER` read.
#[test]
fn oversized_exif_chunks() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&64u32.to_be_bytes());
    png.extend_from_slice(&64u32.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let mut lying = png.clone();
    lying.extend_from_slice(&0x7FFF_FFF0u32.to_be_bytes());
    lying.extend_from_slice(b"eXIf");
    lying.extend_from_slice(&[0u8; 64]);
    assert_eq!(camera_in(&lying), Camera::default());
    let block = tiff(&[field(Tag::FocalLength, rational(35, 1))]);
    let mut big = png.clone();
    let len = MAX_HEADER as usize + 4096;
    big.extend_from_slice(&(len as u32).to_be_bytes());
    big.extend_from_slice(b"eXIf");
    big.extend_from_slice(&block);
    big.resize(big.len() + len - block.len(), 0);
    big.extend_from_slice(&[0; 4]);
    let head = &big[..MAX_HEADER as usize];
    assert_eq!(camera_in(head), Camera::default(), "cut at the cap");
    // Within the cap the same block is read.
    let mut small = png.clone();
    small.extend_from_slice(&(block.len() as u32).to_be_bytes());
    small.extend_from_slice(b"eXIf");
    small.extend_from_slice(&block);
    small.extend_from_slice(&[0; 4]);
    assert_eq!(camera_in(&small).focal_length.as_deref(), Some("35 mm"));
}
