// SPDX-License-Identifier: Apache-2.0

//! Notifications (B4a; docs/notifications-investigation.md, accepted by the owner
//! 2026-12-12): sash-shell is the session's notification server
//! (org.freedesktop.Notifications, spec 1.3). `server` serves the interface on the
//! session bus; this module turns a request into a [`Note`] (everything in it is
//! untrusted and capped) and keeps the banners ([`Center`]); `banner` draws one.
//!
//! Nothing from a notification is logged, recorded or written to disk: the text is
//! client text, action keys are only sent back to their app, and no type here has a
//! `Debug` that shows content.

pub mod banner;
pub mod server;

use std::{collections::HashMap, sync::Arc, time::Duration};

use sash_text::{ClientText, StyledText};
use sash_ui::{Symbol, icon::IconName};
use zbus::zvariant::OwnedValue;

/// A banner's time when the app leaves it to the server (expire -1).
pub const TIMEOUT: Duration = Duration::from_secs(5);
/// An app's own time is kept within these (owner, 2026-12-20).
pub const TIMEOUT_MIN: Duration = Duration::from_secs(2);
pub const TIMEOUT_MAX: Duration = Duration::from_secs(30);
/// Banners shown at once; the rest wait their turn.
pub const SHOWN: usize = 3;
/// Notifications kept (the list, B4b); the oldest is dropped.
pub const KEPT: usize = 89;
/// Notifications shown per second per sender; more are answered, not shown.
pub const PER_SECOND: usize = 13;
/// Actions on a toast in all (an app's default action counts as one, "Open"): up to
/// three buttons, the rest under More (owner, 2026-12-20).
pub const ACTIONS: usize = 8;
/// The largest image-data side accepted (pixels).
pub const IMAGE_SIDE: i32 = 1024;
/// image-data is kept at most this large (pixels per side; the toast's 55 px picture
/// at scale 2 and more; owner, 2026-12-20): 89 kept notes hold at most
/// 89 x 144 x 144 x 4 bytes (7.4 MB) of pictures.
pub const IMAGE_KEPT: u32 = 144;
/// A toast with a progress bar goes to the list when it has not been updated for this
/// long (owner, 2026-12-20: no countdown while a value is given).
pub const STALL: Duration = Duration::from_secs(89);
/// A reply is at most this long (bytes; the field holds no more characters anyway).
pub const REPLY_BYTES: usize = 4096;
/// Apps named by the Do not disturb summary (the rest are counted).
const SUMMARY_APPS: usize = 34;
/// A sound name (the `sound-name` hint) or a category longer than this is not used.
const NAME_BYTES: usize = 64;
/// An app id (the `desktop-entry` hint, or a rule's id) longer than this (bytes) is
/// not used (sash-wm's cap for `notifications.apps`).
pub const APP_ID_BYTES: usize = 96;
/// An action key or label longer than this (bytes) is not shown.
const ACTION_KEY_BYTES: usize = 64;
const ACTION_LABEL_BYTES: usize = 64;

/// How urgent the app says it is (the `urgency` hint).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
    Critical,
}

/// What an app's notifications do (`notifications.apps`; owner, 2026-12-16). The rule
/// holds whatever the urgency: an app turned off stays off, critical or not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rule {
    /// Banners, and kept in the list (the default; never stored).
    #[default]
    Banner,
    /// Kept in the list, no banner (`panel`).
    Panel,
    /// Neither shown nor kept: answered as expired at once (`off`).
    Off,
}

/// An app id as rules name it: a desktop file id without ".desktop", from a strict
/// alphabet (sash-wm checks the same).
pub fn app_id(id: &str) -> Option<&str> {
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    let ok = !id.is_empty()
        && id.len() <= APP_ID_BYTES
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    ok.then_some(id)
}

/// The rules in a `notifications.apps` value (`id=rule` joined by `,`); entries that do
/// not read are skipped.
pub fn rules(value: &str) -> HashMap<String, Rule> {
    value
        .split(',')
        .filter_map(|entry| {
            let (id, rule) = entry.split_once('=')?;
            let rule = match rule {
                "panel" => Rule::Panel,
                "off" => Rule::Off,
                _ => return None,
            };
            Some((app_id(id)?.to_owned(), rule))
        })
        .collect()
}

/// The `notifications.apps` value for `rules` (ascending ids, the default left out).
pub fn rules_value(rules: &HashMap<String, Rule>) -> String {
    let mut entries: Vec<(&String, &Rule)> = rules
        .iter()
        .filter(|(id, r)| **r != Rule::Banner && app_id(id) == Some(id.as_str()))
        .collect();
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    entries
        .iter()
        .map(|(id, r)| {
            let rule = if **r == Rule::Panel { "panel" } else { "off" };
            format!("{id}={rule}")
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// The icon a banner shows.
#[derive(Clone)]
pub enum NoteIcon {
    None,
    /// A theme name (looked up like every other icon: /usr/share only).
    Name(IconName),
    /// Checked `image-data`: premultiplied RGBA, `width` x `height`.
    Image {
        width: u32,
        height: u32,
        rgba: Arc<[u8]>,
    },
}

impl std::fmt::Debug for NoteIcon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoteIcon::None => f.write_str("None"),
            NoteIcon::Name(_) => f.write_str("Name"),
            NoteIcon::Image { width, height, .. } => write!(f, "Image({width}x{height})"),
        }
    }
}

/// An inline reply the app offers (KDE's `inline-reply` action): the button's label and
/// the field's placeholder.
#[derive(Clone)]
pub struct Reply {
    pub button: ClientText,
    pub placeholder: ClientText,
}

/// An action button: the key goes back to the app, the label is shown.
#[derive(Clone)]
pub struct Action {
    pub key: String,
    pub label: ClientText,
}

/// One notification, checked and capped.
#[derive(Clone)]
pub struct Note {
    pub id: u32,
    pub app: ClientText,
    pub summary: ClientText,
    /// The body as plain text (its markup read: the list and the lock screen).
    pub body: ClientText,
    /// Something under way: how far it is (the body's second line), under the bar.
    pub detail: ClientText,
    /// The body with its bold, slanted and underlined spans (owner, 2026-12-20).
    pub styled: StyledText,
    /// The shell's own notices: the plate's glyph instead of an app icon.
    pub plate: Option<Symbol>,
    /// An inline reply (the `inline-reply` action), shown as the accent button.
    pub reply: Option<Reply>,
    /// A progress bar (the `value` hint, 0 to 100).
    pub value: Option<u8>,
    /// With a value: an action keyed `cancel`, shown as the bar's Cancel.
    pub cancel: bool,
    /// The sound the app names (`sound-name`, a freedesktop sound theme name; never a
    /// file), whether it asks for none (`suppress-sound`), and its category.
    pub sound: Option<String>,
    pub suppress_sound: bool,
    pub category: Option<String>,
    /// The shell's Now playing toast (MPRIS): never listed, never kept.
    pub media: bool,
    /// The app offered a default action (shown as "Open").
    pub default_action: bool,
    pub actions: Vec<Action>,
    pub icon: NoteIcon,
    pub urgency: Urgency,
    /// None: never expires.
    pub timeout: Option<Duration>,
    pub transient: bool,
    pub resident: bool,
    /// When it arrived (seconds since the epoch), for the banner's time.
    pub arrived: i64,
    /// The app as it names itself, for its rule: the `desktop-entry` hint, else the app
    /// name when it reads as an id ("discord"); checked by [`app_id`]. Never logged.
    pub entry: Option<String>,
}

impl std::fmt::Debug for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Note({}, {:?}, {} actions)",
            self.id,
            self.urgency,
            self.actions.len()
        )
    }
}

/// What `Notify` was called with (the strings are D-Bus strings, so valid UTF-8; any
/// length the bus let through).
pub struct Request {
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<String>,
    pub hints: HashMap<String, OwnedValue>,
    pub expire_timeout: i32,
}

/// The first `max` bytes of `s`, cut at a character boundary.
fn head(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn hint<T: TryFrom<OwnedValue>>(hints: &HashMap<String, OwnedValue>, name: &str) -> Option<T> {
    T::try_from(hints.get(name)?.try_clone().ok()?).ok()
}

/// The freedesktop sound theme (Arch: sound-theme-freedesktop; Debian trixie:
/// sound-theme-freedesktop), the only place sounds are read from.
pub const SOUND_THEME: &str = "/usr/share/sounds/freedesktop/stereo";
/// The player, by absolute path (PipeWire's pw-play).
pub const PLAYER: &str = "/usr/bin/pw-play";

/// Why a sound was played: fixed words for the log, never the app or its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NewToast,
    Critical,
    Category,
    /// The app named a sound (`sound-name`; the name itself is not said).
    Named,
}

impl Why {
    pub fn words(self) -> &'static str {
        match self {
            Why::NewToast => "new toast",
            Why::Critical => "critical",
            Why::Category => "category",
            Why::Named => "named by the app",
        }
    }
}

/// The sound of a note's category, if it has one.
fn category_sound(note: &Note) -> Option<&'static str> {
    Some(match note.category.as_deref()? {
        "im" | "im.received" => "message-new-instant",
        "email" | "email.arrived" => "message",
        "device.added" => "device-added",
        "device.removed" => "device-removed",
        "device.error" | "network.error" | "transfer.error" => "dialog-error",
        "transfer.complete" => "complete",
        "network.connected" => "network-connectivity-established",
        "network.disconnected" => "network-connectivity-lost",
        "call.incoming" => "phone-incoming-call",
        _ => return None,
    })
}

/// Whether the note's category says what it is (a message, a call, a device): a
/// player's note with one is not about a song.
pub fn known_category(note: &Note) -> bool {
    category_sound(note).is_some()
}

/// The sound file for `note` and why that one: the app's sound name, else one for its
/// category, else for its urgency; only a regular file in the sound theme.
pub fn sound_file(note: &Note) -> Option<(std::path::PathBuf, Why)> {
    let fallback = if note.urgency == Urgency::Critical {
        ("dialog-warning", Why::Critical)
    } else {
        ("message", Why::NewToast)
    };
    let names = note
        .sound
        .as_deref()
        .map(|name| (name, Why::Named))
        .into_iter()
        .chain(category_sound(note).map(|name| (name, Why::Category)))
        .chain(std::iter::once(fallback));
    for (name, why) in names {
        for ext in ["oga", "ogg", "wav"] {
            let path = std::path::Path::new(SOUND_THEME).join(format!("{name}.{ext}"));
            if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                return Some((path, why));
            }
        }
    }
    None
}

/// Plays a note's sound, and says why it was that one, or None when nothing was
/// played. The real one is given to the shell by main.rs only: a shell without one (every
/// test's) never makes a sound.
pub type Sounder = Box<dyn Fn(&Note) -> Option<Why>>;

/// A sound that has not ended by then is stopped (the theme's longest is 6.1 s): one
/// stuck on the sound server neither comes much later nor keeps the next ones away.
const SOUND_ENDS: Duration = Duration::from_secs(8);

/// The real sounds: pw-play, one at a time.
pub fn pw_play() -> Sounder {
    let playing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    Box::new(move |note| {
        let (file, why) = sound_file(note)?;
        play(&file, playing.clone()).then_some(why)
    })
}

/// Plays `file` with pw-play unless a sound is playing; the child is waited for on its
/// own thread. Nothing happens when pw-play is missing. True when it was started.
fn play(file: &std::path::Path, playing: std::sync::Arc<std::sync::atomic::AtomicBool>) -> bool {
    use std::sync::atomic::Ordering;
    if !std::path::Path::new(PLAYER).is_file() || playing.swap(true, Ordering::AcqRel) {
        return false;
    }
    let child = std::process::Command::new(PLAYER)
        .arg("--")
        .arg(file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        playing.store(false, Ordering::Release);
        return false;
    };
    let spawned = std::thread::Builder::new()
        .name("sash-chime".into())
        .spawn({
            let playing = playing.clone();
            move || {
                wait_or_stop(&mut child, SOUND_ENDS);
                playing.store(false, Ordering::Release);
            }
        });
    if spawned.is_err() {
        playing.store(false, Ordering::Release);
    }
    true
}

/// Waits for `child` to end, and stops it after `limit`.
fn wait_or_stop(child: &mut std::process::Child, limit: Duration) {
    let end = std::time::Instant::now() + limit;
    while matches!(child.try_wait(), Ok(None)) {
        if std::time::Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Whether `name` reads as a sound theme name ("message-new-instant"): never a path.
pub fn sound_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_BYTES
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// A theme icon name from an app: never a path or a URI.
pub(crate) fn icon_name(name: &str) -> Option<IconName> {
    if name.is_empty() || name.contains('/') || name.contains(':') {
        return None;
    }
    IconName::parse(name.as_bytes()).ok()
}

/// `image-data` (iiibiiay) as premultiplied RGBA, if every field agrees: 8 bits, 3
/// or 4 channels (alpha with 4), sides 1 to IMAGE_SIDE, rows long enough.
pub fn image_data(
    width: i32,
    height: i32,
    rowstride: i32,
    has_alpha: bool,
    bits: i32,
    channels: i32,
    data: &[u8],
) -> Option<NoteIcon> {
    if !(1..=IMAGE_SIDE).contains(&width) || !(1..=IMAGE_SIDE).contains(&height) || bits != 8 {
        return None;
    }
    if !matches!((channels, has_alpha), (3, false) | (4, true)) {
        return None;
    }
    let (w, h, c) = (width as usize, height as usize, channels as usize);
    let stride = usize::try_from(rowstride).ok()?;
    if stride < w * c || data.len() < stride * (h - 1) + w * c {
        return None;
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = &data[y * stride..y * stride + w * c];
        for px in row.chunks_exact(c) {
            let a = if c == 4 { px[3] } else { 255 };
            let pre = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
            rgba.extend_from_slice(&[pre(px[0]), pre(px[1]), pre(px[2]), a]);
        }
    }
    let (kw, kh) = fit(width as u32, height as u32, IMAGE_KEPT);
    let rgba = if (kw, kh) == (width as u32, height as u32) {
        rgba
    } else {
        resize(&rgba, width as u32, height as u32, kw, kh)
    };
    Some(NoteIcon::Image {
        width: kw,
        height: kh,
        rgba: rgba.into(),
    })
}

/// `width` x `height` made to fit in `side` x `side`, its shape kept (never larger,
/// never 0).
pub fn fit(width: u32, height: u32, side: u32) -> (u32, u32) {
    let longest = width.max(height).max(1);
    if longest <= side {
        return (width.max(1), height.max(1));
    }
    let scale = |v: u32| {
        ((u64::from(v) * u64::from(side) + u64::from(longest) / 2) / u64::from(longest))
            .clamp(1, u64::from(side)) as u32
    };
    (scale(width), scale(height))
}

/// Premultiplied RGBA `sw` x `sh` resized to `dw` x `dh` by averaging the source
/// pixels each target pixel covers.
pub fn resize(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let (sw, sh, dw, dh) = (
        sw as usize,
        sh as usize,
        dw.max(1) as usize,
        dh.max(1) as usize,
    );
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        let y0 = y * sh / dh;
        let y1 = ((y + 1) * sh).div_ceil(dh).clamp(y0 + 1, sh);
        for x in 0..dw {
            let x0 = x * sw / dw;
            let x1 = ((x + 1) * sw).div_ceil(dw).clamp(x0 + 1, sw);
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * sw + sx) * 4;
                    for (c, total) in sum.iter_mut().enumerate() {
                        *total += u32::from(src[i + c]);
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (y * dw + x) * 4;
            for c in 0..4 {
                out[o + c] = (sum[c] / n) as u8;
            }
        }
    }
    out
}

fn image_hint(hints: &HashMap<String, OwnedValue>) -> Option<NoteIcon> {
    type Data = (i32, i32, i32, bool, i32, i32, Vec<u8>);
    ["image-data", "image_data", "icon_data"]
        .iter()
        .find_map(|name| {
            let (w, h, stride, alpha, bits, channels, data): Data = hint(hints, name)?;
            image_data(w, h, stride, alpha, bits, channels, &data)
        })
}

impl Note {
    /// One of the shell's own notices (a drive's, a screenshot's): from `app`, with
    /// `plate`'s glyph, plain text, the default time, arrived now.
    pub fn own(id: u32, app: &str, summary: ClientText, body: &str, plate: Symbol) -> Self {
        Self {
            id,
            app: app.into(),
            summary,
            body: body.into(),
            styled: StyledText::plain(body.into()),
            detail: ClientText::default(),
            plate: Some(plate),
            reply: None,
            value: None,
            cancel: false,
            sound: None,
            suppress_sound: false,
            category: None,
            media: false,
            default_action: false,
            actions: Vec::new(),
            icon: NoteIcon::None,
            urgency: Urgency::Normal,
            timeout: Some(TIMEOUT),
            transient: false,
            resident: false,
            arrived: sash_ui::clock::epoch_now(),
            entry: None,
        }
    }

    /// The note for `request` with `id`, arrived at `arrived`.
    pub fn new(id: u32, request: Request, arrived: i64) -> Self {
        let hints = &request.hints;
        let urgency = match hint::<u8>(hints, "urgency") {
            Some(0) => Urgency::Low,
            Some(2) => Urgency::Critical,
            _ => Urgency::Normal,
        };
        let value = hint::<i32>(hints, "value")
            .or_else(|| hint::<u32>(hints, "value").map(|v| v.min(100) as i32))
            .or_else(|| hint::<u8>(hints, "value").map(i32::from))
            .map(|v| v.clamp(0, 100) as u8);
        let mut default_action = false;
        let mut actions = Vec::new();
        let mut reply = None;
        let mut cancel = false;
        for [key, label] in request.actions.as_chunks::<2>().0 {
            if key == "default" {
                default_action = true;
                continue;
            }
            if key == "inline-reply" {
                let button = hint::<String>(hints, "x-kde-reply-submit-button-text")
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| {
                        if label.trim().is_empty() {
                            "Reply".to_owned()
                        } else {
                            label.clone()
                        }
                    });
                let placeholder = hint::<String>(hints, "x-kde-reply-placeholder-text")
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| "Write a reply".to_owned());
                reply = Some(Reply {
                    button: ClientText::from(head(&button, ACTION_LABEL_BYTES)),
                    placeholder: ClientText::from(head(&placeholder, ACTION_LABEL_BYTES)),
                });
                continue;
            }
            if key == "cancel" && value.is_some() {
                cancel = true;
                continue;
            }
            if key.is_empty() || key.len() > ACTION_KEY_BYTES || label.trim().is_empty() {
                continue;
            }
            if actions.len() + usize::from(default_action) < ACTIONS {
                actions.push(Action {
                    key: key.clone(),
                    label: ClientText::from(head(label, ACTION_LABEL_BYTES)),
                });
            }
        }
        // "Open" takes a slot: the last action goes if there is no room.
        actions.truncate(ACTIONS - usize::from(default_action));
        let icon = image_hint(hints)
            .or_else(|| icon_name(&request.app_icon).map(NoteIcon::Name))
            .or_else(|| {
                hint::<String>(hints, "desktop-entry")
                    .and_then(|n| icon_name(&n))
                    .map(NoteIcon::Name)
            })
            .unwrap_or(NoteIcon::None);
        let timeout = match (urgency, request.expire_timeout) {
            (Urgency::Critical, _) => None,
            // A progress bar has no countdown: it goes only when it stalls.
            _ if value.is_some() => Some(STALL),
            (_, 0) => None,
            (_, ms) if ms < 0 => Some(TIMEOUT),
            (_, ms) => Some(Duration::from_millis(ms as u64).clamp(TIMEOUT_MIN, TIMEOUT_MAX)),
        };
        // With a bar, the body's second line is how far it is, shown under the bar.
        let (body, detail) = match request.body.split_once('\n') {
            Some((body, detail)) if value.is_some() => (body, detail.trim()),
            _ => (request.body.as_str(), ""),
        };
        let styled = StyledText::from_markup(body);
        let detail = StyledText::from_markup(detail).text().clone();
        Self {
            id,
            app: ClientText::from(request.app_name.as_str()),
            summary: ClientText::from(request.summary.as_str()),
            body: styled.text().clone(),
            styled,
            detail,
            plate: None,
            reply,
            value,
            cancel,
            sound: hint::<String>(hints, "sound-name").filter(|n| sound_name(n)),
            suppress_sound: hint::<bool>(hints, "suppress-sound").unwrap_or(false),
            media: false,
            category: hint::<String>(hints, "category").filter(|c| {
                !c.is_empty()
                    && c.len() <= NAME_BYTES
                    && c.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            }),
            default_action,
            actions,
            icon,
            urgency,
            timeout,
            transient: hint::<bool>(hints, "transient").unwrap_or(false),
            resident: hint::<bool>(hints, "resident").unwrap_or(false),
            arrived,
            entry: hint::<String>(hints, "desktop-entry")
                .as_deref()
                .and_then(app_id)
                .or_else(|| app_id(&request.app_name))
                .map(str::to_owned),
        }
    }
}

/// The toasts' slide (docs/design.md, "CLOCK PANEL AND NOTIFICATIONS (81)"):
/// 233 ms on the design's curve.
pub const SLIDE: Duration = Duration::from_millis(233);

/// A toast's card on its way from one place to another (logical, from the top of the
/// usable area); time is passed in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    from: i32,
    to: i32,
    start: Duration,
}

impl Slide {
    pub fn new(from: i32, to: i32, start: Duration) -> Self {
        Self { from, to, start }
    }

    /// Where it is at `now` (whole pixels).
    pub fn at(&self, now: Duration) -> i32 {
        let t = now.saturating_sub(self.start).as_secs_f32() / SLIDE.as_secs_f32();
        let k = sash_ui::anim::ease(t);
        (self.from as f32 + (self.to - self.from) as f32 * k).round() as i32
    }

    pub fn done(&self, now: Duration) -> bool {
        now.saturating_sub(self.start) >= SLIDE
    }
}

/// Why a notification closed (NotificationClosed's reason).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
}

/// A signal to send to the app.
#[derive(Clone, PartialEq, Eq)]
pub enum Signal {
    Closed(u32, Reason),
    /// ActivationToken before ActionInvoked (an empty token is not sent).
    Action {
        id: u32,
        key: String,
        token: String,
    },
    /// NotificationReplied (KDE's inline reply): what the user wrote, to the app only.
    Replied {
        id: u32,
        text: String,
    },
}

impl Signal {
    pub fn id(&self) -> u32 {
        match self {
            Signal::Closed(id, _) | Signal::Action { id, .. } | Signal::Replied { id, .. } => *id,
        }
    }
}

impl std::fmt::Debug for Signal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Signal::Closed(id, reason) => write!(f, "Closed({id}, {reason:?})"),
            Signal::Action { id, .. } => write!(f, "Action({id})"),
            Signal::Replied { id, .. } => write!(f, "Replied({id})"),
        }
    }
}

/// A banner changed: the shell makes, redraws or removes its surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Shown(u32),
    Updated(u32),
    Hidden(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// Waiting for a free banner slot.
    Waiting,
    Shown {
        deadline: Option<Duration>,
        hovered: bool,
    },
    /// No banner (expired, or Do not disturb): kept for the list (B4b).
    Kept,
}

struct Entry {
    note: Note,
    state: State,
    /// Piled under this toast (several from one app on the screen).
    under: Option<u32>,
    /// New and not on the screen yet: it may sound once, when its toast shows. Never
    /// again after that, nor once it went to the list.
    unheard: bool,
}

/// The notifications and their banners, on the UI thread; time comes from outside
/// (fake time in tests). Every call queues its changes and signals for `take`.
#[derive(Default)]
pub struct Center {
    /// Newest first, at most KEPT.
    entries: Vec<Entry>,
    dnd: bool,
    /// A full-screen window shows on the toasts' display: only critical toasts show
    /// (over it), the rest wait with their time stopped (owner, 2026-12-20).
    held: bool,
    /// What came in quietly during Do not disturb: how many, and from which apps.
    missed: usize,
    missed_apps: Vec<ClientText>,
    changes: Vec<Change>,
    summary: Option<Summary>,
    chimes: Vec<u32>,
    signals: Vec<Signal>,
    /// Ids no longer live (the server forgets them).
    forget: Vec<u32>,
    /// Counts every change to the list (a note added, replaced or removed).
    revision: u64,
}

/// What came in during Do not disturb, said when it ends.
#[derive(Clone, Default, PartialEq)]
pub struct Summary {
    pub count: usize,
    /// The apps, first come first, at most 34.
    pub apps: Vec<ClientText>,
}

impl std::fmt::Debug for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Summary({}, {} apps)", self.count, self.apps.len())
    }
}

/// What a `Center` call changed.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub changes: Vec<Change>,
    pub signals: Vec<Signal>,
    pub forget: Vec<u32>,
    /// Do not disturb ended with notes that came in meanwhile.
    pub summary: Option<Summary>,
    /// Toasts that came on the screen for the first time and still show: they may sound
    /// (the shell checks the setting, urgency and hints, and makes one sound of them).
    pub chimes: Vec<u32>,
}

impl Center {
    pub fn take(&mut self) -> Outcome {
        let shown = self.shown();
        self.chimes.retain(|id| shown.contains(id));
        Outcome {
            changes: std::mem::take(&mut self.changes),
            signals: std::mem::take(&mut self.signals),
            forget: std::mem::take(&mut self.forget),
            summary: self.summary.take(),
            chimes: std::mem::take(&mut self.chimes),
        }
    }

    /// How many notes are piled under toast `id`.
    pub fn pile_count(&self, id: u32) -> usize {
        self.entries.iter().filter(|e| e.under == Some(id)).count()
    }

    /// Whether two notes come from the same app (its id, else its name).
    fn same_app(a: &Note, b: &Note) -> bool {
        match (&a.entry, &b.entry) {
            (Some(x), Some(y)) => x == y,
            _ => !a.app.is_empty() && a.app == b.app,
        }
    }

    fn index(&self, id: u32) -> Option<usize> {
        self.entries.iter().position(|e| e.note.id == id)
    }

    pub fn note(&self, id: u32) -> Option<&Note> {
        self.index(id).map(|i| &self.entries[i].note)
    }

    /// The ids with a banner, newest first (top to bottom).
    pub fn shown(&self) -> Vec<u32> {
        self.entries
            .iter()
            .filter(|e| matches!(e.state, State::Shown { .. }))
            .map(|e| e.note.id)
            .collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Every notification held (shown, waiting or kept), newest first: the list.
    pub fn list(&self) -> impl Iterator<Item = &Note> {
        self.entries.iter().map(|e| &e.note).filter(|n| !n.media)
    }

    /// Starts a shown toast's time again (a Now playing control was used).
    pub fn restart(&mut self, id: u32, now: Duration) {
        let Some(i) = self.index(id) else { return };
        let entry = &mut self.entries[i];
        let timeout = entry.note.timeout;
        if let State::Shown { deadline, hovered } = &mut entry.state
            && !*hovered
        {
            *deadline = timeout.map(|t| now + t);
        }
    }

    /// Changes when the list does (not when a banner's time runs or stops).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Clear: every notification is dismissed (reason 2), banners included; the
    /// important ones stay until they are closed (design 81).
    pub fn clear(&mut self, now: Duration) {
        while let Some(i) = self
            .entries
            .iter()
            .position(|e| e.note.urgency != Urgency::Critical)
        {
            self.remove(i, Reason::Dismissed);
        }
        self.fill(now);
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn quiet(&self, note: &Note) -> bool {
        self.dnd && note.urgency != Urgency::Critical
    }

    /// A new notification, or a replacement of one with the same id.
    pub fn add(&mut self, note: Note, now: Duration) {
        self.add_ruled(note, Rule::Banner, now);
    }

    /// A new notification or a replacement, under its app's rule: `Panel` keeps it
    /// with no banner, `Off` answers it as expired and keeps nothing (a replacement
    /// takes the old one away).
    pub fn add_ruled(&mut self, note: Note, rule: Rule, now: Duration) {
        self.revision += 1;
        if rule == Rule::Off {
            if let Some(i) = self.index(note.id) {
                self.remove(i, Reason::Expired);
            } else {
                self.signals.push(Signal::Closed(note.id, Reason::Expired));
                self.forget.push(note.id);
            }
            self.fill(now);
            return;
        }
        let quiet = self.quiet(&note) || rule == Rule::Panel;
        if let Some(i) = self.index(note.id) {
            let id = note.id;
            let timeout = note.timeout;
            let entry = &mut self.entries[i];
            entry.note = note;
            match &mut entry.state {
                State::Shown { .. } if rule == Rule::Panel => {
                    self.changes.push(Change::Hidden(id));
                    entry.state = State::Kept;
                }
                State::Waiting if rule == Rule::Panel => {
                    entry.state = State::Kept;
                    entry.unheard = false;
                }
                State::Shown { deadline, hovered } => {
                    if !*hovered {
                        *deadline = timeout.map(|t| now + t);
                    }
                    self.changes.push(Change::Updated(id));
                }
                State::Kept if !quiet => entry.state = State::Waiting,
                _ => {}
            }
        } else if quiet && note.transient {
            // Never shown and never kept.
            self.signals.push(Signal::Closed(note.id, Reason::Expired));
            self.forget.push(note.id);
            return;
        } else {
            let state = if quiet { State::Kept } else { State::Waiting };
            let critical = note.urgency == Urgency::Critical;
            if self.dnd && !critical && rule == Rule::Banner {
                self.missed += 1;
                if self.missed_apps.len() < SUMMARY_APPS
                    && !note.app.is_empty()
                    && !self.missed_apps.contains(&note.app)
                {
                    self.missed_apps.push(note.app.clone());
                }
            }
            let id = note.id;
            let unheard = !quiet && !note.media;
            // A toast from an app that already shows one piles on it.
            let pile = (!quiet && (critical || !self.held))
                .then(|| {
                    self.entries.iter().position(|e| {
                        matches!(e.state, State::Shown { .. })
                            && !e.note.media
                            && !note.media
                            && e.note.urgency == note.urgency
                            && Self::same_app(&e.note, &note)
                    })
                })
                .flatten();
            self.entries.insert(
                0,
                Entry {
                    note,
                    state,
                    under: None,
                    unheard,
                },
            );
            if let Some(old) = pile {
                let old = old + 1;
                let old_id = self.entries[old].note.id;
                self.hide(old);
                for e in &mut self.entries {
                    if e.under == Some(old_id) || e.note.id == old_id {
                        e.under = Some(id);
                    }
                }
            } else if !quiet && (critical || !self.held) {
                self.make_room();
            }
            if self.entries.len() > KEPT
                && let Some(old) = self
                    .entries
                    .iter()
                    .rposition(|e| !matches!(e.state, State::Shown { .. }))
            {
                let id = self.entries.remove(old).note.id;
                self.signals.push(Signal::Closed(id, Reason::Expired));
                self.forget.push(id);
            }
        }
        self.fill(now);
    }

    /// A new toast comes: with three on the screen the oldest that is not critical goes
    /// to the list (owner, 2026-12-20: "a fourth sends the oldest to the list").
    fn make_room(&mut self) {
        if self.shown().len() < SHOWN {
            return;
        }
        if let Some(i) = self.entries.iter().rposition(|e| {
            matches!(e.state, State::Shown { .. }) && e.note.urgency != Urgency::Critical
        }) {
            self.hide(i);
        }
    }

    /// Shows waiting notifications, oldest first, while there is room (while held,
    /// critical ones only).
    fn fill(&mut self, now: Duration) {
        while self.shown().len() < SHOWN {
            let held = self.held;
            let Some(entry) = self.entries.iter_mut().rev().find(|e| {
                e.state == State::Waiting && (!held || e.note.urgency == Urgency::Critical)
            }) else {
                break;
            };
            entry.state = State::Shown {
                deadline: entry.note.timeout.map(|t| now + t),
                hovered: false,
            };
            self.changes.push(Change::Shown(entry.note.id));
            if std::mem::take(&mut entry.unheard) {
                self.chimes.push(entry.note.id);
            }
        }
    }

    fn hide(&mut self, i: usize) {
        let entry = &mut self.entries[i];
        if matches!(entry.state, State::Shown { .. }) {
            self.changes.push(Change::Hidden(entry.note.id));
        }
        entry.state = State::Kept;
        entry.unheard = false;
    }

    fn remove(&mut self, i: usize, reason: Reason) {
        self.revision += 1;
        self.hide(i);
        let id = self.entries.remove(i).note.id;
        for e in &mut self.entries {
            if e.under == Some(id) {
                e.under = None;
            }
        }
        self.signals.push(Signal::Closed(id, reason));
        self.forget.push(id);
    }

    /// Banners whose time is up go (transient ones close).
    pub fn tick(&mut self, now: Duration) {
        let due: Vec<u32> = self
            .entries
            .iter()
            .filter(|e| {
                matches!(e.state, State::Shown { deadline: Some(d), hovered: false } if d <= now)
            })
            .map(|e| e.note.id)
            .collect();
        for id in due {
            let Some(i) = self.index(id) else { continue };
            if self.entries[i].note.transient {
                self.remove(i, Reason::Expired);
            } else {
                self.hide(i);
            }
        }
        self.fill(now);
    }

    /// When the next banner's time is up.
    pub fn next_deadline(&self) -> Option<Duration> {
        self.entries
            .iter()
            .filter_map(|e| match e.state {
                State::Shown {
                    deadline,
                    hovered: false,
                } => deadline,
                _ => None,
            })
            .min()
    }

    /// The pointer is over a banner (its time stops) or left it (its full time again).
    pub fn hover(&mut self, id: u32, on: bool, now: Duration) {
        let Some(i) = self.index(id) else { return };
        let entry = &mut self.entries[i];
        let timeout = entry.note.timeout;
        if let State::Shown { deadline, hovered } = &mut entry.state
            && *hovered != on
        {
            *hovered = on;
            if !on {
                *deadline = timeout.map(|t| now + t);
            }
        }
    }

    /// The user closed it.
    pub fn dismiss(&mut self, id: u32, now: Duration) {
        if let Some(i) = self.index(id) {
            self.remove(i, Reason::Dismissed);
            self.fill(now);
        }
    }

    /// It says what is already shown (a player's own song toast).
    pub fn expire(&mut self, id: u32, now: Duration) {
        if let Some(i) = self.index(id) {
            self.remove(i, Reason::Expired);
            self.fill(now);
        }
    }

    /// Every note held, shown or not.
    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.entries.iter().map(|e| &e.note)
    }

    /// The app closed it (CloseNotification).
    pub fn close(&mut self, id: u32, now: Duration) {
        if let Some(i) = self.index(id) {
            self.remove(i, Reason::Closed);
            self.fill(now);
        }
    }

    /// The user pressed an action: the banner goes at once; `invoked` follows when
    /// the activation token arrives.
    pub fn press(&mut self, id: u32, now: Duration) {
        if let Some(i) = self.index(id) {
            self.hide(i);
            self.fill(now);
        }
    }

    /// Sends the action (with its token) and closes the notification unless it is
    /// resident.
    pub fn invoked(&mut self, id: u32, key: String, token: String) {
        let Some(i) = self.index(id) else { return };
        self.signals.push(Signal::Action { id, key, token });
        if !self.entries[i].note.resident {
            self.remove(i, Reason::Dismissed);
        }
    }

    pub fn dnd(&self) -> bool {
        self.dnd
    }

    /// The user sent a reply: NotificationReplied, then the toast closes (reason 2).
    pub fn replied(&mut self, id: u32, text: &str, now: Duration) {
        let Some(i) = self.index(id) else { return };
        let mut end = text.len().min(REPLY_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.signals.push(Signal::Replied {
            id,
            text: text[..end].to_owned(),
        });
        self.remove(i, Reason::Dismissed);
        self.fill(now);
    }

    /// Holds a toast's time while the user writes a reply (as the pointer does).
    pub fn pin(&mut self, id: u32, on: bool, now: Duration) {
        self.hover(id, on, now);
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// A full-screen window shows on the toasts' display (on) or no longer (off). On:
    /// toasts that are not critical go back to waiting, their time stopped; critical
    /// ones are shown again (the shell puts them over the full-screen window). Off: the
    /// newest three waiting show, older waiting ones go to the list.
    pub fn set_hold(&mut self, on: bool, now: Duration) {
        if self.held == on {
            return;
        }
        self.held = on;
        // Every toast leaves the screen: critical ones come back at once on the other
        // layer (the shell makes their surfaces again), the rest wait.
        let shown = self.shown();
        for id in shown {
            if let Some(i) = self.index(id) {
                self.changes.push(Change::Hidden(id));
                self.entries[i].state = State::Waiting;
            }
        }
        if !on {
            let mut seen = 0;
            for entry in &mut self.entries {
                if entry.state == State::Waiting {
                    seen += 1;
                    if seen > SHOWN {
                        entry.state = State::Kept;
                        entry.unheard = false;
                    }
                }
            }
        }
        self.fill(now);
    }

    /// Do not disturb: on hides every banner that is not critical (they are kept);
    /// off shows nothing again.
    pub fn set_dnd(&mut self, on: bool, now: Duration) {
        let was = self.dnd;
        self.dnd = on;
        if !on {
            if was && self.missed > 0 {
                self.summary = Some(Summary {
                    count: self.missed,
                    apps: std::mem::take(&mut self.missed_apps),
                });
            }
            self.missed = 0;
            self.missed_apps.clear();
            return;
        }
        if !was {
            self.missed = 0;
            self.missed_apps.clear();
        }
        let quiet: Vec<u32> = self
            .entries
            .iter()
            .filter(|e| e.state != State::Kept && e.note.urgency != Urgency::Critical)
            .map(|e| e.note.id)
            .collect();
        for id in quiet {
            let Some(i) = self.index(id) else { continue };
            if self.entries[i].note.transient {
                self.remove(i, Reason::Expired);
            } else {
                self.hide(i);
            }
        }
        self.fill(now);
    }
}

#[cfg(test)]
mod tests;
