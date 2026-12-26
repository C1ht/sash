// SPDX-License-Identifier: Apache-2.0

//! Compress and Extract (docs/design.md, "FILES", "Archives"; docs/plan.md, "Files:
//! archives"): zip, tar.xz and 7z, read and written by Files itself; tar, tar.gz and gz, only read. Only Files' own
//! window links this (`io::Archiver`); the shell and Settings use the same library
//! without it.
//!
//! The rules:
//! - The archive is only ever read. Nothing on the disk is replaced.
//! - All work happens in a hidden folder beside the result (stage.rs), which goes away
//!   with everything in it on a cancel, an error, a wrong password or a panic; the
//!   result is moved out in one step at the end.
//! - What comes out stays in that folder whatever the archive says (tree.rs).
//! - It runs on a thread of its own that steps back for everything else on the
//!   processor and the disk. A panic in a crate ends that thread and is an error like
//!   any other.
//! - Names and passwords are the user's: no error carries one, none is printed.

use std::{
    cell::Cell,
    ffi::{OsStr, OsString},
    fs::File,
    os::{
        fd::AsFd,
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use nix::{
    fcntl::{OFlag, openat},
    sys::stat::{Mode, mkdirat},
};

use crate::{
    io::{Finished, Job},
    ops::{self, Done, Error, numbered},
    pack::{self, Pack, Secret},
};

mod read;
pub mod stage;
#[cfg(test)]
mod tests;
mod tree;
mod write;
mod zip_view;

/// The thread's name, by which `quiet` knows it.
const THREAD: &str = "files-archive";
/// Inside the hidden folder.
const INNER: &str = "files";
const FREE_TRIES: u32 = 9999;

pub type Report<'a> = dyn FnMut(u64, u64, usize) + Send + 'a;

/// Does an Extract or a Compress. The job in the answer has no password.
pub fn run(mut job: Job, cancel: &Arc<AtomicBool>, report: &mut Report<'_>) -> Finished {
    let password = match &mut job {
        Job::Extract { password, .. } | Job::Compress { password, .. } => password.take(),
        _ => None,
    };
    let extracts = matches!(job, Job::Extract { .. });
    let work = || {
        step_back();
        match &job {
            Job::Extract { archive, dest, .. } => {
                extract(archive, dest, password.as_ref(), cancel, report)
            }
            Job::Compress {
                sources,
                dest,
                name,
                kind,
                ..
            } => compress(
                sources,
                dest,
                name,
                *kind,
                password.as_ref(),
                cancel,
                report,
            )
            .map(|made| (made, 0)),
            _ => Err(Error::Other),
        }
    };
    let result = std::thread::scope(|s| {
        std::thread::Builder::new()
            .name(THREAD.into())
            .spawn_scoped(s, work)
            .map_or(Err(Error::Other), |t| {
                t.join().unwrap_or(Err(if extracts {
                    Error::Damaged
                } else {
                    Error::Other
                }))
            })
    });
    let mut out = Finished {
        job,
        done: None,
        error: None,
        made: Vec::new(),
        left_out: 0,
    };
    match result {
        Ok((made, left_out)) => {
            // Its undo moves what came out to the Trash.
            out.done = Some(Done::Copied(vec![made.clone()]));
            out.made.push(made);
            out.left_out = left_out;
        }
        // A cancel is one whatever the crates made of it.
        Err(_) if cancel.load(Ordering::Relaxed) => out.error = Some(Error::Cancelled),
        Err(e) => out.error = Some(e),
    }
    out
}

/// What the crates say when they panic is never printed (it could hold a name): only
/// where it happened. Files' main calls this once.
pub fn quiet() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().name() == Some(THREAD) {
            match info.location() {
                Some(at) => eprintln!(
                    "sash-files: an archive stopped at {}:{}",
                    at.file(),
                    at.line()
                ),
                None => eprintln!("sash-files: an archive stopped"),
            }
        } else {
            before(info);
        }
    }));
}

/// This thread and those it starts step back for everything else: the processor, and
/// the disk (the kernel takes a thread's place at the disk from it).
pub(crate) fn step_back() {
    const NICE: i32 = 10;
    // SAFETY: setpriority takes three integers and touches no memory; "0" is the calling
    // thread. A refusal changes nothing.
    unsafe {
        nix::libc::setpriority(nix::libc::PRIO_PROCESS, 0, NICE);
    }
}

/// A plain file, opened to read.
fn open(path: &Path) -> Result<File, Error> {
    use std::io::ErrorKind::InvalidInput;
    sash_ui::plain::open(path).map_err(|e| match e.kind() {
        InvalidInput => Error::Damaged,
        _ => e.into(),
    })
}

/// Takes `archive` apart in `dest`: one thing inside comes out as it is, several in a
/// folder named after the archive. Returns what was made and how many were left out.
fn extract(
    archive: &Path,
    dest: &Path,
    password: Option<&Secret>,
    cancel: &AtomicBool,
    report: &mut Report<'_>,
) -> Result<(PathBuf, usize), Error> {
    let whole = archive.file_name().unwrap_or_default();
    let stem = pack::stem(whole)
        .filter(|s| ops::valid_name(s).is_ok())
        .unwrap_or(OsStr::new("Archive"));
    let named = read::Named {
        tar_gz: pack::says_tar_gz(whole),
        stem,
    };
    let opened = read::open(open(archive)?, named, password, cancel)?;
    let stage = stage::Stage::new(dest)?;
    mkdirat(stage.dir(), INNER, Mode::from_bits_truncate(0o777)).map_err(std::io::Error::from)?;
    let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let inner = openat(stage.dir(), INNER, flags, Mode::empty()).map_err(std::io::Error::from)?;
    let mut tree = tree::Tree::new(inner.as_fd());
    let total = opened.total();
    if let Some(total) = total {
        tree.expect(total)?;
    }
    let own = opened.read();
    let mut written = 0u64;
    let mut progress = |n: u64| {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        written += n;
        match &own {
            // How far the archive itself is read.
            Some((len, seen)) => report(seen.far.get().min(*len), *len, 0),
            None => report(written, total.unwrap_or(0), 0),
        }
        Ok(())
    };
    opened.unpack(&mut tree, &mut progress)?;
    let (one, left_out) = tree.finish()?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let made = match one {
        // A hidden one stays in a folder: nothing ends up unseen in a home by itself (but
        // where the archive is hidden under the same name).
        Some((name, folder)) if name.first() != Some(&b'.') || *name == *stem.as_bytes() => {
            let name = OsStr::from_bytes(&name);
            put(&stage, inner.as_fd(), name, name, folder)?
        }
        _ => put(&stage, stage.dir(), OsStr::new(INNER), stem, true)?,
    };
    Ok((dest.join(made), left_out))
}

/// Moves `inner` out of the hidden folder under the first free name.
fn put(
    stage: &stage::Stage,
    from: std::os::fd::BorrowedFd<'_>,
    inner: &OsStr,
    name: &OsStr,
    folder: bool,
) -> Result<OsString, Error> {
    for n in 1..=FREE_TRIES {
        let name = numbered(name, n, folder);
        match stage.out(from, inner, &name) {
            Ok(()) => return Ok(name),
            Err(Error::Exists) => {}
            Err(e) => return Err(e),
        }
    }
    Err(Error::Exists)
}

/// Makes `name` in `dest` out of `sources`; `Exists` when the name is taken.
fn compress(
    sources: &[PathBuf],
    dest: &Path,
    name: &OsStr,
    kind: Pack,
    password: Option<&Secret>,
    cancel: &Arc<AtomicBool>,
    report: &mut Report<'_>,
) -> Result<PathBuf, Error> {
    ops::valid_name(name)?;
    if password.is_some_and(|p| p.is_empty() || !kind.lockable()) {
        return Err(Error::Other);
    }
    let to = dest.join(name);
    if std::fs::symlink_metadata(&to).is_ok() {
        return Err(Error::Exists);
    }
    let total = sources.iter().map(|p| ops::measure(p).0).sum();
    let stage = stage::Stage::new(dest)?;
    let ours = File::from(stage.dir().try_clone_to_owned()?).metadata()?;
    let file = openat(
        stage.dir(),
        INNER,
        tree::new_file(),
        Mode::from_bits_truncate(0o666),
    )
    .map_err(std::io::Error::from)?;
    let report = std::cell::RefCell::new(report);
    let going = write::Going {
        cancel,
        read: Cell::new(0),
        tell: &|n| (report.borrow_mut())(n.min(total), total, 0),
    };
    write::pack(
        sources,
        kind,
        password,
        File::from(file),
        stage.dir().try_clone_to_owned()?,
        &|m| (m.dev(), m.ino()) == (ours.dev(), ours.ino()),
        &going,
    )?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    stage.out(stage.dir(), OsStr::new(INNER), name)?;
    Ok(to)
}
