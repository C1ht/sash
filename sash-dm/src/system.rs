// SPDX-License-Identifier: Apache-2.0

//! The real [`System`]: libpam, the user switch and the session's process
//! (credentials(7), pam_open_session(3), setsid(2)). Runs as root in a worker process.

use std::{
    cell::RefCell,
    ffi::OsStr,
    fs,
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use nix::{
    errno::Errno,
    fcntl::{FcntlArg, FdFlag, fcntl},
    sys::{
        prctl,
        resource::{Resource, getrlimit, setrlimit},
        signal::{self, SaFlags, SigAction, SigHandler, SigSet, SigmaskHow, Signal},
    },
    unistd::{self, Gid, Pid, Uid},
};

use crate::{
    accounts::Account,
    cleanup,
    pam::{self, Talk, Transaction},
    worker::{Launch, System, Wake},
};

/// journald's stream socket (systemd-journald.service(8)).
const JOURNAL: &str = "/run/systemd/journal/stdout";

pub struct Machine {
    pam: Option<Transaction>,
    child: Option<Child>,
    /// sash-dm itself.
    parent: Pid,
}

impl Machine {
    pub fn new() -> Self {
        Self {
            pam: None,
            child: None,
            parent: unistd::getppid(),
        }
    }

    /// Has the kernel tell this process to end when sash-dm goes. host.rs asked for it
    /// already, but a PAM module that changed user for a moment cleared it (prctl(2)).
    /// The same change can make the process dumpable again (fs.suid_dumpable), so that is
    /// taken back as well: PAM still holds the password.
    fn follow_parent(&self) {
        let _ = prctl::set_dumpable(false);
        let _ = prctl::set_pdeathsig(Signal::SIGTERM);
        if unistd::getppid() != self.parent {
            let _ = signal::raise(Signal::SIGTERM);
        }
    }

    fn pam(&mut self, f: impl FnOnce(&mut Transaction) -> i32) -> i32 {
        self.pam.as_mut().map_or(pam::SYSTEM_ERR, f)
    }
}

/// The signals `wait` waits for.
fn held() -> SigSet {
    [Signal::SIGTERM, Signal::SIGCHLD].into_iter().collect()
}

/// A request to end that came while the signals were not held.
static ASKED: AtomicBool = AtomicBool::new(false);

extern "C" fn note_term(_: libc::c_int) {
    ASKED.store(true, Ordering::SeqCst);
}

/// From here on SIGTERM is noted for `wait` instead of ending the process. A handler, not
/// a blocked signal: what PAM's modules start (a keyring's daemon) inherits blocked ones
/// and could then not be asked to end; a handler goes with their exec.
fn note_requests_to_end() -> nix::Result<()> {
    let action = SigAction::new(
        SigHandler::Handler(note_term),
        SaFlags::SA_RESTART,
        SigSet::empty(),
    );
    // SAFETY: the handler only stores to an atomic.
    unsafe { signal::sigaction(Signal::SIGTERM, &action) }?;
    Ok(())
}

/// Holds the signals back for `wait`, or lets them through while PAM's modules run.
fn hold(on: bool) -> nix::Result<()> {
    let how = if on {
        SigmaskHow::SIG_BLOCK
    } else {
        SigmaskHow::SIG_UNBLOCK
    };
    signal::sigprocmask(how, Some(&held()), None)
}

impl System for Machine {
    fn account(&mut self, name: &str) -> Option<Account> {
        Account::find(name)
    }

    fn inherited(&self) -> Vec<(String, String)> {
        // Again only what `passes`: a PAM module may have put something in the
        // process's own environment.
        std::env::vars_os()
            .filter(|(k, _)| passes(k))
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect()
    }

    fn start(
        &mut self,
        service: &str,
        user: &str,
        tty: &str,
        talk: Rc<RefCell<dyn Talk>>,
    ) -> Result<(), i32> {
        self.pam = Some(Transaction::start(service, user, tty, talk)?);
        Ok(())
    }

    fn authenticate(&mut self) -> i32 {
        self.pam(Transaction::authenticate)
    }

    fn check_account(&mut self) -> i32 {
        self.pam(Transaction::account)
    }

    fn change_expired(&mut self) -> i32 {
        self.pam(Transaction::change_expired)
    }

    fn pam_user(&mut self) -> Option<String> {
        self.pam.as_ref()?.user()
    }

    fn set_tty(&mut self, tty: &str) -> i32 {
        self.pam(|p| p.set_tty(tty))
    }

    fn put_env(&mut self, name: &str, value: &str) -> i32 {
        self.pam(|p| p.put_env(name, value))
    }

    fn pam_env(&mut self) -> Vec<(String, String)> {
        self.pam.as_mut().map(Transaction::env).unwrap_or_default()
    }

    fn prepare(&mut self, core: u64) -> io::Result<()> {
        // This process still cannot dump core: it is not dumpable (main.rs).
        let (_, hard) = getrlimit(Resource::RLIMIT_CORE)?;
        setrlimit(Resource::RLIMIT_CORE, core.min(hard), hard)?;
        note_requests_to_end()?;
        self.follow_parent();
        Ok(())
    }

    fn groups(&mut self, account: &Account) -> io::Result<()> {
        // Before pam_setcred, which may add to them (pam_group). The program inherits
        // them; this process's uid stays root.
        let name = account.c_name().ok_or(io::ErrorKind::InvalidInput)?;
        Ok(unistd::initgroups(&name, Gid::from_raw(account.gid))?)
    }

    fn establish(&mut self) -> i32 {
        self.pam(Transaction::establish)
    }

    fn open(&mut self) -> i32 {
        self.pam(Transaction::open)
    }

    fn close(&mut self) -> i32 {
        let _ = hold(false);
        self.pam(Transaction::close)
    }

    fn delete(&mut self) -> i32 {
        self.pam(Transaction::delete)
    }

    fn end(&mut self) {
        self.pam = None;
    }

    fn trusted(&self, program: &str) -> bool {
        trusted(program)
    }

    fn spawn(&mut self, launch: Launch) -> io::Result<()> {
        hold(true)?;
        self.child = Some(spawn(launch, Path::new(JOURNAL))?);
        // Again: PAM's session modules ran since `prepare`.
        self.follow_parent();
        Ok(())
    }

    fn wait(&mut self, at_most: Option<Duration>) -> Wake {
        let end = at_most.map(|d| Instant::now() + d);
        loop {
            let Some(child) = &mut self.child else {
                return Wake::Ended(false);
            };
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.child = None;
                    return Wake::Ended(status.success());
                }
                Ok(None) => {}
                Err(_) => return Wake::Ended(false),
            }
            // Held since the start of the program, so none can come after this look.
            if ASKED.swap(false, Ordering::SeqCst) {
                return Wake::Terminate;
            }
            let left = end.map(|e| e.saturating_duration_since(Instant::now()));
            match next_signal(left) {
                Some(libc::SIGTERM) => return Wake::Terminate,
                // SIGCHLD, or an interruption: look again.
                Some(_) => {}
                None => return Wake::Timeout,
            }
        }
    }

    fn clean(&mut self, account: &Account) {
        cleanup::run(account);
    }

    fn stop(&mut self, kill: bool) {
        if let Some(child) = &self.child {
            // Not reaped yet, so the number is still this child's.
            let signal = if kill {
                Signal::SIGKILL
            } else {
                Signal::SIGTERM
            };
            let _ = signal::kill(Pid::from_raw(child.id() as i32), signal);
        }
    }

    fn sweep(&mut self) {
        let scope = fs::read_to_string("/proc/self/cgroup")
            .ok()
            .and_then(|t| session_scope(&t));
        let Some(scope) = scope else {
            return;
        };
        let list = Path::new("/sys/fs/cgroup").join(scope).join("cgroup.procs");
        let me = std::process::id() as i32;
        // A few rounds, for what was starting something as it was killed.
        for _ in 0..20 {
            let pids = fs::read_to_string(&list).unwrap_or_default();
            let others: Vec<i32> = pids
                .lines()
                .filter_map(|p| p.parse().ok())
                .filter(|p| *p > 1 && *p != me)
                .collect();
            if others.is_empty() {
                return;
            }
            for pid in others {
                let _ = signal::kill(Pid::from_raw(pid), Signal::SIGKILL);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Whether `program` is there, and root's alone to write.
pub fn trusted(program: &str) -> bool {
    fs::symlink_metadata(program)
        .is_ok_and(|m| m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0)
}

fn scope_of(pid: u32) -> Option<String> {
    session_scope(&fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?)
}

/// The one program `worker` (a child of this process, not waited for yet) started, if its
/// login session holds nothing but those two: for the login screen, that sash-greeter is
/// gone and only sash-wm is left. Whatever else there is gets killed, and the next look
/// tells. Asked of the kernel, never of the login screen. None when it cannot be told.
pub fn stays(worker: u32) -> Option<u32> {
    let scope = scope_of(worker)?;
    let list = Path::new("/sys/fs/cgroup")
        .join(&scope)
        .join("cgroup.procs");
    let list = fs::read_to_string(list).unwrap_or_default();
    let parent = |pid| parent(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?);
    let (child, others) = others(&list, worker, parent)?;
    for pid in &others {
        cleanup::kill_if(*pid as i32, || scope_of(*pid).as_ref() == Some(&scope));
    }
    others.is_empty().then_some(child)
}

/// `worker`'s one child in `list` and what `list` (a cgroup.procs) holds besides `worker` and its one child. None when it
/// does not hold exactly those two.
fn others(list: &str, worker: u32, parent: impl Fn(u32) -> Option<u32>) -> Option<(u32, Vec<u32>)> {
    // 0 would be a process this one cannot name.
    let pids: Option<Vec<u32>> = list
        .lines()
        .map(|l| l.parse().ok().filter(|p| *p > 0))
        .collect();
    let mut pids = pids?;
    // The kernel may list one twice.
    pids.sort_unstable();
    pids.dedup();
    let before = pids.len();
    pids.retain(|p| *p != worker);
    if pids.len() == before {
        return None;
    }
    let (children, others): (Vec<u32>, Vec<u32>) =
        pids.into_iter().partition(|p| parent(*p) == Some(worker));
    match children[..] {
        [child] => Some((child, others)),
        _ => None,
    }
}

/// The parent in /proc/<pid>/stat's text. The name before it may hold anything, a ')' too.
fn parent(stat: &str) -> Option<u32> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// The next held signal, waiting at most `left` (None: for ever). None: time ran out.
fn next_signal(left: Option<Duration>) -> Option<i32> {
    let set = held();
    let time = left.map(|d| libc::timespec {
        tv_sec: d.as_secs() as libc::time_t,
        tv_nsec: d.subsec_nanos() as libc::c_long,
    });
    let time = time.as_ref().map_or(std::ptr::null(), |t| &raw const *t);
    // SAFETY: a valid set; a null info pointer is allowed; `time` is null or points to a
    // timespec that lives past the call.
    let got = unsafe { libc::sigtimedwait(set.as_ref(), std::ptr::null_mut(), time) };
    if got > 0 {
        return Some(got);
    }
    // Interrupted is not a timeout: the caller looks again.
    (Errno::last() != Errno::EAGAIN).then_some(0)
}

/// The logind session scope in /proc/<pid>/cgroup's text (cgroup v2), without the leading
/// '/': only a "session-*.scope" under user.slice, so never a service or the root.
pub fn session_scope(text: &str) -> Option<String> {
    let path = text.lines().find_map(|l| l.strip_prefix("0::/"))?;
    let plain = path.split('/').all(|p| !p.is_empty() && p != "..");
    let last = path.rsplit('/').next()?;
    (path.starts_with("user.slice/")
        && plain
        && last.starts_with("session-")
        && last.ends_with(".scope"))
    .then(|| path.to_owned())
}

/// Starts `launch` as its account: a session of its own, the account's ids for good, its
/// home, a journal stream of its own, and no descriptor but the standard ones and the one
/// it is meant to have. It has no controlling terminal and needs none: a Wayland
/// compositor gets its display, its input and its terminal's switches from logind, by the
/// session PAM opened.
fn spawn(launch: Launch, journal: &Path) -> io::Result<Child> {
    let Launch {
        argv,
        env,
        account,
        keep,
    } = launch;
    if account.uid == 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some((name, fd)) = &keep {
        command.env(name, fd.as_raw_fd().to_string());
    }
    let me = unistd::getpid();
    let (uid, gid) = (Uid::from_raw(account.uid), Gid::from_raw(account.gid));
    let journal = journal.to_owned();
    let setup = move || -> io::Result<()> {
        // Signals as a new program expects them.
        for s in Signal::iterator().filter(|s| !matches!(s, Signal::SIGKILL | Signal::SIGSTOP)) {
            // SAFETY: the default action, no handler of ours.
            unsafe { signal::signal(s, SigHandler::SigDfl) }?;
        }
        signal::sigprocmask(SigmaskHow::SIG_SETMASK, Some(&SigSet::empty()), None)?;
        unistd::setsid()?;
        become_user(uid, gid)?;
        // From here on with the user's rights only.
        if let Ok(stream) = journal_stream(&journal) {
            unistd::dup2_stdout(&stream)?;
            unistd::dup2_stderr(&stream)?;
        }
        if unistd::chdir(&account.home).is_err() {
            unistd::chdir("/")?;
        }
        // SAFETY: marks every descriptor from 3 up close-on-exec; closes none now (the
        // one std reports errors on is among them).
        let r = unsafe { libc::close_range(3, u32::MAX, libc::CLOSE_RANGE_CLOEXEC as i32) };
        Errno::result(r)?;
        if let Some((_, fd)) = &keep {
            fcntl(fd, FcntlArg::F_SETFD(FdFlag::empty()))?;
        }
        // The program ends with its worker (set after the change of user, which clears it).
        prctl::set_pdeathsig(Signal::SIGTERM)?;
        if unistd::getppid() != me {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    };
    // SAFETY: the worker starts no thread, so nothing can hold a lock (the allocator's)
    // across the fork; the closure makes system calls and a few short allocations.
    unsafe { command.pre_exec(setup) };
    command.spawn()
}

/// Becomes the user for good, and checks that there is no way back.
fn become_user(uid: Uid, gid: Gid) -> io::Result<()> {
    if uid.is_root() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    unistd::setresgid(gid, gid, gid)?;
    unistd::setresuid(uid, uid, uid)?;
    let (u, g) = (unistd::getresuid()?, unistd::getresgid()?);
    let all = [u.real, u.effective, u.saved].iter().all(|i| *i == uid)
        && [g.real, g.effective, g.saved].iter().all(|i| *i == gid);
    let root = Uid::from_raw(0);
    let back = unistd::setuid(root).is_ok() || unistd::seteuid(root).is_ok();
    if !all || back {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

/// A journal stream opened with the user's own rights: journald notes who connected, so
/// a session's lines are the user's and cannot pass for sash-dm's.
fn journal_stream(path: &Path) -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(path)?;
    // Name, unit, priority (info), level prefixes, and no forwarding.
    stream.write_all(b"sash-dm-session\n\n6\n1\n0\n0\n0\n")?;
    Ok(stream)
}

/// Whether `name` is a variable that goes on to workers and what they start.
pub fn passes(name: &OsStr) -> bool {
    let name = name.as_bytes();
    name == b"LANG"
        || name == b"LANGUAGE"
        || name.starts_with(b"LC_")
        || name.starts_with(b"XKB_DEFAULT_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::person;
    use sash_dm::FD_VARIABLE;
    use std::{
        io::Read,
        os::{fd::OwnedFd, unix::net::UnixListener},
    };

    #[test]
    fn only_a_login_sessions_scope() {
        assert_eq!(
            session_scope("0::/user.slice/user-970.slice/session-c1.scope\n").as_deref(),
            Some("user.slice/user-970.slice/session-c1.scope")
        );
        for no in [
            "0::/\n",
            "0::/system.slice/sash-dm.service\n",
            "0::/system.slice/session-c1.scope\n",
            "0::/user.slice/user-970.slice/user@970.service/app.slice\n",
            "0::/user.slice/../session-1.scope\n",
            "1:name=systemd:/user.slice/session-1.scope\n",
            "",
        ] {
            assert_eq!(session_scope(no), None, "{no}");
        }
    }

    /// sash-greeter is a child of sash-wm, so while it runs (or anything else does) the
    /// worker is not alone with its program.
    #[test]
    fn alone_with_its_program() {
        let parents = |pid| match pid {
            20 | 21 => Some(10),
            30 => Some(20),
            // Its parent died: it was given to another process.
            40 => Some(1),
            _ => None,
        };
        let others = |list| others(list, 10, parents);
        assert_eq!(others("10\n20\n"), Some((20, vec![])));
        assert_eq!(others("20\n10\n20\n"), Some((20, vec![])), "listed twice");
        assert_eq!(others("10\n20\n30\n40\n50\n"), Some((20, vec![30, 40, 50])));
        for no in [
            "",
            "10\n",
            "20\n",
            "10\n20\n21\n",
            "10\n30\n",
            "10\n20\n0\n",
            "10\n20\nx\n",
        ] {
            assert_eq!(others(no), None, "{no:?}");
        }
        assert_eq!(parent("5 (a) 1 2) S 10 5 5 0"), Some(10));
        assert_eq!(parent("5 (a"), None);
        assert_eq!(stays(u32::MAX), None, "nobody");
    }

    /// The real start, as the tests' own user (no rights are needed or used; the journal is a socket of the test's): the program sees exactly
    /// its environment, the kept descriptor, its home, and its own session.
    #[test]
    fn a_started_program_inherits_only_what_it_should() {
        let me = unistd::getuid();
        if me.is_root() {
            eprintln!("skipped: not as root");
            return;
        }
        let dir = std::env::temp_dir().join(format!("sash-dm-spawn-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let journal = dir.join("journal");
        let listener = UnixListener::bind(&journal).unwrap();
        let (keep, _other) = sash_dm::pair().unwrap();
        // One that must not be inherited, though it is not close-on-exec.
        let stray = fs::File::open("/dev/null").unwrap();
        fcntl(&stray, FcntlArg::F_SETFD(FdFlag::empty())).unwrap();
        let mut account = person("alice", me.as_raw(), "/bin/sh");
        account.gid = unistd::getgid().as_raw();
        account.home = dir.clone();
        let number = keep.as_raw_fd();
        let script = format!(
            "for n in {number} {}; do [ -e /proc/self/fd/$n ] && echo open $n; done; env; pwd; \
             read -r pid x y z g sid tty rest < /proc/self/stat; echo ids $pid $sid $tty; kill -TERM $$",
            stray.as_raw_fd()
        );
        let launch = Launch {
            argv: vec!["/bin/sh".into(), "-c".into(), script],
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
            account,
            keep: Some((FD_VARIABLE, OwnedFd::from(keep))),
        };
        let mut child = spawn(launch, &journal).unwrap();
        let mut text = String::new();
        let mut stream = listener.accept().unwrap().0;
        stream.read_to_string(&mut text).unwrap();
        let status = child.wait().unwrap();
        assert!(
            !status.success(),
            "SIGTERM ends it: no signal is blocked or ignored"
        );
        assert!(
            text.starts_with("sash-dm-session\n\n6\n1\n0\n0\n0\n"),
            "{text}"
        );
        let has = |line: &str| text.lines().any(|l| l == line);
        assert!(has(&format!("open {number}")), "{text}");
        assert!(!has(&format!("open {}", stray.as_raw_fd())), "{text}");
        assert!(has(&format!("{FD_VARIABLE}={number}")));
        assert!(!text.contains("CARGO"), "nothing of this environment");
        assert!(has(dir.to_str().unwrap()), "at home");
        let ids = text.lines().find_map(|l| l.strip_prefix("ids ")).unwrap();
        let ids: Vec<&str> = ids.split(' ').collect();
        assert_eq!(ids[0], ids[1], "its own session");
        assert_eq!(ids[2], "0", "no controlling terminal");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// What a PAM module starts can be asked to end: nothing is blocked while modules run.
    /// A request to end in that time is not lost, and one during the wait is seen.
    #[test]
    fn requests_to_end_wait_for_the_wait() {
        let blocked = || {
            let now = SigSet::thread_get_mask().unwrap();
            now.contains(Signal::SIGTERM) || now.contains(Signal::SIGCHLD)
        };
        note_requests_to_end().unwrap();
        assert!(!blocked(), "while the modules run");
        signal::raise(Signal::SIGTERM).unwrap();
        let mut machine = Machine::new();
        hold(true).unwrap();
        machine.child = Some(Command::new("/bin/sleep").arg("60").spawn().unwrap());
        assert_eq!(machine.wait(None), Wake::Terminate, "from before");
        signal::raise(Signal::SIGTERM).unwrap();
        assert_eq!(machine.wait(None), Wake::Terminate, "from now");
        assert_eq!(
            machine.wait(Some(Duration::from_millis(5))),
            Wake::Timeout,
            "each once"
        );
        machine.stop(true);
        // In short steps: with the tests' other threads, its SIGCHLD may go to one of them.
        let mut wake = Wake::Timeout;
        while wake == Wake::Timeout {
            wake = machine.wait(Some(Duration::from_millis(5)));
        }
        assert_eq!(wake, Wake::Ended(false));
        machine.close();
        assert!(!blocked(), "nor while they close");
    }

    /// A module that changed the ids left the process dumpable (fs.suid_dumpable).
    #[test]
    fn not_dumpable_again_after_the_modules() {
        prctl::set_dumpable(true).unwrap();
        Machine::new().follow_parent();
        assert!(!prctl::get_dumpable().unwrap());
        // As the other tests expect it.
        prctl::set_dumpable(true).unwrap();
        prctl::set_pdeathsig(None).unwrap();
    }

    #[test]
    fn never_as_root() {
        let launch = Launch {
            argv: vec!["/bin/true".into()],
            env: Vec::new(),
            account: person("root", 0, "/bin/sh"),
            keep: None,
        };
        assert!(spawn(launch, Path::new("/nonexistent")).is_err());
        assert!(become_user(Uid::from_raw(0), Gid::from_raw(0)).is_err());
    }

    #[test]
    fn what_goes_on_to_workers() {
        for (name, yes) in [
            ("LANG", true),
            ("LC_TIME", true),
            ("XKB_DEFAULT_LAYOUT", true),
            ("LD_PRELOAD", false),
            ("INVOCATION_ID", false),
            ("PATH", false),
        ] {
            assert_eq!(passes(OsStr::new(name)), yes, "{name}");
        }
    }
}
