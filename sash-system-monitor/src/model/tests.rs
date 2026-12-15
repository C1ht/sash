// SPDX-License-Identifier: Apache-2.0

//! Grouping, sorting and search, on made-up processes.

use super::*;

pub fn entry(id: &str, name: &str, exec: &str) -> sash_ui::desktop::DesktopEntry {
    let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon=x\n");
    sash_ui::desktop::parse(text.as_bytes(), id, "", None).expect("an entry")
}

pub fn apps() -> Apps {
    Apps::from_entries(vec![
        entry("org.blender.Blender.desktop", "Blender", "blender %F"),
        entry("firefox.desktop", "Browser", "/usr/bin/firefox %u"),
        entry(
            "org.kde.krita.desktop",
            "Krita",
            "flatpak run org.kde.krita",
        ),
        entry("python-thing.desktop", "Thing", "python3 thing.py"),
    ])
}

#[allow(clippy::too_many_arguments)]
pub fn process(pid: i32, ppid: i32, comm: &str, uid: u32, cpu: f64, memory: u64) -> Process {
    Process {
        pid,
        ppid,
        start: 100 + pid as u64,
        uid,
        comm: comm.as_bytes().to_vec(),
        exe: None,
        cmdline: comm.as_bytes().to_vec(),
        flatpak: None,
        state: b'S',
        threads: 2,
        nice: 0,
        cpu,
        memory,
        disk: (uid == 1000).then_some(0.0),
        graphics: None,
        started_at: None,
    }
}

fn name(row: &Row) -> String {
    // Test-only: the names here are our own made-up ones.
    let mut out = String::new();
    for c in [
        "Blender",
        "Browser",
        "Krita",
        "Sound",
        "Window manager",
        "bash",
        "kworker",
        "Network",
        "Thing",
        "python3",
    ] {
        if row.name == ClientText::from(c) {
            out = c.to_owned();
        }
    }
    out
}

fn sample() -> Vec<Process> {
    let mut krita = process(40, 2, "krita", 1000, 3.0, 900);
    krita.flatpak = Some("org.kde.krita".into());
    vec![
        process(2, 1, "systemd", 1000, 0.0, 10),
        process(10, 2, "blender", 1000, 14.2, 3_200),
        process(11, 10, "blender", 1000, 1.0, 100),
        process(20, 2, "firefox", 1000, 3.1, 2_400),
        // Firefox's content process, named otherwise, belongs to it by parentage.
        process(21, 20, "Web Content", 1000, 1.9, 612),
        process(30, 2, "pipewire", 1000, 0.2, 30),
        process(31, 2, "sash-wm", 1000, 2.0, 300),
        process(32, 2, "bash", 1000, 0.0, 5),
        // A shell started from the terminal is not an app (bash is generic).
        process(33, 32, "python3", 1000, 0.1, 5),
        krita,
        // Root's network service is listed (system) but not the user's.
        process(50, 1, "NetworkManager", 0, 0.1, 20),
        // Another person's processes are left out.
        process(60, 1, "firefox", 1001, 50.0, 9_000),
    ]
}

#[test]
fn apps_take_their_children_and_others_are_background() {
    let apps = apps();
    let rows = rows(&sample(), &apps, &Matcher::new(&apps), 1000);
    let apps_rows: Vec<&Row> = rows.iter().filter(|r| r.group == Group::Apps).collect();
    assert_eq!(apps_rows.len(), 3, "Blender, Browser and Krita");
    let browser = rows.iter().find(|r| name(r) == "Browser").unwrap();
    assert_eq!(browser.members.len(), 2);
    assert_eq!(browser.main.pid(), 20, "the first process leads");
    assert!((browser.cpu - 5.0).abs() < 1e-9);
    assert_eq!(browser.memory, 3_012);
    let krita = rows.iter().find(|r| name(r) == "Krita").unwrap();
    assert_eq!(krita.members.len(), 1, "matched by its Flatpak id");
    // Nobody else's firefox: pid 60 is in no row.
    assert!(
        rows.iter()
            .all(|r| r.members.iter().all(|m| m.target.pid() != 60))
    );
    let wm = rows.iter().find(|r| name(r) == "Window manager").unwrap();
    assert_eq!(wm.group, Group::Background);
    assert!(wm.program == Some(ClientText::from("sash-wm")));
    assert_eq!(wm.needed.map(|n| n.title), Some("End the window manager?"));
    let network = rows.iter().find(|r| name(r) == "Network").unwrap();
    assert!(!network.own, "root's process is not the user's");
    assert_eq!(
        network.needed, None,
        "nothing to warn about: it cannot be ended"
    );
    // python3 under bash is background, never the "Thing" app (generic program).
    assert!(
        rows.iter()
            .any(|r| name(r) == "python3" && r.group == Group::Background)
    );
    assert!(!rows.iter().any(|r| name(r) == "Thing"));
}

#[test]
fn busiest_first_apps_before_background() {
    let apps = apps();
    let mut all = rows(&sample(), &apps, &Matcher::new(&apps), 1000);
    sort(&mut all, Column::Cpu);
    let names: Vec<String> = all.iter().take(3).map(name).collect();
    assert_eq!(names, ["Blender", "Browser", "Krita"]);
    assert!(
        all.iter()
            .skip_while(|r| r.group == Group::Apps)
            .all(|r| r.group == Group::Background)
    );
    assert_eq!(
        name(&all[3]),
        "Window manager",
        "the busiest background process"
    );
    sort(&mut all, Column::Memory);
    assert_eq!(name(&all[0]), "Blender");
    assert_eq!(name(&all[1]), "Browser");
    // Within an app, its first process stays first.
    let browser = all.iter().find(|r| name(r) == "Browser").unwrap();
    assert_eq!(browser.members[0].target.pid(), 20);
}

#[test]
fn search_and_filter() {
    let apps = apps();
    let all = rows(&sample(), &apps, &Matcher::new(&apps), 1000);
    let total = all.iter().map(|r| r.members.len()).sum::<usize>();
    let s = shown(&all, Filter::All, "");
    assert_eq!((s.processes, s.of), (total, total));
    let s = shown(&all, Filter::All, "BLEN");
    assert_eq!(s.rows.len(), 1);
    assert_eq!(s.processes, 2);
    assert_eq!(s.of, total);
    // A background process is found by its program as well as its friendly name.
    assert_eq!(shown(&all, Filter::All, "pipewire").rows.len(), 1);
    assert_eq!(shown(&all, Filter::All, "sound").rows.len(), 1);
    // A child process's name finds its app.
    assert_eq!(shown(&all, Filter::All, "web content").rows.len(), 1);
    assert!(shown(&all, Filter::All, "photoshop").rows.is_empty());
    assert!(
        shown(&all, Filter::Apps, "")
            .rows
            .iter()
            .all(|r| r.group == Group::Apps)
    );
    assert!(
        shown(&all, Filter::Background, "")
            .rows
            .iter()
            .all(|r| r.group == Group::Background)
    );
    assert_eq!(
        match_line(3, 398),
        "3 of 398 processes match. The totals above are for the whole system."
    );
}

#[test]
fn the_desktop_needs_list() {
    for program in [
        "sash-wm",
        "sash-shell",
        "Xwayland",
        "pipewire",
        "systemd",
        "dbus-broker",
    ] {
        let n = needed(program.as_bytes()).expect(program);
        assert!(n.title.ends_with('?'));
        assert!(!n.text.is_empty() && !n.button.is_empty());
    }
    assert_eq!(needed(b"blender"), None);
    assert_eq!(needed(b"sash-wm2"), None);
    let wm = needed(b"sash-wm").unwrap();
    assert_eq!(wm.button, "End it and log out");
    assert_eq!(
        wm.text,
        "It draws every window on the screen. Ending it closes all your apps and logs \
         you out, and anything unsaved is lost."
    );
}

#[test]
fn who_is_listed() {
    assert!(listed(1000, 1000));
    assert!(listed(0, 1000));
    assert!(listed(999, 1000));
    assert!(listed(NOBODY, 1000));
    assert!(!listed(1001, 1000));
}

/// Hostile parentage (a loop, a deep chain) never hangs.
#[test]
fn parent_loops_end() {
    let apps = apps();
    let mut ps = vec![
        process(5, 6, "a", 1000, 0.0, 1),
        process(6, 5, "b", 1000, 0.0, 1),
    ];
    for i in 0..500 {
        ps.push(process(100 + i, 99 + i, "deep", 1000, 0.0, 1));
    }
    let r = rows(&ps, &apps, &Matcher::new(&apps), 1000);
    assert_eq!(r.iter().map(|r| r.members.len()).sum::<usize>(), ps.len());
}
