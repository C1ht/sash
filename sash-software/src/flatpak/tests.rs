// SPDX-License-Identifier: Apache-2.0

//! Worker tests with a `/bin/sh` stand-in for flatpak: it records its argv and
//! environment and prints canned output with made-up ids. The real flatpak is never
//! run.

use std::{
    ffi::OsString,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

use super::*;

/// A scratch directory for this test (removed when dropped).
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sash-software-flatpak-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        Scratch(dir)
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.0.join("argv.log")).unwrap_or_default()
    }

    /// The calls so far, one per line, arguments joined by a space.
    fn calls(&self) -> Vec<String> {
        self.log()
            .lines()
            .filter(|l| !l.starts_with("--probe"))
            .map(str::to_owned)
            .collect()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes the stand-in and waits until it can be executed (another test thread
/// forking while the file was open for writing gives ETXTBSY, "Text file busy").
fn stand_in(dir: &Scratch, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.0.join("flatpak");
    let script = format!(
        "#!/bin/sh\nD='{}'\necho \"$*\" >> \"$D/argv.log\"\nif [ \"$1\" = \"--probe\" ]; then exit 0; fi\n{body}",
        dir.0.display()
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match std::process::Command::new(&path)
            .arg("--probe")
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(s) if s.success() => return path,
            Ok(_) => panic!("the stand-in's probe failed"),
            Err(e) if e.raw_os_error() == Some(26) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("the stand-in did not start: {e}"),
        }
    }
}

/// A made-up environment: HOME in the scratch directory, a runtime dir, no D-Bus.
fn made_up_env(dir: &Scratch) -> impl Fn(&str) -> Option<OsString> + use<> {
    let home = dir.home();
    move |name| match name {
        "HOME" => Some(home.clone().into()),
        "XDG_RUNTIME_DIR" => Some("/run/user/4242".into()),
        "SECRET_TOKEN" => Some("made-up-secret".into()),
        _ => None,
    }
}

struct Ui {
    flatpak: Flatpak,
    woken: mpsc::Receiver<()>,
    seen: Vec<Reply>,
}

impl Ui {
    fn start(dir: &Scratch, program: PathBuf) -> Ui {
        let (tx, woken) = mpsc::channel();
        let wake = std::sync::Mutex::new(tx);
        let flatpak = Flatpak::start(Setup::with(program, made_up_env(dir)), move || {
            let _ = wake.lock().unwrap().send(());
        });
        Ui {
            flatpak,
            woken,
            seen: Vec::new(),
        }
    }

    /// Waits until a reply matching `want` arrives; returns it.
    fn wait(&mut self, what: &str, want: impl Fn(&Reply) -> bool) -> Reply {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut from = 0;
        loop {
            self.seen.extend(self.flatpak.replies());
            if let Some(found) = self.seen[from..].iter().position(&want) {
                let found = from + found;
                let reply = self.seen[found].clone();
                self.seen.drain(..=found);
                return reply;
            }
            from = self.seen.len();
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "no {what}; seen {:?}", self.seen);
            let _ = self
                .woken
                .recv_timeout(left.min(Duration::from_millis(100)));
        }
    }
}

fn arch() -> &'static str {
    crate::catalog::flatpak_arch()
}

/// Answers remote-list from a marker file that remote-add creates; update
/// --appstream writes a catalogue under the made-up home.
fn remotes_body(arch: &str) -> String {
    format!(
        r#"case "$1" in
remote-list) [ -f "$D/added" ] && printf 'flathub\n' || printf '\n' ;;
remote-add) : > "$D/added" ;;
update) mkdir -p "$D/home/.local/share/flatpak/appstream/flathub/{arch}/active" &&
  : > "$D/home/.local/share/flatpak/appstream/flathub/{arch}/active/appstream.xml.gz" ;;
esac
"#
    )
}

#[test]
fn prepare_adds_flathub_only_when_missing() {
    let dir = Scratch::new("prepare");
    let program = stand_in(&dir, &remotes_body(arch()));
    let mut ui = Ui::start(&dir, program);
    ui.flatpak.send(Request::Prepare);
    let ready = ui.wait("Ready", |r| matches!(r, Reply::Ready(_)));
    let want = crate::catalog::user_catalog(&dir.home());
    assert!(ready == Reply::Ready(want.clone()));
    // Then the lists.
    ui.wait("Installed", |r| matches!(r, Reply::Installed(_)));
    ui.wait("Updates", |r| matches!(r, Reply::Updates(_)));
    let list = "list --user --app --columns=application,version,origin,size".to_owned();
    let updates =
        "remote-ls --user --updates --app --columns=application,version,download-size".to_owned();
    assert_eq!(
        dir.calls(),
        [
            "remote-list --user --columns=name".to_owned(),
            format!("remote-add --user --if-not-exists flathub {FLATHUB_URL}"),
            "update --user --noninteractive --appstream flathub".to_owned(),
            list.clone(),
            updates.clone(),
        ]
    );

    // Flathub and the catalogue are there now: one read, nothing added.
    ui.flatpak.send(Request::Prepare);
    let again = ui.wait("Ready", |r| matches!(r, Reply::Ready(_)));
    assert!(again == Reply::Ready(want));
    ui.wait("Updates", |r| matches!(r, Reply::Updates(_)));
    assert_eq!(
        dir.calls()[5..],
        [
            "remote-list --user --columns=name".to_owned(),
            list,
            updates
        ]
    );

    ui.flatpak.send(Request::RefreshCatalogue);
    ui.wait("Ready", |r| matches!(r, Reply::Ready(_)));
    assert_eq!(
        dir.calls()[8..],
        ["update --user --noninteractive --appstream flathub"]
    );
}

#[test]
fn an_unreadable_sandbox_is_said() {
    let dir = Scratch::new("no-perms");
    let program = stand_in(
        &dir,
        r#"case "$1" in
remote-info) echo "error: No such ref 'app/org.example.Nope/x86_64/stable' in remote flathub" >&2; exit 1 ;;
esac"#,
    );
    let mut ui = Ui::start(&dir, program);
    ui.flatpak
        .send(Request::Permissions("org.example.Nope".into()));
    let reply = ui.wait("PermissionsUnknown", |r| {
        matches!(r, Reply::PermissionsUnknown(_))
    });
    assert!(reply == Reply::PermissionsUnknown("org.example.Nope".into()));
}

#[test]
fn desktop_entries_of_installed_apps() {
    let dir = Scratch::new("desktop");
    let apps = dir
        .home()
        .join(".local/share/flatpak/exports/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        apps.join("org.example.Alpha.desktop"),
        "[Desktop Entry]\nType=Application\nName=Alpha\nExec=/usr/bin/flatpak run org.example.Alpha\n",
    )
    .unwrap();
    std::fs::write(apps.join("org.example.Big.desktop"), vec![b'#'; 65 << 10]).unwrap();
    let entry =
        desktop_entry(&dir.home().join(".local/share"), "org.example.Alpha").expect("an entry");
    assert_eq!(entry.id, "org.example.Alpha.desktop");
    assert!(desktop_entry(&dir.home().join(".local/share"), "org.example.Missing").is_none());
    assert!(desktop_entry(&dir.home().join(".local/share"), "org.example.Big").is_none());
    assert!(desktop_entry(&dir.home().join(".local/share"), "../../../../etc/passwd").is_none());
    assert!(
        desktop_entry(
            &dir.home().join(".local/share"),
            "org.example.Alpha/../Alpha"
        )
        .is_none()
    );
}

#[test]
fn the_environment_is_clean() {
    let dir = Scratch::new("env");
    let program = stand_in(
        &dir,
        r#"env > "$D/env.txt"; pwd > "$D/pwd.txt"; printf 'flathub\n'"#,
    );
    let mut ui = Ui::start(&dir, program);
    ui.flatpak.send(Request::Prepare);
    ui.wait("a reply", |_| true);
    let env = std::fs::read_to_string(dir.0.join("env.txt")).unwrap();
    let mut vars: Vec<&str> = env
        .lines()
        // Set by sh itself.
        .filter(|l| {
            !["PWD=", "SHLVL=", "_=", "OLDPWD="]
                .iter()
                .any(|p| l.starts_with(p))
        })
        .collect();
    vars.sort();
    let home = format!("HOME={}", dir.home().display());
    assert_eq!(
        vars,
        [
            home.as_str(),
            "LANG=C.UTF-8",
            "PATH=/usr/bin:/bin",
            "XDG_RUNTIME_DIR=/run/user/4242"
        ]
    );
    assert_eq!(
        std::fs::read_to_string(dir.0.join("pwd.txt")).unwrap(),
        "/\n"
    );
    // stdin is null: a read gets end of file at once.
}

#[test]
fn missing_flatpak_and_no_network() {
    let dir = Scratch::new("missing");
    let mut ui = Ui::start(&dir, dir.0.join("no-such-flatpak"));
    ui.flatpak.send(Request::Prepare);
    assert!(ui.wait("NoFlatpak", |_| true) == Reply::NoFlatpak);
    ui.flatpak.send(Request::Install("org.example.App".into()));
    let done = ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
    assert!(
        done == Reply::Done {
            id: Some("org.example.App".into()),
            outcome: Outcome::Failed
        }
    );
    assert!(!ui.flatpak.is_busy());

    let dir = Scratch::new("offline");
    let program = stand_in(
        &dir,
        r#"case "$1" in
remote-list) printf '\n' ;;
remote-add) echo "error: Can't load uri https://dl.flathub.org/repo/flathub.flatpakrepo: While fetching https://dl.flathub.org/repo/flathub.flatpakrepo: [6] Could not resolve hostname" >&2; exit 1 ;;
esac"#,
    );
    let mut ui = Ui::start(&dir, program);
    ui.flatpak.send(Request::Prepare);
    assert!(ui.wait("Offline", |_| true) == Reply::Offline);

    let dir = Scratch::new("failed");
    let program = stand_in(&dir, r#"echo "error: made-up failure" >&2; exit 1"#);
    let mut ui = Ui::start(&dir, program);
    ui.flatpak.send(Request::Prepare);
    assert!(ui.wait("Failed", |_| true) == Reply::Failed);
}

#[test]
fn installed_updates_and_permissions() {
    let dir = Scratch::new("lists");
    let body = r#"case "$1" in
list) printf 'org.example.Alpha\t1.2\tflathub\t1.5\302\240GB\norg.example.Beta\t\tflathub\t\n-bad\t1\tflathub\t\n\n' ;;
remote-ls) printf 'org.example.Beta\t2.0\t34.0\302\240MB\n' ;;
info) printf '[Application]\nname=org.example.Alpha\n\n[Context]\nshared=network;ipc;\nsockets=wayland;\ndevices=dri;\nfilesystems=xdg-download;\n' ;;
remote-info) printf '[Application]\nname=org.example.Gamma\n\n[Context]\nshared=ipc;\ndevices=all;\nfilesystems=host;\n' ;;
esac"#;
    let program = stand_in(&dir, body);
    let mut ui = Ui::start(&dir, program);

    ui.flatpak.send(Request::Installed);
    let Reply::Installed(list) = ui.wait("Installed", |r| matches!(r, Reply::Installed(_))) else {
        unreachable!()
    };
    let ids: Vec<&str> = list.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["org.example.Alpha", "org.example.Beta"]);
    assert!(list[0].version == ClientText::from("1.2"));
    assert_eq!((list[0].size, list[1].size), (Some(1_500_000_000), None));
    assert!(list[1].version.is_empty());

    ui.flatpak.send(Request::Updates);
    let updates = ui.wait("Updates", |r| matches!(r, Reply::Updates(_)));
    let beta = Update {
        id: "org.example.Beta".into(),
        version: ClientText::from("2.0"),
        size: Some(34_000_000),
    };
    assert!(updates == Reply::Updates(vec![beta]));

    // Installed: `info`; not installed: `remote-info` with the full ref.
    ui.flatpak
        .send(Request::Permissions("org.example.Alpha".into()));
    let alpha = ui.wait("Permissions", |r| matches!(r, Reply::Permissions(..)));
    let want = Permissions {
        files: Files::Folders(vec![Folder::Downloads]),
        network: true,
        devices: Devices::Graphics,
        sound: false,
    };
    assert!(alpha == Reply::Permissions("org.example.Alpha".into(), want.clone(), want));
    ui.flatpak
        .send(Request::Permissions("org.example.Gamma".into()));
    let gamma = ui.wait("Permissions", |r| matches!(r, Reply::Permissions(..)));
    let Reply::Permissions(_, gamma, _) = gamma else {
        unreachable!()
    };
    assert_eq!(gamma.files, Files::Host);
    assert_eq!(gamma.devices, Devices::All);
    assert!(!gamma.allows(Reach::Network) && gamma.every_file());

    assert_eq!(
        dir.calls(),
        [
            "list --user --app --columns=application,version,origin,size".to_owned(),
            "remote-ls --user --updates --app --columns=application,version,download-size"
                .to_owned(),
            "info --user --show-metadata org.example.Alpha".to_owned(),
            "info --user --show-permissions org.example.Alpha".to_owned(),
            format!(
                "remote-info --user --show-metadata flathub app/org.example.Gamma/{}/stable",
                arch()
            ),
        ]
    );
}

#[test]
fn metadata_is_parsed() {
    let meta = "[Application]\nname=org.example.App\nfilesystems=host;\n\n\
        [Context]\nshared=network;ipc;\nsockets=x11;wayland;pulseaudio;\n\
        devices=dri;\nfilesystems=home;xdg-pictures:ro;!host;\n\n\
        [Session Bus Policy]\norg.example.Name=talk\n";
    let p = parse_metadata(meta);
    // `filesystems=host` outside [Context] and the `!host` negation do not count.
    assert_eq!(p.files, Files::Home);
    assert!(p.network && p.allows(Reach::Network));
    assert_eq!(p.devices, Devices::Graphics);
    assert!(p.sound && p.every_file() && !p.allows(Reach::Devices));

    let p = parse_metadata(
        "[Context]\nfilesystems=xdg-download/Made-up:create;xdg-documents;/var/lib/flatpak/app:ro;xdg-download;\ndevices=input;dri;shm;\n",
    );
    assert_eq!(
        p.files,
        Files::Folders(vec![Folder::Documents, Folder::Downloads, Folder::Other])
    );
    assert_eq!(p.devices, Devices::Some);
    assert!(p.allows(Reach::Files) && !p.every_file() && !p.sound);

    let p =
        parse_metadata("[Context]\nshared=ipc;\ndevices=all;dri;\nfilesystems=host-os:ro;home;\n");
    assert_eq!(p.files, Files::Host);
    assert_eq!(p.devices, Devices::All);
    assert!(!p.allows(Reach::Network));

    let none = parse_metadata("not a key file\x00");
    assert_eq!(none, Permissions::default());
}

/// Captured from trixie's flatpak 1.16.6 (`install -y` with stdout not a terminal),
/// with made-up ids; the bar's blocks as flatpak prints them.
const CAPTURED_1_16: &str = "Looking for matches\u{2026}\n\n\
org.example.Alpha permissions:\n    ipc\tfallback-x11\twayland\tdri\n\n\n \
1.\t   \torg.example.Alpha.Locale\tstable\ti\tflathub\t< 151.2\u{a0}kB\n \
2.\t   \torg.example.Alpha\tstable\ti\tflathub\t< 1.6\u{a0}MB\n\n\n\
Installing 1/2\u{2026}\n\
Installing 1/2\u{2026}                        0%  0 bytes/s\n\
Installing 1/2\u{2026} \u{2588}\u{258d}                    8%\n\
Installing 1/2\u{2026} \u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{258d}        67%  7.5\u{a0}kB/s\n\
Installing 1/2\u{2026} \u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588} 100%  82.7\u{a0}kB/s\n\
Installing 2/2\u{2026}\n\
Installing 2/2\u{2026}                        0%  0 bytes/s\n\
Installing 2/2\u{2026} \u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588} 100%\n\
Installation complete.\n";

#[test]
fn progress_from_captured_1_16_output() {
    let got: Vec<u8> = CAPTURED_1_16.lines().filter_map(parse_progress).collect();
    assert_eq!(got, [0, 0, 4, 33, 50, 50, 50, 100]);
    // One operation: no k/n.
    assert_eq!(
        parse_progress("Installing\u{2026} \u{2588}\u{2588}  10%"),
        Some(10)
    );
    assert_eq!(parse_progress("Installing\u{2026}"), None);
    // Uninstall prints steps only.
    assert_eq!(parse_progress("Uninstalling 2/3\u{2026}"), Some(33));
    // `--noninteractive` output and the table carry no progress.
    assert_eq!(
        parse_progress("Installing app/org.example.Alpha/x86_64/stable"),
        None
    );
    assert_eq!(parse_progress("Installation complete."), None);
    assert_eq!(parse_progress("Updating 0/2\u{2026} 101%"), None);
}

#[test]
fn a_job_reports_progress_then_reads_the_lists_again() {
    let dir = Scratch::new("job");
    let body = r#"case "$1" in
install) printf 'Installing 1/2\342\200\246\nInstalling 1/2\342\200\246  50%%\rInstalling 2/2\342\200\246  100%%\nInstallation complete.\n' ;;
uninstall) printf 'Uninstalling\342\200\246\n'; exit 1 ;;
list) printf 'org.example.Alpha\t1.0\tflathub\n' ;;
remote-ls) : ;;
esac"#;
    let program = stand_in(&dir, body);
    let mut ui = Ui::start(&dir, program);
    ui.flatpak
        .send(Request::Install("org.example.Alpha".into()));
    assert!(ui.flatpak.is_busy());
    let alpha = || Some("org.example.Alpha".to_owned());
    let first = ui.wait("Progress", |r| matches!(r, Reply::Progress { .. }));
    assert!(
        first
            == Reply::Progress {
                id: alpha(),
                percent: None
            }
    );
    ui.wait("100%", |r| {
        *r == Reply::Progress {
            id: alpha(),
            percent: Some(100),
        }
    });
    let done = ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
    assert!(
        done == Reply::Done {
            id: alpha(),
            outcome: Outcome::Ok
        }
    );
    ui.wait("Installed", |r| matches!(r, Reply::Installed(_)));
    ui.wait("Updates", |r| matches!(r, Reply::Updates(_)));
    assert!(!ui.flatpak.is_busy());

    ui.flatpak.send(Request::Remove("org.example.Alpha".into()));
    let done = ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
    assert!(
        done == Reply::Done {
            id: alpha(),
            outcome: Outcome::Failed
        }
    );
    ui.flatpak
        .send(Request::Update(Some("org.example.Alpha".into())));
    ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
    ui.flatpak.send(Request::Update(None));
    let done = ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
    assert!(
        done == Reply::Done {
            id: None,
            outcome: Outcome::Ok
        }
    );

    let jobs: Vec<String> = dir
        .calls()
        .into_iter()
        .filter(|c| !c.starts_with("list ") && !c.starts_with("remote-ls "))
        .collect();
    assert_eq!(
        jobs,
        [
            "install --user -y --app flathub org.example.Alpha",
            "uninstall --user -y --app org.example.Alpha",
            "update --user -y --app org.example.Alpha",
            "update --user -y",
        ]
    );
}

#[test]
fn cancel_kills_the_running_job_and_the_queue_goes_on() {
    let dir = Scratch::new("cancel");
    let body = r#"case "$1" in
install) if [ "$6" = "org.example.Slow" ]; then echo $$ > "$D/slow.pid"; exec sleep 60; fi ;;
esac"#;
    let program = stand_in(&dir, body);
    let mut ui = Ui::start(&dir, program);
    ui.flatpak.send(Request::Install("org.example.Slow".into()));
    ui.flatpak
        .send(Request::Install("org.example.Quick".into()));
    ui.wait("Progress", |r| matches!(r, Reply::Progress { .. }));
    // Wait until the stand-in runs (it wrote its pid), then cancel.
    let deadline = Instant::now() + Duration::from_secs(10);
    let pid: i32 = loop {
        if let Ok(pid) = std::fs::read_to_string(dir.0.join("slow.pid"))
            && let Ok(pid) = pid.trim().parse()
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "the slow job never started");
        std::thread::sleep(Duration::from_millis(10));
    };
    let started = Instant::now();
    ui.flatpak.send(Request::Cancel);
    let done = ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
    assert!(
        done == Reply::Done {
            id: Some("org.example.Slow".into()),
            outcome: Outcome::Cancelled
        }
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    // The process we started is gone (killed and reaped: no such pid).
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    let done = ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
    assert!(
        done == Reply::Done {
            id: Some("org.example.Quick".into()),
            outcome: Outcome::Ok
        }
    );
    assert!(!ui.flatpak.is_busy());
}

#[test]
fn invalid_ids_never_reach_the_command_line() {
    let dir = Scratch::new("invalid");
    let program = stand_in(&dir, "");
    let mut ui = Ui::start(&dir, program);
    let bad = [
        "--version",
        "-rf.example.App",
        "../../etc/passwd",
        "org.example.App;rm",
        "org.example.App x",
        "org.example",
        "",
    ];
    for id in bad {
        ui.flatpak.send(Request::Install(id.into()));
        ui.flatpak.send(Request::Remove(id.into()));
        ui.flatpak.send(Request::Update(Some(id.into())));
        ui.flatpak.send(Request::Permissions(id.into()));
    }
    let (mut unknown, mut failed) = (0, 0);
    while unknown < bad.len() || failed < bad.len() * 3 {
        match ui.wait("a reply", |_| true) {
            Reply::PermissionsUnknown(_) => unknown += 1,
            Reply::Done {
                outcome: Outcome::Failed,
                ..
            } => failed += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    // A valid request afterwards still goes through.
    ui.flatpak.send(Request::Installed);
    ui.wait("Installed", |r| matches!(r, Reply::Installed(_)));
    assert_eq!(
        dir.calls(),
        ["list --user --app --columns=application,version,origin,size"]
    );
    assert!(!ui.flatpak.is_busy());
}

#[test]
fn queued_jobs_finish_after_the_handle_is_dropped() {
    let dir = Scratch::new("drop");
    let body = r#"case "$1" in
install) sleep 0.3; echo "$6" >> "$D/installed.txt" ;;
esac"#;
    let program = stand_in(&dir, body);
    let ui = Ui::start(&dir, program);
    ui.flatpak.send(Request::Install("org.example.One".into()));
    ui.flatpak.send(Request::Install("org.example.Two".into()));
    assert!(ui.flatpak.is_busy());
    drop(ui);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let done = std::fs::read_to_string(dir.0.join("installed.txt")).unwrap_or_default();
        if done == "org.example.One\norg.example.Two\n" {
            break;
        }
        assert!(Instant::now() < deadline, "the queue did not finish");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn debug_output_shows_no_ids_or_versions() {
    let replies = [
        Reply::Installed(vec![Installed {
            id: "org.example.MarkerApp".into(),
            version: ClientText::from("marker-version"),
            size: None,
        }]),
        Reply::Updates(vec![Update {
            id: "org.example.MarkerApp".into(),
            version: ClientText::from("marker-version"),
            size: None,
        }]),
        Reply::Permissions(
            "org.example.MarkerApp".into(),
            Permissions::default(),
            Permissions::default(),
        ),
        Reply::Size("org.example.MarkerApp".into(), 1),
        Reply::Running(vec!["org.example.MarkerApp".into()]),
        Reply::Stopped("org.example.MarkerApp".into()),
        Reply::Updated(vec![("org.example.MarkerApp".into(), 1)]),
        Reply::Progress {
            id: Some("org.example.MarkerApp".into()),
            percent: Some(5),
        },
        Reply::Done {
            id: Some("org.example.MarkerApp".into()),
            outcome: Outcome::Ok,
        },
        Reply::Ready(PathBuf::from("/home/marker")),
    ];
    for reply in replies {
        let text = format!("{reply:?}");
        assert!(
            !text.contains("Marker") && !text.contains("marker"),
            "{text}"
        );
    }
}

#[test]
fn output_parsers() {
    let installed =
        parse_installed(b"org.example.A\t1\tflathub\t2 MB\norg.example.A\t2\tother\nx\n");
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].size, Some(2_000_000));
    let updates = parse_updates(b"org.example.B\t2\n\norg.example.B\t2\n");
    assert_eq!(updates.len(), 1);
    assert!(updates[0].id == "org.example.B" && updates[0].size.is_none());
    assert!(looks_offline(b"error: [6] Could not resolve hostname"));
    assert!(!looks_offline(
        b"error: Nothing matches org.example.Nope in remote flathub"
    ));
}

#[test]
fn sizes_unused_parts_and_history() {
    for (text, want) in [
        ("269.1\u{a0}MB", Some(269_100_000)),
        ("12 bytes", Some(12)),
        ("1.2 GB", Some(1_200_000_000)),
        ("", None),
        ("MB", None),
        ("1e99 GB", None),
        ("-1 MB", None),
        ("nan MB", None),
        ("3 parsecs", None),
    ] {
        assert_eq!(parse_size(text), want, "{text}");
    }
    let table = "\n\n        ID                 Branch     Op\n 1.     org.example.Platform.Locale   24.08   r\n 2.     org.example.Other  i386  1.0  r\n 3.  --bad  1 r\n\nProceed with these changes to the user installation? [Y/n]: n\n";
    assert_eq!(
        parse_unused(table.as_bytes()),
        [
            ("org.example.Platform.Locale".to_owned(), "24.08".to_owned()),
            ("org.example.Other".to_owned(), "1.0".to_owned())
        ]
    );
    assert!(parse_unused(b"Nothing unused to uninstall\n").is_empty());

    let now = sash_ui::clock::Local {
        hour: 12,
        minute: 0,
        second: 0,
        weekday: 5,
        day: 2,
        month: 0,
        year: 2026,
    };
    let log = b"Nov  1 10:00:00\tdeploy update\torg.example.Old\n\
Dec 30 10:00:00\tdeploy update\torg.example.A\n\
Dec 31 10:00:00\tdeploy install\torg.example.New\n\
Jan  1 10:00:00\tpull\torg.example.B\n\
Jan  1 10:00:01\tdeploy update\torg.example.B\n\
Jan  2 10:00:01\tdeploy update\torg.example.A\n\
Foo 99 x\tdeploy update\torg.example.C\n";
    assert_eq!(
        parse_history(log, now),
        [
            ("org.example.A".to_owned(), 0),
            ("org.example.B".to_owned(), 1)
        ]
    );
    assert_eq!(day_number(2025, 0, 1) - day_number(2024, 11, 31), 1);
    assert_eq!(day_number(2024, 2, 1) - day_number(2024, 1, 28), 2);
    assert_eq!(day_number(2025, 2, 1) - day_number(2024, 2, 1), 365);
}

#[test]
fn switches_become_override_options() {
    let came = "[Context]\nshared=network;\nsockets=x11;pulseaudio;\ndevices=all;\nfilesystems=xdg-pictures:ro;~/Games:create;xdg-run/pipewire-0;!host-etc;\n";
    let nothing = "[Context]\nshared=ipc;\n";
    let o = |reach, on, came: &str, now: &str| override_options(reach, on, came, now).join(" ");
    assert_eq!(o(Reach::Network, false, came, came), "--unshare=network");
    assert_eq!(o(Reach::Network, true, came, came), "--share=network");
    assert_eq!(o(Reach::Sound, false, came, came), "--nosocket=pulseaudio");
    assert_eq!(o(Reach::Sound, true, came, came), "--socket=pulseaudio");
    // Off takes every place away by name, the runtime sockets stay.
    assert_eq!(
        o(Reach::Files, false, came, came),
        "--nofilesystem=xdg-pictures --nofilesystem=~/Games"
    );
    // On gives back what the app came with.
    assert_eq!(
        o(Reach::Files, true, came, nothing),
        "--filesystem=xdg-pictures:ro --filesystem=~/Games:create"
    );
    assert_eq!(o(Reach::Files, true, nothing, nothing), "--filesystem=home");
    // A place the user added goes too.
    assert_eq!(
        o(
            Reach::Files,
            false,
            nothing,
            "[Context]\nfilesystems=home;\n"
        ),
        "--nofilesystem=home"
    );
    assert_eq!(
        o(Reach::Devices, false, came, came),
        "--nodevice=all --device=dri"
    );
    assert_eq!(o(Reach::Devices, true, came, nothing), "--device=all");
    assert_eq!(o(Reach::Devices, true, nothing, nothing), "--device=all");

    let p = parse_metadata(came);
    assert!(p.sound && p.network);
    assert_eq!(
        p.files,
        Files::Folders(vec![Folder::Pictures, Folder::Other])
    );
    // Only a socket in the runtime folder: no files.
    let p = parse_metadata("[Context]\nfilesystems=xdg-run/pipewire-0;\n");
    assert_eq!(p.files, Files::None);
}

#[test]
fn a_switch_changes_the_override_and_reads_it_back() {
    let dir = Scratch::new("override");
    let body = r#"case "$1" in
info) if [ "$3" = "--show-metadata" ] || [ ! -e "$D/off" ]; then printf '[Context]\nshared=network;\n'; else printf '[Context]\nshared=;\n'; fi ;;
list) printf 'org.example.Alpha\t1\tflathub\t1 MB\n' ;;
override) case "$3" in --unshare*) touch "$D/off" ;; --reset) rm "$D/off" ;; esac ;;
ps) printf 'org.example.Alpha\norg.example.Alpha\n' ;;
esac"#;
    let program = stand_in(&dir, body);
    let mut ui = Ui::start(&dir, program);
    let id = || "org.example.Alpha".to_owned();
    ui.flatpak.send(Request::Installed);
    ui.flatpak.send(Request::Allow(id(), Reach::Network, false));
    let Reply::Permissions(_, now, came) =
        ui.wait("Permissions", |r| matches!(r, Reply::Permissions(..)))
    else {
        unreachable!()
    };
    assert!(!now.network && came.network);
    ui.flatpak.send(Request::AsItCame(id()));
    let Reply::Permissions(_, now, came) =
        ui.wait("Permissions", |r| matches!(r, Reply::Permissions(..)))
    else {
        unreachable!()
    };
    assert!(now == came);
    ui.flatpak.send(Request::Running);
    assert!(ui.wait("Running", |r| matches!(r, Reply::Running(_))) == Reply::Running(vec![id()]));
    let overrides: Vec<String> = dir
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("override"))
        .collect();
    assert_eq!(
        overrides,
        [
            "override --user --unshare=network org.example.Alpha",
            "override --user --reset org.example.Alpha"
        ]
    );
}

#[test]
fn failures_say_why_and_the_queue_can_be_dropped() {
    let dir = Scratch::new("why");
    let body = r#"case "$1$6" in
installorg.example.Net) echo 'error: [6] Could not resolve hostname' >&2; exit 1 ;;
installorg.example.Full) echo 'error: Not enough disk space to complete this operation' >&2; exit 1 ;;
installorg.example.Slow) exec sleep 60 ;;
uninstall*) : ;;
esac"#;
    let program = stand_in(&dir, body);
    let mut ui = Ui::start(&dir, program);
    for (id, want) in [
        ("org.example.Net", Outcome::Offline),
        ("org.example.Full", Outcome::NoSpace),
    ] {
        ui.flatpak.send(Request::Install(id.into()));
        let done = ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
        assert!(
            matches!(done, Reply::Done { outcome, .. } if outcome == want),
            "{id}"
        );
    }
    ui.flatpak.send(Request::Install("org.example.Slow".into()));
    ui.wait("Progress", |r| matches!(r, Reply::Progress { .. }));
    ui.flatpak.send(Request::Install("org.example.One".into()));
    ui.flatpak.send(Request::Install("org.example.Two".into()));
    ui.flatpak.send(Request::Drop("org.example.One".into()));
    let done = ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
    assert!(
        matches!(done, Reply::Done { id: Some(id), outcome: Outcome::Cancelled } if id == "org.example.One")
    );
    ui.flatpak.send(Request::CancelAll);
    for _ in 0..2 {
        let done = ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
        assert!(matches!(
            done,
            Reply::Done {
                outcome: Outcome::Cancelled,
                ..
            }
        ));
    }
    assert!(!ui.flatpak.is_busy());
    ui.flatpak.send(Request::CleanUp);
    ui.flatpak
        .send(Request::RemoveWithData("org.example.One".into()));
    for _ in 0..2 {
        ui.wait("Done", |r| matches!(r, Reply::Done { .. }));
    }
    let calls = dir.calls();
    assert!(calls.contains(&"uninstall --user -y --unused".to_owned()));
    assert!(calls.contains(&"uninstall --user -y --app --delete-data org.example.One".to_owned()));
    assert!(!calls.iter().any(|c| c.contains("org.example.Two")));
}

/// "Update apps by themselves": the apps with an update that do not run are updated one
/// at a time; what runs is asked before each (Gamma is opened meanwhile).
#[test]
fn closed_apps_are_updated_without_a_window() {
    let dir = Scratch::new("auto");
    let body = r#"case "$1" in
remote-ls) printf 'org.example.Alpha\t2\t1 MB\norg.example.Beta\t2\t1 MB\norg.example.Gamma\t2\t1 MB\n' ;;
ps) echo org.example.Beta; [ -e "$D/updated" ] && echo org.example.Gamma ;;
update) touch "$D/updated" ;;
esac
exit 0"#;
    let program = stand_in(&dir, body);
    let ui = Ui::start(&dir, program);
    let asked = crate::auto::update_closed(&ui.flatpak, &ui.woken, Duration::from_secs(20));
    assert_eq!(asked, 1);
    let calls = dir.calls();
    let updates: Vec<&String> = calls.iter().filter(|c| c.starts_with("update")).collect();
    assert_eq!(updates, ["update --user -y --app org.example.Alpha"]);
    assert_eq!(calls.iter().filter(|c| c.starts_with("ps")).count(), 3);
}

/// What flatpak cannot say changes nothing and does not hang: no list of updates, or no
/// word on what runs.
#[test]
fn a_query_that_fails_updates_nothing() {
    for (name, body) in [
        ("auto-nolist", "exit 1"),
        (
            "auto-nops",
            "case \"$1\" in remote-ls) printf 'org.example.Alpha\\t2\\t1 MB\\n' ;; *) exit 1 ;; esac",
        ),
    ] {
        let dir = Scratch::new(name);
        let program = stand_in(&dir, body);
        let ui = Ui::start(&dir, program);
        let asked = crate::auto::update_closed(&ui.flatpak, &ui.woken, Duration::from_secs(20));
        assert_eq!(asked, 0, "{name}");
        assert!(!dir.calls().iter().any(|c| c.starts_with("update")));
    }
}
