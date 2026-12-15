// SPDX-License-Identifier: Apache-2.0

//! Currency rates (owner, 2026-12-15; docs/plan.md "Calculator"): the European Central
//! Bank's daily euro reference rates, eurofxref-daily.xml. Fetched only while
//! `calculator.online` is on; off, nothing is fetched or shown and the cache is
//! deleted.
//!
//! At most once a day, on a thread of its own: the cached file younger than a day is
//! used as it is; older, the file is fetched again; offline, the old file is used; no
//! file and offline, there are no rates (the window says so). HTTPS through ureq and
//! rustls exactly as Software (the ring provider, the system's certificates, no
//! redirects, a time limit, a size cap, a generic user agent); only the one address is
//! ever asked.
//!
//! The answer is untrusted: parsed by roxmltree with no DTD and a node cap; only
//! codes of three capital letters with finite, positive rates are kept, at most
//! MAX_RATES; the date must be a real date. Only a file that parsed is kept.
//!
//! The cache, `$XDG_CACHE_HOME/sash/calculator` (mode 0700; the file 0600, written
//! through a temporary file and a rename): `rates.xml`, as the bank sent it.

use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime},
};

/// The one address (owner, 2026-12-15).
pub const RATES_URL: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
/// The answer is never read past this (the file is about 1.6 KB).
pub const MAX_BYTES: u64 = 64 << 10;
/// roxmltree's node cap for the answer.
pub const MAX_NODES: u32 = 1024;
/// At most this many currencies are kept (the bank lists about 30).
pub const MAX_RATES: usize = 64;
/// The file is fetched again when it is older than this.
pub const FRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// A request ends within this.
pub const TIMEOUT: Duration = Duration::from_secs(20);
const USER_AGENT: &str = "sash-calculator";
pub const FILE: &str = "rates.xml";

/// A day (month 1 to 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Day {
    /// "Fri 6 Nov" (the mockup's "Rates from Fri 6 Nov").
    pub fn short(self) -> String {
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let weekday = sash_ui::clock::weekday(self.year, self.month - 1, self.day);
        format!(
            "{} {} {}",
            DAYS[weekday as usize % 7],
            self.day,
            MONTHS[(self.month - 1) as usize % 12]
        )
    }

    fn parse(text: &str) -> Option<Day> {
        let mut parts = text.split('-');
        let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() || y.len() != 4 || m.len() != 2 || d.len() != 2 {
            return None;
        }
        let year: i32 = y.parse().ok()?;
        let month: u32 = m.parse().ok()?;
        let day: u32 = d.parse().ok()?;
        if !(1..=12).contains(&month)
            || day == 0
            || day > sash_ui::clock::days_in_month(year, month - 1)
        {
            return None;
        }
        Some(Day { year, month, day })
    }
}

/// The rates of one day: units of each currency a euro buys.
#[derive(Clone, Debug, PartialEq)]
pub struct Rates {
    pub day: Day,
    /// The bank's order; the euro is not listed (it is 1).
    pub rates: Vec<(String, f64)>,
}

impl Rates {
    /// Every currency, the euro first, then by code.
    pub fn codes(&self) -> Vec<&str> {
        let mut codes: Vec<&str> = self.rates.iter().map(|(c, _)| c.as_str()).collect();
        codes.sort_unstable();
        codes.insert(0, "EUR");
        codes
    }
}

/// How many of `code` a euro buys.
pub fn per_euro(rates: &Rates, code: &str) -> Option<f64> {
    if code == "EUR" {
        return Some(1.0);
    }
    rates.rates.iter().find(|(c, _)| c == code).map(|(_, r)| *r)
}

/// The currency's name (the bank sends only codes; PROPOSAL names in English); an
/// unknown code is its own name.
pub fn name(code: &str) -> &str {
    match code {
        "EUR" => "Euro",
        "USD" => "US dollar",
        "JPY" => "Japanese yen",
        "BGN" => "Bulgarian lev",
        "CZK" => "Czech koruna",
        "DKK" => "Danish krone",
        "GBP" => "Pound sterling",
        "HUF" => "Hungarian forint",
        "PLN" => "Polish zloty",
        "RON" => "Romanian leu",
        "SEK" => "Swedish krona",
        "CHF" => "Swiss franc",
        "ISK" => "Icelandic krona",
        "NOK" => "Norwegian krone",
        "TRY" => "Turkish lira",
        "AUD" => "Australian dollar",
        "BRL" => "Brazilian real",
        "CAD" => "Canadian dollar",
        "CNY" => "Chinese yuan",
        "HKD" => "Hong Kong dollar",
        "IDR" => "Indonesian rupiah",
        "ILS" => "Israeli shekel",
        "INR" => "Indian rupee",
        "KRW" => "South Korean won",
        "MXN" => "Mexican peso",
        "MYR" => "Malaysian ringgit",
        "NZD" => "New Zealand dollar",
        "PHP" => "Philippine peso",
        "SGD" => "Singapore dollar",
        "THB" => "Thai baht",
        "ZAR" => "South African rand",
        other => other,
    }
}

/// Parses the bank's file. None for anything that is not a day's rates.
pub fn parse(bytes: &[u8]) -> Option<Rates> {
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, options).ok()?;
    let mut day = None;
    let mut rates: Vec<(String, f64)> = Vec::new();
    for node in doc.descendants().filter(|n| n.tag_name().name() == "Cube") {
        if let Some(time) = node.attribute("time") {
            // One day only: a second date is not this file.
            let d = Day::parse(time)?;
            if day.is_some_and(|x| x != d) {
                return None;
            }
            day = Some(d);
        }
        let (Some(code), Some(rate)) = (node.attribute("currency"), node.attribute("rate")) else {
            continue;
        };
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) || code == "EUR" {
            continue;
        }
        let Ok(rate) = rate.trim().parse::<f64>() else {
            continue;
        };
        if !rate.is_finite() || rate <= 0.0 || rate > 1e9 {
            continue;
        }
        if rates.iter().any(|(c, _)| c == code) || rates.len() >= MAX_RATES {
            continue;
        }
        rates.push((code.to_owned(), rate));
    }
    let day = day?;
    (!rates.is_empty()).then_some(Rates { day, rates })
}

/// Where the cache is, from the environment.
pub fn session_cache() -> Option<PathBuf> {
    sash_ui::desktop::session_calculator_cache()
}

/// Deletes the cache (`calculator.online` is off).
pub fn forget_cache(cache: &Path) {
    let _ = fs::remove_dir_all(cache);
}

/// A regular file's bytes, if it is at most `cap`.
fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > cap {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(cap).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn age(path: &Path, now: SystemTime) -> Option<Duration> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    // A file from the future (a clock that moved back) is fresh for at most a day.
    Some(match now.duration_since(modified) {
        Ok(d) => d,
        Err(e) if e.duration() < FRESH => Duration::ZERO,
        Err(_) => Duration::MAX,
    })
}

/// Writes the file in the cache: a temporary file (0600), then a rename.
fn keep(cache: &Path, bytes: &[u8]) {
    if fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(cache)
        .is_err()
    {
        return;
    }
    let temporary = cache.join(format!(".{FILE}.{}", std::process::id()));
    let written = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)
        .and_then(|mut f| f.write_all(bytes));
    if written.is_err() || fs::rename(&temporary, cache.join(FILE)).is_err() {
        let _ = fs::remove_file(&temporary);
    }
}

/// What the window learns.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Rates (fresh, or the cached ones when offline).
    Rates(Rates),
    /// No cached rates and nothing fetched.
    Offline,
}

/// The rates, at most one fetch a day: the cache while it is fresh; else `fetch`
/// (kept when it parses); else the old cache; else nothing. `fetch` is the network
/// (tests: a stand-in). Nothing is written once `stopped` says so (the setting was
/// just turned off).
pub fn refresh(
    cache: Option<&Path>,
    now: SystemTime,
    fetch: &dyn Fn() -> Option<Vec<u8>>,
    stopped: &dyn Fn() -> bool,
) -> Outcome {
    let path = cache.map(|c| c.join(FILE));
    let cached = path
        .as_deref()
        .and_then(|p| read_capped(p, MAX_BYTES).map(|b| (parse(&b), age(p, now))));
    if let Some((Some(rates), Some(age))) = &cached
        && *age < FRESH
    {
        return Outcome::Rates(rates.clone());
    }
    if let Some(bytes) = fetch()
        && let Some(rates) = parse(&bytes)
    {
        if let Some(c) = cache
            && !stopped()
        {
            keep(c, &bytes);
        }
        return Outcome::Rates(rates);
    }
    match cached {
        Some((Some(rates), _)) => Outcome::Rates(rates),
        _ => Outcome::Offline,
    }
}

/// The network: one GET of [`RATES_URL`], HTTPS only, no redirects, capped.
pub fn fetch_from_bank() -> Option<Vec<u8>> {
    let mut response = agent().get(RATES_URL).call().ok()?;
    if response.status() != 200 {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_vec()
        .ok()
}

fn agent() -> ureq::Agent {
    use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};
    let certs: Vec<Certificate<'static>> = rustls_native_certs::load_native_certs()
        .certs
        .iter()
        .map(|c| Certificate::from_der(c.as_ref()).to_owned())
        .collect();
    // As Software (sash-software/src/online.rs): ring's provider is marked deprecated
    // in rustls 0.23.48; the other provider's licence is outside deny.toml's list.
    #[allow(deprecated)]
    let crypto = rustls::crypto::ring::default_provider();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::Specific(Arc::new(certs)))
        .unversioned_rustls_crypto_provider(Arc::new(crypto))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(TIMEOUT))
        .user_agent(USER_AGENT)
        .build()
        .new_agent()
}

/// How the worker fetches (main: the bank; tests: a stand-in).
pub type Fetcher = Arc<dyn Fn() -> Option<Vec<u8>> + Send + Sync>;

/// The worker thread: one refresh when started, the outcome through a channel, then
/// a wake. Dropping it stops it: nothing more is written, and a cache it was writing
/// is deleted when [`Worker::forget`] was called.
pub struct Worker {
    replies: mpsc::Receiver<Outcome>,
    stop: Arc<AtomicBool>,
    forget: Arc<AtomicBool>,
}

impl Worker {
    pub fn start(cache: Option<PathBuf>, fetch: Fetcher, wake: impl Fn() + Send + 'static) -> Self {
        let (answer, replies) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let forget = Arc::new(AtomicBool::new(false));
        let (s, f) = (stop.clone(), forget.clone());
        let spawned = std::thread::Builder::new()
            .name("calculator-rates".into())
            .spawn(move || {
                let stopped = || s.load(Ordering::SeqCst);
                let outcome = refresh(cache.as_deref(), SystemTime::now(), &*fetch, &stopped);
                if f.load(Ordering::SeqCst)
                    && let Some(c) = &cache
                {
                    forget_cache(c);
                }
                if !stopped() && answer.send(outcome).is_ok() {
                    wake();
                }
            });
        if spawned.is_err() {
            stop.store(true, Ordering::SeqCst);
        }
        Self {
            replies,
            stop,
            forget,
        }
    }

    pub fn replies(&self) -> Vec<Outcome> {
        self.replies.try_iter().collect()
    }

    /// `calculator.online` was turned off: the worker stops and deletes the cache when
    /// it ends (the window deletes it at once too).
    pub fn forget(self) {
        self.forget.store(true, Ordering::SeqCst);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests;
