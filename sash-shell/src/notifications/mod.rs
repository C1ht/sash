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

use sash_text::ClientText;
use sash_ui::icon::IconName;
use zbus::zvariant::OwnedValue;

/// A banner's time when the app leaves it to the server (expire -1).
pub const TIMEOUT: Duration = Duration::from_secs(5);
/// Banners shown at once; the rest wait their turn.
pub const SHOWN: usize = 3;
/// Notifications kept (the list, B4b); the oldest is dropped.
pub const KEPT: usize = 89;
/// Notifications shown per second per sender; more are answered, not shown.
pub const PER_SECOND: usize = 13;
/// Action buttons on a banner (an app's default action counts as one, "Open").
pub const ACTIONS: usize = 3;
/// The largest image-data side accepted (pixels).
pub const IMAGE_SIDE: i32 = 1024;
/// image-data is kept at most this large (pixels per side; the banner's 21 px icon
/// up to scale 4): 89 kept notes hold at most 89 x 89 x 89 x 4 bytes of pictures.
pub const IMAGE_KEPT: u32 = 89;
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
    pub body: ClientText,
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
    /// The note for `request` with `id`, arrived at `arrived`.
    pub fn new(id: u32, request: Request, arrived: i64) -> Self {
        let hints = &request.hints;
        let urgency = match hint::<u8>(hints, "urgency") {
            Some(0) => Urgency::Low,
            Some(2) => Urgency::Critical,
            _ => Urgency::Normal,
        };
        let mut default_action = false;
        let mut actions = Vec::new();
        for [key, label] in request.actions.as_chunks::<2>().0 {
            if key == "default" {
                default_action = true;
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
            (Urgency::Critical, _) | (_, 0) => None,
            (_, ms) if ms < 0 => Some(TIMEOUT),
            (_, ms) => Some(Duration::from_millis(ms as u64)),
        };
        Self {
            id,
            app: ClientText::from(request.app_name.as_str()),
            summary: ClientText::from(request.summary.as_str()),
            body: ClientText::from(request.body.as_str()),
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
}

impl std::fmt::Debug for Signal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Signal::Closed(id, reason) => write!(f, "Closed({id}, {reason:?})"),
            Signal::Action { id, .. } => write!(f, "Action({id})"),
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
}

/// The notifications and their banners, on the UI thread; time comes from outside
/// (fake time in tests). Every call queues its changes and signals for `take`.
#[derive(Default)]
pub struct Center {
    /// Newest first, at most KEPT.
    entries: Vec<Entry>,
    dnd: bool,
    changes: Vec<Change>,
    signals: Vec<Signal>,
    /// Ids no longer live (the server forgets them).
    forget: Vec<u32>,
    /// Counts every change to the list (a note added, replaced or removed).
    revision: u64,
}

/// What a `Center` call changed.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub changes: Vec<Change>,
    pub signals: Vec<Signal>,
    pub forget: Vec<u32>,
}

impl Center {
    pub fn take(&mut self) -> Outcome {
        Outcome {
            changes: std::mem::take(&mut self.changes),
            signals: std::mem::take(&mut self.signals),
            forget: std::mem::take(&mut self.forget),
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
        self.entries.iter().map(|e| &e.note)
    }

    /// Changes when the list does (not when a banner's time runs or stops).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Clear all: every notification is dismissed (reason 2), banners included.
    pub fn clear(&mut self, now: Duration) {
        while !self.entries.is_empty() {
            self.remove(0, Reason::Dismissed);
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
                State::Waiting if rule == Rule::Panel => entry.state = State::Kept,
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
            self.entries.insert(0, Entry { note, state });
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

    /// Shows waiting notifications, oldest first, while there is room.
    fn fill(&mut self, now: Duration) {
        while self.shown().len() < SHOWN {
            let Some(entry) = self
                .entries
                .iter_mut()
                .rev()
                .find(|e| e.state == State::Waiting)
            else {
                break;
            };
            entry.state = State::Shown {
                deadline: entry.note.timeout.map(|t| now + t),
                hovered: false,
            };
            self.changes.push(Change::Shown(entry.note.id));
        }
    }

    fn hide(&mut self, i: usize) {
        let entry = &mut self.entries[i];
        if matches!(entry.state, State::Shown { .. }) {
            self.changes.push(Change::Hidden(entry.note.id));
        }
        entry.state = State::Kept;
    }

    fn remove(&mut self, i: usize, reason: Reason) {
        self.revision += 1;
        self.hide(i);
        let id = self.entries.remove(i).note.id;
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

    /// Do not disturb: on hides every banner that is not critical (they are kept);
    /// off shows nothing again.
    pub fn set_dnd(&mut self, on: bool, now: Duration) {
        self.dnd = on;
        if !on {
            return;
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
