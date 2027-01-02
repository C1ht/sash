// SPDX-License-Identifier: Apache-2.0

//! System monitor's window as drawn and driven (CPU, no compositor): goldens of the
//! processes page (dark and light), the details pane of a window that is not
//! responding, the CPU page, the Graphics and Disks pages, the warning and a search
//! with no match (SASH_UI_BLESS=1 writes them, each looked at before it is kept);
//! every control named; search, filters and sorting; the warning before ending what
//! the desktop needs; refusals for another user's process; priorities; the menu (where
//! it opens, its goldens); and the rule that a reading waits until the last one was
//! drawn. Everything runs on made-up processes with a made-up lookup: no real process
//! is ever signalled.

use std::{collections::HashMap, path::PathBuf, sync::Mutex, time::Duration};

use sash_system_monitor::{
    app::{MIN_WINDOW, MonitorApp, Page, Span},
    model::{Column, Filter, RowKey},
    os::{Lookup, Target},
    proc::MemInfo,
    system::{Drive, Gpu, Interface, Process, Sampler, Snapshot, Vendor},
};
use sash_ui::{
    Canvas, Input, Key, Pointer, Rect, View, apps::Apps, icon::IconLoader, window_bar::Place,
};

const SIZE: (i32, i32) = (1500, 978);
const USER: u32 = 1000;
/// 2025-12-15 13:02:00 UTC, in UTC.
const NOW: i64 = 1_765_803_720;
const BOOT: i64 = NOW - 3 * 86_400 - 4 * 3600;
const GB: u64 = 1024 * 1024 * 1024;
const MB: u64 = 1024 * 1024;

fn entry(id: &str, name: &str, exec: &str) -> sash_ui::desktop::DesktopEntry {
    let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n");
    sash_ui::desktop::parse(text.as_bytes(), id, "", None).expect("an entry")
}

fn apps() -> Apps {
    Apps::from_entries(vec![
        entry("org.blender.Blender.desktop", "Blender", "blender %F"),
        entry("firefox.desktop", "Browser", "firefox %u"),
        entry(
            "org.kde.krita.desktop",
            "Krita",
            "flatpak run org.kde.krita",
        ),
        entry("music.desktop", "Music", "music-player"),
        entry("code.desktop", "Code", "code %F"),
    ])
}

#[allow(clippy::too_many_arguments)]
fn process(
    pid: i32,
    ppid: i32,
    comm: &str,
    uid: u32,
    cpu: f64,
    memory: u64,
    disk: f64,
    graphics: Option<f64>,
) -> Process {
    Process {
        pid,
        ppid,
        start: 1000 + pid as u64,
        uid,
        comm: comm.as_bytes().to_vec(),
        exe: Some(PathBuf::from(format!("/usr/bin/{comm}"))),
        cmdline: format!("/usr/bin/{comm} --made-up").into_bytes(),
        flatpak: None,
        state: b'S',
        threads: 24,
        nice: 0,
        cpu,
        memory,
        disk: (uid == USER).then_some(disk),
        graphics,
        started_at: Some(NOW - 3600 - pid as i64 * 7),
    }
}

fn processes() -> Vec<Process> {
    let mut krita = process(51877, 2, "krita", USER, 3.0, 900 * MB, 0.0, Some(0.4));
    krita.flatpak = Some("org.kde.krita".into());
    krita.exe = Some(PathBuf::from("/app/bin/krita"));
    let mut out = vec![
        process(2, 1, "systemd", USER, 0.0, 12 * MB, 0.0, None),
        process(
            100,
            2,
            "blender",
            USER,
            14.2,
            3 * GB + 200 * MB,
            0.0,
            Some(6.1),
        ),
        process(200, 2, "firefox", USER, 3.1, 2 * GB, 96_000.0, Some(1.2)),
        process(201, 200, "Web Content", USER, 1.9, 612 * MB, 0.0, None),
        process(202, 200, "Web Content", USER, 0.2, 148 * MB, 0.0, None),
        process(203, 200, "GPU Process", USER, 0.7, 286 * MB, 0.0, Some(1.2)),
        process(300, 2, "music-player", USER, 0.9, 438 * MB, 0.0, None),
        process(400, 2, "code", USER, 1.2, 1300 * MB, 2_000.0, None),
        krita,
        process(10, 1, "sash-wm", USER, 2.4, 310 * MB, 0.0, Some(4.0)),
        process(11, 10, "sash-shell", USER, 0.4, 120 * MB, 0.0, None),
        process(12, 2, "pipewire", USER, 0.3, 30 * MB, 0.0, None),
        process(13, 10, "Xwayland", USER, 0.1, 80 * MB, 0.0, None),
        process(500, 1, "NetworkManager", 0, 0.1, 20 * MB, 0.0, None),
        process(501, 1, "bluetoothd", 0, 0.0, 6 * MB, 0.0, None),
        // Another person's: never listed.
        process(600, 1, "firefox", 1001, 40.0, 4 * GB, 0.0, None),
    ];
    for i in 0..60 {
        out.push(process(
            700 + i,
            2,
            &format!("helper-{i}"),
            USER,
            0.0,
            (i as u64 + 1) * MB,
            0.0,
            None,
        ));
    }
    out
}

fn snapshot(step: usize) -> Snapshot {
    let wave = |phase: f64| 0.3 + 0.2 * ((step as f64 / 6.0 + phase).sin());
    let busy = 1.0 + 0.5 * (step as f64 / 5.0).sin();
    let mut processes = processes();
    for p in &mut processes {
        p.cpu *= busy;
        p.memory = (p.memory as f64 * (1.0 + 0.1 * (step as f64 / 9.0).sin())) as u64;
    }
    Snapshot {
        processes,
        cpu: wave(0.0),
        cores: (0..12).map(|c| wave(c as f64)).collect(),
        physical_cores: 6,
        memory: MemInfo {
            total: 32 * GB,
            free: 8 * GB,
            available: 19 * GB,
            buffers: 0,
            cached: 7 * GB,
            reclaimable: 0,
            shmem: 200 * MB,
            anon: 9 * GB,
            swap_total: 8 * GB,
            swap_free: 8 * GB - 300 * MB,
        },
        disk_read: 400_000.0 * wave(1.0),
        disk_written: 1_000_000.0 * wave(2.0),
        drives: vec![
            Drive {
                mount: "/".into(),
                device: "nvme0n1p2".into(),
                disk: Some("nvme0n1".into()),
                removable: false,
                rotational: false,
                usb: false,
                total: 500 * GB,
                used: 288 * GB,
                read: 400_000.0,
                written: 1_000_000.0,
                temperature: Some(41.0),
            },
            Drive {
                mount: "/home".into(),
                device: "sda1".into(),
                disk: Some("sda".into()),
                removable: false,
                rotational: true,
                usb: false,
                total: 2000 * GB,
                used: 900 * GB,
                read: 0.0,
                written: 12_000.0,
                temperature: None,
            },
        ],
        net_in: 1_200_000.0 * wave(3.0),
        net_out: 90_000.0 * wave(4.0),
        interfaces: vec![Interface {
            name: "enp8s0".into(),
            wireless: false,
            connected: true,
            received: 1_200_000.0,
            sent: 90_000.0,
            received_total: 0,
            sent_total: 0,
            address: Some("192.168.1.20".parse().unwrap()),
        }],
        load: 1.42,
        threads: 2104,
        pressure: Some(0.0),
        uptime: (NOW - BOOT) as f64,
        speed: Some(3.42),
        temperature: Some(54.0),
        gpus: vec![Gpu {
            card: "card1".into(),
            vendor: Vendor::Amd,
            busy: Some(8.0 + 6.0 * wave(5.0)),
            memory_used: Some(1900 * MB),
            memory_total: Some(12 * GB),
            temperature: Some(47.0),
            power: Some(38.0),
            screens: 2,
            bus: None,
        }],
        first: step == 0,
    }
}

/// A made-up /proc for the checks before an action: every made-up process with its
/// start time and owner.
struct FakeLookup(HashMap<i32, (u64, u32)>);

impl Lookup for FakeLookup {
    fn now(&self, pid: i32) -> Option<(u64, u32)> {
        self.0.get(&pid).copied()
    }

    fn user(&self) -> u32 {
        USER
    }
}

fn loader() -> IconLoader {
    let root = std::env::temp_dir().join(format!("sash-monitor-icons-{}", std::process::id()));
    let theme = root.join("hicolor");
    std::fs::create_dir_all(&theme).unwrap();
    std::fs::write(
        theme.join("index.theme"),
        "[Icon Theme]\nName=hicolor\nDirectories=\n",
    )
    .unwrap();
    IconLoader::new(vec![root], Vec::new(), "hicolor", false)
}

fn app() -> MonitorApp {
    app_with(None)
}

/// The app after a minute of readings, `chosen` selected before them (its pane's
/// charts fill as they come).
fn app_with(chosen: Option<i32>) -> MonitorApp {
    let lookup: HashMap<i32, (u64, u32)> = processes()
        .iter()
        .map(|p| (p.pid, (p.start, p.uid)))
        .collect();
    let names: HashMap<u32, Vec<u8>> = [(USER, b"alex".to_vec()), (0, b"root".to_vec())].into();
    let mut app = MonitorApp::new(apps(), USER)
        .with_loader(loader())
        .with_wall(NOW, 0)
        .with_user_names(names)
        .with_lookup(Box::new(FakeLookup(lookup)))
        .with_lowest_nice(20)
        .without_acting();
    app.set_size(SIZE);
    app.set_snapshot(snapshot(0));
    if let Some(pid) = chosen {
        app.select(Some(key_of(&app, pid)));
    }
    for step in 1..60 {
        app.set_snapshot(snapshot(step));
    }
    app
}

fn render(app: &mut MonitorApp, scale: f32) -> (Vec<u8>, u32, u32) {
    app.set_scale(scale);
    let size = app.ui.logical_size();
    let (w, h) = (
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
    );
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
        .expect("canvas")
        .with_scale(scale);
    canvas.clear();
    app.ui.draw(&mut canvas);
    (pixels, w, h)
}

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("png header")
            .write_image_data(pixels)
            .expect("png data");
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)"),
    ));
    let mut reader = decoder.read_info().expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    let mut off = 0usize;
    let mut worst = 0u8;
    for (a, b) in pixels.chunks(4).zip(data.chunks(4)) {
        let d = a
            .iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        off += usize::from(d > 2);
        worst = worst.max(d);
    }
    assert!(
        off <= (w * h) as usize / 200 && worst <= 32,
        "{name}: {off} off, worst {worst}"
    );
}

fn send(app: &mut MonitorApp, input: Input) {
    let _ = View::input(&mut app.ui, input, Duration::ZERO);
    app.react(None);
}

fn click(app: &mut MonitorApp, name: &str) {
    let node = app
        .control(name)
        .unwrap_or_else(|| panic!("a control named {name}"));
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    send(app, Input::Pointer(Pointer::Motion { x, y }));
    send(app, Input::Pointer(Pointer::Press { x, y }));
    send(app, Input::Pointer(Pointer::Release { x, y }));
}

/// Presses a row of the menu behind the three dots.
fn from_menu(app: &mut MonitorApp, name: &str) {
    click(app, "Menu");
    click(app, name);
}

fn bar(app: &mut MonitorApp, buttons: Option<i32>, focused: bool) {
    app.set_bar(Place { buttons, focused });
}

fn type_text(app: &mut MonitorApp, text: &str) {
    click(app, "Search processes");
    send(app, Input::Text(text.into()));
}

fn key_of(app: &MonitorApp, pid: i32) -> RowKey {
    app.rows()
        .iter()
        .find(|r| r.main.pid() == pid)
        .map(|r| r.key.clone())
        .unwrap_or_else(|| RowKey::Process(Target::new(pid, 1000 + pid as u64).unwrap()))
}

/// The goldens share the process's clock setting and transparency: one at a time.
static GOLDENS: Mutex<()> = Mutex::new(());

#[test]
fn goldens() {
    let _one = GOLDENS.lock().unwrap();
    // The processes page, Blender chosen, the Browser opened.
    let mut a = app_with(Some(100));
    a.expand(key_of(&a, 200));
    let (p, w, h) = render(&mut a, 1.0);
    golden("monitor-processes-dark-x1", &p, w, h);

    let mut light = app_with(Some(100));
    light.set_value_for_tests("appearance", "light");
    let (p, w, h) = render(&mut light, 1.0);
    golden("monitor-processes-light-x1", &p, w, h);

    // Krita has not answered for 42 seconds.
    let mut a = app_with(Some(51877));
    a.set_not_responding(51877, Duration::from_secs(42), true);
    let (p, w, h) = render(&mut a, 1.0);
    golden("monitor-not-responding-dark-x1", &p, w, h);

    for (page, name) in [
        (Page::Cpu, "cpu"),
        (Page::Memory, "memory"),
        (Page::Disks, "disks"),
        (Page::Graphics, "graphics"),
    ] {
        let mut a = app();
        a.go(page);
        let (p, w, h) = render(&mut a, 1.0);
        golden(&format!("monitor-{name}-dark-x1"), &p, w, h);
    }

    // The warning before ending the window manager.
    let mut a = app();
    let wm = key_of(&a, 10);
    a.select(Some(wm.clone()));
    a.end(&wm, false);
    let (p, w, h) = render(&mut a, 1.0);
    golden("monitor-warning-dark-x1", &p, w, h);

    // A search with no match.
    let mut a = app();
    a.set_search("photoshop");
    let (p, w, h) = render(&mut a, 1.0);
    golden("monitor-no-match-dark-x1", &p, w, h);
}

#[test]
fn every_control_is_named() {
    let mut a = app();
    a.select(Some(key_of(&a, 51877)));
    a.set_not_responding(51877, Duration::from_secs(42), true);
    assert!(a.ui.issues().is_empty(), "processes: {:?}", a.ui.issues());
    for name in [
        "Search processes",
        "All",
        "Apps",
        "Background",
        "End task",
        "Details pane",
        "Processes",
        "CPU",
        "Memory",
        "Disks",
        "Network",
        "Graphics",
        "Startup apps",
        "Sort by cpu",
        "Sort by memory",
        "Keep waiting",
        "Force quit",
        "Low",
        "Normal",
        "High",
        "Show in Files",
        "Blender",
        "Krita",
        "Window manager",
        "Show the processes of Browser",
    ] {
        assert!(a.control(name).is_some(), "{name} is there");
    }
    assert!(
        a.control("Sort by network").is_none(),
        "network does not sort"
    );
    for page in [
        Page::Cpu,
        Page::Memory,
        Page::Disks,
        Page::Network,
        Page::Graphics,
        Page::Startup,
    ] {
        a.go(page);
        assert!(a.ui.issues().is_empty(), "{page:?}: {:?}", a.ui.issues());
    }
    // End task is there for a chosen process, on the Processes page.
    a.select(Some(key_of(&a, 400)));
    a.go(Page::Cpu);
    assert!(a.control("End task").is_none());
    a.go(Page::Processes);
    assert!(a.control("End task").is_some());
    a.select(None);
    assert!(a.control("End task").is_none());
    let wm = key_of(&a, 10);
    a.end(&wm, false);
    assert!(a.ui.issues().is_empty(), "warning: {:?}", a.ui.issues());
    assert!(a.control("End it and log out").is_some());
}

#[test]
fn search_filters_and_sorting() {
    let mut a = app();
    let all = a.shown();
    // 15 of the made-up processes plus 60 helpers are listed (not the other user's).
    assert_eq!(all.of, 75);
    type_text(&mut a, "web");
    let s = a.shown();
    assert_eq!(
        s.rows.len(),
        1,
        "the Browser, by its content process's name"
    );
    assert_eq!((s.processes, s.of), (4, 75));
    a.set_search("photoshop");
    assert!(a.shown().rows.is_empty());
    click(&mut a, "Clear the search");
    assert_eq!(a.shown().rows.len(), all.rows.len());
    click(&mut a, "Apps");
    assert_eq!(a.filter, Filter::Apps);
    assert!(a.shown().rows.iter().all(|r| r.entry.is_some()));
    click(&mut a, "Background");
    assert!(a.shown().rows.iter().all(|r| r.entry.is_none()));
    click(&mut a, "All");
    click(&mut a, "Sort by memory");
    assert_eq!(a.column, Column::Memory);
    let first = &a.shown().rows[0];
    assert_eq!(first.main.pid(), 100, "Blender uses the most memory");
    // Show more pages down the long background list.
    let before = a.shown().rows.len();
    let more =
        a.ui.semantics()
            .into_iter()
            .find_map(|s| match s.name? {
                sash_ui::Text::Own(o) if o.starts_with("Show ") && o.ends_with(" more") => {
                    Some(o.to_string())
                }
                _ => None,
            })
            .expect("a Show more row");
    click(&mut a, &more);
    assert_eq!(a.shown().rows.len(), before);
    assert!(a.control("Blender").is_none(), "scrolled past the apps");
}

#[test]
fn ending_what_the_desktop_needs_asks_first() {
    let mut a = app();
    let wm = key_of(&a, 10);
    a.select(Some(wm.clone()));
    click(&mut a, "End task");
    let w = a.warning.as_ref().expect("a warning");
    assert_eq!(w.needed.title, "End the window manager?");
    assert_eq!(a.ui.focused(), a.control("Cancel"), "Cancel is the default");
    assert!(a.acted.is_empty(), "nothing sent before the answer");
    click(&mut a, "Cancel");
    assert!(a.warning.is_none());
    assert!(a.acted.is_empty());
    click(&mut a, "End task");
    click(&mut a, "End it and log out");
    assert_eq!(a.acted, ["Terminate 10"]);
    // An app ends at once, all its processes.
    a.acted.clear();
    let browser = key_of(&a, 200);
    a.end(&browser, false);
    assert!(a.warning.is_none());
    let mut sent = a.acted.clone();
    sent.sort();
    assert_eq!(
        sent,
        [
            "Terminate 200",
            "Terminate 201",
            "Terminate 202",
            "Terminate 203"
        ]
    );
}

#[test]
fn another_users_process_is_refused() {
    let mut a = app();
    let nm = key_of(&a, 500);
    a.select(Some(nm.clone()));
    let end = a.control("End task").unwrap();
    assert!(
        a.ui.semantics().iter().any(|s| s.id == end && s.disabled),
        "End task is off for root's process"
    );
    a.end(&nm, true);
    a.pause(&nm, true);
    a.set_priority(&nm, sash_system_monitor::os::Priority::Low);
    assert!(a.acted.is_empty(), "nothing was sent: {:?}", a.acted);
    assert_eq!(a.note, Some("Only your own processes can be paused."));
    let menu = a.menu_rows(&nm, false);
    let on: Vec<&str> = menu
        .iter()
        .filter(|(_, on)| *on)
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(on, ["Copy details", "Details"]);
    // A process that ended (another start time) is refused as gone.
    let stale = RowKey::Process(Target::new(12, 5).unwrap());
    a.end(&stale, false);
    assert!(a.acted.is_empty());
}

#[test]
fn not_responding_keep_waiting_and_force_quit() {
    let mut a = app();
    let krita = key_of(&a, 51877);
    a.select(Some(krita.clone()));
    assert!(a.control("Keep waiting").is_none());
    a.set_not_responding(51877, Duration::from_secs(6), true);
    assert!(a.silent_for(&a.row(&krita).unwrap()).is_some());
    click(&mut a, "Keep waiting");
    assert!(a.control("Keep waiting").is_none(), "the note goes");
    assert!(
        a.silent_for(&a.row(&krita).unwrap()).is_some(),
        "still not responding"
    );
    let mut b = app();
    b.select(Some(key_of(&b, 51877)));
    b.set_not_responding(51877, Duration::from_secs(6), true);
    click(&mut b, "Force quit");
    assert_eq!(b.acted, ["Kill 51877"]);
}

#[test]
fn priorities_follow_the_limit() {
    let mut a = app();
    let code = key_of(&a, 400);
    a.select(Some(code.clone()));
    let disabled = |a: &MonitorApp, name: &str| {
        let id = a.control(name).unwrap();
        a.ui.semantics().iter().any(|s| s.id == id && s.disabled)
    };
    assert!(!disabled(&a, "Low"));
    assert!(disabled(&a, "High"), "raising needs privileges");
    click(&mut a, "Low");
    assert_eq!(a.acted, ["Low 400"]);
    let rows = a.menu_rows(&code, true);
    assert!(rows.contains(&("High".into(), false)));
    assert!(rows.contains(&("Low".into(), true)));
    // With a nice limit that allows it, High works.
    let mut b = app().with_lowest_nice(-10);
    b.select(Some(key_of(&b, 400)));
    assert!(!disabled(&b, "High"));
}

#[test]
fn the_menu_has_every_action() {
    let mut a = app();
    let code = key_of(&a, 400);
    let rows = a.menu_rows(&code, false);
    let names: Vec<&str> = rows.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "End task",
            "Force quit",
            "Pause",
            "Priority",
            "Show in Files",
            "Copy details",
            "Details"
        ]
    );
    assert!(
        rows.iter()
            .filter(|(n, _)| n != "Show in Files")
            .all(|(_, on)| *on)
    );
    let text = a.details_text(&a.row(&code).unwrap());
    assert_eq!(
        String::from_utf8(text).unwrap(),
        "Name: code\nProcess ID: 400\nUser: alex\nCommand: /usr/bin/code --made-up\n"
    );
}

/// A reading waits until what the last one changed was drawn: a window that is not
/// shown is not read again.
#[test]
fn readings_wait_for_the_window_to_be_drawn() {
    use sash_ui::app::App;
    let mut a = MonitorApp::new(apps(), USER)
        .with_loader(loader())
        .with_sampler(Sampler::system());
    a.set_size(SIZE);
    let _ = a.take_changes();
    a.drawn();
    assert!(a.on_tick());
    assert_eq!(a.samples, 1);
    assert!(
        !a.take_changes().rects().is_empty(),
        "the reading changed the page"
    );
    assert!(!a.on_tick(), "not drawn: no reading");
    assert!(!a.on_tick());
    assert_eq!(a.samples, 1);
    let (w, h) = (SIZE.0 as u32, SIZE.1 as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).unwrap();
    a.draw(1, &mut canvas);
    assert!(a.on_tick(), "drawn: read again");
    assert_eq!(a.samples, 2);
}

/// The app's own work for one reading of this machine and a rebuild (the measurement
/// in docs/plan.md): run with --ignored --nocapture in a release build.
#[test]
#[ignore = "a measurement"]
fn measure_a_reading() {
    let mut a = MonitorApp::new(Apps::scan(), sash_system_monitor::os::uid())
        .with_loader(loader())
        .with_sampler(Sampler::system());
    a.set_size(SIZE);
    let (w, h) = (SIZE.0 as u32, SIZE.1 as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut reading = Vec::new();
    let mut drawing = Vec::new();
    let cpu_before = cpu_time();
    let wall = std::time::Instant::now();
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        let t = std::time::Instant::now();
        a.drawn();
        a.on_tick();
        reading.push(t.elapsed());
        let t = std::time::Instant::now();
        let _ = a.take_changes();
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).unwrap();
        a.ui.draw(&mut canvas);
        drawing.push(t.elapsed());
    }
    let cpu = cpu_time() - cpu_before;
    reading.sort();
    drawing.sort();
    println!(
        "{} processes; reading p50 {:?} p95 {:?}; whole-window draw p50 {:?} p95 {:?}; \
         cpu {:?} for 30 readings over {:?}",
        a.rows().iter().map(|r| r.members.len()).sum::<usize>(),
        reading[15],
        reading[28],
        drawing[15],
        drawing[28],
        cpu,
        wall.elapsed()
    );
}

fn cpu_time() -> Duration {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    let f: Vec<u64> = rest
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    // utime and stime are fields 14 and 15; `rest` starts at field 3 (the state, not
    // a number, so it was filtered out).
    Duration::from_millis((f[10] + f[11]) * 10)
}

/// A right click on a row: the window's surface (tests: no compositor behind it).
const WINDOW: sash_ui::app::SurfaceId = 99;

fn event(a: &mut MonitorApp, ctl: &mut sash_ui::app::Ctl, input: Input) {
    use sash_ui::app::{App, Event};
    a.event(
        Event::Input {
            surface: WINDOW,
            input,
            now: Duration::ZERO,
        },
        ctl,
    );
}

/// The row under (x, y) (logical, the window's surface).
fn row_at(a: &MonitorApp, x: f64, y: f64) -> Rect {
    let node = a.ui.hit(x, y).expect("a row under the point");
    a.ui.tree().get(node).expect("node").rect()
}

/// The right-click menu opens with its top-left corner at the pointer, in the window
/// surface's coordinates, also when the list is scrolled: the anchor is the click
/// point and the menu is for the row now under it. The compositor is asked to flip
/// and slide it near the screen's edges (PopupSide::Corner).
#[test]
fn the_menu_opens_at_the_pointer() {
    use sash_ui::app::{Ctl, PopupSide};
    let (x, y) = (612.5, 431.5);
    let mut keys = Vec::new();
    for scrolled in [false, true] {
        let mut a = app();
        a.set_surface_for_tests(WINDOW);
        if scrolled {
            // Six rows down: another row is under the same point.
            a.scroll(34);
            a.scroll(34);
        }
        let row = row_at(&a, x, y);
        let mut ctl = Ctl::detached();
        event(&mut a, &mut ctl, Input::Pointer(Pointer::Motion { x, y }));
        event(&mut a, &mut ctl, Input::Pointer(Pointer::Menu { x, y }));
        let (key, spec, _) = a.open_menu_spec().expect("the menu opened");
        assert_eq!(spec.anchor, Rect::new(612, 431, 1, 1), "at the pointer");
        assert_eq!(spec.side, PopupSide::Corner);
        assert_eq!(spec.gap, 0);
        assert!(
            (144..=377).contains(&spec.size.0),
            "as wide as its content, within the other menus' 144..377"
        );
        assert_eq!(Some(&key), a.selected.as_ref(), "for the row clicked");
        // The row clicked is still the one under the point (selecting it rebuilt
        // the list without moving it).
        assert_eq!(row_at(&a, x, y), row);
        keys.push(key);
    }
    assert_ne!(keys[0], keys[1], "the scrolled list has another row there");
}

/// The Menu key opens the menu under the selected row (its content's left edge), the
/// first row with its focus ring; the Priority submenu and Back open in the same place.
#[test]
fn the_menu_key_opens_under_the_row_and_submenus_stay() {
    use sash_ui::{
        Key,
        app::{App, Ctl, Event},
    };
    let mut a = app();
    a.set_surface_for_tests(WINDOW);
    let mut ctl = Ctl::detached();
    let (x, y) = (612.5, 431.5);
    // A click selects the row and focuses it; then the Menu key.
    event(&mut a, &mut ctl, Input::Pointer(Pointer::Press { x, y }));
    event(&mut a, &mut ctl, Input::Pointer(Pointer::Release { x, y }));
    let row = row_at(&a, x, y);
    event(&mut a, &mut ctl, Input::Key(Key::Menu));
    let (_, spec, surface) = a.open_menu_spec().expect("the menu opened");
    let expected = Rect::new(row.x + 7, row.y, 1, row.h);
    assert_eq!(spec.anchor, expected, "under the row");
    // Priority: the submenu replaces the menu where it was.
    a.event(
        Event::Configured {
            surface,
            size: spec.size,
        },
        &mut ctl,
    );
    for _ in 0..3 {
        a.event(
            Event::Input {
                surface,
                input: Input::Key(Key::Down),
                now: Duration::ZERO,
            },
            &mut ctl,
        );
    }
    a.event(
        Event::Input {
            surface,
            input: Input::Key(Key::Enter),
            now: Duration::ZERO,
        },
        &mut ctl,
    );
    let (_, again, _) = a.open_menu_spec().expect("the submenu opened");
    assert_ne!(again.size, spec.size, "the priorities, not the menu");
    assert_eq!(again.anchor, expected, "in the same place");
}

/// Goldens of the open menu (dark and light): opaque on the raised surface with its
/// hairline, no focus ring (opened by the pointer). Only the menu's own words.
#[test]
fn menu_goldens() {
    use sash_ui::app::{App, Ctl, Event};
    let _one = GOLDENS.lock().unwrap();
    for (appearance, name) in [
        ("dark", "monitor-menu-dark-x1"),
        ("light", "monitor-menu-light-x1"),
    ] {
        let mut a = app();
        a.set_value_for_tests("appearance", appearance);
        a.set_surface_for_tests(WINDOW);
        let mut ctl = Ctl::detached();
        let (x, y) = (612.5, 431.5);
        event(&mut a, &mut ctl, Input::Pointer(Pointer::Menu { x, y }));
        let (_, spec, surface) = a.open_menu_spec().expect("the menu opened");
        a.event(
            Event::Configured {
                surface,
                size: spec.size,
            },
            &mut ctl,
        );
        let (w, h) = spec.size;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).unwrap();
        canvas.clear();
        a.draw(surface, &mut canvas);
        golden(name, &pixels, w, h);
    }
}

/// At scale 2 the anchor stays in logical pixels (the tree's rectangles already are):
/// it once went through a second division by the scale.
#[test]
fn the_menu_anchor_is_logical_at_scale_2() {
    use sash_ui::{Key, app::Ctl};
    let mut a = app();
    a.set_scale(2.0);
    a.set_surface_for_tests(WINDOW);
    let mut ctl = Ctl::detached();
    let (x, y) = (612.5, 431.5);
    event(&mut a, &mut ctl, Input::Pointer(Pointer::Press { x, y }));
    event(&mut a, &mut ctl, Input::Pointer(Pointer::Release { x, y }));
    let row = row_at(&a, x, y);
    event(&mut a, &mut ctl, Input::Key(Key::Menu));
    let (_, spec, _) = a.open_menu_spec().expect("the menu opened");
    assert_eq!(spec.anchor, Rect::new(row.x + 7, row.y, 1, row.h));
    event(&mut a, &mut ctl, Input::Pointer(Pointer::Menu { x, y }));
    let (_, spec, _) = a.open_menu_spec().expect("the menu opened");
    assert_eq!(spec.anchor, Rect::new(612, 431, 1, 1));
}

/// Draws the window at `w` x `h` (scale 1).
fn draw_at(ui: &mut sash_ui::Ui, w: i32, h: i32) -> Vec<u8> {
    let (w, h) = (w as u32, h as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    canvas.clear();
    ui.draw(&mut canvas);
    pixels
}

/// Windows of any size (owner, 2026-12-19): nothing shows outside its parent or the
/// window; with `reach`, Tab brings every control it stops at into view.
fn check_fits(ui: &mut sash_ui::Ui, what: &str, reach: bool) {
    let issues = ui.layout_issues();
    assert!(issues.is_empty(), "{what}: {issues:?}");
    if !reach {
        return;
    }
    let mut seen = Vec::new();
    for _ in 0..120 {
        ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
        let Some(f) = ui.focused() else { break };
        if seen.contains(&f) {
            break;
        }
        seen.push(f);
        assert!(
            ui.fully_shown(f),
            "{what}: control {} not in view: {:?}",
            seen.len(),
            ui.tree().get(f).map(|n| (n.frame(), n.clip()))
        );
    }
}

/// Sizes tiling can give: narrow, short, wide and short, and a size at the minimum.
const SIZES: [(i32, i32); 8] = [
    (360, 300),
    (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32),
    (400, 300),
    (640, 400),
    (720, 480),
    (900, 300),
    (2560, 400),
    (1280, 360),
];

#[test]
fn every_page_fits_any_window_size() {
    let _one = GOLDENS.lock().unwrap();
    for (w, h) in SIZES {
        for page in [
            "Processes",
            "CPU",
            "Memory",
            "Disks",
            "Network",
            "Graphics",
            "Startup apps",
        ] {
            let mut a = app_with(Some(100));
            a.set_size((w, h));
            if page != "Processes" {
                // From the sidebar, docked or shown over the page.
                if a.control(page).is_none() {
                    a.toggle_sidebar();
                }
                click(&mut a, page);
            }
            // Narrower than the minimum width the columns are cut (known limit).
            let reach = w >= MIN_WINDOW.0 as i32;
            check_fits(&mut a.ui, &format!("{page} at {w}x{h}"), reach);
            // With the sidebar hidden by hand, or shown over the page.
            a.toggle_sidebar();
            check_fits(&mut a.ui, &format!("{page} at {w}x{h}, toggled"), reach);
        }
    }
}

/// Goldens at small sizes: the list with fewer columns and the pane, the sidebar
/// and a resource page scrolled (looked at before keeping).
#[test]
fn small_window_goldens() {
    let _one = GOLDENS.lock().unwrap();
    let mut a = app_with(Some(100));
    a.set_size((640, 400));
    golden(
        "monitor-small-640x400-dark-x1",
        &draw_at(&mut a.ui, 640, 400),
        640,
        400,
    );
    let mut a = app_with(Some(100));
    a.set_size((900, 300));
    golden(
        "monitor-small-900x300-dark-x1",
        &draw_at(&mut a.ui, 900, 300),
        900,
        300,
    );
    click(&mut a, "CPU");
    a.ui.set_scroll_offset("monitor.cpu", 200);
    a.ui.set_scroll_offset("monitor.sidebar", 80);
    golden(
        "monitor-small-cpu-900x300-dark-x1",
        &draw_at(&mut a.ui, 900, 300),
        900,
        300,
    );
}

/// Collapsible sidebars (owner, 2026-12-19): the toggle button and Ctrl+B hide and
/// show the sidebar; its name and pressed state follow; Ctrl+B in the search field
/// toggles and types nothing.
#[test]
fn the_sidebar_toggles_by_click_and_by_key() {
    use sash_ui::{app::Ctl, sidebar::SidebarMode};
    let mut a = app();
    a.set_surface_for_tests(WINDOW);
    assert!(a.control("Startup apps").is_some());
    from_menu(&mut a, "Hide sidebar");
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    assert!(a.sidebar.hidden_by_hand());
    let toggle = a.control("Show sidebar").expect("renamed");
    assert_eq!(a.ui.is_on(toggle), Some(false));
    assert!(a.control("Startup apps").is_none(), "the sidebar is gone");
    let mut ctl = Ctl::detached();
    event(&mut a, &mut ctl, Input::Shortcut('b'));
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
    // In the search field.
    type_text(&mut a, "fire");
    event(&mut a, &mut ctl, Input::Shortcut('b'));
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    let field = a.control("Search processes").expect("field");
    assert_eq!(a.ui.field_text(field), Some("fire"), "nothing typed");
    assert_eq!(a.ui.focused(), Some(field), "the focus stays in the field");
}

/// Under 611 px the sidebar collapses by itself and comes back when the window grows,
/// unless the user hid it by hand (which survives any resize).
#[test]
fn the_sidebar_collapses_when_narrow_and_returns() {
    use sash_ui::sidebar::SidebarMode;
    let mut a = app();
    a.set_size((610, 400));
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden);
    assert!(!a.sidebar.hidden_by_hand());
    assert!(a.control("Show sidebar").is_some());
    a.set_size((611, 400));
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
    from_menu(&mut a, "Hide sidebar");
    a.set_size((500, 400));
    a.set_size((1500, 978));
    assert_eq!(
        a.sidebar.mode(),
        SidebarMode::Hidden,
        "the user's choice stays"
    );
}

/// In a narrow window the toggle shows the sidebar over the page, with the focus on
/// the chosen page; choosing a page, Escape or a press on the page beside it closes it.
#[test]
fn a_narrow_window_shows_the_sidebar_over_the_page() {
    use sash_ui::{Key, app::Ctl, sidebar::SidebarMode};
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut a = app();
    a.set_surface_for_tests(WINDOW);
    a.set_size((w, h));
    let mut ctl = Ctl::detached();
    event(&mut a, &mut ctl, Input::Shortcut('b'));
    assert_eq!(a.sidebar.mode(), SidebarMode::Over);
    assert_eq!(a.ui.focused(), a.control("Processes"), "on the chosen page");
    check_fits(&mut a.ui, "over", true);
    click(&mut a, "CPU");
    assert_eq!(a.page, Page::Cpu);
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden, "a page closes it");
    assert!(!a.sidebar.hidden_by_hand());
    click(&mut a, "Show sidebar");
    assert_eq!(a.sidebar.mode(), SidebarMode::Over);
    event(&mut a, &mut ctl, Input::Key(Key::Escape));
    assert_eq!(a.sidebar.mode(), SidebarMode::Hidden, "Escape closes it");
    assert_eq!(
        a.ui.focused(),
        a.control("Show sidebar"),
        "back on the toggle"
    );
    click(&mut a, "Show sidebar");
    let (x, y) = (f64::from(w) - 20.0, f64::from(h) - 20.0);
    event(&mut a, &mut ctl, Input::Pointer(Pointer::Press { x, y }));
    event(&mut a, &mut ctl, Input::Pointer(Pointer::Release { x, y }));
    assert_eq!(
        a.sidebar.mode(),
        SidebarMode::Hidden,
        "a press beside it closes it"
    );
    assert_eq!(a.page, Page::Cpu);
    // Grown wide enough, it docks.
    click(&mut a, "Show sidebar");
    a.set_size((900, h));
    assert_eq!(a.sidebar.mode(), SidebarMode::Docked);
}

/// Goldens at the minimum size: the sidebar collapsed by itself, and over the page.
#[test]
fn collapsed_sidebar_goldens() {
    let _one = GOLDENS.lock().unwrap();
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut a = app_with(Some(100));
    a.set_size((w, h));
    golden(
        &format!("monitor-collapsed-{w}x{h}-dark-x1"),
        &draw_at(&mut a.ui, w, h),
        w as u32,
        h as u32,
    );
    a.toggle_sidebar();
    golden(
        &format!("monitor-over-{w}x{h}-dark-x1"),
        &draw_at(&mut a.ui, w, h),
        w as u32,
        h as u32,
    );
}

/// The bar in front, behind, in a tile, with its menu open, and in small windows; each
/// kind of page; dark and light (looked at before keeping).
#[test]
fn goldens_of_the_bar() {
    let _one = GOLDENS.lock().unwrap();
    let looks = [
        ("front", Some(102), true),
        ("behind", Some(102), false),
        ("tile", Some(0), true),
    ];
    let save = |a: &mut MonitorApp, name: String| {
        let (p, w, h) = render(a, 1.0);
        golden(&name, &p, w, h);
    };
    for theme in ["dark", "light"] {
        let mut a = app_with(Some(100));
        a.set_value_for_tests("appearance", theme);
        a.set_size((1200, 300));
        for (look, buttons, focused) in looks {
            bar(&mut a, buttons, focused);
            save(&mut a, format!("bar-{look}-{theme}"));
        }
        bar(&mut a, Some(102), true);
        a.set_size((640, 300));
        click(&mut a, "Menu");
        for scale in [1.0, 1.5, 2.0] {
            let (p, w, h) = render(&mut a, scale);
            golden(&format!("bar-menu-{theme}-{scale}"), &p, w, h);
        }
        a.set_scale(1.0);
        send(&mut a, Input::Key(Key::Escape));
        a.set_size((360, 300));
        save(&mut a, format!("bar-small-{theme}"));
        bar(&mut a, Some(0), true);
        a.set_size((260, 300));
        click(&mut a, "Search processes");
        send(&mut a, Input::Text("fire".into()));
        save(&mut a, format!("bar-search-{theme}"));
        a.set_search("");
        bar(&mut a, Some(102), true);
        a.set_size((1000, 300));
        a.go(Page::Cpu);
        save(&mut a, format!("bar-charts-{theme}"));
    }
}

/// How far back the charts go: the choice, and the pages it changes.
#[test]
fn the_charts_go_back_a_minute_five_or_an_hour() {
    let _one = GOLDENS.lock().unwrap();
    let mut a = app();
    for step in 60..1500 {
        a.set_snapshot(snapshot(step));
    }
    a.go(Page::Disks);
    assert_eq!(a.span, Span::Minute);
    assert!(a.control("60 seconds ago").is_some());
    click(&mut a, "5 min");
    assert_eq!(a.span, Span::FiveMinutes);
    assert!(a.control("5 minutes ago").is_some());
    let (p, w, h) = render(&mut a, 1.0);
    golden("monitor-disks-5min-dark-x1", &p, w, h);
    click(&mut a, "1 hour");
    assert!(a.control("1 hour ago").is_some());
    // It stays on the other pages.
    a.go(Page::Cpu);
    assert!(a.control("1 hour ago").is_some());
    sliding::settle(&mut a.ui);
    let (p, w, h) = render(&mut a, 1.0);
    golden("monitor-cpu-hour-dark-x1", &p, w, h);
}

#[test]
fn the_bar_leaves_the_buttons_and_room_to_drag() {
    let mut a = app_with(Some(100));
    let things = |page: Page| -> &'static [&'static str] {
        match page {
            Page::Processes => &[
                "Search processes",
                "All",
                "Apps",
                "Background",
                "End task",
                "Details pane",
            ],
            Page::Startup => &["Search startup apps", "Add an app", "Search processes"],
            _ => &["1 min", "5 min", "1 hour", "Search processes"],
        }
    };
    for page in [Page::Processes, Page::Cpu, Page::Startup] {
        a.go(page);
        for buttons in [Some(102), Some(0)] {
            for width in (233..=1500).step_by(13) {
                a.set_size((width, 400));
                bar(&mut a, buttons, true);
                let at = format!("{page:?} {width} {buttons:?}");
                let mut items = a.bar_items().to_vec();
                items.sort_by_key(|r| r.x);
                assert!(!items.is_empty(), "{at}");
                let (mut x, mut free) = (buttons.unwrap(), 0);
                for r in items {
                    assert!(r.x >= x && r.y >= 0 && r.bottom() <= 34, "{at}: {r:?}");
                    free = free.max(r.x - x);
                    x = r.right();
                }
                assert!(x <= width && free.max(width - x) >= 55, "{at}: {free} free");
                let there: Vec<bool> = things(page)
                    .iter()
                    .map(|t| a.control(t).is_some())
                    .collect();
                let sidebar = a.control("Show sidebar").is_some();
                if a.control("Menu").is_none() {
                    assert!(sidebar && there.iter().all(|t| *t), "{at}: no menu");
                    continue;
                }
                click(&mut a, "Menu");
                for (thing, there) in things(page).iter().zip(there) {
                    assert!(there || a.control(thing).is_some(), "{at}: {thing}");
                }
                let row = a.control("Hide sidebar").or(a.control("Show sidebar"));
                assert!(sidebar || row.is_some(), "{at}: the sidebar");
                assert!(a.bar_items().iter().any(|r| r.w >= width - 102), "{at}");
                send(&mut a, Input::Key(Key::Escape));
            }
        }
    }
    // Under Sash's ordinary bar nothing of it is the app's.
    bar(&mut a, None, true);
    assert!(a.bar_items().is_empty());
}

#[test]
fn the_bar_and_its_menu_by_keyboard() {
    use sash_ui::app::Ctl;
    let mut a = app_with(Some(100));
    a.set_surface_for_tests(WINDOW);
    let mut ctl = Ctl::detached();
    bar(&mut a, Some(102), true);
    a.ui.set_focus(None);
    for name in [
        "Search processes",
        "All",
        "End task",
        "Details pane",
        "Menu",
    ] {
        event(&mut a, &mut ctl, Input::Key(Key::Tab));
        let focused = a.ui.focused().expect("a control");
        assert_eq!(Some(focused), a.control(name), "{name}");
        assert!(a.ui.fully_shown(focused), "{name}");
    }
    // The filter is one stop; the arrows go through it.
    a.ui.set_focus(a.control("All"));
    event(&mut a, &mut ctl, Input::Key(Key::Right));
    assert_eq!(a.ui.focused(), a.control("Apps"));
    a.ui.set_focus(a.control("Menu"));
    event(&mut a, &mut ctl, Input::Key(Key::Enter));
    assert_eq!(a.ui.focused(), a.control("Hide sidebar"));
    // A new reading leaves the menu and the keyboard where they are.
    a.set_snapshot(snapshot(60));
    assert_eq!(a.ui.focused(), a.control("Hide sidebar"));
    // Its keys are the menu's alone: Delete ends nothing.
    event(&mut a, &mut ctl, Input::Key(Key::Delete));
    assert!(a.acted.is_empty());
    event(&mut a, &mut ctl, Input::Key(Key::Escape));
    assert!(a.control("Hide sidebar").is_none());
    assert_eq!(a.ui.focused(), a.control("Menu"));
    // Up and Down in it, and a press beside it closes it, on the bar too.
    a.go(Page::Cpu);
    for y in [17.0, 300.0] {
        click(&mut a, "Menu");
        event(&mut a, &mut ctl, Input::Key(Key::Down));
        assert!(a.ui.focused().is_some());
        event(
            &mut a,
            &mut ctl,
            Input::Pointer(Pointer::Press { x: 300.0, y }),
        );
        event(
            &mut a,
            &mut ctl,
            Input::Pointer(Pointer::Release { x: 300.0, y }),
        );
        assert!(a.control("Hide sidebar").is_none(), "{y}");
    }
    // From a page of charts to the processes' search.
    from_menu(&mut a, "Search processes");
    assert_eq!(a.page, Page::Processes);
    assert_eq!(a.ui.focused(), a.control("Search processes"));
    a.go(Page::Memory);
    event(&mut a, &mut ctl, Input::Shortcut('f'));
    assert_eq!(a.page, Page::Processes);
    assert_eq!(a.ui.focused(), a.control("Search processes"));
}

fn field_of(a: &MonitorApp) -> sash_ui::tree::NodeId {
    a.control("Search processes").expect("the field")
}

#[test]
fn the_search_in_a_narrow_bar() {
    let mut a = app();
    bar(&mut a, Some(0), true);
    a.set_size((260, 400));
    click(&mut a, "Search processes");
    let field = a.control("Search processes").expect("the field");
    assert_eq!(a.ui.focused(), Some(field));
    assert!(a.control("Close search").is_some());
    send(&mut a, Input::Text("web".into()));
    // A new reading keeps what is selected in it.
    a.ui.select_all_field(field_of(&a));
    a.set_snapshot(snapshot(60));
    send(&mut a, Input::Text("fire".into()));
    let field = a.control("Search processes").expect("the field");
    assert_eq!(a.ui.field_text(field), Some("fire"));
    assert_eq!(a.shown().rows.len(), 1);
    from_menu(&mut a, "Background");
    assert_eq!(a.filter, Filter::Background);
    click(&mut a, "Close search");
    assert!(a.control("Close search").is_none());
    assert!(a.shown().rows.len() > 1, "everything shows again");
}

/// Add an app: only installed apps that do not start yet, copied into a scratch folder;
/// Undo takes the copy away again.
#[test]
fn adding_a_startup_app() {
    let _one = GOLDENS.lock().unwrap();
    let root = std::env::temp_dir().join(format!("sash-monitor-startup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (installed, user) = (root.join("apps"), root.join("autostart"));
    std::fs::create_dir_all(&installed).unwrap();
    std::fs::create_dir_all(&user).unwrap();
    let mut entries = Vec::new();
    for (id, name, more) in [
        ("lantern", "Lantern", ""),
        ("quill", "Quill", ""),
        ("hidden", "Hidden helper", "NoDisplay=true\n"),
    ] {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={id}\n{more}");
        let path = installed.join(format!("{id}.desktop"));
        std::fs::write(&path, &text).unwrap();
        let id = format!("{id}.desktop");
        entries.push(sash_ui::desktop::parse(text.as_bytes(), &id, "", Some(&path)).unwrap());
    }
    // Built in: no file to copy.
    entries.push(entry("sash-files.desktop", "Files", "sash-files"));
    std::fs::copy(installed.join("quill.desktop"), user.join("quill.desktop")).unwrap();
    let mut a = MonitorApp::new(Apps::from_entries(entries), USER)
        .with_loader(loader())
        .without_acting()
        .with_autostart(Some(user.clone()), Vec::new(), String::new());
    a.set_size((1000, 400));
    bar(&mut a, Some(102), true);
    a.go(Page::Startup);
    click(&mut a, "Add an app");
    assert_eq!(a.ui.focused(), a.control("Search apps"));
    assert!(a.control("Add Lantern").is_some());
    for name in ["Add Quill", "Add Hidden helper", "Add Files"] {
        assert!(a.control(name).is_none(), "{name}");
    }
    assert!(a.ui.issues().is_empty(), "{:?}", a.ui.issues());
    for theme in ["dark", "light"] {
        a.set_value_for_tests("appearance", theme);
        let (p, w, h) = render(&mut a, 1.0);
        golden(&format!("bar-add-{theme}"), &p, w, h);
    }
    send(&mut a, Input::Text("nothing".into()));
    assert!(a.control("No app matches.").is_some());
    assert!(a.control("Add Lantern").is_none());
    send(&mut a, Input::Key(Key::Escape));
    assert!(a.control("Search apps").is_none());
    assert_eq!(a.ui.focused(), a.control("Add an app"));
    click(&mut a, "Add an app");
    click(&mut a, "Add Lantern");
    let copy = user.join("lantern.desktop");
    assert!(
        std::fs::read_to_string(&copy)
            .unwrap()
            .contains("Exec=lantern\n")
    );
    assert_eq!(a.startups().len(), 2);
    assert_eq!(a.ui.focused(), a.control("Undo adding the app"));
    a.set_value_for_tests("appearance", "dark");
    let (p, w, h) = render(&mut a, 1.0);
    golden("monitor-startup-dark-x1", &p, w, h);
    // The page's search.
    click(&mut a, "Search startup apps");
    send(&mut a, Input::Text("qui".into()));
    assert!(a.control("Open at login: Quill").is_some());
    assert!(a.control("Open at login: Lantern").is_none());
    send(&mut a, Input::Text("x".into()));
    assert!(a.control("No startup app matches.").is_some());
    click(&mut a, "Undo adding the app");
    assert!(!copy.exists());
    assert_eq!(a.startups().len(), 1);
    assert!(a.control("Undo adding the app").is_none());
    // A switch slides (docs/design.md, "SWITCH").
    click(&mut a, "Search startup apps");
    for _ in 0..4 {
        send(&mut a, Input::Key(Key::Backspace));
    }
    sliding::frame(&mut a.ui, 1000);
    click(&mut a, "Open at login: Quill");
    let name = || sash_ui::Text::Client(sash_text::ClientText::from("Open at login: Quill"));
    assert!(sliding::slides(&mut a.ui, name(), 5000));
    let _ = std::fs::remove_dir_all(&root);
}

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;
#[path = "../../sash-ui/tests/support/sliding.rs"]
mod sliding;

/// Smooth scrolling (owner, 2026-12-26): the process list, in a low window so that it
/// has somewhere to go.
#[test]
fn the_process_list_glides() {
    let _one = GOLDENS.lock().unwrap();
    const LOW: (i32, i32) = (1100, 420);
    let make = || {
        let mut a = app();
        a.set_size(LOW);
        a.set_surface_for_tests(gliding::SURFACE);
        gliding::Window::new(a, gliding::SURFACE, LOW)
    };
    gliding::glides_as_it_jumps("monitor", make, (600.0, 330.0), 2);
}
