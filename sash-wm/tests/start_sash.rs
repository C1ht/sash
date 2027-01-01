// SPDX-License-Identifier: Apache-2.0

//! data/start-sash (owner, 2026-12-27): what it starts in each place it can be typed in,
//! and what it says where it starts nothing. A copy of the script runs with stand-ins for
//! /usr/bin/sash-wm and the login shells, and a made-up /proc: never the real sash-wm, a
//! console, this computer's profiles, or a look at the programs that run on it.

use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::{Path, PathBuf},
    process::Command,
};

const SCRIPT: &str = include_str!("../../data/start-sash");

/// A login on a text console.
const CONSOLE: &[(&str, &str)] = &[
    ("XDG_SESSION_ID", "3"),
    ("XDG_SEAT", "seat0"),
    ("XDG_VTNR", "3"),
    ("XDG_SESSION_TYPE", "tty"),
];

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("sash-start-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("proc")).unwrap();
        let this = Self(dir);
        let mut script = SCRIPT.to_owned();
        for (real, name) in [
            ("wm=/usr/bin/sash-wm\n", "sash-wm"),
            ("new_bus=/usr/bin/dbus-run-session\n", "new-bus"),
            ("sh=/bin/sh\n", "login-sh"),
            ("proc=/proc\n", "proc"),
        ] {
            assert_eq!(script.matches(real).count(), 1);
            let variable = real.split('=').next().unwrap();
            let ours = format!("{variable}='{}'\n", this.at(name));
            script = script.replace(real, &ours);
        }
        // Nothing real is left in the copy (its comments aside).
        for line in script.lines().filter(|l| !l.trim_start().starts_with('#')) {
            assert!(!line.contains("/usr/bin") && !line.contains("/bin/sh"));
        }
        fs::write(this.at("start-sash"), script).unwrap();
        // Says how it was started, then ends with a status of its own.
        this.program(
            "sash-wm",
            "echo \"started:$*:$XDG_CURRENT_DESKTOP:$XDG_SESSION_TYPE:$READ\"\nexit 7\n",
        );
        // A login sh that reads the made-up home's profile only.
        this.program(
            "login-sh",
            "[ \"$1\" = -l ] || exit 90\nshift\n. \"$HOME/.profile\"\nexec /bin/sh \"$@\"\n",
        );
        // fish -l -c 'exec $argv' PROGRAM ARGS
        this.program(
            "fish",
            "[ \"$1 $2 $3\" = '-l -c exec $argv' ] || exit 91\nshift 3\n\
             READ=\"$READ fish\"\nexport READ\nexec \"$@\"\n",
        );
        fs::write(this.at(".profile"), "READ=profile\nexport READ\n").unwrap();
        this
    }

    fn at(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_owned()
    }

    fn program(&self, name: &str, code: &str) {
        fs::write(self.at(name), format!("#!/bin/sh\n{code}")).unwrap();
        fs::set_permissions(self.at(name), fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The made-up /proc with only this program in it.
    fn runs(&self, name: &str, environ: &str) {
        let dir = self.0.join("proc/4321");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("comm"), format!("{name}\n")).unwrap();
        fs::write(dir.join("environ"), environ).unwrap();
    }

    fn run(&self, vars: &[(&str, &str)], args: &[&str]) -> (Option<i32>, String, String) {
        let out = Command::new("/bin/sh")
            .arg(self.at("start-sash"))
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.0)
            .env("SHELL", "/bin/bash")
            .env("XDG_RUNTIME_DIR", &self.0)
            .envs(vars.iter().copied())
            .output()
            .unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (out.status.code(), text(out.stdout), text(out.stderr))
    }

    fn starts(&self, vars: &[(&str, &str)], line: &str) {
        let got = self.run(vars, &[]);
        // Its status is sash-wm's own: the script is gone (exec).
        assert_eq!(
            got,
            (Some(7), format!("{line}\n"), String::new()),
            "{vars:?}"
        );
    }

    /// One plain line and nothing started.
    fn refuses(&self, vars: &[(&str, &str)], args: &[&str], says: &str) {
        let (code, out, err) = self.run(vars, args);
        assert_eq!((code, out.as_str()), (Some(1), ""), "{vars:?}: {err}");
        assert!(
            err.starts_with("start-sash: ") && err.contains(says),
            "{err}"
        );
        assert_eq!(err.lines().count(), 1, "{err}");
    }
}

/// `base` with `more` after it.
fn with<'a>(base: &[(&'a str, &'a str)], more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    [base, more].concat()
}

// One test: a program just written cannot be started while another test's fork still holds
// it open for writing.
#[test]
fn each_place_it_is_typed_in() {
    let s = Scratch::new();
    let bus = UnixListener::bind(s.at("bus")).unwrap();

    // A text console: as data/sash.desktop, of the type its login has in a login manager.
    let desktop = include_str!("../../data/sash.desktop");
    assert!(desktop.contains("\nExec=/usr/bin/sash-wm --backend drm\n"));
    let drm = "started:--backend drm::wayland:";
    s.starts(CONSOLE, drm);
    // Empty counts as not set, as for sash-wm.
    s.starts(
        &with(CONSOLE, &[("WAYLAND_DISPLAY", ""), ("DISPLAY", "")]),
        drm,
    );

    // A login shell that does not read sh's profile: it is read, then the shell's own.
    let fish = s.at("fish");
    let fish = with(CONSOLE, &[("SHELL", &fish)]);
    s.starts(&fish, &format!("{drm}profile fish"));
    let other = with(CONSOLE, &[("SHELL", "/usr/bin/nu")]);
    s.starts(&other, &format!("{drm}profile"));
    // A profile that ends in start-sash itself starts Sash once, not round and round.
    let again = format!(
        "READ=again\nexport READ\nexec /bin/sh '{}'\n",
        s.at("start-sash")
    );
    fs::write(s.at(".profile"), again).unwrap();
    s.starts(&fish, &format!("{drm}again"));

    // Another desktop: sash-wm chooses the window by itself.
    let hyprland = [
        ("WAYLAND_DISPLAY", "wayland-1"),
        ("XDG_CURRENT_DESKTOP", "Hyprland"),
        ("XDG_SESSION_TYPE", "wayland"),
    ];
    s.starts(&with(CONSOLE, &hyprland), "started::Hyprland:wayland:");
    s.starts(&[("DISPLAY", ":0")], "started::::");

    // Inside Sash.
    for display in [("WAYLAND_DISPLAY", "wayland-1"), ("DISPLAY", ":0")] {
        let vars = with(CONSOLE, &[display, ("XDG_CURRENT_DESKTOP", "Sash")]);
        s.refuses(&vars, &[], "already running.");
    }

    // Sash on another console, and what is not that: Sash in a window, another program,
    // one that is just ending.
    s.runs(
        "sash-wm",
        "HOME=/home/someone\0XDG_VTNR=2\0WAYLAND_DISPLAY=\0",
    );
    s.refuses(CONSOLE, &[], "already running on another console");
    // It does not stand in the way of a window in another desktop.
    s.starts(&hyprland, "started::Hyprland:wayland:");
    for (name, environ) in [
        ("sash-wm", "XDG_VTNR=2\0WAYLAND_DISPLAY=wayland-1\0"),
        ("sash-wm", "DISPLAY=:0\0XDG_VTNR=2\0"),
        ("sash-wm", ""),
        ("sash-shell", "XDG_VTNR=2\0"),
    ] {
        s.runs(name, environ);
        s.starts(CONSOLE, drm);
    }

    // Over ssh, with a forwarded display too; no console at all.
    s.refuses(
        &[("SSH_CONNECTION", "192.0.2.1 5 192.0.2.2 22")],
        &[],
        "ssh",
    );
    let forwarded = [("SSH_TTY", "/dev/pts/1"), ("DISPLAY", "localhost:10.0")];
    s.refuses(&forwarded, &[], "ssh");
    s.refuses(&[], &[], "not a text console");
    s.refuses(&CONSOLE[..2], &[], "not a text console");

    s.refuses(CONSOLE, &["--backend", "winit"], "no options");

    // No session bus: one is started around sash-wm, after the profile, and once only.
    drop(bus);
    fs::remove_file(s.at("bus")).unwrap();
    s.program(
        "new-bus",
        "[ \"$1\" = -- ] || exit 92\nshift\nREAD=\"$READ bus\"\nexport READ\nexec \"$@\"\n",
    );
    s.starts(CONSOLE, &format!("{drm} bus"));
    s.starts(&fish, &format!("{drm}again bus"));
    fs::write(s.at(".profile"), "READ=profile\nexport READ\n").unwrap();
    s.starts(&fish, &format!("{drm}profile fish bus"));
    s.starts(&other, &format!("{drm}profile bus"));
    // One the login made somewhere else is used, and a window uses its desktop's.
    let elsewhere = [("DBUS_SESSION_BUS_ADDRESS", "unix:path=/tmp/dbus-made-up")];
    s.starts(&with(CONSOLE, &elsewhere), drm);
    s.starts(&hyprland, "started::Hyprland:wayland:");

    // Nothing to start one with: said in one line, and the desktop starts all the same.
    fs::remove_file(s.at("new-bus")).unwrap();
    let (code, out, err) = s.run(CONSOLE, &[]);
    assert_eq!((code, out), (Some(7), format!("{drm}\n")));
    assert!(err.contains("no session bus") && err.lines().count() == 1);

    // Not installed, or no program.
    fs::set_permissions(s.at("sash-wm"), fs::Permissions::from_mode(0o644)).unwrap();
    s.refuses(CONSOLE, &[], "missing");
    fs::remove_file(s.at("sash-wm")).unwrap();
    s.refuses(CONSOLE, &[], "missing");
}

#[test]
fn it_is_installed_as_it_is() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let file = fs::metadata(root.join("data/start-sash")).unwrap();
    assert_eq!(file.permissions().mode() & 0o777, 0o755);
    let install = fs::read_to_string(root.join("tools/install-sash.sh")).unwrap();
    assert!(install.contains(
        "sudo install -o root -g root -m 0755 data/start-sash /usr/bin/.start-sash.new\n\
         sudo mv -f /usr/bin/.start-sash.new /usr/bin/start-sash\n"
    ));
}
