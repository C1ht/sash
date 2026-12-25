// SPDX-License-Identifier: Apache-2.0

//! After each login screen, and before the next: nothing of an earlier one stays (docs/sash-dm.md, "Threat
//! model"). A login screen that was taken over could otherwise come back by itself:
//! logind lets a user ask for lingering (its own `systemd --user` then runs with nobody
//! logged in, also after a restart of the computer), and that reads units from its home.
//!
//! So: no lingering, no process of that user, and a home of root's in which only the
//! folder with the last choices is the user's. Runs as root, for the login screen's own
//! system account only; everything takes its paths from the caller, for the tests.
//!
//! `finish` is the part that ends its processes, right after it (in sash-dm itself): on
//! the same terminal the next password or the user's session comes. `alone` is the same
//! while its sash-wm stays for the overlap. `run` is all of it, before the next one.

use std::{
    fs,
    io::{self, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::fs::{MetadataExt, PermissionsExt, lchown},
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::accounts::{Account, GREETER};

const LINGER: &str = "/var/lib/systemd/linger";
/// Each user's runtime folder, which logind keeps for about 10 s after a session: units
/// for `systemd --user` can be left there too.
const RUNTIME: &str = "/run/user";
const SYSTEMCTL: &str = "/usr/bin/systemctl";
/// Its home (data/sysusers.d/sash-dm.conf). Never taken from the account: this is emptied.
const HOME: &str = "/var/lib/sash/dm";
/// The way from the home to the folder sash-greeter remembers the last choices in, and
/// the file there (sash-shell, greeter/data.rs).
const WAY: [&str; 2] = [".local", "state"];
const MEMORY: &str = "sash-greeter";
const LAST: &str = "last";
/// How long `systemd --user` may take to stop before its processes are killed.
const STOP: Duration = Duration::from_secs(3);

pub fn run(account: &Account) {
    if !account.may_greet() {
        return;
    }
    no_lingering();
    let stop = || stop_manager(account.uid);
    if !end_all(Path::new("/proc"), account.uid, stop, kill) {
        crate::log("something of an earlier login screen still runs");
    } else if !empty(
        &Path::new(RUNTIME).join(account.uid.to_string()),
        account.uid,
    ) {
        crate::log("an earlier login screen's runtime folder could not be emptied");
    }
    let ids = Ids {
        root: (0, 0),
        user: (account.uid, account.gid),
    };
    if clean_home(Path::new(HOME), &ids).is_err() {
        crate::log("the login screen's folder could not be cleaned");
    }
}

fn no_lingering() {
    match fs::remove_file(Path::new(LINGER).join(GREETER)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            crate::log("the login screen's lingering could not be taken away");
        }
        _ => {}
    }
}

const CGROUPS: &str = "/sys/fs/cgroup";

/// How long `finish` waits.
pub const FINISH: Duration = Duration::from_secs(1);
const LOOKS: u32 = 50;

/// Kills whatever runs as the login screen's user, once its worker is gone. At once: its
/// `systemd --user` is not asked first. Waits at most FINISH.
pub fn finish(account: &Account) {
    if !account.may_greet() {
        return;
    }
    no_lingering();
    let slice = format!("user.slice/user-{}.slice", account.uid);
    for _ in 0..LOOKS {
        // All its sessions and services in one step, which no fork can outrun.
        kill_group(&Path::new(CGROUPS).join(&slice));
        if none_but(Path::new("/proc"), account.uid, None, kill) {
            return;
        }
        std::thread::sleep(FINISH / LOOKS);
    }
    crate::log("something of the login screen still runs");
}

/// Whether `stays` (its sash-wm) is all that runs as the login screen's user. Kills
/// whatever else does; the next look tells.
pub fn alone(account: &Account, stays: u32) -> bool {
    if !account.may_greet() {
        return false;
    }
    no_lingering();
    let manager = format!("user.slice/user-{0}.slice/user@{0}.service", account.uid);
    kill_group(&Path::new(CGROUPS).join(manager));
    none_but(Path::new("/proc"), account.uid, Some(stays as i32), kill)
}

/// Kills everything in a control group and below it (cgroup.kill, Linux 5.14). Without
/// it, or without the group, killing one by one has to do.
fn kill_group(group: &Path) {
    let file = fs::OpenOptions::new()
        .write(true)
        .open(group.join("cgroup.kill"));
    if let Ok(mut file) = file {
        let _ = file.write_all(b"1");
    }
}

/// Kills each process of `uid` but `stays`; true: there was none.
fn none_but(
    proc: &Path,
    uid: u32,
    stays: Option<i32>,
    mut kill: impl FnMut(&Path, i32, u32),
) -> bool {
    // Never root's, never a person's.
    if !(1..crate::accounts::FIRST_UID).contains(&uid) {
        return false;
    }
    let mut none = true;
    for pid in of_user(proc, uid) {
        if Some(pid) != stays {
            none = false;
            kill(proc, pid, uid);
        }
    }
    none
}

/// Asks systemd to stop the user's own manager, waiting at most STOP.
fn stop_manager(uid: u32) {
    let child = Command::new(SYSTEMCTL)
        .args(["--no-ask-password", "stop"])
        .arg(format!("user@{uid}.service"))
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return;
    };
    let end = Instant::now() + STOP;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Ends every process of `uid` in `proc`: `stop` first, then `kill` for what is left, a
/// few rounds for what was starting something meanwhile. True: none is left.
fn end_all(
    proc: &Path,
    uid: u32,
    stop: impl FnOnce(),
    mut kill: impl FnMut(&Path, i32, u32),
) -> bool {
    // Never root's, never a person's.
    if !(1..crate::accounts::FIRST_UID).contains(&uid) {
        return false;
    }
    if of_user(proc, uid).is_empty() {
        return true;
    }
    stop();
    for _ in 0..50 {
        let left = of_user(proc, uid);
        if left.is_empty() {
            return true;
        }
        for pid in left {
            kill(proc, pid, uid);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// The processes `uid` started.
fn of_user(proc: &Path, uid: u32) -> Vec<i32> {
    let Ok(entries) = fs::read_dir(proc) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|pid| *pid > 1 && is_users(proc, *pid, uid))
        .collect()
}

/// Whether `pid` runs with the real id `uid`. From its status: the folder's owner is root
/// for a process that is not dumpable, as sash-greeter is.
fn is_users(proc: &Path, pid: i32, uid: u32) -> bool {
    let status = fs::read(proc.join(pid.to_string()).join("status")).unwrap_or_default();
    String::from_utf8_lossy(&status)
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .and_then(|ids| ids.split_whitespace().next()?.parse().ok())
        == Some(uid)
}

/// Kills `pid` if it is still `uid`'s.
fn kill(proc: &Path, pid: i32, uid: u32) {
    kill_if(pid, || is_users(proc, pid, uid));
}

/// Kills `pid` if it is still the one meant: it is held by a pidfd before `still` looks,
/// so the number cannot have gone to another process.
pub fn kill_if(pid: i32, still: impl FnOnce() -> bool) {
    // SAFETY: takes two numbers, gives a new descriptor or -1.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return;
    }
    // SAFETY: just opened, and owned by nothing else.
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    if still() {
        let none = std::ptr::null::<libc::siginfo_t>();
        // SAFETY: an open pidfd; a null siginfo is allowed (as kill(2) then).
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                fd.as_raw_fd(),
                libc::SIGKILL,
                none,
                0,
            )
        };
    }
}

/// Empties `uid`'s runtime folder, going on after what cannot be removed; the folder
/// itself is logind's and stays. Only once no process of that user is left. True: nothing
/// is in it (or it is not there).
fn empty(dir: &Path, uid: u32) -> bool {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() && m.uid() == uid => {}
        Ok(_) => return false,
        Err(e) => return e.kind() == io::ErrorKind::NotFound,
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut all = true;
    for entry in entries {
        all &= entry.is_ok_and(|e| remove(&e.path()).is_ok());
    }
    all
}

/// Who owns what in the home.
struct Ids {
    root: (u32, u32),
    user: (u32, u32),
}

/// Makes `home` root's, empty but for the last choices. From the top down: once a folder
/// is root's, the user can no longer swap what is in it for a link.
fn clean_home(home: &Path, ids: &Ids) -> io::Result<()> {
    if !fs::symlink_metadata(home)?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    own(home, ids.root, 0o755)?;
    let mut at = home.to_owned();
    for name in WAY {
        only(&at, name)?;
        at.push(name);
        let ours = fs::symlink_metadata(&at).is_ok_and(|m| {
            m.is_dir() && (m.uid(), m.gid()) == ids.root && m.mode() & 0o7777 == 0o755
        });
        if !ours {
            remove(&at)?;
            fs::create_dir(&at)?;
            own(&at, ids.root, 0o755)?;
        }
    }
    only(&at, MEMORY)?;
    at.push(MEMORY);
    if !fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()) {
        remove(&at)?;
        fs::create_dir(&at)?;
    }
    // Root's while it is looked through.
    own(&at, ids.root, 0o700)?;
    only(&at, LAST)?;
    let last = at.join(LAST);
    if !fs::symlink_metadata(&last).is_ok_and(|m| m.is_file()) {
        remove(&last)?;
    }
    own(&at, ids.user, 0o700)
}

/// Gives a folder (known to be one) its owner and mode. The mode last: it also masks what
/// an access list its old owner left on it allows.
fn own(dir: &Path, (uid, gid): (u32, u32), mode: u32) -> io::Result<()> {
    lchown(dir, Some(uid), Some(gid))?;
    fs::set_permissions(dir, fs::Permissions::from_mode(mode))
}

/// Removes everything in `dir` but `keep`.
fn only(dir: &Path, keep: &str) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name() != keep {
            remove(&entry.path())?;
        }
    }
    Ok(())
}

/// Removes whatever is at `path`, links themselves and not what they name.
fn remove(path: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match removed {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::person;
    use std::{cell::RefCell, os::unix::fs::symlink, path::PathBuf};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sash-dm-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Only the login screen's uid, whoever else runs what; a made-up /proc.
    #[test]
    fn only_that_users_processes_end() {
        let proc = temp("proc");
        let add = |pid: &str, uids: &str| {
            fs::create_dir(proc.join(pid)).unwrap();
            let status = format!("Name:\tUid:\nUid:\t{uids}\nGid:\t970\t970\t970\t970\n");
            fs::write(proc.join(pid).join("status"), status).unwrap();
        };
        add("1", "0\t0\t0\t0");
        add("50", "0\t0\t0\t0");
        add("60", "970\t970\t970\t970");
        // A set-user-id program it started.
        add("61", "970\t0\t0\t0");
        add("70", "1000\t1000\t1000\t1000");
        // Root for the moment as the user: not started by it.
        add("71", "0\t970\t0\t970");
        add("80", "9700\t9700\t9700\t9700");
        fs::create_dir(proc.join("self")).unwrap();
        fs::create_dir(proc.join("99")).unwrap();
        let done = RefCell::new(Vec::new());
        let end = |uid| {
            let stop = || done.borrow_mut().push(-1);
            end_all(&proc, uid, stop, |p, pid, _| {
                done.borrow_mut().push(pid);
                fs::remove_dir_all(p.join(pid.to_string())).unwrap();
            })
        };
        for uid in [0, 1000, 1001, u32::MAX] {
            assert!(!end(uid), "{uid}: refused");
        }
        assert!(done.borrow().is_empty());
        assert!(end(970));
        done.borrow_mut()[1..].sort();
        assert_eq!(*done.borrow(), [-1, 60, 61], "asked first");
        assert!(end(970) && done.borrow().len() == 3, "nothing to do");
        // While its sash-wm stays, and only then.
        add("62", "970\t970\t970\t970");
        add("63", "970\t970\t970\t970");
        let killed = RefCell::new(Vec::new());
        let look = |uid, stays| {
            none_but(&proc, uid, stays, |p, pid, _| {
                killed.borrow_mut().push(pid);
                fs::remove_dir_all(p.join(pid.to_string())).unwrap();
            })
        };
        assert!(!look(1000, None) && !look(0, None), "refused");
        assert!(killed.borrow().is_empty());
        assert!(!look(970, Some(62)));
        assert_eq!(*killed.borrow(), [63]);
        assert!(look(970, Some(62)));
        assert!(!look(970, None));
        assert_eq!(*killed.borrow(), [63, 62]);
        assert!(look(970, None));
        fs::remove_dir_all(&proc).unwrap();
        // And the real thing goes nowhere for an account that is not the login screen's.
        run(&person("alice", 1000, "/bin/sh"));
        run(&person(GREETER, 0, "/bin/sh"));
        run(&person(GREETER, 1000, "/bin/sh"));
        for who in [
            person("alice", 1000, "/bin/sh"),
            person(GREETER, 1000, "/bin/sh"),
        ] {
            finish(&who);
            assert!(!alone(&who, 1));
        }
    }

    /// The kernel's own way where there is one; nothing is made where there is none.
    #[test]
    fn a_whole_group_at_once() {
        let group = temp("group");
        kill_group(&group);
        assert!(!group.join("cgroup.kill").exists());
        fs::write(group.join("cgroup.kill"), "").unwrap();
        kill_group(&group);
        assert_eq!(fs::read(group.join("cgroup.kill")).unwrap(), b"1");
        fs::remove_dir_all(&group).unwrap();
    }

    /// The real pidfd kill, on a child of the test's own.
    #[test]
    fn a_process_is_killed_only_as_that_users() {
        let mut child = Command::new("/bin/sleep").arg("60").spawn().unwrap();
        let (proc, pid) = (Path::new("/proc"), child.id() as i32);
        let me = nix::unistd::getuid().as_raw();
        assert!(is_users(proc, pid, me));
        kill(proc, pid, me + 1);
        std::thread::sleep(Duration::from_millis(30));
        assert!(child.try_wait().unwrap().is_none(), "someone else's");
        kill(proc, pid, me);
        assert!(!child.wait().unwrap().success());
    }

    /// Units left in the runtime folder go; the folder stays, links are not followed, and
    /// someone else's folder is left alone.
    #[test]
    fn the_runtime_folder_is_emptied() {
        let root = temp("runtime");
        let me = nix::unistd::getuid().as_raw();
        let run = root.join("970");
        assert!(empty(&run, me), "not there");
        let units = run.join("systemd/user/default.target.wants");
        fs::create_dir_all(&units).unwrap();
        fs::write(units.join("x.service"), "x").unwrap();
        fs::write(run.join("bus"), "").unwrap();
        let outside = root.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("precious"), "x").unwrap();
        symlink(&outside, run.join("link")).unwrap();
        assert!(!empty(&run, me + 1), "someone else's");
        assert!(units.exists());
        assert!(empty(&run, me));
        assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
        assert!(outside.join("precious").exists());
        symlink(&outside, root.join("971")).unwrap();
        assert!(!empty(&root.join("971"), me), "a link");
        assert!(outside.join("precious").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    /// Only the last choices stay, whatever was put in their way; a link is removed, not
    /// followed. (The tests' own user stands for both owners.)
    #[test]
    fn only_the_last_choices_stay() {
        let root = temp("home");
        let home = root.join("dm");
        let me = (
            nix::unistd::getuid().as_raw(),
            nix::unistd::getgid().as_raw(),
        );
        let ids = Ids { root: me, user: me };
        assert!(clean_home(&home, &ids).is_err(), "no home");
        let memory = home.join(".local/state/sash-greeter");
        let last = memory.join(LAST);
        let mode = |p: &Path| fs::symlink_metadata(p).unwrap().mode() & 0o7777;
        let clean = || {
            clean_home(&home, &ids).unwrap();
            let names = |p: &Path| -> Vec<_> {
                let list = fs::read_dir(p).unwrap();
                list.map(|e| e.unwrap().file_name()).collect()
            };
            assert_eq!(names(&home), [".local"]);
            assert_eq!(names(&home.join(".local")), ["state"]);
            assert_eq!(names(&home.join(".local/state")), ["sash-greeter"]);
            assert_eq!(mode(&home), 0o755);
            assert_eq!(mode(&home.join(".local/state")), 0o755);
            assert_eq!(mode(&memory), 0o700);
            names(&memory).len()
        };
        // Fresh from systemd-tmpfiles.
        fs::create_dir(&home).unwrap();
        assert_eq!(clean(), 0);
        // Used, then taken over.
        fs::write(&last, "user=alice\n").unwrap();
        fs::write(memory.join(".last.tmp"), "").unwrap();
        let units = home.join(".config/systemd/user/default.target.wants");
        fs::create_dir_all(&units).unwrap();
        symlink("../x.service", units.join("x.service")).unwrap();
        fs::write(home.join(".profile"), "x").unwrap();
        assert_eq!(clean(), 1);
        assert_eq!(fs::read(&last).unwrap(), b"user=alice\n");
        // Links in place of each step lead nowhere.
        let outside = root.join("outside");
        let kept = outside.join("state/sash-greeter/precious");
        for step in [".local", ".local/state", ".local/state/sash-greeter"] {
            fs::create_dir_all(kept.parent().unwrap()).unwrap();
            fs::write(&kept, "x").unwrap();
            fs::remove_dir_all(home.join(step)).unwrap();
            symlink(&outside, home.join(step)).unwrap();
            assert_eq!(clean(), 0, "{step}");
            assert!(kept.exists(), "{step}");
        }
        symlink(&kept, &last).unwrap();
        assert_eq!(clean(), 0);
        assert!(kept.exists());
        // A way that others could write is made anew.
        fs::set_permissions(home.join(".local"), fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(clean(), 0);
        // The home itself is never a link.
        fs::remove_dir_all(&home).unwrap();
        symlink(&outside, &home).unwrap();
        assert!(clean_home(&home, &ids).is_err());
        assert!(kept.exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
