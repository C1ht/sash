// SPDX-License-Identifier: Apache-2.0

//! Quick settings and the clock panel as drawn, in every state of the designs 80 and 81
//! (docs/design.md), dark and light: goldens over a flat stand-in for the blurred
//! wallpaper. All content is made up. SASH_UI_BLESS=1 writes them (looked at beside the
//! design before keeping).

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use sash_calendar::date::Date;
use sash_shell::{
    clock::Local,
    notifications::NoteIcon,
    popover::{
        BluetoothDetail, DayEvent, ListItem, Popover, Quick, QuickBluetooth, QuickDisplay,
        QuickMedia, QuickOutput, QuickWifi, WifiDetail,
    },
    system::{
        audio::{Endpoint, Level, Stream},
        bluetooth, media,
        wifi::{self, Security},
    },
};
use sash_text::ClientText;
use sash_ui::{
    Canvas, IconRaster, IconSource, Input, Key, Pointer, Rect, Symbol, Text, View,
    icon::IconLoader, theme::Theme,
};

/// A clock that only goes forward: every call is ten seconds later, so whatever fades
/// has finished.
fn now() -> Duration {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CLOCK: AtomicU64 = AtomicU64::new(1);
    Duration::from_secs(10 * CLOCK.fetch_add(1, Ordering::Relaxed))
}

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(pixels).expect("png data");
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)"),
    ));
    let mut reader = decoder.read_info().expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    // As sash-ui's goldens: within 2 on all but 0.5% of the pixels, none beyond 32.
    let mut off = 0usize;
    let mut worst = 0u8;
    for (a, b) in pixels.chunks(4).zip(data.chunks(4)) {
        let d = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max();
        let d = d.unwrap_or(0);
        off += usize::from(d > 2);
        worst = worst.max(d);
    }
    assert!(
        off <= (w * h) as usize / 200 && worst <= 32,
        "{name}: {off} off, worst {worst}"
    );
}

/// The panel at its size, `scale` buffer pixels to one, over a flat colour like the
/// blurred wallpaper behind the design's.
fn draw(p: &mut Popover, light: bool, scale: f32) -> (Vec<u8>, u32, u32) {
    let (w, h) = p.size();
    View::configure(&mut p.ui, (w, h));
    // What fades in or out has finished.
    p.ui.advance(now());
    let (pw, ph) = (
        (w as f32 * scale).round() as u32,
        (h as f32 * scale).round() as u32,
    );
    let mut top = vec![0u8; (pw * ph * 4) as usize];
    let mut canvas = Canvas::new(&mut top, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
        .expect("canvas")
        .with_scale(scale);
    p.ui.draw(&mut canvas);
    let under: [u8; 3] = if light { [201, 214, 214] } else { [46, 66, 70] };
    let mut out = Vec::with_capacity(top.len());
    for t in top.as_chunks::<4>().0 {
        let keep = 255 - u32::from(t[3]);
        for c in 0..3 {
            out.push((u32::from(t[c]) + (u32::from(under[c]) * keep + 127) / 255).min(255) as u8);
        }
        out.push(255);
    }
    (out, pw, ph)
}

/// Both themes; every control is named.
fn pictures(p: &mut Popover, name: &str) {
    pictures_at(p, name, None);
}

/// The same with the pointer on a control.
fn pictures_at(p: &mut Popover, name: &str, at: Option<&str>) {
    assert_eq!(p.ui.issues(), vec![], "{name}");
    for (light, mode) in [(false, "dark"), (true, "light")] {
        p.set_theme(if light { Theme::light() } else { Theme::dark() });
        if let Some(at) = at {
            point_at(p, at);
        }
        let (pixels, w, h) = draw(p, light, 1.0);
        golden(&format!("{name}-{mode}-x1"), &pixels, w, h);
    }
    p.set_theme(Theme::dark());
}

/// A made-up app icon: a rounded square of one colour.
struct AppIcon([f32; 3]);

impl IconSource for AppIcon {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        let mut out = Vec::with_capacity((px * px * 4) as usize);
        let r = px as f32 * 0.236;
        for y in 0..px {
            for x in 0..px {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let (cx, cy) = (fx.clamp(r, px as f32 - r), fy.clamp(r, px as f32 - r));
                let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
                let a = (r + 0.5 - d).clamp(0.0, 1.0);
                out.extend(self.0.map(|v| (v * a) as u8));
                out.push((a * 255.0) as u8);
            }
        }
        Some(Rc::new(IconRaster::Color(out)))
    }
}

fn icon(r: f32, g: f32, b: f32) -> Option<Rc<dyn IconSource>> {
    Some(Rc::new(AppIcon([r, g, b])))
}

fn loader() -> Rc<RefCell<IconLoader>> {
    Rc::new(RefCell::new(IconLoader::new(
        Vec::new(),
        Vec::new(),
        "",
        false,
    )))
}

fn text(t: &str) -> ClientText {
    ClientText::from(t)
}

fn find(p: &Popover, name: &str) -> sash_ui::NodeId {
    let client = Text::from(text(name));
    p.ui.semantics()
        .iter()
        .find(|s| {
            s.focusable
                && (s.name == Some(&client) || matches!(s.name, Some(Text::Own(n)) if n == name))
        })
        .map(|s| s.id)
        .unwrap_or_else(|| panic!("no control {name}"))
}

/// Presses a control and lets the panel take it, with no focus ring left.
fn press(p: &mut Popover, name: &str) {
    let (w, h) = p.size();
    View::configure(&mut p.ui, (w, h));
    let id = find(p, name);
    p.ui.set_focus(Some(id));
    p.ui.key(Key::Enter, now());
    p.handle();
    // A field keeps the keyboard.
    if !p.ui.focused().is_some_and(|f| p.ui.field_text(f).is_some()) {
        p.ui.set_focus(None);
    }
}

fn point_at(p: &mut Popover, name: &str) {
    let (w, h) = p.size();
    View::configure(&mut p.ui, (w, h));
    let r = p.ui.tree().get(find(p, name)).expect("node").rect();
    let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
    p.input(Input::Pointer(Pointer::Motion { x, y }), now());
    p.handle();
}

fn level(percent: u8) -> Option<Level> {
    Some(Level {
        percent,
        muted: false,
    })
}

fn everything() -> Quick {
    Quick {
        dark: true,
        settings: true,
        output: level(62),
        input: level(80),
        brightness: Some(75),
        wifi: Some(QuickWifi {
            enabled: true,
            detail: WifiDetail::Connected(text("Hjem-5G")),
        }),
        bluetooth: Some(QuickBluetooth {
            powered: true,
            detail: BluetoothDetail::Device(Some(text("Headphones"))),
        }),
        battery: Some("72%, about 3 hours".into()),
        ..Quick::default()
    }
}

fn playing() -> QuickMedia {
    let side = 64u32;
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            rgba.extend_from_slice(&[(x * 4) as u8, (y * 3) as u8, 160, 255]);
        }
    }
    QuickMedia {
        key: 1,
        title: text("Night Drive"),
        artist: text("Low Tide"),
        player: text("Music"),
        icon: None,
        art: Some(std::sync::Arc::new(media::Art { rgba, side })),
        playing: true,
        can_previous: true,
        can_next: true,
        can_play_pause: true,
    }
}

fn quick(q: Quick, media: bool) -> Popover {
    let mut p = Popover::quick_settings(Theme::dark(), true, loader(), q);
    p.set_media(media.then(playing));
    p
}

#[test]
fn quick_settings() {
    let mut p = quick(everything(), true);
    assert_eq!(p.size(), (377, 440), "the design's size");
    pictures(&mut p, "panel-quick");
    let (pixels, w, h) = draw(&mut p, false, 1.5);
    golden("panel-quick-dark-x1.5", &pixels, w, h);
    let (pixels, w, h) = draw(&mut p, false, 2.0);
    golden("panel-quick-dark-x2", &pixels, w, h);
    // Pointed at: the arrow's own button.
    pictures_at(&mut p, "panel-quick-pointed", Some("Wi-Fi networks"));

    // Muted: the track is grey and keeps its level.
    let mut q = everything();
    q.output = Some(Level {
        percent: 62,
        muted: true,
    });
    q.input = Some(Level {
        percent: 80,
        muted: true,
    });
    pictures(&mut quick(q, false), "panel-quick-muted");

    // A computer with a cable: no battery.
    let mut q = everything();
    q.wifi = Some(QuickWifi {
        enabled: true,
        detail: WifiDetail::Wired,
    });
    q.bluetooth = Some(QuickBluetooth {
        powered: true,
        detail: BluetoothDetail::On,
    });
    q.battery = None;
    let mut p = quick(q, true);
    assert_eq!(p.size(), (377, 440));
    pictures(&mut p, "panel-quick-wired");

    // Nothing on.
    let mut q = everything();
    q.wifi = Some(QuickWifi {
        enabled: false,
        detail: WifiDetail::Off,
    });
    q.bluetooth = Some(QuickBluetooth {
        powered: false,
        detail: BluetoothDetail::Off,
    });
    q.output = Some(Level {
        percent: 0,
        muted: true,
    });
    q.do_not_disturb = true;
    q.input = Some(Level {
        percent: 80,
        muted: true,
    });
    pictures(&mut quick(q, false), "panel-quick-nothing-on");

    // No Bluetooth in the computer: Wi-Fi has the whole row.
    let mut q = everything();
    q.bluetooth = None;
    pictures(&mut quick(q, false), "panel-quick-no-bluetooth");
    // Nothing the system can tell.
    pictures(
        &mut quick(Quick::default(), false),
        "panel-quick-nothing-known",
    );
    // Glass off.
    let mut p = Popover::quick_settings(Theme::dark(), false, loader(), everything());
    pictures(&mut p, "panel-quick-solid");
    // A short screen: it scrolls.
    let mut p = quick(everything(), true);
    p.set_max_height(300);
    assert_eq!(p.size().1, 300);
    pictures(&mut p, "panel-quick-short");
}

#[test]
fn app_volumes_and_displays() {
    let mut p = quick(everything(), true);
    press(&mut p, "Apps' volume");
    let names = [
        ("Steam", 0, true),
        ("Discord", 55, false),
        ("Browser", 100, false),
        ("Spotify", 80, false),
    ];
    let streams: Vec<Stream> = names
        .iter()
        .enumerate()
        .map(|(i, (name, percent, muted))| Stream {
            id: i as u32 + 1,
            name: text(name),
            identity: Default::default(),
            level: Some(Level {
                percent: *percent,
                muted: *muted,
            }),
        })
        .collect();
    let icons: HashMap<u32, Rc<dyn IconSource>> = HashMap::from([
        (1, icon(30.0, 60.0, 110.0).unwrap()),
        (2, icon(90.0, 100.0, 235.0).unwrap()),
        (3, icon(235.0, 120.0, 40.0).unwrap()),
        (4, icon(40.0, 180.0, 90.0).unwrap()),
    ]);
    let output = |id, name: &str, default, battery| QuickOutput {
        endpoint: Endpoint {
            id,
            name: text(name),
            default,
        },
        battery,
    };
    p.set_streams(streams, icons);
    p.set_outputs(vec![
        output(40, "Headphones", true, Some(80)),
        output(41, "Speakers", false, None),
        output(42, "Living room TV", false, None),
    ]);
    pictures(&mut p, "panel-quick-apps");
    // More than six: they scroll in their part.
    let many: Vec<Stream> = (1..=9)
        .map(|id| Stream {
            id,
            name: text(&format!("App {id}")),
            identity: Default::default(),
            level: level(50),
        })
        .collect();
    p.set_streams(many, HashMap::new());
    pictures(&mut p, "panel-quick-many-apps");

    let mut q = everything();
    q.brightness = Some(65);
    q.displays = vec![
        QuickDisplay {
            connector: "DP-2".into(),
            label: "Left, 27 inch".into(),
            percent: Some(65),
        },
        QuickDisplay {
            connector: "eDP-1".into(),
            label: "Laptop screen".into(),
            percent: Some(40),
        },
    ];
    let mut p = quick(q, false);
    pictures(&mut p, "panel-quick-displays-shut");
    press(&mut p, "Other displays' brightness");
    pictures(&mut p, "panel-quick-displays");
}

fn networks() -> wifi::WifiState {
    let network = |name: &str, strength, security, saved, active| wifi::Network {
        ssid: name.as_bytes().to_vec(),
        name: text(name),
        strength,
        security,
        saved,
        active,
    };
    wifi::WifiState {
        metered: false,
        wifi: true,
        address: None,
        wired: None,
        enabled: true,
        hardware: true,
        link: wifi::Link::Connected,
        networks: vec![
            network("Hjem-5G", 90, Security::Personal, true, true),
            network("Hjem-2.4G", 80, Security::Personal, true, false),
            network("Gæstenet", 75, Security::Personal, true, false),
            network("Værksted", 50, Security::Personal, true, false),
            network("Nabo-Fiber", 60, Security::Personal, false, false),
            network("Cafe Linden guests", 55, Security::Open, false, false),
            network("Router-4F2A", 30, Security::Personal, false, false),
        ],
        bitrate: None,
        vpns: Vec::new(),
        hotspot: wifi::Hotspot::default(),
    }
}

fn devices() -> bluetooth::BluetoothState {
    use bluetooth::Kind;
    let device = |path: &str, name: &str, kind, connected, battery, heard| bluetooth::Device {
        id: bluetooth::DeviceId::for_tests(path),
        name: Some(text(name)),
        kind,
        connected,
        battery,
        heard,
    };
    bluetooth::BluetoothState {
        powered: true,
        blocked: false,
        devices: vec![
            device("/h", "Studio headphones", Kind::Audio, true, Some(80), true),
            device("/k", "Keyboard", Kind::Keyboard, false, None, false),
            device("/m", "Mouse", Kind::Mouse, false, None, true),
            device("/p", "Phone", Kind::Phone, false, None, true),
        ],
        discovering: true,
        nearby: vec![
            device("/s", "Kitchen speaker", Kind::Speaker, false, None, true),
            device("/t", "Living room TV", Kind::Display, false, None, true),
        ],
        alias: None,
    }
}

fn page(arrow: &str, networks: &wifi::WifiState, devices: &bluetooth::BluetoothState) -> Popover {
    let mut q = everything();
    q.wifi = Some(QuickWifi::from_state(networks));
    q.bluetooth = Some(QuickBluetooth::from_state(devices));
    let mut p = quick(q, true);
    p.set_lists(Some(networks), Some(devices));
    press(&mut p, arrow);
    p
}

#[test]
fn the_wifi_and_bluetooth_pages() {
    let mut p = page("Wi-Fi networks", &networks(), &devices());
    assert_eq!(p.size(), (377, 528), "the design's size");
    pictures_at(&mut p, "panel-wifi", Some("Nabo-Fiber"));
    press(&mut p, "Nabo-Fiber");
    assert!(p.types_password(), "the field has the keyboard");
    p.input(Input::Text("correcthorse".into()), now());
    p.handle();
    assert_eq!(p.size(), (377, 528), "the height is steady");
    pictures(&mut p, "panel-wifi-password");
    press(&mut p, "Show the password");
    pictures(&mut p, "panel-wifi-password-shown");
    let mut off = networks();
    off.enabled = false;
    off.link = wifi::Link::Disconnected;
    let mut p = page("Wi-Fi networks", &off, &devices());
    assert_eq!(p.size(), (377, 528));
    pictures(&mut p, "panel-wifi-off");

    let mut p = page("Bluetooth devices", &networks(), &devices());
    // It was asked for and did not answer.
    p.system_reply(&sash_shell::system::Reply::DeviceDone(
        bluetooth::DeviceId::for_tests("/k"),
        false,
    ));
    assert_eq!(p.size(), (377, 528));
    pictures(&mut p, "panel-bluetooth");
    press(&mut p, "Kitchen speaker");
    pictures(&mut p, "panel-bluetooth-pairing");
    let mut off = devices();
    off.powered = false;
    let mut p = page("Bluetooth devices", &networks(), &off);
    pictures(&mut p, "panel-bluetooth-off");
}

// ---- The clock panel ---------------------------------------------------------------------

fn today() -> Option<Local> {
    Some(Local {
        hour: 14,
        minute: 32,
        second: 0,
        weekday: 6,
        day: 7,
        month: 10,
        year: 2026,
    })
}

fn day(m: u32, d: u32) -> Date {
    Date::new(2026, m, d).expect("a date")
}

fn events() -> Vec<DayEvent> {
    let event = |on: Date, minute, name: &str, detail: &str| DayEvent {
        first: on,
        last: on,
        minute: Some(minute),
        name: text(name),
        detail: text(detail),
    };
    vec![
        event(
            day(11, 7),
            16 * 60,
            "Bike service",
            "Pick up before closing",
        ),
        event(day(11, 7), 19 * 60 + 30, "Dinner", "At home, 4 people"),
        event(day(11, 10), 600, "Dentist", ""),
        event(day(11, 12), 9 * 60 + 30, "Stand-up", "Room 2"),
        event(day(11, 12), 17 * 60, "Swimming", "With Sam"),
        event(day(11, 20), 600, "Review", ""),
    ]
}

fn note(id: u32, app: &str, title: &str, body: &str, time: &str) -> ListItem {
    ListItem {
        id,
        app: text(app),
        summary: text(title),
        body: text(body),
        time: Some(time.into()),
        icon: NoteIcon::None,
        app_icon: match app {
            "Telegram" => icon(60.0, 160.0, 220.0),
            "Discord" => icon(90.0, 100.0, 235.0),
            _ => icon(40.0, 150.0, 140.0),
        },
        plate: None,
        critical: false,
        entry: Some(app.to_lowercase()),
        value: None,
    }
}

fn three() -> Vec<ListItem> {
    vec![
        note(
            3,
            "Telegram",
            "Maya Okafor",
            "Are we still on for the harbour walk?",
            "14:08",
        ),
        note(
            2,
            "Discord",
            "Daniel Reyes",
            "The photos from the lake are up",
            "13:51",
        ),
        note(
            1,
            "Software",
            "2 updates ready",
            "Restart when it suits you",
            "12:30",
        ),
    ]
}

/// A chat with several, a battery nearly empty and a copy under way.
fn several(alone: bool) -> Vec<ListItem> {
    let chat = [
        ("Harbour walk", "Daniel: I can bring the thermos", "14:26"),
        ("Harbour walk", "Maya: Ten at the old crane?", "14:25"),
        ("Sam Larsen", "Sent you a voice message", "14:12"),
        (
            "Maya Okafor",
            "Are we still on for the harbour walk?",
            "14:08",
        ),
    ];
    let mut list = Vec::new();
    if !alone {
        let mut battery = note(20, "Power", "Battery at 5%", "Plug in soon", "14:31");
        battery.critical = true;
        battery.app_icon = None;
        battery.plate = Some(Symbol::Notifications);
        let mut copy = note(
            19,
            "Files",
            "Copying 214 items",
            "About 2 minutes left",
            "14:28",
        );
        copy.value = Some(62);
        list.extend([battery, copy]);
    }
    for (i, (title, body, time)) in chat.into_iter().enumerate() {
        list.push(note(10 - i as u32, "Telegram", title, body, time));
    }
    list
}

fn clock(notes: Vec<ListItem>, dnd: bool) -> Popover {
    let mut p = Popover::calendar(
        Theme::dark(),
        true,
        loader(),
        today(),
        Some("Copenhagen".into()),
        true,
    );
    p.set_notes(notes);
    p.set_quick(Quick {
        do_not_disturb: dnd,
        ..Quick::default()
    });
    let days = p.days_wanted().expect("the clock panel's days");
    p.set_events(days, events());
    p
}

#[test]
fn the_clock_panel() {
    let mut p = clock(three(), false);
    assert_eq!(p.size(), (377, 672), "the design's size");
    pictures(&mut p, "panel-clock");
    let (pixels, w, h) = draw(&mut p, false, 1.5);
    golden("panel-clock-dark-x1.5", &pixels, w, h);
    let (pixels, w, h) = draw(&mut p, false, 2.0);
    golden("panel-clock-dark-x2", &pixels, w, h);
    // Pointed at: the time is a close button.
    pictures_at(&mut p, "panel-clock-pointed", Some("Daniel Reyes"));
    pictures(&mut clock(three(), true), "panel-clock-quiet");

    let mut p = clock(Vec::new(), false);
    assert_eq!(p.size(), (377, 507), "the month moves up");
    pictures(&mut p, "panel-clock-empty");
    // A day with nothing on it, and one with two events: the month stays put.
    press(&mut p, "Wednesday 18 November");
    assert_eq!(p.size(), (377, 507));
    pictures(&mut p, "panel-clock-nothing-planned");

    let mut p = clock(three()[..1].to_vec(), false);
    press(&mut p, "Thursday 12 November");
    pictures(&mut p, "panel-clock-another-day");

    let mut p = clock(several(false), false);
    pictures(&mut p, "panel-clock-several");
    let mut p = clock(several(true), false);
    press(&mut p, "Harbour walk");
    pictures(&mut p, "panel-clock-opened");

    // Screens too low for all of it: the events go, then the third notification, then
    // the rest scrolls.
    for (height, name) in [
        (640, "panel-clock-low"),
        (500, "panel-clock-lower"),
        (400, "panel-clock-lowest"),
    ] {
        let mut p = clock(three(), false);
        p.set_max_height(height);
        assert!(p.size().1 <= height as u32, "{name}: {:?}", p.size());
        pictures(&mut p, name);
    }
}
