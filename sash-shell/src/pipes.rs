// SPDX-License-Identifier: Apache-2.0

//! A named pipe in a user's folder never holds the shell: every such file is opened
//! through `sash_ui::plain`. Each has a deadline, so that waiting is a failed test.

use std::{fs, path::PathBuf};

use nix::{sys::stat::Mode, unistd::mkfifo};
use sash_ui::plain::in_time;

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sash-shell-pipes-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    for p in ["a", "a.png", "a.conf", "a.desktop"] {
        mkfifo(&d.join(p), Mode::S_IRWXU).unwrap();
    }
    d
}

#[test]
fn files_the_shell_keeps_or_is_given_are_never_waited_for() {
    let d = folder("kept");
    let p = d.join("a");
    let a = p.clone();
    in_time("pins", move || {
        assert_eq!(crate::pins::load(&a), Some(Vec::new()))
    });
    let a = p.clone();
    in_time("recents", move || {
        assert!(crate::recents::load(&a).is_empty());
        let kept = crate::recents::read_kept(&a, 99);
        assert_eq!(kept, crate::recents::Kept::Unread);
    });
    let a = p.clone();
    in_time("emoji, the tray, the desktop", move || {
        crate::emoji::store::Store::load(&a);
        crate::tray::places::Places::load(Some(&a));
        crate::desktop_items::positions::Positions::load(&a);
    });
    let at = d.clone();
    in_time("the login screen's", move || {
        crate::greeter::data::read_memory(&at.join("a"));
        assert!(crate::greeter::data::sessions(&at, None).is_empty());
        assert!(crate::greeter::data::picture_in(&at.join("a.png"), &at).is_none());
    });
    let at = d.clone();
    in_time("pictures, VPN files", move || {
        assert!(crate::system::wireguard::read(&at.join("a.conf")).is_err());
        let url = format!("file://{}", at.join("a.png").display());
        assert!(crate::system::media::load_art(&url).is_none());
    });
    fs::remove_dir_all(d).unwrap();
}

/// Those that look at the file first: it is swapped for a pipe again and again.
#[test]
fn a_file_swapped_for_a_pipe_is_not_waited_for() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let d = folder("swap");
    let (file, pipe) = (d.join("b.desktop"), d.join("a.desktop"));
    fs::write(&file, "x").unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let swapping = {
        let (file, stop) = (file.clone(), stop.clone());
        std::thread::spawn(move || {
            use nix::fcntl::{AT_FDCWD, RenameFlags, renameat2};
            while !stop.load(Ordering::Relaxed) {
                let both = RenameFlags::RENAME_EXCHANGE;
                renameat2(AT_FDCWD, &file, AT_FDCWD, &pipe, both).unwrap();
            }
        })
    };
    in_time("swapped", move || {
        let apps = sash_ui::apps::Apps::scan_in(Vec::new(), "C".into(), None);
        let name = file.file_name().unwrap().to_owned();
        for _ in 0..3000 {
            crate::desktop_items::shortcut::resolve(&apps, &name, &file);
            crate::desktop_items::positions::Positions::load(&file);
            let _ = crate::system::wireguard::read(&file);
            let _ = crate::recents::read_kept(&file, 99);
        }
    });
    stop.store(true, Ordering::Relaxed);
    swapping.join().unwrap();
    fs::remove_dir_all(d).unwrap();
}
