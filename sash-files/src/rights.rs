// SPDX-License-Identifier: Apache-2.0

//! Who can do what with a file, in words, and changing it (docs/design.md, "FILES' MENUS
//! AND PROPERTIES"): only what the user owns, never through a link, never as anybody
//! else. The bits above the nine (set-id, sticky) stay as they are.

use std::{
    fs,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

use nix::fcntl::OFlag;

use crate::ops::{Error, Progress, Result};

/// Whose: the owner's three bits, the group's, everyone else's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    You,
    Group,
    Everyone,
}

impl Who {
    pub const ALL: [Who; 3] = [Who::You, Who::Group, Who::Everyone];

    pub fn words(self) -> &'static str {
        match self {
            Who::You => "You",
            Who::Group => "Your group",
            Who::Everyone => "Everyone else",
        }
    }

    fn shift(self) -> u32 {
        match self {
            Who::You => 6,
            Who::Group => 3,
            Who::Everyone => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Change,
    Read,
    Nothing,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Change, Level::Read, Level::Nothing];

    pub fn words(self) -> &'static str {
        match self {
            Level::Change => "Can change it",
            Level::Read => "Can only read it",
            Level::Nothing => "No access",
        }
    }
}

/// What `who` can do with a file of this mode.
pub fn level(mode: u32, who: Who) -> Level {
    let bits = mode >> who.shift();
    if bits & 2 != 0 {
        Level::Change
    } else if bits & 4 != 0 {
        Level::Read
    } else {
        Level::Nothing
    }
}

/// Whether it can run as a program.
pub fn runs(mode: u32) -> bool {
    mode & 0o111 != 0
}

/// `mode` with `who` given `level`. A folder that can be read can be opened; a file that
/// runs runs for everyone who can read it.
pub fn with_level(mode: u32, folder: bool, who: Who, level: Level) -> u32 {
    let mut bits = match level {
        Level::Change => 0o6,
        Level::Read => 0o4,
        Level::Nothing => 0,
    };
    if bits != 0 && (folder || runs(mode)) {
        bits |= 1;
    }
    mode & !(0o7 << who.shift()) | bits << who.shift()
}

/// `mode` of a file that runs, or not, for everyone who can read it.
pub fn with_run(mode: u32, on: bool) -> u32 {
    if on {
        mode | 0o100 | (mode & 0o444) >> 2
    } else {
        mode & !0o111
    }
}

/// One change of permissions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Level(Who, Level),
    Run(bool),
    /// Everything inside gets what the folder itself has.
    Inside,
}

/// Permissions as a page says them in one line.
pub fn words(mode: u32, folder: bool, mine: bool) -> &'static str {
    if folder && mine && mode & 0o066 == 0 {
        return "Only you can open it";
    }
    crate::format::access(mode, mine)
}

/// Gives `path` the mode `new` makes of its own (None: a link, skipped). Returns the mode
/// it had, when it changed. The file is held open while it is looked at and changed, so
/// it is one and the same.
fn set(path: &Path, me: u32, new: impl Fn(u32, bool) -> u32) -> Result<Option<u32>> {
    let held = fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlag::O_PATH | OFlag::O_NOFOLLOW).bits())
        .open(path)?;
    let meta = held.metadata()?;
    if meta.file_type().is_symlink() {
        return Ok(None);
    }
    if meta.uid() != me {
        return Err(Error::Denied);
    }
    let old = meta.mode() & 0o7777;
    let new = new(old, meta.is_dir()) & 0o7777;
    if new == old {
        return Ok(None);
    }
    let through = format!("/proc/self/fd/{}", held.as_raw_fd());
    fs::set_permissions(through, fs::Permissions::from_mode(new))?;
    Ok(Some(old))
}

/// What was changed, in order: each path and the mode it had.
pub type Changed = Vec<(PathBuf, u32)>;

/// Makes `change` to each of `paths`. Returns what was changed, also when it stopped.
pub fn change(
    paths: &[PathBuf],
    change: Change,
    me: u32,
    progress: &mut dyn Progress,
) -> (Changed, Option<Error>) {
    let mut changed = Vec::new();
    for path in paths {
        // What was chosen may be a link: what it leads to is meant.
        let result = fs::canonicalize(path)
            .map_err(Error::from)
            .and_then(|path| match change {
                Change::Inside => {
                    let meta = fs::metadata(&path)?;
                    let from = meta.mode();
                    inside(&path, from, meta.dev(), me, &mut changed, progress)
                }
                _ => {
                    let old = set(&path, me, |mode, folder| match change {
                        Change::Level(who, level) => with_level(mode, folder, who, level),
                        Change::Run(on) if !folder => with_run(mode, on),
                        _ => mode,
                    })?;
                    changed.extend(old.map(|old| (path, old)));
                    Ok(())
                }
            });
        if let Err(e) = result {
            return (changed, Some(e));
        }
        progress.item();
    }
    (changed, None)
}

/// Everything in the folder `dir` gets the levels of `from`, on the one filesystem.
fn inside(
    dir: &Path,
    from: u32,
    device: u64,
    me: u32,
    changed: &mut Changed,
    progress: &mut dyn Progress,
) -> Result<()> {
    let like = |mode: u32, folder: bool| {
        let plain = if folder { mode } else { mode & !0o111 };
        let new = Who::ALL
            .into_iter()
            .fold(plain, |m, who| with_level(m, folder, who, level(from, who)));
        // Whether a file runs is its own.
        if !folder && runs(mode) {
            new | (new & 0o444) >> 2
        } else {
            new
        }
    };
    let opens = level(from, Who::You) != Level::Nothing;
    for entry in fs::read_dir(dir)? {
        if progress.cancelled() {
            return Err(Error::Cancelled);
        }
        let path = entry?.path();
        let meta = fs::symlink_metadata(&path)?;
        // Another disk mounted in it, and links, are not in it.
        if meta.dev() != device || meta.file_type().is_symlink() {
            continue;
        }
        // Opened before it is looked in, closed after.
        let give = |changed: &mut Changed| -> Result<()> {
            let old = set(&path, me, like)?;
            changed.extend(old.map(|old| (path.clone(), old)));
            Ok(())
        };
        if opens {
            give(changed)?;
        }
        if meta.is_dir() {
            inside(&path, from, device, me, changed, progress)?;
        }
        if !opens {
            give(changed)?;
        }
    }
    Ok(())
}

/// Each path has the mode it had before, the last changed first.
pub fn put_back(changed: &[(PathBuf, u32)], me: u32) -> Result<()> {
    let mut first = None;
    for (path, mode) in changed.iter().rev() {
        if let Err(e) = set(path, me, |_, _| *mode) {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::Quiet;

    #[test]
    fn modes_as_words_and_back() {
        assert_eq!(level(0o640, Who::You), Level::Change);
        assert_eq!(level(0o640, Who::Group), Level::Read);
        assert_eq!(level(0o640, Who::Everyone), Level::Nothing);
        let f = |mode, who, l| with_level(mode, false, who, l);
        assert_eq!(f(0o644, Who::Group, Level::Change), 0o664);
        assert_eq!(f(0o755, Who::Everyone, Level::Change), 0o757);
        assert_eq!(f(0o4755, Who::Everyone, Level::Nothing), 0o4750);
        assert_eq!(
            with_level(0o700, true, Who::Group, Level::Read),
            0o750,
            "a folder that can be read opens"
        );
        assert_eq!(with_run(0o640, true), 0o750);
        assert_eq!(with_run(0o200, true), 0o300);
        assert_eq!(with_run(0o755, false), 0o644);
        assert_eq!(words(0o700, true, true), "Only you can open it");
        assert_eq!(words(0o755, true, true), "Only you can change it");
        assert_eq!(words(0o600, false, true), "Only you can change it");
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().mode() & 0o7777
    }

    fn chmod(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_folder_and_all_inside_and_back() {
        let dir = std::env::temp_dir().join(format!("sash-files-rights-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let me = fs::metadata("/proc/self").unwrap().uid();
        let top = dir.join("top");
        fs::create_dir_all(top.join("deep/closed")).unwrap();
        for (name, m) in [("top/a", 0o600), ("top/run", 0o755), ("top/deep/b", 0o666)] {
            fs::write(dir.join(name), "x").unwrap();
            chmod(&dir.join(name), m);
        }
        fs::write(dir.join("outside"), "x").unwrap();
        chmod(&dir.join("outside"), 0o600);
        std::os::unix::fs::symlink(dir.join("outside"), top.join("link")).unwrap();
        chmod(&top.join("deep/closed"), 0o000);
        chmod(&top.join("deep"), 0o700);
        chmod(&top, 0o750);

        let one = [top.clone()];
        let (changed, error) = change(&one, Change::Inside, me, &mut Quiet);
        assert_eq!(error, None);
        assert_eq!(mode(&top), 0o750, "itself stays");
        assert_eq!(mode(&top.join("a")), 0o640);
        assert_eq!(mode(&top.join("run")), 0o750, "it still runs");
        assert_eq!(mode(&top.join("deep/b")), 0o640);
        assert_eq!(mode(&top.join("deep/closed")), 0o750);
        assert_eq!(mode(&dir.join("outside")), 0o600, "never through a link");
        assert_eq!(changed.len(), 5);
        put_back(&changed, me).unwrap();
        assert_eq!(mode(&top.join("a")), 0o600);
        assert_eq!(mode(&top.join("deep/b")), 0o666);
        assert_eq!(mode(&top.join("deep/closed")), 0o000);

        // The last way in closed, and opened again by the undo.
        let shut = Change::Level(Who::You, Level::Nothing);
        chmod(&top.join("deep/closed"), 0o700);
        let (changed, error) = change(&one, shut, me, &mut Quiet);
        assert_eq!((error, mode(&top)), (None, 0o050));
        assert_eq!(changed.len(), 1);
        put_back(&changed, me).unwrap();
        assert_eq!(mode(&top), 0o750);

        // Someone else's: refused, and nothing changes.
        let (changed, error) = change(&one, shut, me + 1, &mut Quiet);
        assert!(changed.is_empty());
        assert_eq!(error, Some(Error::Denied));
        let _ = fs::remove_dir_all(&dir);
    }
}
