// SPDX-License-Identifier: Apache-2.0

//! Fetching from a stand-in server on this machine (127.0.0.1, made-up answers); no
//! test asks anything else.

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::Mutex,
};

use super::*;

const CALENDAR: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Rowing club\r\n\
    X-SASH-LINK:https://elsewhere.example/other.ics\r\nX-SASH-COLOR:amber\r\n\
    BEGIN:VEVENT\r\nUID:a@example.org\r\nDTSTART;VALUE=DATE:20261107\r\nSUMMARY:Regatta\r\n\
    END:VEVENT\r\nBEGIN:VTODO\r\nUID:b@example.org\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";

fn ok(more: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n{more}\r\n{body}",
        body.len()
    )
}

fn status(line: &str, more: &str) -> String {
    format!("HTTP/1.1 {line}\r\nContent-Length: 0\r\nConnection: close\r\n{more}\r\n")
}

struct Server {
    base: String,
    /// The heads of what was asked, in small letters.
    asked: Arc<Mutex<Vec<String>>>,
}

/// Answers each request by `answer` (path, its place among all); a slow body is the
/// answer's own business.
fn serve(answer: impl Fn(&str, usize, &mut TcpStream) + Send + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let heads = asked.clone();
    std::thread::spawn(move || {
        for (n, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { continue };
            let (mut head, mut byte) = (Vec::new(), [0u8]);
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
            heads.lock().unwrap().push(head.to_lowercase());
            answer(&path, n, &mut stream);
        }
    });
    Server { base, asked }
}

/// The same answers by path.
fn paths(answers: Vec<(&'static str, String)>) -> Server {
    serve(move |path, _, out| {
        let answer = answers.iter().find(|(p, _)| *p == path);
        let answer = answer.map_or_else(|| status("404 Not Found", ""), |(_, a)| a.clone());
        let _ = out.write_all(answer.as_bytes());
    })
}

fn ask_with(base: &str, address: &str, marks: Marks, limit: Duration) -> Result<Answer, Trouble> {
    let config = Config::local(base, limit);
    let request = Request {
        id: "one".into(),
        address: address.into(),
        marks,
    };
    fetch(&new_agent(&config), &config, &request)
}

fn ask(server: &Server, path: &str) -> Result<Answer, Trouble> {
    let address = format!("{}{path}", server.base);
    ask_with(
        &server.base,
        &address,
        Marks::default(),
        Duration::from_secs(10),
    )
}

fn why(answer: Result<Answer, Trouble>) -> Option<Trouble> {
    answer.err()
}

#[test]
fn addresses_typed() {
    let good = |t: &str, a: &str| assert!(address(t).ok().as_deref() == Some(a));
    good(
        "  https://example.org/a.ics?key=1 ",
        "https://example.org/a.ics?key=1",
    );
    good("webcal://example.org/a.ics", "https://example.org/a.ics");
    good("WebCal://example.org/a.ics", "https://example.org/a.ics");
    good("webcals://example.org/a.ics", "https://example.org/a.ics");
    for (typed, bad) in [
        ("", BadAddress::Empty),
        ("   ", BadAddress::Empty),
        ("http://example.org/a.ics", BadAddress::NotSecure),
        ("HTTP://example.org/a.ics", BadAddress::NotSecure),
        ("example.org/a.ics", BadAddress::Not),
        ("file:///etc/passwd", BadAddress::Not),
        ("https://", BadAddress::Not),
        ("https:///a.ics", BadAddress::Not),
        ("https://example.org/a b.ics", BadAddress::Not),
        ("https://example.org/a\r\nX: y", BadAddress::Not),
        ("https://eksæmpel.example/a", BadAddress::Not),
        ("å", BadAddress::Not),
    ] {
        assert_eq!(address(typed).err(), Some(bad));
    }
    let long = format!("https://example.org/{}", "a".repeat(MAX_ADDRESS));
    assert_eq!(address(&long).err(), Some(BadAddress::Not));
    assert!(host("https://me:secret@example.org:8443/a") == "example.org");
}

#[test]
fn where_redirects_lead() {
    let from = "https://example.org/a/b.ics?key=1";
    for (to, leads) in [
        ("https://other.example/x", "https://other.example/x"),
        ("webcal://other.example/x", "https://other.example/x"),
        ("http://other.example/x", "http://other.example/x"),
        ("//other.example/x", "https://other.example/x"),
        ("/c.ics", "https://example.org/c.ics"),
        ("c.ics?k=http://x", "https://example.org/a/c.ics?k=http://x"),
        ("?k=2", "https://example.org/a/b.ics?k=2"),
        ("/c.ics#part", "https://example.org/c.ics"),
        ("file:///etc/passwd", "file:///etc/passwd"),
    ] {
        assert_eq!(resolve(from, to).as_deref(), Some(leads));
    }
    assert_eq!(
        resolve("https://example.org", "c").as_deref(),
        Some("https://example.org/c")
    );
    assert_eq!(resolve(from, ""), None);
    let real = Config::real();
    assert!(real.allows("https://example.org/"));
    for bad in [
        "http://example.org/",
        "http://127.0.0.1/",
        "file:///etc/passwd",
        "",
    ] {
        assert!(!real.allows(bad));
    }
}

#[test]
fn a_calendar_is_fetched_and_only_its_parts_taken() {
    let marks = "ETag: \"v1\"\r\nLast-Modified: Sat, 07 Nov 2026 10:00:00 GMT\r\n\
                 Set-Cookie: id=1\r\n";
    let s = paths(vec![("/a.ics?key=abc", ok(marks, CALENDAR))]);
    let Ok(Answer::New { parts, name, marks }) = ask(&s, "/a.ics?key=abc") else {
        panic!("a calendar");
    };
    assert!(name == "Rowing club");
    assert_eq!(parts.len(), 1, "no VTODO");
    assert!(parts[0].text("SUMMARY") == "Regatta");
    assert!(marks.etag.as_deref() == Some("\"v1\""));
    // Asked again with the marks: nothing is sent.
    let t = serve(|_, _, out| {
        let _ = out.write_all(status("304 Not Modified", "").as_bytes());
    });
    let again = ask_with(
        &t.base,
        &format!("{}/a.ics", t.base),
        marks,
        Duration::from_secs(10),
    );
    assert!(matches!(again, Ok(Answer::Same)));
    let head = t.asked.lock().unwrap()[0].clone();
    assert!(head.contains("if-none-match: \"v1\""));
    assert!(head.contains("if-modified-since: sat, 07 nov 2026 10:00:00 gmt"));
    assert!(head.contains("user-agent: sash-calendar\r\n"));
    assert!(!head.contains("cookie"));
}

#[test]
fn redirects_are_followed_three_times_and_never_without_https() {
    let to = |l: &str| status("302 Found", &format!("Location: {l}\r\n"));
    let s = paths(vec![
        ("/three", to("/two")),
        ("/two", to("one?x=1")),
        ("/one?x=1", to("/a.ics")),
        ("/a.ics", ok("", CALENDAR)),
        ("/four", to("/three")),
        ("/round", to("/round")),
        ("/nowhere", status("302 Found", "")),
        // Any other plain address stands for http here: this server is the exception.
        ("/plain", to("http://127.0.0.2:9/a.ics")),
        ("/file", to("file:///etc/passwd")),
    ]);
    assert!(matches!(ask(&s, "/three"), Ok(Answer::New { .. })));
    assert_eq!(why(ask(&s, "/four")), Some(Trouble::Server));
    assert_eq!(why(ask(&s, "/round")), Some(Trouble::Server));
    assert_eq!(why(ask(&s, "/nowhere")), Some(Trouble::Server));
    assert_eq!(why(ask(&s, "/plain")), Some(Trouble::NotSecure));
    assert_eq!(why(ask(&s, "/file")), Some(Trouble::NotSecure));
}

/// As the app is set up, a plain address is not even connected to.
#[test]
fn the_real_config_asks_nothing_over_http() {
    let s = paths(vec![("/a.ics", ok("", CALENDAR))]);
    let config = Config::real();
    let agent = new_agent(&config);
    let address = format!("{}/a.ics", s.base);
    let request = Request {
        id: "one".into(),
        address: address.clone(),
        marks: Marks::default(),
    };
    assert_eq!(
        why(fetch(&agent, &config, &request)),
        Some(Trouble::NotSecure)
    );
    // And ureq itself refuses it.
    assert!(matches!(
        agent.get(&address).call(),
        Err(ureq::Error::RequireHttpsOnly(_))
    ));
    assert!(s.asked.lock().unwrap().is_empty());
}

#[test]
fn damaged_large_slow_and_missing_answers() {
    let cut = &CALENDAR[..CALENDAR.len() - 20];
    let short = format!("HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n{CALENDAR}");
    let s = paths(vec![
        ("/html", ok("", "<!DOCTYPE html><title>Sign in</title>")),
        ("/empty", ok("", "")),
        ("/cut", ok("", cut)),
        ("/short", short),
        ("/said", {
            let n = MAX_BYTES + 1;
            format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n")
                + &" ".repeat(n)
        }),
        ("/gone", status("410 Gone", "")),
        ("/refused", status("403 Forbidden", "")),
        ("/broken", status("503 Service Unavailable", "")),
        ("/odd", "what is this".into()),
    ]);
    for (path, trouble) in [
        ("/html", Trouble::NotCalendar),
        ("/empty", Trouble::NotCalendar),
        ("/cut", Trouble::NotCalendar),
        ("/short", Trouble::Offline),
        ("/said", Trouble::TooLarge),
        ("/gone", Trouble::Gone),
        ("/refused", Trouble::Gone),
        ("/missing", Trouble::Gone),
        ("/broken", Trouble::Server),
        ("/odd", Trouble::Offline),
    ] {
        assert_eq!(why(ask(&s, path)), Some(trouble), "{path}");
    }
    // One that never says how much it sends, and one byte at a time.
    let endless = serve(|path, _, out| {
        let _ = out.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
        let slow = path == "/slow";
        let piece = vec![b' '; if slow { 1 } else { 1 << 16 }];
        while out.write_all(&piece).is_ok() {
            if slow {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    });
    assert_eq!(why(ask(&endless, "/fast")), Some(Trouble::TooLarge));
    let began = Instant::now();
    let slow = ask_with(
        &endless.base,
        &format!("{}/slow", endless.base),
        Marks::default(),
        Duration::from_millis(400),
    );
    assert_eq!(why(slow), Some(Trouble::Offline));
    assert!(began.elapsed() < Duration::from_secs(5));
    // Nobody there.
    let free = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let base = format!("http://{free}");
    let none = ask_with(
        &base,
        &format!("{base}/a"),
        Marks::default(),
        Duration::from_secs(5),
    );
    assert_eq!(why(none), Some(Trouble::Offline));
}

/// The thread answers in order, wakes the window each time, and goes on after an idle
/// moment.
#[test]
fn the_thread_answers_and_wakes() {
    let s = paths(vec![("/a.ics", ok("", CALENDAR))]);
    let (woke, wakes) = mpsc::channel();
    let config = Config::local(&s.base, Duration::from_secs(10));
    let f = Fetcher::start(config, move || {
        let _ = woke.send(());
    });
    let request = |id: &str, path: &str| Request {
        id: id.into(),
        address: format!("{}{path}", s.base),
        marks: Marks::default(),
    };
    for round in 0..2 {
        assert!(f.send(request("one", "/a.ics")));
        assert!(f.send(request("two", "/missing")));
        for _ in 0..2 {
            wakes.recv_timeout(Duration::from_secs(20)).expect("a wake");
        }
        let replies = f.replies();
        assert_eq!(replies.len(), 2, "round {round}");
        assert!(replies[0].id == "one" && matches!(replies[0].answer, Answer::New { .. }));
        assert!(matches!(replies[1].answer, Answer::Failed(Trouble::Gone)));
    }
}

/// Repeats that would keep the window busy at every look are refused; a full calendar
/// of ordinary ones is not.
#[test]
fn repeats_that_never_end_the_work_are_refused() {
    let calendar = |n: usize, line: &str| {
        let events: String = (0..n)
            .map(|i| format!("BEGIN:VEVENT\nUID:{i}\n{line}\nEND:VEVENT\n"))
            .collect();
        read(
            format!("BEGIN:VCALENDAR\n{events}END:VCALENDAR\n").as_bytes(),
            Marks::default(),
        )
    };
    let old = "DTSTART:19000101T080000Z\nRRULE:FREQ=DAILY;COUNT=4000000000";
    let never = "DTSTART:19000101T080000Z\nRRULE:FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30;COUNT=1";
    let long = "DTSTART;VALUE=DATE:19000101\nDTEND;VALUE=DATE:25000101\nRRULE:FREQ=DAILY";
    let endless = "DTSTART:19000101T080000Z\nDURATION:P9999999D\nRRULE:FREQ=DAILY";
    for line in [old, never, long, endless] {
        assert_eq!(why(calendar(1000, line)), Some(Trouble::TooLarge), "{line}");
    }
    let lessons = "DTSTART:20260901T080000Z\nDTEND:20260901T090000Z\n\
                   RRULE:FREQ=WEEKLY;BYDAY=TU,TH;COUNT=80";
    let trips = "DTSTART;VALUE=DATE:20200701\nDTEND;VALUE=DATE:20200722\nRRULE:FREQ=YEARLY";
    assert!(calendar(5000, lessons).is_ok());
    assert!(calendar(1000, trips).is_ok());
    assert!(calendar(40_000, "DTSTART:20200701T080000Z").is_ok());
}
