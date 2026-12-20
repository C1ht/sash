// SPDX-License-Identifier: Apache-2.0

//! Video (owner, 2026-12-15 and 2026-12-20; CLAUDE.md "Gallery", mockup 25's video
//! view): playback through GStreamer (the gstreamer-rs crates; the GStreamer libraries
//! are LGPL), from a local file only.
//!
//! One `playbin` per open video, given a `file://` URI made from the absolute path and
//! nothing else: no subtitle URI, and the adaptive (network) demuxers are never
//! plugged (their rank is taken away in this process, and an element of that kind or
//! any source but `filesrc` that turns up anyway stops the video). Frames go to an
//! appsink as RGBA at about the size they are shown (GStreamer scales them), one at a
//! time: the newest wins and a late one is dropped (`Latest`), so at most three frames
//! exist at once (being made, waiting, shown). Audio goes to autoaudiosink. The bus is
//! read on a thread that wakes the app's loop; frames wake it too, so the window is
//! drawn only while something plays (paused: nothing).
//!
//! File names, paths, metadata and frames are the user's data: never logged. GStreamer's
//! own log output is switched off (its default log function removed, GLib's messages
//! dropped) and GST_DEBUG is never set; its error messages can carry the path, so they
//! are only told apart by their kind, never printed.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;

use crate::{
    picture::Image,
    subtitles::{self, Cue},
};

/// Left and Right move this far (PROPOSAL).
pub const SEEK_STEP: Duration = Duration::from_secs(5);
/// The seek bar's stops (a thousandth of the length each).
pub const SEEK_STOPS: u16 = 1001;
/// The volume slider's stops: 0 to 100% in steps of 5.
pub const VOLUME_STOPS: u16 = 21;
/// A frame larger than this on either side is dropped (the stage is never wider).
const MAX_SIDE: u32 = 8192;
/// How long finding a video's length may take before it is given up.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// Length requests waiting at most (the oldest are dropped: scrolled past).
const PROBE_QUEUE: usize = 256;
/// Videos whose length is looked for at most in one run (PROPOSAL).
const PROBE_CAP: usize = 4096;
/// The bus thread looks at its stop flag this often.
const BUS_POLL: Duration = Duration::from_millis(100);

// ---- Pure parts ----------------------------------------------------------------------

/// "0:40", "12:05", "1:02:03" (whole seconds, rounded down).
pub fn time_text(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, sec) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m}:{sec:02}")
    }
}

/// The seek bar's stop for `position` of `duration`.
pub fn stop_of(position: Duration, duration: Option<Duration>) -> u16 {
    let Some(d) = duration.filter(|d| !d.is_zero()) else {
        return 0;
    };
    let k = (position.as_secs_f64() / d.as_secs_f64()).clamp(0.0, 1.0);
    (k * f64::from(SEEK_STOPS - 1)).round() as u16
}

/// The position a seek bar stop stands for.
pub fn position_of(stop: u16, duration: Option<Duration>) -> Duration {
    let Some(d) = duration else {
        return Duration::ZERO;
    };
    let k = f64::from(stop.min(SEEK_STOPS - 1)) / f64::from(SEEK_STOPS - 1);
    Duration::from_secs_f64(d.as_secs_f64() * k)
}

/// `position` moved by `forward` or back by `step`, kept within the video.
pub fn stepped(
    position: Duration,
    step: Duration,
    forward: bool,
    duration: Option<Duration>,
) -> Duration {
    let to = if forward {
        position.saturating_add(step)
    } else {
        position.saturating_sub(step)
    };
    match duration {
        Some(d) => to.min(d),
        None => to,
    }
}

/// Why a video does not play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No decoder for its format, or not a format GStreamer knows.
    Format,
    /// Anything else (the file could not be read, no GStreamer, a source that is not
    /// the file).
    Failed,
}

impl Trouble {
    /// What the viewer says (PROPOSAL).
    pub fn text(self) -> &'static str {
        match self {
            Trouble::Format => "This video\u{2019}s format can\u{2019}t be played",
            Trouble::Failed => "This video couldn\u{2019}t be played",
        }
    }
}

/// The video controls' state (docs/design.md, "GALLERY", Video).
#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    pub playing: bool,
    pub position: Duration,
    pub duration: Option<Duration>,
    /// 0 to 100 in steps of 5.
    pub volume: u8,
    pub muted: bool,
    /// It played to the end (Play starts it again).
    pub ended: bool,
    pub trouble: Option<Trouble>,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            playing: false,
            position: Duration::ZERO,
            duration: None,
            volume: 100,
            muted: false,
            ended: false,
            trouble: None,
        }
    }
}

impl Controls {
    pub fn elapsed_text(&self) -> String {
        time_text(self.position)
    }

    /// The length, or "--:--" while it is not known.
    pub fn total_text(&self) -> String {
        self.duration.map_or_else(|| "-:--".to_owned(), time_text)
    }

    pub fn stop(&self) -> u16 {
        stop_of(self.position, self.duration)
    }

    /// The seek bar's value as read out: "0:40 of 1:36".
    pub fn value_text(&self) -> String {
        format!("{} of {}", self.elapsed_text(), self.total_text())
    }

    pub fn volume_stop(&self) -> u16 {
        u16::from(self.volume / 5)
    }

    pub fn set_volume_stop(&mut self, stop: u16) {
        self.volume = (stop.min(VOLUME_STOPS - 1) * 5) as u8;
    }

    /// The volume GStreamer is given: the cube of the share (a slider that sounds
    /// even; PROPOSAL), 0 while muted is left to `muted`.
    pub fn linear_volume(&self) -> f64 {
        let k = f64::from(self.volume.min(100)) / 100.0;
        k * k * k
    }

    /// Where a seek to `to` lands (within the video), and the state after it.
    pub fn seek(&mut self, to: Duration) -> Duration {
        let to = match self.duration {
            Some(d) => to.min(d),
            None => to,
        };
        self.position = to;
        if self.duration.is_some_and(|d| to < d) {
            self.ended = false;
        }
        to
    }

    /// Play or pause; from the end, Play starts again from the start (returns true
    /// when it must seek there first).
    pub fn toggle(&mut self) -> bool {
        if self.playing {
            self.playing = false;
            return false;
        }
        self.playing = true;
        if self.ended {
            self.ended = false;
            self.position = Duration::ZERO;
            return true;
        }
        false
    }

    /// It played to the end.
    pub fn end(&mut self) {
        self.playing = false;
        self.ended = true;
        if let Some(d) = self.duration {
            self.position = d;
        }
    }

    pub fn playable(&self) -> bool {
        self.trouble.is_none()
    }
}

/// A slot for the newest of something made on another thread: putting replaces what
/// waits (counted as dropped), taking empties it. Never more than one waits.
pub struct Latest<T> {
    slot: Mutex<Option<T>>,
    dropped: AtomicU64,
}

impl<T> Default for Latest<T> {
    fn default() -> Self {
        Self {
            slot: Mutex::new(None),
            dropped: AtomicU64::new(0),
        }
    }
}

impl<T> Latest<T> {
    /// Puts `value`; true when one was waiting (it is dropped).
    pub fn put(&self, value: T) -> bool {
        let old = self
            .slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(value);
        if old.is_some() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    pub fn take(&self) -> Option<T> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// How many were replaced before they were taken.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// A decoded frame: premultiplied RGBA (opaque), rows packed, with the video's own
/// display size (its proportions: what the stage fits).
#[derive(Clone)]
pub struct Frame {
    pub image: Image,
    pub natural: (u32, u32),
}

impl Frame {
    /// A frame from pixels (tests: a deterministic picture).
    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        Self {
            image: Image {
                pixels,
                width,
                height,
            },
            natural: (width, height),
        }
    }
}

/// One audio or subtitle stream of a video. The language and title come from the
/// stream's tags: client text, never logged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    /// The language's English name ("English"), or its code upper case.
    pub language: Option<String>,
    pub title: Option<String>,
    /// "AAC", "Opus", "SubRip" (GStreamer's description).
    pub codec: Option<String>,
    pub channels: Option<u32>,
    /// Hz.
    pub rate: Option<u32>,
    /// Forced subtitles: its title says "forced" (GStreamer gives no forced flag);
    /// shown when the video opens unless turned off (PROPOSAL).
    pub forced: bool,
    /// The language code as the stream gives it ("en"), for the audio chip.
    pub code: Option<String>,
}

impl Track {
    /// What the picker and the details pane call it: its title, else its language,
    /// else "Track N" (`n` from 1).
    pub fn name(&self, n: usize) -> String {
        match (&self.title, &self.language) {
            (Some(t), Some(l)) if !t.eq_ignore_ascii_case(l) => format!("{t} ({l})"),
            (Some(t), _) => t.clone(),
            (None, Some(l)) => l.clone(),
            (None, None) => format!("Track {n}"),
        }
    }

    /// "AAC, stereo, 48 kHz" (what is known).
    pub fn detail(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(c) = &self.codec {
            parts.push(c.clone());
        }
        if let Some(ch) = self.channels {
            parts.push(channels_text(ch));
        }
        if let Some(r) = self.rate {
            parts.push(rate_text(r));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// The audio chip's text: the language code upper case ("EN"), else "A" and the
    /// track's number (PROPOSAL).
    pub fn chip(&self, n: usize) -> String {
        self.code
            .as_deref()
            .map(|c| c.split(['-', '_']).next().unwrap_or(c))
            .filter(|c| (2..=3).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphabetic()))
            .map(|c| c.to_ascii_uppercase())
            .unwrap_or_else(|| format!("A{n}"))
    }
}

/// "mono", "stereo", "5.1", "8 channels".
pub fn channels_text(n: u32) -> String {
    match n {
        1 => "mono".to_owned(),
        2 => "stereo".to_owned(),
        6 => "5.1".to_owned(),
        8 => "7.1".to_owned(),
        n => format!("{n} channels"),
    }
}

/// "48 kHz", "44.1 kHz".
pub fn rate_text(hz: u32) -> String {
    if hz.is_multiple_of(1000) {
        format!("{} kHz", hz / 1000)
    } else {
        format!("{:.1} kHz", f64::from(hz) / 1000.0)
    }
}

/// "30 fps", "29.97 fps".
pub fn frame_rate_text(numer: i32, denom: i32) -> Option<String> {
    if numer <= 0 || denom <= 0 {
        return None;
    }
    let fps = f64::from(numer) / f64::from(denom);
    if fps > 1000.0 {
        return None;
    }
    Some(if (fps - fps.round()).abs() < 0.005 {
        format!("{} fps", fps.round() as i64)
    } else {
        format!("{:.2} fps", fps)
    })
}

/// "8.2 Mb/s", "640 kb/s".
pub fn bitrate_text(bits_per_second: u64) -> String {
    if bits_per_second >= 1_000_000 {
        format!("{:.1} Mb/s", bits_per_second as f64 / 1e6)
    } else {
        format!("{} kb/s", (bits_per_second as f64 / 1e3).round() as u64)
    }
}

/// What a video holds, for the details pane and the pickers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// The display size (after the pixel aspect ratio).
    pub size: Option<(u32, u32)>,
    /// The frame rate as a fraction.
    pub frame_rate: Option<(i32, i32)>,
    pub codec: Option<String>,
    pub container: Option<String>,
    /// The stream's bit rate as tagged, in bits a second.
    pub bitrate: Option<u64>,
    pub audio: Vec<Track>,
    pub text: Vec<Track>,
}

/// What reading a video ahead of showing it gave: its length, what it holds, and a
/// thumbnail (a frame about a tenth in, at most `thumbs::THUMB_SIDE` a side).
#[derive(Clone, Default)]
pub struct Probe {
    pub length: Option<Duration>,
    pub info: Option<Info>,
    pub thumb: Option<Image>,
}

// ---- GStreamer -----------------------------------------------------------------------

/// Starts GStreamer once for the process, quietly: its own log output and GLib's
/// messages go nowhere, and the adaptive demuxers (which fetch from the network) can
/// never be plugged. False when GStreamer cannot start.
pub fn init() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        // Before init, so nothing it says while scanning plugins reaches stderr.
        gst::glib::log_set_default_handler(|_, _, _| {});
        gst::log::remove_default_log_function();
        if gst::init().is_err() {
            return false;
        }
        gst::log::remove_default_log_function();
        for factory in gst::ElementFactory::factories_with_type(
            gst::ElementFactoryType::DEMUXER,
            gst::Rank::NONE,
        ) {
            if is_network_kind(&factory) {
                factory.set_rank(gst::Rank::NONE);
            }
        }
        true
    })
}

/// An adaptive (streaming) demuxer, or a source that reads anything but a file.
fn is_network_kind(factory: &gst::ElementFactory) -> bool {
    factory.klass().contains("Adaptive")
        || (factory.uri_type() == gst::URIType::Src && factory.name() != "filesrc")
}

/// Stops a pipeline that grew an element reading from anywhere but the file; `refused`
/// says so.
fn guard(playbin: &gst::Element, refused: Arc<AtomicBool>, on_refuse: Arc<dyn Fn() + Send + Sync>) {
    let Some(bin) = playbin.downcast_ref::<gst::Bin>() else {
        return;
    };
    bin.connect_deep_element_added(move |pipeline, _, element| {
        if element.factory().is_some_and(|f| is_network_kind(&f))
            && !refused.swap(true, Ordering::SeqCst)
        {
            pipeline.call_async(|p| {
                let _ = p.set_state(gst::State::Null);
            });
            on_refuse();
        }
    });
}

/// A `file://` URI for an absolute path (nothing else is ever played).
fn file_uri(path: &Path) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    gst::glib::filename_to_uri(path, None)
        .ok()
        .map(|u| u.to_string())
        .filter(|u| u.starts_with("file:///"))
}

/// What the bus said, for the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The first frame is ready (or a seek finished): the length may be known now.
    Ready,
    Playing,
    Paused,
    Ended,
    Trouble(Trouble),
}

/// Where audio goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audio {
    /// autoaudiosink: the speakers.
    Speakers,
    /// Nowhere (tests).
    Silent,
}

/// What wakes the app: a frame or a note arrived.
pub type Wake = Arc<dyn Fn(Woke) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Woke {
    Frame,
    Note,
    /// A subtitle cue arrived from the video's own stream.
    Cue,
}

/// One video being played.
pub struct Player {
    playbin: gst::Element,
    filter: gst::Element,
    latest: Arc<Latest<Frame>>,
    notes: mpsc::Receiver<Note>,
    stop: Arc<AtomicBool>,
    /// The frame size asked of GStreamer (0 x 0: the video's own).
    fitted: (u32, u32),
    /// Cues of the chosen subtitle stream that arrived (`subtitles::MAX_LIVE`).
    cues: Arc<Mutex<Vec<Cue>>>,
    /// The audio and subtitle streams asked for (-1: no subtitles) until playbin
    /// takes them: it refuses a switch while paused or just after starting, so the
    /// choice is set again whenever the app looks (`notes`, `audio_track`).
    wanted_audio: Cell<Option<i32>>,
    wanted_text: Cell<Option<i32>>,
    /// A subtitle stream was turned on: once playbin takes it, the video goes back
    /// to where it is so the cue showing now is sent again (as other players do).
    resend: Cell<bool>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.playbin.set_state(gst::State::Null);
    }
}

fn caps_for(size: (u32, u32)) -> gst::Caps {
    let mut b = gst::Caps::builder("video/x-raw")
        .field("format", "RGBA")
        .field("pixel-aspect-ratio", gst::Fraction::new(1, 1));
    if size.0 > 0 && size.1 > 0 {
        b = b
            .field("width", size.0 as i32)
            .field("height", size.1 as i32);
    }
    b.build()
}

/// The display size of what `pad` carries (its pixels stretched by their aspect).
fn natural_size(pad: &gst::Pad) -> Option<(u32, u32)> {
    let caps = pad.current_caps()?;
    let info = gst_video::VideoInfo::from_caps(&caps).ok()?;
    let par = info.par();
    let (n, d) = (par.numer().max(1) as u64, par.denom().max(1) as u64);
    let w = (u64::from(info.width()) * n / d).max(1);
    Some((w.min(u64::from(u32::MAX)) as u32, info.height().max(1)))
}

/// Copies a sample's picture into a packed frame.
fn frame_of(sample: &gst::Sample, natural: Option<(u32, u32)>) -> Option<Frame> {
    let caps = sample.caps()?;
    let info = gst_video::VideoInfo::from_caps(caps).ok()?;
    let (w, h) = (info.width(), info.height());
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let buffer = sample.buffer()?;
    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).ok()?;
    let stride = usize::try_from(*frame.plane_stride().first()?).ok()?;
    let data = frame.plane_data(0).ok()?;
    let row = w as usize * 4;
    if stride < row || data.len() < stride * (h as usize - 1) + row {
        return None;
    }
    let mut pixels = Vec::with_capacity(row * h as usize);
    for y in 0..h as usize {
        pixels.extend_from_slice(&data[y * stride..y * stride + row]);
    }
    Some(Frame {
        image: Image {
            pixels,
            width: w,
            height: h,
        },
        natural: natural.unwrap_or((w, h)),
    })
}

/// What a bus message means for the app (None: nothing).
fn note_of(message: &gst::Message, pipeline: &gst::Object) -> Option<Note> {
    use gst::MessageView;
    match message.view() {
        MessageView::Eos(_) => Some(Note::Ended),
        MessageView::Error(e) => {
            let err = e.error();
            let format = err.matches(gst::StreamError::CodecNotFound)
                || err.matches(gst::StreamError::TypeNotFound)
                || err.matches(gst::StreamError::WrongType)
                || err.matches(gst::StreamError::Format)
                || err.matches(gst::StreamError::Demux)
                || err.matches(gst::StreamError::Decode)
                || err.matches(gst::CoreError::MissingPlugin);
            // The message and its debug text are never looked at (they can carry the
            // path).
            Some(Note::Trouble(if format {
                Trouble::Format
            } else {
                Trouble::Failed
            }))
        }
        MessageView::Element(e) if e.structure().is_some_and(|s| s.name() == "missing-plugin") => {
            Some(Note::Trouble(Trouble::Format))
        }
        MessageView::AsyncDone(_) => Some(Note::Ready),
        MessageView::StateChanged(s) if message.src() == Some(pipeline) => match s.current() {
            gst::State::Playing => Some(Note::Playing),
            gst::State::Paused if s.old() == gst::State::Playing => Some(Note::Paused),
            _ => None,
        },
        _ => None,
    }
}

fn element(name: &str) -> Option<gst::Element> {
    gst::ElementFactory::make(name).build().ok()
}

impl Player {
    /// Opens `path` (absolute, a local file) paused on its first frame; `wake` is
    /// called from GStreamer's threads when a frame or a note arrives.
    pub fn open(path: &Path, audio: Audio, wake: Wake) -> Result<Player, Trouble> {
        if !init() {
            return Err(Trouble::Failed);
        }
        let uri = file_uri(path).ok_or(Trouble::Failed)?;
        // Video, audio and the video's own subtitle streams (to an appsink: Gallery
        // draws the cues itself; no subtitle URI), and no conversion of playbin's own
        // (native-video), so the chain below sees the video at its own size.
        let playbin = gst::ElementFactory::make("playbin")
            .property("uri", uri.as_str())
            .property_from_str("flags", "video+audio+text+soft-volume+native-video")
            .build()
            .map_err(|_| Trouble::Failed)?;
        let cues = Arc::new(Mutex::new(Vec::new()));
        let text_sink = gst_app::AppSink::builder()
            .caps(&gst::Caps::new_empty_simple("text/x-raw"))
            .sync(false)
            .async_(false)
            .build();
        {
            let cues = cues.clone();
            let wake = wake.clone();
            text_sink.set_callbacks(
                gst_app::AppSinkCallbacks::builder()
                    .new_sample(move |s| {
                        let sample = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                        if let Some(cue) = cue_of(&sample) {
                            subtitles::keep(
                                &mut cues.lock().unwrap_or_else(|e| e.into_inner()),
                                cue,
                            );
                            wake(Woke::Cue);
                        }
                        Ok(gst::FlowSuccess::Ok)
                    })
                    .build(),
            );
        }
        playbin.set_property("text-sink", &text_sink);
        // The video chain: converted, turned as the file says (a phone's), scaled to
        // what the capsfilter asks, then one frame at a time to the app.
        let bin = gst::Bin::new();
        let convert = element("videoconvert").ok_or(Trouble::Failed)?;
        let flip = element("videoflip");
        if let Some(f) = &flip {
            f.set_property_from_str("video-direction", "auto");
        }
        let scale = element("videoscale").ok_or(Trouble::Failed)?;
        let filter = gst::ElementFactory::make("capsfilter")
            .property("caps", caps_for((0, 0)))
            .build()
            .map_err(|_| Trouble::Failed)?;
        let sink = gst_app::AppSink::builder()
            .caps(&caps_for((0, 0)))
            .max_buffers(1)
            .drop(true)
            .sync(true)
            .qos(true)
            .build();
        let mut chain = vec![convert.clone()];
        chain.extend(flip.clone());
        chain.push(scale);
        chain.push(filter.clone());
        chain.push(sink.clone().upcast());
        bin.add_many(&chain).map_err(|_| Trouble::Failed)?;
        gst::Element::link_many(&chain).map_err(|_| Trouble::Failed)?;
        let pad = convert.static_pad("sink").ok_or(Trouble::Failed)?;
        let ghost = gst::GhostPad::with_target(&pad).map_err(|_| Trouble::Failed)?;
        bin.add_pad(&ghost).map_err(|_| Trouble::Failed)?;
        playbin.set_property("video-sink", &bin);
        let audio_sink = match audio {
            Audio::Speakers => element("autoaudiosink"),
            // In time with the clock, as speakers are (unsynced, the audio would run
            // to its end at once and a track switch would come too late).
            Audio::Silent => gst::ElementFactory::make("fakesink")
                .property("sync", true)
                .build()
                .ok(),
        };
        if let Some(a) = audio_sink {
            playbin.set_property("audio-sink", &a);
        }
        // The size before scaling: after the turn (or the conversion).
        let before_scale = flip
            .as_ref()
            .unwrap_or(&convert)
            .static_pad("src")
            .ok_or(Trouble::Failed)?;

        let latest = Arc::new(Latest::default());
        let on_frame = {
            let latest = latest.clone();
            let wake = wake.clone();
            move |sample: gst::Sample| {
                if let Some(frame) = frame_of(&sample, natural_size(&before_scale)) {
                    latest.put(frame);
                    wake(Woke::Frame);
                }
            }
        };
        let on_preroll = on_frame.clone();
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |s| {
                    let sample = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    on_frame(sample);
                    Ok(gst::FlowSuccess::Ok)
                })
                .new_preroll(move |s| {
                    let sample = s.pull_preroll().map_err(|_| gst::FlowError::Eos)?;
                    on_preroll(sample);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );

        let (send, notes) = mpsc::channel();
        let refused = Arc::new(AtomicBool::new(false));
        {
            let send = send.clone();
            let wake = wake.clone();
            guard(
                &playbin,
                refused,
                Arc::new(move || {
                    let _ = send.send(Note::Trouble(Trouble::Failed));
                    wake(Woke::Note);
                }),
            );
        }
        let stop = Arc::new(AtomicBool::new(false));
        let bus = playbin.bus().ok_or(Trouble::Failed)?;
        let pipeline: gst::Object = playbin.clone().upcast();
        {
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("gallery-video".into())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        let Some(message) = bus
                            .timed_pop(gst::ClockTime::from_nseconds(BUS_POLL.as_nanos() as u64))
                        else {
                            continue;
                        };
                        if let Some(note) = note_of(&message, &pipeline) {
                            if send.send(note).is_err() {
                                return;
                            }
                            wake(Woke::Note);
                        }
                    }
                })
                .map_err(|_| Trouble::Failed)?;
        }
        let player = Player {
            playbin,
            filter,
            latest,
            notes,
            stop,
            fitted: (0, 0),
            cues,
            wanted_audio: Cell::new(None),
            wanted_text: Cell::new(None),
            resend: Cell::new(false),
        };
        if player.playbin.set_state(gst::State::Paused).is_err() {
            return Err(Trouble::Failed);
        }
        Ok(player)
    }

    pub fn play(&self) {
        let _ = self.playbin.set_state(gst::State::Playing);
    }

    pub fn pause(&self) {
        let _ = self.playbin.set_state(gst::State::Paused);
    }

    /// Seeks to `to`: exactly (keys, a click), or to the nearest key frame (a drag,
    /// which is quicker).
    pub fn seek(&self, to: Duration, exact: bool) {
        let mut flags = gst::SeekFlags::FLUSH;
        flags |= if exact {
            gst::SeekFlags::ACCURATE
        } else {
            gst::SeekFlags::KEY_UNIT | gst::SeekFlags::SNAP_NEAREST
        };
        let to = gst::ClockTime::from_nseconds(to.as_nanos().min(u128::from(u64::MAX)) as u64);
        let _ = self.playbin.seek_simple(flags, to);
    }

    pub fn set_volume(&self, linear: f64) {
        self.playbin.set_property("volume", linear.clamp(0.0, 1.0));
    }

    pub fn set_muted(&self, muted: bool) {
        self.playbin.set_property("mute", muted);
    }

    pub fn position(&self) -> Option<Duration> {
        self.playbin
            .query_position::<gst::ClockTime>()
            .map(|t| Duration::from_nanos(t.nseconds()))
    }

    pub fn duration(&self) -> Option<Duration> {
        self.playbin
            .query_duration::<gst::ClockTime>()
            .map(|t| Duration::from_nanos(t.nseconds()))
            .filter(|d| !d.is_zero())
    }

    /// The newest frame, if one arrived since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        self.latest.take()
    }

    /// Frames replaced before they were shown (late ones).
    pub fn dropped_frames(&self) -> u64 {
        self.latest.dropped()
    }

    /// What the bus said since the last call.
    pub fn notes(&self) -> Vec<Note> {
        self.settle();
        self.notes.try_iter().collect()
    }

    /// Sets the streams asked for again until playbin has taken them.
    fn settle(&self) {
        if let Some(i) = self.wanted_audio.get() {
            if self.playbin.property::<i32>("current-audio") == i {
                self.wanted_audio.set(None);
            } else {
                self.playbin.set_property("current-audio", i);
            }
        }
        if let Some(i) = self.wanted_text.get() {
            if self.playbin.property::<i32>("current-text") == i {
                self.wanted_text.set(None);
                if self.resend.replace(false)
                    && let Some(at) = self.position()
                {
                    self.seek(at, true);
                }
            } else {
                self.playbin.set_property("current-text", i);
            }
        }
    }

    /// Asks GStreamer for frames of `size` device pixels (the video fitted in the
    /// stage); true when that changed.
    pub fn fit(&mut self, size: (u32, u32)) -> bool {
        let size = (size.0.clamp(1, MAX_SIDE), size.1.clamp(1, MAX_SIDE));
        if size == self.fitted {
            return false;
        }
        self.fitted = size;
        self.filter.set_property("caps", caps_for(size));
        true
    }

    /// What the video holds (known once it is ready).
    pub fn info(&self) -> Info {
        info_of(&self.playbin)
    }

    /// The audio stream playing (from 0).
    pub fn audio_track(&self) -> usize {
        self.settle();
        usize::try_from(self.playbin.property::<i32>("current-audio")).unwrap_or(0)
    }

    /// The audio stream asked for, taken or not yet (from 0).
    pub fn chosen_audio_track(&self) -> usize {
        match self.wanted_audio.get() {
            Some(i) => usize::try_from(i).unwrap_or(0),
            None => self.audio_track(),
        }
    }

    /// Plays audio stream `i` (from 0); nothing when there is no such stream.
    pub fn set_audio_track(&self, i: usize) {
        let n = self.playbin.property::<i32>("n-audio");
        if let Ok(i) = i32::try_from(i)
            && i < n
        {
            self.wanted_audio.set(Some(i));
            self.settle();
        }
    }

    /// Takes cues from the video's own subtitle stream `i` (None: none are kept). The
    /// cues gathered so far stay when it is the stream already playing.
    pub fn set_text_track(&self, i: Option<usize>) {
        let n = self.playbin.property::<i32>("n-text");
        let i = i.and_then(|i| i32::try_from(i).ok()).filter(|i| *i < n);
        let current = self.playbin.property::<i32>("current-text");
        let wanted = self.wanted_text.get();
        if i == Some(current) && wanted.is_none_or(|w| Some(w) == i) {
            // Already that stream (playbin picks the first by default): its cues stay.
            return;
        }
        self.cues.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.resend.set(i.is_some());
        self.wanted_text.set(Some(i.unwrap_or(-1)));
        self.settle();
    }

    /// The cues of the chosen stream that arrived (sorted).
    pub fn cues(&self) -> Vec<Cue> {
        self.cues.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// A subtitle sample as a cue, at its stream time.
fn cue_of(sample: &gst::Sample) -> Option<Cue> {
    let buffer = sample.buffer()?;
    let pts = buffer.pts()?;
    let at = sample
        .segment()
        .and_then(|s| s.downcast_ref::<gst::ClockTime>())
        .and_then(|s| s.to_stream_time(pts))
        .unwrap_or(pts);
    let map = buffer.map_readable().ok()?;
    subtitles::stream_cue(
        Duration::from_nanos(at.nseconds()),
        buffer
            .duration()
            .map(|d| Duration::from_nanos(d.nseconds())),
        map.as_slice(),
    )
}

/// A tag's text, as client text: control characters out, trimmed, at most 128 bytes.
fn tag_text(value: &str) -> Option<String> {
    let text: String = value
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The tags playbin collected for stream `i` of a kind ("video", "audio", "text").
fn tags_of(playbin: &gst::Element, kind: &str, i: i32) -> Option<gst::TagList> {
    playbin.emit_by_name::<Option<gst::TagList>>(&format!("get-{kind}-tags"), &[&i])
}

fn pad_of(playbin: &gst::Element, kind: &str, i: i32) -> Option<gst::Pad> {
    playbin.emit_by_name::<Option<gst::Pad>>(&format!("get-{kind}-pad"), &[&i])
}

fn track_of(playbin: &gst::Element, kind: &str, i: i32) -> Track {
    let mut t = Track::default();
    if let Some(tags) = tags_of(playbin, kind, i) {
        if let Some(code) = tags.get::<gst::tags::LanguageCode>() {
            t.code = tag_text(code.get());
            t.language = t.code.as_deref().and_then(subtitles::language_name);
        }
        if t.language.is_none()
            && let Some(name) = tags.get::<gst::tags::LanguageName>()
        {
            t.language = tag_text(name.get());
        }
        t.title = tags
            .get::<gst::tags::Title>()
            .and_then(|v| tag_text(v.get()));
        t.codec = if kind == "audio" {
            tags.get::<gst::tags::AudioCodec>()
        } else {
            tags.get::<gst::tags::SubtitleCodec>()
        }
        .and_then(|v| tag_text(v.get()));
    }
    if kind == "audio"
        && let Some(pad) = pad_of(playbin, kind, i)
        && let Some(caps) = pad.current_caps()
        && let Some(st) = caps.structure(0)
    {
        t.channels = st
            .get::<i32>("channels")
            .ok()
            .and_then(|c| u32::try_from(c).ok());
        t.rate = st
            .get::<i32>("rate")
            .ok()
            .and_then(|r| u32::try_from(r).ok());
    }
    t.forced = kind == "text"
        && t.title
            .as_deref()
            .is_some_and(|x| x.to_lowercase().contains("forced"));
    t
}

/// What a ready playbin holds.
fn info_of(playbin: &gst::Element) -> Info {
    let mut info = Info::default();
    let n = |name: &str| playbin.property::<i32>(name).clamp(0, 64);
    if n("n-video") > 0 {
        if let Some(tags) = tags_of(playbin, "video", 0) {
            info.codec = tags
                .get::<gst::tags::VideoCodec>()
                .and_then(|v| tag_text(v.get()));
            info.container = tags
                .get::<gst::tags::ContainerFormat>()
                .and_then(|v| tag_text(v.get()));
            info.bitrate = tags
                .get::<gst::tags::Bitrate>()
                .or_else(|| tags.get::<gst::tags::NominalBitrate>())
                .map(|v| u64::from(v.get()))
                .filter(|b| *b > 0);
        }
        if let Some(caps) = pad_of(playbin, "video", 0).and_then(|p| p.current_caps())
            && let Ok(v) = gst_video::VideoInfo::from_caps(&caps)
        {
            let par = v.par();
            let (pn, pd) = (par.numer().max(1) as u64, par.denom().max(1) as u64);
            let w = (u64::from(v.width()) * pn / pd).clamp(1, u64::from(u32::MAX)) as u32;
            info.size = Some((w, v.height().max(1)));
            let fps = v.fps();
            if fps.numer() > 0 && fps.denom() > 0 {
                info.frame_rate = Some((fps.numer(), fps.denom()));
            }
        }
    }
    for i in 0..n("n-audio") {
        info.audio.push(track_of(playbin, "audio", i));
        if info.container.is_none()
            && let Some(tags) = tags_of(playbin, "audio", i)
        {
            info.container = tags
                .get::<gst::tags::ContainerFormat>()
                .and_then(|v| tag_text(v.get()));
        }
    }
    for i in 0..n("n-text") {
        info.text.push(track_of(playbin, "text", i));
    }
    info
}

/// A video's length, read by prerolling it with nothing shown or heard; None when it
/// cannot be played or takes longer than `PROBE_TIMEOUT`.
pub fn probe_length(path: &Path) -> Option<Duration> {
    probe(path, false).length
}

/// The thumbnail's size for a video of `natural` size: within `THUMB_SIDE` a side.
fn thumb_size(natural: (u32, u32)) -> (u32, u32) {
    let side = crate::thumbs::THUMB_SIDE;
    let (w, h) = (natural.0.max(1), natural.1.max(1));
    let k = (f64::from(side) / f64::from(w.max(h))).min(1.0);
    (
        ((f64::from(w) * k).round() as u32).max(1),
        ((f64::from(h) * k).round() as u32).max(1),
    )
}

/// Reads a video with nothing shown or heard: its length, what it holds and, with
/// `thumb`, a frame about a tenth in at the thumbnail's size. Each wait is at most
/// `PROBE_TIMEOUT`; a video that cannot be played gives an empty probe.
pub fn probe(path: &Path, thumb: bool) -> Probe {
    let mut out = Probe::default();
    if !init() {
        return out;
    }
    let Some(uri) = file_uri(path) else {
        return out;
    };
    let wait = |bus: &gst::Bus| {
        bus.timed_pop_filtered(
            gst::ClockTime::from_nseconds(PROBE_TIMEOUT.as_nanos() as u64),
            &[gst::MessageType::AsyncDone, gst::MessageType::Error],
        )
        .is_some_and(|m| m.type_() == gst::MessageType::AsyncDone)
    };
    let quiet = |name: &str| {
        gst::ElementFactory::make(name)
            .property("sync", false)
            .build()
            .ok()
    };
    let (Some(audio), Some(text)) = (quiet("fakesink"), quiet("fakesink")) else {
        return out;
    };
    let Ok(playbin) = gst::ElementFactory::make("playbin")
        .property("uri", uri.as_str())
        .property_from_str("flags", "video+audio+text+native-video")
        .property("audio-sink", &audio)
        .property("text-sink", &text)
        .build()
    else {
        return out;
    };
    text.set_property("async", false);
    // The video chain: as the player's, to an appsink that keeps the prerolled frame.
    let chain = (|| {
        let bin = gst::Bin::new();
        let convert = element("videoconvert")?;
        let flip = element("videoflip");
        if let Some(f) = &flip {
            f.set_property_from_str("video-direction", "auto");
        }
        let scale = element("videoscale")?;
        let filter = gst::ElementFactory::make("capsfilter")
            .property("caps", caps_for((0, 0)))
            .build()
            .ok()?;
        let sink = gst_app::AppSink::builder()
            .caps(&caps_for((0, 0)))
            .max_buffers(1)
            .sync(false)
            .build();
        let mut chain = vec![convert.clone()];
        chain.extend(flip.clone());
        chain.push(scale);
        chain.push(filter.clone());
        chain.push(sink.clone().upcast());
        bin.add_many(&chain).ok()?;
        gst::Element::link_many(&chain).ok()?;
        let ghost = gst::GhostPad::with_target(&convert.static_pad("sink")?).ok()?;
        bin.add_pad(&ghost).ok()?;
        let before = flip.as_ref().unwrap_or(&convert).static_pad("src")?;
        Some((bin, filter, sink, before))
    })();
    let Some((bin, filter, sink, before)) = chain else {
        return out;
    };
    playbin.set_property("video-sink", &bin);
    let refused = Arc::new(AtomicBool::new(false));
    guard(&playbin, refused.clone(), Arc::new(|| {}));
    let Some(bus) = playbin.bus() else {
        return out;
    };
    if playbin.set_state(gst::State::Paused).is_ok()
        && wait(&bus)
        && !refused.load(Ordering::SeqCst)
    {
        out.length = playbin
            .query_duration::<gst::ClockTime>()
            .map(|t| Duration::from_nanos(t.nseconds()))
            .filter(|d| !d.is_zero());
        let info = info_of(&playbin);
        let natural = natural_size(&before).or(info.size);
        out.info = Some(info);
        if thumb && let Some(natural) = natural {
            // About a tenth in (the first frame is often black), at the thumbnail's
            // size; the seek renegotiates the scale.
            filter.set_property("caps", caps_for(thumb_size(natural)));
            let to = out.length.map_or(Duration::ZERO, |l| l / 10);
            let seeked = playbin
                .seek_simple(
                    gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT | gst::SeekFlags::SNAP_NEAREST,
                    gst::ClockTime::from_nseconds(to.as_nanos() as u64),
                )
                .is_ok()
                && wait(&bus);
            if seeked && !refused.load(Ordering::SeqCst) {
                out.thumb = sink
                    .try_pull_preroll(gst::ClockTime::from_mseconds(500))
                    .and_then(|s| frame_of(&s, None))
                    .map(|f| f.image)
                    .and_then(|image| {
                        let (w, h) = (image.width, image.height);
                        let side = crate::thumbs::THUMB_SIDE;
                        if w > side || h > side {
                            crate::picture::shrunk_to_fit(&image, (side, side))
                        } else {
                            Some(image)
                        }
                    });
            }
        }
    }
    let _ = playbin.set_state(gst::State::Null);
    out
}

// ---- Probes for the library ----------------------------------------------------------

/// A video and what reading it gave.
type Found = (PathBuf, Probe);

struct Queue {
    jobs: Mutex<Vec<PathBuf>>,
    ready: Condvar,
    stop: AtomicBool,
}

/// What is known of a video for the library: its length, what it holds.
#[derive(Clone, Default)]
struct Known {
    length: Option<Duration>,
    info: Option<Info>,
    /// A thumbnail came with it (read again when the picture cache let it go).
    thumbed: bool,
}

/// Videos read for the library's tiles and the details pane: on one thread, newest
/// request first, kept in memory for the run (never on disk). The thumbnails go to the
/// picture loader's memory cache (its budget), handed over by `drain`.
pub struct Probes {
    known: RefCell<HashMap<PathBuf, Known>>,
    asked: RefCell<HashSet<PathBuf>>,
    /// Thumbnails waiting for `drain`.
    waiting: RefCell<Vec<(PathBuf, Image)>>,
    worker: Option<(Arc<Queue>, mpsc::Receiver<Found>)>,
}

impl Drop for Probes {
    fn drop(&mut self) {
        if let Some((q, _)) = &self.worker {
            q.stop.store(true, Ordering::SeqCst);
            q.ready.notify_all();
        }
    }
}

impl Probes {
    /// Nothing is read (tests); `known` is what shows.
    pub fn fixed(known: HashMap<PathBuf, Probe>) -> Self {
        let mut waiting = Vec::new();
        let known = known
            .into_iter()
            .map(|(p, probe)| {
                if let Some(t) = probe.thumb {
                    waiting.push((p.clone(), t));
                }
                (
                    p,
                    Known {
                        length: probe.length,
                        info: probe.info,
                        thumbed: false,
                    },
                )
            })
            .collect();
        Self {
            known: RefCell::new(known),
            asked: RefCell::new(HashSet::new()),
            waiting: RefCell::new(waiting),
            worker: None,
        }
    }

    /// Lengths only, nothing read (tests).
    pub fn lengths(known: HashMap<PathBuf, Duration>) -> Self {
        Self::fixed(
            known
                .into_iter()
                .map(|(p, d)| {
                    (
                        p,
                        Probe {
                            length: Some(d),
                            ..Probe::default()
                        },
                    )
                })
                .collect(),
        )
    }

    /// Read on a thread; `wake` is called when something arrived.
    pub fn threaded(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let queue = Arc::new(Queue {
            jobs: Mutex::new(Vec::new()),
            ready: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let (send, done) = mpsc::channel();
        let q = queue.clone();
        let spawned = std::thread::Builder::new()
            .name("gallery-lengths".into())
            .spawn(move || {
                loop {
                    let job = {
                        let mut jobs = q.jobs.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if q.stop.load(Ordering::SeqCst) {
                                return;
                            }
                            if let Some(j) = jobs.pop() {
                                break j;
                            }
                            jobs = q.ready.wait(jobs).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    let found = probe(&job, true);
                    if send.send((job, found)).is_err() {
                        return;
                    }
                    wake();
                }
            });
        Self {
            known: RefCell::new(HashMap::new()),
            asked: RefCell::new(HashSet::new()),
            waiting: RefCell::new(Vec::new()),
            worker: spawned.is_ok().then_some((queue, done)),
        }
    }

    /// Asks for `path` to be read unless it is known or asked for.
    fn ask(&self, path: &Path) {
        if self.known.borrow().contains_key(path) {
            return;
        }
        self.queue(path);
    }

    /// A thumbnail the picture cache let go: the video is read again (only one that
    /// gave a thumbnail before, so one that gives none is never read over and over).
    pub fn rethumb(&self, path: &Path) {
        if self.known.borrow().get(path).is_some_and(|k| k.thumbed) {
            self.queue(path);
        }
    }

    fn queue(&self, path: &Path) {
        let Some((queue, _)) = &self.worker else {
            return;
        };
        let mut asked = self.asked.borrow_mut();
        if asked.contains(path) || asked.len() >= PROBE_CAP {
            return;
        }
        asked.insert(path.to_path_buf());
        let mut jobs = queue.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.push(path.to_path_buf());
        if jobs.len() > PROBE_QUEUE {
            // Scrolled past: asked for again when shown again.
            let old = jobs.remove(0);
            asked.remove(&old);
        }
        queue.ready.notify_one();
    }

    /// The length if it is known; else the video is asked for.
    pub fn get(&self, path: &Path) -> Option<Duration> {
        self.ask(path);
        self.known.borrow().get(path).and_then(|k| k.length)
    }

    /// What the video holds if it was read; else it is asked for.
    pub fn info(&self, path: &Path) -> Option<Info> {
        self.ask(path);
        self.known.borrow().get(path).and_then(|k| k.info.clone())
    }

    /// Whether `path` was read and gave nothing playable (no decoder: the plate stays).
    pub fn unplayable(&self, path: &Path) -> bool {
        self.known
            .borrow()
            .get(path)
            .is_some_and(|k| k.info.is_none())
    }

    /// Takes what arrived: None when nothing did, else the thumbnails that came with it.
    pub fn drain(&self) -> Option<Vec<(PathBuf, Image)>> {
        let mut thumbs = std::mem::take(&mut *self.waiting.borrow_mut());
        let mut any = !thumbs.is_empty();
        if let Some((_, done)) = &self.worker {
            for (path, probe) in done.try_iter() {
                if let Some(t) = &probe.thumb {
                    thumbs.push((path.clone(), t.clone()));
                }
                self.asked.borrow_mut().remove(&path);
                self.known.borrow_mut().insert(
                    path,
                    Known {
                        length: probe.length,
                        info: probe.info,
                        thumbed: probe.thumb.is_some(),
                    },
                );
                any = true;
            }
        }
        any.then_some(thumbs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_clocks() {
        assert_eq!(time_text(Duration::ZERO), "0:00");
        assert_eq!(time_text(Duration::from_millis(40_900)), "0:40");
        assert_eq!(time_text(Duration::from_secs(96)), "1:36");
        assert_eq!(time_text(Duration::from_secs(725)), "12:05");
        assert_eq!(time_text(Duration::from_secs(3723)), "1:02:03");
        assert_eq!(time_text(Duration::from_secs(36_000)), "10:00:00");
    }

    #[test]
    fn seek_bar_maths() {
        let d = Some(Duration::from_secs(100));
        assert_eq!(stop_of(Duration::ZERO, d), 0);
        assert_eq!(stop_of(Duration::from_secs(42), d), 420);
        assert_eq!(stop_of(Duration::from_secs(100), d), SEEK_STOPS - 1);
        assert_eq!(stop_of(Duration::from_secs(500), d), SEEK_STOPS - 1, "kept");
        assert_eq!(stop_of(Duration::from_secs(5), None), 0, "no length");
        assert_eq!(stop_of(Duration::from_secs(5), Some(Duration::ZERO)), 0);
        assert_eq!(position_of(420, d), Duration::from_secs(42));
        assert_eq!(position_of(SEEK_STOPS - 1, d), Duration::from_secs(100));
        assert_eq!(position_of(u16::MAX, d), Duration::from_secs(100), "kept");
        assert_eq!(position_of(500, None), Duration::ZERO);
        // Every stop maps back to itself.
        for stop in 0..SEEK_STOPS {
            assert_eq!(stop_of(position_of(stop, d), d), stop);
        }
        let five = SEEK_STEP;
        assert_eq!(
            stepped(Duration::from_secs(3), five, false, d),
            Duration::ZERO
        );
        assert_eq!(
            stepped(Duration::from_secs(3), five, true, d),
            Duration::from_secs(8)
        );
        assert_eq!(
            stepped(Duration::from_secs(98), five, true, d),
            Duration::from_secs(100)
        );
        assert_eq!(
            stepped(Duration::from_secs(98), five, true, None),
            Duration::from_secs(103)
        );
    }

    #[test]
    fn the_controls_state() {
        let mut c = Controls {
            duration: Some(Duration::from_secs(96)),
            ..Controls::default()
        };
        assert_eq!(c.elapsed_text(), "0:00");
        assert_eq!(c.total_text(), "1:36");
        assert_eq!(c.value_text(), "0:00 of 1:36");
        assert!(!c.toggle(), "plays without a seek");
        assert!(c.playing);
        assert!(!c.toggle());
        assert!(!c.playing);
        c.seek(Duration::from_secs(40));
        assert_eq!(c.stop(), 417);
        assert_eq!(c.seek(Duration::from_secs(400)), Duration::from_secs(96));
        c.playing = true;
        c.end();
        assert!(c.ended && !c.playing);
        assert_eq!(c.elapsed_text(), "1:36");
        assert!(c.toggle(), "from the end it starts again");
        assert_eq!(c.position, Duration::ZERO);
        assert!(c.playing && !c.ended);
        c.end();
        c.seek(Duration::from_secs(10));
        assert!(!c.ended, "a seek back leaves the end");
        // The volume.
        assert_eq!(c.volume_stop(), 20);
        assert_eq!(c.linear_volume(), 1.0);
        c.set_volume_stop(10);
        assert_eq!(c.volume, 50);
        assert!((c.linear_volume() - 0.125).abs() < 1e-9);
        c.set_volume_stop(99);
        assert_eq!(c.volume, 100);
        c.set_volume_stop(0);
        assert_eq!(c.linear_volume(), 0.0);
        let unknown = Controls::default();
        assert_eq!(unknown.total_text(), "-:--");
        assert!(unknown.playable());
    }

    #[test]
    fn the_newest_frame_wins() {
        let latest: Latest<u32> = Latest::default();
        assert_eq!(latest.take(), None);
        assert!(!latest.put(1));
        assert!(latest.put(2), "1 was waiting");
        assert!(latest.put(3));
        assert_eq!(latest.dropped(), 2);
        assert_eq!(latest.take(), Some(3), "only the newest");
        assert_eq!(latest.take(), None);
        assert!(!latest.put(4));
        assert_eq!(latest.take(), Some(4));
        assert_eq!(latest.dropped(), 2);
        // From other threads, never more than one waits.
        let shared = Arc::new(Latest::<Vec<u8>>::default());
        let threads: Vec<_> = (0..4)
            .map(|t| {
                let s = shared.clone();
                std::thread::spawn(move || {
                    for i in 0..1000u32 {
                        s.put(vec![t as u8; (i % 7) as usize]);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert!(shared.take().is_some());
        assert_eq!(shared.take(), None);
        assert_eq!(shared.dropped(), 3999);
    }

    #[test]
    fn only_absolute_paths_become_file_uris() {
        if !init() {
            return;
        }
        assert_eq!(file_uri(Path::new("relative.mp4")), None);
        let uri = file_uri(Path::new("/tmp/a b#?.mp4")).unwrap();
        assert!(uri.starts_with("file:///tmp/a%20b"), "escaped");
        assert!(!uri.contains('#') && !uri.contains('?'));
    }

    #[test]
    fn a_fixed_table_never_probes() {
        let p = PathBuf::from("/nowhere/v.mp4");
        let probes = Probes::lengths(HashMap::from([(p.clone(), Duration::from_secs(24))]));
        assert_eq!(probes.get(&p), Some(Duration::from_secs(24)));
        assert_eq!(probes.get(Path::new("/nowhere/w.mp4")), None);
        assert!(probes.drain().is_none());
        let thumb = Image {
            pixels: vec![0; 16],
            width: 2,
            height: 2,
        };
        let probes = Probes::fixed(HashMap::from([(
            p.clone(),
            Probe {
                thumb: Some(thumb),
                ..Probe::default()
            },
        )]));
        assert_eq!(probes.drain().map(|t| t.len()), Some(1), "handed over once");
        assert!(probes.drain().is_none());
        assert!(probes.unplayable(&p), "read, and nothing to play");
    }

    #[test]
    fn tracks_and_info_in_words() {
        let t = Track {
            language: Some("English".into()),
            code: Some("en".into()),
            codec: Some("AAC".into()),
            channels: Some(2),
            rate: Some(48_000),
            ..Track::default()
        };
        assert_eq!(t.name(1), "English");
        assert_eq!(t.detail().as_deref(), Some("AAC, stereo, 48 kHz"));
        assert_eq!(t.chip(1), "EN");
        let commentary = Track {
            title: Some("Commentary".into()),
            language: Some("English".into()),
            rate: Some(44_100),
            channels: Some(6),
            forced: true,
            ..Track::default()
        };
        assert_eq!(commentary.name(2), "Commentary (English)");
        assert_eq!(commentary.detail().as_deref(), Some("5.1, 44.1 kHz"));
        assert_eq!(commentary.chip(2), "A2");
        assert_eq!(Track::default().name(3), "Track 3");
        assert_eq!(Track::default().detail(), None);
        assert_eq!(frame_rate_text(30000, 1001).as_deref(), Some("29.97 fps"));
        assert_eq!(frame_rate_text(25, 1).as_deref(), Some("25 fps"));
        assert_eq!(frame_rate_text(0, 1), None);
        assert_eq!(bitrate_text(8_200_000), "8.2 Mb/s");
        assert_eq!(bitrate_text(640_000), "640 kb/s");
        assert_eq!(thumb_size((1920, 1080)), (640, 360));
        assert_eq!(thumb_size((320, 240)), (320, 240), "never larger");
        assert_eq!(thumb_size((1080, 1920)), (360, 640));
    }
}
