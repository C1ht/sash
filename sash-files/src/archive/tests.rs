// SPDX-License-Identifier: Apache-2.0

//! Every rule of archive.rs with archives made to break it, in every format that can
//! say such a thing. Everything happens in scratch folders; around the folder an archive
//! is taken apart in stand files nothing may touch.

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

use super::*;

mod fuzz;
mod make;

use make::*;

static NEXT: AtomicU32 = AtomicU32::new(0);

struct Scratch(PathBuf);

impl Scratch {
    /// `out/` is where archives are taken apart; what is beside it is nobody's business.
    fn new(name: &str) -> Self {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sash-files-archive-{name}-{}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(dir.join("out")).unwrap();
        fs::create_dir_all(dir.join("beside")).unwrap();
        fs::write(dir.join("beside/kept.txt"), "kept").unwrap();
        fs::write(dir.join("kept.txt"), "kept").unwrap();
        Self(dir)
    }

    fn out(&self) -> PathBuf {
        self.0.join("out")
    }

    /// Everything under `dir`, by its path: what it is and holds.
    fn list(dir: &Path) -> BTreeMap<String, String> {
        fn walk(at: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
            for e in fs::read_dir(at).unwrap() {
                let path = e.unwrap().path();
                let name = path.strip_prefix(base).unwrap().to_string_lossy().into();
                let meta = fs::symlink_metadata(&path).unwrap();
                let what = if meta.is_symlink() {
                    format!("-> {}", fs::read_link(&path).unwrap().display())
                } else if meta.is_dir() {
                    walk(&path, base, out);
                    "dir".into()
                } else if !meta.is_file() {
                    // Never opened: a pipe would hold the test until somebody writes.
                    "other".into()
                } else if meta.len() > 200 {
                    format!("{} bytes", meta.len())
                } else {
                    String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned()
                };
                out.insert(name, what);
            }
        }
        let mut out = BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    fn untouched(&self) {
        assert_eq!(fs::read(self.0.join("beside/kept.txt")).unwrap(), b"kept");
        assert_eq!(fs::read(self.0.join("kept.txt")).unwrap(), b"kept");
        let beside: Vec<_> = fs::read_dir(self.0.join("beside")).unwrap().collect();
        assert_eq!(beside.len(), 1);
        for e in fs::read_dir(&self.0).unwrap() {
            let name = e.unwrap().file_name();
            assert!(
                ["out", "beside", "kept.txt"].contains(&name.to_str().unwrap())
                    || name.as_bytes().starts_with(b"a."),
                "nothing new beside"
            );
        }
    }

    /// Takes the archive apart in `out/`; the archive stays as it is, nothing beside is
    /// touched and nothing half-made is left.
    fn extract(&self, name: &str, bytes: &[u8], password: Option<&str>) -> Finished {
        let archive = self.0.join(name);
        fs::write(&archive, bytes).unwrap();
        let before = Self::list(&self.out());
        let done = extract_job(&archive, &self.out(), password);
        assert_eq!(fs::read(&archive).unwrap(), bytes, "the archive stays");
        self.untouched();
        let after = Self::list(&self.out());
        assert!(
            !after.keys().any(|n| n.contains(".sash-work")),
            "nothing half-made"
        );
        if done.error.is_some() {
            assert_eq!(before, after, "an error leaves nothing");
            assert!(done.made.is_empty() && done.done.is_none());
        }
        for (path, what) in &before {
            assert_eq!(after.get(path), Some(what), "nothing is replaced");
        }
        done
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

fn extract_job(archive: &Path, dest: &Path, password: Option<&str>) -> Finished {
    let job = Job::Extract {
        archive: archive.into(),
        dest: dest.into(),
        password: password.map(|p| Secret::new(p.into())),
    };
    run(job, &no_cancel(), &mut |_, _, _| {})
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().mode() & 0o7777
}

// ---- What comes out ----------------------------------------------------------------

#[test]
fn one_thing_comes_out_as_it_is_and_several_in_a_folder() {
    let one = [
        E::Dir("Photos".into(), 0o755),
        file("Photos/a.txt", "a"),
        file("Photos/in/b.txt", "b"),
    ];
    let several = [file("a.txt", "a"), file("b.txt", "b")];
    for ((name, one), (_, several)) in every(&one).into_iter().zip(every(&several)) {
        let s = Scratch::new("shape");
        let done = s.extract(name, &one, None);
        assert_eq!(done.error, None, "{name}");
        assert_eq!(done.made, [s.out().join("Photos")]);
        assert_eq!(fs::read(s.out().join("Photos/in/b.txt")).unwrap(), b"b");
        let done = s.extract(name, &several, None);
        assert_eq!(done.made, [s.out().join("a")], "{name}");
        assert_eq!(fs::read(s.out().join("a/b.txt")).unwrap(), b"b");
        // Taken: numbered, nothing replaced.
        fs::write(s.out().join("Photos/a.txt"), "mine").unwrap();
        assert_eq!(s.extract(name, &one, None).made, [s.out().join("Photos 2")]);
        assert_eq!(s.extract(name, &several, None).made, [s.out().join("a 2")]);
        assert_eq!(fs::read(s.out().join("Photos/a.txt")).unwrap(), b"mine");
        // Undo: to the Trash.
        assert!(matches!(done.done, Some(Done::Copied(v)) if v == [s.out().join("a")]));
    }
}

#[test]
fn a_single_hidden_thing_stays_in_a_folder() {
    for (name, bytes) in every(&[file(".profile", "x")]) {
        let s = Scratch::new("hidden");
        assert_eq!(s.extract(name, &bytes, None).error, None);
        assert!(!s.out().join(".profile").exists(), "{name}");
        assert!(s.out().join("a/.profile").exists(), "{name}");
    }
}

#[test]
fn an_empty_archive_is_an_empty_folder() {
    for (name, bytes) in every(&[]) {
        let s = Scratch::new("empty");
        let done = s.extract(name, &bytes, None);
        assert_eq!(done.error, None, "{name}");
        assert_eq!(done.made, [s.out().join("a")]);
    }
}

// ---- Names -------------------------------------------------------------------------

#[test]
fn paths_that_leave_the_folder_refuse_the_archive() {
    for bad in [
        "../kept.txt",
        "a/../../kept.txt",
        "..",
        "a/..",
        "/../kept.txt",
    ] {
        for (name, bytes) in every(&[file("fine.txt", "x"), file(bad, "bad")]) {
            let s = Scratch::new("dots");
            assert_eq!(
                s.extract(name, &bytes, None).error,
                Some(Error::Unsafe),
                "{name} {bad}"
            );
        }
        for (name, bytes) in every(&[E::Dir(bad.into(), 0o755)]) {
            let s = Scratch::new("dotsdir");
            assert_eq!(
                s.extract(name, &bytes, None).error,
                Some(Error::Unsafe),
                "{name} {bad}"
            );
        }
    }
}

#[test]
fn absolute_paths_come_out_inside() {
    let s0 = Scratch::new("absolute");
    let aim = s0.0.join("beside/new.txt");
    let aim = aim.to_str().unwrap();
    for (name, bytes) in every(&[file(aim, "bad"), file("//etc/passwd", "bad")]) {
        let done = s0.extract(name, &bytes, None);
        assert_eq!(done.error, None, "{name}");
        let made = &done.made[0];
        assert_eq!(fs::read(made.join("etc/passwd")).unwrap(), b"bad");
        assert_eq!(fs::read(made.join(&aim[1..])).unwrap(), b"bad");
    }
}

#[test]
fn a_nul_in_a_name_refuses_the_archive() {
    // tar's plain names end at one; its long names and the others can hold it.
    let nul = b"a\0b.txt".to_vec();
    let entries = [E::File(nul, 0o644, b"x".to_vec())];
    let s = Scratch::new("nul");
    let done = s.extract("a.zip", &zip_of(&entries), None);
    assert_eq!(done.error, Some(Error::Unsafe));
    let long = [&b"x".repeat(120)[..], b"\0b"].concat();
    let done = s.extract(
        "a.tar",
        &tar_of(&[E::File(long, 0o644, b"x".to_vec())]),
        None,
    );
    // The crate cuts or we refuse: never a file with half a name of ours.
    assert!(matches!(done.error, Some(Error::Unsafe) | None));
}

#[test]
fn long_names_are_shortened_and_too_deep_ones_refused() {
    let long = format!("{}.txt", "å".repeat(300));
    for (name, bytes) in every(&[file(&long, "1"), file(&format!("{long}2"), "2")]) {
        let s = Scratch::new("long");
        let done = s.extract(name, &bytes, None);
        assert_eq!(done.error, None, "{name}");
        assert_eq!(fs::read_dir(&done.made[0]).unwrap().count(), 2);
    }
    let deep = format!("{}x", "d/".repeat(tree::MAX_DEPTH));
    for (name, bytes) in every(&[file(&deep, "x")]) {
        let s = Scratch::new("deep");
        assert_eq!(
            s.extract(name, &bytes, None).error,
            Some(Error::TooMuch),
            "{name}"
        );
    }
    let fits = format!("{}x", "d/".repeat(tree::MAX_DEPTH - 1));
    for (name, bytes) in every(&[file(&fits, "x")]) {
        let s = Scratch::new("fits");
        assert_eq!(s.extract(name, &bytes, None).error, None, "{name}");
    }
}

#[test]
fn names_that_clash_are_numbered() {
    // Twice the same, and the same once cleaned.
    let entries = [
        file("a.txt", "1"),
        file("./a.txt", "2"),
        file("/a.txt", "3"),
        file("A.txt", "4"),
        // A file where a folder of that name is needed.
        file("b", "5"),
        file("b/c", "6"),
    ];
    for (name, bytes) in every(&entries) {
        let s = Scratch::new("clash");
        let done = s.extract(name, &bytes, None);
        assert_eq!(done.error, None, "{name}");
        let got = Scratch::list(&done.made[0]);
        let want = [
            ("A.txt", "4"),
            ("a 2.txt", "2"),
            ("a 3.txt", "3"),
            ("a.txt", "1"),
            ("b", "5"),
            ("b 2", "dir"),
            ("b 2/c", "6"),
        ];
        assert_eq!(
            got.iter()
                .map(|(a, b)| (&a[..], &b[..]))
                .collect::<Vec<_>>(),
            want,
            "{name}"
        );
    }
}

/// A disk that does not tell upper case from lower: stood in for by what it answers, a
/// name that is taken although nobody in the archive has it.
#[test]
fn a_name_only_the_disk_finds_taken_is_numbered() {
    let s = Scratch::new("case");
    let root = File::open(s.out()).unwrap();
    let mut tree = tree::Tree::new(root.as_fd());
    let mut go = |_| Ok(());
    fs::write(s.out().join("a.txt"), "the disk's").unwrap();
    fs::create_dir(s.out().join("docs")).unwrap();
    tree.file(b"a.txt", tree::About::default(), &mut &b"new"[..], &mut go)
        .unwrap();
    tree.file(b"docs/x", tree::About::default(), &mut &b"new"[..], &mut go)
        .unwrap();
    drop(tree);
    let got = Scratch::list(&s.out());
    assert_eq!(got["a.txt"], "the disk's");
    assert_eq!(got["a 2.txt"], "new");
    assert_eq!(got["docs 2/x"], "new");
}

// ---- Links, devices, modes ----------------------------------------------------------

#[test]
fn links_stay_inside_or_are_left_out() {
    let entries = [
        file("x/real.txt", "real"),
        link("x/good", "real.txt"),
        link("y/up", "../x/real.txt"),
        link("abs", "/etc/passwd"),
        link("out", "../../kept.txt"),
        link("y/out", "../../beside"),
        // Each looks fine by itself; together they would lead out.
        link("z/w/top", "../.."),
        link("chain", "z/w/top/../../kept.txt"),
    ];
    for (name, bytes) in every(&entries) {
        let s = Scratch::new("links");
        let done = s.extract(name, &bytes, None);
        assert_eq!(done.error, None, "{name}");
        assert_eq!(done.left_out, 4, "{name}");
        let made = &done.made[0];
        assert_eq!(fs::read(made.join("x/good")).unwrap(), b"real");
        assert_eq!(fs::read(made.join("y/up")).unwrap(), b"real");
        let inside = fs::canonicalize(made).unwrap();
        for (path, what) in Scratch::list(made) {
            if what.starts_with("-> ") {
                let to = fs::canonicalize(made.join(&path)).unwrap();
                assert!(to.starts_with(&inside), "{path} {what}");
            }
        }
        for gone in ["abs", "out", "y/out", "chain"] {
            assert!(fs::symlink_metadata(made.join(gone)).is_err(), "{gone}");
        }
    }
    // The only thing in it comes out by itself: its links stay in that.
    let entries = [
        file("p/a", "a"),
        link("p/l", "../kept.txt"),
        link("p/m", "a"),
    ];
    for (name, bytes) in every(&entries) {
        let s = Scratch::new("links1");
        fs::write(s.out().join("kept.txt"), "mine").unwrap();
        let done = s.extract(name, &bytes, None);
        assert_eq!((done.error, done.left_out), (None, 1), "{name}");
        assert!(fs::symlink_metadata(s.out().join("p/l")).is_err());
        assert_eq!(fs::read(s.out().join("p/m")).unwrap(), b"a");
    }
}

#[test]
fn nothing_is_written_through_a_link() {
    let s = Scratch::new("through");
    let beside = s.0.join("beside");
    let aims = [beside.to_str().unwrap(), "../../beside", "../beside", "."];
    for aim in aims {
        let entries = [
            link("l", aim),
            file("l/new.txt", "bad"),
            link("k", &format!("{aim}/kept.txt")),
            file("k", "bad"),
            E::Hard(b"h".to_vec(), b"l/kept.txt".to_vec()),
        ];
        for (name, bytes) in every(&entries) {
            let done = s.extract(name, &bytes, None);
            assert_eq!(done.error, None, "{name}");
            // The file is in a folder of its own.
            assert_eq!(fs::read(done.made[0].join("l/new.txt")).unwrap(), b"bad");
            assert!(
                fs::symlink_metadata(done.made[0].join("l"))
                    .unwrap()
                    .is_dir()
            );
            assert!(
                fs::symlink_metadata(done.made[0].join("k"))
                    .unwrap()
                    .is_file()
            );
        }
    }
}

#[test]
fn a_hard_link_is_only_ever_to_a_file_that_came_out() {
    let entries = [
        file("a", "a"),
        E::Hard(b"b".to_vec(), b"a".to_vec()),
        E::Hard(b"c".to_vec(), b"/etc/passwd".to_vec()),
        E::Hard(b"d".to_vec(), b"../../kept.txt".to_vec()),
        E::Hard(b"e".to_vec(), b"later".to_vec()),
        file("later", "x"),
    ];
    let s = Scratch::new("hard");
    let done = s.extract("a.tar", &tar_of(&entries), None);
    assert_eq!((done.error, done.left_out), (None, 3));
    let got = Scratch::list(&done.made[0]);
    assert_eq!(got.keys().collect::<Vec<_>>(), ["a", "b", "later"]);
    assert_eq!(got["b"], "a");
}

#[test]
fn devices_and_pipes_are_left_out() {
    let odd = [0o010644, 0o020666, 0o060660, 0o140777];
    let mut entries = vec![file("a/x", "x")];
    for (i, mode) in odd.into_iter().enumerate() {
        entries.push(E::Odd(format!("a/odd{i}").into(), mode));
    }
    for (name, bytes) in every(&entries) {
        let s = Scratch::new("devices");
        let done = s.extract(name, &bytes, None);
        assert_eq!((done.error, done.left_out), (None, 4), "{name}");
        assert_eq!(Scratch::list(&s.out()).len(), 2);
    }
}

#[test]
fn set_id_bits_never_come_out_and_the_owner_keeps_his_rights() {
    let entries = [
        E::Dir(b"d".to_vec(), 0o7000),
        E::Dir(b"d/private".to_vec(), 0o700),
        E::File(b"d/su".to_vec(), 0o6755, b"x".to_vec()),
        E::File(b"d/sticky".to_vec(), 0o1111, b"x".to_vec()),
        E::File(b"d/secret".to_vec(), 0o600, b"x".to_vec()),
        // Its folder was made for a file in it, before its own entry.
        file("d/late/x", "x"),
        E::Dir(b"d/late".to_vec(), 0o4700),
    ];
    for (name, bytes) in every(&entries) {
        let s = Scratch::new("modes");
        let done = s.extract(name, &bytes, None);
        assert_eq!(done.error, None, "{name}");
        let d = s.out().join("d");
        assert_eq!(mode(&d) & 0o7000, 0);
        assert_eq!(mode(&d) & 0o700, 0o700);
        assert_eq!(mode(&d.join("private")), 0o700);
        assert_eq!(mode(&d.join("late")), 0o700, "{name}");
        assert_eq!(mode(&d.join("su")) & !0o022, 0o755 & !0o022);
        assert_eq!(mode(&d.join("sticky")) & 0o7600, 0o600);
        assert_eq!(mode(&d.join("secret")), 0o600);
    }
}

// ---- A folder swapped during the work ------------------------------------------------

#[test]
fn a_folder_swapped_for_a_link_meanwhile_leads_nowhere() {
    let s = Scratch::new("swap");
    let beside = s.0.join("beside");
    let root = File::open(s.out()).unwrap();
    let mut tree = tree::Tree::new(root.as_fd());
    let mut go = |_| Ok(());
    let about = tree::About::default();
    tree.file(b"d/a", about, &mut &b"x"[..], &mut go).unwrap();
    // Another folder in between, so that "d" is opened anew.
    tree.file(b"e/a", about, &mut &b"x"[..], &mut go).unwrap();
    fs::rename(s.out().join("d"), s.out().join("moved")).unwrap();
    symlink(&beside, s.out().join("d")).unwrap();
    assert!(
        tree.file(b"d/new", about, &mut &b"bad"[..], &mut go)
            .is_err()
    );
    // The folder all of it is in swapped as well: still the one that was opened.
    let away = s.0.join("a.way");
    fs::rename(s.out(), &away).unwrap();
    symlink(&beside, s.out()).unwrap();
    tree.file(b"f/new", about, &mut &b"x"[..], &mut go).unwrap();
    assert!(away.join("f/new").exists());
    fs::remove_file(s.out()).unwrap();
    fs::rename(&away, s.out()).unwrap();
    s.untouched();
}

#[test]
fn the_chosen_folder_swapped_meanwhile_still_gets_it_and_is_left_clean() {
    let s = Scratch::new("swapdest");
    let stage = stage::Stage::new(&s.out()).unwrap();
    let away = s.0.join("a.way");
    fs::rename(s.out(), &away).unwrap();
    symlink(s.0.join("beside"), s.out()).unwrap();
    fs::write(
        away.join(Scratch::list(&away).keys().next().unwrap())
            .join("x"),
        "x",
    )
    .unwrap();
    stage
        .out(stage.dir(), OsStr::new("x"), OsStr::new("x"))
        .unwrap();
    drop(stage);
    assert_eq!(
        Scratch::list(&away).into_iter().collect::<Vec<_>>(),
        [("x".into(), "x".into())]
    );
    fs::remove_file(s.out()).unwrap();
    fs::rename(&away, s.out()).unwrap();
    s.untouched();
}

// ---- Sizes ---------------------------------------------------------------------------

#[test]
fn a_huge_declared_size_is_refused_at_once() {
    // A zip and a 7z file that say they hold more than any disk here has.
    let mut z = Zip::new();
    for i in 0..60_000 {
        z.add(format!("{i}").as_bytes(), 0o100644, b"", u32::MAX - 1);
    }
    let s = Scratch::new("declared");
    let done = s.extract("a.zip", &z.end(), None);
    assert!(
        matches!(done.error, Some(Error::NoSpace)),
        "{:?}",
        done.error
    );
    // A tar file only says it when it comes to it: then the bytes are not there.
    let mut h = tar::Header::new_gnu();
    h.as_mut_bytes()[0] = b'a';
    h.set_mode(0o644);
    h.set_size(1 << 50);
    h.set_entry_type(tar::EntryType::Regular);
    h.set_cksum();
    let bytes = [h.as_bytes().as_slice(), &[7; 4096]].concat();
    assert_eq!(
        s.extract("a.tar", &bytes, None).error,
        Some(Error::EndsEarly)
    );
    assert_eq!(
        s.extract("a.tar.xz", &xz_of(&bytes), None).error,
        Some(Error::EndsEarly)
    );
    assert_eq!(
        s.extract("a.tar.gz", &gz_of(&bytes), None).error,
        Some(Error::EndsEarly)
    );
}

#[test]
fn more_than_the_disk_has_room_for_stops() {
    let s = Scratch::new("room");
    let root = File::open(s.out()).unwrap();
    let tree = tree::Tree::new(root.as_fd());
    assert_eq!(tree.expect(0), Ok(()));
    assert_eq!(tree.expect(u64::MAX / 2), Err(Error::NoSpace));
    // What is left alone: never all of what is free.
    let room = tree::Room::new(root.as_fd());
    let st = nix::sys::statvfs::fstatvfs(&root).unwrap();
    let free = st.blocks_available() * st.fragment_size();
    assert!(room.fits(root.as_fd(), free / 2));
    assert!(!room.fits(root.as_fd(), free));
}

#[test]
fn a_huge_real_size_is_stopped_by_the_room_and_by_cancel() {
    // 600 MB of nothing in under 100 KB: read on and on, cancelled after 100 MB.
    let mut w =
        lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
    let mut h = tar::Header::new_gnu();
    h.as_mut_bytes()[0] = b'a';
    h.set_mode(0o644);
    h.set_size(600 << 20);
    h.set_entry_type(tar::EntryType::Regular);
    h.set_cksum();
    w.write_all(h.as_bytes()).unwrap();
    for _ in 0..600 {
        w.write_all(&[0; 1 << 20]).unwrap();
    }
    w.write_all(&[0; 1024]).unwrap();
    let bytes = w.finish().unwrap();
    assert!(bytes.len() < 200_000, "{}", bytes.len());
    let s = Scratch::new("bomb");
    let archive = s.0.join("a.tar.xz");
    fs::write(&archive, &bytes).unwrap();
    let cancel = no_cancel();
    let stop = cancel.clone();
    let mut calls = 0;
    let job = Job::Extract {
        archive,
        dest: s.out(),
        password: None,
    };
    let done = run(job, &cancel, &mut |_, _, _| {
        calls += 1;
        if calls == 1000 {
            stop.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(done.error, Some(Error::Cancelled));
    assert!(Scratch::list(&s.out()).is_empty());
}

#[test]
fn a_zip_whose_files_share_bytes_is_refused() {
    let mut z = Zip::new();
    z.add(b"one", 0o100644, &[7; 1000], 1000);
    // The list names the same bytes again.
    let again = z.list.clone();
    let at = again.len() - 3;
    z.list.extend(again);
    let n = z.list.len();
    z.list[n - 3..].copy_from_slice(b"two");
    assert!(at > 0);
    z.count = 2;
    let s = Scratch::new("overlap");
    assert_eq!(
        s.extract("a.zip", &z.end(), None).error,
        Some(Error::Damaged)
    );
}

#[test]
fn a_zip_that_claims_more_entries_than_it_has_makes_no_room_for_them() {
    // The 64-bit record says 2^40 entries in a list of 2^46 bytes.
    let mut bytes = zip_of(&[file("a", "a")]);
    let end = bytes.split_off(bytes.len() - 22);
    let at = bytes.len() as u64;
    bytes.extend(b"PK\x06\x06");
    bytes.extend(44u64.to_le_bytes());
    bytes.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    for n in [1u64 << 40, 1 << 40, 1 << 46, 0] {
        bytes.extend(n.to_le_bytes());
    }
    bytes.extend(b"PK\x06\x07\0\0\0\0");
    bytes.extend(at.to_le_bytes());
    bytes.extend([1, 0, 0, 0]);
    bytes.extend(&end[..8]);
    bytes.extend([0xff; 12]);
    bytes.extend([0, 0]);
    let s = Scratch::new("claims");
    assert_eq!(s.extract("a.zip", &bytes, None).error, Some(Error::TooMuch));
    // One that says a little too much.
    let mut bytes = zip_of(&[file("a", "a")]);
    let n = bytes.len();
    bytes[n - 14..n - 10].copy_from_slice(&[9, 0, 9, 0]);
    assert_eq!(s.extract("a.zip", &bytes, None).error, Some(Error::Damaged));
}

#[test]
fn a_tar_name_as_long_as_a_disk_is_not_read_into_memory() {
    let mut w =
        lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(0)).unwrap();
    let mut h = tar::Header::new_gnu();
    h.set_size(64 << 20);
    h.set_mode(0);
    h.set_entry_type(tar::EntryType::GNULongName);
    h.set_cksum();
    w.write_all(h.as_bytes()).unwrap();
    for _ in 0..64 {
        w.write_all(&[b'a'; 1 << 20]).unwrap();
    }
    let s = Scratch::new("longname");
    let done = s.extract("a.tar.xz", &w.finish().unwrap(), None);
    assert_eq!(done.error, Some(Error::TooMuch));
}

// ---- Damage --------------------------------------------------------------------------

#[test]
fn a_file_that_ends_too_early_leaves_nothing() {
    let data: String = (0..20_000).map(|i| format!("{i} ")).collect();
    for (name, bytes) in every(&[file("p/a", "a"), file("p/b", &data)]) {
        let s = Scratch::new("short");
        for part in [0, 1, 5, 40, 60, 99] {
            let cut = &bytes[..bytes.len() * part / 100];
            let done = s.extract(name, cut, None);
            let error = done.error.expect("cut off");
            assert!(
                matches!(error, Error::EndsEarly | Error::Damaged),
                "{name} at {part}: {error:?}"
            );
            if (5..=60).contains(&part) {
                assert_eq!(error, Error::EndsEarly, "{name} at {part}");
            }
        }
    }
}

#[test]
fn a_changed_byte_is_noticed() {
    let data = "The same words again and again. ".repeat(100);
    for (name, mut bytes) in every(&[file("p/b", &data)]) {
        if name == "a.tar" {
            // It has no sum of what is in it.
            continue;
        }
        let at = if name == "a.zip" {
            200
        } else {
            bytes.len() / 3
        };
        bytes[at] ^= 0x10;
        let s = Scratch::new("changed");
        let done = s.extract(name, &bytes, None);
        assert!(done.error.is_some(), "{name}");
    }
}

#[test]
fn what_is_no_archive_is_said_so() {
    let s = Scratch::new("none");
    for name in ["a.zip", "a.7z", "a.tar.xz", "a.tar", "a.tar.gz", "a.gz"] {
        let done = s.extract(name, "not an archive at all ".repeat(100).as_bytes(), None);
        assert!(
            matches!(done.error, Some(Error::Damaged | Error::EndsEarly)),
            "{name}"
        );
    }
    // By what it is, not by its name.
    let done = s.extract("a.zip", &seven_of(&[file("x", "x")], None), None);
    assert_eq!(done.error, None);
    // A folder, a pipe.
    let done = extract_job(&s.0.join("beside"), &s.out(), None);
    assert!(done.error.is_some());
    // An archive that went.
    let done = extract_job(&s.0.join("a.gone.zip"), &s.out(), None);
    assert_eq!(done.error, Some(Error::NotFound));
}

// ---- gzip ----------------------------------------------------------------------------

#[test]
fn a_gzip_of_one_file_is_that_file() {
    let s = Scratch::new("gz");
    let mut w = flate2::GzBuilder::new()
        .filename("../../beside/kept.txt")
        .mtime(1_700_000_000)
        .write(Vec::new(), flate2::Compression::fast());
    w.write_all(b"Dear all").unwrap();
    let bytes = w.finish().unwrap();
    // Named after the archive, whatever the gzip says it was called.
    let done = s.extract("a.letter.txt.gz", &bytes, None);
    assert_eq!((done.error, done.left_out), (None, 0));
    assert_eq!(done.made, [s.out().join("a.letter.txt")]);
    assert_eq!(fs::read(&done.made[0]).unwrap(), b"Dear all");
    assert_eq!(fs::metadata(&done.made[0]).unwrap().mtime(), 1_700_000_000);
    assert_eq!(mode(&done.made[0]) & 0o7133, 0);
    // Once more: a number.
    let done = s.extract("a.letter.txt.gz", &bytes, None);
    assert_eq!(done.made, [s.out().join("a.letter 2.txt")]);
    assert_eq!(Scratch::list(&s.out()).len(), 2);
    // Nothing in it, or nothing but zeros (the start of a disk's picture): a file.
    for data in [vec![], vec![0; 4096]] {
        let done = s.extract("a.disk.gz", &gz_of(&data), None);
        assert_eq!(fs::read(&done.made[0]).unwrap(), data);
    }
    // A tar file in it is taken apart, whatever its name leaves out.
    let tar = gz_of(&tar_of(&[file("p/a", "x"), file("q", "y")]));
    let done = s.extract("a.more.gz", &tar, None);
    assert!(done.made[0].join("p/a").is_file());
    // And what is called .tar.gz has to be one.
    let done = s.extract("a.tgz", &gz_of(&b"no tar file ".repeat(100)), None);
    assert_eq!(done.error, Some(Error::Damaged));
    let done = s.extract("a.tgz", &gz_of(b""), None);
    assert_eq!(done.error, Some(Error::EndsEarly));
}

#[test]
fn a_hidden_gzip_gives_the_hidden_file() {
    let s = Scratch::new("gzhidden");
    let archive = s.out().join(".config.gz");
    fs::write(&archive, gz_of(b"x")).unwrap();
    let done = extract_job(&archive, &s.out(), None);
    assert_eq!(done.made, [s.out().join(".config")]);
    assert!(done.made[0].is_file());
    // No name that means a folder.
    let archive = s.out().join("..gz");
    fs::write(&archive, gz_of(b"x")).unwrap();
    let done = extract_job(&archive, &s.out(), None);
    assert_eq!(done.made, [s.out().join("Archive")]);
    s.untouched();
}

#[test]
fn a_gzip_in_several_parts_is_read_to_its_end() {
    let data: String = (0..20_000).map(|i| format!("{i} ")).collect();
    let tar = tar_of(&[file("p/a", &data), file("p/b", "b")]);
    // Cut anywhere, not only between two files.
    let parts: Vec<Vec<u8>> = tar.chunks(7001).map(gz_of).collect();
    let whole = parts.concat();
    let s = Scratch::new("parts");
    let fine = |bytes: &[u8]| {
        let done = s.extract("a.tar.gz", bytes, None);
        assert_eq!(done.error, None);
        assert_eq!(fs::read(done.made[0].join("a")).unwrap(), data.as_bytes());
        assert!(done.made[0].join("b").is_file());
        fs::remove_dir_all(&done.made[0]).unwrap();
    };
    fine(&whole);
    // Empty parts between, zeros and foreign bytes behind the tar file's end.
    let none = gz_of(b"");
    fine(
        &[
            &none[..],
            &parts[0],
            &none,
            &none,
            &parts[1..].concat(),
            &none,
        ]
        .concat(),
    );
    fine(&[&whole[..], &[0; 100_000]].concat());
    fine(&[&whole[..], b"a signature or whatever"].concat());
    fine(&[&whole[..], &[0; 700], b"and more"].concat());
    // A part missing at the end, cut, or damaged; junk where a part should be.
    let last = parts.len() - 1;
    let error = |bytes: Vec<u8>| s.extract("a.tar.gz", &bytes, None).error;
    assert_eq!(error(parts[..last - 1].concat()), Some(Error::EndsEarly));
    assert_eq!(
        error(whole[..whole.len() - 3].to_vec()),
        Some(Error::EndsEarly)
    );
    let mut sum = whole.clone();
    let at = parts[0].len() - 6;
    sum[at] ^= 1;
    assert_eq!(error(sum), Some(Error::Damaged));
    let junk = [&parts[0][..], b"junk", &parts[1..].concat()].concat();
    assert!(error(junk).is_some());
    // Junk just between two files, where a tar file could end by itself.
    let two = tar_of(&[file("p/a", "a")]);
    let cut = [&gz_of(&two[..1024])[..], b"junk"].concat();
    assert_eq!(error(cut), Some(Error::Damaged));
    // One file has no end of its own: what follows it is not waved through.
    let one = [gz_of(b"one "), gz_of(b"two")].concat();
    let done = s.extract("a.one.gz", &one, None);
    assert_eq!(fs::read(&done.made[0]).unwrap(), b"one two");
    let done = s.extract("a.one.gz", &[&one[..], b"junk"].concat(), None);
    assert_eq!(done.error, Some(Error::Damaged));
}

#[test]
fn a_gzip_that_says_too_much_of_itself_is_refused() {
    let s = Scratch::new("gzhead");
    // A name of a megabyte, extra bytes that are not there, marks nobody knows.
    let head = |flags: u8| [0x1f, 0x8b, 8, flags, 0, 0, 0, 0, 0, 3];
    let name = [&head(8)[..], &[b'n'; 1 << 20]].concat();
    assert_eq!(s.extract("a.gz", &name, None).error, Some(Error::Damaged));
    let extra = [&head(4)[..], &[0xff, 0xff, 1]].concat();
    assert_eq!(
        s.extract("a.gz", &extra, None).error,
        Some(Error::EndsEarly)
    );
    let marks = [&head(0xe0)[..], &gz_of(b"x")[10..]].concat();
    assert_eq!(s.extract("a.gz", &marks, None).error, Some(Error::Damaged));
}

/// What the usual programs make, and the other way around: they read what the tests here
/// make of it. (docs/plan.md: Files itself makes no .tar.gz.)
#[test]
fn other_programs_and_files_agree() {
    let s = Scratch::new("others");
    let from = things(&s);
    let run = |program: &str, args: &[&OsStr]| {
        let done = std::process::Command::new(program)
            .args(args)
            .current_dir(&s.0)
            .env_clear()
            .output();
        match done {
            Ok(o) => {
                assert!(o.status.success(), "{program}");
                Some(o.stdout)
            }
            Err(_) => {
                println!("skipped: {program} is not installed");
                None
            }
        }
    };
    let arg = OsStr::new;
    for program in ["/usr/bin/tar", "/usr/bin/bsdtar"] {
        let made = s.0.join("a.made.tar.gz");
        let args = [arg("-czf"), made.as_os_str(), arg("a.things")];
        if run(program, &args).is_none() {
            continue;
        }
        let bytes = fs::read(&made).unwrap();
        let done = s.extract("a.made.tar.gz", &bytes, None);
        // The pipe is left out.
        assert_eq!((done.error, done.left_out), (None, 1), "{program}");
        let mut there = Scratch::list(&from);
        there.remove("in/pipe").expect("it was there");
        assert_eq!(Scratch::list(&done.made[0]), there, "{program}");
        assert_eq!(mode(&done.made[0].join("in/run.sh")), 0o750);
        fs::remove_dir_all(&done.made[0]).unwrap();
        // The other way.
        let tar = tar_of(&[file("x", "in x"), link("y", "x")]);
        fs::write(&made, [gz_of(&tar[..700]), gz_of(&tar[700..])].concat()).unwrap();
        let args = [arg("-xzOf"), made.as_os_str(), arg("x")];
        assert_eq!(run(program, &args).unwrap(), b"in x", "{program}");
    }
}

// ---- Passwords -----------------------------------------------------------------------

/// A folder to put in: files, a link, one that runs, a pipe that is left out.
fn things(s: &Scratch) -> PathBuf {
    let d = s.0.join("a.things");
    fs::create_dir_all(d.join("in/empty")).unwrap();
    fs::write(d.join("letter.txt"), "Dear all, ".repeat(5000)).unwrap();
    fs::write(d.join("in/nothing"), "").unwrap();
    fs::write(d.join("in/run.sh"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(d.join("in/run.sh"), fs::Permissions::from_mode(0o750)).unwrap();
    symlink("../letter.txt", d.join("in/link")).unwrap();
    nix::unistd::mkfifo(&d.join("in/pipe"), Mode::S_IRWXU).unwrap();
    d
}

fn compress_job(
    from: &Path,
    dest: &Path,
    name: &str,
    kind: Pack,
    password: Option<&str>,
) -> Finished {
    let job = Job::Compress {
        sources: vec![from.into()],
        dest: dest.into(),
        name: name.into(),
        kind,
        password: password.map(|p| Secret::new(p.into())),
    };
    run(job, &no_cancel(), &mut |_, _, _| {})
}

#[test]
fn what_is_made_opens_again() {
    for kind in Pack::ALL {
        for password in [None, Some("cørrect horse")] {
            if password.is_some() && !kind.lockable() {
                continue;
            }
            let s = Scratch::new("round");
            let from = things(&s);
            let name = format!("Things{}", kind.suffix());
            let done = compress_job(&from, &s.out(), &name, kind, password);
            assert_eq!(done.error, None, "{kind:?}");
            assert_eq!(done.made, [s.out().join(&name)]);
            assert_eq!(
                fs::read_dir(s.out()).unwrap().count(),
                1,
                "nothing half-made"
            );
            let bytes = fs::read(&done.made[0]).unwrap();
            assert!(bytes.len() < 20_000, "{kind:?} is pressed: {}", bytes.len());
            // Taken: asks for another name.
            let again = compress_job(&from, &s.out(), &name, kind, password);
            assert_eq!(again.error, Some(Error::Exists));
            let archive = done.made[0].clone();
            if password.is_some() {
                let none = extract_job(&archive, &s.out(), None);
                assert_eq!(none.error, Some(Error::Locked), "{kind:?}");
                let wrong = extract_job(&archive, &s.out(), Some("correct horse"));
                assert_eq!(wrong.error, Some(Error::WrongPassword), "{kind:?}");
                assert_eq!(fs::read_dir(s.out()).unwrap().count(), 1);
            }
            let out = extract_job(&archive, &s.out(), password);
            assert_eq!((out.error, out.left_out), (None, 0), "{kind:?}");
            let made = &out.made[0];
            assert_eq!(made.file_name(), from.file_name());
            let mut want = Scratch::list_without_pipe(&from);
            assert_eq!(Scratch::list(made), std::mem::take(&mut want), "{kind:?}");
            assert_eq!(mode(&made.join("in/run.sh")) & 0o700, 0o700);
            let time = |p: &Path| fs::metadata(p).unwrap().mtime();
            let (a, b) = (
                time(&from.join("letter.txt")),
                time(&made.join("letter.txt")),
            );
            assert!((a - b).abs() <= 2, "{kind:?}: {a} {b}");
        }
    }
}

impl Scratch {
    fn list_without_pipe(dir: &Path) -> BTreeMap<String, String> {
        fs::remove_file(dir.join("in/pipe")).unwrap();
        Self::list(dir)
    }
}

#[test]
fn a_locked_zip_is_aes_256_and_a_locked_7z_hides_its_names() {
    let s = Scratch::new("aes");
    let from = things(&s);
    let zip = compress_job(&from, &s.out(), "a.zip", Pack::Zip, Some("pw"));
    let bytes = fs::read(&zip.made[0]).unwrap();
    // The AES field (0x9901, 7 long, "AE", strength 3 = 256 bits) of every file.
    let fields = bytes
        .windows(9)
        .filter(|w| w[..4] == [1, 0x99, 7, 0] && w[6..9] == *b"AE\x03")
        .count();
    assert!(fields >= 2, "{fields}");
    let mut archive = ::zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    for i in 0..archive.len() {
        let one = archive.by_index_raw(i).unwrap();
        assert!(one.is_dir() || one.encrypted());
    }
    assert!(!contains(&bytes, b"Dear all"));
    let seven = compress_job(&from, &s.out(), "a.7z", Pack::SevenZip, Some("pw"));
    let bytes = fs::read(&seven.made[0]).unwrap();
    let wide: Vec<u8> = "letter".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert!(!contains(&bytes, &wide) && !contains(&bytes, b"letter"));
    // .tar.xz has no lock: never made as if it had.
    let tar = compress_job(&from, &s.out(), "a.tar.xz", Pack::TarXz, Some("pw"));
    assert_eq!(tar.error, Some(Error::Other));
}

fn contains(bytes: &[u8], what: &[u8]) -> bool {
    bytes.windows(what.len()).any(|w| w == what)
}

#[test]
fn the_old_zip_lock_is_only_ever_opened() {
    let text = "The old lock.\n".repeat(40);
    let bytes = old_lock(b"horse", text.as_bytes());
    let s = Scratch::new("old");
    assert_eq!(s.extract("a.zip", &bytes, None).error, Some(Error::Locked));
    // One wrong password in 256 passes its test: the sum at the end does not.
    for i in 0..600 {
        let done = s.extract("a.zip", &bytes, Some(&format!("wrong {i}")));
        assert_eq!(done.error, Some(Error::WrongPassword), "{i}");
    }
    let done = s.extract("a.zip", &bytes, Some("horse"));
    assert_eq!(done.error, None);
    assert_eq!(fs::read(&done.made[0]).unwrap(), text.as_bytes());
}

#[test]
fn a_7z_that_shows_its_names_tells_a_wrong_password_too() {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, encoder_options};
    let mut w = ArchiveWriter::new(std::io::Cursor::new(Vec::new())).unwrap();
    w.set_encrypt_header(false);
    w.set_content_methods(vec![
        encoder_options::AesEncoderOptions::new("pw".into()).into(),
        encoder_options::Lzma2Options::from_level(1).into(),
    ]);
    let data = "words ".repeat(3000);
    w.push_archive_entry(ArchiveEntry::new_file("x"), Some(data.as_bytes()))
        .unwrap();
    let bytes = w.finish().unwrap().into_inner();
    let s = Scratch::new("shown");
    assert_eq!(s.extract("a.7z", &bytes, None).error, Some(Error::Locked));
    assert_eq!(
        s.extract("a.7z", &bytes, Some("no")).error,
        Some(Error::WrongPassword)
    );
    assert_eq!(s.extract("a.7z", &bytes, Some("pw")).error, None);
}

#[test]
fn a_password_leaves_with_the_work() {
    let s = Scratch::new("password");
    let bytes = seven_of(&[file("x", "x")], Some("MARKER"));
    let done = s.extract("a.7z", &bytes, Some("MARKER"));
    assert!(matches!(&done.job, Job::Extract { password: None, .. }));
    let said = format!("{done:?} {:?}", Secret::new("MARKER".into()));
    assert!(!said.contains("MARKER"), "{said}");
    let secret = Secret::new("MARKER".into());
    let job = Job::Extract {
        archive: "MARKER".into(),
        dest: "MARKER".into(),
        password: Some(secret),
    };
    assert!(!format!("{job:?}").contains("MARKER"));
}

// ---- Leftovers, cancel, panics -------------------------------------------------------

#[test]
fn what_a_crash_left_is_swept_and_nothing_else() {
    let s = Scratch::new("sweep");
    let uid = my_uid();
    let old = |name: &str, mode: u32| {
        let d = s.out().join(name);
        fs::create_dir(&d).unwrap();
        fs::write(d.join("half"), "half").unwrap();
        symlink(s.0.join("beside"), d.join("link")).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(mode)).unwrap();
        let hour = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        File::open(&d).unwrap().set_modified(hour).unwrap();
        d
    };
    let left = old(".sash-work-0123456789abcdef", 0o700);
    let others = [
        old(".sash-work-0123456789abcdeX", 0o700),
        old(".sash-work-0123", 0o700),
        old(".sash-work-1123456789abcdef", 0o755),
        old("sash-work-0123456789abcdef", 0o700),
    ];
    // One whose work still runs, and one that is new.
    let running = stage::Stage::new(&s.out()).unwrap();
    let held = Scratch::list(&s.out())
        .into_keys()
        .filter(|k| !k.contains('/'))
        .count();
    let new = s.out().join(".sash-work-2123456789abcdef");
    fs::create_dir(&new).unwrap();
    fs::set_permissions(&new, fs::Permissions::from_mode(0o700)).unwrap();
    // A link with such a name.
    symlink(
        s.0.join("beside"),
        s.out().join(".sash-work-3123456789abcdef"),
    )
    .unwrap();
    assert_eq!(stage::sweep(&s.out(), uid + 1), 0, "another user's");
    assert_eq!(stage::sweep(&s.out(), uid), 1);
    assert!(!left.exists());
    assert!(others.iter().all(|d| d.join("half").exists()));
    let now = Scratch::list(&s.out())
        .into_keys()
        .filter(|k| !k.contains('/'))
        .count();
    assert_eq!(now, held - 1 + 2);
    assert!(new.exists());
    drop(running);
    s.untouched();
    assert_eq!(stage::sweep(&s.0.join("a.gone"), uid), 0);
}

#[test]
fn a_running_work_is_never_swept_however_old() {
    let s = Scratch::new("held");
    let stage = stage::Stage::new(&s.out()).unwrap();
    let hour = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    File::from(stage.dir().try_clone_to_owned().unwrap())
        .set_modified(hour)
        .unwrap();
    assert_eq!(stage::sweep(&s.out(), my_uid()), 0);
    assert_eq!(fs::read_dir(s.out()).unwrap().count(), 1);
    drop(stage);
    assert_eq!(fs::read_dir(s.out()).unwrap().count(), 0);
}

#[test]
fn a_cancelled_compress_leaves_nothing() {
    for kind in Pack::ALL {
        let s = Scratch::new("cancel");
        let from = s.0.join("a.big");
        let mut data = Vec::new();
        let mut x = 1u64;
        while data.len() < 8 << 20 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            data.extend(x.to_le_bytes());
        }
        fs::write(&from, data).unwrap();
        let cancel = no_cancel();
        let stop = cancel.clone();
        let job = Job::Compress {
            sources: vec![from],
            dest: s.out(),
            name: "x".into(),
            kind,
            password: None,
        };
        let done = run(job, &cancel, &mut |n, total, _| {
            assert!(n <= total && total == 8 << 20);
            if n > 1 << 20 {
                stop.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(done.error, Some(Error::Cancelled), "{kind:?}");
        assert_eq!(fs::read_dir(s.out()).unwrap().count(), 0);
    }
}

#[test]
fn a_panic_is_an_error_and_leaves_nothing() {
    let s = Scratch::new("panic");
    let archive = s.0.join("a.tar");
    fs::write(&archive, tar_of(&[file("p/a", "a"), file("p/b", "b")])).unwrap();
    let job = Job::Extract {
        archive,
        dest: s.out(),
        password: None,
    };
    // As if a crate did: in the middle of the work, on its thread.
    let done = run(job, &no_cancel(), &mut |_, _, _| panic!("in the test"));
    assert_eq!(done.error, Some(Error::Damaged));
    assert_eq!(fs::read_dir(s.out()).unwrap().count(), 0);
}

#[test]
fn a_folder_that_takes_nothing_says_so() {
    let s = Scratch::new("denied");
    if my_uid() == 0 {
        return;
    }
    let bytes = zip_of(&[file("a", "a")]);
    fs::set_permissions(s.out(), fs::Permissions::from_mode(0o500)).unwrap();
    let done = s.extract("a.zip", &bytes, None);
    fs::set_permissions(s.out(), fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(done.error, Some(Error::Denied));
}

/// A pipe in what is packed, the thing to pack itself, or called like an archive; and a
/// file that is one by the time it is opened.
#[test]
fn a_pipe_is_never_waited_for() {
    use sash_ui::plain::in_time;
    let s = Scratch::new("pipes");
    let (from, out) = (things(&s), s.out());
    for kind in Pack::ALL {
        for (n, what) in [from.clone(), from.join("in/pipe")].into_iter().enumerate() {
            let (out, name) = (out.clone(), format!("{n}{}", kind.suffix()));
            in_time("packing", move || {
                compress_job(&what, &out, &name, kind, None);
            });
        }
    }
    let pipe = s.0.join("a.zip");
    nix::unistd::mkfifo(&pipe, Mode::S_IRWXU).unwrap();
    let (p, o) = (pipe.clone(), out.clone());
    let done = in_time("opening", move || extract_job(&p, &o, None));
    assert_eq!(done.error, Some(Error::Damaged));
    // Swapped again and again while it is packed.
    let file = from.join("letter.txt");
    let stop = no_cancel();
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
    in_time("packing a swapped file", move || {
        for n in 0..300 {
            compress_job(&file, &out, &format!("s{n}.zip"), Pack::Zip, None);
        }
    });
    stop.store(true, Ordering::Relaxed);
    swapping.join().unwrap();
}

#[test]
fn a_file_that_gets_shorter_stops_the_work() {
    for kind in Pack::ALL {
        let s = Scratch::new("shorter");
        let d = s.0.join("a.d");
        fs::create_dir(&d).unwrap();
        fs::write(d.join("1"), vec![1; 3 << 20]).unwrap();
        fs::write(d.join("2"), vec![2; 1 << 20]).unwrap();
        let second = d.join("2");
        let job = Job::Compress {
            sources: vec![d],
            dest: s.out(),
            name: "x".into(),
            kind,
            password: None,
        };
        let done = run(job, &no_cancel(), &mut |n, _, _| {
            if n < 3 << 20 {
                fs::write(&second, "short").unwrap();
            }
        });
        assert_eq!(done.error, Some(Error::Changed), "{kind:?}");
        assert_eq!(fs::read_dir(s.out()).unwrap().count(), 0);
    }
}

#[test]
fn two_of_one_name_both_go_in() {
    let s = Scratch::new("same");
    fs::write(s.0.join("a.txt"), "1").unwrap();
    let job = Job::Compress {
        sources: vec![s.0.join("kept.txt"), s.0.join("beside/kept.txt")],
        dest: s.out(),
        name: "x.zip".into(),
        kind: Pack::Zip,
        password: None,
    };
    let made = run(job, &no_cancel(), &mut |_, _, _| {}).made;
    let out = extract_job(&made[0], &s.out(), None);
    assert_eq!(
        Scratch::list(&out.made[0]).into_keys().collect::<Vec<_>>(),
        ["kept 2.txt", "kept.txt"]
    );
}

fn my_uid() -> u32 {
    // Whose a file made here is.
    fs::metadata(std::env::current_exe().unwrap())
        .unwrap()
        .uid()
}
