// SPDX-License-Identifier: Apache-2.0

//! A shell in a terminal of its own. Never the user's: always /bin/sh with a fixed script,
//! in a scratch folder, with an environment written here.

use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use super::*;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("sash-terminal-sh-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SIZE: Size = Size {
    columns: 80,
    lines: 24,
    width: 640,
    height: 408,
};

fn spec(dir: &Scratch, script: &str) -> Spec {
    let vars = [("PATH", "/usr/bin:/bin"), ("HOME", dir.0.to_str().unwrap())];
    let vars = vars.map(|(k, v)| (k.into(), v.into())).to_vec();
    Spec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: environment(vars, Path::new("/bin/sh")),
        folder: dir.0.clone(),
        cores: None,
    }
}

fn start(dir: &Scratch, script: &str) -> Shell {
    Shell::start(&spec(dir, script), SIZE, || {}).expect("it starts")
}

/// Reads until `done` says so (it gets everything so far, and the end).
fn until(shell: &Shell, done: impl Fn(&str, Option<Ended>) -> bool) -> (String, Option<Ended>) {
    let (mut all, mut part) = (Vec::new(), Vec::new());
    let start = Instant::now();
    loop {
        let end = shell.take(&mut part);
        all.extend_from_slice(&part);
        let text = String::from_utf8_lossy(&all).into_owned();
        if done(&text, end) && (end.is_none() || part.is_empty()) {
            return (text, end);
        }
        assert!(start.elapsed() < Duration::from_secs(20), "it never came");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn run(script: &str) -> (String, Option<i32>) {
    let dir = Scratch::new();
    let shell = start(&dir, script);
    let (text, end) = until(&shell, |_, end| end.is_some());
    (text, end.unwrap().code)
}

#[test]
fn it_says_what_it_prints_then_how_it_ended() {
    assert_eq!(run("echo hello; exit 3"), ("hello\r\n".into(), Some(3)));
    assert_eq!(run("kill -KILL $$").1, None);
}

#[test]
fn a_program_that_is_not_there_is_an_error() {
    let dir = Scratch::new();
    let mut spec = spec(&dir, "");
    spec.program = dir.0.join("nothing");
    assert!(Shell::start(&spec, SIZE, || {}).is_err());
}

#[test]
fn it_has_a_terminal_of_its_own_with_the_size() {
    let (said, _) = run("test -t 0 && test -t 1 && test -t 2 && stty size && echo $TERM");
    assert_eq!(said, "24 80\r\nxterm-256color\r\n");
    // Its own session, with this terminal to work with.
    let (said, _) = run("echo here > /dev/tty; ps -o sid= -p $$ | tr -d ' '; echo $$");
    let lines: Vec<_> = said.lines().collect();
    assert_eq!(lines[0], "here");
    assert_eq!(lines[1], lines[2]);
}

#[test]
fn what_is_typed_and_a_new_size_reach_it() {
    let dir = Scratch::new();
    let shell = start(
        &dir,
        "read a; echo got $a; trap 'stty size; exit' WINCH; echo ok; \
                             while :; do sleep 0.02; done",
    );
    assert!(shell.send("blåbær\r".as_bytes()));
    until(&shell, |t, _| t.contains("got blåbær") && t.contains("ok"));
    shell.resize(Size {
        columns: 100,
        lines: 30,
        ..SIZE
    });
    until(&shell, |t, _| t.contains("30 100"));
}

/// The privileged connection, the login's pipe or any other open file: nothing gets out.
#[test]
fn it_inherits_no_descriptor_and_no_secret_variable() {
    use std::os::fd::IntoRawFd;
    // One that is not marked close-on-exec, as a careless library would leave it.
    let open = std::fs::File::open("/dev/null").unwrap();
    // SAFETY: dup of a descriptor we own; closed below.
    let careless = unsafe { libc::fcntl(open.as_raw_fd(), libc::F_DUPFD, 40) };
    let _ = open.into_raw_fd();
    assert!(careless >= 40);
    let dir = Scratch::new();
    let mut spec = spec(&dir, "ls /proc/$$/fd; echo; env");
    let mut vars = spec.env.clone();
    for name in NEVER {
        vars.push((name.into(), "7".into()));
    }
    spec.env = environment(vars, Path::new("/bin/sh"));
    let shell = Shell::start(&spec, SIZE, || {}).unwrap();
    let (said, _) = until(&shell, |_, end| end.is_some());
    // SAFETY: ours, from above.
    unsafe { libc::close(careless) };
    let (fds, env) = said.split_once("\r\n\r\n").expect("two parts");
    let fds: Vec<_> = fds.split_whitespace().collect();
    // (255 is bash's own copy of its terminal, when sh is bash.)
    assert!(
        fds.iter().all(|f| ["0", "1", "2", "255"].contains(f)),
        "{fds:?}"
    );
    for name in NEVER {
        assert!(!env.contains(name), "{name}");
    }
    assert!(env.contains("SHELL=/bin/sh"));
}

#[test]
fn closing_the_window_hangs_up() {
    let dir = Scratch::new();
    let file = dir.0.join("hung-up");
    let shell = start(
        &dir,
        "trap 'echo yes > hung-up; exit' HUP; echo ready; \
                             while :; do sleep 0.02; done",
    );
    until(&shell, |t, _| t.contains("ready"));
    drop(shell);
    let start = Instant::now();
    while !std::fs::read_to_string(&file).is_ok_and(|t| t.contains("yes")) {
        assert!(start.elapsed() < Duration::from_secs(20), "no hang-up");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A flood waits for the window: at most one boxful is held.
#[test]
fn a_flood_is_held_back_and_comes_whole() {
    let dir = Scratch::new();
    let shell = start(
        &dir,
        "head -c 5000000 /dev/zero | tr '\\0' x; echo; echo END",
    );
    std::thread::sleep(Duration::from_millis(300));
    let mut part = Vec::new();
    shell.take(&mut part);
    assert!(part.len() <= INBOX + 64 * 1024, "{}", part.len());
    let first = part.iter().filter(|b| **b == b'x').count();
    let (rest, end) = until(&shell, |_, end| end.is_some());
    assert_eq!(first + rest.matches('x').count(), 5_000_000);
    assert!(rest.ends_with("END\r\n"));
    assert_eq!(end.unwrap().code, Some(0));
}

/// A program that never reads: what is typed is refused, not kept without end.
#[test]
fn what_nobody_reads_has_an_end() {
    let dir = Scratch::new();
    let shell = start(&dir, "stty raw -echo; echo ready; sleep 30");
    until(&shell, |t, _| t.contains("ready"));
    let much = vec![b'x'; 1024 * 1024];
    let taken = (0..64).filter(|_| shell.send(&much)).count();
    assert!(taken <= OUTBOX / much.len() + 1, "{taken}");
    let asked = vec![b'x'; 1024];
    assert!(!(0..1000).all(|_| shell.answer(&asked)));
}

#[test]
fn the_users_shell_only_when_it_is_listed() {
    let there = |p: &Path| p != Path::new("/bin/gone");
    let listed = "# shells\n/bin/fish\n /bin/gone \n";
    let pick = |p: &str| pick_shell(Some(p.into()), listed, &there);
    assert_eq!(pick("/bin/fish"), Path::new("/bin/fish"));
    assert_eq!(pick("/usr/sbin/nologin"), Path::new("/bin/bash"));
    assert_eq!(pick("/bin/gone"), Path::new("/bin/bash"));
    assert_eq!(pick_shell(None, listed, &|_| false), Path::new("/bin/sh"));
}
