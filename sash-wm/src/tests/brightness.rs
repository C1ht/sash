// SPDX-License-Identifier: Apache-2.0

//! Monitor brightness over sash_settings_v1 (brightness.rs) with a stand-in for the DRM
//! backend's ramp: a display with a ramp is dimmed in software and keeps its value per
//! connector; the shell takes a display over (DDC/CI) and its value is then only
//! relayed, never stored, and the ramp goes back to full; handing it back restores the
//! kept value; Settings' read request reaches the shell once; only the shell says how a
//! display is driven; bad values and unknown displays are refused.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use wayland_client::Connection;

use super::{
    client::TestClient,
    harness::{Harness, Remote},
};
use crate::{brightness::READ_KEY, settings::Settings, trust::Role};

const UNKNOWN: u32 = 0;
const INVALID: u32 = 1;
const READ_ONLY: u32 = 2;

fn value(c: &TestClient, key: &str) -> String {
    c.events
        .settings
        .values
        .get(key)
        .cloned()
        .unwrap_or_default()
}

fn wait(c: &mut TestClient, what: &str, done: impl Fn(&TestClient) -> bool) {
    let start = Instant::now();
    while !done(c) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
        c.roundtrip();
    }
}

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().expect("server answer")
}

type Ramps = Arc<Mutex<Vec<(String, u8)>>>;

#[test]
fn software_dimming_is_kept_and_a_driven_display_is_only_relayed() {
    let dir = std::env::temp_dir().join(format!("sash-brightness-test-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let mut harness = Harness::new();
    harness.add_output("DP-1", (1920, 1080), 1.0);
    let ramps: Ramps = Arc::default();
    let seen = ramps.clone();
    let state = &mut harness.server.state;
    state.settings.path = Some(path.clone());
    state.monitor.set_saved("DP-1");
    // DP-1 has a ramp; the harness's "headless" has none (as nested).
    state.brightness.set = Some(Box::new(move |name, percent| {
        seen.lock().unwrap().push((name.to_owned(), percent));
        Some(name == "DP-1")
    }));
    state.apply_all_brightness();
    assert_eq!(
        *ramps.lock().unwrap(),
        [("headless".to_owned(), 100), ("DP-1".to_owned(), 100)]
    );
    let settings = state.privileged_connection_for_tests_as(Role::Settings);
    let shell = state.privileged_connection_for_tests_as(Role::Shell);
    let saved = path.clone();
    let ramps_seen = ramps.clone();
    harness.run_with_remote(move |server| {
        let mut settings = TestClient::from_connection(Connection::from_socket(settings).unwrap());
        let mut shell = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        settings.roundtrip();
        shell.roundtrip();
        let last_ramp = || ramps_seen.lock().unwrap().last().cloned().unwrap();
        assert_eq!(value(&settings, "monitor.DP-1.brightness_via"), "software");
        assert_eq!(value(&settings, "monitor.DP-1.brightness"), "100");
        assert_eq!(value(&settings, "monitor.headless.brightness_via"), "none");
        assert_eq!(value(&settings, "monitor.headless.brightness"), "");
        let object = settings.events.settings.object.clone().unwrap();
        let shell_object = shell.events.settings.object.clone().unwrap();

        // Software: the ramp, kept per connector, and every client hears it.
        object.set("monitor.DP-1.brightness".into(), "40".into());
        settings.roundtrip();
        assert_eq!(last_ramp(), ("DP-1".into(), 40));
        wait(&mut shell, "the shell hears 40", |s| {
            value(s, "monitor.DP-1.brightness") == "40"
        });
        let file = std::fs::read_to_string(&saved).unwrap_or_default();
        assert!(file.contains("monitor.DP-1.brightness=40\n"), "{file}");
        assert_eq!(
            Settings::parse(&file)
                .monitor_output("DP-1")
                .map(|s| s.brightness.clone()),
            Some("40".into())
        );

        // Refused: off the steps, below the floor, a display with no way, one not
        // there; Settings may not say how a display is driven; the shell may not ask
        // for a read.
        object.set("monitor.DP-1.brightness".into(), "42".into());
        object.set("monitor.DP-1.brightness".into(), "0".into());
        object.set("monitor.headless.brightness".into(), "50".into());
        object.set("monitor.DP-9.brightness".into(), "50".into());
        object.set("monitor.DP-1.brightness_via".into(), "ddc".into());
        settings.roundtrip();
        assert_eq!(
            settings.events.settings.refused,
            [
                ("monitor.DP-1.brightness".into(), INVALID),
                ("monitor.DP-1.brightness".into(), INVALID),
                ("monitor.headless.brightness".into(), INVALID),
                ("monitor.DP-9.brightness".into(), UNKNOWN),
                ("monitor.DP-1.brightness_via".into(), READ_ONLY),
            ]
        );
        shell_object.set(READ_KEY.into(), "1".into());
        shell_object.set("monitor.DP-1.brightness_via".into(), "none".into());
        shell.roundtrip();
        assert_eq!(
            shell.events.settings.refused,
            [
                (READ_KEY.into(), READ_ONLY),
                ("monitor.DP-1.brightness_via".into(), INVALID),
            ]
        );

        // The shell drives it over DDC/CI: the ramp goes back to full, the value is
        // the monitor's (relayed both ways), and nothing of it is stored.
        shell_object.set("monitor.DP-1.brightness_via".into(), "ddc".into());
        shell_object.set("monitor.DP-1.brightness".into(), "70".into());
        shell.roundtrip();
        assert_eq!(last_ramp(), ("DP-1".into(), 100));
        wait(&mut settings, "Settings hears ddc and 70", |s| {
            value(s, "monitor.DP-1.brightness_via") == "ddc"
                && value(s, "monitor.DP-1.brightness") == "70"
        });
        let ramps_before = ramps_seen.lock().unwrap().len();
        object.set("monitor.DP-1.brightness".into(), "55".into());
        settings.roundtrip();
        wait(&mut shell, "the shell hears 55", |s| {
            value(s, "monitor.DP-1.brightness") == "55"
        });
        assert_eq!(
            ramps_seen.lock().unwrap().len(),
            ramps_before,
            "no ramp for a driven display"
        );
        let file = std::fs::read_to_string(&saved).unwrap_or_default();
        assert!(
            file.contains("monitor.DP-1.brightness=40\n")
                && !file.contains("monitor.DP-1.brightness=55"),
            "the monitor's value is never stored: {file}"
        );

        // Settings > Displays opened: the shell is asked to read, once; never stored.
        object.set(READ_KEY.into(), "1".into());
        settings.roundtrip();
        wait(&mut shell, "the read request", |s| {
            value(s, READ_KEY) == "1"
        });
        let file = std::fs::read_to_string(&saved).unwrap_or_default();
        assert!(!file.contains(READ_KEY), "{file}");

        // Handed back (DDC/CI stopped answering): the kept software value again.
        shell_object.set("monitor.DP-1.brightness_via".into(), "software".into());
        shell.roundtrip();
        assert_eq!(last_ramp(), ("DP-1".into(), 40));
        wait(&mut settings, "software again", |s| {
            value(s, "monitor.DP-1.brightness_via") == "software"
                && value(s, "monitor.DP-1.brightness") == "40"
        });
        // Back to full: nothing is kept (the default).
        object.set("monitor.DP-1.brightness".into(), "100".into());
        settings.roundtrip();
        assert_eq!(last_ramp(), ("DP-1".into(), 100));
        let kept = ask(&server, |h| {
            h.server
                .state
                .settings
                .values
                .monitor_output("DP-1")
                .map(|s| s.brightness.clone())
        });
        assert_eq!(kept, Some(String::new()));
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A display that goes away forgets the shell's claim; plugged in again it is dimmed in
/// software with its kept value until the shell finds its monitor.
#[test]
fn a_display_plugged_in_again_gets_its_kept_value() {
    let mut harness = Harness::new();
    let i = harness.add_output("DP-1", (1920, 1080), 1.0);
    let ramps: Ramps = Arc::default();
    let seen = ramps.clone();
    let state = &mut harness.server.state;
    state.monitor.set_saved("DP-1");
    state.brightness.set = Some(Box::new(move |name, percent| {
        seen.lock().unwrap().push((name.to_owned(), percent));
        Some(true)
    }));
    state.apply_all_brightness();
    state
        .settings
        .values
        .monitor_output_mut("DP-1")
        .unwrap()
        .brightness = "30".into();
    state
        .brightness_request(Some(Role::Shell), "monitor.DP-1.brightness_via", "ddc")
        .unwrap();
    assert_eq!(state.brightness_via("DP-1"), crate::brightness::Via::Ddc);
    assert!(harness.remove_output(i));
    ramps.lock().unwrap().clear();
    // As the DRM backend does: a real display is marked before its output is made.
    harness.server.state.monitor.set_saved("DP-1");
    harness.add_output("DP-1", (1920, 1080), 1.0);
    let state = &mut harness.server.state;
    assert_eq!(
        state.brightness_via("DP-1"),
        crate::brightness::Via::Software
    );
    assert_eq!(state.brightness_text("DP-1"), "30");
    assert_eq!(*ramps.lock().unwrap(), [("DP-1".to_owned(), 30)]);
}

/// A monitor answering DDC/CI on one bus, for the real shell (the stand-in of
/// sash-shell's own tests is test-only there).
mod monitor {
    use std::{
        io,
        sync::{Arc, Mutex},
        time::Duration,
    };

    use sash_shell::system::ddc::{Bus, Clock, DDC_ADDRESS, EDID_ADDRESS};

    pub struct Panel {
        pub edid: [u8; 128],
        pub value: u16,
        pub sets: Vec<u16>,
        asked: Option<u8>,
    }

    impl Panel {
        pub fn new(edid: [u8; 128], value: u16) -> Arc<Mutex<Self>> {
            Arc::new(Mutex::new(Self {
                edid,
                value,
                sets: Vec::new(),
                asked: None,
            }))
        }
    }

    #[derive(Clone)]
    pub struct PanelBus(pub Arc<Mutex<Panel>>);

    impl Bus for PanelBus {
        fn write(&mut self, address: u16, bytes: &[u8]) -> io::Result<()> {
            let mut p = self.0.lock().unwrap();
            match (address, bytes) {
                (EDID_ADDRESS, _) => {}
                (DDC_ADDRESS, [0x51, 0x82, 0x01, code, _]) => p.asked = Some(*code),
                (DDC_ADDRESS, [0x51, 0x84, 0x03, 0x10, h, l, _]) => {
                    let v = u16::from_be_bytes([*h, *l]);
                    p.value = v;
                    p.sets.push(v);
                }
                _ => return Err(io::Error::from_raw_os_error(6)),
            }
            Ok(())
        }

        fn read(&mut self, address: u16, buf: &mut [u8]) -> io::Result<()> {
            let mut p = self.0.lock().unwrap();
            if address == EDID_ADDRESS {
                buf.copy_from_slice(&p.edid[..buf.len()]);
                return Ok(());
            }
            let Some(code) = p.asked.take() else {
                return Err(io::Error::from_raw_os_error(6));
            };
            let [vh, vl] = p.value.to_be_bytes();
            let mut reply = [0x6E, 0x88, 0x02, 0x00, code, 0x00, 0x00, 100, vh, vl, 0];
            reply[10] = reply[..10].iter().fold(0x50, |a, b| a ^ b);
            buf[..reply.len()].copy_from_slice(&reply);
            Ok(())
        }
    }

    /// Waits that take no time.
    #[derive(Default)]
    pub struct Quick(Duration);

    impl Clock for Quick {
        fn now(&self) -> Duration {
            self.0
        }
        fn sleep(&mut self, d: Duration) {
            self.0 += d;
        }
    }
}

/// A fixture sysfs: card0 with connectors headless (no bus answers: software) and B (its
/// `ddc` link to i2c-3, where the panel answers).
fn sysfs(root: &std::path::Path, edid_b: [u8; 128]) -> sash_shell::system::displays::SysPaths {
    let _ = std::fs::remove_dir_all(root);
    let device = root.join("devices/pci0000:00/0000:01:00.0");
    let card = device.join("drm/card0");
    for d in [
        root.join("class/drm"),
        root.join("bus/i2c/devices"),
        card.clone(),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::os::unix::fs::symlink(&device, card.join("device")).unwrap();
    let bus = device.join("i2c-3");
    std::fs::create_dir_all(&bus).unwrap();
    std::os::unix::fs::symlink(&bus, root.join("bus/i2c/devices/i2c-3")).unwrap();
    let mut edid_a = edid_b;
    edid_a[12] ^= 0xff;
    for (name, edid) in [("headless", edid_a), ("B", edid_b)] {
        let dir = card.join(format!("card0-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("status"), "connected\n").unwrap();
        std::fs::write(dir.join("edid"), edid).unwrap();
        std::os::unix::fs::symlink(&dir, root.join(format!("class/drm/card0-{name}"))).unwrap();
    }
    std::os::unix::fs::symlink(&bus, card.join("card0-B/ddc")).unwrap();
    sash_shell::system::displays::SysPaths::under(root)
}

/// The real shell with two displays: B's monitor answers DDC/CI, so the shell drives
/// it (`ddc`, the monitor's value); A is dimmed by sash-wm's ramp. Settings' value for
/// B reaches the monitor; the brightness keys move both by 5%, keeping their
/// difference (A stops at 100, B goes on).
#[test]
fn the_shell_drives_a_monitor_and_the_keys_move_every_display() {
    use sash_shell::{apps::Apps, shell::Shell, system::displays::Displays};
    use sash_ui::app::Runtime;

    use super::harness::keys::{BRIGHTNESS_DOWN, BRIGHTNESS_UP};

    let root = std::env::temp_dir().join(format!("sash-brightness-shell-{}", std::process::id()));
    let mut edid = [0u8; 128];
    edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    edid[12] = 7;
    let paths = sysfs(&root, edid);
    let panel = monitor::Panel::new(edid, 60);
    let bus = monitor::PanelBus(panel.clone());

    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (1000, 500), 1.0)]);
    // The first output is the harness's own "headless" (A is its size only).
    harness.timeout = Duration::from_secs(30);
    let ramps: Ramps = Arc::default();
    let seen = ramps.clone();
    let state = &mut harness.server.state;
    state.brightness.set = Some(Box::new(move |name, percent| {
        seen.lock().unwrap().push((name.to_owned(), percent));
        Some(true)
    }));
    state.apply_all_brightness();
    let shell = state.privileged_connection_for_tests();
    let settings = state.privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        type Factory = Box<dyn FnOnce(Arc<dyn Fn() + Send + Sync>) -> Displays>;
        let factory: Factory = Box::new(move |wake| {
            Displays::start(
                paths,
                Box::new(move |n| {
                    (n == 3).then(|| Box::new(bus.clone()) as Box<dyn sash_shell::system::ddc::Bus>)
                }),
                Arc::new(|| {
                    Box::new(monitor::Quick::default()) as Box<dyn sash_shell::system::ddc::Clock>
                }),
                move || wake(),
            )
        });
        let mut rt = Runtime::connect(
            shell,
            Shell::new(Apps::from_entries(Vec::new()), None).with_displays(Some(factory)),
            |s, ctl| s.start(ctl),
        )
        .expect("the shell");
        let mut s = TestClient::from_connection(Connection::from_socket(settings).unwrap());
        s.roundtrip();
        let object = s.events.settings.object.clone().unwrap();
        let mut until = |what: &str, s: &mut TestClient, done: &dyn Fn(&TestClient) -> bool| {
            let start = Instant::now();
            while !done(s) {
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "timed out: {what}: {:?}",
                    s.events
                        .settings
                        .values
                        .iter()
                        .filter(|(k, _)| k.contains("bright") || k.as_str() == "monitors")
                        .collect::<Vec<_>>()
                );
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                s.roundtrip();
            }
        };
        until("B driven over DDC/CI", &mut s, &|s| {
            value(s, "monitor.B.brightness_via") == "ddc"
                && value(s, "monitor.B.brightness") == "60"
                && value(s, "monitor.headless.brightness_via") == "software"
        });
        assert_eq!(value(&s, "monitor.headless.brightness"), "100");

        // Settings moves B: the monitor gets it (sash-wm draws nothing for it).
        let ramps_before = ramps.lock().unwrap().len();
        object.set("monitor.B.brightness".into(), "30".into());
        s.roundtrip();
        until("B's monitor at 30", &mut s, &|_| {
            panel.lock().unwrap().value == 30
        });
        assert_eq!(ramps.lock().unwrap().len(), ramps_before);

        // A key: both down by 5 (A by its ramp, B on the monitor).
        server.on_server(|h| h.chord(&[BRIGHTNESS_DOWN]));
        until("both down by 5", &mut s, &|s| {
            value(s, "monitor.headless.brightness") == "95"
                && value(s, "monitor.B.brightness") == "25"
        });
        until("B's monitor at 25", &mut s, &|_| {
            panel.lock().unwrap().value == 25
        });
        assert_eq!(
            ramps.lock().unwrap().last().cloned(),
            Some(("headless".into(), 95))
        );
        // Up twice: A stops at 100, B goes on to 35 (the difference kept until A's top).
        server.on_server(|h| h.chord(&[BRIGHTNESS_UP]));
        until("up once", &mut s, &|s| {
            value(s, "monitor.headless.brightness") == "100"
        });
        server.on_server(|h| h.chord(&[BRIGHTNESS_UP]));
        until("up twice", &mut s, &|s| {
            value(s, "monitor.headless.brightness") == "100"
                && value(s, "monitor.B.brightness") == "35"
        });
        until("B's monitor at 35", &mut s, &|_| {
            panel.lock().unwrap().value == 35
        });
        // The monitor's own buttons moved it: Settings > Displays opening reads it.
        panel.lock().unwrap().value = 80;
        object.set(READ_KEY.into(), "1".into());
        s.roundtrip();
        until("read back", &mut s, &|s| {
            value(s, "monitor.B.brightness") == "80"
        });
        // The shell gone: B is dimmed in software again until the next shell claims it.
        drop(rt);
        ask(&server, |h| h.server.state.brightness_shell_gone());
        s.roundtrip();
        wait(&mut s, "B back to software", |s| {
            value(s, "monitor.B.brightness_via") == "software"
                && value(s, "monitor.B.brightness") == "100"
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}
