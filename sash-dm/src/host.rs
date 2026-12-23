// SPDX-License-Identifier: Apache-2.0

//! The real [`Host`]: signals, worker processes, the terminal and the session files.

use std::{
    ffi::OsString,
    io,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, Stdio},
};

use nix::{
    sys::{
        prctl,
        signal::{self, SigSet, SigmaskHow, Signal},
        signalfd::{SfdFlags, SignalFd},
    },
    unistd::{self, Pid},
};

use crate::{
    control::Place,
    daemon::{Event, Host},
    sessions::{self, Session},
    system, vt,
};

/// Where xkeyboard-config has a file per layout.
const XKB_SYMBOLS: &str = "/usr/share/X11/xkb/symbols";

/// What workers (and through them the login screen) get of `vars`, this process's own
/// environment: the locale, and the system's keyboard layout. systemd reads that from
/// /etc/vconsole.conf or /etc/default/keyboard into XKBLAYOUT and the like; xkbcommon
/// wants XKB_DEFAULT_LAYOUT. With only a console KEYMAP (often all there is on Arch), a
/// layout of the very same name in `symbols` is used ("dk" is both).
fn worker_env(
    vars: impl Iterator<Item = (OsString, OsString)>,
    symbols: &Path,
) -> Vec<(OsString, OsString)> {
    const SYSTEM: [(&str, &str); 5] = [
        ("XKBLAYOUT", "XKB_DEFAULT_LAYOUT"),
        ("XKBVARIANT", "XKB_DEFAULT_VARIANT"),
        ("XKBMODEL", "XKB_DEFAULT_MODEL"),
        ("XKBOPTIONS", "XKB_DEFAULT_OPTIONS"),
        ("KEYMAP", "XKB_DEFAULT_LAYOUT"),
    ];
    let vars: Vec<_> = vars.filter(|(_, v)| !v.is_empty()).collect();
    let mut env: Vec<(OsString, OsString)> = vars
        .iter()
        .filter(|(k, _)| system::passes(k))
        .cloned()
        .collect();
    for (from, to) in SYSTEM {
        let Some((_, value)) = vars.iter().find(|(k, _)| k == from) else {
            continue;
        };
        let known = || {
            value.to_str().is_some_and(|v| {
                v.bytes().all(|b| b.is_ascii_alphanumeric()) && symbols.join(v).is_file()
            })
        };
        if !env.iter().any(|(k, _)| k == to) && (from != "KEYMAP" || known()) {
            env.push((to.into(), value.clone()));
        }
    }
    env
}

pub struct Real {
    signals: SignalFd,
    children: Vec<Child>,
    place: Place,
}

impl Real {
    /// Takes over the signals. `core`: the core-file limit this process started with.
    pub fn new(vt: u8, core: u64) -> io::Result<Self> {
        let set: SigSet = [Signal::SIGTERM, Signal::SIGINT, Signal::SIGCHLD]
            .into_iter()
            .collect();
        signal::sigprocmask(SigmaskHow::SIG_BLOCK, Some(&set), None)?;
        Ok(Self {
            signals: SignalFd::with_flags(&set, SfdFlags::SFD_NONBLOCK | SfdFlags::SFD_CLOEXEC)?,
            children: Vec::new(),
            place: Place { vt, core },
        })
    }
}

impl Host for Real {
    fn wakes(&self) -> BorrowedFd<'_> {
        self.signals.as_fd()
    }

    fn events(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        while let Ok(Some(info)) = self.signals.read_signal() {
            if info.ssi_signo != Signal::SIGCHLD as u32 {
                events.push(Event::Terminate);
            }
        }
        // One SIGCHLD may stand for several.
        self.children.retain_mut(|child| match child.try_wait() {
            Ok(None) => true,
            ended => {
                let code = ended.ok().flatten().and_then(|s| s.code());
                events.push(Event::Exited(child.id(), code));
                false
            }
        });
        events
    }

    /// This same program again (also when the file was replaced by an update), told by
    /// its argument to be a worker: control on 0, the login screen's socket on 1.
    fn spawn(&mut self, greeter: Option<OwnedFd>) -> io::Result<(u32, UnixStream)> {
        let (ours, theirs) = sash_dm::pair()?;
        let me = unistd::getpid();
        let mut command = Command::new("/proc/self/exe");
        command
            .arg0("sash-dm")
            .arg("--worker")
            .env_clear()
            .envs(worker_env(std::env::vars_os(), Path::new(XKB_SYMBOLS)))
            .stdin(OwnedFd::from(theirs))
            .stdout(greeter.map_or_else(Stdio::null, Stdio::from));
        let setup = move || -> io::Result<()> {
            signal::sigprocmask(SigmaskHow::SIG_SETMASK, Some(&SigSet::empty()), None)?;
            // A worker never outlives sash-dm: it closes its session and ends.
            prctl::set_pdeathsig(Signal::SIGTERM)?;
            if unistd::getppid() != me {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            Ok(())
        };
        // SAFETY: system calls only; this process has one thread.
        unsafe { command.pre_exec(setup) };
        let child = command.spawn()?;
        let id = child.id();
        self.children.push(child);
        Ok((id, ours))
    }

    fn signal(&mut self, worker: u32, kill: bool) {
        // Only a child not waited for yet: its number is still its own.
        if self.children.iter().any(|c| c.id() == worker) {
            let signal = if kill {
                Signal::SIGKILL
            } else {
                Signal::SIGTERM
            };
            let _ = signal::kill(Pid::from_raw(worker as i32), signal);
        }
    }

    fn place(&self) -> Place {
        self.place
    }

    fn session(&self, id: &str) -> Option<Session> {
        sessions::find(Path::new(sessions::DIR), id, 0)
    }

    fn show_vt(&mut self) {
        if vt::activate(self.place.vt).is_err() {
            self.log("the terminal could not be brought to the front");
        }
    }

    fn vt_in_front(&self) -> bool {
        vt::is_front(self.place.vt)
    }

    fn blank_vt(&mut self) {
        if vt::blank(self.place.vt).is_err() {
            self.log("the terminal could not be cleared");
        }
    }

    fn release_vt(&mut self, note: &'static str) {
        if vt::release(self.place.vt, note).is_err() {
            self.log("the terminal could not be put back to text");
        }
    }

    fn log(&mut self, what: &'static str) {
        crate::log(what);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_systems_keyboard_goes_on() {
        let dir = std::env::temp_dir().join(format!("sash-dm-xkb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("dk"), "").unwrap();
        let env = |vars: &[(&str, &str)]| -> Vec<String> {
            let vars = vars.iter().map(|(k, v)| (k.into(), v.into()));
            worker_env(vars, &dir)
                .into_iter()
                .map(|(k, v)| format!("{}={}", k.display(), v.display()))
                .collect()
        };
        assert_eq!(
            env(&[
                ("LANG", "C.UTF-8"),
                ("PATH", "/x"),
                ("KEYMAP", "dk"),
                ("XKBLAYOUT", "de"),
                ("XKBVARIANT", ""),
                ("XKBOPTIONS", "compose:ralt"),
            ]),
            [
                "LANG=C.UTF-8",
                "XKB_DEFAULT_LAYOUT=de",
                "XKB_DEFAULT_OPTIONS=compose:ralt"
            ]
        );
        assert_eq!(env(&[("KEYMAP", "dk")]), ["XKB_DEFAULT_LAYOUT=dk"]);
        for other in ["de-latin1", "uk", "../dk", "."] {
            assert!(env(&[("KEYMAP", other)]).is_empty(), "{other}");
        }
        let own = [("KEYMAP", "dk"), ("XKB_DEFAULT_LAYOUT", "se")];
        assert_eq!(env(&own), ["XKB_DEFAULT_LAYOUT=se"], "set by hand");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
