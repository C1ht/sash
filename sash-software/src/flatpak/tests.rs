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
    let list = "list --user --app --columns=application,version,origin".to_owned();
    let updates = "remote-ls --user --updates --app --columns=application,version".to_owned();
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
list) printf 'org.example.Alpha\t1.2\tflathub\norg.example.Beta\t\tflathub\n-bad\t1\tflathub\n\n' ;;
remote-ls) printf 'org.example.Beta\t2.0\n' ;;
info) printf '[Application]\nname=org.example.Alpha\n\n[Context]\nshared=network;ipc;\nsockets=wayland;\ndevices=dri;\nfilesystems=xdg-download;\n' ;;
remote-info) printf '[Application]\nname=org.example.Gamma\n\n[Context]\nshared=ipc;\ndevices=all;\nfilesystems=host;\n' ;;
esac"#;
    let program = stand_in(&dir, body);
    let mut ui = Ui::start(&dir, program);

    ui.flatpak.send(Request::Installed);
    let Reply::Installed(list) = ui.wait("Installed", |r| matches!(r, Reply::Installed(_))) else {
        unreachable!()
    };
    let ids: Vec<&str> = list.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["org.example.Alpha", "org.example.Beta"]);
    assert!(list[0].1 == ClientText::from("1.2"));
    assert!(list[1].1.is_empty());

    ui.flatpak.send(Request::Updates);
    let updates = ui.wait("Updates", |r| matches!(r, Reply::Updates(_)));
    assert!(updates == Reply::Updates(vec!["org.example.Beta".into()]));

    // Installed: `info`; not installed: `remote-info` with the full ref.
    ui.flatpak
        .send(Request::Permissions("org.example.Alpha".into()));
    let alpha = ui.wait("Permissions", |r| matches!(r, Reply::Permissions(..)));
    assert!(
        alpha
            == Reply::Permissions(
                "org.example.Alpha".into(),
                Permissions {
                    files: Files::Folders(vec![Folder::Downloads]),
                    network: true,
                    devices: Devices::Graphics,
                }
            )
    );
    ui.flatpak
        .send(Request::Permissions("org.example.Gamma".into()));
    let gamma = ui.wait("Permissions", |r| matches!(r, Reply::Permissions(..)));
    let Reply::Permissions(_, gamma) = gamma else {
        unreachable!()
    };
    assert_eq!(gamma.files, Files::Host);
    assert_eq!(gamma.devices, Devices::All);
    assert!(gamma.works_offline());

    assert_eq!(
        dir.calls(),
        [
            "list --user --app --columns=application,version,origin".to_owned(),
            "remote-ls --user --updates --app --columns=application,version".to_owned(),
            "info --user --show-metadata org.example.Alpha".to_owned(),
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
    assert!(p.network && !p.works_offline());
    assert_eq!(p.devices, Devices::Graphics);
    assert_eq!(
        p.describe(),
        [
            "Files: your home folder",
            "Network: yes",
            "Devices: graphics"
        ]
    );

    let p = parse_metadata(
        "[Context]\nfilesystems=xdg-download/Made-up:create;xdg-documents;/var/lib/flatpak/app:ro;xdg-download;\ndevices=input;dri;shm;\n",
    );
    assert_eq!(
        p.files,
        Files::Folders(vec![Folder::Documents, Folder::Downloads, Folder::Other])
    );
    assert_eq!(p.devices, Devices::Some);
    assert_eq!(
        p.describe()[0],
        "Files: Documents, Downloads, other folders"
    );

    let p =
        parse_metadata("[Context]\nshared=ipc;\ndevices=all;dri;\nfilesystems=host-os:ro;home;\n");
    assert_eq!(p.files, Files::Host);
    assert_eq!(p.devices, Devices::All);
    assert!(p.works_offline());

    let none = parse_metadata("not a key file\x00");
    assert_eq!(none, Permissions::default());
    assert_eq!(
        none.describe(),
        ["Files: none", "Network: none", "Devices: none"]
    );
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
        ["list --user --app --columns=application,version,origin"]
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
        Reply::Installed(vec![(
            "org.example.MarkerApp".into(),
            ClientText::from("marker-version"),
        )]),
        Reply::Updates(vec!["org.example.MarkerApp".into()]),
        Reply::Permissions("org.example.MarkerApp".into(), Permissions::default()),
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
    let installed = parse_installed(b"org.example.A\t1\tflathub\norg.example.A\t2\tother\nx\n");
    assert_eq!(installed.len(), 1);
    assert_eq!(
        parse_updates(b"org.example.B\t2\n\norg.example.B\t2\n"),
        ["org.example.B"]
    );
    assert!(looks_offline(b"error: [6] Could not resolve hostname"));
    assert!(!looks_offline(
        b"error: Nothing matches org.example.Nope in remote flathub"
    ));
}
