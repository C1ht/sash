// SPDX-License-Identifier: Apache-2.0

//! The online worker against a stand-in server on 127.0.0.1 (never the real services):
//! parsing hostile answers, the cache, the caps, no redirects, and turning it off.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use super::*;

/// What the stand-in answers: status, extra headers, body, and a delay first.
#[derive(Clone)]
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    delay: Duration,
}

fn ok(body: impl Into<Vec<u8>>) -> Answer {
    Answer {
        status: 200,
        headers: Vec::new(),
        body: body.into(),
        delay: Duration::ZERO,
    }
}

/// A request the stand-in saw.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    body: Vec<u8>,
}

type Route = Arc<dyn Fn(&str) -> Answer + Send + Sync>;

struct Server {
    base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    fn start(route: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let route: Route = Arc::new(route);
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (route, log) = (route.clone(), log.clone());
                std::thread::spawn(move || serve(stream, &route, &log));
            }
        });
        Self { base, seen }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn count(&self, path: &str) -> usize {
        self.seen().iter().filter(|s| s.path == path).count()
    }
}

fn serve(stream: std::net::TcpStream, route: &Route, log: &Mutex<Vec<Seen>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (
        parts.next().unwrap_or("").to_owned(),
        parts.next().unwrap_or("").to_owned(),
    );
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = header.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    log.lock().unwrap().push(Seen {
        method,
        path: path.clone(),
        body,
    });
    let answer = route(&path);
    std::thread::sleep(answer.delay);
    let mut out = stream;
    let mut head = format!(
        "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
        answer.status,
        answer.body.len()
    );
    for (k, v) in &answer.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = out.write_all(head.as_bytes());
    let _ = out.write_all(&answer.body);
}

/// A scratch cache directory (removed first).
fn cache_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "sash-software-online-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

/// Starts a worker and waits for the replies to `requests` (one each).
fn ask(config: Config, requests: Vec<Request>) -> Vec<Reply> {
    let online = Online::start(config, || {});
    let wanted = requests.len();
    for r in requests {
        online.send(r);
    }
    let mut replies = Vec::new();
    let end = Instant::now() + Duration::from_secs(15);
    while replies.len() < wanted && Instant::now() < end {
        replies.extend(online.replies());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(replies.len(), wanted, "every request answered");
    replies
}

const RATINGS: &str = r#"{
    "org.gnome.Calculator": {"star0": 4, "star1": 90, "star2": 12, "star3": 20, "star4": 41, "star5": 113, "total": 280},
    "0ad.desktop": {"star1": 2, "star5": 17},
    "../../etc/passwd": {"star5": 9},
    "": {"star5": 9},
    "spaces in.id": {"star5": 9},
    "not.an.object": 7,
    "nobody.rated": {"star1": 0},
    "org.huge": {"star5": 99999999999999, "star1": -4}
}"#;

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&vec![200; (w * h * 4) as usize])
        .unwrap();
    drop(writer);
    out
}

#[test]
fn ratings_keep_plain_ids_and_sane_counts() {
    let ratings = parse_ratings(RATINGS.as_bytes()).expect("an object");
    let calculator = ratings["org.gnome.Calculator"];
    assert_eq!(
        calculator.counts,
        [90, 12, 20, 41, 113],
        "star0 is not a rating"
    );
    assert_eq!(calculator.total(), 276);
    let average = calculator.average().unwrap();
    assert!((average - 903.0 / 276.0).abs() < 1e-4, "{average}");
    assert_eq!(ratings["0ad.desktop"].counts, [2, 0, 0, 0, 17]);
    assert_eq!(
        ratings["org.huge"].counts,
        [0, 0, 0, 0, u32::MAX],
        "capped, negative is none"
    );
    assert_eq!(ratings["org.huge"].total(), u32::MAX, "saturates");
    for skipped in [
        "../../etc/passwd",
        "",
        "spaces in.id",
        "not.an.object",
        "nobody.rated",
    ] {
        assert!(!ratings.contains_key(skipped), "{skipped:?}");
    }
    for bad in [&b""[..], b"[]", b"null", b"{\"a\": ", b"\xff\xfe"] {
        assert!(parse_ratings(bad).is_none_or(|r| r.is_empty()));
    }
    assert!(Stars::default().average().is_none());
    let shares = calculator.shares();
    assert!((shares.iter().sum::<f32>() - 1.0).abs() < 1e-4);
}

#[test]
fn reviews_skip_reported_and_empty_ones() {
    let json = r#"[
        {"rating": 100, "summary": "Great", "description": "Works well.", "user_display": "A", "date_created": 1700000000.0, "version": "2.1"},
        {"rating": 20, "summary": "", "version": "unknown", "description": "Crashed.", "reported": 0},
        {"rating": 60, "summary": "Reported", "description": "Rude.", "reported": 3},
        {"rating": 80, "summary": "No text"},
        {"rating": 0, "description": "Zero stars is one star.", "date_created": -5},
        {"rating": 999, "description": "Capped.", "date_created": 1e300},
        {"description": "No rating."},
        {"rating": 40, "description": "5"},
        {"rating": 40, "description": "6"},
        {"rating": 40, "description": "7"}
    ]"#;
    let reviews = parse_reviews(json.as_bytes()).expect("an array");
    assert_eq!(reviews.len(), 7);
    assert!(reviews[0].version == Some(ClientText::from("2.1")) && reviews[1].version.is_none());
    let stars: Vec<u8> = reviews.iter().map(|r| r.stars).collect();
    assert_eq!(stars, [5, 1, 1, 5, 2, 2, 2]);
    assert!(reviews[0].text == ClientText::new(b"Works well."));
    assert!(reviews[0].author.is_some() && reviews[1].author.is_none());
    assert_eq!(reviews[0].date, Some(1_700_000_000));
    assert_eq!(reviews[2].date, None, "a negative date is none");
    assert_eq!(reviews[3].date, None, "an absurd date is none");
    assert!(reviews[1].summary == ClientText::new(b""));
    for bad in [&b"{}"[..], b"", b"[", b"\"x\""] {
        assert!(parse_reviews(bad).is_none());
    }
    let many = format!(
        "[{}]",
        vec![r#"{"rating": 80, "description": "x"}"#; 200].join(",")
    );
    assert_eq!(parse_reviews(many.as_bytes()).unwrap().len(), MAX_REVIEWS);
    // Long text is cut by the client text type, never kept whole.
    let long = format!(
        r#"[{{"rating": 80, "description": "{}"}}]"#,
        "x".repeat(100_000)
    );
    let r = parse_reviews(long.as_bytes()).unwrap();
    assert!(r[0].text.len() <= 1024 && r[0].text.was_cut());
}

#[test]
fn ratings_are_fetched_once_and_kept_private() {
    let server = Server::start(|path| match path {
        "/ratings" => ok(RATINGS),
        _ => Answer {
            status: 404,
            ..ok("")
        },
    });
    let cache = cache_dir("ratings");
    let config = Config::local(&server.base, Some(cache.clone()));
    let replies = ask(config.clone(), vec![Request::Ratings]);
    let Reply::Ratings(Some(r)) = &replies[0] else {
        panic!("ratings");
    };
    assert!(r.contains_key("org.gnome.Calculator"));
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&cache), 0o700);
    assert_eq!(mode(&cache.join(RATINGS_FILE)), 0o600);
    // Fresh: from the cache, no second request.
    let replies = ask(config.clone(), vec![Request::Ratings]);
    assert!(matches!(replies[0], Reply::Ratings(Some(_))));
    assert_eq!(server.count("/ratings"), 1);
    // Stale, and the service is down: the old ratings rather than none.
    let day_ago = SystemTime::now() - RATINGS_FRESH - Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(cache.join(RATINGS_FILE))
        .unwrap()
        .set_modified(day_ago)
        .unwrap();
    let down = Server::start(|_| Answer {
        status: 503,
        ..ok("")
    });
    let replies = ask(
        Config::local(&down.base, Some(cache.clone())),
        vec![Request::Ratings],
    );
    assert!(matches!(replies[0], Reply::Ratings(Some(_))));
    assert_eq!(down.count("/ratings"), 1, "it tried");
    // No cache and the service is down: none.
    let replies = ask(Config::local(&down.base, None), vec![Request::Ratings]);
    assert!(matches!(replies[0], Reply::Ratings(None)));
    fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn the_days_app_is_fetched_once_a_day() {
    let server = Server::start(|path| match path {
        "/pick/2026-12-22" => ok(r#"{"app_id": "org.example.App", "day": "2026-12-22"}"#),
        "/pick/2026-12-23" => ok(r#"{"app_id": "../../etc", "day": "2026-12-23"}"#),
        _ => ok(r#"{"app_id": "org.example.App", "day": "1999-01-01"}"#),
    });
    let cache = cache_dir("pick");
    let config = Config::local(&server.base, Some(cache.clone()));
    let pick = |day: &str| match ask(config.clone(), vec![Request::Pick(day.into())]).remove(0) {
        Reply::Pick(id) => id,
        _ => panic!("the day's app"),
    };
    assert_eq!(pick("2026-12-22").as_deref(), Some("org.example.App"));
    assert_eq!(pick("2026-12-22").as_deref(), Some("org.example.App"));
    assert_eq!(server.count("/pick/2026-12-22"), 1, "kept for the day");
    assert_eq!(pick("2026-12-23"), None, "not an app's id");
    assert_eq!(pick("2026-12-24"), None, "another day's");
    assert_eq!(pick("../fetch"), None, "not a day");
    fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn reviews_carry_a_new_random_id_and_are_never_kept() {
    let server = Server::start(|_| ok(r#"[{"rating": 80, "description": "Nice."}]"#));
    let cache = cache_dir("reviews");
    let replies = ask(
        Config::local(&server.base, Some(cache.clone())),
        vec![
            Request::Reviews {
                key: "a".into(),
                app_id: "org.example.App".into(),
            },
            Request::Reviews {
                key: "b".into(),
                app_id: "org.example.App".into(),
            },
            Request::Reviews {
                key: "c".into(),
                app_id: "../not an id".into(),
            },
        ],
    );
    let keys: Vec<(String, bool)> = replies
        .iter()
        .map(|r| match r {
            Reply::Reviews { key, reviews } => (key.clone(), reviews.is_some()),
            _ => panic!("reviews"),
        })
        .collect();
    assert_eq!(
        keys,
        [("a".into(), true), ("b".into(), true), ("c".into(), false)]
    );
    let seen = server.seen();
    assert_eq!(seen.len(), 2, "the bad id is never sent");
    let hashes: Vec<String> = seen
        .iter()
        .map(|s| {
            assert_eq!((s.method.as_str(), s.path.as_str()), ("POST", "/fetch"));
            let body: serde_json::Value = serde_json::from_slice(&s.body).unwrap();
            assert_eq!(body["app_id"], "org.example.App");
            body["user_hash"].as_str().unwrap().to_owned()
        })
        .collect();
    assert!(
        hashes
            .iter()
            .all(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    );
    assert_ne!(hashes[0], hashes[1], "a new id each time");
    assert!(!cache.exists(), "reviews are never written to disk");
}

#[test]
fn screenshots_only_from_their_server_capped_and_cached() {
    let picture = png(64, 40);
    let big = vec![0x89; SHOT_BYTES as usize + 10];
    let server = Server::start(move |path| match path {
        "/media/a.png" => ok(picture.clone()),
        "/media/big.png" => ok(big.clone()),
        "/media/text.png" => ok("<html>not a picture</html>"),
        "/media/moved.png" => Answer {
            status: 302,
            headers: vec![("Location".into(), "/media/a.png".into())],
            ..ok("")
        },
        _ => Answer {
            status: 404,
            ..ok("")
        },
    });
    let cache = cache_dir("shots");
    let config = Config::local(&server.base, Some(cache.clone()));
    let url = |p: &str| format!("{}{p}", server.base);
    let asked = [
        "/media/a.png",
        "/media/big.png",
        "/media/text.png",
        "/media/moved.png",
        "/elsewhere/a.png",
        "/media/../ratings",
    ];
    let replies = ask(
        config.clone(),
        asked.iter().map(|p| Request::Shot(url(p))).collect(),
    );
    let got: Vec<Option<(u32, u32)>> = replies
        .iter()
        .map(|r| match r {
            Reply::Shot { shot, .. } => shot.as_ref().map(|s| s.size),
            _ => panic!("a shot"),
        })
        .collect();
    assert_eq!(got, [Some((64, 40)), None, None, None, None, None]);
    // Never asked: another path on the host, a climb out, or a redirect's target.
    let paths: Vec<String> = server.seen().into_iter().map(|s| s.path).collect();
    assert!(
        !paths
            .iter()
            .any(|p| p.starts_with("/elsewhere") || p.contains(".."))
    );
    assert_eq!(
        server.count("/media/a.png"),
        1,
        "the redirect was not followed"
    );
    // Kept under a hashed name, 0600; asked again, from the disk.
    let names: Vec<String> = fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, [shot_name(&url("/media/a.png"))]);
    assert!(names[0].starts_with(SHOT_FILE) && names[0].len() == SHOT_FILE.len() + 16);
    let replies = ask(config, vec![Request::Shot(url("/media/a.png"))]);
    assert!(matches!(&replies[0], Reply::Shot { shot: Some(_), .. }));
    assert_eq!(server.count("/media/a.png"), 1);
    // The real configuration takes only dl.flathub.org over HTTPS.
    let real = Config::real(None);
    assert!(real.shot_allowed("https://dl.flathub.org/media/x/y.png"));
    for bad in [
        "http://dl.flathub.org/media/x.png",
        "https://dl.flathub.org.evil.example/x.png",
        "https://dl.flathub.org@evil.example/x.png",
        "https://evil.example/https://dl.flathub.org/x.png",
        "https://dl.flathub.org/media/../../x.png",
        "https://dl.flathub.org/media/a b.png",
    ] {
        assert!(!real.shot_allowed(bad), "{bad}");
    }
    fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn the_oldest_screenshots_go_first() {
    let picture = png(8, 8);
    let server = Server::start(move |_| ok(picture.clone()));
    let cache = cache_dir("trim");
    fs::create_dir_all(&cache).unwrap();
    // Sparse files: their length counts, they take no disk.
    let now = SystemTime::now();
    for (i, minutes) in [(0, 30), (1, 20), (2, 10)] {
        let f = fs::File::create(cache.join(format!("{SHOT_FILE}old{i}"))).unwrap();
        f.set_len(CACHE_BYTES / 3 + 1).unwrap();
        f.set_modified(now - Duration::from_secs(60 * minutes))
            .unwrap();
    }
    fs::write(cache.join(RATINGS_FILE), "{}").unwrap();
    ask(
        Config::local(&server.base, Some(cache.clone())),
        vec![Request::Shot(format!("{}/media/new.png", server.base))],
    );
    let mut names: Vec<String> = fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let new = shot_name(&format!("{}/media/new.png", server.base));
    let mut want = vec![
        RATINGS_FILE.to_owned(),
        format!("{SHOT_FILE}old1"),
        format!("{SHOT_FILE}old2"),
        new,
    ];
    want.sort();
    assert_eq!(names, want, "only the oldest went; the ratings stay");
    fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn turning_it_off_deletes_the_cache_even_mid_request() {
    let server = Server::start(|_| Answer {
        delay: Duration::from_millis(400),
        ..ok(RATINGS)
    });
    let cache = cache_dir("forget");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join(format!("{SHOT_FILE}x")), "kept before").unwrap();
    let online = Online::start(Config::local(&server.base, Some(cache.clone())), || {});
    online.send(Request::Ratings);
    let end = Instant::now() + Duration::from_secs(5);
    while server.count("/ratings") == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    // Off while the answer is on its way (the window deletes the cache at once too).
    forget_cache(&cache);
    online.forget();
    let end = Instant::now() + Duration::from_secs(5);
    std::thread::sleep(Duration::from_millis(600));
    while cache.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !cache.exists(),
        "nothing was written after it was turned off"
    );
}

/// The order the runtime uses: the settings say on before the window starts (no way to
/// wake it yet), then it starts. The worker must start then, and the ratings arrive.
/// (Found on the owner's machine: the worker never started.)
#[test]
fn settings_before_the_window_still_start_the_worker() {
    let server = Server::start(|path| match path {
        "/ratings" => ok(RATINGS),
        _ => Answer {
            status: 404,
            ..ok("")
        },
    });
    let mut app = crate::app::SoftwareApp::new(None).with_online(Config::local(&server.base, None));
    app.set_value_for_tests("software.online", "on");
    assert!(
        app.online_shown() && !app.online_running(),
        "nothing to wake yet"
    );
    let woken = Arc::new(Mutex::new(0));
    let count = woken.clone();
    app.connect_online(Arc::new(move |_| *count.lock().unwrap() += 1));
    assert!(app.online_running(), "started with the window");
    let end = Instant::now() + Duration::from_secs(10);
    while !app.ratings_arrived() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
        app.drain_online();
    }
    assert!(app.ratings_arrived());
    assert!(*woken.lock().unwrap() >= 1, "the window was woken");
    // Off, then on again: a new worker, the ratings asked afresh.
    app.set_value_for_tests("software.online", "off");
    assert!(!app.online_running());
    app.set_value_for_tests("software.online", "on");
    assert!(app.online_running());
    let end = Instant::now() + Duration::from_secs(10);
    while !app.ratings_arrived() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
        app.drain_online();
    }
    assert!(app.ratings_arrived());
    assert_eq!(server.count("/ratings"), 2);
}
