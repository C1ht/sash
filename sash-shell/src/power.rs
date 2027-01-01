// SPDX-License-Identifier: Apache-2.0

//! Power actions and Keep awake (moved out of `apps`, which went to sash-ui with the
//! launching code it shares with Files).

use std::{
    path::Path,
    process::{Command, Stdio},
};

/// There only while systemd runs the computer (sd_booted(3)). elogind makes /run/systemd
/// too, but never this folder in it.
const SYSTEMD_RUNS: &str = "/run/systemd/system";

/// Whose programs act on the computer: systemd's, or elogind's where something else
/// starts it (OpenRC and others). Both take the same words and answer as logind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Manager {
    Systemd,
    Elogind,
}

impl Manager {
    /// By what runs now, not by what is installed: systemctl may be there without systemd.
    fn now() -> Self {
        Self::by(Path::new(SYSTEMD_RUNS))
    }

    /// `now` by another folder (tests).
    fn by(systemd_runs: &Path) -> Self {
        if systemd_runs.is_dir() {
            Self::Systemd
        } else {
            Self::Elogind
        }
    }

    /// Runs `suspend`, `reboot` and `poweroff`.
    fn power(self) -> &'static str {
        match self {
            Self::Systemd => "/usr/bin/systemctl",
            Self::Elogind => "/usr/bin/loginctl",
        }
    }

    /// Holds Keep awake's lock.
    fn inhibit(self) -> &'static str {
        match self {
            Self::Systemd => "/usr/bin/systemd-inhibit",
            Self::Elogind => "/usr/bin/elogind-inhibit",
        }
    }
}

/// How the shell runs a power action (`suspend`, `reboot`, `poweroff`): `run`
/// (main.rs), or a stand-in (tests: nothing is ever suspended or restarted). True if
/// it started.
pub type Runner = fn(&str) -> bool;

/// How Keep awake starts: `KeepAwake::start` (main.rs only).
pub type Awake = fn() -> Option<KeepAwake>;

/// A shell's runner until main.rs gives it `run`: nothing runs.
pub fn nothing(_verb: &str) -> bool {
    false
}

/// Runs a power action: `/usr/bin/systemctl <verb>`, or elogind's `/usr/bin/loginctl
/// <verb>`, by absolute path, no shell, its output dropped, reaped (owner, M17).
pub fn run(verb: &str) -> bool {
    let program = Manager::now().power();
    let spawned = Command::new(program)
        .arg(verb)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match spawned {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(err) => {
            eprintln!("sash-shell: {program} did not start: {err}");
            false
        }
    }
}

/// Keep awake (quick settings; owner, 2026-12-12): a logind idle inhibitor held by
/// `/usr/bin/systemd-inhibit --what=idle` (or elogind's `/usr/bin/elogind-inhibit`) around
/// `/usr/bin/cat`, both by absolute path, no shell, a clean environment. The lock lasts while cat reads our pipe: dropping
/// this closes it (cat ends, systemd-inhibit ends, logind drops the lock), and so does
/// the shell exiting for any reason. Nothing is ever killed.
pub struct KeepAwake {
    child: Option<std::process::Child>,
    pipe: Option<std::process::ChildStdin>,
}

/// What Keep awake's lock is held around.
pub const CAT: &str = "/usr/bin/cat";

impl KeepAwake {
    pub fn start() -> Option<Self> {
        Self::start_with(Manager::now().inhibit(), CAT)
    }

    /// `start` with other programs (tests).
    pub fn start_with(inhibit: &str, cat: &str) -> Option<Self> {
        let spawned = Command::new(inhibit)
            .args([
                "--what=idle",
                "--who=Sash",
                "--why=Keep awake is on",
                "--mode=block",
                cat,
            ])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            Ok(mut child) => {
                let pipe = child.stdin.take();
                Some(Self {
                    child: Some(child),
                    pipe,
                })
            }
            Err(err) => {
                eprintln!("sash-shell: Keep awake did not start: {err}");
                None
            }
        }
    }

    /// Whether the inhibitor still runs (it ends at once without logind).
    pub fn alive(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        // End of input: cat and systemd-inhibit end; reaped off the main thread.
        drop(self.pipe.take());
        if let Some(mut child) = self.child.take() {
            std::thread::spawn(move || child.wait());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The programs that act on the computer or are heard are named by the two main files
    /// only: a shell or login screen made any other way (every test's) cannot restart or
    /// suspend the computer, keep it awake, or make a sound.
    #[test]
    fn only_the_programs_act_on_the_computer() {
        const REAL: [&str; 3] = ["power::run)", "KeepAwake::start)", "pw_play()"];
        let count = |text: &str| REAL.map(|real| text.matches(real).count());
        assert_eq!(count(include_str!("main.rs")), [1, 1, 1]);
        assert_eq!(count(include_str!("greeter_main.rs")), [1, 0, 0]);
        let mut folders = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        let mut seen = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).expect("src").flatten() {
                let path = entry.path();
                let name = entry.file_name();
                if path.is_dir() {
                    folders.push(path);
                } else if !["main.rs", "greeter_main.rs", "power.rs"]
                    .iter()
                    .any(|n| name == *n)
                {
                    let text = std::fs::read_to_string(&path).expect("source");
                    // Its own definition is not a use.
                    let text = text.replace("pub fn pw_play()", "");
                    assert_eq!(count(&text), [0, 0, 0], "{}", path.display());
                    seen += 1;
                }
            }
        }
        assert!(seen > 50, "the sources were looked at: {seen}");
    }

    /// systemd's programs only while systemd runs, elogind's otherwise, also where elogind
    /// has made /run/systemd. Looked at in a scratch folder; nothing is started.
    #[test]
    fn the_programs_are_those_of_what_runs() {
        let dir = std::env::temp_dir().join(format!("sash-power-{}", std::process::id()));
        let runs = dir.join("systemd/system");
        let _ = std::fs::remove_dir_all(&dir);
        let programs = || {
            let manager = Manager::by(&runs);
            (manager.power(), manager.inhibit())
        };
        let elogind = ("/usr/bin/loginctl", "/usr/bin/elogind-inhibit");
        assert_eq!(programs(), elogind, "no /run/systemd");
        std::fs::create_dir_all(dir.join("systemd/seats")).expect("dir");
        assert_eq!(programs(), elogind, "elogind's own /run/systemd");
        std::fs::create_dir(&runs).expect("dir");
        assert_eq!(
            programs(),
            ("/usr/bin/systemctl", "/usr/bin/systemd-inhibit")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Keep awake ends when dropped, with nothing killed. A script stands in for
    /// systemd-inhibit: it runs its last argument (cat) as systemd-inhibit does.
    #[test]
    fn keep_awake_ends_when_its_pipe_closes() {
        let dir = std::env::temp_dir().join(format!("sash-keep-awake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let inhibit = dir.join("inhibit");
        crate::test_script::write(
            &inhibit,
            "#!/bin/sh\nfor last; do :; done\nexec \"$last\"\n",
        );
        let mut keep =
            KeepAwake::start_with(inhibit.to_str().expect("path"), "/bin/cat").expect("started");
        assert!(keep.alive(), "holds while the pipe is open");
        let mut child = keep.child.take().expect("child");
        drop(keep);
        let status = child.wait().expect("ends");
        assert!(status.success(), "cat saw the end of its input");
        let _ = std::fs::remove_dir_all(&dir);
        // A program that is not there: no Keep awake.
        assert!(KeepAwake::start_with("/nonexistent/systemd-inhibit", "/bin/cat").is_none());
    }
}
