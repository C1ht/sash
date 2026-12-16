// SPDX-License-Identifier: Apache-2.0

//! The media watcher against stand-in players on a private bus (never the session's).

use super::*;
use crate::test_bus::PrivateBus;

/// What a stand-in player says, and what was asked of it.
#[derive(Clone)]
struct Said {
    identity: String,
    desktop: String,
    status: String,
    metadata: Vec<(&'static str, Value<'static>)>,
    position: i64,
    can: bool,
    can_control: bool,
    calls: Vec<&'static str>,
}

impl Said {
    fn playing(title: &str) -> Self {
        Self {
            identity: "Stand-in".into(),
            desktop: "stand-in".into(),
            status: "Playing".into(),
            metadata: vec![
                ("xesam:title", Value::from(title.to_owned())),
                (
                    "xesam:artist",
                    Value::from(vec!["Halden Quartet".to_owned(), "Guest".to_owned()]),
                ),
                ("mpris:length", Value::I64(222_000_000)),
                (
                    "mpris:artUrl",
                    Value::from("https://example.invalid/a.jpg".to_owned()),
                ),
            ],
            position: 84_000_000,
            can: true,
            can_control: true,
            calls: Vec::new(),
        }
    }

    fn metadata(&self) -> HashMap<String, OwnedValue> {
        self.metadata
            .iter()
            .map(|(k, v)| {
                (
                    (*k).to_owned(),
                    OwnedValue::try_from(v.try_clone().unwrap()).unwrap(),
                )
            })
            .collect()
    }
}

type Shared = Arc<Mutex<Said>>;

struct Root(Shared);

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn identity(&self) -> String {
        self.0.lock().unwrap().identity.clone()
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        self.0.lock().unwrap().desktop.clone()
    }
}

struct Iface(Shared);

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Iface {
    fn play_pause(&self) {
        self.0.lock().unwrap().calls.push("PlayPause");
    }

    fn next(&self) {
        self.0.lock().unwrap().calls.push("Next");
    }

    fn previous(&self) {
        self.0.lock().unwrap().calls.push("Previous");
    }

    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.0.lock().unwrap().status.clone()
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        self.0.lock().unwrap().metadata()
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        self.0.lock().unwrap().position
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.0.lock().unwrap().can
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.0.lock().unwrap().can
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.0.lock().unwrap().can
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.0.lock().unwrap().can
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        self.0.lock().unwrap().can_control
    }
}

struct StandIn {
    said: Shared,
    conn: zbus::blocking::Connection,
}

impl StandIn {
    fn start(bus: &PrivateBus, name: &str, said: Said) -> Self {
        let said = Arc::new(Mutex::new(said));
        let conn = bus
            .builder()
            .serve_at(PATH, Root(said.clone()))
            .unwrap()
            .serve_at(PATH, Iface(said.clone()))
            .unwrap()
            .name(format!("{PREFIX}{name}"))
            .unwrap()
            .build()
            .unwrap();
        Self { said, conn }
    }

    /// Changes what it says and tells the bus (PropertiesChanged on the Player).
    fn change(&self, f: impl FnOnce(&mut Said)) {
        let changed = {
            let mut said = self.said.lock().unwrap();
            f(&mut said);
            let mut changed: HashMap<String, OwnedValue> = HashMap::new();
            changed.insert(
                "PlaybackStatus".into(),
                OwnedValue::try_from(Value::from(said.status.clone())).unwrap(),
            );
            changed.insert(
                "Metadata".into(),
                OwnedValue::try_from(Value::from(said.metadata())).unwrap(),
            );
            for name in ["CanGoNext", "CanGoPrevious", "CanPlay", "CanPause"] {
                changed.insert(name.into(), OwnedValue::from(said.can));
            }
            changed.insert("CanControl".into(), OwnedValue::from(said.can_control));
            changed
        };
        self.conn
            .emit_signal(
                None::<()>,
                PATH,
                PROPERTIES,
                "PropertiesChanged",
                &(PLAYER, changed, Vec::<String>::new()),
            )
            .unwrap();
    }

    fn calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.said.lock().unwrap().calls)
    }
}

/// Takes snapshots until `done` holds for the newest one (5 s at most).
fn until(
    media: &Media,
    what: &str,
    done: impl Fn(&Option<NowPlaying>) -> bool,
) -> Option<NowPlaying> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut newest = None;
    loop {
        if let Some(s) = media.take() {
            newest = Some(s);
        }
        if let Some(s) = &newest
            && done(s)
        {
            return s.clone();
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn titled(s: &Option<NowPlaying>, title: &str) -> bool {
    s.as_ref()
        .is_some_and(|n| n.title == ClientText::from(title))
}

/// A player already on the bus is found (a shell restarted while locked), read and
/// followed: paused, sought, asked to play, gone with its connection.
#[test]
fn a_player_on_the_bus_is_found_and_followed() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let player = StandIn::start(&bus, "standin", Said::playing("Night Route"));
    let media = Media::serve(bus.builder());
    let now = until(&media, "the player", |s| titled(s, "Night Route")).unwrap();
    assert!(now.playing);
    assert!(now.player == ClientText::from("Stand-in"));
    assert!(now.artist == ClientText::from("Halden Quartet, Guest"));
    assert_eq!(now.desktop.as_deref(), Some("stand-in"));
    assert_eq!(now.length, Some(Duration::from_secs(222)));
    assert_eq!(now.position, Duration::from_secs(84));
    assert!(now.art.is_none(), "https art is never fetched");
    assert!(now.can_previous && now.can_next && now.can_play_pause);
    // Paused: still shown (it played last).
    player.change(|s| s.status = "Paused".into());
    let now = until(&media, "paused", |s| s.as_ref().is_some_and(|n| !n.playing)).unwrap();
    assert!(now.title == ClientText::from("Night Route"));
    // A jump.
    player
        .conn
        .emit_signal(None::<()>, PATH, PLAYER, "Seeked", &(30_000_000i64,))
        .unwrap();
    until(&media, "sought", |s| {
        s.as_ref()
            .is_some_and(|n| n.position == Duration::from_secs(30))
    });
    // The card's buttons reach the player.
    for call in [MediaCall::PlayPause, MediaCall::Next, MediaCall::Previous] {
        media.call(call);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut calls = Vec::new();
    while calls.len() < 3 {
        calls.extend(player.calls());
        assert!(Instant::now() < deadline, "the calls");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(calls, ["PlayPause", "Next", "Previous"]);
    // Gone: no card.
    drop(player);
    until(&media, "gone", Option::is_none);
}

/// The player playing wins (the latest to start); with none playing, the paused one
/// that played last; stopped players never show.
#[test]
fn the_player_playing_then_the_last_that_played() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let media = Media::serve(bus.builder());
    let a = StandIn::start(&bus, "a", Said::playing("A"));
    until(&media, "a", |s| titled(s, "A"));
    let mut paused = Said::playing("B");
    paused.status = "Paused".into();
    let b = StandIn::start(&bus, "b", paused);
    // B is paused: A still plays.
    // Nothing new, or A again.
    std::thread::sleep(PUBLISH_EVERY * 3);
    if let Some(s) = media.take() {
        assert!(titled(&s, "A"), "a still");
    }
    b.change(|s| s.status = "Playing".into());
    until(&media, "b, the latest to play", |s| titled(s, "B"));
    b.change(|s| s.status = "Stopped".into());
    until(&media, "a again", |s| titled(s, "A"));
    a.change(|s| s.status = "Paused".into());
    let now = until(&media, "a paused", |s| {
        titled(s, "A") && s.as_ref().is_some_and(|n| !n.playing)
    });
    assert!(now.is_some());
    a.change(|s| s.status = "Stopped".into());
    until(&media, "nothing", Option::is_none);
}

/// A button the player cannot do is never called; with CanControl false none is.
#[test]
fn calls_go_only_where_the_player_says_it_can() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let mut said = Said::playing("T");
    said.can = false;
    let player = StandIn::start(&bus, "t", said);
    let media = Media::serve(bus.builder());
    let now = until(&media, "t", |s| titled(s, "T")).unwrap();
    assert!(!now.can_next && !now.can_previous && !now.can_play_pause);
    media.call(MediaCall::Next);
    media.call(MediaCall::PlayPause);
    player.change(|s| {
        s.can = true;
        s.can_control = false;
    });
    let now = until(&media, "no control", |s| {
        s.as_ref().is_some_and(|n| !n.can_next)
    })
    .unwrap();
    assert!(!now.can_play_pause);
    media.call(MediaCall::Next);
    // A call that is made arrives in order after these; Refresh is no call.
    player.change(|s| s.can_control = true);
    until(&media, "control", |s| {
        s.as_ref().is_some_and(|n| n.can_next)
    });
    media.call(MediaCall::Refresh);
    media.call(MediaCall::Previous);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut calls = Vec::new();
    while calls.is_empty() {
        calls.extend(player.calls());
        assert!(Instant::now() < deadline, "the call");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(calls, ["Previous"], "only the one it could do");
}

/// Hostile metadata: huge text is cut, wrong types are ignored, a bad length shows no
/// bar, a desktop entry that is a path is dropped, an empty title is the player's name.
#[test]
fn hostile_metadata_is_cut_or_ignored() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let mut said = Said::playing("x");
    said.desktop = "../../etc/passwd".into();
    said.metadata = vec![
        ("xesam:title", Value::from("é".repeat(100_000))),
        ("xesam:artist", Value::U32(7)),
        ("mpris:length", Value::from("long".to_owned())),
        ("mpris:artUrl", Value::from("file:///dev/zero".to_owned())),
    ];
    let player = StandIn::start(&bus, "hostile", said);
    let media = Media::serve(bus.builder());
    let now = until(&media, "the player", Option::is_some).unwrap();
    assert!(now.title.was_cut(), "capped");
    assert!(now.artist.is_empty());
    assert_eq!(now.length, None, "no bar");
    assert!(now.art.is_none(), "a device is no art");
    assert_eq!(now.desktop, None, "a path is no id");
    player.change(|s| {
        s.metadata = vec![
            ("xesam:title", Value::from(String::new())),
            ("mpris:length", Value::I64(-5)),
        ];
    });
    let now = until(&media, "untitled", |s| titled(s, "Stand-in")).unwrap();
    assert_eq!(now.length, None);
}

/// A player sending thousands of changes wakes the shell at most once per
/// PUBLISH_EVERY, and the last change still arrives.
#[test]
fn a_flooding_player_never_floods_the_shell() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let player = StandIn::start(&bus, "flood", Said::playing("0"));
    let media = Media::serve(bus.builder());
    until(&media, "the player", |s| titled(s, "0"));
    let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let w = wakes.clone();
    media.set_wake(move || {
        w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    let started = Instant::now();
    for n in 1..=3000 {
        player.change(|s| s.metadata[0].1 = Value::from(n.to_string()));
    }
    // The UI takes what waits as it would (each wake, one take).
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut newest = None;
    loop {
        if let Some(s) = media.take() {
            newest = Some(s);
        }
        if newest.as_ref().is_some_and(|s| titled(s, "3000")) {
            break;
        }
        assert!(Instant::now() < deadline, "the last change");
        std::thread::sleep(Duration::from_millis(1));
    }
    let took = started.elapsed();
    let woke = wakes.load(std::sync::atomic::Ordering::Relaxed) as u128;
    let bound = took.as_millis() / PUBLISH_EVERY.as_millis() + 2;
    assert!(
        woke <= bound,
        "{woke} wakes in {took:?} (at most {bound}) for 3000 changes"
    );
}

#[test]
fn the_position_moves_only_while_playing_and_stops_at_the_end() {
    let start = Instant::now();
    let mut now = NowPlaying {
        key: 1,
        player: ClientText::default(),
        desktop: None,
        title: ClientText::default(),
        artist: ClientText::default(),
        length: Some(Duration::from_secs(10)),
        position: Duration::from_secs(4),
        read_at: start,
        rate: 2.0,
        playing: true,
        can_previous: true,
        can_next: true,
        can_play_pause: true,
        art: None,
    };
    assert_eq!(
        now.elapsed(start + Duration::from_secs(1)),
        Duration::from_secs(6)
    );
    assert_eq!(
        now.elapsed(start + Duration::from_secs(60)),
        Duration::from_secs(10)
    );
    now.playing = false;
    assert_eq!(
        now.elapsed(start + Duration::from_secs(1)),
        Duration::from_secs(4)
    );
}

#[test]
fn desktop_ids_are_ids_never_paths() {
    assert_eq!(desktop_id("firefox").as_deref(), Some("firefox"));
    assert_eq!(
        desktop_id("org.gnome.Rhythmbox3.desktop").as_deref(),
        Some("org.gnome.Rhythmbox3")
    );
    for bad in [
        "",
        "../x",
        "/usr/share/x",
        "a b",
        ".hidden",
        "a/b",
        "x\u{0}",
    ] {
        assert_eq!(desktop_id(bad), None, "{bad:?}");
    }
    assert_eq!(desktop_id(&"a".repeat(256)), None);
}

/// Art only from file:// URLs to regular files that are PNG or JPEG within the caps;
/// a FIFO never blocks; nothing else is read.
#[test]
fn art_only_from_local_regular_pictures() {
    let dir = std::env::temp_dir().join(format!("sash-media-art-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    // A PNG with no extension and a space in its name (percent-encoded in the URL).
    let png = dir.join("cover art");
    std::fs::copy(root.join("sash-ui/tests/golden/icons-contact-x1.png"), &png).unwrap();
    let url = format!("file://{}", png.display()).replace(' ', "%20");
    let art = load_art(&url).expect("a local PNG");
    assert_eq!(art.side, ART_KEPT);
    assert_eq!(art.rgba.len(), (ART_KEPT * ART_KEPT * 4) as usize);
    assert!(load_art(&format!("file://localhost{}", png.display()).replace(' ', "%20")).is_some());
    // Over the side cap (1800 x 1200).
    let big = dir.join("big.png");
    std::fs::copy(
        root.join("sash-shell/tests/golden/authentication-dark-x2.png"),
        &big,
    )
    .unwrap();
    assert!(
        load_art(&format!("file://{}", big.display())).is_none(),
        "too large"
    );
    // A FIFO: refused at once, never waited on.
    let fifo = dir.join("fifo");
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(&fifo)
        .status()
        .is_ok_and(|s| s.success());
    if made {
        let started = Instant::now();
        assert!(load_art(&format!("file://{}", fifo.display())).is_none());
        assert!(started.elapsed() < Duration::from_secs(1), "did not block");
    } else {
        eprintln!("skipped: the FIFO case (no /usr/bin/mkfifo)");
    }
    let text = dir.join("notes.txt");
    std::fs::write(&text, b"not a picture").unwrap();
    for url in [
        format!("file://{}", dir.display()),
        format!("file://{}", text.display()),
        "file:///dev/zero".to_owned(),
        "file:///dev/null".to_owned(),
        "file://other-host/x.png".to_owned(),
        "file:relative.png".to_owned(),
        format!("file://{}%00x", png.display()),
        format!("file://{}%zz", png.display()),
        "https://example.invalid/cover.png".to_owned(),
        format!("{}", png.display()),
        String::new(),
    ] {
        assert!(load_art(&url).is_none(), "refused");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Covers online (owner, 2026-12-16): an https cover is fetched only once `media.online`
/// was read "on", shown on the card, forgotten when turned off (no card art, nothing
/// kept) and fetched again when turned back on. A stand-in fetcher: never the network.
#[test]
fn online_covers_only_while_media_online_is_on() {
    let Some(bus) = PrivateBus::start() else {
        return;
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let png = std::fs::read(root.join("sash-ui/tests/golden/icons-contact-x1.png")).unwrap();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let fetch: Fetcher = {
        let asked = asked.clone();
        Arc::new(move |url: &str| {
            asked.lock().unwrap().push(url.to_owned());
            Some(png.clone())
        })
    };
    let _player = StandIn::start(&bus, "standin", Said::playing("Night Route"));
    let media = Media::serve_with_fetch(bus.builder(), Some(fetch));
    let now = until(&media, "the player", |s| titled(s, "Night Route")).unwrap();
    assert!(now.art.is_none());
    // Not read "on" yet: nothing is fetched.
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        asked.lock().unwrap().is_empty(),
        "fetched before the setting"
    );
    media.set_online(true);
    let now = until(&media, "the cover", |s| {
        s.as_ref().is_some_and(|n| n.art.is_some())
    })
    .unwrap();
    assert_eq!(now.art.unwrap().side, ART_KEPT);
    assert_eq!(*asked.lock().unwrap(), ["https://example.invalid/a.jpg"]);
    // Off: the cover goes.
    media.set_online(false);
    until(&media, "no cover", |s| {
        s.as_ref().is_some_and(|n| n.art.is_none())
    });
    // On again: nothing was kept, so it is fetched again.
    media.set_online(true);
    until(&media, "the cover again", |s| {
        s.as_ref().is_some_and(|n| n.art.is_some())
    });
    assert_eq!(asked.lock().unwrap().len(), 2);
}

/// Only https URLs, bounded, with no spaces or control characters, may be fetched.
#[test]
fn only_https_art_urls_go_online() {
    assert!(remote_url("https://i.example.com/cover.jpg"));
    for url in [
        "http://i.example.com/cover.jpg",
        "file:///home/u/cover.png",
        "https://",
        "HTTPS://i.example.com/x",
        "https://i.example.com/a b.jpg",
        "https://i.example.com/a\nb.jpg",
        "ftp://x/y",
        "",
    ] {
        assert!(!remote_url(url), "{url:?}");
    }
    let long = format!("https://x/{}", "a".repeat(5000));
    assert!(!remote_url(&long));
    // The real fetcher refuses the same URLs before any connection.
    assert!(fetch_https("http://127.0.0.1:9/x").is_none());
}
