// SPDX-License-Identifier: Apache-2.0

//! Real Sash programs in tests, sealed off from the computer the tests run on. Leaving
//! variables out is not enough: on 2026-12-24 the real sash-shell of these tests had
//! replaced the login screen's picture of the person who ran them, at a fixed path. So
//! whatever program is built, it gets a view of its own (user, mount and network
//! namespaces, no rights needed): everything is read-only but its scratch folder, /run
//! (buses, sound, polkit) is empty, /dev has no hardware, /var/lib/sash is a scratch one,
//! and there is no network. When that cannot be made, the program is not started.

use std::{
    ffi::{CStr, CString},
    io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use nix::libc;

use super::{harness::Harness, trust::Scratch};

/// The devices that are no hardware.
const DEVICES: [&str; 4] = ["null", "zero", "random", "urandom"];
/// What Sash's programs keep for each other at a fixed place.
const SHARED: &str = "/var/lib/sash";

/// sash-shell as built now, sealed in `dir`.
pub(super) fn shell(dir: &Scratch, harness: &Harness) -> Command {
    sealed(&shell_binary(), dir, harness)
}

/// As `shell`, from a copy that is returned too.
pub(super) fn shell_copy(dir: &Scratch, harness: &Harness) -> (Command, PathBuf) {
    let bin = dir.file("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let program = bin.join("sash-shell");
    std::fs::copy(shell_binary(), &program).expect("copy the shell");
    (sealed(&program, dir, harness), program)
}

/// What the program wrote to /var/lib/sash.
pub(super) fn shared(dir: &Scratch) -> PathBuf {
    dir.file("var")
}

/// `program` with an environment made here, in a view where only `dir` can be written.
pub(super) fn sealed(program: &Path, dir: &Scratch, harness: &Harness) -> Command {
    seal(program, dir, harness, false)
}

/// The Terminal's window with a fixed shell (sash-terminal/examples/measured.rs), sealed in
/// `dir`, where it can make terminals of its own; the computer's are not there.
pub(super) fn terminal(dir: &Scratch, harness: &Harness) -> Command {
    let built = built("sash-terminal", "--example", "measured");
    seal(&built, dir, harness, true)
}

/// The window of all of sash-ui's parts (sash-ui/examples/components), sealed in `dir`.
#[cfg(debug_assertions)]
pub(super) fn parts(dir: &Scratch, harness: &Harness) -> Command {
    sealed(&built("sash-ui", "--example", "components"), dir, harness)
}

/// One of Sash's apps as built now, sealed in `dir`.
#[cfg(debug_assertions)]
pub(super) fn app(name: &str, dir: &Scratch, harness: &Harness) -> Command {
    sealed(&built(name, "--bin", name), dir, harness)
}

fn seal(program: &Path, dir: &Scratch, harness: &Harness, terminals: bool) -> Command {
    for made in ["home", "run", "empty", "var/greeter", "dev/shm"] {
        std::fs::create_dir_all(dir.file(made)).expect("a scratch folder");
    }
    let socket = &harness.server.socket_name;
    let run = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"));
    let mut view = View::new(dir, &run.join(socket), &dir.file("run").join(socket));
    if terminals {
        std::fs::create_dir_all(dir.file("dev/pts")).expect("a scratch folder");
        std::os::unix::fs::symlink("pts/ptmx", dir.file("dev/ptmx")).expect("a link");
        view.terminals = true;
    }
    let no_bus = format!("unix:path={}", dir.file("no-bus").display());
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("HOME", dir.file("home"))
        .env("XDG_CONFIG_HOME", dir.file("config"))
        .env("XDG_CONFIG_DIRS", dir.file("no-config"))
        .env("XDG_DATA_HOME", dir.file("no-data-home"))
        .env("XDG_DATA_DIRS", dir.file("no-data"))
        .env("XDG_RUNTIME_DIR", dir.file("run"))
        .env("PATH", "/usr/bin:/bin")
        .env("DBUS_SESSION_BUS_ADDRESS", &no_bus)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &no_bus)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `enter` only makes system calls, with what was prepared before the fork.
    unsafe { command.pre_exec(move || view.enter()) };
    command
}

/// All of a program's view, prepared: nothing is allocated between fork and exec.
struct View {
    scratch: CString,
    /// What lies where, in this order.
    binds: Vec<(CString, CString)>,
    shared: Option<CString>,
    /// With terminals of its own.
    terminals: bool,
    uid_map: String,
    gid_map: String,
}

impl View {
    fn new(dir: &Scratch, socket: &Path, seen_as: &Path) -> Self {
        let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).expect("a path");
        // A file is laid over a file.
        let over = |from: PathBuf, to: PathBuf| {
            std::fs::write(&to, "").expect("a scratch file");
            (c(&from), c(&to))
        };
        let mut binds = vec![over(socket.into(), seen_as.into())];
        for name in DEVICES {
            binds.push(over(
                Path::new("/dev").join(name),
                dir.file("dev").join(name),
            ));
        }
        binds.push((c(&dir.file("dev")), c(Path::new("/dev"))));
        binds.push((c(&dir.file("empty")), c(Path::new("/run"))));
        let shared = Path::new(SHARED).is_dir().then(|| c(Path::new(SHARED)));
        if let Some(shared) = &shared {
            binds.push((c(&dir.file("var")), shared.clone()));
        }
        // SAFETY: these always succeed.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        Self {
            scratch: c(&dir.file("")),
            binds,
            shared,
            terminals: false,
            uid_map: format!("{uid} {uid} 1"),
            gid_map: format!("{gid} {gid} 1"),
        }
    }

    /// In the new process, which has one thread.
    fn enter(&self) -> io::Result<()> {
        // SAFETY: a plain system call.
        done(unsafe {
            libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS | libc::CLONE_NEWNET)
        })?;
        write(c"/proc/self/setgroups", b"deny")?;
        write(c"/proc/self/uid_map", self.uid_map.as_bytes())?;
        write(c"/proc/self/gid_map", self.gid_map.as_bytes())?;
        // Nothing done here reaches the computer's own view.
        mount(None, c"/", libc::MS_REC | libc::MS_PRIVATE)?;
        // The scratch folder is a mount of its own, so it can stay writable.
        mount(Some(&self.scratch), &self.scratch, libc::MS_BIND)?;
        for (from, to) in &self.binds {
            mount(Some(from), to, libc::MS_BIND | libc::MS_REC)?;
        }
        if self.terminals {
            let kind = c"devpts".as_ptr();
            let how = c"newinstance,ptmxmode=0666,mode=0620".as_ptr().cast();
            // SAFETY: every string ends with a zero.
            done(unsafe { libc::mount(kind, c"/dev/pts".as_ptr(), kind, 0, how) })?;
        }
        read_only(c"/", true, libc::AT_RECURSIVE)?;
        read_only(&self.scratch, false, 0)?;
        if let Some(shared) = &self.shared {
            read_only(shared, false, 0)?;
        }
        Ok(())
    }
}

fn done(result: libc::c_int) -> io::Result<()> {
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn write(path: &CStr, bytes: &[u8]) -> io::Result<()> {
    // SAFETY: `path` ends with a zero, and `bytes` is as long as said.
    unsafe {
        let fd = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
        done(fd)?;
        let wrote = libc::write(fd, bytes.as_ptr().cast(), bytes.len());
        let result = done(wrote as libc::c_int);
        libc::close(fd);
        result
    }
}

fn mount(from: Option<&CStr>, to: &CStr, flags: libc::c_ulong) -> io::Result<()> {
    let from = from.map_or(std::ptr::null(), CStr::as_ptr);
    // SAFETY: both end with a zero or are null, which mount(2) takes here.
    done(unsafe { libc::mount(from, to.as_ptr(), std::ptr::null(), flags, std::ptr::null()) })
}

fn read_only(path: &CStr, on: bool, flags: libc::c_int) -> io::Result<()> {
    let bit = libc::MOUNT_ATTR_RDONLY;
    let attr = libc::mount_attr {
        attr_set: if on { bit } else { 0 },
        attr_clr: if on { 0 } else { bit },
        propagation: 0,
        userns_fd: 0,
    };
    // SAFETY: mount_setattr(2) reads `attr`, of the size given.
    let result = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            libc::AT_FDCWD,
            path.as_ptr(),
            flags,
            &raw const attr,
            size_of::<libc::mount_attr>(),
        )
    };
    done(result as libc::c_int)
}

/// The executable cargo's JSON messages report for the binary target `name`.
fn built_executable(messages: &str, name: &str) -> Option<std::path::PathBuf> {
    let target = format!("\"name\":\"{name}\"");
    let line = messages
        .lines()
        .rfind(|l| l.contains("\"reason\":\"compiler-artifact\"") && l.contains(&target))?;
    let start = line.find("\"executable\":\"")? + "\"executable\":\"".len();
    let mut path = String::new();
    let mut chars = line[start..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(path.into()),
            '\\' => path.push(chars.next()?),
            c => path.push(c),
        }
    }
    None
}

fn shell_binary() -> PathBuf {
    built("sash-shell", "--bin", "sash-shell")
}

/// A program for this profile, built now; cargo says where it put it (the directory layout
/// differs between cargo versions).
fn built(package: &str, kind: &str, name: &str) -> PathBuf {
    let release = !cfg!(debug_assertions);
    let mut build = Command::new(env!("CARGO"));
    build
        .args([
            "build",
            "-q",
            "-p",
            package,
            kind,
            name,
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.toml"));
    if release {
        build.arg("--release");
    }
    let output = build.output().expect("cargo build");
    assert!(output.status.success(), "{name} builds");
    let program = built_executable(&String::from_utf8_lossy(&output.stdout), name)
        .expect("cargo reports the executable");
    assert!(program.exists(), "{program:?}");
    program
}

/// What a sealed program finds, asked of a shell script in the same view.
#[test]
fn a_sealed_program_reaches_nothing_real() {
    let dir = Scratch::new();
    let harness = super::trust::process_harness();
    let real_run = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
    let real_home = std::env::var("HOME").expect("HOME");
    let mut command = sealed(Path::new("/bin/sh"), &dir, &harness);
    // Only looks at the real places; `-w` asks the kernel, and writes nothing.
    let script = r#"
        mine=/sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)
        for place in "$REAL_HOME" "$REAL_RUN" /tmp /var/tmp /var/lib/sash "$HOME" \
            /sys/fs/cgroup "$mine" "$mine/cgroup.procs" "$mine/memory.high"; do
            if [ -w "$place" ]; then echo "written $place"; fi
        done
        echo "run $(ls -A /run | wc -l)"
        echo "dev $(ls -A /dev | tr '\n' ' ')"
        echo "net $(tail -n +3 /proc/net/dev | cut -d: -f1 | tr -d ' ')"
        echo "abstract $(grep -c ' @' /proc/net/unix)"
        [ -S "$XDG_RUNTIME_DIR/$SOCKET" ] && echo "the test's socket"
        echo mine > /var/lib/sash/note 2>/dev/null
    "#;
    let output = command
        .args(["-c", script])
        .env("REAL_HOME", &real_home)
        .env("REAL_RUN", &real_run)
        .env("SOCKET", &harness.server.socket_name)
        .stdout(Stdio::piped())
        .output()
        .expect("a sealed program");
    let shared_there = Path::new(SHARED).is_dir();
    let mut expected = Vec::new();
    if shared_there {
        expected.push(format!("written {SHARED}"));
    }
    expected.extend([
        format!("written {}", dir.file("home").display()),
        "run 0".into(),
        "dev null random shm urandom zero ".into(),
        "net lo".into(),
        "abstract 0".into(),
        "the test's socket".into(),
    ]);
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(text.lines().collect::<Vec<_>>(), expected);
    assert_eq!(shared(&dir).join("note").exists(), shared_there);
    assert!(!Path::new(SHARED).join("note").exists());
}

/// The mistake of 2026-12-24 again, on purpose: a shell that shares its look with the
/// login screen (here told that it runs the session; before, every one did). It shares
/// into the scratch folder, and the real one stays as it was.
#[test]
fn a_shell_that_shares_does_not_reach_the_real_folder() {
    use std::os::unix::fs::MetadataExt;
    if !Path::new(SHARED).is_dir() {
        // Nothing is there to be reached, nor can a sealed program make it.
        eprintln!("skipped: no {SHARED} on this computer");
        return;
    }
    let dir = Scratch::new();
    let mut harness = super::trust::process_harness();
    // SAFETY: always succeeds.
    let uid = unsafe { libc::getuid() }.to_string();
    let real = || {
        let folder = Path::new(SHARED).join("greeter").join(&uid);
        let mut all: Vec<_> = std::fs::read_dir(&folder)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        all.push(folder);
        all.sort();
        all.into_iter()
            .map(|p| {
                let m = std::fs::metadata(&p).ok();
                (p, m.map(|m| (m.ino(), m.len(), m.ctime(), m.ctime_nsec())))
            })
            .collect::<Vec<_>>()
    };
    let before = real();
    let mut command = shell(&dir, &harness);
    command.env("SASH_OWN_SESSION", "1");
    let pid = harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Shell)
        .expect("spawn the shell");
    let look = shared(&dir).join("greeter").join(&uid).join("look");
    harness.run_until("the shell's shared look", |_| look.exists());
    // Only what sash-wm recorded starting is killed: the shell's pid.
    let _ = nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid as i32),
        nix::sys::signal::Signal::SIGTERM,
    );
    assert!(real() == before, "the real folder changed");
}

/// "Keep the desktop smooth" in the real shell, told that it runs the session: it starts its
/// holder, and no systemd answers either of them here, so sash-wm hears that nothing should
/// wait. The apps' group of whoever runs the tests is not made, and the holder goes with
/// the shell.
#[test]
fn a_shell_that_keeps_memory_does_not_reach_the_real_systemd() {
    let dir = Scratch::new();
    let mut harness = super::trust::process_harness();
    // SAFETY: always succeeds.
    let uid = unsafe { libc::getuid() };
    let real = || {
        Path::new(&format!(
            "/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/sashapps.slice"
        ))
        .exists()
    };
    let before = real();
    let mut command = shell(&dir, &harness);
    command.env("SASH_OWN_SESSION", "1");
    let pid = harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Shell)
        .expect("spawn the shell");
    let run = dir.file("run").display().to_string();
    // This test's holders alone: they have its scratch folder.
    let holders = || {
        let has = |text: std::io::Result<Vec<u8>>, what: &str| {
            text.is_ok_and(|t| t.windows(what.len()).any(|w| w == what.as_bytes()))
        };
        std::fs::read_dir("/proc")
            .expect("/proc")
            .flatten()
            .map(|p| p.path())
            .filter(|p| {
                has(std::fs::read(p.join("cmdline")), "--hold-reserve")
                    && has(std::fs::read(p.join("environ")), &run)
            })
            .count()
    };
    harness.run_until("the holder runs and nothing answers it", |h| {
        h.server.state.apps_apart() == Some(std::time::Duration::ZERO) && holders() == 1
    });
    // Only what sash-wm recorded starting is killed: the shell's pid.
    let _ = nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid as i32),
        nix::sys::signal::Signal::SIGTERM,
    );
    harness.run_until("no holder is left", |_| holders() == 0);
    assert!(real() == before, "the real apps' group");
}
