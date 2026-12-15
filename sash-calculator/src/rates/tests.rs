// SPDX-License-Identifier: Apache-2.0

use std::{
    cell::Cell,
    os::unix::fs::{MetadataExt, PermissionsExt},
    time::{Duration, SystemTime},
};

use super::*;

/// The shape of the bank's file (made-up rates).
pub const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gesmes:Envelope xmlns:gesmes="http://www.gesmes.org/xml/2002-08-01" xmlns="http://www.ecb.int/vocabulary/2002-08-01/eurofxref">
	<gesmes:subject>Reference rates</gesmes:subject>
	<gesmes:Sender>
		<gesmes:name>European Central Bank</gesmes:name>
	</gesmes:Sender>
	<Cube>
		<Cube time='2026-11-06'>
			<Cube currency='USD' rate='1.0812'/>
			<Cube currency='JPY' rate='163.42'/>
			<Cube currency='DKK' rate='7.4604'/>
			<Cube currency='GBP' rate='0.8391'/>
		</Cube>
	</Cube>
</gesmes:Envelope>"#;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "sash-calculator-rates-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn the_banks_file_parses() {
    let r = parse(SAMPLE.as_bytes()).expect("parses");
    assert_eq!(
        r.day,
        Day {
            year: 2026,
            month: 11,
            day: 6
        }
    );
    assert_eq!(r.day.short(), "Fri 6 Nov", "the mockup's date");
    assert_eq!(per_euro(&r, "DKK"), Some(7.4604));
    assert_eq!(per_euro(&r, "EUR"), Some(1.0));
    assert_eq!(per_euro(&r, "XXX"), None);
    assert_eq!(r.codes(), vec!["EUR", "DKK", "GBP", "JPY", "USD"]);
    assert_eq!(name("DKK"), "Danish krone");
    assert_eq!(name("ZZZ"), "ZZZ");
    let v = crate::units::convert(crate::units::Kind::Currency, "EUR", "DKK", 100.0, Some(&r));
    assert_eq!(
        crate::number::show(v.unwrap()),
        "746.04",
        "the mockup's 100 EUR"
    );
}

#[test]
fn hostile_files_are_refused() {
    // Not XML, empty, too large, too many nodes, a DTD, no date, a bad date, two dates.
    assert!(parse(b"").is_none());
    assert!(parse(b"\xff\xfe garbage").is_none());
    assert!(parse(b"<a><b></a>").is_none());
    let huge = format!(
        "<Cube time='2026-11-06'>{}</Cube>",
        "<Cube currency='USD' rate='1'/>".repeat(4000)
    );
    assert!(huge.len() as u64 > MAX_BYTES);
    assert!(parse(huge.as_bytes()).is_none());
    let many = format!(
        "<Cube time='2026-11-06'>{}</Cube>",
        "<x/>".repeat(MAX_NODES as usize + 10)
    );
    assert!((many.len() as u64) < MAX_BYTES);
    assert!(parse(many.as_bytes()).is_none(), "the node cap");
    let deep = format!(
        "<Cube time='2026-11-06'>{}<Cube currency='USD' rate='1'/>{}</Cube>",
        "<d>".repeat(2000),
        "</d>".repeat(2000)
    );
    assert!(
        parse(deep.as_bytes()).is_none(),
        "deep nesting stops at the node cap"
    );
    let dtd = "<!DOCTYPE x [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;&a;\">]>\
               <Cube time='2026-11-06'><Cube currency='USD' rate='1'/></Cube>";
    assert!(parse(dtd.as_bytes()).is_none(), "no DTD");
    assert!(parse(b"<Cube><Cube currency='USD' rate='1'/></Cube>").is_none());
    for bad in ["2026-13-01", "2026-02-30", "26-11-06", "2026-11-06-1", "x"] {
        let t = format!("<Cube time='{bad}'><Cube currency='USD' rate='1'/></Cube>");
        assert!(parse(t.as_bytes()).is_none(), "{bad}");
    }
    let two = "<Cube><Cube time='2026-11-06'><Cube currency='USD' rate='1'/></Cube>\
               <Cube time='2026-11-05'><Cube currency='USD' rate='2'/></Cube></Cube>";
    assert!(parse(two.as_bytes()).is_none());
    // Rates that are not rates are dropped; nothing left, no rates.
    let odd = "<Cube time='2026-11-06'>\
        <Cube currency='usd' rate='1'/><Cube currency='US' rate='1'/>\
        <Cube currency='ABCD' rate='1'/><Cube currency='EUR' rate='2'/>\
        <Cube currency='NAN' rate='NaN'/><Cube currency='INF' rate='inf'/>\
        <Cube currency='NEG' rate='-1'/><Cube currency='ZER' rate='0'/>\
        <Cube currency='BIG' rate='1e300'/><Cube currency='TXT' rate='one'/>\
        <Cube currency='../' rate='1'/></Cube>";
    assert!(parse(odd.as_bytes()).is_none());
    // At most MAX_RATES, and a code once.
    let mut many = String::from("<Cube time='2026-11-06'>");
    for a in b'A'..=b'Z' {
        for b in b'A'..=b'C' {
            many.push_str(&format!(
                "<Cube currency='{}{}X' rate='2'/>",
                a as char, b as char
            ));
        }
    }
    many.push_str("<Cube currency='AAX' rate='9'/></Cube>");
    let r = parse(many.as_bytes()).expect("parses");
    assert_eq!(r.rates.len(), MAX_RATES);
    assert_eq!(per_euro(&r, "AAX"), Some(2.0));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig { cases: 1024, ..Default::default() })]
    /// Any bytes never panic.
    #[test]
    fn any_bytes(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048)) {
        let _ = parse(&bytes);
    }
}

#[test]
fn at_most_once_a_day_and_offline_uses_the_cache() {
    let dir = temp_dir("refresh");
    let calls = Cell::new(0);
    let online = || {
        calls.set(calls.get() + 1);
        Some(SAMPLE.as_bytes().to_vec())
    };
    let offline = || {
        calls.set(calls.get() + 1);
        None
    };
    let go = || false;
    let now = SystemTime::now();
    // No cache, offline: nothing.
    assert_eq!(refresh(Some(&dir), now, &offline, &go), Outcome::Offline);
    assert!(!dir.join(FILE).exists());
    // Fetched and kept (0700 folder, 0600 file).
    assert!(matches!(
        refresh(Some(&dir), now, &online, &go),
        Outcome::Rates(_)
    ));
    assert_eq!(calls.get(), 2);
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join(FILE)), 0o600);
    assert_eq!(
        fs::metadata(dir.join(FILE)).unwrap().uid(),
        fs::metadata(&dir).unwrap().uid()
    );
    // Fresh: not fetched again.
    assert!(matches!(
        refresh(Some(&dir), now, &online, &go),
        Outcome::Rates(_)
    ));
    assert_eq!(calls.get(), 2, "once a day");
    // A day later: fetched again; offline, the old file.
    let later = now + Duration::from_secs(25 * 3600);
    assert!(matches!(
        refresh(Some(&dir), later, &offline, &go),
        Outcome::Rates(_)
    ));
    assert_eq!(calls.get(), 3);
    // A file that does not parse is not kept.
    let junk = || Some(b"<html>captive portal</html>".to_vec());
    assert!(matches!(
        refresh(Some(&dir), later, &junk, &go),
        Outcome::Rates(_)
    ));
    assert!(parse(&fs::read(dir.join(FILE)).unwrap()).is_some());
    // Stopped: nothing written.
    forget_cache(&dir);
    let stop = || true;
    assert!(matches!(
        refresh(Some(&dir), now, &online, &stop),
        Outcome::Rates(_)
    ));
    assert!(!dir.exists(), "nothing written once stopped");
    forget_cache(&dir);
}

#[test]
fn the_worker_answers_once_and_forgets() {
    let dir = temp_dir("worker");
    let (tx, rx) = mpsc::channel();
    let fetch: Fetcher = Arc::new(|| Some(SAMPLE.as_bytes().to_vec()));
    let w = Worker::start(Some(dir.clone()), fetch, move || {
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(10)).expect("woken");
    let replies = w.replies();
    assert!(matches!(replies.as_slice(), [Outcome::Rates(_)]));
    assert!(dir.join(FILE).exists());
    w.forget();
    forget_cache(&dir);
    assert!(!dir.exists());
}
