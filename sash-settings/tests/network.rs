// SPDX-License-Identifier: Apache-2.0

//! The Network and Bluetooth pages (mockups 40, 41, 44 and 45): goldens dark and light
//! (SASH_UI_BLESS=1 writes them; looked at before keeping), what each control sends to
//! the system thread, the dialogs, and the keyboard. Every name is made up; nothing
//! here reaches a bus (the backends are stand-ins that answer nothing).

use std::time::Duration;

use sash_settings::app::{Page, Reaction, SettingsApp, WINDOW};
use sash_shell::system::{
    BluetoothRequest, NetworkDone, Reply, Request, WifiRequest,
    bluetooth::{BluetoothState, Device, DeviceId, Kind},
    pairing::{Answer, Ask},
    wifi::{
        Hotspot, HotspotRefused, HotspotSupport, JoinOptions, Link, Network, Secret, Security,
        Ssid, Vpn, VpnId, VpnKind, WifiState, Wired,
    },
};
use sash_text::ClientText;
use sash_ui::{Canvas, Key, NodeId, Rect, Text};

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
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

fn draw(app: &mut SettingsApp) -> Vec<u8> {
    let (w, h) = WINDOW;
    app.set_size((w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
    pixels
}

/// The golden in both appearances (the same state drawn again in light).
fn goldens(app: &mut SettingsApp, name: &str) {
    let (w, h) = WINDOW;
    // The focus ring glides to the focused control; the picture is taken after.
    let _ = draw(app);
    app.ui.advance(Duration::from_secs(5));
    // Every control, dialogs and sub-pages included, has an accessible name.
    assert!(app.ui.issues().is_empty(), "{name}: {:?}", app.ui.issues());
    golden(&format!("{name}-dark-x1"), &draw(app), w, h);
    app.values.insert("appearance".into(), "light".into());
    app.apply_settings_for_tests();
    golden(&format!("{name}-light-x1"), &draw(app), w, h);
    app.values.insert("appearance".into(), "dark".into());
    app.apply_settings_for_tests();
    let _ = draw(app);
}

/// The defaults sash-wm sends and a made-up account; the glass off (opaque).
fn defaults() -> SettingsApp {
    let mut app = SettingsApp::default();
    app.account = "Alex Doe".into();
    for (k, v) in [
        ("appearance", "dark"),
        ("accent", "teal"),
        ("effects.glass", "off"),
        ("effects.animations", "off"),
        ("transparency", "medium"),
        ("font.size", "13"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app
}

/// The interactive node with this name (own or client text).
fn named(app: &SettingsApp, name: &str) -> Option<NodeId> {
    let client = ClientText::new(name.as_bytes());
    app.ui.tree().order().into_iter().find(|n| {
        app.ui.tree().get(*n).is_some_and(|x| {
            x.is_interactive()
                && x.name().is_some_and(|l| match l {
                    Text::Own(s) => s == name,
                    Text::Client(c) => *c == client,
                })
        })
    })
}

fn press(app: &mut SettingsApp, node: NodeId) -> Reaction {
    app.ui.set_focus(Some(node));
    app.ui.key(Key::Enter, Duration::ZERO);
    app.react()
}

/// Draws, then presses the control of this name.
fn press_named(app: &mut SettingsApp, name: &str) -> Reaction {
    let _ = draw(app);
    let node = named(app, name).unwrap_or_else(|| panic!("{name}"));
    let r = press(app, node);
    let _ = draw(app);
    r
}

fn key(app: &mut SettingsApp, k: Key) -> Reaction {
    app.ui.key(k, Duration::ZERO);
    let r = app.react();
    let _ = draw(app);
    r
}

/// The app's own label texts (what it says).
fn texts(app: &SettingsApp) -> Vec<String> {
    let tree = app.ui.tree();
    tree.order()
        .into_iter()
        .filter_map(|n| match &tree.get(n)?.kind {
            sash_ui::tree::Kind::Label(l) => match &l.text {
                Text::Own(s) => Some(s.to_string()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// A label shows this client text.
fn client_says(app: &SettingsApp, text: &ClientText) -> bool {
    let tree = app.ui.tree();
    tree.order().into_iter().any(|n| {
        tree.get(n).is_some_and(|x| {
            matches!(&x.kind, sash_ui::tree::Kind::Label(l) if l.text == Text::Client(text.clone()))
        })
    })
}

fn says(app: &SettingsApp, text: &str) -> bool {
    texts(app).iter().any(|t| t == text)
}

/// The focused control's own name.
fn focused_name(app: &SettingsApp) -> Option<Text> {
    let node = app.ui.focused()?;
    app.ui.tree().get(node)?.name().cloned()
}

/// Nothing the app printed holds a made-up name.
fn printed_nothing(app: &SettingsApp, names: &[&str]) {
    let printed = format!("{:?} {:?}", app.ui.tree(), app.ui.semantics());
    for n in names {
        assert!(!printed.contains(n), "{n} was printed");
    }
}

fn wifi(r: WifiRequest) -> Vec<Request> {
    vec![Request::Wifi(r)]
}

struct NoWifi;

impl sash_shell::system::wifi::Wifi for NoWifi {
    fn state(&mut self) -> Option<WifiState> {
        None
    }
    fn set_enabled(&mut self, _: bool) -> bool {
        false
    }
    fn scan(&mut self) -> bool {
        false
    }
    fn connect(
        &mut self,
        _: &[u8],
        _: Option<&Secret>,
    ) -> Result<sash_shell::system::wifi::Join, sash_shell::system::wifi::Refused> {
        Err(sash_shell::system::wifi::Refused::Failed)
    }
    fn progress(
        &mut self,
        _: &sash_shell::system::wifi::Join,
    ) -> sash_shell::system::wifi::Progress {
        sash_shell::system::wifi::Progress::Failed
    }
    fn cancel(&mut self, _: &sash_shell::system::wifi::Join) {}
    fn disconnect(&mut self) -> bool {
        false
    }
}

/// Made-up networks (the one in use, a saved one, a new protected one, an open one, an
/// enterprise one), a wired connection, a VPN and a hotspot that can run.
fn networks() -> WifiState {
    let net = |name: &str, strength, security, saved, active| Network {
        ssid: name.as_bytes().to_vec(),
        name: ClientText::new(name.as_bytes()),
        strength,
        security,
        saved,
        active,
    };
    let vpn = |id: &str, name: &str, kind, link, needs_secret| Vpn {
        id: VpnId::for_tests(id),
        name: ClientText::from(name),
        kind,
        link,
        needs_secret,
    };
    WifiState {
        metered: false,
        wifi: true,
        address: Some(sash_shell::system::wifi::Ipv4 {
            address: "192.168.0.20".parse().unwrap(),
            prefix: 24,
            gateway: Some("192.168.0.1".parse().unwrap()),
        }),
        wired: Some(Wired {
            link: Link::Disconnected,
            address: None,
            plugged: false,
        }),
        enabled: true,
        hardware: true,
        link: Link::Connected,
        networks: vec![
            net("Alex Home", 82, Security::Personal, true, true),
            net("Alex Home Guest", 70, Security::Personal, true, false),
            net("Neighbour 5G", 55, Security::Personal, false, false),
            net("Corner Cafe", 40, Security::Open, false, false),
            net("Campus", 20, Security::Unsupported, false, false),
        ],
        bitrate: Some(866),
        vpns: vec![vpn(
            "work",
            "Work Tunnel",
            VpnKind::WireGuard,
            Link::Connected,
            false,
        )],
        hotspot: Hotspot {
            support: HotspotSupport::Ready,
            ..Hotspot::default()
        },
    }
}

fn network_app() -> SettingsApp {
    let mut app = defaults().with_wifi(Some(Box::new(NoWifi)));
    app.page = Page::Network;
    app.set_wifi(Some(networks()));
    app.rebuild();
    let _ = draw(&mut app);
    app
}

/// The page to the mockup: Wi-Fi with the network in use, the other networks, Wired and
/// VPN, Sharing; what cannot work says why; names never printed.
#[test]
fn the_network_page() {
    let mut app = network_app();
    goldens(&mut app, "settings-network");
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    for t in [
        "Other networks",
        "Wired and VPN",
        "Sharing",
        "Ethernet",
        "Not plugged in",
        "Join a hidden network",
        "Add a VPN",
        "Hotspot",
        "Proxy",
        "Connected, 866 Mb/s",
    ] {
        assert!(says(&app, t), "{t} shown");
    }
    assert!(
        texts(&app)
            .iter()
            .any(|t| t.starts_with("Not available: apps read the proxy"))
    );
    // The network in use opens its Details; the others join; the enterprise one cannot.
    assert!(named(&app, "Details of Alex Home").is_some());
    assert!(named(&app, "Connect to Alex Home").is_none());
    let campus = named(&app, "Connect to Campus").expect("Campus");
    assert!(app.ui.tree().is_disabled(campus));
    // Only saved networks have a More menu (Forget).
    assert!(named(&app, "More for Alex Home Guest").is_some());
    assert!(named(&app, "More for Neighbour 5G").is_none());
    // A VPN that needs a password cannot be switched on yet; with it the page has no
    // room for every network: the weakest are cut, and that is said.
    let mut more = networks();
    more.vpns.insert(
        0,
        Vpn {
            id: VpnId::for_tests("office"),
            name: ClientText::from("Office Tunnel"),
            kind: VpnKind::OpenVpn,
            link: Link::Disconnected,
            needs_secret: true,
        },
    );
    app.set_wifi(Some(more));
    let _ = draw(&mut app);
    assert!(says(&app, "OpenVPN, needs a password: not supported yet"));
    let office = named(&app, "Office Tunnel").expect("the OpenVPN switch");
    assert!(app.ui.tree().is_disabled(office));
    assert!(says(&app, "2 weaker networks are not listed."));
    assert!(named(&app, "Connect to Campus").is_none());
    goldens(&mut app, "settings-network-cut");
    printed_nothing(&app, &["Neighbour", "Alex", "Tunnel"]);
    // Without NetworkManager, before the first read, and with none answering.
    let mut bare = defaults();
    bare.page = Page::Network;
    bare.rebuild();
    let _ = draw(&mut bare);
    assert!(named(&bare, "Wi-Fi").is_none());
    let mut reading = defaults().with_wifi(Some(Box::new(NoWifi)));
    reading.page = Page::Network;
    reading.rebuild();
    let _ = draw(&mut reading);
    assert!(named(&reading, "Wi-Fi").is_none());
    reading.set_wifi(None);
    let _ = draw(&mut reading);
    assert!(named(&reading, "Wi-Fi").is_none());
}

/// A saved network joins at once; a new protected one opens the password dialog
/// (mockup 44), focused on its field, which keeps what was typed through a poll; a
/// short password is refused; the eye shows it; "Join automatically" off is sent;
/// a wrong password asks again; Escape and Cancel close it, back on the row.
#[test]
fn the_password_dialog() {
    let mut app = network_app();
    assert_eq!(
        press_named(&mut app, "Connect to Alex Home Guest").audio,
        wifi(WifiRequest::Join(Ssid(b"Alex Home Guest".to_vec()), None))
    );
    app.joined(
        Ssid(b"Alex Home Guest".to_vec()),
        sash_shell::system::Joined::Connected,
    );
    assert!(
        press_named(&mut app, "Connect to Neighbour 5G")
            .audio
            .is_empty()
    );
    assert_eq!(focused_name(&app), Some(Text::from("Password")));
    goldens(&mut app, "settings-network-password");
    // Kept through a poll that changes the list.
    app.ui.type_text("short", Duration::ZERO);
    let mut moved = networks();
    moved.networks[3].strength = 41;
    app.set_wifi(Some(moved));
    let _ = draw(&mut app);
    let field = named(&app, "Password").expect("the field");
    assert_eq!(app.ui.field_text(field), Some("short"));
    assert!(press_named(&mut app, "Connect").audio.is_empty());
    assert_eq!(
        app.wifi_note,
        Some("A Wi-Fi password has 8 to 63 characters.")
    );
    assert!(says(&app, "A Wi-Fi password has 8 to 63 characters."));
    // While the dialog shows, the page behind takes no keyboard.
    for _ in 0..12 {
        let _ = key(&mut app, Key::Tab);
        assert_ne!(focused_name(&app), Some(Text::from("Wi-Fi")));
    }
    let _ = press_named(&mut app, "Join automatically from now on");
    // The eye shows what is typed; the text survives the page being made again.
    let field = named(&app, "Password").expect("the field");
    app.ui.set_field_text(field, "kept text");
    let eye = app
        .ui
        .tree()
        .order()
        .into_iter()
        .find(|n| {
            app.ui.tree().get(*n).is_some_and(|x| {
                x.is_interactive()
                    && matches!(x.name(), Some(Text::Own(s)) if s.contains("password") && s != "Password")
            })
        })
        .expect("the eye");
    let _ = press(&mut app, eye);
    let _ = draw(&mut app);
    let field = named(&app, "Password").expect("the field");
    assert_eq!(app.ui.field_text(field), Some("kept text"));
    app.ui.set_field_text(field, "correct horse");
    // Enter in the field joins.
    assert_eq!(
        press(&mut app, field).audio,
        wifi(WifiRequest::JoinWith(
            Ssid(b"Neighbour 5G".to_vec()),
            Some(Secret::new("correct horse".into())),
            JoinOptions {
                everyone: false,
                manual: true,
                hidden: false,
            }
        ))
    );
    assert_eq!(app.asking, None);
    // Wrong: asked again, the old password not kept.
    app.joined(
        Ssid(b"Neighbour 5G".to_vec()),
        sash_shell::system::Joined::NeedsPassword,
    );
    let _ = draw(&mut app);
    let _ = draw(&mut app);
    assert!(says(
        &app,
        "Could not connect. Check the password and try again."
    ));
    let field = named(&app, "Password").expect("asked again");
    assert_eq!(app.ui.field_text(field), Some(""));
    assert_eq!(app.ui.focused(), Some(field));
    // Escape closes it.
    assert!(!key(&mut app, Key::Escape).quit);
    assert!(named(&app, "Password").is_none());
    // Cancel too, and the keyboard is back on the network's row.
    let _ = press_named(&mut app, "Connect to Neighbour 5G");
    let _ = press_named(&mut app, "Cancel");
    assert!(named(&app, "Password").is_none());
    assert_eq!(app.ui.focused(), named(&app, "Connect to Neighbour 5G"));
    printed_nothing(&app, &["Neighbour", "correct horse"]);
}

/// "Save for everyone on this computer" sends the join for everyone; a refusal says
/// so.
#[test]
fn joining_a_network_for_everyone() {
    let mut app = network_app();
    let _ = press_named(&mut app, "Connect to Neighbour 5G");
    let _ = press_named(&mut app, "Save for everyone on this computer");
    let field = named(&app, "Password").expect("field");
    app.ui.set_field_text(field, "correct horse");
    assert_eq!(
        press_named(&mut app, "Connect").audio,
        wifi(WifiRequest::JoinWith(
            Ssid(b"Neighbour 5G".to_vec()),
            Some(Secret::new("correct horse".into())),
            JoinOptions {
                everyone: true,
                manual: false,
                hidden: false,
            }
        ))
    );
    app.joined(
        Ssid(b"Neighbour 5G".to_vec()),
        sash_shell::system::Joined::NotAllowed,
    );
    assert_eq!(
        app.wifi_note,
        Some("Not saved for everyone: it needs an administrator's password.")
    );
}

/// A hidden network: its name and password typed in a dialog, joined by name.
#[test]
fn joining_a_hidden_network() {
    let mut app = network_app();
    assert!(
        press_named(&mut app, "Join a hidden network")
            .audio
            .is_empty()
    );
    assert_eq!(focused_name(&app), Some(Text::from("Network name")));
    goldens(&mut app, "settings-network-hidden");
    // No name: said.
    assert!(press_named(&mut app, "Connect").audio.is_empty());
    assert!(says(&app, "A network name has 1 to 32 letters."));
    let name = named(&app, "Network name").unwrap();
    app.ui.set_field_text(name, "Secret Garden");
    assert_eq!(
        press_named(&mut app, "Connect").audio,
        wifi(WifiRequest::JoinWith(
            Ssid(b"Secret Garden".to_vec()),
            None,
            JoinOptions {
                everyone: false,
                manual: false,
                hidden: true,
            }
        ))
    );
    assert!(named(&app, "Network name").is_none(), "closed");
    // With a password, too short: refused.
    let _ = press_named(&mut app, "Join a hidden network");
    let name = named(&app, "Network name").unwrap();
    app.ui.set_field_text(name, "Secret Garden");
    let field = named(&app, "Password").unwrap();
    app.ui.set_field_text(field, "abc");
    assert!(press_named(&mut app, "Connect").audio.is_empty());
    let _ = press_named(&mut app, "Cancel");
    assert!(named(&app, "Network name").is_none());
    assert_eq!(app.ui.focused(), named(&app, "Join a hidden network"));
}

/// Forget asks first in the red dialog (it cannot be undone); Cancel sends nothing; a
/// refusal is said.
#[test]
fn forgetting_a_network() {
    let mut app = network_app();
    assert!(
        press_named(&mut app, "More for Alex Home Guest")
            .audio
            .is_empty()
    );
    assert!(press_named(&mut app, "Forget").audio.is_empty());
    goldens(&mut app, "settings-network-forget");
    assert!(press_named(&mut app, "Cancel").audio.is_empty());
    let _ = press_named(&mut app, "More for Alex Home Guest");
    let _ = press_named(&mut app, "Forget");
    assert_eq!(
        press_named(&mut app, "Forget").audio,
        wifi(WifiRequest::Forget(Ssid(b"Alex Home Guest".to_vec())))
    );
    app.network_reply(Reply::WifiForgot(false));
    let _ = draw(&mut app);
    assert!(app.wifi_note.is_some(), "a refusal is said");
}

/// The network in use: its details, Disconnect, Forget (asked first, then back to the
/// page).
#[test]
fn the_details_of_the_network_in_use() {
    let mut app = network_app();
    let _ = press_named(&mut app, "Details of Alex Home");
    goldens(&mut app, "settings-network-details");
    for t in [
        "Signal",
        "Strong",
        "Speed",
        "866 Mb/s",
        "192.168.0.20",
        "192.168.0.1",
    ] {
        assert!(says(&app, t), "{t} shown");
    }
    assert_eq!(
        press_named(&mut app, "Disconnect from Alex Home").audio,
        wifi(WifiRequest::Disconnect)
    );
    let _ = press_named(&mut app, "Forget Alex Home");
    assert_eq!(
        press_named(&mut app, "Forget").audio,
        wifi(WifiRequest::Forget(Ssid(b"Alex Home".to_vec())))
    );
    assert!(
        named(&app, "Details of Alex Home").is_some(),
        "back on the page"
    );
}

/// The VPN switches: one at a time; a failure is said.
#[test]
fn vpn_switches() {
    let mut app = network_app();
    assert_eq!(
        press_named(&mut app, "Work Tunnel").audio,
        wifi(WifiRequest::Vpn(VpnId::for_tests("work"), false))
    );
    // Busy: the switches wait.
    assert!(press_named(&mut app, "Work Tunnel").audio.is_empty());
    app.network_reply(Reply::Network(NetworkDone::Vpn(false)));
    let _ = draw(&mut app);
    assert!(says(&app, "The VPN could not be started or stopped."));
    assert_eq!(
        press_named(&mut app, "Work Tunnel").audio,
        wifi(WifiRequest::Vpn(VpnId::for_tests("work"), false))
    );
    // The state read back ends the wait.
    let mut off = networks();
    off.vpns[0].link = Link::Disconnected;
    app.set_wifi(Some(off));
    let _ = draw(&mut app);
    assert_eq!(
        press_named(&mut app, "Work Tunnel").audio,
        wifi(WifiRequest::Vpn(VpnId::for_tests("work"), true))
    );
}

/// A folder of made-up WireGuard files (never the user's).
fn vpn_folder(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("sash-settings-vpn-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = "BQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQU=";
    std::fs::write(
        dir.join("home-vpn.conf"),
        format!(
            "[Interface]\nPrivateKey = {key}\nAddress = 10.0.0.2/32\nDNS = 10.0.0.1\nPostUp = iptables -A FORWARD\n\n[Peer]\nPublicKey = {key}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = vpn.example.org:51820\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join("broken.conf"), b"\x00\x01binary").unwrap();
    std::fs::write(dir.join("notes.txt"), b"not a conf").unwrap();
    dir
}

/// Add a VPN: the .conf files in the folders looked in; one chosen is read and shown
/// (where it connects, all traffic, its hooks ignored) before Add saves it; a broken
/// one is refused with a reason.
#[test]
fn adding_a_wireguard_vpn() {
    let dir = vpn_folder("add");
    let mut app = defaults()
        .with_wifi(Some(Box::new(NoWifi)))
        .with_vpn_folders(vec![(dir.clone(), "Downloads")]);
    app.page = Page::Network;
    app.set_wifi(Some(networks()));
    app.rebuild();
    let _ = press_named(&mut app, "Add a VPN");
    assert_eq!(focused_name(&app), Some(Text::from("Back to Network")));
    assert!(named(&app, "Add from home-vpn.conf").is_some());
    assert!(named(&app, "Add from notes.txt").is_none());
    goldens(&mut app, "settings-network-add-vpn");
    // Broken: refused, said.
    assert!(
        press_named(&mut app, "Add from broken.conf")
            .audio
            .is_empty()
    );
    assert!(says(&app, "The file is not text."));
    // Good: the import dialog first.
    assert!(
        press_named(&mut app, "Add from home-vpn.conf")
            .audio
            .is_empty()
    );
    assert!(says(&app, "Its PreUp and PostUp commands are never run."));
    goldens(&mut app, "settings-network-import");
    let r = press_named(&mut app, "Add");
    let [Request::Wifi(WifiRequest::AddWireGuard(wg))] = r.audio.as_slice() else {
        panic!("one AddWireGuard, got {} requests", r.audio.len());
    };
    assert!(wg.had_hooks && wg.routes_everything());
    // Back on the page, where the outcome is said.
    assert!(named(&app, "Add a VPN").is_some());
    app.network_reply(Reply::Network(NetworkDone::WireGuard(true)));
    let _ = draw(&mut app);
    assert!(says(&app, "The VPN was added for you. Turn it on above."));
    printed_nothing(&app, &["home-vpn", "example.org"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The hotspot: started and stopped; its name and password shown while it runs (the
/// password hidden until asked); a card or a package missing says so and the switch
/// cannot be used.
#[test]
fn the_hotspot() {
    let mut app = network_app();
    assert_eq!(
        press_named(&mut app, "Hotspot").audio,
        wifi(WifiRequest::Hotspot(true))
    );
    app.network_reply(Reply::Network(NetworkDone::Hotspot(Err(
        HotspotRefused::Failed,
    ))));
    let _ = draw(&mut app);
    assert!(says(&app, "The hotspot could not be started."));
    // As the backend says it while serving: no network in use, no address.
    let mut running = networks();
    running.link = Link::Disconnected;
    running.bitrate = None;
    running.address = None;
    for n in &mut running.networks {
        n.active = false;
    }
    running.hotspot = Hotspot {
        support: HotspotSupport::Ready,
        link: Link::Connected,
        name: Some(ClientText::from("Sash hotspot")),
        password: Some(Secret::new("made-up-pass".into())),
    };
    app.set_wifi(Some(running.clone()));
    let _ = draw(&mut app);
    assert!(
        !says(&app, "The hotspot could not be started."),
        "an old outcome goes once it runs"
    );
    assert!(!says(&app, "made-up-pass"), "hidden until asked");
    let hidden = ClientText::from(
        "Join Sash hotspot with the password \u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}",
    );
    assert!(client_says(&app, &hidden), "the name, the password hidden");
    let _ = press_named(&mut app, "Show the hotspot password");
    assert!(client_says(
        &app,
        &ClientText::from("Join Sash hotspot with the password made-up-pass")
    ));
    // The switch has come to rest.
    sliding::frame(&mut app.ui, 1000);
    sliding::frame(&mut app.ui, 2000);
    goldens(&mut app, "settings-network-hotspot");
    assert_eq!(
        press_named(&mut app, "Hotspot").audio,
        wifi(WifiRequest::Hotspot(false))
    );
    for (support, said) in [
        (
            HotspotSupport::NoApMode,
            "Not available: this Wi-Fi card cannot share a connection",
        ),
        (
            HotspotSupport::NoDnsmasq,
            "Not available: it needs dnsmasq (the dnsmasq-base package)",
        ),
        (
            HotspotSupport::NoDevice,
            "Not available: there is no Wi-Fi card",
        ),
    ] {
        let mut s = networks();
        s.hotspot.support = support;
        app.set_wifi(Some(s));
        let _ = draw(&mut app);
        assert!(says(&app, said), "{said}");
        let switch = named(&app, "Hotspot").unwrap();
        assert!(app.ui.tree().is_disabled(switch));
    }
}

/// ufw keeps the hotspot's devices from getting an address: said under the switch, while it is
/// on and does not let everything in; no other firewall does.
#[test]
fn the_hotspot_and_ufw() {
    use sash_settings::firewall::{Kind, MadeUp, Status};
    let mut without = None;
    for (kind, on, open, said) in [
        (Kind::Ufw, true, true, false),
        (Kind::Ufw, true, false, true),
        (Kind::Ufw, false, false, false),
        (Kind::Firewalld, true, false, false),
        (Kind::Sash, true, false, false),
    ] {
        let mut made = MadeUp::of(kind, on);
        if let Status::Is(s) = &mut made.status {
            s.open = open;
        }
        let mut app = network_app().with_firewall(Box::new(made), false);
        app.open_for_tests(Page::About);
        app.open_for_tests(Page::Network);
        let _ = draw(&mut app);
        let nodes = app.ui.tree().order().len();
        let without = *without.get_or_insert(nodes);
        assert_eq!(nodes > without, said, "{kind:?} {on} {open}");
        if said {
            goldens(&mut app, "settings-network-hotspot-ufw");
        }
    }
}

/// The keyboard reaches every control of the page in document order.
#[test]
fn the_keyboard_walks_the_network_page() {
    let mut app = network_app();
    let mut seen = Vec::new();
    for _ in 0..60 {
        let _ = key(&mut app, Key::Tab);
        if let Some(Text::Own(n)) = focused_name(&app) {
            seen.push(n.to_string());
        }
    }
    let at = |n: &str| {
        seen.iter()
            .position(|x| x == n)
            .unwrap_or_else(|| panic!("{n} reached"))
    };
    assert!(at("Wi-Fi") < at("Join a hidden network"));
    assert!(at("Join a hidden network") < at("Add a VPN"));
    assert!(at("Add a VPN") < at("Hotspot"));
    // Enter on a focused row acts on it.
    while focused_name(&app) != Some(Text::from("Add a VPN")) {
        let _ = key(&mut app, Key::Tab);
    }
    let _ = key(&mut app, Key::Enter);
    assert_eq!(focused_name(&app), Some(Text::from("Back to Network")));
}

/// The page is watched only while it shows (an idle Settings makes no Wi-Fi calls).
#[test]
fn wifi_is_watched_only_on_its_page() {
    let mut app = defaults().with_wifi(Some(Box::new(NoWifi)));
    let _ = draw(&mut app);
    assert!(
        press_named(&mut app, "Network")
            .audio
            .contains(&Request::Wifi(WifiRequest::Watch(true)))
    );
    assert!(
        press_named(&mut app, "Sound")
            .audio
            .contains(&Request::Wifi(WifiRequest::Watch(false)))
    );
}

struct NoBluetooth;

impl sash_shell::system::bluetooth::Bluetooth for NoBluetooth {
    fn state(&mut self) -> Option<BluetoothState> {
        None
    }
    fn set_powered(&mut self, _: bool) -> bool {
        false
    }
    fn connect(&mut self, _: &DeviceId) -> bool {
        false
    }
    fn disconnect(&mut self, _: &DeviceId) -> bool {
        false
    }
}

fn device(id: &str, name: Option<&str>, kind: Kind, connected: bool) -> Device {
    Device {
        id: DeviceId::for_tests(id),
        name: name.map(|n| ClientText::new(n.as_bytes())),
        kind,
        connected,
        battery: None,
        heard: false,
    }
}

/// Made-up devices: connected headphones with a battery, a connected keyboard, a mouse,
/// one with no name; a phone and a speaker nearby.
fn paired() -> BluetoothState {
    let mut headphones = device("headphones", Some("Alex Headphones"), Kind::Audio, true);
    headphones.battery = Some(65);
    let mut keyboard = device("keyboard", Some("Desk Keyboard"), Kind::Keyboard, true);
    keyboard.battery = Some(20);
    BluetoothState {
        powered: true,
        blocked: false,
        devices: vec![
            headphones,
            keyboard,
            device("mouse", Some("Desk Mouse"), Kind::Mouse, false),
            device("nameless", None, Kind::Other, false),
        ],
        discovering: true,
        nearby: vec![
            device("phone", Some("Stranger Phone"), Kind::Phone, false),
            device("speaker", Some("Kitchen Speaker"), Kind::Audio, false),
        ],
        alias: Some(ClientText::from("Alex Desk")),
    }
}

fn bluetooth_app() -> SettingsApp {
    let mut app = defaults().with_bluetooth(Some(Box::new(NoBluetooth)));
    app.page = Page::Bluetooth;
    app.set_bluetooth(Some(paired()));
    app.rebuild();
    let _ = draw(&mut app);
    app
}

fn bt(r: BluetoothRequest) -> Vec<Request> {
    vec![Request::Bluetooth(r)]
}

/// The page to the mockup: the switch with the name others see, My devices (battery,
/// sound), Nearby while looking, Files not available; names never printed.
#[test]
fn the_bluetooth_page() {
    let mut app = bluetooth_app();
    goldens(&mut app, "settings-bluetooth");
    assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
    for t in [
        "My devices",
        "Nearby",
        "Looking for devices",
        "Files",
        "Receive files from paired devices",
        "Connected, used for sound",
        "65%",
        "20%",
    ] {
        assert!(says(&app, t), "{t} shown");
    }
    assert!(named(&app, "Connect Desk Mouse").is_some());
    assert!(named(&app, "Connect unnamed device").is_some());
    assert!(
        named(&app, "Connect Alex Headphones").is_none(),
        "connected"
    );
    assert!(named(&app, "Pair with Stranger Phone").is_some());
    let files = named(&app, "Receive files from paired devices").unwrap();
    assert!(app.ui.tree().is_disabled(files));
    printed_nothing(&app, &["Alex", "Desk", "Stranger", "Kitchen"]);
    // The sidebar says On (mockup 41).
    assert!(says(&app, "On"));
    // Without BlueZ; blocked by a switch.
    let mut bare = defaults();
    bare.page = Page::Bluetooth;
    bare.rebuild();
    let _ = draw(&mut bare);
    assert!(named(&bare, "Bluetooth power").is_none());
    let mut blocked = paired();
    blocked.powered = false;
    blocked.blocked = true;
    app.set_bluetooth(Some(blocked));
    let _ = draw(&mut app);
    let switch = named(&app, "Bluetooth power").expect("switch");
    assert!(app.ui.tree().is_disabled(switch));
}

/// Connect, Disconnect from the More menu, one at a time, a failure said, the switch.
#[test]
fn connecting_a_device() {
    let mut app = bluetooth_app();
    assert_eq!(
        press_named(&mut app, "Connect Desk Mouse").audio,
        bt(BluetoothRequest::Connect(DeviceId::for_tests("mouse")))
    );
    let pair = named(&app, "Connect unnamed device").unwrap();
    assert!(app.ui.tree().is_disabled(pair), "one at a time");
    app.device_done(DeviceId::for_tests("mouse"), false);
    let _ = draw(&mut app);
    assert!(app.bluetooth_note.is_some(), "the failure is said");
    assert!(
        press_named(&mut app, "More for Alex Headphones")
            .audio
            .is_empty()
    );
    assert_eq!(
        press_named(&mut app, "Disconnect").audio,
        bt(BluetoothRequest::Disconnect(DeviceId::for_tests(
            "headphones"
        )))
    );
    app.device_done(DeviceId::for_tests("headphones"), true);
    assert_eq!(
        press_named(&mut app, "Bluetooth power").audio,
        bt(BluetoothRequest::Power(false))
    );
    assert!(named(&app, "Connect Desk Mouse").is_none(), "off: no list");
}

/// Pairing: a code confirmed in the dialog with the large code (mockup 45), a PIN
/// typed (refused when it is not one, kept across a read), Escape answers No.
#[test]
fn pairing_a_device() {
    let id = DeviceId::for_tests;
    let mut app = bluetooth_app();
    assert_eq!(
        press_named(&mut app, "Pair with Stranger Phone").audio,
        bt(BluetoothRequest::Pair(id("phone")))
    );
    assert!(
        named(&app, "Pair with Kitchen Speaker").is_none(),
        "one pairing at a time: only that device shows"
    );
    app.bluetooth_reply(Reply::PairAsk(Ask::Confirm(123_456)));
    let _ = draw(&mut app);
    for digit in ["1", "2", "3", "4", "5", "6"] {
        assert!(says(&app, digit), "{digit} in the code");
    }
    goldens(&mut app, "settings-bluetooth-pairing");
    assert_eq!(
        press_named(&mut app, "Pair").audio,
        bt(BluetoothRequest::Answer(Answer::Yes))
    );
    assert_eq!(app.ui.focused(), named(&app, "Bluetooth power"));
    app.bluetooth_reply(Reply::Paired(id("phone"), false));
    let _ = draw(&mut app);
    assert!(app.bluetooth_note.is_some(), "the failure is said");
    // A PIN.
    let _ = press_named(&mut app, "Pair with Kitchen Speaker");
    app.bluetooth_reply(Reply::PairAsk(Ask::Pin));
    let _ = draw(&mut app);
    let _ = draw(&mut app);
    let field = named(&app, "PIN").expect("the PIN field");
    assert_eq!(app.ui.focused(), Some(field));
    app.ui.set_field_text(field, "12 34");
    assert!(press_named(&mut app, "Pair").audio.is_empty());
    assert!(app.bluetooth_note.is_some(), "not a PIN: said");
    let field = named(&app, "PIN").unwrap();
    app.ui.set_field_text(field, "0000");
    let mut read = paired();
    read.devices.pop();
    app.set_bluetooth(Some(read));
    let _ = draw(&mut app);
    let field = named(&app, "PIN").unwrap();
    assert_eq!(app.ui.field_text(field), Some("0000"), "kept across a read");
    assert_eq!(
        press(&mut app, field).audio,
        bt(BluetoothRequest::Answer(Answer::Text("0000".into())))
    );
    // Escape on a question ends it (answered No; no system thread in tests).
    app.bluetooth_reply(Reply::PairAsk(Ask::Confirm(42)));
    let _ = draw(&mut app);
    assert!(named(&app, "Pair").is_some());
    assert!(!key(&mut app, Key::Escape).quit);
    assert!(named(&app, "Pair").is_none(), "the dialog closed");
    printed_nothing(&app, &["Stranger", "Kitchen"]);
}

/// Forget asks first in the red dialog; Cancel sends nothing and goes back to the
/// device's More button.
#[test]
fn forgetting_a_device() {
    let mut app = bluetooth_app();
    let _ = press_named(&mut app, "More for Desk Mouse");
    assert!(press_named(&mut app, "Forget").audio.is_empty());
    goldens(&mut app, "settings-bluetooth-forget");
    assert!(named(&app, "Cancel").is_some(), "asked first");
    assert!(press_named(&mut app, "Cancel").audio.is_empty());
    assert_eq!(app.ui.focused(), named(&app, "More for Desk Mouse"));
    let _ = press_named(&mut app, "More for Desk Mouse");
    let _ = press_named(&mut app, "Forget");
    assert!(!key(&mut app, Key::Escape).quit);
    assert!(named(&app, "Cancel").is_none(), "Escape closed it");
    let _ = press_named(&mut app, "More for Desk Mouse");
    let _ = press_named(&mut app, "Forget");
    assert_eq!(
        press_named(&mut app, "Forget").audio,
        bt(BluetoothRequest::Forget(DeviceId::for_tests("mouse")))
    );
    app.bluetooth_reply(Reply::Forgot(DeviceId::for_tests("mouse"), false));
    assert!(app.bluetooth_note.is_some());
}

/// The keyboard walks the page in order.
#[test]
fn the_keyboard_walks_the_bluetooth_page() {
    let mut app = bluetooth_app();
    let mut seen = Vec::new();
    for _ in 0..40 {
        let _ = key(&mut app, Key::Tab);
        if let Some(Text::Own(n)) = focused_name(&app) {
            seen.push(n.to_string());
        }
    }
    let at = |n: &str| {
        seen.iter()
            .position(|x| x == n)
            .unwrap_or_else(|| panic!("{n} reached"))
    };
    assert!(at("Bluetooth power") < at("Connect unnamed device"));
    assert!(at("Connect unnamed device") < at("Stop searching"));
}

/// Bluetooth is watched only while its page shows.
#[test]
fn bluetooth_is_watched_only_on_its_page() {
    let mut app = defaults().with_bluetooth(Some(Box::new(NoBluetooth)));
    let _ = draw(&mut app);
    assert!(
        press_named(&mut app, "Bluetooth")
            .audio
            .contains(&Request::Bluetooth(BluetoothRequest::Watch(true)))
    );
    assert!(
        press_named(&mut app, "Sound")
            .audio
            .contains(&Request::Bluetooth(BluetoothRequest::Watch(false)))
    );
}

/// The shell asks for a page (2026-12-25). The one with a password half typed: the
/// dialog and the text stay, over that page. Another one: it opens, the dialog closed.
#[test]
fn a_page_asked_for_keeps_the_password_being_typed_on_it() {
    let mut app = network_app();
    let _ = press_named(&mut app, "Connect to Neighbour 5G");
    app.ui.type_text("half", Duration::ZERO);
    assert!(app.settings_arrived_for_tests(&[("settings.page", "network")]));
    let _ = draw(&mut app);
    assert_eq!(app.page, Page::Network);
    let field = named(&app, "Password").expect("the dialog stays");
    assert_eq!(app.ui.field_text(field), Some("half"));
    assert_eq!(app.ui.focused(), Some(field));
    assert!(app.settings_arrived_for_tests(&[("settings.page", "bluetooth")]));
    let _ = draw(&mut app);
    assert_eq!(app.page, Page::Bluetooth);
    assert_eq!(named(&app, "Password"), None);
}

#[path = "../../sash-ui/tests/support/sliding.rs"]
mod sliding;

/// The VPN's and the hotspot's switches turn when NetworkManager has done it, however long
/// that takes, and slide then (docs/design.md, "SWITCH").
#[test]
fn the_vpn_and_the_hotspot_slide_when_they_answer() {
    let mut app = network_app();
    sliding::frame(&mut app.ui, 1000);
    for (name, t) in [("Work Tunnel", 10_000), ("Hotspot", 20_000)] {
        let _ = press_named(&mut app, name);
        sliding::frame(&mut app.ui, t);
        let mut state = app.wifi.clone().flatten().expect("the state");
        match name {
            "Hotspot" => state.hotspot.link = Link::Connected,
            _ => state.vpns[0].link = Link::Disconnected,
        }
        app.set_wifi(Some(state));
        let name = Text::Client(ClientText::from(name));
        assert!(sliding::slides(&mut app.ui, name, t + 3000), "{t}");
    }
}
