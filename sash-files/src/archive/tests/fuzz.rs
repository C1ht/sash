// SPDX-License-Identifier: Apache-2.0

//! The reading code against archives nobody made on purpose: random entries, bytes
//! changed, cut and doubled. It never panics (a panic would be the error `Damaged`; the
//! hook counts them), never writes outside, leaves nothing half-made. How long it runs:
//! `PROPTEST_CASES` (docs/plan.md has the long run).

use proptest::prelude::*;

use super::*;

/// The rules hold for whatever came out: no link leads out of it, no set-id bit.
fn inside(dir: &Path) {
    let top = fs::canonicalize(dir).unwrap();
    let mut left = vec![dir.to_path_buf()];
    while let Some(at) = left.pop() {
        let meta = fs::symlink_metadata(&at).unwrap();
        if meta.is_symlink() {
            if let Ok(to) = fs::canonicalize(&at) {
                assert!(to.starts_with(&top), "a link leads out");
            }
            continue;
        }
        assert_eq!(meta.mode() & 0o7000, 0);
        if meta.is_dir() {
            left.extend(fs::read_dir(&at).unwrap().map(|e| e.unwrap().path()));
        } else {
            assert!(meta.is_file());
        }
    }
}

fn check(s: &Scratch, name: &str, bytes: &[u8], password: Option<&str>) {
    let done = s.extract(name, bytes, password);
    for made in &done.made {
        let meta = fs::symlink_metadata(made).unwrap();
        assert!(!meta.is_symlink());
        if meta.is_dir() {
            inside(made);
            fs::remove_dir_all(made).unwrap();
        } else {
            fs::remove_file(made).unwrap();
        }
    }
}

/// Fails the test when a crate panicked: `run` would only say `Damaged`.
fn no_panics() -> impl Fn() {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let ours = info
                .location()
                .is_some_and(|l| l.file().contains("tests.rs"));
            if std::thread::current().name() == Some(THREAD) && !ours {
                COUNT.fetch_add(1, Ordering::Relaxed);
            }
            before(info);
        }));
    });
    let then = COUNT.load(Ordering::Relaxed);
    move || assert_eq!(COUNT.load(Ordering::Relaxed), then, "a crate panicked")
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn whatever_is_in_it_stays_inside(entries in proptest::collection::vec(entry(), 0..12)) {
        let fine = no_panics();
        let s = Scratch::new("any");
        for (name, bytes) in every(&entries) {
            check(&s, name, &bytes, None);
        }
        fine();
    }

    #[test]
    fn harmed_archives_do_no_harm(
        entries in proptest::collection::vec(entry(), 1..6),
        harms in proptest::collection::vec(harm(), 1..6),
    ) {
        let fine = no_panics();
        let s = Scratch::new("harmed");
        for (name, bytes) in every(&entries) {
            check(&s, name, &harmed(bytes, &harms), None);
        }
        // Behind the xz or gzip and its sum: a harmed tar file in a whole one.
        let tar = harmed(tar_of(&entries), &harms);
        check(&s, "a.tar.xz", &xz_of(&tar), None);
        let gz = gz_of(&tar);
        check(&s, "a.tgz", &gz, None);
        // A gzip of several parts, some whole and some not, and one file of any kind.
        check(&s, "a.tar.gz", &[&gz[..], &harmed(gz.clone(), &harms)].concat(), None);
        check(&s, "a.b.gz", &harmed(gz_of(&harmed(gz, &harms)), &harms), None);
        fine();
    }

    #[test]
    fn harmed_locked_archives_do_no_harm(
        entries in proptest::collection::vec(entry(), 1..4),
        harms in proptest::collection::vec(harm(), 0..4),
    ) {
        let fine = no_panics();
        let s = Scratch::new("locked");
        let data = "secret ".repeat(20);
        check(&s, "a.zip", &harmed(old_lock(b"pw", data.as_bytes()), &harms), Some("pw"));
        // Deriving a 7z key takes a while: only now and then.
        if entries.len() == 1 {
            check(&s, "a.7z", &harmed(seven_of(&entries, Some("pw")), &harms), Some("pw"));
        }
        fine();
    }

    #[test]
    fn any_bytes_do_no_harm(
        head in prop::sample::select(vec![
            &b"PK\x03\x04"[..], b"PK\x05\x06", b"7z\xbc\xaf\x27\x1c\0\x04", b"\xfd7zXZ\0\0\x04", b"\x1f\x8b\x08",
            b"\x1f\x8b\x08\0\0\0\0\0\0\x03", b"",
        ]),
        rest in proptest::collection::vec(any::<u8>(), 0..2000),
    ) {
        let fine = no_panics();
        let s = Scratch::new("bytes");
        check(&s, "a.zip", &[head, &rest].concat(), None);
        check(&s, "a.tgz", &[head, &rest].concat(), None);
        fine();
    }
}
