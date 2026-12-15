// SPDX-License-Identifier: Apache-2.0

//! The library on a temporary folder of generated pictures: what is listed and what
//! is not (hidden, links, other files, fakes, FIFOs, too deep), the order, the folders,
//! the sizes after the EXIF orientation, and the camera's details from a generated
//! JPEG.

mod common;

use common::{Scratch, jpeg, png, touch};
use sash_gallery::{
    dates::Civil,
    library::{self, Kind, MAX_DEPTH, Shelf},
    meta::Format,
};

#[test]
fn listing_a_folder_of_pictures() {
    let s = Scratch::new("listing");
    let pictures = s.0.join("Pictures");
    let videos = s.0.join("Videos");
    jpeg(
        &pictures.join("Camera/IMG_0412.jpg"),
        "2026:11:07 01:12:33",
        6,
    );
    png(
        &pictures.join("Screenshots/shot.png"),
        40,
        30,
        [10, 20, 30],
        [200, 100, 50],
    );
    png(
        &pictures.join("top.png"),
        30,
        40,
        [0, 0, 0],
        [255, 255, 255],
    );
    touch(&pictures.join("Screenshots/shot.png"), 1_700_000_000);
    touch(&pictures.join("top.png"), 1_600_000_000);
    // Not listed: hidden, a link, a text file, a fake JPEG, a FIFO, too deep.
    png(
        &pictures.join(".hidden/secret.png"),
        8,
        8,
        [0, 0, 0],
        [1, 1, 1],
    );
    png(&pictures.join(".dot.png"), 8, 8, [0, 0, 0], [1, 1, 1]);
    std::os::unix::fs::symlink(pictures.join("top.png"), pictures.join("link.png")).unwrap();
    std::os::unix::fs::symlink(&pictures, pictures.join("loop")).unwrap();
    std::fs::write(pictures.join("notes.txt"), "hello").unwrap();
    std::fs::write(pictures.join("fake.jpg"), "not a picture").unwrap();
    nix::unistd::mkfifo(&pictures.join("pipe.jpg"), nix::sys::stat::Mode::S_IRWXU).unwrap();
    let mut deep = pictures.join("deep");
    for i in 0..=MAX_DEPTH {
        deep = deep.join(format!("d{i}"));
    }
    png(&deep.join("lost.png"), 8, 8, [0, 0, 0], [1, 1, 1]);
    std::fs::create_dir_all(&videos).unwrap();
    std::fs::write(videos.join("VID_0388.mp4"), b"\0\0\0\x18ftypmp42").unwrap();
    touch(&videos.join("VID_0388.mp4"), 1_650_000_000);

    let roots = library::watched(&s.0);
    let items = library::scan(&roots, &|| false);
    let names: Vec<String> = items.iter().map(|i| i.name()).collect();
    assert_eq!(
        names,
        ["IMG_0412.jpg", "shot.png", "VID_0388.mp4", "top.png"],
        "newest first; nothing hidden, linked, fake, piped or too deep"
    );
    let jpeg = &items[0];
    assert_eq!(jpeg.kind, Kind::Picture(Format::Jpeg));
    assert_eq!(
        jpeg.taken,
        Civil::new(2026, 11, 7, 1, 12, 33).unwrap(),
        "the camera's time"
    );
    assert_eq!(jpeg.size, (64, 96), "turned a quarter by its orientation");
    assert_eq!(jpeg.sub.as_deref(), Some(std::ffi::OsStr::new("Camera")));
    assert_eq!(jpeg.root, 0);
    assert_eq!(jpeg.camera.focal_length.as_deref(), Some("14 mm"));
    assert_eq!(jpeg.camera.aperture.as_deref(), Some("f/2.8"));
    assert_eq!(jpeg.camera.shutter.as_deref(), Some("20 s"));
    assert_eq!(jpeg.camera.iso.as_deref(), Some("3200"));
    assert_eq!(items[1].size, (40, 30));
    assert_eq!(items[1].kind, Kind::Picture(Format::Png));
    assert!(items[1].camera.taken.is_none(), "no EXIF: the file's time");
    assert_eq!(items[2].kind, Kind::Video);
    assert_eq!(items[2].root, 1);
    assert_eq!(items[3].sub, None);

    // Shelves and search.
    let refs = |shelf: &Shelf| -> Vec<String> {
        items
            .iter()
            .filter(|i| shelf.holds(i, i.name() == "top.png"))
            .map(|i| i.name())
            .collect()
    };
    assert_eq!(refs(&Shelf::Favourites), ["top.png"]);
    assert_eq!(refs(&Shelf::Root(1)), ["VID_0388.mp4"]);
    assert_eq!(refs(&Shelf::Sub(0, "Camera".into())), ["IMG_0412.jpg"]);
    let found = |q: &str| -> Vec<String> {
        items
            .iter()
            .filter(|i| library::matches(i, q))
            .map(|i| i.name())
            .collect()
    };
    assert_eq!(found("camera"), ["IMG_0412.jpg"], "by folder");
    assert_eq!(found("SHOT"), ["shot.png"], "by name, any case");
    assert_eq!(found("november 2026"), ["IMG_0412.jpg"], "by date");
    assert!(found("nothing-like-it").is_empty());

    // A stop asked for ends the walk.
    assert!(library::scan(&roots, &|| true).is_empty());
    // One folder alone (a picture opened from Files).
    let folder = library::scan_folder(&pictures.join("Screenshots"));
    assert_eq!(folder.len(), 1);
}

/// A picture that lies about its size, or is too large, is listed (its header) but
/// never decoded past the caps.
#[test]
fn caps_hold_for_huge_headers() {
    let s = Scratch::new("caps");
    let path = s.0.join("Pictures/huge.png");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&100_000u32.to_be_bytes());
    bytes.extend_from_slice(&100_000u32.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    std::fs::write(&path, &bytes).unwrap();
    let items = library::scan(&library::watched(&s.0), &|| false);
    assert_eq!(items.len(), 1);
    assert_eq!(
        sash_gallery::picture::load(&path, 1),
        Err(sash_gallery::picture::Error::TooLarge)
    );
}
