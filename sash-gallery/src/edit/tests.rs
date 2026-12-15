// SPDX-License-Identifier: Apache-2.0

//! The editor's maths: crop ratios and dragging, turns and the mirror, straighten,
//! the sliders, the histogram, and saving a copy that never overwrites anything.

use super::*;

fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Image {
    Image {
        pixels: rgba.repeat((w * h) as usize),
        width: w,
        height: h,
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

/// Each ratio gives the largest centred crop of its proportions; 3:2 and 16:9 stand
/// up on an upright picture; Free and Original are the whole picture.
#[test]
fn crop_ratios() {
    let wide = (6000, 4000);
    assert_eq!(Crop::centred(Ratio::Free, wide), Crop::WHOLE);
    assert_eq!(Crop::centred(Ratio::Original, wide), Crop::WHOLE);
    let sq = Crop::centred(Ratio::Square, wide);
    let (_, _, w, h) = sq.pixels(wide);
    assert_eq!((w, h), (4000, 4000));
    assert!(close(sq.x, 1.0 / 6.0) && close(sq.y, 0.0));
    let (_, _, w, h) = Crop::centred(Ratio::ThreeTwo, wide).pixels(wide);
    assert_eq!((w, h), (6000, 4000), "already 3:2");
    let (x, y, w, h) = Crop::centred(Ratio::SixteenNine, wide).pixels(wide);
    assert_eq!((w, h), (6000, 3375));
    assert_eq!((x, y), (0, 313));
    let tall = (3000, 4000);
    let (_, _, w, h) = Crop::centred(Ratio::ThreeTwo, tall).pixels(tall);
    assert_eq!((w, h), (2667, 4000), "2:3 on an upright picture");
    let (_, _, w, h) = Crop::centred(Ratio::SixteenNine, tall).pixels(tall);
    assert_eq!((w, h), (2250, 4000));
    for ratio in Ratio::ALL {
        for size in [wide, tall, (1, 1), (5000, 10)] {
            let c = Crop::centred(ratio, size);
            assert!(c.x >= 0.0 && c.y >= 0.0, "{ratio:?} {size:?}");
            assert!(c.x + c.w <= 1.0 + 1e-6 && c.y + c.h <= 1.0 + 1e-6);
        }
    }
}

/// Dragging a corner keeps the opposite corner, the picture's edges, the least size
/// and the ratio.
#[test]
fn dragging_a_corner() {
    let size = (6000, 4000);
    let free = Crop::WHOLE.drag(0, 0.1, 0.2, Ratio::Free, size);
    assert!(close(free.x, 0.1) && close(free.y, 0.2));
    assert!(close(free.x + free.w, 1.0) && close(free.y + free.h, 1.0));
    let out = Crop::WHOLE.drag(2, 0.5, 0.5, Ratio::Free, size);
    assert_eq!(out, Crop::WHOLE, "never outside the picture");
    let tiny = Crop::WHOLE.drag(2, -2.0, -2.0, Ratio::Free, size);
    assert!(close(tiny.w, MIN_CROP) && close(tiny.h, MIN_CROP));
    let square = Crop::centred(Ratio::Square, size);
    for (corner, dx, dy) in [
        (0, 0.05, 0.0),
        (1, -0.1, 0.2),
        (2, 0.3, 0.3),
        (3, -0.4, 0.1),
    ] {
        let c = square.drag(corner, dx, dy, Ratio::Square, size);
        let (_, _, w, h) = c.pixels(size);
        assert!(w.abs_diff(h) <= 1, "corner {corner}: {w} x {h}");
        assert!(c.x >= -1e-6 && c.y >= -1e-6 && c.x + c.w <= 1.0 + 1e-5 && c.y + c.h <= 1.0 + 1e-5);
    }
}

/// Turns and the mirror move pixels where they should; four turns are none.
#[test]
fn turns_and_the_mirror() {
    // 2 x 1: red then blue.
    let image = Image {
        pixels: vec![255, 0, 0, 255, 0, 0, 255, 255],
        width: 2,
        height: 1,
    };
    let edit = |turns, flipped| Edit {
        turns,
        flipped,
        ..Edit::default()
    };
    let t = transformed(&image, &edit(1, false)).unwrap();
    assert_eq!(t.size(), (1, 2));
    assert_eq!(
        &t.pixels[..4],
        &[255, 0, 0, 255],
        "red on top after a quarter"
    );
    let t = transformed(&image, &edit(0, true)).unwrap();
    assert_eq!(&t.pixels[..4], &[0, 0, 255, 255], "mirrored: blue first");
    let t = transformed(&image, &edit(2, false)).unwrap();
    assert_eq!(&t.pixels[..4], &[0, 0, 255, 255]);
    assert_eq!(
        Edit {
            turns: 1,
            ..Edit::default()
        }
        .turned_size((6, 4)),
        (4, 6)
    );
}

/// Straightening enlarges the picture just enough to fill the frame: no transparent
/// corners at 45 degrees.
#[test]
fn straightening_fills_the_frame() {
    assert!(close(straighten_scale((400, 300), 0.0), 1.0));
    let s = straighten_scale((400, 300), 10.0);
    let a = 10f32.to_radians();
    assert!(
        close(s, (400.0 * a.cos() + 300.0 * a.sin()) / 400.0)
            .max(close(s, (400.0 * a.sin() + 300.0 * a.cos()) / 300.0))
    );
    let image = solid(40, 30, [10, 20, 30, 255]);
    for angle in [-MAX_ANGLE, -15, 5, 233, MAX_ANGLE] {
        let t = transformed(
            &image,
            &Edit {
                angle,
                ..Edit::default()
            },
        )
        .unwrap();
        assert_eq!(t.size(), (40, 30));
        let corners = [0, 39, 30 * 40 - 40, 30 * 40 - 1];
        for c in corners {
            assert!(
                t.pixels[c * 4 + 3] > 200,
                "angle {angle}: corner {c} filled"
            );
        }
    }
}

#[test]
fn texts() {
    assert_eq!(angle_text(-15), "\u{2212}1.5\u{b0}");
    assert_eq!(angle_text(0), "0\u{b0}");
    assert_eq!(angle_text(120), "+12\u{b0}");
    assert_eq!(value_text(12), "+12");
    assert_eq!(value_text(-24), "\u{2212}24");
    assert_eq!(value_text(0), "0");
}

/// The sliders at zero change nothing; each moves the colour the way it says.
#[test]
fn the_sliders() {
    let grey = [0.5, 0.5, 0.5];
    let none = Adjust::default();
    let out = adjust_rgb(grey, &none);
    assert!(out.iter().zip(grey).all(|(a, b)| close(*a, b)));
    let up = |a: Adjust, rgb: [f32; 3]| adjust_rgb(rgb, &a);
    let exposure = up(
        Adjust {
            exposure: 100,
            ..none
        },
        [0.25; 3],
    );
    assert!(close(exposure[0], 0.5), "a stop brighter");
    let contrast = up(
        Adjust {
            contrast: 50,
            ..none
        },
        [0.25; 3],
    );
    assert!(contrast[0] < 0.25, "darks darker");
    let highlights = up(
        Adjust {
            highlights: -100,
            ..none
        },
        [0.95; 3],
    );
    assert!(highlights[0] < 0.95);
    let dark_untouched = up(
        Adjust {
            highlights: -100,
            ..none
        },
        [0.1; 3],
    );
    assert!(close(dark_untouched[0], 0.1));
    let shadows = up(
        Adjust {
            shadows: 100,
            ..none
        },
        [0.1; 3],
    );
    assert!(shadows[0] > 0.1);
    let colour = [0.6, 0.4, 0.4];
    let grey_out = up(
        Adjust {
            saturation: -100,
            ..none
        },
        colour,
    );
    assert!(close(grey_out[0], grey_out[1]) && close(grey_out[1], grey_out[2]));
    let warm = up(
        Adjust {
            warmth: 100,
            ..none
        },
        grey,
    );
    assert!(warm[0] > 0.5 && warm[2] < 0.5);
    let mut pixels = vec![128, 128, 128, 255, 0, 0, 0, 0];
    apply(
        &mut pixels,
        &Adjust {
            exposure: 50,
            ..none
        },
    );
    assert!(pixels[0] > 128);
    assert_eq!(&pixels[4..], &[0, 0, 0, 0], "transparent stays");
}

#[test]
fn a_histogram() {
    let mut image = solid(10, 10, [0, 0, 0, 255]).pixels;
    image.extend(solid(10, 5, [255, 255, 255, 255]).pixels);
    let h = histogram(&image, 64);
    assert_eq!(h.len(), 64);
    assert!(close(h[0], 1.0));
    assert!(close(h[63], 0.5));
    assert!(h[1..63].iter().all(|v| *v == 0.0));
}

/// The whole edit: cropped to the square, the size follows.
#[test]
fn rendering_an_edit() {
    let image = solid(60, 40, [200, 100, 50, 255]);
    let edit = Edit {
        ratio: Ratio::Square,
        crop: Crop::centred(Ratio::Square, (60, 40)),
        adjust: Adjust {
            exposure: -100,
            ..Adjust::default()
        },
        ..Edit::default()
    };
    let out = render(&image, &edit).unwrap();
    assert_eq!(out.size(), (40, 40));
    assert!(out.pixels[0] < 200, "darker");
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sash-gallery-edit-{tag}-{}", std::process::id()));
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

/// Copies are named next to the original and never overwrite: not the original, not
/// an earlier copy, not a file that happens to have the name.
#[test]
fn saving_a_copy_never_overwrites() {
    let s = Scratch::new("save");
    let original = s.0.join("IMG_0391.jpg");
    std::fs::write(&original, b"the original").unwrap();
    assert_eq!(
        copy_name(&original, 1).unwrap(),
        s.0.join("IMG_0391 (edited).png")
    );
    assert_eq!(
        copy_name(&original, 3).unwrap(),
        s.0.join("IMG_0391 (edited 3).png")
    );
    assert_eq!(
        copy_name(&s.0.join("IMG_0391 (edited).png"), 2).unwrap(),
        s.0.join("IMG_0391 (edited 2).png"),
        "an edited copy's copy is not marked twice"
    );
    // Someone else's file has the second name already.
    std::fs::write(s.0.join("IMG_0391 (edited 2).png"), b"keep me").unwrap();
    let image = solid(3, 2, [1, 2, 3, 255]);
    let first = save_copy(&image, &original).unwrap();
    let second = save_copy(&image, &original).unwrap();
    assert_eq!(first, s.0.join("IMG_0391 (edited).png"));
    assert_eq!(second, s.0.join("IMG_0391 (edited 3).png"));
    assert_eq!(std::fs::read(&original).unwrap(), b"the original");
    assert_eq!(
        std::fs::read(s.0.join("IMG_0391 (edited 2).png")).unwrap(),
        b"keep me"
    );
    // What was written is the picture.
    let bytes = std::fs::read(&first).unwrap();
    let decoded = crate::picture::decode(&bytes).unwrap();
    assert_eq!(decoded, image);
    // No temporary file is left.
    let left: Vec<_> = std::fs::read_dir(&s.0)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
        .collect();
    assert!(left.is_empty(), "a temporary file was left");
    // A folder that cannot be written: an error, nothing made.
    let missing = s.0.join("no/such/folder/a.jpg");
    assert!(save_copy(&image, &missing).is_err());
}
