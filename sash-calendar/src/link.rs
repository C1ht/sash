// SPDX-License-Identifier: Apache-2.0

//! Calendars followed by a link (owner, 2026-12-23): fetched from the address the user
//! gave, read only. Nothing is fetched while no link is added: the thread starts with
//! the first request.
//!
//! - HTTPS only, at every redirect too, at most `MAX_REDIRECTS`; `webcal://` is the
//!   same address over HTTPS; `http://` is refused with the reason. ureq and rustls as
//!   Software and the Calculator use them (the ring provider, the system's
//!   certificates), a time limit, a size cap, a generic user agent, no cookies.
//! - An address can hold a secret that opens the calendar. No type here that holds one
//!   has a Debug output, and no error says it: a failure is a `Trouble`.
//! - The answer is untrusted: parsed with `ical`'s caps on the thread, refused when its
//!   repeats would keep the window busy (`store::too_much_work`), and only its events, time zones and name are taken. Properties of Sash's own in it are dropped.
//! - The server's own marks (ETag, Last-Modified) are sent back, so an unchanged
//!   calendar is not sent again.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use ureq::http::{HeaderMap, Uri, header};

use crate::ical::{self, Component, MAX_BYTES};

/// An address longer than this is refused.
pub const MAX_ADDRESS: usize = 4096;
pub const MAX_REDIRECTS: usize = 3;
/// A whole fetch, redirects included, ends within this.
pub const TIMEOUT: Duration = Duration::from_secs(20);
/// A copy older than this is fetched again when Calendar opens.
pub const FRESH: i64 = 60 * 60;
/// The server's marks are kept up to this long.
const MAX_MARK: usize = 256;
const USER_AGENT: &str = "sash-calendar";

/// Why an address is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadAddress {
    Empty,
    NotSecure,
    Not,
}

impl BadAddress {
    pub fn words(self) -> &'static str {
        match self {
            BadAddress::Empty => "Type or paste the calendar's address",
            BadAddress::NotSecure => {
                "An http:// address is not secure: others on the way could read the \
                 calendar or change it. Ask for one that begins with https://"
            }
            BadAddress::Not => "That is not an address. It begins with https:// or webcal://",
        }
    }
}

/// `text` without the scheme `scheme` (any case).
fn after_scheme<'a>(text: &'a str, scheme: &str) -> Option<&'a str> {
    let head = text.get(..scheme.len())?;
    head.eq_ignore_ascii_case(scheme)
        .then(|| &text[scheme.len()..])
}

/// What the user typed as the address to fetch: `https://…`.
pub fn address(typed: &str) -> Result<String, BadAddress> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(BadAddress::Empty);
    }
    if after_scheme(typed, "http://").is_some() {
        return Err(BadAddress::NotSecure);
    }
    let rest = ["https://", "webcal://", "webcals://"]
        .iter()
        .find_map(|s| after_scheme(typed, s))
        .ok_or(BadAddress::Not)?;
    let full = format!("https://{rest}");
    if is_plain(&full) {
        Ok(full)
    } else {
        Err(BadAddress::Not)
    }
}

/// An address that can be asked: printable, not too long, with a host.
fn is_plain(address: &str) -> bool {
    address.len() <= MAX_ADDRESS
        && address
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'\\' && b != b'"')
        && address
            .parse::<Uri>()
            .is_ok_and(|u| u.host().is_some_and(|h| !h.is_empty()))
}

/// The server's name in an address: what a calendar is called until its own name is
/// known.
pub fn host(address: &str) -> String {
    address
        .parse::<Uri>()
        .ok()
        .and_then(|u| u.host().map(str::to_owned))
        .unwrap_or_else(|| "Calendar".to_owned())
}

/// Where a redirect from `from` to `to` leads.
fn resolve(from: &str, to: &str) -> Option<String> {
    let to = to.split('#').next().unwrap_or_default();
    if to.is_empty() {
        return None;
    }
    if to
        .split(['/', '?'])
        .next()
        .is_some_and(|head| head.contains(':'))
    {
        return Some(match after_scheme(to, "webcal://") {
            Some(rest) => format!("https://{rest}"),
            None => to.to_owned(),
        });
    }
    let (scheme, rest) = from.split_once("://")?;
    if let Some(rest) = to.strip_prefix("//") {
        return Some(format!("{scheme}://{rest}"));
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let path = path.split(['?', '#']).next().unwrap_or_default();
    Some(if to.starts_with('/') {
        format!("{scheme}://{authority}{to}")
    } else if to.starts_with('?') {
        format!("{scheme}://{authority}{path}{to}")
    } else {
        let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
        format!("{scheme}://{authority}{dir}{to}")
    })
}

/// Why a calendar could not be brought up to date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No connection, or no answer in time.
    Offline,
    /// The server says it cannot now.
    Server,
    /// It is not there any more, or no longer for this link.
    Gone,
    NotCalendar,
    TooLarge,
    /// It leads on to an address without HTTPS.
    NotSecure,
}

impl Trouble {
    pub fn words(self) -> &'static str {
        match self {
            Trouble::Offline => "No connection",
            Trouble::Server => "The server has a problem",
            Trouble::Gone => "The link no longer works",
            Trouble::NotCalendar => "The link leads to no calendar",
            Trouble::TooLarge => "The calendar is too large",
            Trouble::NotSecure => "The link leads to an address that is not secure",
        }
    }
}

/// The marks a server gave its answer.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Marks {
    pub etag: Option<String>,
    pub modified: Option<String>,
}

/// A calendar to fetch.
#[derive(Clone)]
pub struct Request {
    pub id: String,
    pub address: String,
    pub marks: Marks,
}

pub enum Answer {
    /// The calendar as it is now.
    New {
        /// Its events and time zones, nothing else.
        parts: Vec<Component>,
        name: String,
        marks: Marks,
    },
    /// As it was.
    Same,
    Failed(Trouble),
}

pub struct Reply {
    pub id: String,
    /// The address asked: the user may have changed it since.
    pub address: String,
    pub answer: Answer,
}

/// What may be asked, and for how long.
#[derive(Clone)]
pub struct Config {
    timeout: Duration,
    /// Tests: a stand-in server on this machine, the only plain address asked.
    local: Option<String>,
}

impl Config {
    pub fn real() -> Self {
        Self {
            timeout: TIMEOUT,
            local: None,
        }
    }

    #[cfg(test)]
    fn local(base: &str, timeout: Duration) -> Self {
        Self {
            timeout,
            local: Some(format!("{base}/")),
        }
    }

    fn allows(&self, address: &str) -> bool {
        match &self.local {
            Some(base) => address.starts_with(base),
            None => address.starts_with("https://"),
        }
    }
}

/// The thread that fetches. Dropped, it stops after the fetch it is in.
pub struct Fetcher {
    requests: mpsc::Sender<Request>,
    replies: mpsc::Receiver<Reply>,
    stop: Arc<AtomicBool>,
}

impl Fetcher {
    pub fn start(config: Config, wake: impl Fn() + Send + 'static) -> Self {
        let (requests, asked) = mpsc::channel::<Request>();
        let (answer, replies) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        // With no thread the requests go nowhere: `send` says so.
        let _ = std::thread::Builder::new()
            .name("calendar-links".into())
            .spawn(move || {
                let mut agent = None;
                let mut next = asked.recv().ok();
                while let Some(r) = next.take() {
                    if stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    let agent_now = agent.get_or_insert_with(|| new_agent(&config));
                    let reply = Reply {
                        answer: fetch(agent_now, &config, &r).unwrap_or_else(Answer::Failed),
                        id: r.id,
                        address: r.address,
                    };
                    if answer.send(reply).is_err() {
                        break;
                    }
                    wake();
                    next = asked.try_recv().ok();
                    if next.is_none() {
                        // The certificates are not kept for the next hour.
                        agent = None;
                        next = asked.recv().ok();
                    }
                }
            });
        Self {
            requests,
            replies,
            stop,
        }
    }

    /// Whether the request will be answered.
    pub fn send(&self, request: Request) -> bool {
        self.requests.send(request).is_ok()
    }

    pub fn replies(&self) -> Vec<Reply> {
        self.replies.try_iter().collect()
    }
}

impl Drop for Fetcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// As Software's and the Calculator's: ring's provider, the system's certificates.
/// Redirects are followed here, each address looked at first.
fn new_agent(config: &Config) -> ureq::Agent {
    use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};
    let certs: Vec<Certificate<'static>> = rustls_native_certs::load_native_certs()
        .certs
        .iter()
        .map(|c| Certificate::from_der(c.as_ref()).to_owned())
        .collect();
    // ring's provider is marked deprecated in rustls 0.23.48; the other provider's
    // licence is outside deny.toml's list (sash-software/src/online.rs).
    #[allow(deprecated)]
    let crypto = rustls::crypto::ring::default_provider();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::Specific(Arc::new(certs)))
        .unversioned_rustls_crypto_provider(Arc::new(crypto))
        .build();
    let builder = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(config.local.is_none())
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(USER_AGENT);
    let builder = if config.local.is_some() {
        builder.proxy(None)
    } else {
        builder
    };
    builder.build().new_agent()
}

fn trouble(error: &ureq::Error) -> Trouble {
    match error {
        ureq::Error::BodyExceedsLimit(_) => Trouble::TooLarge,
        ureq::Error::RequireHttpsOnly(_) => Trouble::NotSecure,
        _ => Trouble::Offline,
    }
}

/// A header the server gave, as it can be sent back.
fn mark(headers: &HeaderMap, name: header::HeaderName) -> Option<String> {
    let value = headers.get(name)?.to_str().ok()?;
    (!value.is_empty() && value.len() <= MAX_MARK).then(|| value.to_owned())
}

fn fetch(agent: &ureq::Agent, config: &Config, r: &Request) -> Result<Answer, Trouble> {
    let end = Instant::now() + config.timeout;
    let mut address = r.address.clone();
    for _ in 0..=MAX_REDIRECTS {
        if !config.allows(&address) || !is_plain(&address) {
            return Err(Trouble::NotSecure);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Trouble::Offline);
        }
        let mut request = agent.get(&address).header(header::ACCEPT, "text/calendar");
        if let Some(etag) = &r.marks.etag {
            request = request.header(header::IF_NONE_MATCH, etag);
        }
        if let Some(modified) = &r.marks.modified {
            request = request.header(header::IF_MODIFIED_SINCE, modified);
        }
        let mut response = request
            .config()
            .timeout_global(Some(left))
            .build()
            .call()
            .map_err(|e| trouble(&e))?;
        match response.status().as_u16() {
            200 => {
                let marks = Marks {
                    etag: mark(response.headers(), header::ETAG),
                    modified: mark(response.headers(), header::LAST_MODIFIED),
                };
                let bytes = response
                    .body_mut()
                    .with_config()
                    .limit(MAX_BYTES as u64)
                    .read_to_vec()
                    .map_err(|e| trouble(&e))?;
                return read(&bytes, marks);
            }
            304 => return Ok(Answer::Same),
            301 | 302 | 303 | 307 | 308 => {
                let to = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|l| l.to_str().ok())
                    .and_then(|l| resolve(&address, l));
                address = to.ok_or(Trouble::Server)?;
            }
            401 | 403 | 404 | 410 => return Err(Trouble::Gone),
            _ => return Err(Trouble::Server),
        }
    }
    Err(Trouble::Server)
}

/// What of an answer is taken.
fn read(bytes: &[u8], marks: Marks) -> Result<Answer, Trouble> {
    let mut calendar = ical::parse(bytes).map_err(|_| Trouble::NotCalendar)?;
    let name = [calendar.text("X-WR-CALNAME"), calendar.text("NAME")]
        .into_iter()
        .find(|n| !n.trim().is_empty())
        .unwrap_or_default();
    let mut parts = std::mem::take(&mut calendar.components);
    parts.retain(|c| c.name == "VEVENT" || c.name == "VTIMEZONE");
    if crate::store::too_much_work(&parts) {
        return Err(Trouble::TooLarge);
    }
    Ok(Answer::New { parts, name, marks })
}

#[cfg(test)]
mod tests;
