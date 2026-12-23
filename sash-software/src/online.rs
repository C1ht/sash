// SPDX-License-Identifier: Apache-2.0

//! Software's online information (owner, 2026-12-14; CLAUDE.md "Software";
//! docs/software-online-investigation.md): star ratings and written reviews from the
//! Open Desktop Ratings Service (odrs.gnome.org), screenshots from Flathub's own
//! server (dl.flathub.org) and which app Flathub shows today (flathub.org; owner,
//! 2026-12-22, the store designs). All of it is fetched only while `software.online` is on;
//! off, nothing is fetched or shown and the cache is deleted.
//!
//! A thread of its own (never the flatpak worker: a slow picture never holds up an
//! install) takes requests and answers them, then wakes the window. HTTPS through ureq
//! and rustls (the ring provider) with the system's certificates (rustls-native-certs,
//! no bundled roots); no redirects; a time limit and a size cap on every answer; a
//! generic user agent. Only these services are ever asked: the ratings, reviews and
//! day's app addresses are constants, and a screenshot link must be on dl.flathub.org (checked
//! when the catalogue is read and again here).
//!
//! The answers are untrusted: the JSON is parsed by serde_json with caps on what is
//! kept; review text, names and summaries are client text (never logged or recorded);
//! pictures go through sash-ui's PNG and JPEG decoders with a side cap.
//!
//! The cache, `$XDG_CACHE_HOME/sash/software` (mode 0700, files 0600, written through a
//! temporary file and a rename): the all-apps ratings file (fetched again after a
//! day) and the screenshots (at most CACHE_BYTES, the least recently used deleted
//! first), named by a hash of their link, never by anything a server sent. Reviews are
//! never written to disk. Each reviews request carries a new random id, so requests
//! cannot be linked to one another.

use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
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

use sash_text::ClientText;

use crate::catalog::{Listing, SHOT_PREFIX, plain_id, shot_allowed};

/// The two services (owner, 2026-12-14).
pub const RATINGS_URL: &str = "https://odrs.gnome.org/1.0/reviews/api/ratings";
pub const REVIEWS_URL: &str = "https://odrs.gnome.org/1.0/reviews/api/fetch";
/// The app Flathub shows today; the day (YYYY-MM-DD) follows.
pub const PICK_URL: &str = "https://flathub.org/api/v2/app-picks/app-of-the-day/";
pub const PICK_BYTES: u64 = 4 << 10;
/// Answers are never read past these sizes (the ratings file was 2 MB, 2026-12-14).
pub const RATINGS_BYTES: u64 = 8 << 20;
pub const REVIEWS_BYTES: u64 = 1 << 20;
pub const SHOT_BYTES: u64 = 4 << 20;
/// A screenshot wider or taller than this is not decoded.
pub const SHOT_SIDE: u32 = 1600;
/// Every request ends within this.
pub const TIMEOUT: Duration = Duration::from_secs(20);
/// The ratings file is fetched again when it is older than a day.
pub const RATINGS_FRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// Screenshots kept on disk.
pub const CACHE_BYTES: u64 = 64 << 20;
/// At most this many rated apps are kept, and this many reviews an app.
pub const MAX_RATED: usize = 100_000;
pub const MAX_REVIEWS: usize = 89;
const USER_AGENT: &str = "sash-software";
const RATINGS_FILE: &str = "ratings.json";
/// The last day's app fetched.
const PICK_FILE: &str = "pick.json";
const SHOT_FILE: &str = "shot-";

/// One app's ratings: how many people gave 1 to 5 stars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stars {
    pub counts: [u32; 5],
}

impl Stars {
    pub fn total(&self) -> u32 {
        self.counts.iter().fold(0u32, |a, c| a.saturating_add(*c))
    }

    /// The mean number of stars, None with no ratings.
    pub fn average(&self) -> Option<f32> {
        let total = self.total();
        (total > 0).then(|| {
            let sum: f64 = self
                .counts
                .iter()
                .enumerate()
                .map(|(i, c)| (i as f64 + 1.0) * f64::from(*c))
                .sum();
            (sum / f64::from(total)) as f32
        })
    }

    /// Each count's share of the total, 1 star first.
    pub fn shares(&self) -> [f32; 5] {
        let total = self.total().max(1) as f32;
        self.counts.map(|c| c as f32 / total)
    }
}

/// Ratings by the id the service knows an app by.
pub type Ratings = HashMap<String, Stars>;

/// An app's ratings: by the catalogue's id, the install id, then the install id with
/// `.desktop` (how the service keys older apps).
pub fn rating_of<'a>(ratings: &'a Ratings, listing: &Listing) -> Option<&'a Stars> {
    listing
        .component_id
        .as_deref()
        .and_then(|i| ratings.get(i))
        .or_else(|| ratings.get(&listing.id))
        .or_else(|| ratings.get(&format!("{}.desktop", listing.id)))
}

/// One written review (read only). Every text is client text; no `Debug`.
#[derive(Clone)]
pub struct Review {
    /// 1 to 5.
    pub stars: u8,
    pub summary: ClientText,
    pub text: ClientText,
    pub author: Option<ClientText>,
    /// Seconds since 1970.
    pub date: Option<u64>,
    /// The app's version it was written about.
    pub version: Option<ClientText>,
}

/// A decoded screenshot: premultiplied RGBA at its own size.
pub struct Shot {
    pub pixels: Vec<u8>,
    pub size: (u32, u32),
}

pub enum Request {
    /// Every app's star counts (from the cache while it is fresh).
    Ratings,
    /// An app's reviews, by the id the service knows it by; `key` comes back.
    Reviews { key: String, app_id: String },
    /// A screenshot by its link.
    Shot(String),
    /// The app Flathub shows on this day (YYYY-MM-DD).
    Pick(String),
}

pub enum Reply {
    /// None: neither fetched nor cached.
    Ratings(Option<Ratings>),
    Reviews {
        key: String,
        reviews: Option<Vec<Review>>,
    },
    Shot {
        url: String,
        shot: Option<Shot>,
    },
    /// The day's app, by its id.
    Pick(Option<String>),
}

/// Where the worker asks, and whether plain HTTP is refused.
#[derive(Clone)]
pub struct Config {
    ratings: String,
    reviews: String,
    shots: String,
    pick: String,
    https_only: bool,
    /// None: nothing is kept on disk.
    pub cache: Option<PathBuf>,
}

impl Config {
    /// The two services, HTTPS only, with the session's cache.
    pub fn real(cache: Option<PathBuf>) -> Self {
        Self {
            ratings: RATINGS_URL.into(),
            reviews: REVIEWS_URL.into(),
            shots: SHOT_PREFIX.into(),
            pick: PICK_URL.into(),
            https_only: true,
            cache,
        }
    }

    /// Tests: a stand-in server on this machine, over plain HTTP.
    #[cfg(test)]
    pub(crate) fn local(base: &str, cache: Option<PathBuf>) -> Self {
        Self {
            ratings: format!("{base}/ratings"),
            reviews: format!("{base}/fetch"),
            shots: format!("{base}/media/"),
            pick: format!("{base}/pick/"),
            https_only: false,
            cache,
        }
    }

    fn shot_allowed(&self, url: &str) -> bool {
        url.starts_with(&self.shots)
            && (!self.https_only || shot_allowed(url))
            && !url.contains("..")
            && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
    }
}

/// The worker. Dropping it stops it (after the request it is in, at most TIMEOUT);
/// [`Online::forget`] also deletes the cache.
pub struct Online {
    requests: mpsc::Sender<Request>,
    replies: mpsc::Receiver<Reply>,
    stop: Arc<AtomicBool>,
    forget: Arc<AtomicBool>,
}

impl Online {
    pub fn start(config: Config, wake: impl Fn() + Send + 'static) -> Self {
        let (requests, asked) = mpsc::channel();
        let (answer, replies) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let forget = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            config,
            agent: None,
            stop: stop.clone(),
            forget: forget.clone(),
        };
        let spawned = std::thread::Builder::new()
            .name("software-online".into())
            .spawn(move || worker.run(asked, answer, wake));
        if spawned.is_err() {
            // No thread: every request goes unanswered, nothing is shown.
            stop.store(true, Ordering::SeqCst);
        }
        Self {
            requests,
            replies,
            stop,
            forget,
        }
    }

    pub fn send(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    pub fn replies(&self) -> Vec<Reply> {
        self.replies.try_iter().collect()
    }

    /// `software.online` was turned off: the worker stops and deletes the cache when it
    /// does (the window deletes it at once too; this catches a file the worker was
    /// writing).
    pub fn forget(self) {
        self.forget.store(true, Ordering::SeqCst);
    }
}

impl Drop for Online {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Deletes the cache (the setting is off).
pub fn forget_cache(cache: &Path) {
    let _ = fs::remove_dir_all(cache);
}

struct Worker {
    config: Config,
    agent: Option<ureq::Agent>,
    stop: Arc<AtomicBool>,
    forget: Arc<AtomicBool>,
}

impl Worker {
    fn run(mut self, asked: mpsc::Receiver<Request>, answer: mpsc::Sender<Reply>, wake: impl Fn()) {
        while let Ok(request) = asked.recv() {
            if self.stopped() {
                break;
            }
            let reply = match request {
                Request::Ratings => Reply::Ratings(self.ratings()),
                Request::Pick(day) => Reply::Pick(self.pick(&day)),
                Request::Reviews { key, app_id } => Reply::Reviews {
                    reviews: self.reviews(&app_id),
                    key,
                },
                Request::Shot(url) => Reply::Shot {
                    shot: self.shot(&url),
                    url,
                },
            };
            if self.stopped() || answer.send(reply).is_err() {
                break;
            }
            wake();
        }
        if self.forget.load(Ordering::SeqCst)
            && let Some(cache) = &self.config.cache
        {
            forget_cache(cache);
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn agent(&mut self) -> &ureq::Agent {
        let https_only = self.config.https_only;
        self.agent.get_or_insert_with(|| agent(https_only))
    }

    fn get(&mut self, url: &str, cap: u64) -> Option<Vec<u8>> {
        let mut response = self.agent().get(url).call().ok()?;
        if response.status() != 200 {
            return None;
        }
        response
            .body_mut()
            .with_config()
            .limit(cap)
            .read_to_vec()
            .ok()
    }

    fn ratings(&mut self) -> Option<Ratings> {
        let cached = self
            .config
            .cache
            .as_ref()
            .map(|c| c.join(RATINGS_FILE))
            .and_then(|p| read_capped(&p, RATINGS_BYTES).map(|b| (b, age(&p))));
        if let Some((bytes, Some(age))) = &cached
            && *age < RATINGS_FRESH
            && let Some(ratings) = parse_ratings(bytes)
        {
            return Some(ratings);
        }
        let url = self.config.ratings.clone();
        match self.get(&url, RATINGS_BYTES) {
            Some(bytes) => {
                let ratings = parse_ratings(&bytes)?;
                self.keep(RATINGS_FILE, &bytes);
                Some(ratings)
            }
            // Offline: yesterday's ratings rather than none.
            None => cached.and_then(|(bytes, _)| parse_ratings(&bytes)),
        }
    }

    fn pick(&mut self, day: &str) -> Option<String> {
        if day.len() != 10 || !day.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
            return None;
        }
        let kept = self
            .config
            .cache
            .as_ref()
            .and_then(|c| read_capped(&c.join(PICK_FILE), PICK_BYTES))
            .and_then(|b| parse_pick(&b, day));
        if kept.is_some() {
            return kept;
        }
        let url = format!("{}{day}", self.config.pick);
        let bytes = self.get(&url, PICK_BYTES)?;
        let id = parse_pick(&bytes, day)?;
        self.keep(PICK_FILE, &bytes);
        Some(id)
    }

    fn reviews(&mut self, app_id: &str) -> Option<Vec<Review>> {
        if !plain_id(app_id) {
            return None;
        }
        let body = serde_json::json!({
            "app_id": app_id,
            "user_hash": random_id()?,
            "locale": "en_US",
            "distro": "unknown",
            "version": "unknown",
            "limit": MAX_REVIEWS,
        })
        .to_string();
        let url = self.config.reviews.clone();
        let mut response = self
            .agent()
            .post(&url)
            .header("Content-Type", "application/json")
            .send(body.as_bytes())
            .ok()?;
        if response.status() != 200 {
            return None;
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(REVIEWS_BYTES)
            .read_to_vec()
            .ok()?;
        parse_reviews(&bytes)
    }

    fn shot(&mut self, url: &str) -> Option<Shot> {
        if !self.config.shot_allowed(url) {
            return None;
        }
        let name = shot_name(url);
        let path = self.config.cache.as_ref().map(|c| c.join(&name));
        if let Some(bytes) = path.as_deref().and_then(|p| read_capped(p, SHOT_BYTES))
            && let Ok((pixels, size)) = sash_ui::wallpaper::decode_bytes(&bytes, SHOT_SIDE)
        {
            // Used now: the last to be deleted.
            if let Some(p) = &path
                && let Ok(f) = fs::File::options().write(true).open(p)
            {
                let _ = f.set_modified(SystemTime::now());
            }
            return Some(Shot { pixels, size });
        }
        let bytes = self.get(url, SHOT_BYTES)?;
        // Only a picture that decodes is kept.
        let (pixels, size) = sash_ui::wallpaper::decode_bytes(&bytes, SHOT_SIDE).ok()?;
        self.keep(&name, &bytes);
        self.trim();
        Some(Shot { pixels, size })
    }

    /// Writes `name` in the cache: a temporary file (0600), then a rename. Never while
    /// stopping (the setting may just have been turned off).
    fn keep(&self, name: &str, bytes: &[u8]) {
        let Some(cache) = &self.config.cache else {
            return;
        };
        if self.stopped() {
            return;
        }
        if fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(cache)
            .is_err()
        {
            return;
        }
        let temporary = cache.join(format!(".{name}.{}", std::process::id()));
        let written = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)
            .and_then(|mut f| f.write_all(bytes));
        if written.is_err() || self.stopped() || fs::rename(&temporary, cache.join(name)).is_err() {
            let _ = fs::remove_file(&temporary);
        }
    }

    /// Deletes the least recently used screenshots until they fit CACHE_BYTES.
    fn trim(&self) {
        let Some(cache) = &self.config.cache else {
            return;
        };
        let Ok(entries) = fs::read_dir(cache) else {
            return;
        };
        let mut shots: Vec<(SystemTime, u64, PathBuf)> = entries
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(SHOT_FILE))
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                Some((meta.modified().ok()?, meta.len(), e.path()))
            })
            .collect();
        let mut total: u64 = shots.iter().map(|s| s.1).sum();
        shots.sort_by_key(|s| s.0);
        for (_, len, path) in shots {
            if total <= CACHE_BYTES {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }
}

fn agent(https_only: bool) -> ureq::Agent {
    use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};
    let certs: Vec<Certificate<'static>> = rustls_native_certs::load_native_certs()
        .certs
        .iter()
        .map(|c| Certificate::from_der(c.as_ref()).to_owned())
        .collect();
    // rustls 0.23.48 marks ring's provider deprecated because it has no post-quantum key
    // exchange; the only other provider, aws-lc-rs, needs cmake and carries the OpenSSL
    // licence, which deny.toml does not allow (reported to the owner, 2026-12-14).
    #[allow(deprecated)]
    let crypto = rustls::crypto::ring::default_provider();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::Specific(Arc::new(certs)))
        .unversioned_rustls_crypto_provider(Arc::new(crypto))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(https_only)
        .max_redirects(0)
        .timeout_global(Some(TIMEOUT))
        .user_agent(USER_AGENT)
        .build()
        .new_agent()
}

/// A screenshot's file name: a hash of its link (never text from a server).
fn shot_name(url: &str) -> String {
    let mut hasher = DefaultHasher::new();
    url.hash(&mut hasher);
    format!("{SHOT_FILE}{:016x}", hasher.finish())
}

/// 20 random bytes as hex: the reviews request's "user hash", new every time.
fn random_id() -> Option<String> {
    let mut bytes = [0u8; 20];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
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

fn age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(modified).ok()
}

fn count(value: &serde_json::Value, key: &str) -> u32 {
    value
        .get(key)
        .and_then(serde_json::Value::as_u64)
        .map_or(0, |c| c.min(u64::from(u32::MAX)) as u32)
}

/// The app of an answer about `day`.
fn parse_pick(bytes: &[u8], day: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let is = |key: &str| value.get(key).and_then(|v| v.as_str());
    let id = is("app_id").filter(|id| crate::catalog::valid_app_id(id))?;
    (is("day") == Some(day)).then(|| id.to_owned())
}

/// The ratings file: an object of `{"star1": n, ..., "star5": n}` by app id. Ids that
/// are not plain ids are skipped; at most MAX_RATED are kept. None if it is not such
/// an object.
pub fn parse_ratings(bytes: &[u8]) -> Option<Ratings> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let object = value.as_object()?;
    let mut ratings = Ratings::new();
    for (id, entry) in object {
        if ratings.len() >= MAX_RATED {
            break;
        }
        if !plain_id(id) || !entry.is_object() {
            continue;
        }
        let stars = Stars {
            counts: [1, 2, 3, 4, 5].map(|n| count(entry, &format!("star{n}"))),
        };
        if stars.total() > 0 {
            ratings.insert(id.clone(), stars);
        }
    }
    Some(ratings)
}

fn text(value: &serde_json::Value, key: &str) -> Option<ClientText> {
    let s = value.get(key)?.as_str()?.trim();
    (!s.is_empty()).then(|| ClientText::new(s.as_bytes()))
}

/// The reviews answer: an array of reviews (`rating` 0 to 100, `summary`,
/// `description`, `user_display`, `date_created`). Reviews others reported, and ones
/// with no text, are skipped; at most MAX_REVIEWS. None if it is not an array.
pub fn parse_reviews(bytes: &[u8]) -> Option<Vec<Review>> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let list = value.as_array()?;
    Some(
        list.iter()
            .filter(|r| {
                r.get("reported")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0)
                    == 0
            })
            .filter_map(|r| {
                let rating = r.get("rating")?.as_u64()?.min(100);
                let body = text(r, "description")?;
                Some(Review {
                    stars: ((rating + 10) / 20).clamp(1, 5) as u8,
                    summary: text_or_empty(r, "summary"),
                    text: body,
                    author: text(r, "user_display"),
                    date: r
                        .get("date_created")
                        .and_then(serde_json::Value::as_f64)
                        .filter(|d| d.is_finite() && *d > 0.0 && *d < 1e11)
                        .map(|d| d as u64),
                    version: text(r, "version").filter(|v| *v != ClientText::from("unknown")),
                })
            })
            .take(MAX_REVIEWS)
            .collect(),
    )
}

fn text_or_empty(value: &serde_json::Value, key: &str) -> ClientText {
    text(value, key).unwrap_or_else(|| ClientText::new(b""))
}

#[cfg(test)]
mod tests;
