// SPDX-License-Identifier: Apache-2.0

//! Files never waits for a named pipe, whatever it does with the folder it is in (every
//! open goes through `sash_ui::plain`). Each step has a deadline, so that waiting is a
//! failed test. The archives' own test of it is in archive/tests.rs.

use std::{ffi::OsStr, fs, path::PathBuf};

use nix::{sys::stat::Mode, unistd::mkfifo};
use sash_ui::plain::in_time;

use crate::{io::*, listing, ops, rights};

/// A folder with a file, a pipe called like each thing Files opens, and links.
fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sash-files-plain-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("in/files")).unwrap();
    fs::create_dir_all(d.join("in/info")).unwrap();
    fs::write(d.join("in/file"), "x").unwrap();
    let pipes = "pipe pipe.png pipe.jpg pipe.svg info/pipe.trashinfo";
    for p in pipes.split(' ') {
        mkfifo(&d.join("in").join(p), Mode::S_IRWXU).unwrap();
    }
    std::os::unix::fs::symlink("pipe.png", d.join("in/link.png")).unwrap();
    std::os::unix::fs::symlink("file", d.join("in/link")).unwrap();
    d
}

/// Listing, sizing, Properties, copying, thumbnails and the Trash. Each is a thread's
/// work in Files, which would never do anything again.
#[test]
fn nothing_files_does_with_a_folder_waits_for_a_pipe_in_it() {
    let d = folder("all");
    let at = d.join("in");
    let a = at.clone();
    in_time("listing", move || {
        assert!(listing::read(&a, 99).entries.len() >= 7)
    });
    let a = at.clone();
    in_time("sizing", move || assert!(ops::measure(&a).1 >= 7));
    let (a, to) = (at.clone(), d.clone());
    let made = in_time("copying", move || {
        let (made, error) = ops::copy_into(&[a.clone(), a.join("pipe")], &to, &mut ops::Quiet);
        assert_eq!(error, None);
        made
    });
    assert_eq!(fs::read(made[0].join("file")).unwrap(), b"x");
    assert!(!made[0].join("pipe").exists(), "left out");
    for picture in ["pipe.png", "pipe.jpg", "pipe.svg", "link.png"] {
        let path = at.join(picture);
        in_time("a thumbnail", move || {
            // Past the look beforehand, as when it is swapped after it.
            assert_eq!(dimensions(&path), None);
            assert!(picture_of(&path, (8, 8)).is_none());
            let key = ThumbKey {
                path,
                width: 8,
                height: 8,
            };
            assert!(make_thumbnail(key.clone()).pixels.is_none());
            assert!(make_fitted(key).pixels.is_none());
        });
    }
    let a = at.clone();
    in_time("the Trash's info", move || {
        let info = ops::read_info(&a, OsStr::new("pipe"));
        assert_eq!(info, Err(ops::Error::BadInfo));
    });
    let a = at.clone();
    in_time("rights", move || {
        let me = std::os::unix::fs::MetadataExt::uid(&fs::metadata(&a).unwrap());
        let (_, error) = rights::change(&[a], rights::Change::Inside, me, &mut ops::Quiet);
        assert_eq!(error, None);
    });
    fs::remove_dir_all(d).unwrap();
}

/// A file that is a pipe by the time it is opened, again and again.
#[test]
fn a_file_swapped_for_a_pipe_is_not_waited_for() {
    let d = folder("swap");
    let (a, b) = (d.join("in/file"), d.join("in/pipe"));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let swapping = {
        let (a, b, stop) = (a.clone(), b, stop.clone());
        std::thread::spawn(move || {
            use nix::fcntl::{AT_FDCWD, RenameFlags, renameat2};
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                renameat2(AT_FDCWD, &a, AT_FDCWD, &b, RenameFlags::RENAME_EXCHANGE).unwrap();
            }
        })
    };
    let to = d.join("copies");
    fs::create_dir(&to).unwrap();
    in_time("copying a swapped file", move || {
        for _ in 0..3000 {
            let (made, _) = ops::copy_into(std::slice::from_ref(&a), &to, &mut ops::Quiet);
            for m in made {
                let _ = fs::remove_file(m);
            }
        }
    });
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    swapping.join().unwrap();
    fs::remove_dir_all(d).unwrap();
}
